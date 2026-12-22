//! The MCP activity log: every tool call an agent makes through `devcat mcp` (`mcp_server.rs`),
//! with the agent, the connection, what it ran, whether it worked and how long it took. Refused
//! writes are logged too. Each `devcat mcp` process appends to `<data>/mcp-audit.jsonl` (private
//! to the user), and the app shows it under Sync MCP → Activity. Nothing leaves this computer.
//!
//! A full log becomes `mcp-audit.old.jsonl` (in place of the one before) and a new one starts: a
//! rename, whatever its size. Rewriting it instead read and wrote megabytes in the middle of a call,
//! and dropped what another agent's `devcat mcp` appended meanwhile. An entry is written before its
//! call is answered (one short append), not by a background writer: an agent that ends right after
//! the answer would take entries still waiting with it.
use crate::error::{AppError, AppResult};
use once_cell::sync::OnceCell;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Most entries read at once.
const KEEP: usize = 2000;
/// The log starts over at this size (so the two files together stay under 2 MB, thousands of entries).
const ROTATE: u64 = 1_000_000;
/// Longest statement / error kept in an entry.
const MAX_DETAIL: usize = 500;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    /// Unix ms.
    pub at: i64,
    /// The agent, as `devcat mcp` names it (`claude-code`, `codex`, …).
    pub client: String,
    pub tool: String,
    /// The connection the call named, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// What it ran (the query, the object, the memory), shortened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The DevCat project of the agent's folder, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub ok: bool,
    /// Why it failed (or was refused), shortened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub ms: u64,
}

static DIR: OnceCell<PathBuf> = OnceCell::new();

pub fn init(data_dir: PathBuf) {
    let _ = DIR.set(data_dir);
}

fn path() -> Option<PathBuf> {
    DIR.get().map(|d| d.join("mcp-audit.jsonl"))
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// The first `MAX_DETAIL` characters of `s`, on one line; `None` when empty.
pub fn short(s: &str) -> Option<String> {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.is_empty() {
        return None;
    }
    Some(if s.chars().count() > MAX_DETAIL { format!("{}…", s.chars().take(MAX_DETAIL).collect::<String>()) } else { s })
}

/// The log before the current one.
fn old(path: &Path) -> PathBuf {
    path.with_file_name("mcp-audit.old.jsonl")
}

fn append_to(path: &Path) -> std::io::Result<File> {
    let mut opts = std::fs::OpenOptions::new();
    // read too: Windows refuses to lock a file opened only to append (the lock file, `lock`)
    opts.read(true).append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
}

/// Held (until dropped) by the process that moves the files, and shared by one that reads both.
fn lock(path: &Path, only_me: bool) -> Option<File> {
    let f = append_to(&path.with_file_name("mcp-audit.lock")).ok()?;
    if only_me { f.lock() } else { f.lock_shared() }.ok()?;
    Some(f)
}

/// Append one entry (a failure to log never fails the call).
pub fn log(e: &Entry) {
    if let Some(path) = path() {
        log_to(&path, e, ROTATE);
    }
}

fn log_to(path: &Path, e: &Entry, rotate: u64) {
    let Ok(line) = serde_json::to_string(e) else { return };
    let full = {
        let Ok(mut f) = append_to(path) else { return };
        // one write per line: agents running side by side append whole lines
        let _ = f.write_all(format!("{line}\n").as_bytes());
        f.metadata().is_ok_and(|m| m.len() > rotate)
    };
    if full {
        // Several processes may see it full: the first one moves it, the others then find a new one.
        // (One that opened the file just before writes into the moved one: nothing is lost.)
        let Some(_lock) = lock(path, true) else { return };
        if std::fs::metadata(path).is_ok_and(|m| m.len() > rotate) {
            let _ = std::fs::rename(path, old(path));
        }
    }
}

/// The newest `n` entries, newest first.
pub fn tail(n: usize) -> Vec<Entry> {
    path().map(|p| tail_of(&p, n)).unwrap_or_default()
}

fn tail_of(path: &Path, n: usize) -> Vec<Entry> {
    let _lock = lock(path, false);
    let mut out = vec![];
    for p in [path, &old(path)] {
        if out.len() < n {
            let text = std::fs::read_to_string(p).unwrap_or_default();
            out.extend(text.lines().rev().filter_map(|l| serde_json::from_str::<Entry>(l).ok()).take(n - out.len()));
        }
    }
    out
}

// ---------- commands

/// The MCP activity log, newest first.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn mcp_audit(limit: Option<usize>) -> AppResult<Vec<Entry>> {
    let n = limit.unwrap_or(300).clamp(1, KEEP);
    tokio::task::spawn_blocking(move || tail(n)).await.map_err(|e| AppError::msg(e.to_string()))
}

/// Empty the MCP activity log.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn mcp_audit_clear() -> AppResult<()> {
    let path = path().ok_or_else(|| AppError::msg("DevCat isn't ready yet"))?;
    let _lock = lock(&path, true);
    for p in [old(&path), path] {
        match std::fs::remove_file(p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A fresh log folder for this test process (the log's folder is set once).
    pub(crate) fn dir() -> PathBuf {
        DIR.get_or_init(|| {
            let d = std::env::temp_dir().join(format!("devcat-mcp-audit-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&d).unwrap();
            d
        })
        .clone()
    }

    #[test]
    fn details_are_one_short_line() {
        assert_eq!(short("  select *\n  from t "), Some("select * from t".into()));
        assert_eq!(short(" \n "), None);
        let long = short(&"x".repeat(MAX_DETAIL + 10)).unwrap();
        assert_eq!(long.chars().count(), MAX_DETAIL + 1);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn entries_read_back_newest_first() {
        dir();
        let e = |tool: &str, ok: bool| Entry { at: now_ms(), client: "codex".into(), tool: tool.into(), connection: Some("shop".into()), detail: None, project: None, ok, error: None, ms: 1 };
        log(&e("audit-test-a", true));
        log(&e("audit-test-b", false));
        let mine: Vec<_> = tail(KEEP).into_iter().filter(|x| x.tool.starts_with("audit-test-")).collect();
        assert_eq!(mine.iter().map(|x| x.tool.as_str()).collect::<Vec<_>>(), ["audit-test-b", "audit-test-a"]);
        assert!(!mine[0].ok);
        // this test's lines only: other tests log calls (with details) into the same file meanwhile
        let text = std::fs::read_to_string(path().unwrap()).unwrap();
        let lines: Vec<&str> = text.lines().filter(|l| l.contains("\"audit-test-")).collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert!(lines.iter().all(|l| !l.contains("\"detail\"")), "empty fields aren't written");
    }

    fn entry(tool: String) -> Entry {
        Entry { at: 1, client: "codex".into(), tool, connection: None, detail: None, project: None, ok: true, error: None, ms: 1 }
    }

    #[test]
    fn a_full_log_starts_over_and_keeps_the_one_before() {
        let d = std::env::temp_dir().join(format!("devcat-mcp-rotate-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join("mcp-audit.jsonl");
        let line = serde_json::to_string(&entry("call-000".into())).unwrap().len() as u64 + 1;
        // full once it holds more than 10 entries
        for i in 0..25 {
            log_to(&path, &entry(format!("call-{i:03}")), line * 10);
        }
        assert!(std::fs::metadata(&path).unwrap().len() <= line * 10);
        let tools: Vec<String> = tail_of(&path, 100).into_iter().map(|e| e.tool).collect();
        assert_eq!(tools, (11..25).rev().map(|i| format!("call-{i:03}")).collect::<Vec<_>>(), "newest first, across both files, no gap");
        assert_eq!(tail_of(&path, 5).len(), 5);
        #[cfg(unix)]
        for f in ["mcp-audit.jsonl", "mcp-audit.old.jsonl"] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(d.join(f)).unwrap().permissions().mode() & 0o777, 0o600, "{f}");
        }
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn the_lock_file_can_be_locked_both_ways() {
        let d = std::env::temp_dir().join(format!("devcat-mcp-lock-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join("mcp-audit.jsonl");
        assert!(lock(&path, true).is_some());
        let shared = (lock(&path, false), lock(&path, false));
        assert!(shared.0.is_some() && shared.1.is_some());
        drop(shared);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn agents_side_by_side_lose_no_entry_when_the_log_starts_over() {
        let d = std::env::temp_dir().join(format!("devcat-mcp-race-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join("mcp-audit.jsonl");
        let line = serde_json::to_string(&entry("t0-000".into())).unwrap().len() as u64 + 1;
        // 8 × 100 entries, room for 500: it's moved exactly once, while all of them write
        std::thread::scope(|s| {
            for t in 0..8 {
                let path = &path;
                s.spawn(move || (0..100).for_each(|i| log_to(path, &entry(format!("t{t}-{i:03}")), line * 500)));
            }
        });
        let mut tools: Vec<String> = tail_of(&path, 10_000).into_iter().map(|e| e.tool).collect();
        tools.sort();
        tools.dedup();
        assert_eq!(tools.len(), 800);
        std::fs::remove_dir_all(d).unwrap();
    }
}
