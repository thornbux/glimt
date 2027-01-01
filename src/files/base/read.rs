//! Opening a file to read it, and reading it with a bound. `decode::read_limited`, which reads one
//! whole, counts its bytes in the decodes' budget too.

use crate::files::base::look::look_at_open;
use crate::support::format::human_size;
use std::path::Path;

/// image's default limit (`Limits::max_alloc`). Pixels are measured against it only by
/// `fits_decode_limit`; elsewhere it caps the bytes read from a file or a program.
pub const MAX_DECODE_BYTES: u64 = 512 << 20;

#[cfg(test)]
thread_local! {
    /// The path whose opens `open_regular_with_flags` counts on this thread, and how many there
    /// were, so that a test sees how often a turn or a copy reads its file.
    pub(crate) static OPENS: std::cell::RefCell<Option<(std::path::PathBuf, usize)>> =
        const { std::cell::RefCell::new(None) };
}

/// As `read_limited`, but an error whose `raw_os_error` is `ELOOP` when `path` is a link. The open
/// itself refuses the link (O_NOFOLLOW), so a link swapped in after a look at the name is never
/// read through. A sidecar is read so, and `survives_broken_sidecars` feeds its parser.
pub(crate) fn read_unlinked(path: &Path) -> std::io::Result<Vec<u8>> {
    read_open_file(open_regular_with_flags(path, libc::O_NOFOLLOW)?)
}

/// A small file of the system's or of a program, such as the mount table or a desktop file. Its
/// bytes are not counted in the decodes' budget, as `decode::read_limited` counts them, so no file
/// of the user's is read so. `survives_broken_mountinfo` and `survives_broken_desktop_files` feed
/// their parsers.
pub(in crate::files) fn read_system_file(path: &Path) -> std::io::Result<Vec<u8>> {
    read_open_file(open_regular_with_metadata(path)?)
}

/// Opened by `open_regular_with_metadata`, up to `MAX_DECODE_BYTES` bytes.
pub(crate) fn read_open_file(
    (file, meta): (std::fs::File, std::fs::Metadata),
) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    // The size is looked at first, so a large file is not read at all. `take` is for a file that
    // grows meanwhile.
    if meta.len() > MAX_DECODE_BYTES {
        return Err(file_too_large());
    }
    let mut data = Vec::new();
    #[allow(clippy::disallowed_methods)] // bounded by take
    file.take(MAX_DECODE_BYTES + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_DECODE_BYTES {
        return Err(file_too_large());
    }
    Ok(data)
}

/// Up to and with the next line break, but at most `most` bytes. Returns how many bytes were read,
/// 0 at the end. This is the one way Glimt reads a line, because a socket or a program that never
/// sends a line break would otherwise fill the memory, and clippy (clippy.toml) refuses
/// `read_line`, `read_until`, `lines` and `split`. `--remote`'s commands are read so, and
/// `survives_broken_commands` feeds their parser.
pub(crate) fn read_line_limited(
    reader: &mut impl std::io::BufRead,
    most: u64,
    line: &mut Vec<u8>,
) -> std::io::Result<usize> {
    read_until_limited(reader, most, b'\n', line)
}

/// Up to and with the next byte `end`, but at most `most` bytes, as `read_line_limited`. A job
/// log's fields each end in a NUL byte, and are read this way.
pub(crate) fn read_until_limited(
    reader: &mut impl std::io::BufRead,
    most: u64,
    end: u8,
    part: &mut Vec<u8>,
) -> std::io::Result<usize> {
    use std::io::BufRead;
    // `survives_broken_job_logs` feeds the parser of a job log.
    #[allow(clippy::disallowed_methods)] // bounded by take
    std::io::Read::take(reader, most).read_until(end, part)
}

/// At most `most` bytes. Returns how many bytes were copied. This is the one way Glimt copies from
/// a reader, because clippy (clippy.toml) refuses `io::copy`, which into a `Vec` fills the memory
/// from a reader with no end.
pub(crate) fn copy_limited<W: std::io::Write + ?Sized>(
    from: &mut impl std::io::Read,
    to: &mut W,
    most: u64,
) -> std::io::Result<u64> {
    #[allow(clippy::disallowed_methods)] // bounded by take
    std::io::copy(&mut std::io::Read::take(from, most), to)
}

/// Its kind is `FileTooLarge`, by which a reader of metadata tells a file refused only by its size
/// from one that could not be read.
pub(crate) fn file_too_large() -> std::io::Error {
    let text = format!("file too large ({})", human_size(MAX_DECODE_BYTES));
    std::io::Error::new(std::io::ErrorKind::FileTooLarge, text)
}

/// If it is a regular file. It is opened without waiting (O_NONBLOCK, which a file does not heed),
/// and what is open is looked at rather than the name, because a pipe put there between a look and
/// an open would block that open.
pub(crate) fn open_regular_with_metadata(
    path: &Path,
) -> std::io::Result<(std::fs::File, std::fs::Metadata)> {
    open_regular_with_flags(path, 0)
}

/// `open_regular_with_metadata` with the open's `flags` added.
fn open_regular_with_flags(
    path: &Path,
    flags: i32,
) -> std::io::Result<(std::fs::File, std::fs::Metadata)> {
    use std::os::unix::fs::OpenOptionsExt;
    // In a test, the simulated share over `path` may fail the open (`SimulatedShare::opens_fail`).
    #[cfg(test)]
    crate::support::test_support::simulated_share_before(
        crate::support::test_support::RawCall::Open,
        path,
    )?;
    #[allow(clippy::disallowed_methods)] // the one opening of a file to read it whole
    let file = (std::fs::OpenOptions::new().read(true))
        .custom_flags(libc::O_NONBLOCK | flags)
        .open(path)?;
    #[cfg(test)]
    OPENS.with_borrow_mut(|opens| {
        if let Some((counted, n)) = opens
            && counted == path
        {
            *n += 1;
        }
    });
    let meta = look_at_open(&file).metadata()?;
    if !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    Ok((file, meta))
}

/// To be read, if it is a regular file. This is the one way Glimt opens a file, so a pipe or device
/// in its place is refused, not waited on for good.
pub(crate) fn open_regular(path: impl AsRef<Path>) -> std::io::Result<std::fs::File> {
    open_regular_with_metadata(path.as_ref()).map(|(file, _)| file)
}
