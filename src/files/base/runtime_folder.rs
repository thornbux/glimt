//! Glimt's folder in the user's runtime folder, which holds its sockets and the sidecar locks.

use crate::files::file_io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Only the user can reach it. It holds the sockets, and the sidecar locks outside a Flatpak.
pub(crate) fn runtime_dir() -> Option<PathBuf> {
    // Tests have a runtime folder of their own under their home, as they have for Glimt's other
    // folders (`crate::files::base::xdg::xdg_dir`).
    #[cfg(test)]
    let runtime = crate::files::base::xdg::test_home().join("runtime");
    #[cfg(not(test))]
    let runtime = runtime_dir_from(std::env::var_os("XDG_RUNTIME_DIR"))?;
    let flatpak_id = std::env::var_os("FLATPAK_ID");
    own_glimt_folder(glimt_folder_for(&runtime, flatpak_id.as_deref(), |_| false))
}

/// Shared by native windows and Flatpak windows, so that neither writes over the other's edit of a
/// sidecar. The Flatpak is given the host's folder, `$XDG_RUNTIME_DIR/glimt`, by its manifest
/// (`--filesystem=xdg-run/glimt:create`), and takes its locks there where the sandbox shows it.
/// Elsewhere it takes them in its own runtime folder, which only its own windows share (#170).
pub(crate) fn sidecar_locks_runtime_dir() -> Option<PathBuf> {
    let own = runtime_dir()?;
    let Some(flatpak_id) = std::env::var_os("FLATPAK_ID") else {
        return Some(own);
    };
    // The Flatpak's own folder is in app/ID of the runtime folder (`glimt_folder_for`), which
    // `runtime_dir` alone reads.
    let runtime = own.ancestors().nth(3)?;
    // The sandbox's mounts do not change while Glimt runs, so the mount table is read once.
    static IS_SHOWN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let is_shown_from_host = |folder: &std::path::Path| {
        *IS_SHOWN.get_or_init(|| {
            crate::files::base::mount_table::mount_point_of(folder).is_some_and(|at| at == folder)
        })
    };
    let folder = glimt_folder_for(runtime, Some(&flatpak_id), is_shown_from_host);
    own_glimt_folder(folder)
}

/// The app's own one in a Flatpak of id `flatpak_id`, where its instances share it, unless
/// `is_shown_from_host` says that the sandbox shows the host's Glimt folder.
fn glimt_folder_for(
    runtime: &std::path::Path,
    flatpak_id: Option<&std::ffi::OsStr>,
    is_shown_from_host: impl Fn(&std::path::Path) -> bool,
) -> PathBuf {
    let hosts = glimt_folder_in(runtime);
    match flatpak_id {
        Some(id) if !is_shown_from_host(&hosts) => glimt_folder_in(&runtime.join("app").join(id)),
        _ => hosts,
    }
}

/// `None` when it is not this user's own.
fn own_glimt_folder(dir: PathBuf) -> Option<PathBuf> {
    // A folder of this name may be another user's, where $XDG_RUNTIME_DIR is not private as it
    // should be (/tmp). Its sockets would be theirs to answer, and its locks theirs to hold.
    let uid = file_io::look_through(Path::new("/proc/self"))
        .metadata()
        .ok()?
        .uid();
    is_own_or_missing(&dir, uid).then_some(dir)
}

/// Windows of every version must find each other's sockets and take the same sidecar locks there,
/// so its name is pinned in src/frozen-1.0.txt.
pub(crate) fn glimt_folder_in(dir: &std::path::Path) -> PathBuf {
    dir.join("glimt")
}

/// `None` when `$XDG_RUNTIME_DIR` is unset, empty or relative. A relative one would put the sockets
/// and locks in the current folder, and the XDG spec says to ignore it.
pub(crate) fn runtime_dir_from(set: Option<std::ffi::OsString>) -> Option<PathBuf> {
    set.map(PathBuf::from).filter(|p| p.is_absolute())
}

/// Not a link. `listen` makes a missing one.
pub(crate) fn is_own_or_missing(dir: &std::path::Path, uid: u32) -> bool {
    match file_io::look_at(dir).metadata() {
        Ok(m) => m.is_dir() && m.uid() == uid,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

#[cfg(test)]
mod tests {
    use crate::support::test_support::temp_dir;
    use std::{ffi::OsStr, fs, path::Path};

    /// In the host's Glimt folder where the sandbox shows it, and in its app's own folder only
    /// where it does not (#170). Risk: a Flatpak and a native window write one sidecar at once, and
    /// one loses its edit.
    #[test]
    fn a_flatpak_takes_the_sidecar_locks_where_a_native_window_does() {
        let runtime = Path::new("/run/user/1000");
        let id = Some(OsStr::new("io.github.thornbux.Glimt"));
        let native = super::glimt_folder_for(runtime, None, |_| false);
        assert_eq!(native, runtime.join("glimt"));
        let shown = |folder: &Path| folder == runtime.join("glimt");
        assert_eq!(super::glimt_folder_for(runtime, id, shown), native);
        let apps = runtime.join("app/io.github.thornbux.Glimt/glimt");
        assert_eq!(super::glimt_folder_for(runtime, id, |_| false), apps);
    }

    /// Nothing goes into ./glimt.
    #[test]
    fn a_relative_runtime_dir_is_ignored() {
        let dir = |s: &str| super::runtime_dir_from(Some(s.into()));
        assert_eq!(dir(""), None);
        assert_eq!(dir("run"), None);
        assert_eq!(dir("/run/user/1000"), Some("/run/user/1000".into()));
        assert_eq!(super::runtime_dir_from(None), None);
    }

    /// Under the tests' own home, whatever $XDG_RUNTIME_DIR says. Risk: a test uses the user's own,
    /// beside the sockets of a Glimt that runs there.
    #[test]
    fn a_tests_runtime_folder_is_its_own() {
        let home = crate::files::base::xdg::test_home();
        let dir = super::runtime_dir();
        assert!(
            dir.as_ref().is_some_and(|d| d.starts_with(&home)),
            "{dir:?}"
        );
        // Outside a Flatpak, the sidecar locks are in the same folder.
        assert_eq!(super::sidecar_locks_runtime_dir(), dir);
    }

    /// Or one not there yet. Not another user's, a link, or a file.
    #[test]
    fn uses_only_its_own_runtime_folder() {
        use std::os::unix::fs::MetadataExt;
        let dir = temp_dir();
        let uid = fs::metadata(&dir).unwrap().uid();
        assert!(super::is_own_or_missing(&dir, uid));
        assert!(!super::is_own_or_missing(&dir, uid + 1));
        assert!(super::is_own_or_missing(&dir.join("none"), uid));
        let link = dir.join("link");
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        assert!(!super::is_own_or_missing(&link, uid));
        fs::write(dir.join("file"), "").unwrap();
        assert!(!super::is_own_or_missing(&dir.join("file"), uid));
    }
}
