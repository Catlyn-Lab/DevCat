//! Codex for the phone's chat (`transcript.rs`): its rollout as Claude Code transcript entries, and
//! which session a terminal is on.
//!
//! **The log** is `$CODEX_HOME/sessions/Y/M/D/rollout-<time>-<id>.jsonl`, only ever appended to: one
//! line, at most one entry. A rewind (Esc Esc) doesn't change that file: the thread goes on in another,
//! `rollout-<time>-<id>_<segment>.jsonl`, whose first line names the file before and how far it counts
//! (`history_base`, none when rewound to the start). So the log is the newest file of the thread, with
//! the bases before it ([`chain`], Codex 0.179.0).
//!
//! **A terminal's session**: its `codex` keeps the lock (`thread-writer-locks/<id>.lock`) and the
//! rollout of each session it has loaded open. A new one is the one on screen (a start, `/new`,
//! `/clear`, a resume). Resuming one that is still loaded opens nothing new: the process says so in
//! Codex's log database (`logs_N.sqlite`, its rows carry the process and the session). With the
//! shared background server (`app-server daemon`) the terminal holds neither, so DevCat starts it
//! without (`--no-daemon`, `claude::pty`), and shows no chat where it can't tell.
#![cfg_attr(not(unix), allow(dead_code))]
use super::history;
use super::transcript::{self, MAX_TEXT, Page, clip};
use crate::claude::pty::{self, PtyInfo};
use crate::claude::sessions::valid_session_id;
use crate::error::{AppError, AppResult};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde_json::{Value, json};
use sqlx::{Connection, Row};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

// ---------------------------------------------------------------- the rollout as transcript entries

/// The string that starts at `at` in a script of Codex's `exec` tool: `"…"`, `'…'` or `` `…` ``.
fn literal(at: &str) -> Option<String> {
    let at = at.trim_start();
    let quote = at.chars().next().filter(|c| matches!(c, '"' | '\'' | '`'))?;
    let mut out = String::new();
    let mut chars = at[1..].chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    out.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}'));
                }
                c => out.push(c),
            },
            c if c == quote => return Some(out),
            c => out.push(c),
        }
    }
    None
}

/// The value of `name:` in a script's object, when it is a string.
fn field(script: &str, name: &str) -> Option<String> {
    let start = script.match_indices(name).find(|(i, _)| {
        let before = script[..*i].trim_end_matches('"').trim_end().chars().last();
        matches!(before, Some('{' | ',' | '('))
    })?;
    let rest = script[start.0 + name.len()..].trim_start_matches('"').trim_start().strip_prefix(':')?;
    literal(rest)
}

/// A call of the `exec` tool: a script that calls the tools. One command or one patch shows as that.
fn script_tool(script: &str) -> (String, Value) {
    let own = || ("exec".to_string(), json!({ "code": script }));
    let mut calls = script.match_indices("tools.");
    let (Some((at, _)), None) = (calls.next(), calls.next()) else { return own() };
    let call = &script[at + "tools.".len()..];
    let Some((name, args)) = call.split_once('(') else { return own() };
    match name {
        "exec_command" | "shell_command" => match field(args, "cmd").or_else(|| field(args, "command")) {
            Some(cmd) => ("Bash".into(), json!({ "command": cmd, "description": field(args, "justification").unwrap_or_default() })),
            None => own(),
        },
        "apply_patch" => match literal(args) {
            Some(patch) => {
                let (name, input) = transcript::patch_tool(&patch);
                (name.into(), input)
            }
            None => own(),
        },
        n if n.starts_with("mcp__") => (n.to_string(), json!({ "code": script })),
        _ => own(),
    }
}

/// A shell command as words (`["bash", "-lc", "ls"]`) or a string.
fn command_text(v: &Value) -> String {
    let Some(words) = v.as_array() else { return v.as_str().unwrap_or_default().to_string() };
    let words: Vec<&str> = words.iter().filter_map(Value::as_str).collect();
    match words.as_slice() {
        [shell, "-c" | "-lc", script] if shell.ends_with("sh") => script.to_string(),
        _ => words.join(" "),
    }
}

/// A `function_call` as Claude Code's tool of the same job. Others keep their own name and input.
fn function_tool(name: &str, args: &Value) -> (String, Value) {
    let a = |k: &str| args.get(k).cloned().unwrap_or(Value::Null);
    let (name, input) = match name {
        "exec_command" | "shell" | "shell_command" => {
            let cmd = command_text(if args.get("cmd").is_some() { &args["cmd"] } else { &args["command"] });
            ("Bash", json!({ "command": cmd, "description": a("justification") }))
        }
        "update_plan" => {
            let todos: Vec<Value> = args["plan"].as_array().into_iter().flatten().map(|s| json!({ "content": s["step"], "activeForm": s["step"], "status": s["status"] })).collect();
            ("TodoWrite", json!({ "todos": todos }))
        }
        "request_user_input" => ("AskUserQuestion", json!({ "questions": a("questions") })),
        other => (other, args.clone()),
    };
    (name.to_string(), input)
}

/// What a tool returned, and whether it failed.
fn output(v: &Value) -> (String, bool) {
    // `success: false` / an exit code, when Codex says it as an object
    if v.is_object() {
        let (text, failed) = output(if v.get("output").is_some() { &v["output"] } else { &v["content"] });
        let code = v.pointer("/metadata/exit_code").or_else(|| v.get("exit_code")).and_then(Value::as_i64);
        return (text, failed || v["success"] == false || code.is_some_and(|c| c != 0));
    }
    let parts: Vec<&str> = match v {
        Value::String(s) => vec![s],
        Value::Array(a) => a.iter().filter_map(|p| p["text"].as_str()).collect(),
        _ => vec![],
    };
    let mut failed = false;
    let mut out = vec![];
    for (i, part) in parts.iter().enumerate() {
        // the header of an `exec` script's answer
        if i == 0 && part.starts_with("Script ") {
            failed = part.starts_with("Script failed");
            if part.starts_with("Script running") {
                out.push("Still running…".to_string());
            }
            continue;
        }
        // a command's result as the script printed it
        if let Ok(o) = serde_json::from_str::<Value>(part)
            && o.get("output").is_some()
        {
            failed |= o["exit_code"].as_i64().is_some_and(|c| c != 0);
            out.push(o["output"].as_str().unwrap_or_default().to_string());
            continue;
        }
        failed |= i == 0 && (part.starts_with("aborted by user") || part.starts_with("execution error") || part.starts_with("Exit code: ") && !part.starts_with("Exit code: 0"));
        out.push(part.to_string());
    }
    (out.join("\n"), failed)
}

/// The user's message: their words, and a mark for each image.
fn user(at: &Value, payload: &Value) -> Option<Value> {
    let parts = payload["content"].as_array()?;
    let mut content = vec![];
    let mut words = vec![];
    for p in parts {
        match p["type"].as_str() {
            Some("input_image") => content.push(json!({ "type": "image" })),
            // (the tags Codex puts around an image)
            Some("input_text") => words.extend(p["text"].as_str().filter(|t| !t.starts_with("<image") && t.trim() != "</image>")),
            _ => {}
        }
    }
    let text = words.join("\n");
    let text = text.trim();
    if history::codex_injected(payload, text) {
        return None;
    }
    if !text.is_empty() {
        content.push(json!({ "type": "text", "text": clip(text, MAX_TEXT) }));
    }
    (!content.is_empty()).then(|| transcript::said(at, content))
}

/// The texts of a list of `{text}` blocks.
fn texts(v: &Value) -> String {
    v.as_array().into_iter().flatten().filter_map(|b| b["text"].as_str()).filter(|t| !t.trim().is_empty()).collect::<Vec<_>>().join("\n\n")
}

/// One line of a rollout as a transcript entry; None for one the chat doesn't show.
fn entry(raw: &[u8]) -> Option<Value> {
    let v: Value = serde_json::from_str(&String::from_utf8_lossy(raw)).ok()?;
    let (at, p) = (&v["timestamp"], &v["payload"]);
    let kind = p["type"].as_str().unwrap_or_default();
    match v["type"].as_str()? {
        "compacted" => return Some(transcript::compacted(at)),
        "event_msg" if kind == "error" => {
            let why = p["message"].as_str().map(str::trim).filter(|m| !m.is_empty())?;
            let id = format!("codex-error-{}", at.as_str().unwrap_or_default());
            return Some(transcript::answered(at, &id, vec![json!({ "type": "text", "text": format!("Error: {}", clip(why, 500)) })]));
        }
        "response_item" => {}
        _ => return None,
    }
    let id = p["id"].as_str().or_else(|| p["call_id"].as_str()).map_or_else(|| format!("codex-{}", at.as_str().unwrap_or_default()), str::to_string);
    let call = p["call_id"].as_str().unwrap_or(&id);
    match kind {
        "message" => match p["role"].as_str() {
            Some("user") => user(at, p),
            Some("assistant") => {
                let text = texts(&p["content"]);
                (!text.is_empty()).then(|| transcript::answered(at, &id, vec![json!({ "type": "text", "text": clip(&text, MAX_TEXT) })]))
            }
            // Codex's own instructions
            _ => None,
        },
        "reasoning" => {
            let thinking = texts(&p["summary"]);
            (!thinking.is_empty()).then(|| transcript::answered(at, &id, vec![json!({ "type": "thinking", "thinking": clip(&thinking, MAX_TEXT) })]))
        }
        "function_call" => {
            let args: Value = p["arguments"].as_str().and_then(|a| serde_json::from_str(a).ok()).unwrap_or_else(|| json!({}));
            let (name, input) = function_tool(p["name"].as_str().unwrap_or("tool"), &args);
            Some(transcript::called(at, call, &name, &input))
        }
        "custom_tool_call" => {
            let input = p["input"].as_str().unwrap_or_default();
            let (name, input) = match p["name"].as_str().unwrap_or("tool") {
                "exec" => script_tool(input),
                "apply_patch" => {
                    let (name, input) = transcript::patch_tool(input);
                    (name.to_string(), input)
                }
                other => (other.to_string(), json!({ "input": input })),
            };
            Some(transcript::called(at, call, &name, &input))
        }
        "local_shell_call" => Some(transcript::called(at, call, "Bash", &json!({ "command": command_text(&p["action"]["command"]) }))),
        // (no result of its own follows: said, not shown as a step that runs)
        "web_search_call" => {
            let query = p["action"]["query"].as_str().filter(|q| !q.is_empty())?;
            Some(transcript::answered(at, &id, vec![json!({ "type": "text", "text": format!("Searched the web for: {}", clip(query, 500)) })]))
        }
        "function_call_output" | "custom_tool_call_output" | "local_shell_call_output" => {
            let (out, failed) = output(&p["output"]);
            Some(transcript::returned(at, call, &out, failed))
        }
        _ => None,
    }
}

// ---------------------------------------------------------------- the rollout of a session

/// `$CODEX_HOME`s that terminals were seen using (a connection may set its own).
static HOMES: Lazy<Mutex<Vec<PathBuf>>> = Lazy::new(Default::default);
/// Session → the rollout its thread goes on in (a terminal's `codex` says it: the one it holds).
static ROLLOUTS: Lazy<Mutex<HashMap<String, PathBuf>>> = Lazy::new(Default::default);
/// A file's own id → the file: what a later one goes on from.
static SEGMENTS: Lazy<Mutex<HashMap<String, PathBuf>>> = Lazy::new(Default::default);
/// (a file a rewind left, how far it counts) → its entries up to there and the last one's mark:
/// neither changes any more.
static LEFT: Lazy<Mutex<HashMap<(PathBuf, u64), (usize, String)>>> = Lazy::new(Default::default);

fn homes() -> Vec<PathBuf> {
    let own = std::env::var_os("CODEX_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".codex"));
    let mut all = HOMES.lock().clone();
    if !all.contains(&own) {
        all.push(own);
    }
    all
}

/// The first line of a rollout.
fn first_line(path: &Path) -> Option<Value> {
    let mut line = String::new();
    std::io::BufReader::new(std::fs::File::open(path).ok()?.take(4 * 1024 * 1024)).read_line(&mut line).ok()?;
    serde_json::from_str::<Value>(&line).ok().filter(|v| v["type"] == "session_meta")
}

/// A rollout's folder, and whether it is a helper's own thread.
fn meta(path: &Path) -> Option<(String, bool)> {
    let v = first_line(path)?;
    let p = &v["payload"];
    let helper = p["thread_source"] == "subagent" || p["source"].get("subagent").is_some();
    Some((p["cwd"].as_str().unwrap_or_default().to_string(), helper))
}

/// The thread a rollout is of and the file's own id, by its name (`rollout-<time>-<thread>.jsonl`,
/// after a rewind `…-<thread>_<segment>.jsonl`).
fn ids(path: &Path) -> Option<(&str, &str)> {
    let stem = path.file_name()?.to_str()?.strip_prefix("rollout-")?.strip_suffix(".jsonl")?;
    let (first, segment) = stem.split_once('_').map_or((stem, None), |(f, s)| (f, Some(s)));
    let thread = first.get(first.len().checked_sub(36)?..)?;
    Some((thread, segment.unwrap_or(thread)))
}

/// The newest rollout `wanted` picks, remembered in `cache`.
fn found(cache: &Mutex<HashMap<String, PathBuf>>, homes: &[PathBuf], id: &str, wanted: impl Fn((&str, &str)) -> bool) -> Option<PathBuf> {
    if id.len() != 36 {
        return None;
    }
    if let Some(p) = cache.lock().get(id).filter(|p| p.is_file() && homes.iter().any(|h| p.starts_with(h))) {
        return Some(p.clone());
    }
    // (the names start with the time they were made)
    let found = homes.iter().flat_map(|h| history::codex_files(h)).filter(|p| ids(p).is_some_and(&wanted)).max_by(|a, b| a.file_name().cmp(&b.file_name()))?;
    cache.lock().insert(id.to_string(), found.clone());
    Some(found)
}

fn rollout_in(homes: &[PathBuf], id: &str) -> Option<PathBuf> {
    found(&ROLLOUTS, homes, id, |(thread, _)| thread == id)
}

/// The files a thread's log is in, oldest first, each with how far it counts (None: all of it).
fn chain(homes: &[PathBuf], current: PathBuf) -> Vec<(PathBuf, Option<u64>)> {
    let mut files = vec![(current, None)];
    while files.len() < 1000 {
        let Some(first) = files.last().and_then(|(p, _)| first_line(p)) else { break };
        let base = &first["payload"]["history_base"];
        let (Some(id), Some(end)) = (base["thread_id"].as_str(), base["end_byte_offset"].as_u64()) else { break };
        let Some(file) = found(&SEGMENTS, homes, id, |(_, segment)| segment == id) else { break };
        if files.iter().any(|(p, _)| *p == file) {
            break;
        }
        files.push((file, Some(end)));
    }
    files.reverse();
    files
}

/// [`super::transcript::page`], whose checks it relies on (a local folder, a valid id).
pub(super) async fn page(cwd: String, id: String, from: usize) -> AppResult<Page> {
    page_in(homes(), cwd, id, from).await
}

async fn page_in(homes: Vec<PathBuf>, cwd: String, id: String, from: usize) -> AppResult<Page> {
    tokio::task::spawn_blocking(move || {
        let folder = history::spellings(&cwd);
        let path = rollout_in(&homes, &id).filter(|p| meta(p).is_some_and(|(cwd, helper)| !helper && history::in_folder(&folder, &cwd))).ok_or_else(|| transcript::not_found(&id))?;
        let mut all = Page::default();
        for (file, upto) in chain(&homes, path) {
            // the entries of this file the caller has
            let had = from.saturating_sub(all.total);
            let left = upto.and_then(|u| LEFT.lock().get(&(file.clone(), u)).cloned()).filter(|(n, _)| had >= *n);
            let page = match left {
                Some((total, mark)) => Page { total, entries: vec![], from_mark: mark.clone(), mark },
                None => {
                    let page = transcript::file_page(&file, entry, None, upto, had)?;
                    if let Some(u) = upto {
                        LEFT.lock().insert((file, u), (page.total, page.mark.clone()));
                    }
                    page
                }
            };
            if page.total > 0 {
                if from > all.total {
                    all.from_mark = page.from_mark;
                }
                all.mark = page.mark;
            }
            all.total += page.total;
            all.entries.extend(page.entries);
        }
        Ok(all)
    })
    .await
    .map_err(|e| AppError::msg(e.to_string()))?
}

// ---------------------------------------------------------------- which session a terminal is on

/// A session a `codex` process has loaded, as its open files say.
#[derive(Debug, Clone, PartialEq)]
struct Held {
    id: String,
    home: PathBuf,
    rollout: Option<PathBuf>,
}

/// The sessions among a process's open files.
fn held(files: &[PathBuf]) -> Vec<Held> {
    let mut found: Vec<Held> = vec![];
    for f in files {
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let up = |n: usize| f.ancestors().nth(n);
        let named = |p: Option<&Path>, want: &str| p.and_then(Path::file_name).is_some_and(|n| n == want);
        let (id, home, rollout) = if let Some(id) = name.strip_suffix(".lock").filter(|_| named(up(1), "thread-writer-locks")) {
            (id.to_string(), up(2), None)
        } else if let Some((thread, _)) = ids(f).filter(|_| named(up(4), "sessions")) {
            (thread.to_string(), up(5), Some(f.clone()))
        } else {
            continue;
        };
        let Some(home) = home.filter(|_| id.len() == 36 && valid_session_id(&id)) else { continue };
        match found.iter_mut().find(|h| h.id == id) {
            // (the newest of a thread's files: a rewind starts one)
            Some(h) => h.rollout = h.rollout.take().max(rollout),
            None => found.push(Held { id, home: home.to_path_buf(), rollout }),
        }
    }
    found
}

/// Which of the loaded sessions is on screen.
#[derive(Default)]
struct Link {
    /// Sessions in the order they came to the screen, the last one is on it.
    shown: Vec<String>,
    loaded: HashSet<String>,
    seen: bool,
    /// Resume requests already taken in (their other log rows come later).
    resumed: HashSet<(String, String)>,
}

impl Link {
    /// `held`: what is loaded now; `resumed`: the (request, session) of resume log rows since.
    fn update(&mut self, held: &[String], resumed: &[(String, String)]) -> Option<String> {
        let mut new: Vec<&String> = held.iter().filter(|id| !self.loaded.contains(*id)).collect();
        // (ids start with the time they were made)
        new.sort();
        // several at the first look: none of them is known to be on screen
        if self.seen || new.len() == 1 {
            for id in new {
                self.shown.retain(|s| s != id);
                self.shown.push(id.clone());
            }
        }
        self.seen |= !held.is_empty();
        self.loaded = held.iter().cloned().collect();
        for r in resumed {
            if self.loaded.contains(&r.1) && self.resumed.insert(r.clone()) {
                self.shown.retain(|s| s != &r.1);
                self.shown.push(r.1.clone());
            }
        }
        match self.shown.iter().rev().find(|id| self.loaded.contains(*id)) {
            Some(id) => Some(id.clone()),
            // the one on screen stays loaded: with only one it is that one
            None => (held.len() == 1).then(|| held[0].clone()),
        }
    }
}

/// The resume rows a process wrote to Codex's log database since the last look.
struct Log {
    db: PathBuf,
    after: i64,
}

impl Log {
    /// `home`'s newest `logs_N.sqlite`, from its end.
    async fn open(home: &Path) -> Option<Log> {
        let number = |p: &Path| p.file_name()?.to_str()?.strip_prefix("logs_")?.strip_suffix(".sqlite")?.parse::<u32>().ok();
        let db = std::fs::read_dir(home).ok()?.flatten().map(|e| e.path()).filter(|p| number(p).is_some()).max_by_key(|p| number(p))?;
        let mut conn = history::open_db(&db).await.ok()?;
        let after = sqlx::query("SELECT coalesce(max(id), 0) FROM logs").fetch_one(&mut conn).await.ok().map(|r| r.get::<i64, _>(0));
        let _ = conn.close().await;
        Some(Log { db, after: after? })
    }

    async fn resumes(&mut self, pid: u32) -> Vec<(String, String)> {
        const MOST: usize = 500;
        let Ok(mut conn) = history::open_db(&self.db).await else { return vec![] };
        // where this look ends: the next one starts there, whatever the rows before it are
        let Ok(end) = sqlx::query("SELECT coalesce(max(id), 0) FROM logs").fetch_one(&mut conn).await.map(|r| r.get::<i64, _>(0)) else { return vec![] };
        let rows = sqlx::query(
            "SELECT id, thread_id, substr(feedback_log_body, 1, 400) AS body FROM logs WHERE id > ?1 AND id <= ?4 AND process_uuid >= ?2 AND process_uuid < ?3 \
             AND thread_id IS NOT NULL AND instr(feedback_log_body, 'rpc.method=\"thread/resume\"') > 0 ORDER BY id LIMIT ?5",
        )
        .bind(self.after)
        .bind(format!("pid:{pid}:"))
        .bind(format!("pid:{pid};"))
        .bind(end)
        .bind(MOST as i64)
        .fetch_all(&mut conn)
        .await;
        let _ = conn.close().await;
        let Ok(rows) = rows else { return vec![] };
        // (as many as asked for: there may be more after the last)
        self.after = if rows.len() < MOST { end } else { rows.last().map_or(end, |r| r.get("id")) };
        rows.into_iter()
            .filter_map(|r| {
                let body: String = r.get("body");
                let request = body.split_once("rpc.request_id=")?.1.split([' ', '}']).next()?.to_string();
                Some((request, r.get("thread_id")))
            })
            .collect()
    }
}

/// The process of the terminal that holds sessions: its program, or (installed by npm, a script
/// that starts it) one it started.
#[cfg(unix)]
fn holder(pid: u32) -> Option<(u32, Vec<Held>)> {
    let of = |pid: u32| Some((pid, held(&crate::claude::procs::open_files(pid)))).filter(|(_, h)| !h.is_empty());
    let found = of(pid);
    if found.is_some() || crate::claude::procs::name(pid).is_some_and(|n| n == "codex") {
        return found;
    }
    let mut under: Vec<u32> = crate::claude::procs::of_sessions(&[pid]).into_iter().flatten().filter(|p| *p != pid).collect();
    // the one it started first
    under.sort_unstable();
    under.into_iter().find_map(of)
}

const TICK: Duration = Duration::from_secs(1);
/// This many ticks without a session: what the terminal's arguments named isn't shown either.
const GIVE_UP: u32 = 30;

/// Keep the terminal's session current until it's gone (`transcript::follow`).
#[cfg(unix)]
pub(super) async fn follow(info: PtyInfo, pid: u32) {
    let folder = history::spellings(&info.cwd);
    let mut link = Link::default();
    let mut log: Option<Log> = None;
    // rollout → its folder, and whether it is a helper's
    let mut metas: HashMap<PathBuf, (String, bool)> = HashMap::new();
    let (mut tick, mut linked) = (0u32, false);
    loop {
        tokio::time::sleep(TICK).await;
        if pty::info(&info.id).is_err() {
            break;
        }
        tick = tick.saturating_add(1);
        let found = tokio::task::spawn_blocking(move || holder(pid)).await.unwrap_or_default();
        let (process, mut loaded) = found.map_or((None, vec![]), |(p, h)| (Some(p), h));
        for h in &loaded {
            let mut homes = HOMES.lock();
            if !homes.contains(&h.home) {
                homes.push(h.home.clone());
            }
        }
        // a helper's thread is not what the user sees; another folder's session isn't this chat
        for h in &loaded {
            let Some(p) = &h.rollout else { continue };
            if !metas.contains_key(p)
                && let Some(m) = meta(p)
            {
                metas.insert(p.clone(), m);
            }
            ROLLOUTS.lock().insert(h.id.clone(), p.clone());
        }
        let meta_of = |h: &Held| h.rollout.as_ref().and_then(|p| metas.get(p));
        loaded.retain(|h| !meta_of(h).is_some_and(|m| m.1));
        let mut resumed = vec![];
        if let (Some(process), Some(first)) = (process, loaded.first()) {
            if log.is_none() {
                log = Log::open(&first.home).await;
            }
            if let Some(l) = log.as_mut() {
                resumed = l.resumes(process).await;
            }
        }
        let ids: Vec<String> = loaded.iter().map(|h| h.id.clone()).collect();
        let current = link.update(&ids, &resumed).filter(|id| loaded.iter().find(|h| h.id == *id).and_then(meta_of).is_none_or(|m| history::in_folder(&folder, &m.0)));
        linked |= current.is_some();
        if linked || tick >= GIVE_UP {
            transcript::show_session(&info.id, current.as_deref());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "01a00000-0000-7000-8000-00000000000a";
    const B: &str = "01a00000-0000-7000-8000-00000000000b";

    fn line(payload: Value) -> String {
        json!({ "timestamp": "2026-10-01T10:00:00Z", "type": "response_item", "payload": payload }).to_string()
    }

    fn read(payload: Value) -> Option<Value> {
        entry(line(payload).as_bytes())
    }

    fn block(e: &Value) -> &Value {
        &e["message"]["content"][0]
    }

    #[test]
    fn messages_as_transcript_entries() {
        let said = read(json!({ "type": "message", "role": "user", "content": [{ "type": "input_text", "text": "<image name=[Image #1]>" }, { "type": "input_image", "image_url": "data:" }, { "type": "input_text", "text": "</image>" }, { "type": "input_text", "text": "Fix the total" }] })).unwrap();
        assert_eq!((said["type"].as_str(), said["isPlain"].as_bool()), (Some("user"), Some(true)));
        assert_eq!(said["message"]["content"], json!([{ "type": "image" }, { "type": "text", "text": "Fix the total" }]));
        let answer = read(json!({ "type": "message", "id": "msg_1", "role": "assistant", "content": [{ "type": "output_text", "text": "Fixed." }] })).unwrap();
        assert_eq!((answer["type"].as_str(), answer["message"]["id"].as_str(), block(&answer)["text"].as_str()), (Some("assistant"), Some("msg_1"), Some("Fixed.")));
        for hidden in [
            json!({ "type": "message", "role": "developer", "content": [{ "type": "input_text", "text": "rules" }] }),
            json!({ "type": "message", "role": "user", "content": [{ "type": "input_text", "text": "<environment_context>x" }] }),
            json!({ "type": "reasoning", "summary": [], "encrypted_content": "x" }),
        ] {
            assert_eq!(read(hidden.clone()), None, "{hidden}");
        }
        let thought = read(json!({ "type": "reasoning", "id": "rs_1", "summary": [{ "type": "summary_text", "text": "Look first" }] })).unwrap();
        assert_eq!(block(&thought)["thinking"], "Look first");
        assert_eq!(entry(br#"{"type":"event_msg","payload":{"type":"token_count"}}"#), None);
        assert_eq!(entry(br#"{"type":"compacted","payload":{}}"#).unwrap()["isCompactSummary"], true);
        assert_eq!(entry(b"{\"type\":\"response_item\",\"payl"), None, "a line not written out yet");
    }

    #[test]
    fn tool_calls_and_their_results() {
        let exec = |script: &str| read(json!({ "type": "custom_tool_call", "name": "exec", "call_id": "call_1", "input": script })).unwrap();
        let run = exec(r#"text(await tools.exec_command({cmd:"echo \"hi\" > a.txt",justification:"May I write?"}))"#);
        assert_eq!((block(&run)["name"].as_str(), block(&run)["id"].as_str()), (Some("Bash"), Some("call_1")));
        assert_eq!(block(&run)["input"], json!({ "command": "echo \"hi\" > a.txt", "description": "May I write?" }));
        let patch = exec("text(await tools.apply_patch(`*** Begin Patch\n*** Add File: note.txt\n+hi\n*** End Patch`))");
        assert_eq!(block(&patch)["input"], json!({ "file_path": "note.txt", "content": "hi" }));
        // two calls, or none it knows: the script as it is
        for script in ["await tools.exec_command({cmd:\"a\"}); await tools.exec_command({cmd:\"b\"})", "text(ALL_TOOLS)"] {
            assert_eq!(block(&exec(script))["input"], json!({ "code": script }), "{script}");
        }
        let shell = read(json!({ "type": "function_call", "name": "shell", "call_id": "c2", "arguments": "{\"command\":[\"bash\",\"-lc\",\"ls\"]}" })).unwrap();
        assert_eq!(block(&shell)["input"]["command"], "ls");
        let plan = read(json!({ "type": "function_call", "name": "update_plan", "call_id": "c3", "arguments": "{\"plan\":[{\"step\":\"Read\",\"status\":\"completed\"}]}" })).unwrap();
        assert_eq!((block(&plan)["name"].as_str(), block(&plan)["input"]["todos"][0]["content"].as_str()), (Some("TodoWrite"), Some("Read")));

        let back = |out: Value| {
            let e = read(json!({ "type": "custom_tool_call_output", "call_id": "call_1", "output": out })).unwrap();
            assert_eq!((e["type"].as_str(), block(&e)["tool_use_id"].as_str()), (Some("user"), Some("call_1")));
            (block(&e)["content"].as_str().unwrap().to_string(), block(&e)["is_error"] == true)
        };
        let header = json!({ "type": "input_text", "text": "Script completed\nWall time 0.0 seconds\nOutput:\n" });
        assert_eq!(back(json!([header, { "type": "input_text", "text": "{\"exit_code\":0,\"output\":\"done\"}" }])), ("done".into(), false));
        assert_eq!(back(json!([header, { "type": "input_text", "text": "{\"exit_code\":1,\"output\":\"no\"}" }])), ("no".into(), true));
        assert_eq!(back(json!("aborted by user after 26.6s")), ("aborted by user after 26.6s".into(), true));
        assert_eq!(back(json!({ "output": "x", "success": false })), ("x".into(), true));
        assert_eq!(back(json!("Plan updated")), ("Plan updated".into(), false));
    }

    #[test]
    fn the_sessions_a_process_has_open() {
        let home = Path::new("/h/.codex");
        let lock = home.join(format!("thread-writer-locks/{A}.lock"));
        let rollout = home.join(format!("sessions/2026/10/01/rollout-2026-10-01T10-00-00-{A}.jsonl"));
        let files = [lock.clone(), PathBuf::from("/h/.codex/logs_2.sqlite"), rollout.clone(), PathBuf::from("/h/.codex/tmp/x/.lock"), PathBuf::from(format!("/other/{B}.lock"))];
        assert_eq!(held(&files), [Held { id: A.into(), home: home.into(), rollout: Some(rollout) }]);
        assert_eq!(held(&[lock])[0].rollout, None, "before the first message");
    }

    #[test]
    fn the_session_on_screen() {
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let resume = |request: &str, id: &str| vec![(request.to_string(), id.to_string())];
        let mut l = Link::default();
        assert_eq!(l.update(&[], &[]), None);
        assert_eq!(l.update(&ids(&[A]), &[]).as_deref(), Some(A));
        // `/new`: the old one stays loaded
        assert_eq!(l.update(&ids(&[A, B]), &[]).as_deref(), Some(B));
        // back to the old one, still loaded
        assert_eq!(l.update(&ids(&[A, B]), &resume("14", A)).as_deref(), Some(A));
        assert_eq!(l.update(&ids(&[A, B]), &resume("14", A)).as_deref(), Some(A), "the same request");
        // the one left behind is unloaded after a while
        assert_eq!(l.update(&ids(&[A]), &[]).as_deref(), Some(A));
        assert_eq!(l.update(&ids(&[A, B]), &[]).as_deref(), Some(B), "loaded again");
        // several at the first look, and nothing says which
        let mut late = Link::default();
        assert_eq!(late.update(&ids(&[A, B]), &[]), None);
        assert_eq!(late.update(&ids(&[A, B]), &[]), None);
        assert_eq!(late.update(&ids(&[B]), &[]).as_deref(), Some(B), "one left");
    }

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A rollout of the folder `cwd`.
    fn rollout(home: &Path, id: &str, cwd: &str, source: &str) -> PathBuf {
        let path = home.join(format!("sessions/2026/10/01/rollout-2026-10-01T10-00-00-{id}.jsonl"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let meta = json!({ "type": "session_meta", "payload": { "id": id, "cwd": cwd, "thread_source": source } });
        let said = line(json!({ "type": "message", "role": "user", "content": [{ "type": "input_text", "text": "Hi" }] }));
        std::fs::write(&path, format!("{meta}\n{said}\n")).unwrap();
        path
    }

    #[tokio::test]
    async fn pages_of_a_session_of_the_folder_only() {
        let d = Dir(std::env::temp_dir().join(format!("devcat-codex-{}", uuid::Uuid::new_v4())));
        let (id, helper) = (uuid::Uuid::new_v4().to_string(), uuid::Uuid::new_v4().to_string());
        let path = rollout(&d.0, &id, "/w/app", "user");
        rollout(&d.0, &helper, "/w/app", "subagent");
        let homes = vec![d.0.clone()];
        let page = |cwd: &str, id: &str, from| page_in(homes.clone(), cwd.into(), id.into(), from);
        let Page { total, entries, mark, .. } = page("/w/app", &id, 0).await.unwrap();
        assert_eq!((total, entries.len()), (1, 1));
        let more = line(json!({ "type": "message", "role": "assistant", "content": [{ "type": "output_text", "text": "Hello" }] }));
        std::io::Write::write_all(&mut std::fs::OpenOptions::new().append(true).open(path).unwrap(), format!("{more}\n").as_bytes()).unwrap();
        let Page { total, entries, from_mark, .. } = page("/w/app", &id, 1).await.unwrap();
        assert_eq!((total, block(&entries[0])["text"].as_str()), (2, Some("Hello")));
        assert_eq!(from_mark, mark, "what was read is still the log's start");
        for (cwd, id) in [("/w/other", id.as_str()), ("/w/app", helper.as_str()), ("/w/app", B)] {
            assert!(page(cwd, id, 0).await.unwrap_err().to_string().contains("not found"), "{cwd} {id}");
        }
    }

    /// A rewind leaves the file as it is and goes on in another, which names how much of it counts.
    #[tokio::test]
    async fn a_rewound_thread_is_its_newest_file_and_what_that_goes_on_from() {
        let d = Dir(std::env::temp_dir().join(format!("devcat-codex-rewind-{}", uuid::Uuid::new_v4())));
        let [id, second, third, fourth] = std::array::from_fn(|_| uuid::Uuid::new_v4().to_string());
        let said = |t: &str| format!("{}\n", line(json!({ "type": "message", "role": "user", "content": [{ "type": "input_text", "text": t }] })));
        let dir = d.0.join("sessions/2026/10/01");
        std::fs::create_dir_all(&dir).unwrap();
        let meta = |base: Option<(&str, u64)>| {
            let mut p = json!({ "id": id, "cwd": "/w/app", "thread_source": "user" });
            if let Some((of, end)) = base {
                p["history_base"] = json!({ "thread_id": of, "end_byte_offset": end });
            }
            format!("{}\n", json!({ "type": "session_meta", "payload": p }))
        };
        let write = |name: String, text: String| {
            let path = dir.join(format!("rollout-2026-10-01T{name}.jsonl"));
            std::fs::write(&path, text).unwrap();
            path
        };
        let page = |from| page_in(vec![d.0.clone()], "/w/app".into(), id.clone(), from);
        let texts = |p: &Page| p.entries.iter().map(|e| block(e)["text"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let kept = meta(None) + &said("say hello");
        let first = write(format!("10-00-00-{id}"), kept.clone() + &said("delete the table") + &said("deleted it"));
        let had = page(0).await.unwrap();
        assert_eq!(texts(&had), ["say hello", "delete the table", "deleted it"]);
        let one = page(1).await.unwrap().from_mark;

        // back to the second message, and two new ones
        let segment = meta(Some((&id, kept.len() as u64)));
        let text = segment.clone() + &said("rename the table");
        let newer = write(format!("10-05-00-{id}_{second}"), text.clone() + &said("renamed it") + &said("bye"));
        // (the terminal's `codex` holds the new file: what its follower does)
        ROLLOUTS.lock().insert(id.clone(), newer.clone());
        let now = page(3).await.unwrap();
        assert_eq!((now.total, texts(&now)), (4, vec!["bye".to_string()]));
        assert_ne!(now.from_mark, had.mark, "what the phone has is not the log's start any more");
        assert_eq!(texts(&page(0).await.unwrap()), ["say hello", "rename the table", "renamed it", "bye"]);
        // the part that stayed is still where it was, and what's new after it is added as before
        assert_eq!(page(1).await.unwrap().from_mark, one);
        let two = page(2).await.unwrap().from_mark;
        assert_eq!(page(4).await.unwrap().from_mark, now.mark);
        assert_eq!(page(usize::MAX).await.unwrap().mark, now.mark);

        // a second rewind, into the file of the first one
        let at = text.len() as u64;
        ROLLOUTS.lock().remove(&id);
        write(format!("10-09-00-{id}_{third}"), meta(Some((&second, at))) + &said("drop it"));
        let again = page(0).await.unwrap();
        assert_eq!(texts(&again), ["say hello", "rename the table", "drop it"], "found by the files' names");
        assert_eq!(page(2).await.unwrap().from_mark, two);
        assert_ne!(page(4).await.unwrap().from_mark, now.mark);

        // to before the first message: no base
        ROLLOUTS.lock().remove(&id);
        let last = write(format!("10-12-00-{id}_{fourth}"), meta(None) + &said("start over"));
        assert_eq!(texts(&page(0).await.unwrap()), ["start over"]);

        // what a process holds after it: one thread, its newest file
        let lock = d.0.join(format!("thread-writer-locks/{id}.lock"));
        assert_eq!(held(&[lock, last.clone(), first]), [Held { id: id.clone(), home: d.0.clone(), rollout: Some(last) }]);
    }

    #[tokio::test]
    async fn resume_rows_of_the_process_from_its_log() {
        use sqlx::ConnectOptions;
        let d = Dir(std::env::temp_dir().join(format!("devcat-codex-log-{}", uuid::Uuid::new_v4())));
        std::fs::create_dir_all(&d.0).unwrap();
        let mut w = sqlx::sqlite::SqliteConnectOptions::new().filename(d.0.join("logs_2.sqlite")).create_if_missing(true).connect().await.unwrap();
        sqlx::query("CREATE TABLE logs (id INTEGER PRIMARY KEY AUTOINCREMENT, feedback_log_body TEXT, thread_id TEXT, process_uuid TEXT)").execute(&mut w).await.unwrap();
        let add = |process: &'static str, thread: Option<&'static str>, body: &'static str| sqlx::query("INSERT INTO logs (process_uuid, thread_id, feedback_log_body) VALUES (?1, ?2, ?3)").bind(process).bind(thread).bind(body);
        let resume = r#"app_server.request{rpc.method="thread/resume" rpc.request_id=14 x=1}: loaded"#;
        add("pid:7:u", Some(A), resume).execute(&mut w).await.unwrap();
        let mut log = Log::open(&d.0).await.unwrap();
        assert!(log.resumes(7).await.is_empty(), "from the end on");
        add("pid:7:u", None, resume).execute(&mut w).await.unwrap();
        add("pid:77:u", Some(A), resume).execute(&mut w).await.unwrap();
        add("pid:7:u", Some(A), "app_server.request{rpc.method=\"thread/start\"}").execute(&mut w).await.unwrap();
        add("pid:7:u", Some(B), resume).execute(&mut w).await.unwrap();
        assert_eq!(log.resumes(7).await, [("14".to_string(), B.to_string())]);
        assert!(log.resumes(7).await.is_empty(), "once");
        // the next look starts after every row of this one, not after the last that was a resume
        for _ in 0..3 {
            add("pid:7:u", Some(A), "something else").execute(&mut w).await.unwrap();
        }
        assert!(log.resumes(7).await.is_empty());
        assert_eq!(log.after, 8);
    }

    /// A real `codex` in a terminal of DevCat's: its status, its session and its chat. It uses the
    /// signed-in user's quota and adds sessions to their history:
    /// `DEVCAT_CODEX_DIR=<folder> cargo test --lib real_codex -- --ignored --nocapture`.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn real_codex_in_a_terminal() {
        use crate::ai::transcript::real::{keep_screen, send, show, watch};
        let dir = std::fs::canonicalize(std::env::var("DEVCAT_CODEX_DIR").expect("set DEVCAT_CODEX_DIR")).unwrap().to_string_lossy().into_owned();
        // for this run only: the folder is trusted, no update question, none of the user's MCP servers
        let trust = format!("projects={{\"{dir}\"={{trust_level=\"trusted\"}}}}");
        let args = ["-c", "check_for_update_on_startup=false", "-c", &trust, "-c", "mcp_servers.devcat.enabled=false", "-c", "model_reasoning_effort=\"low\"", "-a", "on-request", "-s", "read-only"];
        let sink: crate::events::Sink = std::sync::Arc::new(|_, _| {});
        let id = pty::open(sink, &dir, Some("codex".into()), args.map(String::from).to_vec(), vec![], 90, 40, "desktop").await.unwrap();
        assert_eq!(pty::info(&id).unwrap().agent_kind.as_deref(), Some("codex"));
        watch(&id, "it starts", |status, session| status == "idle" && session.is_some()).await;
        tokio::time::sleep(Duration::from_secs(4)).await;
        send(&id, "Run exactly this shell command: echo hi > devcat-check.txt", 300).await;
        watch(&id, "it asks before the command", |status, _| status == "waiting").await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        keep_screen(&id, "codex-approval.raw");
        pty::pty_write(id.clone(), "1".into()).await.unwrap();
        watch(&id, "the turn ends", |status, session| status == "idle" && session.is_some()).await;
        let first = pty::info(&id).unwrap().session.unwrap();
        let entries = show("codex", &dir, &first).await;
        assert!(entries.iter().any(|e| e["message"]["content"].to_string().contains("\"tool_result\"")));
        // `/new`: another session
        send(&id, "/new", 300).await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        pty::pty_write(id.clone(), "\r".into()).await.unwrap();
        watch(&id, "it follows /new", |_, session| session.is_some_and(|s| s != first)).await;
        let second = pty::info(&id).unwrap().session.unwrap();
        tokio::time::sleep(Duration::from_secs(3)).await;
        send(&id, "Reply with the single word: ok", 300).await;
        watch(&id, "the second turn", |status, _| status == "working").await;
        watch(&id, "it ends", |status, _| status == "idle").await;
        show("codex", &dir, &second).await;
        // back to the first, which is still loaded: only Codex's log says so
        send(&id, "/resume", 300).await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        pty::pty_write(id.clone(), "\x1b[B".into()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        keep_screen(&id, "codex-resume.raw");
        pty::pty_write(id.clone(), "\r".into()).await.unwrap();
        watch(&id, "it follows /resume", |_, session| session == Some(first.as_str())).await;
        pty::pty_close(id.clone()).await.unwrap();
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(crate::notify::hooks::get(&id).is_none());
        println!("sessions of this run: {first} {second}");
    }
}
