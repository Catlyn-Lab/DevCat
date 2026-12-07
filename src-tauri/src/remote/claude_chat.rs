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
//!   its phone leaves the chat, or `PHONE_GHOST_GRACE` after the phone disconnects. Its session stays
//!   on disk and can be resumed.
use super::dispatch::{CallResult, arg, expand_home, local_folder};
use super::server::Client;
use crate::claude::StartOptions;
use crate::claude::runner::{self, phone_owner};
use serde_json::{Value, json};
use std::sync::Arc;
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
            let opts = StartOptions { model, permission_mode, resume, fork, provider_id: s("providerId") };
            let id = runner::start(&cwd, opts, &me).await.map_err(|e| json!(e.to_string()))?;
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
            out(runner::claude_send(run, arg(args, "text")?, Some(images)).await)
        }
        "claude_permission" => {
            let run = run_for(client, args, Access::Control)?;
            let request_id: String = arg(args, "requestId")?;
            let request = runner::pending_permission(&run, &request_id).ok_or_else(|| json!("That question was already answered."))?;
            let decision = phone_decision(&request, &arg::<Value>(args, "decision")?).map_err(|e| json!(e))?;
            out(runner::claude_permission(run, request_id, decision).await)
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
