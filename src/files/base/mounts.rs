//! The looks at a folder's mount, which a test answers itself (`test_mount`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

// That tests give their folders, as (folder, type), with `test_mount`, as no test can mount a FAT
// card. Each test names a folder of its own, so the tests can run side by side, and a job's thread
// sees the same folders as the test that started it.
#[cfg(test)]
static TEST_MOUNTS: std::sync::Mutex<Vec<(PathBuf, String)>> = std::sync::Mutex::new(Vec::new());

/// `mount_table::file_system_type`, or what `test_mount` gave the folder.
pub(crate) fn file_system_type_or_test(dir: &Path) -> Option<String> {
    test_mount_of(dir).or_else(|| crate::files::base::mount_table::file_system_type(dir))
}

/// `mount_table::mounted_type`, a disk through FUSE as "fuseblk", or what `test_mount` gave the
/// folder.
pub(crate) fn mounted_type_or_test(dir: &Path) -> Option<String> {
    test_mount_of(dir).or_else(|| crate::files::base::mount_table::mounted_type(dir))
}

/// `mount_table::mount_point_of`, or the folder that `test_mount` gave a mount.
pub(crate) fn mount_point_of_or_test(path: &Path) -> Option<PathBuf> {
    #[cfg(test)]
    {
        let mounts = crate::support::threads::lock_even_if_poisoned(&TEST_MOUNTS);
        if let Some((at, _)) = mounts.iter().find(|(at, _)| path.starts_with(at)) {
            return Some(at.clone());
        }
    }
    crate::files::base::mount_table::mount_point_of(path)
}

/// `mount_table::mounted_types_below`, with those that `test_mount` gave a folder below `dir`.
pub(crate) fn mounted_types_below_or_test(dir: &Path) -> Vec<String> {
    #[cfg(test)]
    let mut kinds: Vec<String> = (crate::support::threads::lock_even_if_poisoned(&TEST_MOUNTS))
        .iter()
        .filter(|(at, _)| at != dir && at.starts_with(dir))
        .map(|(_, kind)| kind.clone())
        .collect();
    #[cfg(not(test))]
    let mut kinds = Vec::new();
    kinds.extend(crate::files::base::mount_table::mounted_types_below(dir));
    kinds
}

/// `mount_table::mounts_below`, with those that `test_mount` gave a folder below `dir`.
pub(crate) fn mounts_below_or_test(dir: &Path) -> HashSet<(PathBuf, std::ffi::OsString)> {
    #[cfg(test)]
    let mut mounts: HashSet<_> = (crate::support::threads::lock_even_if_poisoned(&TEST_MOUNTS))
        .iter()
        .filter(|(at, _)| at != dir && at.starts_with(dir))
        .map(|(at, kind)| (at.clone(), kind.into()))
        .collect();
    #[cfg(not(test))]
    let mut mounts = HashSet::new();
    mounts.extend(crate::files::base::mount_table::mounts_below(dir));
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
