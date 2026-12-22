//! What an image file is (by its bytes, never its name), and the same picture without its metadata
//! (EXIF with the place and camera, XMP, comments, text chunks, anything after the picture). The
//! picture itself isn't encoded again, so nothing is lost. A file that isn't well formed is
//! refused: what can't be read can't be cleaned.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Png,
    Jpeg,
    Gif,
    Webp,
}

impl Format {
    pub fn of(b: &[u8]) -> Option<Format> {
        if b.starts_with(PNG) {
            Some(Format::Png)
        } else if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(Format::Jpeg)
        } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
            Some(Format::Gif)
        } else if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
            Some(Format::Webp)
        } else {
            None
        }
    }

    pub fn ext(self) -> &'static str {
        match self {
            Format::Png => "png",
            Format::Jpeg => "jpg",
            Format::Gif => "gif",
            Format::Webp => "webp",
        }
    }

    pub fn media_type(self) -> &'static str {
        match self {
            Format::Png => "image/png",
            Format::Jpeg => "image/jpeg",
            Format::Gif => "image/gif",
            Format::Webp => "image/webp",
        }
    }
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

/// `b` without its metadata, and what it is.
pub fn clean(b: &[u8]) -> Result<(Format, Vec<u8>), String> {
    let format = Format::of(b).ok_or("It isn't a PNG, JPEG, GIF or WebP image.")?;
    let out = match format {
        Format::Png => png(b),
        Format::Jpeg => jpeg(b),
        Format::Gif => gif(b),
        Format::Webp => webp(b),
    };
    out.map(|o| (format, o)).ok_or_else(|| "The image file is damaged, so its metadata can't be removed.".into())
}

fn png(b: &[u8]) -> Option<Vec<u8>> {
    /// The chunks that say how the picture looks (animation included).
    const KEEP: &[&[u8; 4]] = &[
        b"IHDR", b"PLTE", b"IDAT", b"IEND", b"tRNS", b"gAMA", b"cHRM", b"sRGB", b"iCCP", b"cICP", b"sBIT", b"bKGD", b"pHYs", b"acTL", b"fcTL", b"fdAT",
    ];
    let mut out = PNG.to_vec();
    let mut at = PNG.len();
    loop {
        let len = u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize;
        let kind: &[u8; 4] = b.get(at + 4..at + 8)?.try_into().ok()?;
        let end = at.checked_add(12)?.checked_add(len)?;
        let chunk = b.get(at..end)?;
        if KEEP.contains(&kind) {
            out.extend_from_slice(chunk);
        }
        if kind == b"IEND" {
            return Some(out);
        }
        at = end;
    }
}

fn jpeg(b: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![0xFF, 0xD8];
    let mut at = 2;
    loop {
        if *b.get(at)? != 0xFF {
            return None;
        }
        // (any number of FF may come before a marker)
        while *b.get(at + 1)? == 0xFF {
            at += 1;
        }
        let marker = b[at + 1];
        if marker == 0xD9 {
            out.extend_from_slice(&[0xFF, 0xD9]);
            return Some(out);
        }
        let len = u16::from_be_bytes(b.get(at + 2..at + 4)?.try_into().ok()?) as usize;
        let end = at + 2 + len;
        let segment = b.get(at..end).filter(|_| len >= 2)?;
        let data = &segment[4..];
        match marker {
            // how it's turned is part of how it looks: kept alone, without the rest of the EXIF
            0xE1 => {
                if let Some(turn) = orientation(data) {
                    out.extend_from_slice(&turned(turn));
                }
            }
            // colours: the ICC profile and Adobe's transform
            0xE2 if data.starts_with(b"ICC_PROFILE\0") => out.extend_from_slice(segment),
            0xE0 if data.starts_with(b"JFIF\0") => {
                // without its thumbnail
                let head = data.get(..12)?;
                out.extend_from_slice(&[0xFF, 0xE0, 0, 16]);
                out.extend_from_slice(head);
                out.extend_from_slice(&[0, 0]);
            }
            0xEE if data.starts_with(b"Adobe") => out.extend_from_slice(segment),
            0xE0..=0xEF | 0xFE => {}
            _ => out.extend_from_slice(segment),
        }
        at = end;
        // the picture's data runs to the next marker that isn't a restart or an escaped FF
        if marker == 0xDA {
            let from = at;
            while !(*b.get(at)? == 0xFF && !matches!(*b.get(at + 1)?, 0x00 | 0xD0..=0xD7)) {
                at += 1;
            }
            out.extend_from_slice(&b[from..at]);
        }
    }
}

/// How an EXIF segment says the picture is turned (2 to 8; None: not turned).
fn orientation(exif: &[u8]) -> Option<u16> {
    let t = exif.strip_prefix(b"Exif\0\0")?;
    let le = match t.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let u16_at = |i: usize| t.get(i..i.checked_add(2)?).map(|s| if le { u16::from_le_bytes([s[0], s[1]]) } else { u16::from_be_bytes([s[0], s[1]]) });
    let first = t.get(4..8)?;
    let first = if le { u32::from_le_bytes(first.try_into().ok()?) } else { u32::from_be_bytes(first.try_into().ok()?) } as usize;
    let count = u16_at(first)? as usize;
    (0..count).map(|i| first + 2 + i * 12).find(|e| u16_at(*e) == Some(0x0112)).and_then(|e| u16_at(e + 8)).filter(|v| (2..=8).contains(v))
}

/// An EXIF segment that holds only how the picture is turned.
fn turned(turn: u16) -> Vec<u8> {
    let mut s = vec![0xFF, 0xE1, 0, 34];
    s.extend_from_slice(b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01");
    s.extend_from_slice(&turn.to_be_bytes());
    s.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
    s
}

fn gif(b: &[u8]) -> Option<Vec<u8>> {
    let table = |flags: u8| if flags & 0x80 != 0 { 3usize << ((flags & 7) + 1) } else { 0 };
    // the blocks from `at` up to and with the empty one
    let blocks = |mut at: usize| -> Option<usize> {
        loop {
            let n = *b.get(at)? as usize;
            at += 1 + n;
            if n == 0 {
                return Some(at);
            }
        }
    };
    let mut at = 13 + table(*b.get(10)?);
    let mut out = b.get(..at)?.to_vec();
    loop {
        let end = match *b.get(at)? {
            0x3B => {
                out.push(0x3B);
                return Some(out);
            }
            0x2C => blocks(at + 10 + table(*b.get(at + 9)?) + 1)?,
            0x21 => {
                let end = blocks(at + 2)?;
                let keep = match b[at + 1] {
                    0xF9 => true,
                    0xFF => matches!(b.get(at + 3..at + 14), Some(b"NETSCAPE2.0" | b"ANIMEXTS1.0")),
                    _ => false,
                };
                if !keep {
                    at = end;
                    continue;
                }
                end
            }
            _ => return None,
        };
        out.extend_from_slice(b.get(at..end)?);
        at = end;
    }
}

fn webp(b: &[u8]) -> Option<Vec<u8>> {
    let size = u32::from_le_bytes(b.get(4..8)?.try_into().ok()?) as usize;
    let b = b.get(..size.checked_add(8)?)?;
    let mut out = b[..12].to_vec();
    let mut at = 12;
    while at < b.len() {
        let kind: &[u8; 4] = b.get(at..at + 4)?.try_into().ok()?;
        let len = u32::from_le_bytes(b.get(at + 4..at + 8)?.try_into().ok()?) as usize;
        let data = b.get(at + 8..at.checked_add(8)?.checked_add(len)?)?;
        if matches!(kind, b"VP8 " | b"VP8L" | b"VP8X" | b"ALPH" | b"ANIM" | b"ANMF" | b"ICCP") {
            let start = out.len();
            out.extend_from_slice(&b[at..at + 8]);
            out.extend_from_slice(data);
            if len % 2 == 1 {
                out.push(0);
            }
            // its header says which chunks follow: no EXIF (8) and no XMP (4) any more
            if kind == b"VP8X" {
                *out.get_mut(start + 8)? &= !0b1100;
            }
        }
        at += 8 + len + len % 2;
    }
    let total = u32::try_from(out.len() - 8).ok()?;
    out[4..8].copy_from_slice(&total.to_le_bytes());
    Some(out).filter(|o| o.len() > 12)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        // (nothing here reads the checksum)
        [&(data.len() as u32).to_be_bytes()[..], kind, data, &[0; 4]].concat()
    }

    /// A PNG with a comment that gives something away.
    pub fn a_png(secret: &str) -> Vec<u8> {
        [PNG, &chunk(b"IHDR", &[0; 13]), &chunk(b"tEXt", secret.as_bytes()), &chunk(b"IDAT", b"pixels"), &chunk(b"IEND", b""), secret.as_bytes()].concat()
    }

    fn has(b: &[u8], what: &[u8]) -> bool {
        b.windows(what.len()).any(|w| w == what)
    }

    #[test]
    fn png_loses_text_and_what_follows_it() {
        let (f, out) = clean(&a_png("HOME")).unwrap();
        assert_eq!((f, f.ext(), f.media_type()), (Format::Png, "png", "image/png"));
        assert!(!has(&out, b"HOME") && !has(&out, b"tEXt") && has(&out, b"IHDR") && has(&out, b"pixels") && out.ends_with(&chunk(b"IEND", b"")));
        assert_eq!(clean(&out).unwrap().1, out, "cleaning twice changes nothing");
    }

    #[test]
    fn jpeg_keeps_the_picture_and_how_it_is_turned() {
        let seg = |m: u8, d: &[u8]| [&[0xFF, m][..], &(d.len() as u16 + 2).to_be_bytes(), d].concat();
        let exif = [&b"Exif\0\0II*\0\x08\0\0\0\x02\0"[..], &[0x0F, 1, 2, 0, 4, 0, 0, 0], b"ACME", &[0x12, 1, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0], &[0; 4], b"GPS-HOME"].concat();
        let scan = b"\x01\x02\xFF\x00\x03\xFF\xD0\x04";
        let file = [&[0xFF, 0xD8][..], &seg(0xE0, b"JFIF\0\x01\x01\0\0\x01\0\x01\x01\x01THM"), &seg(0xE1, &exif), &seg(0xE1, b"http://ns.adobe.com/xap/1.0/\0HOME"), &seg(0xE2, b"ICC_PROFILE\0colours"), &seg(0xFE, b"HOME"), &seg(0xDB, b"table"), &seg(0xDA, b"scan"), scan, &[0xFF, 0xD9], b"HOME"].concat();
        let (f, out) = clean(&file).unwrap();
        assert_eq!(f, Format::Jpeg);
        assert!(!has(&out, b"HOME") && !has(&out, b"ACME") && !has(&out, b"THM"));
        assert!(has(&out, b"ICC_PROFILE\0colours") && has(&out, b"table") && has(&out, scan) && out.ends_with(&[0xFF, 0xD9]));
        let at = out.windows(2).position(|w| w == [0xFF, 0xE1]).unwrap();
        let len = u16::from_be_bytes([out[at + 2], out[at + 3]]) as usize;
        assert_eq!(orientation(&out[at + 4..at + 2 + len]), Some(6), "still turned the same way");
        assert_eq!(clean(&out).unwrap().1, out);
    }

    #[test]
    fn gif_and_webp() {
        let image = [&[0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0][..], &[2, 2, b'p', b'x', 0]].concat();
        let file = [&b"GIF89a\x01\0\x01\0\x80\0\0rgbrgb"[..], &[0x21, 0xFE, 4], b"HOME", &[0], &[0x21, 0xFF, 11], b"NETSCAPE2.0", &[3, 1, 0, 0, 0], &[0x21, 0xFF, 11], b"XMP DataXMP", &[4], b"HOME", &[0], &[0x21, 0xF9, 4, 0, 1, 0, 0, 0], &image, b";HOME"].concat();
        let (f, out) = clean(&file).unwrap();
        assert!(f == Format::Gif && !has(&out, b"HOME") && has(&out, b"NETSCAPE2.0") && has(&out, &image) && out.ends_with(b";"));

        let part = |k: &[u8; 4], d: &[u8]| [&k[..], &(d.len() as u32).to_le_bytes(), d, &vec![0; d.len() % 2]].concat();
        let body = [part(b"VP8X", &[0b0010_1100, 0, 0, 0, 0, 0, 0, 0, 0, 0]), part(b"VP8L", b"pix"), part(b"EXIF", b"HOME"), part(b"XMP ", b"HOME!")].concat();
        let file = [&b"RIFF"[..], &(body.len() as u32 + 4).to_le_bytes(), b"WEBP", &body, b"HOME"].concat();
        let (f, out) = clean(&file).unwrap();
        assert!(f == Format::Webp && !has(&out, b"HOME") && has(&out, b"pix"));
        assert_eq!(out[20], 0b0010_0000, "the header names no metadata");
        assert_eq!(u32::from_le_bytes(out[4..8].try_into().unwrap()) as usize, out.len() - 8);
    }

    #[test]
    fn what_is_not_a_whole_image_is_refused() {
        assert!(clean(b"<svg xmlns='http://www.w3.org/2000/svg'/>").is_err() && clean(b"").is_err() && clean(b"-----BEGIN PRIVATE KEY-----").is_err());
        for whole in [a_png("x"), b"GIF89a\x01\0\x01\0\0\0\0;".to_vec()] {
            let (_, whole) = clean(&whole).unwrap();
            for n in 0..whole.len() {
                assert!(clean(&whole[..n]).is_err(), "cut at {n}");
            }
        }
        for junk in [&b"\xFF\xD8\xFF"[..], b"\xFF\xD8\xFF\xE1\0\0", b"\xFF\xD8\xFF\xDA\0\x02ab", b"RIFF\xFF\xFF\xFF\xFFWEBPVP8X", b"\x89PNG\r\n\x1a\n\xFF\xFF\xFF\xFFIDAT"] {
            assert!(clean(junk).is_err());
        }
    }
}
