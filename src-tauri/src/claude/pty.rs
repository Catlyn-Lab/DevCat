//! Claude workspace: terminal. Pseudo-terminals running interactive `claude` (or the
//! user's shell / any program) for the xterm.js view.
//!
//! Events to the frontend:
//!   `pty-output` → { id, data, end }   (raw bytes, base64; batched ~12ms / 16KB; `end`: bytes output so far;
//!                                       bounded by what the window answers with `pty_ack`, `flow.rs`)
//!   `pty-resize` → { id, cols, rows }  (a viewer resized it: a window showing a phone's terminal follows)
//!   `pty-exit`   → { id, code }
use super::flow::{Flow, Outlet};
use super::host;
use super::locate;
use super::remote::LoginPrompt;
use super::runner::Sink;
use crate::error::{AppError, AppResult};
use base64::Engine;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use portable_pty::{Child, ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde_json::json;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Antigravity's switch for its status in the terminal (OSC 7501).
const STATUS_ENV: &str = "AGY_CLI_OSC7501";
const BATCH_WINDOW: Duration = Duration::from_millis(12);
/// A saved SSH password is typed into ssh's login prompt only this early in a session.
const AUTOPASS_WINDOW: Duration = Duration::from_secs(90);
const AUTOPASS_BYTES: usize = 16 * 1024;
const BATCH_BYTES: usize = 16 * 1024;
/// Reads (of up to 16 KB) waiting for the batcher. When it waits for the window (`flow.rs`), so do the
/// reader and then the program, instead of the output piling up here.
const READ_AHEAD: usize = 64;

/// What the remote app shows about a terminal.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PtyInfo {
    pub id: String,
    pub cwd: String,
    /// Program name ("claude", "zsh", …).
    pub program: String,
    /// Runs Claude Code (gets the DevCat hooks: done / needs input notifications).
    pub agent: bool,
    /// Another coding agent's CLI it runs ("antigravity", "codex"…, `notify::agent_kind`). `agent`
    /// stays false for it: what depends on that is Claude Code's alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_kind: Option<String>,
    /// "desktop", "phone:<device name>" (a phone started it) or "computer:<device name>" (another
    /// computer's DevCat started it, Computers; before 0.38 that was "phone:" too).
    pub origin: String,
    pub started_at: i64,
    pub cols: u16,
    pub rows: u16,
    /// The agent's session it was started on, if its arguments name one. It may have moved on since
    /// (`/clear`): the hooks' `session_id` (`AgentStatus`) is newer when there is one. Antigravity's is
    /// kept current here too, as its conversation is found (`ai::transcript::follow`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

/// The session a coding agent's arguments name, in every form DevCat resumes one with
/// (`ai::history::resume_args`), so that a past session that runs is shown, not started twice.
fn session_arg(args: &[String]) -> Option<String> {
    const FLAGS: &[&str] = &["--resume", "--session-id", "--conversation", "--session", "resume"];
    let id = args.iter().enumerate().find_map(|(i, a)| match a.split_once('=') {
        Some((f, id)) if f.starts_with("--") && FLAGS.contains(&f) => Some(id),
        _ if FLAGS.contains(&a.as_str()) => args.get(i + 1).map(String::as_str),
        _ => None,
    })?;
    (!id.starts_with('-') && super::sessions::valid_session_id(id)).then(|| id.to_string())
}

/// Codex loads a session into a server all its terminals share, unless told not to: then nothing
/// says which terminal is on which session (`ai::codex_chat`), so DevCat starts it without.
const NO_DAEMON: &str = "--no-daemon";

/// Add [`NO_DAEMON`] to the arguments of a `codex` that opens its screen. Left as they are when
/// they name a server (`--remote`) or another of its commands.
#[cfg(unix)]
fn without_daemon(args: &mut Vec<String>) {
    const OTHER: &[&str] = &[
        "agents", "exec", "e", "review", "login", "logout", "mcp", "plugin", "app-server", "remote-control", "app", "completion", "update", "doctor", "sandbox", "debug", "queue",
        "archive", "delete", "migrate-rollouts", "migrate-nfs-db", "unarchive", "exec-server", "features", "help",
    ];
    if args.iter().any(|a| a == NO_DAEMON || a == "--remote" || a.starts_with("--remote=") || OTHER.contains(&a.as_str())) {
        return;
    }
    let at = args.iter().position(|a| a == "resume" || a == "fork").map_or(0, |i| i + 1);
    args.insert(at, NO_DAEMON.into());
}

/// Whether this `codex` knows [`NO_DAEMON`] (an older one has no shared server, and would refuse
/// it). Asked once per program file.
#[cfg(unix)]
async fn has_no_daemon(program: &str) -> bool {
    type Asked = std::collections::HashMap<(std::path::PathBuf, Option<std::time::SystemTime>), bool>;
    static ASKED: once_cell::sync::Lazy<Mutex<Asked>> = once_cell::sync::Lazy::new(Default::default);
    let path = if program.contains('/') { Some(std::path::PathBuf::from(program)) } else { locate::find_program(program).await };
    let Some(path) = path.and_then(|p| std::fs::canonicalize(p).ok()) else { return false };
    let key = (path.clone(), std::fs::metadata(&path).and_then(|m| m.modified()).ok());
    if let Some(known) = ASKED.lock().get(&key) {
        return *known;
    }
    let mut cmd = locate::tool_command(&path.to_string_lossy()).await;
    cmd.arg("--help").stdin(std::process::Stdio::null()).kill_on_drop(true);
    let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(5), cmd.output()).await else { return false };
    let knows = String::from_utf8_lossy(&out.stdout).contains(NO_DAEMON);
    ASKED.lock().insert(key, knows);
    knows
}

/// What is typed into a terminal, written by a thread of its own: a program that doesn't read its
/// input (`sleep`, and a long paste) blocks the write, and that must hold up neither the app's
/// async threads nor whoever closes the terminal.
struct Input {
    /// None once closed: the thread then drops the pty's writer, which is the program's EOF.
    tx: Mutex<Option<mpsc::Sender<Vec<u8>>>>,
    /// Bytes not written yet.
    waiting: Arc<std::sync::atomic::AtomicUsize>,
}

/// Input kept for a program that isn't reading it; more is refused.
const MAX_WAITING: usize = 16 * 1024 * 1024;

impl Input {
    fn new(mut w: Box<dyn Write + Send>) -> Input {
        use std::sync::atomic::Ordering::SeqCst;
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let waiting = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let left = waiting.clone();
        std::thread::spawn(move || {
            while let Ok(data) = rx.recv() {
                let ok = w.write_all(&data).and_then(|_| w.flush()).is_ok();
                left.fetch_sub(data.len(), SeqCst);
                if !ok {
                    break; // the program is gone: the next `send` says so
                }
            }
        });
        Input { tx: Mutex::new(Some(tx)), waiting }
    }

    /// Type `data`, after what was typed before. Never blocks.
    fn send(&self, data: &[u8]) -> AppResult<()> {
        use std::sync::atomic::Ordering::SeqCst;
        let closed = || AppError::msg("Terminal input is closed");
        let tx = self.tx.lock();
        let tx = tx.as_ref().ok_or_else(closed)?;
        if self.is_full(data.len()) {
            return Err(AppError::msg("The program in this terminal isn't reading its input"));
        }
        self.waiting.fetch_add(data.len(), SeqCst);
        tx.send(data.to_vec()).map_err(|_| closed())
    }

    /// Whether `more` bytes have to wait for the program to read (whatever is asked for fits once
    /// nothing waits).
    fn is_full(&self, more: usize) -> bool {
        let waiting = self.waiting.load(std::sync::atomic::Ordering::SeqCst);
        waiting > 0 && waiting + more > MAX_WAITING
    }

    fn close(&self) {
        self.tx.lock().take();
    }

    fn is_closed(&self) -> bool {
        self.tx.lock().is_none()
    }
}

struct Pty {
    master: Mutex<Box<dyn MasterPty + Send>>,
    input: Input,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    /// The program's process id: it leads the terminal's session (see `procs`).
    pid: Option<u32>,
    /// Label of the window that opened the terminal (closed with it).
    owner: Mutex<Option<String>>,
    info: Mutex<PtyInfo>,
    /// The output kept, and on its way to the window.
    flow: Flow,
    /// Input has been written (by the user, a quick command, a phone…): see `AutoPass`.
    typed: std::sync::atomic::AtomicBool,
    /// The program has exited (set by the exit watcher).
    exited: Arc<std::sync::atomic::AtomicBool>,
    /// The terminal host has it (`host/`): what closes it there.
    close: Option<Box<dyn Fn() + Send + Sync>>,
    /// When `redraw_soon` last made the program draw its screen again.
    redrawn: Mutex<Option<Instant>>,
}

static PTYS: Lazy<Mutex<HashMap<String, Arc<Pty>>>> = Lazy::new(Default::default);

fn get(id: &str) -> AppResult<Arc<Pty>> {
    PTYS.lock().get(id).cloned().ok_or_else(|| AppError::msg(format!("Terminal {id} is closed")))
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize { rows: rows.max(1), cols: cols.max(1), pixel_width: 0, pixel_height: 0 }
}

/// The user's interactive shell.
fn default_shell() -> CommandBuilder {
    if cfg!(windows) {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let found = ["pwsh.exe", "powershell.exe"]
            .into_iter()
            .find_map(|p| std::env::split_paths(&path).map(|d| d.join(p)).find(|f| f.is_file()));
        match found {
            Some(p) => CommandBuilder::new(p),
            None => CommandBuilder::new("cmd.exe"),
        }
    } else {
        let shell = std::env::var("SHELL").ok().filter(|s| Path::new(s).is_file()).unwrap_or_else(|| "/bin/zsh".into());
        let mut c = CommandBuilder::new(shell);
        c.arg("-l");
        c
    }
}

/// Answers ssh's login prompt with a saved SSH session's password: once, only at the start of the
/// session, only for the session's own prompt (`LoginPrompt`: never a jump host's or a remote
/// program's), and never after the user typed something (then they're past the login, or doing
/// it). Typing an answer to another of ssh's questions doesn't count: "yes" to an unknown host
/// key, a jump host's password, a one-time code.
pub(super) struct AutoPass {
    password: Option<String>,
    prompt: LoginPrompt,
    seen: usize,
    started: Instant,
    /// Output since the last line break: the prompt on screen (with what the user typed so far).
    line: String,
}

/// Is this (last) line one of ssh's questions before the login: a host key, a password, a code?
fn is_ssh_question(line: &str) -> bool {
    let asks = ["password", "passphrase", "code", "token", "otp", "pin"];
    line.starts_with("are you sure you want to continue connecting") || (line.ends_with(':') && asks.iter().any(|w| line.contains(w)))
}

impl AutoPass {
    fn new(password: Option<String>, prompt: LoginPrompt) -> Self {
        AutoPass { password, prompt, seen: 0, started: Instant::now(), line: String::new() }
    }

    /// The next output batch, and whether input was written since the previous one; returns
    /// what to type, if anything.
    fn feed(&mut self, batch: &[u8], now: Instant, typed: bool) -> Option<String> {
        self.password.as_ref()?;
        self.seen += batch.len();
        // The question stays up while the answer is typed; a new line ends it.
        let answering = typed && is_ssh_question(&super::remote::last_line(&self.line));
        if (typed && !answering) || self.seen > AUTOPASS_BYTES || now.duration_since(self.started) > AUTOPASS_WINDOW {
            self.password = None;
            return None;
        }
        let text = String::from_utf8_lossy(batch);
        match text.trim_end().rfind(['\n', '\r']) {
            Some(i) => self.line = text[i + 1..].to_string(),
            None => self.line.push_str(&text),
        }
        if self.line.len() > 4096 {
            self.line.clear();
        }
        // Once: a second prompt means it was wrong; the user types from there.
        self.prompt.matches(&self.line).then(|| format!("{}\r", self.password.take().unwrap_or_default()))
    }
}

/// Is this input only the terminal answering the program, not someone typing? Windows' console
/// asks where the cursor is as it starts (ESC[6n → ESC[row;colR) and turns on focus reports
/// (ESC[I / ESC[O); xterm.js answers device queries (ESC[?…c), modes (…$y) and colours (ESC]…).
fn is_terminal_reply(data: &str) -> bool {
    let mut rest = data;
    while !rest.is_empty() {
        let Some(seq) = rest.strip_prefix('\x1b') else { return false };
        rest = if let Some(csi) = seq.strip_prefix('[') {
            let end = csi.find(|c: char| !(c.is_ascii_digit() || matches!(c, ';' | '?' | '>' | '$')));
            match end.map(|i| (i, csi.as_bytes()[i])) {
                Some((i, b'R' | b'c' | b'n' | b'I' | b'O' | b't' | b'y')) => &csi[i + 1..],
                _ => return false,
            }
        } else if let Some(osc) = seq.strip_prefix(']').or_else(|| seq.strip_prefix('P')) {
            match osc.find(['\x07', '\x1b']) {
                Some(i) if osc[i..].starts_with('\x07') => &osc[i + 1..],
                Some(i) if osc[i..].starts_with("\x1b\\") => &osc[i + 2..],
                _ => return false,
            }
        } else {
            return false;
        };
    }
    !data.is_empty()
}

/// Is this program Claude Code ("claude" or a path to the claude binary)?
fn is_claude(program: Option<&str>) -> bool {
    program.is_some_and(|p| Path::new(p).file_stem().and_then(|s| s.to_str()) == Some("claude"))
}

fn program_label(program: Option<&str>) -> String {
    match program.filter(|p| !p.is_empty()) {
        Some(p) => Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string()),
        None => std::env::var("SHELL").ok().and_then(|s| Path::new(&s).file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| "shell".into()),
    }
}

async fn build_command(cwd: &str, program: Option<String>, args: Vec<String>, env: Vec<(String, String)>) -> AppResult<CommandBuilder> {
    let mut cmd = match program.as_deref().filter(|p| !p.is_empty()) {
        None => default_shell(),
        Some("claude") => CommandBuilder::new(
            locate::claude_path().ok_or_else(|| AppError::msg("claude CLI not found (install Claude Code or set CLAUDE_PATH)"))?,
        ),
        Some(p) => CommandBuilder::new(p),
    };
    cmd.args(args);
    cmd.cwd(cwd);
    cmd.env("PATH", locate::child_path().await);
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    if std::env::var_os("LANG").is_none_or(|v| v.is_empty()) {
        cmd.env("LANG", "en_US.UTF-8");
    }
    // Don't let claude think it's nested in another Claude Code / misdetect the host terminal.
    for k in ["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_CHILD_SESSION", "TERM_PROGRAM", "TERM_PROGRAM_VERSION"] {
        cmd.env_remove(k);
    }
    // AI connection env (incl. its API key from the keychain) last, so it can override the above.
    for (k, v) in env {
        cmd.env(k, v);
    }
    Ok(cmd)
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn open(sink: Sink, cwd: &str, program: Option<String>, args: Vec<String>, env: Vec<(String, String)>, cols: u16, rows: u16, origin: &str) -> AppResult<String> {
    open_for(None, sink, cwd, program, args, env, cols, rows, origin).await
}

/// [`open`], for the terminal of an AI connection, whose kind says which agent runs there.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn open_for(
    connection: Option<crate::ai::AiKind>,
    sink: Sink,
    cwd: &str,
    program: Option<String>,
    mut args: Vec<String>,
    mut env: Vec<(String, String)>,
    cols: u16,
    rows: u16,
    origin: &str,
) -> AppResult<String> {
    // A folder on an SSH host (ssh://…): the program runs there, through the system ssh.
    let mut remote = super::remote::Target::parse(cwd);
    let shown = cwd;
    // Claude Code in an SSH session's folder, and the server hasn't got it: this computer's Claude
    // Code works there through DevCat's ssh tools instead (ssh_claude.rs). From the window only.
    let mut local_dir = None;
    if origin == "desktop"
        && is_claude(program.as_deref())
        && let Some(t) = &remote
        && t.session.is_some()
    {
        t.ready().await?;
        if let Some(l) = super::ssh_claude::local_for(t).await? {
            args.extend(l.args);
            local_dir = Some(l.cwd.to_string_lossy().into_owned());
            remote = None;
        }
    }
    let cwd = local_dir.as_deref().unwrap_or(cwd);
    if remote.is_none() && !Path::new(cwd).is_dir() {
        return Err(AppError::msg(format!("Not a directory: {cwd}")));
    }
    // A saved SSH session: its VPN / tunnel first; its password answers ssh's login prompt.
    let mut autopass = AutoPass::new(None, LoginPrompt::default());
    if let Some(t) = &remote {
        t.ready().await?;
        if let Some(pw) = t.session.as_ref().and_then(|s| s.password.clone()) {
            let prompt = { let t = t.clone(); tokio::task::spawn_blocking(move || LoginPrompt::for_target(&t)).await.unwrap_or_default() };
            autopass = AutoPass::new(Some(pw), prompt);
        }
    }
    let uid = uuid::Uuid::new_v4();
    let id = uid.to_string();
    let agent = is_claude(program.as_deref());
    // What the host runs the terminal's command in (only asked when there is one to run).
    let host_os = match &remote {
        Some(t) if agent || super::remote::needs_command(t, program.as_deref(), &env.iter().filter(|(k, _)| k.starts_with("DEVCAT_")).cloned().collect::<Vec<_>>()) => super::remote::host_os(t).await,
        _ => super::remote::HostOs::Posix,
    };
    // Remote agents report through a reverse forward: host 127.0.0.1:<this> → DevCat's hook server.
    // Not from a Windows host: the hook command needs a POSIX shell and curl there.
    let mut forward = None;
    if agent && host_os == super::remote::HostOs::Posix {
        // Claude Code hooks report "finished" / "needs input" back to DevCat (notifications).
        if let Some(h) = crate::notify::hooks::launch(&id) {
            args.splice(0..0, h.args);
            if remote.is_some() {
                let rp = 20000 + (uid.as_u128() % 40000) as u16;
                for (k, v) in h.env {
                    let local = v.split("127.0.0.1:").nth(1).and_then(|r| r.split('/').next()).and_then(|p| p.parse::<u16>().ok());
                    if let Some(lp) = local {
                        forward = Some((rp, lp));
                        env.push((k, v.replacen(&format!("127.0.0.1:{lp}"), &format!("127.0.0.1:{rp}"), 1)));
                    }
                }
            } else {
                env.extend(h.env);
            }
        }
    } else if remote.is_none() && program.as_deref().is_none_or(str::is_empty) {
        // A shell here: `claude` started in it by hand reports too when the user's own Claude Code
        // settings have DevCat's hook (it posts to `$DEVCAT_HOOK_URL`, this terminal's address;
        // docs/remote-computers.md, "Notifications on the driving computer").
        if let Some(h) = crate::notify::hooks::launch(&id) {
            env.extend(h.env);
        }
    }
    let label = program_label(program.as_deref());
    let agent_kind = program.as_deref().filter(|p| !p.is_empty() && !agent).and_then(|_| crate::notify::terminal_agent_kind(connection, &label)).map(str::to_string);
    // Antigravity writes its status into the terminal when asked to (`notify::osc`).
    if agent_kind.as_deref() == Some("antigravity") && remote.is_none() && !env.iter().any(|(k, _)| k == STATUS_ENV) {
        env.push((STATUS_ENV.into(), "on".into()));
    }
    // opencode says which session is on screen through a plugin of DevCat's (`ai::opencode_chat`).
    if agent_kind.as_deref() == Some("opencode") && remote.is_none() {
        env.extend(crate::ai::opencode_chat::launch_env(&id, &env));
    }
    // (the session the arguments name, read before DevCat adds its own)
    let session = session_arg(&args);
    #[cfg(unix)]
    if agent_kind.as_deref() == Some("codex")
        && remote.is_none()
        && let Some(program) = &program
        && has_no_daemon(program).await
    {
        without_daemon(&mut args);
    }
    let info = PtyInfo {
        id: id.clone(),
        // the tab's folder, also when Claude Code runs here for it
        cwd: shown.to_string(),
        program: label,
        agent,
        agent_kind,
        origin: origin.to_string(),
        started_at: chrono::Utc::now().timestamp_millis(),
        cols,
        rows,
        session,
    };
    let mut cmd = match &remote {
        Some(t) => {
            // Only DevCat's own variables go to the host (an AI connection's keys stay here).
            let env: Vec<(String, String)> = env.into_iter().filter(|(k, _)| k.starts_with("DEVCAT_")).collect();
            let prog = program.as_deref().map(|p| if is_claude(Some(p)) { "claude" } else { p });
            let mut c = CommandBuilder::new("ssh");
            c.args(super::remote::terminal_args(t, host_os, prog, &args, &env, forward));
            if let Some(h) = dirs::home_dir() {
                c.cwd(h);
            }
            c.env("PATH", locate::child_path().await);
            c.env("TERM", "xterm-256color");
            c.env("COLORTERM", "truecolor");
            c
        }
        None => build_command(cwd, program, args, env).await?,
    };
    // only on the window's own terminal on this computer (`agent_bridge::AT_COMPUTER`)
    if origin == "desktop" && remote.is_none() {
        cmd.env(crate::agent_bridge::AT_COMPUTER, "1");
    } else {
        cmd.env_remove(crate::agent_bridge::AT_COMPUTER);
    }
    // In the terminal host, when it's on. Not what depends on an SSH host: see host/mod.rs.
    let hosted = if host::wanted() && super::remote::Target::parse(shown).is_none() {
        match host::open(&info, &cmd).await {
            Ok(s) => Some(s),
            Err(host::Fail::Program(e)) => return Err(e),
            Err(host::Fail::NoHost(_)) => None,
        }
    } else {
        None
    };
    let started = match hosted {
        Some(s) => s,
        None => Started::here(cmd, cols, rows)?,
    };
    start(info, started, Some(autopass), sink.clone(), Outlet::everywhere(sink), None);
    Ok(id)
}

/// A program that runs in a terminal: here, or in the terminal host (`host/client.rs`).
pub(super) struct Started {
    pub master: Box<dyn MasterPty + Send>,
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
    pub child: Box<dyn Child + Send + Sync>,
    pub close: Option<Box<dyn Fn() + Send + Sync>>,
    /// Its output from before (a terminal taken over).
    pub shown: Vec<u8>,
}

impl Started {
    /// Start `cmd` in a terminal of this process.
    pub fn here(cmd: CommandBuilder, cols: u16, rows: u16) -> AppResult<Started> {
        let pair = native_pty_system().openpty(size(cols, rows)).map_err(|e| AppError::msg(format!("openpty: {e}")))?;
        let child = pair.slave.spawn_command(cmd).map_err(|e| AppError::msg(format!("Failed to start terminal program: {e}")))?;
        drop(pair.slave); // so the reader sees EOF once the child exits
        let reader = pair.master.try_clone_reader().map_err(|e| AppError::msg(e.to_string()))?;
        let writer = pair.master.take_writer().map_err(|e| AppError::msg(e.to_string()))?;
        Ok(Started { master: pair.master, reader, writer, child, close: None, shown: vec![] })
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.process_id()
    }
}

/// List the terminal and follow its program: output to `out`, `pty-exit` to `sink`.
pub(super) fn start(mut info: PtyInfo, started: Started, mut autopass: Option<AutoPass>, sink: Sink, out: Outlet, owner: Option<String>) {
    let id = info.id.clone();
    let Started { master, mut reader, writer, mut child, close, shown } = started;
    // a terminal host from before `agent_kind` passes it on without it
    if !info.agent && info.agent_kind.is_none() {
        info.agent_kind = crate::notify::agent_kind(&info.program).map(str::to_string);
    }
    let mut reports = super::agent_status::Reports::for_terminal(&info);
    let follow = (!host::is_host()).then(|| info.clone());
    let restored = reports.as_ref().map(|_| shown.clone()).filter(|s| !s.is_empty());
    let pty = Arc::new(Pty {
        master: Mutex::new(master),
        input: Input::new(writer),
        killer: Mutex::new(child.clone_killer()),
        pid: child.process_id(),
        owner: Mutex::new(owner),
        info: Mutex::new(info),
        flow: Flow::new(id.clone(), out, shown),
        typed: std::sync::atomic::AtomicBool::new(false),
        exited: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        close,
        redrawn: Mutex::new(None),
    });
    let exited = pty.exited.clone();
    PTYS.lock().insert(id.clone(), pty.clone());
    if let (Some(r), Some(shown)) = (reports.as_mut(), restored) {
        r.restore(&shown);
    }
    if let Some(info) = follow {
        crate::ai::transcript::follow(info, pty.pid);
    }

    // reader → batcher → pty-output
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(READ_AHEAD);
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    let shown_by = pty.clone();
    let batcher = std::thread::spawn(move || {
        while let Ok(first) = rx.recv() {
            let mut batch = first;
            let deadline = Instant::now() + BATCH_WINDOW;
            while batch.len() < BATCH_BYTES {
                match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(more) => batch.extend_from_slice(&more),
                    Err(_) => break,
                }
            }
            // (before the window gets it: a slow window holds that up)
            if let Some(r) = reports.as_mut() {
                r.feed(&batch);
            }
            pty.flow.push(&batch);
            let typed = pty.typed.swap(false, std::sync::atomic::Ordering::Relaxed);
            if let Some(answer) = autopass.as_mut().and_then(|a| a.feed(&batch, Instant::now(), typed)) {
                let _ = pty.input.send(answer.as_bytes());
            }
        }
        pty.flow.finish();
    });

    // exit watcher
    let pid = id.clone();
    let leader = child.process_id();
    std::thread::spawn(move || {
        let code = child.wait().map(|s| s.exit_code()).ok();
        exited.store(true, std::sync::atomic::Ordering::SeqCst);
        shown_by.flow.drain();
        drop(shown_by);
        // What it left behind goes with it (Claude Code's MCP servers after /exit, a job the
        // shell started): nothing can be typed to them any more, and they'd keep the terminal
        // open. Found now, while they're still in its session.
        if let Some(l) = leader {
            let left = super::procs::of_session(l);
            if !left.is_empty() {
                let ending = Ending::new();
                std::thread::spawn(move || {
                    let _ending = ending;
                    super::procs::end(&left, LEFTOVERS_GRACE);
                });
            }
        }
        // Flush remaining output first (bounded: background jobs may keep the tty open).
        let deadline = Instant::now() + Duration::from_millis(500);
        while !batcher.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        // still listed: it ended by itself (closing a tab takes it out first, `pty_close`)
        let ended_itself = PTYS.lock().remove(&pid);
        // it reported its turns itself, and the last one's end was told: no "ended" note on top
        let told = crate::notify::hooks::get(&pid).is_some_and(|a| a.status == "idle");
        crate::notify::hooks::forget(&pid);
        // (the host passes the end on: DevCat tells)
        if let Some(p) = ended_itself.filter(|_| !host::is_host()) {
            let info = p.info.lock().clone();
            if crate::notify::is_agent_cli(&info.program) && !told {
                crate::rt::spawn(async move { crate::notify::agent_exited(&info).await });
            }
        }
        sink("pty-exit", json!({ "id": pid, "code": code }));
    });
}

/// Open a terminal in `cwd`. `program`: "claude" (resolved binary), None (login shell) or any program.
/// With `provider_id` the AI connection decides program / env instead (its args come before `args`).
#[cfg_attr(feature = "gui", tauri::command)]
#[allow(clippy::too_many_arguments)]
pub async fn pty_open(
    window: crate::events::Owner,
    cwd: String,
    program: Option<String>,
    args: Vec<String>,
    cols: u16,
    rows: u16,
    provider_id: Option<String>,
) -> AppResult<String> {
    let provider_id = provider_id.filter(|p| !p.is_empty());
    let connection = provider_id.as_deref().and_then(crate::ai::kind_of);
    let (program, args, env) = match provider_id {
        Some(pid) => {
            // On an SSH host the host finds the program (`open` runs it through ssh).
            let l = if super::remote::Target::parse(&cwd).is_some() { crate::ai::launch_on_host(&pid, args).await? } else { crate::ai::launch(&pid, args).await? };
            (Some(l.program), l.args, l.env)
        }
        None => (program, args, vec![]),
    };
    let id = open_for(connection, crate::events::sink(), &cwd, program, args, env, cols, rows, "desktop").await?;
    if let Some(p) = PTYS.lock().get(&id) {
        *p.owner.lock() = Some(window.label().to_string());
    }
    Ok(id)
}

/// Raw keystrokes (UTF-8).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn pty_write(id: String, data: String) -> AppResult<()> {
    let pty = get(&id)?;
    if !is_terminal_reply(&data) {
        pty.typed.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    pty.input.send(data.as_bytes())
}

/// The window resized one of its terminals: it keeps that size (a device that resized it
/// earlier doesn't put an older size back when it leaves, `remote::dispatch::window_resized`).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn pty_resize(id: String, cols: u16, rows: u16) -> AppResult<()> {
    resize(&id, cols, rows)?;
    crate::remote::dispatch::window_resized(&id);
    Ok(())
}

/// Give the terminal a size and tell its viewers (`pty-resize`). The size and the pty change
/// together under the `master` lock, so a redraw (`redraw_soon`) never puts an old size back.
pub(crate) fn resize(id: &str, cols: u16, rows: u16) -> AppResult<()> {
    let pty = get(id)?;
    let (cols, rows) = (cols.max(1), rows.max(1));
    {
        let master = pty.master.lock();
        master.resize(size(cols, rows)).map_err(|e| AppError::msg(format!("resize: {e}")))?;
        let mut info = pty.info.lock();
        (info.cols, info.rows) = (cols, rows);
    }
    crate::events::emit("pty-resize", json!({ "id": id, "cols": cols, "rows": rows }));
    Ok(())
}

/// How long the program gets to see the one-row-smaller size before it gets its own size back.
const REDRAW_STEP: Duration = Duration::from_millis(150);
/// At most one redraw per terminal in this time (a client that keeps falling behind re-attaches often).
const REDRAW_EVERY: Duration = Duration::from_secs(2);

/// Make the program draw its screen again, soon: a viewer that attached has just shown the raw
/// output so far, which was written at other sizes over time and leaves fragments behind. A
/// program redraws when its size changes (SIGWINCH; Node, so Claude Code, only when the size
/// really is different), so the pty gets one row less (more on Windows: ConPTY drops the top line) for a moment and then its size back. The
/// viewers aren't told (no `pty-resize`): their size stays the same. Nothing happens when the size
/// changed meanwhile (that change redraws already) or a redraw ran less than `REDRAW_EVERY` ago.
pub(crate) fn redraw_soon(id: &str) {
    let Ok(pty) = get(id) else { return };
    {
        let mut last = pty.redrawn.lock();
        if last.is_some_and(|t| t.elapsed() < REDRAW_EVERY) {
            return;
        }
        *last = Some(Instant::now());
    }
    let seen = { let i = pty.info.lock(); (i.cols, i.rows) };
    crate::rt::spawn(async move {
        // the viewer's snapshot goes out first (its call's answer)
        tokio::time::sleep(Duration::from_millis(50)).await;
        if pty.exited.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        {
            let master = pty.master.lock();
            let (cols, rows) = { let i = pty.info.lock(); (i.cols, i.rows) };
            if (cols, rows) != seen {
                return;
            }
            // Windows (ConPTY) loses the top line when it gets fewer rows, one more keeps the screen
            let other = if cfg!(windows) || rows <= 1 { rows.saturating_add(1) } else { rows - 1 };
            if master.resize(size(cols, other)).is_err() {
                return;
            }
        }
        tokio::time::sleep(REDRAW_STEP).await;
        // back to the size it has now (also when somebody resized it meanwhile)
        let master = pty.master.lock();
        let (cols, rows) = { let i = pty.info.lock(); (i.cols, i.rows) };
        let _ = master.resize(size(cols, rows));
    });
}

/// What a desktop tab needs to show a terminal somebody else opened (a phone): its info and screen
/// so far, and `end`, how many bytes of output that is (`pty-output`'s `end`: skip what's at or
/// below it).
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PtyAttached {
    pub info: PtyInfo,
    /// Base64.
    pub data: String,
    pub end: u64,
}

pub fn attach_snapshot(id: &str) -> AppResult<PtyAttached> {
    let pty = get(id)?;
    let (data, end) = pty.flow.snapshot();
    let info = pty.info.lock().clone();
    Ok(PtyAttached { info, data: base64::engine::general_purpose::STANDARD.encode(data), end })
}

/// Show a terminal that's already running (one a phone started, or this window's own after its page
/// was loaded again) in a desktop tab. Nothing is started. `redraw`: see `redraw_soon`.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn pty_attach(id: String, redraw: Option<bool>) -> AppResult<PtyAttached> {
    let shown = attach_snapshot(&id)?;
    if redraw.unwrap_or(false) {
        redraw_soon(&id);
    }
    Ok(shown)
}

/// The window's tab has shown the terminal's output up to `end` (null: it stopped showing it). See `flow.rs`.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn pty_ack(id: String, end: Option<u64>) -> AppResult<()> {
    // (a terminal that just ended has nobody waiting)
    let Ok(pty) = get(&id) else { return Ok(()) };
    match end {
        None => pty.flow.detach(),
        Some(end) => {
            if pty.flow.ack(end) {
                redraw_soon(&id);
            }
        }
    }
    Ok(())
}

/// The window's page, which shows the terminal, was hidden or shown. See `flow.rs`.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn pty_hidden(id: String, hidden: bool) -> AppResult<()> {
    let Ok(pty) = get(&id) else { return Ok(()) };
    pty.flow.set_hidden(hidden);
    Ok(())
}

/// The terminals a window started that still run, oldest first (`page_crash.rs`).
pub(crate) fn owned_by(label: &str) -> Vec<PtyInfo> {
    let mut v: Vec<PtyInfo> = PTYS.lock().values().filter(|p| p.owner.lock().as_deref() == Some(label)).map(|p| p.info.lock().clone()).collect();
    v.sort_by_key(|i| i.started_at);
    v
}

/// Hand a window's terminals to another window (the first one's page can't be brought back).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn hand_over(from: &str, to: &str) {
    for p in PTYS.lock().values() {
        let mut owner = p.owner.lock();
        if owner.as_deref() == Some(from) {
            *owner = Some(to.to_string());
        }
    }
}

/// Every terminal whose program runs, with the window it belongs to and the program's process id
/// (`memory_guard.rs`).
pub(crate) fn leaders() -> Vec<(PtyInfo, Option<String>, u32)> {
    let running = |p: &&Arc<Pty>| !p.exited.load(std::sync::atomic::Ordering::SeqCst);
    PTYS.lock().values().filter(running).filter_map(|p| Some((p.info.lock().clone(), p.owner.lock().clone(), p.pid?))).collect()
}

/// Every open terminal, oldest first.
pub fn list() -> Vec<PtyInfo> {
    let mut v: Vec<PtyInfo> = PTYS.lock().values().map(|p| p.info.lock().clone()).collect();
    v.sort_by_key(|i| i.started_at);
    v
}

pub fn info(id: &str) -> AppResult<PtyInfo> {
    Ok(get(id)?.info.lock().clone())
}

/// The session the terminal's agent is on now (`ai::transcript::follow`).
pub(crate) fn set_session(id: &str, session: Option<&str>) {
    if let Ok(pty) = get(id) {
        pty.info.lock().session = session.map(str::to_string);
    }
}

/// Recent output (raw bytes) of a terminal, for a viewer attaching late.
pub fn scrollback(id: &str) -> AppResult<Vec<u8>> {
    Ok(get(id)?.flow.scrollback())
}

fn kill(pty: &Pty) {
    // Windows: the program's tree, while the program is still there to follow it through.
    #[cfg(windows)]
    if let Some(pid) = pty.pid {
        super::procs::kill_tree(pid);
    }
    // Kill before closing the input: that sends EOF, which lets the program exit cleanly first.
    let _ = pty.killer.lock().kill();
    pty.input.close();
}

/// The program and everything it started (its session, `procs`): hung up, then SIGTERM, then
/// SIGKILL for what's still there after `grace`. Found before the program is signalled, while
/// they're all still in its session. Blocks for up to `grace`.
fn kill_all(pty: &Pty, grace: Duration) {
    // Once the program has exited, the exit watcher ends what it left, and its pid may be
    // someone else's: nothing to signal here.
    if pty.exited.load(std::sync::atomic::Ordering::SeqCst) {
        pty.input.close();
        return;
    }
    let procs = pty.pid.map(super::procs::of_session).unwrap_or_default();
    kill(pty);
    super::procs::end(&procs, grace);
}

/// How long Claude Code gets to exit on its own before it's killed.
const CLAUDE_EXIT: Duration = Duration::from_secs(3);
/// How long a closed terminal's processes get to end after SIGTERM, before SIGKILL.
const CLOSE_GRACE: Duration = Duration::from_secs(2);
/// The same for what a program that exited by itself left running.
const LEFTOVERS_GRACE: Duration = Duration::from_secs(2);
/// The same when the app quits (all terminals together; the app waits for it).
const QUIT_GRACE: Duration = Duration::from_secs(1);

/// Ask Claude Code to exit, as a user would: Ctrl+C clears the prompt or stops a turn, and pressed
/// again, exits. (Killed instead, its own exit never runs: a full-screen start killed early counts
/// as a crashed one, and after two Claude Code turns full-screen off on this machine, and with it
/// the mouse: its agent list can't be clicked any more.)
fn ask_to_exit(pty: &Pty) {
    for _ in 0..3 {
        if pty.exited.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let _ = pty.input.send(b"\x03");
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Wait until every one of `ptys` has exited, or `until`.
fn wait_exits(ptys: &[Arc<Pty>], until: Instant) {
    while Instant::now() < until && !ptys.iter().all(|p| p.exited.load(std::sync::atomic::Ordering::SeqCst)) {
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// End a terminal's program and everything it started (in the background: the tab closes at
/// once). Claude Code is asked to exit first, so it ends its MCP servers itself and isn't counted
/// as crashed; anything still there afterwards is ended.
fn end(pty: Arc<Pty>) {
    pty.flow.drain();
    if let Some(close) = &pty.close {
        return close();
    }
    let ending = Ending::new();
    std::thread::spawn(move || {
        let _ending = ending;
        if pty.info.lock().agent {
            ask_to_exit(&pty);
            wait_exits(std::slice::from_ref(&pty), Instant::now() + CLAUDE_EXIT);
        }
        kill_all(&pty, CLOSE_GRACE);
    });
}

/// Programs that are being ended after their terminal is gone from `PTYS` (the host doesn't exit before).
static ENDING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct Ending;

impl Ending {
    fn new() -> Ending {
        ENDING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ending
    }
}

impl Drop for Ending {
    fn drop(&mut self) {
        ENDING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Close the terminal: its program ends (`pty-exit` still follows).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn pty_close(id: String) -> AppResult<()> {
    let p = PTYS.lock().remove(&id);
    if let Some(p) = p {
        end(p);
    }
    Ok(())
}

/// End every terminal opened by a window (it was closed).
pub fn close_owned_by(label: &str) {
    let mut ptys = PTYS.lock();
    let ids: Vec<String> = ptys.iter().filter(|(_, p)| p.owner.lock().as_deref() == Some(label)).map(|(id, _)| id.clone()).collect();
    let owned: Vec<Arc<Pty>> = ids.iter().filter_map(|id| ptys.remove(id)).collect();
    drop(ptys);
    for p in owned {
        end(p);
    }
}

/// End every terminal (app exit): the Claude Code ones are asked to exit, all together, and get
/// the same time to before everything is killed, with what every terminal started.
pub fn shutdown_all() {
    // (an update runs this on a runtime worker, and the host is told by a task)
    crate::rt::may_block(end_all);
}

fn end_all() {
    // The terminal host does the same with its own, at the same time.
    host::quit();
    let (hosted, all): (Vec<Arc<Pty>>, Vec<Arc<Pty>>) = PTYS.lock().drain().map(|(_, p)| p).partition(|p| p.close.is_some());
    all.iter().chain(&hosted).for_each(|p| p.flow.drain());
    let claude: Vec<Arc<Pty>> = all.iter().filter(|p| p.info.lock().agent).cloned().collect();
    let asks: Vec<_> = claude.iter().cloned().map(|p| std::thread::spawn(move || ask_to_exit(&p))).collect();
    for a in asks {
        let _ = a.join();
    }
    wait_exits(&claude, Instant::now() + CLAUDE_EXIT);
    // One wait for all of them: the app is quitting. Also the sessions of programs that just
    // exited: their exit watchers' SIGKILL would come after the app is gone.
    let procs: Vec<_> = all.iter().filter_map(|p| p.pid).flat_map(super::procs::of_session).collect();
    for p in &all {
        if !p.exited.load(std::sync::atomic::Ordering::SeqCst) {
            kill(p);
        }
    }
    super::procs::end(&procs, QUIT_GRACE);
    host::ends();
}

// ---------------------------------------------------------------- for the terminal host's own side (host/server.rs)

/// No terminal runs, and no program of a closed one is still being ended.
pub(super) fn none_left() -> bool {
    PTYS.lock().is_empty() && ENDING.load(std::sync::atomic::Ordering::SeqCst) == 0
}

/// Raw input, from the thread that passes it on: it waits while the program isn't reading (DevCat
/// was already told the input went out, so none may be dropped). An error: the terminal is closed.
pub(super) fn type_in(id: &str, data: &[u8]) -> AppResult<()> {
    let pty = get(id)?;
    while pty.input.is_full(data.len()) && !pty.input.is_closed() && !pty.exited.load(std::sync::atomic::Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(50));
    }
    pty.input.send(data)
}

/// DevCat answers for the new terminal `id`.
pub(super) fn watched(id: &str) {
    if let Ok(p) = get(id) {
        p.flow.ack(0);
    }
}

/// DevCat attached: `show` it every terminal with its output so far; it answers for them from here on.
pub(super) fn watch_again(show: impl Fn(PtyInfo, Option<u32>, &[u8], u64)) {
    let mut all: Vec<Arc<Pty>> = PTYS.lock().values().cloned().collect();
    all.sort_by_key(|p| p.info.lock().started_at);
    for p in all {
        let info = p.info.lock().clone();
        p.flow.attach(|data, end| show(info, p.pid, data, end));
    }
}

/// DevCat is gone: the programs go on without waiting for it.
pub(super) fn nobody_watches() {
    let all: Vec<Arc<Pty>> = PTYS.lock().values().cloned().collect();
    all.iter().for_each(|p| p.flow.detach());
}

/// Give the window `label` the terminals `ids` that were taken over: it shows them. (One that a phone started
/// still belongs to no window.) Oldest first.
pub(crate) fn give(ids: &[String], label: &str) -> Vec<PtyInfo> {
    let mut v: Vec<PtyInfo> = vec![];
    for p in PTYS.lock().iter().filter(|(id, _)| ids.contains(id)).map(|(_, p)| p) {
        if let Some(o) = p.owner.lock().as_mut() {
            *o = label.to_string();
        }
        v.push(p.info.lock().clone());
    }
    v.sort_by_key(|i| i.started_at);
    v
}

#[cfg(all(test, unix))]
mod tests {
    #[cfg(unix)]
    #[test]
    fn codex_starts_without_its_shared_server() {
        let with = |l: &[&str]| {
            let mut args: Vec<String> = l.iter().map(|s| s.to_string()).collect();
            without_daemon(&mut args);
            args.join(" ")
        };
        assert_eq!(with(&[]), "--no-daemon");
        assert_eq!(with(&["-m", "gpt", "--yolo"]), "--no-daemon -m gpt --yolo");
        assert_eq!(with(&["resume", "s-1"]), "resume --no-daemon s-1");
        assert_eq!(with(&["--yolo", "fork"]), "--yolo fork --no-daemon");
        for left in [&["exec", "go"][..], &["login"], &["--remote", "unix://"], &["--remote=ws://x"], &["resume", "--no-daemon"]] {
            assert_eq!(with(left), left.join(" "), "{left:?}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_older_codex_is_not_given_the_flag() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("devcat-codex-help-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, help, knows) in [("new", "      --no-daemon  Run without", true), ("old", "Usage: codex", false)] {
            let p = dir.join(name);
            std::fs::write(&p, format!("#!/bin/sh\necho '{help}'\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(has_no_daemon(&p.to_string_lossy()).await, knows, "{name}");
        }
        assert!(!has_no_daemon(&dir.join("none").to_string_lossy()).await);
        std::fs::remove_dir_all(dir).unwrap();
    }

    use super::*;
    use crate::claude::runner::tests::channel_sink;

    #[test]
    fn the_session_an_agent_starts_on() {
        let a = |l: &[&str]| session_arg(&l.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(a(&["--settings", "{}", "--resume", "s1"]).as_deref(), Some("s1"));
        assert_eq!(a(&["--session-id", "s2", "--model", "opus"]).as_deref(), Some("s2"));
        // the picker (`--resume` alone), or no session named
        assert_eq!(a(&["--resume"]), None);
        assert_eq!(a(&["--resume", "--model"]), None);
        assert_eq!(a(&["--model", "opus"]), None);
        // every agent that can go on with a session, with a connection's own arguments before it
        for kind in &crate::ai::AiKind::BUILT_IN {
            let mut args = vec!["--verbose".to_string()];
            args.extend(crate::ai::history::resume_args(*kind, "s-1"));
            assert_eq!(session_arg(&args).as_deref(), (args.len() > 1).then_some("s-1"), "{kind:?}");
        }
        assert_eq!(a(&["resume", "--last"]), None);
        assert_eq!(a(&["-c", "echo resume it"]), None);
    }

    #[tokio::test]
    async fn a_running_agent_says_its_session() {
        let (sink, _rx) = channel_sink();
        // (`cat` stands for codex: it isn't Claude Code, and it waits)
        let args = ["-c", "cat", "codex", "resume", "x-1"].map(String::from).to_vec();
        let id = open(sink, "/tmp", Some("sh".into()), args, vec![], 80, 24, "phone:Test").await.unwrap();
        let i = info(&id).unwrap();
        assert_eq!((i.agent, i.session.as_deref()), (false, Some("x-1")));
        pty_close(id).await.unwrap();
    }

    async fn collect_until_exit(rx: &mut tokio::sync::mpsc::UnboundedReceiver<(&'static str, serde_json::Value)>) -> (String, serde_json::Value) {
        let mut out = Vec::new();
        loop {
            let (e, v) = tokio::time::timeout(Duration::from_secs(10), rx.recv()).await.expect("timeout").expect("closed");
            match e {
                "pty-output" => out.extend(base64::engine::general_purpose::STANDARD.decode(v["data"].as_str().unwrap()).unwrap()),
                "pty-exit" => return (String::from_utf8_lossy(&out).into_owned(), v["code"].clone()),
                _ => {}
            }
        }
    }

    #[tokio::test]
    async fn runs_program_and_reports_exit() {
        let (sink, mut rx) = channel_sink();
        let id = open(sink, "/tmp", Some("sh".into()), vec!["-c".into(), "printf hi-$TERM-$DEVCAT_T; exit 3".into()], vec![("DEVCAT_T".into(), "x1".into())], 80, 24, "desktop").await.unwrap();
        pty_resize(id.clone(), 100, 30).await.unwrap();
        let (out, code) = collect_until_exit(&mut rx).await;
        assert!(out.contains("hi-xterm-256color-x1"), "{out:?}");
        assert_eq!(code, 3);
        assert!(pty_write(id, "x".into()).await.is_err(), "closed after exit");
    }

    #[tokio::test]
    async fn interactive_input_and_close() {
        let (sink, mut rx) = channel_sink();
        let id = open(sink, "/tmp", Some("cat".into()), vec![], vec![], 80, 24, "phone:Test").await.unwrap();
        assert!(list().iter().any(|i| i.id == id && i.origin == "phone:Test" && i.program == "cat" && !i.agent));
        pty_write(id.clone(), "ping\r".into()).await.unwrap();
        let mut seen = String::new();
        let mut last_end = 0;
        while !seen.contains("ping") {
            let (e, v) = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.unwrap().unwrap();
            if e == "pty-output" {
                last_end = v["end"].as_u64().unwrap();
                seen.push_str(&String::from_utf8_lossy(&base64::engine::general_purpose::STANDARD.decode(v["data"].as_str().unwrap()).unwrap()));
            }
        }
        assert!(String::from_utf8_lossy(&scrollback(&id).unwrap()).contains("ping"));
        // a window attaching now gets the screen so far, and where in the output it stands
        let a = attach_snapshot(&id).unwrap();
        assert!(a.info.id == id && a.info.origin == "phone:Test" && a.end >= last_end);
        assert!(String::from_utf8_lossy(&base64::engine::general_purpose::STANDARD.decode(&a.data).unwrap()).contains("ping"));
        pty_close(id.clone()).await.unwrap();
        let (_, code) = collect_until_exit(&mut rx).await;
        assert_ne!(code, 0);
        assert!(pty_resize(id, 10, 10).await.is_err());
    }

    /// A program that doesn't read its input: typing more never blocks (it did, on the app's async
    /// threads, until none was left), and the terminal still closes.
    #[cfg(unix)]
    #[tokio::test]
    async fn typing_into_a_program_that_does_not_read() {
        let (sink, mut rx) = channel_sink();
        let id = open(sink, "/tmp", Some("sleep".into()), vec!["600".into()], vec![], 80, 24, "desktop").await.unwrap();
        let typing = async {
            for _ in 0..20 {
                pty_write(id.clone(), "a line of a long paste\r".repeat(2000)).await.unwrap();
            }
            assert!(pty_write(id.clone(), "x".repeat(MAX_WAITING)).await.is_err(), "kept without end");
            pty_close(id.clone()).await.unwrap();
            collect_until_exit(&mut rx).await
        };
        tokio::time::timeout(Duration::from_secs(20), typing).await.expect("blocked");
    }

    /// A password-only session against a real host: the terminal logs in with the saved password,
    /// nothing typed but "yes" to an unknown host key (and the jump host's password, the same one).
    /// DEVCAT_SSH_PASSWORD_TEST="host port user password [user@jumphost:port]".
    #[cfg(unix)]
    #[tokio::test]
    #[ignore]
    async fn saved_password_logs_in() {
        let Ok(spec) = std::env::var("DEVCAT_SSH_PASSWORD_TEST") else { return };
        let p: Vec<&str> = spec.split_whitespace().collect();
        let data = std::env::temp_dir().join(format!("devcat-pwtest-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&data).unwrap();
        let conn = json!([{ "id": "pwtest", "name": "Password box", "kind": "ssh", "host": p[0], "port": p[1].parse::<u16>().unwrap(), "user": p[2], "options": { "jump": p.get(4) }, "readOnly": false }]);
        std::fs::write(data.join("connections.json"), conn.to_string()).unwrap();
        crate::state::init(data.clone());
        crate::secrets::set("pwtest:password", p[3]).unwrap();
        let (sink, mut rx) = channel_sink();
        let id = open(sink, "ssh://devcat-pwtest/~", None, vec![], vec![], 100, 30, "desktop").await.unwrap();
        let mut out = String::new();
        let deadline = Instant::now() + Duration::from_secs(20);
        while !out.contains("$ ") && Instant::now() < deadline {
            if let Ok(Some((e, v))) = tokio::time::timeout(Duration::from_secs(1), rx.recv()).await {
                if e == "pty-output" {
                    out.push_str(&String::from_utf8_lossy(&base64::engine::general_purpose::STANDARD.decode(v["data"].as_str().unwrap()).unwrap()));
                    if out.trim_end().ends_with("[fingerprint])?") {
                        pty_write(id.clone(), "yes\r".into()).await.unwrap();
                    }
                    let jump_user = p.get(4).and_then(|j| j.split(':').next());
                    if jump_user.is_some_and(|j| out.ends_with(&format!("{j}'s password: "))) {
                        pty_write(id.clone(), format!("{}\r", p[3])).await.unwrap();
                    }
                }
            }
        }
        let _ = pty_close(id).await;
        assert!(out.contains("$ "), "no shell prompt: {out:?}");
    }

    /// Resolves the real claude binary (free: --version only).
    #[tokio::test]
    #[ignore]
    async fn real_claude_version() {
        let (sink, mut rx) = channel_sink();
        open(sink, "/tmp", Some("claude".into()), vec!["--version".into()], vec![], 80, 24, "desktop").await.unwrap();
        let (out, code) = collect_until_exit(&mut rx).await;
        println!("{out:?} {code}");
        assert!(out.contains("Claude Code") && code == 0);
    }

    /// Waits for "pid=<n>" in the terminal's output.
    async fn helper_pid(rx: &mut tokio::sync::mpsc::UnboundedReceiver<(&'static str, serde_json::Value)>) -> String {
        let mut seen = String::new();
        loop {
            if let Some(p) = seen.split("pid=").nth(1).and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next()).filter(|p| !p.is_empty() && seen.contains(&format!("pid={p};"))) {
                return p.to_string();
            }
            let (e, v) = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.expect("timeout").expect("closed");
            if e == "pty-output" {
                seen.push_str(&String::from_utf8_lossy(&base64::engine::general_purpose::STANDARD.decode(v["data"].as_str().unwrap()).unwrap()));
            }
        }
    }

    fn gone_soon(pid: &str) -> bool {
        let alive = || std::process::Command::new("kill").args(["-0", pid]).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
        let until = Instant::now() + Duration::from_secs(5);
        while alive() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        !alive()
    }

    #[tokio::test]
    async fn closing_ends_what_the_program_started() {
        let (sink, mut rx) = channel_sink();
        // a helper that ignores the hangup and SIGTERM, like a server that doesn't notice
        let script = "sh -c 'trap \"\" HUP TERM; exec sleep 300' & echo \"pid=$!;\"; wait";
        let id = open(sink, "/tmp", Some("sh".into()), vec!["-c".into(), script.into()], vec![], 80, 24, "desktop").await.unwrap();
        let helper = helper_pid(&mut rx).await;
        pty_close(id).await.unwrap();
        assert!(gone_soon(&helper), "helper {helper} outlived its closed terminal");
    }

    #[tokio::test]
    async fn an_exited_program_leaves_nothing_running() {
        let (sink, mut rx) = channel_sink();
        // the program starts a helper and exits without it (Claude Code's MCP server after /exit);
        // the helper ignores the hangup the terminal gives it then
        let script = "sh -c 'trap \"\" HUP; exec sleep 300' & echo \"pid=$!;\"; sleep 0.3; exit 0";
        open(sink, "/tmp", Some("sh".into()), vec!["-c".into(), script.into()], vec![], 80, 24, "desktop").await.unwrap();
        let helper = helper_pid(&mut rx).await;
        assert!(gone_soon(&helper), "helper {helper} outlived the program that started it");
    }

    #[tokio::test]
    async fn a_program_waits_for_its_window_and_every_byte_arrives() {
        const ALL: usize = 8_000_000;
        let (sink, mut rx) = channel_sink();
        let script = format!("sleep 0.5; head -c {ALL} /dev/zero | tr '\\0' x");
        let id = open(sink, "/tmp", Some("sh".into()), vec!["-c".into(), script], vec![], 80, 24, "desktop").await.unwrap();
        pty_ack(id.clone(), Some(0)).await.unwrap();
        let len = |v: &serde_json::Value| base64::engine::general_purpose::STANDARD.decode(v["data"].as_str().unwrap()).unwrap().len();
        let mut got = 0;
        // the window answers nothing: the output stops, the program is still there
        while let Ok(Some((e, v))) = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await {
            assert_eq!(e, "pty-output", "it ended with a full window");
            got += len(&v);
        }
        assert!(got as u64 > super::super::flow::HIGH && got < super::super::flow::HIGH as usize + 64 * 1024, "{got} bytes on their way");
        assert!(info(&id).is_ok());
        pty_ack(id.clone(), Some(got as u64)).await.unwrap();
        loop {
            let (e, v) = tokio::time::timeout(Duration::from_secs(20), rx.recv()).await.expect("stuck").unwrap();
            if e == "pty-exit" {
                break;
            }
            got += len(&v);
            assert_eq!(v["end"], got, "in order, without a gap");
            pty_ack(id.clone(), Some(got as u64)).await.unwrap();
        }
        assert_eq!(got, ALL);
    }

    #[tokio::test]
    async fn a_windows_terminals_are_found_again_and_handed_over() {
        let (sink, _rx) = channel_sink();
        let id = open(sink, "/tmp", Some("cat".into()), vec![], vec![], 80, 24, "desktop").await.unwrap();
        *get(&id).unwrap().owner.lock() = Some("found-1".into());
        assert_eq!(owned_by("found-1").iter().map(|i| i.id.clone()).collect::<Vec<_>>(), std::slice::from_ref(&id));
        assert!(owned_by("found-2").is_empty());
        hand_over("found-1", "found-2");
        // the old window closes: its terminals went to the new one
        close_owned_by("found-1");
        assert_eq!(owned_by("found-2").len(), 1);
        assert!(info(&id).is_ok());
        close_owned_by("found-2");
        assert!(info(&id).is_err());
    }

    #[tokio::test]
    async fn rejects_bad_cwd() {
        let (sink, _rx) = channel_sink();
        assert!(open(sink, "/definitely/not/here", None, vec![], vec![], 80, 24, "desktop").await.is_err());
    }

    fn me_at_box() -> LoginPrompt {
        LoginPrompt { dests: vec!["me@box".into(), "me@10.0.0.5".into()], key: Some("/Users/me/.ssh/id_ed25519".into()) }
    }

    #[test]
    fn spots_the_sessions_login_prompt_only() {
        let p = me_at_box();
        assert!(p.matches("me@10.0.0.5's password: "));
        assert!(p.matches("Warning: Permanently added 'x' (ED25519) to the list of known hosts.\r\n(me@box) Password:"));
        assert!(p.matches("Enter passphrase for key '/Users/me/.ssh/id_ed25519': "));
        assert!(p.matches("(me@box) Password for me@CORP.EXAMPLE: "));
        // a Windows console: colours, a title, the cursor moved instead of a newline
        assert!(p.matches("\x1b[?25l\x1b[2J\x1b[m\x1b[HWarning: added\x1b[2;1Hme@box's password: \x1b]0;ssh.exe\x07\x1b[?25h"));
        for other in [
            "(me@box) New password: ",
            "Password:",
            "[sudo] password for me: ",
            "Enter password: ",
            "me@box:~$ su\r\nPassword: ",
            "Are you sure you want to continue connecting (yes/no/[fingerprint])? ",
            "password: hunter2 was rejected\r\nme@box:~$ ",
            // A jump host asking: it must not get the target's password.
            "me@bastion's password: ",
            "(ops@bastion) Password:",
            "Enter passphrase for key '/Users/me/.ssh/other': ",
        ] {
            assert!(!p.matches(other), "{other}");
        }
        assert!(!LoginPrompt::default().matches("me@box's password: "));
    }

    #[test]
    fn autopass_answers_once_and_only_early() {
        let t0 = Instant::now();
        let prompt = b"me@box's password: ";
        let pass = || AutoPass::new(Some("s3cret".into()), me_at_box());
        let mut a = pass();
        assert_eq!(a.feed(b"Warning: Permanently added '[box]:22' to known hosts.\r\n", t0, false), None);
        assert_eq!(a.feed(prompt, t0, false).as_deref(), Some("s3cret\r"));
        assert_eq!(a.feed(b"Permission denied, please try again.\r\nme@box's password: ", t0, false), None, "never twice");

        let mut late = pass();
        assert_eq!(late.feed(prompt, t0 + AUTOPASS_WINDOW + Duration::from_secs(1), false), None);
        assert_eq!(late.feed(prompt, t0, false), None, "gone once the window passed");

        let mut chatty = pass();
        assert_eq!(chatty.feed(&vec![b'x'; AUTOPASS_BYTES + 1], t0, false), None);
        assert_eq!(chatty.feed(prompt, t0, false), None, "gone after the login output");

        let mut typed = pass();
        assert_eq!(typed.feed(prompt, t0, true), None, "the user is typing it");
        assert_eq!(typed.feed(prompt, t0, false), None);

        let mut jump = pass();
        assert_eq!(jump.feed(b"me@bastion's password: ", t0, false), None, "not the jump host's");

        // First connection: typing "yes" at the host key question keeps it armed.
        let mut first = pass();
        assert_eq!(first.feed(b"The authenticity of host 'box' can't be established.\r\nAre you sure you want to continue connecting (yes/no/[fingerprint])? ", t0, false), None);
        for echo in [&b"y"[..], b"e", b"s"] {
            assert_eq!(first.feed(echo, t0, true), None);
        }
        assert_eq!(first.feed(b"\r\nWarning: Permanently added 'box' to the list of known hosts.\r\n", t0, true), None);
        assert_eq!(first.feed(prompt, t0, false).as_deref(), Some("s3cret\r"));
        // …but typing anything once the question is gone still disarms it.
        let mut after = pass();
        after.feed(b"Are you sure you want to continue connecting (yes/no/[fingerprint])? ", t0, false);
        after.feed(b"yes\r\nWarning: Permanently added 'box'.\r\n", t0, true);
        assert_eq!(after.feed(b"x", t0, true), None);
        assert_eq!(after.feed(prompt, t0, false), None);

        // A jump host's password (or a one-time code) typed by the user first.
        let mut jumped = pass();
        assert_eq!(jumped.feed(b"me@bastion's password: ", t0, false), None);
        assert_eq!(jumped.feed(b"\r\n", t0, true), None);
        assert_eq!(jumped.feed(b"(me@box) Verification code: ", t0, false), None);
        assert_eq!(jumped.feed(b"\r\nme@box's ", t0, true), None, "split across batches");
        assert_eq!(jumped.feed(b"password: ", t0, false).as_deref(), Some("s3cret\r"));

        assert_eq!(AutoPass::new(None, me_at_box()).feed(prompt, t0, false), None);
    }

    #[test]
    fn terminal_replies_arent_typing() {
        for reply in ["\x1b[12;1R", "\x1b[I", "\x1b[O", "\x1b[?1;2c", "\x1b[>0;276;0c", "\x1b[?2004;2$y", "\x1b]11;rgb:1e1e/1e1e/1e1e\x07", "\x1b[1;1R\x1b[I"] {
            assert!(is_terminal_reply(reply), "{reply:?}");
        }
        for typed in ["", "a", "yes\r", "\x1b[A", "\x1b", "\x1bv", "\x03", "\x1b[200~text\x1b[201~", "\x1b[12;1Rx"] {
            assert!(!is_terminal_reply(typed), "{typed:?}");
        }
    }

    #[test]
    fn detects_claude() {
        assert!(is_claude(Some("claude")) && is_claude(Some("/opt/homebrew/bin/claude")));
        assert!(!is_claude(None) && !is_claude(Some("codex")));
    }
}
