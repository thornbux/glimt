//! Camera RAW files, shown by the JPEG preview the camera stores in them, as Geeqie does by
//! default: fast, and it looks as the camera showed it. The largest JPEG in the file is used, which
//! works for TIFF-based RAW (CR2, NEF, ARW, DNG, ORF, PEF, RW2 …) as well as RAF and CR3 without
//! parsing each format.

use crate::images::decode::{DecodeError, DecodeFailure, ImageBytes};
use crate::support::format::ShownText;
use image::ImageDecoder;

pub const EXTS: &[&str] = &[
    "cr2", "cr3", "crw", "nef", "nrw", "arw", "sr2", "srf", "dng", "orf", "rw2", "raf", "pef",
    "srw", "erf", "kdc", "dcr", "3fr", "fff", "iiq", "mef", "mos", "mrw", "rwl", "x3f",
    // Sony pixel shift, GoPro (DNG inside), Panasonic before RW2.
    "arq", "gpr", "raw",
];

/// The preview, turned upright if `rotate`.
pub fn load_data(data: &[u8], rotate: bool) -> Result<image::DynamicImage, DecodeError> {
    let (mut img, orientation) = unturned(data)?;
    // It is wanted whole, near the size it is shown (`decode::scaled_jpeg`), so it is turned whole.
    if rotate {
        img.apply_orientation(orientation);
    }
    Ok(img)
}

/// With the EXIF turn still to do, so that a caller that shrinks the preview turns the small image.
pub fn unturned(
    data: &[u8],
) -> Result<(image::DynamicImage, image::metadata::Orientation), DecodeError> {
    let jpeg = preview(data).ok_or(DecodeError::new(
        DecodeFailure::OfTheFile,
        ShownText::untranslated("no preview image in the RAW file"),
    ))?;
    // TIFF-based RAW files and CR3 carry the orientation themselves, and others in the JPEG.
    let in_jpeg = || {
        let mut dec = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(jpeg)).ok()?;
        dec.orientation().ok()
    };
    let orientation = orientation(data)
        .or_else(in_jpeg)
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    // The preview lies in `data`, which a decode holds counted (`from_memory`).
    Ok((crate::images::decode::from_memory(jpeg)?, orientation))
}

/// Of a TIFF-based RAW file's own header, or a CR3's boxes. `None` for another file.
pub fn orientation(data: &[u8]) -> Option<image::metadata::Orientation> {
    use crate::metadata::exif;
    exif::orientation(data).or_else(|| exif::orientation(&cr3_exif(data)?))
}

/// Canon's box in a CR3's `moov` holds a TIFF block for each directory: CMT1 is IFD0, CMT2 the Exif
/// one and CMT4 the GPS one. CMT3, the maker note, is left out. `None` for another file, or when
/// `data` ends before them.
fn cr3_exif(data: &[u8]) -> Option<Vec<u8>> {
    const CANON: &[u8] = b"uuid\x85\xc0\xb6\x87\x82\x0f\x11\xe0\x81\x11\xf4\xce\x46\x2b\x6a\x48";
    data.get(4..12).filter(|start| *start == b"ftypcrx ")?;
    let canon = box_in(box_in(data, b"moov")?, CANON)?;
    let block = |kind| box_in(canon, kind);
    crate::metadata::exif::block_of_directories([
        Some(block(b"CMT1")?),
        block(b"CMT2"),
        block(b"CMT4"),
    ])
}

/// What the first box in `boxes` that starts with `kind` holds after it. A box longer than 4 GB, as
/// the pictures' may be, ends the search, as Canon writes it last.
fn box_in<'a>(mut boxes: &'a [u8], kind: &[u8]) -> Option<&'a [u8]> {
    loop {
        let size = u32::from_be_bytes(boxes.get(..4)?.try_into().ok()?) as usize;
        let content = boxes.get(4..size)?;
        if let Some(found) = content.strip_prefix(kind) {
            return Some(found);
        }
        boxes = &boxes[size..];
    }
}

/// The file itself if it is TIFF-based (its header is enough), a CR3's own, else the block in the
/// preview JPEG.
/// `Ok(None)` when there is none, and an error when the file could not be read.
pub fn exif<'a>(file: impl ImageBytes<'a>) -> std::io::Result<Option<Vec<u8>>> {
    let head = file.first_bytes(1 << 20)?;
    if matches!(head.get(..2), Some(b"II" | b"MM")) {
        return Ok(Some(head.into_owned()));
    }
    if let Some(exif) = cr3_exif(&head) {
        return Ok(Some(exif));
    }
    // The preview's headers come before its picture, so the first MB has them in most files. The
    // whole file (50 MB and more) is read only when not, as sorting thousands by date reads the
    // heads.
    let from = |data: &[u8]| {
        let jpeg = preview(data)?;
        let mut dec = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(jpeg)).ok()?;
        dec.exif_metadata().ok().flatten()
    };
    match from(&head) {
        Some(exif) => Ok(Some(exif)),
        None => {
            let whole = file.all_bytes()?;
            Ok(cr3_exif(&whole).or_else(|| from(&whole)))
        }
    }
}

/// The largest JPEG in `data` that the decoder handles: baseline or progressive. Lossless JPEG (raw
/// sensor data in DNG and CR2) is passed over.
pub fn preview(data: &[u8]) -> Option<&[u8]> {
    // Find the start markers first, then look at them: one tight loop is ~7× faster through a 20 MB
    // file (15 ms) than reading the headers along the way. A RAW file has a few; a file made of
    // start markers would have millions, each walked to its end: the time would grow with the
    // square of the size.
    let starts: Vec<usize> = (1..data.len().saturating_sub(1))
        .filter(|&i| data[i] == 0xd8 && data[i - 1] == 0xff && data[i + 1] == 0xff)
        .take(1000)
        .collect();
    starts
        .into_iter()
        .filter_map(|i| {
            let (w, h) = jpeg_size(&data[i - 1..])?;
            Some((w as u64 * h as u64, &data[i - 1..]))
        })
        .max_by_key(|f| f.0)
        .map(|f| f.1)
}

/// Its end marker is after its image data, not only the one of the thumbnail in its EXIF.
pub fn is_whole_jpeg(data: &[u8]) -> bool {
    crate::metadata::exif::jpeg_scan_start(data)
        .is_some_and(|scan| data[scan..].windows(2).any(|w| w == [0xff, 0xd9]))
}

/// From the frame header of a baseline or progressive JPEG. Only a header as a camera writes it
/// counts (8 bits, grey or colour, its length fitting): in compressed sensor data a start marker
/// and a frame marker turn up by chance, followed by sizes far larger than the real preview's.
pub fn jpeg_size(jpeg: &[u8]) -> Option<(u32, u32)> {
    let be = |i: usize| Some(u16::from_be_bytes([*jpeg.get(i)?, *jpeg.get(i + 1)?]) as usize);
    let mut i = 2;
    // The frame header comes after a few segments; a crafted file could chain them to its end.
    for _ in 0..32 {
        if *jpeg.get(i)? != 0xff {
            return None;
        }
        match *jpeg.get(i + 1)? {
            0xc0..=0xc2 => {
                let parts = *jpeg.get(i + 9)? as usize;
                let real =
                    *jpeg.get(i + 4)? == 8 && matches!(parts, 1 | 3) && be(i + 2)? == 8 + 3 * parts;
                let (w, h) = (be(i + 7)? as u32, be(i + 5)? as u32);
                return (real && w > 0 && h > 0).then_some((w, h));
            }
            // Other frame types (lossless, arithmetic), or image data before any frame.
            0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf | 0xda => return None,
            _ => i += 2 + be(i + 2)?,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use crate::images::decode;
    use crate::model::listing;
    use crate::support::test_support::{broken, temp_dir};
    use std::io;

    /// One cut off in the middle of its image data is not whole.
    #[test]
    fn tells_a_whole_jpeg() {
        let mut jpeg = Vec::new();
        image::RgbImage::from_pixel(64, 64, image::Rgb([200, 30, 30]))
            .write_to(&mut io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg)
            .unwrap();
        assert!(super::is_whole_jpeg(&jpeg));
        assert!(!super::is_whole_jpeg(&jpeg[..jpeg.len() - 40]));
    }

    /// Its picture is 16×8, turned a quarter by its EXIF.
    fn a_cr3() -> Vec<u8> {
        let tiff = |tag: u16, kind: u16, count: u32, value: [u8; 4], more: &[u8]| {
            let mut t = b"II*\0\x08\0\0\0\x01\0".to_vec();
            t.extend(tag.to_le_bytes());
            t.extend(kind.to_le_bytes());
            t.extend(count.to_le_bytes());
            t.extend(value);
            t.extend([0; 4]);
            t.extend(more);
            t
        };
        let boxed = |kind: &[u8], content: &[u8]| {
            let size = (4 + kind.len() + content.len()) as u32;
            [&size.to_be_bytes()[..], kind, content].concat()
        };
        // Turned a quarter, and a date that lies after its directory.
        let cmt1 = tiff(0x0112, 3, 1, [6, 0, 0, 0], b"");
        let cmt2 = tiff(0x9003, 2, 20, [26, 0, 0, 0], b"2021:05:12 12:21:21\0");
        let canon = [
            boxed(b"CNCV", b"x"),
            boxed(b"CMT1", &cmt1),
            boxed(b"CMT2", &cmt2),
        ]
        .concat();
        let id = b"uuid\x85\xc0\xb6\x87\x82\x0f\x11\xe0\x81\x11\xf4\xce\x46\x2b\x6a\x48";
        let moov = boxed(b"moov", &boxed(id, &canon));
        let mut jpeg = Vec::new();
        image::RgbImage::new(16, 8)
            .write_to(&mut io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg)
            .unwrap();
        [
            boxed(b"ftyp", b"crx \0\0\0\x01"),
            moov,
            boxed(b"mdat", &jpeg),
        ]
        .concat()
    }

    /// Risk: a CR3 shows no camera and no date, and one taken upright lies on its side.
    #[test]
    fn reads_the_exif_of_a_cr3() {
        let dir = temp_dir();
        let file = dir.join("a.cr3");
        std::fs::write(&file, a_cr3()).unwrap();
        // Also where its boxes come after the first part read.
        let mut late = a_cr3();
        let free = [
            &(2_u32 << 20).to_be_bytes()[..],
            b"free",
            &vec![0; (2 << 20) - 8],
        ]
        .concat();
        late.splice(16..16, free);
        std::fs::write(dir.join("late.cr3"), late).unwrap();
        for name in ["a.cr3", "late.cr3"] {
            let date = crate::metadata::exif::date(&dir.join(name), false);
            assert_eq!(date.as_deref(), Some("2021:05:12 12:21:21"), "{name}");
        }
        let (whole, _) = decode::load_icc(file.as_path(), true).unwrap();
        assert_eq!((whole.width(), whole.height()), (8, 16));
        let (scaled, ..) = decode::decode_shrunk(&file, [4, 8], true).unwrap();
        assert_eq!((scaled.width(), scaled.height()), (4, 8));
    }

    #[test]
    fn survives_broken_cr3_files() {
        for bytes in broken(&a_cr3()) {
            super::orientation(&bytes);
        }
    }

    /// In a made-up RAW file: a header, a small JPEG, lossless sensor data, a larger JPEG and a
    /// frame header that sensor data holds by chance.
    #[test]
    fn finds_the_largest_preview() {
        let jpeg = |w, h| {
            let mut out = Vec::new();
            image::RgbImage::new(w, h)
                .write_to(&mut io::Cursor::new(&mut out), image::ImageFormat::Jpeg)
                .unwrap();
            out
        };
        let mut data = b"FUJIFILMCCD-RAW ".to_vec();
        data.extend(jpeg(16, 8));
        data.extend([0xff, 0xd8, 0xff, 0xc3, 0, 11, 8, 1, 0, 1, 0]);
        data.extend(jpeg(64, 32));
        data.extend([7; 100]);
        // Sensor data that happens to hold a start and a frame marker, then random sizes.
        data.extend([
            0xff, 0xd8, 0xff, 0xc0, 0, 0x11, 8, 0xff, 0xff, 0xff, 0xff, 7, 1,
        ]);
        data.extend([7; 100]);
        let found = super::preview(&data).unwrap();
        let img = image::load_from_memory(found).unwrap();
        assert_eq!((img.width(), img.height()), (64, 32));
        assert!(super::preview(b"no jpeg here").is_none());
    }

    /// Sony's pixel-shift .arq, GoPro's .gpr and Panasonic's old .raw.
    #[test]
    fn lists_and_shows_more_raw() {
        let dir = temp_dir();
        let mut preview = Vec::new();
        image::RgbImage::new(60, 40)
            .write_to(&mut io::Cursor::new(&mut preview), image::ImageFormat::Jpeg)
            .unwrap();
        for name in ["a.arq", "b.gpr", "c.raw"] {
            let mut data = b"II*\0\x08\0\0\0".to_vec();
            data.extend(&preview);
            std::fs::write(dir.join(name), data).unwrap();
        }
        let types = listing::Types {
            images: false,
            raw: true,
            videos: false,
            hidden: false,
        };
        let (_, listed) = listing::list_folder(&dir, types).unwrap();
        let listed: Vec<_> = listed.into_iter().map(|f| f.0).collect();
        assert_eq!(
            listed,
            ["a.arq", "b.gpr", "c.raw"].map(std::ffi::OsString::from)
        );
        for name in listed {
            let _job = decode::start_decode_job();
            let data = decode::read_limited(dir.join(name)).unwrap();
            let img = super::load_data(&data, true).unwrap();
            assert_eq!((img.width(), img.height()), (60, 40));
        }
    }

    /// And one made of start markers. Risk: a panic, or a minute spent on one file.
    #[test]
    fn survives_broken_raw() {
        let mut out = Vec::new();
        let mut cursor = io::Cursor::new(&mut out);
        image::RgbImage::new(16, 8)
            .write_to(&mut cursor, image::ImageFormat::Jpeg)
            .unwrap();
        let mut seed = b"FUJIFILMCCD-RAW ".to_vec();
        seed.extend(&out);
        for data in broken(&seed) {
            super::preview(&data);
        }
        let markers = [0xff, 0xd8, 0xff, 0xe0, 0, 4].repeat(1 << 20);
        let started = std::time::Instant::now();
        super::preview(&markers);
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }
}
