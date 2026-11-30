//! Export: gather the stores, their secrets and the files they name into a sealed bundle.
use super::files::{self, Found};
use super::{bundle, Cats, ConnOut, Data, FileRole, FileUse, Manifest, NetOut, NoteImage, NoteOut, Stores, FORMAT};
use crate::error::{AppError, AppResult};
use crate::models::ConnectionKind;
use crate::network::NetKind;
use serde::Serialize;
use std::collections::BTreeMap;

/// Largest single file DevCat bundles.
pub const MAX_ONE_FILE: u64 = 200 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub connections: usize,
    pub projects: usize,
    pub bookmarks: usize,
    pub saved_queries: usize,
    pub network: usize,
    pub notes: usize,
    pub quick_commands: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanFile {
    pub key: String,
    pub name: String,
    pub role: FileRole,
    /// None: not on this computer (it'll be skipped).
    pub size: Option<u64>,
    pub used_by: Vec<String>,
    pub default_on: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportScan {
    pub counts: Counts,
    pub files: Vec<ScanFile>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    pub path: String,
    pub counts: Counts,
    pub files: usize,
    /// Files that were picked but couldn't be read or were too large.
    pub skipped: Vec<String>,
}

struct Collected {
    data: Data,
    found: Vec<Found>,
}

fn collect(s: &Stores, cats: Cats) -> AppResult<Collected> {
    let mut data = Data::default();
    let mut found = Vec::new();
    let home = s.home.as_deref();
    let mut uses_ssh = false;
    if cats.connections {
        for c in s.conns.load_all()? {
            let full = s.conns.get(&c.id)?;
            uses_ssh |= full.kind == ConnectionKind::Ssh || full.ssh.as_ref().is_some_and(|x| x.enabled);
            let files = files::of_connection(&full, home, &mut found);
            data.connections.push(ConnOut { config: full, files });
        }
        data.projects = s.projects.list()?;
        data.bookmarks = s.bookmarks.list()?;
        data.saved_queries = s.history.saved_list();
    }
    if cats.network {
        for p in s.net.load_all()? {
            let full = s.net.get(&p.id)?;
            let mut uses: Vec<FileUse> = Vec::new();
            if full.profile.kind == NetKind::Ssh {
                uses_ssh = true;
                let key = full.profile.ssh.as_ref().and_then(|x| x.key_path.clone()).unwrap_or_default();
                uses.extend(files::key_file(&key, &full.profile.name, &mut found));
            }
            data.network.push(NetOut { profile: full.profile, config_text: full.config_text, files: uses });
        }
    }
    if cats.notes {
        let root = crate::review::images::root(&s.data_dir);
        for n in s.notes.list()? {
            let mut images = Vec::new();
            for (written, path) in crate::review::images::refs(&root, &n.body) {
                let review = path.parent().and_then(|p| p.file_name()).map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
                let name = path.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
                let f = Found { key: files::key_of(&path), path, role: FileRole::NoteImage, used_by: "Notes".into(), default_on: true };
                images.push(NoteImage { written, review, name, key: f.key.clone() });
                found.push(f);
            }
            data.notes.push(NoteOut { note: n, images });
        }
    }
    if uses_ssh {
        let hs = files::home_ssh(home);
        data.home_ssh = hs.iter().map(|f| f.key.clone()).collect();
        found.extend(hs);
    }
    Ok(Collected { data, found })
}

fn counts(d: &Data) -> Counts {
    Counts {
        connections: d.connections.len(),
        projects: d.projects.len(),
        bookmarks: d.bookmarks.len(),
        saved_queries: d.saved_queries.len(),
        network: d.network.len(),
        notes: d.notes.len(),
        quick_commands: d.quick_commands.len(),
    }
}

/// The found files, once each, with everyone who uses them.
fn merged(found: &[Found]) -> Vec<(Found, Vec<String>)> {
    let mut out: Vec<(Found, Vec<String>)> = Vec::new();
    for f in found {
        match out.iter_mut().find(|(x, _)| x.key == f.key) {
            Some((_, by)) => {
                if !by.contains(&f.used_by) {
                    by.push(f.used_by.clone());
                }
            }
            None => out.push((f.clone(), vec![f.used_by.clone()])),
        }
    }
    out
}

pub fn scan(s: &Stores, cats: Cats) -> AppResult<ExportScan> {
    let c = collect(s, cats)?;
    let files = merged(&c.found)
        .into_iter()
        .map(|(f, used_by)| ScanFile {
            name: files::file_name_any(&f.key),
            size: std::fs::metadata(&f.path).ok().filter(|m| m.is_file()).map(|m| m.len()),
            key: f.key,
            role: f.role,
            used_by,
            default_on: f.default_on,
        })
        .collect();
    Ok(ExportScan { counts: counts(&c.data), files })
}

/// The sealed file, and what's in it.
pub fn build(s: &Stores, cats: Cats, chosen: &[String], quick_commands: Vec<serde_json::Value>, passphrase: &str) -> AppResult<(Vec<u8>, ExportResult)> {
    if passphrase.chars().count() < bundle::MIN_PASSPHRASE {
        return Err(AppError::msg(format!("The passphrase needs at least {} characters", bundle::MIN_PASSPHRASE)));
    }
    let mut c = collect(s, cats)?;
    if cats.quick_commands {
        c.data.quick_commands = quick_commands;
    }
    let mut entries: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut manifest_files = Vec::new();
    let mut skipped = Vec::new();
    let mut total = 0u64;
    for (f, _) in merged(&c.found).into_iter().filter(|(f, _)| chosen.contains(&f.key)) {
        let size = std::fs::metadata(&f.path).ok().filter(|m| m.is_file()).map(|m| m.len());
        match size {
            None => skipped.push(format!("{} (not found)", f.key)),
            Some(n) if n > MAX_ONE_FILE => skipped.push(format!("{} (larger than 200 MB)", f.key)),
            Some(n) if total + n > bundle::MAX_FILE / 2 => skipped.push(format!("{} (the file would get too large)", f.key)),
            Some(_) => match std::fs::read(&f.path) {
                Ok(bytes) => {
                    total += bytes.len() as u64;
                    let e = files::entry(&f, &bytes);
                    entries.entry(format!("files/{}", e.sha256)).or_insert(bytes);
                    manifest_files.push(e);
                }
                Err(err) => skipped.push(format!("{} ({err})", f.key)),
            },
        }
    }
    let manifest = Manifest {
        format: FORMAT,
        app_version: env!("CARGO_PKG_VERSION").into(),
        os: super::this_os().into(),
        created_at: chrono::Utc::now().to_rfc3339(),
        cats,
        files: manifest_files,
    };
    let n_files = manifest.files.len();
    entries.insert("manifest.json".into(), serde_json::to_vec_pretty(&manifest)?);
    entries.insert("data.json".into(), serde_json::to_vec(&c.data)?);
    let sealed = bundle::seal(passphrase, &bundle::zip(&entries)?)?;
    Ok((sealed, ExportResult { path: String::new(), counts: counts(&c.data), files: n_files, skipped }))
}
