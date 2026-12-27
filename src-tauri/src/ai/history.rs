//! Past sessions of every coding agent DevCat runs, per folder, and one of them as readable text (the
//! Sessions list of the AI workspace, "Copy conversation"). Only reads what each CLI writes itself:
//!
//! | agent        | where                                                                             |
//! |--------------|-----------------------------------------------------------------------------------|
//! | Claude Code  | `~/.claude/projects` (`claude::sessions`)                                          |
//! | DevCat Agent | DevCat's own chat files (`agent.rs`)                                               |
//! | Codex        | `$CODEX_HOME` or `~/.codex`: `sessions/Y/M/D/rollout-*.jsonl`, `session_index.jsonl` |
//! | Antigravity  | `~/.gemini/antigravity-cli`: `conversation_summaries.db`, `brain/<id>/…/transcript_full.jsonl`; a connection with its own login has its own (`antigravity_account.rs`) |
//! | opencode     | `$XDG_DATA_HOME/opencode` or `~/.local/share/opencode`: `opencode.db`               |
//! | Command Code | `~/.commandcode/projects/<folder>/<id>.jsonl`, `<id>.meta.json`                     |
//! | Gemini CLI   | `~/.gemini/tmp/<project>/chats/session-*.json(l)`, `<project>/.project_root`        |
//! | Copilot      | `$COPILOT_HOME` or `~/.copilot`: `session-state/<id>/events.jsonl`                  |
//! | Hermes       | `$HERMES_HOME`, `~/.hermes` or `%LOCALAPPDATA%\hermes`: `state.db`                  |
//! | Aider        | `.aider.chat.history.md` in the folder or its repository's root                    |
//!
//! The first six were checked against real files; Gemini, Copilot, Hermes and Aider against their
//! published source or docs. Cursor's store is not documented and a Custom command's is not known:
//! neither is guessed at ([`UNREADABLE`]). Nothing here writes: databases are opened read-only.
//!
//! Of a history file larger than [`MAX_READ`] only the start and the end are read, of a chat in a
//! database only that much text; the list and the conversation say so.
//!
//! Paired devices with full access may call both commands too, for folders of this computer only
//! (`remote/dispatch.rs`, [`for_device`]).
use super::{AiKind, store};
use crate::claude::SessionMeta;
use crate::claude::sessions::{clip, find_session_file, prompt_text, same_path, valid_session_id};
use crate::error::{AppError, AppResult};
use chrono::{DateTime, SecondsFormat, Utc};
use futures::TryStreamExt;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::Value;
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
use sqlx::{ConnectOptions, Connection, Row};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Agents whose past chats DevCat can't read, and why (the Sessions list says so).
const UNREADABLE: &[(AiKind, &str)] = &[
    (AiKind::Cursor, "Cursor doesn't document how its CLI keeps chats, so DevCat can't list them."),
    (AiKind::Custom, "DevCat doesn't know where a custom command keeps its history."),
];

/// The most read of one history file, or of one chat's text in a database.
const MAX_READ: u64 = devcat_harness::tools::chat_search::MAX_FILE_BYTES;
/// Of a larger file: its start (what the session is, its first message), the rest from its end.
const HEAD: u64 = MAX_READ / 5;
/// The most read of a small file next to them (a title, a list of projects).
const MAX_SMALL: u64 = 4 * 1024 * 1024;

/// A past session of one agent.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiSession {
    #[serde(flatten)]
    pub meta: SessionMeta,
    pub kind: AiKind,
    /// The connection whose own login it belongs to (Antigravity accounts); None: any of its kind.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    /// The CLI's arguments that go on with it; empty when it can't resume one session.
    pub resume: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Note {
    pub kind: AiKind,
    pub why: String,
    /// Its history is there but reading it failed (else: DevCat can't read this agent's at all).
    pub failed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AiSessions {
    pub sessions: Vec<AiSession>,
    pub notes: Vec<Note>,
}

/// A conversation as Markdown.
#[derive(Debug, Clone, Serialize)]
pub struct Conversation {
    pub markdown: String,
    pub messages: usize,
    /// Something that looked like a secret was left out.
    pub hidden: bool,
}

/// One message of a conversation: what the user typed or the agent answered, without tool calls.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Turn {
    pub user: bool,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Chat {
    pub(super) id: String,
    cwd: String,
    title: Option<String>,
    created: Option<String>,
    pub(super) updated: Option<String>,
    branch: Option<String>,
    turns: Vec<Turn>,
    /// Listed before and not changed since: its text wasn't read again.
    known: Option<SessionMeta>,
    /// It is longer than [`MAX_READ`]: parts of it are missing.
    cut: bool,
}

impl Chat {
    pub(super) fn folder(&self) -> &str {
        &self.cwd
    }
    fn say(&mut self, user: bool, text: &str) {
        let text = text.trim();
        if !text.is_empty() {
            self.turns.push(Turn { user, text: text.to_string() });
        }
    }
    /// [`Chat::say`] for a chat in a database, of which `left` bytes may still be read; false: that's all.
    fn say_within(&mut self, user: bool, text: &str, left: &mut usize) -> bool {
        self.cut = text.len() > *left;
        self.say(user, &text[..text.floor_char_boundary(*left)]);
        *left = left.saturating_sub(text.len());
        !self.cut
    }
    fn at(&mut self, ts: Option<&str>) {
        if let Some(t) = ts.and_then(iso) {
            self.created.get_or_insert_with(|| t.clone());
            self.updated = Some(t);
        }
    }
    /// None for one the user never wrote in.
    fn meta(&self) -> Option<SessionMeta> {
        if let Some(m) = &self.known {
            return Some(m.clone());
        }
        let first = self.turns.iter().find(|t| t.user)?;
        let last = self.turns.iter().rfind(|t| t.user)?;
        Some(SessionMeta {
            id: self.id.clone(),
            title: clip(self.title.as_deref().map(str::trim).filter(|t| !t.is_empty()).unwrap_or(&first.text)),
            first_prompt: Some(clip(&first.text)),
            last_prompt: Some(clip(&last.text)),
            created_at: self.created.clone(),
            updated_at: self.updated.clone(),
            message_count: self.turns.len(),
            git_branch: self.branch.clone(),
            cost_usd: None,
            context_tokens: None,
            cut: self.cut,
        })
    }
}

/// How the agent's CLI goes on with session `id`.
pub(crate) fn resume_args(kind: AiKind, id: &str) -> Vec<String> {
    let flag = |f: &str| vec![f.to_string(), id.to_string()];
    match kind {
        AiKind::Claude | AiKind::Gemini | AiKind::Commandcode | AiKind::Hermes => flag("--resume"),
        AiKind::Codex => flag("resume"),
        AiKind::Antigravity => flag("--conversation"),
        AiKind::Opencode => flag("--session"),
        AiKind::Copilot => vec![format!("--resume={id}")],
        // Aider only takes its whole history file back; DevCat Agent chats open in DevCat
        AiKind::Aider | AiKind::Agent | AiKind::Cursor | AiKind::Custom => vec![],
    }
}

// ---------------------------------------------------------------- small helpers

fn fmt(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// Any of the CLIs' timestamps as RFC 3339 in UTC, so they sort as text.
fn iso(s: &str) -> Option<String> {
    DateTime::parse_from_rfc3339(s).or_else(|_| DateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f%:z")).ok().map(|t| fmt(t.with_timezone(&Utc)))
}

fn iso_ms(ms: i64) -> Option<String> {
    DateTime::<Utc>::from_timestamp_millis(ms).map(fmt)
}

fn mtime_iso(p: &Path) -> Option<String> {
    p.metadata().ok()?.modified().ok().map(|t| fmt(t.into()))
}

fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_default()
}

fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// The folder as given and with its links resolved (`/tmp` and `/private/tmp`).
pub(super) fn spellings(cwd: &str) -> Vec<String> {
    let mut v = vec![cwd.to_string()];
    if let Ok(c) = std::fs::canonicalize(cwd) {
        let c = c.to_string_lossy().trim_start_matches(r"\\?\").to_string();
        if !v.contains(&c) {
            v.push(c);
        }
    }
    v
}

pub(super) fn in_folder(folder: &[String], cwd: &str) -> bool {
    !cwd.is_empty() && folder.iter().any(|f| same_path(f, cwd))
}

/// Whether [`lines`] leaves out the middle of this file.
fn too_long(path: &Path) -> bool {
    path.metadata().is_ok_and(|m| m.len() > MAX_READ)
}

/// The lines of a file; of one larger than [`MAX_READ`] those of its start and of its end.
pub(super) fn lines(path: &Path) -> impl Iterator<Item = String> {
    lines_and_gap(path).map(|(_, l)| l)
}

/// [`lines`], each with whether what comes before it in the file was left out.
fn lines_and_gap(path: &Path) -> impl Iterator<Item = (bool, String)> {
    let path = path.to_path_buf();
    let size = path.metadata().map_or(0, |m| m.len());
    // (from, how much), the last one first
    let mut parts = if size > MAX_READ { vec![(size - (MAX_READ - HEAD), MAX_READ - HEAD), (0, HEAD)] } else { vec![(0, MAX_READ)] };
    let mut r: Option<BufReader<std::io::Take<std::fs::File>>> = None;
    let mut buf = Vec::new();
    let mut gap = false;
    std::iter::from_fn(move || {
        loop {
            if r.is_none() {
                let (from, len) = parts.pop()?;
                gap = from > 0;
                let mut f = std::fs::File::open(&path).ok()?;
                f.seek(SeekFrom::Start(from)).ok()?;
                let mut part = BufReader::with_capacity(256 * 1024, f.take(len));
                if from > 0 {
                    // the rest of a line that starts before it
                    part.skip_until(b'\n').ok()?;
                }
                r = Some(part);
            }
            buf.clear();
            match r.as_mut()?.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => r = None,
                Ok(_) => return Some((std::mem::take(&mut gap), String::from_utf8_lossy(&buf).into_owned())),
            }
        }
    })
}

/// All of a file of at most `max` bytes; None for a larger one.
fn whole(path: &Path, max: u64) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    std::fs::File::open(path).ok()?.take(max + 1).read_to_end(&mut out).ok()?;
    (out.len() as u64 <= max).then_some(out)
}

fn dirs_in(p: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default()
}

fn files_in(p: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect()).unwrap_or_default()
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The text of a content field: a string, or the text of its parts (`{"text": …}`), joined.
fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().map(text_of).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n"),
        Value::Object(o) => o.get("text").and_then(Value::as_str).unwrap_or_default().to_string(),
        _ => String::new(),
    }
}

/// The text blocks (`"type": "text"`) of a message, without tool calls, results and thinking.
fn text_blocks(content: &Value) -> String {
    match content {
        Value::Array(b) => b.iter().filter(|b| b["type"] == "text").map(text_of).filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join("\n\n"),
        Value::String(s) => s.clone(),
        _ => String::new(),
    }
}

type Version = (Option<SystemTime>, u64);
type Metas = HashMap<PathBuf, (Version, Option<(String, SessionMeta)>)>;
/// file → (its folder, meta) as of its time and size: the list is asked for again and again, and a
/// long session's file runs to megabytes. None: no session in it.
static CACHE: Lazy<Mutex<Metas>> = Lazy::new(Default::default);

/// The session in a file, for the list: from the cache while the file didn't change.
fn listed(path: &Path, folder: &[String], read: impl FnOnce(&Path) -> Option<Chat>) -> Option<SessionMeta> {
    let md = path.metadata().ok()?;
    let version = (md.modified().ok(), md.len());
    let hit = CACHE.lock().get(path).filter(|(v, _)| *v == version).map(|(_, m)| m.clone());
    let found = hit.unwrap_or_else(|| {
        let m = read(path).and_then(|c| Some((c.cwd.clone(), c.meta()?)));
        CACHE.lock().insert(path.to_path_buf(), (version, m.clone()));
        m
    });
    found.filter(|(cwd, _)| in_folder(folder, cwd)).map(|(_, m)| m)
}

/// The same for chats in a database: (database, id) → (when it changed, meta).
static DB_CACHE: Lazy<Mutex<HashMap<(PathBuf, String), (Option<String>, SessionMeta)>>> = Lazy::new(Default::default);

/// Whether the list has this chat as it is now (then `known` is set and its text needn't be read).
fn known(db: &Path, c: &mut Chat) -> bool {
    c.known = DB_CACHE.lock().get(&(db.to_path_buf(), c.id.clone())).filter(|(at, m)| *at == c.updated && c.title.as_deref().is_none_or(|t| t.trim().is_empty() || m.title == clip(t))).map(|(_, m)| m.clone());
    c.known.is_some()
}

fn remember(db: &Path, c: &Chat) {
    if let Some(m) = c.meta() {
        DB_CACHE.lock().insert((db.to_path_buf(), c.id.clone()), (c.updated.clone(), m));
    }
}

pub(super) async fn open_db(path: &Path) -> AppResult<SqliteConnection> {
    let opts = SqliteConnectOptions::new().filename(path).read_only(true).create_if_missing(false).busy_timeout(Duration::from_secs(2));
    Ok(opts.connect().await?)
}

// ---------------------------------------------------------------- Codex

pub(super) fn codex_files(root: &Path) -> Vec<PathBuf> {
    // sessions/2026/12/20/rollout-….jsonl
    let days = dirs_in(&root.join("sessions")).iter().flat_map(|y| dirs_in(y)).flat_map(|m| dirs_in(&m)).collect::<Vec<_>>();
    days.iter().flat_map(|d| files_in(d)).filter(|p| p.extension().is_some_and(|x| x == "jsonl")).collect()
}

/// Text Codex puts in the conversation in the user's name.
pub(super) fn codex_injected(payload: &Value, text: &str) -> bool {
    if let Some(kinds) = payload.pointer("/internal_chat_message_metadata_passthrough/content_item_kinds").and_then(Value::as_array) {
        return !kinds.iter().any(|k| k.as_str().is_some_and(|k| k.starts_with("user.")));
    }
    let t = text.trim_start();
    ["<environment_context>", "<user_instructions>", "<turn_aborted>", "# AGENTS.md instructions"].iter().any(|w| t.starts_with(w))
}

fn codex_chat(path: &Path) -> Option<Chat> {
    let mut c = Chat { cut: too_long(path), ..Chat::default() };
    for (i, l) in lines(path).enumerate() {
        if i > 0 && !l.contains("\"role\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&l) else { continue };
        let p = &v["payload"];
        if v["type"] == "session_meta" {
            // a helper's own thread, not a conversation with the user
            if p["thread_source"] == "subagent" || p["source"].get("subagent").is_some() {
                return None;
            }
            c.id = p["id"].as_str()?.to_string();
            c.cwd = p["cwd"].as_str()?.to_string();
            c.branch = p.pointer("/git/branch").and_then(Value::as_str).map(String::from);
            c.at(v["timestamp"].as_str());
        } else if c.id.is_empty() {
            return None;
        } else if v["type"] == "response_item" && p["type"] == "message" {
            let text = text_of(&p["content"]);
            match p["role"].as_str() {
                Some("user") if !codex_injected(p, &text) => c.say(true, &text),
                Some("assistant") => c.say(false, &text),
                _ => continue,
            }
            c.at(v["timestamp"].as_str());
        }
    }
    (!c.id.is_empty()).then_some(c)
}

/// Codex's names for its sessions; the last line of one wins.
fn codex_names(root: &Path) -> HashMap<String, String> {
    lines(&root.join("session_index.jsonl"))
        .filter_map(|l| serde_json::from_str::<Value>(&l).ok())
        .filter_map(|v| Some((v["id"].as_str()?.to_string(), v["thread_name"].as_str().filter(|t| !t.trim().is_empty())?.to_string())))
        .collect()
}

fn codex_list(root: &Path, folder: &[String]) -> Vec<SessionMeta> {
    let names = codex_names(root);
    codex_files(root)
        .iter()
        .filter_map(|f| listed(f, folder, codex_chat))
        .map(|mut m| {
            if let Some(n) = names.get(&m.id) {
                m.title = clip(n);
            }
            m
        })
        .collect()
}

fn codex_find(root: &Path, id: &str) -> Option<Chat> {
    let f = codex_files(root).into_iter().find(|p| p.file_stem().is_some_and(|s| s.to_string_lossy().ends_with(id)))?;
    let mut c = codex_chat(&f).filter(|c| c.id == id)?;
    c.title = codex_names(root).remove(id);
    Some(c)
}

// ---------------------------------------------------------------- Antigravity

/// `file:///Users/me/a%20b` → `/Users/me/a b`, `file:///c%3A/x` → `c:/x`.
fn uri_path(uri: &str) -> Option<String> {
    let p = crate::review::serve::percent_decode(uri.strip_prefix("file://")?)?;
    let drive = p.len() > 2 && p.starts_with('/') && p.as_bytes()[2] == b':';
    Some(if drive { p[1..].to_string() } else { p })
}

/// What the user typed, without what the CLI adds around it.
pub(super) fn agy_request(s: &str) -> &str {
    match (s.find("<USER_REQUEST>"), s.rfind("</USER_REQUEST>")) {
        (Some(a), Some(b)) if a + 14 <= b => &s[a + 14..b],
        _ => s,
    }
}

/// The conversation's text, and whether parts of it are missing.
fn agy_turns(root: &Path, id: &str) -> (Vec<Turn>, bool) {
    let dir = root.join("brain").join(id).join(".system_generated").join("logs");
    // `transcript.jsonl` has long answers cut
    let Some(f) = ["transcript_full.jsonl", "transcript.jsonl"].iter().map(|n| dir.join(n)).find(|p| p.is_file()) else { return (vec![], false) };
    let mut c = Chat::default();
    for v in lines(&f).filter_map(|l| serde_json::from_str::<Value>(&l).ok()) {
        let text = v["content"].as_str().unwrap_or_default();
        match v["type"].as_str() {
            Some("USER_INPUT") => c.say(true, agy_request(text)),
            Some("PLANNER_RESPONSE") => c.say(false, text),
            _ => {}
        }
    }
    (c.turns, too_long(&f))
}

/// Each conversation of `root` (or the one `id`) with a folder of its workspace.
pub(super) async fn agy_rows(root: &Path, id: Option<&str>) -> AppResult<Vec<Chat>> {
    let db = root.join("conversation_summaries.db");
    if !db.is_file() {
        return Ok(vec![]);
    }
    let mut conn = open_db(&db).await?;
    let rows = sqlx::query("SELECT conversation_id, title, workspace_uris, CAST(last_modified_time AS TEXT) AS at FROM conversation_summaries WHERE nesting_depth = 0 AND (?1 IS NULL OR conversation_id = ?1)")
        .bind(id.map(String::from))
        .fetch_all(&mut conn)
        .await;
    let _ = conn.close().await;
    Ok(rows?
        .iter()
        .flat_map(|r| {
            let id: String = r.get("conversation_id");
            let uris: Vec<String> = serde_json::from_str(r.get::<&str, _>("workspace_uris")).unwrap_or_default();
            let (title, at) = (r.get::<String, _>("title"), r.get::<Option<String>, _>("at"));
            let at = at.as_deref().and_then(iso);
            // one per folder of its workspace: `in_folder` picks the one asked for
            uris.iter().filter_map(|u| uri_path(u)).map(|cwd| Chat { id: id.clone(), cwd, title: Some(title.clone()), created: None, updated: at.clone(), ..Chat::default() }).collect::<Vec<_>>()
        })
        .filter(|c| valid_session_id(&c.id))
        .collect())
}

async fn agy_list(root: &Path, folder: &[String]) -> AppResult<Vec<SessionMeta>> {
    let rows = agy_rows(root, None).await?;
    Ok(rows
        .into_iter()
        .filter(|c| in_folder(folder, &c.cwd))
        .filter_map(|mut c| {
            // its text, read again only when the file changed; title and time from the database
            let log = root.join("brain").join(&c.id).join(".system_generated").join("logs").join("transcript_full.jsonl");
            let (id, cwd) = (c.id.clone(), c.cwd.clone());
            let cached = listed(&log, folder, |_| {
                let (turns, cut) = agy_turns(root, &id);
                Some(Chat { id: id.clone(), cwd, turns, cut, ..Chat::default() })
            });
            let mut m = match cached {
                Some(m) => m,
                None => {
                    (c.turns, c.cut) = agy_turns(root, &c.id);
                    c.meta()?
                }
            };
            if let Some(t) = c.title.as_deref().filter(|t| !t.trim().is_empty()) {
                m.title = clip(t);
            }
            m.updated_at = c.updated;
            Some(m)
        })
        .collect())
}

async fn agy_find(root: &Path, id: &str) -> AppResult<Option<Chat>> {
    let Some(mut c) = agy_rows(root, Some(id)).await?.into_iter().next() else { return Ok(None) };
    (c.turns, c.cut) = agy_turns(root, id);
    Ok(Some(c))
}

// ---------------------------------------------------------------- opencode

/// (?2: the most characters of one)
const OPENCODE_TEXT: &str = "SELECT json_extract(m.data, '$.role') AS role, substr(json_extract(p.data, '$.text'), 1, ?2) AS text FROM part p JOIN message m ON m.id = p.message_id \
     WHERE p.session_id = ?1 AND json_extract(p.data, '$.type') = 'text' AND coalesce(json_extract(p.data, '$.synthetic'), 0) = 0 AND coalesce(json_extract(p.data, '$.ignored'), 0) = 0 \
     ORDER BY m.time_created, m.id, p.id";

/// `id`: that session with its text; else every session of the folder, with the first and last message.
async fn opencode_read(root: &Path, folder: &[String], id: Option<&str>) -> AppResult<Vec<Chat>> {
    let db = root.join("opencode.db");
    if !db.is_file() {
        return Ok(vec![]);
    }
    let mut conn = open_db(&db).await?;
    let out = async {
        let rows = sqlx::query("SELECT id, directory, title, time_created, time_updated FROM session WHERE parent_id IS NULL AND time_archived IS NULL AND (?1 IS NULL OR id = ?1)")
            .bind(id.map(String::from))
            .fetch_all(&mut conn)
            .await?;
        let mut out = Vec::new();
        for r in rows {
            let mut c = Chat {
                id: r.get("id"),
                cwd: r.get("directory"),
                title: r.get("title"),
                created: iso_ms(r.get("time_created")),
                updated: iso_ms(r.get("time_updated")),
                ..Chat::default()
            };
            if id.is_none() && !in_folder(folder, &c.cwd) {
                continue;
            }
            if id.is_none() && known(&db, &mut c) {
                out.push(c);
                continue;
            }
            let mut left = MAX_READ as usize;
            let mut texts = sqlx::query(OPENCODE_TEXT).bind(c.id.clone()).bind(MAX_READ as i64 + 1).fetch(&mut conn);
            while let Some(t) = texts.try_next().await? {
                let role: Option<String> = t.get("role");
                if !c.say_within(role.as_deref() == Some("user"), t.get::<Option<&str>, _>("text").unwrap_or_default(), &mut left) {
                    break;
                }
            }
            drop(texts);
            remember(&db, &c);
            out.push(c);
        }
        Ok::<_, sqlx::Error>(out)
    }
    .await;
    let _ = conn.close().await;
    Ok(out?)
}

// ---------------------------------------------------------------- Command Code

fn cmd_chat(path: &Path) -> Option<Chat> {
    let mut c = Chat { cut: too_long(path), ..Chat::default() };
    for v in lines(path).filter_map(|l| serde_json::from_str::<Value>(&l).ok()) {
        if v["type"] == "session" {
            c.id = v["id"].as_str()?.to_string();
            c.cwd = v["cwd"].as_str()?.to_string();
            c.at(v["timestamp"].as_str());
        } else if v["type"] == "message" {
            let m = &v["message"];
            match m["role"].as_str() {
                Some("user") if m.pointer("/meta/source").and_then(Value::as_str).is_none_or(|s| s == "user") => c.say(true, &text_blocks(&m["content"])),
                Some("assistant") => c.say(false, &text_blocks(&m["content"])),
                _ => {}
            }
            c.at(v["timestamp"].as_str());
        }
    }
    c.title = whole(&path.with_extension("meta.json"), MAX_SMALL).and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| v["title"].as_str().map(String::from));
    (!c.id.is_empty()).then_some(c)
}

fn cmd_files(root: &Path) -> Vec<PathBuf> {
    let files = dirs_in(&root.join("projects")).iter().flat_map(|d| files_in(d)).collect::<Vec<_>>();
    files.into_iter().filter(|p| name_of(p).strip_suffix(".jsonl").is_some_and(valid_session_id)).collect()
}

fn cmd_list(root: &Path, folder: &[String]) -> Vec<SessionMeta> {
    cmd_files(root).iter().filter_map(|f| listed(f, folder, cmd_chat)).collect()
}

fn cmd_find(root: &Path, id: &str) -> Option<Chat> {
    cmd_chat(&cmd_files(root).into_iter().find(|p| name_of(p) == format!("{id}.jsonl"))?)
}

// ---------------------------------------------------------------- Gemini CLI

/// The messages of a chat file, by its rules (gemini-cli `chatRecordingService.ts`): a message with
/// an id seen before replaces it, `$rewindTo` takes back that one and all after it, `$set.messages`
/// starts over, `$patch` changes, removes or reorders some.
fn gemini_chat(path: &Path, cwd: &str) -> Option<Chat> {
    fn put(msgs: &mut Vec<Value>, m: &Value) {
        match msgs.iter_mut().find(|x| x["id"] == m["id"]) {
            Some(x) => *x = m.clone(),
            None => msgs.push(m.clone()),
        }
    }
    fn patch(msgs: &mut [Value], p: &Value) {
        if let (Some(m), Some(c)) = (msgs.iter_mut().find(|m| m["id"] == p["id"]), p.get("content")) {
            m["content"] = c.clone();
        }
    }
    let mut c = Chat { cwd: cwd.to_string(), cut: too_long(path), ..Chat::default() };
    let (mut msgs, mut kind): (Vec<Value>, Option<String>) = (vec![], None);
    // before the .jsonl files a chat was one JSON object, over many lines: whole or not at all
    let records: Vec<Value> = match path.extension().is_some_and(|x| x == "json") {
        true => vec![serde_json::from_slice(&whole(path, MAX_READ)?).ok()?],
        false => lines(path).filter_map(|l| serde_json::from_str(&l).ok()).collect(),
    };
    for r in &records {
        let set = r.get("$set");
        if let Some(to) = r.get("$rewindTo") {
            msgs.truncate(msgs.iter().position(|m| m["id"] == *to).unwrap_or(0));
        } else if let Some(p) = r.get("$patch") {
            patch(&mut msgs, p);
            p["updates"].as_array().into_iter().flatten().for_each(|u| patch(&mut msgs, u));
            if let Some(gone) = p["removeIds"].as_array() {
                msgs.retain(|m| !gone.contains(&m["id"]));
            }
            if let Some(order) = p["orderIds"].as_array() {
                // the named ones, in that order, after the others
                msgs.sort_by_key(|m| order.iter().position(|o| *o == m["id"]).map_or(0, |i| i + 1));
            }
        } else if set.is_none() && r["id"].is_string() {
            put(&mut msgs, r);
        } else {
            let o = set.unwrap_or(r);
            if let Some(all) = o["messages"].as_array() {
                if set.is_some() {
                    msgs.clear();
                }
                all.iter().for_each(|m| put(&mut msgs, m));
            }
            let s = |k: &str| o[k].as_str().map(String::from);
            c.id = s("sessionId").unwrap_or(c.id);
            c.title = s("summary").or(c.title);
            c.created = s("startTime").and_then(|t| iso(&t)).or(c.created);
            c.updated = s("lastUpdated").and_then(|t| iso(&t)).or(c.updated);
            kind = s("kind").or(kind);
        }
    }
    if c.id.is_empty() || kind.as_deref() == Some("subagent") {
        return None;
    }
    for m in &msgs {
        let text = text_of(m.get("displayContent").unwrap_or(&m["content"]));
        match m["type"].as_str() {
            Some("user") => c.say(true, &text),
            Some("gemini") => c.say(false, &text),
            _ => {}
        }
    }
    if let Some(t) = msgs.last().and_then(|m| m["timestamp"].as_str()).and_then(iso) {
        c.updated = Some(c.updated.filter(|u| *u > t).unwrap_or(t));
    }
    Some(c)
}

/// Every chat file with its project's folder.
fn gemini_files(root: &Path) -> Vec<(PathBuf, String)> {
    // projects.json: folder → the name of its folder in tmp/
    let known: HashMap<String, String> = whole(&root.join("projects.json"), MAX_SMALL)
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v["projects"].as_object().map(|o| o.iter().filter_map(|(k, v)| Some((v.as_str()?.to_string(), k.clone()))).collect()))
        .unwrap_or_default();
    let mut out = Vec::new();
    for d in dirs_in(&root.join("tmp")) {
        let cwd = whole(&d.join(".project_root"), MAX_SMALL).map(|b| String::from_utf8_lossy(&b).trim().to_string()).filter(|s| !s.is_empty()).or_else(|| known.get(&name_of(&d)).cloned());
        let Some(cwd) = cwd else { continue };
        let chats = files_in(&d.join("chats")).into_iter().filter(|p| name_of(p).starts_with("session-") && p.extension().is_some_and(|x| x == "json" || x == "jsonl"));
        out.extend(chats.map(|p| (p, cwd.clone())));
    }
    out
}

fn gemini_list(root: &Path, folder: &[String]) -> Vec<SessionMeta> {
    let files = gemini_files(root);
    files.iter().filter(|(_, cwd)| in_folder(folder, cwd)).filter_map(|(f, cwd)| listed(f, folder, |f| gemini_chat(f, cwd))).collect()
}

/// How many old chats of the folder are too large to list ([`gemini_chat`]).
fn gemini_left_out(root: &Path, folder: &[String]) -> usize {
    gemini_files(root).iter().filter(|(f, cwd)| in_folder(folder, cwd) && f.extension().is_some_and(|x| x == "json") && too_long(f)).count()
}

fn gemini_find(root: &Path, id: &str) -> Option<Chat> {
    // resumed chats keep their id, and an old .json stays next to its .jsonl: the newest is the one
    let found = gemini_files(root).iter().filter_map(|(f, cwd)| gemini_chat(f, cwd)).filter(|c| c.id == id).collect::<Vec<_>>();
    found.into_iter().max_by(|a, b| a.updated.cmp(&b.updated))
}

// ---------------------------------------------------------------- Copilot

fn copilot_chat(path: &Path) -> Option<Chat> {
    let mut c = Chat { id: name_of(path.parent()?), cut: too_long(path), ..Chat::default() };
    for v in lines(path).filter_map(|l| serde_json::from_str::<Value>(&l).ok()) {
        // a helper's events carry its id
        if v["agentId"].is_string() {
            continue;
        }
        let d = &v["data"];
        match v["type"].as_str() {
            Some("session.start") => {
                c.cwd = d.pointer("/context/cwd").and_then(Value::as_str).unwrap_or_default().to_string();
                c.branch = d.pointer("/context/branch").and_then(Value::as_str).map(String::from);
            }
            Some("session.title_changed") => c.title = d["title"].as_str().map(String::from),
            // `source`: put in by a skill or another agent, not typed
            Some("user.message") if d["source"].as_str().is_none_or(|s| s == "user") && d["isAutopilotContinuation"] != true && d["agentAuthored"] != true => {
                c.say(true, d["content"].as_str().unwrap_or_default());
            }
            Some("assistant.message") => c.say(false, d["content"].as_str().unwrap_or_default()),
            _ => continue,
        }
        c.at(v["timestamp"].as_str());
    }
    Some(c)
}

fn copilot_list(root: &Path, folder: &[String]) -> Vec<SessionMeta> {
    dirs_in(&root.join("session-state")).iter().filter(|d| valid_session_id(&name_of(d))).filter_map(|d| listed(&d.join("events.jsonl"), folder, copilot_chat)).collect()
}

fn copilot_find(root: &Path, id: &str) -> Option<Chat> {
    let f = root.join("session-state").join(id).join("events.jsonl");
    f.is_file().then(|| copilot_chat(&f)).flatten()
}

// ---------------------------------------------------------------- Hermes

/// `id`: that session; else the folder's. A chat Hermes compacted goes on in a child session, which
/// is the one to resume, so the ended parents of one stay out (as in its own list).
async fn hermes_read(root: &Path, folder: &[String], id: Option<&str>) -> AppResult<Vec<Chat>> {
    let db = root.join("state.db");
    if !db.is_file() {
        return Ok(vec![]);
    }
    let mut conn = open_db(&db).await?;
    let out = async {
        let rows = sqlx::query(
            "SELECT id, coalesce(cwd, '') AS cwd, title, git_branch, started_at, coalesce(last_activity_at, ended_at, started_at) AS at FROM sessions \
             WHERE CASE WHEN ?1 IS NULL THEN archived = 0 AND hidden = 0 AND source <> 'subagent' AND coalesce(end_reason, '') <> 'compression' ELSE id = ?1 END",
        )
        .bind(id.map(String::from))
        .fetch_all(&mut conn)
        .await?;
        let mut out = Vec::new();
        for r in rows {
            let ms = |k: &str| iso_ms((r.get::<f64, _>(k) * 1000.0) as i64);
            let mut c = Chat { id: r.get("id"), cwd: r.get("cwd"), title: r.get("title"), branch: r.get("git_branch"), created: ms("started_at"), updated: ms("at"), ..Chat::default() };
            if id.is_none() && !in_folder(folder, &c.cwd) {
                continue;
            }
            if id.is_none() && known(&db, &mut c) {
                out.push(c);
                continue;
            }
            let texts = sqlx::query("SELECT role, CASE WHEN octet_length(coalesce(content, '')) <= ?2 THEN coalesce(content, '') END AS content FROM messages WHERE session_id = ?1 AND role IN ('user', 'assistant') AND active = 1 AND _compressed_summary = 0 ORDER BY id");
            let mut left = MAX_READ as usize;
            let mut texts = texts.bind(c.id.clone()).bind(MAX_READ as i64).fetch(&mut conn);
            while let Some(t) = texts.try_next().await? {
                // (larger than all that may be read: not cut in the middle, it may be JSON)
                let Some(content) = t.get::<Option<String>, _>("content") else {
                    c.cut = true;
                    break;
                };
                // structured content: JSON behind this prefix
                let text = match content.strip_prefix("\0json:") {
                    Some(j) => serde_json::from_str::<Value>(j).map(|v| text_of(&v)).unwrap_or_default(),
                    None => content,
                };
                if !c.say_within(t.get::<&str, _>("role") == "user", &text, &mut left) {
                    break;
                }
            }
            drop(texts);
            remember(&db, &c);
            out.push(c);
        }
        Ok::<_, sqlx::Error>(out)
    }
    .await;
    let _ = conn.close().await;
    Ok(out?)
}

// ---------------------------------------------------------------- Aider

/// Aider appends every chat of a repository to one file. Its chats have no id: the time one started
/// stands for it.
fn aider_chats(cwd: &str) -> Vec<Chat> {
    const LEFT_OUT: &str = "[DevCat left out the middle of this file here. What follows may be from a later chat.]";
    const START: &str = "# aider chat started at ";
    // next to the repository's root, or in the folder outside of one
    let here = Path::new(cwd);
    let root = here.ancestors().find(|a| a.join(".git").exists()).unwrap_or(here);
    let mut files = vec![root.join(".aider.chat.history.md")];
    if root != here {
        files.push(here.join(".aider.chat.history.md"));
    }
    let mut out: Vec<Chat> = Vec::new();
    for f in files.iter().filter(|f| f.is_file()) {
        let (first, cut) = (out.len(), too_long(f));
        let (mut user, mut text) = (false, String::new());
        let flush = |out: &mut Vec<Chat>, user: bool, text: &mut String| {
            if let Some(c) = out.get_mut(first..).and_then(|o| o.last_mut()) {
                c.say(user, text);
            }
            text.clear();
        };
        for (gap, l) in lines_and_gap(f) {
            let l = l.trim_end();
            if gap {
                // the end of the file may be of a later chat: never one message with its start
                flush(&mut out, user, &mut text);
                user = false;
                text.push_str(LEFT_OUT);
                flush(&mut out, user, &mut text);
            }
            if let Some(at) = l.strip_prefix(START) {
                flush(&mut out, user, &mut text);
                user = false;
                // local time, without its zone
                let created = chrono::NaiveDateTime::parse_from_str(at, "%Y-%m-%d %H:%M:%S").ok().and_then(|t| t.and_local_timezone(chrono::Local).earliest()).map(|t| fmt(t.with_timezone(&Utc)));
                let id = at.chars().map(|c| if c.is_ascii_digit() { c } else { '-' }).collect();
                out.push(Chat { id, cwd: cwd.to_string(), updated: created.clone(), created, cut, ..Chat::default() });
                continue;
            }
            // `> `: what Aider's own commands printed; `#### `: what the user typed
            let typed = l.strip_prefix("####").map(|t| t.strip_prefix(' ').unwrap_or(t));
            if typed.is_some() != user && !(user && l.is_empty()) {
                flush(&mut out, user, &mut text);
                user = typed.is_some();
            }
            if !l.starts_with("> ") {
                text.push_str(typed.unwrap_or(l));
                text.push('\n');
            }
        }
        flush(&mut out, user, &mut text);
        if let Some(c) = out.get_mut(first..).and_then(|o| o.last_mut()) {
            c.updated = mtime_iso(f).or(c.updated.take());
        }
    }
    out
}

// ---------------------------------------------------------------- Claude Code, DevCat Agent

/// The conversation in Claude Code's transcript lines.
fn claude_turns(entries: impl IntoIterator<Item = Value>) -> Vec<Turn> {
    let mut c = Chat::default();
    for v in entries {
        match v["type"].as_str() {
            // notes the CLI adds, and the summary it goes on from after /compact
            Some("user") if v["isMeta"] != true && v["isCompactSummary"] != true => c.say(true, &prompt_text(&v).unwrap_or_default()),
            Some("assistant") => c.say(false, &text_blocks(v.pointer("/message/content").unwrap_or(&Value::Null))),
            _ => {}
        }
    }
    c.turns
}

/// A Claude Code session's conversation, from its transcript.
fn claude_chat(root: &Path, cwd: &str, id: &str) -> Option<Chat> {
    let f = find_session_file(root, cwd, id)?;
    // (a sub-agent's messages aren't the conversation's)
    let entries = lines(&f).filter(|l| l.contains("\"user\"") || l.contains("\"assistant\"")).filter_map(|l| serde_json::from_str::<Value>(&l).ok()).filter(|v| v["isSidechain"] != true);
    Some(Chat { cut: too_long(&f), turns: claude_turns(entries), ..Chat::default() })
}

fn agent_chat(path: &Path) -> Option<Chat> {
    let mut c = Chat { cut: too_long(path), ..Chat::default() };
    for v in lines(path).filter_map(|l| serde_json::from_str::<Value>(&l).ok()) {
        match v["event"].as_str() {
            Some("meta") => {
                c.id = v["id"].as_str().unwrap_or_default().to_string();
                c.cwd = v["cwd"].as_str().unwrap_or_default().to_string();
                c.created = v["created_ms"].as_i64().and_then(iso_ms);
            }
            // a hook's message sent the agent on: not the user's
            Some("user") if v["hook"].is_null() => c.say(true, v["text"].as_str().unwrap_or_default()),
            Some("assistant") => c.say(false, &text_blocks(&v["content"])),
            Some("title") => c.title = v["title"].as_str().map(String::from),
            _ => {}
        }
    }
    c.updated = mtime_iso(path);
    (!c.id.is_empty()).then_some(c)
}

fn agent_files(dir: &Path) -> Vec<PathBuf> {
    files_in(dir).into_iter().filter(|p| p.extension().is_some_and(|x| x == "jsonl")).collect()
}

// ---------------------------------------------------------------- all of them

/// A folder with past sessions of an agent.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiFolder {
    pub cwd: String,
    pub last_active: Option<String>,
}

/// The most folders [`folders`] lists.
const MAX_FOLDERS: usize = 100;

/// The folder a session file says it is of, in its first lines.
fn head_cwd(path: &Path, pick: fn(&Value) -> Option<&str>) -> Option<String> {
    lines(path).take(5).find_map(|l| serde_json::from_str::<Value>(&l).ok().and_then(|v| pick(&v).map(String::from)))
}

/// (folder, when) of the sessions kept in files.
fn file_folders(places: &Places, agent_dir: Option<&Path>) -> Vec<(String, Option<String>)> {
    let codex: fn(&Value) -> Option<&str> = |v| {
        let p = &v["payload"];
        (v["type"] == "session_meta" && p["thread_source"] != "subagent" && p["source"].get("subagent").is_none()).then(|| p["cwd"].as_str()).flatten()
    };
    let cmd: fn(&Value) -> Option<&str> = |v| (v["type"] == "session").then(|| v["cwd"].as_str()).flatten();
    let copilot: fn(&Value) -> Option<&str> = |v| (v["type"] == "session.start").then(|| v.pointer("/data/context/cwd").and_then(Value::as_str)).flatten();
    let agent: fn(&Value) -> Option<&str> = |v| (v["event"] == "meta").then(|| v["cwd"].as_str()).flatten();
    let mut files: Vec<(PathBuf, fn(&Value) -> Option<&str>)> = codex_files(&places.codex).into_iter().map(|f| (f, codex)).collect();
    files.extend(cmd_files(&places.commandcode).into_iter().map(|f| (f, cmd)));
    files.extend(dirs_in(&places.copilot.join("session-state")).iter().map(|d| (d.join("events.jsonl"), copilot)));
    files.extend(agent_dir.map(agent_files).unwrap_or_default().into_iter().map(|f| (f, agent)));
    let mut out: Vec<_> = files.iter().filter_map(|(f, pick)| Some((head_cwd(f, *pick)?, mtime_iso(f)))).collect();
    out.extend(gemini_files(&places.gemini).into_iter().map(|(f, cwd)| (cwd, mtime_iso(&f))));
    out
}

/// The folders any agent but Claude Code has past sessions in, newest first (Claude Code's are
/// `claude_projects`; Aider keeps its history in the folder itself, so it can't be searched for).
/// Only folders `keep` lets through.
async fn folders(places: Places, agent_dir: Option<PathBuf>, keep: fn(&str) -> bool) -> AppResult<Vec<AiFolder>> {
    let mut found: Vec<(String, Option<String>)> = Vec::new();
    // one CLI's broken or newer store doesn't hide the others
    for (_, root) in &places.antigravity {
        found.extend(agy_rows(root, None).await.unwrap_or_default().into_iter().map(|c| (c.cwd, c.updated)));
    }
    for (db, sql) in [
        (places.opencode.join("opencode.db"), "SELECT directory AS cwd, max(time_updated) / 1000.0 AS at FROM session WHERE parent_id IS NULL AND time_archived IS NULL GROUP BY directory"),
        (places.hermes.join("state.db"), "SELECT coalesce(cwd, '') AS cwd, max(coalesce(last_activity_at, ended_at, started_at)) AS at FROM sessions WHERE archived = 0 AND hidden = 0 AND source <> 'subagent' GROUP BY cwd"),
    ] {
        if !db.is_file() {
            continue;
        }
        let Ok(mut conn) = open_db(&db).await else { continue };
        for r in sqlx::query(sql).fetch_all(&mut conn).await.unwrap_or_default() {
            let at = r.try_get::<f64, _>("at").ok().and_then(|s| iso_ms((s * 1000.0) as i64));
            found.push((r.try_get("cwd").unwrap_or_default(), at));
        }
        let _ = conn.close().await;
    }
    blocking(move || {
        found.extend(file_folders(&places, agent_dir.as_deref()));
        let mut out: Vec<AiFolder> = each_once(found, cfg!(windows), cfg!(any(windows, target_os = "macos"))).into_iter().filter(|f| keep(&f.cwd)).collect();
        out.sort_by(|a, b| b.last_active.cmp(&a.last_active).then_with(|| a.cwd.cmp(&b.cwd)));
        out.truncate(MAX_FOLDERS);
        out
    })
    .await
}

/// Each folder once, with its newest time, whatever way each agent spells it. The rules are
/// `same_path_on`'s, given for the same reason.
fn each_once(found: Vec<(String, Option<String>)>, windows: bool, any_case: bool) -> Vec<AiFolder> {
    let mut by: HashMap<String, AiFolder> = HashMap::new();
    for (cwd, at) in found {
        let cwd = spelled(&cwd, windows);
        let key = if any_case { cwd.to_ascii_lowercase() } else { cwd.clone() };
        let f = by.entry(key).or_insert(AiFolder { cwd, last_active: None });
        f.last_active = f.last_active.take().max(at);
    }
    by.into_values().collect()
}

/// A folder without a trailing separator; on Windows as Windows writes it (`d:/repos` → `D:\repos`).
fn spelled(cwd: &str, windows: bool) -> String {
    let s = if cwd.len() > 1 { cwd.trim_end_matches(['/', '\\']) } else { cwd };
    if !windows || s.contains("://") {
        return s.to_string();
    }
    let mut s = s.replace('/', "\\");
    if s.as_bytes().get(1) == Some(&b':') {
        s[..1].make_ascii_uppercase();
        if s.len() == 2 {
            s.push('\\');
        }
    }
    s
}

/// A folder that is on this computer (not an SSH host's) and still there.
fn is_here(cwd: &str) -> bool {
    crate::claude::remote::Target::parse(cwd).is_none() && Path::new(cwd).is_absolute() && Path::new(cwd).is_dir()
}

/// A folder of this computer that a paired device may hear of: not a private place.
fn shareable(cwd: &str) -> bool {
    is_here(cwd) && crate::remote::paths::check(cwd).is_ok()
}

/// [`folders`] of this computer, for its own window.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn ai_folders() -> AppResult<Vec<AiFolder>> {
    folders(Places::here(), crate::agent::dir().ok().cloned(), is_here).await
}

/// [`folders`] of this computer, for a paired device (full access only, `dispatch::FULL_ONLY`).
pub async fn folders_for_device() -> AppResult<Vec<AiFolder>> {
    folders(Places::here(), crate::agent::dir().ok().cloned(), shareable).await
}

/// Where each CLI keeps its sessions on this computer.
struct Places {
    codex: PathBuf,
    gemini: PathBuf,
    /// (connection with its own login, its `antigravity-cli` folder); None: the main login's
    antigravity: Vec<(Option<String>, PathBuf)>,
    opencode: PathBuf,
    commandcode: PathBuf,
    copilot: PathBuf,
    hermes: PathBuf,
}

impl Places {
    fn here() -> Self {
        let home = home();
        let agy = |h: &Path| h.join(".gemini").join("antigravity-cli");
        let mut antigravity = vec![(None, agy(&home))];
        if let Ok(st) = super::store() {
            let own = st.list().unwrap_or_default().into_iter().filter(|p| p.kind == AiKind::Antigravity);
            antigravity.extend(own.filter_map(|p| Some((Some(p.id.clone()), agy(&store::AiStore::account_dir(st, &p)?)))));
        }
        let hermes = if cfg!(windows) { dirs::data_local_dir().unwrap_or_else(|| home.join("AppData").join("Local")).join("hermes") } else { home.join(".hermes") };
        Places {
            codex: env_dir("CODEX_HOME").unwrap_or_else(|| home.join(".codex")),
            gemini: env_dir("GEMINI_CLI_HOME").unwrap_or_else(|| home.clone()).join(".gemini"),
            antigravity,
            opencode: env_dir("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local").join("share")).join("opencode"),
            commandcode: home.join(".commandcode"),
            copilot: env_dir("COPILOT_HOME").unwrap_or_else(|| home.join(".copilot")),
            hermes: env_dir("HERMES_HOME").unwrap_or(hermes),
        }
    }
}

/// The `antigravity-cli` folders of this computer: the main login's, then each connection's own.
pub(super) fn agy_roots() -> Vec<(Option<String>, PathBuf)> {
    Places::here().antigravity
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> AppResult<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| AppError::msg(e.to_string()))
}

/// The CLIs' sessions of a folder on this computer (all but Claude Code's and DevCat Agent's).
async fn list_clis(places: Places, cwd: &str) -> AppResult<AiSessions> {
    let folder = spellings(cwd);
    let mut out = AiSessions { sessions: vec![], notes: vec![] };
    let mut add = |kind: AiKind, provider: Option<String>, found: AppResult<Vec<SessionMeta>>| match found {
        Ok(l) => out.sessions.extend(l.into_iter().map(|meta| AiSession { resume: resume_args(kind, &meta.id), meta, kind, provider_id: provider.clone() })),
        // one CLI's broken or newer store doesn't hide the others
        Err(e) => out.notes.push(Note { kind, why: format!("Couldn't read the {} history: {e}", kind.label()), failed: true }),
    };
    for (provider, root) in &places.antigravity {
        add(AiKind::Antigravity, provider.clone(), agy_list(root, &folder).await);
    }
    let metas = |r: AppResult<Vec<Chat>>| r.map(|l| l.iter().filter_map(Chat::meta).collect::<Vec<_>>());
    add(AiKind::Opencode, None, metas(opencode_read(&places.opencode, &folder, None).await));
    add(AiKind::Hermes, None, metas(hermes_read(&places.hermes, &folder, None).await));
    let cwd = cwd.to_string();
    let (left_out, files) = blocking(move || {
        (gemini_left_out(&places.gemini, &folder), [
            (AiKind::Codex, codex_list(&places.codex, &folder)),
            (AiKind::Commandcode, cmd_list(&places.commandcode, &folder)),
            (AiKind::Gemini, gemini_list(&places.gemini, &folder)),
            (AiKind::Copilot, copilot_list(&places.copilot, &folder)),
            (AiKind::Aider, aider_chats(&cwd).iter().filter_map(Chat::meta).collect()),
        ])
    })
    .await?;
    for (kind, l) in files {
        add(kind, None, Ok(l));
    }
    if left_out > 0 {
        out.notes.push(Note { kind: AiKind::Gemini, why: format!("{left_out} old {} not listed: over {} MB.", if left_out == 1 { "Gemini CLI chat is" } else { "Gemini CLI chats are" }, MAX_READ / 1024 / 1024), failed: true });
    }
    Ok(out)
}

/// Says which agents have sessions that were too long to read whole.
fn cut_notes(l: &[AiSession]) -> Vec<Note> {
    let mut out: Vec<(AiKind, usize)> = Vec::new();
    for s in l.iter().filter(|s| s.meta.cut) {
        match out.iter_mut().find(|(k, _)| *k == s.kind) {
            Some((_, n)) => *n += 1,
            None => out.push((s.kind, 1)),
        }
    }
    let why = |k: AiKind, n: usize| format!("{n} {} session{} over {} MB, so DevCat read only part of {}: message counts are too low.", k.label(), if n == 1 { " is" } else { "s are" }, MAX_READ / 1024 / 1024, if n == 1 { "it" } else { "them" });
    out.into_iter().map(|(kind, n)| Note { kind, why: why(kind, n), failed: true }).collect()
}

fn newest_first(l: &mut Vec<AiSession>) {
    l.sort_by(|a, b| b.meta.updated_at.cmp(&a.meta.updated_at));
    let mut seen = std::collections::HashSet::new();
    l.retain(|s| seen.insert((s.kind.label(), s.meta.id.clone())));
}

/// Every agent's past sessions of a folder, newest first. A folder on an SSH host has Claude Code's
/// (read there) and DevCat Agent's (kept here).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn ai_sessions(cwd: String) -> AppResult<AiSessions> {
    let ssh = crate::claude::remote::Target::parse(&cwd).is_some();
    let mut out = if ssh { AiSessions { sessions: vec![], notes: vec![] } } else { list_clis(Places::here(), &cwd).await? };
    let own = |kind: AiKind, meta: SessionMeta| AiSession { resume: resume_args(kind, &meta.id), meta, kind, provider_id: None };
    match crate::claude::sessions::claude_sessions(cwd.clone()).await {
        Ok(l) => out.sessions.extend(l.into_iter().map(|m| own(AiKind::Claude, m))),
        Err(e) => out.notes.push(Note { kind: AiKind::Claude, why: format!("Couldn't read the Claude Code history: {e}"), failed: true }),
    }
    if let Ok(dir) = crate::agent::dir().cloned() {
        let folder = vec![cwd];
        let l = blocking(move || agent_files(&dir).iter().filter_map(|f| listed(f, &folder, agent_chat)).collect::<Vec<_>>()).await?;
        out.sessions.extend(l.into_iter().map(|m| own(AiKind::Agent, m)));
    }
    out.notes.extend(UNREADABLE.iter().map(|(kind, why)| Note { kind: *kind, why: why.to_string(), failed: false }));
    newest_first(&mut out.sessions);
    out.notes.extend(cut_notes(&out.sessions));
    Ok(out)
}

async fn find(places: Places, kind: AiKind, cwd: &str, id: &str, provider: Option<&str>) -> AppResult<Option<Chat>> {
    let (id, cwd) = (id.to_string(), cwd.to_string());
    match kind {
        AiKind::Antigravity => match places.antigravity.iter().find(|(p, _)| p.as_deref() == provider) {
            Some((_, root)) => agy_find(root, &id).await,
            None => Ok(None),
        },
        AiKind::Opencode => Ok(opencode_read(&places.opencode, &[], Some(&id)).await?.pop()),
        AiKind::Hermes => Ok(hermes_read(&places.hermes, &[], Some(&id)).await?.pop()),
        AiKind::Codex => blocking(move || codex_find(&places.codex, &id)).await,
        AiKind::Commandcode => blocking(move || cmd_find(&places.commandcode, &id)).await,
        AiKind::Gemini => blocking(move || gemini_find(&places.gemini, &id)).await,
        AiKind::Copilot => blocking(move || copilot_find(&places.copilot, &id)).await,
        AiKind::Aider => blocking(move || aider_chats(&cwd).into_iter().find(|c| c.id == id)).await,
        AiKind::Claude | AiKind::Agent | AiKind::Cursor | AiKind::Custom => Ok(None),
    }
}

/// One session's conversation as Markdown: what the user and the agent wrote, without tool calls and
/// their output, with values that look like secrets hidden (it is made to be pasted elsewhere).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn ai_conversation(kind: AiKind, cwd: String, session_id: String, provider_id: Option<String>) -> AppResult<Conversation> {
    // ids become file names
    if !valid_session_id(&session_id) {
        return Err(AppError::msg(format!("Invalid session id: {session_id}")));
    }
    let chat = match kind {
        AiKind::Claude => {
            crate::claude::sessions::local_only(&cwd, "Reading the transcript")?;
            let (folder, id) = (cwd.clone(), session_id.clone());
            let chat = blocking(move || claude_chat(&crate::claude::sessions::projects_root(), &folder, &id)).await?;
            let title = crate::claude::sessions::claude_sessions(cwd.clone()).await?.into_iter().find(|m| m.id == session_id).map(|m| m.title);
            chat.map(|c| Chat { title, ..c })
        }
        AiKind::Agent => {
            let f = crate::agent::dir()?.join(format!("{session_id}.jsonl"));
            blocking(move || agent_chat(&f)).await?
        }
        _ => find(Places::here(), kind, &cwd, &session_id, provider_id.as_deref()).await?,
    };
    let chat = chat.ok_or_else(|| AppError::msg(format!("{} has no session {session_id} any more", kind.label())))?;
    let title = chat.meta().map(|m| m.title);
    markdown(kind.label(), title.as_deref(), &cwd, &chat.turns, chat.cut)
}

/// The turns as Markdown under a heading per speaker; messages of one speaker in a row are one part.
/// `cut`: parts of it weren't read, which it says at the top.
fn markdown(agent: &str, title: Option<&str>, cwd: &str, turns: &[Turn], cut: bool) -> AppResult<Conversation> {
    if turns.is_empty() {
        return Err(AppError::msg("This session has no text to copy yet"));
    }
    let mut md = format!("# {}\n\n{agent} in `{cwd}`\n", title.unwrap_or("Conversation"));
    if cut {
        md.push_str(&format!("\n> This session's history is over {} MB. DevCat didn't read all of it: messages are missing here.\n", MAX_READ / 1024 / 1024));
    }
    let mut last = None;
    for t in turns {
        if last != Some(t.user) {
            md.push_str(&format!("\n## {}\n", if t.user { "User" } else { agent }));
            last = Some(t.user);
        }
        md.push_str(&format!("\n{}\n", t.text));
    }
    let safe = devcat_harness::tools::chat_search::redact(&md);
    Ok(Conversation { hidden: safe != md, markdown: safe, messages: turns.len() })
}

/// The largest conversation sent to a paired device. Text this long is no use on a clipboard, and the
/// connection takes one message of at most `devcat_remote_proto::MAX_FRAME`.
const DEVICE_MAX: usize = 16 * 1024 * 1024;

/// [`ai_sessions`] for a paired device, with values that look like secrets hidden in the titles too.
pub async fn list_for_device(cwd: String) -> AppResult<AiSessions> {
    let hide = devcat_harness::tools::chat_search::redact;
    let mut l = ai_sessions(cwd).await?;
    for m in l.sessions.iter_mut().map(|s| &mut s.meta) {
        m.title = hide(&m.title);
        m.first_prompt = m.first_prompt.as_deref().map(hide);
        m.last_prompt = m.last_prompt.as_deref().map(hide);
    }
    Ok(l)
}

/// [`ai_conversation`] for a paired device: a chat of a folder on an SSH host stays on this computer.
pub async fn for_device(kind: AiKind, cwd: String, session_id: String, provider_id: Option<String>) -> AppResult<Conversation> {
    if kind == AiKind::Agent && crate::agent::on_ssh_host(&session_id) {
        return Err(AppError::msg("This chat works on an SSH host: read it in DevCat on your computer."));
    }
    let c = ai_conversation(kind, cwd, session_id, provider_id).await?;
    if c.markdown.len() > DEVICE_MAX {
        return Err(AppError::msg("This conversation is too long to send. Copy it in DevCat on that computer."));
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Dir(PathBuf);
    impl Dir {
        fn new() -> Self {
            let d = std::env::temp_dir().join(format!("devcat-ai-history-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&d).unwrap();
            Dir(d)
        }
        fn write(&self, name: &str, text: &str) -> PathBuf {
            let f = self.0.join(name);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, text).unwrap();
            f
        }
        fn jsonl(&self, name: &str, lines: &[Value]) -> PathBuf {
            self.write(name, &lines.iter().map(|l| format!("{l}\n")).collect::<String>())
        }
        async fn db(&self, name: &str, sql: &str) {
            let mut c = SqliteConnectOptions::new().filename(self.0.join(name)).create_if_missing(true).connect().await.unwrap();
            sqlx::raw_sql(sqlx::AssertSqlSafe(sql.to_string())).execute(&mut c).await.unwrap();
            c.close().await.unwrap();
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn folder() -> Vec<String> {
        vec!["/w/app".into()]
    }
    fn turns(c: &Chat) -> Vec<(bool, &str)> {
        c.turns.iter().map(|t| (t.user, t.text.as_str())).collect()
    }

    #[test]
    fn codex_sessions_of_the_folder() {
        let d = Dir::new();
        let meta = |id: &str, cwd: &str, source: Value| json!({ "timestamp": "2026-12-20T05:14:42.123Z", "type": "session_meta", "payload": { "id": id, "cwd": cwd, "source": source } });
        let say = |role: &str, text: &str, kinds: Option<&str>| {
            let mut p = json!({ "type": "message", "role": role, "content": [{ "type": "input_text", "text": text }] });
            if let Some(k) = kinds {
                p["internal_chat_message_metadata_passthrough"] = json!({ "content_item_kinds": [k] });
            }
            json!({ "timestamp": "2026-12-20T05:20:00Z", "type": "response_item", "payload": p })
        };
        d.jsonl("sessions/2026/12/20/rollout-2026-12-20T12-14-42-aaaa-1.jsonl", &[
            meta("aaaa-1", "/w/app", json!("cli")),
            say("developer", "rules", None),
            // what Codex adds in the user's name: said by the newer files, told by its start in older ones
            say("user", "the environment", Some("environments.environment_context")),
            say("user", "<environment_context>x</environment_context>", None),
            say("user", "Fix the total", Some("user.text")),
            json!({ "type": "response_item", "payload": { "type": "custom_tool_call", "role": "x", "input": "ls" } }),
            say("assistant", "Fixed.", Some("unknown")),
        ]);
        d.jsonl("sessions/2026/12/20/rollout-2026-12-20T12-14-43-bbbb-2.jsonl", &[meta("bbbb-2", "/w/other", json!("cli")), say("user", "hi", None)]);
        d.jsonl("sessions/2026/12/20/rollout-2026-12-20T12-14-44-cccc-3.jsonl", &[meta("cccc-3", "/w/app", json!({ "subagent": "review" })), say("user", "hi", None)]);
        d.jsonl("sessions/2026/12/20/rollout-2026-12-20T12-14-45-dddd-4.jsonl", &[meta("dddd-4", "/w/app", json!("cli"))]);
        let l = codex_list(&d.0, &folder());
        assert_eq!(l.iter().map(|m| (m.id.as_str(), m.title.as_str(), m.message_count)).collect::<Vec<_>>(), [("aaaa-1", "Fix the total", 2)]);
        assert_eq!((l[0].created_at.as_deref(), l[0].updated_at.as_deref()), (Some("2026-12-20T05:14:42.123Z"), Some("2026-12-20T05:20:00.000Z")));
        // Codex's own name for it, the last one given
        d.jsonl("session_index.jsonl", &[json!({ "id": "aaaa-1", "thread_name": "Old" }), json!({ "id": "aaaa-1", "thread_name": "Cart total" })]);
        assert_eq!(codex_list(&d.0, &folder())[0].title, "Cart total");
        assert_eq!(turns(&codex_find(&d.0, "aaaa-1").unwrap()), [(true, "Fix the total"), (false, "Fixed.")]);
        assert!(codex_find(&d.0, "1").is_none(), "a whole id only");
    }

    #[tokio::test]
    async fn antigravity_conversations_of_the_folder() {
        let d = Dir::new();
        d.db("conversation_summaries.db", r#"
            CREATE TABLE conversation_summaries (conversation_id text PRIMARY KEY, title text, workspace_uris text, last_modified_time datetime, nesting_depth integer);
            INSERT INTO conversation_summaries VALUES
              ('a1', 'Cart total', '["file:///w/x","file:///w/app"]', '2026-12-15 03:57:23.886526+00:00', 0),
              ('a2', '', '["file:///w/app"]', '2026-12-15 03:58:23+00:00', 1),
              ('a3', '', '["file:///w/other"]', '2026-12-15 03:59:23+00:00', 0);"#).await;
        d.jsonl("brain/a1/.system_generated/logs/transcript_full.jsonl", &[
            json!({ "type": "USER_INPUT", "content": "<USER_REQUEST>\nFix the total\n</USER_REQUEST>\n<ADDITIONAL_METADATA>time</ADDITIONAL_METADATA>" }),
            json!({ "type": "PLANNER_RESPONSE", "thinking": "hm", "tool_calls": [{ "name": "run" }] }),
            json!({ "type": "GENERIC", "content": "tool output" }),
            json!({ "type": "PLANNER_RESPONSE", "content": "Fixed." }),
        ]);
        let l = agy_list(&d.0, &folder()).await.unwrap();
        assert_eq!(l.iter().map(|m| (m.id.as_str(), m.title.as_str(), m.message_count)).collect::<Vec<_>>(), [("a1", "Cart total", 2)]);
        assert_eq!(l[0].updated_at.as_deref(), Some("2026-12-15T03:57:23.886Z"));
        assert_eq!(turns(&agy_find(&d.0, "a1").await.unwrap().unwrap()), [(true, "Fix the total"), (false, "Fixed.")]);
        assert_eq!(uri_path("file:///c%3A/My%20App").as_deref(), Some("c:/My App"));
        // a Windows folder, as `agy` has written it over time, is the one picked in DevCat
        for uri in ["file:///d:/repos", "file:///d%3A/repos", "file:///D:/repos", "file://D:/repos"] {
            assert!(crate::claude::sessions::same_path_on(r"D:\repos", &uri_path(uri).unwrap(), true, true), "{uri}");
        }
    }

    /// The whole way on Windows, where the picked folder has `\`.
    #[cfg(windows)]
    #[tokio::test]
    async fn antigravity_conversations_of_a_windows_folder() {
        let d = Dir::new();
        d.db("conversation_summaries.db", r#"
            CREATE TABLE conversation_summaries (conversation_id text PRIMARY KEY, title text, workspace_uris text, last_modified_time datetime, nesting_depth integer);
            INSERT INTO conversation_summaries VALUES
              ('a1', 'Repos', '["file:///d:/repos"]', '2026-12-15 03:57:23+00:00', 0),
              ('a2', 'Below', '["file:///d:/repos/app"]', '2026-12-15 03:58:23+00:00', 0);"#).await;
        for id in ["a1", "a2"] {
            d.jsonl(&format!("brain/{id}/.system_generated/logs/transcript_full.jsonl"), &[json!({ "type": "USER_INPUT", "content": "hi" })]);
        }
        let l = agy_list(&d.0, &[r"D:\repos".to_string()]).await.unwrap();
        assert_eq!(l.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["a1"]);
    }

    #[tokio::test]
    async fn opencode_sessions_of_the_folder() {
        let d = Dir::new();
        d.db("opencode.db", r#"
            CREATE TABLE session (id text, parent_id text, directory text, title text, time_created integer, time_updated integer, time_archived integer);
            CREATE TABLE message (id text, session_id text, time_created integer, data text);
            CREATE TABLE part (id text, message_id text, session_id text, data text);
            INSERT INTO session VALUES ('ses_1', NULL, '/w/app', 'Cart total', 1000, 2000, NULL), ('ses_2', 'ses_1', '/w/app', 'helper', 1, 2, NULL), ('ses_3', NULL, '/w/app', 'archived', 1, 2, 3), ('ses_4', NULL, '/w/other', 'x', 1, 2, NULL);
            INSERT INTO message VALUES ('m2', 'ses_1', 20, '{"role":"assistant"}'), ('m1', 'ses_1', 10, '{"role":"user"}');
            INSERT INTO part VALUES ('p3', 'm2', 'ses_1', '{"type":"text","text":"Fixed."}'), ('p2', 'm2', 'ses_1', '{"type":"tool","text":"no"}'), ('p1', 'm1', 'ses_1', '{"type":"text","text":"Fix the total"}'), ('p0', 'm1', 'ses_1', '{"type":"text","text":"added","synthetic":true}');"#).await;
        let l = opencode_read(&d.0, &folder(), None).await.unwrap();
        assert_eq!(l.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["ses_1"]);
        assert_eq!(turns(&l[0]), [(true, "Fix the total"), (false, "Fixed.")]);
        assert_eq!(l[0].updated.as_deref(), Some("1970-01-01T00:00:02.000Z"));
        // listed again: not read again, until it changes; asked for by its id it has its text
        assert!(opencode_read(&d.0, &folder(), None).await.unwrap()[0].known.is_some());
        assert_eq!(opencode_read(&d.0, &[], Some("ses_1")).await.unwrap()[0].turns.len(), 2);
        d.db("opencode.db", "UPDATE session SET time_updated = 3000 WHERE id = 'ses_1'").await;
        assert!(opencode_read(&d.0, &folder(), None).await.unwrap()[0].known.is_none());
        // not installed: no history, no error; a store it can't read: an error, not an empty list
        assert!(opencode_read(&d.0.join("none"), &folder(), None).await.unwrap().is_empty());
        d.write("bad/opencode.db", "not a database, whatever its name says");
        assert!(opencode_read(&d.0.join("bad"), &folder(), None).await.is_err());
    }

    #[test]
    fn command_code_sessions_of_the_folder() {
        let d = Dir::new();
        let msg = |role: &str, source: &str, content: Value| json!({ "type": "message", "timestamp": "2026-12-20T05:20:00Z", "message": { "role": role, "content": content, "meta": { "source": source } } });
        d.jsonl("projects/w-app/s1.jsonl", &[
            json!({ "type": "session", "id": "s1", "cwd": "/w/app", "timestamp": "2026-12-20T05:14:42Z" }),
            msg("user", "user", json!([{ "type": "text", "text": "Fix the total" }])),
            msg("assistant", "model", json!([{ "type": "thinking", "text": "hm" }, { "type": "text", "text": "Fixed." }, { "type": "tool_use", "name": "x" }])),
            msg("user", "tool", json!([{ "type": "tool_result", "content": "out" }])),
        ]);
        d.jsonl("projects/w-app/s1.checkpoints.jsonl", &[json!({ "type": "session", "id": "s1", "cwd": "/w/app" })]);
        d.write("projects/w-app/s1.meta.json", r#"{"title":"Cart total"}"#);
        let l = cmd_list(&d.0, &folder());
        assert_eq!(l.iter().map(|m| (m.id.as_str(), m.title.as_str(), m.message_count)).collect::<Vec<_>>(), [("s1", "Cart total", 2)]);
        assert_eq!(turns(&cmd_find(&d.0, "s1").unwrap()), [(true, "Fix the total"), (false, "Fixed.")]);
        assert!(cmd_list(&d.0, &["/w/other".into()]).is_empty());
    }

    #[test]
    fn gemini_chats_follow_its_own_edits() {
        let d = Dir::new();
        d.write("tmp/app/.project_root", "/w/app\n");
        let m = |id: &str, kind: &str, text: &str| json!({ "id": id, "type": kind, "content": [{ "text": text }], "timestamp": "2026-12-20T05:20:00Z" });
        d.jsonl("tmp/app/chats/session-2026-12-20-aaaa.jsonl", &[
            json!({ "sessionId": "g1", "projectHash": "h", "startTime": "2026-12-20T05:14:42Z", "lastUpdated": "2026-12-20T05:14:42Z", "kind": "main" }),
            m("1", "user", "Fix the total"),
            m("2", "gemini", "half an ans"),
            m("2", "gemini", "Looking."),
            m("3", "user", "no, wait"),
            m("4", "gemini", "ok"),
            json!({ "$rewindTo": "3" }),
            m("5", "info", "note"),
            m("6", "gemini", "x"),
            json!({ "$patch": { "id": "6", "content": "Fixed." } }),
            json!({ "$set": { "summary": "Cart total" } }),
        ]);
        d.jsonl("tmp/app/chats/session-2026-12-20-bbbb.jsonl", &[json!({ "sessionId": "g2", "projectHash": "h", "kind": "subagent" }), m("1", "user", "x")]);
        // an older chat: one object; its folder by the registry
        d.write("tmp/old/chats/session-2025-aaaa.json", &serde_json::to_string_pretty(&json!({ "sessionId": "g3", "projectHash": "h", "messages": [m("1", "user", "older")] })).unwrap());
        d.write("projects.json", r#"{"projects":{"/w/old":"old"}}"#);
        let l = gemini_list(&d.0, &folder());
        assert_eq!(l.iter().map(|m| (m.id.as_str(), m.title.as_str())).collect::<Vec<_>>(), [("g1", "Cart total")]);
        assert_eq!(turns(&gemini_find(&d.0, "g1").unwrap()), [(true, "Fix the total"), (false, "Looking."), (false, "Fixed.")]);
        assert_eq!(gemini_list(&d.0, &["/w/old".into()])[0].title, "older");
    }

    #[test]
    fn copilot_sessions_of_the_folder() {
        let d = Dir::new();
        let e = |kind: &str, data: Value| json!({ "type": kind, "timestamp": "2026-12-20T05:20:00Z", "data": data });
        let mut helper = e("assistant.message", json!({ "content": "helper" }));
        helper["agentId"] = json!("a");
        d.jsonl("session-state/c1/events.jsonl", &[
            e("session.start", json!({ "sessionId": "c1", "context": { "cwd": "/w/app", "branch": "main" } })),
            e("user.message", json!({ "content": "skill text", "source": "skill-pdf" })),
            e("user.message", json!({ "content": "Fix the total" })),
            helper,
            e("assistant.message", json!({ "content": "Fixed." })),
            e("session.title_changed", json!({ "title": "Cart total" })),
        ]);
        let l = copilot_list(&d.0, &folder());
        assert_eq!((l.len(), l[0].id.as_str(), l[0].title.as_str(), l[0].git_branch.as_deref()), (1, "c1", "Cart total", Some("main")));
        assert_eq!(turns(&copilot_find(&d.0, "c1").unwrap()), [(true, "Fix the total"), (false, "Fixed.")]);
    }

    #[tokio::test]
    async fn hermes_sessions_of_the_folder() {
        let d = Dir::new();
        d.db("state.db", r#"
            CREATE TABLE sessions (id text, source text, cwd text, title text, git_branch text, started_at real, ended_at real, end_reason text, last_activity_at real, archived integer DEFAULT 0, hidden integer DEFAULT 0);
            CREATE TABLE messages (id integer PRIMARY KEY, session_id text, role text, content text, active integer DEFAULT 1, _compressed_summary integer DEFAULT 0);
            INSERT INTO sessions VALUES ('h1', 'cli', '/w/app', 'Cart total', 'main', 1.0, NULL, NULL, 2.5, 0, 0), ('h2', 'subagent', '/w/app', 'x', NULL, 1.0, NULL, NULL, NULL, 0, 0), ('h3', 'cli', '/w/app', 'x', NULL, 1.0, 2.0, 'compression', NULL, 0, 0), ('h4', 'cli', NULL, 'x', NULL, 1.0, NULL, NULL, NULL, 0, 0);
            INSERT INTO messages (session_id, role, content) VALUES ('h1', 'user', char(0) || 'json:[{"type":"text","text":"Fix the total"}]'), ('h1', 'assistant', NULL), ('h1', 'tool', 'out'), ('h1', 'assistant', 'Fixed.');
            INSERT INTO messages (session_id, role, content, active) VALUES ('h1', 'user', 'taken back', 0);"#).await;
        let l = hermes_read(&d.0, &folder(), None).await.unwrap();
        assert_eq!(l.iter().map(|c| (c.id.as_str(), c.updated.as_deref())).collect::<Vec<_>>(), [("h1", Some("1970-01-01T00:00:02.500Z"))]);
        assert_eq!(turns(&l[0]), [(true, "Fix the total"), (false, "Fixed.")]);
    }

    #[test]
    fn aider_chats_of_the_repository() {
        let d = Dir::new();
        std::fs::create_dir_all(d.0.join(".git")).unwrap();
        std::fs::create_dir_all(d.0.join("sub")).unwrap();
        d.write(".aider.chat.history.md", "\n# aider chat started at 2026-12-20 10:11:12\n\n> Aider v0.90  \n\n#### Fix the total  \n#### and test it  \n\nFixed.\n\n```py\n#### not typed, but Aider can't tell either\n```\n\n# aider chat started at 2026-12-21 08:00:00\n\n> Aider v0.90\n");
        let l = aider_chats(&d.0.join("sub").to_string_lossy());
        assert_eq!(l.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["2026-12-20-10-11-12", "2026-12-21-08-00-00"]);
        assert_eq!(turns(&l[0])[..2], [(true, "Fix the total\nand test it"), (false, "Fixed.\n\n```py")]);
        assert!(l[1].meta().is_none(), "nothing was asked in it");
    }

    #[test]
    fn claude_and_agent_conversations() {
        let t = claude_turns([
            json!({ "type": "user", "isMeta": true, "message": { "content": "caveat" } }),
            json!({ "type": "user", "isCompactSummary": true, "message": { "content": "This session is being continued" } }),
            json!({ "type": "user", "message": { "content": "Fix the total" } }),
            json!({ "type": "assistant", "message": { "content": [{ "type": "thinking", "thinking": "hm" }, { "type": "tool_use", "name": "Read" }] } }),
            json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "content": "out" }] } }),
            json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "Fixed." }] } }),
        ]);
        assert_eq!(t, [Turn { user: true, text: "Fix the total".into() }, Turn { user: false, text: "Fixed.".into() }]);

        let d = Dir::new();
        let f = d.jsonl("s.jsonl", &[
            json!({ "event": "meta", "id": "s", "cwd": "/w/app", "created_ms": 1000 }),
            json!({ "event": "user", "text": "Fix the total" }),
            json!({ "event": "user", "text": "go on", "hook": "Stop" }),
            json!({ "event": "assistant", "content": [{ "type": "text", "text": "Fixed." }] }),
            json!({ "event": "title", "title": "Cart total" }),
        ]);
        let c = agent_chat(&f).unwrap();
        assert_eq!((turns(&c), c.meta().unwrap().title.as_str()), (vec![(true, "Fix the total"), (false, "Fixed.")], "Cart total"));
    }

    #[test]
    fn a_conversation_as_markdown_hides_secrets() {
        let t = |user, text: &str| Turn { user, text: text.into() };
        let c = markdown("Codex", Some("Cart total"), "/w/app", &[t(true, "use sk-abcdefghijklmnopqrstuvwx"), t(false, "Looking."), t(false, "Fixed.")], false).unwrap();
        assert_eq!(c.markdown, "# Cart total\n\nCodex in `/w/app`\n\n## User\n\nuse [hidden]\n\n## Codex\n\nLooking.\n\nFixed.\n");
        assert!(c.hidden && c.messages == 3);
        assert!(!markdown("Codex", None, "/w/app", &[t(true, "hi")], false).unwrap().hidden);
        assert!(markdown("Codex", None, "/w/app", &[], false).is_err());
    }

    /// `start`, a hole that makes it larger than [`MAX_READ`], `end` (the hole takes no disk space).
    fn huge(d: &Dir, name: &str, start: &[Value], end: &[Value]) -> PathBuf {
        use std::io::Write;
        let f = d.jsonl(name, start);
        let mut w = std::fs::OpenOptions::new().write(true).open(&f).unwrap();
        w.seek(SeekFrom::Start(MAX_READ + HEAD)).unwrap();
        w.write_all(format!("\n{}", end.iter().map(|l| format!("{l}\n")).collect::<String>()).as_bytes()).unwrap();
        f
    }

    #[tokio::test]
    async fn of_a_huge_file_the_start_and_the_end_are_read_and_it_is_said() {
        let d = Dir::new();
        let msg = |text: &str| json!({ "type": "message", "timestamp": "2026-12-20T05:20:00Z", "message": { "role": "user", "content": text } });
        let f = huge(&d, ".commandcode/projects/w-app/s1.jsonl", &[json!({ "type": "session", "id": "s1", "cwd": "/w/app" }), msg("first")], &[msg("last")]);
        assert!(lines(&f).map(|l| l.len() as u64).sum::<u64>() <= MAX_READ);
        let c = cmd_find(&d.0.join(".commandcode"), "s1").unwrap();
        assert_eq!((turns(&c), c.cut), (vec![(true, "first"), (true, "last")], true));
        // an old Gemini chat is one JSON object: left out, and said
        d.write(".gemini/tmp/app/.project_root", "/w/app");
        huge(&d, ".gemini/tmp/app/chats/session-1.json", &[], &[]);
        let at = |n: &str| d.0.join(n);
        let places = Places { codex: at("codex"), gemini: at(".gemini"), antigravity: vec![], opencode: at("opencode"), commandcode: at(".commandcode"), copilot: at("copilot"), hermes: at("hermes") };
        let l = list_clis(places, "/w/app").await.unwrap();
        assert_eq!(l.sessions.iter().map(|s| (s.meta.id.as_str(), s.meta.last_prompt.as_deref())).collect::<Vec<_>>(), [("s1", Some("last"))]);
        assert_eq!(l.notes.iter().map(|n| n.why.as_str()).collect::<Vec<_>>(), ["1 old Gemini CLI chat is not listed: over 50 MB."]);
        assert_eq!(cut_notes(&l.sessions)[0].why, "1 Command Code session is over 50 MB, so DevCat read only part of it: message counts are too low.");
        let md = markdown("Command Code", None, "/w/app", &c.turns, c.cut).unwrap().markdown;
        assert!(md.contains("over 50 MB. DevCat didn't read all of it"), "{md}");
        assert!(!markdown("Command Code", None, "/w/app", &c.turns, false).unwrap().markdown.contains("over 50 MB"));
    }

    #[test]
    fn a_huge_aider_file_never_joins_its_start_and_its_end() {
        let d = Dir::new();
        let f = d.0.join(".aider.chat.history.md");
        use std::io::Write;
        // both parts end and start in the middle of an answer
        let mut w = std::fs::File::create(&f).unwrap();
        w.write_all(b"# aider chat started at 2026-12-20 10:11:12\n\n#### first\n\nthe start\n").unwrap();
        w.seek(SeekFrom::Start(MAX_READ + HEAD)).unwrap();
        w.write_all(b"\nthe end\n\n#### last\n\ndone\n# aider chat started at 2026-12-21 08:00:00\n\n#### next\n").unwrap();
        let l = aider_chats(&d.0.to_string_lossy());
        assert_eq!(l.len(), 2);
        let said = turns(&l[0]);
        let at = |what: &str| said.iter().position(|t| t.1.contains(what)).unwrap();
        assert!(at("the start") < at("DevCat left out the middle") && at("DevCat left out the middle") < at("the end"), "{} turns", said.len());
        assert_eq!(said.last(), Some(&(false, "done")));
        assert_eq!(turns(&l[1]), [(true, "next")]);
    }

    #[test]
    fn a_huge_claude_transcript_is_cut_too() {
        let d = Dir::new();
        let say = |text: &str| json!({ "type": "user", "cwd": "/w/app", "message": { "content": text } });
        let mut helper = say("a helper's");
        helper["isSidechain"] = json!(true);
        huge(&d, "-w-app/s1.jsonl", &[say("first"), helper], &[say("last")]);
        let c = claude_chat(&d.0, "/w/app", "s1").unwrap();
        assert_eq!((turns(&c), c.cut), (vec![(true, "first"), (true, "last")], true));
        assert!(claude_chat(&d.0, "/w/app", "s2").is_none());
    }

    #[test]
    fn a_database_chat_stops_at_the_limit() {
        let (mut c, mut left) = (Chat::default(), 7);
        assert!(c.say_within(true, "first", &mut left) && !c.cut);
        assert!(!c.say_within(false, "a\u{e9}b", &mut left), "no room for all of it");
        assert_eq!((turns(&c), c.cut), (vec![(true, "first"), (false, "a")], true));
    }

    #[test]
    fn a_changed_file_is_read_again() {
        let d = Dir::new();
        let chat = |n: usize| {
            let mut l = vec![json!({ "type": "session", "id": "s1", "cwd": "/w/app" })];
            l.extend((0..n).map(|i| json!({ "type": "message", "message": { "role": "user", "content": [{ "type": "text", "text": format!("m{i}") }] } })));
            d.jsonl("projects/w-app/s1.jsonl", &l);
            cmd_list(&d.0, &folder())[0].message_count
        };
        assert_eq!((chat(1), chat(3)), (1, 3));
    }

    /// The histories of this computer, for a look at the real formats:
    /// `DEVCAT_HISTORY_CWD=/path cargo test --lib real_histories -- --ignored --nocapture`.
    /// Prints counts only, never text.
    #[tokio::test]
    #[ignore = "reads this computer's own histories"]
    async fn real_histories() {
        let cwd = std::env::var("DEVCAT_HISTORY_CWD").unwrap();
        let l = list_clis(Places::here(), &cwd).await.unwrap();
        for n in &l.notes {
            println!("note {:?} {}", n.kind, n.why);
        }
        for s in &l.sessions {
            let c = find(Places::here(), s.kind, &cwd, &s.meta.id, s.provider_id.as_deref()).await.unwrap().unwrap();
            assert!(!s.meta.title.is_empty() && s.meta.updated_at.is_some());
            println!("{:?} messages {} read {} user {} updated {:?}", s.kind, s.meta.message_count, c.turns.len(), c.turns.iter().filter(|t| t.user).count(), s.meta.updated_at);
        }
    }

    #[tokio::test]
    async fn folders_of_every_agent_that_a_device_may_hear_of() {
        let d = Dir::new();
        let project = |n: &str| {
            let p = d.0.join("work").join(n);
            std::fs::create_dir_all(&p).unwrap();
            p.to_string_lossy().into_owned()
        };
        let (a, b, c) = (project("a"), project("b"), project("c"));
        d.write("codex/sessions/2026/12/20/rollout-x1.jsonl", &format!("{}\n", json!({ "type": "session_meta", "payload": { "id": "x1", "cwd": a } })));
        d.write("commandcode/projects/p/s1.jsonl", &format!("{}\n", json!({ "type": "session", "id": "s1", "cwd": b })));
        d.write("copilot/session-state/s2/events.jsonl", &format!("{}\n", json!({ "type": "session.start", "data": { "context": { "cwd": c } } })));
        // a folder that's gone, and one on an SSH host: not listed
        d.write("agent/gone.jsonl", &format!("{}\n", json!({ "event": "meta", "id": "g", "cwd": d.0.join("gone").to_string_lossy() })));
        d.write("agent/ssh.jsonl", &format!("{}\n", json!({ "event": "meta", "id": "h", "cwd": "ssh://devbox/srv/app" })));
        d.write("agent/twice.jsonl", &format!("{}\n", json!({ "event": "meta", "id": "t", "cwd": format!("{a}/") })));
        let at = |n: &str| d.0.join(n);
        let places = Places { codex: at("codex"), gemini: at(".gemini"), antigravity: vec![], opencode: at("opencode"), commandcode: at("commandcode"), copilot: at("copilot"), hermes: at("hermes") };
        let mut got: Vec<String> = folders(places, Some(at("agent")), shareable).await.unwrap().into_iter().map(|f| f.cwd).collect();
        got.sort();
        assert_eq!(got, [a, b, c]);
    }

    #[test]
    fn a_folder_is_listed_once_however_agents_spell_it() {
        let list = |found: &[(&str, &str)], windows, any_case| {
            let mut l: Vec<_> = each_once(found.iter().map(|(c, t)| (c.to_string(), Some(t.to_string()))).collect(), windows, any_case).into_iter().map(|f| (f.cwd, f.last_active.unwrap())).collect();
            l.sort();
            l
        };
        let own = |l: &[(&str, &str)]| l.iter().map(|(c, t)| (c.to_string(), t.to_string())).collect::<Vec<_>>();
        assert_eq!(list(&[("d:/repos", "2"), (r"D:\repos", "3"), ("D:/repos/", "1"), ("d:/", "1")], true, true), own(&[(r"D:\", "1"), (r"D:\repos", "3")]));
        assert_eq!(list(&[("/w/app", "1"), ("/w/app/", "2"), (r"/w/a\b", "1"), ("/", "1")], false, false), own(&[("/", "1"), (r"/w/a\b", "1"), ("/w/app", "2")]));
        assert_eq!(list(&[("/W/app", "1"), ("/w/app", "2")], false, true).len(), 1);
        assert_eq!(list(&[("/W/app", "1"), ("/w/app", "2")], false, false).len(), 2);
    }
}
