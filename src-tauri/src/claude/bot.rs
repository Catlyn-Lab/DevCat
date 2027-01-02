//! Claude Code working as a bot (`bots/`): one turn over the stream-json protocol, whose tool
//! calls DevCat allows, refuses or asks the user about (`bots::rules::decide`).
use super::runner::{Sink, Spawn, claude_permission, claude_stop, spawn_run, user_message, write_to};
use super::*;
use crate::bots::harness::{Ev, Fail, Listener, STUCK, agent_name, limit_said, login_said};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub struct Turn {
    pub cwd: String,
    /// Claude Code's permission mode: `auto`, or `manual` for a bot that asks before each command.
    pub mode: &'static str,
    pub text: String,
    pub images: Vec<(String, String)>,
    pub model: Option<String>,
    pub effort: String,
    pub instructions: String,
    pub settings: Value,
    pub mcp: Value,
    pub resume: Option<String>,
    pub program: Option<std::path::PathBuf>,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// The images a tool brought that the user would want to see: screenshots, not each picture it read.
fn is_picture_tool(name: &str) -> bool {
    let n = name.to_lowercase();
    ["screenshot", "capture", "browser", "chrome", "playwright", "puppeteer", "generate_image"].iter().any(|w| n.contains(w)) && !n.contains("bot_")
}

/// The agents Claude Code starts in a turn, by the id of the call that started each. One works while
/// its call waits for it, or in the background, where the call comes back at once.
#[derive(Default)]
struct Agents {
    known: HashSet<String>,
    running: HashSet<String>,
    background: HashSet<String>,
    /// Said something itself: its result is that again.
    spoke: HashSet<String>,
    /// Claude Code's own id of one → ours.
    tasks: HashMap<String, String>,
    /// A later call that goes on with one → the one it started as.
    same: HashMap<String, String>,
}

impl Agents {
    /// Whose message this is; None: the bot's own.
    fn of(&self, m: &Value) -> Option<String> {
        let id = m["parent_tool_use_id"].as_str()?;
        Some(self.same.get(id).cloned().unwrap_or_else(|| id.into()))
    }

    fn call(&mut self, name: &str, id: &str, input: &Value) -> Option<Ev> {
        if !matches!(name, "Agent" | "Task") || id.is_empty() {
            return None;
        }
        self.known.insert(id.into());
        self.running.insert(id.into());
        Some(Ev::Agent { id: id.into(), name: agent_name(input) })
    }

    /// The result of a call that started one: what it shows instead of the plain output. None: another tool's.
    fn result(&mut self, id: &str, m: &Value, failed: bool, said: &str) -> Option<Vec<Ev>> {
        if !self.known.contains(id) {
            return None;
        }
        if !failed && (self.background.contains(id) || m["tool_use_result"]["status"] == "async_launched") {
            self.background.insert(id.into());
            return Some(vec![]);
        }
        let mut out = vec![];
        if !said.trim().is_empty() && (failed || !self.spoke.contains(id)) {
            out.push(if failed { Ev::Output(said.into()) } else { Ev::Text(said.into()) }.of(Some(id)));
        }
        out.extend(self.end(id, if failed { "failed" } else { "done" }));
        Some(out)
    }

    fn end(&mut self, id: &str, state: &'static str) -> Option<Ev> {
        self.running.remove(id).then(|| Ev::AgentEnd { id: id.into(), state })
    }

    /// Claude Code's messages about its tasks (its background commands are some of them too).
    fn system(&mut self, m: &Value) -> Option<Ev> {
        let task = m["task_id"].as_str()?;
        match m["subtype"].as_str()? {
            "task_started" if m["task_type"] == "local_agent" => {
                let call = m["tool_use_id"].as_str()?.to_string();
                let id = self.tasks.entry(task.into()).or_insert_with(|| call.clone()).clone();
                if id != call {
                    self.same.insert(call, id.clone());
                }
                if m["is_backgrounded"] == json!(true) {
                    self.background.insert(id.clone());
                }
                self.known.insert(id.clone());
                self.running.insert(id.clone()).then(|| Ev::Agent { id, name: agent_name(m) })
            }
            "task_updated" if m["patch"]["is_backgrounded"] == json!(true) => {
                self.background.insert(self.tasks.get(task)?.clone());
                None
            }
            "task_notification" => {
                let id = self.tasks.get(task)?.clone();
                self.end(&id, match m["status"].as_str() { Some("completed") => "done", Some("failed") => "failed", _ => "stopped" })
            }
            _ => None,
        }
    }
}

/// Claude Code sends the instructions a conversation began with for as long as it isn't compacted, whatever
/// it's started with later. A bot's may change any day, so each turn says to send them as they are now.
const SNAPSHOT: &str = "--system-prompt-snapshot";

/// What one of Claude Code's own commands did: most of them end without an answer.
#[derive(Default)]
struct Command {
    printed: String,
    compacted: Option<(u64, u64)>,
    failed: String,
}

impl Command {
    fn heard(&mut self, m: &Value) {
        match (m["type"].as_str(), m["subtype"].as_str()) {
            (Some("system"), Some("compact_boundary")) => {
                let c = &m["compact_metadata"];
                self.compacted = Some((c["pre_tokens"].as_u64().unwrap_or(0), c["post_tokens"].as_u64().unwrap_or(0)));
            }
            (Some("system"), Some("status")) if m["compact_result"].as_str().is_some_and(|r| r != "success") => {
                self.failed = m["compact_error"].as_str().unwrap_or("it didn't say why").into();
            }
            (Some("user"), _) => {
                if let Some(said) = m["message"]["content"].as_str().and_then(|t| t.trim().strip_prefix("<local-command-stdout>")?.strip_suffix("</local-command-stdout>")) {
                    self.printed = said.trim().into();
                }
            }
            _ => {}
        }
    }

    /// Instead of an answer that is empty.
    fn said(self) -> String {
        match self.compacted {
            _ if !self.failed.is_empty() => format!("The conversation couldn't be compacted: {}", self.failed),
            Some((from, to)) if from > to && to > 0 => format!("Compacted this conversation: from about {} to {} tokens.", thousands(from), thousands(to)),
            Some(_) => "Compacted this conversation.".into(),
            None => self.printed,
        }
    }
}

/// 18887 → "19k".
fn thousands(n: u64) -> String {
    if n < 1000 { n.to_string() } else { format!("{}k", (n + 500) / 1000) }
}

/// How long Claude Code may say nothing after an answer, with no agent left, before its input is closed.
const QUIET: std::time::Duration = std::time::Duration::from_secs(120);

/// One turn: what it answered, or why it didn't.
pub async fn turn(t: Turn, on: Arc<dyn Listener>) -> Result<String, Fail> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(&'static str, Value)>();
    let sink: Sink = Arc::new(move |e, v| drop(tx.send((e, v))));
    let mut extra: Vec<String> = runner::without_permission_args(t.args);
    extra.extend(["--append-system-prompt".into(), t.instructions, "--settings".into(), t.settings.to_string(), "--mcp-config".into(), t.mcp.to_string()]);
    let program = t.program.clone().or_else(locate::claude_path);
    if let Some(p) = program
        && locate::knows_flag(&p.to_string_lossy(), SNAPSHOT).await
    {
        extra.extend([SNAPSHOT.into(), "off".into()]);
    }
    if !t.effort.is_empty() {
        extra.extend(["--effort".into(), t.effort]);
    }
    let resumed = t.resume.is_some();
    let spec = Spawn {
        opts: StartOptions { model: t.model, permission_mode: Some(t.mode.into()), resume: t.resume, ..Default::default() },
        prompt_tool: true,
        extra_args: extra,
        close_after_result: true,
        program: t.program,
        env: t.env,
        own_group: true,
        other_login: true,
        at_computer: false,
    };
    let run = spawn_run(sink, &t.cwd, spec).await.map_err(|e| Fail::Other(e.to_string()))?;
    write_to(&run, &user_message(&t.text, &t.images)).await.map_err(|e| Fail::Other(e.to_string()))?;

    let mut tick = tokio::time::interval(std::time::Duration::from_millis(250));
    let mut heard = tokio::time::Instant::now();
    let mut tools: HashMap<String, String> = HashMap::new();
    let mut agents = Agents::default();
    let mut limit: Option<u64> = None;
    let mut result: Option<Value> = None;
    let mut command = Command::default();
    // the mode it really runs in: auto mode isn't there for every login and model
    let mut auto = false;
    let asking = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    loop {
        let (event, v) = tokio::select! {
            m = rx.recv() => match m { Some(m) => m, None => break },
            _ = tick.tick() => {
                let waits = asking.load(std::sync::atomic::Ordering::SeqCst) > 0;
                if on.stopped() || (!waits && heard.elapsed() > STUCK) {
                    if let Some(pid) = runner::run_pid(&run) {
                        super::procs::end_group(pid).await;
                    }
                    let _ = claude_stop(run.clone()).await;
                    return Err(if on.stopped() { Fail::Stopped } else { Fail::Other("Claude Code said nothing for an hour and was stopped".into()) });
                }
                // (its agents ended without the turn that usually follows)
                if !waits && result.is_some() && agents.running.is_empty() && heard.elapsed() > QUIET {
                    runner::end_input(&run).await;
                }
                continue;
            }
        };
        heard = tokio::time::Instant::now();
        if event == "claude-exit" {
            if result.is_none() {
                let why = v["error"].as_str().unwrap_or("Claude Code ended without an answer").to_string();
                if resumed && why.contains("No conversation found") {
                    return Err(Fail::SessionLost);
                }
                return Err(sort(&why, limit));
            }
            break;
        }
        let m = &v["msg"];
        if let Some(id) = m["session_id"].as_str().filter(|s| !s.is_empty()) {
            on.event(Ev::Session(id.into()));
        }
        // what an agent it started does is that one's, never the bot's answer
        let of = agents.of(m);
        let (main, of) = (of.is_none(), of.as_deref());
        if main {
            command.heard(m);
        }
        match m["type"].as_str().unwrap_or("") {
            "system" => {
                if let Some(mode) = m["permissionMode"].as_str() {
                    auto = mode == "auto";
                }
                // (that takes minutes in a long conversation, without a word)
                if m["status"] == "compacting" {
                    on.event(Ev::Activity("Making the conversation shorter (compacting)".into()));
                }
                if let Some(e) = agents.system(m) {
                    on.event(e);
                }
            }
            "assistant" => {
                for b in m["message"]["content"].as_array().into_iter().flatten() {
                    match b["type"].as_str() {
                        Some("tool_use") => {
                            let name = b["name"].as_str().unwrap_or("tool");
                            let id = b["id"].as_str().unwrap_or("");
                            tools.insert(id.into(), name.into());
                            on.event(agents.call(name, id, &b["input"]).unwrap_or_else(|| Ev::Activity(headless::tool_line(name.trim_start_matches("mcp__devcat__"), &b["input"]))).of(of));
                        }
                        Some("text") => {
                            agents.spoke.extend(of.map(String::from));
                            on.event(Ev::Text(b["text"].as_str().unwrap_or("").into()).of(of));
                        }
                        _ => {}
                    }
                }
            }
            "stream_event" if main => {
                if let Some(d) = m["event"]["delta"]["text"].as_str() {
                    on.event(Ev::Delta(d.into()));
                }
            }
            "user" => {
                for b in m["message"]["content"].as_array().into_iter().flatten().filter(|b| b["type"] == "tool_result") {
                    let id = b["tool_use_id"].as_str().unwrap_or("");
                    let name = tools.get(id).cloned().unwrap_or_default();
                    let said = b["content"].as_str().map(String::from).unwrap_or_else(|| b["content"].as_array().into_iter().flatten().filter_map(|c| c["text"].as_str()).filter(|t| !t.starts_with("[Image: source:")).collect::<Vec<_>>().join("\n"));
                    match agents.result(id, m, b["is_error"] == json!(true), &said) {
                        Some(es) => es.into_iter().for_each(|e| on.event(e)),
                        None if !said.trim().is_empty() => on.event(Ev::Output(said).of(of)),
                        None => {}
                    }
                    if !is_picture_tool(&name) {
                        continue;
                    }
                    for i in b["content"].as_array().into_iter().flatten().filter(|c| c["type"] == "image") {
                        if let (Some(mt), Some(data)) = (i["source"]["media_type"].as_str(), i["source"]["data"].as_str()) {
                            on.event(Ev::Image { media_type: mt.into(), data: data.into() });
                        }
                    }
                }
            }
            "rate_limit_event" => {
                let i = &m["rate_limit_info"];
                limit = (i["status"] == "rejected" && i["isUsingOverage"] != json!(true)).then(|| i["resetsAt"].as_u64().unwrap_or(0) * 1000);
            }
            "control_request" if m["request"]["subtype"] == "can_use_tool" => {
                let (run, on, asking, m) = (run.clone(), on.clone(), asking.clone(), m.clone());
                asking.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                tokio::spawn(async move {
                    let r = &m["request"];
                    let (tool, input) = (r["tool_name"].as_str().unwrap_or(""), &r["input"]);
                    let decision = match tool {
                        "AskUserQuestion" => match on.question(input).await {
                            Some(answers) => {
                                let mut input = input.clone();
                                input["answers"] = answers;
                                json!({ "behavior": "allow", "updatedInput": input })
                            }
                            None => json!({ "behavior": "deny", "message": "The user didn't answer. Decide yourself where it's safe, and say what you decided." }),
                        },
                        _ => match on.may(tool, input, auto).await {
                            Ok(()) => json!({ "behavior": "allow" }),
                            Err(why) => json!({ "behavior": "deny", "message": why }),
                        },
                    };
                    let _ = claude_permission(run, m["request_id"].as_str().unwrap_or("").into(), decision).await;
                    asking.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                });
            }
            "result" => result = Some(m.clone()),
            _ => {}
        }
    }
    let r = result.ok_or_else(|| Fail::Other("Claude Code ended without an answer".into()))?;
    let text = r["result"].as_str().unwrap_or_default().to_string();
    if r["is_error"] == json!(true) {
        let errors: Vec<&str> = r["errors"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let why = if text.is_empty() { errors.join("\n") } else { text };
        if resumed && why.contains("No conversation found") {
            return Err(Fail::SessionLost);
        }
        return Err(sort(if why.is_empty() { r["subtype"].as_str().unwrap_or("error") } else { &why }, limit));
    }
    Ok(if text.trim().is_empty() { command.said() } else { text })
}

fn sort(why: &str, limit: Option<u64>) -> Fail {
    if limit.is_some() || limit_said(why) {
        return Fail::Limit { until: limit.filter(|t| *t > 0), why: why.into() };
    }
    if login_said(why) { Fail::Login(why.into()) } else { Fail::Other(why.into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(id: &str) -> Value {
        json!({ "description": format!("Look at {id}"), "prompt": "…" })
    }

    /// As Claude Code 2.1.354 says it.
    #[test]
    fn what_a_command_did() {
        let of = |ms: &[Value]| {
            let mut c = Command::default();
            ms.iter().for_each(|m| c.heard(m));
            c.said()
        };
        let small = json!({ "type": "system", "subtype": "status", "status": null, "compact_result": "success" });
        let cut = json!({ "type": "system", "subtype": "compact_boundary", "compact_metadata": { "trigger": "manual", "pre_tokens": 18887, "post_tokens": 3110 } });
        let out = json!({ "type": "user", "message": { "role": "user", "content": "<local-command-stdout>Compacted </local-command-stdout>" } });
        assert_eq!(of(&[small, cut, out.clone()]), "Compacted this conversation: from about 19k to 3k tokens.");
        assert_eq!(of(&[out]), "Compacted");
        assert_eq!(of(&[json!({ "type": "system", "subtype": "status", "compact_result": "failed", "compact_error": "Not enough messages to compact." })]), "The conversation couldn't be compacted: Not enough messages to compact.");
        assert_eq!(of(&[json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "content": "x" }] } })]), "");
    }

    /// With a real Claude Code (it uses a little quota): a conversation that goes on gets the instructions as they
    /// are now, and `/compact` says what it did. `cargo test --lib real_claude_bot -- --ignored`
    #[tokio::test]
    #[ignore]
    async fn real_claude_bot() {
        #[derive(Default)]
        struct Hears(parking_lot::Mutex<(String, Vec<String>)>);
        #[async_trait::async_trait]
        impl Listener for Hears {
            fn event(&self, e: Ev) {
                match e {
                    Ev::Session(id) => self.0.lock().0 = id,
                    Ev::Activity(t) => self.0.lock().1.push(t),
                    _ => {}
                }
            }
            fn stopped(&self) -> bool {
                false
            }
            async fn may(&self, _: &str, _: &Value, _: bool) -> Result<(), String> {
                Err("no".into())
            }
            async fn question(&self, _: &Value) -> Option<Value> {
                None
            }
        }
        let dir = std::env::temp_dir().join(format!("devcat-real-bot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let on = Arc::new(Hears::default());
        let ask = |text: &str, code: &str| {
            let resume = Some(on.0.lock().0.clone()).filter(|s| !s.is_empty());
            let t = Turn { cwd: dir.to_string_lossy().into(), mode: "manual", text: text.into(), images: vec![], model: Some("haiku".into()), effort: String::new(), instructions: format!("The code word is {code}."), settings: json!({}), mcp: json!({ "mcpServers": {} }), resume, program: None, args: vec![], env: vec![] };
            turn(t, on.clone())
        };
        let q = "What is the code word in your system prompt? Answer with that one word.";
        assert!(ask(q, "APPLE").await.unwrap().contains("APPLE"));
        assert!(ask(q, "BANANA").await.unwrap().contains("BANANA"));
        let said = ask("/compact", "BANANA").await.unwrap();
        assert!(said.starts_with("Compacted this conversation"), "{said}");
        assert!(on.0.lock().1.iter().any(|t| t.contains("compacting")));
        assert!(ask(q, "CHERRY").await.unwrap().contains("CHERRY"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_agent_in_the_background_ends_when_claude_code_says_so() {
        let mut a = Agents::default();
        assert_eq!(a.call("Read", "t0", &json!({})), None);
        assert_eq!(a.call("Agent", "t1", &call("x")), Some(Ev::Agent { id: "t1".into(), name: "Look at x".into() }));
        let started = json!({ "subtype": "task_started", "task_id": "k1", "tool_use_id": "t1", "task_type": "local_agent", "is_backgrounded": true, "description": "Look at x" });
        assert_eq!(a.system(&started), None);
        // the call comes back at once, with a note that is no answer
        assert_eq!(a.result("t1", &json!({}), false, "Async agent launched"), Some(vec![]));
        assert_eq!(a.of(&json!({ "parent_tool_use_id": "t1" })).as_deref(), Some("t1"));
        assert_eq!(a.of(&json!({ "parent_tool_use_id": null })), None);
        assert_eq!(a.system(&json!({ "subtype": "task_notification", "task_id": "k1", "status": "completed" })), Some(Ev::AgentEnd { id: "t1".into(), state: "done" }));
        assert!(a.running.is_empty());
        // the bot writes to it again: the same agent works on, under another call
        let again = json!({ "subtype": "task_started", "task_id": "k1", "tool_use_id": "t9", "task_type": "local_agent", "description": "Look at x" });
        assert_eq!(a.system(&again), Some(Ev::Agent { id: "t1".into(), name: "Look at x".into() }));
        assert_eq!(a.of(&json!({ "parent_tool_use_id": "t9" })).as_deref(), Some("t1"));
    }

    #[test]
    fn an_agent_the_bot_waits_for_ends_with_its_result() {
        let mut a = Agents::default();
        a.call("Task", "t1", &call("x"));
        a.call("Task", "t2", &call("y"));
        a.call("Task", "t3", &call("z"));
        a.spoke.insert("t1".into());
        assert_eq!(a.result("t0", &json!({}), false, "a file"), None);
        assert_eq!(a.result("t1", &json!({}), false, "Found it"), Some(vec![Ev::AgentEnd { id: "t1".into(), state: "done" }]));
        assert_eq!(a.result("t2", &json!({}), false, "Found it"), Some(vec![Ev::Text("Found it".into()).of(Some("t2")), Ev::AgentEnd { id: "t2".into(), state: "done" }]));
        assert_eq!(a.result("t3", &json!({}), true, "Not allowed"), Some(vec![Ev::Output("Not allowed".into()).of(Some("t3")), Ev::AgentEnd { id: "t3".into(), state: "failed" }]));
        // a command left running is no agent
        assert_eq!(a.system(&json!({ "subtype": "task_started", "task_id": "k2", "tool_use_id": "t7", "task_type": "local_bash" })), None);
    }
}
