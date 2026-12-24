//! Pictures for GitHub issues and pull requests: `github_attach_image` (the DevCat Agent and
//! `devcat mcp`) and "Copy as GitHub image link…" (the image viewer, the Review tab). GitHub's API
//! can't take the web editor's attachments, so the file goes on a branch of its own in the
//! repository, `devcat-assets` (no history in common with the code), and what comes back is a
//! Markdown image line that shows for everyone who can see the repository.
//!
//! This publishes data, so:
//! - **DevCat asks the user in its window** ([`ask`], event `github-image-confirm`), with the
//!   picture, the repository, whether it's public and the path. Nothing else answers: no approval
//!   mode, rule, hook or earlier "always allow", no phone and no chat app. With no window that can
//!   show it, or no answer within [`CONFIRM`], nothing is uploaded;
//! - the one way without that question: the user chose "Always upload to this repository" there or
//!   in Settings (`always.rs`), and GitHub says at this very upload that it's that repository and
//!   private ([`send`]). It still asks for an agent whose folder's `origin` isn't that repository,
//!   for one that isn't surely at the computer (`ToolCtx::away`), and with [`UNSEEN_MAX`] such
//!   uploads not yet seen. The window lists what went up, with a way to remove it
//!   ([`github_image_remove`]);
//! - the tool is there only for chats of this computer's window and agents on this computer
//!   (`Scope::review`), never for an unattended run (a ticket's, a job's), a room's or a ghost chat;
//! - an agent's file is one inside its folder (links resolved), or the last screenshot of a review
//!   it can see. What was read is what is shown and what is uploaded;
//! - only PNG, JPEG, GIF and WebP by content, without metadata (`clean.rs`);
//! - a token goes only to the host it was saved for, and redirects aren't followed.
use crate::agent_tools::Scope;
use crate::error::{AppError, AppResult};
use crate::rooms_github::{self, parse_remote, web_host};
use crate::tickets::TrackerKind;
use crate::tickets::github::is_repo;
use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use devcat_harness::approval::Kind;
use devcat_harness::message::ToolSpec;
use devcat_harness::tools::{Tool, ToolCtx, ToolOutput};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::oneshot;

pub mod always;
pub mod clean;

/// The branch the pictures are on.
const BRANCH: &str = "devcat-assets";
const MAX: usize = 10 * 1024 * 1024;
/// How long an upload waits for the user's answer.
const CONFIRM: Duration = Duration::from_secs(10 * 60);
/// Uploads that may wait for the user at once (each holds its picture).
const WAITING_MAX: usize = 5;
/// Uploads without a question that the user hasn't closed yet (each keeps its picture): with this
/// many, the next one asks.
const UNSEEN_MAX: usize = 20;
const README: &str = "# Images\n\nPictures in this repository's issues and pull requests, added with DevCat. Deleting this branch breaks them.\n";
/// A screenshot's name, as the user sees it.
const SHOT: &str = "screenshot";

// ------------------------------------------------------------------ what to upload

/// What someone wants to upload, read already.
struct Job {
    /// Who asks, for the user: "Claude Code".
    by: String,
    /// `owner/name` (none: the folder's `origin`).
    repo: Option<String>,
    /// The folder whose `origin` counts.
    folder: Option<PathBuf>,
    /// The file, as the user is shown it.
    file: String,
    data: Vec<u8>,
    number: Option<u64>,
    name: Option<String>,
    /// Over MCP: "Pause AI access" refuses it.
    mcp: bool,
    /// The user may not be at the computer (`ToolCtx::away`): always asked about.
    away: bool,
    /// The user's own "Copy as GitHub image link…", not an agent's.
    own: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Link {
    pub markdown: String,
    pub url: String,
    /// Where it is on the branch.
    #[serde(skip)]
    pub path: String,
    /// The same picture was there already: nothing was uploaded.
    pub existed: bool,
}

/// A file name for the branch: small letters, digits, `-`, `_` and `.`; never empty. It's also the
/// picture's alt text, so nothing in it can break out of the Markdown.
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out: String = out.trim_matches(['-', '.']).chars().take(60).collect();
    let out = out.trim_end_matches(['-', '.']);
    if out.is_empty() { "image".into() } else { out.into() }
}

/// `login-500.png` → `login-500`, for the known endings only.
fn stem(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((s, e)) if ["png", "jpg", "jpeg", "gif", "webp"].iter().any(|k| e.eq_ignore_ascii_case(k)) => s,
        _ => name,
    }
}

fn path_for(number: Option<u64>, date: &str, name: &str, ext: &str) -> String {
    let dir = number.map(|n| format!("issues/{n}")).unwrap_or_else(|| "misc".into());
    format!("{dir}/{date}-{name}.{ext}")
}

/// Git's name for a file with these bytes.
fn blob_sha(data: &[u8]) -> String {
    let mut h = Sha1::new();
    h.update(format!("blob {}\0", data.len()));
    h.update(data);
    hex::encode(h.finalize())
}

/// The file `path` (from `cwd`) for an agent working in `folder`: only one really inside it.
async fn file_in(folder: &Path, cwd: &Path, path: &str) -> Result<(String, Vec<u8>), String> {
    const OUTSIDE: &str = "Only an image inside the project's folder can be attached: copy it there first.";
    let root = folder.to_string_lossy();
    if root.starts_with("ssh://") {
        // read on the host, as the page review reads it: by plain names, inside the folder
        let host_dir = crate::claude::remote::Target::parse(&root).map(|t| t.path.trim_end_matches('/').to_string()).unwrap_or_default();
        let rel = path.strip_prefix("./").unwrap_or(path);
        let rel = rel.strip_prefix(&format!("{host_dir}/")).filter(|_| !host_dir.is_empty()).unwrap_or(rel);
        if !crate::review::serve::check_rel(rel) {
            return Err(OUTSIDE.into());
        }
        let id = format!("github-image-{}", uuid::Uuid::new_v4().simple());
        let got = crate::review::remote::fetch(&id, &root, rel).await;
        crate::review::remote::forget(&id);
        return match got.map_err(|e| e.to_string())? {
            crate::review::remote::Answer::File(b) => Ok((rel.into(), b)),
            crate::review::remote::Answer::Missing => Err(format!("No file {rel} in the project's folder.")),
            crate::review::remote::Answer::TooBig => Err(too_big()),
        };
    }
    let root = std::fs::canonicalize(folder).map_err(|e| format!("Can't read the project's folder: {e}"))?;
    if root.parent().is_none() || dirs::home_dir().and_then(|h| std::fs::canonicalize(h).ok()).is_some_and(|h| h.starts_with(&root)) {
        return Err("This session works in your whole home folder (or disk), not a project's: open the project's folder to attach a file from it.".into());
    }
    let file = std::fs::canonicalize(cwd.join(path)).map_err(|e| format!("Can't read {path}: {e}"))?;
    let rel = file.strip_prefix(&root).map_err(|_| OUTSIDE.to_string())?;
    Ok((rel.to_string_lossy().into_owned(), read_file(&file)?))
}

fn read_file(file: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let cant = |e: std::io::Error| format!("Can't read {}: {e}", file.display());
    // (a pipe or device would wait for ever)
    if !std::fs::metadata(file).map_err(cant)?.is_file() {
        return Err(format!("{} isn't a file.", file.display()));
    }
    let mut b = vec![];
    std::fs::File::open(file).map_err(cant)?.take(MAX as u64 + 1).read_to_end(&mut b).map_err(cant)?;
    if b.len() > MAX { Err(too_big()) } else { Ok(b) }
}

fn too_big() -> String {
    format!("The image is over {} MB.", MAX / 1024 / 1024)
}

// ------------------------------------------------------------------ the repository and its token

/// The site and `owner/name` of a folder's `origin`, if that's a GitHub.
fn origin_of(folder: &Path) -> Option<(String, String)> {
    parse_remote(&rooms_github::origin_of(folder)?)
}

/// An account that may be able to write to the repository.
#[derive(Clone)]
struct Account {
    /// "the ticket board “App”": where the token is from.
    from: String,
    /// The API address, without a trailing slash.
    api: String,
    token: String,
}

/// The site (as `rooms_github::api` takes it) and repository a job means.
fn place(repo: Option<&str>, origin: Option<(String, String)>, boards: &[crate::tickets::Board]) -> Result<(String, String), String> {
    let Some(repo) = repo.map(str::trim).filter(|r| !r.is_empty()) else {
        return origin.ok_or_else(|| "Say which repository with `repo` (owner/name): the folder has no `origin` on GitHub.".into());
    };
    if !is_repo(repo) || repo.split('/').any(|p| p.chars().all(|c| c == '.')) {
        return Err(format!("`repo` is owner/name, not {}.", crate::integrations::text::clip(repo, 100)));
    }
    let same = |r: &str| r.trim().eq_ignore_ascii_case(repo);
    let site = match origin {
        Some((site, r)) if same(&r) => site,
        origin => match boards.iter().find(|b| same(&b.project)) {
            Some(b) => b.site.clone(),
            None => origin.map(|(site, _)| site).unwrap_or_default(),
        },
    };
    Ok((site, repo.into()))
}

fn boards() -> Vec<crate::tickets::Board> {
    crate::tickets::load_boards().unwrap_or_default().into_iter().filter(|b| b.kind == TrackerKind::Github).collect()
}

/// The accounts to try, in order: the ticket board's for this repository, a room's, `gh`'s. Only
/// ones for that very host.
async fn accounts(site: &str, repo: &str, boards: &[crate::tickets::Board]) -> Result<Vec<Account>, String> {
    let host = web_host(site);
    let here = |s: &str, r: &str| r.trim().eq_ignore_ascii_case(repo) && web_host(s) == host;
    let mut out = vec![];
    for b in boards.iter().filter(|b| here(&b.site, &b.project)) {
        let name = if b.name.trim().is_empty() { b.project.trim() } else { b.name.trim() };
        out.push(Account { from: format!("the ticket board “{name}”"), api: crate::tickets::github::api(b), token: crate::tickets::token(b) });
    }
    // (rooms aren't started for this: they run already for someone who is in one)
    if let Some(node) = crate::rooms::running() {
        for r in node.rooms().into_iter().filter_map(|s| node.room(&s.id).ok()).filter(|r| !r.removed()) {
            let g = r.prefs().github;
            if here(&g.site, &g.repo) {
                let token = crate::secrets::get(&rooms_github::token_key(&r.id)).unwrap_or_default();
                out.push(Account { from: "a room's GitHub settings".into(), api: rooms_github::api(&g.site)?, token });
            }
        }
    }
    if let Some(token) = gh_token(&host).await {
        out.push(Account { from: "the `gh` command".into(), api: rooms_github::api(site)?, token });
    }
    out.retain(|a| !a.token.trim().is_empty());
    Ok(out)
}

/// What `gh` takes for a token without being signed in anywhere: an Enterprise one for any host it's
/// asked about, so for whatever host a folder's `origin` names.
const ENV_TOKENS: [&str; 4] = ["GH_TOKEN", "GITHUB_TOKEN", "GH_ENTERPRISE_TOKEN", "GITHUB_ENTERPRISE_TOKEN"];

/// `gh auth token` for `host`, which gives only a token of that very host: for others than github.com
/// one `gh` is signed in with there, or the environment's when `GH_HOST` (`env_host`) says it's for it.
/// None: a host `gh` would take for github.com.
fn ask_gh(mut cmd: tokio::process::Command, host: &str, env_host: Option<&str>) -> Option<tokio::process::Command> {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() || host.starts_with('-') || host.ends_with(".github.com") {
        return None;
    }
    if host != "github.com" && !env_host.is_some_and(|h| h.trim().eq_ignore_ascii_case(&host)) {
        for name in ENV_TOKENS {
            cmd.env_remove(name);
        }
    }
    cmd.args(["auth", "token", "--hostname", &host]);
    Some(cmd)
}

/// The token `gh` is signed in with on `host`. It goes there before the user is asked ([`prepare`]).
async fn gh_token(host: &str) -> Option<String> {
    let gh = crate::claude::locate::find_program("gh").await?;
    let cmd = crate::claude::locate::tool_command(&gh.to_string_lossy()).await;
    let mut cmd = ask_gh(cmd, host, std::env::var("GH_HOST").ok().as_deref())?;
    // (not in the project's folder: nothing there has a say)
    cmd.current_dir(std::env::temp_dir()).stdin(std::process::Stdio::null()).kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(10), cmd.output()).await.ok()?.ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|t| !t.is_empty())
}

// ------------------------------------------------------------------ GitHub

#[derive(Clone)]
struct Client {
    http: reqwest::Client,
    account: Account,
    repo: String,
}

/// GitHub's answer, when it wasn't a success (status 0: none came).
struct Refused {
    status: u16,
    text: String,
}

impl Client {
    fn new(account: Account, repo: &str) -> Result<Client, String> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("DevCat/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Client { http, account, repo: repo.into() })
    }

    async fn call(&self, m: Method, url: String, body: Option<Value>) -> Result<Value, Refused> {
        let token = self.account.token.trim();
        let no = |status: u16, text: String| Refused { status, text: text.replace(token, "<token>") };
        let mut rb = self.http.request(m, url).bearer_auth(token).header("Accept", "application/vnd.github+json").header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(b) = body {
            // (a 10 MB picture over a slow line)
            rb = rb.json(&b).timeout(Duration::from_secs(180));
        }
        let r = rb.send().await.map_err(|e| no(0, format!("GitHub can't be reached: {e}")))?;
        let status = r.status();
        let text = r.text().await.map_err(|e| no(0, format!("GitHub's answer broke off: {e}")))?;
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if status.is_success() {
            return Ok(v);
        }
        let said = v["message"].as_str().map(String::from).unwrap_or_else(|| text.chars().take(200).collect());
        Err(no(status.as_u16(), format!("GitHub answered {status}: {said}")))
    }

    async fn repo(&self, m: Method, path: &str, body: Option<Value>) -> Result<Value, Refused> {
        self.call(m, format!("{}/repos/{}{path}", self.account.api, self.repo), body).await
    }

    async fn login(&self) -> Option<String> {
        self.call(Method::GET, format!("{}/user", self.account.api), None).await.ok()?["login"].as_str().map(String::from)
    }

    /// Makes the branch when it isn't there: a commit without a parent, so it shares nothing with
    /// the code.
    async fn branch(&self) -> Result<(), String> {
        let at = format!("/git/ref/heads/{BRANCH}");
        match self.repo(Method::GET, &at, None).await {
            Ok(_) => return Ok(()),
            Err(e) if e.status != 404 => return Err(e.text),
            Err(_) => {}
        }
        let failed = |e: Refused| format!("Couldn't make the branch {BRANCH} in {}. {}", self.repo, e.text);
        let sha = |v: Value| v["sha"].as_str().map(String::from).ok_or_else(|| format!("Couldn't make the branch {BRANCH}: GitHub gave no id."));
        let tree = json!({ "tree": [{ "path": "README.md", "mode": "100644", "type": "blob", "content": README }] });
        let tree = sha(self.repo(Method::POST, "/git/trees", Some(tree)).await.map_err(failed)?)?;
        let commit = json!({ "message": "Images for issues and pull requests", "tree": tree, "parents": [] });
        let commit = sha(self.repo(Method::POST, "/git/commits", Some(commit)).await.map_err(failed)?)?;
        match self.repo(Method::POST, "/git/refs", Some(json!({ "ref": format!("refs/heads/{BRANCH}"), "sha": commit }))).await {
            Ok(_) => Ok(()),
            // someone else made it meanwhile
            Err(e) if e.status == 422 && self.repo(Method::GET, &at, None).await.is_ok() => Ok(()),
            Err(e) => Err(failed(e)),
        }
    }

    /// The files on the branch: path and git name. (A huge branch is listed in part: then the same
    /// picture may be there twice, nothing worse.)
    async fn files(&self) -> Result<Vec<(String, String)>, String> {
        let v = self.repo(Method::GET, &format!("/git/trees/{BRANCH}?recursive=1"), None).await.map_err(|e| e.text)?;
        let field = |f: &Value, k: &str| f[k].as_str().unwrap_or_default().to_string();
        Ok(v["tree"].as_array().into_iter().flatten().filter(|f| f["type"] == "blob").map(|f| (field(f, "path"), field(f, "sha"))).collect())
    }
}

/// An upload the user is asked about: exactly what will be published.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ask {
    pub id: String,
    pub by: String,
    pub file: String,
    pub size: usize,
    pub repo: String,
    pub host: String,
    pub public: bool,
    /// "Always upload to this repository" can be chosen: it's surely private.
    pub always: bool,
    /// The issue or pull request, and its title when it could be read.
    pub number: Option<u64>,
    pub title: Option<String>,
    pub branch: String,
    pub path: String,
    /// Whose token: "the ticket board “App”".
    pub account: String,
}

struct Ready {
    ask: Ask,
    place: always::Repo,
    /// GitHub says it's surely private ([`known`]).
    private: bool,
    /// "Always upload to this repository" counts for it: the user's own, or an agent whose folder's
    /// `origin` is that repository. (Against mistakes: an agent can edit a folder's git config.)
    counts: bool,
    mcp: bool,
    away: bool,
    media_type: &'static str,
    data: Vec<u8>,
    client: Client,
}

/// The first of `accounts` that may write to the repository, and what GitHub says about that.
async fn find(host: &str, repo: &str, accounts: Vec<Account>) -> Result<(Client, Value), String> {
    let mut tried = vec![];
    let mut found = None;
    for a in accounts {
        let from = a.from.clone();
        let client = Client::new(a, repo)?;
        match client.repo(Method::GET, "", None).await {
            Ok(v) if v["archived"] == true => return Err(format!("{repo} is archived on GitHub: nothing can be added to it.")),
            Ok(v) if v["permissions"]["push"] == true => {
                found = Some((client, v));
                break;
            }
            Ok(_) => {
                let who = client.login().await.map(|l| format!(", {l}")).unwrap_or_default();
                tried.push(format!("{from}{who}: can't write to it"));
            }
            Err(e) => tried.push(format!("{from}: {}", if e.status == 404 { "can't see it".into() } else { e.text })),
        }
    }
    let Some((mut client, v)) = found else {
        let tried = if tried.is_empty() { "none is signed in there".into() } else { tried.join("; ") };
        return Err(format!(
            "No GitHub account DevCat can use may write to {repo} on {host} ({tried}). Use an account that can push to {repo}: sign in with `gh auth login --hostname {host}`, or save its token on a GitHub ticket board for {repo}."
        ));
    };
    // the name as GitHub has it
    if let Some(name) = v["full_name"].as_str().filter(|r| is_repo(r)) {
        client.repo = name.into();
    }
    Ok((client, v))
}

/// The repository `v` (GitHub's answer) is about, and whether it's surely private: an Enterprise's
/// `internal` one, which all its members see, says `private` too.
fn known(host: &str, client: &Client, v: &Value) -> (always::Repo, bool) {
    let id = v["id"].as_u64();
    let named = v["full_name"].as_str() == Some(&client.repo);
    (always::Repo { host: host.into(), repo: client.repo.clone(), id: id.unwrap_or(0) }, v["private"] == true && v["visibility"] == "private" && named && id.is_some())
}

impl Ready {
    /// As a data URL.
    fn picture(&self) -> String {
        format!("data:{};base64,{}", self.media_type, B64.encode(&self.data))
    }
}

/// Everything there is to know before the user is asked. Only reads.
async fn prepare(job: Job, host: &str, repo: &str, accounts: Vec<Account>) -> Result<Ready, String> {
    if job.data.len() > MAX {
        return Err(too_big());
    }
    let (format, data) = clean::clean(&job.data)?;
    let (client, v) = find(host, repo, accounts).await?;
    let (place, private) = known(host, &client, &v);
    let counts = job.own || job.folder.as_deref().and_then(origin_of).is_some_and(|(site, r)| web_host(&site).eq_ignore_ascii_case(host) && r.eq_ignore_ascii_case(&client.repo));
    let title = match job.number {
        Some(n) => client.repo(Method::GET, &format!("/issues/{n}"), None).await.ok().and_then(|i| i["title"].as_str().map(|t| crate::integrations::text::clip(t, 200))),
        None => None,
    };
    let named = job.name.as_deref().map(str::trim).filter(|n| !n.is_empty());
    let name = slug(stem(named.unwrap_or_else(|| job.file.rsplit(['/', '\\']).next().unwrap_or("image"))));
    let ask = Ask {
        id: uuid::Uuid::new_v4().to_string(),
        by: job.by,
        size: data.len(),
        host: host.into(),
        // (what isn't surely private counts as public)
        public: v["private"] != true,
        always: private && counts,
        number: job.number,
        title,
        branch: BRANCH.into(),
        path: path_for(job.number, &chrono::Local::now().format("%Y-%m-%d").to_string(), &name, format.ext()),
        account: client.account.from.clone(),
        file: job.file,
        repo: client.repo.clone(),
    };
    Ok(Ready { ask, place, private, counts, mcp: job.mcp, away: job.away, media_type: format.media_type(), data, client })
}

/// Puts the picture on the branch, after the user's yes (to it, or to all for this repository).
async fn upload(r: &Ready) -> Result<Link, String> {
    let link = |path: &str, existed: bool| {
        let url = format!("https://{}/{}/blob/{BRANCH}/{path}?raw=true", r.ask.host, r.client.repo);
        let file = stem(path.rsplit('/').next().unwrap_or(path));
        // (the date in front of the name isn't part of what it shows)
        let alt = file.get(11..).filter(|a| !a.is_empty()).unwrap_or(file);
        Link { markdown: format!("![{alt}]({url})"), url, path: path.into(), existed }
    };
    // a path of someone else's making isn't put in Markdown as it is
    let plain = |p: &str| p.chars().all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c));
    r.client.branch().await?;
    // (not while a removal goes on: the file found here must stay)
    let _branch = ON_BRANCH.read().await;
    let at = |path: &str| (r.ask.host.clone(), r.client.repo.clone(), path.to_string());
    let sha = blob_sha(&r.data);
    let mut last = String::new();
    for _ in 0..3 {
        let files = r.client.files().await?;
        if let Some((path, _)) = files.iter().find(|(p, s)| *s == sha && plain(p)) {
            REUSED.lock().insert(at(path));
            return Ok(link(path, true));
        }
        let taken = |p: &str| files.iter().any(|(f, _)| f.eq_ignore_ascii_case(p));
        let (base, ext) = r.ask.path.rsplit_once('.').unwrap_or((&r.ask.path, "png"));
        let path = std::iter::once(r.ask.path.clone()).chain((2..).map(|n| format!("{base}-{n}.{ext}"))).find(|p| !taken(p)).unwrap_or_default();
        let body = json!({ "message": format!("Add {path}"), "content": B64.encode(&r.data), "branch": BRANCH });
        match r.client.repo(Method::PUT, &format!("/contents/{path}"), Some(body)).await {
            // (no mark of `REUSED` is taken back here: another upload may have found this file already)
            Ok(_) => return Ok(link(&path, false)),
            // another picture was added at the same moment: look again
            Err(e) if e.status == 409 => last = e.text,
            Err(e) => return Err(format!("Couldn't add the picture to {} with {}. {}", r.client.repo, r.ask.account, e.text)),
        }
    }
    Err(format!("Couldn't add the picture to {}. {last}", r.client.repo))
}

// ------------------------------------------------------------------ asking

struct Waiting {
    ask: Ask,
    place: always::Repo,
    picture: String,
    answer: oneshot::Sender<bool>,
}

static WAITING: Lazy<Mutex<HashMap<String, Waiting>>> = Lazy::new(Default::default);

/// Takes the question away however it ends: answered, timed out, or the agent's turn stopped.
struct Asked(String);

impl Drop for Asked {
    fn drop(&mut self) {
        WAITING.lock().remove(&self.0);
        crate::events::emit("github-image-resolved", json!({ "id": self.0 }));
    }
}

/// Asks the user in DevCat's window; true only on their yes to this picture.
async fn ask(r: &Ready) -> Result<bool, String> {
    let (tx, rx) = oneshot::channel();
    {
        let mut w = WAITING.lock();
        if w.len() >= WAITING_MAX {
            return Err("Several pictures wait for the user's answer in DevCat already: wait for those first.".into());
        }
        w.insert(r.ask.id.clone(), Waiting { ask: r.ask.clone(), place: r.place.clone(), picture: r.picture(), answer: tx });
    }
    let _asked = Asked(r.ask.id.clone());
    crate::events::emit("github-image-confirm", &r.ask);
    Ok(matches!(tokio::time::timeout(CONFIRM, rx).await, Ok(Ok(true))))
}

/// Is there a window that can show the question and what went up (a ghost chat's shows neither)? A
/// hidden or minimised one counts.
fn window_shows() -> bool {
    #[cfg(feature = "gui")]
    return crate::events::app().is_some_and(crate::windows::shows_app);
    #[cfg(not(feature = "gui"))]
    false
}

/// The whole way: look, ask, upload.
async fn attach(job: Job) -> Result<Link, String> {
    if !window_shows() {
        return Err("DevCat uploads a picture only while its window is open, where the user sees it: open DevCat and try again.".into());
    }
    let boards = boards();
    let (site, repo) = place(job.repo.as_deref(), job.folder.as_deref().and_then(origin_of), &boards)?;
    let accounts = accounts(&site, &repo, &boards).await?;
    send(prepare(job, &web_host(&site), &repo, accounts).await?).await
}

const DECLINED: &str = "Not uploaded: the user didn't allow it.";

/// Uploads it on the user's yes, or without a question where they turned that on; the window then
/// shows it.
async fn send(r: Ready) -> Result<Link, String> {
    // (looked up also for one that asks anyway: that takes a repository that isn't private off the list)
    let on = always::is_on(&r.place, r.private);
    let Some(going) = (on && r.counts && !r.away).then(Going::start).flatten() else {
        return if ask(&r).await? { upload(&r).await } else { Err(DECLINED.into()) };
    };
    // paused since the call came in: nobody is asked here, so that has to count
    if r.mcp && crate::mcp_gate::paused() {
        return Err(crate::mcp_gate::PAUSED.into());
    }
    // (to its end also when the agent's turn stops meanwhile: nothing goes up that isn't shown)
    crate::rt::spawn(async move {
        let link = upload(&r).await?;
        shown(r, &link);
        drop(going);
        Ok(link)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// An upload nobody was asked about, as the window lists it.
#[derive(Debug, Clone, Serialize)]
pub struct Shown {
    pub id: String,
    pub by: String,
    pub host: String,
    pub repo: String,
    pub number: Option<u64>,
    /// The same picture was there already: nothing to remove.
    pub existed: bool,
}

/// One of this run of DevCat.
#[derive(Clone)]
struct Uploaded {
    shown: Shown,
    /// Kept until the user closed the list, or removed the picture: then they've seen it.
    picture: Option<String>,
    path: String,
    sha: String,
    removed: bool,
    client: Client,
}

static UPLOADED: Mutex<Vec<Uploaded>> = Mutex::new(Vec::new());
/// Uploads without a question that are on their way.
static GOING: AtomicUsize = AtomicUsize::new(0);
/// Files (host, repository, path) that a later upload got as they were there: a removal would break
/// its link.
static REUSED: Mutex<BTreeSet<(String, String, String)>> = Mutex::new(BTreeSet::new());
/// An upload reads it while it picks or adds its file, a removal (one at a time) writes it.
static ON_BRANCH: tokio::sync::RwLock<()> = tokio::sync::RwLock::const_new(());

/// The place of an upload without a question, among [`UNSEEN_MAX`].
struct Going;

impl Going {
    fn start() -> Option<Going> {
        let all = UPLOADED.lock();
        let unseen = all.iter().filter(|u| u.picture.is_some()).count();
        (unseen + GOING.load(Ordering::SeqCst) < UNSEEN_MAX).then(|| {
            GOING.fetch_add(1, Ordering::SeqCst);
            Going
        })
    }
}

impl Drop for Going {
    fn drop(&mut self) {
        GOING.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Tells the window about an upload nobody was asked about.
fn shown(r: Ready, link: &Link) {
    let shown = Shown { id: r.ask.id.clone(), by: r.ask.by.clone(), host: r.ask.host.clone(), repo: r.ask.repo.clone(), number: r.ask.number, existed: link.existed };
    UPLOADED.lock().push(Uploaded { shown: shown.clone(), picture: Some(r.picture()), sha: blob_sha(&r.data), path: link.path.clone(), removed: false, client: r.client });
    crate::events::emit("github-image-uploaded", shown);
}

/// Uploads waiting for the user (a window that opens later shows them).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn github_image_pending() -> AppResult<Vec<Ask>> {
    Ok(WAITING.lock().values().map(|w| w.ask.clone()).collect())
}

/// The picture of one, as a data URL: what is uploaded, byte for byte.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn github_image_picture(id: String) -> AppResult<String> {
    if let Some(w) = WAITING.lock().get(&id) {
        return Ok(w.picture.clone());
    }
    UPLOADED.lock().iter().find(|u| u.shown.id == id).and_then(|u| u.picture.clone()).ok_or_else(gone)
}

/// What went up without a question and the user hasn't closed yet, newest first (for a window that
/// opens later).
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn github_image_uploads() -> AppResult<Vec<Shown>> {
    Ok(UPLOADED.lock().iter().rev().filter(|u| u.picture.is_some()).map(|u| u.shown.clone()).collect())
}

/// The user closed the list: the ones it showed are seen, in every window.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn github_image_seen(ids: Vec<String>) -> AppResult<()> {
    UPLOADED.lock().iter_mut().filter(|u| ids.contains(&u.shown.id)).for_each(|u| u.picture = None);
    crate::events::emit("github-image-seen", json!({ "ids": ids }));
    Ok(())
}

/// The user's answer (`ok`: upload it, as shown). `always`: and the next ones for this repository
/// without a question; it counts only with a yes that came in time.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn github_image_answer(id: String, ok: bool, always: bool) -> AppResult<()> {
    let waiting = WAITING.lock().remove(&id).ok_or_else(gone)?;
    waiting.answer.send(ok).map_err(|_| gone())?;
    if ok && always && waiting.ask.always {
        always::turn_on(waiting.place).map_err(|e| AppError::msg(format!("This image goes up, but \"Always upload to this repository\" couldn't be saved: {e}")))?;
    }
    Ok(())
}

/// Takes a picture that went up without a question off the branch again (its history keeps it).
/// Only one this DevCat added since it started, and didn't give to a later upload: another issue or
/// pull request may show it.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn github_image_remove(id: String) -> AppResult<()> {
    let _one = ON_BRANCH.write().await;
    let up = UPLOADED.lock().iter().find(|u| u.shown.id == id).cloned().ok_or_else(|| AppError::msg("DevCat didn't upload that image since it started: remove it on GitHub."))?;
    if up.shown.existed {
        return Err(AppError::msg("That image was on the branch already, so another issue may show it: remove it on GitHub."));
    }
    if !up.removed {
        if REUSED.lock().contains(&(up.shown.host.clone(), up.client.repo.clone(), up.path.clone())) {
            return Err(AppError::msg("A later upload got this same image, so another issue may show it: remove it on GitHub."));
        }
        // (`sha`: GitHub refuses when another file is there now)
        let body = json!({ "message": format!("Remove {}", up.path), "sha": up.sha, "branch": BRANCH });
        up.client.repo(Method::DELETE, &format!("/contents/{}", up.path), Some(body)).await.map_err(|e| AppError::msg(format!("Couldn't remove the image from {}. {}", up.client.repo, e.text)))?;
        UPLOADED.lock().iter_mut().filter(|u| u.shown.id == id).for_each(|u| (u.removed, u.picture) = (true, None));
    }
    crate::events::emit("github-image-removed", json!({ "id": id }));
    Ok(())
}

/// The repositories with "Always upload to this repository" on.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn github_image_always() -> AppResult<Vec<always::Repo>> {
    Ok(always::list())
}

/// Turns it on in Settings for `repo` (owner/name), once GitHub says it's private.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn github_image_always_on(repo: String) -> AppResult<Vec<always::Repo>> {
    if repo.trim().is_empty() {
        return Err(AppError::msg("Give the repository as owner/name."));
    }
    let boards = boards();
    let (site, repo) = place(Some(&repo), None, &boards).map_err(AppError::msg)?;
    let accounts = accounts(&site, &repo, &boards).await.map_err(AppError::msg)?;
    always::turn_on(private_repo(&web_host(&site), &repo, accounts).await.map_err(AppError::msg)?)
}

async fn private_repo(host: &str, repo: &str, accounts: Vec<Account>) -> Result<always::Repo, String> {
    let (client, v) = find(host, repo, accounts).await?;
    match known(host, &client, &v) {
        (r, true) => Ok(r),
        (r, false) => Err(format!("{} isn't a private repository on {host}, so DevCat asks about every image for it.", r.repo)),
    }
}

#[cfg_attr(feature = "gui", tauri::command)]
pub async fn github_image_always_off(host: String, repo: String) -> AppResult<Vec<always::Repo>> {
    always::turn_off(&host, &repo)
}

fn gone() -> AppError {
    AppError::msg("That request is gone (it timed out, was answered, or its session stopped).")
}

// ------------------------------------------------------------------ by the user

/// What the user has on screen: a file (in a folder), or a Review tab's last screenshot.
#[derive(Deserialize, Debug)]
#[serde(untagged)]
pub enum Source {
    File { path: String, root: Option<String> },
    Review { review: String },
}

impl Source {
    /// The folder whose repository it's for, if known.
    fn folder(&self) -> Option<PathBuf> {
        match self {
            Source::File { path, root } => root.as_deref().map(PathBuf::from).or_else(|| Path::new(path).parent().map(Path::to_path_buf)),
            Source::Review { review } => crate::review::review_store().get(review).and_then(|r| crate::agent_tools::review_folder(&r)),
        }
    }
}

/// The repository a picture would go to (`owner/name`), to fill in the form.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn github_image_repo(source: Source) -> AppResult<Option<String>> {
    Ok(source.folder().as_deref().and_then(origin_of).map(|(_, repo)| repo))
}

/// "Copy as GitHub image link…": the same as the agents' tool, the question included.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn github_image_link(source: Source, repo: Option<String>, number: Option<u64>, name: Option<String>) -> AppResult<Link> {
    let (file, data) = match &source {
        Source::File { path, root } if path.starts_with("ssh://") => {
            // (its own folder when the tab has none)
            let (dir, base) = path.rsplit_once('/').unwrap_or((path, ""));
            let root = root.as_deref().unwrap_or(dir).trim_end_matches('/');
            let rel = path.strip_prefix(root).map(|r| r.trim_start_matches('/')).unwrap_or(base);
            file_in(Path::new(root), Path::new(""), rel).await.map_err(AppError::msg)?
        }
        // (the user opened this very file: it may be anywhere on this computer)
        Source::File { path, .. } => (path.clone(), read_file(Path::new(path)).map_err(AppError::msg)?),
        Source::Review { review } => (SHOT.to_string(), crate::review::review_store().shot(review).ok_or_else(|| AppError::msg("The page has no screenshot yet"))?.data),
    };
    attach(Job { by: "You".into(), repo, folder: source.folder(), file, data, number, name, mcp: false, away: false, own: true }).await.map_err(AppError::msg)
}

// ------------------------------------------------------------------ by an agent

/// The tool for an agent in `scope`; `by` is the agent, for the user.
pub fn tool(scope: &Scope, by: &str) -> Option<Arc<dyn Tool>> {
    (scope.review && !scope.unattended && scope.room.is_none()).then(|| Arc::new(AttachImage { scope: scope.clone(), by: by.into() }) as Arc<dyn Tool>)
}

struct AttachImage {
    scope: Scope,
    by: String,
}

fn text(input: &Value, key: &str) -> Option<String> {
    input[key].as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from)
}

fn number(input: &Value) -> Result<Option<u64>, String> {
    match &input["number"] {
        Value::Null => Ok(None),
        v => match v.as_u64().or_else(|| v.as_str()?.trim().trim_start_matches('#').parse().ok()).filter(|n| *n > 0) {
            Some(n) => Ok(Some(n)),
            None => Err("`number` is an issue's or pull request's number.".into()),
        },
    }
}

impl AttachImage {
    async fn job(&self, input: &Value, ctx: &ToolCtx) -> Result<Job, String> {
        let image = text(input, "image").ok_or("Missing required string parameter `image`.")?;
        let number = number(input)?;
        let which = image.strip_prefix("review:");
        let (file, data) = match which {
            Some(which) => {
                let (of, shot) = crate::agent_tools::review_shot(&self.scope, which)?;
                (format!("{SHOT} of {of}"), shot.data)
            }
            None => {
                let folder = self.scope.folder.as_deref().ok_or("This session has no project folder: attach a Review tab's screenshot (`review:last`) instead.")?;
                file_in(folder, &ctx.cwd, &image).await?
            }
        };
        // (the page's address doesn't belong in the link)
        let name = text(input, "name").or_else(|| which.map(|_| SHOT.into()));
        Ok(Job { by: self.by.clone(), repo: text(input, "repo"), folder: self.scope.folder.clone(), file, data, number, name, mcp: self.scope.mcp, away: ctx.away, own: false })
    }
}

#[async_trait]
impl Tool for AttachImage {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "github_attach_image".into(),
            description: "Put an image where a GitHub issue, pull request or comment can show it, and get the Markdown line for it: `![name](url)`. For a screenshot of a bug or of a finished UI change: this posts nothing, so write the text with that line yourself (with `gh`). The image goes on the repository's `devcat-assets` branch: everyone who can see the repository can see it. So look at it first: no names or data that aren't theirs to see. The user is shown the image in DevCat and allows or declines it; it waits for them (up to 10 minutes). It goes up without that question only if they turned that on for this private repository and it's your project folder's origin. If they decline, don't ask again.".into(),
            input_schema: json!({ "type": "object", "properties": {
                "image": { "type": "string", "description": "A PNG, JPEG, GIF or WebP file in the project (up to 10 MB), or `review:last` / `review:<id>` for the last review_screenshot of a Review tab" },
                "repo": { "type": "string", "description": "owner/name (default: the folder's origin)" },
                "number": { "type": "integer", "description": "The issue or pull request it's for" },
                "name": { "type": "string", "description": "What it shows, in a few words: login-500" }
            }, "required": ["image"] }),
        }
    }
    /// It publishes: not in plan mode, not by a helper.
    fn kind(&self, _: &Value, _: &ToolCtx) -> Kind {
        Kind::Exec
    }
    /// DevCat's own question ([`ask`]) is the approval, or the user's choice there ([`send`]).
    fn asks_itself(&self) -> bool {
        true
    }
    fn summary(&self, input: &Value) -> String {
        let clip = |k: &str| crate::integrations::text::clip(&text(input, k).unwrap_or_default().replace(['\n', '\r'], " "), 120);
        let to = [clip("repo"), number(input).ok().flatten().map(|n| format!("#{n}")).unwrap_or_default()].join(" ");
        format!("attach {} to {}", clip("image"), if to.trim().is_empty() { "GitHub" } else { to.trim() })
    }
    fn timeout(&self, _: &Value) -> Duration {
        CONFIRM + Duration::from_secs(5 * 60)
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput {
        let done = match self.job(&input, ctx).await {
            Ok(job) => attach(job).await,
            Err(e) => Err(e),
        };
        match done {
            Ok(l) => ToolOutput::ok(format!("{}\n\n{}{}", l.markdown, l.url, if l.existed { "\n(The same image was there already.)" } else { "" })),
            Err(e) => ToolOutput::err(e),
        }
    }
}

#[cfg(test)]
mod tests;
