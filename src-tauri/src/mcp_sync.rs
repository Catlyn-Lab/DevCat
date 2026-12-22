//! Sync MCP: writes DevCat's MCP server (`devcat mcp`, see `mcp_server.rs`) into the coding
//! agents' configs, so Claude Code, Codex, Cursor, Gemini, Command Code and OpenCode find the user's
//! connections without setting anything up.
//!
//! - Claude Code (`~/.claude.json`): one entry for every folder (`mcpServers.devcat`), and one per
//!   code folder of a project (`projects["<folder>"].mcpServers.devcat`, Claude's private "local"
//!   scope: nothing goes into the repository, and it wins over the shared entry).
//! - Codex (`~/.codex/config.toml`), Cursor (`~/.cursor/mcp.json`), Gemini (`~/.gemini/settings.json`),
//!   Command Code (`~/.commandcode/mcp.json`, its user scope):
//!   one entry; the server picks the project from the folder the agent works in.
//! - OpenCode (`~/.config/opencode/opencode.json`, or `.jsonc`): the same, under `mcp`.
//! - Claude Desktop (`claude_desktop_config.json` in its app folder), GitHub Copilot, which VS Code
//!   and Copilot CLI read (`~/.copilot/mcp-config.json`), Windsurf (Devin Desktop's
//!   `~/.config/devin/mcp_config.json`, and `~/.codeium/windsurf/mcp_config.json`), Cline CLI
//!   (`~/.cline/data/settings/cline_mcp_settings.json`) and Zed (`~/.config/zed/settings.json`,
//!   under `context_servers`): edited in place, comments and layout kept (`jsonc_servers`).
//!
//! Every entry says who it is for (`--agent <id>`), for projects only some agents reach. Once the
//! user has synced, the open DevCat watches the configs and puts a changed or removed entry back
//! ([`watch`]); [`snippet`] is the entry to paste into an agent DevCat doesn't write.
//!
//! An agent the user switches off loses DevCat's entry and isn't given it again; [`remove`] takes it
//! out of all of them and stops the syncing.
//!
//! An existing DevCat entry (named `devcat`, or any `devcat mcp` command) is replaced, never
//! duplicated, and entries for folders no project has any more are removed. Other servers are
//! left alone, except look-alikes the user ticks: servers pointing at one of their connections
//! (say `server-postgres postgres://localhost:5432/shop`), which DevCat replaces.
//! Each file is backed up once (`<file>.devcat-bak`) and written atomically.
use crate::error::{AppError, AppResult};
use crate::models::{ConnectionConfig, ConnectionKind, Project};
use crate::state::St;
use devcat_harness::mcp::is_devcat_server;
use jsonc_parser::cst::{CstInputValue, CstObjectProp, CstRootNode};
use once_cell::sync::OnceCell;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

/// The servers' name in every config.
pub const NAME: &str = "devcat";

/// The agents Sync MCP knows: the name shown, and the id `--agent` and a project's allowed
/// agents use.
pub const AGENTS: [(&str, &str); 11] = [
    ("Claude Code", "claude-code"),
    ("Codex", "codex"),
    ("Cursor", "cursor"),
    ("Gemini CLI", "gemini"),
    ("Command Code", "command-code"),
    ("OpenCode", "opencode"),
    ("Claude Desktop", "claude-desktop"),
    ("GitHub Copilot", "copilot"),
    ("Windsurf", "windsurf"),
    ("Cline", "cline"),
    ("Zed", "zed"),
];

fn all_agents() -> Vec<String> {
    AGENTS.iter().map(|a| a.0.to_string()).collect()
}

fn id_of(agent: &str) -> &'static str {
    AGENTS.iter().find(|a| a.0 == agent).map(|a| a.1).unwrap_or("")
}

/// What a sync does (preview) or did.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub changes: Vec<Change>,
    pub lookalikes: Vec<Lookalike>,
    /// Agents found on this computer.
    pub agents: Vec<String>,
    /// Agents switched off: DevCat's entry is taken out of them.
    pub off: Vec<String>,
    pub notes: Vec<String>,
    /// Synced before: DevCat keeps the configs up to date as projects change.
    pub enabled: bool,
    /// The user said "not now" to setting it up.
    pub dismissed: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub agent: String,
    pub file: String,
    /// "Every folder", or the project and its folder.
    pub scope: String,
    pub action: Action,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Add,
    Update,
    Remove,
    Unchanged,
}

/// Another MCP server that reaches one of the user's connections.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Lookalike {
    /// Pass back to [`mcp_sync_apply`] to replace it.
    pub id: String,
    pub agent: String,
    pub file: String,
    pub scope: String,
    /// The server's name in that config.
    pub server: String,
    pub connection: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncState {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    dismissed: bool,
    /// Agents the user switched off.
    #[serde(default)]
    off: Vec<String>,
}

static DATA_DIR: OnceCell<PathBuf> = OnceCell::new();
/// Where the agents' configs are looked for, if not the user's home (the dev bridge).
static HOME: OnceCell<PathBuf> = OnceCell::new();
/// One sync at a time (auto syncs after project changes can overlap with the button).
static LOCK: Mutex<()> = Mutex::new(());

pub fn init(data_dir: PathBuf) {
    let _ = DATA_DIR.set(data_dir);
}

/// Look for the agents' configs here instead of the home folder.
pub fn set_home(dir: PathBuf) {
    let _ = HOME.set(dir);
}

/// The folder the agents' configs live under (the home folder, or the dev bridge's).
pub(crate) fn home() -> Option<PathBuf> {
    HOME.get().cloned().or_else(dirs::home_dir)
}

fn state_path() -> AppResult<PathBuf> {
    DATA_DIR.get().map(|d| d.join("mcp-sync.json")).ok_or_else(|| AppError::msg("DevCat isn't ready yet"))
}

fn load_state() -> SyncState {
    state_path().ok().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save_state(s: &SyncState) -> AppResult<()> {
    std::fs::write(state_path()?, serde_json::to_string_pretty(s)?)?;
    Ok(())
}

/// Everything a sync reads.
struct Env {
    home: PathBuf,
    /// The `devcat` program the agents start.
    exe: String,
    /// `--data-dir`, when not the app's default.
    data_dir: Option<String>,
    projects: Vec<Project>,
    connections: Vec<ConnectionConfig>,
    /// Config folders of the Claude Code connections with a login of their own (`ai::claude_account`):
    /// each has its own `.claude.json`.
    claude_accounts: Vec<PathBuf>,
    /// Agents DevCat stays out of.
    off: Vec<String>,
}

impl Env {
    fn current() -> AppResult<Env> {
        let st = St::try_get().ok_or_else(|| AppError::msg("DevCat isn't ready yet"))?;
        let home = HOME.get().cloned().or_else(dirs::home_dir).ok_or_else(|| AppError::msg("Can't find your home folder"))?;
        let (exe, data_dir) = program()?;
        Ok(Env { home, exe, data_dir, projects: st.projects.list()?, connections: st.store.load_all()?, claude_accounts: crate::ai::claude_account_dirs(), off: load_state().off })
    }

    fn wants(&self, agent: &str) -> bool {
        !self.off.iter().any(|a| a == agent)
    }

    fn args(&self, agent: &str, project: Option<&str>, extra: &[&str]) -> Vec<String> {
        let mut a = vec!["mcp".to_string()];
        let id = id_of(agent);
        if !id.is_empty() {
            a.extend(["--agent".to_string(), id.to_string()]);
        }
        if let Some(id) = project {
            a.extend(["--project".to_string(), id.to_string()]);
        }
        a.extend(extra.iter().map(|s| s.to_string()));
        if let Some(d) = &self.data_dir {
            a.extend(["--data-dir".to_string(), d.clone()]);
        }
        a
    }

    /// Code folders with their project (projects without folders have none).
    fn folders(&self) -> Vec<(&Project, &str)> {
        self.projects.iter().flat_map(|p| p.folders.iter().map(move |f| (p, f.as_str()))).collect()
    }

    /// DevCat's entry as `agent` writes its MCP servers (`vscode` and others: the plain form).
    fn entry(&self, agent: &str, project: Option<&str>) -> Value {
        let extra: &[&str] = if agent == "Cursor" { &["--folder", "${workspaceFolder}"] } else { &[] };
        let args = self.args(agent, project, extra);
        match agent {
            "Claude Code" => json!({ "type": "stdio", "command": self.exe, "args": args, "env": {} }),
            "OpenCode" => {
                let mut command = vec![self.exe.clone()];
                command.extend(args);
                json!({ "type": "local", "command": command, "enabled": true })
            }
            "GitHub Copilot" => json!({ "type": "stdio", "command": self.exe, "args": args, "tools": ["*"] }),
            "Zed" => json!({ "command": self.exe, "args": args, "env": {} }),
            _ => json!({ "command": self.exe, "args": args }),
        }
    }

    fn shown(&self, p: &Path) -> String {
        match p.strip_prefix(&self.home) {
            Ok(rest) => format!("~/{}", rest.to_string_lossy().replace('\\', "/")),
            Err(_) => p.to_string_lossy().to_string(),
        }
    }
}

/// The `devcat` program the agents start, and its `--data-dir` when not the app's default.
fn program() -> AppResult<(String, Option<String>)> {
    let exe = match appimage() {
        Some(file) => file,
        None => std::env::current_exe()?,
    };
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    if in_appimage_mount(&exe) {
        return Err(AppError::msg("DevCat runs from a temporary AppImage mount, which is gone once DevCat quits: start it from the AppImage file to sync MCP"));
    }
    let exe = exe.to_string_lossy().to_string();
    let data_dir = DATA_DIR.get().filter(|d| Some(d.as_path()) != crate::cli::default_data_dir().as_deref()).map(|d| d.to_string_lossy().to_string());
    Ok((exe, data_dir))
}

/// The AppImage file DevCat runs from (Linux). Inside an AppImage the running binary sits in a
/// temporary mount (`/tmp/.mount_DevCat…/usr/bin/devcat`) that goes away when DevCat quits, and
/// another local user can create that path in the shared `/tmp` afterwards: agents' configs must
/// name the AppImage itself (which passes `mcp …` on to DevCat).
fn appimage() -> Option<PathBuf> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let file = PathBuf::from(std::env::var_os("APPIMAGE")?);
    (file.is_absolute() && file.is_file()).then_some(file)
}

/// Whether `exe` is inside an AppImage's temporary mount (see `appimage`).
fn in_appimage_mount(exe: &Path) -> bool {
    cfg!(target_os = "linux") && exe.components().any(|c| c.as_os_str().to_string_lossy().starts_with(".mount_"))
}

/// `--mcp-config` for one Claude Code run DevCat starts itself (a ticket): `devcat mcp` for
/// `folder`, in `project` when given (else the project whose code folder holds it). The run
/// works on the tracker's text with nobody watching, so it's `--unattended` (`Scope::unattended`):
/// no boards, jobs, DevCat's setup, notes or rooms.
pub fn run_config(project: Option<&str>, folder: &Path) -> AppResult<Value> {
    let (exe, data_dir) = program()?;
    let mut args = vec!["mcp".to_string(), "--unattended".to_string()];
    if let Some(id) = project {
        args.extend(["--project".to_string(), id.to_string()]);
    }
    args.extend(["--folder".to_string(), folder.to_string_lossy().to_string()]);
    if let Some(d) = data_dir {
        args.extend(["--data-dir".to_string(), d]);
    }
    Ok(json!({ "mcpServers": { NAME: { "type": "stdio", "command": exe, "args": args, "env": {} } } }))
}

/// `--mcp-config` for Claude Code on this computer working on an SSH session's server
/// (`claude/ssh_claude.rs`): `devcat mcp` as an agent of the window gets it (not unattended), in
/// the session's project, so its `ssh_*` tools reach that session.
pub fn ssh_config(project: Option<&str>, folder: &Path) -> AppResult<Value> {
    let (exe, data_dir) = program()?;
    let mut args = vec!["mcp".to_string()];
    if let Some(id) = project {
        args.extend(["--project".to_string(), id.to_string()]);
    }
    args.extend(["--folder".to_string(), folder.to_string_lossy().to_string()]);
    if let Some(d) = data_dir {
        args.extend(["--data-dir".to_string(), d]);
    }
    Ok(json!({ "mcpServers": { NAME: { "type": "stdio", "command": exe, "args": args, "env": {} } } }))
}

/// A folder of DevCat's own (`<data>/<name>`), made if missing.
pub fn data_folder(name: &str) -> AppResult<PathBuf> {
    let d = DATA_DIR.get().ok_or_else(|| AppError::msg("DevCat isn't ready yet"))?.join(name);
    std::fs::create_dir_all(&d)?;
    Ok(d)
}

/// `--mcp-config` for Claude Code answering a mention in a room (`rooms_agent.rs`): `devcat mcp
/// --room <id>`, which serves that room's agent tools and nothing else (`Scope::room`).
pub fn room_config(room: &str) -> AppResult<Value> {
    let (exe, data_dir) = program()?;
    let mut args = vec!["mcp".to_string(), "--room".to_string(), room.to_string()];
    if let Some(d) = data_dir {
        args.extend(["--data-dir".to_string(), d]);
    }
    Ok(json!({ "mcpServers": { NAME: { "type": "stdio", "command": exe, "args": args, "env": {} } } }))
}

const EVERY_FOLDER: &str = "Every folder";

fn project_scope(p: &Project, folder: &str) -> String {
    format!("{} · {folder}", p.name)
}

/// What Sync MCP would change, and the look-alike servers it could replace. `off`: the agents to
/// leave out, when trying a choice that isn't saved yet.
pub fn preview(off: Option<Vec<String>>) -> AppResult<Plan> {
    let _g = LOCK.lock();
    let mut env = Env::current()?;
    env.off = off.unwrap_or(env.off);
    let mut plan = run(&env, false, &[])?;
    let s = load_state();
    (plan.enabled, plan.dismissed) = (s.enabled, s.dismissed);
    Ok(plan)
}

/// Sync, replacing the look-alikes in `replace` (their ids) and staying out of the agents in `off`
/// (`None`: the ones saved); from now on DevCat keeps the configs up to date as projects change.
pub fn apply(replace: &[String], off: Option<Vec<String>>) -> AppResult<Plan> {
    let _g = LOCK.lock();
    let mut env = Env::current()?;
    env.off = off.unwrap_or(env.off);
    let mut plan = run(&env, true, replace)?;
    let s = SyncState { enabled: true, dismissed: false, off: env.off };
    save_state(&s)?;
    (plan.enabled, plan.dismissed) = (s.enabled, s.dismissed);
    Ok(plan)
}

/// Take DevCat's entry out of every agent's config and stop keeping them up to date (and suggesting
/// it). The agents switched off stay so for a later sync.
pub fn remove() -> AppResult<Plan> {
    let _g = LOCK.lock();
    let mut env = Env::current()?;
    let off = std::mem::replace(&mut env.off, all_agents());
    // saved first: a config that can't be written mustn't leave the automatic sync on
    let s = SyncState { enabled: false, dismissed: true, off };
    save_state(&s)?;
    let mut plan = run(&env, true, &[])?;
    (plan.enabled, plan.dismissed, plan.off) = (s.enabled, s.dismissed, s.off);
    Ok(plan)
}

/// After project folders change, or at startup (DevCat may have moved): keep the configs right,
/// once the user has synced. Look-alikes are only replaced from the dialog.
pub fn auto() {
    // Dev builds: never by themselves. On the installed DevCat's data (or a copy) they'd point every
    // agent's DevCat entry at target/debug/devcat; syncing from the dialog still does.
    if cfg!(debug_assertions) || !load_state().enabled {
        return;
    }
    let _g = LOCK.lock();
    match Env::current().and_then(|env| run(&env, true, &[])) {
        Ok(plan) => plan.notes.iter().for_each(|n| eprintln!("MCP sync: {n}")),
        Err(e) => eprintln!("MCP sync failed: {e}"),
    }
}

/// One agent's config (`path`) at a time: one that can't be read or written is a note, and the
/// others are still done.
fn each(env: &Env, agent: &str, path: &Path, plan: &mut Plan, f: impl FnOnce(&mut Plan) -> AppResult<()>) {
    let (changes, lookalikes) = (plan.changes.len(), plan.lookalikes.len());
    if let Err(e) = f(plan) {
        // what it listed wasn't done
        plan.changes.truncate(changes);
        plan.lookalikes.truncate(lookalikes);
        plan.notes.push(format!("{agent}: {} was left as it is. {e}", env.shown(path)));
    }
}

fn run(env: &Env, apply: bool, replace: &[String]) -> AppResult<Plan> {
    let mut plan = Plan { off: env.off.clone(), ..Default::default() };
    let main = env.home.join(".claude.json");
    if main.exists() {
        each(env, "Claude Code", &main, &mut plan, |plan| claude(env, &main, apply, replace, plan));
    } else if env.home.join(".claude").is_dir() && env.wants("Claude Code") {
        plan.notes.push("Claude Code: start it once so it creates ~/.claude.json, then sync again.".into());
    }
    // the other Claude accounts, once they've been started (Claude Code makes the file)
    for dir in &env.claude_accounts {
        let path = dir.join(".claude.json");
        if path.exists() {
            each(env, "Claude Code", &path, &mut plan, |plan| claude(env, &path, apply, replace, plan));
        }
    }
    let home = &env.home;
    let (cursor, gemini, command_code) = (home.join(".cursor"), home.join(".gemini"), home.join(".commandcode"));
    each(env, "Cursor", &cursor.join("mcp.json"), &mut plan, |plan| servers_json(env, "Cursor", &cursor, "mcp.json", apply, replace, plan));
    each(env, "Gemini CLI", &gemini.join("settings.json"), &mut plan, |plan| servers_json(env, "Gemini CLI", &gemini, "settings.json", apply, replace, plan));
    each(env, "Command Code", &command_code.join("mcp.json"), &mut plan, |plan| servers_json(env, "Command Code", &command_code, "mcp.json", apply, replace, plan));
    each(env, "Codex", &home.join(".codex").join("config.toml"), &mut plan, |plan| codex(env, apply, replace, plan));
    each(env, "OpenCode", &home.join(".config").join("opencode"), &mut plan, |plan| opencode(env, apply, replace, plan));
    for t in targets(home) {
        each(env, t.agent, &t.path, &mut plan, |plan| jsonc_servers(env, &t, apply, replace, plan));
    }
    repo_lookalikes(env, apply, replace, &mut plan);
    if plan.agents.is_empty() {
        let names = AGENTS.map(|a| a.0).join(", ");
        plan.notes.push(format!("None of the agents DevCat knows ({names}) was found on this computer. DevCat looks for their settings in your home folder: run the agent once first, or copy the config."));
    }
    Ok(plan)
}

// ---------- Claude Code

fn claude(env: &Env, path: &Path, apply: bool, replace: &[String], plan: &mut Plan) -> AppResult<()> {
    let agent = "Claude Code";
    if !plan.agents.iter().any(|a| a == agent) {
        plan.agents.push(agent.into());
    }
    let file = env.shown(path);
    let mut doc = read_json(path)?;
    let Some(root) = doc.as_object_mut() else { return Err(AppError::msg(format!("{file} isn't a JSON object"))) };
    let mut changed = false;

    let on = env.wants(agent);
    let want = env.entry(agent, None);
    let action = set_server(servers_mut(root), on.then_some(&want));
    changed |= note(plan, agent, &file, EVERY_FOLDER, action);

    let folders = env.folders();
    let projects = root.entry("projects").or_insert_with(|| json!({}));
    if let Some(projects) = projects.as_object_mut() {
        for (p, folder) in folders.iter().filter(|_| on) {
            let key = projects.keys().find(|k| same_folder(k, folder)).cloned().unwrap_or_else(|| claude_key(folder));
            let entry = projects.entry(key).or_insert_with(new_claude_project);
            let Some(entry) = entry.as_object_mut() else { continue };
            let want = env.entry(agent, Some(&p.id));
            let action = set_server(servers_mut(entry), Some(&want));
            changed |= note(plan, agent, &file, &project_scope(p, folder), action);
        }
        let scope_of = |key: &str| folders.iter().find(|(_, f)| same_folder(key, f)).map(|(p, f)| project_scope(p, f));
        // folders no project has any more (all of them when switched off): DevCat's entry goes, the
        // rest of Claude's settings stay
        for (key, entry) in projects.iter_mut() {
            let scope = scope_of(key);
            if on && scope.is_some() {
                continue;
            }
            if let Some(servers) = entry.get_mut("mcpServers").and_then(Value::as_object_mut) {
                let action = set_server(servers, None);
                changed |= note(plan, agent, &file, scope.as_deref().unwrap_or(key), action);
            }
        }
        for (key, entry) in projects.iter_mut().filter(|_| on) {
            let scope = scope_of(key).unwrap_or_else(|| key.clone());
            if let Some(servers) = entry.get_mut("mcpServers").and_then(Value::as_object_mut) {
                changed |= lookalikes(env, servers, agent, &file, &format!("projects/{key}"), &scope, replace, plan);
            }
        }
    }
    if on {
        changed |= lookalikes(env, servers_mut(root), agent, &file, "", EVERY_FOLDER, replace, plan);
    }
    if apply && changed {
        write_json(path, &doc)?;
    }
    Ok(())
}

/// The settings Claude Code gives a folder it hasn't seen (`claude mcp add` writes the same).
fn new_claude_project() -> Value {
    json!({
        "allowedTools": [],
        "mcpContextUris": [],
        "mcpServers": {},
        "enabledMcpjsonServers": [],
        "disabledMcpjsonServers": [],
        "hasTrustDialogAccepted": false,
        "projectOnboardingSeenCount": 0,
        "hasClaudeMdExternalIncludesApproved": false,
        "hasClaudeMdExternalIncludesWarningShown": false
    })
}

/// How Claude Code keys a folder (`/` separators, also on Windows).
fn claude_key(folder: &str) -> String {
    if cfg!(windows) { folder.replace('\\', "/") } else { folder.to_string() }
}

fn same_folder(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        let s = s.trim().replace('\\', "/");
        let s = if s.len() > 1 { s.trim_end_matches('/').to_string() } else { s };
        if cfg!(windows) { s.to_lowercase() } else { s }
    };
    norm(a) == norm(b)
}

// ---------- Cursor, Gemini: `{ "mcpServers": { … } }`

#[allow(clippy::too_many_arguments)]
fn servers_json(env: &Env, agent: &str, dir: &Path, name: &str, apply: bool, replace: &[String], plan: &mut Plan) -> AppResult<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    plan.agents.push(agent.into());
    let path = dir.join(name);
    let file = env.shown(&path);
    let mut doc = if path.exists() { read_json(&path)? } else { json!({}) };
    let Some(root) = doc.as_object_mut() else { return Err(AppError::msg(format!("{file} isn't a JSON object"))) };
    let want = env.entry(agent, None);
    let on = env.wants(agent);
    let action = set_server(servers_mut(root), on.then_some(&want));
    let mut changed = note(plan, agent, &file, EVERY_FOLDER, action);
    if on {
        changed |= lookalikes(env, servers_mut(root), agent, &file, "", EVERY_FOLDER, replace, plan);
    }
    if apply && changed {
        write_json(&path, &doc)?;
    }
    Ok(())
}

/// Look-alikes in the projects' own folders (`.mcp.json`, `.cursor/mcp.json`); DevCat writes
/// nothing else there.
fn repo_lookalikes(env: &Env, apply: bool, replace: &[String], plan: &mut Plan) {
    for (p, folder) in env.folders() {
        for (agent, rel) in [("Claude Code", ".mcp.json"), ("Cursor", ".cursor/mcp.json")] {
            let path = Path::new(folder).join(rel);
            if !env.wants(agent) || !path.exists() {
                continue;
            }
            let Ok(mut doc) = read_json(&path) else { continue };
            let file = env.shown(&path);
            let Some(servers) = doc.get_mut("mcpServers").and_then(Value::as_object_mut) else { continue };
            if lookalikes(env, servers, agent, &file, "", &project_scope(p, folder), replace, plan) && apply {
                each(env, agent, &path, plan, |_| write_json(&path, &doc));
            }
        }
    }
}

fn servers_mut(obj: &mut Map<String, Value>) -> &mut Map<String, Value> {
    object_mut(obj, "mcpServers")
}

/// The object under `key`, made (or replacing what isn't one) as needed.
fn object_mut<'a>(obj: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    let v = obj.entry(key).or_insert_with(|| json!({}));
    if !v.is_object() {
        *v = json!({});
    }
    v.as_object_mut().expect("just made an object")
}

/// Whether `cfg` (one entry of `mcpServers`, or of OpenCode's `mcp`) is DevCat's.
fn is_ours(name: &str, cfg: &Value) -> bool {
    let list = |key: &str| -> Option<Vec<String>> { Some(cfg.get(key)?.as_array()?.iter().filter_map(Value::as_str).map(String::from).collect()) };
    let (command, args) = match list("command") {
        // OpenCode: the program and its arguments in one list
        Some(mut all) if !all.is_empty() => (all.remove(0), all),
        _ => (cfg.get("command").and_then(Value::as_str).unwrap_or("").to_string(), list("args").unwrap_or_default()),
    };
    name == NAME || is_devcat_server(&command, &args)
}

/// What of an entry the user's additions stay in: `env`, `tools`, timeouts, approvals and the
/// like are kept; a way to reach another server isn't.
fn merged(old: Option<&Value>, want: &Value) -> Value {
    let (Some(Value::Object(old)), Value::Object(want_map)) = (old, want) else { return want.clone() };
    let mut m = old.clone();
    for gone in ["url", "serverUrl", "httpUrl", "headers", "transport"] {
        m.shift_remove(gone);
    }
    if !want_map.contains_key("type") && m.get("type").is_some_and(|t| t != "stdio") {
        m.shift_remove("type");
    }
    for (k, v) in want_map {
        if !keeps(k, m.get(k)) {
            m.insert(k.clone(), v.clone());
        }
    }
    Value::Object(m)
}

/// Whether the value the user has under `key` in DevCat's entry stays: their own environment
/// and choice of tools.
fn keeps(key: &str, has: Option<&Value>) -> bool {
    match key {
        "env" => has.is_some_and(|v| v.as_object().is_some_and(|o| !o.is_empty())),
        "tools" => has.is_some(),
        _ => false,
    }
}

/// Put DevCat's entry (`want`) in a `mcpServers` map, updating the one there ([`merged`]), or
/// remove it (`None`). `None` back: nothing to say (no entry to remove).
fn set_server(servers: &mut Map<String, Value>, want: Option<&Value>) -> Option<Action> {
    let ours: Vec<String> = servers.iter().filter(|(k, v)| is_ours(k, v)).map(|(k, _)| k.clone()).collect();
    let Some(want) = want else {
        for k in &ours {
            servers.shift_remove(k);
        }
        return (!ours.is_empty()).then_some(Action::Remove);
    };
    let want = merged(servers.get(NAME), want);
    if ours == [NAME] && servers.get(NAME) == Some(&want) {
        return Some(Action::Unchanged);
    }
    for k in ours.iter().filter(|k| *k != NAME) {
        servers.shift_remove(k);
    }
    let action = if ours.is_empty() { Action::Add } else { Action::Update };
    servers.insert(NAME.into(), want);
    Some(action)
}

/// Report a change; whether the file changes.
fn note(plan: &mut Plan, agent: &str, file: &str, scope: &str, action: Option<Action>) -> bool {
    let Some(action) = action else { return false };
    plan.changes.push(Change { agent: agent.into(), file: file.into(), scope: scope.into(), action });
    action != Action::Unchanged
}

/// List the look-alikes in `servers`, removing those in `replace`; whether any was removed.
#[allow(clippy::too_many_arguments)]
fn lookalikes(env: &Env, servers: &mut Map<String, Value>, agent: &str, file: &str, section: &str, scope: &str, replace: &[String], plan: &mut Plan) -> bool {
    let mut removed = false;
    let found: Vec<(String, String)> =
        servers.iter().filter(|(k, v)| !is_ours(k, v)).filter_map(|(k, v)| matching_connection(env, &v.to_string()).map(|c| (k.clone(), c.name.clone()))).collect();
    for (server, connection) in found {
        let id = format!("{file}\n{section}\n{server}");
        if replace.contains(&id) {
            servers.shift_remove(&server);
            removed = true;
        }
        plan.lookalikes.push(Lookalike { id, agent: agent.into(), file: file.into(), scope: scope.into(), server, connection });
    }
    removed
}

// ---------- Codex: `[mcp_servers.devcat]` in config.toml

fn codex(env: &Env, apply: bool, replace: &[String], plan: &mut Plan) -> AppResult<()> {
    use toml_edit::{Array, DocumentMut, Item, Table, value};
    let agent = "Codex";
    let dir = env.home.join(".codex");
    if !dir.is_dir() {
        return Ok(());
    }
    plan.agents.push(agent.into());
    let path = dir.join("config.toml");
    let file = env.shown(&path);
    let text = if path.exists() { std::fs::read_to_string(&path)? } else { String::new() };
    let mut doc: DocumentMut = text.parse().map_err(|e| AppError::msg(format!("{file}: {e}")))?;
    if !doc.contains_key("mcp_servers") {
        let mut t = Table::new();
        t.set_implicit(true);
        doc.insert("mcp_servers", Item::Table(t));
    }
    let Some(servers) = doc.get_mut("mcp_servers").and_then(Item::as_table_like_mut) else {
        return Err(AppError::msg(format!("{file}: mcp_servers isn't a table")));
    };
    let entry = |t: &dyn toml_edit::TableLike| -> (String, Vec<String>) {
        let command = t.get("command").and_then(Item::as_str).unwrap_or("").to_string();
        let args = t.get("args").and_then(Item::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
        (command, args)
    };
    let args = env.args(agent, None, &[]);
    let ours: Vec<String> = servers
        .iter()
        .filter(|(k, v)| *k == NAME || v.as_table_like().is_some_and(|t| { let (c, a) = entry(t); is_devcat_server(&c, &a) }))
        .map(|(k, _)| k.to_string())
        .collect();
    if !env.wants(agent) {
        for k in &ours {
            servers.remove(k);
        }
        let changed = note(plan, agent, &file, EVERY_FOLDER, (!ours.is_empty()).then_some(Action::Remove));
        if apply && changed {
            write_file(&path, doc.to_string().as_bytes())?;
        }
        return Ok(());
    }
    let same = ours == [NAME] && servers.get(NAME).and_then(Item::as_table_like).is_some_and(|t| entry(t) == (env.exe.clone(), args.clone()));
    let action = if same { Action::Unchanged } else if ours.is_empty() { Action::Add } else { Action::Update };
    let mut changed = note(plan, agent, &file, EVERY_FOLDER, Some(action));
    if !same {
        for k in ours.iter().filter(|k| *k != NAME) {
            servers.remove(k);
        }
        let mut arr = Array::new();
        args.iter().for_each(|a| arr.push(a.as_str()));
        match servers.get_mut(NAME).and_then(Item::as_table_like_mut) {
            Some(t) => {
                t.insert("command", value(env.exe.as_str()));
                t.insert("args", value(arr));
            }
            None => {
                let mut t = Table::new();
                t.insert("command", value(env.exe.as_str()));
                t.insert("args", value(arr));
                servers.insert(NAME, Item::Table(t));
            }
        }
    }
    // look-alikes: their command, args, env and url as text
    let found: Vec<(String, String)> = servers
        .iter()
        .filter(|(k, _)| *k != NAME)
        .filter_map(|(k, v)| matching_connection(env, &v.to_string()).map(|c| (k.to_string(), c.name.clone())))
        .collect();
    for (server, connection) in found {
        let id = format!("{file}\n\n{server}");
        if replace.contains(&id) {
            servers.remove(&server);
            changed = true;
        }
        plan.lookalikes.push(Lookalike { id, agent: agent.into(), file: file.clone(), scope: EVERY_FOLDER.into(), server, connection });
    }
    if apply && changed {
        write_file(&path, doc.to_string().as_bytes())?;
    }
    Ok(())
}

// ---------- OpenCode: `{ "mcp": { "devcat": { "type": "local", "command": [program, …] } } }`

fn opencode(env: &Env, apply: bool, replace: &[String], plan: &mut Plan) -> AppResult<()> {
    let agent = "OpenCode";
    let dir = env.home.join(".config").join("opencode");
    if !dir.is_dir() {
        return Ok(());
    }
    plan.agents.push(agent.into());
    let (json, jsonc) = (dir.join("opencode.json"), dir.join("opencode.jsonc"));
    let path = if jsonc.exists() && !json.exists() { jsonc } else { json };
    let file = env.shown(&path);
    let on = env.wants(agent);
    let want = env.entry(agent, None);
    let read = if path.exists() { read_json(&path) } else { Ok(json!({ "$schema": "https://opencode.ai/config.json" })) };
    // OpenCode allows comments; rewriting the file would lose them
    let Some(mut doc) = read.ok().filter(Value::is_object) else {
        let what = if on { format!("Add the server there yourself, under \"mcp\": \"{NAME}\": {want}") } else { format!("Remove \"{NAME}\" from its \"mcp\" yourself if it's there.") };
        plan.notes.push(format!("OpenCode: {file} has comments or isn't plain JSON, so DevCat leaves it alone. {what}"));
        return Ok(());
    };
    let root = doc.as_object_mut().expect("filtered to an object");
    let servers = object_mut(root, "mcp");
    let action = set_server(servers, on.then_some(&want));
    let mut changed = note(plan, agent, &file, EVERY_FOLDER, action);
    if on {
        changed |= lookalikes(env, servers, agent, &file, "", EVERY_FOLDER, replace, plan);
    }
    if apply && changed {
        write_json(&path, &doc)?;
    }
    Ok(())
}

// ---------- Claude Desktop, GitHub Copilot, Windsurf, Cline, Zed: JSON with comments

/// One config DevCat edits in place.
struct Target {
    agent: &'static str,
    /// There when the agent is installed.
    dir: PathBuf,
    path: PathBuf,
    /// The object that holds the servers.
    key: &'static str,
}

fn targets(home: &Path) -> Vec<Target> {
    // where apps keep their settings, and the XDG-style folder some use on macOS too
    let app = |name: &str| {
        if cfg!(target_os = "macos") {
            home.join("Library").join("Application Support").join(name)
        } else if cfg!(windows) {
            home.join("AppData").join("Roaming").join(name)
        } else {
            home.join(".config").join(name)
        }
    };
    let config = |name: &str, windows: &str| if cfg!(windows) { home.join("AppData").join("Roaming").join(windows) } else { home.join(".config").join(name) };
    let t = |agent, dir: PathBuf, file: &str, key| Target { agent, path: dir.join(file), dir, key };
    let cline = home.join(".cline").join("data");
    vec![
        t("Claude Desktop", app("Claude"), "claude_desktop_config.json", "mcpServers"),
        t("GitHub Copilot", home.join(".copilot"), "mcp-config.json", "mcpServers"),
        t("Windsurf", config("devin", "devin"), "mcp_config.json", "mcpServers"),
        t("Windsurf", home.join(".codeium").join("windsurf"), "mcp_config.json", "mcpServers"),
        Target { agent: "Cline", path: cline.join("settings").join("cline_mcp_settings.json"), dir: cline, key: "mcpServers" },
        t("Zed", config("zed", "Zed"), "settings.json", "context_servers"),
    ]
}

fn cst_value(v: &Value) -> CstInputValue {
    match v {
        Value::Null => CstInputValue::Null,
        Value::Bool(b) => CstInputValue::Bool(*b),
        Value::Number(n) => CstInputValue::Number(n.to_string()),
        Value::String(s) => CstInputValue::String(s.clone()),
        Value::Array(a) => CstInputValue::Array(a.iter().map(cst_value).collect()),
        Value::Object(o) => CstInputValue::Object(o.iter().map(|(k, v)| (k.clone(), cst_value(v))).collect()),
    }
}

/// DevCat's entry in a config that may hold comments (Zed's starts with some): only what's
/// DevCat's changes, the rest of the text stays as written.
fn jsonc_servers(env: &Env, t: &Target, apply: bool, replace: &[String], plan: &mut Plan) -> AppResult<()> {
    let agent = t.agent;
    if !t.dir.is_dir() {
        return Ok(());
    }
    if !plan.agents.iter().any(|a| a == agent) {
        plan.agents.push(agent.into());
    }
    let on = env.wants(agent);
    if !on && !t.path.exists() {
        return Ok(());
    }
    let file = env.shown(&t.path);
    let text = if t.path.exists() { std::fs::read_to_string(&t.path)? } else { String::new() };
    let left = |why: &str| AppError::msg(format!("{file} {why}; DevCat leaves it alone."));
    let root = CstRootNode::parse(&text, &Default::default()).map_err(|e| left(&format!("can't be read ({e})")))?;
    let top = root.object_value_or_create().ok_or_else(|| left("isn't a JSON object"))?;
    let servers = match top.get(t.key) {
        Some(p) => Some(p.value().and_then(|v| v.as_object()).ok_or_else(|| left(&format!("has a \"{}\" that isn't an object", t.key)))?),
        None if on => Some(top.object_value_or_set(t.key)),
        None => None,
    };
    let Some(servers) = servers else { return Ok(()) };
    let entries = || -> Vec<(String, CstObjectProp, Value)> {
        let read = |p: CstObjectProp| Some((p.name()?.decoded_value().ok()?, p.value()?.to_serde_value()?, p));
        servers.properties().into_iter().filter_map(read).map(|(n, v, p)| (n, p, v)).collect()
    };
    let ours: Vec<(String, CstObjectProp, Value)> = entries().into_iter().filter(|(n, _, v)| is_ours(n, v)).collect();
    let mut changed = false;
    if on {
        let old = ours.iter().find(|(n, ..)| n == NAME);
        let want = merged(old.map(|o| &o.2), &env.entry(agent, None));
        let same = ours.len() == 1 && old.is_some_and(|o| o.2 == want);
        let action = if same { Action::Unchanged } else if ours.is_empty() { Action::Add } else { Action::Update };
        changed |= note(plan, agent, &file, EVERY_FOLDER, Some(action));
        if !same {
            let old = old.map(|o| (o.1.clone(), o.2.clone()));
            for (_, prop, _) in ours.into_iter().filter(|(n, ..)| n != NAME) {
                prop.remove();
            }
            match old {
                // inside the entry too, only what differs changes
                Some((prop, was)) if was.is_object() => {
                    let entry = prop.value().and_then(|v| v.as_object()).ok_or_else(|| left("has a DevCat entry it can't edit"))?;
                    for p in entry.properties() {
                        if p.name().and_then(|n| n.decoded_value().ok()).is_some_and(|n| want.get(&n).is_none()) {
                            p.remove();
                        }
                    }
                    for (k, v) in want.as_object().into_iter().flatten() {
                        match entry.get(k) {
                            Some(p) if p.value().and_then(|n| n.to_serde_value()).as_ref() == Some(v) => {}
                            Some(p) => p.set_value(cst_value(v)),
                            None => {
                                entry.append(k, cst_value(v));
                            }
                        }
                    }
                }
                Some((prop, _)) => prop.set_value(cst_value(&want)),
                None => {
                    servers.append(NAME, cst_value(&want));
                }
            }
        }
        let found: Vec<(String, CstObjectProp, String)> =
            entries().into_iter().filter(|(n, _, v)| !is_ours(n, v)).filter_map(|(n, p, v)| matching_connection(env, &v.to_string()).map(|c| (n, p, c.name.clone()))).collect();
        for (server, prop, connection) in found {
            let id = format!("{file}\n\n{server}");
            if replace.contains(&id) {
                prop.remove();
                changed = true;
            }
            plan.lookalikes.push(Lookalike { id, agent: agent.into(), file: file.clone(), scope: EVERY_FOLDER.into(), server, connection });
        }
    } else {
        changed = note(plan, agent, &file, EVERY_FOLDER, (!ours.is_empty()).then_some(Action::Remove));
        ours.into_iter().for_each(|(_, prop, _)| prop.remove());
    }
    if apply && changed {
        write_file(&t.path, root.to_string().as_bytes())?;
    }
    Ok(())
}

// ---------- the config to paste

/// DevCat's entry for an agent to be set up by hand.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snippet {
    /// Where it goes.
    pub file: String,
    pub text: String,
}

/// The ids [`snippet`] knows beside the agents'.
const BY_HAND: [&str; 2] = ["vscode", "other"];

pub fn snippet(agent: &str) -> AppResult<Snippet> {
    snippet_of(&Env::current()?, agent)
}

fn snippet_of(env: &Env, id: &str) -> AppResult<Snippet> {
    let name = match AGENTS.iter().find(|a| a.1 == id) {
        Some(a) => a.0,
        None if BY_HAND.contains(&id) => "",
        None => {
            let ids: Vec<&str> = AGENTS.iter().map(|a| a.1).chain(BY_HAND).collect();
            return Err(AppError::msg(format!("Unknown agent \"{id}\": one of {}.", ids.join(", "))));
        }
    };
    let mut entry = env.entry(name, None);
    let target = targets(&env.home).into_iter().find(|t| t.agent == name);
    let (file, key) = match (id, &target) {
        (_, Some(t)) => (env.shown(&t.path), t.key),
        ("claude-code", _) => ("~/.claude.json".into(), "mcpServers"),
        ("codex", _) => ("~/.codex/config.toml".into(), "mcp_servers"),
        ("cursor", _) => ("~/.cursor/mcp.json".into(), "mcpServers"),
        ("gemini", _) => ("~/.gemini/settings.json".into(), "mcpServers"),
        ("command-code", _) => ("~/.commandcode/mcp.json".into(), "mcpServers"),
        ("opencode", _) => ("~/.config/opencode/opencode.json".into(), "mcp"),
        ("vscode", _) => {
            entry = json!({ "type": "stdio", "command": env.exe, "args": env.args("GitHub Copilot", None, &[]) });
            ("VS Code's user mcp.json (command: MCP: Open User Configuration)".into(), "servers")
        }
        _ => ("your agent's MCP settings".into(), "mcpServers"),
    };
    let text = if id == "codex" {
        let mut t = toml_edit::Table::new();
        t.insert("command", toml_edit::value(env.exe.as_str()));
        t.insert("args", toml_edit::value(env.args(name, None, &[]).iter().map(String::as_str).collect::<toml_edit::Array>()));
        format!("[{key}.{NAME}]\n{t}")
    } else {
        format!("{}\n", serde_json::to_string_pretty(&json!({ key: { NAME: entry } }))?)
    };
    Ok(Snippet { file, text })
}

// ---------- the watcher

/// Every config DevCat writes, and the folders that show an agent is installed.
fn watched(home: &Path, claude_accounts: &[PathBuf]) -> Vec<PathBuf> {
    let opencode = home.join(".config").join("opencode");
    let mut out = vec![
        home.join(".claude.json"),
        home.join(".codex").join("config.toml"),
        home.join(".cursor").join("mcp.json"),
        home.join(".gemini").join("settings.json"),
        home.join(".commandcode").join("mcp.json"),
        opencode.join("opencode.json"),
        opencode.join("opencode.jsonc"),
        home.join(".claude"),
        home.join(".codex"),
        home.join(".cursor"),
        home.join(".gemini"),
        home.join(".commandcode"),
        opencode,
    ];
    out.extend(claude_accounts.iter().map(|d| d.join(".claude.json")));
    out.extend(targets(home).into_iter().flat_map(|t| [t.path, t.dir]));
    out
}

/// What shows a change: a file's time and size, a folder's being there.
type Stamps = Vec<Option<(Option<std::time::SystemTime>, u64)>>;

fn stamps(paths: &[PathBuf]) -> Stamps {
    paths.iter().map(|p| std::fs::metadata(p).ok().map(|m| if m.is_dir() { (None, 0) } else { (m.modified().ok(), m.len()) })).collect()
}

/// How often the configs are looked at.
const WATCH: std::time::Duration = std::time::Duration::from_secs(10);

/// Keep the configs right while DevCat is open: an entry that was removed or changed comes back,
/// and an agent installed meanwhile gets one (not for agents switched off, not in dev builds; see
/// [`auto`]). Only the DevCat that serves `devcat mcp` does it, so two of them never undo each
/// other's program path.
pub fn watch() {
    std::thread::spawn(|| {
        // (the start-up sync runs once, whichever process serves)
        let now = || home().map(|h| stamps(&watched(&h, &crate::ai::claude_account_dirs())));
        let mut last = now();
        auto();
        loop {
            std::thread::sleep(WATCH);
            let next = now();
            if next != last && crate::agent_bridge::serving() {
                last = next;
                auto();
            }
        }
    });
}

// ---------- look-alike servers

/// The connection a server's config (as text) points at: it names the database kind and the
/// connection's address (host:port, the URL's host, the SQLite file).
fn matching_connection<'a>(env: &'a Env, config: &str) -> Option<&'a ConnectionConfig> {
    let hay = config.to_lowercase();
    env.connections.iter().find(|c| {
        let kind = kind_words(c.kind);
        !kind.is_empty() && kind.iter().any(|w| hay.contains(w)) && addresses(c).iter().any(|a| hay.contains(a.as_str()))
    })
}

fn kind_words(k: ConnectionKind) -> &'static [&'static str] {
    match k {
        ConnectionKind::Postgres => &["postgres", "pg"],
        ConnectionKind::Mysql => &["mysql", "mariadb"],
        ConnectionKind::Sqlite => &["sqlite"],
        ConnectionKind::Mssql => &["mssql", "sqlserver", "sql-server"],
        ConnectionKind::Mongodb => &["mongo"],
        ConnectionKind::Redis => &["redis", "valkey"],
        _ => &[],
    }
}

fn default_port(k: ConnectionKind) -> Option<u16> {
    match k {
        ConnectionKind::Postgres => Some(5432),
        ConnectionKind::Mysql => Some(3306),
        ConnectionKind::Mssql => Some(1433),
        ConnectionKind::Mongodb => Some(27017),
        ConnectionKind::Redis => Some(6379),
        _ => None,
    }
}

/// Text that identifies where a connection goes (lowercase).
fn addresses(c: &ConnectionConfig) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(url) = c.url.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
        // scheme://user:pass@host:port/db?… → host:port
        let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
        let rest = rest.rsplit_once('@').map(|(_, r)| r).unwrap_or(rest);
        let host = rest.split(['/', '?']).next().unwrap_or("");
        if !host.is_empty() {
            out.push(host.to_lowercase());
        }
    }
    let host = c.host.trim().to_lowercase();
    if let Some(port) = c.port.or(default_port(c.kind)).filter(|_| !host.is_empty()) {
        out.push(format!("{host}:{port}"));
        if host == "localhost" {
            out.push(format!("127.0.0.1:{port}"));
        }
    }
    if let Some(f) = c.file_path.as_deref().map(str::trim).filter(|f| c.kind == ConnectionKind::Sqlite && !f.is_empty()) {
        // a file on an SSH host isn't the same path on this computer
        match c.ssh.as_ref().filter(|s| s.enabled) {
            Some(s) => out.push(format!("{}:{f}", s.host.trim()).to_lowercase()),
            None => out.push(f.to_lowercase()),
        }
    }
    out
}

// ---------- files

fn read_json(path: &Path) -> AppResult<Value> {
    let text = std::fs::read_to_string(path)?;
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(&text).map_err(|e| AppError::msg(format!("{} isn't valid JSON ({e}); DevCat leaves it alone.", path.display())))
}

fn write_json(path: &Path, v: &Value) -> AppResult<()> {
    let mut text = serde_json::to_string_pretty(v)?;
    text.push('\n');
    write_file(path, text.as_bytes())
}

/// Back the file up once, then replace it in one step (keeping its permissions).
pub(crate) fn write_file(path: &Path, bytes: &[u8]) -> AppResult<()> {
    // a config linked from somewhere else (dotfiles) stays a link: its target is written
    let target = if path.is_symlink() { std::fs::canonicalize(path)? } else { path.to_path_buf() };
    let path = target.as_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if path.exists() {
        let backup = path.with_file_name(format!("{name}.devcat-bak"));
        if !backup.exists() {
            std::fs::copy(path, &backup)?;
        }
    }
    let tmp = path.with_file_name(format!("{name}.devcat-tmp"));
    std::fs::write(&tmp, bytes)?;
    if let Ok(meta) = std::fs::metadata(path) {
        let _ = std::fs::set_permissions(&tmp, meta.permissions());
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

// ---------- commands

/// What Sync MCP would change (nothing is written).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn mcp_sync_preview(off: Option<Vec<String>>) -> AppResult<Plan> {
    tokio::task::spawn_blocking(move || preview(off)).await.map_err(|e| AppError::msg(e.to_string()))?
}

/// Sync now, replacing the ticked look-alikes and leaving out the agents switched off.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn mcp_sync_apply(replace: Vec<String>, off: Vec<String>) -> AppResult<Plan> {
    tokio::task::spawn_blocking(move || apply(&replace, Some(off))).await.map_err(|e| AppError::msg(e.to_string()))?
}

/// DevCat's entry to paste into `agent` (its id, `vscode` or `other`).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn mcp_sync_config(agent: String) -> AppResult<Snippet> {
    tokio::task::spawn_blocking(move || snippet(&agent)).await.map_err(|e| AppError::msg(e.to_string()))?
}

/// Take DevCat's server out of every agent.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn mcp_sync_remove() -> AppResult<Plan> {
    tokio::task::spawn_blocking(remove).await.map_err(|e| AppError::msg(e.to_string()))?
}

/// "Not now" to setting it up (the app stops suggesting it).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn mcp_sync_dismiss() -> AppResult<()> {
    let mut s = load_state();
    s.dismissed = true;
    save_state(&s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("devcat-mcp-sync-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn conn(v: Value) -> ConnectionConfig {
        serde_json::from_value(v).unwrap()
    }

    fn env(home: &Path, folder: &Path) -> Env {
        Env {
            home: home.to_path_buf(),
            exe: "/Applications/DevCat.app/Contents/MacOS/devcat".into(),
            data_dir: None,
            projects: vec![Project { id: "p1".into(), name: "Shop".into(), folders: vec![folder.to_string_lossy().to_string()], ..Default::default() }],
            connections: vec![conn(json!({ "id": "c1", "name": "shop-db", "kind": "postgres", "host": "localhost", "port": 5432, "projectId": "p1" }))],
            claude_accounts: vec![],
            off: vec![],
        }
    }

    #[test]
    fn claude_gets_one_entry_per_scope_and_keeps_the_rest() {
        let (home, folder) = (tmp(), tmp());
        let gone = "/old/folder";
        let claude = json!({
            "numStartups": 3,
            "mcpServers": {
                "fs": { "command": "npx", "args": ["-y", "fs"] },
                "devcat-db": { "command": "/old/place/devcat", "args": ["mcp"] },
                "pg": { "command": "npx", "args": ["-y", "@modelcontextprotocol/server-postgres", "postgres://me:pw@localhost:5432/shop"] }
            },
            "projects": { gone: { "allowedTools": ["Bash"], "mcpServers": { "devcat": { "command": "devcat", "args": ["mcp", "--project", "x"] } } } }
        });
        std::fs::write(home.join(".claude.json"), serde_json::to_string(&claude).unwrap()).unwrap();
        let env = env(&home, &folder);

        let plan = run(&env, false, &[]).unwrap();
        let actions: Vec<(&str, Action)> = plan.changes.iter().map(|c| (c.scope.as_str(), c.action)).collect();
        let shop = format!("Shop · {}", folder.display());
        assert_eq!(actions, vec![(EVERY_FOLDER, Action::Update), (shop.as_str(), Action::Add), (gone, Action::Remove)]);
        assert_eq!(plan.lookalikes.len(), 1);
        assert_eq!((plan.lookalikes[0].server.as_str(), plan.lookalikes[0].connection.as_str()), ("pg", "shop-db"));
        let untouched = std::fs::read_to_string(home.join(".claude.json")).unwrap();
        assert_eq!(untouched, serde_json::to_string(&claude).unwrap(), "a preview writes nothing");

        let id = plan.lookalikes[0].id.clone();
        run(&env, true, &[id]).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(home.join(".claude.json")).unwrap()).unwrap();
        let keys: Vec<&String> = v["mcpServers"].as_object().unwrap().keys().collect();
        assert_eq!(keys, ["fs", "devcat"], "the old DevCat entry is replaced, the look-alike removed, the rest kept in order");
        assert_eq!(v["mcpServers"]["devcat"]["args"], json!(["mcp", "--agent", "claude-code"]));
        assert_eq!(v["numStartups"], 3);
        // as Claude Code keys the folder (`/` separators, also on Windows)
        let key = claude_key(&folder.to_string_lossy());
        assert_eq!(v["projects"][&key]["mcpServers"]["devcat"]["args"], json!(["mcp", "--agent", "claude-code", "--project", "p1"]));
        assert_eq!(v["projects"][&key]["allowedTools"], json!([]));
        assert_eq!(v["projects"][gone]["mcpServers"], json!({}));
        assert_eq!(v["projects"][gone]["allowedTools"], json!(["Bash"]), "Claude's own settings for the folder stay");
        assert!(home.join(".claude.json.devcat-bak").exists());

        let again = run(&env, true, &[]).unwrap();
        assert!(again.changes.iter().all(|c| c.action == Action::Unchanged), "syncing twice changes nothing: {:?}", again.changes);
        let _ = (std::fs::remove_dir_all(home), std::fs::remove_dir_all(folder));
    }

    #[test]
    fn every_claude_account_gets_the_entry() {
        let (home, folder, acct, unstarted) = (tmp(), tmp(), tmp(), tmp());
        std::fs::write(home.join(".claude.json"), "{}").unwrap();
        std::fs::write(acct.join(".claude.json"), r#"{"oauthAccount":{"emailAddress":"b@x.y"}}"#).unwrap();
        let mut env = env(&home, &folder);
        env.claude_accounts = vec![acct.clone(), unstarted.clone()];
        let plan = run(&env, true, &[]).unwrap();
        assert_eq!(plan.agents.iter().filter(|a| *a == "Claude Code").count(), 1);
        for f in [home.join(".claude.json"), acct.join(".claude.json")] {
            let v: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
            assert_eq!(v["mcpServers"]["devcat"]["args"], json!(["mcp", "--agent", "claude-code"]), "{}", f.display());
            assert_eq!(v["projects"][claude_key(&folder.to_string_lossy())]["mcpServers"]["devcat"]["args"], json!(["mcp", "--agent", "claude-code", "--project", "p1"]));
        }
        let v: Value = serde_json::from_str(&std::fs::read_to_string(acct.join(".claude.json")).unwrap()).unwrap();
        assert_eq!(v["oauthAccount"]["emailAddress"], "b@x.y", "the account's login stays");
        assert!(!unstarted.join(".claude.json").exists(), "an account never started is left to Claude Code");
        for d in [home, folder, acct, unstarted] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn codex_cursor_and_gemini_get_the_folder_following_entry() {
        let (home, folder) = (tmp(), tmp());
        for d in [".codex", ".cursor", ".gemini"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        std::fs::write(home.join(".codex/config.toml"), "# mine\nmodel = \"o4\"\n\n[mcp_servers.redis]\ncommand = \"uvx\"\nargs = [\"mcp-server-redis\", \"--url\", \"redis://127.0.0.1:6379\"]\n").unwrap();
        std::fs::write(home.join(".gemini/settings.json"), r#"{"theme":"dark"}"#).unwrap();
        let mut env = env(&home, &folder);
        env.connections.push(conn(json!({ "id": "c2", "name": "cache", "kind": "redis", "host": "localhost" })));

        let plan = run(&env, true, &[]).unwrap();
        assert_eq!(plan.agents, ["Cursor", "Gemini CLI", "Codex"]);
        let toml = std::fs::read_to_string(home.join(".codex/config.toml")).unwrap();
        assert!(toml.starts_with("# mine\nmodel = \"o4\""), "comments and settings stay: {toml}");
        assert!(toml.contains("[mcp_servers.devcat]\ncommand = \"/Applications/DevCat.app/Contents/MacOS/devcat\"\nargs = [\"mcp\", \"--agent\", \"codex\"]"), "{toml}");
        assert_eq!(plan.lookalikes.iter().map(|l| (l.agent.as_str(), l.server.as_str(), l.connection.as_str())).collect::<Vec<_>>(), [("Codex", "redis", "cache")]);
        let cursor: Value = serde_json::from_str(&std::fs::read_to_string(home.join(".cursor/mcp.json")).unwrap()).unwrap();
        assert_eq!(cursor["mcpServers"]["devcat"]["args"], json!(["mcp", "--agent", "cursor", "--folder", "${workspaceFolder}"]));
        let gemini: Value = serde_json::from_str(&std::fs::read_to_string(home.join(".gemini/settings.json")).unwrap()).unwrap();
        assert_eq!((gemini["theme"].as_str(), gemini["mcpServers"]["devcat"]["args"].clone()), (Some("dark"), json!(["mcp", "--agent", "gemini"])));

        let id = plan.lookalikes[0].id.clone();
        let again = run(&env, true, &[id]).unwrap();
        assert!(again.changes.iter().all(|c| c.action == Action::Unchanged));
        let toml = std::fs::read_to_string(home.join(".codex/config.toml")).unwrap();
        assert!(!toml.contains("mcp-server-redis") && toml.contains("[mcp_servers.devcat]"), "{toml}");
        let _ = (std::fs::remove_dir_all(home), std::fs::remove_dir_all(folder));
    }

    #[test]
    fn command_code_gets_its_user_mcp_json_and_keeps_other_servers() {
        let (home, folder) = (tmp(), tmp());
        std::fs::create_dir_all(home.join(".commandcode")).unwrap();
        let mine = r#"{"mcpServers":{"web":{"transport":"http","url":"https://x.example/mcp"},"old":{"command":"devcat","args":["mcp"]}},"other":1}"#;
        std::fs::write(home.join(".commandcode/mcp.json"), mine).unwrap();
        let env = env(&home, &folder);
        let plan = run(&env, true, &[]).unwrap();
        assert_eq!(plan.agents, ["Command Code"]);
        let read = || -> Value { serde_json::from_str(&std::fs::read_to_string(home.join(".commandcode/mcp.json")).unwrap()).unwrap() };
        let v = read();
        assert_eq!(v["other"], 1);
        assert_eq!(v["mcpServers"]["web"]["url"], "https://x.example/mcp");
        assert!(v["mcpServers"].get("old").is_none(), "an old devcat mcp entry is replaced, not duplicated");
        assert_eq!(v["mcpServers"]["devcat"]["args"], json!(["mcp", "--agent", "command-code"]));
        assert!(home.join(".commandcode/mcp.json.devcat-bak").exists());
        assert!(run(&env, true, &[]).unwrap().changes.iter().all(|c| c.action == Action::Unchanged));
        // removing: only DevCat's entry goes
        let mut doc = read();
        set_server(servers_mut(doc.as_object_mut().unwrap()), None);
        assert_eq!(doc["mcpServers"].as_object().unwrap().keys().collect::<Vec<_>>(), ["web"]);
        let _ = (std::fs::remove_dir_all(home), std::fs::remove_dir_all(folder));
    }

    #[test]
    fn opencode_gets_its_entry_and_keeps_the_rest() {
        let (home, folder) = (tmp(), tmp());
        let dir = home.join(".config").join("opencode");
        std::fs::create_dir_all(&dir).unwrap();
        let env = env(&home, &folder);
        let read = |f: &str| -> Value { serde_json::from_str(&std::fs::read_to_string(dir.join(f)).unwrap()).unwrap() };

        // no config yet: one is made
        run(&env, true, &[]).unwrap();
        assert_eq!(read("opencode.json")["mcp"]["devcat"], json!({ "type": "local", "command": [env.exe.clone(), "mcp", "--agent", "opencode"], "enabled": true }));

        // an older entry under another name is replaced, other servers and settings stay
        std::fs::write(dir.join("opencode.json"), r#"{"theme":"x","mcp":{"old":{"type":"local","command":["/old/devcat","mcp"]},"web":{"type":"remote","url":"https://x.example/mcp"}}}"#).unwrap();
        let plan = run(&env, true, &[]).unwrap();
        assert_eq!((plan.agents.clone(), plan.changes[0].action), (vec!["OpenCode".to_string()], Action::Update));
        let v = read("opencode.json");
        assert_eq!(v["mcp"].as_object().unwrap().keys().collect::<Vec<_>>(), ["web", "devcat"]);
        assert_eq!(v["theme"], "x");
        assert!(run(&env, true, &[]).unwrap().changes.iter().all(|c| c.action == Action::Unchanged));

        // a .jsonc with comments is left exactly as it is, and the plan says what to do
        std::fs::remove_file(dir.join("opencode.json")).unwrap();
        let mine = "{\n  // mine\n  \"theme\": \"x\"\n}\n";
        std::fs::write(dir.join("opencode.jsonc"), mine).unwrap();
        let plan = run(&env, true, &[]).unwrap();
        assert!(plan.changes.is_empty());
        assert!(plan.notes.iter().any(|n| n.contains("opencode.jsonc") && n.contains("\"devcat\"")), "{:?}", plan.notes);
        assert_eq!(std::fs::read_to_string(dir.join("opencode.jsonc")).unwrap(), mine);
        assert!(!dir.join("opencode.json").exists());
        let _ = (std::fs::remove_dir_all(home), std::fs::remove_dir_all(folder));
    }

    #[test]
    fn a_switched_off_agent_loses_only_devcats_entry() {
        let (home, folder) = (tmp(), tmp());
        for d in [".codex", ".cursor", ".gemini", ".config/opencode"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        std::fs::write(home.join(".claude.json"), r#"{"numStartups":1,"mcpServers":{"fs":{"command":"npx"}}}"#).unwrap();
        std::fs::write(home.join(".codex/config.toml"), "model = \"o4\"\n\n[mcp_servers.fs]\ncommand = \"npx\"\n").unwrap();
        let mut env = env(&home, &folder);
        run(&env, true, &[]).unwrap();
        let text = |f: &str| std::fs::read_to_string(home.join(f)).unwrap();
        let files = [".claude.json", ".codex/config.toml", ".cursor/mcp.json", ".gemini/settings.json", ".config/opencode/opencode.json"];
        assert!(files.iter().all(|f| text(f).contains("devcat")));

        // one off: only that one changes
        env.off = vec!["Codex".into()];
        let preview = run(&env, false, &[]).unwrap();
        assert_eq!(preview.off, ["Codex"]);
        let removed: Vec<&str> = preview.changes.iter().filter(|c| c.action == Action::Remove).map(|c| c.agent.as_str()).collect();
        assert_eq!(removed, ["Codex"]);
        run(&env, true, &[]).unwrap();
        assert_eq!(text(".codex/config.toml"), "model = \"o4\"\n\n[mcp_servers.fs]\ncommand = \"npx\"\n");
        assert!(text(".cursor/mcp.json").contains("devcat"));
        // and it stays out
        assert!(run(&env, true, &[]).unwrap().changes.iter().all(|c| c.agent != "Codex"));

        // all off ("Remove from all agents"): every entry goes, every other setting stays
        env.off = all_agents();
        run(&env, true, &[]).unwrap();
        for f in files {
            assert!(!text(f).contains("devcat mcp") && !text(f).contains("\"devcat\""), "{f}: {}", text(f));
        }
        let claude: Value = serde_json::from_str(&text(".claude.json")).unwrap();
        assert_eq!((claude["numStartups"].clone(), claude["mcpServers"]["fs"]["command"].clone()), (json!(1), json!("npx")));

        // on again
        env.off.clear();
        run(&env, true, &[]).unwrap();
        assert!(files.iter().all(|f| text(f).contains("devcat")));
        let _ = (std::fs::remove_dir_all(home), std::fs::remove_dir_all(folder));
    }

    #[test]
    fn an_unreadable_config_is_a_note_and_the_others_are_still_done() {
        let (home, folder) = (tmp(), tmp());
        for d in [".codex", ".cursor", ".gemini"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        let broken = [(".claude.json", "[1]"), (".codex/config.toml", "= nonsense"), (".cursor/mcp.json", "{ // mine\n }")];
        for (f, text) in broken {
            std::fs::write(home.join(f), text).unwrap();
        }
        let mut env = env(&home, &folder);
        for apply in [false, true] {
            let plan = run(&env, apply, &[]).unwrap();
            assert_eq!(plan.changes.iter().map(|c| c.agent.as_str()).collect::<Vec<_>>(), ["Gemini CLI"]);
            for name in ["Claude Code: ~/.claude.json", "Codex: ~/.codex/config.toml", "Cursor: ~/.cursor/mcp.json"] {
                assert!(plan.notes.iter().any(|n| n.starts_with(name)), "{name}: {:?}", plan.notes);
            }
            assert_eq!(plan.notes.len(), 3, "{:?}", plan.notes);
        }
        assert!(std::fs::read_to_string(home.join(".gemini/settings.json")).unwrap().contains("devcat"));
        // removing too: the rest goes, and the plan says what stayed
        env.off = all_agents();
        let plan = run(&env, true, &[]).unwrap();
        assert_eq!(plan.notes.len(), 3, "{:?}", plan.notes);
        assert!(!std::fs::read_to_string(home.join(".gemini/settings.json")).unwrap().contains("devcat"));
        for (f, text) in broken {
            assert_eq!(std::fs::read_to_string(home.join(f)).unwrap(), text, "left as it was");
        }
        let _ = (std::fs::remove_dir_all(home), std::fs::remove_dir_all(folder));
    }

    #[test]
    fn agents_not_installed_are_left_alone() {
        let (home, folder) = (tmp(), tmp());
        let plan = run(&env(&home, &folder), true, &[]).unwrap();
        assert!(plan.changes.is_empty() && plan.agents.is_empty());
        assert_eq!(std::fs::read_dir(&home).unwrap().count(), 0);
        let _ = (std::fs::remove_dir_all(home), std::fs::remove_dir_all(folder));
    }

    #[test]
    fn repo_configs_only_lose_ticked_lookalikes() {
        let (home, folder) = (tmp(), tmp());
        std::fs::write(folder.join(".mcp.json"), r#"{"mcpServers":{"db":{"command":"npx","args":["@modelcontextprotocol/server-postgres","postgresql://localhost:5432/shop"]},"web":{"command":"npx","args":["web"]}}}"#).unwrap();
        let env = env(&home, &folder);
        let plan = run(&env, true, &[]).unwrap();
        assert_eq!(plan.lookalikes.len(), 1);
        assert!(std::fs::read_to_string(folder.join(".mcp.json")).unwrap().contains("server-postgres"), "not ticked: kept");
        run(&env, true, &[plan.lookalikes[0].id.clone()]).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(folder.join(".mcp.json")).unwrap()).unwrap();
        assert_eq!(v["mcpServers"].as_object().unwrap().keys().collect::<Vec<_>>(), ["web"]);
        let _ = (std::fs::remove_dir_all(home), std::fs::remove_dir_all(folder));
    }

    fn target(home: &Path, agent: &str) -> Target {
        targets(home).into_iter().find(|t| t.agent == agent).unwrap()
    }

    /// What a JSONC config says (comments aside).
    fn jsonc(path: &Path) -> Value {
        CstRootNode::parse(&std::fs::read_to_string(path).unwrap(), &Default::default()).unwrap().value().unwrap().to_serde_value().unwrap()
    }

    #[test]
    fn a_commented_config_keeps_its_comments_and_other_servers() {
        let (home, folder) = (tmp(), tmp());
        let zed = target(&home, "Zed");
        std::fs::create_dir_all(&zed.dir).unwrap();
        let mine = "// Zed settings\n{\n  \"theme\": \"One\", // the dark one\n  \"context_servers\": {\n    // my own server\n    \"web\": { \"command\": \"npx\", \"args\": [\"web\"] },\n    \"pg\": { \"command\": \"npx\", \"args\": [\"server-postgres\", \"postgres://localhost:5432/shop\"] },\n  },\n}\n";
        std::fs::write(&zed.path, mine).unwrap();
        let mut env = env(&home, &folder);
        let text = || std::fs::read_to_string(&zed.path).unwrap();
        let comments = ["// Zed settings", "// the dark one", "// my own server"];

        let preview = run(&env, false, &[]).unwrap();
        assert_eq!((preview.agents.clone(), preview.changes[0].action), (vec!["Zed".to_string()], Action::Add));
        assert_eq!(text(), mine, "a preview writes nothing");
        assert_eq!(preview.lookalikes.iter().map(|l| l.server.as_str()).collect::<Vec<_>>(), ["pg"]);

        run(&env, true, &[]).unwrap();
        assert!(comments.iter().all(|c| text().contains(c)), "{}", text());
        let v = jsonc(&zed.path);
        assert_eq!(v["context_servers"]["devcat"], json!({ "command": env.exe, "args": ["mcp", "--agent", "zed"], "env": {} }));
        assert_eq!(v["context_servers"].as_object().unwrap().len(), 3);
        assert_eq!(std::fs::read_to_string(zed.dir.join("settings.json.devcat-bak")).unwrap(), mine);
        let once = text();
        assert!(run(&env, true, &[]).unwrap().changes.iter().all(|c| c.action == Action::Unchanged));
        assert_eq!(text(), once);

        // DevCat moved; what the user added to the entry stays
        std::fs::write(&zed.path, once.replace("\"env\": {}", "\"env\": { \"A\": \"1\" }, // why\n      \"timeout\": 5")).unwrap();
        env.exe = "/new/place/devcat".into();
        assert_eq!(run(&env, true, &[]).unwrap().changes[0].action, Action::Update);
        let v = jsonc(&zed.path);
        assert_eq!((v["context_servers"]["devcat"]["command"].clone(), v["context_servers"]["devcat"]["env"].clone()), (json!("/new/place/devcat"), json!({ "A": "1" })));
        assert!(text().contains("// why") && comments.iter().all(|c| text().contains(c)), "{}", text());

        // switched off: only DevCat's entry goes
        env.off = vec!["Zed".into()];
        run(&env, true, &[]).unwrap();
        assert!(comments.iter().all(|c| text().contains(c)), "{}", text());
        assert_eq!(jsonc(&zed.path)["context_servers"].as_object().unwrap().keys().collect::<Vec<_>>(), ["web", "pg"]);
        let _ = (std::fs::remove_dir_all(home), std::fs::remove_dir_all(folder));
    }

    #[test]
    fn the_other_agents_get_their_entry_where_they_read_it() {
        let (home, folder) = (tmp(), tmp());
        let env_of = |off: &[&str]| {
            let mut e = env(&home, &folder);
            e.off = off.iter().map(|s| s.to_string()).collect();
            e
        };
        for t in targets(&home) {
            std::fs::create_dir_all(&t.dir).unwrap();
        }
        // switched off and no config yet: none is made
        run(&env_of(&["Claude Desktop", "GitHub Copilot", "Windsurf", "Cline", "Zed"]), true, &[]).unwrap();
        assert!(targets(&home).iter().all(|t| !t.path.exists()));

        let plan = run(&env_of(&[]), true, &[]).unwrap();
        assert_eq!(plan.agents, ["Claude Desktop", "GitHub Copilot", "Windsurf", "Cline", "Zed"]);
        for t in targets(&home) {
            let entry = jsonc(&t.path)[t.key]["devcat"].clone();
            assert_eq!(entry["args"], json!(["mcp", "--agent", id_of(t.agent)]), "{}", t.agent);
        }
        assert_eq!(jsonc(&target(&home, "GitHub Copilot").path)["mcpServers"]["devcat"]["tools"], json!(["*"]));
        assert!(home.join(".cline/data/settings/cline_mcp_settings.json").exists() && home.join(".copilot/mcp-config.json").exists());

        // what isn't an object, or can't be read, is left as it is
        let desktop = target(&home, "Claude Desktop").path;
        for broken in ["{ \"mcpServers\": [1] }", "[1]", "{ nonsense"] {
            std::fs::write(&desktop, broken).unwrap();
            let plan = run(&env_of(&[]), true, &[]).unwrap();
            assert!(plan.notes.iter().any(|n| n.starts_with("Claude Desktop:")), "{broken}: {:?}", plan.notes);
            assert_eq!(std::fs::read_to_string(&desktop).unwrap(), broken);
        }
        let _ = (std::fs::remove_dir_all(home), std::fs::remove_dir_all(folder));
    }

    #[test]
    fn the_users_additions_to_the_entry_stay() {
        let want = json!({ "type": "stdio", "command": "/new/devcat", "args": ["mcp"], "env": {} });
        let old = json!({ "type": "http", "url": "https://x.example", "command": "/old/devcat", "args": [], "env": { "A": "1" }, "timeout": 9 });
        assert_eq!(merged(Some(&old), &want), json!({ "type": "stdio", "command": "/new/devcat", "args": ["mcp"], "env": { "A": "1" }, "timeout": 9 }));
        assert_eq!(merged(Some(&json!("nonsense")), &want), want);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_config_stays_a_link() {
        let (home, folder, dotfiles) = (tmp(), tmp(), tmp());
        std::fs::create_dir_all(home.join(".cursor")).unwrap();
        std::fs::write(dotfiles.join("mcp.json"), "{}").unwrap();
        std::os::unix::fs::symlink(dotfiles.join("mcp.json"), home.join(".cursor/mcp.json")).unwrap();
        run(&env(&home, &folder), true, &[]).unwrap();
        assert!(home.join(".cursor/mcp.json").is_symlink());
        assert!(std::fs::read_to_string(dotfiles.join("mcp.json")).unwrap().contains("devcat"));
        for d in [home, folder, dotfiles] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn the_watcher_sees_a_removed_entry_and_a_new_agent() {
        let (home, folder) = (tmp(), tmp());
        std::fs::create_dir_all(home.join(".cursor")).unwrap();
        let env = env(&home, &folder);
        run(&env, true, &[]).unwrap();
        let paths = watched(&home, &[]);
        let seen = stamps(&paths);
        std::fs::write(home.join(".cursor/other.log"), "x").unwrap();
        assert!(stamps(&paths) == seen, "what an agent keeps in its folder isn't a change");
        std::fs::write(home.join(".cursor/mcp.json"), "{}").unwrap();
        assert!(stamps(&paths) != seen, "an entry taken out is");
        run(&env, true, &[]).unwrap();
        assert!(std::fs::read_to_string(home.join(".cursor/mcp.json")).unwrap().contains("devcat"));
        let seen = stamps(&paths);
        std::fs::create_dir_all(home.join(".copilot")).unwrap();
        assert!(stamps(&paths) != seen, "an agent installed later is");
        let _ = (std::fs::remove_dir_all(home), std::fs::remove_dir_all(folder));
    }

    #[test]
    fn every_agent_has_a_config_to_paste() {
        let (home, folder) = (tmp(), tmp());
        let env = env(&home, &folder);
        for id in AGENTS.iter().map(|a| a.1).chain(BY_HAND) {
            let s = snippet_of(&env, id).unwrap();
            if id == "codex" {
                let doc: toml_edit::DocumentMut = s.text.parse().unwrap();
                assert_eq!(doc["mcp_servers"]["devcat"]["command"].as_str(), Some(env.exe.as_str()), "{}", s.text);
            } else {
                let v: Value = serde_json::from_str(&s.text).unwrap();
                let key = v.as_object().unwrap().keys().next().unwrap().clone();
                assert!(v[&key]["devcat"].to_string().contains("\"mcp\""), "{id}: {}", s.text);
            }
        }
        assert!(snippet_of(&env, "vscode").unwrap().text.contains("\"servers\""));
        assert!(snippet_of(&env, "emacs").is_err());
        assert_eq!(std::fs::read_dir(&home).unwrap().count(), 0, "nothing is written");
        let _ = (std::fs::remove_dir_all(home), std::fs::remove_dir_all(folder));
    }
}
