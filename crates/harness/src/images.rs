//! Images from tools (MCP servers and DevCat's own), made fit to send to a model: only the types
//! providers take, not too big, and no longer than [`MAX_SIDE`] on the long side. An image is data
//! from a tool, and the limits keep a server from flooding the conversation with it.
use crate::message::Block;
use crate::tools::ToolOutput;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use image::{DynamicImage, ImageFormat, ImageReader};
use std::io::Cursor;

/// The most one image may weigh (the file's bytes, not its base64).
pub const MAX_BYTES: usize = 5 * 1024 * 1024;
/// The longest side sent: a larger image is scaled down (providers refuse or shrink it).
pub const MAX_SIDE: u32 = 2000;
/// The most images one tool call may bring.
pub const MAX_PER_CALL: usize = 8;
/// The most pixels an image is decoded to: a small file can declare a huge picture.
const MAX_PIXELS: u64 = 64_000_000;

/// The images of one tool call, as they come in: at most [`MAX_PER_CALL`] are kept, and each call
/// to [`Images::add`] gives the line that stands for the image in the result's text.
#[derive(Default)]
pub struct Images(pub Vec<Block>);

impl Images {
    /// Take an image (`data` is base64, `declared` the type the tool said): `[image 1280×800 png]`,
    /// or why it was left out.
    pub fn add(&mut self, declared: &str, data: &str) -> String {
        if self.0.len() >= MAX_PER_CALL {
            return format!("[image left out: at most {MAX_PER_CALL} images per tool call]");
        }
        match fit(declared, data) {
            Ok((block, note)) => {
                self.0.push(block);
                note
            }
            Err(why) => format!("[image left out: {why}]"),
        }
    }
}

/// A tool's output with its images within the same limits, for where it leaves DevCat (`devcat
/// mcp`, the app bridge): the text says which were left out.
pub fn limit(mut out: ToolOutput) -> ToolOutput {
    let mut kept = Images::default();
    for block in std::mem::take(&mut out.images) {
        let Block::Image { media_type, data } = block else { continue };
        let before = kept.0.len();
        let note = kept.add(&media_type, &data);
        if kept.0.len() == before {
            out.content.push('\n');
            out.content.push_str(&note);
        }
    }
    out.images = kept.0;
    out
}

fn name(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpeg",
        ImageFormat::Gif => "gif",
        _ => "webp",
    }
}

fn mb(bytes: usize) -> String {
    format!("{:.1} MB", bytes as f64 / 1_048_576.0)
}

/// The image to send and the line that says what it is, or why it can't be sent. The type is
/// read from the bytes (providers refuse an image whose declared type is wrong).
fn fit(declared: &str, data: &str) -> Result<(Block, String), String> {
    let data: String = data.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    // (checked before decoding: a huge one isn't even unpacked)
    let weight = data.trim_end_matches('=').len() / 4 * 3;
    if weight > MAX_BYTES {
        return Err(format!("{} is over the {} MB limit", mb(weight), MAX_BYTES / 1_048_576));
    }
    let bytes = STANDARD.decode(&data).map_err(|_| "its data isn't base64".to_string())?;
    if bytes.len() > MAX_BYTES {
        return Err(format!("{} is over the {} MB limit", mb(bytes.len()), MAX_BYTES / 1_048_576));
    }
    let format = image::guess_format(&bytes).ok().filter(|f| matches!(f, ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP)).ok_or_else(|| {
        let said: String = declared.chars().filter(|c| !c.is_control()).take(40).collect();
        format!("{} isn't png, jpeg, gif or webp", if said.is_empty() { "it" } else { &said })
    })?;
    let broken = |_| format!("it isn't a readable {}", name(format));
    let (width, height) = ImageReader::with_format(Cursor::new(&bytes), format).into_dimensions().map_err(broken)?;
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(format!("{width}×{height} is too large a picture"));
    }
    // decoded even when it goes as it is: a cut-off file would make every later request fail
    let decoded = ImageReader::with_format(Cursor::new(&bytes), format).decode().map_err(broken)?;
    let media_type = |f: ImageFormat| format!("image/{}", name(f));
    if width.max(height) <= MAX_SIDE {
        return Ok((Block::Image { media_type: media_type(format), data }, format!("[image {width}×{height} {}]", name(format))));
    }
    let small = decoded.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Triangle);
    let jpeg = |i: &DynamicImage| encode(&DynamicImage::ImageRgb8(i.to_rgb8()), ImageFormat::Jpeg);
    let (mut sent, mut out) = if format == ImageFormat::Jpeg { (ImageFormat::Jpeg, jpeg(&small)?) } else { (ImageFormat::Png, encode(&small, ImageFormat::Png)?) };
    if out.len() > MAX_BYTES {
        (sent, out) = (ImageFormat::Jpeg, jpeg(&small)?);
    }
    if out.len() > MAX_BYTES {
        return Err(format!("it stays over the {} MB limit scaled down", MAX_BYTES / 1_048_576));
    }
    let note = format!("[image {}×{} {}, scaled down from {width}×{height}]", small.width(), small.height(), name(sent));
    Ok((Block::Image { media_type: media_type(sent), data: STANDARD.encode(out) }, note))
}

fn encode(image: &DynamicImage, format: ImageFormat) -> Result<Vec<u8>, String> {
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, format).map_err(|e| format!("it couldn't be scaled down ({e})"))?;
    Ok(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(width: u32, height: u32, format: ImageFormat) -> String {
        let image = DynamicImage::ImageRgb8(image::RgbImage::from_pixel(width, height, image::Rgb([20, 120, 200])));
        STANDARD.encode(encode(&image, format).unwrap())
    }

    fn size_of(block: &Block) -> (String, u32, u32) {
        let Block::Image { media_type, data } = block else { panic!("{block:?}") };
        let bytes = STANDARD.decode(data).unwrap();
        let (w, h) = ImageReader::new(Cursor::new(bytes)).with_guessed_format().unwrap().into_dimensions().unwrap();
        (media_type.clone(), w, h)
    }

    #[test]
    fn an_image_in_the_limits_goes_as_it_is() {
        let mut images = Images::default();
        for (format, kind) in [(ImageFormat::Png, "png"), (ImageFormat::Jpeg, "jpeg"), (ImageFormat::Gif, "gif"), (ImageFormat::WebP, "webp")] {
            let data = picture(40, 20, format);
            // the bytes say what it is, whatever the tool declared
            assert_eq!(images.add("image/png", &data), format!("[image 40×20 {kind}]"));
            assert_eq!(images.0.last(), Some(&Block::Image { media_type: format!("image/{kind}"), data }));
        }
    }

    #[test]
    fn a_long_image_is_scaled_down_to_the_longest_side() {
        let mut images = Images::default();
        assert_eq!(images.add("image/png", &picture(2880, 1800, ImageFormat::Png)), "[image 2000×1250 png, scaled down from 2880×1800]");
        assert_eq!(size_of(&images.0[0]), ("image/png".into(), 2000, 1250));
        assert_eq!(images.add("image/jpeg", &picture(100, 4000, ImageFormat::Jpeg)), "[image 50×2000 jpeg, scaled down from 100×4000]");
        assert_eq!(size_of(&images.0[1]), ("image/jpeg".into(), 50, 2000));
    }

    #[test]
    fn what_cannot_be_sent_is_left_out_with_why() {
        let mut images = Images::default();
        let big = STANDARD.encode(vec![0u8; MAX_BYTES + 300_000]);
        assert_eq!(images.add("image/png", &big), "[image left out: 5.3 MB is over the 5 MB limit]");
        let svg = STANDARD.encode("<svg xmlns=\"http://www.w3.org/2000/svg\"/>");
        assert_eq!(images.add("image/svg+xml", &svg), "[image left out: image/svg+xml isn't png, jpeg, gif or webp]");
        assert_eq!(images.add("image/png", "not base64 !!"), "[image left out: its data isn't base64]");
        // a file cut off after its header
        let whole = STANDARD.decode(picture(64, 64, ImageFormat::Png)).unwrap();
        assert_eq!(images.add("image/png", &STANDARD.encode(&whole[..40])), "[image left out: it isn't a readable png]");
        assert!(images.0.is_empty());
    }

    #[test]
    fn a_tools_output_keeps_its_text_and_says_what_was_left_out() {
        let ok = ToolOutput::image("shot", "image/png", picture(8, 8, ImageFormat::Png));
        assert_eq!(limit(ok.clone()), ok);
        let out = limit(ToolOutput::image("shot", "image/svg+xml", STANDARD.encode("<svg/>")));
        assert_eq!((out.content.as_str(), out.images.len()), ("shot\n[image left out: image/svg+xml isn't png, jpeg, gif or webp]", 0));
    }

    #[test]
    fn one_call_brings_at_most_a_few_images() {
        let mut images = Images::default();
        let data = picture(4, 4, ImageFormat::Png);
        for _ in 0..MAX_PER_CALL {
            images.add("image/png", &data);
        }
        assert_eq!(images.add("image/png", &data), "[image left out: at most 8 images per tool call]");
        assert_eq!(images.0.len(), MAX_PER_CALL);
    }
}
