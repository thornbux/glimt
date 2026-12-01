//! Saving a turned image. The pixels are turned, the EXIF is kept with orientation 1, and the
//! XMP is kept, all in the same format. (A lossy WebP gets them back in RIFF chunks.)

use crate::files::file_io::{
    Checked, FileFingerprint, RenameFailed, StandsAlone, rename_never_over,
};
use crate::images::decode::{ImageBytes, Source, load_icc, start_decode_job};
use crate::metadata::exif;
use crate::metadata::xmp_packet::{Packet, TopLevelProperty};
use crate::model::listing::has_ext;
use crate::support::format::{ShownText, escaped_name};
use crate::support::lang::tr;
use crate::support::threads::{self, Busy};
use image::ImageDecoder;
use std::path::Path;

/// The XMP properties a file written with new pixels drops, because they show or measure the
/// pixels as they were. A thumbnail (xmp:Thumbnails, its JPEG in xmpGImg:image) of a crop shows
/// the whole frame, and of a turn the old way up. The pixel sizes are wrong after a crop or a
/// quarter turn, and readers take the image's own. Old Photoshop wrote "xap" for "xmp".
/// shortcut: these prefixes are the ones Adobe's tools write; match by namespace if another
/// writer's thumbnails are found.
const DROPPED_XMP: [&str; 8] = [
    "xmp:Thumbnails",
    "xap:Thumbnails",
    "xmpGImg:image",
    "xapGImg:image",
    "tiff:ImageWidth",
    "tiff:ImageLength",
    "exif:PixelXDimension",
    "exif:PixelYDimension",
];

/// The XMP properties a copy (`Derived::Copy`) also drops: other programs' edits of the image it
/// was made from. Lightroom's crop (crs:Crop…) and darktable's history, which holds its crop and
/// flip, are set on the old frame, so Lightroom or darktable would crop a crop again. darktable
/// reads Glimt's sidecar names (`name.ext.xmp`). The image itself keeps them when it is turned
/// (`Derived::Oriented`, `Derived::Turned`): its sidecar may be the only copy of the user's
/// darktable edits, and both programs keep their own history besides.
/// shortcut: these prefixes are the ones Lightroom and darktable write; match by namespace if
/// another program's crop is found.
const DROPPED_FROM_COPIES: [&str; 13] = [
    "crs:HasCrop",
    "crs:CropTop",
    "crs:CropLeft",
    "crs:CropBottom",
    "crs:CropRight",
    "crs:CropAngle",
    "crs:CropConstrainToWarp",
    "crs:CropWidth",
    "crs:CropHeight",
    "crs:CropUnit",
    "darktable:history",
    "darktable:history_end",
    "darktable:masks_history",
];

/// The XMP properties every copy for sharing keeps, also after Remove All, as its EXIF keeps
/// their tags (`exif::shared_block`): the orientation keeps a photo upright, and the colour
/// space says which colours its pixels are in.
const ALWAYS_SHARED_XMP: [&str; 2] = ["tiff:Orientation", "exif:ColorSpace"];

/// The namespace of Google's camera, whose MicroVideoOffset counts back from a JPEG's end to
/// its video. Google writes it with the prefix GCamera or Camera.
const GOOGLE_CAMERA: &str = "http://ns.google.com/photos/1.0/camera/";

/// The namespaces of the directories that list what follows a JPEG's main image: Google's
/// Container (a motion photo, an Ultra HDR gain map) and Dynamic Depth's.
const CONTAINERS: [&str; 2] = [
    "http://ns.google.com/photos/1.0/container/",
    "http://ns.google.com/photos/dd/1.0/container/",
];

/// The namespaces of the fields of the items of `CONTAINERS`, in the same order.
const ITEMS: [&str; 2] = [
    "http://ns.google.com/photos/1.0/container/item/",
    "http://ns.google.com/photos/dd/1.0/item/",
];

/// The namespace of Dynamic Depth's device, whose Container holds its directory.
const DEPTH_DEVICE: &str = "http://ns.google.com/photos/dd/1.0/device/";

/// The namespace of XMP's notes, whose HasExtendedXMP names a JPEG's extended XMP.
const XMP_NOTE: &str = "http://ns.adobe.com/xmp/note/";

/// The largest EXIF block a JPEG holds. Its APP1 segment holds 65,533 bytes, and the encoder
/// puts six of them, "Exif\0\0", before the block.
pub(crate) const MAX_JPEG_EXIF: usize = 65_527;

/// The IDs of the Photoshop resources that a turned PNG drops: the thumbnails of Photoshop 4 and
/// of 5 and later, which show the frame unturned, and the copies of the EXIF and the XMP, which
/// hold the old orientation.
const DROPPED_PHOTOSHOP_RESOURCES: [u16; 4] = [0x0409, 0x040C, 0x0422, 0x0424];

/// Makes a look at each of these names in `same_file` fail with an error other than NotFound, as
/// on a share that drops for a moment. It holds for every thread, so that it also reaches the
/// background thread of Save This Frame. Each test puts its own name and takes only that one
/// out, so that tests that run at the same time never take each other's.
#[cfg(test)]
pub(crate) static LOOK_FAILS: std::sync::Mutex<Vec<std::path::PathBuf>> =
    std::sync::Mutex::new(Vec::new());

/// Swaps the names of each pair, once, right after `CopyAs::is_still_the_file_shown` found the
/// file at the name looked at still the one shown, as another program that renames files in that
/// moment. It holds for every thread, so that it reaches the background thread of Export Frames.
/// Each test puts its own entry, by the name it looks at, so that tests that run at the same time
/// never take each other's.
// shortcut: this is a hook of its own beside LOOK_FAILS; it moves into
// `test_support::SimulatedShare` as a rule (names swapped right after a look) when the share's
// tests next change.
#[cfg(test)]
pub(crate) static SWAPPED_AFTER_LOOK: std::sync::Mutex<Vec<SwappedAfterLook>> =
    std::sync::Mutex::new(Vec::new());

// Makes `same_file_by_opening` on this thread find this name gone, while a look still finds it,
// as on a share whose cache still shows a name that the server removed.
#[cfg(test)]
thread_local! {
    // The folder of the delete logs that Save As writes on this thread, as the tests share one
    // state folder. Without it no log is written in a test.
    pub(crate) static ASIDE_LOG_DIR: std::cell::RefCell<Option<std::path::PathBuf>> =
        const { std::cell::RefCell::new(None) };
    pub(crate) static GONE_FROM_THE_SERVER: std::cell::RefCell<Option<std::path::PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// What writes a sidecar's old text back under its lock, after a step that changed it
/// (`derive_sidecar`), when the image's rename after the step surely was not done. When the
/// rename may have been done, it writes nothing and says that the sidecar was changed.
type SidecarUndo<'a> =
    Box<dyn FnOnce(&crate::metadata::xmp::SidecarLock, RenameFailed) -> Result<(), ShownText> + 'a>;

/// How a copy of an image is made (Edit → Crop, File → Save As). It is made as the view shows
/// it (turned by `turns` and `mirrored`, by EXIF with `rotate`, and the page `page` of a TIFF),
/// as a part of it, smaller, and in a format. `App::shown_copy` makes it from the view, for
/// both.
#[derive(Clone, PartialEq)]
pub struct CopyAs {
    /// The page of a multi-page TIFF shown. It is 0 for any other image.
    pub page: usize,
    pub rotate: bool,
    pub turns: u8,
    pub mirrored: bool,
    /// The part `[x, y, width, height]` of the image as shown.
    pub crop: Option<[u32; 4]>,
    /// The longest side at most, in pixels. The image is never enlarged.
    pub long_side: Option<u32>,
    /// The format. `None` means as the original, which is JPEG, PNG or WebP (lossy as it was),
    /// and otherwise PNG.
    pub format: Option<Format>,
    pub jpeg_quality: u8,
    pub webp_quality: u8,
    /// Without the EXIF block (camera, date, place), the XMP and the sidecar.
    pub strip: bool,
    /// The fingerprint of the file whose picture the view decoded and showed, or `None` when it
    /// is not known. A copy is made only while the file under the name is still that one, so a
    /// file that has taken the name since is not copied in its place.
    pub(crate) read: Option<FileFingerprint>,
}

impl CopyAs {
    /// Looks whether the file at `path` is still the one whose picture was shown. Returns the
    /// error to tell when another file has taken its name or it was written since. A copy or a
    /// frame is made only of what was read before this look, as a file that takes the name after
    /// it would else give its part (#198).
    pub fn is_still_the_file_shown(&self, path: &Path) -> Result<(), ShownText> {
        let Some(read) = self.read else {
            return Ok(());
        };
        let known = crate::files::file_io::KnownAs::fingerprint(read);
        let looked = crate::files::file_io::is_still_the_file(path, known)
            .map(|_| ())
            .map_err(|e| ShownText::of_error(&e));
        #[cfg(test)]
        tests::swap_after_look(path);
        looked
    }
}

/// The name a test's look is at, and the pairs of names swapped right after it
/// (`SWAPPED_AFTER_LOOK`).
#[cfg(test)]
pub(crate) type SwappedAfterLook = (
    std::path::PathBuf,
    Vec<(std::path::PathBuf, std::path::PathBuf)>,
);

/// A copy of an image made in memory (`copy_bytes`), or a frame of it (`frame_png`), to be saved
/// as a file (`save_copy_with_sidecar`): its bytes, and the sidecar of the image it was made
/// from, which is none when stripped and for a frame. Every part of a copy was read before the
/// one look that found the image still the one shown (`CopyAs::is_still_the_file_shown`), so no
/// part is of a file that took the name after that look (#198).
pub struct MadeCopy {
    pub bytes: Vec<u8>,
    sidecar: Option<Vec<u8>>,
}

impl MadeCopy {
    /// The copy `bytes` with the sidecar `sidecar`, in a test.
    #[cfg(test)]
    pub(crate) fn in_a_test(bytes: Vec<u8>, sidecar: Option<Vec<u8>>) -> MadeCopy {
        MadeCopy { bytes, sidecar }
    }
}

/// A format a copy is saved in.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Format {
    Jpeg,
    Png,
    WebP,
    WebPLossy,
}

impl Format {
    /// The extension of its files.
    pub fn ext(self) -> &'static str {
        match self {
            Format::Jpeg => "jpg",
            Format::Png => "png",
            Format::WebP | Format::WebPLossy => "webp",
        }
    }

    /// The format `file` would be copied in "as the original".
    pub fn of<'a>(file: impl ImageBytes<'a>) -> Format {
        let path = file.path();
        if crate::model::listing::is_jpeg(path) {
            Format::Jpeg
        } else if has_ext(path, &["webp"]) && webp_lossless(file) == Some(false) {
            Format::WebPLossy
        } else if has_ext(path, &["webp"]) {
            Format::WebP
        } else {
            Format::Png
        }
    }
}

/// How an image is written, as a PNG, a WebP (lossy or not) or a JPEG of a quality.
#[derive(Clone, Copy)]
enum Encoding {
    Png,
    WebP(bool),
    Jpeg(u8),
}

/// The EXIF block (camera, date, place) and XMP of `path`, for pixels written as the view
/// showed them. Their orientation is set upright, also with Auto Rotate off, where the view did
/// not turn them by it, because otherwise other programs would turn them again. The flag says
/// whether the written pixels lie a quarter turn from the stored ones, so that a PNG's DPI
/// across and down is swapped (`png_with_chunks`).
type Metadata = (Option<Vec<u8>>, Option<Vec<u8>>, bool);

/// What tells one file or folder from every other, as `disk_identity` gives it: its device and
/// inode, or its real path where the file system gives every file inode 0.
pub(crate) type DiskIdentity = Result<(u64, u64), std::path::PathBuf>;

/// How a file Glimt writes came from the image it was made from, which decides what it keeps of
/// that image's metadata. Every writer of such a file goes through `derived_metadata`,
/// `derived_xmp` and `png_with_chunks`, the one place that says it. The keywords, comment, alt
/// text, stars, camera, date and place are kept in every case.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Derived {
    /// The same pixels with another orientation, as a JPEG's turn is saved. Only the
    /// orientation changes.
    Oriented(u8),
    /// The image's own pixels written anew as the view showed them: a PNG or WebP turned. The
    /// orientation is 1, and what showed or measured the old pixels is dropped (`DROPPED_XMP`,
    /// a PNG's old copies of its EXIF and XMP, which it gets anew, and in EXIF the thumbnail,
    /// with the pixel sizes set anew). A PNG's Photoshop resources are kept without their
    /// thumbnail. Other programs' edits of the image stay, as they do on a JPEG's turn.
    Turned,
    /// A new file made from the image: a crop or a copy (Save As). It drops what `Turned` drops,
    /// and other programs' edits of the image it came from (`DROPPED_FROM_COPIES`).
    Copy,
    /// A copy for sharing (`images::shared_copy`): the image's own data byte for byte, with only
    /// the metadata the user keeps. `shared_metadata` reads what it may keep, and
    /// `SharedMetadata::written` makes the new EXIF block and XMP packet of what it keeps.
    Shared,
}

/// What a copy for sharing (`Derived::Shared`) may keep of an image's metadata: its EXIF block,
/// and the XMP properties of the image, of its sidecar and of its IPTC IIM, merged.
pub(crate) struct SharedMetadata {
    exif: Option<Vec<u8>>,
    xmp: crate::metadata::xmp::Properties,
}

impl SharedMetadata {
    /// Returns the names of the tags a copy for sharing may keep or leave out: the EXIF block's
    /// (`exif::shared_tag_names`) and the XMP properties'. The orientation and the colour space
    /// are not among them, as every copy keeps them.
    pub(crate) fn tag_names(&self) -> Vec<String> {
        let exif = self.exif.as_deref().map(exif::shared_tag_names);
        let xmp = (self.xmp.list.iter())
            .map(|(name, ..)| name.clone())
            .filter(|name| !ALWAYS_SHARED_XMP.contains(&name.as_str()));
        exif.unwrap_or_default().into_iter().chain(xmp).collect()
    }

    /// Puts the element `element` in place of the XMP property `name`, with the namespaces
    /// `namespaces` that bind its prefixes, when there is such a property.
    pub(crate) fn replace_property(
        &mut self,
        name: &str,
        element: String,
        namespaces: crate::metadata::xmp::Namespaces,
    ) {
        if let Some(property) = self.xmp.list.iter_mut().find(|(n, ..)| n == name) {
            (property.1, property.2) = (element, namespaces);
        }
    }

    /// Returns the new EXIF block (`exif::shared_block`) and XMP packet of a copy that keeps
    /// the tags `keeps` keeps, and always the orientation and the colour space. With
    /// `keeps_hdr_headroom`, a copy that leaves out an iPhone's maker note keeps its HDR
    /// headroom and gain, which its gain map needs. Each is `None` when nothing of it is kept.
    /// A property kept keeps only its own value (`xmp_packet::with_own_value_only`): a known tag
    /// written inside it goes unless `keeps` keeps that tag, and so does any tag of the image's
    /// own that is left out. The fields of a structure, such as a face region's name, are no
    /// known tags and stay with it.
    pub(crate) fn written(
        &self,
        keeps: &dyn Fn(&str) -> bool,
        keeps_hdr_headroom: bool,
    ) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
        let exif = (self.exif.as_deref())
            .and_then(|raw| exif::shared_block(raw, keeps, keeps_hdr_headroom));
        let mut kept = self.xmp.clone();
        kept.list
            .retain(|(name, ..)| ALWAYS_SHARED_XMP.contains(&name.as_str()) || keeps(name));
        let is_own_tag = |name: &str| self.xmp.list.iter().any(|(n, ..)| n == name);
        let keeps_inside = |name: &str| {
            keeps(name) || !(crate::images::shared_copy::is_known(name) || is_own_tag(name))
        };
        for (_, element, namespaces) in &mut kept.list {
            *element = crate::metadata::xmp_packet::with_own_value_only(
                element,
                namespaces,
                &keeps_inside,
            );
        }
        let xmp = (!kept.list.is_empty()).then(|| crate::metadata::xmp::packet(&kept).into_bytes());
        (exif, xmp)
    }
}

/// The proof that two names are one file, as opening each name found
/// (`same_file_by_opening`), which alone makes one. A second name of a file is removed only
/// through it (`remove_second_name`), so that no name goes on a look that a share may answer
/// from its cache.
#[must_use]
pub(crate) struct SameFile<'a> {
    /// The name to remove, a second name of the file that stays at the other name.
    second: &'a Path,
}

impl SameFile<'_> {
    /// Removes the second name of the file, which stays under the other name.
    pub(crate) fn remove_second_name(self) -> std::io::Result<()> {
        #[allow(clippy::disallowed_methods)] // a second name of the same file, opened as one
        std::fs::remove_file(self.second)
    }
}

/// Saves the view's rotation in a PNG or WebP, which have no orientation field to set. The
/// pixels are turned, and the file is written again with its ICC profile, EXIF block and XMP
/// (keywords, comment, and alt text other programs wrote into it). PNG and lossless WebP keep
/// every pixel. A lossy WebP is encoded again by ffmpeg at `webp_quality`, and gets its ICC
/// profile, EXIF block and XMP back afterwards. The new file replaces the old in one rename.
/// shortcut: a PNG with a palette or of 1, 2 or 4-bit grey is written in 8-bit RGB(A) or grey,
/// as the image crate writes neither, so its file grows; write it with the png crate if that
/// is reported.
pub fn save_rotated(
    path: &Path,
    rotate: bool,
    turns: u8,
    mirrored: bool,
    webp_quality: u8,
) -> Result<(), ShownText> {
    let named = path;
    // Through a symlink, the new file is renamed over the file it points to, not over the link.
    let path = &std::fs::canonicalize(path).map_err(|e| ShownText::of_error(&e))?;
    // A read-only file is refused before the whole image is decoded and encoded for nothing.
    crate::files::file_io::check_writable(path).map_err(|e| ShownText::of_error(&e))?;
    // Taken before any read, so a file changed while it is turned is not written over.
    let read = crate::files::file_io::fingerprint_before_reading(path)
        .map_err(|e| ShownText::of_error(&e))?;
    if !has_ext(path, &["png", "webp"]) {
        return Err(tr("only JPEG, PNG and WebP can store the rotation"));
    }
    let out = turned_file(path, rotate, turns, mirrored, webp_quality)?;
    replace_with_sidecar(path, named, read, out, Derived::Turned)
}

/// The PNG or WebP at `path` turned as `save_rotated` turns it, encoded with its metadata. The
/// file is read once (`Source`), and every step takes what it needs from that read. A file that
/// cannot be read, also one too large to be read whole, is refused with its name, because the
/// turn writes it anew and would lose what it could not read. The read is given back to the
/// budget before `replace_with_sidecar` waits for the sidecar's lock.
fn turned_file(
    path: &Path,
    rotate: bool,
    turns: u8,
    mirrored: bool,
    webp_quality: u8,
) -> Result<Vec<u8>, ShownText> {
    let _job = start_decode_job();
    let source = &Source::read(path).map_err(|e| metadata_not_read(path, e))?;
    if animated(source)? {
        return Err(tr("animated images are not turned"));
    }
    let png = has_ext(path, &["png"]);
    let encoding = match png {
        true => Encoding::Png,
        false => Encoding::WebP(webp_lossless(source) == Some(false)),
    };
    let (img, icc) = load_icc(source, rotate)?;
    let img = turned(img, turns, mirrored);
    let size = (img.width(), img.height());
    let (exif, xmp, quarter) = derived_metadata(source, rotate, turns, size, Derived::Turned)?;
    let out = encode(
        Some(source),
        img,
        icc,
        exif,
        xmp,
        encoding,
        quarter,
        webp_quality,
    )?;
    match png {
        true => png_with_photoshop_resources(&out, source),
        false => Ok(out),
    }
}

/// Replaces the image at `real` with `out` and makes the sidecar of `named`, the name the list
/// shows, say what the new image does (`how`). The sidecar is changed only once the file is
/// writable and still there and `out` is on disk beside it. Before, the sidecar was changed
/// first, so a read-only image or a full disk left a sidecar that said the image was turned.
/// The rename after it can still fail (a file held open on a share), and then the sidecar's old
/// text is written back. This is the one way an image and its sidecar are written again
/// together, for a JPEG's orientation and a PNG or WebP turned. `read` is the fingerprint of
/// the image that `out` was made from (`file_io::replace_existing`).
pub(crate) fn replace_with_sidecar(
    real: &Path,
    named: &Path,
    read: FileFingerprint,
    out: Vec<u8>,
    how: Derived,
) -> Result<(), ShownText> {
    // The fingerprint finds a copier that wrote on after the read, but not one that paused
    // meanwhile. The file's own end shows that it is not all there yet.
    // The file counts in the decodes' budget while it is looked at. The job ends before the
    // sidecar's lock is taken, so that the budget is never held while a lock is waited for.
    {
        let _job = crate::images::decode::start_decode_job();
        let bytes =
            crate::images::decode::read_limited(real).map_err(|e| ShownText::of_error(&e))?;
        if let Some(why) = why_cut_short(&bytes, changed_lately(read.2)) {
            return Err(why);
        }
    }
    let step = |lock: &crate::metadata::xmp::SidecarLock| derive_sidecar(lock, named, how);
    replace_with_sidecar_locked(real, named, read, out, step)
}

/// Returns whether a file last changed at `modified` (seconds and nanoseconds since 1970, as a
/// fingerprint holds it) was changed within the last minute, or less than a minute ahead of
/// this computer's clock (a share's clock may run ahead). A file still being copied in was.
fn changed_lately(modified: (i64, i64)) -> bool {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    (now - modified.0).abs() < 60
}

/// Returns why the JPEG, PNG or WebP `data` is not turned when it `looks_cut_short`, and `None`
/// when it does not. A JPEG whose image data is not reached may be damaged before it, as well
/// as still being copied, so it is not called the one. `changed_lately` says whether the file
/// was changed in the last minute.
fn why_cut_short(data: &[u8], changed_lately: bool) -> Option<ShownText> {
    if !looks_cut_short(data, changed_lately) {
        return None;
    }
    if data.starts_with(&[0xff, 0xd8]) && exif::jpeg_scan_start(data).is_none() {
        return Some(tr("the file looks incomplete or damaged"));
    }
    Some(tr(
        "the file looks incomplete, as if it is still being copied",
    ))
}

/// Returns whether the JPEG, PNG or WebP `data` ends before its own end shows. That is a JPEG
/// with no end marker (FF D9) after its image data, or shorter than its own lengths say of what
/// follows that image (`jpeg_trailer_is_cut`), a PNG without its IEND chunk or with a chunk
/// longer than the file, or a WebP shorter than its RIFF header says. A file that is still being
/// copied in looks so.
///
/// The lengths of what follows a JPEG's image are counted only when the file `changed_lately`.
/// They are the file's own words, and an editor may leave them wrong. So an older file whose
/// lengths do not add up is turned, and it keeps what follows its image byte for byte. Before,
/// such a file was refused for good, as if it were still being copied.
fn looks_cut_short(data: &[u8], changed_lately: bool) -> bool {
    if data.starts_with(&[0xff, 0xd8]) {
        // Inside the image data, a 0xff byte is always followed by 0 or a restart marker.
        let scan = crate::metadata::exif::jpeg_scan_start(data);
        let eoi =
            scan.and_then(|s| Some(s + data[s..].windows(2).position(|w| w == [0xff, 0xd9])?));
        return eoi.is_none_or(|eoi| changed_lately && jpeg_trailer_is_cut(data, eoi + 2));
    }
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        let mut i = 8;
        while let Some(head) = data.get(i..i + 8) {
            let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
            // The chunk's length, type, data and CRC.
            let next = i.saturating_add(12).saturating_add(len);
            if next > data.len() {
                return true;
            }
            if &head[4..] == b"IEND" {
                return false;
            }
            i = next;
        }
        return true;
    }
    if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        let size = u32::from_le_bytes([data[4], data[5], data[6], data[7]]) as usize;
        return data.len() < 8 + size;
    }
    false
}

/// Returns whether what follows the main image of the JPEG `data`, which ends at `image_end`, is
/// shorter than the file's own lengths say: the images that its MPF index names (a camera's
/// second image, a gain map), the items of its XMP directories (`appended_items_length`), or
/// the video at the end that `GCamera:MicroVideoOffset` counts back to (a phone's motion
/// photo). An offset of 0 means that the photo has no video. The XMP is read in the main packet
/// and in the extended one (`jpeg_xmp_packets`). The first end marker is only the main image's
/// end, so a copy that paused in the video passed before and was written back without the rest.
/// Data that none of them names is no matter.
fn jpeg_trailer_is_cut(data: &[u8], image_end: usize) -> bool {
    if image_end >= data.len() {
        return false;
    }
    let mpf = exif::jpeg_segment_with(data, 0xe2, b"MPF\0");
    // The offsets count from the index's TIFF header, after "MPF\0".
    let mpf_end = mpf.and_then(|(at, body)| {
        let entries = exif::mp_entries(body)?;
        let ends = entries.iter().filter(|e| e[2] != 0);
        ends.map(|&[_, size, offset]| at as u64 + 4 + offset as u64 + size as u64)
            .max()
    });
    let packets = jpeg_xmp_packets(data);
    // The Dynamic Depth spec lets a namespace be declared in either packet, so the
    // declarations of both count for a prefix that is bound to nothing where it is written
    // (`TopLevelProperty::is_in`).
    let declared: std::collections::HashSet<(&str, &str)> = (packets.iter())
        .flat_map(|xmp| xmp.namespace_declarations_with_default())
        .collect();
    let (mut items_length, mut offset) = (0, None);
    for xmp in &packets {
        // Only the photo's own properties count, not those of another document inside one,
        // such as a placed image in xmpMM:Pantry.
        let properties = xmp.top_level_properties();
        // A directory in each packet describes the same bytes, as two in one packet do.
        items_length = appended_items_length(xmp, &properties, &declared).max(items_length);
        let found = (properties.iter())
            .find(|found| found.is_in(&declared, &[GOOGLE_CAMERA], "MicroVideoOffset"));
        let value = found.and_then(|found| found.value_text());
        offset = offset.or(value.and_then(leading_number));
    }
    let offset = offset.filter(|&back| back != 0);
    let video_is_cut = offset.is_some_and(|back| {
        let start = (data.len() as u64)
            .checked_sub(back)
            .filter(|&s| s >= image_end as u64);
        let start = start.map(|s| s as usize);
        start.and_then(|s| data.get(s + 4..s + 8)) != Some(b"ftyp")
    });
    let length = data.len() as u64;
    video_is_cut
        || mpf_end.is_some_and(|end| length < end)
        || length < image_end as u64 + items_length
}

/// Returns the XMP packets of the JPEG `data`: its main packet, and the extended packet that
/// the main one names in xmpNote:HasExtendedXMP (`exif::jpeg_extended_xmp`), or an empty one
/// when it names none. The Dynamic Depth spec says that "If the Device element is more than 64K
/// (true of most Dynamic Depth files), the rules of XMP force the Device and its children out
/// of the main XMP section and into the extended section", and Android's writer always puts
/// it there.
///
/// The extended packet is empty too when it does not join, as when a tool dropped a part of it,
/// or when it is longer than `exif::MAX_EXTENDED_XMP`, which no camera writes.
/// This is read only once the image data and its end marker are found, and every part of the
/// extended XMP comes before the image data, so a copy still coming in has them all. A part
/// missing is a writer's doing, then, not a copy cut short. Before, such a whole file was
/// refused as if it were still being copied.
fn jpeg_xmp_packets(data: &[u8]) -> [Packet; 2] {
    let main = exif::jpeg_segment_with(data, 0xe1, b"http://ns.adobe.com/xap/1.0/\0");
    let main = main.map_or_else(String::new, |(_, body)| {
        String::from_utf8_lossy(body).into_owned()
    });
    let main = Packet::from_bytes(main.into_bytes());
    // The main packet names its extended packet itself, so no other packet binds its prefix.
    let nowhere_else = std::collections::HashSet::new();
    let properties = main.top_level_properties();
    let guid = (properties.iter())
        .find(|found| found.is_in(&nowhere_else, &[XMP_NOTE], "HasExtendedXMP"))
        .and_then(|found| found.value_text())
        .map(|guid| guid.trim().to_owned());
    let Some(guid) = guid else {
        return [main, Packet::default()];
    };
    let extended = exif::jpeg_extended_xmp(data, guid.as_bytes()).unwrap_or_default();
    // A packet in UTF-8, as XMP must be, is taken as it is, not copied.
    let extended = String::from_utf8(extended)
        .unwrap_or_else(|bad| String::from_utf8_lossy(bad.as_bytes()).into_owned());
    [main, Packet::from_bytes(extended.into_bytes())]
}

/// Returns the length of what a JPEG's XMP `xmp` says follows its main image, from the
/// directories among its top-level `properties`. Google's Container:Directory lists a motion
/// photo's video and an Ultra HDR photo's gain map, and Dynamic Depth's Device:Container (a
/// Pixel's portrait photo, Android's depth photo) holds a directory of its own of the depth
/// images. The names are read by their namespaces in `declared`
/// (`xmp_packet::is_in_namespace`), not by their prefixes, as ExifTool 12.87 and later write
/// GContainer and GItem.
///
/// Each directory describes the same bytes after the main image. The Ultra HDR, Motion Photo
/// and Dynamic Depth specs each say that "Media items must be located in the container file in
/// the same order as the media item elements in the directory and must be tightly packed".
/// Dynamic Depth adds that an item's place is found "by summing the Length's of the preceding
/// secondary item resources to the length of the primary image encoding plus Padding if
/// specified", where the Padding is the first item's. So a directory's length is its first
/// item's Padding and the Length and Padding of each item after it. A photo with both
/// directories names its depth images in each, so the longest directory is the length, not the
/// sum. Before, the two were added up, and a whole portrait photo that had both was taken for
/// one still being copied. The first item's Padding was not counted either, so a copy cut in
/// that many last bytes was turned.
fn appended_items_length(
    xmp: &Packet,
    properties: &[TopLevelProperty],
    declared: &std::collections::HashSet<(&str, &str)>,
) -> u64 {
    let is =
        |found: &TopLevelProperty, uris: &[&str], local: &str| found.is_in(declared, uris, local);
    let directories = properties.iter().filter(|found| {
        !found.is_attribute()
            && (is(found, &CONTAINERS, "Directory") || is(found, &[DEPTH_DEVICE], "Container"))
    });
    let field = |fields: &[TopLevelProperty], local: &str| {
        let found = fields.iter().find(|found| is(found, &ITEMS, local));
        (found.and_then(|found| found.value_text())).and_then(leading_number)
    };
    let mut longest = 0;
    for directory in directories {
        let is_item = |name: &[u8]| {
            crate::metadata::xmp_packet::is_in_namespace(name, declared, &CONTAINERS, "Item")
        };
        let items = xmp.structure_items(directory, is_item);
        // The items are read in every form XMP writes them in, also as the elements that
        // ExifTool writes. The first item is the main image, whose own Length is not counted.
        let first = items.first().and_then(|first| field(first, "Padding"));
        let mut length = first.unwrap_or(0);
        for fields in items.iter().skip(1) {
            for local in ["Length", "Padding"] {
                length = field(fields, local).unwrap_or(0).saturating_add(length);
            }
        }
        longest = longest.max(length);
    }
    longest
}

/// Returns the number that an XMP value `value` starts with, after its blanks, or `None` when
/// it starts with no digit.
fn leading_number(value: &str) -> Option<u64> {
    let value = value.trim_start();
    let digits = value
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(value.len());
    value[..digits].parse().ok()
}

/// Replaces the image at `real` with `out` after `step` changed the sidecar of `named`. The
/// sidecar's lock (`xmp::lock_sidecar`) is held from the step until the image has its new name. A
/// move in another window holds the same lock, so it moves the image and its sidecar together, both
/// before the step or both after the image is replaced. Before, the lock was let go after the step,
/// and a rename in that moment took the changed sidecar to the new name while the image, found
/// gone, was left as it was. `step` returns how to write the sidecar's old text back, which runs
/// when the image's rename surely was not done.
fn replace_with_sidecar_locked<'a>(
    real: &Path,
    named: &'a Path,
    read: FileFingerprint,
    out: Vec<u8>,
    step: impl FnOnce(&crate::metadata::xmp::SidecarLock) -> Result<SidecarUndo<'a>, ShownText>,
) -> Result<(), ShownText> {
    let lock = std::cell::OnceCell::new();
    let before = || {
        let lock = lock.get_or_init(|| crate::metadata::xmp::lock_sidecar(named));
        let undo = step(lock).map_err(std::io::Error::other)?;
        Ok(move |failed| {
            undo(lock, failed).map_err(|e| match failed {
                RenameFailed::NotDone => {
                    std::io::Error::other(crate::tf!("its sidecar was not put back: {e}", e))
                }
                RenameFailed::MayHaveBeenDone => std::io::Error::other(e),
            })
        })
    };
    crate::files::file_io::replace_existing(real, out, read, before)
        .map_err(|e| ShownText::of_error(&e))?;
    // Without the sidecar's lock, as in `save_copy_with_sidecar`.
    drop(lock);
    crate::files::journal::note_written_anew(named, read);
    Ok(())
}

/// The copy of `path` that `how` asks for, encoded, with the sidecar of `path` unless stripped,
/// and its format. It has its profile, and unless stripped its EXIF (upright) and XMP. JPEG and a
/// lossy WebP are at their quality (the WebP through ffmpeg), and PNG and lossless WebP are
/// without loss.
pub fn copy_bytes(path: &Path, how: &CopyAs) -> Result<(MadeCopy, Format), ShownText> {
    // The file read counts in the decodes' budget until the copy is made.
    let _job = start_decode_job();
    let (bytes, format) = match source_of_copy(path)? {
        Some(source) => copy_from(&source, Some(&source), how),
        None => copy_from(path, None, how),
    }?;
    // A sidecar that cannot be read leaves no copy, and one that is a link counts as none,
    // because what it points to (a private key) is not the photo's.
    let sidecar = match how.strip {
        true => None,
        false => crate::metadata::xmp::own_sidecar(path).map_err(|e| {
            let side = crate::metadata::xmp::sidecar(path);
            crate::untranslated!("{name}: {e}", name = escaped_name(&side), e)
        })?,
    };
    // The file is looked at once, after every read of it and of its sidecar, so a file that
    // took the name before a read or during one is refused, and nothing is read after the look.
    // A file too large to be read whole is read twice, for its pixels and for its metadata.
    how.is_still_the_file_shown(path)?;
    Ok((MadeCopy { bytes, sidecar }, format))
}

/// Reads the file at `path` that a copy is made of, once (`Source`). Returns `None` for a file
/// too large to be read whole, such as a large scan, whose copy is read from the file. Returns
/// an error that names it when it could not be read, so that no copy is made without its
/// metadata.
fn source_of_copy(path: &Path) -> Result<Option<Source>, ShownText> {
    match Source::read(path) {
        Ok(source) => Ok(Some(source)),
        Err(e) if e.kind() == std::io::ErrorKind::FileTooLarge => Ok(None),
        Err(e) => Err(metadata_not_read(path, e)),
    }
}

/// `copy_bytes` of `file`, whose PNG chunks are taken from `source`, the same file read.
/// Without a source, for a file too large to be read whole, the metadata is read from the file
/// as the panel reads it, and a PNG's chunks after its pixels are not kept.
fn copy_from<'a>(
    file: impl ImageBytes<'a>,
    source: Option<&Source>,
    how: &CopyAs,
) -> Result<(Vec<u8>, Format), ShownText> {
    if animated(file)? {
        return Err(tr("animated images are not saved as a copy"));
    }
    let format = how.format.unwrap_or_else(|| Format::of(file));
    let encoding = match format {
        Format::Jpeg => Encoding::Jpeg(how.jpeg_quality),
        Format::Png => Encoding::Png,
        Format::WebP => Encoding::WebP(false),
        Format::WebPLossy => Encoding::WebP(true),
    };
    let (img, icc) = pixels(file, how)?;
    let size = (img.width(), img.height());
    // A PNG's other chunks hold as they were, because a DPI is no different for a part. They
    // are dropped when stripped, because the text chunks may say where and by whom.
    let source = source.filter(|_| !how.strip);
    let (exif, xmp, quarter) = match how.strip {
        true => (None, None, false),
        false => derived_metadata(file, how.rotate, how.turns, size, Derived::Copy)?,
    };
    let out = encode(
        source,
        img,
        icc,
        exif,
        xmp,
        encoding,
        quarter,
        how.webp_quality,
    )?;
    Ok((out, format))
}

/// The pixels of `file` as `how` asks for them, with its ICC profile. That is the page shown,
/// turned as shown, the part, and smaller. Every copy of the shown image starts from these,
/// whether it is saved or put on the clipboard. The caller looks at the file after its last read
/// of it (`CopyAs::is_still_the_file_shown`).
fn pixels<'a>(
    file: impl ImageBytes<'a>,
    how: &CopyAs,
) -> Result<(image::DynamicImage, Option<Vec<u8>>), ShownText> {
    let (img, icc) = crate::images::decode::load_page(file, how.page, how.rotate)?;
    let mut img = turned(img, how.turns, how.mirrored);
    if let Some([x, y, width, height]) = how.crop {
        if width == 0 || height == 0 || x + width > img.width() || y + height > img.height() {
            return Err(tr("the part is outside the image"));
        }
        img = img.crop_imm(x, y, width, height);
    }
    if let Some(long) = how.long_side {
        img = shrink_to_long_side(img, long.max(1))?;
    }
    Ok((img, icc))
}

/// A frame or page `img`, in sRGB, as the PNG that Save This Frame and Export Frames write.
/// It is turned as the view showed it (`how`), as Save As turns its copy. Before, a frame
/// saved from a turned view came out unturned. It goes through `encode` as every copy does, so
/// a 32-bit float page is written in 16 bits.
pub fn frame_png(img: image::DynamicImage, how: &CopyAs) -> Result<MadeCopy, ShownText> {
    let img = turned(img, how.turns, how.mirrored);
    let bytes = encode(None, img, None, None, None, Encoding::Png, false, 0)?;
    Ok(MadeCopy {
        bytes,
        sidecar: None,
    })
}

/// The image as `how` shows it, in sRGB, for Edit → Copy Image. That copied the image
/// unturned, and only its first page.
pub fn shown_image(path: &Path, how: &CopyAs) -> Result<image::DynamicImage, ShownText> {
    let (img, icc) = pixels(path, how)?;
    // The file is looked at after it was read, so a file that took the name before the read or
    // during it is refused alike.
    how.is_still_the_file_shown(path)?;
    Ok(crate::images::colour::to_srgb(img, icc.as_deref()))
}

/// Shrinks `img` so its longest side is `long` at most, by Lanczos3, which is sharp, for a copy
/// kept.
fn shrink_to_long_side(
    img: image::DynamicImage,
    long: u32,
) -> Result<image::DynamicImage, ShownText> {
    let (w, h) = (img.width(), img.height());
    if w.max(h) <= long {
        return Ok(img);
    }
    let scale = long as f64 / w.max(h) as f64;
    let size = |side: u32| ((side as f64 * scale).round() as u32).max(1);
    let mut small = image::DynamicImage::new(size(w), size(h), img.color());
    let opts = fast_image_resize::ResizeOptions::new().resize_alg(
        fast_image_resize::ResizeAlg::Convolution(fast_image_resize::FilterType::Lanczos3),
    );
    fast_image_resize::Resizer::new()
        .resize(&img, &mut small, &opts)
        .map_err(|e| ShownText::of_error(&e))?;
    Ok(small)
}

/// Returns the name of `path` without its extension, as its bytes, with `more` after it, as a
/// copy's name beside it. A name that is not UTF-8 is kept as it is, not made "caf\u{FFFD}".
pub(crate) fn stem_with_suffix(path: &Path, more: &str) -> std::ffi::OsString {
    let mut name = path.file_stem().unwrap_or_default().to_owned();
    name.push(more);
    name
}

/// Saves the part `how.crop` of the image as a new file beside it, "NAME-cropped.EXT" or
/// "NAME-cropped-2.EXT" …, never over another file, nor at a name whose sidecar is there, nor at
/// a name of `held_at_start`, which a job log cut short holds for the marks of a photo that it
/// moved or deleted (`FileOperations::names_held_at_start`). The crop takes the marks of its
/// image, which would replace those. Its sidecar is copied too. Returns the new file, and when
/// its sidecar could not be written, why (`save_copy_with_sidecar`).
pub fn save_cropped(
    path: &Path,
    how: &CopyAs,
    held_at_start: &std::collections::HashSet<std::path::PathBuf>,
) -> Result<(std::path::PathBuf, Option<ShownText>), ShownText> {
    let (copy, format) = copy_bytes(path, how)?;
    // The original's own spelling (.jpeg, .JPG) where the format is the same.
    let ext = match path.extension().and_then(|e| e.to_str()) {
        Some(e) if how.format.is_none() && Format::of(path) == format && format != Format::Png => {
            e.to_owned()
        }
        Some(e) if format == Format::Png && e.eq_ignore_ascii_case("png") => e.to_owned(),
        _ => format.ext().to_owned(),
    };
    for n in 1.. {
        let name = match n {
            1 => stem_with_suffix(path, &format!("-cropped.{ext}")),
            _ => stem_with_suffix(path, &format!("-cropped-{n}.{ext}")),
        };
        let new = path.with_file_name(name);
        if held_at_start.contains(&new) {
            continue;
        }
        match save_copy_with_sidecar(&copy, &new, None) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(ShownText::of_error(&e)),
            Ok(sidecar_failed) => return Ok((new, sidecar_failed)),
        }
    }
    unreachable!()
}

/// Saves `copy`, a copy of an image, as `new`. It goes over a file there only when `replace` is
/// that file's fingerprint, taken when the file dialog asked about it, and only while the file
/// there is still that one. The copy gets the sidecar read with it, or none when it has none. A
/// sidecar at `new`'s name belongs to the replaced file, and its keywords and comment are not
/// the copy's. So it is set aside before the copy takes the name, put back when the rename surely
/// failed, and removed after it. When a share cannot tell whether the rename was done, the error
/// names where it was set aside. The copy's is made new,
/// never written through a link there, which a downloaded folder may have pointed at any file of
/// the user's (~/.bashrc). A name without a file but with a sidecar is not free: that sidecar
/// was left without its image, and may be the only copy of its keywords. A copy whose sidecar is
/// to be written is refused before it takes its name when the sidecar's name is too long. This
/// is the one way a copy is saved, for Crop, Save As and Save This Frame. Returns, when the copy
/// was saved but its sidecar could not be written, why, as the copy is there all the same.
pub(crate) fn save_copy_with_sidecar(
    copy: &MadeCopy,
    new: &Path,
    replace: Option<crate::files::file_io::FileFingerprint>,
) -> std::io::Result<Option<ShownText>> {
    use std::io::Write;
    // The lock of the copy's sidecar is held, as every writer of a sidecar holds it. A keyword
    // written to the replaced file from another window then waits, rather than landing between
    // the old sidecar's removal and the new one's creation. The image is written beside its name
    // before the lock is taken, because that is the slow part on a share, and other sidecars with
    // the same sidecar lock number would wait for it. The lock is taken before the image takes
    // its name and is held until the copy's sidecar is in place.
    let mut lock = None;
    let (out, source) = (&copy.bytes, copy.sidecar.clone());
    let side = crate::metadata::xmp::sidecar(new);
    let named =
        |e: std::io::Error| std::io::Error::new(e.kind(), format!("{}: {e}", escaped_name(&side)));
    // No sidecar can be at a name too long for its file system, and a copy without one needs
    // none. A copy that needs one is refused before it takes its name.
    let needs_no_sidecar_there =
        |e: &crate::files::file_io::StepError| e.is_name_too_long() && source.is_none();
    // A copy that took its name is saved, also when its folder's sync failed after that. Its
    // sidecar is still written and the replaced file's put away, and the sync is told.
    let not_on_disk = match replace {
        // The replaced file's sidecar is set aside after the image is written beside it and
        // before the image takes the name, and put back when the rename surely failed (a file
        // held open on a share). A failed write leaves the file and its sidecar, and a sidecar
        // that cannot be set aside leaves the file, never with the copy's pixels under its own
        // keywords and stars. A link there is set aside itself, not the file it points to.
        // Another file put at the name since the dialog asked is left alone.
        Some(asked_about) => {
            let aside = crate::files::file_io::tmp_path(&side);
            let mut aside_log = None;
            let replaced = crate::files::file_io::replace_name_with(
                new,
                |f| f.write_all(out),
                || {
                    crate::files::file_io::is_still_the_file(
                        new,
                        crate::files::file_io::KnownAs::fingerprint(asked_about),
                    )?;
                    lock = Some(crate::metadata::xmp::lock_sidecar(new));
                    // A folder at the sidecar's name is not the replaced file's sidecar.
                    if crate::files::file_io::is_surely_dir(&side) {
                        return Err(named(std::io::Error::from_raw_os_error(libc::EISDIR)));
                    }
                    // A kill before the sidecar is back or removed would leave it hidden for
                    // good, so it is written down first, as a delete for good does.
                    aside_log = log_set_aside(new, &side, &aside);
                    let found = crate::metadata::xmp::sidecar_found(new);
                    let set_aside =
                        crate::files::file_io::put_aside(Checked::sidecar_found(&found), &aside);
                    let set_aside = set_aside.map(|(renamed, made)| {
                        renamed.stands_alone(StandsAlone::SyncedByWriteBeside);
                        made
                    });
                    let made = is_set_aside(set_aside, &side, &aside, needs_no_sidecar_there)?;
                    let (aside, side) = (&aside, &side);
                    // The sidecar is put back, never over one another program wrote meanwhile.
                    Ok(move |failed| match (made, failed) {
                        (Some(made), RenameFailed::NotDone) => {
                            let put_back = rename_never_over(Checked::put_aside(&made), side);
                            let put_back = put_back.map(|renamed| {
                                renamed.stands_alone(crate::files::file_io::StandsAlone::TakenBack)
                            });
                            put_back.map_err(|e| {
                                let e = crate::untranslated!(
                                    "{name}: {e}",
                                    name = escaped_name(aside),
                                    e
                                );
                                std::io::Error::other(crate::tf!(
                                    "its sidecar was not put back: {e}",
                                    e
                                ))
                            })
                        }
                        (None, RenameFailed::NotDone) => Ok(()),
                        (made, RenameFailed::MayHaveBeenDone) => {
                            Err(left_as_it_is(made.is_some(), aside, side))
                        }
                    })
                },
            );
            let not_on_disk = crate::files::file_io::named_but_not_on_disk(replaced)?;
            #[allow(clippy::disallowed_methods)] // the replaced file's sidecar, set aside
            // Not told: the replaced file's sidecar left under a hidden name takes no file's
            // place, and the copy is saved.
            let _ = std::fs::remove_file(&aside);
            // A Save As that fails drops its log instead, which stays for the next start: it
            // gives the sidecar back when the replaced file is still there as it was.
            if let Some(log) = aside_log {
                log.remove_once_forgotten();
            }
            not_on_disk
        }
        // A file of that name is not touched, nor a sidecar there, because the copy is refused
        // first.
        None => write_new_copy(new, out, source.is_some(), &mut lock)?,
    };
    let sidecar_failed = write_copys_sidecar(new, &side, source, not_on_disk);
    // Without the sidecar's lock, which another window's write of the sidecar waits for.
    drop(lock);
    if let Some(asked_about) = replace {
        crate::files::journal::note_written_anew(new, asked_about);
    }
    Ok(sidecar_failed)
}

/// Writes `out` as the new file `new`, a name that no file has, never over one made meanwhile.
/// The lock of its sidecar is taken into `lock` just before the copy takes its name, and a
/// sidecar there refuses it, as one that is not to be written (`has_source` false) would else
/// stay with the copy (`xmp::check_no_sidecar`). Returns the error of the folder's sync when the
/// copy took its name but may not be on disk with it (`named_but_not_on_disk`).
fn write_new_copy(
    new: &Path,
    out: &[u8],
    has_source: bool,
    lock: &mut Option<crate::metadata::xmp::SidecarLock>,
) -> std::io::Result<Option<std::io::Error>> {
    use std::io::Write;
    let written = crate::files::file_io::write_beside(
        crate::files::file_io::Readers::AsUsual,
        &crate::files::file_io::tmp_path(new),
        new,
        |f| f.write_all(out),
        |tmp| {
            let sidecar_lock = lock.insert(crate::metadata::xmp::lock_sidecar(new));
            crate::metadata::xmp::check_no_sidecar(new, has_source, sidecar_lock)?;
            // Glimt's own: the copy under its temporary name, given its name never over a file.
            (rename_never_over(tmp, new))
                .map(|renamed| renamed.stands_alone(StandsAlone::SyncedByWriteBeside))
                .map_err(std::io::Error::from)
        },
    );
    crate::files::file_io::named_but_not_on_disk(written)
}

/// Returns what Save As tells when it is not known whether the copy took the name of the file
/// it replaces. Nothing is moved on a guess: the marks and stars of that file stay at the name,
/// and its sidecar `side`, when it was set aside (`is_set_aside`), stays at the hidden name
/// `aside`.
fn left_as_it_is(is_set_aside: bool, aside: &Path, side: &Path) -> std::io::Error {
    let marks = marks_left_at_the_name();
    std::io::Error::other(match is_set_aside {
        true => ShownText::join(
            [
                &crate::tf!(
                    "it is not known whether the copy took the name, so the sidecar of the file there was left at {aside}; if that file is still there, give its sidecar back its name {sidecar}",
                    aside = escaped_name(aside),
                    sidecar = escaped_name(side)
                ),
                &marks,
            ],
            &ShownText::untranslated("; "),
        ),
        false => marks,
    })
}

/// Returns what Save As tells when it is not known whether the copy took the name of the file
/// it replaces, whose marks and stars are then left at that name.
fn marks_left_at_the_name() -> crate::support::format::ShownText {
    tr(
        "it is not known whether the copy took the name, so the marks and stars of the file there were left at the name; if the copy took it, they are not the copy's",
    )
}

/// Writes down in a delete's log, before it is done, that Save As sets `side`, the sidecar of
/// the file at `new` that it replaces, aside under the hidden name `aside`. The next start
/// gives it back when Glimt was killed while the file there is still as the log knew it
/// (`journal::deletes_cut_short`). Returns the log, held until the sidecar is back or removed,
/// and `None` when it could not be written, which is told, as the Save As goes on without it as
/// a delete does. Returns `None` too when no sidecar is surely at `side`, as nothing is set
/// aside then. A look that failed counts the sidecar as there.
fn log_set_aside(
    new: &Path,
    side: &Path,
    aside: &Path,
) -> Option<crate::files::journal::DeleteLog> {
    if crate::files::file_io::is_surely_gone(side) {
        return None;
    }
    #[cfg(not(test))]
    let dir = crate::files::job_log::jobs_dir()?;
    #[cfg(test)]
    let dir = ASIDE_LOG_DIR.with_borrow(Clone::clone)?;
    let told = |e: std::io::Error| {
        crate::files::file_io::save_failed(crate::tf!("{name}: {e}", name = escaped_name(&dir), e));
    };
    let mut log = crate::files::journal::start_delete_log(&dir, "delete", None)
        .map_err(told)
        .ok()?;
    log.note(&[new.to_path_buf()]);
    log.note_aside(new, &[(side.to_path_buf(), aside.to_path_buf())]);
    if let Some(e) = log.take_failure() {
        told(e);
    }
    Some(log)
}

/// Writes `xmp`, the sidecar of the image a copy is made from, as `side`, the sidecar of the
/// copy `new`, which has its name now. A copy or a sidecar whose folder's sync failed
/// (`not_on_disk`) is there, and the sync is told. Returns why the sidecar could not be written,
/// which is told with the copy saved.
fn write_copys_sidecar(
    new: &Path,
    side: &Path,
    xmp: Option<Vec<u8>>,
    not_on_disk: Option<std::io::Error>,
) -> Option<ShownText> {
    let written = xmp.map(|xmp| {
        let copys = derived_xmp(&Packet::from_bytes(xmp), Derived::Copy);
        crate::files::file_io::create_file(side, copys.bytes_to_write())
    });
    let (sidecar_not_on_disk, sidecar_failed) =
        match crate::files::file_io::named_but_not_on_disk(written.unwrap_or(Ok(()))) {
            Ok(not_on_disk) => (not_on_disk, None),
            Err(e) => (
                None,
                Some(crate::untranslated!(
                    "{name}: {e}",
                    name = escaped_name(side),
                    e
                )),
            ),
        };
    if let Some(e) = not_on_disk.or(sidecar_not_on_disk) {
        crate::files::file_io::save_failed(crate::tf!(
            "{file} was saved, but it may not be on the disk yet: {e}",
            file = escaped_name(new),
            e
        ));
    }
    sidecar_failed
}

/// Returns the sidecar that Save As set aside, `side`, the sidecar of the file it replaces, at the
/// hidden name `aside`, from `set_aside`, the result of that rename. Returns `None` for a sidecar
/// not there, which is no sidecar set aside, and for one that `needs_no_sidecar_there` says no
/// sidecar can be at. Returns the error to tell otherwise. Whether the rename may have been done is
/// judged by `may_have_been_done` alone, after `rename_never_over` judged it by the names
/// (`done_after_all`): then the user is told both names. NotFound counts as no sidecar only when
/// the rename surely did nothing, as a share that resent the rename answers ENOENT for a rename
/// that it did. Before, a NotFound was judged here by looks at the two names, and a hidden name
/// that a share's cache showed empty counted as no sidecar, which was then removed with the hidden
/// name after the save.
fn is_set_aside(
    set_aside: Result<crate::files::file_io::PutAside, crate::files::file_io::StepError>,
    side: &Path,
    aside: &Path,
    needs_no_sidecar_there: impl Fn(&crate::files::file_io::StepError) -> bool,
) -> std::io::Result<Option<crate::files::file_io::PutAside>> {
    match set_aside {
        Ok(made) => Ok(Some(made)),
        Err(e) if needs_no_sidecar_there(&e) => Ok(None),
        // A share may have set the sidecar aside and lost its answer, which
        // `rename_never_over` could not tell from the names. Nothing is put back on a guess, so
        // the user is told both of its names.
        Err(e) if e.may_have_been_done() => Err(may_be_set_aside(e, side, aside)),
        // The rename surely did nothing, and nothing is at the sidecar's name.
        Err(e) if e.found_nothing() => Ok(None),
        Err(e) => Err(std::io::Error::other(format!(
            "{}: {e}",
            escaped_name(side)
        ))),
    }
}

/// Returns the error of Save As when setting `side`, the sidecar of the file it replaces, aside
/// at the hidden name `aside` failed with `e`, which may mean that it was set aside all the
/// same (a share that lost its answer). It names both names, as nothing puts it back on a guess.
fn may_be_set_aside(
    e: crate::files::file_io::StepError,
    side: &Path,
    aside: &Path,
) -> std::io::Error {
    std::io::Error::other(crate::tf!(
        "the file there was not replaced, but its sidecar {sidecar} may have been set aside as {aside}; if it is not at its own name, give it back that name ({e})",
        sidecar = escaped_name(side),
        aside = escaped_name(aside),
        e
    ))
}

/// Returns what the window tells of the copy `new` saved: that it was saved, or, when its
/// sidecar `sidecar_failed` could not be written, a failed write that names the copy too, as
/// it is there all the same.
pub(crate) fn told_saved(
    new: &Path,
    sidecar_failed: Option<ShownText>,
) -> crate::support::threads::Told {
    let file = escaped_name(new);
    match sidecar_failed {
        None => crate::support::threads::Told::Notice(crate::tf!("Saved {file}", file)),
        Some(e) => crate::support::threads::Told::FailedWrite(
            crate::tf!("Saved {file}, but not its sidecar: {e}", file, e).into(),
        ),
    }
}

/// Whether `a` and `b` are names of one file, also through a link or a hard link. A copy is
/// never saved over the image it is made from (Save As, Save This Frame), and Rename Many's
/// repair tells a step done from one not done by it. Returns `Ok(false)` when either name is
/// not there, and an error when a look fails otherwise, because a share that drops for a moment
/// says nothing about whether the names are one file.
pub(crate) fn same_file(a: &Path, b: &Path) -> std::io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let named = |p: &Path| match look_in_same_file(p) {
        Ok(m) => Ok(Some((
            disk_identity_from_metadata(p, &m),
            (m.len(), m.mtime(), m.mtime_nsec()),
        ))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    };
    Ok(match (named(a)?, named(b)?) {
        (Some(x), Some(y)) => same_named(x, y),
        _ => false,
    })
}

/// Looks at `p` for `same_file`, which a test can make fail (`LOOK_FAILS`).
fn look_in_same_file(p: &Path) -> std::io::Result<std::fs::Metadata> {
    #[cfg(test)]
    if crate::support::threads::lock_even_if_poisoned(&LOOK_FAILS)
        .iter()
        .any(|f| f == p)
    {
        return Err(std::io::Error::other("the share stopped answering"));
    }
    crate::files::file_io::look_through(p).metadata()
}

/// Whether `a` and `b` are names of one file, as `same_file` says, but by opening each name
/// rather than looking it up. On a share, a look may be answered from the cache, which still
/// shows a name that the server removed when its answer was lost. An open asks the server
/// (NFS's close-to-open, SMB, SFTP). So a name may be removed as a second name of a file only
/// when this says so, and a name that cannot be opened counts as not there. Returns the proof
/// that `second` is a second name of the file at `kept`, which removes it, or `None` when they
/// are not one file or either cannot be opened.
pub(crate) fn same_file_by_opening<'a>(kept: &Path, second: &'a Path) -> Option<SameFile<'a>> {
    let (Some(x), Some(y)) = (opened(kept), opened(second)) else {
        return None;
    };
    same_named(x, y).then_some(SameFile { second })
}

/// Opens the file at `p` and returns its key and its (size, modification time in seconds and
/// nanoseconds), for `same_named`. Returns `None` when it cannot be opened.
fn opened(p: &Path) -> Option<(DiskIdentity, (u64, i64, i64))> {
    use std::os::unix::fs::MetadataExt;
    #[cfg(test)]
    if GONE_FROM_THE_SERVER.with_borrow(|gone| gone.as_deref() == Some(p)) {
        return None;
    }
    let (_file, m) = crate::images::decode::open_regular_with_metadata(p).ok()?;
    Some((
        disk_identity_from_metadata(p, &m),
        (m.len(), m.mtime(), m.mtime_nsec()),
    ))
}

/// Whether two names, each by its key and its (size, modification time in seconds and
/// nanoseconds), are of one file. One file has one size and time under every name. The size
/// and time are compared too because NFSv3 with `nohide` and overlayfs without `xino` can give
/// two files the same device and inode, and Rename Many's repair removes a name that it takes
/// for a second name of the same file. Where the file system gives no inode, two names that
/// differ only in case are one file when the file system ignores case (`case_folded`).
fn same_named(
    (id_a, at_a): (DiskIdentity, (u64, i64, i64)),
    (id_b, at_b): (DiskIdentity, (u64, i64, i64)),
) -> bool {
    at_a == at_b
        && match (id_a, id_b) {
            (Err(a), Err(b)) => a == b || case_folded(&a, &b),
            (a, b) => a == b,
        }
}

/// Whether `a` and `b`, two names of files that are there, in one folder and differing only in
/// case, reach one file because the file system ignores case. A file system that keeps case
/// lists both names, since both are there. One that ignores case lists the file once, under
/// the name it was made with, so at least one of the two is missing from the listing. Save As
/// `a.JPG` to `a.jpg` on sshfs with `-o use_ino` from a Mac would otherwise write over the
/// image with its own copy.
/// shortcut: the folder is listed whole, which is done only without inodes and for names that
/// differ only in case. Names that differ in Unicode normalization (which APFS ignores) are still
/// taken for two files; fold that too if such a share is met.
fn case_folded(a: &Path, b: &Path) -> bool {
    let name = |p: &Path| {
        p.file_name()
            .and_then(std::ffi::OsStr::to_str)
            .map(str::to_owned)
    };
    let (Some(x), Some(y)) = (name(a), name(b)) else {
        return false;
    };
    let Some(folder) = a.parent().filter(|&f| Some(f) == b.parent()) else {
        return false;
    };
    if x == y || x.to_lowercase() != y.to_lowercase() {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(folder) else {
        return false;
    };
    let mut listed = [false; 2];
    for entry in entries {
        // A listing cut short says nothing, so the names stay two files.
        let Ok(entry) = entry else {
            return false;
        };
        let found = entry.file_name();
        listed[0] |= found.to_str() == Some(x.as_str());
        listed[1] |= found.to_str() == Some(y.as_str());
    }
    listed != [true, true]
}

/// Returns what tells the file or folder at `path` from every other (`DiskIdentity`). Every
/// comparison of two files or folders by who they are goes through it. Returns `None` when the
/// file cannot be looked up.
pub(crate) fn disk_identity(path: &Path) -> Option<DiskIdentity> {
    Some(disk_identity_from_metadata(
        path,
        &crate::files::file_io::look_through(path).metadata().ok()?,
    ))
}

/// Returns the id of `path` from its metadata `meta`, which the caller looked up itself, for
/// example without following a link. The inode is read here and in no other place, so no
/// comparison can take inode 0 for one file (clippy.toml refuses the inode elsewhere).
pub(crate) fn disk_identity_from_metadata(path: &Path, meta: &std::fs::Metadata) -> DiskIdentity {
    use std::os::unix::fs::MetadataExt;
    #[allow(clippy::disallowed_methods)] // the one place an inode tells files apart
    disk_identity_from_inode(path, (meta.dev(), meta.ino()))
}

/// Returns the identity of the file that the folder entry `entry` names: the inode the entry
/// gives with the name, so no file is looked at. Returns `None` for inode 0. A listing of
/// 500,000 files cannot look at each file, so the inode is read here as well as in
/// `disk_identity_from_metadata`, and in no other place.
pub(crate) fn identity_of_entry(entry: &std::fs::DirEntry) -> crate::files::file_io::Identity {
    use std::os::unix::fs::DirEntryExt;
    #[allow(clippy::disallowed_methods)] // a folder entry's inode, which costs no look at the file
    std::num::NonZeroU64::new(entry.ino())
}

/// Returns the id of `path` from its device and inode, `id`. The pair is the same however the
/// file is reached, through a link, a hard link or a bind mount, where its real path differs.
/// But sshfs with `-o use_ino` and some other mounts give every file inode 0, so the pair
/// would make all their files one, and the real path tells them apart instead. A test gives
/// such ids through this function.
pub(crate) fn disk_identity_from_inode(path: &Path, id: (u64, u64)) -> DiskIdentity {
    match id.1 {
        0 => Err(crate::model::listing::real_dir(path)),
        _ => Ok(id),
    }
}

/// File → Save As. It saves the copy `how` asks for as `to`, which the file dialog let replace
/// the file there whose fingerprint was `at_pick`. When the extension is made the format's, it
/// is never saved over a file the dialog did not ask about, and never over the image itself.
/// Returns the file saved, and when its sidecar could not be written, why.
pub fn save_as(
    path: &Path,
    how: &CopyAs,
    to: &Path,
    at_pick: Option<crate::files::file_io::FileFingerprint>,
) -> Result<(std::path::PathBuf, Option<ShownText>), ShownText> {
    let format = how.format.unwrap_or_else(|| Format::of(path));
    let ext = to.extension().and_then(|e| e.to_str()).unwrap_or("");
    let matches = match format {
        Format::Jpeg => ["jpg", "jpeg"].iter().any(|x| x.eq_ignore_ascii_case(ext)),
        f => f.ext().eq_ignore_ascii_case(ext),
    };
    let to = match matches {
        true => to.to_owned(),
        false => {
            let mut name = to.file_name().unwrap_or_default().to_owned();
            name.push(".");
            name.push(format.ext());
            to.with_file_name(name)
        }
    };
    if same_file(path, &to)
        .map_err(|e| crate::untranslated!("{name}: {e}", name = escaped_name(&to), e))?
    {
        return Err(tr("choose another name: the image itself is not changed"));
    }
    let (copy, _) = copy_bytes(path, how)?;
    let sidecar_failed = save_copy_with_sidecar(&copy, &to, at_pick.filter(|_| matches))
        .map_err(|e| crate::untranslated!("{name}: {e}", name = escaped_name(&to), e))?;
    Ok((to, sidecar_failed))
}

/// Whether `file` is animated. An animation is refused, because only the first frame would be
/// written back. It asks by what the file is, because it is read by its content. An animated
/// GIF named a.png is still animated, and a JPEG named so is not. Returns an error when the file
/// could not be read, which the pixels' read would meet too. Before, it was taken for a file
/// that is not animated, so an animation read again after a share's answer came back was
/// turned, and its own file written anew with its first frame only.
fn animated<'a>(file: impl ImageBytes<'a>) -> Result<bool, ShownText> {
    let format = file.image_format().map_err(|e| ShownText::of_error(&e))?;
    let open = || file.open_reader().map_err(|e| ShownText::of_error(&e));
    Ok(match format {
        Some(image::ImageFormat::Gif) => true,
        Some(image::ImageFormat::Png) => (image::codecs::png::PngDecoder::new(open()?))
            .and_then(|d| d.is_apng())
            .map_err(|e| ShownText::of_error(&e))?,
        Some(image::ImageFormat::WebP) => (image::codecs::webp::WebPDecoder::new(open()?))
            .map_err(|e| ShownText::of_error(&e))?
            .has_animation(),
        _ => false,
    })
}

/// Reads the EXIF block and XMP of `file` and makes them what a file of new pixels of `size`
/// keeps of them, as the image turned or as a copy (`how`). The pixels are the stored ones
/// turned upright by EXIF with Auto Rotate (`rotate`) and then `turns` quarters by the view.
/// Both writers take the quarter flag from here, because a copy once passed none, and a PNG
/// copied a quarter turned kept its DPI across and down unswapped. `file` is the file read once
/// (`Source`), from which no read fails, or for a copy of a file too large to be read whole,
/// its path, read as the panel reads it. Returns an error that names the file when its metadata
/// could not be read, so that no file is written without it.
fn derived_metadata<'a>(
    file: impl ImageBytes<'a>,
    rotate: bool,
    turns: u8,
    size: (u32, u32),
    how: Derived,
) -> Result<Metadata, ShownText> {
    let path = file.path();
    // The EXIF block comes from the panel's reader, also for the formats the image crate
    // cannot open.
    let mut exif = exif::derived(file, how).map_err(|e| metadata_not_read(path, e))?;
    let is_raw = has_ext(path, crate::images::raw::EXTS);
    let (mut decoder, format) = match file.image_reader() {
        Ok(reader) => {
            let format = reader.format();
            match reader.into_decoder() {
                Ok(decoder) => (Some(decoder), format),
                Err(e) if is_failed_read(&e, is_raw) => return Err(metadata_not_read(path, e)),
                // A format the image crate does not decode, such as a HEIC or an SVG, has no
                // XMP that Glimt reads.
                Err(_) => (None, format),
            }
        }
        // A file too large to be read whole (a JPEG, or one of no format the image crate
        // knows, such as a PSB that an added format reads) has no XMP that it could give.
        Err(e) if e.kind() == std::io::ErrorKind::FileTooLarge => (None, None),
        Err(e) => return Err(metadata_not_read(path, e)),
    };
    let stored = (decoder.as_mut())
        .filter(|_| rotate)
        .map(|d| exif::stored_orientation(d, exif.as_deref()));
    // A TIFF's XMP is read by the panel's reader of it, as the image crate's refuses a long one.
    let read = match (format, &mut decoder) {
        (Some(image::ImageFormat::Tiff), _) => crate::metadata::xmp::tiff_xmp(file),
        (_, Some(d)) => d.xmp_metadata(),
        (_, None) => Ok(None),
    };
    let mut xmp = match read {
        Ok(xmp) => xmp,
        // A RAW's pixels come from its preview, and the image crate reads it as a TIFF at best,
        // so what that read cannot make out is no failure of its metadata.
        Err(e) if is_raw && !is_failed_read(&e, is_raw) => None,
        Err(e) => return Err(metadata_not_read(path, e)),
    };
    // A PNG's EXIF and XMP that the decoder does not read, after the pixels, compressed or in
    // ImageMagick's raw profiles, are read here, by the reader of every chunk the PNG written
    // may drop (`png_with_chunks`). Their orientation was not shown, so `stored` is read
    // without it.
    if has_ext(path, &["png"]) && (xmp.is_none() || exif.is_none()) {
        let found = match file.all_bytes() {
            Ok(bytes) => exif::png_metadata(&bytes),
            // A copy of a PNG too large to be read whole has no chunks after its pixels that
            // it could keep. A turn reads its file whole first, and refuses one too large.
            Err(e) if e.kind() == std::io::ErrorKind::FileTooLarge && how != Derived::Turned => {
                Default::default()
            }
            Err(e) => return Err(metadata_not_read(path, e)),
        };
        exif = exif.or_else(|| exif::derived_of(&found.exif?, how));
        xmp = xmp.or(found.xmp);
    }
    if let Some(exif) = &mut exif {
        exif::set_upright(exif, size)?;
    }
    if let Some(xmp) = &mut xmp {
        *xmp = derived_xmp(&Packet::from_bytes(std::mem::take(xmp)), how).into_bytes();
    }
    let stored_quarter = stored.is_some_and(crate::images::decode::is_quarter_turn);
    Ok((exif, xmp, (turns % 2 == 1) != stored_quarter))
}

/// Returns whether `e`, an error of the image crate's read of a file's metadata, means that the
/// file could not be read, so that a copy or turn made without its metadata is refused, and a
/// sidecar is not started without the image's own XMP (`xmp::read_embedded`). An I/O
/// error does, such as a share that stopped answering, and so does a limit of the reader, as
/// the metadata may be there all the same. The end of a RAW's file met early does not, nor a
/// limit met in a RAW, because the image crate reads a RAW as a TIFF, whose offsets a RAW need
/// not keep.
pub(crate) fn is_failed_read(e: &image::ImageError, is_raw: bool) -> bool {
    match e {
        image::ImageError::IoError(e) => !(is_raw && e.kind() == std::io::ErrorKind::UnexpectedEof),
        image::ImageError::Limits(_) => !is_raw,
        _ => false,
    }
}

/// Returns why a file derived from `path` is not written: its metadata could not be read
/// (`e`), and a copy or turned image without it would lose the photo's keywords, comment and
/// stars as if it had none.
fn metadata_not_read(path: &Path, e: impl crate::support::format::Shown) -> ShownText {
    crate::tf!(
        "the metadata of {name} could not be read, and the image is not written without it: {e}",
        name = escaped_name(path),
        e
    )
}

/// Makes the XMP packet `xmp` what a file derived from its image as `how` says keeps of it,
/// whether it was inside the image or in its sidecar. Its orientation is set, for new pixels
/// the properties of `DROPPED_XMP` are left out, and for a copy those of `DROPPED_FROM_COPIES`.
pub(crate) fn derived_xmp(xmp: &Packet, how: Derived) -> Packet {
    match how {
        Derived::Oriented(value) => xmp.with_orientation(value),
        Derived::Turned | Derived::Copy => {
            let mut out = xmp.with_orientation(1);
            let copy = (how == Derived::Copy).then_some(&DROPPED_FROM_COPIES[..]);
            for name in DROPPED_XMP.iter().chain(copy.unwrap_or_default()) {
                out = out.without_property(name);
            }
            out
        }
        // A copy for sharing writes a new packet of the properties kept instead
        // (`SharedMetadata::written`), and its pixels and orientation are the image's own.
        Derived::Shared => xmp.clone(),
    }
}

/// Reads what a copy for sharing of `path` may keep of its metadata. That is the EXIF block
/// `embedded_exif` that the walk of the image found, and the XMP properties of `embedded`, the
/// packet inside the image, of its sidecar and of `iim`, the properties its IPTC IIM gives. A
/// property of the sidecar, which Glimt writes, wins over one of the same name inside the image,
/// and IIM only adds what neither has. Returns an error when the sidecar is there but cannot be
/// read, as a copy of the image without it would leave out the alt text the user wrote for it.
pub(crate) fn shared_metadata<'a>(
    file: impl ImageBytes<'a>,
    embedded_exif: Option<&[u8]>,
    embedded: Option<&[u8]>,
    iim: crate::metadata::xmp::Properties,
) -> Result<SharedMetadata, ShownText> {
    use crate::metadata::xmp;
    // A PNG without an eXIf chunk may keep its EXIF in a text chunk, as exiv2 and GIMP write it,
    // which the panel's reader unpacks (`exif::derived`).
    let path = file.path();
    let is_png = crate::model::listing::has_ext(path, &["png"]);
    let exif = match embedded_exif {
        Some(block) => Some(block.to_vec()),
        None if is_png => {
            exif::derived(file, Derived::Shared).map_err(|e| metadata_not_read(path, e))?
        }
        None => None,
    };
    // A packet that is not UTF-8 gives no properties.
    let read = |bytes: Vec<u8>| Packet::from_bytes(bytes).properties();
    let mut properties = embedded
        .map(|bytes| read(bytes.to_vec()))
        .unwrap_or_default();
    let sidecar = xmp::own_sidecar(path).map_err(|e| ShownText::of_error(&e))?;
    properties.add_over(sidecar.map(read).unwrap_or_default());
    properties.add_missing(iim);
    Ok(SharedMetadata {
        exif,
        xmp: properties,
    })
}

/// Makes the sidecar of `path`, whose image is being written anew as `how` says, say what the
/// image will. Otherwise a program that reads the sidecar first (digiKam) turns the photo back
/// by its old orientation. It is called after the new image is written whole and before it
/// takes the name (`replace_with_sidecar`): a sidecar that cannot be written then leaves the
/// image as it was, and a failed image write leaves the sidecar. Only a sidecar of its own,
/// readable as text and with something to change, is written, under its lock `lock`. A link or
/// one that cannot be read is left alone, as the panel leaves it. The sidecar is the one of the
/// name the list shows, which is the one Glimt's panel reads, also for a link to a photo.
/// Returns what writes the sidecar's old text back, for when the image's rename fails.
fn derive_sidecar<'a>(
    lock: &crate::metadata::xmp::SidecarLock,
    path: &'a Path,
    how: Derived,
) -> Result<SidecarUndo<'a>, ShownText> {
    use crate::files::file_io::IfMissing;
    use crate::metadata::xmp::update_locked_sidecar;
    let old = crate::metadata::xmp::own_sidecar(path).ok().flatten();
    // Only a sidecar that is UTF-8 is written, as `update` refuses another.
    let changed = (old.filter(|x| std::str::from_utf8(x).is_ok()))
        .map(Packet::from_bytes)
        .filter(|x| derived_xmp(x, how) != *x);
    if changed.is_some() {
        update_locked_sidecar(lock, path, IfMissing::LeaveMissing, |x| {
            Some(derived_xmp(x, how))
        })?;
    }
    Ok(Box::new(move |lock, failed| match (changed, failed) {
        (Some(old), RenameFailed::NotDone) => {
            update_locked_sidecar(lock, path, IfMissing::LeaveMissing, |_| Some(old))
        }
        (Some(_), RenameFailed::MayHaveBeenDone) => Err(crate::tf!(
            "it is not known whether the image was written, and its sidecar {sidecar} already says what the new image does",
            sidecar = escaped_name(crate::metadata::xmp::sidecar(path))
        )),
        (None, _) => Ok(()),
    }))
}

/// `img` turned as the view turns it, mirrored first and then turned clockwise `turns`
/// quarters.
fn turned(img: image::DynamicImage, turns: u8, mirrored: bool) -> image::DynamicImage {
    let img = if mirrored { img.fliph() } else { img };
    match turns % 4 {
        1 => img.rotate90(),
        2 => img.rotate180(),
        3 => img.rotate270(),
        _ => img,
    }
}

/// `img` encoded as `encoding` with the profile, EXIF and XMP. A PNG keeps the other chunks of
/// `source`, the PNG it was made of, read once (`quarter` says it was turned a quarter since).
/// It takes no path, so it cannot read the file again and take a failed read for a PNG without
/// them. It is encoded in memory, because an
/// encoder that owns its file flushes it on drop, where a full disk would go unnoticed and a
/// cut-off file would replace the photo. The pixels and the profile are made to fit `encoding`
/// first (`writable_pixels`), so every derived file is written from pixels its format holds.
#[allow(clippy::too_many_arguments)] // what a derived file is made of, each told apart
fn encode(
    source: Option<&Source>,
    img: image::DynamicImage,
    icc: Option<Vec<u8>>,
    exif: Option<Vec<u8>>,
    xmp: Option<Vec<u8>>,
    encoding: Encoding,
    quarter: bool,
    webp_quality: u8,
) -> Result<Vec<u8>, ShownText> {
    use image::ImageEncoder;
    let (img, icc) = writable_pixels(img, icc, encoding);
    let (width, height) = (img.width(), img.height());
    if let Encoding::WebP(true) = encoding {
        // ffmpeg drops the profile, so it is put back. The pixels are never converted to sRGB
        // here: that followed the view's colour settings, so with colour management off a
        // Display P3 file lost its profile and kept its P3 pixels.
        let mut webp = lossy_webp(&img, webp_quality)?;
        if let Some(icc) = &icc {
            webp = webp_with_chunk(&webp, b"ICCP", icc, width, height)?;
        }
        if let Some(exif) = &exif {
            webp = webp_with_chunk(&webp, b"EXIF", exif, width, height)?;
        }
        if let Some(xmp) = &xmp {
            webp = webp_with_chunk(&webp, b"XMP ", xmp, width, height)?;
        }
        return Ok(webp);
    }
    // A PNG's old chunks of EXIF or XMP are dropped only when the new file carries them anew.
    // Photoshop's resources are always dropped, because they may hold a thumbnail of the whole
    // frame; a turn puts them back without it (`png_with_photoshop_resources`).
    let carried = (exif.is_some(), xmp.is_some());
    let carries = |kind| match kind {
        exif::PngMetadataKind::Exif => carried.0,
        exif::PngMetadataKind::Xmp => carried.1,
        exif::PngMetadataKind::PhotoshopResources => true,
    };
    let mut out = Vec::new();
    let written = match encoding {
        Encoding::Png => {
            let mut enc = image::codecs::png::PngEncoder::new(&mut out);
            if let Some(icc) = icc {
                let _ = enc.set_icc_profile(icc);
            }
            match exif.map(|e| enc.set_exif_metadata(e)) {
                Some(Err(e)) => Err(image::ImageError::Unsupported(e)),
                _ => img.write_with_encoder(enc),
            }
        }
        Encoding::Jpeg(quality) => {
            let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
            if let Some(icc) = icc {
                let _ = enc.set_icc_profile(icc);
            }
            // A block larger than an APP1 segment holds is left out rather than fail the copy.
            let exif = exif.filter(|e| e.len() <= MAX_JPEG_EXIF);
            match exif.map(|e| enc.set_exif_metadata(e)) {
                Some(Err(e)) => Err(image::ImageError::Unsupported(e)),
                _ => img.write_with_encoder(enc),
            }
        }
        Encoding::WebP(_) => {
            let mut enc = image::codecs::webp::WebPEncoder::new_lossless(&mut out);
            if let Some(icc) = icc {
                let _ = enc.set_icc_profile(icc);
            }
            match exif.map(|e| enc.set_exif_metadata(e)) {
                Some(Err(e)) => Err(image::ImageError::Unsupported(e)),
                _ => img.write_with_encoder(enc),
            }
        }
    };
    written.map_err(|e| ShownText::of_error(&e))?;
    // The rest of what the PNG said of itself is kept: its text (a comment, an AI tool's
    // prompt), its DPI and its gamma. Otherwise a 300 dpi scan prints at 72 after a turn. It is
    // only taken from a PNG.
    if let Encoding::Png = encoding
        && let Some(old) = source.filter(|source| has_ext(source.path(), &["png"]))
    {
        out = png_with_chunks(&out, old, quarter, &carries);
    }
    if let Some(xmp) = &xmp {
        out = match encoding {
            Encoding::Png => png_with_xmp(&out, xmp)?,
            Encoding::Jpeg(_) => jpeg_with_xmp(&out, xmp)?,
            Encoding::WebP(_) => webp_with_chunk(&out, b"XMP ", xmp, width, height)?,
        };
    }
    Ok(out)
}

/// Makes `img` pixels that `encoding` writes, and keeps `icc` only where it describes them. A JPEG
/// holds 8-bit grey or RGB, a WebP 8-bit RGB or RGBA, and a PNG no floats, so a 32-bit float
/// TIFF is written in 16 bits. Before, a PNG copy of such a TIFF failed. A profile is kept only
/// when it fits the pixels (`colour::profile_fits`). Before, a grey JPEG's Gray profile went
/// with RGB pixels, and a CMYK JPEG's profile with the RGB it is decoded to, so other programs
/// showed the copy in wrong colours.
fn writable_pixels(
    img: image::DynamicImage,
    icc: Option<Vec<u8>>,
    encoding: Encoding,
) -> (image::DynamicImage, Option<Vec<u8>>) {
    use image::DynamicImage as D;
    let colour = img.color();
    let img = match encoding {
        Encoding::Jpeg(_) if !colour.has_color() => D::from(img.into_luma8()),
        Encoding::Jpeg(_) => D::from(img.into_rgb8()),
        Encoding::WebP(_) if colour.has_alpha() => D::from(img.into_rgba8()),
        Encoding::WebP(_) => D::from(img.into_rgb8()),
        Encoding::Png => match img {
            D::ImageRgb32F(_) => D::from(img.into_rgb16()),
            D::ImageRgba32F(_) => D::from(img.into_rgba16()),
            img => img,
        },
    };
    let fits = |p: &Vec<u8>| crate::images::colour::profile_fits(p, img.color());
    let icc = icc.filter(fits);
    (img, icc)
}

/// Puts `xmp` into `jpeg` in an APP1 segment of Adobe's name, right after the start (SOI).
/// An XMP packet too long for one segment is left out, so a copy from a PNG or TIFF with a long
/// editing history is still made.
fn jpeg_with_xmp(jpeg: &[u8], xmp: &[u8]) -> Result<Vec<u8>, ShownText> {
    const NAME: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
    let len = 2 + NAME.len() + xmp.len();
    if !jpeg.starts_with(&[0xFF, 0xD8]) {
        return Err(ShownText::untranslated("not a JPEG file"));
    }
    // shortcut: Extended XMP over several segments is not written; write it if a copy that
    // keeps such a packet is ever asked for.
    if len > 0xFFFF {
        return Ok(jpeg.to_vec());
    }
    let mut out = jpeg[..2].to_vec();
    out.extend([0xFF, 0xE1]);
    out.extend((len as u16).to_be_bytes());
    out.extend(NAME);
    out.extend(xmp);
    out.extend(&jpeg[2..]);
    Ok(out)
}

/// `png` with `xmp` in an iTXt chunk named as Adobe's XMP spec says, right after the header
/// (IHDR), where readers that stop at the pixels find it too.
fn png_with_xmp(png: &[u8], xmp: &[u8]) -> Result<Vec<u8>, ShownText> {
    let mut chunk = b"iTXt".to_vec();
    // Keyword, no compression, no language, no translated keyword, then the text.
    chunk.extend(b"XML:com.adobe.xmp\0\0\0\0\0");
    chunk.extend(xmp);
    png_with_chunk_after_header(png, &chunk)
}

/// Returns `png` with the chunk `chunk` (its name and data) right after the header (IHDR), with
/// its length and CRC.
fn png_with_chunk_after_header(png: &[u8], chunk: &[u8]) -> Result<Vec<u8>, ShownText> {
    // The 8-byte signature comes first, then IHDR, with its length 13, its name, 13 bytes and a
    // CRC.
    let end = 33;
    if png.get(12..16) != Some(&b"IHDR"[..]) || png.len() < end {
        return Err(ShownText::untranslated("not a PNG file"));
    }
    let mut out = png[..end].to_vec();
    out.extend(((chunk.len() - 4) as u32).to_be_bytes());
    out.extend(chunk);
    out.extend(crc32(chunk).to_be_bytes());
    out.extend(&png[end..]);
    Ok(out)
}

/// Puts the Photoshop resources ("Raw profile type 8bim") of the PNG `old` into the turned
/// PNG `new`, without their thumbnail and old orientation (`DROPPED_PHOTOSHOP_RESOURCES`). They
/// hold the IPTC caption, copyright and keywords that ImageMagick writes there. `png_with_chunks`
/// drops them from every file written with new pixels, because the thumbnail shows the whole
/// frame, so a crop or copy keeps none of them. Resources whose data is broken stay dropped, as
/// before. They are taken from the file read once, which the turn refuses when it cannot read
/// it (`turned_file`), so no failed read is taken for a PNG without them.
fn png_with_photoshop_resources(new: &[u8], old: &Source) -> Result<Vec<u8>, ShownText> {
    let resources = (exif::png_metadata(old).photoshop_resources)
        .and_then(|bytes| without_dropped_photoshop_resources(&bytes));
    let Some(resources) = resources.filter(|r| !r.is_empty()) else {
        return Ok(new.to_vec());
    };
    // Written as ImageMagick writes a raw profile: its type, its length and 36 bytes a line.
    let hex: Vec<String> = (resources.chunks(36))
        .map(|line| line.iter().map(|b| format!("{b:02x}")).collect())
        .collect();
    let text = format!("\n8bim\n{:8}\n{}\n", resources.len(), hex.join("\n"));
    let chunk = [&b"tEXtRaw profile type 8bim\0"[..], text.as_bytes()].concat();
    png_with_chunk_after_header(new, &chunk)
}

/// Returns Photoshop's image resources `bytes` without the thumbnails and the copies of the EXIF
/// and XMP (`DROPPED_PHOTOSHOP_RESOURCES`). Each resource is a signature, an ID, a name of even
/// length and its data, padded to even. Returns `None` when a resource runs past the end, so
/// that resources that cannot be read are never kept with a thumbnail inside.
fn without_dropped_photoshop_resources(bytes: &[u8]) -> Option<Vec<u8>> {
    let (mut kept, mut at) = (Vec::new(), 0);
    while at < bytes.len() {
        let id = u16::from_be_bytes(bytes.get(at + 4..at + 6)?.try_into().ok()?);
        let name_len = *bytes.get(at + 6)? as usize;
        let size_at = at + 6 + (1 + name_len).next_multiple_of(2);
        let size = u32::from_be_bytes(bytes.get(size_at..size_at + 4)?.try_into().ok()?);
        let end = (size_at + 4).checked_add(size as usize)?;
        if end > bytes.len() {
            return None;
        }
        // The last resource may leave out its padding byte.
        let next = (end + (size as usize) % 2).min(bytes.len());
        if !DROPPED_PHOTOSHOP_RESOURCES.contains(&id) {
            kept.extend_from_slice(&bytes[at..next]);
        }
        at = next;
    }
    Some(kept)
}

/// The PNG `new` with the chunks of `old` that still hold for its pixels put after its header.
/// They are text, physical size, time, colour space and the HDR colour chunks (cICP, mDCV,
/// cLLI, in both spellings), which hold for the same pixel values. The profile is
/// not taken, because it is written anew from the decoder's reading of it, which the PNG allows
/// only before the pixels, nor what depends on how the pixels are stored (palette,
/// transparency, bit depth). A chunk of EXIF, XMP or Photoshop resources
/// (`exif::png_metadata_kind`) is dropped only when `carries` says the new file holds that kind
/// anew, and it is kept otherwise.
fn png_with_chunks(
    new: &[u8],
    old: &[u8],
    quarter: bool,
    carries: &dyn Fn(exif::PngMetadataKind) -> bool,
) -> Vec<u8> {
    const KEPT: [&[u8; 4]; 13] = [
        b"tEXt", b"zTXt", b"iTXt", b"pHYs", b"tIME", b"gAMA", b"cHRM", b"sRGB", b"cICP", b"mDCV",
        b"mDCv", b"cLLI", b"cLLi",
    ];
    let (end, mut kept) = (33, Vec::new());
    // Turned a quarter, pHYs, the pixels per unit across and down, are swapped too, also for a
    // square picture. Otherwise a fax-like scan of 204×98 dpi would print stretched.
    let swapped = quarter;
    let mut at = 8;
    while let Some(len) = old.get(at..at + 4) {
        let len = u32::from_be_bytes([len[0], len[1], len[2], len[3]]) as usize;
        let Some(chunk) = old.get(at..at.saturating_add(12).saturating_add(len)) else {
            break;
        };
        let name = &chunk[4..8];
        let metadata = exif::png_metadata_kind(name, &chunk[8..8 + len]);
        let carried = metadata.is_some_and(carries);
        if name == b"pHYs" && swapped && len == 9 {
            let body = [&b"pHYs"[..], &chunk[12..16], &chunk[8..12], &chunk[16..17]].concat();
            kept.extend(9u32.to_be_bytes());
            kept.extend(&body);
            kept.extend(crc32(&body).to_be_bytes());
        } else if (KEPT.iter().any(|k| *k == name) || metadata.is_some()) && !carried {
            kept.extend_from_slice(chunk);
        }
        // Text may come after the pixels too, so it reads up to the end.
        if name == b"IEND" {
            break;
        }
        at += 12 + len;
    }
    if new.get(12..16) != Some(&b"IHDR"[..]) || new.len() < end {
        return new.to_vec();
    }
    [&new[..end], &kept, &new[end..]].concat()
}

/// The CRC that PNG chunks end with (ISO 3309), bit by bit. It runs once for each saved image.
pub(crate) fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

/// Whether a WebP file is lossless (a VP8L image) or lossy (VP8). Returns `None` if neither is
/// found.
pub fn webp_lossless<'a>(file: impl ImageBytes<'a>) -> Option<bool> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = file.open_reader().ok()?;
    let mut head = [0; 12];
    file.read_exact(&mut head).ok()?;
    if &head[..4] != b"RIFF" || &head[8..] != b"WEBP" {
        return None;
    }
    // The chunks come after the header. An extended file has VP8X, ICCP, ALPH … before the
    // image.
    let mut chunk = [0; 8];
    while file.read_exact(&mut chunk).is_ok() {
        match &chunk[..4] {
            b"VP8L" => return Some(true),
            b"VP8 " => return Some(false),
            _ => {
                let size = u32::from_le_bytes(chunk[4..].try_into().ok()?) as i64;
                file.seek(SeekFrom::Current(size + size % 2)).ok()?;
            }
        }
    }
    None
}

/// `img` as a lossy WebP of `quality`, encoded by ffmpeg in memory, because the `image` crate
/// writes only lossless ones. Its errors are read beside it, and it is stopped after
/// `external::PROGRAM_TIME_LIMIT`.
pub fn lossy_webp(img: &image::DynamicImage, quality: u8) -> Result<Vec<u8>, ShownText> {
    use std::io::Write;
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| ShownText::of_error(&e))?;
    let mut child = crate::files::external::stoppable_command("ffmpeg")
        .args([
            "-v", "error", "-f", "png_pipe", "-i", "-", "-c:v", "libwebp",
        ])
        .args([
            "-quality",
            &quality.to_string(),
            "-frames:v",
            "1",
            "-f",
            "webp",
            "-",
        ])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| crate::tf!("a lossy WebP needs ffmpeg to be saved: {e}", e))?;
    // The image is written in a thread of its own while its output is read, so neither pipe
    // fills and stops it.
    let mut stdin = child.stdin.take();
    let feed = threads::spawn(
        Busy::NoPointer("it feeds a program, which the caller's thread waits for"),
        move || drop(stdin.as_mut().map(|i| i.write_all(&png))),
    );
    let max = crate::images::decode::MAX_DECODE_BYTES;
    let (webp, err, ok) = crate::files::external::output_of(
        &mut child,
        max,
        crate::files::external::PROGRAM_TIME_LIMIT,
    );
    // Its write's failure shows in ffmpeg's output, and a panic is passed on.
    (feed.join()).unwrap_or_else(|e| std::panic::resume_unwind(e));
    match webp {
        Some(webp) if ok && !webp.is_empty() => Ok(webp),
        _ if err.trim().is_empty() => Err(ShownText::untranslated("ffmpeg made no WebP")),
        _ => Err(ShownText::of_message(err.trim())),
    }
}

/// `webp` with an ICCP, EXIF or XMP chunk (`name`), and its flag set in the extended format's
/// VP8X header, which is made for a simple file. The format puts the ICC profile before the
/// image's data and EXIF and XMP at the end, EXIF before XMP.
pub fn webp_with_chunk(
    webp: &[u8],
    name: &[u8; 4],
    data: &[u8],
    width: u32,
    height: u32,
) -> Result<Vec<u8>, ShownText> {
    let flag = match name {
        b"ICCP" => 0x20,
        b"EXIF" => 0x08,
        _ => 0x04,
    };
    if !webp.starts_with(b"RIFF") || webp.get(8..12) != Some(&b"WEBP"[..]) {
        return Err(ShownText::untranslated("not a WebP file"));
    }
    let mut out = b"RIFF\0\0\0\0WEBP".to_vec();
    let chunks = &webp[12..];
    // A lossless image tells its alpha in its header (bit 28 after the signature byte), and the
    // extended header must say it too, or viewers show it opaque.
    let alpha = chunks.starts_with(b"VP8L") && chunks.get(12).is_some_and(|b| b & 0x10 != 0);
    let flag = if alpha { flag | 0x10 } else { flag };
    let rest = if chunks.starts_with(b"VP8X") {
        out.extend(chunks.get(..18).ok_or(ShownText::untranslated("cut off"))?);
        *out.get_mut(20).ok_or(ShownText::untranslated("cut off"))? |= flag;
        &chunks[18..]
    } else {
        out.extend(b"VP8X\x0a\0\0\0");
        out.extend([flag, 0, 0, 0]);
        out.extend(&width.saturating_sub(1).to_le_bytes()[..3]);
        out.extend(&height.saturating_sub(1).to_le_bytes()[..3]);
        chunks
    };
    let mut chunk = name.to_vec();
    chunk.extend((data.len() as u32).to_le_bytes());
    chunk.extend(data);
    // Chunks have an even length.
    if data.len() % 2 == 1 {
        chunk.push(0);
    }
    if name == b"ICCP" {
        out.extend(chunk);
        out.extend(rest);
    } else {
        out.extend(rest);
        out.extend(chunk);
    }
    let size = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
    /// A copy of the shown image is made only of the file whose picture was shown. A file that
    /// has taken its name since (a sync tool, another window's Rename Many) is not copied,
    /// cropped or saved with the part and the marks meant for the other.
    #[test]
    fn a_copy_is_made_only_of_the_file_shown() {
        let name = format!("glimt-test-copy-shown-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.png");
        image::RgbImage::new(4, 4).save(&path).unwrap();
        let how = super::CopyAs {
            page: 0,
            rotate: true,
            turns: 0,
            mirrored: false,
            crop: None,
            long_side: None,
            format: None,
            jpeg_quality: 90,
            webp_quality: 90,
            strip: false,
            read: crate::files::file_io::fingerprint(&path),
        };
        assert!(super::shown_image(&path, &how).is_ok());
        image::RgbImage::new(6, 3).save(dir.join("b.png")).unwrap();
        std::fs::rename(dir.join("b.png"), &path).unwrap();
        assert!(super::shown_image(&path, &how).is_err());
        let part = super::CopyAs {
            crop: Some([0, 0, 2, 2]),
            ..how.clone()
        };
        assert!(super::save_cropped(&path, &part, &Default::default()).is_err());
        assert!(!dir.join("a-cropped.png").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// An XMP packet too long for one APP1 segment is left out of a JPEG, not a failed save.
    #[test]
    fn a_jpeg_without_an_xmp_too_long() {
        let jpeg = [0xFF, 0xD8, 0xFF, 0xD9];
        let with = super::jpeg_with_xmp(&jpeg, b"<x/>").unwrap();
        assert!(with.len() > jpeg.len() && with.ends_with(&jpeg[2..]));
        assert_eq!(super::jpeg_with_xmp(&jpeg, &[b' '; 70_000]).unwrap(), jpeg);
        assert!(super::jpeg_with_xmp(b"GIF89a", b"<x/>").is_err());
    }

    /// A damaged PNG or WebP given a chunk is refused or carried on as far as it goes, with no
    /// panic. A damaged JPEG, PNG or WebP is looked at for its end with no panic.
    #[test]
    fn survives_broken_files_given_a_chunk() {
        let mut png = Vec::new();
        image::RgbImage::new(4, 2)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        for bytes in crate::support::test_support::broken(&png) {
            let _ = super::png_with_xmp(&bytes, b"<x:xmpmeta/>");
            let _ = super::looks_cut_short(&bytes, true);
        }
        let mut webp = Vec::new();
        image::RgbImage::new(4, 2)
            .write_to(
                &mut std::io::Cursor::new(&mut webp),
                image::ImageFormat::WebP,
            )
            .unwrap();
        for bytes in crate::support::test_support::broken(&webp) {
            let _ = super::webp_with_chunk(&bytes, b"EXIF", b"Exif", 4, 2);
            let _ = super::looks_cut_short(&bytes, true);
        }
        let mut jpeg = Vec::new();
        image::RgbImage::new(4, 2)
            .write_to(
                &mut std::io::Cursor::new(&mut jpeg),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        for bytes in crate::support::test_support::broken(&jpeg) {
            let _ = super::looks_cut_short(&bytes, true);
        }
        // A JPEG with extended XMP, whose parts are joined by their offsets.
        use crate::images::shared_copy::jpeg_segment;
        let guid = "1D6C4D1E0A4F4E2B9C3D5E6F7A8B9C0D";
        let main = format!(
            "<rdf:Description xmlns:xmpNote='http://ns.adobe.com/xmp/note/' \
             xmpNote:HasExtendedXMP='{guid}'/>"
        );
        let extended = "<rdf:Description xmlns:C='http://ns.google.com/photos/1.0/container/' \
            xmlns:I='http://ns.google.com/photos/1.0/container/item/'><C:Directory><rdf:Seq>\
            <rdf:li><C:Item I:Padding='2'/></rdf:li><rdf:li><C:Item I:Length='4'/></rdf:li>\
            </rdf:Seq></C:Directory></rdf:Description>";
        let length = (extended.len() as u32).to_be_bytes();
        let part = |offset: u32, bytes: &str| {
            let head = [
                crate::metadata::exif::EXTENDED_XMP,
                guid.as_bytes(),
                &length,
            ]
            .concat();
            let body = [&head[..], &offset.to_be_bytes(), bytes.as_bytes()].concat();
            jpeg_segment(0xe1, &body)
        };
        let xap = [&b"http://ns.adobe.com/xap/1.0/\0"[..], main.as_bytes()].concat();
        let (first, second) = extended.split_at(40);
        let parts = [part(40, second), part(0, first)].concat();
        let head = [&jpeg[..2], &jpeg_segment(0xe1, &xap), &parts].concat();
        let extended_xmp = [&head[..], &jpeg[2..], &[7; 6]].concat();
        assert!(!super::looks_cut_short(&extended_xmp, true));
        for bytes in crate::support::test_support::broken(&extended_xmp) {
            let _ = super::looks_cut_short(&bytes, true);
        }
    }

    /// A PNG chunk named `name` holding `data`, with its length and CRC.
    fn png_chunk(name: &[u8], data: &[u8]) -> Vec<u8> {
        let mut c = (data.len() as u32).to_be_bytes().to_vec();
        let body = [name, data].concat();
        c.extend(&body);
        c.extend(super::crc32(&body).to_be_bytes());
        c
    }

    /// A PNG of `width` by `height` black pixels.
    fn black_png(width: u32, height: u32) -> Vec<u8> {
        let mut png = Vec::new();
        image::RgbImage::new(width, height)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        png
    }

    /// A turned image with another name (a hard link) is saved, and the window is told once
    /// that the other name keeps the old image. A file with one name is saved without that note.
    #[test]
    fn tells_that_a_hard_link_keeps_the_old_image() {
        let dir = std::env::temp_dir().join(format!("glimt-hard-link-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (file, other, alone) = (dir.join("a.png"), dir.join("b.png"), dir.join("c.png"));
        std::fs::write(&file, black_png(4, 2)).unwrap();
        std::fs::write(&alone, black_png(4, 2)).unwrap();
        std::fs::hard_link(&file, &other).unwrap();
        let noted = || crate::files::file_io::OTHER_NAMES_NOTED.with_borrow_mut(|n| n.take_note());
        noted();
        super::save_rotated(&file, false, 1, false, 90).unwrap();
        assert_eq!(image::image_dimensions(&file).unwrap(), (2, 4));
        assert_eq!(std::fs::read(&other).unwrap(), black_png(4, 2));
        let told = noted();
        assert!(
            told.as_ref().is_some_and(|t| t.contains("a.png")),
            "{told:?}"
        );
        super::save_rotated(&alone, false, 1, false, 90).unwrap();
        assert_eq!(noted(), None);
        // A save that fails after the file was found writable (a GIF is not turned) gives no
        // note, as the other names were not left behind.
        let (gif, gif_link) = (dir.join("g.gif"), dir.join("h.gif"));
        std::fs::write(&gif, "GIF89a").unwrap();
        std::fs::hard_link(&gif, &gif_link).unwrap();
        assert!(super::save_rotated(&gif, false, 1, false, 90).is_err());
        assert_eq!(noted(), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A turned PNG keeps its extended attributes, where KDE's Dolphin keeps its tags. Before,
    /// the new file had none, so a turn in Glimt lost them without a word.
    #[test]
    fn a_turned_image_keeps_its_extended_attributes() {
        use crate::support::test_support::{attribute, set_attribute};
        let dir = std::env::temp_dir().join(format!("glimt-turn-xattr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        std::fs::write(&file, black_png(4, 2)).unwrap();
        if set_attribute(&file, "user.test", b"kept") {
            super::save_rotated(&file, false, 1, false, 90).unwrap();
            assert_eq!(image::image_dimensions(&file).unwrap(), (2, 4));
            assert_eq!(attribute(&file, "user.test").as_deref(), Some(&b"kept"[..]));
        } else {
            eprintln!("no extended attributes on this file system: not tested");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A PNG turned keeps its text and DPI, and nothing tied to how the old pixels were stored.
    #[test]
    fn keeps_png_chunks() {
        use image::ImageEncoder;
        let chunk = png_chunk;
        let mut new = Vec::new();
        image::codecs::png::PngEncoder::new(&mut new)
            .write_image(&[0; 2 * 2 * 3], 2, 2, image::ExtendedColorType::Rgb8)
            .unwrap();
        let mut old = new[..33].to_vec();
        old.extend(chunk(b"pHYs", &[0, 0, 11, 19, 0, 0, 11, 19, 1]));
        old.extend(chunk(b"tRNS", &[0, 0, 0, 0, 0, 0]));
        old.extend(chunk(b"iTXt", b"XML:com.adobe.xmp\0\0\0\0\0<x/>"));
        old.extend(&new[33..new.len() - 12]);
        old.extend(chunk(b"tEXt", b"Comment\0hello"));
        old.extend(chunk(b"zTXt", b"Raw profile type exif\0\0x"));
        old.extend(chunk(b"tEXt", b"Raw profile type xmp\0x"));
        old.extend(&new[new.len() - 12..]);
        let out = super::png_with_chunks(&new, &old, false, &|_| true);
        let has = |name: &[u8]| out.windows(4).any(|w| w == name);
        assert!(has(b"pHYs") && has(b"tEXt"));
        assert!(!out.windows(16).any(|w| w == b"Raw profile type"));
        assert!(!has(b"tRNS") && !has(b"iTXt") && !has(b"zTXt"));
        let dec = image::codecs::png::PngDecoder::new(std::io::Cursor::new(&out)).unwrap();
        assert_eq!(image::ImageDecoder::dimensions(&dec), (2, 2));
        // Turned a quarter (a 2×3 picture now), pHYs across and down are swapped, and its CRC
        // is right.
        let mut tall = Vec::new();
        image::codecs::png::PngEncoder::new(&mut tall)
            .write_image(&[0; 2 * 3 * 3], 2, 3, image::ExtendedColorType::Rgb8)
            .unwrap();
        let mut wide = Vec::new();
        image::codecs::png::PngEncoder::new(&mut wide)
            .write_image(&[0; 3 * 2 * 3], 3, 2, image::ExtendedColorType::Rgb8)
            .unwrap();
        let mut old = wide[..33].to_vec();
        old.extend(chunk(b"pHYs", &[0, 0, 0, 204, 0, 0, 0, 98, 1]));
        old.extend(&wide[33..]);
        let out = super::png_with_chunks(&tall, &old, true, &|_| true);
        let at = out.windows(4).position(|w| w == b"pHYs").unwrap();
        assert_eq!(&out[at + 4..at + 13], &[0, 0, 0, 98, 0, 0, 0, 204, 1]);
        image::codecs::png::PngDecoder::new(std::io::Cursor::new(&out)).unwrap();
    }

    /// A PNG of 204×98 dpi written a quarter turned, in place or as a copy, has its DPI across
    /// and down swapped, so it prints as it did. Before, a copy kept them as they were and
    /// printed stretched, because only the turn in place passed the flag.
    #[test]
    fn a_quarter_turn_swaps_the_dpi_of_every_png_written() {
        let dir = std::env::temp_dir().join(format!("glimt-dpi-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        let wide = black_png(3, 2);
        let make = || {
            let mut png = wide[..33].to_vec();
            png.extend(png_chunk(b"pHYs", &[0, 0, 0, 204, 0, 0, 0, 98, 1]));
            png.extend(&wide[33..]);
            std::fs::write(&file, png).unwrap();
        };
        let dpi = |path: &std::path::Path| {
            let out = std::fs::read(path).unwrap();
            let at = out.windows(4).position(|w| w == b"pHYs").unwrap();
            out[at + 4..at + 13].to_vec()
        };
        let swapped = [0, 0, 0, 98, 0, 0, 0, 204, 1];
        let how = |turns| super::CopyAs {
            read: None,
            page: 0,
            rotate: true,
            turns,
            mirrored: false,
            crop: None,
            long_side: None,
            format: Some(super::Format::Png),
            jpeg_quality: 90,
            webp_quality: 90,
            strip: false,
        };
        make();
        let copy = super::save_as(
            &file,
            &how(1),
            &dir.join("b.png"),
            crate::files::file_io::fingerprint(&dir.join("b.png")),
        )
        .unwrap()
        .0;
        assert_eq!(dpi(&copy), swapped);
        let copy = super::save_as(
            &file,
            &how(2),
            &dir.join("c.png"),
            crate::files::file_io::fingerprint(&dir.join("c.png")),
        )
        .unwrap()
        .0;
        assert_eq!(dpi(&copy), [0, 0, 0, 204, 0, 0, 0, 98, 1]);
        super::save_rotated(&file, true, 1, false, 90).unwrap();
        assert_eq!(dpi(&file), swapped);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A JPEG is written also when its EXIF block is larger than an APP1 segment holds, without
    /// the block, and a block that fits is kept. A RAW's EXIF can be that large.
    #[test]
    fn a_jpeg_is_written_without_an_exif_block_too_large() {
        use crate::support::test_support::CANON_EXIF;
        use image::ImageDecoder;
        let exif_of = |exif: Vec<u8>| {
            let img = image::RgbImage::new(2, 2).into();
            let encoding = super::Encoding::Jpeg(90);
            let out = super::encode(None, img, None, Some(exif), None, encoding, false, 90);
            let reader = image::ImageReader::new(std::io::Cursor::new(out.unwrap()));
            let mut dec = reader
                .with_guessed_format()
                .unwrap()
                .into_decoder()
                .unwrap();
            dec.exif_metadata().unwrap()
        };
        assert_eq!(exif_of(CANON_EXIF.to_vec()).as_deref(), Some(CANON_EXIF));
        let mut large = CANON_EXIF.to_vec();
        large.resize(super::MAX_JPEG_EXIF + 1, 0);
        assert_eq!(exif_of(large), None);
    }

    /// A derived file is written from pixels its format holds: a float image as a 16-bit PNG,
    /// and grey as a grey JPEG. Before, a PNG of a 32-bit float TIFF failed to be written.
    #[test]
    fn a_derived_file_has_pixels_its_format_holds() {
        use image::ImageDecoder;
        let write = |img: image::DynamicImage, encoding| {
            let out = super::encode(None, img, None, None, None, encoding, false, 90);
            let out = out.unwrap();
            let reader = image::ImageReader::new(std::io::Cursor::new(out));
            reader
                .with_guessed_format()
                .unwrap()
                .into_decoder()
                .unwrap()
                .color_type()
        };
        let float = image::Rgb32FImage::from_pixel(2, 2, image::Rgb([0.5, 0.25, 1.0]));
        assert_eq!(
            write(float.into(), super::Encoding::Png),
            image::ColorType::Rgb16
        );
        let float = image::Rgba32FImage::from_pixel(2, 2, image::Rgba([0.5, 0.25, 1.0, 1.0]));
        assert_eq!(
            write(float.into(), super::Encoding::Png),
            image::ColorType::Rgba16
        );
        let grey = image::GrayImage::from_pixel(2, 2, image::Luma([90]));
        assert_eq!(
            write(grey.into(), super::Encoding::Jpeg(90)),
            image::ColorType::L8
        );
    }

    /// A derived file has the image's profile only where it describes the pixels written: a
    /// Gray profile with grey pixels, an RGB one with RGB pixels, and a CMYK one with neither.
    /// Before, a grey JPEG copied as a WebP, or a CMYK JPEG decoded to RGB, kept a profile of
    /// other pixels, which other programs showed in wrong colours.
    #[test]
    fn a_derived_file_has_a_profile_only_for_its_pixels() {
        use image::ImageDecoder;
        let rgb = moxcms::ColorProfile::new_display_p3().encode().unwrap();
        let other = |space: &[u8; 4]| {
            let mut p = rgb.clone();
            p[16..20].copy_from_slice(space);
            p
        };
        let (gray, cmyk) = (other(b"GRAY"), other(b"CMYK"));
        let profile = |img: image::DynamicImage, icc: &Vec<u8>, encoding| {
            let out = super::encode(
                None,
                img,
                Some(icc.clone()),
                None,
                None,
                encoding,
                false,
                90,
            );
            let reader = image::ImageReader::new(std::io::Cursor::new(out.unwrap()));
            let mut dec = reader
                .with_guessed_format()
                .unwrap()
                .into_decoder()
                .unwrap();
            dec.icc_profile().unwrap()
        };
        let grey = || image::DynamicImage::from(image::GrayImage::new(2, 2));
        let colour = || image::DynamicImage::from(image::RgbImage::new(2, 2));
        use super::Encoding::{Jpeg, Png, WebP};
        for encoding in [Jpeg(90), Png] {
            assert_eq!(profile(grey(), &gray, encoding), Some(gray.clone()));
            assert_eq!(profile(colour(), &gray, encoding), None);
            assert_eq!(profile(colour(), &rgb, encoding), Some(rgb.clone()));
            assert_eq!(profile(colour(), &cmyk, encoding), None);
        }
        assert_eq!(profile(grey(), &gray, WebP(false)), None);
        assert_eq!(profile(grey(), &rgb, WebP(false)), Some(rgb.clone()));
    }

    /// A turned PNG given the chunks of a broken one keeps what it can read of them, without a
    /// panic or a loop.
    #[test]
    fn survives_broken_png_chunks() {
        let (tall, mut old) = (black_png(2, 3), black_png(3, 2));
        old.splice(33..33, png_chunk(b"pHYs", &[0, 0, 0, 204, 0, 0, 0, 98, 1]));
        for broken in crate::support::test_support::broken(&old) {
            super::png_with_chunks(&tall, &broken, true, &|_| true);
        }
    }

    /// A PNG with a palette and transparency keeps every pixel when it is turned, as the manual
    /// says, though it is written in full colour.
    #[test]
    fn a_turned_palette_png_keeps_its_pixels() {
        let dir = std::env::temp_dir().join(format!("glimt-turn-palette-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        let mut enc = png::Encoder::new(std::fs::File::create(&file).unwrap(), 3, 1);
        enc.set_color(png::ColorType::Indexed);
        enc.set_depth(png::BitDepth::Two);
        enc.set_palette(vec![255, 0, 0, 0, 255, 0, 0, 0, 255]);
        enc.set_trns(vec![255, 128]);
        let mut writer = enc.write_header().unwrap();
        // The indices 0, 1 and 2, two bits each.
        writer.write_image_data(&[0b0001_1000]).unwrap();
        writer.finish().unwrap();
        let before = image::open(&file).unwrap().into_rgba8();
        super::save_rotated(&file, false, 1, false, 90).unwrap();
        let after = image::open(&file).unwrap().into_rgba8();
        assert_eq!(after, image::imageops::rotate90(&before));
        assert_eq!(before.get_pixel(1, 0).0, [0, 255, 0, 128]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A Photoshop image resource of the kind `id` holding `data`, with an empty name.
    fn photoshop_resource(id: u16, data: &[u8]) -> Vec<u8> {
        let mut resource = [&b"8BIM"[..], &id.to_be_bytes(), &[0, 0]].concat();
        resource.extend((data.len() as u32).to_be_bytes());
        resource.extend(data);
        if data.len() % 2 == 1 {
            resource.push(0);
        }
        resource
    }

    /// A PNG turned in place keeps its Photoshop resources, where ImageMagick keeps the IPTC
    /// caption and copyright, without the thumbnail among them. Before, a turn dropped them all,
    /// as a crop does (`a_crop_keeps_no_picture_of_the_whole_frame`). The resources' copies of
    /// the EXIF and XMP go too, because they hold the old orientation.
    #[test]
    fn a_turned_png_keeps_its_photoshop_resources_without_the_thumbnail() {
        let dir = std::env::temp_dir().join(format!("glimt-turn-8bim-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        let resources = [
            photoshop_resource(0x0404, b"COPYRIGHT"),
            photoshop_resource(0x040C, b"WHOLEFRAME"),
            photoshop_resource(0x0422, b"EXIF ORIENTATION 6"),
            photoshop_resource(0x0424, b"XMP ORIENTATION 6"),
        ]
        .concat();
        let key = "Raw profile type 8bim";
        crate::support::test_support::png_with_raw_profile(&file, "zTXt", key, &resources);
        super::save_rotated(&file, false, 1, false, 90).unwrap();
        let png = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&file).unwrap()));
        let reader = png.read_info().unwrap();
        let keys: [&[u8]; 1] = [key.as_bytes()];
        let texts: Vec<String> = crate::metadata::exif::png_texts(reader.info(), &keys).collect();
        assert_eq!(texts.len(), 1, "{texts:?}");
        let kept = crate::metadata::exif::raw_profile_bytes(&texts[0]).unwrap();
        assert_eq!(kept, photoshop_resource(0x0404, b"COPYRIGHT"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A turn of a PNG whose file cannot be read, so neither for its pixels nor for its
    /// Photoshop resources, is refused with its name. Before, a failed read of the resources was
    /// taken for a PNG without them, and the turn wrote the photo's own file anew without its
    /// IPTC caption, copyright and keywords, untold.
    #[test]
    fn a_turn_is_refused_when_its_photoshop_resources_cannot_be_read() {
        let gone = std::env::temp_dir().join(format!("glimt-8bim-gone-{}.png", std::process::id()));
        let refused = super::turned_file(&gone, false, 1, false, 90).unwrap_err();
        assert!(refused.contains("glimt-8bim-gone"), "{refused}");
    }

    /// A file that says it is a PNG but whose decoder cannot be made is not taken for a still
    /// image. Before, such a failure counted as "not animated", so an animation whose read
    /// failed once was turned and written anew with its first frame only.
    #[test]
    fn a_png_whose_decoder_cannot_be_made_is_not_called_still() {
        let dir = std::env::temp_dir().join(format!("glimt-animated-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.png");
        // An IHDR of 0×0 pixels with a CRC of zeros, which the png crate refuses.
        let header = [&b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR"[..], &[0; 17]].concat();
        std::fs::write(&path, header).unwrap();
        let animated = super::animated(path.as_path());
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(animated.is_err(), "{animated:?}");
    }

    /// A turn and a copy read their file once, and every step takes what it needs from that
    /// read (`Source`). Before, each step read the file again, so a share that failed one later
    /// read made that step's part none, untold: a turned PNG lost its text and DPI (`encode`),
    /// and a turned WebP its colour profile (`load_unturned`).
    #[test]
    fn a_turn_or_a_copy_reads_its_file_once() {
        use crate::images::decode::OPENS;
        let dir = std::env::temp_dir().join(format!("glimt-read-once-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let text = b"tEXtComment\0kept";
        let png = super::png_with_chunk_after_header(&black_png(4, 2), text).unwrap();
        std::fs::write(dir.join("a.png"), png).unwrap();
        image::RgbImage::new(4, 2).save(dir.join("a.webp")).unwrap();
        image::RgbImage::new(4, 2).save(dir.join("a.jpg")).unwrap();
        let opens = |path: &std::path::Path, work: &dyn Fn()| {
            OPENS.set(Some((path.to_owned(), 0)));
            work();
            OPENS.take().map_or(0, |(_, n)| n)
        };
        let mut counted = Vec::new();
        for name in ["a.png", "a.webp", "a.jpg"] {
            let path = dir.join(name);
            let copy = || drop(super::copy_bytes(&path, &copy_as(None, false)).unwrap());
            counted.push((name, "copy", opens(&path, &copy)));
            if name != "a.jpg" {
                let turn = || drop(super::turned_file(&path, true, 1, false, 90).unwrap());
                counted.push((name, "turn", opens(&path, &turn)));
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(counted.iter().all(|(.., n)| *n == 1), "{counted:?}");
    }

    /// Photoshop resources broken in thousands of ways are read without a panic or a loop.
    #[test]
    fn survives_broken_photoshop_resources() {
        let resources = [
            photoshop_resource(0x0404, b"COPYRIGHT"),
            photoshop_resource(0x0409, b"WHOLEFRAME"),
        ]
        .concat();
        for broken in crate::support::test_support::broken(&resources) {
            super::without_dropped_photoshop_resources(&broken);
        }
    }

    /// WebP files broken in thousands of ways are told lossless, lossy or neither without a
    /// panic or a loop.
    #[test]
    fn survives_broken_webp() {
        use image::ImageEncoder;
        let mut webp = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut webp)
            .write_image(&[0; 4 * 2 * 3], 4, 2, image::ExtendedColorType::Rgb8)
            .unwrap();
        let file =
            std::env::temp_dir().join(format!("glimt-test-webp-{}.webp", std::process::id()));
        for bytes in crate::support::test_support::broken(&webp) {
            std::fs::write(&file, bytes).unwrap();
            super::webp_lossless(&file);
        }
        std::fs::remove_file(file).unwrap();
    }

    /// The new bytes replace the image with its permissions. A failed replace leaves no
    /// temporary file, and the old one as it was.
    #[test]
    fn replaces_images_whole() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("glimt-test-replace-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("busy.png")).unwrap();
        std::fs::write(dir.join("busy.png/inside"), "x").unwrap();
        let file = dir.join("a.png");
        std::fs::write(&file, "old").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
        crate::files::file_io::replace_file(&file, b"new").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
        let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o640);
        // A folder cannot be replaced by a file.
        assert!(crate::files::file_io::replace_file(&dir.join("busy.png"), b"new").is_err());
        let left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(left.len(), 2, "{left:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// image writes lossless WebP (VP8L), and anything else is not taken for one.
    #[test]
    fn tells_lossless_webp() {
        let file = std::env::temp_dir().join(format!("glimt-{}.webp", std::process::id()));
        image::RgbImage::new(4, 4).save(&file).unwrap();
        assert_eq!(super::webp_lossless(&file), Some(true));
        std::fs::write(&file, b"RIFF\x04\0\0\0WEBP").unwrap();
        assert_eq!(super::webp_lossless(&file), None);
        std::fs::remove_file(file).unwrap();
    }

    /// A PNG turned keeps its XMP and EXIF when they come after the pixels, where ExifTool adds
    /// XMP. Before, the decoder read neither, and the turned PNG dropped both chunks, so the
    /// keywords were lost from the user's own file.
    #[test]
    fn a_turned_png_keeps_the_metadata_after_its_pixels() {
        use image::ImageDecoder;
        let dir = std::env::temp_dir().join(format!("glimt-turn-after-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        image::RgbImage::new(4, 2).save(&file).unwrap();
        // IFD0 with Make "Canon".
        let exif = b"MM\0*\0\0\0\x08\0\x01\x01\x0f\0\x02\0\0\0\x06\0\0\0\x1a\0\0\0\0Canon\0";
        let xmp = b"<x:xmpmeta>Oslo</x:xmpmeta>";
        let chunk = |body: Vec<u8>| {
            let mut out = ((body.len() - 4) as u32).to_be_bytes().to_vec();
            out.extend(&body);
            out.extend(super::crc32(&body).to_be_bytes());
            out
        };
        let mut bytes = std::fs::read(&file).unwrap();
        let iend = bytes.len() - 12;
        let after = [
            chunk([&b"iTXtXML:com.adobe.xmp\0\0\0\0\0"[..], xmp].concat()),
            chunk([&b"eXIf"[..], exif].concat()),
        ];
        bytes.splice(iend..iend, after.concat());
        std::fs::write(&file, &bytes).unwrap();
        super::save_rotated(&file, false, 1, false, 90).unwrap();
        let mut dec = image::ImageReader::open(&file)
            .unwrap()
            .into_decoder()
            .unwrap();
        assert_eq!(dec.dimensions(), (2, 4));
        assert_eq!(dec.xmp_metadata().unwrap().as_deref(), Some(&xmp[..]));
        let rows = crate::metadata::exif::read(&file);
        assert!(rows.contains(&("Camera", "Canon".to_string())), "{rows:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A PNG turned keeps the XMP and EXIF that sit only in a chunk the turn drops: ImageMagick's
    /// raw XMP profile, XMP compressed after the pixels, and a raw EXIF profile after them.
    /// Before, the turn dropped each of these chunks without reading it, so the keywords or the
    /// camera and date were lost from the user's own file.
    #[test]
    fn a_turned_png_keeps_metadata_in_every_chunk_it_drops() {
        use crate::support::test_support::{CANON_EXIF, png_with_texts, raw_profile_text};
        use image::ImageDecoder;
        let dir = std::env::temp_dir().join(format!("glimt-turn-forms-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        let xmp = "<x:xmpmeta>Oslo</x:xmpmeta>";
        let raw_xmp = raw_profile_text("xmp", xmp.as_bytes());
        let raw_exif = raw_profile_text("exif", CANON_EXIF);
        let cases = [
            (
                "raw XMP profile",
                ("zTXt", "Raw profile type xmp", &raw_xmp[..]),
                true,
            ),
            (
                "compressed XMP after",
                ("iTXt", "XML:com.adobe.xmp", xmp),
                false,
            ),
            (
                "raw EXIF after",
                ("zTXt", "Raw profile type exif", &raw_exif[..]),
                false,
            ),
        ];
        let mut lost = Vec::new();
        for (case, text, before) in cases {
            std::fs::write(&file, png_with_texts(&[text], before)).unwrap();
            super::save_rotated(&file, false, 1, false, 90).unwrap();
            let kept = match case {
                "raw EXIF after" => {
                    let rows = crate::metadata::exif::read(&file);
                    rows.iter()
                        .any(|(label, value)| *label == "Camera" && value.contains("Canon"))
                }
                _ => {
                    let reader = image::ImageReader::open(&file).unwrap();
                    let mut dec = reader.into_decoder().unwrap();
                    let xmp = dec.xmp_metadata().unwrap().unwrap_or_default();
                    xmp.windows(4).any(|w| w == b"Oslo")
                }
            };
            if !kept {
                lost.push(case);
            }
        }
        assert!(lost.is_empty(), "lost: {lost:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Every chunk of what is said about a PNG that a PNG written with new pixels drops, when the
    /// new file carries every kind of metadata, is one that `exif::png_metadata` reads back, and
    /// none is dropped when the new file carries none. The chunks are every text chunk of
    /// `PNG_METADATA_TEXT` and others, eXIf, and the colour and size chunks that hold for the
    /// same pixel values. A list of dropped chunks kept apart from the reader once dropped XMP
    /// and EXIF that nothing read, and the HDR colour chunks were dropped as well.
    #[test]
    fn a_png_chunk_is_dropped_only_when_it_is_read_back() {
        use crate::support::test_support::{CANON_EXIF, raw_profile_text};
        let raw = raw_profile_text("x", CANON_EXIF);
        let keys = (crate::metadata::exif::PNG_METADATA_TEXT.iter())
            .map(|(key, _)| *key)
            .chain([
                &b"Raw profile type iptc"[..],
                b"Raw profile type icc",
                b"Comment",
            ]);
        let mut chunks: Vec<(&[u8], Vec<u8>)> = keys
            .map(|key| {
                let text = match key {
                    b"XML:com.adobe.xmp" => b"<x:xmpmeta>Oslo</x:xmpmeta>".to_vec(),
                    _ => raw.as_bytes().to_vec(),
                };
                (&b"tEXt"[..], [key, b"\0", &text].concat())
            })
            .collect();
        chunks.push((b"eXIf", CANON_EXIF.to_vec()));
        chunks.push((b"tIME", vec![7, 234, 1, 2, 3, 4, 5]));
        chunks.push((b"pHYs", vec![0, 0, 11, 19, 0, 0, 11, 19, 1]));
        chunks.push((b"gAMA", 45_455u32.to_be_bytes().to_vec()));
        chunks.push((b"cHRM", vec![1; 32]));
        chunks.push((b"sRGB", vec![0]));
        // BT.2100 PQ, as an HDR PNG says it, and its mastering display and light levels.
        chunks.push((b"cICP", vec![9, 16, 0, 1]));
        for name in [b"mDCV", b"mDCv"] {
            chunks.push((name, vec![2; 24]));
        }
        for name in [b"cLLI", b"cLLi"] {
            chunks.push((name, vec![3; 8]));
        }
        let new = black_png(2, 2);
        for (name, body) in chunks {
            let chunk = png_chunk(name, &body);
            let mut old = new.clone();
            old.splice(old.len() - 12..old.len() - 12, chunk.clone());
            let has = |out: &[u8]| out.windows(chunk.len()).any(|w| w == chunk);
            let shown = if name == b"tEXt" {
                &body[..body.len().min(21)]
            } else {
                name
            };
            let label = String::from_utf8_lossy(shown).into_owned();
            assert!(
                has(&super::png_with_chunks(&new, &old, false, &|_| false)),
                "{label}"
            );
            if !has(&super::png_with_chunks(&new, &old, false, &|_| true)) {
                let found = crate::metadata::exif::png_metadata(&old);
                let read = [found.exif, found.xmp, found.photoshop_resources];
                assert!(
                    read.iter().any(Option::is_some),
                    "{label} dropped, not read"
                );
            }
        }
    }

    /// A PNG turned upright by its EXIF orientation and then a quarter turn keeps its EXIF,
    /// with an upright orientation, and its XMP.
    #[test]
    fn saves_rotated_png_with_exif() {
        use image::{ImageDecoder, ImageEncoder};
        let dir = std::env::temp_dir().join(format!("glimt-rotated-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        // IFD0 with Orientation 6 (turn 90° clockwise) and Make "Canon".
        let exif = b"MM\0*\0\0\0\x08\0\x02\x01\x0f\0\x02\0\0\0\x06\0\0\0\x26\
            \x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0Canon\0";
        let mut enc = image::codecs::png::PngEncoder::new(std::fs::File::create(&file).unwrap());
        enc.set_exif_metadata(exif.to_vec()).unwrap();
        image::RgbImage::new(4, 2).write_with_encoder(enc).unwrap();
        // And XMP, as digiKam writes keywords into a PNG.
        let xmp = b"<x:xmpmeta>Oslo</x:xmpmeta>";
        let with_xmp = super::png_with_xmp(&std::fs::read(&file).unwrap(), xmp).unwrap();
        std::fs::write(&file, with_xmp).unwrap();
        super::save_rotated(&file, true, 1, false, 90).unwrap();
        let mut dec = image::ImageReader::open(&file)
            .unwrap()
            .into_decoder()
            .unwrap();
        assert_eq!(dec.dimensions(), (4, 2));
        assert_eq!(
            dec.orientation().unwrap(),
            image::metadata::Orientation::NoTransforms
        );
        assert_eq!(dec.xmp_metadata().unwrap().as_deref(), Some(&xmp[..]));
        let rows = crate::metadata::exif::read(&file);
        assert!(rows.contains(&("Camera", "Canon".to_string())), "{rows:?}");
        // An animated PNG (an acTL chunk after IHDR) is refused and left as it was.
        let apng = dir.join("b.png");
        image::RgbImage::new(4, 2).save(&apng).unwrap();
        let mut bytes = std::fs::read(&apng).unwrap();
        let actl = [b"acTL".as_slice(), &[0, 0, 0, 1, 0, 0, 0, 0]].concat();
        let mut chunk = 8u32.to_be_bytes().to_vec();
        chunk.extend(&actl);
        chunk.extend(super::crc32(&actl).to_be_bytes());
        bytes.splice(33..33, chunk);
        std::fs::write(&apng, &bytes).unwrap();
        assert!(super::save_rotated(&apng, false, 1, false, 90).is_err());
        assert_eq!(std::fs::read(&apng).unwrap(), bytes);
        // A JPEG with a .png name is turned, and saved as a PNG.
        let misnamed = dir.join("c.png");
        image::RgbImage::new(4, 2)
            .save_with_format(&misnamed, image::ImageFormat::Jpeg)
            .unwrap();
        super::save_rotated(&misnamed, false, 1, false, 90).unwrap();
        assert_eq!(image::image_dimensions(&misnamed).unwrap(), (2, 4));
        // An animated GIF with a .png name is refused, as by its own name.
        let gif = dir.join("d.png");
        let frame = || image::Frame::new(image::RgbaImage::new(4, 2));
        image::codecs::gif::GifEncoder::new(std::fs::File::create(&gif).unwrap())
            .encode_frames([frame(), frame()])
            .unwrap();
        let before = std::fs::read(&gif).unwrap();
        assert!(super::save_rotated(&gif, false, 1, false, 90).is_err());
        assert_eq!(std::fs::read(&gif).unwrap(), before);
        // Through a symlink, the file it points to is turned, and the link stays a link.
        let link = dir.join("link.png");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        super::save_rotated(&link, false, 1, false, 90).unwrap();
        assert!(link.is_symlink());
        assert_eq!(image::image_dimensions(&file).unwrap(), (2, 4));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// An image is saved as the view showed it, also with a mirroring orientation. It is turned
    /// by it with Auto Rotate on, as it is without, and in both cases has an upright
    /// orientation after.
    #[test]
    fn saves_rotated_as_seen() {
        use image::{ImageDecoder, ImageEncoder};
        let dir = std::env::temp_dir().join(format!("glimt-seen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        let (red, blue) = (image::Rgb([255, 0, 0]), image::Rgb([0, 0, 255]));
        // Orientation 2 is mirrored left to right.
        let exif = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x02\0\0\0\0\0\0";
        for (auto_rotate, top) in [(false, red), (true, blue)] {
            let mut enc =
                image::codecs::png::PngEncoder::new(std::fs::File::create(&file).unwrap());
            enc.set_exif_metadata(exif.to_vec()).unwrap();
            image::RgbImage::from_fn(2, 1, |x, _| if x == 0 { red } else { blue })
                .write_with_encoder(enc)
                .unwrap();
            // With a quarter turn clockwise, the left pixel of what the view shows goes on top.
            super::save_rotated(&file, auto_rotate, 1, false, 90).unwrap();
            let mut dec = image::ImageReader::open(&file)
                .unwrap()
                .into_decoder()
                .unwrap();
            assert_eq!(
                dec.orientation().unwrap(),
                image::metadata::Orientation::NoTransforms
            );
            let img = crate::images::decode::from_decoder(dec)
                .unwrap()
                .into_rgb8();
            assert_eq!((img.dimensions(), *img.get_pixel(0, 0)), ((1, 2), top));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A simple WebP gets the extended header and an EXIF chunk that the decoder reads back.
    #[test]
    fn adds_exif_and_xmp() {
        use image::{ImageDecoder, ImageEncoder};
        let mut webp = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut webp)
            .write_image(&[0; 5 * 3 * 3], 5, 3, image::ExtendedColorType::Rgb8)
            .unwrap();
        let exif = b"II*\0\x08\0\0\0\0\0\0\0\0";
        let with = super::webp_with_chunk(&webp, b"EXIF", exif, 5, 3).unwrap();
        let xmp = b"<x:xmpmeta>keywords</x:xmpmeta>";
        let with = super::webp_with_chunk(&with, b"XMP ", xmp, 5, 3).unwrap();
        let mut dec = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(with)).unwrap();
        assert_eq!(dec.dimensions(), (5, 3));
        assert_eq!(dec.exif_metadata().unwrap().as_deref(), Some(&exif[..]));
        assert_eq!(dec.xmp_metadata().unwrap().as_deref(), Some(&xmp[..]));
        assert!(!dec.color_type().has_alpha());
        // One with alpha keeps it.
        let mut webp = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut webp)
            .write_image(&[0; 5 * 3 * 4], 5, 3, image::ExtendedColorType::Rgba8)
            .unwrap();
        let with = super::webp_with_chunk(&webp, b"EXIF", exif, 5, 3).unwrap();
        assert_eq!(with[20], 0x18);
        let dec = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(with)).unwrap();
        assert!(dec.color_type().has_alpha());
        // An ICC profile goes before the image's data, also after EXIF was added, and is read
        // back. A turned lossy WebP lost it, as ffmpeg drops it.
        let icc = moxcms::ColorProfile::new_display_p3().encode().unwrap();
        let with = super::webp_with_chunk(&webp, b"EXIF", exif, 5, 3).unwrap();
        let with = super::webp_with_chunk(&with, b"ICCP", &icc, 5, 3).unwrap();
        assert_eq!((&with[30..34], with[20]), (&b"ICCP"[..], 0x38));
        let mut dec = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(with)).unwrap();
        assert_eq!(dec.icc_profile().unwrap(), Some(icc));
        assert_eq!(dec.exif_metadata().unwrap().as_deref(), Some(&exif[..]));
        // A PNG with XMP in an iTXt chunk, read back by the png decoder, which checks its CRC.
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(&[0; 5 * 3 * 3], 5, 3, image::ExtendedColorType::Rgb8)
            .unwrap();
        let png = super::png_with_xmp(&png, xmp).unwrap();
        let mut dec = image::codecs::png::PngDecoder::new(std::io::Cursor::new(png)).unwrap();
        assert_eq!(dec.xmp_metadata().unwrap().as_deref(), Some(&xmp[..]));
        assert_eq!(super::crc32(b"IEND"), 0xae42_6082);
    }

    /// A part is saved as a new JPEG beside the image, as the view shows it, with its XMP. A
    /// second is never saved over the first, and the image itself is untouched.
    #[test]
    fn saves_a_cropped_copy() {
        use image::ImageDecoder;
        let dir = std::env::temp_dir().join(format!("glimt-crop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.jpg");
        let (red, blue) = (image::Rgb([255, 0, 0]), image::Rgb([0, 0, 255]));
        let mut jpeg = Vec::new();
        image::RgbImage::from_fn(16, 8, |x, _| if x < 8 { red } else { blue })
            .write_to(
                &mut std::io::Cursor::new(&mut jpeg),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        let xmp = b"<x:xmpmeta>keywords</x:xmpmeta>";
        std::fs::write(&file, super::jpeg_with_xmp(&jpeg, xmp).unwrap()).unwrap();
        let before = std::fs::read(&file).unwrap();
        let colour = |path: &std::path::Path| {
            let img = image::open(path).unwrap().into_rgb8();
            let p = img.get_pixel(img.width() / 2, img.height() / 2).0;
            (img.dimensions(), p[0] > 200 && p[2] < 60)
        };
        let how = |turns, part| super::CopyAs {
            read: None,
            page: 0,
            rotate: true,
            turns,
            mirrored: false,
            crop: Some(part),
            long_side: None,
            format: None,
            jpeg_quality: 92,
            webp_quality: 90,
            strip: false,
        };
        // The right half is blue.
        let new = super::save_cropped(&file, &how(0, [8, 0, 8, 8]), &Default::default())
            .unwrap()
            .0;
        assert_eq!(new, dir.join("a-cropped.jpg"));
        assert_eq!(colour(&new), ((8, 8), false));
        let mut dec = image::ImageReader::open(&new)
            .unwrap()
            .into_decoder()
            .unwrap();
        assert_eq!(dec.xmp_metadata().unwrap().as_deref(), Some(&xmp[..]));
        // Turned a quarter clockwise, the left (red) half is on top.
        let new = super::save_cropped(&file, &how(1, [0, 0, 8, 8]), &Default::default())
            .unwrap()
            .0;
        assert_eq!(new, dir.join("a-cropped-2.jpg"));
        assert_eq!(colour(&new), ((8, 8), true));
        assert_eq!(std::fs::read(&file).unwrap(), before);
        assert!(super::save_cropped(&file, &how(0, [8, 0, 9, 8]), &Default::default()).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A PNG whose EXIF is only in the text chunk exiv2 (digiKam, GIMP) and older ImageMagick
    /// write keeps it when turned in place and when cropped: in an eXIf chunk, upright, and
    /// without the old text chunk, which other programs would read the old way up. Before, the
    /// chunk was dropped and nothing took its EXIF over, so the date taken and camera were lost.
    #[test]
    fn png_exif_in_text_is_kept() {
        use crate::support::test_support::{CANON_EXIF, png_with_raw_profile};
        use image::ImageDecoder;
        let dir = std::env::temp_dir().join(format!("glimt-pngtext-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        let kept = |path: &std::path::Path| {
            let bytes = std::fs::read(path).unwrap();
            assert!(!bytes.windows(16).any(|w| w == b"Raw profile type"));
            let mut dec = image::ImageReader::open(path)
                .unwrap()
                .into_decoder()
                .unwrap();
            let exif = dec.exif_metadata().unwrap().expect("an eXIf chunk");
            assert!(exif.windows(5).any(|w| w == b"Canon"));
            assert!(exif.windows(19).any(|w| w == b"2020:01:02 03:04:05"));
            let upright = image::metadata::Orientation::from_exif_chunk(&exif);
            assert_eq!(upright, Some(image::metadata::Orientation::NoTransforms));
        };
        png_with_raw_profile(&file, "zTXt", "Raw profile type exif", CANON_EXIF);
        super::save_rotated(&file, true, 1, false, 90).unwrap();
        kept(&file);
        png_with_raw_profile(&file, "tEXt", "Raw profile type APP1", CANON_EXIF);
        let how = super::CopyAs {
            read: None,
            page: 0,
            rotate: true,
            turns: 0,
            mirrored: false,
            crop: Some([0, 0, 4, 4]),
            long_side: None,
            format: None,
            jpeg_quality: 92,
            webp_quality: 90,
            strip: false,
        };
        kept(
            &super::save_cropped(&file, &how, &Default::default())
                .unwrap()
                .0,
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A copy of a HEIC or RAW photo takes the EXIF the panel shows, which the image crate
    /// cannot read from them, as a bare TIFF block cut to what its directories name. Before, a
    /// copy of such a photo had no EXIF, and a RAW's whole 1 MB head would not fit a JPEG.
    #[test]
    fn a_copy_of_a_heic_or_raw_keeps_its_exif() {
        use crate::support::test_support::CANON_EXIF;
        let dir = std::env::temp_dir().join(format!("glimt-heic-exif-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let picture = vec![0x55; 200_000];
        let heic = [
            &b"\0\0\0\x18ftypheic\0\0\0\0mif1heic\0\0\0\x10"[..],
            b"Exif\0\0",
            CANON_EXIF,
            &picture,
        ];
        let raw = [CANON_EXIF, &picture];
        let mut files = vec![("a.nef", raw.concat())];
        // A HEIC is read only when built with it.
        if cfg!(feature = "heic") {
            files.push(("a.heic", heic.concat()));
        }
        for (name, bytes) in files {
            let file = dir.join(name);
            std::fs::write(&file, bytes).unwrap();
            let source = &crate::images::decode::Source::read(&file).unwrap();
            let (exif, _, _) =
                super::derived_metadata(source, true, 0, (4, 4), super::Derived::Copy).unwrap();
            let exif = exif.expect(name);
            assert_eq!(exif.len(), CANON_EXIF.len(), "{name}");
            assert!(
                exif.starts_with(b"MM\0*") && exif.ends_with(b"03:04:05\0"),
                "{name}"
            );
            let upright = image::metadata::Orientation::from_exif_chunk(&exif);
            assert_eq!(upright, Some(image::metadata::Orientation::NoTransforms));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A copy or turn of a photo whose EXIF cannot be read, as when a share stops answering
    /// between the read of the pixels and that of the metadata, is refused with the photo's
    /// name. Before, the failed read was taken for a photo without EXIF, and the copy was
    /// written without its camera, date and place, untold.
    #[test]
    fn a_copy_is_refused_when_its_exif_cannot_be_read() {
        let dir = std::env::temp_dir().join(format!("glimt-exif-gone-{}", std::process::id()));
        for name in ["a.jpg", "a.png", "a.nef", "a.webp"] {
            let gone = dir.join(name);
            let read = crate::metadata::exif::derived(&gone, super::Derived::Copy);
            assert!(read.is_err(), "{name}");
            let refused = super::source_of_copy(&gone).err().unwrap();
            assert!(refused.contains(name), "{refused}");
        }
    }

    /// A RAW's metadata read through the image crate that fails as a read of the file, as on a
    /// share that dropped after the preview was read, refuses the copy. Before, every failure
    /// of a RAW's read was taken for no XMP, and the copy lost the keywords in the file. What the
    /// image crate cannot make out of a RAW, as a TIFF, is still none.
    #[test]
    fn a_raw_whose_file_cannot_be_read_is_not_copied_without_its_metadata() {
        let io = |kind| image::ImageError::IoError(std::io::Error::from(kind));
        assert!(super::is_failed_read(
            &io(std::io::ErrorKind::TimedOut),
            true
        ));
        assert!(super::is_failed_read(
            &io(std::io::ErrorKind::UnexpectedEof),
            false
        ));
        assert!(!super::is_failed_read(
            &io(std::io::ErrorKind::UnexpectedEof),
            true
        ));
        let format = image::error::ImageFormatHint::Exact(image::ImageFormat::Tiff);
        let decoding = image::error::DecodingError::new(format, "no TIFF");
        let decoding = image::ImageError::Decoding(decoding);
        assert!(!super::is_failed_read(&decoding, true));
        // A limit of the reader is no proof that the metadata is not there.
        let kind = image::error::LimitErrorKind::InsufficientMemory;
        let limits = image::ImageError::Limits(image::error::LimitError::from_kind(kind));
        assert!(super::is_failed_read(&limits, false));
        assert!(!super::is_failed_read(&limits, true));
    }

    /// A copy of a TIFF too large to be read whole, such as a large scan, keeps the XMP at its
    /// start (its keywords), read from the file as Glimt 0.99 read it. Before, such a copy was
    /// made without its metadata, untold. Its XMP is longer than a 32nd of its pixels' bytes, as
    /// a Photoshop file's history can be, which the image crate's read refused, and the copy
    /// with it.
    #[test]
    fn a_copy_of_a_tiff_too_large_to_be_read_whole_keeps_its_xmp() {
        let dir = std::env::temp_dir().join(format!("glimt-large-tiff-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let packet = b"<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'><rdf:Description rdf:about='' xmlns:dc='http://purl.org/dc/elements/1.1/'><dc:subject><rdf:Bag><rdf:li>KeptWord</rdf:li></rdf:Bag></dc:subject></rdf:Description></rdf:RDF></x:xmpmeta>";
        let xmp = [&packet[..], &[b' '; 1024]].concat();
        // A grey TIFF of 128×128 pixels at 134, after IFD0, and its XMP (tag 700) after them.
        let entry = |tag: u16, kind: u16, count: u32, value: [u8; 4]| {
            [
                &tag.to_le_bytes()[..],
                &kind.to_le_bytes(),
                &count.to_le_bytes(),
                &value,
            ]
            .concat()
        };
        let short = |tag: u16, value: u16| entry(tag, 3, 1, [value as u8, 0, 0, 0]);
        let mut tiff = b"II*\0\x08\0\0\0\x0a\0".to_vec();
        for (tag, value) in [(256, 128), (257, 128), (258, 8), (259, 1), (262, 1)] {
            tiff.extend(short(tag, value));
        }
        tiff.extend(entry(273, 4, 1, 134u32.to_le_bytes()));
        tiff.extend(short(277, 1));
        tiff.extend(short(278, 128));
        tiff.extend(entry(279, 4, 1, 16384u32.to_le_bytes()));
        tiff.extend(entry(700, 1, xmp.len() as u32, 16518u32.to_le_bytes()));
        tiff.extend([0; 4 + 16384]);
        tiff.extend(&xmp);
        let mut kept = Vec::new();
        for (name, length) in [
            ("small.tif", tiff.len() as u64),
            ("large.tif", crate::images::decode::MAX_DECODE_BYTES + 1),
        ] {
            let path = dir.join(name);
            std::fs::write(&path, &tiff).unwrap();
            // The rest of a large one is a hole, which takes no room on the disk.
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_len(length)
                .unwrap();
            let how = copy_as(Some(super::Format::Jpeg), false);
            let copy = super::copy_bytes(&path, &how).map(|(out, _)| out.bytes);
            kept.push((
                name,
                copy.map(|out| out.windows(8).any(|w| w == b"KeptWord")),
            ));
        }
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(kept.iter().all(|(_, k)| *k == Ok(true)), "{kept:?}");
    }

    /// The keywords of a TIFF or DNG whose first image is raw sensor data (CFA), which the tiff
    /// crate does not decode, are shown, and a copy keeps them. Before, its XMP was read as
    /// none, so a keyword edit started a sidecar that hid the file's own keywords.
    #[test]
    fn a_tiff_whose_first_image_is_raw_sensor_data_keeps_its_xmp() {
        let dir = std::env::temp_dir().join(format!("glimt-cfa-tiff-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let xmp = b"<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'><rdf:Description rdf:about='' xmlns:dc='http://purl.org/dc/elements/1.1/'><dc:subject><rdf:Bag><rdf:li>KeptWord</rdf:li></rdf:Bag></dc:subject></rdf:Description></rdf:RDF></x:xmpmeta>";
        let entry = |tag: u16, kind: u16, count: u32, value: u32| {
            [
                &tag.to_le_bytes()[..],
                &kind.to_le_bytes(),
                &count.to_le_bytes(),
                &value.to_le_bytes(),
            ]
            .concat()
        };
        // One pixel of CFA (Photometric 32803) at 134, after IFD0, and the XMP after it.
        let mut tiff = b"II*\0\x08\0\0\0\x0a\0".to_vec();
        for (tag, value) in [(256, 1), (257, 1), (258, 8), (259, 1), (262, 32803)] {
            tiff.extend(entry(tag, 3, 1, value));
        }
        tiff.extend(entry(273, 4, 1, 134));
        tiff.extend(entry(277, 3, 1, 1));
        tiff.extend(entry(278, 3, 1, 1));
        tiff.extend(entry(279, 4, 1, 1));
        tiff.extend(entry(700, 7, xmp.len() as u32, 135));
        tiff.extend([0; 4 + 1]);
        tiff.extend(xmp);
        let mut kept = Vec::new();
        for name in ["a.tif", "a.dng"] {
            let file = dir.join(name);
            std::fs::write(&file, &tiff).unwrap();
            let shown = crate::metadata::xmp::read(&file).keywords;
            let source = &crate::images::decode::Source::read(&file).unwrap();
            let copied = super::derived_metadata(source, true, 0, (4, 4), super::Derived::Copy)
                .map(|(_, xmp, _)| xmp.is_some_and(|x| x.windows(8).any(|w| w == b"KeptWord")));
            kept.push((name, shown, copied));
        }
        std::fs::remove_dir_all(&dir).unwrap();
        for (name, shown, copied) in kept {
            assert_eq!(shown, ["KeptWord"], "{name}");
            assert_eq!(copied, Ok(true), "{name}");
        }
    }

    /// A copy of a file too large to be read whole, of a format the image crate does not know
    /// (a PSB that an added format reads), has no metadata it could keep, and is made. Before,
    /// the refusal by its size was taken for a failed read, and Save As and Crop refused it.
    #[test]
    fn a_file_too_large_to_be_read_whole_is_copied_without_metadata() {
        struct RemovedAtTheEnd(std::path::PathBuf);
        impl Drop for RemovedAtTheEnd {
            fn drop(&mut self) {
                // Not told: the folder is the test's own, and this removes it also when the test
                // fails.
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = std::env::temp_dir().join(format!("glimt-too-large-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = RemovedAtTheEnd(dir);
        let file = dir.0.join("a.psb");
        let sparse = std::fs::File::create(&file).unwrap();
        sparse
            .set_len(crate::images::decode::MAX_DECODE_BYTES + 1)
            .unwrap();
        assert!(super::source_of_copy(&file).unwrap().is_none());
        let (exif, xmp, _) =
            super::derived_metadata(&file, true, 0, (4, 4), super::Derived::Copy).unwrap();
        assert!(exif.is_none() && xmp.is_none());
    }

    /// A photo whose XMP cannot be read (here compressed, with its data broken) is neither turned
    /// nor copied, and its file is left as it was. Before, the failed read was taken for a photo
    /// without XMP, so a turn wrote the photo's own file anew without its keywords, comment and
    /// stars, untold. A copy with its metadata stripped reads none, and is still made.
    #[test]
    fn a_photo_whose_xmp_cannot_be_read_is_not_written_without_it() {
        let dir = std::env::temp_dir().join(format!("glimt-xmp-broken-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        // An iTXt chunk of XMP, compressed (flag 1, method 0), whose zlib data is no zlib.
        let itxt = [&b"XML:com.adobe.xmp\0\x01\0\0\0"[..], b"not zlib data"].concat();
        let mut png = black_png(4, 2);
        png.splice(33..33, png_chunk(b"iTXt", &itxt));
        std::fs::write(&file, &png).unwrap();
        let refused = super::save_rotated(&file, false, 1, false, 90).unwrap_err();
        assert!(refused.contains("a.png"), "{refused}");
        assert_eq!(std::fs::read(&file).unwrap(), png);
        let refused = super::copy_bytes(&file, &copy_as(None, false))
            .map(drop)
            .unwrap_err();
        assert!(refused.contains("a.png"), "{refused}");
        super::copy_bytes(&file, &copy_as(None, true))
            .map(drop)
            .unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A PNG turned keeps its whole EXIF block, also what lies past the values its directories
    /// name, and an Exif directory named by a pointer of type IFD (13), as libtiff writes it.
    /// Before, the turned file got the block cut as for a copy, which lost both, and with them
    /// the date the photo was taken.
    #[test]
    fn a_turned_png_keeps_its_whole_exif() {
        use crate::support::test_support::CANON_EXIF;
        use image::ImageEncoder;
        let dir = std::env::temp_dir().join(format!("glimt-turned-exif-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut block = [CANON_EXIF, b"a SubIFDs directory"].concat();
        // The Exif pointer's type, LONG (4), is made IFD (13).
        block[37] = 13;
        let file = dir.join("a.png");
        let mut out = std::fs::File::create(&file).unwrap();
        let mut enc = image::codecs::png::PngEncoder::new(&mut out);
        enc.set_exif_metadata(block.clone()).unwrap();
        image::RgbImage::new(4, 4).write_with_encoder(enc).unwrap();
        let source = &crate::images::decode::Source::read(&file).unwrap();
        let (exif, _, _) =
            super::derived_metadata(source, true, 0, (4, 4), super::Derived::Turned).unwrap();
        let exif = exif.unwrap();
        assert_eq!(exif.len(), block.len());
        assert!(exif.ends_with(b"03:04:05\0a SubIFDs directory"));
        let upright = image::metadata::Orientation::from_exif_chunk(&exif);
        assert_eq!(upright, Some(image::metadata::Orientation::NoTransforms));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A WebP whose EXIF chunk starts with "Exif\0\0", as some programs write it, gives a
    /// JPEG or PNG copy an EXIF block that starts with its TIFF header. Before, a JPEG copy had
    /// the header twice and a PNG copy an eXIf chunk no program reads.
    #[test]
    fn a_copy_of_a_webp_with_an_exif_header_has_one() {
        use crate::support::test_support::CANON_EXIF;
        use image::{ImageDecoder, ImageEncoder};
        let dir = std::env::temp_dir().join(format!("glimt-webp-exif-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.webp");
        let mut out = std::fs::File::create(&file).unwrap();
        let mut enc = image::codecs::webp::WebPEncoder::new_lossless(&mut out);
        enc.set_exif_metadata([&b"Exif\0\0"[..], CANON_EXIF].concat())
            .unwrap();
        image::RgbImage::new(4, 4).write_with_encoder(enc).unwrap();
        for format in [super::Format::Jpeg, super::Format::Png] {
            let how = super::CopyAs {
                read: None,
                page: 0,
                rotate: true,
                turns: 0,
                mirrored: false,
                crop: None,
                long_side: None,
                format: Some(format),
                jpeg_quality: 90,
                webp_quality: 90,
                strip: false,
            };
            let to = super::save_as(
                &file,
                &how,
                &dir.join("b"),
                crate::files::file_io::fingerprint(&dir.join("b")),
            )
            .unwrap()
            .0;
            let mut dec = image::ImageReader::open(&to)
                .unwrap()
                .into_decoder()
                .unwrap();
            let exif = dec.exif_metadata().unwrap().expect("an EXIF block");
            assert!(exif.starts_with(b"MM\0*"), "{}", to.display());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Save As saves smaller and in another format, with its extension made the format's and
    /// the metadata kept or left out, and never over the image itself.
    #[test]
    fn saves_as_another_format_and_size() {
        use image::{ImageDecoder, ImageEncoder};
        let dir = std::env::temp_dir().join(format!("glimt-save-as-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        let exif = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x01\0\0\0\0\0\0";
        let mut enc = image::codecs::png::PngEncoder::new(std::fs::File::create(&file).unwrap());
        enc.set_exif_metadata(exif.to_vec()).unwrap();
        image::RgbImage::from_pixel(400, 200, image::Rgb([200, 30, 30]))
            .write_with_encoder(enc)
            .unwrap();
        let how = |format, strip| super::CopyAs {
            read: None,
            page: 0,
            rotate: true,
            turns: 0,
            mirrored: false,
            crop: None,
            long_side: Some(100),
            format,
            jpeg_quality: 90,
            webp_quality: 90,
            strip,
        };
        // When named without an extension, the format's is added.
        let to = super::save_as(
            &file,
            &how(Some(super::Format::Jpeg), false),
            &dir.join("b"),
            crate::files::file_io::fingerprint(&dir.join("b")),
        );
        let to = to.unwrap().0;
        assert_eq!(to, dir.join("b.jpg"));
        let mut dec = image::ImageReader::open(&to)
            .unwrap()
            .into_decoder()
            .unwrap();
        assert_eq!(dec.dimensions(), (100, 50));
        assert!(dec.exif_metadata().unwrap().is_some());
        let to = super::save_as(
            &file,
            &how(Some(super::Format::WebP), true),
            &dir.join("c.webp"),
            crate::files::file_io::fingerprint(&dir.join("c.webp")),
        );
        let mut dec = image::ImageReader::open(to.unwrap().0)
            .unwrap()
            .into_decoder()
            .unwrap();
        assert_eq!(dec.dimensions(), (100, 50));
        assert!(dec.exif_metadata().unwrap().is_none());
        // Never the image itself, also asked for by name, or by another name of it.
        assert!(
            super::save_as(
                &file,
                &how(None, false),
                &file,
                crate::files::file_io::fingerprint(&file)
            )
            .is_err()
        );
        let other = dir.join("other.png");
        std::fs::hard_link(&file, &other).unwrap();
        assert!(
            super::save_as(
                &file,
                &how(None, false),
                &other,
                crate::files::file_io::fingerprint(&other)
            )
            .is_err()
        );
        assert_eq!(image::image_dimensions(&file).unwrap(), (400, 200));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Save As refuses when the look at whether the chosen name is the image itself fails.
    /// Before, the failure was taken for another file, and the image was written over.
    #[test]
    fn save_as_refuses_when_the_look_at_the_name_fails() {
        use crate::files::file_io::fingerprint;
        let dir = std::env::temp_dir().join(format!("glimt-save-as-look-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.png");
        image::RgbImage::new(4, 4).save(&a).unwrap();
        let before = std::fs::read(&a).unwrap();
        let how = super::CopyAs {
            read: None,
            page: 0,
            rotate: true,
            turns: 1,
            mirrored: false,
            crop: None,
            long_side: None,
            format: None,
            jpeg_quality: 90,
            webp_quality: 90,
            strip: true,
        };
        crate::support::threads::lock_even_if_poisoned(&super::LOOK_FAILS).push(a.clone());
        let saved = super::save_as(&a, &how, &a, fingerprint(&a));
        crate::support::threads::lock_even_if_poisoned(&super::LOOK_FAILS).retain(|f| *f != a);
        assert!(saved.is_err());
        assert_eq!(std::fs::read(&a).unwrap(), before);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Save As replaces only the file the chooser let it replace. A file put at a name that was
    /// free at the pick, or put in the place of the file picked, stays as it is.
    #[test]
    fn saves_as_only_over_the_file_picked() {
        use crate::files::file_io::fingerprint;
        let dir = std::env::temp_dir().join(format!("glimt-save-as-picked-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b, c) = (dir.join("a.png"), dir.join("b.png"), dir.join("c.png"));
        image::RgbImage::new(4, 4).save(&a).unwrap();
        let how = super::CopyAs {
            read: None,
            page: 0,
            rotate: true,
            turns: 0,
            mirrored: false,
            crop: None,
            long_side: None,
            format: None,
            jpeg_quality: 90,
            webp_quality: 90,
            strip: false,
        };
        std::fs::write(&b, "picked").unwrap();
        let at_pick = fingerprint(&b);
        std::fs::remove_file(&b).unwrap();
        std::fs::write(&b, "another one").unwrap();
        assert!(super::save_as(&a, &how, &b, at_pick).is_err());
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "another one");
        std::fs::write(&c, "theirs").unwrap();
        assert!(super::save_as(&a, &how, &c, None).is_err());
        assert_eq!(std::fs::read_to_string(&c).unwrap(), "theirs");
        super::save_as(&a, &how, &b, fingerprint(&b)).unwrap();
        assert_eq!(image::image_dimensions(&b).unwrap(), (4, 4));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A crop of a file whose name is not UTF-8 keeps that name's bytes. "caf\xe9.png" became
    /// "caf\u{FFFD}-cropped.png", a name the user never chose.
    #[test]
    fn a_crop_keeps_a_name_that_is_not_utf8() {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};
        let dir = std::env::temp_dir().join(format!("glimt-crop-name-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(std::ffi::OsStr::from_bytes(b"caf\xe9.png"));
        image::RgbImage::new(8, 8)
            .save_with_format(&file, image::ImageFormat::Png)
            .unwrap();
        let how = super::CopyAs {
            read: None,
            page: 0,
            rotate: true,
            turns: 0,
            mirrored: false,
            crop: Some([0, 0, 4, 4]),
            long_side: None,
            format: None,
            jpeg_quality: 90,
            webp_quality: 90,
            strip: false,
        };
        let new = super::save_cropped(&file, &how, &Default::default())
            .unwrap()
            .0;
        assert_eq!(
            new.file_name().unwrap().to_owned().into_vec(),
            b"caf\xe9-cropped.png"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// An XMP packet as Photoshop or Bridge writes one, with keywords, a thumbnail of the whole
    /// frame, the pixel sizes as attributes and an orientation.
    const BRIDGE_XMP: &str = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF>\
        <rdf:Description tiff:Orientation=\"6\" tiff:ImageWidth=\"8\" \
        exif:PixelYDimension='8'><dc:subject><rdf:Bag><rdf:li>beach</rdf:li></rdf:Bag>\
        </dc:subject><xmp:Thumbnails><rdf:Alt><rdf:li rdf:parseType=\"Resource\">\
        <xmpGImg:image>/9j/WHOLEFRAME</xmpGImg:image></rdf:li></rdf:Alt></xmp:Thumbnails>\
        <xap:Thumbnails/></rdf:Description></rdf:RDF></x:xmpmeta>";

    /// A crop keeps no picture of the whole frame: not in its XMP (xmp:Thumbnails), nor in its
    /// sidecar's, nor in a PNG's Photoshop resources ("Raw profile type 8bim"). It keeps the
    /// keywords and a PNG's comment, and its sidecar's orientation is upright as its pixels.
    /// The XMP's thumbnail was copied as it was, so a face cropped out and shared still had
    /// the whole photo inside.
    #[test]
    fn a_crop_keeps_no_picture_of_the_whole_frame() {
        let dir = std::env::temp_dir().join(format!("glimt-crop-thumb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        let mut png = super::png_with_xmp(&black_png(8, 8), BRIDGE_XMP.as_bytes()).unwrap();
        png.splice(
            33..33,
            png_chunk(b"tEXt", b"Raw profile type 8bim\0WHOLEFRAME"),
        );
        png.splice(33..33, png_chunk(b"tEXt", b"Comment\0hello"));
        std::fs::write(&file, &png).unwrap();
        std::fs::write(crate::metadata::xmp::sidecar(&file), BRIDGE_XMP).unwrap();
        let how = super::CopyAs {
            read: None,
            page: 0,
            rotate: false,
            turns: 0,
            mirrored: false,
            crop: Some([0, 0, 4, 4]),
            long_side: None,
            format: None,
            jpeg_quality: 90,
            webp_quality: 90,
            strip: false,
        };
        let new = super::save_cropped(&file, &how, &Default::default())
            .unwrap()
            .0;
        let has =
            |bytes: &[u8], what: &str| bytes.windows(what.len()).any(|w| w == what.as_bytes());
        let copy = std::fs::read(&new).unwrap();
        let side = std::fs::read(crate::metadata::xmp::sidecar(&new)).unwrap();
        for bytes in [&copy, &side] {
            assert!(!has(bytes, "WHOLEFRAME") && !has(bytes, "Thumbnails"));
            assert!(!has(bytes, "ImageWidth") && !has(bytes, "PixelYDimension"));
            assert!(has(bytes, "<rdf:li>beach</rdf:li>"));
        }
        assert!(has(&copy, "hello"));
        assert!(has(&side, "tiff:Orientation=\"1\""));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A turn saved sets the orientation in the photo's sidecar too, so digiKam, which reads
    /// the sidecar first, shows it turned as Glimt does. A JPEG's sidecar gets the new EXIF
    /// orientation, and a PNG turned in its pixels gets 1 and loses the old thumbnail. Before,
    /// only the XMP inside a JPEG was set, and the sidecar turned the photo back.
    #[test]
    fn a_turn_saved_sets_its_sidecar() {
        let dir = std::env::temp_dir().join(format!("glimt-turn-side-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let has = |path: &std::path::Path, what: &str| {
            let side = std::fs::read(crate::metadata::xmp::sidecar(path)).unwrap();
            side.windows(what.len()).any(|w| w == what.as_bytes())
        };
        let jpeg = dir.join("a.jpg");
        image::RgbImage::new(8, 4).save(&jpeg).unwrap();
        let side = BRIDGE_XMP.replace("Orientation=\"6\"", "Orientation=\"1\"");
        std::fs::write(crate::metadata::xmp::sidecar(&jpeg), side).unwrap();
        crate::metadata::exif::write_orientation(&jpeg, 1, false, true).unwrap();
        assert!(has(&jpeg, "tiff:Orientation=\"6\""));
        assert!(has(&jpeg, "<rdf:li>beach</rdf:li>"));
        let png = dir.join("b.png");
        std::fs::write(&png, black_png(8, 4)).unwrap();
        std::fs::write(crate::metadata::xmp::sidecar(&png), BRIDGE_XMP).unwrap();
        super::save_rotated(&png, true, 1, false, 90).unwrap();
        assert_eq!(image::image_dimensions(&png).unwrap(), (4, 8));
        assert!(has(&png, "tiff:Orientation=\"1\""));
        assert!(!has(&png, "WHOLEFRAME") && has(&png, "<rdf:li>beach</rdf:li>"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A turn saved to a read-only JPEG or PNG is refused, and its sidecar is left byte for
    /// byte as it was. Before, the sidecar was changed before the image was refused, so it said
    /// the JPEG was turned, and the PNG's lost its thumbnail and pixel sizes for good.
    #[test]
    fn a_refused_turn_leaves_its_sidecar() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("glimt-turn-ro-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (jpeg, png) = (dir.join("a.jpg"), dir.join("b.png"));
        image::RgbImage::new(8, 4).save(&jpeg).unwrap();
        std::fs::write(&png, black_png(8, 4)).unwrap();
        let side = BRIDGE_XMP.replace("Orientation=\"6\"", "Orientation=\"1\"");
        for file in [&jpeg, &png] {
            std::fs::write(crate::metadata::xmp::sidecar(file), &side).unwrap();
            std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o444)).unwrap();
        }
        let image = std::fs::read(&jpeg).unwrap();
        assert!(crate::metadata::exif::write_orientation(&jpeg, 1, false, true).is_err());
        assert!(super::save_rotated(&png, true, 1, false, 90).is_err());
        assert_eq!(std::fs::read(&jpeg).unwrap(), image);
        for file in [&jpeg, &png] {
            let now = std::fs::read_to_string(crate::metadata::xmp::sidecar(file)).unwrap();
            assert_eq!(now, side, "{}", file.display());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A turn saved whose rename surely fails after its sidecar was set (a file held open on a
    /// share, EBUSY) leaves the image and its sidecar byte for byte as they were. Before, the
    /// JPEG's sidecar said it was turned while the JPEG was not, and the PNG's lost its
    /// thumbnail.
    #[test]
    fn a_turn_whose_rename_fails_leaves_its_sidecar() {
        use crate::files::file_io::REPLACE_FAILS;
        let dir = std::env::temp_dir().join(format!("glimt-turn-busy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = std::fs::canonicalize(&dir).unwrap();
        let (jpeg, png) = (dir.join("a.jpg"), dir.join("b.png"));
        image::RgbImage::new(8, 4).save(&jpeg).unwrap();
        std::fs::write(&png, black_png(8, 4)).unwrap();
        let side = BRIDGE_XMP.replace("Orientation=\"6\"", "Orientation=\"1\"");
        for (file, errno) in [(&jpeg, libc::EBUSY), (&png, libc::EBUSY)] {
            std::fs::write(crate::metadata::xmp::sidecar(file), &side).unwrap();
            let image = std::fs::read(file).unwrap();
            REPLACE_FAILS.set(Some((file.clone(), errno)));
            let turned = match file == &jpeg {
                true => crate::metadata::exif::write_orientation(file, 1, false, true),
                false => super::save_rotated(file, true, 1, false, 90),
            };
            REPLACE_FAILS.set(None);
            assert!(turned.is_err(), "{}", file.display());
            assert_eq!(std::fs::read(file).unwrap(), image);
            let now = std::fs::read_to_string(crate::metadata::xmp::sidecar(file)).unwrap();
            assert_eq!(now, side, "{}", file.display());
        }
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            4,
            "a temporary file was left"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Save As over a file whose rename surely fails (a file held open on a share, EBUSY, or
    /// another user's file in a folder with the sticky bit, EPERM) leaves that file and its
    /// sidecar as they were, with nothing hidden left beside them. Before, the sidecar was
    /// removed before the rename, and lost for good.
    #[test]
    fn a_save_as_whose_rename_fails_keeps_the_sidecar() {
        use crate::files::file_io::{REPLACE_FAILS, fingerprint};
        let dir = std::env::temp_dir().join(format!("glimt-save-as-busy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = std::fs::canonicalize(&dir).unwrap();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        image::RgbImage::new(8, 8).save(&a).unwrap();
        image::RgbImage::new(4, 4).save(&b).unwrap();
        let side = |p: &std::path::Path| crate::metadata::xmp::sidecar(p);
        std::fs::write(side(&a), "a's").unwrap();
        std::fs::write(side(&b), "b's").unwrap();
        let image = std::fs::read(&b).unwrap();
        for errno in [libc::EBUSY, libc::EPERM] {
            REPLACE_FAILS.set(Some((b.clone(), errno)));
            let saved = super::save_as(&a, &copy_as(None, false), &b, fingerprint(&b));
            REPLACE_FAILS.set(None);
            assert!(saved.is_err(), "{saved:?}");
            assert_eq!(std::fs::read(&b).unwrap(), image);
            assert_eq!(std::fs::read_to_string(side(&b)).unwrap(), "b's");
            assert_eq!(
                std::fs::read_dir(&dir).unwrap().count(),
                4,
                "a file was left"
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Save As over a file on a share that renamed the copy over it and lost its answer (EIO)
    /// is saved: the copy has its own sidecar, and the replaced file's is not left hidden.
    /// Before, the copy was told as not saved, without its sidecar, and the replaced file's
    /// sidecar stayed under a hidden name.
    #[test]
    fn a_save_as_whose_rename_lost_its_answer_is_saved() {
        use crate::files::file_io::{ANSWER_LOST_AT, fingerprint};
        let dir = std::env::temp_dir().join(format!("glimt-save-as-lost-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = std::fs::canonicalize(&dir).unwrap();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        image::RgbImage::new(8, 8).save(&a).unwrap();
        image::RgbImage::new(4, 4).save(&b).unwrap();
        let side = |p: &std::path::Path| crate::metadata::xmp::sidecar(p);
        std::fs::write(side(&a), "a's").unwrap();
        std::fs::write(side(&b), "b's").unwrap();
        ANSWER_LOST_AT.set(Some(b.clone()));
        let saved = super::save_as(&a, &copy_as(None, false), &b, fingerprint(&b));
        ANSWER_LOST_AT.set(None);
        assert_eq!(saved, Ok((b.clone(), None)));
        assert_eq!(image::image_dimensions(&b).unwrap(), (8, 8));
        assert_eq!(std::fs::read_to_string(side(&b)).unwrap(), "a's");
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            4,
            "a file was left"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Save As whose set-aside of the replaced file's sidecar was done on a share that lost its
    /// answer, while the look at the sidecar's name fails too, leaves the file and names both the
    /// sidecar and the hidden name it may be at. Before, the error named only the sidecar
    /// ("b.png.xmp: Input/output error"), and the sidecar stayed hidden under a name no message
    /// gave.
    #[test]
    fn a_save_as_whose_sidecar_set_aside_lost_its_answer_names_where_it_is() {
        use crate::files::file_io::{ANSWER_LOST_AT, fingerprint};
        let dir =
            std::env::temp_dir().join(format!("glimt-save-aside-lost-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = std::fs::canonicalize(&dir).unwrap();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        image::RgbImage::new(8, 8).save(&a).unwrap();
        image::RgbImage::new(4, 4).save(&b).unwrap();
        let side = crate::metadata::xmp::sidecar(&b);
        std::fs::write(&side, "b's").unwrap();
        ANSWER_LOST_AT.set(Some(side.clone()));
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.fails_after_step(&side, &[&side], libc::EIO);
        let saved = super::save_as(&a, &copy_as(None, false), &b, fingerprint(&b));
        drop(share);
        ANSWER_LOST_AT.set(None);
        let told = saved.unwrap_err();
        assert_eq!(image::image_dimensions(&b).unwrap(), (4, 4));
        let hidden: Vec<_> = (std::fs::read_dir(&dir).unwrap())
            .map(|e| e.unwrap().path())
            .filter(|p| p.to_string_lossy().contains(".glimt-tmp-"))
            .collect();
        assert_eq!(hidden.len(), 1, "{hidden:?}");
        assert_eq!(std::fs::read_to_string(&hidden[0]).unwrap(), "b's");
        assert!(told.contains(&hidden[0].display().to_string()), "{told}");
        assert!(told.contains(&side.display().to_string()), "{told}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Save As and a turn whose rename failed with an error that may mean it was done (EIO)
    /// put nothing back: the replaced file's sidecar stays aside and is named, and the turned
    /// image's sidecar keeps its new orientation, which the error says. This holds for a share
    /// that lost its answer with the new version still beside the name, and for rclone or s3fs
    /// on S3, which rename by a copy whose delete can fail, also when the copy has the replaced
    /// file's size and time, as a turn written twice in one second has on a mount that keeps
    /// whole seconds. Before, a name that still opened as the file that was there counted as a
    /// rename not done, so the copy got the replaced file's keywords and stars, and the turned
    /// image got its old orientation back in its sidecar.
    #[test]
    fn a_rename_that_may_have_been_done_puts_nothing_back() {
        use crate::files::file_io::{RENAME_COPIES_TO, REPLACE_FAILS, fingerprint};
        let dir = std::env::temp_dir().join(format!("glimt-save-unknown-{}", std::process::id()));
        let side = |p: &std::path::Path| crate::metadata::xmp::sidecar(p);
        let unturned = BRIDGE_XMP.replace("Orientation=\"6\"", "Orientation=\"1\"");
        // The answer lost with the new version still beside the name, and the rename by copy.
        let lost_answer = |p: &std::path::Path| REPLACE_FAILS.set(Some((p.to_owned(), libc::EIO)));
        let copied = |p: &std::path::Path| RENAME_COPIES_TO.set(Some(p.to_owned()));
        for (fails, is_copied) in [
            (&lost_answer as &dyn Fn(&std::path::Path), false),
            (&copied, true),
        ] {
            std::fs::create_dir_all(&dir).unwrap();
            let dir = std::fs::canonicalize(&dir).unwrap();
            let (a, b, jpeg) = (dir.join("a.png"), dir.join("b.png"), dir.join("c.jpg"));
            image::RgbImage::new(8, 8).save(&a).unwrap();
            image::RgbImage::new(4, 4).save(&b).unwrap();
            image::RgbImage::new(8, 4).save(&jpeg).unwrap();
            std::fs::write(side(&b), "b's").unwrap();
            std::fs::write(side(&jpeg), &unturned).unwrap();
            // A first turn gives the JPEG its orientation, so the second keeps its size.
            crate::metadata::exif::write_orientation(&jpeg, 1, false, true).unwrap();
            let (image, once_turned) = (
                std::fs::read(&jpeg).unwrap(),
                std::fs::read_to_string(side(&jpeg)).unwrap(),
            );
            fails(&b);
            let saved = super::save_as(&a, &copy_as(None, false), &b, fingerprint(&b));
            fails(&jpeg);
            let turned = crate::metadata::exif::write_orientation(&jpeg, 1, false, true);
            REPLACE_FAILS.set(None);
            RENAME_COPIES_TO.set(None);
            let size = image::image_dimensions(&b).unwrap();
            assert_eq!(size, if is_copied { (8, 8) } else { (4, 4) });
            let told = saved.unwrap_err();
            assert!(
                told.contains("the sidecar of the file there was left at"),
                "{told}"
            );
            assert!(!side(&b).exists());
            let turned = turned.unwrap_err().to_string();
            assert!(
                turned.contains("already says what the new image does"),
                "{turned}"
            );
            assert_ne!(std::fs::read_to_string(side(&jpeg)).unwrap(), once_turned);
            assert_eq!(std::fs::read(&jpeg).unwrap().len(), image.len());
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    /// Save As over a file whose sidecar it set aside, when it is not known whether the copy
    /// took the name, leaves a delete's log by which the next start gives the sidecar back to
    /// the file, still there as it was. A kill between the set-aside and the image's rename
    /// leaves the same log. Before, nothing was written down, and the sidecar stayed under its
    /// hidden name for good.
    #[test]
    fn the_next_start_gives_back_a_sidecar_save_as_left_aside() {
        use crate::files::file_io::{REPLACE_FAILS, fingerprint};
        let dir = std::env::temp_dir().join(format!("glimt-save-aside-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = std::fs::canonicalize(&dir).unwrap();
        let (a, b, logs) = (dir.join("a.png"), dir.join("b.png"), dir.join("deletes"));
        image::RgbImage::new(8, 8).save(&a).unwrap();
        image::RgbImage::new(4, 4).save(&b).unwrap();
        let side = crate::metadata::xmp::sidecar(&b);
        std::fs::write(&side, "b's").unwrap();
        super::ASIDE_LOG_DIR.set(Some(logs.clone()));
        REPLACE_FAILS.set(Some((b.clone(), libc::EIO)));
        let saved = super::save_as(&a, &copy_as(None, false), &b, fingerprint(&b));
        REPLACE_FAILS.set(None);
        super::ASIDE_LOG_DIR.set(None);
        assert!(saved.is_err());
        assert!(!side.exists());
        let found = crate::files::journal::delete_jobs_cut_short(&logs);
        assert_eq!(found.len(), 1);
        for (log, gone) in found {
            assert!(gone.is_empty());
            log.remove_once_forgotten();
        }
        assert_eq!(std::fs::read_to_string(&side).unwrap(), "b's");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Save As over a file, when it is not known whether the copy took the name, says that the
    /// marks and stars of the file there were left at the name, with a sidecar set aside and
    /// without one. Before, it spoke only of the sidecar, and without one it told nothing.
    #[test]
    fn a_save_as_of_unknown_result_tells_where_the_marks_stay() {
        use crate::files::file_io::{REPLACE_FAILS, fingerprint};
        let dir = std::env::temp_dir().join(format!("glimt-save-marks-{}", std::process::id()));
        for has_sidecar in [true, false] {
            std::fs::create_dir_all(&dir).unwrap();
            let (a, b) = (dir.join("a.png"), dir.join("b.png"));
            image::RgbImage::new(8, 8).save(&a).unwrap();
            image::RgbImage::new(4, 4).save(&b).unwrap();
            if has_sidecar {
                std::fs::write(crate::metadata::xmp::sidecar(&b), "b's").unwrap();
            }
            REPLACE_FAILS.set(Some((b.clone(), libc::EIO)));
            let saved = super::save_as(&a, &copy_as(None, false), &b, fingerprint(&b));
            REPLACE_FAILS.set(None);
            let told = saved.unwrap_err();
            assert!(told.contains("marks and stars"), "{has_sidecar}: {told}");
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    /// Save As to a name where only a sidecar is, left without its image, is refused with that
    /// sidecar's path and what to do about it, and a look at it that fails says so. Before,
    /// both said only "…/b.png.xmp: entity already exists" or the look's error.
    #[test]
    fn a_save_as_refused_for_a_leftover_sidecar_says_why() {
        let dir = std::env::temp_dir().join(format!("glimt-save-as-left-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        image::RgbImage::new(8, 8).save(&a).unwrap();
        let leftover = crate::metadata::xmp::sidecar(&b);
        std::fs::write(&leftover, "left").unwrap();
        let refused = super::save_as(&a, &copy_as(None, true), &b, None).unwrap_err();
        assert!(
            refused.contains(&format!("{} is a sidecar", leftover.display())),
            "{refused}"
        );
        assert!(refused.contains("move or delete it"), "{refused}");
        assert_eq!(std::fs::read_to_string(&leftover).unwrap(), "left");
        assert!(!b.exists());
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.fails(&leftover, libc::EIO);
        let refused = super::save_as(&a, &copy_as(None, true), &b, None).unwrap_err();
        drop(share);
        assert!(refused.contains("could not look at"), "{refused}");
        assert!(!b.exists());
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            2,
            "a file was left"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A copy whose sidecar cannot be made after the copy took its name (here a look at the
    /// sidecar's name fails, as on a share that dropped for a moment) is saved all the same, and
    /// told as saved without its sidecar. Before, it was told as not saved, so the folder was not
    /// read again and the copy did not get the original's marks.
    #[test]
    fn a_copy_saved_without_its_sidecar_is_told_as_saved() {
        use crate::files::file_io::fingerprint;
        let dir = std::env::temp_dir().join(format!("glimt-copy-no-side-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        image::RgbImage::new(8, 8).save(&a).unwrap();
        image::RgbImage::new(4, 4).save(&b).unwrap();
        let side = crate::metadata::xmp::sidecar(&b);
        std::fs::write(crate::metadata::xmp::sidecar(&a), "a's").unwrap();
        // The looks fail once the copy has taken its name, so its sidecar cannot be made.
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.fails_after_step(&b, &[&side], libc::EIO);
        let saved = super::save_as(&a, &copy_as(None, false), &b, fingerprint(&b));
        drop(share);
        let (to, sidecar_failed) = saved.unwrap();
        assert_eq!(image::image_dimensions(&to).unwrap(), (8, 8));
        assert!(sidecar_failed.is_some());
        let told = super::told_saved(&to, sidecar_failed);
        assert!(matches!(
            told,
            crate::support::threads::Told::FailedWrite(_)
        ));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A copy whose own name fits but whose sidecar's name is too long (ENAMETOOLONG) is
    /// refused before it takes its name when it would have a sidecar, and saved without one
    /// when stripped. A photo whose own sidecar's name is too long has none, and its copy is
    /// saved. Before, the crop was told as failed while it was saved without its sidecar, a new
    /// copy on each try, and a copy of such a photo was refused.
    #[test]
    fn a_copy_near_the_name_length_limit_is_whole_or_not_made() {
        let dir = std::env::temp_dir().join(format!("glimt-copy-long-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // The photo's name is 245 bytes, its crop's 253, and the crop's sidecar's 257.
        let photo = dir.join(format!("{}.png", "a".repeat(241)));
        image::RgbImage::new(8, 8).save(&photo).unwrap();
        std::fs::write(crate::metadata::xmp::sidecar(&photo), "a's").unwrap();
        let part = |strip| super::CopyAs {
            crop: Some([0, 0, 4, 4]),
            ..copy_as(None, strip)
        };
        assert!(super::save_cropped(&photo, &part(false), &Default::default()).is_err());
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            2,
            "a copy was left"
        );
        let (crop, sidecar_failed) =
            super::save_cropped(&photo, &part(true), &Default::default()).unwrap();
        assert_eq!(crop, dir.join(format!("{}-cropped.png", "a".repeat(241))));
        assert_eq!(sidecar_failed, None);
        // The photo's name is 253 bytes, and its sidecar's 257.
        let long = dir.join(format!("{}.png", "b".repeat(249)));
        image::RgbImage::new(8, 8).save(&long).unwrap();
        let to = dir.join("c.png");
        let saved = super::save_as(&long, &copy_as(None, false), &to, None).unwrap();
        assert_eq!(saved, (to, None));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 5);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Save As without metadata replaces a file whose sidecar's name would be too long, as such
    /// a file has no sidecar to set aside. Before, the look before setting the sidecar aside
    /// lost its error number, ENAMETOOLONG was no longer known, and the save was refused.
    #[test]
    fn save_as_replaces_a_file_whose_sidecar_name_is_too_long() {
        use crate::files::file_io::fingerprint;
        let dir = std::env::temp_dir().join(format!("glimt-save-as-long-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let photo = dir.join("a.png");
        image::RgbImage::new(8, 8).save(&photo).unwrap();
        // The replaced file's name is 253 bytes, and its sidecar's 257.
        let long = dir.join(format!("{}.png", "b".repeat(249)));
        image::RgbImage::new(4, 4).save(&long).unwrap();
        let saved = super::save_as(&photo, &copy_as(None, true), &long, fingerprint(&long));
        assert_eq!(saved, Ok((long.clone(), None)));
        assert_eq!(image::image_dimensions(&long).unwrap(), (8, 8));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Swaps the pairs of names of `SWAPPED_AFTER_LOOK` when it names `path` as the name looked
    /// at, once.
    pub(super) fn swap_after_look(path: &std::path::Path) {
        let swap = {
            let mut all =
                crate::support::threads::lock_even_if_poisoned(&super::SWAPPED_AFTER_LOOK);
            all.iter()
                .position(|s| s.0 == path)
                .map(|at| all.remove(at))
        };
        for (a, b) in swap.map(|s| s.1).unwrap_or_default() {
            let aside = a.with_extension("swapping");
            for (from, to) in [(&a, &aside), (&b, &a), (&aside, &b)] {
                std::fs::rename(from, to).unwrap();
            }
        }
    }

    /// The copy of the whole image in `format` (`None` for the original's), with its metadata
    /// unless `strip`.
    fn copy_as(format: Option<super::Format>, strip: bool) -> super::CopyAs {
        super::CopyAs {
            read: None,
            page: 0,
            rotate: true,
            turns: 0,
            mirrored: false,
            crop: None,
            long_side: None,
            format,
            jpeg_quality: 90,
            webp_quality: 90,
            strip,
        }
    }

    /// A JPEG, PNG or WebP whose end is not there yet, as one still being copied in, is not
    /// turned, and it is left byte for byte. Before, a JPEG was turned from the part copied so
    /// far, and the copier then wrote the rest into the file taken away, so the photo was left
    /// cut off at its name. The PNG and WebP decoders refuse such a file too, and the end is
    /// checked for them all the same.
    #[test]
    fn a_file_cut_short_is_not_turned() {
        let dir = std::env::temp_dir().join(format!("glimt-turn-cut-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let whole = |name: &str, format| {
            let mut bytes = Vec::new();
            let img = image::RgbImage::from_fn(64, 32, |x, y| image::Rgb([x as u8, y as u8, 7]));
            img.write_to(&mut std::io::Cursor::new(&mut bytes), format)
                .unwrap();
            (dir.join(name), bytes)
        };
        let (jpeg, jpeg_bytes) = whole("a.jpg", image::ImageFormat::Jpeg);
        let (png, png_bytes) = whole("b.png", image::ImageFormat::Png);
        let (webp, webp_bytes) = whole("c.webp", image::ImageFormat::WebP);
        // The JPEG without its end marker, the PNG without its IEND chunk, and the WebP
        // without its last byte.
        let cut = [
            (&jpeg, &jpeg_bytes[..jpeg_bytes.len() - 2]),
            (&png, &png_bytes[..png_bytes.len() - 12]),
            (&webp, &webp_bytes[..webp_bytes.len() - 1]),
        ];
        for (file, bytes) in cut {
            std::fs::write(file, bytes).unwrap();
        }
        assert!(crate::metadata::exif::write_orientation(&jpeg, 1, false, true).is_err());
        assert!(super::save_rotated(&png, false, 1, false, 90).is_err());
        assert!(super::save_rotated(&webp, false, 1, false, 90).is_err());
        for (file, bytes) in cut {
            assert_eq!(std::fs::read(file).unwrap(), bytes, "{}", file.display());
        }
        // Whole, each is turned.
        for (file, bytes) in [
            (&jpeg, &jpeg_bytes),
            (&png, &png_bytes),
            (&webp, &webp_bytes),
        ] {
            assert!(!super::looks_cut_short(bytes, true), "{}", file.display());
        }
        std::fs::write(&jpeg, &jpeg_bytes).unwrap();
        crate::metadata::exif::write_orientation(&jpeg, 1, false, true).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A JPEG whose image data is not reached is called incomplete or damaged, not still being
    /// copied, as a wrong segment length before it looks the same. One cut in its image data is
    /// still being copied.
    #[test]
    fn a_jpeg_without_image_data_is_called_damaged() {
        let mut jpeg = Vec::new();
        image::RgbImage::new(16, 8)
            .write_to(
                &mut std::io::Cursor::new(&mut jpeg),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        // SOI and the whole JFIF segment, and nothing after.
        let damaged = super::why_cut_short(&jpeg[..20], true).unwrap();
        assert_eq!(
            damaged,
            crate::support::lang::tr("the file looks incomplete or damaged").to_string()
        );
        let copied = super::why_cut_short(&jpeg[..jpeg.len() - 2], true).unwrap();
        assert!(copied.contains("still being copied"), "{copied}");
        assert_eq!(super::why_cut_short(&jpeg, true), None);
    }

    /// A camera's MPF JPEG or a phone's motion photo whose copy paused after the main image is
    /// not turned, and it is left byte for byte. Before, the main image's end marker passed it,
    /// and the second image or the video was cut off.
    #[test]
    fn a_jpeg_cut_after_its_main_image_is_not_turned() {
        use crate::images::shared_copy::{jpeg_segment, mpf_segment};
        let mut main = Vec::new();
        image::RgbImage::from_fn(16, 8, |x, y| image::Rgb([x as u8, y as u8, 7]))
            .write_to(
                &mut std::io::Cursor::new(&mut main),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        let second = main.clone();
        // The MPF segment goes after SOI, so its TIFF header is at 10 and the main image is
        // 90 bytes longer.
        let main_size = (main.len() + 90) as u32;
        let mpf = mpf_segment(
            [0x030000, 0],
            main_size,
            second.len() as u32,
            main_size - 10,
        );
        let mpf_file = [&main[..2], &mpf, &main[2..], &second].concat();
        let video = [&b"\0\0\0\x18ftypmp42"[..], &[7; 200]].concat();
        let with_trailer = |xmp: String, trailer: &[u8]| {
            let body = [&b"http://ns.adobe.com/xap/1.0/\0"[..], xmp.as_bytes()].concat();
            [&main[..2], &jpeg_segment(0xe1, &body), &main[2..], trailer].concat()
        };
        let with_packet = |xmp: String| with_trailer(xmp, &video);
        // Google's namespaces with the prefixes that Google writes.
        let with_xmp = |descriptions: String| {
            with_packet(format!(
                "<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF \
                 xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#' \
                 xmlns:GCamera='http://ns.google.com/photos/1.0/camera/' \
                 xmlns:Container='http://ns.google.com/photos/1.0/container/' \
                 xmlns:Item='http://ns.google.com/photos/1.0/container/item/' \
                 xmlns:xmpMM='http://ns.adobe.com/xap/1.0/mm/'>{descriptions}</rdf:RDF>\
                 </x:xmpmeta>"
            ))
        };
        let micro_video = with_xmp(format!(
            "<rdf:Description GCamera:MicroVideoOffset=\"{}\"/>",
            video.len()
        ));
        let directory = |length: usize| {
            format!(
                "<Container:Directory><rdf:Seq><rdf:li><Container:Item \
                 Item:Semantic=\"Primary\"/></rdf:li><rdf:li><Container:Item \
                 Item:Semantic=\"MotionPhoto\" Item:Length=\"{length}\"/></rdf:li></rdf:Seq>\
                 </Container:Directory>"
            )
        };
        let container = with_xmp(format!(
            "<rdf:Description>{}</rdf:Description>",
            directory(video.len())
        ));
        // ExifTool writes each item's fields as elements when it rewrites the XMP, as when it
        // geotags a photo. These are a Pixel's and a Samsung's motion photo as ExifTool before
        // 12.87 leaves them. Before, their lengths were read as 0, and a copy cut in the video
        // was turned.
        let pixel = with_xmp(format!(
            "<rdf:Description rdf:about=''>\n <GCamera:MotionPhoto>1</GCamera:MotionPhoto>\n \
             <Container:Directory>\n  <rdf:Seq>\n   <rdf:li rdf:parseType='Resource'>\n    \
             <Container:Item rdf:parseType='Resource'>\n     \
             <Item:Mime>image/jpeg</Item:Mime>\n     <Item:Semantic>Primary</Item:Semantic>\n    \
             </Container:Item>\n   </rdf:li>\n   <rdf:li rdf:parseType='Resource'>\n    \
             <Container:Item rdf:parseType='Resource'>\n     \
             <Item:Length>{}</Item:Length>\n     <Item:Mime>video/mp4</Item:Mime>\n     \
             <!-- <Item:Length>0</Item:Length> -->\n     \
             <Item:Padding>0</Item:Padding>\n     \
             <Item:Semantic>MotionPhoto</Item:Semantic>\n    </Container:Item>\n   \
             </rdf:li>\n  </rdf:Seq>\n </Container:Directory>\n</rdf:Description>",
            video.len()
        ));
        let samsung = with_xmp(format!(
            "<rdf:Description rdf:about=''>\n <Container:Directory>\n  <rdf:Seq>\n   \
             <rdf:li rdf:parseType='Resource'>\n    \
             <Container:Item rdf:parseType='Resource'>\n     \
             <Item:Mime>image/jpeg</Item:Mime>\n     <Item:Padding>0</Item:Padding>\n     \
             <Item:Semantic>Primary</Item:Semantic>\n    </Container:Item>\n   </rdf:li>\n   \
             <rdf:li rdf:parseType='Resource'>\n    \
             <Container:Item rdf:parseType='Resource'>\n     \
             <Item:Length>{}</Item:Length>\n     <Item:Mime>video/mp4</Item:Mime>\n     \
             <Item:Padding>0</Item:Padding>\n     <Item:Semantic>MotionPhoto</Item:Semantic>\n    \
             </Container:Item>\n   </rdf:li>\n  </rdf:Seq>\n </Container:Directory>\n\
             <GCamera:MotionPhotoVersion>1</GCamera:MotionPhotoVersion>\n</rdf:Description>",
            video.len()
        ));
        // The fields of an item may also be in an rdf:Description of their own.
        let described = with_xmp(format!(
            "<rdf:Description><Container:Directory><rdf:Seq><rdf:li><Container:Item>\
             <rdf:Description Item:Semantic='Primary'/></Container:Item></rdf:li><rdf:li>\
             <Container:Item><rdf:Description Item:Semantic='MotionPhoto'>\
             <Item:Length>{}</Item:Length></rdf:Description></Container:Item></rdf:li>\
             </rdf:Seq></Container:Directory></rdf:Description>",
            video.len()
        ));
        // ExifTool 12.87 and later write Google's Container with the prefix GContainer. This is
        // ExifTool 13.50's packet of a Pixel's motion photo that it geotagged, with its padding
        // left out. Before, its lengths were read as 0.
        let exiftool_13 = with_packet(format!(
            "<?xpacket begin='\u{feff}' id='W5M0MpCehiHzreSzNTczkc9d'?>\n\
             <x:xmpmeta xmlns:x='adobe:ns:meta/' x:xmptk='Image::ExifTool 13.50'>\n\
             <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>\n\n \
             <rdf:Description rdf:about=''\n  \
             xmlns:GCamera='http://ns.google.com/photos/1.0/camera/'>\n  \
             <GCamera:MotionPhoto>1</GCamera:MotionPhoto>\n  \
             <GCamera:MotionPhotoPresentationTimestampUs>968866\
             </GCamera:MotionPhotoPresentationTimestampUs>\n  \
             <GCamera:MotionPhotoVersion>1</GCamera:MotionPhotoVersion>\n </rdf:Description>\n\n \
             <rdf:Description rdf:about=''\n  \
             xmlns:GContainer='http://ns.google.com/photos/1.0/container/'\n  \
             xmlns:Item='http://ns.google.com/photos/1.0/container/item/'>\n  \
             <GContainer:Directory>\n   <rdf:Seq>\n    <rdf:li rdf:parseType='Resource'>\n     \
             <GContainer:Item rdf:parseType='Resource'>\n      \
             <Item:Length>0</Item:Length>\n      <Item:Mime>image/jpeg</Item:Mime>\n      \
             <Item:Padding>0</Item:Padding>\n      <Item:Semantic>Primary</Item:Semantic>\n     \
             </GContainer:Item>\n    </rdf:li>\n    <rdf:li rdf:parseType='Resource'>\n     \
             <GContainer:Item rdf:parseType='Resource'>\n      \
             <Item:Length>{}</Item:Length>\n      <Item:Mime>video/mp4</Item:Mime>\n      \
             <Item:Padding>0</Item:Padding>\n      \
             <Item:Semantic>MotionPhoto</Item:Semantic>\n     </GContainer:Item>\n    \
             </rdf:li>\n   </rdf:Seq>\n  </GContainer:Directory>\n </rdf:Description>\n\n \
             <rdf:Description rdf:about=''\n  xmlns:exif='http://ns.adobe.com/exif/1.0/'>\n  \
             <exif:GPSLatitude>59,54.0N</exif:GPSLatitude>\n  \
             <exif:GPSLongitude>10,42.0E</exif:GPSLongitude>\n </rdf:Description>\n\n \
             <rdf:Description rdf:about=''\n  \
             xmlns:hdrgm='http://ns.adobe.com/hdr-gain-map/1.0/'>\n  \
             <hdrgm:Version>1.0</hdrgm:Version>\n </rdf:Description>\n</rdf:RDF>\n\
             </x:xmpmeta>\n<?xpacket end='w'?>",
            video.len()
        ));
        // ExifTool names the fields it writes anew with the prefix GItem.
        let gitem = with_packet(format!(
            "<rdf:Description xmlns:GContainer='http://ns.google.com/photos/1.0/container/' \
             xmlns:GItem='http://ns.google.com/photos/1.0/container/item/'>\
             <GContainer:Directory><rdf:Seq><rdf:li rdf:parseType='Resource'>\
             <GContainer:Item rdf:parseType='Resource'><GItem:Semantic>Primary</GItem:Semantic>\
             </GContainer:Item></rdf:li><rdf:li rdf:parseType='Resource'>\
             <GContainer:Item rdf:parseType='Resource'><GItem:Length>{}</GItem:Length>\
             </GContainer:Item></rdf:li></rdf:Seq></GContainer:Directory></rdf:Description>",
            video.len()
        ));
        // Dynamic Depth (a Pixel's portrait photo, Android's depth photo) nests its directory
        // in Device:Container, in namespaces of its own, and appends its depth images without
        // MPF. A Pixel's portrait photo names the same depth image and its confidence map in
        // Google's Container too, and both directories start right after the main image. Before,
        // the two directories were added up, and this whole photo was taken for a cut one.
        let (depth, confidence) = (100, video.len() - 100);
        let items = |container: &str, item: &str| {
            format!(
                "<{container}:Directory><rdf:Seq><rdf:li rdf:parseType='Resource'>\
                 <{container}:Item {item}:Semantic='Primary' {item}:Mime='image/jpeg'/></rdf:li>\
                 <rdf:li rdf:parseType='Resource'><{container}:Item {item}:Semantic='Depth' \
                 {item}:Mime='image/jpeg' {item}:Length='{depth}' {item}:Padding='0'/></rdf:li>\
                 <rdf:li rdf:parseType='Resource'><{container}:Item {item}:Semantic='Confidence' \
                 {item}:Mime='image/jpeg' {item}:Length='{confidence}'/></rdf:li></rdf:Seq>\
                 </{container}:Directory>"
            )
        };
        let depth_photo = with_packet(format!(
            "<rdf:Description xmlns:GContainer='http://ns.google.com/photos/1.0/container/' \
             xmlns:GItem='http://ns.google.com/photos/1.0/container/item/'>{}</rdf:Description>\
             <rdf:Description xmlns:Device='http://ns.google.com/photos/dd/1.0/device/'>\
             <Device:Container rdf:parseType='Resource' \
             xmlns:Container='http://ns.google.com/photos/dd/1.0/container/' \
             xmlns:Item='http://ns.google.com/photos/dd/1.0/item/'>{}</Device:Container>\
             </rdf:Description>",
            items("GContainer", "GItem"),
            items("Container", "Item")
        ));
        // The first item's Padding lies between the main image and the next item. Before, it
        // was not counted, and a copy cut in that many last bytes was turned.
        let padded = with_trailer(
            format!(
                "<rdf:Description xmlns:Container='http://ns.google.com/photos/1.0/container/' \
                 xmlns:Item='http://ns.google.com/photos/1.0/container/item/'>\
                 <Container:Directory><rdf:Seq><rdf:li rdf:parseType='Resource'><Container:Item \
                 Item:Semantic='Primary' Item:Mime='image/jpeg' Item:Padding='60'/></rdf:li>\
                 <rdf:li rdf:parseType='Resource'><Container:Item Item:Semantic='MotionPhoto' \
                 Item:Mime='video/mp4' Item:Length='{}'/></rdf:li></rdf:Seq>\
                 </Container:Directory></rdf:Description>",
                video.len()
            ),
            &[&[0; 60][..], &video].concat(),
        );
        // RDF/XML may write the directory and its items in default namespaces, without
        // prefixes. Before, such names were in no namespace, and a cut copy was turned.
        let default_namespace = with_packet(format!(
            "<rdf:Description><Directory \
             xmlns='http://ns.google.com/photos/1.0/container/'><rdf:Seq>\
             <rdf:li rdf:parseType='Resource'><Item rdf:parseType='Resource'><Semantic \
             xmlns='http://ns.google.com/photos/1.0/container/item/'>Primary</Semantic></Item>\
             </rdf:li><rdf:li rdf:parseType='Resource'><Item rdf:parseType='Resource'><Length \
             xmlns='http://ns.google.com/photos/1.0/container/item/'>{}</Length></Item>\
             </rdf:li></rdf:Seq></Directory></rdf:Description>",
            video.len()
        ));
        // Google's camera also writes its namespace with the prefix Camera.
        let camera = with_packet(format!(
            "<rdf:Description xmlns:Camera='http://ns.google.com/photos/1.0/camera/' \
             Camera:MicroVideoOffset=\"{}\"/>",
            video.len()
        ));
        let forms = [
            &mpf_file,
            &micro_video,
            &container,
            &pixel,
            &samsung,
            &described,
            &exiftool_13,
            &gitem,
            &depth_photo,
            &padded,
            &default_namespace,
            &camera,
        ];
        for whole in forms {
            assert!(!super::looks_cut_short(whole, true));
            assert!(super::looks_cut_short(&whole[..whole.len() - 10], true));
        }
        // The lengths of another document inside a property, here a placed image's in
        // xmpMM:Pantry, are not the photo's. Before, they were read as its own, and the photo
        // was taken for one still being copied.
        let pantry = with_xmp(format!(
            "<rdf:Description><xmpMM:Pantry><rdf:Bag><rdf:li><rdf:Description \
             GCamera:MicroVideoOffset=\"99999\">{}</rdf:Description></rdf:li></rdf:Bag>\
             </xmpMM:Pantry></rdf:Description>",
            directory(99999)
        ));
        assert!(!super::looks_cut_short(&pantry, true));
        // The names are read by their namespaces, so the prefixes bound to another one are no
        // directory and no offset.
        let other = with_packet(format!(
            "<rdf:Description xmlns:Container='urn:other' xmlns:Item='urn:other' \
             xmlns:GCamera='urn:other' GCamera:MicroVideoOffset=\"99999\">{}</rdf:Description>",
            directory(99999)
        ));
        assert!(!super::looks_cut_short(&other, true));
        let dir = std::env::temp_dir().join(format!("glimt-turn-mpf-cut-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.jpg");
        let cut = &mpf_file[..mpf_file.len() - 10];
        std::fs::write(&file, cut).unwrap();
        assert!(crate::metadata::exif::write_orientation(&file, 1, false, true).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), cut);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A depth photo whose Dynamic Depth directory is in its extended XMP, where Android's writer
    /// always puts it, is not turned while its depth images are cut. Before, only the main packet
    /// was read, and such a photo counted as whole however short it was. A whole photo whose
    /// extended XMP lacks a part is turned, as no copy still coming in lacks one.
    #[test]
    fn a_depth_photo_with_its_directory_in_the_extended_xmp_is_read() {
        use crate::images::shared_copy::jpeg_segment;
        let mut main = Vec::new();
        image::RgbImage::new(16, 8)
            .write_to(
                &mut std::io::Cursor::new(&mut main),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        let (depth, confidence) = ([&main[..], &[7; 300]].concat(), main.clone());
        let guid = "1D6C4D1E0A4F4E2B9C3D5E6F7A8B9C0D";
        // The main packet as Android's writer leaves it: what fits, and the GUID.
        let main_packet = format!(
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"Adobe XMP Core 5.1.2\">\n \
             <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  \
             <rdf:Description rdf:about=\"\"\n    \
             xmlns:xmpNote=\"http://ns.adobe.com/xmp/note/\"\n   \
             xmpNote:HasExtendedXMP=\"{guid}\"/>\n </rdf:RDF>\n</x:xmpmeta>\n"
        );
        let item = |semantic: &str, length: usize| {
            format!(
                "      <rdf:li rdf:parseType=\"Resource\">\n       <Container:Item\n        \
                 Item:Mime=\"image/jpeg\"\n        Item:Length=\"{length}\"\n        \
                 Item:DataURI=\"{semantic}\"/>\n      </rdf:li>\n"
            )
        };
        let extended = format!(
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"Adobe XMP Core 5.1.2\">\n \
             <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  \
             <rdf:Description rdf:about=\"\"\n    \
             xmlns:Device=\"http://ns.google.com/photos/dd/1.0/device/\"\n    \
             xmlns:Container=\"http://ns.google.com/photos/dd/1.0/container/\"\n    \
             xmlns:Item=\"http://ns.google.com/photos/dd/1.0/item/\"\n    \
             xmlns:Camera=\"http://ns.google.com/photos/dd/1.0/camera/\"\n    \
             xmlns:DepthMap=\"http://ns.google.com/photos/dd/1.0/depthmap/\">\n   \
             <Device:Cameras>\n    <rdf:Seq>\n     <rdf:li rdf:parseType=\"Resource\">\n      \
             <Device:Camera rdf:parseType=\"Resource\">\n       <Camera:DepthMap\n        \
             DepthMap:Format=\"RangeInverse\"\n        DepthMap:Near=\"0.3\"\n        \
             DepthMap:Far=\"4.2\"\n        DepthMap:ItemSemantic=\"Depth\"\n        \
             DepthMap:DepthURI=\"android/depthmap\"\n        \
             DepthMap:ConfidenceURI=\"android/confidencemap\"/>\n      </Device:Camera>\n     \
             </rdf:li>\n    </rdf:Seq>\n   </Device:Cameras>\n   <Device:Container>\n    \
             <Container:Directory>\n     <rdf:Seq>\n{}{}{}     </rdf:Seq>\n    \
             </Container:Directory>\n   </Device:Container>\n  </rdf:Description>\n \
             </rdf:RDF>\n</x:xmpmeta>\n",
            item("primary_image", 0),
            item("android/depthmap", depth.len()),
            item("android/confidencemap", confidence.len()),
        );
        let part = |offset: usize, bytes: &[u8]| {
            let whole = (extended.len() as u32).to_be_bytes();
            let head = [
                crate::metadata::exif::EXTENDED_XMP,
                guid.as_bytes(),
                &whole[..],
            ]
            .concat();
            let body = [&head[..], &(offset as u32).to_be_bytes(), bytes].concat();
            jpeg_segment(0xe1, &body)
        };
        let file = |parts: &[Vec<u8>]| {
            let xap = [
                &b"http://ns.adobe.com/xap/1.0/\0"[..],
                main_packet.as_bytes(),
            ]
            .concat();
            let head = [&main[..2], &jpeg_segment(0xe1, &xap), &parts.concat()].concat();
            [&head[..], &main[2..], &depth, &confidence].concat()
        };
        let (first, second) = extended.as_bytes().split_at(extended.len() / 2);
        // The parts may come in any order.
        let whole = file(&[part(first.len(), second), part(0, first)]);
        assert!(!super::looks_cut_short(&whole, true));
        assert!(super::looks_cut_short(&whole[..whole.len() - 10], true));
        assert!(super::looks_cut_short(
            &whole[..whole.len() - confidence.len()],
            true
        ));
        // A whole file whose extended XMP lacks a part, as a tool may leave it, is read by its
        // main packet alone, which names no directory. Its image data comes after every part,
        // so a copy still coming in never lacks one.
        assert!(!super::looks_cut_short(&file(&[part(0, first)]), true));
        assert!(!super::looks_cut_short(
            &file(&[part(first.len(), second)]),
            true
        ));
    }

    /// A crafted extended XMP as long as `MAX_EXTENDED_XMP`, of Descriptions that each declare a
    /// prefix and have a property that the check of what follows the image looks up, is read in
    /// a fraction of a second. One a byte longer is not read: the main packet is read alone.
    /// Before, each name was compared with every declaration, about 10^11 comparisons for this
    /// packet, which took nine minutes, and a packet as long as the file was read.
    #[test]
    fn a_crafted_extended_xmp_is_read_in_bounded_time() {
        use crate::images::shared_copy::jpeg_segment;
        use crate::metadata::exif::{EXTENDED_XMP, MAX_EXTENDED_XMP};
        let mut jpeg = Vec::new();
        image::RgbImage::new(4, 2)
            .write_to(
                &mut std::io::Cursor::new(&mut jpeg),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        let guid = "1D6C4D1E0A4F4E2B9C3D5E6F7A8B9C0D";
        let main = format!(
            "<rdf:Description xmlns:xmpNote='http://ns.adobe.com/xmp/note/' \
             xmpNote:HasExtendedXMP='{guid}'/>"
        );
        let xap = [&b"http://ns.adobe.com/xap/1.0/\0"[..], main.as_bytes()].concat();
        // The file with `extended` in parts after the main packet, and a byte after its end.
        let with_extended = |extended: &str| {
            let length = (extended.len() as u32).to_be_bytes();
            let head = [EXTENDED_XMP, guid.as_bytes(), &length].concat();
            let mut file = [&jpeg[..2], &jpeg_segment(0xe1, &xap)].concat();
            for (n, part) in extended.as_bytes().chunks(65000).enumerate() {
                let offset = ((n * 65000) as u32).to_be_bytes();
                file.extend(jpeg_segment(0xe1, &[&head[..], &offset, part].concat()));
            }
            [&file[..], &jpeg[2..], &[7]].concat()
        };
        let one = "<rdf:Description xmlns:a=\"u\" a:MicroVideoOffset=\"1\"/>";
        let crafted = with_extended(&one.repeat(MAX_EXTENDED_XMP / one.len()));
        let started = std::time::Instant::now();
        assert!(!super::looks_cut_short(&crafted, true));
        let took = started.elapsed();
        assert!(took < std::time::Duration::from_secs(10), "{took:?}");
        drop(crafted);
        // A directory that names more than follows the image counts up to the cap, not past it.
        let directory = "<rdf:Description \
            xmlns:C='http://ns.google.com/photos/1.0/container/' \
            xmlns:I='http://ns.google.com/photos/1.0/container/item/'><C:Directory><rdf:Seq>\
            <rdf:li><C:Item I:Padding='99999'/></rdf:li></rdf:Seq></C:Directory>\
            </rdf:Description>";
        let padded = |length: usize| directory.to_owned() + &" ".repeat(length - directory.len());
        let at_cap = with_extended(&padded(MAX_EXTENDED_XMP));
        assert!(super::looks_cut_short(&at_cap, true));
        drop(at_cap);
        assert!(!super::looks_cut_short(
            &with_extended(&padded(MAX_EXTENDED_XMP + 1)),
            true
        ));
    }

    /// A JPEG whose own lengths of what follows its image are wrong, as an editor may leave
    /// them, is turned once it has not changed for a minute, and it keeps what follows its
    /// image. A `GCamera:MicroVideoOffset` of 0, which means no video, is never counted. Before,
    /// both were refused for good as if they were still being copied.
    #[test]
    fn a_jpeg_with_stale_trailer_lengths_is_turned_once_it_rests() {
        use crate::images::shared_copy::jpeg_segment;
        let mut main = Vec::new();
        image::RgbImage::new(16, 8)
            .write_to(
                &mut std::io::Cursor::new(&mut main),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        let trailer = [&b"SEFH"[..], &[7; 100]].concat();
        let with_offset = |offset: usize| {
            let xmp = format!(
                "<rdf:Description xmlns:GCamera='http://ns.google.com/photos/1.0/camera/' \
                 GCamera:MicroVideoOffset=\"{offset}\"/>"
            );
            let body = [&b"http://ns.adobe.com/xap/1.0/\0"[..], xmp.as_bytes()].concat();
            [&main[..2], &jpeg_segment(0xe1, &body), &main[2..], &trailer].concat()
        };
        assert!(!super::looks_cut_short(&with_offset(0), true));
        // An offset left by an editor that dropped the video and added its own trailer.
        let stale = with_offset(5000);
        assert!(super::looks_cut_short(&stale, true));
        assert!(!super::looks_cut_short(&stale, false));
        let now = std::time::SystemTime::now();
        let since_1970 = |t: std::time::SystemTime| {
            t.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
        };
        assert!(super::changed_lately((since_1970(now), 0)));
        let hour = std::time::Duration::from_secs(3600);
        assert!(!super::changed_lately((since_1970(now - hour), 0)));
        let dir = std::env::temp_dir().join(format!("glimt-turn-stale-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.jpg");
        std::fs::write(&file, &stale).unwrap();
        // Just written, it may still be coming in.
        assert!(crate::metadata::exif::write_orientation(&file, 1, false, true).is_err());
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(now - hour)
            .unwrap();
        crate::metadata::exif::write_orientation(&file, 1, false, true).unwrap();
        assert!(std::fs::read(&file).unwrap().ends_with(&trailer));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A copy drops Lightroom's crop and darktable's history, which were set on the old frame,
    /// and keeps the rest of the develop settings. Before, a crop of a photo cropped in Lightroom
    /// or darktable was cropped again there. The image itself keeps them when it is turned.
    #[test]
    fn a_copy_drops_other_programs_crop_and_the_image_keeps_it() {
        let xmp = b"<rdf:Description crs:Exposure2012=\"+0.50\" crs:HasCrop=\"True\" \
            crs:CropTop=\"0.1\" crs:CropLeft=\"0.2\" crs:CropBottom=\"0.9\" \
            crs:CropRight=\"0.8\" crs:CropAngle=\"0\" darktable:history_end=\"2\">\
            <darktable:masks_history><rdf:Seq/></darktable:masks_history>\
            <darktable:history><rdf:Seq><rdf:li darktable:operation=\"crop\"/></rdf:Seq>\
            </darktable:history></rdf:Description>";
        let has = |x: &[u8], what: &str| x.windows(what.len()).any(|w| w == what.as_bytes());
        let packet = crate::metadata::xmp_packet::Packet::from_bytes(xmp.to_vec());
        let copy = super::derived_xmp(&packet, super::Derived::Copy).into_bytes();
        for gone in ["crs:HasCrop", "crs:Crop", "darktable:"] {
            assert!(
                !has(&copy, gone),
                "{gone}: {}",
                String::from_utf8_lossy(&copy)
            );
        }
        assert!(has(&copy, "crs:Exposure2012=\"+0.50\""));
        // The image's own edits stay when it is turned, a JPEG by its orientation and a PNG or
        // WebP by its pixels. A turned PNG lost the whole darktable history of its sidecar.
        for how in [super::Derived::Oriented(6), super::Derived::Turned] {
            let turned = super::derived_xmp(&packet, how).into_bytes();
            assert!(has(&turned, "crs:CropTop") && has(&turned, "darktable:operation=\"crop\""));
        }
    }

    /// XMP packets broken in thousands of ways are made a derived file's without a panic or a
    /// loop.
    #[test]
    fn survives_broken_xmp_derived() {
        for bytes in crate::support::test_support::broken(BRIDGE_XMP.as_bytes()) {
            super::derived_xmp(
                &crate::metadata::xmp_packet::Packet::from_bytes(bytes),
                super::Derived::Copy,
            );
        }
    }

    /// A copy gets the sidecar of what it was made from, or none. It never gets the one of a
    /// file it replaced (b's keywords showed on a copy saved over b.png, also on one saved
    /// without metadata), nor one left at its name. A copy of a TIFF has the page shown, not the
    /// first.
    #[test]
    fn a_copy_has_its_own_sidecar_and_page() {
        use tiff::encoder::{TiffEncoder, colortype};
        let dir = std::env::temp_dir().join(format!("glimt-copy-own-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        image::RgbImage::from_pixel(8, 8, image::Rgb([255, 0, 0]))
            .save(&a)
            .unwrap();
        image::RgbImage::from_pixel(4, 4, image::Rgb([0, 0, 255]))
            .save(&b)
            .unwrap();
        let side = |p: &std::path::Path| crate::metadata::xmp::sidecar(p);
        let text = |p: &std::path::Path| std::fs::read_to_string(side(p)).ok();
        std::fs::write(side(&a), "a's").unwrap();
        let how = |page, strip| super::CopyAs {
            read: None,
            page,
            rotate: true,
            turns: 0,
            mirrored: false,
            crop: None,
            long_side: None,
            format: None,
            jpeg_quality: 90,
            webp_quality: 90,
            strip,
        };
        std::fs::write(side(&b), "b's").unwrap();
        super::save_as(
            &a,
            &how(0, false),
            &b,
            crate::files::file_io::fingerprint(&b),
        )
        .unwrap();
        assert_eq!(text(&b).as_deref(), Some("a's"));
        std::fs::write(side(&b), "b's").unwrap();
        super::save_as(
            &a,
            &how(0, true),
            &b,
            crate::files::file_io::fingerprint(&b),
        )
        .unwrap();
        assert_eq!(text(&b), None);
        // A folder at the sidecar's name leaves b as it was.
        std::fs::create_dir(side(&b)).unwrap();
        let before = std::fs::read(&b).unwrap();
        assert!(
            super::save_as(
                &a,
                &how(0, false),
                &b,
                crate::files::file_io::fingerprint(&b)
            )
            .is_err()
        );
        assert_eq!(std::fs::read(&b).unwrap(), before);
        std::fs::remove_dir(side(&b)).unwrap();
        // A sidecar left at the crop's name without its image keeps the name taken, as it may
        // be the only copy of an earlier crop's keywords. Before, the crop took the name and
        // removed that sidecar.
        let cropped = dir.join("a-cropped.png");
        std::fs::write(side(&cropped), "left").unwrap();
        let part = super::CopyAs {
            crop: Some([0, 0, 4, 4]),
            ..how(0, false)
        };
        let second = dir.join("a-cropped-2.png");
        assert_eq!(
            super::save_cropped(&a, &part, &Default::default())
                .unwrap()
                .0,
            second
        );
        assert_eq!(text(&cropped).as_deref(), Some("left"));
        assert!(!cropped.exists());
        assert_eq!(text(&second).as_deref(), Some("a's"));
        // So does a link left at the next crop's sidecar name, to a file of the user's, and the
        // file keeps what it had.
        let victim = dir.join("victim");
        std::fs::write(&victim, "keep").unwrap();
        let third = dir.join("a-cropped-3.png");
        std::os::unix::fs::symlink(&victim, side(&third)).unwrap();
        let fourth = dir.join("a-cropped-4.png");
        assert_eq!(
            super::save_cropped(&a, &part, &Default::default())
                .unwrap()
                .0,
            fourth
        );
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
        assert!(
            std::fs::symlink_metadata(side(&third))
                .unwrap()
                .is_symlink()
        );
        assert_eq!(text(&fourth).as_deref(), Some("a's"));
        // A free name that a job log cut short holds is passed over, as the marks it keeps there
        // for a photo moved away would be replaced by the crop's (R4-1).
        let held_at_start = std::collections::HashSet::from([dir.join("a-cropped-5.png")]);
        let sixth = dir.join("a-cropped-6.png");
        assert_eq!(
            super::save_cropped(&a, &part, &held_at_start).unwrap().0,
            sixth
        );
        // A copy saved over a link replaces the link, not the file it points to.
        let linked = dir.join("linked.png");
        std::os::unix::fs::symlink(&victim, &linked).unwrap();
        super::save_as(
            &a,
            &how(0, true),
            &linked,
            crate::files::file_io::fingerprint(&linked),
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
        assert!(!std::fs::symlink_metadata(&linked).unwrap().is_symlink());
        // A source sidecar that cannot be read (a folder in its place) leaves no copy behind.
        std::fs::remove_file(side(&a)).unwrap();
        std::fs::create_dir(side(&a)).unwrap();
        assert!(super::save_cropped(&a, &part, &Default::default()).is_err());
        assert!(!dir.join("a-cropped-5.png").exists());
        std::fs::remove_dir(side(&a)).unwrap();
        // Page 2 of a TIFF is blue, 6 by 2, not the red first page.
        let tif = dir.join("t.tif");
        let mut enc = TiffEncoder::new(std::fs::File::create(&tif).unwrap()).unwrap();
        enc.write_image::<colortype::RGB8>(8, 8, &[255, 0, 0].repeat(64))
            .unwrap();
        enc.write_image::<colortype::RGB8>(6, 2, &[0, 0, 255].repeat(12))
            .unwrap();
        drop(enc);
        let page = super::save_as(
            &tif,
            &how(1, false),
            &dir.join("p.png"),
            crate::files::file_io::fingerprint(&dir.join("p.png")),
        )
        .unwrap()
        .0;
        let img = image::open(&page).unwrap().into_rgb8();
        assert_eq!(
            (img.dimensions(), img.get_pixel(0, 0).0),
            ((6, 2), [0, 0, 255])
        );
        // Copy Image takes the same, page 2, turned a quarter as shown. (It copied page 1,
        // unturned.)
        let turned = super::CopyAs {
            turns: 1,
            ..how(1, false)
        };
        let shown = super::shown_image(&tif, &turned).unwrap().into_rgb8();
        assert_eq!(
            (shown.dimensions(), shown.get_pixel(0, 0).0),
            ((2, 6), [0, 0, 255])
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A set-aside of the replaced file's sidecar that answers ENOENT on a share, which a share
    /// that resent a rename it did answers, names both names, also while nothing shows at the
    /// hidden name, as a share's cache may show it empty. A sidecar that is not there counts as
    /// none. Before, the hidden name's look decided, and a sidecar hidden behind a cached look
    /// counted as none and was removed with the hidden name after the save.
    #[test]
    fn a_set_aside_that_answered_not_found_on_a_share_names_both_names() {
        use crate::files::file_io::ON_A_SHARE_IN_A_TEST;
        let dir = std::env::temp_dir().join(format!("glimt-aside-enoent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (side, aside) = (dir.join("b.png.xmp"), dir.join(".aside"));
        let enoent = || {
            let e = std::io::Error::from_raw_os_error(libc::ENOENT);
            Err(crate::files::file_io::StepError::in_a_test(
                e, &side, &aside,
            ))
        };
        let none = |_: &crate::files::file_io::StepError| false;
        ON_A_SHARE_IN_A_TEST.set(Some(dir.clone()));
        let not_there = crate::files::file_io::put_aside(
            crate::files::file_io::Checked::in_a_test(&side),
            &aside,
        )
        .map(|(renamed, made)| {
            renamed.stands_alone(crate::files::file_io::StandsAlone::TakenBack);
            made
        });
        let told = super::is_set_aside(enoent(), &side, &aside, none);
        let no_sidecar = super::is_set_aside(not_there, &side, &aside, none);
        ON_A_SHARE_IN_A_TEST.set(None);
        let told = told.unwrap_err().to_string();
        assert!(told.contains(&aside.display().to_string()), "{told}");
        assert!(no_sidecar.unwrap().is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A copy whose folder's sync fails after it took its name is saved: it gets its sidecar,
    /// and the failed sync is told. Before, it was told as not saved, without its sidecar.
    #[test]
    fn a_copy_whose_folder_sync_failed_is_saved_with_its_sidecar() {
        use crate::files::file_io::{FOLDER_SYNC_FAILS_IN, take_saves_failed};
        let dir = std::env::temp_dir().join(format!("glimt-copy-unsynced-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(crate::metadata::xmp::sidecar(&a), "a's").unwrap();
        take_saves_failed();
        FOLDER_SYNC_FAILS_IN.set(Some(dir.clone()));
        let sidecar = crate::metadata::xmp::own_sidecar(&a).unwrap();
        let copy = super::MadeCopy::in_a_test(b"x".to_vec(), sidecar);
        let saved = super::save_copy_with_sidecar(&copy, &b, None);
        FOLDER_SYNC_FAILS_IN.set(None);
        assert_eq!(saved.unwrap(), None);
        assert_eq!(std::fs::read(&b).unwrap(), b"x");
        let side = std::fs::read_to_string(crate::metadata::xmp::sidecar(&b)).unwrap();
        assert_eq!(side, "a's");
        assert_eq!(take_saves_failed().len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A copy takes the sidecar of the photo whose pixels it took, also when another photo took
    /// the name and the sidecar right after the look at the photo. Risk (#198): the sidecar was
    /// read after the look, so the copy got the other photo's keywords.
    #[test]
    fn a_copy_takes_no_sidecar_of_a_file_put_at_the_name_after_its_look() {
        use crate::support::threads::lock_even_if_poisoned;
        let dir = std::env::temp_dir().join(format!("glimt-copy-swapped-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b, c) = (dir.join("a.png"), dir.join("b.png"), dir.join("c.png"));
        let side = crate::metadata::xmp::sidecar;
        for (photo, width, words) in [(&a, 4, "a's"), (&b, 5, "b's")] {
            image::RgbImage::new(width, 3).save(photo).unwrap();
            std::fs::write(side(photo), words).unwrap();
        }
        let how = super::CopyAs {
            read: crate::files::file_io::fingerprint(&a),
            ..copy_as(None, false)
        };
        let swapped = vec![(a.clone(), b.clone()), (side(&a), side(&b))];
        lock_even_if_poisoned(&super::SWAPPED_AFTER_LOOK).push((a.clone(), swapped));
        let saved = super::save_as(&a, &how, &c, None);
        let left = lock_even_if_poisoned(&super::SWAPPED_AFTER_LOOK)
            .iter()
            .any(|s| s.0 == a);
        assert!(!left, "never looked at");
        assert_eq!(saved.unwrap().0, c);
        assert_eq!(image::image_dimensions(&c).unwrap(), (4, 3));
        assert_eq!(std::fs::read_to_string(side(&c)).unwrap(), "a's");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A copy waits while the lock of its sidecar is held, as a keyword written from another
    /// window holds it. Without the wait, that keyword's sidecar could land between the old
    /// sidecar's removal and the copy's, and the copy failed after its image was written. The
    /// image itself is written beside its name meanwhile, so a slow share does not hold the lock
    /// for the whole write.
    #[test]
    fn a_copy_waits_for_its_sidecar_lock() {
        let dir = std::env::temp_dir().join(format!("glimt-copy-held-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(crate::metadata::xmp::sidecar(&a), "a's").unwrap();
        let lock = crate::metadata::xmp::lock_sidecar(&b);
        let saver = {
            let (a, b) = (a.clone(), b.clone());
            crate::support::threads::spawn_in_a_test(move || {
                let sidecar = crate::metadata::xmp::own_sidecar(&a).unwrap();
                let copy = super::MadeCopy::in_a_test(b"x".to_vec(), sidecar);
                super::save_copy_with_sidecar(&copy, &b, None)
            })
        };
        let written = || {
            (std::fs::read_dir(&dir).unwrap().flatten()).any(|e| {
                e.file_name().to_string_lossy().starts_with(".glimt-tmp-")
                    && e.metadata().is_ok_and(|m| m.len() == 1)
            })
        };
        let start = std::time::Instant::now();
        while !written() && start.elapsed() < std::time::Duration::from_secs(10) {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(written(), "the image waited for the sidecar's lock");
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!b.exists(), "saved while the sidecar was held");
        drop(lock);
        saver.join().unwrap().unwrap();
        let side = std::fs::read_to_string(crate::metadata::xmp::sidecar(&b)).unwrap();
        assert_eq!(side, "a's");
        assert_eq!(std::fs::read(&b).unwrap(), b"x");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// When "a.png" and "a.webp" are saved turned at the same time, each keeps its own pixels
    /// and format.
    #[test]
    fn saves_same_names_at_once() {
        let dir = std::env::temp_dir().join(format!("glimt-same-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (png, webp) = (dir.join("a.png"), dir.join("a.webp"));
        assert_ne!(
            crate::files::file_io::tmp_path(&png),
            crate::files::file_io::tmp_path(&webp)
        );
        image::RgbImage::from_pixel(1200, 800, image::Rgb([255, 0, 0]))
            .save(&png)
            .unwrap();
        image::RgbImage::from_pixel(1200, 800, image::Rgb([0, 0, 255]))
            .save(&webp)
            .unwrap();
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|s| {
            for path in [&png, &webp] {
                let start = &start;
                s.spawn(move || {
                    start.wait();
                    super::save_rotated(path, false, 1, false, 90).unwrap();
                });
            }
        });
        let pixel = |p: &std::path::Path| {
            let img = image::open(p).unwrap().into_rgb8();
            (img.dimensions(), *img.get_pixel(0, 0))
        };
        assert_eq!(pixel(&png), ((800, 1200), image::Rgb([255, 0, 0])));
        assert_eq!(pixel(&webp), ((800, 1200), image::Rgb([0, 0, 255])));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// On a file system that gives every file inode 0 (sshfs with `-o use_ino`), two files are
    /// still told apart, and a link to a file is still that file. Told apart by device and inode
    /// alone, Find Duplicates kept one file of the whole folder, and the tree walk one folder.
    #[test]
    fn files_without_unique_inodes_are_told_apart() {
        let dir = std::env::temp_dir().join(format!("glimt-test-key-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b, link) = (dir.join("a.jpg"), dir.join("b.jpg"), dir.join("link.jpg"));
        std::fs::write(&a, "x").unwrap();
        std::fs::write(&b, "x").unwrap();
        std::os::unix::fs::symlink("a.jpg", &link).unwrap();
        let disk_identity = |p: &std::path::Path| super::disk_identity_from_inode(p, (1, 0));
        assert_ne!(disk_identity(&a), disk_identity(&b));
        assert_eq!(disk_identity(&a), disk_identity(&link));
        assert_eq!(
            super::disk_identity_from_inode(&a, (1, 7)),
            super::disk_identity_from_inode(&b, (1, 7))
        );
        assert!(super::same_file(&a, &link).unwrap() && !super::same_file(&a, &b).unwrap());
        // Only a name that is not there answers "not the same". A look that fails otherwise
        // (here ENOTDIR) is no answer, so Save As refuses rather than write over the image.
        assert!(!super::same_file(&a, &dir.join("none.jpg")).unwrap());
        assert!(super::same_file(&a, &a.join("x.jpg")).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Two files that a file system gives the same device and inode (NFSv3 with `nohide`,
    /// overlayfs without `xino`) are still two files when their size or time differs. Before,
    /// Rename Many's repair took such a file for a second name of the one it renamed and
    /// removed it.
    #[test]
    fn files_sharing_an_inode_by_mistake_are_told_apart() {
        let (one, other) = ((3, 1_700_000_000, 5), (4, 1_700_000_000, 5));
        assert!(super::same_named((Ok((1, 7)), one), (Ok((1, 7)), one)));
        assert!(!super::same_named((Ok((1, 7)), one), (Ok((1, 7)), other)));
        assert!(!super::same_named((Ok((1, 7)), one), (Ok((1, 8)), one)));
    }

    /// Without inodes, two names that differ only in case are one file where the folder lists
    /// only one of them (a server that ignores case), and two where it lists both.
    #[test]
    fn names_differing_in_case_are_one_file_where_case_is_ignored() {
        let dir = std::env::temp_dir().join(format!("glimt-test-case-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (lower, upper) = (dir.join("a.jpg"), dir.join("a.JPG"));
        std::fs::write(&lower, "x").unwrap();
        let stamp = (1, 1_700_000_000, 0);
        let same = || super::same_named((Err(upper.clone()), stamp), (Err(lower.clone()), stamp));
        assert!(same());
        assert!(!super::case_folded(&lower, &dir.join("b.jpg")));
        std::fs::write(&upper, "y").unwrap();
        assert!(!same());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A move in another window that comes during a turn's sidecar step waits until the image
    /// has its new name, so the turned image and its changed sidecar move together. Before, the
    /// sidecar's lock was let go after the step: the move took the changed sidecar along, and
    /// the image, found gone, was not turned.
    #[test]
    fn a_move_during_the_sidecar_step_waits_for_the_image() {
        use crate::metadata::xmp::{lock_sidecar, sidecar, update_locked_sidecar};
        let dir = std::env::temp_dir().join(format!("glimt-test-side-move-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        std::fs::write(&a, "old").unwrap();
        std::fs::write(sidecar(&a), "old side").unwrap();
        let (go, went) = std::sync::mpsc::channel::<()>();
        let (done, moved) = std::sync::mpsc::channel();
        let mover = {
            let (a, b) = (a.clone(), b.clone());
            // Another window moves the image and then its sidecar, under the sidecar's lock, as
            // Glimt's moves do.
            crate::support::threads::spawn_in_a_test(move || {
                went.recv().unwrap();
                let _lock = lock_sidecar(&a);
                std::fs::rename(&a, &b).unwrap();
                std::fs::rename(sidecar(&a), sidecar(&b)).unwrap();
                done.send(()).unwrap();
            })
        };
        let step = |lock: &crate::metadata::xmp::SidecarLock| {
            let leave = crate::files::file_io::IfMissing::LeaveMissing;
            update_locked_sidecar(lock, &a, leave, |_| {
                Some(crate::metadata::xmp_packet::Packet::for_test("new side"))
            })?;
            go.send(()).unwrap();
            // A move that is not held back lands now, before the image is looked at again.
            let _ = moved.recv_timeout(std::time::Duration::from_millis(200));
            Ok(Box::new(|_: &_, _| Ok(())) as super::SidecarUndo)
        };
        let read = crate::files::file_io::fingerprint(&a).unwrap();
        let replaced = super::replace_with_sidecar_locked(&a, &a, read, b"new".to_vec(), step);
        mover.join().unwrap();
        assert!(replaced.is_ok(), "{replaced:?}");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(sidecar(&b)).unwrap(), "new side");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
