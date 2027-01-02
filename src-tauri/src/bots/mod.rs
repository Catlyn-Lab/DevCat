//! The user's bots: agents that work by themselves in a project, day and night, each with what
//! it's responsible for, its rules, AI accounts in the order it uses them, and a chat (sidebar →
//! Bots, DevCat Mobile). Every project has an Admin, which makes the others in a normal chat.
//!
//! They're worked in a process of their own (`host.rs`, `devcat bots`), so they go on when DevCat
//! is closed. This file is DevCat's side: what the window and paired devices may ask, the events
//! passed on to them, notifications, and the talk between the user's computers (`sync.rs`).
pub mod browser;
pub mod client;
pub mod engine;
pub mod find;
pub mod harness;
pub mod host;
pub mod model;
pub mod rules;
pub mod service;
pub mod store;
pub mod sync;
pub mod telegram;
pub mod tools;
pub mod topics;

use crate::error::{AppError, AppResult};
use model::Bot;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// `--mcp-config` for a bot's agent.
pub fn mcp_config(b: &Bot) -> AppResult<Value> {
    crate::mcp_sync::bot_config(&b.id, &b.project_id, Path::new(&b.folder))
}

/// How a bot's agent runs its DevCat tools in a shell, up to the tool's name.
pub fn shell_call(b: &Bot) -> String {
    let quote = |s: &str| if cfg!(windows) { format!("& \"{s}\"") } else { format!("'{}'", s.replace('\'', "'\\''")) };
    let argv = client::data().ok().and_then(|d| service::argv(d).ok()).unwrap_or_default();
    let exe = argv.first().cloned().unwrap_or_else(|| "devcat".into());
    let dir = argv.last().map(|d| if cfg!(windows) { format!("\"{d}\"") } else { quote(d) }).unwrap_or_default();
    format!("{} bot --bot {} --data-dir {dir}", quote(&exe), b.id)
}

/// What the window asks of its own bots.
const WINDOW: &[&str] = &[
    "state", "chat", "log", "file", "file_path", "attach", "send", "hand_over", "answer", "stop", "cancel", "admin", "set", "change", "undo", "delete", "settings", "telegram_token", "telegram_code", "telegram_allow",
    "telegram_remove", "topic", "topic_save", "topic_delete", "find", "connect", "service", "service_power", "service_take", "copy_rules",
];
/// What a paired phone or computer may look at.
const DEVICE_READ: &[&str] = &["state", "chat", "topic", "log", "file"];
/// What one with full access may do: talk, answer, stop, switch a bot or its notifications off, say how
/// often Telegram reminds (`remind`: nothing else of a bot's Telegram), set up topics, delete a bot (a computer without a window, like one with `devcat serve`, has no other way). How
/// bots are set up (accounts, rules, Telegram, the login service) stays at the computer; a rule
/// changes from a phone by saying yes to the Admin's card.
const DEVICE_WRITE: &[&str] = &["send", "hand_over", "answer", "stop", "cancel", "admin", "pause", "notify", "remind", "topic_save", "topic_delete", "delete"];

fn empty() -> Value {
    json!({ "bots": [], "jobs": [], "topics": [], "waiting": [], "limits": {}, "settings": engine::Settings::default(), "others": [], "keptAlive": false, "running": false, "version": env!("DEVCAT_VERSION") })
}

async fn ask(cmd: &str, args: Value) -> AppResult<Value> {
    // nobody uses bots here: no process for a look
    if cmd == "state" && !client::any() {
        return Ok(empty());
    }
    let r = client::call(cmd, args).await;
    if matches!(cmd, "admin" | "connect") {
        WAKE.notify_one();
    }
    r
}

/// The window asks something of the bots here, or (`computer`) of a paired computer's.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn bots_call(computer: Option<String>, cmd: String, args: Option<Value>) -> AppResult<Value> {
    let args = args.unwrap_or_else(|| json!({}));
    if let Some(c) = computer {
        let call = if DEVICE_READ.contains(&cmd.as_str()) {
            "bots_read"
        } else if DEVICE_WRITE.contains(&cmd.as_str()) {
            "bots_write"
        } else {
            return Err(AppError::msg("That's set up on the computer the bot runs on"));
        };
        return crate::computers::bots(&c, call, json!({ "cmd": cmd, "args": args })).await.map_err(AppError::msg);
    }
    if !WINDOW.contains(&cmd.as_str()) {
        return Err(AppError::msg(format!("The bots don't know \"{cmd}\"")));
    }
    ask(&cmd, args).await
}

/// A paired phone or computer (`via`) asks something (`remote/dispatch.rs`). `may_read`: whether it
/// may read a file of this computer (for what it attaches).
pub async fn from_device(write: bool, via: &str, cmd: &str, mut args: Value, may_read: impl Fn(&str) -> bool) -> AppResult<Value> {
    if !(if write { DEVICE_WRITE } else { DEVICE_READ }).contains(&cmd) {
        return Err(AppError::msg("That's set up on the computer the bot runs on"));
    }
    if !args.is_object() {
        args = json!({});
    }
    args["via"] = json!(via);
    if cmd == "send" && args["files"].as_array().into_iter().flatten().any(|f| !f.as_str().is_some_and(&may_read)) {
        return Err(AppError::msg("One of the files can't be read from here"));
    }
    match cmd {
        // its Admin, for a project DevCat has (never a folder the device names)
        "admin" => {
            let id = args["projectId"].as_str().unwrap_or("");
            let p = crate::projects::ProjectStore::new(client::data()?.clone()).list()?.into_iter().find(|p| p.id == id && !p.closed).ok_or_else(|| AppError::msg("That project isn't on the computer"))?;
            let folder = p.folders.iter().find(|f| Path::new(f).is_dir()).ok_or_else(|| AppError::msg("Give the project a folder in DevCat on the computer first"))?;
            ask("admin", json!({ "projectId": p.id, "project": p.name, "folder": folder, "accounts": [] })).await
        }
        "pause" => ask("set", json!({ "bot": args["bot"], "patch": { "paused": args["paused"] == json!(true) } })).await,
        "notify" => {
            let mut patch = json!({});
            for k in ["notify", "notifyBots"] {
                if !args[k].is_null() {
                    patch[k] = args[k].clone();
                }
            }
            ask("settings", json!({ "patch": patch })).await
        }
        "state" => {
            let mut v = ask("state", args).await?;
            for b in v["bots"].as_array_mut().into_iter().flatten() {
                // (who the bot talks to on Telegram is the computer's business)
                let t = b["telegram"].take();
                b["telegram"] = json!({ "enabled": t["enabled"], "username": t["username"], "linked": t["chat"].as_str().is_some_and(|c| !c.is_empty()), "sendQuestions": t["sendQuestions"], "remind": t["remind"] });
                b["telegramNow"] = Value::Null;
            }
            // the bots of the other computers: who they are, nothing to reach them by (a device talks
            // only to the computer it's paired with)
            let named = |b: &Value| json!({ "name": b["name"], "role": b["role"], "project": b["project"], "status": b["status"], "admin": b["admin"] });
            v["others"] = v["others"].as_array().into_iter().flatten().map(|o| json!({ "computer": "", "name": o["name"], "heardAt": o["heardAt"], "waiting": 0, "bots": o["bots"].as_array().into_iter().flatten().map(named).collect::<Vec<_>>() })).collect();
            Ok(v)
        }
        _ => ask(cmd, args).await,
    }
}

/// Another computer of the user tells what its bots are and hands over work (`sync.rs`).
pub async fn from_computer(id: &str, name: &str, said: Value) -> AppResult<Value> {
    if !client::any() {
        return Ok(json!({ "bots": [], "items": [], "have": [] }));
    }
    client::call("sync_serve", json!({ "computer": id, "name": name, "said": said })).await
}

static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// DevCat (or `devcat serve`) runs: follow the bots, tell the window and the devices, notify.
pub fn init(data: PathBuf) {
    client::init(data);
    crate::rt::spawn(async {
        loop {
            if client::any() {
                if let Err(e) = client::follow(heard).await {
                    eprintln!("bots: {e}");
                    tokio::time::sleep(Duration::from_secs(20)).await;
                }
                heard(json!({ "type": "state" }));
                tokio::time::sleep(Duration::from_secs(1)).await;
            } else {
                tokio::select! {
                    _ = WAKE.notified() => {}
                    _ = tokio::time::sleep(Duration::from_secs(30)) => {}
                }
            }
        }
    });
    crate::rt::spawn(exchange());
}

fn heard(v: Value) {
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    match v["type"].as_str() {
        Some("notify") => {
            let (title, text, open, needs) = (s("title"), s("text"), v["open"].clone(), v["needsYou"] == json!(true));
            crate::rt::spawn(async move { crate::notify::bot(title, text, needs, open).await });
        }
        // (every step of an agent: for a window that shows the details, too much for a phone)
        Some("step") => crate::events::window_sink()("bots-step", v),
        Some(_) => crate::events::emit("bots-event", v),
        None => {}
    }
}

/// Tell the paired computers about the bots here, and take what theirs have for them.
async fn exchange() {
    let mut have: HashMap<String, Vec<String>> = HashMap::new();
    loop {
        let mut again = false;
        for (id, name) in crate::computers::full_access_online() {
            let said = if client::any() { client::call("sync_say", json!({ "computer": id, "have": have.get(&id) })).await } else { Ok(json!({ "bots": [], "items": [], "have": [] })) };
            let Ok(said) = said else { continue };
            // (one that is too old, or gone meanwhile, is asked again next time)
            let Ok(answer) = crate::computers::bots(&id, "bots_sync", json!({ "said": said })).await else { continue };
            if !client::any() {
                continue;
            }
            if let Ok(got) = client::call("sync_hear", json!({ "computer": id, "name": name, "said": answer })).await {
                let got: Vec<String> = serde_json::from_value(got).unwrap_or_default();
                again |= !got.is_empty();
                have.insert(id, got);
            }
        }
        // (what came in is confirmed at once)
        tokio::time::sleep(Duration::from_secs(if again { 1 } else { 15 })).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_never_set_bots_up() {
        for cmd in ["set", "change", "undo", "settings", "telegram_token", "telegram_code", "telegram_allow", "telegram_remove", "find", "connect", "service", "service_power", "service_take", "copy_rules", "file_path", "attach", "tool", "agent_tool", "sync_hear", "restart"] {
            assert!(!DEVICE_READ.contains(&cmd) && !DEVICE_WRITE.contains(&cmd), "{cmd}");
        }
        // what only the bots' own tools and DevCat's own side ask
        for cmd in ["tool", "agent_tool", "sync_say", "sync_hear", "sync_serve", "restart"] {
            assert!(!WINDOW.contains(&cmd), "{cmd}");
        }
    }
}
