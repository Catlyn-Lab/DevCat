//! Which clones of a project's git remotes agents may use as the project's folder.
//!
//! A folder's `.git/config` says where it was cloned from, and whoever made the folder wrote it: an
//! unpacked archive can claim to be a clone of anything. So a remote alone opens nothing. The user
//! allows each clone once, in DevCat's window (`CloneApproval.tsx`), by its folder, its `origin`
//! and the project together: a changed remote, or the remote moved to another project, asks again.
//!
//! - `<data>/project-clones.json`: the answers, written by the window only.
//! - `<data>/clone-requests/`: one file per clone that waits for an answer, since the one that finds
//!   it is often `devcat mcp`, another process.
use crate::error::{AppError, AppResult};
use crate::models::Project;
use once_cell::sync::OnceCell;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Clones that wait for an answer at once; further ones aren't asked about until some are answered.
const WAITING_MAX: usize = 20;

static DIR: OnceCell<PathBuf> = OnceCell::new();
static LOCK: Mutex<()> = Mutex::new(());

pub fn init(data_dir: PathBuf) {
    let _ = DIR.set(data_dir);
}

/// A clone of one of a project's remotes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectClone {
    /// The repository's folder, links resolved.
    pub path: String,
    /// Its `origin` (`github.com/acme/shop`).
    pub remote: String,
    /// The project's id.
    pub project: String,
}

/// The clones DevCat knows, by the user's answer.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Clones {
    pub allowed: Vec<ProjectClone>,
    pub refused: Vec<ProjectClone>,
    /// Not in the file: read from the requests.
    #[serde(skip_deserializing)]
    pub waiting: Vec<ProjectClone>,
}

fn read(dir: &Path) -> Clones {
    std::fs::read(dir.join("project-clones.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn requests(dir: &Path) -> PathBuf {
    dir.join("clone-requests")
}

fn request_file(dir: &Path, c: &ProjectClone) -> PathBuf {
    let hash = Sha256::digest(format!("{}\n{}\n{}", c.path, c.remote, c.project));
    requests(dir).join(format!("{}.json", hex::encode(&hash[..16])))
}

fn waiting(dir: &Path) -> Vec<ProjectClone> {
    let Ok(files) = std::fs::read_dir(requests(dir)) else { return vec![] };
    let mut out: Vec<ProjectClone> = files.flatten().filter_map(|f| serde_json::from_slice(&std::fs::read(f.path()).ok()?).ok()).collect();
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// Whether the user allowed `c`. One they haven't answered yet is put to them.
pub fn allowed(c: &ProjectClone) -> bool {
    DIR.get().is_some_and(|d| allowed_in(d, c))
}

fn allowed_in(dir: &Path, c: &ProjectClone) -> bool {
    let known = read(dir);
    if known.allowed.contains(c) {
        return true;
    }
    if !known.refused.contains(c) {
        let file = request_file(dir, c);
        if !file.exists() && waiting(dir).len() < WAITING_MAX && std::fs::create_dir_all(requests(dir)).is_ok() && serde_json::to_vec(c).is_ok_and(|b| std::fs::write(&file, b).is_ok()) {
            changed();
        }
    }
    false
}

/// Tells the windows to read the list again.
fn changed() {
    crate::events::emit("project-clones", ());
}

fn answer(dir: &Path, c: &ProjectClone, allow: Option<bool>) -> AppResult<()> {
    let _g = LOCK.lock();
    let mut known = read(dir);
    known.allowed.retain(|x| x != c);
    known.refused.retain(|x| x != c);
    match allow {
        Some(true) => known.allowed.push(c.clone()),
        Some(false) => known.refused.push(c.clone()),
        None => {}
    }
    known.waiting.clear();
    let path = dir.join("project-clones.json");
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(&known)?)?;
    std::fs::rename(tmp, path)?;
    let _ = std::fs::remove_file(request_file(dir, c));
    Ok(())
}

/// The clone `dir` is in, if its `origin` is a remote of one of `projects`.
pub fn find<'a>(projects: &'a [Project], dir: &Path) -> Option<(&'a Project, ProjectClone)> {
    if projects.iter().all(|p| p.remotes.as_ref().is_none_or(Vec::is_empty)) {
        return None;
    }
    let dir = std::fs::canonicalize(dir).ok()?;
    let repo = dir.ancestors().find(|a| a.join(".git").exists())?;
    let remote = crate::memory::sync::plan::git_origin(repo)?;
    let p = projects.iter().find(|p| p.remotes.as_ref().is_some_and(|r| r.contains(&remote)))?;
    let root = main_worktree(repo).unwrap_or_else(|| repo.to_path_buf());
    Some((p, ProjectClone { path: root.to_str()?.to_string(), remote, project: p.id.clone() }))
}

/// The clone a linked worktree (`git worktree add`) belongs to, so allowing the clone covers its
/// worktrees. Only on the word of the clone itself: its own `.git/worktrees/<name>/gitdir` must name
/// this folder. (The folder's `.git` file could point anywhere.)
fn main_worktree(repo: &Path) -> Option<PathBuf> {
    let dot = repo.join(".git");
    // a file of its own: a link to a worktree's `.git` file would pass the check below as that worktree
    if !std::fs::symlink_metadata(&dot).is_ok_and(|m| m.is_file()) {
        return None;
    }
    let text = std::fs::read_to_string(&dot).ok()?;
    let git_dir = std::fs::canonicalize(repo.join(text.trim().strip_prefix("gitdir:")?.trim())).ok()?;
    let worktrees = git_dir.parent().filter(|p| p.ends_with(".git/worktrees"))?;
    let back = std::fs::read_to_string(git_dir.join("gitdir")).ok()?;
    if std::fs::canonicalize(git_dir.join(back.trim())).ok()? != std::fs::canonicalize(&dot).ok()? {
        return None;
    }
    let root = worktrees.parent()?.parent()?.to_path_buf();
    // the config the origin was read from is the clone's
    let common = std::fs::canonicalize(git_dir.join(std::fs::read_to_string(git_dir.join("commondir")).ok()?.trim())).ok()?;
    (common == root.join(".git")).then_some(root)
}

// ---------- commands (the window's only)

/// The clones that wait for the user, and the ones they answered.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn project_clones() -> AppResult<Clones> {
    let Some(dir) = DIR.get() else { return Ok(Clones::default()) };
    let known = read(dir);
    let waiting = waiting(dir).into_iter().filter(|c| !known.allowed.contains(c) && !known.refused.contains(c)).collect();
    Ok(Clones { waiting, ..known })
}

/// The user's answer for one clone; `None` forgets it, so DevCat asks again.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn project_clone_answer(clone: ProjectClone, allow: Option<bool>) -> AppResult<()> {
    answer(DIR.get().ok_or_else(|| AppError::msg("DevCat isn't ready yet"))?, &clone, allow)?;
    changed();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("devcat-clones-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::canonicalize(d).unwrap()
    }

    fn repo(dir: &Path, config: &str) {
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(dir.join(".git/config"), config).unwrap();
    }

    const ORIGIN: &str = "[remote \"origin\"]\n\turl = git@github.com:Acme/Shop.git\n";

    fn shop() -> Vec<Project> {
        vec![Project { id: "shop".into(), name: "Shop".into(), remotes: Some(vec!["github.com/acme/shop".into()]), ..Default::default() }]
    }

    #[test]
    fn a_clone_counts_only_once_the_user_allowed_that_folder() {
        let base = tmp();
        let (data, mine, evil) = (base.join("data"), base.join("mine"), base.join("evil"));
        std::fs::create_dir_all(&data).unwrap();
        repo(&mine, ORIGIN);
        repo(&evil, ORIGIN);
        // one inside an allowed clone is a clone of its own
        repo(&mine.join("vendor/evil"), ORIGIN);
        let projects = shop();
        let at = |d: &Path| find(&projects, d).unwrap().1;
        assert!(!allowed_in(&data, &at(&mine)) && !allowed_in(&data, &at(&mine)));
        assert_eq!(waiting(&data), [at(&mine)], "asked about once");
        answer(&data, &at(&mine), Some(true)).unwrap();
        assert!(allowed_in(&data, &at(&mine)) && waiting(&data).is_empty());
        std::fs::create_dir_all(mine.join("src")).unwrap();
        assert!(allowed_in(&data, &at(&mine.join("src"))));
        assert!(!allowed_in(&data, &at(&evil)) && !allowed_in(&data, &at(&mine.join("vendor/evil"))));
        // refused: not asked about again, until it's forgotten
        answer(&data, &at(&evil), Some(false)).unwrap();
        assert!(!allowed_in(&data, &at(&evil)) && !waiting(&data).contains(&at(&evil)));
        answer(&data, &at(&evil), None).unwrap();
        assert!(!allowed_in(&data, &at(&evil)) && waiting(&data).contains(&at(&evil)));
        // the remote moved to another project
        let moved = vec![Project { id: "other".into(), ..projects[0].clone() }];
        assert!(!allowed_in(&data, &find(&moved, &mine).unwrap().1));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn only_origin_counts() {
        let base = tmp();
        repo(&base, "[remote \"upstream\"]\n\turl = git@github.com:acme/shop.git\n");
        assert!(find(&shop(), &base).is_none());
        repo(&base, "[remote \"upstream\"]\n\turl = git@github.com:acme/shop.git\n[remote \"origin\"]\n\turl = git@github.com:me/fork.git\n");
        assert!(find(&shop(), &base).is_none());
        repo(&base, ORIGIN);
        assert_eq!(find(&shop(), &base).unwrap().1.path, base.to_str().unwrap());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_worktree_counts_as_its_clone_only_if_the_clone_says_so() {
        let base = tmp();
        let (main, tree, evil) = (base.join("main"), base.join("tree"), base.join("evil"));
        repo(&main, ORIGIN);
        let registered = main.join(".git/worktrees/tree");
        for d in [&registered, &tree, &evil] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(registered.join("commondir"), "../..\n").unwrap();
        std::fs::write(registered.join("gitdir"), format!("{}\n", tree.join(".git").display())).unwrap();
        for d in [&tree, &evil] {
            std::fs::write(d.join(".git"), format!("gitdir: {}\n", registered.display())).unwrap();
        }
        let root = |d: &Path| find(&shop(), d).unwrap().1.path;
        assert_eq!(root(&tree), main.to_str().unwrap());
        assert_eq!(root(&evil), evil.to_str().unwrap(), "it only points at the clone");
        #[cfg(unix)]
        {
            std::fs::remove_file(evil.join(".git")).unwrap();
            std::os::unix::fs::symlink(tree.join(".git"), evil.join(".git")).unwrap();
            assert_eq!(root(&evil), evil.to_str().unwrap(), "a link to the worktree's .git file isn't that worktree");
            std::fs::remove_file(evil.join(".git")).unwrap();
        }
        // its own made-up worktree folder that names the clone as the common one
        let fake = evil.join("x/.git/worktrees/e");
        std::fs::create_dir_all(&fake).unwrap();
        std::fs::write(fake.join("commondir"), main.join(".git").to_str().unwrap()).unwrap();
        std::fs::write(fake.join("gitdir"), evil.join(".git").to_str().unwrap()).unwrap();
        std::fs::write(evil.join(".git"), format!("gitdir: {}", fake.display())).unwrap();
        assert_eq!(root(&evil), evil.to_str().unwrap());
        let _ = std::fs::remove_dir_all(base);
    }
}
