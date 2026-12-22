//! A window whose page died: the web view's process crashed or ran out of memory, and the window
//! stays blank while everything behind it still runs. The page is loaded again, and the terminals
//! the window started (Claude Code and its sub-agents) come back in tabs (`page_recover`). Before,
//! closing the blank window was all that was left, and that ends them.
//!
//! - macOS: WebKit says when its content process ends.
//! - Windows: WebView2's `ProcessFailed` (`watch`). When the whole browser process is gone the web
//!   view can't load anything any more: a new window takes the terminals over.
//! - Linux: not covered (Tauri has no hook for it).
//!
//! A page that only doesn't answer is left alone: it may come back, and loading it again would throw
//! away unsaved edits.
use crate::claude::pty::{self, PtyInfo};
use crate::error::AppResult;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Crashes longer ago than this no longer slow the next reload down.
const FORGET: Duration = Duration::from_secs(300);
const LONGEST_WAIT: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Crashes {
    at: Vec<Instant>,
    /// The page that loads next should say that the last one crashed.
    tell: bool,
}

static CRASHES: Lazy<Mutex<HashMap<String, Crashes>>> = Lazy::new(Default::default);

/// Note a crash; how long to wait before the page is loaded again: 1 s, and twice as long after each
/// further crash (a computer that is out of memory would only crash it again), up to `LONGEST_WAIT`.
fn wait_before_reload(at: &mut Vec<Instant>, now: Instant) -> Duration {
    at.retain(|t| now.duration_since(*t) < FORGET);
    at.push(now);
    Duration::from_secs(1 << (at.len() - 1).min(5)).min(LONGEST_WAIT)
}

/// The page of `label` is gone. What only that page could show ends (a review, a ghost chat, log
/// streams); `reload` runs after the wait, on a thread of its own.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn gone(label: &str, reload: impl FnOnce() + Send + 'static) {
    let wait = {
        let mut all = CRASHES.lock();
        let c = all.entry(label.to_string()).or_default();
        c.tell = true;
        wait_before_reload(&mut c.at, Instant::now())
    };
    eprintln!("The page of window {label} crashed: loading it again in {} s", wait.as_secs());
    let label = label.to_string();
    std::thread::spawn(move || {
        crate::agent::close_ghosts_of(&label);
        crate::infra::k8s::streams::stop_owned_by(&label, None);
        crate::infra::k8s::release_window(&label);
        #[cfg(feature = "gui")]
        crate::review::on_window_destroyed(&label);
        std::thread::sleep(wait);
        reload();
    });
}

/// WebKit's content process of `webview` ended.
#[cfg(all(feature = "gui", target_os = "macos"))]
pub fn on_terminated(webview: &tauri::Webview) {
    // the app's own pages only, not a page under review inside one
    if webview.label() != webview.window().label() {
        return;
    }
    let page = webview.clone();
    gone(webview.label(), move || {
        if let Err(e) = page.reload() {
            eprintln!("Couldn't load the page again: {e}");
        }
    });
}

/// What a `ProcessFailed` of WebView2 asks for.
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
enum Recovery {
    Reload,
    NewWindow,
    /// WebView2 restarts that process itself, or the page may still answer.
    Nothing,
}

/// By `COREWEBVIEW2_PROCESS_FAILED_KIND`: 0 the browser process exited, 1 the page's process exited,
/// 2 the page doesn't answer, 3 and up: a frame's, the GPU's and helper processes.
#[cfg_attr(not(windows), allow(dead_code))]
fn recovery(kind: i32) -> Recovery {
    match kind {
        0 => Recovery::NewWindow,
        1 => Recovery::Reload,
        _ => Recovery::Nothing,
    }
}

/// Follow the web view of an app window (Windows).
#[cfg(all(feature = "gui", windows))]
pub fn watch<R: tauri::Runtime>(window: &tauri::WebviewWindow<R>) {
    use tauri::Manager;
    use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_PROCESS_FAILED_KIND;
    use webview2_com::ProcessFailedEventHandler;
    let (page, app, label) = (window.clone(), window.app_handle().clone(), window.label().to_string());
    let watched = window.with_webview(move |view| {
        let handler = ProcessFailedEventHandler::create(Box::new(move |_, args| {
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            if let Some(args) = args {
                // SAFETY: a call on the event's own arguments, which writes to `kind`.
                unsafe { args.ProcessFailedKind(&mut kind)? };
            }
            match recovery(kind.0) {
                Recovery::Reload => {
                    let page = page.clone();
                    gone(&label, move || {
                        if let Err(e) = page.reload() {
                            eprintln!("Couldn't load the page again: {e}");
                        }
                    });
                }
                Recovery::NewWindow => {
                    let (app, old) = (app.clone(), label.clone());
                    gone(&label, move || replace(&app, &old));
                }
                Recovery::Nothing => {}
            }
            Ok(())
        }));
        let mut token = 0i64;
        // SAFETY: COM calls on the live web view, on the thread `with_webview` gives for them.
        let added = unsafe { view.controller().CoreWebView2().and_then(|core| core.add_ProcessFailed(&handler, &mut token)) };
        if let Err(e) = added {
            eprintln!("Can't follow the web view's process: {e}");
        }
    });
    if let Err(e) = watched {
        eprintln!("Can't follow the web view's process: {e}");
    }
}

/// Open a window in place of `old`, whose web view is dead. It owns the terminals before its page
/// asks for them, and before `old` closes (which ends the terminals `old` owns).
#[cfg(all(feature = "gui", windows))]
fn replace<R: tauri::Runtime>(app: &tauri::AppHandle<R>, old: &str) {
    use tauri::Manager;
    let Some(window) = app.get_webview_window(old) else { return };
    let new = crate::windows::next_label(app);
    pty::hand_over(old, &new);
    CRASHES.lock().entry(new.clone()).or_default().tell = true;
    match crate::windows::create_labelled(app, &new, None, None, None) {
        Ok(()) => {
            let _ = window.destroy();
        }
        Err(e) => {
            pty::hand_over(&new, old);
            eprintln!("Couldn't open a window in place of {old}: {e}");
        }
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recovered {
    /// The window's last page crashed (said once).
    crashed: bool,
    /// The window's terminals that still run, oldest first.
    terminals: Vec<PtyInfo>,
}

/// Asked by every page as it starts. A new window has nothing to bring back.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn page_recover(window: crate::events::Owner) -> AppResult<Recovered> {
    let label = window.label();
    let crashed = CRASHES.lock().get_mut(label).is_some_and(|c| std::mem::take(&mut c.tell));
    Ok(Recovered { crashed, terminals: pty::owned_by(label) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reloads_wait_longer_while_the_page_keeps_crashing() {
        let mut at = vec![];
        let t = Instant::now();
        let waits: Vec<u64> = (0..7).map(|i| wait_before_reload(&mut at, t + Duration::from_secs(i)).as_secs()).collect();
        assert_eq!(waits, [1, 2, 4, 8, 16, 30, 30]);
        assert_eq!(wait_before_reload(&mut at, t + FORGET + Duration::from_secs(10)).as_secs(), 1, "an old crash is forgotten");
    }

    #[test]
    fn a_page_that_only_hangs_is_left_alone() {
        assert_eq!(recovery(0), Recovery::NewWindow);
        assert_eq!(recovery(1), Recovery::Reload);
        for kind in 2..=9 {
            assert_eq!(recovery(kind), Recovery::Nothing, "{kind}");
        }
    }

    #[tokio::test]
    async fn the_next_page_is_told_once() {
        let owner = || crate::events::Owner("crash-test".into());
        let (tx, rx) = std::sync::mpsc::channel();
        gone("crash-test", move || tx.send(()).unwrap());
        rx.recv_timeout(Duration::from_secs(10)).expect("loaded again");
        assert!(page_recover(owner()).await.unwrap().crashed);
        assert!(!page_recover(owner()).await.unwrap().crashed);
    }
}
