//! What a bot is, what it was told, and what it works on. Kept in `<data>/bots/` (`store.rs`).
use crate::agent_jobs::Schedule;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// How far a rule lets the bot go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RuleKind {
    /// It does this by itself.
    Auto,
    /// It asks the user first.
    Ask,
    /// It never does this.
    Never,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    #[serde(default)]
    pub id: String,
    pub kind: RuleKind,
    pub text: String,
    /// Claude Code's permission rules (`Bash(git push:*)`) that hold the bot to it; none: the rule
    /// is only told to the bot.
    #[serde(default)]
    pub patterns: Vec<String>,
}

/// One of the AI connections a bot may use, in the order it uses them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub provider: String,
    /// Empty: the connection's own default.
    #[serde(default)]
    pub model: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    /// Works by itself; its rules say when it asks.
    #[default]
    Auto,
    /// Asks before every command.
    Careful,
    /// Looks and answers, changes nothing.
    ReadOnly,
}

/// When a bot may start work by itself (a message from the user always counts).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Hours {
    /// "HH:MM"; both empty: day and night.
    pub from: String,
    pub to: String,
    /// 1 = Monday … 7 = Sunday; none: every day.
    pub days: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Planned {
    #[serde(default)]
    pub id: String,
    pub text: String,
    pub schedule: Schedule,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub next_ms: Option<u64>,
}

fn yes() -> bool {
    true
}

/// What waits for the user is told again on Telegram until it's answered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Remind {
    pub on: bool,
    pub minutes: u32,
    /// Only then.
    pub hours: Hours,
}

impl Default for Remind {
    fn default() -> Self {
        Remind { on: true, minutes: 5, hours: Hours { from: "08:00".into(), to: "22:00".into(), days: vec![] } }
    }
}

impl Remind {
    /// Every so often (ms).
    pub fn every(&self) -> u64 {
        u64::from(self.minutes.clamp(1, 24 * 60)) * 60_000
    }

    /// What is wrong with it, if something is.
    pub fn problem(&self) -> Option<&'static str> {
        let h = &self.hours;
        let time = |t: &str| t.is_empty() || (t.len() <= 5 && minutes(t).is_some());
        if !(1..=24 * 60).contains(&self.minutes) {
            return Some("A reminder comes every 1 to 1440 minutes");
        }
        (!time(&h.from) || !time(&h.to) || h.from.is_empty() != h.to.is_empty() || h.days.len() > 7 || h.days.iter().any(|d| !(1..=7).contains(d))).then_some("Those times aren't right")
    }
}

/// A bot's own Telegram bot. Its token is in the keychain (`telegram::token_key`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TelegramSettings {
    pub enabled: bool,
    /// `@name`, once the token was checked.
    pub username: String,
    /// The one chat it talks in, and the person who linked it.
    pub chat: String,
    pub chat_name: String,
    pub user: String,
    pub send_answers: bool,
    pub send_questions: bool,
    pub send_problems: bool,
    pub send_files: bool,
    /// Each message has a button that opens its place in DevCat Mobile.
    pub send_link: bool,
    /// Give it work from Telegram.
    pub allow_messages: bool,
    /// Answer "may I" questions from Telegram.
    pub allow_approvals: bool,
    /// How to write there, in the user's words.
    pub instructions: String,
    /// Nothing but questions between these times ("HH:MM").
    pub quiet_from: String,
    pub quiet_to: String,
    pub remind: Remind,
}

impl Default for TelegramSettings {
    fn default() -> Self {
        TelegramSettings {
            enabled: false,
            username: String::new(),
            chat: String::new(),
            chat_name: String::new(),
            user: String::new(),
            send_answers: true,
            send_questions: true,
            send_problems: true,
            send_files: false,
            send_link: true,
            allow_messages: true,
            allow_approvals: false,
            instructions: String::new(),
            quiet_from: String::new(),
            quiet_to: String::new(),
            remind: Remind::default(),
        }
    }
}

/// A bot that ran before DevCat had it: a login service of this computer (`find.rs`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Service {
    pub label: String,
    /// The service's file (a LaunchAgent, a systemd user unit).
    pub path: String,
    /// "connected": the old program does the work, DevCat shows it. "moved": DevCat does.
    pub stage: String,
}

/// What a change of the bot can be undone to.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Told {
    pub name: String,
    pub role: String,
    pub instructions: String,
    pub rules: Vec<Rule>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub id: String,
    pub at: u64,
    /// "you", "Admin (you said yes)", …
    pub by: String,
    pub what: String,
    pub before: Told,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Bot {
    pub id: String,
    pub name: String,
    /// The Admin of a project: it makes bots, gives them work, and can't be deleted.
    pub admin: bool,
    pub project_id: String,
    pub project: String,
    pub folder: String,
    /// What it is responsible for, in a sentence or two.
    pub role: String,
    pub instructions: String,
    pub rules: Vec<Rule>,
    pub accounts: Vec<Account>,
    /// "" = the agent's default; else low, medium, high, xhigh, max.
    pub effort: String,
    pub mode: Mode,
    /// Let a program that DevCat can't hold to the rules (`harness::Guard::None`) run everything.
    pub full_access: bool,
    pub hours: Hours,
    pub plans: Vec<Planned>,
    pub paused: bool,
    pub telegram: TelegramSettings,
    pub service: Option<Service>,
    pub history: Vec<Change>,
    pub created_at: u64,
    /// The conversation it goes on with, per kind of agent or connection (`harness::session_key`).
    pub sessions: BTreeMap<String, String>,
    /// The newest change (`history`) each of those conversations was told of.
    pub knows: BTreeMap<String, String>,
    /// When the user last pressed Stop.
    pub stopped_at: u64,
}

impl Bot {
    pub fn told(&self) -> Told {
        Told { name: self.name.clone(), role: self.role.clone(), instructions: self.instructions.clone(), rules: self.rules.clone() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum JobState {
    Queued,
    Working,
    /// The bot asked something and stopped its turn there.
    Done,
    Failed,
    Stopped,
}

/// Who gave a bot work.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct From {
    /// "user", "bot", "agent" (Claude Code and the like), "schedule", "computer".
    pub kind: String,
    /// The bot's id, for "bot".
    pub id: String,
    pub name: String,
    /// "app", "phone", "telegram", "claude-code", …
    pub via: String,
    /// The paired computer whose bot it is, for "computer" (`sync.rs`).
    pub computer: String,
}

impl From {
    /// The user wrote it in a topic on another computer, which passed it on (`Engine::pass_on`).
    pub fn passed_on(&self) -> bool {
        self.kind == "computer" && self.via == "user"
    }

    /// The user wrote it, here or there: it's always answered, and goes before plans. (Not whether it may answer a
    /// card: what comes from another computer never does.)
    pub fn wrote_user(&self) -> bool {
        self.kind == "user" || self.passed_on()
    }
}

/// Work handed over: what whoever takes it on has to know.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Handover {
    pub task: String,
    pub done: String,
    pub left: String,
    pub finished_when: String,
    pub branch: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: String,
    pub bot: String,
    /// "message", "task", "reply", "schedule", "note" (a bot tells it something: nobody waits for an answer).
    pub kind: String,
    pub title: String,
    pub text: String,
    #[serde(default)]
    pub from: From,
    #[serde(default)]
    pub handover: Option<Handover>,
    pub state: JobState,
    pub created_at: u64,
    #[serde(default)]
    pub started_at: Option<u64>,
    #[serde(default)]
    pub finished_at: Option<u64>,
    #[serde(default)]
    pub result: String,
    /// How many bots passed it on: at `MAX_HOPS` nobody may pass it further.
    #[serde(default)]
    pub hops: u32,
    /// Times it was started (a restart in the middle starts it again, once).
    #[serde(default)]
    pub tries: u32,
    /// The AI connection that did it.
    #[serde(default)]
    pub provider: String,
}

/// Bots that hand work to each other all night would use up every account.
pub const MAX_HOPS: u32 = 6;

/// One entry of a bot's chat.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub at: u64,
    pub from: From,
    /// "text", "say", "file", "approval", "question", "draft", "change", "task", "notice".
    pub kind: String,
    pub text: String,
    #[serde(default)]
    pub data: Value,
    /// For what waits on the user: "open", then what became of it ("answered", "allowed", "denied",
    /// "cancelled": set aside, nothing follows from it, "expired").
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub job: String,
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

/// "HH:MM" as minutes of the day.
pub fn minutes(t: &str) -> Option<u32> {
    let (h, m) = t.trim().split_once(':')?;
    let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// Whether `at` (minutes) is between two times of day; over midnight too. Unset or equal: `empty`.
pub fn between(from: &str, to: &str, at: u32, empty: bool) -> bool {
    match (minutes(from), minutes(to)) {
        (Some(a), Some(b)) if a < b => (a..b).contains(&at),
        (Some(a), Some(b)) if a > b => at >= a || at < b,
        _ => empty,
    }
}

impl Hours {
    pub fn now_open(&self) -> bool {
        use chrono::{Datelike, Timelike};
        let now = chrono::Local::now();
        self.open(now.weekday().number_from_monday() as u8, now.hour() * 60 + now.minute())
    }

    pub fn open(&self, day: u8, at: u32) -> bool {
        // (the part after midnight belongs to the day it started on)
        let over = matches!((minutes(&self.from), minutes(&self.to)), (Some(a), Some(b)) if a > b && at < b);
        let day = if over { if day == 1 { 7 } else { day - 1 } } else { day };
        (self.days.is_empty() || self.days.contains(&day)) && between(&self.from, &self.to, at, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hours() {
        let h = |from: &str, to: &str, days: &[u8]| Hours { from: from.into(), to: to.into(), days: days.to_vec() };
        assert!(Hours::default().open(3, 0) && Hours::default().open(7, 1439));
        assert!(h("09:00", "18:00", &[]).open(1, 540) && !h("09:00", "18:00", &[]).open(1, 1080));
        // Friday night goes on into Saturday morning
        let night = h("22:00", "06:00", &[5]);
        assert!(night.open(5, 1380) && night.open(6, 300) && !night.open(5, 300) && !night.open(6, 1380));
        // days alone
        assert!(h("", "", &[1]).open(1, 5) && !h("", "", &[1]).open(2, 5));
        assert!(!between("", "", 5, false));
    }

    #[test]
    fn reminders() {
        // on for bots from before them, by day
        let t: TelegramSettings = serde_json::from_value(serde_json::json!({ "enabled": true })).unwrap();
        assert_eq!((t.remind.on, t.remind.every(), t.remind.hours.open(1, 480), t.remind.hours.open(1, 1320)), (true, 300_000, true, false));
        let r = |minutes, from: &str, to: &str| Remind { on: true, minutes, hours: Hours { from: from.into(), to: to.into(), days: vec![] } };
        assert!(r(5, "", "").problem().is_none() && r(1, "22:00", "06:00").problem().is_none());
        assert!(r(0, "", "").problem().is_some() && r(5, "08:00", "").problem().is_some() && r(5, "8", "9").problem().is_some());
    }
}
