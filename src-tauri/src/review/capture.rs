//! A picture of the reviewed page, taken by the webview itself (what the user sees, their signed-in
//! page included), for `review_screenshot`: macOS `takeSnapshot`, Windows `CapturePreview`, Linux
//! `webkit_web_view_get_snapshot`.

use super::agent;
use super::Review;
use image::{imageops::FilterType, DynamicImage, ImageFormat};
use serde_json::{json, Value};
use std::io::Cursor;
use std::time::Duration;
use tauri::{AppHandle, Webview};
use tokio::sync::oneshot;

type Shot = Result<DynamicImage, String>;

/// How long the webview may take for one picture.
const TAKES: Duration = Duration::from_secs(8);
/// The widest a picture goes to a model, and the tallest (more is sent as several).
const WIDE: u32 = 1600;
const TALL: u32 = 2000;
/// The most parts a whole page is sent in, and the most screens that are looked at for it.
const PARTS: usize = 6;
const SCREENS: usize = 24;
/// Over this a picture goes as JPEG (`harness::images` takes 5 MB).
const PNG_MAX: usize = 4 * 1024 * 1024;

/// One picture, ready to send.
#[derive(Debug)]
pub struct Picture {
    pub media_type: &'static str,
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

fn decoded(png: &[u8]) -> Shot {
    image::load_from_memory_with_format(png, ImageFormat::Png).map_err(|e| format!("The page's picture couldn't be read: {e}"))
}

/// The visible part of the page.
async fn visible(wv: &Webview) -> Shot {
    let (tx, rx) = oneshot::channel::<Shot>();
    wv.with_webview(move |pw| platform::take(pw, tx)).map_err(|e| format!("The page's picture couldn't be taken: {e}"))?;
    match tokio::time::timeout(TAKES, rx).await {
        Ok(Ok(shot)) => shot,
        _ => Err("The page's picture couldn't be taken: the webview gives none while the page is hidden. Ask the user to show the Review tab.".into()),
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use block2::RcBlock;
    use objc2::AnyThread;
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage};
    use objc2_foundation::{NSDictionary, NSError};
    use objc2_web_kit::WKWebView;
    use std::cell::Cell;

    /// The picture as PNG. Called on the main thread, by WebKit.
    fn png(image: *mut NSImage) -> Option<Vec<u8>> {
        // SAFETY: WebKit hands the block an image that lives while it runs, or none.
        let image = unsafe { image.as_ref() }?;
        let tiff = image.TIFFRepresentation()?;
        let rep = NSBitmapImageRep::initWithData(NSBitmapImageRep::alloc(), &tiff)?;
        // SAFETY: no properties are given, so none has a wrong type.
        let png = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }?;
        Some(png.to_vec())
    }

    pub fn take(pw: tauri::webview::PlatformWebview, tx: oneshot::Sender<Shot>) {
        let tx = Cell::new(Some(tx));
        let done = RcBlock::new(move |image: *mut NSImage, _: *mut NSError| {
            if let Some(tx) = tx.take() {
                let _ = tx.send(png(image).ok_or_else(|| "The page gave no picture".to_string()).and_then(|p| decoded(&p)));
            }
        });
        // SAFETY: `inner` is this webview's WKWebView, alive during this call, on the main thread.
        unsafe {
            if let Some(view) = pw.inner().cast::<WKWebView>().as_ref() {
                view.takeSnapshotWithConfiguration_completionHandler(None, &done);
            }
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use webview2_com::CapturePreviewCompletedHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2Controller, COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG};
    use windows::core::Result as WinResult;
    use windows::Win32::System::Com::{IStream, STREAM_SEEK_SET};
    use windows::Win32::UI::Shell::SHCreateMemStream;

    /// What was written to the stream.
    fn all(stream: &IStream) -> WinResult<Vec<u8>> {
        let mut out = vec![];
        let mut buf = vec![0u8; 64 * 1024];
        // SAFETY: `buf` and `read` are writable for the lengths given.
        unsafe {
            stream.Seek(0, STREAM_SEEK_SET, None)?;
            loop {
                let mut read = 0u32;
                stream.Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut read)).ok()?;
                if read == 0 {
                    return Ok(out);
                }
                out.extend_from_slice(&buf[..read as usize]);
            }
        }
    }

    fn start(controller: &ICoreWebView2Controller, tx: oneshot::Sender<Shot>) -> WinResult<()> {
        // SAFETY: COM calls on the webview's own thread, with interfaces that outlive them.
        unsafe {
            let core = controller.CoreWebView2()?;
            let stream = SHCreateMemStream(None).ok_or_else(windows::core::Error::empty)?;
            let written = stream.clone();
            let done = CapturePreviewCompletedHandler::create(Box::new(move |res| {
                let shot = res.and_then(|_| all(&written)).map_err(|e| format!("The page's picture couldn't be taken: {e}"));
                let _ = tx.send(shot.and_then(|p| decoded(&p)));
                Ok(())
            }));
            core.CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, &stream, &done)
        }
    }

    pub fn take(pw: tauri::webview::PlatformWebview, tx: oneshot::Sender<Shot>) {
        // (an error drops `tx`: `visible` says so)
        let _ = start(&pw.controller(), tx);
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use gtk::cairo::{Format, ImageSurface};
    use webkit2gtk::{SnapshotOptions, SnapshotRegion, WebViewExt};

    /// Cairo's pixels (BGRA in memory, premultiplied; a page's picture has no see-through parts).
    fn pixels(mut s: ImageSurface) -> Shot {
        let (w, h, stride, format) = (s.width() as u32, s.height() as u32, s.stride() as usize, s.format());
        if !matches!(format, Format::ARgb32 | Format::Rgb24) {
            return Err("The page's picture is in a form DevCat doesn't read".into());
        }
        s.flush();
        let data = s.data().map_err(|e| format!("The page's picture couldn't be read: {e}"))?;
        let mut out = Vec::with_capacity((w * h * 3) as usize);
        for row in data.chunks(stride).take(h as usize) {
            for p in row.chunks_exact(4).take(w as usize) {
                let v = u32::from_ne_bytes([p[0], p[1], p[2], p[3]]);
                out.extend_from_slice(&[(v >> 16) as u8, (v >> 8) as u8, v as u8]);
            }
        }
        image::RgbImage::from_raw(w, h, out).map(DynamicImage::ImageRgb8).ok_or_else(|| "The page's picture couldn't be read".into())
    }

    pub fn take(pw: tauri::webview::PlatformWebview, tx: oneshot::Sender<Shot>) {
        pw.inner().snapshot(SnapshotRegion::Visible, SnapshotOptions::NONE, None::<&gtk::gio::Cancellable>, move |res| {
            let shot = res
                .map_err(|e| format!("The page's picture couldn't be taken: {e}"))
                .and_then(|s| ImageSurface::try_from(s).map_err(|_| "The page's picture is in a form DevCat doesn't read".to_string()))
                .and_then(pixels);
            let _ = tx.send(shot);
        });
    }
}

/// `img` at most `wide` × `tall`, never made larger.
fn fit(img: DynamicImage, wide: u32, tall: u32) -> DynamicImage {
    if img.width() <= wide && img.height() <= tall { img } else { img.resize(wide, tall, FilterType::Triangle) }
}

fn encode(img: &DynamicImage) -> Result<Picture, String> {
    let bad = |e: image::ImageError| format!("The page's picture couldn't be saved: {e}");
    let img = DynamicImage::ImageRgb8(img.to_rgb8());
    let mut png = Cursor::new(vec![]);
    img.write_to(&mut png, ImageFormat::Png).map_err(bad)?;
    let (media_type, data) = if png.get_ref().len() <= PNG_MAX {
        ("image/png", png.into_inner())
    } else {
        let mut jpg = vec![];
        img.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 85)).map_err(bad)?;
        ("image/jpeg", jpg)
    };
    Ok(Picture { media_type, data, width: img.width(), height: img.height() })
}

/// The part of `img` (a picture of a page `css_width` px wide) at `rect` (CSS px).
fn crop(img: &DynamicImage, css_width: f64, rect: &Value) -> DynamicImage {
    let scale = f64::from(img.width()) / css_width.max(1.0);
    let at = |k: &str| (rect[k].as_f64().unwrap_or(0.0).max(0.0) * scale).round() as u32;
    let (x, y) = (at("x").min(img.width().saturating_sub(1)), at("y").min(img.height().saturating_sub(1)));
    img.crop_imm(x, y, at("width").clamp(1, img.width() - x), at("height").clamp(1, img.height() - y))
}

/// Screens of a page, put under each other by where each one was scrolled to.
struct Tall {
    page: image::RgbImage,
    /// Picture px per CSS px, after `fit`.
    scale: f64,
    filled: u32,
}

impl Tall {
    fn new(first: &DynamicImage, css_width: f64, css_height: f64) -> Tall {
        let width = first.width().min(css_width.round().max(1.0) as u32).min(WIDE);
        let scale = f64::from(width) / css_width.max(1.0);
        let height = ((css_height * scale).round() as u32).clamp(1, TALL * PARTS as u32);
        Tall { page: image::RgbImage::new(width, height), scale, filled: 0 }
    }

    fn put(&mut self, shot: &DynamicImage, css_y: f64) {
        let w = self.page.width();
        let h = (f64::from(shot.height()) * f64::from(w) / f64::from(shot.width().max(1))).round() as u32;
        let part = shot.resize_exact(w, h.max(1), FilterType::Triangle).to_rgb8();
        let y = (css_y.max(0.0) * self.scale).round() as i64;
        image::imageops::replace(&mut self.page, &part, 0, y);
        self.filled = self.filled.max((y as u32).saturating_add(h)).min(self.page.height());
    }

    fn parts(self) -> Vec<DynamicImage> {
        let img = DynamicImage::ImageRgb8(self.page);
        (0..self.filled.div_ceil(TALL)).map(|i| img.crop_imm(0, i * TALL, img.width(), TALL.min(self.filled - i * TALL))).collect()
    }
}

/// `review_screenshot`: what it shows, and the pictures (more than one only for a long `full` page).
pub async fn screenshot(app: &AppHandle, r: &Review, selector: Option<&str>, full: bool) -> Result<(String, Vec<Picture>), String> {
    let wv = agent::own_page(app, r)?;
    let (what, shots) = match selector {
        Some(sel) => {
            let at = agent::op(app, r, "rect", json!({ "selector": sel })).await?;
            let img = visible(&wv).await?;
            let note = if at["cut"] == true { " (the part of it that fits on the screen)" } else { "" };
            (format!("the element `{sel}`{note}"), vec![crop(&img, at["width"].as_f64().unwrap_or(1.0), &at["rect"])])
        }
        None if full => {
            let done = tiles(app, r, &wv).await;
            // whatever happened: the page goes back to how it was
            let _ = agent::op(app, r, "untile", json!({})).await;
            done?
        }
        None => ("the visible part of the page".to_string(), vec![visible(&wv).await?]),
    };
    // it may have gone to another site meanwhile: that one isn't shown to an agent
    agent::own_page(app, r)?;
    let pictures = tokio::task::spawn_blocking(move || shots.into_iter().map(|s| encode(&fit(s, WIDE, TALL))).collect::<Result<Vec<_>, _>>())
        .await
        .map_err(|e| e.to_string())??;
    Ok((what, pictures))
}

async fn tiles(app: &AppHandle, r: &Review, wv: &Webview) -> Result<(String, Vec<DynamicImage>), String> {
    let mut tall: Option<Tall> = None;
    let mut y = 0.0;
    let mut left = false;
    for i in 0..=SCREENS {
        let at = agent::op(app, r, "tile", json!({ "y": y })).await?;
        let n = |k: &str| at[k].as_f64().filter(|v| v.is_finite()).unwrap_or(0.0);
        let (w, h, page) = (n("width").max(1.0), n("height").max(1.0), n("pageHeight"));
        let shot = visible(wv).await?;
        let t = tall.get_or_insert_with(|| Tall::new(&shot, w, page.max(h)));
        t.put(&shot, n("y"));
        y = n("y") + h;
        if y >= page - 1.0 || t.filled >= t.page.height() {
            left = y < page - 1.0;
            break;
        }
        left = i == SCREENS;
        if left {
            break;
        }
    }
    let parts = tall.map(Tall::parts).unwrap_or_default();
    let n = parts.len();
    let mut what = "the whole page".to_string();
    if n > 1 {
        what.push_str(&format!(" in {n} pictures, from the top"));
    }
    if left {
        what.push_str(" (it's longer than that: scroll with `review_act` and take the visible part for the rest)");
    }
    Ok((what, parts))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    fn flat(w: u32, h: u32, c: [u8; 3]) -> DynamicImage {
        DynamicImage::ImageRgb8(RgbImage::from_pixel(w, h, Rgb(c)))
    }

    #[test]
    fn an_element_is_cut_out_at_the_screens_scale() {
        let mut img = RgbImage::new(200, 100); // a page 100 px wide on a 2x screen
        for x in 20..40 {
            for y in 40..60 {
                img.put_pixel(x, y, Rgb([255, 0, 0]));
            }
        }
        let img = DynamicImage::ImageRgb8(img);
        let c = crop(&img, 100.0, &json!({ "x": 10, "y": 20, "width": 10, "height": 10 })).to_rgb8();
        assert_eq!(c.dimensions(), (20, 20));
        assert!(c.pixels().all(|p| p.0 == [255, 0, 0]));
        // whatever a page answers with
        assert_eq!(crop(&img, 0.0, &json!({ "x": 1e12, "y": -5, "width": 1e30 })).to_rgb8().height(), 1);
        assert_eq!(crop(&img, 100.0, &json!("x")).to_rgb8().dimensions(), (1, 1));
    }

    #[test]
    fn a_long_page_is_put_together_and_sent_in_parts() {
        // 1000 px wide, 4500 px long, on a 2x screen 1000 px high; the last screen overlaps
        let mut t = Tall::new(&flat(2000, 2000, [1, 1, 1]), 1000.0, 4500.0);
        for (y, c) in [(0.0, 10), (1000.0, 20), (2000.0, 30), (3000.0, 40), (3500.0, 50)] {
            t.put(&flat(2000, 2000, [c, c, c]), y);
        }
        assert_eq!(t.page.dimensions(), (1000, 4500));
        assert_eq!([0, 999, 1500, 3400, 3500, 4499].map(|y| t.page.get_pixel(5, y).0[0]), [10, 10, 20, 40, 50, 50]);
        let parts = t.parts();
        assert_eq!(parts.iter().map(|p| (p.width(), p.height())).collect::<Vec<_>>(), [(1000, 2000), (1000, 2000), (1000, 500)]);
        // a page that says it's endless
        let t = Tall::new(&flat(100, 100, [0, 0, 0]), 100.0, 1e12);
        assert_eq!(t.page.height(), TALL * PARTS as u32);
    }

    #[test]
    fn pictures_are_png_within_the_limits_and_jpeg_when_heavy() {
        let p = encode(&fit(flat(3000, 1500, [9, 9, 9]), WIDE, TALL)).unwrap();
        assert_eq!((p.media_type, p.width, p.height), ("image/png", 1600, 800));
        let mut x = 7u32;
        let noise = RgbImage::from_fn(1600, 1600, |_, _| {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            Rgb([(x >> 24) as u8, (x >> 16) as u8, (x >> 8) as u8])
        });
        let p = encode(&DynamicImage::ImageRgb8(noise)).unwrap();
        assert!(p.media_type == "image/jpeg" && p.data.len() < 5 * 1024 * 1024, "{}", p.data.len());
    }
}
