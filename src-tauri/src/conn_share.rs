//! Computers → "Copy connections from here…": the connection definitions, projects and AI access of
//! another computer of the user, copied to this one. A named exception to "nothing new on the host"
//! (AGENTS.md, "Remote computers"):
//!
//! - The host answers `connections_share` to another computer paired with **full** access only
//!   (`remote/dispatch.rs`), and never sends a secret: no password, no connection string with a login
//!   in it, no kubeconfig, no key and no path to one. What it can't send without one is named with the
//!   reason (`LeftOut`). Only the options in `OPTIONS` go along, never an unknown one.
//! - This side asks only when the user clicks (`computers_connections_pull`), checks everything again
//!   (`problem`), and shows each item with its address and what it would change. Only the ticked ones
//!   are saved (`computers_connections_apply`), and only as they were shown.
//! - A connection that goes elsewhere than before (`moved`) loses the saved password first: it's never
//!   sent to a place another computer named. The user enters it again.
//! - Agents don't get what comes in: AI access starts Off, unless the user picks the other computer's.
use crate::error::{AppError, AppResult};
use crate::models::{ConnectionConfig, ConnectionKind, McpAccess, Project, SshConfig};
use crate::projects::ProjectStore;
use crate::state::St;
use crate::store::ConnectionStore;
use devcat_harness::tools::chat_search::redact;
use parking_lot::Mutex;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

/// The driver options that say where or how to connect and hold no secret.
const OPTIONS: &[&str] = &["context", "namespace", "managementPort", "useTls", "insecureTls", "trustCert", "basePath", "schema", "authSource", "poolSize"];
/// The parts of a connection string's `?…` that hold no secret.
const URL_KEYS: &[&str] = &["authsource", "directconnection", "readpreference", "replicaset", "retrywrites", "ssl", "sslmode", "tls", "w"];
const MAX_CONNECTIONS: usize = 2000;
const MAX_PROJECTS: usize = 500;
/// How long a pulled list can be imported.
const TTL: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedProject {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub remotes: Vec<String>,
    #[serde(default)]
    pub agents: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedSsh {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: String,
}

/// A VPN or tunnel profile, by id and name only: profiles themselves aren't shared.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SharedNetwork {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedConnection {
    pub id: String,
    pub name: String,
    pub kind: ConnectionKind,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub database: Option<String>,
    /// A SQLite file on the SSH host, never a path of the sharing computer.
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub ssl_mode: Option<String>,
    #[serde(default)]
    pub ssh: Option<SharedSsh>,
    #[serde(default)]
    pub network: Option<SharedNetwork>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub options: BTreeMap<String, String>,
    #[serde(default)]
    pub read_only: bool,
    /// What agents may do with it there.
    pub access: McpAccess,
    #[serde(default)]
    pub confirm: bool,
    /// Settings that stayed behind (names only).
    #[serde(default)]
    pub dropped: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LeftOut {
    pub name: String,
    pub why: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shared {
    pub projects: Vec<SharedProject>,
    pub connections: Vec<SharedConnection>,
    pub left_out: Vec<LeftOut>,
}

// ---------------------------------------------------------------- what may leave, and come in

fn set(s: Option<&str>) -> Option<String> {
    s.map(str::trim).filter(|s| !s.is_empty()).map(String::from)
}

/// Text DevCat shows and saves: short, and nothing invisible that makes it read as something else.
fn plain(s: &str, max: usize) -> bool {
    s.chars().count() <= max && !s.chars().any(|c| c.is_control() || crate::computers::invisible(c))
}

/// Text only to read (why something was left out), made plain.
fn made_plain(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control() && !crate::computers::invisible(*c)).take(max).collect()
}

/// Ids are parts of keychain keys (`<id>:password`): nothing that could name another one.
fn id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// A connection string without a login or an option DevCat doesn't know.
fn url_ok(u: &str) -> bool {
    let Ok(p) = reqwest::Url::parse(u.trim()) else { return false };
    p.has_host() && p.username().is_empty() && p.password().is_none() && !u.contains('@') && p.fragment().is_none() && p.query_pairs().all(|(k, _)| URL_KEYS.contains(&k.to_lowercase().as_str()))
}

fn color_ok(c: &str) -> bool {
    c.strip_prefix('#').is_some_and(|h| matches!(h.len(), 3 | 6 | 8) && h.chars().all(|c| c.is_ascii_hexdigit()))
}

/// `password=…` and the like, anywhere in a value.
static SECRET_PAIR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(password|passwd|pwd|secret|token|api[_-]?key|access[_-]?key)\s*=").expect("a pattern"));

/// A host written as a URL (Docker's) with nothing that could be a password: a user for ssh only,
/// no path and no query.
fn host_url_ok(h: &str) -> bool {
    let Some((scheme, rest)) = h.split_once("://") else { return true };
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    !rest.contains(['/', '?', '#']) && rest.rsplit_once('@').is_none_or(|(user, _)| scheme.eq_ignore_ascii_case("ssh") && !user.contains(':'))
}

/// Why a definition can't be shared (or taken): the same check on both computers.
fn problem(c: &SharedConnection) -> Option<&'static str> {
    use ConnectionKind::*;
    const SECRET: &str = "a setting may hold a password";
    match c.kind {
        Ssh => return Some("SSH sessions stay on their computer"),
        Jdbc => return Some("it runs a driver file of that computer"),
        Sqlite if c.ssh.is_none() || c.file.is_none() => return Some("its file is on that computer"),
        Docker if !["tcp://", "ssh://", "http://", "https://"].iter().any(|s| c.host.starts_with(s)) => return Some("it's the Docker of that computer"),
        _ => {}
    }
    if c.url.as_deref().is_some_and(|u| !url_ok(u)) {
        return Some("its connection string may hold a password");
    }
    if !id_ok(&c.id) || c.name.trim().is_empty() {
        return Some("it has no valid id or name");
    }
    let ssh: Vec<&str> = c.ssh.iter().flat_map(|s| [s.host.as_str(), s.user.as_str()]).collect();
    // where it connects, and what else could carry a login
    let mut values = vec![c.host.as_str(), c.database.as_deref().unwrap_or(""), c.file.as_deref().unwrap_or(""), c.url.as_deref().unwrap_or(""), c.ssl_mode.as_deref().unwrap_or("")];
    values.extend(c.options.values().map(String::as_str));
    values.extend(&ssh);
    if values.iter().chain([&c.name.as_str(), &c.user.as_str()]).any(|v| !plain(v, 500)) || [&c.host].into_iter().chain(c.ssh.iter().map(|s| &s.host)).any(|h| h.contains(char::is_whitespace)) {
        return Some("a setting has characters DevCat doesn't take");
    }
    // `user:password@host` in a field that isn't a connection string
    let login = |v: &str| v.rsplit_once('@').is_some_and(|(u, _)| u.rsplit("://").next().unwrap_or(u).contains(':') || c.kind != Docker);
    // a kube context is often `user@cluster`
    let options = c.options.iter().filter(|(k, _)| !(c.kind == Kubernetes && *k == "context")).map(|(_, v)| v.as_str());
    let elsewhere = [c.host.as_str(), c.database.as_deref().unwrap_or("")].into_iter().chain(options).chain(c.ssh.iter().map(|s| s.host.as_str()));
    // names, where `user:password` doesn't belong
    let names = [c.user.as_str(), c.database.as_deref().unwrap_or("")].into_iter().chain(c.ssh.iter().map(|s| s.user.as_str()));
    let named = names.into_iter().any(|v| v.contains(':'));
    let paired = values.iter().chain([&c.user.as_str()]).any(|v| SECRET_PAIR.is_match(v) || redact(v) != **v);
    if elsewhere.into_iter().any(login) || named || paired || !host_url_ok(&c.host) {
        return Some(SECRET);
    }
    if c.ssh.as_ref().is_some_and(|s| !matches!(s.auth.as_str(), "password" | "key")) || c.options.keys().any(|k| !OPTIONS.contains(&k.as_str())) {
        return Some("it has settings this DevCat doesn't know");
    }
    None
}

// ---------------------------------------------------------------- the host

fn share_one(c: &ConnectionConfig, projects: &[Project], network: &dyn Fn(&str) -> Option<String>) -> Result<SharedConnection, &'static str> {
    let project = c.project_id.as_deref().and_then(|id| projects.iter().find(|p| p.id == id));
    let ssh = c.ssh.as_ref().filter(|s| s.enabled);
    let mut dropped: Vec<String> = c.options.iter().filter(|(k, v)| !OPTIONS.contains(&k.as_str()) && *k != "networkId" && !v.trim().is_empty()).map(|(k, _)| format!("the option {}", made_plain(k, 60))).collect();
    dropped.sort();
    if c.kind == ConnectionKind::Kubernetes {
        dropped.push("the kubeconfig".into());
    }
    if ssh.is_some_and(|s| s.key_path.as_deref().is_some_and(|k| !k.trim().is_empty())) {
        dropped.push("the SSH key".into());
    }
    let s = SharedConnection {
        id: c.id.clone(),
        name: redact(c.name.trim()),
        kind: c.kind,
        host: c.host.trim().into(),
        port: c.port,
        user: c.user.trim().into(),
        database: set(c.database.as_deref()),
        file: set(c.file_path.as_deref()).filter(|_| c.kind == ConnectionKind::Sqlite && ssh.is_some()),
        url: set(c.url.as_deref()),
        ssl_mode: set(c.ssl_mode.as_deref()),
        ssh: ssh.map(|s| SharedSsh { host: s.host.trim().into(), port: s.port, user: s.user.trim().into(), auth: s.auth.clone() }),
        network: c.options.get("networkId").and_then(|id| Some(SharedNetwork { id: id.clone(), name: redact(&network(id)?) })),
        color: c.color.clone().filter(|c| color_ok(c)),
        project: project.map(|p| p.id.clone()),
        options: c.options.iter().filter(|(k, v)| OPTIONS.contains(&k.as_str()) && !v.trim().is_empty()).map(|(k, v)| (k.clone(), v.trim().to_string())).collect(),
        read_only: c.read_only,
        access: c.agent_access(project),
        confirm: c.mcp_confirm == Some(true),
        dropped,
    };
    match problem(&s) {
        Some(why) => Err(why),
        None => Ok(s),
    }
}

/// What this computer tells another one of the user's (`remote/dispatch.rs`).
pub fn share(conns: &[ConnectionConfig], projects: &[Project], network: impl Fn(&str) -> Option<String>) -> Shared {
    let mut out = Shared::default();
    for c in conns {
        match share_one(c, projects, &network) {
            Ok(s) => out.connections.push(s),
            Err(why) => out.left_out.push(LeftOut { name: redact(&c.name), why: why.into() }),
        }
    }
    out.projects = projects
        .iter()
        .map(|p| SharedProject {
            id: p.id.clone(),
            name: redact(&p.name),
            color: p.color.clone().filter(|c| color_ok(c)),
            description: set(p.description.as_deref()).map(|d| redact(&d)),
            remotes: p.remotes.clone().unwrap_or_default(),
            agents: p.agents.clone().unwrap_or_default(),
        })
        .collect();
    out
}

// ---------------------------------------------------------------- this computer: reading the answer

/// The other computer's answer, item by item: one this DevCat can't read or doesn't trust is left
/// out by name, never fixed up.
fn read(v: &Value) -> Shared {
    let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
    let mut out = Shared::default();
    let name_of = |v: &Value| made_plain(v["name"].as_str().unwrap_or("?"), 100);
    for p in list("projects").into_iter().take(MAX_PROJECTS) {
        let name = name_of(&p);
        match serde_json::from_value::<SharedProject>(p) {
            Ok(mut p) if id_ok(&p.id) && !p.name.trim().is_empty() && plain(&p.name, 200) && !out.projects.iter().any(|x| x.id == p.id) => {
                p.name = p.name.trim().into();
                p.color = p.color.filter(|c| color_ok(c));
                p.description = p.description.map(|d| made_plain(&d, 2000));
                p.remotes = p.remotes.iter().filter_map(|r| crate::projects::clean_remotes(std::slice::from_ref(r)).ok()).flatten().collect();
                p.agents.retain(|a| plain(a, 60) && !a.trim().is_empty());
                out.projects.push(p);
            }
            _ => out.left_out.push(LeftOut { name, why: "this DevCat can't read that project".into() }),
        }
    }
    for c in list("connections").into_iter().take(MAX_CONNECTIONS) {
        let name = name_of(&c);
        let left = match serde_json::from_value::<SharedConnection>(c) {
            Err(_) => Some("this DevCat doesn't know that kind of connection"),
            Ok(c) if out.connections.iter().any(|x| x.id == c.id) => Some("it came twice"),
            Ok(mut c) => match problem(&c) {
                Some(why) => Some(why),
                None => {
                    c.color = c.color.filter(|c| color_ok(c));
                    c.network = c.network.filter(|n| id_ok(&n.id)).map(|n| SharedNetwork { name: made_plain(&n.name, 100), ..n });
                    c.dropped = c.dropped.iter().take(20).map(|d| made_plain(d, 80)).collect();
                    // read-only is never full, whatever it says
                    if c.read_only && c.access == McpAccess::Full {
                        c.access = McpAccess::Read;
                    }
                    out.connections.push(c);
                    None
                }
            },
        };
        out.left_out.extend(left.map(|why| LeftOut { name, why: why.into() }));
    }
    for l in list("leftOut").into_iter().take(MAX_CONNECTIONS).filter_map(|l| serde_json::from_value::<LeftOut>(l).ok()) {
        out.left_out.push(LeftOut { name: made_plain(&l.name, 100), why: made_plain(&l.why, 200) });
    }
    out
}

// ---------------------------------------------------------------- what an import would do

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    New,
    Update,
    /// Only what agents may do with it differs.
    Access,
    Same,
    /// Can't be imported (`Item::notes` says why).
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Change {
    pub field: String,
    pub from: String,
    pub to: String,
}

/// A connection as the user sees it before the import.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub name: String,
    pub kind: ConnectionKind,
    /// Where it connects: `host:port`, the connection string, the file.
    pub address: String,
    pub user: String,
    pub database: Option<String>,
    pub ssl_mode: Option<String>,
    pub tunnel: Option<String>,
    pub network: Option<String>,
    /// The driver options a new one is saved with (for one that is here, `changes` has them).
    pub options: Vec<(String, String)>,
    /// The id and name of its project.
    pub project: Option<(String, String)>,
    pub read_only: bool,
    /// What agents may do with it on the other computer, and here now.
    pub there: McpAccess,
    pub here: Option<McpAccess>,
    pub action: Action,
    pub changes: Vec<Change>,
    /// Agents lose it here unless the user picks otherwise (new, or not what it was).
    pub access_off: bool,
    /// The saved password goes: it's for the old place.
    pub password_again: bool,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProjectItem {
    pub id: String,
    pub name: String,
    pub action: Action,
    pub changes: Vec<Change>,
}

fn addr(host: &str, port: Option<u16>) -> String {
    match port {
        Some(p) => format!("{host}:{p}"),
        None if host.is_empty() => "(none)".into(),
        None => format!("{host} (default port)"),
    }
}

/// Where `c` connects, without a login that a saved connection string holds.
fn address(c: &ConnectionConfig) -> String {
    if let Some(u) = set(c.url.as_deref()) {
        return if url_ok(&u) { u } else { reqwest::Url::parse(&u).ok().and_then(|p| Some(format!("a connection string for {}", addr(p.host_str()?, p.port())))).unwrap_or_else(|| "a connection string".into()) };
    }
    match c.kind {
        ConnectionKind::Kubernetes => format!("context {}", c.options.get("context").map(String::as_str).unwrap_or("(current)")),
        ConnectionKind::Sqlite => c.file_path.clone().unwrap_or_default(),
        ConnectionKind::Docker => c.host.clone(),
        _ => addr(c.host.trim(), c.port),
    }
}

fn tunnel(c: &ConnectionConfig) -> Option<&SshConfig> {
    c.ssh.as_ref().filter(|s| s.enabled)
}

fn tunnel_text(c: &ConnectionConfig) -> Option<String> {
    tunnel(c).map(|s| format!("{}@{}:{} ({})", s.user, s.host, s.port, s.auth))
}

/// Whether `new` connects elsewhere, as somebody else, or with other encryption than `old`: its saved
/// password isn't for that.
fn moved(old: &ConnectionConfig, new: &ConnectionConfig) -> bool {
    let place = |c: &ConnectionConfig| {
        let options: BTreeMap<String, String> = c.options.iter().filter(|(k, v)| !v.trim().is_empty() && (OPTIONS.contains(&k.as_str()) || *k == "networkId")).map(|(k, v)| (k.clone(), v.trim().to_string())).collect();
        (c.host.trim().to_string(), c.port, c.user.trim().to_string(), set(c.url.as_deref()), set(c.file_path.as_deref()), set(c.ssl_mode.as_deref()), tunnel_text(c), options)
    };
    place(old) != place(new)
}

/// `s` as a connection of this computer, over `local` when it has it. Its AI access isn't decided yet.
fn merged(s: &SharedConnection, local: Option<&ConnectionConfig>, project: Option<String>, networks: &dyn Fn(&str) -> bool) -> ConnectionConfig {
    let mut c = local.cloned().unwrap_or_else(|| serde_json::from_value(json!({ "id": s.id, "name": s.name, "kind": s.kind })).expect("a connection"));
    c.name = s.name.trim().into();
    c.host = s.host.clone();
    c.port = s.port;
    c.user = s.user.clone();
    c.password = None;
    c.database = s.database.clone();
    c.url = s.url.clone();
    c.ssl_mode = s.ssl_mode.clone();
    if c.kind != ConnectionKind::Kubernetes {
        c.file_path = s.file.clone();
    }
    c.color = s.color.clone();
    c.project_id = project;
    c.read_only = s.read_only;
    c.options.retain(|k, _| !OPTIONS.contains(&k.as_str()));
    c.options.extend(s.options.clone());
    match &s.network {
        Some(n) if networks(&n.id) => {
            c.options.insert("networkId".into(), n.id.clone());
        }
        // a profile this computer doesn't have: what it had here stays
        Some(_) => {}
        None => {
            c.options.remove("networkId");
        }
    }
    let old = local.and_then(tunnel_text);
    match &s.ssh {
        None => c.ssh = c.ssh.filter(|s| !s.enabled),
        Some(t) => {
            let key_path = local.and_then(tunnel).and_then(|s| s.key_path.clone());
            c.ssh = Some(SshConfig { enabled: true, host: t.host.clone(), port: t.port, user: t.user.clone(), auth: t.auth.clone(), key_path, password: None });
            // the key chosen here is for the host chosen here
            if tunnel_text(&c) != old {
                c.ssh.as_mut().unwrap().key_path = None;
            }
        }
    }
    if local.is_some_and(|l| moved(l, &c)) {
        // options DevCat doesn't know may hold a login for the old place
        c.options.retain(|k, _| OPTIONS.contains(&k.as_str()) || k == "networkId");
    }
    c
}

fn differ(out: &mut Vec<Change>, field: &str, from: Option<String>, to: Option<String>) {
    let (from, to) = (from.unwrap_or_default(), to.unwrap_or_default());
    if from != to {
        let shown = |s: String| if s.is_empty() { "none".into() } else { s };
        out.push(Change { field: field.into(), from: shown(from), to: shown(to) });
    }
}

/// What is on this computer now, for the plan.
struct Here<'a> {
    conns: Vec<ConnectionConfig>,
    projects: Vec<Project>,
    /// The name of a VPN / tunnel profile of this computer.
    network: &'a dyn Fn(&str) -> Option<String>,
}

impl Here<'_> {
    /// This computer's project for a shared one: the same id, else the same name.
    fn project(&self, p: &SharedProject) -> Option<&Project> {
        self.projects.iter().find(|x| x.id == p.id).or_else(|| self.projects.iter().find(|x| x.name.eq_ignore_ascii_case(&p.name)))
    }

    fn project_item(&self, p: &SharedProject) -> ProjectItem {
        let mut changes = vec![];
        let action = match self.project(p) {
            None => Action::New,
            Some(l) => {
                if l.id == p.id {
                    differ(&mut changes, "Name", Some(l.name.clone()), Some(p.name.clone()));
                }
                differ(&mut changes, "Color", l.color.clone(), p.color.clone());
                differ(&mut changes, "Description", set(l.description.as_deref()), p.description.clone());
                differ(&mut changes, "Git remotes", l.remotes.as_ref().map(|r| r.join(", ")), Some(p.remotes.join(", ")));
                if changes.is_empty() { Action::Same } else { Action::Update }
            }
        };
        ProjectItem { id: p.id.clone(), name: p.name.clone(), action, changes }
    }

    /// `s` as it would be saved, and what the user is shown about it.
    fn item(&self, s: &SharedConnection, projects: &[SharedProject]) -> (Item, ConnectionConfig) {
        let local = self.conns.iter().find(|c| c.id == s.id);
        let shared = s.project.as_ref().and_then(|id| projects.iter().find(|p| &p.id == id));
        let project = shared.map(|p| self.project(p).map_or((p.id.clone(), p.name.clone()), |l| (l.id.clone(), l.name.clone())));
        let c = merged(s, local, project.as_ref().map(|p| p.0.clone()), &|id| (self.network)(id).is_some());
        let network = |c: &ConnectionConfig| c.options.get("networkId").map(|id| (self.network)(id).unwrap_or_else(|| "(missing profile)".into()));
        let mut notes: Vec<String> = vec![];
        if let Some(n) = s.network.as_ref().filter(|n| (self.network)(&n.id).is_none()) {
            notes.push(format!("There it goes through the VPN / tunnel \"{}\", which this computer doesn't have.", n.name));
        }
        if !s.dropped.is_empty() {
            notes.push(format!("Not copied: {}.", s.dropped.join(", ")));
        }
        let here = local.map(|l| l.agent_access(l.project_id.as_deref().and_then(|id| self.projects.iter().find(|p| p.id == id))));
        let mut changes = vec![];
        let (mut action, mut access_off, mut password_again) = (Action::New, true, false);
        if let Some(l) = local {
            differ(&mut changes, "Name", Some(l.name.clone()), Some(c.name.clone()));
            differ(&mut changes, "Address", Some(address(l)), Some(address(&c)));
            differ(&mut changes, "User", Some(l.user.trim().into()), Some(c.user.clone()));
            differ(&mut changes, "Database", set(l.database.as_deref()), c.database.clone());
            differ(&mut changes, "SSL mode", set(l.ssl_mode.as_deref()), c.ssl_mode.clone());
            differ(&mut changes, "SSH tunnel", tunnel_text(l), tunnel_text(&c));
            differ(&mut changes, "VPN / tunnel", network(l), network(&c));
            for k in OPTIONS {
                differ(&mut changes, &format!("Option {k}"), set(l.options.get(*k).map(String::as_str)), c.options.get(*k).cloned());
            }
            let lost: Vec<&str> = l.options.keys().filter(|k| !c.options.contains_key(*k) && !OPTIONS.contains(&k.as_str()) && *k != "networkId").map(String::as_str).collect();
            differ(&mut changes, "Other options", Some(lost.join(", ")), None);
            differ(&mut changes, "Color", l.color.clone(), c.color.clone());
            let project_name = |id: Option<&String>| id.map(|id| self.projects.iter().find(|p| &p.id == id).map(|p| p.name.clone()).or_else(|| project.as_ref().map(|p| p.1.clone())).unwrap_or_default());
            differ(&mut changes, "Project", project_name(l.project_id.as_ref()), project_name(c.project_id.as_ref()));
            differ(&mut changes, "Read-only", Some(yes(l.read_only)), Some(yes(c.read_only)));
            password_again = moved(l, &c);
            // who reaches it, and what it was opened to them for, is no longer the same
            access_off = password_again || l.project_id != c.project_id || (l.read_only && !c.read_only);
            action = if !changes.is_empty() || password_again {
                Action::Update
            } else if here != Some(s.access) {
                Action::Access
            } else {
                Action::Same
            };
            if l.kind != s.kind {
                action = Action::Blocked;
                notes = vec!["This computer has another kind of connection under the same id.".into()];
            }
        } else if let Some(d) = self.conns.iter().find(|l| l.kind == c.kind && address(l) == address(&c) && l.user.trim() == c.user && set(l.database.as_deref()) == c.database) {
            notes.push(format!("\"{}\" here looks like the same one: importing adds a second.", d.name));
        }
        let item = Item {
            id: s.id.clone(),
            name: c.name.clone(),
            kind: s.kind,
            address: address(&c),
            user: c.user.clone(),
            database: c.database.clone(),
            ssl_mode: c.ssl_mode.clone(),
            tunnel: tunnel_text(&c),
            network: network(&c),
            options: if local.is_none() { c.options.iter().filter(|(k, _)| OPTIONS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect::<BTreeMap<_, _>>().into_iter().collect() } else { vec![] },
            project,
            read_only: c.read_only,
            there: s.access,
            here,
            action,
            changes,
            access_off,
            password_again,
            notes,
        };
        (item, c)
    }
}

fn yes(b: bool) -> String {
    if b { "yes" } else { "no" }.into()
}

// ---------------------------------------------------------------- importing what the user ticked

/// What the user wants agents to get.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    Off,
    /// As on the other computer.
    There,
}

/// A ticked connection. No `access`: Off, or for one that stays what it was, as it is here.
#[derive(Debug, Clone, Deserialize)]
pub struct Pick {
    pub id: String,
    #[serde(default)]
    pub access: Option<Access>,
}

/// The shown connections that changed on this computer since: they aren't imported.
fn changed_since(here: &Here, shared: &Shared, shown: &[Item]) -> HashSet<String> {
    let same = |i: &Item| shared.connections.iter().find(|c| c.id == i.id).is_some_and(|c| here.item(c, &shared.projects).0 == *i);
    shown.iter().filter(|i| !same(i)).map(|i| i.id.clone()).collect()
}

/// Save one ticked connection. What that takes from it (the password, the AI access) goes by what is
/// on this computer now.
fn import(conns: &ConnectionStore, here: &Here, shared: &Shared, pick: &Pick) -> AppResult<()> {
    let s = shared.connections.iter().find(|c| c.id == pick.id).ok_or_else(|| AppError::msg("It wasn't in the list"))?;
    let (item, mut c) = here.item(s, &shared.projects);
    if matches!(item.action, Action::Same | Action::Blocked) {
        return Err(AppError::msg("There is nothing to import"));
    }
    let local = here.conns.iter().find(|l| l.id == c.id);
    // a project that wasn't ticked, or couldn't be saved: where it is now, else none
    if c.project_id.as_ref().is_some_and(|id| !here.projects.iter().any(|p| &p.id == id)) {
        c.project_id = local.and_then(|l| l.project_id.clone());
    }
    let access = match pick.access {
        Some(Access::There) => s.access,
        Some(Access::Off) => McpAccess::Off,
        None if item.access_off => McpAccess::Off,
        None => item.here.unwrap_or(McpAccess::Off),
    };
    c.mcp_access = Some(if c.read_only && access == McpAccess::Full { McpAccess::Read } else { access });
    // asked before a change on either computer: asked
    if s.confirm {
        c.mcp_confirm = Some(true);
    }
    if local.is_none() || item.password_again {
        // first: from here on nothing sends the old password to the new place
        for key in ["password", "ssh"] {
            crate::secrets::try_delete(&format!("{}:{key}", c.id)).map_err(|e| AppError::msg(format!("Nothing was imported: its saved password couldn't be removed ({e})")))?;
        }
    }
    conns.save(c).map(|_| ())
}

fn import_project(store: &ProjectStore, here: &Here, p: &SharedProject, shown: &ProjectItem) -> AppResult<()> {
    let item = here.project_item(p);
    if item != *shown {
        return Err(AppError::msg("It changed on this computer meanwhile. Look at the list again."));
    }
    match here.project(p) {
        // the agents a project is limited to and its code folders stay this computer's
        Some(l) => store.put(Project {
            name: if l.id == p.id { p.name.clone() } else { l.name.clone() },
            color: p.color.clone(),
            description: p.description.clone(),
            remotes: Some(p.remotes.clone()),
            ..l.clone()
        }),
        None => store.put(Project {
            id: p.id.clone(),
            name: p.name.clone(),
            color: p.color.clone(),
            description: p.description.clone(),
            remotes: Some(p.remotes.clone()),
            agents: Some(p.agents.clone()),
            ..Default::default()
        }),
    }
}

// ---------------------------------------------------------------- commands (the window's only)

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub token: String,
    pub computer: String,
    pub projects: Vec<ProjectItem>,
    pub connections: Vec<Item>,
    pub left_out: Vec<LeftOut>,
}

/// The last list the user asked for: what they were shown, and nothing else, can be imported.
static PULLED: Mutex<Option<(Instant, Shared, Preview)>> = Mutex::new(None);

fn network_name(id: &str) -> Option<String> {
    crate::network::profile(id).map(|p| p.name)
}

fn here(st: St) -> AppResult<Here<'static>> {
    Ok(Here { conns: st.store.load_all()?, projects: st.projects.list()?, network: &network_name })
}

/// What this computer shares (`remote/dispatch.rs`).
pub fn share_this_computer(st: St) -> AppResult<Shared> {
    let h = here(st)?;
    Ok(share(&h.conns, &h.projects, network_name))
}

fn preview(h: &Here, shared: &Shared, computer: String) -> Preview {
    Preview {
        token: uuid::Uuid::new_v4().to_string(),
        computer,
        projects: shared.projects.iter().map(|p| h.project_item(p)).collect(),
        connections: shared.connections.iter().map(|c| h.item(c, &shared.projects).0).collect(),
        left_out: shared.left_out.clone(),
    }
}

/// Ask a paired computer for its connections and projects (the user clicked). Nothing is saved.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn computers_connections_pull(state: St, id: String) -> AppResult<Preview> {
    *PULLED.lock() = None;
    let (computer, answer) = crate::computers::shared_connections(&id).await.map_err(AppError::msg)?;
    let shared = read(&answer);
    let p = preview(&here(state)?, &shared, computer);
    *PULLED.lock() = Some((Instant::now(), shared, p.clone()));
    Ok(p)
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Imported {
    pub connections: Vec<Done>,
    /// Projects that couldn't be saved.
    pub projects: Vec<Done>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Done {
    pub id: String,
    pub name: String,
    pub error: Option<String>,
    /// It logs in, and has no password here now.
    pub needs_password: bool,
}

/// Save what the user ticked in the list `token`.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn computers_connections_apply(state: St, token: String, projects: Vec<String>, connections: Vec<Pick>) -> AppResult<Imported> {
    let pulled = PULLED.lock().take_if(|(at, _, p)| p.token == token && at.elapsed() < TTL);
    let (_, shared, shown) = pulled.ok_or_else(|| AppError::msg("That list is too old. Ask the computer again."))?;
    let mut out = Imported::default();
    // before the projects are saved: those change what the connections look like
    let changed = changed_since(&here(state)?, &shared, &shown.connections);
    for item in shown.projects.iter().filter(|p| projects.contains(&p.id) && p.action != Action::Same) {
        let Some(p) = shared.projects.iter().find(|p| p.id == item.id) else { continue };
        if let Err(e) = here(state).and_then(|h| import_project(&state.projects, &h, p, item)) {
            out.projects.push(Done { id: item.id.clone(), name: item.name.clone(), error: Some(e.to_string()), needs_password: false });
        }
    }
    for pick in &connections {
        let Some(item) = shown.connections.iter().find(|c| c.id == pick.id) else { continue };
        if changed.contains(&item.id) {
            let error = Some("It changed on this computer meanwhile, so it wasn't imported. Ask the computer again.".into());
            out.connections.push(Done { id: item.id.clone(), name: item.name.clone(), error, needs_password: false });
            continue;
        }
        // an open session has the old settings, before and after
        crate::commands::connections::close_connection(state, item.id.clone()).await?;
        let error = here(state).and_then(|h| import(&state.store, &h, &shared, pick)).err().map(|e| e.to_string());
        crate::commands::connections::close_connection(state, item.id.clone()).await?;
        let logs_in = !matches!(item.kind, ConnectionKind::Kubernetes | ConnectionKind::Docker | ConnectionKind::Sqlite) || item.tunnel.is_some();
        let needs_password = error.is_none() && logs_in && (item.action == Action::New || item.password_again);
        out.connections.push(Done { id: item.id.clone(), name: item.name.clone(), error, needs_password });
    }
    // every window reloads; projects' git remotes may have changed what agents get where
    crate::events::emit("devcat://window-sync", json!({ "kind": "connections", "from": "computers" }));
    tokio::task::spawn_blocking(crate::mcp_sync::auto);
    Ok(out)
}

#[cfg(test)]
mod tests;
