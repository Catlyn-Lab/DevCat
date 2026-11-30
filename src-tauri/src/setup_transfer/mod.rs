//! Move DevCat's setup to another computer: everything in the Connections tab (connections with
//! their passwords, projects, bookmarks, saved queries), network profiles (VPNs, tunnels) with
//! their configs and passwords, notes, quick commands, and copies of the files those settings
//! point at (SSH keys, kubeconfigs, JDBC driver jars, …), in one passphrase-encrypted `.devcat`
//! file (`bundle.rs`). Design: `docs/superpowers/specs/2026-11-30-settings-transfer-design.md`.
//!
//! Desktop only, and the user's own act in the window: these commands stay out of the phone
//! dispatcher, `devcat mcp` and the agents' tools (the file holds every password).
mod bundle;
mod export;
mod files;
mod import;
#[cfg(test)]
mod tests;

use crate::error::{AppError, AppResult};
use crate::history::SavedQuery;
use crate::models::{Bookmark, ConnectionConfig, Project};
use crate::network::{NetProfile, store::NetStore};
use crate::notes::Note;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

pub const FORMAT: u32 = 1;

/// What to move (each can be left out at export and at import).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Cats {
    /// Connections, projects, bookmarks, saved queries.
    pub connections: bool,
    /// VPNs and tunnels.
    pub network: bool,
    pub notes: bool,
    pub quick_commands: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FileRole {
    SshKey,
    SshPub,
    SshConfig,
    Kubeconfig,
    /// A certificate / key / token file a kubeconfig names.
    KubeFile,
    DriverJar,
    Sqlite,
    NoteImage,
}

/// A file in the bundle (`files/<sha256>`), keyed by the path it had on the exporting computer.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    /// The path on the exporting computer, as that computer wrote it.
    pub key: String,
    /// Its file name (worked out on the exporting computer, whatever its separators).
    pub name: String,
    pub sha256: String,
    pub size: u64,
    pub role: FileRole,
    /// Kubeconfig: the file paths written inside it, each with the key of the bundled file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inner: Vec<InnerRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InnerRef {
    /// The value as written in the kubeconfig.
    pub value: String,
    pub key: String,
}

/// Which setting of an item names files.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Slot {
    /// `ssh.keyPath` (a connection's SSH tunnel, a tunnel profile's server).
    SshKey,
    /// An SSH session's `options.keyPath`.
    SessionKey,
    /// A Kubernetes connection's `filePath` (several, like `KUBECONFIG`; empty = the default).
    Kubeconfig,
    /// A SQLite connection's `filePath`.
    Sqlite,
    /// A JDBC connection's `options.driverJars`.
    DriverJars,
}

/// The files one setting names: each part as written (a jar folder is one part with many files).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileUse {
    pub slot: Slot,
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    pub written: String,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnOut {
    /// With its passwords.
    pub config: ConnectionConfig,
    #[serde(default)]
    pub files: Vec<FileUse>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetOut {
    /// With its passwords.
    pub profile: NetProfile,
    pub config_text: Option<String>,
    #[serde(default)]
    pub files: Vec<FileUse>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteOut {
    pub note: Note,
    /// Review images the note names: the text as written, and the bundled file's key.
    #[serde(default)]
    pub images: Vec<NoteImage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteImage {
    pub written: String,
    pub review: String,
    pub name: String,
    pub key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub format: u32,
    pub app_version: String,
    /// "windows" | "macos" | "linux"
    pub os: String,
    pub created_at: String,
    pub cats: Cats,
    pub files: Vec<FileEntry>,
}

/// Everything in a bundle but the file bytes.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Data {
    pub connections: Vec<ConnOut>,
    pub projects: Vec<Project>,
    pub bookmarks: Vec<Bookmark>,
    pub saved_queries: Vec<SavedQuery>,
    pub network: Vec<NetOut>,
    pub notes: Vec<NoteOut>,
    /// As the window keeps them (`quickCommands.ts`).
    pub quick_commands: Vec<serde_json::Value>,
    /// `~/.ssh/config` and the default identities, by key.
    pub home_ssh: Vec<String>,
}

pub struct Bundle {
    pub manifest: Manifest,
    pub data: Data,
    /// sha256 → bytes
    pub blobs: HashMap<String, Vec<u8>>,
}

/// The stores an export reads and an import writes (the app's, or a test's).
pub struct Stores<'a> {
    pub conns: &'a crate::store::ConnectionStore,
    pub projects: &'a crate::projects::ProjectStore,
    pub bookmarks: &'a crate::bookmarks::BookmarkStore,
    pub history: &'a crate::history::HistoryStore,
    pub notes: &'a crate::notes::NoteStore,
    pub net: &'a NetStore,
    pub data_dir: PathBuf,
    /// The user's home (`~/.ssh`, `~/.kube`); None when there's none.
    pub home: Option<PathBuf>,
}

pub fn this_os() -> &'static str {
    if cfg!(windows) { "windows" } else if cfg!(target_os = "macos") { "macos" } else { "linux" }
}

static DATA_DIR: once_cell::sync::OnceCell<PathBuf> = once_cell::sync::OnceCell::new();

/// Called once from `lib.rs`.
pub fn init(data_dir: PathBuf) {
    let _ = DATA_DIR.set(data_dir);
}

fn with_stores<R>(f: impl FnOnce(&Stores) -> AppResult<R>) -> AppResult<R> {
    let st = crate::state::St::get();
    let data_dir = DATA_DIR.get().cloned().ok_or_else(|| AppError::msg("DevCat isn't ready yet"))?;
    let s = Stores {
        conns: &st.store,
        projects: &st.projects,
        bookmarks: &st.bookmarks,
        history: &st.history,
        notes: &st.notes,
        net: crate::network::net_store()?,
        data_dir,
        home: dirs::home_dir(),
    };
    f(&s)
}

// ---------------------------------------------------------------------------------------------
// Opened files waiting for the user to pick Merge / Replace

struct Pending {
    at: Instant,
    bundle: Bundle,
}

static PENDING: LazyLock<Mutex<HashMap<String, Pending>>> = LazyLock::new(Default::default);
const PENDING_FOR: Duration = Duration::from_secs(600);

fn keep_pending(bundle: Bundle) -> String {
    let mut p = PENDING.lock();
    p.retain(|_, v| v.at.elapsed() < PENDING_FOR);
    let token = uuid::Uuid::new_v4().to_string();
    p.insert(token.clone(), Pending { at: Instant::now(), bundle });
    token
}

// ---------------------------------------------------------------------------------------------
// Commands (desktop window only)

pub use export::{ExportResult, ExportScan};
pub use import::{ImportMode, ImportPreview, ImportResult};

/// What an export would hold: counts and the files the settings name (no secrets).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn setup_export_scan(cats: Cats) -> AppResult<ExportScan> {
    tokio::task::spawn_blocking(move || with_stores(|s| export::scan(s, cats))).await.map_err(|e| AppError::msg(e.to_string()))?
}

/// Write the encrypted setup file to `path`. `files`: the keys of the files to bundle (from the
/// scan); `quick_commands`: the window's list.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn setup_export(path: String, passphrase: String, cats: Cats, files: Vec<String>, quick_commands: Vec<serde_json::Value>) -> AppResult<ExportResult> {
    tokio::task::spawn_blocking(move || {
        with_stores(|s| {
            let (bytes, result) = export::build(s, cats, &files, quick_commands, &passphrase)?;
            let path = PathBuf::from(&path);
            crate::network::store::write_private(&path, &bytes)?;
            Ok(ExportResult { path: path.display().to_string(), ..result })
        })
    })
    .await
    .map_err(|e| AppError::msg(e.to_string()))?
}

/// Decrypt a setup file and say what importing it would do.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn setup_import_open(path: String, passphrase: String) -> AppResult<ImportPreview> {
    tokio::task::spawn_blocking(move || {
        let p = Path::new(&path);
        if std::fs::metadata(p)?.len() > bundle::MAX_FILE {
            return Err(AppError::msg("The file is larger than 512 MB"));
        }
        let bundle = import::read(&std::fs::read(p)?, &passphrase)?;
        with_stores(|s| {
            let mut preview = import::preview(s, &bundle)?;
            preview.token = keep_pending(bundle);
            Ok(preview)
        })
    })
    .await
    .map_err(|e| AppError::msg(e.to_string()))?
}

/// Forget an opened file without importing it.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn setup_import_cancel(token: String) -> AppResult<()> {
    PENDING.lock().remove(&token);
    Ok(())
}

/// Import an opened file. Returns what happened, and the quick commands for the window to keep.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn setup_import_apply(token: String, mode: ImportMode, cats: Cats) -> AppResult<ImportResult> {
    let Pending { bundle, .. } = PENDING.lock().remove(&token).ok_or_else(|| AppError::msg("The opened file expired; open it again"))?;
    let touched = with_stores(|s| import::touched(s, &bundle, mode, cats))?;
    // Let go of what the import changes: open sessions get the new settings on next use, and a
    // VPN isn't replaced while it runs.
    let st = crate::state::St::get();
    for id in &touched.connections {
        let removed = st.sessions.write().await.remove(id);
        if let Some(d) = removed {
            d.close().await;
        }
        st.close_read_only(id).await;
        crate::commands::connections::drop_infra_clients(id).await;
        crate::claude::remote::forget_session(id).await;
    }
    for id in &touched.network {
        crate::network::release(id).await;
    }
    let result = tokio::task::spawn_blocking(move || with_stores(|s| import::apply(s, &bundle, mode, cats)))
        .await
        .map_err(|e| AppError::msg(e.to_string()))??;
    for id in &result.deleted_network {
        crate::network::forget(id);
    }
    crate::network::profiles_changed();
    Ok(result)
}
