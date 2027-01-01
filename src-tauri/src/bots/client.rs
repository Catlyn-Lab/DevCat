//! Talks to the bots' process (`host.rs`), and starts it when it doesn't run. Used by the app,
//! `devcat serve`, `devcat mcp` and `devcat bot`. In the bots' process itself a call is a plain
//! function call.
use super::model::Bot;
use crate::error::{AppError, AppResult};
use once_cell::sync::OnceCell;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

static DATA: OnceCell<PathBuf> = OnceCell::new();

/// Longest answer: a picture of a chat, as base64.
pub(super) const MAX_LINE: u64 = 64 * 1024 * 1024;

/// Where the bots' process listens (`<data>/bots/host.json`, for this user only).
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Info {
    pub version: String,
    pub port: u16,
    pub token: String,
    pub pid: u32,
}

pub fn init(data: PathBuf) {
    let _ = DATA.set(data);
}

pub(crate) fn data() -> AppResult<&'static PathBuf> {
    DATA.get().ok_or_else(|| AppError::msg("The bots aren't set up"))
}

pub(super) fn info_file(data: &Path) -> PathBuf {
    data.join("bots").join("host.json")
}

fn info() -> Option<Info> {
    serde_json::from_slice(&std::fs::read(info_file(DATA.get()?)).ok()?).ok()
}

/// The bots as their file has them (it's only written by their process).
fn bots() -> Vec<Bot> {
    DATA.get().and_then(|d| std::fs::read(d.join("bots").join("bots.json")).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn any() -> bool {
    !bots().is_empty()
}

pub fn is_admin(id: &str) -> bool {
    bots().iter().any(|b| b.id == id && b.admin)
}

/// Whether an agent that works in `folder` (or in the project with this id) is in the bot's project.
pub fn reaches(b: &Bot, folder: &Path, project: Option<&str>) -> bool {
    if project.is_some_and(|p| p == b.project_id) {
        return true;
    }
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    !b.folder.is_empty() && real(folder).starts_with(real(Path::new(&b.folder)))
}

fn project_of(scope: &crate::agent_tools::Scope) -> Option<String> {
    crate::agent_tools::view(scope).project.map(|p| p.id)
}

/// The bots an agent working in this scope can give work to, "name (what it's responsible for)".
pub fn names_for(scope: &crate::agent_tools::Scope) -> Vec<String> {
    let all = bots();
    if all.is_empty() {
        return vec![];
    }
    let project = project_of(scope);
    let folder = scope.folder.clone().unwrap_or_default();
    all.iter()
        .filter(|b| reaches(b, &folder, project.as_deref()))
        .map(|b| format!("{} ({})", b.name, b.role.split('\n').next().unwrap_or("").split(". ").next().unwrap_or("").trim_end_matches('.').chars().take(120).collect::<String>()))
        .collect()
}

/// How long a start may take.
const STARTS: Duration = Duration::from_secs(20);
const NO_ANSWER: &str = "The bots there don't answer. DevCat starts them again by itself within a few minutes.";

/// How long an answer may take. What only looks at the bots or passes something on comes at once: a
/// window must not wait minutes for a process that hangs.
fn patience(cmd: &str) -> Duration {
    Duration::from_secs(match cmd {
        "state" | "chat" | "topic" | "log" | "sync_say" | "sync_hear" | "sync_serve" => 15,
        "send" | "answer" | "stop" | "cancel" | "pause" => 30,
        // (a headless browser and a slow page: a few minutes at most)
        _ => 300,
    })
}

async fn connect(i: &Info) -> Option<TcpStream> {
    tokio::time::timeout(Duration::from_secs(2), TcpStream::connect(("127.0.0.1", i.port))).await.ok()?.ok()
}

fn launch(data: &Path) -> Result<(), String> {
    use std::process::Stdio;
    let argv = super::service::argv(data)?;
    std::fs::create_dir_all(data.join("bots")).map_err(|e| e.to_string())?;
    let log = std::fs::OpenOptions::new().create(true).append(true).open(super::service::log(data)).map_err(|e| e.to_string())?;
    let mut c = std::process::Command::new(&argv[0]);
    c.args(&argv[1..]).stdin(Stdio::null()).stdout(log.try_clone().map_err(|e| e.to_string())?).stderr(log);
    // it isn't the agent that happened to start it
    c.env_remove(crate::agent_bridge::AT_COMPUTER);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.current_dir("/");
        // Its own session: what ends DevCat's process group doesn't reach it.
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
        const NO_WINDOW: u32 = 0x0800_0000;
        const BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        if c.creation_flags(NO_WINDOW | BREAKAWAY_FROM_JOB).spawn().is_ok() {
            return Ok(());
        }
        c.creation_flags(NO_WINDOW);
    }
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    // (no zombie when it ends before DevCat)
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// A connection to the bots' process, started if need be.
async fn reach() -> AppResult<(Info, TcpStream)> {
    if let Some(i) = info()
        && let Some(s) = connect(&i).await
    {
        return Ok((i, s));
    }
    // one start at a time in this process; the lock file sorts out the rest
    static STARTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = STARTING.lock().await;
    let data = data()?.clone();
    let since = std::time::Instant::now();
    let mut n = 0;
    while since.elapsed() < STARTS {
        if let Some(i) = info()
            && let Some(s) = connect(&i).await
        {
            return Ok((i, s));
        }
        // (again after a while: one that was just ending held the lock)
        if n % 40 == 0 {
            launch(&data).map_err(|e| AppError::msg(format!("The bots' process didn't start: {e}")))?;
        }
        n += 1;
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    Err(AppError::msg(format!("The bots' process didn't start. Its log: {}", super::service::log(&data).display())))
}

async fn ask(s: TcpStream, i: &Info, cmd: &str, args: Value) -> AppResult<BufReader<tokio::io::Take<TcpStream>>> {
    let mut s = s;
    let mut line = serde_json::to_vec(&json!({ "token": i.token, "cmd": cmd, "args": args }))?;
    line.push(b'\n');
    s.write_all(&line).await?;
    Ok(BufReader::new(s.take(MAX_LINE)))
}

/// Ask the bots' process for something. (Boxed, like `host::handle`: a bot's agent has tools that
/// call here again, and the compiler would follow that loop at every call.)
pub fn call(cmd: &str, args: Value) -> futures::future::BoxFuture<'_, AppResult<Value>> {
    if super::engine::get().is_ok() {
        return super::host::handle(cmd, args);
    }
    Box::pin(call_there(cmd, args))
}

async fn call_there(cmd: &str, args: Value) -> AppResult<Value> {
    let (i, s) = reach().await?;
    let mut r = ask(s, &i, cmd, args).await?;
    let mut line = String::new();
    tokio::time::timeout(patience(cmd), r.read_line(&mut line)).await.map_err(|_| AppError::msg(NO_ANSWER))??;
    let v: Value = serde_json::from_str(&line).map_err(|_| AppError::msg("The bots' process closed the connection"))?;
    match v["error"].as_str() {
        Some(e) => Err(AppError::msg(e)),
        None => Ok(v["ok"].clone()),
    }
}

/// Follow what happens to the bots until the connection ends. An older process than this DevCat is
/// asked to start anew (it does once no bot works).
pub(super) async fn follow(mut on: impl FnMut(Value)) -> AppResult<()> {
    let (i, s) = reach().await?;
    let mut r = ask(s, &i, "events", Value::Null).await?;
    if newer(env!("DEVCAT_VERSION"), &i.version) {
        let _ = call("restart", Value::Null).await;
    }
    let mut line = String::new();
    loop {
        line.clear();
        r.get_mut().set_limit(MAX_LINE);
        if r.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        if let Ok(v) = serde_json::from_str::<Value>(&line) {
            on(v);
        }
    }
}

fn newer(a: &str, b: &str) -> bool {
    let n = |v: &str| v.split(['.', '-']).map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    n(a) > n(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_reach() {
        assert!(newer("0.45.0", "0.44.9") && !newer("0.45.0", "0.45.0") && !newer("0.36.0", "0.45.0"));
        let dir = std::env::temp_dir().join(format!("devcat-bots-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("shop/src")).unwrap();
        std::fs::create_dir_all(dir.join("shop2")).unwrap();
        let b = Bot { project_id: "p1".into(), folder: dir.join("shop").to_string_lossy().into(), ..Default::default() };
        assert!(reaches(&b, &dir.join("shop/src"), None) && !reaches(&b, &dir.join("shop2"), None) && reaches(&b, &dir.join("shop2"), Some("p1")));
        assert!(!reaches(&Bot::default(), Path::new("/"), None));
        let _ = std::fs::remove_dir_all(dir);
    }
}
