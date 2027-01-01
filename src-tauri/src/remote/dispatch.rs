//! What a paired phone may call. This table is the allowlist: anything not listed here is
//! refused. Read-only phones get only the reads (and read-only queries). Secrets never go out:
//! `get_connection` (it returns passwords) and file writes aren't exposed at all.
use super::server::Client;
use crate::commands;
use crate::events::Owner;
use crate::state::St;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::sync::Arc;

pub type CallResult = Result<Value, Value>;

pub(super) fn arg<T: DeserializeOwned>(args: &Value, name: &str) -> Result<T, Value> {
    serde_json::from_value(args.get(name).cloned().unwrap_or(Value::Null)).map_err(|e| json!(format!("bad argument {name}: {e}")))
}

/// Chats a phone started and the computer already got `remote-chat-opened` for.
static ANNOUNCED_CHATS: std::sync::LazyLock<parking_lot::Mutex<std::collections::HashSet<String>>> = std::sync::LazyLock::new(Default::default);
/// Terminals a device resized that it didn't start: pty id → (device, own columns, own rows).
/// A computer (Computers) gives a terminal of this computer's window its own size while it shows
/// it; the window's size comes back when it leaves it or disconnects (`restore_sizes`).
static PHONE_SIZED: std::sync::LazyLock<parking_lot::Mutex<SizedMap>> = std::sync::LazyLock::new(Default::default);
/// Terminals a device started: pty id → its device id. Only that device may size it when it is a
/// phone (`may_resize`).
static OPENED_BY: std::sync::LazyLock<parking_lot::Mutex<std::collections::HashMap<String, String>>> = std::sync::LazyLock::new(Default::default);

/// A device resized a terminal it didn't start: its size before, to put back later.
async fn restore_size(pty: &str, device: &str) {
    let own = take_own_size(&mut PHONE_SIZED.lock(), pty, device);
    if let Some((cols, rows)) = own {
        let _ = crate::claude::pty::resize(pty, cols, rows);
    }
}

/// One terminal of the `agents` answer, with what a device needs to know before it ends it
/// (Computers asks before it ends a terminal that isn't its own): `mine`, whether this device started
/// it, and `viewers`, the other devices that show it now. Hosts before 0.40 send neither.
fn terminal_for(info: &crate::claude::pty::PtyInfo, device: &str, opened_by: Option<&str>, viewers: Vec<String>) -> Value {
    let mut v = json!(info);
    v["mine"] = json!(opened_by == Some(device));
    v["viewers"] = json!(viewers);
    v
}

/// The names of the other devices among `clients` (device id, name, shows it) that show a terminal.
fn other_viewers(clients: impl Iterator<Item = (String, String, bool)>, device: &str) -> Vec<String> {
    let mut seen = std::collections::BTreeMap::new();
    for (id, name, shows) in clients {
        if shows && id != device {
            seen.insert(id, name);
        }
    }
    seen.into_values().collect()
}

/// This computer's terminals, as `client` sees them.
fn terminals_for(client: &Client) -> Vec<Value> {
    let clients = super::connected_clients();
    let opened = OPENED_BY.lock().clone();
    crate::claude::pty::list()
        .iter()
        .map(|t| {
            let viewers = other_viewers(clients.iter().map(|c| (c.device.id.clone(), c.device.name.clone(), c.is_attached(&t.id))), &client.device.id);
            terminal_for(t, &client.device.id, opened.get(&t.id).map(String::as_str), viewers)
        })
        .collect()
}

type SizedMap = std::collections::HashMap<String, (String, u16, u16)>;

/// `device` resizes `pty` to `want`; `own`: the size to put back later (`own_size_to_keep`).
/// The first resize keeps the size from before; the device that resized it last puts it back (one
/// that left earlier must not, while another still shows it); asking for that size again leaves
/// nothing to put back.
fn note_resize(sized: &mut SizedMap, pty: &str, device: &str, own: Option<(u16, u16)>, want: (u16, u16)) {
    let Some((cols, rows)) = own else { return };
    let e = sized.entry(pty.to_string()).or_insert((device.to_string(), cols, rows));
    e.0 = device.to_string();
    if (e.1, e.2) == want {
        sized.remove(pty);
    }
}

/// `device` stopped showing `pty`: the size to put back, if it is the one that resized it last.
fn take_own_size(sized: &mut SizedMap, pty: &str, device: &str) -> Option<(u16, u16)> {
    match sized.get(pty) {
        Some((d, ..)) if d == device => sized.remove(pty).map(|(_, c, r)| (c, r)),
        _ => None,
    }
}

/// A device disconnected: every terminal it resized gets its own size back.
/// `still_shown`: a terminal another live connection of the same device still shows (a reconnect
/// made a new connection before the old one timed out): its size stays.
pub async fn restore_sizes(device: &str, still_shown: impl Fn(&str) -> bool) {
    let ptys: Vec<String> = PHONE_SIZED.lock().iter().filter(|(_, (d, ..))| d == device).map(|(k, _)| k.clone()).collect();
    for p in ptys {
        if !still_shown(&p) {
            restore_size(&p, device).await;
        }
    }
}

/// The window resized a terminal itself: that is its size now, nothing older is put back.
pub fn window_resized(pty: &str) {
    PHONE_SIZED.lock().remove(pty);
}

/// The origin of a terminal a device starts: a computer's DevCat (Computers) is not a phone, so a
/// phone never takes such a terminal for its own (DevCat Mobile sizes the "phone:" ones to its screen).
fn device_origin(computer: bool, name: &str) -> String {
    if computer { format!("computer:{name}") } else { format!("phone:{name}") }
}

/// Who may give a terminal its size: another computer's DevCat always (the computer that shows it
/// keeps its size), a phone only for a terminal it started itself. A phone shows the others at the
/// size they have (it follows `pty-resize`); before this rule an older phone resized every
/// terminal to its screen, and the computer that showed it got the phone's narrow width.
fn may_resize(computer: bool, device: &str, opened_by: Option<&str>) -> bool {
    computer || opened_by == Some(device)
}

/// What to remember when a device resizes a terminal: `Some` (its size before) when the device
/// did not start it (the window, or another device, shows it at that size and wants it back when
/// the device leaves); none for the device's own terminal (it owns the size).
fn own_size_to_keep(opener: bool, cols: u16, rows: u16) -> Option<(u16, u16)> {
    (!opener).then_some((cols, rows))
}

/// A transcript entry without what a phone doesn't show: tool output (`toolUseResult`, and the
/// content of `tool_result` blocks), which is most of a long session's size.
fn compact_entry(mut e: Value) -> Value {
    if let Some(o) = e.as_object_mut() {
        o.remove("toolUseResult");
    }
    if let Some(blocks) = e.pointer_mut("/message/content").and_then(Value::as_array_mut) {
        for b in blocks.iter_mut().filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_result")) {
            b["content"] = Value::String(String::new());
        }
    }
    e
}

fn out<T: serde::Serialize>(r: crate::error::AppResult<T>) -> CallResult {
    r.map(|v| serde_json::to_value(v).unwrap_or(Value::Null)).map_err(|e| json!(e.to_string()))
}

/// Commands that change something (refused for read-only phones). `db_execute` is checked
/// statement by statement instead.
pub const WRITES: &[&str] = &[
    "db_apply_changes",
    "db_set_key",
    "db_delete_key",
    "net_connect",
    "net_disconnect",
    "k8s_delete",
    "k8s_scale",
    "k8s_restart",
    "k8s_cronjob_suspend",
    "pty_open",
    "pty_write",
    "pty_resize",
    "pty_close",
    "keep_awake_set",
    "close_connection",
    "notify_save",
    "notify_test",
    "fs_write_text",
    "fs_upload",
    "fs_upload_cancel",
    "paste_dir",
    "agent_send",
    "agent_attach",
    "agent_stop",
    "agent_policy",
    "agent_approve",
    "agent_answer",
    "agent_plan",
    "agent_close",
    // Claude Code chats (claude_chat.rs)
    "claude_start",
    "claude_send",
    "claude_permission",
    "claude_control",
    "claude_stop",
    // the Git page (git.rs)
    "git_commit",
    "git_push",
    // the user's yes or no to an agent's change (mcp_gate.rs)
    "mcp_approval_answer",
    // ... and to another computer that asks to pair (`pair_asks`)
    "pair_ask_answer",
    // the bots: talk to them, answer, stop them (src/bots, `DEVICE_WRITE`)
    "bots_write",
];

/// Reads that a read-only device is refused too: every coding agent's past conversations of a folder
/// (`ai/history.rs`), and the folders they are in. Full access only is the owner's rule for these
/// (AGENTS.md, "Remote computers"). The changes agents wait to make too: they show the statements.
pub const FULL_ONLY: &[&str] = &["ai_sessions", "ai_conversation", "ai_folders", "mcp_approval_pending", "connections_share", "bots_sync", "pair_asks"];

/// Whether a device with this access may make the call at all.
fn may_call(readonly: bool, cmd: &str) -> bool {
    !readonly || !(WRITES.contains(&cmd) || FULL_ONLY.contains(&cmd))
}

/// Images / PDFs bigger than this aren't sent to phones (base64 over a phone connection).
const PHONE_MEDIA_CAP: usize = 12 * 1024 * 1024;

/// Calls too frequent or too private for the audit log (keystrokes, live views).
pub const NOT_AUDITED: &[&str] = &["pty_write", "pty_resize", "pty_attach", "pty_detach", "net_traffic", "k8s_stream_stop", "agents", "home_dir", "agent_detach", "agent_models", "notify_recent", "focus_folders", "claude_attach", "claude_detach", "claude_runs", "claude_run_info"];

/// Calls the log only has when they fail: what screens read again and again in the background.
const READS: &[&str] = &["pair_asks", "bots_read", "bots_sync", "ai_folders", "mcp_approval_pending", "fs_list", "list_connections", "list_projects", "open_connection_ids", "host_info", "claude_projects", "claude_sessions", "claude_subagents", "ai_providers_list", "ai_usage", "keep_awake_status", "net_list", "net_status", "db_children", "db_list_databases", "saved_queries_list", "history_list", "k8s_connect", "k8s_namespaces", "k8s_list", "k8s_cluster_overview", "k8s_metrics", "db_table_structure"];

/// How long the reads of an open Claude Code chat or sub-agent stay one row of the audit log.
const SAME_READ: std::time::Duration = std::time::Duration::from_secs(30 * 60);
/// (device, call, session, agent, whether it worked) → when it was logged last.
type ReadKey = (String, String, String, String, bool);
static READ_LOGGED: std::sync::LazyLock<parking_lot::Mutex<std::collections::HashMap<ReadKey, std::time::Instant>>> = std::sync::LazyLock::new(Default::default);

/// Whether a call of `device` goes into the audit log (`r`: what it answered): changes and data reads,
/// not the background refreshes, and every other call that failed.
///
/// A Claude Code chat's transcript and its sub-agents are read every few seconds while the chat is
/// open, and the log keeps only its newest rows: a device's reads of the same one are logged once in
/// [`SAME_READ`]. What the phone asks for (`from`, `head`) has no say in it, or a changed app could
/// read a chat without a row. A refusal is always logged.
pub fn audited(device: &str, cmd: &str, args: &Value, r: &CallResult) -> bool {
    if NOT_AUDITED.contains(&cmd) || (r.is_ok() && READS.contains(&cmd)) {
        return false;
    }
    if !matches!(cmd, "claude_transcript" | "claude_subagents" | "claude_subagent_transcript" | "ai_transcript") {
        return r.is_err() || !audit_skip(cmd, args);
    }
    // not there (yet): asked for again and again too
    let missing = |e: &str| (e.starts_with("Session ") || e.starts_with("Sub-agent ")) && e.ends_with(" not found");
    if matches!(r, Err(e) if !e.as_str().is_some_and(missing)) {
        return true;
    }
    let id = |k: &str| short_id(args, k).unwrap_or_default();
    let now = std::time::Instant::now();
    let mut logged = READ_LOGGED.lock();
    if logged.len() >= 4096 {
        logged.retain(|_, at| now.duration_since(*at) < SAME_READ);
        // (one row too many, never one too few)
        if logged.len() >= 4096 {
            logged.clear();
        }
    }
    match logged.entry((device.into(), cmd.into(), id("sessionId"), id("agentId"), r.is_ok())) {
        std::collections::hash_map::Entry::Occupied(e) if now.duration_since(*e.get()) < SAME_READ => false,
        e => {
            e.insert_entry(now);
            true
        }
    }
}

/// An id as the phone sent it, not a whole page of one.
fn short_id(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(Value::as_str).map(|v| v.chars().take(128).collect())
}

/// A file transfer is many calls: log a download once (first piece) and an upload once (last piece).
pub fn audit_skip(cmd: &str, args: &Value) -> bool {
    let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0);
    match cmd {
        "fs_download" => offset > 0,
        "fs_upload" => !args.get("done").and_then(Value::as_bool).unwrap_or(false),
        _ => false,
    }
}

pub async fn call(client: &Arc<Client>, cmd: &str, args: &Value) -> CallResult {
    if !may_call(client.readonly(), cmd) {
        return Err(json!(if crate::events::headless() {
            "This device has read-only access. Change it on the computer: type `devices`, then `access <n> full` where `devcat serve` runs."
        } else {
            "This device has read-only access. Change it on the computer: DevCat → Mobile → Paired devices."
        }));
    }
    let st = St::get;
    macro_rules! a {
        ($n:literal) => {
            arg(args, $n)?
        };
    }
    // a ghost chat stays where it was opened: a window's on the computer, a phone's on that phone
    // (agent.rs `ghost_dir`)
    if cmd.starts_with("agent_")
        && let Ok(id) = arg::<String>(args, "sessionId")
        && crate::agent::ghost_of(&id).is_some_and(|g| g != crate::agent::phone_ghost(&client.device.id))
    {
        return Err(json!("That chat is a ghost chat: it's only in its window on the computer."));
    }
    match cmd {
        // ------------------------------------------------ host / agents / terminals
        "host_info" => Ok(super::host_summary()),
        "audit" => Ok(json!(super::audit_for(&client.device.id, arg(args, "limit").unwrap_or(200)))),
        "notify_settings" => out(crate::notify::notify_settings().await),
        "notify_save" => out(crate::notify::notify_save(a!("settings")).await),
        "notify_test" => out(crate::notify::notify_test().await),
        // the folders used with each project on the computer, for the phone's project focus
        "focus_folders" => Ok(json!(crate::focus_folders::load())),
        // what was notified lately, for a phone that was offline (DevCat Mobile watch.rs)
        "notify_recent" => Ok(crate::notify::recent()),
        "agents" => Ok(json!({
            "terminals": terminals_for(client),
            "agents": crate::notify::hooks::all(),
            "chats": crate::agent::list(),
            // Claude Code chats phones started (claude_chat.rs)
            "claude": super::claude_chat::list(&client.device.id),
            // the agent kinds besides Claude Code whose terminals can be read as a chat (`ai_transcript`)
            "transcripts": crate::ai::transcript::KINDS,
        })),
        "pty_open" => {
            let cwd: String = a!("cwd");
            let program: Option<String> = a!("program");
            let args_: Vec<String> = arg(args, "args").unwrap_or_default();
            let cols: u16 = arg(args, "cols").unwrap_or(60);
            let rows: u16 = arg(args, "rows").unwrap_or(30);
            let provider: Option<String> = arg(args, "providerId").unwrap_or(None);
            let cwd = expand_home(&cwd);
            // Saved SSH sessions stay on the computer (their password is typed for them): AGENTS.md.
            if cwd.starts_with(&format!("{}{}", crate::claude::remote::SCHEME, crate::claude::remote::SESSION_PREFIX)) {
                return Err(json!("SSH sessions open from DevCat on your computer only."));
            }
            let provider = provider.filter(|p| !p.is_empty());
            let connection = provider.as_deref().and_then(crate::ai::kind_of);
            let (program, args_, env) = match provider {
                Some(pid) => {
                    let l = crate::ai::launch(&pid, args_).await.map_err(|e| json!(e.to_string()))?;
                    (Some(l.program), l.args, l.env)
                }
                None => (program, args_, vec![]),
            };
            let origin = device_origin(client.is_computer(), &client.device.name);
            let sink = crate::events::sink();
            let id = crate::claude::pty::open_for(connection, sink, &cwd, program, args_, env, cols, rows, &origin).await.map_err(|e| json!(e.to_string()))?;
            {
                let mut opened = OPENED_BY.lock();
                // drop the terminals that ended meanwhile (the map stays small)
                opened.retain(|k, _| crate::claude::pty::info(k).is_ok());
                opened.insert(id.clone(), client.device.id.clone());
            }
            client.attach(&id);
            let info = crate::claude::pty::info(&id).map_err(|e| json!(e.to_string()))?;
            crate::events::emit("remote-pty-opened", &info);
            Ok(json!(info))
        }
        "pty_attach" => {
            let id: String = a!("id");
            // a terminal only: the attach list also routes Claude Code chat events (by run id)
            crate::claude::pty::info(&id).map_err(|e| json!(e.to_string()))?;
            client.attach(&id);
            // the screen and `end` (what output it is) in one go: a client skips events at or below
            // `end`, so a re-attach after a lost connection doesn't repeat output
            let snap = crate::claude::pty::attach_snapshot(&id).map_err(|e| json!(e.to_string()))?;
            // `redraw` (newer clients, when they show the whole snapshot): the program draws its
            // screen again, so output written at other sizes leaves no fragments. Older clients
            // don't send it and get what they got before. Not for a read-only device: it only watches.
            if arg::<Option<bool>>(args, "redraw").ok().flatten() == Some(true) && !client.readonly() {
                crate::claude::pty::redraw_soon(&id);
            }
            Ok(json!({ "info": snap.info, "data": snap.data, "end": snap.end, "agent": crate::notify::hooks::get(&id) }))
        }
        "pty_detach" => {
            let id: String = a!("id");
            client.detach(&id);
            restore_size(&id, &client.device.id).await;
            Ok(Value::Null)
        }
        "pty_write" => out(crate::claude::pty::pty_write(a!("id"), a!("data")).await),
        "pty_resize" => {
            // The computer that shows a terminal keeps its size: another computer's DevCat
            // (Computers) may resize any terminal, a phone only one it started (`may_resize`).
            // `resized: false` tells a phone to show it at the size it has (phones since PR #170
            // read it). A terminal of the window gets the window's size back when the device
            // leaves it or disconnects (`restore_sizes`); the window shows it at the device's size meanwhile.
            let id: String = a!("id");
            let (cols, rows): (u16, u16) = (a!("cols"), a!("rows"));
            let info = crate::claude::pty::info(&id).map_err(|e| json!(e.to_string()))?;
            let opened_by = OPENED_BY.lock().get(&id).cloned();
            if !may_resize(client.is_computer(), &client.device.id, opened_by.as_deref()) {
                return Ok(json!({ "resized": false }));
            }
            let opener = opened_by.as_deref() == Some(client.device.id.as_str());
            if opener {
                // the device that started it sizes it again: that is its size now
                window_resized(&id);
            }
            note_resize(&mut PHONE_SIZED.lock(), &id, &client.device.id, own_size_to_keep(opener, info.cols, info.rows), (cols, rows));
            crate::claude::pty::resize(&id, cols, rows).map_err(|e| json!(e.to_string()))?;
            Ok(json!({ "resized": true }))
        }
        "pty_close" => out(crate::claude::pty::pty_close(a!("id")).await),
        "claude_projects" => out(crate::claude::sessions::claude_projects().await),
        // files (project folders; private places are refused, see paths.rs)
        "fs_list" => {
            let dir = expand_home(&arg::<String>(args, "dir")?);
            super::paths::check(&dir).map_err(|e| json!(e))?;
            out(crate::claude::files::fs_list(dir, arg(args, "showIgnored").unwrap_or(None)).await)
        }
        "fs_preview" => {
            let path = expand_home(&arg::<String>(args, "path")?);
            super::paths::check(&path).map_err(|e| json!(e))?;
            let mut p = crate::claude::files::fs_preview(path).await.map_err(|e| json!(e.to_string()))?;
            if p.data_base64.as_ref().is_some_and(|d| d.len() > PHONE_MEDIA_CAP) {
                p.data_base64 = None;
                p.kind = "too_large".into();
            }
            Ok(json!(p))
        }
        "fs_write_text" => {
            let path = expand_home(&arg::<String>(args, "path")?);
            super::paths::check(&path).map_err(|e| json!(e))?;
            out(crate::claude::files::fs_write_text(path, a!("content"), arg(args, "expectedVersion").unwrap_or(None), arg(args, "lineEnding").unwrap_or(None)).await)
        }
        "fs_download" => {
            let path = expand_home(&arg::<String>(args, "path")?);
            super::paths::check(&path).map_err(|e| json!(e))?;
            let len = arg::<Option<usize>>(args, "len").unwrap_or(None).unwrap_or(1024 * 1024);
            super::transfer::read_chunk(path, arg(args, "offset").unwrap_or(0), len).await.map_err(|e| json!(e))
        }
        "fs_upload" | "fs_upload_cancel" => {
            let dir = expand_home(&arg::<String>(args, "dir")?);
            let target = super::transfer::upload_target(&dir, &arg::<String>(args, "name")?).map_err(|e| json!(e))?;
            super::paths::check(&target.to_string_lossy()).map_err(|e| json!(e))?;
            if cmd == "fs_upload_cancel" {
                super::transfer::cancel(&target);
                return Ok(Value::Null);
            }
            let done = arg(args, "done").unwrap_or(false);
            super::transfer::write_chunk(target, arg(args, "offset").unwrap_or(0), a!("data"), done, arg(args, "overwrite").unwrap_or(false)).await.map_err(|e| json!(e))
        }
        "paste_dir" => super::transfer::paste_dir().map(|p| json!(p)).map_err(|e| json!(e)),
        "home_dir" => Ok(json!(dirs::home_dir().map(|h| h.to_string_lossy().into_owned()))),
        // Sessions of an SSH folder are read on the host, logging in with what the computer has
        // (a session's saved password): desktop only, like the SSH workbench (AGENTS.md).
        "claude_sessions" => out(crate::claude::sessions::claude_sessions(local_folder(a!("cwd"))?).await),
        "claude_transcript" => {
            let (cwd, id) = (local_folder(a!("cwd"))?, a!("sessionId"));
            // `from`: only the entries after the first `from`, without tool output (DevCat Mobile's
            // chats poll while Claude works; the whole file each time clogged the connection, and
            // reading it all each time took seconds, so only what's new is read)
            match arg::<Option<usize>>(args, "from").unwrap_or(None) {
                None => out(crate::claude::sessions::claude_transcript(cwd, id).await),
                Some(from) => out(crate::claude::sessions::claude_transcript_after(cwd, id, from)
                    .await
                    .map(|(total, entries)| json!({ "total": total, "entries": entries.into_iter().map(compact_entry).collect::<Vec<_>>() }))),
            }
        }
        // The session's sub-agents and one's transcript (claude/subagents.rs), for whoever may read the
        // session's. View only. A command of its own: an older computer refuses it, where an argument on
        // `claude_transcript` would be passed by and answer with the session's.
        "claude_subagents" => out(crate::claude::subagents::claude_subagents(local_folder(a!("cwd"))?, a!("sessionId")).await),
        "claude_subagent_transcript" => {
            let (from, head) = (arg::<Option<usize>>(args, "from")?.unwrap_or(0), arg::<Option<bool>>(args, "head")?.unwrap_or(false));
            let page = crate::claude::subagents::claude_subagent_transcript(local_folder(a!("cwd"))?, a!("sessionId"), a!("agentId"), from, head).await;
            out(page.map(|p| json!({ "total": p.total, "entries": p.entries.into_iter().map(compact_entry).collect::<Vec<_>>(), "prompt": p.prompt })))
        }
        // Another agent's conversation as `claude_transcript` entries, for the chat of its terminal
        // (ai/transcript.rs): the same rules, what's new from `from`, without tool output. The phone
        // names a folder and ids, never a file, and only gets the conversation an open terminal is on.
        "ai_transcript" => {
            let (kind, cwd, id): (String, String, String) = (a!("kind"), local_folder(a!("cwd"))?, a!("sessionId"));
            let (provider, from) = (arg::<Option<String>>(args, "providerId")?, arg::<Option<usize>>(args, "from")?.unwrap_or(0));
            let page = crate::ai::transcript::page_for_device(&kind, cwd, id, provider, from).await;
            // `mark` / `fromMark`: by which the phone notices a log that was rewound (a phone from
            // before them passes them by)
            out(page.map(|p| json!({ "total": p.total, "entries": p.entries.into_iter().map(compact_entry).collect::<Vec<_>>(), "mark": p.mark, "fromMark": p.from_mark })))
        }
        // the folders any coding agent has past chats in, for the phone's History (FULL_ONLY)
        "ai_folders" => out(crate::ai::history::folders_for_device().await),
        // Past chats of every coding agent, and one as text with its secrets hidden (here, before it
        // is sent). Full access only (FULL_ONLY); never a folder on an SSH host.
        "ai_sessions" => out(crate::ai::history::list_for_device(local_folder(a!("cwd"))?).await),
        "ai_conversation" => out(crate::ai::history::for_device(a!("kind"), local_folder(a!("cwd"))?, a!("sessionId"), arg(args, "providerId").unwrap_or(None)).await),
        // Claude Code as a chat (the stream-json runner): who may do what is in claude_chat.rs
        c if super::git::COMMANDS.contains(&c) => super::git::call(cmd, args).await,
        c if super::claude_chat::COMMANDS.contains(&c) => super::claude_chat::call(client, cmd, args).await,
        "ai_providers_list" => out(crate::ai::ai_providers_list().await),
        // how much of each Claude Code / Antigravity plan is used (a read: percentages only)
        "ai_usage" => out(crate::ai::usage::ai_usage(arg(args, "providerId").unwrap_or(None), arg(args, "refresh").unwrap_or(None)).await),
        // DevCat Agent chats (src-tauri/src/agent.rs): the phone gets `agent-event`s of the chats it opened.
        "agent_open" => {
            let session_id: Option<String> = arg(args, "sessionId").unwrap_or(None);
            if session_id.as_deref().is_some_and(crate::agent::on_ssh_host) {
                return Err(json!(SSH_CHAT));
            }
            // this phone's ghost chat: nothing kept, ends when the phone leaves it (agent.rs)
            let ghost = arg::<bool>(args, "ghost").unwrap_or(false).then(|| crate::agent::phone_ghost(&client.device.id));
            if client.readonly() && (ghost.is_some() || !session_id.as_deref().is_some_and(crate::agent::exists)) {
                return Err(json!("This device has read-only access: it can watch chats but not start one."));
            }
            let origin = format!("phone:{}", client.device.name);
            // Attach first: events sent while the chat opens reach the phone (it skips the ones
            // `open` returns, by `seq`).
            if let Some(id) = &session_id {
                client.attach(id);
            }
            let cwd = if ghost.is_some() { String::new() } else { local_folder(expand_home(&arg::<String>(args, "cwd")?))? };
            let mut opened = match crate::agent::open(cwd, a!("providerId"), session_id.clone(), &origin, &client.device.id, None, ghost.as_deref(), ghost.is_none()).await {
                Ok(o) => o,
                Err(e) => {
                    if let Some(id) = &session_id {
                        client.detach(id);
                    }
                    return Err(json!(e.to_string()));
                }
            };
            client.attach(&opened.session_id);
            // one frame carries it all: a chat full of pictures would be over its limit
            opened.fit_images(crate::agent::PHONE_IMAGES);
            out(Ok(opened))
        }
        "agent_detach" => {
            client.detach(&arg::<String>(args, "sessionId")?);
            Ok(Value::Null)
        }
        "agent_send" | "agent_attach" | "agent_approve" | "agent_answer" | "agent_plan" | "agent_policy" if arg::<String>(args, "sessionId").is_ok_and(|id| crate::agent::on_ssh_host(&id)) => Err(json!(SSH_CHAT)),
        "agent_send" => {
            let session_id: String = a!("sessionId");
            let attachments: Vec<String> = arg(args, "attachments").unwrap_or_default();
            if !attachments.is_empty() {
                // files pasted on the phone are saved in this chat's attachments (agent_attach)
                let own = crate::agent::attachments_dir(&session_id).map_err(|e| json!(e.to_string()))?;
                for p in &attachments {
                    super::paths::check_within(p, &own).map_err(|e| json!(e))?;
                }
            }
            // the sandbox is chosen on the computer: the chat keeps it
            let sent = crate::agent::send_from_away(session_id.clone(), a!("text"), a!("policy"), arg(args, "model").unwrap_or(None), attachments, arg(args, "contextWindow").unwrap_or(None), arg(args, "effort").unwrap_or(None)).await;
            // the phone's first message in a chat it started (not a desktop's, not a ghost chat) is
            // the phone really using it: the computer shows it as a tab (`remote-chat-opened`), once.
            // Opening or reading a chat never does.
            if sent.is_ok() && crate::agent::owner(&session_id).is_some_and(|o| o == client.device.id) {
                if let Some(c) = crate::agent::info_of(&session_id).filter(|_| !crate::agent::is_ghost(&session_id)) {
                    if ANNOUNCED_CHATS.lock().insert(session_id.clone()) {
                        crate::events::emit("remote-chat-opened", &c);
                    }
                }
            }
            out(sent)
        }
        "agent_attach" => out(crate::agent::agent_attach(a!("sessionId"), a!("name"), a!("data")).await),
        "agent_policy" => out(crate::agent::policy_from_away(&arg::<String>(args, "sessionId")?, a!("policy"))),
        "agent_stop" => out(crate::agent::agent_stop(a!("sessionId"), None).await),
        "agent_approve" => {
            // What can't be undone (dropping a database) is confirmed on the computer, not a phone.
            let decision: devcat_harness::Decision = a!("decision");
            if matches!(decision, devcat_harness::Decision::Confirm { .. }) {
                return Err(json!("This can't be undone, so it's confirmed in DevCat on the computer."));
            }
            // Permission rules for a project are added at the computer: a phone allows for the chat.
            if decision == devcat_harness::Decision::AllowRule {
                return Err(json!("Rules for a project are added in DevCat on the computer. Here you can allow it for this chat."));
            }
            // An action on a reviewed page is allowed where the page is; a phone may still say no.
            if !matches!(decision, devcat_harness::Decision::Deny { .. }) && crate::agent::waits_at_computer(&arg::<String>(args, "sessionId")?, &arg::<String>(args, "toolUseId")?) {
                return Err(json!(crate::agent::ANSWER_AT_COMPUTER));
            }
            out(crate::agent::approve_from_away(a!("sessionId"), a!("toolUseId"), decision).await)
        }
        "agent_answer" => out(crate::agent::answer_from_away(a!("sessionId"), a!("toolUseId"), a!("answer")).await),
        "agent_plan" => out(crate::agent::plan_from_away(a!("sessionId"), a!("toolUseId"), a!("answer")).await),
        "agent_close" => {
            // Only the phone that started the chat ends it: one in a desktop tab stays open there.
            let id: String = a!("sessionId");
            match crate::agent::owner(&id) {
                Some(o) if o == client.device.id => {}
                Some(o) if o == "desktop" => return Err(json!("This chat is open on the computer; close its tab there.")),
                Some(o) if o == crate::agent::SCHEDULE => return Err(json!("This is a scheduled job's chat; it closes by itself.")),
                Some(_) => return Err(json!("Another device started this chat; it can end it there.")),
                None => {}
            }
            client.detach(&id);
            out(crate::agent::close(&id))
        }
        "agent_sessions" => out(crate::agent::agent_sessions(expand_home(&arg::<String>(args, "cwd")?)).await),
        "agent_models" => {
            let pid: String = a!("providerId");
            let (provider, _) = crate::ai::agent_config(&pid).map_err(|e| json!(e.to_string()))?;
            let settings = provider.agent.ok_or_else(|| json!("Not a DevCat Agent connection"))?;
            out(crate::ai::ai_agent_models(settings, Some(pid), None).await)
        }
        "keep_awake_status" => Ok(json!(crate::keep_awake::keep_awake_status())),
        // a phone can't turn on "with the lid closed": it needs the admin password on the computer
        "keep_awake_set" => out(crate::keep_awake::keep_awake_set(a!("on"), arg(args, "minutes").unwrap_or(None), None).await),

        // ------------------------------------------------ changes agents ask to make (mcp_gate.rs)
        // a phone or browser with full access; never another computer
        "mcp_approval_pending" | "mcp_approval_answer" if !crate::mcp_gate::may_answer(client) => Err(json!("Answer this in DevCat on that computer, or on a phone paired with it.")),
        // another computer of the user asks to pair, over Tailscale: the same phones answer
        "pair_asks" | "pair_ask_answer" if !crate::mcp_gate::may_answer(client) => Err(json!("Answer this in DevCat on that computer, or on a phone paired with it.")),
        "pair_asks" => Ok(json!(super::pair_asks())),
        "pair_ask_answer" => out(super::answer_pair_ask(a!("id"), arg::<Option<String>>(args, "access")?).await),
        "mcp_approval_pending" => Ok(json!(crate::mcp_gate::pending_for_phone())),
        "mcp_approval_answer" => out(crate::mcp_gate::answer_from_phone(&arg::<String>(args, "id")?, a!("ok"))),

        // ------------------------------------------------ connections & databases
        // Without SSH sessions: desktop only (AGENTS.md), and the app doesn't know the kind.
        "list_connections" => out(
            commands::connections::list_connections(st())
                .await
                .map(|l| l.into_iter().filter(|c| c.kind != crate::models::ConnectionKind::Ssh).collect::<Vec<_>>()),
        ),
        // Computers → "Copy connections from here…" on another computer: definitions, never a secret
        // (conn_share.rs; a named exception in AGENTS.md)
        "connections_share" if !client.is_computer() => Err(json!("Only DevCat on another computer can copy the connections.")),
        "connections_share" => out(crate::conn_share::share_this_computer(st())),
        // The user's bots here (src/bots): how they are set up stays at this computer.
        "bots_read" | "bots_write" => {
            let (what, inner): (String, Value) = (a!("cmd"), args.get("args").cloned().unwrap_or(Value::Null));
            let may_read = |f: &str| super::transfer::paste_dir().is_ok_and(|p| super::paths::check_within(f, std::path::Path::new(&p)).is_ok());
            let r = Box::pin(crate::bots::from_device(cmd == "bots_write", if client.is_computer() { "computer" } else { "phone" }, &what, inner, may_read)).await;
            match r {
                Ok(v) if what == "file" && v["data"].as_str().is_some_and(|d| d.len() > PHONE_MEDIA_CAP * 4 / 3) && !client.is_computer() => Err(json!("This file is too big for the phone: open it on the computer")),
                r => out(r),
            }
        }
        // the bots of another computer of the user hand over work and answers (bots/sync.rs)
        "bots_sync" if !client.is_computer() => Err(json!("Only DevCat on another computer can do this.")),
        "bots_sync" => out(crate::bots::from_computer(&client.device.id, &client.device.name, args.get("said").cloned().unwrap_or(Value::Null)).await),
        "list_projects" => out(commands::projects::list_projects(st()).await),
        "open_connection_ids" => out(commands::connections::open_connection_ids(st()).await),
        "close_connection" => out(commands::connections::close_connection(st(), a!("id")).await),
        "db_children" => out(commands::db::db_children(st(), a!("connId"), a!("path")).await),
        "db_list_databases" => out(commands::db::db_list_databases(st(), a!("connId")).await),
        "db_table_data" => {
            let req: crate::db::TableDataRequest = a!("req");
            if client.readonly() {
                if req.filter.as_deref().is_some_and(|f| f.contains(';')) {
                    return Err(json!("A filter can't contain ';' on a read-only device"));
                }
                // the filter is the phone's own SQL: a read-only session refuses what it might write
                return out(commands::db::db_table_data_read_only(st(), a!("connId"), req).await);
            }
            out(commands::db::db_table_data(st(), a!("connId"), req).await)
        }
        "db_table_structure" => out(commands::db::db_table_structure(st(), a!("connId"), a!("table")).await),
        "db_object_ddl" => out(commands::db::db_object_ddl(st(), a!("connId"), a!("table"), a!("kind")).await),
        "db_execute" => {
            let conn_id: String = a!("connId");
            let script: String = a!("script");
            let opts: crate::db::ExecOptions = arg(args, "opts").unwrap_or(crate::db::ExecOptions { database: None, schema: None, max_rows: None });
            if client.readonly() {
                let kind = st().store.load_all().ok().and_then(|all| all.into_iter().find(|c| c.id == conn_id)).map(|c| c.kind);
                if !super::readonly::allowed(kind, &script) {
                    return Err(json!("This device has read-only access: only queries that read data can run."));
                }
                // judged by its words; a read-only session makes sure
                return out(commands::db::db_execute_read_only(st(), conn_id, script, opts).await);
            }
            out(commands::db::db_execute(st(), conn_id, script, opts, Some(false)).await)
        }
        "db_cancel" => out(commands::db::db_cancel(st(), a!("connId")).await),
        "db_apply_changes" => out(commands::db::db_apply_changes(st(), a!("connId"), a!("table"), a!("changes")).await),
        "db_get_key" => out(commands::db::db_get_key(st(), a!("connId"), a!("database"), a!("key")).await),
        "db_set_key" => out(commands::db::db_set_key(st(), a!("connId"), a!("database"), a!("value")).await),
        "db_delete_key" => out(commands::db::db_delete_key(st(), a!("connId"), a!("database"), a!("key")).await),
        "history_list" => out(commands::history::history_list(st(), arg(args, "connectionId").unwrap_or(None), arg(args, "search").unwrap_or(None), arg(args, "limit").unwrap_or(None)).await),
        "saved_queries_list" => out(commands::history::saved_queries_list(st()).await),

        // ------------------------------------------------ network
        "net_list" => out(crate::network::net_list().await),
        "net_status" => out(crate::network::net_status().await),
        "net_logs" => out(crate::network::net_logs(a!("id")).await),
        "net_traffic" => out(crate::network::net_traffic(a!("id")).await),
        "net_connect" => out(crate::network::net_connect(a!("id"), None).await),
        "net_disconnect" => out(crate::network::net_disconnect(a!("id")).await),

        // ------------------------------------------------ kubernetes
        "k8s_connect" => out(crate::infra::k8s::k8s_connect(Owner::phones(), st(), a!("connId")).await),
        "k8s_namespaces" => out(crate::infra::k8s::k8s_namespaces(st(), a!("connId")).await),
        "k8s_list" => out(crate::infra::k8s::k8s_list(st(), a!("connId"), a!("kind"), arg(args, "namespace").unwrap_or(None), arg(args, "labelSelector").unwrap_or(None)).await),
        "k8s_get" => out(crate::infra::k8s::get_redacted(st(), a!("connId"), a!("kind"), arg(args, "namespace").unwrap_or(None), a!("name")).await),
        "k8s_get_yaml" => out(crate::infra::k8s::get_redacted(st(), a!("connId"), a!("kind"), arg(args, "namespace").unwrap_or(None), a!("name")).await.and_then(|v| Ok(serde_yaml::to_string(&v)?))),
        "k8s_events_for" => out(crate::infra::k8s::k8s_events_for(st(), a!("connId"), a!("kind"), arg(args, "namespace").unwrap_or(None), a!("name")).await),
        "k8s_cluster_overview" => out(crate::infra::k8s::k8s_cluster_overview(st(), a!("connId")).await),
        "k8s_metrics" => out(crate::infra::k8s::k8s_metrics(st(), a!("connId"), a!("kind"), arg(args, "namespace").unwrap_or(None)).await),
        "k8s_delete" => out(crate::infra::k8s::k8s_delete(st(), a!("connId"), a!("kind"), arg(args, "namespace").unwrap_or(None), a!("name"), arg(args, "force").unwrap_or(None)).await),
        "k8s_scale" => out(crate::infra::k8s::k8s_scale(st(), a!("connId"), a!("kind"), arg(args, "namespace").unwrap_or(None), a!("name"), a!("replicas")).await),
        "k8s_restart" => out(crate::infra::k8s::k8s_restart(st(), a!("connId"), a!("kind"), arg(args, "namespace").unwrap_or(None), a!("name")).await),
        "k8s_cronjob_suspend" => out(crate::infra::k8s::k8s_cronjob_suspend(st(), a!("connId"), a!("namespace"), a!("name"), a!("suspend")).await),
        "k8s_logs_start" => {
            let r = crate::infra::k8s::streams::k8s_logs_start(
                Owner::phones(),
                st(),
                a!("connId"),
                a!("namespace"),
                a!("pod"),
                arg(args, "container").unwrap_or(None),
                arg(args, "tailLines").unwrap_or(Some(500)),
                arg(args, "follow").unwrap_or(true),
                arg(args, "previous").unwrap_or(false),
                arg(args, "timestamps").unwrap_or(false),
                arg(args, "sinceSeconds").unwrap_or(None),
            )
            .await;
            if let Ok(id) = &r {
                client.own_stream(id);
            }
            out(r)
        }
        "k8s_watch_start" => {
            let r = crate::infra::k8s::streams::k8s_watch_start(
                Owner::phones(),
                st(),
                a!("connId"),
                a!("kind"),
                arg(args, "namespace").unwrap_or(None),
                arg(args, "labelSelector").unwrap_or(None),
            )
            .await;
            if let Ok(id) = &r {
                client.own_stream(id);
            }
            out(r)
        }
        "k8s_stream_stop" => {
            let id: String = a!("streamId");
            if !client.owns_stream(&id) {
                return Err(json!("Not a stream this device started"));
            }
            client.drop_stream(&id);
            out(crate::infra::k8s::streams::k8s_stream_stop(id).await)
        }

        _ => Err(json!(format!("'{cmd}' isn't available from a paired device"))),
    }
}

/// `~/x` → the home folder (paths typed on the phone).
pub(super) fn expand_home(p: &str) -> String {
    match (p.strip_prefix("~/").or(if p == "~" { Some("") } else { None }), dirs::home_dir()) {
        (Some(rest), Some(h)) => h.join(rest).to_string_lossy().into_owned(),
        _ => p.to_string(),
    }
}

/// A DevCat Agent chat in a folder on an SSH host: its agent logs in there with the session's saved
/// password, so it's used from the computer only (AGENTS.md).
const SSH_CHAT: &str = "This chat works on an SSH host: use it in DevCat on your computer.";

/// `cwd`, unless it's a folder on an SSH host (`ssh://…`): those stay on the computer.
pub(super) fn local_folder(cwd: String) -> Result<String, Value> {
    if cwd.starts_with(crate::claude::remote::SCHEME) {
        return Err(json!("Folders on SSH hosts open from DevCat on your computer only."));
    }
    Ok(cwd)
}

/// One line for the audit log: the call and its most telling arguments (never passwords).
pub fn audit_detail(cmd: &str, args: &Value) -> Option<String> {
    let s = |k: &str| args.get(k).and_then(Value::as_str).map(str::to_string);
    let id = |k: &str| short_id(args, k);
    let d = match cmd {
        "claude_transcript" | "claude_subagents" => id("sessionId").map(|v| format!("session {v}")),
        "claude_subagent_transcript" => id("sessionId").map(|v| format!("session {v}, agent {}", id("agentId").unwrap_or_default())),
        "ai_transcript" => id("sessionId").map(|v| format!("{} session {v}", id("kind").unwrap_or_default())),
        "db_execute" => s("script").map(|q| {
            let q: String = q.split_whitespace().collect::<Vec<_>>().join(" ");
            if q.chars().count() > 160 { format!("{}…", q.chars().take(160).collect::<String>()) } else { q }
        }),
        "db_apply_changes" => args.get("table").and_then(|t| t.get("name")).and_then(Value::as_str).map(|t| {
            let n = args.get("changes").and_then(Value::as_array).map_or(0, Vec::len);
            format!("{t}: {n} change(s)")
        }),
        "db_set_key" => args.get("value").and_then(|v| v.get("key")).and_then(Value::as_str).map(str::to_string),
        "db_delete_key" | "db_get_key" => s("key"),
        "pty_open" => s("cwd").map(|c| format!("{c} ({})", s("program").unwrap_or_else(|| "shell".into()))),
        "pty_close" => s("id"),
        "bots_write" => s("cmd").map(|c| format!("{c} {}", args.pointer("/args/bot").and_then(Value::as_str).unwrap_or(""))),
        "claude_start" => s("cwd").map(|c| match args.pointer("/opts/resume").and_then(Value::as_str) {
            Some(r) => format!("{c} (Claude Code, resume {r})"),
            None => format!("{c} (Claude Code)"),
        }),
        "fs_preview" | "fs_write_text" | "fs_download" => s("path"),
        "fs_upload" | "fs_upload_cancel" => Some(format!("{}/{}", s("dir").unwrap_or_default(), s("name").unwrap_or_default())),
        "net_connect" | "net_disconnect" | "net_logs" => s("id"),
        "k8s_delete" | "k8s_scale" | "k8s_restart" | "k8s_get_yaml" | "k8s_events_for" => {
            let mut v = format!("{} {}", s("kind").unwrap_or_default(), s("name").unwrap_or_default());
            if let Some(r) = args.get("replicas").and_then(Value::as_i64) {
                v.push_str(&format!(" → {r}"));
            }
            Some(v)
        }
        "k8s_logs_start" => s("pod"),
        c if super::git::COMMANDS.contains(&c) => super::git::audit(c, args),
        "pair_ask_answer" => Some(s("access").unwrap_or_else(|| "denied".into())),
        "mcp_approval_answer" => s("id").and_then(|id| crate::mcp_gate::answered(&id)),
        _ => None,
    };
    let conn = s("connId").map(|c| format!("[{c}] "));
    d.map(|d| format!("{}{d}", conn.unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_folders_stay_on_the_computer() {
        assert!(local_folder("ssh://devcat-abc/srv/app".into()).is_err());
        assert!(local_folder("ssh://devbox/srv/app".into()).is_err());
        assert_eq!(local_folder("/Users/me/app".into()).unwrap(), "/Users/me/app");
    }

    /// Bots and pairing requests: every device may look at the bots, only full access talks to them;
    /// a phone with full access answers a computer that asks to pair, a computer never does, and only
    /// a computer takes part in the bots' own talk.
    #[tokio::test]
    async fn who_may_reach_bots_and_pair_computers() {
        for (platform, kind) in [("macos", "app"), ("android", "app"), ("ios", "browser")] {
            let c = Client::for_test("readonly", platform, kind);
            // (a topic, or a bot that goes, too)
            for what in ["topic_save", "topic_delete", "delete"] {
                let e = call(&c, "bots_read", &json!({ "cmd": what, "args": {} })).await.unwrap_err();
                assert!(!e.to_string().contains("aren't set up"), "{platform} {what}: {e}");
            }
            for cmd in ["bots_write", "bots_sync", "pair_asks", "pair_ask_answer"] {
                let e = call(&c, cmd, &json!({ "cmd": "send", "args": {}, "id": "x", "access": "full" })).await.unwrap_err();
                assert!(e.as_str().unwrap().contains("read-only access"), "{platform} {cmd}: {e}");
            }
            // what sets bots up is at the computer only, whatever the access
            let full = Client::for_test("full", platform, kind);
            for what in ["set", "change", "undo", "settings", "telegram_token", "telegram_allow", "find", "connect", "service_power", "service_take", "copy_rules", "agent_tool", "restart", "attach", "file_path"] {
                for cmd in ["bots_read", "bots_write"] {
                    let e = call(&full, cmd, &json!({ "cmd": what, "args": { "bot": "b" } })).await.unwrap_err();
                    assert!(e.to_string().contains("set up on the computer"), "{cmd} {what}: {e}");
                }
            }
        }
        let computer = Client::for_test("full", "macos", "app");
        for cmd in ["pair_asks", "pair_ask_answer"] {
            assert!(call(&computer, cmd, &json!({ "id": "x" })).await.unwrap_err().as_str().unwrap().contains("Answer this in DevCat"));
        }
        let phone = Client::for_test("full", "android", "app");
        assert!(call(&phone, "bots_sync", &json!({})).await.unwrap_err().as_str().unwrap().contains("Only DevCat on another computer"));
        assert_eq!(call(&phone, "pair_asks", &json!({})).await.unwrap(), json!([]));
        assert!(call(&phone, "pair_ask_answer", &json!({ "id": "x", "access": "full" })).await.is_err(), "nothing asks");
    }

    /// The owner's rule: every coding agent's history goes to paired devices with full access, phones
    /// included; a read-only device gets none of it, whatever kind it is.
    #[tokio::test]
    async fn past_conversations_need_full_access() {
        let folder = std::env::temp_dir().join(format!("devcat-history-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(folder.join(".git")).unwrap();
        std::fs::write(folder.join(".aider.chat.history.md"), "\n# aider chat started at 2026-12-20 10:11:12\n\n#### deploy with password=hunter2hunter2  \n\nDone.\n\n").unwrap();
        let cwd = folder.to_string_lossy().into_owned();
        let list = json!({ "cwd": cwd });
        let one = json!({ "cwd": cwd, "kind": "aider", "sessionId": "2026-12-20-10-11-12" });

        for (platform, kind) in [("macos", "app"), ("windows", "app"), ("android", "app"), ("ios", "web"), ("ios", "browser")] {
            // anything that isn't "full" is read-only
            for access in ["readonly", ""] {
                let c = Client::for_test(access, platform, kind);
                for (cmd, args) in [("ai_sessions", &list), ("ai_conversation", &one), ("ai_folders", &json!({}))] {
                    let e = call(&c, cmd, args).await.unwrap_err();
                    assert!(e.as_str().unwrap().contains("read-only access"), "{platform} {cmd}: {e}");
                }
            }
            let c = Client::for_test("full", platform, kind);
            let l = call(&c, "ai_sessions", &list).await.unwrap();
            let s = l["sessions"].as_array().unwrap().iter().find(|s| s["kind"] == "aider").unwrap();
            assert_eq!((s["id"].as_str(), s["title"].as_str()), (Some("2026-12-20-10-11-12"), Some("deploy with password=[hidden]")));
            let t = call(&c, "ai_conversation", &one).await.unwrap();
            let md = t["markdown"].as_str().unwrap();
            assert!(md.contains("Done.") && md.contains("password=[hidden]") && !md.contains("hunter2"), "{md}");
            assert_eq!(t["hidden"], json!(true));

            // a folder on an SSH host: never, also with full access
            for (cmd, kind) in [("ai_sessions", ""), ("ai_conversation", "claude"), ("ai_conversation", "agent")] {
                let e = call(&c, cmd, &json!({ "cwd": "ssh://devbox/srv/app", "kind": kind, "sessionId": "s1" })).await.unwrap_err();
                assert!(e.as_str().unwrap().contains("SSH hosts"), "{cmd}: {e}");
            }
            // an id is a name, not a path
            let e = call(&c, "ai_conversation", &json!({ "cwd": cwd, "kind": "agent", "sessionId": "../../secret" })).await.unwrap_err();
            assert!(e.as_str().unwrap().contains("Invalid session id"), "{e}");
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// A session's sub-agents go to the devices its transcript goes to: read-only ones too, never for
    /// a folder on an SSH host.
    #[tokio::test]
    async fn sub_agents_go_where_the_transcript_goes() {
        for access in ["full", "readonly"] {
            let c = Client::for_test(access, "android", "app");
            let id = uuid::Uuid::new_v4().to_string();
            for cmd in ["claude_transcript", "claude_subagents", "claude_subagent_transcript"] {
                // past the access check, to the session that isn't there
                let e = call(&c, cmd, &json!({ "cwd": "/no/such/folder", "sessionId": id, "agentId": "a1", "from": 0 })).await.unwrap_err();
                assert!(e.as_str().unwrap().contains("not found"), "{access} {cmd}: {e}");
                let e = call(&c, cmd, &json!({ "cwd": "ssh://devbox/srv/app", "sessionId": id, "agentId": "a1" })).await.unwrap_err();
                assert!(e.as_str().unwrap().contains("SSH hosts"), "{cmd}: {e}");
            }
        }
    }

    /// Another agent's transcript goes where Claude Code's goes: a folder of this computer, a name
    /// for an id, read-only devices too.
    #[tokio::test]
    async fn another_agents_transcript_goes_where_claude_codes_goes() {
        for access in ["full", "readonly"] {
            let c = Client::for_test(access, "android", "app");
            let id = uuid::Uuid::new_v4().to_string();
            let ask = |cwd: &str, kind: &str, id: &str| json!({ "cwd": cwd, "kind": kind, "sessionId": id, "from": 0 });
            let refused = async |args: Value| call(&c, "ai_transcript", &args).await.unwrap_err().as_str().unwrap().to_string();
            // past the access check, to the conversation that isn't there
            for kind in crate::ai::transcript::KINDS {
                let e = refused(ask("/no/such/folder", kind, &id)).await;
                assert!(e.contains("not found"), "{access} {kind}: {e}");
                assert!(refused(ask("ssh://devbox/srv/app", kind, &id)).await.contains("SSH hosts"));
                assert!(refused(ask("/w", kind, "../../secret")).await.contains("Invalid session id"));
            }
            for kind in ["claude", "gemini", "agent", ""] {
                assert!(refused(ask("/w", kind, &id)).await.contains("can't show"), "{kind}");
            }
            let kinds: &[&str] = if cfg!(unix) { &["antigravity", "codex", "opencode"] } else { &["antigravity", "opencode"] };
            assert_eq!(call(&c, "agents", &json!({})).await.unwrap()["transcripts"], json!(kinds));
        }
    }

    /// The phone's Claude Code chats come with the `agents` answer, for read-only phones too.
    #[tokio::test]
    async fn agents_lists_claude_chats() {
        for access in ["full", "readonly"] {
            let c = Client::for_test(access, "android", "app");
            assert!(call(&c, "agents", &json!({})).await.unwrap()["claude"].is_array(), "{access}");
        }
    }

    /// An open chat or sub-agent page reads every few seconds, and the log keeps its newest rows only:
    /// one row for each that a device opens, whatever it asks for.
    #[tokio::test]
    async fn open_chats_dont_fill_the_audit_log() {
        let ok: CallResult = Ok(Value::Null);
        let dev = uuid::Uuid::new_v4().to_string();
        // no way to ask leaves the log without a row: not from further on, nor without `head`
        for (n, args) in [json!({}), json!({ "from": 0 }), json!({ "from": 1 }), json!({ "from": 700, "head": false }), json!({ "from": "x" })].into_iter().enumerate() {
            for cmd in ["claude_transcript", "claude_subagent_transcript"] {
                let mut args = args.clone();
                args["sessionId"] = json!(format!("s{n}"));
                args["agentId"] = json!("a1");
                assert!(audited(&dev, cmd, &args, &ok), "{cmd} {args}");
                for from in [0, 5, 9] {
                    args["from"] = json!(from);
                    assert!(!audited(&dev, cmd, &args, &ok), "a poll: {cmd} {args}");
                }
            }
        }
        // another agent, another session and another device have a row of their own
        let a = json!({ "sessionId": "s1", "agentId": "a1", "cwd": "/w", "from": 9 });
        assert!(audited(&dev, "claude_subagent_transcript", &json!({ "sessionId": "s1", "agentId": "a2" }), &ok));
        assert!(audited(&dev, "claude_transcript", &json!({ "sessionId": "s99", "from": 9 }), &ok));
        assert!(audited(&uuid::Uuid::new_v4().to_string(), "claude_subagent_transcript", &a, &ok));
        // and the same one later
        let Some(before) = std::time::Instant::now().checked_sub(SAME_READ) else { return };
        READ_LOGGED.lock().iter_mut().filter(|(k, _)| k.0 == dev).for_each(|(_, at)| *at = before);
        assert!(audited(&dev, "claude_subagent_transcript", &a, &ok) && !audited(&dev, "claude_subagent_transcript", &a, &ok));
        // the list's polls say nothing of what's in an agent
        assert!(!audited(&dev, "claude_subagents", &a, &ok));

        let c = Client::for_test("readonly", "android", "app");
        let id = uuid::Uuid::new_v4().to_string();
        for cmd in ["claude_transcript", "claude_subagents", "claude_subagent_transcript"] {
            // a session that has no transcript yet, or an agent that isn't there: once
            let args = json!({ "cwd": "/no/such/folder", "sessionId": id, "agentId": "a1", "from": 0 });
            let r = call(&c, cmd, &args).await;
            assert!(r.is_err() && audited(&dev, cmd, &args, &r) && !audited(&dev, cmd, &args, &r), "{cmd}: {r:?}");
            // which doesn't stand for the reads once it's there
            assert_eq!(audited(&dev, cmd, &args, &ok), cmd != "claude_subagents", "{cmd}");
            // a refusal: each time
            let args = json!({ "cwd": "ssh://devbox/srv/app", "sessionId": id, "agentId": "a1", "from": 9 });
            let r = call(&c, cmd, &args).await;
            assert!(r.is_err() && audited(&dev, cmd, &args, &r) && audited(&dev, cmd, &args, &r), "{cmd}: {r:?}");
        }

        // what was opened
        assert_eq!(audit_detail("claude_subagent_transcript", &a).unwrap(), "session s1, agent a1");
        assert_eq!(audit_detail("claude_transcript", &a).unwrap(), "session s1");
        assert_eq!(audit_detail("claude_transcript", &json!({ "sessionId": "x".repeat(9000) })).unwrap().len(), "session ".len() + 128);

        // the rest is as before
        let refused: CallResult = Err(json!("This device has read-only access."));
        assert!(audited(&dev, "db_execute", &json!({}), &ok) && !audited(&dev, "list_connections", &json!({}), &ok) && audited(&dev, "list_connections", &json!({}), &refused));
        assert!(!audited(&dev, "agents", &json!({}), &refused) && !audited(&dev, "fs_download", &json!({ "offset": 5 }), &ok));
    }

    #[test]
    fn audit_lines() {
        let a = json!({ "connId": "c1", "script": "SELECT  *\n  FROM orders" });
        assert_eq!(audit_detail("db_execute", &a).unwrap(), "[c1] SELECT * FROM orders");
        let a = json!({ "connId": "c1", "table": { "name": "orders" }, "changes": [1, 2] });
        assert_eq!(audit_detail("db_apply_changes", &a).unwrap(), "[c1] orders: 2 change(s)");
        let a = json!({ "connId": "k", "kind": "Deployment", "name": "web", "replicas": 3 });
        assert_eq!(audit_detail("k8s_scale", &a).unwrap(), "[k] Deployment web → 3");
        assert_eq!(audit_detail("list_connections", &json!({})), None);
    }

    #[test]
    fn terminals_a_computer_starts_are_not_a_phones() {
        assert_eq!(device_origin(true, "Akbar's PC"), "computer:Akbar's PC");
        assert_eq!(device_origin(false, "Pixel"), "phone:Pixel");
    }

    /// A device gets another agent's conversation only while an open terminal of that kind and folder
    /// is on it: past ones are for Full access, with their secrets hidden.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn another_agents_transcript_is_of_an_open_terminal_only() {
        use sqlx::ConnectOptions;
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("devcat-gate-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("app")).unwrap();
        std::fs::create_dir_all(root.join("other")).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        // the same folder by another spelling
        std::os::unix::fs::symlink(root.join("app"), root.join("link")).unwrap();
        let text = |p: &str| root.join(p).to_string_lossy().into_owned();
        let (cwd, link, other) = (text("app"), text("link"), text("other"));
        let (on, past) = (format!("ses_{}", uuid::Uuid::new_v4().simple()), format!("ses_{}", uuid::Uuid::new_v4().simple()));

        let file = root.join("opencode.db");
        let mut db = sqlx::sqlite::SqliteConnectOptions::new().filename(&file).create_if_missing(true).connect().await.unwrap();
        sqlx::raw_sql("CREATE TABLE session (id TEXT PRIMARY KEY, directory TEXT, parent_id TEXT, revert TEXT); CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, data TEXT); CREATE TABLE part (id TEXT PRIMARY KEY, session_id TEXT, message_id TEXT, data TEXT)").execute(&mut db).await.unwrap();
        for id in [&on, &past] {
            sqlx::query("INSERT INTO session VALUES (?1, ?2, NULL, NULL)").bind(id).bind(&cwd).execute(&mut db).await.unwrap();
            sqlx::query("INSERT INTO message VALUES (?1, ?2, 1, '{\"role\":\"user\"}')").bind(format!("msg_{id}")).bind(id).execute(&mut db).await.unwrap();
            sqlx::query("INSERT INTO part VALUES (?1, ?2, ?3, '{\"type\":\"text\",\"text\":\"token=hunter2hunter2\"}')").bind(format!("prt_{id}")).bind(id).bind(format!("msg_{id}")).execute(&mut db).await.unwrap();
        }
        crate::ai::opencode_chat::also_read(file);
        // stands for opencode
        let program = root.join("opencode");
        std::fs::write(&program, "#!/bin/sh\nexec sleep 60\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();

        let ask = async |access: &str, kind: &str, cwd: &str, id: &str| {
            let c = Client::for_test(access, "android", "app");
            call(&c, "ai_transcript", &json!({ "cwd": cwd, "kind": kind, "sessionId": id, "from": 0 })).await
        };
        let refused = |id: &str| json!(format!("Session {id} not found"));
        for access in ["full", "readonly"] {
            assert_eq!(ask(access, "opencode", &cwd, &on).await.unwrap_err(), refused(&on), "{access}: no terminal yet");
        }

        let sink: crate::events::Sink = std::sync::Arc::new(|_, _| {});
        // (opened by the other spelling)
        let terminal = crate::claude::pty::open(sink, &link, Some(program.to_string_lossy().into_owned()), vec!["--session".into(), on.clone()], vec![], 80, 24, "desktop").await.unwrap();
        for access in ["full", "readonly"] {
            for folder in [&cwd, &link] {
                let page = ask(access, "opencode", folder, &on).await.unwrap();
                assert_eq!((page["total"].as_u64(), page["fromMark"].as_str()), (Some(1), Some("")), "{access} {folder}");
                assert_eq!(page["mark"].as_str().unwrap().len(), 16);
            }
            // a past conversation of the folder, which is there; the terminal's from another folder
            // or as another kind's: all the same answer
            assert_eq!(ask(access, "opencode", &cwd, &past).await.unwrap_err(), refused(&past), "{access}: a past one");
            assert_eq!(ask(access, "opencode", &other, &on).await.unwrap_err(), refused(&on), "{access}: another folder");
            assert_eq!(ask(access, "antigravity", &cwd, &on).await.unwrap_err(), refused(&on), "{access}: another kind");
        }
        // the status may name it first
        let idle = crate::notify::osc::Report { state: crate::notify::osc::State::Idle, kind: None, message: None, id: None };
        crate::claude::agent_status::apply(&terminal, &link, "opencode", &idle, false);
        crate::notify::hooks::set_session(&terminal, Some(&past));
        assert_eq!(ask("readonly", "opencode", &cwd, &past).await.unwrap()["total"], 1);

        crate::claude::pty::pty_close(terminal).await.unwrap();
        for access in ["full", "readonly"] {
            assert_eq!(ask(access, "opencode", &cwd, &on).await.unwrap_err(), refused(&on), "{access}: the terminal ended");
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn another_agents_transcript_is_asked_for_as_claude_codes_is() {
        for cmd in ["ai_transcript", "claude_transcript"] {
            assert!(may_call(true, cmd) && may_call(false, cmd), "a read: {cmd}");
            assert!(!WRITES.contains(&cmd) && !FULL_ONLY.contains(&cmd) && !NOT_AUDITED.contains(&cmd) && !READS.contains(&cmd));
        }
        let args = json!({ "kind": "antigravity", "cwd": "/w", "sessionId": "s1", "from": 9 });
        assert_eq!(audit_detail("ai_transcript", &args).unwrap(), "antigravity session s1");
        let ok = Ok(Value::Null);
        let device = "d-ai-transcript";
        assert!(audited(device, "ai_transcript", &args, &ok));
        assert!(!audited(device, "ai_transcript", &json!({ "kind": "antigravity", "sessionId": "s1", "from": 0 }), &ok), "one row for an open chat's reads");
        assert!(audited(device, "ai_transcript", &json!({ "kind": "antigravity", "sessionId": "s2" }), &ok));
        assert!(audited(device, "ai_transcript", &args, &Err(json!("Invalid session id: x"))), "a refusal is logged");
    }

    #[test]
    fn a_device_learns_which_terminals_are_its_own_and_who_else_shows_them() {
        let info = crate::claude::pty::PtyInfo {
            id: "t".into(),
            cwd: "/w".into(),
            program: "claude".into(),
            agent: true,
            agent_kind: None,
            origin: "computer:PC".into(),
            started_at: 1,
            cols: 80,
            rows: 24,
            session: None,
        };
        let v = terminal_for(&info, "pc", Some("pc"), vec!["Pixel".into()]);
        assert_eq!((v["id"].as_str(), v["origin"].as_str(), v["mine"].as_bool(), &v["viewers"]), (Some("t"), Some("computer:PC"), Some(true), &json!(["Pixel"])));
        assert!(v.get("session").is_none());
        // another device of the same name, or the window: not this device's
        assert_eq!(terminal_for(&info, "pc2", Some("pc"), vec![])["mine"], json!(false));
        assert_eq!(terminal_for(&info, "pc", None, vec![])["mine"], json!(false));

        let c = |id: &str, name: &str, shows| (id.to_string(), name.to_string(), shows);
        // not itself (nor its older connection), not one that is only connected, each device once
        let all = vec![c("pc", "PC", true), c("pc", "PC", true), c("ph", "Pixel", true), c("ph", "Pixel", true), c("tab", "iPad", false)];
        assert_eq!(other_viewers(all.into_iter(), "pc"), vec!["Pixel".to_string()]);
    }

    #[test]
    fn a_phone_sizes_only_what_it_started() {
        // another computer's DevCat keeps the size of what it shows, whoever started it
        assert!(may_resize(true, "pc", None));
        assert!(may_resize(true, "pc", Some("phone")));
        // a phone: its own terminal only, never the window's or a computer's (or another phone's)
        assert!(may_resize(false, "phone", Some("phone")));
        assert!(!may_resize(false, "phone", None));
        assert!(!may_resize(false, "phone", Some("pc")));
        assert!(!may_resize(false, "phone", Some("other phone")));
    }

    #[test]
    fn the_windows_size_comes_back() {
        // a terminal of the window keeps its size to put back; a device's own terminals (also
        // the "phone:" ones older hosts gave a computer) have none
        assert_eq!(own_size_to_keep(false, 120, 40), Some((120, 40)));
        assert_eq!(own_size_to_keep(true, 60, 30), None);

        let mut sized = SizedMap::new();
        // the PC resizes the window's terminal: the window's 120x40 is kept, once
        note_resize(&mut sized, "t", "pc", Some((120, 40)), (200, 50));
        note_resize(&mut sized, "t", "pc", Some((200, 50)), (180, 50));
        assert_eq!(sized.get("t"), Some(&("pc".to_string(), 120, 40)));
        // a device that never resized it gets nothing back when it leaves
        assert_eq!(take_own_size(&mut sized, "t", "phone"), None);
        // the PC leaves (detach or disconnect): the window's size, then nothing more
        assert_eq!(take_own_size(&mut sized, "t", "pc"), Some((120, 40)));
        assert_eq!(take_own_size(&mut sized, "t", "pc"), None);

        // two computers: the last one to resize puts it back, the first one leaving doesn't
        note_resize(&mut sized, "t", "pc1", Some((120, 40)), (200, 50));
        note_resize(&mut sized, "t", "pc2", Some((200, 50)), (160, 45));
        assert_eq!(take_own_size(&mut sized, "t", "pc1"), None);
        assert_eq!(take_own_size(&mut sized, "t", "pc2"), Some((120, 40)));

        // asked for the window's size again: nothing to put back
        note_resize(&mut sized, "t", "pc", Some((120, 40)), (200, 50));
        note_resize(&mut sized, "t", "pc", Some((200, 50)), (120, 40));
        assert!(sized.is_empty());
        // a device's own terminal: nothing kept
        note_resize(&mut sized, "p", "pc", own_size_to_keep(true, 80, 24), (200, 50));
        assert!(sized.is_empty());

        // the window resized it itself: its size now, nothing older comes back
        PHONE_SIZED.lock().insert("w".into(), ("pc".into(), 120, 40));
        window_resized("w");
        assert!(PHONE_SIZED.lock().get("w").is_none());
    }

    #[tokio::test]
    async fn a_reconnected_device_keeps_the_size_it_shows() {
        // the old connection times out after the PC reconnected and shows the terminal again
        PHONE_SIZED.lock().insert("shown".into(), ("pc".into(), 120, 40));
        restore_sizes("pc", |p| p == "shown").await;
        assert!(PHONE_SIZED.lock().contains_key("shown"));
        PHONE_SIZED.lock().remove("shown");
    }

    #[test]
    fn a_tab_that_started_it_gets_its_size_back_from_another_screen() {
        // the window's tab (or the PC that started it) lost the size to an attached PC: the PC leaves
        let mut sized = SizedMap::new();
        note_resize(&mut sized, "t", "pc2", own_size_to_keep(false, 120, 40), (200, 50));
        assert_eq!(take_own_size(&mut sized, "t", "pc2"), Some((120, 40)));
        // the starter never leaves a size to put back for itself
        note_resize(&mut sized, "t", "pc1", own_size_to_keep(true, 120, 40), (90, 30));
        assert!(sized.is_empty());
    }

    #[test]
    fn home_expansion() {
        let h = dirs::home_dir().unwrap();
        assert_eq!(expand_home("~/Projects"), h.join("Projects").to_string_lossy());
        assert_eq!(expand_home("/tmp/x"), "/tmp/x");
    }
}

#[cfg(test)]
mod transcript_tests {
    use super::compact_entry;
    use serde_json::json;

    #[test]
    fn phones_get_entries_without_tool_output() {
        let e = json!({ "type": "user", "toolUseResult": { "stdout": "x".repeat(10_000) },
            "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "t", "content": "big output" }] } });
        let c = compact_entry(e);
        assert!(c.get("toolUseResult").is_none());
        assert_eq!(c["message"]["content"][0]["content"], "");
        assert_eq!(c["message"]["content"][0]["tool_use_id"], "t");
        let text = json!({ "type": "assistant", "message": { "role": "assistant", "content": [{ "type": "text", "text": "hi" }] } });
        assert_eq!(compact_entry(text.clone()), text);
    }
}
