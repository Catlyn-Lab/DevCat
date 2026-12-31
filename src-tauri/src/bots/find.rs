//! Bots that run on this computer without DevCat: login services (LaunchAgents, systemd user
//! units) whose program looks like one. Their settings are never read out: only the names of the
//! variables they set. Moving one in is in steps the user takes one by one: connect it (DevCat
//! shows it, starts and stops it), copy its rules (the Admin reads its files and proposes them),
//! let DevCat do its work (the old program is stopped and stays off), and back.
use super::engine::{Engine, get};
use super::model::*;
use super::service::run;
use crate::error::{AppError, AppResult};
use serde::Serialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const WORDS: &[&str] = &["bot", "telegram", "hermes", "claude", "codex", "agent-", "-agent", "assistant", "openclaw", "discord"];
const NOT: &[&str] = &["com.apple.", "com.google.", "com.microsoft.", "homebrew.", "com.docker.", "com.adobe.", "org.mozilla.", "ssh-agent", "gpg-agent", "keeper", "updater"];
const RULES: &[&str] = &["CLAUDE.md", "AGENTS.md", "SOUL.md", "GEMINI.md", "MEMORY.md", "README.md"];

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub label: String,
    pub path: String,
    /// The program and its arguments, without any that could hold a secret.
    pub command: String,
    pub folder: String,
    /// Names only.
    pub variables: Vec<String>,
    /// Files that say what it does.
    pub rule_files: Vec<String>,
    pub running: bool,
    /// Has a bot in DevCat already.
    pub known: bool,
}

/// A service as its file has it: label, arguments, folder, variable names.
type Unit = (String, Vec<String>, Option<String>, Vec<String>);

fn looks_like_one(label: &str, argv: &[String]) -> bool {
    let all = format!("{label} {}", argv.join(" ")).to_lowercase();
    !label.starts_with(crate::PROD_ID) && !NOT.iter().any(|n| all.contains(n)) && WORDS.iter().any(|w| all.contains(w))
}

/// An argument that isn't shown: it, or the flag before it, sounds like a secret, or it's a long
/// random string.
fn shown(argv: &[String]) -> String {
    let secret = |a: &str| ["token", "key", "secret", "password", "passwd", "auth"].iter().any(|w| a.to_lowercase().contains(w));
    let random = |a: &str| a.len() >= 24 && !a.contains('/') && !a.contains('\\') && a.chars().any(|c| c.is_ascii_digit()) && !a.contains(' ');
    let mut out: Vec<String> = vec![];
    for (i, a) in argv.iter().enumerate() {
        let hidden = random(a) || (secret(a) && a.contains('=')) || (i > 0 && argv[i - 1].starts_with('-') && secret(&argv[i - 1]));
        out.push(if hidden { "•••".into() } else { a.chars().take(200).collect() });
    }
    devcat_harness::tools::chat_search::redact(&out.join(" "))
}

/// Where it works: the folder its file names, else the one of the first script it runs.
fn folder_of(argv: &[String], dir: Option<&str>) -> Option<PathBuf> {
    if let Some(d) = dir.map(PathBuf::from).filter(|d| d.is_dir()) {
        return Some(d);
    }
    let script = argv.iter().skip(1).chain(argv.first()).map(PathBuf::from).find(|p| p.is_absolute() && p.is_file())?;
    let home = dirs::home_dir();
    let mut d = script.parent()?.to_path_buf();
    // up to the project, never as far as the home folder
    for p in script.ancestors().skip(1).take(4) {
        if Some(p) == home.as_deref() {
            break;
        }
        if p.join(".git").exists() || RULES.iter().any(|r| p.join(r).is_file()) || p.join("package.json").is_file() {
            d = p.to_path_buf();
            break;
        }
    }
    Some(d)
}

fn rule_files(folder: &Path, argv: &[String]) -> Vec<String> {
    let mut dirs = vec![folder.to_path_buf()];
    if argv.iter().any(|a| a.to_lowercase().contains("hermes")) {
        dirs.extend(dirs::home_dir().map(|h| h.join(".hermes")));
    }
    dirs.iter().flat_map(|d| RULES.iter().map(|r| d.join(r))).filter(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned()).collect()
}

#[cfg(target_os = "macos")]
fn units() -> Vec<(PathBuf, Unit)> {
    let Some(dir) = dirs::home_dir().map(|h| h.join("Library/LaunchAgents")) else { return vec![] };
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "plist"));
    files
        .filter_map(|p| {
            let v: Value = serde_json::from_str(&run("/usr/bin/plutil", &["-convert", "json", "-o", "-", &p.to_string_lossy()]).ok()?).ok()?;
            Some((p, unit_of(&v)?))
        })
        .collect()
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn unit_of(v: &Value) -> Option<Unit> {
    let mut argv: Vec<String> = v["ProgramArguments"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
    if let Some(p) = v["Program"].as_str().filter(|_| argv.is_empty()) {
        argv.push(p.into());
    }
    let vars = v["EnvironmentVariables"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    Some((v["Label"].as_str()?.into(), argv, v["WorkingDirectory"].as_str().map(String::from), vars))
}

#[cfg(target_os = "linux")]
fn units() -> Vec<(PathBuf, Unit)> {
    let Some(dir) = dirs::config_dir().map(|h| h.join("systemd/user")) else { return vec![] };
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "service"));
    files.filter_map(|p| Some((p.clone(), systemd_unit(&p.file_name()?.to_string_lossy(), &std::fs::read_to_string(&p).ok()?)))).collect()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn units() -> Vec<(PathBuf, Unit)> {
    vec![]
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn systemd_unit(name: &str, text: &str) -> Unit {
    let value = |k: &str| text.lines().find_map(|l| l.trim().strip_prefix(k)?.strip_prefix('=')).map(str::trim).filter(|v| !v.is_empty()).map(String::from);
    let argv = value("ExecStart").unwrap_or_default().trim_start_matches(['-', '@', '+', '!', ':']).split_whitespace().map(|a| a.trim_matches('"').to_string()).collect();
    let vars = text.lines().filter_map(|l| l.trim().strip_prefix("Environment=")).filter_map(|v| Some(v.trim_matches('"').split_once('=')?.0.to_string())).collect();
    (name.into(), argv, value("WorkingDirectory"), vars)
}

/// Whether a service runs now.
fn running(label: &str) -> bool {
    if cfg!(target_os = "macos") {
        // PID, last exit, label; "-" when it doesn't run
        return run("launchctl", &["list"]).is_ok_and(|l| l.lines().any(|l| { let c: Vec<&str> = l.split('\t').collect(); c.get(2) == Some(&label) && c[0] != "-" }));
    }
    run("systemctl", &["--user", "is-active", label]).is_ok()
}

pub fn list(e: &Engine) -> Vec<Found> {
    let known: Vec<String> = e.store.lock().bots.iter().filter_map(|b| b.service.as_ref().map(|s| s.label.clone())).collect();
    units()
        .into_iter()
        .filter(|(_, (label, argv, ..))| looks_like_one(label, argv))
        .map(|(path, (label, argv, dir, mut variables))| {
            let folder = folder_of(&argv, dir.as_deref());
            variables.sort();
            Found {
                command: shown(&argv),
                rule_files: folder.as_ref().map(|f| rule_files(f, &argv)).unwrap_or_default(),
                folder: folder.map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
                variables,
                running: running(&label),
                known: known.contains(&label),
                path: path.to_string_lossy().into_owned(),
                label,
            }
        })
        .collect()
}

/// Show a found service as a bot. Nothing of it changes.
pub fn connect(e: &Engine, label: &str, name: &str, project_id: &str, project: &str, folder: &str) -> AppResult<Bot> {
    let f = list(e).into_iter().find(|f| f.label == label).ok_or_else(|| AppError::msg("That bot isn't there any more"))?;
    if f.known {
        return Err(AppError::msg("DevCat has this one already"));
    }
    let accounts = e.store.lock().bots.iter().find(|b| b.admin && b.project_id == project_id).map(|b| b.accounts.clone()).unwrap_or_default();
    e.create(
        Bot {
            name: name.into(),
            project_id: project_id.into(),
            project: project.into(),
            folder: folder.into(),
            rules: super::rules::first_rules(),
            accounts,
            service: Some(Service { label: f.label, path: f.path, stage: "connected".into() }),
            ..Default::default()
        },
        "you (connected)",
    )
}

fn service(e: &Engine, bot: &str) -> AppResult<Service> {
    e.store.lock().bot(bot)?.service.clone().ok_or_else(|| AppError::msg("This bot has no old program"))
}

/// The service must still be the one that was connected.
fn check(s: &Service) -> AppResult<()> {
    if units().iter().any(|(p, u)| u.0 == s.label && p.to_string_lossy() == s.path) { Ok(()) } else { Err(AppError::msg(format!("{} isn't there any more", s.path))) }
}

fn start(s: &Service) -> Result<(), String> {
    if cfg!(target_os = "macos") {
        #[cfg(target_os = "macos")]
        {
            let d = format!("gui/{}", unsafe { libc::getuid() });
            run("launchctl", &["enable", &format!("{d}/{}", s.label)])?;
            if run("launchctl", &["print", &format!("{d}/{}", s.label)]).is_err() {
                run("launchctl", &["bootstrap", &d, &s.path])?;
            }
            // (one that starts by itself runs already)
            let _ = run("launchctl", &["kickstart", &format!("{d}/{}", s.label)]);
        }
        return Ok(());
    }
    run("systemctl", &["--user", "enable", "--now", &s.label]).map(drop)
}

fn stop(s: &Service, for_good: bool) -> Result<(), String> {
    if cfg!(target_os = "macos") {
        #[cfg(target_os = "macos")]
        {
            let at = format!("gui/{}/{}", unsafe { libc::getuid() }, s.label);
            if for_good {
                run("launchctl", &["disable", &at])?;
            }
            if run("launchctl", &["print", &at]).is_ok() {
                run("launchctl", &["bootout", &at])?;
            }
        }
        return Ok(());
    }
    run("systemctl", &["--user", if for_good { "disable" } else { "stop" }, if for_good { "--now" } else { "--" }, &s.label]).map(drop)
}

pub fn status(e: &Engine, bot: &str) -> AppResult<Value> {
    let s = service(e, bot)?;
    Ok(json!({ "running": running(&s.label), "label": s.label, "path": s.path, "stage": s.stage }))
}

/// Start or stop the old program.
pub fn power(e: &Engine, bot: &str, on: bool) -> AppResult<Value> {
    let s = service(e, bot)?;
    if on && s.stage == "moved" {
        return Err(AppError::msg("DevCat does this bot's work now: the old program would do it a second time. Give the work back to it instead."));
    }
    check(&s)?;
    if on { start(&s) } else { stop(&s, false) }.map_err(AppError::msg)?;
    status(e, bot)
}

/// DevCat takes the work over (the old program is stopped and stays off), or gives it back.
pub fn take_over(e: &Engine, bot: &str, take: bool) -> AppResult<Value> {
    let s = service(e, bot)?;
    check(&s)?;
    if take {
        let b = e.store.lock().bot(bot)?.clone();
        if b.accounts.is_empty() {
            return Err(AppError::msg("Pick an AI account for it first"));
        }
        stop(&s, true).map_err(AppError::msg)?;
    } else {
        // (never both: DevCat lets go first)
        e.stop(bot);
    }
    e.set(bot, |b| {
        if let Some(s) = &mut b.service {
            s.stage = if take { "moved" } else { "connected" }.into();
        }
        if !take {
            b.telegram.enabled = false;
        }
    })?;
    if !take {
        start(&s).map_err(AppError::msg)?;
    }
    if let Ok(e) = get() {
        super::telegram::follow(e);
    }
    status(e, bot)
}

/// Ask the Admin to read the old bot's files and propose its responsibility and rules.
pub fn copy_rules(e: &Engine, bot: &str) -> AppResult<()> {
    let b = e.store.lock().bot(bot)?.clone();
    let s = b.service.clone().ok_or_else(|| AppError::msg("This bot has no old program"))?;
    let f = list(e).into_iter().find(|f| f.label == s.label).ok_or_else(|| AppError::msg("Its old program isn't there any more"))?;
    let admin = super::engine::admin_id(&b.project_id);
    let text = format!(
        "The bot {} runs outside DevCat until now. Find out what it is responsible for and which rules it follows, and propose them with `bot_change` (bot: {}): its responsibility in one or two sentences, its instructions, and all its rules as auto, ask or never, with `patterns` where a rule is about a command.\n\nIts program: {}\nIts folder: {}\nFiles to read first: {}\n\nRead the program's source too: its rules may be in the code. Never open or repeat .env files, tokens or passwords. Change nothing there. Rules that say it never asks the user become \"ask\" for anything that leaves the computer.",
        b.name,
        b.name,
        f.command,
        f.folder,
        if f.rule_files.is_empty() { "none found".into() } else { f.rule_files.join(", ") }
    );
    e.put(&admin, Engine::item(From { kind: "user".into(), name: "you".into(), via: "app".into(), ..Default::default() }, "text", format!("Copy the rules of {} from its old program.", b.name), Value::Null));
    e.add_job(&admin, "message", &format!("Copy the rules of {}", b.name), &text, From { kind: "user".into(), via: "app".into(), ..Default::default() }, None, 0).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_bots_and_hides_secrets() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(looks_like_one("com.example.shop-bot", &v(&["/bin/sh", "/x/run.sh"])));
        assert!(looks_like_one("com.example.shop", &v(&["/usr/bin/python3", "/x/telegram.py"])));
        assert!(!looks_like_one("com.google.keystone.agent-x", &v(&["/x"])) && !looks_like_one("dev.devcat.app.bots", &v(&["/x", "bots"])) && !looks_like_one("com.example.db", &v(&["postgres"])));
        let s = shown(&v(&["/x/run", "--token", "abc", "--api-key=zzz", "0123456789abcdefghijklmnopqrst", "ok"]));
        assert_eq!(s, "/x/run --token ••• ••• ••• ok");
        let u = unit_of(&json!({ "Label": "a", "Program": "/x", "EnvironmentVariables": { "TOKEN": "hush" } })).unwrap();
        assert_eq!((u.1, u.3), (v(&["/x"]), v(&["TOKEN"])));
        let u = systemd_unit("a.service", "[Service]\nWorkingDirectory=/w\nEnvironment=TOKEN=hush\nExecStart=-/x/y \"z\"\n");
        assert_eq!((u.1, u.2.as_deref(), u.3), (v(&["/x/y", "z"]), Some("/w"), v(&["TOKEN"])));
    }
}
