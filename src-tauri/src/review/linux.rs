//! Placing the review page on Linux.
//!
//! On Linux Tauri packs a child webview (`Window::add_child`) into the window's vertical `gtk::Box`,
//! under DevCat's own webview, and its `set_position` / `set_size` do nothing there (wry only moves
//! webviews whose parent is a `gtk::Fixed`). So the page showed below the window, as wide as it,
//! and the window grew to make room.
//!
//! Instead, the first review page in a window wraps DevCat's webview in a `gtk::Overlay` (named
//! [`LAYER`]), and each review page becomes one of its overlay children. The overlay asks where an
//! overlay child goes (`get-child-position`) and gets the page's rect from [`RECTS`]; everything
//! outside that rect stays DevCat's. Showing, hiding and closing still go through Tauri.

use gtk::prelude::*;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::LazyLock;
use tauri::Webview;

/// The widget name of the overlay that holds DevCat's webview and the review pages.
const LAYER: &str = "devcat-review-layer";

/// Where each review page goes (widget name = webview label → x, y, w, h in logical px of the window).
static RECTS: LazyLock<Mutex<HashMap<String, (i32, i32, i32, i32)>>> = LazyLock::new(Default::default);

/// Puts the review webview `wv` at (x, y), w × h (logical px of the window's content).
pub fn place(wv: &Webview, x: f64, y: f64, w: f64, h: f64) -> tauri::Result<()> {
    let name = wv.label().to_string();
    let px = |v: f64| v.round() as i32;
    RECTS.lock().insert(name.clone(), (px(x.max(0.0)), px(y.max(0.0)), px(w.max(1.0)), px(h.max(1.0))));
    // runs on the main thread, where GTK must be used
    wv.with_webview(move |pw| {
        let page: gtk::Widget = pw.inner().upcast();
        if page.widget_name() != name.as_str() {
            page.set_widget_name(&name);
        }
        if let Err(e) = adopt(&page) {
            eprintln!("review page {name}: couldn't place it over the window: {e}");
            return;
        }
        if let Some(layer) = page.parent() {
            layer.queue_resize();
        }
    })
}

/// Forgets a closed review page's place.
pub fn forget(label: &str) {
    RECTS.lock().remove(label);
}

/// Moves the page from the window's box into the overlay (made on first use). Nothing if it's
/// there already.
fn adopt(page: &gtk::Widget) -> Result<(), &'static str> {
    let parent = page.parent().ok_or("it has no parent")?;
    if parent.widget_name() == LAYER {
        return Ok(());
    }
    let vbox = parent.downcast::<gtk::Box>().map_err(|_| "it isn't in the window's box")?;
    let layer = match vbox.children().into_iter().find(|c| c.widget_name() == LAYER) {
        Some(o) => o.downcast::<gtk::Overlay>().map_err(|_| "the review layer isn't an overlay")?,
        None => wrap_main(&vbox, page)?,
    };
    vbox.remove(page);
    layer.add_overlay(page);
    Ok(())
}

/// Wraps DevCat's own webview (the other WebKit view in the window's box) in the overlay, in the
/// same spot of the box.
fn wrap_main(vbox: &gtk::Box, page: &gtk::Widget) -> Result<gtk::Overlay, &'static str> {
    let children = vbox.children();
    let at = children
        .iter()
        .position(|c| c != page && c.type_().name() == "WebKitWebView")
        .ok_or("DevCat's own webview isn't in the window's box")?;
    let main = children[at].clone();
    let focused = main.has_focus();
    let layer = gtk::Overlay::new();
    layer.set_widget_name(LAYER);
    layer.connect_get_child_position(|_, child| {
        let (x, y, w, h) = *RECTS.lock().get(child.widget_name().as_str())?;
        Some(gtk::gdk::Rectangle::new(x, y, w, h))
    });
    vbox.remove(&main);
    layer.add(&main);
    vbox.pack_start(&layer, true, true, 0);
    vbox.reorder_child(&layer, at as i32);
    layer.show();
    if focused {
        main.grab_focus();
    }
    Ok(layer)
}
