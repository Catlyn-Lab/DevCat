//! What DevCat Mobile needs to show another agent's terminal as a chat: its log as the entries of a
//! Claude Code transcript (`ai_transcript`, `remote/dispatch.rs`), so the phone draws it as it draws
//! Claude Code's, and which conversation a terminal is on (`follow`).
//!
//! An agent is added here: its kind in [`KINDS`], its log's lines as entries in [`page`] (at most one
//! per line, the same every time: the phone reads by index), and how a terminal's conversation is
//! found in [`follow`]. Antigravity's is `antigravity_chat.rs`.
use crate::claude::pty::PtyInfo;
use crate::claude::sessions::{local_only, valid_session_id};
use crate::error::{AppError, AppResult};
use serde_json::Value;

/// The agent kinds (`PtyInfo::agent_kind`) whose logs can be shown as a chat. A phone is told
/// (`agents`), so it offers no chat this computer can't fill.
pub const KINDS: &[&str] = &["antigravity"];

/// The number of entries of the conversation `session_id` of the folder `cwd`, and those after the
/// first `from`. `provider_id`: the connection whose own login it belongs to, when the caller knows;
/// else it's looked for in each.
pub async fn page(kind: &str, cwd: String, session_id: String, provider_id: Option<String>, from: usize) -> AppResult<(usize, Vec<Value>)> {
    local_only(&cwd, "Reading the transcript")?;
    if !valid_session_id(&session_id) {
        return Err(AppError::msg(format!("Invalid session id: {session_id}")));
    }
    match kind {
        "antigravity" => super::antigravity_chat::page(cwd, session_id, provider_id, from).await,
        _ => Err(AppError::msg("DevCat can't show this agent's sessions as a chat")),
    }
}

/// Keep the session of a terminal's agent current (`PtyInfo::session`, `AgentStatus::session_id`)
/// for as long as the terminal is there. `pid`: its program.
pub(crate) fn follow(info: PtyInfo, pid: Option<u32>) {
    let local = crate::claude::remote::Target::parse(&info.cwd).is_none();
    if let (true, Some("antigravity"), Some(pid)) = (local, info.agent_kind.as_deref(), pid) {
        crate::rt::spawn(super::antigravity_chat::follow(info, pid));
    }
}
