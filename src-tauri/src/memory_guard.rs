//! Says so when a process of a terminal uses very much memory. A runaway child (a test that prints an
//! endless object, say) can take all the memory the computer has within a minute or two, and then
//! the whole desktop freezes, DevCat with it. The window offers to end that process; nothing is
//! ended without the user.
//!
//! Only what runs in DevCat's terminals is looked at (`claude::procs`), only while there are any.
use crate::claude::{procs, pty};
use crate::error::{AppError, AppResult};
use serde::Serialize;
use std::collections::HashMap;
use std::time::Duration;

/// The first warning about a process; the next ones each time it has doubled.
const LIMIT: u64 = 8 << 30;
const EVERY: Duration = Duration::from_secs(5);

/// A process, and since when it runs: a pid alone may be given to another one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Who {
    pid: u32,
    started: u64,
}

/// Which processes are due for a warning. `next` remembers at what size each one is due again.
fn due(next: &mut HashMap<Who, u64>, now: &[(Who, u64)], limit: u64) -> Vec<(Who, u64)> {
    next.retain(|w, _| now.iter().any(|(n, _)| n == w));
    let mut out = vec![];
    for &(who, bytes) in now {
        let at = next.entry(who).or_insert(limit);
        if bytes >= *at {
            while *at <= bytes {
                *at = at.saturating_mul(2);
            }
            out.push((who, bytes));
        }
    }
    out
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Warning {
    pty_id: String,
    /// The window whose terminal it is ("main" for a phone's: the fallback window shows it then).
    window: String,
    pid: u32,
    /// (text: past what a JavaScript number holds)
    started: String,
    /// The process's name ("node").
    name: String,
    /// The terminal's program and folder.
    program: String,
    cwd: String,
    bytes: u64,
}

/// Every terminal's processes with their memory.
fn look() -> Vec<(pty::PtyInfo, Option<String>, Who, u64)> {
    let terminals = pty::leaders();
    if terminals.is_empty() {
        return vec![];
    }
    let leaders: Vec<u32> = terminals.iter().map(|t| t.2).collect();
    let found = procs::of_sessions(&leaders);
    terminals
        .into_iter()
        .zip(found)
        .flat_map(|((info, owner, _), pids)| {
            pids.into_iter().filter_map(move |pid| {
                let (bytes, started) = procs::memory(pid)?;
                Some((info.clone(), owner.clone(), Who { pid, started }, bytes))
            })
        })
        .collect()
}

/// Watch for as long as DevCat runs (the app; `devcat serve` has no window to ask in).
pub fn start() {
    std::thread::spawn(|| {
        let mut next = HashMap::new();
        let window = crate::events::window_sink();
        loop {
            std::thread::sleep(EVERY);
            let all = look();
            let now: Vec<(Who, u64)> = all.iter().map(|a| (a.2, a.3)).collect();
            for (who, bytes) in due(&mut next, &now, LIMIT) {
                let Some((info, owner, ..)) = all.iter().find(|a| a.2 == who) else { continue };
                let w = Warning {
                    pty_id: info.id.clone(),
                    window: owner.clone().unwrap_or_else(|| "main".into()),
                    pid: who.pid,
                    started: who.started.to_string(),
                    name: procs::name(who.pid).unwrap_or_else(|| format!("process {}", who.pid)),
                    program: info.program.clone(),
                    cwd: info.cwd.clone(),
                    bytes,
                };
                if let Ok(v) = serde_json::to_value(w) {
                    window("memory-guard", v);
                }
            }
        }
    });
}

/// End the process a warning was about: only while it's still that process, in that terminal.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn memory_guard_end(pty_id: String, pid: u32, started: String) -> AppResult<()> {
    tokio::task::spawn_blocking(move || {
        let gone = || AppError::msg("That process has already ended");
        let leader = pty::leaders().into_iter().find(|t| t.0.id == pty_id).map(|t| t.2).ok_or_else(gone)?;
        let mine = procs::of_sessions(&[leader]).concat().contains(&pid);
        if !mine || procs::memory(pid).is_none_or(|(_, s)| s.to_string() != started) {
            return Err(gone());
        }
        procs::end_one(pid);
        Ok(())
    })
    .await
    .map_err(|e| AppError::msg(e.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warns_once_and_again_when_it_doubled() {
        let mut next = HashMap::new();
        let a = Who { pid: 1, started: 1 };
        let b = Who { pid: 2, started: 1 };
        assert!(due(&mut next, &[(a, 9), (b, 3)], 10).is_empty());
        assert_eq!(due(&mut next, &[(a, 12), (b, 3)], 10), [(a, 12)]);
        assert!(due(&mut next, &[(a, 19), (b, 3)], 10).is_empty(), "not every time");
        assert_eq!(due(&mut next, &[(a, 45), (b, 3)], 10), [(a, 45)]);
        assert!(due(&mut next, &[(a, 79)], 10).is_empty(), "the steps it jumped over aren't made up for");
        // the pid went to another process
        assert_eq!(due(&mut next, &[(Who { pid: 1, started: 2 }, 11)], 10).len(), 1);
        assert_eq!(next.len(), 1, "ended processes are forgotten");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn sees_a_terminals_processes_and_ends_only_that_one() {
        let sink: crate::events::Sink = std::sync::Arc::new(|_, _| {});
        let id = pty::open(sink, "/tmp", Some("sh".into()), vec!["-c".into(), "sleep 300 & sleep 301 & wait".into()], vec![], 80, 24, "desktop").await.unwrap();
        let mine = || look().into_iter().filter(|p| p.0.id == id).collect::<Vec<_>>();
        let until = std::time::Instant::now() + Duration::from_secs(10);
        while mine().len() < 3 && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        let all = mine();
        assert_eq!(all.len(), 3, "the shell and what it started");
        assert!(all.iter().all(|p| p.3 > 0 && p.2.started > 0), "{all:?}");
        let victim = all.iter().find(|p| procs::name(p.2.pid).as_deref() == Some("sleep")).unwrap().2;
        assert!(memory_guard_end(id.clone(), victim.pid, "1".into()).await.is_err(), "another process has that pid now");
        assert!(memory_guard_end("another".into(), victim.pid, victim.started.to_string()).await.is_err());
        assert!(memory_guard_end(id.clone(), std::process::id(), procs::memory(std::process::id()).unwrap().1.to_string()).await.is_err(), "never DevCat itself");
        assert_eq!(mine().len(), 3);
        memory_guard_end(id.clone(), victim.pid, victim.started.to_string()).await.unwrap();
        let left = mine();
        assert!(!left.iter().any(|p| p.2 == victim) && left.len() == 2, "{left:?}");
        pty::pty_close(id).await.unwrap();
    }

    #[test]
    fn memory_follows_what_a_process_holds() {
        let before = procs::memory(std::process::id()).unwrap().0;
        let mut v = vec![0u8; 200 << 20];
        v.iter_mut().step_by(1024).for_each(|b| *b = 1);
        let after = procs::memory(std::process::id()).unwrap().0;
        assert!(after >= before + (150 << 20), "{before} → {after}");
        assert!(v[1024] == 1);
    }
}
