//! Keeps DevCat Mobile running while it's in the background on Android: a foreground service
//! with a quiet "DevCat is connected" notification (android/, `KeepAliveService`). Android
//! otherwise freezes the app soon after it leaves the screen, and with it the connections to
//! the computers. Elsewhere (iOS, desktop) there's nothing to start: `supported()` is false.
//!
//! It also opens a file with another app (`view_file`, a FileProvider link): `tauri-plugin-opener`'s
//! `openPath` on Android passes a bare path to `ACTION_VIEW`, which no app accepts.
//!
//! And it shows the notifications (`notify`): with DevCat's own sounds, and with a link
//! (`devcat://open?…`) that a tap opens. `tauri-plugin-notification` can't do the second: on Android
//! it never tells what was tapped, and nothing at all when the app wasn't running.
//!
//! Driven from the app's Rust side only; the web page gets no command of this plugin.
#[cfg(target_os = "android")]
use serde::Deserialize;
use tauri::plugin::{Builder, TauriPlugin};
use tauri::{Manager, Runtime};

pub struct KeepAlive<R: Runtime> {
    #[cfg(target_os = "android")]
    handle: tauri::plugin::PluginHandle<R>,
    _r: std::marker::PhantomData<fn() -> R>,
}

#[cfg(target_os = "android")]
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Battery {
    #[serde(default)]
    unrestricted: bool,
}

impl<R: Runtime> KeepAlive<R> {
    pub fn supported(&self) -> bool {
        cfg!(target_os = "android")
    }

    #[cfg(target_os = "android")]
    fn run<T: serde::de::DeserializeOwned>(&self, cmd: &str) -> Result<T, String> {
        self.run_with(cmd, serde_json::json!({}))
    }

    #[cfg(target_os = "android")]
    fn run_with<T: serde::de::DeserializeOwned>(&self, cmd: &str, args: serde_json::Value) -> Result<T, String> {
        self.handle.run_mobile_plugin::<T>(cmd, args).map_err(|e| e.to_string())
    }

    /// Start the service (call while the app is on screen: Android refuses to start one from
    /// the background).
    pub fn start(&self) -> Result<(), String> {
        #[cfg(target_os = "android")]
        return self.run::<serde_json::Value>("start").map(|_| ());
        #[cfg(not(target_os = "android"))]
        Ok(())
    }

    pub fn stop(&self) -> Result<(), String> {
        #[cfg(target_os = "android")]
        return self.run::<serde_json::Value>("stop").map(|_| ());
        #[cfg(not(target_os = "android"))]
        Ok(())
    }

    /// Whether Android's battery optimization leaves DevCat alone (otherwise it may still cut
    /// the network now and then while the phone sleeps).
    pub fn battery_unrestricted(&self) -> bool {
        #[cfg(target_os = "android")]
        return self.run::<Battery>("battery").map(|b| b.unrestricted).unwrap_or(false);
        #[cfg(not(target_os = "android"))]
        true
    }

    /// Show a notification. `urgent`: an agent waits for the user (its own sound and channel).
    /// `link`: what a tap opens. Android only.
    pub fn notify(&self, title: &str, body: &str, urgent: bool, link: Option<&str>) -> Result<(), String> {
        #[cfg(target_os = "android")]
        return self.run_with::<serde_json::Value>("showNote", serde_json::json!({ "title": title, "body": body, "urgent": urgent, "link": link })).map(|_| ());
        #[cfg(not(target_os = "android"))]
        {
            let _ = (title, body, urgent, link);
            Err("These notifications are for Android".into())
        }
    }

    /// Open `path` (a file in the app's cache folder `open/`) with the app the user picks, as a
    /// `mime` file. Android only.
    pub fn view_file(&self, path: &str, mime: &str) -> Result<(), String> {
        #[cfg(target_os = "android")]
        return self.run_with::<serde_json::Value>("view", serde_json::json!({ "path": path, "mime": mime })).map(|_| ());
        #[cfg(not(target_os = "android"))]
        {
            let _ = (path, mime);
            Err("Opening a file in another app is for Android".into())
        }
    }

    /// Open Android's battery optimization settings, where the user can exempt DevCat.
    pub fn open_battery_settings(&self) -> Result<(), String> {
        #[cfg(target_os = "android")]
        return self.run::<serde_json::Value>("settings").map(|_| ());
        #[cfg(not(target_os = "android"))]
        Ok(())
    }
}

pub trait KeepAliveExt<R: Runtime> {
    fn keep_alive(&self) -> &KeepAlive<R>;
}

impl<R: Runtime, T: Manager<R>> KeepAliveExt<R> for T {
    fn keep_alive(&self) -> &KeepAlive<R> {
        self.state::<KeepAlive<R>>().inner()
    }
}

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("devcat-keepalive")
        .setup(|app, _api| {
            #[cfg(target_os = "android")]
            let handle = _api.register_android_plugin("dev.devcat.keepalive", "KeepAlivePlugin")?;
            app.manage(KeepAlive::<R> {
                #[cfg(target_os = "android")]
                handle,
                _r: std::marker::PhantomData,
            });
            Ok(())
        })
        .build()
}
