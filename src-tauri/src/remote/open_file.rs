//! `devcat_open_file` on a computer that another computer drives (Computers,
//! `docs/remote-computers.md`, "Opening a file of the other computer"): the file also goes to the
//! computer the user drives this one from, as the event `open-file` to that client only. The other
//! computer then reads it with `fs_download`, which checks the path again (`paths::check`).
use super::server::{Client, now_ms};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

/// How long after its last call a computer still counts as the one the user drives this one from.
pub const DRIVING_WINDOW_MS: i64 = 60 * 60 * 1000;

/// The largest file sent to the driving computer (the other computer refuses more, too:
/// `computers::REMOTE_OPEN_MAX`).
pub const REMOTE_OPEN_MAX: u64 = 50 * 1024 * 1024;

/// Of (is a computer, its last call in ms), the index of the one the user drives this computer
/// from: a computer that called something in the last `DRIVING_WINDOW_MS`, the most recent one.
pub fn pick_driving(clients: &[(bool, i64)], now: i64) -> Option<usize> {
    clients
        .iter()
        .enumerate()
        .filter(|(_, (computer, last))| *computer && *last > 0 && now.saturating_sub(*last) <= DRIVING_WINDOW_MS)
        .max_by_key(|(_, (_, last))| *last)
        .map(|(i, _)| i)
}

/// The connected computer the user drives this one from, if any (never a phone or a browser).
pub fn driving_computer() -> Option<Arc<Client>> {
    let clients = super::connected_clients();
    let keys: Vec<(bool, i64)> = clients.iter().map(|c| (c.is_computer(), c.last_call())).collect();
    pick_driving(&keys, now_ms()).map(|i| clients[i].clone())
}

/// What happened to the copy for the driving computer.
#[derive(Debug, PartialEq)]
pub enum Sent {
    /// No computer drives this one now.
    Nobody,
    /// Sent to the computer of that name.
    To(String),
    /// A computer drives this one, but the file can't go there (why).
    Refused { to: String, why: String },
}

/// Send `path` to the computer the user drives this one from, if there is one.
pub fn send(path: &Path) -> Sent {
    let Some(c) = driving_computer() else { return Sent::Nobody };
    let to = c.device.name.clone();
    match event_for(path) {
        Ok(payload) => {
            c.send_event("open-file", payload);
            Sent::To(to)
        }
        Err(why) => Sent::Refused { to, why },
    }
}

/// What happened to the copy for the phones (and browsers) connected to this computer.
#[derive(Debug, PartialEq)]
pub enum SentToPhones {
    /// No phone is connected.
    Nobody,
    /// Sent to the phones of these names.
    To(Vec<String>),
    /// Phones are connected, but the file can't go there (why).
    Refused(String),
}

/// Of the connected clients (is a computer), the indexes of the phones: every client that is not
/// another computer. A phone needs no "driving" rule: it shows a banner, and the user taps it or not.
pub fn pick_phones(clients: &[bool]) -> Vec<usize> {
    clients.iter().enumerate().filter(|(_, computer)| !**computer).map(|(i, _)| i).collect()
}

/// Tell every connected phone about `path` as the event `phone-open-file` (same payload as
/// `open-file`, built by `event_for`, so `paths::check` and the size limit apply first). The phone
/// reads the file with `fs_preview` / `fs_download`, which check the path again. A computer never
/// gets this event: it has `send`.
pub fn send_to_phones(path: &Path) -> SentToPhones {
    let clients = super::connected_clients();
    let flags: Vec<bool> = clients.iter().map(|c| c.is_computer()).collect();
    let idx = pick_phones(&flags);
    if idx.is_empty() {
        return SentToPhones::Nobody;
    }
    match event_for(path) {
        Ok(payload) => {
            for &i in &idx {
                clients[i].send_event(PHONE_EVENT, payload.clone());
            }
            SentToPhones::To(idx.iter().map(|&i| clients[i].device.name.clone()).collect())
        }
        Err(why) => SentToPhones::Refused(why),
    }
}

/// The event a phone gets for `devcat_open_file`.
pub const PHONE_EVENT: &str = "phone-open-file";

/// A path as people write it (no `\\?\` before a Windows drive path).
fn plain(p: &Path) -> String {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.to_string(),
        _ => s.into_owned(),
    }
}

/// The `open-file` event for `path` ({ path, name, size }), or why it isn't sent: only a regular
/// file, not in a private folder, `REMOTE_OPEN_MAX` at most.
pub fn event_for(path: &Path) -> Result<Value, String> {
    let real = path.canonicalize().map_err(|_| format!("there's no file at {}", path.display()))?;
    let meta = std::fs::metadata(&real).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("it isn't a regular file".into());
    }
    let shown = plain(&real);
    super::paths::check(&shown).map_err(|_| "it is in a folder with keys or credentials, and DevCat doesn't send those to another device".to_string())?;
    if meta.len() > REMOTE_OPEN_MAX {
        return Err(format!("it is larger than {} MB", REMOTE_OPEN_MAX / 1024 / 1024));
    }
    let name = real.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(json!({ "path": shown, "name": name, "size": meta.len() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_driving_computer_is_the_one_used_last() {
        let now = 10 * DRIVING_WINDOW_MS;
        // phones never, however recent
        assert_eq!(pick_driving(&[(false, now)], now), None);
        // connected but never used, or used over an hour ago
        assert_eq!(pick_driving(&[(true, 0), (true, now - DRIVING_WINDOW_MS - 1)], now), None);
        assert_eq!(pick_driving(&[(true, now - DRIVING_WINDOW_MS)], now), Some(0));
        // the most recent computer, a phone's later call notwithstanding
        assert_eq!(pick_driving(&[(true, now - 5_000), (false, now), (true, now - 1_000), (true, 0)], now), Some(2));
        assert_eq!(pick_driving(&[], now), None);
    }

    #[test]
    fn only_phones_get_the_phone_event() {
        assert_eq!(pick_phones(&[]), Vec::<usize>::new());
        assert_eq!(pick_phones(&[true, true]), Vec::<usize>::new());
        assert_eq!(pick_phones(&[true, false, true, false]), vec![1, 3]);
        assert_eq!(PHONE_EVENT, "phone-open-file");
        assert_ne!(PHONE_EVENT, "open-file");
        // the computer rule is untouched: a phone never drives
        assert_eq!(pick_driving(&[(false, 10)], 10), None);
    }

    #[test]
    fn the_phone_event_has_the_same_checks_and_payload() {
        let d = std::env::temp_dir().join(format!("devcat-openfile-ph-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("notes.md");
        std::fs::write(&f, "hello").unwrap();
        // a plain file: the payload the phone opens
        let e = event_for(&f).unwrap();
        assert_eq!((e["name"].as_str(), e["size"].as_u64()), (Some("notes.md"), Some(5)));
        // nobody connected in a unit test
        assert_eq!(send_to_phones(&f), SentToPhones::Nobody);
        // a private place (DevCat's own data): refused before any phone sees it
        crate::remote::paths::init(&d);
        let data = crate::remote::paths::app_data_for_test().unwrap();
        std::fs::create_dir_all(data.join("remote")).unwrap();
        let key = data.join("remote").join("host.key");
        std::fs::write(&key, "secret").unwrap();
        assert!(event_for(&key).unwrap_err().contains("keys or credentials"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn only_typing_makes_a_computer_the_driver() {
        use crate::remote::server::drives;
        assert!(drives("pty_write") && drives("pty_open") && drives("pty_resize"));
        assert!(!drives("fs_download") && !drives("pty_attach") && !drives("echo") && !drives("fs_list"));
    }

    #[test]
    fn only_plain_files_within_the_limit_are_sent() {
        let d = std::env::temp_dir().join(format!("devcat-openfile-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("report.md");
        std::fs::write(&f, "# hi").unwrap();
        let e = event_for(&f).unwrap();
        assert_eq!((e["name"].as_str(), e["size"].as_u64()), (Some("report.md"), Some(4)));
        assert!(e["path"].as_str().unwrap().ends_with("report.md"));
        assert!(!e["path"].as_str().unwrap().starts_with(r"\\?\"));
        assert!(event_for(&d).unwrap_err().contains("regular file"));
        assert!(event_for(&d.join("gone.md")).unwrap_err().contains("no file"));
        let big = d.join("big.bin");
        std::fs::File::create(&big).unwrap().set_len(REMOTE_OPEN_MAX + 1).unwrap();
        assert!(event_for(&big).unwrap_err().contains("larger than"));
        // a private folder: refused even through a link
        let home = dirs::home_dir().unwrap();
        let key = home.join(".ssh/id_ed25519");
        if key.is_file() {
            assert!(event_for(&key).unwrap_err().contains("keys or credentials"));
        }
        #[cfg(unix)]
        if key.is_file() {
            let link = d.join("innocent.txt");
            std::os::unix::fs::symlink(&key, &link).unwrap();
            assert!(event_for(&link).unwrap_err().contains("keys or credentials"));
        }
        std::fs::remove_dir_all(&d).unwrap();
    }
}
