//! Who a file or folder is on the disk, whatever name it is reached by.

use crate::files::base::look::{look_through, names_in_folder};
use crate::files::base::{paths, read};
use std::path::Path;

/// What tells one file or folder from every other: its device and inode, or its real path where the
/// file system gives every file inode 0.
pub(crate) type DiskIdentity = Result<(u64, u64), std::path::PathBuf>;

/// A file's identity as its folder listed it: the inode of its folder entry, which comes with its
/// name, so no file is looked at for it. It is `None` where it is not known: a name the list got
/// otherwise than from a listing, a file Glimt itself wrote anew since, or a file system that does
/// not keep a file's inode (`DiskFacts::inodes_last`). The list tells these three apart for a file
/// it shows (`list::IdentityInTheList`: `NotListedYet`, `ForgottenUntilListed` and
/// `NoneOnThisDisk`). An unknown identity is never taken for another file's (`is_another_file`).
pub(crate) type Identity = Option<std::num::NonZeroU64>;

/// A file opened by a name: its key and its (size, modification time in seconds and nanoseconds),
/// by which `same_named` tells two names one file.
type Named = (DiskIdentity, (u64, i64, i64));

/// Names of one file, also through a link or a hard link. A copy is never saved over the image it
/// is made from (Save As, Save This Frame), and Rename Many's repair tells a step done from one not
/// done by it. `Ok(false)` when either name is not there, and an error when a look fails otherwise,
/// because a share that drops for a moment says nothing about whether the names are one file.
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

/// In a test, the simulated share may fail this look alone
/// (`SimulatedShare::fails_the_look_of_same_file`).
fn look_in_same_file(p: &Path) -> std::io::Result<std::fs::Metadata> {
    #[cfg(test)]
    crate::support::test_support::simulated_share_before(
        crate::support::test_support::RawCall::LookToTellOneFile,
        p,
    )?;
    look_through(p).metadata()
}

/// As `same_file`, but by opening each name rather than looking it up. On a share, a look may be
/// answered from the cache, which still shows a name that the server removed when its answer was
/// lost. An open asks the server (NFS's close-to-open, SMB, SFTP). A name that cannot be opened
/// counts as not there. The file must have more than one link too: a file of one link has no second
/// name, and on a file system that ignores case, `a` and `b` may be its one name spelt two ways,
/// whose removal as a second name would remove the file. Only `file_io::same_file_by_opening` asks
/// it, which makes the proof that removes a second name.
pub(crate) fn are_one_file_by_opening(a: &Path, b: &Path) -> bool {
    let (Some((x, links)), Some((y, _))) = (opened(a), opened(b)) else {
        return false;
    };
    links > 1 && same_named(x, y)
}

/// For `same_named`, with the file's number of links. `None` when it cannot be opened.
fn opened(p: &Path) -> Option<(Named, u64)> {
    use std::os::unix::fs::MetadataExt;
    // In a test, the name opens where the simulated share's look finds it.
    #[cfg(test)]
    let p = &crate::support::test_support::simulated_share_spelling(p);
    let (_file, m) = read::open_regular_with_metadata(p).ok()?;
    let at = (m.len(), m.mtime(), m.mtime_nsec());
    Some(((disk_identity_from_metadata(p, &m), at), m.nlink()))
}

/// One file has one size and time under every name. They are compared too because NFSv3 with
/// `nohide` and overlayfs without `xino` can give two files the same device and inode, and Rename
/// Many's repair removes a name that it takes for a second name of the same file. Where the file
/// system gives no inode, two names that differ only in case are one file when the file system
/// ignores case (`case_folded`).
fn same_named((id_a, at_a): Named, (id_b, at_b): Named) -> bool {
    at_a == at_b
        && match (id_a, id_b) {
            (Err(a), Err(b)) => a == b || case_folded(&a, &b),
            (a, b) => a == b,
        }
}

/// Whether `a` and `b`, two names of files that are there, in one folder and differing only in
/// case, reach one file because the file system ignores case. A file system that keeps case lists
/// both names. One that ignores case lists the file once, under the name it was made with, so at
/// least one of the two is missing from the listing. Save As `a.JPG` to `a.jpg` on sshfs with `-o
/// use_ino` from a Mac would otherwise write over the image with its own copy.
/// shortcut: the folder is listed whole, which is done only without inodes and for names that
/// differ only in case. Names that differ in Unicode normalization (which APFS ignores) are still
/// taken for two files; fold that too if such a share is met.
fn case_folded(a: &Path, b: &Path) -> bool {
    let (Some(folder), Some(x), Some(y)) = (a.parent(), a.file_name(), b.file_name()) else {
        return false;
    };
    if !names_fold_together(a, b) {
        return false;
    }
    // A listing that cannot be read says nothing, so the names stay two files.
    let Some(listed) = names_in_folder(folder) else {
        return false;
    };
    !(listed.contains(x) && listed.contains(y))
}

/// Two spellings of one name in one folder that a file system ignoring case takes for one: names
/// that differ, and are the same in small letters (`fold_key`).
pub(crate) fn names_fold_together(a: &Path, b: &Path) -> bool {
    a.file_name() != b.file_name() && fold_key(a).is_some_and(|key| Some(key) == fold_key(b))
}

/// Its folder and its name in small letters, or `None` when it has no name. This is the one rule
/// Glimt folds names by. A name that is not UTF-8 folds by its lossy spelling, as a FAT card
/// mounted with an iso8859-1 charset gives (#383), so that two such names may fold together where
/// the disk does not fold them. That is safe, as a fold only sends a pair to its folder's listing
/// or refuses it. This is only Rust's lowercase: a disk may fold more (rclone also folds Unicode
/// normalization and by Go's `EqualFold`), so a fold decides only which names go to their folder's
/// listing, and the plain rename trusts it only for ASCII names
/// (`file_io::is_free_for_a_plain_rename`).
pub(crate) fn fold_key(path: &Path) -> Option<(Option<&Path>, String)> {
    let name = path.file_name()?.to_string_lossy();
    Some((path.parent(), name.to_lowercase()))
}

/// Every comparison of two files or folders by who they are goes through it. `None` when the file
/// cannot be looked up.
pub(crate) fn disk_identity(path: &Path) -> Option<DiskIdentity> {
    Some(disk_identity_from_metadata(
        path,
        &look_through(path).metadata().ok()?,
    ))
}

/// For a caller that looked `meta` up itself, for example without following a link. The inode is
/// read here and in no other place, so no comparison can take inode 0 for one file (clippy.toml
/// refuses the inode elsewhere).
pub(crate) fn disk_identity_from_metadata(path: &Path, meta: &std::fs::Metadata) -> DiskIdentity {
    use std::os::unix::fs::MetadataExt;
    #[allow(clippy::disallowed_methods)] // the one place an inode tells files apart
    disk_identity_from_inode(path, (meta.dev(), meta.ino()))
}

/// The inode the folder entry gives with the name, so no file is looked at, as a listing of 500,000
/// files cannot look at each. `None` for inode 0. Besides `disk_identity_from_metadata`, the inode
/// is read in no other place.
pub(crate) fn identity_of_entry(entry: &std::fs::DirEntry) -> Identity {
    use std::os::unix::fs::DirEntryExt;
    #[allow(clippy::disallowed_methods)] // a folder entry's inode, which costs no look at the file
    std::num::NonZeroU64::new(entry.ino())
}

/// The pair `id` is the same however the file is reached, through a link, a hard link or a bind
/// mount, where its real path differs. But sshfs with `-o use_ino` and some other mounts give every
/// file inode 0, so the pair would make all their files one, and the real path tells them apart
/// instead. A test gives such ids through this function.
pub(crate) fn disk_identity_from_inode(path: &Path, id: (u64, u64)) -> DiskIdentity {
    match id.1 {
        0 => Err(paths::real_dir(path)),
        _ => Ok(id),
    }
}

#[cfg(test)]
mod tests {
    use crate::support::test_support::temp_dir;
    use std::{fs, path::Path};

    /// Where every file has inode 0 (sshfs with `-o use_ino`), and a link to a file is still that
    /// file. Risk: Find Duplicates takes a whole folder for one file, and the tree walk stops at
    /// one folder.
    #[test]
    fn files_without_unique_inodes_are_told_apart() {
        let dir = temp_dir();
        let (a, b, link) = (dir.join("a.jpg"), dir.join("b.jpg"), dir.join("link.jpg"));
        fs::write(&a, "x").unwrap();
        fs::write(&b, "x").unwrap();
        std::os::unix::fs::symlink("a.jpg", &link).unwrap();
        let disk_identity = |p: &Path| super::disk_identity_from_inode(p, (1, 0));
        assert_ne!(disk_identity(&a), disk_identity(&b));
        assert_eq!(disk_identity(&a), disk_identity(&link));
        assert_eq!(
            super::disk_identity_from_inode(&a, (1, 7)),
            super::disk_identity_from_inode(&b, (1, 7))
        );
        assert!(super::same_file(&a, &link).unwrap() && !super::same_file(&a, &b).unwrap());
        // Only a name that is not there answers "not the same". A look that fails otherwise (here
        // ENOTDIR) is no answer, so Save As refuses rather than write over the image.
        assert!(!super::same_file(&a, &dir.join("none.jpg")).unwrap());
        assert!(super::same_file(&a, &a.join("x.jpg")).is_err());
    }

    /// NFSv3 with `nohide` and overlayfs without `xino` give two files the same device and inode.
    /// Risk: Rename Many's repair takes one for a second name of the other and removes it.
    #[test]
    fn files_sharing_an_inode_by_mistake_are_told_apart() {
        let (one, other) = ((3, 1_700_000_000, 5), (4, 1_700_000_000, 5));
        assert!(super::same_named((Ok((1, 7)), one), (Ok((1, 7)), one)));
        assert!(!super::same_named((Ok((1, 7)), one), (Ok((1, 7)), other)));
        assert!(!super::same_named((Ok((1, 7)), one), (Ok((1, 8)), one)));
    }

    /// Without inodes, where the folder lists only one of the names (a server that ignores case),
    /// and two where it lists both.
    #[test]
    fn names_differing_in_case_are_one_file_where_case_is_ignored() {
        let dir = temp_dir();
        let (lower, upper) = (dir.join("a.jpg"), dir.join("a.JPG"));
        fs::write(&lower, "x").unwrap();
        let stamp = (1, 1_700_000_000, 0);
        let same = || super::same_named((Err(upper.clone()), stamp), (Err(lower.clone()), stamp));
        assert!(same());
        assert!(!super::case_folded(&lower, &dir.join("b.jpg")));
        fs::write(&upper, "y").unwrap();
        assert!(!same());
    }
}
