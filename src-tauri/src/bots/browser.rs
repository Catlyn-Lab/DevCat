//! Screenshots and PDFs with a Chrome, Chromium, Edge or Brave that's installed, run headless with
//! a profile made for that one page: no cookies or logins of the user's.
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

const TIME: Duration = Duration::from_secs(60);
pub const MAX_FILE: u64 = 25 * 1024 * 1024;

fn known() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = vec![];
    if cfg!(target_os = "macos") {
        for app in ["Google Chrome", "Chromium", "Microsoft Edge", "Brave Browser"] {
            v.push(format!("/Applications/{app}.app/Contents/MacOS/{app}").into());
            if let Some(h) = dirs::home_dir() {
                v.push(h.join(format!("Applications/{app}.app/Contents/MacOS/{app}")));
            }
        }
    }
    if cfg!(windows) {
        for root in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].iter().filter_map(std::env::var_os) {
            for p in [r"Google\Chrome\Application\chrome.exe", r"Microsoft\Edge\Application\msedge.exe", r"Chromium\Application\chrome.exe", r"BraveSoftware\Brave-Browser\Application\brave.exe"] {
                v.push(Path::new(&root).join(p));
            }
        }
    }
    v
}

pub async fn find() -> Option<PathBuf> {
    if let Some(p) = known().into_iter().find(|p| p.is_file()) {
        return Some(p);
    }
    for n in ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "microsoft-edge", "brave-browser"] {
        if let Some(p) = crate::claude::locate::find_program(n).await {
            return Some(p);
        }
    }
    None
}

/// What to show: a web address, or a file of the bot's folder.
pub fn address(what: &str, folder: &Path) -> Result<String, String> {
    let w = what.trim();
    if let Ok(u) = reqwest::Url::parse(w)
        && u.scheme().len() > 1
    {
        return match u.scheme() {
            "http" | "https" => Ok(u.into()),
            _ => Err(format!("Only http(s) addresses and files of your folder can be shown, not {}:", u.scheme())),
        };
    }
    let p = file_in(w, &[folder.to_path_buf()])?;
    reqwest::Url::from_file_path(&p).map(Into::into).map_err(|_| format!("Can't open {}", p.display()))
}

/// An existing file inside one of `roots` after links are followed, that doesn't look like a secret.
pub fn file_in(path: &str, roots: &[PathBuf]) -> Result<PathBuf, String> {
    let p = Path::new(path.trim());
    let p = if p.is_absolute() { p.to_path_buf() } else { roots.first().map(|r| r.join(p)).unwrap_or_else(|| p.to_path_buf()) };
    let real = std::fs::canonicalize(&p).map_err(|_| format!("There's no file {}", p.display()))?;
    let root = roots.iter().filter_map(|r| std::fs::canonicalize(r).ok()).find(|r| real.starts_with(r)).ok_or_else(|| format!("{} is outside your project folder", p.display()))?;
    if crate::integrations::text::secret_like(real.strip_prefix(&root).unwrap_or(&real)) {
        return Err(format!("{} looks like it holds passwords or keys, so it isn't shown", p.display()));
    }
    match std::fs::metadata(&real) {
        Ok(m) if m.is_file() && m.len() <= MAX_FILE => Ok(real),
        Ok(m) if m.is_file() => Err(format!("{} is too large ({} MB, at most {})", p.display(), m.len() >> 20, MAX_FILE >> 20)),
        _ => Err(format!("{} isn't a file", p.display())),
    }
}

pub enum Make {
    Picture { width: u32, height: u32 },
    Pdf,
}

/// Open `url` and write what it looks like to `out`.
pub async fn make(url: &str, out: &Path, what: Make) -> Result<(), String> {
    let bin = find().await.ok_or("No Chrome, Chromium, Edge or Brave is installed on this computer")?;
    let profile = std::env::temp_dir().join(format!("devcat-browser-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&profile).map_err(|e| e.to_string())?;
    let mut cmd = crate::claude::locate::tool_command(&bin.to_string_lossy()).await;
    cmd.args(["--headless=new", "--disable-gpu", "--no-first-run", "--no-default-browser-check", "--disable-extensions", "--disable-sync", "--mute-audio", "--hide-scrollbars", "--use-mock-keychain", "--password-store=basic", "--virtual-time-budget=8000"]);
    cmd.arg(format!("--user-data-dir={}", profile.display()));
    match what {
        Make::Picture { width, height } => cmd.arg(format!("--window-size={},{}", width.clamp(200, 4000), height.clamp(200, 12000))).arg(format!("--screenshot={}", out.display())),
        Make::Pdf => cmd.arg("--no-pdf-header-footer").arg(format!("--print-to-pdf={}", out.display())),
    };
    cmd.arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let result = match cmd.spawn() {
        Err(e) => Err(format!("{}: {e}", bin.display())),
        Ok(mut child) => {
            let pid = child.id();
            // it has written the file well before it leaves, and some versions don't leave by themselves
            let end = tokio::time::Instant::now() + TIME;
            let mut size = 0;
            let r = loop {
                if let Ok(Some(_)) = child.try_wait() {
                    break Ok(());
                }
                let now = std::fs::metadata(out).map_or(0, |m| m.len());
                if now > 0 && now == size {
                    break Ok(());
                }
                size = now;
                if tokio::time::Instant::now() > end {
                    break Err(format!("The browser didn't finish {url} within a minute"));
                }
                tokio::time::sleep(Duration::from_millis(400)).await;
            };
            #[cfg(unix)]
            if let Some(p) = pid {
                // SAFETY: a plain signal to the process group started above.
                unsafe {
                    libc::killpg(p as libc::pid_t, libc::SIGTERM);
                }
            }
            #[cfg(not(unix))]
            let _ = pid;
            let _ = child.start_kill();
            let _ = child.wait().await;
            r
        }
    };
    let _ = std::fs::remove_dir_all(&profile);
    result?;
    match std::fs::metadata(out) {
        Ok(m) if m.len() > 0 => Ok(()),
        _ => Err(format!("The browser made nothing of {url}: can it be reached from this computer?")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_web_and_the_folder() {
        let dir = std::env::temp_dir().join(format!("devcat-bots-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("in")).unwrap();
        for f in ["in/a.html", "in/.env", "out.html"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        let folder = dir.join("in");
        assert_eq!(address("https://example.com/a", &folder).unwrap(), "https://example.com/a");
        assert!(address("a.html", &folder).unwrap().starts_with("file://"));
        for bad in ["file:///etc/passwd", "javascript:alert(1)", "chrome://settings", "../out.html", ".env", "none.html", "/etc/hosts"] {
            assert!(address(bad, &folder).is_err(), "{bad}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("out.html"), folder.join("link.html")).unwrap();
            assert!(address("link.html", &folder).is_err());
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// With a browser installed: `cargo test --lib bots::browser -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn real_picture_and_pdf() {
        let dir = std::env::temp_dir().join(format!("devcat-bots-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.html"), "<h1>Hello</h1>").unwrap();
        let url = address("a.html", &dir).unwrap();
        make(&url, &dir.join("a.png"), Make::Picture { width: 800, height: 600 }).await.unwrap();
        make(&url, &dir.join("a.pdf"), Make::Pdf).await.unwrap();
        assert!(std::fs::read(dir.join("a.png")).unwrap().starts_with(b"\x89PNG"));
        assert!(std::fs::read(dir.join("a.pdf")).unwrap().starts_with(b"%PDF"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
