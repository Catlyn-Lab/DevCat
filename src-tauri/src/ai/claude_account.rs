//! Several Claude Code logins: a Claude Code connection with "its own login" runs with
//! `CLAUDE_CONFIG_DIR=<data>/claude-accounts/<id>`, where Claude Code keeps that account's login
//! (`.claude.json`, and the credentials: the keychain entry it names after the folder on macOS,
//! `.credentials.json` elsewhere).
//!
//! Everything else stays the user's one Claude Code: the folder links back to the main config
//! (`~/.claude`) for the transcripts (`projects`, so the Sessions list, resume and memory sync see
//! every account's chats, and a chat started on one account goes on with another), settings,
//! skills, agents, commands and plugins. Nothing in the main config is changed,
//! except that `projects` is created there when it doesn't exist yet. The account's `CLAUDE.md` is
//! one line that imports the main one.
use crate::error::{AppError, AppResult};
use std::path::{Path, PathBuf};

/// Folders shared with the main config (created there when missing only for `projects`).
const SHARED_DIRS: [&str; 7] = ["projects", "skills", "agents", "commands", "plugins", "output-styles", "hooks"];
/// Files linked to the main config, when it has them. `CLAUDE.md` isn't: see `write_claude_md_stub`.
const SHARED_FILES: [&str; 2] = ["settings.json", "keybindings.json"];

/// Claude Code's own config folder: `$CLAUDE_CONFIG_DIR` or `~/.claude`.
pub fn main_dir() -> PathBuf {
    crate::claude::sessions::config_dir()
}

/// The `.claude.json` Claude Code keeps its login and per-folder state in for a config folder:
/// inside a `CLAUDE_CONFIG_DIR`, else `~/.claude.json` next to `~/.claude`.
pub fn state_file(config_dir: &Path) -> PathBuf {
    let default = dirs::home_dir().map(|h| h.join(".claude"));
    match (default, std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty())) {
        (Some(d), None) if d == config_dir => d.with_file_name(".claude.json"),
        _ => config_dir.join(".claude.json"),
    }
}

/// The email of the account logged in with a config folder (None = not logged in, or an API key).
pub fn email(config_dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(state_file(config_dir)).ok()?;
    let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
    v.pointer("/oauthAccount/emailAddress").and_then(|e| e.as_str()).map(str::to_string).filter(|e| !e.is_empty())
}

/// Make (or complete) an account's config folder: links to what's shared with `main`. Links
/// already there, and files Claude Code wrote there itself, are left alone. Runs on every launch of
/// an own-login connection. A settings file that was linked and drifted (a hard link an editor
/// broke) is linked again when it holds nothing the main one doesn't; `CLAUDE.md` becomes an
/// import of the main one.
pub fn prepare(dir: &Path, main: &Path) -> AppResult<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::create_dir_all(main.join("projects"))?;
    for name in SHARED_DIRS {
        let (target, at) = (main.join(name), dir.join(name));
        if target.is_dir() && at.symlink_metadata().is_err() {
            link_dir(&target, &at).map_err(|e| AppError::msg(format!("Couldn't link {} to {}: {e}", at.display(), target.display())))?;
        }
    }
    for name in SHARED_FILES {
        let (target, at) = (main.join(name), dir.join(name));
        if !target.is_file() {
            continue;
        }
        if at.symlink_metadata().is_err() {
            // a file that can't be linked: the account gets its own once Claude Code writes one
            let _ = link_file(&target, &at);
        } else if is_drifted_copy(&target, &at) && std::fs::remove_file(&at).is_ok() && link_file(&target, &at).is_err() {
            // create_new: never opens (and writes through) a path that is still there
            let _ = std::fs::read(&target).and_then(|b| new_file(&at, &b));
        }
    }
    write_claude_md_stub(dir, main);
    Ok(())
}

/// A plain file (not a symlink) whose JSON holds nothing the main file doesn't, and that differs
/// from it: safe to replace. An identical file (a hard link that still holds, or a copy that
/// matches) is left, so a launch doesn't relink it each time. A subset may still be an account's
/// own choice of a value main also has: it follows main from then on.
fn is_drifted_copy(target: &Path, at: &Path) -> bool {
    let Ok(m) = at.symlink_metadata() else { return false };
    if m.file_type().is_symlink() || !m.is_file() {
        return false;
    }
    let (Ok(a_raw), Ok(t_raw)) = (std::fs::read(at), std::fs::read(target)) else { return false };
    if a_raw == t_raw {
        return false;
    }
    let read = |p: &Path| std::fs::read_to_string(p).ok().and_then(|r| serde_json::from_str::<serde_json::Value>(&r).ok());
    match (read(at), read(target)) {
        (Some(a), Some(t)) => a.is_object() && t.is_object() && json_subset(&a, &t),
        _ => false,
    }
}

/// Every key of `a` is in `b` with an equal value (objects recursively, arrays whole).
fn json_subset(a: &serde_json::Value, b: &serde_json::Value) -> bool {
    match (a, b) {
        (serde_json::Value::Object(x), serde_json::Value::Object(y)) => x.iter().all(|(k, v)| y.get(k).is_some_and(|w| json_subset(v, w))),
        _ => a == b,
    }
}

/// The account's `CLAUDE.md` is one line importing the main one. A link (or a copy) would make
/// Claude Code load the same file twice in a folder under the home dir, and a hard link silently
/// goes stale when the file is rewritten. A `CLAUDE.md` with other content is the user's: left.
fn write_claude_md_stub(dir: &Path, main: &Path) {
    let (target, at) = (main.join("CLAUDE.md"), dir.join("CLAUDE.md"));
    let Ok(want) = std::fs::read(&target) else { return };
    let stub = format!("@{}\n", target.to_string_lossy().replace('\\', "/"));
    let replace = match at.symlink_metadata() {
        Err(_) => true,
        Ok(m) if m.file_type().is_symlink() => true,
        // a hard link or a stale copy has the main file's bytes; the stub itself stays as it is
        Ok(m) => m.is_file() && std::fs::read(&at).is_ok_and(|b| b == want || (is_stub(&b) && b != stub.as_bytes())),
    };
    if replace {
        // removed first: writing through a link would change the main file
        // removed first, and written only as a new file: if the remove fails (the file is open
        // or read-only), writing through a link would change the main file
        if std::fs::remove_file(&at).is_ok() || at.symlink_metadata().is_err() {
            let _ = new_file(&at, stub.as_bytes());
        }
    }
}

/// One line importing a `CLAUDE.md`: a stub of ours (maybe of an old main path).
fn is_stub(b: &[u8]) -> bool {
    std::str::from_utf8(b).is_ok_and(|t| {
        let t = t.trim_end();
        t.starts_with('@') && !t.contains('\n') && t.ends_with("/CLAUDE.md")
    })
}

/// Write `bytes` to `at` only if nothing is there.
fn new_file(at: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::OpenOptions::new().write(true).create_new(true).open(at)?.write_all(bytes)
}

/// Delete an account's folder (its login). The links go first, one by one, so nothing of the
/// main config they point at can be removed with it.
pub fn remove(dir: &Path) -> AppResult<()> {
    if dir.symlink_metadata().is_err() {
        return Ok(());
    }
    for name in SHARED_DIRS.iter().chain(SHARED_FILES.iter()) {
        let at = dir.join(name);
        let Ok(m) = at.symlink_metadata() else { continue };
        if m.file_type().is_symlink() {
            // a link to a folder is removed as a folder on Windows, as a file elsewhere
            std::fs::remove_file(&at).or_else(|_| std::fs::remove_dir(&at))?;
        } else if m.is_dir() {
            // not a link (it couldn't be made): never empty a folder that may be shared
            return Err(AppError::msg(format!("{} isn't a link: delete {} yourself", at.display(), dir.display())));
        }
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[cfg(unix)]
pub(crate) fn link_dir(target: &Path, at: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}

#[cfg(unix)]
pub(crate) fn link_file(target: &Path, at: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}

/// A symlink needs Developer Mode on Windows: else a junction, which doesn't.
#[cfg(windows)]
pub(crate) fn link_dir(target: &Path, at: &Path) -> std::io::Result<()> {
    if std::os::windows::fs::symlink_dir(target, at).is_ok() {
        return Ok(());
    }
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("cmd")
        .arg("/C")
        .arg("mklink")
        .arg("/J")
        .arg(at)
        .arg(target)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()?;
    if out.status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(String::from_utf8_lossy(&out.stderr).trim().to_string()))
    }
}

/// A symlink, else a hard link (same drive; an editor that replaces the file breaks it).
#[cfg(windows)]
pub(crate) fn link_file(target: &Path, at: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_file(target, at).or_else(|_| std::fs::hard_link(target, at))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        std::env::temp_dir().join(format!("devcat-claude-acct-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn shares_the_main_config_and_removes_only_the_account() {
        let (main, acct) = (tmp(), tmp().join("a1"));
        std::fs::create_dir_all(main.join("skills/x")).unwrap();
        std::fs::write(main.join("skills/x/SKILL.md"), "hi").unwrap();
        std::fs::write(main.join("settings.json"), "{}").unwrap();
        prepare(&acct, &main).unwrap();
        // projects is made in the main config and shared; what the main config lacks isn't linked
        assert!(main.join("projects").is_dir());
        assert!(acct.join("projects").symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(acct.join("skills/x/SKILL.md")).unwrap(), "hi");
        assert!(acct.join("settings.json").is_file());
        assert!(acct.join("agents").symlink_metadata().is_err());
        // a transcript written through the account lands in the main config
        std::fs::create_dir_all(acct.join("projects/-tmp-x")).unwrap();
        std::fs::write(acct.join("projects/-tmp-x/s.jsonl"), "{}").unwrap();
        assert!(main.join("projects/-tmp-x/s.jsonl").is_file());
        // again: nothing changes; a file Claude Code wrote there itself stays
        std::fs::write(acct.join(".claude.json"), r#"{"oauthAccount":{"emailAddress":"a@b.c"}}"#).unwrap();
        prepare(&acct, &main).unwrap();
        assert_eq!(email(&acct).as_deref(), Some("a@b.c"));

        remove(&acct).unwrap();
        assert!(acct.symlink_metadata().is_err());
        assert!(main.join("projects/-tmp-x/s.jsonl").is_file());
        assert!(main.join("skills/x/SKILL.md").is_file() && main.join("settings.json").is_file());
        let _ = std::fs::remove_dir_all(main);
    }

    #[test]
    fn refuses_to_empty_a_real_shared_folder() {
        let (main, acct) = (tmp(), tmp().join("a2"));
        std::fs::create_dir_all(acct.join("projects")).unwrap();
        std::fs::write(acct.join("projects/keep"), "x").unwrap();
        prepare(&acct, &main).unwrap(); // already there (not a link): left alone
        assert!(remove(&acct).is_err());
        assert!(acct.join("projects/keep").is_file());
        let _ = std::fs::remove_dir_all(main);
        let _ = std::fs::remove_dir_all(acct);
    }

    #[test]
    fn claude_md_is_an_import_stub() {
        let (main, acct) = (tmp(), tmp().join("a3"));
        std::fs::create_dir_all(&main).unwrap();
        std::fs::write(main.join("CLAUDE.md"), "rules").unwrap();
        let stub = format!("@{}\n", main.join("CLAUDE.md").to_string_lossy().replace('\\', "/"));
        prepare(&acct, &main).unwrap();
        assert_eq!(std::fs::read_to_string(acct.join("CLAUDE.md")).unwrap(), stub);
        // a second run changes nothing, and main's file is untouched
        prepare(&acct, &main).unwrap();
        assert_eq!(std::fs::read_to_string(acct.join("CLAUDE.md")).unwrap(), stub);
        // a stale identical copy (what a broken hard link leaves) is replaced
        std::fs::write(acct.join("CLAUDE.md"), "rules").unwrap();
        prepare(&acct, &main).unwrap();
        assert_eq!(std::fs::read_to_string(acct.join("CLAUDE.md")).unwrap(), stub);
        // a hard link to main's file is replaced without changing main's bytes
        std::fs::remove_file(acct.join("CLAUDE.md")).unwrap();
        std::fs::hard_link(main.join("CLAUDE.md"), acct.join("CLAUDE.md")).unwrap();
        prepare(&acct, &main).unwrap();
        assert_eq!(std::fs::read_to_string(acct.join("CLAUDE.md")).unwrap(), stub);
        assert_eq!(std::fs::read_to_string(main.join("CLAUDE.md")).unwrap(), "rules");
        // removing the account deletes the stub with the folder and never touches main
        remove(&acct).unwrap();
        assert!(acct.symlink_metadata().is_err());
        assert_eq!(std::fs::read_to_string(main.join("CLAUDE.md")).unwrap(), "rules");
        let _ = std::fs::remove_dir_all(main);
    }

    #[test]
    fn account_specific_claude_md_is_left_alone() {
        let (main, acct) = (tmp(), tmp().join("a4"));
        std::fs::create_dir_all(&acct).unwrap();
        std::fs::create_dir_all(&main).unwrap();
        std::fs::write(main.join("CLAUDE.md"), "rules").unwrap();
        std::fs::write(acct.join("CLAUDE.md"), "mine").unwrap();
        prepare(&acct, &main).unwrap();
        assert_eq!(std::fs::read_to_string(acct.join("CLAUDE.md")).unwrap(), "mine");
        // no CLAUDE.md in main: nothing is written
        let (main2, acct2) = (tmp(), tmp().join("a5"));
        prepare(&acct2, &main2).unwrap();
        assert!(acct2.join("CLAUDE.md").symlink_metadata().is_err());
        for d in [main, acct, main2, acct2] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn drifted_settings_are_linked_again_but_own_keys_stay() {
        let (main, acct) = (tmp(), tmp().join("a6"));
        std::fs::create_dir_all(&acct).unwrap();
        std::fs::create_dir_all(&main).unwrap();
        std::fs::write(main.join("settings.json"), r#"{"a":1,"o":{"x":1,"y":2},"l":[1,2],"new":true}"#).unwrap();
        std::fs::write(acct.join("settings.json"), r#"{"a":1,"o":{"x":1},"l":[1,2]}"#).unwrap();
        prepare(&acct, &main).unwrap();
        // now it follows main
        std::fs::write(main.join("settings.json"), r#"{"a":2}"#).unwrap();
        assert_eq!(std::fs::read_to_string(acct.join("settings.json")).unwrap(), r#"{"a":2}"#);
        // an array is compared whole, so a different one is the account's own
        std::fs::write(main.join("keybindings.json"), r#"{"l":[1,2,3]}"#).unwrap();
        std::fs::write(acct.join("keybindings.json"), r#"{"l":[1,2]}"#).unwrap();
        prepare(&acct, &main).unwrap();
        std::fs::write(main.join("keybindings.json"), "{}").unwrap();
        assert_eq!(std::fs::read_to_string(acct.join("keybindings.json")).unwrap(), r#"{"l":[1,2]}"#);
        // a key main doesn't have, and JSON that doesn't parse: left alone
        std::fs::write(main.join("settings.json"), r#"{"a":1}"#).unwrap();
        std::fs::remove_file(acct.join("settings.json")).unwrap();
        std::fs::write(acct.join("settings.json"), r#"{"a":1,"mine":2}"#).unwrap();
        prepare(&acct, &main).unwrap();
        assert_eq!(std::fs::read_to_string(acct.join("settings.json")).unwrap(), r#"{"a":1,"mine":2}"#);
        std::fs::write(acct.join("settings.json"), "{oops").unwrap();
        prepare(&acct, &main).unwrap();
        assert_eq!(std::fs::read_to_string(acct.join("settings.json")).unwrap(), "{oops");
        remove(&acct).unwrap();
        assert!(main.join("settings.json").is_file());
        let _ = std::fs::remove_dir_all(main);
    }

    #[test]
    fn a_stub_of_an_old_path_is_refreshed() {
        let (main, acct) = (tmp(), tmp().join("a7"));
        std::fs::create_dir_all(&acct).unwrap();
        std::fs::create_dir_all(&main).unwrap();
        std::fs::write(main.join("CLAUDE.md"), "rules").unwrap();
        std::fs::write(acct.join("CLAUDE.md"), "@C:/old/place/CLAUDE.md\n").unwrap();
        prepare(&acct, &main).unwrap();
        let stub = format!("@{}\n", main.join("CLAUDE.md").to_string_lossy().replace('\\', "/"));
        assert_eq!(std::fs::read_to_string(acct.join("CLAUDE.md")).unwrap(), stub);
        for d in [main, acct] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    // a hard link that can't be removed (read-only on Windows) must never be written through
    #[cfg(windows)]
    #[test]
    fn a_link_that_cant_be_removed_leaves_main_alone() {
        let (main, acct) = (tmp(), tmp().join("a8"));
        std::fs::create_dir_all(&acct).unwrap();
        std::fs::create_dir_all(&main).unwrap();
        std::fs::write(main.join("CLAUDE.md"), "rules").unwrap();
        std::fs::hard_link(main.join("CLAUDE.md"), acct.join("CLAUDE.md")).unwrap();
        let mut perm = std::fs::metadata(main.join("CLAUDE.md")).unwrap().permissions();
        perm.set_readonly(true);
        std::fs::set_permissions(main.join("CLAUDE.md"), perm.clone()).unwrap();
        prepare(&acct, &main).unwrap();
        assert_eq!(std::fs::read_to_string(main.join("CLAUDE.md")).unwrap(), "rules");
        #[allow(clippy::permissions_set_readonly_false)]
        perm.set_readonly(false);
        std::fs::set_permissions(main.join("CLAUDE.md"), perm).unwrap();
        for d in [main, acct] {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}
