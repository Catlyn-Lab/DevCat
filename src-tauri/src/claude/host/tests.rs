//! With real processes: this test program runs again as the terminal host (`child_host`, started by the code
//! under test) and as DevCats that die, quit and come back (`child_app`, told what to do line by line).
use super::*;
use crate::claude::pty;
use serde_json::json;
use std::io::{BufRead, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Instant;

/// What a child process should pretend (`DEVCAT_T_<what>`).
pub(super) fn pretend(what: &str) -> Option<String> {
    std::env::var(format!("DEVCAT_T_{what}")).ok()
}

pub(super) fn host_command(exe: &Path, dir: &Path) -> Command {
    let mut c = Command::new(exe);
    c.args(["--exact", "claude::host::tests::child_host", "--ignored", "--nocapture"]).env("DEVCAT_T_HOST", dir);
    c
}

pub(super) fn hurry(mut run: RunFile) -> RunFile {
    let ms = |what: &str| pretend(what).map(|v| v.parse().unwrap());
    run.idle_ms = ms("IDLE").unwrap_or(1500);
    run.alone_ms = ms("ALONE").unwrap_or(60_000);
    run
}

#[test]
#[ignore = "the terminal host of the tests below"]
fn child_host() {
    let Some(dir) = std::env::var_os("DEVCAT_T_HOST") else { return };
    std::process::exit(main(Path::new(&dir)));
}

#[test]
#[ignore = "a DevCat of the tests below"]
fn child_app() {
    let Some(data) = pretend("APP") else { return };
    crate::rt::block_on(app(PathBuf::from(data)));
}

async fn app(data: PathBuf) {
    use base64::Engine;
    static SEEN: once_cell::sync::Lazy<parking_lot::Mutex<std::collections::HashMap<String, (usize, bool)>>> = once_cell::sync::Lazy::new(Default::default);
    static TOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    crate::events::add_tap(|e, v| {
        let id = v["id"].as_str().unwrap_or_default().to_string();
        match e {
            "pty-output" => SEEN.lock().entry(id).or_default().0 += base64::engine::general_purpose::STANDARD.decode(v["data"].as_str().unwrap()).unwrap().len(),
            "pty-exit" => SEEN.lock().entry(id).or_default().1 = true,
            "terminals-adopted" => TOLD.store(true, std::sync::atomic::Ordering::SeqCst),
            _ => {}
        }
    });
    crate::notify::hooks::start().await.unwrap();
    init(&data);
    let (tx, mut lines) = tokio::sync::mpsc::unbounded_channel();
    std::thread::spawn(move || std::io::stdin().lines().map_while(Result::ok).for_each(|l| drop(tx.send(l))));
    while let Some(l) = lines.recv().await {
        let q: Value = serde_json::from_str(&l).unwrap();
        let id = q["id"].as_str().unwrap_or_default().to_string();
        let a = match q["do"].as_str().unwrap() {
            "open" => {
                let args = q["args"].as_array().unwrap().iter().map(|a| a.as_str().unwrap().to_string()).collect();
                let r = pty::open(crate::events::sink(), q["cwd"].as_str().unwrap_or("/tmp"), q["program"].as_str().map(str::to_string), args, vec![("DEVCAT_X".into(), "from the app".into())], 80, 24, q["origin"].as_str().unwrap_or("desktop")).await;
                r.map_or_else(|e| json!({ "error": e.to_string() }), |id| json!(id))
            }
            "recover" => json!(crate::page_crash::page_recover(crate::events::Owner("main".into())).await.unwrap()),
            "adopted" => json!(crate::page_crash::page_adopted(crate::events::Owner("other".into())).await.unwrap()),
            "owned" => json!(pty::owned_by(q["window"].as_str().unwrap()).iter().map(|t| &t.id).collect::<Vec<_>>()),
            // `terminals-adopted` came
            "told" => json!(TOLD.load(std::sync::atomic::Ordering::SeqCst)),
            "text" => json!(pty::scrollback(&id).map(|b| String::from_utf8_lossy(&b).into_owned()).ok()),
            "size" => json!(pty::info(&id).map(|i| [i.cols, i.rows]).ok()),
            "seen" => json!(SEEN.lock().get(&id).copied().unwrap_or_default()),
            "write" => json!(pty::pty_write(id, q["data"].as_str().unwrap().into()).await.is_ok()),
            "resize" => json!(pty::pty_resize(id, 101, 31).await.is_ok()),
            "ack" => json!(pty::pty_ack(id, q["end"].as_u64()).await.is_ok()),
            "close" => json!(pty::pty_close(id).await.is_ok()),
            "agent" => json!(crate::notify::hooks::export(&id)),
            // in the host, and why not
            "hosted" => json!(client::hosted_for_test()),
            "quit" => {
                // on a runtime worker, as an update does
                tokio::spawn(async { pty::shutdown_all() }).await.unwrap();
                println!("\n= null");
                std::process::exit(0);
            }
            other => panic!("{other}"),
        };
        println!("\n= {a}");
    }
}

/// A DevCat in a process of its own.
struct App {
    child: Child,
    answers: mpsc::Receiver<Value>,
}

impl App {
    fn start(data: &Path, env: &[(&str, &str)]) -> App {
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["--exact", "claude::host::tests::child_app", "--ignored", "--nocapture"]).env("DEVCAT_T_APP", data);
        for (k, v) in env {
            c.env(format!("DEVCAT_T_{k}"), v);
        }
        let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let out = std::io::BufReader::new(child.stdout.take().unwrap());
        let (tx, answers) = mpsc::channel();
        std::thread::spawn(move || {
            for l in out.lines().map_while(Result::ok) {
                if let Some(a) = l.strip_prefix("= ") {
                    let _ = tx.send(serde_json::from_str(a).unwrap());
                }
            }
        });
        App { child, answers }
    }

    fn ask(&mut self, q: Value) -> Value {
        writeln!(self.child.stdin.as_mut().unwrap(), "{q}").unwrap();
        self.answers.recv_timeout(Duration::from_secs(40)).unwrap_or_else(|e| panic!("{q}: {e}"))
    }

    fn sh(&mut self, script: &str) -> String {
        let id = self.ask(json!({ "do": "open", "program": "sh", "args": ["-c", script] }));
        id.as_str().unwrap_or_else(|| panic!("{id}")).to_string()
    }

    fn text(&mut self, id: &str) -> String {
        self.ask(json!({ "do": "text", "id": id })).as_str().unwrap_or_default().to_string()
    }

    /// The terminal's text once it has `what`.
    fn until(&mut self, id: &str, what: &str) -> String {
        let mut t = String::new();
        soon(what, || {
            t = self.text(id);
            t.contains(what)
        });
        t
    }

    fn hosted(&mut self) -> u64 {
        self.ask(json!({ "do": "hosted" })).as_u64().unwrap()
    }

    /// As a crash or the Task Manager ends it.
    fn die(mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }

    fn quit(mut self) {
        self.ask(json!({ "do": "quit" }));
        self.child.wait().unwrap();
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[track_caller]
fn soon(what: &str, mut ok: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(20);
    while !ok() {
        assert!(Instant::now() < until, "not in 20 s: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// (not one that has ended and is only still listed: "Z", and "E" on macOS while the system takes it down)
fn alive(pid: &str) -> bool {
    let out = Command::new("ps").args(["-o", "stat=", "-p", pid]).output().unwrap();
    let stat = String::from_utf8_lossy(&out.stdout);
    !stat.trim().is_empty() && !stat.contains(['Z', 'E'])
}

/// `pid=<n>;` in a terminal's text.
fn pid_in(t: &str) -> String {
    t.split("pid=").nth(1).and_then(|r| r.split(';').next()).unwrap_or_else(|| panic!("no pid in {t:?}")).to_string()
}

/// A data folder with the setting on.
fn data() -> PathBuf {
    let d = std::env::temp_dir().join(format!("dch-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("terminal-host.json"), r#"{"on":true}"#).unwrap();
    d
}

fn host_pid(data: &Path) -> String {
    let out = Command::new("lsof").args(["-t", &run_of(data).endpoint]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().next().expect("the host listens").to_string()
}

fn run_of(data: &Path) -> RunFile {
    read_run_file(&data.join("terminal-host")).unwrap().expect("a host runs")
}

fn signal(sig: &str, pid: &str) {
    assert!(Command::new("kill").args([sig, pid]).status().unwrap().success());
}

fn nothing_left(data: &Path) {
    soon("host.json is gone", || !run_file(&data.join("terminal-host")).exists());
    let left: Vec<_> = std::fs::read_dir(data.join("terminal-host")).unwrap().flatten().map(|e| e.file_name()).collect();
    assert!(left.is_empty(), "{left:?}");
    std::fs::remove_dir_all(data).unwrap();
}

#[test]
fn terminals_go_on_when_devcat_dies_and_come_back() {
    let d = data();
    let mut a = App::start(&d, &[]);
    assert_eq!(a.ask(json!({ "do": "recover" }))["lost"], Value::Null);
    let id = a.sh("echo \"pid=$$; $DEVCAT_X\"; read l; echo \"got $l\"; sleep 1; echo 'while away'; read l; echo \"then $l\"; read l");
    let phone = a.ask(json!({ "do": "open", "program": "cat", "args": [], "origin": "phone:Test" }));
    let t = a.until(&id, "from the app");
    let pid = pid_in(&t);
    assert_eq!(a.hosted(), 2);
    a.ask(json!({ "do": "resize", "id": id }));
    a.ask(json!({ "do": "write", "id": id, "data": "one\r" }));
    a.until(&id, "got one");
    let host = host_pid(&d);
    a.die();
    std::thread::sleep(Duration::from_millis(1500));
    assert!(alive(&pid) && alive(&host), "the program and the host go on");

    let mut b = App::start(&d, &[]);
    let r = b.ask(json!({ "do": "recover" }));
    assert_eq!((&r["lost"], &r["ended"]), (&json!("died"), &json!(0)));
    let ids: Vec<&Value> = r["terminals"].as_array().unwrap().iter().map(|t| &t["id"]).collect();
    assert_eq!(ids, [&json!(id), &phone]);
    assert_eq!(b.ask(json!({ "do": "recover" }))["lost"], Value::Null, "said once");
    let t = b.text(&id);
    assert!(t.contains("got one") && t.contains("while away"), "the screen so far, also from while no DevCat ran: {t:?}");
    assert_eq!(b.ask(json!({ "do": "size", "id": id })), json!([101, 31]));
    b.ask(json!({ "do": "write", "id": id, "data": "two\r" }));
    let t = b.until(&id, "then two");
    assert_eq!(t.matches("while away").count(), 1, "nothing twice: {t:?}");
    assert_eq!(pid_in(&t), pid, "the same program");

    b.quit();
    assert!(!alive(&pid), "quitting ends it");
    soon("the host is gone", || !alive(&host));
    nothing_left(&d);
}

#[test]
fn a_slow_window_holds_the_program_through_the_host_and_loses_nothing() {
    const ALL: u64 = 12_000_000;
    let d = data();
    let mut a = App::start(&d, &[]);
    let id = a.sh(&format!("read l; head -c {ALL} /dev/zero | tr '\\0' x; read l; head -c {ALL} /dev/zero | tr '\\0' y; echo; echo all-of-it; read l"));
    a.ask(json!({ "do": "ack", "id": id, "end": 0 }));
    a.ask(json!({ "do": "write", "id": id, "data": "\r" }));
    let seen = |a: &mut App| a.ask(json!({ "do": "seen", "id": id }))[0].as_u64().unwrap();
    std::thread::sleep(Duration::from_secs(3));
    let n = seen(&mut a);
    assert!(n > 0 && n < 3_000_000, "{n} bytes given to a window that answers nothing");
    let started = Instant::now();
    while seen(&mut a) < ALL {
        let n = seen(&mut a);
        a.ask(json!({ "do": "ack", "id": id, "end": n }));
        assert!(started.elapsed() < Duration::from_secs(40), "stuck at {n}");
    }
    // DevCat dies while the program is in the middle of the next part: it goes on without waiting
    a.ask(json!({ "do": "write", "id": id, "data": "\r" }));
    // (more than the echo of what was typed)
    soon("the next part begins", || seen(&mut a) > ALL + 100_000);
    a.die();
    std::thread::sleep(Duration::from_secs(2));
    let mut b = App::start(&d, &[]);
    b.ask(json!({ "do": "recover" }));
    let t = b.until(&id, "all-of-it");
    assert!(t.len() > 400_000 && t.len() <= 1024 * 1024 + 64, "what is kept is bounded: {}", t.len());
    b.quit();
    nothing_left(&d);
}

#[test]
fn a_closed_tab_ends_everything_it_started_and_an_idle_host_exits() {
    let d = data();
    let mut a = App::start(&d, &[]);
    let id = a.sh("sh -c 'trap \"\" HUP TERM; exec sleep 300' & echo \"pid=$!;\"; wait");
    let helper = pid_in(&a.until(&id, ";"));
    let host = host_pid(&d);
    a.ask(json!({ "do": "close", "id": id }));
    soon("the helper ends", || !alive(&helper));
    soon("pty-exit", || a.ask(json!({ "do": "seen", "id": id }))[1] == true);
    soon("an idle host exits, also with DevCat open", || !alive(&host));
    // and the next terminal starts another
    let id = a.sh("echo again; exit 3");
    soon("pty-exit", || a.ask(json!({ "do": "seen", "id": id }))[1] == true);
    // DevCat is gone right after a tab closed: the program is ended all the same
    let id = a.sh("trap '' HUP TERM INT; echo \"pid=$$;\"; while :; do sleep 1; done");
    let stubborn = pid_in(&a.until(&id, ";"));
    a.ask(json!({ "do": "close", "id": id }));
    // (the host answers in order: it has the close)
    a.sh("true");
    a.die();
    soon("it ends", || !alive(&stubborn));
    nothing_left(&d);
}

#[test]
fn a_program_that_does_not_start_is_an_error_not_a_second_try() {
    let d = data();
    let mut a = App::start(&d, &[]);
    let r = a.ask(json!({ "do": "open", "program": "/no/such/program", "args": [] }));
    assert!(r["error"].as_str().unwrap().contains("Failed to start terminal program"), "{r}");
    a.quit();
    nothing_left(&d);
}

#[test]
fn a_host_of_another_protocol_is_ended_and_replaced() {
    let d = data();
    let mut old = App::start(&d, &[("PROTOCOL", "7")]);
    let id = old.sh("echo \"pid=$$;\"; read l");
    let pid = pid_in(&old.until(&id, ";"));
    old.die();
    let mut new = App::start(&d, &[]);
    let r = new.ask(json!({ "do": "recover" }));
    assert_eq!((&r["lost"], &r["ended"], &r["terminals"]), (&json!("died"), &json!(1), &json!([])));
    assert!(!alive(&pid), "nothing is left that no DevCat shows");
    let id = new.sh("echo hello; read l");
    new.until(&id, "hello");
    assert_eq!(new.hosted(), 1);
    new.quit();
    nothing_left(&d);
}

#[test]
fn a_host_of_another_version_keeps_its_terminals_until_the_last_one_ends() {
    let d = data();
    let mut old = App::start(&d, &[("VERSION", "0.0.1"), ("IDLE", "60000")]);
    let id = old.sh("echo hi; read l");
    old.until(&id, "hi");
    let host = host_pid(&d);
    old.die();
    let mut new = App::start(&d, &[]);
    assert_eq!(new.ask(json!({ "do": "recover" }))["terminals"][0]["id"], json!(id));
    let second = new.sh("echo hi; read l");
    assert_eq!(host_pid(&d), host, "one host at a time");
    for id in [&id, &second] {
        new.ask(json!({ "do": "close", "id": id }));
    }
    soon("both end", || new.hosted() == 0);
    let id = new.sh("echo third; read l");
    new.until(&id, "third");
    assert!(!alive(&host) && host_pid(&d) != host, "this version's host");
    new.quit();
    nothing_left(&d);
}

#[test]
fn a_host_that_answers_late_is_taken_over_then_and_the_page_is_told() {
    let d = data();
    let mut a = App::start(&d, &[]);
    let id = a.sh("echo \"pid=$$;\"; read l; echo \"got $l\"; read l");
    let pid = pid_in(&a.until(&id, ";"));
    let host = host_pid(&d);
    signal("-STOP", &host);
    a.die();
    let mut b = App::start(&d, &[]);
    assert_eq!(b.ask(json!({ "do": "recover" })), json!({ "lost": null, "terminals": [], "ended": 0 }), "the page doesn't wait for ever");
    let own = b.sh("echo mine; read l");
    b.until(&own, "mine");
    assert_eq!((b.hosted(), b.ask(json!({ "do": "told" }))), (0, json!(false)));
    signal("-CONT", &host);
    soon("the page is told", || b.ask(json!({ "do": "told" })) == true);
    let r = b.ask(json!({ "do": "adopted" }));
    let ids: Vec<&Value> = r["terminals"].as_array().unwrap().iter().map(|t| &t["id"]).collect();
    assert_eq!((&r["lost"], ids), (&json!("died"), vec![&json!(id)]), "only what came back");
    assert_eq!(b.ask(json!({ "do": "owned", "window": "other" })), json!([id]), "the window that asked has it");
    assert_eq!(b.ask(json!({ "do": "adopted" })), Value::Null, "said once");
    b.ask(json!({ "do": "write", "id": id, "data": "one\r" }));
    b.until(&id, "got one");
    // new ones run there again
    b.sh("read l");
    assert_eq!(b.hosted(), 2);
    b.quit();
    assert!(!alive(&pid), "quitting ends it");
    soon("the host is gone", || !alive(&host));
    nothing_left(&d);
}

#[test]
fn quitting_ends_a_host_that_was_not_taken_over() {
    for answers in [false, true] {
        let d = data();
        let mut a = App::start(&d, &[]);
        let id = a.sh("trap '' HUP; echo \"pid=$$;\"; while :; do sleep 1; done");
        let pid = pid_in(&a.until(&id, ";"));
        let host = host_pid(&d);
        signal("-STOP", &host);
        a.die();
        let mut b = App::start(&d, &[]);
        b.ask(json!({ "do": "recover" }));
        if answers {
            signal("-CONT", &host);
        }
        b.quit();
        if !answers {
            assert!(alive(&host) && !run_file(&d.join("terminal-host")).exists(), "no later DevCat looks for it");
            signal("-CONT", &host);
        }
        soon("host and program end", || !alive(&pid) && !alive(&host));
        nothing_left(&d);
    }
    // right after the start, while it's being taken over
    let d = data();
    let mut a = App::start(&d, &[]);
    let id = a.sh("echo \"pid=$$;\"; read l");
    let pid = pid_in(&a.until(&id, ";"));
    a.die();
    App::start(&d, &[]).quit();
    soon("the program ends", || !alive(&pid));
    nothing_left(&d);
}

#[test]
fn a_host_json_that_cannot_be_read_ends_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let d = data();
    let mut a = App::start(&d, &[]);
    let id = a.sh("echo \"pid=$$;\"; read l");
    let pid = pid_in(&a.until(&id, ";"));
    let host = host_pid(&d);
    a.die();
    let file = run_file(&d.join("terminal-host"));
    let mode = |m| std::fs::set_permissions(&file, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    let mut b = App::start(&d, &[]);
    b.ask(json!({ "do": "recover" }));
    // (the host looks every 375 ms)
    std::thread::sleep(Duration::from_secs(2));
    assert!(alive(&pid) && alive(&host), "neither the host nor the next DevCat takes it for gone");
    mode(0o600);
    soon("the page is told", || b.ask(json!({ "do": "told" })) == true);
    b.die();
    assert!(alive(&pid));
    // another host's: nobody finds this one any more
    let run = run_of(&d);
    write_private(&file, &RunFile { token: nonce(), ..run }).unwrap();
    soon("host and program end", || !alive(&pid) && !alive(&host));
    assert!(file.exists(), "not its own to remove");
    std::fs::remove_file(&file).unwrap();
    nothing_left(&d);
}

#[test]
fn a_host_that_is_killed_leaves_nothing_and_is_replaced() {
    let d = data();
    let mut a = App::start(&d, &[]);
    let id = a.sh("trap '' HUP; echo \"pid=$$;\"; while :; do sleep 1; done");
    let pid = pid_in(&a.until(&id, ";"));
    Command::new("kill").args(["-9", &host_pid(&d)]).status().unwrap();
    soon("pty-exit", || a.ask(json!({ "do": "seen", "id": id }))[1] == true);
    soon("the program is ended", || !alive(&pid));
    let id = a.sh("echo hello; read l");
    a.until(&id, "hello");
    assert_eq!(a.hosted(), 1);
    a.quit();
    nothing_left(&d);
}

#[test]
fn terminals_no_devcat_comes_back_for_are_ended() {
    let d = data();
    let mut a = App::start(&d, &[("ALONE", "2500")]);
    let id = a.sh("trap '' HUP TERM; echo \"pid=$$;\"; while :; do sleep 1; done");
    let pid = pid_in(&a.until(&id, ";"));
    std::thread::sleep(Duration::from_secs(3));
    assert!(alive(&pid), "not while DevCat is there");
    a.die();
    std::thread::sleep(Duration::from_secs(1));
    assert!(alive(&pid));
    soon("they are ended", || !alive(&pid));
    nothing_left(&d);

    // and on SIGTERM (a log-out)
    let d = data();
    let mut a = App::start(&d, &[]);
    let id = a.sh("echo \"pid=$$;\"; read l");
    let pid = pid_in(&a.until(&id, ";"));
    let host = host_pid(&d);
    a.die();
    Command::new("kill").arg(&host).status().unwrap();
    soon("host and program end", || !alive(&pid) && !alive(&host));
    nothing_left(&d);
}

#[test]
fn claudes_hooks_keep_their_address() {
    use std::os::unix::fs::PermissionsExt;
    let d = data();
    let claude = d.join("claude");
    // stands for Claude Code: each line typed is posted as a hook to the address it was started with
    std::fs::write(&claude, "#!/bin/sh\nstty -echo\necho \"ready $1\"\nwhile read l; do curl -s -m 3 -X POST --data-binary \"$l\" \"$DEVCAT_HOOK_URL\"; echo posted; done\n").unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut a = App::start(&d, &[]);
    let id = a.ask(json!({ "do": "open", "program": claude, "args": [] })).as_str().unwrap().to_string();
    a.until(&id, "ready --settings");
    let hook = |a: &mut App, h: &str| a.ask(json!({ "do": "write", "id": id, "data": format!("{h}\r") }));
    let status = |a: &mut App, s: &str| soon(s, || a.ask(json!({ "do": "agent", "id": id }))["status"] == s);
    hook(&mut a, r#"{"hook_event_name":"UserPromptSubmit","session_id":"S1","cwd":"/p"}"#);
    status(&mut a, "working");
    let was = a.ask(json!({ "do": "agent", "id": id }));
    a.die();
    let mut b = App::start(&d, &[]);
    b.ask(json!({ "do": "recover" }));
    assert_eq!(b.ask(json!({ "do": "agent", "id": id })), was, "the status is known at once");
    hook(&mut b, r#"{"hook_event_name":"Stop"}"#);
    status(&mut b, "idle");
    let now = b.ask(json!({ "do": "agent", "id": id }));
    assert!(now["sessionId"] == "S1" && now["lastTurnMs"].as_i64().unwrap() > 0, "{now}");
    b.quit();
    std::fs::remove_file(claude).unwrap();
    nothing_left(&d);
}

#[test]
fn a_status_written_into_the_terminal_is_followed_through_the_host() {
    use std::os::unix::fs::PermissionsExt;
    let d = data();
    let agy = d.join("agy");
    // stands for `agy`: each line typed comes out as its status
    // (`flood`: more output than the host keeps)
    std::fs::write(&agy, "#!/bin/sh\nstty -echo\necho \"ready $AGY_CLI_OSC7501;\"\nwhile read l; do if [ \"$l\" = flood ]; then yes xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx | head -n 50000; echo flooded; else printf '\\033]7501;%s:app=antigravity\\007' \"$l\"; fi; done\n").unwrap();
    std::fs::set_permissions(&agy, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut a = App::start(&d, &[]);
    let id = a.ask(json!({ "do": "open", "program": agy, "args": [], "cwd": d })).as_str().unwrap().to_string();
    a.until(&id, "ready on;");
    assert_eq!(a.hosted(), 1);
    let say = |a: &mut App, l: &str| a.ask(json!({ "do": "write", "id": id, "data": format!("{l}\r") }));
    let status = |a: &mut App, s: &str| soon(s, || a.ask(json!({ "do": "agent", "id": id }))["status"] == s);
    say(&mut a, "state=working");
    status(&mut a, "working");
    a.die();
    let mut b = App::start(&d, &[]);
    b.ask(json!({ "do": "recover" }));
    status(&mut b, "working");
    say(&mut b, "state=blocked:kind=permission");
    status(&mut b, "waiting");
    say(&mut b, "state=done");
    status(&mut b, "idle");

    // a turn whose start is no longer in the kept output still has its end after a restart
    say(&mut b, "state=working");
    status(&mut b, "working");
    say(&mut b, "flood");
    b.until(&id, "flooded");
    b.die();
    let mut c = App::start(&d, &[]);
    c.ask(json!({ "do": "recover" }));
    status(&mut c, "working");
    say(&mut c, "state=done");
    status(&mut c, "idle");
    assert!(c.ask(json!({ "do": "agent", "id": id }))["lastTurnMs"].as_i64().is_some_and(|ms| ms > 0), "the turn was known to run");
    c.quit();
    std::fs::remove_file(agy).unwrap();
    nothing_left(&d);
}

/// Greet the host as someone who thinks the token is `token`.
async fn greet(run: &RunFile, token: &str, protocol: u32, want: &str) -> io::Result<Welcome> {
    let s = os::connect(&run.endpoint).await?;
    let (mut r, mut w) = tokio::io::split(s);
    let mine = nonce();
    send(&mut w, &Hello { protocol, version: "9".into(), nonce: mine.clone() }).await?;
    let c: Challenge = greeting(&mut r).await?;
    assert!(proves(&c.proof, &run.token, "host", &mine, &c.nonce));
    assert!(!proves(&c.proof, &run.token, "app", &mine, &c.nonce), "its own proof can't be sent back to it");
    send(&mut w, &super::Answer { proof: proof(token, "app", &mine, &c.nonce), want: want.into() }).await?;
    greeting(&mut r).await
}

#[tokio::test]
async fn only_who_knows_the_token_gets_in() {
    use std::os::unix::fs::PermissionsExt;
    let d = data();
    let mut a = App::start(&d, &[]);
    let id = a.sh("echo hello; read l");
    a.until(&id, "hello");
    let run = run_of(&d);
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    let dir = d.join("terminal-host");
    assert_eq!((mode(&dir), mode(&run_file(&dir)), mode(Path::new(&run.endpoint))), (0o700, 0o600, 0o600));
    assert!(os::allowed(501, 501) && !os::allowed(502, 501) && !os::allowed(0, 501));

    for want in ["attach", "end"] {
        assert!(greet(&run, &nonce(), PROTOCOL, want).await.is_err(), "{want} with another token");
        // the right one, while a DevCat is attached
        assert_eq!(greet(&run, &run.token, PROTOCOL, want).await.unwrap().refused.as_deref(), Some("busy"));
    }
    // a message before the greeting is done, and one that is too long
    use tokio::io::AsyncWriteExt;
    for bytes in [&b"\0\0\0\x0b{\"t\":\"End\"}"[..], &b"\xff\xff\xff\xffxxxx"[..]] {
        let mut s = os::connect(&run.endpoint).await.unwrap();
        s.write_all(bytes).await.unwrap();
        assert!(receive::<Value>(&mut s, SMALL).await.is_err(), "hung up on");
    }
    // a second DevCat on the same data runs its terminals itself, and takes nothing away
    let mut other = App::start(&d, &[]);
    let own = other.sh("echo mine; read l");
    other.until(&own, "mine");
    assert_eq!(other.hosted(), 0);
    other.quit();
    a.ask(json!({ "do": "write", "id": id, "data": "\r" }));
    soon("pty-exit", || a.ask(json!({ "do": "seen", "id": id }))[1] == true);

    // an old DevCat can't attach to a host it doesn't understand, but it can end it
    let id = a.sh("echo hello; read l");
    a.until(&id, "hello");
    a.die();
    let run = run_of(&d);
    while greet(&run, &run.token, 99, "attach").await.unwrap().refused.as_deref() != Some("protocol") {
        // (the host finds out that DevCat is gone)
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(greet(&run, &run.token, 99, "end").await.unwrap().terminals, 1);
    nothing_left(&d);
}

#[tokio::test]
async fn something_else_that_listens_there_gets_nothing() {
    let d = data();
    let dir = d.join("terminal-host");
    os::private_dir(&dir).unwrap();
    let run = RunFile { endpoint: os::new_endpoint(&dir).unwrap(), token: nonce(), idle_ms: 1, alone_ms: 1 };
    let mut l = os::Listener::bind(&run.endpoint).unwrap();
    let fake = tokio::spawn(async move {
        let mut s = l.accept().await.unwrap();
        let h: Hello = greeting(&mut s).await.unwrap();
        // (it doesn't know the token)
        send(&mut s, &Challenge { protocol: PROTOCOL, version: "1".into(), nonce: nonce(), proof: h.nonce }).await.unwrap();
        receive::<Value>(&mut s, LARGE).await.is_err()
    });
    let e = client::meet_for_test(&run).await.unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
    assert!(fake.await.unwrap(), "not told anything after that");
    os::remove_endpoint(&run.endpoint);
    std::fs::remove_dir_all(d).unwrap();
}

#[tokio::test]
async fn a_host_that_stops_in_the_middle_is_hung_up_on_and_nothing_is_taken_over() {
    let d = data();
    let dir = d.join("terminal-host");
    os::private_dir(&dir).unwrap();
    let run = RunFile { endpoint: os::new_endpoint(&dir).unwrap(), token: nonce(), idle_ms: 1, alone_ms: 1 };
    let mut l = os::Listener::bind(&run.endpoint).unwrap();
    let token = run.token.clone();
    let id = nonce();
    let info: PtyInfo = serde_json::from_value(json!({ "id": id, "cwd": "/tmp", "program": "sh", "agent": false, "origin": "desktop", "cols": 80, "rows": 24, "startedAt": 1 })).unwrap();
    let fake = tokio::spawn(async move {
        let mut s = l.accept().await.unwrap();
        let h: Hello = greeting(&mut s).await.unwrap();
        let n = nonce();
        send(&mut s, &Challenge { protocol: PROTOCOL, version: version(), proof: proof(&token, "host", &h.nonce, &n), nonce: n }).await.unwrap();
        let _: super::Answer = greeting(&mut s).await.unwrap();
        send(&mut s, &Welcome { refused: None, terminals: 1 }).await.unwrap();
        send(&mut s, &ToApp::Terminal { info, pid: None, data: b64(b"hello"), end: 5, agent: None }).await.unwrap();
        // (and never `Attached`)
        tokio::time::timeout(Duration::from_secs(20), receive::<Value>(&mut s, LARGE)).await.expect("hung up on").is_err()
    });
    assert_eq!(client::meet_for_test(&run).await.unwrap_err().kind(), io::ErrorKind::TimedOut);
    assert!(fake.await.unwrap());
    assert!(pty::info(&id).is_err(), "no terminal of it is shown");
    os::remove_endpoint(&run.endpoint);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn without_a_usable_host_terminals_run_in_devcat() {
    let d = data();
    std::fs::write(d.join("terminal-host"), "in the way").unwrap();
    let mut a = App::start(&d, &[]);
    let id = a.sh("echo hello; read l");
    a.until(&id, "hello");
    assert_eq!(a.hosted(), 0);
    a.quit();
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn off_nothing_of_it_exists() {
    let d = data();
    std::fs::remove_file(d.join("terminal-host.json")).unwrap();
    let mut a = App::start(&d, &[]);
    assert_eq!(a.ask(json!({ "do": "recover" })), json!({ "lost": null, "terminals": [], "ended": 0 }));
    let id = a.sh("echo hello; read l");
    a.until(&id, "hello");
    assert_eq!(a.hosted(), 0);
    a.quit();
    assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn windows_runs_a_copy_with_another_name() {
    let d = data();
    let me = d.join("devcat.exe");
    std::fs::write(&me, "one").unwrap();
    let a = client::copy_of(&me, &d, "1.0.0").unwrap();
    // (the installer ends what is called exactly like the app)
    assert!(a.file_name().unwrap().to_string_lossy().starts_with("devcat-terminals-1.0.0"));
    let when = std::fs::metadata(&a).unwrap().modified().unwrap();
    assert_eq!(client::copy_of(&me, &d, "1.0.0").unwrap(), a);
    assert_eq!(std::fs::metadata(&a).unwrap().modified().unwrap(), when, "copied once");
    // same length, newer than the program: still not trusted
    std::fs::write(&a, "0ne").unwrap();
    client::copy_of(&me, &d, "1.0.0").unwrap();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "one");
    std::fs::write(&me, "two!").unwrap();
    let b = client::copy_of(&me, &d, "2.0.0").unwrap();
    assert_eq!(std::fs::read_to_string(b).unwrap(), "two!");
    assert!(!a.exists() && me.exists(), "the old version's copy goes");
    std::fs::remove_dir_all(d).unwrap();
}
