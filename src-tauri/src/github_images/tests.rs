use super::*;
use crate::tickets::mock_github::{Gh, MockGithub};

fn account(api: &str, from: &str) -> Account {
    Account { from: from.into(), api: api.into(), token: "tok-1".into() }
}

fn picture() -> Vec<u8> {
    clean::tests::a_png("HOME-ADDRESS")
}

fn job(number: Option<u64>, name: &str) -> Job {
    Job { by: "Claude Code".into(), repo: None, folder: None, file: "shots/Login 500.png".into(), data: picture(), number, name: Some(name.into()).filter(|n: &String| !n.is_empty()) }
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
    assert_eq!(link, Link { markdown: format!("![login-500]({url})"), url, existed: false });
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
        github_image_answer(id.clone(), ok).await.unwrap();
        assert_eq!(t.await.unwrap(), Ok(ok));
        assert!(github_image_answer(id.clone(), true).await.is_err(), "one answer counts once");
    }
    // the agent's turn stops: the question goes, and a late yes does nothing
    let t = start(&r);
    shown().await;
    t.abort();
    let _ = t.await;
    assert!(github_image_answer(id.clone(), true).await.is_err());

    // no window: nobody can be asked, so nothing is looked up or uploaded
    let e = attach(job(None, "x")).await.unwrap_err();
    assert!(e.contains("open DevCat"), "{e}");
    assert!(writes(&gh).is_empty());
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
