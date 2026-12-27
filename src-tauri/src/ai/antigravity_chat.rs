//! Antigravity (`agy`) for the phone's chat (`transcript.rs`): its conversation log as Claude Code
//! transcript entries, and which conversation a terminal is on.
//!
//! **The log** is `brain/<id>/.system_generated/logs/transcript_full.jsonl` (`transcript.jsonl` cuts
//! long texts), one JSON per step, only ever appended to. `/rewind` appends too: the next message has
//! the step number of the one it went back to, and what was from there on is not the chat any more
//! ([`step`], `agy` 1.6.4). The result of the `k`th tool call of the
//! step `S` is the step `S + 1 + k`, so a result names its call by its own step alone.
//!
//! **A terminal's conversation**: `agy` keeps its own log (`log/cli-*.log`) open and writes there
//! which conversation is on screen, also after `/clear` and `/resume` inside it. Where its open files
//! can't be read (Windows), or its log names none (a shared `agy server`), it's the newest
//! conversation of the folder that changed since the terminal started and that no other terminal has,
//! and none while another `agy` terminal of that folder has none either: no chat rather than another's.
use super::history::{self, Chat};
use super::transcript::{MAX_TEXT, Page, clip, clipped};
use crate::claude::pty::{self, PtyInfo};
use crate::claude::sessions::valid_session_id;
use crate::error::{AppError, AppResult};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

// ---------------------------------------------------------------- the log as transcript entries

/// An `agy` tool call as Claude Code's tool of the same job, with its input's names. Others keep
/// their own name and input.
fn tool(name: &str, args: &Value) -> (String, Value) {
    let a = |k: &str| args.get(k).cloned().unwrap_or(Value::Null);
    let list = |k: &str| args.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    let (name, input) = match name {
        "run_command" => {
            let about = [a("toolSummary"), a("toolAction")].into_iter().find(Value::is_string).unwrap_or(json!(""));
            ("Bash", json!({ "command": a("CommandLine"), "description": about }))
        }
        "read_file" => ("Read", json!({ "file_path": a("Path") })),
        "write_file" => ("Write", json!({ "file_path": a("Path"), "content": a("Content") })),
        "edit_file" if !list("Edits").is_empty() => {
            let edits: Vec<Value> = list("Edits").iter().map(|e| json!({ "old_string": e["Target"], "new_string": e["Replacement"] })).collect();
            ("MultiEdit", json!({ "file_path": a("Path"), "edits": edits }))
        }
        "edit_file" => ("Edit", json!({ "file_path": a("Path"), "old_string": a("Target"), "new_string": a("Replacement") })),
        "update_steps" => {
            let todos: Vec<Value> = list("steps")
                .iter()
                .map(|s| {
                    let status = match s["status"].as_str() {
                        Some("done" | "skipped") => "completed",
                        Some("in_progress") => "in_progress",
                        _ => "pending",
                    };
                    json!({ "content": s["title"], "activeForm": s["title"], "status": status })
                })
                .collect();
            ("TodoWrite", json!({ "todos": todos }))
        }
        "ask_question" => {
            let questions: Vec<Value> = list("questions")
                .iter()
                .map(|q| {
                    let options: Vec<Value> = q["options"].as_array().into_iter().flatten().map(|o| json!({ "label": o, "description": "" })).collect();
                    json!({ "question": q["question"], "header": "", "multiSelect": q["is_multi_select"] == true, "options": options })
                })
                .collect();
            ("AskUserQuestion", json!({ "questions": questions }))
        }
        "search_web" => ("WebSearch", json!({ "query": a("query") })),
        "exit_plan_mode" => ("ExitPlanMode", json!({ "plan": a("plan") })),
        "invoke_subagent" => ("Agent", json!({ "description": a("Role"), "prompt": a("Prompt") })),
        other => (other, args.clone()),
    };
    (name.to_string(), clipped(&input))
}

/// The id of the call whose result is the step `step`.
fn call_id(step: u64) -> String {
    format!("agy-{step}")
}

/// One line of the log as a transcript entry; None for one the chat doesn't show.
fn entry(raw: &[u8]) -> Option<Value> {
    let v: Value = serde_json::from_str(&String::from_utf8_lossy(raw)).ok()?;
    let step = v["step_index"].as_u64()?;
    let at = v["created_at"].clone();
    let text = v["content"].as_str().unwrap_or_default();
    let assistant = |content: Vec<Value>| json!({ "type": "assistant", "timestamp": at, "message": { "id": call_id(step), "role": "assistant", "content": content } });
    match v["type"].as_str()? {
        "USER_INPUT" => {
            let said = history::agy_request(text).trim();
            let mut content: Vec<Value> = v["media"].as_array().into_iter().flatten().map(|_| json!({ "type": "image" })).collect();
            if !said.is_empty() {
                content.push(json!({ "type": "text", "text": clip(said, MAX_TEXT) }));
            }
            // `isPlain`: the words are the user's as they are, not Claude Code's wrappers
            (!content.is_empty()).then(|| json!({ "type": "user", "isPlain": true, "timestamp": at, "message": { "role": "user", "content": content } }))
        }
        "PLANNER_RESPONSE" => {
            let mut content = vec![];
            if let Some(t) = v["thinking"].as_str().filter(|t| !t.trim().is_empty()) {
                content.push(json!({ "type": "thinking", "thinking": clip(t, MAX_TEXT) }));
            }
            if !text.trim().is_empty() {
                content.push(json!({ "type": "text", "text": clip(text, MAX_TEXT) }));
            }
            for (k, c) in v["tool_calls"].as_array().into_iter().flatten().enumerate() {
                let (name, input) = tool(c["name"].as_str().unwrap_or("tool"), &c["args"]);
                content.push(json!({ "type": "tool_use", "id": call_id(step + 1 + k as u64), "name": name, "input": input }));
            }
            if content.is_empty() {
                return None;
            }
            let mut e = assistant(content);
            e["message"]["model"] = v["model"].clone();
            if v["input_tokens"].is_u64() {
                e["message"]["usage"] = json!({ "input_tokens": v["input_tokens"], "cache_read_input_tokens": v["cache_read_tokens"], "output_tokens": v["output_tokens"] });
            }
            Some(e)
        }
        // a tool's result
        "GENERIC" => {
            let failed = matches!(v["status"].as_str(), Some("ERROR" | "CANCELED")) || v["exit_code"].as_i64().is_some_and(|c| c != 0);
            let out = v["error"].as_str().filter(|_| failed && text.is_empty()).unwrap_or(text);
            Some(json!({ "type": "user", "timestamp": at, "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": call_id(step), "content": clip(out, MAX_TEXT), "is_error": failed }] } }))
        }
        "ERROR_MESSAGE" => {
            let why = v["error"].as_str().unwrap_or(text).trim();
            (!why.is_empty()).then(|| assistant(vec![json!({ "type": "text", "text": format!("Error: {}", clip(why, 500)) })]))
        }
        // the older part was summed up to make room
        "CHECKPOINT" => Some(json!({ "type": "user", "isCompactSummary": true, "timestamp": at, "message": { "role": "user", "content": "" } })),
        _ => None,
    }
}

/// The step a line is, and whether it's a message of the user's: `/rewind` goes back to one.
fn step(raw: &[u8]) -> Option<(u64, bool)> {
    #[derive(serde::Deserialize)]
    struct Step {
        step_index: u64,
        #[serde(default, rename = "type")]
        kind: String,
    }
    serde_json::from_slice::<Step>(raw).ok().map(|s| (s.step_index, s.kind == "USER_INPUT"))
}

/// The conversation's part in every id: the phone remembers things by them across chats.
fn stamp(entries: &mut [Value], conversation: &str) {
    let short: String = conversation.chars().take(8).collect();
    let mark = |v: &mut Value| {
        if let Some(id) = v.as_str().and_then(|s| s.strip_prefix("agy-")) {
            *v = Value::String(format!("agy-{short}-{id}"));
        }
    };
    for e in entries {
        let Some(m) = e.get_mut("message") else { continue };
        if let Some(id) = m.get_mut("id") {
            mark(id);
        }
        for b in m.get_mut("content").and_then(Value::as_array_mut).into_iter().flatten() {
            for k in ["id", "tool_use_id"] {
                if let Some(id) = b.get_mut(k) {
                    mark(id);
                }
            }
        }
    }
}

fn log_of(root: &Path, id: &str) -> Option<PathBuf> {
    let dir = root.join("brain").join(id).join(".system_generated").join("logs");
    ["transcript_full.jsonl", "transcript.jsonl"].iter().map(|n| dir.join(n)).find(|p| p.is_file())
}

/// Whether the conversation `id` is one of the folder `cwd`: by `agy`'s list of conversations, or by
/// its prompt history (typed there).
async fn belongs(root: &Path, id: &str, cwd: &str) -> bool {
    let folder = history::spellings(cwd);
    if history::agy_rows(root, Some(id)).await.unwrap_or_default().iter().any(|c| history::in_folder(&folder, c.folder())) {
        return true;
    }
    let (typed, id) = (root.join("history.jsonl"), id.to_string());
    tokio::task::spawn_blocking(move || {
        history::lines(&typed)
            .filter(|l| l.contains(&id))
            .filter_map(|l| serde_json::from_str::<Value>(&l).ok())
            .any(|v| v["conversationId"] == id.as_str() && history::in_folder(&folder, v["workspace"].as_str().unwrap_or_default()))
    })
    .await
    .unwrap_or(false)
}

/// [`super::transcript::page`], whose checks it relies on (a local folder, a valid id).
pub(super) async fn page(cwd: String, id: String, provider_id: Option<String>, from: usize) -> AppResult<Page> {
    page_in(history::agy_roots(), cwd, id, provider_id, from).await
}

async fn page_in(mut roots: Vec<(Option<String>, PathBuf)>, cwd: String, id: String, provider_id: Option<String>, from: usize) -> AppResult<Page> {
    // the connection the caller named first
    let wanted = provider_id.filter(|p| !p.is_empty());
    roots.sort_by_key(|(p, _)| *p != wanted);
    for (_, root) in roots {
        let Some(log) = log_of(&root, &id) else { continue };
        if !belongs(&root, &id, &cwd).await {
            continue;
        }
        let mut page = tokio::task::spawn_blocking(move || super::transcript::file_page(&log, entry, Some(step), None, from)).await.map_err(|e| AppError::msg(e.to_string()))??;
        stamp(&mut page.entries, &id);
        return Ok(page);
    }
    Err(super::transcript::not_found(&id))
}

// ---------------------------------------------------------------- which conversation a terminal is on

/// The conversation a line of `agy`'s own log says is on screen.
fn shown_conversation(line: &str) -> Option<&str> {
    // `I1227 13:45:14.604100     396 conversation_manager.go:2297] Streaming conversation <id>`
    let mut head = line.bytes();
    if !matches!(head.next(), Some(b'I' | b'W' | b'E')) || !head.take(4).all(|b| b.is_ascii_digit()) {
        return None;
    }
    // (right after the source line: the same words inside a message don't count)
    let said = line.split_once("] ")?.1;
    let rest = ["Streaming conversation ", "Forwarding user message to conversation "].iter().find_map(|w| said.strip_prefix(w))?;
    let id = rest.split_whitespace().next()?;
    (id.len() == 36 && valid_session_id(id)).then_some(id)
}

/// The most read of a log when it's found.
const FIRST_READ: u64 = 16 * 1024 * 1024;
/// A longer line is nothing DevCat looks for.
const LONG_LINE: usize = 64 * 1024;

/// `agy`'s log, read as it grows.
struct LogTail {
    path: PathBuf,
    /// Read up to here; None: not yet.
    at: Option<u64>,
    /// The start of a line that isn't complete yet.
    line: Vec<u8>,
    conversation: Option<String>,
}

impl LogTail {
    fn new(path: PathBuf) -> LogTail {
        LogTail { path, at: None, line: vec![], conversation: None }
    }

    fn read(&mut self) {
        let Ok(mut f) = std::fs::File::open(&self.path) else { return };
        let Ok(len) = f.metadata().map(|m| m.len()) else { return };
        let mut at = self.at.unwrap_or_else(|| len.saturating_sub(FIRST_READ));
        if len < at {
            (at, self.line) = (0, vec![]);
        }
        if f.seek(SeekFrom::Start(at)).is_err() {
            return;
        }
        let mut left = f.take(len - at);
        let mut chunk = vec![0; 64 * 1024];
        while let Ok(n @ 1..) = left.read(&mut chunk) {
            at += n as u64;
            for part in chunk[..n].split_inclusive(|b| *b == b'\n') {
                if self.line.len() <= LONG_LINE {
                    self.line.extend_from_slice(part);
                }
                if part.ends_with(b"\n") {
                    if let Some(id) = shown_conversation(&String::from_utf8_lossy(&self.line)) {
                        self.conversation = Some(id.to_string());
                    }
                    self.line.clear();
                }
            }
        }
        self.at = Some(at);
    }
}

/// Is this `agy`'s own log (`…/antigravity-cli/log/cli-*.log`)?
fn is_cli_log(p: &Path) -> bool {
    let name = |p: Option<&Path>| p.and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let file = name(Some(p));
    file.starts_with("cli-") && file.ends_with(".log") && name(p.parent()) == "log" && name(p.parent().and_then(Path::parent)) == "antigravity-cli"
}

/// The log the terminal's `agy` writes: held by its program, or by one that started.
fn find_log(pid: u32) -> Option<PathBuf> {
    let held = |pid: u32| crate::claude::procs::open_files(pid).into_iter().find(|p| is_cli_log(p));
    let found = held(pid);
    #[cfg(unix)]
    let found = found.or_else(|| crate::claude::procs::of_sessions(&[pid]).into_iter().flatten().filter(|p| *p != pid).find_map(held));
    found
}

/// Terminal → the conversation it is on.
static TAKEN: Lazy<Mutex<HashMap<String, String>>> = Lazy::new(Default::default);

/// The fallback: the newest conversation of the folder `cwd` changed since `since` (ms) that isn't
/// in `taken`.
async fn newest_since(roots: &[(Option<String>, PathBuf)], cwd: &str, since: i64, taken: &HashSet<String>) -> Option<String> {
    let folder = history::spellings(cwd);
    let since = chrono::DateTime::from_timestamp_millis(since)?.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let mut found: Vec<Chat> = vec![];
    for (_, root) in roots {
        found.extend(history::agy_rows(root, None).await.unwrap_or_default());
    }
    found
        .into_iter()
        .filter(|c| history::in_folder(&folder, c.folder()) && !taken.contains(&c.id) && c.updated.as_deref().is_some_and(|u| u >= since.as_str()))
        .max_by(|a, b| a.updated.cmp(&b.updated))
        .map(|c| c.id)
}

const TICK: Duration = Duration::from_secs(1);
/// The log is looked for every tick this long (`agy` opens it as it starts), then now and then.
const SOON: u32 = 10;
/// Ticks a turn has run before a log that names no conversation is given up on.
const UNNAMED: u32 = 5;

/// Keep the terminal's session current until it's gone (`transcript::follow`).
pub(super) async fn follow(info: PtyInfo, pid: u32) {
    follow_in(info, pid, history::agy_roots).await
}

async fn follow_in(info: PtyInfo, pid: u32, roots: impl Fn() -> Vec<(Option<String>, PathBuf)> + Send) {
    // the conversation last seen to be one of the terminal's folder
    let mut ours: Option<String> = None;
    let mut log: Option<LogTail> = None;
    let mut session = info.session.clone();
    let mut tick = 0u32;
    // when its status first said it worked, and for how many ticks since
    let (mut worked, mut busy) = (None, 0u32);
    loop {
        tokio::time::sleep(TICK).await;
        if pty::info(&info.id).is_err() {
            break;
        }
        tick = tick.wrapping_add(1);
        let status = crate::notify::hooks::get(&info.id);
        if status.as_ref().is_some_and(|s| s.status != "idle") {
            worked.get_or_insert_with(|| chrono::Utc::now().timestamp_millis() - 2_000);
        }
        busy = busy.saturating_add(u32::from(worked.is_some()));
        let look = log.is_none() && (tick <= SOON || tick % SOON == 0);
        let held = log.take();
        log = tokio::task::spawn_blocking(move || {
            let mut log = held.or_else(|| look.then(|| find_log(pid)).flatten().map(LogTail::new));
            if let Some(l) = log.as_mut() {
                l.read();
            }
            log
        })
        .await
        .unwrap_or_default();
        let named = log.as_ref().and_then(|l| l.conversation.clone());
        if named.is_some() {
            session = named;
        } else if tick % 3 == 0 && (if log.is_some() { busy >= UNNAMED } else { tick > UNNAMED }) {
            // a computer whose terminals report: only what changed once this one worked
            let since = match (&status, worked) {
                (Some(_), None) => None,
                (_, at) => Some(at.unwrap_or(info.started_at)),
            };
            let others: Vec<String> = pty::list().into_iter().filter(|t| t.id != info.id && t.cwd == info.cwd && t.agent_kind == info.agent_kind).map(|t| t.id).collect();
            let (unknown, taken) = {
                let all = TAKEN.lock();
                (others.iter().any(|t| !all.contains_key(t)), all.iter().filter(|(t, _)| **t != info.id).map(|(_, c)| c.clone()).collect::<HashSet<_>>())
            };
            if let (Some(since), false) = (since, unknown) {
                session = newest_since(&roots(), &info.cwd, since, &taken).await.or(session);
            }
        }
        let Some(id) = &session else { continue };
        TAKEN.lock().insert(info.id.clone(), id.clone());
        // `agy` can be on another folder's (`/resume` there): its pages are refused, so say none and
        // the phone shows the screen, not an empty chat. (Asked again until it's known: a new one
        // gets its folder written after it's named.)
        if ours.as_ref() != Some(id) {
            for (_, root) in roots() {
                if belongs(&root, id, &info.cwd).await {
                    ours = Some(id.clone());
                    break;
                }
            }
        }
        super::transcript::show_session(&info.id, (ours.as_ref() == Some(id)).then_some(id.as_str()));
    }
    TAKEN.lock().remove(&info.id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::ConnectOptions;
    use sqlx::sqlite::SqliteConnectOptions;

    const ID: &str = "aaaaaaaa-1111-4222-8333-444444444444";

    struct Dir(PathBuf);
    impl Dir {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!("devcat-agy-chat-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&p).unwrap();
            Dir(p)
        }
        fn append(&self, name: &str, lines: &[Value]) -> PathBuf {
            use std::io::Write;
            let p = self.0.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&p).unwrap();
            for l in lines {
                writeln!(f, "{l}").unwrap();
            }
            p
        }
        fn log(&self, id: &str, lines: &[Value]) -> PathBuf {
            self.append(&format!("brain/{id}/.system_generated/logs/transcript_full.jsonl"), lines)
        }
        async fn summaries(&self, rows: &[(&str, &str, &str)]) {
            let mut c = SqliteConnectOptions::new().filename(self.0.join("conversation_summaries.db")).create_if_missing(true).connect().await.unwrap();
            sqlx::raw_sql("CREATE TABLE IF NOT EXISTS conversation_summaries (conversation_id text PRIMARY KEY, title text, workspace_uris text, last_modified_time datetime, nesting_depth integer)").execute(&mut c).await.unwrap();
            for (id, folder, at) in rows {
                sqlx::query("INSERT INTO conversation_summaries VALUES (?1, '', ?2, ?3, 0)").bind(id).bind(format!("[\"file://{folder}\"]")).bind(at).execute(&mut c).await.unwrap();
            }
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn step(i: u64, kind: &str, more: Value) -> Value {
        let mut v = json!({ "step_index": i, "source": "MODEL", "type": kind, "status": "DONE", "created_at": "2026-12-27T06:47:44Z" });
        for (k, x) in more.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    }

    fn read(v: Value) -> Option<Value> {
        entry(v.to_string().as_bytes())
    }

    #[test]
    fn a_turn_as_claude_code_entries() {
        let user = read(step(0, "USER_INPUT", json!({ "content": "<USER_REQUEST>\n<b> bold? \n</USER_REQUEST>\n<ADDITIONAL_METADATA>x</ADDITIONAL_METADATA>", "media": [{ "mime_type": "image/png", "uri": "x" }] }))).unwrap();
        assert_eq!(user["message"]["content"], json!([{ "type": "image" }, { "type": "text", "text": "<b> bold?" }]));
        assert_eq!((user["type"].as_str(), user["isPlain"].as_bool(), user["timestamp"].as_str()), (Some("user"), Some(true), Some("2026-12-27T06:47:44Z")));
        let plan = read(step(3, "PLANNER_RESPONSE", json!({ "thinking": "hm", "content": "Running it.", "model": "m", "input_tokens": 5, "output_tokens": 2, "tool_calls": [
            { "name": "run_command", "args": { "CommandLine": "npm test", "toolSummary": "Run tests" } },
            { "name": "manage_task", "args": { "Action": "list" } },
        ] }))).unwrap();
        assert_eq!(plan["message"]["content"], json!([
            { "type": "thinking", "thinking": "hm" },
            { "type": "text", "text": "Running it." },
            { "type": "tool_use", "id": "agy-4", "name": "Bash", "input": { "command": "npm test", "description": "Run tests" } },
            { "type": "tool_use", "id": "agy-5", "name": "manage_task", "input": { "Action": "list" } },
        ]));
        assert_eq!((plan["message"]["id"].as_str(), plan["message"]["usage"]["input_tokens"].as_u64()), (Some("agy-3"), Some(5)));
        // the results, each at the step its call expects
        let ok = read(step(4, "GENERIC", json!({ "content": "hi", "exit_code": 0 }))).unwrap();
        assert_eq!(ok["message"]["content"][0], json!({ "type": "tool_result", "tool_use_id": "agy-4", "content": "hi", "is_error": false }));
        for failed in [json!({ "content": "no", "exit_code": 1 }), json!({ "content": "", "status": "ERROR", "error": "no" }), json!({ "content": "no", "status": "CANCELED" })] {
            let r = read(step(5, "GENERIC", failed)).unwrap();
            assert_eq!((&r["message"]["content"][0]["is_error"], r["message"]["content"][0]["content"].as_str()), (&json!(true), Some("no")));
        }
        assert_eq!(read(step(6, "GENERIC", json!({ "content": "still going", "status": "RUNNING" }))).unwrap()["message"]["content"][0]["is_error"], false);
        assert_eq!(read(step(7, "CHECKPOINT", json!({ "content": "summary" }))).unwrap()["isCompactSummary"], true);
        assert!(read(step(8, "ERROR_MESSAGE", json!({ "error": "quota" }))).unwrap()["message"]["content"][0]["text"].as_str().unwrap().contains("quota"));
        // nothing to show
        for none in [step(9, "SYSTEM_MESSAGE", json!({ "content": "x" })), step(10, "PLANNER_RESPONSE", json!({})), step(11, "USER_INPUT", json!({ "content": "<USER_REQUEST>\n</USER_REQUEST>" }))] {
            assert_eq!(read(none.clone()), None, "{none}");
        }
        assert_eq!(entry(b"{\"step_index\": 1, \"type\""), None, "half a line");
    }

    #[test]
    fn agys_tools_get_claude_codes_names() {
        let t = |name: &str, args: Value| tool(name, &args);
        assert_eq!(t("read_file", json!({ "Path": "/a", "StartLine": 1 })), ("Read".into(), json!({ "file_path": "/a" })));
        assert_eq!(t("write_file", json!({ "Path": "/a", "Content": "x" })), ("Write".into(), json!({ "file_path": "/a", "content": "x" })));
        assert_eq!(t("edit_file", json!({ "Path": "/a", "Target": "1", "Replacement": "2" })), ("Edit".into(), json!({ "file_path": "/a", "old_string": "1", "new_string": "2" })));
        assert_eq!(t("edit_file", json!({ "Path": "/a", "Edits": [{ "Target": "1", "Replacement": "2" }] })).0, "MultiEdit");
        let todos = t("update_steps", json!({ "steps": [{ "title": "A", "status": "done" }, { "title": "B", "status": "in_progress" }, { "title": "C", "status": "failed" }] })).1;
        assert_eq!(todos["todos"].as_array().unwrap().iter().map(|t| t["status"].as_str().unwrap()).collect::<Vec<_>>(), ["completed", "in_progress", "pending"]);
        let ask = t("ask_question", json!({ "questions": [{ "question": "Which?", "options": ["a", "b"], "is_multi_select": true }] }));
        assert_eq!(ask, ("AskUserQuestion".into(), json!({ "questions": [{ "question": "Which?", "header": "", "multiSelect": true, "options": [{ "label": "a", "description": "" }, { "label": "b", "description": "" }] }] })));
        assert_eq!(t("search_web", json!({ "query": "q" })).0, "WebSearch");
        assert_eq!(t("exit_plan_mode", json!({ "plan": "p" })).0, "ExitPlanMode");
        let long = t("write_file", json!({ "Path": "/a", "Content": "é".repeat(MAX_TEXT + 5) })).1;
        assert_eq!(long["content"].as_str().unwrap().chars().count(), MAX_TEXT + 1);
    }

    #[tokio::test]
    async fn pages_of_a_conversation_of_the_folder_only() {
        let d = Dir::new();
        d.summaries(&[(ID, "/w/app", "2026-12-27 06:45:22+00:00")]).await;
        let turn = |n: u64| vec![
            step(n, "USER_INPUT", json!({ "content": "hi" })),
            step(n + 1, "PLANNER_RESPONSE", json!({ "tool_calls": [{ "name": "read_file", "args": { "Path": "/a" } }] })),
            step(n + 2, "GENERIC", json!({ "content": "x" })),
            step(n + 3, "SYSTEM_MESSAGE", json!({ "content": "x" })),
        ];
        d.log(ID, &turn(0));
        let roots = || vec![(None, d.0.clone())];
        let page = |cwd: &str, from: usize| page_in(roots(), cwd.to_string(), ID.to_string(), None, from);
        let Page { total, entries, mark, .. } = page("/w/app", 0).await.unwrap();
        assert_eq!((total, entries.len()), (3, 3));
        assert_eq!(entries[1]["message"]["content"][0]["id"], "agy-aaaaaaaa-2");
        assert_eq!(entries[2]["message"]["content"][0]["tool_use_id"], "agy-aaaaaaaa-2", "the result names its call");
        // it only grows, and what was read is where it was
        d.log(ID, &turn(4));
        let new = page("/w/app", total).await.unwrap();
        assert_eq!((new.total, new.entries.len()), (6, 3));
        assert_eq!(new.from_mark, mark, "what was read is still the log's start");
        assert_eq!(page("/w/app", 0).await.unwrap().entries[..3], entries[..]);
        let end = page("/w/app", usize::MAX).await.unwrap();
        assert_eq!((end.total, end.entries.len(), end.mark == new.mark, end.from_mark == new.mark), (6, 0, true, true));
        for (cwd, why) in [("/w/other", "another folder"), ("/w", "a folder above")] {
            let e = page(cwd, 0).await.unwrap_err().to_string();
            assert_eq!(e, format!("Session {ID} not found"), "{why}");
        }
        assert!(page_in(roots(), "/w/app".into(), "1111".into(), None, 0).await.is_err(), "no such conversation");
        // typed in another folder after `/resume` there: that folder's too
        d.append("history.jsonl", &[json!({ "conversationId": ID, "workspace": "/w/other", "display": "go on" })]);
        assert_eq!(page("/w/other", 0).await.unwrap().total, 6);
    }

    /// `/rewind` appends: the next message has the step number of the one gone back to, as `agy`
    /// 1.6.4 writes it (0 to 5, then 4 and 5 again).
    #[tokio::test]
    async fn a_rewound_conversation_loses_what_was_rewound() {
        let d = Dir::new();
        d.summaries(&[(ID, "/w/app", "2026-12-27 06:45:22+00:00")]).await;
        let ask = |n: u64, t: &str| step(n, "USER_INPUT", json!({ "content": t }));
        let answer = |n: u64, t: &str| step(n, "PLANNER_RESPONSE", json!({ "content": t }));
        d.log(ID, &[ask(0, "say hello"), answer(1, "hello"), step(2, "SYSTEM_MESSAGE", json!({ "content": "x" })), ask(3, "delete the table"), answer(4, "deleted it")]);
        let page = |from: usize| page_in(vec![(None, d.0.clone())], "/w/app".into(), ID.into(), None, from);
        let texts = |p: &Page| p.entries.iter().map(|e| e["message"]["content"][0]["text"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let had = page(0).await.unwrap();
        assert_eq!(texts(&had), ["say hello", "hello", "delete the table", "deleted it"]);
        d.log(ID, &[ask(3, "rename the table"), answer(4, "renamed it")]);
        let now = page(4).await.unwrap();
        assert_eq!((now.total, now.entries.len()), (4, 0), "as many as before");
        assert_ne!(now.from_mark, had.mark);
        assert_eq!(texts(&page(0).await.unwrap()), ["say hello", "hello", "rename the table", "renamed it"]);
        assert_eq!(texts(&page(2).await.unwrap()), ["rename the table", "renamed it"], "read from where the rewound lines lie between");
        // to before the first message
        d.log(ID, &[ask(0, "start over")]);
        let again = page(0).await.unwrap();
        assert_eq!((again.total, texts(&again)), (1, vec!["start over".to_string()]));
    }

    /// A terminal whose `agy` is on another folder's conversation (`/resume` there) is on none that
    /// can be shown.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_conversation_of_another_folder_is_not_the_terminals() {
        const OTHER: &str = "bbbbbbbb-1111-4222-8333-444444444444";
        let d = Dir::new();
        let folder = std::fs::canonicalize(&d.0).unwrap().to_string_lossy().into_owned();
        d.summaries(&[(ID, &folder, "2026-12-27 06:45:22+00:00"), (OTHER, "/w/other", "2026-12-27 06:45:22+00:00")]).await;
        let said = |id: &str| format!("I1227 13:45:14.604100     396 conversation_manager.go:2297] Streaming conversation {id}");
        let log = d.append("antigravity-cli/log/cli-20261227_000000.log", &[]);
        let append = |id: &str| std::io::Write::write_all(&mut std::fs::OpenOptions::new().append(true).open(&log).unwrap(), format!("{}\n", said(id)).as_bytes()).unwrap();
        append(OTHER);
        let mut child = std::process::Command::new("sleep").arg("60").stdout(std::fs::File::options().append(true).open(&log).unwrap()).spawn().unwrap();
        let sink: crate::events::Sink = std::sync::Arc::new(|_, _| {});
        // (a plain program: nothing else follows it)
        let id = pty::open(sink, &folder, Some("sleep".into()), vec!["60".into()], vec![], 80, 24, "desktop").await.unwrap();
        let root = d.0.clone();
        let task = tokio::spawn(follow_in(pty::info(&id).unwrap(), child.id(), move || vec![(None, root.clone())]));
        let session = || pty::info(&id).unwrap().session;
        tokio::time::sleep(TICK * 3).await;
        assert_eq!(session(), None, "another folder's");
        append(ID);
        for _ in 0..50 {
            if session().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(session().as_deref(), Some(ID));
        append(OTHER);
        tokio::time::sleep(TICK * 3).await;
        assert_eq!(session(), None, "and away again");
        let _ = child.kill();
        let _ = child.wait();
        pty::pty_close(id).await.unwrap();
        task.await.unwrap();
    }

    #[tokio::test]
    async fn a_connection_with_its_own_login_has_its_own_conversations() {
        let (main, own) = (Dir::new(), Dir::new());
        own.summaries(&[(ID, "/w/app", "2026-12-27 06:45:22+00:00")]).await;
        own.log(ID, &[step(0, "USER_INPUT", json!({ "content": "hi" }))]);
        let roots = || vec![(None, main.0.clone()), (Some("p1".to_string()), own.0.clone())];
        for provider in [None, Some("p1".to_string()), Some("claude-less".to_string()), Some(String::new())] {
            assert_eq!(page_in(roots(), "/w/app".into(), ID.into(), provider.clone(), 0).await.unwrap().total, 1, "{provider:?}");
        }
    }

    #[test]
    fn the_log_says_which_conversation_is_on_screen() {
        let other = "bbbbbbbb-1111-4222-8333-444444444444";
        let line = |said: &str| format!("I1227 13:45:14.604100     396 conversation_manager.go:2297] {said}");
        assert_eq!(shown_conversation(&line(&format!("Streaming conversation {ID}"))), Some(ID));
        assert_eq!(shown_conversation(&line(&format!("Forwarding user message to conversation {ID} (items=1, media=0)"))), Some(ID));
        for not in [line(&format!("Created conversation {ID} (backend=x)")), line(&format!("Stream goroutine exited for {ID}")), line(&format!("tool said: ] Streaming conversation {ID}")), format!("Streaming conversation {ID}"), format!("  ] Streaming conversation {ID}"), line("Streaming conversation ../../etc")] {
            assert_eq!(shown_conversation(&not), None, "{not}");
        }
        let d = Dir::new();
        let path = d.0.join("cli.log");
        let append = |s: &str| {
            use std::io::Write;
            std::fs::OpenOptions::new().create(true).append(true).open(&path).unwrap().write_all(s.as_bytes()).unwrap();
        };
        let mut tail = LogTail::new(path.clone());
        tail.read();
        append(&format!("{}\n{}\n", line(&format!("Streaming conversation {ID}")), "x".repeat(LONG_LINE * 3)));
        tail.read();
        assert_eq!(tail.conversation.as_deref(), Some(ID));
        // `/clear`: written in two pieces
        let next = line(&format!("Streaming conversation {other}\n"));
        append(&next[..40]);
        tail.read();
        assert_eq!(tail.conversation.as_deref(), Some(ID));
        append(&next[40..]);
        tail.read();
        assert_eq!(tail.conversation.as_deref(), Some(other));
    }

    #[test]
    fn only_agys_own_log_counts() {
        assert!(is_cli_log(Path::new("/h/.gemini/antigravity-cli/log/cli-20261227_134513.log")));
        for p in ["/h/.gemini/antigravity-cli/cli.log", "/h/other/log/cli-1.log", "/h/antigravity-cli/log/server.log"] {
            assert!(!is_cli_log(Path::new(p)), "{p}");
        }
    }

    /// The whole way of finding it: the program of a terminal holds its log open.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn a_processs_log_is_found_by_what_it_has_open() {
        let d = Dir::new();
        let log = d.append("antigravity-cli/log/cli-20261227_000000.log", &[]);
        let mut child = std::process::Command::new("sleep").arg("30").stdout(std::fs::File::options().append(true).open(&log).unwrap()).spawn().unwrap();
        let found = find_log(child.id());
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(found, Some(std::fs::canonicalize(&log).unwrap()));
    }

    /// A real `agy` in a terminal of DevCat's: its status, its conversation and its chat. It uses the
    /// signed-in user's quota and needs a folder `agy` trusts:
    /// `DEVCAT_AGY_DIR=<folder> cargo test --lib real_agy -- --ignored --nocapture`.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn real_agy_in_a_terminal() {
        let dir = std::env::var("DEVCAT_AGY_DIR").expect("set DEVCAT_AGY_DIR");
        let sink: crate::events::Sink = std::sync::Arc::new(|_, _| {});
        let prompt = "Run this shell command: touch devcat-check.txt && echo hi".to_string();
        let id = pty::open(sink, &dir, Some("agy".into()), vec!["--mode".into(), "accept-edits".into(), "-i".into(), prompt], vec![], 100, 40, "desktop").await.unwrap();
        assert_eq!(pty::info(&id).unwrap().agent_kind.as_deref(), Some("antigravity"));
        let mut seen: Vec<(String, Option<String>)> = vec![];
        let mut last = None;
        let mut watch = async |until: &dyn Fn(&str, &Option<String>, &[(String, Option<String>)]) -> bool, seen: &mut Vec<(String, Option<String>)>| {
            for _ in 0..240 {
                tokio::time::sleep(Duration::from_millis(500)).await;
                let Some(a) = crate::notify::hooks::get(&id) else { continue };
                let now = (a.status.clone(), a.message.clone(), a.session_id.clone());
                if last.as_ref() != Some(&now) {
                    println!("status {now:?}");
                    seen.push((a.status.clone(), a.session_id.clone()));
                    last = Some(now);
                }
                if until(&a.status, &a.session_id, seen) {
                    return true;
                }
            }
            false
        };
        assert!(watch(&|status, _, _| status == "waiting", &mut seen).await, "it asks before the command");
        pty::pty_write(id.clone(), "1".into()).await.unwrap();
        assert!(watch(&|status, session, _| status == "idle" && session.is_some(), &mut seen).await, "the turn ends");
        let session = pty::info(&id).unwrap().session.expect("its conversation");
        let crate::ai::transcript::Page { total, entries, .. } = crate::ai::transcript::page("antigravity", dir.clone(), session.clone(), None, 0).await.unwrap();
        for e in &entries {
            let blocks: Vec<String> = e["message"]["content"].as_array().into_iter().flatten().map(|b| format!("{}{}", b["type"].as_str().unwrap_or("?"), b["name"].as_str().map(|n| format!(":{n}")).unwrap_or_default())).collect();
            println!("entry {} {blocks:?}", e["type"]);
        }
        println!("session {session}, {total} entries");
        assert!(entries.iter().any(|e| e["message"]["content"].to_string().contains("\"tool_result\"")));
        // `/clear`: another conversation
        pty::pty_write(id.clone(), "/clear".into()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        pty::pty_write(id.clone(), "\r".into()).await.unwrap();
        assert!(watch(&|_, now, _| now.as_ref().is_some_and(|n| *n != session), &mut seen).await, "it follows /clear");
        println!("after /clear {:?}", pty::info(&id).unwrap().session);
        pty::pty_close(id.clone()).await.unwrap();
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(crate::notify::hooks::get(&id).is_none());
    }

    #[tokio::test]
    async fn the_fallback_takes_the_folders_newest_that_nobody_has() {
        let d = Dir::new();
        d.summaries(&[
            ("old", "/w/app", "2026-12-27 06:00:00+00:00"),
            ("mine", "/w/app", "2026-12-27 07:00:00+00:00"),
            ("theirs", "/w/app", "2026-12-27 07:30:00+00:00"),
            ("elsewhere", "/w/other", "2026-12-27 08:00:00+00:00"),
        ])
        .await;
        let roots = vec![(None, d.0.clone())];
        let since = chrono::DateTime::parse_from_rfc3339("2026-12-27T06:30:00Z").unwrap().timestamp_millis();
        let taken = HashSet::from(["theirs".to_string()]);
        assert_eq!(newest_since(&roots, "/w/app", since, &taken).await.as_deref(), Some("mine"));
        assert_eq!(newest_since(&roots, "/w/app", since + 3 * 3_600_000, &taken).await, None, "nothing changed since");
        assert_eq!(newest_since(&roots, "/w/nothing", since, &taken).await, None);
    }
}
