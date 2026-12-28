//! What a new name meets where it goes, looked at before a file is renamed, copied or moved to it:
//! the characters that a camera card's file system refuses, and the names in the way. Here are also
//! the looks at a folder's mount that a test answers itself (`test_mount`).

use crate::files::file_io::{Transfer, is_surely_gone};
use crate::metadata::xmp;
use crate::support::format::{ShownText, escaped_name};
use crate::tf;
use crate::viewer::view::Failure;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// As on a camera card.
pub(crate) const NOT_ON_FAT: [char; 8] = [':', '?', '*', '"', '<', '>', '|', '\\'];

// That tests give their folders, as (folder, type), with `test_mount`, as no test can mount a FAT
// card. Each test names a folder of its own, so the tests can run side by side, and a job's thread
// sees the same folders as the test that started it.
#[cfg(test)]
static TEST_MOUNTS: std::sync::Mutex<Vec<(PathBuf, String)>> = std::sync::Mutex::new(Vec::new());

/// `file_io::file_system_type`, or what `test_mount` gave the folder.
pub(crate) fn file_system_type_or_test(dir: &Path) -> Option<String> {
    test_mount_of(dir).or_else(|| crate::files::file_io::file_system_type(dir))
}

/// `file_io::mounted_type`, a disk through FUSE as "fuseblk", or what `test_mount` gave the folder.
pub(crate) fn mounted_type_or_test(dir: &Path) -> Option<String> {
    test_mount_of(dir).or_else(|| crate::files::file_io::mounted_type(dir))
}

/// `file_io::mount_point_of`, or the folder that `test_mount` gave a mount.
pub(crate) fn mount_point_of_or_test(path: &Path) -> Option<PathBuf> {
    #[cfg(test)]
    {
        let mounts = crate::support::threads::lock_even_if_poisoned(&TEST_MOUNTS);
        if let Some((at, _)) = mounts.iter().find(|(at, _)| path.starts_with(at)) {
            return Some(at.clone());
        }
    }
    crate::files::file_io::mount_point_of(path)
}

/// `file_io::mounted_types_below`, with those that `test_mount` gave a folder below `dir`.
pub(crate) fn mounted_types_below_or_test(dir: &Path) -> Vec<String> {
    #[cfg(test)]
    let mut kinds: Vec<String> = (crate::support::threads::lock_even_if_poisoned(&TEST_MOUNTS))
        .iter()
        .filter(|(at, _)| at != dir && at.starts_with(dir))
        .map(|(_, kind)| kind.clone())
        .collect();
    #[cfg(not(test))]
    let mut kinds = Vec::new();
    kinds.extend(crate::files::file_io::mounted_types_below(dir));
    kinds
}

/// `file_io::mounts_below`, with those that `test_mount` gave a folder below `dir`.
pub(crate) fn mounts_below_or_test(dir: &Path) -> HashSet<(PathBuf, std::ffi::OsString)> {
    #[cfg(test)]
    let mut mounts: HashSet<_> = (crate::support::threads::lock_even_if_poisoned(&TEST_MOUNTS))
        .iter()
        .filter(|(at, _)| at != dir && at.starts_with(dir))
        .map(|(at, kind)| (at.clone(), kind.into()))
        .collect();
    #[cfg(not(test))]
    let mut mounts = HashSet::new();
    mounts.extend(crate::files::file_io::mounts_below(dir));
    mounts
}

/// That a test gave `dir` or a folder above it. `None` outside the tests.
fn test_mount_of(dir: &Path) -> Option<String> {
    #[cfg(test)]
    {
        let mounts = crate::support::threads::lock_even_if_poisoned(&TEST_MOUNTS);
        let kind = mounts.iter().find(|(at, _)| dir.starts_with(at));
        if let Some((_, kind)) = kind {
            return Some(kind.clone());
        }
    }
    #[cfg(not(test))]
    let _ = dir;
    None
}

/// `dir` and the folders below it are on the file system `kind` in a test, as if a card were
/// mounted there. With `None`, on the real one again.
#[cfg(test)]
pub(crate) fn test_mount(dir: &Path, kind: Option<&str>) {
    let mut mounts = crate::support::threads::lock_even_if_poisoned(&TEST_MOUNTS);
    mounts.retain(|(at, _)| at != dir);
    mounts.extend(kind.map(|kind| (dir.to_path_buf(), kind.to_owned())));
}

/// `None` on any other file system.
pub(crate) fn fat_file_system_type(dir: &Path) -> Option<String> {
    file_system_type_or_test(dir).filter(|kind| is_fat(kind))
}

/// For a type from `file_system_type`. An exFAT card through FUSE is "fuseblk" where udev's data
/// cannot be read, as in a container or the Flatpak, and so is NTFS through ntfs-3g, which allows :
/// ? * and the others. A fuseblk mount is not taken as FAT, so that no name is refused on NTFS. On
/// such a card the copy or rename fails at that file with the system's error instead.
pub(crate) fn is_fat(kind: &str) -> bool {
    matches!(kind, "vfat" | "msdos" | "exfat")
}

/// A name of `to` with a character that the FAT or exFAT file system of its folder refuses, with
/// the type of that file system, or `None` when every name is allowed where it goes.
/// `file_system_type` gives a folder's file system. Only the folder of a name with such a character
/// is looked up, and each folder once, because every lookup reads the mount table.
pub(super) fn refused_on_fat(
    to: &[PathBuf],
    file_system_type: impl Fn(&Path) -> Option<String>,
) -> Option<(ShownText, ShownText)> {
    let mut kinds: HashMap<&Path, Option<String>> = HashMap::new();
    to.iter().find_map(|path| {
        let name = path.file_name()?.to_string_lossy();
        if !name.contains(NOT_ON_FAT) {
            return None;
        }
        let dir = path.parent()?;
        let kind = kinds
            .entry(dir)
            .or_insert_with(|| file_system_type(dir))
            .clone()?;
        is_fat(&kind).then(|| (escaped_name(&*name), escaped_name(&kind)))
    })
}

/// For a rename that `refused_on_fat` refused.
pub(super) fn not_renamed((name, kind): (ShownText, ShownText)) -> Failure {
    Failure::from(tf!(
        "\"{name}\": a {kind} file system, as on a camera card, allows none of : ? * \" < > | \\ in a name. Nothing was renamed.",
        name,
        kind
    ))
}

/// When a file of `paths` has a name that the FAT or exFAT file system of `dest` refuses, so that a
/// copy or a move (`transfer`) into it refuses all before the first file. Every file goes into the
/// one folder, so the first name with such a character decides, and the names after it are not
/// looked at.
pub(super) fn refused_transfer(
    paths: &[PathBuf],
    dest: &Path,
    transfer: Transfer,
    file_system_type: impl Fn(&Path) -> Option<String>,
) -> Option<Failure> {
    let odd = (paths.iter().filter_map(|p| p.file_name()))
        .find(|n| n.to_string_lossy().contains(NOT_ON_FAT))?;
    let (name, kind) = refused_on_fat(&[dest.join(odd)], file_system_type)?;
    Some(Failure::from(match transfer {
        Transfer::Copy => tf!(
            "\"{name}\": a {kind} file system, as on a camera card, allows none of : ? * \" < > | \\ in a name. Nothing was copied.",
            name,
            kind
        ),
        Transfer::Move => tf!(
            "\"{name}\": a {kind} file system, as on a camera card, allows none of : ? * \" < > | \\ in a name. Nothing was moved.",
            name,
            kind
        ),
    }))
}

/// For a file going to `to`. This is the one rule for Copy, Move, Rename, Rename Many and their
/// Undo. In the way is:
/// - `to` itself;
/// - a sidecar at the new name that belongs to another file, whether or not the file has one of its
///   own, as the photo would show that file's keywords and stars, and leave its own behind;
/// - the file whose sidecar `to` would be (`a.jpg` for `a.jpg.xmp`), because that file would take
///   this one for its sidecar, and delete or move it with itself;
/// - for a RAW file, Adobe's sidecar at the new name (`IMG_1.xmp` for `IMG_1.CR2`), which Lightroom
///   would read for the photo, unless another RAW file of that stem is or will be there, as it is
///   then neither file's (`xmp::adobe_sidecars_of`).
///
/// `ours` are the operation's own names, which a swap reuses, and `names` the folders it has read,
/// with the files it brings.
pub(crate) fn name_in_the_way(
    to: &Path,
    ours: &HashSet<&PathBuf>,
    names: &mut xmp::AdobeNames,
) -> Option<PathBuf> {
    // A name counts as taken also when it is a link that points nowhere, because nothing may be
    // made in its place, and when the look at it failed.
    name_in_the_way_told(to, ours, names, &mut |p| !is_surely_gone(p))
}

/// As `name_in_the_way`, with each name told there or not by `there`.
pub(crate) fn name_in_the_way_told(
    to: &Path,
    ours: &HashSet<&PathBuf>,
    names: &mut xmp::AdobeNames,
    there: &mut dyn FnMut(&Path) -> bool,
) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let sidecar_owner = (to.as_os_str().as_bytes().strip_suffix(b".xmp"))
        .map(|owner| PathBuf::from(std::ffi::OsStr::from_bytes(owner)));
    let adobe = xmp::adobe_sidecars_of(to, ours, names);
    [to.to_path_buf(), xmp::sidecar(to)]
        .into_iter()
        .chain(adobe)
        .chain(sidecar_owner)
        .find(|p| !ours.contains(p) && there(p))
}

#[cfg(test)]
mod tests {
    /// And allowed on another file system. Only the folder of such a name is looked up, so a rename
    /// to plain names reads no mount table.
    #[test]
    fn refuses_names_that_fat_does_not_allow_before_renaming() {
        use std::path::{Path, PathBuf};
        let to = |names: &[&str]| -> Vec<PathBuf> {
            names.iter().map(|n| Path::new("/card").join(n)).collect()
        };
        let on = |kind: &'static str| move |_: &Path| Some(kind.to_owned());
        let told = super::refused_on_fat(&to(&["a.jpg", "12:30.jpg"]), on("vfat")).unwrap();
        assert_eq!(told, ("12:30.jpg".into(), "vfat".into()));
        let told = super::not_renamed(told).text();
        assert!(
            told.contains("\"12:30.jpg\"") && told.contains("vfat"),
            "{told}"
        );
        assert!(super::refused_on_fat(&to(&["a?.jpg"]), on("exfat")).is_some());
        assert!(super::refused_on_fat(&to(&["back\\slash.jpg"]), on("msdos")).is_some());
        assert!(super::refused_on_fat(&to(&["12:30.jpg"]), on("ext4")).is_none());
        let looked = std::cell::Cell::new(0);
        let counted = |_: &Path| {
            looked.set(looked.get() + 1);
            Some("vfat".to_owned())
        };
        assert!(super::refused_on_fat(&to(&["a.jpg", "b c.jpg"]), counted).is_none());
        assert_eq!(looked.get(), 0);
        // A Rename Many to times of day on ext4 looks the folder up once, not once a name.
        let times: Vec<String> = (0..1000).map(|i| format!("12:{i}.jpg")).collect();
        let times: Vec<&str> = times.iter().map(String::as_str).collect();
        let on_ext4 = |_: &Path| {
            looked.set(looked.get() + 1);
            Some("ext4".to_owned())
        };
        assert!(super::refused_on_fat(&to(&times), on_ext4).is_none());
        assert_eq!(looked.get(), 1);
    }

    /// One folder takes them all, so a Copy To of 200,000 files with a ':' at the end of every long
    /// name stops at the first. Risk: every name is joined to the folder in the window's thread
    /// first, which takes 170 ms.
    #[test]
    fn a_copy_of_many_refused_names_looks_at_the_first() {
        use std::path::{Path, PathBuf};
        let long = "a".repeat(240);
        let paths: Vec<PathBuf> = (0..200_000)
            .map(|i| PathBuf::from(format!("/photos/{long}{i}:")))
            .collect();
        let on_ext4 = |_: &Path| Some("ext4".to_owned());
        let start = std::time::Instant::now();
        assert!(
            super::refused_transfer(&paths, Path::new("/card"), super::Transfer::Copy, on_ext4)
                .is_none()
        );
        let took = start.elapsed();
        assert!(took < std::time::Duration::from_millis(50), "{took:?}");
        let on_vfat = |_: &Path| Some("vfat".to_owned());
        let told =
            super::refused_transfer(&paths, Path::new("/card"), super::Transfer::Copy, on_vfat)
                .unwrap();
        let told = told.text();
        assert!(told.contains(&format!("{long}0:")), "{told}");
    }
}
