//! Topics ("Checkout", "Accounting"): group chats of bots, each with a name, what it's about and the
//! bots in it. The user makes them, or the Admin when the user asks for one; no work makes one by
//! itself. What is written or given in a topic belongs to it, and so does everything that follows
//! from it: its group chat is the entries of those tasks from the bots' own chats (`chat`). The
//! Admin is in every topic.
use super::model::*;
use super::store::Store;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const MAX: usize = 300;
const KEEP_TASKS: usize = 1000;
const MAX_NAME: usize = 60;
const MAX_ABOUT: usize = 600;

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
    /// What it's for, told to its bots.
    pub about: String,
    /// Set up on purpose. DevCat 0.46 made one of each task that bots gave each other: those are
    /// kept apart, until the user deletes them or changes one.
    pub made: bool,
    /// What it was called before: bots (and other computers) may still say that.
    pub was: Vec<String>,
    pub jobs: Vec<String>,
    pub bots: Vec<Member>,
    pub created_at: u64,
    pub at: u64,
}

/// A topic the user deleted, by its names: the same one may be on other computers too.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Gone {
    /// The project's name: its id is another one on each computer.
    pub project: String,
    pub names: Vec<String>,
    pub made: bool,
    pub at: u64,
}

impl Gone {
    pub fn of(t: &Topic, at: u64) -> Gone {
        Gone { project: t.project.clone(), names: std::iter::once(&t.name).chain(&t.was).cloned().collect(), made: t.made, at }
    }

    fn says(&self, project: &str, name: &str) -> bool {
        self.project.eq_ignore_ascii_case(project) && self.names.iter().any(|n| plain(n) == plain(name))
    }

    /// Whether `t` is that topic here (one made since with its name isn't).
    pub fn is(&self, t: &Topic) -> bool {
        self.made == t.made && t.created_at <= self.at && self.says(&t.project, &t.name)
    }

    /// Whether a topic of that name, made at `since` on another computer (0: an older DevCat doesn't say when), is that one.
    pub fn covers(&self, project: &str, name: &str, since: u64) -> bool {
        self.made && since <= self.at && self.says(project, name)
    }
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

    pub fn has(&self, b: &Member) -> bool {
        self.bots.iter().any(|m| same(m, b))
    }

    /// These tasks belong to it.
    pub fn take(&mut self, jobs: &[String], at: u64) {
        for j in jobs.iter().filter(|j| !j.is_empty()) {
            if !self.jobs.contains(j) {
                self.jobs.push(j.clone());
            }
        }
        let extra = self.jobs.len().saturating_sub(KEEP_TASKS);
        self.jobs.drain(..extra);
        self.at = self.at.max(at);
    }
}

fn same(a: &Member, b: &Member) -> bool {
    if a.id.is_empty() || b.id.is_empty() { a.id == b.id && a.computer == b.computer && a.name.eq_ignore_ascii_case(&b.name) } else { a.id == b.id }
}

/// The topic of that name in a project, also by a name it had before.
pub fn named<'a>(all: &'a [Topic], project: &str, name: &str) -> Option<&'a Topic> {
    let fits = |t: &&Topic| t.made && t.is(project, name);
    // (one that is called so now, before one that was)
    all.iter().filter(fits).find(|t| plain(&t.name) == plain(name)).or_else(|| all.iter().find(fits))
}

/// What a topic is to be. What is None stays as it is.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub name: Option<String>,
    pub about: Option<String>,
    pub bots: Option<Vec<Member>>,
}

/// Make a topic in a project, or (`id`) change one. Its id.
pub fn save(all: &mut Vec<Topic>, project: (&str, &str), id: Option<&str>, plan: Plan, at: u64) -> Result<String, String> {
    let name = plan.name.as_deref().map(name_of);
    if name.as_deref().is_some_and(|n| plain(n).is_empty()) || (id.is_none() && name.is_none()) {
        return Err("Give the topic a name".into());
    }
    if let Some(n) = &name
        && all.iter().any(|t| t.made && t.project_id == project.0 && Some(t.id.as_str()) != id && plain(&t.name) == plain(n))
    {
        return Err(format!("There is a topic \"{n}\" already"));
    }
    let n = match id {
        Some(id) => all.iter().position(|t| t.id == id && t.project_id == project.0).ok_or("That topic isn't there any more")?,
        None if all.iter().filter(|t| t.made).count() >= MAX => return Err(format!("There are {MAX} topics already: delete some first")),
        None => {
            all.push(Topic { id: new_id(), project_id: project.0.into(), created_at: at, at, ..Default::default() });
            all.len() - 1
        }
    };
    let t = &mut all[n];
    (t.project, t.made) = (project.1.into(), true);
    if let Some(name) = name {
        let was = std::mem::replace(&mut t.name, name);
        if !was.is_empty() && plain(&was) != plain(&t.name) {
            t.was.push(was);
        }
    }
    if let Some(about) = plan.about {
        t.about = about.trim().chars().take(MAX_ABOUT).collect();
    }
    if let Some(bots) = plan.bots {
        t.bots = vec![];
        for b in bots {
            if !t.has(&b) {
                t.bots.push(b);
            }
        }
    }
    Ok(t.id.clone())
}

/// The newest topic a task belongs to.
pub fn of<'a>(all: &'a [Topic], job: &str) -> Option<&'a Topic> {
    all.iter().filter(|t| !job.is_empty() && t.jobs.iter().any(|j| j == job)).max_by_key(|t| t.at)
}

/// The topic in whose group chat an entry is shown.
pub fn shown_in<'a>(all: &'a [Topic], i: &Item) -> Option<&'a Topic> {
    match i.data["topic"].as_str() {
        Some(id) => all.iter().find(|t| t.id == id),
        None => of(all, &i.job),
    }
    .filter(|t| t.made)
}

/// What follows from `from` belongs where it did. Whether that changed something.
pub fn carry(all: &mut [Topic], from: &str, to: &str, at: u64) -> bool {
    let mut any = false;
    for t in all.iter_mut().filter(|t| !from.is_empty() && t.jobs.iter().any(|j| j == from)) {
        t.take(&[to.to_string()], at);
        any = true;
    }
    any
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
    let mut topics: Vec<Topic> = st.topics.iter().filter(|t| st.bots.iter().any(|b| b.project_id == t.project_id)).cloned().collect();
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
            json!({ "id": t.id, "projectId": t.project_id, "project": t.project, "name": t.name, "about": t.about, "made": t.made, "was": t.was, "bots": t.bots, "createdAt": t.created_at, "at": t.at, "jobs": jobs, "needs": needs })
        })
        .collect()
}

/// The last that was said in a topic, for a bot that is written to there. `job`: its own task, left out.
pub fn lately(st: &mut Store, id: &str, job: &str, max: usize) -> Vec<String> {
    let Some(page) = chat(st, id, None, max * 2) else { return vec![] };
    let mut told = HashSet::new();
    let lines: Vec<String> = page["items"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|x| &x["item"])
        // (one thing in two chats: once)
        .filter(|i| i["job"] != json!(job) && i["kind"] != "notice" && (i["data"]["about"].is_null() || i["data"]["passed"] == json!(true)) && !(i["kind"] == "task" && i["data"]["computer"].is_null() && i["data"]["to"].is_string()))
        .filter(|i| i["data"]["msg"].as_str().is_none_or(|m| told.insert(m.to_string())))
        .filter_map(|i| {
            let who = if i["from"]["kind"] == "user" { "The user" } else { i["from"]["name"].as_str()? };
            let text: String = i["text"].as_str()?.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(400).collect();
            // (what the user said to a question is in its card, not in a message)
            let became = match (i["kind"].as_str(), i["state"].as_str()) {
                (Some("question"), Some("answered")) => format!(" (the user answered: {})", i["data"]["answer"]["answers"].as_object().map(|a| a.values().filter_map(Value::as_str).collect::<Vec<_>>().join("; ")).unwrap_or_default().chars().take(300).collect::<String>()),
                (Some("question" | "approval"), Some("open")) => " (the user was asked, no answer yet)".into(),
                (_, Some("cancelled")) => " (the user set this aside)".into(),
                _ => String::new(),
            };
            (!text.is_empty()).then(|| format!("{who}: {text}{became}"))
        })
        .collect();
    lines[lines.len().saturating_sub(max)..].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(id: &str) -> Member {
        Member { id: id.into(), name: id.to_uppercase(), computer: String::new() }
    }
    fn plan(name: &str, bots: &[&str]) -> Plan {
        Plan { name: Some(name.into()), bots: Some(bots.iter().map(|b| member(b)).collect()), ..Default::default() }
    }
    const SHOP: (&str, &str) = ("p", "Shop");

    #[test]
    fn a_topic_is_made_once_and_found_by_any_of_its_names() {
        let mut all = vec![];
        let a = save(&mut all, SHOP, None, plan(" Accounting. ", &["a", "b", "a"]), 10).unwrap();
        assert_eq!((all[0].bots.len(), all[0].made), (2, true));
        assert_eq!(named(&all, "p", "#accounting").unwrap().id, a);
        assert!(save(&mut all, SHOP, None, plan("accounting", &[]), 10).unwrap_err().contains("already"));
        assert!(save(&mut all, SHOP, None, plan(" # ", &[]), 10).is_err() && save(&mut all, SHOP, None, Plan::default(), 10).is_err());
        // another project has its own
        assert!(named(&all, "q", "Accounting").is_none() && save(&mut all, ("q", "Blog"), None, plan("Accounting", &[]), 1).is_ok());
        // renamed: who still says the old name means the same one; what isn't named stays
        save(&mut all, SHOP, Some(&a), Plan { name: Some("Books".into()), about: Some("Invoices".into()), bots: None }, 20).unwrap();
        let t = named(&all, "p", "Accounting").unwrap();
        assert_eq!((t.id.as_str(), t.name.as_str(), t.about.as_str(), t.bots.len()), (a.as_str(), "Books", "Invoices", 2));
        save(&mut all, SHOP, Some(&a), Plan { bots: Some(vec![member("c")]), ..Default::default() }, 20).unwrap();
        assert!(all[0].has(&member("c")) && !all[0].has(&member("a")));
        assert!(save(&mut all, SHOP, Some("gone"), plan("x", &[]), 1).is_err());
        assert!(save(&mut all, ("q", "Blog"), Some(&a), plan("x", &[]), 1).is_err());
    }

    #[test]
    fn one_that_devcat_made_by_itself_is_no_topic_until_it_is_kept() {
        let mut all: Vec<Topic> = serde_json::from_str(r#"[{"id":"1","projectId":"p","project":"Shop","name":"Fix the export","jobs":["j"],"hidden":false}]"#).unwrap();
        assert!(!all[0].made && named(&all, "p", "Fix the export").is_none());
        save(&mut all, SHOP, Some("1"), plan("Exports", &["a"]), 5).unwrap();
        assert!(named(&all, "p", "exports").is_some_and(|t| t.jobs == ["j"]));
    }

    #[test]
    fn what_follows_from_a_task_goes_where_it_did() {
        let mut all = vec![];
        save(&mut all, SHOP, None, plan("Exports", &["a"]), 10).unwrap();
        all[0].take(&["1".into(), "1".into()], 12);
        assert_eq!((all[0].jobs.len(), all[0].at), (1, 12));
        assert!(carry(&mut all, "1", "9", 50) && !carry(&mut all, "7", "8", 60) && !carry(&mut all, "", "8", 60));
        assert!(of(&all, "9").is_some() && of(&all, "8").is_none() && of(&all, "").is_none());
    }

    #[test]
    fn long_and_odd_names() {
        assert_eq!(name_of("\n  # \"Check   out\"\nmore"), "Check out");
        assert_eq!(name_of(&"word ".repeat(40)).chars().count(), 60);
    }
}
