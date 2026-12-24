//! Multiple app windows. Every window runs its own copy of the frontend (own tabs, own
//! project focus); backend sessions (connections, port-forwards, tunnels) are shared.
//! Terminals, Claude runs and Kubernetes log / watch / exec streams belong to the window
//! that started them and are stopped when it closes.
use crate::error::{AppError, AppResult};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use tauri::{AppHandle, Manager, Runtime, WebviewUrl, WebviewWindowBuilder};

/// Offset of a new window from the one that opened it.
const CASCADE: f64 = 28.0;

static NEXT: AtomicUsize = AtomicUsize::new(1);
/// Windows opened for a ghost chat: they show only that (no tabs, no warnings).
static GHOSTS: Lazy<Mutex<HashSet<String>>> = Lazy::new(Default::default);

/// `main` while it's open, else one of the others (never a ghost chat's).
fn pick_fallback<'a>(labels: impl Iterator<Item = &'a str>, ghosts: &HashSet<String>) -> Option<&'a str> {
    labels.filter(|l| !ghosts.contains(*l)).min_by_key(|l| (*l != "main", *l))
}

/// Is there a window that shows the app (not only ghost chats'), hidden and minimised ones too?
pub(crate) fn shows_app<R: Runtime>(app: &AppHandle<R>) -> bool {
    pick_fallback(app.windows().keys().map(String::as_str), &GHOSTS.lock()).is_some()
}

/// The window that takes what belongs to none in particular (a phone's terminal or chat, the memory
/// warning for one). `main` may be gone: closed, or replaced after its web view died.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn fallback_window(app: AppHandle) -> AppResult<Option<String>> {
    // `windows`, not `webview_windows`: the latter leaves out a window with a Review page in it
    let windows = app.windows();
    Ok(pick_fallback(windows.keys().map(String::as_str), &GHOSTS.lock()).map(str::to_string))
}

/// Frontend URL for a new window: `focus` = project to focus, `tab` = tab spec to open.
fn window_url(project_id: Option<&str>, tab: Option<&serde_json::Value>) -> String {
    let mut url = tauri::Url::parse("http://localhost/index.html").expect("static url");
    {
        let mut q = url.query_pairs_mut();
        if let Some(p) = project_id.filter(|p| !p.is_empty()) {
            q.append_pair("focus", p);
        }
        if let Some(t) = tab.filter(|t| !t.is_null()) {
            q.append_pair("tab", &t.to_string());
        }
    }
    match url.query().filter(|q| !q.is_empty()) {
        Some(q) => format!("index.html?{q}"),
        None => "index.html".into(),
    }
}

pub(crate) fn next_label<R: Runtime>(app: &AppHandle<R>) -> String {
    loop {
        let label = format!("win-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        if app.get_webview_window(&label).is_none() {
            return label;
        }
    }
}

/// Open another app window (same size / behavior as the main one), cascaded from the caller.
/// Returns the new window's label. Async so the builder doesn't deadlock on Windows.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn open_window(
    app: AppHandle,
    window: tauri::Window,
    project_id: Option<String>,
    tab: Option<serde_json::Value>,
) -> AppResult<String> {
    create(&app, Some(&window), project_id.as_deref(), tab.as_ref())
}

pub fn create<R: Runtime>(
    app: &AppHandle<R>,
    from: Option<&tauri::Window<R>>,
    project_id: Option<&str>,
    tab: Option<&serde_json::Value>,
) -> AppResult<String> {
    let label = next_label(app);
    create_labelled(app, &label, from, project_id, tab)?;
    Ok(label)
}

/// `create` with a label from `next_label`.
pub(crate) fn create_labelled<R: Runtime>(
    app: &AppHandle<R>,
    label: &str,
    from: Option<&tauri::Window<R>>,
    project_id: Option<&str>,
    tab: Option<&serde_json::Value>,
) -> AppResult<()> {
    if tab.and_then(|t| t.get("ghost")).and_then(serde_json::Value::as_bool) == Some(true) {
        GHOSTS.lock().insert(label.to_string());
    }
    let url = WebviewUrl::App(window_url(project_id, tab).into());
    let mut b = WebviewWindowBuilder::new(app, label, url)
        .title("DevCat")
        .inner_size(1440.0, 900.0)
        .min_inner_size(960.0, 600.0)
        // See-through when Appearance → Window glass is on (the page paints a solid background otherwise).
        .transparent(true)
        .disable_drag_drop_handler();
    // Cascade from the calling window (or the focused one, e.g. for the app menu).
    let origin = from.cloned().or_else(|| {
        let mut wins = app.webview_windows().into_values();
        wins.find(|w| w.is_focused().unwrap_or(false)).map(|w| w.as_ref().window())
    });
    match origin.and_then(|w| Some((w.outer_position().ok()?, w.scale_factor().ok()?))) {
        Some((pos, scale)) => {
            let pos = pos.to_logical::<f64>(scale);
            b = b.position(pos.x + CASCADE, pos.y + CASCADE);
        }
        None => b = b.center(),
    }
    let _window = b.build().map_err(|e| AppError::msg(format!("Could not open a window: {e}")))?;
    #[cfg(windows)]
    crate::page_crash::watch(&_window);
    Ok(())
}

/// A window was closed: stop what it started.
pub fn on_destroyed(label: &str) {
    crate::agent::close_ghosts_of(label);
    crate::claude::pty::close_owned_by(label);
    crate::infra::k8s::streams::stop_owned_by(label, None);
    crate::infra::k8s::release_window(label);
    crate::review::on_window_destroyed(label);
    // (terminals on other computers keep running: this only stops showing them)
    crate::computers::on_window_destroyed(label);
    crate::close_guard::forget(label);
    let label = label.to_string();
    crate::rt::spawn(async move { crate::claude::runner::stop_owned_by(&label).await });
}

/// The focused app window (`windows`: one with a Review page in it is left out of `webview_windows`).
#[cfg(target_os = "macos")]
fn focused<R: Runtime>(app: &AppHandle<R>) -> Option<tauri::Window<R>> {
    app.windows().into_values().find(|w| w.is_focused().unwrap_or(false))
}

/// macOS: the default app menu (Edit stays intact) with "New Window ⇧⌘N", and with its own Close and
/// Quit items: the default ones close the window on ⌘W, ending its terminals, and quit without asking.
/// ⌘W is "Close Tab" here; ⇧⌘W and Quit ask first when there's something to lose (close_guard.rs).
/// (Quit from the Dock and a log-out don't pass through the menu.)
#[cfg(target_os = "macos")]
pub fn install_menu<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, WINDOW_SUBMENU_ID};
    let menu = Menu::default(app)?;
    let submenus: Vec<_> = menu.items()?.into_iter().filter_map(|i| i.as_submenu().cloned()).collect();
    // the last item of a submenu of `Menu::default`, and `extra` separators above it
    let drop_last = |m: &tauri::menu::Submenu<R>, extra: usize| -> tauri::Result<()> {
        for _ in 0..=extra {
            let n = m.items()?.len();
            if n > 0 {
                m.remove_at(n - 1)?;
            }
        }
        Ok(())
    };
    // The app menu ("DevCat", the first submenu): Check for Updates… right after About, its own Quit.
    if let Some(app_menu) = submenus.first() {
        let item = MenuItem::with_id(app, CHECK_UPDATES_MENU_ID, "Check for Updates…", true, None::<&str>)?;
        app_menu.insert(&item, 1)?;
        app_menu.insert(&PredefinedMenuItem::separator(app)?, 2)?;
        app_menu.insert(&CheckMenuItem::with_id(app, PAUSE_AI_MENU_ID, "Pause AI Access", true, crate::mcp_gate::paused(), None::<&str>)?, 3)?;
        app_menu.insert(&PredefinedMenuItem::separator(app)?, 4)?;
        drop_last(app_menu, 0)?;
        app_menu.append(&MenuItem::with_id(app, QUIT_MENU_ID, "Quit DevCat", true, Some("CmdOrCtrl+Q"))?)?;
    }
    if let Some(file) = submenus.iter().find(|s| s.text().is_ok_and(|t| t == "File")) {
        drop_last(file, 0)?; // Close Window
        file.append(&MenuItem::with_id(app, NEW_WINDOW_MENU_ID, "New Window", true, Some("CmdOrCtrl+Shift+N"))?)?;
        file.append(&PredefinedMenuItem::separator(app)?)?;
        // no accelerator: the page takes ⌘W itself, where a held key is known as a repeat
        file.append(&MenuItem::with_id(app, CLOSE_TAB_MENU_ID, "Close Tab", true, None::<&str>)?)?;
        file.append(&MenuItem::with_id(app, CLOSE_WINDOW_MENU_ID, "Close Window", true, Some("CmdOrCtrl+Shift+W"))?)?;
    }
    if let Some(window) = submenus.iter().find(|s| s.id() == WINDOW_SUBMENU_ID) {
        drop_last(window, 1)?; // Close Window and its separator
    }
    app.set_menu(menu)?;
    app.on_menu_event(|app, e| {
        use tauri::{Emitter, EventTarget};
        if e.id() == NEW_WINDOW_MENU_ID {
            if let Err(err) = create(app, None, None, None) {
                eprintln!("{err}");
            }
        } else if e.id() == CHECK_UPDATES_MENU_ID {
            // Only one window shows the update dialog: the focused one (else the main window).
            let windows = app.windows();
            let label = focused(app)
                .map(|w| w.label().to_string())
                .or_else(|| windows.contains_key("main").then(|| "main".to_string()))
                .or_else(|| windows.keys().next().cloned());
            if let Some(label) = label {
                let _ = app.emit_to(EventTarget::webview_window(label), "menu-check-updates", ());
            }
        } else if e.id() == CLOSE_TAB_MENU_ID {
            if let Some(w) = focused(app) {
                let _ = app.emit_to(EventTarget::webview_window(w.label()), "menu-close-tab", ());
            }
        } else if e.id() == CLOSE_WINDOW_MENU_ID {
            // as the red button does (`page_crash::on_close`)
            if let Some(w) = focused(app) {
                let _ = w.close();
            }
        } else if e.id() == PAUSE_AI_MENU_ID {
            // the click changed the tick already: do what it shows now
            if let Some(on) = pause_item(app).and_then(|i| i.is_checked().ok())
                && let Err(err) = crate::mcp_gate::set_paused(on)
            {
                eprintln!("pausing AI access failed: {err}");
                show_paused(app, crate::mcp_gate::paused());
            }
        } else if e.id() == QUIT_MENU_ID {
            crate::close_guard::quit(app);
        }
    });
    Ok(())
}

#[cfg(target_os = "macos")]
fn pause_item<R: Runtime>(app: &AppHandle<R>) -> Option<tauri::menu::CheckMenuItem<R>> {
    let app_menu = app.menu()?.items().ok()?.first()?.as_submenu()?.clone();
    app_menu.get(PAUSE_AI_MENU_ID)?.as_check_menuitem().cloned()
}

/// The app menu's "Pause AI Access" shows `on`.
#[cfg(target_os = "macos")]
pub fn show_paused<R: Runtime>(app: &AppHandle<R>, on: bool) {
    if let Some(i) = pause_item(app) {
        let _ = i.set_checked(on);
    }
}

#[cfg(target_os = "macos")]
const PAUSE_AI_MENU_ID: &str = "devcat-pause-ai";
#[cfg(target_os = "macos")]
const NEW_WINDOW_MENU_ID: &str = "devcat-new-window";
#[cfg(target_os = "macos")]
const CHECK_UPDATES_MENU_ID: &str = "devcat-check-updates";
#[cfg(target_os = "macos")]
const CLOSE_TAB_MENU_ID: &str = "devcat-close-tab";
#[cfg(target_os = "macos")]
const CLOSE_WINDOW_MENU_ID: &str = "devcat-close-window";
#[cfg(target_os = "macos")]
const QUIT_MENU_ID: &str = "devcat-quit";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fallback_window_is_main_or_another_one() {
        let ghosts = HashSet::from(["win-1".to_string()]);
        let pick = |l: &[&'static str]| pick_fallback(l.iter().copied(), &ghosts);
        assert_eq!(pick(&["win-2", "main", "win-3"]), Some("main"));
        assert_eq!(pick(&["win-3", "win-1", "win-2"]), Some("win-2"));
        assert_eq!(pick(&["win-1"]), None);
    }

    #[test]
    fn url_query() {
        assert_eq!(window_url(None, None), "index.html");
        assert_eq!(window_url(Some(""), Some(&serde_json::Value::Null)), "index.html");
        let u = window_url(Some("p 1"), Some(&serde_json::json!({ "type": "query", "connId": "a&b" })));
        assert!(u.starts_with("index.html?focus=p+1&tab="), "{u}");
        let parsed = tauri::Url::parse(&format!("http://x/{u}")).unwrap();
        let tab = parsed.query_pairs().find(|(k, _)| k == "tab").unwrap().1;
        assert_eq!(serde_json::from_str::<serde_json::Value>(&tab).unwrap()["connId"], "a&b");
    }
}
