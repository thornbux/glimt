//! Which kind a file is, by its name alone.

use std::path::Path;

pub const EXTS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "gif", "tif", "tiff", "bmp", "ico", "qoi", "pbm", "pgm", "ppm",
    "pnm", "pam", "hdr", "lsm", "gel",
];

/// TIFF under other names: Zeiss LSM microscopy and GE Typhoon gels (square-root coded, shown as
/// stored). Only their first page: an LSM file's others are thumbnails.
pub const TIFF_LIKE: &[&str] = &["tif", "tiff", "lsm", "gel"];

/// iPhone photos, decoded by ffmpeg.
pub const HEIC_EXTS: &[&str] = if cfg!(feature = "heic") {
    &["heic", "heif", "hif"]
} else {
    &[]
};

/// Decoded by ffmpeg (dav1d).
pub const AVIF_EXTS: &[&str] = if cfg!(feature = "avif") {
    &["avif"]
} else {
    &[]
};

pub const JXL_EXTS: &[&str] = if cfg!(feature = "jxl") { &["jxl"] } else { &[] };

pub const SVG_EXTS: &[&str] = if cfg!(feature = "svg") {
    &["svg", "svgz"]
} else {
    &[]
};

/// Camera RAW files.
pub const RAW_EXTS: &[&str] = &[
    "cr2", "cr3", "crw", "nef", "nrw", "arw", "sr2", "srf", "dng", "orf", "rw2", "raf", "pef",
    "srw", "erf", "kdc", "dcr", "3fr", "fff", "iiq", "mef", "mos", "mrw", "rwl", "x3f",
    // Sony pixel shift, GoPro (DNG inside), Panasonic before RW2.
    "arq", "gpr", "raw",
];

#[cfg(feature = "video")]
pub const VIDEO_EXTS: &[&str] = &[
    "mp4", "m4v", "mkv", "webm", "avi", "mov", "mpg", "mpeg", "wmv", "flv", "3gp", "ts", "mts",
    "m2ts",
];

/// By its name: the one test, wherever Glimt treats JPEG in a way of its own.
pub fn is_jpeg(path: &Path) -> bool {
    has_ext(path, &["jpg", "jpeg"])
}

pub fn has_ext(path: &Path, exts: &[&str]) -> bool {
    // No text is made for the comparison, as a listing asks several times for each file.
    let ext = path.extension();
    ext.is_some_and(|e| exts.iter().any(|known| e.eq_ignore_ascii_case(known)))
}

/// A name starting with a dot.
pub fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| n.as_encoded_bytes().starts_with(b"."))
}

/// HEIC or AVIF. Both are HEIF files and are decoded the same way.
pub fn is_heif(path: &Path) -> bool {
    has_ext(path, HEIC_EXTS) || has_ext(path, AVIF_EXTS)
}

#[cfg(feature = "video")]
pub fn is_video(path: &Path) -> bool {
    has_ext(path, VIDEO_EXTS)
}

#[cfg(not(feature = "video"))]
pub fn is_video(_: &Path) -> bool {
    false
}
