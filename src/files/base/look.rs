//! The looks at a name, an entry or an open file, and what each found (`Look`).

#[cfg(test)]
use crate::support::test_support::{RawCall, simulated_share_before};
use std::path::Path;

/// What a look at a name found, made only by `look_at` and `look_through`, and by `look_at_entry`,
/// `entry_kind` and `look_at_open` for an entry of a folder read and a file already open. What the
/// look read is `T`: the metadata, or an entry's kind alone. Only NotFound means that nothing is
/// there. Any other failed look, such as a share that dropped for a moment, an error of the disk or
/// no permission, says nothing either way and keeps its error, so that the caller names which way
/// it counts and can tell it.
///
/// Each variant holds a proof of its own (`SeenGone`, `SeenThere`, `SeenCannotTell`) that only
/// `Look::of` makes. So another module matches a `Look` but cannot build one, such as a `Gone` from
/// the error of a `DirEntry` that may not be NotFound. The proofs are three types, none of them
/// `Clone` or `Default`, so that the proof taken out of one answer cannot build another.
#[must_use]
pub(crate) enum Look<T = std::fs::Metadata> {
    /// The system said NotFound.
    Gone(SeenGone),
    /// With what the look read of it.
    There(T, SeenThere),
    /// The look failed otherwise, so nothing is known of the name.
    CannotTell(std::io::Error, SeenCannotTell),
}

impl Look {
    /// For a value of the file such as its size or time. A name that is gone gives ENOENT, the
    /// error the system gave.
    pub(crate) fn metadata(self) -> std::io::Result<std::fs::Metadata> {
        match self {
            Look::There(meta, _) => Ok(meta),
            Look::Gone(_) => Err(std::io::Error::from_raw_os_error(libc::ENOENT)),
            Look::CannotTell(e, _) => Err(e),
        }
    }
}

impl Look<std::fs::FileType> {
    /// Its kind was read, and it is a file. An entry whose kind cannot be told counts as no file,
    /// so a reading of Glimt's own folder passes over it as over a pipe or a link planted there.
    pub(crate) fn is_surely_file(&self) -> bool {
        matches!(self, Look::There(kind, _) if kind.is_file())
    }
}

impl<T> Look<T> {
    fn of(looked: std::io::Result<T>) -> Self {
        match looked {
            Ok(meta) => Look::There(meta, SeenThere(())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Look::Gone(SeenGone(())),
            Err(e) => Look::CannotTell(e, SeenCannotTell(())),
        }
    }
}

/// Made only by `Look::of`.
#[derive(Debug)]
pub(crate) struct SeenGone(());

/// Made only by `Look::of`.
pub(crate) struct SeenThere(());

/// Made only by `Look::of`, for a look that failed otherwise than with NotFound.
pub(crate) struct SeenCannotTell(());

/// The name itself (lstat). A link is answered as a link.
pub(crate) fn look_at(path: &Path) -> Look {
    Look::of(look(path, false))
}

/// Through a link (stat), so a link is answered as what it points to.
pub(crate) fn look_through(path: &Path) -> Look {
    Look::of(look(path, true))
}

/// Not through a link, as `look_at`.
pub(crate) fn look_at_entry(entry: &std::fs::DirEntry) -> Look {
    #[allow(clippy::disallowed_methods)] // the one look at a folder's entry, which answers a Look
    let looked = entry.metadata();
    Look::of(looked)
}

/// As the reading of the folder gave it, so that a listing of 500,000 files looks at no name. Where
/// the file system gave no kind, the name is looked at. A link is answered as a link.
pub(crate) fn entry_kind(entry: &std::fs::DirEntry) -> Look<std::fs::FileType> {
    #[allow(clippy::disallowed_methods)] // the one kind of a folder's entry, which answers a Look
    let looked = entry.file_type();
    Look::of(looked)
}

/// For a file open already (fstat). It names no path, so a file that has taken the name since
/// `file` was opened does not answer for it.
pub(crate) fn look_at_open(file: &std::fs::File) -> Look {
    #[allow(clippy::disallowed_methods)] // the one look at an open file, which answers a Look
    let looked = file.metadata();
    Look::of(looked)
}

/// Through a link when `follow`. In tests, the simulated share over its folder answers first
/// (`test_support::SimulatedShare`). This is the one raw look of Glimt; the rest asks `look_at` or
/// `look_through`, which say which way a failed look counts.
fn look(path: &Path, follow: bool) -> std::io::Result<std::fs::Metadata> {
    #[cfg(test)]
    simulated_share_before(RawCall::Look, path)?;
    #[cfg(test)]
    let path = &crate::support::test_support::simulated_share_spelling(path);
    #[allow(clippy::disallowed_methods)] // the one raw look, which look_at and look_through wrap
    match follow {
        true => std::fs::metadata(path),
        false => std::fs::symlink_metadata(path),
    }
}

/// `None` when the folder or an entry of it cannot be read. This is the one way a decision asks
/// which spelling of names that fold together is on disk (`Spelt`), as a look cannot tell them
/// apart on a file system that ignores case.
pub(crate) fn names_in_folder(dir: &Path) -> Option<std::collections::HashSet<std::ffi::OsString>> {
    #[cfg(test)]
    simulated_share_before(RawCall::ReadFolder, dir).ok()?;
    let entries = std::fs::read_dir(dir).ok()?;
    entries
        .map(|entry| entry.map(|e| e.file_name()))
        .collect::<std::io::Result<_>>()
        .ok()
}
