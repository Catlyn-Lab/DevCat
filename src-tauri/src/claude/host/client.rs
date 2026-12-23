//! DevCat's side (see `mod.rs`): starts or finds the host, and makes its terminals look like local ones.
use super::*;
use crate::claude::flow::Outlet;
use crate::claude::pty::{self, Started};
use crate::error::{AppError, AppResult};
use once_cell::sync::{Lazy, OnceCell};
use parking_lot::Mutex;
use portable_pty::{Child, ChildKiller, CommandBuilder, ExitStatus, MasterPty, PtySize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::Instant;
use tokio::sync::{mpsc::UnboundedSender, oneshot, watch};

/// The first window: it shows the terminals of the DevCat that died.
const FIRST_WINDOW: &str = "main";
/// How long a new host gets to answer (Windows looks at a program it sees for the first time).
const START: Duration = Duration::from_secs(10);
/// How long a host gets to end its terminals (`pty::shutdown_all` and tabs closed just before).
const ENDING: Duration = Duration::from_secs(12);
/// After a host that couldn't be used, new terminals don't wait for another try this long.
const RETRY: Duration = Duration::from_secs(60);
/// A host that says another DevCat uses it is asked this many times more, `AGAIN` apart.
const BUSY: u32 = 20;
const AGAIN: Duration = Duration::from_millis(100);

static DIR: OnceCell<PathBuf> = OnceCell::new();
static ON: AtomicBool = AtomicBool::new(false);
static QUIT: Lazy<watch::Sender<bool>> = Lazy::new(|| watch::Sender::new(false));
/// DevCat quits without being attached: says when the host is dealt with (`end_unattached`).
static UNATTACHED: Mutex<Option<mpsc::Receiver<()>>> = Mutex::new(None);
/// Windows: DevCat runs as administrator (see `mod.rs`).
static ELEVATED: Lazy<bool> = Lazy::new(os::elevated);
static HOST: Mutex<Option<Arc<Conn>>> = Mutex::new(None);
/// One at a time finds or starts the host.
static FINDING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static PROBLEM: Mutex<Option<(Instant, String)>> = Mutex::new(None);
/// False while the terminals of a DevCat that died are being taken over.
static READY: Lazy<watch::Sender<bool>> = Lazy::new(|| watch::Sender::new(true));
static FOUND: Mutex<Option<Found>> = Mutex::new(None);

/// What a DevCat that died left in its host.
pub struct Found {
    /// The terminals taken over.
    pub terminals: Vec<String>,
    /// How many had to be ended (another version's host).
    pub ended: usize,
}

pub(in crate::claude) enum Fail {
    /// The host can't be used: the terminal runs in this process.
    NoHost(String),
    /// The program doesn't start, here or there.
    Program(AppError),
}

struct Term {
    out: mpsc::Sender<(Vec<u8>, u64)>,
    exit: mpsc::Sender<Option<u32>>,
}

/// A terminal's output (with what `Flow` counts), and how its program ended.
type Coming = (mpsc::Receiver<(Vec<u8>, u64)>, mpsc::Receiver<Option<u32>>);

type Opened = Result<Option<u32>, Fail>;

/// The attached host.
struct Conn {
    /// None: it's gone.
    to: Mutex<Option<UnboundedSender<ToHost>>>,
    version: String,
    terms: Mutex<HashMap<String, Term>>,
    asked: Mutex<HashMap<u64, oneshot::Sender<Opened>>>,
    next: AtomicU64,
}

impl Conn {
    fn tell(&self, m: ToHost) -> io::Result<()> {
        let to = self.to.lock();
        to.as_ref().and_then(|t| t.send(m).ok()).ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "the terminal host is gone"))
    }

    fn alive(&self) -> bool {
        self.to.lock().is_some()
    }

    fn gone(&self) {
        self.to.lock().take();
        self.terms.lock().clear();
        self.asked.lock().clear();
    }

    /// Keep what comes for terminal `id`.
    fn expect(&self, id: &str) -> Coming {
        let (out, chunks) = mpsc::channel();
        let (exit, exited) = mpsc::channel();
        self.terms.lock().insert(id.to_string(), Term { out, exit });
        (chunks, exited)
    }

    /// The terminal `id` of this host, as `pty::start` takes one.
    fn terminal(self: &Arc<Self>, id: &str, (chunks, exited): Coming, pid: Option<u32>, shown: Vec<u8>) -> Started {
        let link = Link { conn: self.clone(), id: id.to_string() };
        let close = link.clone();
        Started {
            master: Box::new(link.clone()),
            reader: Box::new(Output { link: link.clone(), chunks, now: (vec![], 0), at: 0 }),
            writer: Box::new(link.clone()),
            child: Box::new(Program { link, pid, exited: Mutex::new(exited), code: None }),
            close: Some(Box::new(move || drop(close.conn.tell(ToHost::Close { id: close.id.clone() })))),
            shown,
        }
    }
}

// ---------------------------------------------------------------- a terminal of the host, as a local one

#[derive(Clone)]
struct Link {
    conn: Arc<Conn>,
    id: String,
}

impl std::fmt::Debug for Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "hosted {}", self.id)
    }
}

impl MasterPty for Link {
    fn resize(&self, s: PtySize) -> anyhow::Result<()> {
        Ok(self.conn.tell(ToHost::Resize { id: self.id.clone(), cols: s.cols, rows: s.rows })?)
    }
    fn get_size(&self) -> anyhow::Result<PtySize> {
        anyhow::bail!("not here")
    }
    fn try_clone_reader(&self) -> anyhow::Result<Box<dyn Read + Send>> {
        anyhow::bail!("not here")
    }
    fn take_writer(&self) -> anyhow::Result<Box<dyn Write + Send>> {
        Ok(Box::new(self.clone()))
    }
    #[cfg(unix)]
    fn process_group_leader(&self) -> Option<libc::pid_t> {
        None
    }
    #[cfg(unix)]
    fn as_raw_fd(&self) -> Option<std::os::fd::RawFd> {
        None
    }
    #[cfg(unix)]
    fn tty_name(&self) -> Option<PathBuf> {
        None
    }
}

impl Write for Link {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let n = data.len().min(1024 * 1024);
        self.conn.tell(ToHost::Write { id: self.id.clone(), data: b64(&data[..n]) })?;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Its output. What was read is answered for, so the program waits for a slow window as always.
struct Output {
    link: Link,
    chunks: mpsc::Receiver<(Vec<u8>, u64)>,
    now: (Vec<u8>, u64),
    at: usize,
}

impl Read for Output {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.at == self.now.0.len() {
            if self.at > 0 {
                let _ = self.link.conn.tell(ToHost::Ack { id: self.link.id.clone(), end: self.now.1 });
            }
            let Ok(next) = self.chunks.recv() else { return Ok(0) };
            (self.now, self.at) = (next, 0);
        }
        let n = buf.len().min(self.now.0.len() - self.at);
        buf[..n].copy_from_slice(&self.now.0[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

/// Its program. (Ended through `Started::close`: the host does what closing takes.)
#[derive(Debug)]
struct Program {
    link: Link,
    pid: Option<u32>,
    exited: Mutex<mpsc::Receiver<Option<u32>>>,
    code: Option<u32>,
}

impl ChildKiller for Link {
    fn kill(&mut self) -> io::Result<()> {
        self.conn.tell(ToHost::Close { id: self.id.clone() })
    }
    fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
        Box::new(self.clone())
    }
}

impl ChildKiller for Program {
    fn kill(&mut self) -> io::Result<()> {
        self.link.kill()
    }
    fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
        self.link.clone_killer()
    }
}

impl Child for Program {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        if let Ok(c) = self.exited.lock().try_recv() {
            self.code = c;
            return Ok(c.map(ExitStatus::with_exit_code));
        }
        Ok(self.code.map(ExitStatus::with_exit_code))
    }
    /// (an error: the host is gone, and the caller ends what it left)
    fn wait(&mut self) -> io::Result<ExitStatus> {
        let code = self.exited.lock().recv().ok().flatten();
        code.map(ExitStatus::with_exit_code).ok_or_else(|| io::ErrorKind::BrokenPipe.into())
    }
    fn process_id(&self) -> Option<u32> {
        self.pid
    }
    #[cfg(windows)]
    fn as_raw_handle(&self) -> Option<std::os::windows::io::RawHandle> {
        None
    }
}

// ---------------------------------------------------------------- finding and starting the host

enum Met {
    /// With the terminals that ran there already.
    Attached(Arc<Conn>, Vec<String>),
    /// It spoke another protocol, or this DevCat wanted it to end: so many terminals went with it.
    Ended(usize),
}

/// Greet the host of `run`, then attach to it or tell it to end. Nothing is taken over unless it all comes:
/// after an error (or dropped) the connection is closed, and the host free for another try.
async fn meet(run: &RunFile, end: bool) -> io::Result<Met> {
    let timed_out = |_| io::Error::from(io::ErrorKind::TimedOut);
    let s = tokio::time::timeout(GREETING, os::connect(&run.endpoint)).await.map_err(timed_out)??;
    let (mut r, mut w) = tokio::io::split(s);
    let nonce = nonce();
    send(&mut w, &Hello { protocol: protocol(), version: version(), nonce: nonce.clone() }).await?;
    let c: Challenge = greeting(&mut r).await?;
    if !proves(&c.proof, &run.token, "host", &nonce, &c.nonce) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "something else answers for the terminal host"));
    }
    let end = end || c.protocol != protocol();
    send(&mut w, &super::Answer { proof: proof(&run.token, "app", &nonce, &c.nonce), want: if end { "end" } else { "attach" }.into() }).await?;
    let welcome: Welcome = greeting(&mut r).await?;
    if let Some(why) = welcome.refused {
        return Err(io::Error::new(io::ErrorKind::ResourceBusy, if why == "busy" { "another DevCat uses the terminal host".into() } else { why }));
    }
    if end {
        let _ = tokio::time::timeout(ENDING, receive::<Value>(&mut r, SMALL)).await;
        return Ok(Met::Ended(welcome.terminals));
    }
    let (to, mut out) = tokio::sync::mpsc::unbounded_channel::<ToHost>();
    let mut first = vec![];
    let all = async {
        loop {
            match receive::<ToApp>(&mut r, LARGE).await? {
                ToApp::Attached => return io::Result::Ok(()),
                m => first.push(m),
            }
        }
    };
    tokio::time::timeout(START, all).await.map_err(timed_out)??;
    let conn = Arc::new(Conn { to: Mutex::new(Some(to)), version: c.version, terms: Default::default(), asked: Default::default(), next: AtomicU64::new(1) });
    crate::rt::spawn(async move {
        while let Some(m) = out.recv().await {
            if send(&mut w, &m).await.is_err() {
                break;
            }
        }
    });
    let mut ran = vec![];
    for m in first {
        if let ToApp::Terminal { info, .. } = &m {
            ran.push(info.id.clone());
        }
        heard(&conn, m);
    }
    let c = conn.clone();
    crate::rt::spawn(async move {
        while let Ok(m) = receive::<ToApp>(&mut r, LARGE).await {
            heard(&c, m);
        }
        c.gone();
    });
    Ok(Met::Attached(conn, ran))
}

fn heard(conn: &Arc<Conn>, m: ToApp) {
    let answer = |req: u64, a: Opened| {
        if let Some(to) = conn.asked.lock().remove(&req) {
            let _ = to.send(a);
        }
    };
    match m {
        ToApp::Opened { req, pid } => answer(req, Ok(pid)),
        ToApp::Failed { req, error } => answer(req, Err(Fail::Program(AppError::msg(error)))),
        ToApp::Leaving { req } => answer(req, Err(Fail::NoHost("the terminal host was about to exit".into()))),
        ToApp::Terminal { info, pid, data, end: _, agent } => {
            if let Some(a) = agent {
                crate::notify::hooks::restore(a);
            }
            let started = conn.terminal(&info.id, conn.expect(&info.id), pid, unb64(&data));
            // (a phone's terminal belongs to no window, as before)
            let owner = (info.origin == "desktop").then(|| FIRST_WINDOW.to_string());
            pty::start(info, started, None, crate::events::sink(), Outlet::everywhere(crate::events::sink()), owner);
        }
        ToApp::Attached => {}
        ToApp::Output { id, data, end } => {
            if let Some(t) = conn.terms.lock().get(&id) {
                let _ = t.out.send((unb64(&data), end));
            }
        }
        // (the reader gets what is left, then the end)
        ToApp::Exit { id, code } => {
            if let Some(t) = conn.terms.lock().remove(&id) {
                let _ = t.exit.send(code);
            }
        }
        ToApp::Hook { id, hook, at } => drop(crate::rt::spawn(crate::notify::hooks::came(&id, &hook, at))),
    }
}

/// This program, as the host runs it. Windows: a copy with another name in the data folder, since the installer
/// ends every program called like the app and has to replace its file. Copies of other versions are removed
/// once no host runs from them.
fn program(dir: &Path) -> io::Result<PathBuf> {
    let me = std::env::current_exe()?;
    if cfg!(windows) { copy_of(&me, dir, &version()) } else { Ok(me) }
}

pub(super) fn copy_of(me: &Path, dir: &Path, version: &str) -> io::Result<PathBuf> {
    const NAME: &str = "devcat-terminals-";
    let copy = dir.join(format!("{NAME}{version}{}", std::env::consts::EXE_SUFFIX));
    for old in std::fs::read_dir(dir)?.flatten() {
        if old.file_name().to_string_lossy().starts_with(NAME) && old.path() != copy {
            // (one that still runs can't be removed on Windows: next time)
            let _ = std::fs::remove_file(old.path());
        }
    }
    if !same(&copy, me).unwrap_or(false) {
        let part = dir.join(format!("{NAME}{}.part", std::process::id()));
        std::fs::copy(me, &part)?;
        std::fs::rename(&part, &copy)?;
    }
    Ok(copy)
}

/// Do both files hold the same bytes?
fn same(a: &Path, b: &Path) -> io::Result<bool> {
    let (a, b) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut x, mut y) = (vec![], vec![]);
    loop {
        (x.clear(), y.clear());
        (&a).take(1024 * 1024).read_to_end(&mut x)?;
        (&b).take(1024 * 1024).read_to_end(&mut y)?;
        if x != y || x.is_empty() {
            return Ok(x == y);
        }
    }
}

fn launch(exe: &Path, dir: &Path) -> io::Result<std::process::Child> {
    use std::process::Stdio;
    #[cfg(not(all(test, unix)))]
    let mut c = std::process::Command::new(exe);
    #[cfg(not(all(test, unix)))]
    c.arg("--terminal-host").arg(dir);
    #[cfg(all(test, unix))]
    let mut c = super::tests::host_command(exe, dir);
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.current_dir("/");
        // Its own session: what ends DevCat's process group (launchd, a terminal) doesn't reach it.
        // SAFETY: setsid is async-signal-safe.
        unsafe {
            c.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Not CREATE_NEW_PROCESS_GROUP: it turns Ctrl+C off, also for every program started from there. The
        // console a development build runs in doesn't reach the host anyway: NO_WINDOW gives it another.
        const NO_WINDOW: u32 = 0x0800_0000;
        const BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        c.current_dir(dir);
        // Out of a job that ends its processes together, where the job allows it.
        if let Ok(child) = c.creation_flags(NO_WINDOW | BREAKAWAY_FROM_JOB).spawn() {
            return Ok(child);
        }
        c.creation_flags(NO_WINDOW);
    }
    c.spawn()
}

/// Nobody listens there any more.
fn is_stale(e: &io::Error) -> bool {
    matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused)
}

async fn start_host(dir: &Path) -> io::Result<Arc<Conn>> {
    os::private_dir(dir)?;
    let run = RunFile { endpoint: os::new_endpoint(dir)?, token: nonce(), idle_ms: IDLE.as_millis() as u64, alone_ms: ALONE.as_millis() as u64 };
    #[cfg(all(test, unix))]
    let run = super::tests::hurry(run);
    let at = dir.to_path_buf();
    let exe = tokio::task::spawn_blocking(move || program(&at)).await.map_err(io::Error::other)??;
    write_private(&run_file(dir), &run)?;
    let mut child = launch(&exe, dir)?;
    let until = Instant::now() + START;
    let r = loop {
        match meet(&run, false).await {
            Ok(Met::Attached(c, _)) => break Ok(c),
            Ok(Met::Ended(_)) => break Err(io::Error::other("the terminal host is another version")),
            Err(e) if !is_stale(&e) || Instant::now() > until => break Err(e),
            Err(_) => {}
        }
        if let Ok(Some(code)) = child.try_wait() {
            break Err(io::Error::other(format!("the terminal host ended ({code})")));
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    if r.is_err() {
        let _ = child.kill();
        let _ = std::fs::remove_file(run_file(dir));
        os::remove_endpoint(&run.endpoint);
    }
    // (so it isn't left as a zombie while this DevCat goes on)
    std::thread::spawn(move || child.wait());
    r
}

/// The host `host.json` names, if there is one.
fn named(dir: &Path) -> io::Result<Option<RunFile>> {
    match read_run_file(dir) {
        // (it is written in one step: nobody finds that host any more, and it ends itself once another is named)
        Err(e) if matches!(e.kind(), io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof) => Ok(None),
        r => r,
    }
}

/// Attach to the host that runs in `dir`, if there is one. Its terminals are DevCat's then, and the page is told.
async fn find(dir: &Path) -> io::Result<Option<Arc<Conn>>> {
    let Some(run) = named(dir)? else { return Ok(None) };
    let met = tokio::select! {
        m = meet(&run, false) => m,
        _ = quits() => return Err(io::Error::other("DevCat quits")),
    };
    match met {
        Ok(Met::Attached(c, terminals)) => {
            *HOST.lock() = Some(c.clone());
            PROBLEM.lock().take();
            if !terminals.is_empty() {
                tell_page(Found { terminals, ended: 0 });
            }
            Ok(Some(c))
        }
        Ok(Met::Ended(ended)) => {
            if ended > 0 {
                tell_page(Found { terminals: vec![], ended });
            }
            Ok(None)
        }
        // it was killed, and its terminals with it
        Err(e) if is_stale(&e) => {
            forget(dir, &run);
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// `host.json` no longer names the host of `run` (which ends itself then, should it still run).
fn forget(dir: &Path, run: &RunFile) {
    let _ = std::fs::remove_file(run_file(dir));
    os::remove_endpoint(&run.endpoint);
}

/// A page that starts asks by itself (`page_recover`); one that was there already is told to (`page_adopted`).
fn tell_page(f: Found) {
    *FOUND.lock() = Some(f);
    crate::events::emit("terminals-adopted", ());
}

async fn host() -> io::Result<Arc<Conn>> {
    let _one = FINDING.lock().await;
    let dir = DIR.get().ok_or(io::ErrorKind::NotFound)?;
    let now = HOST.lock().clone();
    if let Some(c) = now.filter(|c| c.alive()) {
        // a DevCat before an update started it: its last terminal is gone, so now this version's takes over
        if c.version == version() || !c.terms.lock().is_empty() {
            return Ok(c);
        }
        end(&c).await;
    }
    let c = match find(dir).await? {
        Some(c) => c,
        None if *QUIT.borrow() => return Err(io::Error::other("DevCat quits")),
        None => start_host(dir).await?,
    };
    *HOST.lock() = Some(c.clone());
    PROBLEM.lock().take();
    if *QUIT.borrow() {
        let _ = c.tell(ToHost::End);
        return Err(io::Error::other("DevCat quits"));
    }
    Ok(c)
}

async fn end(c: &Conn) {
    let _ = c.tell(ToHost::End);
    let until = Instant::now() + ENDING;
    while c.alive() && Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

// ---------------------------------------------------------------- for the rest of DevCat

/// `<data>/terminal-host.json`.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    on: bool,
}

fn settings_file(dir: &Path) -> PathBuf {
    dir.with_extension("json")
}

/// The app starts (never `devcat serve`): read the setting, and take over the terminals of a DevCat that died,
/// also when the setting is off by now.
pub fn init(data: &Path) {
    let dir = data.join("terminal-host");
    let s: Settings = std::fs::read(settings_file(&dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    ON.store(s.on, Ordering::Relaxed);
    let left = run_file(&dir).exists();
    let _ = DIR.set(dir);
    if left {
        READY.send_replace(false);
        crate::rt::spawn(async {
            take_over().await;
            READY.send_replace(true);
        });
    }
}

/// Until the host answers, is gone, or another DevCat turns out to use it. The first page waits for the first try.
async fn take_over() {
    let Some(dir) = DIR.get() else { return };
    let mut busy = 0;
    loop {
        let found = {
            let _one = FINDING.lock().await;
            // (a new terminal may have found it meanwhile)
            if HOST.lock().as_ref().is_some_and(|c| c.alive()) {
                return;
            }
            find(dir).await
        };
        let Err(e) = found else { return };
        if *QUIT.borrow() {
            return;
        }
        if e.kind() == io::ErrorKind::ResourceBusy {
            // (the host may still be finding out that the DevCat before is gone)
            busy += 1;
            if busy > BUSY {
                failed(&e);
                return;
            }
            tokio::time::sleep(AGAIN).await;
            continue;
        }
        busy = 0;
        failed(&e);
        READY.send_replace(true);
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(2)) => {}
            _ = quits() => return,
        }
    }
}

fn failed(e: &io::Error) -> String {
    let why = e.to_string();
    let was = PROBLEM.lock().replace((Instant::now(), why.clone()));
    if was.is_none_or(|w| w.1 != why) {
        eprintln!("Terminals run in DevCat's own process: {why}");
    }
    why
}

/// What a DevCat that died left behind was found. Said once.
pub fn adopted() -> Option<Found> {
    FOUND.lock().take()
}

/// Until the terminals of a DevCat that died are back (at once when there were none).
pub async fn ready() {
    let mut r = READY.subscribe();
    let _ = tokio::time::timeout(START + ENDING, r.wait_for(|r| *r)).await;
}

/// Should a new terminal run in the host?
pub fn wanted() -> bool {
    ON.load(Ordering::Relaxed) && DIR.get().is_some() && !*QUIT.borrow() && !*ELEVATED
}

/// Start `cmd` in the host.
pub(in crate::claude) async fn open(info: &PtyInfo, cmd: &CommandBuilder) -> Result<Started, Fail> {
    if let Some((_, why)) = PROBLEM.lock().as_ref().filter(|p| p.0.elapsed() < RETRY) {
        return Err(Fail::NoHost(why.clone()));
    }
    let mut last = String::new();
    // (twice: a host without terminals may exit just now)
    for _ in 0..2 {
        let conn = host().await.map_err(|e| Fail::NoHost(failed(&e)))?;
        let argv = cmd.get_argv().iter().map(|a| a.to_str().map(str::to_string)).collect::<Option<Vec<_>>>();
        let cwd = cmd.get_cwd().map(|d| d.to_str().map(str::to_string));
        let (Some(argv), Some(cwd)) = (argv, cwd.map_or(Some(None), |d| d.map(Some))) else {
            return Err(Fail::NoHost("the program's name or folder is not UTF-8".into()));
        };
        let spec = Spec {
            info: info.clone(),
            argv,
            cwd,
            env: cmd.iter_full_env_as_str().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            hook: cmd.get_env("DEVCAT_HOOK_URL").is_some(),
        };
        let req = conn.next.fetch_add(1, Ordering::Relaxed);
        let (tx, answer) = oneshot::channel();
        conn.asked.lock().insert(req, tx);
        // (known before its first output comes)
        let coming = conn.expect(&info.id);
        let sent = conn.tell(ToHost::Open { req, spec: Box::new(spec) });
        let answer = match sent {
            Ok(()) => tokio::time::timeout(START, answer).await,
            Err(e) => {
                last = e.to_string();
                conn.terms.lock().remove(&info.id);
                continue;
            }
        };
        match answer {
            Ok(Ok(Ok(pid))) => return Ok(conn.terminal(&info.id, coming, pid, vec![])),
            Ok(Ok(Err(Fail::Program(e)))) => {
                conn.terms.lock().remove(&info.id);
                return Err(Fail::Program(e));
            }
            Ok(Ok(Err(Fail::NoHost(e)))) => {
                last = e;
                // it exits: the next round starts another
                end(&conn).await;
            }
            Ok(Err(_)) => last = "the terminal host is gone".into(),
            Err(_) => {
                // (if it still starts there, it's closed at once)
                let _ = conn.tell(ToHost::Close { id: info.id.clone() });
                conn.terms.lock().remove(&info.id);
                return Err(Fail::NoHost(failed(&io::Error::other("the terminal host does not answer"))));
            }
        }
        conn.terms.lock().remove(&info.id);
    }
    Err(Fail::NoHost(failed(&io::Error::other(last))))
}

async fn quits() {
    let _ = QUIT.subscribe().wait_for(|q| *q).await;
}

/// DevCat quits: tell the host to end its terminals and itself, also when it wasn't taken over (yet). `ends`
/// waits for it.
pub fn quit() {
    let Some(dir) = DIR.get() else { return };
    QUIT.send_replace(true);
    if HOST.lock().as_ref().is_some_and(|c| c.tell(ToHost::End).is_ok()) {
        return;
    }
    // (locked: it's being found or started just now)
    if FINDING.try_lock().is_err() || run_file(dir).exists() {
        let (done, wait) = mpsc::channel();
        *UNATTACHED.lock() = Some(wait);
        crate::rt::spawn(async move {
            end_unattached(dir).await;
            let _ = done.send(());
        });
    }
}

/// End the host `host.json` names, unless another DevCat uses it.
async fn end_unattached(dir: &Path) {
    let _one = FINDING.lock().await;
    let now = HOST.lock().clone();
    if let Some(c) = now.filter(|c| c.alive()) {
        return end(&c).await;
    }
    let Ok(Some(run)) = named(dir) else { return };
    for _ in 0..=BUSY {
        match meet(&run, true).await {
            Ok(_) => return,
            Err(e) if e.kind() == io::ErrorKind::ResourceBusy => tokio::time::sleep(AGAIN).await,
            // gone, or it doesn't answer: then it ends itself as soon as it goes on
            Err(_) => return forget(dir, &run),
        }
    }
}

pub fn ends() {
    let until = Instant::now() + ENDING;
    let unattached = UNATTACHED.lock().take();
    if let Some(done) = unattached {
        let _ = done.recv_timeout(ENDING);
    }
    let Some(c) = HOST.lock().take() else { return };
    while c.alive() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Settings → Terminals.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    on: bool,
    /// Terminals that run in the host now.
    terminals: usize,
    /// Why terminals run in DevCat's own process although it's on.
    problem: Option<String>,
}

fn status() -> Status {
    let terminals = HOST.lock().as_ref().map_or(0, |c| c.terms.lock().len());
    let on = ON.load(Ordering::Relaxed);
    let problem = if on && *ELEVATED { Some("DevCat runs as administrator".into()) } else { PROBLEM.lock().as_ref().map(|p| p.1.clone()) };
    Status { on, terminals, problem }
}

#[cfg(feature = "gui")]
#[tauri::command]
pub async fn terminal_host_status() -> Status {
    status()
}

/// For the terminals opened from now on; the ones that run stay where they are.
#[cfg(feature = "gui")]
#[tauri::command]
pub async fn terminal_host_set(on: bool) -> AppResult<Status> {
    let dir = DIR.get().ok_or_else(|| AppError::msg("DevCat is still starting"))?;
    write_private(&settings_file(dir), &Settings { on })?;
    ON.store(on, Ordering::Relaxed);
    PROBLEM.lock().take();
    Ok(status())
}

#[cfg(all(test, unix))]
pub(super) fn hosted_for_test() -> usize {
    status().terminals
}

#[cfg(all(test, unix))]
pub(super) async fn meet_for_test(run: &RunFile) -> io::Result<()> {
    meet(run, false).await.map(drop)
}
