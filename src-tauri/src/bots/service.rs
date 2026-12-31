//! Starts the bots' process when the user logs in, and again after a crash: a LaunchAgent on
//! macOS, a systemd user unit on Linux. On Windows the app starts it.
use std::path::Path;

pub fn label() -> String {
    format!("{}.bots", crate::APP_ID)
}

pub(super) fn run(cmd: &str, args: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new(cmd).args(args).output().map_err(|e| format!("{cmd}: {e}"))?;
    if out.status.success() { Ok(String::from_utf8_lossy(&out.stdout).into_owned()) } else { Err(format!("{cmd} {}: {}", args.first().unwrap_or(&""), String::from_utf8_lossy(&out.stderr).trim())) }
}

#[cfg(target_os = "macos")]
mod sys {
    use super::*;
    use std::path::PathBuf;

    fn path() -> Result<PathBuf, String> {
        Ok(dirs::home_dir().ok_or("Can't find the home folder")?.join("Library/LaunchAgents").join(format!("{}.plist", label())))
    }
    pub fn domain() -> String {
        format!("gui/{}", unsafe { libc::getuid() })
    }
    fn xml(s: &str) -> String {
        s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
    }
    pub(super) fn plist(argv: &[String], log: &str) -> String {
        let args: String = argv.iter().map(|a| format!("    <string>{}</string>\n", xml(a))).collect();
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key>\n  <string>{}</string>\n  <key>ProgramArguments</key>\n  <array>\n{args}  </array>\n  <key>RunAtLoad</key>\n  <true/>\n  <key>KeepAlive</key>\n  <dict>\n    <key>SuccessfulExit</key>\n    <false/>\n  </dict>\n  <key>ProcessType</key>\n  <string>Interactive</string>\n  <key>ThrottleInterval</key>\n  <integer>30</integer>\n  <key>StandardOutPath</key>\n  <string>{log}</string>\n  <key>StandardErrorPath</key>\n  <string>{log}</string>\n</dict>\n</plist>\n",
            xml(&label()),
            log = xml(log)
        )
    }
    pub fn install(argv: &[String], log: &str) -> Result<(), String> {
        let p = path()?;
        let new = plist(argv, log);
        if std::fs::read_to_string(&p).is_ok_and(|old| old == new) && run("launchctl", &["print", &format!("{}/{}", domain(), label())]).is_ok() {
            return Ok(());
        }
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let _ = run("launchctl", &["bootout", &format!("{}/{}", domain(), label())]);
        std::fs::write(&p, new).map_err(|e| format!("{}: {e}", p.display()))?;
        run("launchctl", &["bootstrap", &domain(), &p.to_string_lossy()]).map(drop)
    }
    pub fn uninstall() -> Result<(), String> {
        let p = path()?;
        if p.exists() {
            std::fs::remove_file(&p).map_err(|e| e.to_string())?;
            if !HERE.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = run("launchctl", &["bootout", &format!("{}/{}", domain(), label())]);
            }
        }
        Ok(())
    }
    pub fn installed() -> bool {
        path().is_ok_and(|p| p.exists())
    }
}

#[cfg(target_os = "linux")]
mod sys {
    use super::*;
    use std::path::PathBuf;

    fn unit() -> String {
        if cfg!(debug_assertions) { "devcat-dev-bots.service".into() } else { "devcat-bots.service".into() }
    }
    fn path() -> Result<PathBuf, String> {
        Ok(dirs::config_dir().ok_or("Can't find the config folder")?.join("systemd/user").join(unit()))
    }
    fn quote(a: &str) -> String {
        format!("\"{}\"", a.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%").replace('$', "$$"))
    }
    pub fn install(argv: &[String], log: &str) -> Result<(), String> {
        let p = path()?;
        let exec: Vec<String> = argv.iter().map(|a| quote(a)).collect();
        let log = log.replace('%', "%%");
        let text = format!("[Unit]\nDescription=DevCat: the bots\n\n[Service]\nExecStart={}\nRestart=on-failure\nRestartSec=30\nStandardOutput=append:{log}\nStandardError=append:{log}\n\n[Install]\nWantedBy=default.target\n", exec.join(" "));
        if std::fs::read_to_string(&p).is_ok_and(|old| old == text) {
            return run("systemctl", &["--user", "start", &unit()]).map(drop);
        }
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        std::fs::write(&p, text).map_err(|e| e.to_string())?;
        run("systemctl", &["--user", "daemon-reload"])?;
        run("systemctl", &["--user", "enable", &unit()])?;
        run("systemctl", &["--user", "restart", &unit()]).map(drop)
    }
    pub fn uninstall() -> Result<(), String> {
        let p = path()?;
        if p.exists() {
            let unit = unit();
            let mut args = vec!["--user", "disable"];
            if !HERE.load(std::sync::atomic::Ordering::Relaxed) {
                args.push("--now");
            }
            args.push(&unit);
            let _ = run("systemctl", &args);
            std::fs::remove_file(&p).map_err(|e| e.to_string())?;
            let _ = run("systemctl", &["--user", "daemon-reload"]);
        }
        Ok(())
    }
    pub fn installed() -> bool {
        path().is_ok_and(|p| p.exists())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod sys {
    pub fn install(_: &[String], _: &str) -> Result<(), String> {
        Err("On this system the bots run while you're logged in and DevCat was opened once".into())
    }
    pub fn uninstall() -> Result<(), String> {
        Ok(())
    }
    pub fn installed() -> bool {
        false
    }
}

/// This process is the one the login service started (it says `--service`): it must not end itself
/// by unloading the service.
pub static HERE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What runs: this program with `bots` and the data folder.
pub fn argv(data: &Path) -> Result<Vec<String>, String> {
    // (the AppImage's own file: what runs inside it is gone when it quits)
    let exe = std::env::var_os("APPIMAGE").filter(|_| cfg!(target_os = "linux")).map(std::path::PathBuf::from).map_or_else(std::env::current_exe, Ok).map_err(|e| e.to_string())?;
    Ok(vec![exe.to_string_lossy().into_owned(), "bots".into(), "--data-dir".into(), data.to_string_lossy().into_owned()])
}

pub fn log(data: &Path) -> std::path::PathBuf {
    data.join("bots").join("bots.log")
}

pub fn install(data: &Path) -> Result<(), String> {
    if HERE.load(std::sync::atomic::Ordering::Relaxed) {
        // it runs already, and loading it anew would end this process
        return Ok(());
    }
    let mut argv = argv(data)?;
    argv.push("--service".into());
    sys::install(&argv, &log(data).to_string_lossy())
}
pub fn uninstall() -> Result<(), String> {
    sys::uninstall()
}
pub fn installed() -> bool {
    sys::installed()
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    #[test]
    fn a_plist_with_any_folder() {
        let p = super::sys::plist(&["/a & b/devcat".into(), "bots".into()], "/x/<l>.log");
        assert!(p.contains("<string>/a &amp; b/devcat</string>") && p.contains("&lt;l&gt;") && p.contains("SuccessfulExit"));
        plist_ok(&p);
    }
    fn plist_ok(p: &str) {
        let f = std::env::temp_dir().join(format!("devcat-{}.plist", uuid::Uuid::new_v4()));
        std::fs::write(&f, p).unwrap();
        assert!(std::process::Command::new("plutil").arg("-lint").arg(&f).output().unwrap().status.success());
        let _ = std::fs::remove_file(f);
    }
}
