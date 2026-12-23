//! The terminal host: a process of its own that holds the terminals, so that they (and the agents in them)
//! survive DevCat's process dying (#250). Off unless the user turns it on (Settings → Terminals). Off, or when
//! the host can't be used, terminals run in DevCat's own process as always.
//!
//! - **The host** (`server.rs`) is this same program run as `--terminal-host <folder>`, in a session of its own.
//!   It runs `pty.rs` as the app does. On Windows it runs from a copy with another name (`program`): the
//!   installer ends every `devcat.exe` and couldn't replace one that runs.
//! - **DevCat** (`client.rs`) gives `pty.rs` a terminal that looks like a local one. Everything else (windows,
//!   phones, output that waits for a slow window, the memory guard) doesn't know the difference.
//! - **DevCat dies**: the host keeps the terminals. The next DevCat finds `host.json`, takes them over with
//!   their screens and shows them in its first window (`page_crash::page_recover`). A host that doesn't answer
//!   then is asked again until it does (`page_crash::page_adopted`).
//! - **Quit, an update, a closed tab or window** end terminals as always: the host does it, also when DevCat is
//!   killed meanwhile. A quit also ends a host that wasn't taken over yet.
//! - **Nothing is left behind**: the host exits `IDLE` after its last terminal, and ends the terminals itself
//!   when no DevCat came for `ALONE`, on SIGTERM, or when `host.json` is no longer its own.
//! - **Claude Code's hooks** post to the host, whose address stays the same; it passes them on.
//! - **Another version**: `PROTOCOL` tells. The first messages (`Hello` to `Welcome`) never change, so any
//!   DevCat can tell any host to end. One that speaks the same protocol is used, and replaced by this DevCat's
//!   own once it has no terminals.
//!
//! Terminals on an SSH host stay in DevCat's process: the VPN or tunnel they need and the saved password that
//! is typed for them live there, and would die with it anyway.
//!
//! Who can reach the host can run programs as the user. So: only this user (`os.rs`), only with the token in
//! `host.json` (each side proves that it knows it, neither sends it), and nothing of it is a phone command
//! (`remote/dispatch.rs` reaches a hosted terminal only as any other, through `pty.rs`). A DevCat that runs as
//! administrator (Windows) starts none: the user's other programs could reach it, and change the copy it runs.
pub mod client;
mod os;
mod server;
#[cfg(all(test, unix))]
mod tests;

use super::pty::PtyInfo;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub(in crate::claude) use client::{Fail, open};
pub use client::{adopted, ends, init, quit, ready, wanted};
pub use server::{is_host, main};

/// Raise it when `ToHost`, `ToApp` or what they mean changes.
const PROTOCOL: u32 = 1;
fn protocol() -> u32 {
    #[cfg(all(test, unix))]
    if let Some(p) = tests::pretend("PROTOCOL") {
        return p.parse().unwrap();
    }
    PROTOCOL
}

fn version() -> String {
    #[cfg(all(test, unix))]
    if let Some(v) = tests::pretend("VERSION") {
        return v;
    }
    env!("DEVCAT_VERSION").into()
}

/// A host without terminals exits after this long.
const IDLE: Duration = Duration::from_secs(30);
/// Terminals no DevCat came back for are ended after this long.
const ALONE: Duration = Duration::from_secs(24 * 3600);
/// How long either side waits for the other's part of the greeting.
const GREETING: Duration = Duration::from_secs(5);
/// Longest message: of someone who hasn't proved to know the token yet, and after.
const SMALL: usize = 4096;
const LARGE: usize = 64 * 1024 * 1024;

/// `<data>/terminal-host/host.json`, only for the user: where the host listens, and the token.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct RunFile {
    endpoint: String,
    token: String,
    idle_ms: u64,
    alone_ms: u64,
}

fn run_file(dir: &Path) -> PathBuf {
    dir.join("host.json")
}

/// None: there is none. An error says nothing about the host (the file couldn't be read just now).
fn read_run_file(dir: &Path) -> io::Result<Option<RunFile>> {
    match std::fs::read(run_file(dir)) {
        Ok(b) => Ok(Some(serde_json::from_slice(&b)?)),
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Write `v` to `path` in one step, readable only by the user.
fn write_private(path: &Path, v: &impl Serialize) -> io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(&tmp)?.write_all(&serde_json::to_vec(v)?)?;
    std::fs::rename(tmp, path)
}

// ---------------------------------------------------------------- the greeting (never changes)

#[derive(Serialize, Deserialize)]
struct Hello {
    protocol: u32,
    version: String,
    nonce: String,
}

#[derive(Serialize, Deserialize)]
struct Challenge {
    protocol: u32,
    version: String,
    nonce: String,
    /// Proves that the host knows the token.
    proof: String,
}

#[derive(Serialize, Deserialize)]
struct Answer {
    /// Proves that DevCat knows the token.
    proof: String,
    /// "attach", or "end": end every terminal and exit.
    want: String,
}

#[derive(Serialize, Deserialize)]
struct Welcome {
    /// Why not: "busy" (another DevCat is attached), "protocol".
    refused: Option<String>,
    terminals: usize,
}

fn nonce() -> String {
    hex::encode(crate::remote::store::random_bytes::<32>())
}

/// What the side called `who` sends to show that it knows `token`, without sending it.
fn proof(token: &str, who: &str, app_nonce: &str, host_nonce: &str) -> String {
    crate::notify::hooks::token_for(token.as_bytes(), &format!("{who}|{app_nonce}|{host_nonce}"))
}

fn proves(given: &str, token: &str, who: &str, app_nonce: &str, host_nonce: &str) -> bool {
    crate::remote::constant_time_eq(given.as_bytes(), proof(token, who, app_nonce, host_nonce).as_bytes())
}

// ---------------------------------------------------------------- after it (`PROTOCOL`)

/// A program to start in a terminal: exactly what the app would have started itself.
#[derive(Serialize, Deserialize)]
struct Spec {
    info: PtyInfo,
    argv: Vec<String>,
    cwd: Option<String>,
    /// The whole environment (the host's own is the one of the DevCat that started it).
    env: Vec<(String, String)>,
    /// It reports through DevCat's Claude Code hook: the host puts its own address in.
    hook: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "t")]
enum ToHost {
    Open { req: u64, spec: Box<Spec> },
    /// Base64.
    Write { id: String, data: String },
    Resize { id: String, cols: u16, rows: u16 },
    /// DevCat has taken the output up to `end` (`Flow::ack`).
    Ack { id: String, end: u64 },
    Close { id: String },
    /// DevCat quits: end every terminal and exit.
    End,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "t")]
enum ToApp {
    Opened { req: u64, pid: Option<u32> },
    /// The program can't be started.
    Failed { req: u64, error: String },
    /// The host is about to exit: start another.
    Leaving { req: u64 },
    /// A terminal that runs already, with its output so far (base64). Its `Output` follows.
    Terminal { info: PtyInfo, pid: Option<u32>, data: String, end: u64, agent: Option<Value> },
    /// Every `Terminal` was sent.
    Attached,
    Output { id: String, data: String, end: u64 },
    Exit { id: String, code: Option<u32> },
    /// A Claude Code hook of terminal `id` came at `at` (ms).
    Hook { id: String, hook: Value, at: i64 },
}

// ---------------------------------------------------------------- messages: length (4 bytes, big endian), JSON

async fn send(w: &mut (impl AsyncWrite + Unpin), v: &impl Serialize) -> io::Result<()> {
    let body = serde_json::to_vec(v)?;
    let len = u32::try_from(body.len()).ok().filter(|l| *l as usize <= LARGE).ok_or_else(|| io::Error::other("message too long"))?;
    let mut out = Vec::with_capacity(body.len() + 4);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&body);
    w.write_all(&out).await?;
    w.flush().await
}

async fn receive<T: DeserializeOwned>(r: &mut (impl AsyncRead + Unpin), longest: usize) -> io::Result<T> {
    let len = r.read_u32().await? as usize;
    if len > longest {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "message too long"));
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body).await?;
    Ok(serde_json::from_slice(&body)?)
}

/// `receive` of a part of the greeting.
async fn greeting<T: DeserializeOwned>(r: &mut (impl AsyncRead + Unpin)) -> io::Result<T> {
    tokio::time::timeout(GREETING, receive(r, SMALL)).await.map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?
}

fn b64(data: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(data)
}

fn unb64(data: &str) -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(data).unwrap_or_default()
}
