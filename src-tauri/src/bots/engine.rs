//! Works the bots' jobs: one at a time per bot, a few side by side, each on the first of the bot's
//! AI accounts that has tokens left. Lives in the bots' process only (`host.rs`).
use super::harness::{self, Ev, Fail, Listener};
use super::model::*;
use super::rules::{self, Verdict3};
use super::store::{Store, plain_id};
use super::topics::{self, Member};
use crate::ai::AiProvider;
use crate::error::{AppError, AppResult};
use async_trait::async_trait;
use once_cell::sync::OnceCell;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::{Notify, broadcast, oneshot};

/// Bots that work at the same time (each is an agent with its own tools and builds).
const MAX_RUNNING: usize = 4;
/// A limit that doesn't say when it ends is tried again after this.
const LIMIT_GUESS: u64 = 30 * 60_000;
/// A connection that isn't logged in is tried again after this.
const LOGIN_WAIT: u64 = 10 * 60_000;
/// How long a bot waits, its turn open, for the user to answer.
const ANSWER_TIME: Duration = Duration::from_secs(12 * 60 * 60);
/// Longest details of one job (`logs/<job>.jsonl`).
const MAX_LOG: u64 = 4 * 1024 * 1024;
const KEEP_LOGS: usize = 300;

/// What phones are told about the bots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Tell {
    /// Every message of a bot.
    #[default]
    All,
    /// Only what waits for the user.
    Needs,
    Off,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub notify: Tell,
    /// Bots whose own choice differs from `notify`.
    pub notify_bots: HashMap<String, Tell>,
    /// Start with the computer and again after a crash (`service.rs`).
    pub keep_alive: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { notify: Tell::All, notify_bots: HashMap::new(), keep_alive: true }
    }
}

#[derive(Default)]
struct Running {
    job: String,
    stop: Arc<AtomicBool>,
    /// Stopped only to start again: what it's told changed (what changed).
    again: Option<String>,
    /// How many things that waited were dropped with it, when the user stopped it.
    dropped: usize,
    /// The text being written, and the last tool used.
    writing: String,
    doing: String,
    /// Agents it started that work now: their id and what each is for.
    agents: Vec<(String, String)>,
    /// Waits for the user, with its turn open.
    asks: usize,
    /// "It's time for …": goes into the chat with the first thing the task has to tell. One that finds
    /// nothing new leaves no trace there.
    opening: Option<Item>,
}

impl Running {
    fn agent_names(&self) -> Vec<&str> {
        self.agents.iter().map(|(_, n)| n.as_str()).collect()
    }
}

pub struct Engine {
    pub store: Mutex<Store>,
    pub settings: Mutex<Settings>,
    running: Mutex<HashMap<String, Running>>,
    waiting: Mutex<HashMap<String, oneshot::Sender<Value>>>,
    pub links: Mutex<super::sync::Links>,
    wake: Notify,
    pub events: broadcast::Sender<Value>,
    /// Cards being answered: two devices that press at the same moment count once.
    answering: Mutex<HashSet<String>>,
    /// Told once that a bot waits for tokens.
    told_wait: Mutex<HashSet<String>>,
    /// The process ends: what is stopped goes on when it's back.
    closing: AtomicBool,
}

static ENGINE: OnceCell<Arc<Engine>> = OnceCell::new();

pub fn get() -> AppResult<&'static Arc<Engine>> {
    ENGINE.get().ok_or_else(|| AppError::msg("The bots aren't running"))
}

/// What each of several bots that got the same message of the user is told with it.
const SEVERAL: &str = "\n\n(The user wrote this to several bots of the topic at once. Answer for your own part, briefly. Take on work only when it's clearly yours: the others read this too.)";
/// The longest message that goes to a bot on another computer (it takes no more: `sync::hear`).
pub const MAX_PASSED: usize = 8000;

/// Kept in a bot's chat for a topic only: what the user wrote there to a bot on another computer, and its answer.
fn passed(i: &Item) -> bool {
    i.data["passed"] == json!(true)
}

fn user(via: &str) -> From {
    From { kind: "user".into(), name: "you".into(), via: via.into(), ..Default::default() }
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max { s.to_string() } else { format!("{}…", s.chars().take(max).collect::<String>()) }
}

/// A slash command of the agent itself ("/compact"), also after the names of who it's for ("@Rex /compact").
/// It works only when the agent gets nothing but that. A path ("/tmp/x is full") isn't one.
fn command(text: &str, names: &[String]) -> Option<String> {
    let mut t = text.strip_suffix(SEVERAL).unwrap_or(text).trim();
    while let Some(rest) = t.strip_prefix('@') {
        let n = names.iter().map(|n| n.len()).filter(|n| *n > 0 && rest.get(..*n).is_some_and(|r| names.iter().any(|x| x.eq_ignore_ascii_case(r))) && rest[*n..].starts_with(|c: char| c.is_whitespace() || c == ',')).max()?;
        t = rest[n..].trim_start_matches(|c: char| c.is_whitespace() || c == ',');
    }
    let word = t.strip_prefix('/')?.split_whitespace().next()?;
    (t.as_bytes()[1].is_ascii_alphanumeric() && word.chars().all(|c| c.is_ascii_alphanumeric() || "-_:.".contains(c))).then(|| t.to_string())
}

/// "1 thing that waited was dropped too": what Stop says.
fn stopped_text(dropped: usize) -> String {
    match dropped {
        0 => "Stopped.".into(),
        1 => "Stopped. One more thing that waited for it is dropped too.".into(),
        n => format!("Stopped. {n} more things that waited for it are dropped too."),
    }
}

/// The Admin's bot for a project.
pub fn admin_id(project: &str) -> String {
    format!("admin-{}", project.chars().filter(|c| c.is_ascii_alphanumeric()).take(40).collect::<String>())
}

/// "yes", "ok", "create it": the user's typed answer to the one card that waits.
fn typed_yes(text: &str) -> bool {
    let t = text.trim().trim_end_matches(['.', '!']).to_lowercase();
    ["yes", "yes please", "ok", "okay", "sure", "create", "create it", "yes, create it", "do it", "go ahead", "approve", "ya", "oke"].contains(&t.as_str())
}

impl Engine {
    pub fn open(dir: PathBuf) -> AppResult<Arc<Engine>> {
        let mut store = Store::open(dir)?;
        std::fs::create_dir_all(store.dir().join("logs"))?;
        let settings: Settings = std::fs::read(store.dir().join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        // what was in the middle when the process ended: once more, then it's given up
        for j in store.jobs.iter_mut().filter(|j| j.state == JobState::Working) {
            if j.tries < 2 {
                j.state = JobState::Queued;
            } else {
                j.state = JobState::Failed;
                j.finished_at = Some(now_ms());
                j.result = "It was cut off twice (the computer or DevCat stopped).".into();
            }
        }
        store.save_jobs()?;
        // a question whose turn is gone can't be answered any more
        for id in store.bots.iter().map(|b| b.id.clone()).collect::<Vec<_>>() {
            let gone: Vec<Item> = store.chat(&id).iter().filter(|i| i.state == "open" && i.data["live"] == json!(true)).cloned().collect();
            for mut i in gone {
                i.state = "expired".into();
                store.put(&id, i)?;
            }
        }
        let links = super::sync::Links::load(store.dir());
        let e = Arc::new(Engine {
            store: Mutex::new(store),
            settings: Mutex::new(settings),
            running: Default::default(),
            waiting: Default::default(),
            links: Mutex::new(links),
            wake: Notify::new(),
            events: broadcast::channel(1024).0,
            answering: Default::default(),
            told_wait: Default::default(),
            closing: Default::default(),
        });
        let _ = ENGINE.set(e.clone());
        Ok(e)
    }

    pub fn dir(&self) -> PathBuf {
        self.store.lock().dir().to_path_buf()
    }

    fn emit(&self, v: Value) {
        let _ = self.events.send(v);
    }

    /// The bots or their work changed: whoever shows them asks again.
    pub fn changed(&self) {
        self.emit(json!({ "type": "state" }));
        self.wake.notify_waiters();
    }

    pub fn save_settings(&self, s: Settings) -> AppResult<()> {
        crate::network::store::write_private(&self.dir().join("settings.json"), &serde_json::to_vec_pretty(&s)?)?;
        *self.settings.lock() = s;
        self.changed();
        Ok(())
    }

    // ---------------------------------------------------------------- the chat

    /// Add an entry to a bot's chat, or change one. New ones from the bot are told to the phone.
    pub fn put(&self, bot: &str, mut item: Item) {
        let opening = self.running.lock().get_mut(bot).filter(|r| !item.job.is_empty() && r.job == item.job).and_then(|r| r.opening.take());
        if let Some(first) = opening {
            self.put(bot, first);
        }
        // what it asks is asked where the task is: in the topic's group chat
        if item.state == "open" && item.data["topic"].is_null() && let Some((t, _)) = self.topic_of(&item) {
            item.data["topic"] = json!(t);
        }
        let (new, b, told_there) = {
            let mut st = self.store.lock();
            let new = !st.chat(bot).iter().any(|i| i.id == item.id);
            // (the answer to what the user wrote on another computer is told there)
            let there = item.kind == "text" && !item.job.is_empty() && st.jobs.iter().any(|j| j.id == item.job && j.from.passed_on());
            if let Err(e) = st.put(bot, item.clone()) {
                eprintln!("bots: chat of {bot}: {e}");
            }
            (new, st.bot(bot).cloned().ok(), there)
        };
        self.emit(json!({ "type": "item", "bot": bot, "item": item }));
        let Some(b) = b.filter(|_| new) else { return };
        let needs = item.state == "open";
        let from_bot = item.from.kind == "bot" && item.from.id == b.id;
        // (what it writes to other bots is for them: the user reads it in the group chat)
        let to_bots = item.data["msg"].is_string();
        let answer = passed(&item) && item.from.kind == "bot";
        if needs || answer || (from_bot && !to_bots && matches!(item.kind.as_str(), "text" | "say" | "file")) || item.kind == "problem" {
            let topic = self.topic_of(&item);
            let mut open = json!({ "kind": "bot", "botId": b.id, "item": item.id, "topic": topic.as_ref().map(|t| &t.0) });
            if needs {
                open["tab"] = json!("review");
            }
            let tell = { let s = self.settings.lock(); s.notify_bots.get(&b.id).copied().unwrap_or(s.notify) };
            if !told_there && (tell == Tell::All || (tell == Tell::Needs && needs)) {
                let (title, text) = note(&b, &item, topic.as_ref().map(|t| t.1.as_str()));
                self.emit(json!({ "type": "notify", "title": title, "text": text, "needsYou": needs, "open": open }));
            }
            // (it isn't this bot's own word: nothing for its Telegram)
            if !answer {
                super::telegram::tell(self, &b, &item, needs, &open);
            }
        }
    }

    pub fn item(from: From, kind: &str, text: impl Into<String>, data: Value) -> Item {
        Item { id: new_id(), at: now_ms(), from, kind: kind.into(), text: text.into(), data, state: String::new(), job: String::new() }
    }

    fn notice(&self, bot: &str, job: &str, text: String) {
        self.put(bot, Item { job: job.into(), ..Engine::item(From { kind: "system".into(), ..Default::default() }, "notice", text, Value::Null) });
    }

    fn as_bot(b: &Bot) -> From {
        From { kind: "bot".into(), id: b.id.clone(), name: b.name.clone(), ..Default::default() }
    }

    // ---------------------------------------------------------------- topics

    /// A task's title, from its text.
    pub fn title(text: &str) -> String {
        clip(text.lines().next().unwrap_or("").trim(), 120)
    }

    pub fn member(b: &Bot) -> Member {
        Member { id: b.id.clone(), name: b.name.clone(), computer: String::new() }
    }

    fn topics<T>(&self, f: impl FnOnce(&mut Vec<topics::Topic>) -> T) -> T {
        let r = {
            let mut st = self.store.lock();
            let r = f(&mut st.topics);
            if let Err(e) = st.save_topics() {
                eprintln!("bots: topics: {e}");
            }
            r
        };
        self.changed();
        r
    }

    /// These tasks belong to a topic.
    fn take(&self, topic: &str, jobs: &[String]) {
        self.topics(|all| all.iter_mut().filter(|t| t.id == topic).for_each(|t| t.take(jobs, now_ms())));
    }

    /// The topic (id, name) an entry of a chat is shown in.
    fn topic_of(&self, i: &Item) -> Option<(String, String)> {
        topics::shown_in(&self.store.lock().topics, i).map(|t| (t.id.clone(), t.name.clone()))
    }

    /// Make a topic in the project of `bot` (or of `project`, its id), or change `topic`. Its id.
    pub fn topic_save(&self, topic: Option<&str>, project: &str, plan: topics::Plan) -> AppResult<String> {
        let (id, name) = {
            let st = self.store.lock();
            let project = topic.and_then(|id| st.topics.iter().find(|t| t.id == id)).map_or(project, |t| &t.project_id);
            st.bots.iter().find(|b| b.project_id == project).map(|b| (b.project_id.clone(), b.project.clone())).ok_or_else(|| AppError::msg("This project has no bots on this computer yet"))?
        };
        let bots = match plan.bots {
            None => None,
            Some(list) => {
                let st = self.store.lock();
                Some(list.into_iter().map(|m| match m.id.as_str() {
                    "" if m.name.trim().is_empty() || m.computer.trim().is_empty() => Err(AppError::msg("That bot isn't there any more")),
                    "" => Ok(Member { id: String::new(), name: clip(m.name.trim(), 80), computer: clip(m.computer.trim(), 80) }),
                    bot => st.bots.iter().find(|b| b.id == bot && b.project_id == id).map(Engine::member).ok_or_else(|| AppError::msg("That bot isn't there any more")),
                }).collect::<AppResult<Vec<_>>>()?)
            }
        };
        let id = self.topics(|all| topics::save(all, (&id, &name), topic, topics::Plan { bots, ..plan }, now_ms())).map_err(AppError::msg)?;
        self.back(&id);
        Ok(id)
    }

    /// A topic with the name of a deleted one is there again.
    fn back(&self, id: &str) {
        let mut st = self.store.lock();
        let Some((project, name)) = st.topics.iter().find(|t| t.id == id).map(|t| (t.project.clone(), t.name.clone())) else { return };
        let had = st.gone.len();
        st.gone.retain(|g| !g.covers(&project, &name, 0));
        if st.gone.len() != had
            && let Err(e) = st.save_gone()
        {
            eprintln!("bots: topics: {e}");
        }
    }

    /// The group chat goes, here and on the user's other computers that have it; what was said in it stays
    /// in each bot's own chat.
    pub fn topic_delete(&self, id: &str) {
        let Some(t) = self.store.lock().topics.iter().find(|t| t.id == id).cloned() else { return };
        let gone = topics::Gone::of(&t, now_ms());
        self.topics(|all| all.retain(|t| t.id != id));
        self.links.lock().send_all(&t.project, json!({ "kind": "topicGone", "gone": gone }));
        self.topic_gone(gone);
    }

    /// A topic was deleted, here or on another computer of the user: it's gone here too, and stays so.
    pub fn topic_gone(&self, gone: topics::Gone) {
        {
            let mut st = self.store.lock();
            st.gone.retain(|g| !(g.project == gone.project && g.names == gone.names && g.made == gone.made));
            st.gone.push(gone.clone());
            if let Err(e) = st.save_gone() {
                eprintln!("bots: topics: {e}");
            }
        }
        self.topics(|all| all.retain(|t| !gone.is(t)));
    }

    /// The topic in which `b` gives work or writes: the one it names, else the one its own task is in.
    /// `to`: who gets it.
    fn topic_for(&self, b: &Bot, job: &str, name: Option<&str>, to: &[(Member, bool)]) -> Result<Option<topics::Topic>, String> {
        let st = self.store.lock();
        let Some(name) = name else {
            return Ok(topics::of(&st.topics, job).filter(|t| t.made && to.iter().all(|(m, admin)| *admin || t.has(m))).cloned());
        };
        let Some(t) = topics::named(&st.topics, &b.project_id, name) else { return Ok(None) };
        let who = || t.bots.iter().map(|m| m.name.as_str()).collect::<Vec<_>>().join(", ");
        if !b.admin && !t.has(&Engine::member(b)) {
            return Err(format!("You aren't in the topic \"{}\" ({}). Leave the topic out, or ask the Admin to add you.", t.name, who()));
        }
        match to.iter().find(|(m, admin)| !admin && !t.has(m)) {
            Some((m, _)) => Err(format!("{} isn't in the topic \"{}\" ({}). Leave the topic out, or ask the Admin to add it.", m.name, t.name, who())),
            None => Ok(Some(t.clone())),
        }
    }

    /// What follows from a task belongs to its topics.
    fn carry(&self, from: &str, to: &str) {
        if topics::of(&self.store.lock().topics, from).is_some() {
            self.topics(|all| topics::carry(all, from, to, now_ms()));
        }
    }

    /// An answer to work given in `topic` (else: in the topics of the task it was given in).
    pub fn carry_to(&self, topic: Option<&str>, from: &str, to: &str) {
        match topic {
            Some(id) => self.topics(|all| {
                if let Some(t) = all.iter_mut().find(|t| t.id == id) {
                    t.take(&[to.to_string()], now_ms());
                }
            }),
            None => self.carry(from, to),
        }
    }

    /// A topic's group chat.
    pub fn topic(&self, id: &str, before: Option<&str>, limit: usize) -> AppResult<Value> {
        topics::chat(&mut self.store.lock(), id, before, limit).ok_or_else(|| AppError::msg("That topic isn't there any more"))
    }

    // ---------------------------------------------------------------- work

    /// Give a bot work. Its id.
    #[allow(clippy::too_many_arguments)]
    pub fn add_job(&self, bot: &str, kind: &str, title: &str, text: &str, from: From, handover: Option<Handover>, hops: u32) -> AppResult<String> {
        let job = Job {
            id: new_id(),
            bot: bot.into(),
            kind: kind.into(),
            title: Engine::title(title),
            text: text.into(),
            from,
            handover,
            state: JobState::Queued,
            created_at: now_ms(),
            started_at: None,
            finished_at: None,
            result: String::new(),
            hops,
            tries: 0,
            provider: String::new(),
        };
        let id = job.id.clone();
        {
            let mut st = self.store.lock();
            st.bot(bot)?;
            if st.jobs.iter().filter(|j| j.bot == bot && j.state == JobState::Queued).count() >= 100 {
                return Err(AppError::msg("This bot has 100 things waiting already"));
            }
            st.jobs.push(job);
            st.save_jobs()?;
        }
        self.changed();
        Ok(id)
    }

    /// A message of the user. A typed "yes" answers the one card that waits. `all`: the same message
    /// goes to several bots of the topic (the id its copies share).
    pub fn send(&self, bot: &str, text: &str, files: &[String], via: &str, topic: Option<&str>, all: Option<&str>) -> AppResult<()> {
        let text = text.trim();
        if text.is_empty() && files.is_empty() {
            return Err(AppError::msg("Type a message first"));
        }
        let b = self.store.lock().bot(bot)?.clone();
        if b.service.as_ref().is_some_and(|s| s.stage == "connected") {
            return Err(AppError::msg(format!("{} still runs in its old program. Move it to DevCat first (its page → Where it runs).", b.name)));
        }
        let mut item = Engine::item(user(via), "text", text, if files.is_empty() { Value::Null } else { json!({ "attached": files }) });
        if via != "telegram" && all.is_none() && typed_yes(text) {
            let open: Vec<String> = self.store.lock().chat(bot).iter().filter(|i| i.state == "open" && matches!(i.kind.as_str(), "draft" | "change")).map(|i| i.id.clone()).collect();
            if let [only] = open.as_slice() {
                self.put(bot, item);
                return self.answer(bot, only, json!({ "decision": "allow" }), via);
            }
        }
        let mut told = text.to_string();
        if !files.is_empty() {
            told.push_str(&format!("\n\nFiles the user attached:\n{}", files.join("\n")));
        }
        if all.is_some() {
            told.push_str(SEVERAL);
        }
        let job = self.add_job(bot, "message", text, &told, user(via), None, 0)?;
        // written in a topic's group chat: it stays in that topic
        if let Some(t) = topic.and_then(|t| self.store.lock().topics.iter().find(|x| x.id == t && x.project_id == b.project_id).cloned()) {
            self.take(&t.id, std::slice::from_ref(&job));
            item.data["topic"] = json!(t.id);
            if let Some(all) = all {
                item.data["msg"] = json!(clip(all, 64));
            }
        }
        item.job = job;
        self.put(bot, item);
        Ok(())
    }

    /// What the user wrote in a topic to bots of it that run on other computers (`to`: their names): each gets it the
    /// way it gets a word of another bot, so it's never an answer to a card there. The Admin's chat keeps it for the
    /// group chat, and the answers; the Admin isn't woken. `all`: as in `send`.
    pub fn pass_on(&self, topic: &str, to: &[String], text: &str, via: &str, all: Option<&str>) -> AppResult<()> {
        let text = text.trim();
        if text.is_empty() {
            return Err(AppError::msg("Type a message first"));
        }
        if text.chars().count() > MAX_PASSED {
            return Err(AppError::msg(format!("That's too long for a bot on another computer ({MAX_PASSED} characters at most)")));
        }
        let (t, holder) = {
            let st = self.store.lock();
            let t = st.topics.iter().find(|t| t.id == topic && t.made).cloned().ok_or_else(|| AppError::msg("That topic isn't there any more"))?;
            let holder = st.bots.iter().filter(|b| b.project_id == t.project_id).max_by_key(|b| b.admin).map(|b| b.id.clone()).ok_or_else(|| AppError::msg("This project has no bots here"))?;
            (t, holder)
        };
        let mut names: Vec<String> = vec![];
        for n in to {
            let m = t.bots.iter().find(|m| m.id.is_empty() && m.name.eq_ignore_ascii_case(n.trim())).ok_or_else(|| AppError::msg(format!("{n} isn't in \"{}\"", t.name)))?;
            if !self.links.lock().knows(&t.project, &m.name) {
                return Err(AppError::msg(format!("{} can't be reached: {} doesn't tell of it any more", m.name, m.computer)));
            }
            if !names.contains(&m.name) {
                names.push(m.name.clone());
            }
        }
        if names.is_empty() {
            return Err(AppError::msg("Say which bot it's for"));
        }
        let msg = all.map_or_else(new_id, |a| clip(a, 64));
        for n in &names {
            let mut body = json!({ "kind": "message", "job": "task", "from": holder, "by": "The user", "user": true, "several": all.is_some(), "text": text, "msg": msg, "to": names, "hops": 0 });
            about(&mut body, Some(&t));
            self.links.lock().give(&t.project, n, body);
        }
        // (the topic goes to the top of the list)
        self.take(&t.id, &[]);
        self.put(&holder, Engine::item(user(via), "text", text, json!({ "topic": t.id, "msg": msg, "to": names, "passed": true })));
        Ok(())
    }

    /// The user gives a bot one of their chats with an agent, to go on from there. The whole chat is
    /// kept as a file of the bot's, and its end goes into the message: some agents may not read a
    /// file outside their folder.
    pub fn hand_over(&self, bot: &str, c: &Handed, via: &str) -> AppResult<()> {
        let b = self.store.lock().bot(bot)?.clone();
        if b.service.as_ref().is_some_and(|s| s.stage == "connected") {
            return Err(AppError::msg(format!("{} still runs in its old program. Move it to DevCat first (its page → Where it runs).", b.name)));
        }
        let chat = c.conversation.trim();
        if chat.is_empty() {
            return Err(AppError::msg("There's no text in this chat to hand over yet"));
        }
        let task = Some(c.task.trim()).filter(|t| !t.is_empty()).unwrap_or("Go on with this from where the chat stops.");
        let line = |t: &str| clip(t.lines().next().unwrap_or("").trim(), 300);
        let (agent, title) = (line(&c.agent), line(&c.title));
        let dir = self.store.lock().files_dir(bot);
        std::fs::create_dir_all(&dir)?;
        let file = dir.join(format!("{}.md", new_id()));
        crate::network::store::write_private(&file, last(chat, MAX_HANDED).as_bytes())?;
        let end = last(chat, 12_000);
        let part = if chat.len() <= 12_000 { "text" } else { "end" };
        let mut told = format!("{task}\n\nThe user hands you a chat they had with {agent}: \"{title}\".\nIts folder: {}\n", line(&c.folder));
        if !c.branch.trim().is_empty() {
            told.push_str(&format!("Its git branch: {}\n", line(&c.branch)));
        }
        if !c.elsewhere.trim().is_empty() {
            told.push_str(&format!("That folder is on another computer ({}): only what was pushed is here. If you need changes that aren't, ask the user to push them.\n", line(&c.elsewhere)));
        }
        told.push_str(&format!("The whole chat is in {}\n\n<{part} of=\"the chat\">\n{end}\n</{part}>\n\nLook at the state of the files first: the chat may be older than they are. Say back with `bot_say`, in one or two sentences, what you understood and what you'll do. Then start.", file.display()));
        let mut item = Engine::item(user(via), "text", task, json!({ "handed": { "agent": agent, "title": title, "file": file.file_name().map(|n| n.to_string_lossy()) } }));
        item.job = self.add_job(bot, "message", &format!("{task} ({title})"), &told, user(via), None, 0)?;
        self.put(bot, item);
        Ok(())
    }

    /// The user's Stop: what it does ends, and what waited for it is dropped, or it would start with that
    /// at once. Who gave it the work isn't woken, only told with its next turn.
    pub fn stop(&self, bot: &str) {
        let now = now_ms();
        let (b, dropped) = {
            let mut st = self.store.lock();
            let Ok(b) = st.bot_mut(bot) else { return };
            b.stopped_at = now;
            let b = b.clone();
            let _ = st.save_bots();
            let mut dropped = vec![];
            for j in st.jobs.iter_mut().filter(|j| j.bot == bot && j.state == JobState::Queued) {
                j.state = JobState::Stopped;
                j.finished_at = Some(now);
                j.result = "Stopped".into();
                dropped.push(j.clone());
            }
            let _ = st.save_jobs();
            (b, dropped)
        };
        let running = self.running.lock().get_mut(bot).map(|r| {
            r.again = None;
            r.dropped += dropped.iter().filter(|j| j.id != r.job).count();
            r.doing = "Stopping".into();
            r.stop.store(true, Ordering::SeqCst);
            r.job.clone()
        });
        if running.is_none() && !dropped.is_empty() {
            self.notice(bot, "", stopped_text(dropped.len() - 1));
        }
        for j in dropped.iter().filter(|j| running.as_ref() != Some(&j.id)) {
            self.report_stopped(&b, j);
        }
        self.changed();
    }

    /// End what it does now; what waits stays in line (it's switched off, or its old program goes on).
    pub fn halt(&self, bot: &str) {
        if let Some(r) = self.running.lock().get_mut(bot) {
            r.again = None;
            r.stop.store(true, Ordering::SeqCst);
        }
    }

    /// What it's told changed while it works: it starts the same task again, with the new.
    fn again(&self, bot: &str, what: &str) {
        if let Some(r) = self.running.lock().get_mut(bot).filter(|r| !r.stop.load(Ordering::SeqCst)) {
            r.again = Some(what.into());
            r.doing = "Starting again with what changed".into();
            r.stop.store(true, Ordering::SeqCst);
        }
    }

    pub fn stop_all(&self) {
        self.running.lock().values().for_each(|r| r.stop.store(true, Ordering::SeqCst));
    }

    /// The process ends: stop the turns, to go on with them when it's back.
    pub async fn close(&self) {
        self.closing.store(true, Ordering::SeqCst);
        self.stop_all();
        for _ in 0..40 {
            if self.idle() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Returns once nothing holds the engine up (`host.rs` watches that it does).
    pub fn alive(&self) {
        drop(self.store.lock());
        drop(self.running.lock());
    }

    pub fn idle(&self) -> bool {
        self.running.lock().is_empty()
    }

    /// Drop work that hasn't started.
    pub fn cancel(&self, job: &str) -> AppResult<()> {
        {
            let mut st = self.store.lock();
            let j = st.jobs.iter_mut().find(|j| j.id == job && j.state == JobState::Queued).ok_or_else(|| AppError::msg("It isn't waiting any more"))?;
            j.state = JobState::Stopped;
            j.finished_at = Some(now_ms());
            st.save_jobs()?;
        }
        self.changed();
        Ok(())
    }

    /// Ask the user in the bot's chat and wait, its turn open.
    async fn ask_live(&self, bot: &Bot, job: &str, kind: &str, text: String, mut data: Value, stop: &AtomicBool) -> Option<Value> {
        data["live"] = json!(true);
        let item = Item { state: "open".into(), job: job.into(), ..Engine::item(Engine::as_bot(bot), kind, text, data) };
        let (tx, mut rx) = oneshot::channel();
        self.waiting.lock().insert(item.id.clone(), tx);
        self.asks(&bot.id, 1);
        self.put(&bot.id, item.clone());
        let end = tokio::time::Instant::now() + ANSWER_TIME;
        let answer = loop {
            tokio::select! {
                a = &mut rx => break a.ok(),
                _ = tokio::time::sleep(Duration::from_millis(300)) => {
                    if stop.load(Ordering::SeqCst) || tokio::time::Instant::now() > end {
                        break None;
                    }
                }
            }
        };
        self.asks(&bot.id, -1);
        self.waiting.lock().remove(&item.id);
        if answer.is_none() {
            self.put(&bot.id, Item { state: "expired".into(), ..item });
        }
        answer
    }

    fn asks(&self, bot: &str, by: isize) {
        if let Some(r) = self.running.lock().get_mut(bot) {
            r.asks = r.asks.saturating_add_signed(by);
        }
        self.emit(json!({ "type": "state" }));
    }

    /// The user's answer to a card.
    pub fn answer(&self, bot: &str, item: &str, answer: Value, via: &str) -> AppResult<()> {
        if !self.answering.lock().insert(item.into()) {
            return Err(AppError::msg("That was answered already"));
        }
        let r = self.answer_once(bot, item, answer, via);
        self.answering.lock().remove(item);
        r
    }

    fn answer_once(&self, bot: &str, item: &str, answer: Value, via: &str) -> AppResult<()> {
        let (b, mut i) = {
            let mut st = self.store.lock();
            let b = st.bot(bot)?.clone();
            let i = st.chat(bot).iter().find(|i| i.id == item).cloned().ok_or_else(|| AppError::msg("That question isn't there any more"))?;
            (b, i)
        };
        if i.state != "open" {
            return Err(AppError::msg("That was answered already"));
        }
        let yes = matches!(answer["decision"].as_str(), Some("allow" | "always"));
        // set aside: nothing is run, changed or answered, and the bot isn't woken for it
        let cancel = answer["decision"] == "cancel";
        i.state = if cancel { "cancelled" } else if i.kind == "question" { "answered" } else if yes { "allowed" } else { "denied" }.into();
        i.data["answer"] = answer.clone();
        i.data["answeredBy"] = json!(via);
        let waits = self.waiting.lock().remove(item);
        if let Some(tx) = waits {
            self.tell_others(&b, &i, via);
            self.put(bot, i);
            let _ = tx.send(answer);
            return Ok(());
        }
        if cancel {
            self.put(bot, i);
            self.changed();
            return Ok(());
        }
        if i.data["live"] == json!(true) {
            i.state = "expired".into();
            self.put(bot, i);
            return Err(AppError::msg("The bot doesn't wait for this any more"));
        }
        match i.kind.as_str() {
            "question" => {
                let said = said(&answer);
                self.tell_others(&b, &i, via);
                let job = self.add_job(bot, "reply", &said, &format!("You asked the user: {}\nThe user answered: {said}", i.text), user(via), None, 0)?;
                self.carry(&i.job, &job);
            }
            "approval" => {
                let command = i.data["run"].as_str().unwrap_or("").to_string();
                // (its rules may have changed since it asked)
                if let (true, Verdict3::Deny(why)) = (yes, rules::decide(&b, "Bash", &json!({ "command": command }))) {
                    return Err(AppError::msg(why));
                }
                if yes {
                    self.run_allowed(&b, command, i.job.clone());
                } else {
                    let note = answer["note"].as_str().filter(|n| !n.is_empty()).map(|n| format!(" They said: {n}")).unwrap_or_default();
                    let job = self.add_job(bot, "reply", "The command wasn't allowed", &format!("The user didn't allow this command, so it did not run: {command}{note}"), user(via), None, 0)?;
                    self.carry(&i.job, &job);
                }
            }
            "draft" if yes => {
                let new: Bot = serde_json::from_value(i.data["bot"].clone())?;
                let made = self.create(new, "Admin (you said yes)")?;
                i.data["made"] = json!(made.id);
                self.notice(bot, "", format!("{} is ready. Open its chat and tell it what to do, or ask me to.", made.name));
            }
            "change" if yes => {
                let told: Told = serde_json::from_value(i.data["after"].clone())?;
                self.change(i.data["botId"].as_str().unwrap_or(""), told, "Admin (you said yes)", i.data["what"].as_str().unwrap_or("Changed"))?;
            }
            "draft" | "change" => {
                let note = answer["note"].as_str().unwrap_or("");
                let job = self.add_job(bot, "reply", "Not like this", &format!("The user didn't accept that. {}", if note.is_empty() { "Ask what they'd like different, in one short question." } else { note }), user(via), None, 0)?;
                self.carry(&i.job, &job);
            }
            _ => {}
        }
        self.put(bot, i);
        Ok(())
    }

    /// The bots that wanted to ask the same hear the answer too (`asked_already`).
    fn tell_others(&self, asker: &Bot, i: &Item, via: &str) {
        if i.kind != "question" || i.state != "answered" {
            return;
        }
        let said = said(&i.data["answer"]);
        for o in i.data["also"].as_array().into_iter().flatten() {
            let (Some(id), Some(job), Some(q)) = (o["bot"].as_str(), o["job"].as_str(), o["question"].as_str()) else { continue };
            let text = format!("You wanted to ask the user: {q}\n{} had asked them already: {}\nThe user answered: {said}", asker.name, i.text);
            if let Ok(new) = self.add_job(id, "reply", &said, &text, user(via), None, 0) {
                self.carry(job, &new);
            }
        }
    }

    /// The user is asked a thing once. What the bot is told instead when this question (or this very
    /// command, for "approval") waits for the user already: its own, or one in a topic it is in. The
    /// same when the user set it aside today, unless they just wrote to the bot themselves.
    fn asked_already(&self, b: &Bot, job: &Job, kind: &str, what: &str) -> Option<String> {
        let day = now_ms().saturating_sub(24 * 3_600_000);
        let found = {
            let mut st = self.store.lock();
            let mine: HashSet<String> = st.topics.iter().filter(|t| t.made && t.project_id == b.project_id && (b.admin || t.has(&Engine::member(b)))).map(|t| t.id.clone()).collect();
            let team: Vec<(String, String)> = st.bots.iter().filter(|o| o.project_id == b.project_id).map(|o| (o.id.clone(), o.name.clone())).collect();
            team.into_iter().find_map(|(id, name)| {
                st.chat(&id)
                    .iter()
                    .rev()
                    .find(|i| {
                        i.kind == kind
                            && (i.state == "open" || (i.state == "cancelled" && i.at > day && job.from.kind != "user"))
                            && (id == b.id || i.data["topic"].as_str().is_some_and(|t| mine.contains(t)))
                            && if kind == "question" { same_question(&i.text, what) } else { i.data["run"].as_str().or(i.data["detail"].as_str()) == Some(what) }
                    })
                    .map(|i| (id.clone(), name, i.clone()))
            })
        };
        let (id, name, mut i) = found?;
        if i.state == "cancelled" {
            return Some("The user set this aside already: it isn't needed. Don't ask for it again and don't do it another way. Go on without it, or end your turn.".into());
        }
        if id == b.id {
            return Some("You asked the user this already, and they see it. Don't ask again: end your turn, the answer comes as a message.".into());
        }
        if kind == "question" {
            let mut also = i.data["also"].as_array().cloned().unwrap_or_default();
            if !also.iter().any(|o| o["bot"] == json!(b.id)) {
                also.push(json!({ "bot": b.id, "job": job.id, "question": what }));
                i.data["also"] = json!(also);
                self.put(&id, i.clone());
            }
            return Some(format!("{name} asked the user that already: \"{}\". Don't ask again: end your turn, the answer comes to you too.", clip(&i.text, 300)));
        }
        Some(format!("{name} asked the user already for this very command. Don't ask again: end your turn, or ask {name} how it went."))
    }

    /// What came for the bot that it wasn't woken for (`data.later`): work it gave that the user stopped, and
    /// answers that came after the user stopped it.
    fn later(&self, bot: &str) -> String {
        let new: Vec<Item> = self.store.lock().chat(bot).iter().filter(|i| i.data["later"] == json!(true) && i.data["told"] != json!(true)).cloned().collect();
        if new.is_empty() {
            return String::new();
        }
        let lines: Vec<String> = new.iter().map(|i| format!("- {} on \"{}\": {}", i.from.name, i.data["about"].as_str().unwrap_or(""), clip(&i.text, 700))).collect();
        for mut i in new {
            i.data["told"] = json!(true);
            self.put(bot, i);
        }
        format!("[Came meanwhile:\n{}]\n\n", lines.join("\n"))
    }

    /// What was changed in what the bot is told since this conversation heard of it. The instructions are the
    /// new ones in any case; but a long conversation holds much that was done by the old.
    fn news(&self, b: &Bot, j: &Job, key: &str) -> String {
        let known = b.knows.get(key);
        let new: Vec<&str> = b.history.iter().take_while(|c| Some(&c.id) != known).filter(|c| !c.before.name.is_empty()).take(5).map(|c| c.what.as_str()).collect();
        if new.is_empty() {
            return String::new();
        }
        let on = if j.started_at.is_some() { " You were stopped in the middle of this task to take it in: go on with the task from where you were." } else { "" };
        format!("[What you are told changed: {}. Your instructions are the new ones already. They count from now on, also where something else was said or done earlier in this conversation.{on}]\n\n", new.iter().rev().map(|w| format!("\"{}\"", w.trim_end_matches('.'))).collect::<Vec<_>>().join(", "))
    }

    /// What the user set aside since the bot's last turn: it isn't woken for that, only told.
    fn set_aside(&self, bot: &str) -> String {
        let gone: Vec<Item> = self.store.lock().chat(bot).iter().filter(|i| i.state == "cancelled" && i.data["live"] != json!(true) && i.data["told"] != json!(true)).cloned().collect();
        if gone.is_empty() {
            return String::new();
        }
        let lines: Vec<String> = gone.iter().map(|i| format!("- {}", clip(&i.text, 300))).collect();
        for mut i in gone {
            i.data["told"] = json!(true);
            self.put(bot, i);
        }
        format!("[The user set these aside: they aren't needed. Don't ask for them again.\n{}]\n\n", lines.join("\n"))
    }

    /// A command the user allowed (`bot_run`): DevCat runs it, the bot gets the output.
    fn run_allowed(&self, b: &Bot, command: String, from: String) {
        let b = b.clone();
        tokio::spawn(async move {
            let Ok(e) = get() else { return };
            let said = run_shell(&command, Path::new(&b.folder)).await;
            if let Ok(job) = e.add_job(&b.id, "reply", &format!("Ran: {command}"), &format!("The user allowed this command and DevCat ran it: {command}\n\n{said}"), user("app"), None, 0) {
                e.carry(&from, &job);
            }
        });
    }

    // ---------------------------------------------------------------- bots

    pub fn create(&self, mut b: Bot, by: &str) -> AppResult<Bot> {
        b.name = b.name.trim().to_string();
        if b.name.is_empty() || b.name.chars().count() > 40 {
            return Err(AppError::msg("Give the bot a name of at most 40 characters"));
        }
        if !Path::new(&b.folder).is_dir() {
            return Err(AppError::msg(format!("The project folder {} isn't there", b.folder)));
        }
        if let Some(why) = rules::problem(&b.rules) {
            return Err(AppError::msg(why));
        }
        if !plain_id(&b.id) {
            b.id = new_id();
        }
        b.created_at = now_ms();
        b.history = vec![Change { id: new_id(), at: now_ms(), by: by.into(), what: "Made the bot".into(), before: Told::default() }];
        for r in b.rules.iter_mut().filter(|r| r.id.is_empty()) {
            r.id = new_id();
        }
        for p in &mut b.plans {
            p.id = new_id();
            p.next_ms = None;
        }
        {
            let mut st = self.store.lock();
            if st.bots.iter().any(|o| o.id == b.id || (o.project_id == b.project_id && o.name.eq_ignore_ascii_case(&b.name))) {
                return Err(AppError::msg(format!("This project has a bot named {} already", b.name)));
            }
            st.bots.push(b.clone());
            st.save_bots()?;
        }
        self.changed();
        Ok(b)
    }

    /// The project's Admin, made when it's first opened.
    pub fn admin(&self, project_id: &str, project: &str, folder: &str, accounts: Vec<Account>) -> AppResult<Bot> {
        let id = admin_id(project_id);
        {
            let mut st = self.store.lock();
            if let Ok(b) = st.bot_mut(&id) {
                if b.folder != folder && !folder.is_empty() || b.project != project {
                    b.project = project.into();
                    b.folder = folder.into();
                    let b = b.clone();
                    st.save_bots()?;
                    return Ok(b);
                }
                return Ok(b.clone());
            }
        }
        self.create(
            Bot {
                id,
                name: "Admin".into(),
                admin: true,
                project_id: project_id.into(),
                project: project.into(),
                folder: folder.into(),
                role: "Makes the bots of this project with you, gives them work, and tells you how it goes.".into(),
                rules: rules::first_rules(),
                accounts,
                ..Default::default()
            },
            "DevCat",
        )
    }

    /// Change what a bot is told; what it was before stays in its history.
    pub fn change(&self, id: &str, told: Told, by: &str, what: &str) -> AppResult<Bot> {
        if let Some(why) = rules::problem(&told.rules) {
            return Err(AppError::msg(why));
        }
        let b = {
            let mut st = self.store.lock();
            let same_name = st.bot(id).map(|b| b.project_id.clone())?;
            if told.name.trim().is_empty() || st.bots.iter().any(|o| o.id != id && o.project_id == same_name && o.name.eq_ignore_ascii_case(told.name.trim())) {
                return Err(AppError::msg("Another bot of this project has that name, or it's empty"));
            }
            let b = st.bot_mut(id)?;
            let before = b.told();
            if before == told {
                return Ok(b.clone());
            }
            b.name = if b.admin { before.name.clone() } else { told.name.trim().into() };
            b.role = told.role;
            b.instructions = told.instructions;
            b.rules = told.rules;
            for r in b.rules.iter_mut().filter(|r| r.id.is_empty()) {
                r.id = new_id();
            }
            let other = (&before.role, &before.instructions, &before.rules) != (&b.role, &b.instructions, &b.rules);
            b.history.insert(0, Change { id: new_id(), at: now_ms(), by: by.into(), what: what.into(), before });
            b.history.truncate(50);
            let b = b.clone();
            st.save_bots()?;
            (b, other)
        };
        let (b, other) = b;
        if other {
            self.again(id, what);
        }
        self.changed();
        Ok(b)
    }

    /// Put a bot back to how it was before a change.
    pub fn undo(&self, id: &str, change: &str) -> AppResult<Bot> {
        let c = self.store.lock().bot(id)?.history.iter().find(|c| c.id == change).cloned().ok_or_else(|| AppError::msg("That change isn't in the history any more"))?;
        if c.before.name.is_empty() {
            return Err(AppError::msg("That's when the bot was made: there's nothing before it"));
        }
        self.change(id, c.before, "you", &format!("Undid: {}", c.what))
    }

    /// Everything about a bot but what it's told (`change`): accounts, effort, hours, plans….
    pub fn set(&self, id: &str, f: impl FnOnce(&mut Bot)) -> AppResult<Bot> {
        let b = {
            let mut st = self.store.lock();
            let b = st.bot_mut(id)?;
            f(b);
            let b = b.clone();
            st.save_bots()?;
            b
        };
        self.told_wait.lock().remove(id);
        self.changed();
        Ok(b)
    }

    pub fn delete(&self, id: &str) -> AppResult<()> {
        let b = self.store.lock().bot(id)?.clone();
        if b.admin {
            return Err(AppError::msg("The Admin belongs to the project and stays"));
        }
        self.stop(id);
        self.store.lock().forget_bot(id)?;
        super::telegram::forget(&b);
        self.changed();
        Ok(())
    }

    // ---------------------------------------------------------------- what the user sees

    pub fn state(&self) -> Value {
        let mut st = self.store.lock();
        let running = self.running.lock();
        let now = now_ms();
        let limits = st.limits.clone();
        let ids: Vec<String> = st.bots.iter().map(|b| b.id.clone()).collect();
        // everything that waits for the user, with the topic it's asked in
        let mut waiting: Vec<(String, Item)> = vec![];
        let last: HashMap<String, (Option<Item>, usize)> = ids
            .into_iter()
            .map(|id| {
                let chat = st.chat(&id);
                waiting.extend(chat.iter().filter(|i| i.state == "open").map(|i| (id.clone(), i.clone())));
                let needs = chat.iter().filter(|i| i.state == "open").count();
                (id.clone(), (chat.iter().rev().find(|i| i.kind != "notice" && !passed(i)).cloned(), needs))
            })
            .collect();
        let bots: Vec<Value> = st
            .bots
            .iter()
            .map(|b| {
                let mut v = serde_json::to_value(b).unwrap_or_default();
                // (its conversations' ids are nobody else's business)
                v.as_object_mut().map(|o| (o.remove("sessions"), o.remove("knows")));
                let queued = st.jobs.iter().filter(|j| j.bot == b.id && j.state == JobState::Queued).count();
                let r = running.get(&b.id);
                let wait = self.waits_for_tokens(b, &limits, now);
                let (item, needs) = last.get(&b.id).cloned().unwrap_or_default();
                let status = match r {
                    Some(r) if r.asks > 0 => "asks",
                    Some(_) => "working",
                    None if b.service.as_ref().is_some_and(|s| s.stage == "connected") => "elsewhere",
                    None if b.paused => "paused",
                    None if needs > 0 => "asks",
                    None if queued > 0 && wait.is_some() => "noTokens",
                    None if queued > 0 => "queued",
                    None => "idle",
                };
                v["status"] = json!(status);
                v["needs"] = json!(needs);
                v["queued"] = json!(queued);
                v["job"] = json!(r.map(|r| r.job.clone()));
                v["doing"] = json!(r.map(|r| r.doing.clone()));
                v["writing"] = json!(r.map(|r| r.writing.clone()));
                v["agents"] = json!(r.map(|r| r.agent_names()).unwrap_or_default());
                v["tokensAt"] = json!(wait);
                v["telegramNow"] = super::telegram::status(b);
                v["last"] = json!(item.map(|i| json!({ "at": i.at, "text": clip(&i.text, 200), "from": i.from.kind })));
                v
            })
            .collect();
        // what each works on, and the day's hours of the map
        let since = now.saturating_sub(48 * 3_600_000);
        let jobs: Vec<Value> = st
            .jobs
            .iter()
            .filter(|j| j.finished_at.is_none_or(|t| t > since))
            .map(|j| {
                let mut v = serde_json::to_value(j).unwrap_or_default();
                v["text"] = json!(clip(&j.text, 300));
                v["result"] = json!(clip(&j.result, 300));
                v
            })
            .collect();
        drop(running);
        waiting.sort_by_key(|(_, i)| i.at);
        let waiting: Vec<Value> = waiting.iter().map(|(b, i)| json!({ "bot": b, "topic": topics::shown_in(&st.topics, i).map(|t| &t.id), "item": i })).collect();
        let topics = topics::list(&mut st);
        json!({
            "bots": bots, "jobs": jobs, "topics": topics, "waiting": waiting, "limits": limits, "settings": *self.settings.lock(), "version": env!("DEVCAT_VERSION"),
            "keptAlive": super::service::installed(), "others": self.links.lock().directory(), "running": true,
            // it takes what the user writes to a topic's bots on other computers (`pass_on`)
            "passes": true,
        })
    }

    pub fn chat(&self, bot: &str, before: Option<&str>, limit: usize) -> AppResult<Value> {
        let mut st = self.store.lock();
        st.bot(bot)?;
        let all: Vec<&Item> = st.chat(bot).iter().filter(|i| !passed(i)).collect();
        let end = before.and_then(|id| all.iter().position(|i| i.id == id)).unwrap_or(all.len());
        let start = end.saturating_sub(limit.clamp(1, 200));
        Ok(json!({ "items": &all[start..end], "more": start > 0 }))
    }

    /// Every step of one job: what the agent said, the tools it used and what they brought back.
    pub fn log(&self, job: &str, from: u64) -> AppResult<Value> {
        let j = self.store.lock().jobs.iter().find(|j| j.id == job).cloned().ok_or_else(|| AppError::msg("That work isn't kept any more"))?;
        let text = std::fs::read_to_string(self.log_file(job)).unwrap_or_default();
        let all: Vec<Value> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        let b = self.store.lock().bot(&j.bot).cloned().ok();
        // Claude Code's session can be opened in a terminal
        let session = b.and_then(|b| b.sessions.get("claude").cloned().map(|s| json!({ "id": s, "folder": b.folder }))).filter(|_| crate::ai::kind_of(&j.provider) == Some(crate::ai::AiKind::Claude));
        Ok(json!({ "job": j, "steps": all.iter().skip(from as usize).collect::<Vec<_>>(), "total": all.len(), "session": session }))
    }

    fn log_file(&self, job: &str) -> PathBuf {
        self.dir().join("logs").join(format!("{}.jsonl", if plain_id(job) { job } else { "none" }))
    }

    fn note(&self, bot: &str, job: &str, kind: &str, text: &str) {
        self.note_of(bot, job, kind, text, None);
    }

    /// A step of a task; `agent`: one the bot started did it.
    fn note_of(&self, bot: &str, job: &str, kind: &str, text: &str, agent: Option<&str>) {
        let mut line = json!({ "at": now_ms(), "kind": kind, "text": clip(text, if kind == "output" { 6000 } else { 20_000 }) });
        if let Some(a) = agent {
            line["agent"] = json!(a);
        }
        let path = self.log_file(job);
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_LOG) {
            return;
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600));
            }
            let _ = f.write_all(format!("{line}\n").as_bytes());
        }
        self.emit(json!({ "type": "step", "bot": bot, "job": job, "step": line }));
    }

    fn tidy_logs(&self) {
        let Ok(d) = std::fs::read_dir(self.dir().join("logs")) else { return };
        let mut all: Vec<(std::time::SystemTime, PathBuf)> = d.flatten().filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path()))).collect();
        all.sort();
        let extra = all.len().saturating_sub(KEEP_LOGS);
        all.into_iter().take(extra).for_each(|(_, p)| drop(std::fs::remove_file(p)));
    }

    /// A file of a chat, by the id its entry has.
    pub fn file(&self, bot: &str, id: &str) -> AppResult<PathBuf> {
        if !plain_id(bot) || id.contains(['/', '\\']) || id.starts_with('.') {
            return Err(AppError::msg("No such file"));
        }
        let p = self.store.lock().files_dir(bot).join(id);
        if p.is_file() { Ok(p) } else { Err(AppError::msg("That file isn't there any more")) }
    }

    /// Keep a copy of a file and show it in the chat.
    pub fn show(&self, b: &Bot, job: &str, path: &Path, text: &str) -> AppResult<()> {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
        let bytes = std::fs::read(path)?;
        self.show_bytes(b, job, &name, &bytes, text)
    }

    pub fn show_bytes(&self, b: &Bot, job: &str, name: &str, bytes: &[u8], text: &str) -> AppResult<()> {
        let ext: String = Path::new(name).extension().map(|e| e.to_string_lossy().chars().filter(char::is_ascii_alphanumeric).take(8).collect()).unwrap_or_default();
        let id = if ext.is_empty() { new_id() } else { format!("{}.{}", new_id(), ext.to_lowercase()) };
        let dir = self.store.lock().files_dir(&b.id);
        std::fs::create_dir_all(&dir)?;
        crate::network::store::write_private(&dir.join(&id), bytes)?;
        let data = json!({ "file": id, "name": name, "size": bytes.len(), "image": picture_type(name).is_some() });
        self.put(&b.id, Item { job: job.into(), ..Engine::item(Engine::as_bot(b), "file", text, data) });
        Ok(())
    }

    // ---------------------------------------------------------------- the loop

    /// When every account of a bot waits for tokens: until when the first does.
    fn waits_for_tokens(&self, b: &Bot, limits: &HashMap<String, u64>, now: u64) -> Option<u64> {
        let until: Vec<u64> = b.accounts.iter().map(|a| limits.get(&a.provider).copied().filter(|t| *t > now).unwrap_or(0)).collect();
        until.iter().min().copied().filter(|t| *t > 0)
    }

    /// The next job a bot may start now.
    fn next(&self) -> Option<(Bot, Job)> {
        let running: HashSet<String> = self.running.lock().keys().cloned().collect();
        if running.len() >= MAX_RUNNING || self.closing.load(Ordering::SeqCst) {
            return None;
        }
        let now = now_ms();
        let st = self.store.lock();
        // the bot that waits longest first
        st.jobs
            .iter()
            .filter(|j| j.state == JobState::Queued && !running.contains(&j.bot))
            .filter_map(|j| Some((st.bot(&j.bot).ok()?, j)))
            .filter(|(b, j)| {
                let mine = j.from.wrote_user();
                !b.paused && !b.service.as_ref().is_some_and(|s| s.stage == "connected") && (mine || b.hours.now_open()) && self.waits_for_tokens(b, &st.limits, now).is_none()
            })
            // what the user says goes before what was planned
            .min_by_key(|(_, j)| (!j.from.wrote_user(), j.created_at))
            .map(|(b, j)| (b.clone(), j.clone()))
    }

    /// Plans that are due become jobs.
    fn plans(&self) {
        let now = now_ms();
        let mut due = vec![];
        {
            let mut st = self.store.lock();
            let mut touched = false;
            let busy: HashSet<String> = st.jobs.iter().filter(|j| j.kind == "schedule" && matches!(j.state, JobState::Queued | JobState::Working)).map(|j| j.title.clone() + &j.bot).collect();
            for b in st.bots.iter_mut().filter(|b| !b.paused && !b.service.as_ref().is_some_and(|s| s.stage == "connected")) {
                let id = b.id.clone();
                for p in b.plans.iter_mut().filter(|p| p.enabled) {
                    match p.next_ms {
                        Some(at) if at > now => {}
                        at => {
                            p.next_ms = crate::agent_jobs::next_after(&p.schedule, now);
                            touched = true;
                            // one that still waits from last time isn't added twice
                            if at.is_some() && !busy.contains(&(clip(p.text.lines().next().unwrap_or("").trim(), 120) + &id)) {
                                due.push((id.clone(), p.text.clone()));
                            }
                        }
                    }
                }
            }
            if touched {
                let _ = st.save_bots();
            }
        }
        for (bot, text) in due {
            let _ = self.add_job(&bot, "schedule", &text, &text, From { kind: "schedule".into(), ..Default::default() }, None, 0);
        }
    }

    pub async fn run(self: Arc<Self>) {
        self.tidy_logs();
        let mut reminded = std::time::Instant::now();
        loop {
            self.plans();
            if reminded.elapsed() > Duration::from_secs(15) {
                reminded = std::time::Instant::now();
                super::telegram::remind(&self);
            }
            self.limits_over();
            while let Some((b, j)) = self.next() {
                let stop = Arc::new(AtomicBool::new(false));
                self.running.lock().insert(b.id.clone(), Running { job: j.id.clone(), stop: stop.clone(), ..Default::default() });
                let e = self.clone();
                tokio::spawn(async move {
                    let bot = b.id.clone();
                    let (e2, id) = (e.clone(), j.id.clone());
                    if tokio::spawn(async move { e2.work(b, j, stop).await }).await.is_err() {
                        e.ended(&id, JobState::Failed, "DevCat made a mistake while it worked (a crash). Try again.");
                    }
                    e.running.lock().remove(&bot);
                    e.changed();
                });
                self.changed();
            }
            tokio::select! {
                _ = self.wake.notified() => {}
                _ = tokio::time::sleep(Duration::from_secs(2)) => {}
            }
        }
    }

    fn limits_over(&self) {
        let now = now_ms();
        let mut st = self.store.lock();
        let before = st.limits.len();
        st.limits.retain(|_, t| *t > now);
        if st.limits.len() != before {
            let _ = st.save_limits();
            self.told_wait.lock().clear();
        }
    }

    fn limited(&self, provider: &str, until: u64) {
        let mut st = self.store.lock();
        st.limits.insert(provider.into(), until.max(now_ms() + 60_000));
        let _ = st.save_limits();
    }

    fn ended(&self, job: &str, state: JobState, result: &str) {
        let mut st = self.store.lock();
        if let Some(j) = st.jobs.iter_mut().find(|j| j.id == job) {
            j.state = state;
            j.result = result.into();
            j.finished_at = (state != JobState::Queued).then(now_ms);
        }
        let _ = st.save_jobs();
    }

    fn job_set(&self, job: &str, f: impl FnOnce(&mut Job)) {
        let mut st = self.store.lock();
        if let Some(j) = st.jobs.iter_mut().find(|j| j.id == job) {
            f(j);
        }
        let _ = st.save_jobs();
    }

    async fn work(self: Arc<Self>, mut b: Bot, j: Job, stop: Arc<AtomicBool>) {
        // (dropped in the moment before it started)
        if !stop.load(Ordering::SeqCst) && !self.store.lock().jobs.iter().any(|x| x.id == j.id && x.state == JobState::Queued) {
            return;
        }
        self.job_set(&j.id, |j| {
            j.state = JobState::Working;
            j.started_at.get_or_insert_with(now_ms);
            j.tries += 1;
        });
        if j.kind == "schedule" {
            let there = self.store.lock().chat(&b.id).iter().rev().any(|i| i.kind == "task" && i.job == j.id);
            if let Some(r) = self.running.lock().get_mut(&b.id).filter(|_| !there) {
                r.opening = Some(Item { job: j.id.clone(), ..Engine::item(j.from.clone(), "task", &j.text, Value::Null) });
            }
        }
        let providers = crate::ai::providers().await.unwrap_or_default();
        let mut names = vec![];
        let mut last = String::new();
        // each account once, and once more for one whose conversation was gone
        let mut lost = false;
        let mut n = 0;
        let end = loop {
            if stop.load(Ordering::SeqCst) {
                break Some(Err(Fail::Stopped));
            }
            let Some(a) = b.accounts.get(n).cloned() else { break None };
            let Some(p) = providers.iter().find(|p| p.id == a.provider).cloned() else {
                last = "One of its AI accounts isn't in DevCat any more".into();
                n += 1;
                continue;
            };
            if self.store.lock().limits.get(&p.id).is_some_and(|t| *t > now_ms()) || self.used_up(&p).await {
                names.push(p.name.clone());
                n += 1;
                continue;
            }
            self.job_set(&j.id, |j| j.provider = p.id.clone());
            let r = self.clone().turn(&b, &j, &p, &a.model, stop.clone()).await;
            // (the conversation it has now)
            if let Ok(now) = self.store.lock().bot(&b.id) {
                b.sessions = now.sessions.clone();
                b.knows = now.knows.clone();
            }
            let next = b.accounts.get(n + 1).and_then(|a| providers.iter().find(|p| p.id == a.provider)).map(|p| p.name.clone());
            match r {
                Ok(text) => break Some(Ok(text)),
                Err(Fail::SessionLost) if !lost => {
                    lost = true;
                    let key = harness::session_key(&p);
                    b.sessions.remove(&key);
                    let _ = self.set(&b.id, |b| drop(b.sessions.remove(&key)));
                }
                Err(Fail::Limit { until, why }) => {
                    self.note(&b.id, &j.id, "problem", &why);
                    self.limited(&p.id, until.unwrap_or(now_ms() + LIMIT_GUESS));
                    if let Some(next) = next {
                        self.notice(&b.id, &j.id, format!("{} has no tokens left. Going on with {next}.", p.name));
                    }
                    names.push(p.name.clone());
                    n += 1;
                }
                Err(Fail::Login(why)) => {
                    self.note(&b.id, &j.id, "problem", &why);
                    self.limited(&p.id, now_ms() + LOGIN_WAIT);
                    self.notice(&b.id, &j.id, format!("{} isn't logged in{}", p.name, next.map(|n| format!(". Going on with {n}.")).unwrap_or_else(|| ": log in to it in the AI connections.".into())));
                    names.push(p.name.clone());
                    last = clip(&why, 300);
                    n += 1;
                }
                Err(f) => break Some(Err(f)),
            }
        };
        match end {
            Some(Ok(text)) => self.finish(&b, &j, &text),
            Some(Err(Fail::Stopped)) if self.closing.load(Ordering::SeqCst) => self.ended(&j.id, JobState::Queued, ""),
            Some(Err(Fail::Stopped)) => {
                let (again, dropped) = self.running.lock().get_mut(&b.id).map(|r| (r.again.take(), r.dropped)).unwrap_or_default();
                if let Some(what) = again {
                    self.ended(&j.id, JobState::Queued, "");
                    self.job_set(&j.id, |j| j.tries = j.tries.saturating_sub(1));
                    self.notice(&b.id, &j.id, format!("Starts this again with what changed: {what}"));
                } else {
                    self.ended(&j.id, JobState::Stopped, "Stopped");
                    self.notice(&b.id, &j.id, stopped_text(dropped));
                    self.report_stopped(&b, &j);
                }
            }
            Some(Err(Fail::Other(why))) => self.failed(&b, &j, &why),
            Some(Err(_)) => self.failed(&b, &j, "It couldn't go on with its conversation"),
            None if b.accounts.is_empty() => self.failed(&b, &j, "It has no AI account: pick one on its page (AI accounts)."),
            None if !names.is_empty() => {
                // back in line until the first account has tokens again
                self.ended(&j.id, JobState::Queued, "");
                self.job_set(&j.id, |j| j.tries = 0);
                let until = { let st = self.store.lock(); self.waits_for_tokens(&b, &st.limits, now_ms()) };
                if self.told_wait.lock().insert(b.id.clone()) {
                    let when = until.and_then(|t| chrono::DateTime::from_timestamp_millis(t as i64)).map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string()).unwrap_or_else(|| "soon".into());
                    let text = format!("None of my AI accounts can work now ({}). I go on by myself at {when}.", names.join(", "));
                    self.put(&b.id, Item { job: j.id.clone(), ..Engine::item(Engine::as_bot(&b), "problem", text, Value::Null) });
                }
            }
            None => self.failed(&b, &j, &last),
        }
    }

    /// Whether a login's plan is used up, where DevCat can tell.
    async fn used_up(&self, p: &AiProvider) -> bool {
        if !crate::ai::usage::shows_usage(p) {
            return false;
        }
        let Ok(Ok(u)) = tokio::time::timeout(Duration::from_secs(12), crate::ai::usage::ai_usage(Some(p.id.clone()), None)).await else { return false };
        let Some(w) = u.first().and_then(|u| u.windows.iter().filter(|w| w.percent >= 100.0).max_by_key(|w| w.resets_at.clone())) else { return false };
        let until = w.resets_at.as_deref().and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok()).map_or(0, |t| t.timestamp_millis().max(0) as u64);
        if until <= now_ms() {
            return false;
        }
        self.limited(&p.id, until);
        true
    }

    fn failed(&self, b: &Bot, j: &Job, why: &str) {
        self.note(&b.id, &j.id, "problem", why);
        self.ended(&j.id, JobState::Failed, why);
        self.put(&b.id, Item { job: j.id.clone(), ..Engine::item(Engine::as_bot(b), "problem", format!("I couldn't do it: {}", clip(why, 600)), Value::Null) });
        self.report(b, j, &format!("It couldn't do it: {why}"));
    }

    fn finish(&self, b: &Bot, j: &Job, text: &str) {
        let text = text.trim();
        // nothing happened, and the user didn't ask: nobody is told. (Who handed work over is.)
        let quiet = !j.from.wrote_user() && devcat_remote_client::nothing_new(text);
        self.ended(&j.id, JobState::Done, if quiet { "Nothing new" } else { text });
        if quiet {
            if j.handover.is_some() {
                self.report(b, j, "Nothing new.");
            }
            return;
        }
        if !text.is_empty() {
            self.put(&b.id, Item { job: j.id.clone(), ..Engine::item(Engine::as_bot(b), "text", text, Value::Null) });
            for p in linked_files(text, Path::new(&b.folder)) {
                let _ = self.show(b, &j.id, &p, "");
            }
        }
        self.report(b, j, if text.is_empty() { "(It ended without a word.)" } else { text });
    }

    /// Tell whoever gave the work how it ended. (An answer isn't answered.)
    fn report(&self, b: &Bot, j: &Job, text: &str) {
        if matches!(j.kind.as_str(), "reply" | "note") {
            return;
        }
        let said = format!("{} answered on \"{}\":\n\n{text}", b.name, j.title);
        match j.from.kind.as_str() {
            // the user stopped the one that asked, and it did nothing since: the answer doesn't set it going again
            "bot" if j.from.id != b.id && self.stopped_since(&j.from.id, j.created_at) => self.for_later(b, j, text),
            "bot" if j.from.id != b.id => {
                if let Ok(reply) = self.add_job(&j.from.id, "reply", &format!("{} answered: {}", b.name, j.title), &said, Engine::as_bot(b), None, j.hops + 1) {
                    self.carry(&j.id, &reply);
                    let topic = topics::of(&self.store.lock().topics, &j.id).map(|t| t.id.clone());
                    self.put(&j.from.id, Engine::item(Engine::as_bot(b), "text", text, json!({ "about": j.title, "topic": topic })));
                }
            }
            "computer" => self.links.lock().send(&j.from.computer, json!({ "kind": "result", "bot": j.from.id, "by": b.name, "title": j.title, "text": text, "hops": j.hops + 1 })),
            _ => {}
        }
    }

    /// The user stopped this work: whoever gave it learns it with its next turn. (Woken now, it would give it again.)
    fn report_stopped(&self, b: &Bot, j: &Job) {
        const SAID: &str = "The user stopped this.";
        if matches!(j.kind.as_str(), "reply" | "note") {
            return;
        }
        match j.from.kind.as_str() {
            "bot" if j.from.id != b.id => self.for_later(b, j, SAID),
            "computer" => self.links.lock().send(&j.from.computer, json!({ "kind": "result", "bot": j.from.id, "by": b.name, "title": j.title, "text": SAID, "stopped": true, "hops": j.hops + 1 })),
            _ => {}
        }
    }

    fn for_later(&self, b: &Bot, j: &Job, text: &str) {
        let topic = topics::of(&self.store.lock().topics, &j.id).map(|t| t.id.clone());
        self.put(&j.from.id, Engine::item(Engine::as_bot(b), "text", text, json!({ "about": j.title, "topic": topic, "later": true })));
    }

    /// Whether the user stopped this bot after `at`, and nothing came for it since.
    fn stopped_since(&self, bot: &str, at: u64) -> bool {
        let st = self.store.lock();
        let stopped = st.bot(bot).map_or(0, |b| b.stopped_at);
        stopped > at && !st.jobs.iter().any(|j| j.bot == bot && j.created_at > stopped)
    }

    // ---------------------------------------------------------------- one turn

    async fn turn(self: Arc<Self>, b: &Bot, j: &Job, p: &AiProvider, model: &str, stop: Arc<AtomicBool>) -> Result<String, Fail> {
        let key = harness::session_key(p);
        let session = b.sessions.get(&key).cloned();
        let claude = p.kind == crate::ai::AiKind::Claude;
        // (another program has our instructions only from a message, so its first one is never a command alone)
        let order = self.command_of(j).filter(|_| claude || session.is_some());
        self.note(&b.id, &j.id, "start", &format!("{}{}", p.name, if model.is_empty() { String::new() } else { format!(" · {model}") }));
        if claude && session.is_none() && order.as_ref().is_some_and(|o| ["/compact", "/clear"].contains(&o.split_whitespace().next().unwrap_or(""))) {
            return Ok("There's no conversation yet, so there is nothing to do.".into());
        }
        let bare = order.is_some();
        let text = match &order {
            Some(o) => o.clone(),
            None => self.message(b, j, &key, session.is_none(), claude),
        };
        let mut instructions = self.instructions(b, p);
        if !claude {
            instructions.push_str(&self.now(b));
        }
        let heard = if bare && session.is_some() { None } else { b.history.first().map(|c| c.id.clone()) };
        let on = Arc::new(Follow { engine: self.clone(), bot: b.clone(), job: j.id.clone(), key: key.clone(), stop, allowed: Default::default(), said: Default::default() });
        let mcp = super::mcp_config(b).ok();
        let turn = harness::Turn { bot: b.clone(), provider: p.clone(), model: model.into(), instructions, text, session, mcp, bare };
        let end = harness::run(turn, on).await;
        if let Some(id) = heard.filter(|_| !matches!(end, Err(Fail::Limit { .. } | Fail::Login(_) | Fail::SessionLost))) {
            let mut st = self.store.lock();
            if let Ok(b) = st.bot_mut(&b.id)
                && b.knows.insert(key, id.clone()).as_ref() != Some(&id)
            {
                let _ = st.save_bots();
            }
        }
        match (end, order) {
            (Ok(said), Some(o)) if said.trim().is_empty() => Ok(format!("{} is done.", o.split_whitespace().next().unwrap_or(""))),
            (end, _) => end,
        }
    }

    /// The agent's own slash command, when that's what the user wrote.
    fn command_of(&self, j: &Job) -> Option<String> {
        if !j.from.wrote_user() || j.handover.is_some() || j.kind != "message" {
            return None;
        }
        let st = self.store.lock();
        let mut names: Vec<String> = topics::of(&st.topics, &j.id).map(|t| t.bots.iter().map(|m| m.name.clone()).collect()).unwrap_or_default();
        names.extend(st.bot(&j.bot).map(|b| b.name.clone()));
        names.push("all".into());
        command(&j.text, &names)
    }

    /// What the agent gets for a job: the words, and before them only what it can't know.
    fn message(&self, b: &Bot, j: &Job, key: &str, new: bool, claude: bool) -> String {
        let mut text = if new { self.before(&b.id, &j.id) } else { self.news(b, j, key) };
        text.push_str(&self.later(&b.id));
        text.push_str(&self.set_aside(&b.id));
        // (the others have it with their instructions)
        if claude && !j.from.wrote_user() {
            text.push_str(&self.waits(b).map(|w| format!("[{w}]\n\n")).unwrap_or_default());
        }
        text.push_str(&self.around(j));
        text.push_str(&asked(j));
        if j.from.via == "telegram" && !b.telegram.instructions.trim().is_empty() {
            text.push_str(&format!("\n\n(How to answer on Telegram: {})", b.telegram.instructions.trim()));
        }
        text
    }

    /// The end of the chat, for a program that doesn't have the conversation.
    fn before(&self, bot: &str, job: &str) -> String {
        let mut st = self.store.lock();
        let lines: Vec<String> = st
            .chat(bot)
            .iter()
            .rev()
            .filter(|i| i.job != job && !passed(i) && matches!(i.kind.as_str(), "text" | "say" | "task" | "question"))
            .take(14)
            .map(|i| format!("{}: {}", if i.from.kind == "bot" && i.from.id == bot { "you" } else if i.from.kind == "user" { "the user" } else { &i.from.name }, clip(&i.text, 700)))
            .collect();
        if lines.is_empty() {
            return String::new();
        }
        format!("<earlier-in-this-chat>\n{}\n</earlier-in-this-chat>\n\n", lines.into_iter().rev().collect::<Vec<_>>().join("\n"))
    }

    /// The group chat a task comes from: what it's about and what was said last.
    fn around(&self, j: &Job) -> String {
        let mut st = self.store.lock();
        let Some(t) = topics::of(&st.topics, &j.id).filter(|t| t.made).cloned() else { return String::new() };
        let lately = topics::lately(&mut st, &t.id, &j.id, 12);
        let about = if t.about.is_empty() { String::new() } else { format!(" ({})", t.about) };
        let said = if lately.is_empty() { String::new() } else { format!(" What was said there last:\n{}", lately.iter().map(|l| format!("> {l}\n")).collect::<String>()) };
        format!("[In the topic \"{}\"{about}, with {}.]{said}\n\n", t.name, t.bots.iter().map(|m| m.name.as_str()).collect::<Vec<_>>().join(", "))
    }

    pub fn team(&self, b: &Bot) -> Vec<String> {
        let st = self.store.lock();
        let running = self.running.lock();
        let mut out: Vec<String> = st
            .bots
            .iter()
            .filter(|o| o.project_id == b.project_id && o.id != b.id)
            .map(|o| {
                let doing = match running.get(&o.id) {
                    Some(r) => format!("working on \"{}\"", st.jobs.iter().find(|j| j.id == r.job).map_or("", |j| &j.title)),
                    None if o.paused => "off".into(),
                    None if o.service.as_ref().is_some_and(|s| s.stage == "connected") => "runs outside DevCat, can't take work from here".into(),
                    None => "free".into(),
                };
                let last = st.jobs.iter().rev().find(|j| j.bot == o.id && j.finished_at.is_some()).map(|j| format!(" Last: \"{}\" ({}): {}", j.title, serde_json::to_value(j.state).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default(), clip(j.result.lines().next().unwrap_or(""), 160))).unwrap_or_default();
                format!("{}: {} ({doing}).{last}", o.name, o.role)
            })
            .collect();
        out.extend(self.links.lock().team(&b.project));
        out
    }

    /// What the user was asked already.
    fn waits(&self, b: &Bot) -> Option<String> {
        let asked = self.open_questions(b);
        (!asked.is_empty()).then(|| format!("The user was asked already. They see these and will answer. Don't ask any of it again, also not in other words:\n{}", asked.join("\n")))
    }

    /// What is different at each turn. Claude Code doesn't get it with its instructions: one changed word there
    /// makes it read the whole conversation again, at the full price.
    fn now(&self, b: &Bot) -> String {
        let mut s = format!("\n# Now\nIt's {}.\n", chrono::Local::now().format("%A %Y-%m-%d %H:%M"));
        let team = self.team(b);
        if !team.is_empty() {
            s.push_str(&format!("What your team does:\n{}\n", team.iter().map(|t| format!("- {t}")).collect::<Vec<_>>().join("\n")));
        }
        if let Some(w) = self.waits(b) {
            s.push_str(&format!("{w}\n"));
        }
        s
    }

    /// What a bot is told about itself, its rules and its team. The same words as long as nothing of that
    /// changes (`now` has the rest).
    fn instructions(&self, b: &Bot, p: &AiProvider) -> String {
        let mut s = String::new();
        let who = if b.admin {
            format!(
                "You are the Admin of the project \"{}\" in DevCat. The user talks to you to make bots, give them work and hear how things go. You don't do the project's work yourself: you find the right bot and give it the work with `bot_give`; when no bot fits, propose one with `bot_draft`.\n\
                 - Making a bot is a short talk, never a form: ask at most one or two questions when you don't know what it's responsible for, choose the rest yourself, and show the draft.\n\
                 - When the user asks something about everyone (\"merge all open pull requests\", \"what is everybody doing\"), look at `bot_team`, ask the bots it concerns, and give one answer when theirs came.\n\
                 - Change what a bot is told only with `bot_change`: it counts once the user said yes.\n\
                 - When the user wants a topic (a group chat of some bots about a subject), make it with `bot_topic`: pick the bots they name, else the ones whose job fits, and say who is in it. Don't make topics nobody asked for.",
                b.project
            )
        } else {
            format!("You are {}, a bot that works by itself for the user in the project \"{}\". Responsible for: {}", b.name, b.project, if b.role.is_empty() { "what the user gives you" } else { &b.role })
        };
        s.push_str(&who);
        s.push_str(&format!("\nYour folder: {}. This computer: {}.\n", b.folder, crate::remote::this_computer()));
        s.push_str("These instructions are always the newest: the user can change them at any time. Where something earlier in the conversation says otherwise, these count.\n");
        if !b.instructions.trim().is_empty() {
            s.push_str(&format!("\n# How you work\n{}\n", b.instructions.trim()));
        }
        for (kind, title) in [(RuleKind::Auto, "You do this by yourself"), (RuleKind::Ask, "Ask the user before you"), (RuleKind::Never, "You never")] {
            let lines: Vec<String> = b.rules.iter().filter(|r| r.kind == kind).map(|r| format!("- {}", r.text)).collect();
            if !lines.is_empty() {
                s.push_str(&format!("\n# {title}\n{}\n", lines.join("\n")));
            }
        }
        s.push_str(match rules::guard(p.kind) {
            rules::Guard::Asks => "\nWhen a rule makes you ask, just make the call: DevCat asks the user and you go on when they answered. Make that call alone, without the looking and reading around it, so that the question is only about what needs a yes.\n",
            _ => "\nWhat you must ask for, or is refused to you here, you ask for with `bot_run`.\n",
        });
        s.push_str("The user decides by your words, not by the code: they see the `description` of a command (`why` in `bot_run`), and the command itself only when they open it. So say in it, in the user's language and without code, what it does and for what, to whom or where something goes, and whether anything changes: \"Send the reply to the review of pull request 12, saying both points are fixed\", not \"Run gh pr comment\". It must be the whole truth about the command.\n");
        let mut team: Vec<String> = self.store.lock().bots.iter().filter(|o| o.project_id == b.project_id && o.id != b.id).map(|o| format!("{}: {}", o.name, o.role)).collect();
        team.extend(self.links.lock().mates(&b.project, |on, b| format!("{}: {} (on {on})", b["name"].as_str().unwrap_or(""), b["role"].as_str().unwrap_or(""))));
        if !team.is_empty() {
            s.push_str(&format!("\n# Your team\n{}\nWhat each does now, `bot_team` says. Give work to them, or ask them, with `bot_give`. The answer comes later as a message: end your turn, don't wait.\n", team.iter().map(|t| format!("- {t}")).collect::<Vec<_>>().join("\n")));
            let mut known: Vec<topics::Topic> = self.store.lock().topics.iter().filter(|t| t.made && t.project_id == b.project_id && (b.admin || t.has(&Engine::member(b)))).cloned().collect();
            known.sort_by_key(|t| std::cmp::Reverse(t.at));
            known.truncate(20);
            known.sort_by(|a, b| a.name.cmp(&b.name));
            if !known.is_empty() {
                let lines: Vec<String> = known.iter().map(|t| format!("- \"{}\"{}{}. In it: {}", t.name, if t.about.is_empty() { "" } else { ": " }, t.about.trim_end_matches('.'), t.bots.iter().map(|m| m.name.as_str()).collect::<Vec<_>>().join(", "))).collect();
                s.push_str(&format!("\n# Topics\nGroup chats the user has with you and the others, each about one subject:\n{}\nWork or a question that belongs to one goes there: name it in `bot_give`, and write to the others in it with `bot_message`. What belongs to none needs no topic.\n", lines.join("\n")));
            }
        }
        s.push_str(
            "\n# The chat\nThe user reads you in a chat, often on a phone, and can open the details of your work separately. So your answer is a summary: what you did, what came out, and what you need from them, in a few plain sentences. No logs, no long lists of files, no step by step.\n\
             - On longer work, say with `bot_say` in a sentence where you are, at the start and when something changes.\n\
             - Something to look at (a page you built, a design, a report) you show: `bot_screenshot` for a page, `bot_pdf` for a report, `bot_show` for a file you made.\n\
             - Work handed over to you: first say back in one or two sentences with `bot_say` what you understood and what you'll do, then start.\n\
             - Don't ask what you can find out or safely decide yourself; say what you decided.\n\
             - When you looked because of a plan, or another bot's answer or message, and there is nothing new, your whole answer is NOTHING_NEW: the user isn't told then. Never tell them that nothing happened, and in such a run say nothing with `bot_say` before there is something to tell. (When the user asks you, answer them.)\n\
             - Ask the user a thing once. What was asked in a topic is asked there: you don't ask it again in your own chat, and neither does another bot of the topic. Who waits for the same answer gets it too.\n",
        );
        if p.kind != crate::ai::AiKind::Claude && p.kind != crate::ai::AiKind::Agent && p.kind != crate::ai::AiKind::Opencode && p.kind != crate::ai::AiKind::Codex {
            s.push('\n');
            s.push_str(&super::tools::as_commands(b.admin, &super::shell_call(b)));
        }
        // (over MCP `devcat mcp` tells the memory, and the DevCat Agent has it)
        s
    }

    /// What waits for the user of this bot, and of the others in its topics.
    fn open_questions(&self, b: &Bot) -> Vec<String> {
        let mut st = self.store.lock();
        let team: Vec<(String, String)> = st.bots.iter().filter(|o| o.project_id == b.project_id).map(|o| (o.id.clone(), o.name.clone())).collect();
        let topics: HashMap<String, String> = st.topics.iter().filter(|t| t.made && t.project_id == b.project_id && (b.admin || t.has(&Engine::member(b)))).map(|t| (t.id.clone(), t.name.clone())).collect();
        let mut out = vec![];
        for (id, name) in team {
            for i in st.chat(&id).iter().filter(|i| i.state == "open") {
                let topic = i.data["topic"].as_str().and_then(|t| topics.get(t));
                if id == b.id || topic.is_some() {
                    out.push(format!("- {}{}: {}", if id == b.id { "You" } else { &name }, topic.map(|t| format!(", in \"{t}\"")).unwrap_or_default(), clip(&i.text.split_whitespace().collect::<Vec<_>>().join(" "), 300)));
                }
            }
        }
        out.truncate(20);
        out
    }

    // ---------------------------------------------------------------- the bots' tools

    pub async fn tool(&self, bot: &str, name: &str, input: &Value) -> Value {
        let ok = |t: &str| json!({ "text": t });
        match self.tool_inner(bot, name, input).await {
            Ok((text, images)) if images.is_empty() => ok(&text),
            Ok((text, images)) => json!({ "text": text, "images": images }),
            Err(e) => json!({ "text": e, "error": true }),
        }
    }

    async fn tool_inner(&self, bot: &str, name: &str, input: &Value) -> Result<(String, Vec<Value>), String> {
        let b = self.store.lock().bot(bot).cloned().map_err(|e| e.to_string())?;
        // its tools are for while it works: nothing else speaks for it
        let job_id = self.running.lock().get(bot).map(|r| r.job.clone()).ok_or("This bot isn't working now")?;
        let job = self.store.lock().jobs.iter().find(|j| j.id == job_id).cloned().ok_or("This bot isn't working now")?;
        let folder = PathBuf::from(&b.folder);
        let text = |k: &str| input[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        let need = |k: &str| text(k).ok_or(format!("Give \"{k}\""));
        let me = Engine::as_bot(&b);
        let put = |kind: &str, t: String, data: Value, open: bool| {
            self.put(&b.id, Item { job: job_id.clone(), state: if open { "open".into() } else { String::new() }, ..Engine::item(me.clone(), kind, t, data) });
        };
        let done = |t: &str| Ok((t.to_string(), vec![]));
        match name {
            "bot_say" => {
                put("say", clip(&need("text")?, 4000), Value::Null, false);
                done("Said.")
            }
            "bot_show" => {
                let mut roots = vec![folder.clone(), std::env::temp_dir()];
                if cfg!(unix) {
                    roots.push("/tmp".into());
                }
                let p = super::browser::file_in(&need("path")?, &roots)?;
                self.show(&b, &job_id, &p, &text("text").unwrap_or_default()).map_err(|e| e.to_string())?;
                done("The user sees it in the chat.")
            }
            "bot_screenshot" => {
                let url = super::browser::address(&need("page")?, &folder)?;
                let out = std::env::temp_dir().join(format!("devcat-shot-{}.png", new_id()));
                let size = |k: &str, d: u32| input[k].as_u64().map_or(d, |v| v.min(20_000) as u32);
                let r = super::browser::make(&url, &out, super::browser::Make::Picture { width: size("width", 1280), height: size("height", 800) }).await;
                let bytes = std::fs::read(&out).unwrap_or_default();
                let _ = std::fs::remove_file(&out);
                r?;
                self.show_bytes(&b, &job_id, "screenshot.png", &bytes, &text("text").unwrap_or_default()).map_err(|e| e.to_string())?;
                use base64::Engine as _;
                let seen = devcat_harness::images::limit(devcat_harness::tools::ToolOutput {
                    images: vec![devcat_harness::Block::Image { media_type: "image/png".into(), data: base64::engine::general_purpose::STANDARD.encode(&bytes) }],
                    ..devcat_harness::tools::ToolOutput::ok("")
                });
                let images = seen.images.iter().filter_map(|i| if let devcat_harness::Block::Image { media_type, data } = i { Some(json!({ "mediaType": media_type, "data": data })) } else { None }).collect();
                Ok(("The user sees this screenshot in the chat.".into(), images))
            }
            "bot_pdf" => {
                let url = super::browser::address(&need("page")?, &folder)?;
                let to = need("save_as")?;
                let rel = Path::new(&to);
                if !to.to_lowercase().ends_with(".pdf") || rel.is_absolute() || rel.components().any(|c| !matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir)) {
                    return Err("save_as is a path in your folder that ends in .pdf, like reports/june.pdf".into());
                }
                let parent = folder.join(rel).parent().map(Path::to_path_buf).unwrap_or(folder.clone());
                std::fs::create_dir_all(&parent).map_err(|e| e.to_string())?;
                // (a link in the path could lead out)
                let (real, root) = (std::fs::canonicalize(&parent).map_err(|e| e.to_string())?, std::fs::canonicalize(&folder).map_err(|e| e.to_string())?);
                if !real.starts_with(&root) {
                    return Err("That's outside your folder".into());
                }
                let out = real.join(rel.file_name().ok_or("Give a file name")?);
                super::browser::make(&url, &out, super::browser::Make::Pdf).await?;
                self.show(&b, &job_id, &out, &text("text").unwrap_or_default()).map_err(|e| e.to_string())?;
                Ok((format!("Saved {} and shown to the user in the chat.", out.display()), vec![]))
            }
            "bot_ask" => {
                let q = need("question")?;
                if let Some(why) = self.asked_already(&b, &job, "question", &q) {
                    return done(&why);
                }
                let options: Vec<Value> = input["options"].as_array().into_iter().flatten().filter_map(Value::as_str).take(6).map(|o| json!({ "label": o })).collect();
                put("question", q.clone(), json!({ "questions": [{ "question": q, "options": options }] }), true);
                done("Asked. End your turn now: the answer comes as your next message.")
            }
            "bot_run" => {
                let command = need("command")?;
                if let Verdict3::Deny(why) = rules::decide(&b, "Bash", &json!({ "command": command })) {
                    return Err(why);
                }
                if let Some(why) = self.asked_already(&b, &job, "approval", &command) {
                    return done(&why);
                }
                put("approval", text("why").unwrap_or_else(|| "May I run this?".into()), json!({ "run": command, "tool": "Bash", "summary": command }), true);
                done("Asked. End your turn now: if the user says yes, its output comes as your next message.")
            }
            "bot_team" => {
                let t = self.team(&b);
                Ok((if t.is_empty() { "You have no team yet: you're the only bot of this project.".into() } else { t.join("\n") }, vec![]))
            }
            "bot_give" => {
                if job.hops >= MAX_HOPS {
                    return Err("This went from bot to bot too often already. Finish it yourself, or tell the user what is missing.".into());
                }
                let to = need("bot")?;
                let h = handover(input)?;
                let other = self.store.lock().bots.iter().find(|o| o.project_id == b.project_id && o.name.eq_ignore_ascii_case(&to)).cloned();
                let named = text("topic");
                // (agents like to name things: a name nobody made a topic of is just left out)
                let extra = |t: &Option<topics::Topic>| if named.is_some() && t.is_none() { " (There's no topic of that name, so it went without one.)" } else { "" };
                match other {
                    Some(o) if o.id == b.id => Err("That's you".into()),
                    Some(o) if o.service.as_ref().is_some_and(|s| s.stage == "connected") => Err(format!("{} still runs outside DevCat and can't take work from here", o.name)),
                    Some(o) => {
                        let topic = self.topic_for(&b, &job_id, named.as_deref(), &[(Engine::member(&o), o.admin)])?;
                        let id = self.assign(&o, &h, me.clone(), job.hops + 1).map_err(|e| e.to_string())?;
                        if let Some(t) = &topic {
                            self.take(&t.id, &[id]);
                        }
                        put("task", h.task.clone(), json!({ "to": o.name, "toId": o.id, "topic": topic.as_ref().map(|t| &t.id) }), false);
                        Ok((format!("{} has it. Its answer comes to you as a message.{}", o.name, extra(&topic)), vec![]))
                    }
                    None => {
                        let Some(m) = self.elsewhere(&b.project, &to) else { return Err(format!("There's no bot named {to} in this project (see bot_team)")) };
                        let topic = self.topic_for(&b, &job_id, named.as_deref(), &[(m.clone(), false)])?;
                        let mut body = json!({ "kind": "job", "from": b.id, "by": b.name, "handover": h, "hops": job.hops + 1 });
                        about(&mut body, topic.as_ref());
                        self.links.lock().give(&b.project, &to, body);
                        put("task", h.task.clone(), json!({ "to": m.name, "computer": m.computer, "topic": topic.as_ref().map(|t| &t.id) }), false);
                        Ok((format!("{} (on {}) gets it. Its answer comes to you as a message.{}", m.name, m.computer, extra(&topic)), vec![]))
                    }
                }
            }
            "bot_message" => {
                if job.hops >= MAX_HOPS {
                    return Err("This went from bot to bot too often already. Finish it yourself, or tell the user what is missing.".into());
                }
                let (name, said) = (need("topic")?, clip(&need("text")?, 8000));
                let t = self.topic_for(&b, &job_id, Some(&name), &[])?.ok_or_else(|| format!("There's no topic \"{name}\". The user or the Admin makes them."))?;
                let names: Vec<String> = input["to"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|n| n.trim().to_lowercase()).collect();
                let mut to = t.bots.clone();
                if let Some(a) = self.store.lock().bots.iter().find(|o| o.admin && o.project_id == b.project_id && !names.is_empty()) {
                    to.push(Engine::member(a));
                }
                to.retain(|m| m.id != b.id && (names.is_empty() || names.contains(&m.name.to_lowercase())));
                if let Some(n) = names.iter().find(|n| !to.iter().any(|m| m.name.to_lowercase() == **n)) {
                    return Err(format!("{n} isn't in \"{}\" ({})", t.name, t.bots.iter().map(|m| m.name.as_str()).collect::<Vec<_>>().join(", ")));
                }
                if to.is_empty() {
                    return Err("Nobody else is in this topic".into());
                }
                let (msg, all) = (new_id(), to.iter().map(|m| m.name.clone()).collect::<Vec<_>>());
                // (one that only tells them something wakes nobody up again with its answers)
                let kind = if input["answer"] == json!(false) { "note" } else { "task" };
                let data = json!({ "topic": t.id, "msg": msg, "to": all });
                for m in &to {
                    if m.id.is_empty() {
                        let mut body = json!({ "kind": "message", "job": kind, "from": b.id, "by": b.name, "text": said, "msg": msg, "to": all, "hops": job.hops + 1 });
                        about(&mut body, Some(&t));
                        if self.links.lock().give(&b.project, &m.name, body).is_none() {
                            return Err(format!("{} can't be reached: its computer isn't known here any more", m.name));
                        }
                    } else {
                        self.write(&m.id, kind, &said, me.clone(), job.hops + 1, data.clone()).map_err(|e| format!("{}: {e}", m.name))?;
                    }
                }
                self.put(&b.id, Engine::item(me.clone(), "text", said, data));
                Ok((format!("{} got it.{}", all.join(", "), if kind == "task" { " What they answer comes to you as a message: end your turn, don't wait." } else { "" }), vec![]))
            }
            "bot_topic" if b.admin => {
                let name = need("topic")?;
                let there = topics::named(&self.store.lock().topics, &b.project_id, &name).cloned();
                let mut bots = None;
                if let Some(list) = input["bots"].as_array() {
                    let mut who = vec![];
                    for n in list.iter().filter_map(Value::as_str).map(str::trim).filter(|n| !n.is_empty()) {
                        let here = self.store.lock().bots.iter().find(|o| o.project_id == b.project_id && o.name.eq_ignore_ascii_case(n)).cloned();
                        match here {
                            // (the Admin is in every topic)
                            Some(o) if o.admin => {}
                            Some(o) => who.push(Engine::member(&o)),
                            None => who.push(self.elsewhere(&b.project, n).ok_or(format!("There's no bot named {n} (see bot_team)"))?),
                        }
                    }
                    bots = Some(who);
                }
                if there.is_none() && bots.as_ref().is_none_or(Vec::is_empty) {
                    return Err("Say which bots are in it (see bot_team)".into());
                }
                let plan = topics::Plan { name: text("new_name").or(there.is_none().then_some(name)), about: text("about"), bots };
                let id = self.topic_save(there.as_ref().map(|t| t.id.as_str()), &b.project_id, plan).map_err(|e| e.to_string())?;
                let t = self.store.lock().topics.iter().find(|t| t.id == id).cloned().ok_or("That topic isn't there any more")?;
                let who = t.bots.iter().map(|m| m.name.as_str()).collect::<Vec<_>>().join(", ");
                self.notice(&b.id, &job_id, format!("Topic \"{}\" {}: {who}", t.name, if there.is_some() { "changed" } else { "made" }));
                Ok((format!("The topic \"{}\" has: {who}. The user finds it in the list under Topics. Deleting one is up to the user (right-click it there).", t.name), vec![]))
            }
            "bot_draft" if b.admin => {
                let named = |k: &str, kind: RuleKind| -> Vec<Rule> {
                    input[k].as_array().into_iter().flatten().filter_map(|r| rule_of(r, kind)).collect()
                };
                let mut rules: Vec<Rule> = named("does", RuleKind::Auto).into_iter().chain(named("asks", RuleKind::Ask)).chain(named("never", RuleKind::Never)).collect();
                // what leaves the computer always asks at first; the user can change that
                rules::add_first(&mut rules);
                let plans: Vec<Planned> = input["plans"].as_array().into_iter().flatten().filter_map(plan_of).collect();
                let new = Bot { name: need("name")?, project_id: b.project_id.clone(), project: b.project.clone(), folder: b.folder.clone(), role: need("role")?, instructions: text("instructions").unwrap_or_default(), rules, plans, accounts: b.accounts.clone(), effort: b.effort.clone(), ..Default::default() };
                if let Some(why) = rules::problem(&new.rules) {
                    return Err(why);
                }
                if self.store.lock().bots.iter().any(|o| o.project_id == b.project_id && o.name.eq_ignore_ascii_case(&new.name)) {
                    return Err(format!("There is a bot named {} already: change it with bot_change, or pick another name", new.name));
                }
                put("draft", format!("A new bot: {}", new.name), json!({ "bot": new }), true);
                done("The user sees the draft with Create and Change. End your turn now, with one sentence about it.")
            }
            "bot_change" if b.admin => {
                let who = need("bot")?;
                let o = self.store.lock().bots.iter().find(|o| o.project_id == b.project_id && o.name.eq_ignore_ascii_case(&who)).cloned().ok_or(format!("There's no bot named {who}"))?;
                let mut after = o.told();
                after.name = text("name").unwrap_or(after.name);
                after.role = text("role").unwrap_or(after.role);
                after.instructions = text("instructions").unwrap_or(after.instructions);
                if let Some(list) = input["rules"].as_array() {
                    after.rules = list.iter().filter_map(|r| rule_of(r, serde_json::from_value(r["kind"].clone()).ok()?)).collect();
                }
                if let Some(why) = rules::problem(&after.rules) {
                    return Err(why);
                }
                if after == o.told() {
                    return Err("That changes nothing".into());
                }
                let what = need("what")?;
                put("change", what.clone(), json!({ "botId": o.id, "bot": o.name, "what": what, "before": o.told(), "after": after }), true);
                done("The user sees the change with Yes and No. It doesn't count yet. End your turn now.")
            }
            _ => Err(format!("There's no tool {name} here")),
        }
    }

    /// A bot of this project on another computer.
    fn elsewhere(&self, project: &str, name: &str) -> Option<Member> {
        self.links.lock().member(project, name)
    }

    /// What another bot writes to this one in a topic (`data.topic`).
    pub fn write(&self, to: &str, kind: &str, text: &str, from: From, hops: u32, data: Value) -> AppResult<()> {
        let told = if data["several"] == json!(true) { format!("{text}{SEVERAL}") } else { text.to_string() };
        let id = self.add_job(to, kind, text, &told, from.clone(), None, hops)?;
        if let Some(t) = data["topic"].as_str() {
            self.take(t, std::slice::from_ref(&id));
        }
        self.put(to, Item { job: id, ..Engine::item(from, "text", text, data) });
        Ok(())
    }

    /// Work from a topic on another computer belongs to the one of that name here; it's made when it
    /// isn't there yet, with the two it is between. Not one the user deleted (`since`: when it was made there).
    pub fn join(&self, to: &Bot, name: &str, about: &str, other: Member, since: u64) -> Option<String> {
        {
            let st = self.store.lock();
            if let Some(t) = topics::named(&st.topics, &to.project_id, name) {
                return Some(t.id.clone());
            }
            if st.gone.iter().any(|g| g.covers(&to.project, name, since)) {
                return None;
            }
        }
        let plan = topics::Plan { name: Some(name.into()), about: Some(about.into()), bots: Some(vec![Engine::member(to), other]) };
        let id = self.topics(|all| topics::save(all, (&to.project_id, &to.project), None, plan, now_ms())).ok()?;
        self.back(&id);
        Some(id)
    }

    /// Give a bot work with everything it has to know.
    pub fn assign(&self, to: &Bot, h: &Handover, from: From, hops: u32) -> AppResult<String> {
        let id = self.add_job(&to.id, "task", &h.task, "", from.clone(), Some(h.clone()), hops)?;
        self.put(&to.id, Item { job: id.clone(), ..Engine::item(from, "task", &h.task, json!({ "handover": h })) });
        Ok(id)
    }

    /// The tools of the user's other agents (Claude Code in a terminal).
    pub fn agent_tool(&self, name: &str, input: &Value, agent: &str, folder: &Path, project: Option<&str>) -> Value {
        match self.agent_tool_inner(name, input, agent, folder, project) {
            Ok(t) => json!({ "text": t }),
            Err(e) => json!({ "text": e, "error": true }),
        }
    }

    fn agent_tool_inner(&self, name: &str, input: &Value, agent: &str, folder: &Path, project: Option<&str>) -> Result<String, String> {
        let bots: Vec<Bot> = self.store.lock().bots.iter().filter(|b| super::client::reaches(b, folder, project)).cloned().collect();
        let find = |n: &str| bots.iter().find(|b| b.name.eq_ignore_ascii_case(n.trim())).cloned();
        let project_name = bots.first().map(|b| b.project.clone()).unwrap_or_default();
        match name {
            "bot_list" => {
                let Some(admin) = bots.iter().find(|b| b.admin).or(bots.first()) else { return Ok("There are no bots for this folder's project.".into()) };
                let mut lines = self.team(admin);
                lines.insert(0, format!("{}: {}", admin.name, admin.role));
                Ok(lines.join("\n"))
            }
            "bot_assign" => {
                let to = input["bot"].as_str().unwrap_or("");
                let h = handover(input)?;
                let from = From { kind: "agent".into(), name: agent.into(), via: agent.into(), ..Default::default() };
                if let Some(o) = find(to) {
                    if o.service.as_ref().is_some_and(|s| s.stage == "connected") {
                        return Err(format!("{} still runs outside DevCat: the user has to move it first (its page → Where it runs)", o.name));
                    }
                    let id = self.assign(&o, &h, from, 0).map_err(|e| e.to_string())?;
                    return Ok(format!("{} has it (task {id}). It says back what it understood in its chat; `bot_status` tells how it goes. Tell the user it's handed over.", o.name));
                }
                if self.links.lock().knows(&project_name, to) {
                    if let Some(why) = unpushed(folder, &h.branch) {
                        return Err(why);
                    }
                    let computer = self.links.lock().give(&project_name, to, json!({ "kind": "job", "from": "", "by": agent, "handover": h, "hops": 0 })).unwrap_or_default();
                    self.links.lock().save();
                    return Ok(format!("{to} works on {computer}: it gets this as soon as that computer is connected. Tell the user it's handed over."));
                }
                let names: Vec<&str> = bots.iter().map(|b| b.name.as_str()).collect();
                Err(format!("There's no bot named {to:?} for this project. There are: {}", names.join(", ")))
            }
            "bot_status" => {
                let only = input["bot"].as_str().and_then(find).map(|b| b.id);
                let task = input["task_id"].as_str().map(str::trim).filter(|t| !t.is_empty());
                let st = self.store.lock();
                let ids: HashSet<&str> = bots.iter().map(|b| b.id.as_str()).collect();
                let lines: Vec<String> = st
                    .jobs
                    .iter()
                    .rev()
                    .filter(|j| ids.contains(j.bot.as_str()) && j.kind != "reply" && only.as_ref().is_none_or(|o| *o == j.bot) && task.is_none_or(|t| t == j.id))
                    .take(12)
                    .map(|j| {
                        let who = bots.iter().find(|b| b.id == j.bot).map_or("", |b| &b.name);
                        let state = serde_json::to_value(j.state).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
                        format!("[{}] {who}: {} — {state}{}", j.id, j.title, if j.result.is_empty() { String::new() } else { format!(": {}", if task.is_some() { j.result.clone() } else { clip(&j.result, 240) }) })
                    })
                    .collect();
                Ok(if lines.is_empty() { "No tasks.".into() } else { lines.join("\n") })
            }
            _ => Err(format!("There's no tool {name}")),
        }
    }
}

fn rule_of(r: &Value, kind: RuleKind) -> Option<Rule> {
    let text = r.as_str().or(r["text"].as_str())?.trim().to_string();
    let patterns = r["patterns"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
    (!text.is_empty()).then(|| Rule { id: new_id(), kind, text, patterns })
}

fn plan_of(p: &Value) -> Option<Planned> {
    use crate::agent_jobs::Schedule;
    let schedule = match (p["every_minutes"].as_u64(), p["time"].as_str()) {
        (Some(m), _) => Schedule::Every { minutes: m.clamp(5, 60 * 24 * 7) as u32 },
        (_, Some(t)) if minutes(t).is_some() => Schedule::Daily { time: t.into(), days: p["days"].as_array().into_iter().flatten().filter_map(Value::as_u64).filter(|d| (1..=7).contains(d)).map(|d| d as u8).collect() },
        _ => return None,
    };
    Some(Planned { id: new_id(), text: p["text"].as_str()?.into(), schedule, enabled: true, next_ms: None })
}

/// The five parts of a handover, each filled in.
pub fn handover(input: &Value) -> Result<Handover, String> {
    let need = |k: &str| {
        input[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from).ok_or(format!("\"{k}\" is missing: the bot saw nothing of this conversation. Fill in every part (\"nothing yet\" or \"none\" where that's so)."))
    };
    Ok(Handover { task: need("task")?, done: need("done")?, left: need("left")?, finished_when: need("finished_when")?, branch: need("branch")? })
}

/// Why work on `branch` can't go to another computer yet: its commits aren't pushed.
fn unpushed(folder: &Path, branch: &str) -> Option<String> {
    let branch = branch.trim();
    if branch.is_empty() || branch.eq_ignore_ascii_case("none") || branch.starts_with('-') {
        return None;
    }
    let git = |args: &[&str]| std::process::Command::new("git").arg("-C").arg(folder).args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    let ahead = git(&["rev-list", "--count", branch, "--not", "--remotes"])?;
    (ahead != "0").then(|| format!("{branch} has {ahead} commit(s) that aren't pushed, and this bot works on another computer. Push the branch first (ask the user if you may), then assign it again."))
}

/// Says which topic a piece for another computer is of.
fn about(body: &mut Value, t: Option<&topics::Topic>) {
    if let Some(t) = t {
        // (`made`: DevCat 0.46 sent the task's text as a topic's name)
        (body["topic"], body["about"], body["made"], body["since"]) = (json!(t.name), json!(t.about), json!(true), json!(t.created_at));
    }
}

/// The user's answer to a question card, as text.
fn said(answer: &Value) -> String {
    answer["answers"].as_object().map(|a| a.values().filter_map(Value::as_str).collect::<Vec<_>>().join("; ")).unwrap_or_default()
}

/// Whether two questions are the same one, said a bit differently. What has a digit (#12, 0.48) must
/// be the same in both: "Merge #12?" isn't "Merge #13?".
fn same_question(a: &str, b: &str) -> bool {
    let words = |t: &str| -> HashSet<String> { t.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect() };
    let (a, b) = (words(a), words(b));
    let numbers = |s: &HashSet<String>| s.iter().filter(|w| w.chars().any(|c| c.is_ascii_digit())).cloned().collect::<HashSet<_>>();
    let both = a.intersection(&b).count();
    both > 0 && numbers(&a) == numbers(&b) && both * 10 >= a.union(&b).count() * 8
}

/// A Markdown text as a notification or a chat app without Markdown shows it. `links`: keep where
/// they lead.
pub fn plain(text: &str, links: bool) -> String {
    static LINK: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"!?\[([^\]\n]+)\]\(<?([^)>\s]+)>?\)").unwrap());
    static MARK: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?m)\*\*|__|`+|^#{1,6}\s+|^>\s?").unwrap());
    let t = LINK.replace_all(text, if links { "$1 ($2)" } else { "$1" });
    // (an address may hold "__")
    if links && t.contains("://") { t.replace("**", "").replace('`', "") } else { MARK.replace_all(&t, "").into_owned() }
}

/// A notification about an entry of a bot's chat: what it is and who it's from, then only its words.
fn note(b: &Bot, i: &Item, topic: Option<&str>) -> (String, String) {
    let what = match i.kind.as_str() {
        "approval" => "Approval",
        "question" => "Question",
        "draft" => "New bot",
        "change" => "Rule change",
        "problem" => "Problem",
        "file" => "File",
        "say" => "Update",
        _ => "Message",
    };
    let who = if passed(i) { i.from.name.clone() } else if b.admin { format!("Admin of {}", b.project) } else { b.name.clone() };
    let place = topic.map(|t| format!(" in {t}")).unwrap_or_default();
    // (the title says already that it asks)
    let text = i.text.trim().trim_start_matches("May I do this? ").trim_start_matches("May I run this? ");
    let text = match (text, i.data["name"].as_str()) {
        ("", Some(file)) => file,
        _ => text,
    };
    (format!("{what} · {who}{place}"), clip(&plain(text, false), 400))
}

/// What a job says to the bot. The user's words stay as they are, whatever they were written on.
fn asked(j: &Job) -> String {
    let who = match j.from.kind.as_str() {
        "user" => "The user".to_string(),
        "schedule" => "Your plan (it's time for this)".into(),
        "bot" => format!("{} (a bot of your team)", j.from.name),
        "agent" => format!("{} hands work over to you, as the user asked", j.from.name),
        "computer" => format!("{} (on another computer of the user)", j.from.name),
        _ => "DevCat".into(),
    };
    match &j.handover {
        Some(h) => format!("[{who}]\nTask: {}\nDone already: {}\nLeft to do: {}\nFinished when: {}\nBranch: {}\n\nFirst say back with `bot_say`, in one or two sentences, what you understood and what you'll do. Then start.{}", h.task, h.done, h.left, h.finished_when, h.branch, if matches!(j.from.kind.as_str(), "bot" | "computer") { " What you say last goes back to who gave you this by itself: don't send it with `bot_give`." } else { "" }),
        None if j.from.wrote_user() => j.text.clone(),
        None => format!("[{who}]\n{}\n\n(If nothing is new and there is nothing to do, answer only NOTHING_NEW.)", j.text),
    }
}

/// A chat with an agent that the user hands to a bot.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Handed {
    /// What the bot should do; empty: go on with it.
    pub task: String,
    /// "Claude Code", "Codex"…
    pub agent: String,
    pub title: String,
    pub folder: String,
    pub branch: String,
    /// The computer the chat was on, when it isn't the bot's.
    pub elsewhere: String,
    /// The chat as text, without secrets (`ai::history`).
    pub conversation: String,
}

/// The most kept of a chat that is handed over.
const MAX_HANDED: usize = 2 * 1024 * 1024;

/// The last `max` bytes of a text, from the start of a line where there is one.
fn last(t: &str, max: usize) -> &str {
    if t.len() <= max {
        return t;
    }
    let mut at = t.len() - max;
    while !t.is_char_boundary(at) {
        at += 1;
    }
    let t = &t[at..];
    t.find('\n').filter(|i| *i < max / 2).map_or(t, |i| &t[i + 1..])
}

fn picture_type(name: &str) -> Option<&'static str> {
    match Path::new(name).extension()?.to_str()?.to_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

/// Pictures and PDFs an answer links to: shown under it, so whatever agent made them, the user
/// sees them.
fn linked_files(text: &str, folder: &Path) -> Vec<PathBuf> {
    static LINK: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"\]\(<?(?:file://)?([^)>\s]+\.(?:png|jpe?g|gif|webp|pdf))>?\)").unwrap());
    let mut roots = vec![folder.to_path_buf(), std::env::temp_dir()];
    if cfg!(unix) {
        roots.push("/tmp".into());
    }
    // (Antigravity keeps the pictures its browser takes here)
    roots.extend(dirs::home_dir().map(|h| h.join(".gemini/antigravity-cli")));
    let mut out: Vec<PathBuf> = LINK.captures_iter(text).filter(|c| !c[1].starts_with("http")).filter_map(|c| super::browser::file_in(&c[1], &roots).ok()).collect();
    out.dedup();
    out.truncate(6);
    out
}

/// Run a command the user allowed, as their shell would; what it printed.
async fn run_shell(command: &str, folder: &Path) -> String {
    let (sh, flag) = if cfg!(windows) { ("powershell", "-Command") } else { ("/bin/sh", "-c") };
    let mut cmd = crate::claude::locate::tool_command(sh).await;
    cmd.arg(flag).arg(command).current_dir(folder).stdin(std::process::Stdio::null()).kill_on_drop(true);
    match tokio::time::timeout(Duration::from_secs(600), cmd.output()).await {
        Err(_) => "It ran for more than 10 minutes and was stopped.".into(),
        Ok(Err(e)) => format!("It couldn't start: {e}"),
        Ok(Ok(o)) => {
            let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
            format!("It ended with {}. It printed:\n{}", o.status, devcat_harness::tools::truncate(said.trim()))
        }
    }
}

struct Follow {
    engine: Arc<Engine>,
    bot: Bot,
    job: String,
    key: String,
    stop: Arc<AtomicBool>,
    /// What the user allowed for the rest of this job.
    allowed: Mutex<HashSet<String>>,
    said: Mutex<Option<std::time::Instant>>,
}

impl Follow {
    /// What its agents are changed: told at once, a start or an end is no stream.
    fn agents(&self, f: impl FnOnce(&mut Vec<(String, String)>)) {
        *self.said.lock() = None;
        self.live(|r| f(&mut r.agents));
    }

    fn live(&self, f: impl FnOnce(&mut Running)) {
        let now = {
            let mut r = self.engine.running.lock();
            let Some(r) = r.get_mut(&self.bot.id) else { return };
            f(r);
            json!({ "type": "live", "bot": self.bot.id, "job": self.job, "writing": r.writing, "doing": r.doing, "agents": r.agent_names() })
        };
        // (a word at a time would be hundreds of events a second)
        let mut said = self.said.lock();
        if said.is_none_or(|t| t.elapsed() > Duration::from_millis(250)) {
            *said = Some(std::time::Instant::now());
            self.engine.emit(now);
        }
    }
}

#[async_trait]
impl Listener for Follow {
    fn event(&self, e: Ev) {
        match e {
            Ev::Delta(t) => self.live(|r| {
                r.writing.push_str(&t);
                if r.writing.len() > 8000 {
                    let mut at = r.writing.len() - 4000;
                    while !r.writing.is_char_boundary(at) {
                        at += 1;
                    }
                    r.writing.drain(..at);
                }
            }),
            Ev::Text(t) => {
                self.engine.note(&self.bot.id, &self.job, "text", &t);
                self.live(|r| r.writing = clip(&t, 4000));
            }
            Ev::Activity(t) => {
                self.engine.note(&self.bot.id, &self.job, "tool", &t);
                self.live(|r| {
                    r.writing.clear();
                    r.doing = clip(&t, 200);
                });
            }
            Ev::Output(t) => self.engine.note(&self.bot.id, &self.job, "output", &t),
            Ev::Image { media_type, data } => {
                use base64::Engine as _;
                if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data)
                    && bytes.len() as u64 <= super::browser::MAX_FILE
                {
                    let ext = media_type.rsplit('/').next().unwrap_or("png").to_string();
                    let _ = self.engine.show_bytes(&self.bot, &self.job, &format!("screenshot.{ext}"), &bytes, "");
                }
            }
            Ev::Agent { id, name } => {
                self.engine.note_of(&self.bot.id, &self.job, "agent", &name, Some(&id));
                self.agents(|a| {
                    a.retain(|(i, _)| *i != id);
                    a.push((id, name));
                });
            }
            Ev::AgentEnd { id, state } => {
                self.engine.note_of(&self.bot.id, &self.job, "agentEnd", state, Some(&id));
                self.agents(|a| a.retain(|(i, _)| *i != id));
            }
            Ev::Of(id, e) => {
                let (kind, text) = match *e {
                    Ev::Text(t) => ("text", t),
                    Ev::Activity(t) => ("tool", t),
                    Ev::Output(t) => ("output", t),
                    // (one that an agent started is shown like the bot's own)
                    e @ (Ev::Agent { .. } | Ev::AgentEnd { .. } | Ev::Image { .. }) => return self.event(e),
                    Ev::Delta(_) | Ev::Session(_) | Ev::Of(..) => return,
                };
                self.engine.note_of(&self.bot.id, &self.job, kind, &text, Some(&id));
            }
            Ev::Session(id) => {
                let mut st = self.engine.store.lock();
                if let Ok(b) = st.bot_mut(&self.bot.id)
                    && b.sessions.get(&self.key) != Some(&id)
                {
                    b.sessions.insert(self.key.clone(), id);
                    let _ = st.save_bots();
                }
            }
        }
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    async fn may(&self, tool: &str, input: &Value, unsure: bool) -> Result<(), String> {
        // its rules as they are now: the user may have changed them meanwhile
        let bot = self.engine.store.lock().bot(&self.bot.id).cloned().map_err(|e| e.to_string())?;
        let summary = crate::claude::headless::tool_line(tool, input);
        let why = match rules::decide(&bot, tool, input) {
            Verdict3::Deny(why) => return Err(why),
            Verdict3::Ask(why) => why,
            Verdict3::Allow if unsure && !tool.starts_with("mcp__devcat__") => "it isn't sure this is safe".into(),
            Verdict3::Allow => return Ok(()),
        };
        let floor = tool == "Bash" && devcat_harness::danger::floor(input["command"].as_str().unwrap_or("")).is_some();
        let same = format!("{tool}: {why}");
        if !floor && self.allowed.lock().contains(&same) {
            return Ok(());
        }
        let detail = input["command"].as_str().map(String::from).unwrap_or_else(|| serde_json::to_string_pretty(input).unwrap_or_default());
        let data = json!({ "tool": tool, "summary": summary, "detail": clip(&detail, 4000), "why": why, "always": !floor, "purpose": rules::purpose(tool, input) });
        // (a notification on the phone: what for, not the code)
        let ask = match (rules::purpose(tool, input), input["command"].as_str()) {
            (Some(p), _) => format!("May I do this? {p}"),
            (None, Some(c)) => format!("May I run this? {}", clip(c, 600)),
            (None, None) => format!("May I do this? {summary}"),
        };
        match self.engine.ask_live(&bot, &self.job, "approval", ask, data, &self.stop).await {
            Some(a) if a["decision"] == "allow" => Ok(()),
            Some(a) if a["decision"] == "always" => {
                if !floor {
                    self.allowed.lock().insert(same);
                }
                Ok(())
            }
            Some(a) if a["decision"] == "cancel" => Err("The user set this aside: it isn't needed. Don't ask for it again and don't do it another way. Go on without it, or end your turn.".into()),
            Some(a) => Err(a["note"].as_str().filter(|n| !n.is_empty()).map(|n| format!("The user said no: {n}")).unwrap_or_else(|| "The user said no.".into())),
            None => Err("Nobody answered.".into()),
        }
    }

    async fn question(&self, input: &Value) -> Option<Value> {
        let text = input["questions"].as_array().into_iter().flatten().filter_map(|q| q["question"].as_str()).collect::<Vec<_>>().join("\n");
        let all = |said: &str| Value::Object(input["questions"].as_array().into_iter().flatten().filter_map(|q| Some((q["question"].as_str()?.to_string(), json!(said)))).collect());
        let job = self.engine.store.lock().jobs.iter().find(|j| j.id == self.job).cloned();
        if let Some(why) = job.and_then(|j| self.engine.asked_already(&self.bot, &j, "question", &text)) {
            return Some(all(&format!("(From DevCat, not the user) {why}")));
        }
        let a = self.engine.ask_live(&self.bot, &self.job, "question", text, json!({ "questions": input["questions"] }), &self.stop).await?;
        if a["decision"] == "cancel" {
            return Some(all("The user set this question aside. Don't ask it again: decide yourself what is safe, or leave it out."));
        }
        Some(a["answers"].clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_handover_needs_every_part() {
        let mut v = json!({ "task": "t", "done": "nothing yet", "left": "l", "finished_when": "f", "branch": "none" });
        assert!(handover(&v).is_ok());
        v["left"] = json!(" ");
        assert!(handover(&v).unwrap_err().contains("\"left\""));
        assert_eq!(unpushed(Path::new("/"), "none"), None);
        assert_eq!(unpushed(Path::new("/"), "--upload-pack=x"), None);
    }

    /// An engine of its own with these bots in the project "Shop", nothing running.
    fn shop(names: &[&str]) -> (Arc<Engine>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("devcat-bots-{}", uuid::Uuid::new_v4()));
        let e = Engine::open(dir.clone()).unwrap();
        e.store.lock().bots = names.iter().map(|n| Bot { id: format!("b-{n}"), name: n.to_string(), admin: *n == "Admin", project_id: "p".into(), project: "Shop".into(), folder: dir.to_string_lossy().into(), ..Default::default() }).collect();
        (e, dir)
    }
    /// The bot takes its next task.
    fn start(e: &Engine, bot: &str) -> Job {
        let j = e.store.lock().jobs.iter().rev().find(|j| j.bot == bot && j.state == JobState::Queued).cloned().unwrap();
        e.running.lock().insert(bot.into(), Running { job: j.id.clone(), ..Default::default() });
        j
    }
    fn end(e: &Engine, bot: &str, j: &Job, text: &str) {
        let b = e.store.lock().bot(bot).unwrap().clone();
        e.finish(&b, j, text);
        e.running.lock().remove(bot);
    }
    fn said(e: &Engine, topic: &str) -> Vec<String> {
        e.topic(topic, None, 100).unwrap()["items"].as_array().unwrap().iter().map(|x| format!("{}|{}|{}", x["bot"].as_str().unwrap(), x["item"]["kind"].as_str().unwrap(), x["item"]["text"].as_str().unwrap())).collect()
    }
    fn give(to: &str, task: &str, topic: &str) -> Value {
        json!({ "bot": to, "task": task, "done": "nothing yet", "left": "all", "finished_when": "it works", "branch": "none", "topic": topic })
    }

    /// macOS asks the user before an updated DevCat may read its keychain. While nobody answers, the bots
    /// go on: they're listed, take messages, and only Telegram waits (0.46.1 hung here for hours).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_keychain_that_waits_for_the_user_holds_nothing_up() {
        let (e, dir) = shop(&["Admin", "Ada"]);
        {
            let mut st = e.store.lock();
            let ada = st.bots.iter_mut().find(|b| b.name == "Ada").unwrap();
            (ada.telegram.enabled, ada.telegram.username) = (true, "@ada".into());
        }
        let (done, asked) = std::sync::mpsc::channel::<()>();
        let (held, holds) = std::sync::mpsc::channel::<()>();
        let keychain = std::thread::spawn(move || crate::secrets::hold(|| {
            held.send(()).unwrap();
            let _ = asked.recv_timeout(std::time::Duration::from_secs(20));
        }));
        holds.recv().unwrap();
        let e2 = e.clone();
        let r = tokio::time::timeout(std::time::Duration::from_secs(5), tokio::task::spawn_blocking(move || {
            super::super::telegram::follow(&e2);
            e2.send("b-Ada", "Review #7", &[], "computer", None, None).unwrap();
            e2.alive();
            e2.state()
        })).await;
        done.send(()).unwrap();
        keychain.join().unwrap();
        let s = r.expect("the bots wait for the keychain").unwrap();
        assert_eq!(s["bots"].as_array().unwrap().len(), 2);
        assert!(s["bots"][1]["queued"] == json!(1) && s["bots"][1]["telegramNow"]["hasToken"] == json!(true), "{s}");
        let _ = std::fs::remove_dir_all(dir);
    }

    fn make(e: &Engine, name: &str, bots: &[&str]) -> String {
        let bots = bots.iter().map(|b| Member { id: format!("b-{b}"), ..Default::default() }).collect();
        e.topic_save(None, "p", topics::Plan { name: Some(name.into()), about: Some("What we ship".into()), bots: Some(bots) }).unwrap()
    }
    /// Answers of others that wait for a bot.
    fn replies(e: &Engine, bot: &str) -> usize {
        e.store.lock().jobs.iter().filter(|j| j.bot == bot && j.kind == "reply" && j.state == JobState::Queued).count()
    }

    #[tokio::test]
    async fn bots_talk_in_the_topics_that_were_made() {
        let (e, dir) = shop(&["Admin", "Ada", "Bob"]);
        // work between bots makes no topic, whatever it's called
        e.send("b-Admin", "The export is broken", &[], "app", None, None).unwrap();
        let j = start(&e, "b-Admin");
        let r = e.tool("b-Admin", "bot_give", &give("Ada", "Fix the export", "Exports")).await;
        assert!(r["error"].is_null() && r["text"].as_str().unwrap().contains("no topic of that name"), "{r}");
        assert_eq!(e.state()["topics"], json!([]));
        // the Admin makes one when the user asks
        let r = e.tool("b-Admin", "bot_topic", &json!({ "topic": "Exports", "about": "CSV files", "bots": ["ada", "Admin"] })).await;
        assert!(r["error"].is_null(), "{r}");
        assert!(e.tool("b-Admin", "bot_topic", &json!({ "topic": "X", "bots": ["Nobody"] })).await["error"] == json!(true));
        let t = e.state()["topics"][0].clone();
        assert_eq!((t["name"].as_str(), t["about"].as_str(), t["bots"].as_array().unwrap().len(), t["made"].as_bool()), (Some("Exports"), Some("CSV files"), 1, Some(true)));
        let t = t["id"].as_str().unwrap().to_string();
        // only who is in it gets work there
        let r = e.tool("b-Admin", "bot_give", &give("Bob", "Review the fix", "Exports")).await;
        assert!(r["text"].as_str().unwrap().contains("isn't in the topic"), "{r}");
        e.tool("b-Admin", "bot_topic", &json!({ "topic": "exports", "bots": ["Ada", "Bob"] })).await;
        e.tool("b-Admin", "bot_give", &give("Ada", "Test the export", "Exports")).await;
        end(&e, "b-Admin", &j, "Ada is on it");
        let test = start(&e, "b-Ada");
        // passed on without a name: the topic of its own task
        assert!(e.tool("b-Ada", "bot_give", &give("Bob", "Review the test", "")).await["error"].is_null());
        // and a word to the others, who read what was said
        let r = e.tool("b-Ada", "bot_message", &json!({ "topic": "Exports", "text": "Which of you knows the old format?" })).await;
        assert_eq!(r["text"].as_str().unwrap().split(" got it").next(), Some("Bob"));
        end(&e, "b-Ada", &test, "Tested");
        let asked = start(&e, "b-Bob");
        assert!(e.around(&asked).contains("In the topic \"Exports\" (CSV files), with Ada, Bob") && e.around(&asked).contains("> Ada: Tested"), "{}", e.around(&asked));
        end(&e, "b-Bob", &asked, "I do");
        let all = said(&e, &t);
        for want in ["b-Ada|task|Test the export", "b-Ada|text|Tested", "b-Bob|task|Review the test", "b-Bob|text|Which of you knows the old format?", "b-Bob|text|I do"] {
            assert!(all.iter().any(|x| x == want), "{want} in {all:?}");
        }
        // what the user said to the Admin alone isn't in the group
        assert!(!all.iter().any(|x| x.contains("The export is broken") || x.contains("Ada is on it") || x.contains("Fix the export")), "{all:?}");
        // the answer wakes who asked; one who was only told something answers nobody
        assert!(e.store.lock().jobs.iter().any(|j| j.bot == "b-Ada" && j.kind == "reply" && j.text.contains("I do")));
        e.store.lock().jobs.iter_mut().for_each(|j| j.state = JobState::Done);
        e.send("b-Ada", "Go on", &[], "app", Some(&t), None).unwrap();
        start(&e, "b-Ada");
        e.tool("b-Ada", "bot_message", &json!({ "topic": "Exports", "text": "Done for today", "to": ["Bob"], "answer": false })).await;
        let note = start(&e, "b-Bob");
        end(&e, "b-Bob", &note, "Good");
        assert_eq!(replies(&e, "b-Ada"), 0);
        assert!(e.tool("b-Ada", "bot_message", &json!({ "topic": "Nope", "text": "x" })).await["error"] == json!(true));
        assert!(e.tool("b-Ada", "bot_topic", &json!({ "topic": "Mine", "bots": ["Bob"] })).await["error"] == json!(true), "the Admin's");
        // the user to everyone: one message, each has it
        for b in ["b-Ada", "b-Bob"] {
            e.send(b, "yes", &[], "phone", Some(&t), Some("m1")).unwrap();
        }
        assert_eq!(said(&e, &t).iter().filter(|x| x.ends_with("|text|yes")).count(), 2);

        // pages: the newest first, then what was before
        let page = e.topic(&t, None, 3).unwrap();
        assert!(page["more"] == json!(true) && page["items"].as_array().unwrap().len() == 3);
        let before = e.topic(&t, page["items"][0]["item"]["id"].as_str(), 200).unwrap();
        assert_eq!(before["items"].as_array().unwrap().len() + 3, said(&e, &t).len());
        // a bot that is deleted leaves its topics; a topic that is deleted leaves the chats
        let n = e.store.lock().chat("b-Ada").len();
        e.store.lock().forget_bot("b-Bob").unwrap();
        assert_eq!(e.state()["topics"][0]["bots"].as_array().unwrap().len(), 1);
        e.topic_delete(&t);
        assert_eq!((e.state()["topics"].clone(), e.store.lock().chat("b-Ada").len()), (json!([]), n));
        assert!(Store::open(dir.clone()).unwrap().topics.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A notification says what it is, then only the message; it opens that very entry.
    #[tokio::test]
    async fn what_a_notification_says_and_opens() {
        let (e, dir) = shop(&["Admin", "Ada"]);
        let mut heard = e.events.subscribe();
        let mut next = || loop {
            let v = heard.try_recv().expect("a note");
            if v["type"] == "notify" {
                return v;
            }
        };
        let t = make(&e, "Checkout", &["Ada"]);
        e.send("b-Ada", "Merge it", &[], "app", Some(&t), None).unwrap();
        let j = start(&e, "b-Ada");
        let from = |b: &str| From { kind: "bot".into(), id: format!("b-{b}"), name: b.into(), ..Default::default() };
        let put = |b: &str, kind: &str, text: &str, state: &str, job: &str| {
            let i = Item { state: state.into(), job: job.into(), ..Engine::item(from(b), kind, text, Value::Null) };
            e.put(&format!("b-{b}"), i.clone());
            i.id
        };
        let id = put("Ada", "approval", "May I do this? Merge pull request 7", "open", &j.id);
        let n = next();
        assert_eq!((n["title"].as_str(), n["text"].as_str(), n["needsYou"].as_bool()), (Some("Approval · Ada in Checkout"), Some("Merge pull request 7"), Some(true)));
        assert_eq!(n["open"], json!({ "kind": "bot", "botId": "b-Ada", "item": id, "topic": t, "tab": "review" }));
        put("Admin", "draft", "A new bot: Bob", "open", "");
        let n = next();
        assert_eq!((n["title"].as_str(), n["open"]["topic"].clone()), (Some("New bot · Admin of Shop"), Value::Null));
        put("Ada", "text", "**All done**: [#7](https://x.y/7) is in", "", "");
        let n = next();
        assert_eq!((n["title"].as_str(), n["text"].as_str(), n["open"]["tab"].clone()), (Some("Message · Ada"), Some("All done: #7 is in"), Value::Null));
        // what it writes to other bots isn't for the user
        e.put("b-Ada", Engine::item(from("Ada"), "text", "Hi Bob", json!({ "msg": "1" })));
        assert!(std::iter::from_fn(|| heard.try_recv().ok()).all(|v| v["type"] != "notify"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A plan's run or an answer that found nothing leaves no message and no notification.
    #[tokio::test]
    async fn nothing_new_is_not_told() {
        let (e, dir) = shop(&["Ada", "Bob"]);
        let mut heard = e.events.subscribe();
        let plan = || {
            e.add_job("b-Ada", "schedule", "Look at the pull requests", "Look at the pull requests", From { kind: "schedule".into(), ..Default::default() }, None, 0).unwrap();
            let j = start(&e, "b-Ada");
            e.running.lock().get_mut("b-Ada").unwrap().opening = Some(Item { job: j.id.clone(), ..Engine::item(j.from.clone(), "task", &j.text, Value::Null) });
            j
        };
        let kinds = |b: &str| e.store.lock().chat(b).iter().map(|i| i.kind.clone()).collect::<Vec<_>>();
        let j = plan();
        end(&e, "b-Ada", &j, "Tidak ada yang baru.");
        assert!(kinds("b-Ada").is_empty());
        assert!(e.store.lock().jobs.iter().any(|x| x.id == j.id && x.state == JobState::Done && x.result == "Nothing new"));
        assert!(std::iter::from_fn(|| heard.try_recv().ok()).all(|v| v["type"] != "notify"));
        // one with something to tell says what it was for first
        let j = plan();
        end(&e, "b-Ada", &j, "#12 waits for your review");
        assert_eq!(kinds("b-Ada"), ["task", "text"]);
        // the user asked: they get an answer
        e.send("b-Ada", "Anything new?", &[], "phone", None, None).unwrap();
        let j = start(&e, "b-Ada");
        end(&e, "b-Ada", &j, "Nothing new.");
        assert_eq!(kinds("b-Ada").last().unwrap(), "text");
        assert_eq!(kinds("b-Ada").len(), 4);
        // work that was handed over is answered, a word between bots isn't
        let (ada, bob) = { let st = e.store.lock(); (Engine::as_bot(st.bot("b-Ada").unwrap()), st.bot("b-Bob").unwrap().clone()) };
        e.assign(&bob, &Handover { task: "Check".into(), ..Default::default() }, ada.clone(), 1).unwrap();
        let j = start(&e, "b-Bob");
        end(&e, "b-Bob", &j, "NOTHING_NEW");
        assert_eq!(replies(&e, "b-Ada"), 1);
        e.write("b-Bob", "task", "Seen #12?", ada, 1, Value::Null).unwrap();
        let j = start(&e, "b-Bob");
        end(&e, "b-Bob", &j, "NOTHING_NEW");
        assert_eq!(replies(&e, "b-Ada"), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Asked in a topic, a question isn't asked again by another bot of it, nor in its own chat.
    #[tokio::test]
    async fn the_user_is_asked_once() {
        let (e, dir) = shop(&["Ada", "Bob", "Cy"]);
        let t = make(&e, "Checkout", &["Ada", "Bob"]);
        e.send("b-Ada", "Ship it", &[], "app", Some(&t), None).unwrap();
        start(&e, "b-Ada");
        let ask = |b: &'static str, q: &'static str| { let e = e.clone(); async move { e.tool(b, "bot_ask", &json!({ "question": q })).await["text"].as_str().unwrap().to_string() } };
        assert!(ask("b-Ada", "Should I merge #12 into the main branch?").await.starts_with("Asked."));
        let w = e.state()["waiting"].clone();
        assert_eq!((w.as_array().unwrap().len(), w[0]["topic"].as_str(), w[0]["bot"].as_str()), (1, Some(t.as_str()), Some("b-Ada")));
        // by a plan of its own, outside the topic: the other one, and itself
        for b in ["b-Bob", "b-Cy"] {
            e.add_job(b, "schedule", "Look", "Look", From { kind: "schedule".into(), ..Default::default() }, None, 0).unwrap();
            start(&e, b);
        }
        assert!(ask("b-Bob", "Should I merge #12 into the main branch now?").await.contains("Ada asked the user that already"));
        assert!(ask("b-Ada", "should I merge #12 into the main branch").await.contains("You asked the user this already"));
        let bob = e.store.lock().bot("b-Bob").unwrap().clone();
        let asked = e.open_questions(&bob);
        assert!(asked.len() == 1 && asked[0].starts_with("- Ada, in \"Checkout\": Should I merge #12"), "{asked:?}");
        // another number is another question; who isn't in the topic knows nothing of it
        assert!(ask("b-Bob", "Should I merge #13 into the main branch?").await.starts_with("Asked."));
        assert!(ask("b-Cy", "Should I merge #12 into the main branch?").await.starts_with("Asked."));
        // the answer goes to both
        let item = w[0]["item"]["id"].as_str().unwrap();
        e.answer("b-Ada", item, json!({ "answers": { "q": "Yes, squash it" } }), "phone").unwrap();
        for b in ["b-Ada", "b-Bob"] {
            assert!(e.store.lock().jobs.iter().any(|j| j.bot == b && j.kind == "reply" && j.text.contains("Yes, squash it")), "{b}");
        }
        assert!(same_question("Deploy 0.48?", "deploy 0.48") && !same_question("Deploy 0.48?", "Deploy 0.49?") && !same_question("?", "!"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Cancel: nothing runs and nobody is woken; the bot hears of it with its next task.
    #[tokio::test]
    async fn a_card_is_set_aside() {
        let (e, dir) = shop(&["Ada"]);
        let plan = || { e.add_job("b-Ada", "schedule", "Look", "Look", From { kind: "schedule".into(), ..Default::default() }, None, 0).unwrap(); start(&e, "b-Ada") };
        let j = plan();
        let run = json!({ "command": "touch never-made", "why": "Make the file" });
        e.tool("b-Ada", "bot_run", &run).await;
        end(&e, "b-Ada", &j, "Asked");
        let id = e.state()["waiting"][0]["item"]["id"].as_str().unwrap().to_string();
        e.answer("b-Ada", &id, json!({ "decision": "cancel" }), "phone").unwrap();
        assert!(e.answer("b-Ada", &id, json!({ "decision": "allow" }), "phone").is_err());
        let s = e.state();
        assert_eq!((s["waiting"].clone(), s["bots"][0]["needs"].clone(), s["bots"][0]["queued"].clone()), (json!([]), json!(0), json!(0)));
        assert_eq!(e.store.lock().chat("b-Ada").iter().find(|i| i.id == id).unwrap().state, "cancelled");
        assert!(e.set_aside("b-Ada").contains("Make the file") && e.set_aside("b-Ada").is_empty());
        // its plan doesn't bring it back; the user can
        plan();
        assert!(e.tool("b-Ada", "bot_run", &run).await["text"].as_str().unwrap().contains("set this aside"));
        e.running.lock().clear();
        e.send("b-Ada", "Do it after all", &[], "app", None, None).unwrap();
        e.store.lock().jobs.iter_mut().filter(|j| j.kind == "schedule").for_each(|j| j.state = JobState::Done);
        start(&e, "b-Ada");
        assert!(e.tool("b-Ada", "bot_run", &run).await["text"].as_str().unwrap().starts_with("Asked."));
        // one that holds its turn open is told at once
        let (e2, b) = (e.clone(), e.store.lock().bot("b-Ada").unwrap().clone());
        let waits = tokio::spawn(async move { e2.ask_live(&b, "", "approval", "May I?".into(), json!({}), &AtomicBool::new(false)).await });
        let id = loop {
            if let Some(i) = e.store.lock().chat("b-Ada").iter().find(|i| i.state == "open" && i.data["live"] == json!(true)) {
                break i.id.clone();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        e.answer("b-Ada", &id, json!({ "decision": "cancel" }), "phone").unwrap();
        assert_eq!(waits.await.unwrap().unwrap()["decision"], "cancel");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_chat_is_handed_over() {
        let (e, dir) = shop(&["Ada"]);
        let long = format!("# Old\n{}\n## User\nThe é last words", "é line\n".repeat(4000));
        let c = Handed { agent: "Claude Code".into(), title: "Fix the totals\nx".into(), folder: "/w/shop".into(), branch: "fix/totals".into(), elsewhere: "office".into(), conversation: long.clone(), ..Default::default() };
        e.hand_over("b-Ada", &c, "app").unwrap();
        let j = start(&e, "b-Ada");
        assert!(j.text.starts_with("Go on with this") && j.text.contains("fix/totals") && j.text.contains("another computer (office)") && j.text.contains("The é last words\n</end>") && !j.text.contains("# Old"));
        assert!(j.title.contains("Fix the totals"));
        let item = e.store.lock().chat("b-Ada").last().unwrap().clone();
        assert_eq!((item.job.as_str(), item.data["handed"]["title"].as_str()), (j.id.as_str(), Some("Fix the totals")));
        let file = e.file("b-Ada", item.data["handed"]["file"].as_str().unwrap()).unwrap();
        assert_eq!(std::fs::read_to_string(file).unwrap(), long);
        // one bot alone: no group chat
        assert!(e.store.lock().topics.is_empty());
        assert!(e.hand_over("b-Ada", &Handed::default(), "app").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// What an agent does that the bot started is in the task's steps as that agent's, and the bot's
    /// own line doesn't change with it.
    #[test]
    fn the_agents_a_bot_starts_are_in_its_steps() {
        let (e, dir) = shop(&["Ada"]);
        e.send("b-Ada", "Look at the shop", &[], "app", None, None).unwrap();
        let j = start(&e, "b-Ada");
        let bot = e.store.lock().bot("b-Ada").unwrap().clone();
        let f = Follow { engine: e.clone(), bot, job: j.id.clone(), key: String::new(), stop: Default::default(), allowed: Default::default(), said: Default::default() };
        f.event(Ev::Activity("Read a".into()));
        f.event(Ev::Agent { id: "t1".into(), name: "Look at the cart".into() });
        f.event(Ev::Activity("Read cart.rs".into()).of(Some("t1")));
        f.event(Ev::Agent { id: "t2".into(), name: "Count the tests".into() }.of(Some("t1")));
        let doing = e.running.lock()["b-Ada"].doing.clone();
        assert_eq!((doing.as_str(), e.state()["bots"][0]["agents"].clone()), ("Read a", json!(["Look at the cart", "Count the tests"])));
        f.event(Ev::Text("The cart is fine".into()).of(Some("t1")));
        f.event(Ev::AgentEnd { id: "t1".into(), state: "done" });
        assert_eq!(e.state()["bots"][0]["agents"], json!(["Count the tests"]));
        let log = std::fs::read_to_string(e.log_file(&j.id)).unwrap();
        let steps: Vec<String> = log.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).map(|s| format!("{} {} {}", s["agent"].as_str().unwrap_or("-"), s["kind"].as_str().unwrap(), s["text"].as_str().unwrap())).collect();
        assert_eq!(steps, ["- tool Read a", "t1 agent Look at the cart", "t1 tool Read cart.rs", "t2 agent Count the tests", "t1 text The cart is fine", "t1 agentEnd done"]);
        std::fs::remove_dir_all(dir).unwrap();
    }


    #[tokio::test]
    async fn a_topic_over_two_computers() {
        let (here, d1) = shop(&["Admin", "Ada"]);
        let (there, d2) = shop(&["Admin", "Rex"]);
        let exchange = || {
            let a = crate::bots::sync::serve(&there, "laptop", "Laptop", &crate::bots::sync::say(&here, "mini", &[]));
            let have = crate::bots::sync::hear(&here, "mini", "Mini", &a);
            crate::bots::sync::serve(&there, "laptop", "Laptop", &crate::bots::sync::say(&here, "mini", &have));
        };
        exchange();
        here.send("b-Admin", "Make a topic", &[], "app", None, None).unwrap();
        let j = start(&here, "b-Admin");
        assert!(here.tool("b-Admin", "bot_topic", &json!({ "topic": "Checkout", "about": "Paying", "bots": ["Ada", "rex"] })).await["error"].is_null());
        end(&here, "b-Admin", &j, "Made it");
        here.send("b-Ada", "Ship it", &[], "app", None, None).unwrap();
        let j = start(&here, "b-Ada");
        assert!(here.tool("b-Ada", "bot_give", &give("Rex", "Review #9", "Checkout")).await["error"].is_null());
        assert!(here.tool("b-Ada", "bot_message", &json!({ "topic": "Checkout", "text": "How long will it take?" })).await["error"].is_null());
        end(&here, "b-Ada", &j, "Asked Rex");
        exchange();
        // it's there too now, with the same name and purpose
        let t = there.state()["topics"][0].clone();
        assert_eq!((t["name"].as_str(), t["about"].as_str(), t["bots"][1]["name"].as_str(), t["bots"][1]["computer"].as_str()), (Some("Checkout"), Some("Paying"), Some("Ada"), Some("Laptop")));
        for answer in ["An hour", "Looks good"] {
            let j = start(&there, "b-Rex");
            end(&there, "b-Rex", &j, answer);
        }
        exchange();
        let t = here.state()["topics"][0]["id"].as_str().unwrap().to_string();
        let all = said(&here, &t);
        for want in ["b-Ada|text|An hour", "b-Ada|text|Looks good", "b-Ada|text|How long will it take?"] {
            assert!(all.contains(&want.to_string()), "{want} in {all:?}");
        }
        {
            let st = here.store.lock();
            assert!(st.jobs.iter().filter(|j| j.kind == "reply").all(|j| topics::of(&st.topics, &j.id).is_some_and(|x| x.id == t)));
        }
        // DevCat 0.46 names one after each task: those don't come back
        let old = json!({ "bots": [], "items": [{ "id": "old", "kind": "job", "bot": "b-Ada", "from": "x", "by": "Rex", "hops": 1, "topic": "Look at #9 please", "handover": { "task": "Look", "done": "-", "left": "-", "finishedWhen": "-", "branch": "-" } }] });
        crate::bots::sync::hear(&here, "mini", "Mini", &old);
        assert_eq!(here.state()["topics"].as_array().unwrap().len(), 1);

        // deleted on one computer, it's deleted on both, and work that comes from there doesn't bring it back
        let piece = |id: &str, since: Value| json!({ "bots": [], "items": [{ "id": id, "kind": "message", "job": "task", "bot": "b-Rex", "from": "b-Ada", "by": "Ada", "hops": 0, "topic": "checkout", "about": "Paying", "made": true, "since": since, "text": "Still there?" }] });
        let count = |e: &Engine| e.state()["topics"].as_array().unwrap().len();
        // (what was heard last had no bots in it)
        exchange();
        here.topic_delete(&t);
        assert_eq!((count(&here), count(&there)), (0, 1));
        exchange();
        assert_eq!((count(&here), count(&there)), (0, 0));
        // (0.47 doesn't say when the topic was made)
        for (id, since) in [("m1", Value::Null), ("m2", json!(1))] {
            crate::bots::sync::hear(&there, "laptop", "Laptop", &piece(id, since));
        }
        assert_eq!(count(&there), 0);
        assert!(there.store.lock().jobs.iter().any(|j| j.text == "Still there?"), "the message itself arrives");
        // the user makes one of that name again: that one counts, also over there
        make(&here, "Checkout", &["Ada"]);
        crate::bots::sync::hear(&there, "laptop", "Laptop", &piece("m3", json!(now_ms() + 1)));
        assert_eq!((count(&here), count(&there)), (1, 1));
        assert!(here.store.lock().gone.is_empty() && there.store.lock().gone.is_empty());
        for d in [d1, d2] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// The phone talks to one computer: a topic's bots on the user's others get the message through it, and
    /// their answers come back into the topic, without the Admin doing anything.
    #[tokio::test]
    async fn the_user_writes_to_a_bot_on_another_computer() {
        let (here, d1) = shop(&["Admin", "Ada"]);
        let (there, d2) = shop(&["Admin", "Rex"]);
        let exchange = || {
            let a = crate::bots::sync::serve(&there, "laptop", "Laptop", &crate::bots::sync::say(&here, "mini", &[]));
            let have = crate::bots::sync::hear(&here, "mini", "Mini", &a);
            crate::bots::sync::serve(&there, "laptop", "Laptop", &crate::bots::sync::say(&here, "mini", &have));
        };
        exchange();
        let rex = Member { name: "Rex".into(), computer: "Mini".into(), ..Default::default() };
        let ada = Member { id: "b-Ada".into(), name: "Ada".into(), ..Default::default() };
        let t = here.topic_save(None, "p", topics::Plan { name: Some("Checkout".into()), about: Some("Paying".into()), bots: Some(vec![ada, rex]) }).unwrap();
        // a card waits at Rex: a "yes" from another computer doesn't answer it
        there.put("b-Rex", Item { state: "open".into(), ..Engine::item(From::default(), "change", "New rule", json!({})) });
        let one = |n: &str| vec![n.to_string()];
        here.pass_on(&t, &one("rex"), "yes", "phone", None).unwrap();
        here.send("b-Ada", "How far are you?", &[], "phone", Some(&t), Some("m1")).unwrap();
        here.pass_on(&t, &one("Rex"), "How far are you?", "phone", Some("m1")).unwrap();
        // only who is in the topic, and on another computer
        for (to, text) in [(one("Ada"), "x"), (one("Bob"), "x"), (vec![], "x"), (one("Rex"), " ")] {
            assert!(here.pass_on(&t, &to, text, "phone", None).is_err(), "{to:?}");
        }
        assert!(here.pass_on(&t, &one("Rex"), &"x".repeat(MAX_PASSED + 1), "phone", None).is_err());
        assert!(here.pass_on("nope", &one("Rex"), "x", "phone", None).is_err());
        exchange();
        let jobs: Vec<Job> = there.store.lock().jobs.iter().filter(|j| j.bot == "b-Rex").cloned().collect();
        assert_eq!(jobs.len(), 2);
        assert!(jobs.iter().all(|j| j.from.kind == "computer" && j.from.wrote_user()));
        assert_eq!(asked(&jobs[0]), "yes");
        assert!(asked(&jobs[1]).contains("to several bots") && !asked(&jobs[0]).contains("to several bots"));
        assert_eq!(there.store.lock().chat("b-Rex")[0].state, "open");
        let mut told = there.events.subscribe();
        // (also when there is nothing new: the user asked)
        for (j, answer) in jobs.iter().zip(["All right", "Nothing new."]) {
            there.running.lock().insert("b-Rex".into(), Running { job: j.id.clone(), ..Default::default() });
            end(&there, "b-Rex", j, answer);
        }
        while let Ok(v) = told.try_recv() {
            assert!(v["type"] != json!("notify"), "told where the user wrote it: {v}");
        }
        let mut told = here.events.subscribe();
        exchange();
        let all = said(&here, &t);
        for want in ["b-Admin|text|yes", "b-Admin|text|All right", "b-Admin|text|Nothing new.", "b-Ada|text|How far are you?"] {
            assert!(all.contains(&want.to_string()), "{want} in {all:?}");
        }
        let notes: Vec<Value> = std::iter::from_fn(|| told.try_recv().ok()).filter(|v| v["type"] == json!("notify")).collect();
        assert_eq!(notes.len(), 2);
        assert!(notes[0]["title"] == json!("Message · Rex on Mini in Checkout") && notes[0]["open"]["topic"] == json!(t), "{}", notes[0]);
        // the Admin isn't woken, and its own chat has nothing of it
        assert!(!here.store.lock().jobs.iter().any(|j| j.bot == "b-Admin"));
        assert_eq!(here.chat("b-Admin", None, 50).unwrap()["items"], json!([]));
        let state = here.state();
        assert!(state["passes"] == json!(true) && state["bots"][0]["last"].is_null(), "{state}");
        for d in [d1, d2] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// The next task of a bot, run by the engine itself (`work`), with its stop pressed already.
    async fn stopped(e: &Arc<Engine>, bot: &str, j: &Job) {
        let (b, stop) = (e.store.lock().bot(bot).unwrap().clone(), e.running.lock()[bot].stop.clone());
        assert!(stop.load(Ordering::SeqCst));
        e.clone().work(b, j.clone(), stop).await;
        e.running.lock().remove(bot);
    }
    fn notices(e: &Engine, bot: &str) -> Vec<String> {
        e.store.lock().chat(bot).iter().filter(|i| i.kind == "notice").map(|i| i.text.clone()).collect()
    }

    /// Stop is a stop: nothing that waited starts after it, and nobody is set going to give it again.
    #[tokio::test]
    async fn stop_ends_what_waits_too() {
        let (e, dir) = shop(&["Admin", "Ada", "Rex"]);
        let ask = |to: &str, task: &str, from: &str| {
            let to = e.store.lock().bot(to).unwrap().clone();
            e.assign(&to, &Handover { task: task.into(), ..Default::default() }, From { kind: "bot".into(), id: format!("b-{from}"), name: from.into(), ..Default::default() }, 0)
        };
        ask("b-Ada", "Look at the logs", "Admin").unwrap();
        let j = start(&e, "b-Ada");
        ask("b-Ada", "Look at the tests", "Rex").unwrap();
        e.send("b-Ada", "how far are you?", &[], "phone", None, None).unwrap();
        // work Ada gave before, which goes on
        ask("b-Rex", "Count the files", "Ada").unwrap();
        let rex = e.store.lock().jobs.iter().find(|j| j.bot == "b-Rex").cloned().unwrap();
        tokio::time::sleep(Duration::from_millis(5)).await;

        e.stop("b-Ada");
        stopped(&e, "b-Ada", &j).await;
        assert_eq!(notices(&e, "b-Ada"), ["Stopped. 2 more things that waited for it are dropped too."]);
        assert!(e.store.lock().jobs.iter().all(|j| (j.bot == "b-Rex") == (j.state == JobState::Queued)), "only Rex has work left");
        // who gave it isn't woken, and hears it with its next turn, once
        let admin = e.store.lock().bot("b-Admin").unwrap().clone();
        let told = e.later("b-Admin");
        assert!(told.contains("Ada on \"Look at the logs\": The user stopped this."), "{told}");
        assert_eq!(e.later("b-Admin"), "");
        assert!(e.later("b-Rex").contains("Look at the tests"));
        // an answer that comes now doesn't set Ada going again
        let rex_bot = e.store.lock().bot("b-Rex").unwrap().clone();
        e.report(&rex_bot, &rex, "12 files");
        assert!(!e.store.lock().jobs.iter().any(|j| j.bot == "b-Ada" && j.state == JobState::Queued));
        // once the user wrote again, answers wake it as ever
        tokio::time::sleep(Duration::from_millis(5)).await;
        e.send("b-Ada", "go on", &[], "app", None, None).unwrap();
        let next = start(&e, "b-Ada");
        let ada = e.store.lock().bot("b-Ada").unwrap().clone();
        assert!(e.message(&ada, &next, "claude", false, true).contains("Rex on \"Count the files\": 12 files"));
        e.report(&rex_bot, &rex, "13 files");
        assert!(e.store.lock().jobs.iter().any(|j| j.bot == "b-Ada" && j.kind == "reply"));
        // nothing runs, something waits: it's dropped as well
        ask("b-Admin", "Say hi", "Rex").unwrap();
        e.stop(&admin.id);
        assert_eq!(notices(&e, "b-Admin"), ["Stopped."]);
        // switched off: what waits stays in line
        ask("b-Rex", "Later", "Admin").unwrap();
        let j = start(&e, "b-Rex");
        e.halt("b-Rex");
        stopped(&e, "b-Rex", &j).await;
        assert!(e.store.lock().jobs.iter().any(|j| j.bot == "b-Rex" && j.state == JobState::Queued));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// What a bot is told counts at once: one that works starts its task again with it.
    #[tokio::test]
    async fn a_change_counts_at_once() {
        let (e, dir) = shop(&["Admin", "Ada"]);
        e.send("b-Ada", "Merge it", &[], "app", None, None).unwrap();
        let j = start(&e, "b-Ada");
        e.store.lock().bot_mut("b-Ada").unwrap().knows.insert("claude".into(), "old".into());
        let b = e.store.lock().bot("b-Ada").unwrap().clone();
        let told = |f: &dyn Fn(&mut Told)| { let mut t = e.store.lock().bot("b-Ada").unwrap().told(); f(&mut t); t };
        // a new name alone is no reason to start again
        e.change("b-Ada", told(&|t| t.name = "Ida".into()), "you", "Renamed").unwrap();
        assert!(!e.running.lock()["b-Ada"].stop.load(Ordering::SeqCst));
        e.change("b-Ada", told(&|t| t.instructions = "Never merge.".into()), "Admin (you said yes)", "Ada never merges.").unwrap();
        stopped(&e, "b-Ada", &j).await;
        let again = e.store.lock().jobs.iter().find(|x| x.id == j.id).cloned().unwrap();
        assert!(again.state == JobState::Queued && again.tries == 0 && again.started_at.is_some());
        assert_eq!(notices(&e, "b-Ada"), ["Starts this again with what changed: Ada never merges."]);
        let now = e.store.lock().bot("b-Ada").unwrap().clone();
        let text = e.message(&now, &again, "claude", false, true);
        assert!(text.contains("\"Renamed\", \"Ada never merges\"") && text.contains("in the middle of this task") && text.ends_with("Merge it"), "{text}");
        // told once, and never to a new conversation (its instructions are the new ones)
        let mut heard = now.clone();
        heard.knows.insert("claude".into(), now.history[0].id.clone());
        assert_eq!(e.message(&heard, &again, "claude", false, true), "Merge it");
        assert!(!e.message(&now, &again, "claude", true, true).contains("What you are told changed"));
        // the user's Stop wins over a change
        let j = start(&e, "b-Ada");
        e.change("b-Ada", told(&|t| t.role = "Tests".into()), "you", "Tests").unwrap();
        e.stop("b-Ada");
        stopped(&e, "b-Ada", &j).await;
        assert!(e.store.lock().jobs.iter().all(|j| j.state == JobState::Stopped));
        // the instructions are the same words until something in them changes: Claude Code keeps what it read
        let p: AiProvider = serde_json::from_value(json!({ "id": "p", "name": "P", "kind": "claude", "command": null, "args": [], "env": [], "apiKeyEnv": null, "hasApiKey": false, "builtin": false })).unwrap();
        let first = e.instructions(&b, &p);
        e.send("b-Admin", "hello", &[], "app", None, None).unwrap();
        start(&e, "b-Admin");
        e.put("b-Admin", Item { state: "open".into(), ..Engine::item(Engine::as_bot(&b), "question", "Which one?", json!({})) });
        assert_eq!(e.instructions(&b, &p), first);
        assert!(e.instructions(&now, &p).contains("Never merge.") && e.now(&b).contains("working on \"hello\""));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The user's words go as they are, from wherever, and the agent's own commands alone.
    #[tokio::test]
    async fn what_the_user_writes_has_nothing_in_front() {
        let (e, dir) = shop(&["Admin", "Ada", "Ada Two"]);
        let ada = e.store.lock().bot("b-Ada").unwrap().clone();
        for via in ["app", "phone", "telegram", "computer"] {
            e.send("b-Ada", "How far are you?", &[], via, None, None).unwrap();
            assert_eq!(e.message(&ada, &start(&e, "b-Ada"), "claude", false, true), "How far are you?", "{via}");
        }
        let t = make(&e, "Checkout", &["Ada", "Ada Two"]);
        for (text, all, want) in [
            ("/compact", None, Some("/compact")),
            ("@Ada /compact keep the plan", None, Some("/compact keep the plan")),
            ("@ada @Ada Two, /compact", Some("m1"), Some("/compact")),
            ("@all /context", Some("m2"), Some("/context")),
            ("/plugin:do-it now", None, Some("/plugin:do-it now")),
            ("@Bob /compact", None, None),
            ("/tmp/x is full", None, None),
            ("/ what", None, None),
            ("say /compact", None, None),
        ] {
            e.send("b-Ada", text, &[], "phone", Some(&t), all).unwrap();
            let j = start(&e, "b-Ada");
            assert_eq!(e.command_of(&j).as_deref(), want, "{text}");
            e.ended(&j.id, JobState::Done, "");
        }
        // only the user's: what another bot writes is never a command here
        let mut j = e.store.lock().jobs.last().unwrap().clone();
        (j.text, j.from) = ("/compact".into(), Engine::as_bot(&ada));
        assert_eq!(e.command_of(&j), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn typed_answers() {
        assert!(typed_yes("Yes!") && typed_yes(" okay ") && !typed_yes("yes but call it Ada") && !typed_yes("no"));
        assert_eq!(admin_id("a/../b-1"), "admin-ab1");
        assert!(plan_of(&json!({ "text": "x", "time": "25:00" })).is_none());
        assert!(plan_of(&json!({ "text": "x", "every_minutes": 1 })).is_some_and(|p| p.schedule == crate::agent_jobs::Schedule::Every { minutes: 5 }));
    }

    #[test]
    fn pictures_an_answer_links_to() {
        let dir = std::env::temp_dir().join(format!("devcat-bots-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.png"), "x").unwrap();
        let text = format!("See [a](a.png), ![b]({0}/a.png), [c](file://{0}/none.png) and [d](https://x.y/z.png), [e](../../etc/x.pdf)", dir.display());
        assert_eq!(linked_files(&text, &dir), [std::fs::canonicalize(dir.join("a.png")).unwrap()]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
