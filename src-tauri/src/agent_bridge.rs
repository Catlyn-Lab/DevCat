//! The local channel between `devcat mcp` and the DevCat that's open (the app, or `devcat serve`).
//!
//! `devcat mcp` is a process each agent (Claude Code, Codex, ...) starts for itself, but VPNs,
//! tunnels and port forwards, scheduled jobs and ticket runs live in the open DevCat. So while
//! DevCat is open, `devcat mcp` hands each tool call to it and DevCat runs it: the same tools
//! (`mcp_server::tools_for`), the same scope and AI access (`Scope::mcp` set), with networks
//! connected where they belong. With DevCat closed, `devcat mcp` runs the call itself, as before
//! (it never starts networks), and tools that need DevCat say so.
//!
//! DevCat listens on 127.0.0.1 (a random port) and writes `<data>/agent-bridge.json` with the
//! port and a random token, readable only by the user. A call is one JSON line carrying the
//! token, answered by one JSON line. Only the user's own processes can read the token, and they
//! can read the data folder and keychain `devcat mcp` uses anyway, so the channel gives nothing
//! they don't have; a web page can't read the file, so it can't call it. `devcat mcp` still logs
//! every call in the MCP activity log, wherever it ran.
use crate::agent_tools::Scope;
use devcat_harness::Block;
use devcat_harness::tools::{Tool, ToolCtx, ToolOutput};
use once_cell::sync::OnceCell;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

const FILE: &str = "agent-bridge.json";
/// Calls and answers change shape: a `devcat mcp` and a DevCat of different versions don't
/// talk (the call runs in `devcat mcp` instead). 2: calls carry `unattended`, which a DevCat
/// speaking 1 would drop (and run a ticket's call with the full tool set). 3: calls carry `room`
/// (a room's agent run by a CLI), which a DevCat speaking 2 would drop. 4: answers carry `images`,
/// which a `devcat mcp` speaking 3 would drop. 5: a DevCat speaking 4 knows neither the pause,
/// projects only some agents reach, nor asking before a change.
const VERSION: u32 = 5;
/// Longest call or answer line (a tool's input; answers are truncated before this).
const MAX_LINE: u64 = 16 * 1024 * 1024;
/// An answer may also carry images, each within `devcat_harness::images`' limits.
const MAX_REPLY: u64 = 64 * 1024 * 1024;
/// How long reading a call may take once connected.
const READ_CALL: Duration = Duration::from_secs(10);
/// How often DevCat writes the file again if it's gone (another DevCat that took over quit).
const REWRITE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct Info {
    v: u32,
    port: u16,
    token: String,
    pid: u32,
}

#[derive(Debug, Serialize, Deserialize)]
struct Call {
    v: u32,
    token: String,
    tool: String,
    input: Value,
    project: Option<String>,
    folder: Option<PathBuf>,
    /// The caller's `Scope::unattended` (a ticket's run): DevCat runs the call with the same
    /// narrower tool set, never a wider one.
    #[serde(default)]
    unattended: bool,
    /// The caller's `Scope::room` (a room's agent run by Claude Code): DevCat offers it only that
    /// room's agent tools.
    #[serde(default)]
    room: Option<String>,
    /// The agent carries [`AT_COMPUTER`]. Else (also from an older `devcat mcp`) `ToolCtx::away`.
    #[serde(default)]
    at_computer: bool,
    /// The agent, as memories record it.
    client: String,
    /// Where relative paths start (the agent's folder).
    cwd: PathBuf,
}

#[derive(Debug, Serialize, Deserialize)]
struct Reply {
    content: String,
    is_error: bool,
    /// The tool's images (`Block::Image`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    images: Vec<Block>,
    /// DevCat doesn't have this tool (or speaks another version): `devcat mcp` runs it itself.
    #[serde(default)]
    unknown: bool,
}

/// "1" only for an agent the user starts in this computer's DevCat window (`claude::pty::open` from
/// `desktop`, `claude::runner::start` for a window), for the `devcat mcp` it starts. Without it, a
/// tool can't tell that the user is at the computer (`ToolCtx::away`).
pub const AT_COMPUTER: &str = "DEVCAT_AT_COMPUTER";

pub fn at_computer() -> bool {
    std::env::var_os(AT_COMPUTER).is_some_and(|v| v == "1")
}

/// DevCat's own environment mustn't carry [`AT_COMPUTER`] (it was started from one of its
/// terminals, say): everything it starts would pass it on.
///
/// Only first thing in the process, before any other thread.
pub fn forget_at_computer() {
    // SAFETY: the callers run this before they start a thread.
    unsafe { std::env::remove_var(AT_COMPUTER) };
}

/// What this DevCat serves: the file and its token (to remove the file only if it's still ours).
static SERVING: OnceCell<(PathBuf, String)> = OnceCell::new();
/// Where `devcat mcp` looks for the open DevCat.
static CLIENT_DIR: OnceCell<PathBuf> = OnceCell::new();

fn token() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

/// Equal without telling, by how long it takes, how much of `a` was right.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

// ---------------------------------------------------------------- DevCat's side

/// Start serving tool calls for `devcat mcp` (the app and `devcat serve`, from `init_backend`).
pub fn start(data_dir: PathBuf) {
    crate::rt::spawn(async move {
        let listener = match TcpListener::bind(("127.0.0.1", 0)).await {
            Ok(l) => l,
            Err(e) => {
                eprintln!("agent bridge: can't listen: {e}");
                return;
            }
        };
        let Ok(addr) = listener.local_addr() else { return };
        let info = Info { v: VERSION, port: addr.port(), token: token(), pid: std::process::id() };
        let path = data_dir.join(FILE);
        if let Err(e) = write(&path, &info) {
            eprintln!("agent bridge: can't write {}: {e}", path.display());
            return;
        }
        let _ = SERVING.set((path.clone(), info.token.clone()));
        let token = std::sync::Arc::new(info.token.clone());
        let mut tick = tokio::time::interval(REWRITE);
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let Ok((stream, peer)) = accepted else { continue };
                    if !peer.ip().is_loopback() {
                        continue;
                    }
                    let token = token.clone();
                    tokio::spawn(async move { serve(stream, &token).await });
                }
                _ = tick.tick() => {
                    // another DevCat took over and quit since: be the one again
                    if !path.exists() {
                        let _ = write(&path, &info);
                    }
                }
            }
        }
    });
}

/// Whether this DevCat is the one `devcat mcp` calls now.
pub fn serving() -> bool {
    SERVING.get().is_some_and(|(path, token)| read(path).is_some_and(|i| same(&i.token, token)))
}

/// Remove the file when this DevCat quits (unless another one has written it since).
pub fn stop() {
    let Some((path, token)) = SERVING.get() else { return };
    if read(path).is_some_and(|i| same(&i.token, token)) {
        let _ = std::fs::remove_file(path);
    }
}

fn write(path: &Path, info: &Info) -> crate::error::AppResult<()> {
    crate::network::store::write_private(path, &serde_json::to_vec(info)?)
}

fn read(path: &Path) -> Option<Info> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

async fn serve(stream: TcpStream, token: &str) {
    let (r, mut w) = stream.into_split();
    let mut line = String::new();
    let mut reader = BufReader::new(r.take(MAX_LINE));
    match tokio::time::timeout(READ_CALL, reader.read_line(&mut line)).await {
        Ok(Ok(n)) if n > 0 => {}
        _ => return,
    }
    let Ok(call) = serde_json::from_str::<Call>(&line) else { return };
    if !same(&call.token, token) {
        return;
    }
    let reply = if call.v != VERSION { Reply::unknown() } else { run(call).await };
    let mut out = serde_json::to_string(&reply).unwrap_or_default();
    out.push('\n');
    let _ = w.write_all(out.as_bytes()).await;
    let _ = w.flush().await;
}

impl Reply {
    fn unknown() -> Reply {
        Reply { content: String::new(), is_error: false, images: vec![], unknown: true }
    }

    /// A tool's result: long text cut, images within the limits.
    fn of(out: ToolOutput) -> Reply {
        let out = devcat_harness::images::limit(ToolOutput { content: devcat_harness::tools::truncate(&out.content), ..out });
        Reply { content: out.content, is_error: out.is_error, images: out.images, unknown: false }
    }
}

async fn run(call: Call) -> Reply {
    // a room run is unattended too, whatever the call says
    // `devcat mcp` for an agent on this computer: its SSH and page review tools too, unless it's unattended
    let unattended = call.unattended || call.room.is_some();
    if crate::mcp_gate::paused() {
        return Reply::of(ToolOutput::err(crate::mcp_gate::PAUSED));
    }
    let scope = Scope { project: call.project.clone(), folder: call.folder.clone(), mcp: true, unattended, room: call.room.clone(), bot: None, ssh: !unattended, review: !unattended, agent: Some(call.client.clone()) };
    let tool = crate::mcp_server::tools_for(&scope, &call.client, true).into_iter().find(|t| t.spec().name == call.tool);
    let Some(tool) = tool else { return Reply::unknown() };
    run_tool(tool.as_ref(), call).await
}

async fn run_tool(tool: &dyn Tool, call: Call) -> Reply {
    let ctx = ToolCtx { away: !call.at_computer, ..ToolCtx::at(call.cwd) };
    let limit = crate::mcp_gate::limit(tool, &call.input);
    let out = match tokio::time::timeout(limit, tool.run(call.input, &ctx)).await {
        Ok(o) => o,
        Err(_) => ToolOutput::err(format!("Timed out after {} s.", limit.as_secs())),
    };
    // (checking and scaling images takes a while: not on the runtime's own threads)
    tokio::task::spawn_blocking(move || Reply::of(out)).await.unwrap_or_else(|e| Reply::of(ToolOutput::err(format!("Couldn't read the result: {e}"))))
}

// ---------------------------------------------------------------- `devcat mcp`'s side

/// `devcat mcp` looks for the open DevCat in `data_dir`.
pub fn use_from(data_dir: PathBuf) {
    let _ = CLIENT_DIR.set(data_dir);
}

/// Run the tool `name` in the open DevCat. None when no DevCat is open (or it doesn't know the
/// tool), so the caller runs it itself; an error when DevCat took the call and then failed (it
/// may have done part of it, so it isn't run twice).
pub async fn call(scope: &Scope, client: &str, name: &str, input: &Value, cwd: &Path, limit: Duration) -> Option<ToolOutput> {
    call_at(CLIENT_DIR.get()?, scope, client, name, input, cwd, limit).await
}

async fn call_at(dir: &Path, scope: &Scope, client: &str, name: &str, input: &Value, cwd: &Path, limit: Duration) -> Option<ToolOutput> {
    let info = read(&dir.join(FILE)).filter(|i| i.v == VERSION)?;
    let stream = tokio::time::timeout(Duration::from_secs(2), TcpStream::connect(("127.0.0.1", info.port))).await.ok()?.ok()?;
    let call = Call {
        v: VERSION,
        token: info.token,
        tool: name.to_string(),
        input: input.clone(),
        project: scope.project.clone(),
        folder: scope.folder.clone(),
        unattended: scope.unattended,
        room: scope.room.clone(),
        at_computer: at_computer(),
        client: client.to_string(),
        cwd: cwd.to_path_buf(),
    };
    let mut line = serde_json::to_string(&call).ok()?;
    line.push('\n');
    let (r, mut w) = stream.into_split();
    // nothing was sent yet: DevCat may simply be gone, the call can run here
    w.write_all(line.as_bytes()).await.ok()?;
    let _ = w.flush().await;
    let mut answer = String::new();
    let mut reader = BufReader::new(r.take(MAX_REPLY));
    // DevCat applies the tool's own limit; a little more for the way there and back
    let read = tokio::time::timeout(limit + Duration::from_secs(15), reader.read_line(&mut answer)).await;
    let failed = |why: &str| Some(ToolOutput::err(format!("DevCat took the call but {why}; it may have done part of it. Check before trying again.")));
    match read {
        Ok(Ok(n)) if n > 0 => {}
        Ok(_) => return failed("closed the connection without answering (did it quit?)"),
        Err(_) => return failed(&format!("didn't answer within {} s", (limit + Duration::from_secs(15)).as_secs())),
    }
    match serde_json::from_str::<Reply>(&answer) {
        Ok(r) if r.unknown => None,
        Ok(r) => Some(ToolOutput { content: r.content, is_error: r.is_error, images: r.images, ..ToolOutput::ok("") }),
        Err(_) => failed("answered something this `devcat mcp` doesn't understand"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_compare_whole() {
        let t = token();
        assert_eq!(t.len(), 64);
        assert!(same(&t, &t.clone()));
        assert!(!same(&t, &token()));
        assert!(!same(&t, &t[..63]));
    }

    /// Says whether it was called with `away`.
    struct Away;

    #[async_trait::async_trait]
    impl Tool for Away {
        fn spec(&self) -> devcat_harness::message::ToolSpec {
            devcat_harness::message::ToolSpec { name: "away".into(), description: String::new(), input_schema: serde_json::json!({}) }
        }
        fn kind(&self, _: &Value, _: &ToolCtx) -> devcat_harness::approval::Kind {
            devcat_harness::approval::Kind::Read
        }
        fn summary(&self, _: &Value) -> String {
            String::new()
        }
        async fn run(&self, _: Value, ctx: &ToolCtx) -> ToolOutput {
            ToolOutput::ok(ctx.away.to_string())
        }
    }

    #[tokio::test]
    async fn a_call_is_away_unless_it_says_the_agent_is_at_the_computer() {
        let call = |more: &str| format!(r#"{{"v":{VERSION},"token":"t","tool":"away","input":{{}},"client":"codex","cwd":"/tmp"{more}}}"#);
        // (the first: an older `devcat mcp`, which doesn't send it)
        for (more, away) in [("", "true"), (r#","at_computer":false"#, "true"), (r#","at_computer":true"#, "false")] {
            let call: Call = serde_json::from_str(&call(more)).unwrap();
            assert_eq!(run_tool(&Away, call).await.content, away, "{more}");
        }
    }

    /// The marker is only on what the user starts in this computer's window, also when DevCat itself
    /// carries it (it was started from one of its terminals). Runs as a process of its own, without
    /// and with the marker, with a fake claude that writes down what it got.
    #[cfg(unix)]
    #[tokio::test]
    async fn only_the_windows_own_agents_are_marked_at_the_computer() {
        const CHILD: &str = "DEVCAT_TEST_MARKER_DIR";
        let Some(dir) = std::env::var_os(CHILD).map(PathBuf::from) else {
            use std::os::unix::fs::PermissionsExt;
            let dir = std::env::temp_dir().join(format!("devcat-marker-{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir_all(&dir).unwrap();
            let claude = dir.join("claude");
            std::fs::write(&claude, "#!/bin/sh\nprintf '%s' \"${DEVCAT_AT_COMPUTER-unset}\" > marker.part && mv marker.part marker\n").unwrap();
            std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
            let name = format!("{}::only_the_windows_own_agents_are_marked_at_the_computer", module_path!().split_once("::").unwrap().1);
            for inherited in [false, true] {
                let mut again = std::process::Command::new(std::env::current_exe().unwrap());
                again.args([name.as_str(), "--exact"]).env(CHILD, &dir).env("CLAUDE_PATH", &claude).env_remove(AT_COMPUTER);
                if inherited {
                    again.env(AT_COMPUTER, "1");
                }
                let out = again.output().unwrap();
                let said = String::from_utf8_lossy(&out.stdout);
                assert!(out.status.success() && said.contains("1 passed"), "inherited {inherited}: {said}");
            }
            let _ = std::fs::remove_dir_all(dir);
            return;
        };
        let inherited = at_computer();
        let folder = || {
            let d = dir.join(uuid::Uuid::new_v4().simple().to_string());
            std::fs::create_dir_all(&d).unwrap();
            d
        };
        let got = async |d: PathBuf| {
            for _ in 0..1000 {
                if let Ok(s) = std::fs::read_to_string(d.join("marker")) {
                    return s;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            panic!("the program didn't run");
        };
        for (origin, want) in [("desktop", "1"), ("phone:Ava's iPhone", "unset"), ("computer:Mini", "unset")] {
            let d = folder();
            crate::claude::pty::open(std::sync::Arc::new(|_, _| {}), &d.to_string_lossy(), Some("claude".into()), vec![], vec![], 80, 24, origin).await.unwrap();
            assert_eq!(got(d).await, want, "a terminal from {origin}");
        }
        for (owner, want) in [("main", "1"), ("win-2", "1"), (&crate::claude::runner::phone_owner("d1"), "unset"), ("phones", "unset"), ("integration:1", "unset")] {
            let d = folder();
            crate::claude::runner::start(&d.to_string_lossy(), Default::default(), owner).await.unwrap();
            assert_eq!(got(d).await, want, "a chat of {owner}");
        }
        // `devcat mcp` says what it got, and goes by it when it runs a call itself
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let info = Info { v: VERSION, port: listener.local_addr().unwrap().port(), token: token(), pid: 1 };
        let data = folder();
        write(&data.join(FILE), &info).unwrap();
        let heard = tokio::spawn(async move {
            let (s, _) = listener.accept().await.unwrap();
            let mut s = BufReader::new(s);
            let mut line = String::new();
            s.read_line(&mut line).await.unwrap();
            s.get_mut().write_all(b"{\"content\":\"\",\"is_error\":false}\n").await.unwrap();
            serde_json::from_str::<Call>(&line).unwrap().at_computer
        });
        call_at(&data, &Scope::default(), "claude-code", "away", &Value::Null, &data, Duration::from_secs(5)).await;
        assert_eq!(heard.await.unwrap(), inherited);
        let here = crate::mcp_server::call(std::sync::Arc::new(Away), Value::Null).await;
        assert_eq!(here.content, (!inherited).to_string());
        forget_at_computer();
        assert!(!at_computer());
    }

    #[test]
    fn an_answer_carries_the_tools_images() {
        // a 1×1 png
        const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
        let reply = Reply::of(ToolOutput::image("a shot", "image/png", PIXEL.into()));
        let read: Reply = serde_json::from_str(&serde_json::to_string(&reply).unwrap()).unwrap();
        assert_eq!(read.images, [Block::Image { media_type: "image/png".into(), data: PIXEL.into() }]);
        // text only: the line is as before
        assert!(!serde_json::to_string(&Reply::of(ToolOutput::ok("x"))).unwrap().contains("images"));
    }

    #[tokio::test]
    async fn calls_go_to_the_open_devcat_and_need_the_token() {
        crate::secrets::memory_only();
        crate::memory::tests::data();
        let data = std::env::temp_dir().join(format!("devcat-bridge-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data).unwrap();
        // a DevCat on a port of our own, so the test doesn't meet a real one
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let info = Info { v: VERSION, port: listener.local_addr().unwrap().port(), token: token(), pid: 1 };
        write(&data.join(FILE), &info).unwrap();
        let tok = info.token.clone();
        tokio::spawn(async move {
            loop {
                let (s, _) = listener.accept().await.unwrap();
                let tok = tok.clone();
                tokio::spawn(async move { serve(s, &tok).await });
            }
        });
        let scope = Scope { mcp: true, ..Scope::default() };
        let call = |name: &'static str, input: Value, secs: u64| {
            let (data, scope) = (data.clone(), scope.clone());
            async move { call_at(&data, &scope, "claude-code", name, &input, &data, Duration::from_secs(secs)).await }
        };
        // DevCat has memory tools: it runs the call and answers
        let out = call("memory_search", serde_json::json!({ "query": "nothing-matches-this-zz" }), 10).await;
        assert!(out.is_some_and(|o| !o.is_error), "memory_search runs in DevCat");
        // a tool DevCat doesn't have: run it here
        assert!(call("no_such_tool", serde_json::json!({}), 5).await.is_none());
        // a wrong token gets no answer
        let bad = Info { token: token(), ..info.clone() };
        write(&data.join(FILE), &bad).unwrap();
        let out = call("memory_search", serde_json::json!({}), 1).await;
        assert!(out.is_some_and(|o| o.is_error), "the stranger is refused");
        // no file: no DevCat
        std::fs::remove_file(data.join(FILE)).unwrap();
        assert!(call("memory_search", serde_json::json!({}), 1).await.is_none());
    }
}
