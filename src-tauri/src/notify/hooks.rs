//! Claude Code hooks → agent status. Every terminal running Claude Code gets
//! `--settings {hooks…}` whose hook command POSTs the hook input to a tiny HTTP listener on
//! 127.0.0.1 (random port, per-launch secret in the URL, a different token for each terminal). From those we know when an agent
//! starts working, finishes, or waits for the user, and report it as `agent-status` events
//! (desktop, phones) and push notifications. An agent CLI without hooks that writes its status into
//! its terminal (`osc.rs`) gets the same status and notifications (`report`).
use super::osc::{Report, State};
use once_cell::sync::{Lazy, OnceCell};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentStatus {
    pub pty_id: String,
    pub cwd: Option<String>,
    pub session_id: Option<String>,
    /// "working" | "idle" | "waiting"
    pub status: String,
    /// When `status` last changed (ms).
    pub since: i64,
    /// Waiting: what Claude asks for ("Claude needs your permission to use Bash").
    pub message: Option<String>,
    /// Idle after a turn: how long that turn ran (ms).
    pub last_turn_ms: Option<i64>,
    #[serde(skip)]
    turn_started: Option<i64>,
    /// When the last `Notification` hook came (ms).
    #[serde(skip)]
    note_at: i64,
}

/// What the hooks listener learned from one hook call, for notifications.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Finished { ran_ms: i64 },
    NeedsInput { message: String },
    Other,
}

struct Server {
    port: u16,
    /// The app secret: each terminal's URL carries `token_for(secret, its pty id)`, so a URL works for its own terminal only.
    secret: [u8; 16],
}

/// HMAC-SHA256 of the pty id under the secret, as hex.
pub(crate) fn token_for(secret: &[u8], pty_id: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut key = [0u8; 64];
    key[..secret.len().min(64)].copy_from_slice(&secret[..secret.len().min(64)]);
    let pad = |b: u8| key.iter().map(|k| k ^ b).collect::<Vec<u8>>();
    let inner = Sha256::new().chain_update(pad(0x36)).chain_update(pty_id.as_bytes()).finalize();
    hex::encode(Sha256::new().chain_update(pad(0x5c)).chain_update(inner).finalize())
}

/// The same hook twice (two settings with it) comes within this time; a later one is a new event.
const SAME_HOOK_MS: i64 = 2000;

static SERVER: OnceCell<Server> = OnceCell::new();
static AGENTS: Lazy<Mutex<HashMap<String, AgentStatus>>> = Lazy::new(Default::default);

pub struct HookLaunch {
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// Hook command: send the hook's JSON input (stdin) to DevCat; never fail the agent.
const HOOK_CMD: &str = r#"curl -s -m 3 -X POST -H 'content-type: application/json' --data-binary @- "$DEVCAT_HOOK_URL" >/dev/null 2>&1 || true"#;

fn settings_json() -> String {
    let cmd = serde_json::json!([{ "type": "command", "command": HOOK_CMD, "timeout": 5 }]);
    let all = serde_json::json!([{ "matcher": "", "hooks": cmd }]);
    let plain = serde_json::json!([{ "hooks": cmd }]);
    serde_json::json!({
        "hooks": {
            "UserPromptSubmit": plain,
            "Stop": plain,
            "Notification": all,
            "PostToolUse": all,
        }
    })
    .to_string()
}

/// Extra `claude` arguments and environment for the terminal `pty_id`, once the listener runs.
/// Unix only: the hook command needs a POSIX shell and curl.
pub fn launch(pty_id: &str) -> Option<HookLaunch> {
    if !cfg!(unix) {
        return None;
    }
    let s = SERVER.get()?;
    Some(HookLaunch {
        args: vec!["--settings".into(), settings_json()],
        env: vec![("DEVCAT_HOOK_URL".into(), format!("http://127.0.0.1:{}/hook/{}/{}", s.port, pty_id, token_for(&s.secret, pty_id)))],
    })
}

/// The terminal closed.
pub fn forget(pty_id: &str) {
    if AGENTS.lock().remove(pty_id).is_some() {
        super::emit("agent-gone", serde_json::json!({ "ptyId": pty_id }));
    }
}

pub fn all() -> Vec<AgentStatus> {
    AGENTS.lock().values().cloned().collect()
}

pub fn get(pty_id: &str) -> Option<AgentStatus> {
    AGENTS.lock().get(pty_id).cloned()
}

/// Apply one hook call to the agent's status (pure: tested without a server).
pub fn apply(pty_id: &str, hook: &Value, now: i64) -> (AgentStatus, Change) {
    let mut agents = AGENTS.lock();
    let a = agents.entry(pty_id.to_string()).or_insert_with(|| fresh(pty_id, now));
    let str_of = |k: &str| hook.get(k).and_then(Value::as_str).map(str::to_string);
    if let Some(c) = str_of("cwd") {
        a.cwd = Some(c);
    }
    if let Some(s) = str_of("session_id") {
        a.session_id = Some(s);
    }
    let set = |a: &mut AgentStatus, status: &str| {
        if a.status != status {
            a.status = status.to_string();
            a.since = now;
        }
    };
    let change = match str_of("hook_event_name").as_deref() {
        Some("UserPromptSubmit") => {
            a.turn_started = Some(now);
            a.message = None;
            set(a, "working");
            Change::Other
        }
        Some("PostToolUse") => {
            // A tool ran: any permission question was answered.
            a.message = None;
            if a.turn_started.is_none() {
                a.turn_started = Some(now);
            }
            set(a, "working");
            Change::Other
        }
        // The same hook twice (DevCat's `--settings` and the user's own settings both have it, for
        // `claude` started by hand in a DevCat shell): the second one, within `SAME_HOOK_MS`, is no news.
        Some("Stop") if a.status == "idle" && a.turn_started.is_none() && a.last_turn_ms.is_some() && now - a.since < SAME_HOOK_MS => Change::Other,
        Some("Stop") => {
            let ran = a.turn_started.take().map(|t| now - t).unwrap_or(0);
            a.last_turn_ms = Some(ran);
            a.message = None;
            set(a, "idle");
            Change::Finished { ran_ms: ran }
        }
        Some("Notification") => {
            let message = str_of("message").unwrap_or_else(|| "Claude needs your attention".into());
            // After a turn, Claude also says it's waiting for input; "finished" already covered that.
            let idle_reminder = str_of("notification_type").as_deref() == Some("idle_prompt") || message.to_lowercase().contains("waiting for your input");
            let again = a.status == "waiting" && a.message.as_deref() == Some(message.as_str()) && now - a.note_at < SAME_HOOK_MS;
            a.note_at = now;
            if (idle_reminder && a.status == "idle") || again {
                Change::Other
            } else {
                a.message = Some(message.clone());
                set(a, "waiting");
                Change::NeedsInput { message }
            }
        }
        _ => Change::Other,
    };
    (a.clone(), change)
}

/// A status the terminal `pty_id`'s program wrote into its output (`osc.rs`). `name`: what the
/// agent is called. None: nothing to tell (the same as before).
pub fn report(pty_id: &str, cwd: &str, name: &str, r: &Report, now: i64) -> Option<(AgentStatus, Change)> {
    let mut agents = AGENTS.lock();
    let new = !agents.contains_key(pty_id);
    let a = agents.entry(pty_id.to_string()).or_insert_with(|| fresh(pty_id, now));
    a.cwd.get_or_insert_with(|| cwd.to_string());
    let before = (a.status.clone(), a.message.clone());
    let set = |a: &mut AgentStatus, status: &str| {
        if a.status != status {
            a.status = status.to_string();
            a.since = now;
        }
    };
    let mut change = Change::Other;
    match r.state {
        State::Working => {
            a.turn_started.get_or_insert(now);
            a.message = None;
            set(a, "working");
        }
        State::Blocked => {
            let message = r.message.clone().unwrap_or_else(|| match r.kind.as_deref() {
                Some("permission") => format!("{name} asks for your permission"),
                Some("question") => format!("{name} has a question"),
                Some("auth") => format!("{name} needs you to sign in"),
                _ => format!("{name} needs your attention"),
            });
            a.message = Some(message.clone());
            set(a, "waiting");
            if before != (a.status.clone(), a.message.clone()) {
                change = Change::NeedsInput { message };
            }
        }
        // the end of a turn (a turn that failed ends too)
        State::Done | State::Error => {
            if let Some(started) = a.turn_started.take() {
                let ran = now - started;
                a.last_turn_ms = Some(ran);
                change = Change::Finished { ran_ms: ran };
            }
            a.message = None;
            set(a, "idle");
        }
        // at its prompt: after a start, `/clear`, or a turn the user stopped (no news)
        State::Idle | State::Clear => {
            a.turn_started = None;
            a.message = None;
            set(a, "idle");
        }
    }
    let same = !new && change == Change::Other && before == (a.status.clone(), a.message.clone());
    (!same).then(|| (a.clone(), change))
}

/// The terminal's agent is on another session now (None: one that can't be told). None: it has no
/// status, or was on it already.
pub fn set_session(pty_id: &str, session: Option<&str>) -> Option<AgentStatus> {
    let mut agents = AGENTS.lock();
    let a = agents.get_mut(pty_id)?;
    if a.session_id.as_deref() == session {
        return None;
    }
    a.session_id = session.map(str::to_string);
    Some(a.clone())
}

fn fresh(pty_id: &str, now: i64) -> AgentStatus {
    AgentStatus {
        pty_id: pty_id.to_string(),
        cwd: None,
        session_id: None,
        status: "idle".into(),
        since: now,
        message: None,
        last_turn_ms: None,
        turn_started: None,
        note_at: i64::MIN / 2,
    }
}

/// Start the listener (once).
pub async fn start() -> std::io::Result<()> {
    if SERVER.get().is_some() {
        return Ok(());
    }
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = listener.local_addr()?.port();
    let secret = crate::remote::store::random_bytes::<16>();
    let _ = SERVER.set(Server { port, secret });
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            tokio::spawn(handle(sock));
        }
    });
    Ok(())
}

async fn handle(mut sock: tokio::net::TcpStream) {
    let Some((path, body)) = read_request(&mut sock).await else { return };
    let _ = sock.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n").await;
    let Some(server) = SERVER.get() else { return };
    // /hook/<pty id>/<token>
    let mut parts = path.trim_start_matches('/').split('/');
    let (Some("hook"), Some(pty_id), Some(token)) = (parts.next(), parts.next(), parts.next()) else { return };
    if !crate::remote::constant_time_eq(token.as_bytes(), token_for(&server.secret, pty_id).as_bytes()) {
        return;
    }
    let Ok(hook) = serde_json::from_slice::<Value>(&body) else { return };
    came(pty_id, &hook, chrono::Utc::now().timestamp_millis()).await;
}

type Forward = Box<dyn Fn(&str, &Value, i64) + Send + Sync>;
static FORWARD: OnceCell<Forward> = OnceCell::new();

/// The terminal host (`claude::host`): hooks go on to the DevCat that is attached, which tells the user.
pub fn forward_to(f: impl Fn(&str, &Value, i64) + Send + Sync + 'static) {
    let _ = FORWARD.set(Box::new(f));
}

/// A hook of terminal `pty_id` that came at `at` (ms). The status changes at once, so hooks keep their order;
/// what's returned tells the user.
pub fn came(pty_id: &str, hook: &Value, at: i64) -> impl Future<Output = ()> + Send + 'static {
    let (status, change) = apply(pty_id, hook, at);
    let forwarded = FORWARD.get().map(|f| f(pty_id, &only_used(hook), at)).is_some();
    if !forwarded {
        super::emit("agent-status", serde_json::to_value(&status).unwrap_or_default());
    }
    async move {
        if !forwarded {
            super::on_change(&status, change).await;
        }
    }
}

/// What `apply` reads of a hook (a tool's result can be long).
fn only_used(hook: &Value) -> Value {
    let used = ["hook_event_name", "cwd", "session_id", "message", "notification_type"];
    Value::Object(used.iter().filter_map(|k| Some((k.to_string(), hook.get(*k)?.clone()))).collect())
}

/// The status as another process needs it to go on with it (`restore`).
pub fn export(pty_id: &str) -> Option<Value> {
    let a = get(pty_id)?;
    let mut v = serde_json::to_value(&a).ok()?;
    v["turnStarted"] = a.turn_started.into();
    v["noteAt"] = a.note_at.into();
    Some(v)
}

pub fn restore(v: Value) {
    let text = |k: &str| v[k].as_str().map(str::to_string);
    let (Some(pty_id), Some(status)) = (text("ptyId"), text("status")) else { return };
    let a = AgentStatus {
        pty_id: pty_id.clone(),
        cwd: text("cwd"),
        session_id: text("sessionId"),
        status,
        since: v["since"].as_i64().unwrap_or(0),
        message: text("message"),
        last_turn_ms: v["lastTurnMs"].as_i64(),
        turn_started: v["turnStarted"].as_i64(),
        note_at: v["noteAt"].as_i64().unwrap_or(i64::MIN / 2),
    };
    super::emit("agent-status", serde_json::to_value(&a).unwrap_or_default());
    AGENTS.lock().insert(pty_id, a);
}

/// Minimal HTTP/1.1 request reader: (path, body). Bodies over 1 MB are refused.
async fn read_request(sock: &mut tokio::net::TcpStream) -> Option<(String, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 16 * 1024];
    let read = async {
        let (head_end, len) = loop {
            let n = sock.read(&mut tmp).await.ok().filter(|n| *n > 0)?;
            buf.extend_from_slice(&tmp[..n]);
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&buf[..i]).to_ascii_lowercase();
                let len = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse().ok()).unwrap_or(0usize);
                break (i + 4, len);
            }
            if buf.len() > 64 * 1024 {
                return None;
            }
        };
        if len > 1024 * 1024 {
            return None;
        }
        while buf.len() < head_end + len {
            let n = sock.read(&mut tmp).await.ok().filter(|n| *n > 0)?;
            buf.extend_from_slice(&tmp[..n]);
        }
        let first = String::from_utf8_lossy(&buf[..head_end]).lines().next()?.to_string();
        let mut it = first.split_whitespace();
        let (method, path) = (it.next()?, it.next()?.to_string());
        (method == "POST").then(|| (path, buf[head_end..head_end + len].to_vec()))
    };
    tokio::time::timeout(std::time::Duration::from_secs(5), read).await.ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_hook_url_works_for_its_own_terminal_only() {
        let secret = [7u8; 16];
        let a = token_for(&secret, "pty-a");
        assert_eq!(a, token_for(&secret, "pty-a"));
        assert_ne!(a, token_for(&secret, "pty-b"));
        assert_ne!(a, token_for(&[8u8; 16], "pty-a"));
        assert_eq!(a.len(), 64);
    }

    #[test]
    fn turn_lifecycle() {
        let id = "t-lifecycle";
        let (s, c) = apply(id, &json!({ "hook_event_name": "UserPromptSubmit", "cwd": "/p", "session_id": "S" }), 1000);
        assert_eq!((s.status.as_str(), s.cwd.as_deref(), c), ("working", Some("/p"), Change::Other));
        let (s, c) = apply(id, &json!({ "hook_event_name": "Notification", "message": "Claude needs your permission to use Bash" }), 2000);
        assert_eq!(s.status, "waiting");
        assert_eq!(c, Change::NeedsInput { message: "Claude needs your permission to use Bash".into() });
        let (_, c) = apply(id, &json!({ "hook_event_name": "Notification", "message": "Claude needs your permission to use Bash" }), 2001);
        assert_eq!(c, Change::Other, "the same question twice is one note");
        let (s, _) = apply(id, &json!({ "hook_event_name": "PostToolUse" }), 3000);
        assert_eq!((s.status.as_str(), s.message), ("working", None));
        let (s, c) = apply(id, &json!({ "hook_event_name": "Stop" }), 61_000);
        assert_eq!((s.status.as_str(), s.last_turn_ms, c), ("idle", Some(60_000), Change::Finished { ran_ms: 60_000 }));
        // the same Stop twice (two settings with the hook): one "finished"
        let (_, c) = apply(id, &json!({ "hook_event_name": "Stop" }), 61_500);
        assert_eq!(c, Change::Other);
        // the same question later in the turn (a second Bash): news again
        let (_, c) = apply("t-lifecycle2", &json!({ "hook_event_name": "Notification", "message": "Claude needs your permission to use Bash" }), 10_000);
        assert_eq!(c, Change::NeedsInput { message: "Claude needs your permission to use Bash".into() });
        let (_, c) = apply("t-lifecycle2", &json!({ "hook_event_name": "Notification", "message": "Claude needs your permission to use Bash" }), 10_500);
        assert_eq!(c, Change::Other);
        let (_, c) = apply("t-lifecycle2", &json!({ "hook_event_name": "Notification", "message": "Claude needs your permission to use Bash" }), 20_000);
        assert_eq!(c, Change::NeedsInput { message: "Claude needs your permission to use Bash".into() });
        AGENTS.lock().remove("t-lifecycle2");
        // The "waiting for your input" reminder after a finished turn is not news.
        let (s, c) = apply(id, &json!({ "hook_event_name": "Notification", "message": "Claude is waiting for your input" }), 120_000);
        assert_eq!((s.status.as_str(), c), ("idle", Change::Other));
        assert!(get(id).is_some());
        AGENTS.lock().remove(id);
    }

    #[test]
    fn a_status_from_the_terminal_gives_the_same_news() {
        let id = "t-osc";
        let r = |state, kind: Option<&str>, message: Option<&str>| Report { state, kind: kind.map(str::to_string), message: message.map(str::to_string), id: None };
        let report = |r: Report, at| report(id, "/w/app", "Antigravity", &r, at);
        let (s, c) = report(r(State::Idle, None, None), 1000).expect("the first one tells it's there");
        assert_eq!((s.status.as_str(), s.cwd.as_deref(), c), ("idle", Some("/w/app"), Change::Other));
        assert_eq!(report(r(State::Idle, None, None), 1100), None, "nothing new");
        assert_eq!(report(r(State::Working, None, None), 2000).map(|(s, c)| (s.status, c)), Some(("working".into(), Change::Other)));
        assert_eq!(report(r(State::Working, None, None), 2500), None, "its title changed, nothing else");
        let ask = r(State::Blocked, Some("permission"), Some("Approve Bash: ls"));
        assert_eq!(report(ask.clone(), 3000).map(|(_, c)| c), Some(Change::NeedsInput { message: "Approve Bash: ls".into() }));
        assert_eq!(report(ask, 3100), None, "the same question is one note");
        let (s, c) = report(r(State::Blocked, Some("question"), None), 3200).unwrap();
        assert_eq!((s.message.as_deref(), c), (Some("Antigravity has a question"), Change::NeedsInput { message: "Antigravity has a question".into() }));
        assert_eq!(report(r(State::Working, None, None), 4000).map(|(s, _)| (s.message, s.status)), Some((None, "working".into())));
        let (s, c) = report(r(State::Done, None, Some("done")), 62_000).unwrap();
        assert_eq!((s.status.as_str(), s.last_turn_ms, c), ("idle", Some(60_000), Change::Finished { ran_ms: 60_000 }), "the turn began before the question");
        assert_eq!(report(r(State::Done, None, None), 62_100), None, "one end per turn");
        // a turn the user stopped isn't a finished one
        report(r(State::Working, None, None), 70_000);
        assert_eq!(report(r(State::Idle, None, None), 75_000).map(|(_, c)| c), Some(Change::Other));
        assert_eq!(set_session(id, Some("c1")).and_then(|a| a.session_id), Some("c1".into()));
        assert_eq!(set_session(id, Some("c1")), None);
        assert_eq!(set_session(id, None).map(|a| a.session_id), Some(None), "on one that can't be told");
        assert_eq!(set_session("t-osc-none", Some("c1")), None, "no status, none made up");
        AGENTS.lock().remove(id);
    }

    #[test]
    fn a_status_goes_on_in_another_process() {
        let id = "t-handover";
        apply(id, &json!({ "hook_event_name": "UserPromptSubmit", "cwd": "/p", "session_id": "S" }), 1000);
        let (was, _) = apply(id, &json!({ "hook_event_name": "Notification", "message": "May I?" }), 2000);
        let v = export(id).unwrap();
        AGENTS.lock().remove(id);
        restore(v);
        assert_eq!(get(id), Some(was));
        let (_, c) = apply(id, &json!({ "hook_event_name": "Stop" }), 5000);
        assert_eq!(c, Change::Finished { ran_ms: 4000 }, "the turn began before");
        AGENTS.lock().remove(id);
        let long = json!({ "hook_event_name": "PostToolUse", "tool_response": "x", "session_id": "S" });
        assert_eq!(only_used(&long), json!({ "hook_event_name": "PostToolUse", "session_id": "S" }));
    }

    #[test]
    fn settings_have_all_hooks() {
        let v: Value = serde_json::from_str(&settings_json()).unwrap();
        for k in ["UserPromptSubmit", "Stop", "Notification", "PostToolUse"] {
            assert!(v["hooks"][k][0]["hooks"][0]["command"].as_str().unwrap().contains("$DEVCAT_HOOK_URL"), "{k}");
        }
    }

    #[tokio::test]
    async fn listener_accepts_only_the_token() {
        start().await.unwrap();
        let s = SERVER.get().unwrap();
        let post = |path: String, body: &'static str| async move {
            let mut c = tokio::net::TcpStream::connect(("127.0.0.1", SERVER.get().unwrap().port)).await.unwrap();
            let req = format!("POST {path} HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{body}", body.len());
            c.write_all(req.as_bytes()).await.unwrap();
            let mut out = Vec::new();
            let _ = c.read_to_end(&mut out).await;
            String::from_utf8_lossy(&out).into_owned()
        };
        let body = r#"{"hook_event_name":"UserPromptSubmit"}"#;
        assert!(post(format!("/hook/t-bad/{}", "0".repeat(32)), body).await.starts_with("HTTP/1.1 204"));
        assert!(get("t-bad").is_none());
        // another terminal's token doesn't work for this one
        post(format!("/hook/t-other/{}", token_for(&s.secret, "t-good")), body).await;
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(get("t-other").is_none());
        post(format!("/hook/t-good/{}", token_for(&s.secret, "t-good")), body).await;
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert_eq!(get("t-good").map(|a| a.status), Some("working".into()));
        // hooks are offered on Unix only (`launch`)
        match launch("p1") {
            Some(l) => assert!(l.env[0].1.ends_with(&format!("/hook/p1/{}", token_for(&s.secret, "p1")))),
            None => assert!(!cfg!(unix), "Unix terminals get the hook"),
        }
        AGENTS.lock().remove("t-good");
    }
}
