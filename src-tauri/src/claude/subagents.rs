//! A session's sub-agents (the Agent / Task tool), for DevCat Mobile: view only. Claude Code keeps
//! them beside the transcript, in `<project>/<session>/subagents/`: `agent-<id>.jsonl`, a transcript
//! of its own (every line `isSidechain`), and `agent-<id>.meta.json`. Other versions may lack the
//! folder, the meta file or any field of it.
//!
//! The list is polled, so it reads only the meta files, the files' times, each transcript's first
//! lines (once) and, for an agent not marked finished, its end (again only when it grew).
use super::sessions::{page_index, read_transcript, valid_session_id};
use crate::error::{AppError, AppResult};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// How many of a session's agents a list holds: the ones written last.
const LISTED: usize = 200;
/// A meta file is a few hundred bytes: a bigger one isn't read.
const META_MAX: u64 = 64 * 1024;
/// How much of a transcript's start is read for when it began and what it was asked, and in how
/// many lines: the first may be another kind of entry (`fork-context-ref`).
const HEAD: u64 = 1024 * 1024;
const HEAD_LINES: usize = 10;
/// How much of a transcript's end is looked at for "interrupted".
const TAIL: u64 = 64 * 1024;
/// The characters of a prompt a phone gets.
const PROMPT_MAX: usize = 20_000;
/// Files remembered in [`STARTED`] and [`INTERRUPTED`].
const REMEMBERED: usize = 4096;

/// One sub-agent, without its contents.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubAgent {
    pub id: String,
    pub agent_type: Option<String>,
    pub description: Option<String>,
    pub model: Option<String>,
    /// The tool call that started it, in the session or in the agent that did.
    pub tool_use_id: Option<String>,
    /// Claude Code marked it finished (it takes the mark back when it runs the agent again).
    pub finished: bool,
    /// It was stopped or interrupted, not finished.
    pub stopped: bool,
    /// Unix milliseconds: its first entry, and its file's last write.
    pub started_ms: Option<u64>,
    pub written_ms: Option<u64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubAgents {
    /// The computer's clock, for the times above (the phone's may differ).
    pub now_ms: u64,
    /// All of the session's agents; `agents` holds at most [`LISTED`] of them.
    pub total: usize,
    pub agents: Vec<SubAgent>,
}

/// What [`claude_subagent_transcript`] gives: `prompt` only when asked for.
pub(crate) struct AgentPage {
    pub total: usize,
    pub entries: Vec<Value>,
    pub prompt: Option<String>,
}

fn millis(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// `<project>/<session>/subagents` of the session file `<project>/<session>.jsonl`, only if it is
/// there itself (no link on the way out of the project's folder).
fn agents_dir(session_file: &Path) -> Option<PathBuf> {
    let want = std::fs::canonicalize(session_file.parent()?).ok()?.join(session_file.file_stem()?).join("subagents");
    (std::fs::canonicalize(&want).ok()? == want && want.is_dir()).then_some(want)
}

/// The file `name` in `dir`, if it is a plain file that really is in there.
fn inside(dir: &Path, name: &str) -> Option<PathBuf> {
    let p = std::fs::canonicalize(dir.join(name)).ok()?;
    (p.parent() == Some(dir) && p.is_file()).then_some(p)
}

/// The entries of a transcript's first [`HEAD_LINES`] lines, within [`HEAD`] bytes of it: a line that
/// is cut there, or isn't whole yet, is passed by.
fn head_entries(path: &Path) -> impl Iterator<Item = Value> {
    File::open(path)
        .into_iter()
        .flat_map(|f| BufReader::new(f.take(HEAD)).split(b'\n').take(HEAD_LINES).map_while(Result::ok))
        .filter_map(|line| serde_json::from_str(&String::from_utf8_lossy(&line)).ok())
}

/// path → when its first entry was written (it doesn't change), or the size and time of a file that
/// didn't say: it isn't read again until those change.
static STARTED: Lazy<Mutex<HashMap<PathBuf, Result<u64, (u64, SystemTime)>>>> = Lazy::new(Default::default);

fn started(path: &Path, size: u64, modified: SystemTime) -> Option<u64> {
    match STARTED.lock().get(path) {
        Some(Ok(t)) => return Some(*t),
        Some(Err(unchanged)) if *unchanged == (size, modified) => return None,
        _ => {}
    }
    let at = head_entries(path)
        .find_map(|v| v.get("timestamp")?.as_str()?.parse::<chrono::DateTime<chrono::Utc>>().ok())
        .and_then(|at| u64::try_from(at.timestamp_millis()).ok());
    let mut all = STARTED.lock();
    if all.len() >= REMEMBERED {
        all.clear();
    }
    all.insert(path.to_path_buf(), at.ok_or((size, modified)));
    at
}

/// The text of a user entry's content.
fn user_text(entry: &Value) -> Option<String> {
    match entry.pointer("/message/content")? {
        Value::String(s) => Some(s.clone()),
        Value::Array(blocks) => {
            let parts: Vec<&str> = blocks.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect();
            (!parts.is_empty()).then(|| parts.join("\n"))
        }
        _ => None,
    }
}

/// The task the agent got: the first thing said in it, the user's.
fn prompt_of(path: &Path) -> Option<String> {
    let first = head_entries(path).find(|v| v["type"] == "assistant" || (v["type"] == "user" && v["isMeta"] != true)).filter(|v| v["type"] == "user")?;
    let text = user_text(&first)?;
    Some(match text.char_indices().nth(PROMPT_MAX) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    })
}

/// path → (size, time) → whether it ends interrupted.
static INTERRUPTED: Lazy<Mutex<HashMap<PathBuf, (u64, SystemTime, bool)>>> = Lazy::new(Default::default);

/// Whether the last thing said in the transcript is Claude Code's "[Request interrupted…": the agent
/// was stopped (TaskStop, Esc), which its meta file doesn't say.
fn ends_interrupted(path: &Path) -> Option<bool> {
    let mut f = File::open(path).ok()?;
    f.seek(SeekFrom::Start(f.metadata().ok()?.len().saturating_sub(TAIL))).ok()?;
    let mut buf = Vec::new();
    f.take(TAIL).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    // a line cut at the start of the window, or still being written, doesn't parse
    let last = text.lines().rev().filter_map(|l| serde_json::from_str::<Value>(l).ok()).find(|v| v["type"] == "assistant" || (v["type"] == "user" && v["isMeta"] != true));
    Some(last.is_some_and(|v| v["type"] == "user" && user_text(&v).is_some_and(|t| t.starts_with("[Request interrupted by user"))))
}

fn interrupted(path: &Path, size: u64, modified: SystemTime) -> bool {
    if let Some((s, m, was)) = INTERRUPTED.lock().get(path) {
        if (*s, *m) == (size, modified) {
            return *was;
        }
    }
    let is = ends_interrupted(path).unwrap_or(false);
    let mut all = INTERRUPTED.lock();
    if all.len() >= REMEMBERED {
        all.clear();
    }
    all.insert(path.to_path_buf(), (size, modified, is));
    is
}

fn meta_of(dir: &Path, id: &str) -> Value {
    let read = || {
        let path = inside(dir, &format!("agent-{id}.meta.json"))?;
        let mut buf = Vec::new();
        File::open(path).ok()?.take(META_MAX + 1).read_to_end(&mut buf).ok()?;
        (buf.len() as u64 <= META_MAX).then(|| serde_json::from_slice::<Value>(&buf).ok())?
    };
    read().unwrap_or(Value::Null)
}

/// The sub-agents of the session whose transcript is `session_file`.
fn list_in(session_file: &Path) -> SubAgents {
    let now_ms = millis(SystemTime::now());
    let none = SubAgents { now_ms, total: 0, agents: Vec::new() };
    let Some(dir) = agents_dir(session_file) else { return none };
    let Ok(rd) = std::fs::read_dir(&dir) else { return none };
    let mut files: Vec<(SystemTime, u64, String, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let id = name.strip_prefix("agent-")?.strip_suffix(".jsonl")?;
            if !valid_session_id(id) {
                return None;
            }
            let path = inside(&dir, &name)?;
            let md = path.metadata().ok()?;
            Some((md.modified().ok()?, md.len(), id.to_string(), path))
        })
        .collect();
    let total = files.len();
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
    files.truncate(LISTED);
    let agents = files
        .into_iter()
        .map(|(modified, size, id, path)| {
            let meta = meta_of(&dir, &id);
            let text = |key: &str| meta[key].as_str().map(super::sessions::clip).filter(|t| !t.is_empty());
            let finished = meta["finished"] == true;
            SubAgent {
                agent_type: text("agentType"),
                description: text("description"),
                model: text("model"),
                tool_use_id: meta["toolUseId"].as_str().filter(|t| valid_session_id(t)).map(str::to_string),
                finished,
                stopped: !finished && (meta["stoppedByUser"] == true || interrupted(&path, size, modified)),
                started_ms: started(&path, size, modified),
                written_ms: Some(millis(modified)),
                id,
            }
        })
        .collect();
    SubAgents { now_ms, total, agents }
}

/// One agent's entries after the first `from`, read as a session's are ([`page_index`]).
fn page_in(session_file: &Path, agent_id: &str, from: usize, with_prompt: bool) -> AppResult<AgentPage> {
    let path = agents_dir(session_file)
        .and_then(|dir| inside(&dir, &format!("agent-{agent_id}.jsonl")))
        .ok_or_else(|| AppError::msg(format!("Sub-agent {agent_id} not found")))?;
    let index = page_index(&path);
    let mut index = index.lock();
    index.own = true;
    let (total, entries) = index.page(&path, from)?;
    Ok(AgentPage { total, entries, prompt: with_prompt.then(|| prompt_of(&path)).flatten() })
}

/// The sub-agents of a session of the folder `cwd`.
pub(crate) async fn claude_subagents(cwd: String, session_id: String) -> AppResult<SubAgents> {
    read_transcript(cwd, session_id, |path| Ok(list_in(path))).await
}

/// The transcript of one sub-agent of a session, from its entry `from`.
pub(crate) async fn claude_subagent_transcript(cwd: String, session_id: String, agent_id: String, from: usize, with_prompt: bool) -> AppResult<AgentPage> {
    // a name, never a path
    if !valid_session_id(&agent_id) {
        return Err(AppError::msg(format!("Invalid sub-agent id: {agent_id}")));
    }
    read_transcript(cwd, session_id, move |path| page_in(path, &agent_id, from, with_prompt)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claude::sessions::entries_of;
    use serde_json::json;
    use std::io::Write;

    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A project folder with a session `s1`: (the folder to remove, its transcript, `subagents`).
    fn session() -> (Temp, PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("devcat-agents-{}", uuid::Uuid::new_v4()));
        let dir = root.join("project/s1/subagents");
        std::fs::create_dir_all(&dir).unwrap();
        let file = root.join("project/s1.jsonl");
        std::fs::write(&file, lines(&[json!({"type":"user","message":{"content":"session"}}), entry("user", "a helper's line in the session")])).unwrap();
        (Temp(root), file, dir)
    }

    fn lines(entries: &[Value]) -> String {
        entries.iter().map(|e| format!("{e}\n")).collect()
    }

    fn entry(kind: &str, text: &str) -> Value {
        json!({"type":kind,"isSidechain":true,"timestamp":"2026-01-02T03:04:05.000Z","message":{"role":kind,"content":text}})
    }

    fn agent(dir: &Path, id: &str, entries: &[Value], meta: Option<&str>) {
        std::fs::write(dir.join(format!("agent-{id}.jsonl")), lines(entries)).unwrap();
        if let Some(m) = meta {
            std::fs::write(dir.join(format!("agent-{id}.meta.json")), m).unwrap();
        }
    }

    fn append(path: &Path, text: &str) {
        std::fs::OpenOptions::new().append(true).open(path).unwrap().write_all(text.as_bytes()).unwrap();
    }

    fn set_time(path: &Path, secs: u64) {
        File::options().write(true).open(path).unwrap().set_modified(UNIX_EPOCH + std::time::Duration::from_secs(secs)).unwrap();
    }

    #[test]
    fn lists_what_the_files_say() {
        let (_t, file, dir) = session();
        let go = [entry("user", "Count the files")];
        let meta = json!({"agentType":"Explore","description":"Count\nfiles","model":"haiku","toolUseId":"toolu_1","spawnDepth":1,"finished":true});
        agent(&dir, "a1", &go, Some(&meta.to_string()));
        agent(&dir, "no-meta", &go, None);
        agent(&dir, "broken", &go, Some("{\"finished\": tru"));
        agent(&dir, "odd", &[json!({"type":"user"})], Some(&json!({"agentType":7,"description":"x".repeat(5000),"toolUseId":"../../x","finished":"yes"}).to_string()));
        agent(&dir, "huge", &go, Some(&json!({"finished":true,"pad":"x".repeat(META_MAX as usize)}).to_string()));
        agent(&dir, "told", &go, Some(&json!({"stoppedByUser":true}).to_string()));
        // not agents
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        std::fs::write(dir.join("agent-.jsonl"), "").unwrap();
        std::fs::write(dir.join("agent-a b.jsonl"), "").unwrap();
        std::fs::write(dir.join("agent-only-meta.meta.json"), "{}").unwrap();
        std::fs::create_dir(dir.join("agent-folder.jsonl")).unwrap();
        for (n, id) in ["no-meta", "broken", "odd", "huge", "told", "a1"].iter().enumerate() {
            set_time(&dir.join(format!("agent-{id}.jsonl")), 1000 + n as u64);
        }

        let l = list_in(&file);
        assert_eq!(l.total, 6);
        let ids: Vec<&str> = l.agents.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["a1", "told", "huge", "odd", "broken", "no-meta"], "written last first");
        let a = &l.agents[0];
        assert_eq!((a.agent_type.as_deref(), a.description.as_deref(), a.model.as_deref()), (Some("Explore"), Some("Count files"), Some("haiku")));
        assert_eq!((a.tool_use_id.as_deref(), a.finished, a.stopped), (Some("toolu_1"), true, false));
        assert_eq!((a.started_ms, a.written_ms), (Some(1_767_323_045_000), Some(1_005_000)));
        assert!(l.agents[1].stopped && !l.agents[1].finished, "stoppedByUser");
        for bare in &l.agents[2..] {
            assert!(!bare.finished && !bare.stopped && bare.agent_type.is_none() && bare.tool_use_id.is_none(), "{bare:?}");
        }
        let odd = &l.agents[3];
        assert!(odd.description.as_ref().is_some_and(|d| d.chars().count() <= 160));
        assert_eq!(odd.started_ms, None);
        // a session without agents, and one whose folder is missing
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(list_in(&file).total, 0);
    }

    #[test]
    fn a_stopped_agent_is_known_by_its_end() {
        let (_t, file, dir) = session();
        let said = |t: &str| json!({"type":"user","isSidechain":true,"message":{"role":"user","content":[{"type":"text","text":t}]}});
        agent(&dir, "a", &[entry("user", "go"), entry("assistant", "on it"), said("[Request interrupted by user for tool use]"), json!({"type":"attachment"})], None);
        let stopped = |file: &Path| list_in(file).agents[0].stopped;
        assert!(stopped(&file));
        // sent on again: it isn't stopped any more
        append(&dir.join("agent-a.jsonl"), &lines(&[entry("assistant", "again")]));
        assert!(!stopped(&file));
        // the words inside an answer or a tool's output aren't the mark
        append(&dir.join("agent-a.jsonl"), &lines(&[entry("assistant", "[Request interrupted by user]")]));
        assert!(!stopped(&file));
        // a finished one is finished, whatever it ends with
        agent(&dir, "a", &[said("[Request interrupted by user]")], Some("{\"finished\":true}"));
        assert!(!stopped(&file));
        // only the end is read: a long transcript, the window starting inside a line
        let big = entry("user", &"x".repeat(TAIL as usize + 10));
        agent(&dir, "a", &[said("[Request interrupted by user]"), big.clone()], Some("{}"));
        assert!(!stopped(&file));
        agent(&dir, "a", &[big, said("[Request interrupted by user]")], Some("{}"));
        assert!(stopped(&file));
    }

    #[test]
    fn a_long_list_holds_the_newest() {
        let (_t, file, dir) = session();
        for i in 0..LISTED + 30 {
            agent(&dir, &format!("a{i}"), &[entry("user", "go")], None);
            set_time(&dir.join(format!("agent-a{i}.jsonl")), 1000 + i as u64);
        }
        let l = list_in(&file);
        assert_eq!((l.total, l.agents.len()), (LISTED + 30, LISTED));
        assert_eq!(l.agents[0].id, format!("a{}", LISTED + 29));
        assert_eq!(l.agents[LISTED - 1].id, "a30");
    }

    #[test]
    fn an_agents_transcript_is_read_as_a_sessions_is() {
        let (_t, file, dir) = session();
        let session_before = entries_of(&file, false).unwrap();
        assert_eq!(session_before.len(), 1, "a sidechain line isn't the session's");
        agent(&dir, "a", &[entry("user", "Count the files"), json!({"type":"api-request"})], None);
        let path = dir.join("agent-a.jsonl");
        for round in 0..4 {
            append(&path, &lines(&[entry("assistant", &format!("step {round}")), entry("user", "result"), json!({"type":"attachment"})]));
            // half a line, completed in the next round
            let all = entries_of(&path, true).unwrap();
            assert_eq!(all.len(), 1 + 2 * (round + 1));
            for from in [all.len(), all.len() - 1, 1, 0, all.len() + 5] {
                let p = page_in(&file, "a", from, false).unwrap();
                assert_eq!((p.total, &p.entries[..]), (all.len(), &all[from.min(all.len())..]), "from {from}");
                assert_eq!(p.prompt, None);
            }
        }
        assert_eq!(page_in(&file, "a", 9, true).unwrap().prompt.as_deref(), Some("Count the files"));
        // written anew: still with its sidechain lines
        std::fs::write(&path, lines(&[entry("user", "anew")])).unwrap();
        let p = page_in(&file, "a", 0, true).unwrap();
        assert_eq!((p.total, p.prompt.as_deref()), (1, Some("anew")));
        // a long prompt is cut
        agent(&dir, "long", &[entry("user", &"é".repeat(PROMPT_MAX + 50))], None);
        assert_eq!(page_in(&file, "long", 0, true).unwrap().prompt.unwrap().chars().count(), PROMPT_MAX + 1);
        // the session's own transcript is as before, read whole or from an offset
        assert_eq!(entries_of(&file, false).unwrap(), session_before);
        assert_eq!(page_index(&file).lock().page(&file, 0).unwrap(), (1, session_before));
        assert!(page_in(&file, "gone", 0, false).is_err());
    }

    #[test]
    fn the_task_may_not_be_the_first_line() {
        let (_t, file, dir) = session();
        let fork = json!({"type":"fork-context-ref","parentSessionId":"s1"});
        let meta = json!({"type":"user","isMeta":true,"message":{"content":"a reminder"}});
        agent(&dir, "fork", &[fork.clone(), meta, entry("user", "Count the files"), entry("assistant", "on it")], None);
        assert_eq!(page_in(&file, "fork", 0, true).unwrap().prompt.as_deref(), Some("Count the files"));
        assert_eq!(list_in(&file).agents[0].started_ms, Some(1_767_323_045_000));
        // what was said after an answer isn't the task
        agent(&dir, "fork", &[fork.clone(), entry("assistant", "on it"), entry("user", "and more")], None);
        assert_eq!(page_in(&file, "fork", 0, true).unwrap().prompt, None);
        // the first lines only, within the same bytes
        let mut late = vec![fork; HEAD_LINES];
        late.push(entry("user", "too far down"));
        agent(&dir, "late", &late, None);
        assert_eq!(page_in(&file, "late", 0, true).unwrap().prompt, None);
        agent(&dir, "huge", &[entry("user", &"x".repeat(HEAD as usize)), entry("user", "after it")], None);
        assert_eq!(page_in(&file, "huge", 0, true).unwrap().prompt, None);
    }

    #[test]
    fn a_start_that_isnt_there_is_looked_for_again_only_after_a_change() {
        let (_t, file, dir) = session();
        let path = dir.join("agent-a.jsonl");
        let without = json!({"type":"fork-context-ref","pad":"1234567890123456789012345678901234567890"});
        let said = lines(&[entry("user", "go")]);
        let write = |text: String, secs: u64| {
            std::fs::write(&path, text).unwrap();
            set_time(&path, secs);
        };
        let start = || list_in(&file).agents[0].started_ms;
        let first = lines(std::slice::from_ref(&without));
        write(format!("{first}{}", " ".repeat(said.len())), 1000);
        assert_eq!(start(), None);
        // the same size and time: taken to be the same file, and not read
        write(format!("{first}{said}"), 1000);
        assert_eq!(start(), None);
        write(format!("{first}{said}"), 1001);
        assert_eq!(start(), Some(1_767_323_045_000));
    }

    #[tokio::test]
    async fn bad_ids_and_ssh_folders_are_refused() {
        for bad in ["", "..", ".", "../a", "a/b", "a\\b", "a.jsonl", "a b", "a\0", &"a".repeat(129), &"a".repeat(100_000)] {
            let e = claude_subagent_transcript("/tmp".into(), "s1".into(), bad.into(), 0, false).await.err().unwrap();
            assert!(e.to_string().contains("Invalid sub-agent id"), "{e}");
            let e = claude_subagent_transcript("/tmp".into(), bad.into(), "a".into(), 0, false).await.err().unwrap();
            assert!(e.to_string().contains("Invalid session id"), "{e}");
            let e = claude_subagents("/tmp".into(), bad.into()).await.unwrap_err();
            assert!(e.to_string().contains("Invalid session id"), "{e}");
        }
        let e = claude_subagents("ssh://devbox/srv/app".into(), "s1".into()).await.unwrap_err();
        assert!(e.to_string().contains("SSH host"), "{e}");
    }

    #[cfg(unix)]
    #[test]
    fn links_dont_lead_out() {
        use std::os::unix::fs::symlink;
        let (t, file, dir) = session();
        let out = t.0.join("elsewhere");
        std::fs::create_dir_all(&out).unwrap();
        agent(&out, "secret", &[entry("user", "not this session's")], Some("{\"description\":\"secret\"}"));
        // a transcript and a meta file that are links to outside
        symlink(out.join("agent-secret.jsonl"), dir.join("agent-leak.jsonl")).unwrap();
        agent(&dir, "a", &[entry("user", "mine")], None);
        symlink(out.join("agent-secret.meta.json"), dir.join("agent-a.meta.json")).unwrap();
        let l = list_in(&file);
        assert_eq!(l.agents.iter().map(|a| (a.id.as_str(), a.description.as_deref())).collect::<Vec<_>>(), [("a", None)]);
        assert!(page_in(&file, "leak", 0, true).is_err());
        // a link to a file of the same folder stays inside it
        symlink(dir.join("agent-a.jsonl"), dir.join("agent-same.jsonl")).unwrap();
        assert_eq!(page_in(&file, "same", 0, false).unwrap().total, 1);
        // the folder itself, or the session's, a link to outside
        std::fs::remove_dir_all(&dir).unwrap();
        symlink(&out, &dir).unwrap();
        assert_eq!(list_in(&file).total, 0);
        assert!(page_in(&file, "secret", 0, true).is_err());
        std::fs::remove_file(&dir).unwrap();
        std::fs::remove_dir(dir.parent().unwrap()).unwrap();
        std::fs::create_dir_all(out.join("tree/subagents")).unwrap();
        agent(&out.join("tree/subagents"), "secret", &[entry("user", "no")], None);
        symlink(out.join("tree"), dir.parent().unwrap()).unwrap();
        assert_eq!(list_in(&file).total, 0);
        assert!(page_in(&file, "secret", 0, true).is_err());
    }
}
