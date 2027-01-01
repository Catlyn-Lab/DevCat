//! What bots do together, by topic ("Checkout", "Accounting"): when one gives another work, both
//! tasks belong to a topic, and so does everything that follows from them. A topic stays after its
//! work is done, and its group chat is the entries of those tasks from the bots' own chats
//! (`chat`). Work a bot does alone is in no topic: it's in that bot's chat only.
use super::model::*;
use super::store::Store;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const KEEP: usize = 300;
const KEEP_TASKS: usize = 1000;
const MAX_NAME: usize = 60;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Member {
    /// Empty for one on another computer.
    pub id: String,
    pub name: String,
    /// The other computer's name.
    pub computer: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Topic {
    pub id: String,
    pub project_id: String,
    pub project: String,
    pub name: String,
    /// What it was called before: bots (and other computers) may still say that.
    pub was: Vec<String>,
    pub jobs: Vec<String>,
    pub bots: Vec<Member>,
    pub created_at: u64,
    pub at: u64,
    /// Taken off the list by the user; new work brings it back.
    pub hidden: bool,
}

fn plain(s: &str) -> String {
    s.trim_matches(|c: char| c.is_whitespace() || "#\"'`.:".contains(c)).split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// A topic's name from what an agent or the user wrote: one line, not too long.
pub fn name_of(s: &str) -> String {
    let line = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").trim_matches(|c: char| c.is_whitespace() || "#\"'`".contains(c));
    let words = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.chars().count() <= MAX_NAME { words } else { format!("{}…", words.chars().take(MAX_NAME - 1).collect::<String>().trim_end()) }
}

impl Topic {
    fn is(&self, project: &str, name: &str) -> bool {
        self.project_id == project && (plain(&self.name) == plain(name) || self.was.iter().any(|w| plain(w) == plain(name)))
    }

    fn take(&mut self, jobs: &[String], bots: &[Member]) {
        for j in jobs.iter().filter(|j| !j.is_empty()) {
            if !self.jobs.contains(j) {
                self.jobs.push(j.clone());
            }
        }
        let extra = self.jobs.len().saturating_sub(KEEP_TASKS);
        self.jobs.drain(..extra);
        for b in bots {
            let known = |m: &&mut Member| if b.id.is_empty() { m.computer == b.computer && m.name.eq_ignore_ascii_case(&b.name) } else { m.id == b.id };
            match self.bots.iter_mut().find(known) {
                Some(m) => *m = b.clone(),
                None => self.bots.push(b.clone()),
            }
        }
    }
}

/// These tasks of these bots belong to the topic `name` of a project; made when it isn't there yet.
/// Its id.
pub fn join(all: &mut Vec<Topic>, project: (&str, &str), name: &str, jobs: &[String], bots: &[Member], at: u64) -> Option<String> {
    let name = name_of(name);
    if plain(&name).is_empty() {
        return None;
    }
    let n = all.iter().position(|t| t.is(project.0, &name)).unwrap_or_else(|| {
        all.push(Topic { id: new_id(), project_id: project.0.into(), project: project.1.into(), name, created_at: at, ..Default::default() });
        all.len() - 1
    });
    let t = &mut all[n];
    t.project = project.1.into();
    t.hidden = false;
    t.at = t.at.max(at);
    t.take(jobs, bots);
    let id = t.id.clone();
    while all.len() > KEEP {
        let old = all.iter().enumerate().min_by_key(|(_, t)| t.at).map_or(0, |(n, _)| n);
        all.remove(old);
    }
    Some(id)
}

/// The newest topic a task belongs to.
pub fn of<'a>(all: &'a [Topic], job: &str) -> Option<&'a Topic> {
    all.iter().filter(|t| !job.is_empty() && t.jobs.iter().any(|j| j == job)).max_by_key(|t| t.at)
}

/// What follows from `from` belongs where it did. Whether that changed something.
pub fn carry(all: &mut [Topic], from: &str, to: &str, at: u64) -> bool {
    let mut any = false;
    for t in all.iter_mut().filter(|t| !from.is_empty() && t.jobs.iter().any(|j| j == from)) {
        t.take(&[to.to_string()], &[]);
        t.at = t.at.max(at);
        any = true;
    }
    any
}

/// A new name; the topic that has it already takes this one in. The id of what is left.
pub fn rename(all: &mut Vec<Topic>, id: &str, name: &str) -> Option<String> {
    let name = name_of(name);
    let n = all.iter().position(|t| t.id == id).filter(|_| !plain(&name).is_empty())?;
    let project = all[n].project_id.clone();
    if let Some(other) = all.iter().position(|t| t.id != id && t.is(&project, &name)) {
        let gone = all[n].clone();
        let o = &mut all[other];
        o.take(&gone.jobs, &gone.bots);
        o.was.push(gone.name);
        o.was.extend(gone.was);
        o.at = o.at.max(gone.at);
        o.created_at = o.created_at.min(gone.created_at);
        // (the user picked this name: not the one it had before)
        if plain(&o.name) != plain(&name) {
            let was = std::mem::replace(&mut o.name, name);
            o.was.push(was);
        }
        let left = o.id.clone();
        all.remove(n);
        return Some(left);
    }
    let was = std::mem::replace(&mut all[n].name, name);
    if plain(&was) != plain(&all[n].name) {
        all[n].was.push(was);
    }
    Some(id.to_string())
}

/// Whether an entry of a bot's chat is part of the topic. What one bot wrote into another's chat
/// (a copy of the task it gave, of an answer it got) says which topic it is about.
fn has(t: &Topic, titles: &HashSet<&str>, i: &Item) -> bool {
    match i.data["topic"].as_str() {
        Some(id) => id == t.id,
        None if i.job.is_empty() => i.data["about"].as_str().is_some_and(|a| titles.contains(a)),
        None => t.jobs.contains(&i.job),
    }
}

/// The group chat: the topic's entries of all its bots' chats, oldest first.
pub fn chat(st: &mut Store, id: &str, before: Option<&str>, limit: usize) -> Option<Value> {
    let t = st.topics.iter().find(|t| t.id == id)?.clone();
    let titles: HashSet<String> = st.jobs.iter().filter(|j| t.jobs.contains(&j.id) && j.kind != "reply").map(|j| j.title.clone()).collect();
    let titles: HashSet<&str> = titles.iter().map(String::as_str).collect();
    let bots: Vec<String> = st.bots.iter().filter(|b| b.project_id == t.project_id).map(|b| b.id.clone()).collect();
    let mut all: Vec<(String, Item)> = Vec::new();
    for b in bots {
        all.extend(st.chat(&b).iter().filter(|i| has(&t, &titles, i)).map(|i| (b.clone(), i.clone())));
    }
    // (stable: entries of one bot made in the same moment keep their order)
    all.sort_by_key(|(_, i)| i.at);
    let end = before.and_then(|id| all.iter().position(|(_, i)| i.id == id)).unwrap_or(all.len());
    let start = end.saturating_sub(limit.clamp(1, 200));
    let items: Vec<Value> = all[start..end].iter().map(|(b, i)| json!({ "bot": b, "item": i })).collect();
    Some(json!({ "items": items, "more": start > 0 }))
}

/// The topics for whoever shows them, the newest first.
pub fn list(st: &mut Store) -> Vec<Value> {
    let mut topics: Vec<Topic> = st.topics.iter().filter(|t| !t.hidden && st.bots.iter().any(|b| b.project_id == t.project_id)).cloned().collect();
    topics.sort_by_key(|t| std::cmp::Reverse(t.at));
    topics.truncate(100);
    let open: HashSet<String> = st.jobs.iter().filter(|j| matches!(j.state, JobState::Queued | JobState::Working)).map(|j| j.id.clone()).collect();
    let mut asks: HashMap<String, usize> = HashMap::new();
    for b in st.bots.iter().map(|b| b.id.clone()).collect::<Vec<_>>() {
        for i in st.chat(&b).iter().filter(|i| i.state == "open") {
            *asks.entry(i.job.clone()).or_default() += 1;
        }
    }
    let names: HashMap<String, String> = st.bots.iter().map(|b| (b.id.clone(), b.name.clone())).collect();
    topics
        .into_iter()
        .map(|mut t| {
            // (a bot that is gone keeps the name it had)
            for m in &mut t.bots {
                if let Some(n) = names.get(&m.id) {
                    m.name = n.clone();
                }
            }
            // the tasks that go on, for who shows what each bot does in it
            let jobs: Vec<&String> = t.jobs.iter().filter(|j| open.contains(*j)).collect();
            let needs: usize = t.jobs.iter().filter_map(|j| asks.get(j)).sum();
            json!({ "id": t.id, "projectId": t.project_id, "project": t.project, "name": t.name, "was": t.was, "bots": t.bots, "createdAt": t.created_at, "at": t.at, "jobs": jobs, "needs": needs })
        })
        .collect()
}

/// Topics of the work bots gave each other before there were topics: one per task that started it.
pub fn from_before(st: &mut Store) -> Vec<Topic> {
    let mut all: Vec<Topic> = Vec::new();
    let bots: HashMap<String, Bot> = st.bots.iter().map(|b| (b.id.clone(), b.clone())).collect();
    let member = |b: &Bot| Member { id: b.id.clone(), name: b.name.clone(), computer: String::new() };
    let jobs = st.jobs.clone();
    for j in jobs.iter().filter(|j| j.kind == "task" && matches!(j.from.kind.as_str(), "bot" | "computer")) {
        let Some(to) = bots.get(&j.bot) else { continue };
        let task = j.handover.as_ref().map_or(j.title.as_str(), |h| h.task.as_str());
        let (mut tasks, mut who) = (vec![j.id.clone()], vec![member(to)]);
        let mut name = task.to_string();
        if let Some(by) = bots.get(&j.from.id).filter(|_| j.from.kind == "bot") {
            who.push(member(by));
            // the giver's own task: what else it gave in it is the same topic
            let parent = st.chat(&by.id).iter().rev().find(|i| i.kind == "task" && i.text == task && i.data["toId"] == json!(j.bot)).map(|i| i.job.clone()).unwrap_or_default();
            if let Some(t) = of(&all, &parent) {
                name = t.name.clone();
            }
            tasks.push(parent);
            let answer = format!("{} answered: {}", to.name, j.title);
            tasks.extend(jobs.iter().find(|r| r.kind == "reply" && r.bot == by.id && r.created_at >= j.created_at && r.title == answer.chars().take(120).collect::<String>()).map(|r| r.id.clone()));
        } else if let Some((by, computer)) = j.from.name.rsplit_once(" on ") {
            if j.from.id.is_empty() {
                continue; // an agent in a terminal there: nobody it talks with
            }
            who.push(Member { id: String::new(), name: by.into(), computer: computer.into() });
        }
        join(&mut all, (&to.project_id, &to.project), &name, &tasks, &who, j.finished_at.unwrap_or(j.created_at));
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(id: &str) -> Member {
        Member { id: id.into(), name: id.to_uppercase(), computer: String::new() }
    }
    fn ids(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_same_topic_by_any_of_its_names() {
        let mut all = vec![];
        let a = join(&mut all, ("p", "Shop"), " Accounting. ", &ids(&["1", "2"]), &[member("a"), member("b")], 10).unwrap();
        assert_eq!(join(&mut all, ("p", "Shop"), "#accounting", &ids(&["3"]), &[member("c")], 20).unwrap(), a);
        assert_eq!((all.len(), all[0].jobs.len(), all[0].bots.len(), all[0].at), (1, 3, 3, 20));
        // another project has its own, and no name is no topic
        assert_ne!(join(&mut all, ("q", "Blog"), "Accounting", &[], &[], 1).unwrap(), a);
        assert!(join(&mut all, ("p", "Shop"), " # ", &[], &[], 1).is_none());
        // renamed: who still says the old name means the same one, and it comes back to the list
        assert_eq!(rename(&mut all, &a, "Books").as_deref(), Some(a.as_str()));
        all[0].hidden = true;
        assert_eq!(join(&mut all, ("p", "Shop"), "Accounting", &ids(&["4"]), &[], 30).unwrap(), a);
        assert!(!all[0].hidden && all[0].name == "Books");
    }

    #[test]
    fn a_name_that_is_there_takes_the_topic_in() {
        let mut all = vec![];
        let a = join(&mut all, ("p", "Shop"), "Fix the export", &ids(&["1"]), &[member("a")], 10).unwrap();
        let b = join(&mut all, ("p", "Shop"), "Exports", &ids(&["2"]), &[member("b")], 5).unwrap();
        assert_eq!(rename(&mut all, &a, "exports").unwrap(), b);
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].jobs.clone(), all[0].at, all[0].name.as_str()), (ids(&["2", "1"]), 10, "Exports"));
        assert_eq!(join(&mut all, ("p", "Shop"), "Fix the export", &[], &[], 1).unwrap(), b);
        // what follows from a task goes where it did; work of its own goes nowhere
        assert!(carry(&mut all, "1", "9", 50) && !carry(&mut all, "7", "8", 60) && !carry(&mut all, "", "8", 60));
        assert!(of(&all, "9").is_some() && of(&all, "8").is_none() && of(&all, "").is_none());
    }

    #[test]
    fn long_and_odd_names() {
        assert_eq!(name_of("\n  # \"Check   out\"\nmore"), "Check out");
        assert_eq!(name_of(&"word ".repeat(40)).chars().count(), 60);
    }
}
