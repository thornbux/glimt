//! EXIF: a minimal reader of its TIFF structure (from JPEG, PNG, WebP, TIFF and RAW files) for the
//! info panel, the EXIF window and the sort by date, and the orientation, which turning a JPEG
//! writes.

use crate::images::decode::ImageBytes;
use crate::support::format::ShownText;
use image::metadata::Orientation;
use std::path::Path;

/// In the order `read` gives them, each as (its field, its label). The field names the row in a
/// template (%focal_length%) and in `--remote info` (exif.focal_length), which prints a line for
/// each, also for a file that lacks it, so a script always finds the same keys. The fields are
/// frozen (src/frozen-1.0.txt), and a new row goes at the end.
pub const FIELDS: [(&str, &str); 10] = [
    ("camera", "Camera"),
    ("lens", "Lens"),
    ("taken", "Taken"),
    ("exposure", "Exposure"),
    ("aperture", "Aperture"),
    ("iso", "ISO"),
    ("focal_length", "Focal length"),
    ("exposure_bias", "Exposure bias"),
    ("flash", "Flash"),
    ("gps", "GPS"),
];

/// The start of a JPEG's APP1 segment that holds a part of its extended XMP (`jpeg_extended_xmp`).
pub const EXTENDED_XMP: &[u8] = b"http://ns.adobe.com/xmp/extension/\0";

/// 16 MiB. The longest that cameras write are Google Camera's Lens Blur photos, whose GImage:Data
/// holds the whole original JPEG in base64, a few MB for a 12 MP photo. Dynamic Depth's Device
/// element, which is what the extended XMP is read for, is often some MB. Without a cap, a crafted
/// packet could be as long as the file, up to 512 MiB.
pub const MAX_EXTENDED_XMP: usize = 16 << 20;

/// Far more than any camera or editor writes (an extended XMP of `MAX_EXTENDED_XMP` takes about
/// 260). A crafted file of tiny segments would otherwise make a list of them many times larger than
/// the file.
pub const MAX_JPEG_SEGMENTS: usize = 1 << 16;

/// TIFF tags used in more than one place (the panel's own are named in `tag_name`).
const ORIENTATION: u16 = 0x0112;

const EXIF_IFD: u16 = 0x8769;

const GPS_IFD: u16 = 0x8825;

const INTEROP_IFD: u16 = 0xa005;

/// TIFF value types.
const BYTE: u16 = 1;

const ASCII: u16 = 2;

const SHORT: u16 = 3;

const LONG: u16 = 4;

const RATIONAL: u16 = 5;

const UNDEFINED: u16 = 7;

const SLONG: u16 = 9;

const SRATIONAL: u16 = 10;

/// As libtiff writes the Exif and GPS pointers.
const IFD: u16 = 13;

/// The fields of IFD0 that describe the stored pixels of the file the block came from: their size,
/// layout, strips, tiles, thumbnail, the SubIFDs of a RAW and the whole photo as a JPEG that a
/// Panasonic RAW holds (0x002e and 0x0127, exiftool's JpgFromRaw). A copy has pixels of its own, so
/// its block drops them, and `DNG_FIELDS` with them. It also drops a RAW's XMP packet (0x02bc),
/// which the copy has as XMP, without what no longer holds (`save::derived_xmp`).
const PIXEL_FIELDS: [u16; 26] = [
    0x002e, 0x0127, 0x02bc, 0x00fe, 0x00ff, 0x0100, 0x0101, 0x0102, 0x0103, 0x0106, 0x0111, 0x0115,
    0x0116, 0x0117, 0x0118, 0x0119, 0x011c, 0x0142, 0x0143, 0x0144, 0x0145, 0x014a, 0x0152, 0x0153,
    0x0201, 0x0202,
];

/// They describe a RAW's pixels and how to develop them.
const DNG_FIELDS: std::ops::RangeInclusive<u16> = 0xc612..=0xcd3f;

/// What `tiff_exif` leaves out beside `PIXEL_FIELDS` and `DNG_FIELDS`: the colour map, the JPEG
/// tables, IPTC, Photoshop's blocks and layers, and the ICC profile, which others read, and the
/// maker note, whose offsets count from the start of the file it was written in.
const NOT_EXIF_OF_A_TIFF: [u16; 7] = [0x0140, 0x015b, 0x83bb, 0x8649, 0x8773, 0x935c, MAKER_NOTE];

/// The values of a TIFF's EXIF, together. A JPEG's block holds 64 KB, its directories included.
const MAX_TIFF_EXIF: usize = 48 << 10;

/// Of one field. A description or a comment is far shorter. Without a cap, a crafted block of 1,500
/// fields all naming the same megabyte would take gigabytes.
const MAX_TEXT: usize = 4096;

/// A real IFD has far fewer, and a broken count would otherwise make each read of it walk 65,535 of
/// them.
const MAX_IFD_ENTRIES: usize = 500;

/// The name Copy for Sharing gives IFD1, a small JPEG of the whole photo.
pub const EXIF_THUMBNAIL: &str = "EXIF thumbnail";

/// The camera maker's own block in the Exif directory.
const MAKER_NOTE: u16 = 0x927c;

/// The start of an iPhone's: the maker, a version and the byte order (big-endian). Its directory
/// follows, and its offsets count from the start of the maker note.
const APPLE_MAKER_NOTE_HEADER: &[u8] = b"Apple iOS\0\0\x01MM";

/// HDRHeadroom (33) and HDRGain (48) of an iPhone's maker note, each a signed rational (exiftool's
/// Apple.pm). They say how bright its HDR gain map may make the photo.
const APPLE_HDR_TAGS: [u16; 2] = [33, 48];

/// 1–8, as 2×2 matrices on (x, y) with y down: what to do with the stored pixels to show them
/// upright.
const ORIENTATIONS: [[i8; 4]; 8] = [
    [1, 0, 0, 1],
    [-1, 0, 0, 1],
    [-1, 0, 0, -1],
    [1, 0, 0, -1],
    [0, 1, 1, 0],
    [0, -1, 1, 0],
    [0, -1, -1, 0],
    [0, 1, -1, 0],
];

/// The keywords of a PNG's text chunks (tEXt, zTXt or iTXt) that hold its metadata, and what each
/// holds, as its eXIf chunk holds EXIF. This is the one list of them: `png_metadata` reads each,
/// wherever it stands, and a file written with new pixels drops one only when it carries what the
/// chunk held (`save::png_with_chunks`), so no chunk is dropped that was not read back. The XMP
/// chunk comes before ImageMagick's copy of it, so that it is read first.
pub(crate) const PNG_METADATA_TEXT: [(&[u8], PngMetadataKind); 5] = [
    (b"Raw profile type exif", PngMetadataKind::Exif),
    (b"Raw profile type APP1", PngMetadataKind::Exif),
    (b"XML:com.adobe.xmp", PngMetadataKind::Xmp),
    (b"Raw profile type xmp", PngMetadataKind::Xmp),
    (
        b"Raw profile type 8bim",
        PngMetadataKind::PhotoshopResources,
    ),
];

/// Being written into a new block (`shared_block`): its entries as (tag, type, count, value), each
/// value as its bytes in the block's byte order.
type NewIfd = Vec<(u16, u16, u32, Vec<u8>)>;

/// Of the EXIF window: (directory, name, value).
type Field = (&'static str, String, String);

/// (marker, start of its data, length of its data).
type Segments = Vec<(u8, usize, usize)>;

type Ifd = Vec<(u16, Entry)>;

struct Tiff<'a> {
    data: &'a [u8],
    is_little_endian: bool,
}

impl Tiff<'_> {
    fn u16(&self, at: usize) -> Option<u16> {
        let b: [u8; 2] = self.data.get(at..at + 2)?.try_into().ok()?;
        Some(if self.is_little_endian {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    }

    fn u32(&self, at: usize) -> Option<u32> {
        let b: [u8; 4] = self.data.get(at..at + 4)?.try_into().ok()?;
        Some(if self.is_little_endian {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    }

    /// The entries, by tag.
    fn ifd(&self, offset: usize) -> Vec<(u16, Entry)> {
        let n = self.u16(offset).unwrap_or(0) as usize;
        (0..n.min(MAX_IFD_ENTRIES))
            .filter_map(|i| {
                let e = offset + 2 + i * 12;
                let (tag, kind, count) = (self.u16(e)?, self.u16(e + 2)?, self.u32(e + 4)?);
                let at = if value_is_in_the_entry(kind, count) {
                    e + 8
                } else {
                    self.u32(e + 8)? as usize
                };
                Some((
                    tag,
                    Entry {
                        field_type: kind,
                        count,
                        value_offset: at,
                    },
                ))
            })
            .collect()
    }

    fn text(&self, e: Entry) -> Option<String> {
        let bytes = self
            .data
            .get(e.value_offset..e.value_offset + (e.count as usize).min(MAX_TEXT))?;
        let text = String::from_utf8_lossy(bytes);
        let text = text.trim_end_matches('\0').trim();
        (!text.is_empty()).then(|| text.to_owned())
    }

    /// As text: strings as they are, numbers and fractions listed, other data as text if it reads
    /// as such, else its length.
    fn value(&self, e: Entry) -> String {
        let n = (e.count as usize).min(16);
        let list = |items: Vec<String>| {
            let more = if e.count as usize > n { " …" } else { "" };
            items.join(" ") + more
        };
        match e.field_type {
            ASCII => self.text(e).unwrap_or_default(),
            BYTE | UNDEFINED => {
                let bytes = self
                    .data
                    .get(e.value_offset..e.value_offset + (e.count as usize).min(256))
                    .unwrap_or(&[]);
                let text = String::from_utf8_lossy(bytes);
                let text = text.trim_end_matches('\0').trim();
                if !text.is_empty() && text.chars().all(|c| !c.is_control()) {
                    text.to_owned()
                } else if e.count <= 8 {
                    list(bytes.iter().map(|b| b.to_string()).collect())
                } else {
                    format!("({} bytes)", e.count)
                }
            }
            SHORT => list(
                (0..n)
                    .filter_map(|i| self.u16(e.value_offset + 2 * i))
                    .map(|v| v.to_string())
                    .collect(),
            ),
            LONG | SLONG => list(
                (0..n)
                    .filter_map(|i| self.u32(e.value_offset + 4 * i))
                    .map(|v| v.to_string())
                    .collect(),
            ),
            RATIONAL | SRATIONAL => list(
                (0..n)
                    .filter_map(|i| self.rational(e, i))
                    .map(|v| format!("{}", (v * 10000.0).round() / 10000.0))
                    .collect(),
            ),
            _ => format!("({} values)", e.count),
        }
    }

    fn int(&self, e: Entry) -> Option<u32> {
        // No value at all: the bytes of its value field are not a number.
        if e.count == 0 {
            return None;
        }
        match e.field_type {
            SHORT => self.u16(e.value_offset).map(u32::from),
            LONG | SLONG | IFD => self.u32(e.value_offset),
            _ => None,
        }
    }

    /// Number `i` of the entry (signed for SRATIONAL).
    fn rational(&self, e: Entry, i: usize) -> Option<f64> {
        // A GPS position of one value would otherwise read its minutes and seconds from whatever
        // follows.
        if i >= e.count as usize {
            return None;
        }
        let at = e.value_offset + i * 8;
        let (n, d) = (self.u32(at)?, self.u32(at + 4)?);
        let (n, d) = if e.field_type == SRATIONAL {
            (n as i32 as f64, d as i32 as f64)
        } else {
            (n as f64, d as f64)
        };
        (d != 0.0).then_some(n / d)
    }
}

/// A tag's type, count and where its value starts.
#[derive(Clone, Copy)]
struct Entry {
    field_type: u16,
    count: u32,
    value_offset: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FirstIfdEntry {
    /// A BigTIFF, or no TIFF at all, which another reader judges.
    NotClassicTiff,
    Missing,
    /// Where in the file its value starts.
    Found {
        field_type: u16,
        count: u32,
        at: u64,
    },
}

/// Of a chunk (`PNG_METADATA_TEXT`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PngMetadataKind {
    Exif,
    Xmp,
    /// With the IPTC caption, copyright and keywords.
    PhotoshopResources,
}

/// As `png_metadata` read them.
#[derive(Default, Debug)]
pub(crate) struct PngMetadata {
    pub exif: Option<Vec<u8>>,
    pub xmp: Option<Vec<u8>>,
    pub photoshop_resources: Option<Vec<u8>>,
}

impl PngMetadata {
    fn slot(&mut self, kind: PngMetadataKind) -> &mut Option<Vec<u8>> {
        match kind {
            PngMetadataKind::Exif => &mut self.exif,
            PngMetadataKind::Xmp => &mut self.xmp,
            PngMetadataKind::PhotoshopResources => &mut self.photoshop_resources,
        }
    }
}

/// As cameras show it: a fraction up to 1/4 s, then seconds with a decimal (0.4 s, not "1/3 s").
fn exposure(s: f64) -> String {
    match s {
        s if s > 0.0 && s <= 0.25 => format!("1/{} s", (1.0 / s).round()),
        s if s < 1.0 => format!("{s:.1} s"),
        s => format!("{s} s"),
    }
}

fn find(ifd: &[(u16, Entry)], tag: u16) -> Option<Entry> {
    ifd.iter().find(|e| e.0 == tag).map(|e| e.1)
}

/// (label, value) rows for the panel, in display order; empty if the file has no EXIF. The program
/// reads them together with what else it needs from the block, so only the tests read them alone.
#[cfg(test)]
pub fn read(path: &Path) -> Vec<(&'static str, String)> {
    // The panel shows a block it cannot read as none.
    read_exif_block(path)
        .ok()
        .flatten()
        .map_or_else(Vec::new, |raw| parse(&raw))
}

/// `read` of `path`, and every field of IFD0, the Exif and the GPS directory for the EXIF window
/// (unknown tags by number), from one reading of its EXIF block, as each reading of a large photo
/// costs on a network share.
pub fn read_and_all(path: &Path) -> (Vec<(&'static str, String)>, Vec<Field>) {
    (read_exif_block(path).ok().flatten())
        .map_or_else(Default::default, |raw| (parse(&raw), fields(&raw)))
}

/// The orientation is 1 to 8 as stored, and `None` when the file has none. The block is read once.
pub fn read_with_orientation(path: &Path) -> (Vec<(&'static str, String)>, Option<u32>) {
    let Some(raw) = read_exif_block(path).ok().flatten() else {
        return Default::default();
    };
    let orientation = ifds(&raw).and_then(|(t, ifd0, _, _)| t.int(find(&ifd0, ORIENTATION)?));
    (parse(&raw), orientation)
}

/// The date is DateTimeOriginal as `date` gives it, and `None` when the file has none. The block is
/// read once.
pub fn read_with_date(path: &Path) -> (Vec<(&'static str, String)>, Option<String>) {
    let Some(raw) = read_exif_block(path).ok().flatten() else {
        return Default::default();
    };
    (parse(&raw), date_in(&raw, false))
}

/// For the EXIF window.
fn fields(raw: &[u8]) -> Vec<Field> {
    let Some((t, ifd0, exif, gps)) = ifds(raw) else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for (group, ifd) in [("Image", &ifd0), ("Exif", &exif), ("GPS", &gps)] {
        for &(tag, e) in ifd.iter() {
            // The links to the other directories are not fields of their own.
            if group != "GPS" && matches!(tag, EXIF_IFD | GPS_IFD | INTEROP_IFD) {
                continue;
            }
            let name = tag_name(group == "GPS", tag).map_or(format!("0x{tag:04x}"), str::to_owned);
            rows.push((group, name, t.value(e)));
        }
    }
    rows
}

fn tag_name(gps: bool, tag: u16) -> Option<&'static str> {
    if gps {
        return Some(match tag {
            0x00 => "GPSVersionID",
            0x01 => "GPSLatitudeRef",
            0x02 => "GPSLatitude",
            0x03 => "GPSLongitudeRef",
            0x04 => "GPSLongitude",
            0x05 => "GPSAltitudeRef",
            0x06 => "GPSAltitude",
            0x07 => "GPSTimeStamp",
            0x08 => "GPSSatellites",
            0x0c => "GPSSpeedRef",
            0x0d => "GPSSpeed",
            0x10 => "GPSImgDirectionRef",
            0x11 => "GPSImgDirection",
            0x12 => "GPSMapDatum",
            0x1b => "GPSProcessingMethod",
            0x1d => "GPSDateStamp",
            _ => return None,
        });
    }
    Some(match tag {
        0x000b => "ProcessingSoftware",
        0x010e => "ImageDescription",
        0x010f => "Make",
        0x0110 => "Model",
        0x0112 => "Orientation",
        0x011a => "XResolution",
        0x011b => "YResolution",
        0x0128 => "ResolutionUnit",
        0x0131 => "Software",
        0x0132 => "DateTime",
        0x013b => "Artist",
        0x013c => "HostComputer",
        0x0213 => "YCbCrPositioning",
        0x02bc => "XMLPacket",
        0x8298 => "Copyright",
        0x829a => "ExposureTime",
        0x829d => "FNumber",
        0x83bb => "IPTC-NAA",
        0x8822 => "ExposureProgram",
        0x8827 => "ISO",
        0x8830 => "SensitivityType",
        0x9000 => "ExifVersion",
        0x9003 => "DateTimeOriginal",
        0x9004 => "DateTimeDigitized",
        0x9010 => "OffsetTime",
        0x9011 => "OffsetTimeOriginal",
        0x9012 => "OffsetTimeDigitized",
        0x9101 => "ComponentsConfiguration",
        0x9201 => "ShutterSpeedValue",
        0x9202 => "ApertureValue",
        0x9203 => "BrightnessValue",
        0x9204 => "ExposureBiasValue",
        0x9205 => "MaxApertureValue",
        0x9206 => "SubjectDistance",
        0x9207 => "MeteringMode",
        0x9208 => "LightSource",
        0x9209 => "Flash",
        0x920a => "FocalLength",
        0x927c => "MakerNote",
        0x9286 => "UserComment",
        0x9290 => "SubSecTime",
        0x9291 => "SubSecTimeOriginal",
        0x9292 => "SubSecTimeDigitized",
        0x9c9b => "XPTitle",
        0x9c9c => "XPComment",
        0x9c9d => "XPAuthor",
        0x9c9e => "XPKeywords",
        0x9c9f => "XPSubject",
        0xa000 => "FlashpixVersion",
        0xa001 => "ColorSpace",
        0xa002 => "PixelXDimension",
        0xa003 => "PixelYDimension",
        0xa20e => "FocalPlaneXResolution",
        0xa20f => "FocalPlaneYResolution",
        0xa210 => "FocalPlaneResolutionUnit",
        0xa217 => "SensingMethod",
        0xa300 => "FileSource",
        0xa301 => "SceneType",
        0xa401 => "CustomRendered",
        0xa402 => "ExposureMode",
        0xa403 => "WhiteBalance",
        0xa404 => "DigitalZoomRatio",
        0xa405 => "FocalLengthIn35mmFormat",
        0xa406 => "SceneCaptureType",
        0xa407 => "GainControl",
        0xa408 => "Contrast",
        0xa409 => "Saturation",
        0xa40a => "Sharpness",
        0xa40c => "SubjectDistanceRange",
        0xa420 => "ImageUniqueID",
        0xa430 => "CameraOwnerName",
        0xa431 => "BodySerialNumber",
        0xa432 => "LensSpecification",
        0xa433 => "LensMake",
        0xa434 => "LensModel",
        0xa435 => "LensSerialNumber",
        0xa436 => "ImageTitle",
        0xa437 => "Photographer",
        0xa438 => "ImageEditor",
        0xa439 => "CameraFirmware",
        0xa43a => "RAWDevelopingSoftware",
        0xa43b => "ImageEditingSoftware",
        0xa43c => "MetadataEditingSoftware",
        _ => return None,
    })
}

/// DateTimeOriginal (or DateTimeDigitized) as "YYYY:MM:DD HH:MM:SS", which sorts as text. Some
/// programs write the day with dashes ("YYYY-MM-DD"), which is made the same form.
pub fn date(path: &Path, digitized: bool) -> Option<String> {
    // A decoder panicking on one file must not end the sort or the Pan view that asked.
    crate::support::threads::catch_panic(|| {
        // A photo whose EXIF cannot be read sorts as one without a date.
        date_in(&read_exif_block(path).ok()??, digitized)
    })
    .flatten()
}

fn date_in(raw: &[u8], digitized: bool) -> Option<String> {
    let (t, _, exif, _) = ifds(raw)?;
    let tag = if digitized { 0x9004 } else { 0x9003 };
    let mut date = t.text(exif.iter().find(|(t2, _)| *t2 == tag)?.1)?;
    if let Some(day) = date.get(..10) {
        let day = day.replace('-', ":");
        date.replace_range(..10, &day);
    }
    Some(date)
}

/// As cameras set to Adobe RGB write it, without an ICC profile: ColorSpace 2, or "uncalibrated"
/// with the Interoperability index R03 (R98 is sRGB). Read as Geeqie reads it.
pub fn is_adobe_rgb(raw: &[u8]) -> bool {
    let Some((t, _, exif, _)) = ifds(raw) else {
        return false;
    };
    match find(&exif, 0xa001).and_then(|e| t.int(e)) {
        Some(2) => true,
        Some(0xffff) => {
            let interop = find(&exif, INTEROP_IFD).and_then(|e| t.int(e));
            let index = interop.and_then(|at| find(&t.ifd(at as usize), 0x0001));
            index.and_then(|e| t.text(e)).is_some_and(|i| i == "R03")
        }
        _ => false,
    }
}

/// Of a TIFF block (a TIFF-based RAW file's header).
pub fn orientation(raw: &[u8]) -> Option<image::metadata::Orientation> {
    let (t, ifd0, _, _) = ifds(raw)?;
    let e = find(&ifd0, ORIENTATION)?;
    image::metadata::Orientation::from_exif(t.int(e)? as u8)
}

fn compose_orientations(a: [i8; 4], b: [i8; 4]) -> [i8; 4] {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
    ]
}

/// After the view's `turns` quarter turns clockwise, mirrored first if `mirrored`, on top of
/// orientation `o`.
fn turned(o: u8, turns: u8, mirrored: bool) -> u8 {
    let mut m = ORIENTATIONS[(o.clamp(1, 8) - 1) as usize];
    if mirrored {
        m = compose_orientations([-1, 0, 0, 1], m);
    }
    for _ in 0..turns % 4 {
        m = compose_orientations([0, -1, 1, 0], m);
    }
    ORIENTATIONS
        .iter()
        .position(|&x| x == m)
        .map_or(1, |i| i as u8 + 1)
}

/// Saves the view's rotation in a JPEG: the two bytes of the field if there is one, or a small EXIF
/// block if the file has none. The pixels are not touched, and the file is replaced in one step,
/// keeping its permissions. The view's turns are on what it showed: the file's orientation when
/// Auto Rotate was on (`rotate`), else the pixels as stored. A sidecar that holds the orientation
/// is set to it too.
pub fn write_orientation(
    path: &Path,
    turns: u8,
    mirrored: bool,
    rotate: bool,
) -> Result<(), ShownText> {
    // Through a symlink, the new file is renamed over the file it points to, not over the link.
    let real = &std::fs::canonicalize(path).map_err(|e| ShownText::of_error(&e))?;
    // Taken before the read, so a JPEG still being copied in is not written back cut off.
    let read = crate::files::file_io::fingerprint_before_reading(real)
        .map_err(|e| ShownText::of_error(&e))?;
    // The file counts in the decodes' budget while it is read and turned. The job ends before the
    // sidecar's lock is taken, so that the budget is never held while a lock is waited for.
    let (data, new) = {
        let _job = crate::images::decode::start_decode_job();
        let data =
            crate::images::decode::read_limited(real).map_err(|e| ShownText::of_error(&e))?;
        oriented(data, turns, mirrored, rotate)?
    };
    let how = crate::images::save::Derived::Oriented(new);
    crate::images::save::replace_with_sidecar(real, path, read, data, how)
}

/// As `write_orientation` writes it. Returns the new data and the orientation it has.
fn oriented(
    mut data: Vec<u8>,
    turns: u8,
    mirrored: bool,
    rotate: bool,
) -> Result<(Vec<u8>, u8), ShownText> {
    if !data.starts_with(&[0xff, 0xd8]) {
        return Err(crate::support::lang::tr(
            "only JPEG files can store the orientation",
        ));
    }
    let (segments, _) = jpeg_segments(&data).ok_or(ShownText::untranslated("cut off"))?;
    let exif = segments
        .iter()
        .find(|s| s.0 == 0xe1 && segment(&data, s).starts_with(b"Exif\0\0"));
    let new;
    match exif {
        Some(&(_, start, len)) => {
            let block = data
                .get(start..start + len)
                .ok_or(ShownText::untranslated("cut off"))?;
            let (t, ifd0, _, _) = ifds(block).ok_or(ShownText::untranslated("unreadable EXIF"))?;
            let little = t.is_little_endian;
            let found = find(&ifd0, ORIENTATION);
            match found {
                // One value, so it sits in the entry itself, inside the block.
                Some(e) if e.field_type == SHORT && e.count == 1 => {
                    // Read first, which keeps the write inside the block: an entry at its very end
                    // has no room for its value.
                    let old = t
                        .u16(e.value_offset)
                        .ok_or(ShownText::untranslated("cut off"))?;
                    // A value outside 1 to 8 is shown unturned, so the turn starts from 1 and the
                    // file shows what the view showed.
                    let shown = match u8::try_from(old) {
                        Ok(o @ 1..=8) if rotate => o,
                        _ => 1,
                    };
                    new = turned(shown, turns, mirrored) as u16;
                    // Offsets count from the TIFF header, which ends the block as `t.data` does.
                    let at = start + len - t.data.len() + e.value_offset;
                    let bytes = if little {
                        new.to_le_bytes()
                    } else {
                        new.to_be_bytes()
                    };
                    data.get_mut(at..at + 2)
                        .ok_or(ShownText::untranslated("cut off"))?
                        .copy_from_slice(&bytes);
                }
                Some(_) => return Err(ShownText::untranslated("unusual orientation field")),
                None => {
                    new = turned(1, turns, mirrored) as u16;
                    add_orientation(&mut data, start, len, little, new)?;
                }
            }
        }
        None => {
            new = turned(1, turns, mirrored) as u16;
            let mut app1 = vec![0xff, 0xe1, 0, 34];
            app1.extend(b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01");
            app1.extend(new.to_be_bytes());
            app1.extend([0, 0, 0, 0, 0, 0]);
            // After a JFIF segment if there is one, else right after the start marker.
            let at = match segments.first() {
                Some(&(0xe0, start, len)) => start + len,
                _ => 2,
            };
            // A JFIF segment longer than the file: cut off.
            if at > data.len() {
                return Err(ShownText::untranslated("cut off"));
            }
            data.splice(at..at, app1);
        }
    }
    // Lightroom and digiKam write one there too, and programs that read it first would else turn
    // the photo the old way.
    if let Some((segments, _)) = jpeg_segments(&data)
        && let Some(&(_, start, len)) = (segments.iter()).find(|s| {
            s.0 == 0xe1 && segment(&data, s).starts_with(b"http://ns.adobe.com/xap/1.0/\0")
        })
    {
        let end = (start + len).min(data.len());
        let how = crate::images::save::Derived::Oriented(new as u8);
        let packet = crate::metadata::xmp_packet::Packet::from_bytes(data[start..end].to_vec());
        let xmp = crate::images::save::derived_xmp(&packet, how);
        // Only the orientation's one digit changes, so the segment keeps its length.
        data[start..end].copy_from_slice(xmp.bytes_to_write());
    }
    Ok((data, new as u8))
}

/// For pixels that were turned upright, in a PNG's or WebP's block: the orientation 1, no EXIF
/// thumbnail (IFD1), which of a crop would show the whole frame, and the pixel sizes the block has
/// set to `size`, the copy's own. Every copy goes through here, upright or not
/// (`save::Derived::Turned` and `Copy`). A block without the field is left as it is, and so is one
/// without a TIFF header, as no program finds an orientation in it.
pub fn set_upright(block: &mut [u8], size: (u32, u32)) -> Result<(), ShownText> {
    let Some((t, ifd0, exif, _)) = ifds(block) else {
        return Ok(());
    };
    // A size that does not fit the field's type is left as it was.
    let sizes: Vec<(usize, Vec<u8>)> = [(0xa002, size.0), (0xa003, size.1)]
        .into_iter()
        .filter_map(|(tag, value)| {
            let e = find(&exif, tag).filter(|e| e.count == 1)?;
            let bytes = match (e.field_type, t.is_little_endian) {
                (SHORT, true) => u16::try_from(value).ok()?.to_le_bytes().to_vec(),
                (SHORT, false) => u16::try_from(value).ok()?.to_be_bytes().to_vec(),
                (LONG, true) => value.to_le_bytes().to_vec(),
                (LONG, false) => value.to_be_bytes().to_vec(),
                _ => return None,
            };
            Some((e.value_offset, bytes))
        })
        .collect();
    let found = find(&ifd0, ORIENTATION);
    if found.is_some_and(|e| e.field_type != SHORT) {
        return Err(ShownText::untranslated("unusual orientation field"));
    }
    // Offsets count from the TIFF header, after any "Exif\0\0" before it.
    let head = block.len() - t.data.len();
    let little = t.is_little_endian;
    clear_thumbnail(block);
    for (at, bytes) in sizes {
        if let Some(field) = block.get_mut(head + at..head + at + bytes.len()) {
            field.copy_from_slice(&bytes);
        }
    }
    let Some(e) = found else {
        return Ok(());
    };
    let at = head + e.value_offset;
    let one = if little {
        1u16.to_le_bytes()
    } else {
        1u16.to_be_bytes()
    };
    block
        .get_mut(at..at + 2)
        .ok_or(ShownText::untranslated("cut off"))?
        .copy_from_slice(&one);
    Ok(())
}

/// IFD1, whose bytes are zeroed and whose pointer in IFD0 is cleared. It would show the old way up,
/// and of a crop the whole frame. It is cleared, not only unlinked, because a tool that looks for a
/// JPEG in the block would still find it. `block` may start with "Exif\0\0", and one without a TIFF
/// header is left as it is.
fn clear_thumbnail(block: &mut [u8]) {
    let Some((t, _, _, _)) = ifds(block) else {
        return;
    };
    // Offsets count from the TIFF header, after any "Exif\0\0" before it.
    let head = block.len() - t.data.len();
    let next = t
        .u32(4)
        .and_then(|o| Some(o as usize + 2 + 12 * t.u16(o as usize)? as usize));
    let thumbnail = next.and_then(|n| t.u32(n)).filter(|&o| o != 0).map(|o| {
        let ifd1 = t.ifd(o as usize);
        // A JPEG thumbnail (offset and length), or an uncompressed one's strips, each of them.
        let nth = |e: Entry, i: usize| {
            let size = if e.field_type == SHORT { 2 } else { 4 };
            t.int(Entry {
                value_offset: e.value_offset + i * size,
                ..e
            })
        };
        let parts = |at: u16, len: u16| {
            let (Some(at), Some(len)) = (find(&ifd1, at), find(&ifd1, len)) else {
                return Vec::new();
            };
            // A count from the file: no more strips than a thumbnail has room for.
            (0..(at.count.min(len.count) as usize).min(4096))
                .filter_map(|i| Some((nth(at, i)?, nth(len, i)?)))
                .collect()
        };
        [parts(0x0201, 0x0202), parts(0x0111, 0x0117)].concat()
    });
    for (at, len) in thumbnail.into_iter().flatten() {
        let start = head + at as usize;
        if let Some(bytes) = block.get_mut(start..start.saturating_add(len as usize)) {
            bytes.fill(0);
        }
    }
    if let Some(n) = next.and_then(|n| block.get_mut(head + n..head + n + 4)) {
        n.fill(0);
    }
}

/// Before its image data, and whether that was reached. `None` when a segment's length is cut off,
/// or after `MAX_JPEG_SEGMENTS` segments. Bytes between segments that are no marker, which some
/// phones and editors write, are skipped to the next 0xff, as decoders and Copy for Sharing's walk
/// (`shared_copy::walk_jpeg_segments`) skip them.
fn jpeg_segments(data: &[u8]) -> Option<(Segments, bool)> {
    let mut segments = Vec::new();
    let mut i = 2;
    while let (Some(&byte), Some(&marker)) = (data.get(i), data.get(i + 1)) {
        if byte != 0xff || marker == 0 {
            match data[i + 1..].iter().position(|&b| b == 0xff) {
                Some(next) => i += 1 + next,
                None => break,
            }
            continue;
        }
        // Fill bytes: a marker may follow any number of 0xff.
        if marker == 0xff {
            i += 1;
            continue;
        }
        if marker == 0xda {
            return Some((segments, true));
        }
        // A marker without a length, outside a scan where it does not belong.
        if (0xd0..=0xd7).contains(&marker) || marker == 0x01 {
            i += 2;
            continue;
        }
        let len = u16::from_be_bytes([*data.get(i + 2)?, *data.get(i + 3)?]) as usize;
        if segments.len() == MAX_JPEG_SEGMENTS {
            return None;
        }
        segments.push((marker, i + 4, len.saturating_sub(2)));
        i += 2 + len;
    }
    Some((segments, false))
}

/// At its first SOS marker, past the segments before it and what they hold, such as the EXIF
/// thumbnail, which is a JPEG of its own. `None` if not reached.
pub fn jpeg_scan_start(data: &[u8]) -> Option<usize> {
    let (segments, reached) = jpeg_segments(data)?;
    reached.then(|| segments.last().map_or(2, |&(_, start, len)| start + len))
}

/// The contents of the first segment before the image data that has `marker` and starts with
/// `prefix`, with where they start in `data`.
pub fn jpeg_segment_with<'a>(
    data: &'a [u8],
    marker: u8,
    prefix: &[u8],
) -> Option<(usize, &'a [u8])> {
    let (segments, _) = jpeg_segments(data)?;
    let found =
        (segments.iter()).find(|s| s.0 == marker && segment(data, s).starts_with(prefix))?;
    Some((found.1, segment(data, found)))
}

/// The extended XMP whose GUID is `guid`, joined from its parts: the rest of a packet too long for
/// one segment, whose GUID the main packet names in xmpNote:HasExtendedXMP. The XMP spec (part 3)
/// puts each part in an APP1 segment of its own, after `EXTENDED_XMP`, the GUID as 32 hex digits,
/// and the whole packet's length and the part's offset in it (4 bytes each, big-endian). The parts
/// may come in any order. `None` when a part is missing or too short, or the parts do not agree on
/// the length, or the packet is longer than `MAX_EXTENDED_XMP`.
pub fn jpeg_extended_xmp(data: &[u8], guid: &[u8]) -> Option<Vec<u8>> {
    let (segments, _) = jpeg_segments(data)?;
    let mut packet: Option<Vec<u8>> = None;
    let mut filled = Vec::new();
    for found in segments.iter().filter(|s| s.0 == 0xe1) {
        let Some(rest) = segment(data, found).strip_prefix(EXTENDED_XMP) else {
            continue;
        };
        if rest.get(..32) != Some(guid) {
            continue;
        }
        let head = rest.get(32..40)?;
        let whole = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let offset = u32::from_be_bytes([head[4], head[5], head[6], head[7]]) as usize;
        if whole > data.len() || whole > MAX_EXTENDED_XMP {
            return None;
        }
        let packet = packet.get_or_insert_with(|| vec![0; whole]);
        let part = &rest[40..];
        let end = offset.checked_add(part.len())?;
        if packet.len() != whole || end > whole {
            return None;
        }
        packet[offset..end].copy_from_slice(part);
        filled.push(offset..end);
    }
    // The parts must cover the packet with no gap between them.
    filled.sort_by_key(|part| part.start);
    let mut covered = 0;
    for part in filled {
        if part.start > covered {
            return None;
        }
        covered = covered.max(part.end);
    }
    packet.filter(|packet| covered == packet.len())
}

/// As far as `data` has them. A prefix is looked for in the segment only, not in what follows a
/// short one.
fn segment<'a>(data: &'a [u8], &(_, start, len): &(u8, usize, usize)) -> &'a [u8] {
    data.get(start..).map_or(&[], |d| &d[..len.min(d.len())])
}

/// The APP1 segment that starts with `prefix` (EXIF or XMP), from the file's first 256 KB: the
/// decoder would read the whole file, and sorting by EXIF date reads every file of the folder.
/// `Some(None)` if it has none; `None` if it is no JPEG or that part is not enough to tell, so the
/// decoder reads the whole file after all.
pub fn jpeg_app1<'a>(file: impl ImageBytes<'a>, prefix: &[u8]) -> Option<Option<Vec<u8>>> {
    let head = file.first_bytes(1 << 18).ok()?;
    if !head.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    let (segments, done) = jpeg_segments(&head)?;
    let found = segments
        .iter()
        .find(|s| s.0 == 0xe1 && segment(&head, s).starts_with(prefix));
    match found {
        Some(&(_, start, len)) => Some(Some(head.get(start..start + len)?.to_vec())),
        None => done.then_some(None),
    }
}

/// Of a classic TIFF, from the file's header and the IFD's entries alone, so a first image whose
/// pixels no decoder makes out, such as a DNG's raw sensor data, does not hide the entry. An error
/// means that the IFD could not be read or is cut short.
pub(crate) fn first_ifd_entry(
    reader: &mut (impl std::io::Read + std::io::Seek),
    tag: u16,
) -> std::io::Result<FirstIfdEntry> {
    let mut head = [0; 8];
    reader.rewind()?;
    match reader.read_exact(&mut head) {
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
            return Ok(FirstIfdEntry::NotClassicTiff);
        }
        read => read?,
    }
    let is_little_endian = match &head[..4] {
        // ORF (three kinds) and RW2 are classic TIFFs but for these header bytes.
        b"II*\0" | b"IIRO" | b"IIRS" | b"IIU\0" => true,
        b"MM\0*" | b"MMOR" => false,
        _ => return Ok(FirstIfdEntry::NotClassicTiff),
    };
    let cut_short = || std::io::Error::from(std::io::ErrorKind::UnexpectedEof);
    let header = Tiff {
        data: &head,
        is_little_endian,
    };
    let ifd_at = header.u32(4).ok_or_else(cut_short)?;
    let ifd = read_ifd(reader, ifd_at, is_little_endian)?;
    let entries = Tiff {
        data: &ifd,
        is_little_endian,
    }
    .ifd(0);
    let Some(entry) = find(&entries, tag) else {
        return Ok(FirstIfdEntry::Missing);
    };
    // A value in the entry itself has its place in the IFD read, and the IFD's in the file.
    let at = match value_is_in_the_entry(entry.field_type, entry.count) {
        true => u64::from(ifd_at) + entry.value_offset as u64,
        false => entry.value_offset as u64,
    };
    Ok(FirstIfdEntry::Found {
        field_type: entry.field_type,
        count: entry.count,
        at,
    })
}

/// The IFD as it stands in the file: its count, then the entries `Tiff::ifd` reads.
fn read_ifd(
    reader: &mut (impl std::io::Read + std::io::Seek),
    at: u32,
    is_little_endian: bool,
) -> std::io::Result<Vec<u8>> {
    let mut ifd = vec![0; 2];
    reader.seek(std::io::SeekFrom::Start(at.into()))?;
    reader.read_exact(&mut ifd)?;
    let count = Tiff {
        data: &ifd,
        is_little_endian,
    }
    .u16(0)
    .unwrap_or(0);
    ifd.resize(2 + 12 * usize::from(count).min(MAX_IFD_ENTRIES), 0);
    reader.read_exact(&mut ifd[2..])?;
    Ok(ifd)
}

/// The EXIF of a classic TIFF, as a block of its own. Its directories and their values are read
/// where they lie, never the pixels. What lies past the file's end is left out, and so are values
/// past `MAX_TIFF_EXIF`. `None` when the file is no classic TIFF, and `Some(None)` when it has no
/// EXIF.
fn tiff_exif(
    reader: &mut (impl std::io::Read + std::io::Seek),
) -> std::io::Result<Option<Option<Vec<u8>>>> {
    let unless_cut_short = |read: std::io::Result<Vec<u8>>| match read {
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(None),
        read => read.map(Some),
    };
    let mut head = vec![0; 8];
    reader.rewind()?;
    let read = reader.read_exact(&mut head).map(|()| head);
    let Some(head) = unless_cut_short(read)? else {
        return Ok(None);
    };
    let is_little_endian = match &head[..4] {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return Ok(None),
    };
    let header = Tiff {
        data: &head,
        is_little_endian,
    };
    let mut dirs: [NewIfd; 5] = Default::default();
    // Where IFD0, Exif, GPS and Interop lie. Each is named by one before it.
    let mut places = [header.u32(4), None, None, None];
    let mut left = MAX_TIFF_EXIF;
    for i in 0..places.len() {
        let Some(at) = places[i] else { continue };
        let Some(ifd) = unless_cut_short(read_ifd(reader, at, is_little_endian))? else {
            continue;
        };
        let t = Tiff {
            data: &ifd,
            is_little_endian,
        };
        for (tag, e) in t.ifd(0) {
            match (i, tag) {
                (0, EXIF_IFD) => places[1] = t.int(e),
                (0, GPS_IFD) => places[2] = t.int(e),
                (1, INTEROP_IFD) => places[3] = t.int(e),
                _ => {}
            }
            let is_pointer = [EXIF_IFD, GPS_IFD, INTEROP_IFD].contains(&tag);
            let is_left_out = i < 2
                && (PIXEL_FIELDS.contains(&tag)
                    || DNG_FIELDS.contains(&tag)
                    || NOT_EXIF_OF_A_TIFF.contains(&tag));
            let len = type_size(e.field_type).saturating_mul(e.count as usize);
            // A copy refuses one of another type, and the image crate reads it by itself.
            let is_odd = tag == ORIENTATION && e.field_type != SHORT;
            if is_pointer || is_left_out || is_odd || len > left {
                continue;
            }
            let value = if value_is_in_the_entry(e.field_type, e.count) {
                ifd.get(e.value_offset..e.value_offset + len)
                    .map(<[u8]>::to_vec)
            } else {
                let mut value = vec![0; len];
                reader.seek(std::io::SeekFrom::Start(e.value_offset as u64))?;
                unless_cut_short(reader.read_exact(&mut value).map(|()| value))?
            };
            if let Some(value) = value {
                left -= len;
                dirs[i].push((tag, e.field_type, e.count, value));
            }
        }
    }
    Ok(Some(write_block(is_little_endian, dirs, None)))
}

/// A copy of IFD0 with the field is put at the end of the block and the header pointed at it.
/// Everything else stays where it is, so no other offset changes.
fn add_orientation(
    data: &mut Vec<u8>,
    start: usize,
    len: usize,
    little: bool,
    value: u16,
) -> Result<(), ShownText> {
    let tiff = start + 6;
    let p16 = |v: u16| {
        if little {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    };
    let p32 = |v: u32| {
        if little {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    };
    // Read inside the EXIF block only: an offset past it would copy the picture as fields.
    let block = data
        .get(..start + len)
        .ok_or(ShownText::untranslated("cut off"))?;
    let read = Tiff {
        data: block,
        is_little_endian: little,
    };
    let ifd = tiff
        + read
            .u32(tiff + 4)
            .ok_or(ShownText::untranslated("cut off"))? as usize;
    let n = read.u16(ifd).ok_or(ShownText::untranslated("cut off"))? as usize;
    let entries = block
        .get(ifd + 2..ifd + 2 + 12 * n)
        .ok_or(ShownText::untranslated("cut off"))?;
    let mut list: Vec<Vec<u8>> = entries.chunks(12).map(<[u8]>::to_vec).collect();
    let next = block
        .get(ifd + 2 + 12 * n..ifd + 6 + 12 * n)
        .ok_or(ShownText::untranslated("cut off"))?
        .to_vec();
    let mut entry = Vec::new();
    entry.extend(p16(ORIENTATION));
    entry.extend(p16(SHORT));
    entry.extend(p32(1));
    entry.extend(p16(value));
    entry.extend([0, 0]);
    list.push(entry);
    // Fields are sorted by tag.
    list.sort_by_key(|e| {
        Tiff {
            data: e,
            is_little_endian: little,
        }
        .u16(0)
        .unwrap_or(0)
    });
    let tiff_len = len - 6;
    let mut added = vec![0; tiff_len % 2]; // word aligned
    let new_ifd = (tiff_len + added.len()) as u32;
    added.extend(p16(list.len() as u16));
    added.extend(list.concat());
    added.extend(next);
    let seg_len = len + 2 + added.len();
    if seg_len > 0xffff {
        return Err(ShownText::untranslated("EXIF block too large"));
    }
    data.splice(start + len..start + len, added);
    data[start - 2..start].copy_from_slice(&(seg_len as u16).to_be_bytes());
    data[tiff + 4..tiff + 8].copy_from_slice(&p32(new_ifd));
    Ok(())
}

/// As the panel, the date sort and a copy read it. `Ok(None)` when the file has none, is of a
/// format whose EXIF Glimt does not read, or is too large to be read whole where its block is, as
/// such a file has no block a copy could keep. An error means that the file or its metadata could
/// not be read, so that a copy is not written without it as if it had none.
fn read_exif_block<'a>(file: impl ImageBytes<'a>) -> std::io::Result<Option<Vec<u8>>> {
    match read_exif_block_up_to_the_cap(file) {
        Err(e) if e.kind() == std::io::ErrorKind::FileTooLarge => Ok(None),
        read => read,
    }
}

/// With an error of the kind `FileTooLarge` when the file is too large to be read whole where its
/// block is.
fn read_exif_block_up_to_the_cap<'a>(
    file: impl ImageBytes<'a>,
) -> std::io::Result<Option<Vec<u8>>> {
    let path = file.path();
    // A RAW or HEIC whose EXIF is not in its first MB, or a JPEG under another name, is read whole,
    // by several threads at once in the sort by date and the "exif:" search.
    let _job = crate::images::decode::start_decode_job();
    if crate::support::file_kinds::has_ext(path, crate::support::file_kinds::RAW_EXTS) {
        return crate::images::raw::exif(file);
    }
    #[cfg(feature = "jxl")]
    if crate::support::file_kinds::has_ext(path, crate::support::file_kinds::JXL_EXTS) {
        let mut dec = jxl_oxide::integration::JxlDecoder::new(file.open_reader()?)
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        return block_from_decoder(file, &mut dec);
    }
    // HEIC and AVIF keep the EXIF block as an item of its own, "Exif\0\0" and a TIFF header. It is
    // usually in the first MB. A MB of it is read at most.
    if crate::support::file_kinds::is_heif(path) {
        let find = |data: &[u8]| {
            let at = (data.windows(8))
                .position(|w| w.starts_with(b"Exif\0\0") && matches!(&w[6..], b"II" | b"MM"))?;
            Some(data[at..data.len().min(at + (1 << 20))].to_vec())
        };
        let head = file.first_bytes(1 << 20)?;
        // Found too near the head's end, it may be cut short (EXIF blocks reach 64 KB).
        let whole = head.len() < 1 << 20;
        let in_head = find(&head).filter(|e| whole || e.len() > 1 << 16);
        // Read whole only when the head was not all of it, and never more than a decode would.
        return match (in_head, whole) {
            (Some(exif), _) => Ok(Some(exif)),
            (None, true) => Ok(None),
            (None, false) => Ok(find(&file.all_bytes()?)),
        };
    }
    if crate::support::file_kinds::is_jpeg(path)
        && let Some(exif) = jpeg_app1(file, b"Exif\0\0")
    {
        return Ok(exif);
    }
    // Once, by the png crate, as the date sort and the search read every PNG of a folder: the image
    // crate would open one without an eXIf chunk a second time for its text. One the png crate
    // cannot read is read again below, which tells why.
    if crate::support::file_kinds::has_ext(path, &["png"])
        && let Ok(exif) = png_exif(file)
    {
        return Ok(exif);
    }
    // Also of one whose pixels no decoder here reads, and without opening it twice.
    if crate::support::file_kinds::has_ext(path, crate::support::file_kinds::TIFF_LIKE)
        && let Some(exif) = tiff_exif(&mut file.open_reader()?)?
    {
        return Ok(exif);
    }
    let reader = file.image_reader()?;
    let mut dec = match reader.into_decoder() {
        Ok(dec) => dec,
        Err(image::ImageError::IoError(e)) => return Err(e),
        // A format the image crate does not decode, such as an SVG or a video, has no EXIF that
        // Glimt reads.
        Err(_) => return Ok(None),
    };
    block_from_decoder(file, &mut dec)
}

/// What a file made from the image keeps of it (`how`), read as the panel reads it, so a copy of a
/// HEIC, AVIF, JPEG XL or RAW photo keeps the EXIF the panel shows. It is a bare TIFF block,
/// because a JPEG's encoder puts its own "Exif\0\0" before it and a PNG's eXIf chunk must start
/// with the TIFF header. A turned image keeps the rest of its block whole, because it is the user's
/// own file and a cut would lose what lies past the values it follows, such as a SubIFDs directory
/// or a maker note's data. A copy is cut (`derived_block`). A copy for sharing gets the whole
/// block, because it takes only the tags the user keeps into a block made new (`shared_block`).
/// `Ok(None)` when there is no block, and an error when it could not be read.
pub fn derived<'a>(
    file: impl ImageBytes<'a>,
    how: crate::images::save::Derived,
) -> std::io::Result<Option<Vec<u8>>> {
    Ok(read_exif_block(file)?.and_then(|raw| derived_of(&raw, how)))
}

/// `None` for a block without a TIFF header.
pub fn derived_of(raw: &[u8], how: crate::images::save::Derived) -> Option<Vec<u8>> {
    match how {
        crate::images::save::Derived::Copy => derived_block(raw),
        _ => Some(ifds(raw)?.0.data.to_vec()),
    }
}

/// What a copy keeps: a bare TIFF block of the directories that IFD0, Exif, GPS and Interop are and
/// the values they name, without the fields of the stored pixels (`drop_pixel_fields`), the
/// thumbnail (IFD1), a RAW's or HEIC's picture after the block and the pictures inside it
/// (`clear_pictures`), as each may show what a crop took away. Its header is a TIFF's, also from an
/// ORF or RW2, whose own exiv2 refuses in a copy. The values stay where they are, because a Canon's
/// maker note points at offsets in the block. `None` for a block without a TIFF header.
fn derived_block(raw: &[u8]) -> Option<Vec<u8>> {
    let mut data = ifds(raw)?.0.data.to_vec();
    // Before `drop_pixel_fields` clears the pointer that finds it. Where IFD1 and the thumbnail lie
    // before the end of IFD0, as after `add_orientation`, the cut below keeps their bytes.
    clear_thumbnail(&mut data);
    drop_pixel_fields(&mut data);
    let (t, ifd0, exif, gps) = ifds(&data)?;
    let offset = |ifd: &Ifd, tag| Some(t.int(find(ifd, tag)?)? as usize);
    let interop_at = offset(&exif, INTEROP_IFD);
    let interop = interop_at.map(|at| t.ifd(at)).unwrap_or_default();
    let dirs = [
        (t.u32(4).map(|at| at as usize), &ifd0),
        (offset(&ifd0, EXIF_IFD), &exif),
        (offset(&ifd0, GPS_IFD), &gps),
        (interop_at, &interop),
    ];
    let mut kept = Vec::new();
    for (at, ifd) in dirs {
        let Some(at) = at else { continue };
        let n = t.u16(at).unwrap_or(0) as usize;
        kept.push(at..at.saturating_add(6 + 12 * n));
        kept.extend(ifd.iter().map(|(_, e)| {
            let len = type_size(e.field_type).saturating_mul(e.count as usize);
            e.value_offset..e.value_offset.saturating_add(len)
        }));
    }
    let end = kept.iter().map(|part| part.end).max().unwrap_or(0).max(8);
    let mut block = t.data[..end.min(t.data.len())].to_vec();
    let magic = match t.is_little_endian {
        true => 42u16.to_le_bytes(),
        false => 42u16.to_be_bytes(),
    };
    block.get_mut(2..4)?.copy_from_slice(&magic);
    clear_pictures(&mut block, kept);
    Some(block)
}

/// Zeroes what may be a picture in a block whose directories and values lie at `kept`: all that
/// lies between them, such as an uncompressed thumbnail or the photo itself, and each JPEG in a
/// value, such as the preview in a Nikon's maker note. That one goes to the last end marker in the
/// value, as it may hold a thumbnail with an end of its own, or to the end of a value whose last
/// JPEG was cut, as `raw::exif` reads only the start of a file.
fn clear_pictures(block: &mut [u8], mut kept: Vec<std::ops::Range<usize>>) {
    kept.sort_by_key(|part| part.start);
    // Those that overlap as one, so that a broken block's bytes are read once.
    kept.dedup_by(|part, before| {
        let overlaps = part.start < before.end;
        if overlaps {
            before.end = before.end.max(part.end);
        }
        overlaps
    });
    let len = block.len();
    let mut end = 8.min(len);
    for part in kept {
        let (start, part_end) = (part.start.min(len), part.end.min(len));
        if let Some(gap) = block.get_mut(end..start) {
            gap.fill(0);
        }
        end = part_end.max(end);
        let value = &mut block[start..part_end.max(start)];
        if let Some(at) = jpeg_start(value) {
            let picture = &mut value[at..];
            let last_end = picture.windows(2).rposition(|w| w == [0xff, 0xd9]);
            let picture_end = last_end.map_or(picture.len(), |end| end + 2);
            let is_cut = part.end > len || jpeg_start(&picture[picture_end..]).is_some();
            let picture_end = if is_cut { picture.len() } else { picture_end };
            picture[..picture_end].fill(0);
        }
    }
}

/// Where the first JPEG in `value` starts. The preview of some Minolta cameras has another first
/// byte than 0xff, and exiftool knows it, as here, by the quantization table that follows.
fn jpeg_start(value: &[u8]) -> Option<usize> {
    (0..value.len()).find(|&at| {
        value[at..].starts_with(&[0xff, 0xd8, 0xff])
            || value[at + 1..].starts_with(&[0xd8, 0xff, 0xdb])
    })
}

/// `block` written new without the maker note and the thumbnail, for a JPEG that has no room for
/// them. `None` for a block without a TIFF header or with nothing else in it.
pub fn without_maker_note(block: &[u8]) -> Option<Vec<u8>> {
    let maker_note = shared_tag_name("Exif", MAKER_NOTE);
    let keeps = |name: &str| name != maker_note && name != EXIF_THUMBNAIL;
    shared_block(block, &keeps, false)
}

/// From IFD0 of the bare TIFF block `data` (`PIXEL_FIELDS`, `DNG_FIELDS`), as a copy of a RAW would
/// otherwise say it had the RAW's size, strips and SubIFDs. The entries kept move up, and the space
/// left, with the pointer to IFD1, is cleared. A directory that runs past the block is left as it
/// is.
fn drop_pixel_fields(data: &mut [u8]) {
    let Some((t, _, _, _)) = ifds(data) else {
        return;
    };
    let (little, at) = (t.is_little_endian, t.u32(4).unwrap_or(0) as usize);
    let n = t.u16(at).unwrap_or(0) as usize;
    let Some(entries) = data.get_mut(at..at.saturating_add(6 + 12 * n)) else {
        return;
    };
    let tag = |e: &[u8]| match little {
        true => u16::from_le_bytes([e[0], e[1]]),
        false => u16::from_be_bytes([e[0], e[1]]),
    };
    let kept: Vec<u8> = (entries[2..2 + 12 * n].chunks(12))
        .filter(|e| !PIXEL_FIELDS.contains(&tag(e)) && !DNG_FIELDS.contains(&tag(e)))
        .flatten()
        .copied()
        .collect();
    let count = (kept.len() / 12) as u16;
    entries[..2].copy_from_slice(&match little {
        true => count.to_le_bytes(),
        false => count.to_be_bytes(),
    });
    entries[2..].fill(0);
    entries[2..2 + kept.len()].copy_from_slice(&kept);
}

/// In Copy for Sharing: the tag's name in the EXIF window, or else its directory `dir` ("Image",
/// "Exif" or "GPS") and its number, so a tag without a name can still be left out.
fn shared_tag_name(dir: &str, tag: u16) -> String {
    tag_name(dir == "GPS", tag).map_or_else(|| format!("{dir} 0x{tag:04x}"), str::to_owned)
}

/// Of the word `stored` in the file of the last choice (`LeftOut`). A tag without a name is stored
/// as its directory and number, such as "Exif 0xa460". When a later Glimt gives that tag a name in
/// `tag_name`, the stored number still means the same tag, so a tag the user left out is not kept
/// unseen. Every other word is returned as it is.
pub fn shared_tag_name_now(stored: &str) -> String {
    let named = stored.split_once(" 0x").and_then(|(dir, number)| {
        let dir = ["Image", "Exif", "GPS"].into_iter().find(|d| *d == dir)?;
        let is_hex = number.len() == 4 && number.bytes().all(|b| b.is_ascii_hexdigit());
        let tag = u16::from_str_radix(number, 16).ok().filter(|_| is_hex)?;
        Some(shared_tag_name(dir, tag))
    });
    named.unwrap_or_else(|| stored.to_owned())
}

/// Each name of `tag_name`, and in each directory one name of the form a tag without a name gets
/// (`shared_tag_name`). The file of the last choice holds them, so src/frozen-1.0.txt pins them.
#[cfg(test)]
pub(crate) fn every_shared_tag_name() -> Vec<String> {
    let mut names = Vec::new();
    for dir in ["Image", "Exif", "GPS"] {
        let all = (0..=u16::MAX).map(|tag| shared_tag_name(dir, tag));
        let (unnamed, named): (Vec<String>, Vec<String>) = all.partition(|n| n.contains(" 0x"));
        names.extend(named);
        names.extend(unnamed.last().cloned());
    }
    names.sort();
    names.dedup();
    names
}

/// Also after Remove All. The orientation keeps a photo upright, and the colour space says that a
/// photo without a profile is Adobe RGB, so both decide how the copy looks.
fn is_always_shared(dir: &str, tag: u16) -> bool {
    (dir == "Image" && tag == ORIENTATION) || (dir == "Exif" && tag == 0xa001)
}

/// The tags of IFD0, Exif and GPS that a copy for sharing can take, each with its directory's name.
/// The pointers to the other directories are not tags of their own, and IFD0's fields of the stored
/// pixels (`PIXEL_FIELDS`, `DNG_FIELDS`) are in no copy.
fn shareable<'a>(
    ifd0: &'a Ifd,
    exif: &'a Ifd,
    gps: &'a Ifd,
) -> impl Iterator<Item = (&'static str, u16, Entry)> + 'a {
    let dirs = [("Image", ifd0), ("Exif", exif), ("GPS", gps)];
    dirs.into_iter().flat_map(|(dir, ifd)| {
        (ifd.iter())
            .filter(move |(tag, _)| {
                let pointer = dir != "GPS" && matches!(*tag, EXIF_IFD | GPS_IFD | INTEROP_IFD);
                let pixels =
                    dir == "Image" && (PIXEL_FIELDS.contains(tag) || DNG_FIELDS.contains(tag));
                !pointer && !pixels
            })
            .map(move |&(tag, e)| (dir, tag, e))
    })
}

/// The JPEG that IFD1 points at, or `None` when there is none or it lies past the block.
fn exif_thumbnail<'a>(t: &Tiff<'a>) -> Option<&'a [u8]> {
    let ifd0 = t.u32(4)? as usize;
    let ifd1 = t.u32(ifd0 + 2 + 12 * t.u16(ifd0)? as usize)? as usize;
    if ifd1 == 0 {
        return None;
    }
    let ifd1 = t.ifd(ifd1);
    let at = t.int(find(&ifd1, 0x0201)?)? as usize;
    let len = t.int(find(&ifd1, 0x0202)?)? as usize;
    t.data.get(at..at.checked_add(len)?)
}

/// Of the tags that Copy for Sharing can leave out, and `EXIF_THUMBNAIL` when the block has one.
/// The tags every copy keeps (`is_always_shared`) are not among them. Nothing for a block without a
/// TIFF header.
pub fn shared_tag_names(raw: &[u8]) -> Vec<String> {
    let Some((t, ifd0, exif, gps)) = ifds(raw) else {
        return Vec::new();
    };
    let mut names: Vec<String> = shareable(&ifd0, &exif, &gps)
        .filter(|&(dir, tag, _)| !is_always_shared(dir, tag))
        .map(|(dir, tag, _)| shared_tag_name(dir, tag))
        .collect();
    if exif_thumbnail(&t).is_some() {
        names.push(EXIF_THUMBNAIL.into());
    }
    names
}

/// A new EXIF block for a copy for sharing, of the tags of `raw` that `keeps` keeps by their names
/// (`shared_tag_name`), and always the orientation, the colour space and the Interop directory's
/// index and version, which decide how the image looks. Its other entries are not taken, as a
/// crafted one could point at the GPS directory's values. Each value is copied on its own, so the
/// bytes of a tag left out cannot linger in the block. It is written in `raw`'s byte order, so the
/// values are copied as they are. The thumbnail (IFD1) is in it only when `keeps` keeps
/// `EXIF_THUMBNAIL`. With `keeps_hdr_headroom`, a maker note left out of an iPhone's photo is
/// written new with only its HDR headroom and gain (`apple_hdr_maker_note`), which its gain map
/// needs. `None` when `raw` has no TIFF header or nothing is kept.
/// shortcut: a kept MakerNote moves to where the new block puts it, so a maker note that points at
/// offsets from the TIFF header (Canon) loses them, as in every tool that writes a new block; move
/// its offsets too if users need a maker note kept whole.
pub fn shared_block(
    raw: &[u8],
    keeps: &dyn Fn(&str) -> bool,
    keeps_hdr_headroom: bool,
) -> Option<Vec<u8>> {
    let (t, ifd0, exif, gps) = ifds(raw)?;
    // The value bytes taken so far. A real block holds no more of them than its own size, but a
    // crafted one can name one large value from every entry, which would fill memory if each were
    // copied. Such a block is refused whole.
    let taken = std::cell::Cell::new(0usize);
    let value = |e: &Entry| {
        let len = type_size(e.field_type).checked_mul(e.count as usize)?;
        let bytes = t
            .data
            .get(e.value_offset..e.value_offset.checked_add(len)?)?;
        taken.set(taken.get().saturating_add(len));
        (taken.get() <= t.data.len()).then(|| bytes.to_vec())
    };
    let mut dirs: [NewIfd; 5] = Default::default();
    let mut seen = std::collections::HashSet::new();
    for (dir, tag, e) in shareable(&ifd0, &exif, &gps) {
        // A tag named twice is taken once, the first time, as the reader takes it (`find`).
        if !seen.insert((dir, tag)) {
            continue;
        }
        if is_always_shared(dir, tag) || keeps(&shared_tag_name(dir, tag)) {
            let at = ["Image", "Exif", "GPS"]
                .iter()
                .position(|d| *d == dir)
                .unwrap_or(0);
            dirs[at].extend(value(&e).map(|v| (tag, e.field_type, e.count, v)));
        } else if keeps_hdr_headroom
            && dir == "Exif"
            && tag == MAKER_NOTE
            && !dirs[1].iter().any(|kept| kept.0 == MAKER_NOTE)
        {
            let maker_note = value(&e).and_then(|v| apple_hdr_maker_note(&v));
            dirs[1].extend(maker_note.map(|v| (tag, UNDEFINED, v.len() as u32, v)));
        }
    }
    let interop = find(&exif, INTEROP_IFD).and_then(|e| t.int(e));
    for (tag, e) in interop.map(|at| t.ifd(at as usize)).unwrap_or_default() {
        // The index ("R98", "R03") and the version ("0100") are four bytes each.
        let value = value(&e).filter(|v| matches!(tag, 0x0001 | 0x0002) && v.len() <= 4);
        dirs[3].extend(value.map(|v| (tag, e.field_type, e.count, v)));
    }
    if taken.get() > t.data.len() {
        return None;
    }
    let thumbnail = keeps(EXIF_THUMBNAIL).then(|| exif_thumbnail(&t)).flatten();
    write_block(t.is_little_endian, dirs, thumbnail)
}

/// Only the HDR headroom and gain (`APPLE_HDR_TAGS`) of `maker_note`. Chrome and Apple read them to
/// show the photo's HDR gain map, and they are numbers that say nothing of the place, the camera or
/// the owner. `None` when `maker_note` is no iPhone's or has no HDR headroom.
fn apple_hdr_maker_note(maker_note: &[u8]) -> Option<Vec<u8>> {
    if !maker_note.starts_with(APPLE_MAKER_NOTE_HEADER) {
        return None;
    }
    let t = Tiff {
        data: maker_note,
        is_little_endian: false,
    };
    let mut kept: Vec<(u16, &[u8])> = Vec::new();
    for (tag, e) in t.ifd(APPLE_MAKER_NOTE_HEADER.len()) {
        // A crafted note may name a tag twice; the first is taken, as Chrome takes it.
        let is_new = !kept.iter().any(|(seen, _)| *seen == tag);
        if is_new
            && APPLE_HDR_TAGS.contains(&tag)
            && (e.field_type, e.count) == (SRATIONAL, 1)
            && let Some(value) = maker_note.get(e.value_offset..e.value_offset.saturating_add(8))
        {
            kept.push((tag, value));
        }
    }
    if !kept.iter().any(|(tag, _)| *tag == APPLE_HDR_TAGS[0]) {
        return None;
    }
    kept.sort_by_key(|(tag, _)| *tag);
    let values_at = APPLE_MAKER_NOTE_HEADER.len() + 2 + 12 * kept.len() + 4;
    let mut out = APPLE_MAKER_NOTE_HEADER.to_vec();
    out.extend((kept.len() as u16).to_be_bytes());
    for (i, (tag, _)) in kept.iter().enumerate() {
        out.extend(tag.to_be_bytes());
        out.extend(SRATIONAL.to_be_bytes());
        out.extend(1u32.to_be_bytes());
        out.extend(((values_at + 8 * i) as u32).to_be_bytes());
    }
    out.extend([0; 4]);
    kept.iter().for_each(|(_, value)| out.extend(*value));
    Some(out)
}

/// One TIFF block of `parts`, each a block of its own whose first directory is IFD0, the Exif or
/// the GPS one, in this order. `None` when there is nothing in them.
pub fn block_of_directories(parts: [Option<&[u8]>; 3]) -> Option<Vec<u8>> {
    let mut dirs: [NewIfd; 5] = Default::default();
    let mut order = None;
    for (dir, part) in dirs.iter_mut().zip(parts) {
        let Some((t, ifd, ..)) = part.and_then(ifds) else {
            continue;
        };
        // The values are copied as they are, so all have the first one's byte order.
        if *order.get_or_insert(t.is_little_endian) != t.is_little_endian {
            continue;
        }
        // A crafted block could name one large value from every entry.
        let mut left = t.data.len();
        for (tag, e) in ifd {
            let len = type_size(e.field_type).saturating_mul(e.count as usize);
            // A pointer to another directory holds nowhere else.
            if len > left || [EXIF_IFD, GPS_IFD, INTEROP_IFD].contains(&tag) {
                continue;
            }
            left -= len;
            let value = t
                .data
                .get(e.value_offset..e.value_offset.saturating_add(len));
            dir.extend(value.map(|v| (tag, e.field_type, e.count, v.to_vec())));
        }
    }
    write_block(order?, dirs, None)
}

/// A TIFF block of the directories `dirs` (IFD0, Exif, GPS, Interop and IFD1, whose entries are
/// made here for `thumbnail`), in the byte order `little` says. The pointers between them are added
/// for the directories that have entries. The directories come one after the other from byte 8, and
/// the values longer than four bytes after them, the thumbnail first. `None` when there is nothing
/// to write.
fn write_block(little: bool, mut dirs: [NewIfd; 5], thumbnail: Option<&[u8]>) -> Option<Vec<u8>> {
    let p16 = |v: u16| {
        if little {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    };
    let p32 = |v: u32| {
        if little {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    };
    if let Some(jpeg) = thumbnail {
        // The thumbnail's offset is set below, where the values start.
        dirs[4] = vec![
            (0x0103, SHORT, 1, p16(6).to_vec()),
            (0x0201, LONG, 1, vec![0; 4]),
            (0x0202, LONG, 1, p32(jpeg.len() as u32).to_vec()),
        ];
    }
    for (from, to, tag) in [(3, 1, INTEROP_IFD), (1, 0, EXIF_IFD), (2, 0, GPS_IFD)] {
        if !dirs[from].is_empty() {
            dirs[to].push((tag, LONG, 1, vec![0; 4]));
        }
    }
    if dirs.iter().all(Vec::is_empty) {
        return None;
    }
    dirs.iter_mut().for_each(|d| d.sort_by_key(|e| e.0));
    // Where each directory starts. IFD0 is always there, and the others only with entries.
    let mut offsets = [0u32; 5];
    let mut end = 8;
    for (i, d) in dirs.iter().enumerate() {
        if i == 0 || !d.is_empty() {
            offsets[i] = end as u32;
            end += 2 + 12 * d.len() + 4;
        }
    }
    let mut values = thumbnail.map(<[u8]>::to_vec).unwrap_or_default();
    let set = |d: &mut NewIfd, tag: u16, v: u32| {
        (d.iter_mut().filter(|e| e.0 == tag)).for_each(|e| e.3 = p32(v).to_vec())
    };
    set(&mut dirs[4], 0x0201, end as u32);
    set(&mut dirs[1], INTEROP_IFD, offsets[3]);
    set(&mut dirs[0], EXIF_IFD, offsets[1]);
    set(&mut dirs[0], GPS_IFD, offsets[2]);
    let mut out = if little {
        b"II*\0".to_vec()
    } else {
        b"MM\0*".to_vec()
    };
    out.extend(p32(8));
    for (i, d) in dirs.iter().enumerate() {
        if i != 0 && d.is_empty() {
            continue;
        }
        out.extend(p16(d.len() as u16));
        for (tag, kind, count, value) in d {
            out.extend(p16(*tag));
            out.extend(p16(*kind));
            out.extend(p32(*count));
            if value.len() <= 4 {
                out.extend(value);
                out.extend(&[0, 0, 0, 0][value.len()..]);
            } else {
                // Values start on an even offset, as TIFF asks.
                values.extend(vec![0; values.len() % 2]);
                out.extend(p32((end + values.len()) as u32));
                values.extend(value);
            }
        }
        // IFD0 leads to IFD1, the thumbnail's directory, when there is one.
        let next = if i == 0 { offsets[4] } else { 0 };
        out.extend(p32(next));
    }
    out.extend(values);
    Some(out)
}

/// Of the images that the index of an MPF segment names (a phone's second image or gain map after
/// the main one), by `by` bytes, and the size of the first, the main image, is set to `first_size`.
/// In a copy for sharing that keeps them, the metadata before the main image changed, while the
/// images after it are copied as they are. `mpf` is the segment's contents, from "MPF\0". `None`,
/// with nothing changed, when its index cannot be read.
pub fn shift_mp_offsets(mpf: &mut [u8], by: i64, first_size: u32) -> Option<()> {
    let (start, n, little) = mp_index(mpf)?;
    let index = mpf.get_mut(start..start.checked_add(16 * n)?)?;
    let read = |b: &[u8]| {
        let b = [b[0], b[1], b[2], b[3]];
        if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }
    };
    let write = |v: u32| {
        if little {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    };
    // The new offsets are found first, so an index that cannot take them is left as it was.
    let mut moved = Vec::with_capacity(n);
    for entry in index.chunks(16).skip(1) {
        let offset = read(&entry[8..12]);
        moved.push(match offset {
            0 => 0,
            _ => u32::try_from(offset as i64 + by).ok()?,
        });
    }
    for (i, entry) in index.chunks_mut(16).enumerate() {
        match i {
            0 => entry[4..8].copy_from_slice(&write(first_size)),
            _ => entry[8..12].copy_from_slice(&write(moved[i - 1])),
        }
    }
    Some(())
}

/// Where the index starts in `mpf` (the segment's contents, from "MPF\0"), how many entries of 16
/// bytes it has, and whether they are little-endian. `None` when it cannot be read.
fn mp_index(mpf: &[u8]) -> Option<(usize, usize, bool)> {
    let (t, ifd0, _, _) = ifds(mpf.get(4..)?)?;
    let e = find(&ifd0, 0xb002).filter(|e| e.field_type == UNDEFINED)?;
    Some((
        4 + e.value_offset,
        e.count as usize / 16,
        t.is_little_endian,
    ))
}

/// One for each image that the index of `mpf` (the segment's contents, from "MPF\0") names: its
/// attribute, its size, and its offset from the segment's TIFF header, which is 0 for the main
/// image. `None` when the index cannot be read.
pub fn mp_entries(mpf: &[u8]) -> Option<Vec<[u32; 3]>> {
    let (start, n, little) = mp_index(mpf)?;
    let index = mpf.get(start..start.checked_add(16 * n)?)?;
    let read = |b: &[u8]| {
        let b = [b[0], b[1], b[2], b[3]];
        if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }
    };
    let entries = index.chunks(16);
    Some(
        entries
            .map(|e| [read(&e[..4]), read(&e[4..8]), read(&e[8..12])])
            .collect(),
    )
}

/// Through `dec`, the image crate's decoder of `file`. A PNG keeps EXIF in an eXIf chunk, which the
/// decoder reads, or in a text chunk (`png_exif`). A TIFF's is read by `tiff_exif`. This is the one
/// reader of an EXIF block the image crate decodes, so the panel, the date sort and a copy or
/// turned file all see the same.
/// `Ok(None)` when there is none, and an error when it could not be read.
pub fn block_from_decoder<'a>(
    file: impl ImageBytes<'a>,
    dec: &mut impl image::ImageDecoder,
) -> std::io::Result<Option<Vec<u8>>> {
    let exif = dec.exif_metadata().map_err(std::io::Error::other)?;
    match exif {
        None if crate::support::file_kinds::has_ext(file.path(), &["png"]) => {
            match png_exif(file) {
                // A file named .png that the decoder read as another format holds no PNG chunks.
                Err(e) if e.kind() == std::io::ErrorKind::InvalidData => Ok(None),
                read => read,
            }
        }
        None if crate::support::file_kinds::has_ext(
            file.path(),
            crate::support::file_kinds::TIFF_LIKE,
        ) =>
        {
            Ok(tiff_exif(&mut file.open_reader()?)?.flatten())
        }
        exif => Ok(exif),
    }
}

/// The orientation that the image `dec` decodes is turned upright by: the decoder's own, or else
/// the one in `exif`, the block `block_from_decoder` read of it. It is the one reader of it, so the
/// view, a turned or copied file and the info panel agree. The decoder finds none in a PNG's text
/// chunk, nor in an EXIF block that starts with "Exif\0\0", as some programs write a WebP's. The
/// caller reads `exif` once for this and its other uses, because for a PNG without an eXIf chunk
/// `block_from_decoder` opens the file again.
pub fn stored_orientation(dec: &mut impl image::ImageDecoder, exif: Option<&[u8]>) -> Orientation {
    let own = dec.orientation().unwrap_or(Orientation::NoTransforms);
    if own != Orientation::NoTransforms {
        return own;
    }
    exif.and_then(orientation).unwrap_or(own)
}

/// With the png crate: its eXIf chunk, or else the text chunk that exiv2 (digiKam, GIMP) and older
/// ImageMagick write, named "Raw profile type exif" or "Raw profile type APP1", plain, compressed
/// (zTXt) or international (iTXt). `Ok(None)` for a PNG without one, and an error of the kind
/// `InvalidData` when the file is no PNG the crate reads.
fn png_exif<'a>(file: impl ImageBytes<'a>) -> std::io::Result<Option<Vec<u8>>> {
    // shortcut: only the text before the pixels is read, where exiv2 and ImageMagick put it,
    // so the panel and the date sort do not read a whole PNG; read the chunks after IDAT too if
    // users miss EXIF there. A turn or copy reads them all (`png_metadata`), as it drops them.
    const KEYS: [&[u8]; 2] = [b"Raw profile type exif", b"Raw profile type APP1"];
    let reader = png::Decoder::new(file.open_reader()?)
        .read_info()
        .map_err(|e| match e {
            png::DecodingError::IoError(e) => e,
            e => std::io::Error::new(std::io::ErrorKind::InvalidData, e),
        })?;
    let info = reader.info();
    if let Some(exif) = &info.exif_metadata {
        return Ok(Some(exif.to_vec()));
    }
    Ok(png_texts(info, &KEYS).find_map(|text| raw_profile(&text)))
}

/// From every chunk of `PNG_METADATA_TEXT` and its eXIf, before the pixels or after them, plain or
/// compressed. The first of each kind is taken. What cannot be read is left `None`, and the chunks
/// after a broken one are not read.
pub(crate) fn png_metadata(data: &[u8]) -> PngMetadata {
    let mut found = PngMetadata::default();
    let Ok(mut reader) = png::Decoder::new(std::io::Cursor::new(data)).read_info() else {
        return found;
    };
    // The pixels are passed over, not decoded, to reach the chunks after them. A chunk that cannot
    // be read ends the walk, and what was read before it is kept.
    let _ = reader.finish();
    let info = reader.info();
    found.exif = info.exif_metadata.as_deref().map(<[u8]>::to_vec);
    for (key, kind) in PNG_METADATA_TEXT {
        let keys = [key];
        let value = png_texts(info, &keys).find_map(|text| match kind {
            PngMetadataKind::Exif => raw_profile(&text),
            _ if key.starts_with(b"Raw profile type ") => raw_profile_bytes(&text),
            _ => Some(text.into_bytes()),
        });
        let slot = found.slot(kind);
        if slot.is_none() {
            *slot = value;
        }
    }
    found
}

/// `None` when the chunk is none of `PNG_METADATA_TEXT`.
pub(crate) fn png_metadata_kind(name: &[u8], data: &[u8]) -> Option<PngMetadataKind> {
    if name == b"eXIf" {
        return Some(PngMetadataKind::Exif);
    }
    if !matches!(name, b"tEXt" | b"zTXt" | b"iTXt") {
        return None;
    }
    let keyword = &data[..data.iter().position(|&b| b == 0).unwrap_or(data.len())];
    (PNG_METADATA_TEXT.iter())
        .find(|(key, _)| *key == keyword)
        .map(|(_, kind)| *kind)
}

/// The text chunks named one of `keys`, plain, compressed (zTXt) or international (iTXt), as the
/// png crate read them before the pixels.
pub(crate) fn png_texts<'a>(
    info: &'a png::Info,
    keys: &'a [&[u8]],
) -> impl Iterator<Item = String> + 'a {
    let key = |k: &String| keys.contains(&k.as_bytes());
    // Compressed text is unpacked with the png crate's limit of 2 MiB, as a block is 64 KB.
    let plain = (info.uncompressed_latin1_text.iter())
        .filter(move |t| key(&t.keyword))
        .map(|t| Some(t.text.clone()));
    let zipped = (info.compressed_latin1_text.iter())
        .filter(move |t| key(&t.keyword))
        .map(|t| {
            let mut t = t.clone();
            t.decompress_text().ok()?;
            t.get_text().ok()
        });
    let international = (info.utf8_text.iter())
        .filter(move |t| key(&t.keyword))
        .map(|t| {
            let mut t = t.clone();
            t.decompress_text().ok()?;
            t.get_text().ok()
        });
    (plain.chain(zipped).chain(international)).flatten()
}

/// The EXIF block of an ImageMagick raw profile (`raw_profile_bytes`), from its TIFF header, as
/// exiv2 and APP1 may write "Exif\0\0" before it. `None` for a profile that is cut short, not hex,
/// or without a TIFF header.
fn raw_profile(text: &str) -> Option<Vec<u8>> {
    let bytes = raw_profile_bytes(text)?;
    let at = (bytes.windows(4)).position(|w| w == b"II*\0" || w == b"MM\0*")?;
    Some(bytes[at..].to_vec())
}

/// Of any type: a line with its type, a line with its length in bytes, then the bytes in hex over
/// several lines. `None` for a profile that is cut short or not hex.
pub(crate) fn raw_profile_bytes(text: &str) -> Option<Vec<u8>> {
    let mut words = text.split_ascii_whitespace();
    let _kind = words.next()?;
    let len: usize = words.next()?.parse().ok()?;
    let hex: Vec<u8> = words.flat_map(str::bytes).collect();
    if len > hex.len() / 2 {
        return None;
    }
    let digit = |b: u8| (b as char).to_digit(16);
    (hex[..len * 2].chunks(2))
        .map(|pair| Some((digit(pair[0])? * 16 + digit(pair[1])?) as u8))
        .collect()
}

/// A value of up to four bytes is, and a longer one is at the offset the entry gives.
fn value_is_in_the_entry(kind: u16, count: u32) -> bool {
    type_size(kind) * count as usize <= 4
}

/// In bytes, of one value.
fn type_size(kind: u16) -> usize {
    match kind {
        SHORT | 8 => 2,
        LONG | SLONG | 11 | IFD => 4,
        RATIONAL | SRATIONAL | 12 => 8,
        _ => 1,
    }
}

/// The block with its IFD0, Exif and GPS directories.
fn ifds(raw: &[u8]) -> Option<(Tiff<'_>, Ifd, Ifd, Ifd)> {
    let data = raw.strip_prefix(b"Exif\0\0").unwrap_or(raw);
    // JPEG XL's Exif box starts with a 4-byte offset to the TIFF header.
    let data = match data.get(4..6) {
        Some(b"II" | b"MM") if !matches!(data.get(..2), Some(b"II" | b"MM")) => &data[4..],
        _ => data,
    };
    let little = match data.get(..2) {
        Some(b"II") => true,
        Some(b"MM") => false,
        _ => return None,
    };
    let t = Tiff {
        data,
        is_little_endian: little,
    };
    let ifd0 = t.ifd(t.u32(4)? as usize);
    let sub = |tag: u16| {
        let e = ifd0.iter().find(|(t2, _)| *t2 == tag)?.1;
        Some(t.ifd(t.int(e)? as usize))
    };
    let (exif, gps) = (
        sub(EXIF_IFD).unwrap_or_default(),
        sub(GPS_IFD).unwrap_or_default(),
    );
    Some((t, ifd0, exif, gps))
}

fn parse(raw: &[u8]) -> Vec<(&'static str, String)> {
    let Some((t, ifd0, exif, gps)) = ifds(raw) else {
        return Vec::new();
    };

    let mut rows = Vec::new();
    let make = find(&ifd0, 0x010f).and_then(|e| t.text(e));
    let model = find(&ifd0, 0x0110).and_then(|e| t.text(e));
    let camera = match (make, model) {
        // Most models already start with the make ("Canon EOS R6").
        (Some(make), Some(model)) if model.starts_with(&make) => Some(model),
        (Some(make), Some(model)) => Some(format!("{make} {model}")),
        (make, model) => make.or(model),
    };
    rows.extend(camera.map(|c| ("Camera", c)));
    rows.extend(
        find(&exif, 0xa434)
            .and_then(|e| t.text(e))
            .map(|l| ("Lens", l)),
    );
    let taken = find(&exif, 0x9003).or_else(|| find(&ifd0, 0x0132));
    rows.extend(taken.and_then(|e| t.text(e)).map(|d| ("Taken", d)));
    if let Some(s) = find(&exif, 0x829a).and_then(|e| t.rational(e, 0)) {
        rows.push(("Exposure", exposure(s)));
    }
    rows.extend(
        find(&exif, 0x829d)
            .and_then(|e| t.rational(e, 0))
            .map(|f| ("Aperture", format!("f/{f:.1}"))),
    );
    rows.extend(
        find(&exif, 0x8827)
            .and_then(|e| t.int(e))
            .map(|iso| ("ISO", iso.to_string())),
    );
    if let Some(mm) = find(&exif, 0x920a).and_then(|e| t.rational(e, 0)) {
        // One decimal, none for whole numbers: "2.8 mm", "24 mm".
        let mm = (mm * 10.0).round() / 10.0;
        let full_frame = find(&exif, 0xa405)
            .and_then(|e| t.int(e))
            .filter(|&f| f > 0);
        let text = match full_frame {
            Some(f) => format!("{mm} mm (35 mm: {f} mm)"),
            None => format!("{mm} mm"),
        };
        rows.push(("Focal length", text));
    }
    if let Some(ev) = find(&exif, 0x9204).and_then(|e| t.rational(e, 0)) {
        rows.push(("Exposure bias", format!("{ev:+.1} EV")));
    }
    if let Some(flash) = find(&exif, 0x9209).and_then(|e| t.int(e)) {
        rows.push(("Flash", if flash & 1 == 1 { "Fired" } else { "No" }.into()));
    }
    // Degrees, minutes, seconds; negative for south and west.
    let coord = |value: u16, reference: u16, negative: &str| -> Option<f64> {
        let e = find(&gps, value)?;
        // Minutes and seconds left out (one value only, against the standard): whole degrees.
        let part = |i| t.rational(e, i).unwrap_or(0.0);
        let deg = t.rational(e, 0)? + part(1) / 60.0 + part(2) / 3600.0;
        let sign = find(&gps, reference)
            .and_then(|r| t.text(r))
            .is_some_and(|r| r == negative);
        Some(if sign { -deg } else { deg })
    };
    if let (Some(lat), Some(lon)) = (coord(2, 1, "S"), coord(4, 3, "W")) {
        rows.push(("GPS", format!("{lat:.5}, {lon:.5}")));
    }
    rows
}

/// `None` when `field` names no row (`FIELDS`).
pub fn label_of_field(field: &str) -> Option<&'static str> {
    FIELDS.iter().find(|f| f.0 == field).map(|f| f.1)
}

/// As the panel shows it, with the flash's in the language in use. The rows keep English, which the
/// exif: search and the print caption's %flash% read.
pub fn shown_value(label: &str, value: &str) -> crate::support::format::ShownText {
    match (label, value) {
        ("Flash", "Fired") => crate::support::lang::tr("Fired"),
        ("Flash", "No") => crate::support::lang::tr("No"),
        _ => crate::support::format::ShownText::from_file_text(value),
    }
}

#[cfg(test)]
mod tests {
    use crate::images::decode;
    use crate::support::test_support::{exif_with_every_row, temp_dir};
    use std::fs;
    use std::io;

    /// Plain, compressed (zTXt) and international and compressed (iTXt), also after the pixels,
    /// where ExifTool adds them. A turn drops these chunks, so each one it drops must be read here.
    #[test]
    fn png_metadata_reads_every_form_wherever_it_stands() {
        use crate::support::test_support::{CANON_EXIF, png_with_texts, raw_profile_text};
        let xmp = "<x:xmpmeta>Oslo</x:xmpmeta>";
        for (key, kind) in super::PNG_METADATA_TEXT {
            let key = std::str::from_utf8(key).unwrap();
            let (text, want) = match key {
                "XML:com.adobe.xmp" => (xmp.to_string(), xmp.as_bytes()),
                _ => (raw_profile_text("x", CANON_EXIF), CANON_EXIF),
            };
            for chunk in ["tEXt", "zTXt", "iTXt"] {
                for before in [true, false] {
                    let png = png_with_texts(&[(chunk, key, &text)], before);
                    let mut found = super::png_metadata(&png);
                    let read = found.slot(kind).take();
                    assert_eq!(read.as_deref(), Some(want), "{key} in {chunk}, {before}");
                }
            }
        }
    }

    /// Read or not, never a panic.
    #[test]
    fn survives_broken_png_metadata() {
        use crate::support::test_support::{CANON_EXIF, png_with_texts, raw_profile_text};
        let exif = raw_profile_text("exif", CANON_EXIF);
        let png = png_with_texts(&[("zTXt", "Raw profile type exif", &exif)], false);
        for bytes in crate::support::test_support::broken(&png) {
            super::png_metadata(&bytes);
        }
    }

    /// Found or not, never a panic.
    #[test]
    fn survives_broken_heif_heads() {
        let dir = temp_dir();
        let file = dir.join("a.heic");
        let seed = b"\0\0\0\x18ftypheic\0\0\0\0mif1heic\0\0\0\x10Exif\0\0MM\0*\0\0\0\x08\0\0";
        for bytes in crate::support::test_support::broken(seed) {
            fs::write(&file, &bytes).unwrap();
            let _ = super::read_exif_block(&file);
        }
    }

    /// Without a panic. The good one gives its value's place: in the entry itself for four bytes,
    /// and at its offset for more.
    #[test]
    fn survives_broken_tiff_heads() {
        // IFD0 at 8 with two entries, then no next IFD, then "<x:xmp/>" at 38.
        let seed = b"II*\0\x08\0\0\0\x02\0\xbc\x02\x07\0\x04\0\0\0<x/>\xbd\x02\x07\0\x08\0\0\0\x26\0\0\0\0\0\0\0<x:xmp/>";
        for bytes in crate::support::test_support::broken(seed) {
            let _ = super::first_ifd_entry(&mut io::Cursor::new(&bytes), 700);
        }
        let found = |tag| super::first_ifd_entry(&mut io::Cursor::new(seed), tag).unwrap();
        let at = |count, at| super::FirstIfdEntry::Found {
            field_type: 7,
            count,
            at,
        };
        assert_eq!(found(700), at(4, 18));
        assert_eq!(found(701), at(8, 38));
        assert_eq!(found(1), super::FirstIfdEntry::Missing);
        let not_tiff = super::first_ifd_entry(&mut io::Cursor::new(b"II+\0"), 700);
        assert_eq!(not_tiff.unwrap(), super::FirstIfdEntry::NotClassicTiff);
    }

    /// Without a panic, an error or a block larger than a JPEG's segment holds.
    #[test]
    fn survives_broken_tiff_exif() {
        let text = |tag: u16| vec![(tag, super::ASCII, 12, b"some text..\0".to_vec())];
        let odd = (super::ORIENTATION, super::LONG, 1, vec![6, 0, 0, 0]);
        let ifd0 = [text(0x010f), vec![odd]].concat();
        let dirs = [ifd0, text(0x9003), text(1), text(1), Vec::new()];
        let seed = super::write_block(true, dirs, None).unwrap();
        // A copy would be refused for an orientation that is no SHORT, so it is left out.
        let read = super::tiff_exif(&mut io::Cursor::new(&seed)).unwrap();
        let mut block = read.flatten().unwrap();
        super::set_upright(&mut block, (4, 4)).unwrap();
        for bytes in crate::support::test_support::broken(&seed) {
            let read = super::tiff_exif(&mut io::Cursor::new(&bytes)).unwrap();
            assert!(read.flatten().is_none_or(|block| block.len() < 1 << 16));
        }
    }

    /// Risk: a scan or an export from Lightroom shows no camera and no date, is not sorted by it,
    /// and a copy has neither. Or the copy takes the fields of the TIFF's own pixels.
    #[test]
    fn a_tiff_shows_its_exif_and_a_copy_keeps_it() {
        let text = |tag: u16, s: &str| (tag, super::ASCII, s.len() as u32, s.as_bytes().to_vec());
        for is_little_endian in [true, false] {
            let short = |v: u16| match is_little_endian {
                true => v.to_le_bytes().to_vec(),
                false => v.to_be_bytes().to_vec(),
            };
            let dirs = [
                vec![
                    (0x0100, super::SHORT, 1, short(640)),
                    text(0x010f, "Nikon Scan\0"),
                    (super::ORIENTATION, super::SHORT, 1, short(6)),
                    (0x8773, super::UNDEFINED, 9, b"a profile".to_vec()),
                ],
                vec![
                    text(0x9003, "2026:12:24 18:30:00\0"),
                    (0xa001, super::SHORT, 1, short(0xffff)),
                    (
                        super::MAKER_NOTE,
                        super::UNDEFINED,
                        9,
                        b"the maker".to_vec(),
                    ),
                ],
                vec![text(0x0001, "N\0")],
                vec![text(0x0001, "R03\0")],
                Vec::new(),
            ];
            let tiff = super::write_block(is_little_endian, dirs, None).unwrap();
            let dir = temp_dir();
            let file = dir.join("scan.tif");
            fs::write(&file, &tiff).unwrap();
            let rows = super::parse(&super::read_exif_block(&file).unwrap().unwrap());
            let has = |text: &str| rows.iter().any(|(_, value)| value.contains(text));
            assert!(has("Nikon Scan") && has("2026"), "{rows:?}");
            let copy = super::derived(file.as_path(), crate::images::save::Derived::Copy);
            let copy = copy.unwrap().unwrap();
            let (t, ifd0, exif, gps) = super::ifds(&copy).unwrap();
            let date = super::find(&exif, 0x9003).and_then(|e| t.text(e));
            assert_eq!(date.as_deref(), Some("2026:12:24 18:30:00"));
            assert!(super::find(&gps, 1).is_some() && super::is_adobe_rgb(&copy));
            assert!(super::find(&ifd0, 0x0100).is_none() && super::find(&ifd0, 0x8773).is_none());
            assert!(super::find(&exif, super::MAKER_NOTE).is_none());
        }
    }

    /// One whose preview is not in its first MB, as the sort by date and the "exif:" search read
    /// many such files at once. Risk: each thread of the pass holds up to 512 MB outside the
    /// budget.
    #[test]
    fn a_raw_read_whole_for_its_exif_counts_in_the_budget() {
        let dir = temp_dir();
        let file = dir.join("late.cr2");
        let mut preview = Vec::new();
        (image::RgbImage::new(8, 8)
            .write_to(&mut io::Cursor::new(&mut preview), image::ImageFormat::Jpeg))
        .unwrap();
        let mut bytes = b"not a TIFF header".to_vec();
        bytes.extend(vec![0; 2 << 20]);
        bytes.extend(preview);
        fs::write(&file, &bytes).unwrap();
        let _job = decode::start_decode_job();
        let _ = super::read_exif_block(&file);
        let held = decode::held_by_this_job().unwrap();
        assert!(held >= bytes.len() as u64, "{held}");
    }

    /// As exiv2 and ImageMagick write it, in each kind of text chunk, with "Exif\0\0" before it or
    /// not.
    #[test]
    fn reads_exif_from_png_text() {
        use crate::support::test_support::{CANON_EXIF, png_with_raw_profile};
        let dir = temp_dir();
        let file = dir.join("a.png");
        let prefixed = [&b"Exif\0\0"[..], CANON_EXIF].concat();
        for (chunk, key, block) in [
            ("tEXt", "Raw profile type exif", CANON_EXIF),
            ("zTXt", "Raw profile type exif", &prefixed[..]),
            ("iTXt", "Raw profile type APP1", &prefixed[..]),
        ] {
            png_with_raw_profile(&file, chunk, key, block);
            assert_eq!(
                read_exif_block(&file).unwrap().as_deref(),
                Some(CANON_EXIF),
                "{chunk}"
            );
            assert_eq!(date(&file, false).as_deref(), Some("2020:01:02 03:04:05"));
        }
        // An eXIf chunk is read by the png crate too.
        use image::ImageEncoder;
        let exif = b"II*\0\x08\0\0\0\0\0\0\0";
        let mut enc = image::codecs::png::PngEncoder::new(fs::File::create(&file).unwrap());
        enc.set_exif_metadata(exif.to_vec()).unwrap();
        image::RgbImage::new(2, 2).write_with_encoder(enc).unwrap();
        assert_eq!(read_exif_block(&file).unwrap().as_deref(), Some(&exif[..]));
        // Another key's text is not taken for EXIF.
        png_with_raw_profile(&file, "zTXt", "Raw profile type iptc", CANON_EXIF);
        assert_eq!(read_exif_block(&file).unwrap(), None);
    }

    /// So it sorts among the others.
    #[test]
    fn a_date_with_dashes_reads_with_colons() {
        use crate::support::test_support::CANON_EXIF;
        use image::ImageEncoder;
        let dir = temp_dir();
        let file = dir.join("a.png");
        let mut exif = CANON_EXIF.to_vec();
        let at = exif.windows(10).position(|w| w == b"2020:01:02").unwrap();
        exif[at..at + 10].copy_from_slice(b"2020-01-02");
        let mut enc = image::codecs::png::PngEncoder::new(fs::File::create(&file).unwrap());
        enc.set_exif_metadata(exif).unwrap();
        image::RgbImage::new(2, 2).write_with_encoder(enc).unwrap();
        assert_eq!(date(&file, false).as_deref(), Some("2020:01:02 03:04:05"));
    }

    /// And a damaged PNG around one: an EXIF block or none, never a panic.
    #[test]
    fn survives_broken_png_raw_profiles() {
        use crate::support::test_support::{CANON_EXIF, broken, png_with_raw_profile};
        let dir = temp_dir();
        let file = dir.join("a.png");
        png_with_raw_profile(&file, "tEXt", "Raw profile type exif", CANON_EXIF);
        let png = fs::read(&file).unwrap();
        for bytes in broken(&png) {
            fs::write(&file, &bytes).unwrap();
            let _ = read_exif_block(&file);
        }
        for text in broken(b"\nexif\n      14\n4d4d002a00000008\n00000000aabb\n") {
            let _ = raw_profile(&String::from_utf8_lossy(&text));
        }
    }

    use super::*;

    #[test]
    fn exposure_times() {
        assert_eq!(exposure(1.0 / 250.0), "1/250 s");
        assert_eq!(exposure(0.25), "1/4 s");
        assert_eq!(exposure(0.4), "0.4 s");
        assert_eq!(exposure(0.8), "0.8 s");
        assert_eq!(exposure(2.0), "2 s");
    }

    /// With Auto Rotate off the view showed the pixels as stored: a quarter turn saved on a photo
    /// stored at 6 is 6. With Auto Rotate on it is 3.
    #[test]
    fn saves_the_turn_on_what_was_shown() {
        use image::metadata::Orientation as O;
        let dir = temp_dir();
        let file = dir.join("file.jpg");
        image::RgbImage::new(4, 2).save(&file).unwrap();
        let stored = || {
            use image::ImageDecoder;
            let mut d = image::ImageReader::open(&file)
                .unwrap()
                .into_decoder()
                .unwrap();
            d.orientation().unwrap()
        };
        super::write_orientation(&file, 1, false, true).unwrap();
        assert_eq!(stored(), O::Rotate90);
        super::write_orientation(&file, 1, false, false).unwrap();
        assert_eq!(stored(), O::Rotate90);
        super::write_orientation(&file, 1, false, true).unwrap();
        assert_eq!(stored(), O::Rotate180);
    }

    #[test]
    fn turns_orientations() {
        use super::turned;
        assert_eq!(turned(1, 1, false), 6);
        assert_eq!(turned(1, 0, true), 2);
        assert_eq!(turned(6, 1, false), 3);
        assert_eq!(turned(6, 3, false), 1);
        assert_eq!(turned(3, 2, false), 1);
        // Mirror then a quarter turn clockwise is the transverse.
        assert_eq!(turned(1, 1, true), 7);
    }

    /// ColorSpace 2, or uncalibrated with R03. sRGB and R98 are not.
    #[test]
    fn tells_adobe_rgb() {
        // IFD0 with a pointer to the Exif IFD (at 26): ColorSpace, and a pointer to Interop.
        let block = |space: u16, index: &[u8; 4]| {
            let mut d = b"II*\0\x08\0\0\0\x01\0\x69\x87\x04\0\x01\0\0\0\x1a\0\0\0\0\0\0\0".to_vec();
            d.extend(b"\x02\0\x01\xa0\x03\0\x01\0\0\0");
            d.extend(space.to_le_bytes());
            d.extend(b"\0\0\x05\xa0\x04\0\x01\0\0\0\x38\0\0\0\0\0\0\0");
            // Interop IFD at 56: InteroperabilityIndex, 4 ASCII bytes in the entry.
            d.extend(b"\x01\0\x01\0\x02\0\x04\0\0\0");
            d.extend(index);
            d.extend(b"\0\0\0\0");
            d
        };
        assert!(super::is_adobe_rgb(&block(2, b"R98\0")));
        assert!(super::is_adobe_rgb(&block(0xffff, b"R03\0")));
        assert!(!super::is_adobe_rgb(&block(0xffff, b"R98\0")));
        assert!(!super::is_adobe_rgb(&block(1, b"R03\0")));
        assert!(!super::is_adobe_rgb(b"junk"));
    }

    /// Ones that are no marker, which some phones and editors write, are skipped as decoders skip
    /// them.
    #[test]
    fn finds_the_scan_after_bytes_between_segments() {
        let mut jpeg = Vec::new();
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90);
        image::RgbImage::new(8, 8)
            .write_with_encoder(encoder)
            .unwrap();
        let comment = b"\xff\xfe\0\x08a note";
        let junk = b"\0\0JUNK\xff\0";
        let junky = [&jpeg[..2], comment, junk, &jpeg[2..]].concat();
        let scan = super::jpeg_scan_start(&jpeg).unwrap();
        let moved = comment.len() + junk.len();
        assert_eq!(super::jpeg_scan_start(&junky), Some(scan + moved));
    }

    /// Past the head, as after big other segments, it is read from the whole file. There is none if
    /// the image data comes first.
    #[test]
    fn reads_jpeg_exif_from_head() {
        let dir = temp_dir();
        let mut base = Vec::new();
        image::RgbImage::new(4, 2)
            .write_to(&mut io::Cursor::new(&mut base), image::ImageFormat::Jpeg)
            .unwrap();
        let app1 =
            b"Exif\0\0II*\0\x08\0\0\0\x01\0\x0f\x01\x02\0\x06\0\0\0\x1a\0\0\0\0\0\0\0Canon\0";
        let segment = |marker: u8, data: &[u8]| {
            let mut s = vec![0xff, marker];
            s.extend(((data.len() + 2) as u16).to_be_bytes());
            s.extend(data);
            s
        };
        let jpeg = |before: usize| {
            let mut j = vec![0xff, 0xd8];
            for _ in 0..before {
                j.extend(segment(0xe2, &[0; 60_000]));
            }
            j.extend(segment(0xe1, app1));
            j.extend(&base[2..]);
            j
        };
        let camera = |data: &[u8]| {
            let file = dir.join("a.jpg");
            fs::write(&file, data).unwrap();
            let rows = super::read(&file);
            rows.iter().find(|r| r.0 == "Camera").map(|r| r.1.clone())
        };
        let from_head = || super::jpeg_app1(&dir.join("a.jpg"), b"Exif\0\0");
        assert_eq!(camera(&jpeg(0)), Some("Canon".into()));
        assert!(matches!(from_head(), Some(Some(_))));
        assert_eq!(camera(&jpeg(5)), Some("Canon".into()));
        assert_eq!(from_head(), None);
        // Fill bytes before a marker, which some cameras write.
        let mut filled = jpeg(0);
        filled.splice(2..2, [0xff; 3]);
        assert_eq!(camera(&filled), Some("Canon".into()));
        assert!(matches!(from_head(), Some(Some(_))));
        assert_eq!(camera(&base), None);
        assert_eq!(from_head(), Some(None));
    }

    /// It points elsewhere, maybe out of the EXIF block into the picture. The file is left as it
    /// was.
    #[test]
    fn refuses_an_orientation_field_with_several_values() {
        let dir = temp_dir();
        let file = dir.join("a.jpg");
        let mut base = Vec::new();
        image::RgbImage::new(4, 2)
            .write_to(&mut io::Cursor::new(&mut base), image::ImageFormat::Jpeg)
            .unwrap();
        // Orientation: SHORT, 3 values at offset 64, past the 26 bytes of TIFF data.
        let app1 = b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x03\0\0\0\x40\0\0\0\0\0\0\0";
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
        jpeg.extend(((app1.len() + 2) as u16).to_be_bytes());
        jpeg.extend(app1);
        jpeg.extend(&base[2..]);
        fs::write(&file, &jpeg).unwrap();
        assert!(super::write_orientation(&file, 1, false, true).is_err());
        assert_eq!(fs::read(&file).unwrap(), jpeg);
        // And IFD0 past the block.
        for app1 in [
            b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".as_slice(),
            b"Exif\0\0MM\0*\0\0\0\x40\0\0".as_slice(),
        ] {
            let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
            jpeg.extend(((app1.len() + 2) as u16).to_be_bytes());
            jpeg.extend(app1);
            jpeg.extend(&base[2..]);
            fs::write(&file, &jpeg).unwrap();
            assert!(super::write_orientation(&file, 1, false, true).is_err());
            assert_eq!(fs::read(&file).unwrap(), jpeg);
        }
    }

    /// A JPEG without EXIF gets one; turning again changes the field in place.
    #[test]
    fn writes_orientation() {
        let dir = temp_dir();
        let file = dir.join("a.jpg");
        image::RgbImage::new(4, 2).save(&file).unwrap();
        super::write_orientation(&file, 1, false, true).unwrap();
        let o = |f: &std::path::Path| {
            use image::ImageDecoder;
            let mut d = image::ImageReader::open(f).unwrap().into_decoder().unwrap();
            d.orientation().unwrap()
        };
        assert_eq!(o(&file), image::metadata::Orientation::Rotate90);
        super::write_orientation(&file, 1, false, true).unwrap();
        assert_eq!(o(&file), image::metadata::Orientation::Rotate180);
        assert_eq!(image::open(&file).unwrap().width(), 4);
        // EXIF with other fields but no orientation: the field is added, the rest kept.
        let mut base = Vec::new();
        image::RgbImage::new(4, 2)
            .write_to(&mut io::Cursor::new(&mut base), image::ImageFormat::Jpeg)
            .unwrap();
        let app1 =
            b"Exif\0\0II*\0\x08\0\0\0\x01\0\x0f\x01\x02\0\x06\0\0\0\x1a\0\0\0\0\0\0\0Canon\0";
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
        jpeg.extend(((app1.len() + 2) as u16).to_be_bytes());
        jpeg.extend(app1);
        jpeg.extend(&base[2..]);
        fs::write(&file, &jpeg).unwrap();
        super::write_orientation(&file, 3, false, true).unwrap();
        assert_eq!(o(&file), image::metadata::Orientation::Rotate270);
        let rows = super::read(&file);
        assert!(rows.contains(&("Camera", "Canon".to_string())), "{rows:?}");
        // An XMP segment with its own orientation turns along.
        let xmp = b"http://ns.adobe.com/xap/1.0/\0<rdf:Description tiff:Orientation=\"1\"/>";
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
        jpeg.extend(((xmp.len() + 2) as u16).to_be_bytes());
        jpeg.extend(xmp);
        jpeg.extend(&base[2..]);
        let with_xmp = dir.join("xmp.jpg");
        fs::write(&with_xmp, &jpeg).unwrap();
        super::write_orientation(&with_xmp, 1, false, true).unwrap();
        let text = fs::read(&with_xmp).unwrap();
        let want = b"tiff:Orientation=\"6\"";
        assert!(text.windows(want.len()).any(|w| w == want));
        // Through a symlink: the file it points to is turned, and the link stays a link.
        let link = dir.join("link.jpg");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        super::write_orientation(&link, 1, false, true).unwrap();
        assert!(link.is_symlink());
        assert_eq!(o(&file), image::metadata::Orientation::NoTransforms);
    }

    /// A little-endian block: IFD0 with Make, Model and an Exif IFD with exposure, aperture and
    /// ISO.
    #[test]
    fn parses_common_fields() {
        let d = sample();
        let rows = super::parse(&d);
        let rows: Vec<(&str, &str)> = rows.iter().map(|(k, v)| (*k, v.as_str())).collect();
        assert_eq!(
            rows,
            [
                ("Camera", "Canon R6"),
                ("Exposure", "1/250 s"),
                ("Aperture", "f/2.8"),
                ("ISO", "400")
            ]
        );
        assert!(super::parse(b"garbage").is_empty());
        // Offsets pointing outside the block must not panic.
        let mut bad = d.clone();
        bad.truncate(60);
        super::parse(&bad);
    }

    /// Risk: an aperture of count 0 shows an "f/" made of the next entry's tag and type.
    #[test]
    fn reads_only_the_values_an_entry_has() {
        let mut d = sample();
        // FNumber (0x829d), RATIONAL, its count 1 made 0.
        let at = d.windows(4).position(|w| w == [0x9d, 0x82, 5, 0]).unwrap();
        d[at + 4..at + 8].copy_from_slice(&0u32.to_le_bytes());
        let rows = super::parse(&d);
        assert!(rows.iter().all(|(k, _)| *k != "Aperture"));
        assert!(rows.iter().any(|(k, _)| *k == "Exposure"));
    }

    /// One value where the standard has three.
    #[test]
    fn reads_a_gps_position_of_degrees_alone() {
        let mut d = b"Exif\0\0II*\0\x08\0\0\0".to_vec();
        let entry = |d: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: u32| {
            d.extend(tag.to_le_bytes());
            d.extend(kind.to_le_bytes());
            d.extend(count.to_le_bytes());
            d.extend(value.to_le_bytes());
        };
        // IFD0 at 8 with the GPS directory at 26; its four entries end at 80, the two
        // rationals (60/1 north, 10/1 east) at 80 and 88.
        d.extend(1u16.to_le_bytes());
        entry(&mut d, 0x8825, 4, 1, 26);
        d.extend(0u32.to_le_bytes());
        d.extend(4u16.to_le_bytes());
        entry(&mut d, 1, 2, 2, u32::from(b'N'));
        entry(&mut d, 2, 5, 1, 80);
        entry(&mut d, 3, 2, 2, u32::from(b'E'));
        entry(&mut d, 4, 5, 1, 88);
        d.extend(0u32.to_le_bytes());
        for v in [60u32, 1, 10, 1] {
            d.extend(v.to_le_bytes());
        }
        let rows = super::parse(&d);
        assert!(
            rows.contains(&("GPS", "60.00000, 10.00000".into())),
            "{rows:?}"
        );
    }

    /// In their order, for a block with every field the panel shows, so `--remote info`, which
    /// prints only `FIELDS`, misses none of `parse`'s rows.
    #[test]
    fn the_rows_are_the_labels() {
        let d = exif_with_every_row();
        let rows = super::parse(&d);
        let labels: Vec<&str> = rows.iter().map(|r| r.0).collect();
        assert_eq!(labels, super::FIELDS.map(|f| f.1), "{rows:?}");
    }

    /// With strings, rationals, a short and the Exif directory.
    fn sample() -> Vec<u8> {
        let mut d = b"Exif\0\0II*\0\x08\0\0\0".to_vec();
        let entry = |d: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: u32| {
            d.extend(tag.to_le_bytes());
            d.extend(kind.to_le_bytes());
            d.extend(count.to_le_bytes());
            d.extend(value.to_le_bytes());
        };
        // IFD0 at 8: three entries (2 + 3*12 + 4 = 42 bytes), then strings at 50.
        d.extend(3u16.to_le_bytes());
        entry(&mut d, 0x010f, 2, 6, 50);
        entry(&mut d, 0x0110, 2, 9, 56);
        entry(&mut d, 0x8769, 4, 1, 65);
        d.extend(0u32.to_le_bytes());
        d.extend(b"Canon\0Canon R6\0");
        // Exif IFD at 65: exposure 1/250 at 107, f/2.8 at 115, ISO 400 inline.
        d.extend(3u16.to_le_bytes());
        entry(&mut d, 0x829a, 5, 1, 107);
        entry(&mut d, 0x829d, 5, 1, 115);
        entry(&mut d, 0x8827, 3, 1, 400);
        d.extend(0u32.to_le_bytes());
        for v in [1u32, 250, 28, 10] {
            d.extend(v.to_le_bytes());
        }
        d
    }

    /// As libtiff writes the Exif directory's (13), for the panel and in a copy.
    #[test]
    fn follows_a_pointer_of_type_ifd() {
        let mut block = crate::support::test_support::CANON_EXIF.to_vec();
        block[37] = 13;
        let rows = super::parse(&block);
        assert!(
            rows.contains(&("Taken", "2020:01:02 03:04:05".into())),
            "{rows:?}"
        );
        let copy = super::derived_block(&block).unwrap();
        assert!(copy.ends_with(b"03:04:05\0"));
    }

    /// Risk: a crop of a Panasonic or Nikon RAW is published with the whole photo hidden in its
    /// EXIF, and digiKam and darktable read no EXIF in a copy of an ORF or RW2.
    #[test]
    fn a_copy_holds_no_preview_of_the_photo() {
        let entry = |d: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: u32| {
            d.extend(tag.to_le_bytes());
            d.extend(kind.to_le_bytes());
            d.extend(count.to_le_bytes());
            d.extend(value.to_le_bytes());
        };
        // A JPEG with a thumbnail in it, each with its end.
        let jpeg = b"\xff\xd8\xff\xe1\xff\xd8\xff\xaa\xff\xd9whole\xff\xd9";
        let len = jpeg.len() as u32;
        // An RW2's header. IFD0 at 8 with the preview at 62, the make and the Exif directory,
        // pixels that no field kept names, and then the Exif directory with a maker note around a
        // JPEG.
        let mut d = b"IIU\0\x08\0\0\0".to_vec();
        let (make_at, exif_at) = (62 + len, 62 + len + 10 + len);
        d.extend(4u16.to_le_bytes());
        entry(&mut d, 0x002e, 7, len, 62);
        entry(&mut d, 0x010f, 2, 10, make_at);
        entry(&mut d, 0x0112, 3, 1, 1);
        entry(&mut d, 0x8769, 4, 1, exif_at);
        d.extend(0u32.to_le_bytes());
        d.extend(jpeg);
        d.extend(b"Panasonic\0");
        d.extend(&jpeg[3..]);
        d.extend(b"raw");
        d.extend(1u16.to_le_bytes());
        entry(&mut d, super::MAKER_NOTE, 7, len + 8, exif_at + 18);
        d.extend(0u32.to_le_bytes());
        d.extend(b"note");
        d.extend(jpeg);
        d.extend(b"more");
        let copy = super::derived_block(&d).unwrap();
        assert!(copy.starts_with(b"II*\0"));
        for gone in [&b"\xff\xd8"[..], b"whole"] {
            assert!(!copy.windows(gone.len()).any(|w| w == gone), "{copy:?}");
        }
        let (t, ifd0, exif, _) = super::ifds(&copy).unwrap();
        assert!(super::find(&ifd0, 0x002e).is_none());
        let note = super::find(&exif, super::MAKER_NOTE).unwrap();
        let note = &t.data[note.value_offset..];
        assert!(note.starts_with(b"note") && note.ends_with(b"more"));
        assert!(super::parse(&copy).contains(&("Camera", "Panasonic".into())));
        let small = super::without_maker_note(&copy).unwrap();
        assert!(super::parse(&small).contains(&("Camera", "Panasonic".into())));
        assert!(!small.windows(4).any(|w| w == b"note"));
    }

    /// Risk: a maker note longer than what was read of the RAW, with a whole thumbnail first,
    /// leaves the start of the photo in a crop.
    #[test]
    fn a_picture_cut_by_the_end_of_the_block_is_cleared() {
        let thumbnail = b"\xff\xd8\xff\xaa\xff\xd9";
        let cut = [&b"note"[..], thumbnail, b"\xff\xd8\xffphoto"].concat();
        for (value_end, bytes) in [
            (1000, [&b"note"[..], thumbnail, b"photo"].concat()),
            (8 + cut.len(), cut),
        ] {
            let mut block = [&b"II*\0\x08\0\0\0"[..], &bytes].concat();
            super::clear_pictures(&mut block, vec![8..12, 12..value_end]);
            assert!(block.ends_with(&vec![0; bytes.len() - 4]) && block[8..12] == *b"note");
        }
    }

    /// Risk: a crop of a Minolta's photo is published with the whole photo hidden in its EXIF.
    #[test]
    fn a_preview_with_a_wrong_first_byte_is_cleared() {
        let preview = b"\x02\xd8\xff\xdbwhole\xff\xd9";
        let thumbnail = b"\xff\xd8\xff\xaa\xff\xd9";
        for (pictures, after) in [
            (preview.to_vec(), &b"more"[..]),
            ([&thumbnail[..], b"\x02\xd8\xff\xdbcut"].concat(), b""),
        ] {
            let mut block = [&b"II*\0\x08\0\0\0note"[..], &pictures, after].concat();
            let end = block.len();
            super::clear_pictures(&mut block, vec![8..12, 12..end]);
            let cleared = vec![0; pictures.len()];
            assert_eq!(block[8..], [&b"note"[..], &cleared, after].concat());
        }
    }

    /// Such as its size, its SubIFDs and the DNG version. The camera and the date are kept.
    #[test]
    fn a_copy_drops_the_fields_of_the_raw_pixels() {
        let entry = |d: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: u32| {
            d.extend(tag.to_le_bytes());
            d.extend(kind.to_le_bytes());
            d.extend(count.to_le_bytes());
            d.extend(value.to_le_bytes());
        };
        // IFD0 at 8: six entries (2 + 6*12 + 4 = 78 bytes), the make at 86 and an XMP
        // packet at 92, which the copy has apart, without the names of people cut away.
        let mut d = b"II*\0\x08\0\0\0".to_vec();
        d.extend(6u16.to_le_bytes());
        entry(&mut d, 0x0100, 3, 1, 4000);
        entry(&mut d, 0x010f, 2, 6, 86);
        entry(&mut d, 0x014a, 4, 1, 136);
        entry(&mut d, 0x02bc, 1, 6, 92);
        entry(&mut d, 0x8769, 4, 1, 98);
        entry(&mut d, 0xc612, 1, 4, 0x0104);
        d.extend(0u32.to_le_bytes());
        d.extend(b"Canon\0<Kari>");
        // The Exif IFD at 98 with the date at 116, then the SubIFD at 136.
        d.extend(1u16.to_le_bytes());
        entry(&mut d, 0x9003, 2, 20, 116);
        d.extend(0u32.to_le_bytes());
        d.extend(b"2020:01:02 03:04:05\0");
        d.extend(1u16.to_le_bytes());
        entry(&mut d, 0x0100, 3, 1, 6000);
        d.extend(0u32.to_le_bytes());
        let copy = super::derived_block(&d).unwrap();
        let (_, ifd0, _, _) = super::ifds(&copy).unwrap();
        let tags: Vec<u16> = ifd0.iter().map(|f| f.0).collect();
        assert_eq!(tags, [0x010f, 0x8769]);
        assert!(!copy.windows(4).any(|w| w == b"Kari"));
        let rows = super::parse(&copy);
        assert!(rows.contains(&("Camera", "Canon".into())), "{rows:?}");
        assert!(
            rows.contains(&("Taken", "2020:01:02 03:04:05".into())),
            "{rows:?}"
        );
    }

    /// A PNG's or WebP's, when the image is saved turned.
    #[test]
    fn keeps_unreadable_exif() {
        let mut block = b"Exif\0\0not a TIFF header".to_vec();
        assert_eq!(super::set_upright(&mut block, (1, 1)), Ok(()));
        assert_eq!(block, b"Exif\0\0not a TIFF header");
    }

    /// Orientation 1, and no thumbnail (IFD1) left the old way up.
    #[test]
    fn sets_upright_without_thumbnail() {
        // IFD0 at 8 with the orientation 6, then IFD1 at 26.
        let mut block = b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\
                          \x1a\0\0\0\0\0"
            .to_vec();
        super::set_upright(&mut block, (1, 1)).unwrap();
        let upright = image::metadata::Orientation::NoTransforms;
        assert_eq!(super::orientation(&block), Some(upright));
        assert_eq!(block[28..32], [0, 0, 0, 0]);
    }

    /// Its bytes, not only its pointer. Risk: a crop shared holds the camera's thumbnail of what
    /// was cut away.
    #[test]
    fn clears_the_exif_thumbnail() {
        let entry = |d: &mut Vec<u8>, tag: u16, kind: u16, value: u32| {
            d.extend(tag.to_le_bytes());
            d.extend(kind.to_le_bytes());
            d.extend(1u32.to_le_bytes());
            d.extend(value.to_le_bytes());
        };
        // IFD0 at 8 with the orientation 6, IFD1 at 26 with a JPEG thumbnail at 56, 6 bytes.
        let mut d = b"Exif\0\0II*\0\x08\0\0\0".to_vec();
        d.extend(1u16.to_le_bytes());
        entry(&mut d, 0x0112, 3, 6);
        d.extend(26u32.to_le_bytes());
        d.extend(2u16.to_le_bytes());
        entry(&mut d, 0x0201, 4, 56);
        entry(&mut d, 0x0202, 4, 6);
        d.extend(0u32.to_le_bytes());
        d.extend(b"\xff\xd8\xaa\xbb\xff\xd9");
        super::set_upright(&mut d, (1, 1)).unwrap();
        assert!(!d.windows(2).any(|w| w == b"\xff\xd8"));
        assert_eq!(d.len(), 6 + 62);
        // An uncompressed thumbnail in two strips. IFD1 at 26 with StripOffsets (two LONGs at 0x38)
        // and StripByteCounts (two SHORTs, inline), the strips at 0x40, 0x44.
        let mut d = b"Exif\0\0II*\0\x08\0\0\0".to_vec();
        d.extend(1u16.to_le_bytes());
        entry(&mut d, 0x0112, 3, 6);
        d.extend(26u32.to_le_bytes());
        d.extend(2u16.to_le_bytes());
        d.extend(0x0111u16.to_le_bytes());
        d.extend(4u16.to_le_bytes());
        d.extend(2u32.to_le_bytes());
        d.extend(0x38u32.to_le_bytes());
        d.extend(0x0117u16.to_le_bytes());
        d.extend(3u16.to_le_bytes());
        d.extend(2u32.to_le_bytes());
        d.extend([4, 0, 4, 0]);
        d.extend(0u32.to_le_bytes());
        d.extend(0x40u32.to_le_bytes());
        d.extend(0x44u32.to_le_bytes());
        d.extend(b"AAAABBBB");
        super::set_upright(&mut d, (1, 1)).unwrap();
        assert_eq!(&d[6 + 0x40..], [0; 8]);
    }

    /// As a turn saved by `add_orientation` leaves it. The copy's steps run as
    /// `save::derived_metadata` runs them. Risk: `drop_pixel_fields` clears the pointer to IFD1
    /// first, and a crop holds the whole frame.
    #[test]
    fn a_copy_clears_a_thumbnail_before_ifd0() {
        let entry = |d: &mut Vec<u8>, tag: u16, kind: u16, value: u32| {
            d.extend(tag.to_le_bytes());
            d.extend(kind.to_le_bytes());
            d.extend(1u32.to_le_bytes());
            d.extend(value.to_le_bytes());
        };
        // IFD1 at 8 with a JPEG thumbnail at 38, 6 bytes, then IFD0 at 44 with the width and
        // the orientation, pointing at IFD1.
        let mut d = b"Exif\0\0II*\0\x2c\0\0\0".to_vec();
        d.extend(2u16.to_le_bytes());
        entry(&mut d, 0x0201, 4, 38);
        entry(&mut d, 0x0202, 4, 6);
        d.extend(0u32.to_le_bytes());
        d.extend(b"\xff\xd8\xaa\xbb\xff\xd9");
        d.extend(2u16.to_le_bytes());
        entry(&mut d, 0x0100, 4, 4000);
        entry(&mut d, 0x0112, 3, 6);
        d.extend(8u32.to_le_bytes());
        let mut copy = super::derived_of(&d, crate::images::save::Derived::Copy).unwrap();
        super::set_upright(&mut copy, (1, 1)).unwrap();
        assert!(!copy.windows(2).any(|w| w == b"\xff\xd8"), "{copy:?}");
        let (_, ifd0, _, _) = super::ifds(&copy).unwrap();
        let tags: Vec<u16> = ifd0.iter().map(|f| f.0).collect();
        assert_eq!(tags, [0x0112]);
        let upright = image::metadata::Orientation::NoTransforms;
        assert_eq!(super::orientation(&copy), Some(upright));
    }

    /// Not the original's, in a SHORT or a LONG field.
    #[test]
    fn sets_the_pixel_sizes_of_a_copy() {
        let entry = |d: &mut Vec<u8>, tag: u16, kind: u16, value: u32| {
            d.extend(tag.to_le_bytes());
            d.extend(kind.to_le_bytes());
            d.extend(1u32.to_le_bytes());
            d.extend(value.to_le_bytes());
        };
        // IFD0 at 8 with the Exif IFD at 26, which has the width as a SHORT, the height a LONG.
        let mut d = b"Exif\0\0II*\0\x08\0\0\0".to_vec();
        d.extend(1u16.to_le_bytes());
        entry(&mut d, super::EXIF_IFD, 4, 26);
        d.extend(0u32.to_le_bytes());
        d.extend(2u16.to_le_bytes());
        entry(&mut d, 0xa002, 3, 4000);
        entry(&mut d, 0xa003, 4, 3000);
        d.extend(0u32.to_le_bytes());
        super::set_upright(&mut d, (400, 70_000)).unwrap();
        let (t, _, exif, _) = super::ifds(&d).unwrap();
        let size = |tag| t.int(super::find(&exif, tag).unwrap());
        assert_eq!((size(0xa002), size(0xa003)), (Some(400), Some(70_000)));
        // A width too large for its SHORT is left as it was.
        super::set_upright(&mut d, (70_000, 50)).unwrap();
        let (t, _, exif, _) = super::ifds(&d).unwrap();
        let size = |tag| t.int(super::find(&exif, tag).unwrap());
        assert_eq!((size(0xa002), size(0xa003)), (Some(400), Some(50)));
    }

    /// The exposure kept, the make and model are nowhere in it, and the orientation, which every
    /// copy keeps, is. A thumbnail in IFD1 comes along only when it is kept.
    #[test]
    fn a_shared_block_holds_only_what_is_kept() {
        let mut block = sample();
        // Orientation 6 in place of the model, and IFD1 after the Exif directory's values, with
        // a JPEG thumbnail of four bytes (0x0201 at 160, 0x0202 of 4).
        block[6 + 22..6 + 34].copy_from_slice(&[0x12, 1, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0]);
        let ifd1 = block.len() as u32 - 6;
        block[6 + 46..6 + 50].copy_from_slice(&ifd1.to_le_bytes());
        block.extend(2u16.to_le_bytes());
        for (tag, value) in [(0x0201u16, ifd1 + 30), (0x0202, 4)] {
            block.extend(tag.to_le_bytes());
            block.extend(4u16.to_le_bytes());
            block.extend(1u32.to_le_bytes());
            block.extend(value.to_le_bytes());
        }
        block.extend([0; 4]);
        block.extend(b"THMB");
        let names = super::shared_tag_names(&block);
        assert!(names.contains(&"Make".into()) && names.contains(&super::EXIF_THUMBNAIL.into()));
        let keeps = |name: &str| name == "ExposureTime";
        let shared = super::shared_block(&block, &keeps, false).unwrap();
        let has = |b: &[u8], text: &[u8]| b.windows(text.len()).any(|w| w == text);
        assert!(!has(&shared, b"Canon") && !has(&shared, b"THMB"));
        let rows = super::parse(&shared);
        assert!(rows.contains(&("Exposure", "1/250 s".into())), "{rows:?}");
        assert_eq!(super::orientation(&shared).map(|o| o.to_exif()), Some(6));
        let keeps = |name: &str| name == super::EXIF_THUMBNAIL;
        let shared = super::shared_block(&block, &keeps, false).unwrap();
        let (t, ..) = super::ifds(&shared).unwrap();
        assert_eq!(super::exif_thumbnail(&t), Some(&b"THMB"[..]));
    }

    /// The index and its version, and never an entry that points at the GPS directory's text.
    #[test]
    fn a_shared_block_takes_only_interops_own_tags() {
        let entry = |d: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: u32| {
            d.extend(tag.to_be_bytes());
            d.extend(kind.to_be_bytes());
            d.extend(count.to_be_bytes());
            d.extend(value.to_be_bytes());
        };
        // IFD0 at 8 to 38, Exif at 38 to 56, Interop at 56 to 98, GPS at 98 to 116, and the
        // map datum at 116.
        let mut d = b"MM\0*\0\0\0\x08".to_vec();
        d.extend(2u16.to_be_bytes());
        entry(&mut d, super::EXIF_IFD, 4, 1, 38);
        entry(&mut d, super::GPS_IFD, 4, 1, 98);
        d.extend(0u32.to_be_bytes());
        d.extend(1u16.to_be_bytes());
        entry(&mut d, super::INTEROP_IFD, 4, 1, 56);
        d.extend(0u32.to_be_bytes());
        d.extend(3u16.to_be_bytes());
        entry(&mut d, 0x0001, 2, 4, u32::from_be_bytes(*b"R98\0"));
        entry(&mut d, 0x0002, 7, 14, 116);
        entry(&mut d, 0x1000, 2, 14, 116);
        d.extend(0u32.to_be_bytes());
        d.extend(1u16.to_be_bytes());
        entry(&mut d, 0x0012, 2, 14, 116);
        d.extend(0u32.to_be_bytes());
        d.extend(b"WGS-84-SECRET\0");
        let shared = super::shared_block(&d, &|_| false, false).unwrap();
        let has = |text: &[u8]| shared.windows(text.len()).any(|w| w == text);
        assert!(has(b"R98\0") && !has(b"WGS-84-SECRET"));
    }

    /// Blocks and a JPEG broken in thousands of ways are read, cut for a copy within the block, and
    /// turned upright without a write past the block.
    #[test]
    fn survives_broken_blocks() {
        // Many text fields that all name the same large part of the block: each is read only up to
        // MAX_TEXT.
        let n = 200u16;
        let blob = vec![b'a'; 100_000];
        let at = 8 + 2 + 12 * n as u32 + 4;
        let mut big = b"Exif\0\0MM\0*\0\0\0\x08".to_vec();
        big.extend(n.to_be_bytes());
        for tag in 0..n {
            big.extend((0x1000 + tag).to_be_bytes());
            big.extend(super::ASCII.to_be_bytes());
            big.extend((blob.len() as u32).to_be_bytes());
            big.extend(at.to_be_bytes());
        }
        big.extend([0; 4]);
        big.extend(&blob);
        let read: usize = super::fields(&big).iter().map(|f| f.2.len()).sum();
        assert!(read > 0 && read <= n as usize * super::MAX_TEXT, "{read}");
        // Risk: a block of 64 MB copied once for each field makes 64 GB.
        let shared = super::shared_block(&big, &|_| true, false);
        assert!(shared.is_none_or(|b| b.len() <= big.len()));
        // A tag named twice is taken once, the first time.
        let twice = b"MM\0*\0\0\0\x08\0\x02\x01\x0f\0\x02\0\0\0\x02A\0\0\0\
                      \x01\x0f\0\x02\0\0\0\x02B\0\0\0\0\0\0\0";
        let shared = super::shared_block(twice, &|_| true, false).unwrap();
        let makes: Vec<_> = (super::fields(&shared).into_iter())
            .filter(|f| f.0 == "Image" && f.1 == "Make")
            .collect();
        assert_eq!(makes.len(), 1, "{makes:?}");
        let mm = b"Exif\0\0MM\0*\0\0\0\x08\0\x02\x01\x0f\0\x02\0\0\0\x06\0\0\0\x26\
                   \x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0Canon\0";
        for seed in [sample(), mm.to_vec()] {
            for mut block in crate::support::test_support::broken(&seed) {
                super::shared_tag_names(&block);
                super::shared_block(&block, &|_| true, true);
                super::shared_block(&block, &|_| false, true);
                super::parse(&block);
                super::fields(&block);
                super::orientation(&block);
                super::is_adobe_rgb(&block);
                let len = block.len();
                let copy = super::derived_block(&block);
                assert!(copy.is_none_or(|c| c.len() <= len));
                let _ = super::set_upright(&mut block, (1, 1));
                assert_eq!(block.len(), len);
            }
        }
        // Made again as it is, and a broken one gives at most as much.
        let apple = b"Apple iOS\0\0\x01MM\0\x02\0\x21\0\x0a\0\0\0\x01\0\0\0\x2c\
                      \0\x30\0\x0a\0\0\0\x01\0\0\0\x34\0\0\0\0\
                      \0\0\0\x03\0\0\0\x02\0\0\0\x01\0\0\0\x04";
        assert_eq!(
            super::apple_hdr_maker_note(apple).as_deref(),
            Some(&apple[..])
        );
        for note in crate::support::test_support::broken(apple) {
            let new = super::apple_hdr_maker_note(&note);
            assert!(new.is_none_or(|n| n.len() <= apple.len()));
        }
        let mut jpeg = Vec::new();
        let mut out = io::Cursor::new(&mut jpeg);
        image::RgbImage::new(4, 2)
            .write_to(&mut out, image::ImageFormat::Jpeg)
            .unwrap();
        // Also with an EXIF segment holding the orientation, which is changed where it is.
        let mut with_exif = jpeg[..2].to_vec();
        with_exif.extend([0xff, 0xe1, 0, mm.len() as u8 + 2]);
        with_exif.extend(mm);
        with_exif.extend(&jpeg[2..]);
        assert!(super::oriented(with_exif.clone(), 1, false, true).is_ok());
        // The view shows them unturned, so a quarter turn clockwise saves 6.
        for value in [9u16, 257] {
            let mut odd = with_exif.clone();
            let at = (odd.windows(4))
                .position(|w| w == b"\x01\x12\0\x03")
                .unwrap()
                + 8;
            odd[at..at + 2].copy_from_slice(&value.to_be_bytes());
            assert_eq!(
                super::oriented(odd, 1, false, true).unwrap().1,
                6,
                "{value}"
            );
        }
        for data in crate::support::test_support::broken(&jpeg)
            .chain(crate::support::test_support::broken(&with_exif))
        {
            if let Some((segments, _)) = super::jpeg_segments(&data) {
                segments.iter().for_each(|s| {
                    let _ = super::segment(&data, s);
                });
            }
            let _ = super::oriented(data, 1, false, true);
        }
    }

    /// Tiny ones that a crafted file holds by the million. Risk: a list many times the file's size.
    #[test]
    fn a_jpeg_of_too_many_segments_is_not_listed() {
        let segments = super::MAX_JPEG_SEGMENTS + 10;
        let mut data = vec![0xff, 0xd8];
        data.extend([0xff, 0xfe, 0, 2].repeat(segments));
        assert!(super::jpeg_segments(&data).is_none());
        assert!(super::jpeg_scan_start(&data).is_none());
        let fewer = [&[0xff, 0xd8][..], &[0xff, 0xfe, 0, 2].repeat(1000)].concat();
        assert_eq!(super::jpeg_segments(&fewer).unwrap().0.len(), 1000);
    }
}
