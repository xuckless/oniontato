//! What a picture looks like to others before they fetch it, and the smaller copy sent when the org caps quality.

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngDecoder;
use image::codecs::webp::WebPDecoder;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};

/// The files that are looked into, by content type.
pub(crate) const PICTURES: [&str; 4] = ["image/jpeg", "image/png", "image/webp", "image/gif"];
/// The most a thumbnail may be, as `content.proto` says.
pub(crate) const THUMBNAIL_MAX: usize = 16 * 1024;
/// Longest edge and JPEG quality, tried in order until the thumbnail is small enough.
const THUMBNAILS: [(u32, u8); 5] = [(320, 75), (240, 65), (160, 55), (96, 45), (48, 35)];
/// `files.media_quality`: the longest edge and JPEG quality of each cap. "original" has none.
const CAPS: [(&str, u32, u8); 2] = [("high", 2560, 85), ("low", 1280, 70)];

#[derive(Default)]
pub(crate) struct Picture {
    pub width: u32,
    pub height: u32,
    pub thumbnail: Vec<u8>,
    /// A smaller copy to send instead, with its content type and extension.
    pub smaller: Option<(Vec<u8>, &'static str, &'static str)>,
}

fn jpeg(image: &DynamicImage, quality: u8) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    image
        .to_rgb8()
        .write_with_encoder(JpegEncoder::new_with_quality(&mut bytes, quality))
        .ok()?;
    Some(bytes)
}

/// The picture as it is meant to be seen. None for what can't be decoded, or is too large to.
fn decode(bytes: &[u8]) -> Option<DynamicImage> {
    let mut decoder = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()?;
    let orientation = decoder.orientation().ok()?;
    // The default limits of the reader bound the memory a hostile header can ask for.
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    Some(image)
}

/// Whether the picture may be an animation: one that moves is never encoded anew, or it would stand still.
fn moving(bytes: &[u8]) -> bool {
    let file = Cursor::new(bytes);
    match image::guess_format(bytes) {
        Ok(ImageFormat::Gif) => true,
        Ok(ImageFormat::Png) => PngDecoder::new(file)
            .and_then(|png| png.is_apng())
            .unwrap_or(true),
        Ok(ImageFormat::WebP) => WebPDecoder::new(file).map_or(true, |webp| webp.has_animation()),
        _ => false,
    }
}

/// `room` is the most the thumbnail may take in its message. A file that is no readable picture has nothing to show.
pub(crate) fn picture(bytes: &[u8], quality: &str, room: usize) -> Picture {
    let Some(image) = decode(bytes) else {
        return Picture::default();
    };
    let smaller = CAPS
        .iter()
        .find(|(name, ..)| *name == quality)
        .filter(|_| !moving(bytes))
        .and_then(|&(_, edge, quality)| {
            let fits = image.width().max(image.height()) <= edge;
            let resized = match fits {
                true => image.clone(),
                false => image.resize(edge, edge, image::imageops::FilterType::Triangle),
            };
            // JPEG has no transparency.
            let (data, mime, extension) = match resized.color().has_alpha() {
                true => {
                    let mut png = Cursor::new(Vec::new());
                    resized.write_to(&mut png, ImageFormat::Png).ok()?;
                    (png.into_inner(), "image/png", "png")
                }
                false => (jpeg(&resized, quality)?, "image/jpeg", "jpg"),
            };
            // A copy that saves nothing is not worth what it loses.
            (!fits || data.len() < bytes.len()).then_some((data, mime, extension, resized))
        });
    let (width, height) = smaller
        .as_ref()
        .map_or((image.width(), image.height()), |(.., resized)| {
            (resized.width(), resized.height())
        });
    let thumbnail = THUMBNAILS
        .iter()
        .find_map(|&(edge, quality)| {
            jpeg(&image.thumbnail(edge, edge), quality)
                .filter(|data| data.len() <= room.min(THUMBNAIL_MAX))
        })
        .unwrap_or_default();
    Picture {
        width,
        height,
        thumbnail,
        smaller: smaller.map(|(data, mime, extension, _)| (data, mime, extension)),
    }
}

#[cfg(test)]
mod tests {
    use image::{Rgb, RgbImage, Rgba, RgbaImage};

    use super::*;

    fn encoded(image: DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    /// Noise, which compresses badly.
    fn noise(width: u32, height: u32) -> DynamicImage {
        RgbImage::from_fn(width, height, |x, y| {
            let n = x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503).rotate_left(13);
            Rgb(n.wrapping_mul(2_246_822_519).to_be_bytes()[..3]
                .try_into()
                .unwrap())
        })
        .into()
    }

    #[test]
    fn dimensions_thumbnail_and_quality_caps() {
        let clear = RgbaImage::from_pixel(3000, 100, Rgba([1, 2, 3, 0])).into();
        let big = encoded(noise(3000, 1500), ImageFormat::Jpeg);
        let small = encoded(noise(100, 50), ImageFormat::Jpeg);
        let clear = encoded(clear, ImageFormat::Png);
        // Name, file, quality, size shown, content type of the smaller copy.
        for (name, file, quality, size, smaller) in [
            ("as it is", &big, "original", (3000, 1500), None),
            ("high", &big, "high", (2560, 1280), Some("image/jpeg")),
            ("low", &big, "low", (1280, 640), Some("image/jpeg")),
            ("already small", &small, "high", (100, 50), None),
            (
                "transparency is kept",
                &clear,
                "low",
                (1280, 43),
                Some("image/png"),
            ),
        ] {
            let found = picture(file, quality, THUMBNAIL_MAX);
            assert_eq!((found.width, found.height), size, "{name}");
            assert_eq!(found.smaller.map(|s| s.1), smaller, "{name}");
            assert!(
                (1..=THUMBNAIL_MAX).contains(&found.thumbnail.len()),
                "{name}"
            );
            assert_eq!(
                image::guess_format(&found.thumbnail).unwrap(),
                ImageFormat::Jpeg
            );
        }
        // Less room in the message makes a smaller thumbnail, or none.
        assert!(picture(&big, "original", 2000).thumbnail.len() <= 2000);
        assert!(picture(&big, "original", 10).thumbnail.is_empty());
    }

    fn riff(kind: &[u8], data: &[u8]) -> Vec<u8> {
        let len = (data.len() as u32).to_le_bytes();
        [kind, &len, data, &vec![0; data.len() % 2]].concat()
    }

    /// Two frames of a still WebP, put together as an animation.
    fn animated_webp() -> Vec<u8> {
        let still = encoded(noise(2000, 16), ImageFormat::WebP);
        let size = [&1999u32.to_le_bytes()[..3], &15u32.to_le_bytes()[..3]].concat();
        let frame = [&[0; 6][..], &size, &[100, 0, 0, 0], &still[12..]].concat();
        let body = [
            b"WEBP".to_vec(),
            riff(b"VP8X", &[&[2, 0, 0, 0][..], &size].concat()),
            riff(b"ANIM", &[0; 6]),
            riff(b"ANMF", &frame),
            riff(b"ANMF", &frame),
        ]
        .concat();
        riff(b"RIFF", &body)
    }

    /// A PNG that announces two frames.
    fn animated_png() -> Vec<u8> {
        let still = encoded(noise(2000, 16), ImageFormat::Png);
        let chunk = [b"acTL".as_slice(), &2u32.to_be_bytes(), &[0; 4]].concat();
        let crc = !chunk.iter().fold(u32::MAX, |crc, byte| {
            (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
                (crc >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(crc & 1))
            })
        });
        // After the signature and the header chunk.
        [
            &still[..33],
            &8u32.to_be_bytes(),
            &chunk,
            &crc.to_be_bytes(),
            &still[33..],
        ]
        .concat()
    }

    #[test]
    fn a_cap_never_makes_an_animation_stand_still() {
        for (name, file) in [
            ("gif", encoded(noise(2000, 16), ImageFormat::Gif)),
            ("webp", animated_webp()),
            ("png", animated_png()),
        ] {
            let found = picture(&file, "low", THUMBNAIL_MAX);
            assert_eq!((found.width, found.height), (2000, 16), "{name}");
            assert!(found.smaller.is_none(), "{name}");
            assert!(!found.thumbnail.is_empty(), "{name}");
        }
        for format in [ImageFormat::WebP, ImageFormat::Png] {
            let still = encoded(noise(2000, 16), format);
            assert!(
                picture(&still, "low", THUMBNAIL_MAX).smaller.is_some(),
                "a still {format:?} is shrunk"
            );
        }
    }

    #[test]
    fn what_is_no_picture_has_nothing_to_show() {
        let cut = &encoded(noise(64, 64), ImageFormat::Png)[..100];
        for file in [&b""[..], b"not a picture", b"\xff\xd8\xff", cut] {
            let found = picture(file, "low", THUMBNAIL_MAX);
            assert_eq!((found.width, found.height), (0, 0));
            assert!(found.thumbnail.is_empty() && found.smaller.is_none());
        }
    }
}
