//! Removes where a picture or video was taken, without touching the picture itself: every change keeps the length of
//! the file, so it can be laid over the file's bytes as they are sent.
//!
//! JPEG (with the pictures and videos some cameras append to it), PNG, WebP, HEIC and MP4 or MOV. Read as far as the
//! metadata written into the file; a track of positions recorded alongside a video is not looked for.

use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom};

/// New bytes for the file, at an offset.
pub(crate) type Patch = (u64, Vec<u8>);

const EXIF: &[u8] = b"Exif\0\0";
/// Bytes of one value of each TIFF field type.
const TIFF_SIZES: [usize; 13] = [0, 1, 1, 2, 4, 8, 1, 1, 2, 4, 8, 4, 8];
/// The `uuid` box that holds XMP.
const XMP_UUID: [u8; 16] = [
    0xbe, 0x7a, 0xcf, 0xcb, 0x97, 0xa9, 0x42, 0xe8, 0x9c, 0x71, 0x99, 0x94, 0x91, 0xe3, 0xaf, 0xac,
];
/// Pictures are read whole to be looked through; larger ones are not pictures from a camera.
const MOST_PICTURE: u64 = 512 * 1024 * 1024;
/// The most of one metadata box that is read.
const MOST_BOX: u64 = 16 * 1024 * 1024;
/// Cameras put a few pictures and a video behind a picture. A file with more places that look like one is made to
/// waste time.
const MOST_APPENDED: usize = 64;
/// The boxes that hold boxes with metadata, by how deep they sit.
const CONTAINERS: [&[u8; 4]; 2] = [b"moov", b"trak"];

#[derive(Clone, Copy)]
enum Format {
    Jpeg,
    Png,
    Webp,
    /// MP4, MOV and HEIC.
    Boxes,
}

/// The first bytes, where they are, and what they make the file.
const FORMATS: [(&[u8], usize, Format); 8] = [
    (b"\xff\xd8\xff", 0, Format::Jpeg),
    (b"\x89PNG\r\n\x1a\n", 0, Format::Png),
    (b"WEBP", 8, Format::Webp),
    (b"ftyp", 4, Format::Boxes),
    (b"moov", 4, Format::Boxes),
    (b"mdat", 4, Format::Boxes),
    (b"wide", 4, Format::Boxes),
    (b"free", 4, Format::Boxes),
];

fn damaged() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "a damaged file")
}

/// What to overwrite in the file to remove its location; nothing for formats that aren't listed above. An error means
/// the file is of a listed format but too damaged to be sure.
pub(crate) fn patches(source: &mut (impl Read + Seek)) -> io::Result<Vec<Patch>> {
    let len = source.seek(SeekFrom::End(0))?;
    let mut head = Vec::new();
    source.seek(SeekFrom::Start(0))?;
    source.take(12).read_to_end(&mut head)?;
    let format = FORMATS
        .iter()
        .find(|(mark, at, _)| head.get(*at..at + mark.len()) == Some(*mark));
    let mut patches = Vec::new();
    let picture: fn(&[u8], &mut Vec<Patch>) -> io::Result<()> = match format {
        None => return Ok(patches),
        Some((.., Format::Boxes)) => {
            boxes(source, 0, len, 0, &mut patches)?;
            return Ok(patches);
        }
        Some((.., Format::Jpeg)) => jpeg_and_after,
        Some((.., Format::Png)) => png,
        Some((.., Format::Webp)) => webp,
    };
    if len > MOST_PICTURE {
        return Err(damaged());
    }
    let mut all = Vec::new();
    source.seek(SeekFrom::Start(0))?;
    source.read_to_end(&mut all)?;
    picture(&all, &mut patches)?;
    Ok(patches)
}

/// Lays the patches over `chunk`, which starts at `offset` in the file.
pub(crate) fn apply(patches: &[Patch], offset: u64, chunk: &mut [u8]) {
    for (at, bytes) in patches {
        let skip = offset.saturating_sub(*at).min(bytes.len() as u64) as usize;
        let into = at.saturating_sub(offset).min(chunk.len() as u64) as usize;
        let len = (bytes.len() - skip).min(chunk.len() - into);
        chunk[into..into + len].copy_from_slice(&bytes[skip..skip + len]);
    }
}

fn number(tiff: &[u8], at: usize, len: usize) -> Option<usize> {
    let mut bytes = tiff.get(at..at.checked_add(len)?)?.to_vec();
    if tiff.starts_with(b"II") {
        bytes.reverse();
    }
    Some(bytes.iter().fold(0, |n, byte| n << 8 | usize::from(*byte)))
}

/// Zeroes the GPS directories of a TIFF block, which keeps the orientation and everything else.
fn blank_gps(tiff: &mut [u8]) -> Option<()> {
    if !tiff.starts_with(b"II") && !tiff.starts_with(b"MM") {
        return None;
    }
    let mut directory = number(tiff, 4, 4)?;
    // Values don't overlap in a sound file, so what is blanked can't add up to more than the block.
    let mut left = tiff.len();
    // The picture's directory, then its thumbnail's; a loop between them ends here.
    for _ in 0..4 {
        if directory == 0 {
            break;
        }
        let count = number(tiff, directory, 2)?;
        let mut places = (0..count)
            .map(|i| directory + 2 + i * 12)
            .filter(|entry| number(tiff, *entry, 2) == Some(0x8825));
        let (place, second) = (places.next(), places.next());
        if second.is_some() {
            return None;
        }
        if let Some(entry) = place {
            let gps = number(tiff, entry + 8, 4)?;
            for field in (0..number(tiff, gps, 2)?).map(|i| gps + 2 + i * 12) {
                let len = TIFF_SIZES
                    .get(number(tiff, field + 2, 2)?)?
                    .checked_mul(number(tiff, field + 4, 4)?)?;
                if len > 4 {
                    left = left.checked_sub(len)?;
                    let at = number(tiff, field + 8, 4)?;
                    tiff.get_mut(at..at.checked_add(len)?)?.fill(0);
                }
                tiff.get_mut(field..field + 12)?.fill(0);
            }
            tiff.get_mut(gps..gps + 2)?.fill(0);
        }
        directory = number(tiff, directory + 2 + count * 12, 4)?;
    }
    Some(())
}

/// A TIFF block without its location; one that can't be followed is blanked whole.
fn without_gps(tiff: &[u8]) -> Vec<u8> {
    let mut blanked = tiff.to_vec();
    match blank_gps(&mut blanked) {
        Some(()) => blanked,
        None => vec![0; tiff.len()],
    }
}

/// An EXIF block, with or without its `Exif` mark, without its location.
fn exif(block: &[u8]) -> Vec<u8> {
    let mark = if block.starts_with(EXIF) {
        EXIF.len()
    } else {
        0
    };
    [&block[..mark], &without_gps(&block[mark..])].concat()
}

/// Walks a JPEG's segments up to its picture data, and says where that starts.
fn jpeg(file: &[u8], start: usize, patches: &mut Vec<Patch>) -> io::Result<usize> {
    let mut at = start + 2;
    loop {
        let Some(&[0xFF, marker]) = file.get(at..at + 2) else {
            return Err(damaged());
        };
        match marker {
            // Fill bytes, and markers that carry nothing.
            0xFF => at += 1,
            0x01 | 0xD0..=0xD7 => at += 2,
            // A second start of a picture: no header holds one.
            0xD8 => return Err(damaged()),
            0xD9 | 0xDA => return Ok(at),
            _ => {
                let Some(&[high, low]) = file.get(at + 2..at + 4) else {
                    return Err(damaged());
                };
                let end = at + 2 + usize::from(u16::from_be_bytes([high, low]));
                let segment = file.get(at + 4..end).ok_or_else(damaged)?;
                let blanked = match marker {
                    0xE1 if segment.starts_with(EXIF) => Some(exif(segment)),
                    // XMP, and its continuations.
                    0xE1 => Some(vec![b' '; segment.len()]),
                    // Photoshop's block, which names the city and country.
                    0xED => Some(vec![0; segment.len()]),
                    _ => None,
                };
                if let Some(blanked) = blanked {
                    patches.push(((at + 4) as u64, blanked));
                }
                at = end;
            }
        }
    }
}

/// A JPEG, then the further pictures and the video that cameras put behind it, each with metadata of its own.
fn jpeg_and_after(file: &[u8], patches: &mut Vec<Patch>) -> io::Result<()> {
    let data = jpeg(file, 0, patches)?;
    let mut appended = 0;
    for at in data..file.len() {
        let rest = &file[at..];
        let picture = rest.starts_with(b"\xff\xd8\xff");
        let video = at >= 4 && rest.starts_with(b"ftyp");
        appended += usize::from(picture || video);
        if appended > MOST_APPENDED {
            return Err(damaged());
        }
        if picture {
            // Bytes that only look like a picture hold no metadata.
            let _ = jpeg(file, at, patches);
        } else if video {
            let mut video = io::Cursor::new(&file[at - 4..]);
            let len = (file.len() - at + 4) as u64;
            let mut found = Vec::new();
            // As above; what was found before the walk failed still counts.
            let _ = boxes(&mut video, 0, len, 0, &mut found);
            patches.extend(
                found
                    .into_iter()
                    .map(|(offset, bytes)| (offset + at as u64 - 4, bytes)),
            );
        }
    }
    Ok(())
}

fn crc32(parts: [&[u8]; 2]) -> u32 {
    !parts.into_iter().flatten().fold(u32::MAX, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
            (crc >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(crc & 1))
        })
    })
}

fn png(file: &[u8], patches: &mut Vec<Patch>) -> io::Result<()> {
    let mut at = 8;
    loop {
        let head = file.get(at..at + 8).ok_or_else(damaged)?;
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let kind = &head[4..8];
        let end = at.checked_add(12 + len).filter(|end| *end <= file.len());
        let end = end.ok_or_else(damaged)?;
        let data = &file[at + 8..end - 4];
        let replaced: Option<(&[u8], Vec<u8>)> = match kind {
            b"eXIf" => Some((kind, exif(data))),
            // Text can hold XMP or EXIF. Under a name no reader knows, it is skipped.
            b"tEXt" | b"zTXt" | b"iTXt" => Some((b"blNk", vec![0; len])),
            _ => None,
        };
        if let Some((kind, data)) = replaced {
            let crc = crc32([kind, &data]).to_be_bytes();
            patches.push(((at + 4) as u64, [kind, &data, &crc].concat()));
        }
        if head[4..8] == *b"IEND" {
            return Ok(());
        }
        at = end;
    }
}

fn webp(file: &[u8], patches: &mut Vec<Patch>) -> io::Result<()> {
    let mut at = 12;
    while at < file.len() {
        let head = file.get(at..at + 8).ok_or_else(damaged)?;
        let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let data = at
            .checked_add(8 + len)
            .and_then(|end| file.get(at + 8..end))
            .ok_or_else(damaged)?;
        let blanked = match &head[..4] {
            b"EXIF" => Some(exif(data)),
            b"XMP " => Some(vec![b' '; len]),
            _ => None,
        };
        if let Some(blanked) = blanked {
            patches.push(((at + 8) as u64, blanked));
        }
        // Chunks start at even offsets.
        at += 8 + len + len % 2;
    }
    Ok(())
}

/// One box of an ISO media file: where it starts, where its contents start, and where it ends.
struct Box {
    kind: [u8; 4],
    start: u64,
    body: u64,
    end: u64,
}

fn read_at(source: &mut (impl Read + Seek), at: u64, len: u64) -> io::Result<Vec<u8>> {
    if len > MOST_BOX {
        return Err(damaged());
    }
    let mut bytes = vec![0; len as usize];
    source.seek(SeekFrom::Start(at))?;
    source.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// The boxes between `at` and `end`.
fn children(source: &mut (impl Read + Seek), mut at: u64, end: u64) -> io::Result<Vec<Box>> {
    let mut found = Vec::new();
    // Fewer than eight bytes are padding, as QuickTime writes it.
    while at + 8 <= end {
        let head = read_at(source, at, 8)?;
        let mut size = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
        let mut body = at + 8;
        if size == 1 {
            let long = read_at(source, body, 8)?;
            size = long.iter().fold(0, |n, byte| n << 8 | u64::from(*byte));
            body += 8;
        } else if size == 0 {
            size = end - at;
        }
        let next = at
            .checked_add(size)
            .filter(|next| *next >= body && *next <= end);
        let next = next.ok_or_else(damaged)?;
        found.push(Box {
            kind: [head[4], head[5], head[6], head[7]],
            start: at,
            body,
            end: next,
        });
        at = next;
    }
    Ok(found)
}

/// Turns a box into free space.
fn free(found: &Box, patches: &mut Vec<Patch>) -> io::Result<()> {
    let len = found.end - found.body;
    if len > MOST_BOX {
        return Err(damaged());
    }
    patches.push((found.start + 4, b"free".to_vec()));
    patches.push((found.body, vec![0; len as usize]));
    Ok(())
}

/// The metadata of a video is in the user data and `meta` boxes of the movie and of its tracks: all of it goes. In a
/// HEIC picture `meta` is what holds the picture together, and only its EXIF and XMP items go.
fn boxes(
    source: &mut (impl Read + Seek),
    at: u64,
    end: u64,
    depth: usize,
    patches: &mut Vec<Patch>,
) -> io::Result<()> {
    for found in children(source, at, end)? {
        match &found.kind {
            kind if CONTAINERS.get(depth) == Some(&kind) => {
                boxes(source, found.body, found.end, depth + 1, patches)?;
            }
            b"udta" => free(&found, patches)?,
            b"meta" => {
                // HEIC's carries a version before its boxes, QuickTime's doesn't.
                let items = children(source, found.body + 4, found.end).unwrap_or_default();
                if items.iter().any(|item| &item.kind == b"iloc") {
                    heif(source, &items, patches)?;
                } else {
                    free(&found, patches)?;
                }
            }
            b"uuid"
                if found.end - found.body >= 16 && read_at(source, found.body, 16)? == XMP_UUID =>
            {
                free(&found, patches)?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// Reads big-endian numbers off the front of a box's contents.
struct Fields<'a>(&'a [u8]);

impl Fields<'_> {
    fn take(&mut self, len: usize) -> io::Result<u64> {
        let (now, rest) = self.0.split_at_checked(len).ok_or_else(damaged)?;
        self.0 = rest;
        Ok(now.iter().fold(0, |n, byte| n << 8 | u64::from(*byte)))
    }
}

/// Blanks the EXIF and XMP items of a HEIC picture: `iinf` names the items, `iloc` says where they are.
fn heif(
    source: &mut (impl Read + Seek),
    boxes: &[Box],
    patches: &mut Vec<Patch>,
) -> io::Result<()> {
    let find = |kind: &[u8; 4]| boxes.iter().find(|found| &found.kind == kind);
    let (Some(info), Some(places)) = (find(b"iinf"), find(b"iloc")) else {
        return Err(damaged());
    };
    let data = find(b"idat").map(|found| found.body);

    // Which items are metadata, and whether each is EXIF.
    let mut wanted = HashMap::new();
    let version = read_at(source, info.body, 1)?[0];
    let first = info.body + if version == 0 { 6 } else { 8 };
    for entry in children(source, first, info.end)? {
        let body = read_at(source, entry.body, entry.end - entry.body)?;
        let mut fields = Fields(&body);
        let version = fields.take(1)?;
        fields.take(3)?;
        if version < 2 {
            return Err(damaged());
        }
        let id = fields.take(if version == 2 { 2 } else { 4 })?;
        fields.take(2)?;
        let kind = fields.0.get(..4).ok_or_else(damaged)?;
        if kind == b"Exif" || kind == b"mime" {
            wanted.insert(id, kind == b"Exif");
        }
    }

    let body = read_at(source, places.body, places.end - places.body)?;
    let mut fields = Fields(&body);
    let version = fields.take(1)?;
    fields.take(3)?;
    let sizes = fields.take(2)?;
    let [offset_size, length_size, base_size, index_size] =
        [12, 8, 4, 0].map(|shift| (sizes >> shift & 0xF) as usize);
    let count = fields.take(if version < 2 { 2 } else { 4 })?;
    // Metadata is small: all of it together fits what one box may hold.
    let mut left = MOST_BOX;
    for _ in 0..count {
        let id = fields.take(if version < 2 { 2 } else { 4 })?;
        let method = if version == 0 {
            0
        } else {
            fields.take(2)? & 0xF
        };
        fields.take(2)?;
        let base = fields.take(base_size)?;
        let mut extents = Vec::new();
        let pieces = fields.take(2)?;
        // Extents that take no bytes to write can't be many.
        if offset_size + length_size == 0 && pieces > 1 {
            return Err(damaged());
        }
        for _ in 0..pieces {
            if version > 0 {
                fields.take(index_size)?;
            }
            let offset = fields.take(offset_size)?;
            extents.push((offset, fields.take(length_size)?));
        }
        let Some(&is_exif) = wanted.get(&id) else {
            continue;
        };
        // An offset is into the file, or into the `idat` box.
        let from = match method {
            0 => Some(0),
            1 => data,
            _ => None,
        }
        .ok_or_else(damaged)?;
        let whole = extents.len() == 1;
        for (offset, len) in extents {
            let at = from
                .checked_add(base)
                .and_then(|at| at.checked_add(offset))
                .ok_or_else(damaged)?;
            left = left.checked_sub(len).ok_or_else(damaged)?;
            let bytes = read_at(source, at, len)?;
            let blanked = match (is_exif, whole) {
                // Four bytes say how far into the rest the TIFF block starts.
                (true, true) => {
                    let skip = Fields(&bytes).take(4)? as usize;
                    let start = skip.checked_add(4).filter(|start| *start <= bytes.len());
                    let start = start.ok_or_else(damaged)?;
                    [&bytes[..start], &without_gps(&bytes[start..])].concat()
                }
                // A block in pieces can't be followed.
                (true, false) => vec![0; bytes.len()],
                (false, _) => vec![b' '; bytes.len()],
            };
            patches.push((at, blanked));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use image::{
        DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbImage, metadata::Orientation,
    };

    use super::*;

    /// What stands for a place in every sample.
    const PLACE: &[u8] = b"+27.9881+086.9250/";

    fn stripped(file: &[u8]) -> Vec<u8> {
        let patches = patches(&mut Cursor::new(file)).expect("a readable sample");
        let mut out = file.to_vec();
        apply(&patches, 0, &mut out);
        // In pieces of any size, as a file is sent, the result is the same.
        for size in [1, 7, 64] {
            let mut pieces = file.to_vec();
            for (at, chunk) in pieces.chunks_mut(size).enumerate() {
                apply(&patches, (at * size) as u64, chunk);
            }
            assert!(pieces == out, "pieces of {size}");
        }
        assert_eq!(out.len(), file.len(), "offsets inside the file stay good");
        out
    }

    fn holds(file: &[u8], needle: &[u8]) -> bool {
        file.windows(needle.len()).any(|w| w == needle)
    }

    /// A TIFF block that says the picture is turned a quarter and was taken at [`PLACE`].
    fn tiff(big: bool) -> Vec<u8> {
        let short = |n: u16| {
            if big {
                n.to_be_bytes()
            } else {
                n.to_le_bytes()
            }
        };
        let long = |n: u32| {
            if big {
                n.to_be_bytes()
            } else {
                n.to_le_bytes()
            }
        };
        let mut out = if big { b"MM".to_vec() } else { b"II".to_vec() };
        out.extend(short(42));
        out.extend(long(8));
        // At 8: orientation 6, and where the GPS directory is (38).
        out.extend(short(2));
        for (tag, kind, value) in [(0x0112, 3, None), (0x8825, 4, Some(38))] {
            out.extend(short(tag));
            out.extend(short(kind));
            out.extend(long(1));
            match value {
                Some(value) => out.extend(long(value)),
                None => out.extend([short(6), short(0)].concat()),
            }
        }
        out.extend(long(0));
        // At 38: one text field, its bytes at 56.
        out.extend(short(1));
        out.extend(short(2));
        out.extend(short(2));
        out.extend(long(PLACE.len() as u32));
        out.extend(long(56));
        out.extend(long(0));
        out.extend(PLACE);
        out
    }

    fn picture() -> DynamicImage {
        RgbImage::from_fn(32, 16, |x, y| {
            image::Rgb([(x * 8) as u8, (y * 16) as u8, 77])
        })
        .into()
    }

    fn encoded(format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        picture().write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    fn segment(marker: u8, data: &[u8]) -> Vec<u8> {
        let len = u16::try_from(data.len() + 2).unwrap().to_be_bytes();
        [&[0xFF, marker], &len[..], data].concat()
    }

    fn jpeg_with(segments: &[Vec<u8>]) -> Vec<u8> {
        let plain = encoded(ImageFormat::Jpeg);
        [&plain[..2], &segments.concat(), &plain[2..]].concat()
    }

    fn exif_jpeg(big: bool) -> Vec<u8> {
        jpeg_with(&[segment(0xE1, &[EXIF, &tiff(big)].concat())])
    }

    fn png_chunk(kind: &[u8], data: &[u8]) -> Vec<u8> {
        let len = (data.len() as u32).to_be_bytes();
        [&len[..], kind, data, &crc32([kind, data]).to_be_bytes()].concat()
    }

    fn png_sample() -> Vec<u8> {
        let plain = encoded(ImageFormat::Png);
        // After the signature and the header chunk.
        let at = 8 + 25;
        let text = [b"XML:com.adobe.xmp\0\0\0\0\0", PLACE].concat();
        [
            &plain[..at],
            &png_chunk(b"eXIf", &tiff(true)),
            &png_chunk(b"iTXt", &text),
            &plain[at..],
        ]
        .concat()
    }

    fn riff_chunk(kind: &[u8], data: &[u8]) -> Vec<u8> {
        let len = (data.len() as u32).to_le_bytes();
        [kind, &len, data, &vec![0; data.len() % 2]].concat()
    }

    fn webp_sample() -> Vec<u8> {
        let mut file = encoded(ImageFormat::WebP);
        file.extend(riff_chunk(b"EXIF", &tiff(false)));
        file.extend(riff_chunk(b"XMP ", PLACE));
        let len = (file.len() as u32 - 8).to_le_bytes();
        file[4..8].copy_from_slice(&len);
        file
    }

    fn boxed(kind: &[u8], parts: &[&[u8]]) -> Vec<u8> {
        let body = parts.concat();
        let size = (body.len() as u32 + 8).to_be_bytes();
        [&size[..], kind, &body].concat()
    }

    /// A video: its picture data, and the place in every box that cameras and phones write it to.
    fn video() -> Vec<u8> {
        let udta = boxed(b"udta", &[&boxed(b"\xa9xyz", &[PLACE])]);
        let keys = boxed(b"keys", &[b"com.apple.quicktime.location.ISO6709"]);
        let meta = boxed(b"meta", &[&keys, &boxed(b"ilst", &[PLACE])]);
        let track = boxed(b"trak", &[&boxed(b"tkhd", &[b"track"]), &udta, &meta]);
        let movie = boxed(
            b"moov",
            &[&boxed(b"mvhd", &[b"header"]), &udta, &meta, &track],
        );
        [
            boxed(b"ftyp", &[b"qt  "]),
            boxed(b"mdat", &[b"the moving picture"]),
            movie,
            boxed(b"uuid", &[&XMP_UUID, PLACE]),
        ]
        .concat()
    }

    /// A HEIC: an EXIF item and an XMP item, in `mdat` (method 0) or in `idat` (method 1).
    fn heic(method: u16) -> Vec<u8> {
        let exif_item = [&6u32.to_be_bytes()[..], EXIF, &tiff(true)].concat();
        let data = [&exif_item[..], PLACE].concat();
        let entry = |id: u16, kind: &[u8]| {
            boxed(
                b"infe",
                &[&[2, 0, 0, 0], &id.to_be_bytes(), &[0, 0], kind, b"\0"],
            )
        };
        let info = boxed(
            b"iinf",
            &[
                &[0, 0, 0, 0, 0, 3],
                &entry(1, b"hvc1"),
                &entry(2, b"Exif"),
                &entry(3, b"mime"),
            ],
        );
        let head = boxed(b"ftyp", &[b"heic"]);
        let meta = |from: u32| {
            // Offsets and lengths of four bytes, no base offset.
            let mut places = vec![1, 0, 0, 0, 0x44, 0x00, 0, 2];
            for (id, offset, len) in [
                (2u16, 0, exif_item.len()),
                (3, exif_item.len(), PLACE.len()),
            ] {
                places.extend(id.to_be_bytes());
                places.extend(method.to_be_bytes());
                places.extend([0, 0, 0, 1]);
                places.extend((from + offset as u32).to_be_bytes());
                places.extend((len as u32).to_be_bytes());
            }
            let stored = if method == 1 {
                boxed(b"idat", &[&data])
            } else {
                Vec::new()
            };
            boxed(
                b"meta",
                &[&[0, 0, 0, 0], &info, &boxed(b"iloc", &[&places]), &stored],
            )
        };
        if method == 1 {
            return [head, meta(0)].concat();
        }
        let from = (head.len() + meta(0).len() + 8) as u32;
        [head, meta(from), boxed(b"mdat", &[&data])].concat()
    }

    fn samples() -> Vec<(&'static str, Vec<u8>)> {
        let photoshop = segment(0xED, &[b"Photoshop 3.0\0", PLACE].concat());
        let xmp = segment(0xE1, &[b"http://ns.adobe.com/xap/1.0/\0", PLACE].concat());
        // A second picture and a video behind the first, as phones append them.
        let trailed = [exif_jpeg(true), exif_jpeg(false), video()].concat();
        vec![
            ("jpeg, big endian", exif_jpeg(true)),
            ("jpeg, little endian", exif_jpeg(false)),
            ("jpeg, XMP and Photoshop", jpeg_with(&[xmp, photoshop])),
            ("jpeg with more behind it", trailed),
            ("png", png_sample()),
            ("webp", webp_sample()),
            ("video", video()),
            ("heic, items in mdat", heic(0)),
            ("heic, items in idat", heic(1)),
        ]
    }

    #[test]
    fn the_place_goes_and_the_rest_stays() {
        for (name, file) in samples() {
            assert!(holds(&file, PLACE), "{name}: the sample holds a place");
            assert!(!holds(&stripped(&file), PLACE), "{name}");
        }
        // Pictures still decode to the same pixels, turned as before.
        for (name, file, turned) in [
            ("jpeg, big endian", exif_jpeg(true), Orientation::Rotate90),
            (
                "jpeg, little endian",
                exif_jpeg(false),
                Orientation::Rotate90,
            ),
            ("png", png_sample(), Orientation::NoTransforms),
            ("webp", webp_sample(), Orientation::NoTransforms),
        ] {
            let decoded = |bytes: &[u8]| {
                let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format();
                let mut decoder = reader.unwrap().into_decoder().expect(name);
                let orientation = decoder.orientation().unwrap();
                (
                    orientation,
                    DynamicImage::from_decoder(decoder).expect(name),
                )
            };
            let (before, after) = (decoded(&file), decoded(&stripped(&file)));
            assert!(after.1 == before.1, "{name}: pixels");
            assert_eq!(after.0, before.0, "{name}: orientation");
            if name.starts_with("jpeg") {
                assert_eq!(after.0, turned, "{name}");
            }
        }
        for keeps in [&b"the moving picture"[..], b"header", b"track"] {
            assert!(holds(&stripped(&video()), keeps));
        }
    }

    #[test]
    fn other_files_are_left_alone() {
        for file in [&b""[..], b"GIF89a", b"%PDF-1.7 +27.9881", b"plain text"] {
            assert_eq!(patches(&mut Cursor::new(file)).unwrap(), Vec::new());
        }
    }

    /// Files made to overflow the stack, to take hours or to fill the memory.
    #[test]
    fn files_made_to_hurt_are_dealt_with_quickly() {
        let mut nested = boxed(b"ftyp", &[b"qt  "]);
        let mut inner = Vec::new();
        for _ in 0..200_000 {
            let size = (inner.len() as u32 + 8).to_be_bytes();
            inner = [&size[..], b"moov", &inner].concat();
            if inner.len() > 64 * 1024 {
                break;
            }
        }
        // Deep enough to matter: every level says it reaches to the end of the file.
        for _ in 0..1_000_000 {
            nested.extend([0, 0, 0, 0]);
            nested.extend(b"moov");
        }
        nested.extend(inner);
        let plain = encoded(ImageFormat::Jpeg);
        let starts = [plain.clone(), b"\xff\xd8\xff\xe1\xff\xff".repeat(100_000)].concat();
        let videos = [plain.clone(), boxed(b"ftyp", &[b"qt  "]).repeat(100_000)].concat();
        // Two places for the location in one directory.
        let mut twice = tiff(true);
        twice[10..12].copy_from_slice(&0x8825u16.to_be_bytes());
        let twice = jpeg_with(&[segment(0xE1, &[EXIF, &twice].concat())]);
        // Items in no bytes at all, sixty thousand pieces each.
        let mut places = vec![1, 0, 0, 0, 0x00, 0x00, 0xff, 0xff];
        for id in 0..u16::MAX {
            places.extend([id.to_be_bytes().to_vec(), vec![0, 0, 0, 0, 0xff, 0xff]].concat());
        }
        let info = boxed(b"iinf", &[&[0, 0, 0, 0, 0, 0]]);
        let meta = boxed(
            b"meta",
            &[&[0, 0, 0, 0], &info, &boxed(b"iloc", &[&places])],
        );
        let pieces = [boxed(b"ftyp", &[b"heic"]), meta].concat();
        // Name, file, whether it is refused.
        for (name, file, refused) in [
            ("boxes within boxes", nested, false),
            ("picture starts", starts, true),
            ("video starts", videos, true),
            ("two places for the location", twice, false),
            ("extents of no size", pieces, true),
        ] {
            let found = patches(&mut Cursor::new(&file));
            assert_eq!(found.is_err(), refused, "{name}");
            if let Ok(found) = found {
                let mut out = file.clone();
                apply(&found, 0, &mut out);
                assert!(!holds(&out, PLACE), "{name}");
            }
        }
    }

    #[test]
    fn damaged_and_hostile_files_never_panic_and_never_pass_with_a_place() {
        for (name, file) in samples() {
            for len in 0..file.len() {
                let cut = &file[..len];
                let Ok(found) = patches(&mut Cursor::new(cut)) else {
                    continue;
                };
                let mut out = cut.to_vec();
                apply(&found, 0, &mut out);
                // A whole place can only be left if it is left of nothing that could be read.
                if len > 12 && !name.contains("behind") {
                    assert!(!holds(&out, PLACE), "{name} cut at {len}");
                }
            }
            for at in 0..file.len() {
                for value in [0, 1, 0x7f, 0xff] {
                    let mut hostile = file.clone();
                    hostile[at] = value;
                    if let Ok(found) = patches(&mut Cursor::new(&hostile)) {
                        apply(&found, 0, &mut hostile);
                    }
                }
            }
        }
        // A location block that can't be followed is blanked whole.
        let broken = [b"XX", PLACE].concat();
        let file = jpeg_with(&[segment(0xE1, &[EXIF, &broken].concat())]);
        assert!(!holds(&stripped(&file), PLACE));
    }
}
