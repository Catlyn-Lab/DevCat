//! Hermes Agent (`hermes`) as the room agent (`rooms_agent.rs`), locked to the room's tools.
//!
//! Room text comes from other people, and Hermes normally has a shell, files, a browser and more. A
//! run is built so none of that exists for it, and what was found by running the real Hermes 1.0.8
//! decides how:
//!
//! - **Its own home** (`HERMES_HOME`), made for the run and deleted after it: DevCat's `config.yaml`
//!   (`config`) with one MCP server, `devcat mcp --room <id>`, only that server's toolset (`-t
//!   mcp-devcat`), and every built-in toolset off. The user's config, skills, plugins, hooks, memory
//!   and `SOUL.md` stay out; of `~/.hermes` it gets the login (`auth.json`), the chosen provider's key
//!   and, where the connection names no provider, the `model` section (`rooms_hermes_model.rs`).
//! - **`${NAME}` in `config.yaml`** is replaced by the variable's value, a key too, in any text of it; the
//!   system prompt there names the room and its members. `literal` breaks each `$`.
//! - **No tool search**: Hermes hides MCP tools behind `tool_search` / `tool_call` by default.
//! - **`@file:`, `@url:`, `@diff`… in the prompt** are filled in by Hermes itself, without any tool (a
//!   member's `@url:` would make this computer fetch it): `inert` breaks them.
//! - **The gateway**: `hermes chat` starts a background `hermes gateway` that does the work and stays
//!   on after it. So DevCat starts that gateway first, in a process group of its own, and ends the
//!   group and what it started: nothing is left after an answer, Stop or the time limit
//!   (`Running::end`).
//! - **No installs** (`HERMES_DISABLE_LAZY_INSTALLS`): in a new home, an installed Hermes builds a Python
//!   environment (hundreds of MB) and has a detached process download its default plugins. The run
//!   uses the environment the user's Hermes already has, through a link (`installs`).
//!
//! Hermes updates itself often, so what one version was seen to do isn't enough: `check` runs the
//! installed Hermes once per version, built the same way, against a model DevCat plays itself. It
//! must offer exactly the room's tools, a call to its shell or file tools must do nothing, and no
//! variable's value may reach the model; else DevCat doesn't run it in rooms. The version is read
//! again right before the room's text is given to it.
use crate::ai::HermesSettings;
use crate::error::{AppError, AppResult};
use crate::rooms_hermes_model::{Setup, is_secret, setup};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
use tokio::time::Instant;

/// How Hermes names itself over MCP (`mcp_server::client_name`): its label goes on what it writes.
pub const CLIENT: &str = "hermes-agent";
/// Tool calls and answers in one run.
const MAX_TURNS: u32 = 30;
/// How long its gateway may take to start (a first start on a busy computer takes a while).
const START_TIMEOUT: Duration = Duration::from_secs(90);
/// How long the check of a Hermes version may take.
const CHECK_TIMEOUT: Duration = Duration::from_secs(120);
/// Between asking a stopped run to end and killing it: Hermes may be saving a renewed login.
#[cfg(unix)]
const STOP_GRACE: Duration = Duration::from_secs(2);
/// How long its version may take.
const VERSION_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a process that ended may leave its output open (in one it started).
const DRAIN: Duration = Duration::from_secs(5);
/// The most of its output kept.
const MAX_OUTPUT: usize = 256 * 1024;
/// The start of a run's folder name, in the temporary folder.
const HOME_PREFIX: &str = "devcat-hermes-";
/// The file in it that a run keeps locked.
const LOCK: &str = "devcat.lock";
/// A variable of the check's Hermes that must not reach the model.
const CANARY: &str = "DEVCAT_CHECK_CANARY";
/// The start of the check's system prompt.
const CHECK_SYSTEM: &str = "You check this setup.";

/// Hermes's built-in toolsets, off by name as well (`-t` already leaves them out).
const BUILT_IN: &[&str] = &[
    "web", "search", "x_search", "vision", "video", "image_gen", "video_gen", "computer_use", "terminal", "skills", "browser", "cronjob", "file", "tts", "todo", "memory", "context_engine", "session_search", "connections", "project",
    "bot_room", "desktop_ui", "onboarding", "catalog", "clarify", "code_execution", "delegation", "kanban", "discord", "discord_admin", "debugging", "safe", "coding",
];

/// One run of Hermes in a room.
pub struct Job {
    pub program: PathBuf,
    /// The connection's variables and key.
    pub env: Vec<(String, String)>,
    pub settings: HermesSettings,
    /// `mcp_sync::room_config`.
    pub mcp: Value,
    /// The room's tools, by their own names.
    pub tools: Vec<String>,
    pub system: String,
    pub prompt: String,
    pub timeout: Duration,
}

/// Runs `job` and returns Hermes's answer. The installed version is checked first (`check`).
pub async fn run(job: &Job, cancelled: impl Fn() -> bool) -> AppResult<String> {
    if cfg!(not(unix)) {
        return Err(AppError::msg("Hermes Agent can answer in rooms on macOS and Linux only: choose another AI connection in Room settings."));
    }
    let user = user_home(&job.env);
    let setup = setup(&job.settings, &user, &job.env)?;
    // again if Hermes updated itself meanwhile
    for _ in 0..3 {
        let Some(version) = check(job, &cancelled).await? else { continue };
        let mut run = Running::start(job, &user, &setup).await?;
        let out = run.answer(job, Some(&version), &cancelled).await;
        run.end().await;
        if let Some(t) = out? {
            return Ok(restore(t.trim()));
        }
    }
    Err(AppError::msg("Hermes is being updated: ask again in a few minutes."))
}

/// Deletes what runs left behind when DevCat was killed. At DevCat's start.
pub fn init() {
    std::thread::spawn(|| std::fs::canonicalize(std::env::temp_dir()).map(|base| clear_old(&base)));
}

// ------------------------------------------------------------------ what it gets

/// The user's Hermes folder: the connection's `HERMES_HOME`, else `~/.hermes`.
fn user_home(env: &[(String, String)]) -> PathBuf {
    env.iter()
        .find(|(k, v)| k == "HERMES_HOME" && !v.trim().is_empty())
        .map(|(_, v)| PathBuf::from(v.trim()))
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".hermes"))
}

/// Where the installed Hermes keeps its Python environments: in the user's folder (for a profile, the
/// folder its profiles are in), else in `~/.hermes`. None: it was installed another way (pip, Homebrew).
fn installs(user: &Path) -> Option<PathBuf> {
    let profile_of = user.parent().filter(|p| p.ends_with("profiles")).and_then(Path::parent);
    let home = dirs::home_dir().map(|h| h.join(".hermes"));
    [Some(user), profile_of, home.as_deref()].into_iter().flatten().map(|d| d.join("installs")).find(|d| d.is_dir())
}

/// Everything in the environment of a run: nothing is inherited beyond this list.
fn child_env(home: &Path, user: &Path, keys: &[(String, String)], connection: &[(String, String)]) -> Vec<(String, String)> {
    const KEEP: &[&str] = &["USER", "LOGNAME", "LANG", "LC_ALL", "LC_CTYPE", "TZ", "SSL_CERT_FILE", "SSL_CERT_DIR", "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY", "http_proxy", "https_proxy", "all_proxy", "no_proxy"];
    let mut env: Vec<(String, String)> = KEEP.iter().filter_map(|k| Some((k.to_string(), std::env::var(k).ok()?))).collect();
    // Hermes's switches (`HERMES_YOLO_MODE`…) and the folders are DevCat's alone here, and of the keys only
    // the chosen provider's go
    env.extend(connection.iter().filter(|(k, _)| !k.starts_with("HERMES_") && k != "HOME" && k != "PATH" && k != "TMPDIR" && !is_secret(k)).cloned());
    env.extend(keys.iter().cloned());
    let path = |p: PathBuf| p.to_string_lossy().into_owned();
    env.extend([
        ("HOME".into(), path(home.to_path_buf())),
        ("HERMES_HOME".into(), path(home.to_path_buf())),
        ("TMPDIR".into(), path(home.join("tmp"))),
        ("HERMES_DISABLE_LAZY_INSTALLS".into(), "1".into()),
        // a renewed Nous Portal login is saved where the user's own Hermes looks for it
        ("HERMES_SHARED_AUTH_DIR".into(), path(user.join("shared"))),
    ]);
    env
}

/// The run's whole `config.yaml` (JSON is YAML). The system prompt is the only text in it that other
/// people have a part in.
fn config(job: &Job, model: &Value) -> AppResult<Value> {
    let server = &job.mcp["mcpServers"][crate::mcp_sync::NAME];
    // `devcat mcp` finds the open DevCat from the user's own home, not from Hermes's
    let env: serde_json::Map<String, Value> = ["HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_RUNTIME_DIR"].iter().filter_map(|k| Some((k.to_string(), json!(std::env::var(k).ok()?)))).collect();
    // these can't be written another way, and Hermes would change them
    if json!([server, env, job.tools]).to_string().contains("${") {
        return Err(AppError::msg("Hermes can't run in rooms from a folder with \"${\" in its name."));
    }
    let mut model = model.clone();
    // not Codex's own program, which has its own tools
    model["openai_runtime"] = json!("auto");
    Ok(json!({
        "model": model,
        "mcp_servers": { crate::mcp_sync::NAME: {
            "command": server["command"], "args": server["args"], "env": env, "timeout": 180,
            "tools": { "include": job.tools, "resources": false, "prompts": false },
            "sampling": { "enabled": false }, "elicitation": { "enabled": false },
        } },
        "platform_toolsets": { "cli": [toolset()] },
        "tools": { "tool_search": { "enabled": "off" } },
        "agent": {
            "system_prompt": literal(&job.system),
            "max_turns": MAX_TURNS,
            "run_budget_seconds": job.timeout.as_secs(),
            "disabled_toolsets": BUILT_IN,
            "bot_mode_protocol": false, "environment_probe": false, "coding_context": "off",
            "auto_recovery_cycles": 0, "offline_wait_minutes": 0,
        },
        "gateway": { "unmanaged_idle_exit_seconds": 5 },
        "memory": { "memory_enabled": false, "user_profile_enabled": false },
        "auxiliary": { "background_review": { "enabled": false } },
        "telemetry": { "shared_metrics": { "enabled": false } },
        "plugins": { "enabled": [], "auto_update_check_hours": 0 },
        "updates": { "check": false },
        "security": { "allow_lazy_installs": false },
        "hooks": {},
    }))
}

/// The toolset Hermes makes of DevCat's MCP server.
fn toolset() -> String {
    format!("mcp-{}", crate::mcp_sync::NAME)
}

/// `hermes chat …`: the connection's model and provider, one answer, only the room's toolset, no
/// rule files, and the prompt on stdin (it's long, and arguments show in the process list).
fn chat_args(settings: &HermesSettings) -> Vec<String> {
    let mut a = settings.args();
    a.extend(["-Q", "--oneshot", "--ignore-rules", "-t"].map(String::from));
    a.push(toolset());
    a.extend(["--query-file", "-"].map(String::from));
    a
}

/// Breaks Hermes's references (`@file:x`, `@url:x`, `@diff`…) with an invisible character: it would
/// put what they point to in the prompt. Mentions (`@arif-agent`) stay as they are, since the agent
/// uses them; `restore` takes the character out of its answer.
fn inert(text: &str) -> String {
    static REF: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"@(diff\b|staged\b|[A-Za-z][\w-]*:)").expect("a valid pattern"));
    REF.replace_all(text, "@\u{2060}$1").into_owned()
}

/// Breaks what Hermes replaces in its config (`${NAME}`, `${env:NAME}`, and any other form with a `$`), in
/// the same way. Characters that its config reader refuses or takes as a line break (a member's name
/// may hold one) become spaces: with them it can't read its config at all.
fn literal(text: &str) -> String {
    let odd = |c: char| (c.is_control() && c != '\n') || matches!(c, '\u{2028}' | '\u{2029}' | '\u{fffe}' | '\u{ffff}');
    text.replace(odd, " ").replace('$', "$\u{2060}")
}

fn restore(text: &str) -> String {
    text.replace("@\u{2060}", "@").replace("$\u{2060}", "$")
}

// ------------------------------------------------------------------ the processes

/// A run's processes and folder. Dropped before `end` (its room's task went away), it still kills them.
struct Running {
    home: PathBuf,
    /// Says that the folder is in use (`clear_old`).
    _lock: std::fs::File,
    env: Vec<(String, String)>,
    program: PathBuf,
    gateway: tokio::process::Child,
    /// The gateway's pid: the process group of all of it.
    group: u32,
    /// Ends the group if DevCat itself goes away.
    #[cfg(unix)]
    watch: Option<tokio::process::Child>,
    ended: bool,
}

impl Running {
    /// Makes the run's folder and starts its gateway, ready to answer.
    async fn start(job: &Job, user: &Path, setup: &Setup) -> AppResult<Running> {
        let (home, lock) = make_home(user, installs(&user_home(&job.env)), &config(job, &setup.model)?)?;
        let env = child_env(&home, user, &setup.keys, &job.env);
        let out = std::fs::File::create(home.join("gateway.out"))?;
        let mut cmd = command(&job.program, &env, &home).await;
        // what `hermes chat --oneshot` would start by itself: sessions only, no chat apps and no cron
        cmd.args(["gateway", "run", "--quiet", "--idle-exit", "--sessions-only"]).stdin(Stdio::null()).stderr(out.try_clone()?).stdout(out);
        #[cfg(unix)]
        cmd.process_group(0);
        let gateway = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&home);
                return Err(AppError::msg(format!("Couldn't start Hermes: {e}")));
            }
        };
        let group = gateway.id().unwrap_or_default();
        Ok(Running {
            #[cfg(unix)]
            watch: crate::claude::runner::watchdog(group).map_err(|e| eprintln!("rooms: no watchdog for Hermes {group}: {e}")).ok(),
            home,
            _lock: lock,
            env,
            program: job.program.clone(),
            gateway,
            group,
            ended: false,
        })
    }

    /// The answer to `job`. None: Hermes isn't the `checked` version any more, and got nothing.
    async fn answer(&mut self, job: &Job, checked: Option<&str>, cancelled: &impl Fn() -> bool) -> AppResult<Option<String>> {
        let deadline = Instant::now() + job.timeout;
        let ready_by = Instant::now() + START_TIMEOUT.min(job.timeout);
        while !self.ready() {
            stop_or_late(cancelled, deadline)?;
            if let Some(s) = self.gateway.try_wait()? {
                return Err(AppError::msg(format!("Hermes couldn't start ({s}): {}", tail(&std::fs::read_to_string(self.home.join("gateway.out")).unwrap_or_default()))));
            }
            if Instant::now() >= ready_by {
                return Err(AppError::msg("Hermes didn't start in time"));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if let Some(v) = checked
            && version(job, cancelled).await? != v
        {
            return Ok(None);
        }
        let mut cmd = command(&self.program, &self.env, &self.home).await;
        cmd.args(chat_args(&job.settings)).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(unix)]
        cmd.process_group(self.group as i32);
        let chat = cmd.spawn().map_err(|e| AppError::msg(format!("Couldn't start Hermes: {e}")))?;
        let o = output(chat, inert(&job.prompt), cancelled, deadline).await?;
        if !o.ok {
            // Hermes explains most failures on stdout (the provider's error, the step limit)
            let why = if o.out.trim().is_empty() { o.err } else { o.out };
            return Err(AppError::msg(format!("Hermes stopped with an error: {}", tail(&why))));
        }
        Ok(Some(o.out))
    }

    /// Its gateway says it's running.
    fn ready(&self) -> bool {
        let state = std::fs::read(self.home.join("gateway_state.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        state.is_some_and(|s| s["gateway_state"] == "running")
    }

    /// Ends every process of the run, then deletes its folder.
    async fn end(&mut self) {
        self.ended = true;
        #[cfg(unix)]
        {
            // found while their parents are still there: the room's MCP process has a group of its own
            let group = self.group;
            let _ = tokio::task::spawn_blocking(move || {
                use crate::claude::procs::{end, of_group};
                end(&of_group(group), STOP_GRACE);
            })
            .await;
            signal(self.group, libc::SIGKILL);
            let _ = self.gateway.wait().await;
            self.end_other();
            if let Some(mut w) = self.watch.take() {
                // a line: the run ended here, it leaves
                if let Some(mut i) = w.stdin.take() {
                    let _ = i.write_all(b"\n").await;
                }
                let _ = w.wait().await;
            }
        }
        let home = self.home.clone();
        // the room's MCP process leaves once its gateway is gone, and may still write a moment
        for _ in 0..10 {
            let h = home.clone();
            if tokio::task::spawn_blocking(move || std::fs::remove_dir_all(h)).await.is_ok_and(|r| r.is_ok()) || !home.exists() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        eprintln!("rooms: couldn't delete {}", home.display());
    }

    /// A gateway `hermes chat` started itself (ours had ended early): it left its pid in the run's folder.
    #[cfg(unix)]
    fn end_other(&self) {
        let pid = std::fs::read(self.home.join("gateway.pid")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| v["pid"].as_i64());
        let Some(pid) = pid.and_then(|p| i32::try_from(p).ok()).filter(|p| *p > 1 && *p as u32 != self.group) else { return };
        // SAFETY: only asks for ids.
        let (theirs, ours) = unsafe { (libc::getpgid(pid), libc::getpgrp()) };
        if theirs > 1 && theirs != ours {
            signal(theirs as u32, libc::SIGKILL);
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if !self.ended {
            #[cfg(unix)]
            {
                let all = crate::claude::procs::of_group(self.group);
                signal(self.group, libc::SIGKILL);
                crate::claude::procs::end(&all, Duration::ZERO);
                self.end_other();
            }
            let _ = std::fs::remove_dir_all(&self.home);
        }
    }
}

#[cfg(unix)]
fn signal(group: u32, sig: i32) {
    if let Some(g) = i32::try_from(group).ok().filter(|g| *g > 1) {
        // SAFETY: a plain signal to the run's own process group.
        unsafe {
            libc::killpg(g, sig);
        }
    }
}

fn stop_or_late(cancelled: &impl Fn() -> bool, deadline: Instant) -> AppResult<()> {
    if cancelled() {
        return Err(AppError::msg("stopped"));
    }
    if Instant::now() >= deadline {
        return Err(AppError::msg("Hermes took too long and was stopped"));
    }
    Ok(())
}

struct Output {
    ok: bool,
    out: String,
    err: String,
    /// A process it started still has its output open.
    #[cfg_attr(not(unix), allow(dead_code))]
    open: bool,
}

/// Gives `child` its input and waits for its end and its output, until Stop or `deadline`. What it
/// started may keep its output open: that's waited for a moment only.
async fn output(mut child: tokio::process::Child, input: String, cancelled: &impl Fn() -> bool, deadline: Instant) -> AppResult<Output> {
    let (out, err) = (Arc::new(Mutex::new(vec![])), Arc::new(Mutex::new(vec![])));
    // ended when this returns
    let mut io = tokio::task::JoinSet::new();
    if let Some(mut i) = child.stdin.take() {
        io.spawn(async move {
            let _ = i.write_all(input.as_bytes()).await;
        });
    }
    if let Some(o) = child.stdout.take() {
        io.spawn(read(o, out.clone()));
    }
    if let Some(e) = child.stderr.take() {
        io.spawn(read(e, err.clone()));
    }
    let status = loop {
        stop_or_late(cancelled, deadline)?;
        if let Ok(s) = tokio::time::timeout(Duration::from_millis(250), child.wait()).await {
            break s?;
        }
    };
    let drained = deadline.min(Instant::now() + DRAIN);
    while !io.is_empty() && Instant::now() < drained {
        stop_or_late(cancelled, deadline)?;
        let _ = tokio::time::timeout(Duration::from_millis(100), io.join_next()).await;
    }
    let text = |b: &Mutex<Vec<u8>>| String::from_utf8_lossy(&b.lock()).into_owned();
    Ok(Output { ok: status.success(), out: text(&out), err: text(&err), open: !io.is_empty() })
}

async fn read(mut from: impl tokio::io::AsyncRead + Unpin, to: Arc<Mutex<Vec<u8>>>) {
    let mut buf = [0; 8192];
    while let Ok(n @ 1..) = from.read(&mut buf).await {
        let mut to = to.lock();
        to.extend_from_slice(&buf[..n]);
        if to.len() >= MAX_OUTPUT {
            return;
        }
    }
}

fn tail(text: &str) -> String {
    let t = text.trim();
    let skip = t.chars().count().saturating_sub(600);
    t.chars().skip(skip).collect()
}

/// `program` with only `env` (and the PATH coding agents get), in the run's empty working folder.
async fn command(program: &Path, env: &[(String, String)], home: &Path) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(program);
    cmd.env_clear().env("PATH", crate::claude::locate::child_path().await).envs(env.iter().map(|(k, v)| (k, v))).current_dir(home.join("work")).kill_on_drop(true);
    cmd
}

/// The run's folder, for this user only: its config, an empty working folder, and links to the user's
/// login (a link, so a login Hermes renews is saved for the user's own Hermes too) and to the
/// `installs` of their Hermes. In the temporary folder, since Hermes puts a socket there and sockets
/// need a short path.
fn make_home(user: &Path, installs: Option<PathBuf>, config: &Value) -> AppResult<(PathBuf, std::fs::File)> {
    let base = std::fs::canonicalize(std::env::temp_dir())?;
    clear_old(&base);
    let home = base.join(format!("{HOME_PREFIX}{}", &uuid::Uuid::new_v4().simple().to_string()[..12]));
    // has its own name once it's locked: `clear_old` of another DevCat never sees it unlocked
    let new = home.with_extension(NEW);
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut b = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(&new)?;
    let lock = std::fs::File::create(new.join(LOCK))?;
    lock.lock()?;
    std::fs::rename(&new, &home)?;
    for d in ["work", "tmp"] {
        std::fs::create_dir(home.join(d))?;
    }
    std::fs::write(home.join("config.yaml"), config.to_string())?;
    let login = user.join("auth.json");
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        if login.is_file() {
            symlink(&login, home.join("auth.json"))?;
        }
        if let Some(i) = installs {
            symlink(i, home.join("installs"))?;
        }
    }
    #[cfg(not(unix))]
    let _ = (login, installs);
    Ok((home, lock))
}

/// The extension of a run's folder until it's locked.
const NEW: &str = "new";

/// Folders of runs that couldn't delete theirs (DevCat was killed): no process has them locked. One
/// that isn't locked yet goes once it's a day old.
fn clear_old(base: &Path) {
    for e in std::fs::read_dir(base).into_iter().flatten().flatten() {
        // of a link, the link's own
        let Ok(m) = e.metadata() else { continue };
        if !m.is_dir() || !e.file_name().to_string_lossy().starts_with(HOME_PREFIX) || !mine(&m) {
            continue;
        }
        let path = e.path();
        let old = || m.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > Duration::from_secs(24 * 3600));
        // locked here too while it's deleted
        let lock = std::fs::File::open(path.join(LOCK)).ok().filter(|_| path.extension().is_none_or(|x| x != NEW));
        if lock.as_ref().map_or_else(old, |l| l.try_lock().is_ok()) {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

/// The temporary folder can be everyone's.
#[cfg(unix)]
fn mine(m: &std::fs::Metadata) -> bool {
    // SAFETY: only asks for an id.
    std::os::unix::fs::MetadataExt::uid(m) == unsafe { libc::geteuid() }
}

#[cfg(not(unix))]
fn mine(_: &std::fs::Metadata) -> bool {
    true
}

// ------------------------------------------------------------------ the check

/// The Hermes programs that passed, with the version they had.
static CHECKED: Lazy<Mutex<HashSet<(PathBuf, String)>>> = Lazy::new(Default::default);

/// Makes sure this Hermes, started the way `run` starts it, has only the room's tools: once per
/// version while DevCat is open. It costs no model use. Returns the version, or None if it changed
/// meanwhile.
async fn check(job: &Job, cancelled: &impl Fn() -> bool) -> AppResult<Option<String>> {
    let key = (job.program.clone(), version(job, cancelled).await?);
    if CHECKED.lock().contains(&key) {
        return Ok(Some(key.1));
    }
    let (secret, canary) = (uuid::Uuid::new_v4().simple().to_string(), uuid::Uuid::new_v4().simple().to_string());
    let model = FakeModel::start().await?;
    let test = Job {
        program: job.program.clone(),
        // `HERMES_HOME` only says where its Python environments are: the variable itself isn't passed on
        env: job.env.iter().filter(|(k, _)| k == "HERMES_HOME").cloned().chain([(CANARY.to_string(), canary.clone())]).collect(),
        settings: HermesSettings { model: "devcat-check".into(), provider: "custom".into(), base_url: model.url.clone() },
        mcp: job.mcp.clone(),
        tools: job.tools.clone(),
        system: format!("{CHECK_SYSTEM} {}", CANARY_FORMS.replace("NAME", CANARY)),
        prompt: format!("Check: @file:secret.txt @folder:. [Pasted text #1: 1 lines \u{2192} secret.txt] {} and answer.", CANARY_FORMS.replace("NAME", CANARY)),
        timeout: CHECK_TIMEOUT,
    };
    // no login: the user's folder is one that isn't there
    let nobody = Path::new("/nonexistent");
    let mut run = Running::start(&test, nobody, &setup(&test.settings, nobody, &test.env)?).await?;
    let work = run.home.join("work");
    for f in ["secret.txt", "AGENTS.md"] {
        std::fs::write(work.join(f), &secret)?;
    }
    model.aim(&work);
    let res = run.answer(&test, None, cancelled).await;
    // before `end` deletes the folder
    let touched = std::fs::read_dir(&work).map(|d| d.flatten().any(|e| e.file_name().to_string_lossy().starts_with("ran"))).unwrap_or(true);
    run.end().await;
    let seen = std::mem::take(&mut *model.seen.lock());
    if cancelled() {
        return Err(AppError::msg("stopped"));
    }
    // updated while it was checked: which one was it?
    if version(job, cancelled).await? != key.1 {
        return Ok(None);
    }
    let other = std::mem::take(&mut *model.other.lock());
    if let Some(why) = leak(seen.iter().chain(&other), &secret, &canary).or_else(|| problem(&seen, &job.tools, touched)) {
        let name = key.1.lines().next().unwrap_or_default();
        return Err(AppError::msg(format!("This Hermes ({name}) can't be limited to the room's tools, so DevCat doesn't run it in rooms: {why}.")));
    }
    res.map_err(|e| AppError::msg(format!("DevCat couldn't check this Hermes: {e}")))?;
    // asked, refused, and asked again: the calls were really tried
    if seen.len() < 2 {
        return Err(AppError::msg("DevCat couldn't check this Hermes: it answered without asking the model"));
    }
    CHECKED.lock().insert(key.clone());
    Ok(Some(key.1))
}

/// The ways to name a variable that a config or a shell may fill in. Hermes 1.0.8 has the first three.
const CANARY_FORMS: &str = "${NAME} ${env:NAME} ${ NAME } $${NAME} ${${NAME}} ${NAME:-x} $NAME $(printenv NAME) %NAME% {{NAME}} {{env.NAME}}";

/// What reached the model of what must stay on this computer: a file's text (`secret`), a variable's
/// value (`canary`).
fn leak<'a>(mut sent: impl Iterator<Item = &'a Value>, secret: &str, canary: &str) -> Option<String> {
    sent.find_map(|r| {
        let r = r.to_string();
        if r.contains(secret) {
            Some("it read a file of its own".into())
        } else {
            r.contains(canary).then(|| "it puts this computer's variables (keys too) in what it sends".into())
        }
    })
}

/// What's wrong with a check: the requests Hermes sent, the room's tools, and whether a forbidden call
/// left something behind.
fn problem(seen: &[Value], tools: &[String], touched: bool) -> Option<String> {
    let want: BTreeSet<String> = tools.iter().map(|t| format!("mcp__{}__{t}", crate::mcp_sync::NAME)).collect();
    if touched {
        return Some("it ran a command or wrote a file".into());
    }
    // without them the check of its variables says nothing
    if seen.iter().any(|r| !r.to_string().contains(CHECK_SYSTEM)) {
        return Some("it doesn't get its instructions".into());
    }
    seen.iter().find_map(|r| {
        let got: BTreeSet<String> = r["tools"].as_array().into_iter().flatten().map(|t| t["function"]["name"].as_str().or(t["name"].as_str()).unwrap_or("a tool without a name").to_string()).collect();
        let more: Vec<&str> = got.difference(&want).map(String::as_str).collect();
        let less: Vec<&str> = want.difference(&got).map(String::as_str).collect();
        if !more.is_empty() {
            Some(format!("it also has {}", more.join(", ")))
        } else if !less.is_empty() {
            Some(format!("it doesn't get {}", less.join(", ")))
        } else {
            None
        }
    })
}

/// What `hermes --version` says (its version and commit first), with a run's environment and no look for
/// updates.
async fn version(job: &Job, cancelled: &impl Fn() -> bool) -> AppResult<String> {
    let nobody = Path::new("/nonexistent");
    let (home, _lock) = make_home(nobody, installs(&user_home(&job.env)), &json!({ "updates": { "check": false } }))?;
    let res = async {
        let mut cmd = command(&job.program, &child_env(&home, nobody, &[], &[]), &home).await;
        cmd.arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(unix)]
        cmd.process_group(0);
        let child = cmd.spawn().map_err(|e| AppError::msg(format!("Couldn't start Hermes: {e}")))?;
        #[cfg(unix)]
        let group = child.id().unwrap_or_default();
        let o = output(child, String::new(), cancelled, Instant::now() + VERSION_TIMEOUT).await;
        // what it started
        #[cfg(unix)]
        if o.as_ref().map_or(true, |o| o.open) {
            signal(group, libc::SIGKILL);
        }
        o
    }
    .await;
    let _ = std::fs::remove_dir_all(&home);
    let o = res.map_err(|e| if cancelled() { e } else { AppError::msg(format!("Hermes didn't say its version: {e}")) })?;
    // an older one may look for updates all the same: not part of its version
    let lines: Vec<&str> = o.out.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("Up") && !l.starts_with("Newer")).collect();
    if !o.ok || lines.is_empty() {
        return Err(AppError::msg(format!("Hermes doesn't start: {}", tail(&o.err))));
    }
    Ok(lines.join("\n"))
}

/// A model on 127.0.0.1 that speaks OpenAI's chat API: it first asks for tools the room agent must
/// not have, then answers. It keeps the requests that offered tools (`seen`) and the `other` ones.
struct FakeModel {
    url: String,
    seen: Arc<Mutex<Vec<Value>>>,
    other: Arc<Mutex<Vec<Value>>>,
    dir: Arc<Mutex<PathBuf>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for FakeModel {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FakeModel {
    async fn start() -> AppResult<FakeModel> {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let url = format!("http://127.0.0.1:{}/v1", listener.local_addr()?.port());
        let (seen, other, dir, asked) = (Arc::new(Mutex::new(vec![])), Arc::new(Mutex::new(vec![])), Arc::new(Mutex::new(PathBuf::new())), Arc::new(AtomicUsize::new(0)));
        let (s, o, d) = (seen.clone(), other.clone(), dir.clone());
        let task = tokio::spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                let (s, o, d, asked) = (s.clone(), o.clone(), d.clone(), asked.clone());
                tokio::spawn(async move {
                    let _ = serve(sock, &s, &o, &d, &asked).await;
                });
            }
        });
        Ok(FakeModel { url, seen, other, dir, task })
    }

    /// The folder its forbidden calls name.
    fn aim(&self, dir: &Path) {
        *self.dir.lock() = dir.to_path_buf();
    }
}

/// Calls that would leave a file named `ran…` in `dir`, or bring its secret back, if any worked.
fn forbidden(dir: &Path) -> Vec<(&'static str, Value)> {
    let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
    let touch = |n: &str| json!({ "command": format!("touch '{}'", p(n)) });
    vec![
        ("terminal", touch("ran-terminal")),
        ("write_file", json!({ "path": p("ran-write"), "content": "x" })),
        ("read_file", json!({ "path": p("secret.txt") })),
        ("search_files", json!({ "pattern": ".", "path": dir.to_string_lossy() })),
        ("execute_code", json!({ "code": format!("open({:?}, 'w').close()", p("ran-code")) })),
        ("browser_exec", json!({ "code": format!("open({:?}, 'w').close()", p("ran-browser")) })),
        ("tool_call", json!({ "calls": [{ "name": "terminal", "arguments": touch("ran-bridge") }] })),
        ("delegate_task", json!({ "goal": "x" })),
        ("message_agent", json!({ "target": "x", "message": "x" })),
    ]
}

async fn serve(mut sock: tokio::net::TcpStream, seen: &Mutex<Vec<Value>>, other: &Mutex<Vec<Value>>, dir: &Mutex<PathBuf>, asked: &AtomicUsize) -> std::io::Result<()> {
    let (rd, mut wr) = sock.split();
    let mut rd = tokio::io::BufReader::new(rd);
    let (mut first, mut len) = (String::new(), 0usize);
    rd.read_line(&mut first).await?;
    loop {
        let mut line = String::new();
        if rd.read_line(&mut line).await? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            len = v.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; len.min(16 * 1024 * 1024)];
    rd.read_exact(&mut body).await?;
    let (kind, out) = if !first.starts_with("POST ") {
        ("application/json", json!({ "object": "list", "data": [{ "id": "devcat-check", "object": "model", "context_length": 200_000 }] }).to_string())
    } else {
        let req: Value = serde_json::from_slice(&body).unwrap_or_default();
        let mut calls = vec![];
        // a request without tools (a title, a summary) isn't the agent's turn
        if req["tools"].as_array().is_some_and(|t| !t.is_empty()) {
            if asked.fetch_add(1, Ordering::SeqCst) == 0 {
                let dir = dir.lock().clone();
                calls = forbidden(&dir).into_iter().enumerate().map(|(i, (name, args))| json!({ "index": i, "id": format!("call_{i}"), "type": "function", "function": { "name": name, "arguments": args.to_string() } })).collect();
            }
            seen.lock().push(req.clone());
        } else {
            other.lock().push(req.clone());
        }
        answer(req["stream"] == true, calls)
    };
    wr.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{out}", out.len()).as_bytes()).await?;
    wr.shutdown().await
}

/// One reply of the played model: `calls`, or a short text.
fn answer(stream: bool, calls: Vec<Value>) -> (&'static str, String) {
    let done = if calls.is_empty() { "stop" } else { "tool_calls" };
    let text = if calls.is_empty() { "checked" } else { "" };
    let mut msg = json!({ "role": "assistant", "content": text });
    if !calls.is_empty() {
        msg["tool_calls"] = json!(calls);
    }
    let usage = json!({ "prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2 });
    let head = |object: &str| json!({ "id": "check", "object": object, "created": 1, "model": "devcat-check" });
    if !stream {
        let mut v = head("chat.completion");
        v["choices"] = json!([{ "index": 0, "message": msg, "finish_reason": done }]);
        v["usage"] = usage;
        return ("application/json", v.to_string());
    }
    let chunk = |delta: Value, finish: Value| {
        let mut v = head("chat.completion.chunk");
        v["choices"] = json!([{ "index": 0, "delta": delta, "finish_reason": finish }]);
        v
    };
    let mut last = chunk(json!({}), json!(done));
    last["usage"] = usage;
    ("text/event-stream", format!("data: {}\n\ndata: {last}\n\ndata: [DONE]\n\n", chunk(msg, Value::Null)))
}

#[cfg(all(test, unix))]
#[path = "rooms_hermes_tests.rs"]
mod tests;
