//! Computers: other computers' DevCat this one drives (a terminal there, shown as a tab here).
//! The desktop is a client of the same protocol DevCat Mobile uses (`crates/remote-client`): it pairs
//! with a pairing link, connects as a device and asks the computer to run `pty_*` calls. Nothing new
//! is accepted on the other side: pairing, approval, Full / Read-only, revoke and every refusal are
//! the phone dispatcher's (`remote/dispatch.rs`). See `docs/remote-computers.md`.
//!
//! The client has its **own key**, `<data>/computers/key` (0600), not the host key in
//! `<data>/remote/`: the host's "reset identity" mustn't unpair this computer from its computers, and
//! the other side can revoke this computer as a client without touching it as a host.
//!
//! Window events (never re-emitted under their own names: a remote `pty-output` must not reach the
//! local terminals' listener, a remote `remote-pty-opened` must not open a local tab):
//!   `computer-event` ({ computer, event, payload }), `computer-conn` ({ computer, state:
//!   connecting|online|offline, error?, denied }), `computer-pair` ({ stage, hostName }),
//!   `computer-path` ({ computer, path }), `computer-open-failed` ({ computer, path, error }: a file an
//!   agent there sent couldn't open here), `computer-note-open` ({ computer, open }: the user clicked a
//!   notification from there).
//!
//! Two events of the other computer are handled here, not only passed to the window: `open-file`
//! (an agent there opened a file: this computer fetches a copy, `open_copy`) and `agent-notify` (an
//! agent there finished or needs the user: a notification of this computer's OS, `on_note`).
use crate::error::{AppError, AppResult};
use devcat_remote_client::client::{Client, Hello, Sink};
use devcat_remote_client::store::{Machine, Store};
use once_cell::sync::OnceCell;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// What this computer may ask another one to run. Terminals, the folder picker's lists and the
/// Claude Code connections to pick from: a bug or a bad page in this window can't drive anything
/// else the other computer would allow a phone. `ai_sessions` lists a folder's past chats of every
/// coding agent there, `ai_conversation` is one as text with its secrets hidden there (that computer
/// gives both to full-access devices only); `claude_sessions` is the list of a DevCat there that has
/// no `ai_sessions` yet. The raw transcripts (`claude_transcript`, and a session's sub-agents') stay out.
pub const CALLS: &[&str] = &[
    "pty_open", "pty_attach", "pty_detach", "pty_write", "pty_resize", "pty_close", "agents", "home_dir", "list_projects", "claude_projects", "claude_sessions", "ai_sessions", "ai_conversation", "fs_list", "ai_providers_list",
    // a file pasted or dropped into a terminal there: copied into its paste folder, in pieces
    "paste_dir", "fs_upload", "fs_upload_cancel",
];

/// The `paste_dir` each computer last returned: (computer, folder). `fs_upload` may write only there.
static PASTE_DIRS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

static DIR: OnceCell<PathBuf> = OnceCell::new();
static CLIENT: Mutex<Option<Arc<Client>>> = Mutex::new(None);
/// The app quits: nothing more goes to the windows.
static QUITTING: AtomicBool = AtomicBool::new(false);

/// The tabs of this app that show a terminal of another computer: (computer, pty id, view), where a
/// view is `<window label>/<tab id>`. The other computer sees one device however many windows show the
/// terminal, so it is told to stop sending (`pty_detach`) only when the last tab left it. Ending the
/// program is always a `pty_close` of its own, which only a tab the user closed asks for: nothing
/// here ends one (not a closed window, not the app that quits).
#[derive(Default)]
struct Views(Vec<(String, String, String)>);

impl Views {
    fn add(&mut self, computer: &str, pty: &str, view: &str) {
        let v = (computer.to_string(), pty.to_string(), view.to_string());
        if !self.0.contains(&v) {
            self.0.push(v);
        }
    }
    fn count(&self, computer: &str, pty: &str) -> usize {
        self.0.iter().filter(|(c, p, _)| c == computer && p == pty).count()
    }
    /// `view` stopped showing the terminal. True when no other tab here shows it.
    fn leave(&mut self, computer: &str, pty: &str, view: &str) -> bool {
        self.0.retain(|(c, p, v)| !(c == computer && p == pty && v == view));
        self.count(computer, pty) == 0
    }
    /// The program ended: nothing shows it.
    fn ended(&mut self, computer: &str, pty: &str) {
        self.0.retain(|(c, p, _)| !(c == computer && p == pty));
    }
    fn forget(&mut self, computer: &str) {
        self.0.retain(|(c, ..)| c != computer);
    }
    /// A window closed: the terminals nothing here shows any more.
    fn window_closed(&mut self, label: &str) -> Vec<(String, String)> {
        let of = format!("{label}/");
        let mut gone: Vec<(String, String)> = self.0.iter().filter(|(.., v)| v.starts_with(&of)).map(|(c, p, _)| (c.clone(), p.clone())).collect();
        self.0.retain(|(.., v)| !v.starts_with(&of));
        gone.sort();
        gone.dedup();
        gone.retain(|(c, p)| self.count(c, p) == 0);
        gone
    }
}

static VIEWS: Mutex<Views> = Mutex::new(Views(Vec::new()));

pub fn init(data_dir: PathBuf) {
    let _ = DIR.set(data_dir.join("computers"));
    // old copies go at start (a file opened only once is never "next fetch"'s business)
    if let Some(d) = DIR.get() {
        let files = d.join("files");
        std::thread::spawn(move || prune_copies(&files, None, COPY_TTL, COPY_CAP));
    }
}

/// The client events as window events (see the module doc).
pub(crate) fn translate(kind: &str, v: Value) -> Option<(&'static str, Value)> {
    let computer = v["id"].clone();
    Some(match kind {
        "m-conn" => ("computer-conn", json!({ "computer": computer, "state": v["state"], "error": v["error"], "denied": v["denied"] })),
        "m-event" => ("computer-event", json!({ "computer": computer, "event": v["event"], "payload": v["payload"] })),
        "m-path" => ("computer-path", json!({ "computer": computer, "path": v["path"] })),
        "m-pair" => ("computer-pair", v),
        _ => return None,
    })
}

fn window_sink() -> Sink {
    Arc::new(|kind, v| {
        if QUITTING.load(Ordering::Relaxed) {
            return;
        }
        if kind == "m-event" {
            let computer = v["id"].as_str().unwrap_or_default();
            match v["event"].as_str().unwrap_or_default() {
                "open-file" => return on_open_file(computer, &v["payload"]),
                "agent-notify" => on_note(computer, &v["payload"]),
                _ => {}
            }
        }
        let Some((event, payload)) = translate(kind, v) else { return };
        // To the windows only: not through `events::emit`, whose taps hand events to phones.
        #[cfg(feature = "gui")]
        if let Some(app) = crate::events::app() {
            use tauri::Emitter;
            let _ = app.emit(event, payload);
        }
        #[cfg(not(feature = "gui"))]
        let _ = (event, payload);
    })
}

fn hello() -> Hello {
    Hello { name: crate::remote::this_computer(), platform: std::env::consts::OS.to_string(), app_version: env!("CARGO_PKG_VERSION").to_string() }
}

/// The client, made on first use (so the key file isn't created for someone who never uses Computers).
fn client() -> AppResult<Arc<Client>> {
    let mut g = CLIENT.lock();
    if let Some(c) = g.as_ref() {
        c.set_name(hello().name);
        return Ok(c.clone());
    }
    let dir = DIR.get().ok_or_else(|| AppError::msg("Computers isn't initialized"))?.clone();
    let c = Client::new(Arc::new(Store::with_key_file(dir, "key")), window_sink(), hello()).map_err(AppError::msg)?;
    *g = Some(c.clone());
    Ok(c)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerInfo {
    pub id: String,
    /// The name the user gave it here, else the one it reports.
    pub name: String,
    pub host_name: String,
    pub os: String,
    pub app_version: String,
    /// What it granted this computer: "full" | "readonly".
    pub access: String,
    pub last_seen: Option<i64>,
    pub online: bool,
}

fn info(m: &Machine, online: &[String]) -> ComputerInfo {
    ComputerInfo {
        id: m.id.clone(),
        name: m.alias.clone().filter(|a| !a.trim().is_empty()).unwrap_or_else(|| m.name.clone()),
        host_name: m.name.clone(),
        os: m.os.clone(),
        app_version: m.app_version.clone(),
        access: m.access.clone(),
        last_seen: m.last_seen,
        online: online.contains(&m.id),
    }
}

fn list(c: &Client, store: &Store) -> Vec<ComputerInfo> {
    let online = c.online();
    store.machines().iter().map(|m| info(m, &online)).collect()
}

/// Whether anything is paired (read without making the client, so no key file is created before).
fn any_paired() -> AppResult<bool> {
    let dir = DIR.get().ok_or_else(|| AppError::msg("Computers isn't initialized"))?.clone();
    Ok(!Store::with_key_file(dir, "key").machines().is_empty())
}

/// The app quits: the connections close, so each computer gives its terminals their own size back at
/// once. The programs keep running there: only a tab the user closes ends one.
pub async fn shutdown() {
    QUITTING.store(true, Ordering::Relaxed);
    let Some(c) = CLIENT.lock().clone() else { return };
    let online = c.online();
    for id in &online {
        c.disconnect(id);
    }
    if !online.is_empty() {
        // the goodbyes leave before the process does
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// A window closed: stop showing the terminals only it showed (they keep running there).
#[cfg(feature = "gui")]
pub fn on_window_destroyed(label: &str) {
    let gone = VIEWS.lock().window_closed(label);
    let Some(c) = CLIENT.lock().clone().filter(|_| !gone.is_empty()) else { return };
    crate::rt::spawn(async move {
        for (computer, pty) in gone {
            let _ = run(&c, &VIEWS, &computer, "pty_detach", json!({ "id": pty }), None).await;
        }
    });
}

/// Connect every paired computer in the background (app start), so the status dots are right
/// before anyone calls. Failures are quiet: the dot shows them.
pub fn connect_all() {
    crate::rt::spawn(async {
        if !any_paired().unwrap_or(false) {
            return;
        }
        let Ok(c) = client() else { return };
        for m in c.store().machines() {
            let c = c.clone();
            crate::rt::spawn(async move {
                let _ = c.session(&m.id).await;
            });
        }
    });
}

#[cfg_attr(feature = "gui", tauri::command)]
pub async fn computers_list() -> AppResult<Vec<ComputerInfo>> {
    // no client (and no key file) until something is paired
    if !any_paired()? {
        return Ok(vec![]);
    }
    let c = client()?;
    Ok(list(&c, c.store()))
}

/// Pair with the computer in a pairing link (DevCat → Mobile → Copy link there). It asks its user
/// "Allow …?"; this waits for the answer (`computer-pair` reports the progress).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn computers_pair(link: String) -> AppResult<ComputerInfo> {
    let c = client()?;
    let m = c.pair(link.trim(), None).await.map_err(AppError::msg)?;
    Ok(info(&m, &c.online()))
}

/// One of the user's own computers on Tailscale, for Computers → Add a computer.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundComputer {
    name: String,
    os: String,
    ip: String,
    online: bool,
    /// Its DevCat's version; none when none answers.
    version: Option<String>,
    /// It's here already.
    paired: bool,
    /// It can be asked to pair.
    asks: bool,
    /// What to do on it first.
    problem: Option<String>,
}

/// The user's own computers on Tailscale, and whether DevCat answers there. Phones aren't computers.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn computers_find() -> AppResult<Vec<FoundComputer>> {
    use crate::remote::tailscale;
    let own = tailscale::own().await.map_err(AppError::msg)?;
    let paired: Vec<String> = if any_paired()? { client()?.store().machines().into_iter().map(|m| m.id).collect() } else { vec![] };
    let look = own.into_iter().filter(|o| matches!(o.os.as_str(), "macos" | "windows" | "linux")).map(|o| {
        let paired = &paired;
        async move {
            let who = if o.online { tailscale::who(o.ip).await } else { Err("It's offline".into()) };
            let (w, problem) = match who {
                Ok(Some(w)) if w.asks => (Some(w), None),
                Ok(w) => (w, Some("Update DevCat there, then look again".to_string())),
                Err(_) if o.online => (None, Some("No DevCat answers there: open it (or run `devcat serve`) and turn on Mobile → Remote access".to_string())),
                Err(e) => (None, Some(e)),
            };
            FoundComputer {
                paired: w.as_ref().is_some_and(|w| paired.contains(&w.id)),
                asks: problem.is_none(),
                version: w.as_ref().map(|w| w.version.clone()),
                name: w.map(|w| w.name).filter(|n| !n.is_empty()).unwrap_or(o.name),
                os: o.os,
                ip: o.ip.to_string(),
                online: o.online,
                problem,
            }
        }
    });
    Ok(futures::future::join_all(look).await)
}

/// Ask that computer to pair, without a code: both show the same number, and its user (there, or on
/// a phone paired with it) says yes. `ip` must be one [`computers_find`] gives.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn computers_ask(ip: String) -> AppResult<ComputerInfo> {
    use crate::remote::tailscale;
    let own = tailscale::own().await.map_err(AppError::msg)?;
    let o = own.iter().find(|o| o.ip.to_string() == ip).ok_or_else(|| AppError::msg("That isn't one of your computers on Tailscale"))?;
    let w = tailscale::who(o.ip).await.map_err(AppError::msg)?.filter(|w| w.asks).ok_or_else(|| AppError::msg("Update DevCat on that computer first"))?;
    // only its Tailscale address, and no relay: that computer believes only what comes from there
    let link = devcat_remote_proto::PairLink {
        id: w.id,
        code: devcat_remote_proto::ASK_CODE.into(),
        name: w.name,
        addrs: vec![format!("{}:{}", o.ip, devcat_remote_proto::DEFAULT_PORT)],
        relay: None,
        home: None,
    };
    let c = client()?;
    let m = c.pair(&link.to_url(), None).await.map_err(AppError::msg)?;
    Ok(info(&m, &c.online()))
}

#[cfg_attr(feature = "gui", tauri::command)]
pub async fn computers_rename(id: String, name: String) -> AppResult<Vec<ComputerInfo>> {
    let name: String = name.trim().chars().take(60).collect();
    let c = client()?;
    // through the client's own store: one writer of machines.json
    c.store().update(&id, |m| m.alias = Some(name).filter(|n| !n.is_empty())).map_err(AppError::msg)?;
    Ok(list(&c, c.store()))
}

/// Delete this computer's side of the pairing. The other computer still lists it: remove it there too.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn computers_forget(id: String) -> AppResult<Vec<ComputerInfo>> {
    let c = client()?;
    c.forget(&id).map_err(AppError::msg)?;
    VIEWS.lock().forget(&id);
    PASTE_DIRS.lock().retain(|(computer, _)| computer != &id);
    forget_copies(&id);
    ANNOUNCED.lock().retain(|(computer, _)| computer != &id);
    Ok(list(&c, c.store()))
}

/// Connect now (a reconnect attempt); `computer-conn` follows. Fails with the reason.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn computers_connect(id: String) -> AppResult<()> {
    client()?.session(&id).await.map(|_| ()).map_err(AppError::msg)
}

/// The name of a paired computer, and the connections and projects it shares (`conn_share.rs`): the
/// user clicked for them. Like `fs_download`, the call stays out of `CALLS`.
pub(crate) async fn shared_connections(id: &str) -> Result<(String, Value), String> {
    let c = client().map_err(|e| e.to_string())?;
    let m = c.store().machines().into_iter().find(|m| m.id == id).ok_or("That computer isn't paired")?;
    let name = info(&m, &[]).name;
    if m.access != "full" {
        return Err(format!("{name} paired this computer as read-only, and it shares its connections with full access only"));
    }
    let r = c.call(id, "connections_share", Value::Null).await.map_err(|e| {
        let e = e.as_str().map_or_else(|| e.to_string(), String::from);
        if e.contains("isn't available from a paired device") { format!("DevCat on {name} is too old for this: update it there") } else { e }
    })?;
    Ok((name, r))
}

/// The paired computers this one has full access to that are connected now: (id, name).
pub(crate) fn full_access_online() -> Vec<(String, String)> {
    if !any_paired().unwrap_or(false) {
        return vec![];
    }
    let Ok(c) = client() else { return vec![] };
    list(&c, c.store()).into_iter().filter(|m| m.online && m.access == "full").map(|m| (m.id, m.name)).collect()
}

/// Ask a paired computer something about its bots (`bots_read`, `bots_write`, `bots_sync`; what
/// each may do is `bots::from_device`'s there). Like `fs_download`, the calls stay out of `CALLS`.
pub(crate) async fn bots(id: &str, call: &str, args: Value) -> Result<Value, String> {
    let c = client().map_err(|e| e.to_string())?;
    c.call(id, call, args).await.map_err(|e| {
        let e = e.as_str().map_or_else(|| e.to_string(), String::from);
        if e.contains("isn't available from a paired device") { "DevCat on that computer is too old for bots: update it there".into() } else { e }
    })
}

/// Run an allowed call on a computer (`CALLS`). The error is what the computer said, or why it
/// couldn't be reached. `view`: the tab that opens, attaches to or leaves a terminal (`Views`).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn computers_call(id: String, cmd: String, args: Option<Value>, view: Option<String>) -> Result<Value, Value> {
    if !CALLS.contains(&cmd.as_str()) {
        return Err(json!(format!("'{cmd}' isn't something a computer can be asked to do from here")));
    }
    let args = args.unwrap_or(Value::Null);
    check_upload(&id, &cmd, &args).map_err(|e| json!(e))?;
    let c = client().map_err(|e| json!(e.to_string()))?;
    run(&c, &VIEWS, &id, &cmd, args, view.as_deref()).await
}

/// An allowed call, with the tabs that show a terminal kept in `views`.
async fn run(c: &Arc<Client>, views: &Mutex<Views>, id: &str, cmd: &str, args: Value, view: Option<&str>) -> Result<Value, Value> {
    let pty = args["id"].as_str().unwrap_or_default().to_string();
    if cmd == "pty_detach" {
        let last = view.is_none_or(|v| views.lock().leave(id, &pty, v));
        // another tab here still shows it; or there is no connection, and with it went the attach
        // (connecting again only to say goodbye would be wrong)
        if !last || !c.online().iter().any(|m| m == id) {
            return Ok(Value::Null);
        }
    }
    if let (true, Some(v)) = (cmd == "pty_attach", view) {
        // before the answer: another tab that leaves meanwhile must not detach this one
        views.lock().add(id, &pty, v);
    }
    let mut r = match c.call(id, cmd, args).await {
        Ok(r) => r,
        Err(e) => {
            if let (true, Some(v)) = (cmd == "pty_attach", view) {
                views.lock().leave(id, &pty, v);
            }
            return Err(e);
        }
    };
    match cmd {
        "paste_dir" => remember_paste_dir(id, &r),
        "pty_open" => {
            if let (Some(pty), Some(v)) = (r["id"].as_str(), view) {
                views.lock().add(id, pty, v);
            }
        }
        "pty_close" => views.lock().ended(id, &pty),
        // how many tabs here show each terminal (`tabsHere`): closing one of two asks first
        "agents" => {
            let views = views.lock();
            for t in r["terminals"].as_array_mut().into_iter().flatten() {
                let n = views.count(id, t["id"].as_str().unwrap_or_default());
                t["tabsHere"] = json!(n);
            }
        }
        _ => {}
    }
    Ok(r)
}

/// `fs_upload` writes a file on the other computer, so this window may use it only the way a terminal
/// paste does: into the folder that computer named with `paste_dir`, never over a file that is there.
/// Without this a bad page in the window could write any file on the paired computer.
fn check_upload(computer: &str, cmd: &str, args: &Value) -> Result<(), String> {
    if cmd != "fs_upload" && cmd != "fs_upload_cancel" {
        return Ok(());
    }
    if args["overwrite"].as_bool() == Some(true) {
        return Err("A file copied to another computer can't replace a file there".into());
    }
    let dir = args["dir"].as_str().unwrap_or("");
    let known = PASTE_DIRS.lock().iter().any(|(c, d)| c == computer && d == dir);
    if !known || dir.is_empty() {
        return Err("Files can only be copied to the paste folder of that computer".into());
    }
    Ok(())
}

fn remember_paste_dir(computer: &str, result: &Value) {
    if let Some(d) = result.as_str().filter(|d| !d.is_empty()) {
        let mut dirs = PASTE_DIRS.lock();
        dirs.retain(|(c, _)| c != computer);
        dirs.push((computer.to_string(), d.to_string()));
    }
}

/// The largest file of this computer that may be copied to another one (the most DevCat Mobile's
/// transfers allow: `mobile/src/lib/transfer.ts` `BROWSER_MAX`; its uploads have no limit of their own).
pub const LOCAL_MAX: u64 = 512 * 1024 * 1024;

/// `len` bytes of a regular file of THIS computer from `offset`: `{ data (base64), size, eof }`.
/// `len` 0 gives only the size. For a file dragged from DevCat's own Files tree into another
/// computer's terminal, which the tab then sends with `paste_dir` and `fs_upload`. It reads here,
/// so it is not a call to the other computer and not in `CALLS`.
pub fn read_local(path: &str, offset: u64, len: usize) -> Result<Value, String> {
    use base64::Engine;
    use std::io::{Read, Seek, SeekFrom};
    if path.starts_with("ssh://") {
        return Err("That file is on another computer, not on this one".into());
    }
    if !std::path::Path::new(path).is_absolute() {
        return Err("Use a full path".into());
    }
    crate::remote::paths::check(path).map_err(|_| "That file holds keys or credentials; DevCat doesn't copy it to another computer".to_string())?;
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let meta = f.metadata().map_err(|e| e.to_string())?;
    if meta.is_dir() {
        return Err("That's a folder, not a file".into());
    }
    if !meta.is_file() {
        return Err("That isn't a regular file".into());
    }
    let size = meta.len();
    if size > LOCAL_MAX {
        return Err(format!("That file is too large to copy (over {} MB)", LOCAL_MAX / 1024 / 1024));
    }
    f.seek(SeekFrom::Start(offset.min(size))).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    f.take(len.min(crate::remote::transfer::CHUNK_MAX) as u64).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    let eof = offset.saturating_add(buf.len() as u64) >= size;
    Ok(json!({ "data": base64::engine::general_purpose::STANDARD.encode(&buf), "size": size, "eof": eof }))
}

/// A piece of a local file for a terminal on another computer (`read_local`).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn computers_read_local(path: String, offset: u64, len: usize) -> Result<Value, String> {
    tokio::task::spawn_blocking(move || read_local(&path, offset, len)).await.map_err(|e| e.to_string())?
}

/// What this computer's clipboard holds for a terminal on another computer: copied files (their
/// paths: the tab sends them with `computers_read_local`), else an image (`kind` "image": `data`
/// base64, `name`), else null. Read here, in Rust, like every other clipboard read of the app.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn computers_clipboard() -> Result<Value, String> {
    let files = crate::claude::clipboard::clipboard_file_paths().await.map_err(|e| e.to_string())?;
    if !files.is_empty() {
        return Ok(json!({ "kind": "files", "paths": files }));
    }
    use base64::Engine;
    match crate::claude::sftp::clipboard_image().await.map_err(|e| e.to_string())? {
        Some((bytes, name)) => Ok(json!({ "kind": "image", "name": name, "data": base64::engine::general_purpose::STANDARD.encode(bytes) })),
        None => Ok(Value::Null),
    }
}

// ---------------------------------------------------------------- files of the other computer
// docs/remote-computers.md, "Opening a file of the other computer". The copy is fetched here, in
// Rust, with the dispatcher's `fs_download`: that call stays out of `CALLS`, so the window can't read
// the other computer's files through `computers_call`.

/// The largest file of another computer copied here to open (the host sends no larger either).
pub const REMOTE_OPEN_MAX: u64 = crate::remote::open_file::REMOTE_OPEN_MAX;
/// One `fs_download` piece.
const PIECE: usize = 1024 * 1024;
/// `open-file` events one computer may send in a minute; more are dropped.
const OPENS_PER_MINUTE: usize = 10;
const ANNOUNCED_MAX: usize = 200;
/// Copies older than this go at the next fetch and at start.
const COPY_TTL: Duration = Duration::from_secs(24 * 3600);
/// All copies together stay under this size: the oldest go first.
const COPY_CAP: u64 = 1024 * 1024 * 1024;

/// Files each computer sent with `open-file`: (computer, path). On a read-only pairing only these open.
static ANNOUNCED: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
/// When each computer sent `open-file` lately.
static OPENS: Mutex<Vec<(String, std::time::Instant)>> = Mutex::new(Vec::new());

/// A copy of another computer's file, made to open here.
#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteCopy {
    /// The copy on this computer.
    pub path: String,
    /// Its folder (the file tab's `root`: an `.html` copy reads its assets only from there).
    pub root: String,
    pub computer: String,
    pub computer_name: String,
    /// The file's path on that computer.
    pub remote_path: String,
}

/// Note an `open-file` from `computer`. False: it sent too many in the last minute (dropped).
fn announce(computer: &str, path: &str, now: std::time::Instant) -> bool {
    {
        let mut opens = OPENS.lock();
        opens.retain(|(_, t)| now.duration_since(*t) < Duration::from_secs(60));
        if opens.iter().filter(|(c, _)| c == computer).count() >= OPENS_PER_MINUTE {
            return false;
        }
        opens.push((computer.to_string(), now));
    }
    let mut a = ANNOUNCED.lock();
    a.retain(|(c, p)| !(c == computer && p == path));
    a.push((computer.to_string(), path.to_string()));
    let extra = a.len().saturating_sub(ANNOUNCED_MAX);
    a.drain(..extra);
    true
}

/// Whether this computer may read `path` of `computer`: a file that computer sent, or any file when
/// the pairing is Full (it can run any program there anyway). The host checks the path again.
fn may_fetch(computer: &str, name: &str, path: &str, access: &str) -> Result<(), String> {
    if path.trim().is_empty() || path.len() > 4096 || path.contains('\0') {
        return Err("That isn't a file path".into());
    }
    if access == "full" || ANNOUNCED.lock().iter().any(|(c, p)| c == computer && p == path) {
        return Ok(());
    }
    Err(format!("{name} paired this computer as read-only, so only the files an agent there sends open here"))
}

/// Unicode format characters (category Cf) and line / paragraph separators: invisible, and some
/// (U+202E) make a name show as another one.
pub(crate) fn invisible(c: char) -> bool {
    matches!(c as u32,
        0x00AD | 0x0600..=0x0605 | 0x061C | 0x06DD | 0x070F | 0x08E2 | 0x180E | 0x200B..=0x200F | 0x2028..=0x202E
        | 0x2060..=0x2064 | 0x2066..=0x206F | 0xFEFF | 0xFFF9..=0xFFFB | 0x110BD | 0x110CD | 0x13430..=0x1343F
        | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A | 0xE0001 | 0xE0020..=0xE007F)
}

/// A safe local name for the copy of `remote` (the last part of the path, either separator).
pub fn copy_name(remote: &str) -> String {
    let last = remote.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last.chars().filter(|c| !c.is_control() && !invisible(*c) && !matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|')).take(120).collect();
    let clean = clean.trim().trim_end_matches(['.', ' ']).to_string();
    if clean.is_empty() || clean.chars().all(|c| c == '.') {
        return "file".into();
    }
    // names Windows keeps for devices (`nul.txt` too; `COM¹` and `CONIN$` as well)
    let stem: Vec<char> = clean.split('.').next().unwrap_or_default().trim_end().to_uppercase().chars().collect();
    let numbered = stem.len() == 4 && (stem[..3] == ['C', 'O', 'M'] || stem[..3] == ['L', 'P', 'T']) && (stem[3].is_ascii_digit() || matches!(stem[3], '¹' | '²' | '³'));
    let word: String = stem.iter().collect();
    let reserved = numbered || matches!(word.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$");
    if reserved { format!("_{clean}") } else { clean }
}

/// The folder of all copies from `computer`.
fn computer_dir(files: &std::path::Path, computer: &str) -> PathBuf {
    use sha2::Digest;
    files.join(hex::encode(&sha2::Sha256::digest(computer.as_bytes())[..8]))
}

/// The folder for the copy of `remote` of `computer`: one per file, so opening it again replaces it.
fn copy_dir(files: &std::path::Path, computer: &str, remote: &str) -> PathBuf {
    use sha2::Digest;
    let h = sha2::Sha256::digest(remote.as_bytes());
    computer_dir(files, computer).join(hex::encode(&h[..8]))
}

fn dir_size(p: &std::path::Path) -> u64 {
    std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| match e.metadata() {
        Ok(m) if m.is_dir() => dir_size(&e.path()),
        Ok(m) => m.len(),
        Err(_) => 0,
    }).sum()
}

/// Delete the copies older than `ttl`, then the oldest until all together are at most `cap` bytes
/// (never `keep`).
fn prune_copies(files: &std::path::Path, keep: Option<&std::path::Path>, ttl: Duration, cap: u64) {
    let mut units: Vec<(PathBuf, std::time::SystemTime, u64)> = Vec::new();
    for c in std::fs::read_dir(files).into_iter().flatten().flatten() {
        if !c.path().is_dir() {
            continue;
        }
        for u in std::fs::read_dir(c.path()).into_iter().flatten().flatten() {
            let at = u.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
            let old = at.elapsed().is_ok_and(|age| age > ttl);
            if old && Some(u.path().as_path()) != keep {
                let _ = std::fs::remove_dir_all(u.path());
            } else {
                units.push((u.path(), at, dir_size(&u.path())));
            }
        }
        // a computer without copies left
        let _ = std::fs::remove_dir(c.path());
    }
    units.sort_by_key(|u| u.1);
    let mut total: u64 = units.iter().map(|u| u.2).sum();
    for (path, _, size) in &units {
        if total <= cap {
            break;
        }
        if Some(path.as_path()) != keep && std::fs::remove_dir_all(path).is_ok() {
            total -= size;
        }
    }
}

/// Delete every copy of `computer` (it was forgotten).
fn forget_copies(computer: &str) {
    if let Some(d) = DIR.get() {
        let _ = std::fs::remove_dir_all(computer_dir(&d.join("files"), computer));
    }
}

/// Mark the copy as from outside, as a browser does: the OS asks before it runs it, and DevCat opens
/// it as a document only. Best effort.
fn mark_downloaded(path: &std::path::Path) {
    #[cfg(windows)]
    {
        let mut ads = path.as_os_str().to_owned();
        ads.push(":Zone.Identifier");
        let _ = std::fs::write(ads, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
    #[cfg(target_os = "macos")]
    {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = std::process::Command::new("/usr/bin/xattr").args(["-w", "com.apple.quarantine", &format!("0083;{secs:x};DevCat;")]).arg(path).output();
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = path;
}

/// Write the file `read` gives piece by piece (`read(offset)` → `{ data, size, eof }`, as
/// `fs_download` answers) to `dest`, through a hidden part file. Refuses more than `REMOTE_OPEN_MAX`.
async fn fetch_into<F, Fut>(mut read: F, dest: &std::path::Path) -> Result<u64, String>
where
    F: FnMut(u64) -> Fut,
    Fut: std::future::Future<Output = Result<Value, String>>,
{
    use base64::Engine;
    use tokio::io::AsyncWriteExt;
    let dir = dest.parent().ok_or("No folder for the copy")?;
    tokio::fs::create_dir_all(dir).await.map_err(|e| e.to_string())?;
    let name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // one part file per fetch: two fetches of one file don't write into each other
    let part = dir.join(format!(".{name}.{}.part", uuid::Uuid::new_v4().simple()));
    let too_large = || format!("That file is too large to open here (over {} MB)", REMOTE_OPEN_MAX / 1024 / 1024);
    let result = async {
        let mut f = tokio::fs::File::create(&part).await.map_err(|e| e.to_string())?;
        let mut offset = 0u64;
        loop {
            let r = read(offset).await?;
            if r["size"].as_u64().unwrap_or(0) > REMOTE_OPEN_MAX {
                return Err(too_large());
            }
            let data = base64::engine::general_purpose::STANDARD.decode(r["data"].as_str().unwrap_or_default()).map_err(|_| "The file arrived garbled; try again".to_string())?;
            offset += data.len() as u64;
            if offset > REMOTE_OPEN_MAX {
                return Err(too_large());
            }
            f.write_all(&data).await.map_err(|e| e.to_string())?;
            if r["eof"].as_bool() == Some(true) {
                break;
            }
            if data.is_empty() {
                return Err("The file changed while it was copied; try again".into());
            }
        }
        f.flush().await.map_err(|e| e.to_string())?;
        drop(f);
        // (a rename replaces an existing copy, on Windows too)
        tokio::fs::rename(&part, dest).await.map_err(|e| e.to_string())?;
        Ok(offset)
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(&part).await;
    }
    result
}

/// Copy `path` of `computer` here (`may_fetch` decides), for a file tab.
pub async fn open_copy(computer: &str, path: &str) -> Result<RemoteCopy, String> {
    let c = client().map_err(|e| e.to_string())?;
    let m = c.store().machines().into_iter().find(|m| m.id == computer).ok_or("That computer isn't paired with this one")?;
    let name = info(&m, &[]).name;
    may_fetch(computer, &name, path, &m.access)?;
    let files = DIR.get().ok_or("Computers isn't initialized")?.join("files");
    let dir = copy_dir(&files, computer, path);
    prune_copies(&files, Some(&dir), COPY_TTL, COPY_CAP);
    let dest = dir.join(copy_name(path));
    let (id, p) = (computer.to_string(), path.to_string());
    let read = |offset: u64| {
        let (c, id, p) = (c.clone(), id.clone(), p.clone());
        async move {
            c.call(&id, "fs_download", json!({ "path": p, "offset": offset, "len": PIECE })).await.map_err(|e| e.as_str().map(str::to_string).unwrap_or_else(|| e.to_string()))
        }
    };
    fetch_into(read, &dest).await?;
    mark_downloaded(&dest);
    Ok(RemoteCopy { path: dest.to_string_lossy().into_owned(), root: dir.to_string_lossy().into_owned(), computer: computer.into(), computer_name: name, remote_path: path.into() })
}

/// The window asks for a copy of a file of another computer: a path the user clicked in a terminal
/// of that computer, or Refresh in a tab that shows a copy.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn computers_open_file(id: String, path: String) -> Result<RemoteCopy, String> {
    open_copy(&id, &path).await
}

/// An agent on `computer` opened a file there (`devcat_open_file`): fetch it and open the copy.
fn on_open_file(computer: &str, payload: &Value) {
    let Some(path) = payload["path"].as_str().filter(|p| !p.is_empty()) else { return };
    if !announce(computer, path, std::time::Instant::now()) {
        return;
    }
    let (computer, path) = (computer.to_string(), path.to_string());
    crate::rt::spawn(async move {
        let r = open_copy(&computer, &path).await;
        #[cfg(feature = "gui")]
        if let Some(app) = crate::events::app() {
            use tauri::Emitter;
            let shown = r.and_then(|copy| crate::opened::show_copy(app, copy));
            if let Err(error) = shown {
                let _ = app.emit("computer-open-failed", json!({ "computer": computer, "path": path, "error": error }));
            }
        }
        #[cfg(not(feature = "gui"))]
        let _ = r;
    });
}

// ---------------------------------------------------------------- notifications from there

/// Notes already shown: (computer, boot, seq). One note reaches this computer once, however often it
/// arrives (a reconnect, two sessions with that computer).
static SEEN_NOTES: Mutex<std::collections::VecDeque<(String, String, u64)>> = Mutex::new(std::collections::VecDeque::new());

/// Notes one computer may send in a minute; more are dropped (a program there can't flood this one).
const NOTES_PER_MINUTE: usize = 20;
static NOTE_TIMES: Mutex<Vec<(String, std::time::Instant)>> = Mutex::new(Vec::new());

/// Count a note from `computer`. False: it sent too many in the last minute.
fn note_rate_ok(computer: &str, now: std::time::Instant) -> bool {
    let mut times = NOTE_TIMES.lock();
    times.retain(|(_, t)| now.duration_since(*t) < Duration::from_secs(60));
    if times.iter().filter(|(c, _)| c == computer).count() >= NOTES_PER_MINUTE {
        return false;
    }
    times.push((computer.to_string(), now));
    true
}

fn note_is_new(computer: &str, boot: &str, seq: u64) -> bool {
    let mut seen = SEEN_NOTES.lock();
    if seen.iter().any(|(c, b, s)| c == computer && b == boot && *s == seq) {
        return false;
    }
    seen.push_back((computer.to_string(), boot.to_string(), seq));
    while seen.len() > 200 {
        seen.pop_front();
    }
    true
}

/// The notification (title, body) for a note from `computer_name`, if this computer's settings want
/// it (`notify::NotifySettings`: "finished", "needs you"; "only when away" is checked by the caller).
pub fn note_text(s: &crate::notify::NotifySettings, computer_name: &str, note: &Value) -> Option<(String, String)> {
    let needs_you = note["needsYou"].as_bool().unwrap_or(false);
    let test = note["test"].as_bool().unwrap_or(false);
    if !test && !(if needs_you { s.on_input } else { s.on_done }) {
        return None;
    }
    let title: String = note["title"].as_str().unwrap_or("An agent").chars().take(200).collect();
    let body: String = note["body"].as_str().unwrap_or_default().chars().take(500).collect();
    Some((format!("{computer_name} · {title}"), body))
}

/// An agent on `computer` finished or needs the user (`agent-notify`, the note phones get): show it
/// as a notification of this computer's OS. Clicking it opens that terminal here (`computer-note-open`).
fn on_note(computer: &str, note: &Value) {
    let boot = note["boot"].as_str().unwrap_or_default();
    let Some(seq) = note["seq"].as_u64() else { return };
    if !note_is_new(computer, boot, seq) || !note_rate_ok(computer, std::time::Instant::now()) {
        return;
    }
    let s = crate::notify::load();
    let test = note["test"].as_bool().unwrap_or(false);
    if !test && s.only_when_away && crate::notify::app_focused() {
        return;
    }
    let Ok(c) = client() else { return };
    let Some(m) = c.store().machines().into_iter().find(|m| m.id == computer) else { return };
    let Some((title, body)) = note_text(&s, &info(&m, &[]).name, note) else { return };
    let click = json!({ "computer": computer, "open": note["open"] });
    crate::notify::desktop::show(title, body, click);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::server::tests::{TestBackend, free_port, tmp_store};
    use crate::remote::server::Host;
    use devcat_remote_proto::PairLink;
    use std::time::Duration;

    #[test]
    fn allowlist_and_events() {
        for c in ["pty_open", "pty_write", "pty_attach", "pty_detach", "agents", "fs_list", "claude_sessions", "ai_sessions", "ai_conversation", "paste_dir", "fs_upload", "fs_upload_cancel"] {
            assert!(CALLS.contains(&c), "{c}");
        }
        // nothing that reaches past a terminal and the pickers
        for c in ["fs_download", "fs_read", "fs_write", "ssh_connect", "db_query", "get_connection", "k8s_connect", "claude_start", "claude_transcript", "claude_subagents", "claude_subagent_transcript", "agent_open", "agent_send", "net_connect", "connections_share", "bots_read", "bots_write", "bots_sync", "pair_asks", "pair_ask_answer"] {
            assert!(!CALLS.contains(&c), "{c} must stay refused");
        }
        let (name, p) = translate("m-event", json!({ "id": "abc", "event": "pty-output", "payload": { "id": "T1" } })).unwrap();
        assert_eq!((name, p["computer"].as_str(), p["event"].as_str()), ("computer-event", Some("abc"), Some("pty-output")));
        assert_eq!(translate("m-conn", json!({ "id": "abc", "state": "online" })).unwrap().0, "computer-conn");
        assert!(translate("m-other", json!({})).is_none());
    }

    #[test]
    fn uploads_go_only_to_the_paste_folder_and_never_overwrite() {
        let up = |dir: &str, ow: bool| json!({ "dir": dir, "name": "a.png", "offset": 0, "data": "", "done": true, "overwrite": ow });
        // no paste_dir answer yet: nothing may be written
        assert!(check_upload("cx", "fs_upload", &up("/tmp/devcat-paste", false)).is_err());
        remember_paste_dir("cx", &json!("/tmp/devcat-paste"));
        assert!(check_upload("cx", "fs_upload", &up("/tmp/devcat-paste", false)).is_ok());
        assert!(check_upload("cx", "fs_upload_cancel", &json!({ "dir": "/tmp/devcat-paste", "name": "a.png" })).is_ok());
        // overwrite, another folder, a missing dir, another computer's folder
        assert!(check_upload("cx", "fs_upload", &up("/tmp/devcat-paste", true)).is_err());
        assert!(check_upload("cx", "fs_upload", &up("/home/me/.ssh", false)).is_err());
        assert!(check_upload("cx", "fs_upload", &json!({ "name": "a" })).is_err());
        assert!(check_upload("cx", "fs_upload_cancel", &json!({ "dir": "/etc", "name": "a" })).is_err());
        assert!(check_upload("cy", "fs_upload", &up("/tmp/devcat-paste", false)).is_err());
        // other calls are not this check's business
        assert!(check_upload("cy", "pty_write", &json!({})).is_ok());
        // a new answer replaces the old one
        remember_paste_dir("cx", &json!("/tmp/other"));
        assert!(check_upload("cx", "fs_upload", &up("/tmp/devcat-paste", false)).is_err());
        assert!(check_upload("cx", "fs_upload", &up("/tmp/other", false)).is_ok());
    }

    #[test]
    fn read_local_refuses_what_is_not_a_plain_local_file() {
        let d = std::env::temp_dir().join(format!("devcat-readlocal-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("a.bin");
        std::fs::write(&f, b"hello world").unwrap();
        let p = f.to_string_lossy().into_owned();
        let a = read_local(&p, 0, 5).unwrap();
        assert_eq!((a["data"].as_str(), a["size"].as_u64(), a["eof"].as_bool()), (Some("aGVsbG8="), Some(11), Some(false)));
        let b = read_local(&p, 5, 100).unwrap();
        assert_eq!((b["data"].as_str(), b["eof"].as_bool()), (Some("IHdvcmxk"), Some(true)));
        let z = read_local(&p, 0, 0).unwrap();
        assert_eq!((z["data"].as_str(), z["size"].as_u64()), (Some(""), Some(11)));
        assert!(read_local("ssh://host/etc/passwd", 0, 1).unwrap_err().contains("another computer"));
        assert!(read_local("relative/file", 0, 1).is_err());
        assert!(read_local(&d.to_string_lossy(), 0, 1).is_err(), "a folder");
        assert!(read_local(&d.join("missing").to_string_lossy(), 0, 1).is_err());
        let home = dirs::home_dir().unwrap();
        assert!(read_local(&home.join(".ssh/id_ed25519").to_string_lossy(), 0, 1).unwrap_err().contains("keys or credentials"));
        // over the cap: a sparse file, not real bytes
        let big = d.join("big.bin");
        std::fs::File::create(&big).unwrap().set_len(LOCAL_MAX + 1).unwrap();
        assert!(read_local(&big.to_string_lossy(), 0, 0).unwrap_err().contains("too large"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn files_of_the_other_computer_need_full_access_or_its_word() {
        let now = std::time::Instant::now();
        // read-only pairing: only what that computer sent
        assert!(may_fetch("ro", "Mac", "/Users/me/r.md", "readonly").unwrap_err().contains("read-only"));
        assert!(announce("ro", "/Users/me/r.md", now));
        assert!(may_fetch("ro", "Mac", "/Users/me/r.md", "readonly").is_ok());
        assert!(may_fetch("ro", "Mac", "/Users/me/other.md", "readonly").is_err());
        assert!(may_fetch("other", "PC", "/Users/me/r.md", "readonly").is_err(), "another computer's word doesn't count");
        // full pairing: any path (it can run any program there); never a non-path
        assert!(may_fetch("fu", "Mac", "/etc/hosts", "full").is_ok());
        assert!(may_fetch("fu", "Mac", "  ", "full").is_err());
        assert!(may_fetch("fu", "Mac", "/a\u{0}b", "full").is_err());
        // at most OPENS_PER_MINUTE a minute from one computer
        for i in 1..OPENS_PER_MINUTE {
            assert!(announce("ro", &format!("/f{i}"), now), "{i}");
        }
        assert!(!announce("ro", "/one-too-many", now));
        assert!(may_fetch("ro", "Mac", "/one-too-many", "readonly").is_err());
        assert!(announce("ro", "/later", now + Duration::from_secs(61)));
    }

    #[test]
    fn copies_get_safe_names() {
        assert_eq!(copy_name("/Users/me/report.md"), "report.md");
        assert_eq!(copy_name(r"C:\Users\me\a b.pdf"), "a b.pdf");
        assert_eq!(copy_name("/x/../.."), "file");
        assert_eq!(copy_name("/x/"), "file");
        assert_eq!(copy_name("/x/.env"), ".env");
        assert_eq!(copy_name("/x/a:b*c?.txt"), "abc.txt");
        assert_eq!(copy_name("/x/bad\u{7}name.txt. "), "badname.txt");
        assert_eq!(copy_name("/x/nul.txt"), "_nul.txt");
        assert_eq!(copy_name("/x/COM1"), "_COM1");
        assert_eq!(copy_name("/x/COMMON.md"), "COMMON.md");
        assert_eq!(copy_name("/x/COM\u{b9}"), "_COM\u{b9}");
        assert_eq!(copy_name("/x/lpt\u{b3}.txt"), "_lpt\u{b3}.txt");
        assert_eq!(copy_name("/x/CONIN$"), "_CONIN$");
        assert_eq!(copy_name("/x/conout$.log"), "_conout$.log");
        assert_eq!(copy_name("/x/CON .txt"), "_CON .txt");
        // format characters: gone (a right-to-left override makes "gpj.exe" look like "exe.jpg")
        assert_eq!(copy_name("/x/photo\u{202e}gpj.exe"), "photogpj.exe");
        assert_eq!(copy_name("/x/a\u{200b}b\u{feff}c\u{2066}d.txt"), "abcd.txt");
        assert_eq!(copy_name("/x/\u{202e}"), "file");
        let files = std::path::Path::new("/data/computers/files");
        let a = copy_dir(files, "c1", "/a.md");
        assert_eq!(a, copy_dir(files, "c1", "/a.md"), "one folder per file");
        assert_ne!(a, copy_dir(files, "c2", "/a.md"));
        assert_ne!(a, copy_dir(files, "c1", "/b.md"));
        assert!(a.starts_with(files));
        assert!(a.starts_with(computer_dir(files, "c1")) && !a.starts_with(computer_dir(files, "c2")));
    }

    #[tokio::test]
    async fn a_copy_is_fetched_in_pieces_and_capped() {
        let d = std::env::temp_dir().join(format!("devcat-copy-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let src = d.join("src.bin");
        let bytes: Vec<u8> = (0..(PIECE * 2 + 10)).map(|i| (i % 251) as u8).collect();
        std::fs::write(&src, &bytes).unwrap();
        let p = src.to_string_lossy().into_owned();
        // what the host's `fs_download` answers
        let read = |off: u64| crate::remote::transfer::read_chunk(p.clone(), off, PIECE);
        let dest = d.join("copy/out.bin");
        assert_eq!(fetch_into(read, &dest).await.unwrap(), bytes.len() as u64);
        assert_eq!(std::fs::read(&dest).unwrap(), bytes);
        // again: replaces the copy, no part file left
        std::fs::write(&src, b"short").unwrap();
        fetch_into(|off| crate::remote::transfer::read_chunk(p.clone(), off, PIECE), &dest).await.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"short");
        assert_eq!(std::fs::read_dir(d.join("copy")).unwrap().count(), 1, "no part file left");
        // an empty file
        std::fs::write(&src, b"").unwrap();
        fetch_into(|off| crate::remote::transfer::read_chunk(p.clone(), off, PIECE), &dest).await.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"");
        // too large, by its size or by what arrives; an error from there; a file that shrank meanwhile
        let big = |_| async { Ok(json!({ "data": "", "size": REMOTE_OPEN_MAX + 1, "eof": false })) };
        assert!(fetch_into(big, &d.join("big")).await.unwrap_err().contains("too large"));
        let endless = |_| async { Ok(json!({ "data": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, vec![0u8; PIECE]), "size": 10, "eof": false })) };
        assert!(fetch_into(endless, &d.join("endless")).await.unwrap_err().contains("too large"));
        let refused = |_| async { Err::<Value, _>("DevCat doesn't open this from a phone: it holds keys or credentials.".to_string()) };
        assert!(fetch_into(refused, &d.join("key")).await.unwrap_err().contains("keys"));
        let shrank = |_| async { Ok(json!({ "data": "", "size": 10, "eof": false })) };
        assert!(fetch_into(shrank, &d.join("shrank")).await.unwrap_err().contains("changed"));
        for n in ["big", "endless", "key", "shrank"] {
            assert!(!d.join(n).exists(), "{n}");
        }
        assert!(std::fs::read_dir(&d).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".part")), "no part file left");
        // two fetches of one file at once: each writes its own part file, the copy is whole
        let twice = d.join("twice/out.bin");
        let (r1, r2) = tokio::join!(
            fetch_into(|off| crate::remote::transfer::read_chunk(p.clone(), off, 4), &twice),
            fetch_into(|off| crate::remote::transfer::read_chunk(p.clone(), off, 4), &twice),
        );
        assert!(r1.is_ok() && r2.is_ok());
        assert_eq!(std::fs::read(d.join("twice/out.bin")).unwrap(), b"");
        assert_eq!(std::fs::read_dir(d.join("twice")).unwrap().count(), 1);
        std::fs::write(&src, &bytes).unwrap();
        let twice2 = d.join("twice2/out.bin");
        let (r1, r2) = tokio::join!(
            fetch_into(|off| crate::remote::transfer::read_chunk(p.clone(), off, 100_000), &twice2),
            fetch_into(|off| crate::remote::transfer::read_chunk(p.clone(), off, 70_000), &twice2),
        );
        assert!(r1.is_ok() && r2.is_ok());
        assert_eq!(std::fs::read(d.join("twice2/out.bin")).unwrap(), bytes);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[cfg(unix)] // sets the age of folders
    #[test]
    fn old_and_too_many_copies_go() {
        let files = std::env::temp_dir().join(format!("devcat-prune-{}", uuid::Uuid::new_v4()));
        let make = |computer: &str, name: &str, size: usize, age_secs: u64| {
            let dir = copy_dir(&files, computer, name);
            std::fs::create_dir_all(&dir).unwrap();
            let f = std::fs::File::create(dir.join("x.bin")).unwrap();
            f.set_len(size as u64).unwrap();
            f.set_modified(std::time::SystemTime::now() - Duration::from_secs(age_secs)).unwrap();
            drop(f);
            if let Ok(d) = std::fs::File::open(&dir) {
                let _ = d.set_modified(std::time::SystemTime::now() - Duration::from_secs(age_secs));
            }
            dir
        };
        let (old, a, b, c) = (make("c1", "old", 10, 100_000), make("c1", "a", 100, 300), make("c2", "b", 100, 200), make("c2", "c", 100, 100));
        // older than the time limit: gone, and its empty computer folder stays only if it has others
        prune_copies(&files, None, Duration::from_secs(3600), 1000);
        assert!(!old.exists() && a.exists() && b.exists() && c.exists());
        // over the size limit: the oldest first, never the one being fetched
        prune_copies(&files, None, Duration::from_secs(3600), 250);
        assert!(!a.exists() && b.exists() && c.exists());
        prune_copies(&files, Some(&b), Duration::from_secs(3600), 50);
        assert!(b.exists() && !c.exists());
        std::fs::remove_dir_all(&files).unwrap();
    }

    #[test]
    fn notes_from_there_follow_the_settings_here_and_come_once() {
        let s = crate::notify::NotifySettings::default();
        let done = json!({ "boot": "b1", "seq": 1, "title": "dev-cat: finished", "body": "The agent finished after 2m 00s.", "needsYou": false });
        assert_eq!(note_text(&s, "Mac", &done), Some(("Mac · dev-cat: finished".into(), "The agent finished after 2m 00s.".into())));
        let off = crate::notify::NotifySettings { on_done: false, ..s.clone() };
        assert_eq!(note_text(&off, "Mac", &done), None);
        let ask = json!({ "boot": "b1", "seq": 2, "title": "app: needs you", "body": "Claude needs your permission", "needsYou": true });
        assert!(note_text(&off, "Mac", &ask).is_some());
        assert_eq!(note_text(&crate::notify::NotifySettings { on_input: false, ..s.clone() }, "Mac", &ask), None);
        // "Send a test" there shows whatever the settings
        let test = json!({ "boot": "b1", "seq": 3, "title": "DevCat", "body": "Test", "test": true });
        assert!(note_text(&crate::notify::NotifySettings { on_done: false, on_input: false, ..s }, "Mac", &test).is_some());
        assert!(note_is_new("m1", "b1", 1));
        assert!(!note_is_new("m1", "b1", 1), "the same note again");
        assert!(note_is_new("m1", "b2", 1), "that computer restarted");
        assert!(note_is_new("m2", "b1", 1), "another computer");
        // a flood from one computer is dropped
        let now = std::time::Instant::now();
        for i in 0..NOTES_PER_MINUTE {
            assert!(note_rate_ok("flood", now), "{i}");
        }
        assert!(!note_rate_ok("flood", now));
        assert!(note_rate_ok("calm", now), "another computer");
        assert!(note_rate_ok("flood", now + Duration::from_secs(61)));
    }

    #[test]
    fn a_terminal_is_left_when_its_last_tab_leaves_it() {
        let mut v = Views::default();
        v.add("mac", "t1", "main/a");
        v.add("mac", "t1", "main/a"); // attached again after a reconnect: one tab
        assert_eq!(v.count("mac", "t1"), 1);
        // moved to a new window: that one shows it before the old tab leaves, or after
        v.add("mac", "t1", "win-1/b");
        assert!(!v.leave("mac", "t1", "main/a"), "the new window still shows it");
        assert!(v.leave("mac", "t1", "win-1/b"));
        assert!(v.leave("mac", "t1", "win-1/b"), "leaving twice");
        // a window closes: only what no other window shows, once each; never another window's
        v.add("mac", "t1", "win-1/a");
        v.add("mac", "t1", "win-1/b");
        v.add("mac", "t2", "win-1/c");
        v.add("mac", "t2", "main/d");
        v.add("pc", "t3", "win-10/e");
        assert_eq!(v.window_closed("win-1"), vec![("mac".to_string(), "t1".to_string())]);
        assert_eq!((v.count("mac", "t2"), v.count("pc", "t3")), (1, 1));
        v.ended("mac", "t2");
        v.forget("pc");
        assert!(v.0.is_empty());
    }

    type Seen = Arc<Mutex<Vec<(String, Value)>>>;

    fn test_client() -> (Arc<Client>, Seen, PathBuf) {
        let dir = std::env::temp_dir().join(format!("devcat-computers-{}", uuid::Uuid::new_v4()));
        let seen: Seen = Arc::default();
        let s = seen.clone();
        let sink: Sink = Arc::new(move |k, v| s.lock().push((k.to_string(), v)));
        let c = Client::new(Arc::new(Store::with_key_file(dir.clone(), "key")), sink, Hello { name: "Test PC".into(), platform: "windows".into(), app_version: "1".into() }).unwrap();
        (c, seen, dir)
    }

    async fn until(what: &str, mut f: impl FnMut() -> bool) {
        for _ in 0..100 {
            if f() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("timed out: {what}");
    }

    /// The desktop client against the real host with its test backend: pair (code + Allow), call,
    /// events, and the revoke (the tabs' "Removed by …" path).
    #[tokio::test]
    async fn pair_call_event_revoke() {
        let backend = Arc::new(TestBackend { allow: true, events: Mutex::new(vec![]) });
        let host = Host::new(tmp_store(), backend.clone());
        let port = free_port();
        host.start(port, false, None).await.unwrap();
        let (code, _, _) = host.pair_start();
        let link = PairLink { id: host.endpoint_id().unwrap(), code, name: "Test Mac".into(), addrs: vec![format!("127.0.0.1:{port}")], relay: None, home: None };
        let (c, seen, dir) = test_client();

        // pair: the host asked its user (TestBackend allows, read-only) and lists this as a device
        let m = c.pair(&link.to_url(), None).await.unwrap();
        assert_eq!((m.name.as_str(), m.access.as_str()), ("Test Mac", "readonly"));
        assert_eq!(host.store.devices().len(), 1);
        assert_eq!(host.store.devices()[0].platform, "windows");
        assert_eq!(c.online(), vec![m.id.clone()]);
        assert!(backend.events.lock().iter().any(|e| e == "approve Test PC"));
        assert!(dir.join("key").exists(), "its own key file");

        // call
        let r = c.call(&m.id, "echo", json!({ "x": 1 })).await.unwrap();
        assert_eq!(r, json!({ "args": { "x": 1 }, "readonly": true }));
        assert_eq!(c.call(&m.id, "nope", Value::Null).await.unwrap_err(), json!("unknown"));

        // the host sees a computer that just called: the one that drives it (`open-file` goes there)
        let hc = host.clients().into_iter().next().unwrap();
        // file fetches, a tab's attach and plain calls are not typing: not driving yet
        let _ = c.call(&m.id, "fs_download", Value::Null).await;
        let _ = c.call(&m.id, "pty_attach", Value::Null).await;
        assert!(hc.is_computer() && hc.last_call() == 0);
        let _ = c.call(&m.id, "pty_write", Value::Null).await;
        assert!(hc.is_computer() && hc.last_call() > 0);
        assert_eq!(crate::remote::open_file::pick_driving(&[(hc.is_computer(), hc.last_call())], crate::remote::server::now_ms()), Some(0));
        hc.send_event("open-file", json!({ "path": "/Users/me/r.md", "name": "r.md", "size": 3 }));
        until("open-file", || seen.lock().iter().any(|(k, v)| k == "m-event" && v["event"] == "open-file" && v["payload"]["path"] == "/Users/me/r.md")).await;

        // events: only what the computer sends to this device, as `m-event`
        c.call(&m.id, "attach", json!({ "id": "T1" })).await.unwrap();
        host.broadcast("pty-output", &json!({ "id": "T2", "data": "eA==" }));
        host.broadcast("pty-output", &json!({ "id": "T1", "data": "aGk=", "end": 2 }));
        until("pty-output", || seen.lock().iter().any(|(k, v)| k == "m-event" && v["payload"]["id"] == "T1")).await;
        assert!(!seen.lock().iter().any(|(k, v)| k == "m-event" && v["payload"]["id"] == "T2"));
        let ev = seen.lock().iter().find(|(k, v)| k == "m-event" && v["event"] == "pty-output").cloned().unwrap();
        let (name, p) = translate(&ev.0, ev.1).unwrap();
        assert_eq!((name, p["computer"].as_str(), p["payload"]["end"].as_u64()), ("computer-event", Some(m.id.as_str()), Some(2)));

        // tabs: the computer hears of a detach only when the last tab left the terminal, of an end
        // only from `pty_close`, and nothing is sent (nor connected) for a window that closes offline
        let views = Mutex::new(Views::default());
        let sent = || backend.events.lock().iter().filter(|e| e.starts_with("call pty_")).cloned().collect::<Vec<_>>();
        let before = sent().len();
        for view in ["main/a", "win-1/b"] {
            run(&c, &views, &m.id, "pty_attach", json!({ "id": "T1" }), Some(view)).await.unwrap();
        }
        let r = run(&c, &views, &m.id, "agents", Value::Null, None).await.unwrap();
        assert_eq!(r["terminals"][0], json!({ "id": "T1", "tabsHere": 2 }));
        run(&c, &views, &m.id, "pty_detach", json!({ "id": "T1" }), Some("main/a")).await.unwrap();
        assert_eq!(sent()[before..], ["call pty_attach", "call pty_attach"]);
        run(&c, &views, &m.id, "pty_detach", json!({ "id": "T1" }), Some("win-1/b")).await.unwrap();
        assert_eq!(sent()[before..], ["call pty_attach", "call pty_attach", "call pty_detach"]);
        c.disconnect(&m.id);
        run(&c, &views, &m.id, "pty_detach", json!({ "id": "T1" }), None).await.unwrap();
        assert!(c.online().is_empty(), "leaving a terminal doesn't connect");
        assert_eq!(sent().len(), before + 3);
        c.session(&m.id).await.unwrap();

        // revoke: the connection drops; the next connect is refused as "denied" (not just offline)
        assert!(host.revoke(&c.device_id()));
        until("offline", || c.online().is_empty()).await;
        let err = c.session(&m.id).await.err().unwrap();
        assert!(err.contains("isn't paired"), "{err}");
        assert!(seen.lock().iter().any(|(k, v)| k == "m-conn" && v["state"] == "offline" && v["denied"] == true), "{:?}", seen.lock());

        // pairing again with a new code works, and a name given here survives it
        c.store().update(&m.id, |x| x.alias = Some("Work Mac".into())).unwrap();
        let (code, _, _) = host.pair_start();
        let again = PairLink { code, ..link };
        let m2 = c.pair(&again.to_url(), None).await.unwrap();
        assert_eq!(m2.alias.as_deref(), Some("Work Mac"));
        assert_eq!(c.online(), vec![m.id.clone()]);
        c.forget(&m.id).unwrap();
        assert!(c.online().is_empty());
        host.stop().await;
    }
}
