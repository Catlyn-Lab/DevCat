//! Closing a window or quitting with working agents, running terminals or unsaved edits asks first.
//! Each page says how many agents work and how many tabs are unsaved (`window_busy`); terminals are
//! counted here. The dialog is the OS's, so a page that stopped answering can't get in its way
//! (`page_crash::on_close` has its own question for that one).
//!
//! Only the user's close and quit come here: an update's restart and `AppHandle::exit` close no
//! window first, and `page_crash` destroys the windows it replaces.
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use std::collections::HashMap;
use tauri::{AppHandle, Runtime};

#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Busy {
    working: u32,
    unsaved: u32,
}

static BUSY: Lazy<Mutex<HashMap<String, Busy>>> = Lazy::new(Default::default);

#[tauri::command]
pub async fn window_busy(window: crate::events::Owner, working: u32, unsaved: u32) {
    note(window.label(), Busy { working, unsaved });
}

fn note(label: &str, b: Busy) {
    if b == Busy::default() {
        BUSY.lock().remove(label);
    } else {
        BUSY.lock().insert(label.to_string(), b);
    }
}

/// The window is gone.
pub fn forget(label: &str) {
    BUSY.lock().remove(label);
}

/// Did the window's page report anything that closing it would cut off?
pub fn busy(label: &str) -> bool {
    BUSY.lock().contains_key(label)
}

/// "2 agents are working and 1 tab has unsaved edits." None: nothing to lose.
fn what_is_lost(working: u32, terminals: usize, unsaved: u32) -> Option<String> {
    let mut parts = vec![];
    let count = |n: usize, one: &str, many: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {many}") };
    if working > 0 {
        parts.push(count(working as usize, "agent is working", "agents are working"));
    }
    if terminals > 0 {
        parts.push(count(terminals, "terminal is running", "terminals are running"));
    }
    if unsaved > 0 {
        parts.push(count(unsaved as usize, "tab has unsaved edits", "tabs have unsaved edits"));
    }
    let last = parts.pop()?;
    Some(if parts.is_empty() { format!("{last}.") } else { format!("{} and {last}.", parts.join(", ")) })
}

/// Blocks until answered: not for the main thread.
fn confirm<R: Runtime>(app: &AppHandle<R>, parent: Option<&tauri::Window<R>>, title: &str, message: String, yes: &str) -> bool {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult as R};
    let buttons = MessageDialogButtons::OkCancelCustom(yes.into(), "Cancel".into());
    let dialog = app.dialog().message(message).title(title).kind(MessageDialogKind::Warning).buttons(buttons);
    #[cfg(target_os = "macos")]
    let dialog = match parent {
        Some(w) => dialog.parent(w),
        None => dialog,
    };
    #[cfg(not(target_os = "macos"))]
    let _ = parent;
    match dialog.blocking_show_with_result() {
        R::Ok | R::Yes => true,
        R::Custom(b) => b == yes,
        _ => false,
    }
}

/// May this window, whose page answers, close? Asks when there is something to lose. Not for the main
/// thread.
pub fn may_close<R: Runtime>(window: &tauri::Window<R>, terminals: usize) -> bool {
    use tauri::Manager;
    let b = BUSY.lock().get(window.label()).copied().unwrap_or_default();
    let Some(what) = what_is_lost(b.working, terminals, b.unsaved) else { return true };
    confirm(window.app_handle(), Some(window), "Close this window?", what, "Close window")
}

/// The app menu's Quit (macOS; the menu's own item would quit without a word).
#[cfg(target_os = "macos")]
pub fn quit<R: Runtime>(app: &AppHandle<R>) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static ASKING: AtomicBool = AtomicBool::new(false);
    let all = BUSY.lock().values().fold(Busy::default(), |a, b| Busy { working: a.working + b.working, unsaved: a.unsaved + b.unsaved });
    let Some(what) = what_is_lost(all.working, crate::claude::pty::list().len(), all.unsaved) else { return app.exit(0) };
    if ASKING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        if confirm(&app, None, "Quit DevCat?", what, "Quit") {
            app.exit(0);
        }
        ASKING.store(false, Ordering::SeqCst);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_says_what_would_be_lost() {
        assert_eq!(what_is_lost(0, 0, 0), None);
        assert_eq!(what_is_lost(1, 0, 0).unwrap(), "1 agent is working.");
        assert_eq!(what_is_lost(0, 2, 1).unwrap(), "2 terminals are running and 1 tab has unsaved edits.");
        assert_eq!(what_is_lost(2, 1, 3).unwrap(), "2 agents are working, 1 terminal is running and 3 tabs have unsaved edits.");
    }

    #[test]
    fn a_window_is_busy_until_its_page_says_otherwise_or_it_is_gone() {
        note("busy-test", Busy { working: 0, unsaved: 1 });
        assert!(busy("busy-test"));
        note("busy-test", Busy::default());
        assert!(!busy("busy-test"));
        note("busy-test", Busy { working: 1, unsaved: 0 });
        forget("busy-test");
        assert!(!busy("busy-test"));
    }
}
