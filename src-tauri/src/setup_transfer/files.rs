//! The files settings point at: found on the exporting computer, placed on the importing one.
//!
//! Paths are resolved where they were written (`~`, `KUBECONFIG`, jar folders, relative paths in a
//! kubeconfig): the importing computer only ever sees each setting's parts and the files bundled
//! for them, so a Windows path never has to be understood on Linux, beyond its file name.
use super::{FileEntry, FileRole, FileUse, InnerRef, Part, Slot, Stores};
use crate::error::AppResult;
use crate::models::{ConnectionConfig, ConnectionKind, SshConfig};
use sha2::Digest;
use std::path::{Path, PathBuf};

/// One file a setting names, on the exporting computer.
#[derive(Debug, Clone)]
pub struct Found {
    pub key: String,
    pub path: PathBuf,
    pub role: FileRole,
    /// Who uses it (for the export dialog).
    pub used_by: String,
    /// Bundled unless the user unticks it (SQLite databases start unticked).
    pub default_on: bool,
}

/// The last part of a path written on any OS.
pub fn file_name_any(p: &str) -> String {
    p.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or("file").to_string()
}

/// A file name that's safe on every OS.
fn safe_name(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    let s = s.trim_matches([' ', '.']).to_string();
    if s.is_empty() { "file".into() } else { s }
}

pub fn key_of(p: &Path) -> String {
    p.display().to_string()
}

fn expand(p: &str) -> PathBuf {
    crate::db::ssh::expand_home(p.trim())
}

fn found(path: PathBuf, role: FileRole, used_by: &str) -> Found {
    Found { key: key_of(&path), path, role, used_by: used_by.into(), default_on: role != FileRole::Sqlite }
}

fn single(slot: Slot, written: &str, role: FileRole, used_by: &str, out: &mut Vec<Found>) -> Option<FileUse> {
    let written = written.trim();
    if written.is_empty() || written.starts_with(crate::claude::remote::SCHEME) {
        return None;
    }
    let f = found(expand(written), role, used_by);
    let key = f.key.clone();
    out.push(f);
    // a key's public half goes along (some tools look for it next to the key)
    if role == FileRole::SshKey {
        let pubk = PathBuf::from(format!("{}.pub", out.last().unwrap().path.display()));
        if pubk.is_file() {
            out.push(found(pubk, FileRole::SshPub, used_by));
        }
    }
    Some(FileUse { slot, parts: vec![Part { written: written.into(), files: vec![key] }] })
}

/// A tunnel profile's SSH key.
pub fn key_file(written: &str, used_by: &str, out: &mut Vec<Found>) -> Option<FileUse> {
    single(Slot::SshKey, written, FileRole::SshKey, used_by, out)
}

fn ssh_key(ssh: Option<&SshConfig>, used_by: &str, out: &mut Vec<Found>) -> Option<FileUse> {
    let s = ssh.filter(|s| s.enabled || !s.host.is_empty())?;
    single(Slot::SshKey, s.key_path.as_deref().unwrap_or(""), FileRole::SshKey, used_by, out)
}

/// The kubeconfig files a connection's `filePath` names: a `KUBECONFIG`-style list, or (empty)
/// what kubectl would use.
fn kubeconfigs(file_path: &str, home: Option<&Path>) -> Vec<PathBuf> {
    let list = if file_path.trim().is_empty() { std::env::var("KUBECONFIG").unwrap_or_default() } else { file_path.to_string() };
    let paths: Vec<PathBuf> = std::env::split_paths(&list).filter(|p| !p.as_os_str().is_empty()).map(|p| expand(&p.to_string_lossy())).collect();
    if paths.is_empty() && file_path.trim().is_empty() {
        return home.map(|h| vec![h.join(".kube").join("config")]).unwrap_or_default();
    }
    paths
}

/// Files a kubeconfig names (certificates, keys, token files), resolved like kubectl does
/// (relative to the kubeconfig's folder).
pub fn kube_inner(kubeconfig: &Path) -> Vec<(String, PathBuf)> {
    let Ok(text) = std::fs::read_to_string(kubeconfig) else { return vec![] };
    let Ok(kc) = kube::config::Kubeconfig::from_yaml(&text) else { return vec![] };
    let dir = kubeconfig.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut vals: Vec<String> = Vec::new();
    for c in kc.clusters.iter().filter_map(|c| c.cluster.as_ref()) {
        vals.extend(c.certificate_authority.clone());
    }
    for a in kc.auth_infos.iter().filter_map(|a| a.auth_info.as_ref()) {
        vals.extend(a.client_certificate.clone());
        vals.extend(a.client_key.clone());
        vals.extend(a.token_file.clone());
    }
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    for v in vals {
        let v = v.trim().to_string();
        if v.is_empty() || out.iter().any(|(x, _)| *x == v) {
            continue;
        }
        let p = expand(&v);
        let p = if p.is_absolute() { p } else { dir.join(p) };
        out.push((v, p));
    }
    out
}

/// The files `c` names, and which of its settings name them.
pub fn of_connection(c: &ConnectionConfig, home: Option<&Path>, out: &mut Vec<Found>) -> Vec<FileUse> {
    let name = &c.name;
    let mut uses = Vec::new();
    uses.extend(ssh_key(c.ssh.as_ref().filter(|s| s.enabled), name, out));
    let file_path = c.file_path.as_deref().unwrap_or("");
    let over_ssh = c.ssh.as_ref().is_some_and(|s| s.enabled);
    match c.kind {
        ConnectionKind::Ssh => {
            uses.extend(single(Slot::SessionKey, c.options.get("keyPath").map(String::as_str).unwrap_or(""), FileRole::SshKey, name, out));
        }
        ConnectionKind::Kubernetes => {
            let mut parts = Vec::new();
            for p in kubeconfigs(file_path, home) {
                let f = found(p.clone(), FileRole::Kubeconfig, name);
                parts.push(Part { written: f.key.clone(), files: vec![f.key.clone()] });
                out.push(f);
                for (_, inner) in kube_inner(&p) {
                    out.push(found(inner, FileRole::KubeFile, name));
                }
            }
            if !parts.is_empty() {
                uses.push(FileUse { slot: Slot::Kubeconfig, parts });
            }
        }
        ConnectionKind::Sqlite if !over_ssh => {
            uses.extend(single(Slot::Sqlite, file_path, FileRole::Sqlite, name, out));
        }
        ConnectionKind::Jdbc if !over_ssh => {
            let mut parts = Vec::new();
            let jars = c.options.get("driverJars").map(String::as_str).unwrap_or("");
            for j in jars.split(['\n', ';']).map(str::trim).filter(|s| !s.is_empty()) {
                let p = expand(j);
                // a folder: every jar in it, as the driver loader reads it (not its subfolders)
                let files: Vec<PathBuf> = if p.is_dir() {
                    let mut v: Vec<PathBuf> = std::fs::read_dir(&p)
                        .map(|d| d.flatten().map(|e| e.path()).filter(|f| f.is_file() && f.extension().is_some_and(|x| x.eq_ignore_ascii_case("jar"))).collect())
                        .unwrap_or_default();
                    v.sort();
                    v
                } else {
                    vec![p]
                };
                let mut keys = Vec::new();
                for f in files {
                    let f = found(f, FileRole::DriverJar, name);
                    keys.push(f.key.clone());
                    out.push(f);
                }
                parts.push(Part { written: j.into(), files: keys });
            }
            if !parts.is_empty() {
                uses.push(FileUse { slot: Slot::DriverJars, parts });
            }
        }
        _ => {}
    }
    uses
}

const DEFAULT_KEYS: [&str; 3] = ["id_ed25519", "id_ecdsa", "id_rsa"];

/// `~/.ssh/config` and the default identities (`db/ssh.rs` `key_candidates`), when they exist.
pub fn home_ssh(home: Option<&Path>) -> Vec<Found> {
    let Some(dir) = home.map(|h| h.join(".ssh")) else { return vec![] };
    let mut out = Vec::new();
    let mut add = |name: &str, role| {
        let p = dir.join(name);
        if p.is_file() {
            out.push(found(p, role, "~/.ssh"));
        }
    };
    add("config", FileRole::SshConfig);
    for k in DEFAULT_KEYS {
        add(k, FileRole::SshKey);
        add(&format!("{k}.pub"), FileRole::SshPub);
    }
    out
}

/// Whether `home_ssh` puts a file of this name and role in a bundle: an import writes no other name
/// into `~/.ssh` (a made-up bundle could name `../.zshenv`, or `rc`, which ssh runs).
pub fn is_home_ssh(name: &str, role: FileRole) -> bool {
    match role {
        FileRole::SshConfig => name == "config",
        FileRole::SshKey => DEFAULT_KEYS.contains(&name),
        FileRole::SshPub => name.strip_suffix(".pub").is_some_and(|k| DEFAULT_KEYS.contains(&k)),
        _ => false,
    }
}

pub fn sha256(bytes: &[u8]) -> String {
    hex::encode(sha2::Sha256::digest(bytes))
}

/// The bundle entry for a found file, with the files a kubeconfig names.
pub fn entry(f: &Found, bytes: &[u8]) -> FileEntry {
    let inner = if f.role == FileRole::Kubeconfig {
        kube_inner(&f.path).into_iter().map(|(value, p)| InnerRef { value, key: key_of(&p) }).collect()
    } else {
        vec![]
    };
    FileEntry { key: f.key.clone(), name: file_name_any(&f.key), sha256: sha256(bytes), size: bytes.len() as u64, role: f.role, inner }
}

// ---------------------------------------------------------------------------------------------
// Import side

/// `<data>/imported`, created 0700.
fn imported_dir(s: &Stores, sub: &str) -> AppResult<PathBuf> {
    let root = s.data_dir.join("imported");
    let d = root.join(sub);
    std::fs::create_dir_all(&d)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for p in [&root, &d] {
            let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700));
        }
    }
    Ok(d)
}

/// The bytes as they should be on this computer: a private key saved on Windows can have CRLF
/// line ends, which OpenSSH on Linux / macOS rejects ("invalid format").
pub fn normalized(role: FileRole, bytes: &[u8]) -> Vec<u8> {
    let text_fix = match role {
        FileRole::SshKey => bytes.windows(15).any(|w| w == b"PRIVATE KEY----"),
        FileRole::SshConfig => !cfg!(windows),
        _ => false,
    };
    if text_fix && bytes.contains(&b'\r') {
        let mut out = Vec::with_capacity(bytes.len());
        for (i, b) in bytes.iter().enumerate() {
            if *b == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
                continue;
            }
            out.push(*b);
        }
        out
    } else {
        bytes.to_vec()
    }
}

/// Write `bytes` at `path`: 0600, or 0644 for a public key.
pub fn write(path: &Path, role: FileRole, bytes: &[u8]) -> AppResult<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    crate::network::store::write_private(path, bytes)?;
    #[cfg(unix)]
    if role == FileRole::SshPub {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644));
    }
    #[cfg(not(unix))]
    let _ = role;
    Ok(())
}

/// Where `e` lives on this computer: its original path when that file is here with the same
/// content (`as_bundled`: `bytes` weren't rewritten), else a copy under
/// `<data>/imported/<sha>/<name>`.
pub fn place(s: &Stores, e: &FileEntry, bytes: &[u8], as_bundled: bool) -> AppResult<PathBuf> {
    let original = Path::new(&e.key);
    if as_bundled && original.is_absolute() && std::fs::read(original).is_ok_and(|b| sha256(&b) == e.sha256) {
        return Ok(original.to_path_buf());
    }
    let p = imported_dir(s, &e.sha256[..12.min(e.sha256.len())])?.join(safe_name(&e.name));
    write(&p, e.role, &normalized(e.role, bytes))?;
    Ok(p)
}

/// A kubeconfig with the file paths in it pointed at their imported copies.
pub fn rewrite_kubeconfig(text: &str, map: &[(String, String)]) -> String {
    const KEYS: [&str; 4] = ["certificate-authority:", "client-certificate:", "client-key:", "tokenFile:"];
    // the value as YAML reads it: plain, 'single' or "double" (with JSON-like escapes)
    let unquote = |v: &str| {
        let v = v.trim();
        if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
            serde_json::from_str::<String>(v).unwrap_or_else(|_| v[1..v.len() - 1].to_string())
        } else if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') {
            v[1..v.len() - 1].replace("''", "'")
        } else {
            v.to_string()
        }
    };
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\r', '\n']);
        let ending = &line[body.len()..];
        let indent = &body[..body.len() - body.trim_start().len()];
        let rest = body.trim_start();
        let (dash, rest) = match rest.strip_prefix("- ") {
            Some(r) => ("- ", r),
            None => ("", rest),
        };
        let replaced = KEYS.iter().find_map(|k| {
            let v = rest.strip_prefix(k)?;
            let v = unquote(v);
            let (_, new) = map.iter().find(|(old, _)| *old == v)?;
            Some(format!("{indent}{dash}{k} {}", serde_json::to_string(new).unwrap_or_default()))
        });
        match replaced {
            Some(l) => {
                out.push_str(&l);
                out.push_str(ending);
            }
            None => out.push_str(line),
        }
    }
    out
}

/// The `exec` programs a kubeconfig logs in with.
pub fn kube_exec_commands(text: &str) -> Vec<String> {
    let Ok(kc) = kube::config::Kubeconfig::from_yaml(text) else { return vec![] };
    let mut v: Vec<String> = kc.auth_infos.iter().filter_map(|a| a.auth_info.as_ref()?.exec.as_ref()?.command.clone()).collect();
    v.sort();
    v.dedup();
    v
}

/// A path written on Windows (`C:\…`, `\\server\…`).
pub fn is_windows_path(p: &str) -> bool {
    let b = p.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')) || p.starts_with("\\\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_any_os() {
        assert_eq!(file_name_any(r"C:\Users\me\.ssh\id_ed25519"), "id_ed25519");
        assert_eq!(file_name_any("/home/me/drivers/sqlbase.jar"), "sqlbase.jar");
        assert_eq!(file_name_any(r"C:\jars\"), "jars");
        assert_eq!(safe_name("a:b?.jar"), "a_b_.jar");
        assert!(is_windows_path(r"C:\Users\me") && is_windows_path("D:/x") && is_windows_path(r"\\nas\share"));
        assert!(!is_windows_path("/home/me") && !is_windows_path("~/x"));
    }

    #[test]
    fn crlf_keys_get_lf_and_other_files_stay_as_they_are() {
        let key = b"-----BEGIN OPENSSH PRIVATE KEY-----\r\nabc\r\n-----END OPENSSH PRIVATE KEY-----\r\n";
        assert_eq!(normalized(FileRole::SshKey, key), b"-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----\n");
        assert_eq!(normalized(FileRole::DriverJar, b"a\r\nb"), b"a\r\nb");
        assert_eq!(normalized(FileRole::SshKey, b"ssh-ed25519 AAAA\r\n"), b"ssh-ed25519 AAAA\r\n");
    }

    #[test]
    fn kubeconfig_paths_are_rewritten() {
        let text = "clusters:\n- cluster:\n    certificate-authority: C:\\Users\\me\\.minikube\\ca.crt\r\n    server: https://x\n  name: mk\nusers:\n- name: mk\n  user:\n    client-certificate: \"C:\\\\Users\\\\me\\\\.minikube\\\\client.crt\"\n    client-key: other.key\n";
        let map = vec![
            (r"C:\Users\me\.minikube\ca.crt".to_string(), "/data/imported/aa/ca.crt".to_string()),
            (r"C:\Users\me\.minikube\client.crt".to_string(), "/data/imported/bb/client.crt".to_string()),
        ];
        let out = rewrite_kubeconfig(text, &map);
        assert!(out.contains("    certificate-authority: \"/data/imported/aa/ca.crt\"\r\n"), "{out}");
        assert!(out.contains("    client-certificate: \"/data/imported/bb/client.crt\"\n"), "{out}");
        assert!(out.contains("    client-key: other.key\n"), "untouched: {out}");
        assert!(out.contains("server: https://x"));
    }
}
