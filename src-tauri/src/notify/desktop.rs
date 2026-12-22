//! Notifications of this computer's OS, for notes from another computer this one drives
//! (`computers::on_note`, `docs/remote-computers.md`). Windows: a toast whose click DevCat gets
//! (`tauri-winrt-notification`); macOS and Linux: `notify-rust` (a click there does what the OS
//! does, DevCat doesn't hear of it). Not `tauri-plugin-notification`: its page script would go into
//! every webview, the review's too (AGENTS.md, "Page review"). DevCat never changes the OS's own rules: Focus Assist / Do not
//! disturb ("while gaming", full screen) may hide or hold a notification, and that stays the user's
//! choice.
use serde_json::Value;

/// Show `title` / `body`. A click brings the window to the front and sends it `computer-note-open`
/// with `click` ({ computer, open }), which opens that terminal; `click` { window } (a tab of this
/// computer, `notify_tab`) only brings that window to the front.
#[cfg(feature = "gui")]
pub fn show(title: String, body: String, click: Value) {
    let Some(app) = crate::events::app().cloned() else { return };
    #[cfg(windows)]
    std::thread::spawn(move || {
        use tauri_winrt_notification::{Sound, Toast};
        let id = app_id(&app);
        let on_click = app.clone();
        let shown = Toast::new(&id)
            .title(&title)
            .text1(&body)
            .sound(Some(Sound::Default))
            .on_activated(move |_| {
                clicked(&on_click, &click);
                Ok(())
            })
            .show();
        if let Err(e) = shown {
            eprintln!("notification failed: {e}");
        }
    });
    #[cfg(not(windows))]
    std::thread::spawn(move || {
        let _ = (&click, &app);
        #[cfg(target_os = "macos")]
        if !from_target() {
            // filed under DevCat (its icon), not the default app
            static APP: std::sync::Once = std::sync::Once::new();
            APP.call_once(|| {
                let _ = notify_rust::set_application(&app.config().identifier);
            });
        }
        if let Err(e) = notify_rust::Notification::new().appname("DevCat").summary(&title).body(&body).show() {
            eprintln!("notification failed: {e}");
        }
    });
}

#[cfg(not(feature = "gui"))]
pub fn show(_title: String, _body: String, _click: Value) {}

/// The id Windows files the toast under: the installed app's (its bundle identifier), or
/// PowerShell's for a build run from `target\` (no installed shortcut carries the identifier there,
/// and Windows shows nothing for an unknown id). The same choice `tauri-plugin-notification` makes.
#[cfg(all(feature = "gui", windows))]
fn app_id(app: &tauri::AppHandle) -> String {
    if from_target() { tauri_winrt_notification::Toast::POWERSHELL_APP_ID.to_string() } else { app.config().identifier.clone() }
}

/// A build run from Cargo's `target` folder, not an installed app.
#[cfg(all(feature = "gui", any(windows, target_os = "macos")))]
fn from_target() -> bool {
    std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.to_string_lossy().replace('\\', "/").to_ascii_lowercase())).is_some_and(|d| d.ends_with("/target/debug") || d.ends_with("/target/release"))
}

#[cfg(all(feature = "gui", windows))]
fn clicked(app: &tauri::AppHandle, click: &Value) {
    use tauri::{Emitter, Manager};
    // a note about a tab of this computer: its window, and nothing to open
    if let Some(label) = click["window"].as_str() {
        if let Some(w) = app.get_window(label) {
            let _ = w.unminimize();
            let _ = w.show();
            let _ = w.set_focus();
        }
        return;
    }
    if let Some(w) = app.get_webview_window("main").or_else(|| app.webview_windows().into_values().next()) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
    let _ = app.emit("computer-note-open", click.clone());
}
