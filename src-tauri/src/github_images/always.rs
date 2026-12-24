//! "Always upload to this repository": the private repositories whose pictures go up without a
//! question. Only the user puts one here, in DevCat's window (the upload dialog, or Settings).
//!
//! The list is in the keychain, not in a file of the data folder: an agent can often write files
//! there. A keychain that doesn't give it, or a list that can't be read, is an empty one, so DevCat
//! asks. The setup export doesn't have it.
use crate::error::AppResult;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

pub(super) const KEY: &str = "github-images:always";
static LOCK: Mutex<()> = Mutex::new(());

/// A repository as GitHub itself names it, never as an agent or a folder's `origin` does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Repo {
    pub host: String,
    /// `owner/name`, as GitHub writes it.
    pub repo: String,
    /// GitHub's id: a repository made anew under an old name has another one.
    pub id: u64,
}

impl Repo {
    fn named(&self, host: &str, repo: &str) -> bool {
        self.host.eq_ignore_ascii_case(host) && self.repo.eq_ignore_ascii_case(repo)
    }
}

pub fn list() -> Vec<Repo> {
    crate::secrets::get(KEY).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// Keeps the entries `keep` says yes to, and adds `new`.
fn change(keep: impl Fn(&Repo) -> bool, new: Option<Repo>) -> AppResult<Vec<Repo>> {
    let _g = LOCK.lock();
    let now = list();
    let next: Vec<Repo> = now.iter().filter(|r| keep(r)).cloned().chain(new).collect();
    if next != now {
        // (an empty list is saved too: a deletion the keychain refuses wouldn't be told)
        crate::secrets::set(KEY, &serde_json::to_string(&next)?)?;
        crate::events::emit("github-image-always", &next);
    }
    Ok(next)
}

pub fn turn_on(r: Repo) -> AppResult<Vec<Repo>> {
    change(|x| !x.named(&r.host, &r.repo), Some(r.clone()))
}

pub fn turn_off(host: &str, repo: &str) -> AppResult<Vec<Repo>> {
    change(|x| !x.named(host, repo), None)
}

/// Whether `r`, as GitHub answered just now, is on the list (an upload without a question needs more:
/// `send`). One that isn't surely `private` any more, or another repository under the same name, is
/// taken off.
pub fn is_on(r: &Repo, private: bool) -> bool {
    let is = |x: &Repo| x.named(&r.host, &r.repo) && x.id == r.id;
    let of = |x: &Repo| x.named(&r.host, &r.repo) || (x.host.eq_ignore_ascii_case(&r.host) && x.id == r.id);
    if list().iter().any(|x| of(x) && !(private && is(x))) {
        // (when that can't be saved, the next upload looks again)
        let _ = change(|x| !of(x) || (private && is(x)), None);
    }
    private && list().iter().any(is)
}
