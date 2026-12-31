//! Claude Code working as a bot (`bots/`): one turn over the stream-json protocol, whose tool
//! calls DevCat allows, refuses or asks the user about (`bots::rules::decide`).
use super::runner::{Sink, Spawn, claude_permission, claude_stop, spawn_run, user_message, write_to};
use super::*;
use crate::bots::harness::{Ev, Fail, Listener, STUCK, limit_said, login_said};
use serde_json::{Value, json};
use std::collections::HashMap;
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

/// One turn: what it answered, or why it didn't.
pub async fn turn(t: Turn, on: Arc<dyn Listener>) -> Result<String, Fail> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(&'static str, Value)>();
    let sink: Sink = Arc::new(move |e, v| drop(tx.send((e, v))));
    let mut extra: Vec<String> = runner::without_permission_args(t.args);
    extra.extend(["--append-system-prompt".into(), t.instructions, "--settings".into(), t.settings.to_string(), "--mcp-config".into(), t.mcp.to_string()]);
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
    let mut limit: Option<u64> = None;
    let mut result: Option<Value> = None;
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
        // what a helper says is its own: only its tools show
        let main = m["parent_tool_use_id"].is_null();
        match m["type"].as_str().unwrap_or("") {
            "system" => {
                if let Some(mode) = m["permissionMode"].as_str() {
                    auto = mode == "auto";
                }
            }
            "assistant" => {
                for b in m["message"]["content"].as_array().into_iter().flatten() {
                    match b["type"].as_str() {
                        Some("tool_use") => {
                            let name = b["name"].as_str().unwrap_or("tool");
                            tools.insert(b["id"].as_str().unwrap_or("").into(), name.into());
                            on.event(Ev::Activity(headless::tool_line(name.trim_start_matches("mcp__devcat__"), &b["input"])));
                        }
                        Some("text") if main => on.event(Ev::Text(b["text"].as_str().unwrap_or("").into())),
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
                    let name = tools.get(b["tool_use_id"].as_str().unwrap_or("")).cloned().unwrap_or_default();
                    let said = b["content"].as_str().map(String::from).unwrap_or_else(|| b["content"].as_array().into_iter().flatten().filter_map(|c| c["text"].as_str()).filter(|t| !t.starts_with("[Image: source:")).collect::<Vec<_>>().join("\n"));
                    if !said.trim().is_empty() {
                        on.event(Ev::Output(said));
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
    Ok(text)
}

fn sort(why: &str, limit: Option<u64>) -> Fail {
    if limit.is_some() || limit_said(why) {
        return Fail::Limit { until: limit.filter(|t| *t > 0), why: why.into() };
    }
    if login_said(why) { Fail::Login(why.into()) } else { Fail::Other(why.into()) }
}
