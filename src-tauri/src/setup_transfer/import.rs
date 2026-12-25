//! Import: open a sealed bundle, say what it would change, then apply it as Merge or Replace.
//!
//! Items keep their ids (every reference between them stays valid), except a project that has the
//! same name as one here: it becomes that one. Files are placed first, settings are pointed at
//! them, then projects → network profiles → connections (sessions before their variants) →
//! bookmarks / saved queries → notes; under Replace what this computer has and the file doesn't
//! is deleted last (projects never: memory and ticket boards are filed under them).
use super::files::{self, sha256};
use super::{bundle, Bundle, Cats, ConnOut, Data, FileEntry, FileRole, FileUse, Manifest, Slot, Stores, FORMAT};
use crate::error::{AppError, AppResult};
use crate::models::{ConnectionKind, Project};
use crate::network::NetKind;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ImportMode {
    /// Keep this computer's other items; the file's replace those with the same id.
    Merge,
    /// Make this computer match the file (in the categories imported).
    Replace,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CatPreview {
    pub total: usize,
    pub new: usize,
    pub update: usize,
    /// What Replace would delete here.
    pub delete: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewFile {
    pub name: String,
    pub role: FileRole,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    pub token: String,
    pub os: String,
    pub app_version: String,
    pub created_at: String,
    /// The categories the file has.
    pub has: Cats,
    pub connections: CatPreview,
    pub projects: CatPreview,
    pub bookmarks: CatPreview,
    pub saved_queries: CatPreview,
    pub network: CatPreview,
    pub notes: CatPreview,
    pub quick_commands: Vec<serde_json::Value>,
    pub files: Vec<PreviewFile>,
    /// Project folders that aren't on this computer (left out).
    pub dropped_folders: Vec<String>,
    /// File items that look like one here with another id (both are kept).
    pub duplicates: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    pub connections: usize,
    pub projects: usize,
    pub bookmarks: usize,
    pub saved_queries: usize,
    pub network: usize,
    pub notes: usize,
    pub files: usize,
    pub deleted: usize,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub saved: Saved,
    /// Items that weren't imported, with why.
    pub skipped: Vec<String>,
    /// Things to do or check on this computer.
    pub warnings: Vec<String>,
    /// Passwords the system keychain didn't take (the settings were saved without them).
    pub keyring_failures: usize,
    /// The window keeps quick commands: the file's, when they're imported.
    pub quick_commands: Option<Vec<serde_json::Value>>,
    #[serde(skip)]
    pub deleted_network: Vec<String>,
}

/// Decrypt and check a bundle.
pub fn read(bytes: &[u8], passphrase: &str) -> AppResult<Bundle> {
    let plain = bundle::open(passphrase, bytes)?;
    let mut entries = bundle::unzip(&plain)?;
    let manifest: Manifest = serde_json::from_slice(entries.get("manifest.json").ok_or_else(|| AppError::msg(bundle::WRONG))?)?;
    if manifest.format > FORMAT {
        return Err(AppError::msg(format!("This file was made by a newer DevCat ({}): update DevCat to import it", manifest.app_version)));
    }
    let data: Data = serde_json::from_slice(entries.get("data.json").ok_or_else(|| AppError::msg(bundle::WRONG))?)?;
    let mut blobs = HashMap::new();
    for f in &manifest.files {
        if blobs.contains_key(&f.sha256) {
            continue;
        }
        let b = entries.remove(&format!("files/{}", f.sha256)).ok_or_else(|| AppError::msg(format!("The file is missing {}", f.name)))?;
        if sha256(&b) != f.sha256 {
            return Err(AppError::msg(format!("{} in the file is damaged", f.name)));
        }
        blobs.insert(f.sha256.clone(), b);
    }
    Ok(Bundle { manifest, data, blobs })
}

// ---------------------------------------------------------------------------------------------
// What the import would do

fn cat<T>(file: &[T], local: &[String], id: impl Fn(&T) -> &str) -> CatPreview {
    let ids: HashSet<&str> = file.iter().map(&id).collect();
    let update = local.iter().filter(|l| ids.contains(l.as_str())).count();
    CatPreview { total: file.len(), new: file.len() - update, update, delete: local.iter().filter(|l| !ids.contains(l.as_str())).count() }
}

/// The connection ids there will be after the import.
fn final_conn_ids(s: &Stores, b: &Bundle, mode: ImportMode, cats: Cats) -> AppResult<HashSet<String>> {
    let file: HashSet<String> = b.data.connections.iter().map(|c| c.config.id.clone()).collect();
    let local: HashSet<String> = s.conns.load_all()?.into_iter().map(|c| c.id).collect();
    Ok(match (cats.connections, mode) {
        (false, _) => local,
        (true, ImportMode::Replace) => file,
        (true, ImportMode::Merge) => file.union(&local).cloned().collect(),
    })
}

fn final_net_ids(s: &Stores, b: &Bundle, mode: ImportMode, cats: Cats) -> AppResult<HashSet<String>> {
    let file: HashSet<String> = b.data.network.iter().map(|n| n.profile.id.clone()).collect();
    let local: HashSet<String> = s.net.load_all()?.into_iter().map(|n| n.id).collect();
    Ok(match (cats.network, mode) {
        (false, _) => local,
        (true, ImportMode::Replace) => file,
        (true, ImportMode::Merge) => file.union(&local).cloned().collect(),
    })
}

/// Whether a project folder can stay on this computer: a local folder that's here, an SSH
/// session's folder whose session will be here, any other `ssh://` folder.
fn keep_folder(folder: &str, conns: &HashSet<String>) -> bool {
    if let Some(rest) = folder.strip_prefix(crate::claude::remote::SCHEME) {
        let host = rest.split('/').next().unwrap_or("");
        return host.strip_prefix(crate::claude::remote::SESSION_PREFIX).is_none_or(|id| conns.contains(id));
    }
    here(folder) && crate::db::ssh::expand_home(folder).is_dir()
}

pub fn preview(s: &Stores, b: &Bundle) -> AppResult<ImportPreview> {
    let d = &b.data;
    let local_conns = s.conns.load_all()?;
    let conn_ids = final_conn_ids(s, b, ImportMode::Merge, b.manifest.cats)?;
    let local_projects = s.projects.list()?;
    let mut dropped: Vec<String> = Vec::new();
    for p in &d.projects {
        for f in p.folders.iter().filter(|f| !keep_folder(f, &conn_ids)) {
            if !dropped.contains(f) {
                dropped.push(f.clone());
            }
        }
    }
    let mut duplicates = Vec::new();
    for c in &d.connections {
        let c = &c.config;
        if let Some(l) = local_conns.iter().find(|l| l.id != c.id && l.kind == c.kind && l.name == c.name && l.host == c.host) {
            duplicates.push(format!("Connection \"{}\" looks like \"{}\" here", c.name, l.name));
        }
    }
    let local_net = s.net.load_all()?;
    for n in &d.network {
        let n = &n.profile;
        if local_net.iter().any(|l| l.id != n.id && l.kind == n.kind && l.name == n.name) {
            duplicates.push(format!("Network profile \"{}\" is here with another id", n.name));
        }
    }
    // a project matching one here by name updates it
    let mut projects = cat(&d.projects, &local_projects.iter().map(|p| p.id.clone()).collect::<Vec<_>>(), |p| &p.id);
    let by_name = d.projects.iter().filter(|p| !local_projects.iter().any(|l| l.id == p.id) && local_projects.iter().any(|l| l.name.eq_ignore_ascii_case(&p.name))).count();
    projects.new -= by_name;
    projects.update += by_name;
    projects.delete = 0;
    Ok(ImportPreview {
        token: String::new(),
        os: b.manifest.os.clone(),
        app_version: b.manifest.app_version.clone(),
        created_at: b.manifest.created_at.clone(),
        has: b.manifest.cats,
        connections: cat(&d.connections, &local_conns.iter().map(|c| c.id.clone()).collect::<Vec<_>>(), |c| &c.config.id),
        projects,
        bookmarks: cat(&d.bookmarks, &s.bookmarks.list()?.into_iter().map(|x| x.id).collect::<Vec<_>>(), |x| &x.id),
        saved_queries: cat(&d.saved_queries, &s.history.saved_list().into_iter().map(|x| x.id).collect::<Vec<_>>(), |x| &x.id),
        network: cat(&d.network, &local_net.iter().map(|n| n.id.clone()).collect::<Vec<_>>(), |n| &n.profile.id),
        notes: cat(&d.notes, &s.notes.list()?.into_iter().map(|n| n.id).collect::<Vec<_>>(), |n| &n.note.id),
        quick_commands: d.quick_commands.clone(),
        files: b.manifest.files.iter().map(|f| PreviewFile { name: f.name.clone(), role: f.role, size: f.size }).collect(),
        dropped_folders: dropped,
        duplicates,
    })
}

/// The connections and profiles an import changes or deletes (to let go of them first).
pub struct Touched {
    pub connections: Vec<String>,
    pub network: Vec<String>,
}

pub fn touched(s: &Stores, b: &Bundle, mode: ImportMode, cats: Cats) -> AppResult<Touched> {
    let pick = |local: Vec<String>, file: HashSet<String>, on: bool| -> Vec<String> {
        if !on {
            return vec![];
        }
        local.into_iter().filter(|id| mode == ImportMode::Replace || file.contains(id)).collect()
    };
    Ok(Touched {
        connections: pick(s.conns.load_all()?.into_iter().map(|c| c.id).collect(), b.data.connections.iter().map(|c| c.config.id.clone()).collect(), cats.connections),
        network: pick(s.net.load_all()?.into_iter().map(|n| n.id).collect(), b.data.network.iter().map(|n| n.profile.id.clone()).collect(), cats.network),
    })
}

// ---------------------------------------------------------------------------------------------
// Applying it

struct Run<'a> {
    s: &'a Stores<'a>,
    b: &'a Bundle,
    mode: ImportMode,
    placed: HashMap<String, PathBuf>,
    out: ImportResult,
}

impl Run<'_> {
    fn entry(&self, key: &str) -> Option<&FileEntry> {
        self.b.manifest.files.iter().find(|f| f.key == key)
    }

    /// Where the bundled file `key` is on this computer, placing it the first time.
    fn file(&mut self, key: &str) -> Option<PathBuf> {
        if let Some(p) = self.placed.get(key) {
            return Some(p.clone());
        }
        let e = self.entry(key)?.clone();
        let bytes = self.b.blobs.get(&e.sha256)?;
        let res = if e.role == FileRole::Kubeconfig && !e.inner.is_empty() {
            let mut map = Vec::new();
            for r in &e.inner {
                // (the certificates and keys it names: a kubeconfig here could name itself, forever)
                if self.entry(&r.key).is_none_or(|i| i.role == FileRole::Kubeconfig) {
                    continue;
                }
                if let Some(p) = self.file(&r.key) {
                    map.push((r.value.clone(), p.display().to_string()));
                }
            }
            let text = String::from_utf8_lossy(bytes);
            let new = files::rewrite_kubeconfig(&text, &map);
            files::place(self.s, &e, new.as_bytes(), new.as_bytes() == bytes.as_slice())
        } else {
            files::place(self.s, &e, bytes, true)
        };
        match res {
            Ok(p) => {
                self.out.saved.files += 1;
                if e.role == FileRole::Kubeconfig {
                    self.kube_tools(&e.name, &p);
                }
                self.placed.insert(key.to_string(), p.clone());
                Some(p)
            }
            Err(err) => {
                self.out.skipped.push(format!("File {}: {err}", e.name));
                None
            }
        }
    }

    /// Say which `exec` login programs a kubeconfig needs that this computer doesn't have.
    fn kube_tools(&mut self, name: &str, path: &Path) {
        let Ok(text) = std::fs::read_to_string(path) else { return };
        for cmd in files::kube_exec_commands(&text) {
            if !on_path(&cmd) {
                self.out.warnings.push(format!("Kubeconfig {name} logs in with `{cmd}`, which isn't installed here: install it (and sign in) on this computer"));
            }
        }
    }

    /// A setting's new value: each part's placed files, or the part as written when its files
    /// weren't bundled.
    fn rewrite(&mut self, u: &FileUse, item: &str) -> String {
        let mut vals: Vec<String> = Vec::new();
        for part in &u.parts {
            let placed: Vec<PathBuf> = part.files.iter().filter_map(|k| self.file(k)).collect();
            if !part.files.is_empty() && placed.len() == part.files.len() {
                vals.extend(placed.iter().map(|p| p.display().to_string()));
            } else {
                if !here(&part.written) {
                    self.out.warnings.push(format!("{item}: {} isn't on this computer", part.written));
                }
                vals.push(part.written.clone());
            }
        }
        match u.slot {
            Slot::Kubeconfig => std::env::join_paths(vals.iter()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|_| vals.join(if cfg!(windows) { ";" } else { ":" })),
            Slot::DriverJars => vals.join("\n"),
            _ => vals.into_iter().next().unwrap_or_default(),
        }
    }

    fn secret(&mut self, key: &str, value: Option<String>, set: impl Fn(&str, &str) -> AppResult<()>) {
        match value {
            Some(v) if !v.is_empty() => {
                if set(key, &v).is_err() {
                    self.out.keyring_failures += 1;
                }
            }
            _ if self.mode == ImportMode::Replace => {
                let _ = set(key, "");
            }
            _ => {}
        }
    }

    /// `~/.ssh/config` and default keys: into `~/.ssh` when this computer has no file of that name.
    fn home_ssh(&mut self) -> AppResult<()> {
        let Some(home) = self.s.home.clone() else { return Ok(()) };
        let dir = home.join(".ssh");
        for key in self.b.data.home_ssh.clone() {
            let Some(e) = self.entry(&key).cloned() else { continue };
            if !files::is_home_ssh(&e.name, e.role) {
                self.out.skipped.push(format!("{:?}: not a file DevCat puts in ~/.ssh", e.name));
                continue;
            }
            let Some(bytes) = self.b.blobs.get(&e.sha256) else { continue };
            let bytes = files::normalized(e.role, bytes);
            let target = dir.join(&e.name);
            if e.role == FileRole::SshConfig {
                self.ssh_config_warnings(&bytes);
            }
            if !target.exists() {
                if !dir.exists() {
                    std::fs::create_dir_all(&dir)?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
                    }
                }
                match files::write(&target, e.role, &bytes) {
                    Ok(()) => {
                        self.out.saved.files += 1;
                        self.placed.insert(key, target);
                    }
                    Err(err) => self.out.skipped.push(format!("~/.ssh/{}: {err}", e.name)),
                }
            } else if std::fs::read(&target).is_ok_and(|b| b == bytes) {
                self.placed.insert(key, target);
            } else if let Some(p) = self.file(&key) {
                self.out.warnings.push(format!("~/.ssh/{} is already on this computer and differs, so it was left alone: the other computer's copy is at {}", e.name, p.display()));
            }
        }
        Ok(())
    }

    fn ssh_config_warnings(&mut self, bytes: &[u8]) {
        if cfg!(windows) {
            return;
        }
        let text = String::from_utf8_lossy(bytes);
        let lines: Vec<String> = text
            .lines()
            .enumerate()
            .filter(|(_, l)| l.split_whitespace().any(|w| files::is_windows_path(w.trim_matches('"'))) || l.contains("%USERPROFILE%") || l.to_ascii_lowercase().contains(".exe"))
            .map(|(i, _)| (i + 1).to_string())
            .collect();
        if !lines.is_empty() {
            self.out.warnings.push(format!("~/.ssh/config has Windows paths or programs on line {}: change them for this computer", lines.join(", ")));
        }
    }
}

/// Whether a path written in a setting is on this computer.
fn here(written: &str) -> bool {
    if files::is_windows_path(written) && !cfg!(windows) {
        return false;
    }
    crate::db::ssh::expand_home(written).exists()
}

/// Whether `cmd` (a program name or path) can be run here.
fn on_path(cmd: &str) -> bool {
    if cmd.contains(['/', '\\']) {
        return here(cmd);
    }
    let exts: &[&str] = if cfg!(windows) { &["", ".exe", ".cmd", ".bat"] } else { &[""] };
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|d| exts.iter().any(|x| d.join(format!("{cmd}{x}")).is_file())))
}

/// `.ovpn` lines only OpenVPN on Windows understands.
fn windows_only_ovpn(text: &str) -> Vec<String> {
    const WIN: [&str; 7] = ["block-outside-dns", "ip-win32", "route-method", "register-dns", "dhcp-release", "tap-sleep", "windows-driver"];
    let mut v: Vec<String> = text
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|w| WIN.contains(w))
        .map(String::from)
        .collect();
    v.dedup();
    v
}

pub fn apply(s: &Stores, b: &Bundle, mode: ImportMode, cats: Cats) -> AppResult<ImportResult> {
    let cats = Cats {
        connections: cats.connections && b.manifest.cats.connections,
        network: cats.network && b.manifest.cats.network,
        notes: cats.notes && b.manifest.cats.notes,
        quick_commands: cats.quick_commands && b.manifest.cats.quick_commands,
    };
    let mut r = Run { s, b, mode, placed: HashMap::new(), out: ImportResult::default() };
    let d = &b.data;
    let conn_ids = final_conn_ids(s, b, mode, cats)?;
    let net_ids = final_net_ids(s, b, mode, cats)?;
    let from_windows = b.manifest.os == "windows";

    if cats.connections || cats.network {
        r.home_ssh()?;
    }

    // Projects: same id, else same name, else new (only with Connections).
    let local_projects = s.projects.list()?;
    let mut project_of: HashMap<String, Option<String>> = HashMap::new();
    for p in &d.projects {
        let target = if local_projects.iter().any(|l| l.id == p.id) {
            Some(p.id.clone())
        } else if let Some(l) = local_projects.iter().find(|l| l.name.eq_ignore_ascii_case(&p.name)) {
            Some(l.id.clone())
        } else if cats.connections {
            Some(p.id.clone())
        } else {
            None
        };
        project_of.insert(p.id.clone(), target);
    }
    let local_project_ids: HashSet<String> = local_projects.iter().map(|p| p.id.clone()).collect();
    let project = |pid: &Option<String>| -> Option<String> {
        let pid = pid.as_ref()?;
        match project_of.get(pid) {
            Some(t) => t.clone(),
            None => local_project_ids.contains(pid).then(|| pid.clone()),
        }
    };
    if cats.connections {
        for p in &d.projects {
            let Some(target) = project_of.get(&p.id).cloned().flatten() else { continue };
            let local = local_projects.iter().find(|l| l.id == target);
            let mut folders: Vec<String> = local.map(|l| l.folders.clone()).unwrap_or_default();
            for f in p.folders.iter().filter(|f| keep_folder(f, &conn_ids)) {
                if !folders.contains(f) {
                    folders.push(f.clone());
                }
            }
            let name = local.map_or(p.name.clone(), |l| if l.id == p.id { p.name.clone() } else { l.name.clone() });
            let put = Project { id: target, name, color: p.color.clone(), description: p.description.clone(), order: p.order, folders, mcp_writes: p.mcp_writes, remotes: p.remotes.clone(), agents: p.agents.clone(), closed: false };
            match s.projects.put(put) {
                Ok(()) => r.out.saved.projects += 1,
                Err(e) => r.out.skipped.push(format!("Project \"{}\": {e}", p.name)),
            }
        }
    }

    // Network profiles (before connections: a connection names its VPN).
    if cats.network {
        for n in &d.network {
            let mut p = n.profile.clone();
            let name = p.name.clone();
            p.auto_connect = false;
            p.project_id = project(&p.project_id);
            for u in &n.files {
                if u.slot == Slot::SshKey {
                    let v = r.rewrite(u, &name);
                    if let Some(ssh) = p.ssh.as_mut() {
                        ssh.key_path = Some(v);
                    }
                }
            }
            if p.kind == NetKind::K8s {
                let conn = p.options.get("k8sConnId").cloned().unwrap_or_default();
                if !conn.is_empty() && !conn_ids.contains(&conn) {
                    r.out.warnings.push(format!("Network profile \"{name}\": its Kubernetes connection isn't on this computer; pick one in the profile"));
                }
            }
            if p.kind == NetKind::Openvpn && !cfg!(windows) {
                let win = windows_only_ovpn(n.config_text.as_deref().unwrap_or(""));
                if !win.is_empty() {
                    r.out.warnings.push(format!("VPN \"{name}\" uses Windows-only OpenVPN options ({}); OpenVPN here may ignore or refuse them", win.join(", ")));
                }
            }
            let vpn_pw = p.vpn_password.take();
            let ssh_pw = p.ssh.as_mut().and_then(|x| x.password.take());
            match s.net.save(p, n.config_text.clone()) {
                Ok(saved) => {
                    r.out.saved.network += 1;
                    let id = saved.id.clone();
                    r.secret(&id, vpn_pw, |id, v| s.net.set_secret(id, false, v));
                    r.secret(&id, ssh_pw, |id, v| s.net.set_secret(id, true, v));
                }
                Err(e) => r.out.skipped.push(format!("Network profile \"{name}\": {e}")),
            }
        }
    }

    // Connections: SSH sessions before their variants.
    if cats.connections {
        let mut list: Vec<&ConnOut> = d.connections.iter().collect();
        list.sort_by_key(|c| c.config.options.contains_key(crate::claude::remote::PARENT));
        for c in list {
            let mut cfg = c.config.clone();
            let name = cfg.name.clone();
            if let Some(parent) = cfg.options.get(crate::claude::remote::PARENT) {
                if !conn_ids.contains(parent) {
                    r.out.skipped.push(format!("Connection \"{name}\": the session it's a variant of isn't in the file or on this computer"));
                    continue;
                }
            }
            cfg.project_id = project(&cfg.project_id);
            for u in &c.files {
                let v = r.rewrite(u, &name);
                match u.slot {
                    Slot::SshKey => {
                        if let Some(ssh) = cfg.ssh.as_mut() {
                            ssh.key_path = Some(v);
                        }
                    }
                    Slot::SessionKey => {
                        cfg.options.insert("keyPath".into(), v);
                    }
                    Slot::DriverJars => {
                        cfg.options.insert("driverJars".into(), v);
                    }
                    Slot::Kubeconfig | Slot::Sqlite => cfg.file_path = Some(v),
                }
            }
            if let Some(net) = cfg.options.get("networkId").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
                if !net_ids.contains(&net) {
                    cfg.options.remove("networkId");
                    r.out.warnings.push(format!("Connection \"{name}\": its VPN / tunnel isn't on this computer, so it now connects without one"));
                }
            }
            if cfg.kind == ConnectionKind::Docker {
                let h = cfg.host.trim().to_ascii_lowercase();
                if (!cfg!(windows) && h.starts_with("npipe:")) || (cfg!(windows) && h.starts_with("unix:")) {
                    cfg.host.clear();
                    r.out.warnings.push(format!("Connection \"{name}\": its Docker address was for the other computer's system, so it now uses this computer's default"));
                }
            }
            if let Some(java) = cfg.options.get("javaPath").map(|s| s.trim().to_string()).filter(|s| s.contains(['/', '\\'])) {
                if !here(&java) {
                    cfg.options.remove("javaPath");
                    r.out.warnings.push(format!("Connection \"{name}\": Java {java} isn't on this computer, so DevCat finds Java itself"));
                }
            }
            if cfg.kind == ConnectionKind::Ssh && !cfg.options.contains_key(crate::claude::remote::PARENT) && cfg.password.is_none() && cfg.options.get("keyPath").is_none_or(|k| k.trim().is_empty()) && from_windows {
                r.out.warnings.push(format!("SSH session \"{name}\" logs in with ssh-agent, Pageant or ~/.ssh/config keys: make sure those keys are on this computer"));
            }
            if cfg.kind == ConnectionKind::Jdbc {
                cfg.options.remove("jarHashes");
                let mut pinned = cfg.clone();
                match crate::db::jdbc::pin_jars(&mut pinned) {
                    Ok(()) => cfg = pinned,
                    Err(e) => r.out.warnings.push(format!("Connection \"{name}\": {e}. Open it and save it again once the jars are in place")),
                }
            }
            let pw = cfg.password.take();
            let ssh_pw = cfg.ssh.as_mut().and_then(|x| x.password.take());
            match s.conns.save(cfg) {
                Ok(saved) => {
                    r.out.saved.connections += 1;
                    r.secret(&format!("{}:password", saved.id), pw, crate::secrets::set);
                    r.secret(&format!("{}:ssh", saved.id), ssh_pw, crate::secrets::set);
                }
                Err(e) => r.out.skipped.push(format!("Connection \"{name}\": {e}")),
            }
        }
        for bm in &d.bookmarks {
            if !conn_ids.contains(&bm.connection_id) {
                continue;
            }
            match s.bookmarks.put(bm.clone()) {
                Ok(()) => r.out.saved.bookmarks += 1,
                Err(e) => r.out.skipped.push(format!("Bookmark \"{}\": {e}", bm.label)),
            }
        }
        for q in &d.saved_queries {
            let mut q = q.clone();
            if q.connection_id.as_ref().is_some_and(|c| !conn_ids.contains(c)) {
                q.connection_id = None;
            }
            match s.history.saved_put(q.clone()) {
                Ok(()) => r.out.saved.saved_queries += 1,
                Err(e) => r.out.skipped.push(format!("Saved query \"{}\": {e}", q.name)),
            }
        }
    }

    if cats.notes {
        let local: HashMap<String, i64> = s.notes.list()?.into_iter().map(|n| (n.id, n.updated_at)).collect();
        let root = crate::review::images::root(&s.data_dir);
        for n in &d.notes {
            let mut note = n.note.clone();
            if mode == ImportMode::Merge && local.get(&note.id).is_some_and(|t| *t > note.updated_at) {
                continue; // edited here since: this computer's is newer
            }
            note.project_id = project(&note.project_id);
            for img in &n.images {
                let Some(e) = r.entry(&img.key).cloned() else { continue };
                let Some(bytes) = b.blobs.get(&e.sha256) else { continue };
                let Ok(target) = crate::review::images::path(&root, &img.review, &img.name) else { continue };
                if let Some(dir) = target.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                if crate::network::store::write_private(&target, bytes).is_ok() {
                    r.out.saved.files += 1;
                    note.body = note.body.replace(&img.written, &target.display().to_string());
                }
            }
            match s.notes.put(note) {
                Ok(()) => r.out.saved.notes += 1,
                Err(e) => r.out.skipped.push(format!("Note: {e}")),
            }
        }
    }

    if mode == ImportMode::Replace {
        if cats.connections {
            let keep: HashSet<&str> = d.connections.iter().map(|c| c.config.id.as_str()).collect();
            for c in s.conns.load_all()?.into_iter().filter(|c| !keep.contains(c.id.as_str())) {
                s.conns.delete(&c.id)?;
                let _ = s.bookmarks.remove_for_connection(&c.id);
                r.out.saved.deleted += 1;
            }
            let keep: HashSet<&str> = d.bookmarks.iter().map(|x| x.id.as_str()).collect();
            for x in s.bookmarks.list()?.into_iter().filter(|x| !keep.contains(x.id.as_str())) {
                s.bookmarks.remove(&x.id)?;
                r.out.saved.deleted += 1;
            }
            let keep: HashSet<&str> = d.saved_queries.iter().map(|x| x.id.as_str()).collect();
            for x in s.history.saved_list().into_iter().filter(|x| !keep.contains(x.id.as_str())) {
                s.history.saved_delete(&x.id)?;
                r.out.saved.deleted += 1;
            }
        }
        if cats.network {
            let keep: HashSet<&str> = d.network.iter().map(|n| n.profile.id.as_str()).collect();
            for n in s.net.load_all()?.into_iter().filter(|n| !keep.contains(n.id.as_str())) {
                s.net.delete(&n.id)?;
                r.out.deleted_network.push(n.id);
                r.out.saved.deleted += 1;
            }
        }
        if cats.notes {
            let keep: HashSet<&str> = d.notes.iter().map(|n| n.note.id.as_str()).collect();
            for n in s.notes.list()?.into_iter().filter(|n| !keep.contains(n.id.as_str())) {
                s.notes.delete(&n.id)?;
                r.out.saved.deleted += 1;
            }
        }
    }

    if cats.quick_commands {
        r.out.quick_commands = Some(d.quick_commands.clone());
    }
    if r.out.keyring_failures > 0 {
        r.out.warnings.insert(
            0,
            format!(
                "{} passwords couldn't be saved: the system keyring isn't available or is locked. Unlock it (on Linux: GNOME Keyring or KWallet) and import again with Merge",
                r.out.keyring_failures
            ),
        );
    }
    Ok(r.out)
}
