//! Git for a paired device: what changed in a project, the diff of one file, commit and push.
//! The phone's Git page (`mobile/src/screens/git.tsx`). Rules:
//!
//! - Reading (`git_repos`, `git_state`, `git_file_diff`) is for every paired device, like the files
//!   themselves; `git_commit` and `git_push` are in `dispatch::WRITES`.
//! - Folders on SSH hosts stay on the computer, and the private places of `paths.rs` stay closed: the
//!   folder, the repository it is in and each file are checked.
//! - A commit takes the files the user ticked, never "what is staged": each must be a changed file of
//!   the repository now. It has their whole current content, which is what `git_file_diff` shows.
//! - A push sends one branch to the branch of the same name on one remote. No force, no tags, no
//!   refspec from the phone. (`git push` alone follows the user's `push.default`, which can be another
//!   branch: one made from `origin/main` often tracks `origin/main`.)
//! - Commit and push name the branch (and the remote) the user saw. An agent may have switched it since:
//!   then nothing is done.
//! - Nothing here discards work, and no other Git command is offered.
use super::dispatch::{CallResult, arg, expand_home, local_folder};
use super::paths;
use crate::claude::GitFile;
use crate::claude::git::{ParsedStatus, Repo, VERSION_CAP, git_error, git_ok, git_raw, has_head, invalidate_cache, parse_status_v2, repo_root};
use crate::error::AppResult;
use crate::gitx::commands::{git_repos, operation_of, remote_names, run_network};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The calls this file serves.
pub const COMMANDS: &[&str] = &["git_repos", "git_state", "git_file_diff", "git_commit", "git_push"];

/// Changed files sent to a phone; `total` says how many there are.
const MAX_FILES: usize = 1000;
/// Bytes of one file's diff.
const MAX_DIFF: usize = 400 * 1024;
/// Commits listed as not pushed yet.
const MAX_COMMITS: usize = 30;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Changed {
    path: String,
    old_path: Option<String>,
    /// "modified" | "new" | "deleted" | "renamed" | "conflict"
    kind: &'static str,
    additions: Option<u32>,
    deletions: Option<u32>,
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

async fn status(root: &Path) -> AppResult<ParsedStatus> {
    let mut st = parse_status_v2(&git_ok(root, ["status", "--porcelain=v2", "--branch", "-z", "-uall"]).await?);
    // an untracked folder here is a repository of its own: adding it would make a broken submodule
    st.files.retain(|f| !f.path.ends_with('/'));
    Ok(st)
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

/// Lines added and removed per tracked file since the last commit; none for binary files.
async fn counts(root: &Path) -> AppResult<HashMap<String, (u32, u32)>> {
    let base = base(root).await?;
    let out = git_ok(root, ["diff", "--numstat", "-z", "--no-renames", "--no-ext-diff", "--no-textconv", &base, "--"]).await?;
    Ok(text(&out)
        .split('\0')
        .filter_map(|l| {
            let mut p = l.splitn(3, '\t');
            let (a, d, path) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?);
            Some((path.to_string(), (a, d)))
        })
        .collect())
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
    let log = git_ok(root, with(&["log", &format!("-n{MAX_COMMITS}"), "--format=%h%x1f%s"])).await?;
    to.commits = text(&log).lines().filter_map(|l| l.split_once('\x1f')).map(|(short, subject)| json!({ "short": short, "subject": subject })).collect();
    Ok(Some(to))
}

async fn state(root: &Path) -> AppResult<Value> {
    let st = status(root).await?;
    let counts = counts(root).await?;
    let total = st.files.len();
    let files: Vec<Changed> = st
        .files
        .iter()
        .take(MAX_FILES)
        .map(|f| {
            let n = counts.get(&f.path);
            Changed { path: f.path.clone(), old_path: f.old_path.clone().filter(|_| renamed(f)), kind: kind(f), additions: n.map(|n| n.0), deletions: n.map(|n| n.1) }
        })
        .collect();
    let branch = branch(&st);
    let push = match &branch {
        Some(b) => push_to(root, b).await?,
        None => None,
    };
    Ok(json!({
        "root": root.to_string_lossy(),
        "branch": branch,
        // without a branch: the commit that is checked out
        "head": st.oid.as_deref().filter(|o| !o.starts_with('(')).map(|o| &o[..o.len().min(7)]),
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
        let mut args = vec!["--literal-pathspecs", "diff", "--no-color", "--no-ext-diff", "--no-textconv", "-M", &base, "--", &f.path];
        args.extend(f.old_path.as_deref().filter(|_| renamed(f)));
        git_ok(root, args).await?
    };
    let cut = out.len() > MAX_DIFF;
    if cut {
        let end = out[..MAX_DIFF].iter().rposition(|b| *b == b'\n').unwrap_or(MAX_DIFF);
        out.truncate(end);
    }
    Ok(json!({ "text": text(&out), "cut": cut }))
}

/// The branch checked out now, if it is the one the user saw.
fn same_branch(st: &ParsedStatus, seen: &str) -> Result<String, Value> {
    match branch(st) {
        None => Err(json!("No branch is checked out (detached HEAD). Check out a branch first.")),
        Some(b) if b == seen => Ok(b),
        Some(b) => Err(json!(format!("The branch is now {b}, not {seen}. Look at the changes again."))),
    }
}

async fn commit(root: &Path, seen: &str, message: &str, picked: &[String]) -> CallResult {
    if message.trim().is_empty() {
        return Err(json!("Write a commit message."));
    }
    if picked.is_empty() {
        return Err(json!("Select the files to commit."));
    }
    let st = status(root).await.map_err(err)?;
    same_branch(&st, seen)?;
    if let Some(op) = operation_of(&Repo::Local(root.to_path_buf())).await.map_err(err)? {
        return Err(json!(format!("A {op} is not finished in this repository. Finish it on the computer first.")));
    }
    let (mut add, mut only) = (vec![], vec![]);
    for p in picked {
        let f = changed(root, &st, p)?;
        if kind(f) == "conflict" {
            return Err(json!(format!("{p} has conflicts. Resolve them first.")));
        }
        // already staged as deleted: nothing is left that `git add` could match
        if !(f.index == "D" && f.worktree == " ") {
            add.push(f.path.as_str());
        }
        only.push(f.path.as_str());
        // a rename is both: the new name and the old one's removal
        only.extend(f.old_path.as_deref().filter(|_| renamed(f)));
    }
    invalidate_cache();
    if !add.is_empty() {
        git_ok(root, ["--literal-pathspecs", "add", "-A", "--"].into_iter().chain(add)).await.map_err(err)?;
    }
    let done = git_raw(root, ["--literal-pathspecs", "commit", "-q", "-m", message.trim(), "--only", "--"].into_iter().chain(only)).await.map_err(err)?;
    invalidate_cache();
    if done.code != 0 {
        // a hook may explain itself on stdout
        let said = text(&done.stdout);
        return Err(if done.stderr.trim().is_empty() && !said.trim().is_empty() { json!(said.trim()) } else { err(git_error(&done)) });
    }
    let sha = git_ok(root, ["rev-parse", "--short", "HEAD"]).await.map_err(err)?;
    Ok(json!(text(&sha).trim()))
}

async fn push(root: &Path, seen: &str, remote: &str) -> CallResult {
    let st = status(root).await.map_err(err)?;
    let b = same_branch(&st, seen)?;
    let to = push_to(root, &b).await.map_err(err)?.ok_or_else(|| json!("This repository has no remote to push to."))?;
    if to.remote != remote {
        return Err(json!(format!("This branch is now pushed to {}, not {remote}. Look at it again.", to.remote)));
    }
    let mut args = vec!["push".to_string()];
    if st.upstream.is_none() {
        args.push("-u".into());
    }
    args.extend([to.remote, format!("refs/heads/{b}:refs/heads/{b}")]);
    // (git's words may have the remote's address, and an address may have a login)
    let hide = devcat_harness::tools::chat_search::redact;
    match run_network(&Repo::Local(root.to_path_buf()), args).await {
        Ok(said) => Ok(json!(hide(&said))),
        Err(e) => Err(json!(hide(&e.to_string()))),
    }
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
            commit(&root, &arg::<String>(args, "branch")?, &arg::<String>(args, "message")?, &arg::<Vec<String>>(args, "paths")?).await
        }
        "git_push" => push(&required(args).await?, &arg::<String>(args, "branch")?, &arg::<String>(args, "remote")?).await,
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
            format!("{cwd}: {} file(s) to {}, \"{subject}\"", args.get("paths").and_then(Value::as_array).map_or(0, Vec::len), s("branch"))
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

    #[tokio::test]
    async fn a_commit_has_the_ticked_files_only() {
        let r = repo("phone-commit");
        r.write("a.txt", "one\n2\n");
        r.write("staged.txt", "s\n");
        r.git(&["add", "staged.txt"]);
        r.git(&["mv", "old name.txt", "new name.txt"]);
        r.git(&["rm", "-q", "gone.txt"]);
        r.write("*.txt", "a name git could take for a pattern\n");
        let go = |access: &'static str, branch: &str, paths: Value| {
            phone(access, "git_commit", json!({ "cwd": r.cwd(), "branch": branch, "message": "-m from the phone\n\nbody", "paths": paths }))
        };
        assert!(go("readonly", "main", json!(["a.txt"])).await.is_err());
        assert!(go("full", "other", json!(["a.txt"])).await.is_err());
        for bad in [json!([]), json!(["."]), json!(["nothing.txt"]), json!(["../x"]), json!(["a.txt", ".git/config"])] {
            assert!(go("full", "main", bad.clone()).await.is_err(), "{bad}");
        }
        assert_eq!(r.git(&["rev-list", "--count", "HEAD"]).trim(), "1");

        go("full", "main", json!(["a.txt", "new name.txt", "gone.txt"])).await.unwrap();
        assert_eq!(r.git(&["log", "-1", "--format=%s"]).trim(), "-m from the phone");
        assert_eq!(r.git(&["show", "--name-status", "--no-renames", "--format=", "HEAD"]).trim(), "M\ta.txt\nD\tgone.txt\nA\tnew name.txt\nD\told name.txt");
        go("full", "main", json!(["*.txt"])).await.unwrap();
        assert_eq!(r.git(&["show", "--name-only", "--format=", "HEAD"]).trim(), "*.txt");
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
        phone("full", "git_commit", json!({ "cwd": r.cwd(), "branch": "main", "message": "one", "paths": ["a.txt"] })).await.unwrap();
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
            phone(access, "git_push", json!({ "cwd": r.cwd(), "branch": branch, "remote": remote, "force": true, "opts": { "force": true } }))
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
        assert!(phone("full", "git_commit", json!({ "cwd": r.cwd(), "branch": "main", "message": "m", "paths": ["link"] })).await.is_err());
        for cmd in COMMANDS {
            let args = |cwd: &str| json!({ "cwd": cwd, "path": "a", "branch": "main", "remote": "origin", "message": "m", "paths": ["a"] });
            assert!(phone("full", cmd, args(&private.to_string_lossy())).await.is_err(), "{cmd}");
            assert!(phone("full", cmd, args("ssh://devbox/srv/app")).await.is_err(), "{cmd}");
        }
        let _ = std::fs::remove_file(private.join("git-test.key"));
    }
}
