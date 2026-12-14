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
//!   `computer-path` ({ computer, path }).
use crate::error::{AppError, AppResult};
use devcat_remote_client::client::{Client, Hello, Sink};
use devcat_remote_client::store::{Machine, Store};
use once_cell::sync::OnceCell;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// What this computer may ask another one to run. Terminals, the folder picker's lists and the
/// Claude Code connections to pick from: a bug or a bad page in this window can't drive anything
/// else the other computer would allow a phone.
pub const CALLS: &[&str] = &[
    "pty_open", "pty_attach", "pty_detach", "pty_write", "pty_resize", "pty_close", "agents", "home_dir", "list_projects", "claude_projects", "fs_list", "ai_providers_list",
    // a file pasted or dropped into a terminal there: copied into its paste folder, in pieces
    "paste_dir", "fs_upload", "fs_upload_cancel",
];

/// The `paste_dir` each computer last returned: (computer, folder). `fs_upload` may write only there.
static PASTE_DIRS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

static DIR: OnceCell<PathBuf> = OnceCell::new();
static CLIENT: Mutex<Option<Arc<Client>>> = Mutex::new(None);
/// Terminals this app started on other computers and hasn't closed or detached: (computer, pty id).
/// Closed when the app quits, so a program doesn't outlive the window that showed it.
static OPEN: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

pub fn init(data_dir: PathBuf) {
    let _ = DIR.set(data_dir.join("computers"));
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

/// Closes (best effort, two seconds at most) the terminals this app left open on other computers.
/// Called when the app quits; what a crash or a lost network leaves there keeps running.
pub async fn shutdown() {
    let open: Vec<(String, String)> = std::mem::take(&mut *OPEN.lock());
    let Some(c) = CLIENT.lock().clone() else { return };
    let close = async {
        let mut set = tokio::task::JoinSet::new();
        for (computer, id) in open {
            let c = c.clone();
            set.spawn(async move {
                let _ = c.call(&computer, "pty_close", json!({ "id": id })).await;
            });
        }
        while set.join_next().await.is_some() {}
    };
    let _ = tokio::time::timeout(Duration::from_secs(2), close).await;
}

fn track(computer: &str, cmd: &str, args: &Value, result: &Value) {
    let mut open = OPEN.lock();
    match cmd {
        "paste_dir" => remember_paste_dir(computer, result),
        "pty_open" => {
            if let Some(id) = result["id"].as_str() {
                open.push((computer.to_string(), id.to_string()));
            }
        }
        "pty_close" | "pty_detach" => {
            if let Some(id) = args["id"].as_str() {
                open.retain(|(c, i)| !(c == computer && i == id));
            }
        }
        _ => {}
    }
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
    OPEN.lock().retain(|(computer, _)| computer != &id);
    PASTE_DIRS.lock().retain(|(computer, _)| computer != &id);
    Ok(list(&c, c.store()))
}

/// Connect now (a reconnect attempt); `computer-conn` follows. Fails with the reason.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn computers_connect(id: String) -> AppResult<()> {
    client()?.session(&id).await.map(|_| ()).map_err(AppError::msg)
}

/// Run an allowed call on a computer (`CALLS`). The error is what the computer said, or why it
/// couldn't be reached.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn computers_call(id: String, cmd: String, args: Option<Value>) -> Result<Value, Value> {
    if !CALLS.contains(&cmd.as_str()) {
        return Err(json!(format!("'{cmd}' isn't something a computer can be asked to do from here")));
    }
    let args = args.unwrap_or(Value::Null);
    check_upload(&id, &cmd, &args).map_err(|e| json!(e))?;
    let c = client().map_err(|e| json!(e.to_string()))?;
    let r = c.call(&id, &cmd, args.clone()).await?;
    track(&id, &cmd, &args, &r);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::server::tests::{TestBackend, free_port, tmp_store};
    use crate::remote::server::Host;
    use devcat_remote_proto::PairLink;
    use std::time::Duration;

    #[test]
    fn allowlist_and_events() {
        for c in ["pty_open", "pty_write", "pty_attach", "pty_detach", "agents", "fs_list", "paste_dir", "fs_upload", "fs_upload_cancel"] {
            assert!(CALLS.contains(&c), "{c}");
        }
        // nothing that reaches past a terminal and the pickers
        for c in ["fs_download", "fs_read", "fs_write", "ssh_connect", "db_query", "get_connection", "k8s_connect", "claude_start", "net_connect"] {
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

        // events: only what the computer sends to this device, as `m-event`
        c.call(&m.id, "attach", json!({ "id": "T1" })).await.unwrap();
        host.broadcast("pty-output", &json!({ "id": "T2", "data": "eA==" }));
        host.broadcast("pty-output", &json!({ "id": "T1", "data": "aGk=", "end": 2 }));
        until("pty-output", || seen.lock().iter().any(|(k, v)| k == "m-event" && v["payload"]["id"] == "T1")).await;
        assert!(!seen.lock().iter().any(|(k, v)| k == "m-event" && v["payload"]["id"] == "T2"));
        let ev = seen.lock().iter().find(|(k, _)| k == "m-event").cloned().unwrap();
        let (name, p) = translate(&ev.0, ev.1).unwrap();
        assert_eq!((name, p["computer"].as_str(), p["payload"]["end"].as_u64()), ("computer-event", Some(m.id.as_str()), Some(2)));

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
