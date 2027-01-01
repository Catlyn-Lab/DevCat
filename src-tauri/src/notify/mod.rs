//! Notifications for AI agents: "finished" and "needs your input". The rules here (which
//! changes, how long a turn must run, only when away) decide; what passes goes to DevCat Mobile
//! (`to_phones`: an `agent-notify` event to the connected phones, which show it themselves, and
//! `recent` for a phone that was offline) and to the notification channels and linked chats
//! (`integrations::deliver`, which calls `to_phones`). No DevCat server or account.
//! Agent status comes from Claude Code hooks (see hooks.rs), from what Codex and Antigravity write
//! into their terminals (see osc.rs), and from opencode's plugin (see ai/opencode_chat.rs).
pub mod desktop;
pub mod hooks;
pub mod osc;

use crate::ai::AiKind;
use crate::error::{AppError, AppResult};
use once_cell::sync::{Lazy, OnceCell};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// Older files also have the ntfy fields (enabled, server, topic, token): ignored.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct NotifySettings {
    pub on_done: bool,
    pub on_input: bool,
    /// "Finished" only for turns that ran at least this long.
    pub min_seconds: u32,
    /// Skip notifications while a DevCat window is the active app.
    pub only_when_away: bool,
    /// A notification of this computer's OS for a tab of a window that isn't focused (`notify_tab`).
    pub desktop: bool,
}

impl Default for NotifySettings {
    fn default() -> Self {
        Self { on_done: true, on_input: true, min_seconds: 30, only_when_away: true, desktop: true }
    }
}

static DIR: OnceCell<PathBuf> = OnceCell::new();

fn path() -> AppResult<PathBuf> {
    DIR.get().map(|d| d.join("notify.json")).ok_or_else(|| AppError::msg("notifications not initialized"))
}

pub fn load() -> NotifySettings {
    path().ok().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save(s: &NotifySettings) -> AppResult<()> {
    let p = path()?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(s)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(tmp, p)?;
    Ok(())
}

pub fn init(data_dir: PathBuf) {
    let _ = DIR.set(data_dir);
    crate::rt::spawn(async {
        if let Err(e) = hooks::start().await {
            eprintln!("agent hooks listener failed: {e}");
        }
    });
}

/// Emit to the desktop windows and phones.
pub(crate) fn emit(event: &str, payload: Value) {
    crate::events::emit(event, payload);
}

#[cfg(feature = "gui")]
pub(crate) fn app_focused() -> bool {
    use tauri::Manager;
    crate::events::app().is_some_and(|a| a.webview_windows().values().any(|w| w.is_focused().unwrap_or(false)))
}

/// No windows: nobody is looking at the computer.
#[cfg(not(feature = "gui"))]
pub(crate) fn app_focused() -> bool {
    false
}

/// Who gets a note of an agent on this computer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Audience {
    /// The user is here: no note.
    Nobody,
    /// Another computer drives this one (the user typed there in the last hour,
    /// `remote::open_file::driving_computer`), and this window may be the active app with nobody in
    /// front of it: only the computers get the note, not the phones, the channels or the linked chats.
    Computers,
    Everyone,
}

/// The audience for a note. "Only when away" with the window focused: nobody, unless a computer
/// drives this one (`driven`): then that computer.
pub(crate) fn audience(only_when_away: bool, focused: bool, driven: bool) -> Audience {
    match (only_when_away && focused, driven) {
        (false, _) => Audience::Everyone,
        (true, true) => Audience::Computers,
        (true, false) => Audience::Nobody,
    }
}

fn audience_now(s: &NotifySettings) -> Audience {
    if !s.only_when_away {
        return Audience::Everyone;
    }
    audience(true, app_focused(), crate::remote::open_file::driving_computer().is_some())
}

/// Send `note` to `who` (see `Audience`).
async fn send(who: Audience, note: crate::integrations::Note) {
    match who {
        Audience::Nobody => {}
        Audience::Computers => to_computers(&note.title, &note.body, note.needs_you, note.open),
        Audience::Everyone => crate::integrations::deliver(note).await,
    }
}

/// Coding agents without DevCat's hooks: (program, kind). The kind is what the phone and `ai::AiKind`
/// call them. A note when their program ends by itself is all DevCat can tell of them, except the
/// ones that report in their terminal (`osc.rs`); Claude Code reports each turn through its hooks.
/// DevCat Mobile has the same list for computers that don't send the kind (`mobile/src/lib/agentkind.ts`).
const AGENT_CLIS: &[(&str, &str)] = &[
    ("codex", "codex"),
    ("gemini", "gemini"),
    ("agy", "antigravity"),
    ("antigravity", "antigravity"),
    ("cursor-agent", "cursor"),
    ("opencode", "opencode"),
    ("aider", "aider"),
    ("goose", "goose"),
    ("amp", "amp"),
    ("qwen", "qwen"),
    ("copilot", "copilot"),
    ("crush", "crush"),
    ("commandcode", "commandcode"),
    ("hermes", "hermes"),
];

/// The kind of agent `program` (a terminal's program name or path) is, if it is one of `AGENT_CLIS`.
pub fn agent_kind(program: &str) -> Option<&'static str> {
    let base = program.rsplit(['/', '\\']).next().unwrap_or(program).to_ascii_lowercase();
    // (npm's shims on Windows are `.cmd`)
    let base = [".exe", ".cmd", ".bat"].iter().find_map(|x| base.strip_suffix(x)).unwrap_or(&base);
    AGENT_CLIS.iter().find(|(p, _)| *p == base).map(|(_, kind)| *kind)
}

/// The kind of agent CLI in a terminal: by the AI connection it was opened for, which holds whatever
/// its command is called, else by its program's name. None for a shell and for Claude Code.
pub fn terminal_agent_kind(connection: Option<AiKind>, program: &str) -> Option<&'static str> {
    Some(match connection {
        // Claude Code is `PtyInfo::agent`; DevCat's own agent has no terminal
        Some(AiKind::Claude | AiKind::Agent) => return None,
        Some(AiKind::Cursor) => "cursor",
        Some(AiKind::Codex) => "codex",
        Some(AiKind::Gemini) => "gemini",
        Some(AiKind::Antigravity) => "antigravity",
        Some(AiKind::Copilot) => "copilot",
        Some(AiKind::Aider) => "aider",
        Some(AiKind::Opencode) => "opencode",
        Some(AiKind::Commandcode) => "commandcode",
        Some(AiKind::Hermes) => "hermes",
        Some(AiKind::Custom) => agent_kind(program).unwrap_or("custom"),
        None => return agent_kind(program),
    })
}

/// Is `program` one of `AGENT_CLIS`?
pub fn is_agent_cli(program: &str) -> bool {
    agent_kind(program).is_some()
}

/// The note for an agent CLI that ended by itself after `ran_ms`, if the settings want one.
pub fn exit_message(s: &NotifySettings, program: &str, cwd: &str, ran_ms: i64) -> Option<(String, String)> {
    if !s.on_done || ran_ms < i64::from(s.min_seconds) * 1000 {
        return None;
    }
    let base = program.rsplit(['/', '\\']).next().unwrap_or(program);
    Some((format!("Ended · {base} in {}", project_name(Some(cwd))), format!("{base} ended after {}.", fmt_duration(ran_ms))))
}

/// A terminal running an agent CLI (`is_agent_cli`) ended by itself (`claude::pty`).
pub(crate) async fn agent_exited(info: &crate::claude::pty::PtyInfo) {
    let s = load();
    let who = audience_now(&s);
    if who == Audience::Nobody {
        return;
    }
    let ran = crate::remote::server::now_ms() - info.started_at;
    let Some((title, body)) = exit_message(&s, &info.program, &info.cwd, ran) else { return };
    send(who, crate::integrations::Note { title, body, needs_you: false, cwd: Some(info.cwd.clone()), skip_links: vec![], url: None, open: Some(json!({ "kind": "terminal", "ptyId": info.id })) }).await;
}

fn project_name(cwd: Option<&str>) -> String {
    cwd.and_then(|c| std::path::Path::new(c).file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "agent".into())
}

pub fn fmt_duration(ms: i64) -> String {
    let s = (ms / 1000).max(0);
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m {:02}s", s / 60, s % 60),
        _ => format!("{}h {:02}m", s / 3600, (s % 3600) / 60),
    }
}

/// The notification (title, body) for a status change, if the settings want one.
pub fn message_for(s: &NotifySettings, status: &hooks::AgentStatus, change: &hooks::Change) -> Option<(String, String)> {
    let project = project_name(status.cwd.as_deref());
    match change {
        hooks::Change::Finished { ran_ms } if s.on_done && *ran_ms >= i64::from(s.min_seconds) * 1000 => {
            Some((format!("Finished · {project}"), format!("The agent finished after {}.", fmt_duration(*ran_ms))))
        }
        hooks::Change::NeedsInput { message } if s.on_input => Some((format!("{} · {project}", if message.to_lowercase().contains("permission") { "Approval" } else { "Needs you" }), message.clone())),
        _ => None,
    }
}

/// What a tab's system notification says: the tab's title and that it needs the user or finished,
/// nothing else of the tab. None: the settings don't want it.
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
pub fn tab_note(s: &NotifySettings, title: &str, needs_you: bool, ran_ms: i64) -> Option<(String, String)> {
    let wanted = if needs_you { s.on_input } else { s.on_done && ran_ms >= i64::from(s.min_seconds) * 1000 };
    if !s.desktop || !wanted {
        return None;
    }
    // (a terminal's title comes from its program: one line, not too long)
    let title: String = title.chars().map(|c| if c.is_control() { ' ' } else { c }).take(120).collect();
    Some((title, if needs_you { "Needs you" } else { "Finished" }.into()))
}

/// A tab of the calling window needs the user or finished while its page had no focus.
#[cfg(feature = "gui")]
#[tauri::command]
pub async fn notify_tab(window: tauri::Window, title: String, needs_you: bool, ran_ms: i64) -> AppResult<()> {
    use tauri::Manager;
    let s = load();
    // (`windows`, not `app_focused`: that one misses a window with a Review page in it)
    let here = window.is_focused().unwrap_or(false) || (s.only_when_away && window.app_handle().windows().values().any(|w| w.is_focused().unwrap_or(false)));
    if let Some((title, body)) = tab_note(&s, &title, needs_you, ran_ms).filter(|_| !here) {
        desktop::show(title, body, json!({ "window": window.label() }));
    }
    Ok(())
}

/// A notification as phones get it (event `agent-notify`, and `recent`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneNote {
    /// This run of DevCat (`seq` starts again when it restarts).
    pub boot: String,
    pub seq: u64,
    pub at: i64,
    /// What it is, then from where ("Approval · storefront"); never the computer's name.
    pub title: String,
    /// Only the message.
    pub body: String,
    pub needs_you: bool,
    /// From "Send a test": phones show it even while the app is on screen.
    pub test: bool,
    /// What tapping it opens (`integrations::Note::open`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open: Option<Value>,
}

/// The last notifications, for a phone that was offline when they went out.
const KEEP_NOTES: usize = 50;
static NOTES: Lazy<Mutex<VecDeque<PhoneNote>>> = Lazy::new(Mutex::default);
static SEQ: AtomicU64 = AtomicU64::new(0);
static BOOT: Lazy<String> = Lazy::new(|| hex::encode(crate::remote::store::random_bytes::<8>()));

fn make_note(title: &str, body: &str, needs_you: bool, test: bool, open: Option<Value>) -> PhoneNote {
    PhoneNote {
        boot: BOOT.clone(),
        seq: SEQ.fetch_add(1, Ordering::Relaxed) + 1,
        at: crate::remote::server::now_ms(),
        title: title.chars().take(200).collect(),
        body: body.chars().take(1000).collect(),
        needs_you,
        test,
        open,
    }
}

/// The same note as `to_phones`, for the computers connected to this one only (not kept for a
/// phone that comes later).
pub(crate) fn to_computers(title: &str, body: &str, needs_you: bool, open: Option<Value>) {
    let s = load();
    if !(if needs_you { s.on_input } else { s.on_done }) {
        return;
    }
    let payload = serde_json::to_value(make_note(title, body, needs_you, false, open)).unwrap_or(Value::Null);
    for c in crate::remote::connected_clients().iter().filter(|c| c.is_computer()) {
        c.send_event("agent-notify", payload.clone());
    }
}

/// A note about one of the user's bots: their own setting (all, only what needs the user, off;
/// `bots::engine::Tell`) decided about it already.
pub(crate) fn from_bot(open: &Option<Value>) -> bool {
    open.as_ref().is_some_and(|o| o["kind"] == "bot")
}

/// Something a bot said, or needs the user for: every phone, and this computer's own
/// notifications while DevCat isn't the active app.
pub(crate) async fn bot(title: String, body: String, needs_you: bool, open: Value) {
    if load().desktop && !crate::events::headless() && !app_focused() {
        desktop::show(title.clone(), body.clone(), json!({ "open": open }));
    }
    crate::integrations::deliver(crate::integrations::Note { title, body, needs_you, cwd: None, skip_links: vec![], url: None, open: Some(open) }).await;
}

/// Send a notification to the paired phones (DevCat Mobile shows it). Callers applied the
/// rules already; "finished" / "needs you" turned off here stays off for phones too.
pub(crate) fn to_phones(title: &str, body: &str, needs_you: bool, test: bool, open: Option<Value>) {
    let s = load();
    if !test && !from_bot(&open) && !(if needs_you { s.on_input } else { s.on_done }) {
        return;
    }
    let note = make_note(title, body, needs_you, test, open);
    {
        let mut n = NOTES.lock();
        n.push_back(note.clone());
        while n.len() > KEEP_NOTES {
            n.pop_front();
        }
    }
    emit("agent-notify", serde_json::to_value(&note).unwrap_or(Value::Null));
}

/// The kept notifications (a phone shows the ones newer than what it saw, see `to_phones`).
pub fn recent() -> Value {
    json!({ "boot": *BOOT, "notes": NOTES.lock().iter().filter(|n| !n.test).cloned().collect::<Vec<_>>() })
}

/// A scheduled DevCat Agent job finished (`needs_you` false) or waits for the user, as the
/// settings want it (agent_jobs.rs).
pub(crate) async fn job(title: &str, message: &str, needs_you: bool, open: Option<Value>) {
    let s = load();
    let who = audience_now(&s);
    if !(if needs_you { s.on_input } else { s.on_done }) || who == Audience::Nobody {
        return;
    }
    // the phones, the notification channels (Discord, Slack, webhooks) and linked chats
    send(who, crate::integrations::Note { title: title.into(), body: message.into(), needs_you, cwd: None, skip_links: vec![], url: None, open }).await;
}

/// An agent in `cwd` waits for the user (`what`: "Approval", "Question"…; `body`: what it asks), as the settings want it: a phone's
/// Claude Code chat (remote/claude_chat.rs); `open`: what tapping the notification opens.
pub(crate) async fn needs_you(what: &str, cwd: &str, body: String, open: Value) {
    let s = load();
    let who = audience_now(&s);
    if !s.on_input || who == Audience::Nobody {
        return;
    }
    let title = format!("{what} · {}", project_name(Some(cwd)));
    send(who, crate::integrations::Note { title, body, needs_you: true, cwd: Some(cwd.to_string()), skip_links: vec![], url: None, open: Some(open) }).await;
}

pub(crate) async fn on_change(status: &hooks::AgentStatus, change: hooks::Change) {
    let s = load();
    let who = audience_now(&s);
    if who == Audience::Nobody {
        return;
    }
    let Some((title, body)) = message_for(&s, status, &change) else { return };
    // the phones, the notification channels and the chats linked to the agent's folder
    send(who, crate::integrations::Note {
        title,
        body,
        needs_you: matches!(change, hooks::Change::NeedsInput { .. }),
        cwd: status.cwd.clone(),
        skip_links: vec![],
        url: None,
        open: Some(json!({ "kind": "terminal", "ptyId": status.pty_id })),
    })
    .await;
}

// ---------------------------------------------------------------- commands

#[cfg_attr(feature = "gui", tauri::command)]
pub async fn notify_settings() -> AppResult<NotifySettings> {
    Ok(load())
}

#[cfg_attr(feature = "gui", tauri::command)]
pub async fn notify_save(settings: NotifySettings) -> AppResult<NotifySettings> {
    save(&settings)?;
    emit("notify-settings", serde_json::to_value(&settings)?);
    Ok(settings)
}

/// A test notification to the paired phones (the channels have their own test).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn notify_test() -> AppResult<()> {
    to_phones("DevCat", "Test notification: you'll get these when an agent finishes or needs you.", false, true, None);
    Ok(())
}

/// Status of every agent DevCat knows about (from hooks).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn agents_status() -> AppResult<Vec<hooks::AgentStatus>> {
    Ok(hooks::all())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(cwd: &str) -> hooks::AgentStatus {
        let (s, _) = hooks::apply("t-msg", &json!({ "hook_event_name": "Stop", "cwd": cwd }), 0);
        s
    }

    #[test]
    fn agent_clis_and_their_kinds() {
        assert_eq!(agent_kind("agy"), Some("antigravity"));
        assert_eq!(agent_kind("/Users/me/.local/bin/agy"), Some("antigravity"));
        assert_eq!(agent_kind(r"C:\tools\AGY.EXE"), Some("antigravity"));
        assert_eq!(agent_kind(r"C:\npm\codex.cmd"), Some("codex"));
        assert_eq!(agent_kind("cursor-agent"), Some("cursor"));
        for p in ["zsh", "claude", "agyx", "node", ""] {
            assert_eq!(agent_kind(p), None, "{p}");
        }
        // a connection says it, whatever its command is called
        assert_eq!(terminal_agent_kind(Some(AiKind::Cursor), "agent"), Some("cursor"));
        assert_eq!(terminal_agent_kind(Some(AiKind::Antigravity), "my-agy.sh"), Some("antigravity"));
        assert_eq!(terminal_agent_kind(Some(AiKind::Custom), "my-cli"), Some("custom"));
        assert_eq!(terminal_agent_kind(Some(AiKind::Custom), "agy"), Some("antigravity"));
        assert_eq!(terminal_agent_kind(Some(AiKind::Claude), "wrapper"), None);
        assert_eq!(terminal_agent_kind(None, "zsh"), None);
    }

    #[test]
    fn messages_follow_settings() {
        let s = NotifySettings::default();
        let st = status("/Users/me/Projects/storefront");
        let (title, body) = message_for(&s, &st, &hooks::Change::Finished { ran_ms: 192_000 }).unwrap();
        assert_eq!((title.as_str(), body.as_str()), ("Finished · storefront", "The agent finished after 3m 12s."));
        assert!(message_for(&s, &st, &hooks::Change::Finished { ran_ms: 5_000 }).is_none(), "short turn");
        let (title, _) = message_for(&s, &st, &hooks::Change::NeedsInput { message: "Claude needs your permission to use Bash".into() }).unwrap();
        assert_eq!(title, "Approval · storefront");
        let off = NotifySettings { on_input: false, ..s };
        assert!(message_for(&off, &st, &hooks::Change::NeedsInput { message: "x".into() }).is_none());
        assert!(message_for(&off, &st, &hooks::Change::Other).is_none());
    }

    #[test]
    fn a_tab_note_has_the_title_and_follows_the_settings() {
        let s = NotifySettings::default();
        assert_eq!(tab_note(&s, "api\ntests", true, 0), Some(("api tests".into(), "Needs you".into())));
        assert_eq!(tab_note(&s, "api", false, 30_000).map(|n| n.1), Some("Finished".into()));
        assert_eq!(tab_note(&s, "api", false, 29_000), None, "a short turn");
        assert_eq!(tab_note(&NotifySettings { desktop: false, ..s.clone() }, "api", true, 0), None);
        assert_eq!(tab_note(&NotifySettings { on_input: false, ..s.clone() }, "api", true, 0), None);
        assert_eq!(tab_note(&NotifySettings { on_done: false, ..s }, "api", false, 90_000), None);
        let old: NotifySettings = serde_json::from_value(json!({ "onDone": true })).unwrap();
        assert!(old.desktop, "on for settings saved before the switch");
    }

    #[test]
    fn agent_clis_without_hooks_get_a_note_when_they_end() {
        for p in ["codex", "/opt/homebrew/bin/gemini", "agy", r"C:\tools\codex.exe", "OpenCode"] {
            assert!(is_agent_cli(p), "{p}");
        }
        // Claude Code reports through its hooks; shells and other programs aren't agents
        for p in ["claude", "zsh", "bash", "htop", "codex-helper", ""] {
            assert!(!is_agent_cli(p), "{p}");
        }
        let s = NotifySettings::default();
        let (title, body) = exit_message(&s, "codex", "/Users/me/app", 125_000).unwrap();
        assert_eq!((title.as_str(), body.as_str()), ("Ended · codex in app", "codex ended after 2m 05s."));
        assert!(exit_message(&s, "codex", "/Users/me/app", 5_000).is_none(), "a short run");
        assert!(exit_message(&NotifySettings { on_done: false, ..s }, "codex", "/a", 125_000).is_none());
    }

    #[test]
    fn old_ntfy_settings_still_load() {
        let s: NotifySettings = serde_json::from_value(json!({ "enabled": true, "server": "https://ntfy.sh", "topic": "devcat-x", "onDone": false, "minSeconds": 5 })).unwrap();
        assert_eq!(s, NotifySettings { on_done: false, min_seconds: 5, ..Default::default() });
    }

    #[test]
    fn phones_get_numbered_notes_and_tests_stay_live_only() {
        let before = SEQ.load(Ordering::Relaxed);
        to_phones("api: finished", "done", false, false, Some(json!({ "kind": "terminal", "ptyId": "T1" })));
        to_phones("DevCat", "test", false, true, None);
        let r = recent();
        let notes = r["notes"].as_array().unwrap();
        let last = notes.last().unwrap();
        assert_eq!((last["title"].as_str(), last["test"].as_bool()), (Some("api: finished"), Some(false)));
        assert_eq!(last["open"]["ptyId"], "T1");
        assert!(last["seq"].as_u64().unwrap() > before);
        assert!(notes.iter().all(|n| n["test"] == false));
        assert_eq!(r["boot"], last["boot"]);
    }

    #[test]
    fn who_gets_a_note() {
        use Audience::*;
        // away, or "only when away" off: everyone
        assert_eq!(audience(true, false, false), Everyone);
        assert_eq!(audience(true, false, true), Everyone);
        assert_eq!(audience(false, true, true), Everyone);
        // here: nobody; driven from a computer: that computer only
        assert_eq!(audience(true, true, false), Nobody);
        assert_eq!(audience(true, true, true), Computers);
    }

    #[test]
    fn durations() {
        assert_eq!(fmt_duration(45_000), "45s");
        assert_eq!(fmt_duration(3_725_000), "1h 02m");
    }
}
