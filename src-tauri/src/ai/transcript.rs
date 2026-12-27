//! What DevCat Mobile needs to show another agent's terminal as a chat: its log as the entries of a
//! Claude Code transcript (`ai_transcript`, `remote/dispatch.rs`), so the phone draws it as it draws
//! Claude Code's, and which conversation a terminal is on (`follow`).
//!
//! An agent is added here: its kind in [`KINDS`], its log's records as entries in [`page`] (in an
//! order that only grows while the log does, each the same every time: the phone reads by index, and
//! a mark tells it when what it has is no longer the log's start), and how a terminal's
//! conversation is found in [`follow`]. Each has its module: `antigravity_chat.rs`, `codex_chat.rs`,
//! `opencode_chat.rs`.
use crate::claude::pty::{self, PtyInfo};
use crate::claude::sessions::{LineEntry, LineStep, local_only, page_index, valid_session_id};
use crate::error::{AppError, AppResult};
use serde_json::{Value, json};
use std::path::Path;

/// The agent kinds (`PtyInfo::agent_kind`) whose logs can be shown as a chat. A phone is told
/// (`agents`), so it offers no chat this computer can't fill. (Codex's terminal is tied to its
/// session by the files it holds open, which can't be read on Windows.)
#[cfg(unix)]
pub const KINDS: &[&str] = &["antigravity", "codex", "opencode"];
#[cfg(not(unix))]
pub const KINDS: &[&str] = &["antigravity", "opencode"];

/// Entries of a conversation from one index on.
#[derive(Debug, Default)]
pub struct Page {
    /// How many the conversation has.
    pub total: usize,
    /// Those after the first `from`.
    pub entries: Vec<Value>,
    /// What the last of them all is. A log that was rewound or written anew has another entry at
    /// that place, so a phone that has `total` entries knows them by it.
    pub mark: String,
    /// The same of the first `from` (of all, when there are fewer): what the caller had.
    pub from_mark: String,
}

/// A mark of an entry, by what says which one it is. Empty: of no entry.
pub(super) fn mark_of(what: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    if what.is_empty() { String::new() } else { hex::encode(&Sha256::digest(what)[..8]) }
}

/// The page of a log that is one file, read a line at a time (`sessions.rs` `PageIndex`).
pub(super) fn file_page(path: &Path, lines_as: LineEntry, step_of: Option<LineStep>, upto: Option<u64>, from: usize) -> AppResult<Page> {
    let index = page_index(path);
    let mut index = index.lock();
    (index.lines_as, index.step_of, index.upto) = (Some(lines_as), step_of, upto);
    let (total, entries) = index.page(path, from)?;
    // (one that can't be told matches nothing: the phone reads from the top next time)
    let mark = |n| index.identity(path, n).ok().flatten().map_or_else(|| uuid::Uuid::new_v4().to_string(), |what| mark_of(&what));
    Ok(Page { total, entries, mark: mark(total), from_mark: mark(from.min(total)) })
}

/// Whether a terminal that is open now is on the conversation: one of this kind, in this folder.
fn on_a_terminal(kind: &str, cwd: &str, session_id: &str) -> bool {
    let folder = super::history::spellings(cwd);
    pty::list().iter().any(|t| {
        t.agent_kind.as_deref() == Some(kind)
            && (t.session.as_deref() == Some(session_id) || crate::notify::hooks::get(&t.id).is_some_and(|s| s.session_id.as_deref() == Some(session_id)))
            && super::history::spellings(&t.cwd).iter().any(|c| super::history::in_folder(&folder, c))
    })
}

/// [`page`] for a paired device: only the conversation an open terminal is on, whose screen the
/// device sees already. Any other one is "not found", as one that isn't there: past conversations
/// are for Full access, with their secrets hidden (`history::for_device`).
pub async fn page_for_device(kind: &str, cwd: String, session_id: String, provider_id: Option<String>, from: usize) -> AppResult<Page> {
    // (an id or a kind that is wrong is said so by `page`)
    if KINDS.contains(&kind) && valid_session_id(&session_id) && !on_a_terminal(kind, &cwd, &session_id) {
        return Err(not_found(&session_id));
    }
    page(kind, cwd, session_id, provider_id, from).await
}

/// The number of entries of the conversation `session_id` of the folder `cwd`, and those after the
/// first `from`. `provider_id`: the connection whose own login it belongs to, when the caller knows;
/// else it's looked for in each.
pub async fn page(kind: &str, cwd: String, session_id: String, provider_id: Option<String>, from: usize) -> AppResult<Page> {
    local_only(&cwd, "Reading the transcript")?;
    if !valid_session_id(&session_id) {
        return Err(AppError::msg(format!("Invalid session id: {session_id}")));
    }
    match kind {
        "antigravity" => super::antigravity_chat::page(cwd, session_id, provider_id, from).await,
        "codex" if KINDS.contains(&"codex") => super::codex_chat::page(cwd, session_id, from).await,
        "opencode" => super::opencode_chat::page(cwd, session_id, from).await,
        _ => Err(AppError::msg("DevCat can't show this agent's sessions as a chat")),
    }
}

/// (as `claude_transcript` says it: the phone takes it for a chat nothing is written in yet)
pub(super) fn not_found(id: &str) -> AppError {
    AppError::msg(format!("Session {id} not found"))
}

/// Keep the session of a terminal's agent current (`PtyInfo::session`, `AgentStatus::session_id`)
/// for as long as the terminal is there. `pid`: its program.
pub(crate) fn follow(info: PtyInfo, pid: Option<u32>) {
    if crate::claude::remote::Target::parse(&info.cwd).is_some() {
        return;
    }
    match (info.agent_kind.as_deref(), pid) {
        (Some("antigravity"), Some(pid)) => {
            crate::rt::spawn(super::antigravity_chat::follow(info, pid));
        }
        #[cfg(unix)]
        (Some("codex"), Some(pid)) => {
            crate::rt::spawn(super::codex_chat::follow(info, pid));
        }
        (Some("opencode"), pid) => {
            crate::rt::spawn(super::opencode_chat::follow(info, pid));
        }
        _ => {}
    }
}

/// The terminal is on the session `session` now; None: on one that can't be told.
pub(super) fn show_session(pty_id: &str, session: Option<&str>) {
    pty::set_session(pty_id, session);
    if let Some(s) = crate::notify::hooks::set_session(pty_id, session) {
        crate::notify::emit("agent-status", serde_json::to_value(&s).unwrap_or_default());
    }
}

// ---------------------------------------------------------------- the entries

/// The most characters of one text in an entry (a file a step writes, a command's output).
pub(super) const MAX_TEXT: usize = 20_000;

pub(super) fn clip(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

/// Every string in `v` cut to [`MAX_TEXT`].
pub(super) fn clipped(v: &Value) -> Value {
    match v {
        Value::String(s) => Value::String(clip(s, MAX_TEXT)),
        Value::Array(a) => Value::Array(a.iter().map(clipped).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), clipped(v))).collect()),
        v => v.clone(),
    }
}

/// The user's message. `isPlain`: the words are the user's as they are, not Claude Code's wrappers.
pub(super) fn said(at: &Value, content: Vec<Value>) -> Value {
    json!({ "type": "user", "isPlain": true, "timestamp": at, "message": { "role": "user", "content": content } })
}

pub(super) fn answered(at: &Value, id: &str, content: Vec<Value>) -> Value {
    json!({ "type": "assistant", "timestamp": at, "message": { "id": id, "role": "assistant", "content": content } })
}

/// A tool call, as an entry of its own.
pub(super) fn called(at: &Value, id: &str, name: &str, input: &Value) -> Value {
    answered(at, id, vec![json!({ "type": "tool_use", "id": id, "name": name, "input": clipped(input) })])
}

pub(super) fn returned(at: &Value, id: &str, out: &str, failed: bool) -> Value {
    json!({ "type": "user", "timestamp": at, "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": id, "content": clip(out, MAX_TEXT), "is_error": failed }] } })
}

/// The older part was summed up to make room.
pub(super) fn compacted(at: &Value) -> Value {
    json!({ "type": "user", "isCompactSummary": true, "timestamp": at, "message": { "role": "user", "content": "" } })
}

/// A patch (`*** Begin Patch`, as Codex and opencode write them) as Claude Code's tool of the same
/// job when it changes one file; else under its own name.
pub(super) fn patch_tool(patch: &str) -> (&'static str, Value) {
    let as_it_is = || ("apply_patch", json!({ "patch": patch }));
    let mut file: Option<(&str, &str)> = None;
    // (old, new) lines of each part of an update
    let mut hunks: Vec<(Vec<&str>, Vec<&str>)> = vec![];
    for l in patch.lines() {
        if let Some((kind, path)) = ["Add", "Update", "Delete"].iter().find_map(|k| l.strip_prefix("*** ")?.strip_prefix(k)?.strip_prefix(" File: ").map(|p| (*k, p.trim()))) {
            if file.is_some() || kind == "Delete" {
                return as_it_is();
            }
            file = Some((kind, path));
        } else if l.starts_with("*** Move to:") {
            return as_it_is();
        } else if l.starts_with("@@") {
            hunks.push(Default::default());
        } else if file.is_some() && !l.starts_with("***") {
            if hunks.is_empty() {
                hunks.push(Default::default());
            }
            let Some((old, new)) = hunks.last_mut() else { continue };
            match l.split_at_checked(1) {
                Some(("+", t)) => new.push(t),
                Some(("-", t)) => old.push(t),
                Some((" ", t)) => {
                    old.push(t);
                    new.push(t);
                }
                _ => {}
            }
        }
    }
    let Some((kind, path)) = file else { return as_it_is() };
    hunks.retain(|(o, n)| !o.is_empty() || !n.is_empty());
    let edit = |(o, n): &(Vec<&str>, Vec<&str>)| json!({ "old_string": o.join("\n"), "new_string": n.join("\n") });
    match (kind, hunks.as_slice()) {
        ("Add", _) => ("Write", json!({ "file_path": path, "content": hunks.iter().flat_map(|h| h.1.iter()).copied().collect::<Vec<_>>().join("\n") })),
        (_, [one]) => {
            let mut e = edit(one);
            e["file_path"] = json!(path);
            ("Edit", e)
        }
        (_, []) => as_it_is(),
        (_, many) => ("MultiEdit", json!({ "file_path": path, "edits": many.iter().map(edit).collect::<Vec<_>>() })),
    }
}

/// For the tests with a real CLI (`real_codex`, `real_opencode`): its terminal in DevCat's own pty.
#[cfg(test)]
pub(super) mod real {
    use crate::claude::pty;
    use std::time::Duration;

    /// Wait up to two minutes for `until`, printing each status the terminal gets.
    pub(crate) async fn watch(id: &str, what: &str, until: impl Fn(&str, Option<&str>) -> bool) {
        let mut last = None;
        for _ in 0..600 {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let session = pty::info(id).unwrap().session;
            let status = crate::notify::hooks::get(id);
            let (state, message, told) = status.map_or(Default::default(), |a| (a.status, a.message, a.session_id));
            let now = (state.clone(), message, session.clone(), told);
            if last.as_ref() != Some(&now) {
                println!("status {:?} {:?}, terminal session {:?}, status session {:?}", now.0, now.1, now.2, now.3);
                last = Some(now);
            }
            if until(&state, session.as_deref()) {
                return;
            }
        }
        panic!("{what}");
    }

    /// Type into the terminal as the phone does: the text, then Enter on its own.
    pub(crate) async fn send(id: &str, text: &str, pause_ms: u64) {
        pty::pty_write(id.into(), text.into()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(pause_ms)).await;
        pty::pty_write(id.into(), "\r".into()).await.unwrap();
    }

    pub(crate) async fn show(kind: &str, cwd: &str, session: &str) -> Vec<serde_json::Value> {
        let super::Page { total, entries, .. } = super::page(kind, cwd.into(), session.into(), None, 0).await.unwrap();
        for e in &entries {
            let blocks: Vec<String> = e["message"]["content"].as_array().into_iter().flatten().map(|b| format!("{}{}", b["type"].as_str().unwrap_or("?"), b["name"].as_str().map(|n| format!(":{n}")).unwrap_or_default())).collect();
            println!("entry {} {blocks:?}", e["type"]);
        }
        println!("session {session}: {total} entries");
        entries
    }

    /// The terminal's output so far, kept for a look at what its menus are.
    pub(crate) fn keep_screen(id: &str, name: &str) {
        if let Some(dir) = std::env::var_os("DEVCAT_SCREENS") {
            std::fs::write(std::path::Path::new(&dir).join(name), pty::scrollback(id).unwrap()).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patch_of_one_file_is_claude_codes_tool() {
        let add = patch_tool("*** Begin Patch\n*** Add File: note.txt\n+hi\n+there\n*** End Patch");
        assert_eq!(add, ("Write", json!({ "file_path": "note.txt", "content": "hi\nthere" })));
        let one = patch_tool("*** Begin Patch\n*** Update File: a.rs\n@@ fn a\n keep\n-old\n+new\n*** End Patch");
        assert_eq!(one, ("Edit", json!({ "file_path": "a.rs", "old_string": "keep\nold", "new_string": "keep\nnew" })));
        let two = patch_tool("*** Begin Patch\n*** Update File: a.rs\n@@\n-a\n+b\n@@\n-c\n+d\n*** End Patch");
        assert_eq!(two.0, "MultiEdit");
        assert_eq!(two.1["edits"].as_array().unwrap().len(), 2);
        for other in ["*** Begin Patch\n*** Delete File: a\n*** End Patch", "*** Begin Patch\n*** Add File: a\n+1\n*** Add File: b\n+2\n*** End Patch", "nonsense"] {
            assert_eq!(patch_tool(other).0, "apply_patch", "{other}");
        }
    }
}
