//! OS keychain access (service `APP_ID`: "dev.devcat.app", or "dev.devcat.app.dev" for dev builds,
//! unless they run on the installed DevCat's data: `follow_data_dir`) with an in-memory cache for the life of the process. Only found values are cached; a missing entry
//! is looked up again next time. The cache is dropped when the file the secrets belong to changes
//! ([`reload_if_changed`]): another process (the app, beside a running `devcat mcp`) saved them.
//!
//! macOS asks the user before an app reads a keychain item whose access list doesn't trust it,
//! and for an app without an Apple team ID that trust is tied to the exact build, so every update
//! asks again, once per item. So on macOS all secrets live in ONE item ("vault", a JSON map):
//! at most one prompt per update ("Always Allow" covers the rest of that version). Secrets saved
//! by older versions as separate items move into the vault the first time they're read.
//! Windows / Linux keep one item per secret (no prompts there; Windows limits an item's size).
use crate::error::AppResult;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, OnceLock};
use std::time::SystemTime;

static SERVICE: OnceLock<&'static str> = OnceLock::new();
#[cfg(target_os = "macos")]
const VAULT: &str = "vault";

static CACHE: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
/// The files [`reload_if_changed`] watches, as last seen.
static SEEN: LazyLock<Mutex<HashMap<PathBuf, Option<(SystemTime, u64)>>>> = LazyLock::new(Default::default);
/// Secrets live in memory only (tests, and the dev-only browser bridge with its throwaway data).
static MEMORY_ONLY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(cfg!(test));

/// Use the keychain entries that go with `dir`: a dev build on the installed DevCat's data folder
/// (`pnpm tauri dev --prod-data`, or `devcat mcp --data-dir` an agent got from it) uses that DevCat's.
pub fn follow_data_dir(dir: &Path) {
    let prod = cfg!(debug_assertions) && dir.file_name().is_some_and(|n| n == crate::PROD_ID);
    let _ = SERVICE.set(if prod { crate::PROD_ID } else { crate::APP_ID });
}

fn service() -> &'static str {
    SERVICE.get().copied().unwrap_or(crate::APP_ID)
}

/// Copy all of `from`'s secrets to `to` (another keychain service), replacing `to`'s; the number
/// copied. macOS only: there they're one item (the vault); elsewhere each secret is its own item,
/// which the keychain can't list.
#[cfg(target_os = "macos")]
pub fn copy_service(from: &str, to: &str) -> AppResult<usize> {
    let json = match keyring::Entry::new(from, VAULT)?.get_password() {
        Ok(j) => j,
        Err(keyring::Error::NoEntry) => return Ok(0),
        Err(e) => return Err(e.into()),
    };
    let map: HashMap<String, String> = serde_json::from_str(&json)?;
    keyring::Entry::new(to, VAULT)?.set_password(&json)?;
    Ok(map.values().filter(|v| !v.is_empty()).count())
}

/// Never touch the OS keychain in this process (dev bridge).
pub fn memory_only() {
    MEMORY_ONLY.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// What the keychain does while it asks the user: no secret is given out until `f` ends.
#[cfg(test)]
pub fn hold(f: impl FnOnce()) {
    let _g = CACHE.lock();
    f();
}

fn in_memory() -> bool {
    MEMORY_ONLY.load(std::sync::atomic::Ordering::Relaxed)
}

fn item(key: &str) -> Option<String> {
    keyring::Entry::new(service(), key).ok()?.get_password().ok()
}

#[cfg(target_os = "macos")]
mod vault {
    use super::*;

    /// The vault's contents, or why the keychain didn't give them; None until read (and after
    /// [`forget`]). A refused read is kept, so it isn't asked again for every secret.
    static VAULT_MAP: LazyLock<Mutex<Option<Result<HashMap<String, String>, String>>>> = LazyLock::new(|| Mutex::new(None));

    fn read() -> Result<HashMap<String, String>, String> {
        match keyring::Entry::new(service(), VAULT).and_then(|e| e.get_password()) {
            Ok(j) => Ok(serde_json::from_str(&j).unwrap_or_default()),
            Err(keyring::Error::NoEntry) => Ok(HashMap::new()),
            Err(e) => Err(e.to_string()),
        }
    }

    pub(super) fn forget() {
        *VAULT_MAP.lock() = None;
    }

    /// An error when the vault couldn't be read: saving over it would lose what it holds.
    pub(super) fn with<R>(f: impl FnOnce(&mut HashMap<String, String>) -> R) -> AppResult<R> {
        let mut g = VAULT_MAP.lock();
        match g.get_or_insert_with(read) {
            Ok(map) => Ok(f(map)),
            Err(e) => Err(crate::error::AppError::msg(format!("The keychain didn't give DevCat its secrets: {e}. Restart DevCat and allow it."))),
        }
    }

    pub(super) fn save(map: &HashMap<String, String>) -> AppResult<()> {
        keyring::Entry::new(service(), VAULT)?.set_password(&serde_json::to_string(map)?)?;
        Ok(())
    }

    pub(super) fn get(key: &str) -> Option<String> {
        // "" marks a deleted secret (so an older version's item doesn't come back).
        if let Some(v) = with(|m| m.get(key).cloned()).ok()? {
            return (!v.is_empty()).then_some(v);
        }
        // Saved by an older version as its own item: copy it into the vault. The old item stays
        // (deleting it could ask the user again); it's never read once the vault has the key.
        let v = item(key)?;
        let _ = with(|m| {
            m.insert(key.to_string(), v.clone());
            save(m)
        });
        Some(v)
    }

    /// Set `key`, or (None) mark it deleted.
    pub(super) fn set(key: &str, value: Option<&str>) -> AppResult<()> {
        // saved under the lock: `forget` in between would let an older map be written back
        with(|m| {
            m.insert(key.to_string(), value.unwrap_or_default().to_string());
            save(m)
        })?
    }
}

/// Whether `path` isn't as it was at the last call (or this is the first).
fn changed(path: &Path) -> bool {
    let now = std::fs::metadata(path).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
    SEEN.lock().insert(path.to_path_buf(), now) != Some(now)
}

/// Read the secrets again if `path` (what they belong to) changed since the last call.
pub fn reload_if_changed(path: &Path) {
    // in memory there's nothing to read them from again
    if changed(path) && !in_memory() {
        #[cfg(target_os = "macos")]
        vault::forget();
        CACHE.lock().clear();
    }
}

pub fn get(key: &str) -> Option<String> {
    if let Some(v) = CACHE.lock().get(key) {
        return Some(v.clone());
    }
    if in_memory() {
        return None; // tests never touch the real keychain
    }
    // (the keychain may ask the user first, and wait for as long as nobody answers)
    #[cfg(target_os = "macos")]
    let v = crate::rt::may_block(|| vault::get(key))?;
    #[cfg(not(target_os = "macos"))]
    let v = crate::rt::may_block(|| item(key))?;
    CACHE.lock().insert(key.to_string(), v.clone());
    Some(v)
}

/// Store `value`; an empty value deletes the entry.
pub fn set(key: &str, value: &str) -> AppResult<()> {
    if in_memory() {
        if value.is_empty() { CACHE.lock().remove(key); } else { CACHE.lock().insert(key.into(), value.into()); }
        return Ok(());
    }
    if value.is_empty() {
        delete(key);
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    vault::set(key, Some(value))?;
    #[cfg(not(target_os = "macos"))]
    keyring::Entry::new(service(), key)?.set_password(value)?;
    CACHE.lock().insert(key.to_string(), value.to_string());
    Ok(())
}

pub fn delete(key: &str) {
    let _ = try_delete(key);
}

/// [`delete`], saying when the keychain refused: the secret would be back after a restart.
pub fn try_delete(key: &str) -> AppResult<()> {
    CACHE.lock().remove(key);
    if in_memory() {
        return Ok(());
    }
    // macOS: marked deleted in the vault (an older version's separate item is left alone:
    // removing it may ask the user, and it's never read again).
    #[cfg(target_os = "macos")]
    return vault::set(key, None);
    #[cfg(not(target_os = "macos"))]
    match keyring::Entry::new(service(), key)?.delete_credential() {
        Err(keyring::Error::NoEntry) => Ok(()),
        r => Ok(r?),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_file_is_noticed_once() {
        let path = std::env::temp_dir().join(format!("devcat-secrets-{}", uuid::Uuid::new_v4()));
        std::fs::write(&path, "a").unwrap();
        assert!(changed(&path) && !changed(&path));
        std::fs::write(&path, "ab").unwrap();
        assert!(changed(&path) && !changed(&path));
        let _ = std::fs::remove_file(&path);
    }
}
