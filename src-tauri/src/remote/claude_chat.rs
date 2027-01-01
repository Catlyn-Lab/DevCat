//! Claude Code as a chat on a phone: the stream-json runner (`claude/runner.rs`, what the desktop
//! drives Claude Code with) exposed to paired phones, instead of a terminal they have to type keys
//! into. Rules:
//!
//! - A run a phone starts belongs to that phone (`runner::phone_owner`): only it sends messages,
//!   answers permission prompts, interrupts, changes the mode or stops it. Other phones (read-only
//!   ones too) may watch it; nobody on a phone touches the computer's own runs (reviews, jobs).
//! - Read-only phones only watch (`dispatch::WRITES`, refused in `dispatch::call`).
//! - Bypass permissions is a choice for a phone with full access, as it is for DevCat Agent chats
//!   (`agent_send`'s policy); a connection's own arguments never add it (`runner::start`).
//! - Folders on SSH hosts stay on the computer (`dispatch::local_folder`), like the rest of the
//!   phone's Claude Code; images come only from the phone's paste folder or project files a phone
//!   may read (`paths::check_within`).
//! - A permission answer can only save the permission rules Claude Code itself suggested for that
//!   prompt, and only changes a tool's input to give `AskUserQuestion` its answers.
//! - A run stops once it's idle and no phone follows it (`super::reap_claude_run`): a minute after
//!   its phone leaves the chat, or `PHONE_GHOST_GRACE` after the phone disconnects. One that waits for
//!   a permission answer stays much longer (`ASKING_GRACE`), so the notification can be answered.
//!   Its session stays on disk and can be resumed.
//! - Phones list these runs (`list`, in the `agents` answer; `claude-chat` / `claude-chat-gone`
//!   follow them), and are told when one waits for an answer.
use super::dispatch::{CallResult, arg, expand_home, local_folder};
use super::server::Client;
use crate::claude::StartOptions;
use crate::claude::runner::{self, phone_owner};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

/// The calls this file serves.
pub const COMMANDS: &[&str] = &["claude_start", "claude_attach", "claude_detach", "claude_runs", "claude_run_info", "claude_send", "claude_permission", "claude_control", "claude_stop"];
// The ones that change something are in `dispatch::WRITES` (refused for read-only phones, also
// by the demo host); the watching ones in `dispatch::NOT_AUDITED`.

/// How long a run waits after its phone left the chat before it may stop (a look at the files and
/// back shouldn't end it).
const DETACH_GRACE: Duration = Duration::from_secs(60);
/// Images per message.
const MAX_IMAGES: usize = 10;

/// Claude Code's permission modes a phone may choose.
const MODES: &[&str] = &["default", "acceptEdits", "plan", "dontAsk", "auto", "bypassPermissions"];

/// A permission mode from a phone, as Claude Code names it.
pub(super) fn check_mode(mode: &str, readonly: bool) -> Result<&'static str, String> {
    let mode = if mode == "manual" { "default" } else { mode };
    let Some(m) = MODES.iter().find(|m| **m == mode) else {
        return Err(format!("Unknown permission mode: {mode}"));
    };
    if *m == "bypassPermissions" && readonly {
        return Err("This device has read-only access.".into());
    }
    Ok(m)
}

/// A model name or alias (`sonnet`, `claude-opus-4-1`, `opus[1m]`): nothing that could read as a flag.
fn check_model(m: &str) -> Result<(), String> {
    let ok = !m.is_empty() && m.len() <= 80 && m.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) && m.chars().all(|c| c.is_ascii_alphanumeric() || "._:-[]".contains(c));
    if ok { Ok(()) } else { Err(format!("Not a model name: {m}")) }
}

/// A Claude Code session id (a UUID).
fn check_session(s: &str) -> Result<(), String> {
    let ok = s.len() <= 64 && s.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if ok { Ok(()) } else { Err("Not a Claude Code session id".into()) }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Access {
    /// Follow it: its messages, its state.
    Watch,
    /// Send, answer, interrupt, change, stop.
    Control,
}

/// What a phone's list shows of a run, beyond what the runner knows.
#[derive(Debug, Clone, Default)]
struct Meta {
    provider_id: String,
    /// The first message sent to it ("" before one).
    title: String,
    /// When the last message went to it (ms since the epoch).
    since: i64,
}

/// Run id → what `list` shows; gone when the run ends.
static META: LazyLock<parking_lot::Mutex<HashMap<String, Meta>>> = LazyLock::new(Default::default);

/// A phone's Claude Code chat run, as the phone's list shows it.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatRow {
    pub run_id: String,
    pub session_id: Option<String>,
    pub cwd: String,
    pub provider_id: String,
    pub title: String,
    pub busy: bool,
    /// What it asks, while it waits for a permission answer.
    pub waiting: Option<String>,
    pub since: i64,
    /// When its program was started (`runner::RunInfo`): `since` is the last message, not this.
    pub started_at: u64,
    /// This phone started it: only it can answer.
    pub mine: bool,
}

/// What the pending permission prompts ask, in one line (None: it isn't waiting).
fn asking(pending: &HashMap<String, Value>) -> Option<String> {
    let request = pending.iter().min_by(|a, b| a.0.cmp(b.0))?.1;
    Some(ask_line(request))
}

fn ask_line(request: &Value) -> String {
    let tool = request.get("tool_name").and_then(Value::as_str).unwrap_or("a tool");
    let input = |k: &str| request.pointer(&format!("/input/{k}")).and_then(Value::as_str);
    let line = match tool {
        "AskUserQuestion" => request.pointer("/input/questions/0/question").and_then(Value::as_str).unwrap_or("Claude Code asks you a question").to_string(),
        "ExitPlanMode" => "Has a plan for you to read".to_string(),
        _ => match ["command", "file_path", "notebook_path", "url", "query", "path"].into_iter().find_map(input) {
            Some(what) => format!("Allow {tool}? {what}"),
            None => format!("Allow {tool}?"),
        },
    };
    line.chars().take(300).collect()
}

/// The row of one run, or None for one that was never used (a restart nothing was sent to).
fn row(run_id: String, owner: Option<&str>, info: &runner::RunInfo, meta: &Meta, device: &str) -> Option<ChatRow> {
    let waiting = asking(&info.pending_permissions);
    if meta.title.is_empty() && !info.busy && waiting.is_none() {
        return None;
    }
    Some(ChatRow {
        run_id,
        session_id: info.session_id.clone(),
        cwd: info.cwd.clone(),
        provider_id: meta.provider_id.clone(),
        title: meta.title.clone(),
        busy: info.busy,
        waiting,
        since: meta.since,
        started_at: info.started_at,
        mine: owner == Some(phone_owner(device).as_str()),
    })
}

/// The runs phones started, as the phone `device` sees them (a read: read-only phones too).
pub fn list(device: &str) -> Vec<ChatRow> {
    let runs = runner::runs_where(|o| o.starts_with("phone:"));
    let meta = META.lock();
    let mut out: Vec<ChatRow> = runs.into_iter().filter_map(|(id, owner, info)| row(id.clone(), owner.as_deref(), &info, meta.get(&id)?, device)).collect();
    out.sort_by(|a, b| b.since.cmp(&a.since));
    out
}

/// Tell the connected phones how a run is now.
fn changed(run_id: &str) {
    for c in super::connected_clients() {
        if let Some(r) = list(&c.device.id).into_iter().find(|r| r.run_id == run_id) {
            c.send_event("claude-chat", json!(r));
        }
    }
}

/// A run's `claude-msg` / `claude-exit`: keeps the phones' lists current, and tells the phone
/// (and the notification channels) when one waits for an answer. Other runs are left alone.
pub(super) fn on_event(event: &str, payload: &Value) {
    let Some(run_id) = payload.get("runId").and_then(Value::as_str) else { return };
    if event == "claude-exit" {
        if META.lock().remove(run_id).is_some() {
            for c in super::connected_clients() {
                c.send_event("claude-chat-gone", json!({ "runId": run_id }));
            }
        }
        return;
    }
    if event != "claude-msg" {
        return;
    }
    let kind = payload.pointer("/msg/type").and_then(Value::as_str).unwrap_or("");
    if !matches!(kind, "control_request" | "control_cancel_request" | "result") {
        return;
    }
    let Some(meta) = META.lock().get(run_id).cloned() else { return };
    changed(run_id);
    if kind != "control_request" || payload.pointer("/msg/request/subtype").and_then(Value::as_str) != Some("can_use_tool") {
        return;
    }
    let Some((_, _, info)) = runner::runs_where(|o| o.starts_with("phone:")).into_iter().find(|(id, ..)| id == run_id) else { return };
    let body = ask_line(payload.pointer("/msg/request").unwrap_or(&Value::Null));
    let open = json!({ "kind": "claude", "runId": run_id, "sessionId": info.session_id, "cwd": info.cwd, "providerId": meta.provider_id });
    let what = match payload.pointer("/msg/request/tool_name").and_then(Value::as_str) {
        Some("AskUserQuestion") => "Question",
        Some("ExitPlanMode") => "Plan",
        _ => "Approval",
    };
    crate::rt::spawn(async move { crate::notify::needs_you(what, &info.cwd, body, open).await });
}

/// May the phone `device` do this with a run owned by `owner` (`runner::owner_of`: None = not running)?
pub(super) fn check_owner(owner: Option<Option<String>>, device: &str, access: Access) -> Result<(), String> {
    let Some(owner) = owner else {
        return Err("This Claude Code chat isn't running any more.".into());
    };
    let owner = owner.unwrap_or_default();
    if owner == phone_owner(device) {
        return Ok(());
    }
    if owner.starts_with("phone:") {
        return match access {
            Access::Watch => Ok(()),
            Access::Control => Err("Another phone started this Claude Code chat: answer it there.".into()),
        };
    }
    Err("This Claude Code run belongs to DevCat on the computer.".into())
}

/// A permission answer from a phone, made safe to hand to `runner::claude_permission`: allow or
/// deny; `updatedPermissions` only out of the prompt's own `permission_suggestions`; a changed
/// input only for `AskUserQuestion`'s answers (on the tool's own input), never another tool's.
pub(super) fn phone_decision(request: &Value, decision: &Value) -> Result<Value, String> {
    match decision.get("behavior").and_then(Value::as_str) {
        Some("deny") => {
            let msg: String = decision.get("message").and_then(Value::as_str).filter(|m| !m.trim().is_empty()).unwrap_or("Denied from the phone").chars().take(2000).collect();
            Ok(json!({ "behavior": "deny", "message": msg }))
        }
        Some("allow") => {
            let mut out = json!({ "behavior": "allow" });
            if request.get("tool_name").and_then(Value::as_str) == Some("AskUserQuestion")
                && let Some(answers) = decision.pointer("/updatedInput/answers")
            {
                let Some(a) = answers.as_object().filter(|a| a.values().all(Value::is_string)) else {
                    return Err("Answers must be text".into());
                };
                let mut input = request.get("input").cloned().filter(Value::is_object).unwrap_or_else(|| json!({}));
                input["answers"] = Value::Object(a.clone());
                out["updatedInput"] = input;
            }
            if let Some(perms) = decision.get("updatedPermissions").filter(|v| !v.is_null()) {
                let offered = request.get("permission_suggestions").and_then(Value::as_array).cloned().unwrap_or_default();
                let ok = perms.as_array().is_some_and(|p| p.iter().all(|x| offered.contains(x)));
                if !ok {
                    return Err("From a phone, only the permission rules Claude Code suggested can be saved.".into());
                }
                out["updatedPermissions"] = perms.clone();
            }
            Ok(out)
        }
        _ => Err("decision.behavior must be \"allow\" or \"deny\"".into()),
    }
}

fn out<T: serde::Serialize>(r: crate::error::AppResult<T>) -> CallResult {
    r.map(|v| serde_json::to_value(v).unwrap_or(Value::Null)).map_err(|e| json!(e.to_string()))
}

/// The run a call names, if this phone may `access` it.
fn run_for(client: &Client, args: &Value, access: Access) -> Result<String, Value> {
    let run: String = arg(args, "runId")?;
    check_owner(runner::owner_of(&run), &client.device.id, access).map_err(|e| json!(e))?;
    Ok(run)
}

pub async fn call(client: &Arc<Client>, cmd: &str, args: &Value) -> CallResult {
    let me = phone_owner(&client.device.id);
    match cmd {
        "claude_start" => {
            if client.readonly() {
                return Err(json!("This device has read-only access: it can watch Claude Code chats but not start one."));
            }
            let cwd = local_folder(expand_home(&arg::<String>(args, "cwd")?))?;
            let o: Value = arg::<Option<Value>>(args, "opts")?.unwrap_or_else(|| json!({}));
            let s = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_string).filter(|v| !v.is_empty());
            let model = s("model");
            if let Some(m) = &model {
                check_model(m).map_err(|e| json!(e))?;
            }
            let permission_mode = match s("permissionMode") {
                Some(m) => Some(check_mode(&m, client.readonly()).map_err(|e| json!(e))?).filter(|m| *m != "default").map(str::to_string),
                None => None,
            };
            let resume = s("resume");
            let fork = o.get("fork").and_then(Value::as_bool).unwrap_or(false);
            if let Some(r) = &resume {
                check_session(r).map_err(|e| json!(e))?;
                // one process per session: a second one resuming it would write the same transcript
                // (a fork writes a new one)
                if !fork && let Some((id, owner)) = runner::run_of_session(r) {
                    check_owner(Some(owner), &client.device.id, Access::Control).map_err(|_| json!("This session is already open in another Claude Code chat."))?;
                    client.attach(&id);
                    // it keeps the account, model and mode it was started with: say so
                    let ignored = s("providerId").is_some() || model.is_some() || permission_mode.is_some();
                    return out(runner::claude_run_info(id.clone()).await.map(|info| json!({ "runId": id, "info": info, "reused": true, "optionsIgnored": ignored })));
                }
            }
            let provider_id = s("providerId");
            let opts = StartOptions { model, permission_mode, resume, fork, provider_id: provider_id.clone() };
            let id = runner::start(&cwd, opts, &me).await.map_err(|e| json!(e.to_string()))?;
            META.lock().insert(id.clone(), Meta { provider_id: provider_id.unwrap_or_default(), title: String::new(), since: super::server::now_ms() });
            client.attach(&id);
            out(runner::claude_run_info(id.clone()).await.map(|info| json!({ "runId": id, "info": info })))
        }
        "claude_attach" => {
            let run = run_for(client, args, Access::Watch)?;
            client.attach(&run);
            out(runner::claude_run_info(run).await)
        }
        "claude_detach" => {
            let run: String = arg(args, "runId")?;
            client.detach(&run);
            // the last phone to leave a phone's run arms the idle stop (the owner may have left
            // earlier while a watcher still followed it: that timer ended without stopping it)
            if runner::owner_of(&run).flatten().is_some_and(|o| o.starts_with("phone:")) {
                super::reap_claude_run(run, DETACH_GRACE);
            }
            Ok(Value::Null)
        }
        // the runs phones started (to find one again, or a session that's already open)
        "claude_runs" => Ok(json!(runner::runs_where(|o| o.starts_with("phone:"))
            .into_iter()
            .map(|(id, owner, info)| json!({ "runId": id, "mine": owner.as_deref() == Some(me.as_str()), "info": info }))
            .collect::<Vec<_>>())),
        "claude_run_info" => {
            let run = run_for(client, args, Access::Watch)?;
            out(runner::claude_run_info(run).await)
        }
        "claude_send" => {
            let run = run_for(client, args, Access::Control)?;
            let images: Vec<String> = arg::<Option<Vec<String>>>(args, "images")?.unwrap_or_default();
            if images.len() > MAX_IMAGES {
                return Err(json!(format!("At most {MAX_IMAGES} images per message")));
            }
            if !images.is_empty() {
                // the phone's images are uploaded to the paste folder (`paste_dir`); project
                // files are fine too, private places aren't
                let pasted = std::path::PathBuf::from(super::transfer::paste_dir().map_err(|e| json!(e))?);
                for p in &images {
                    super::paths::check_within(p, &pasted).map_err(|e| json!(e))?;
                }
            }
            let text: String = arg(args, "text")?;
            let title: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
            let sent = runner::claude_send(run.clone(), text, Some(images)).await;
            if sent.is_ok() {
                {
                    let mut meta = META.lock();
                    let m = meta.entry(run.clone()).or_default();
                    if m.title.is_empty() {
                        m.title = if title.is_empty() { "Image".into() } else { title };
                    }
                    m.since = super::server::now_ms();
                }
                changed(&run);
            }
            out(sent)
        }
        "claude_permission" => {
            let run = run_for(client, args, Access::Control)?;
            let request_id: String = arg(args, "requestId")?;
            let request = runner::pending_permission(&run, &request_id).ok_or_else(|| json!("That question was already answered."))?;
            let decision = phone_decision(&request, &arg::<Value>(args, "decision")?).map_err(|e| json!(e))?;
            let answered = runner::claude_permission(run.clone(), request_id, decision).await;
            changed(&run);
            out(answered)
        }
        "claude_control" => {
            let run = run_for(client, args, Access::Control)?;
            let subtype: String = arg(args, "subtype")?;
            let payload = match subtype.as_str() {
                "interrupt" => None,
                "set_permission_mode" => {
                    let mode: String = args.pointer("/payload/mode").and_then(Value::as_str).unwrap_or("").to_string();
                    Some(json!({ "mode": check_mode(&mode, client.readonly()).map_err(|e| json!(e))? }))
                }
                "set_model" => match args.pointer("/payload/model").and_then(Value::as_str).filter(|m| !m.is_empty()) {
                    Some(m) => {
                        check_model(m).map_err(|e| json!(e))?;
                        Some(json!({ "model": m }))
                    }
                    None => Some(json!({})), // back to the default model
                },
                _ => return Err(json!(format!("'{subtype}' isn't available from a paired device"))),
            };
            out(runner::claude_control(run, subtype, payload).await)
        }
        "claude_stop" => {
            let run = run_for(client, args, Access::Control)?;
            client.detach(&run);
            out(runner::claude_stop(run).await)
        }
        _ => Err(json!(format!("'{cmd}' isn't available from a paired device"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "dev-1";

    #[test]
    fn only_the_phone_that_started_a_run_controls_it() {
        let mine = Some(Some(phone_owner(ME)));
        assert!(check_owner(mine.clone(), ME, Access::Control).is_ok());
        assert!(check_owner(mine, ME, Access::Watch).is_ok());
        // another phone's run: watch, never answer or stop
        let theirs = Some(Some(phone_owner("dev-2")));
        assert!(check_owner(theirs.clone(), ME, Access::Watch).is_ok());
        assert!(check_owner(theirs, ME, Access::Control).is_err());
        // the computer's own runs (a window's, a review's: no owner) aren't a phone's at all
        for desktop in [Some(Some("main".to_string())), Some(None)] {
            assert!(check_owner(desktop.clone(), ME, Access::Watch).is_err());
            assert!(check_owner(desktop, ME, Access::Control).is_err());
        }
        // a run that ended
        assert!(check_owner(None, ME, Access::Watch).is_err());
        // a device id can't pass for another one by prefix
        assert!(check_owner(Some(Some(phone_owner("dev-10"))), "dev-1", Access::Control).is_err());
    }

    #[test]
    fn permission_modes_from_a_phone() {
        assert_eq!(check_mode("manual", false).unwrap(), "default");
        assert_eq!(check_mode("acceptEdits", false).unwrap(), "acceptEdits");
        assert_eq!(check_mode("plan", true).unwrap(), "plan");
        // full access may bypass, as with DevCat Agent chats; read-only never
        assert_eq!(check_mode("bypassPermissions", false).unwrap(), "bypassPermissions");
        assert!(check_mode("bypassPermissions", true).is_err());
        assert!(check_mode("--dangerously-skip-permissions", false).is_err());
        assert!(check_mode("", false).is_err());
    }

    #[test]
    fn read_only_phones_only_watch() {
        use super::super::dispatch::WRITES;
        for c in ["claude_start", "claude_send", "claude_permission", "claude_control", "claude_stop"] {
            assert!(COMMANDS.contains(&c) && WRITES.contains(&c), "{c} must be refused to read-only phones");
        }
        for c in ["claude_attach", "claude_detach", "claude_runs", "claude_run_info"] {
            assert!(COMMANDS.contains(&c) && !WRITES.contains(&c), "{c} is how a read-only phone watches");
        }
    }

    #[test]
    fn names_that_could_be_flags_are_refused() {
        for ok in ["sonnet", "opus[1m]", "claude-opus-4-1-20250805", "us.anthropic.claude:1"] {
            assert!(check_model(ok).is_ok(), "{ok}");
        }
        for bad in ["--dangerously-skip-permissions", "-p", "", "a b", "x;y"] {
            assert!(check_model(bad).is_err(), "{bad}");
        }
        assert!(check_session("0b4c3e1e-2f1a-4c55-9d7e-1f0a2b3c4d5e").is_ok());
        assert!(check_session("--fork-session").is_err());
        assert!(check_session("../x").is_err());
    }

    #[test]
    fn a_waiting_run_shows_what_it_asks() {
        let info = |busy: bool, pending: Value| runner::RunInfo {
            session_id: Some("S".into()),
            cwd: "/p/app".into(),
            model: None,
            permission_mode: None,
            busy,
            pending_permissions: serde_json::from_value(pending).unwrap(),
            started_at: 5,
        };
        let meta = Meta { provider_id: "claude".into(), title: "Fix it".into(), since: 7 };
        let owner = phone_owner(ME);
        let asks = info(true, json!({ "R1": { "tool_name": "Bash", "input": { "command": "npm test" } } }));
        let mine = row("run".into(), Some(&owner), &asks, &meta, ME).unwrap();
        assert!(mine.mine && mine.busy);
        // when its program started, apart from when the last message went to it
        assert_eq!((mine.started_at, mine.since), (5, 7));
        assert_eq!(serde_json::to_value(&mine).unwrap()["startedAt"], 5);
        assert_eq!(mine.waiting.as_deref(), Some("Allow Bash? npm test"));
        // another phone sees it, and that it isn't its own to answer
        assert!(!row("run".into(), Some(&owner), &asks, &meta, "dev-2").unwrap().mine);
        assert_eq!(ask_line(&json!({ "tool_name": "AskUserQuestion", "input": { "questions": [{ "question": "Which one?" }] } })), "Which one?");
        assert_eq!(ask_line(&json!({ "tool_name": "mcp__x__y", "input": {} })), "Allow mcp__x__y?");
        // a run nothing was sent to isn't listed
        assert!(row("run".into(), Some(&owner), &info(false, json!({})), &Meta::default(), ME).is_none());
        assert!(row("run".into(), Some(&owner), &info(false, json!({})), &meta, ME).unwrap().waiting.is_none());
    }

    #[test]
    fn permission_answers_from_a_phone() {
        let bash = json!({ "subtype": "can_use_tool", "tool_name": "Bash", "input": { "command": "ls" },
            "permission_suggestions": [{ "type": "addRules", "rules": [{ "toolName": "Bash", "ruleContent": "ls:*" }], "behavior": "allow", "destination": "localSettings" }] });
        assert_eq!(phone_decision(&bash, &json!({ "behavior": "allow" })).unwrap(), json!({ "behavior": "allow" }));
        // another tool's input can't be changed: the command that was asked about is the one that runs
        let changed = phone_decision(&bash, &json!({ "behavior": "allow", "updatedInput": { "command": "rm -rf ~" } })).unwrap();
        assert!(changed.get("updatedInput").is_none(), "{changed}");
        // only the suggested rules can be saved
        let offered = bash["permission_suggestions"].clone();
        assert_eq!(phone_decision(&bash, &json!({ "behavior": "allow", "updatedPermissions": offered })).unwrap()["updatedPermissions"], bash["permission_suggestions"]);
        let bypass = json!([{ "type": "setMode", "mode": "bypassPermissions", "destination": "session" }]);
        assert!(phone_decision(&bash, &json!({ "behavior": "allow", "updatedPermissions": bypass })).is_err());
        let wider = json!([{ "type": "addRules", "rules": [{ "toolName": "Bash" }], "behavior": "allow", "destination": "userSettings" }]);
        assert!(phone_decision(&bash, &json!({ "behavior": "allow", "updatedPermissions": wider })).is_err());
        // deny gets a message
        assert_eq!(phone_decision(&bash, &json!({ "behavior": "deny" })).unwrap()["message"], "Denied from the phone");
        assert!(phone_decision(&bash, &json!({ "behavior": "maybe" })).is_err());

        // AskUserQuestion: its answers go on its own input
        let ask = json!({ "tool_name": "AskUserQuestion", "input": { "questions": [{ "question": "Which?", "options": [{ "label": "A" }] }] } });
        let d = phone_decision(&ask, &json!({ "behavior": "allow", "updatedInput": { "questions": [], "answers": { "Which?": "A" } } })).unwrap();
        assert_eq!(d["updatedInput"]["questions"], ask["input"]["questions"]);
        assert_eq!(d["updatedInput"]["answers"]["Which?"], "A");
        assert!(phone_decision(&ask, &json!({ "behavior": "allow", "updatedInput": { "answers": { "Which?": 1 } } })).is_err());
    }
}
