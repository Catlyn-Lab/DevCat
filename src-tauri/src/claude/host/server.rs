//! The host's side (see `mod.rs`): one DevCat at a time, its terminals in `pty.rs`.
use super::*;
use crate::claude::flow::Outlet;
use crate::claude::pty;
use crate::events::Sink;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use tokio::sync::{Notify, mpsc::UnboundedSender};

static HOST: AtomicBool = AtomicBool::new(false);

/// Is this process the terminal host?
pub fn is_host() -> bool {
    HOST.load(Ordering::Relaxed)
}

/// The DevCat that is attached. What waits here is bounded by each terminal's `Flow`.
static CLIENT: Mutex<Option<UnboundedSender<ToApp>>> = Mutex::new(None);
/// Input on its way to each terminal: a program that doesn't read holds up only its own.
static INPUT: Lazy<Mutex<HashMap<String, std::sync::mpsc::Sender<Vec<u8>>>>> = Lazy::new(Default::default);
/// The host is going to exit: nothing is started any more.
static LEAVING: Mutex<bool> = Mutex::new(false);
static LEAVE: Notify = Notify::const_new();
/// Since when no DevCat is attached.
static ALONE_SINCE: Lazy<Mutex<Instant>> = Lazy::new(|| Mutex::new(Instant::now()));

fn tell(msg: ToApp) {
    if let Some(c) = CLIENT.lock().as_ref() {
        let _ = c.send(msg);
    }
}

/// The terminals' events, for DevCat.
fn sink() -> Sink {
    Arc::new(|event, v| {
        let id = v["id"].as_str().unwrap_or_default().to_string();
        match event {
            "pty-output" => tell(ToApp::Output { id, data: v["data"].as_str().unwrap_or_default().to_string(), end: v["end"].as_u64().unwrap_or(0) }),
            "pty-exit" => {
                INPUT.lock().remove(&id);
                tell(ToApp::Exit { id, code: v["code"].as_u64().map(|c| c as u32) });
            }
            _ => {}
        }
    })
}

/// `devcat --terminal-host <folder>`.
pub fn main(dir: &Path) -> i32 {
    HOST.store(true, Ordering::Relaxed);
    crate::crashlog::install();
    let Ok(Some(run)) = read_run_file(dir) else {
        eprintln!("DevCat starts its terminal host itself.");
        return 2;
    };
    let code = crate::rt::block_on(stay(dir, &run));
    os::remove_endpoint(&run.endpoint);
    if mine(dir, &run) == Some(true) {
        let _ = std::fs::remove_file(run_file(dir));
    }
    code
}

/// Does `host.json` say this host, so that a later DevCat can find it? None: it can't be read just now.
fn mine(dir: &Path, run: &RunFile) -> Option<bool> {
    read_run_file(dir).ok().map(|r| r.is_some_and(|r| r.token == run.token))
}

async fn stay(dir: &Path, run: &RunFile) -> i32 {
    let mut listener = match os::Listener::bind(&run.endpoint) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("DevCat's terminal host can't listen: {e}");
            return 1;
        }
    };
    crate::notify::hooks::forward_to(|id, hook, at| tell(ToApp::Hook { id: id.into(), hook: hook.clone(), at }));
    if let Err(e) = crate::notify::hooks::start().await {
        eprintln!("agent hooks listener failed: {e}");
    }
    Lazy::force(&ALONE_SINCE);
    let (idle, alone) = (Duration::from_millis(run.idle_ms), Duration::from_millis(run.alone_ms));
    let mut tick = tokio::time::interval((idle / 4).clamp(Duration::from_millis(50), Duration::from_secs(5)));
    let mut used = Instant::now();
    let mut signals = std::pin::pin!(signalled());
    loop {
        tokio::select! {
            c = listener.accept() => match c {
                Ok(c) => {
                    let token = run.token.clone();
                    // (whoever doesn't know the token is only dropped)
                    tokio::spawn(async move { let _ = serve(c, &token).await; });
                }
                // out of file descriptors, say
                Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
            },
            _ = tick.tick() => {
                if !pty::none_left() {
                    used = Instant::now();
                }
                let left_alone = CLIENT.lock().is_none() && (ALONE_SINCE.lock().elapsed() >= alone || mine(dir, run) == Some(false));
                if left_alone || used.elapsed() >= idle {
                    // (`open` holds the lock while it starts a program)
                    let mut leaving = LEAVING.lock();
                    if left_alone || pty::none_left() {
                        *leaving = true;
                        break;
                    }
                }
            }
            _ = LEAVE.notified() => break,
            _ = &mut signals => break,
        }
    }
    *LEAVING.lock() = true;
    let _ = tokio::task::spawn_blocking(pty::shutdown_all).await;
    // tabs closed just before: their programs still get the time a closed tab gives them
    let until = Instant::now() + Duration::from_secs(8);
    while !pty::none_left() && Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    0
}

#[cfg(unix)]
async fn signalled() {
    use tokio::signal::unix::{SignalKind, signal};
    let (Ok(mut term), Ok(mut int), Ok(mut hup)) = (signal(SignalKind::terminate()), signal(SignalKind::interrupt()), signal(SignalKind::hangup())) else {
        return std::future::pending().await;
    };
    tokio::select! { _ = term.recv() => {}, _ = int.recv() => {}, _ = hup.recv() => {} }
}

#[cfg(not(unix))]
async fn signalled() {
    std::future::pending().await
}

/// While DevCat is attached. However that ends, its terminals go on without it.
struct Attached;

impl Drop for Attached {
    fn drop(&mut self) {
        // (before the next DevCat can attach)
        pty::nobody_watches();
        *ALONE_SINCE.lock() = Instant::now();
        *CLIENT.lock() = None;
    }
}

async fn serve(s: os::Stream, token: &str) -> io::Result<()> {
    let (mut r, mut w) = tokio::io::split(s);
    let hello: Hello = greeting(&mut r).await?;
    let nonce = nonce();
    let c = Challenge { protocol: protocol(), version: version(), proof: proof(token, "host", &hello.nonce, &nonce), nonce };
    send(&mut w, &c).await?;
    let a: Answer = greeting(&mut r).await?;
    if !proves(&a.proof, token, "app", &hello.nonce, &c.nonce) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<ToApp>();
    let refused = {
        let mut client = CLIENT.lock();
        if client.is_some() {
            Some("busy")
        } else if a.want == "end" {
            None
        } else if a.want != "attach" || hello.protocol != protocol() {
            Some("protocol")
        } else {
            *client = Some(tx.clone());
            None
        }
    };
    // (only then: dropping it detaches the DevCat that is attached)
    let attached = (refused.is_none() && a.want == "attach").then(|| Attached);
    send(&mut w, &Welcome { refused: refused.map(str::to_string), terminals: pty::list().len() }).await?;
    if refused.is_none() && a.want == "end" {
        LEAVE.notify_one();
        // the connection closes when the host is gone
        let _ = receive::<Value>(&mut r, SMALL).await;
        return std::future::pending().await;
    }
    let Some(_attached) = attached else { return Ok(()) };
    pty::watch_again(|info, pid, data, end| {
        let (id, agent) = (info.id.clone(), crate::notify::hooks::export(&info.id));
        let _ = tx.send(ToApp::Terminal { info, pid, data: b64(data), end, agent });
        // (it ended just now: its `Exit` may have gone out before this)
        if pty::info(&id).is_err() {
            let _ = tx.send(ToApp::Exit { id, code: None });
        }
    });
    let _ = tx.send(ToApp::Attached);
    let writer = tokio::spawn(async move {
        while let Some(m) = rx.recv().await {
            send(&mut w, &m).await?;
        }
        io::Result::Ok(())
    });
    let r = obey(&mut r, &tx).await;
    writer.abort();
    r
}

/// Do what DevCat says until it's gone.
async fn obey(r: &mut (impl AsyncRead + Unpin), tx: &UnboundedSender<ToApp>) -> io::Result<()> {
    loop {
        match receive::<ToHost>(r, LARGE).await? {
            // (in order with a `Close` that follows)
            ToHost::Open { req, spec } => {
                let answer = tokio::task::spawn_blocking(move || open(req, *spec)).await.unwrap_or_else(|e| ToApp::Failed { req, error: e.to_string() });
                let _ = tx.send(answer);
            }
            ToHost::Write { id, data } => {
                if let Some(to) = INPUT.lock().get(&id) {
                    let _ = to.send(unb64(&data));
                }
            }
            ToHost::Resize { id, cols, rows } => drop(pty::resize(&id, cols, rows)),
            ToHost::Ack { id, end } => drop(pty::pty_ack(id, Some(end)).await),
            ToHost::Close { id } => drop(pty::pty_close(id).await),
            ToHost::End => LEAVE.notify_one(),
        }
    }
}

fn open(req: u64, spec: Spec) -> ToApp {
    let leaving = LEAVING.lock();
    if *leaving {
        return ToApp::Leaving { req };
    }
    let id = spec.info.id.clone();
    let mut cmd = portable_pty::CommandBuilder::from_argv(spec.argv.into_iter().map(Into::into).collect());
    cmd.env_clear();
    for (k, v) in spec.env {
        cmd.env(k, v);
    }
    if spec.hook {
        // (without an address the hook does nothing)
        cmd.env_remove("DEVCAT_HOOK_URL");
        for (k, v) in crate::notify::hooks::launch(&id).map(|h| h.env).unwrap_or_default() {
            cmd.env(k, v);
        }
    }
    if let Some(d) = spec.cwd {
        cmd.cwd(d);
    }
    let started = match pty::Started::here(cmd, spec.info.cols, spec.info.rows) {
        Ok(s) => s,
        Err(e) => return ToApp::Failed { req, error: e.to_string() },
    };
    let pid = started.pid();
    let (to, input) = std::sync::mpsc::channel::<Vec<u8>>();
    INPUT.lock().insert(id.clone(), to);
    let typed_in = id.clone();
    std::thread::spawn(move || {
        while let Ok(data) = input.recv() {
            if pty::type_in(&typed_in, &data).is_err() {
                break;
            }
        }
    });
    let to_app = sink();
    let out = Outlet { all: to_app.clone(), taps: Arc::new(|_, _| {}), window: to_app.clone() };
    pty::start(spec.info, started, None, to_app, out, None);
    // DevCat answers for every terminal it is attached to; without it (gone just now) nothing waits
    if CLIENT.lock().is_some() {
        pty::watched(&id);
    }
    ToApp::Opened { req, pid }
}
