//! Git for a paired device: what changed in a project, the diff of one file, commit and push.
//! The phone's Git page (`mobile/src/screens/git.tsx`). Rules:
//!
//! - Reading (`git_repos`, `git_state`, `git_file_diff`) is for every paired device, like the files
//!   themselves; `git_commit` and `git_push` are in `dispatch::WRITES`.
//! - Folders on SSH hosts stay on the computer, and the private places of `paths.rs` stay closed: the
//!   folder, the repository it is in and each file are checked.
//! - A commit takes the files the user ticked, never "what is staged": each must be a changed file of
//!   the repository now, unchanged since the user looked (`stamp`). It has what `git_file_diff` shows.
//!   It's made in an index of its own (`OwnIndex`), by exact paths: `git add` and `commit --only` take
//!   what a path matches (a folder of that name, a file made again after it was removed from Git).
//! - A push sends one branch to the branch of the same name on one remote. No force, no tags, no
//!   refspec from the phone. (`git push` alone follows the user's `push.default`, which can be another
//!   branch: one made from `origin/main` often tracks `origin/main`.)
//! - Commit and push name the branch and the commit (and the remote) the user saw. An agent may have
//!   switched the branch or committed since: then nothing is done.
//! - Nothing here discards work, and no other Git command is offered.
use super::dispatch::{CallResult, arg, expand_home, local_folder};
use super::paths;
use crate::claude::GitFile;
use crate::claude::git::{GitOut, ParsedStatus, Repo, VERSION_CAP, git_command, git_error, git_exec, git_ok, git_raw, has_head, invalidate_cache, parse_status_v2, repo_root};
use crate::error::{AppError, AppResult};
use crate::gitx::commands::{git_repos, operation_of, remote_names, run_network};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};
use tokio::io::AsyncWriteExt;

/// The calls this file serves.
pub const COMMANDS: &[&str] = &["git_repos", "git_state", "git_file_diff", "git_commit", "git_push"];

/// Changed files sent to a phone; `total` says how many there are.
const MAX_FILES: usize = 1000;
/// Bytes of one file's diff.
const MAX_DIFF: usize = 400 * 1024;
/// Commits listed as not pushed yet.
const MAX_COMMITS: usize = 30;
/// Hooks may take long; one that waits for a person at the computer must not stay forever.
const COMMIT_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Changed {
    path: String,
    old_path: Option<String>,
    /// "modified" | "new" | "deleted" | "renamed" | "conflict"
    kind: &'static str,
    additions: Option<u32>,
    deletions: Option<u32>,
    /// The file as it was when this was read (`stamp`): a commit sends it back.
    seen: String,
}

/// A file the user ticked.
#[derive(Debug, Deserialize)]
struct Picked {
    path: String,
    seen: String,
}

/// Where a push of the current branch goes.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PushTo {
    remote: String,
    branch: String,
    /// The remote has the branch (as of the last fetch or push).
    exists: bool,
    ahead: u32,
    behind: u32,
    /// The newest commits a push would send.
    commits: Vec<Value>,
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn err(e: impl std::fmt::Display) -> Value {
    json!(e.to_string())
}

/// The repository the call's folder is in, if a phone may open both.
async fn repository(args: &Value) -> Result<Option<PathBuf>, Value> {
    let cwd = local_folder(expand_home(&arg::<String>(args, "cwd")?))?;
    paths::check(&cwd).map_err(|e| json!(e))?;
    let Some(root) = repo_root(Path::new(&cwd)).await.map_err(err)? else { return Ok(None) };
    paths::check(&root.to_string_lossy()).map_err(|e| json!(e))?;
    Ok(Some(root))
}

async fn required(args: &Value) -> Result<PathBuf, Value> {
    repository(args).await?.ok_or_else(|| json!("This folder is not in a Git repository."))
}

/// The changed files as the phone gets them: one entry per path, each different from the last commit.
async fn status(root: &Path) -> AppResult<ParsedStatus> {
    let mut st = parse_status_v2(&git_ok(root, ["-c", "status.renames=true", "status", "--porcelain=v2", "--branch", "-z", "-uall"]).await?);
    st.files = one_per_path(std::mem::take(&mut st.files));
    Ok(st)
}

fn one_per_path(files: Vec<GitFile>) -> Vec<GitFile> {
    let mut out: Vec<GitFile> = Vec::with_capacity(files.len());
    let (loose, tracked): (Vec<_>, Vec<_>) = files.into_iter().partition(untracked);
    for mut f in tracked {
        if !renamed(&f) {
            f.old_path = None;
        }
        match (f.index.as_str(), f.worktree.as_str()) {
            // staged, then deleted: the last commit doesn't have it either
            ("A" | "C", "D") => continue,
            // renamed, then deleted: what's left is the old name's removal
            ("R", "D") => f = GitFile { path: f.old_path.take().unwrap_or(f.path), old_path: None, index: "D".into(), worktree: " ".into() },
            _ => {}
        }
        out.push(f);
    }
    // removed from Git but still on the disk: git lists it twice, as deleted and as untracked. A
    // commit has the removal. (The old name of a rename isn't listed, so a new file of that name is.)
    let known: std::collections::HashSet<String> = out.iter().map(|f| f.path.clone()).collect();
    // an untracked folder here is a repository of its own: adding it would make a broken submodule
    out.extend(loose.into_iter().filter(|f| !f.path.ends_with('/') && !known.contains(&f.path)));
    out
}

/// The file's size and time on the disk, "" when it isn't there.
fn stamp(root: &Path, path: &str) -> String {
    std::fs::symlink_metadata(root.join(path)).map_or(String::new(), |m| {
        let at = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
        format!("{}-{}", m.len(), at.as_nanos())
    })
}

/// The commit that is checked out; none before the first.
fn head(st: &ParsedStatus) -> Option<&str> {
    st.oid.as_deref().filter(|o| !o.starts_with('('))
}

fn branch(st: &ParsedStatus) -> Option<String> {
    st.head.clone().filter(|h| h != "(detached)")
}

fn renamed(f: &GitFile) -> bool {
    f.old_path.is_some() && (f.index == "R" || f.worktree == "R")
}

fn untracked(f: &GitFile) -> bool {
    f.index == "?" || f.worktree == "?"
}

fn kind(f: &GitFile) -> &'static str {
    let (i, w) = (f.index.as_str(), f.worktree.as_str());
    match (i, w) {
        ("U", _) | (_, "U") | ("A", "A") | ("D", "D") => "conflict",
        _ if renamed(f) => "renamed",
        (_, "D") | ("D", " ") => "deleted",
        ("?", _) | (_, "?") | ("A", _) | (_, "A") => "new",
        _ => "modified",
    }
}

/// What the files are compared with: the last commit, or nothing in a repository without one.
async fn base(root: &Path) -> AppResult<String> {
    if has_head(root).await? {
        return Ok("HEAD".into());
    }
    // the empty tree (stdin is empty), in the repository's own hash
    Ok(text(&git_ok(root, ["hash-object", "-t", "tree", "--stdin"]).await?).trim().to_string())
}

/// Every tracked file that differs from the last commit, with its lines added and removed (none for
/// a binary file).
async fn counts(root: &Path) -> AppResult<HashMap<String, Option<(u32, u32)>>> {
    let base = base(root).await?;
    let out = git_ok(root, ["diff", "--numstat", "-z", "-M", "--no-ext-diff", "--no-textconv", "--submodule=short", &base, "--"]).await?;
    let out = text(&out);
    let mut parts = out.split('\0');
    let mut all = HashMap::new();
    while let Some(l) = parts.next() {
        let mut p = l.splitn(3, '\t');
        let (Some(a), Some(d), Some(path)) = (p.next(), p.next(), p.next()) else { continue };
        let n = a.parse().ok().zip(d.parse().ok());
        // a rename: the old and the new name follow
        let path = if path.is_empty() {
            // (the old one may be a file of its own on the page: git status pairs renames otherwise)
            all.entry(parts.next().unwrap_or("").to_string()).or_insert(None);
            parts.next().unwrap_or("")
        } else {
            path
        };
        all.insert(path.to_string(), n);
    }
    Ok(all)
}

/// `None`: the repository has no remote.
async fn push_to(root: &Path, branch: &str) -> AppResult<Option<PushTo>> {
    let names = remote_names(&Repo::Local(root.to_path_buf())).await?;
    let own = text(&git_ok(root, ["for-each-ref", "--format=%(push:remotename)", &format!("refs/heads/{branch}")]).await?);
    let own = own.lines().next().unwrap_or("").trim();
    let Some(remote) = names.iter().find(|n| *n == own).or_else(|| names.iter().find(|n| *n == "origin")).or(names.first()).cloned() else {
        return Ok(None);
    };
    let there = format!("refs/remotes/{remote}/{branch}");
    let exists = git_raw(root, ["show-ref", "--verify", "-q", &there]).await?.code == 0;
    let mut to = PushTo { remote, branch: branch.to_string(), exists, ahead: 0, behind: 0, commits: vec![] };
    if !has_head(root).await? {
        return Ok(Some(to));
    }
    // a branch the remote doesn't have yet: the commits that are on none of its branches
    let range = if exists { vec![format!("{there}..HEAD")] } else { vec!["HEAD".into(), "--not".into(), format!("--remotes={}", to.remote)] };
    let count = |out: Vec<u8>| text(&out).trim().parse::<u32>().unwrap_or(0);
    let with = |first: &[&str]| first.iter().map(|s| s.to_string()).chain(range.iter().cloned()).chain(["--".to_string()]).collect::<Vec<_>>();
    to.ahead = count(git_ok(root, with(&["rev-list", "--count"])).await?);
    if exists {
        to.behind = count(git_ok(root, ["rev-list", "--count", &format!("HEAD..{there}"), "--"]).await?);
    }
    let log = git_ok(root, with(&["log", "--no-show-signature", &format!("-n{MAX_COMMITS}"), "--format=%h%x1f%s"])).await?;
    to.commits = text(&log).lines().filter_map(|l| l.split_once('\x1f')).map(|(short, subject)| json!({ "short": short, "subject": subject })).collect();
    Ok(Some(to))
}

async fn state(root: &Path) -> AppResult<Value> {
    let st = status(root).await?;
    let counts = counts(root).await?;
    // (a change that was staged and then undone in the file is none)
    let differ: Vec<&GitFile> = st.files.iter().filter(|f| untracked(f) || kind(f) == "conflict" || counts.contains_key(&f.path)).collect();
    let files: Vec<Changed> = differ
        .iter()
        .take(MAX_FILES)
        .filter(|f| changed(root, &st, &f.path).is_ok())
        .map(|f| {
            let n = counts.get(&f.path).copied().flatten();
            Changed { path: f.path.clone(), old_path: f.old_path.clone(), kind: kind(f), additions: n.map(|n| n.0), deletions: n.map(|n| n.1), seen: stamp(root, &f.path) }
        })
        .collect();
    let total = if differ.len() > MAX_FILES { differ.len() } else { files.len() };
    let branch = branch(&st);
    let push = match &branch {
        Some(b) => push_to(root, b).await?,
        None => None,
    };
    Ok(json!({
        "root": root.to_string_lossy(),
        "branch": branch,
        "head": head(&st),
        "files": files,
        "total": total,
        // "merge", "rebase"…: one that isn't finished
        "operation": operation_of(&Repo::Local(root.to_path_buf())).await?,
        "push": push,
    }))
}

/// The changed file `path` (as `git_state` names it), if a phone may open it.
fn changed<'a>(root: &Path, st: &'a ParsedStatus, path: &str) -> Result<&'a GitFile, Value> {
    let f = st.files.iter().find(|f| f.path == path).ok_or_else(|| json!(format!("{path} has no changes any more. Refresh the page.")))?;
    for p in [Some(&f.path), f.old_path.as_ref()].into_iter().flatten() {
        paths::check(&root.join(p).to_string_lossy()).map_err(|e| json!(e))?;
    }
    Ok(f)
}

/// The file against the last commit, as a unified diff: what a commit of it would have.
async fn file_diff(root: &Path, f: &GitFile) -> AppResult<Value> {
    let mut out = if untracked(f) {
        if std::fs::symlink_metadata(root.join(&f.path)).is_ok_and(|m| m.len() > VERSION_CAP) {
            return Ok(json!({ "text": "", "cut": true }));
        }
        let d = git_raw(root, ["diff", "--no-color", "--no-ext-diff", "--no-textconv", "--no-index", "--", "/dev/null", &f.path]).await?;
        // --no-index exits 1 when the files differ
        if d.code > 1 || d.code < 0 {
            return Err(git_error(&d));
        }
        d.stdout
    } else {
        let base = base(root).await?;
        let mut args = vec!["--literal-pathspecs", "diff", "--no-color", "--no-ext-diff", "--no-textconv", "--submodule=short", "-M", &base, "--", &f.path];
        args.extend(f.old_path.as_deref());
        git_ok(root, args).await?
    };
    let cut = out.len() > MAX_DIFF;
    if cut {
        let end = out[..MAX_DIFF].iter().rposition(|b| *b == b'\n').unwrap_or(MAX_DIFF);
        out.truncate(end);
    }
    Ok(json!({ "text": text(&out), "cut": cut }))
}

/// The branch checked out now, if it and its commit are what the user saw.
fn as_seen(st: &ParsedStatus, seen: &str, at: Option<&str>) -> Result<String, Value> {
    match branch(st) {
        None => Err(json!("No branch is checked out (detached HEAD). Check out a branch first.")),
        Some(b) if b != seen => Err(json!(format!("The branch is now {b}, not {seen}. Look at the changes again."))),
        Some(_) if head(st) != at => Err(json!("There are new commits since you looked. Look at them first, then try again.")),
        Some(b) => Ok(b),
    }
}

/// The repository's index, locked as git does it: until it's dropped, no other git changes it.
struct Locked {
    index: PathBuf,
    lock: PathBuf,
}

impl Locked {
    async fn new(root: &Path) -> Result<Self, Value> {
        let index = git_dir(root).await.map_err(err)?.join("index");
        let lock = index.with_extension("lock");
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&lock) {
            Ok(_) => Ok(Self { index, lock }),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(json!("Another Git command is working in this repository. Try again in a moment.")),
            Err(e) => Err(err(e)),
        }
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.lock);
    }
}

async fn git_dir(root: &Path) -> AppResult<PathBuf> {
    Ok(PathBuf::from(text(&git_ok(root, ["rev-parse", "--absolute-git-dir"]).await?).trim()))
}

/// An index next to the repository's, for one commit; the files are removed when it's dropped.
struct OwnIndex(PathBuf);

impl OwnIndex {
    /// A copy of the repository's (none before its first `git add`). With its time: git reads a file
    /// again that changed in the same moment as the index was written.
    fn copy(index: &Path) -> AppResult<Self> {
        let own = Self(index.with_file_name(format!("devcat-index-{}", uuid::Uuid::new_v4())));
        if index.exists() {
            std::fs::copy(index, &own.0)?;
            std::fs::OpenOptions::new().write(true).open(&own.0)?.set_modified(std::fs::metadata(index)?.modified()?)?;
        }
        Ok(own)
    }
    /// With what the last commit has.
    async fn new(root: &Path, index: &Path) -> AppResult<Self> {
        // from a copy: what git knows about unchanged files saves reading them all again
        let own = Self::copy(index)?;
        if has_head(root).await? {
            own.ok(root, &["read-tree", "--reset", "HEAD"]).await?;
        } else {
            own.ok(root, &["read-tree", "--empty"]).await?;
        }
        Ok(own)
    }
    fn env(&self) -> [(&'static str, String); 2] {
        [("GIT_INDEX_FILE", self.0.to_string_lossy().into_owned()), ("GIT_EDITOR", "true".into())]
    }
    async fn run(&self, root: &Path, args: &[&str]) -> AppResult<GitOut> {
        git_exec(root, args, &self.env(), Some(COMMIT_TIMEOUT)).await
    }
    async fn ok(&self, root: &Path, args: &[&str]) -> AppResult<()> {
        let out = self.run(root, args).await?;
        if out.code == 0 { Ok(()) } else { Err(git_error(&out)) }
    }
}

impl Drop for OwnIndex {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        let _ = std::fs::remove_file(self.0.with_extension("lock"));
    }
}

/// `git update-index`, with its list on stdin: each path there is exactly that path.
async fn update_index(root: &Path, own: &OwnIndex, args: &[&str], list: Vec<u8>) -> AppResult<()> {
    if list.is_empty() {
        return Ok(());
    }
    let mut cmd = git_command(root);
    cmd.arg("update-index").args(args).envs(own.env()).stdin(std::process::Stdio::piped());
    let mut child = cmd.spawn()?;
    let mut stdin = child.stdin.take();
    let write = async move {
        if let Some(i) = stdin.as_mut() {
            let _ = i.write_all(&list).await; // (git's own message says why it stopped reading)
        }
    };
    let (_, out) = tokio::join!(write, child.wait_with_output());
    let out = out?;
    if !out.status.success() {
        return Err(AppError::msg(text(&out.stderr).trim().to_string()));
    }
    Ok(())
}

fn list<'a>(paths: impl Iterator<Item = &'a str>) -> Vec<u8> {
    paths.flat_map(|p| p.bytes().chain([0])).collect()
}

/// After a commit made in an index of its own: the repository's index gets what the commit changed
/// (as the hooks left it). Whatever else is staged stays so.
/// `before`: what was checked out before (a hook may have made a commit of its own on top).
async fn take_over(root: &Path, locked: &Locked, before: &str) -> AppResult<()> {
    let out = text(&git_ok(root, ["diff-tree", "-r", "-z", "--no-renames", before, "HEAD"]).await?);
    let mut parts = out.split('\0');
    let (mut gone, mut now) = (vec![], vec![]);
    while let (Some(meta), Some(path)) = (parts.next(), parts.next()) {
        // ":<old mode> <mode> <old hash> <hash> <letter>"
        let m: Vec<&str> = meta.split(' ').collect();
        let (Some(mode), Some(hash)) = (m.get(1), m.get(3)) else { continue };
        let to = if *mode == "000000" { &mut gone } else { &mut now };
        to.extend(format!("{} {hash}\t{path}\0", if *mode == "000000" { "0" } else { mode }).bytes());
    }
    gone.extend(now);
    let next = OwnIndex::copy(&locked.index)?;
    update_index(root, &next, &["-z", "--index-info"], gone).await?;
    std::fs::rename(&next.0, &locked.index)?;
    Ok(())
}

/// The full hash of the new commit.
async fn commit(root: &Path, seen: &str, at: Option<&str>, message: &str, picked: &[Picked]) -> CallResult {
    if message.trim().is_empty() {
        return Err(json!("Write a commit message."));
    }
    if picked.is_empty() {
        return Err(json!("Select the files to commit."));
    }
    let locked = Locked::new(root).await?;
    let st = status(root).await.map_err(err)?;
    as_seen(&st, seen, at)?;
    if let Some(op) = operation_of(&Repo::Local(root.to_path_buf())).await.map_err(err)? {
        return Err(json!(format!("A {op} is not finished in this repository. Finish it on the computer first.")));
    }
    let (mut gone, mut now) = (vec![], vec![]);
    for p in picked {
        let f = changed(root, &st, &p.path)?;
        if stamp(root, &f.path) != p.seen {
            return Err(json!(format!("{} changed since you looked. Look at it again, then commit.", f.path)));
        }
        match kind(f) {
            "conflict" => return Err(json!(format!("{} has conflicts. Resolve them first.", f.path))),
            "deleted" => gone.push(f.path.as_str()),
            _ => now.push(f.path.as_str()),
        }
        // a rename is both: the new name and the old one's removal
        gone.extend(f.old_path.as_deref());
    }
    let before = match at {
        Some(oid) => oid.to_string(),
        None => base(root).await.map_err(err)?,
    };
    let own = OwnIndex::new(root, &locked.index).await.map_err(err)?;
    update_index(root, &own, &["-z", "--force-remove", "--stdin"], list(gone.into_iter())).await.map_err(err)?;
    update_index(root, &own, &["-z", "--add", "--stdin"], list(now.into_iter())).await.map_err(err)?;
    if own.run(root, &["diff", "--cached", "--quiet", "--no-ext-diff"]).await.map_err(err)?.code == 0 {
        return Err(json!("These files have no changes to commit any more."));
    }
    let done = own.run(root, &["commit", "-q", "-m", message.trim()]).await.map_err(err)?;
    invalidate_cache();
    if done.code != 0 {
        // a hook may explain itself on stdout
        let said = text(&done.stdout);
        return Err(if done.stderr.trim().is_empty() && !said.trim().is_empty() { json!(said.trim()) } else { err(git_error(&done)) });
    }
    // it's committed, whatever comes after
    if let Err(e) = take_over(root, &locked, &before).await {
        eprintln!("git: the index after a phone's commit: {e}");
    }
    let sha = git_ok(root, ["rev-parse", "HEAD"]).await.map_err(err)?;
    Ok(json!(text(&sha).trim()))
}

async fn push(root: &Path, seen: &str, at: Option<&str>, remote: &str) -> CallResult {
    let st = status(root).await.map_err(err)?;
    let b = as_seen(&st, seen, at)?;
    let commit = at.ok_or_else(|| json!("There is no commit to push yet."))?;
    let to = push_to(root, &b).await.map_err(err)?.ok_or_else(|| json!("This repository has no remote to push to."))?;
    if to.remote != remote {
        return Err(json!(format!("This branch is now pushed to {}, not {remote}. Look at it again.", to.remote)));
    }
    // the commit itself, not the branch: it may move on meanwhile
    let refspec = format!("{commit}:refs/heads/{b}");
    let args = ["push", "--no-follow-tags", "--no-recurse-submodules", &to.remote, &refspec].map(String::from).to_vec();
    // (git's words may have the remote's address, and an address may have a login)
    let hide = devcat_harness::tools::chat_search::redact;
    let said = run_network(&Repo::Local(root.to_path_buf()), args).await.map_err(|e| json!(hide(&e.to_string())))?;
    if st.upstream.is_none() {
        // (not possible in a clone of a single branch; the push is done all the same)
        let _ = git_raw(root, ["branch", "-q", &format!("--set-upstream-to={}/{b}", to.remote), &b]).await;
    }
    Ok(json!(hide(&said)))
}

pub async fn call(cmd: &str, args: &Value) -> CallResult {
    match cmd {
        "git_repos" => {
            let dir = local_folder(expand_home(&arg::<String>(args, "cwd")?))?;
            paths::check(&dir).map_err(|e| json!(e))?;
            let mut all = git_repos(dir, None).await.map_err(err)?;
            all.retain(|r| paths::check(&r.path).is_ok());
            Ok(json!(all))
        }
        "git_state" => match repository(args).await? {
            Some(root) => state(&root).await.map_err(err),
            None => Ok(Value::Null),
        },
        "git_file_diff" => {
            let root = required(args).await?;
            let st = status(&root).await.map_err(err)?;
            file_diff(&root, changed(&root, &st, &arg::<String>(args, "path")?)?).await.map_err(err)
        }
        "git_commit" => {
            let root = required(args).await?;
            let head: Option<String> = arg(args, "head")?;
            commit(&root, &arg::<String>(args, "branch")?, head.as_deref(), &arg::<String>(args, "message")?, &arg::<Vec<Picked>>(args, "files")?).await
        }
        "git_push" => {
            let head: Option<String> = arg(args, "head")?;
            push(&required(args).await?, &arg::<String>(args, "branch")?, head.as_deref(), &arg::<String>(args, "remote")?).await
        }
        _ => Err(json!(format!("Unknown Git call: {cmd}"))),
    }
}

/// The audit log's line for one of these calls.
pub fn audit(cmd: &str, args: &Value) -> Option<String> {
    let s = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("");
    let cwd = args.get("cwd").and_then(Value::as_str)?;
    Some(match cmd {
        "git_file_diff" => format!("{cwd}: {}", s("path")),
        "git_commit" => {
            let subject: String = s("message").trim().lines().next().unwrap_or("").chars().take(100).collect();
            format!("{cwd}: {} file(s) to {}, \"{subject}\"", args.get("files").and_then(Value::as_array).map_or(0, Vec::len), s("branch"))
        }
        "git_push" => format!("{cwd}: {} to {}", s("branch"), s("remote")),
        _ => cwd.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::super::dispatch;
    use super::super::server::Client;
    use super::*;
    use crate::claude::git::tests::TempRepo;

    async fn phone(access: &str, cmd: &str, args: Value) -> CallResult {
        dispatch::call(&Client::for_test(access, "android", "app"), cmd, &args).await
    }

    fn repo(name: &str) -> TempRepo {
        let r = TempRepo::new(name);
        r.write("a.txt", "one\ntwo\n");
        r.write("old name.txt", "a\nb\nc\nd\ne\nf\n");
        r.write("gone.txt", "x\n");
        r.git(&["add", "-A"]);
        r.git(&["commit", "-q", "-m", "first"]);
        r
    }

    fn of<'a>(state: &'a Value, path: &str) -> &'a Value {
        state["files"].as_array().unwrap().iter().find(|f| f["path"] == path).unwrap_or_else(|| panic!("{path} in {state}"))
    }

    #[tokio::test]
    async fn a_phone_sees_what_changed() {
        let r = repo("phone-state");
        r.write("a.txt", "one\n2\nthree\n");
        r.write("new/n.txt", "n\n");
        r.git(&["mv", "old name.txt", "new name.txt"]);
        std::fs::remove_file(r.dir.join("gone.txt")).unwrap();
        let s = phone("readonly", "git_state", json!({ "cwd": r.cwd() })).await.unwrap();
        assert_eq!((&s["branch"], &s["total"], &s["push"], &s["operation"]), (&json!("main"), &json!(4), &Value::Null, &Value::Null));
        assert_eq!((&of(&s, "a.txt")["kind"], &of(&s, "a.txt")["additions"], &of(&s, "a.txt")["deletions"]), (&json!("modified"), &json!(2), &json!(1)));
        assert_eq!(of(&s, "new/n.txt")["kind"], "new");
        assert_eq!(of(&s, "gone.txt")["kind"], "deleted");
        assert_eq!((&of(&s, "new name.txt")["kind"], &of(&s, "new name.txt")["oldPath"]), (&json!("renamed"), &json!("old name.txt")));

        let d = |p: &str| phone("readonly", "git_file_diff", json!({ "cwd": r.cwd(), "path": p }));
        assert!(d("a.txt").await.unwrap()["text"].as_str().unwrap().contains("-two\n+2\n+three"));
        assert!(d("new/n.txt").await.unwrap()["text"].as_str().unwrap().contains("+n"));
        assert!(d("new name.txt").await.unwrap()["text"].as_str().unwrap().contains("rename from old name.txt"));
        // only a changed file of this repository
        for p in ["../a.txt", "/etc/hosts", ".git/config", "", "."] {
            assert!(d(p).await.is_err(), "{p}");
        }
        // staged and unstaged parts together: what a commit of the file has
        r.git(&["add", "a.txt"]);
        r.write("a.txt", "one\n2\nthree\nfour\n");
        assert!(d("a.txt").await.unwrap()["text"].as_str().unwrap().contains("+2\n+three\n+four"));
        r.write("big.txt", &"line of text\n".repeat(60_000));
        let big = d("big.txt").await.unwrap();
        assert!(big["cut"] == true && big["text"].as_str().unwrap().len() <= MAX_DIFF);

        let plain = std::env::temp_dir().join(format!("devcat-plain-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&plain).unwrap();
        assert_eq!(phone("full", "git_state", json!({ "cwd": plain.to_string_lossy() })).await.unwrap(), Value::Null);
        let _ = std::fs::remove_dir_all(&plain);
    }

    async fn look(r: &TempRepo) -> Value {
        phone("full", "git_state", json!({ "cwd": r.cwd() })).await.unwrap()
    }

    /// Commit `paths` as the state `s` showed them.
    async fn commit_seen(r: &TempRepo, s: &Value, paths: &[&str]) -> CallResult {
        let files: Vec<Value> = paths.iter().map(|p| json!({ "path": p, "seen": s["files"].as_array().unwrap().iter().find(|f| f["path"] == *p).map_or(json!(""), |f| f["seen"].clone()) })).collect();
        phone("full", "git_commit", json!({ "cwd": r.cwd(), "branch": s["branch"], "head": s["head"], "message": "from the phone", "files": files })).await
    }

    fn committed(r: &TempRepo) -> String {
        r.git(&["show", "--name-status", "--no-renames", "--format=", "HEAD"]).trim().replace('\t', " ").replace('\n', ", ")
    }

    fn left_over(r: &TempRepo) -> usize {
        std::fs::read_dir(r.dir.join(".git")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("devcat-index")).count()
    }

    /// What `git add` or `commit --only` would take by a path that isn't what the page shows.
    #[tokio::test]
    async fn a_commit_has_what_the_page_shows() {
        // removed from Git, kept on the disk with a new secret, ignored or not
        for ignored in [true, false] {
            let r = repo("phone-untrack");
            r.write(".env", "KEY=old\n");
            r.git(&["add", "-A"]);
            r.git(&["commit", "-q", "-m", "oops"]);
            r.git(&["rm", "-q", "--cached", ".env"]);
            r.write(".env", "KEY=new-secret\n");
            if ignored {
                std::fs::write(r.dir.join(".git/info/exclude"), ".env\n").unwrap();
            }
            let s = look(&r).await;
            assert_eq!((&s["total"], &of(&s, ".env")["kind"]), (&json!(1), &json!("deleted")), "{s}");
            commit_seen(&r, &s, &[".env"]).await.unwrap();
            assert_eq!(committed(&r), "D .env");
            assert_eq!(std::fs::read_to_string(r.dir.join(".env")).unwrap(), "KEY=new-secret\n");
        }

        // a new file with the old name of a renamed one isn't ticked with it
        let r = repo("phone-reborn");
        r.git(&["mv", "old name.txt", "c.txt"]);
        r.write("old name.txt", "something else\n");
        let s = look(&r).await;
        assert_eq!((&of(&s, "c.txt")["kind"], &of(&s, "old name.txt")["kind"]), (&json!("renamed"), &json!("new")));
        assert_eq!((&of(&s, "c.txt")["additions"], &of(&s, "c.txt")["deletions"]), (&json!(0), &json!(0)));
        commit_seen(&r, &s, &["c.txt"]).await.unwrap();
        assert_eq!(committed(&r), "A c.txt, D old name.txt");
        assert_eq!(r.git(&["status", "--porcelain"]).trim(), "?? \"old name.txt\"");

        // a file that became a folder
        let r = repo("phone-folder");
        std::fs::remove_file(r.dir.join("a.txt")).unwrap();
        r.write("a.txt/secret.txt", "s\n");
        let s = look(&r).await;
        assert!(commit_seen(&r, &s, &["a.txt/secret.txt"]).await.is_err());
        commit_seen(&r, &s, &["a.txt"]).await.unwrap();
        assert_eq!(committed(&r), "D a.txt");
        let s = look(&r).await;
        commit_seen(&r, &s, &["a.txt/secret.txt"]).await.unwrap();
        assert_eq!(committed(&r), "A a.txt/secret.txt");
        assert_eq!((r.git(&["status", "--porcelain"]).as_str(), left_over(&r)), ("", 0));
    }

    #[tokio::test]
    async fn staged_work_is_never_lost() {
        let r = repo("phone-staged");
        r.write("only-staged.txt", "the only copy\n");
        r.git(&["add", "only-staged.txt"]);
        std::fs::remove_file(r.dir.join("only-staged.txt")).unwrap();
        r.git(&["mv", "old name.txt", "moved.txt"]);
        std::fs::remove_file(r.dir.join("moved.txt")).unwrap();
        // staged, and undone in the file: nothing to commit
        r.write("gone.txt", "y\n");
        r.git(&["add", "gone.txt"]);
        r.write("gone.txt", "x\n");
        r.write("a.txt", "new\n");
        let s = look(&r).await;
        let shown: Vec<_> = s["files"].as_array().unwrap().iter().map(|f| (f["path"].as_str().unwrap(), f["kind"].as_str().unwrap())).collect();
        assert_eq!(shown, [("a.txt", "modified"), ("old name.txt", "deleted")], "{s}");
        commit_seen(&r, &s, &["a.txt", "old name.txt"]).await.unwrap();
        assert_eq!(committed(&r), "M a.txt, D old name.txt");
        assert_eq!(r.git(&["show", ":only-staged.txt"]), "the only copy\n");
    }

    #[tokio::test]
    async fn what_changed_since_the_user_looked_is_not_committed_or_pushed() {
        let r = repo("phone-stale");
        let there = TempRepo::new("phone-stale-remote");
        there.git(&["config", "core.bare", "true"]);
        r.git(&["remote", "add", "origin", &there.cwd()]);
        r.write("a.txt", "seen\n");
        let s = look(&r).await;
        r.write("a.txt", "not seen yet\n");
        assert!(commit_seen(&r, &s, &["a.txt"]).await.unwrap_err().as_str().unwrap().contains("changed since you looked"));
        // an agent commits
        r.git(&["commit", "-q", "-am", "an agent's"]);
        r.write("new.txt", "n\n");
        let push = |head: Value| phone("full", "git_push", json!({ "cwd": r.cwd(), "branch": "main", "head": head, "remote": "origin" }));
        assert!(commit_seen(&r, &s, &["a.txt"]).await.is_err());
        for head in [s["head"].clone(), Value::Null, json!("main"), json!("--all")] {
            assert!(push(head).await.unwrap_err().as_str().unwrap().contains("new commits since"));
        }
        assert!(there.git(&["for-each-ref"]).is_empty());
        // tags stay here, whatever the user's config
        r.git(&["config", "push.followTags", "true"]);
        r.git(&["tag", "-a", "v1", "-m", "v1"]);
        push(look(&r).await["head"].clone()).await.unwrap();
        assert!(there.git(&["for-each-ref"]).trim().ends_with("refs/heads/main"));
        assert_eq!(r.git(&["rev-parse", "--abbrev-ref", "@{u}"]).trim(), "origin/main");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn hooks_run_and_what_they_format_stays() {
        use std::os::unix::fs::PermissionsExt;
        let r = repo("phone-hooks");
        let hook = r.dir.join(".git/hooks/pre-commit");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        let set = |body: &str| {
            std::fs::write(&hook, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        r.write("a.txt", "ugly\n");
        r.write("other.txt", "staged\n");
        r.git(&["add", "other.txt"]);
        set("echo 'the linter says no'; exit 1");
        let s = look(&r).await;
        assert_eq!(commit_seen(&r, &s, &["a.txt"]).await.unwrap_err(), "the linter says no");
        assert_eq!(r.git(&["status", "--porcelain"]), " M a.txt\nA  other.txt\n");
        set("echo pretty > a.txt; git add a.txt");
        commit_seen(&r, &s, &["a.txt"]).await.unwrap();
        assert_eq!((r.git(&["show", "HEAD:a.txt"]).as_str(), committed(&r).as_str()), ("pretty\n", "M a.txt"));
        assert_eq!((r.git(&["status", "--porcelain"]).as_str(), left_over(&r)), ("A  other.txt\n", 0));
    }

    #[tokio::test]
    async fn the_index_follows_every_commit() {
        let r = repo("phone-index");
        // another git is at work: nothing is committed, and its lock stays
        r.write("a.txt", "mine\n");
        r.write("new.txt", "n\n");
        let s = look(&r).await;
        std::fs::write(r.dir.join(".git/index.lock"), "").unwrap();
        assert!(commit_seen(&r, &s, &["a.txt", "new.txt"]).await.unwrap_err().as_str().unwrap().contains("Another Git command"));
        assert!(r.dir.join(".git/index.lock").exists());
        std::fs::remove_file(r.dir.join(".git/index.lock")).unwrap();
        commit_seen(&r, &s, &["a.txt", "new.txt"]).await.unwrap();
        assert_eq!((r.git(&["status", "--porcelain"]).as_str(), r.dir.join(".git/index.lock").exists()), ("", false));

        // removed, while another file got its text: both are on the page
        r.git(&["rm", "-q", "gone.txt"]);
        r.write("new.txt", "staged\n");
        r.git(&["add", "new.txt"]);
        r.write("a.txt", "x\n");
        let s = look(&r).await;
        assert_eq!((&of(&s, "gone.txt")["kind"], &s["total"]), (&json!("deleted"), &json!(3)), "{s}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_hook_may_commit_too() {
        use std::os::unix::fs::PermissionsExt;
        let r = repo("phone-hook-commit");
        let hook = r.dir.join(".git/hooks/post-commit");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(&hook, "#!/bin/sh\n[ -e v ] && exit 0\necho 1 > v; git add v; git commit -q -m version\n").unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        r.write("a.txt", "mine\n");
        let s = look(&r).await;
        commit_seen(&r, &s, &["a.txt"]).await.unwrap();
        assert_eq!((r.git(&["log", "-2", "--format=%s"]).as_str(), r.git(&["status", "--porcelain"]).as_str()), ("version\nfrom the phone\n", ""));
    }

    #[tokio::test]
    async fn a_commit_has_the_ticked_files_only() {
        let r = repo("phone-commit");
        r.write("a.txt", "one\n2\n");
        r.write("staged.txt", "s\n");
        r.git(&["add", "staged.txt"]);
        r.git(&["mv", "old name.txt", "new name.txt"]);
        r.git(&["rm", "-q", "gone.txt"]);
        r.write("*.txt", "a name git could take for a pattern\n");
        let s = look(&r).await;
        for (access, branch) in [("readonly", "main"), ("full", "other")] {
            let files = json!([{ "path": "a.txt", "seen": of(&s, "a.txt")["seen"] }]);
            assert!(phone(access, "git_commit", json!({ "cwd": r.cwd(), "branch": branch, "head": s["head"], "message": "m", "files": files })).await.is_err());
        }
        for bad in [&[][..], &["."], &["nothing.txt"], &["../x"], &["a.txt", ".git/config"]] {
            assert!(commit_seen(&r, &s, bad).await.is_err(), "{bad:?}");
        }
        assert_eq!(r.git(&["rev-list", "--count", "HEAD"]).trim(), "1");

        let sha = commit_seen(&r, &s, &["a.txt", "new name.txt", "gone.txt"]).await.unwrap();
        assert_eq!(sha, r.git(&["rev-parse", "HEAD"]).trim());
        assert_eq!(committed(&r), "M a.txt, D gone.txt, A new name.txt, D old name.txt");
        let s = look(&r).await;
        commit_seen(&r, &s, &["*.txt"]).await.unwrap();
        assert_eq!(committed(&r), "A *.txt");
        // what was staged and not ticked is still staged
        assert_eq!(r.git(&["status", "--porcelain"]).trim(), "A  staged.txt");
    }

    #[tokio::test]
    async fn the_first_commit() {
        let r = TempRepo::new("phone-first");
        r.write("a.txt", "one\n");
        r.git(&["add", "a.txt"]);
        let s = phone("full", "git_state", json!({ "cwd": r.cwd() })).await.unwrap();
        assert_eq!((&s["branch"], &s["head"], &of(&s, "a.txt")["additions"]), (&json!("main"), &Value::Null, &json!(1)));
        assert!(phone("full", "git_file_diff", json!({ "cwd": r.cwd(), "path": "a.txt" })).await.unwrap()["text"].as_str().unwrap().contains("+one"));
        r.write("other.txt", "staged, not ticked\n");
        r.git(&["add", "other.txt"]);
        commit_seen(&r, &look(&r).await, &["a.txt"]).await.unwrap();
        assert_eq!((committed(&r).as_str(), r.git(&["status", "--porcelain"]).as_str()), ("A a.txt", "A  other.txt\n"));
        assert_eq!(r.git(&["rev-list", "--count", "HEAD"]).trim(), "1");
    }

    #[tokio::test]
    async fn a_push_goes_to_the_branch_of_the_same_name() {
        let r = repo("phone-push");
        let there = TempRepo::new("phone-remote");
        there.git(&["config", "core.bare", "true"]);
        r.git(&["remote", "add", "origin", &there.cwd()]);
        r.git(&["push", "-q", "-u", "origin", "main"]);
        let first = r.git(&["rev-parse", "main"]);
        // made from origin/main, so it tracks origin/main; and a config that would push there
        r.git(&["checkout", "-q", "-b", "feat/x", "--track", "origin/main"]);
        r.git(&["config", "push.default", "upstream"]);
        r.write("a.txt", "changed\n");
        r.git(&["commit", "-q", "-am", "second"]);

        let s = phone("full", "git_state", json!({ "cwd": r.cwd() })).await.unwrap();
        assert_eq!((&s["push"]["remote"], &s["push"]["branch"], &s["push"]["exists"], &s["push"]["ahead"]), (&json!("origin"), &json!("feat/x"), &json!(false), &json!(1)));
        assert_eq!(s["push"]["commits"][0]["subject"], "second");

        let go = |access: &'static str, branch: &str, remote: &str| {
            phone(access, "git_push", json!({ "cwd": r.cwd(), "branch": branch, "head": r.git(&["rev-parse", "HEAD"]).trim(), "remote": remote, "force": true, "opts": { "force": true } }))
        };
        assert!(go("readonly", "feat/x", "origin").await.is_err());
        assert!(go("full", "main", "origin").await.is_err());
        assert!(go("full", "feat/x", "elsewhere").await.is_err());
        go("full", "feat/x", "origin").await.unwrap();
        assert_eq!(there.git(&["rev-parse", "main"]), first);
        assert_eq!(there.git(&["rev-parse", "feat/x"]), r.git(&["rev-parse", "HEAD"]));
        let s = phone("full", "git_state", json!({ "cwd": r.cwd() })).await.unwrap();
        assert_eq!((&s["push"]["exists"], &s["push"]["ahead"]), (&json!(true), &json!(0)));

        // history that was rewritten is refused, never forced
        r.git(&["commit", "-q", "--amend", "-m", "rewritten"]);
        let s = phone("full", "git_state", json!({ "cwd": r.cwd() })).await.unwrap();
        assert_eq!((&s["push"]["ahead"], &s["push"]["behind"]), (&json!(1), &json!(1)));
        let e = go("full", "feat/x", "origin").await.unwrap_err();
        assert!(e.as_str().unwrap().contains("rejected"), "{e}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn private_files_stay_closed() {
        let private = paths::app_data_for_test().join("remote");
        std::fs::write(private.join("git-test.key"), "secret").unwrap();
        let r = repo("phone-private");
        std::os::unix::fs::symlink(private.join("git-test.key"), r.dir.join("link")).unwrap();
        assert!(phone("full", "git_file_diff", json!({ "cwd": r.cwd(), "path": "link" })).await.is_err());
        let s = look(&r).await;
        assert_eq!(s["total"], 0);
        assert!(commit_seen(&r, &s, &["link"]).await.is_err());
        for cmd in COMMANDS {
            let args = |cwd: &str| json!({ "cwd": cwd, "path": "a", "branch": "main", "remote": "origin", "message": "m", "files": [{ "path": "a", "seen": "" }] });
            assert!(phone("full", cmd, args(&private.to_string_lossy())).await.is_err(), "{cmd}");
            assert!(phone("full", cmd, args("ssh://devbox/srv/app")).await.is_err(), "{cmd}");
        }
        let _ = std::fs::remove_file(private.join("git-test.key"));
    }
}
