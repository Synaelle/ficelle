// SPDX-License-Identifier: AGPL-3.0-or-later

//! Pictures made smaller as they are attached, when the server's rules for
//! the account ask for it, and the small preview other devices show before
//! the whole picture is there.

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, metadata::Orientation};

/// The longest side of a preview.
const SMALL: u32 = 320;
/// Below this a picture is its own preview.
const SMALL_WORTH: usize = 48 * 1024;
/// How well a preview is kept, of 100.
const SMALL_QUALITY: u8 = 70;

/// A picture as it is stored.
pub(super) struct Smaller {
    pub bytes: Vec<u8>,
    pub ending: &'static str,
    pub mime: &'static str,
}

/// Whether a file is a picture that can be drawn again: not one that moves,
/// or that has no pixels.
pub(super) fn redrawable(mime: &str) -> bool {
    [
        "image/png",
        "image/jpeg",
        "image/webp",
        "image/bmp",
        "image/tiff",
    ]
    .contains(&mime)
}

fn read(bytes: &[u8]) -> Option<DynamicImage> {
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format();
    let mut decoder = reader.ok()?.into_decoder().ok()?;
    let turned = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(turned);
    Some(picture)
}

/// The picture at most `most` wide and high. One you can see through stays a
/// PNG, which JPEG cannot be.
fn drawn(picture: &DynamicImage, most: u32, quality: u8) -> Option<Smaller> {
    let picture = if picture.width().max(picture.height()) > most {
        picture.resize(most, most, FilterType::Triangle)
    } else {
        picture.clone()
    };
    let mut bytes = Vec::new();
    let clear = picture.color().has_alpha() && picture.to_rgba8().pixels().any(|p| p[3] < 255);
    if clear {
        let mut out = Cursor::new(&mut bytes);
        picture.write_to(&mut out, ImageFormat::Png).ok()?;
        return Some(Smaller {
            bytes,
            ending: "png",
            mime: "image/png",
        });
    }
    let encoder = JpegEncoder::new_with_quality(&mut bytes, quality.clamp(1, 100));
    picture.to_rgb8().write_with_encoder(encoder).ok()?;
    Some(Smaller {
        bytes,
        ending: "jpg",
        mime: "image/jpeg",
    })
}

/// `bytes` made to fit in `most` pixels, `None` when it does already, cannot
/// be read, or would not get smaller.
pub(super) fn shrunk(bytes: &[u8], most: u32, quality: u8) -> Option<Smaller> {
    let picture = read(bytes)?;
    if picture.width().max(picture.height()) <= most {
        return None;
    }
    drawn(&picture, most, quality).filter(|own| own.bytes.len() < bytes.len())
}

/// The small preview of a picture, `None` when it is small already.
pub(super) fn preview(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() <= SMALL_WORTH {
        return None;
    }
    let small = drawn(&read(bytes)?, SMALL, SMALL_QUALITY)?;
    (small.bytes.len() < bytes.len()).then_some(small.bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture with something to keep in every pixel.
    fn picture(wide: u32, high: u32, clear: bool) -> Vec<u8> {
        let image = image::RgbaImage::from_fn(wide, high, |x, y| {
            let own = |by: u32| u8::try_from((x * by + y * 7) % 251).unwrap_or(0);
            image::Rgba([own(3), own(5), own(11), if clear { own(13) } else { 255 }])
        });
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn a_large_picture_fits_and_a_small_one_stays() {
        let small = shrunk(&picture(900, 300, false), 300, 80).unwrap();
        assert_eq!(small.mime, "image/jpeg");
        let size = read(&small.bytes).unwrap();
        assert_eq!((size.width(), size.height()), (300, 100));
        assert!(shrunk(&picture(200, 100, false), 300, 80).is_none());
        assert!(shrunk(b"not a picture", 300, 80).is_none());
        let clear = shrunk(&picture(900, 300, true), 300, 80).unwrap();
        assert_eq!((clear.mime, clear.ending), ("image/png", "png"));
    }

    #[test]
    fn a_picture_gets_a_preview_when_that_is_worth_it() {
        let own = preview(&picture(1200, 600, false)).unwrap();
        assert_eq!(read(&own).unwrap().width(), SMALL);
        assert!(preview(&picture(20, 20, false)).is_none());
    }
}
