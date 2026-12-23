//! What the review page needs only on macOS: its place, and when it has loaded.
//!
//! Tauri's windows let their content reach under the title bar (`TitleBarStyle::Visible` sets
//! `NSWindowStyleMask::FullSizeContentView`). WebKit starts DevCat's own page below the title bar,
//! but Tauri's `set_position` counts from the top of the window. So the review page sat a title bar
//! too high: over the tab's toolbar, with a gap below it. Here the page is placed in the part of
//! the window that the title bar leaves free (`contentLayoutRect`), where DevCat's page is too.

use super::{review_store, webview};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_web_kit::WKWebView;
use std::time::Duration;
use tauri::{Url, Webview};
use tokio::sync::oneshot;

/// The page's frame in a view `height` px high, whose free part ends at `free_top` (both from the
/// bottom, as AppKit counts), for a page at (x, y) from the top left of that free part.
fn frame(height: f64, free_top: f64, x: f64, y: f64, w: f64, h: f64) -> NSRect {
    let top = if free_top > 0.0 { free_top.min(height) } else { height };
    NSRect::new(NSPoint::new(x, top - y - h), NSSize::new(w, h))
}

/// Puts the review webview `wv` at (x, y), w × h (logical px of DevCat's page).
pub fn place(wv: &Webview, x: f64, y: f64, w: f64, h: f64) -> tauri::Result<()> {
    wv.with_webview(move |pw| {
        // SAFETY: `inner` is this webview's WKWebView, alive during this call, on the main thread.
        let Some(page) = (unsafe { pw.inner().cast::<WKWebView>().as_ref() }) else { return };
        // SAFETY: the parent is a view of the window, on the main thread.
        let (Some(parent), Some(window)) = (unsafe { page.superview() }, page.window()) else { return };
        let free = window.contentLayoutRect();
        page.setFrame(frame(parent.frame().size.height, free.origin.y + free.size.height, x.round(), y.round(), w.round(), h.round()));
    })
}

/// The address `wv` shows, or none. wry unwraps it (`url_from_webview`), on the main thread, so
/// asking a page that never loaded (its server is down) quit DevCat.
pub fn url(wv: &Webview) -> Option<Url> {
    let (tx, rx) = std::sync::mpsc::channel();
    wv.with_webview(move |pw| {
        // SAFETY: `inner` is this webview's WKWebView, alive during this call, on the main thread.
        let url = unsafe { pw.inner().cast::<WKWebView>().as_ref().and_then(|w| w.URL()) };
        let _ = tx.send(url.and_then(|u| u.absoluteString()).map(|s| s.to_string()));
    })
    .ok()?;
    address(rx.recv().ok()?)
}

fn address(said: Option<String>) -> Option<Url> {
    said?.parse().ok()
}

/// How often [`watch_load`] looks, and how many times at most (a minute).
const LOOK_EVERY: Duration = Duration::from_millis(250);
const LOOKS: usize = 240;

/// WebKit tells when a page starts and finishes, but not always that a page it shows again from its
/// back-forward cache is finished. Then the tab kept the address of the page before ("Inspect is off
/// on …"), and every action of an agent waited 10 s for the page. So while the review's `load`th page
/// isn't said to be finished, this asks the webview whether it still loads.
pub fn watch_load(wv: Webview, id: String, load: u32) {
    tauri::async_runtime::spawn(async move {
        for _ in 0..LOOKS {
            tokio::time::sleep(LOOK_EVERY).await;
            if !review_store().unfinished(&id, load) {
                return;
            }
            let (tx, rx) = oneshot::channel();
            // SAFETY: `inner` is this webview's WKWebView, alive during this call, on the main thread.
            let asked = wv.with_webview(move |pw| {
                let _ = tx.send(unsafe { pw.inner().cast::<WKWebView>().as_ref().is_some_and(|w| w.isLoading()) });
            });
            match (asked, rx.await) {
                (Ok(()), Ok(true)) => continue,
                (Ok(()), Ok(false)) => {}
                _ => return, // closed
            }
            let url = url(&wv);
            if review_store().unfinished(&id, load) {
                match url {
                    Some(url) => webview::loaded(&wv, &id, &url),
                    // nothing loaded, and nothing will: don't wait for it
                    None => review_store().gave_up(&id),
                }
            }
            return;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_without_an_address() {
        assert_eq!(address(None), None);
        assert_eq!(address(Some(String::new())), None);
        assert_eq!(address(Some("http://localhost:3000/x".into())).unwrap().path(), "/x");
    }

    #[test]
    fn the_page_starts_below_the_title_bar() {
        // a window 883 px high with a title bar of 32: the page 103 px down DevCat's own page
        let f = frame(883.0, 851.0, 352.0, 103.0, 768.0, 694.0);
        assert_eq!((f.origin.x, f.origin.y), (352.0, 54.0));
        assert_eq!(883.0 - f.origin.y - f.size.height, 32.0 + 103.0, "from the window's top");
        assert_eq!((f.size.width, f.size.height), (768.0, 694.0));
        // full screen: no title bar
        assert_eq!(frame(900.0, 900.0, 0.0, 100.0, 10.0, 200.0).origin.y, 600.0);
        // a window that says nothing useful: from the top, as Tauri does
        assert_eq!(frame(900.0, 0.0, 0.0, 100.0, 10.0, 200.0).origin.y, 600.0);
        assert_eq!(frame(900.0, 950.0, 0.0, 100.0, 10.0, 200.0).origin.y, 600.0);
    }
}
