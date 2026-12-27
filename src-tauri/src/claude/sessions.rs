//! Claude workspace: sessions. Reads Claude Code's own transcripts in
//! `<config>/projects/<encoded cwd>/<session id>.jsonl` (config = `$CLAUDE_CONFIG_DIR`
//! or `~/.claude`). The dir name is the cwd with every non-alphanumeric char replaced by
//! `-`; long paths get truncated + hashed and different cwds can collide, so a dir's real
//! cwd is always taken from the `cwd` field inside its files.
use super::*;
use crate::error::{AppError, AppResult};
use chrono::{DateTime, Utc};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde::de::IgnoredAny;
use serde_json::Value;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

const TITLE_MAX: usize = 160;

pub(crate) fn config_dir() -> PathBuf {
    match std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => dirs::home_dir().unwrap_or_default().join(".claude"),
    }
}

pub(crate) fn projects_root() -> PathBuf {
    config_dir().join("projects")
}

pub(crate) fn encode_cwd(cwd: &str) -> String {
    cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

fn rfc3339(t: SystemTime) -> String {
    DateTime::<Utc>::from(t).to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn read_lines(path: &Path) -> std::io::Result<impl Iterator<Item = String>> {
    let mut r = BufReader::with_capacity(256 * 1024, std::fs::File::open(path)?);
    let mut buf = Vec::new();
    Ok(std::iter::from_fn(move || {
        buf.clear();
        match r.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(String::from_utf8_lossy(&buf).into_owned()),
        }
    }))
}

fn session_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    rd.flatten().map(|e| e.path()).filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "jsonl")).collect()
}

// ---------------------------------------------------------------- project dir ↔ cwd

/// project dir → real cwd (first `cwd` field found in its files). Never changes for a dir.
static DIR_CWD: Lazy<Mutex<HashMap<PathBuf, String>>> = Lazy::new(Default::default);

#[derive(serde::Deserialize)]
struct CwdOnly {
    cwd: Option<String>,
}

/// Whether `name` is the project dir name Claude Code gives `cwd` (exact, or truncated + hashed).
fn names_dir(cwd: &str, name: &str) -> bool {
    let enc = encode_cwd(cwd);
    enc == name || (enc.len() > 100 && name.get(..100).is_some_and(|n| enc.get(..100) == Some(n)))
}

/// A session's `cwd` follows it into subfolders (`cd sub` early on, then the first `cwd` line says
/// `<root>/sub`), so a `cwd` whose encoding is the dir's own name wins over the first one found.
pub(crate) fn dir_cwd(dir: &Path) -> Option<String> {
    if let Some(c) = DIR_CWD.lock().get(dir) {
        return Some(c.clone());
    }
    let name = dir.file_name()?.to_string_lossy().into_owned();
    let mut files = session_files(dir);
    files.sort_by_key(|p| std::cmp::Reverse(p.metadata().and_then(|m| m.modified()).ok()));
    let mut first: Option<String> = None;
    let named = files.iter().take(20).find_map(|f| {
        read_lines(f).ok()?.take(200).find_map(|l| {
            if !l.contains("\"cwd\"") {
                return None;
            }
            let c = serde_json::from_str::<CwdOnly>(&l).ok()?.cwd.filter(|c| !c.is_empty())?;
            if names_dir(&c, &name) {
                return Some(c);
            }
            first.get_or_insert(c);
            None
        })
    });
    let found = named.or(first)?;
    DIR_CWD.lock().insert(dir.to_path_buf(), found.clone());
    Some(found)
}

pub(crate) fn same_path(a: &str, b: &str) -> bool {
    same_path_on(a, b, cfg!(windows), cfg!(any(windows, target_os = "macos")))
}

/// [`same_path`] with the system's rules given, so that Windows' are tested everywhere. `windows`:
/// `\` and `/` are the same (an agent may write `d:/repos` for `D:\repos`); elsewhere `\` can be
/// part of a name.
pub(crate) fn same_path_on(a: &str, b: &str, windows: bool, any_case: bool) -> bool {
    let norm = |s: &str| {
        let s = s.trim_end_matches(['/', '\\']);
        if windows { s.replace('\\', "/") } else { s.to_string() }
    };
    if any_case { norm(a).eq_ignore_ascii_case(&norm(b)) } else { norm(a) == norm(b) }
}

/// Every project dir holding sessions for `cwd` (raw and symlink-resolved spellings,
/// e.g. /tmp vs /private/tmp, plus truncated/hashed names found via file contents).
fn project_dirs_for(root: &Path, cwd: &str) -> Vec<PathBuf> {
    let mut spellings = vec![cwd.to_string()];
    if let Ok(c) = std::fs::canonicalize(cwd) {
        let c = c.to_string_lossy().trim_start_matches(r"\\?\").to_string();
        if !spellings.contains(&c) {
            spellings.push(c);
        }
    }
    let mut out: Vec<PathBuf> = Vec::new();
    let Ok(rd) = std::fs::read_dir(root) else { return out };
    let encoded: Vec<String> = spellings.iter().map(|s| encode_cwd(s)).collect();
    for e in rd.flatten() {
        let dir = e.path();
        if !dir.is_dir() {
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        // Cheap prefilter: exact name, or a name sharing a long prefix (truncated + hash).
        let maybe = spellings.iter().any(|s| names_dir(s, &name));
        if !maybe {
            continue;
        }
        match dir_cwd(&dir) {
            Some(real) if spellings.iter().any(|s| same_path(s, &real)) => out.push(dir),
            None if encoded.contains(&name) => out.push(dir),
            _ => {}
        }
    }
    out
}

// ---------------------------------------------------------------- session meta

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Line {
    #[serde(rename = "type")]
    kind: Option<String>,
    timestamp: Option<String>,
    #[serde(default)]
    is_sidechain: bool,
    #[serde(default)]
    is_meta: bool,
    git_branch: Option<String>,
    custom_title: Option<String>,
    ai_title: Option<String>,
    last_prompt: Option<String>,
    summary: Option<String>,
    #[serde(rename = "totalCostUSD")]
    total_cost_usd: Option<f64>,
    message: Option<IgnoredAny>,
}

/// Text of a user line if it's a real typed prompt (not meta / tool results / command wrappers).
pub(crate) fn prompt_text(v: &Value) -> Option<String> {
    let content = v.get("message")?.get("content")?;
    let text = match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => {
            if blocks.iter().any(|b| b.get("type").and_then(Value::as_str) == Some("tool_result")) {
                return None;
            }
            let parts: Vec<&str> = blocks
                .iter()
                .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .collect();
            if parts.is_empty() {
                if blocks.iter().any(|b| b.get("type").and_then(Value::as_str) == Some("image")) {
                    return Some("[image]".into());
                }
                return None;
            }
            parts.join("\n")
        }
        _ => return None,
    };
    let t = text.trim();
    const WRAPPERS: &[&str] = &[
        "<command-name>",
        "<command-message>",
        "<command-args>",
        "<local-command-stdout>",
        "<local-command-stderr>",
        "<local-command-caveat>",
        "<bash-input>",
        "<bash-stdout>",
        "<bash-stderr>",
        "<user-memory-input>",
        "<system-reminder>",
        "[Request interrupted",
        "Caveat: The messages below",
    ];
    if t.is_empty() || WRAPPERS.iter().any(|w| t.starts_with(w)) {
        return None;
    }
    Some(t.to_string())
}

pub(crate) fn clip(s: &str) -> String {
    let one_line = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() <= TITLE_MAX {
        return one_line;
    }
    let mut t: String = one_line.chars().take(TITLE_MAX - 1).collect();
    t.push('…');
    t
}

/// Build the metadata of one session file. None when it has no user/assistant messages.
pub(super) fn parse_meta(path: &Path) -> Option<SessionMeta> {
    let id = path.file_stem()?.to_string_lossy().into_owned();
    let md = path.metadata().ok();
    let created = md.as_ref().and_then(|m| m.created().ok()).map(rfc3339);
    let updated = md.as_ref().and_then(|m| m.modified().ok()).map(rfc3339);
    let mut meta = meta_from_lines(id, read_lines(path).ok()?, None, created, updated)?;
    meta.context_tokens = context_tokens(path);
    Some(meta)
}

// ---------------------------------------------------------------- context size

/// How far back from a transcript's end its last request is looked for.
const CONTEXT_TAIL: u64 = 4 * 1024 * 1024;

#[derive(serde::Deserialize)]
struct UsageLine {
    message: Option<UsageMessage>,
}

#[derive(serde::Deserialize)]
struct UsageMessage {
    usage: Option<Usage>,
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct Usage {
    input_tokens: u64,
    cache_read_input_tokens: u64,
    cache_creation_input_tokens: u64,
}

/// The tokens the last request among `lines` sent to the model (read new, read from the cache and
/// written to it): how much the conversation holds, which is what every further step reads again.
/// From the last assistant line of the session itself (not a sub-agent's) that counted any; None
/// when there is none.
fn context_of<S: AsRef<str>>(lines: impl DoubleEndedIterator<Item = S>) -> Option<u64> {
    lines.rev().find_map(|raw| {
        let raw = raw.as_ref();
        if !raw.contains("\"usage\"") {
            return None;
        }
        let l: Line = serde_json::from_str(raw).ok()?;
        if l.kind.as_deref() != Some("assistant") || l.is_sidechain {
            return None;
        }
        let u = serde_json::from_str::<UsageLine>(raw).ok()?.message?.usage?;
        Some(u.input_tokens + u.cache_read_input_tokens + u.cache_creation_input_tokens).filter(|n| *n > 0)
    })
}

/// [`context_of`] for a transcript file, from its last [`CONTEXT_TAIL`] bytes: a long session's file
/// runs to hundreds of megabytes, and this is asked again while the session works. A read that
/// starts inside a line gets a first piece that isn't JSON, which is passed by.
pub(super) fn context_tokens(path: &Path) -> Option<u64> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(CONTEXT_TAIL))).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    context_of(String::from_utf8_lossy(&buf).lines())
}

/// `parse_meta` over transcript lines. `count`: the number of messages when known otherwise (only
/// part of a remote transcript is read); `created` / `updated`: when the lines carry no timestamps.
fn meta_from_lines(
    id: String,
    lines: impl Iterator<Item = String>,
    count: Option<usize>,
    created: Option<String>,
    updated: Option<String>,
) -> Option<SessionMeta> {
    let (mut first_ts, mut last_ts) = (None::<String>, None::<String>);
    let (mut custom_title, mut ai_title, mut summary, mut last_prompt_line) = (None::<String>, None, None, None);
    let (mut first_prompt, mut last_prompt) = (None::<String>, None::<String>);
    let (mut count_read, mut branch, mut cost) = (0usize, None, None);
    for raw in lines {
        let Ok(l) = serde_json::from_str::<Line>(&raw) else { continue };
        if let Some(ts) = l.timestamp.filter(|t| !t.is_empty()) {
            if first_ts.is_none() {
                first_ts = Some(ts.clone());
            }
            last_ts = Some(ts);
        }
        match l.kind.as_deref() {
            Some(k @ ("user" | "assistant")) if !l.is_sidechain && l.message.is_some() => {
                count_read += 1;
                if let Some(b) = l.git_branch.filter(|b| !b.is_empty() && b != "HEAD") {
                    branch = Some(b);
                }
                // Only user lines that might be prompts get a full parse (tool results are big).
                if k == "user" && !l.is_meta && !raw.contains("\"tool_result\"") {
                    if let Some(t) = serde_json::from_str::<Value>(&raw).ok().as_ref().and_then(prompt_text) {
                        if first_prompt.is_none() {
                            first_prompt = Some(t.clone());
                        }
                        last_prompt = Some(t);
                    }
                }
            }
            // a name given with /rename (or in DevCat); an empty one goes back to Claude's own title
            Some("custom-title") => custom_title = l.custom_title.map(|t| t.trim().to_string()).or(custom_title),
            Some("ai-title") => ai_title = l.ai_title.filter(|t| !t.trim().is_empty()).or(ai_title),
            Some("summary") => summary = l.summary.filter(|t| !t.trim().is_empty()).or(summary),
            Some("last-prompt") => last_prompt_line = l.last_prompt.filter(|t| !t.trim().is_empty()).or(last_prompt_line),
            Some("cost-state") => cost = l.total_cost_usd.or(cost),
            _ => {}
        }
    }
    let count = count.unwrap_or(count_read);
    if count == 0 {
        return None;
    }
    let created = first_ts.or(created);
    let updated = last_ts.or(updated);
    let title = custom_title
        .filter(|t| !t.is_empty())
        .or(ai_title)
        .or(summary)
        .or_else(|| first_prompt.clone())
        .map(|t| clip(&t))
        .unwrap_or_else(|| "Untitled session".into());
    Some(SessionMeta {
        cut: false,
        id,
        title,
        first_prompt: first_prompt.map(|t| clip(&t)),
        last_prompt: last_prompt_line.or(last_prompt).map(|t| clip(&t)),
        created_at: created,
        updated_at: updated,
        message_count: count,
        git_branch: branch,
        cost_usd: cost,
        // from the file's end (`parse_meta`); a host's transcript is read in part
        context_tokens: None,
    })
}

type CacheKey = (Option<SystemTime>, u64);
/// path → (mtime, size) → parsed meta (None = empty session).
static META_CACHE: Lazy<Mutex<HashMap<PathBuf, (CacheKey, Option<SessionMeta>)>>> = Lazy::new(Default::default);

fn cached_meta(path: &Path) -> Option<SessionMeta> {
    let md = path.metadata().ok()?;
    let key = (md.modified().ok(), md.len());
    if let Some((k, m)) = META_CACHE.lock().get(path) {
        if *k == key {
            return m.clone();
        }
    }
    let m = parse_meta(path);
    META_CACHE.lock().insert(path.to_path_buf(), (key, m.clone()));
    m
}

fn sessions_in(root: &Path, cwd: &str) -> Vec<SessionMeta> {
    let mut out: Vec<SessionMeta> =
        project_dirs_for(root, cwd).iter().flat_map(|d| session_files(d)).filter_map(|f| cached_meta(&f)).collect();
    out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    out.dedup_by(|a, b| a.id == b.id);
    out
}

fn projects_in(root: &Path) -> Vec<ClaudeProject> {
    let Ok(rd) = std::fs::read_dir(root) else { return Vec::new() };
    let mut by_cwd: HashMap<String, ClaudeProject> = HashMap::new();
    for e in rd.flatten() {
        let dir = e.path();
        if !dir.is_dir() {
            continue;
        }
        let files = session_files(&dir);
        if files.is_empty() {
            continue;
        }
        let Some(cwd) = dir_cwd(&dir) else { continue };
        let newest = files.iter().filter_map(|f| f.metadata().and_then(|m| m.modified()).ok()).max();
        let p = by_cwd.entry(cwd.clone()).or_insert(ClaudeProject { cwd, session_count: 0, last_active: None });
        p.session_count += files.len();
        if let Some(t) = newest.map(rfc3339) {
            if p.last_active.as_ref().is_none_or(|cur| *cur < t) {
                p.last_active = Some(t);
            }
        }
    }
    let mut v: Vec<ClaudeProject> = by_cwd.into_values().collect();
    v.sort_by(|a, b| b.last_active.cmp(&a.last_active));
    v
}

pub(crate) fn valid_session_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub(crate) fn find_session_file(root: &Path, cwd: &str, session_id: &str) -> Option<PathBuf> {
    let name = format!("{session_id}.jsonl");
    project_dirs_for(root, cwd).into_iter().map(|d| d.join(&name)).find(|p| p.is_file()).or_else(|| {
        // Session started elsewhere (e.g. moved/renamed dir): search every project.
        std::fs::read_dir(root).ok()?.flatten().map(|e| e.path().join(&name)).find(|p| p.is_file())
    })
}

/// A message the user typed while Claude worked, as the user message it is. Claude Code keeps it as an
/// attachment of the running turn, like what other agents and finished tasks tell Claude (not kept here).
fn queued_message(v: &Value) -> Option<Value> {
    let a = v.get("attachment").filter(|_| v["type"] == "attachment")?;
    if a["type"] != "queued_command" || a["origin"]["kind"] != "human" {
        return None;
    }
    let mut out = v.clone();
    let m = out.as_object_mut()?;
    m.remove("attachment");
    m.insert("type".into(), "user".into());
    m.insert("message".into(), serde_json::json!({ "role": "user", "content": a["prompt"] }));
    Some(out)
}

/// The entry a transcript line is, if the history shows it: a user/assistant/system line, or a
/// title. A sub-agent's lines (`isSidechain`) only in its own file (`own`, see `subagents.rs`).
fn kept_entry(raw: &[u8], own: bool) -> Option<Value> {
    const KEEP: &[&str] = &["user", "assistant", "system", "ai-title", "summary"];
    let v = serde_json::from_str::<Value>(&String::from_utf8_lossy(raw)).ok()?;
    let v = queued_message(&v).unwrap_or(v);
    let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
    (KEEP.contains(&kind) && (own || v.get("isSidechain").and_then(Value::as_bool) != Some(true))).then_some(v)
}

/// Raw lines needed to render history, in file order ([`kept_entry`]).
fn transcript_from(path: &Path) -> AppResult<Vec<Value>> {
    entries_of(path, false)
}

pub(super) fn entries_of(path: &Path, own: bool) -> AppResult<Vec<Value>> {
    Ok(read_lines(path)?.filter_map(|l| kept_entry(l.as_bytes(), own)).collect())
}

// ---------------------------------------------------------------- reading only what's new

/// How many transcripts' offsets are remembered ([`PageIndex`]). Sub-agents' files are among them:
/// with fewer, a phone that looks at a few agents loses the long session's offsets, and reads it
/// whole again when it goes back.
const INDEXED: usize = 8;
/// How many bytes before the end of what was read are compared, to see it's still the same file.
const CHECKED: u64 = 4096;

/// Another agent's log line as an entry of a Claude Code transcript (`ai::transcript`): at most one
/// per line, and the same one every time, or the pages wouldn't add up.
pub(crate) type LineEntry = fn(&[u8]) -> Option<Value>;

/// For a log that can go back (`agy`'s `/rewind` appends from an earlier step): the step a line is,
/// and whether a rewind goes back to such a line. One at or before an earlier step takes back that
/// step and all after it.
pub(crate) type LineStep = fn(&[u8]) -> Option<(u64, bool)>;

/// What was read of a transcript, so that a phone's poll (`claude_transcript` with `from`) reads
/// only what's new: a long session's file is hundreds of megabytes. Offsets, never entries.
#[derive(Default)]
pub(crate) struct PageIndex {
    /// A sub-agent's own file: its `isSidechain` lines are the transcript.
    pub(super) own: bool,
    /// Another agent's log, and what its lines are (else Claude Code's own, `kept_entry`).
    pub(crate) lines_as: Option<LineEntry>,
    /// The log is the file only up to here (a rewound Codex thread goes on in another one).
    pub(crate) upto: Option<u64>,
    /// Another agent's log that can go back.
    pub(crate) step_of: Option<LineStep>,
    /// With `step_of`: the step of each kept entry, and the last step the log came to.
    steps: Vec<u64>,
    high: Option<u64>,
    /// The file it is: device, inode, when it was made.
    file: (u64, u64, Option<SystemTime>),
    /// Its size and time when last read.
    size: u64,
    modified: Option<SystemTime>,
    /// Read up to here: the end of the last complete line.
    end: u64,
    /// The bytes just before `end`: a file written anew in place has others there.
    tail: Vec<u8>,
    /// Where each kept entry's line starts.
    starts: Vec<u64>,
}

/// The transcripts read last, newest first.
static PAGE_INDEXES: Lazy<Mutex<Vec<(PathBuf, Arc<Mutex<PageIndex>>)>>> = Lazy::new(Default::default);

pub(crate) fn page_index(path: &Path) -> Arc<Mutex<PageIndex>> {
    let mut all = PAGE_INDEXES.lock();
    let found = match all.iter().position(|(p, _)| p == path) {
        Some(n) => all.remove(n),
        None => (path.to_path_buf(), Default::default()),
    };
    let index = found.1.clone();
    all.insert(0, found);
    all.truncate(INDEXED);
    index
}

fn file_id(md: &std::fs::Metadata) -> (u64, u64, Option<SystemTime>) {
    #[cfg(unix)]
    let (dev, ino) = {
        use std::os::unix::fs::MetadataExt;
        (md.dev(), md.ino())
    };
    #[cfg(not(unix))]
    let (dev, ino) = (0, 0);
    (dev, ino, md.created().ok())
}

/// Call `with` for each line of `file` from `at` up to `to`, the newline included.
fn lines_between(file: &mut File, at: u64, to: u64, mut with: impl FnMut(&[u8])) -> std::io::Result<()> {
    file.seek(SeekFrom::Start(at))?;
    let mut r = BufReader::with_capacity(256 * 1024, file.take(to.saturating_sub(at)));
    let mut buf = Vec::new();
    loop {
        buf.clear();
        if r.read_until(b'\n', &mut buf)? == 0 {
            return Ok(());
        }
        with(&buf);
    }
}

/// The entry one line of a transcript is ([`PageIndex::lines_as`]).
fn entry_of(raw: &[u8], own: bool, lines_as: Option<LineEntry>) -> Option<Value> {
    match lines_as {
        Some(f) => f(raw),
        None => kept_entry(raw, own),
    }
}

impl PageIndex {
    fn bytes_before_end(&self, file: &mut File) -> std::io::Result<Vec<u8>> {
        let mut tail = vec![0; self.end.min(CHECKED) as usize];
        file.seek(SeekFrom::Start(self.end - tail.len() as u64))?;
        file.read_exact(&mut tail)?;
        Ok(tail)
    }

    /// Whether `file` is still the one read before, only longer (or not touched at all).
    fn still_reads(&self, file: &mut File, md: &std::fs::Metadata) -> std::io::Result<bool> {
        if self.file != file_id(md) || md.len() < self.size || (md.len() == self.size && md.modified().ok() != self.modified) || self.upto.is_some_and(|u| u < self.end) {
            return Ok(false);
        }
        Ok(self.bytes_before_end(file)? == self.tail)
    }

    /// The number of kept entries in `file` and those after the first `from`, reading what's new
    /// and, of what was read before, only the entries asked for. None: they aren't where they were.
    fn read(&mut self, file: &mut File, md: &std::fs::Metadata, from: usize) -> std::io::Result<Option<(usize, Vec<Value>)>> {
        let len = self.upto.map_or(md.len(), |u| u.min(md.len()));
        if let Some(step_of) = self.step_of {
            return self.read_steps(file, md, len, from, step_of);
        }
        let mut entries = Vec::new();
        let (own, known, lines_as) = (self.own, self.starts.len(), self.lines_as);
        if from < known {
            lines_between(file, self.starts[from], self.end, |l| entries.extend(entry_of(l, own, lines_as)))?;
            if entries.len() != known - from {
                return Ok(None);
            }
        }
        // a last line without its newline counts while it reads as an entry, but is read again
        let mut unended = 0;
        let at = self.end;
        lines_between(file, at, len, |l| {
            let whole = l.ends_with(b"\n");
            if let Some(v) = entry_of(l, own, lines_as) {
                if self.starts.len() >= from {
                    entries.push(v);
                }
                if whole {
                    self.starts.push(self.end);
                } else {
                    unended = 1;
                }
            }
            if whole {
                self.end += l.len() as u64;
            }
        })?;
        self.tail = self.bytes_before_end(file)?;
        (self.file, self.size, self.modified) = (file_id(md), md.len(), md.modified().ok());
        Ok(Some((self.starts.len() + unended, entries)))
    }

    /// [`Self::read`] for a log that can go back. What's new is looked at first, since it may take
    /// back entries read before; a line counts once it's whole.
    fn read_steps(&mut self, file: &mut File, md: &std::fs::Metadata, len: u64, from: usize, step_of: LineStep) -> std::io::Result<Option<(usize, Vec<Value>)>> {
        let (own, lines_as) = (self.own, self.lines_as);
        let at = self.end;
        lines_between(file, at, len, |l| {
            if !l.ends_with(b"\n") {
                return;
            }
            let step = step_of(l);
            if let Some((step, rewinds)) = step {
                if rewinds && self.high.is_some_and(|h| step <= h) {
                    let kept = self.steps.iter().position(|s| *s >= step).unwrap_or(self.steps.len());
                    self.steps.truncate(kept);
                    self.starts.truncate(kept);
                    self.high = Some(step);
                } else {
                    self.high = self.high.max(Some(step));
                }
            }
            if entry_of(l, own, lines_as).is_some() {
                self.starts.push(self.end);
                self.steps.push(step.map(|s| s.0).or(self.high).unwrap_or(0));
            }
            self.end += l.len() as u64;
        })?;
        let mut entries = Vec::new();
        if let Some(&first) = self.starts.get(from) {
            // (lines a rewind took back lie between the kept ones)
            let (mut next, mut at) = (from, first);
            lines_between(file, first, self.end, |l| {
                if self.starts.get(next) == Some(&at) {
                    entries.extend(entry_of(l, own, lines_as));
                    next += 1;
                }
                at += l.len() as u64;
            })?;
            if entries.len() != self.starts.len() - from {
                return Ok(None);
            }
        }
        self.tail = self.bytes_before_end(file)?;
        (self.file, self.size, self.modified) = (file_id(md), md.len(), md.modified().ok());
        Ok(Some((self.starts.len(), entries)))
    }

    /// What the `n`th entry of the last page is: where its line starts in the file, and the line.
    /// A log that was rewound or written anew has another one there. Empty for `n` = 0; None when
    /// it can't be told.
    pub(crate) fn identity(&self, path: &Path, n: usize) -> std::io::Result<Option<Vec<u8>>> {
        let Some(i) = n.checked_sub(1) else { return Ok(Some(vec![])) };
        // the last line without its newline counts too
        let Some(at) = self.starts.get(i).copied().or_else(|| (i == self.starts.len()).then_some(self.end)) else { return Ok(None) };
        let mut file = File::open(path)?;
        file.seek(SeekFrom::Start(at))?;
        let mut what = at.to_le_bytes().to_vec();
        BufReader::new(file).read_until(b'\n', &mut what)?;
        if what.last() == Some(&b'\n') {
            what.pop();
        }
        Ok(Some(what))
    }

    /// Nothing read yet, of the same kind of log.
    fn anew(&self) -> Self {
        Self { own: self.own, lines_as: self.lines_as, upto: self.upto, step_of: self.step_of, ..Self::default() }
    }

    /// [`transcript_from`]'s number of entries and those after the first `from`. When the file may
    /// not be the one read before, it's read anew.
    pub(crate) fn page(&mut self, path: &Path, from: usize) -> AppResult<(usize, Vec<Value>)> {
        let (own, lines_as) = (self.own, self.lines_as);
        let mut file = File::open(path)?;
        let md = file.metadata()?;
        if !self.still_reads(&mut file, &md).unwrap_or(false) {
            *self = self.anew();
        }
        let read = self.read(&mut file, &md, from);
        // nor is half a read kept
        if !matches!(read, Ok(Some(_))) {
            *self = self.anew();
        }
        if let Some(page) = read? {
            return Ok(page);
        }
        // a log that can go back has no whole read but this one
        if self.step_of.is_some() || self.upto.is_some() {
            let md = file.metadata()?;
            return self.read(&mut file, &md, from)?.ok_or_else(|| AppError::msg("The log changed while it was read"));
        }
        let all: Vec<Value> = match lines_as {
            Some(f) => read_lines(path)?.filter_map(|l| f(l.as_bytes())).collect(),
            None => entries_of(path, own)?,
        };
        Ok((all.len(), all.into_iter().skip(from).collect()))
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> AppResult<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| AppError::msg(e.to_string()))
}

#[cfg_attr(feature = "gui", tauri::command)]
pub async fn claude_projects() -> AppResult<Vec<ClaudeProject>> {
    blocking(|| projects_in(&projects_root())).await
}

#[cfg_attr(feature = "gui", tauri::command)]
pub async fn claude_sessions(cwd: String) -> AppResult<Vec<SessionMeta>> {
    if let Some(t) = super::remote::Target::parse(&cwd) {
        return remote_sessions(&t).await;
    }
    blocking(move || sessions_in(&projects_root(), &cwd)).await
}

/// A folder's transcripts on a host: file name → ("mtime size", meta; None = not a session here).
type RemoteFiles = HashMap<String, (String, Option<SessionMeta>)>;
/// Sessions read from hosts, per (host, folder).
static REMOTE_META: Lazy<Mutex<HashMap<(String, String), RemoteFiles>>> = Lazy::new(Default::default);

/// The sessions of a folder on an SSH host, from the host's own Claude Code
/// (`~/.claude/projects` there). Files read before come back only when they changed.
async fn remote_sessions(t: &super::remote::Target) -> AppResult<Vec<SessionMeta>> {
    let key = (format!("{}:{}", t.dest, t.port.unwrap_or(0)), t.path.clone());
    let known: Vec<String> = REMOTE_META.lock().get(&key).map(|m| m.iter().map(|(n, (v, _))| format!("{n} {v}")).collect()).unwrap_or_default();
    let (dirs, files) = super::remote::claude_transcripts(t, &known).await?;
    let mut spellings = dirs;
    spellings.push(t.path.clone());
    let mut cache = REMOTE_META.lock();
    let old = cache.remove(&key).unwrap_or_default();
    let mut now = RemoteFiles::new();
    for f in files {
        let meta = match f.count {
            None => match old.get(&f.name) {
                Some((v, m)) if *v == f.version => m.clone(),
                _ => continue, // the host thought we had it: read again next time
            },
            Some(count) => remote_meta(&f, count, &spellings),
        };
        now.insert(f.name, (f.version, meta));
    }
    let mut out: Vec<SessionMeta> = now.values().filter_map(|(_, m)| m.clone()).collect();
    cache.insert(key, now);
    out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    out.dedup_by(|a, b| a.id == b.id);
    Ok(out)
}

/// One remote transcript's meta; None when it isn't a session or belongs to another folder whose
/// name encodes the same (`/a-b` and `/a/b`).
fn remote_meta(f: &super::remote::Transcript, count: usize, spellings: &[String]) -> Option<SessionMeta> {
    let id = f.name.strip_suffix(".jsonl")?.to_string();
    let cwd = f.lines.iter().filter(|l| l.contains("\"cwd\"")).find_map(|l| serde_json::from_str::<CwdOnly>(l).ok()?.cwd.filter(|c| !c.is_empty()));
    if cwd.is_some_and(|c| !spellings.iter().any(|s| same_path(s, &c))) {
        return None;
    }
    meta_from_lines(id, f.lines.iter().cloned(), Some(count), None, f.mtime.clone())
}

pub(crate) fn local_only(cwd: &str, what: &str) -> AppResult<()> {
    if super::remote::Target::parse(cwd).is_some() {
        return Err(AppError::msg(format!("{what} isn't available for sessions on an SSH host yet")));
    }
    Ok(())
}

/// Read the transcript of a session of the folder `cwd` with `read`, off the async threads.
pub(super) async fn read_transcript<T: Send + 'static>(cwd: String, session_id: String, read: impl FnOnce(&Path) -> AppResult<T> + Send + 'static) -> AppResult<T> {
    local_only(&cwd, "Reading the transcript")?;
    if !valid_session_id(&session_id) {
        return Err(AppError::msg(format!("Invalid session id: {session_id}")));
    }
    blocking(move || {
        let path = find_session_file(&projects_root(), &cwd, &session_id)
            .ok_or_else(|| AppError::msg(format!("Session {session_id} not found")))?;
        read(&path)
    })
    .await?
}

/// Transcript lines of a session (only user/assistant/system/result-like entries, raw JSON).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn claude_transcript(cwd: String, session_id: String) -> AppResult<Vec<Value>> {
    read_transcript(cwd, session_id, transcript_from).await
}

/// [`claude_transcript`]'s number of entries and those after the first `from`, for a phone that
/// follows a session: what was read before isn't read again (two asking at once take turns).
pub(crate) async fn claude_transcript_after(cwd: String, session_id: String, from: usize) -> AppResult<(usize, Vec<Value>)> {
    read_transcript(cwd, session_id, move |path| page_index(path).lock().page(path, from)).await
}

/// The transcript a tab's Claude is on now: the folder's newest one written since the tab started
/// it (`since`; it may have moved on with /clear or /resume) that no other tab is on (`exclude`),
/// else the one it was started with. By the files' times only, so it costs nothing to ask often.
fn current_transcript(root: &Path, cwd: &str, session_id: Option<&str>, since: Option<SystemTime>, exclude: &[String]) -> Option<PathBuf> {
    let newest = since.and_then(|since| {
        project_dirs_for(root, cwd)
            .iter()
            .flat_map(|d| session_files(d))
            .filter(|p| p.file_stem().is_some_and(|id| !exclude.iter().any(|x| *x == id.to_string_lossy())))
            .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
            .filter(|(at, _)| *at >= since)
            .max_by_key(|(at, _)| *at)
            .map(|(_, p)| p)
    });
    newest.or_else(|| session_id.filter(|id| valid_session_id(id)).and_then(|id| find_session_file(root, cwd, id)))
}

/// How much the context of a tab's session holds now, in tokens (the tab's chip): of
/// [`current_transcript`] for the tab's session, launch time (`since_ms`, Unix milliseconds) and
/// the other tabs' sessions. None when it isn't known: nothing sent yet, or a folder on an SSH host.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn claude_context(cwd: String, session_id: Option<String>, since_ms: Option<u64>, exclude: Option<Vec<String>>) -> AppResult<Option<u64>> {
    if super::remote::Target::parse(&cwd).is_some() {
        return Ok(None);
    }
    blocking(move || {
        let since = since_ms.map(|ms| SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(ms));
        current_transcript(&projects_root(), &cwd, session_id.as_deref(), since, &exclude.unwrap_or_default()).and_then(|p| context_tokens(&p))
    })
    .await
}

/// Name a session as Claude Code's `/rename` does: a `custom-title` line at the end of its
/// transcript (the last one wins, and a running Claude Code takes it from there) plus the
/// `<session id>/custom-title.json` beside it that `claude --resume` reads. An empty name goes back
/// to Claude's own title. Returns the title the list shows now.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn claude_rename(cwd: String, session_id: String, title: String) -> AppResult<String> {
    local_only(&cwd, "Renaming")?;
    if !valid_session_id(&session_id) {
        return Err(AppError::msg(format!("Invalid session id: {session_id}")));
    }
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    blocking(move || {
        let path = find_session_file(&projects_root(), &cwd, &session_id)
            .ok_or_else(|| AppError::msg(format!("Session {session_id} not found")))?;
        rename_in(&path, &session_id, &title)?;
        Ok(parse_meta(&path).map(|m| m.title).unwrap_or(title))
    })
    .await?
}

fn rename_in(path: &Path, session_id: &str, title: &str) -> AppResult<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().read(true).append(true).open(path)?;
    // a last line cut short (Claude Code stopped mid-write) must not swallow this one
    let len = f.metadata()?.len();
    let mut last = [b'\n'];
    if len > 0 {
        f.seek(SeekFrom::Start(len - 1))?;
        f.read_exact(&mut last)?;
    }
    let entry = serde_json::json!({ "type": "custom-title", "customTitle": title, "sessionId": session_id });
    let line = format!("{}{entry}\n", if last[0] == b'\n' { "" } else { "\n" });
    f.write_all(line.as_bytes())?;

    let dir = path.with_file_name(session_id);
    let sidecar = dir.join("custom-title.json");
    if title.is_empty() {
        return match std::fs::remove_file(&sidecar) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        };
    }
    std::fs::create_dir_all(&dir)?;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(&sidecar)?.write_all(serde_json::json!({ "customTitle": title }).to_string().as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn folders_compare_by_the_systems_rules() {
        let windows = |a, b| same_path_on(a, b, true, true);
        assert!(windows(r"D:\repos", "d:/repos") && windows(r"D:\repos\app\", "D:/repos/app") && windows(r"D:\", "d:/"));
        assert!(!windows(r"D:\repos", "d:/repos/app") && !windows(r"D:\repos", "c:/repos"));
        // elsewhere `\` is a character like any other
        assert!(!same_path_on(r"/w/a\b", "/w/a/b", false, true) && !same_path_on(r"/w/a\b", "/w/a/b", false, false));
        assert!(same_path_on("/W/app/", "/w/app", false, true) && !same_path_on("/W/app", "/w/app", false, false));
    }

    fn temp_root() -> PathBuf {
        let d = std::env::temp_dir().join(format!("devcat-sessions-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn write_jsonl(path: &Path, lines: &[Value]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut f = std::fs::File::create(path).unwrap();
        for l in lines {
            writeln!(f, "{l}").unwrap();
        }
    }

    fn user(cwd: &str, ts: &str, content: Value) -> Value {
        serde_json::json!({"type":"user","cwd":cwd,"timestamp":ts,"isSidechain":false,"gitBranch":"main",
            "message":{"role":"user","content":content}})
    }

    fn assistant(cwd: &str, ts: &str) -> Value {
        serde_json::json!({"type":"assistant","cwd":cwd,"timestamp":ts,"isSidechain":false,"gitBranch":"feat/x",
            "message":{"role":"assistant","content":[{"type":"text","text":"ok"}]}})
    }

    #[test]
    fn context_is_what_the_last_request_sent() {
        let root = temp_root();
        let path = root.join("s.jsonl");
        let sent = |new: u64, read: u64, written: u64, side: bool| {
            serde_json::json!({"type":"assistant","isSidechain":side,"message":{"role":"assistant","content":[],
                "usage":{"input_tokens":new,"cache_read_input_tokens":read,"cache_creation_input_tokens":written,"output_tokens":9}}})
        };
        let prompt = user("/x", "2026-02-01T00:00:00.000Z", Value::String("hi".into()));
        write_jsonl(
            &path,
            &[
                prompt.clone(),
                sent(10, 1_000, 200, false),
                sent(3, 250_000, 4_000, false),
                // not the session's own request, and lines that count nothing
                sent(1, 5, 5, true),
                serde_json::json!({"type":"assistant","message":{"role":"assistant","content":[],"usage":{"input_tokens":0}}}),
                serde_json::json!({"type":"cost-state","totalCostUSD":1.0}),
            ],
        );
        assert_eq!(context_tokens(&path), Some(254_003));
        assert_eq!(parse_meta(&path).unwrap().context_tokens, Some(254_003));
        write_jsonl(&path, &[prompt]);
        assert_eq!(context_tokens(&path), None, "nothing sent yet");
        assert_eq!(context_tokens(&root.join("gone.jsonl")), None);
        // a long transcript: only its end is read, and the read starts inside the big line
        let big = serde_json::json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t","content":"x".repeat(CONTEXT_TAIL as usize + 100_000)}]}});
        write_jsonl(&path, &[sent(1, 1, 1, false), big.clone(), sent(2, 2, 2, false)]);
        assert_eq!(context_tokens(&path), Some(6));
        write_jsonl(&path, &[sent(1, 1, 1, false), big]);
        assert_eq!(context_tokens(&path), None, "the last request is further back than the end that is read");
        // a read that starts inside a line
        let lines = [r#"cache_read_input_tokens":7,"usage":1}}}"#.to_string(), sent(1, 2, 3, false).to_string()];
        assert_eq!(context_of(lines.iter()), Some(6));
        assert_eq!(context_of(lines[..1].iter()), None);
    }

    #[test]
    fn a_tabs_transcript_follows_clear_but_not_another_tab() {
        let config = temp_root();
        let folder = temp_root();
        let cwd = std::fs::canonicalize(&folder).unwrap().to_string_lossy().into_owned();
        let dir = config.join("projects").join(encode_cwd(&cwd));
        let line = [user(&cwd, "2026-02-01T00:00:00.000Z", Value::String("hi".into()))];
        let at = |name: &str, secs: u64| {
            let p = dir.join(format!("{name}.jsonl"));
            write_jsonl(&p, &line);
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs)).unwrap();
            p
        };
        let (started, cleared, other) = (at("started", 1_000), at("cleared", 2_000), at("other-tab", 3_000));
        let root = config.join("projects");
        let launch = Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_500));
        let pick = |since, exclude: &[&str]| current_transcript(&root, &cwd, Some("started"), since, &exclude.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(pick(launch, &["other-tab"]), Some(cleared), "the one it moved on to, not another tab's");
        assert_eq!(pick(launch, &[]), Some(other));
        assert_eq!(pick(launch, &["other-tab", "cleared"]), Some(started.clone()), "nothing newer of its own: the one it started with");
        assert_eq!(pick(None, &[]), Some(started));
        assert_eq!(current_transcript(&root, &cwd, Some("../x"), None, &[]), None);
        assert_eq!(current_transcript(&root, &cwd, None, None, &[]), None);
    }

    /// A host's sessions (read in part over SSH) match the same files read whole here.
    #[cfg(unix)]
    #[test]
    fn remote_matches_local() {
        let config = temp_root();
        let folder = temp_root();
        let cwd = std::fs::canonicalize(&folder).unwrap().to_string_lossy().into_owned();
        let dir = config.join("projects").join(encode_cwd(&cwd));
        // big: read as head + title lines + tail; the custom title sits in the middle
        let mut big = vec![
            serde_json::json!({"type":"file-history-snapshot","messageId":"m"}),
            user(&cwd, "2026-02-01T00:00:00.000Z", Value::String("Start the migration".into())),
            serde_json::json!({"type":"ai-title","aiTitle":"Early title"}),
        ];
        let filler = "x".repeat(4000);
        for i in 0..200 {
            big.push(assistant(&cwd, &format!("2026-02-01T00:{:02}:{:02}.000Z", i / 60, i % 60)));
            big.push(serde_json::json!({"type":"user","cwd":cwd,"timestamp":"2026-02-01T01:00:00.000Z","isSidechain":false,
                "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t","content":filler}]}}));
            if i == 100 {
                big.push(serde_json::json!({"type":"custom-title","customTitle":"Migration work"}));
                big.push(serde_json::json!({"type":"assistant","isSidechain":true,"message":{"role":"assistant","content":[]}}));
            }
        }
        big.push(user(&cwd, "2026-02-02T09:00:00.000Z", Value::String("ship it".into())));
        big.push(serde_json::json!({"type":"cost-state","totalCostUSD":3.5}));
        write_jsonl(&dir.join("big.jsonl"), &big);
        write_jsonl(&dir.join("small.jsonl"), &[user(&cwd, "2026-02-03T00:00:00.000Z", Value::String("hello".into())), assistant(&cwd, "2026-02-03T00:00:01.000Z")]);
        // same encoded name, another folder: left out
        write_jsonl(&dir.join("other.jsonl"), &[user("/elsewhere", "2026-02-04T00:00:00.000Z", Value::String("not here".into()))]);
        assert!(std::fs::metadata(dir.join("big.jsonl")).unwrap().len() > 393_216);

        let (dirs, files) = super::super::remote::transcripts_here(&cwd, &encode_cwd(&cwd), &[], &config);
        assert_eq!(dirs[0], cwd);
        assert_eq!(files.len(), 3);
        let big_lines = files.iter().find(|f| f.name == "big.jsonl").unwrap().lines.len();
        assert!(big_lines < big.len() / 2, "big file read in part ({big_lines} lines)");
        let mut spellings = dirs.clone();
        spellings.push(cwd.clone());
        for f in &files {
            let remote = remote_meta(f, f.count.unwrap(), &spellings);
            let local = parse_meta(&dir.join(&f.name));
            if f.name == "other.jsonl" {
                assert!(remote.is_none());
                continue;
            }
            let (r, l) = (remote.unwrap(), local.unwrap());
            assert_eq!((&r.id, &r.title, &r.first_prompt, &r.last_prompt), (&l.id, &l.title, &l.first_prompt, &l.last_prompt));
            assert_eq!((r.message_count, &r.git_branch, r.cost_usd), (l.message_count, &l.git_branch, l.cost_usd));
            assert_eq!((&r.created_at, &r.updated_at), (&l.created_at, &l.updated_at));
        }
        let r = remote_meta(files.iter().find(|f| f.name == "big.jsonl").unwrap(), 401, &spellings).unwrap();
        assert_eq!(r.title, "Migration work");

        // unchanged files come back without their lines
        let known: Vec<String> = files.iter().map(|f| format!("{} {}", f.name, f.version)).collect();
        let (_, again) = super::super::remote::transcripts_here(&cwd, "", &known, &config);
        assert_eq!(again.len(), 3);
        assert!(again.iter().all(|f| f.count.is_none() && f.lines.is_empty()));
        let _ = std::fs::remove_dir_all(&config);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn encodes_cwd() {
        assert_eq!(encode_cwd("/Users/a/Projects/Interopera/.pr-worktrees/x_y"), "-Users-a-Projects-Interopera--pr-worktrees-x-y");
        assert_eq!(encode_cwd(r"C:\Users\a b"), "C--Users-a-b");
    }

    #[test]
    fn meta_extraction() {
        let root = temp_root();
        let cwd = "/work/proj";
        let f = root.join(encode_cwd(cwd)).join("s1.jsonl");
        write_jsonl(
            &f,
            &[
                serde_json::json!({"type":"queue-operation","timestamp":"2026-01-01T00:00:00.000Z"}),
                user(cwd, "2026-01-01T00:00:01.000Z", Value::String("<local-command-caveat>Caveat</local-command-caveat>".into())),
                serde_json::json!({"type":"user","isMeta":true,"timestamp":"2026-01-01T00:00:01.500Z","message":{"role":"user","content":"meta stuff"}}),
                user(cwd, "2026-01-01T00:00:02.000Z", Value::String("<command-name>/effort</command-name>".into())),
                user(cwd, "2026-01-01T00:00:03.000Z", serde_json::json!([{"type":"text","text":"  Fix the\n login bug  "}])),
                assistant(cwd, "2026-01-01T00:00:04.000Z"),
                user(cwd, "2026-01-01T00:00:05.000Z", serde_json::json!([{"type":"tool_result","tool_use_id":"t","content":"x"}])),
                serde_json::json!({"type":"assistant","isSidechain":true,"timestamp":"2026-01-01T00:00:06.000Z","message":{"role":"assistant","content":[]}}),
                user(cwd, "2026-01-01T00:00:07.000Z", Value::String("and add tests".into())),
                serde_json::json!({"type":"cost-state","totalCostUSD":0.5}),
                serde_json::json!({"type":"cost-state","totalCostUSD":1.25}),
                Value::String("garbage".into()),
            ],
        );
        std::fs::OpenOptions::new().append(true).open(&f).unwrap().write_all(b"{not json\n").unwrap();
        let m = parse_meta(&f).unwrap();
        assert_eq!(m.id, "s1");
        assert_eq!(m.title, "Fix the login bug");
        assert_eq!(m.first_prompt.as_deref(), Some("Fix the login bug"));
        assert_eq!(m.last_prompt.as_deref(), Some("and add tests"));
        assert_eq!(m.message_count, 7); // every non-sidechain user/assistant line
        assert_eq!(m.created_at.as_deref(), Some("2026-01-01T00:00:00.000Z"));
        assert_eq!(m.updated_at.as_deref(), Some("2026-01-01T00:00:07.000Z"));
        assert_eq!(m.git_branch.as_deref(), Some("main"));
        assert_eq!(m.cost_usd, Some(1.25));

        // ai-title and last-prompt lines win
        let mut lines: Vec<Value> = vec![user(cwd, "2026-01-02T00:00:00.000Z", Value::String("first".into()))];
        lines.push(serde_json::json!({"type":"ai-title","aiTitle":"Old title"}));
        lines.push(serde_json::json!({"type":"ai-title","aiTitle":"Login bug fix"}));
        lines.push(serde_json::json!({"type":"last-prompt","lastPrompt":"latest"}));
        let f2 = root.join(encode_cwd(cwd)).join("s2.jsonl");
        write_jsonl(&f2, &lines);
        let m2 = parse_meta(&f2).unwrap();
        assert_eq!(m2.title, "Login bug fix");
        assert_eq!(m2.last_prompt.as_deref(), Some("latest"));
        assert_eq!(m2.cost_usd, None);

        // a name (Claude Code's /rename, or DevCat's) beats the ai-title; an empty one undoes it
        std::fs::OpenOptions::new().append(true).open(&f2).unwrap().write_all(b"{\"type\":\"user\",\"cut sh").unwrap();
        rename_in(&f2, "s2", "Checkout \"staging\"").unwrap();
        assert_eq!(parse_meta(&f2).unwrap().title, "Checkout \"staging\"");
        let tail = std::fs::read_to_string(&f2).unwrap();
        assert!(tail.ends_with("\n{\"type\":\"custom-title\",\"customTitle\":\"Checkout \\\"staging\\\"\",\"sessionId\":\"s2\"}\n"), "{tail}");
        let sidecar = root.join(encode_cwd(cwd)).join("s2").join("custom-title.json");
        assert_eq!(std::fs::read_to_string(&sidecar).unwrap(), "{\"customTitle\":\"Checkout \\\"staging\\\"\"}");
        rename_in(&f2, "s2", "").unwrap();
        assert_eq!(parse_meta(&f2).unwrap().title, "Login bug fix");
        assert!(!sidecar.exists());

        // only non-message lines → skipped
        let f3 = root.join(encode_cwd(cwd)).join("s3.jsonl");
        write_jsonl(&f3, &[serde_json::json!({"type":"queue-operation","timestamp":"2026-01-03T00:00:00.000Z"})]);
        assert!(parse_meta(&f3).is_none());

        let list = sessions_in(&root, cwd);
        assert_eq!(list.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), vec!["s2", "s1"]);

        let t = transcript_from(&f).unwrap();
        assert_eq!(t.len(), 7);
        assert!(t.iter().all(|v| v["isSidechain"] != true));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn messages_typed_while_claude_works_are_in_the_transcript() {
        let root = temp_root();
        let f = root.join("p").join("q.jsonl");
        let queued = |kind: &str, text: &str| {
            serde_json::json!({ "type": "attachment", "uuid": text, "isSidechain": false,
                "attachment": { "type": "queued_command", "commandMode": "prompt", "origin": { "kind": kind }, "prompt": text } })
        };
        write_jsonl(
            &f,
            &[
                user("/p", "2026-01-01T00:00:00.000Z", Value::String("first".into())),
                queued("human", "also this"),
                queued("peer", "from an agent"),
                queued("task-notification", "a task ended"),
                serde_json::json!({ "type": "attachment", "attachment": { "type": "todo" } }),
            ],
        );
        let t = transcript_from(&f).unwrap();
        assert_eq!(t.iter().map(|v| v["message"]["content"].as_str().unwrap()).collect::<Vec<_>>(), ["first", "also this"]);
        assert_eq!((&t[1]["type"], &t[1]["uuid"], t[1].get("attachment")), (&Value::from("user"), &Value::from("also this"), None));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// What a phone gets with each `from` must be what the whole read gives from there.
    fn same_as_whole(index: &mut PageIndex, path: &Path) {
        let all = transcript_from(path).unwrap();
        let n = all.len();
        // from the end first (a poll), then older entries (Show earlier), then past the end
        for from in [n, n.saturating_sub(1), n / 2, 1, 0, n + 1, n + 500, 9_007_199_254_740_991] {
            let (total, entries) = index.page(path, from).unwrap();
            assert_eq!(total, n, "total, from {from}");
            assert_eq!(entries, all[from.min(n)..], "entries, from {from}");
        }
    }

    fn said(text: &str) -> String {
        format!("{}\n", serde_json::json!({"type":"user","message":{"role":"user","content":text}}))
    }

    fn append(path: &Path, text: &str) {
        std::fs::OpenOptions::new().append(true).open(path).unwrap().write_all(text.as_bytes()).unwrap();
    }

    /// Kept lines, and between them the ones that aren't entries of the history.
    fn mixed(n: usize, tag: &str) -> String {
        (0..n)
            .map(|i| {
                let other = serde_json::json!([
                    {"type":"file-history-snapshot"},
                    {"type":"user","isSidechain":true,"message":{"content":"helper"}},
                    {"type":"attachment","attachment":{"type":"queued_command","origin":{"kind":"human"},"prompt":format!("{tag} queued {i}")}},
                ])[i % 3]
                    .to_string();
                format!("{}not json\n\n{other}\n", said(&format!("{tag} {i}")))
            })
            .collect()
    }

    #[test]
    fn a_poll_reads_what_was_added() {
        let root = temp_root();
        let f = root.join("s.jsonl");
        std::fs::write(&f, "").unwrap();
        let mut index = PageIndex::default();
        same_as_whole(&mut index, &f);
        for round in 0..4 {
            append(&f, &mixed(7, &format!("round {round}")));
            // a poll first, as a phone does: everything after what it had
            let had = index.starts.len();
            let (total, entries) = index.page(&f, had).unwrap();
            assert_eq!(entries, transcript_from(&f).unwrap()[had..]);
            assert_eq!(total, had + entries.len());
            assert_eq!(index.end, std::fs::metadata(&f).unwrap().len(), "read to the end");
            same_as_whole(&mut index, &f);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_line_being_written_is_read_once_it_is_whole() {
        let root = temp_root();
        let f = root.join("s.jsonl");
        std::fs::write(&f, mixed(5, "a")).unwrap();
        let mut index = PageIndex::default();
        same_as_whole(&mut index, &f);
        let whole = index.end;
        let line = said("written in two parts");
        append(&f, &line[..20]);
        same_as_whole(&mut index, &f);
        assert_eq!(index.end, whole, "half a line isn't passed");
        // all of it but its newline: an entry already, as for the whole read
        append(&f, &line[20..line.len() - 1]);
        same_as_whole(&mut index, &f);
        assert_eq!(index.end, whole);
        append(&f, "\n");
        same_as_whole(&mut index, &f);
        assert_eq!(index.end, whole + line.len() as u64);
        append(&f, &said("after it"));
        same_as_whole(&mut index, &f);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_transcript_written_anew_is_read_anew() {
        let root = temp_root();
        let f = root.join("s.jsonl");
        std::fs::write(&f, mixed(40, "old")).unwrap();
        let mut index = PageIndex::default();
        same_as_whole(&mut index, &f);
        // shorter
        std::fs::write(&f, mixed(3, "short")).unwrap();
        same_as_whole(&mut index, &f);
        // another file in its place, longer
        let other = root.join("other");
        std::fs::write(&other, mixed(60, "replaced")).unwrap();
        std::fs::rename(&other, &f).unwrap();
        same_as_whole(&mut index, &f);
        // written over in place (the same file), longer
        std::fs::write(&f, mixed(90, "over")).unwrap();
        same_as_whole(&mut index, &f);
        // written over in place at the same size: only its time tells
        let text = std::fs::read_to_string(&f).unwrap().replacen("\"over 0\"", "\"OVER 0\"", 1);
        let at = std::fs::metadata(&f).unwrap().modified().unwrap();
        std::fs::write(&f, &text).unwrap();
        File::options().write(true).open(&f).unwrap().set_modified(at + std::time::Duration::from_secs(1)).unwrap();
        same_as_whole(&mut index, &f);
        // entries that moved while the end stayed: found out when they're read again
        let text = std::fs::read_to_string(&f).unwrap().replacen("\"type\":\"user\"", "\"type\":\"none\"", 1);
        std::fs::write(&f, text + &said("one more")).unwrap();
        let all = transcript_from(&f).unwrap();
        assert_eq!(index.page(&f, 0).unwrap(), (all.len(), all));
        same_as_whole(&mut index, &f);
        // gone, then there again
        std::fs::remove_file(&f).unwrap();
        assert!(index.page(&f, 0).is_err());
        std::fs::write(&f, mixed(2, "back")).unwrap();
        same_as_whole(&mut index, &f);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn polls_at_once_and_of_many_sessions_stay_right() {
        let root = temp_root();
        let files: Vec<PathBuf> = (0..INDEXED + 3).map(|i| root.join(format!("s{i}.jsonl"))).collect();
        for (i, f) in files.iter().enumerate() {
            std::fs::write(f, mixed(i + 1, "s")).unwrap();
        }
        for f in files.iter().chain(files.iter()) {
            let all = transcript_from(f).unwrap();
            assert_eq!(page_index(f).lock().page(f, 1).unwrap(), (all.len(), all[1..].to_vec()));
            assert!(PAGE_INDEXES.lock().len() <= INDEXED);
        }
        // one session, asked while it's written
        let f = &files[0];
        std::thread::scope(|s| {
            s.spawn(|| (0..200).for_each(|i| append(f, &said(&format!("n{i}")))));
            for _ in 0..4 {
                s.spawn(|| {
                    let mut had: Vec<Value> = Vec::new();
                    while had.len() < 1 + 200 {
                        let (total, entries) = page_index(f).lock().page(f, had.len()).unwrap();
                        had.extend(entries);
                        assert_eq!(had.len(), total);
                        assert_eq!(had[..], transcript_from(f).unwrap()[..total]);
                    }
                });
            }
        });
        let _ = std::fs::remove_dir_all(&root);
    }

    /// `cargo test --lib a_long_transcripts_poll -- --ignored --nocapture`: the time of a first read
    /// and of a poll on a 300 MB transcript.
    #[test]
    #[ignore]
    fn a_long_transcripts_poll() {
        let root = temp_root();
        let f = root.join("s.jsonl");
        let mut w = std::io::BufWriter::new(File::create(&f).unwrap());
        let text = "A line of an answer about the checkout flow. ".repeat(12);
        let output = "output of a command ".repeat(400);
        let (mut bytes, mut i) = (0u64, 0);
        while bytes < 300 * 1024 * 1024 {
            let answer = serde_json::json!({"type":"assistant","uuid":i,"message":{"role":"assistant","content":[{"type":"text","text":text}]}}).to_string();
            let result = serde_json::json!({"type":"user","uuid":i,"toolUseResult":{"stdout":output},"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t","content":""}]}}).to_string();
            writeln!(w, "{answer}\n{result}").unwrap();
            bytes += (answer.len() + result.len() + 2) as u64;
            i += 2;
        }
        w.flush().unwrap();
        let mut index = PageIndex::default();
        let time = |what: &str, index: &mut PageIndex, from: usize| {
            let t = std::time::Instant::now();
            let (total, entries) = index.page(&f, from).unwrap();
            println!("{what}: {:?} ({} of {total} entries)", t.elapsed(), entries.len());
            total
        };
        println!("{} MB, {i} entries", bytes >> 20);
        let total = time("first read, count only", &mut index, usize::MAX);
        time("last page", &mut index, total - 300);
        append(&f, &said("new"));
        time("poll after one new line", &mut index, total);
        time("poll with nothing new", &mut index, total + 1);
        let t = std::time::Instant::now();
        let all = transcript_from(&f).unwrap().len();
        println!("the whole read, as each poll was before: {:?} ({all} entries)", t.elapsed());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn long_or_hashed_dirs_match_by_content() {
        let root = temp_root();
        let cwd = format!("/very/long/{}", "segment/".repeat(30));
        let cwd = cwd.trim_end_matches('/');
        let enc = encode_cwd(cwd);
        let hashed = format!("{}-abc123", &enc[..200]);
        write_jsonl(&root.join(&hashed).join("h1.jsonl"), &[user(cwd, "2026-01-01T00:00:00.000Z", Value::String("hi".into()))]);
        // A colliding dir for a different cwd must not match.
        let other = format!("{cwd}-x");
        write_jsonl(
            &root.join(format!("{}-zzz", &enc[..200])).join("h2.jsonl"),
            &[user(&other, "2026-01-01T00:00:00.000Z", Value::String("hi".into()))],
        );
        let list = sessions_in(&root, cwd);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "h1");
        assert!(find_session_file(&root, cwd, "h2").is_some(), "falls back to a global search");

        let projects = projects_in(&root);
        assert_eq!(projects.len(), 2);
        assert!(projects.iter().any(|p| p.cwd == cwd && p.session_count == 1));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn newest_session_in_a_subfolder_keeps_the_dir() {
        // The newest transcript's first `cwd` is a subfolder (it `cd`'d early): the dir is still the root's.
        let root = temp_root();
        let cwd = "/work/mono";
        let dir = root.join(encode_cwd(cwd));
        write_jsonl(&dir.join("old.jsonl"), &[user(cwd, "2026-01-01T00:00:00.000Z", Value::String("hi".into()))]);
        std::thread::sleep(std::time::Duration::from_millis(20));
        write_jsonl(&dir.join("new.jsonl"), &[user("/work/mono/backend", "2026-01-02T00:00:00.000Z", Value::String("go".into()))]);
        let list = sessions_in(&root, cwd);
        assert_eq!(list.len(), 2);
        assert!(projects_in(&root).iter().any(|p| p.cwd == cwd && p.session_count == 2));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn session_id_validation() {
        assert!(valid_session_id("7315f7d9-b9d5-4211-bd01-69132d379722"));
        assert!(!valid_session_id("../etc/passwd"));
        assert!(!valid_session_id(""));
    }

    /// Smoke test against the real ~/.claude (read-only); prints timings.
    #[test]
    #[ignore]
    fn real_projects_dir() {
        let t = std::time::Instant::now();
        let projects = projects_in(&projects_root());
        println!("{} projects in {:?}", projects.len(), t.elapsed());
        for p in projects.iter().take(3) {
            let t = std::time::Instant::now();
            let s = sessions_in(&projects_root(), &p.cwd);
            println!("{} → {} sessions in {:?}; first: {:?}", p.cwd, s.len(), t.elapsed(), s.first().map(|m| &m.title));
            let t = std::time::Instant::now();
            let _ = sessions_in(&projects_root(), &p.cwd);
            println!("  cached: {:?}", t.elapsed());
        }
    }
}
