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
//! away unsaved edits. But closing its window would end the terminals (often the only thing left to do
//! with it), so `on_close` asks first, in a dialog of the OS: keep them, and a new window takes them
//! over, or end them. That is also the way out for a page that crashed on Linux.
//!
//! The terminals live in this process, so quitting DevCat, or DevCat itself dying, still ends them, unless they
//! run in the terminal host (`claude/host`, off by default): then the first page of the next DevCat gets them.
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
    /// What the page that loads next should say about the last one.
    tell: Option<Lost>,
}

/// Why a window's terminals are shown by another page than the one that started them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
enum Lost {
    /// The page crashed.
    Crashed,
    /// The page didn't answer, and the user closed its window but kept the terminals.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    Frozen,
    /// DevCat itself died; the terminal host kept them.
    Died,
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
        c.tell = Some(Lost::Crashed);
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
                    gone(&label, move || replace(&app, &old, Lost::Crashed));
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

/// Open a window in place of `old`, whose page is dead or doesn't answer. It owns the terminals before
/// its page asks for them, and before `old` closes (which ends the terminals `old` owns).
#[cfg(feature = "gui")]
fn replace<R: tauri::Runtime>(app: &tauri::AppHandle<R>, old: &str, why: Lost) {
    use tauri::Manager;
    // (not `get_webview_window`: it doesn't know a window with a Review page in it)
    let Some(window) = app.get_window(old) else { return };
    let new = crate::windows::next_label(app);
    pty::hand_over(old, &new);
    CRASHES.lock().entry(new.clone()).or_default().tell = Some(why);
    match crate::windows::create_labelled(app, &new, None, None, None) {
        Ok(()) => discard(&window),
        Err(e) => {
            pty::hand_over(&new, old);
            eprintln!("Couldn't open a window in place of {old}: {e}");
        }
    }
}

/// Close a window whose page is dead or stuck (`on_close` isn't asked again).
#[cfg(feature = "gui")]
fn discard<R: tauri::Runtime>(window: &tauri::Window<R>) {
    // WebKit leaves the process of a page that is stuck in a loop running, at 100% of a core, after its
    // window is gone.
    #[cfg(target_os = "macos")]
    if let Some(page) = tauri::Manager::get_webview(window, window.label()) {
        let _ = page.with_webview(|view| {
            let view = view.inner().cast::<objc2::runtime::AnyObject>();
            // SAFETY: the live WKWebView, on the main thread, and only if this WebKit has the call (it
            // isn't public): it takes no arguments and returns a pid_t, 0 without a process.
            let pid: libc::pid_t = unsafe {
                let has: bool = objc2::msg_send![view, respondsToSelector: objc2::sel!(_webProcessIdentifier)];
                if has { objc2::msg_send![view, _webProcessIdentifier] } else { 0 }
            };
            // (`_killWebContentProcess` doesn't end one that is stuck)
            if pid > 1 {
                // SAFETY: a plain system call, on the process this web view runs in right now.
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
        });
    }
    let _ = window.destroy();
}

/// How long a page gets to answer when its window is closed.
#[cfg(feature = "gui")]
const ANSWER: Duration = Duration::from_secs(3);

/// The windows `on_close` holds open while it finds out what to do.
#[cfg(feature = "gui")]
static CLOSING: Lazy<Mutex<std::collections::HashSet<String>>> = Lazy::new(Default::default);

/// Takes its window out of `CLOSING` however the closing thread ends: after a panic left it there,
/// every later close of the window would do nothing.
#[cfg(feature = "gui")]
struct Closing(String);

#[cfg(feature = "gui")]
impl Drop for Closing {
    fn drop(&mut self) {
        CLOSING.lock().remove(&self.0);
    }
}

/// What the user wants with the terminals of a window whose page doesn't answer.
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Choice {
    Keep,
    End,
    /// Leave the window open.
    Cancel,
}

/// What closing a window that has terminals does: nothing special (None) when its page answers, else
/// what the user says.
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
fn closing(crashed: bool, answers: impl FnOnce() -> bool, ask: impl FnOnce() -> Choice) -> Option<Choice> {
    // (a crashed page that loads again just now would answer, without the terminals in it yet)
    if !crashed && answers() { None } else { Some(ask()) }
}

/// The dialog's text for these terminals.
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
fn question(terminals: &[PtyInfo]) -> String {
    let n = terminals.len();
    let agents = terminals.iter().filter(|t| t.agent).count();
    let with = match agents {
        0 => String::new(),
        _ if agents == n => " with Claude Code".into(),
        _ => format!(" ({agents} with Claude Code)"),
    };
    format!(
        "{} still running in it. DevCat can close this window and show {} in a new one. Edits that were not saved in this window are lost.",
        if n == 1 { format!("A terminal{with} is") } else { format!("{n} terminals{with} are") },
        if n == 1 { "it" } else { "them" },
    )
}

/// The user closes a window. True: not now, `on_close` closes it itself once it knows whether its page
/// answers and, if it does, whether the user means it (close_guard.rs). A window with nothing to lose
/// closes at once.
#[cfg(feature = "gui")]
pub fn on_close<R: tauri::Runtime>(window: &tauri::Window<R>) -> bool {
    use tauri::Manager;
    let label = window.label().to_string();
    if pty::owned_by(&label).is_empty() && !crate::close_guard::busy(&label) {
        return false;
    }
    // (closed again meanwhile: it's being looked at)
    if !CLOSING.lock().insert(label.clone()) {
        return true;
    }
    let window = window.clone();
    std::thread::spawn(move || {
        let _closing = Closing(label.clone());
        let app = window.app_handle();
        let crashed = CRASHES.lock().get(&label).is_some_and(|c| c.tell.is_some());
        match closing(crashed, || answers(app, &label), || ask(&window, &pty::owned_by(&label))) {
            // a page that answers: ask what would be lost (a lost one with nothing running is never kept open)
            None => {
                if crate::close_guard::may_close(&window, pty::owned_by(&label).len()) {
                    let _ = window.destroy();
                }
            }
            Some(Choice::Cancel) => {}
            // (nothing to keep when they ended while the dialog was open)
            Some(Choice::Keep) if !pty::owned_by(&label).is_empty() => replace(app, &label, if crashed { Lost::Crashed } else { Lost::Frozen }),
            Some(Choice::Keep | Choice::End) => discard(&window),
        }
    });
    true
}

/// Does the window's page still run JavaScript?
#[cfg(feature = "gui")]
fn answers<R: tauri::Runtime>(app: &tauri::AppHandle<R>, label: &str) -> bool {
    use tauri::Manager;
    let Some(page) = app.get_webview(label) else { return false };
    let (tx, rx) = std::sync::mpsc::channel();
    // (an error comes back as another text, or not at all)
    let asked = page.eval_with_callback("1 + 1", move |r| {
        let _ = tx.send(r);
    });
    asked.is_ok() && rx.recv_timeout(ANSWER).is_ok_and(|r| r == "2")
}

/// A dialog of the OS: the page can't show one.
#[cfg(feature = "gui")]
fn ask<R: tauri::Runtime>(window: &tauri::Window<R>, terminals: &[PtyInfo]) -> Choice {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
    if terminals.is_empty() {
        return Choice::End; // they ended while the page had its time to answer
    }
    let buttons = MessageDialogButtons::YesNoCancelCustom(KEEP.into(), END.into(), "Cancel".into());
    let dialog = window.dialog().message(question(terminals)).title("This window does not answer").kind(MessageDialogKind::Warning).buttons(buttons);
    // (macOS: on the window. Without one the system shows it, and it stays when DevCat quits.)
    #[cfg(target_os = "macos")]
    let dialog = dialog.parent(window);
    chosen(dialog.blocking_show_with_result())
}

#[cfg(feature = "gui")]
const KEEP: &str = "Keep running";
#[cfg(feature = "gui")]
const END: &str = "End and close";

/// Only a clear "end" ends anything.
#[cfg(feature = "gui")]
fn chosen(r: tauri_plugin_dialog::MessageDialogResult) -> Choice {
    use tauri_plugin_dialog::MessageDialogResult as R;
    match r {
        R::Yes => Choice::Keep,
        R::No => Choice::End,
        R::Custom(b) if b == KEEP => Choice::Keep,
        R::Custom(b) if b == END => Choice::End,
        _ => Choice::Cancel,
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recovered {
    /// The window's last page was lost (said once).
    lost: Option<Lost>,
    /// The window's terminals that still run, oldest first.
    terminals: Vec<PtyInfo>,
    /// With `Died`: terminals that were ended, because another version of DevCat had started them.
    ended: usize,
}

/// Asked by every page as it starts. A new window has nothing to bring back.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn page_recover(window: crate::events::Owner) -> AppResult<Recovered> {
    // (terminals of a DevCat that died are on their way: at once when there are none)
    crate::claude::host::ready().await;
    let label = window.label();
    let lost = CRASHES.lock().get_mut(label).and_then(|c| c.tell.take());
    let mut terminals = pty::owned_by(label);
    if let Some(found) = page_adopted(window).await? {
        // also the ones a phone started
        terminals.extend(found.terminals.into_iter().filter(|t| !terminals.iter().any(|o| o.id == t.id)).collect::<Vec<_>>());
        return Ok(Recovered { terminals, ..found });
    }
    Ok(Recovered { lost, terminals, ended: 0 })
}

/// Asked on `terminals-adopted`: only the terminals of a DevCat that died, which came back after the page started
/// (the terminal host didn't answer before). The first window that asks gets them.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn page_adopted(window: crate::events::Owner) -> AppResult<Option<Recovered>> {
    let found = crate::claude::host::adopted();
    Ok(found.map(|f| Recovered { lost: Some(Lost::Died), terminals: pty::give(&f.terminals, window.label()), ended: f.ended }))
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
        assert_eq!(page_recover(owner()).await.unwrap().lost, Some(Lost::Crashed));
        assert_eq!(page_recover(owner()).await.unwrap().lost, None);
    }

    #[test]
    fn closing_a_window_asks_only_when_its_page_is_lost() {
        let never = || -> Choice { panic!("asked") };
        assert_eq!(closing(false, || true, never), None, "a page that answers closes as always");
        for c in [Choice::Keep, Choice::End, Choice::Cancel] {
            assert_eq!(closing(false, || false, || c), Some(c));
            // crashed and about to load again: not taken for a page that answers
            assert_eq!(closing(true, || true, || c), Some(c));
        }
    }

    #[cfg(feature = "gui")]
    #[test]
    fn a_panic_while_closing_leaves_the_window_closeable() {
        CLOSING.lock().insert("panic-test".into());
        let died = std::thread::spawn(|| {
            let _closing = Closing("panic-test".into());
            panic!("test");
        });
        assert!(died.join().is_err());
        assert!(!CLOSING.lock().contains("panic-test"));
    }

    #[cfg(feature = "gui")]
    #[test]
    fn only_a_clear_end_ends_the_terminals() {
        use tauri_plugin_dialog::MessageDialogResult as R;
        assert_eq!((chosen(R::Yes), chosen(R::Custom(KEEP.into()))), (Choice::Keep, Choice::Keep));
        assert_eq!((chosen(R::No), chosen(R::Custom(END.into()))), (Choice::End, Choice::End));
        // Esc, the dialog's own close button, a label of the OS's
        for r in [R::Cancel, R::Ok, R::Custom("Cancel".into()), R::Custom(String::new())] {
            assert_eq!(chosen(r), Choice::Cancel);
        }
    }

    #[test]
    fn the_question_counts_the_terminals() {
        let t = |agent| PtyInfo { id: "x".into(), cwd: "/".into(), program: "p".into(), agent, agent_kind: None, origin: "desktop".into(), started_at: 0, cols: 80, rows: 24, session: None };
        assert!(question(&[t(false)]).starts_with("A terminal is still running in it. DevCat can close this window and show it"));
        assert!(question(&[t(true)]).starts_with("A terminal with Claude Code is still"));
        assert!(question(&[t(true), t(false), t(true)]).starts_with("3 terminals (2 with Claude Code) are still"));
        assert!(question(&[t(true), t(true)]).starts_with("2 terminals with Claude Code are still"));
    }
}
