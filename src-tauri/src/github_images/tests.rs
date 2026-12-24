use super::*;
use crate::tickets::mock_github::{Gh, MockGithub};

fn account(api: &str, from: &str) -> Account {
    Account { from: from.into(), api: api.into(), token: "tok-1".into() }
}

fn picture() -> Vec<u8> {
    clean::tests::a_png("HOME-ADDRESS")
}

/// A folder whose git `origin` is `url` (empty: it has none).
fn folder(name: &str, url: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("devcat-gh-origin-{name}"));
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    let origin = if url.is_empty() { String::new() } else { format!("[remote \"origin\"]\n\turl = {url}\n") };
    std::fs::write(dir.join(".git/config"), origin).unwrap();
    dir
}

/// An agent's, working in a folder of acme/app.
fn job(number: Option<u64>, name: &str) -> Job {
    static APP: Lazy<PathBuf> = Lazy::new(|| folder("app", "git@github.com:acme/app.git"));
    Job { by: "Claude Code".into(), repo: None, folder: Some(APP.clone()), file: "shots/Login 500.png".into(), data: picture(), number, name: Some(name.into()).filter(|n: &String| !n.is_empty()), mcp: true, away: false, own: false }
}

async fn ready(gh: &MockGithub, j: Job) -> Ready {
    prepare(j, "github.com", "acme/app", vec![account(&gh.url, "a board")]).await.unwrap_or_else(|e| panic!("{e}"))
}

fn mock() -> Gh {
    Gh::new("me", "acme/app").with_issue(212, "Login answers 500", "", &[], &[])
}

fn writes(gh: &MockGithub) -> Vec<String> {
    gh.requests().iter().filter(|r| !r.starts_with("GET ")).map(|r| r.split(' ').take(2).collect::<Vec<_>>().join(" ")).collect()
}

#[tokio::test]
async fn a_picture_goes_on_a_branch_of_its_own() {
    let gh = MockGithub::start(mock()).await;
    let r = ready(&gh, job(Some(212), "")).await;
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    let path = format!("issues/212/{day}-login-500.png");
    assert_eq!((r.ask.path.as_str(), r.ask.repo.as_str(), r.ask.title.as_deref(), r.ask.public), (path.as_str(), "acme/app", Some("Login answers 500"), false));
    assert!(writes(&gh).is_empty(), "nothing is written before the user's answer");

    let link = upload(&r).await.unwrap();
    let url = format!("https://github.com/acme/app/blob/devcat-assets/{path}?raw=true");
    assert_eq!(link, Link { markdown: format!("![login-500]({url})"), url, path: path.clone(), existed: false });
    assert_eq!(writes(&gh), ["POST /repos/acme/app/git/trees", "POST /repos/acme/app/git/commits", "POST /repos/acme/app/git/refs", &format!("PUT /repos/acme/app/contents/{path}")]);
    assert!(gh.requests().iter().any(|r| r.contains("/git/commits") && r.contains("\"parents\":[]")), "no history in common with the code");
    {
        let g = gh.gh.lock();
        assert_eq!(g.files[0].2, clean::clean(&picture()).unwrap().1, "the cleaned picture");
        assert!(!g.files[0].2.windows(4).any(|w| w == b"HOME"));
    }

    // the same picture again, for another issue: no second copy, and the branch is used as it is
    let before = writes(&gh).len();
    let again = upload(&ready(&gh, job(None, "other")).await).await.unwrap();
    assert_eq!((again.url, again.existed, writes(&gh).len()), (link.url, true, before));

    // another picture of that name gets one of its own
    let mut other = job(Some(212), "login-500");
    other.data = b"GIF89a\x01\0\x01\0\0\0\0;".to_vec();
    assert!(upload(&ready(&gh, other).await).await.unwrap().url.contains(&format!("{day}-login-500.gif")));
    let mut other = job(Some(212), "login 500.png");
    other.data = [&picture()[..33], &picture()[33..]].concat();
    other.data[20] = 9;
    assert!(upload(&ready(&gh, other).await).await.unwrap().url.contains(&format!("{day}-login-500-2.png")));
}

#[tokio::test]
async fn the_first_account_that_can_write_is_used() {
    let (reader, writer) = (MockGithub::start(Gh { push: false, ..mock() }).await, MockGithub::start(Gh { public: true, ..mock() }).await);
    let go = |list: Vec<Account>| prepare(job(None, "x"), "github.com", "acme/app", list);
    let r = go(vec![account(&reader.url, "the ticket board “App”"), account(&writer.url, "the `gh` command")]).await.unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(r.ask.account, "the `gh` command");
    assert!(r.ask.public && r.ask.path.starts_with("misc/"));
    let e = go(vec![account(&reader.url, "the ticket board “App”")]).await.err().unwrap();
    assert!(e.contains("the ticket board “App”, me: can't write to it") && e.contains("gh auth login --hostname github.com") && !e.contains("tok-1"), "{e}");
    assert!(go(vec![]).await.err().unwrap().contains("none is signed in"));
    // a token of another repository's owner: GitHub doesn't show it
    let e = prepare(job(None, "x"), "github.com", "acme/other", vec![account(&writer.url, "a board")]).await.err().unwrap();
    assert!(e.contains("can't see it"), "{e}");
}

#[test]
fn gh_is_asked_only_for_a_token_of_that_very_host() {
    let ask = |host: &str, env_host: Option<&str>| ask_gh(tokio::process::Command::new("gh"), host, env_host);
    // the environment's tokens it doesn't get
    let hidden = |c: &tokio::process::Command| c.as_std().get_envs().filter(|(_, v)| v.is_none()).map(|(k, _)| k.to_string_lossy().into_owned()).collect::<std::collections::BTreeSet<_>>();
    let all = std::collections::BTreeSet::from(ENV_TOKENS.map(String::from));
    for host in ["git.evil.example", "github.com.evil.example", "acme.ghe.com"] {
        let c = ask(host, None).unwrap();
        assert_eq!(hidden(&c), all, "{host}");
        assert_eq!(c.as_std().get_args().collect::<Vec<_>>(), ["auth", "token", "--hostname", host]);
        assert_eq!(hidden(&ask(host, Some("ghe.acme.com")).unwrap()), all);
    }
    assert!(hidden(&ask("github.com", None).unwrap()).is_empty());
    assert!(hidden(&ask("ghe.acme.com", Some("GHE.acme.com")).unwrap()).is_empty(), "the user named that host for them");
    // `gh` reads these as github.com
    assert!(ask("x.github.com", None).is_none() && ask("", None).is_none() && ask("--help", None).is_none());
}

#[tokio::test]
async fn only_the_users_yes_to_this_picture_uploads_it() {
    let gh = MockGithub::start(mock()).await;
    let r = Arc::new(ready(&gh, job(Some(212), "x")).await);
    let id = r.ask.id.clone();
    let start = |r: &Arc<Ready>| {
        let r = r.clone();
        tokio::spawn(async move { ask(&r).await })
    };
    let shown = async || {
        while github_image_picture(id.clone()).await.is_err() {
            tokio::task::yield_now().await;
        }
    };
    for ok in [true, false] {
        let t = start(&r);
        shown().await;
        assert!(github_image_pending().await.unwrap().iter().any(|a| a.id == id && a.file == "shots/Login 500.png"));
        let shown = github_image_picture(id.clone()).await.unwrap();
        assert_eq!(shown, format!("data:image/png;base64,{}", B64.encode(&r.data)), "what is uploaded is what is shown");
        github_image_answer(id.clone(), ok, false).await.unwrap();
        assert_eq!(t.await.unwrap(), Ok(ok));
        assert!(github_image_answer(id.clone(), true, false).await.is_err(), "one answer counts once");
    }
    // the agent's turn stops: the question goes, and a late yes does nothing
    let t = start(&r);
    shown().await;
    t.abort();
    let _ = t.await;
    assert!(github_image_answer(id.clone(), true, false).await.is_err());

    // no window: nobody can be asked, so nothing is looked up or uploaded
    let e = attach(job(None, "x")).await.unwrap_err();
    assert!(e.contains("open DevCat"), "{e}");
    assert!(writes(&gh).is_empty());
}

/// The list is one for all: a test that changes it holds this, and starts with an empty one.
async fn alone() -> tokio::sync::MutexGuard<'static, ()> {
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let g = ONE.lock().await;
    crate::secrets::delete(always::KEY);
    UPLOADED.lock().clear();
    REUSED.lock().clear();
    g
}

fn at(repo: &str, id: u64) -> always::Repo {
    always::Repo { host: "github.com".into(), repo: repo.into(), id }
}

/// Sends it, and answers the question if one comes up: whether it did, and how it went.
async fn sent(r: Ready, ok: bool, always: bool) -> (bool, Result<Link, String>) {
    let id = r.ask.id.clone();
    let t = tokio::spawn(send(r));
    let mut asked = false;
    while !t.is_finished() {
        if WAITING.lock().contains_key(&id) {
            asked = true;
            github_image_answer(id.clone(), ok, always).await.unwrap();
        }
        tokio::task::yield_now().await;
    }
    (asked, t.await.unwrap())
}

#[tokio::test]
async fn always_is_turned_on_by_a_yes_in_the_window_and_only_for_that_private_repository() {
    let _g = alone().await;
    let gh = MockGithub::start(Gh { id: 7, ..mock() }).await;
    let r = || ready(&gh, job(Some(212), "x"));
    // a no with the box ticked, and a yes without it, turn nothing on
    assert_eq!(sent(r().await, false, true).await, (true, Err(DECLINED.into())));
    assert!(sent(r().await, true, false).await.1.is_ok() && always::list().is_empty());
    // nor does an answer nobody waits for any more
    let late = r().await;
    let id = late.ask.id.clone();
    let t = tokio::spawn(async move { ask(&late).await });
    while !WAITING.lock().contains_key(&id) {
        tokio::task::yield_now().await;
    }
    t.abort();
    let _ = t.await;
    assert!(github_image_answer(id, true, true).await.is_err() && always::list().is_empty());

    assert!(sent(r().await, true, true).await.0);
    assert_eq!(always::list(), [at("acme/app", 7)]);
    let mut new = job(Some(212), "new");
    new.data = b"GIF89a\x01\0\x01\0\0\0\0;".to_vec();
    let (asked, link) = sent(ready(&gh, new).await, false, false).await;
    assert!(!asked && !link.unwrap().existed, "it goes up without a question");
    // a phone's or a chat app's still asks
    assert_eq!(sent(Ready { away: true, ..r().await }, false, false).await, (true, Err(DECLINED.into())));
    // however the name is written; but not another repository, host, or one made anew under that name
    assert!(always::is_on(&at("Acme/APP", 7), true));
    assert!(!always::is_on(&at("acme/other", 8), true));
    assert!(!always::is_on(&always::Repo { host: "ghe.acme.com".into(), ..at("acme/app", 7) }, true));
    assert_eq!(always::list().len(), 1);
    gh.gh.lock().id = 9;
    assert!(sent(r().await, false, false).await.0);
    assert!(always::list().is_empty(), "the one it was is gone");
    // off counts from the next upload on
    always::turn_on(at("acme/app", 9)).unwrap();
    assert!(!sent(r().await, false, false).await.0);
    github_image_always_off("github.com".into(), "ACME/app".into()).await.unwrap();
    assert!(sent(r().await, false, false).await.0);
}

#[tokio::test]
async fn a_repository_that_isnt_surely_private_asks_and_is_taken_off() {
    let _g = alone().await;
    let private = Gh { id: 7, ..mock() };
    let unsaid = json!({ "id": 7, "full_name": "acme/app", "private": true, "permissions": { "push": true } });
    for (gh, public) in [
        (Gh { public: true, ..private.clone() }, true),
        (Gh { internal: true, ..private.clone() }, false),
        (Gh { canned: vec![("GET /repos/acme/app".into(), 200, unsaid)], ..private.clone() }, false),
    ] {
        let gh = MockGithub::start(gh).await;
        always::turn_on(at("acme/app", 7)).unwrap();
        always::turn_on(at("acme/other", 8)).unwrap();
        let r = ready(&gh, job(None, "x")).await;
        assert_eq!((r.ask.public, r.ask.always), (public, false), "the choice isn't offered");
        // (nor taken, whatever the window says)
        let (asked, link) = sent(r, true, true).await;
        assert!(asked && link.is_ok());
        assert_eq!(always::list(), [at("acme/other", 8)]);
        let e = private_repo("github.com", "acme/app", vec![account(&gh.url, "a board")]).await.unwrap_err();
        assert!(e.contains("isn't a private repository"), "{e}");
    }
    let gh = MockGithub::start(private).await;
    assert_eq!(private_repo("github.com", "acme/app", vec![account(&gh.url, "a board")]).await.unwrap(), at("acme/app", 7));
}

#[tokio::test]
async fn without_a_readable_list_or_a_window_nothing_goes_up_by_itself() {
    let _g = alone().await;
    let gh = MockGithub::start(Gh { id: 7, ..mock() }).await;
    crate::secrets::set(always::KEY, "{not a list").unwrap();
    assert_eq!(sent(ready(&gh, job(None, "x")).await, false, false).await, (true, Err(DECLINED.into())));
    always::turn_on(at("acme/app", 7)).unwrap();
    assert!(attach(Job { repo: Some("acme/app".into()), ..job(None, "x") }).await.unwrap_err().contains("open DevCat"));
    assert!(writes(&gh).is_empty());
}

#[tokio::test]
async fn an_agent_is_asked_unless_its_folder_is_that_repository() {
    let _g = alone().await;
    let gh = MockGithub::start(Gh { id: 7, ..mock() }).await;
    always::turn_on(at("acme/app", 7)).unwrap();
    for (name, url, there) in [
        ("same", "https://github.com/Acme/App.git", true),
        ("another", "git@github.com:acme/site.git", false),
        ("host", "git@ghe.acme.com:acme/app.git", false),
        ("none", "", false),
    ] {
        let dir = folder(name, url);
        let r = ready(&gh, Job { folder: Some(dir.clone()), ..job(None, "x") }).await;
        assert_eq!(r.ask.always, there, "{name}: the choice is offered where it counts");
        assert_eq!(sent(r, false, false).await.0, !there, "{name}");
        let _ = std::fs::remove_dir_all(dir);
    }
    assert!(sent(ready(&gh, Job { folder: None, ..job(None, "x") }).await, false, false).await.0, "no folder");
    assert_eq!(always::list(), [at("acme/app", 7)], "asking doesn't turn it off");
    // the user's own isn't tied to a folder
    assert!(!sent(ready(&gh, Job { folder: None, own: true, ..job(None, "x") }).await, false, false).await.0);
}

#[tokio::test]
async fn with_twenty_not_closed_the_next_one_asks() {
    let _g = alone().await;
    let gh = MockGithub::start(Gh { id: 7, ..mock() }).await;
    always::turn_on(at("acme/app", 7)).unwrap();
    // does the next one go up by itself?
    let next = async || {
        let r = ready(&gh, job(None, "x")).await;
        let id = r.ask.id.clone();
        (!sent(r, false, false).await.0, id)
    };
    let listed = async || github_image_uploads().await.unwrap().into_iter().map(|u| u.id).collect::<Vec<_>>();
    let mut ids = vec![];
    for _ in 0..UNSEEN_MAX {
        let (by_itself, id) = next().await;
        assert!(by_itself);
        ids.insert(0, id);
    }
    assert_eq!((ids.len(), listed().await), (20, ids.clone()), "all of them, newest first");
    let oldest = ids.pop().unwrap();
    assert!(github_image_picture(oldest.clone()).await.is_ok(), "each keeps its picture");
    assert!(!next().await.0);
    // one seen: its picture goes, and the next goes up by itself again
    github_image_seen(vec![oldest.clone()]).await.unwrap();
    assert!(github_image_picture(oldest).await.is_err());
    assert_eq!(listed().await, ids);
    // one on its way has its place too
    let going = Going::start().unwrap();
    assert!(!next().await.0);
    drop(going);
    assert!(next().await.0 && !next().await.0);
}

#[tokio::test]
async fn remove_takes_away_only_what_this_devcat_added() {
    let _g = alone().await;
    let gh = MockGithub::start(Gh { id: 7, ..mock() }).await;
    always::turn_on(at("acme/app", 7)).unwrap();
    // (a picture of its own for each `n`)
    let of = |n: u8, name: &str| Job { data: [&b"GIF89a"[..], &[n, 0, 1, 0, 0, 0, 0, b';']].concat(), ..job(None, name) };
    let up = async |n: u8, name: &str| {
        let r = ready(&gh, of(n, name)).await;
        let id = r.ask.id.clone();
        (id, sent(r, false, false).await.1.unwrap())
    };
    let deleted = || gh.sent("DELETE ").len();
    let (first, _) = up(1, "first").await;
    assert!(github_image_picture(first.clone()).await.unwrap().starts_with("data:image/gif;base64,"));
    // the same picture again: not that upload's to remove, and the first one's file is in use twice
    let (again, same) = up(1, "second").await;
    assert!(same.existed && github_image_remove(again).await.is_err());
    assert!(github_image_remove(first).await.unwrap_err().to_string().contains("A later upload got this same image"));
    // also when the user was asked about the later one
    let (second, _) = up(2, "second").await;
    assert!(upload(&ready(&gh, of(2, "for another issue")).await).await.unwrap().existed);
    assert!(github_image_remove(second).await.is_err());
    assert!(github_image_remove("other".into()).await.is_err());
    assert_eq!(deleted(), 0);

    // GitHub refuses: it says so, and can be tried again
    let (id, link) = up(3, "third").await;
    let at = format!("DELETE /repos/acme/app/contents/{}", link.path);
    gh.gh.lock().canned.push((at, 403, json!({ "message": "Protected branch" })));
    let e = github_image_remove(id.clone()).await.unwrap_err().to_string();
    assert!(e.contains("Protected branch") && !e.contains("tok-1"), "{e}");
    gh.gh.lock().canned.clear();
    // two windows at once: one removal, and both are told it's gone
    let before = deleted();
    let (a, b) = tokio::join!(github_image_remove(id.clone()), github_image_remove(id.clone()));
    assert!(a.is_ok() && b.is_ok());
    assert_eq!(deleted() - before, 1);
    assert!(github_image_picture(id.clone()).await.is_err() && !github_image_uploads().await.unwrap().iter().any(|u| u.id == id));

    // another file under that path since: not ours
    let (id, link) = up(3, "third").await;
    gh.gh.lock().files = vec![(BRANCH.into(), link.path, b"theirs".to_vec())];
    assert!(github_image_remove(id).await.unwrap_err().to_string().contains("does not match"));
    assert_eq!(gh.gh.lock().files.len(), 1);
}

#[tokio::test]
async fn an_agent_attaches_only_images_inside_its_folder() {
    let dir = std::env::temp_dir().join(format!("devcat-gh-image-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(dir.join("app/shots")).unwrap();
    for f in ["app/shots/a.png", "secret.png"] {
        std::fs::write(dir.join(f), picture()).unwrap();
    }
    let app = dir.join("app");
    let get = |cwd: &Path, p: &str| {
        let (app, cwd, p) = (app.clone(), cwd.to_path_buf(), p.to_string());
        async move { file_in(&app, &cwd, &p).await.map(|(f, _)| f) }
    };
    let a = Path::new("shots").join("a.png").to_string_lossy().into_owned();
    assert_eq!(get(&app, "shots/a.png").await.unwrap(), a);
    assert_eq!(get(&app.join("shots"), "a.png").await.unwrap(), a);
    assert_eq!(get(&app, &app.join("shots/a.png").to_string_lossy()).await.unwrap(), a);
    for out in ["../secret.png".to_string(), dir.join("secret.png").to_string_lossy().into_owned()] {
        assert!(get(&app, &out).await.unwrap_err().contains("inside the project"), "{out}");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.join("secret.png"), app.join("link.png")).unwrap();
        assert!(get(&app, "link.png").await.unwrap_err().contains("inside the project"));
    }
    assert!(get(&app, "shots").await.is_err() && get(&app, "none.png").await.is_err());
    std::fs::File::create(app.join("big.png")).unwrap().set_len(MAX as u64 + 1).unwrap();
    assert!(get(&app, "big.png").await.unwrap_err().contains("over 10 MB"));
    let root = app.ancestors().last().unwrap().to_path_buf();
    assert!(file_in(&root, &app, "shots/a.png").await.unwrap_err().contains("whole home folder"));
    assert!(file_in(&dirs::home_dir().unwrap(), &app, "shots/a.png").await.is_err());
    // on an SSH host: plain names in the folder only (refused before anything connects)
    for out in ["/etc/logo.png", "../x.png", ".ssh/x.png", "a\nb.png"] {
        assert!(file_in(Path::new("ssh://web/srv/app"), Path::new("/"), out).await.unwrap_err().contains("inside the project"), "{out}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn which_repository_and_host() {
    let board = |site: &str, project: &str| serde_json::from_value::<crate::tickets::Board>(json!({ "name": "", "kind": "github", "site": site, "project": project })).unwrap();
    let boards = [board("https://ghe.acme.com/api/v3", "team/site")];
    let gh = || Some((String::new(), "acme/app".to_string()));
    assert_eq!(place(None, gh(), &boards).unwrap(), (String::new(), "acme/app".into()));
    assert_eq!(place(Some("Acme/App"), gh(), &boards).unwrap().0, "");
    assert_eq!(web_host(&place(Some("team/site"), gh(), &boards).unwrap().0), "ghe.acme.com");
    assert_eq!(place(Some("acme/docs"), Some(("ghe.acme.com".into(), "acme/app".into())), &[]).unwrap().0, "ghe.acme.com");
    assert!(place(None, None, &boards).is_err());
    for bad in ["app", "a/b/c", "a/..", "a/b?x=1", "https://github.com/a/b"] {
        assert!(place(Some(bad), gh(), &boards).is_err(), "{bad}");
    }
}

#[test]
fn names_and_the_tool() {
    assert_eq!(slug("  Login 500: “before”](x) "), "login-500-before-x");
    assert_eq!((slug("../../x"), slug("…"), slug(&"a".repeat(99)).len()), ("x".into(), "image".into(), 60));
    assert_eq!(blob_sha(b"hello\n"), "ce013625030ba8dba906f756967f9e9ca394464a");

    let scope = |s: Scope| tool(&s, "Claude Code");
    let t = scope(Scope { review: true, mcp: true, ..Default::default() }).unwrap();
    assert!(t.asks_itself() && t.kind(&json!({}), &ToolCtx::at("/tmp")) == Kind::Exec);
    assert_eq!(t.summary(&json!({ "image": "a.png", "repo": "acme/app", "number": "#7" })), "attach a.png to acme/app #7");
    assert!(scope(Scope { mcp: true, ..Default::default() }).is_none(), "a phone's, a chat app's or a job's chat");
    assert!(scope(Scope { review: true, unattended: true, ..Default::default() }).is_none());
    assert!(scope(Scope { review: true, room: Some("r".into()), ..Default::default() }).is_none());
    assert!(number(&json!({ "number": 0 })).is_err() && number(&json!({ "number": "x" })).is_err());
}
