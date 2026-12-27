//! opencode for the phone's chat (`transcript.rs`): its session as Claude Code transcript entries,
//! and what a terminal's opencode is doing.
//!
//! **The log** is a database (`opencode.db`, tables `session` / `message` / `part`) whose rows are
//! written again while a step runs. The phone reads by index, so an entry is only made of what won't
//! change any more, in the order the rows were made: it stops at the first step that still runs.
//! (`/undo` takes entries away: the page's mark then tells the phone to read from the top.)
//!
//! **A terminal's opencode** tells nothing outside itself, so DevCat loads a small plugin of its own
//! into the one it starts (`opencode_status.js`, by `OPENCODE_TUI_CONFIG`; the user's settings aren't
//! touched, and a `OPENCODE_TUI_CONFIG` of the user's stays). It writes the session on screen, and
//! whether it works or asks, to a file in DevCat's data folder that `follow` reads.
use super::history;
use super::transcript::{self, MAX_TEXT, Page, clip};
use crate::claude::pty::{self, PtyInfo};
use crate::claude::sessions::valid_session_id;
use crate::error::{AppError, AppResult};
use crate::notify::osc::{Report, State, clean};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::sqlite::SqliteConnection;
use sqlx::{Connection, Row};
use std::path::{Path, PathBuf};
use std::time::Duration;

const PLUGIN: &str = include_str!("opencode_status.js");
/// opencode's own variable for one more settings file of its screen.
const CONFIG_ENV: &str = "OPENCODE_TUI_CONFIG";
const STATE_ENV: &str = "DEVCAT_OPENCODE_STATE";

// ---------------------------------------------------------------- the plugin

fn dir(data: &Path) -> PathBuf {
    data.join("agent-status").join("opencode")
}

fn state_file(data: &Path, pty_id: &str) -> PathBuf {
    dir(data).join("state").join(format!("{pty_id}.json"))
}

fn write_if_changed(path: &Path, text: &str) -> std::io::Result<()> {
    if std::fs::read_to_string(path).is_ok_and(|t| t == text) {
        return Ok(());
    }
    let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// The plugin, written into `data`, and the variables that make the terminal `pty_id`'s opencode
/// load it.
fn launch_env_in(data: &Path, pty_id: &str) -> std::io::Result<Vec<(String, String)>> {
    let dir = dir(data);
    std::fs::create_dir_all(dir.join("state"))?;
    write_if_changed(&dir.join("devcat.js"), PLUGIN)?;
    write_if_changed(&dir.join("tui.json"), "{ \"plugin\": [\"./devcat.js\"] }\n")?;
    // left by terminals that ended with DevCat
    for old in std::fs::read_dir(dir.join("state"))?.flatten() {
        if old.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|a| a > Duration::from_secs(30 * 86_400))) {
            let _ = std::fs::remove_file(old.path());
        }
    }
    let text = |p: PathBuf| p.to_string_lossy().into_owned();
    Ok(vec![(CONFIG_ENV.into(), text(dir.join("tui.json"))), (STATE_ENV.into(), text(state_file(data, pty_id)))])
}

/// What to add to the environment of a terminal's opencode (`env`: what it gets already). Nothing
/// when the user points opencode at a settings file of their own.
pub(crate) fn launch_env(pty_id: &str, env: &[(String, String)]) -> Vec<(String, String)> {
    if env.iter().any(|(k, _)| k == CONFIG_ENV) || std::env::var_os(CONFIG_ENV).is_some() {
        return vec![];
    }
    let Some(data) = crate::ai::data_dir() else { return vec![] };
    launch_env_in(&data, pty_id).unwrap_or_else(|e| {
        eprintln!("opencode terminal without status: {e}");
        vec![]
    })
}

// ---------------------------------------------------------------- what a terminal's opencode does

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Ask {
    kind: String,
    text: Option<String>,
}

/// What the plugin wrote.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Shown {
    session: Option<String>,
    directory: Option<String>,
    busy: bool,
    /// The user stopped the last turn.
    stopped: bool,
    ask: Option<Ask>,
}

impl Shown {
    fn read(path: &Path) -> Option<Shown> {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut std::io::Read::take(std::fs::File::open(path).ok()?, 64 * 1024), &mut text).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// The session to show in the terminal of `folder`.
    fn session_of(&self, folder: &[String]) -> Option<&str> {
        let id = self.session.as_deref().filter(|id| valid_session_id(id))?;
        history::in_folder(folder, self.directory.as_deref()?).then_some(id)
    }

    /// The statuses to report, after `before`.
    fn reports(&self, before: Option<&Shown>) -> Vec<Report> {
        let of = |state, kind: Option<&str>, message: Option<String>| Report { state, kind: kind.map(str::to_string), message, id: None };
        let same = before.is_some_and(|b| b.session == self.session);
        let mut out = vec![];
        // another session on screen: the turn DevCat timed isn't its
        if before.is_some() && !same {
            out.push(of(State::Idle, None, None));
        }
        out.push(if let Some(ask) = &self.ask {
            let kind = if ask.kind == "question" { "question" } else { "permission" };
            of(State::Blocked, Some(kind), ask.text.as_deref().and_then(clean))
        } else if self.busy {
            of(State::Working, None, None)
        } else if same && !self.stopped && before.is_some_and(|b| b.busy || b.ask.is_some()) {
            of(State::Done, None, None)
        } else {
            of(State::Idle, None, None)
        });
        out
    }
}

/// Databases that terminals were seen using (a connection may set its own data folder).
static DATABASES: Lazy<Mutex<Vec<PathBuf>>> = Lazy::new(Default::default);

fn databases() -> Vec<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".local").join("share"));
    let own = data.join("opencode").join("opencode.db");
    let mut all = DATABASES.lock().clone();
    if !all.contains(&own) {
        all.push(own);
    }
    all
}

/// The database the process has open.
fn database_of(pid: u32) -> Option<PathBuf> {
    crate::claude::procs::open_files(pid).into_iter().find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("opencode") && n.ends_with(".db")))
}

const TICK: Duration = Duration::from_millis(500);
/// Ticks without a word from the plugin: what the terminal's arguments named isn't shown either.
const GIVE_UP: u32 = 40;

/// Keep the terminal's status and session current until it's gone (`transcript::follow`).
pub(super) async fn follow(info: PtyInfo, pid: Option<u32>) {
    let Some(data) = crate::ai::data_dir() else { return };
    follow_file(info, pid, state_file(&data, "")).await
}

async fn follow_file(info: PtyInfo, pid: Option<u32>, any: PathBuf) {
    let file = any.with_file_name(format!("{}.json", info.id));
    let folder = history::spellings(&info.cwd);
    let mut last: Option<Shown> = None;
    let (mut tick, mut database) = (0u32, false);
    loop {
        tokio::time::sleep(TICK).await;
        if pty::info(&info.id).is_err() {
            break;
        }
        tick = tick.saturating_add(1);
        let now = Shown::read(&file);
        if let (false, Some(pid)) = (database || now.is_none(), pid)
            && let Some(db) = tokio::task::spawn_blocking(move || database_of(pid)).await.unwrap_or_default()
        {
            database = true;
            let mut all = DATABASES.lock();
            if !all.contains(&db) {
                all.push(db);
            }
        }
        if let Some(now) = now.filter(|n| last.as_ref() != Some(n)) {
            // already there at the first look: from before DevCat started, no news
            let news = tick > 1;
            for r in now.reports(last.as_ref()) {
                crate::claude::agent_status::apply(&info.id, &info.cwd, "opencode", &r, news);
            }
            last = Some(now);
        }
        match &last {
            Some(s) => transcript::show_session(&info.id, s.session_of(&folder)),
            None if tick >= GIVE_UP => transcript::show_session(&info.id, None),
            None => {}
        }
    }
    let _ = std::fs::remove_file(&file);
}

// ---------------------------------------------------------------- the session as transcript entries

/// An entry to be: what it is made of.
#[derive(Debug, PartialEq)]
enum Slot {
    /// The user's message: its parts.
    User(Vec<String>),
    Text(String),
    Thinking(String),
    Use(String),
    /// `true`: the step never ended.
    Result(String, bool),
    Compacted,
    Error,
}

struct Message {
    id: String,
    created: i64,
    user: bool,
    ended: bool,
    failed: bool,
    summary: bool,
}

struct Part {
    id: String,
    kind: String,
    /// A tool's `state.status`.
    status: String,
    ended: bool,
    /// Text with something in it.
    words: bool,
    hidden: bool,
}

/// The entries of a session, each with its message's index. `messages` in the order they were made,
/// `parts[i]`: the parts of `messages[i]`, likewise. It stops where something may still be added.
fn slots(messages: &[Message], parts: &[Vec<Part>]) -> Vec<(usize, Slot)> {
    let mut out = vec![];
    let last_answer = messages.iter().rposition(|m| !m.user);
    for (i, (m, parts)) in messages.iter().zip(parts).enumerate() {
        if m.user {
            if parts.iter().any(|p| p.kind == "compaction") {
                out.push((i, Slot::Compacted));
                continue;
            }
            let shown: Vec<String> = parts.iter().filter(|p| !p.hidden && (p.kind == "text" && p.words || p.kind == "file")).map(|p| p.id.clone()).collect();
            if !shown.is_empty() {
                out.push((i, Slot::User(shown)));
            } else if i + 1 == messages.len() {
                break;
            }
            continue;
        }
        // nothing more comes: it ended, or a later answer began (the one before it was cut off)
        let closed = m.ended || m.failed || last_answer.is_some_and(|l| l > i);
        for p in parts.iter().filter(|p| !m.summary && !p.hidden) {
            match p.kind.as_str() {
                "text" | "reasoning" => {
                    if !closed && !p.ended {
                        return out;
                    }
                    if p.words {
                        out.push((i, if p.kind == "text" { Slot::Text(p.id.clone()) } else { Slot::Thinking(p.id.clone()) }));
                    }
                }
                "tool" => {
                    let done = matches!(p.status.as_str(), "completed" | "error");
                    // (a call's input is whole once it runs)
                    if !done && !closed && p.status != "running" {
                        return out;
                    }
                    out.push((i, Slot::Use(p.id.clone())));
                    if !done && !closed {
                        return out;
                    }
                    out.push((i, Slot::Result(p.id.clone(), !done)));
                }
                _ => {}
            }
        }
        if !closed {
            return out;
        }
        if m.failed {
            out.push((i, Slot::Error));
        }
    }
    out
}

/// An opencode tool call as Claude Code's tool of the same job. Others keep their own name and input.
fn tool(name: &str, input: &Value) -> (String, Value) {
    let a = |k: &str| input.get(k).cloned().unwrap_or(Value::Null);
    let list = |k: &str| input.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    let change = |e: &Value| json!({ "old_string": e["oldString"], "new_string": e["newString"] });
    let (name, input) = match name {
        "bash" => ("Bash", json!({ "command": a("command"), "description": a("description") })),
        "read" => ("Read", json!({ "file_path": a("filePath") })),
        "write" => ("Write", json!({ "file_path": a("filePath"), "content": a("content") })),
        "edit" => {
            let mut e = change(input);
            e["file_path"] = a("filePath");
            ("Edit", e)
        }
        "multiedit" => ("MultiEdit", json!({ "file_path": a("filePath"), "edits": list("edits").iter().map(change).collect::<Vec<_>>() })),
        "apply_patch" | "patch" => {
            let (name, input) = transcript::patch_tool(input["patchText"].as_str().unwrap_or_default());
            (name, input)
        }
        "glob" => ("Glob", json!({ "pattern": a("pattern") })),
        "grep" => ("Grep", json!({ "pattern": a("pattern") })),
        "webfetch" => ("WebFetch", json!({ "url": a("url") })),
        "websearch" => ("WebSearch", json!({ "query": a("query") })),
        "todowrite" => {
            let todos: Vec<Value> = list("todos")
                .iter()
                .map(|t| {
                    let status = match t["status"].as_str() {
                        Some("completed" | "cancelled") => "completed",
                        Some("in_progress") => "in_progress",
                        _ => "pending",
                    };
                    json!({ "content": t["content"], "activeForm": t["content"], "status": status })
                })
                .collect();
            ("TodoWrite", json!({ "todos": todos }))
        }
        "question" => {
            let questions: Vec<Value> = list("questions").iter().map(|q| json!({ "question": q["question"], "header": q["header"], "multiSelect": q["multiple"] == true, "options": q["options"] })).collect();
            ("AskUserQuestion", json!({ "questions": questions }))
        }
        "task" => ("Agent", json!({ "description": a("description"), "prompt": a("prompt") })),
        other => (other, input.clone()),
    };
    (name.to_string(), input)
}

fn time(ms: i64) -> Value {
    chrono::DateTime::from_timestamp_millis(ms).map_or(Value::Null, |t| json!(t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)))
}

/// The entry of a slot. `message`: its message's `data`, `parts`: the `data` of the slot's parts.
fn entry(slot: &Slot, id: &str, at: &Value, message: &Value, parts: &[Value]) -> Value {
    let part = parts.first().cloned().unwrap_or_default();
    let call = |p: &str| format!("oc-{p}");
    let answer = |mut e: Value| {
        e["message"]["model"] = message["modelID"].clone();
        let t = &message["tokens"];
        if t["input"].is_u64() {
            e["message"]["usage"] = json!({ "input_tokens": t["input"], "cache_read_input_tokens": t["cache"]["read"], "cache_creation_input_tokens": t["cache"]["write"], "output_tokens": t["output"] });
        }
        e
    };
    let text = |p: &Value| clip(p["text"].as_str().unwrap_or_default().trim(), MAX_TEXT);
    match slot {
        Slot::User(_) => {
            let mut content = vec![];
            for p in parts {
                if p["type"] == "text" {
                    content.push(json!({ "type": "text", "text": text(p) }));
                } else if p["mime"].as_str().is_some_and(|m| m.starts_with("image/")) {
                    content.push(json!({ "type": "image" }));
                } else {
                    content.push(json!({ "type": "text", "text": format!("@{}", p["filename"].as_str().unwrap_or("file")) }));
                }
            }
            transcript::said(at, content)
        }
        Slot::Text(p) => answer(transcript::answered(at, &call(p), vec![json!({ "type": "text", "text": text(&part) })])),
        Slot::Thinking(p) => answer(transcript::answered(at, &call(p), vec![json!({ "type": "thinking", "thinking": text(&part) })])),
        Slot::Use(p) => {
            let (name, input) = tool(part["tool"].as_str().unwrap_or("tool"), &part["state"]["input"]);
            answer(transcript::called(at, &call(p), &name, &input))
        }
        Slot::Result(p, cut) => {
            let state = &part["state"];
            let failed = *cut || state["status"] == "error" || state["metadata"]["exit"].as_i64().is_some_and(|c| c != 0);
            let out = if *cut { "Interrupted" } else { state[if state["status"] == "error" { "error" } else { "output" }].as_str().unwrap_or_default() };
            transcript::returned(at, &call(p), out, failed)
        }
        Slot::Compacted => transcript::compacted(at),
        Slot::Error => {
            let e = &message["error"];
            let why = e["data"]["message"].as_str().or_else(|| e["name"].as_str()).unwrap_or("the step failed");
            transcript::answered(at, &format!("oc-{id}-error"), vec![json!({ "type": "text", "text": format!("Error: {}", clip(why, 500)) })])
        }
    }
}

/// The number of entries of the session and those after the first `from`, if `db` has it for the
/// folder.
async fn page_of(db: &mut SqliteConnection, folder: &[String], id: &str, from: usize) -> Result<Option<Page>, sqlx::Error> {
    let Some(session) = sqlx::query("SELECT directory, revert FROM session WHERE id = ?1 AND parent_id IS NULL").bind(id).fetch_optional(&mut *db).await? else { return Ok(None) };
    if !history::in_folder(folder, session.get("directory")) {
        return Ok(None);
    }
    // what `/undo` took back, deleted with the next message
    let revert: Value = session.get::<Option<&str>, _>("revert").and_then(|r| serde_json::from_str(r).ok()).unwrap_or_default();
    let (cut_message, cut_part) = (revert["messageID"].as_str(), revert["partID"].as_str());
    let mut messages: Vec<Message> = sqlx::query(
        "SELECT id, time_created, json_extract(data, '$.role') = 'user' AS user, json_extract(data, '$.time.completed') IS NOT NULL AS ended, \
         json_extract(data, '$.error') IS NOT NULL AND json_extract(data, '$.error.name') IS NOT 'MessageAbortedError' AS failed, \
         coalesce(json_extract(data, '$.summary') = 1, 0) AS summary, json_extract(data, '$.error') IS NOT NULL AS stopped \
         FROM message WHERE session_id = ?1 ORDER BY time_created, id",
    )
    .bind(id)
    .fetch_all(&mut *db)
    .await?
    .into_iter()
    .map(|r| {
        let stopped: bool = r.get("stopped");
        Message { id: r.get("id"), created: r.get("time_created"), user: r.get::<Option<bool>, _>("user") == Some(true), ended: r.get::<bool, _>("ended") || stopped, failed: r.get::<Option<bool>, _>("failed") == Some(true), summary: r.get("summary") }
    })
    .collect();
    if let Some(cut) = cut_message {
        // (part of a message can be taken back: it stays, with the parts before)
        messages.retain(|m| m.id.as_str() < cut || (cut_part.is_some() && m.id == cut));
    }
    let at: std::collections::HashMap<String, usize> = messages.iter().enumerate().map(|(i, m)| (m.id.clone(), i)).collect();
    let mut parts: Vec<Vec<Part>> = messages.iter().map(|_| vec![]).collect();
    let rows = sqlx::query(
        "SELECT id, message_id, json_extract(data, '$.type') AS type, json_extract(data, '$.state.status') AS status, json_extract(data, '$.time.end') IS NOT NULL AS ended, \
         length(trim(coalesce(json_extract(data, '$.text'), ''), ' ' || char(9, 10, 13))) > 0 AS words, \
         coalesce(json_extract(data, '$.synthetic'), 0) OR coalesce(json_extract(data, '$.ignored'), 0) AS hidden FROM part WHERE session_id = ?1 ORDER BY message_id, id",
    )
    .bind(id)
    .fetch_all(&mut *db)
    .await?;
    for r in rows {
        let (part, message): (String, String) = (r.get("id"), r.get("message_id"));
        let Some(&i) = at.get(&message) else { continue };
        if Some(message.as_str()) == cut_message && cut_part.is_some_and(|c| part.as_str() >= c) {
            continue;
        }
        parts[i].push(Part { id: part, kind: r.get::<Option<String>, _>("type").unwrap_or_default(), status: r.get::<Option<String>, _>("status").unwrap_or_default(), ended: r.get("ended"), words: r.get("words"), hidden: r.get("hidden") });
    }
    let all = slots(&messages, &parts);
    let mut entries = vec![];
    for (i, slot) in all.iter().skip(from) {
        let m = &messages[*i];
        let wanted: Vec<&String> = match slot {
            Slot::User(ids) => ids.iter().collect(),
            Slot::Text(p) | Slot::Thinking(p) | Slot::Use(p) | Slot::Result(p, _) => vec![p],
            Slot::Compacted | Slot::Error => vec![],
        };
        let mut data = vec![];
        for p in wanted {
            let row = sqlx::query("SELECT data FROM part WHERE id = ?1").bind(p.as_str()).fetch_optional(&mut *db).await?;
            data.push(row.and_then(|r| serde_json::from_str::<Value>(r.get("data")).ok()).unwrap_or_default());
        }
        let row = sqlx::query("SELECT data FROM message WHERE id = ?1").bind(m.id.as_str()).fetch_optional(&mut *db).await?;
        let message: Value = row.and_then(|r| serde_json::from_str(r.get("data")).ok()).unwrap_or_default();
        entries.push(entry(slot, &m.id, &time(m.created), &message, &data));
    }
    // an entry is its message and parts: `/undo` and what's written after it put other ones there
    let mark = |n: usize| n.checked_sub(1).and_then(|i| all.get(i)).map_or_else(String::new, |(i, slot)| transcript::mark_of(format!("{} {slot:?}", messages[*i].id).as_bytes()));
    Ok(Some(Page { total: all.len(), entries, mark: mark(all.len()), from_mark: mark(from.min(all.len())) }))
}

/// [`super::transcript::page`], whose checks it relies on (a local folder, a valid id).
pub(super) async fn page(cwd: String, id: String, from: usize) -> AppResult<Page> {
    page_in(databases(), cwd, id, from).await
}

/// For the tests of who is answered (`remote/dispatch.rs`).
#[cfg(test)]
pub(crate) fn also_read(db: PathBuf) {
    DATABASES.lock().push(db);
}

async fn page_in(databases: Vec<PathBuf>, cwd: String, id: String, from: usize) -> AppResult<Page> {
    let folder = history::spellings(&cwd);
    for db in databases {
        if !db.is_file() {
            continue;
        }
        let mut conn = history::open_db(&db).await?;
        // one read of all three tables, as they are at one moment
        let found = async {
            let mut tx = conn.begin().await?;
            page_of(&mut tx, &folder, &id, from).await
        }
        .await;
        let _ = conn.close().await;
        if let Some(found) = found.map_err(AppError::from)? {
            return Ok(found);
        }
    }
    Err(transcript::not_found(&id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::ConnectOptions;
    use sqlx::sqlite::SqliteConnectOptions;

    struct Dir(PathBuf);
    impl Dir {
        fn new() -> Self {
            let d = std::env::temp_dir().join(format!("devcat opencode {}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&d).unwrap();
            Dir(d)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    async fn run(db: &mut SqliteConnection, sql: &'static str) {
        sqlx::raw_sql(sql).execute(db).await.unwrap();
    }

    async fn put(db: &mut SqliteConnection, table: &str, id: &str, message: &str, at: i64, data: Value) {
        let sql = if table == "message" {
            "INSERT OR REPLACE INTO message (id, session_id, time_created, data) VALUES (?1, ?2, ?3, ?4)"
        } else {
            "INSERT OR REPLACE INTO part (id, session_id, message_id, data) VALUES (?1, 'ses_1', ?2, ?4)"
        };
        let second = if table == "message" { "ses_1" } else { message };
        sqlx::query(sql).bind(id).bind(second).bind(at).bind(data.to_string()).execute(db).await.unwrap();
    }

    fn brief(e: &Value) -> String {
        if e["isCompactSummary"] == true {
            return "compacted".into();
        }
        let b = &e["message"]["content"][0];
        let what = match b["type"].as_str().unwrap_or_default() {
            "tool_use" => format!("use {}", b["name"].as_str().unwrap()),
            "tool_result" => format!("result {}{}", b["content"].as_str().unwrap(), if b["is_error"] == true { " (failed)" } else { "" }),
            "thinking" => format!("think {}", b["thinking"].as_str().unwrap()),
            _ => b["text"].as_str().unwrap_or_default().to_string(),
        };
        format!("{}: {what}", e["type"].as_str().unwrap())
    }

    /// Entries only ever grow while a session is written, whatever is rewritten meanwhile.
    #[tokio::test]
    async fn entries_of_a_session_that_is_being_written() {
        let d = Dir::new();
        let file = d.0.join("opencode.db");
        let mut db = SqliteConnectOptions::new().filename(&file).create_if_missing(true).connect().await.unwrap();
        run(&mut db, "CREATE TABLE session (id TEXT PRIMARY KEY, directory TEXT, parent_id TEXT, revert TEXT); CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, data TEXT); CREATE TABLE part (id TEXT PRIMARY KEY, session_id TEXT, message_id TEXT, data TEXT); INSERT INTO session VALUES ('ses_1', '/w/app', NULL, NULL), ('ses_2', '/w/app', 'ses_1', NULL)").await;
        let seen: Mutex<Vec<String>> = Mutex::new(vec![]);
        let mark: Mutex<String> = Mutex::new(String::new());
        // reads from the last known index, as the phone does
        let read = async || {
            let from = seen.lock().len();
            let Page { total, entries, mark: new_mark, from_mark } = page_in(vec![file.clone()], "/w/app".into(), "ses_1".into(), from).await.unwrap();
            assert_eq!(total, from + entries.len(), "only ever grows");
            assert_eq!(from_mark, *mark.lock(), "what was read is still the log's start");
            *mark.lock() = new_mark;
            seen.lock().extend(entries.iter().map(brief));
            let all = page_in(vec![file.clone()], "/w/app".into(), "ses_1".into(), 0).await.unwrap().entries;
            assert_eq!(all.iter().map(brief).collect::<Vec<_>>(), *seen.lock(), "what was read stays");
            entries.iter().map(brief).collect::<Vec<_>>()
        };
        let user = || json!({ "role": "user" });
        let answering = || json!({ "role": "assistant", "modelID": "m", "time": { "created": 1 } });
        let answered = || json!({ "role": "assistant", "modelID": "m", "time": { "created": 1, "completed": 2 } });
        let text = |t: &str, ended: bool| if ended { json!({ "type": "text", "text": t, "time": { "start": 1, "end": 2 } }) } else { json!({ "type": "text", "text": t, "time": { "start": 1 } }) };
        let bash = |status: &str| json!({ "type": "tool", "tool": "bash", "state": { "status": status, "input": if status == "pending" { json!({}) } else { json!({ "command": "ls" }) }, "output": "a.txt", "metadata": { "exit": 0 } } });

        put(&mut db, "message", "msg_1", "", 10, user()).await;
        assert!(read().await.is_empty(), "no parts yet");
        put(&mut db, "part", "prt_1", "msg_1", 0, text("List the files", true)).await;
        put(&mut db, "part", "prt_2", "msg_1", 0, json!({ "type": "text", "text": "the file's content", "synthetic": true })).await;
        assert_eq!(read().await, ["user: List the files"]);
        put(&mut db, "message", "msg_2", "", 20, answering()).await;
        put(&mut db, "part", "prt_3", "msg_2", 0, json!({ "type": "step-start" })).await;
        put(&mut db, "part", "prt_4", "msg_2", 0, json!({ "type": "reasoning", "text": "Look", "time": { "start": 1 } })).await;
        assert!(read().await.is_empty(), "still thinking");
        put(&mut db, "part", "prt_4", "msg_2", 0, json!({ "type": "reasoning", "text": "Look first", "time": { "start": 1, "end": 2 } })).await;
        put(&mut db, "part", "prt_5", "msg_2", 0, bash("pending")).await;
        put(&mut db, "part", "prt_6", "msg_2", 0, bash("completed")).await;
        assert_eq!(read().await, ["assistant: think Look first"], "a call without its input holds what follows");
        put(&mut db, "part", "prt_5", "msg_2", 0, bash("running")).await;
        assert_eq!(read().await, ["assistant: use Bash"]);
        // a message typed meanwhile sorts after the answer that still runs
        put(&mut db, "message", "msg_3", "", 30, user()).await;
        put(&mut db, "part", "prt_7", "msg_3", 0, text("and hidden ones", true)).await;
        assert!(read().await.is_empty());
        put(&mut db, "part", "prt_5", "msg_2", 0, bash("completed")).await;
        assert_eq!(read().await, ["user: result a.txt", "assistant: use Bash", "user: result a.txt"], "the answer may go on");
        put(&mut db, "message", "msg_2", "", 20, answered()).await;
        assert_eq!(read().await, ["user: and hidden ones"]);
        // cut off (a killed opencode): the next answer closes it
        put(&mut db, "message", "msg_4", "", 40, answering()).await;
        put(&mut db, "part", "prt_8", "msg_4", 0, bash("running")).await;
        assert_eq!(read().await, ["assistant: use Bash"]);
        put(&mut db, "message", "msg_5", "", 50, user()).await;
        put(&mut db, "part", "prt_9", "msg_5", 0, text("Again", true)).await;
        put(&mut db, "message", "msg_6", "", 60, answering()).await;
        put(&mut db, "part", "prt_a", "msg_6", 0, text("Listing", false)).await;
        assert_eq!(read().await, ["user: result Interrupted (failed)", "user: Again"]);
        put(&mut db, "part", "prt_a", "msg_6", 0, text("Listed.", true)).await;
        assert_eq!(read().await, ["assistant: Listed."]);
        put(&mut db, "message", "msg_6", "", 60, json!({ "role": "assistant", "time": { "completed": 3 }, "error": { "name": "APIError", "data": { "message": "quota" } } })).await;
        assert_eq!(read().await, ["assistant: Error: quota"]);

        // another folder's, a helper's, and an unknown one
        for (cwd, id) in [("/w/other", "ses_1"), ("/w/app", "ses_2"), ("/w/app", "ses_3")] {
            let e = page_in(vec![file.clone()], cwd.into(), id.into(), 0).await.unwrap_err().to_string();
            assert!(e.contains("not found"), "{e}");
        }
        // `/undo`
        run(&mut db, "UPDATE session SET revert = '{\"messageID\":\"msg_3\"}' WHERE id = 'ses_1'").await;
        let total = page_in(vec![file.clone()], "/w/app".into(), "ses_1".into(), 0).await.unwrap().total;
        assert_eq!(total, 6);
    }

    /// `/undo`, then other messages, all between two reads of a phone: there are more entries than it
    /// had, and they aren't the ones it had.
    #[tokio::test]
    async fn the_mark_tells_of_an_undo_that_more_was_written_after() {
        let d = Dir::new();
        let file = d.0.join("opencode.db");
        let mut db = SqliteConnectOptions::new().filename(&file).create_if_missing(true).connect().await.unwrap();
        run(&mut db, "CREATE TABLE session (id TEXT PRIMARY KEY, directory TEXT, parent_id TEXT, revert TEXT); CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, data TEXT); CREATE TABLE part (id TEXT PRIMARY KEY, session_id TEXT, message_id TEXT, data TEXT); INSERT INTO session VALUES ('ses_1', '/w/app', NULL, NULL)").await;
        let user = json!({ "role": "user" });
        let done = json!({ "role": "assistant", "time": { "completed": 2 } });
        let text = |t: &str| json!({ "type": "text", "text": t, "time": { "start": 1, "end": 2 } });
        let mut turn = async |n: u32, ask: &str, answer: &str| {
            let (a, b, at) = (format!("msg_{n}"), format!("msg_{}", n + 1), i64::from(n) * 10);
            put(&mut db, "message", &a, "", at, user.clone()).await;
            put(&mut db, "part", &format!("prt_{n}"), &a, 0, text(ask)).await;
            put(&mut db, "message", &b, "", at + 1, done.clone()).await;
            put(&mut db, "part", &format!("prt_{}", n + 1), &b, 0, text(answer)).await;
        };
        let page = |from| page_in(vec![file.clone()], "/w/app".into(), "ses_1".into(), from);
        turn(1, "say hello", "hello").await;
        turn(3, "delete the table", "deleted it").await;
        let had = page(0).await.unwrap();
        assert_eq!((had.total, had.entries.len(), had.from_mark.as_str()), (4, 4, ""));
        assert_eq!(page(4).await.unwrap().from_mark, had.mark, "nothing changed");
        // (opencode deletes what was undone with the next message)
        let mut db2 = SqliteConnectOptions::new().filename(&file).connect().await.unwrap();
        run(&mut db2, "DELETE FROM message WHERE id >= 'msg_3'; DELETE FROM part WHERE message_id >= 'msg_3'").await;
        turn(5, "rename the table", "renamed it").await;
        turn(7, "say bye", "bye").await;
        let now = page(4).await.unwrap();
        assert_eq!(now.total, 6, "more than it had");
        assert_ne!(now.from_mark, had.mark);
        assert_eq!(page(0).await.unwrap().mark, now.mark);
        // as many entries as before, and others
        run(&mut db2, "DELETE FROM message WHERE id >= 'msg_7'; DELETE FROM part WHERE message_id >= 'msg_7'").await;
        let same = page(4).await.unwrap();
        assert_eq!((same.total, same.entries.len()), (4, 0));
        assert_ne!(same.from_mark, had.mark);
    }

    #[test]
    fn tools_as_claude_codes() {
        let t = |name: &str, input: Value| tool(name, &input);
        assert_eq!(t("edit", json!({ "filePath": "a", "oldString": "x", "newString": "y" })), ("Edit".into(), json!({ "file_path": "a", "old_string": "x", "new_string": "y" })));
        assert_eq!(t("apply_patch", json!({ "patchText": "*** Begin Patch\n*** Add File: a\n+1\n*** End Patch" })).0, "Write");
        assert_eq!(t("todowrite", json!({ "todos": [{ "content": "Read", "status": "cancelled" }] })).1["todos"][0]["status"], "completed");
        let q = t("question", json!({ "questions": [{ "question": "Which?", "header": "H", "multiple": true, "options": [{ "label": "A", "description": "" }] }] }));
        assert_eq!((q.0.as_str(), q.1["questions"][0]["multiSelect"].as_bool()), ("AskUserQuestion", Some(true)));
        assert_eq!(t("devcat_notes", json!({ "a": 1 })), ("devcat_notes".into(), json!({ "a": 1 })));
    }

    #[test]
    fn what_the_plugin_wrote_as_statuses() {
        let shown = |session: &str, busy: bool, ask: bool| Shown {
            session: Some(session.into()),
            directory: Some("/w/app".into()),
            busy,
            stopped: false,
            ask: ask.then(|| Ask { kind: "permission".into(), text: Some("Approve bash: ls\x1b".into()) }),
        };
        let states = |now: &Shown, before: Option<&Shown>| now.reports(before).into_iter().map(|r| r.state).collect::<Vec<_>>();
        let (idle, busy, asks) = (shown("s", false, false), shown("s", true, false), shown("s", true, true));
        assert_eq!(states(&idle, None), [State::Idle]);
        assert_eq!(states(&busy, Some(&idle)), [State::Working]);
        assert_eq!(states(&asks, Some(&busy)), [State::Blocked]);
        assert_eq!(asks.reports(Some(&busy))[0].message.as_deref(), Some("Approve bash: ls"));
        assert_eq!(states(&idle, Some(&busy)), [State::Done]);
        assert_eq!(states(&Shown { stopped: true, ..idle.clone() }, Some(&busy)), [State::Idle], "a stopped turn isn't a finished one");
        assert_eq!(states(&shown("t", false, false), Some(&busy)), [State::Idle, State::Idle], "nor is leaving it");
        let folder = ["/w/app".to_string()];
        assert_eq!(idle.session_of(&folder), Some("s"));
        assert_eq!(idle.session_of(&["/w/other".to_string()]), None, "another folder's");
        assert_eq!(Shown::default().session_of(&folder), None, "no session on screen");
    }

    #[test]
    fn the_plugin_is_written_where_the_terminal_looks() {
        let d = Dir::new();
        let env = launch_env_in(&d.0, "t1").unwrap();
        assert_eq!(env.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), [CONFIG_ENV, STATE_ENV]);
        let config: Value = serde_json::from_str(&std::fs::read_to_string(&env[0].1).unwrap()).unwrap();
        let plugin = Path::new(&env[0].1).with_file_name(config["plugin"][0].as_str().unwrap().trim_start_matches("./"));
        assert_eq!(std::fs::read_to_string(plugin).unwrap(), PLUGIN);
        assert!(Path::new(&env[1].1).parent().unwrap().is_dir());
        // a settings file of the user's own stays
        assert!(launch_env("t1", &[(CONFIG_ENV.into(), "/mine.json".into())]).is_empty());
    }

    /// A real `opencode` in a terminal of DevCat's: the plugin, its status, session and chat. It uses
    /// the user's quota and adds sessions to their history:
    /// `DEVCAT_OPENCODE_DIR=<folder> [DEVCAT_OPENCODE_MODEL=provider/model] cargo test --lib real_opencode -- --ignored --nocapture`.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn real_opencode_in_a_terminal() {
        use crate::ai::transcript::real::{keep_screen, send, show, watch};
        let dir = std::fs::canonicalize(std::env::var("DEVCAT_OPENCODE_DIR").expect("set DEVCAT_OPENCODE_DIR")).unwrap().to_string_lossy().into_owned();
        let data = Dir::new();
        crate::ai::init(data.0.clone());
        let args = std::env::var("DEVCAT_OPENCODE_MODEL").map(|m| vec!["-m".to_string(), m]).unwrap_or_default();
        // for this run only: ask before a command
        let env = vec![("OPENCODE_PERMISSION".to_string(), "{\"bash\":\"ask\"}".to_string()), ("OPENCODE_DISABLE_AUTOUPDATE".to_string(), "1".to_string())];
        let sink: crate::events::Sink = std::sync::Arc::new(|_, _| {});
        let id = pty::open(sink, &dir, Some("opencode".into()), args, env, 90, 40, "desktop").await.unwrap();
        assert_eq!(pty::info(&id).unwrap().agent_kind.as_deref(), Some("opencode"));
        watch(&id, "the plugin reports", |status, _| status == "idle").await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        send(&id, "Run exactly this shell command: echo hi > devcat-check.txt", 60).await;
        watch(&id, "it asks before the command", |status, session| status == "waiting" && session.is_some()).await;
        let first = pty::info(&id).unwrap().session.unwrap();
        tokio::time::sleep(Duration::from_secs(1)).await;
        keep_screen(&id, "opencode-permission.raw");
        show("opencode", &dir, &first).await;
        // "Allow once" is selected
        pty::pty_write(id.clone(), "\r".into()).await.unwrap();
        watch(&id, "the turn ends", |status, _| status == "idle").await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let entries = show("opencode", &dir, &first).await;
        assert!(entries.iter().any(|e| e["message"]["content"].to_string().contains("\"tool_result\"")));
        // `/new`: no session on screen until something is written
        send(&id, "/new", 500).await;
        watch(&id, "it follows /new", |_, session| session.is_none()).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        send(&id, "Use the question tool to ask me to pick a color, red or blue, each with a description. Then reply with the color.", 60).await;
        watch(&id, "it asks", |status, session| status == "waiting" && session.is_some()).await;
        let second = pty::info(&id).unwrap().session.unwrap();
        assert_ne!(first, second);
        tokio::time::sleep(Duration::from_secs(1)).await;
        keep_screen(&id, "opencode-question.raw");
        pty::pty_write(id.clone(), "2".into()).await.unwrap();
        watch(&id, "it ends", |status, _| status == "idle").await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        show("opencode", &dir, &second).await;
        let state = state_file(&data.0, &id);
        assert!(state.is_file());
        pty::pty_close(id.clone()).await.unwrap();
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(crate::notify::hooks::get(&id).is_none() && !state.exists());
        println!("sessions of this run: {first} {second}");
    }
}
