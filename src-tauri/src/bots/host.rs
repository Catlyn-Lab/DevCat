//! `devcat bots`: the process that works the bots' jobs, so they go on when DevCat is closed. One
//! per data folder (a file lock). It listens on 127.0.0.1 with a token only this user can read
//! (`host.json`), one JSON line each way; `events` keeps the connection open and says what happens.
use super::client::{Info, MAX_LINE, info_file};
use super::engine::{Engine, Settings, get};
use super::model::*;
use crate::error::{AppError, AppResult};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

/// Ends once no bot works (a newer DevCat asked for it).
static RESTART: AtomicBool = AtomicBool::new(false);

/// `devcat bots [--service] [--data-dir <dir>]`. `--service`: started by the login service, which
/// waits for its turn when another one runs, and starts this again when it ends with an error.
pub fn main(args: &[String]) -> i32 {
    let service = args.iter().any(|a| a == "--service");
    let dir = args.iter().position(|a| a == "--data-dir").and_then(|i| args.get(i + 1)).map(PathBuf::from).or_else(crate::cli::default_data_dir);
    let Some(data) = dir else {
        eprintln!("devcat bots: can't find DevCat's data folder: pass --data-dir");
        return 1;
    };
    let dir = data.join("bots");
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("{}: {e}", dir.display());
        return 1;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    let lock = match std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("owner.lock")) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("{}: {e}", dir.display());
            return 1;
        }
    };
    let program = || std::env::current_exe().and_then(std::fs::metadata).and_then(|m| m.modified()).ok();
    let started = program();
    if lock.try_lock().is_err() {
        if !service {
            return 0;
        }
        if lock.lock().is_err() {
            return 1;
        }
        // DevCat was updated while this one waited: once more, with the new program
        if program() != started {
            return 3;
        }
    }
    super::service::HERE.store(service, Ordering::Relaxed);
    if std::env::var_os("DEVCAT_TEST_MEMORY_SECRETS").is_some() {
        crate::secrets::memory_only();
    }
    crate::agent_bridge::forget_at_computer();
    crate::init_process();
    crate::secrets::follow_data_dir(&data);
    crate::network::init(data.clone());
    crate::db::ssh::init(data.clone());
    crate::db::jdbc::init(data.clone());
    crate::network::set_passive();
    crate::agent_bridge::use_from(data.clone());
    crate::ai::init(data.clone());
    crate::agent::init(data.clone());
    crate::state::init(data.clone());
    crate::mcp_sync::init(data.clone());
    crate::mcp_audit::init(data.clone());
    crate::mcp_gate::init(data.clone());
    crate::project_clones::init(data.clone());
    crate::memory::init(data.clone());
    crate::todos::init(data.clone());
    crate::tickets::init_reading(data.clone());
    super::client::init(data.clone());
    let code = crate::rt::block_on(run(&data));
    let _ = std::fs::remove_file(info_file(&data));
    drop(lock);
    code
}

async fn run(data: &Path) -> i32 {
    let (listener, engine) = match TcpListener::bind("127.0.0.1:0").await.map_err(AppError::from).and_then(|l| Ok((l, Engine::open(data.join("bots"))?))) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("the bots didn't start: {e}");
            return 1;
        }
    };
    super::harness::listen_to_agent();
    let info = Info {
        version: env!("DEVCAT_VERSION").into(),
        port: listener.local_addr().map(|a| a.port()).unwrap_or(0),
        token: hex::encode(crate::remote::store::random_bytes::<32>()),
        pid: std::process::id(),
    };
    if let Err(e) = serde_json::to_vec(&info).map_err(AppError::from).and_then(|b| Ok(crate::network::store::write_private(&info_file(data), &b)?)) {
        eprintln!("the bots didn't start: {e}");
        return 1;
    }
    eprintln!("bots {} started", info.version);
    tokio::spawn(engine.clone().run());
    super::telegram::follow(&engine);
    let beats = Arc::new(AtomicU64::new(0));
    let (e, b) = (engine.clone(), beats.clone());
    tokio::spawn(async move {
        loop {
            e.alive();
            b.fetch_add(1, Ordering::Relaxed);
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
    std::thread::spawn(move || {
        watch(&beats, Duration::from_secs(5), 24);
        eprintln!("the bots hang: starting anew");
        // an error to the login service, which starts it again (without one, the next call does)
        std::process::exit(3);
    });
    let token = info.token.clone();
    tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((s, _)) => drop(tokio::spawn(serve(s, token.clone()))),
                Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
            }
        }
    });
    let restart = async {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if RESTART.load(Ordering::Relaxed) && engine.idle() {
                return;
            }
        }
    };
    let code = tokio::select! {
        _ = asked_to_end() => 0,
        // an error to the login service: it starts the new program
        _ = restart => 3,
    };
    engine.close().await;
    crate::agent::shutdown_all();
    code
}

/// Returns once `beats` stood still for `n` looks in a row. Looks are counted, not time: a computer
/// that slept isn't a process that hangs.
fn watch(beats: &AtomicU64, every: Duration, n: u32) {
    let (mut last, mut still) = (u64::MAX, 0);
    while still < n {
        std::thread::sleep(every);
        let now = beats.load(Ordering::Relaxed);
        still = if now == last { still + 1 } else { 0 };
        last = now;
    }
}

async fn asked_to_end() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let (Ok(mut t), Ok(mut i)) = (signal(SignalKind::terminate()), signal(SignalKind::interrupt())) else { return std::future::pending().await };
        tokio::select! { _ = t.recv() => {}, _ = i.recv() => {} }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}

async fn serve(s: TcpStream, token: String) {
    let (r, mut w) = s.into_split();
    let mut r = BufReader::new(r.take(MAX_LINE));
    let mut line = String::new();
    let Ok(Ok(n)) = tokio::time::timeout(Duration::from_secs(30), r.read_line(&mut line)).await else { return };
    let Ok(v) = serde_json::from_str::<Value>(&line) else { return };
    if n == 0 || !crate::remote::constant_time_eq(v["token"].as_str().unwrap_or("").as_bytes(), token.as_bytes()) {
        return;
    }
    let cmd = v["cmd"].as_str().unwrap_or("").to_string();
    if cmd == "events" {
        let Ok(e) = get() else { return };
        let mut events = e.events.subscribe();
        loop {
            let v = tokio::select! {
                v = events.recv() => v,
                // (DevCat never writes here again: this ends when it goes away)
                _ = r.read_line(&mut line) => return,
            };
            let v = match v {
                Ok(v) => v,
                // too slow: it asks for everything again
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => json!({ "type": "state", "lagged": true }),
                Err(_) => return,
            };
            if w.write_all(format!("{v}\n").as_bytes()).await.is_err() {
                return;
            }
        }
    }
    let out = match handle(&cmd, v["args"].clone()).await {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "error": e.to_string() }),
    };
    let _ = w.write_all(format!("{out}\n").as_bytes()).await;
    let _ = w.shutdown().await;
}

fn get_arg<T: serde::de::DeserializeOwned>(v: &Value, k: &str) -> AppResult<T> {
    serde_json::from_value(v[k].clone()).map_err(|e| AppError::msg(format!("{k}: {e}")))
}

/// What `set` may change: not what it's told (`change`), nor what the login service or Telegram said.
fn apply(b: &mut Bot, p: &Value) -> AppResult<()> {
    let known = ["accounts", "effort", "mode", "fullAccess", "hours", "plans", "paused", "telegram"];
    if let Some(k) = p.as_object().and_then(|o| o.keys().find(|k| !known.contains(&k.as_str()))) {
        return Err(AppError::msg(format!("{k} can't be set here")));
    }
    if p.get("accounts").is_some() {
        b.accounts = get_arg(p, "accounts")?;
    }
    if p.get("effort").is_some() {
        let e: String = get_arg(p, "effort")?;
        if !["", "low", "medium", "high", "xhigh", "max"].contains(&e.as_str()) {
            return Err(AppError::msg("Unknown effort"));
        }
        b.effort = e;
    }
    if p.get("mode").is_some() {
        b.mode = get_arg(p, "mode")?;
    }
    if p.get("fullAccess").is_some() {
        b.full_access = get_arg(p, "fullAccess")?;
    }
    if p.get("hours").is_some() {
        b.hours = get_arg(p, "hours")?;
    }
    if p.get("paused").is_some() {
        b.paused = get_arg(p, "paused")?;
    }
    if p.get("plans").is_some() {
        let mut plans: Vec<Planned> = get_arg(p, "plans")?;
        for n in &mut plans {
            // (when it runs next is worked out anew where something changed)
            let same = b.plans.iter().find(|o| o.id == n.id && o.schedule == n.schedule && o.enabled == n.enabled);
            n.next_ms = same.and_then(|o| o.next_ms);
            if n.id.is_empty() {
                n.id = new_id();
            }
        }
        b.plans = plans;
    }
    if p.get("telegram").is_some() {
        let t: TelegramSettings = get_arg(p, "telegram")?;
        if let Some(why) = t.remind.problem() {
            return Err(AppError::msg(why));
        }
        b.telegram = TelegramSettings { username: b.telegram.username.clone(), chat: b.telegram.chat.clone(), chat_name: b.telegram.chat_name.clone(), user: b.telegram.user.clone(), ..t };
    }
    Ok(())
}

/// Start with the computer once there is a bot besides the Admins, if the user wants that.
fn keep_alive(e: &Engine) {
    let wanted = e.settings.lock().keep_alive && e.store.lock().bots.iter().any(|b| !b.admin);
    let data = super::client::data().cloned();
    if cfg!(debug_assertions) || !wanted || super::service::installed() {
        return;
    }
    if let Ok(data) = data {
        std::thread::spawn(move || {
            if let Err(e) = super::service::install(&data) {
                eprintln!("bots: they don't start with the computer: {e}");
            }
        });
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> AppResult<T> + Send + 'static) -> AppResult<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| AppError::msg(e.to_string()))?
}

/// Everything the window, the phone, the agents and other computers ask of the bots.
pub fn handle(cmd: &str, a: Value) -> futures::future::BoxFuture<'_, AppResult<Value>> {
    Box::pin(handle_it(cmd, a))
}

async fn handle_it(cmd: &str, a: Value) -> AppResult<Value> {
    let e = get()?;
    let s = |k: &str| a[k].as_str().unwrap_or("").to_string();
    let out = |v: &dyn Fn() -> serde_json::Result<Value>| v().map_err(AppError::from);
    let bot = s("bot");
    let via = Some(s("via")).filter(|v| !v.is_empty()).unwrap_or_else(|| "app".into());
    let done = Ok(Value::Null);
    match cmd {
        "state" => Ok(e.state()),
        "chat" => e.chat(&bot, a["before"].as_str(), a["limit"].as_u64().unwrap_or(60) as usize),
        "topic" => e.topic(&s("topic"), a["before"].as_str(), a["limit"].as_u64().unwrap_or(60) as usize),
        "topic_save" => {
            let plan = super::topics::Plan { name: a["name"].as_str().map(String::from), about: a["about"].as_str().map(String::from), bots: get_arg(&a, "bots")? };
            Ok(json!(e.topic_save(a["topic"].as_str(), &s("projectId"), plan)?))
        }
        "topic_delete" => {
            e.topic_delete(&s("topic"));
            done
        }
        "log" => e.log(&s("job"), a["from"].as_u64().unwrap_or(0)),
        "file" => {
            let path = e.file(&bot, &s("file"))?;
            let bytes = std::fs::read(&path)?;
            use base64::Engine as _;
            Ok(json!({ "data": base64::engine::general_purpose::STANDARD.encode(bytes) }))
        }
        // (the window opens a file on this computer itself)
        "file_path" => Ok(json!(e.file(&bot, &s("file"))?)),
        // a picture pasted into the message box
        "attach" => {
            use base64::Engine as _;
            let bytes = base64::engine::general_purpose::STANDARD.decode(s("data")).map_err(|e| AppError::msg(e.to_string()))?;
            let name: String = Path::new(&s("name")).file_name().map(|n| n.to_string_lossy().chars().filter(|c| c.is_alphanumeric() || "-_. ".contains(*c)).collect()).unwrap_or_default();
            e.store.lock().bot(&bot)?;
            let dir = e.store.lock().files_dir(&bot).join("sent").join(new_id());
            std::fs::create_dir_all(&dir)?;
            let path = dir.join(Some(name.trim_start_matches('.')).filter(|n| !n.is_empty()).unwrap_or("file"));
            crate::network::store::write_private(&path, &bytes)?;
            Ok(json!(path))
        }
        // to bots of a topic that run on other computers, by name
        "send" if a["to"].is_array() => {
            if a["files"].as_array().is_some_and(|f| !f.is_empty()) {
                return Err(AppError::msg("Files can't go to a bot on another computer"));
            }
            e.pass_on(&s("topic"), &get_arg::<Vec<String>>(&a, "to")?, &s("text"), &via, a["all"].as_str().filter(|m| !m.is_empty()))?;
            done
        }
        "send" => {
            e.send(&bot, &s("text"), &get_arg::<Option<Vec<String>>>(&a, "files")?.unwrap_or_default(), &via, a["topic"].as_str(), a["all"].as_str().filter(|m| !m.is_empty()))?;
            done
        }
        "hand_over" => {
            e.hand_over(&bot, &serde_json::from_value(a["chat"].clone())?, &via)?;
            done
        }
        "answer" => {
            e.answer(&bot, &s("item"), a["answer"].clone(), &via)?;
            keep_alive(e);
            done
        }
        "stop" => {
            e.stop(&bot);
            done
        }
        "cancel" => e.cancel(&s("job")).map(|_| Value::Null),
        "admin" => {
            let b = e.admin(&s("projectId"), &s("project"), &s("folder"), get_arg::<Option<Vec<Account>>>(&a, "accounts")?.unwrap_or_default())?;
            out(&|| serde_json::to_value(&b))
        }
        "set" => {
            let p = a["patch"].clone();
            let mut b = e.store.lock().bot(&bot)?.clone();
            apply(&mut b, &p)?;
            e.set(&bot, |b| drop(apply(b, &p)))?;
            // (switched off is off at once; what waits stays in line until it's on again)
            if b.paused {
                e.halt(&bot);
            }
            super::telegram::follow(e);
            done
        }
        // how often Telegram says again what waits, and when: nothing else of its Telegram
        "remind" => {
            let r: Remind = get_arg(&a, "remind")?;
            if let Some(why) = r.problem() {
                return Err(AppError::msg(why));
            }
            e.set(&bot, |b| b.telegram.remind = r)?;
            done
        }
        "change" => {
            let b = e.change(&bot, get_arg(&a, "told")?, "you", Some(s("what")).filter(|w| !w.is_empty()).as_deref().unwrap_or("Edited"))?;
            out(&|| serde_json::to_value(&b.history))
        }
        "undo" => e.undo(&bot, &s("change")).map(|_| Value::Null),
        "delete" => {
            super::telegram::remove(e, &bot)?;
            e.delete(&bot)?;
            done
        }
        "settings" => {
            let was = e.settings.lock().clone();
            let mut new = serde_json::to_value(&was)?;
            if let (Some(n), Some(p)) = (new.as_object_mut(), a["patch"].as_object()) {
                n.extend(p.clone());
            }
            let new: Settings = serde_json::from_value(new)?;
            let keep = new.keep_alive;
            e.save_settings(new)?;
            if keep {
                keep_alive(e);
            } else if was.keep_alive {
                blocking(|| super::service::uninstall().map_err(AppError::msg)).await?;
            }
            done
        }
        "telegram_token" => super::telegram::set_token(e, &bot, &s("token")).await,
        "telegram_code" => super::telegram::new_code(e, &bot),
        "telegram_allow" => super::telegram::allow(e, &bot, a["yes"] == json!(true)).await.map(|_| Value::Null),
        "telegram_remove" => super::telegram::remove(e, &bot).map(|_| Value::Null),
        "find" => blocking(|| Ok(serde_json::to_value(super::find::list(get()?))?)).await,
        "connect" => {
            let (label, name, pid, project, folder) = (s("label"), s("name"), s("projectId"), s("project"), s("folder"));
            let b = blocking(move || super::find::connect(get()?, &label, &name, &pid, &project, &folder)).await?;
            keep_alive(e);
            out(&|| serde_json::to_value(&b))
        }
        "service" => blocking(move || super::find::status(get()?, &bot)).await,
        "service_power" => {
            let on = a["on"] == json!(true);
            blocking(move || super::find::power(get()?, &bot, on)).await
        }
        "service_take" => {
            let take = a["take"] == json!(true);
            blocking(move || super::find::take_over(get()?, &bot, take)).await
        }
        "copy_rules" => blocking(move || super::find::copy_rules(get()?, &bot).map(|_| Value::Null)).await,
        "tool" => Ok(e.tool(&bot, &s("tool"), &a["input"]).await),
        "agent_tool" => {
            let folder = PathBuf::from(s("folder"));
            let project = a["project"].as_str().map(String::from);
            Ok(e.agent_tool(&s("tool"), &a["input"], &s("agent"), &folder, project.as_deref()))
        }
        // between the user's computers (`sync.rs`)
        "sync_say" => Ok(super::sync::say(e, &s("computer"), &get_arg::<Option<Vec<String>>>(&a, "have")?.unwrap_or_default())),
        "sync_hear" => Ok(json!(super::sync::hear(e, &s("computer"), &s("name"), &a["said"]))),
        "sync_serve" => Ok(super::sync::serve(e, &s("computer"), &s("name"), &a["said"])),
        "restart" => {
            RESTART.store(true, Ordering::Relaxed);
            done
        }
        _ => Err(AppError::msg(format!("The bots don't know \"{cmd}\""))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_that_hangs_is_noticed_and_one_that_works_is_not() {
        let beats = Arc::new(AtomicU64::new(0));
        let (b, (tx, rx)) = (beats.clone(), std::sync::mpsc::channel());
        std::thread::spawn(move || {
            watch(&b, Duration::from_millis(50), 10);
            let _ = tx.send(());
        });
        for _ in 0..80 {
            beats.fetch_add(1, Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(rx.try_recv().is_err());
        assert!(rx.recv_timeout(Duration::from_secs(10)).is_ok());
    }

    #[test]
    fn a_patch_changes_only_what_it_may() {
        let mut b = Bot { telegram: TelegramSettings { chat: "42".into(), user: "7".into(), ..Default::default() }, ..Default::default() };
        assert!(apply(&mut b, &json!({ "rules": [] })).is_err() && apply(&mut b, &json!({ "service": null })).is_err());
        assert!(apply(&mut b, &json!({ "effort": "huge" })).is_err());
        apply(&mut b, &json!({ "paused": true, "telegram": { "enabled": true, "chat": "666", "user": "666" } })).unwrap();
        assert!(b.paused && b.telegram.enabled && b.telegram.chat == "42" && b.telegram.user == "7");
        let plan = json!({ "id": "", "text": "x", "schedule": { "kind": "every", "minutes": 60 } });
        apply(&mut b, &json!({ "plans": [plan] })).unwrap();
        assert!(!b.plans[0].id.is_empty());
        b.plans[0].next_ms = Some(5);
        let same = serde_json::to_value(&b.plans).unwrap();
        apply(&mut b, &json!({ "plans": same })).unwrap();
        assert_eq!(b.plans[0].next_ms, Some(5));
    }
}
