//! Several Antigravity (`agy`) logins: an Antigravity OAuth connection with "its own login" runs
//! with `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1` and `HOME=<data>/antigravity-accounts/<id>` (and
//! `USERPROFILE` on Windows), so `agy` bypasses the single global OS keyring entry and keeps that
//! account's OAuth token in `<dir>/.gemini/antigravity-cli/antigravity-oauth-token`.
//!
//! Everything else stays the user's one environment: top-level entries of the real home folder
//! (`.ssh`, `.gitconfig`, `.config`, `.cargo`, …) are linked except `.gemini`; inside `.gemini`,
//! global customizations (`config`, `settings.json`, `GEMINI.md`, `AGENTS.md`) and CLI settings
//! (`antigravity-cli/{settings.json,mcp_config.json,skills,rules,agents,plugins,hooks,…}`) are
//! linked back, while `antigravity-unified-session`, `antigravity-oauth-token`, and local CLI
//! server state remain isolated per account.
use super::claude_account::{link_dir, link_file};
use crate::error::{AppError, AppResult};
use base64::Engine;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

/// Entries inside `~/.gemini/` shared with the main home (never `antigravity-unified-session` or tokens).
const SHARED_GEMINI_DIRS: [&str; 1] = ["config"];
const SHARED_GEMINI_FILES: [&str; 3] = ["settings.json", "GEMINI.md", "AGENTS.md"];

/// Entries inside `~/.gemini/antigravity-cli/` shared with the main home (never `antigravity-oauth-token` or server state).
const SHARED_CLI_DIRS: [&str; 5] = ["skills", "rules", "agents", "plugins", "hooks"];
const SHARED_CLI_FILES: [&str; 6] = ["settings.json", "mcp_config.json", "hooks.json", "keybindings.json", "GEMINI.md", "AGENTS.md"];

/// File where `agy` keeps an account's OAuth token when `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1`.
pub fn token_file(dir: &Path) -> PathBuf {
    dir.join(".gemini").join("antigravity-cli").join("antigravity-oauth-token")
}

/// Environment variables that isolate `agy`'s OAuth login and local CLI server to `dir`.
pub fn env_vars(dir: &Path) -> Vec<(String, String)> {
    let home = dir.to_string_lossy().into_owned();
    #[allow(unused_mut)]
    let mut vars = vec![
        ("AGY_CLI_FORCE_FILE_TOKEN_STORAGE".into(), "1".into()),
        ("HOME".into(), home.clone()),
    ];
    #[cfg(windows)]
    vars.push(("USERPROFILE".into(), home));
    vars
}

/// Make (or complete) an account's home folder: links the user's real home (except `.gemini`) and
/// the shared Antigravity settings/customizations, leaving OAuth tokens and CLI server state
/// isolated per account. Runs on every launch of an own-login Antigravity connection.
pub fn prepare(dir: &Path, real_home: &Path) -> AppResult<()> {
    let gemini = dir.join(".gemini");
    let cli = gemini.join("antigravity-cli");
    std::fs::create_dir_all(&cli)?;

    // Mirror top-level entries from real_home (except .gemini) so tools spawned by agy (git, ssh,
    // cargo, npm, gh, …) still find ~/.gitconfig, ~/.ssh, ~/.config, etc.
    if let Ok(entries) = std::fs::read_dir(real_home) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let lossy = name.to_string_lossy();
            if lossy == ".gemini" || skip_home_entry(&lossy) {
                continue;
            }
            let target = entry.path();
            if target == dir {
                continue;
            }
            let at = dir.join(&name);
            if at.symlink_metadata().is_ok() {
                continue;
            }
            // Follow symlinks when checking whether target is a directory so Windows junctions work.
            let is_dir = std::fs::metadata(&target).map(|m| m.is_dir()).unwrap_or(false);
            let _ = if is_dir { link_dir(&target, &at) } else { link_file(&target, &at) };
        }
    }

    // Shared ~/.gemini entries (global rules, skills, plugins, MCP config in ~/.gemini/config).
    let main_gemini = real_home.join(".gemini");
    for name in SHARED_GEMINI_DIRS {
        let (target, at) = (main_gemini.join(name), gemini.join(name));
        if target.is_dir() && at.symlink_metadata().is_err() {
            link_dir(&target, &at).map_err(|e| AppError::msg(format!("Couldn't link {} to {}: {e}", at.display(), target.display())))?;
        }
    }
    for name in SHARED_GEMINI_FILES {
        let (target, at) = (main_gemini.join(name), gemini.join(name));
        if target.is_file() && at.symlink_metadata().is_err() {
            let _ = link_file(&target, &at);
        }
    }

    // Shared ~/.gemini/antigravity-cli entries (settings, customizations; never tokens or server state).
    let main_cli = main_gemini.join("antigravity-cli");
    for name in SHARED_CLI_DIRS {
        let (target, at) = (main_cli.join(name), cli.join(name));
        if target.is_dir() && at.symlink_metadata().is_err() {
            link_dir(&target, &at).map_err(|e| AppError::msg(format!("Couldn't link {} to {}: {e}", at.display(), target.display())))?;
        }
    }
    for name in SHARED_CLI_FILES {
        let (target, at) = (main_cli.join(name), cli.join(name));
        if target.is_file() && at.symlink_metadata().is_err() {
            let _ = link_file(&target, &at);
        }
    }
    Ok(())
}

/// Skip Windows user-profile hive and shell metadata files that shouldn't be linked.
fn skip_home_entry(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("ntuser.") || lower == "desktop.ini"
}

/// Delete an account's folder (its login). Every link is unlinked first, one by one, and any real
/// (non-link) directory in a shared slot stops removal so nothing in the user's home or `~/.gemini`
/// can ever be removed with it.
pub fn remove(dir: &Path) -> AppResult<()> {
    if dir.symlink_metadata().is_err() {
        return Ok(());
    }
    let gemini = dir.join(".gemini");
    let cli = gemini.join("antigravity-cli");
    if cli.symlink_metadata().is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink()) {
        unlink_entries(&cli, &SHARED_CLI_DIRS, dir)?;
    }
    if gemini.symlink_metadata().is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink()) {
        unlink_entries(&gemini, &SHARED_GEMINI_DIRS, dir)?;
    }
    // Unlink every top-level symlink pointing back into real_home before remove_dir_all.
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let at = entry.path();
            let Ok(m) = at.symlink_metadata() else { continue };
            if m.file_type().is_symlink() {
                unlink_symlink(&at)?;
            }
        }
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

fn unlink_entries(folder: &Path, shared_dirs: &[&str], root: &Path) -> AppResult<()> {
    for name in shared_dirs {
        let at = folder.join(name);
        let Ok(m) = at.symlink_metadata() else { continue };
        if m.file_type().is_symlink() {
            unlink_symlink(&at)?;
        } else if m.is_dir() {
            return Err(AppError::msg(format!("{} isn't a link: delete {} yourself", at.display(), root.display())));
        }
    }
    if let Ok(entries) = std::fs::read_dir(folder) {
        for entry in entries.flatten() {
            let at = entry.path();
            let Ok(m) = at.symlink_metadata() else { continue };
            if m.file_type().is_symlink() {
                unlink_symlink(&at)?;
            }
        }
    }
    Ok(())
}

fn unlink_symlink(at: &Path) -> std::io::Result<()> {
    // a link to a folder is removed as a folder on Windows, as a file elsewhere
    std::fs::remove_file(at).or_else(|_| std::fs::remove_dir(at))
}

// ---------------------------------------------------------------- account email

type LoginCacheEntry = (Option<SystemTime>, u64, Option<String>);
static LOGIN_CACHE: Lazy<Mutex<HashMap<PathBuf, LoginCacheEntry>>> = Lazy::new(Default::default);
const STATUS_TIMEOUT: Duration = Duration::from_secs(5);

/// The Google account email an isolated Antigravity account folder is signed in with (None when
/// not logged in yet). Reads the token file directly first; if the file exists without a plaintext
/// email/JWT claim, asks `agy login --status` once and caches the result until the token changes.
pub fn email(dir: &Path, program: &str) -> Option<String> {
    let token = token_file(dir);
    let meta = std::fs::metadata(&token).ok()?;
    if !meta.is_file() || meta.len() == 0 {
        return None;
    }
    if let Ok(raw) = std::fs::read_to_string(&token)
        && let Some(found) = email_from_token_json(&raw)
    {
        return Some(found);
    }
    let stamp = (meta.modified().ok(), meta.len());
    if let Some((m, len, cached)) = LOGIN_CACHE.lock().get(&token)
        && *m == stamp.0
        && *len == stamp.1
    {
        return cached.clone();
    }
    let found = email_from_login_status(dir, program);
    LOGIN_CACHE.lock().insert(token, (stamp.0, stamp.1, found.clone()));
    found
}

/// Extract an email from an Antigravity OAuth token JSON file (direct fields or JWT `id_token`).
pub(crate) fn email_from_token_json(raw: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(raw).ok()?;
    const EMAIL_POINTERS: [&str; 9] = [
        "/email",
        "/id_token_email",
        "/user_email",
        "/account",
        "/user_info/email",
        "/userInfo/email",
        "/oauthAccount/emailAddress",
        "/token/email",
        "/token/id_token_email",
    ];
    for ptr in EMAIL_POINTERS {
        if let Some(s) = v.pointer(ptr).and_then(|e| e.as_str()).map(str::trim)
            && looks_like_email(s)
        {
            return Some(s.to_string());
        }
    }
    const JWT_POINTERS: [&str; 4] = ["/id_token", "/idToken", "/token/id_token", "/token/idToken"];
    for ptr in JWT_POINTERS {
        if let Some(jwt) = v.pointer(ptr).and_then(|e| e.as_str())
            && let Some(e) = email_from_jwt(jwt)
        {
            return Some(e);
        }
    }
    None
}

fn email_from_jwt(jwt: &str) -> Option<String> {
    let payload = jwt.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(payload))
        .ok()?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    v.get("email").and_then(|e| e.as_str()).map(str::trim).filter(|s| looks_like_email(s)).map(str::to_string)
}

fn looks_like_email(s: &str) -> bool {
    let Some((local, domain)) = s.split_once('@') else { return false };
    !local.is_empty() && domain.contains('.') && !s.chars().any(char::is_whitespace)
}

/// Ask `<program> login --status` inside the isolated home dir (file token storage only, never
/// touching the OS keyring). Bounded by `STATUS_TIMEOUT` so a hung CLI never stalls the UI list.
fn email_from_login_status(dir: &Path, program: &str) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(["login", "--status"])
        .env("AGY_CLI_HIDE_LOGO", "1")
        .envs(env_vars(dir))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().ok()?;
    let deadline = std::time::Instant::now() + STATUS_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let out = child.wait_with_output().ok()?;
                let text = format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
                return parse_login_status_email(&text);
            }
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => return None,
        }
    }
}

/// Parse an email address from `agy login --status` output (e.g. `Signed in as user@example.com`).
pub(crate) fn parse_login_status_email(output: &str) -> Option<String> {
    for line in output.lines() {
        for word in line.split_whitespace() {
            let trimmed = word.trim_matches(|c: char| matches!(c, '(' | ')' | '<' | '>' | ',' | '.' | ';' | ':' | '"' | '\''));
            if looks_like_email(trimmed) {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        std::env::temp_dir().join(format!("devcat-agy-acct-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn shares_home_and_gemini_config_but_isolates_login() {
        let (home, acct) = (tmp(), tmp().join("a1"));
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh/config"), "Host x").unwrap();
        std::fs::write(home.join(".gitconfig"), "[user]\nname = Dev").unwrap();
        std::fs::create_dir_all(home.join(".gemini/config/skills/s1")).unwrap();
        std::fs::write(home.join(".gemini/config/mcp_config.json"), "{}").unwrap();
        std::fs::write(home.join(".gemini/antigravity-unified-session"), "main-session").unwrap();
        std::fs::create_dir_all(home.join(".gemini/antigravity-cli/skills/k1")).unwrap();
        std::fs::write(home.join(".gemini/antigravity-cli/settings.json"), r#"{"theme":"dark"}"#).unwrap();
        std::fs::write(home.join(".gemini/antigravity-cli/antigravity-oauth-token"), r#"{"email":"main@example.com"}"#).unwrap();

        prepare(&acct, &home).unwrap();

        // Top-level home entries are linked so git/ssh keep working
        assert_eq!(std::fs::read_to_string(acct.join(".gitconfig")).unwrap(), "[user]\nname = Dev");
        assert_eq!(std::fs::read_to_string(acct.join(".ssh/config")).unwrap(), "Host x");
        // .gemini and .gemini/antigravity-cli are real directories, not links to main
        assert!(!acct.join(".gemini").symlink_metadata().unwrap().file_type().is_symlink());
        assert!(!acct.join(".gemini/antigravity-cli").symlink_metadata().unwrap().file_type().is_symlink());
        // Shared customizations and settings follow main
        assert_eq!(std::fs::read_to_string(acct.join(".gemini/config/mcp_config.json")).unwrap(), "{}");
        assert_eq!(std::fs::read_to_string(acct.join(".gemini/antigravity-cli/settings.json")).unwrap(), r#"{"theme":"dark"}"#);
        assert!(acct.join(".gemini/antigravity-cli/skills/k1").is_dir());
        // Unified session marker and main OAuth token are NOT shared
        assert!(acct.join(".gemini/antigravity-unified-session").symlink_metadata().is_err());
        assert!(token_file(&acct).symlink_metadata().is_err());

        // Writing this account's own token leaves main's token untouched
        std::fs::write(token_file(&acct), r#"{"email":"work@example.com"}"#).unwrap();
        assert_eq!(email(&acct, "agy").as_deref(), Some("work@example.com"));
        assert_eq!(std::fs::read_to_string(home.join(".gemini/antigravity-cli/antigravity-oauth-token")).unwrap(), r#"{"email":"main@example.com"}"#);

        // Removing the account deletes only the account folder, never anything in real_home
        remove(&acct).unwrap();
        assert!(acct.symlink_metadata().is_err());
        assert_eq!(std::fs::read_to_string(home.join(".ssh/config")).unwrap(), "Host x");
        assert_eq!(std::fs::read_to_string(home.join(".gemini/config/mcp_config.json")).unwrap(), "{}");
        assert_eq!(std::fs::read_to_string(home.join(".gemini/antigravity-cli/settings.json")).unwrap(), r#"{"theme":"dark"}"#);
        assert!(home.join(".gemini/antigravity-cli/skills/k1").is_dir());
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn refuses_to_empty_a_real_shared_gemini_folder() {
        let (home, acct) = (tmp(), tmp().join("a2"));
        std::fs::create_dir_all(acct.join(".gemini/config")).unwrap();
        std::fs::write(acct.join(".gemini/config/keep"), "x").unwrap();
        prepare(&acct, &home).unwrap();
        assert!(remove(&acct).is_err());
        assert!(acct.join(".gemini/config/keep").is_file());
        let _ = std::fs::remove_dir_all(home);
        let _ = std::fs::remove_dir_all(acct);
    }

    #[test]
    fn extracts_email_from_token_json_and_jwt() {
        assert_eq!(email_from_token_json(r#"{"email":"alice@example.com"}"#).as_deref(), Some("alice@example.com"));
        assert_eq!(email_from_token_json(r#"{"user_info":{"email":"bob@work.co"}}"#).as_deref(), Some("bob@work.co"));
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(r#"{"sub":"1","email":"jwt@example.org"}"#);
        let jwt = format!("eyJhbGciOiJSUzI1NiJ9.{payload}.sig");
        assert_eq!(email_from_token_json(&format!(r#"{{"token":{{"id_token":"{jwt}"}}}}"#)).as_deref(), Some("jwt@example.org"));
        assert_eq!(email_from_token_json(r#"{"access_token":"x"}"#), None);
        assert_eq!(email_from_token_json("not json"), None);
    }

    #[test]
    fn parses_login_status_output() {
        assert_eq!(parse_login_status_email("Signed in as dev@company.com\n").as_deref(), Some("dev@company.com"));
        assert_eq!(parse_login_status_email("Account: <user@gmail.com> (Pro)").as_deref(), Some("user@gmail.com"));
        assert_eq!(parse_login_status_email("Error: not signed in"), None);
    }

    #[test]
    fn env_vars_force_file_token_storage_and_home() {
        let dir = PathBuf::from("/tmp/agy-acct-1");
        let vars = env_vars(&dir);
        assert!(vars.contains(&("AGY_CLI_FORCE_FILE_TOKEN_STORAGE".into(), "1".into())));
        assert!(vars.contains(&("HOME".into(), "/tmp/agy-acct-1".into())));
    }
}
