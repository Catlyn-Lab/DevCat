//! Commands that go on in the background: a dev server, a watcher, a long build. `shell` with
//! `background` starts one and returns at once ([`BackgroundShell`]); `shell_output` reads what it
//! printed since, and `shell_stop` stops it.
//!
//! They belong to the chat that started them ([`Jobs`]): its calls reach no others, and they're
//! stopped, with everything they started, when it closes ([`Jobs::close`]), when it's dropped and when
//! the program quits ([`stop_all`]). Starting one goes through the same approval, rules, danger floor
//! and sandbox as any `shell` call.
use crate::approval::Kind;
use crate::hooks::Tree;
use crate::message::ToolSpec;
use crate::tools::live::Decoder;
use crate::tools::shell::exit_output;
use crate::tools::{Tool, ToolCtx, ToolOutput, str_arg};
use async_trait::async_trait;
use serde::Serialize;
use serde_json::{Value, json};
use std::any::Any;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::watch;

pub const SHELL_OUTPUT: &str = "shell_output";
pub const SHELL_STOP: &str = "shell_stop";

/// Commands of one chat that run at the same time.
pub const MAX_RUNNING: usize = 8;

/// Ended ones kept, for the model and the user to read what they printed last.
const KEEP_ENDED: usize = 8;

/// Bytes of a command's output kept: the last ones.
const KEEP: usize = 1024 * 1024;

/// How long a start waits for the first lines (or an early end: a wrong command, a port in use).
const FIRST_LINES: Duration = Duration::from_secs(3);

/// A stop asks (SIGTERM, or the host's watchdog) and after this much time kills.
const GRACE: Duration = Duration::from_secs(2);

/// `shell_output` with nothing new waits this long when it isn't told how long, so a model that asks
/// over and over doesn't spend a step on each blink.
const WAIT: u64 = 5;
const MAX_WAIT: u64 = 120;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Running,
    /// By itself, with its exit code (None: killed by a signal, or the connection broke).
    Ended { code: Option<i32> },
    Stopped,
}

/// The end of a command's output, and how much came before it.
#[derive(Default)]
struct Log {
    text: String,
    /// Bytes cut from the start.
    dropped: u64,
}

impl Log {
    fn push(&mut self, s: &str) {
        self.text.push_str(s);
        // (a quarter more between two cuts, so a chatty command doesn't move it every time)
        if self.text.len() > KEEP + KEEP / 4 {
            let mut at = self.text.len() - KEEP;
            while !self.text.is_char_boundary(at) {
                at += 1;
            }
            self.text.drain(..at);
            self.dropped += at as u64;
        }
    }

    fn end(&self) -> u64 {
        self.dropped + self.text.len() as u64
    }

    /// What came after the first `since` bytes, and whether some of that isn't kept anymore.
    fn after(&self, since: u64) -> (&str, bool) {
        let mut at = (since.saturating_sub(self.dropped) as usize).min(self.text.len());
        while !self.text.is_char_boundary(at) {
            at += 1;
        }
        (&self.text[at..], since < self.dropped)
    }
}

struct Inner {
    log: Log,
    state: State,
    ended: Option<u64>,
    /// How far the model has read, and whether it knows how the command ended.
    read: u64,
    told: bool,
}

struct Job {
    id: String,
    command: String,
    started: Instant,
    started_ms: u64,
    inner: Mutex<Inner>,
    /// Goes up with everything it prints and when it ends.
    news: watch::Sender<u64>,
    stop: watch::Sender<bool>,
    /// Kills it when taken: right now, without waiting for the task that watches it.
    tree: Mutex<Option<Tree>>,
}

impl Job {
    fn running(&self) -> bool {
        lock(&self.inner).state == State::Running
    }
    fn kill(&self) {
        drop(lock(&self.tree).take());
    }
}

/// A background command, as the chat shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobInfo {
    pub id: String,
    pub command: String,
    pub started_ms: u64,
    pub ended_ms: Option<u64>,
    #[serde(flatten)]
    pub state: StateInfo,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StateInfo {
    /// `running`, `ended` or `stopped`.
    pub state: &'static str,
    pub code: Option<i32>,
}

/// What a command printed, for the chat.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Printed {
    pub text: String,
    /// Where the next read goes on.
    pub next: u64,
    /// Something before `text` isn't kept.
    pub cut: bool,
}

/// A command that has started.
pub struct Started {
    /// With stdout and stderr piped. When `stdin` is piped, closing it is what stops the command (the
    /// host's end of an SSH connection watches it).
    pub child: tokio::process::Child,
    /// Whether it leads its own process group.
    pub group: bool,
    /// What the output starts with before the command's own (a login script's): dropped up to here.
    pub mark: Option<String>,
    /// What must live as long as the command (a sandbox's files, an SSH password helper).
    pub keep: Box<dyn Any + Send>,
}

/// How a chat's commands start: here, or on its SSH host.
#[async_trait]
pub trait Starter: Send + Sync {
    async fn start(&self, command: &str, ctx: &ToolCtx) -> Result<Started, ToolOutput>;
}

type Observer = Arc<dyn Fn(Vec<JobInfo>) + Send + Sync>;

#[derive(Default)]
struct Chat {
    jobs: Mutex<Vec<Arc<Job>>>,
    count: Mutex<u32>,
    closed: Mutex<bool>,
    observer: Mutex<Option<Observer>>,
}

impl Drop for Chat {
    fn drop(&mut self) {
        lock(&self.jobs).iter().for_each(|j| j.kill());
    }
}

impl Chat {
    fn infos(&self) -> Vec<JobInfo> {
        lock(&self.jobs)
            .iter()
            .map(|j| {
                let i = lock(&j.inner);
                let (state, code) = match i.state {
                    State::Running => ("running", None),
                    State::Ended { code } => ("ended", code),
                    State::Stopped => ("stopped", None),
                };
                JobInfo { id: j.id.clone(), command: j.command.clone(), started_ms: j.started_ms, ended_ms: i.ended, state: StateInfo { state, code } }
            })
            .collect()
    }
    fn changed(&self) {
        let observer = lock(&self.observer).clone();
        if let Some(o) = observer {
            o(self.infos());
        }
    }
}

/// Every chat's, for [`stop_all`].
static CHATS: LazyLock<Mutex<Vec<Weak<Chat>>>> = LazyLock::new(Mutex::default);

/// Kill every background command of the program: it's quitting, and exiting drops nothing.
pub fn stop_all() {
    let chats: Vec<Arc<Chat>> = lock(&CHATS).iter().filter_map(Weak::upgrade).collect();
    for c in chats {
        Jobs(c).close();
    }
}

/// The background commands of one chat.
#[derive(Clone)]
pub struct Jobs(Arc<Chat>);

impl Default for Jobs {
    fn default() -> Self {
        let chat = Arc::new(Chat::default());
        let mut all = lock(&CHATS);
        all.retain(|c| c.strong_count() > 0);
        all.push(Arc::downgrade(&chat));
        Jobs(chat)
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

impl Jobs {
    /// Call `f` with all of them when one starts, ends or is forgotten.
    pub fn observe(&self, f: impl Fn(Vec<JobInfo>) + Send + Sync + 'static) {
        *lock(&self.0.observer) = Some(Arc::new(f));
    }

    pub fn list(&self) -> Vec<JobInfo> {
        self.0.infos()
    }

    pub fn running(&self) -> usize {
        lock(&self.0.jobs).iter().filter(|j| j.running()).count()
    }

    fn get(&self, id: &str) -> Option<Arc<Job>> {
        lock(&self.0.jobs).iter().find(|j| j.id == id).cloned()
    }

    /// Kill them all, now, and start no more: the chat is over.
    pub fn close(&self) {
        *lock(&self.0.closed) = true;
        let jobs = lock(&self.0.jobs).clone();
        for j in &jobs {
            let _ = j.stop.send(true);
            j.kill();
        }
    }

    /// Stop one, with what it started, and wait until it has ended. False: there's none with this id.
    pub async fn stop(&self, id: &str) -> bool {
        let Some(job) = self.get(id) else { return false };
        let mut news = job.news.subscribe();
        let _ = job.stop.send(true);
        let ended = async { while job.running() && news.changed().await.is_ok() {} };
        let _ = tokio::time::timeout(GRACE * 3, ended).await;
        true
    }

    pub async fn stop_running(&self) {
        let ids: Vec<String> = lock(&self.0.jobs).iter().filter(|j| j.running()).map(|j| j.id.clone()).collect();
        futures::future::join_all(ids.iter().map(|id| self.stop(id))).await;
    }

    /// Take an ended one off the list.
    pub fn forget(&self, id: &str) {
        lock(&self.0.jobs).retain(|j| j.id != id || j.running());
        self.0.changed();
    }

    /// What one printed after the first `since` bytes (for the chat: the model's place stays).
    pub fn printed(&self, id: &str, since: u64) -> Option<Printed> {
        let job = self.get(id)?;
        let i = lock(&job.inner);
        let (text, cut) = i.log.after(since);
        Some(Printed { text: text.to_string(), next: i.log.end(), cut })
    }

    /// For the model with the next message: the commands that ended since it last looked.
    pub fn news(&self) -> Option<String> {
        let mut lines = Vec::new();
        for j in lock(&self.0.jobs).iter() {
            let mut i = lock(&j.inner);
            if i.state == State::Running || i.told {
                continue;
            }
            i.told = true;
            let how = match i.state {
                State::Stopped => "was stopped by the user".to_string(),
                State::Ended { code: Some(c) } => format!("ended with exit code {c}"),
                _ => "ended (killed, or its connection broke)".to_string(),
            };
            lines.push(format!("- {} (`{}`) {how}", j.id, j.command.lines().next().unwrap_or("")));
        }
        (!lines.is_empty()).then(|| format!("Background commands that are over since you last looked (`{SHELL_OUTPUT}` still has what they printed):\n{}", lines.join("\n")))
    }

    /// Watch `started` until it ends or is stopped.
    fn add(&self, command: &str, started: Started) -> Result<Arc<Job>, ToolOutput> {
        let Started { mut child, group, mark, keep } = started;
        let tree = Tree::with(&child, group);
        let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
        let mut stdin = child.stdin.take();
        let job = {
            // (dropping `tree` kills it)
            let closed = lock(&self.0.closed);
            let mut jobs = lock(&self.0.jobs);
            if *closed {
                return Err(ToolOutput::err("Not run: the chat is closed."));
            }
            if jobs.iter().filter(|j| j.running()).count() >= MAX_RUNNING {
                return Err(too_many());
            }
            let n = {
                let mut c = lock(&self.0.count);
                *c += 1;
                *c
            };
            let job = Arc::new(Job {
                id: format!("job_{n}"),
                command: command.to_string(),
                started: Instant::now(),
                started_ms: now_ms(),
                inner: Mutex::new(Inner { log: Log::default(), state: State::Running, ended: None, read: 0, told: false }),
                news: watch::Sender::new(0),
                stop: watch::Sender::new(false),
                tree: Mutex::new(Some(tree)),
            });
            jobs.push(job.clone());
            while jobs.len() > MAX_RUNNING + KEEP_ENDED {
                let Some(at) = jobs.iter().position(|j| !j.running()) else { break };
                jobs.remove(at);
            }
            job
        };
        self.0.changed();
        // (weak: the commands don't keep a chat that's gone alive)
        let (chat, watched) = (Arc::downgrade(&self.0), job.clone());
        tokio::spawn(async move {
            let _keep = keep;
            let mut stop = watched.stop.subscribe();
            let ends = async {
                tokio::join!(pour(stdout, &watched, mark), pour(stderr, &watched, None));
                let status = child.wait().await;
                // a child without a group of its own (the local ssh) is reaped now: its number may be
                // another process's before long, so no signal goes to it anymore
                #[cfg(unix)]
                if !group && status.is_ok() {
                    lock(&watched.tree).take().into_iter().for_each(Tree::done);
                }
                status
            };
            tokio::pin!(ends);
            let state = tokio::select! {
                biased;
                _ = async { drop(stop.wait_for(|s| *s).await) } => {
                    match stdin.take() {
                        // the host's end stops it when the connection says no more
                        Some(pipe) => drop(pipe),
                        None => if let Some(t) = lock(&watched.tree).as_ref() { t.ask() },
                    }
                    // (over SSH the host waits as long itself before it kills)
                    let grace = if group { GRACE } else { GRACE * 2 };
                    if tokio::time::timeout(grace, &mut ends).await.is_err() {
                        watched.kill();
                        let _ = tokio::time::timeout(GRACE, &mut ends).await;
                    }
                    State::Stopped
                }
                status = &mut ends => State::Ended { code: status.ok().and_then(|s| s.code()) },
            };
            // what it left running goes with it: it's this chat's
            watched.kill();
            {
                let mut i = lock(&watched.inner);
                i.state = state;
                i.ended = Some(now_ms());
            }
            watched.news.send_modify(|n| *n += 1);
            if let Some(c) = chat.upgrade() {
                c.changed();
            }
        });
        Ok(job)
    }
}

fn too_many() -> ToolOutput {
    ToolOutput::err(format!("Not run: {MAX_RUNNING} background commands of this chat are running already. Stop one with `{SHELL_STOP}` first."))
}

/// Read one of a command's streams into its log.
async fn pour(from: Option<impl AsyncRead + Unpin>, job: &Job, mut mark: Option<String>) {
    let Some(mut from) = from else { return };
    let mut buf = vec![0; 64 * 1024];
    let mut decoder = Decoder::default();
    let mut before = String::new();
    while let Ok(n @ 1..) = from.read(&mut buf).await {
        let mut text = decoder.text(&buf[..n]);
        if let Some(m) = &mark {
            before.push_str(&text);
            let Some(at) = before.find(m.as_str()) else { continue };
            text = before.split_off(at + m.len());
            mark = None;
        }
        if text.is_empty() {
            continue;
        }
        lock(&job.inner).log.push(&text);
        job.news.send_modify(|n| *n += 1);
    }
}

/// How it's doing, for the model.
fn status(job: &Job, i: &Inner) -> String {
    let secs = job.started.elapsed().as_secs();
    match i.state {
        State::Running => format!("{} is running, for {secs} s so far", job.id),
        State::Stopped => format!("{} was stopped", job.id),
        State::Ended { code: Some(c) } => format!("{} has ended with exit code {c}", job.id),
        State::Ended { code: None } => format!("{} has ended (killed, or its connection broke)", job.id),
    }
}

/// `shell` that can also start a command in the background.
pub struct BackgroundShell {
    /// The chat's own `shell`, for commands that end.
    pub shell: Arc<dyn Tool>,
    pub starter: Arc<dyn Starter>,
    pub jobs: Jobs,
}

fn in_background(input: &Value) -> bool {
    // (some models write "true")
    let on = |k: &str| input.get(k).is_some_and(|v| v == true || v == "true");
    on("background") || on("run_in_background")
}

#[async_trait]
impl Tool for BackgroundShell {
    fn spec(&self) -> ToolSpec {
        let mut s = self.shell.spec();
        s.description = s.description.replace("don't start editors, pagers or servers that never exit.", "don't start editors or pagers.");
        s.description.push_str(&format!(
            " For what keeps running or takes minutes (a dev server, a watcher, a long build), set `background`: it returns after a few seconds with an id and the first lines while the command goes on; read more with `{SHELL_OUTPUT}`, and stop it with `{SHELL_STOP}` when you no longer need it. It's stopped with everything it started when this chat closes. Don't use `&` or `nohup` for that."
        ));
        s.input_schema["properties"]["background"] = json!({ "type": "boolean", "description": "Keep it running and return at once. No time limit." });
        s
    }
    fn kind(&self, input: &Value, ctx: &ToolCtx) -> Kind {
        self.shell.kind(input, ctx)
    }
    fn summary(&self, input: &Value) -> String {
        self.shell.summary(input)
    }
    fn timeout(&self, input: &Value) -> Duration {
        if in_background(input) { Duration::from_secs(60) } else { self.shell.timeout(input) }
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput {
        if !in_background(&input) {
            return self.shell.run(input, ctx).await;
        }
        let command = match str_arg(&input, "command") {
            Ok(c) => c,
            Err(e) => return e,
        };
        if self.jobs.running() >= MAX_RUNNING {
            return too_many();
        }
        let job = match self.starter.start(command, ctx).await {
            Ok(s) => match self.jobs.add(command, s) {
                Ok(j) => j,
                Err(e) => return e,
            },
            Err(e) => return e,
        };
        settle(&job, 0, FIRST_LINES, true).await;
        let mut i = lock(&job.inner);
        let text = i.log.text.trim_end().to_string();
        i.read = i.log.end();
        match i.state {
            // over already: an ordinary result
            State::Ended { code } => {
                i.told = true;
                let out = exit_output(text, code);
                ToolOutput { content: format!("{}\n(It ended right away, so nothing runs in the background.)", out.content), ..out }
            }
            _ => ToolOutput::ok(format!(
                "Started in the background as {}. Read what it prints with `{SHELL_OUTPUT}`, stop it with `{SHELL_STOP}`. So far:\n{}",
                job.id,
                if text.is_empty() { "(nothing yet)" } else { &text }
            )),
        }
    }
}

/// Wait up to `limit` for something after the first `since` bytes, or for the end. `all`: also for the
/// lines right after the first, until it's quiet for a moment.
async fn settle(job: &Job, since: u64, limit: Duration, all: bool) {
    let mut news = job.news.subscribe();
    let wait = async {
        loop {
            news.borrow_and_update();
            let (fresh, running) = {
                let i = lock(&job.inner);
                (i.log.end() > since, i.state == State::Running)
            };
            if !running {
                return;
            }
            let quiet = Duration::from_millis(if all { 800 } else { 300 });
            if fresh {
                if tokio::time::timeout(quiet, news.changed()).await.is_err() {
                    return;
                }
            } else if news.changed().await.is_err() {
                return;
            }
        }
    };
    let _ = tokio::time::timeout(limit, wait).await;
}

fn id_schema() -> Value {
    json!({ "type": "string", "description": "The id `shell` gave, such as job_1." })
}

fn unknown(jobs: &Jobs, id: &str) -> ToolOutput {
    let have: Vec<String> = jobs.list().iter().map(|j| format!("{} (`{}`, {})", j.id, j.command.lines().next().unwrap_or(""), j.state.state)).collect();
    let have = if have.is_empty() { "This chat has none now: they stop when it closes.".into() } else { format!("This chat has: {}.", have.join(", ")) };
    ToolOutput::err(format!("No background command `{id}`. {have}"))
}

/// `shell_output`: what a background command printed since the last look.
pub struct ShellOutput(pub Jobs);

#[async_trait]
impl Tool for ShellOutput {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: SHELL_OUTPUT.into(),
            description: format!("What a command you started with `shell` in the background printed since you last read it, and whether it still runs. With nothing new it waits a few seconds for something; `wait_secs` waits longer (at most {MAX_WAIT}), which is better than asking over and over."),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": id_schema(),
                    "since": { "type": "integer", "minimum": 0, "description": "Read from this byte of the output instead (0: all that's kept, the last 1 MB)." },
                    "wait_secs": { "type": "integer", "minimum": 0, "maximum": MAX_WAIT }
                },
                "required": ["id"]
            }),
        }
    }
    fn kind(&self, _: &Value, _: &ToolCtx) -> Kind {
        Kind::Read
    }
    fn summary(&self, input: &Value) -> String {
        input.get("id").and_then(Value::as_str).unwrap_or("?").to_string()
    }
    fn timeout(&self, input: &Value) -> Duration {
        Duration::from_secs(wait_of(input) + 10)
    }
    async fn run(&self, input: Value, _: &ToolCtx) -> ToolOutput {
        let id = match str_arg(&input, "id") {
            Ok(i) => i,
            Err(e) => return e,
        };
        let Some(job) = self.0.get(id) else { return unknown(&self.0, id) };
        let since = input.get("since").and_then(Value::as_u64);
        let from = since.unwrap_or(lock(&job.inner).read);
        settle(&job, from, Duration::from_secs(wait_of(&input)), false).await;
        let mut i = lock(&job.inner);
        let (text, cut) = i.log.after(from);
        let text = format!("{}{}", if cut { "[… the start isn't kept …]\n" } else { "" }, text.trim_end());
        let out = format!("{} (output up to byte {}).\n{}", status(&job, &i), i.log.end(), if text.is_empty() { "(nothing new)" } else { &text });
        i.read = i.log.end();
        i.told |= i.state != State::Running;
        ToolOutput::ok(out)
    }
}

fn wait_of(input: &Value) -> u64 {
    input.get("wait_secs").and_then(Value::as_u64).unwrap_or(WAIT).min(MAX_WAIT)
}

/// `shell_stop`: stop a background command, with everything it started.
pub struct ShellStop(pub Jobs);

#[async_trait]
impl Tool for ShellStop {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: SHELL_STOP.into(),
            description: "Stop a command you started with `shell` in the background, with everything it started. The result has what it printed since you last read it.".into(),
            input_schema: json!({ "type": "object", "properties": { "id": id_schema() }, "required": ["id"] }),
        }
    }
    fn kind(&self, _: &Value, _: &ToolCtx) -> Kind {
        // only what this chat started itself
        Kind::Read
    }
    fn summary(&self, input: &Value) -> String {
        input.get("id").and_then(Value::as_str).unwrap_or("?").to_string()
    }
    fn timeout(&self, _: &Value) -> Duration {
        GRACE * 5
    }
    async fn run(&self, input: Value, _: &ToolCtx) -> ToolOutput {
        let id = match str_arg(&input, "id") {
            Ok(i) => i,
            Err(e) => return e,
        };
        let Some(job) = self.0.get(id) else { return unknown(&self.0, id) };
        self.0.stop(id).await;
        let mut i = lock(&job.inner);
        let (text, _) = i.log.after(i.read);
        let text = text.trim_end();
        let out = format!("{}.{}", status(&job, &i), if text.is_empty() { String::new() } else { format!(" What it printed since you last read it:\n{text}") });
        i.read = i.log.end();
        i.told = true;
        ToolOutput::ok(out)
    }
}

/// Give a chat's tools background commands: its `shell` can start them with `starter`.
pub fn add(tools: &mut crate::tools::Registry, starter: Arc<dyn Starter>, jobs: &Jobs) {
    let Some(shell) = tools.get("shell") else { return };
    tools.replace(Arc::new(BackgroundShell { shell, starter, jobs: jobs.clone() }));
    tools.add(ShellOutput(jobs.clone()));
    tools.add(ShellStop(jobs.clone()));
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::tools::shell::Local;
    use crate::tools::{Registry, Shell};

    fn here() -> (Jobs, Registry, ToolCtx, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("devcat-jobs-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (jobs, mut tools) = (Jobs::default(), Registry::default());
        tools.add(Shell);
        add(&mut tools, Arc::new(Local), &jobs);
        (jobs, tools, ToolCtx::at(&dir), dir)
    }
    async fn call(t: &Registry, ctx: &ToolCtx, name: &str, input: Value) -> ToolOutput {
        t.get(name).unwrap().run(input, ctx).await
    }
    fn alive(pid: &str) -> bool {
        std::process::Command::new("ps").args(["-o", "stat=", "-p", pid.trim()]).output().is_ok_and(|o| o.stdout.iter().any(|b| b.is_ascii_alphabetic()) && !o.stdout.starts_with(b"Z"))
    }
    async fn gone(pid: &str) -> bool {
        for _ in 0..100 {
            if !alive(pid) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        false
    }

    /// As the SSH starter does it: a child without a process group of its own.
    struct Alone(Arc<Mutex<u32>>);

    #[async_trait]
    impl Starter for Alone {
        async fn start(&self, _: &str, _: &ToolCtx) -> Result<Started, ToolOutput> {
            let mut cmd = tokio::process::Command::new("sh");
            cmd.args(["-c", "echo up"]).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
            let child = cmd.spawn().map_err(|e| ToolOutput::err(e.to_string()))?;
            *lock(&self.0) = child.id().unwrap();
            Ok(Started { child, group: false, mark: None, keep: Box::new(()) })
        }
    }

    #[tokio::test]
    async fn a_child_without_a_group_is_not_signalled_once_it_is_reaped() {
        let pid: Arc<Mutex<u32>> = Arc::default();
        let jobs = Jobs::default();
        let job = jobs.add("x", Alone(pid.clone()).start("x", &ToolCtx::at(".")).await.unwrap()).unwrap();
        for _ in 0..100 {
            if !job.running() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        assert!(!job.running());
        jobs.close();
        let pid = *lock(&pid) as i32;
        assert!(!crate::hooks::SIGNALED.lock().unwrap().contains(&pid), "{pid} was signalled after it was reaped");
    }

    #[tokio::test]
    async fn a_command_goes_on_while_its_output_is_read_and_stops_with_what_it_started() {
        let (jobs, t, ctx, dir) = here();
        let seen: Arc<Mutex<Vec<usize>>> = Arc::default();
        let s = seen.clone();
        jobs.observe(move |l| lock(&s).push(l.iter().filter(|j| j.state.state == "running").count()));
        let out = call(&t, &ctx, "shell", json!({ "command": "sleep 300 & echo $! > child.pid; echo ready; while [ ! -f go ]; do sleep 0.05; done; echo more; wait", "background": true })).await;
        assert!(!out.is_error && out.content.starts_with("Started in the background as job_1.") && out.content.ends_with("ready"), "{}", out.content);
        // an ordinary command meanwhile
        assert_eq!(call(&t, &ctx, "shell", json!({ "command": "touch go; echo ok" })).await.content, "ok");
        let more = call(&t, &ctx, SHELL_OUTPUT, json!({ "id": "job_1", "wait_secs": 10 })).await.content;
        assert!(more.starts_with("job_1 is running, for ") && more.ends_with(").\nmore"), "only what's new: {more}");
        let all = call(&t, &ctx, SHELL_OUTPUT, json!({ "id": "job_1", "since": 0 })).await.content;
        assert!(all.ends_with("ready\nmore"), "{all}");
        let none = call(&t, &ctx, SHELL_OUTPUT, json!({ "id": "job_1", "wait_secs": 0 })).await.content;
        assert!(none.ends_with("(nothing new)"), "{none}");
        let child = std::fs::read_to_string(dir.join("child.pid")).unwrap();
        assert!(alive(&child));
        let stopped = call(&t, &ctx, SHELL_STOP, json!({ "id": "job_1" })).await;
        assert_eq!(stopped.content, "job_1 was stopped.");
        assert!(gone(&child).await, "what it started runs on");
        assert_eq!(jobs.news(), None, "the model stopped it itself");
        assert_eq!(*lock(&seen), [1, 0]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn one_that_ends_right_away_is_an_ordinary_result() {
        let (jobs, t, ctx, dir) = here();
        let out = call(&t, &ctx, "shell", json!({ "command": "echo 'port in use' >&2; exit 4", "background": true })).await;
        assert!(out.is_error && out.content.starts_with("port in use\n(exit code 4)"), "{}", out.content);
        assert_eq!((jobs.running(), jobs.news()), (0, None));
        let other = call(&t, &ctx, SHELL_OUTPUT, json!({ "id": "job_9" })).await;
        assert!(other.is_error && other.content.contains("This chat has: job_1"), "{}", other.content);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn the_model_hears_of_one_that_ended_by_itself_once() {
        let (jobs, t, ctx, dir) = here();
        call(&t, &ctx, "shell", json!({ "command": "echo up; while [ ! -f go ]; do sleep 0.05; done; exit 7", "background": true })).await;
        assert_eq!(jobs.news(), None);
        std::fs::write(dir.join("go"), "").unwrap();
        for _ in 0..100 {
            if jobs.running() == 0 { break }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        assert!(jobs.news().unwrap().contains("- job_1 (`echo up; while [ ! -f go ]; do sleep 0.05; done; exit 7`) ended with exit code 7"));
        assert_eq!(jobs.news(), None);
        assert_eq!(jobs.list()[0].state, StateInfo { state: "ended", code: Some(7) });
        jobs.forget("job_1");
        assert!(jobs.list().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The chat closes, or is dropped: nothing of its commands stays, also one that ignores SIGTERM,
    /// and none starts after.
    #[tokio::test]
    async fn closing_the_chat_kills_its_commands_at_once() {
        for dropped in [false, true] {
            let (jobs, t, ctx, dir) = here();
            for n in 1..=2 {
                call(&t, &ctx, "shell", json!({ "command": format!("trap '' TERM; sleep 300 & echo $! $$ > pids{n}; echo up; wait; sleep 300"), "background": true })).await;
            }
            let pids: Vec<String> = [1, 2].iter().flat_map(|n| std::fs::read_to_string(dir.join(format!("pids{n}"))).unwrap().split_whitespace().map(String::from).collect::<Vec<_>>()).collect();
            assert_eq!(pids.iter().filter(|p| alive(p)).count(), 4);
            if dropped {
                drop((jobs, t));
            } else {
                jobs.close();
                let late = call(&t, &ctx, "shell", json!({ "command": "echo $$ > late; sleep 300", "background": true })).await;
                assert!(late.is_error && late.content.contains("the chat is closed"), "{}", late.content);
            }
            for p in &pids {
                assert!(gone(p).await, "{p} runs on (dropped: {dropped})");
            }
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[tokio::test]
    async fn only_so_many_at_a_time_and_a_stubborn_one_is_killed() {
        let (jobs, t, ctx, dir) = here();
        for _ in 0..MAX_RUNNING {
            let out = call(&t, &ctx, "shell", json!({ "command": "trap '' TERM; echo up; while :; do sleep 0.1; done", "background": true })).await;
            assert!(!out.is_error, "{}", out.content);
        }
        let more = call(&t, &ctx, "shell", json!({ "command": "echo no", "background": true })).await;
        assert!(more.is_error && more.content.contains("running already"), "{}", more.content);
        let began = Instant::now();
        jobs.stop_running().await;
        assert_eq!(jobs.running(), 0);
        assert!(began.elapsed() < GRACE * 3, "side by side");
        assert!(jobs.news().unwrap().contains("was stopped by the user"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_log_keeps_the_end() {
        let mut l = Log::default();
        for n in 0..40_000 {
            l.push(&format!("línea {n:>40}\n"));
        }
        assert!(l.text.len() <= KEEP + KEEP / 4 && l.text.len() >= KEEP - 60);
        let total = l.end();
        assert_eq!(l.after(total), ("", false));
        assert!(l.after(0).1, "the start is gone");
        assert!(l.after(total - 48).0.trim_start().ends_with("39999\n"));
    }
}
