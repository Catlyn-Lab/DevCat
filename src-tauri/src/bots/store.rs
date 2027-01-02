//! `<data>/bots/`: `bots.json` (the bots), `jobs.json` (their work), `topics.json`
//! (what they do together), `limits.json` (accounts that
//! wait for new tokens), `chats/<bot>.jsonl` and `files/<bot>/`. Only the bots' process writes here
//! (`host.rs`, one at a time by a lock on `owner.lock`).
use super::model::*;
use super::topics::{Gone, Topic};
use crate::error::{AppError, AppResult};
use serde::{Serialize, de::DeserializeOwned};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Jobs kept after they ended (the 24-hour view and the Admin read them).
const KEEP_JOBS: usize = 500;
/// Chat entries kept; the file is written anew when it has twice as many lines.
const KEEP_ITEMS: usize = 1500;

pub struct Store {
    dir: PathBuf,
    pub bots: Vec<Bot>,
    pub jobs: Vec<Job>,
    pub topics: Vec<Topic>,
    /// Topics the user deleted: work from another computer doesn't bring one back.
    pub gone: Vec<Gone>,
    /// AI connection → when it has tokens again (ms).
    pub limits: HashMap<String, u64>,
    chats: HashMap<String, Vec<Item>>,
    lines: HashMap<String, usize>,
}

/// A file's JSON; the default when there is none. One that can't be read is an error, and is
/// never written over.
fn read<T: DeserializeOwned + Default>(path: &Path) -> AppResult<T> {
    match std::fs::read(path) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| AppError::msg(format!("{} can't be read ({e}). Fix the file or move it away; DevCat doesn't write over it.", path.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(AppError::msg(format!("{}: {e}", path.display()))),
    }
}

fn write<T: Serialize>(path: &Path, v: &T) -> AppResult<()> {
    crate::network::store::write_private(path, &serde_json::to_vec_pretty(v)?)
}

/// A bot's id as part of a file name.
pub fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

impl Store {
    pub fn open(dir: PathBuf) -> AppResult<Store> {
        std::fs::create_dir_all(dir.join("chats"))?;
        std::fs::create_dir_all(dir.join("files"))?;
        let s = Store { bots: read(&dir.join("bots.json"))?, jobs: read(&dir.join("jobs.json"))?, topics: read(&dir.join("topics.json"))?, gone: read(&dir.join("topics-deleted.json"))?, limits: read(&dir.join("limits.json"))?, chats: HashMap::new(), lines: HashMap::new(), dir };
        Ok(s)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn save_bots(&self) -> AppResult<()> {
        write(&self.dir.join("bots.json"), &self.bots)
    }

    pub fn save_jobs(&mut self) -> AppResult<()> {
        let over = |j: &Job| !matches!(j.state, JobState::Queued | JobState::Working);
        let ended = self.jobs.iter().filter(|j| over(j)).count();
        let mut drop = ended.saturating_sub(KEEP_JOBS);
        self.jobs.retain(|j| {
            let gone = drop > 0 && over(j);
            drop -= usize::from(gone);
            !gone
        });
        write(&self.dir.join("jobs.json"), &self.jobs)
    }

    pub fn save_topics(&self) -> AppResult<()> {
        write(&self.dir.join("topics.json"), &self.topics)
    }

    pub fn save_gone(&mut self) -> AppResult<()> {
        let extra = self.gone.len().saturating_sub(300);
        self.gone.drain(..extra);
        write(&self.dir.join("topics-deleted.json"), &self.gone)
    }

    pub fn save_limits(&self) -> AppResult<()> {
        write(&self.dir.join("limits.json"), &self.limits)
    }

    pub fn bot(&self, id: &str) -> AppResult<&Bot> {
        self.bots.iter().find(|b| b.id == id).ok_or_else(|| AppError::msg("That bot isn't there any more"))
    }

    pub fn bot_mut(&mut self, id: &str) -> AppResult<&mut Bot> {
        self.bots.iter_mut().find(|b| b.id == id).ok_or_else(|| AppError::msg("That bot isn't there any more"))
    }

    fn chat_file(&self, bot: &str) -> PathBuf {
        self.dir.join("chats").join(format!("{bot}.jsonl"))
    }

    pub fn files_dir(&self, bot: &str) -> PathBuf {
        self.dir.join("files").join(bot)
    }

    /// A bot's chat, oldest first.
    pub fn chat(&mut self, bot: &str) -> &mut Vec<Item> {
        if !self.chats.contains_key(bot) {
            let text = if plain_id(bot) { std::fs::read_to_string(self.chat_file(bot)).unwrap_or_default() } else { String::new() };
            let mut items: Vec<Item> = Vec::new();
            let mut at: HashMap<String, usize> = HashMap::new();
            let mut lines = 0;
            // a line cut short by a crash is passed by; a later line of the same id replaces it
            for i in text.lines().filter_map(|l| serde_json::from_str::<Item>(l).ok()) {
                lines += 1;
                match at.get(&i.id) {
                    Some(n) => items[*n] = i,
                    None => {
                        at.insert(i.id.clone(), items.len());
                        items.push(i);
                    }
                }
            }
            self.lines.insert(bot.to_string(), lines);
            self.chats.insert(bot.to_string(), items);
        }
        self.chats.get_mut(bot).expect("just added")
    }

    /// Add an entry, or write one again that changed (same id).
    pub fn put(&mut self, bot: &str, item: Item) -> AppResult<()> {
        let line = serde_json::to_string(&item)?;
        let items = self.chat(bot);
        match items.iter().rposition(|i| i.id == item.id) {
            Some(n) => items[n] = item,
            None => items.push(item),
        }
        let path = self.chat_file(bot);
        let lines = self.lines.entry(bot.to_string()).or_default();
        *lines += 1;
        if *lines > KEEP_ITEMS * 2 {
            let items = self.chats.get_mut(bot).expect("loaded");
            let cut = items.len().saturating_sub(KEEP_ITEMS);
            items.drain(..cut);
            let mut all = String::new();
            for i in items.iter() {
                all.push_str(&serde_json::to_string(i)?);
                all.push('\n');
            }
            *lines = items.len();
            return crate::network::store::write_private(&path, all.as_bytes());
        }
        if !path.exists() {
            crate::network::store::write_private(&path, b"")?;
        }
        let mut f = std::fs::OpenOptions::new().append(true).open(&path)?;
        f.write_all(format!("{line}\n").as_bytes())?;
        Ok(())
    }

    pub fn forget_bot(&mut self, id: &str) -> AppResult<()> {
        self.bots.retain(|b| b.id != id);
        self.jobs.retain(|j| j.bot != id);
        self.topics.iter_mut().for_each(|t| t.bots.retain(|m| m.id != id));
        self.chats.remove(id);
        if plain_id(id) {
            let _ = std::fs::remove_file(self.chat_file(id));
            let _ = std::fs::remove_dir_all(self.files_dir(id));
        }
        self.save_bots()?;
        self.save_topics()?;
        self.save_jobs()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn item(id: &str, text: &str) -> Item {
        Item { id: id.into(), at: 1, from: From::default(), kind: "text".into(), text: text.into(), data: serde_json::Value::Null, state: String::new(), job: String::new() }
    }

    #[test]
    fn a_chat_is_kept_and_a_bad_file_is_never_written_over() {
        let dir = std::env::temp_dir().join(format!("devcat-bots-{}", uuid::Uuid::new_v4()));
        let mut s = Store::open(dir.join("bots")).unwrap();
        s.put("b1", item("1", "one")).unwrap();
        s.put("b1", item("2", "two")).unwrap();
        s.put("b1", item("1", "one, changed")).unwrap();
        // a crash in the middle of a line
        std::fs::OpenOptions::new().append(true).open(s.chat_file("b1")).unwrap().write_all(b"{\"id\":\"3\",").unwrap();
        let mut s = Store::open(dir.join("bots")).unwrap();
        let texts: Vec<_> = s.chat("b1").iter().map(|i| i.text.clone()).collect();
        assert_eq!(texts, ["one, changed", "two"]);
        // no way out of the folder by an id
        assert!(!plain_id("../x") && !plain_id("") && plain_id("a1-b"));
        std::fs::write(dir.join("bots/bots.json"), "[{,").unwrap();
        assert!(Store::open(dir.join("bots")).is_err());
        assert_eq!(std::fs::read_to_string(dir.join("bots/bots.json")).unwrap(), "[{,");
    }

    #[test]
    fn old_jobs_go_and_open_ones_stay() {
        let dir = std::env::temp_dir().join(format!("devcat-bots-{}", uuid::Uuid::new_v4()));
        let mut s = Store::open(dir.join("bots")).unwrap();
        let job = |n: usize, state| Job { id: n.to_string(), bot: "b".into(), kind: "task".into(), title: String::new(), text: String::new(), from: From::default(), handover: None, state, created_at: n as u64, started_at: None, finished_at: None, result: String::new(), hops: 0, tries: 0, provider: String::new() };
        s.jobs.push(job(0, JobState::Queued));
        s.jobs.extend((1..=KEEP_JOBS + 5).map(|n| job(n, JobState::Done)));
        s.save_jobs().unwrap();
        assert_eq!(s.jobs.len(), KEEP_JOBS + 1);
        assert_eq!((s.jobs[0].id.as_str(), s.jobs[1].id.as_str()), ("0", "6"));
    }
}
