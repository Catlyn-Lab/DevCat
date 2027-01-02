//! One turn of a bot on one of the user's AI connections. The connection's own program does the
//! work (Claude Code, Codex, opencode, Antigravity, …, or the DevCat Agent in this process), so a
//! bot has whatever tools that agent has; here its answers, tools and errors get one shape.
use super::model::*;
use super::rules;
use crate::ai::{AiKind, AiProvider};
use async_trait::async_trait;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::sync::mpsc;

/// A program that says nothing for this long hangs (a build may run for a while without a word).
pub const STUCK: Duration = Duration::from_secs(60 * 60);
/// Longest line of a program's output that is read (a tool's result with an image).
const MAX_LINE: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub enum Ev {
    /// Text while it's written.
    Delta(String),
    /// A finished piece of text.
    Text(String),
    /// A tool it uses, in one line.
    Activity(String),
    /// What a tool brought back (for the details of its work, not the chat).
    Output(String),
    Image { media_type: String, data: String },
    Session(String),
    /// It started an agent of its own (`name`: what for), or that one works again.
    Agent { id: String, name: String },
    /// An agent it started ended: `done`, `failed` or `stopped`.
    AgentEnd { id: String, state: &'static str },
    /// What an agent it started did.
    Of(String, Box<Ev>),
}

impl Ev {
    /// This, of the agent `id` (None: the bot's own).
    pub fn of(self, id: Option<&str>) -> Ev {
        match id {
            Some(id) => Ev::Of(id.into(), Box::new(self)),
            None => self,
        }
    }
}

/// What an agent is started for, from the input of the call that starts it.
pub fn agent_name(input: &Value) -> String {
    let said = ["description", "prompt", "subagent_type"].iter().find_map(|k| input[*k].as_str().map(str::trim).filter(|t| !t.is_empty())).unwrap_or("Agent");
    said.lines().next().unwrap_or("").chars().take(120).collect()
}

/// Who follows a turn: the engine.
#[async_trait]
pub trait Listener: Send + Sync {
    fn event(&self, e: Ev);
    fn stopped(&self) -> bool;
    /// May it use this tool? The error is what the agent is told. Waits while the user is asked.
    /// `unsure`: the agent decides most calls by itself (Claude Code's auto mode) and wants a
    /// person for this one.
    async fn may(&self, tool: &str, input: &Value, unsure: bool) -> Result<(), String>;
    /// Claude Code's `AskUserQuestion`: the answers by question; None: nobody answered.
    async fn question(&self, input: &Value) -> Option<Value>;
}

#[derive(Debug, Clone, PartialEq)]
pub enum Fail {
    Stopped,
    /// This login has no tokens left; `until` (ms) when it says so.
    Limit { until: Option<u64>, why: String },
    /// The connection isn't logged in, or its key is refused.
    Login(String),
    /// The conversation it should go on with is gone: start a new one.
    SessionLost,
    Other(String),
}

pub struct Turn {
    pub bot: Bot,
    pub provider: AiProvider,
    pub model: String,
    /// What the bot is told about itself, its rules and its team.
    pub instructions: String,
    pub text: String,
    /// The conversation to go on with; None: a new one, whose first message has `instructions`.
    pub session: Option<String>,
    pub mcp: Option<Value>,
    /// `text` is a slash command: the program gets it alone, or it's only words to it.
    pub bare: bool,
}

impl Turn {
    /// The message for a program that has no place for instructions of ours: they come before it.
    fn message(&self) -> String {
        if self.bare { self.text.clone() } else { format!("<bot-instructions>\n{}\n</bot-instructions>\n\n{}", self.instructions, self.text) }
    }
}

/// Conversations are kept per key: every Claude Code login reads the same transcripts, so the next
/// account goes on where the last one stopped; the others know only their own.
pub fn session_key(p: &AiProvider) -> String {
    if p.kind == AiKind::Claude { "claude".into() } else { p.id.clone() }
}

/// Whether a bot can work with this kind at all.
pub fn works(kind: AiKind) -> bool {
    !matches!(kind, AiKind::Custom)
}

static LIMIT: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"(?i)usage limit|rate.?limit|hit your .{0,30}limit|limit reached|out of (extra )?usage|quota (exceeded|exhausted|reached)|exceeded your .{0,20}quota|RESOURCE_EXHAUSTED|insufficient (credits|balance|quota)|\b429\b").unwrap());
static LOGIN: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"(?i)please run /login|not logged in|invalid (api|authentication)|invalid x-api-key|authentication_error|unauthorized|\b401\b|oauth token (has )?expired|sign in (again|to)|no api key").unwrap());

pub fn limit_said(s: &str) -> bool {
    LIMIT.is_match(s)
}
pub fn login_said(s: &str) -> bool {
    LOGIN.is_match(s)
}

fn sort(why: String, session: bool) -> Fail {
    let low = why.to_lowercase();
    if session && (low.contains("session not found") || low.contains("conversation not found") || low.contains("no rollout found") || low.contains("no conversation found")) {
        Fail::SessionLost
    } else if limit_said(&why) {
        Fail::Limit { until: None, why }
    } else if login_said(&why) {
        Fail::Login(why)
    } else {
        Fail::Other(why)
    }
}

pub fn run(t: Turn, on: Arc<dyn Listener>) -> futures::future::BoxFuture<'static, Result<String, Fail>> {
    Box::pin(run_it(t, on))
}

async fn run_it(t: Turn, on: Arc<dyn Listener>) -> Result<String, Fail> {
    match t.provider.kind {
        AiKind::Claude => claude(t, on).await,
        AiKind::Agent => agent(t, on).await,
        _ => cli(t, on).await,
    }
}

async fn claude(t: Turn, on: Arc<dyn Listener>) -> Result<String, Fail> {
    let launch = crate::ai::claude_launch(&t.provider.id).await.map_err(|e| Fail::Login(e.to_string()))?;
    let (program, args, env) = match launch {
        Some(l) => (Some(l.program.into()), l.args, l.env),
        None => (None, vec![], vec![]),
    };
    let turn = crate::claude::bot::Turn {
        cwd: t.bot.folder.clone(),
        mode: if t.bot.mode == Mode::Auto { "auto" } else { "manual" },
        text: t.text,
        images: vec![],
        model: Some(t.model).filter(|m| !m.is_empty()),
        effort: t.bot.effort.clone(),
        instructions: t.instructions,
        settings: rules::claude(&t.bot),
        mcp: t.mcp.unwrap_or_else(|| json!({ "mcpServers": {} })),
        resume: t.session,
        program,
        args,
        env,
    };
    crate::claude::bot::turn(turn, on).await
}

// ---------------------------------------------------------------- the DevCat Agent, in this process

type Heard = Lazy<Mutex<HashMap<String, mpsc::UnboundedSender<Value>>>>;
static HEARD: Heard = Lazy::new(Default::default);

/// Hand DevCat Agent events to the turns that wait for them. Once, when the bots' process starts.
pub fn listen_to_agent() {
    crate::events::add_tap(|event, v| {
        if event == "agent-event"
            && let Some(tx) = v["sessionId"].as_str().and_then(|id| HEARD.lock().get(id).cloned())
        {
            let _ = tx.send(v["event"].clone());
        }
    });
}

async fn agent(t: Turn, on: Arc<dyn Listener>) -> Result<String, Fail> {
    let other = |e: crate::error::AppError| sort(e.to_string(), false);
    let origin = format!("bot:{}", t.bot.id);
    let opened = match crate::agent::open(t.bot.folder.clone(), t.provider.id.clone(), t.session.clone(), &origin, crate::agent::SCHEDULE, None, None, false).await {
        Ok(o) => o,
        Err(_) if t.session.is_some() => return Err(Fail::SessionLost),
        Err(e) => return Err(other(e)),
    };
    let id = opened.session_id;
    on.event(Ev::Session(id.clone()));
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut helpers = HashSet::new();
    HEARD.lock().insert(id.clone(), tx);
    let window = crate::ai::provider_context_window(&t.provider.id).await.unwrap_or(128_000);
    let text = t.message();
    let policy = if t.bot.mode == Mode::ReadOnly { devcat_harness::Policy::Plan } else { devcat_harness::Policy::Ask };
    let model = Some(t.model.clone()).filter(|m| !m.is_empty());
    let effort = Some(t.bot.effort.clone()).filter(|e| !e.is_empty());
    let turn = crate::agent::run_bot_turn(&id, &text, policy, model, Some(window), effort);
    tokio::pin!(turn);
    let mut tick = tokio::time::interval(Duration::from_millis(300));
    let mut stopping = false;
    let end = loop {
        tokio::select! {
            r = &mut turn => break r,
            _ = tick.tick() => {
                if on.stopped() && !stopping {
                    stopping = true;
                    let _ = crate::agent::agent_stop(id.clone(), Some(true)).await;
                }
            }
            Some(e) = rx.recv() => heard_agent(&id, e, &on, &mut helpers),
        }
    };
    HEARD.lock().remove(&id);
    while let Ok(e) = rx.try_recv() {
        heard_agent(&id, e, &on, &mut helpers);
    }
    let (end, error) = end.map_err(other)?;
    let answer = crate::agent::last_answer(&id).unwrap_or_default();
    crate::agent::close_if_idle(&id);
    match (end.as_str(), error) {
        _ if stopping => Err(Fail::Stopped),
        ("answered", _) => Ok(answer),
        ("stopped", _) => Err(Fail::Stopped),
        (_, Some(e)) => Err(sort(e, false)),
        ("stepLimit", None) => Ok(format!("{answer}\n\n(It reached its step limit here.)")),
        _ => Err(Fail::Other("The DevCat Agent ended without an answer".into())),
    }
}

/// `helpers`: the `subagent` calls that run.
fn heard_agent(id: &str, e: Value, on: &Arc<dyn Listener>, helpers: &mut HashSet<String>) {
    match e["type"].as_str().unwrap_or("") {
        "text" => on.event(Ev::Delta(e["text"].as_str().unwrap_or("").into())),
        "step" => {
            for b in e["content"].as_array().into_iter().flatten().filter(|b| b["type"] == "text") {
                on.event(Ev::Text(b["text"].as_str().unwrap_or("").into()));
            }
        }
        "toolCall" if e["name"] == devcat_harness::tools::SUBAGENT => {
            let id = e["id"].as_str().unwrap_or("").to_string();
            helpers.insert(id.clone());
            on.event(Ev::Agent { id, name: agent_name(&e["input"]) });
        }
        "helperTool" => on.event(Ev::Activity(crate::claude::headless::tool_line(e["name"].as_str().unwrap_or("tool"), &e["input"])).of(e["id"].as_str())),
        "toolResult" if helpers.remove(e["id"].as_str().unwrap_or("")) => {
            let id = e["id"].as_str().unwrap_or("");
            let failed = e["is_error"] == json!(true);
            let said = e["content"].as_str().unwrap_or("").to_string();
            on.event(if failed { Ev::Output(said) } else { Ev::Text(said) }.of(Some(id)));
            on.event(Ev::AgentEnd { id: id.into(), state: if failed { "failed" } else { "done" } });
        }
        "toolCall" => on.event(Ev::Activity(format!("{} {}", e["name"].as_str().unwrap_or("tool"), e["summary"].as_str().unwrap_or("")).trim().into())),
        "toolResult" => on.event(Ev::Output(e["content"].as_str().unwrap_or("").into())),
        "approval" => {
            let (id, on, r) = (id.to_string(), on.clone(), e["request"].clone());
            tokio::spawn(async move {
                let d = match on.may(r["tool"].as_str().unwrap_or(""), &r["input"], false).await {
                    Ok(()) => devcat_harness::approval::Decision::Allow,
                    Err(why) => devcat_harness::approval::Decision::Deny { reason: Some(why) },
                };
                let _ = crate::agent::agent_approve(id, r["toolUseId"].as_str().unwrap_or("").into(), d).await;
            });
        }
        "question" => {
            let (id, on, q) = (id.to_string(), on.clone(), e["question"].clone());
            tokio::spawn(async move {
                let text = q["question"].as_str().unwrap_or("").to_string();
                let options: Vec<Value> = q["options"].as_array().into_iter().flatten().map(|o| json!({ "label": o })).collect();
                let answer = on.question(&json!({ "questions": [{ "question": text, "options": options }] })).await;
                let answer = answer.and_then(|a| a[&text].as_str().map(String::from)).unwrap_or_else(|| "The user didn't answer. Decide yourself where it's safe, and say what you decided.".into());
                let _ = crate::agent::agent_answer(id, q["toolUseId"].as_str().unwrap_or("").into(), answer).await;
            });
        }
        _ => {}
    }
}

// ---------------------------------------------------------------- the other programs

/// How a kind's program is started for one message, besides the connection's own arguments.
#[derive(Debug, Default, PartialEq)]
struct Start {
    args: Vec<String>,
    env: Vec<(String, String)>,
    /// The message goes in through stdin (long ones don't fit a command line on Windows).
    stdin: Option<String>,
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

/// `args` without a flag and its value, which DevCat gives itself.
fn without(args: Vec<String>, flag: &str) -> (Vec<String>, Option<String>) {
    let (mut out, mut found) = (vec![], None);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        if a == flag {
            found = it.next();
        } else if let Some(v) = a.strip_prefix(&format!("{flag}=")) {
            found = Some(v.into());
        } else {
            out.push(a);
        }
    }
    (out, found)
}

/// Objects laid over each other: `over` wins, key by key.
fn merged(base: Value, over: Value) -> Value {
    match (base, over) {
        (Value::Object(mut a), Value::Object(b)) => {
            for (k, v) in b {
                let old = a.remove(&k).unwrap_or(Value::Null);
                a.insert(k, merged(old, v));
            }
            Value::Object(a)
        }
        (_, over) => over,
    }
}

fn start(t: &Turn, own: &[String], own_env: &[(String, String)], message: &str) -> Start {
    let b = &t.bot;
    let model = |flag: &str| if t.model.is_empty() { vec![] } else { s(&[flag, &t.model]) };
    let server = t.mcp.as_ref().map(|m| m["mcpServers"]["devcat"].clone()).filter(Value::is_object);
    let free = b.full_access && b.mode == Mode::Auto;
    match t.provider.kind {
        AiKind::Opencode => {
            // its background service would run with settings of its own
            let mut args = s(&["run", "--standalone", "--auto", "--format", "json"]);
            if let Some(id) = &t.session {
                args.extend(s(&["--session", id]));
            }
            if !t.model.is_empty() {
                let effort = if b.effort.is_empty() { String::new() } else { format!("#{}", b.effort) };
                args.extend(s(&["--model", &format!("{}{effort}", t.model)]));
            }
            args.push(message.into());
            let theirs = own_env.iter().find(|(k, _)| k == "OPENCODE_CONFIG_CONTENT").and_then(|(_, v)| serde_json::from_str(v).ok()).unwrap_or(json!({}));
            let mut ours = json!({ "permission": rules::opencode(b) });
            if let Some(m) = server {
                let mut command = vec![m["command"].clone()];
                command.extend(m["args"].as_array().cloned().unwrap_or_default());
                ours["mcp"] = json!({ "devcat": { "type": "local", "command": command, "enabled": true } });
            }
            Start { args, env: vec![("OPENCODE_CONFIG_CONTENT".into(), merged(theirs, ours).to_string())], stdin: None }
        }
        AiKind::Antigravity => {
            let theirs = without(own.to_vec(), "--settings").1.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or(json!({}));
            let settings = merged(theirs, json!({ "permissions": rules::antigravity(b) }));
            let mut args = s(&["--print", message, "--output-format", "stream-json", "--settings", &settings.to_string()]);
            // (its deny rules hold with this on: checked with 1.6.4)
            args.extend(match b.mode {
                Mode::Auto => s(&["--dangerously-skip-permissions"]),
                Mode::Careful => s(&["--mode", "accept-edits"]),
                Mode::ReadOnly => s(&["--mode", "plan"]),
            });
            if let Some(id) = &t.session {
                args.extend(s(&["--conversation", id]));
            }
            args.extend(model("--model"));
            if !b.effort.is_empty() {
                args.extend(s(&["--effort", &b.effort]));
            }
            Start { args, ..Default::default() }
        }
        AiKind::Codex => {
            let mut args = s(&["exec"]);
            if t.session.is_some() {
                args.push("resume".into());
            }
            args.extend(s(&["--json", "--skip-git-repo-check"]));
            args.extend(model("--model"));
            let sandbox = match b.mode {
                _ if free => "danger-full-access",
                Mode::ReadOnly => "read-only",
                _ => "workspace-write",
            };
            args.extend(s(&["-c", "approval_policy=\"never\"", "-c", &format!("sandbox_mode=\"{sandbox}\"")]));
            if !b.effort.is_empty() {
                args.extend(s(&["-c", &format!("model_reasoning_effort=\"{}\"", b.effort)]));
            }
            if let Some(m) = server {
                // (a JSON string or list of strings is TOML too)
                args.extend(s(&["-c", &format!("mcp_servers.devcat.command={}", m["command"]), "-c", &format!("mcp_servers.devcat.args={}", m["args"])]));
            }
            if let Some(id) = &t.session {
                args.push(id.clone());
            }
            args.push("-".into());
            Start { args, stdin: Some(message.into()), ..Default::default() }
        }
        AiKind::Cursor => {
            let mut args = s(&["-p", "--output-format", "stream-json"]);
            args.extend(model("--model"));
            if let Some(id) = &t.session {
                args.extend(s(&["--resume", id]));
            }
            if free {
                args.push("--force".into());
            }
            args.push(message.into());
            Start { args, ..Default::default() }
        }
        AiKind::Gemini => {
            let mut args = model("--model");
            if free {
                args.push("--yolo".into());
            }
            args.extend(s(&["-p", message]));
            Start { args, ..Default::default() }
        }
        AiKind::Copilot => {
            let mut args = model("--model");
            if free {
                args.push("--allow-all-tools".into());
            }
            args.extend(s(&["-p", message]));
            Start { args, ..Default::default() }
        }
        AiKind::Aider => {
            let mut args = model("--model");
            args.extend(s(&["--no-pretty", "--no-stream", "--no-auto-commits"]));
            args.push(if free { "--yes-always" } else { "--dry-run" }.into());
            args.extend(s(&["--message", message]));
            Start { args, ..Default::default() }
        }
        AiKind::Hermes => {
            let mut args = s(&["-Q"]);
            if free {
                args.push("--yolo".into());
            }
            args.extend(s(&["-q", message]));
            Start { args, ..Default::default() }
        }
        AiKind::Commandcode => {
            let mut args = model("--model");
            if free {
                args.push("--yolo".into());
            }
            args.extend(s(&["-p", message]));
            Start { args, ..Default::default() }
        }
        AiKind::Claude | AiKind::Agent | AiKind::Custom => Start::default(),
    }
}

/// What one line of a program's output means.
#[derive(Debug, Default)]
struct Reader {
    /// Text since its last tool: the answer, when the program doesn't say which text is it.
    text: String,
    answer: Option<String>,
    error: Option<String>,
    /// Lines that are no JSON (programs that print their answer).
    plain: String,
    /// Codex's agents that run.
    agents: HashSet<String>,
}

impl Reader {
    fn line(&mut self, kind: AiKind, line: &str) -> Vec<Ev> {
        let v: Value = match serde_json::from_str::<Value>(line.trim()) {
            Ok(v) if v.is_object() => v,
            _ => {
                self.plain.push_str(line.trim_end());
                self.plain.push('\n');
                return vec![];
            }
        };
        match kind {
            AiKind::Opencode => self.opencode(&v),
            AiKind::Antigravity => self.antigravity(&v),
            AiKind::Codex => self.codex(&v),
            AiKind::Cursor => self.cursor(&v),
            _ => {
                self.plain.push_str(line);
                self.plain.push('\n');
                vec![]
            }
        }
    }

    fn said(&mut self, text: &str) -> Vec<Ev> {
        if !self.text.is_empty() {
            self.text.push_str("\n\n");
        }
        self.text.push_str(text);
        vec![Ev::Text(text.into())]
    }

    fn tool(&mut self, line: String) -> Ev {
        self.text.clear();
        Ev::Activity(line)
    }

    fn opencode(&mut self, v: &Value) -> Vec<Ev> {
        let mut out: Vec<Ev> = v["sessionID"].as_str().map(|id| Ev::Session(id.into())).into_iter().collect();
        let p = &v["part"];
        match v["type"].as_str().unwrap_or("") {
            "text" => out.extend(self.said(p["text"].as_str().unwrap_or(""))),
            "tool_use" if matches!(p["tool"].as_str(), Some("task" | "subagent")) => {
                // (it says so only once the helper is done)
                self.text.clear();
                let id = p["callID"].as_str().or(p["id"].as_str()).unwrap_or("agent").to_string();
                let failed = p["state"]["status"] == "error";
                out.push(Ev::Agent { id: id.clone(), name: agent_name(&p["state"]["input"]) });
                out.extend(p["state"]["output"].as_str().map(|o| Ev::Text(o.into())).or(p["state"]["error"].as_str().map(|o| Ev::Output(o.into()))).map(|e| e.of(Some(&id))));
                out.push(Ev::AgentEnd { id, state: if failed { "failed" } else { "done" } });
            }
            "tool_use" => {
                out.push(self.tool(crate::claude::headless::tool_line(p["tool"].as_str().unwrap_or("tool").trim_start_matches("devcat_"), &p["state"]["input"])));
                out.extend(p["state"]["output"].as_str().or(p["state"]["error"].as_str()).map(|o| Ev::Output(o.into())));
            }
            "error" => self.error = Some(v["error"]["data"]["message"].as_str().or(v["error"]["message"].as_str()).or(v["error"].as_str()).unwrap_or("opencode failed").into()),
            _ => {}
        }
        out
    }

    fn antigravity(&mut self, v: &Value) -> Vec<Ev> {
        let mut out: Vec<Ev> = v["conversation_id"].as_str().map(|id| Ev::Session(id.into())).into_iter().collect();
        let u = &v["step_update"];
        match v["event"].as_str().unwrap_or("") {
            "step_update" if u["step_type"] == "agent_response" => {
                if let Some(d) = u["text_delta"].as_str() {
                    self.text.push_str(d);
                    out.push(Ev::Delta(d.into()));
                }
            }
            "step_update" if u["step_type"] == "tool" && u["state"] == "ACTIVE" => {
                let i = &u["tool_info"];
                let arg = i["parameters"].as_object().and_then(|p| ["CommandLine", "TargetFile", "AbsolutePath", "Url", "Query"].iter().find_map(|k| p.get(*k)?.as_str())).unwrap_or("");
                let line = format!("{} {}", i["name"].as_str().or(u["tool_name"].as_str()).unwrap_or("tool"), arg.lines().next().unwrap_or("").chars().take(120).collect::<String>());
                out.push(self.tool(line.trim().into()));
            }
            "step_update" if u["step_type"] == "tool" => {
                let i = &u["tool_info"];
                out.extend(i["output"].as_str().or(i["error"]["message"].as_str()).map(|o| Ev::Output(o.into())));
            }
            "result" => {
                let r = &v["result"];
                if r["status"] == "SUCCESS" {
                    self.answer = r["response"].as_str().map(|t| t.trim().to_string());
                } else {
                    self.error = Some(r["error"]["message"].as_str().or(r["error"].as_str()).or(r["response"].as_str()).unwrap_or("Antigravity stopped without an answer").into());
                }
            }
            _ => {}
        }
        out
    }

    fn codex(&mut self, v: &Value) -> Vec<Ev> {
        let i = &v["item"];
        match (v["type"].as_str().unwrap_or(""), i["type"].as_str().unwrap_or("")) {
            ("thread.started", _) => v["thread_id"].as_str().map(|id| Ev::Session(id.into())).into_iter().collect(),
            ("item.completed", "agent_message") => self.said(i["text"].as_str().unwrap_or("")),
            ("item.started", "command_execution") => vec![self.tool(crate::claude::headless::tool_line("shell", i))],
            ("item.started", "mcp_tool_call") => vec![self.tool(i["tool"].as_str().unwrap_or("tool").into())],
            ("item.started" | "item.completed", "web_search") => vec![self.tool(format!("web_search {}", i["query"].as_str().unwrap_or("")))],
            ("item.started" | "item.completed", "collab_tool_call") => self.codex_agents(v["type"] == "item.completed", i),
            ("item.completed", "command_execution") => i["aggregated_output"].as_str().map(|o| Ev::Output(o.into())).into_iter().collect(),
            ("item.completed", "file_change") => i["changes"].as_array().into_iter().flatten().map(|c| self.tool(format!("edit {}", c["path"].as_str().unwrap_or("")))).collect(),
            ("turn.failed", _) => {
                self.error = Some(v["error"]["message"].as_str().unwrap_or("Codex stopped without an answer").into());
                vec![]
            }
            ("turn.completed", _) => {
                // (an `error` before it was a retry)
                self.error = None;
                self.answer = Some(self.text.clone());
                vec![]
            }
            ("error", _) => {
                self.error = v["message"].as_str().map(String::from);
                vec![]
            }
            _ => vec![],
        }
    }

    /// Codex names its agents by their thread, and says what became of each with every call about them.
    fn codex_agents(&mut self, done: bool, i: &Value) -> Vec<Ev> {
        self.text.clear();
        let mut out = vec![];
        if done && i["tool"] == "spawn_agent" {
            for id in i["receiver_thread_ids"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                self.agents.insert(id.into());
                out.push(Ev::Agent { id: id.into(), name: agent_name(i) });
            }
        }
        for (id, a) in i["agents_states"].as_object().into_iter().flatten() {
            let state = match a["status"].as_str().unwrap_or("") {
                "completed" => "done",
                "errored" | "not_found" => "failed",
                "interrupted" | "shutdown" => "stopped",
                _ => continue,
            };
            if self.agents.remove(id) {
                out.extend(a["message"].as_str().filter(|m| !m.trim().is_empty()).map(|m| Ev::Text(m.into()).of(Some(id))));
                out.push(Ev::AgentEnd { id: id.clone(), state });
            }
        }
        out
    }

    fn cursor(&mut self, v: &Value) -> Vec<Ev> {
        let mut out: Vec<Ev> = v["session_id"].as_str().map(|id| Ev::Session(id.into())).into_iter().collect();
        match v["type"].as_str().unwrap_or("") {
            "assistant" => {
                for b in v["message"]["content"].as_array().into_iter().flatten().filter(|b| b["type"] == "text") {
                    out.extend(self.said(b["text"].as_str().unwrap_or("")));
                }
            }
            "tool_call" if v["tool_call"]["taskToolCall"].is_object() => {
                let (id, c) = (v["call_id"].as_str().unwrap_or("agent").to_string(), &v["tool_call"]["taskToolCall"]);
                self.text.clear();
                out.push(if v["subtype"] == "started" { Ev::Agent { id, name: agent_name(&c["args"]) } } else { Ev::AgentEnd { id, state: if c["result"]["error"].is_null() { "done" } else { "failed" } } });
            }
            "tool_call" if v["subtype"] == "started" => {
                let call = v["tool_call"].as_object().and_then(|o| o.iter().next());
                let line = call.map(|(k, c)| crate::claude::headless::tool_line(k.trim_end_matches("ToolCall"), &c["args"])).unwrap_or_else(|| "tool".into());
                out.push(self.tool(line));
            }
            "result" if v["is_error"] == json!(true) => self.error = Some(v["result"].as_str().unwrap_or("Cursor stopped without an answer").into()),
            "result" => self.answer = v["result"].as_str().map(String::from),
            _ => {}
        }
        out
    }

    fn end(self, ok: bool, stderr: &str, had_session: bool) -> Result<String, Fail> {
        let answer = self.answer.or(Some(self.text)).filter(|t| !t.trim().is_empty()).or(Some(self.plain.trim().to_string()).filter(|t| ok && !t.is_empty()));
        match (self.error, answer) {
            (Some(e), _) => Err(sort(e, had_session)),
            (None, Some(a)) if ok => Ok(a),
            (None, a) => {
                let said = [stderr.trim(), self.plain.trim(), a.as_deref().unwrap_or("")].into_iter().find(|s| !s.is_empty()).unwrap_or("It ended without an answer").to_string();
                let tail: String = said.lines().rev().take(12).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
                Err(sort(tail, had_session))
            }
        }
    }
}

#[cfg(unix)]
fn end_group(pid: Option<u32>) {
    if let Some(p) = pid {
        // SAFETY: a plain signal to the process group this turn started.
        unsafe {
            libc::killpg(p as libc::pid_t, libc::SIGKILL);
        }
    }
}
#[cfg(not(unix))]
fn end_group(_: Option<u32>) {}

async fn cli(t: Turn, on: Arc<dyn Listener>) -> Result<String, Fail> {
    let kind = t.provider.kind;
    if !works(kind) {
        return Err(Fail::Other(format!("{} is a program of your own: DevCat doesn't know how to give it a message. Pick another AI connection for this bot.", t.provider.name)));
    }
    let launch = crate::ai::launch(&t.provider.id, vec![]).await.map_err(|e| Fail::Login(e.to_string()))?;
    let st = start(&t, &launch.args, &launch.env, &t.message());
    let own = if kind == AiKind::Antigravity { without(launch.args, "--settings").0 } else { launch.args };
    let mut cmd = crate::claude::locate::tool_command(&launch.program).await;
    // Hermes and opencode take their command first
    if kind == AiKind::Opencode || kind == AiKind::Codex {
        cmd.args(&st.args[..1]).args(&own).args(&st.args[1..]);
    } else {
        cmd.args(&own).args(&st.args);
    }
    cmd.envs(launch.env).envs(st.env).env_remove(crate::agent_bridge::AT_COMPUTER).current_dir(&t.bot.folder);
    cmd.stdin(if st.stdin.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn().map_err(|e| Fail::Other(format!("{}: {e}", t.provider.name)))?;
    let pid = child.id();
    #[cfg(unix)]
    let mut dog = pid.and_then(|p| crate::claude::runner::watchdog(p).ok());
    if let (Some(text), Some(mut i)) = (st.stdin, child.stdin.take()) {
        use tokio::io::AsyncWriteExt;
        tokio::spawn(async move {
            let _ = i.write_all(text.as_bytes()).await;
            let _ = i.shutdown().await;
        });
    }
    let mut err = child.stderr.take().expect("piped");
    let errors = tokio::spawn(async move {
        let mut b = Vec::new();
        let mut chunk = [0u8; 4096];
        while let Ok(n) = err.read(&mut chunk).await {
            if n == 0 {
                break;
            }
            b.extend_from_slice(&chunk[..n]);
            if b.len() > 64 * 1024 {
                b.drain(..b.len() - 32 * 1024);
            }
        }
        String::from_utf8_lossy(&b).into_owned()
    });
    let mut out = BufReader::new(child.stdout.take().expect("piped"));
    let mut reader = Reader::default();
    let mut buf = Vec::new();
    let mut heard = tokio::time::Instant::now();
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    let failed = loop {
        tokio::select! {
            // (what was read of a line stays in `buf` when the tick comes first)
            n = out.read_until(b'\n', &mut buf) => {
                if !matches!(n, Ok(n) if n > 0) {
                    break None;
                }
                heard = tokio::time::Instant::now();
                if buf.len() <= MAX_LINE {
                    let line = String::from_utf8_lossy(&buf).into_owned();
                    reader.line(kind, &line).into_iter().for_each(|e| on.event(e));
                }
                buf.clear();
            }
            _ = tick.tick() => {
                if on.stopped() {
                    break Some(Fail::Stopped);
                }
                if heard.elapsed() > STUCK {
                    break Some(Fail::Other(format!("{} said nothing for an hour and was stopped", t.provider.name)));
                }
            }
        }
    };
    if failed.is_some() {
        if let Some(p) = pid {
            crate::claude::procs::end_group(p).await;
        }
        end_group(pid);
        let _ = child.start_kill();
    }
    let status = tokio::time::timeout(Duration::from_secs(20), child.wait()).await;
    end_group(pid);
    #[cfg(unix)]
    if let Some(mut d) = dog.take() {
        use tokio::io::AsyncWriteExt;
        if let Some(mut i) = d.stdin.take() {
            let _ = i.write_all(b"\n").await;
        }
        let _ = d.wait().await;
    }
    if let Some(f) = failed {
        return Err(f);
    }
    let ok = matches!(status, Ok(Ok(s)) if s.success());
    let stderr = tokio::time::timeout(Duration::from_secs(2), errors).await.ok().and_then(Result::ok).unwrap_or_default();
    reader.end(ok, &stderr, t.session.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(kind: AiKind, lines: &[&str]) -> (Vec<Ev>, Reader) {
        let mut r = Reader::default();
        let ev = lines.iter().flat_map(|l| r.line(kind, l)).collect();
        (ev, r)
    }

    /// What the other programs say about the agents they start.
    #[test]
    fn agents_of_the_other_programs() {
        let (ev, _) = read(AiKind::Opencode, &[r#"{"type":"tool_use","part":{"callID":"c1","tool":"task","state":{"status":"completed","input":{"description":"Read file a","prompt":"…"},"output":"It says hello"}}}"#]);
        assert_eq!(ev, [Ev::Agent { id: "c1".into(), name: "Read file a".into() }, Ev::Text("It says hello".into()).of(Some("c1")), Ev::AgentEnd { id: "c1".into(), state: "done" }]);
        let (ev, _) = read(AiKind::Codex, &[
            r#"{"type":"item.started","item":{"type":"collab_tool_call","tool":"spawn_agent","receiver_thread_ids":[],"prompt":"Read a\nand b","agents_states":{},"status":"in_progress"}}"#,
            r#"{"type":"item.completed","item":{"type":"collab_tool_call","tool":"spawn_agent","receiver_thread_ids":["t2"],"prompt":"Read a\nand b","agents_states":{"t2":{"status":"running","message":null}},"status":"completed"}}"#,
            r#"{"type":"item.completed","item":{"type":"collab_tool_call","tool":"wait","receiver_thread_ids":["t2"],"prompt":null,"agents_states":{"t2":{"status":"completed","message":"It says hello"}},"status":"completed"}}"#,
            r#"{"type":"item.completed","item":{"type":"collab_tool_call","tool":"close_agent","receiver_thread_ids":["t2"],"prompt":null,"agents_states":{"t2":{"status":"completed","message":"It says hello"}},"status":"completed"}}"#,
        ]);
        assert_eq!(ev, [Ev::Agent { id: "t2".into(), name: "Read a".into() }, Ev::Text("It says hello".into()).of(Some("t2")), Ev::AgentEnd { id: "t2".into(), state: "done" }]);
    }

    #[test]
    fn opencode_output() {
        // as 1.18 printed them
        let (ev, r) = read(AiKind::Opencode, &[
            r#"{"type":"step_start","sessionID":"ses_1","part":{"type":"step-start"}}"#,
            r#"{"type":"text","sessionID":"ses_1","part":{"type":"text","text":"Let me look."}}"#,
            r#"{"type":"tool_use","sessionID":"ses_1","part":{"tool":"shell","state":{"status":"error","input":{"command":"git push origin x"},"error":"Permission denied: shell"}}}"#,
            r#"{"type":"text","sessionID":"ses_1","part":{"type":"text","text":"I couldn't push."}}"#,
        ]);
        assert!(ev.contains(&Ev::Session("ses_1".into())) && ev.contains(&Ev::Activity("shell git push origin x".into())));
        assert_eq!(r.end(true, "", false), Ok("I couldn't push.".into()));
    }

    #[test]
    fn antigravity_output() {
        let (ev, r) = read(AiKind::Antigravity, &[
            r#"{"event":"init","conversation_id":"c1","init":{"cwd":"/tmp"}}"#,
            r#"{"event":"step_update","step_update":{"step_index":2,"state":"ACTIVE","step_type":"tool","tool_name":"run_command","tool_info":{"name":"run_command","parameters":{"CommandLine":"ls"}}}}"#,
            r#"{"event":"step_update","step_update":{"step_index":3,"state":"ACTIVE","step_type":"agent_response","text_delta":"ok"}}"#,
            r#"{"event":"result","result":{"conversation_id":"c1","status":"SUCCESS","response":"ok\n"}}"#,
        ]);
        assert_eq!(ev, [Ev::Session("c1".into()), Ev::Activity("run_command ls".into()), Ev::Delta("ok".into())]);
        assert_eq!(r.end(true, "", false), Ok("ok".into()));
        let (_, r) = read(AiKind::Antigravity, &[r#"{"event":"result","result":{"status":"ERROR","error":"RESOURCE_EXHAUSTED: quota"}}"#]);
        assert!(matches!(r.end(false, "", false), Err(Fail::Limit { .. })));
    }

    #[test]
    fn codex_and_cursor_output() {
        let (ev, r) = read(AiKind::Codex, &[
            r#"{"type":"thread.started","thread_id":"t1"}"#,
            r#"{"type":"error","message":"stream disconnected, retrying"}"#,
            r#"{"type":"item.started","item":{"type":"command_execution","command":"ls"}}"#,
            r#"{"type":"item.completed","item":{"type":"agent_message","text":"Done."}}"#,
            r#"{"type":"turn.completed","usage":{}}"#,
        ]);
        assert!(ev.contains(&Ev::Session("t1".into())) && ev.contains(&Ev::Activity("shell ls".into())));
        assert_eq!(r.end(true, "", false), Ok("Done.".into()));
        let (_, r) = read(AiKind::Codex, &[r#"{"type":"turn.failed","error":{"message":"You've hit your usage limit."}}"#]);
        assert!(matches!(r.end(false, "", false), Err(Fail::Limit { .. })));
        let (_, r) = read(AiKind::Cursor, &[r#"{"type":"result","is_error":false,"result":"Hi","session_id":"x"}"#]);
        assert_eq!(r.end(true, "", false), Ok("Hi".into()));
    }

    #[test]
    fn plain_output_and_errors() {
        let (_, r) = read(AiKind::Gemini, &["Loaded cached credentials.", "The answer."]);
        assert_eq!(r.end(true, "", false), Ok("Loaded cached credentials.\nThe answer.".into()));
        assert_eq!(Reader::default().end(false, "Error: Session not found", true), Err(Fail::SessionLost));
        assert!(matches!(Reader::default().end(false, "Please run /login", false), Err(Fail::Login(_))));
        assert!(matches!(Reader::default().end(false, "", false), Err(Fail::Other(_))));
        assert!(limit_said("You've hit your session limit · resets 3pm") && !limit_said("The limit of the list is 20"));
    }

    fn turn(kind: AiKind, session: Option<&str>) -> Turn {
        let provider: AiProvider = serde_json::from_value(json!({ "id": "p", "name": "P", "kind": kind, "command": null, "args": [], "env": [], "apiKeyEnv": null, "hasApiKey": false, "builtin": false })).unwrap();
        let bot = Bot { folder: "/tmp".into(), rules: rules::first_rules(), effort: "high".into(), ..Default::default() };
        let mcp = json!({ "mcpServers": { "devcat": { "type": "stdio", "command": "/x/devcat", "args": ["mcp", "--bot", "b1"] } } });
        Turn { bot, provider, model: "m".into(), instructions: "I".into(), text: "T".into(), session: session.map(String::from), mcp: Some(mcp), bare: false }
    }

    #[test]
    fn a_command_goes_alone() {
        let mut t = turn(AiKind::Codex, Some("t1"));
        assert!(t.message().starts_with("<bot-instructions>\nI\n") && t.message().ends_with("\n\nT"));
        (t.text, t.bare) = ("/compact".into(), true);
        assert_eq!(t.message(), "/compact");
    }

    #[test]
    fn programs_start_held_to_the_rules() {
        let o = start(&turn(AiKind::Opencode, Some("ses_1")), &[], &[("OPENCODE_CONFIG_CONTENT".into(), r#"{"theme":"x","mcp":{"mine":{}}}"#.into())], "hi");
        assert_eq!(o.args, s(&["run", "--standalone", "--auto", "--format", "json", "--session", "ses_1", "--model", "m#high", "hi"]));
        let c: Value = serde_json::from_str(&o.env[0].1).unwrap();
        assert_eq!((c["theme"].as_str(), c["permission"]["bash"]["git push*"].as_str(), c["mcp"]["devcat"]["command"][1].as_str()), (Some("x"), Some("deny"), Some("mcp")));
        assert!(c["mcp"]["mine"].is_object());

        let a = start(&turn(AiKind::Antigravity, None), &s(&["--settings", r#"{"modelProvider":"gemini"}"#]), &[], "hi");
        let at = a.args.iter().position(|x| x == "--settings").unwrap() + 1;
        let set: Value = serde_json::from_str(&a.args[at]).unwrap();
        assert_eq!(set["modelProvider"], "gemini");
        assert!(set["permissions"]["deny"].as_array().unwrap().contains(&json!("command(git push)")));

        // what can't be held to the rules stays in its own careful mode until the user says otherwise
        let x = start(&turn(AiKind::Codex, Some("t1")), &[], &[], "hi");
        assert!(x.args.contains(&"sandbox_mode=\"workspace-write\"".to_string()) && x.stdin.as_deref() == Some("hi"));
        assert_eq!(&x.args[x.args.len() - 2..], s(&["t1", "-"]));
        let mut free = turn(AiKind::Codex, None);
        free.bot.full_access = true;
        assert!(start(&free, &[], &[], "hi").args.contains(&"sandbox_mode=\"danger-full-access\"".to_string()));
        for (k, flag) in [(AiKind::Gemini, "--yolo"), (AiKind::Cursor, "--force"), (AiKind::Copilot, "--allow-all-tools"), (AiKind::Aider, "--yes-always")] {
            assert!(!start(&turn(k, None), &[], &[], "hi").args.iter().any(|a| a == flag), "{flag}");
            let mut free = turn(k, None);
            free.bot.full_access = true;
            assert!(start(&free, &[], &[], "hi").args.iter().any(|a| a == flag), "{flag}");
            // and one that asks before each command never gets it
            free.bot.mode = Mode::Careful;
            assert!(!start(&free, &[], &[], "hi").args.iter().any(|a| a == flag), "{flag}");
        }
    }
}
