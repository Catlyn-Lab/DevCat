//! What the user holds over agents on MCP, beside each connection's AI access:
//!
//! - **Pause AI access** (Sync MCP, `devcat mcp off`): a file, `<data>/mcp-paused`, read on every
//!   call, since `devcat mcp` is another process than the window. While it's there every DevCat
//!   tool an agent calls is refused.
//! - **Ask me before an agent changes data** (a connection's setting, `mcp_confirm`): a call that
//!   may change data waits for the user's yes in DevCat's window or on a phone paired with full
//!   access, which shows exactly what would run. Neither there (`devcat serve` without a phone,
//!   DevCat closed), no answer in time, or a run nobody watches: refused. The answer is a window
//!   command or that phone's (`remote/dispatch.rs`), never an agent's, a read-only device's, another
//!   computer's or a chat app's. What an agent does on an SSH session is answered in the window only.
//!
//! The DevCat Agent has its own prompts, so neither applies to it.
use crate::agent_tools::Scope;
use crate::error::{AppError, AppResult};
use crate::models::{ConnectionConfig, ConnectionKind};
use crate::remote::server::Client;
use devcat_harness::tools::{Tool, ToolOutput};
use once_cell::sync::{Lazy, OnceCell};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::oneshot;

const FILE: &str = "mcp-paused";
/// What an agent is told while access is paused.
pub const PAUSED: &str = "The user paused AI access in DevCat, so no DevCat tool works now. Don't retry or work around it: tell the user. They resume it in DevCat (Connections → Sync MCP) or with `devcat mcp on`.";
/// How long a question waits. Below the minute some agents give a tool call, so a late yes never
/// runs a change the agent has already given up on.
const WAIT: Duration = Duration::from_secs(45);
/// Questions open at once; the next ones are refused.
const WAITING_MAX: usize = 8;
/// A longer statement isn't read on a phone: it can only be refused there.
const PHONE_MAX: usize = 50_000;

static DIR: OnceCell<PathBuf> = OnceCell::new();

pub fn init(data_dir: PathBuf) {
    let _ = DIR.set(data_dir);
}

pub fn paused() -> bool {
    DIR.get().is_some_and(|d| d.join(FILE).exists())
}

/// Pause or resume AI access for every agent on MCP.
pub fn set_paused(on: bool) -> AppResult<()> {
    let path = DIR.get().ok_or_else(|| AppError::msg("DevCat isn't ready yet"))?.join(FILE);
    if on {
        std::fs::write(&path, b"")?;
        // what waits for an answer is refused
        WAITING.lock().clear();
    } else if path.exists() {
        std::fs::remove_file(&path)?;
    }
    crate::events::emit("mcp-paused", on);
    show_paused();
    Ok(())
}

/// The app menu's tick follows the pause (`devcat mcp off` changes it from another process).
pub fn show_paused() {
    #[cfg(all(feature = "gui", target_os = "macos"))]
    if let Some(app) = crate::events::app() {
        crate::windows::show_paused(app, paused());
    }
}

/// A change waiting for the user's OK: exactly what the agent asked to run.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ask {
    pub id: String,
    /// The agent, as `devcat mcp` names it.
    pub agent: String,
    pub connection: String,
    pub tool: String,
    /// The call's input, readable.
    pub statement: String,
    /// Answered in the window only (an SSH session: the SSH workbench stays off phones).
    #[serde(skip)]
    pub at_computer: bool,
}

static WAITING: Lazy<Mutex<HashMap<String, (Ask, oneshot::Sender<bool>)>>> = Lazy::new(Default::default);

/// The call's input as the user reads it: the query as it is, the rest as named values.
fn statement(input: &Value) -> String {
    let Some(map) = input.as_object() else { return input.to_string() };
    map.iter()
        .filter(|(k, _)| !matches!(k.as_str(), "connection" | "session"))
        .map(|(k, v)| match v.as_str() {
            Some(s) if s.contains('\n') => format!("{k}:\n{s}"),
            Some(s) => format!("{k}: {s}"),
            None => format!("{k}: {}", serde_json::to_string_pretty(v).unwrap_or_default()),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The database a change through `c` runs on: the call's, else the connection's.
pub(crate) fn database(c: &ConnectionConfig, input: &Value) -> String {
    let given = |s: Option<&str>| s.map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    // the path of a connection string, past any login in it
    let from_url = || {
        let rest = c.url.as_deref()?.split_once("://")?.1;
        let rest = rest.rsplit_once('@').map_or(rest, |(_, r)| r);
        given(rest.split(['?', '#']).next()?.split_once('/').map(|(_, db)| db))
    };
    // `…;Database=x`, `;databaseName=x` (SQL Server's ADO and JDBC strings)
    let from_params = || {
        c.url.as_deref()?.split(';').filter_map(|p| p.split_once('=')).find(|(k, _)| matches!(k.trim().to_ascii_lowercase().as_str(), "database" | "databasename" | "initial catalog")).and_then(|(_, v)| given(Some(v)))
    };
    given(input.get("database").and_then(Value::as_str)).or_else(|| given(c.database.as_deref())).or_else(from_params).or_else(from_url).unwrap_or_else(|| match c.kind {
        ConnectionKind::Sqlite => c.file_path.clone().unwrap_or_else(|| "main".into()),
        ConnectionKind::Postgres => "postgres".into(),
        ConnectionKind::Redis => "0".into(),
        _ => "(none set: the server's default)".into(),
    })
}

/// The statement as it's asked: for a database tool, the database it runs on comes first.
fn asked_text(c: &ConnectionConfig, tool: &str, input: &Value) -> String {
    let Some(map) = input.as_object().filter(|_| tool.starts_with("db_")) else { return statement(input) };
    let mut all = serde_json::Map::new();
    all.insert("database".into(), database(c, input).into());
    all.extend(map.iter().filter(|(k, _)| *k != "database").map(|(k, v)| (k.clone(), v.clone())));
    statement(&Value::Object(all))
}

/// Whether `c` is still saved as it was when the user was asked.
fn unchanged(c: &ConnectionConfig, now: &[ConnectionConfig]) -> bool {
    now.iter().find(|x| x.id == c.id).is_some_and(|x| json!(x) == json!(c))
}

/// Takes the question away however it ends: answered, timed out, or the call was dropped.
struct Asked(String);

impl Drop for Asked {
    fn drop(&mut self) {
        WAITING.lock().remove(&self.0);
        let gone = json!({ "id": self.0 });
        phones().iter().for_each(|c| c.send_event("mcp-approval-resolved", gone.clone()));
        crate::events::emit("mcp-approval-resolved", gone);
    }
}

/// Whether this device may see and answer the questions: a phone or browser paired with full access.
/// Another computer has its own DevCat and no prompt for this one's.
pub(crate) fn may_answer(c: &Client) -> bool {
    !c.readonly() && !c.is_computer()
}

fn phones() -> Vec<Arc<Client>> {
    crate::remote::connected_clients().into_iter().filter(|c| may_answer(c)).collect()
}

/// A question as a phone gets it. One too long to read there comes cut, with `tooLong`.
fn for_phone(a: &Ask) -> Value {
    let long = a.statement.chars().count() > PHONE_MAX;
    let mut v = json!(a);
    v["tooLong"] = json!(long);
    v["agent"] = json!(crate::rooms_tools::client_label(&a.agent));
    if long {
        v["statement"] = json!(a.statement.chars().take(2000).collect::<String>());
    }
    v
}

fn refused(why: &str) -> ToolOutput {
    ToolOutput::err(format!("Not run: {why}"))
}

/// Called by a tool before it changes data through `c`, after every other check passed: for a
/// connection set to ask, waits for the user's yes.
pub(crate) async fn ask_first(scope: &Scope, c: &ConnectionConfig, tool: &str, input: &Value) -> Result<(), ToolOutput> {
    if !scope.mcp || c.mcp_confirm != Some(true) {
        return Ok(());
    }
    if scope.unattended {
        return Err(refused(&format!("the user approves every change on {}, and nobody watches this run.", c.name)));
    }
    // SSH sessions are desktop only (AGENTS.md)
    let at_computer = c.kind == ConnectionKind::Ssh;
    if crate::events::headless() && (at_computer || phones().is_empty()) {
        let or = if at_computer { "" } else { " (or DevCat Mobile, on a phone paired with full access)" };
        return Err(refused(&format!("the user approves every change on {} in DevCat's window{or}, which isn't open. Ask them to open it, then try again.", c.name)));
    }
    let ask = Ask {
        id: uuid::Uuid::new_v4().to_string(),
        agent: scope.agent.clone().unwrap_or_else(|| "an agent".into()),
        connection: c.name.clone(),
        tool: tool.to_string(),
        statement: asked_text(c, tool, input),
        at_computer,
    };
    wait(ask, WAIT).await?;
    let now = crate::state::St::try_get().and_then(|st| st.store.load_all().ok()).unwrap_or_default();
    if !unchanged(c, &now) {
        return Err(refused(&format!("{} was changed while the question waited. Try again, and the user is asked about it as it is now.", c.name)));
    }
    Ok(())
}

async fn wait(ask: Ask, limit: Duration) -> Result<(), ToolOutput> {
    let (tx, rx) = oneshot::channel();
    {
        let mut w = WAITING.lock();
        if w.len() >= WAITING_MAX {
            return Err(refused("several changes wait for the user's answer in DevCat already."));
        }
        w.insert(ask.id.clone(), (ask.clone(), tx));
    }
    let _asked = Asked(ask.id.clone());
    if !ask.at_computer {
        let shown = for_phone(&ask);
        phones().iter().for_each(|c| c.send_event("mcp-approval", shown.clone()));
        // only for a question that was taken. It names neither the connection nor the change: it
        // also goes to chat apps, which can't answer
        let body = format!("{} asks to change data. Answer in DevCat or DevCat Mobile within {} seconds.", crate::rooms_tools::client_label(&ask.agent), WAIT.as_secs());
        crate::rt::spawn(async move { crate::notify::job("Approval · DevCat", &body, true, None).await });
    }
    crate::events::emit("mcp-approval", &ask);
    match tokio::time::timeout(limit, rx).await {
        // paused meanwhile (perhaps from another process): that wins over the yes
        Ok(Ok(true)) if !paused() => Ok(()),
        Ok(_) => Err(refused("the user didn't allow it.")),
        Err(_) => Err(refused(&format!("the user didn't answer within {} s. Ask them to watch DevCat, then try again.", limit.as_secs()))),
    }
}

/// How long a call may take: the tool's own limit, and the time a question may wait first.
pub(crate) fn limit(t: &dyn Tool, input: &Value) -> Duration {
    let asks = crate::state::St::try_get().is_some_and(|st| st.store.load_all().is_ok_and(|all| all.iter().any(|c| c.mcp_confirm == Some(true))));
    t.timeout(input) + if asks { WAIT } else { Duration::ZERO }
}

// ---------- a phone's answer (`remote/dispatch.rs` checked that it may)

/// The last changes phones answered, for the phone activity log (`dispatch::audit_detail`).
static ANSWERED: Mutex<VecDeque<(String, String)>> = Mutex::new(VecDeque::new());

/// What waits for an answer a phone may give.
pub fn pending_for_phone() -> Vec<Value> {
    WAITING.lock().values().filter(|(a, _)| !a.at_computer).map(|(a, _)| for_phone(a)).collect()
}

/// A phone's answer to a question it was shown.
pub fn answer_from_phone(id: &str, ok: bool) -> AppResult<()> {
    let tx = {
        let mut w = WAITING.lock();
        let (ask, _) = w.get(id).filter(|(a, _)| !a.at_computer).ok_or_else(gone)?;
        if ok && ask.statement.chars().count() > PHONE_MAX {
            return Err(AppError::msg("That change is too long to check on a phone. Allow it in DevCat on the computer."));
        }
        let mut answered = ANSWERED.lock();
        answered.push_back((id.to_string(), format!("{}: {} {} on {}", if ok { "allowed" } else { "refused" }, ask.agent, ask.tool, ask.connection)));
        if answered.len() > WAITING_MAX {
            answered.pop_front();
        }
        w.remove(id).ok_or_else(gone)?.1
    };
    tx.send(ok).map_err(|_| gone())
}

/// What a phone answered to the question `id`, in a line.
pub fn answered(id: &str) -> Option<String> {
    ANSWERED.lock().iter().find(|(i, _)| i == id).map(|(_, l)| l.clone())
}

fn gone() -> AppError {
    AppError::msg("That request is gone (it timed out or was answered).")
}

// ---------- commands (the window's only)

#[cfg_attr(feature = "gui", tauri::command)]
pub async fn mcp_paused() -> AppResult<bool> {
    Ok(paused())
}

#[cfg_attr(feature = "gui", tauri::command)]
pub async fn mcp_set_paused(on: bool) -> AppResult<()> {
    set_paused(on)
}

/// Changes waiting for the user (a window that opens later shows them).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn mcp_approval_pending() -> AppResult<Vec<Ask>> {
    Ok(WAITING.lock().values().map(|(a, _)| a.clone()).collect())
}

/// The user's answer (`ok`: run it, as shown).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn mcp_approval_answer(id: String, ok: bool) -> AppResult<()> {
    let (_, tx) = WAITING.lock().remove(&id).ok_or_else(gone)?;
    tx.send(ok).map_err(|_| gone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn(confirm: bool) -> ConnectionConfig {
        serde_json::from_value(json!({ "id": "c", "name": "shop-db", "kind": "postgres", "mcpConfirm": confirm })).unwrap()
    }

    fn ask(id: &str) -> Ask {
        Ask { id: id.into(), agent: "codex".into(), connection: "shop-db".into(), tool: "db_query".into(), statement: "DELETE FROM t".into(), at_computer: false }
    }

    async fn asked(id: &str) {
        while !WAITING.lock().contains_key(id) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    #[tokio::test]
    async fn only_the_users_yes_lets_a_change_run() {
        for (id, answer, ok) in [("yes", Some(true), true), ("no", Some(false), false), ("silent", None, false)] {
            let waiting = tokio::spawn(wait(ask(id), Duration::from_millis(400)));
            if let Some(a) = answer {
                asked(id).await;
                mcp_approval_answer(id.into(), a).await.unwrap();
            }
            assert_eq!(waiting.await.unwrap().is_ok(), ok, "{id}");
            assert!(!WAITING.lock().contains_key(id), "{id}: the question is gone");
        }
        assert!(mcp_approval_answer("gone".into(), true).await.is_err());
    }

    #[tokio::test]
    async fn only_a_phone_with_full_access_answers() {
        use crate::remote::dispatch::call;
        let answer = |id: &str, ok: bool| json!({ "id": id, "ok": ok });
        let (full, readonly, computer) = (Client::for_test("full", "android", "app"), Client::for_test("readonly", "android", "app"), Client::for_test("full", "macos", "app"));
        let secs = Duration::from_secs(5);

        let waiting = tokio::spawn(wait(ask("ph-yes"), secs));
        asked("ph-yes").await;
        for c in [&readonly, &computer] {
            assert!(call(c, "mcp_approval_pending", &json!({})).await.is_err());
            assert!(call(c, "mcp_approval_answer", &answer("ph-yes", true)).await.is_err());
        }
        let l = call(&full, "mcp_approval_pending", &json!({})).await.unwrap();
        let q = l.as_array().unwrap().iter().find(|q| q["id"] == "ph-yes").unwrap();
        assert_eq!((q["statement"].as_str(), q["tooLong"].as_bool()), (Some("DELETE FROM t"), Some(false)));
        call(&full, "mcp_approval_answer", &answer("ph-yes", true)).await.unwrap();
        assert!(waiting.await.unwrap().is_ok());
        assert_eq!(answered("ph-yes").unwrap(), "allowed: codex db_query on shop-db");
        assert!(call(&full, "mcp_approval_answer", &answer("ph-yes", true)).await.is_err(), "answered once");

        // an SSH session's change isn't a phone's to see or answer
        let waiting = tokio::spawn(wait(Ask { at_computer: true, ..ask("ph-ssh") }, secs));
        asked("ph-ssh").await;
        assert!(pending_for_phone().iter().all(|q| q["id"] != "ph-ssh"));
        assert!(answer_from_phone("ph-ssh", true).is_err());
        mcp_approval_answer("ph-ssh".into(), false).await.unwrap();
        assert!(waiting.await.unwrap().is_err());

        // one too long to read there can only be refused
        let waiting = tokio::spawn(wait(Ask { statement: "x".repeat(PHONE_MAX + 1), ..ask("ph-long") }, secs));
        asked("ph-long").await;
        let q = pending_for_phone().into_iter().find(|q| q["id"] == "ph-long").unwrap();
        assert!(q["tooLong"] == true && q["statement"].as_str().unwrap().len() == 2000);
        assert!(answer_from_phone("ph-long", true).is_err());
        answer_from_phone("ph-long", false).unwrap();
        assert!(waiting.await.unwrap().is_err());
    }

    #[tokio::test]
    async fn without_a_window_a_connection_that_asks_refuses() {
        let mcp = Scope { mcp: true, ..Scope::default() };
        let input = json!({ "connection": "shop-db", "query": "DELETE FROM t" });
        let e = ask_first(&mcp, &conn(true), "db_query", &input).await.unwrap_err();
        assert!(e.content.contains("isn't open"), "{}", e.content);
        assert!(ask_first(&mcp, &conn(false), "db_query", &input).await.is_ok(), "not set to ask");
        assert!(ask_first(&Scope::default(), &conn(true), "db_query", &input).await.is_ok(), "the DevCat Agent asks its own way");
        let unattended = Scope { mcp: true, unattended: true, ..Scope::default() };
        assert!(ask_first(&unattended, &conn(true), "db_query", &input).await.unwrap_err().content.contains("nobody watches"));
    }

    #[test]
    fn a_database_change_names_its_database_and_a_changed_connection_is_refused() {
        let mut c = conn(true);
        let input = json!({ "connection": "shop-db", "query": "DELETE FROM t" });
        assert_eq!(asked_text(&c, "db_query", &input), "database: postgres\nquery: DELETE FROM t");
        c.url = Some("Server=db;Database=live;User Id=app".into());
        assert_eq!(database(&c, &input), "live");
        c.url = Some("jdbc:sqlserver://db:1433;databaseName=live".into());
        assert_eq!(database(&c, &input), "live");
        c.url = Some("postgres://app:p/w@db:5432/live?sslmode=require".into());
        assert_eq!(database(&c, &input), "live");
        c.database = Some("shop".into());
        assert_eq!(database(&c, &input), "shop");
        assert_eq!(database(&c, &json!({ "database": "other" })), "other");

        assert!(unchanged(&c, std::slice::from_ref(&c)));
        let moved = ConnectionConfig { host: "elsewhere".into(), ..c.clone() };
        assert!(!unchanged(&c, &[moved]) && !unchanged(&c, &[]));
    }

    #[test]
    fn the_user_reads_the_whole_statement() {
        assert_eq!(statement(&json!({ "connection": "x", "query": "DELETE\nFROM t", "database": "shop" })), "query:\nDELETE\nFROM t\ndatabase: shop");
    }
}
