//! What the user holds over agents on MCP, beside each connection's AI access:
//!
//! - **Pause AI access** (Sync MCP, `devcat mcp off`): a file, `<data>/mcp-paused`, read on every
//!   call, since `devcat mcp` is another process than the window. While it's there every DevCat
//!   tool an agent calls is refused.
//! - **Ask me before an agent changes data** (a connection's setting, `mcp_confirm`): a call that
//!   may change data waits for the user's yes in DevCat's window, which shows exactly what would
//!   run. No window (`devcat serve`, DevCat closed), no answer in time, or a run nobody watches:
//!   refused. The answer is a window command only, never an agent's, a phone's or a chat app's.
//!
//! The DevCat Agent has its own prompts, so neither applies to it.
use crate::agent_tools::Scope;
use crate::error::{AppError, AppResult};
use crate::models::ConnectionConfig;
use devcat_harness::tools::{Tool, ToolOutput};
use once_cell::sync::{Lazy, OnceCell};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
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
    Ok(())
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

/// Takes the question away however it ends: answered, timed out, or the call was dropped.
struct Asked(String);

impl Drop for Asked {
    fn drop(&mut self) {
        WAITING.lock().remove(&self.0);
        crate::events::emit("mcp-approval-resolved", json!({ "id": self.0 }));
    }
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
    if crate::events::headless() {
        return Err(refused(&format!("the user approves every change on {} in DevCat's window, which isn't open. Ask them to open DevCat, then try again.", c.name)));
    }
    let ask = Ask {
        id: uuid::Uuid::new_v4().to_string(),
        agent: scope.agent.clone().unwrap_or_else(|| "an agent".into()),
        connection: c.name.clone(),
        tool: tool.to_string(),
        statement: statement(input),
    };
    wait(ask, WAIT).await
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
    let gone = || AppError::msg("That request is gone (it timed out or was answered).");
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
        Ask { id: id.into(), agent: "codex".into(), connection: "shop-db".into(), tool: "db_query".into(), statement: "DELETE FROM t".into() }
    }

    #[tokio::test]
    async fn only_the_users_yes_lets_a_change_run() {
        for (id, answer, ok) in [("yes", Some(true), true), ("no", Some(false), false), ("silent", None, false)] {
            let waiting = tokio::spawn(wait(ask(id), Duration::from_millis(400)));
            if let Some(a) = answer {
                while !WAITING.lock().contains_key(id) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                mcp_approval_answer(id.into(), a).await.unwrap();
            }
            assert_eq!(waiting.await.unwrap().is_ok(), ok, "{id}");
            assert!(!WAITING.lock().contains_key(id), "{id}: the question is gone");
        }
        assert!(mcp_approval_answer("gone".into(), true).await.is_err());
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
    fn the_user_reads_the_whole_statement() {
        assert_eq!(statement(&json!({ "connection": "x", "query": "DELETE\nFROM t", "database": "shop" })), "query:\nDELETE\nFROM t\ndatabase: shop");
    }
}
