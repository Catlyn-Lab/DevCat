//! DevCat Agent in the app: runs `crates/harness` sessions for the AI workspace's chat tabs.
//! Everything a turn does is sent to the window as `agent-event` ({ sessionId, event }); tool calls
//! that need approval wait for `agent_approve` (closing the tab or stopping counts as a no).
//! Paired phones open the same chats (remote/dispatch.rs): the events of a running turn are kept,
//! numbered, so a chat opened in the middle of a turn catches up; `agent-chat` tells them when a
//! chat starts working, needs the user or finishes.
use crate::error::{AppError, AppResult};
use async_trait::async_trait;
use devcat_harness::jobs::{JobInfo, Jobs};
use devcat_harness::approval::{ApprovalRequest, Decision, Question, PlanAnswer, PlanRequest};
use devcat_harness::mcp::{McpTool, Server};
use crate::agent_rules::Use;
use devcat_harness::prompt::{Environment, PROJECT_RULES, USER_RULES, home_dir, skills, system_prompt};
use devcat_harness::tools::Registry;
use devcat_harness::{Agent, AgentEvent, Approver, Block, Cancel, Llm, Mode, Policy, Session, SessionEvent, Usage};
use once_cell::sync::{Lazy, OnceCell};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use tokio::sync::oneshot;

static DIR: OnceCell<PathBuf> = OnceCell::new();
static RUNS: Lazy<Mutex<HashMap<String, Arc<Run>>>> = Lazy::new(Default::default);

/// Sessions are kept in `<data>/agent-sessions/<id>.jsonl`.
pub fn init(data_dir: PathBuf) {
    let _ = DIR.set(data_dir.join("agent-sessions"));
    // ghost chats left behind by a crash
    if let Ok(g) = ghost_dir() {
        let _ = std::fs::remove_dir_all(g);
    }
}

/// Ghost chats (opened in a window of their own) keep nothing: their log, helpers' logs and
/// attachments live in this temporary folder only while the chat is open, and are deleted when it
/// closes (its tab or window closes, or the app quits; what a crash leaves is deleted at the next
/// start). They don't read or write the shared memory, notes or rooms and aren't listed (Sessions,
/// phones). A phone can't open the window's ones; it has its own (`phone_ghost`), which end when
/// it leaves the chat or stays away (remote/mod.rs `disconnected`). One folder per data folder, so DevCat Dev and DevCat
/// don't delete each other's.
fn ghost_dir() -> AppResult<PathBuf> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    dir()?.hash(&mut h);
    Ok(std::env::temp_dir().join(format!("devcat-ghost-{:x}", h.finish())))
}

/// Whether `session_id` is an open ghost chat.
pub fn is_ghost(session_id: &str) -> bool {
    RUNS.lock().get(session_id).is_some_and(|r| r.ghost.is_some())
}

/// Where an open ghost chat lives: its window's label, or [`phone_ghost`] of a phone.
pub fn ghost_of(session_id: &str) -> Option<String> {
    RUNS.lock().get(session_id).and_then(|r| r.ghost.clone())
}

/// What a phone's own ghost chats are tied to, in place of a window (never a window label).
pub fn phone_ghost(device_id: &str) -> String {
    format!("phone-ghost:{device_id}")
}

/// What integrations need to know about an open chat.
#[derive(Debug, Clone)]
pub struct ChatMeta {
    pub cwd: String,
    pub provider_id: String,
    pub owner: String,
    pub title: String,
    pub ghost: bool,
    pub busy: bool,
}

/// An open chat, if there is one with that id.
pub fn meta(session_id: &str) -> Option<ChatMeta> {
    let run = RUNS.lock().get(session_id).cloned()?;
    let title = run.log.lock().title.clone();
    Some(ChatMeta {
        cwd: run.cwd.clone(),
        provider_id: run.provider_id.clone(),
        owner: run.owner.clone(),
        title,
        ghost: run.ghost.is_some(),
        busy: run.busy.load(Ordering::SeqCst),
    })
}

/// The open chat's last answer (the text of its last step that said something; all of it when
/// it was cut off at the output limit and went on), as of its last finished turn.
pub fn last_answer(session_id: &str) -> Option<String> {
    let run = RUNS.lock().get(session_id).cloned()?;
    let log = run.log.lock();
    Some(devcat_harness::answer_of(&log.events)).filter(|t| !t.is_empty())
}

/// Files the open chat wrote or edited (absolute paths, first change first), as of its last
/// finished turn.
pub fn changed_files(session_id: &str) -> Vec<String> {
    let Some(run) = RUNS.lock().get(session_id).cloned() else { return vec![] };
    let log = run.log.lock();
    let mut out: Vec<String> = Vec::new();
    for e in &log.events {
        let SessionEvent::Assistant { content, .. } = e else { continue };
        for b in content {
            if let devcat_harness::Block::ToolUse { name, input, .. } = b
                && (name == "write" || name == "edit")
                && let Some(p) = input.get("path").and_then(Value::as_str)
            {
                let abs = std::path::Path::new(&run.cwd).join(p).to_string_lossy().into_owned();
                if !out.contains(&abs) {
                    out.push(abs);
                }
            }
        }
    }
    out
}

/// Delete what a ghost chat kept (after its turn has stopped).
fn forget_ghost(run: Arc<Run>) {
    crate::rt::spawn(async move {
        // a stopped turn lets go of the session; then nothing writes to its files anymore
        let _ = tokio::time::timeout(std::time::Duration::from_secs(10), run.turn.lock()).await;
        if let Ok(g) = ghost_dir() {
            let _ = tokio::fs::remove_file(g.join(format!("{}.jsonl", run.id))).await;
            let _ = tokio::fs::remove_dir_all(g.join(format!("{}.agents", run.id))).await;
            let _ = tokio::fs::remove_dir_all(g.join("attachments").join(&run.id)).await;
            // its scratch folder (only ever one under the ghost folder)
            if std::path::Path::new(&run.cwd).starts_with(g.join("work")) {
                let _ = tokio::fs::remove_dir_all(&run.cwd).await;
            }
        }
    });
}

/// A window was closed: its ghost chats end, and what they kept is deleted.
pub fn close_ghosts_of(window: &str) {
    let ids: Vec<String> = RUNS.lock().values().filter(|r| r.ghost.as_deref() == Some(window)).map(|r| r.id.clone()).collect();
    for id in ids {
        let _ = close(&id);
    }
}

pub(crate) fn dir() -> AppResult<&'static PathBuf> {
    DIR.get().ok_or_else(|| AppError::msg("DevCat Agent is not initialised"))
}

/// Where the project files saved before the agent changes them are kept (see
/// `devcat_harness::checkpoint`): one store for every folder, next to the chats.
fn checkpoints_dir() -> AppResult<PathBuf> {
    Ok(dir()?.parent().map(|d| d.join("agent-checkpoints")).unwrap_or_else(|| dir().map(|d| d.join("checkpoints")).unwrap_or_default()))
}

/// Where chats are saved; other features (ticket fixing) put their sessions here so the AI
/// workspace can open them.
pub fn sessions_dir() -> AppResult<&'static PathBuf> {
    dir()
}

struct Run {
    id: String,
    cwd: String,
    provider_id: String,
    provider_name: String,
    /// Where the chat was opened: "desktop" or "phone:<name>".
    origin: String,
    /// Who opened it: "desktop", the phone's device id (only they end it), or [`SCHEDULE`].
    owner: String,
    /// A scheduled job's chat is open in a tab: a later run doesn't close it.
    viewed: AtomicBool,
    /// The session as of the last finished turn (a running turn holds `turn`).
    log: Mutex<Snapshot>,
    /// When it last started or finished working (ms).
    since: AtomicU64,
    /// The connection's model API (with its key); the chat can switch `model`.
    cfg: devcat_harness::LlmConfig,
    turn: tokio::sync::Mutex<(Agent, Session)>,
    /// Messages sent while it works (the agent's own inbox): read before its next step.
    inbox: devcat_harness::Inbox,
    /// The agent's own permission mode: a change while it works counts from its next tool call on.
    policy: devcat_harness::LivePolicy,
    /// The agent's own permission rules, and which of them count in this chat (`agent_rules.rs`).
    rules: devcat_harness::rules::LiveRules,
    rules_use: Use,
    cancel: Mutex<Cancel>,
    approver: Arc<UiApprover>,
    busy: AtomicBool,
    /// What it's busy with is a command the user ran (`agent_run_command`), not a turn: no message
    /// can be queued for it.
    own_command: AtomicBool,
    /// Its commands that go on in the background (`devcat_harness::jobs`): killed when it closes.
    jobs: Jobs,
    /// What the agent loaded for this folder (shown in the chat).
    context: Mutex<AgentContext>,
    /// MCP server processes (stopped when the chat closes).
    mcp: Mutex<Vec<Arc<Server>>>,
    /// A ghost chat: the label of the window it's open in (see [`ghost_dir`]).
    ghost: Option<String>,
    /// How hard the model thinks, as the chat last chose (None: the provider's default).
    effort: Mutex<Option<devcat_harness::Effort>>,
    /// The connection's output limit and "thinking off" the model was built with.
    limits: Mutex<(u32, bool)>,
    /// A chat in a folder on an SSH host: the host its tools work on (`agent_ssh.rs`).
    remote: Option<Arc<crate::agent_ssh::Host>>,
    /// It has the `ssh_*` tools for the user's SSH sessions (`agent_tools/ssh.rs`).
    ssh_tools: bool,
    /// The user put the files back to a checkpoint (`agent_restore`): the model hears it with the
    /// next message, or it would go on from files that aren't there anymore.
    restored: Mutex<Option<String>>,
    /// The model the chat chose (the connection's, or one picked in the chat): the agent's model may
    /// name its fallback's while that takes the steps.
    model: Mutex<String>,
    /// Turns answered since the agent last looked back over the chat to learn from it.
    since_review: AtomicU32,
    /// The review running now (a new message stops it: the chat has moved on).
    review: Mutex<Option<Cancel>>,
}

/// Rules, skills and MCP servers the agent found for the folder.
#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct AgentContext {
    pub rules: Vec<String>,
    pub skills: Vec<String>,
    pub mcp: Vec<McpInfo>,
    /// Problems worth telling the user (an MCP server that didn't start, ...).
    pub notices: Vec<String>,
    /// MCP servers are still starting (their tools come when they're ready).
    pub mcp_loading: bool,
    /// DevCat connections the agent can use (names).
    pub connections: Vec<String>,
    /// The connection the chat was opened from (its name): the chat is about it.
    pub focus: Option<String>,
    /// Its kind ("postgres", "kubernetes", ...).
    pub focus_kind: Option<String>,
    /// A ghost chat: nothing of it is kept once it closes.
    pub ghost: bool,
    /// Hook files that run in this chat ("~/.claude/settings.json (2)").
    pub hooks: Vec<String>,
    /// Hooks the user hasn't allowed for this folder yet (or that changed since): they don't run
    /// until the user allows them on the computer.
    pub hooks_review: Option<HooksReview>,
    /// Allow rules in the project's own files the user hasn't accepted yet: they don't count until
    /// the user does (`agent_rules.rs`).
    pub rules_waiting: usize,
    /// What's wrong with permission files that can't be read now (the rules they had still count).
    pub rules_problems: Vec<String>,
    /// The folder is on an SSH host (its name): the agent's files and commands are there.
    pub host: Option<String>,
    /// That folder as the host resolved it (`ssh://…/home/me/app` for `ssh://…/~/app`): what the
    /// paths the agent writes are relative to.
    pub host_folder: Option<String>,
}

/// Hooks waiting for the user's OK: what they'd run.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct HooksReview {
    pub files: Vec<String>,
    /// "PreToolUse (Bash): ./check.sh"
    pub commands: Vec<String>,
    /// What wouldn't run anyway (other events and hook types).
    pub skipped: Vec<String>,
    /// The hooks as shown: allowing them sends it back, so what's allowed is what the user saw.
    pub digest: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct McpInfo {
    pub name: String,
    pub tools: usize,
}

#[derive(Clone, Default)]
struct Snapshot {
    events: Vec<SessionEvent>,
    title: String,
    usage: Usage,
    model: String,
}

impl Snapshot {
    fn of(agent: &Agent, session: &Session) -> Self {
        Snapshot { events: session.events().to_vec(), title: session.title(), usage: session.usage(), model: agent.model.name() }
    }
}

/// Events of the running turn, numbered (`seq`) so a chat opened meanwhile skips what it got.
#[derive(Default)]
struct Live {
    seq: u64,
    events: Vec<Value>,
}

fn emit(session_id: &str, event: Value) {
    crate::events::emit("agent-event", json!({ "sessionId": session_id, "event": event }));
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

type Asked<T> = Mutex<HashMap<String, oneshot::Sender<T>>>;

/// Calls only the computer's window answers, never a phone or a chat app, though either may answer
/// others in the same chat: page review is desktop only, and whoever allows an action on the page
/// has to see that page (AGENTS.md, "Page review").
const AT_COMPUTER: &[&str] = &["review_act"];

/// A phone or chat app tried to allow a call of [`AT_COMPUTER`].
pub const ANSWER_AT_COMPUTER: &str = "This is allowed in DevCat on the computer, where the page is.";

/// Whether an approval of `tool` is for the computer's window only (`Tool::at_computer`: no mode
/// set from a phone or a chat app stands in for it either).
pub fn at_computer(tool: &str) -> bool {
    AT_COMPUTER.contains(&tool)
}

/// Whether the request `tool_use_id` waits for an answer at the computer ([`at_computer`]).
pub fn waits_at_computer(session_id: &str, tool_use_id: &str) -> bool {
    RUNS.lock().get(session_id).is_some_and(|r| r.approver.here.lock().contains(tool_use_id))
}

/// Asks the window: sends the request as an event and waits for `agent_approve` (for a question
/// `agent_answer`, for a plan `agent_plan`).
#[derive(Default)]
struct UiApprover {
    session_id: String,
    /// Requests waiting for the computer's window ([`AT_COMPUTER`]).
    here: Mutex<std::collections::HashSet<String>>,
    /// Someone looks at this chat, so a plan can wait for them (not a job's, a delegated task's or a
    /// chat app's: those get the plan as the answer).
    plans: bool,
    /// The folder whose permission rules this chat may add to; None: it doesn't.
    rules_folder: Option<String>,
    pending: Asked<Decision>,
    questions: Asked<String>,
    planned: Asked<PlanAnswer>,
    live: Mutex<Live>,
}

#[async_trait]
impl Approver for UiApprover {
    async fn decide(&self, req: &ApprovalRequest) -> (Decision, String) {
        // a coding agent's delegated task waits for nobody (`agent_delegate`)
        if crate::agent_jobs::is_delegated(&self.session_id) {
            return (Decision::Deny { reason: Some(crate::agent_jobs::DELEGATED_DENY.into()) }, "delegated".into());
        }
        // (before it can be answered)
        if at_computer(&req.tool) {
            self.here.lock().insert(req.tool_use_id.clone());
        }
        let rx = self.wait_for(&self.pending, &req.tool_use_id);
        self.send(json!({ "type": "approval", "request": req }));
        chat_changed(&self.session_id);
        crate::agent_jobs::waiting(&self.session_id, &req.summary);
        let answer = rx.answer().await;
        self.here.lock().remove(&req.tool_use_id);
        match answer {
            Some(d) => (d, "user".into()),
            // the tab was closed or the turn stopped: fail closed
            None => (Decision::Deny { reason: Some("Nobody answered.".into()) }, "closed".into()),
        }
    }

    async fn ask(&self, q: &Question) -> Option<String> {
        // nobody answers a delegated task's questions: it decides, and says so in its summary
        if crate::agent_jobs::is_delegated(&self.session_id) {
            return Some("Nobody can answer here (a delegated task): make the most sensible choice yourself and mention it in your summary.".into());
        }
        let rx = self.wait_for(&self.questions, &q.tool_use_id);
        self.send(json!({ "type": "question", "question": q }));
        chat_changed(&self.session_id);
        crate::agent_jobs::waiting(&self.session_id, &q.question);
        rx.answer().await
    }

    fn saves_rules(&self) -> bool {
        self.rules_folder.is_some()
    }

    async fn save_rules(&self, rules: &[String]) -> Result<(), String> {
        crate::agent_rules::save(self.rules_folder.as_deref().ok_or("Rules aren't saved in this chat.")?, rules)
    }

    fn takes_plans(&self) -> bool {
        self.plans && !crate::agent_jobs::is_delegated(&self.session_id)
    }

    async fn plan(&self, p: &PlanRequest) -> Option<PlanAnswer> {
        let rx = self.wait_for(&self.planned, &p.tool_use_id);
        self.send(json!({ "type": "plan", "plan": p }));
        chat_changed(&self.session_id);
        rx.answer().await
    }
}

/// A request that waits for the user. Dropped unanswered (the mode the user switched to settled it,
/// or the turn stopped), it's off the list, so nobody is told the chat still waits.
struct Waiting<'a, T> {
    list: &'a Asked<T>,
    id: String,
    session_id: &'a str,
    rx: oneshot::Receiver<T>,
}

impl<T> Waiting<'_, T> {
    async fn answer(mut self) -> Option<T> {
        (&mut self.rx).await.ok()
    }
}

impl<T> Drop for Waiting<'_, T> {
    fn drop(&mut self) {
        let left = self.list.lock().remove(&self.id).is_some();
        if left {
            chat_changed(self.session_id);
        }
    }
}

impl UiApprover {
    fn wait_for<'a, T>(&'a self, list: &'a Asked<T>, id: &str) -> Waiting<'a, T> {
        let (tx, rx) = oneshot::channel();
        list.lock().insert(id.to_string(), tx);
        Waiting { list, id: id.to_string(), session_id: &self.session_id, rx }
    }

    fn deny_all(&self) {
        self.pending.lock().clear();
        self.questions.lock().clear();
        self.planned.lock().clear();
    }

    /// Send an event of the turn, and keep it for chats opened before the turn ends.
    fn send(&self, event: Value) {
        self.send_with(&mut self.live.lock(), event);
    }

    /// `send` with `live` already locked.
    fn send_with(&self, live: &mut Live, event: Value) {
        live.seq += 1;
        if matches!(event["type"].as_str(), Some("turnStart" | "userCommand")) {
            live.events.clear();
        }
        // a running command's output so far, in one event; nothing once its result is there
        let mut kept = event.clone();
        if matches!(event["type"].as_str(), Some("toolProgress" | "toolResult"))
            && let Some(at) = live.events.iter().rposition(|e| e["type"] == "toolProgress" && e["id"] == event["id"])
        {
            let before = live.events.remove(at);
            if let (Some(a), Some(b)) = (before["chunk"].as_str(), event["chunk"].as_str()) {
                kept["chunk"] = json!(end_of(&format!("{a}{b}"), devcat_harness::tools::live::PIECE));
            }
        }
        // what a call being written says so far: only the latest, and nothing once the step is there
        match event["type"].as_str() {
            Some("toolInput") => live.events.retain(|e| e["type"] != "toolInput" || e["id"] != event["id"]),
            Some("step" | "retry") => live.events.retain(|e| e["type"] != "toolInput"),
            _ => {}
        }
        // (the background commands come with the opened chat itself: `AgentOpened::shells`)
        if event["type"] != "shells" {
            live.events.push(kept);
        }
        // chat apps linked to its folder (integrations: approvals, questions, results)
        crate::integrations::agent_event(&self.session_id, &event);
        crate::events::emit("agent-event", json!({ "sessionId": self.session_id, "event": event, "seq": live.seq }));
    }

    /// What the chat waits for: the command or edit to approve, or the question.
    fn waiting(&self) -> Option<String> {
        let (pending, questions, planned) = (self.pending.lock(), self.questions.lock(), self.planned.lock());
        self.live.lock().events.iter().rev().find_map(|e| match e["type"].as_str() {
            Some("approval") if pending.contains_key(e["request"]["toolUseId"].as_str()?) => {
                let verb = match e["request"]["kind"].as_str() {
                    Some("exec") => "Run",
                    Some("edit") | Some("edit-outside") => "Edit",
                    _ => "Allow",
                };
                Some(format!("{verb}: {}", e["request"]["summary"].as_str()?))
            }
            Some("question") if questions.contains_key(e["question"]["toolUseId"].as_str()?) => e["question"]["question"].as_str().map(String::from),
            Some("plan") if planned.contains_key(e["plan"]["toolUseId"].as_str()?) => Some("Start with its plan?".into()),
            _ => None,
        })
    }
}

/// The last `max` bytes of `s` or a little less.
fn end_of(s: &str, max: usize) -> &str {
    let mut at = s.len().saturating_sub(max);
    while !s.is_char_boundary(at) {
        at += 1;
    }
    &s[at..]
}

/// A chat that's open (in a tab or on a phone), for the phone's list.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ChatInfo {
    pub session_id: String,
    pub cwd: String,
    pub title: String,
    pub provider_id: String,
    pub provider_name: String,
    pub origin: String,
    pub busy: bool,
    /// What it asks the user, while it waits.
    pub waiting: Option<String>,
    pub since: u64,
}

fn info(run: &Run) -> ChatInfo {
    ChatInfo {
        session_id: run.id.clone(),
        cwd: run.cwd.clone(),
        title: run.log.lock().title.clone(),
        provider_id: run.provider_id.clone(),
        provider_name: run.provider_name.clone(),
        origin: run.origin.clone(),
        busy: run.busy.load(Ordering::SeqCst),
        waiting: run.approver.waiting(),
        since: run.since.load(Ordering::SeqCst),
    }
}

/// Open chats that have been used, newest activity first.
pub fn list() -> Vec<ChatInfo> {
    let runs: Vec<Arc<Run>> = RUNS.lock().values().cloned().collect();
    let mut out: Vec<ChatInfo> = runs
        .iter()
        .filter(|r| r.ghost.is_none())
        .filter(|r| r.busy.load(Ordering::SeqCst) || r.log.lock().events.iter().any(|e| matches!(e, SessionEvent::User { .. })))
        .map(|r| info(r))
        .collect();
    out.sort_by(|a, b| b.since.cmp(&a.since));
    out
}

/// Who opened a chat ("desktop" / a phone's device id), if it's open.
pub fn owner(session_id: &str) -> Option<String> {
    RUNS.lock().get(session_id).map(|r| r.owner.clone())
}

/// A chat that's open (running) right now, as opposed to one saved on disk.
pub fn is_running(session_id: &str) -> bool {
    RUNS.lock().contains_key(session_id)
}

/// An open chat's info, even one that has no message yet (`list` leaves those out).
pub fn info_of(session_id: &str) -> Option<ChatInfo> {
    RUNS.lock().get(session_id).map(|r| info(r))
}

/// A chat that's running, or saved on disk.
pub fn exists(session_id: &str) -> bool {
    RUNS.lock().contains_key(session_id) || (valid_id(session_id) && dir().is_ok_and(|d| d.join(format!("{session_id}.jsonl")).exists()))
}

/// Whether a chat reaches an SSH host: it works in a folder on one (open, or saved: its session's
/// folder), or it has the `ssh_*` tools. A paired phone doesn't use these: the agent would log in
/// to the host with the session's saved password (AGENTS.md, "the SSH workbench is desktop-only").
pub fn on_ssh_host(session_id: &str) -> bool {
    if let Some(run) = RUNS.lock().get(session_id) {
        return run.remote.is_some() || run.ssh_tools || crate::agent_ssh::is_remote(&run.cwd);
    }
    if !valid_id(session_id) {
        return false;
    }
    let Ok(file) = dir().map(|d| d.join(format!("{session_id}.jsonl"))) else { return false };
    // the first line is the session's meta, with its folder
    let first = std::fs::File::open(file).ok().and_then(|f| std::io::BufRead::lines(std::io::BufReader::new(f)).next()).and_then(Result::ok);
    first.and_then(|l| serde_json::from_str::<Value>(&l).ok()).and_then(|m| m["cwd"].as_str().map(crate::agent_ssh::is_remote)).unwrap_or(false)
}

/// Tell phones a chat started or stopped working or waiting.
fn chat_changed(session_id: &str) {
    let run = RUNS.lock().get(session_id).cloned().filter(|r| r.ghost.is_none());
    if let Some(run) = run {
        crate::events::emit("agent-chat", info(&run));
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentOpened {
    pub session_id: String,
    pub title: String,
    pub model: String,
    pub provider_name: String,
    pub busy: bool,
    /// The session so far (the chat view rebuilds itself from it).
    pub events: Vec<SessionEvent>,
    pub usage: Usage,
    pub context: AgentContext,
    /// While a turn runs: its events so far (applied after `events`), and the number of the last
    /// one (later `agent-event`s carry higher ones).
    pub live: Vec<Value>,
    pub seq: u64,
    /// Its commands in the background (later ones come as `shells` events).
    pub shells: Vec<JobInfo>,
}

/// The most image data (base64 characters) a chat brings to a phone or browser as it opens: the
/// whole answer is one message, of at most `devcat_remote_proto::MAX_FRAME` (64 MB).
pub(crate) const PHONE_IMAGES: usize = 32 * 1024 * 1024;

impl AgentOpened {
    /// Keep the newest images, up to `budget` characters of base64, and leave the older ones out.
    /// The user's attachments go too: the chat draws them from the message's text.
    pub(crate) fn fit_images(&mut self, budget: usize) {
        let mut left = budget;
        let mut fits = |size: usize| {
            let fits = size <= left;
            if fits {
                left -= size;
            }
            fits
        };
        for event in self.live.iter_mut().rev() {
            let Some(images) = event.get_mut("images").and_then(Value::as_array_mut) else { continue };
            for i in (0..images.len()).rev() {
                if !fits(images[i]["data"].as_str().map_or(0, str::len)) {
                    images.remove(i);
                }
            }
        }
        for event in self.events.iter_mut().rev() {
            match event {
                SessionEvent::User { images, .. } => images.clear(),
                SessionEvent::ToolResults { results, image_of, .. } => {
                    // the n-th image is from the call `image_of[n]`: they go together
                    let at: Vec<usize> = (0..results.len()).filter(|&i| matches!(results[i], Block::Image { .. })).collect();
                    for (n, &i) in at.iter().enumerate().rev() {
                        if let Block::Image { data, .. } = &results[i]
                            && !fits(data.len())
                        {
                            results.remove(i);
                            if n < image_of.len() {
                                image_of.remove(n);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// Hooks run commands on this computer, so they run only in folders where the user allowed the
/// hooks as they are now: `<data>/agent-hooks.json` maps a folder to the digest of its hooks.
/// Chats whose commands run in the sandbox, in `<data>/agent-sandbox.json`: the setting comes
/// from the computer, and a chat continued later (from a phone, after a restart) keeps it.
fn sandbox_file() -> AppResult<PathBuf> {
    Ok(dir()?.parent().unwrap_or(dir()?).join("agent-sandbox.json"))
}

fn sandbox_saved(session_id: &str) -> bool {
    let Ok(text) = sandbox_file().and_then(|f| std::fs::read_to_string(f).map_err(Into::into)) else { return false };
    serde_json::from_str::<Value>(&text).ok().and_then(|v| v["on"].as_array().map(|a| a.iter().any(|s| s.as_str() == Some(session_id)))).unwrap_or(false)
}

fn sandbox_save(session_id: &str, on: bool) -> AppResult<()> {
    if sandbox_saved(session_id) == on {
        return Ok(());
    }
    let file = sandbox_file()?;
    let mut ids: Vec<String> = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v["on"].as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())).unwrap_or_default();
    ids.retain(|s| s != session_id);
    if on {
        ids.push(session_id.to_string());
    }
    std::fs::write(&file, serde_json::to_string_pretty(&json!({ "on": ids })).unwrap_or_default())?;
    Ok(())
}

/// The model a chat chose in place of its connection's, in `<id>.model.json` next to its log, so a
/// chat continued later (after a restart, from the Sessions list) goes on with it rather than the
/// connection's model. Kept with the connection it was chosen on: another connection's models differ.
fn model_file(session_id: &str) -> AppResult<PathBuf> {
    Ok(dir()?.join(format!("{session_id}.model.json")))
}

fn model_saved(session_id: &str, provider_id: &str) -> Option<String> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(model_file(session_id).ok()?).ok()?).ok()?;
    let model = v["model"].as_str().filter(|m| !m.trim().is_empty())?;
    (v["provider"].as_str() == Some(provider_id)).then(|| model.to_string())
}

/// Remembers `model` for the chat; the connection's own model (`default`) is forgotten instead, so
/// the chat follows the connection again.
fn model_save(session_id: &str, provider_id: &str, model: &str, default: &str) -> AppResult<()> {
    let file = model_file(session_id)?;
    if model == default {
        let _ = std::fs::remove_file(file);
        return Ok(());
    }
    std::fs::write(file, serde_json::to_string(&json!({ "provider": provider_id, "model": model })).unwrap_or_default())?;
    Ok(())
}

fn hooks_file() -> AppResult<PathBuf> {
    Ok(dir()?.parent().unwrap_or(dir()?).join("agent-hooks.json"))
}

pub(crate) fn folder_key(cwd: &str) -> String {
    let p = cwd.trim_end_matches(['/', '\\']).replace('\\', "/");
    if cfg!(windows) { p.to_lowercase() } else { p }
}

fn hooks_trusted(cwd: &str, digest: &str) -> bool {
    let Ok(text) = hooks_file().and_then(|f| std::fs::read_to_string(f).map_err(Into::into)) else { return false };
    let v: Value = serde_json::from_str(&text).unwrap_or_default();
    !digest.is_empty() && v["trusted"][folder_key(cwd)].as_str() == Some(digest)
}

fn trust_hooks(cwd: &str, digest: &str) -> AppResult<()> {
    let file = hooks_file()?;
    let mut v: Value = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| json!({}));
    if !v["trusted"].is_object() {
        v["trusted"] = json!({});
    }
    v["trusted"][folder_key(cwd)] = json!(digest);
    std::fs::write(&file, serde_json::to_string_pretty(&v).unwrap_or_default())?;
    Ok(())
}

/// The hooks for `cwd`: (the ones that run, what the chat shows).
fn hooks_for(cwd: &str) -> (devcat_harness::hooks::Hooks, Vec<String>, Option<HooksReview>) {
    let found = devcat_harness::hooks::load(std::path::Path::new(cwd), home_dir().as_deref());
    if found.hooks.is_empty() {
        return Default::default();
    }
    let files = found.files.iter().map(|(f, n)| format!("{f} ({n})")).collect();
    if hooks_trusted(cwd, &found.digest) {
        (found.hooks, files, None)
    } else {
        (Default::default(), vec![], Some(HooksReview { files, commands: found.commands, skipped: found.skipped, digest: found.digest }))
    }
}

/// Allow the hooks of a chat's folder as the chat showed them (`digest`, from its review). If they
/// changed since (an edit, a `git pull`), nothing is allowed: the chats show them as they are now,
/// to look at again. Every open chat in that folder runs them from its next step on.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn agent_trust_hooks(session_id: String, digest: String) -> AppResult<()> {
    let run = run_of(&session_id)?;
    if run.remote.is_some() {
        return Err(AppError::msg("Hooks don't run in a folder on an SSH host."));
    }
    let found = devcat_harness::hooks::load(std::path::Path::new(&run.cwd), home_dir().as_deref());
    let same = !found.digest.is_empty() && found.digest == digest;
    if same {
        trust_hooks(&run.cwd, &found.digest)?;
    }
    let key = folder_key(&run.cwd);
    let runs: Vec<Arc<Run>> = RUNS.lock().values().filter(|r| folder_key(&r.cwd) == key).cloned().collect();
    for run in runs {
        let (hooks, files, review) = hooks_for(&run.cwd);
        let ctx = {
            let mut c = run.context.lock();
            c.hooks = files;
            c.hooks_review = review;
            c.clone()
        };
        emit(&run.id, json!({ "type": "context", "context": ctx }));
        // between turns: a running turn keeps what it started with
        crate::rt::spawn(async move {
            run.turn.lock().await.0.hooks = Arc::new(hooks);
        });
    }
    if !same {
        return Err(AppError::msg("The hooks changed since this chat showed them, so they weren't allowed. Here they are as they are now: look at them again."));
    }
    Ok(())
}

/// The permission rules of a chat: its folder, which of them count, and the live ones.
pub(crate) fn rules_of(session_id: &str) -> AppResult<(String, Use, devcat_harness::rules::LiveRules)> {
    let run = run_of(session_id)?;
    Ok((run.cwd.clone(), run.rules_use, run.rules.clone()))
}

/// The permission rules of `cwd` changed: every open chat there goes by them from its next call on.
pub(crate) fn rules_changed(cwd: &str) {
    let key = folder_key(cwd);
    let runs: Vec<Arc<Run>> = RUNS.lock().values().filter(|r| folder_key(&r.cwd) == key).cloned().collect();
    runs.iter().for_each(|r| reread_rules(r));
}

fn reread_rules(run: &Run) {
    let (problems, waiting) = crate::agent_rules::refresh(&run.rules, run.rules_use, &run.cwd);
    let ctx = {
        let mut c = run.context.lock();
        if c.rules_waiting == waiting && c.rules_problems == problems {
            return;
        }
        c.rules_problems = problems;
        c.rules_waiting = waiting;
        c.clone()
    };
    emit(&run.id, json!({ "type": "context", "context": ctx }));
}

/// MCP servers get this long to start; the chat works without them meanwhile.
const MCP_START: std::time::Duration = std::time::Duration::from_secs(25);

/// An MCP server whose tool definitions take more than about this many tokens is pointed out:
/// they go with every request of the chat.
const HEAVY_TOOLS: usize = 15_000;

/// What to tell the user about an MCP server with `tools` tools whose definitions have `chars`
/// characters, when that's a lot: every step of the chat sends them, so answers get slower and
/// dearer and the context window fills sooner (with a few hundred tools, in a few dozen steps).
fn heavy_tools_notice(name: &str, tools: usize, chars: usize, deferred: bool) -> Option<String> {
    let tokens = chars / 4;
    (tokens > HEAVY_TOOLS).then(|| {
        if deferred {
            return format!(
                "MCP server \"{name}\" has {tools} tools, about {}k tokens: too many to send with every request, so the agent looks up the ones it needs (tool_search) and only those go along.",
                (tokens + 500) / 1000
            );
        }
        format!(
            "MCP server \"{name}\" adds {tools} tools, about {}k tokens, to every request of this chat: each step is slower and costs more, and the context window fills that much sooner. If you don't need it here, turn it off where it's configured (\"disabled\": true in its entry).",
            (tokens + 500) / 1000
        )
    })
}

/// Whether a chat may keep commands running in the background.
fn background(origin: &str, owner: &str) -> bool {
    origin == "desktop" && owner == "desktop"
}

#[allow(clippy::too_many_arguments)]
async fn build(cwd: &str, provider_id: &str, session: Session, origin: &str, owner: &str, focus: Option<&str>, ghost: Option<&str>, connections: bool) -> AppResult<Arc<Run>> {
    let (provider, cfg) = crate::ai::agent_config(provider_id)?;
    let id = session.id.clone();
    let rules_use = Use::of(ghost.is_some(), crate::agent_ssh::is_remote(cwd), owner);
    let rules_folder = (rules_use == Use::Full).then(|| cwd.to_string());
    let approver = Arc::new(UiApprover { session_id: id.clone(), rules_folder, plans: owner != SCHEDULE && !owner.starts_with("integration:"), ..Default::default() });
    let dir = std::path::Path::new(cwd);
    let home = home_dir();
    // a folder on an SSH host: the agent's files and commands are there (agent_ssh.rs)
    let remote = if ghost.is_none() && crate::agent_ssh::is_remote(cwd) { Some(Arc::new(crate::agent_ssh::probe(cwd).await?)) } else { None };
    let shell = if cfg!(windows) { "PowerShell" } else { "bash" };
    // a ghost chat starts from nothing: no rule files or skills (the user's or a project's)
    let env = Environment { cwd: dir, os: std::env::consts::OS, shell, date: &today() };
    let mut system = match &remote {
        Some(h) => devcat_harness::prompt::system_prompt_remote(
            &devcat_harness::prompt::RemoteEnvironment { host: &h.label, folder: &h.root, os: &h.os, shell: &h.shell, date: &today(), rules: &h.rules },
            home.as_deref(),
        ),
        None if ghost.is_some() => devcat_harness::prompt::system_prompt_with_home(&env, None),
        None => system_prompt(&env),
    };
    // opened from a connection: the chat sees that connection's project, and knows what's in it
    let focus = match focus {
        Some(id) => Some(focused(id)?),
        None => None,
    };
    let mut scope = match &focus {
        Some(c) => crate::agent_tools::Scope { project: c.project_id.clone(), folder: Some(dir.to_path_buf()), ..Default::default() },
        None => crate::agent_tools::Scope::folder(dir),
    };
    // the user's SSH sessions they opened to agents (`ssh_*`): in a chat of this computer's window
    // only, never a phone's or a chat app's (AGENTS.md)
    scope.ssh = origin == "desktop" && ghost.is_none() && connections;
    // and the pages open in Review tabs (`review_*`): the same chats
    scope.review = scope.ssh;
    if let Some(c) = &focus {
        system.push_str("\n\n");
        system.push_str(&crate::agent_tools::brief(&scope, c).await);
    }
    // the memory every agent of the user's shares (see memory/mod.rs); a ghost chat neither
    // reads nor writes it
    if ghost.is_none() {
        system.push_str("\n\n");
        system.push_str(&crate::memory::brief(crate::memory::place_for(&scope).as_ref(), None));
    } else {
        system.push_str("\n\nThis is a ghost chat: the user asked for a fresh conversation that keeps nothing. There's no project: the working folder is an empty scratch folder, deleted with everything in it when the chat closes. You have no memory, notes, rooms, DevCat connections or MCP servers here. Don't assume anything about the user's projects; ask if you need something.");
    }

    // What the agent picks up from the folder, for the chat to show.
    let mut context = AgentContext::default();
    let home = if ghost.is_some() { None } else { home };
    if let Some(h) = &home {
        context.rules.extend(USER_RULES.iter().filter(|r| h.join(r).exists()).map(|r| format!("~/{r}")));
    }
    match &remote {
        // read on the host; no skills (their files are on this computer, `read` works on the host)
        Some(h) => context.rules.extend(h.rules.iter().map(|(name, _)| name.clone())),
        None => {
            context.rules.extend(PROJECT_RULES.iter().filter(|r| dir.join(r).exists()).map(|r| r.to_string()));
            context.skills = skills(dir, home.as_deref()).into_iter().map(|s| s.name).collect();
        }
    }
    // the user's own MCP servers run on this computer, in an SSH folder too (a project's
    // .mcp.json is on the host: not read)
    let configured = ghost.is_none() && !devcat_harness::mcp::configured(dir, home.as_deref()).0.is_empty();
    context.mcp_loading = configured;
    // the user's DevCat connections (databases, Redis, MongoDB, clusters) and notes
    let mut tools = match &remote {
        Some(h) => {
            let mut t = Registry::standard().without(crate::agent_ssh::REPLACED);
            for tool in crate::agent_ssh::tools(h.clone()) {
                t.add_arc(tool);
            }
            t
        }
        None => Registry::standard(),
    };
    if ghost.is_none() {
        for t in crate::memory::tools::for_scope(&scope, "devcat-agent") {
            tools.add_arc(t);
        }
    }
    if ghost.is_none() && connections {
        crate::agent_tools::add(&mut tools, &scope);
    }
    if ghost.is_none() {
        crate::agent_notes::add(&mut tools);
        // named project_todo_*: `todo_write` is the chat's checklist here
        for t in crate::todos::tools::for_agent(&scope) {
            tools.add_arc(t);
        }
    }
    // the folder's earlier chats (`chat_search`): where connections are on, since what an agent
    // read from them (rows, logs) is in those chats too; never in a ghost chat, which keeps nothing
    // writing down a procedure as a skill: on this computer (skills are its files, an SSH host's
    // chat doesn't read them), never in a ghost chat
    if ghost.is_none() && remote.is_none() {
        tools.add(devcat_harness::tools::SkillSave { home: home.clone() });
    }
    if ghost.is_none() && connections {
        tools.add(devcat_harness::tools::ChatSearch { dir: sessions_dir()?.clone(), cwd: cwd.to_string(), current: Some(id.clone()) });
    }
    // a bot's chat (bots/): talk to the user and its team, show files, make screenshots and PDFs
    if let Some(bot) = origin.strip_prefix("bot:") {
        for t in crate::bots::tools::for_bot(bot) {
            tools.add_arc(t);
        }
    }
    // the rooms the user lets coding agents use (rooms_tools.rs)
    if ghost.is_none() && crate::rooms_tools::allowed_anywhere() {
        for t in crate::rooms_tools::tools("devcat-agent", false) {
            tools.add_arc(t);
        }
    }
    // commands in the background need someone at the chat who sees them run and can stop them: a tab
    // of this computer's window (not a phone's, a scheduled job's, a delegated or a chat app's chat)
    let jobs = Jobs::default();
    if background(origin, owner) {
        let starter: Arc<dyn devcat_harness::jobs::Starter> = match &remote {
            Some(h) => Arc::new(crate::agent_ssh::InBackground(h.clone())),
            None => Arc::new(devcat_harness::tools::shell::Local),
        };
        devcat_harness::jobs::add(&mut tools, starter, &jobs);
        let ap = approver.clone();
        jobs.observe(move |shells| ap.send(json!({ "type": "shells", "shells": shells })));
    }
    context.connections = if ghost.is_none() && connections { crate::agent_tools::names(&scope) } else { vec![] };
    let ssh_tools = tools.specs().iter().any(|t| t.name.starts_with("ssh_"));
    context.focus_kind = focus.as_ref().map(|c| crate::agent_tools::kind_name(c.kind).to_string());
    context.focus = focus.map(|c| c.name);
    context.ghost = ghost.is_some();
    // hooks are commands on this computer, for a folder that's here: none in an SSH folder
    let (hooks, hook_files, review) = if ghost.is_none() && remote.is_none() { hooks_for(cwd) } else { Default::default() };
    (context.hooks, context.hooks_review) = (hook_files, review);
    if let Some(h) = &remote {
        context.host = Some(h.label.clone());
        context.host_folder = crate::claude::remote::Target::parse(cwd).filter(|_| h.root.starts_with('/')).map(|t| t.uri(&h.root));
        if let Some(why) = &h.unreachable {
            context.notices.push(format!("Can't work on {} yet: {why} The agent tries again with each file or command.", h.label));
        }
    }
    // a chat continued later goes on with the model it chose (`model_saved`), not the connection's
    let chosen = ghost.is_none().then(|| model_saved(&session.id, provider_id)).flatten().unwrap_or_else(|| cfg.model.clone());
    let mut agent = Agent::new(model_of(provider_id, devcat_harness::LlmConfig { model: chosen.clone(), ..cfg.clone() }), tools, Policy::Ask, approver.clone(), system);
    agent.hooks = Arc::new(hooks);
    // the OS sandbox guards this computer: commands on an SSH host don't run in it
    agent.sandbox = ghost.is_none() && remote.is_none() && sandbox_saved(&session.id);
    // the files are saved before the agent changes them, so the user can put them back: on this
    // computer only (an SSH host's files aren't here), and not in a ghost chat (it keeps nothing)
    if ghost.is_none() && remote.is_none() {
        agent.checkpoints = Some(Arc::new(devcat_harness::checkpoint::Checkpoints::new(&checkpoints_dir()?, dir)));
    }
    let log = Snapshot::of(&agent, &session);
    let inbox = agent.inbox.clone();
    let policy = agent.policy.clone();
    let rules = agent.rules.clone();
    let (problems, waiting) = crate::agent_rules::refresh(&rules, rules_use, cwd);
    context.rules_problems = problems;
    context.rules_waiting = waiting;
    let run = Arc::new(Run {
        id,
        cwd: cwd.to_string(),
        provider_id: provider_id.to_string(),
        provider_name: provider.name,
        origin: origin.to_string(),
        owner: owner.to_string(),
        viewed: AtomicBool::new(false),
        log: Mutex::new(log),
        since: AtomicU64::new(now_ms()),
        limits: Mutex::new((cfg.max_tokens, cfg.thinking_off)),
        cfg,
        turn: tokio::sync::Mutex::new((agent, session)),
        inbox,
        policy,
        rules,
        rules_use,
        cancel: Mutex::new(Cancel::default()),
        approver,
        busy: AtomicBool::new(false),
        own_command: AtomicBool::new(false),
        jobs,
        context: Mutex::new(context),
        mcp: Mutex::default(),
        ghost: ghost.map(String::from),
        effort: Mutex::new(None),
        remote,
        ssh_tools,
        restored: Mutex::default(),
        since_review: AtomicU32::new(0),
        review: Mutex::default(),
        model: Mutex::new(chosen),
    });
    // MCP servers start in the background: the chat opens right away and gets their tools when
    // they're ready (between turns, never in the middle of one).
    if configured {
        let (run2, dir, home) = (Arc::downgrade(&run), dir.to_path_buf(), home.clone());
        tokio::spawn(async move {
            let (servers, errors) = match tokio::time::timeout(MCP_START, devcat_harness::mcp::connect_all(&dir, home.as_deref())).await {
                Ok(r) => r,
                Err(_) => (vec![], vec![format!("MCP servers took longer than {} s to start; this chat runs without them.", MCP_START.as_secs())]),
            };
            let Some(run) = run2.upgrade() else { return };
            let mut heavy = Vec::new();
            {
                use devcat_harness::tools::Tool;
                let mut g = run.turn.lock().await;
                let mut sizes = Vec::new();
                for s in &servers {
                    let tools = McpTool::all(s);
                    let chars: usize = tools.iter().map(|t| t.spec()).map(|s| s.name.len() + s.description.len() + s.input_schema.to_string().len()).sum();
                    sizes.push((s.name.clone(), tools.len(), chars));
                    for t in tools {
                        g.0.tools.add(t);
                    }
                }
                // with this many, they're looked up when needed instead (Registry::declared)
                let deferred = g.0.tools.defers();
                heavy.extend(sizes.into_iter().filter_map(|(name, n, chars)| heavy_tools_notice(&name, n, chars, deferred)));
            }
            let ctx = {
                let mut c = run.context.lock();
                c.notices.extend(errors);
                c.notices.extend(heavy);
                c.mcp = servers.iter().map(|s| McpInfo { name: s.name.clone(), tools: s.tools.len() }).collect();
                c.mcp_loading = false;
                c.clone()
            };
            *run.mcp.lock() = servers;
            emit(&run.id, json!({ "type": "context", "context": ctx }));
        });
    }
    Ok(run)
}

/// Open a chat: a new session, or `session_id` to continue one (still running or from disk).
/// `connection_id`: opened from that connection (a database, a cluster): the chat is about it.
#[cfg_attr(feature = "gui", tauri::command)]
/// `ghost_window`: a ghost chat in that window (its label): nothing of it is kept (see [`ghost_dir`]).
pub async fn agent_open(cwd: String, provider_id: String, session_id: Option<String>, connection_id: Option<String>, ghost_window: Option<String>) -> AppResult<AgentOpened> {
    let ghost = ghost_window.as_deref().filter(|w| !w.is_empty());
    open(cwd, provider_id, session_id, "desktop", "desktop", connection_id.as_deref().filter(|c| !c.is_empty()), ghost, true).await
}

/// The connection a chat is opened from, if agents may use it (not an SSH session, AI access on).
fn focused(id: &str) -> AppResult<crate::models::ConnectionConfig> {
    let st = crate::state::St::get();
    let c = st.store.get(id).map_err(|_| AppError::msg("That connection doesn't exist anymore."))?;
    let scope = crate::agent_tools::Scope { project: c.project_id.clone(), ..Default::default() };
    crate::agent_tools::view(&scope).connections.into_iter().find(|v| v.id == id).ok_or_else(|| {
        AppError::msg(format!("Agents can't use {}: its AI access is off. Turn it on in Edit connection → Advanced.", c.name))
    })
}

/// The owner of a scheduled job's chat: the run goes on when a tab showing it closes.
pub const SCHEDULE: &str = "schedule";

/// `agent_open` for the window or a phone (`origin`: "desktop" / "phone:<name>", `owner`:
/// "desktop" / the phone's device id; both kept from whoever opened the chat first).
/// `focus`: the id of the connection the chat is opened from (see [`focused`]). `ghost`: a new ghost
/// chat, open in that window (see [`ghost_dir`]). `connections`: it gets the DevCat connection tools
/// (a chat app's link may leave them out: their rows would go to the chat app).
#[allow(clippy::too_many_arguments)]
pub async fn open(cwd: String, provider_id: String, session_id: Option<String>, origin: &str, owner: &str, focus: Option<&str>, ghost: Option<&str>, connections: bool) -> AppResult<AgentOpened> {
    let existing = session_id.as_ref().and_then(|id| RUNS.lock().get(id).cloned());
    // a phone opens only its own ghost chats again, never a window's
    if existing.as_ref().is_some_and(|r| r.ghost.is_some() && origin != "desktop" && r.ghost.as_deref() != ghost) {
        return Err(AppError::msg("That chat is a ghost chat: it's only in its window on the computer."));
    }
    let run = match (existing, session_id) {
        (Some(r), _) => r,
        // a ghost chat that was closed is gone: a new one starts
        // starts from nothing: an empty scratch folder of its own, not the user's project
        (None, _) if ghost.is_some() => {
            let g = ghost_dir()?;
            let work = g.join("work").join(uuid::Uuid::new_v4().to_string());
            tokio::fs::create_dir_all(&work).await?;
            let work = work.to_string_lossy().into_owned();
            build(&work, &provider_id, Session::create(&g, &work).await.map_err(|e| AppError::msg(e.to_string()))?, origin, owner, None, ghost, false).await?
        }
        (None, Some(id)) if valid_id(&id) && dir()?.join(format!("{id}.jsonl")).exists() => {
            let session = Session::open(&dir()?.join(format!("{id}.jsonl"))).await.map_err(|e| AppError::msg(e.to_string()))?;
            build(&cwd, &provider_id, session, origin, owner, focus, None, connections).await?
        }
        _ => build(&cwd, &provider_id, Session::create(dir()?, &cwd).await.map_err(|e| AppError::msg(e.to_string()))?, origin, owner, focus, None, connections).await?,
    };
    RUNS.lock().insert(run.id.clone(), run.clone());
    if origin == "desktop" && run.owner == SCHEDULE {
        run.viewed.store(true, Ordering::SeqCst);
    }
    // While a turn runs: the session as it was when the turn started, and the turn's events so
    // far. A turn ends (log updated, `live` cleared, `turnEnd` sent, not busy) all under `live`,
    // so holding it here, `log` and `live` never both hold the same turn. (Locks: `live`, then
    // `turn` without waiting, then `log`.)
    let (snap, live, seq, busy) = {
        let l = run.approver.live.lock();
        let busy = run.busy.load(Ordering::SeqCst);
        if busy {
            (run.log.lock().clone(), l.events.clone(), l.seq, busy)
        } else {
            let snap = match run.turn.try_lock() {
                Ok(g) => Snapshot::of(&g.0, &g.1),
                Err(_) => run.log.lock().clone(),
            };
            (snap, vec![], l.seq, busy)
        }
    };
    Ok(AgentOpened {
        session_id: run.id.clone(),
        title: snap.title,
        model: snap.model,
        provider_name: run.provider_name.clone(),
        busy,
        events: snap.events,
        usage: snap.usage,
        context: run.context.lock().clone(),
        live,
        seq,
        shells: run.jobs.list(),
    })
}

/// A chat's log for the Trace view: each line as written (with `ms`, when it was written), and the
/// logs of the helpers it started, by file name (`<session>.agents/<call>.jsonl`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentTrace {
    pub events: Vec<Value>,
    pub helpers: HashMap<String, Vec<Value>>,
    /// The session file.
    pub path: String,
}

#[cfg_attr(feature = "gui", tauri::command)]
pub async fn agent_trace(session_id: String) -> AppResult<AgentTrace> {
    if !valid_id(&session_id) {
        return Err(AppError::msg("Not a DevCat Agent chat"));
    }
    let path = dir()?.join(format!("{session_id}.jsonl"));
    if !path.exists() {
        return Err(AppError::msg("This chat isn't saved yet: send a message first"));
    }
    let events = trace_lines(&path).await?;
    let mut helpers = HashMap::new();
    if let Ok(mut rd) = tokio::fs::read_dir(path.with_extension("agents")).await {
        while let Ok(Some(e)) = rd.next_entry().await {
            let p = e.path();
            if let (Some(name), Some("jsonl")) = (p.file_stem().and_then(|s| s.to_str()), p.extension().and_then(|x| x.to_str())) {
                helpers.insert(name.to_string(), trace_lines(&p).await.unwrap_or_default());
            }
        }
    }
    Ok(AgentTrace { events, helpers, path: path.to_string_lossy().into_owned() })
}

/// A session file's lines, without the attached images' data (their size stays).
async fn trace_lines(path: &std::path::Path) -> AppResult<Vec<Value>> {
    let text = tokio::fs::read_to_string(path).await?;
    Ok(text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .map(|mut v| {
            // attached to a message (`images`), or brought by a tool (among its `results`)
            for list in ["images", "results"] {
                for block in v.get_mut(list).and_then(Value::as_array_mut).into_iter().flatten() {
                    if block["type"] == "image"
                        && let Some(data) = block.get_mut("data")
                    {
                        *data = json!(format!("[{} characters of base64]", data.as_str().map_or(0, str::len)));
                    }
                }
            }
            v
        })
        .collect())
}

/// Rename a chat: a `title` event at the end of its session file (the last one names the chat).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn agent_rename(session_id: String, title: String) -> AppResult<()> {
    let title: String = title.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect();
    if title.is_empty() {
        return Err(AppError::msg("The name can't be empty"));
    }
    if !valid_id(&session_id) {
        return Err(AppError::msg("Not a DevCat Agent chat"));
    }
    // An open chat writes it through its own session, so the title it reports stays the new one;
    // during a turn that happens when the turn ends.
    if let Ok(run) = run_of(&session_id) {
        crate::rt::spawn(async move {
            let mut turn = run.turn.lock().await;
            if turn.1.append(SessionEvent::Title { title: title.clone() }).await.is_ok() {
                run.log.lock().title = title;
            }
            drop(turn);
            chat_changed(&run.id);
        });
        return Ok(());
    }
    let path = dir()?.join(format!("{session_id}.jsonl"));
    if !path.exists() {
        return Err(AppError::msg("That chat isn't saved yet: send a message first"));
    }
    let mut line = serde_json::to_string(&SessionEvent::Title { title }).map_err(|e| AppError::msg(e.to_string()))?;
    line.push('\n');
    use tokio::io::AsyncWriteExt;
    let mut f = tokio::fs::OpenOptions::new().append(true).open(&path).await?;
    f.write_all(line.as_bytes()).await?;
    f.flush().await?;
    Ok(())
}

/// Go back to one of the user's messages (`text`, the `nth` with that text, from 0) to say
/// something else: a new chat with the conversation before it, which this returns the id of. The
/// chat it came from stays as it was. Not for a ghost chat (it keeps nothing, and a copy would
/// be kept), nor while the agent works (stop it first: the log is still being written).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn agent_fork(session_id: String, text: String, nth: usize) -> AppResult<String> {
    if !valid_id(&session_id) {
        return Err(AppError::msg("Not a DevCat Agent chat"));
    }
    if is_ghost(&session_id) {
        return Err(AppError::msg("A ghost chat keeps nothing, so it can't be copied from an earlier message. Edit the message in a new ghost chat instead."));
    }
    let fork = |session: &Session| {
        let at = session.user_message(&text, nth).ok_or_else(|| AppError::msg("That message isn't in the chat's log (it may not have been sent yet)."))?;
        let title = format!("{} (edited)", session.title().trim_end_matches(" (edited)"));
        Ok::<_, AppError>((at, title))
    };
    let open = RUNS.lock().get(&session_id).cloned();
    let new = match open {
        Some(run) => {
            if run.busy.load(Ordering::SeqCst) {
                return Err(AppError::msg("The agent is working: stop it first, then edit the message."));
            }
            let g = run.turn.try_lock().map_err(|_| AppError::msg("The agent is working: stop it first, then edit the message."))?;
            let (at, title) = fork(&g.1)?;
            g.1.fork(dir()?, at, &title).await
        }
        None => {
            let path = dir()?.join(format!("{session_id}.jsonl"));
            if !path.exists() {
                return Err(AppError::msg("That chat isn't saved yet: send a message first"));
            }
            let session = Session::open(&path).await.map_err(|e| AppError::msg(e.to_string()))?;
            let (at, title) = fork(&session)?;
            session.fork(dir()?, at, &title).await
        }
    }
    .map_err(|e| AppError::msg(e.to_string()))?;
    // what goes with the log: the helpers' logs (for the trace), the sandbox setting and the chosen model
    let (from, to) = (dir()?.join(format!("{session_id}.agents")), new.path().with_extension("agents"));
    if let Ok(mut rd) = tokio::fs::read_dir(&from).await {
        let _ = tokio::fs::create_dir_all(&to).await;
        while let Ok(Some(e)) = rd.next_entry().await {
            let _ = tokio::fs::copy(e.path(), to.join(e.file_name())).await;
        }
    }
    if sandbox_saved(&session_id) {
        let _ = sandbox_save(&new.id, true);
    }
    if let (Ok(from), Ok(to)) = (model_file(&session_id), model_file(&new.id)) {
        let _ = tokio::fs::copy(from, to).await;
    }
    // the checkpoints taken before the message it goes back to: the same events, the same places
    let at = new.events().len();
    for m in devcat_harness::session::marks_at(&dir()?.join(format!("{session_id}.jsonl"))).await.into_iter().filter(|m| m.at < at) {
        let _ = new.add_mark(m).await;
    }
    Ok(new.id)
}

/// What changed in a file since a checkpoint, for the window.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreInfo {
    /// What the checkpoint was taken before ("before editing src/main.rs").
    pub label: String,
    /// When (ms).
    pub ms: u64,
    /// The files that differ from it, and how ("added" since, "modified", "deleted").
    pub files: Vec<(String, String)>,
}

/// Put the chat folder's files back to how they were before the user's message `text` (the `nth`
/// with that text, from 0), or (`preview`) only say what that would change. The checkpoint is the
/// first one the agent took after that message: the files before its first change. Restoring
/// saves the files as they are first, so a restore can be undone too. Not while the agent works,
/// and only in a chat on this computer (an SSH folder and a ghost chat have no checkpoints).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn agent_restore(session_id: String, text: String, nth: usize, preview: bool) -> AppResult<RestoreInfo> {
    let run = run_of(&session_id)?;
    if run.ghost.is_some() || run.remote.is_some() {
        return Err(AppError::msg("This chat's files aren't saved before the agent changes them (a ghost chat, or a folder on an SSH host)."));
    }
    if run.busy.load(Ordering::SeqCst) {
        return Err(AppError::msg("The agent is working: stop it first, then put the files back."));
    }
    let g = run.turn.try_lock().map_err(|_| AppError::msg("The agent is working: stop it first, then put the files back."))?;
    let (agent, session) = &*g;
    let at = session.user_message(&text, nth).ok_or_else(|| AppError::msg("That message isn't in the chat's log (it may not have been sent yet)."))?;
    let mark = session.marks().await.into_iter().find(|m| m.at > at).ok_or_else(|| AppError::msg("The agent hasn't changed any files since this message, so there's nothing to put back."))?;
    let cp = agent.checkpoints.clone().ok_or_else(|| AppError::msg("This chat's files aren't saved before the agent changes them."))?;
    let changes = if preview { cp.changed_since(&mark.commit).await } else { cp.restore(&mark.commit).await }.map_err(AppError::msg)?;
    let status = |s: &devcat_harness::checkpoint::Status| serde_json::to_value(s).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
    let files: Vec<(String, String)> = changes.iter().map(|c| (c.path.clone(), status(&c.status))).collect();
    if !preview && !files.is_empty() {
        let shown: Vec<&str> = files.iter().take(30).map(|(p, _)| p.as_str()).collect();
        let more = if files.len() > shown.len() { format!(" and {} more", files.len() - shown.len()) } else { String::new() };
        let quoted: String = text.trim().chars().take(120).collect();
        *run.restored.lock() = Some(format!(
            "[The user put the project's files back to how they were before their message \"{quoted}\": {} file(s) changed ({}{more}). Changes made after that message are undone in the files, though the conversation still shows them. Read a file again before you edit it.]",
            files.len(),
            shown.join(", ")
        ));
    }
    Ok(RestoreInfo { label: mark.label, ms: mark.ms, files })
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn run_of(session_id: &str) -> AppResult<Arc<Run>> {
    RUNS.lock().get(session_id).cloned().ok_or_else(|| AppError::msg("This chat is closed. Open it again."))
}

/// Images the model is shown directly (other files are attached by path only).
const IMAGE_TYPES: &[(&str, &str)] = &[("png", "image/png"), ("jpg", "image/jpeg"), ("jpeg", "image/jpeg"), ("gif", "image/gif"), ("webp", "image/webp")];
const MAX_IMAGE: u64 = 5 * 1024 * 1024;
const MAX_IMAGES: usize = 8;
const MAX_ATTACHMENT: usize = 50 * 1024 * 1024;

/// Save a file dropped or pasted into the chat (the window has its bytes, not a path); returns
/// the path to attach.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn agent_attach(session_id: String, name: String, data: String) -> AppResult<String> {
    use base64::Engine;
    if !valid_id(&session_id) {
        return Err(AppError::msg("Invalid chat"));
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(data.as_bytes()).map_err(|e| AppError::msg(format!("Couldn't read the file: {e}")))?;
    if bytes.len() > MAX_ATTACHMENT {
        return Err(AppError::msg("Files over 50 MB can't be attached. Put it in the project folder instead."));
    }
    let safe: String = name.chars().map(|c| if c.is_alphanumeric() || " ._-()".contains(c) { c } else { '_' }).collect();
    let safe = if safe.trim().is_empty() || safe.starts_with('.') { format!("file{safe}") } else { safe };
    let folder = attachments_dir(&session_id)?;
    tokio::fs::create_dir_all(&folder).await?;
    // don't overwrite an earlier attachment with the same name
    let mut path = folder.join(&safe);
    let mut n = 1;
    while path.exists() {
        n += 1;
        path = folder.join(format!("{n}-{safe}"));
    }
    tokio::fs::write(&path, bytes).await?;
    Ok(path.to_string_lossy().into_owned())
}

/// Where a chat's dropped or pasted files are saved: `<data>/agent-attachments/<id>`.
pub fn attachments_dir(session_id: &str) -> AppResult<PathBuf> {
    if !valid_id(session_id) {
        return Err(AppError::msg("Invalid chat"));
    }
    if is_ghost(session_id) {
        return Ok(ghost_dir()?.join("attachments").join(session_id));
    }
    Ok(dir()?.parent().unwrap_or(dir()?).join("agent-attachments").join(session_id))
}

/// The message as the model gets it: the text, a list of the attached files, and the images.
/// `host`: the chat works on an SSH host, so the files are copied there and listed with their
/// paths on it (attached images are also shown to the model, as anywhere).
async fn with_attachments(text: &str, paths: &[String], host: Option<&crate::agent_ssh::Host>) -> (String, Vec<Block>) {
    if paths.is_empty() {
        return (text.to_string(), vec![]);
    }
    use base64::Engine;
    let staged: HashMap<String, Result<String, String>> = match host {
        Some(h) => crate::agent_ssh::stage(&h.uri, paths).await.into_iter().collect(),
        None => HashMap::new(),
    };
    let mut images = Vec::new();
    let mut lines = Vec::new();
    for p in paths {
        let path = std::path::Path::new(p);
        let size = tokio::fs::metadata(path).await.map(|m| m.len()).unwrap_or(0);
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let image = IMAGE_TYPES.iter().find(|(e, _)| *e == ext).map(|(_, t)| *t);
        let mut note = String::new();
        if let Some(media_type) = image {
            if size <= MAX_IMAGE && images.len() < MAX_IMAGES {
                if let Ok(bytes) = tokio::fs::read(path).await {
                    images.push(Block::Image { media_type: media_type.into(), data: base64::engine::general_purpose::STANDARD.encode(bytes) });
                    note = ", shown to you below".into();
                }
            } else {
                note = ", too large to show: inspect it with a script if needed".into();
            }
        }
        let shown = match (host, staged.get(p)) {
            (Some(h), Some(Ok(there))) => format!("{there} (on {}, copied from the user's computer", h.label),
            (Some(h), Some(Err(why))) => format!("{} (on the user's computer only: it couldn't be copied to {}: {why}", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), h.label),
            _ => format!("{p} ("),
        };
        let sep = if shown.ends_with('(') { "" } else { ", " };
        lines.push(format!("- {shown}{sep}{}{note})", human_size(size)));
    }
    let text = if text.trim().is_empty() { "See the attached files." } else { text };
    (format!("{text}\n\nAttached files:\n{}", lines.join("\n")), images)
}

fn human_size(n: u64) -> String {
    match n {
        0..1024 => format!("{n} B"),
        1024..1_048_576 => format!("{:.0} KB", n as f64 / 1024.0),
        _ => format!("{:.1} MB", n as f64 / 1_048_576.0),
    }
}

/// Answer the model's question (`ask_user`).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn agent_answer(session_id: String, tool_use_id: String, answer: String) -> AppResult<()> {
    let run = run_of(&session_id)?;
    let tx = run.approver.questions.lock().remove(&tool_use_id).ok_or_else(|| AppError::msg("That question was already answered"))?;
    let _ = tx.send(answer);
    chat_changed(&session_id);
    Ok(())
}

/// Answer the model's plan (`plan_ready`): start it in a mode, or keep planning.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn agent_plan(session_id: String, tool_use_id: String, answer: PlanAnswer) -> AppResult<()> {
    let run = run_of(&session_id)?;
    let tx = run.approver.planned.lock().remove(&tool_use_id).ok_or_else(|| AppError::msg("That plan was already answered"))?;
    let _ = tx.send(answer);
    chat_changed(&session_id);
    Ok(())
}

/// [`agent_answer`] from a phone or a chat app: the turn counts as away from here on.
pub async fn answer_from_away(session_id: String, tool_use_id: String, answer: String) -> AppResult<()> {
    spoken_to_from_away(&session_id)?;
    agent_answer(session_id, tool_use_id, answer).await
}

/// [`agent_plan`] from a phone, in the same way.
pub async fn plan_from_away(session_id: String, tool_use_id: String, answer: PlanAnswer) -> AppResult<()> {
    spoken_to_from_away(&session_id)?;
    agent_plan(session_id, tool_use_id, answer).await
}

/// [`agent_approve`] from a phone or a chat app, in the same way (a no can say what to do instead).
pub async fn approve_from_away(session_id: String, tool_use_id: String, decision: Decision) -> AppResult<()> {
    spoken_to_from_away(&session_id)?;
    agent_approve(session_id, tool_use_id, decision).await
}

/// Before the answer goes to the agent, so that what it does next knows. The policy stays.
fn spoken_to_from_away(session_id: &str) -> AppResult<()> {
    // (no mode allows more than Bypass, so `tighten` switches nothing: it only marks [`Mode::away`])
    run_of(session_id)?.policy.tighten(Mode::away(Policy::Bypass));
    Ok(())
}

/// Send a message; the turn runs in the background and reports through `agent-event`.
/// `model` switches the chat's model from this message on (None = keep it). `attachments` are
/// file paths: images are shown to the model, every file is listed with its path.
#[cfg_attr(feature = "gui", tauri::command)]
/// `sandbox` turns the OS sandbox for its commands on or off from this message on (None = as it was).
/// `effort`: how hard the model thinks from this message on, `low` … `max`, or `auto` for the
/// provider's default (None = as it was).
#[allow(clippy::too_many_arguments)]
///
/// `mentions`: the `@path`s in the text, to go to the model with it (the computer's window finds them;
/// None from a phone or a chat app: there they're only text).
pub async fn agent_send(session_id: String, text: String, policy: Policy, model: Option<String>, attachments: Option<Vec<String>>, context_window: Option<u64>, sandbox: Option<bool>, effort: Option<String>, mentions: Option<Vec<String>>) -> AppResult<()> {
    let effort = effort.map(|e| devcat_harness::Effort::parse(&e));
    start_turn(&session_id, text, policy, model, attachments.unwrap_or_default(), context_window, sandbox, effort, mentions, true).await.map(|_| ())
}

/// [`agent_send`] for a phone or a chat app: its mode answers for no call that needs a yes at the
/// computer ([`at_computer`]). (The sandbox and `@path`s are the computer's to choose.)
pub async fn send_from_away(session_id: String, text: String, policy: Policy, model: Option<String>, attachments: Vec<String>, context_window: Option<u64>, effort: Option<String>) -> AppResult<()> {
    let effort = effort.map(|e| devcat_harness::Effort::parse(&e));
    start_turn(&session_id, text, Mode::away(policy), model, attachments, context_window, None, effort, None, true).await.map(|_| ())
}

/// The slash commands a chat in `cwd` has: the user's command templates and skills (see
/// `devcat_harness::commands`), for the chat box's list. None in a folder on an SSH host: skills
/// and commands belong to this computer (see `start_turn`).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn agent_commands(cwd: String) -> AppResult<Vec<devcat_harness::commands::Command>> {
    if cwd.starts_with("ssh://") {
        return Ok(Vec::new());
    }
    let home = home_dir();
    Ok(tokio::task::spawn_blocking(move || devcat_harness::commands::commands(std::path::Path::new(&cwd), home.as_deref())).await.unwrap_or_default())
}

/// Whether this computer can run the agent's commands in the OS sandbox (and why not).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxInfo {
    pub available: bool,
    pub reason: Option<String>,
}

#[cfg_attr(feature = "gui", tauri::command)]
pub async fn agent_sandbox() -> AppResult<SandboxInfo> {
    let r = devcat_harness::sandbox::available();
    Ok(SandboxInfo { available: r.is_ok(), reason: r.err() })
}

/// Send a message the way the chat does, and wait for the turn to end: (how it ended, the error).
/// For scheduled jobs (agent_jobs.rs).
pub async fn run_turn(session_id: &str, text: &str, policy: Policy, context_window: Option<u64>, sandbox: bool) -> AppResult<(String, Option<String>)> {
    let done = start_turn(session_id, text.to_string(), policy, None, vec![], context_window, Some(sandbox), None, None, false)
        .await?
        .ok_or_else(|| AppError::msg("The agent is still working. Stop it or wait for it to finish."))?;
    let (end, error) = done.await.map_err(|e| AppError::msg(e.to_string()))?;
    Ok((end.as_str().unwrap_or("error").to_string(), error))
}

/// [`run_turn`] for a bot (`bots/harness.rs`), with the model and effort the user gave it.
pub async fn run_bot_turn(session_id: &str, text: &str, policy: Policy, model: Option<String>, context_window: Option<u64>, effort: Option<String>) -> AppResult<(String, Option<String>)> {
    let effort = effort.map(|e| devcat_harness::Effort::parse(&e));
    let done = start_turn(session_id, text.to_string(), policy, model, vec![], context_window, None, effort, None, false)
        .await?
        .ok_or_else(|| AppError::msg("The agent is still working. Stop it or wait for it to finish."))?;
    let (end, error) = done.await.map_err(|e| AppError::msg(e.to_string()))?;
    Ok((end.as_str().unwrap_or("error").to_string(), error))
}

/// Whether this chat can run its commands in the sandbox, when that's asked for.
fn sandbox_works(run: &Run, sandbox: Option<bool>) -> AppResult<()> {
    if sandbox != Some(true) {
        return Ok(());
    }
    if run.remote.is_some() {
        return Err(AppError::msg("Commands on an SSH host don't run in the sandbox: it guards this computer. Turn it off for this chat."));
    }
    devcat_harness::sandbox::available().map_err(|why| AppError::msg(format!("The sandbox isn't available here: {why}")))
}

/// What the `@path`s of a message bring (`devcat_harness::mentions`), and the pictures among them.
/// Nothing in a ghost chat: it has no folder.
async fn mentioned(run: &Arc<Run>, mentions: Vec<String>) -> (devcat_harness::mentions::Mentioned, Vec<Block>) {
    if mentions.is_empty() || run.ghost.is_some() {
        return Default::default();
    }
    reread_rules(run);
    with_mentions(run, mentions).await
}

async fn with_mentions(run: &Run, mentions: Vec<String>) -> (devcat_harness::mentions::Mentioned, Vec<Block>) {
    use base64::Engine;
    let ctx = devcat_harness::tools::ToolCtx { rules: run.rules.clone(), ..devcat_harness::tools::ToolCtx::at(&run.cwd) };
    let Some(host) = &run.remote else {
        let (mut images, mut shown, mut rest) = (Vec::new(), Vec::new(), Vec::new());
        for m in mentions {
            let path = devcat_harness::tools::resolve(&ctx, &m);
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            let picture = IMAGE_TYPES.iter().find(|(e, _)| *e == ext).filter(|_| images.len() < MAX_IMAGES && devcat_harness::mentions::refused(&m, &ctx).is_none() && !devcat_harness::mentions::leads_out(&m, &ctx));
            let small = tokio::fs::metadata(&path).await.is_ok_and(|x| x.is_file() && x.len() <= MAX_IMAGE);
            match picture.filter(|_| small) {
                Some((_, media_type)) => {
                    let Ok(bytes) = tokio::fs::read(&path).await else { continue };
                    images.push(Block::Image { media_type: (*media_type).into(), data: base64::engine::general_purpose::STANDARD.encode(bytes) });
                    shown.push(format!("The user mentioned @{m}: it's picture {} of this message.", images.len()));
                }
                None => rest.push(m),
            }
        }
        let mut out = devcat_harness::mentions::read(&rest, &devcat_harness::tools::fs::Read, &ctx).await;
        out.context.extend(shown);
        return (out, images);
    };
    // the host says where its links lead; what is there but can't be told, and isn't plainly inside,
    // stays behind too
    let (mut inside, mut outside) = (Vec::new(), Vec::new());
    for m in mentions {
        let at = host.path(&m);
        match host.real_path(&at).await {
            Some(real) if host.inside(&real) => inside.push(m),
            None if host.inside(&at) => {}
            // (`@/components/Button` in pasted code is an import, not a file)
            _ if host.exists(&at).await => outside.push(m),
            _ => {}
        }
    }
    let mut out = devcat_harness::mentions::read(&inside, &crate::agent_ssh::Read(host.clone()), &ctx).await;
    for m in outside {
        out.keep_outside(&m);
    }
    (out, vec![])
}

/// The files and folders of a chat's folder, for the chat box's `@` list.
#[derive(Serialize, Default, Debug)]
pub struct AgentFiles {
    /// Relative to the folder, with `/`; a folder ends with one.
    files: Vec<String>,
    truncated: bool,
}

/// What `@` can name in a chat: what `.gitignore` keeps out is left out, and so is what the user's rules
/// keep from the agent. Nothing in a ghost chat.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn agent_files(session_id: String) -> AppResult<AgentFiles> {
    let run = run_of(&session_id)?;
    if run.ghost.is_some() {
        return Ok(AgentFiles::default());
    }
    let found = match &run.remote {
        Some(h) => {
            let files = crate::agent_ssh::files(h, &h.root).await.map_err(|e| AppError::msg(e.content))?;
            crate::claude::files::FoundFiles { files, truncated: false }
        }
        None => crate::claude::files::fs_find_files(run.cwd.clone()).await?,
    };
    let ctx = devcat_harness::tools::ToolCtx::at(&run.cwd);
    let rules = run.rules.clone();
    tokio::task::spawn_blocking(move || {
        let root = std::path::Path::new(&run.cwd);
        let kept = |f: &String| !rules.hides(&ctx, &root.join(f));
        let files: Vec<String> = if rules.hides_any() { found.files.into_iter().filter(kept).collect() } else { found.files };
        AgentFiles { files: with_folders(files), truncated: found.truncated }
    })
    .await
    .map_err(|e| AppError::msg(e.to_string()))
}

/// `files` with the folders they're in, each with a `/` at its end, the folders first.
fn with_folders(files: Vec<String>) -> Vec<String> {
    let mut dirs = std::collections::BTreeSet::new();
    for f in &files {
        for (i, _) in f.match_indices('/').rev() {
            // (its parents are in already)
            if !dirs.insert(f[..=i].to_string()) {
                break;
            }
        }
    }
    dirs.into_iter().chain(files).collect()
}

/// Run a command the user typed in the chat box (`!command`) in the chat's folder, or on its SSH host
/// (`Agent::user_command`). For the computer's window only: the phone dispatcher doesn't have it, and
/// a chat app's message is never one. It ends with `userCommandEnd`, not `turnEnd`: whoever waits for the
/// agent's answer (a linked chat app, notifications) has nothing to hear.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn agent_run_command(session_id: String, command: String, sandbox: Option<bool>) -> AppResult<()> {
    let run = run_of(&session_id)?;
    let command = command.trim().to_string();
    if command.is_empty() {
        return Err(AppError::msg("Type a command after the !"));
    }
    sandbox_works(&run, sandbox)?;
    {
        let _live = run.approver.live.lock();
        if run.busy.load(Ordering::SeqCst) {
            return Err(AppError::msg("The agent is working: run the command when it's done, or stop it first."));
        }
        run.own_command.store(true, Ordering::SeqCst);
        run.busy.store(true, Ordering::SeqCst);
        // (here, so a Stop right after this reaches it)
        *run.cancel.lock() = Cancel::default();
    }
    let cancel = run.cancel.lock().clone();
    run.since.store(now_ms(), Ordering::SeqCst);
    if let Some(r) = run.review.lock().take() {
        r.cancel();
    }
    chat_changed(&run.id);
    tokio::spawn(async move {
        use futures::FutureExt;
        let started = std::time::Instant::now();
        let ap = run.approver.clone();
        let work = async {
            reread_rules(&run);
            let mut g = run.turn.lock().await;
            let (agent, session) = &mut *g;
            if let Some(s) = sandbox.filter(|_| run.remote.is_none()) {
                agent.sandbox = s;
            }
            let mut on = |e: AgentEvent| ap.send(serde_json::to_value(&e).unwrap_or(Value::Null));
            let res = agent.user_command(session, &command, &cancel, &mut on).await;
            let snap = Snapshot::of(agent, session);
            let mut live = ap.live.lock();
            *run.log.lock() = snap;
            ap.send_with(&mut live, json!({ "type": "userCommandEnd", "error": res.err().map(|e| e.to_string()) }));
            live.events.clear();
            run.since.store(now_ms(), Ordering::SeqCst);
            run.own_command.store(false, Ordering::SeqCst);
            run.busy.store(false, Ordering::SeqCst);
        };
        if let Err(panic) = std::panic::AssertUnwindSafe(work).catch_unwind().await {
            run.own_command.store(false, Ordering::SeqCst);
            crashed(&run, started, panic.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| panic.downcast_ref::<String>().cloned()).unwrap_or_default()).await;
        }
        chat_changed(&run.id);
    });
    Ok(())
}

/// `/compact [what to keep]`: summarize the conversation now instead of sending a message.
fn compact_focus(text: &str) -> Option<String> {
    text.trim().strip_prefix("/compact").filter(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace)).map(str::to_string)
}

/// Start a turn in the background; the handle gives how it ended. While one runs, the message is
/// queued for it instead (`queue`, the chat's messages: no handle then), or refused (a job's).
#[allow(clippy::too_many_arguments)]
async fn start_turn(session_id: &str, text: String, mode: impl Into<Mode>, model: Option<String>, attachments: Vec<String>, context_window: Option<u64>, sandbox: Option<bool>, effort: Option<Option<devcat_harness::Effort>>, mentions: Option<Vec<String>>, queue: bool) -> AppResult<Option<tokio::task::JoinHandle<(Value, Option<String>)>>> {
    let mode = mode.into();
    let run = run_of(session_id)?;
    if text.trim().is_empty() && attachments.is_empty() {
        return Err(AppError::msg("Type a message first"));
    }
    sandbox_works(&run, sandbox)?;
    // `/name args`: one of the user's commands (or skills) from the chat's folder, or DevCat's own
    // `/init` and `/review`; the model gets what it says with the message (a ghost chat has none: it
    // starts from nothing, and a chat on an SSH host has no commands or skills of the user's: they
    // belong to this computer)
    let theirs = match (&run.ghost, &run.remote) {
        (None, None) => devcat_harness::commands::expand(&text, std::path::Path::new(&run.cwd), home_dir().as_deref()).map(|(_, ask)| ask),
        _ => None,
    };
    let compact = if theirs.is_none() && attachments.is_empty() { compact_focus(&text) } else { None };
    let command = theirs.or_else(|| if run.ghost.is_none() { devcat_harness::commands::built_in(&text) } else { None });
    let (message, mut images) = with_attachments(&text, &attachments, run.remote.as_deref()).await;
    // (only the computer's window says which files a message names: see `agent_send`)
    let here = mentions.is_some();
    let (files, pictures) = if compact.is_none() { mentioned(&run, mentions.unwrap_or_default()).await } else { Default::default() };
    images.extend(pictures);
    let devcat_harness::mentions::Mentioned { context, kept_back: held } = files;
    let kept_back = |why: &String| json!({ "type": "hook", "event": "Permissions", "message": why });
    // What the model gets with the message. Called once the message is taken: a refused one mustn't use
    // up what's told once (that the files were put back to a checkpoint, `agent_restore`; the
    // background commands that ended).
    let with_it = |run: &Run| -> Vec<String> {
        if compact.is_some() {
            return command.into_iter().collect();
        }
        run.restored.lock().take().into_iter().chain(command).chain(context).chain(run.jobs.news()).collect()
    };
    // While it works, a message from the chat goes in before its next step, as in Claude Code: no
    // need to stop it first (a job's is refused). Decided under `live`, where a turn also ends, so
    // a message is either read by the turn or starts the next one.
    {
        let mut live = run.approver.live.lock();
        if run.busy.load(Ordering::SeqCst) {
            if !queue {
                return Err(AppError::msg("The agent is still working. Stop it or wait for it to finish."));
            }
            if run.own_command.load(Ordering::SeqCst) {
                return Err(AppError::msg("Your command is still running: send the message when it's done, or stop it."));
            }
            if compact.is_some() {
                return Err(AppError::msg("The agent is working: send /compact when it's done."));
            }
            // The user's own switch comes by `agent_policy`. A message (which may come from a phone
            // or a chat app, with the mode chosen there) only makes a running turn stricter.
            let mut event = json!({ "type": "queued", "text": text, "attachments": attachments, "here": here });
            if run.policy.tighten(mode) {
                // the chats' mode switches follow (desktop and phone)
                event["policy"] = json!(mode.policy);
            }
            run.inbox.push_with(message, images, with_it(&run));
            run.approver.send_with(&mut live, event);
            for why in &held {
                run.approver.send_with(&mut live, kept_back(why));
            }
            drop(live);
            chat_changed(&run.id);
            return Ok(None);
        }
        // (here, not in the turn's task: a switch right after this message must not be undone by it)
        run.policy.set(mode);
        run.busy.store(true, Ordering::SeqCst);
    }
    let command = with_it(&run);
    let cancel = Cancel::default();
    *run.cancel.lock() = cancel.clone();
    run.since.store(now_ms(), Ordering::SeqCst);
    // the chat moves on: a review of it as it was is no use anymore
    if let Some(r) = run.review.lock().take() {
        r.cancel();
    }
    Ok(Some(tokio::spawn(async move {
        let started = std::time::Instant::now();
        let ap = run.approver.clone();
        ap.send(json!({ "type": "turnStart", "text": text, "attachments": attachments }));
        for why in &held {
            ap.send(kept_back(why));
        }
        chat_changed(&run.id);
        let work = async {
        // (the files may have been changed outside DevCat)
        reread_rules(&run);
        let mut g = run.turn.lock().await;
        let (agent, session) = &mut *g;
        // a new model or effort from this message on (the same connection and key)
        let chosen = run.model.lock().clone();
        let want = model.filter(|m| !m.trim().is_empty()).unwrap_or_else(|| chosen.clone());
        let effort = effort.unwrap_or(*run.effort.lock());
        // the connection's limits as they are now (changed in AI connections since the chat opened)
        let limits = crate::ai::agent_limits(&run.provider_id).unwrap_or(*run.limits.lock());
        // (also when a fallback took the last steps: each message tries the chosen model again)
        if want != chosen || effort != *run.effort.lock() || limits != *run.limits.lock() || agent.model.name() != want {
            agent.model = model_of(&run.provider_id, devcat_harness::LlmConfig { model: want.clone(), effort, max_tokens: limits.0, thinking_off: limits.1, ..run.cfg.clone() });
            *run.effort.lock() = effort;
            *run.limits.lock() = limits;
            if want != chosen && run.ghost.is_none() {
                let _ = model_save(&run.id, &run.provider_id, &want, &run.cfg.model);
            }
            *run.model.lock() = want;
        }
        agent.context_window = context_window.filter(|&w| w > 0);
        agent.max_steps = crate::ai::agent_max_steps(&run.provider_id);
        if let Some(s) = sandbox.filter(|_| run.remote.is_none()) {
            agent.sandbox = s;
            if run.ghost.is_none() {
                let _ = sandbox_save(&run.id, s);
            }
        }
        let mut on = |e: AgentEvent| ap.send(serde_json::to_value(&e).unwrap_or(Value::Null));
        let mut res = match compact {
            Some(focus) => agent.compact(session, Some(&focus), &cancel, &mut on).await.map(|_| devcat_harness::TurnEnd::Answered),
            None => agent.turn_with(session, &message, images, command, &cancel, &mut on).await,
        };
        let (end, error) = loop {
            let (end, error) = match &res {
                Ok(end) => (serde_json::to_value(end).unwrap_or(Value::Null), None),
                Err(devcat_harness::Error::Cancelled) => (json!("stopped"), None),
                Err(e) => (json!("error"), Some(e.to_string())),
            };
            let snap = Snapshot::of(agent, session);
            // All at once for `open` and for messages sent meanwhile: either some came as it
            // finished (the next turn starts with them), or the turn moves from `live` to `log`
            // and the chat is done. After a stop or an error, the ones it didn't read go back
            // to the chat box (`unsent`).
            let next = {
                let mut live = ap.live.lock();
                let mut queued = agent.inbox.take();
                if res.is_ok() && !queued.is_empty() && !cancel.is_cancelled() {
                    Some(queued.remove(0)).map(|first| (first, queued))
                } else {
                    let unsent: Vec<String> = queued.into_iter().map(|(t, _, _)| t).collect();
                    let (usage, title) = (snap.usage.clone(), snap.title.clone());
                    *run.log.lock() = snap;
                    ap.send_with(&mut live, json!({ "type": "turnEnd", "end": end, "error": error, "usage": usage, "title": title, "elapsedMs": started.elapsed().as_millis() as u64, "unsent": unsent }));
                    live.events.clear();
                    run.since.store(now_ms(), Ordering::SeqCst);
                    run.busy.store(false, Ordering::SeqCst);
                    None
                }
            };
            let Some(((first, first_images, first_context), rest)) = next else {
                // time to look back over the chat (see `review_due`): set up now, run without the chat
                if res.as_ref().is_ok_and(|e| *e == devcat_harness::TurnEnd::Answered) && review_due(&run, session) {
                    match agent.reviewer(session).await {
                        Ok(Some(r)) => start_review(&run, r),
                        Ok(None) => {}
                        Err(e) => eprintln!("couldn't start a review of chat {}: {e}", run.id),
                    }
                }
                break (end, error);
            };
            // the others are read at its first step
            for (t, i, c) in rest {
                agent.inbox.push_with(t, i, c);
            }
            ap.send(json!({ "type": "userMessage", "text": first, "blocked": false }));
            res = agent.turn_with(session, &first, first_images, first_context, &cancel, &mut on).await;
        };
        drop(g);
        (end, error)
        };
        // A panic anywhere in the turn (a bug in a model adapter, a hook, a tool) would end this
        // task with the chat still marked as working: nothing it's sent afterwards would ever be
        // read. It ends the turn with an error instead; the chat stays usable.
        use futures::FutureExt;
        let (end, error) = match std::panic::AssertUnwindSafe(work).catch_unwind().await {
            Ok(r) => r,
            Err(panic) => crashed(&run, started, panic.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| panic.downcast_ref::<String>().cloned()).unwrap_or_default()).await,
        };
        chat_changed(&run.id);
        (end, error)
    })))
}

/// The model a chat of `provider_id` takes its steps with: `cfg`'s, with the connection's fallback
/// (`AgentSettings::fallback`) for when its provider fails.
fn model_of(provider_id: &str, cfg: devcat_harness::LlmConfig) -> Arc<dyn devcat_harness::Model> {
    let primary: Arc<dyn devcat_harness::Model> = Arc::new(Llm::new(cfg));
    match crate::ai::agent_fallback(provider_id) {
        Some((_, backup)) => Arc::new(devcat_harness::fallback::Fallback::new(primary, Arc::new(Llm::new(backup)))),
        None => primary,
    }
}

/// Turns between two looks back over a chat (see [`review_due`]).
const REVIEW_EVERY: u32 = 5;

/// Tool calls in one turn that make it worth a look back right away: a long piece of work.
const REVIEW_AFTER_CALLS: usize = 15;

/// Whether to look back over the chat now (`devcat_harness::review`): its connection learns
/// (`AgentSettings::learn`), it's a chat someone is in (not a ghost chat or a scheduled job's), and
/// [`REVIEW_EVERY`] turns have passed or this one was long. Counts the turn.
fn review_due(run: &Run, session: &Session) -> bool {
    if run.ghost.is_some() || run.owner == SCHEDULE || !crate::ai::agent_learns(&run.provider_id) {
        return false;
    }
    let turns = run.since_review.fetch_add(1, Ordering::SeqCst) + 1;
    let from = session.events().iter().rposition(|e| matches!(e, SessionEvent::User { hook: None, .. })).unwrap_or(0);
    let calls: usize = session.events()[from..].iter().map(|e| match e {
        SessionEvent::Assistant { content, .. } => content.iter().filter(|b| matches!(b, Block::ToolUse { .. })).count(),
        _ => 0,
    }).sum();
    let due = turns >= REVIEW_EVERY || calls >= REVIEW_AFTER_CALLS;
    if due {
        run.since_review.store(0, Ordering::SeqCst);
    }
    due
}

/// Run a review in the background; what it saved is shown in the chat.
fn start_review(run: &Arc<Run>, r: devcat_harness::review::Reviewer) {
    let cancel = Cancel::default();
    *run.review.lock() = Some(cancel.clone());
    let id = run.id.clone();
    tokio::spawn(async move {
        match r.run(&cancel).await {
            Ok(done) if !done.saved.is_empty() => emit(&id, json!({ "type": "reviewed", "saved": done.saved, "usage": done.usage })),
            Ok(_) | Err(devcat_harness::Error::Cancelled) => {}
            Err(e) => eprintln!("the review of chat {id} stopped: {e}"),
        }
    });
}

/// End a turn whose task panicked (`why`: the panic's message): the chat gets a `turnEnd` with
/// the error and stops being busy, as after any failed turn.
async fn crashed(run: &Arc<Run>, started: std::time::Instant, why: String) -> (Value, Option<String>) {
    let error = format!("DevCat Agent ran into a bug and stopped this turn{}. What it did up to there is kept: send a message to go on.", if why.is_empty() { String::new() } else { format!(" ({why})") });
    let ap = &run.approver;
    ap.deny_all();
    // in the log like any turn that didn't finish: a chat opened again shows where it ended, and
    // the model is told with the next message
    if let Ok(mut g) = run.turn.try_lock() {
        let _ = g.1.append(SessionEvent::Interrupted { reason: format!("DevCat Agent ran into a bug{}", if why.is_empty() { String::new() } else { format!(" ({why})") }) }).await;
    }
    let mut live = ap.live.lock();
    // the panic let go of the session; what it wrote up to there is the chat now
    let snap = match run.turn.try_lock() {
        Ok(g) => Snapshot::of(&g.0, &g.1),
        Err(_) => run.log.lock().clone(),
    };
    let unsent: Vec<String> = run.inbox.take().into_iter().map(|(t, _, _)| t).collect();
    let (usage, title) = (snap.usage, snap.title.clone());
    *run.log.lock() = snap;
    ap.send_with(&mut live, json!({ "type": "turnEnd", "end": "error", "error": error, "usage": usage, "title": title, "elapsedMs": started.elapsed().as_millis() as u64, "unsent": unsent }));
    live.events.clear();
    run.since.store(now_ms(), Ordering::SeqCst);
    run.busy.store(false, Ordering::SeqCst);
    (json!("error"), Some(error))
}

/// Switch the chat's permission mode now: while the agent works it counts from its next tool call
/// on, and settles one that waits for the user's yes when the new mode does.
/// The next message brings its own mode.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn agent_policy(session_id: String, policy: Policy) -> AppResult<()> {
    switch(&session_id, policy.into())
}

/// [`agent_policy`] from a phone: it settles nothing that waits for a yes at the computer.
pub fn policy_from_away(session_id: &str, policy: Policy) -> AppResult<()> {
    switch(session_id, Mode::away(policy))
}

fn switch(session_id: &str, mode: Mode) -> AppResult<()> {
    let run = run_of(session_id)?;
    let mut live = run.approver.live.lock();
    run.policy.set(mode);
    // a chat opened from here on must not go back to what a queued message set before this switch
    for e in live.events.iter_mut().filter_map(Value::as_object_mut) {
        e.remove("policy");
    }
    Ok(())
}

/// Stop the running turn (pending approvals count as a no).
#[cfg_attr(feature = "gui", tauri::command)]
///
/// `shells`: also its commands in the background; without it they go on.
pub async fn agent_stop(session_id: String, shells: Option<bool>) -> AppResult<()> {
    let run = run_of(&session_id)?;
    run.cancel.lock().cancel();
    run.approver.deny_all();
    if shells == Some(true) {
        run.jobs.stop_running().await;
    }
    Ok(())
}

/// What a chat's background command printed after its first `since` bytes. For the computer's
/// window, like stopping one (the phone sees that they run).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn agent_shell_output(session_id: String, id: String, since: u64) -> AppResult<devcat_harness::jobs::Printed> {
    run_of(&session_id)?.jobs.printed(&id, since).ok_or_else(|| AppError::msg("That command isn't kept anymore."))
}

/// Stop a chat's background command, or take one that has ended off the list.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn agent_shell_stop(session_id: String, id: String) -> AppResult<()> {
    let run = run_of(&session_id)?;
    if run.jobs.list().iter().any(|j| j.id == id && j.state.state == "running") {
        run.jobs.stop(&id).await;
    } else {
        run.jobs.forget(&id);
    }
    Ok(())
}

/// Answer an approval request.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn agent_approve(session_id: String, tool_use_id: String, decision: Decision) -> AppResult<()> {
    let run = run_of(&session_id)?;
    let tx = run.approver.pending.lock().remove(&tool_use_id).ok_or_else(|| AppError::msg("That request was already answered"))?;
    let _ = tx.send(decision);
    chat_changed(&session_id);
    Ok(())
}

/// A chat's tab closed: forget it and stop a running turn, unless a phone started it (that
/// phone ends it). A scheduled job's run goes on; a finished one is let go.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn agent_close(session_id: String) -> AppResult<()> {
    match owner(&session_id).as_deref() {
        Some(SCHEDULE) => {
            if let Some(run) = RUNS.lock().get(&session_id) {
                run.viewed.store(false, Ordering::SeqCst);
            }
            close_if_idle(&session_id);
            Ok(())
        }
        Some(o) if o != "desktop" => Ok(()),
        _ => close(&session_id),
    }
}

/// End a chat unless it's working or open in a tab (a job's earlier run: its log stays on disk).
pub fn close_if_idle(session_id: &str) {
    let idle = RUNS.lock().get(session_id).is_some_and(|r| !r.busy.load(Ordering::SeqCst) && !r.viewed.load(Ordering::SeqCst));
    if idle {
        let _ = close(session_id);
    }
}

/// End a chat: forget it; a running turn is stopped.
pub fn close(session_id: &str) -> AppResult<()> {
    let run = RUNS.lock().remove(session_id);
    if let Some(run) = run {
        run.cancel.lock().cancel();
        run.approver.deny_all();
        run.jobs.close();
        if run.ghost.is_some() {
            forget_ghost(run);
        } else {
            crate::events::emit("agent-chat-gone", json!({ "sessionId": session_id }));
        }
    }
    Ok(())
}

/// A saved chat, for the Sessions list.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSessionInfo {
    pub id: String,
    pub title: String,
    pub updated_ms: u64,
    /// Messages the user sent.
    pub messages: usize,
}

/// Saved DevCat Agent chats for `cwd`, newest first. Only reads the files.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn agent_sessions(cwd: String) -> AppResult<Vec<AgentSessionInfo>> {
    let dir = dir()?.clone();
    let same = |a: &str| {
        let norm = |p: &str| {
            let p = p.trim_end_matches(['/', '\\']).replace('\\', "/");
            if cfg!(windows) { p.to_lowercase() } else { p }
        };
        norm(a) == norm(&cwd)
    };
    let mut out = Vec::new();
    let Ok(mut rd) = tokio::fs::read_dir(&dir).await else { return Ok(out) };
    while let Ok(Some(e)) = rd.next_entry().await {
        let path = e.path();
        if path.extension().and_then(|x| x.to_str()) != Some("jsonl") {
            continue;
        }
        let Ok(text) = tokio::fs::read_to_string(&path).await else { continue };
        let mut lines = text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok());
        let Some(meta) = lines.next() else { continue };
        if meta["event"] != "meta" || !same(meta["cwd"].as_str().unwrap_or_default()) {
            continue;
        }
        let (mut first, mut title, mut messages) = (None::<String>, None::<String>, 0);
        for v in lines {
            match v["event"].as_str() {
                // messages from hooks (a Stop hook sending the agent on) aren't the user's
                Some("user") if v["hook"].is_null() => {
                    messages += 1;
                    if first.is_none() {
                        let t = v["text"].as_str().unwrap_or_default();
                        let t = t.split("\n\nAttached files:").next().unwrap_or(t).trim();
                        first = Some(if t.is_empty() { "Attached files".into() } else { t.lines().next().unwrap_or(t).chars().take(80).collect() });
                    }
                }
                Some("title") => title = v["title"].as_str().map(String::from),
                _ => {}
            }
        }
        if messages == 0 {
            continue; // opened but never used
        }
        let updated_ms = e.metadata().await.ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64).unwrap_or(0);
        out.push(AgentSessionInfo { id: meta["id"].as_str().unwrap_or_default().to_string(), title: title.or(first).unwrap_or_default(), updated_ms, messages });
    }
    out.sort_by(|a, b| b.updated_ms.cmp(&a.updated_ms));
    Ok(out)
}

/// Stop every running turn (app exit).
pub fn shutdown_all() {
    for run in RUNS.lock().drain().map(|(_, r)| r) {
        run.cancel.lock().cancel();
        run.approver.deny_all();
    }
    // Background commands, also a ticket agent's.
    devcat_harness::jobs::stop_all();
    // Chats' MCP servers and what they started: dropping the chats would end them, but exiting
    // drops nothing.
    devcat_harness::mcp::stop_all();
    // the app is quitting: nothing of a ghost chat stays
    if let Ok(g) = ghost_dir() {
        let _ = std::fs::remove_dir_all(g);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_trace_has_no_image_data_from_messages_or_tools() {
        let file = std::env::temp_dir().join(format!("devcat-trace-{}.jsonl", uuid::Uuid::new_v4()));
        let png = json!({ "type": "image", "media_type": "image/png", "data": "AAAA" });
        let lines = [json!({ "event": "user", "text": "x", "images": [png] }), json!({ "event": "tool_results", "results": [{ "type": "tool_result", "tool_use_id": "t", "content": "data: AAAA" }, png] })];
        std::fs::write(&file, lines.map(|l| l.to_string()).join("\n")).unwrap();
        let trace = trace_lines(&file).await.unwrap();
        let note = "[4 characters of base64]";
        assert_eq!((trace[0]["images"][0]["data"].as_str(), trace[1]["results"][1]["data"].as_str()), (Some(note), Some(note)));
        assert_eq!(trace[1]["results"][0]["content"], "data: AAAA", "text stays");
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn a_phone_gets_the_newest_images_that_fit_one_message() {
        let png = |data: &str| Block::Image { media_type: "image/png".into(), data: data.repeat(1_000_000) };
        let result = |id: &str| Block::ToolResult { tool_use_id: id.into(), content: "x".into(), is_error: false };
        let step = |a: &str, b: &str| SessionEvent::ToolResults { results: vec![result(a), result(b), png(a), png(b)], usage: Usage::default(), took_ms: vec![], image_of: vec![a.into(), b.into()] };
        let mut opened = AgentOpened {
            session_id: "s".into(),
            title: String::new(),
            model: String::new(),
            provider_name: String::new(),
            busy: true,
            // 7 MB a step with its message, 70 MB of pictures in all: over one frame
            events: (0..35).flat_map(|_| [SessionEvent::user("u", vec![png("u")]), step("a", "b")]).chain([step("c", "d")]).collect(),
            usage: Usage::default(),
            context: AgentContext::default(),
            live: vec![json!({ "type": "toolResult", "images": [png("e")] })],
            seq: 1,
            shells: vec![],
        };
        opened.fit_images(PHONE_IMAGES);
        assert!(serde_json::to_vec(&opened).unwrap().len() < devcat_remote_proto::MAX_FRAME);
        // the newest stay, each still under its call; the oldest are gone
        assert_eq!(opened.live[0]["images"].as_array().unwrap().len(), 1);
        let SessionEvent::ToolResults { results, image_of, .. } = opened.events.last().unwrap() else { panic!() };
        assert_eq!((results.len(), image_of.as_slice()), (4, &["c".to_string(), "d".to_string()][..]));
        let SessionEvent::ToolResults { results, image_of, .. } = &opened.events[1] else { panic!() };
        assert_eq!((results.len(), image_of.len()), (2, 0));
    }

    #[test]
    fn the_folders_of_a_list_of_files() {
        let files = ["README.md", "src/a/b.rs", "src/a/c.rs", "src/d.rs"].map(String::from).to_vec();
        assert_eq!(with_folders(files), ["src/", "src/a/", "README.md", "src/a/b.rs", "src/a/c.rs", "src/d.rs"]);
    }

    #[test]
    fn compact_is_a_command_only_by_its_whole_name() {
        assert_eq!(compact_focus(" /compact ").as_deref(), Some(""));
        assert_eq!(compact_focus("/compact keep the plan").as_deref(), Some(" keep the plan"));
        assert_eq!((compact_focus("/compactor"), compact_focus("what does /compact do?")), (None, None));
    }

    #[test]
    fn a_chat_continued_later_keeps_the_model_it_chose() {
        let data = std::env::temp_dir().join(format!("devcat-agent-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(data.join("agent-sessions")).unwrap();
        init(data.clone());
        let id = uuid::Uuid::new_v4().to_string();
        assert_eq!(model_saved(&id, "p1"), None);
        model_save(&id, "p1", "glm-5.3", "fable").unwrap();
        assert_eq!(model_saved(&id, "p1").as_deref(), Some("glm-5.3"));
        // chosen on another connection: that connection's models aren't this one's
        assert_eq!(model_saved(&id, "p2"), None);
        // back to the connection's own model: the chat follows the connection again
        model_save(&id, "p1", "fable", "fable").unwrap();
        assert_eq!(model_saved(&id, "p1"), None);
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn an_mcp_server_with_a_great_many_tools_is_pointed_out() {
        // a usual server: nothing to say
        assert_eq!(heavy_tools_notice("github", 40, 30_000, false), None);
        // 263 tools in 369,000 characters (measured: REA's server) is 92k tokens with every request
        let note = heavy_tools_notice("rea", 263, 368_913, false).unwrap();
        assert!(note.contains("\"rea\" adds 263 tools, about 92k tokens, to every request"), "{note}");
        // unless they're looked up when needed
        assert!(heavy_tools_notice("rea", 263, 368_913, true).unwrap().contains("looks up the ones it needs"));
    }

    /// Never answers.
    struct Busy;

    #[async_trait::async_trait]
    impl devcat_harness::Model for Busy {
        fn name(&self) -> String {
            "busy".into()
        }
        async fn step(&self, _: &devcat_harness::llm::Request<'_>, _: &mut (dyn FnMut(devcat_harness::llm::Delta) + Send)) -> devcat_harness::Result<devcat_harness::llm::Reply> {
            std::future::pending().await
        }
    }

    /// An open chat in a new folder with a model that never answers, in `RUNS`.
    async fn open_chat(mut tools: devcat_harness::tools::Registry, busy: bool) -> (Arc<Run>, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("devcat-agent-chat-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let session = Session::create(&dir, dir.to_str().unwrap()).await.unwrap();
        let id = session.id.clone();
        let approver = Arc::new(UiApprover { session_id: id.clone(), ..Default::default() });
        let jobs = Jobs::default();
        devcat_harness::jobs::add(&mut tools, Arc::new(devcat_harness::tools::shell::Local), &jobs);
        let ap = approver.clone();
        jobs.observe(move |shells| ap.send(json!({ "type": "shells", "shells": shells })));
        let agent = Agent::new(Arc::new(Busy), tools, Policy::Ask, approver.clone(), String::new());
        let (inbox, policy) = (agent.inbox.clone(), agent.policy.clone());
        let rules = agent.rules.clone();
        let run = Arc::new(Run {
            id: id.clone(),
            cwd: dir.to_string_lossy().into_owned(),
            provider_id: "p".into(),
            provider_name: "P".into(),
            origin: "desktop".into(),
            owner: "desktop".into(),
            viewed: AtomicBool::new(true),
            log: Mutex::default(),
            since: AtomicU64::new(0),
            cfg: devcat_harness::LlmConfig { protocol: devcat_harness::Protocol::Anthropic, base_url: String::new(), api_key: None, model: "busy".into(), max_tokens: 0, effort: None, thinking_off: false },
            turn: tokio::sync::Mutex::new((agent, session)),
            inbox,
            policy,
            rules,
            rules_use: Use::Off,
            cancel: Mutex::new(Cancel::default()),
            approver,
            busy: AtomicBool::new(busy),
            own_command: AtomicBool::new(false),
            jobs,
            context: Mutex::default(),
            mcp: Mutex::default(),
            ghost: None,
            effort: Mutex::new(None),
            limits: Mutex::new((0, false)),
            remote: None,
            ssh_tools: false,
            restored: Mutex::default(),
            since_review: AtomicU32::new(0),
            review: Mutex::default(),
            model: Mutex::new("busy".into()),
        });
        RUNS.lock().insert(id, run.clone());
        (run, dir)
    }

    #[tokio::test]
    async fn the_mode_of_a_working_chat_changes_at_once() {
        let (run, dir) = open_chat(Default::default(), true).await;
        let (id, policy) = (run.id.clone(), run.policy.clone());
        let queue = async |policy| start_turn(&id, "and this".into(), policy, None, vec![], None, None, None, None, true).await.unwrap().is_none();
        agent_policy(id.clone(), Policy::AutoEdit).await.unwrap();
        assert_eq!(policy.get(), Policy::AutoEdit);
        // a queued message with a stricter mode brings it; one with a looser mode (sent from a phone or a
        // chat app, say) doesn't open up the turn that's running
        assert!(queue(Policy::Plan).await);
        assert_eq!(policy.get(), Policy::Plan);
        let last = || run_of(&id).unwrap().approver.live.lock().events.last().unwrap().clone();
        assert_eq!(last()["policy"], json!("plan"), "the chats are told");
        assert!(queue(Policy::Bypass).await);
        assert_eq!(policy.get(), Policy::Plan);
        assert!(last().get("policy").is_none());
        agent_policy(id.clone(), Policy::Ask).await.unwrap();
        assert!(run_of(&id).unwrap().approver.live.lock().events.iter().all(|e| e.get("policy").is_none()));
        RUNS.lock().remove(&id);
        assert!(agent_policy(id, Policy::Ask).await.is_err(), "the chat is closed");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An answer to a question, a plan or an approval from a phone or a chat app marks the turn as
    /// away, in the mode it has; the window's own doesn't.
    #[tokio::test]
    async fn an_answer_from_a_phone_marks_the_turn() {
        let (run, dir) = open_chat(Default::default(), true).await;
        let (id, ap) = (run.id.clone(), run.approver.clone());
        for policy in [Policy::Ask, Policy::Plan, Policy::Bypass] {
            agent_policy(id.clone(), policy).await.unwrap();
            let _q = ap.wait_for(&ap.questions, "q1");
            agent_answer(id.clone(), "q1".into(), "yes".into()).await.unwrap();
            let _p = ap.wait_for(&ap.planned, "p1");
            agent_plan(id.clone(), "p1".into(), PlanAnswer::Keep { comment: None }).await.unwrap();
            assert_eq!(run.policy.mode(), policy.into(), "the window's own answers");

            let _q = ap.wait_for(&ap.questions, "q2");
            answer_from_away(id.clone(), "q2".into(), "yes".into()).await.unwrap();
            assert_eq!(run.policy.mode(), Mode::away(policy));
            agent_policy(id.clone(), policy).await.unwrap();
            let _p = ap.wait_for(&ap.planned, "p2");
            plan_from_away(id.clone(), "p2".into(), PlanAnswer::Keep { comment: None }).await.unwrap();
            assert_eq!(run.policy.mode(), Mode::away(policy));
            agent_policy(id.clone(), policy).await.unwrap();
            let _a = ap.wait_for(&ap.pending, "a2");
            approve_from_away(id.clone(), "a2".into(), Decision::Allow).await.unwrap();
            assert_eq!(run.policy.mode(), Mode::away(policy));
        }
        RUNS.lock().remove(&run.id);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An action on a reviewed page waits for the computer's window: a phone or a chat app sees that
    /// it does (`waits_at_computer`), whoever else may answer in the chat.
    #[tokio::test]
    async fn an_action_on_a_reviewed_page_is_allowed_at_the_computer() {
        let (run, dir) = open_chat(Default::default(), true).await;
        let req = |tool: &str, id: &str| ApprovalRequest { tool_use_id: id.into(), tool: tool.into(), kind: devcat_harness::approval::Kind::Exec, summary: "x".into(), input: json!({}), confirm: None, warning: None, always: None, rule: None };
        let (act, shell) = (req("review_act", "t1"), req("shell", "t2"));
        let answers = async {
            while run.approver.pending.lock().len() < 2 {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            assert!(waits_at_computer(&run.id, "t1") && !waits_at_computer(&run.id, "t2") && !waits_at_computer("gone", "t1"));
            agent_approve(run.id.clone(), "t1".into(), Decision::Allow).await.unwrap();
            agent_approve(run.id.clone(), "t2".into(), Decision::Allow).await.unwrap();
        };
        let ((a, _), (b, _), ()) = tokio::join!(run.approver.decide(&act), run.approver.decide(&shell), answers);
        assert_eq!((a, b), (Decision::Allow, Decision::Allow));
        assert!(!waits_at_computer(&run.id, "t1"), "answered");
        RUNS.lock().remove(&run.id);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A mode a phone or a chat app sets never stands in for the yes at the computer, whichever way
    /// it comes; the computer's own does.
    #[tokio::test]
    async fn a_mode_from_a_phone_is_marked_as_one() {
        let (run, dir) = open_chat(Default::default(), true).await;
        policy_from_away(&run.id, Policy::Bypass).unwrap();
        assert_eq!(run.policy.mode(), Mode::away(Policy::Bypass));
        agent_policy(run.id.clone(), Policy::Bypass).await.unwrap();
        assert_eq!(run.policy.mode(), Policy::Bypass.into());
        // queued into a turn the computer runs
        send_from_away(run.id.clone(), "press Delete".into(), Policy::Bypass, None, vec![], None, None).await.unwrap();
        assert_eq!(run.policy.mode(), Mode::away(Policy::Bypass));
        RUNS.lock().remove(&run.id);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `!command` runs in the chat's folder, one at a time, and no message can wait for it.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_command_from_the_chat_box_runs_in_the_chats_folder() {
        let (run, dir) = open_chat(devcat_harness::tools::Registry::standard(), false).await;
        let id = run.id.clone();
        assert!(agent_run_command(id.clone(), "  ".into(), None).await.is_err());
        agent_run_command(id.clone(), "echo here > made.txt; cat made.txt; sleep 20".into(), None).await.unwrap();
        let again = agent_run_command(id.clone(), "echo two".into(), None).await.unwrap_err().to_string();
        assert!(again.contains("The agent is working"), "{again}");
        let told = agent_send(id.clone(), "hello".into(), Policy::Ask, None, None, None, None, None, None).await.unwrap_err().to_string();
        assert!(told.contains("Your command is still running"), "{told}");
        // it's on screen while it runs, also for a window that opens the chat now
        let printed = || run.approver.live.lock().events.iter().any(|e| e["type"] == "toolProgress" && e["chunk"] == "here\n");
        for _ in 0..200 {
            if printed() { break }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        assert!(printed(), "{:?}", run.approver.live.lock().events);
        agent_stop(id.clone(), None).await.unwrap();
        for _ in 0..200 {
            if !run.busy.load(Ordering::SeqCst) { break }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        assert!(!run.busy.load(Ordering::SeqCst) && !run.own_command.load(Ordering::SeqCst));
        assert!(dir.join("made.txt").exists());
        let log = serde_json::to_string(run.turn.lock().await.1.events()).unwrap();
        assert!(log.contains("!echo here") && log.contains("Stopped by the user"), "{log}");
        RUNS.lock().remove(&id);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Commands in the background: seen in the chat, stopped alone or with the agent, and gone with it.
    #[cfg(unix)]
    #[tokio::test]
    async fn background_commands_end_with_their_chat() {
        assert!(background("desktop", "desktop"));
        assert!(!background("desktop", SCHEDULE) && !background("phone", "device") && !background("desktop", "integration:x"));
        let (run, dir) = open_chat(devcat_harness::tools::Registry::standard(), false).await;
        let id = run.id.clone();
        let start = async |n: u32| {
            let shell = run.turn.lock().await.0.tools.get("shell").unwrap();
            let out = shell.run(json!({ "command": format!("echo $$ > pid{n}; echo up {n}; sleep 300"), "background": true }), &devcat_harness::tools::ToolCtx::at(&dir)).await;
            assert!(!out.is_error, "{}", out.content);
            std::fs::read_to_string(dir.join(format!("pid{n}"))).unwrap().trim().to_string()
        };
        let alive = |pid: &str| std::process::Command::new("ps").args(["-o", "stat=", "-p", pid]).output().is_ok_and(|o| !o.stdout.is_empty() && !o.stdout.starts_with(b"Z"));
        let running = || run.jobs.running();
        let (one, two) = (start(1).await, start(2).await);
        // (nothing is kept for a chat opened later: it gets the list itself)
        assert!(run.approver.live.lock().events.is_empty() && run.approver.live.lock().seq == 2);
        assert_eq!(agent_shell_output(id.clone(), "job_1".into(), 0).await.unwrap().text, "up 1\n");
        agent_stop(id.clone(), None).await.unwrap();
        assert_eq!(running(), 2, "Stop is for the agent");
        agent_shell_stop(id.clone(), "job_1".into()).await.unwrap();
        assert_eq!((running(), alive(&one), alive(&two)), (1, false, true));
        agent_shell_stop(id.clone(), "job_1".into()).await.unwrap();
        assert_eq!(run.jobs.list().len(), 1, "an ended one is taken off the list");
        agent_stop(id.clone(), Some(true)).await.unwrap();
        assert_eq!((running(), alive(&two)), (0, false));
        let three = start(3).await;
        close(&id).unwrap();
        for _ in 0..100 {
            if !alive(&three) { break }
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        }
        assert!(!alive(&three), "it outlived its chat");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn mentions_bring_files_pictures_and_what_a_rule_keeps_back() {
        use devcat_harness::rules::{Effect, Listed, Rules, Source};
        let (run, dir) = open_chat(devcat_harness::tools::Registry::standard(), false).await;
        for (f, text) in [("README.md", "# Shop"), ("logo.png", "png"), ("key.pem", "hunter2")] {
            std::fs::write(dir.join(f), text).unwrap();
        }
        let keep = Listed { rule: "Read(./key.pem)".into(), effect: Effect::Deny, source: Source::Local };
        run.rules.set(Rules::new([&keep], &dir, None));
        let listed = agent_files(run.id.clone()).await.unwrap().files;
        assert!(listed.contains(&"README.md".to_string()) && !listed.contains(&"key.pem".to_string()), "{listed:?}");
        // (what `mentioned` does after it has read the rule files, which this folder doesn't have)
        let (m, images) = with_mentions(&run, ["README.md", "logo.png", "key.pem", "nobody"].map(String::from).to_vec()).await;
        let told = m.context.join("\n");
        assert!(told.contains("# Shop") && told.contains("@logo.png: it's picture 1") && !told.contains("hunter2") && !told.contains("nobody"), "{told}");
        assert_eq!((images.len(), m.kept_back.len()), (1, 1));
        RUNS.lock().remove(&run.id);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn mentions_on_an_ssh_host_stay_in_its_folder() {
        let dir = std::env::temp_dir().join(format!("devcat-mentions-ssh-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("proj")).unwrap();
        std::fs::write(dir.join("key"), "hunter2").unwrap();
        std::fs::write(dir.join("proj/README.md"), "# Shop").unwrap();
        std::os::unix::fs::symlink("../key", dir.join("proj/link")).unwrap();
        let uri = format!("ssh://{}{}", crate::claude::remote::LOCAL_TEST_HOST, dir.join("proj").canonicalize().unwrap().display());
        let host = Arc::new(crate::agent_ssh::probe(&uri).await.unwrap());
        let (run, chat) = open_chat(devcat_harness::tools::Registry::standard(), false).await;
        RUNS.lock().remove(&run.id);
        let mut run = Arc::into_inner(run).unwrap();
        run.remote = Some(host);
        let names = ["README.md", "../key", "link", "nobody", "@/components/Button", "/components/Button", "/nobody-here", "../nobody"].map(String::from).to_vec();
        let (m, _) = with_mentions(&run, names).await;
        let told = m.context.join("\n");
        assert!(told.contains("# Shop") && !told.contains("hunter2") && !told.contains("nobody") && !told.contains("Button"), "{told}");
        assert_eq!(m.kept_back.len(), 2, "{:?}", m.kept_back);
        let _ = (std::fs::remove_dir_all(dir), std::fs::remove_dir_all(chat));
    }

    #[tokio::test]
    async fn a_refused_message_leaves_what_the_next_one_tells() {
        let (run, dir) = open_chat(devcat_harness::tools::Registry::standard(), true).await;
        *run.restored.lock() = Some("The files were put back.".into());
        let out = run.turn.lock().await.0.tools.get("shell").unwrap().run(json!({ "command": "sleep 300", "background": true }), &devcat_harness::tools::ToolCtx::at(&dir)).await;
        assert!(out.content.contains("job_1"), "{}", out.content);
        // (stopped by the user: the model hasn't heard)
        assert!(run.jobs.stop("job_1").await);
        assert!(run_turn(&run.id, "a job's", Policy::Ask, None, false).await.is_err());
        assert!(run.restored.lock().is_some() && run.jobs.news().is_some(), "the refused message used them up");
        RUNS.lock().remove(&run.id);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn live_events_are_numbered_kept_per_turn_and_show_what_waits() {
        let ap = UiApprover { session_id: "S".into(), ..Default::default() };
        ap.send(json!({ "type": "turnStart", "text": "hi" }));
        ap.send(json!({ "type": "approval", "request": { "toolUseId": "t1", "kind": "exec", "summary": "cargo test" } }));
        assert_eq!(ap.live.lock().seq, 2);
        assert_eq!(ap.live.lock().events.len(), 2);
        // only while the request is still open
        assert_eq!(ap.waiting(), None);
        let (tx, _rx) = oneshot::channel();
        ap.pending.lock().insert("t1".into(), tx);
        assert_eq!(ap.waiting().as_deref(), Some("Run: cargo test"));
        ap.send(json!({ "type": "question", "question": { "toolUseId": "q1", "question": "Which one?" } }));
        let (tx, _rx2) = oneshot::channel();
        ap.questions.lock().insert("q1".into(), tx);
        assert_eq!(ap.waiting().as_deref(), Some("Which one?"));
        ap.send(json!({ "type": "plan", "plan": { "toolUseId": "p1", "plan": "# The plan" } }));
        let plan = ap.wait_for(&ap.planned, "p1");
        assert_eq!(ap.waiting().as_deref(), Some("Start with its plan?"));
        // nobody waits for the answer anymore (the mode settled it): the chat doesn't either
        drop(plan);
        assert!(ap.planned.lock().is_empty());
        assert_eq!(ap.waiting().as_deref(), Some("Which one?"));
        ap.deny_all();
        assert_eq!(ap.waiting(), None);
        // what a call being written says so far doesn't pile up (it comes several times a second)
        for bytes in [10, 20] {
            ap.send(json!({ "type": "toolInput", "id": "t2", "bytes": bytes }));
        }
        ap.send(json!({ "type": "toolInput", "id": "t3", "bytes": 5 }));
        let inputs = |ap: &UiApprover| ap.live.lock().events.iter().filter(|e| e["type"] == "toolInput").map(|e| e["bytes"].clone()).collect::<Vec<_>>();
        assert_eq!(inputs(&ap), [json!(20), json!(5)]);
        ap.send(json!({ "type": "step" }));
        assert!(inputs(&ap).is_empty());
        // nor does a running command's output: one event with its end, gone with the result
        let progress = |ap: &UiApprover| ap.live.lock().events.iter().filter(|e| e["type"] == "toolProgress").map(|e| e["chunk"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        for chunk in ["one\n", "two\n"] {
            ap.send(json!({ "type": "toolProgress", "id": "t2", "chunk": chunk }));
        }
        assert_eq!(progress(&ap), ["one\ntwo\n"]);
        ap.send(json!({ "type": "toolProgress", "id": "t2", "chunk": "é".repeat(5_000) }));
        assert!(progress(&ap)[0].len() <= 4_000);
        ap.send(json!({ "type": "toolResult", "id": "t2", "content": "one", "is_error": false }));
        assert!(progress(&ap).is_empty());
        // a new turn starts a new list; the numbers keep counting
        ap.send(json!({ "type": "turnStart", "text": "again" }));
        let live = ap.live.lock();
        assert_eq!((live.seq, live.events.len()), (13, 1));
    }
}
