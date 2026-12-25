//! The few ways Glimt changes files on disk, each kept to one function that clippy.toml makes
//! the only way. A file is written whole or not at all (`replace_file`, `create_file`,
//! `write_atomic`), and a file the windows share is locked, read, changed and written as one
//! (`edit_shared`). A file is renamed never over another (`rename_never_over`), and moved or
//! copied whole or not at all (`move_never_over`, `copy_never_over`). A rename that later steps
//! count on is on disk with its folder (`sync_folder_of`) before they run. Glimt's own files are
//! written in one thread, in order (`write_later`), and the collections in another
//! (`write_later_in_user_folders`), so a share that stopped answering does not hold the
//! settings. `flush` waits for both before Glimt ends.

use crate::files::transfer_plan::StepFailed;
#[cfg(test)]
use crate::support::test_support::{RawCall, simulated_share_after, simulated_share_before};
use crate::support::threads::lock_even_if_poisoned;
use crate::support::threads::{self, Busy, Unwaited};
use crate::viewer::view::Failure;
use std::collections::HashSet;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

/// The last save that failed, of a file of the user's or of Glimt's own, for the window to tell
/// as a failed write. Any thread sets it, through `save_failed`. Tests keep their own instead
/// (`ToldInTest`), because the tests share this one.
#[cfg(not(test))]
static SAVE_ERROR: std::sync::Mutex<Option<Failure>> = std::sync::Mutex::new(None);

/// The folder in /proc where each descriptor that Glimt holds open is a link to its file
/// (`path_through`).
const DESCRIPTORS: &str = "/proc/self/fd";

/// The warnings that an edit went on without its lock, and the folders of the locks told so,
/// from any thread (`lock_or_tell`). In tests each test has its own (`told_here`).
#[cfg(not(test))]
static LOCKS_TOLD: std::sync::Mutex<LocksTold> = std::sync::Mutex::new(LocksTold::new());

/// How long an act on files picked before a wait waits, once it starts, for each next
/// fingerprint of the files picked (`PickedFiles`). A file that a share has not answered about by
/// then counts as changed, and is left alone.
const FINGERPRINT_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// The modification time that some FUSE and MTP file systems give every file, as they do not
/// know it. A folder is not told apart by this time (`folder_time`).
const TIME_NOT_KNOWN: (i64, i64) = (0, 0);

/// The start of every name that `tmp_path` gives.
pub(crate) const TMP_PREFIX: &str = ".glimt-tmp-";

/// The start of every name the probe of a file system gives (`probe_renames`).
const PROBE_PREFIX: &str = ".glimt-probe-";

/// The FUSE file systems that serve a network folder (`is_network`). Each name is the subtype
/// its program gives the mount: libfuse's default, the program's own name, or the one it sets
/// itself (onedriver, goofys, juicefs). blobfuse2 and go-mtpfs mount as plain "fuse" with their
/// name as the source, which `type_of` takes as the subtype.
const NETWORK_FUSE: [&str; 18] = [
    "blobfuse2",
    "go-mtpfs",
    "sshfs",
    "rclone",
    "gvfsd-fuse",
    "kio-fuse",
    "s3fs",
    "gcsfuse",
    "curlftpfs",
    "smbnetfs",
    "glusterfs",
    "ceph-fuse",
    "simple-mtpfs",
    "jmtpfs",
    "onedriver",
    "google-drive-ocamlfuse",
    "goofys",
    "juicefs",
];

/// The types of file system, as /proc/self/mountinfo or udev names them, that are known to be on
/// a disk of this computer or in its memory. Every other type counts as a share (`is_remote`).
/// fuseblk is FUSE on a block device, such as NTFS through ntfs-3g. autofs only holds the place
/// where another file system is mounted on demand, which has an entry of its own on top of it.
/// The kernel's own file systems from proc on hold no user's files, and rpc_pipefs and nfsd are
/// NFS's control files on this computer, not a share.
const LOCAL_FILE_SYSTEMS: [&str; 57] = [
    "ext2",
    "ext3",
    "ext4",
    "xfs",
    "btrfs",
    "f2fs",
    "vfat",
    "msdos",
    "exfat",
    "ntfs",
    "ntfs3",
    "fuseblk",
    "zfs",
    "bcachefs",
    "jfs",
    "reiserfs",
    "nilfs2",
    "hfs",
    "hfsplus",
    "apfs",
    "ufs",
    "tmpfs",
    "ramfs",
    "overlay",
    "squashfs",
    "erofs",
    "iso9660",
    "udf",
    "ecryptfs",
    "cramfs",
    "romfs",
    "minix",
    "hpfs",
    "affs",
    "befs",
    "autofs",
    "proc",
    "sysfs",
    "devtmpfs",
    "devpts",
    "cgroup",
    "cgroup2",
    "securityfs",
    "debugfs",
    "tracefs",
    "pstore",
    "bpf",
    "mqueue",
    "hugetlbfs",
    "configfs",
    "fusectl",
    "binfmt_misc",
    "efivarfs",
    "nsfs",
    "selinuxfs",
    "rpc_pipefs",
    "nfsd",
];

/// The folder where udev names each volume on a block device by its serial number or UUID.
const VOLUMES_FOLDER: &str = "/dev/disk/by-uuid";

/// The file that names this boot of the computer, which no other boot has.
const BOOT_ID_FILE: &str = "/proc/sys/kernel/random/boot_id";

/// The thread that writes Glimt's own files (`write_later`), and the thread for the writes that
/// reach the user's folders (`write_later_in_user_folders`).
static OWN_FILES_WRITER: std::sync::OnceLock<std::sync::mpsc::Sender<QueuedWrite>> =
    std::sync::OnceLock::new();
static USER_FOLDERS_WRITER: std::sync::OnceLock<std::sync::mpsc::Sender<QueuedWrite>> =
    std::sync::OnceLock::new();

/// The saves that replaced a file with other names (hard links) since the window last told of
/// them, from any thread.
#[cfg(not(test))]
static OTHER_NAMES: std::sync::Mutex<OtherNames> = std::sync::Mutex::new(OtherNames::new());

/// Everything being written for the user, counted by a `Working` held while it runs: the
/// settings and marks (`write_later`), sidecars, file jobs, a turned image, a print. The one
/// count closing waits for, so that no writer can be forgotten.
#[cfg(not(test))]
pub static WRITING: std::sync::LazyLock<std::sync::Arc<std::sync::atomic::AtomicUsize>> =
    std::sync::LazyLock::new(Default::default);

/// In tests, each test's thread has a count of its own, because the tests run side by side in
/// one process. A test that waited for its own writes waited for the other tests' writes too,
/// and it timed out under load. A write stays counted for the thread that asked for it, also
/// while the writer thread does it, because its `Working` holds that thread's count.
#[cfg(test)]
pub static WRITING: WritesOfThisThread = WritesOfThisThread;

// What the steps on this thread did, for the tests that check it, and where they tell what
// failed. What a share answers to a step is no hook here, but a rule of the simulated share
// (`test_support::SimulatedShare`), which every thread's calls reach.
//
// The folders that `sync_folder` synced on this thread, so that a test can see that a
// rename was made to last. A power cut cannot be simulated in a test.
#[cfg(test)]
thread_local! {
    // The names that a step on this thread gave a file (`rename_never_over`, "renamed") or took
    // away (`remove_checked`, "removed"), and the folders it synced ("synced"), in their order,
    // so that a test sees a folder synced after the steps in it that a later step counts on.
    pub(crate) static STEPS_AND_SYNCS: std::cell::RefCell<Vec<(&'static str, PathBuf)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    pub(crate) static FOLDERS_SYNCED: std::cell::RefCell<Vec<PathBuf>> =
        const { std::cell::RefCell::new(Vec::new()) };
    // How many files `write_beside_without_folder_sync` synced on this thread, so that a test
    // can see that files written in a batch are put on disk together, not one by one.
    pub(crate) static FILES_SYNCED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    // How many times this thread parsed a mount table (`mounts_in`), so that a test can see
    // that a listing parses it once, not once for each folder.
    pub(crate) static MOUNT_TABLES_PARSED: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
    // The errors that `save_failed` told for this thread's test. They do not go to the window's
    // own slot in tests, where another test's window would take them as its notice. Each list is
    // leaked, so that the writer thread can tell a test's errors to that test's list.
    static SAVES_FAILED: &'static std::sync::Mutex<ToldInTest> = Box::leak(Box::default());
    // The list of the test whose work the writer thread is doing now, so that what that work
    // tells reaches the test that queued it. It is `None` on every other thread.
    static TOLD_FOR: std::cell::Cell<Option<&'static std::sync::Mutex<ToldInTest>>> =
        const { std::cell::Cell::new(None) };
    // The saves over a file with other names (hard links) on this thread. They do not go to
    // the window's own count in tests, where another test's window would take them as its
    // notice.
    pub(crate) static OTHER_NAMES_NOTED: std::cell::RefCell<OtherNames> =
        const { std::cell::RefCell::new(OtherNames::new()) };
}

/// The saves that replaced a file with other names (hard links): how many, and the name of the
/// first. A replace gives the name a new file, so the other names keep the old version.
pub(crate) struct OtherNames {
    count: usize,
    first: Option<crate::support::format::ShownText>,
}

/// The warnings that an edit went on without its lock, not yet shown, and the folders whose
/// lock has been told. Each folder is told once, so a share without locks warns once for its
/// folder, and a lock planted beside one collection does not keep the warning for another
/// folder, or for another kind of lock, from being told.
struct LocksTold {
    warnings: Vec<Failure>,
    folders: std::collections::BTreeSet<PathBuf>,
}

impl LocksTold {
    const fn new() -> Self {
        LocksTold {
            warnings: Vec::new(),
            folders: std::collections::BTreeSet::new(),
        }
    }

    /// Keeps `warning` to show and prints it, unless the lock's `folder` was told already.
    fn tell(&mut self, folder: PathBuf, warning: Failure) {
        if self.folders.insert(folder) {
            warning.print();
            self.warnings.push(warning);
        }
    }
}

impl Default for LocksTold {
    fn default() -> Self {
        Self::new()
    }
}

/// What a test's work told: the failed writes, and the edits that went on without their lock.
/// `taken_by_window` counts the failed writes that the test's window has taken already, as
/// `take_save_error` takes the window's own slot outside tests.
#[cfg(test)]
#[derive(Default)]
struct ToldInTest {
    saves_failed: Vec<Failure>,
    taken_by_window: usize,
    locks: LocksTold,
}

/// The count behind `WRITING` in tests: the count of the thread that reads it.
#[cfg(test)]
pub struct WritesOfThisThread;

#[cfg(test)]
impl std::ops::Deref for WritesOfThisThread {
    type Target = std::sync::Arc<std::sync::atomic::AtomicUsize>;

    /// Returns this thread's count. Each count is leaked, so that it lives as long as the
    /// `Working`s that hold it. That is one small allocation for each test.
    fn deref(&self) -> &Self::Target {
        thread_local! {
            static COUNT: &'static std::sync::Arc<std::sync::atomic::AtomicUsize> =
                Box::leak(Box::default());
        }
        COUNT.with(|count| *count)
    }
}

impl OtherNames {
    /// Returns a count of none.
    const fn new() -> Self {
        Self {
            count: 0,
            first: None,
        }
    }

    /// Counts a save that replaced the file at `path`.
    fn add(&mut self, path: &Path) {
        self.count += 1;
        let name = || crate::support::format::escaped_file_name(path);
        self.first.get_or_insert_with(name);
    }

    /// Returns the note for the window, naming the file, or how many there were, and counts
    /// anew. Returns `None` when no such save was counted.
    pub(crate) fn take_note(&mut self) -> Option<crate::support::format::ShownText> {
        let note = match (self.count, self.first.take()) {
            (1, Some(name)) => crate::tf!(
                "{name} has other names (hard links), which keep the old version",
                name
            ),
            (0, _) | (_, None) => return None,
            (n, _) => crate::tf!(
                "Other names (hard links) keep the old version: {files}",
                files = crate::support::format::count(n, "file")
            ),
        };
        self.count = 0;
        Some(note)
    }
}

/// A file's fingerprint: (device and inode, size, modification time in seconds and nanoseconds).
/// The inode stays the same through a rename on one disk. FAT, exFAT and FUSE without use_ino may
/// give the same file another inode later, so there the size and time tell the file instead. The
/// device and inode are `None` where the file system gives every file inode 0
/// (`save::disk_identity_from_metadata`), and then only the size and time tell the file.
pub(crate) type FileFingerprint = (Option<(u64, u64)>, u64, (i64, i64));

/// A file's identity as its folder listed it: the inode of its folder entry, which comes with its
/// name, so no file is looked at for it. It is `None` where it is not known: a name the list got
/// otherwise than from a listing, a file Glimt itself wrote anew since, or a file system that
/// does not keep a file's inode (`DiskFacts::inodes_last`). The list tells these three apart for
/// a file it shows (`list::IdentityInTheList`: `NotListedYet`, `ForgottenUntilListed` and
/// `NoneOnThisDisk`). An unknown identity is never taken for another file's (`is_another_file`).
pub(crate) type Identity = Option<std::num::NonZeroU64>;

/// Whether a write found another file under a name than the one a window's list showed there
/// (`ListedFile::check`). Each window has its own (`Folder::list_is_old`), given to every file
/// it picks, so only the window whose list is old reads its folder again. A flag for the whole
/// process had one test's refusal make another test's window read its folder.
#[derive(Clone, Debug, Default)]
pub(crate) struct ListIsOld(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl ListIsOld {
    /// Tells the window that its list is old.
    fn raise(&self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// Returns whether a write found that the list is old since this was last asked, and the
    /// folder must be read again.
    pub(crate) fn take(&self) -> bool {
        self.0.swap(false, std::sync::atomic::Ordering::Relaxed)
    }
}

/// A file the user picked in the list: its path, and the identity the list knew it by then.
/// Every write of such a file (its sidecar, its marks, a delete, a rename, a tool) takes one,
/// and checks with `check` right before it changes the file that no other file has taken the
/// name since. A path alone cannot be given, so a new write cannot leave the check out: the
/// list makes one from its row, with the row's path and identity together (`List::listed_file`),
/// and the info panel's edit from its read, judged by the list's row of the read's path
/// (`read_for_an_edit`).
#[derive(Clone, Debug)]
pub(crate) struct ListedFile {
    path: PathBuf,
    listed_as: ListedAs,
    /// The flag of the window whose list showed the file, raised when `check` finds another
    /// file at its name.
    list_is_old: ListIsOld,
}

/// Two are the same file when their path and what the list knew of them are, whichever
/// window's flag they carry.
impl PartialEq for ListedFile {
    fn eq(&self, other: &Self) -> bool {
        (&self.path, self.listed_as) == (&other.path, other.listed_as)
    }
}

impl ListedFile {
    /// The file of `listed`, a row of the list, which a listing found at the row's path and
    /// knew by the row's identity. Only the list makes a row, so the path and the identity are
    /// always the row's own. A refusal raises `list_is_old`, the flag of the window whose list
    /// it is. Only `List::listed_file` and the tests make one, as only the list knows whether a
    /// listing has checked its entries.
    pub(crate) fn new(listed: crate::model::list::ListedIdentity, list_is_old: &ListIsOld) -> Self {
        ListedFile {
            listed_as: ListedAs::Listed(listed.identity()),
            path: listed.path().to_path_buf(),
            list_is_old: list_is_old.clone(),
        }
    }

    /// The file that the info panel read, at the path of `read`, for the save of an edit of it,
    /// known by the identity that the look before the read found, as `listed`, the list's row
    /// of that path, judges it. Where the list has checked its entries and knows the file by
    /// none on its disk, as on a FAT card, the file is known by none, as such a file system may
    /// make up another identity at each look. A look that could not tell, as on a share that
    /// dropped, takes the identity the list gives the file, so that the edit is checked against
    /// the file the list showed. Every other file keeps the identity read: a file not listed
    /// yet, which has none from the list, and a file that Glimt wrote anew since the listing,
    /// on a disk that keeps inodes (#348). A refusal raises `list_is_old`, the flag of the
    /// window whose list showed it. What the list knows of its entries is judged when the edit
    /// is saved (`write_sidecars`), not kept from the read, because the list may have been
    /// checked or replaced since. Returns `None` when `listed` is the row of another path, which
    /// tells nothing of this file: the read is then judged by its own row when it is read again.
    pub(crate) fn read_for_an_edit(
        read: IdentityRead,
        listed: crate::model::list::ListedIdentity,
        list_is_old: &ListIsOld,
    ) -> Option<Self> {
        use crate::model::list::IdentityInTheList;
        if listed.path() != read.path {
            return None;
        }
        let identity = match (read.found, listed.in_the_list()) {
            (_, IdentityInTheList::NoneOnThisDisk) => None,
            (FoundAtRead::CannotTell, _) => listed.identity(),
            (FoundAtRead::Known(identity), _) => identity,
        };
        Some(ListedFile {
            path: read.path,
            listed_as: ListedAs::Listed(identity),
            list_is_old: list_is_old.clone(),
        })
    }

    /// The file at `path`, an entry of a list's file that no listing has checked yet (a saved
    /// list's row, a collection's entry), in the list whose flag is `list_is_old`. It never
    /// passes `check`.
    pub(crate) fn unchecked_entry(path: PathBuf, list_is_old: &ListIsOld) -> Self {
        ListedFile {
            path,
            listed_as: ListedAs::UncheckedEntry,
            list_is_old: list_is_old.clone(),
        }
    }

    /// This file as the list knows it at its name, by `listed`, the list's row of its path. It
    /// takes the listing's identity, as the file of a checked list does, also where the listing
    /// knows it by none on its disk. Where Glimt wrote the file anew since the listing, it keeps
    /// an identity of its own, as its disk keeps inodes (#348), and so it does where no listing
    /// has given the file an identity yet, as its disk is not known. Returns `None` when the file
    /// was known by an identity of its own (the one the info panel's read looked up) and the
    /// listing found another file at the name: a write of what was read of the one would else
    /// land on the other (#332). Returns `None` too when `listed` is the row of another path,
    /// which tells nothing of this file.
    pub(crate) fn settled_on(&self, listed: crate::model::list::ListedIdentity) -> Option<Self> {
        use crate::model::list::IdentityInTheList;
        if listed.path() != self.path {
            return None;
        }
        let own = self.identity();
        let settled = match listed.in_the_list() {
            IdentityInTheList::Known(_) if is_another_file(own, listed.identity()) => return None,
            IdentityInTheList::Known(_) | IdentityInTheList::NoneOnThisDisk => listed.identity(),
            IdentityInTheList::ForgottenUntilListed | IdentityInTheList::NotListedYet => own,
        };
        Some(ListedFile {
            listed_as: ListedAs::Listed(settled),
            ..self.clone()
        })
    }

    /// This file at its new place `path` after a rename, with what the list knew of it kept.
    /// The path is the caller's: the new name that a job of the window reported it moved the
    /// file to (Rename Many's waiting writes, the info panel's edit after a Move). A file that
    /// the list knows by no identity then passes `check` at that name with no look, so no other
    /// path may be given here.
    pub(crate) fn moved_to(&self, path: PathBuf) -> Self {
        ListedFile {
            path,
            ..self.clone()
        }
    }

    /// A file that was not picked in the list, so no identity tells it apart, for the reason
    /// given at the call (`Unlisted`).
    pub(crate) fn not_from_the_list(path: PathBuf, _reason: Unlisted) -> Self {
        ListedFile {
            path,
            listed_as: ListedAs::Listed(None),
            list_is_old: ListIsOld::default(),
        }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Returns the identity the listing gave the file, or `None` when it is not known or no
    /// listing has checked the entry.
    pub(crate) fn identity(&self) -> Identity {
        match self.listed_as {
            ListedAs::Listed(identity) => identity,
            ListedAs::UncheckedEntry => None,
        }
    }

    /// Refuses to change the file when another file has taken its name since the list showed
    /// it: another window's Rename Many, or another program, swapped or shifted the names. What
    /// the user meant for one photo (a keyword, stars, a delete) would else go to the other. The
    /// window whose list showed it is then told to read its folder again (`ListIsOld`). A file
    /// that is gone is left to the operation, which tells that itself. It waits for the disk, so
    /// it is called in the thread that makes the change, right before it.
    /// shortcut: a file deleted and another made under its name may get the freed inode and
    /// pass; the size and time of the listing would tell them apart, but cost a look at every
    /// file.
    /// An entry that no listing has checked is refused without a look. No file may be there,
    /// or a folder, or a file that came after the list was saved, and a mark set on the name
    /// would go to the next file that takes it.
    pub(crate) fn check(&self) -> std::io::Result<Checked<'_>> {
        match self.listed_as {
            ListedAs::Listed(identity) => {
                is_still_the_file(&self.path, KnownAs::listed(identity, &self.list_is_old))
            }
            ListedAs::UncheckedEntry => Err(std::io::Error::other(crate::support::lang::tr(
                "Still working on these files: try again in a moment",
            ))),
        }
    }
}

/// Why a file is given as a path alone, with no identity from a list
/// (`ListedFile::not_from_the_list`).
pub(crate) enum Unlisted {
    /// A photo that a Lightroom catalog names by its path.
    Lightroom,
    /// A file that an Undo put back, which it has fingerprints of its own of.
    Undo,
    /// A file whose marks an Undo puts back (`Marks::restore`).
    #[cfg(feature = "marks")]
    MarksPutBack,
    /// A file a test made itself.
    #[cfg(test)]
    Test,
}

/// The identity of a file as the look before the info panel's read found it
/// (`IdentityRead::looked_up`), in the thread that read it, with the path it looked at: the
/// identity of what was at the name, none when nothing was there, or that the look could not
/// tell. Only that look makes one. At the answer, the list's row of the path judges it
/// (`ListedFile::read_for_an_edit`), so an edit of the file is saved with the identity its read
/// found, or the list's where the read could not tell, or none where the list knows the file by
/// none on its disk.
pub(crate) struct IdentityRead {
    path: PathBuf,
    found: FoundAtRead,
}

/// What the look before the info panel's read found at the file's name.
#[derive(Clone, Copy)]
enum FoundAtRead {
    /// The identity of what is at the name, as its folder entry gives it, or `None` when
    /// nothing is there.
    Known(Identity),
    /// The look failed otherwise, as on a share that dropped for a moment, so it cannot tell.
    CannotTell,
}

impl IdentityRead {
    /// Looks up the identity of the file at `path`, as `identity_of` does, and keeps a look that
    /// failed apart from one that found nothing. It waits for the disk, so it is called in the
    /// thread that reads the file.
    pub(crate) fn looked_up(path: &Path) -> IdentityRead {
        let found = match look_at(path) {
            Look::There(meta, _) => FoundAtRead::Known(identity_from_metadata(path, &meta)),
            Look::Gone(_) => FoundAtRead::Known(None),
            Look::CannotTell(..) => FoundAtRead::CannotTell,
        };
        IdentityRead {
            path: path.to_path_buf(),
            found,
        }
    }

    /// The identity `identity` of the file at `path` in a test, which stands in for the reader.
    #[cfg(test)]
    pub(crate) fn in_a_test(path: PathBuf, identity: Identity) -> IdentityRead {
        IdentityRead {
            path,
            found: FoundAtRead::Known(identity),
        }
    }
}

/// What the list knew of a file it showed, when the file was picked.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ListedAs {
    /// A file that a listing found, with the identity the listing gave it.
    Listed(Identity),
    /// An entry of a list's file that no listing has checked yet
    /// (`List::has_unchecked_entries`): a saved list's row or a collection's entry.
    UncheckedEntry,
}

/// What a file was known by, for `is_still_the_file`: the inode its folder listed, and its
/// fingerprint when it was picked before a wait or read for a save. Either may be unknown.
/// With the inode comes the flag of the window whose list it is (`ListIsOld`).
#[derive(Clone, Copy)]
pub(crate) struct KnownAs<'a> {
    fingerprint: Option<FileFingerprint>,
    /// How the fingerprint is compared with the file's fingerprint now.
    compared: Compared,
    listed: Identity,
    list_is_old: Option<&'a ListIsOld>,
}

impl<'a> KnownAs<'a> {
    /// A file known by the fingerprint it had when it was read or picked.
    pub(crate) fn fingerprint(fingerprint: FileFingerprint) -> KnownAs<'a> {
        KnownAs {
            fingerprint: Some(fingerprint),
            compared: Compared::Whole,
            listed: None,
            list_is_old: None,
        }
    }

    /// A file known by the size and time of the fingerprint it had before a reboot: a Rename
    /// Many's plan, read again at the next start. A share, a FUSE mount or a card reader may have
    /// come back with another device number, so the device is left out. The time is compared to
    /// the nanosecond, as a rename keeps it and a file system gives the same file the same time
    /// again after a reboot.
    pub(crate) fn size_and_time((_, size, time): FileFingerprint) -> KnownAs<'a> {
        KnownAs {
            fingerprint: Some((None, size, time)),
            compared: Compared::WithoutDevice,
            listed: None,
            list_is_old: None,
        }
    }

    /// A file known only by the inode its folder listed, in the list whose flag is
    /// `list_is_old`.
    fn listed(identity: Identity, list_is_old: &'a ListIsOld) -> KnownAs<'a> {
        KnownAs {
            fingerprint: None,
            compared: Compared::Whole,
            listed: identity,
            list_is_old: Some(list_is_old),
        }
    }
}

/// How `is_still_the_file` compares a fingerprint with the file's fingerprint now.
#[derive(Clone, Copy)]
enum Compared {
    /// The device, size and time, each to the last digit (`same_fingerprint`).
    Whole,
    /// The size and time to the nanosecond, without the device (`KnownAs::size_and_time`).
    WithoutDevice,
}

/// The identity that the list knew each picked file by, in the order of the files, and the
/// flag of that list's window (`ListIsOld`).
type Listed = (Vec<Identity>, ListIsOld);

/// The files that a search found to be copies of a picked file and that stay, each with the
/// fingerprint of the file read through it as the search saw it, or `None` when it had none
/// (Find Duplicates' unchecked files of a group).
pub(crate) type KeptBeside = Vec<(PathBuf, Option<FileFingerprint>)>;

/// What a search saw of the files it found (Find Duplicates), for an act on them after a
/// question: the fingerprint of each file's name, and for each picked file the files kept
/// beside it. The act leaves out a file that changed since, and a file whose kept copy
/// changed, as the picked file may then be the last copy of the original.
#[derive(Default)]
pub(crate) struct AsSeen {
    pub(crate) names: std::collections::HashMap<PathBuf, FileFingerprint>,
    pub(crate) kept_beside: std::collections::HashMap<PathBuf, std::sync::Arc<KeptBeside>>,
}

/// Files the user picked before a wait: a confirmation, a prompt or the file chooser. Their
/// fingerprints are taken in a thread of their own while the user waits, as 500,000 files on a
/// share would hold the window. The act runs in a thread too, and it leaves alone each file that
/// is no longer the one picked (`PickedFingerprints::still_the_one_picked`), because another
/// program or window may have given its name to another photo meanwhile. A delete, trash, move
/// or rename of files picked earlier takes this type, never bare paths, so none can act by name
/// alone. The paths are kept once, and shared with the thread that takes their fingerprints, as
/// 500,000 of them take tens of megabytes.
pub(crate) struct PickedFiles {
    paths: std::sync::Arc<Vec<PathBuf>>,
    /// The inode that the folder listed for each file picked in the list, in the order of
    /// `paths`, which a file swapped before the question (and so before its fingerprint) is
    /// told by. It is empty for files not picked in the list.
    listed: Vec<Identity>,
    /// The flag of the window whose list showed the files (`ListIsOld`).
    list_is_old: ListIsOld,
    fingerprints: crate::support::threads::Receiving<Option<Picked>>,
    /// The files kept beside each picked file, which the act looks at too (`AsSeen`).
    kept_beside: std::collections::HashMap<PathBuf, std::sync::Arc<KeptBeside>>,
    /// How long the act waits for each next fingerprint: `FINGERPRINT_WAIT`, or less in a test
    /// of a file that never answers.
    wait: std::time::Duration,
}

impl PickedFiles {
    /// In a test, the act gives up on a file that does not answer after `wait`.
    #[cfg(test)]
    pub(crate) fn given_up_after(self, wait: std::time::Duration) -> PickedFiles {
        PickedFiles { wait, ..self }
    }

    /// Starts taking the fingerprints of the files `paths`, picked now, none of them from the
    /// list.
    pub(crate) fn new(paths: Vec<PathBuf>) -> PickedFiles {
        PickedFiles::taken_in_background(paths, Listed::default())
    }

    /// Starts taking the fingerprints of the files `files`, picked now in the list, which keep
    /// the inodes the list knew them by, and the flag of that list's window.
    pub(crate) fn listed(files: Vec<ListedFile>) -> PickedFiles {
        let (paths, listed) = paths_and_identities(files);
        PickedFiles::taken_in_background(paths, listed)
    }

    /// The files `files`, picked now in the list, with what a search saw of them when it found
    /// them (Find Duplicates). A file changed since, or one the search has no fingerprint of, is
    /// left alone, as it may no longer be what the search found. So is one whose kept copy
    /// changed (`AsSeen`), looked at in the act's thread, after the question.
    pub(crate) fn listed_as_seen(files: Vec<ListedFile>, seen: &AsSeen) -> PickedFiles {
        let (paths, listed) = paths_and_identities(files);
        let fingerprints = paths
            .iter()
            .map(|path| seen.names.get(path).copied())
            .collect();
        let kept_beside = (paths.iter())
            .filter_map(|path| Some((path.clone(), seen.kept_beside.get(path)?.clone())))
            .collect();
        PickedFiles {
            kept_beside,
            ..PickedFiles::with_fingerprints(paths, listed, fingerprints)
        }
    }

    /// The files of `recorded`, with the fingerprints Glimt noted after its own operation on
    /// them. An Undo gives them, so that it leaves alone a file another program put at the name.
    pub(crate) fn recorded(recorded: Vec<(PathBuf, FileFingerprint)>) -> PickedFiles {
        let (paths, fingerprints): (Vec<PathBuf>, Vec<Option<FileFingerprint>>) = (recorded
            .into_iter())
        .map(|(path, f)| (path, Some(f)))
        .unzip();
        PickedFiles::with_fingerprints(paths, Listed::default(), fingerprints)
    }

    /// The files `paths`, with their identities `listed`, and the `fingerprints` known of them
    /// already, in their order.
    fn with_fingerprints(
        paths: Vec<PathBuf>,
        (listed, list_is_old): Listed,
        fingerprints: Vec<Option<FileFingerprint>>,
    ) -> PickedFiles {
        let (tx, rx) = std::sync::mpsc::channel();
        for fingerprint in fingerprints {
            let _ = tx.send(fingerprint.map(Picked::File));
        }
        PickedFiles {
            paths: std::sync::Arc::new(paths),
            listed,
            list_is_old,
            fingerprints: crate::support::threads::Receiving::of(rx),
            kept_beside: Default::default(),
            wait: FINGERPRINT_WAIT,
        }
    }

    /// Starts taking the fingerprints of `paths`, in their order, each with whether it is a file
    /// or a folder (`Picked`), in a thread of its own, which shares the paths. `listed` are their
    /// identities in the list.
    /// It shows no busy pointer, as the user does not wait for it while a dialog is open, and a
    /// file on a share that stopped answering would keep it on for good.
    fn taken_in_background(paths: Vec<PathBuf>, (listed, list_is_old): Listed) -> PickedFiles {
        let (tx, rx) = std::sync::mpsc::channel();
        let paths = std::sync::Arc::new(paths);
        let taken = paths.clone();
        threads::spawn(Busy::NoPointer(Unwaited::LookUp), move || {
            for path in taken.iter() {
                // Once nobody waits for them, the rest are not taken.
                if tx.send(picked_fingerprint(path)).is_err() {
                    break;
                }
            }
        });
        PickedFiles {
            paths,
            listed,
            list_is_old,
            fingerprints: crate::support::threads::Receiving::of(rx),
            kept_beside: Default::default(),
            wait: FINGERPRINT_WAIT,
        }
    }

    /// The files picked.
    pub(crate) fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    /// Waits for the fingerprints, at most `FINGERPRINT_WAIT` for each next one, in the thread
    /// that acts on the files, never the window's. Returns the files picked and their
    /// fingerprints. A file whose fingerprint did not come in time has none, and counts as
    /// changed.
    pub(crate) fn wait_for_fingerprints(mut self) -> (Vec<PathBuf>, PickedFingerprints) {
        use crate::support::threads::Took;
        let mut taken = std::collections::HashMap::with_capacity(self.paths.len());
        for (k, path) in self.paths.iter().enumerate() {
            match self.fingerprints.wait_next(self.wait) {
                Took::Answer(Some(fingerprint)) => {
                    let listed = self.listed.get(k).copied().flatten();
                    taken.insert(path.clone(), (fingerprint, listed));
                }
                Took::Answer(None) => {}
                Took::Nothing | Took::Gone => break,
            }
        }
        let fingerprints = PickedFingerprints {
            taken,
            list_is_old: self.list_is_old,
            kept_beside: self.kept_beside,
        };
        // The thread that took them has let go of the paths once it sent the last one, or it
        // is about to, and only then are they copied.
        (std::sync::Arc::unwrap_or_clone(self.paths), fingerprints)
    }

    /// In a test, waits until the fingerprints are taken, so that a change made after it is one
    /// made while the question was open.
    #[cfg(test)]
    pub(crate) fn wait_until_taken(&mut self) {
        use crate::support::threads::Took;
        let (tx, rx) = std::sync::mpsc::channel();
        for _ in self.paths.iter() {
            if let Took::Answer(fingerprint) = self.fingerprints.wait_next(FINGERPRINT_WAIT) {
                let _ = tx.send(fingerprint);
            }
        }
        self.fingerprints = crate::support::threads::Receiving::of(rx);
    }
}

/// The fingerprints of files picked before a wait, as `PickedFiles::wait_for_fingerprints`
/// took them, each with the identity its list knew it by.
pub(crate) struct PickedFingerprints {
    taken: std::collections::HashMap<PathBuf, (Picked, Identity)>,
    list_is_old: ListIsOld,
    /// The files kept beside each picked file (`AsSeen`).
    kept_beside: std::collections::HashMap<PathBuf, std::sync::Arc<KeptBeside>>,
}

impl PickedFingerprints {
    /// Returns the fingerprint that the file at `path` had when it was picked. Returns `None`
    /// when it was not taken in time, or nothing was there.
    pub(crate) fn picked_as(&self, path: &Path) -> Option<FileFingerprint> {
        self.taken.get(path).map(|(picked, _)| picked.fingerprint())
    }

    /// Returns the files kept beside the picked file at `path`, as the search saw them
    /// (`AsSeen`), or `None` when it was not picked with any.
    pub(crate) fn kept_beside(&self, path: &Path) -> Option<std::sync::Arc<KeptBeside>> {
        self.kept_beside.get(path).cloned()
    }

    /// Looks whether the file at `path` is still the one picked there, and the files kept
    /// beside it as the search saw them (`AsSeen`). Returns the error to tell when it is not:
    /// another file has its name, it was written since, it is gone, its fingerprint did not come
    /// in time, or a file kept beside it changed. Returns the proof that an act may change it.
    pub(crate) fn still_the_one_picked<'a>(&self, path: &'a Path) -> std::io::Result<Checked<'a>> {
        self.still_the_file_picked(path)?;
        let kept = self.kept_beside.get(path).map_or(&[][..], |kept| &kept[..]);
        match are_as_seen(kept) {
            true => Ok(Checked { path }),
            false => Err(std::io::Error::other(crate::support::lang::tr(
                "another file of its group changed after the search",
            ))),
        }
    }

    /// Looks whether the file at `path` is still the one picked there, as
    /// `still_the_one_picked` does, without the files kept beside it.
    fn still_the_file_picked(&self, path: &Path) -> std::io::Result<()> {
        let (picked, listed) = match *self.taken.get(path).ok_or_else(changed_meanwhile)? {
            (Picked::Folder(picked), _) => {
                // A file at the name now is not the folder picked, whatever its inode or time.
                // Files need no such look, as a folder's size and time never pass for a file's.
                // A failed look is judged by the look below.
                if let Ok(meta) = look(path, false)
                    && !meta.is_dir()
                {
                    return Err(changed_meanwhile());
                }
                let keeps_inodes = disk_facts(path).inodes_last();
                return is_still_the_folder(path, picked, keeps_inodes, &self.list_is_old);
            }
            (Picked::File(picked), listed) => (picked, listed),
        };
        let known = KnownAs {
            fingerprint: Some(picked),
            compared: Compared::Whole,
            listed,
            list_is_old: Some(&self.list_is_old),
        };
        is_still_the_file(path, known).map(|_| ())
    }
}

/// What a name held when it was picked, with its fingerprint, as the look at it said. A folder is
/// told apart by its inode or its time (`is_still_the_folder`), not by its size, which changes
/// with every file put into it. The kind comes from the look itself, so that no caller states it,
/// and none can state it wrong.
#[derive(Clone, Copy)]
enum Picked {
    File(FileFingerprint),
    Folder(FileFingerprint),
}

impl Picked {
    /// Returns the fingerprint taken of the file or folder.
    fn fingerprint(self) -> FileFingerprint {
        match self {
            Picked::File(fingerprint) | Picked::Folder(fingerprint) => fingerprint,
        }
    }
}

/// The one way `rename_never_over` renames a file or folder, chosen from what the probe found
/// its file system can do (`RenameFacts`), never from the error of one call (#326).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// renameat2 with RENAME_NOREPLACE, in one step that never replaces a file.
    NoReplace,
    /// A hard link, which never replaces a file, and then the old name unlinked.
    LinkUnlink,
    /// A plain rename after a look that found nothing at the new name: the limit decided in
    /// docs/adr/0010.
    PlainRename,
    /// The probe could not be made: in one step, and where the file system cannot, by a link
    /// and an unlink, never by a plain rename.
    Untold,
}

impl Way {
    /// Returns the way to rename a folder (`is_folder`) or file on a file system of which the
    /// probe found `facts`, or `None` when it could not be made.
    fn chosen(facts: Option<RenameFacts>, is_folder: bool) -> Way {
        let Some(facts) = facts else {
            return Way::Untold;
        };
        match (facts.way, is_folder) {
            (ProbedWay::NoReplace, _) => Way::NoReplace,
            (ProbedWay::Links, false) => Way::LinkUnlink,
            // A folder cannot be linked.
            (ProbedWay::Links, true) | (ProbedWay::Neither, _) => Way::PlainRename,
        }
    }
}

/// What a probe with names of Glimt's own found that a file system can do when it renames
/// (`probe_renames`), once per mount and run (`rename_facts`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct RenameFacts {
    way: ProbedWay,
    case: Case,
}

/// The way of renaming never over a file that a file system offers, the first one the probe
/// found to work.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ProbedWay {
    /// renameat2 with RENAME_NOREPLACE onto a free name.
    NoReplace,
    /// Hard links, without RENAME_NOREPLACE.
    Links,
    /// Neither, as on rclone, s3fs and MTP.
    Neither,
}

/// Whether a file system finds a name under another case (FAT, rclone with
/// --vfs-case-insensitive, a share of a Mac's disk).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Case {
    Folds,
    Kept,
}

/// A mount, as the probes of renames are kept by (`rename_facts`): its device and the id of
/// the mount (`mount_id`). A device's number alone is given to the next FUSE, NFS or cifs
/// mount once one is unmounted, which then took the facts of the one before.
#[derive(Clone, Copy, Debug, PartialEq)]
struct MountKey {
    dev: u64,
    mount: Option<u64>,
}

impl MountKey {
    /// Returns the mount of the name `path`, which `meta` is a look at.
    fn of(path: &Path, meta: &std::fs::Metadata) -> MountKey {
        use std::os::unix::fs::MetadataExt;
        MountKey {
            dev: meta.dev(),
            mount: mount_id(path),
        }
    }
}

/// What the answers that a probe's facts rest on were (`probe_renames`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum ProbeRests {
    /// Each answer said what the file system can do.
    OnSureAnswers,
    /// A link or a look answered EIO, which rclone answers for what it cannot do, but sshfs or
    /// a soft NFS mount also for a moment without the server.
    OnAnEio,
}

/// What the probe of a mount found (`known_or_probed`).
#[derive(Clone, Copy, Debug)]
enum Probed {
    Found(RenameFacts),
    /// Facts that rest on an EIO, found by one probe: they are used for that rename, and kept
    /// only when the next probe finds them again.
    OnceByAnEio(RenameFacts),
    /// The probe failed at this time, and is made again no sooner than a minute later.
    FailedAt(std::time::Instant),
}

/// How the two renames of a folder through a hidden name ended (`rename_through`).
pub(crate) enum Through {
    /// At its new name, or at its old one: the outcome of its first rename, which failed, or a
    /// second rename that failed with the folder put back, which is surely not done.
    Ended(Stepped<Renamed>),
    /// At the hidden name, after the second rename failed with this error and the way back
    /// failed too, or its name may not be on disk yet.
    LeftHidden(StepError),
}

/// What a name of Glimt's own that `remove_own_path` removes may hold.
#[derive(Clone, Copy)]
enum OwnName {
    /// A file or a folder, which goes with all in it.
    FileOrFolder,
    /// Only a file, such as a probe's name (`probe_renames`), which other programs may also give
    /// a folder of theirs.
    File,
}

/// A write queued for a `start_ordered_worker` thread.
pub type QueuedWrite = Box<dyn FnOnce() + Send>;

/// What is known about the disk that a path is on, from the type of its file system in the
/// mount table, by one table of types (`has_lasting_inodes`). Only file_io makes it:
/// `disk_facts` with the type udev found on a disk through FUSE, and
/// `forget_passing_identities` for a listing with the mount's own type, "fuseblk".
#[derive(Clone, Copy)]
pub(crate) struct DiskFacts {
    inodes: Inodes,
}

impl DiskFacts {
    /// Returns the facts of a file system of type `kind`, as the mount table or udev names it.
    /// A `kind` of `None` means that the type could not be read, because the mount table could
    /// not be read or holds no mount for the path.
    fn of_type(kind: Option<&str>) -> Self {
        let inodes = match kind {
            Some(kind) if has_lasting_inodes(kind) => Inodes::Last,
            Some(_) => Inodes::MayChange,
            None => Inodes::NotKnown,
        };
        DiskFacts { inodes }
    }

    /// Returns whether the file system keeps a file's inode for as long as the file is there,
    /// and gives its folder entries the inode the file has. A file system whose type could not
    /// be read counts as one that does not.
    pub(crate) fn inodes_last(self) -> bool {
        match self.inodes {
            Inodes::Last => true,
            Inodes::MayChange | Inodes::NotKnown => false,
        }
    }
}

/// Whether the listing of a name's folder holds the name as it is spelt. On a file system that
/// ignores case, a look at sub finds the folder Sub, so only the listing tells which spelling is
/// on disk.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Spelt {
    /// The folder lists the name as it is spelt.
    Exactly,
    /// The folder was read, and does not list it so.
    NotListed,
    /// The folder could not be read.
    CannotTell,
}

impl Spelt {
    /// Returns how the names `listed` of the folder of `path` (`names_in_folder`, `None` when
    /// it could not be read) hold the name of `path`.
    pub(crate) fn among(
        listed: Option<&std::collections::HashSet<std::ffi::OsString>>,
        path: &Path,
    ) -> Spelt {
        match (listed, path.file_name()) {
            (None, _) | (_, None) => Spelt::CannotTell,
            (Some(names), Some(name)) if names.contains(name) => Spelt::Exactly,
            (Some(_), Some(_)) => Spelt::NotListed,
        }
    }
}

/// Whether a file system keeps a file's inode (`has_lasting_inodes`), or whether that cannot be
/// told because its type could not be read.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Inodes {
    Last,
    MayChange,
    NotKnown,
}

/// A line of /proc/self/mountinfo: one mount.
struct Mount<'a> {
    id: &'a [u8],
    /// The id of the mount this one is on.
    parent: &'a [u8],
    /// The device's numbers, as major:minor.
    dev: &'a [u8],
    /// The folder of its file system that it shows: "/" for the whole file system, and a
    /// folder in it for a bind mount of that folder.
    root: &'a [u8],
    /// Where it is mounted, as a path.
    at: PathBuf,
    /// Its file system's type, such as ext4, vfat or fuse.rclone.
    kind: &'a [u8],
    /// What it mounts, such as /dev/sdb1, //nas/photos or a FUSE program's name.
    source: &'a [u8],
    /// Its file system's options, such as btrfs's subvol=/@data.
    options: &'a [u8],
}

/// The text of `unlink_linked`'s error when the old name may be gone and the file may be only
/// under its new one. The error number is not kept in an error made with a text of its own, so
/// this type is what tells `may_have_been_done` that the step may have been done.
#[derive(Debug)]
struct MayBeUnderBothNames(crate::support::format::ShownText);

impl std::fmt::Display for MayBeUnderBothNames {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for MayBeUnderBothNames {}

/// The error of a copy that found the file it opened not to be the file picked at its name
/// (`copy_never_over_until_stopped`): another program put another file at the name, or wrote
/// it, between the look before the copy and the copy's open (#347).
#[derive(Debug)]
struct NotTheFilePicked(crate::support::format::ShownText);

impl std::fmt::Display for NotTheFilePicked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotTheFilePicked {}

/// The error of a write that gave the file its name, after which the sync of its folder failed.
/// The file is there under its name, but the name may not be on the disk yet.
#[derive(Debug)]
struct NamedButNotOnDisk(String);

impl std::fmt::Display for NamedButNotOnDisk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NamedButNotOnDisk {}

/// The failure of a program that makes a step on several files, such as `gio trash`, with what
/// it said. It may have done the step for some of them before it failed, so each counts as a
/// step that may have been done (`may_have_been_done`).
#[derive(Debug)]
struct ProgramFailed(String);

impl std::fmt::Display for ProgramFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ProgramFailed {}

/// The error by which `copy_until_stopped` says that the user's Stop cut a copy short. Only
/// that function makes it, so that no error of a share, numbered or turned into a text of
/// file_io's own by one of its wrappers, is taken for the Stop (`StepError::is_interrupted`).
#[derive(Debug)]
struct StoppedByTheUser;

impl std::fmt::Display for StoppedByTheUser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("stopped")
    }
}

impl std::error::Error for StoppedByTheUser {}

/// Whether files are copied, so the originals stay with their sidecars and marks, or moved, so
/// these leave the old names. One type for every step of a copy or move, from the photo's own to
/// the marks that follow, so that no caller passes a bare `bool` that reads the wrong way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Transfer {
    Copy,
    Move,
}

/// The error of a step on a name: a rename (`rename_never_over`), a move or a copy given its name
/// (`move_never_over`, `copy_never_over` and the functions built on them), or the unlink of a
/// second name (`journal::rename_step`). A share may have done such a step and lost its answer,
/// which only file_io judges (`may_have_been_done`). So only file_io sees the error's number and
/// kind, and the rest of Glimt gets the answers its methods give and the text to tell. Passed on as
/// an `std::io::Error`, it has no number and no kind of a lost answer, and `may_have_been_done`
/// still judges it by the error inside. Where the file is after a step that may have been done is
/// told by `where_the_file_is`, by sure looks at both names, so that no caller looks at one name
/// alone. Before, the callers got the `std::io::Error` itself, and some judged a lost answer their
/// own way, in forms that no search of the source found all of.
#[derive(Debug)]
pub(crate) struct StepError {
    /// The error of the step, as the file system or file_io gave it.
    error: std::io::Error,
    /// The name the step took the file from, by whose file system the error is judged.
    from: PathBuf,
    /// The name the step was taking the file to.
    to: PathBuf,
    /// The proof that a look at `from` after the step found nothing there, when one was made
    /// (`of_a_program`).
    seen_gone: Option<SeenGone>,
}

impl StepError {
    /// Makes the error of a step that was taking the file from `from` to `to` and failed with
    /// `error`. Only the steps of the files folder make one, so that no other error, such as a
    /// look's, is judged as a step's.
    pub(in crate::files) fn new(error: std::io::Error, from: &Path, to: &Path) -> StepError {
        StepError {
            error,
            from: from.to_path_buf(),
            to: to.to_path_buf(),
            seen_gone: None,
        }
    }

    /// Makes the error of a program that was to make the step on `from`, among other files, and
    /// failed saying `said`. Such a program, `gio trash` say, goes on with the other files after
    /// one fails, so each file is judged by a look at its own name. Nothing there is the step
    /// done (`found_nothing`), except on a share, where it may also be a step sent again. The
    /// file still there on a local disk is a step that surely did nothing. A look on a share,
    /// whose cache may still show a name that went, or a look that fails, leaves a step that may
    /// have been done (#308). Before, every file counted as one that may have gone, so the files
    /// that went lost their Undo, and the one that stayed did not get its sidecars back.
    pub(in crate::files) fn of_a_program(said: &str, from: &Path) -> StepError {
        let is_local = || type_of_the_steps_mount(from).is_some_and(|kind| !is_remote(&kind));
        let (error, seen_gone) = match look_at(from) {
            Look::Gone(seen) => (std::io::Error::from_raw_os_error(libc::ENOENT), Some(seen)),
            Look::There(..) if is_local() => (std::io::Error::other(said.to_owned()), None),
            Look::There(..) | Look::CannotTell(..) => {
                (std::io::Error::other(ProgramFailed(said.to_owned())), None)
            }
        };
        StepError {
            seen_gone,
            ..StepError::new(error, from, from)
        }
    }

    /// Makes the error of a step from `from` to `to` for a test, as `new` does.
    #[cfg(test)]
    pub(crate) fn in_a_test(error: std::io::Error, from: &Path, to: &Path) -> StepError {
        StepError::new(error, from, to)
    }

    /// Settles where the file of the failed step is, by sure looks at both of its names
    /// (`where_a_step_left_the_file`).
    pub(crate) fn where_the_file_is(&self) -> StepLeft {
        where_a_step_left_the_file(&self.from, &self.to)
    }

    /// Returns whether the step may have been done all the same (`may_have_been_done`). Only
    /// file_io asks it, where a step's outcome is judged once (`Stepped::judged`).
    fn may_have_been_done(&self) -> bool {
        may_have_been_done(&self.error, &self.from)
    }

    /// Returns whether the step surely did nothing because nothing was at its old name: the
    /// error says that no file was there, and it is no lost answer (`may_have_been_done`).
    pub(crate) fn found_nothing(&self) -> bool {
        let error = step_error_inside(&self.error);
        error.kind() == std::io::ErrorKind::NotFound && !self.may_have_been_done()
    }

    /// Returns whether nothing is at the step's old name now, whoever took the file away: a look
    /// after the step found nothing there, as `is_surely_gone` asks, or the step itself found
    /// nothing (`found_nothing`). On a share the first does not tell that the step was done.
    pub(crate) fn has_nothing_at_its_name(&self) -> bool {
        self.seen_gone.is_some() || self.found_nothing()
    }

    /// Returns whether the step was refused because a file or folder has the new name.
    pub(crate) fn is_name_taken(&self) -> bool {
        self.error.kind() == std::io::ErrorKind::AlreadyExists
    }

    /// Returns whether the rename was refused because the new name is on another file system,
    /// so that the file is to be copied instead.
    pub(crate) fn crosses_devices(&self) -> bool {
        self.error.kind() == std::io::ErrorKind::CrossesDevices
    }

    /// Returns whether the user's Stop cut the step short (`copy_never_over_until_stopped`,
    /// `move_never_over_until_stopped`). That error holds a `StoppedByTheUser`, which nothing else
    /// makes. An EINTR that a share gives, with its number or turned into a text of file_io's own
    /// (`unlink_linked`), is a failure of the step like any other, to be told also when it comes
    /// at the moment of a Stop (#304).
    pub(crate) fn is_interrupted(&self) -> bool {
        (self.error.get_ref()).is_some_and(|inner| inner.is::<StoppedByTheUser>())
    }

    /// Returns whether a copy refused the file it opened, as it was not the file picked at its
    /// name (`copy_never_over_until_stopped`). Nothing was put at the new name then.
    pub(crate) fn is_not_the_file_picked(&self) -> bool {
        (self.error.get_ref()).is_some_and(|inner| inner.is::<NotTheFilePicked>())
    }

    /// Returns whether a name was too long for its file system, so that no file can be there.
    pub(crate) fn is_name_too_long(&self) -> bool {
        self.error.raw_os_error() == Some(libc::ENAMETOOLONG)
    }

    /// Returns the error as it came, for file_io's own steps, which judge it here.
    fn into_io_error(self) -> std::io::Error {
        self.error
    }
}

/// How a delete for good that was done answered (`remove_checked`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum RemoveAnswered {
    /// It answered done.
    Done,
    /// It failed in a way that may have been done, and the name is surely gone
    /// (`done_after_all`).
    AfterAnError,
}

/// How a step on a name ended: done, surely not done, or failed in a way that may have been
/// done all the same, as when a share did the step and lost its answer (`may_have_been_done`).
/// The steps of file_io return it, judged once where the step is made (`Stepped::judged`), so
/// that no caller takes a failure for "not done" by forgetting to ask. Before, the steps
/// returned a `Result` whose error had to be asked, and a caller that did not ask (0.118) undid
/// a step that may have been done. A match on its outcome (`outcome`) names each, never `_`.
/// `F` is what a failure carries: the step's error, and anything its caller needs back with it
/// (`CopyMade::take_its_name`).
#[must_use = "a step that may have been done keeps every name it may still need"]
#[derive(Debug)]
pub(crate) struct Stepped<T, F = StepError>(StepOutcome<T, F>);

/// The outcome of a step, which a caller matches (`Stepped::outcome`). It is no `Stepped`, and
/// none is made of it again, as `Stepped`'s field is file_io's own: so no other module makes a
/// step's judgement up, or gives one outcome as another (#397).
#[derive(Debug)]
pub(crate) enum StepOutcome<T, F = StepError> {
    /// The step was done.
    Done(T),
    /// The file system answered that it did nothing.
    NotDone(F),
    /// A share may have done the step and lost its answer, so the file may be under both names
    /// or only under the new one.
    MaybeDone(F),
}

impl<T, F> Stepped<T, F> {
    /// Returns the outcome of the step, to be matched.
    pub(crate) fn outcome(self) -> StepOutcome<T, F> {
        self.0
    }

    /// Returns the outcome of the step by reference, to be matched.
    pub(crate) fn outcome_ref(&self) -> StepOutcome<&T, &F> {
        match &self.0 {
            StepOutcome::Done(done) => StepOutcome::Done(done),
            StepOutcome::NotDone(e) => StepOutcome::NotDone(e),
            StepOutcome::MaybeDone(e) => StepOutcome::MaybeDone(e),
        }
    }

    /// Returns the step with `f` of what it made, judged as it was.
    pub(crate) fn map<U>(self, f: impl FnOnce(T) -> U) -> Stepped<U, F> {
        Stepped(match self.0 {
            StepOutcome::Done(done) => StepOutcome::Done(f(done)),
            StepOutcome::NotDone(e) => StepOutcome::NotDone(e),
            StepOutcome::MaybeDone(e) => StepOutcome::MaybeDone(e),
        })
    }

    /// Returns the step with `f` of what its failure carries, judged as it was.
    pub(crate) fn map_err<G>(self, f: impl FnOnce(F) -> G) -> Stepped<T, G> {
        Stepped(match self.0 {
            StepOutcome::Done(done) => StepOutcome::Done(done),
            StepOutcome::NotDone(e) => StepOutcome::NotDone(f(e)),
            StepOutcome::MaybeDone(e) => StepOutcome::MaybeDone(f(e)),
        })
    }
}

impl<T> Stepped<T> {
    /// Judges the result of a step of the files folder. An error that may have been done
    /// (`may_have_been_done`) is `MaybeDone`, and any other error is `NotDone`.
    pub(in crate::files) fn judged(result: Result<T, StepError>) -> Stepped<T> {
        match result {
            Ok(done) => Stepped(StepOutcome::Done(done)),
            Err(e) if e.may_have_been_done() => Stepped(StepOutcome::MaybeDone(e)),
            Err(e) => Stepped(StepOutcome::NotDone(e)),
        }
    }

    /// Judges the error `e` of a look made right before a step from `from` to `to`, which was not
    /// tried then, as the step's own error. A NotFound on a share, or a lost answer, may mean
    /// that the file has gone from `from` all the same (`may_have_been_done`).
    pub(crate) fn of_a_look_before(e: std::io::Error, from: &Path, to: &Path) -> Stepped<T> {
        Stepped::judged(Err(StepError::new(e, from, to)))
    }

    /// Judges the result of a step that a test made up, as `judged` does.
    #[cfg(test)]
    pub(crate) fn judged_in_a_test(result: Result<T, StepError>) -> Stepped<T> {
        Stepped::judged(result)
    }

    /// Returns a step that a test made fail with `e`, as surely not done (the marks file's move).
    #[cfg(all(test, feature = "marks"))]
    pub(crate) fn not_done_in_a_test(e: StepError) -> Stepped<T> {
        Stepped(StepOutcome::NotDone(e))
    }

    /// Returns what a step that was done gave, for a test, and panics otherwise.
    #[cfg(test)]
    #[track_caller]
    pub(crate) fn done_in_a_test(self) -> T {
        match self.0 {
            StepOutcome::Done(done) => done,
            StepOutcome::NotDone(e) => panic!("not done: {e}"),
            StepOutcome::MaybeDone(e) => panic!("may have been done: {e}"),
        }
    }

    /// Returns the error of a step that failed, for a test, and panics when it was done. The
    /// step's own judgement is left out, as a test asks it with a match.
    #[cfg(test)]
    #[track_caller]
    pub(crate) fn failed_in_a_test(self) -> StepError {
        match self.0 {
            StepOutcome::Done(_) => panic!("done"),
            StepOutcome::NotDone(e) | StepOutcome::MaybeDone(e) => e,
        }
    }

    /// Returns whether the step failed, for a test.
    #[cfg(test)]
    pub(crate) fn has_failed_in_a_test(&self) -> bool {
        match self.0 {
            StepOutcome::Done(_) => false,
            StepOutcome::NotDone(_) | StepOutcome::MaybeDone(_) => true,
        }
    }
}

impl Stepped<std::convert::Infallible> {
    /// Returns the error of a step that cannot have been done without a failure, such as one
    /// file of a trash's batch (`trash::trash`), with how it failed.
    pub(crate) fn failure(&self) -> (&StepError, StepFailed) {
        match &self.0 {
            StepOutcome::Done(never) => match *never {},
            StepOutcome::NotDone(e) => (e, StepFailed::SurelyNot),
            StepOutcome::MaybeDone(e) => (e, StepFailed::MayHaveBeenDone),
        }
    }

    /// Returns the error of such a step, as `failure` does, as its own.
    pub(crate) fn into_failure(self) -> (StepError, StepFailed) {
        match self.0 {
            StepOutcome::Done(never) => match never {},
            StepOutcome::NotDone(e) => (e, StepFailed::SurelyNot),
            StepOutcome::MaybeDone(e) => (e, StepFailed::MayHaveBeenDone),
        }
    }
}

impl std::fmt::Display for StepError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.error.fmt(f)
    }
}

impl std::error::Error for StepError {}

impl From<StepError> for std::io::Error {
    /// Passes the error of a step on as an `std::io::Error` with no number, so that no caller
    /// judges it by its number. Its kind is `AlreadyExists` when the new name is taken, which a
    /// caller tries another name for (Crop's copy, a .trashinfo), and `Other` otherwise. A link
    /// on NFS that was done and sent again answers so too, and `rename_never_over` takes it for
    /// done when the new name opens as the file.
    /// `may_have_been_done` judges it by the error inside (`step_error_inside`).
    fn from(error: StepError) -> std::io::Error {
        let kind = match error.is_name_taken() {
            true => std::io::ErrorKind::AlreadyExists,
            false => std::io::ErrorKind::Other,
        };
        std::io::Error::new(kind, error)
    }
}

/// The proof that an act may change the file at a name: delete it, move it to the trash, move
/// it or rename it. A look right before the act made it
/// (`PickedFingerprints::still_the_one_picked`, `is_still_the_file`, `ListedFile::check`,
/// `still_as_fingerprinted`), which found that the name still holds the file picked or read.
/// Or the act names why it needs no look of its own, by a token that only the module of that
/// reason makes (`Checked::sidecar_found`, `step_of_a_plan`, `in_the_trash`, `put_aside`,
/// `noted_aside`, `old_marks_file`), or file_io made the name itself (a
/// temporary name that `write_beside` hands its caller). Each act takes the name it changes as
/// this proof, so that no act goes without one, and the look is of the very name the act changes.
pub(crate) struct Checked<'a> {
    path: &'a Path,
}

impl<'a> Checked<'a> {
    /// A sidecar that the act found right then beside its photo, or put at a new name itself, as
    /// only xmp.rs names one (`xmp::FoundSidecar`), and so did not pick before a wait.
    pub(crate) fn sidecar_found(found: &'a crate::metadata::xmp::FoundSidecar) -> Checked<'a> {
        Checked { path: found.path() }
    }

    /// The old name of a step of a plan, whose records judge the file, as only the plan names one
    /// (`journal::PlanStep`): a swap's hidden name, a step that Rename Many undoes, or one put
    /// right at a start.
    pub(crate) fn step_of_a_plan(step: crate::files::journal::PlanStep<'a>) -> Checked<'a> {
        Checked { path: step.path() }
    }

    /// A name in the trash, as only the trash names one (`trash::InTheTrash`): a file that
    /// `trash::trash` takes there by hand, which its caller gave it as a `Checked`, a file in the
    /// trash, which Undo takes back, or one it puts back there.
    pub(crate) fn in_the_trash(entry: crate::files::trash::InTheTrash<'a>) -> Checked<'a> {
        Checked { path: entry.path() }
    }

    /// A sidecar that the act itself put aside under a hidden name (`put_aside`), which it gives
    /// back or removes once the act is done.
    pub(crate) fn put_aside(aside: &'a PutAside) -> Checked<'a> {
        Checked {
            path: &aside.hidden,
        }
    }

    /// A sidecar that a delete for good put aside under a hidden name, as its log notes it, which
    /// only the log's reader names (`journal::NotedAside`): the next start gives it back or
    /// removes it.
    pub(crate) fn noted_aside(noted: crate::files::journal::NotedAside<'a>) -> Checked<'a> {
        Checked { path: noted.path() }
    }

    /// The marks file of Glimt 0.95 or older, at its old name, as only marks.rs names it
    /// (`marks::OldMarksFile`), which is moved to the new place of Glimt's own marks file.
    #[cfg(feature = "marks")]
    pub(crate) fn old_marks_file(file: crate::metadata::marks::OldMarksFile<'a>) -> Checked<'a> {
        Checked { path: file.path() }
    }

    /// The name at `path` in a test, which acts on files it made itself.
    #[cfg(test)]
    pub(crate) fn in_a_test(path: &'a Path) -> Checked<'a> {
        Checked { path }
    }

    /// The name that was looked at, or that needs no look.
    pub(crate) fn path(&self) -> &'a Path {
        self.path
    }
}

/// A sidecar that an act put aside under a hidden name beside it (`put_aside`), so that a file
/// can take its photo's name without it. Only `put_aside` makes one, so the act that put the
/// sidecar aside is the only one that gives it back or removes it by this proof
/// (`Checked::put_aside`).
#[derive(Clone, Debug)]
pub(crate) struct PutAside {
    hidden: PathBuf,
}

impl PutAside {
    /// Returns the hidden name that the sidecar was put aside at.
    pub(crate) fn hidden(&self) -> &Path {
        &self.hidden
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
    /// Removes the second name of the file, which stays under the other name, for good: the
    /// opens found it to be the very file that stays (`remove_checked`).
    pub(crate) fn remove_second_name(self) -> std::io::Result<()> {
        remove_unsettled(Checked { path: self.second })
    }
}

/// A rename done: a file given its new name by `rename_never_over`, or by a step built on it
/// (`move_never_over`, `journal::rename_step`). One rename is one step, so a power cut leaves the
/// old name or the new one, but a later step that counts on the new name (an unlink, a log removed)
/// needs it on disk with its folder first. So each rename is handed to the folder's sync:
/// `sync_folder_of`, a `PendingSync` that syncs the folder of a batch once, or `stands_alone` with
/// the reason no later step counts on it.
#[must_use = "a rename is synced with its folder (sync_folder_of, PendingSync::add) or said to \
              stand alone (stands_alone)"]
#[derive(Debug)]
pub(crate) struct Renamed(());

impl Renamed {
    /// Finishes a step whose file is under both names by removing the second name, which
    /// `same` proves is one (`journal::rename_step`). An unlink is a change of names too, which
    /// later steps count on as on a rename.
    pub(crate) fn by_removing_second_name(same: SameFile<'_>) -> std::io::Result<Renamed> {
        same.remove_second_name().map(|()| Renamed(()))
    }

    /// Syncs the folder of `path`, the new name, so the rename is on disk before the steps that
    /// count on it.
    pub(crate) fn sync_folder_of(self, path: &Path) -> std::io::Result<()> {
        sync_folder_of(path)
    }

    /// Leaves the rename unsynced, as no later step counts on it, for the reason given.
    pub(crate) fn stands_alone(self, _because: StandsAlone) {}

    /// Leaves a rename of a test unsynced, as the test counts on no power cut.
    #[cfg(test)]
    pub(crate) fn in_a_test(self) {}
}

/// Why a rename needs no sync of its folder of its own (`Renamed::stands_alone`).
pub(crate) enum StandsAlone {
    /// A file put into the trash by hand on its own disk, whose .trashinfo is synced with the
    /// batch's.
    IntoTheTrash,
    /// A collection renamed: one step, after which nothing counts on the new name.
    CollectionRenamed,
    /// A copy given its name (`copy_whole`). A copy leaves its source, so nothing is lost when
    /// its name does not reach the disk, and a move to another disk syncs the copy's folder
    /// itself before it removes the source (`move_never_over_until_stopped`).
    Copy,
    /// A step of Rename Many, or one repaired at a start or by the window's undo of it
    /// (`repair_step`, `unplanned_sidecar_follows`), or a sidecar that followed its file
    /// (`xmp::follow`), whose caller syncs the folders of all its steps after them:
    /// `journal::sync_folders` for a plan, `put_photos` for a Move and its Undo.
    SyncedByItsCaller,
    /// A step whose file was under both names, finished by taking the old one away
    /// (`Renamed::by_removing_second_name`), so the file stays at the name it had.
    SecondNameRemoved,
    /// A new name given inside `write_beside`, which syncs its folder right after, also a sidecar
    /// set aside there for the file that replaces it.
    SyncedByWriteBeside,
    /// A file or sidecar given its old name back after the step it made way for failed, which
    /// nothing after it counts on.
    TakenBack,
}

/// The renames of a batch, whose folder is synced once for all of them where the batch is synced
/// today, as a sync for each file would make a move of many small files to a USB stick slow.
/// `into_syncs` takes the batch, so no rename is added after its folders are synced. Rust cannot
/// refuse a batch that is dropped without `into_syncs`, so
/// `source_rules::renames_that_later_steps_count_on_are_synced` holds that.
#[must_use = "a batch of renames is synced with its folders (into_syncs)"]
pub(crate) struct PendingSync(());

impl PendingSync {
    /// A batch with no renames yet.
    pub(crate) fn new() -> PendingSync {
        PendingSync(())
    }

    /// Takes `renamed` into the batch, to be synced with its folder.
    pub(crate) fn add(&mut self, renamed: Renamed) {
        let Renamed(()) = renamed;
    }

    /// Ends the batch, whose folders are then synced through the `FolderSyncs` it returns.
    pub(crate) fn into_syncs(self) -> FolderSyncs {
        let PendingSync(()) = self;
        FolderSyncs(())
    }
}

/// The syncs of the folders of a batch of renames that has ended (`PendingSync::into_syncs`).
/// A batch with several folders syncs each of them through it.
#[must_use = "the folders of a batch of renames are synced (sync_folder_of, sync_folder)"]
pub(crate) struct FolderSyncs(());

impl FolderSyncs {
    /// Syncs the folder of `path`, as `file_io::sync_folder_of` does.
    pub(crate) fn sync_folder_of(&self, path: &Path) -> std::io::Result<()> {
        sync_folder_of(path)
    }

    /// Syncs `folder`, as `file_io::sync_folder` does.
    pub(crate) fn sync_folder(&self, folder: &Path) -> std::io::Result<()> {
        sync_folder(folder)
    }
}

/// What a change of a file that is not there yet does: a collection edited or added to
/// (`collections::edit`), or a photo's sidecar changed (`xmp::update_sidecar`). Set wrong, a
/// collection renamed or trashed elsewhere is made again, a sidecar is made for a photo that had
/// none, or the change is lost.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum IfMissing {
    /// The file is made, empty, and the change goes into it.
    Create,
    /// The file is not made. Each function that takes this says what it returns then.
    LeaveMissing,
}

/// Why `open_if_unlocked` gave no file. Only the lock's own answer means that another window has
/// the file, so that an error opening a plan or a log of Glimt's own is told, and never taken for
/// another window's work (#371).
#[derive(Debug)]
pub(crate) enum NotLocked {
    /// Another window holds its lock.
    HeldByAnother,
    /// A file that is there (`Opening::Existing`) is not at its name any more, as a window that
    /// put it right removes it.
    Gone,
    /// It could not be opened or locked, with this error.
    Failed(std::io::Error),
}

/// Whether `open_if_unlocked` makes the file it locks or opens one that is there.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Opening {
    /// The file is made new, and the open fails when the name is there. A file made new that
    /// cannot be locked is removed again.
    New,
    /// The file is there already, a plan or log found at a start or under its name.
    Existing,
}

/// Where sure looks at both names of a step find its file (`where_a_step_left_the_file`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum StepLeft {
    /// The file is at its new name, and its old name is surely gone.
    AtNewName,
    /// The file is at its old name, and its new name is surely gone.
    AtOldName,
    /// The looks cannot tell: the file is at both names or at neither, or a look failed.
    CannotTell,
}

/// What the names say of a replace's rename that failed, which `taken_back` hands to the undo
/// of the step before the rename.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum RenameFailed {
    /// The rename surely was not done, so the step is taken back.
    NotDone,
    /// The names could not tell whether the rename was done. The step is then left as it is,
    /// as taking it back could be wrong either way, and the undo returns what the user must
    /// know of it, such as where it put a file.
    MayHaveBeenDone,
}

/// What the name that a rename takes a file or folder from held right before the rename, by
/// which `done_after_all` tells after a lost answer whether the rename was done.
#[derive(Clone, Copy)]
pub(crate) struct BeforeRename {
    fingerprint: FileFingerprint,
    is_folder: bool,
    /// When the rename began.
    began: std::time::SystemTime,
}

impl BeforeRename {
    /// Returns what `meta`, the metadata of the name `from` looked at right before the rename,
    /// says of what it holds.
    fn of(from: &Path, meta: &std::fs::Metadata) -> Self {
        BeforeRename {
            fingerprint: fingerprint_from(from, meta),
            is_folder: meta.is_dir(),
            began: std::time::SystemTime::now(),
        }
    }

    /// Returns whether `to` holds what `from` held before the rename. Where the file system keeps
    /// a file's inode (`DiskFacts::inodes_last`), that is a folder or file of the same device and
    /// inode, and a file of the same size and time too. Elsewhere, a folder at `to` counts as the
    /// folder, as a folder's time and size change with each file that comes or goes, and NFS
    /// caches them. A file there must have the same size and device, and the time it had or a
    /// time from the moment of the rename on: rclone, s3fs and MTP give a renamed file a new
    /// time, so the time it had never matched there (#276). A look that fails says no.
    fn is_at(&self, from: &Path, to: &Path) -> bool {
        let Ok(meta) = look(to, false) else {
            return false;
        };
        let now = fingerprint_from(to, &meta);
        if meta.is_dir() != self.is_folder {
            return false;
        }
        let before = self.fingerprint;
        if disk_facts(from).inodes_last() {
            return before.0.is_some()
                && before.0 == now.0
                && (self.is_folder || same_fingerprint(before, now));
        }
        // The time a file system gives may be up to 2 seconds behind the clock, as FAT keeps it.
        let is_from_the_rename_on = || {
            let slack = std::time::Duration::from_secs(2);
            meta.modified().is_ok_and(|time| time + slack >= self.began)
        };
        let device = |(id, _, _): FileFingerprint| id.map(|(device, _)| device);
        self.is_folder
            || (device(before) == device(now)
                && before.1 == now.1
                && (before.2 == now.2 || is_from_the_rename_on()))
    }
}

/// Who may read a file that Glimt writes new, as its temporary file is made.
#[derive(Clone, Copy)]
pub(crate) enum Readers {
    /// Those the user's umask lets read it, as for the settings or a sidecar.
    AsUsual,
    /// Only the user (0600), from the moment it is made: a saved file list, which names the
    /// files of a folder that may be private.
    OnlyTheUser,
}

impl Readers {
    /// Returns the mode a new file is made with, before the umask.
    fn mode(self) -> u32 {
        match self {
            Readers::AsUsual => 0o666,
            Readers::OnlyTheUser => 0o600,
        }
    }
}

/// What a look at a name found, made only by `look_at` and `look_through`, and by
/// `look_at_entry`, `entry_kind` and `look_at_open` for an entry of a folder read and a file
/// already open. What the look read is `T`: the metadata, or an entry's kind alone. Only
/// NotFound means that nothing is there. Any other failed look, such as a share that dropped for
/// a moment, an error of the disk or no permission, says nothing either way and keeps its error,
/// so that the caller names which way it counts and can tell it. Each variant holds a proof of
/// its own
/// (`SeenGone`, `SeenThere`, `SeenCannotTell`) whose field is private, and only `Look::of`
/// makes one. So another module matches a `Look` but cannot build one, such as a `Gone` from
/// the error of a `DirEntry` that may not be NotFound. The proofs are three types, none of them
/// `Clone` or `Default`, so that the proof taken out of one answer cannot build another: a
/// `CannotTell`'s proof cannot make a `Gone`.
#[must_use]
pub(crate) enum Look<T = std::fs::Metadata> {
    /// The system said that nothing is at the name (NotFound).
    Gone(SeenGone),
    /// Something is at the name, with what the look read of it.
    There(T, SeenThere),
    /// The look failed otherwise, so nothing is known of the name.
    CannotTell(std::io::Error, SeenCannotTell),
}

impl Look {
    /// Returns what the look read, for a value of the file such as its size or time, or the
    /// look's error. A name that is gone gives ENOENT, the error the system gave.
    pub(crate) fn metadata(self) -> std::io::Result<std::fs::Metadata> {
        match self {
            Look::There(meta, _) => Ok(meta),
            Look::Gone(_) => Err(std::io::Error::from_raw_os_error(libc::ENOENT)),
            Look::CannotTell(e, _) => Err(e),
        }
    }
}

impl Look<std::fs::FileType> {
    /// Returns whether the entry is surely a file: its kind was read, and it is a file. An entry
    /// whose kind cannot be told counts as no file, so a reading of Glimt's own folder passes
    /// over it as over a pipe or a link planted there.
    pub(crate) fn is_surely_file(&self) -> bool {
        matches!(self, Look::There(kind, _) if kind.is_file())
    }
}

impl<T> Look<T> {
    /// Returns the answer that the result of a look gives.
    fn of(looked: std::io::Result<T>) -> Self {
        match looked {
            Ok(meta) => Look::There(meta, SeenThere(())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Look::Gone(SeenGone(())),
            Err(e) => Look::CannotTell(e, SeenCannotTell(())),
        }
    }
}

/// The proof that a look found nothing at a name, made only by `Look::of`.
#[derive(Debug)]
pub(crate) struct SeenGone(());

/// The proof that a look found something at a name, made only by `Look::of`.
pub(crate) struct SeenThere(());

/// The proof that a look failed otherwise than with NotFound, made only by `Look::of`.
pub(crate) struct SeenCannotTell(());

/// A copy that `copy_into` wrote and closed: the fingerprint of the file copied as it was when
/// it was opened, the number of bytes written, and what the copy's writer found of the copy
/// before the close. The fingerprint, which the look before the source's unlink needs
/// (`still_the_file_copied`), comes out only through `whole_at`. So no copy is counted on before
/// its writer is closed and its name has been looked at.
#[derive(Debug)]
#[must_use = "a copy is counted on only once whole_at has looked at its name"]
struct CopyWritten {
    at_open: FileFingerprint,
    written: u64,
    writer: std::fs::Metadata,
}

impl CopyWritten {
    /// Looks whether the name `name`, which the copy made new or took never over another file,
    /// holds all of it (`holds_all_written`). Returns the fingerprint of the file copied as it
    /// was when it was opened, and else what the look found. The source is not touched either
    /// way.
    fn whole_at(self, name: &Path) -> Result<FileFingerprint, NotWhole> {
        holds_all_written(name, self.written, &self.writer).map(|()| self.at_open)
    }
}

/// A file by its device and inode, and its birth time, either of which may not be known, as
/// `is_the_file_written` compares a file found with the one Glimt wrote.
type FileWritten = (Option<(u64, u64)>, Option<std::time::SystemTime>);

/// What a look found at a name that does not hold all of a file that Glimt wrote there
/// (`holds_all_written`), each with the error to tell.
#[derive(Debug)]
enum NotWhole {
    /// Nothing that Glimt wrote is left at the name: it is gone, holds another file, or held the
    /// file written cut short, which was removed.
    NothingLeft(std::io::Error),
    /// What Glimt wrote may be left at the name: the look failed, the file cut short could not
    /// be removed, or it could not be told from another file that took its inode.
    MayBeLeft(std::io::Error),
}

impl NotWhole {
    /// Returns the error to tell, for a name whose file its caller removes itself.
    fn into_error(self) -> std::io::Error {
        match self {
            NotWhole::NothingLeft(e) | NotWhole::MayBeLeft(e) => e,
        }
    }
}

/// The copy of a photo made whole and on disk under a hidden name of its own beside the name
/// `to` that it is to take (`copy_never_over_until_stopped`), with the name `from` of the file
/// it copies. No folder shows it by its name yet. Its caller gives it that name once the
/// copies of the photo's sidecars have theirs (`take_its_name`), so that a copy of a photo
/// never has its name without them, or takes it back (`take_back`). One that is dropped stays
/// under its hidden name, as a copy that a kill cut short does.
#[derive(Debug)]
#[must_use = "a copy made takes its name or is taken back"]
pub(crate) struct CopyMade {
    from: PathBuf,
    part: PathBuf,
    to: PathBuf,
    copied: CopyWritten,
}

impl CopyMade {
    /// Looks whether `from` still holds the file that the copy opened there
    /// (`is_still_the_file_copied`). Returns the error to tell when it does not.
    pub(crate) fn source_is_still_the_file_copied(&self) -> std::io::Result<()> {
        is_still_the_file_copied(&self.from, self.copied.at_open)
    }

    /// Gives the copy its name, never over a file there, and looks whether the name holds all of
    /// it (`CopyWritten::whole_at`). Returns the fingerprint of the file copied as it was when it
    /// was opened. Returns otherwise the error, with the copy's hidden part, which its caller
    /// removes once it has taken the copies of the photo's sidecars back.
    pub(crate) fn take_its_name(self) -> Stepped<FileFingerprint, (StepError, CopyTakenBack)> {
        let CopyMade {
            from,
            part,
            to,
            copied,
        } = self;
        let e = match name_the_copy(&part, &to, copied) {
            Ok(fingerprint) => return Stepped(StepOutcome::Done(fingerprint)),
            Err(e) => StepError::new(e, &from, &to),
        };
        match e.may_have_been_done() {
            true => Stepped(StepOutcome::MaybeDone((e, CopyTakenBack(part)))),
            false => Stepped(StepOutcome::NotDone((e, CopyTakenBack(part)))),
        }
    }

    /// Takes the copy back, as one of its photo's sidecars could not follow, or the photo is not
    /// the file the copy opened any more. Returns its hidden part, which its caller removes once
    /// it has taken the copies of the photo's sidecars back, while the file it copies is surely
    /// still at `from`, so that the copy is never the only one left. A copy whose original is
    /// not surely there takes its name instead, and the error says that the original is gone,
    /// or why the copy could not take its name, and then it stays under its hidden one.
    pub(crate) fn take_back(self) -> Stepped<CopyTakenBack> {
        if is_surely_there(&self.from) {
            return Stepped(StepOutcome::Done(CopyTakenBack(self.part)));
        }
        let (from, to) = (self.from.clone(), self.to.clone());
        // A copy that cannot take its name stays under its hidden one, as it may be the only one.
        match self.take_its_name().0 {
            StepOutcome::Done(_) => {}
            StepOutcome::NotDone((e, _kept)) => return Stepped(StepOutcome::NotDone(e)),
            StepOutcome::MaybeDone((e, _kept)) => return Stepped(StepOutcome::MaybeDone(e)),
        }
        // The original that is not there is told as the other steps tell it, in the user's
        // language, and of no kind that `found_nothing` reads, as the copy at `to` is still there.
        let not_there = std::io::Error::other(gone_meanwhile());
        Stepped::judged(Err(StepError::new(not_there, &to, &from)))
    }
}

/// The hidden part of a copy of a photo that did not take its name, which is removed only once
/// the copies of the photo's sidecars are taken back (`remove_hidden_part`). A kill between
/// them then never leaves the copy of a sidecar without a whole copy of its photo.
#[derive(Debug)]
#[must_use = "the copy's hidden part is removed once its sidecars' copies are taken back"]
pub(crate) struct CopyTakenBack(PathBuf);

impl CopyTakenBack {
    /// Removes the copy's hidden part. A part that cannot be removed stays under its hidden name,
    /// as one that a kill cut short does.
    pub(crate) fn remove_hidden_part(self) {
        remove_copy_made(&self.0);
    }
}

/// Returns whether nothing is at `path`: the system said that the name is not there (NotFound).
/// Any other failed look, such as a share that dropped for a moment, an error of the disk or no
/// permission, says nothing, so the name counts as there. A step that removes, renames over or
/// counts a file as deleted is then not taken on a look that failed. A link counts by its own
/// name, not by its target. This, `check_free`, `is_surely_there`, `is_surely_file`,
/// `is_surely_dir`, `is_link`, and `look_at` and `look_through` with their `Look`, are the one
/// way Glimt asks whether a name is there, and what it is (`source_rules::gone_means_not_found`).
pub(crate) fn is_surely_gone(path: &Path) -> bool {
    matches!(look_at(path), Look::Gone(_))
}

/// Returns whether the error `e` of a look at a name says that no file can be reached there:
/// nothing at the name (NotFound), a file where a folder of its path should be (ENOTDIR), or a
/// loop of links (ELOOP). Each is the answer of the file system itself, never of a share that
/// dropped for a moment, so a list leaves such an entry out rather than show it broken.
pub(crate) fn names_no_file(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::NotFound
        || matches!(e.raw_os_error(), Some(libc::ENOTDIR | libc::ELOOP))
}

/// Looks whether a new file may take the name `path`: nothing is there (NotFound). Returns
/// `AlreadyExists` when something is there, a link too, and the look's own error when it failed,
/// which says nothing either way. A name longer than its file system takes fails with
/// ENAMETOOLONG, as no file can be there, which the caller tells from a name taken.
pub(crate) fn check_free(path: &Path) -> std::io::Result<()> {
    match look_at(path) {
        Look::There(..) => Err(std::io::ErrorKind::AlreadyExists.into()),
        Look::Gone(_) => Ok(()),
        Look::CannotTell(e, _) => Err(e),
    }
}

/// Returns whether something is surely at `path`: the look at its name answered. A failed look
/// counts as not there, so this is for a step that needs the name to be there before it is
/// taken, such as a sidecar written only beside its photo.
pub(crate) fn is_surely_there(path: &Path) -> bool {
    matches!(look_at(path), Look::There(..))
}

/// Returns whether the marks and collection entries of a file that a record says was moved to
/// `path` follow it there. Only a look that surely finds nothing at the name says no. A look
/// that fails says yes, because whoever made the record saw the file there, and it is told.
/// A pair left out on a failed look let the other pairs of a swap give the other photo's
/// marks to its name.
pub(crate) fn is_followed_to(path: &Path) -> bool {
    match look_at(path) {
        Look::There(..) => true,
        Look::Gone(_) => false,
        Look::CannotTell(e, _) => {
            save_failed(crate::tf!(
                "Could not look at {name}: {e}. Its marks and collection entries followed it \
                 there all the same, as the file was there before.",
                name = shown_path(path),
                e
            ));
            true
        }
    }
}

/// Returns whether `path` is surely a regular file, also through a link: the look answered that
/// it is one. A failed look counts as no file, so this is for a step that needs a file, such as
/// one read or run. A pipe would block a reader for good, and a device such as /dev/zero would
/// fill memory. A step that would take the name's place uses `is_surely_gone` instead.
pub(crate) fn is_surely_file(path: &Path) -> bool {
    match look_through(path) {
        Look::There(meta, _) => meta.is_file(),
        Look::Gone(_) | Look::CannotTell(..) => false,
    }
}

/// Returns whether `path` is surely a folder, also through a link: the look answered that it is
/// one. A failed look counts as no folder, so this is for a step that needs a folder, such as
/// one opened or read. A step that would leave a folder out uses `is_surely_gone` instead.
pub(crate) fn is_surely_dir(path: &Path) -> bool {
    match look_through(path) {
        Look::There(meta, _) => meta.is_dir(),
        Look::Gone(_) | Look::CannotTell(..) => false,
    }
}

/// Returns whether `path` is a link, by the look at its own name. A name that is surely not
/// there is no link. Any other failed look says nothing either way, and its error is returned,
/// so that the caller does not take the step it would take for a file that is no link, such as
/// a sidecar read or copied through a link to another file of the user's.
pub(crate) fn is_link(path: &Path) -> std::io::Result<bool> {
    match look_at(path) {
        Look::There(meta, _) => Ok(meta.file_type().is_symlink()),
        Look::Gone(_) => Ok(false),
        Look::CannotTell(e, _) => Err(e),
    }
}

/// Looks at the name `path` itself, not through a link (lstat). A link is answered as a link.
pub(crate) fn look_at(path: &Path) -> Look {
    Look::of(look(path, false))
}

/// Looks at the name `path` through a link (stat), so a link is answered as what it points to.
pub(crate) fn look_through(path: &Path) -> Look {
    Look::of(look(path, true))
}

/// Looks at the entry `entry` of a folder read, not through a link, as `look_at` looks at a
/// name.
pub(crate) fn look_at_entry(entry: &std::fs::DirEntry) -> Look {
    #[allow(clippy::disallowed_methods)] // the one look at a folder's entry, which answers a Look
    let looked = entry.metadata();
    Look::of(looked)
}

/// Returns the kind of the entry `entry` of a folder read, as the reading of the folder gave it,
/// so that a listing of 500,000 files looks at no name. Where the file system gave no kind, the
/// name is looked at, not through a link. A link is answered as a link.
pub(crate) fn entry_kind(entry: &std::fs::DirEntry) -> Look<std::fs::FileType> {
    #[allow(clippy::disallowed_methods)] // the one kind of a folder's entry, which answers a Look
    let looked = entry.file_type();
    Look::of(looked)
}

/// Looks at the file `file`, which is open already (fstat). It names no path, so a file that has
/// taken the name since `file` was opened does not answer for it.
pub(crate) fn look_at_open(file: &std::fs::File) -> Look {
    #[allow(clippy::disallowed_methods)] // the one look at an open file, which answers a Look
    let looked = file.metadata();
    Look::of(looked)
}

/// Looks at the name `path`, through a link when `follow`. In tests, the simulated share over
/// its folder answers first (`test_support::SimulatedShare`), and fails the look when one of its
/// rules says so. This is the one raw look of Glimt; the rest asks `look_at` or `look_through`,
/// which say which way a failed look counts.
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

/// Rename `from` to `to`, never over a file or folder there, also one another window put there
/// a moment ago, in the one way that the file system of `from`'s folder allows, as a probe with
/// names of Glimt's own found it once (`rename_facts`), never by the error of one call: in one
/// step where it can (RENAME_NOREPLACE); where it cannot (FAT, NTFS or exFAT through FUSE,
/// sshfs, NFSv3), a link, which never replaces a file, and then the old name unlinked; where
/// neither can be made (rclone, s3fs, MTP), and for a folder where only a link can, a rename
/// after looking first (`Way::PlainRename`). On a file system that ignores case, a new name that
/// is the old one spelt another way is taken, as the entry answers to it: such a rename goes
/// through a hidden name, in two renames (`rename_steps::is_a_swap`,
/// `file_ops::rename_folder_logged`). Where the probe could not be made, the ways are tried in
/// turn, and the rename after looking is not one of them. The one way Glimt renames: a file
/// moved, a copy or a new file given its name, a folder, a collection, a file back from the
/// trash. A rename that failed but was done all the same counts as done (`done_after_all`), when
/// `to` holds what `from` held. A rename is not tried when the look at `from` before it fails,
/// as nothing could tell afterwards whether it was done. The look's error is returned then, and
/// when `may_have_been_done` would take it for a lost answer, it keeps its kind but not its
/// number, which tells `may_have_been_done` that nothing was done. `CrossesDevices` is the
/// caller's to copy instead. The rename is not synced to disk here. One rename alone is one
/// step, so a power cut leaves the file under its old name or its new one. A caller whose next
/// step counts on the new name being on disk (an unlink of the source, a plan removed) syncs the
/// folder with `sync_folder_of` first. The name renamed comes as the proof that it may be
/// changed (`Checked`).
pub(crate) fn rename_never_over(from: Checked<'_>, to: &Path) -> Stepped<Renamed> {
    Stepped::judged(rename_unjudged(from, to))
}

/// Renames as `rename_never_over` does, for file_io's own steps built on it, which judge their
/// own result where they return it.
fn rename_unjudged(from: Checked<'_>, to: &Path) -> Result<Renamed, StepError> {
    use std::io::ErrorKind::AlreadyExists;
    let from = from.path;
    // What `from` holds is looked at once, right before the rename, so that after a lost answer
    // it can be told from a file or folder that another program put at `to` meanwhile (#176).
    // A rename after a failed look could be done without Glimt knowing it (#275).
    let (before, mount) = match look(from, false) {
        Ok(meta) => (BeforeRename::of(from, &meta), MountKey::of(from, &meta)),
        // A look whose answer may have been lost loses its number, so that the caller takes
        // the rename for not done. Any other error is the look's own, with its number, which a
        // caller may judge by (a name too long for a sidecar).
        Err(e) if may_have_been_done(&e, from) => {
            let e = std::io::Error::new(e.kind(), e.to_string());
            return Err(StepError::new(e, from, to));
        }
        Err(e) => return Err(StepError::new(e, from, to)),
    };
    let facts = rename_facts(from, mount);
    let way = Way::chosen(facts, before.is_folder);
    // In a test, the simulated share over `from` answers before the disk and after it, and one
    // over `to` alone counts the moments of a file that comes into its folder.
    #[cfg(test)]
    crate::support::test_support::simulated_share_arriving(from, to);
    let one_step = || {
        #[cfg(test)]
        let one_step = simulated_share_before(RawCall::RenameInOneStep, from)
            .and_then(|()| rename_noreplace(from, to));
        #[cfg(not(test))]
        let one_step = rename_noreplace(from, to);
        #[cfg(test)]
        let one_step = simulated_share_after(RawCall::RenameInOneStep, from, one_step);
        one_step
    };
    let link_and_unlink = || {
        #[cfg(test)]
        let linked = simulated_share_before(RawCall::Link, from).and_then(|()| link(from, to));
        #[cfg(not(test))]
        let linked = link(from, to);
        match linked_in_a_test(from, linked) {
            Ok(()) => unlink_linked(from, to),
            // On NFSv3 a LINK sent again after its first answer was lost answers EEXIST although
            // the first one made it. The new name then opens as the file itself, and the step
            // goes on: taken as a name in the way, it left a second name that a caller trying
            // another name never removed (#307).
            // shortcut: a hard link that another program makes at `to` between the look and the
            // LINK also opens as the file, so it counts as the step done. That is a limit decided
            // in docs/adr/0004: both names are one file, so nothing is lost. Do more only if a
            // share answers whether a LINK sent again was the one that made the name.
            Err(e) if e.kind() == AlreadyExists && same_file_by_opening(from, to).is_some() => {
                unlink_linked(from, to)
            }
            Err(e) => Err(e),
        }
    };
    let renamed = match way {
        Way::NoReplace => one_step(),
        Way::LinkUnlink => link_and_unlink(),
        Way::Untold => match one_step() {
            Err(e) if is_no_one_step(&e) => link_and_unlink(),
            done => done,
        },
        Way::PlainRename if !is_free_for_a_plain_rename(to, facts) => Err(AlreadyExists.into()),
        // shortcut: a file that another program puts at `to` between the look and the rename
        // is written over. That is a limit decided in docs/adr/0010: these file systems offer
        // no rename that never replaces a file, and a copy in its place lost photos twice.
        Way::PlainRename => {
            #[allow(clippy::disallowed_methods)]
            // a plain rename, the limit decided in docs/adr/0010
            let renamed = std::fs::rename(from, to);
            renamed.map_err(|e| explain_rename_error(e, to))
        }
    };
    #[cfg(test)]
    crate::support::test_support::simulated_share_after_step(from, &renamed);
    #[cfg(test)]
    crate::support::test_support::simulated_share_arriving(from, to);
    let renamed = done_after_all(renamed, from, Some((to, before)));
    #[cfg(test)]
    if renamed.is_ok() {
        STEPS_AND_SYNCS.with_borrow_mut(|steps| steps.push(("renamed", to.to_owned())));
    }
    renamed
        .map(|()| Renamed(()))
        .map_err(|e| StepError::new(e, from, to))
}

/// Returns whether nothing is at `to`, the new name of a plain rename (`Way::PlainRename`). A
/// name that a look finds is there, as is a link that points nowhere, and on a file system that
/// keeps case so is a name whose look failed. On a file system that ignores case (`facts`), a
/// name that a look finds, or whose look failed, is there unless its folder's listing proves it
/// free, as rclone with --vfs-case-insensitive leaves the kernel a name that a look finds for a
/// moment after its entry was renamed away. The listing proves it only where the fold is exact:
/// the name is ASCII, and no listed name is the name, folds together with it
/// (`save::names_fold_together`), or may fold to it as rclone folds (`may_fold_to_ascii`).
/// Rust's lowercase is not the disk's whole fold for other names: rclone also folds Unicode
/// normalization (Café spelt with a combining accent) and by Go's `EqualFold` (the Kelvin sign
/// with k), so a name that is not ASCII and that a look found there is refused as taken, which
/// is told, rather than renamed over. A folder that cannot be read holds it too. Only a
/// name that a look does not find gone is listed, so a rename onto a free name reads no folder.
fn is_free_for_a_plain_rename(to: &Path, facts: Option<RenameFacts>) -> bool {
    if is_surely_gone(to) {
        return true;
    }
    if facts.is_none_or(|facts| facts.case != Case::Folds) {
        return false;
    }
    let (Some(folder), Some(name)) = (to.parent(), to.file_name()) else {
        return false;
    };
    if !name.is_ascii() {
        return false;
    }
    let Some(names) = names_in_folder(folder) else {
        return false;
    };
    let folds_to = |n: &std::ffi::OsString| {
        n == name
            || crate::images::save::names_fold_together(to, &folder.join(n))
            || (!n.is_ascii() && may_fold_to_ascii(&folder.join(n), name))
    };
    !names.iter().any(folds_to)
}

/// Returns whether rclone may fold the name of the listed `listed`, which is not ASCII,
/// together with the ASCII name `name`: it has as many characters, and each folds to the one at
/// its place, by ASCII case or as one of the few characters whose NFC form or Go `EqualFold` is
/// ASCII. A listed name that is not UTF-8 cannot be told, and may. Any other name, such as
/// Ærø.jpg, folds with no ASCII name, so that a folder that lists one still renames plainly
/// (#384).
fn may_fold_to_ascii(listed: &Path, name: &std::ffi::OsStr) -> bool {
    let Some(listed) = listed.file_name().unwrap_or_default().to_str() else {
        return true;
    };
    let folded = |c: char| match c {
        '\u{212A}' => Some('k'), // KELVIN SIGN, k by EqualFold and K by NFC
        '\u{17F}' => Some('s'),  // LATIN SMALL LETTER LONG S, s by EqualFold
        '\u{37E}' => Some(';'),  // GREEK QUESTION MARK, ; by NFC
        '\u{1FEF}' => Some('`'), // GREEK VARIA, ` by NFC
        c if c.is_ascii() => Some(c.to_ascii_lowercase()),
        _ => None,
    };
    let name = name.as_encoded_bytes();
    listed.chars().count() == name.len()
        && (listed.chars().zip(name))
            .all(|(c, &b)| folded(c) == Some(char::from(b.to_ascii_lowercase())))
}

/// Returns what the file system of the folder of `from`, on the mount `mount`, can do when it
/// renames: probed once for each mount in a run, in the folder of the first rename there,
/// which runs on a thread of the work and never on the window's (`known_or_probed`). Returns
/// `None` when the probe could not be made. In a test, the simulated share over `from` gives
/// the facts from its rules, with no probe and nothing kept.
fn rename_facts(from: &Path, mount: MountKey) -> Option<RenameFacts> {
    static PROBED: std::sync::Mutex<Vec<(MountKey, Probed)>> = std::sync::Mutex::new(Vec::new());
    #[cfg(test)]
    if let Some((one_step, links, folds)) =
        crate::support::test_support::simulated_share_rename_facts(from)
    {
        let way = match (one_step, links) {
            (true, _) => ProbedWay::NoReplace,
            (false, true) => ProbedWay::Links,
            (false, false) => ProbedWay::Neither,
        };
        let case = if folds { Case::Folds } else { Case::Kept };
        return Some(RenameFacts { way, case });
    }
    let folder = from.parent().filter(|f| !f.as_os_str().is_empty());
    let folder = folder.unwrap_or(Path::new("."));
    known_or_probed(&PROBED, mount, std::time::Instant::now(), |sweep| {
        probe_renames(folder, sweep)
    })
}

/// Returns the facts that `probed` holds for `mount`, or what `probe` finds there at the time
/// `now`, which is kept. A probe that failed tells nothing of the file system, so `None` is
/// returned, and the mount is probed again only once a minute has gone, as every rename on a
/// full disk would otherwise probe it. Facts that rest on an EIO are kept only once a second
/// probe finds them again, so that one moment without a server does not decide the renames of
/// the whole run (#379). `probe` is told whether to sweep the names that earlier probes left
/// (`remove_old_probes`), which lists the folder whole: only at the first probe of the mount in
/// a run. No lock is held while it probes.
fn known_or_probed(
    probed: &std::sync::Mutex<Vec<(MountKey, Probed)>>,
    mount: MountKey,
    now: std::time::Instant,
    probe: impl FnOnce(bool) -> std::io::Result<(RenameFacts, ProbeRests)>,
) -> Option<RenameFacts> {
    let known = (lock_even_if_poisoned(probed).iter())
        .find_map(|&(key, probed)| (key == mount).then_some(probed));
    match known {
        Some(Probed::Found(facts)) => return Some(facts),
        Some(Probed::FailedAt(at)) if now.saturating_duration_since(at).as_secs() < 60 => {
            return None;
        }
        Some(Probed::FailedAt(_) | Probed::OnceByAnEio(_)) | None => {}
    }
    let found = probe(known.is_none());
    let kept = match (&found, known) {
        (Ok((facts, ProbeRests::OnSureAnswers)), _) => Probed::Found(*facts),
        (Ok((facts, ProbeRests::OnAnEio)), Some(Probed::OnceByAnEio(before)))
            if before == *facts =>
        {
            Probed::Found(*facts)
        }
        (Ok((facts, ProbeRests::OnAnEio)), _) => Probed::OnceByAnEio(*facts),
        (Err(_), _) => Probed::FailedAt(now),
    };
    let mut probed = lock_even_if_poisoned(probed);
    probed.retain(|&(key, _)| key != mount);
    probed.push((mount, kept));
    found.ok().map(|(facts, _)| facts)
}

/// Returns the id of the mount that the name `path` is on, from statx: the one never given
/// again (STATX_MNT_ID_UNIQUE, Linux 6.8), or on an older kernel the one given again after an
/// unmount (STATX_MNT_ID, Linux 5.8). Returns `None` when statx cannot tell.
/// ponytail: gvfsd-fuse serves every gvfs backend (MTP, SMB, SFTP) under one mount, so they share
/// the facts of the first probe. They all probe Neither, and a case-only rename on one that
/// folds after a probe on one that keeps case is refused as a name taken. Key by the backend's
/// folder there if that is met.
fn mount_id(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mask = libc::STATX_MNT_ID_UNIQUE | libc::STATX_MNT_ID;
    #[allow(unsafe_code)]
    // SAFETY: a valid C string for the call's duration, and a statx of zeros, a valid value of
    // the plain struct, which statx fills; it touches nothing else of ours.
    let (r, stat) = unsafe {
        let mut stat: libc::statx = std::mem::zeroed();
        let r = libc::statx(
            libc::AT_FDCWD,
            path.as_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
            mask,
            &mut stat,
        );
        (r, stat)
    };
    (r == 0 && stat.stx_mask & mask != 0).then_some(stat.stx_mnt_id)
}

/// Finds what the file system of `folder` can do when it renames, with names of Glimt's own
/// there (`PROBE_PREFIX`): a hidden file made new, renamed with RENAME_NOREPLACE onto a free
/// name, as FUSE looks for a name in the way itself before its daemon sees the flag; where
/// that cannot be done, linked to another name (`has_no_links` judges a failed link); and
/// looked for under its name in capitals. The names are removed afterwards, and those that an
/// earlier probe left (`remove_old_probes`) when `sweep` says so. Returns the error of a step
/// that failed otherwise.
/// ponytail: the case alone is probed; a file system that keeps case but ignores Unicode
/// normalization is taken for one that keeps both, which refuses a rename between such names
/// as a name taken. Probe a decomposed name too if such a share is met.
fn probe_renames(folder: &Path, sweep: bool) -> std::io::Result<(RenameFacts, ProbeRests)> {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    static MADE: AtomicUsize = AtomicUsize::new(0);
    if sweep {
        remove_old_probes(folder);
    }
    let k = MADE.fetch_add(1, Relaxed);
    let name = |end: &str| folder.join(format!("{PROBE_PREFIX}{}-{k}-{end}", instance_tag()));
    let (made, renamed, linked) = (name("a"), name("b"), name("c"));
    let probed = (|| {
        // A byte is written, so that rclone uploads the file before its close returns. One never
        // written to is uploaded only once the kernel lets go of it, after the close, which can
        // come after the removal below and leave the file on the server.
        std::io::Write::write_all(&mut create_copy_at(&made)?, b"g")?;
        let is_eio = |e: &std::io::Error| e.raw_os_error() == Some(libc::EIO);
        let (way, at, mut eio) = match rename_noreplace(&made, &renamed) {
            Ok(()) => (ProbedWay::NoReplace, &renamed, false),
            Err(e) if is_no_one_step(&e) => match link(&made, &linked) {
                Ok(()) => (ProbedWay::Links, &made, false),
                Err(e) if has_no_links(&e, &made) => (ProbedWay::Neither, &made, is_eio(&e)),
                Err(e) => return Err(e),
            },
            Err(e) => return Err(e),
        };
        let in_capitals =
            at.with_file_name(at.file_name().unwrap_or_default().to_ascii_uppercase());
        let looked = look(&in_capitals, false);
        eio |= looked.as_ref().is_err_and(is_eio);
        let case = case_by_a_look_in_capitals(looked)?;
        let rests = match eio {
            true => ProbeRests::OnAnEio,
            false => ProbeRests::OnSureAnswers,
        };
        Ok((RenameFacts { way, case }, rests))
    })();
    for name in [&made, &renamed, &linked] {
        // Not told: a name the probe left is removed by the next probe in this folder.
        let _ = remove_own_path(name, OwnName::File);
    }
    probed
}

/// Returns what the probe's look at its new file's name in capitals, `looked`, says of case: a
/// file there means a file system that ignores case, and nothing there one that keeps it. EIO
/// means one that ignores case too: rclone with --vfs-case-insensitive answers it for a name
/// that only another case of finds (measured on Linux 6.8, 2026-12-10), where one that keeps
/// case answers ENOENT. Returns the error of any other failed look, a failed probe.
fn case_by_a_look_in_capitals(looked: std::io::Result<std::fs::Metadata>) -> std::io::Result<Case> {
    match Look::of(looked) {
        Look::There(..) => Ok(Case::Folds),
        Look::Gone(_) => Ok(Case::Kept),
        Look::CannotTell(e, _) if e.raw_os_error() == Some(libc::EIO) => Ok(Case::Folds),
        Look::CannotTell(e, _) => Err(e),
    }
}

/// Returns whether the probe's link of its new file `made` failed with the error `e` in a way
/// that says that the file system has no links, so that the probe finds `ProbedWay::Neither`
/// and the rename that it decides is plain. Any other error is a probe that failed, and says
/// nothing of the file system: no room (ENOSPC, EDQUOT), not allowed (EACCES, EROFS), `made`
/// gone (ENOENT, as another Glimt's sweep may take it), or no answer (EINTR, ETIMEDOUT).
/// What a link answered, as measured (2026-12-10):
///
/// | File system | link |
/// |---|---|
/// | rclone on Linux 6.8 | EIO |
/// | FUSE without links since Linux 6.15 | EPERM |
/// | vfat | EPERM |
/// | sshfs | done |
///
/// EIO is also what sshfs or NFS answers when the server does not, so it counts as no links
/// only while a sure look still finds `made` there.
fn has_no_links(e: &std::io::Error, made: &Path) -> bool {
    use libc::{EIO, ENOSYS, ENOTSUP, EPERM};
    match e.raw_os_error() {
        Some(EPERM | ENOSYS | ENOTSUP) => true,
        Some(EIO) => is_surely_there(made),
        _ => false,
    }
}

/// Removes the names of earlier probes in `folder` (`probe_renames`) that a kill left there:
/// files whose names are of the probe's own pattern, not of this Glimt's probes, and more than
/// a minute old, as a probe takes a moment, also another Glimt's that is running.
fn remove_old_probes(folder: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let own = format!("{PROBE_PREFIX}{}-", instance_tag());
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.as_bytes();
        if !is_a_probes_name(name) || name.starts_with(own.as_bytes()) {
            continue;
        }
        let path = entry.path();
        let is_old = match look_at(&path) {
            Look::There(meta, _) => {
                meta.is_file()
                    && (meta.modified()).is_ok_and(|t| {
                        t.elapsed()
                            .is_ok_and(|age| age > std::time::Duration::from_secs(60))
                    })
            }
            Look::Gone(_) | Look::CannotTell(..) => false,
        };
        if is_old {
            // Not told: a name left is tried again by the next probe.
            let _ = remove_own_path(&path, OwnName::File);
        }
    }
}

/// Returns whether `name` is of the pattern that a probe gives its names (`probe_renames`):
/// `PROBE_PREFIX`, an instance tag and a count of plain characters, and "-a", "-b" or "-c".
fn is_a_probes_name(name: &[u8]) -> bool {
    let Some(rest) = name.strip_prefix(PROBE_PREFIX.as_bytes()) else {
        return false;
    };
    let ends: [&[u8]; 3] = [b"-a", b"-b", b"-c"];
    let Some(middle) = ends.iter().find_map(|end| rest.strip_suffix(*end)) else {
        return false;
    };
    !middle.is_empty()
        && (middle.iter()).all(|&c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// Links `to` to the file at `from`, which never replaces a file: a step of `rename_never_over`
/// and of its probe (`probe_renames`).
fn link(from: &Path, to: &Path) -> std::io::Result<()> {
    #[allow(clippy::disallowed_methods)] // a link, which never replaces a file
    let linked = std::fs::hard_link(from, to);
    linked
}

/// Returns the proof that `second` is a second name of the file at `kept`, which removes it
/// (`SameFile::remove_second_name`), when opening each name finds one file
/// (`save::are_one_file_by_opening`). Returns `None` when they are not one file or either
/// cannot be opened. A name is removed as a second name of a file only after this, never after
/// a look, which a share may answer from its cache.
/// Two names in one folder that fold together are one entry on a file system that ignores case,
/// never a second name of it, whatever links the file has elsewhere: removing one there removes
/// the file from its folder. They are two names only when the folder's listing holds both
/// spellings. The listing is read only for such a pair, never for names that do not fold
/// together. The probe of the mount cannot tell it, as ext4 and f2fs fold case only in the
/// folders marked so (chattr +F), and a probe elsewhere on the mount finds it keeping case
/// (#380).
pub(crate) fn same_file_by_opening<'a>(kept: &Path, second: &'a Path) -> Option<SameFile<'a>> {
    if crate::images::save::names_fold_together(kept, second) {
        let listed = kept.parent().and_then(names_in_folder);
        let is_listed = |path| Spelt::among(listed.as_ref(), path) == Spelt::Exactly;
        if !is_listed(kept) || !is_listed(second) {
            return None;
        }
    }
    crate::images::save::are_one_file_by_opening(kept, second).then_some(SameFile { second })
}

/// Returns the names in the folder `dir`, or `None` when it or an entry of it cannot be read.
/// This is the one way a decision asks which spelling of names that fold together is on disk
/// (`Spelt`), as a look cannot tell them apart on a file system that ignores case.
pub(crate) fn names_in_folder(dir: &Path) -> Option<std::collections::HashSet<std::ffi::OsString>> {
    #[cfg(test)]
    simulated_share_before(RawCall::ReadFolder, dir).ok()?;
    let entries = std::fs::read_dir(dir).ok()?;
    entries
        .map(|entry| entry.map(|e| e.file_name()))
        .collect::<std::io::Result<_>>()
        .ok()
}

/// Returns how the listing of the folder of `path` holds its name (`Spelt`).
pub(crate) fn spelt_in_folder(path: &Path) -> Spelt {
    let listed = path.parent().and_then(names_in_folder);
    Spelt::among(listed.as_ref(), path)
}

/// Puts the sidecar at the name `sidecar` aside at `hidden`, a hidden name beside it
/// (`tmp_path`), never over a file there, as `rename_never_over` does, so that a file can take
/// its photo's name without it. Returns the rename, which its caller hands to its folder's sync,
/// and the proof by which the act gives the sidecar back or removes it (`Checked::put_aside`).
/// A folder renamed to another case of its name goes aside the same way (`rename_through`).
pub(crate) fn put_aside(sidecar: Checked<'_>, hidden: &Path) -> Stepped<(Renamed, PutAside)> {
    let renamed = rename_unjudged(sidecar, hidden);
    let hidden = hidden.to_path_buf();
    Stepped::judged(renamed.map(|renamed| (renamed, PutAside { hidden })))
}

/// Renames the folder at the name `checked` to `new` through the name `hidden`, each rename to a
/// free name never over another folder. When the second rename fails, the folder is put back.
pub(crate) fn rename_through(checked: Checked<'_>, hidden: &Path, new: &Path) -> Through {
    let old = checked.path.to_path_buf();
    let (aside, put_aside) = match put_aside(checked, hidden).0 {
        StepOutcome::Done(put) => put,
        StepOutcome::NotDone(e) => return Through::Ended(Stepped(StepOutcome::NotDone(e))),
        StepOutcome::MaybeDone(e) => return Through::Ended(Stepped(StepOutcome::MaybeDone(e))),
    };
    // The folder of `new` is `hidden`'s, which the caller syncs after the second rename.
    aside.stands_alone(StandsAlone::SyncedByItsCaller);
    let e = match rename_never_over(Checked::put_aside(&put_aside), new).0 {
        StepOutcome::Done(renamed) => return Through::Ended(Stepped(StepOutcome::Done(renamed))),
        StepOutcome::NotDone(e) | StepOutcome::MaybeDone(e) => e,
    };
    // A second rename whose answer was lost may have been done, also one that a share answered
    // with a name taken after it did it. Only the listing tells, as on a file system that
    // ignores case a look at `old` finds the folder at `new` too.
    if spelt_in_folder(hidden) == Spelt::NotListed && spelt_in_folder(new) == Spelt::Exactly {
        return Through::Ended(Stepped(StepOutcome::Done(Renamed(()))));
    }
    // The log goes once the failure is told, so the old name is on disk first.
    let back = rename_unjudged(Checked::put_aside(&put_aside), &old);
    let back = back.map_err(std::io::Error::from);
    match back.and_then(|back| back.sync_folder_of(&old)) {
        Ok(()) => Through::Ended(Stepped(StepOutcome::NotDone(e))),
        // The name may not be on disk yet, so the log stays for the next start.
        Err(_) => Through::LeftHidden(e),
    }
}

/// Unlinks `from`, which is now also at `to`. A move is all or nothing, so a file that surely
/// was not unlinked (`unlink_was_refused`: a shared folder with the sticky bit, someone else's
/// file, a read-only disk) has its new name taken away again. Every other failure keeps both
/// names, also an error that Glimt does not know, because a share or a FUSE file system may
/// have done the unlink and lost its answer while its cache still says the old name is there.
/// Taking the new name away then would remove the only copy left. So here an unknown error
/// counts as done, the other way round from `may_have_been_done`, whose callers only undo.
/// The error then says that the file may be under both names or only the new one, and that both
/// are to be checked before either is removed. A file gone after all (deleted or moved in
/// another window, or a share that said no but did it) is done, as the new name may be the only
/// one left. This is the one place where a name is taken back after a failed unlink.
fn unlink_linked(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    let unlinked = simulated_share_before(RawCall::Unlink, from).and_then(|()| unlink(from));
    #[cfg(not(test))]
    let unlinked = unlink(from);
    let Err(e) = unlinked else {
        return Ok(());
    };
    if is_surely_gone(from) {
        return Ok(());
    }
    if unlink_was_refused(&e) {
        #[allow(clippy::disallowed_methods)] // the new name, taken back
        let taken_back = std::fs::remove_file(to);
        // A new name that stays is told below, as the file is then under both names.
        if taken_back.is_ok() {
            return Err(e);
        }
    }
    let (from, to) = (shown_path(from), shown_path(to));
    let text = crate::tf!(
        "{from} could not be removed after it was put at {to}, so the file may be under both names or only at {to}; check both before removing either ({e})",
        from,
        to,
        e
    );
    Err(std::io::Error::new(e.kind(), MayBeUnderBothNames(text)))
}

/// Returns whether the unlink that gave the error `e` surely removed nothing, as the kernel
/// answers so before it looks any further: no right to it, a read-only disk, a busy name or a
/// folder, or a path it cannot follow. A name is taken back only after such an answer.
fn unlink_was_refused(e: &std::io::Error) -> bool {
    use libc::{EACCES, EBUSY, EINVAL, EISDIR, ELOOP, ENAMETOOLONG, ENOTDIR, EPERM, EROFS};
    matches!(
        e.raw_os_error(),
        Some(EPERM | EACCES | EROFS | EBUSY | EISDIR | ENAMETOOLONG | EINVAL | ENOTDIR | ELOOP)
    )
}

/// Returns whether the failed rename, link or unlink that gave the error `e` may have been done
/// all the same. It is file_io's own: a step's outcome is judged by it once, where the step is
/// made (`Stepped::judged`), and the rest of Glimt gets the outcome. `unlink_linked`, which
/// removes a name, asks `unlink_was_refused` instead. A share or a FUSE file system whose answer
/// was lost
/// on the way (EIO, a timeout, a lost connection, an interrupted call) may have done the step.
/// Then no other name may be removed on the belief that this one is as it was. Every other
/// error is the file system's answer that it did nothing: a name too long, a full disk, a file
/// that is gone, no right to it. So is an error of Glimt's own without an error number, except
/// `unlink_linked`'s. A file that is gone (ENOENT) is the exception on a network or cloud mount,
/// where `from`, the name the step took the file from, is: NFS and SMB send a step again when its
/// answer is lost, and a rename done the first time answers ENOENT the second. A mount whose type
/// cannot be read counts as such a mount. A step's error passed on as an `std::io::Error` is
/// judged by the error inside it.
fn may_have_been_done(e: &std::io::Error, from: &Path) -> bool {
    let e = step_error_inside(e);
    // A program that steps through several files may have done this one before it failed.
    if e.get_ref().is_some_and(|inner| inner.is::<ProgramFailed>()) {
        return true;
    }
    may_have_been_done_on(e, || type_of_the_steps_mount(from))
}

/// Returns the type of the mount that holds `from`, the name a step took its file from, as
/// `file_system_type` does, and in a test the type that the simulated share over `from` gives it
/// (`SimulatedShare::mounts_nfs_at`).
pub(crate) fn type_of_the_steps_mount(from: &Path) -> Option<String> {
    #[cfg(test)]
    if let Some(kind) = crate::support::test_support::simulated_share_mounted_as(from) {
        return Some(kind.to_owned());
    }
    file_system_type(from)
}

/// Returns the error of a step (`StepError`) that `e` passes on, or `e` itself when it passes
/// on none.
fn step_error_inside(e: &std::io::Error) -> &std::io::Error {
    let step = e
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<StepError>());
    step.map_or(e, |step| &step.error)
}

/// Returns `may_have_been_done` for the error `e` of a step on a mount whose type `kind` gives.
/// `kind` is asked only for ENOENT, as it reads the mount table.
fn may_have_been_done_on(e: &std::io::Error, kind: impl FnOnce() -> Option<String>) -> bool {
    use libc::{
        EAGAIN, ECOMM, ECONNABORTED, ECONNREFUSED, ECONNRESET, EHOSTDOWN, EHOSTUNREACH, EINTR, EIO,
        ENETDOWN, ENETRESET, ENETUNREACH, ENOBUFS, ENOENT, ENOLINK, ENOMEM, ENOTCONN, EPROTO,
        EREMOTEIO, ESTALE, ETIMEDOUT,
    };
    if e.raw_os_error() == Some(ENOENT) {
        return kind().is_none_or(|kind| is_remote(&kind));
    }
    e.get_ref()
        .is_some_and(|inner| inner.is::<MayBeUnderBothNames>() || inner.is::<NamedButNotOnDisk>())
        || matches!(
            e.raw_os_error(),
            Some(
                EIO | ETIMEDOUT
                    | ENOTCONN
                    | ESTALE
                    | ECONNRESET
                    | ECONNABORTED
                    | ECONNREFUSED
                    | EHOSTDOWN
                    | EHOSTUNREACH
                    | ENETDOWN
                    | ENETUNREACH
                    | ENETRESET
                    | EREMOTEIO
                    | ECOMM
                    | EPROTO
                    | ENOLINK
                    | EINTR
                    | EAGAIN
                    | ENOMEM
                    | ENOBUFS
            )
        )
}

/// Returns `result`, of a step that moved the file at `from` to `to`, or removed it when `to` is
/// `None`, as done when the step failed in a way that may have been done (`may_have_been_done`)
/// and the names show that it was: `from` is surely gone, and `to` holds what went
/// (`BeforeRename::is_at`). A share that did the step and lost its answer otherwise had the file
/// counted as where it was, so its sidecars and marks stayed at the old name for the next file
/// of that name. Anything else at `to`, such as a file that another program put there while it
/// moved the photo away, leaves the error as it is, and so does a look that fails, so that a
/// Move then keeps its log for the next start. This is the one place where a step whose answer
/// was lost is judged done.
fn done_after_all(
    result: std::io::Result<()>,
    from: &Path,
    to: Option<(&Path, BeforeRename)>,
) -> std::io::Result<()> {
    match result {
        Err(e) if may_have_been_done(&e, from) && is_surely_gone(from) => match to {
            Some((to, before)) if !before.is_at(from, to) => Err(e),
            _ => Ok(()),
        },
        result => result,
    }
}

/// Returns where sure looks at both names of a step from `from` to `to` find its file. A failed
/// look tells nothing, and a share may lose the file in a failed step, so only both names tell
/// that the step was done, or that it was not. Only it and `done_after_all` judge a failed step
/// by looks at its names.
pub(crate) fn where_a_step_left_the_file(from: &Path, to: &Path) -> StepLeft {
    if is_surely_gone(from) && is_surely_there(to) {
        return StepLeft::AtNewName;
    }
    match is_surely_gone(to) && is_surely_there(from) {
        true => StepLeft::AtOldName,
        false => StepLeft::CannotTell,
    }
}

/// Returns `result`, of a hard link of `from` that `rename_never_over` made, as the simulated
/// share of a test answers it after the disk (`SimulatedShare::link_answers_already_there`).
/// Returns `result` as it is outside the tests.
fn linked_in_a_test(from: &Path, result: std::io::Result<()>) -> std::io::Result<()> {
    #[cfg(test)]
    let result = simulated_share_after(RawCall::Link, from, result);
    #[cfg(not(test))]
    let _ = from;
    result
}

/// Unlinks `path`, the old name of a file that `unlink_linked` has linked or copied.
fn unlink(path: &Path) -> std::io::Result<()> {
    #[allow(clippy::disallowed_methods)] // the old name, linked or copied at its new one
    std::fs::remove_file(path)
}

/// Syncs the folder that holds `path` to disk, as `sync_folder` does.
pub(crate) fn sync_folder_of(path: &Path) -> std::io::Result<()> {
    match path.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => sync_folder(folder),
        _ => sync_folder(Path::new(".")),
    }
}

/// Syncs `folder` to disk, with the names in it. A rename is on disk only when the folder that
/// holds the name is, not when the file is. A power cut or a USB stick pulled out without
/// unmounting it may otherwise bring the old name back. A folder that cannot be opened (no read
/// bit) or a file system that cannot sync one (some shares) is passed over, as nothing more can
/// be done there. Returns an error only when the disk says that the names did not get there.
pub(crate) fn sync_folder(folder: &Path) -> std::io::Result<()> {
    sync_folder_or_its_file_system(folder, false)
}

/// Syncs the whole file system that holds `folder` to disk: every file written to it and every
/// name given in it, `folder`'s among them. A batch of files is so put on disk with one sync,
/// where a sync of each file would have the disk empty its cache once for each, which takes tens
/// of milliseconds on a USB stick. This holds only on a file system that
/// `is_put_on_disk_by_one_sync` names, which the caller asks first. Returns an error as
/// `sync_folder` does.
pub(crate) fn sync_file_system_of(folder: &Path) -> std::io::Result<()> {
    sync_folder_or_its_file_system(folder, true)
}

/// Returns whether one sync of the whole file system that holds `folder` puts every file written
/// to it on disk as surely as a sync of each file, as `sync_file_system_of` counts on. It reads
/// the type the mount itself has here (`file_ops::mounted_type_or_test`), so that no caller can
/// hand it the type udev found on the disk (`file_system_type`), which an obvious saving would
/// pass on (#165). Returns false when the type cannot be read.
pub(crate) fn is_put_on_disk_by_one_sync(folder: &Path) -> bool {
    crate::files::file_ops::mounted_type_or_test(folder)
        .is_some_and(|kind| sync_of_the_whole_commits(&kind))
}

/// Returns whether one sync of a whole file system of type `kind` puts every file written to it
/// on disk as surely as a sync of each file. `kind` is the type the mount itself has
/// (`mounted_type`), so that a disk through FUSE is "fuseblk", never the type udev found on
/// it: the sync of the whole does not reach the program behind a FUSE
/// mount (ntfs-3g, exfat-fuse, fuse2fs, gocryptfs, rclone), which keeps its own state until a
/// sync of a file asks for it. Only the types named here count. Every other type, an unknown one
/// among them, gets a sync of each file, which is slower but reaches the disk. Of those left out:
/// - eCryptfs and overlayfs are stacked on another file system. Their sync of the whole writes
///   their pages into the one below without syncing it, where a sync of a file syncs the file
///   below.
/// - FAT (vfat, msdos) has no sync of the whole of its own, and ext2's and ntfs3's ask the disk
///   to empty its cache nowhere, so the records could stay in the cache of an SSD while the
///   files' moves reach it. A sync of a file does empty the cache there.
/// - exFAT, HFS+ and ZFS may well empty it too, but that is not sure enough to count on.
/// - SMB and NFS ask the server for no flush, and virtiofs passes it on only from Linux 5.15.
fn sync_of_the_whole_commits(kind: &str) -> bool {
    matches!(
        kind,
        // Their sync of the whole commits their journal or log (ext3, ext4, xfs, bcachefs), their
        // checkpoint (f2fs) or their transaction (btrfs), each written behind a flush of the
        // disk's cache, unless mounted with nobarrier, where a sync of a file does not flush it
        // either. ext3 is mounted by the ext4 driver.
        "ext3" | "ext4" | "xfs" | "btrfs" | "f2fs" | "bcachefs"
            // In memory, with nothing to put on a disk.
            | "tmpfs" | "ramfs"
    )
}

/// Syncs `folder` as `sync_folder` does, or its whole file system when `whole_file_system` is
/// true, as `sync_file_system_of` does.
fn sync_folder_or_its_file_system(folder: &Path, whole_file_system: bool) -> std::io::Result<()> {
    #[cfg(test)]
    FOLDERS_SYNCED.with_borrow_mut(|synced| synced.push(folder.to_owned()));
    #[cfg(test)]
    STEPS_AND_SYNCS.with_borrow_mut(|steps| steps.push(("synced", folder.to_owned())));
    // In a test, the simulated share answers the sync before the disk, and its answer is judged
    // below as the disk's is.
    #[cfg(test)]
    let shared = simulated_share_before(RawCall::SyncFolder, folder);
    #[cfg(not(test))]
    let shared = Ok(());
    #[allow(clippy::disallowed_methods)] // a folder, opened only to sync it
    let synced = shared
        .and_then(|()| std::fs::File::open(folder))
        .and_then(|f| match whole_file_system {
            false => f.sync_all(),
            true => {
                use std::os::fd::AsRawFd;
                #[allow(unsafe_code)]
                // SAFETY: `f` keeps the descriptor open for the call, and syncfs only reads it.
                // The standard library has no syncfs.
                let r = unsafe { libc::syncfs(f.as_raw_fd()) };
                match r {
                    0 => Ok(()),
                    _ => Err(std::io::Error::last_os_error()),
                }
            }
        });
    match synced {
        Err(e)
            if matches!(
                e.raw_os_error(),
                Some(libc::EIO | libc::ENOSPC | libc::EDQUOT)
            ) =>
        {
            Err(e)
        }
        _ => Ok(()),
    }
}

/// Returns `e` told in plain words when it says that the file system cannot rename a file to
/// `to` as Glimt does, which some shares, cloud folders and phones cannot. The words name the
/// type of the mount (fuse.rclone, cifs …), and the system's own words follow in brackets. The
/// kind stays, so callers still match on it.
fn explain_rename_error(e: std::io::Error, to: &Path) -> std::io::Error {
    // EXDEV, ENOSYS and EOPNOTSUPP are what such file systems answer to a rename. EPERM is not
    // among them, because a folder with the sticky bit or a file made immutable gives it on any
    // file system.
    match e.raw_os_error() {
        Some(18 | 38 | 95) => {
            let kind = file_system_type(to.parent().unwrap_or(to));
            let kind = (kind.as_deref()).map_or(
                crate::support::format::ShownText::untranslated("?"),
                shown_type,
            );
            std::io::Error::new(
                e.kind(),
                crate::tf!(
                    "the file system here ({kind}) does not allow this rename, as on some shares, cloud folders and phones ({e})",
                    kind,
                    e
                ),
            )
        }
        _ => e,
    }
}

/// Returns the type of the file system that `path` is on, as /proc/self/mountinfo names it:
/// vfat, cifs, nfs4, fuse.rclone, fuse.gvfsd-fuse and so on. Returns `None` when that cannot be
/// read. The path is taken as it is, not with its links resolved, as that would wait on a share
/// that does not answer. A disk through FUSE, such as exFAT through exfat-fuse or NTFS through
/// ntfs-3g, is only "fuseblk" there, so its type is the one udev found on the disk when udev
/// knows it (not in a container or a Flatpak without the devices).
pub(crate) fn file_system_type(path: &Path) -> Option<String> {
    use crate::images::decode::read_text;
    let mounts = read_mount_table().ok()?;
    file_system_type_in(&mounts, path, |dev| {
        let udev = read_text(format!("/run/udev/data/b{}", String::from_utf8_lossy(dev))).ok()?;
        file_system_type_in_udev(&udev)
    })
}

/// Returns the type of the mount that holds `path`, as /proc/self/mountinfo names it, as
/// `file_system_type` does, but a disk through FUSE as "fuseblk", not as the type udev found on
/// the disk. That is the type of the driver that serves the mount, which decides what its sync
/// does (`is_put_on_disk_by_one_sync`). Returns `None` when that cannot be read.
pub(crate) fn mounted_type(path: &Path) -> Option<String> {
    let mounts = read_mount_table().ok()?;
    mounted_type_in(&mounts, path)
}

/// Returns the place of the mount that holds `path`, as /proc/self/mountinfo names it, which
/// the work on one share has in common. gvfs serves every share through one mount, with a
/// folder for each share in it, so a path there is in the folder of its share. Returns `None`
/// when that cannot be read. The path is taken as it is, as in `file_system_type`.
pub(crate) fn mount_point_of(path: &Path) -> Option<PathBuf> {
    let mounts = read_mount_table().ok()?;
    mount_point_in(&mounts, path)
}

/// Returns the place of the mount in `mountinfo` that holds `path`, as `mount_point_of` does.
fn mount_point_in(mountinfo: &[u8], path: &Path) -> Option<PathBuf> {
    let mounts = mounts_in(mountinfo);
    let mount = mount_holding(&mounts, path)?;
    let share = (mount.kind == b"fuse.gvfsd-fuse")
        .then(|| path.strip_prefix(&mount.at).ok()?.components().next())
        .flatten();
    Some(share.map_or_else(|| mount.at.clone(), |share| mount.at.join(share)))
}

/// Returns where `path` is in its file system: the folder that the mount holding it shows, as
/// /proc/self/mountinfo names it, with the rest of the path below the mount point. A bind mount
/// of /srv/photos at ~/photos gives /srv/photos/2024 for ~/photos/2024, and the empty folder
/// ~/photos under it, while the bind is not mounted, gives /home/u/photos. A whole file system
/// gives the path from its top, whether the host or a Flatpak shows it. Returns `None` when the
/// table cannot be read or does not tell. The path is taken as it is, as in
/// `file_system_type`.
pub(crate) fn path_in_file_system(path: &Path) -> Option<PathBuf> {
    let mounts = read_mount_table().ok()?;
    path_in_file_system_in(&mounts, path)
}

/// Returns where `path` is in its file system by `mountinfo`, as `path_in_file_system` does.
fn path_in_file_system_in(mountinfo: &[u8], path: &Path) -> Option<PathBuf> {
    let mounts = mounts_in(mountinfo);
    let mount = mount_holding(&mounts, path)?;
    let below = path.strip_prefix(&mount.at).ok()?;
    let root = unescape_mount(mount.root);
    Some(match below.as_os_str().is_empty() {
        true => root,
        false => root.join(below),
    })
}

/// Returns the type of the mount in `mountinfo` that holds `path`, as `mounted_type` does.
fn mounted_type_in(mountinfo: &[u8], path: &Path) -> Option<String> {
    file_system_type_in(mountinfo, path, |_| None)
}

/// Returns the file system's type in `udev`, a device's file in /run/udev/data, as blkid
/// found it on the disk. Returns `None` when blkid found none.
fn file_system_type_in_udev(udev: &str) -> Option<String> {
    let kind = (udev.lines().filter_map(|l| l.split_once('=')))
        .find_map(|(key, value)| (key == "E:ID_FS_TYPE").then_some(value))?;
    (!kind.is_empty()).then(|| kind.to_owned())
}

/// Returns the type `kind` (from `file_system_type`) as a text for the user. A FUSE mount
/// without a subtype is named by its source (`type_of`), which can be a URL or a path with a
/// user's name in it, so such a name is shown as plain "fuse". A program's name, the subtype or
/// source of the other FUSE mounts, has only letters, digits and `-_.+`.
pub(crate) fn shown_type(kind: &str) -> crate::support::format::ShownText {
    let is_name = |c: char| c.is_ascii_alphanumeric() || "-_.+".contains(c);
    match kind.strip_prefix("fuse.") {
        Some(source) if !source.chars().all(is_name) => {
            crate::support::format::ShownText::untranslated("fuse")
        }
        _ => crate::support::format::escaped_name(kind),
    }
}

/// Returns whether a mount of type `kind` (from `file_system_type`) may be on another computer or
/// in a cloud. Every type that is not known to be local (`LOCAL_FILE_SYSTEMS`) counts, so ceph,
/// afs, virtiofs, vboxsf and a type that Glimt does not know yet are judged as shares. Before,
/// only a list of shares counted, and every other type was judged as a local disk (#322). A
/// fuseblk mount (NTFS or exFAT on a local disk) is not a share. Every other FUSE mount counts,
/// also a local one such as gocryptfs, so the delete dialog does not call the folder a network
/// folder.
pub(crate) fn is_remote(kind: &str) -> bool {
    !LOCAL_FILE_SYSTEMS.contains(&kind)
}

/// Returns whether a mount of type `kind` (from `file_system_type`) is a network file system,
/// where each look at a file is a round trip to another computer or a cloud: a type other than
/// FUSE that `is_remote` counts (SMB, NFS, 9p, ceph, virtiofs …), or one of the FUSE file
/// systems named in `NETWORK_FUSE`, or a FUSE mount without a subtype whose
/// source is another computer (`names_another_computer`). A local FUSE mount, such as a KDE
/// Vault (gocryptfs, cryfs), a mergerfs pool, bindfs or the Flatpak's document portal, is not,
/// although `is_remote` counts it. The FUSE file systems are named one by one, because a network
/// one left out only has its sizes summed, as before 0.86.0, while a local one taken for a
/// network one would lose them and be called a network folder.
pub(crate) fn is_network(kind: &str) -> bool {
    (kind.strip_prefix("fuse.")).map_or(is_remote(kind) && kind != "fuse", |name| {
        NETWORK_FUSE.contains(&name) || names_another_computer(name)
    })
}

/// Returns whether `source`, the source of a FUSE mount without a subtype, names another
/// computer: a URL ("https://host/dav", as davfs2 gives) or a host's folder
/// ("me@host:/photos"). A local source, a path ("/mnt/a:/mnt/b") or a name, does not.
fn names_another_computer(source: &str) -> bool {
    let host = source.split_once(':').map(|(host, _)| host);
    source.contains("://") || host.is_some_and(|host| !host.is_empty() && !host.contains('/'))
}

/// Returns the types of the mounts whose mount points are in the folders below `dir`, as
/// /proc/self/mountinfo names them, a disk through FUSE as "fuseblk". Returns none when the
/// table cannot be read. The path is taken as it is, as in `file_system_type`.
pub(crate) fn mounted_types_below(dir: &Path) -> Vec<String> {
    let mountinfo = read_mount_table().unwrap_or_default();
    mounted_types_below_in(&mountinfo, dir)
}

/// Returns the types of the mounts in `mountinfo` below `dir`, as `mounted_types_below` does.
fn mounted_types_below_in(mountinfo: &[u8], dir: &Path) -> Vec<String> {
    (mounts_in(mountinfo).iter())
        .filter(|m| m.at != dir && m.at.starts_with(dir))
        .map(type_of)
        .collect()
}

/// Returns the mounts in the folders below `dir`, each as its mount point and what it shows
/// there: its type, its source and the folder of its file system. A mount made again, as an
/// automount is after it was let go, is the same one. Returns none when the table cannot be
/// read.
pub(crate) fn mounts_below(dir: &Path) -> HashSet<(PathBuf, OsString)> {
    let mountinfo = read_mount_table().unwrap_or_default();
    (mounts_in(&mountinfo).into_iter())
        .filter(|m| m.at != dir && m.at.starts_with(dir))
        .map(|m| {
            (
                m.at,
                OsString::from_vec([m.kind, m.source, m.root].join(&b' ')),
            )
        })
        .collect()
}

/// Returns the type of the mount in `mountinfo`, the bytes of /proc/self/mountinfo, that holds
/// `path`. It goes down from the top mount through the mounts on each one, as the kernel walks
/// a path. Of the mounts on one mount that start the path, the one with the shortest mount
/// point hides the others, because a longer one could only have been put there before it. Of
/// two at the same place, the later one is on top. The text is read as bytes, because a mount
/// point may have a name that is not UTF-8. `device_type` gives the type of a fuseblk mount's
/// disk from its device's numbers.
fn file_system_type_in(
    mountinfo: &[u8],
    path: &Path,
    device_type: impl Fn(&[u8]) -> Option<String>,
) -> Option<String> {
    file_system_type_among(&mounts_in(mountinfo), path, device_type)
}

/// Reads the mount table, /proc/self/mountinfo, the system's own file of each mount's place,
/// type and source. It is the one read of that file, and the check of the reads on a share
/// (`source_rules::background_reads_on_a_share_go_through_the_gate`) knows it by its name for
/// no read of the user's files.
fn read_mount_table() -> std::io::Result<Vec<u8>> {
    crate::images::decode::read_limited("/proc/self/mountinfo")
}

/// Returns the mounts of `mountinfo`, the bytes of /proc/self/mountinfo, each line that is whole.
fn mounts_in(mountinfo: &[u8]) -> Vec<Mount<'_>> {
    #[cfg(test)]
    MOUNT_TABLES_PARSED.set(MOUNT_TABLES_PARSED.get() + 1);
    (mountinfo.split(|&b| b == b'\n'))
        .filter_map(mount_line)
        .collect()
}

/// Returns the type of the mount among `mounts` that holds `path`, as `file_system_type_in`
/// does, for a caller that looks up many paths in one table parsed once.
fn file_system_type_among(
    mounts: &[Mount],
    path: &Path,
    device_type: impl Fn(&[u8]) -> Option<String>,
) -> Option<String> {
    let found = mount_holding(mounts, path)?;
    (found.kind == b"fuseblk")
        .then(|| device_type(found.dev))
        .flatten()
        .or_else(|| Some(type_of(found)))
}

/// Returns the type of `mount` as Glimt names it: the type that /proc/self/mountinfo gives, and
/// for a FUSE mount without a subtype, plain "fuse", "fuse." with the mount's source. Such a
/// program gives its own name as the source (blobfuse2, go-mtpfs) or what it serves (davfs2's
/// URL), so that `is_network` can tell a network one from a local one (#257). Any other source,
/// also one plain word, is left out, as it can be a user's name or a folder of theirs, and the
/// type is then plain "fuse" (#320).
fn type_of(mount: &Mount) -> String {
    let source = String::from_utf8_lossy(mount.source);
    let tells = NETWORK_FUSE.contains(&&*source) || names_another_computer(&source);
    match mount.kind == b"fuse" && tells {
        true => format!("fuse.{source}"),
        false => String::from_utf8_lossy(mount.kind).into_owned(),
    }
}

/// Returns the mount of `mounts` that holds `path`, as `file_system_type_in` finds it. A path
/// through a descriptor (`path_through`) is looked up by the opened folder's own path. Returns
/// `None` when no mount holds it, when a chroot leaves it unknown, or when the descriptor's link
/// cannot be read.
fn mount_holding<'a>(mounts: &'a [Mount<'a>], path: &Path) -> Option<&'a Mount<'a>> {
    // A path through a descriptor is on the opened folder's mount, not on /proc.
    let path = &*named_without_descriptor(path)?;
    let ids: std::collections::HashSet<&[u8]> = mounts.iter().map(|m| m.id).collect();
    // The top mounts are those whose parent is not in the table, or which are their own parent.
    let on = |m: &Mount, under: Option<&[u8]>| match under {
        Some(id) => m.parent == id && m.id != id,
        None => !ids.contains(m.parent) || m.parent == m.id,
    };
    let (mut under, mut found) = (None, None);
    // Each step goes one mount further down, so a table that loops ends too.
    for _ in 0..mounts.len() {
        // Backwards, so that of two at the same place the later one is the first found.
        let mut here = (mounts.iter().rev()).filter(|m| on(m, under) && path.starts_with(&m.at));
        let Some(next) = here.clone().min_by_key(|m| m.at.as_os_str().len()) else {
            break;
        };
        // A chroot shows several top mounts when they are on mounts outside it. Which of them a
        // path reaches depends on whether each was mounted before the chroot was made, which
        // the table does not tell, so the type is not known.
        if under.is_none() && here.any(|m| m.at != next.at) {
            return None;
        }
        under = Some(next.id);
        found = Some(next);
    }
    found
}

/// Returns whether the mount that holds `path` is one at whose top the host's gio puts a trash
/// too: a whole file system, a whole btrfs subvolume, or a folder that the host mounted on a
/// folder of another disk. gio walks up from a file while the folder above is on the same
/// device, so it stops at such a mount's top. Returns `false` for a mount of a folder that the
/// Flatpak made of a host's folder at its own path, and also when /proc/self/mountinfo cannot be
/// read or does not tell. The path is taken as it is, as in `file_system_type`.
pub(crate) fn is_mounted_whole(path: &Path) -> bool {
    let mounts = read_mount_table().unwrap_or_default();
    is_mounted_whole_in(&mounts, path)
}

/// Returns whether the mount in `mountinfo`, the bytes of /proc/self/mountinfo, that holds
/// `path` is one at whose top the host's gio puts a trash too (`is_mounted_whole`).
///
/// A mount of a folder is told by the mount that holds the folder above its mount point. The
/// Flatpak's own mounts are on the top mount of its sandbox, a tmpfs the host does not have, so
/// the host's folder above is not seen, and the mount is refused. A mount on a mount seen is the
/// host's, carried into the sandbox, as is one on the Flatpak's mount of a host's folder: gio
/// stops at its top when the folder above is on another device, and walks on past it when it is
/// on the same one. Before, a folder mounted at a place of the same name counted as the
/// Flatpak's, so the host's bind of /photos at ~/photos got no trash (#161), and one of another
/// name on the sandbox's top counted as the host's, so a bind of /srv/photos at /pictures got
/// a trash at /pictures where gio, on the host, walks up to / (#162).
fn is_mounted_whole_in(mountinfo: &[u8], path: &Path) -> bool {
    let mounts = mounts_in(mountinfo);
    let Some(mount) = mount_holding(&mounts, path) else {
        return false;
    };
    let root = unescape_mount(mount.root);
    // The root of a btrfs mount starts with its subvolume, which the host mounted whole.
    let subvol = (mount.kind == b"btrfs")
        .then(|| (mount.options.split(|&b| b == b',')).find_map(|o| o.strip_prefix(b"subvol=")))
        .flatten()
        .map(unescape_mount);
    let folder = (subvol.as_deref()).and_then(|subvol| root.strip_prefix(subvol).ok());
    if folder.unwrap_or(&root).file_name().is_none() {
        return true;
    }
    let ids: std::collections::HashSet<&[u8]> = mounts.iter().map(|m| m.id).collect();
    let above = (mount.at.parent()).and_then(|above| mount_holding(&mounts, above));
    above.is_some_and(|above| {
        let is_top = !ids.contains(above.parent) || above.parent == above.id;
        !is_top && above.dev != mount.dev
    })
}

/// Returns a line of /proc/self/mountinfo as a `Mount`. Returns `None` for a line that is not
/// whole. The fields are the mount's id, its parent's id, the device, the folder of the file
/// system that is mounted, the mount point and the mount's options. Optional fields follow,
/// ended by a lone "-", and then the type, the source and the file system's options.
fn mount_line(line: &[u8]) -> Option<Mount<'_>> {
    let mut fields = line.split(|&b| b == b' ');
    let (id, parent, dev) = (fields.next()?, fields.next()?, fields.next()?);
    let (root, at) = (fields.next()?, unescape_mount(fields.next()?));
    let mut after = fields.skip_while(|f| *f != b"-").skip(1);
    let kind = after.next()?;
    let (source, options) = (
        after.next().unwrap_or_default(),
        after.next().unwrap_or_default(),
    );
    Some(Mount {
        id,
        parent,
        dev,
        root,
        at,
        kind,
        source,
        options,
    })
}

/// Returns the mount point `at` of /proc/self/mountinfo as a path. The kernel writes a space, a
/// tab, a line break and a backslash in it as a backslash and three octal digits.
fn unescape_mount(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    let (mut out, mut i) = (Vec::new(), 0);
    while i < bytes.len() {
        match bytes.get(i..i + 4) {
            Some([b'\\', digits @ ..]) if digits.iter().all(|d| (b'0'..=b'7').contains(d)) => {
                out.push(
                    digits
                        .iter()
                        .fold(0u8, |n, d| n.wrapping_mul(8) + (d - b'0')),
                );
                i += 4;
            }
            _ => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    PathBuf::from(std::ffi::OsString::from_vec(out))
}

/// Give `from` the name `to` in one step, never over a file there: renameat2 with
/// RENAME_NOREPLACE (Linux 3.15; glibc 2.28, the release's baseline). Its error is the call's
/// own, which `is_no_one_step` tells where the file system may have no such flag. Only for
/// `rename_never_over` and its probe (`probe_renames`).
fn rename_noreplace(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let (from, to) = (
        std::ffi::CString::new(from.as_os_str().as_bytes())?,
        std::ffi::CString::new(to.as_os_str().as_bytes())?,
    );
    #[allow(unsafe_code)]
    // SAFETY: two valid C strings for the call's duration; renameat2 reads them and touches
    // nothing else of ours.
    let r = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if r == 0 {
        return Ok(());
    }
    Err(std::io::Error::last_os_error())
}

/// Returns whether `rename_noreplace` failed with the error `e` in a way that a file system
/// without RENAME_NOREPLACE answers: EINVAL and ENOSYS, the flag or the call is not there, and
/// ENOTSUP, not on this file system. A folder renamed into itself answers EINVAL too, so it
/// tells nothing on a file system whose probe found the flag (`rename_facts`). The simulated
/// share of a test answers `Unsupported`.
fn is_no_one_step(e: &std::io::Error) -> bool {
    use libc::{EINVAL, ENOSYS, ENOTSUP};
    e.kind() == std::io::ErrorKind::Unsupported
        || matches!(e.raw_os_error(), Some(EINVAL | ENOSYS | ENOTSUP))
}

/// Copies `from` to `to`, never over a file there, also one another window put there a moment
/// ago: the copy is written under a hidden name and then given its own with `rename_never_over`
/// (`copy_whole`). A copy leaves its source as it is, so it takes no proof that `from` may be
/// changed. Its folder is not synced: nothing is lost when its name does not reach the disk, and
/// a folder sync for each file would make a copy of many small files to a USB stick up to twice
/// as slow. Returns the fingerprint of the file at `from` as it was when it was opened.
pub(crate) fn copy_never_over(from: &Path, to: &Path) -> Stepped<FileFingerprint> {
    let copied = copy_whole(from, to, (Transfer::Copy, None), &|| false);
    Stepped::judged(copied.map_err(|e| StepError::new(e, from, to)))
}

/// Moves the file at the name `from` to `to`, never over a file there: a rename with
/// `rename_never_over`, whose folder its caller syncs, or to another file system a copy
/// (`copy_whole`), on disk with its folder, and then the unlink of `from`, while `from` still
/// holds the file copied (`still_the_file_copied`). The name moved comes as the proof that it may
/// be changed (`Checked`).
pub(crate) fn move_never_over(from: Checked<'_>, to: &Path) -> Stepped<Renamed> {
    move_never_over_until_stopped(from, to, &|| false)
}

/// Takes back a `copy_never_over` or `move_never_over` of `from` to `to` whose sidecar could not
/// follow, so that the file and its sidecar stay together. A move goes back to `from`, on disk with
/// its folder, as the window then counts the file as never moved. A copy is removed, but only while
/// `from` is surely there, so that the copy is never the only one left. The error is judged by
/// `to`, the name the file is taken back from, which comes as the proof that it may be changed.
pub(crate) fn put_file_back(from: &Path, at: Checked<'_>, was: Transfer) -> Stepped<()> {
    Stepped::judged(put_file_back_unjudged(from, at, was))
}

/// Takes a step back as `put_file_back` does, for it to judge.
fn put_file_back_unjudged(from: &Path, at: Checked<'_>, was: Transfer) -> Result<(), StepError> {
    let to = at.path;
    if was == Transfer::Move {
        let renamed = move_unjudged(at, from, &|| false)?;
        return renamed
            .sync_folder_of(from)
            .map_err(|e| StepError::new(e, to, from));
    }
    // The original that is not there is told as the other steps tell it, in the user's
    // language, and of no kind that `found_nothing` reads, as the copy at `to` is still there.
    if !is_surely_there(from) {
        let not_there = std::io::Error::other(gone_meanwhile());
        return Err(StepError::new(not_there, to, from));
    }
    // A copy just made, whose original is still there. A remove whose answer was lost counts as
    // done when the copy's name is surely gone (`done_after_all`).
    let removed = done_after_all(remove_unsettled(at), to, None);
    removed.map_err(|e| StepError::new(e, to, from))
}

/// Deletes the file at the name `checked` for good, without the trash. A delete whose answer was
/// lost counts as done when the name is surely gone (`done_after_all`), and says so.
pub(crate) fn remove_checked(checked: Checked<'_>) -> Stepped<RemoveAnswered> {
    let path = checked.path;
    let e = match remove_unsettled(checked) {
        Ok(()) => return Stepped(StepOutcome::Done(RemoveAnswered::Done)),
        Err(e) => e,
    };
    match done_after_all(Err(e), path, None) {
        Ok(()) => Stepped(StepOutcome::Done(RemoveAnswered::AfterAnError)),
        Err(e) => Stepped::judged(Err(StepError::new(e, path, path))),
    }
}

/// Deletes the file at the name `checked` for good, as `remove_checked` does, with no judgement
/// of its error.
fn remove_unsettled(checked: Checked<'_>) -> std::io::Result<()> {
    // In a test, a share that plays a power cut keeps a name of the file first.
    #[cfg(test)]
    simulated_share_before(RawCall::Remove, checked.path)?;
    #[allow(clippy::disallowed_methods)] // the one delete of a user's file, looked at right before
    let removed = std::fs::remove_file(checked.path);
    #[cfg(test)]
    if removed.is_ok() {
        STEPS_AND_SYNCS.with_borrow_mut(|steps| steps.push(("removed", checked.path.to_owned())));
    }
    // In a test, a share may do the delete and lose its answer.
    #[cfg(test)]
    let removed = simulated_share_after(RawCall::Remove, checked.path, removed);
    removed
}

/// Copies `from`, the photo the user picked there with the fingerprint `picked`, as
/// `copy_never_over` does, under a hidden name beside `to`, which it takes only once its caller
/// has copied the photo's sidecars (`CopyMade::take_its_name`). It stops inside a large file when
/// `is_stopped` says so. The copy is made in parts of a few megabytes, and `is_stopped` is asked
/// before each. A stopped copy leaves no part of the file. The file opened is held to the one
/// picked (`is_the_file_picked`), so that a file that another program put at the name after the
/// look before the copy is never copied in its place (#347). Returns the copy made, and
/// `Interrupted` when stopped, and an error that `StepError::is_not_the_file_picked` tells when
/// the file opened was another.
pub(crate) fn copy_never_over_until_stopped(
    from: &Path,
    to: &Path,
    picked: FileFingerprint,
    is_stopped: &dyn Fn() -> bool,
) -> Stepped<CopyMade> {
    let made = copy_under_a_hidden_name(from, to, (Transfer::Copy, Some(picked)), is_stopped);
    Stepped::judged(made.map_err(|e| StepError::new(e, from, to)))
}

/// Moves `from` to `to` as `move_never_over` does, and stops inside a large file that is copied to
/// another file system when `is_stopped` says so. That copy is made in parts of a few megabytes,
/// and `is_stopped` is asked before each. A stopped move leaves the file where it was, and no
/// part of it at `to`. Returns `Interrupted` when stopped.
pub(crate) fn move_never_over_until_stopped(
    checked: Checked<'_>,
    to: &Path,
    is_stopped: &dyn Fn() -> bool,
) -> Stepped<Renamed> {
    Stepped::judged(move_unjudged(checked, to, is_stopped))
}

/// Moves as `move_never_over_until_stopped` does, for file_io's own steps built on it, which
/// judge their own result where they return it.
fn move_unjudged(
    checked: Checked<'_>,
    to: &Path,
    is_stopped: &dyn Fn() -> bool,
) -> Result<Renamed, StepError> {
    let from = checked.path;
    #[cfg(test)]
    let moved = (simulated_share_before(RawCall::Move, from))
        .map_err(|e| StepError::new(e, from, to))
        .and_then(|()| rename_unjudged(checked, to));
    #[cfg(not(test))]
    let moved = rename_unjudged(checked, to);
    match moved {
        // The copy is on disk with its name before the source goes: a stick pulled out right
        // after must not lose both.
        Err(e) if e.crosses_devices() => (copy_whole(from, to, (Transfer::Move, None), is_stopped))
            .and_then(|at_open| sync_folder_of(to).map(|()| at_open))
            .and_then(|at_open| still_the_file_copied(from, to, at_open))
            .and_then(|()| unlink_linked(from, to))
            .map(|()| Renamed(()))
            .map_err(|e| StepError::new(e, from, to)),
        done => done,
    }
}

/// Copies the file at `from` to `to` for a copy or a move (`transfer`), never over a file there.
/// It is written under a hidden name and given its own when whole, so a copy cut short (a full
/// disk, Glimt closed, a stick pulled out) never looks like the file. When the file was picked
/// with a fingerprint (`picked`), a file opened that is not the one picked is refused before
/// its copy takes the name (`NotTheFilePicked`). Returns the fingerprint of the file at `from` as
/// it was when it was opened to be copied.
fn copy_whole(
    from: &Path,
    to: &Path,
    how: (Transfer, Option<FileFingerprint>),
    is_stopped: &dyn Fn() -> bool,
) -> std::io::Result<FileFingerprint> {
    let made = copy_under_a_hidden_name(from, to, how, is_stopped)?;
    let named = name_the_copy(&made.part, to, made.copied);
    // A copy that took its name has no part left to remove.
    remove_copy_made(&made.part);
    named
}

/// Copies the file at `from` for a copy or a move (`transfer`) under a hidden name beside `to`,
/// where nothing may be, as `copy_whole` does before the copy takes its name. Returns the copy
/// made. Returns otherwise the error, and no part of the copy is left.
fn copy_under_a_hidden_name(
    from: &Path,
    to: &Path,
    (transfer, picked): (Transfer, Option<FileFingerprint>),
    is_stopped: &dyn Fn() -> bool,
) -> std::io::Result<CopyMade> {
    if !is_surely_gone(to) {
        return Err(std::io::ErrorKind::AlreadyExists.into());
    }
    // shortcut: a third close (which waits for nothing), a kill, a power cut or a stick pulled
    // out leaves the part under this hidden name, a photo's whole copy among them when it comes
    // after the copies of its sidecars took their names, and nothing removes it later; sweep the
    // .glimt-tmp-* parts at the next start if they are ever seen in numbers.
    let part = tmp_path(to);
    // The part's writer is closed before the part takes its name, as a mount that sends a file
    // at its close (rclone, MTP) holds it whole only then.
    let copied = copy_into(from, create_copy_at(&part)?, transfer, is_stopped);
    let copied = copied.and_then(|copied| match picked {
        Some(picked) if !is_the_file_picked(from, picked, copied.at_open)? => {
            let not_picked = crate::support::lang::tr("the file was changed meanwhile");
            Err(std::io::Error::other(NotTheFilePicked(not_picked)))
        }
        _ => Ok(copied),
    });
    match copied {
        Ok(copied) => Ok(CopyMade {
            from: from.to_path_buf(),
            part,
            to: to.to_path_buf(),
            copied,
        }),
        Err(e) => {
            remove_copy_made(&part);
            Err(e)
        }
    }
}

/// Gives the copy `copied`, written whole under the hidden name `part`, the name `to`, never over
/// a file there. A part that did not take its name is left for its caller to remove. Returns the
/// fingerprint of the file copied as it was when it was opened, once the name holds all of the
/// copy (`CopyWritten::whole_at`), and else the error.
fn name_the_copy(part: &Path, to: &Path, copied: CopyWritten) -> std::io::Result<FileFingerprint> {
    // The copy's hidden part, which `create_copy_at` made new.
    let checked = Checked { path: part };
    // Glimt's own: the copy's hidden part, given its name never over a file.
    let renamed = rename_unjudged(checked, to).map_err(StepError::into_io_error)?;
    renamed.stands_alone(StandsAlone::Copy);
    // The size is that written from `from`, so a part that its own close did not send whole is
    // found here too. A copy that may still be at its name is told by that name, and counts as
    // a step that may have been done, as the file may be under both names (#344).
    copied.whole_at(to).map_err(|not_whole| match not_whole {
        NotWhole::NothingLeft(e) => e,
        NotWhole::MayBeLeft(e) => {
            let name = shown_path(to);
            let text = crate::tf!("{e}; the copy may be left at {name}", e, name);
            std::io::Error::new(e.kind(), MayBeUnderBothNames(text))
        }
    })
}

/// Makes the hidden name `name` of a copy's part new (create_new), private while it is written,
/// so that a private photo copied into a shared folder is not readable there until it gets its
/// own permissions (`copy_into`). Returns AlreadyExists when the name is taken, also by a link
/// that points nowhere, so that nothing there is written over.
fn create_copy_at(name: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    #[allow(clippy::disallowed_methods)] // a copy's hidden part, made new
    let created = (std::fs::OpenOptions::new().write(true).create_new(true))
        .mode(0o600)
        .open(name);
    created
}

/// Copies the file at `from` into `out`, a copy that `create_copy_at` made new, and stops inside
/// a large file when `is_stopped` says so. The copy gets the mode and time of the file opened,
/// its extended attributes (with its ACL for a move, as mv keeps it), and is put on disk.
/// `out` is closed when this returns, as it is taken whole. Returns the copy written, whose
/// name its caller looks at before it counts on the copy (`CopyWritten::whole_at`).
fn copy_into(
    from: &Path,
    mut out: std::fs::File,
    transfer: Transfer,
    is_stopped: &dyn Fn() -> bool,
) -> std::io::Result<CopyWritten> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    // In a test, another program may act right before the open and right after it.
    #[cfg(test)]
    simulated_share_before(RawCall::OpenToCopy, from)?;
    // Its time kept, as mv does (sorting by date), and on disk before it takes its name.
    let mut f = crate::images::decode::open_regular(from)?;
    // The mode and time are those of the file opened, not of whatever has the name after the
    // copy. So is the fingerprint by which a move tells before it unlinks the name that it still
    // holds the file copied, as a new version saved at the name right after the open would else
    // pass that look (#175).
    #[cfg(test)]
    simulated_share_before(RawCall::OpenedToCopy, from)?;
    let meta = look_at_open(&f).metadata()?;
    let at_open = fingerprint_from(from, &meta);
    let written = copy_until_stopped(&mut f, &mut out, is_stopped)?;
    // Its read, write and run bits, as cp gives them: not set-user-ID, set-group-ID or sticky,
    // which a copy owned by this user would carry for its owner.
    let mode = std::fs::Permissions::from_mode(meta.mode() & 0o777);
    // Through the open file, so that a link put at the copy's name meanwhile is not followed to
    // a file of the user's.
    out.set_permissions(mode)?;
    #[allow(clippy::disallowed_methods)] // the copy's time, as mv keeps it
    out.set_modified(meta.modified()?)?;
    // A copy leaves the ACL, as cp does without -p, and a move keeps it, as mv does.
    copy_extended_attributes(from, &out, transfer == Transfer::Move);
    out.sync_all()?;
    // The writer's look at the copy itself tells a copy cut short at its name from a file that
    // another program put there meanwhile (`holds_all_written`).
    let writer = look_at_open(&out).metadata()?;
    drop(out);
    // A copy closed is a step from `from` for a test's simulated share, whose rules can then
    // fail the looks at the copy's name, as a mount whose upload at the close failed.
    #[cfg(test)]
    crate::support::test_support::simulated_share_after_step(from, &Ok(()));
    Ok(CopyWritten {
        at_open,
        written,
        writer,
    })
}

/// Looks whether the name `name`, where Glimt wrote a file whole (a copy, a temporary file) and
/// has closed its writer, holds all of it: a regular file of `written` bytes. `writer` is what
/// the writer's own look found of the file before the close. The standard library drops the
/// error of a close. On a mount that sends a file at its close (rclone with its default
/// --vfs-cache-mode off, MTP), where a sync does nothing, an upload that failed shows only at
/// this look. Returns EIO, as a sync that failed does, when the name is gone, holds no regular
/// file or a file of another size, and the look's own error when the look failed. A file of
/// another size there is removed (`remove_copy_made`) only when it is the file written
/// (`is_the_file_written`), as it is then that file cut short. Another file, such as one that
/// another program renamed onto the name meanwhile, or one on a file system that gives every
/// file inode 0, is left as it is. Says whether what Glimt wrote may be left at the name.
fn holds_all_written(
    name: &Path,
    written: u64,
    writer: &std::fs::Metadata,
) -> Result<(), NotWhole> {
    use crate::images::save::disk_identity_from_metadata;
    let eio = || std::io::Error::from_raw_os_error(libc::EIO);
    let found = match look_at(name) {
        Look::There(meta, _) if meta.is_file() && meta.len() == written => return Ok(()),
        Look::There(meta, _) => meta,
        Look::Gone(_) => return Err(NotWhole::NothingLeft(eio())),
        Look::CannotTell(e, _) => return Err(NotWhole::MayBeLeft(e)),
    };
    let of = |meta: &std::fs::Metadata| {
        let id = disk_identity_from_metadata(name, meta).ok();
        (id, meta.created().ok())
    };
    match (found.is_file(), is_the_file_written(of(writer), of(&found))) {
        (false, _) | (true, Some(false)) => Err(NotWhole::NothingLeft(eio())),
        (true, None) => Err(NotWhole::MayBeLeft(eio())),
        (true, Some(true)) => {
            remove_copy_made(name);
            match is_surely_gone(name) {
                true => Err(NotWhole::NothingLeft(eio())),
                false => Err(NotWhole::MayBeLeft(eio())),
            }
        }
    }
}

/// Returns whether the file `found` at a name is the file `written` that Glimt wrote there,
/// each by its identity (device and inode) and its birth time: `None` when they have one
/// identity and either birth time cannot be read. A file system may give the inode of Glimt's
/// file, unlinked by another program, at once to a new file, which that program then renames
/// onto the name, so the identity alone does not tell them apart (#344). A file without an
/// identity is never the one written.
fn is_the_file_written(
    (written_id, written_birth): FileWritten,
    (found_id, found_birth): FileWritten,
) -> Option<bool> {
    if written_id.is_none() || written_id != found_id {
        return Some(false);
    }
    Some(written_birth? == found_birth?)
}

/// Removes the file at `name` that Glimt wrote a moment before: a copy's hidden part that
/// `create_copy_at` made new, when the copy failed or did not take its own name, or a file that
/// its name holds cut short (`holds_all_written`). A copy that took its name has left nothing at
/// its hidden part.
fn remove_copy_made(name: &Path) {
    #[allow(clippy::disallowed_methods)] // a copy's hidden part, or a file Glimt wrote cut short
    // Not told: a copy that failed is told by its own error, and one that took its name has
    // nothing left here to remove.
    let _ = std::fs::remove_file(name);
}

/// Looks, right before a move to another disk unlinks `from`, whether `from` still holds the
/// file that was copied to `to`, whose fingerprint was `at_open` when it was opened. A copy
/// takes minutes for a video, and a sync client or an editor may save a new version at the name
/// meanwhile. Unlinking the name then would lose that version, so both names are kept, and the
/// error says so. A look that fails keeps both names too. The name is looked at through a link,
/// as the file was opened through it.
// shortcut: a version saved at `from` between this look and the unlink is still lost, as no
// call unlinks a name only while it holds a given file; rename `from` to a hidden name first
// and look there, if a sync client is ever seen to save in that moment.
fn still_the_file_copied(from: &Path, to: &Path, at_open: FileFingerprint) -> std::io::Result<()> {
    let Err(e) = is_still_the_file_copied(from, at_open) else {
        return Ok(());
    };
    let (from, to) = (shown_path(from), shown_path(to));
    Err(std::io::Error::other(crate::tf!(
        "{from} was left where it was after it was copied to {to}, so the file is under both names: {e}",
        from,
        to,
        e
    )))
}

/// Looks whether `from` still holds the file that a copy opened there, whose fingerprint was
/// `at_open` then, through a link as the copy opened it. Returns the error to tell when it does
/// not: another file has its name or it was written since (`changed_meanwhile`), it is gone
/// (`gone_meanwhile`), or the look failed, with the look's own error.
fn is_still_the_file_copied(from: &Path, at_open: FileFingerprint) -> std::io::Result<()> {
    match fingerprint_looked(from, true) {
        Ok(now) if same_fingerprint(at_open, now) => Ok(()),
        Ok(_) => Err(changed_meanwhile()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(gone_meanwhile()),
        Err(e) => Err(e),
    }
}

/// Returns whether the file that a copy of `from` opened, whose fingerprint was `at_open` then,
/// is the file picked at that name, whose fingerprint was `picked`. A link was picked by its own
/// fingerprint, which no file opened through it has: when the name still holds that link, the
/// file it leads to now is the one picked. Returns the look's error when the name cannot be
/// looked at.
// shortcut: a file that a link picked leads to, which another program swaps between the pick
// and the copy's open, is copied, as the link was picked and not the file; take the file's
// fingerprint through the link at the pick too if links to photos are ever seen swapped so.
fn is_the_file_picked(
    from: &Path,
    picked: FileFingerprint,
    at_open: FileFingerprint,
) -> std::io::Result<bool> {
    if same_fingerprint(picked, at_open) {
        return Ok(true);
    }
    let meta = look(from, false)?;
    let is_the_link_picked =
        meta.file_type().is_symlink() && same_fingerprint(picked, fingerprint_from(from, &meta));
    Ok(is_the_link_picked && same_fingerprint(fingerprint_looked(from, true)?, at_open))
}

/// Copies all of `from` to `to` in parts, and stops before the next part when `is_stopped`
/// says so. Each part is an `io::copy`, which the kernel does without passing the bytes
/// through Glimt where it can. Returns the number of bytes copied, and `Interrupted` when
/// stopped.
fn copy_until_stopped(
    from: &mut std::fs::File,
    to: &mut std::fs::File,
    is_stopped: &dyn Fn() -> bool,
) -> std::io::Result<u64> {
    // Small in the tests, so that a stop inside a file needs no file of many megabytes.
    const PART: u64 = if cfg!(test) { 4 << 10 } else { 8 << 20 };
    let mut copied = 0;
    loop {
        if is_stopped() {
            let stopped = StoppedByTheUser;
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                stopped,
            ));
        }
        match crate::images::decode::copy_limited(from, to, PART)? {
            0 => return Ok(copied),
            part => copied += part,
        }
    }
}

/// A file the windows share, changed as it is now: under its lock, read whole (one not there
/// yet is empty), `change` gives its new contents and what the caller keeps, and it is written
/// whole or not at all. One that is there but cannot be read is not written over, as all it
/// holds would be lost: the error says why. The one way the settings, the marks, the keyword
/// tree, the sort manager's folders and the recent list are written again, so another window's
/// change made meanwhile stays; clippy refuses `file_lock` elsewhere (collections keep their
/// own `collections::edit` and `rename`, which must not make one that went).
pub fn edit_shared<T>(
    path: &Path,
    change: impl FnOnce(&[u8]) -> (Vec<u8>, T),
) -> std::io::Result<T> {
    // The folder first: without it there is no lock file, and the first write had no lock.
    // Not told: without the folder the write below fails, and that failure is returned.
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
    #[allow(clippy::disallowed_methods)] // the one place, with collections::edit and rename
    let _held = file_lock(path);
    let old = read_or_none(path)?.unwrap_or_default();
    let (new, keep) = change(&old);
    // A change that changes nothing is not written, so the file keeps its stamp and the other
    // windows do not read it again.
    if new != old {
        replace_file(path, new)?;
    }
    Ok(keep)
}

/// A file the windows share removed under its lock, as `edit_shared` changes one: another
/// window's change cannot land after it and bring back what was cleared. A failure is told,
/// because the list cleared would come back at the next start.
pub fn remove_shared(path: &crate::files::config::OwnPath) {
    if !is_surely_there(path) {
        return;
    }
    #[allow(clippy::disallowed_methods)] // as edit_shared
    let _held = file_lock(path);
    remove_own_or_tell(path);
}

/// Removes `path`, a file or folder of Glimt's own that config.rs names: the state file, the
/// recent file, a saved list or their folder, or the marks file's old name. It takes the path as
/// a `config::OwnPath`, which only config.rs makes, so that no file of the user's goes as one of
/// Glimt's own, and no job log goes without its proof (`remove_job_log`). A name that is gone
/// already counts as removed. Its result is never dropped
/// (`source_rules::write_results_are_not_dropped`).
pub fn remove_own(path: &crate::files::config::OwnPath) -> std::io::Result<()> {
    remove_own_path(path, OwnName::FileOrFolder)
}

/// Removes `path`, a file or folder of Glimt's own: one that config.rs names (`remove_own`), a
/// job log with its proof (`remove_job_log`), or a file that file_io has just made itself
/// (`open_if_unlocked`). It is private, so that no other module removes a path it names itself.
/// A name that is gone already counts as removed. A name that is `OwnName::File` is unlinked
/// as a file, which a folder put at the name refuses (EISDIR).
fn remove_own_path(path: &Path, kind: OwnName) -> std::io::Result<()> {
    #[allow(clippy::disallowed_methods)] // the one way Glimt's own files are removed, below
    let (remove_file, remove_dir_all) = (
        std::fs::remove_file::<&Path>,
        std::fs::remove_dir_all::<&Path>,
    );
    // In a test, a share may upload an empty file after its removal, as rclone does.
    #[cfg(test)]
    let uploaded_late = crate::support::test_support::simulated_share_uploads_late(path);
    let removed = match kind {
        // Glimt's own: a probe's name, never a folder.
        OwnName::File => remove_file(path),
        OwnName::FileOrFolder => match look_at(path).metadata() {
            // Glimt's own: a folder: the saved lists' folder, a log's hidden folder, or a folder
            // of the old logs.
            Ok(meta) if meta.is_dir() => remove_dir_all(path),
            // Glimt's own: a plan, a log or a state file.
            Ok(_) => remove_file(path),
            // A failed look says nothing of what is there, so nothing is removed.
            Err(e) => Err(e),
        },
    };
    #[cfg(test)]
    if let (Ok(()), Some(upload)) = (&removed, uploaded_late) {
        upload();
    }
    match removed {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

/// `remove_own`, with a failure told through `save_failed`. Returns whether `path` is gone.
pub fn remove_own_or_tell(path: &crate::files::config::OwnPath) -> bool {
    told_unless_removed(path, remove_own(path))
}

/// Removes the job log or plan at `log`, or a hidden folder that a kill left in the folder of the
/// logs (`job_log::logs_left_by_a_kill`), the one way any of them is removed. It takes
/// the path as a `job_log::JobLogPath`, which only job_log makes, so that no file of the user's
/// goes as a log, and the proof `job_log::Sure`, which only a sure answer makes, so that no log
/// goes after a look or a write that could not tell. No other removal takes a log: `remove_own`
/// takes a `config::OwnPath`, and the raw removals are refused by clippy. A plan or a log left
/// behind is acted on again at the next start, so a failure is told. Returns whether it is gone.
pub(crate) fn remove_job_log(
    log: &crate::files::job_log::JobLogPath,
    _: crate::files::job_log::Sure,
) -> bool {
    told_unless_removed(log, remove_own_path(log, OwnName::FileOrFolder))
}

/// Tells the failure of the removal of `path`, Glimt's own, through `save_failed`, when
/// `removed` holds one. Returns whether `path` is gone.
fn told_unless_removed(path: &Path, removed: std::io::Result<()>) -> bool {
    let Err(e) = removed else {
        return true;
    };
    save_failed(crate::tf!(
        "Could not remove {name}: {e}",
        name = shown_path(path),
        e
    ));
    false
}

/// A file Glimt is about to write again, as it is: `None` when there is none yet, and an error
/// when there is one that cannot be read (no permission, a folder), which the caller must not
/// write over, as everything it holds would be lost. The one rule for the settings, the marks,
/// the keyword tree, the sort manager's folders and a sidecar.
pub fn read_or_none(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match crate::images::decode::read_limited(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Takes the last error that `save_failed` told. Returns `None` when no save failed since the
/// last call.
pub fn take_save_error() -> Option<Failure> {
    #[cfg(not(test))]
    {
        lock_even_if_poisoned(&SAVE_ERROR).take()
    }
    // In tests the window takes the last error told for its own test since its last call, as
    // it takes the one slot outside tests. Before, it took none in tests, so no test saw the
    // way from `save_failed` to a failed write that the window counts.
    #[cfg(test)]
    {
        let mut told = lock_even_if_poisoned(told_here());
        let last = (told.saves_failed.len() > told.taken_by_window)
            .then(|| told.saves_failed.last().cloned())
            .flatten();
        told.taken_by_window = told.saves_failed.len();
        last
    }
}

/// Takes the warnings that edits went on without their lock, each to be shown as a message of
/// its own. They are not failed writes, as each edit was made.
pub fn take_lock_warnings() -> Vec<Failure> {
    #[cfg(not(test))]
    let warnings = std::mem::take(&mut lock_even_if_poisoned(&LOCKS_TOLD).warnings);
    #[cfg(test)]
    let warnings = std::mem::take(&mut lock_even_if_poisoned(told_here()).locks.warnings);
    warnings
}

/// Takes the note of the saves over files with other names (hard links), once no file is being
/// written any more. A job over many files then gives one note with their count, rather than a
/// new one for each file every frame. Returns `None` while files are written, or when there is
/// nothing to note.
pub fn take_other_names_note() -> Option<crate::support::format::ShownText> {
    let is_writing = WRITING.load(std::sync::atomic::Ordering::Relaxed) > 0;
    (!is_writing).then(other_names_note).flatten()
}

/// Returns the note of the saves over files with other names (hard links), and counts anew.
/// Returns `None` in tests, which read their own thread's count.
fn other_names_note() -> Option<crate::support::format::ShownText> {
    #[cfg(not(test))]
    return lock_even_if_poisoned(&OTHER_NAMES).take_note();
    #[cfg(test)]
    None
}

/// `work` in the one thread that writes Glimt's own files (the settings, marks, Open Recent), in
/// the order given.
pub fn write_later(work: impl FnOnce() + Send + 'static) {
    queue_write(&OWN_FILES_WRITER, work);
}

/// `work` in the one thread for the writes that read or write the user's folders, in the order
/// given: an edit of a collection, which looks up the folders of its entries. A share that
/// stopped answering then holds only these writes, and not the settings and marks behind them.
pub fn write_later_in_user_folders(work: impl FnOnce() + Send + 'static) {
    queue_write(&USER_FOLDERS_WRITER, work);
}

/// Sends `work` to the thread of `writer`, counted in `WRITING` until it is done.
fn queue_write(
    writer: &'static std::sync::OnceLock<std::sync::mpsc::Sender<QueuedWrite>>,
    work: impl FnOnce() + Send + 'static,
) {
    // Dropped with the work, also when it panics or is never run: Glimt would wait for it at exit.
    let writing = crate::support::threads::Working::new(&WRITING);
    #[cfg(test)]
    let told = told_here();
    let counted = move || {
        #[cfg(test)]
        TOLD_FOR.set(Some(told));
        // The count goes down after a panic is told, so that `flush` does not end before that.
        let _writing = writing;
        run_and_tell_a_panic(work);
    };
    let _ = writer
        .get_or_init(start_ordered_worker)
        .send(Box::new(counted));
}

/// A thread that does the work sent to it one after another, in that order. One that panics
/// does not end it, or every later work sent would be lost.
pub fn start_ordered_worker() -> std::sync::mpsc::Sender<QueuedWrite> {
    let (works, rx) = std::sync::mpsc::channel::<QueuedWrite>();
    // Each write it runs counts as writing (`WRITING`) from when it is sent.
    threads::spawn(Busy::NoPointer(Unwaited::LastsWithTheWindow), move || {
        for work in rx {
            run_and_tell_a_panic(work);
            #[cfg(test)]
            TOLD_FOR.set(None);
        }
    });
    works
}

/// Runs a queued write, and tells the user when it panics. Its change is then lost like that of
/// any failed write.
fn run_and_tell_a_panic(work: impl FnOnce()) {
    if crate::support::threads::catch_panic(work).is_none() {
        save_failed(
            crate::support::lang::tr(
                "A change could not be saved, because Glimt met an error while writing it",
            )
            .to_owned(),
        );
    }
}

/// Wait for everything being written, a few seconds at most, before Glimt ends: the last
/// change of a setting or a keyword must not be lost with its thread.
pub fn flush() {
    flush_within(std::time::Duration::from_secs(5));
}

/// Waits for everything being written, for `limit` at most. A write still running then is
/// told on the terminal, as the window is gone. A Rename Many cut short so keeps its plan on
/// disk, because Glimt ends without dropping it, and the next start puts it right.
fn flush_within(limit: std::time::Duration) {
    let until = std::time::Instant::now() + limit;
    let is_writing = || WRITING.load(std::sync::atomic::Ordering::Relaxed) > 0;
    while is_writing() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    if is_writing() {
        save_failed(
            crate::support::lang::tr(
                "Glimt ended before every write was done: the last change of the settings, marks, a collection or a file may be lost",
            )
            .to_owned(),
        );
    }
}

/// Waits until the writes queued before this call in both writer threads are done, five
/// seconds at most. Unlike `flush`, it does not also wait for the writes that other work
/// queues after it.
pub fn wait_for_queued_writes() {
    // In tests the writer threads are shared by every test, and some tests hold one on purpose.
    // A test's wait that ran out went on before its own writes were done, and failed now and
    // then (a delete's log still locked by its rewrite). So a test waits longer, and fails
    // plainly when its writes were not reached.
    #[cfg(not(test))]
    wait_for_queued_writes_within(std::time::Duration::from_secs(5));
    #[cfg(test)]
    wait_for_queued_writes_within(std::time::Duration::from_secs(60));
}

/// Waits until the writes queued before this call in both writer threads are done, `most` at
/// most. In tests a wait that runs out fails the test.
fn wait_for_queued_writes_within(most: std::time::Duration) {
    let until = std::time::Instant::now() + most;
    let (done, wait) = std::sync::mpsc::channel();
    let done_too = done.clone();
    write_later(move || {
        let _ = done.send(());
    });
    write_later_in_user_folders(move || {
        let _ = done_too.send(());
    });
    for _ in 0..2 {
        let _reached = wait
            .recv_timeout(until.saturating_duration_since(std::time::Instant::now()))
            .is_ok();
        #[cfg(test)]
        assert!(
            _reached,
            "the writer threads did not reach this test's writes in time"
        );
    }
}

/// The lock beside `path`, held while it lives: another Glimt window's reading and writing of
/// the same file does not fall between ours, which would lose its change. The lock is a file of
/// its own, hidden beside it, as `path` is renamed over. Returns `None`, and the caller goes on
/// without the lock, when the lock file cannot be made or is not a regular file.
pub fn file_lock(path: &Path) -> Option<std::fs::File> {
    lock_or_tell(&lock_beside(path)?)
}

/// Returns the name of the lock file of `path` (`file_lock`), `.NAME.lock` beside it. Every
/// window of every version takes the same one, so the names are pinned in src/frozen-1.0.txt.
pub(crate) fn lock_beside(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_string_lossy();
    Some(path.with_file_name(format!(".{name}.lock")))
}

/// `open_and_lock` for an edit that goes on without the lock when it cannot be had, as on a
/// share without file locks (NFS without lockd). The user is told so, once for each folder of
/// locks, because a change that another window makes at the same moment may then be lost. It
/// is a warning, not a failed write, because the edit itself is made: a `--wait` answers done,
/// and a close that waited for the edit goes on. Returns `None` when the lock cannot be had.
pub fn lock_or_tell(path: &Path) -> Option<std::fs::File> {
    let e = match open_and_lock(path) {
        Ok(lock) => return Some(lock),
        Err(e) => e,
    };
    let folder = path.parent().unwrap_or(Path::new("")).to_path_buf();
    tell_unlocked(folder, &shown_path(path), e);
    None
}

/// Tells once for the folder of locks `folder` that an edit goes on without its lock, the lock
/// `name`, which could not be had for the reason `e`.
pub fn tell_unlocked(
    folder: PathBuf,
    name: &crate::support::format::ShownText,
    e: impl crate::support::format::Shown,
) {
    let warning = Failure::from(crate::tf!(
        "Could not lock {name}: {e}. A change that another Glimt window makes at the same moment may be lost.",
        name,
        e
    ));
    #[cfg(not(test))]
    lock_even_if_poisoned(&LOCKS_TOLD).tell(folder, warning);
    #[cfg(test)]
    lock_even_if_poisoned(told_here())
        .locks
        .tell(folder, warning);
}

/// Opens the lock file `path`, making it when it is not there, and waits for its lock, which
/// is held while the file stays open. A collection may come with a download, and so may a lock
/// file beside it, and a link or a pipe may be planted in Glimt's own folders. So the lock file
/// is opened as `open_to_lock` says: never truncated, never through a link and never waited on.
/// This and `open_if_unlocked` are the only ways Glimt locks a file (clippy.toml refuses the
/// others).
pub fn open_and_lock(path: &Path) -> std::io::Result<std::fs::File> {
    let lock = open_to_lock(path, std::fs::OpenOptions::new().create(true))?;
    #[allow(clippy::disallowed_methods)] // the one wait for a file's lock
    lock.lock()?;
    Ok(lock)
}

/// Opens `path` as `open_to_lock` says, and takes its lock if no other window holds it. A plan
/// of Rename Many and a log of Move are each locked as the file itself this way. `opening` says
/// whether the file is made new or is there (`Opening`). Returns the file, whose lock is held
/// while it stays open, or why it gave none (`NotLocked`). The lock is tried for a moment,
/// because a program that another thread starts holds a copy of the descriptor, and its lock,
/// until it runs.
pub fn open_if_unlocked(path: &Path, opening: Opening) -> Result<std::fs::File, NotLocked> {
    let is_new = opening == Opening::New;
    let file = match open_to_lock(path, std::fs::OpenOptions::new().create_new(is_new)) {
        Ok(file) => file,
        Err(e) if !is_new && e.kind() == std::io::ErrorKind::NotFound => {
            return Err(NotLocked::Gone);
        }
        Err(e) => return Err(NotLocked::Failed(e)),
    };
    // In a test, another window may act in the moment before the lock.
    #[cfg(test)]
    if is_new {
        simulated_share_before(RawCall::LockNewFile, path).map_err(NotLocked::Failed)?;
    }
    let mut tries = 1;
    loop {
        #[allow(clippy::disallowed_methods)] // the one try of a file's lock, without a wait
        let tried = file.try_lock();
        let not_locked = match tried {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::WouldBlock) if tries < 10 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
                continue;
            }
            Err(std::fs::TryLockError::WouldBlock) => NotLocked::HeldByAnother,
            Err(std::fs::TryLockError::Error(e)) => NotLocked::Failed(e),
        };
        if is_new && let Err(left) = remove_own_path(path, OwnName::FileOrFolder) {
            let e = match not_locked {
                NotLocked::HeldByAnother => std::io::Error::from(std::io::ErrorKind::WouldBlock),
                NotLocked::Gone => std::io::Error::from(std::io::ErrorKind::NotFound),
                NotLocked::Failed(e) => e,
            };
            let e = std::io::Error::other(format!("{e}, and {left}"));
            return Err(NotLocked::Failed(e));
        }
        return Err(not_locked);
    }
}

/// Opens `path` with `options` to be locked, for reading and for writing. The Linux NFS client
/// takes a flock as a lock of the whole file, and it gives that only to a file open for
/// writing. Opened to be read only, every plan and log on an NFS home looked held by another
/// window, so none was put right after a kill. The file is never truncated and never opened
/// through a link, so a planted link neither empties nor makes the file it points to. It is
/// opened without waiting, so that a planted pipe does not hold the thread for good, and what
/// was opened must be a regular file.
fn open_to_lock(path: &Path, options: &mut std::fs::OpenOptions) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    // In a test, the simulated share over `path` may fail the open (`SimulatedShare::opens_fail`).
    #[cfg(test)]
    simulated_share_before(RawCall::Open, path)?;
    #[cfg(test)]
    simulated_share_before(RawCall::OpenToLock, path)?;
    #[allow(clippy::disallowed_methods)] // a file to lock, never truncated and never a link
    let file = (options.read(true).append(true))
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !look_at_open(&file).metadata()?.is_file() {
        return Err(std::io::Error::other(format!(
            "{}: not a regular file",
            shown_path(path)
        )));
    }
    Ok(file)
}

/// Opens the folder `dir` without following a link at its name. What is then checked through
/// the folder opened (its owner, its mode) is the folder that is used, also when another user
/// swaps the name for a link or another folder after the check. This is the one way Glimt opens
/// a folder in a place that other users can write, to check it and then work in it.
pub(crate) fn open_folder_not_through_link(dir: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    #[allow(clippy::disallowed_methods)] // a folder, never through a link
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
        .open(dir)
}

/// Returns the entries of the folder `dir`, each with its path by `dir`'s own name, read through
/// the folder opened, never through a link at its name (`open_folder_not_through_link`). So a
/// link planted at `dir` gives no entries, and a look at an entry (`entry_kind`, `look_at_entry`)
/// is made in the folder read. An entry that cannot be read is passed over.
pub(crate) fn entries_not_through_link(
    dir: &Path,
) -> std::io::Result<Vec<(std::fs::DirEntry, PathBuf)>> {
    let opened = open_folder_not_through_link(dir)?;
    let entries = std::fs::read_dir(path_through(&opened))?;
    Ok((entries.flatten())
        .map(|entry| {
            let path = dir.join(entry.file_name());
            (entry, path)
        })
        .collect())
}

/// Returns a path that reaches the folder `opened` itself, whatever its name is now: the
/// kernel's link to the open descriptor in /proc. Every step taken through this path (a folder
/// made in it, a file written or renamed into it) acts in the folder that was opened and
/// checked, so it never needs `openat` and its kin. The path holds while `opened` stays open.
/// Its name is Glimt's own and means nothing to the user, and the mount table knows it as a
/// path on /proc. So a question about the file system it is on, and a text that shows it, take
/// it through `named_without_descriptor`.
pub(crate) fn path_through(opened: &std::fs::File) -> PathBuf {
    use std::os::fd::AsRawFd;
    Path::new(DESCRIPTORS).join(opened.as_raw_fd().to_string())
}

/// Returns `path` by the name that the user and the mount table know it by. A path that
/// `path_through` made, `/proc/self/fd/N/…`, gets the opened folder's own path in place of the
/// descriptor's link, and any other path is given back as it is. The link is read from /proc,
/// which reads no disk. Returns `None` when the descriptor's link cannot be read.
pub(crate) fn named_without_descriptor(path: &Path) -> Option<std::borrow::Cow<'_, Path>> {
    let Ok(rest) = path.strip_prefix(DESCRIPTORS) else {
        return Some(std::borrow::Cow::Borrowed(path));
    };
    let mut parts = rest.components();
    let descriptor = parts.next()?;
    let folder = std::fs::read_link(Path::new(DESCRIPTORS).join(descriptor)).ok()?;
    Some(std::borrow::Cow::Owned(folder.join(parts.as_path())))
}

/// Returns `path` as a text for the user, by its own name also when it was reached through a
/// descriptor (`named_without_descriptor`). It is the one way file_io and the trash show a path,
/// as both work in folders through `path_through`
/// (`source_rules::paths_through_a_descriptor_are_shown_by_their_names`).
pub(crate) fn shown_path(path: &Path) -> crate::support::format::ShownText {
    let named = named_without_descriptor(path);
    crate::support::format::escaped_name(named.as_deref().unwrap_or(path))
}

/// Write to a temporary file and rename it, so the file is never half-written after a crash.
/// This Glimt's name is in it (in a Flatpak more than the process ID, which windows can share),
/// so concurrent sessions never write to the same temporary file.
pub fn replace_file(path: &Path, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    replace(path, bytes, (None, Readers::AsUsual), || {
        Ok(nothing_to_undo)
    })
}

/// `replace_file` for a file of Glimt's own that only the user may read: a saved file list. Its
/// new version is made readable only by the user (0600) before a byte is written, also when no
/// file was there.
pub fn replace_private_file(path: &Path, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    replace(path, bytes, (None, Readers::OnlyTheUser), || {
        Ok(nothing_to_undo)
    })
}

/// `replace_file` for a file of the user's that must still be there: a turned image, whose
/// save takes a while. Deleted, moved or renamed meanwhile, it is not made again under its old
/// name by the save landing late; the save is refused instead. The one place this holds for
/// every operation, whether or not it asked `are_free_to_change` first. The step `before` runs
/// after the file is found writable and still there and the new version is written whole, just
/// before the rename. The image's sidecar is changed there, so a write that fails (a read-only
/// file, a full disk) leaves the file and its sidecar as they were. The rename can still fail
/// after the step (a file held open on a share, a folder with the sticky bit), so the step
/// returns how to take itself back, which runs when the rename surely was not done
/// (`taken_back`). `read` is the fingerprint of the file that `bytes` were made from, taken
/// before it was read (`fingerprint_before_reading`). A file that changed since (a copy still
/// being written into it, another file given its name) is not written over.
pub fn replace_existing<Undo: FnOnce(RenameFailed) -> std::io::Result<()>>(
    path: &Path,
    bytes: impl AsRef<[u8]>,
    read: FileFingerprint,
    before: impl FnOnce() -> std::io::Result<Undo>,
) -> std::io::Result<()> {
    replace(path, bytes, (Some(read), Readers::AsUsual), before)
}

/// Replaces the file named `path` with `bytes`, written whole beside it first. Unlike
/// `replace_file`, a link at `path` is itself replaced, and the file it points to is left alone.
/// A downloaded folder may hold a link to any file of the user's under a photo's name, so a copy
/// saved over a file there (Save As) and a sidecar are written this way. Only the tests call it
/// since the lists of the plans of Glimt 0.92 went: the window's code writes through
/// `replace_what_was_read_with`, `replace_existing` and `replace_what_was_read`.
#[cfg(test)]
pub fn replace_name(path: &Path, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    use std::io::Write;
    replace_name_with(
        path,
        |f| f.write_all(bytes.as_ref()),
        || Ok(nothing_to_undo),
    )
}

/// Replaces the file named `path` as `replace_name` does, with the contents written by `write`
/// (a PDF streamed page by page). The step `before` runs after the new file is written whole and
/// before it takes the name. It is file_io's own, so that no caller replaces a user's file
/// without the look of its public forms, which are given what was read or asked about
/// (`replace_what_was_read`, `replace_what_was_read_with`). The step returns how to take itself
/// back, which runs when the rename after it surely was not done (`taken_back`).
fn replace_name_with<Undo: FnOnce(RenameFailed) -> std::io::Result<()>>(
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
    before: impl FnOnce() -> std::io::Result<Undo>,
) -> std::io::Result<()> {
    let has_other_names = check_writable(path)?;
    let give_name = |tmp: Checked<'_>| {
        let tmp = tmp.path;
        let undo = before()?;
        // shortcut: a version that another program saves at `path` between the look in `before`
        // and this rename is written over. That is a limit decided in docs/adr/0010.
        #[allow(clippy::disallowed_methods)]
        // replaces on purpose, the name and never a link's target
        let renamed = rename_failed_in_a_test(tmp, path)
            .and_then(|()| renamed_in_a_test(path, std::fs::rename(tmp, path)))
            .map_err(|e| explain_rename_error(e, path));
        renamed.or_else(|e| taken_back(e, true, (tmp, path), undo))
    };
    write_beside(Readers::AsUsual, &tmp_path(path), path, write, give_name)?;
    tell_other_names(path, has_other_names);
    Ok(())
}

/// Writes the file named `path`, which the user picked in the file chooser, with the contents
/// written by `write`, as `replace_name_with` does. `at_pick` is the fingerprint of the file that
/// was at the name when it was picked. Only that file is replaced, and when nothing was there, a
/// file put at the name since is never written over.
pub fn write_picked_name(
    path: &Path,
    at_pick: Option<FileFingerprint>,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    replace_what_was_read(path, at_pick, write)?;
    if let Some(picked) = at_pick {
        crate::files::journal::note_written_anew(path, picked);
    }
    Ok(())
}

/// Writes the file named `path` with the contents written by `write`, as `replace_name_with`
/// does, when it is still the file whose fingerprint `read` was taken before it was read
/// (`fingerprint_before_reading`). When `read` is `None`, nothing was there, and a file put at
/// the name since is never written over. A sidecar or a collection is written so, because
/// another program may write it between Glimt's read and its write, and its edit would be lost.
///
/// shortcut: on NFS the first look may come from the attribute cache and the one after the read
/// from the server, so a file nobody changed can be refused once as changed. That is a limit
/// decided in docs/adr/0005: the next edit takes a new look and goes through. Do more only if users
/// meet it often.
pub(crate) fn replace_what_was_read(
    path: &Path,
    read: Option<FileFingerprint>,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    match read {
        Some(read) => replace_what_was_read_with(path, read, write, |_| Ok(nothing_to_undo)),
        None => write_beside(Readers::AsUsual, &tmp_path(path), path, write, |tmp| {
            let renamed = rename_unjudged(tmp, path).map_err(StepError::into_io_error);
            renamed.map(|renamed| renamed.stands_alone(StandsAlone::SyncedByWriteBeside))
        }),
    }
}

/// Writes the file named `path` with the contents written by `write`, as `replace_what_was_read`
/// does, when it is still the file whose fingerprint `read` was taken before it was read or
/// asked about. The look is made first in the step before the rename, after the new file is
/// written whole, and `before` runs right after it, as in `replace_name_with`, given the
/// `Checked` of that look. Save As sets the replaced file's sidecar aside there, so a write that
/// fails (a full disk) leaves the file and its sidecar as they were, a sidecar that cannot be set
/// aside leaves the file, and another file put at the name since the dialog asked is left alone.
pub(crate) fn replace_what_was_read_with<Undo: FnOnce(RenameFailed) -> std::io::Result<()>>(
    path: &Path,
    read: FileFingerprint,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
    before: impl FnOnce(&Checked<'_>) -> std::io::Result<Undo>,
) -> std::io::Result<()> {
    replace_name_with(path, write, || {
        let still_the_file = is_still_the_file(path, KnownAs::fingerprint(read))?;
        before(&still_the_file)
    })
}

/// Returns the fingerprint of the file at `path` taken before it is read, for
/// `replace_what_was_read`, or `None` when nothing is there (NotFound). Any other failed look
/// is passed on.
pub(crate) fn fingerprint_if_there(path: &Path) -> std::io::Result<Option<FileFingerprint>> {
    match fingerprint_or_error(path) {
        Ok(read) => Ok(Some(read)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Writes `bytes` to `path` beside it and renames it, through a link to the file it points to.
/// Glimt's own files and a turned image are written so. A name the user chose for a new file,
/// and a collection's file, go through `replace_name`, which never follows a link.
fn replace<Undo: FnOnce(RenameFailed) -> std::io::Result<()>>(
    path: &Path,
    bytes: impl AsRef<[u8]>,
    (existing, readers): (Option<FileFingerprint>, Readers),
    before: impl FnOnce() -> std::io::Result<Undo>,
) -> std::io::Result<()> {
    use std::io::Write;
    let write = |f: &mut std::fs::File| f.write_all(bytes.as_ref());
    // Through a link (dotfiles kept in a repository), the file it points to: the link stays.
    let path = &std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let there = || {
        existing.map_or(Ok(()), |read| {
            is_still_the_file(path, KnownAs::fingerprint(read)).map(|_| ())
        })
    };
    // shortcut: `there` is looked at just before the rename, not in the same step. A file deleted
    // in those microseconds comes back, and a version that another program saves then is written
    // over. That is a limit decided in docs/adr/0010.
    there()?;
    let has_other_names = existing.is_some() && check_writable(path)?;
    write_beside(readers, &tmp_path(path), path, write, |tmp| {
        let tmp = tmp.path;
        there()?;
        let undo = before()?;
        // `before` may take a while (a sidecar written under its lock), so the file is looked
        // at again after it: one deleted meanwhile must not come back under its old name.
        if let Err(e) = there() {
            return taken_back(e, false, (tmp, path), undo);
        }
        #[allow(clippy::disallowed_methods)] // replaces on purpose: the one writer of a file again
        let renamed = rename_failed_in_a_test(tmp, path)
            .and_then(|()| renamed_in_a_test(path, std::fs::rename(tmp, path)))
            .map_err(|e| explain_rename_error(e, path));
        renamed.or_else(|e| taken_back(e, true, (tmp, path), undo))
    })?;
    tell_other_names(path, has_other_names);
    Ok(())
}

/// The undo of a step before a replace's rename that has nothing to take back.
pub(crate) fn nothing_to_undo(_: RenameFailed) -> std::io::Result<()> {
    Ok(())
}

/// Returns what the simulated share of a test answers before the rename by which `replace` or
/// `replace_name_with` gives the new version `tmp` the name `path`
/// (`SimulatedShare::replace_fails`, `replace_copies_then_fails`). Returns `Ok` when it lets the
/// disk do the rename, and always outside the tests.
fn rename_failed_in_a_test(tmp: &Path, path: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    crate::support::test_support::simulated_share_before_replace(tmp, path)?;
    #[cfg(not(test))]
    let _ = (tmp, path);
    Ok(())
}

/// Returns `result`, of the rename by which `replace` or `replace_name_with` gives a new version
/// the name `path`, as the simulated share of a test answers it after the disk
/// (`SimulatedShare::loses_answers_from`). Returns `result` as it is outside the tests.
fn renamed_in_a_test(path: &Path, result: std::io::Result<()>) -> std::io::Result<()> {
    #[cfg(test)]
    let result = simulated_share_after(RawCall::Replace, path, result);
    #[cfg(not(test))]
    let _ = path;
    result
}

/// Takes back the step before a replace's rename with `undo`, after the replace failed with
/// `e`, unless the rename may have been done. `tried_rename` says whether the rename of the new
/// version `tmp` to `path` was tried, as a look that failed before it renamed nothing. An error
/// that surely means not done (EBUSY, EPERM, a look before the rename) takes the step back. An
/// error that may mean done (`may_have_been_done`, a share that lost its answer) never does.
/// The replace goes on as saved when `tmp` is surely gone, by an open that a share's cache
/// cannot answer, and `path` is there. Otherwise the step is left as it is, and `undo` says what
/// it left, such as the hidden name of a sidecar set aside. Before, Glimt guessed "not done"
/// from what the names showed and took the step back. Three guesses in a row were wrong on some
/// share (a cached look, a rename by copy and delete, two versions with one size and time), and
/// each put the replaced file's metadata on the new image.
/// Returns the error to tell, with what the undo said after it, or `Ok` when the rename was done.
fn taken_back(
    e: std::io::Error,
    tried_rename: bool,
    (tmp, path): (&Path, &Path),
    undo: impl FnOnce(RenameFailed) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let is_gone_by_opening = || {
        crate::images::decode::open_regular(tmp)
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    };
    let failed = match tried_rename && may_have_been_done(&e, tmp) {
        false => RenameFailed::NotDone,
        true if is_gone_by_opening() && is_surely_there(path) => return Ok(()),
        true => RenameFailed::MayHaveBeenDone,
    };
    // A rename that may have been done keeps `tmp` (`write_beside_without_sync`), so its error
    // says so by its type, and names `tmp`, also with the undo's words.
    match (undo(failed), failed) {
        (undone, RenameFailed::MayHaveBeenDone) => {
            let tmp = shown_path(tmp);
            let kept = crate::tf!(
                "{e}; the new version is kept as {tmp}, as it may be the only copy",
                e,
                tmp
            );
            let text = match undone {
                Ok(()) => kept,
                Err(more) => crate::support::format::ShownText::join(
                    [&kept, &crate::support::format::ShownText::of_error(&more)],
                    &crate::support::format::ShownText::untranslated("; "),
                ),
            };
            Err(std::io::Error::new(e.kind(), MayBeUnderBothNames(text)))
        }
        (Ok(()), RenameFailed::NotDone) => Err(e),
        (Err(more), RenameFailed::NotDone) => {
            Err(std::io::Error::new(e.kind(), format!("{e}; {more}")))
        }
    }
}

/// Returns the fingerprint of the file at `path`, taken before a save reads it, for
/// `replace_existing`. Returns an error when nothing is there.
pub(crate) fn fingerprint_before_reading(path: &Path) -> std::io::Result<FileFingerprint> {
    fingerprint(path).ok_or_else(gone_meanwhile)
}

/// Looks whether the file at `path` is still the file `known`: the one rule by which Glimt
/// tells, right before a change, that no other file has taken the name since the list showed
/// it, the user picked it or Glimt read it. Another inode than the one its folder listed is
/// refused, and an unknown one passes. With a fingerprint, the device, size and time must also
/// be the same (`same_fingerprint`), and for `size_and_time` the size and the time. A file that
/// is gone is then refused. Without a fingerprint, a file
/// that is gone is left to the operation to tell. Another file found has the window whose list
/// it is read its folder again (`ListIsOld`). It waits for the disk, so it is called in the
/// thread that makes the change. Returns the error to tell. A look that failed returns its own
/// error, never NotFound, so a caller that leaves a gone file to its operation does not take a
/// share that dropped for a moment for a file that is gone. Returns the proof that an act may
/// change the file otherwise.
pub(crate) fn is_still_the_file<'a>(
    path: &'a Path,
    known: KnownAs,
) -> std::io::Result<Checked<'a>> {
    // With nothing known, nothing could be refused, and a look would only wait for the disk:
    // a round trip for each file on a share whose identities were forgotten.
    if known.listed.is_none() && known.fingerprint.is_none() {
        return Ok(Checked { path });
    }
    let another = if is_another_file(identity_of(path), known.listed) {
        std::io::Error::other(crate::support::lang::tr(
            "another file has taken its name: the folder is read again",
        ))
    } else {
        let Some(before) = known.fingerprint else {
            return Ok(Checked { path });
        };
        let is_same = |now: FileFingerprint| match known.compared {
            Compared::Whole => same_fingerprint(before, now),
            Compared::WithoutDevice => (before.1, before.2) == (now.1, now.2),
        };
        match fingerprint_or_error(path) {
            Ok(now) if is_same(now) => return Ok(Checked { path }),
            Ok(_) => changed_meanwhile(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(gone_meanwhile()),
            Err(e) => return Err(e),
        }
    };
    if let Some(list_is_old) = known.list_is_old {
        list_is_old.raise();
    }
    Err(another)
}

/// Returns the error for a file read or picked that is no longer there.
pub(crate) fn gone_meanwhile() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::NotFound,
        crate::support::lang::tr("the file was moved, renamed or deleted meanwhile"),
    )
}

/// Returns the error for a file that is no longer the one read or picked: another file has its
/// name, or it was written since.
pub(crate) fn changed_meanwhile() -> std::io::Error {
    std::io::Error::other(crate::support::lang::tr("the file was changed meanwhile"))
}

/// Returns whether identities `a` and `b` are known, and are of two files.
pub(crate) fn is_another_file(a: Identity, b: Identity) -> bool {
    matches!((a, b), (Some(a), Some(b)) if a != b)
}

/// Returns the identity of the file or link at `path`, as its folder entry gives it: the inode
/// of the name itself, not of a link's target. Returns `None` when nothing is there. It waits
/// for the disk.
pub(crate) fn identity_of(path: &Path) -> Identity {
    identity_from_metadata(path, &look(path, false).ok()?)
}

/// Returns the identity of the file at `path` from its metadata `meta`, which the caller looked
/// up without following a link. Returns `None` for inode 0.
pub(crate) fn identity_from_metadata(path: &Path, meta: &std::fs::Metadata) -> Identity {
    let id = crate::images::save::disk_identity_from_metadata(path, meta).ok()?;
    std::num::NonZeroU64::new(id.1)
}

/// Returns the paths of those of `files` that no other file has taken the name of since they
/// were listed (`ListedFile::check`), and an error for each of the others, naming its file.
pub(crate) fn still_listed(
    files: Vec<ListedFile>,
) -> (Vec<PathBuf>, Vec<crate::support::format::ShownText>) {
    let (mut kept, mut refused) = (Vec::new(), Vec::new());
    for file in files {
        match file.check() {
            Ok(_) => kept.push(file.path),
            Err(e) => refused.push(crate::tf!("{name}: {e}", name = shown_path(&file.path), e)),
        }
    }
    (kept, refused)
}

/// Forgets the identities in `files`, names relative to `dir`, of the files on a file system
/// that does not keep a file's inode for as long as the file is there (`DiskFacts`). The mount
/// table is read and parsed once, and each folder of the names is looked up once in it. The
/// type is the mount's own, so that a disk through FUSE counts as "fuseblk", whose inodes may
/// change, not as the type udev found on the disk.
pub(crate) fn forget_passing_identities(
    dir: &Path,
    files: &mut [crate::model::listing::ListedName],
) {
    let mountinfo = read_mount_table().unwrap_or_default();
    let mounts = mounts_in(&mountinfo);
    let mut lasting: std::collections::HashMap<&Path, bool> = Default::default();
    let mut last: Option<(&Path, bool)> = None;
    let keeps: Vec<bool> = (files.iter())
        .map(|(name, _)| {
            let folder = Path::new(name).parent().unwrap_or(Path::new(""));
            // The names of one folder come one after the other, so most are not looked up.
            if let Some((before, keeps)) = last
                && before.as_os_str() == folder.as_os_str()
            {
                return keeps;
            }
            let keeps = *lasting.entry(folder).or_insert_with(|| {
                let kind = file_system_type_among(&mounts, &dir.join(folder), |_| None);
                DiskFacts::of_type(kind.as_deref()).inodes_last()
            });
            last = Some((folder, keeps));
            keeps
        })
        .collect();
    for ((_, identity), keeps) in files.iter_mut().zip(keeps) {
        if !keeps {
            *identity = None;
        }
    }
}

/// Returns whether a file system of type `kind` (from `file_system_type`) keeps a file's inode
/// for as long as the file is there, and gives its folder entries the inode the file has. FAT
/// and exFAT make up an inode each time a file is read into memory, and FUSE and SMB mounts may
/// too, so a file there would be taken for another one. Any type not known to keep it counts
/// as one that does not, and its files are not told apart by identity.
fn has_lasting_inodes(kind: &str) -> bool {
    matches!(
        kind,
        "ext2"
            | "ext3"
            | "ext4"
            | "xfs"
            | "btrfs"
            | "tmpfs"
            | "f2fs"
            | "zfs"
            | "bcachefs"
            | "jfs"
            | "reiserfs"
            | "nilfs2"
            | "overlay"
            | "nfs"
            | "nfs4"
    )
}

/// Returns what is known about the disk that `path` is on (`DiskFacts`), from the type of its
/// file system as `file_system_type` gives it, with the type udev found on a disk through FUSE.
/// A test gives its folder a type with `file_ops::test_mount` instead. It reads the mount table
/// each time, and no answer is kept for later by the folder's device, as a folder can be
/// mounted anew with another file system at the same device number.
pub(crate) fn disk_facts(path: &Path) -> DiskFacts {
    let kind = crate::files::file_ops::file_system_type_or_test(path);
    DiskFacts::of_type(kind.as_deref())
}

/// Returns the name that udev gives in /dev/disk/by-uuid to the volume whose block device has
/// the number `device`, the device a folder on it is on. For FAT and exFAT that name is the
/// volume's serial number, which the camera or computer gave the card when it formatted it, so
/// it tells two cards at one mount path apart where their inodes cannot. Returns `None` when no
/// volume or more than one has that number, when /dev/disk/by-uuid is not there (in a Flatpak's
/// sandbox), and when the look fails. It waits for the disk.
pub(crate) fn volume_of_device(device: u64) -> Option<std::ffi::OsString> {
    volumes_by_device()?.remove(&device).flatten()
}

/// Reads /dev/disk/by-uuid once, for every block device that a name there has. Returns, for
/// each device, its volume, or `None` where two names have it. Returns `None` when the folder
/// or any entry in it cannot be read.
pub(crate) fn volumes_by_device()
-> Option<std::collections::HashMap<u64, Option<std::ffi::OsString>>> {
    volumes_in(Path::new(VOLUMES_FOLDER))
}

/// Reads the volumes named in `folder` (`volumes_by_device`). Returns `None` when the folder or
/// any entry in it cannot be read. An entry passed over would hide a second name of a device,
/// and its one name left would be taken for the card's (#283).
fn volumes_in(folder: &Path) -> Option<std::collections::HashMap<u64, Option<std::ffi::OsString>>> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let mut volumes = Vec::new();
    for entry in std::fs::read_dir(folder).ok()? {
        let entry = entry.ok()?;
        // The entry is a link to the volume's block device, whose number it follows to.
        let meta = look_through(&entry.path()).metadata().ok()?;
        if meta.file_type().is_block_device() {
            volumes.push((entry.file_name(), meta.rdev()));
        }
    }
    Some(the_one_volume_of_each(volumes.into_iter()))
}

/// Returns the number of the block device that the volume udev names `volume` in
/// /dev/disk/by-uuid is on now, looked up afresh, and `None` when the name is not there or the
/// look fails. It waits for the disk.
pub(crate) fn device_of_volume_now(volume: &std::ffi::OsStr) -> Option<u64> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let meta = look_through(&Path::new(VOLUMES_FOLDER).join(volume))
        .metadata()
        .ok()?;
    meta.file_type().is_block_device().then(|| meta.rdev())
}

/// Returns the medium in the block device numbered `device` now, as "boot:sequence": the id of
/// this boot and the disk sequence number that the kernel (Linux 5.15 and later) gave the disk
/// when it came, or the card when it was put into its reader. The kernel never gives a number
/// twice in one boot, so it tells two cards in one reader apart where /dev/disk/by-uuid cannot
/// be read, as in a Flatpak's sandbox, which sees /sys and /proc but not /dev/disk. Returns
/// `None` for a device that is no block device, before Linux 5.15, and when a look fails.
pub(crate) fn medium_of_device(device: u64) -> Option<String> {
    use crate::images::decode::read_text;
    let boot = boot_id();
    let disk = format!(
        "/sys/dev/block/{}:{}",
        libc::major(device),
        libc::minor(device)
    );
    // A partition has no number of its own. Its disk's is in the folder above the partition's.
    let sequence = (read_text(format!("{disk}/diskseq")))
        .or_else(|_| read_text(format!("{disk}/../diskseq")))
        .ok()?;
    let sequence: u64 = sequence.trim().parse().ok()?;
    Some(format!("{}:{sequence}", boot?))
}

/// Returns the id of this boot, which a `medium` begins with, and `None` when it cannot be read.
pub(crate) fn boot_id() -> Option<&'static str> {
    use crate::images::decode::read_text;
    // The boot's id does not change while Glimt runs, so it is read once.
    static BOOT_ID: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let read = || (read_text(BOOT_ID_FILE).ok()).map(|id| id.trim().to_owned());
    BOOT_ID.get_or_init(read).as_deref()
}

/// Returns, for each device number among `volumes`, each a name with the number of its block
/// device, the one name that has it. A device that more than one name has gets `None`, as two
/// names for one device cannot say which card it is.
fn the_one_volume_of_each(
    volumes: impl Iterator<Item = (std::ffi::OsString, u64)>,
) -> std::collections::HashMap<u64, Option<std::ffi::OsString>> {
    let mut found = std::collections::HashMap::new();
    for (name, number) in volumes {
        found
            .entry(number)
            .and_modify(|one| *one = None)
            .or_insert(Some(name));
    }
    found
}

/// Returns the fingerprint of the file or link at `path`, or `None` when nothing is there or
/// the look failed.
pub(crate) fn fingerprint(path: &Path) -> Option<FileFingerprint> {
    fingerprint_or_error(path).ok()
}

/// Looks whether the file or link at `path` still has the fingerprint `before`, which Glimt
/// noted after its own move of it. Returns the proof that an act may change it, or `None` when
/// it has another fingerprint or the look failed.
pub(crate) fn still_as_fingerprinted(path: &Path, before: FileFingerprint) -> Option<Checked<'_>> {
    fingerprint(path)
        .filter(|&now| same_fingerprint(before, now))
        .map(|_| Checked { path })
}

/// Returns the fingerprint of the file or link at `path`, or the error of the look: NotFound
/// when nothing is there.
pub(crate) fn fingerprint_or_error(path: &Path) -> std::io::Result<FileFingerprint> {
    fingerprint_looked(path, false)
}

/// Returns whether each of the files `kept` is as the search saw it: the file read through its
/// name, through a link the file it points to, still has the fingerprint the search took. A
/// file without a fingerprint, or one whose look failed, counts as changed, as nothing can tell
/// that it is still a copy. It waits for the disk.
pub(crate) fn are_as_seen(kept: &[(PathBuf, Option<FileFingerprint>)]) -> bool {
    (kept.iter()).all(|(path, seen)| {
        seen.is_some_and(|seen| {
            fingerprint_of_file_read(path).is_some_and(|now| same_fingerprint(seen, now))
        })
    })
}

/// Returns the fingerprint of the file whose bytes are read at `path`: through a link, the file
/// the link points to. Returns `None` when nothing is there or the look failed.
pub(crate) fn fingerprint_of_file_read(path: &Path) -> Option<FileFingerprint> {
    fingerprint_looked(path, true).ok()
}

/// Returns the fingerprint of the name `path`, of the file a link points to when `follow`, or
/// the error of the look.
fn fingerprint_looked(path: &Path, follow: bool) -> std::io::Result<FileFingerprint> {
    look(path, follow).map(|m| fingerprint_from(path, &m))
}

/// Returns the fingerprint of the file at `path` from its metadata `m`, which the caller looked
/// up itself, such as that of a file it opened.
fn fingerprint_from(path: &Path, m: &std::fs::Metadata) -> FileFingerprint {
    use std::os::unix::fs::MetadataExt;
    let key = crate::images::save::disk_identity_from_metadata(path, m).ok();
    (key, m.len(), (m.mtime(), m.mtime_nsec()))
}

/// Returns the paths of `files`, picked in the list, and the identities the list knew them by
/// (`Listed`), in their order, without a second copy of the paths.
fn paths_and_identities(files: Vec<ListedFile>) -> (Vec<PathBuf>, Listed) {
    let list_is_old = files
        .first()
        .map(|f| f.list_is_old.clone())
        .unwrap_or_default();
    // An unchecked entry has no identity, and its fingerprint taken at the pick decides.
    let listed = files.iter().map(ListedFile::identity).collect();
    let paths = files.into_iter().map(|f| f.path).collect();
    (paths, (listed, list_is_old))
}

/// Returns the fingerprint of the file or folder at `path`, picked before a wait, with which of
/// the two it is. Returns `None` when nothing is there, or the look failed.
fn picked_fingerprint(path: &Path) -> Option<Picked> {
    // In a test, the simulated share may give no answer, as one that stopped answering.
    #[cfg(test)]
    while simulated_share_before(RawCall::LookAtPicked, path).is_err() {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let meta = look(path, false).ok()?;
    let fingerprint = fingerprint_from(path, &meta);
    Some(match meta.is_dir() {
        true => Picked::Folder(fingerprint),
        false => Picked::File(fingerprint),
    })
}

/// Looks whether the folder at `path` is still the folder whose fingerprint was `picked`, on a
/// file system that keeps a file's inode or not (`keeps_inodes`). A folder is told by its inode
/// alone, which it keeps while files come and go, or else by its device and time
/// (`folder_time`). Another inode found has the window whose list is `list_is_old` read its
/// folder again. A folder that is gone is left to the act. Returns the error to tell.
fn is_still_the_folder(
    path: &Path,
    picked: FileFingerprint,
    keeps_inodes: bool,
    list_is_old: &ListIsOld,
) -> std::io::Result<()> {
    let Some(time) = folder_time(picked, keeps_inodes) else {
        let inode = picked
            .0
            .and_then(|(_, inode)| std::num::NonZeroU64::new(inode));
        return is_still_the_file(path, KnownAs::listed(inode, list_is_old)).map(|_| ());
    };
    let device = |(id, _, _): FileFingerprint| id.map(|(device, _)| device);
    match fingerprint_or_error(path) {
        Ok(now) if device(now) == device(picked) && now.2 == time => Ok(()),
        Ok(_) => Err(changed_meanwhile()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Returns the modification time by which the folder whose fingerprint is `found` is told apart,
/// with its device, where its file system does not keep a file's inode (`keeps_inodes`), as FAT,
/// exFAT and FUSE may give the inode to another folder later. The time then refuses a folder
/// that files came into or left since. Returns `None` where the inode tells the folder instead:
/// where the file system keeps it, and where the file system does not know the time
/// (`TIME_NOT_KNOWN`), as nothing else tells the folder there.
fn folder_time((_, _, time): FileFingerprint, keeps_inodes: bool) -> Option<(i64, i64)> {
    Some(time).filter(|&time| !keeps_inodes && time != TIME_NOT_KNOWN)
}

/// Returns whether fingerprints `a` and `b` are of the same file, the one rule Glimt tells a file
/// by: Undo, and a save or move of a file read or picked earlier. The size and modification time
/// must be the same, and the device too, or both have no inode. The inode alone says nothing: a
/// file system gives a freed inode to the next new file, so a file copied in at the name after the
/// first one was deleted may have the same inode. The inode itself may differ, as FAT gives the
/// same file another one later. Glimt's own rewrites of the
/// file (a turn saved) update the fingerprint through `written_anew`, so they still match. A
/// fingerprint taken before a Move that may have copied the file to another disk is compared
/// by `same_time_as_kept` instead.
pub(crate) fn same_fingerprint(a: FileFingerprint, b: FileFingerprint) -> bool {
    (a.1, a.2) == (b.1, b.2)
        && match (a.0, b.0) {
            (Some(x), Some(y)) => x.0 == y.0,
            (None, None) => true,
            _ => false,
        }
}

/// Refuses to replace the file at `path` when this user may not write it: a photo made
/// read-only (0444), or another user's file. A replace renames a new file over the old one,
/// which needs only the folder's write bit, so without this check a read-only file would be
/// written over, where Geeqie, which writes in place, fails. A file without a write bit is
/// refused also for root, who may write any file, as its owner marked it so. A link at the name
/// passes, because the link itself is replaced, and so does a name that is not there yet. A
/// look that fails returns its error, as the file may be there and read-only.
/// Glimt's own files (`replace_file`) are not asked, as before. A turn saved asks it first too,
/// before the slow work of encoding the image. Returns whether the file has other names (hard
/// links), which the replace will not change.
pub(crate) fn check_writable(path: &Path) -> std::io::Result<bool> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    // Only a name that is surely not there is a new file. A look that failed is no answer.
    let meta = match look(path, false) {
        Ok(meta) if meta.is_file() => meta,
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => return Ok(false),
    };
    let name = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    #[allow(unsafe_code)]
    // SAFETY: `name` is a C string that lives through the call, and access only reads it.
    let allowed = unsafe { libc::access(name.as_ptr(), libc::W_OK) } == 0;
    match allowed && !meta.permissions().readonly() {
        true => Ok(meta.nlink() > 1),
        false => Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            crate::support::lang::tr("the file is read-only"),
        )),
    }
}

/// Counts a save that replaced the file at `path`, for the window's note, when the file had
/// other names (hard links). It is called after the save went through, so a save that failed
/// gives no note. The write is not refused, as the user asked for it. After the replace the name
/// has one link, so the same file is counted again only after a new hard link to it.
fn tell_other_names(path: &Path, has_other_names: bool) {
    if !has_other_names {
        return;
    }
    #[cfg(test)]
    OTHER_NAMES_NOTED.with_borrow_mut(|noted| noted.add(path));
    #[cfg(not(test))]
    lock_even_if_poisoned(&OTHER_NAMES).add(path);
}

/// A file written whole at `tmp` beside `path` (`create_temp_beside`, made new for `readers`), on
/// disk, and then given its name by `give_name`; `tmp` removed when anything fails. On disk before
/// the rename: after a crash the old file or the new one, never an empty one. The new name is on
/// disk when this returns (`sync_folder_of`), so an older version cannot come back after a power
/// cut and leave an image and its sidecar out of step. No folder made: a sidecar or a collection
/// whose folder was renamed meanwhile is not written into a new one of the old name. The one
/// temp-and-rename for every file Glimt writes: settings, sidecars, collections, a PDF, and a
/// thumbnail through `write_beside_without_folder_sync`. `give_name` gets the temporary name as
/// the proof that it may be changed, as this made the file there itself.
pub fn write_beside(
    readers: Readers,
    tmp: &Path,
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
    give_name: impl FnOnce(Checked<'_>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    write_beside_without_folder_sync_for(readers, tmp, path, write, give_name)?;
    // The file has its name now, which its error says, so that a save can go on with what
    // follows the name (`named_but_not_on_disk`).
    sync_folder_of(path)
        .map_err(|e| std::io::Error::new(e.kind(), NamedButNotOnDisk(e.to_string())))
}

/// Returns `Ok(None)` when `result`, of `write_beside` or a writer through it, is a file saved,
/// and `Ok(Some(e))` when the file took its name and only the sync of its folder failed with `e`.
/// The file is then there, and what follows its name (its sidecar) is still to be done, with `e`
/// told. Any other error is passed on.
pub(crate) fn named_but_not_on_disk(
    result: std::io::Result<()>,
) -> std::io::Result<Option<std::io::Error>> {
    match result {
        Ok(()) => Ok(None),
        Err(e)
            if step_error_inside(&e)
                .get_ref()
                .is_some_and(|inner| inner.is::<NamedButNotOnDisk>()) =>
        {
            Ok(Some(e))
        }
        Err(e) => Err(e),
    }
}

/// Writes a file as `write_beside` does, without syncing its folder after the rename. This is
/// for a file whose loss after a power cut costs nothing, a thumbnail made again when it is
/// missing, where a folder sync for each would only slow the thumbnail workers down.
pub fn write_beside_without_folder_sync(
    tmp: &Path,
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
    give_name: impl FnOnce(Checked<'_>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    write_beside_without_folder_sync_for(Readers::AsUsual, tmp, path, write, give_name)
}

/// `write_beside_without_folder_sync`, with the temporary file made for `readers`.
fn write_beside_without_folder_sync_for(
    readers: Readers,
    tmp: &Path,
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
    give_name: impl FnOnce(Checked<'_>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let write_and_sync = |f: &mut std::fs::File| {
        write(f)?;
        #[cfg(test)]
        FILES_SYNCED.set(FILES_SYNCED.get() + 1);
        f.sync_all()
    };
    write_beside_without_sync_for(readers, tmp, path, write_and_sync, give_name)
}

/// Writes a file as `write_beside` does, without syncing the file or its folder. This is for
/// files written in a batch, which `sync_file_system_of` then puts on disk with one sync, before
/// anything counts on them.
pub fn write_beside_without_sync(
    tmp: &Path,
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
    give_name: impl FnOnce(Checked<'_>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    write_beside_without_sync_for(Readers::AsUsual, tmp, path, write, give_name)
}

/// `write_beside_without_sync`, with the temporary file made for `readers`. The temporary file
/// takes its name only once its writer is closed and a look finds all that was written at `tmp`
/// (`holds_all_written`), so that a file that the look finds cut short is not renamed into its
/// place.
fn write_beside_without_sync_for(
    readers: Readers,
    tmp: &Path,
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
    give_name: impl FnOnce(Checked<'_>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    // The file written, as the open file has it, with its size also where the writer moved back
    // to fill in a header. The writer is closed at the end of the closure.
    let written = create_temp_beside(readers, tmp, path).and_then(|mut f| {
        write(&mut f)?;
        look_at_open(&f).metadata()
    });
    // shortcut: on a FUSE mount without its writeback cache, the look after the close may be
    // answered from the kernel's cache of the look at the open file, for a second (rclone's
    // --attr-timeout), and gvfsd-fuse sends a file only after the close has returned; if a file
    // cut short is ever seen to take its name on such a mount, a statx with AT_STATX_FORCE_SYNC
    // gets past the cache, and gvfsd-fuse needs a wait for its release, which no call gives.
    let written = written.and_then(|writer| {
        holds_all_written(tmp, writer.len(), &writer).map_err(NotWhole::into_error)
    });
    // The file at `tmp` was made new here (`create_temp_beside`), so it may be given its name.
    let result = written.and_then(|()| give_name(Checked { path: tmp }));
    // A rename that may have been done is no reason to remove `tmp`. On cifs, a rename over a
    // file it refuses deletes that file and tries again, and when that try loses its answer,
    // `tmp` may be the last copy of the file. Only the rename itself says so, by the error's
    // type, which also names `tmp` (`taken_back`, `unlink_linked`). A step before the rename
    // that failed, even with a share's error, left the file as it was. Before, any such error
    // kept a hidden copy of the image in the user's folder, and its error did not name it.
    let is_kept = |e: &std::io::Error| {
        step_error_inside(e)
            .get_ref()
            .is_some_and(|inner| inner.is::<MayBeUnderBothNames>())
    };
    if result.as_ref().is_err_and(|e| !is_kept(e)) {
        #[allow(clippy::disallowed_methods)] // Glimt's own: the temporary file, not finished
        // Not told: the write's own failure is returned, and a hidden name left takes no file's
        // place.
        let _ = std::fs::remove_file(tmp);
    }
    result
}

/// A file that is not there yet, written whole beside it and given its name in one step, never
/// over one another window made meanwhile (a collection of the same name): `AlreadyExists` then.
pub fn create_file(path: &Path, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    use std::io::Write;
    write_beside(
        Readers::AsUsual,
        &tmp_path(path),
        path,
        |f| f.write_all(bytes.as_ref()),
        |tmp| {
            // Glimt's own: the new file under its temporary name, given its name never over a
            // file.
            let renamed = rename_unjudged(tmp, path);
            (renamed.map_err(StepError::into_io_error))
                .map(|renamed| renamed.stands_alone(StandsAlone::SyncedByWriteBeside))
        },
    )
}

/// Returns the name that a new version of `path`, or a copy, is written under before it is
/// renamed to its own: ".glimt-tmp-", this Glimt's instance ID, a number of its own and a count,
/// beside `path`. So "a.png" and "a.webp" saved at the same time never share one, nor does one
/// file saved by two windows at once. Two Glimts with the same process ID on two computers (a
/// shared home) or in two containers do not share one either, where one would remove the
/// other's file. It is not the file's own name with more after it, because a name near the
/// 255-byte limit could then not be saved turned, nor its sidecar written. The name is hidden,
/// so a file manager does not show one left by a crash. It is the one pattern of every
/// temporary file Glimt leaves, apart from Rename Many's, which its journal puts right.
pub fn tmp_path(path: &Path) -> PathBuf {
    static MADE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let k = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    path.with_file_name(format!("{TMP_PREFIX}{}-{k}", instance_tag()))
}

/// This Glimt's instance ID and a random number of its own, for the names of its temporary
/// files: two Glimts with one process ID (two computers with one home, two containers) differ.
pub fn instance_tag() -> &'static str {
    use std::hash::{BuildHasher, Hasher};
    static OWN: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        // Random for each process: the standard library seeds its hash keys from the system.
        let n = std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish() as u32;
        format!("{}-{n:08x}", crate::features::remote::instance_id())
    });
    &OWN
}

/// The temporary file `tmp` for writing `path` again, with the permissions of `path` (a sidecar
/// or a list kept private, 0600, stays so). Made private first when `path` is there, and given
/// those before a byte is written: no one else can open it meanwhile. A new file is made for
/// `readers`, but only when nothing is surely at `path`. A look at `path` that fails returns its
/// error, as a new file would lose the mode, the user's attributes and the ACL of the file it
/// replaces.
pub(crate) fn create_temp_beside(
    readers: Readers,
    tmp: &Path,
    path: &Path,
) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    // Glimt's own: the temporary name. The file is made new, never opened: a link left or
    // planted at `tmp` would be followed and the file it points to emptied. Not told: a name
    // still at `tmp` makes `create_new` below fail, and that failure is returned.
    #[allow(clippy::disallowed_methods)] // Glimt's own: the temporary name, made new
    let _ = std::fs::remove_file(tmp);
    let open_new = |mode: u32| {
        #[allow(clippy::disallowed_methods)]
        // The one way a new file is made, under its temporary name.
        (std::fs::OpenOptions::new().write(true).create_new(true))
            .mode(mode)
            .open(tmp)
    };
    // A link at `path` is replaced itself (`replace_name`), so the new file takes nothing of the
    // file it points to, which a downloaded folder may link to any file. A writer that writes
    // through a link (`replace_file`) passes the file the link points to.
    let old = match look(path, false) {
        Ok(old) if old.file_type().is_symlink() => return open_new(readers.mode()),
        Ok(old) => old,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return open_new(readers.mode()),
        Err(e) => return Err(e),
    };
    let file = open_new(0o600)?;
    // The set-ID and sticky bits are left out, as `copy_whole` leaves them.
    let mode = std::os::unix::fs::PermissionsExt::mode(&old.permissions()) & 0o777;
    file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(mode))?;
    copy_extended_attributes(path, &file, true);
    Ok(file)
}

/// Copies to `to` the extended attributes of the file named `from` that a user may set: the
/// user's own (`user.*`, where KDE's Dolphin and Gwenview keep tags, ratings and comments) and
/// the file's ACL (`system.posix_acl_access`) when `keeps_acl` says so. A file replaced by a new
/// one (a turned image, a sidecar, Save As over a file) and a file moved to another disk keep
/// them all, as with `mv`. A copy keeps the user's own but not the ACL, as with `cp` without
/// `-p`, so that a grant to another user does not reach the user's own copy.
/// Others are left: `security.*` (SELinux) is given to the new file by the system, and
/// `trusted.*` needs root. The owner is not kept either, because only root may give a file to
/// another user, so a file replaced by its group's member becomes that user's. A link at `from`
/// gives nothing, so a replaced link does not take the attributes of the file it points to. An
/// attribute that cannot be read or set (a file system without them, ENOTSUP) is passed over,
/// as the file itself is written.
fn copy_extended_attributes(from: &Path, to: &std::fs::File, keeps_acl: bool) {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    let Ok(from) = std::ffi::CString::new(from.as_os_str().as_bytes()) else {
        return;
    };
    // Linux's limits for the list of names (XATTR_LIST_MAX) and for one value (XATTR_SIZE_MAX).
    let (mut names, mut value) = (vec![0u8; 65_536], vec![0u8; 65_536]);
    #[allow(unsafe_code)]
    // SAFETY: `from` is a C string and `names` a buffer of the length given, both alive here.
    let listed = unsafe { libc::llistxattr(from.as_ptr(), names.as_mut_ptr().cast(), names.len()) };
    let Ok(listed) = usize::try_from(listed) else {
        return;
    };
    for name in names[..listed].split(|&b| b == 0) {
        if !(name.starts_with(b"user.") || (keeps_acl && name == b"system.posix_acl_access")) {
            continue;
        }
        let Ok(name) = std::ffi::CString::new(name) else {
            continue;
        };
        #[allow(unsafe_code)]
        // SAFETY: both C strings and `value`, of the length given, live through the call.
        let size = unsafe {
            libc::lgetxattr(
                from.as_ptr(),
                name.as_ptr(),
                value.as_mut_ptr().cast(),
                value.len(),
            )
        };
        let Ok(size) = usize::try_from(size) else {
            continue;
        };
        #[allow(unsafe_code)]
        // SAFETY: `to` is an open file, and `name` and the first `size` bytes of `value` live
        // through the call.
        unsafe {
            libc::fsetxattr(
                to.as_raw_fd(),
                name.as_ptr(),
                value.as_ptr().cast(),
                size,
                0,
            )
        };
    }
}

/// `replace_file`, with a failure on stderr: for files Glimt keeps for itself.
pub fn write_atomic(path: &Path, bytes: impl AsRef<[u8]>) {
    // Not told: without the folder `replace_file` below fails, and that failure is told.
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
    if let Err(e) = replace_file(path, bytes) {
        save_failed(crate::tf!(
            "Could not save {name}: {e}",
            name = shown_path(path),
            e
        ));
    }
}

/// A file that could not be saved, told on the terminal and, once, in the window.
pub fn save_failed(error: impl Into<Failure>) {
    let error = error.into();
    error.print();
    // In tests the error stays on this thread. The window's own slot is shared by every test,
    // and another test's window took the error as its notice in place of its own.
    #[cfg(test)]
    lock_even_if_poisoned(told_here()).saves_failed.push(error);
    #[cfg(not(test))]
    {
        *lock_even_if_poisoned(&SAVE_ERROR) = Some(error);
    }
}

/// Returns what was told for this thread's test, also on the writer thread while
/// it does that test's work.
#[cfg(test)]
fn told_here() -> &'static std::sync::Mutex<ToldInTest> {
    TOLD_FOR
        .get()
        .unwrap_or_else(|| SAVES_FAILED.with(|told| *told))
}

/// Returns the errors that `save_failed` told for this thread's test, and empties the list.
#[cfg(test)]
pub(crate) fn take_saves_failed() -> Vec<String> {
    let mut told = lock_even_if_poisoned(told_here());
    told.taken_by_window = 0;
    let failed = std::mem::take(&mut told.saves_failed);
    failed.iter().map(Failure::text).collect()
}

#[cfg(test)]
mod tests {
    /// Takes the warnings of edits without their lock, one to a line.
    fn lock_warnings() -> String {
        let warnings = super::take_lock_warnings();
        let texts: Vec<String> = warnings.iter().map(super::Failure::text).collect();
        texts.join("\n")
    }

    /// The volume of a folder on FAT is the one name in /dev/disk/by-uuid whose block device has
    /// the folder's device number. A device that no name or two names have gives no volume, as
    /// it cannot say which card is mounted.
    #[test]
    fn a_volume_is_the_one_name_with_the_folders_device() {
        let card = |name: &str, device: u64| (std::ffi::OsString::from(name), device);
        let volumes = || {
            [
                card("7dc537c0-2a1a-45c1-8d6d-9ebaa90b6d76", 66306),
                card("1234-ABCD", 2065),
            ]
            .into_iter()
        };
        fn of(
            volumes: impl Iterator<Item = (std::ffi::OsString, u64)>,
            device: u64,
        ) -> Option<std::ffi::OsString> {
            super::the_one_volume_of_each(volumes)
                .remove(&device)
                .flatten()
        }
        assert_eq!(of(volumes(), 2065), Some("1234-ABCD".into()));
        assert_eq!(of(volumes(), 2066), None);
        let twice = volumes().chain([card("5678-EF01", 2065)]);
        assert_eq!(of(twice, 2065), None);
        // No block device has the highest number, here or where /dev/disk is not there.
        assert_eq!(super::volume_of_device(u64::MAX), None);
        assert_eq!(
            super::device_of_volume_now("glimt-no-such-volume".as_ref()),
            None
        );
    }

    /// The medium of a block device is this boot's id and the disk sequence number of the
    /// device, or of its disk for a partition, as the Flatpak's sandbox sees them too. A device
    /// that is no block device has none.
    #[test]
    fn a_medium_is_the_boot_and_the_disk_sequence_number() {
        use crate::images::decode::read_text;
        assert_eq!(super::medium_of_device(0), None);
        let Ok(boot) = read_text(super::BOOT_ID_FILE) else {
            return;
        };
        for entry in std::fs::read_dir("/sys/dev/block").into_iter().flatten() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            let (major, minor) = name.split_once(':').unwrap();
            let device = libc::makedev(major.parse().unwrap(), minor.parse().unwrap());
            let own = read_text(entry.path().join("diskseq"));
            let sequence = own.or_else(|_| read_text(entry.path().join("../diskseq")));
            let expected = sequence.map(|s| format!("{}:{}", boot.trim(), s.trim()));
            assert_eq!(super::medium_of_device(device), expected.ok(), "{name}");
        }
    }

    /// An entry of the volumes' folder that cannot be read makes the whole folder unread, as
    /// it may be a second name of a device whose other name would else be taken for its one
    /// volume. Before, such an entry was passed over (#283).
    #[test]
    fn an_unreadable_volume_entry_leaves_the_volumes_unread() {
        let temporary = format!("glimt-test-volumes-{}", std::process::id());
        let dir = std::env::temp_dir().join(temporary);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        assert_eq!(super::volumes_in(&dir).map(|found| found.len()), Some(0));
        std::os::unix::fs::symlink(dir.join("gone"), dir.join("1234-ABCD")).unwrap();
        assert_eq!(super::volumes_in(&dir), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A check that knows neither the listed inode nor a fingerprint looks at nothing, as it
    /// could refuse nothing. A star key on 500,000 files of a share, whose identities are
    /// forgotten, looked at each of them in the thread of Glimt's own files.
    #[test]
    fn a_check_that_knows_nothing_does_not_look() {
        use super::{KnownAs, is_still_the_file};
        let id = std::process::id();
        let path = &std::env::temp_dir().join(format!("glimt-test-knows-nothing-{id}"));
        std::fs::create_dir_all(path).unwrap();
        let share = crate::support::test_support::SimulatedShare::over(path);
        let flag = super::ListIsOld::default();
        assert!(is_still_the_file(path, KnownAs::listed(None, &flag)).is_ok());
        assert_eq!(share.looks_made(), 0, "a check that knows nothing looked");
        let known = super::identity_of(path);
        assert!(is_still_the_file(path, KnownAs::listed(known, &flag)).is_ok());
        assert!(
            share.looks_made() > 1,
            "a check that knows the inode did not look"
        );
        drop(share);
        std::fs::remove_dir_all(path).unwrap();
    }

    /// The system's list of mounts and udev's file of a disk, damaged in any way, are read
    /// without a panic. A mount point's name is the user's, or comes with a stick.
    #[test]
    fn survives_broken_mountinfo() {
        let seed = b"36 35 98:0 / /media/a\\040b rw,noatime master:1 - fuseblk /dev/sdb1 rw\n\
            22 1 0:21 / / rw - ext4 /dev/root rw\n";
        for bytes in crate::support::test_support::broken(seed) {
            let path = std::path::Path::new("/media/a b/x.jpg");
            super::file_system_type_in(&bytes, path, |_| Some("exfat".into()));
            super::is_mounted_whole_in(&bytes, path);
            super::mount_point_in(&bytes, path);
        }
        for bytes in crate::support::test_support::broken(b"S:disk/by-uuid/1\nE:ID_FS_TYPE=exfat\n")
        {
            super::file_system_type_in_udev(&String::from_utf8_lossy(&bytes));
        }
    }

    /// A save that fails in one test is not told in another test's window. Before, a window
    /// took a save error of a test beside it as its notice, in place of the notice its own
    /// test waited for (`every_undo_leaves_a_file_put_in_its_place`).
    #[test]
    fn a_save_error_in_a_test_stays_with_its_test() {
        crate::support::threads::spawn_in_a_test(|| super::save_failed("another test's error"))
            .join()
            .unwrap();
        assert_eq!(super::take_save_error(), None);
    }

    /// Saves over many files with other names (hard links), as a keywords job over a tree
    /// copied with `cp -al`, give one note with their count. Before, each file gave a note of
    /// its own, and the notice changed on every frame for the whole job.
    #[test]
    fn saves_over_hard_links_give_one_note_with_their_count() {
        let dir = std::env::temp_dir().join(format!("glimt-test-links-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let noted = || super::OTHER_NAMES_NOTED.with_borrow_mut(|n| n.take_note());
        noted();
        for name in ["a.xmp", "b.xmp", "c.xmp"] {
            std::fs::write(dir.join(name), "old").unwrap();
            std::fs::hard_link(dir.join(name), dir.join(format!("{name}.link"))).unwrap();
            super::replace_name(&dir.join(name), "new").unwrap();
        }
        let told = noted().unwrap_or_default();
        assert!(told.contains('3') && !told.contains("a.xmp"), "{told}");
        assert_eq!(noted(), None);
        // A name replaced once has one link, so it is not counted again.
        super::replace_name(&dir.join("a.xmp"), "newer").unwrap();
        assert_eq!(noted(), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A FUSE mount's type is shown by its program's name, and one named by its source, a URL or
    /// a path, as plain "fuse", as the source can hold a user's name (#312).
    /// Risk: a notice shows a FUSE mount's source, with the user's name in it.
    #[test]
    fn a_fuse_mounts_source_is_not_shown() {
        for (kind, shown) in [
            ("fuse.rclone", "fuse.rclone"),
            ("fuse.blobfuse2", "fuse.blobfuse2"),
            ("fuse.https://me@dav.example/photos", "fuse"),
            ("fuse.me@host:/photos", "fuse"),
            ("fuse./home/me/a:/home/me/b", "fuse"),
            ("nfs4", "nfs4"),
        ] {
            assert_eq!(super::shown_type(kind), shown, "{kind}");
        }
    }

    /// A rename the file system cannot do is told in plain words with the system's own after
    /// them, and keeps its kind. Another error, such as a permission denied, stays as it was.
    #[test]
    fn tells_a_rename_the_file_system_cannot_do_in_plain_words() {
        let to = std::env::temp_dir().join("glimt-test-rename-explained.jpg");
        let kind = super::file_system_type(&std::env::temp_dir()).unwrap();
        for errno in [18, 38, 95] {
            let raw = std::io::Error::from_raw_os_error(errno);
            let told = super::explain_rename_error(std::io::Error::from_raw_os_error(errno), &to);
            assert_eq!(told.kind(), raw.kind());
            let text = told.to_string();
            assert!(text.contains("does not allow this rename") && text.contains(&raw.to_string()));
            assert!(text.contains(&format!("({kind})")), "{text}");
        }
        // Permission denied, and EPERM, which a sticky folder or an immutable file gives.
        for errno in [13, 1] {
            let denied = super::explain_rename_error(std::io::Error::from_raw_os_error(errno), &to);
            assert_eq!(denied.raw_os_error(), Some(errno));
        }
    }

    /// A Flatpak with --filesystem=host shows a folder of the host's own file system (/srv) by
    /// a bind mount of that folder alone, over a tmpfs of its own. Such a mount is not a whole
    /// file system, so the trash by hand does not put a `.Trash-UID` at its top where the host's
    /// file managers never look (#108). A disk mounted on its own (a stick) is whole.
    #[test]
    fn tells_a_bind_mount_of_a_folder_from_a_whole_file_system() {
        let mounts = b"1 0 0:30 / / rw - tmpfs tmpfs rw\n\
            2 1 8:1 /srv /srv rw - ext4 /dev/sda1 rw\n\
            3 1 8:1 /run/media /run/media rw - ext4 /dev/sda1 rw\n\
            4 3 8:17 / /run/media/me/STICK rw - vfat /dev/sdb1 rw\n\
            5 1 8:33 /a\\040b /mnt/a\\040b rw - ext4 /dev/sdc1 rw\n";
        let whole = |p: &str| super::is_mounted_whole_in(mounts, std::path::Path::new(p));
        assert!(!whole("/srv"));
        assert!(!whole("/srv/photos/a.jpg"));
        assert!(whole("/run/media/me/STICK"));
        assert!(!whole("/run/media/me"));
        assert!(!whole("/mnt/a b"));
        assert!(whole("/tmp"));
        assert!(!super::is_mounted_whole_in(b"", std::path::Path::new("/")));
    }

    /// A mount that the host made itself, at whose top the host's gio puts a trash too, is not
    /// taken for a Flatpak's bind of a folder, though its root is not "/": a btrfs subvolume, also
    /// one named as its mount point, and a folder the host mounts at a place of another name.
    /// Before, each of them was refused, and the window asked to delete for good. A Flatpak's
    /// bind of a folder is still told, through --filesystem=host, =home and =/some/dir, on ext4,
    /// btrfs, overlay and vfat. The document portal (fuse.portal) is refused as remote before.
    #[test]
    fn tells_a_hosts_own_mount_from_a_flatpaks_bind_of_a_folder() {
        let whole =
            |mounts: &[u8], p: &str| super::is_mounted_whole_in(mounts, std::path::Path::new(p));
        // --filesystem=host on Fedora's btrfs, with a second disk of a subvolume of its own.
        let host = b"1 0 0:30 / / rw - tmpfs tmpfs rw\n\
            2 1 0:40 /root/srv /srv rw - btrfs /dev/sda3 rw,seclabel,subvolid=256,subvol=/root\n\
            3 1 0:40 /root/mnt /mnt rw - btrfs /dev/sda3 rw,seclabel,subvolid=256,subvol=/root\n\
            4 3 0:41 /@data /mnt/data rw - btrfs /dev/sdd1 rw,subvolid=257,subvol=/@data\n\
            5 1 0:42 /home /home rw - btrfs /dev/sda3 rw,seclabel,subvolid=258,subvol=/home\n\
            6 3 8:49 /photos /mnt/pictures rw - ext4 /dev/sdd2 rw\n\
            7 1 0:43 /opt /opt rw - overlay overlay rw,lowerdir=/l,upperdir=/u,workdir=/w\n\
            8 3 0:44 / /mnt/ov rw - overlay overlay rw,lowerdir=/l,upperdir=/u,workdir=/w\n";
        assert!(!whole(host, "/srv"));
        assert!(!whole(host, "/mnt"));
        assert!(whole(host, "/mnt/data"));
        assert!(whole(host, "/home"));
        assert!(whole(host, "/mnt/pictures"));
        assert!(!whole(host, "/opt"));
        assert!(whole(host, "/mnt/ov"));
        // --filesystem=home with /home a disk of its own, and --filesystem=/some/dir in a folder
        // of a subvolume, of a stick and of a host's bind mount of a folder.
        let dirs = b"1 0 0:30 / / rw - tmpfs tmpfs rw\n\
            2 1 8:2 /u /home/u rw - ext4 /dev/sda2 rw\n\
            3 1 0:41 /@data/photos /mnt/data/photos rw - btrfs /dev/sdd1 rw,subvol=/@data\n\
            4 1 8:17 /DCIM /run/media/u/STICK/DCIM rw - vfat /dev/sdb1 rw\n\
            5 1 8:49 /photos/2024 /mnt/pictures/2024 rw - ext4 /dev/sdd2 rw\n";
        for top in ["/home/u", "/mnt/data/photos", "/run/media/u/STICK/DCIM"] {
            assert!(!whole(dirs, top), "{top}");
        }
        assert!(!whole(dirs, "/mnt/pictures/2024"));
        assert!(super::is_remote("fuse.portal"));
    }

    /// A folder is placed in its file system by the mount that holds it: a bind mount's folder
    /// below the folder it shows, and the empty mount point under it, while the bind is not
    /// mounted, at its own path on the disk above (#270).
    /// Risk: a folder behind a bind mount is placed wrongly, and its job log is judged done.
    #[test]
    fn places_a_folder_in_its_file_system() {
        let mounted = b"1 0 8:1 / / rw - ext4 /dev/sda1 rw\n\
            2 1 8:1 /srv/photos /home/u/photos rw - ext4 /dev/sda1 rw\n\
            3 1 8:17 / /run/media/u/STICK rw - vfat /dev/sdb1 rw\n";
        let place =
            |mounts: &[u8], p: &str| super::path_in_file_system_in(mounts, std::path::Path::new(p));
        let path = |p: &str| Some(std::path::PathBuf::from(p));
        assert_eq!(
            place(mounted, "/home/u/photos/2024"),
            path("/srv/photos/2024")
        );
        assert_eq!(place(mounted, "/home/u/photos"), path("/srv/photos"));
        assert_eq!(place(mounted, "/run/media/u/STICK/DCIM"), path("/DCIM"));
        assert_eq!(place(mounted, "/run/media/u/STICK"), path("/"));
        let not_mounted = b"1 0 8:1 / / rw - ext4 /dev/sda1 rw\n";
        assert_eq!(place(not_mounted, "/home/u/photos"), path("/home/u/photos"));
        assert_eq!(place(b"", "/home/u/photos"), None);
        // The real table places its own top.
        assert!(super::path_in_file_system(std::path::Path::new("/")).is_some());
    }

    /// A host's mount of a folder that the Flatpak shows through its mount of a host's folder
    /// gets a trash at its top where it is on another device than the folder above, as gio
    /// stops there, also at a place of the same name (#161). One on the same device as the
    /// folder above, where gio walks on, and one on the sandbox's own top, whose folder above on
    /// the host is not seen, get none, also at a place of another name (#162).
    /// Risk: the Flatpak trashes into a folder that gio does not take for the mount's trash.
    #[test]
    fn tells_a_hosts_mount_of_a_folder_by_the_folder_above_it() {
        let whole =
            |mounts: &[u8], p: &str| super::is_mounted_whole_in(mounts, std::path::Path::new(p));
        let mounts = b"1 0 0:30 / / rw - tmpfs tmpfs rw\n\
            2 1 8:2 /u /home/u rw - ext4 /dev/sda2 rw\n\
            3 2 8:1 /photos /home/u/photos rw - ext4 /dev/sda1 rw\n\
            4 2 8:2 /u/old /home/u/older rw - ext4 /dev/sda2 rw\n\
            5 1 8:1 /srv/photos /pictures rw - ext4 /dev/sda1 rw\n";
        assert!(whole(mounts, "/home/u/photos/2024"));
        assert!(!whole(mounts, "/home/u/older"));
        assert!(!whole(mounts, "/pictures"));
        assert!(!whole(mounts, "/home/u"));
    }

    /// The mount that holds a path is the one the kernel finds going down through the mounts:
    /// the later one where two are at the same place, and a mount added later at /mnt that hides
    /// one at /mnt/card added before it. A mount point with a space in it is read as the kernel
    /// writes it, and one whose name is not UTF-8 is found too. A mount point that only starts
    /// with the same letters does not hold the path.
    #[test]
    fn finds_the_mount_that_holds_a_path() {
        use std::os::unix::ffi::OsStrExt;
        let mounts = b"1 0 8:1 / / rw - ext4 /dev/sda1 rw\n\
            2 1 8:33 / /media/me/K\xf8RT rw shared:5 - vfat /dev/sdc1 rw\n\
            3 1 0:50 / /run/user/1000/gvfs rw - fuse.gvfsd-fuse gvfsd-fuse rw\n\
            4 1 8:17 / /media/me/CARD\\040ONE rw - vfat /dev/sdb1 rw\n\
            5 1 0:51 / /mnt/cloud rw - fuse.rclone remote: rw\n\
            6 5 0:52 / /mnt/cloud rw - cifs //nas/photos rw\n\
            7 1 8:49 / /mnt/old/card rw - vfat /dev/sdd1 rw\n\
            8 1 0:53 / /mnt/old rw - tmpfs tmpfs rw\n\
            9 8 8:65 / /mnt/old/new rw - exfat /dev/sde1 rw\n\
            10 11 8:81 / /srv/card rw - vfat /dev/sdf1 rw\n\
            11 1 0:54 / /srv rw - tmpfs tmpfs rw\n\
            12 1 8:97 / /media/me/EXFAT rw - fuseblk /dev/sdg1 rw,user_id=0\n\
            13 1 8:113 / /media/me/NTFS rw - fuseblk /dev/sdh1 rw,user_id=0\n\
            broken\n";
        let udev = |dev: &[u8]| (dev == b"8:97").then(|| "exfat".to_owned());
        let kind = |p: &str| super::file_system_type_in(mounts, std::path::Path::new(p), udev);
        assert_eq!(kind("/home/me/a.jpg").as_deref(), Some("ext4"));
        let gvfs = "/run/user/1000/gvfs/sftp:host=nas/a.jpg";
        assert_eq!(kind(gvfs).as_deref(), Some("fuse.gvfsd-fuse"));
        // A phone (mtp://) or a camera (gphoto2://) opened through gvfs is on its FUSE mount
        // too, so it counts as a network folder, and no trash is offered there.
        for device in ["mtp:host=SAMSUNG_123/Phone/DCIM", "gphoto2:host=Canon/DCIM"] {
            let found = kind(&format!("/run/user/1000/gvfs/{device}/a.jpg")).unwrap();
            assert!(
                super::is_network(&found) && super::is_remote(&found),
                "{device}"
            );
        }
        assert_eq!(kind("/media/me/CARD ONE/DCIM").as_deref(), Some("vfat"));
        assert_eq!(kind("/media/me/CARD").as_deref(), Some("ext4"));
        assert_eq!(kind("/mnt/cloud/a.jpg").as_deref(), Some("cifs"));
        assert_eq!(kind("/mnt/cloudy").as_deref(), Some("ext4"));
        assert_eq!(kind("/mnt/old/card/a.jpg").as_deref(), Some("tmpfs"));
        assert_eq!(kind("/mnt/old/new/a.jpg").as_deref(), Some("exfat"));
        // A mount moved onto another keeps its place in the table, before the one it is on.
        assert_eq!(kind("/srv/card/a.jpg").as_deref(), Some("vfat"));
        // exFAT through FUSE is known by the type udev found on its disk, when udev knows it.
        assert_eq!(kind("/media/me/EXFAT/a.jpg").as_deref(), Some("exfat"));
        assert_eq!(kind("/media/me/NTFS/a.jpg").as_deref(), Some("fuseblk"));
        let udev_file = "S:disk/by-uuid/1234-ABCD\nE:ID_FS_USAGE=filesystem\nE:ID_FS_TYPE=exfat\n";
        assert_eq!(
            super::file_system_type_in_udev(udev_file).as_deref(),
            Some("exfat")
        );
        assert_eq!(super::file_system_type_in_udev("E:ID_FS_TYPE=\n"), None);
        let latin1 = std::path::Path::new(std::ffi::OsStr::from_bytes(b"/media/me/K\xf8RT/a.jpg"));
        assert_eq!(
            super::file_system_type_in(mounts, latin1, udev).as_deref(),
            Some("vfat")
        );
        assert!(super::is_remote("fuse.rclone") && super::is_remote("cifs"));
        assert!(!super::is_remote("fuseblk") && !super::is_remote("vfat"));
        // A type not known to be local counts as a share, also one Glimt has no name for (#322).
        assert!(super::is_remote("virtiofs") && super::is_remote("vboxsf"));
        assert!(!super::is_remote("ext4") && !super::is_remote("exfat"));
        // An automount's place and the kernel's own file systems are on this computer.
        assert!(!super::is_remote("autofs") && !super::is_remote("proc"));
    }

    /// A FUSE mount of plain type "fuse", with no subtype, is told by its source: one that names
    /// another computer (davfs2's URL, a host's folder) or a network program (blobfuse2,
    /// go-mtpfs) is a network folder, and a local one is not, though both count as remote, so
    /// that no trash is offered there. Before, every such mount counted as a local disk (#257).
    #[test]
    fn a_plain_fuse_mount_is_told_by_its_source() {
        let mounts = b"1 0 8:1 / / rw - ext4 /dev/sda1 rw\n\
            2 1 0:60 / /mnt/dav rw - fuse https://dav.example.com/remote.php rw,user_id=0\n\
            3 1 0:61 / /mnt/blob rw - fuse blobfuse2 rw\n\
            4 1 0:62 / /mnt/phone rw - fuse go-mtpfs rw\n\
            5 1 0:63 / /mnt/nas rw - fuse me@nas:/photos rw\n\
            6 1 0:64 / /mnt/pool rw - fuse /mnt/a:/mnt/b rw\n\
            7 1 0:65 / /mnt/vault rw - fuse vault rw\n\
            8 1 0:66 / /mnt/disk rw - autofs systemd-1 rw\n";
        let kind = |p: &str| {
            let path = std::path::Path::new(p);
            super::file_system_type_in(mounts, path, |_| None).unwrap()
        };
        for network in [
            "/mnt/dav/a.jpg",
            "/mnt/blob",
            "/mnt/phone",
            "/mnt/nas/a.jpg",
        ] {
            let found = kind(network);
            assert!(super::is_network(&found), "{network}: {found}");
            assert!(super::is_remote(&found), "{network}: {found}");
        }
        for local in ["/mnt/pool/a.jpg", "/mnt/vault"] {
            let found = kind(local);
            assert!(!super::is_network(&found), "{local}: {found}");
            assert!(super::is_remote(&found), "{local}: {found}");
        }
        // A source of one plain word may be a user's name, and is not shown (#320).
        assert_eq!(super::shown_type(&kind("/mnt/vault")), "fuse");
        let below = super::mounted_types_below_in(mounts, std::path::Path::new("/mnt"));
        assert_eq!(below.iter().filter(|k| super::is_network(k)).count(), 4);
        assert!(super::is_remote("fuse") && !super::is_network("fuse"));
    }

    /// One sync of the whole file system is trusted only where its sync of the whole commits and
    /// empties the disk's cache, decided by the type the mount itself has. A disk through FUSE
    /// (whatever udev found on it), FAT, ext2, NTFS, a stacked file system, a share and a type
    /// not known get a sync of each file.
    #[test]
    fn only_a_file_system_whose_sync_commits_is_put_on_disk_by_one_sync() {
        let one_sync = super::sync_of_the_whole_commits;
        for kind in [
            "ext3", "ext4", "xfs", "btrfs", "f2fs", "bcachefs", "tmpfs", "ramfs",
        ] {
            assert!(one_sync(kind), "{kind}");
        }
        for kind in [
            "vfat",
            "msdos",
            "ext2",
            "ntfs",
            "ntfs3",
            "fuseblk",
            "ecryptfs",
            "overlay",
            "virtiofs",
            "fuse",
            "fuse.gocryptfs",
            "smb3",
            "cifs",
            "nfs4",
            "9p",
            "",
            "?",
            "a-file-system-not-made-yet",
        ] {
            assert!(!one_sync(kind), "{kind}");
        }
        // ntfs-3g, exfat-fuse and fuse2fs, which udev knows by the type on their disks.
        let mounts = b"1 0 8:1 / / rw - ext4 /dev/sda1 rw\n\
            2 1 8:17 / /media/me/NTFS rw - fuseblk /dev/sdb1 rw,user_id=0\n\
            3 1 8:33 / /media/me/EXFAT rw - fuseblk /dev/sdc1 rw,user_id=0\n\
            4 1 8:49 / /media/me/EXT4 rw - fuseblk /dev/sdd1 rw,user_id=0\n";
        let udev = |dev: &[u8]| match dev {
            b"8:17" => Some("ntfs".to_owned()),
            b"8:33" => Some("exfat".to_owned()),
            b"8:49" => Some("ext4".to_owned()),
            _ => None,
        };
        for (folder, on_disk) in [
            ("/media/me/NTFS/.Trash-1000/info", "ntfs"),
            ("/media/me/EXFAT/.Trash-1000/info", "exfat"),
            ("/media/me/EXT4/.Trash-1000/info", "ext4"),
        ] {
            let folder = std::path::Path::new(folder);
            let kind = super::file_system_type_in(mounts, folder, udev);
            assert_eq!(kind.as_deref(), Some(on_disk));
            let mounted = super::mounted_type_in(mounts, folder);
            assert_eq!(mounted.as_deref(), Some("fuseblk"));
            assert!(!one_sync(&mounted.unwrap()), "{on_disk}");
        }
        let home = super::mounted_type_in(mounts, std::path::Path::new("/home/me"));
        assert!(one_sync(&home.unwrap()));
    }

    /// Whether a folder's file system is put on disk by one sync is asked of the folder, and
    /// answered by the type its mount has, which a test gives its folder with `test_mount`. Before,
    /// each caller passed a type, and passing udev's type of the disk ("ntfs" under ntfs-3g)
    /// would have trusted one sync of a FUSE mount (#165).
    /// Risk: one sync is trusted on a FUSE mount, and a kill loses a file written there.
    #[test]
    fn the_one_sync_is_asked_of_a_folder_by_its_mounts_type() {
        use crate::files::file_ops::test_mount;
        let folder =
            std::env::temp_dir().join(format!("glimt-test-one-sync-asked-{}", std::process::id()));
        test_mount(&folder, Some("fuseblk"));
        assert!(!super::is_put_on_disk_by_one_sync(&folder.join("info")));
        test_mount(&folder, Some("ext4"));
        assert!(super::is_put_on_disk_by_one_sync(&folder.join("info")));
        test_mount(&folder, None);
    }

    /// In a chroot, the top mounts are those whose parents are outside it. One that alone
    /// starts a path holds it. Where several at different places start it, the one the path
    /// reaches is not known, and neither is a path that no top mount starts.
    #[test]
    fn a_chroot_with_several_top_mounts_answers_only_what_it_knows() {
        let mounts = b"30 20 0:60 / / rw - tmpfs tmpfs rw\n\
            31 20 0:5 / /proc rw - proc proc rw\n\
            32 30 8:17 / /card rw - vfat /dev/sdb1 rw\n";
        let none = |_: &[u8]| None;
        let kind = |m: &[u8], p: &str| super::file_system_type_in(m, std::path::Path::new(p), none);
        assert_eq!(kind(mounts, "/proc/1/status"), None);
        assert_eq!(kind(mounts, "/card/a.jpg").as_deref(), Some("vfat"));
        assert_eq!(kind(mounts, "/home/a.jpg").as_deref(), Some("tmpfs"));
        let no_root = b"31 20 0:5 / /proc rw - proc proc rw\n\
            33 20 0:6 / /dev rw - devtmpfs udev rw\n";
        assert_eq!(kind(no_root, "/proc/1").as_deref(), Some("proc"));
        assert_eq!(kind(no_root, "/home/a.jpg"), None);
    }

    /// A replace whose write fails never runs the step before the rename, so Save As over a file
    /// keeps that file's sidecar when the disk is full. A step that fails leaves the file as it
    /// was, with no temporary file beside it.
    #[test]
    fn replace_name_runs_its_step_only_after_a_whole_write() {
        let dir = std::env::temp_dir().join(format!("glimt-test-name-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("b.png");
        super::create_file(&file, "old").unwrap();
        let full = || Err(std::io::Error::other("no space left"));
        let mut ran = false;
        let step = || {
            ran = true;
            Ok(super::nothing_to_undo)
        };
        assert!(super::replace_name_with(&file, |_| full(), step).is_err());
        assert!(!ran);
        use std::io::Write;
        let fails = || full().map(|()| super::nothing_to_undo);
        let new = |f: &mut std::fs::File| f.write_all(b"new");
        assert!(super::replace_name_with(&file, new, fails).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "old");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A replace's rename that failed with an error that may mean it was done is never taken
    /// back, not even while the name still opens as the file that was there and the new version
    /// is still beside it, which is what a share that lost its answer, or renamed by a copy whose
    /// delete failed, also shows. The undo is told so and says what it left. Every error number
    /// that `may_have_been_done` counts is tried, so a new guess at "not done" fails here. The
    /// rename is done when the new version is gone and the name is there, and an error that
    /// surely means not done (EBUSY) takes the step back. Before, a name that still opened as
    /// the file that was there counted as a rename not done, and the step was taken back.
    #[test]
    fn a_rename_that_may_have_been_done_is_never_taken_back() {
        use super::RenameFailed::{self, MayHaveBeenDone, NotDone};
        let dir =
            std::env::temp_dir().join(format!("glimt-test-never-back-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (tmp, path) = (dir.join(".new"), dir.join("a.png"));
        std::fs::write(&tmp, "new").unwrap();
        std::fs::write(&path, "old").unwrap();
        let undo_told = |e: std::io::Error| {
            let mut told = None;
            let undo = |failed: RenameFailed| {
                told = Some(failed);
                match failed {
                    NotDone => Ok(()),
                    MayHaveBeenDone => Err(std::io::Error::other("left at .aside")),
                }
            };
            let result = super::taken_back(e, true, (&tmp, &path), undo);
            (result.map_err(|e| e.to_string()), told)
        };
        let mut tried = 0;
        for errno in 1..200 {
            let e = std::io::Error::from_raw_os_error(errno);
            if !super::may_have_been_done(&e, &tmp) {
                continue;
            }
            tried += 1;
            let (result, told) = undo_told(e);
            assert_eq!(told, Some(MayHaveBeenDone), "{errno}");
            assert!(result.unwrap_err().contains("left at .aside"), "{errno}");
        }
        assert!(tried > 10, "{tried}");
        let both_names = std::io::Error::other(super::MayBeUnderBothNames("lost".into()));
        assert_eq!(undo_told(both_names).1, Some(MayHaveBeenDone));
        let busy = std::io::Error::from_raw_os_error(libc::EBUSY);
        assert_eq!(undo_told(busy).1, Some(NotDone));
        std::fs::remove_file(&tmp).unwrap();
        let (result, told) = undo_told(std::io::Error::from_raw_os_error(libc::EIO));
        assert_eq!((result, told), (Ok(()), None));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Copying and moving never replace a file at the destination, and move or copy otherwise;
    /// a copy leaves no half file behind.
    /// One step: the new name taken by nothing else, or refused; a source that is not there
    /// is told so.
    #[test]
    fn renames_in_one_step_never_over_a_file() {
        let dir = std::env::temp_dir().join(format!("glimt-test-noreplace-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b, c) = (dir.join("a"), dir.join("b"), dir.join("c"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        let taken = super::rename_noreplace(&a, &b).unwrap_err();
        assert_eq!(taken.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "b");
        super::rename_noreplace(&a, &c).unwrap();
        assert!(!a.exists() && c.exists());
        let gone = super::rename_noreplace(&a, &dir.join("d")).unwrap_err();
        assert_eq!(gone.kind(), std::io::ErrorKind::NotFound);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Where the file system cannot rename in one step without replacing (FAT, exFAT, ntfs-3g,
    /// NFS, many FUSE shares), a rename is a link and an unlink, and where it cannot link
    /// either, a rename after a look. Neither replaces a file. A source whose unlink is refused
    /// keeps its name and loses the new one, and a source gone meanwhile counts as moved.
    #[test]
    fn renames_without_one_step_never_over_a_file() {
        let dir = std::env::temp_dir().join(format!("glimt-test-fallback-{}", std::process::id()));
        let (a, b, c) = (dir.join("a"), dir.join("b"), dir.join("c"));
        let text = |p: &std::path::Path| std::fs::read_to_string(p).unwrap();
        for links in [true, false] {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&a, "a").unwrap();
            std::fs::write(&b, "b").unwrap();
            let share = crate::support::test_support::SimulatedShare::over(&dir);
            share.cannot_rename_in_one_step();
            if !links {
                share.cannot_link();
            }
            let taken = super::rename_never_over(super::Checked::in_a_test(&a), &b);
            let renamed = super::rename_never_over(super::Checked::in_a_test(&a), &c);
            drop(share);
            assert!(taken.failed_in_a_test().is_name_taken());
            assert_eq!(text(&b), "b");
            renamed.done_in_a_test().in_a_test();
            assert!(!a.exists() && text(&c) == "a");
        }
        // A folder cannot be unlinked as a file, as a file in another user's sticky folder
        // cannot.
        let (folder, linked) = (dir.join("folder"), dir.join("linked"));
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&linked, "x").unwrap();
        assert!(super::unlink_linked(&folder, &linked).is_err());
        assert!(folder.is_dir() && !linked.exists());
        std::fs::write(&linked, "x").unwrap();
        super::unlink_linked(&dir.join("gone"), &linked).unwrap();
        assert_eq!(text(&linked), "x");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Risk: a step whose answer was lost reaches its caller as one not done, which then undoes it.
    #[test]
    fn a_step_whose_answer_was_lost_comes_as_maybe_done() {
        let dir = std::env::temp_dir().join(format!("glimt-test-stepped-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b, c) = (dir.join("a.jpg"), dir.join("b.jpg"), dir.join("c.jpg"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&c, "c").unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        // Done, its answer lost, and no look can tell afterwards.
        share.loses_answers_from(&a, libc::EIO);
        share.fails_after_step(&a, &[&a, &b], libc::EIO);
        let lost = super::rename_never_over(super::Checked::in_a_test(&a), &b);
        drop(share);
        assert!(
            matches!(lost.outcome_ref(), super::StepOutcome::MaybeDone(_)),
            "{lost:?}"
        );
        // A name taken is the file system's answer that nothing was done.
        let taken = super::rename_never_over(super::Checked::in_a_test(&c), &b);
        assert!(
            matches!(taken.outcome_ref(), super::StepOutcome::NotDone(_)),
            "{taken:?}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A rename whose answer was lost counts as done only when the file at its new name has the
    /// fingerprint the file had before it. A photo that another program moved away at that
    /// moment, while another file came to the new name, is not counted as moved, so its sidecar
    /// and marks stay where they are and the error is told. Before, any file at the new name
    /// counted the rename as done (#176). Where the file system keeps a file's inode, a copy of
    /// the photo with its size and time, and another folder at a folder's new name, are not it
    /// either. Before, the copy counted, and any folder at the new name did.
    #[test]
    fn a_rename_whose_answer_was_lost_is_done_only_with_its_file_at_the_new_name() {
        use super::{BeforeRename, done_after_all};
        use crate::files::file_ops::test_mount;
        let dir =
            std::env::temp_dir().join(format!("glimt-test-lost-other-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.jpg"), dir.join("b.jpg"));
        let lost = || Err(std::io::Error::from_raw_os_error(libc::EIO));
        // Glimt's own rename, done and its answer lost, of a file and of a folder.
        std::fs::write(&a, "a").unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.loses_answers_from(&a, libc::EIO);
        let renamed = super::rename_never_over(super::Checked::in_a_test(&a), &b);
        drop(share);
        renamed.done_in_a_test().in_a_test();
        let (sub, moved) = (dir.join("sub"), dir.join("moved"));
        std::fs::create_dir(&sub).unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.loses_answers_from(&sub, libc::EIO);
        let renamed = super::rename_never_over(super::Checked::in_a_test(&sub), &moved);
        drop(share);
        renamed.done_in_a_test().in_a_test();
        // The photo moved away by another program, and another file at the new name.
        std::fs::remove_file(&b).unwrap();
        std::fs::write(&a, "a").unwrap();
        let before = BeforeRename::of(&a, &std::fs::symlink_metadata(&a).unwrap());
        std::fs::remove_file(&a).unwrap();
        std::fs::write(&b, "another").unwrap();
        assert!(done_after_all(lost(), &a, Some((&b, before))).is_err());
        // A copy with the photo's size and time, such as `cp -p` makes, is another file where
        // the file system keeps a file's inode.
        std::fs::write(&b, "a").unwrap();
        let same_time = |path: &std::path::Path, as_in: &std::path::Path| {
            let time = std::fs::symlink_metadata(as_in)
                .unwrap()
                .modified()
                .unwrap();
            let file = std::fs::File::options().write(true).open(path).unwrap();
            file.set_modified(time).unwrap();
        };
        std::fs::write(&a, "a").unwrap();
        same_time(&b, &a);
        let before = BeforeRename::of(&a, &std::fs::symlink_metadata(&a).unwrap());
        std::fs::remove_file(&a).unwrap();
        test_mount(&dir, Some("ext4"));
        let copy_counted = done_after_all(lost(), &a, Some((&b, before)));
        test_mount(&dir, None);
        assert!(copy_counted.is_err());
        // Another folder at a folder's new name is not the folder either.
        let before = BeforeRename::of(&moved, &std::fs::symlink_metadata(&moved).unwrap());
        // Moved away first, so that the new folder cannot be given its inode.
        std::fs::rename(&moved, dir.join("away")).unwrap();
        std::fs::create_dir(&moved).unwrap();
        test_mount(&dir, Some("ext4"));
        let other_folder_counted = done_after_all(lost(), &sub, Some((&moved, before)));
        test_mount(&dir, None);
        assert!(other_folder_counted.is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A rename whose look at its file first fails is not tried, and its error says that it
    /// was not done, so no caller takes it for a rename that a share may have done. Before, the
    /// rename was tried, and when it was done with its answer lost, it counted as failed, as
    /// nothing from before could tell it (#275).
    #[test]
    fn a_rename_after_a_failed_look_is_not_tried() {
        let dir = std::env::temp_dir().join(format!(
            "glimt-test-look-before-rename-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.jpg"), dir.join("b.jpg"));
        std::fs::write(&a, "a").unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.fails(&a, libc::EIO);
        let renamed = super::rename_never_over(super::Checked::in_a_test(&a), &b);
        drop(share);
        let e = renamed.failed_in_a_test();
        assert!(!e.may_have_been_done(), "{e}");
        assert!(a.exists() && !b.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A rename whose answer was lost on a file system that gives a renamed file a new time
    /// (rclone, s3fs, MTP) counts as done when its file is at the new name with its size and a
    /// time from the rename on. Where the file system keeps a file's inode, a new time is not
    /// enough, and a file with an old time of another moment is not the file either. Before, the
    /// rename never counted as done there, as the time it had never matched (#276).
    #[test]
    fn a_rename_that_gave_its_file_a_new_time_counts_as_done() {
        use super::{BeforeRename, done_after_all};
        use crate::files::file_ops::test_mount;
        let dir = std::env::temp_dir().join(format!("glimt-test-new-time-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.jpg"), dir.join("b.jpg"));
        let lost = || Err(std::io::Error::from_raw_os_error(libc::EIO));
        let set_time = |path: &std::path::Path, time: std::time::SystemTime| {
            let file = std::fs::File::options().write(true).open(path).unwrap();
            file.set_modified(time).unwrap();
        };
        let an_hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::write(&a, "a").unwrap();
        set_time(&a, an_hour_ago);
        let before = BeforeRename::of(&a, &std::fs::symlink_metadata(&a).unwrap());
        std::fs::rename(&a, &b).unwrap();
        set_time(&b, std::time::SystemTime::now());
        let judged = |kind: &str| {
            test_mount(&dir, Some(kind));
            let judged = done_after_all(lost(), &a, Some((&b, before)));
            test_mount(&dir, None);
            judged.is_ok()
        };
        assert!(judged("fuse.rclone"));
        assert!(!judged("ext4"));
        // A file of the same size with a time from before the rename is another file.
        set_time(&b, an_hour_ago + std::time::Duration::from_secs(60));
        assert!(!judged("fuse.rclone"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A move whose old name a share failed to unlink without saying that it did nothing (EIO
    /// after a lost answer, while its cache still shows the old name) keeps both names and says
    /// so, because the new name may be the only copy left. One refused (no right to it, a name
    /// too long) takes the new name back, so that the move is all or nothing.
    #[test]
    fn an_unlink_that_may_have_been_done_keeps_both_names() {
        let dir = std::env::temp_dir().join(format!("glimt-test-unlink-{}", std::process::id()));
        let (a, b) = (dir.join("a.jpg"), dir.join("b.jpg"));
        let answers = [
            (libc::EIO, true),
            (libc::ETIMEDOUT, true),
            (libc::EPERM, false),
            (libc::ENAMETOOLONG, false),
            (libc::EINVAL, false),
            // An error that Glimt does not know may hide an unlink done, so both names stay.
            (libc::EBADE, true),
        ];
        for (errno, keeps_both) in answers {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&a, "a").unwrap();
            let share = crate::support::test_support::SimulatedShare::over(&dir);
            share.cannot_rename_in_one_step();
            share.unlink_fails(&a, errno);
            let renamed = super::rename_never_over(super::Checked::in_a_test(&a), &b);
            drop(share);
            let error = renamed.failed_in_a_test().to_string();
            assert!(a.exists(), "{errno}");
            assert_eq!(b.exists(), keeps_both, "{errno}");
            // The text says what is known: the old name may be gone, so the user checks both.
            assert_eq!(
                error.contains("may be under both names"),
                keeps_both,
                "{error}"
            );
            assert_eq!(error.contains("check both"), keeps_both, "{error}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A link that NFSv3 made and then answered AlreadyExists, as a LINK sent again after its
    /// first answer was lost does, is a rename done: the old name goes and the call succeeds.
    /// Before, it was taken for a name in the way, and a new file (`create_file`) was left
    /// under its hidden name and its own name both (#307). A name that holds another file is
    /// still refused.
    /// Risk: a lost answer of NFSv3 leaves a new file under two names.
    #[test]
    fn a_link_made_and_answered_already_there_is_a_rename_done() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-link-exists-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b, c) = (dir.join("a.jpg"), dir.join("b.jpg"), dir.join("c.jpg"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&c, "c").unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.cannot_rename_in_one_step();
        share.link_answers_already_there(&a);
        let renamed = super::rename_never_over(super::Checked::in_a_test(&a), &b);
        let refused = super::rename_never_over(super::Checked::in_a_test(&b), &c);
        drop(share);
        renamed.done_in_a_test().in_a_test();
        assert!(!a.exists());
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "a");
        assert!(refused.failed_in_a_test().is_name_taken());
        assert_eq!(std::fs::read_to_string(&c).unwrap(), "c");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The mounts below a folder are those whose mount points are inside it, not the folder's
    /// own mount, nor one beside it whose name only starts with the same letters.
    #[test]
    fn finds_the_mounts_below_a_folder() {
        let mounts = b"1 0 8:1 / / rw - ext4 /dev/sda1 rw\n\
            2 1 0:50 / /home/u/Pictures/nas rw - cifs //nas/p rw\n\
            3 1 0:51 / /home/u/Pictures rw - ext4 /dev/sdb1 rw\n\
            4 1 0:52 / /home/u/Pictures2 rw - fuse.sshfs h: rw\n";
        let below = |dir: &str| super::mounted_types_below_in(mounts, std::path::Path::new(dir));
        assert_eq!(below("/home/u/Pictures"), ["cifs"]);
        assert_eq!(below("/home/u/Pictures/nas"), Vec::<String>::new());
        assert_eq!(below("/home"), ["cifs", "ext4", "fuse.sshfs"]);
    }

    /// A path is in the mount that holds it, and on gvfs, which serves every share through one
    /// mount, in the folder of its share, so that each share has a turn of its own.
    #[test]
    fn finds_the_mount_point_of_a_path() {
        let mounts = b"1 0 8:1 / / rw - ext4 /dev/sda1 rw\n\
            2 1 0:50 / /home/u/Pictures/nas rw - cifs //nas/p rw\n\
            3 1 0:51 / /run/user/1000/gvfs rw - fuse.gvfsd-fuse gvfsd-fuse rw\n";
        let at = |path: &str| super::mount_point_in(mounts, std::path::Path::new(path));
        assert_eq!(at("/home/u/Pictures/a.jpg"), Some("/".into()));
        let nas = Some("/home/u/Pictures/nas".into());
        assert_eq!(at("/home/u/Pictures/nas/b/a.jpg"), nas);
        assert_eq!(
            at("/run/user/1000/gvfs/smb-share:server=n,share=p/a.jpg"),
            Some("/run/user/1000/gvfs/smb-share:server=n,share=p".into())
        );
        assert_eq!(
            at("/run/user/1000/gvfs"),
            Some("/run/user/1000/gvfs".into())
        );
    }

    /// A listing of files in several folders parses the mount table once, however many folders
    /// it looks up there. Before, it parsed the whole table again for each folder, which a list
    /// with subfolders of 10,000 folders did 10,000 times.
    #[test]
    fn a_listing_parses_the_mount_table_once() {
        let names = ["a/1.jpg", "b/2.jpg", "c/3.jpg", "c/4.jpg"];
        let mut files: Vec<crate::model::listing::ListedName> =
            names.iter().map(|n| (n.into(), None)).collect();
        super::MOUNT_TABLES_PARSED.set(0);
        super::forget_passing_identities(std::path::Path::new("/tmp"), &mut files);
        assert_eq!(super::MOUNT_TABLES_PARSED.get(), 1);
    }

    /// The facts of a disk follow its file system's type: its inodes last only on a type known to
    /// keep them, and a type that could not be read is a case of its own, which every place that
    /// asks takes for inodes that may change. FAT, exFAT, CIFS with noserverino, FUSE and a type
    /// Glimt does not know may make inode numbers up, so a file or folder there would be taken
    /// for another one.
    #[test]
    fn a_disks_inodes_last_only_where_its_file_system_keeps_them() {
        use super::{DiskFacts, Inodes};
        let facts = |kind| {
            let facts = DiskFacts::of_type(kind);
            (facts.inodes, facts.inodes_last())
        };
        let unknown = "a-type-glimt-does-not-know";
        for kind in [
            "vfat",
            "exfat",
            "cifs",
            "fuse.sshfs",
            "fuse.rclone",
            "fuseblk",
            unknown,
        ] {
            assert_eq!(facts(Some(kind)), (Inodes::MayChange, false), "{kind}");
        }
        for kind in ["ext4", "btrfs", "xfs", "tmpfs", "overlay", "nfs4"] {
            assert_eq!(facts(Some(kind)), (Inodes::Last, true), "{kind}");
        }
        // The mount table could not be read.
        assert_eq!(facts(None), (Inodes::NotKnown, false));
    }

    /// An edit that waited for its list to be checked keeps the identity its read looked up
    /// where Glimt wrote the file anew since the listing or no listing has given the file one
    /// yet, takes the listing's where it knows the same one, takes none where the disk keeps
    /// none, and is left out where the listing found another file. Risk: settled on none, the
    /// edit was written unchecked to whatever file another program put at the name (#348).
    #[test]
    fn an_edit_settled_on_a_file_written_anew_keeps_the_identity_read() {
        use crate::model::list::List;
        let id = std::num::NonZeroU64::new;
        let rows = [
            ("anew", id(1)),
            ("fat", None),
            ("other", id(2)),
            ("same", id(7)),
            ("given", None),
        ];
        let rows = rows.map(|(name, identity)| (std::ffi::OsString::from(name), identity));
        let mut list = List::in_a_test(rows.to_vec());
        list.forget_identities(&[std::ffi::OsStr::new("anew")].into());
        list.note_shown_before_its_listing("given".into());
        let folder = crate::model::folder::Folder::new(None, Vec::new(), Vec::new());
        // The edit of each row's file, read before the listing with the identity 7.
        let settled = |i| {
            let edit = super::ListedFile {
                path: list.listed_identity(&folder, i).path().to_path_buf(),
                listed_as: super::ListedAs::Listed(id(7)),
                list_is_old: Default::default(),
            };
            (edit.settled_on(list.listed_identity(&folder, i))).map(|file| file.identity())
        };
        assert_eq!(settled(0), Some(id(7)));
        assert_eq!(settled(1), Some(None));
        assert_eq!(settled(2), None);
        assert_eq!(settled(3), Some(id(7)));
        assert_eq!(settled(4), Some(id(7)));
    }

    /// A file is judged only by the list's row of its own path: an edit read at one path and
    /// judged by the row of another, or settled on it, is no file at all, also where that row
    /// is a FAT card's, which the list knows by none. Risk (0.114 audit, R3-1): the row of
    /// another file took the identity away, and a write or a delete of any path passed with no
    /// look. Risk (R4-1): an edit judged by another row was kept, and its save was refused for
    /// good.
    #[test]
    fn a_file_is_judged_only_by_the_row_of_its_own_path() {
        use crate::model::list::List;
        let id = std::num::NonZeroU64::new;
        let rows = [("a", id(7)), ("fat", None)];
        let rows = rows.map(|(name, identity)| (std::ffi::OsString::from(name), identity));
        let list = List::in_a_test(rows.to_vec());
        let folder = crate::model::folder::Folder::new(None, Vec::new(), Vec::new());
        let (a, fat) = (
            || list.listed_identity(&folder, 0),
            || list.listed_identity(&folder, 1),
        );
        let old = super::ListIsOld::default();
        // The row of its own path judges it: the FAT card's none takes the identity read away.
        let read = super::IdentityRead::in_a_test("fat".into(), id(7));
        assert_eq!(
            (super::ListedFile::read_for_an_edit(read, fat(), &old)).map(|edit| edit.identity()),
            Some(None)
        );
        let read = super::IdentityRead::in_a_test("a".into(), id(7));
        let edit = super::ListedFile::read_for_an_edit(read, fat(), &old);
        assert!(edit.is_none(), "judged by another file's row");
        let cannot_tell = super::IdentityRead {
            path: "a".into(),
            found: super::FoundAtRead::CannotTell,
        };
        let edit = super::ListedFile::read_for_an_edit(cannot_tell, fat(), &old);
        assert!(
            edit.is_none(),
            "a look that could not tell, judged by another row"
        );
        let listed = super::ListedFile::new(a(), &old);
        assert_eq!(listed.identity(), id(7));
        assert!(
            listed.settled_on(fat()).is_none(),
            "settled on another file's row"
        );
    }

    /// A folder picked before a wait on a file system that may give its inode to another folder
    /// (FAT, exFAT, FUSE) is told apart by its device and time, not by that inode. Before, a
    /// folder made since under the picked one's name could pass with the freed inode. Where the
    /// file system keeps a folder's inode, the inode tells it, also when files came into it.
    #[test]
    fn a_folder_without_a_lasting_inode_is_told_by_its_time() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-folder-time-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let picked = super::fingerprint(&dir).unwrap();
        assert_eq!(super::folder_time(picked, true), None);
        assert_eq!(super::folder_time(picked, false), Some(picked.2));
        super::is_still_the_folder(&dir, picked, false, &Default::default()).unwrap();
        // Another folder in its place, as a folder that files came into, has another time.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.join("new.jpg"), "x").unwrap();
        assert!(super::is_still_the_folder(&dir, picked, false, &Default::default()).is_err());
        super::is_still_the_folder(&dir, picked, true, &Default::default()).unwrap();
        let fingerprints = super::PickedFingerprints {
            taken: [(dir.clone(), (super::Picked::Folder(picked), None))].into(),
            list_is_old: Default::default(),
            kept_beside: Default::default(),
        };
        if super::disk_facts(&dir).inodes_last() {
            fingerprints.still_the_one_picked(&dir).unwrap();
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The kind of what was picked comes from the look: a folder picked as any file is told as a
    /// folder, so files put into it since do not refuse it, and a name whose kind changed between
    /// the pick and the act is refused either way.
    #[test]
    fn the_look_tells_whether_a_folder_or_a_file_was_picked() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-picked-kind-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("folder")).unwrap();
        std::fs::write(dir.join("file"), "x").unwrap();
        let (folder, file) = (dir.join("folder"), dir.join("file"));
        let picked = |paths: &[&std::path::PathBuf]| {
            let mut picked =
                super::PickedFiles::new(paths.iter().map(|p| p.to_path_buf()).collect());
            picked.wait_until_taken();
            picked.wait_for_fingerprints().1
        };
        let both = picked(&[&folder, &file]);
        // The file put in later gives the folder a time the clock's resolution tells apart.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(folder.join("new.jpg"), "x").unwrap();
        both.still_the_one_picked(&folder).unwrap();
        both.still_the_one_picked(&file).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        std::fs::write(&folder, "x").unwrap();
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(both.still_the_one_picked(&folder).is_err());
        assert!(both.still_the_one_picked(&file).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A folder picked on a FUSE or MTP mount that gives every file the time 0 is told by its
    /// inode, as nothing else tells it. Before, the time 0 was taken for the mark of a folder
    /// told by its inode, and the inode kept was 0, so any folder at the name passed unlooked.
    #[test]
    fn a_folder_without_a_known_time_is_told_by_its_inode() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-folder-no-time-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (picked_dir, other) = (dir.join("picked"), dir.join("other"));
        std::fs::create_dir_all(&picked_dir).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        for folder in [&picked_dir, &other] {
            let opened = std::fs::File::open(folder).unwrap();
            opened.set_modified(std::time::UNIX_EPOCH).unwrap();
        }
        let picked = super::fingerprint(&picked_dir).unwrap();
        assert_eq!(picked.2, super::TIME_NOT_KNOWN);
        super::is_still_the_folder(&picked_dir, picked, false, &Default::default()).unwrap();
        // Another folder, with the same time 0, takes the picked one's name.
        std::fs::rename(&picked_dir, dir.join("gone")).unwrap();
        std::fs::rename(&other, &picked_dir).unwrap();
        assert!(
            super::is_still_the_folder(&picked_dir, picked, false, &Default::default()).is_err()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A path through an opened folder (`path_through`) is asked about and shown by the folder's
    /// own name. Before, the mount table found it on /proc, so a trash at the top of an NFS or
    /// SMB mount was taken for a local one, and ENOENT there for nothing done. A sidecar whose
    /// rename was sent again then went back into the trash without its photo. The text of an
    /// unlink that may have been done named /proc/self/fd/N, which the user cannot open, and the
    /// text of a rename the file system refuses called it "proc".
    #[test]
    fn a_path_through_an_opened_folder_is_asked_and_shown_by_its_name() {
        let dir = std::env::temp_dir().join(format!("glimt-test-through-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let opened = super::open_folder_not_through_link(&dir).unwrap();
        let through = super::path_through(&opened);
        let shown = |p: &std::path::Path| super::shown_path(p);
        assert_eq!(shown(&through.join("a.jpg")), shown(&dir.join("a.jpg")));
        assert_eq!(
            super::file_system_type(&through.join("a.jpg")),
            super::file_system_type(&dir.join("a.jpg"))
        );
        assert_eq!(
            super::is_mounted_whole(&through),
            super::is_mounted_whole(&dir)
        );
        // The folder on an NFS mount, with /proc as every system has it.
        let mounts = b"1 0 0:40 / / rw - nfs4 nas:/ rw\n2 1 0:5 / /proc rw - proc proc rw\n";
        let kind = super::file_system_type_in(mounts, &through.join("a.jpg"), |_| None);
        assert_eq!(kind.as_deref(), Some("nfs4"));
        let enoent = std::io::Error::from_raw_os_error(libc::ENOENT);
        assert!(super::may_have_been_done_on(&enoent, || kind));
        // The unlink of the old name fails with an error that may hide one done.
        std::fs::write(dir.join("a.jpg"), "a").unwrap();
        // The share is over the folder as opened, whose names the rename takes.
        let share = crate::support::test_support::SimulatedShare::over(&through);
        share.cannot_rename_in_one_step();
        share.unlink_fails(&through.join("a.jpg"), libc::EBADE);
        let renamed = super::rename_never_over(
            super::Checked::in_a_test(&through.join("a.jpg")),
            &dir.join("b.jpg"),
        );
        drop(share);
        let told = renamed.failed_in_a_test().to_string();
        assert!(told.contains(shown(&dir.join("a.jpg")).as_str()), "{told}");
        assert!(!told.contains("/proc/self/fd"), "{told}");
        let refused = std::io::Error::from_raw_os_error(libc::EXDEV);
        let told = super::explain_rename_error(refused, &through.join("b.jpg")).to_string();
        let kind = super::file_system_type(&dir).unwrap();
        assert!(told.contains(&format!("({kind})")), "{told}");
        drop(opened);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A step that answers ENOENT on a network or cloud mount may have been done, as NFS and SMB
    /// send a step again when its answer is lost, and a rename done the first time answers
    /// ENOENT the second. Before, it counted as nothing done, so Rename Many left a file under
    /// its hidden name and the trash by hand dropped its .trashinfo. On a local disk ENOENT
    /// still says that nothing was done.
    #[test]
    fn enoent_on_a_network_mount_may_have_been_done() {
        let enoent = std::io::Error::from_raw_os_error(libc::ENOENT);
        let on =
            |kind: Option<&str>| super::may_have_been_done_on(&enoent, || kind.map(Into::into));
        assert!(on(Some("nfs4")) && on(Some("cifs")) && on(Some("fuse.sshfs")));
        assert!(on(None));
        assert!(!on(Some("ext4")) && !on(Some("vfat")));
        let refused = std::io::Error::from_raw_os_error(libc::ENAMETOOLONG);
        assert!(!super::may_have_been_done_on(&refused, || Some(
            "nfs4".into()
        )));
    }

    /// The error of a step passed on as an `std::io::Error` shows no number and no kind of a
    /// lost answer, so that no caller outside file_io judges it by them, and `may_have_been_done`
    /// still judges it by the error inside. A name taken keeps its kind, for which a caller
    /// tries another name. Before, a step gave its `std::io::Error` itself, and callers judged
    /// a lost answer by its kind or number in forms that no search of the source found all of.
    #[test]
    fn a_step_error_passed_on_shows_no_lost_answer() {
        use super::StepError;
        let at = std::path::Path::new("/a.jpg");
        for number in [
            libc::EIO,
            libc::ETIMEDOUT,
            libc::ENOENT,
            libc::EINTR,
            libc::ENOMEM,
        ] {
            let step = StepError::new(std::io::Error::from_raw_os_error(number), at, at);
            let may_have_been_done = step.may_have_been_done();
            let passed_on = std::io::Error::from(step);
            assert_eq!(passed_on.raw_os_error(), None);
            assert_eq!(passed_on.kind(), std::io::ErrorKind::Other);
            assert_eq!(
                super::may_have_been_done(&passed_on, at),
                may_have_been_done
            );
        }
        let lost = StepError::new(std::io::Error::from_raw_os_error(libc::EIO), at, at);
        assert!(super::may_have_been_done(&lost.into(), at));
        let taken = StepError::new(std::io::Error::from_raw_os_error(libc::EEXIST), at, at);
        let taken = std::io::Error::from(taken);
        assert_eq!(taken.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(taken.raw_os_error(), None);
    }

    /// A copy that is not taken back because its original is not there is no step that found
    /// nothing, as the copy is still at its name. Before, the refusal was a NotFound of its
    /// own, which `found_nothing` read as nothing at the copy's name. Its reason is told as the
    /// other steps tell a file gone meanwhile, in the user's language. Before, it was the
    /// standard library's untranslated "entity not found".
    #[test]
    fn a_copy_kept_for_want_of_its_original_did_not_find_nothing() {
        let dir = std::env::temp_dir().join(format!("glimt-test-copy-kept-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (from, to) = (dir.join("a.jpg"), dir.join("b.jpg"));
        std::fs::write(&to, "copy").unwrap();
        let kept =
            super::put_file_back(&from, super::Checked::in_a_test(&to), super::Transfer::Copy)
                .failed_in_a_test();
        assert!(!kept.found_nothing());
        let told = std::io::Error::from(kept).to_string();
        assert_eq!(told, super::gone_meanwhile().to_string());
        assert!(super::is_surely_there(&to));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Where neither RENAME_NOREPLACE nor links can be made (rclone, s3fs, MTP), the rename after
    /// looking takes a name for free only when the look said NotFound. A link that points
    /// nowhere, which `exists` took for no file, and a name whose look failed are not renamed
    /// over.
    #[test]
    fn the_last_way_to_rename_goes_over_no_name_it_could_not_see() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-look-first-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, link, unseen) = (dir.join("a.jpg"), dir.join("link.jpg"), dir.join("c.jpg"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&unseen, "c").unwrap();
        std::os::unix::fs::symlink(dir.join("nowhere"), &link).unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.fails(&unseen, libc::EIO);
        share.cannot_rename_in_one_step();
        share.cannot_link();
        let over_link = super::rename_never_over(super::Checked::in_a_test(&a), &link);
        let over_unseen = super::rename_never_over(super::Checked::in_a_test(&a), &unseen);
        drop(share);
        let text = |p: &std::path::Path| std::fs::read_to_string(p).unwrap();
        assert!(over_link.failed_in_a_test().is_name_taken());
        assert!(over_unseen.failed_in_a_test().is_name_taken());
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(text(&unseen), "c");
        assert_eq!(text(&a), "a");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A link that fails for a moment on a file system with links is the rename's error, not a
    /// reason to rename over whatever is at the new name: the way comes from the probe (#326).
    #[test]
    fn a_link_that_fails_on_a_disk_with_links_renames_nothing() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-link-fails-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.jpg"), dir.join("b.jpg"));
        std::fs::write(&a, "a").unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.cannot_rename_in_one_step();
        share.link_fails(&a, libc::EPERM);
        let renamed = super::rename_never_over(super::Checked::in_a_test(&a), &b);
        drop(share);
        assert!(renamed.has_failed_in_a_test());
        assert!(super::is_surely_there(&a) && super::is_surely_gone(&b));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Each way to rename comes from what the probe found.
    #[test]
    fn the_way_to_rename_comes_from_the_probe() {
        use super::{Case, ProbedWay, RenameFacts, Way};
        let facts = |way, case| Some(RenameFacts { way, case });
        let (no_replace, links, neither) =
            (ProbedWay::NoReplace, ProbedWay::Links, ProbedWay::Neither);
        let ways = [
            (facts(no_replace, Case::Kept), false, Way::NoReplace),
            (facts(no_replace, Case::Folds), true, Way::NoReplace),
            (facts(links, Case::Kept), false, Way::LinkUnlink),
            (facts(links, Case::Folds), false, Way::LinkUnlink),
            (facts(links, Case::Kept), true, Way::PlainRename),
            (facts(neither, Case::Folds), false, Way::PlainRename),
            (None, false, Way::Untold),
        ];
        for (facts, is_folder, way) in ways {
            assert_eq!(Way::chosen(facts, is_folder), way, "{facts:?} {is_folder}");
        }
    }

    /// A probe is kept by its mount, so another mount on the same device number probes again;
    /// a failed probe is made again only after a minute; only a mount's first probe sweeps.
    /// Risk: a mount after an unmount took the facts of the one before, and every rename on a
    /// full disk listed its whole folder.
    #[test]
    fn a_probe_is_kept_by_its_mount_and_a_failed_one_waits_a_minute() {
        use super::{Case, MountKey, ProbedWay, RenameFacts, known_or_probed};
        let probed = std::sync::Mutex::new(Vec::new());
        let facts = |way| RenameFacts {
            way,
            case: Case::Kept,
        };
        let (rclone, sshfs) = (
            MountKey {
                dev: 50,
                mount: Some(1),
            },
            MountKey {
                dev: 50,
                mount: Some(2),
            },
        );
        let t0 = std::time::Instant::now();
        let probes = std::cell::RefCell::new(Vec::new());
        let at = |mount, secs, found: std::io::Result<RenameFacts>| {
            let now = t0 + std::time::Duration::from_secs(secs);
            known_or_probed(&probed, mount, now, |sweep| {
                probes.borrow_mut().push((mount, sweep));
                found.map(|facts| (facts, super::ProbeRests::OnSureAnswers))
            })
        };
        let neither = facts(ProbedWay::Neither);
        assert_eq!(at(rclone, 0, Ok(neither)), Some(neither));
        assert_eq!(
            at(rclone, 1, Err(std::io::ErrorKind::Other.into())),
            Some(neither)
        );
        let full = || Err(std::io::Error::from_raw_os_error(libc::ENOSPC));
        assert_eq!(at(sshfs, 2, full()), None);
        assert_eq!(at(sshfs, 30, full()), None);
        let links = facts(ProbedWay::Links);
        assert_eq!(at(sshfs, 63, Ok(links)), Some(links));
        assert_eq!(at(sshfs, 64, full()), Some(links));
        assert_eq!(
            *probes.borrow(),
            [(rclone, true), (sshfs, true), (sshfs, false)]
        );
    }

    /// Facts of a probe that rest on an EIO are used for that rename, and kept only once a
    /// second probe finds them again; a second that finds others is not kept either.
    /// Risk: one EIO at the probe's moment (an sshfs reconnect) fixed plain renames for the run.
    #[test]
    fn facts_that_rest_on_an_eio_are_kept_only_once_found_again() {
        use super::{Case, MountKey, ProbeRests, ProbedWay, RenameFacts, known_or_probed};
        let probed = std::sync::Mutex::new(Vec::new());
        let mount = MountKey {
            dev: 51,
            mount: Some(3),
        };
        let (neither, links) = (
            RenameFacts {
                way: ProbedWay::Neither,
                case: Case::Kept,
            },
            RenameFacts {
                way: ProbedWay::Links,
                case: Case::Kept,
            },
        );
        let probes = std::cell::Cell::new(0);
        let at = |found: RenameFacts, rests| {
            known_or_probed(&probed, mount, std::time::Instant::now(), |_| {
                probes.set(probes.get() + 1);
                Ok((found, rests))
            })
        };
        // Each row: what the probe would find, and the facts used and the probes made since.
        let rows = [
            (neither, ProbeRests::OnAnEio, neither, 1),
            (links, ProbeRests::OnAnEio, links, 2),
            (links, ProbeRests::OnAnEio, links, 3),
            (neither, ProbeRests::OnSureAnswers, links, 3),
        ];
        for (row, (found, rests, used, made)) in rows.into_iter().enumerate() {
            assert_eq!(at(found, rests), Some(used), "row {row}");
            assert_eq!(probes.get(), made, "row {row}");
        }
    }

    /// Two spellings of one name in a folder that folds case on a mount that the probe found
    /// keeping it, as an ext4 folder marked +F, are no second name of the file, and two that
    /// the listing holds both of are. Risk: the probe's "keeps case" made one entry its own
    /// second name, and its removal took the file out of its folder.
    #[test]
    fn two_spellings_are_two_names_only_when_the_listing_holds_both() {
        let dir = std::env::temp_dir().join(format!("glimt-test-casefold-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let folded = dir.join("folded");
        std::fs::create_dir_all(&folded).unwrap();
        let (kept, second) = (folded.join("a.jpg"), folded.join("A.jpg"));
        std::fs::write(&kept, "a").unwrap();
        // Another name elsewhere, so that the file has two links.
        std::fs::hard_link(&kept, dir.join("other.jpg")).unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.folds_case_of(&second);
        let same = super::same_file_by_opening(&kept, &second).is_some();
        share.take_rules_not_reached();
        drop(share);
        assert!(!same, "one entry was taken for a second name of its file");
        // Two spellings that a folder keeping case lists both of are two names of one file.
        std::fs::hard_link(&kept, &second).unwrap();
        assert!(super::same_file_by_opening(&kept, &second).is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The probe finds what a local disk can do, and leaves none of its names. A name an
    /// earlier probe left more than a minute ago goes; this Glimt's own, a young one, a folder
    /// with what is in it, also an old one, and a name of another pattern stay.
    #[test]
    fn the_probe_finds_what_the_disk_can_do_and_removes_only_old_probes() {
        let dir = std::env::temp_dir().join(format!("glimt-test-probe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(120);
        let made = |name: &str, time: std::time::SystemTime| {
            let path = dir.join(name);
            std::fs::File::create(&path)
                .unwrap()
                .set_modified(time)
                .unwrap();
            path
        };
        let left = made(".glimt-probe-123-0a1b2c3d-0-a", old);
        let young = made(
            ".glimt-probe-123-0a1b2c3d-1-b",
            std::time::SystemTime::now(),
        );
        let other = made(".glimt-probe-123-x-0-d", old);
        let folder = dir.join(".glimt-probe-123-0a1b2c3d-2-c");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("photo.jpg"), "p").unwrap();
        std::fs::File::open(&folder)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let own = made(&format!(".glimt-probe-{}-99-a", super::instance_tag()), old);
        assert!(super::mount_id(&dir).is_some());
        let (facts, rests) = super::probe_renames(&dir, true).unwrap();
        assert_eq!(rests, super::ProbeRests::OnSureAnswers);
        assert_eq!(facts.way, super::ProbedWay::NoReplace);
        assert_eq!(facts.case, super::Case::Kept);
        assert!(super::is_surely_gone(&left));
        assert!(
            [&young, &other, &folder, &own]
                .iter()
                .all(|p| super::is_surely_there(p))
        );
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 4);
        // A folder swapped in at a probe's name after the sweep's look is still refused.
        let removed = super::remove_own_path(&folder, super::OwnName::File);
        assert_eq!(removed.unwrap_err().raw_os_error(), Some(libc::EISDIR));
        assert!(super::is_surely_there(&folder.join("photo.jpg")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The probe's look at its name in capitals tells a file system that ignores case also by
    /// EIO, as rclone with --vfs-case-insensitive answers. Risk: the probe failed there every
    /// minute, and a case-only rename was refused as a name taken.
    #[test]
    fn a_look_in_capitals_that_answers_eio_is_a_disk_that_ignores_case() {
        use super::{Case, case_by_a_look_in_capitals as case};
        let error = std::io::Error::from_raw_os_error;
        let there = std::fs::symlink_metadata(std::env::temp_dir());
        assert_eq!(case(there).unwrap(), Case::Folds);
        assert_eq!(case(Err(error(libc::ENOENT))).unwrap(), Case::Kept);
        assert_eq!(case(Err(error(libc::EIO))).unwrap(), Case::Folds);
        assert!(case(Err(error(libc::EACCES))).is_err());
    }

    /// On rclone with --vfs-case-insensitive, a look at Café.jpg spelt in NFC finds Café.jpg
    /// spelt with a combining accent (NFD), which the listing holds, as rclone folds Unicode
    /// normalization too. Here a stale name stands for that look.
    /// Risk: the plain rename takes the name for free, as no listed name folds with it by Rust's
    /// lowercase, and on a remote that takes both spellings for one name replaces the photo.
    #[test]
    fn a_plain_rename_onto_a_name_a_look_finds_beside_its_nfd_spelling_is_refused() {
        let dir = std::env::temp_dir().join(format!("glimt-test-nfd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (nfd, nfc, b) = (
            dir.join("Cafe\u{301}.jpg"),
            dir.join("Caf\u{e9}.jpg"),
            dir.join("b.jpg"),
        );
        std::fs::write(&nfd, "nfd").unwrap();
        std::fs::write(&b, "b").unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.folds_case();
        share.cannot_rename_in_one_step();
        share.cannot_link();
        share.keeps_a_stale_name(&nfc);
        let renamed = super::rename_never_over(super::Checked::in_a_test(&b), &nfc);
        drop(share);
        let e = renamed.failed_in_a_test().into_io_error();
        assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists, "{e}");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "b");
        assert_eq!(std::fs::read_to_string(&nfd).unwrap(), "nfd");
        assert!(super::is_surely_gone(&nfc));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A folder that lists a name that is not ASCII, such as Ærø.jpg, still lets the plain
    /// rename take a name that a look finds there for a moment after its entry went (rclone
    /// with --vfs-case-insensitive), and one whose characters fold to the name's, such as the
    /// Kelvin sign for k, is still taken for the name.
    /// Risk: every case-only rename on rclone was refused in a folder that held one non-ASCII
    /// name (#384), or a rename went over the entry that rclone takes for the same name.
    #[test]
    fn a_listed_name_that_is_not_ascii_holds_only_a_name_it_folds_to() {
        let dir = std::env::temp_dir().join(format!("glimt-test-not-ascii-{}", std::process::id()));
        let renamed = |listed: &str, new: &str| {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(listed), "other").unwrap();
            let (b, new) = (dir.join("b.jpg"), dir.join(new));
            std::fs::write(&b, "b").unwrap();
            let share = crate::support::test_support::SimulatedShare::over(&dir);
            share.folds_case();
            share.cannot_rename_in_one_step();
            share.cannot_link();
            share.keeps_a_stale_name(&new);
            let renamed = super::rename_never_over(super::Checked::in_a_test(&b), &new);
            share.take_rules_not_reached();
            drop(share);
            matches!(renamed.outcome(), super::StepOutcome::Done(_))
        };
        assert!(
            renamed("\u{c6}r\u{f8}.jpg", "c.jpg"),
            "refused beside \u{c6}r\u{f8}.jpg"
        );
        assert!(
            !renamed("\u{212A}.jpg", "k.jpg"),
            "renamed onto the Kelvin sign's k"
        );
        assert!(
            !renamed("cla\u{17F}.jpg", "CLAS.jpg"),
            "renamed onto the long s"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Risk: on rclone, which uploads a file never written to only after its close has returned,
    /// the probe's file is uploaded after its removal and stays in the user's folder.
    #[test]
    fn a_probe_leaves_nothing_where_an_empty_file_is_uploaded_late() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-probe-late-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.uploads_unwritten_files_late();
        let probed = super::probe_renames(&dir, false);
        drop(share);
        assert!(probed.is_ok(), "{probed:?}");
        let left: Vec<_> = (std::fs::read_dir(&dir).unwrap())
            .map(|e| e.unwrap().file_name())
            .collect();
        assert!(left.is_empty(), "{left:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A link that the file system lacks makes the probe find no links, and any other failed
    /// link is a failed probe. Risk: a link that failed for want of room, or a moment without
    /// an answer, fixed plain renames on sshfs or NFS for the whole run.
    #[test]
    fn only_a_link_the_disk_lacks_is_no_links() {
        let dir = std::env::temp_dir().join(format!("glimt-test-no-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (made, gone) = (dir.join("made"), dir.join("gone"));
        std::fs::write(&made, "").unwrap();
        let error = std::io::Error::from_raw_os_error;
        for e in [libc::EPERM, libc::ENOSYS, libc::ENOTSUP] {
            assert!(super::has_no_links(&error(e), &gone), "{e}");
        }
        assert!(super::has_no_links(&error(libc::EIO), &made));
        assert!(!super::has_no_links(&error(libc::EIO), &gone));
        let failed = [
            libc::ENOSPC,
            libc::EDQUOT,
            libc::EROFS,
            libc::EACCES,
            libc::ENOENT,
            libc::EINTR,
            libc::ETIMEDOUT,
            libc::EEXIST,
        ];
        for e in failed {
            assert!(!super::has_no_links(&error(e), &made), "{e}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// On a disk that ignores case, a.jpg renamed to A.jpg in one rename, by rename_never_over
    /// or by Rename Many's step, is refused as a name taken and loses nothing, also when the
    /// photo has another link elsewhere (a hard-link backup); Rename goes through a hidden name
    /// instead. The simulated share's look and opening find a.jpg at A.jpg, and its folder lists
    /// a.jpg alone. Risk: before, both found "a second name" and unlinked the photo's only name
    /// in its folder.
    #[test]
    fn a_case_change_in_one_rename_is_refused_and_loses_nothing() {
        let dir = std::env::temp_dir().join(format!("glimt-test-folds-2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("backup")).unwrap();
        let (a, capitals) = (dir.join("a.jpg"), dir.join("A.jpg"));
        std::fs::write(&a, "a").unwrap();
        std::fs::hard_link(&a, dir.join("backup/a.jpg")).unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.cannot_rename_in_one_step();
        share.folds_case();
        // The link onto A.jpg finds the name taken, by a.jpg itself.
        share.link_fails(&a, libc::EEXIST);
        let renamed = super::rename_never_over(super::Checked::in_a_test(&a), &capitals);
        let step = crate::files::journal::rename_step(super::Checked::in_a_test(&a), &capitals);
        drop(share);
        assert!(renamed.failed_in_a_test().is_name_taken());
        assert!(step.failed_in_a_test().is_name_taken());
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "a");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A file of one link has no second name, so no name of it is removed as one: on a disk
    /// that ignores case, its name spelt two ways opens as one file, and here the same name
    /// twice stands for that. A second link is a second name.
    #[test]
    fn a_file_of_one_link_has_no_second_name() {
        let dir = std::env::temp_dir().join(format!("glimt-test-one-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.jpg"), dir.join("b.jpg"));
        std::fs::write(&a, "a").unwrap();
        assert!(super::same_file_by_opening(&a, &a).is_none());
        std::fs::hard_link(&a, &b).unwrap();
        assert!(super::same_file_by_opening(&a, &b).is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A move to another disk unlinks the old name only once a look at the new one, after the
    /// copy's writer is closed, finds a file of the size written. A look that fails there, as on
    /// a mount whose upload at the close failed, keeps both names, and the failure may have been
    /// done, as after a failed sync. A name gone is no whole copy either, and a copy that its name
    /// holds cut short is taken away. A file of another size that another program renamed onto
    /// the copy's name is kept. Before, the close's answer was dropped and the new name was not
    /// looked at, so the old name was unlinked, and then any file of another size there was
    /// taken for the copy cut short and removed.
    /// Risk: a photo moved onto rclone or a phone is lost when its upload fails at the close, or
    /// another program's file at its name is removed.
    #[test]
    fn a_copy_is_counted_on_only_once_its_name_holds_it_whole() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-copy-whole-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (c, d) = (dir.join("c"), dir.join("d"));
        std::fs::write(&c, "c").unwrap();
        let text = |p: &std::path::Path| std::fs::read_to_string(p).unwrap();
        // The copy's name is looked at after the part took it.
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.fails_after_step(&c, &[&d], libc::EIO);
        share.moves_cross_devices();
        let moved = super::move_never_over(super::Checked::in_a_test(&c), &d);
        assert_eq!((text(&c), text(&d)), ("c".into(), "c".into()));
        let moved = moved.failed_in_a_test();
        assert!(moved.may_have_been_done());
        let told = std::io::Error::from(moved).to_string();
        assert!(told.contains("the copy may be left at"), "{told}");
        drop(share);
        // Copies of `c` as a move makes them, each at a name of its own.
        let copied = |to: &std::path::Path| {
            let out = super::create_copy_at(to).unwrap();
            super::copy_into(&c, out, super::Transfer::Move, &|| false).unwrap()
        };
        let (e, f, g, h) = (dir.join("e"), dir.join("f"), dir.join("g"), dir.join("h"));
        assert!(copied(&e).whole_at(&e).is_ok());
        let short = copied(&f);
        std::fs::File::options()
            .write(true)
            .open(&f)
            .unwrap()
            .set_len(0)
            .unwrap();
        assert!(short.whole_at(&f).is_err());
        assert!(super::is_surely_gone(&f));
        let gone = copied(&g);
        std::fs::remove_file(&g).unwrap();
        assert!(gone.whole_at(&g).is_err());
        // Another program renames a file of its own onto the copy's name.
        let replaced = copied(&h);
        std::fs::write(&e, "another").unwrap();
        std::fs::rename(&e, &h).unwrap();
        assert!(replaced.whole_at(&h).is_err());
        assert_eq!(text(&h), "another");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A file cut short at a copy's name is taken for the copy only with its inode and its
    /// birth time, as another program's file may get the inode freed a moment before, and one
    /// whose birth time cannot be read is left and told.
    #[test]
    fn a_file_with_the_copys_inode_is_the_copy_only_with_its_birth_time() {
        let t = |s| Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(s));
        let ours = Some((1, 7));
        assert_eq!(
            super::is_the_file_written((ours, t(5)), (ours, t(5))),
            Some(true)
        );
        assert_eq!(
            super::is_the_file_written((ours, t(5)), (ours, t(6))),
            Some(false)
        );
        assert_eq!(super::is_the_file_written((ours, t(5)), (ours, None)), None);
        assert_eq!(
            super::is_the_file_written((ours, t(5)), (Some((1, 8)), t(5))),
            Some(false)
        );
        assert_eq!(
            super::is_the_file_written((None, t(5)), (None, t(5))),
            Some(false)
        );
    }

    /// A new file and a file replaced are on disk with their names when the call returns: the
    /// folder that holds each is synced. A copy is not, as nothing counts on its name. A move to
    /// another disk syncs the copy's folder before it unlinks the source, which a test cannot
    /// reach on one file system. A rename that later steps count on is synced with the folder
    /// of its new name, and a name without a folder with the current folder.
    #[test]
    fn names_given_are_synced_with_their_folder() {
        let dir = std::env::temp_dir().join(format!("glimt-test-synced-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("to")).unwrap();
        let synced = |work: &dyn Fn()| {
            super::FOLDERS_SYNCED.take();
            work();
            super::FOLDERS_SYNCED.take()
        };
        let made = synced(&|| super::create_file(&dir.join("a.jpg"), "a").unwrap());
        assert_eq!(made, [dir.as_path()]);
        let copied = synced(&|| {
            super::copy_never_over(&dir.join("a.jpg"), &dir.join("to/a.jpg")).done_in_a_test();
        });
        assert!(copied.is_empty());
        let replaced = synced(&|| super::replace_name(&dir.join("a.jpg"), "b").unwrap());
        assert_eq!(replaced, [dir.as_path()]);
        let moved = synced(&|| {
            let (a, b) = (dir.join("a.jpg"), dir.join("to/b.jpg"));
            let renamed =
                super::move_never_over(super::Checked::in_a_test(&a), &b).done_in_a_test();
            renamed.sync_folder_of(&b).unwrap();
        });
        assert_eq!(moved, [dir.join("to")]);
        let in_no_folder =
            synced(&|| super::sync_folder_of(std::path::Path::new("a.jpg")).unwrap());
        assert_eq!(in_no_folder, [std::path::Path::new(".")]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A folder sync that the disk says failed (EIO, a full disk) is an error to tell, and one
    /// that the file system cannot do at all, as some shares answer, is passed over, as nothing
    /// more can be done there.
    #[test]
    fn a_failed_folder_sync_is_told_and_one_not_possible_is_passed_over() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-sync-failed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (errno, is_told) in [
            (libc::EIO, true),
            (libc::ENOSPC, true),
            (libc::EINVAL, false),
        ] {
            let share = crate::support::test_support::SimulatedShare::over(&dir);
            share.sync_fails(&dir, errno);
            let synced = super::sync_folder(&dir);
            drop(share);
            assert_eq!(synced.is_err(), is_told, "{errno}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A file system without a rename in one step that never replaces a file answers EINVAL,
    /// ENOSYS or EOPNOTSUPP, which the probe takes for no such rename. A folder renamed into
    /// itself answers EINVAL on any file system, so the probe renames onto a free name.
    #[test]
    fn a_rename_the_file_system_cannot_do_in_one_step_is_unsupported() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-no-one-step-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let e = super::rename_noreplace(&dir, &dir.join("inside")).unwrap_err();
        assert!(super::is_no_one_step(&e), "{e}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The look before a move to another disk unlinks its source tells a source gone meanwhile
    /// in words of its own, and passes a failed look on as it is, so that a share that dropped
    /// for a moment is not told as a file that went.
    #[test]
    fn a_source_gone_meanwhile_is_told_apart_from_a_failed_look() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-source-gone-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.png");
        std::fs::write(&a, "a").unwrap();
        let at_open = super::fingerprint(&a).unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.fails(&a, libc::EIO);
        let failed = super::is_still_the_file_copied(&a, at_open).unwrap_err();
        drop(share);
        assert_eq!(failed.raw_os_error(), Some(libc::EIO), "{failed}");
        std::fs::remove_file(&a).unwrap();
        let gone = super::is_still_the_file_copied(&a, at_open).unwrap_err();
        assert_eq!(gone.to_string(), super::gone_meanwhile().to_string());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A file replaced by name and a file copied keep the user's extended attributes, where KDE
    /// keeps its tags and ratings. Before, both lost them, as the new file was made empty.
    #[test]
    fn a_replaced_or_copied_file_keeps_its_extended_attributes() {
        use crate::support::test_support::{attribute, set_attribute};
        let dir = std::env::temp_dir().join(format!("glimt-test-xattr-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("to")).unwrap();
        let a = dir.join("a.jpg");
        std::fs::write(&a, "a").unwrap();
        if set_attribute(&a, "user.xdg.tags", b"holiday") {
            super::replace_name(&a, "b").unwrap();
            assert_eq!(
                attribute(&a, "user.xdg.tags").as_deref(),
                Some(&b"holiday"[..])
            );
            super::copy_never_over(&a, &dir.join("to/a.jpg")).done_in_a_test();
            let copied = attribute(&dir.join("to/a.jpg"), "user.xdg.tags");
            assert_eq!(copied.as_deref(), Some(&b"holiday"[..]));
        } else {
            eprintln!("no extended attributes on this file system: not tested");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A file's ACL stays with it when the file is replaced or moved to another disk, as `mv`
    /// keeps it, but a copy does not take it, as `cp` without `-p` does not. A grant to another
    /// user on the source would else reach the user's own copy, in place of the target folder's
    /// default. The move to another disk needs /dev/shm on another file system than the
    /// temporary folder, as in Docker and on GitHub's runners, and is passed over elsewhere.
    #[test]
    fn a_copy_leaves_the_acl_that_a_move_keeps() {
        use crate::support::test_support::{attribute, set_attribute};
        use std::os::unix::fs::MetadataExt;
        const ACL: &str = "system.posix_acl_access";
        let pid = std::process::id();
        let dir = std::env::temp_dir().join(format!("glimt-test-acl-{pid}"));
        std::fs::create_dir_all(dir.join("to")).unwrap();
        let a = dir.join("a.jpg");
        std::fs::write(&a, "a").unwrap();
        // Version 2, then each entry as tag, permissions and ID: the owner rw, user 4321 r, the
        // group r, the mask r and others nothing.
        let mut acl = 2u32.to_le_bytes().to_vec();
        for (tag, perm, id) in [(1u16, 6u16, u32::MAX), (2, 4, 4321), (4, 4, u32::MAX)] {
            acl.extend(
                [
                    &tag.to_le_bytes()[..],
                    &perm.to_le_bytes(),
                    &id.to_le_bytes(),
                ]
                .concat(),
            );
        }
        for (tag, perm) in [(0x10u16, 4u16), (0x20, 0)] {
            let entry = [
                &tag.to_le_bytes()[..],
                &perm.to_le_bytes(),
                &u32::MAX.to_le_bytes(),
            ];
            acl.extend(entry.concat());
        }
        if !set_attribute(&a, ACL, &acl) {
            eprintln!("no ACLs on this file system: not tested");
            std::fs::remove_dir_all(dir).unwrap();
            return;
        }
        super::replace_name(&a, "b").unwrap();
        assert!(attribute(&a, ACL).is_some(), "a replaced file lost its ACL");
        super::copy_never_over(&a, &dir.join("to/a.jpg")).done_in_a_test();
        assert_eq!(attribute(&dir.join("to/a.jpg"), ACL), None);
        let shm = std::path::Path::new("/dev/shm");
        let dev = |p: &std::path::Path| std::fs::metadata(p).map(|m| m.dev()).ok();
        if dev(shm).is_some() && dev(shm) != dev(&dir) {
            let moved = shm.join(format!("glimt-test-acl-{pid}.jpg"));
            super::move_never_over(super::Checked::in_a_test(&a), &moved)
                .done_in_a_test()
                .in_a_test();
            let kept = attribute(&moved, ACL);
            std::fs::remove_file(&moved).unwrap();
            assert!(kept.is_some(), "a file moved to another disk lost its ACL");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Stop acts inside a large file: a copy stopped halfway leaves nothing at the destination,
    /// not even its hidden part, and the source as it was.
    #[test]
    fn a_copy_stops_inside_a_large_file() {
        let dir = std::env::temp_dir().join(format!("glimt-test-put-stop-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("to")).unwrap();
        let a = dir.join("a.mp4");
        std::fs::write(&a, vec![7u8; 1 << 20]).unwrap();
        let asked = std::cell::Cell::new(0);
        // Stopped after the first part.
        let is_stopped = || {
            asked.set(asked.get() + 1);
            asked.get() > 1
        };
        let picked = super::fingerprint(&a).unwrap();
        let stopped =
            super::copy_never_over_until_stopped(&a, &dir.join("to/a.mp4"), picked, &is_stopped);
        assert!(stopped.failed_in_a_test().is_interrupted());
        assert_eq!(asked.get(), 2, "not stopped inside the file");
        // A share's EINTR is no Stop, also when it comes as the user presses Stop (#304).
        let eintr = std::io::Error::from_raw_os_error(libc::EINTR);
        let share = super::StepError::new(eintr, &a, &dir.join("to/a.mp4"));
        assert!(!share.is_interrupted());
        // Nor is one that a wrapper of file_io gave a text of its own, with no number.
        let wrapped = std::io::Error::new(std::io::ErrorKind::Interrupted, "under both names");
        let wrapped = super::StepError::new(wrapped, &a, &dir.join("to/a.mp4"));
        assert!(!wrapped.is_interrupted());
        assert_eq!(std::fs::read_dir(dir.join("to")).unwrap().count(), 0);
        assert_eq!(std::fs::read(&a).unwrap().len(), 1 << 20);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A move to another disk whose source gets a new version while it is copied keeps that
    /// version, and says so. Before, the name was unlinked after the copy, and the new version,
    /// which a sync client had put there meanwhile, was gone.
    #[test]
    fn a_move_to_another_disk_keeps_a_source_changed_meanwhile() {
        let dir = std::env::temp_dir().join(format!("glimt-test-move-new-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("to")).unwrap();
        let (a, newer) = (dir.join("a.mp4"), dir.join("newer.mp4"));
        std::fs::write(&a, vec![1u8; 64 << 10]).unwrap();
        let asked = std::cell::Cell::new(0);
        // A new version is put at the name while the second part is copied.
        let is_stopped = || {
            asked.set(asked.get() + 1);
            if asked.get() == 2 {
                std::fs::write(&newer, "the new version").unwrap();
                std::fs::rename(&newer, &a).unwrap();
            }
            false
        };
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.moves_cross_devices();
        let moved = super::move_never_over_until_stopped(
            super::Checked::in_a_test(&a),
            &dir.join("to/a.mp4"),
            &is_stopped,
        );
        drop(share);
        let e = moved.failed_in_a_test().to_string();
        assert!(e.contains("under both names"), "{e}");
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "the new version");
        assert_eq!(std::fs::read(dir.join("to/a.mp4")).unwrap().len(), 64 << 10);
        // A source that stays as it was is moved.
        std::fs::remove_file(dir.join("to/a.mp4")).unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.moves_cross_devices();
        let moved = super::move_never_over(super::Checked::in_a_test(&a), &dir.join("to/a.mp4"));
        drop(share);
        moved.done_in_a_test().in_a_test();
        assert!(super::is_surely_gone(&a));
        // A new version put at the name right after the open, before anything is copied, is
        // kept too. Before, the name was looked at after the open, and that version passed
        // the look and was unlinked (#175).
        std::fs::remove_file(dir.join("to/a.mp4")).unwrap();
        std::fs::write(&a, vec![1u8; 64 << 10]).unwrap();
        let newer_at_a = (newer.clone(), a.clone());
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.after_open_to_copy(&a, move || {
            std::fs::write(&newer_at_a.0, "the new version").unwrap();
            std::fs::rename(&newer_at_a.0, &newer_at_a.1).unwrap();
        });
        share.moves_cross_devices();
        let moved = super::move_never_over(super::Checked::in_a_test(&a), &dir.join("to/a.mp4"));
        drop(share);
        let e = moved.failed_in_a_test().to_string();
        assert!(e.contains("under both names"), "{e}");
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "the new version");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A file written beside its name takes the name only once a look finds its temporary file,
    /// closed, whole. A look that fails there, as on a mount whose upload at the close failed,
    /// leaves the name as it was and removes the temporary file. Before, the temporary file was
    /// given its name without a look, whole or cut short.
    /// Risk: a sidecar cut short at its close on rclone or a phone takes its photo's name.
    #[test]
    fn a_file_written_beside_takes_its_name_only_whole() {
        use std::io::Write;
        let dir =
            std::env::temp_dir().join(format!("glimt-test-temp-whole-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (tmp, path) = (dir.join("tmp"), dir.join("a.jpg.xmp"));
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.fails(&tmp, libc::EIO);
        // A rename that does not look at the temporary file itself, as on such a mount.
        let written = super::write_beside(
            super::Readers::AsUsual,
            &tmp,
            &path,
            |f| f.write_all(b"x"),
            |tmp| std::fs::rename(tmp.path(), &path),
        );
        assert!(written.is_err());
        assert!(super::is_surely_gone(&path));
        drop(share);
        assert!(super::is_surely_gone(&tmp));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A file whose rename to its name may have been done, as on a share that lost the answer,
    /// keeps its temporary file, also when the step before the rename adds its own words to the
    /// error. On cifs the name may be gone and the temporary file the last copy. Before, it was
    /// removed after any failed rename.
    #[test]
    fn a_rename_that_may_have_been_done_keeps_the_temporary_file() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("glimt-test-keep-tmp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (path, tmp) = (dir.join("a.png"), dir.join(".a.png.tmp"));
        std::fs::write(&path, "old").unwrap();
        let lost = |_: super::Checked<'_>| -> std::io::Result<()> {
            super::taken_back(
                std::io::Error::from_raw_os_error(libc::EIO),
                true,
                (&tmp, &path),
                |_| Err(std::io::Error::other("the sidecar stays aside")),
            )
        };
        let written = super::write_beside(
            super::Readers::AsUsual,
            &tmp,
            &path,
            |f| std::io::Write::write_all(f, b"new"),
            lost,
        );
        assert!(written.is_err());
        assert_eq!(std::fs::read_to_string(&tmp).unwrap(), "new");
        let refused = |_: super::Checked<'_>| Err(std::io::Error::from_raw_os_error(libc::EACCES));
        let tmp2 = dir.join(".a.png.tmp2");
        assert!(
            super::write_beside(
                super::Readers::AsUsual,
                &tmp2,
                &path,
                |f| std::io::Write::write_all(f, b"new"),
                refused
            )
            .is_err()
        );
        assert!(super::is_surely_gone(&tmp2));
        // A share's error in a step before the rename (a look at the file) left the file as it
        // was, so `tmp` goes. Before, any such error kept a hidden copy in the user's folder.
        let tmp3 = dir.join(".a.png.tmp3");
        let look_failed = |_: super::Checked<'_>| Err(std::io::Error::from_raw_os_error(libc::EIO));
        let written = super::write_beside(
            super::Readers::AsUsual,
            &tmp3,
            &path,
            |f| f.write_all(b"new"),
            look_failed,
        );
        assert!(written.is_err());
        assert!(super::is_surely_gone(&tmp3));
        // A rename that may have been done keeps `tmp` and names it, also when the undo did
        // nothing. Before, the error did not say where the copy was.
        let tmp4 = dir.join(".a.png.tmp4");
        let lost = |_: super::Checked<'_>| -> std::io::Result<()> {
            let eio = std::io::Error::from_raw_os_error(libc::EIO);
            super::taken_back(eio, true, (&tmp4, &path), |_| Ok(()))
        };
        let written = super::write_beside(
            super::Readers::AsUsual,
            &tmp4,
            &path,
            |f| f.write_all(b"new"),
            lost,
        );
        let e = written.unwrap_err().to_string();
        assert!(e.contains(&tmp4.display().to_string()), "{e}");
        assert_eq!(std::fs::read_to_string(&tmp4).unwrap(), "new");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A file written again whose look fails, as on a share that dropped for a moment, is not
    /// written as a new file. Before, it lost its mode (a private sidecar became readable by
    /// all), its user attributes and its ACL.
    #[test]
    fn a_failed_look_at_a_file_written_again_is_no_new_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("glimt-test-temp-look-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (path, tmp) = (dir.join("a.xmp"), dir.join(".a.xmp.tmp"));
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.fails(&path, libc::EIO);
        let made = super::create_temp_beside(super::Readers::AsUsual, &tmp, &path);
        let checked = super::check_writable(&path);
        drop(share);
        assert!(made.is_err() && checked.is_err());
        assert!(super::is_surely_gone(&tmp));
        let made = super::create_temp_beside(super::Readers::AsUsual, &tmp, &path).unwrap();
        assert_eq!(made.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A file written at a name where a link is, as `replace_name` replaces the link, takes
    /// nothing of the file the link points to, and a file written again keeps no set-ID bit.
    /// Before, a link in a downloaded folder to a file of mode 0666 gave a new sidecar 0666, and
    /// a set-ID bit went along.
    #[test]
    fn a_file_written_at_a_link_takes_not_the_mode_of_its_target() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("glimt-test-temp-link-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (target, link, tmp) = (dir.join("open"), dir.join("a.xmp"), dir.join(".a.tmp"));
        std::fs::write(&target, "").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o6666)).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let fresh = dir.join("fresh");
        let new_mode = std::fs::File::create(&fresh).unwrap().metadata().unwrap();
        let made = super::create_temp_beside(super::Readers::AsUsual, &tmp, &link).unwrap();
        let mode = made.metadata().unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode, new_mode.permissions().mode() & 0o7777);
        std::fs::remove_file(&tmp).unwrap();
        let made = super::create_temp_beside(super::Readers::AsUsual, &tmp, &target).unwrap();
        assert_eq!(
            made.metadata().unwrap().permissions().mode() & 0o7777,
            0o666
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn puts_files_without_overwriting() {
        let dir = std::env::temp_dir().join(format!("glimt-test-put-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("to")).unwrap();
        let (a, b) = (dir.join("a.jpg"), dir.join("b.jpg"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        std::fs::write(dir.join("to/b.jpg"), "there").unwrap();
        assert!(super::copy_never_over(&b, &dir.join("to/b.jpg"),).has_failed_in_a_test());
        assert!(
            super::move_never_over(super::Checked::in_a_test(&b), &dir.join("to/b.jpg"),)
                .has_failed_in_a_test()
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("to/b.jpg")).unwrap(),
            "there"
        );
        assert!(b.exists());
        super::copy_never_over(&a, &dir.join("to/a.jpg")).done_in_a_test();
        assert!(a.exists());
        assert_eq!(std::fs::read_to_string(dir.join("to/a.jpg")).unwrap(), "a");
        // Copied through a hidden name, which is gone, also after a refused copy.
        let mut names: Vec<_> = (std::fs::read_dir(dir.join("to")).unwrap())
            .map(|e| e.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(names, ["a.jpg", "b.jpg"]);
        std::fs::remove_file(dir.join("to/a.jpg")).unwrap();
        super::move_never_over(super::Checked::in_a_test(&a), &dir.join("to/a.jpg"))
            .done_in_a_test()
            .in_a_test();
        assert!(!a.exists());
        assert_eq!(std::fs::read_to_string(dir.join("to/a.jpg")).unwrap(), "a");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A copy keeps the file's time and permissions, without set-user-ID and set-group-ID; it
    /// never replaces a file.
    #[test]
    fn copies_keep_the_time() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("glimt-test-copy-time-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.jpg"), dir.join("b.jpg"));
        std::fs::write(&a, "a").unwrap();
        let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        std::fs::File::options()
            .write(true)
            .open(&a)
            .unwrap()
            .set_modified(old)
            .unwrap();
        std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o6750)).unwrap();
        super::copy_never_over(&a, &b).done_in_a_test();
        let meta = std::fs::metadata(&b).unwrap();
        assert_eq!(
            (meta.modified().unwrap(), meta.permissions().mode() & 0o7777),
            (old, 0o750)
        );
        assert!(super::copy_never_over(&a, &b).has_failed_in_a_test());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Two windows changing one shared file at the same moment both keep their change, and one
    /// that cannot be read is not written over: Open Recent lost an entry so, having copied
    /// the steps by hand and left two out.
    #[test]
    fn edit_shared_keeps_every_change() {
        let dir = std::env::temp_dir().join(format!("glimt-test-shared-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("recent");
        let shared = &file;
        let edits = (0..8).map(|k| {
            move || {
                super::edit_shared(shared, |old| {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    let mut new = old.to_vec();
                    new.extend(format!("{k}\n").bytes());
                    (new, ())
                })
                .unwrap();
            }
        });
        crate::support::threads::at_once(edits, drop);
        let mut lines: Vec<String> = (std::fs::read_to_string(&file).unwrap().lines())
            .map(str::to_owned)
            .collect();
        lines.sort();
        assert_eq!(lines, (0..8).map(|k| k.to_string()).collect::<Vec<_>>());
        // A folder in its place cannot be read: refused, and left as it was.
        let folder = dir.join("folder");
        std::fs::create_dir(&folder).unwrap();
        assert!(super::edit_shared(&folder, |_| (b"x".to_vec(), ())).is_err());
        assert!(folder.is_dir());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A write that panics leaves the writer running: the next one is done, and flush waits.
    /// The change it lost is told once, as every failed write is. Before, it was lost unseen.
    #[test]
    fn writer_survives_a_panic() {
        use std::sync::atomic::{AtomicBool, Ordering};
        static DONE: AtomicBool = AtomicBool::new(false);
        // It times flush.
        let _alone = crate::support::test_support::own_writer_held_or_timed();
        super::take_saves_failed();
        super::write_later(|| panic!("a broken write"));
        super::write_later(|| DONE.store(true, Ordering::Relaxed));
        super::flush();
        assert!(DONE.load(Ordering::Relaxed));
        assert_eq!(super::take_saves_failed().len(), 1);
        // A write that panics in another ordered worker, as the sidecars' one, is told too.
        let worker = super::start_ordered_worker();
        let (done, wait) = std::sync::mpsc::channel();
        let told = super::told_here();
        worker
            .send(Box::new(move || {
                super::TOLD_FOR.set(Some(told));
                panic!("a broken sidecar")
            }))
            .unwrap();
        worker
            .send(Box::new(move || done.send(()).unwrap()))
            .unwrap();
        wait.recv().unwrap();
        assert_eq!(super::take_saves_failed().len(), 1);
    }

    /// A write in the user's folders that waits for a share that stopped answering does not
    /// hold the settings and marks written after it (#103). Before, one thread did both.
    #[test]
    fn a_stalled_write_in_the_user_folders_does_not_hold_glimts_own_files() {
        let (release, stalled) = std::sync::mpsc::channel::<()>();
        super::write_later_in_user_folders(move || {
            let _ = stalled.recv_timeout(std::time::Duration::from_secs(5));
        });
        let (done, own_write) = std::sync::mpsc::channel();
        super::write_later(move || {
            let _ = done.send(());
        });
        let own_write_is_done = own_write
            .recv_timeout(std::time::Duration::from_secs(2))
            .is_ok();
        release.send(()).unwrap();
        super::wait_for_queued_writes();
        assert!(own_write_is_done);
    }

    /// A test's wait for the writes it queued fails plainly when they are not done in time,
    /// also while another test holds the writer thread, and a test waits a minute, not the five
    /// seconds a window waits. Before, the wait went on before the writes, and a test that then
    /// read its log found it still locked by its rewrite, now and then (the two tests whose
    /// names end in `names_the_hidden_sidecar`).
    #[test]
    fn a_tests_wait_for_its_writes_does_not_go_on_without_them() {
        let (release, held) = std::sync::mpsc::channel::<()>();
        super::write_later_in_user_folders(move || {
            let _ = held.recv_timeout(std::time::Duration::from_secs(2));
        });
        let limit = std::time::Duration::from_millis(100);
        let waited = std::panic::catch_unwind(|| super::wait_for_queued_writes_within(limit));
        drop(release);
        assert!(waited.is_err(), "the wait went on before the writes");
    }

    /// A write still running when `flush` stops waiting is told. Before, Glimt ended without
    /// a word, and the change was lost unseen.
    #[test]
    fn a_write_that_flush_does_not_wait_for_is_told() {
        // It holds the writer on purpose.
        let _alone = crate::support::test_support::own_writer_held_or_timed();
        super::take_saves_failed();
        let (release, wait) = std::sync::mpsc::channel::<()>();
        super::write_later(move || {
            let _ = wait.recv_timeout(std::time::Duration::from_secs(5));
        });
        super::flush_within(std::time::Duration::from_millis(50));
        assert_eq!(super::take_saves_failed().len(), 1);
        release.send(()).unwrap();
        super::wait_for_queued_writes();
        assert!(super::take_saves_failed().is_empty());
    }

    /// A file reached through a link is written where the link points; the link stays.
    #[test]
    fn writes_through_links() {
        let dir = std::env::temp_dir().join(format!(
            "glimt-test-writes-through-links-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let (real, link) = (dir.join("real"), dir.join("config"));
        std::fs::write(&real, "old").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        super::replace_file(&link, "new").unwrap();
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "new");
        // A file kept private stays private when written again.
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
        super::replace_file(&real, "newer").unwrap();
        let mode = std::fs::metadata(&real).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A write asked for is counted until its thread has done it, and `flush` waits for it;
    /// one that panics is counted down too.
    #[test]
    fn counts_writes_until_done() {
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        // It times flush.
        let _alone = crate::support::test_support::own_writer_held_or_timed();
        // The work is done, and `flush` is back long before its 5 s. It is not back while the
        // writer that panics is still counted.
        let done = std::sync::Arc::new(AtomicBool::new(false));
        let d = done.clone();
        super::write_later(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            d.store(true, Relaxed);
        });
        super::write_later(|| panic!("a writer that breaks"));
        assert!(super::WRITING.load(Relaxed) >= 1);
        let t = std::time::Instant::now();
        super::flush();
        assert!(done.load(Relaxed));
        assert!(t.elapsed() < std::time::Duration::from_secs(4));
    }

    /// A write that another test's thread asked for is not counted on this test's thread.
    /// Before, the tests shared one count, and a test that waited for its own writes to end
    /// (`flush`, a close) also waited for the writes of the tests beside it, and timed out.
    #[test]
    fn a_write_of_another_test_is_not_counted_here() {
        use std::sync::atomic::Ordering::Relaxed;
        let (counted, wait) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let other = crate::support::threads::spawn_in_a_test(move || {
            let writing = crate::support::threads::Working::new(&super::WRITING);
            counted.send(super::WRITING.load(Relaxed)).unwrap();
            let _ = released.recv();
            drop(writing);
        });
        assert_eq!(wait.recv().unwrap(), 1);
        assert_eq!(super::WRITING.load(Relaxed), 0);
        release.send(()).unwrap();
        other.join().unwrap();
    }

    /// A file deleted while the step before the rename runs (a sidecar written under its lock)
    /// stays deleted. Before, the new version was renamed in under its old name.
    #[test]
    fn a_file_gone_during_the_step_before_stays_gone() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-gone-before-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        std::fs::write(&file, b"old").unwrap();
        let gone = || std::fs::remove_file(&file).map(|()| super::nothing_to_undo);
        let read = super::fingerprint(&file).unwrap();
        assert!(super::replace_existing(&file, b"new", read, gone).is_err());
        assert!(!file.exists());
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            0,
            "a temporary file was left"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A read-only file, or one of another user, is not replaced by a saved turn, a sidecar or
    /// Save As, though the folder may be written. A link at the name is still replaced, and the
    /// read-only file it points to is left alone.
    #[test]
    fn a_read_only_file_is_not_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("glimt-test-ro-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.jpg");
        std::fs::write(&file, "old").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o444)).unwrap();
        let read = super::fingerprint(&file).unwrap();
        for result in [
            super::replace_existing(&file, "new", read, || Ok(super::nothing_to_undo)),
            super::replace_name(&file, "new"),
        ] {
            let refused = result.unwrap_err().kind();
            assert_eq!(refused, std::io::ErrorKind::PermissionDenied);
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "old");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no tmp left");
        let link = dir.join("b.jpg");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        super::replace_name(&link, "new").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "old");
        assert_eq!(std::fs::read_to_string(&link).unwrap(), "new");
        // Glimt's own files take a change as before.
        super::replace_file(&file, "own").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "own");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A file deleted (or moved) while its new version was being made is not made again under
    /// its old name; one still there is replaced as usual.
    #[test]
    fn a_late_save_lands_only_where_the_file_still_is() {
        let dir = std::env::temp_dir().join(format!("glimt-test-late-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        std::fs::write(&file, "old").unwrap();
        let read = super::fingerprint(&file).unwrap();
        let nothing = || Ok(super::nothing_to_undo);
        assert!(super::replace_existing(&file, "new", read, nothing).is_ok());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new");
        let read = super::fingerprint(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        let late = super::replace_existing(&file, "late", read, nothing);
        assert_eq!(late.unwrap_err().kind(), std::io::ErrorKind::NotFound);
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            0,
            "nothing made, no tmp left"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A file that changed after it was read is not written over, and the save says why. A
    /// JPEG still being copied in grows, and another window may give the name to another file.
    /// Before, the turn of the part read was renamed over it, and the copier wrote on into the
    /// file taken away, which left the folder a cut-off photo.
    #[test]
    fn a_file_changed_after_its_read_is_not_written_over() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("glimt-test-changed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.jpg");
        let other = dir.join("b.jpg");
        std::fs::write(&file, "part").unwrap();
        std::fs::write(&other, "else").unwrap();
        let read = super::fingerprint(&file).unwrap();
        let grows = || {
            let mut copier = std::fs::OpenOptions::new().append(true).open(&file)?;
            copier.write_all(b" and the rest")?;
            Ok(super::nothing_to_undo)
        };
        let refused = super::replace_existing(&file, "turned", read, grows).unwrap_err();
        assert!(refused.to_string().contains("changed"), "{refused}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "part and the rest");
        let read = super::fingerprint(&file).unwrap();
        let swapped = || std::fs::rename(&other, &file).map(|()| super::nothing_to_undo);
        assert!(super::replace_existing(&file, "turned", read, swapped).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "else");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no tmp left");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn writes_atomically() {
        let dir = std::env::temp_dir().join(format!("glimt-test-atomic-{}", std::process::id()));
        let path = dir.join("config");
        super::write_atomic(&path, "a=1\n");
        super::write_atomic(&path, "a=2\n");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a=2\n");
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            1,
            "no .tmp files left"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Links planted where the lock and the temporary file go empty nothing they point to.
    #[test]
    fn planted_links_empty_nothing() {
        use std::os::unix::fs::symlink;
        let dir = std::env::temp_dir().join(format!("glimt-test-planted-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (victim, photo) = (dir.join("victim"), dir.join("trip.gqv"));
        std::fs::write(&victim, "keep").unwrap();
        std::fs::write(&photo, "old").unwrap();
        symlink(&victim, dir.join(".trip.gqv.lock")).unwrap();
        assert!(super::file_lock(&photo).is_none(), "locked through a link");
        let tmp = super::tmp_path(&photo);
        symlink(&victim, &tmp).unwrap();
        drop(super::create_temp_beside(super::Readers::AsUsual, &tmp, &photo).unwrap());
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A shared file whose lock cannot be had (NFS without lockd) is still edited, and the user
    /// is told that the edit runs unlocked. Before, the edit went on without a word, and a
    /// change that another window made at the same moment could be lost unseen.
    #[test]
    fn an_edit_without_its_lock_is_told() {
        let dir = std::env::temp_dir().join(format!("glimt-test-no-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("marks");
        // A folder where the lock file goes cannot be opened as one, as a share without locks.
        std::fs::create_dir_all(dir.join(".marks.lock")).unwrap();
        super::take_saves_failed();
        let edited = super::edit_shared(&file, |_| (b"new".to_vec(), ()));
        assert!(edited.is_ok());
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
        let failed = super::take_saves_failed();
        assert!(
            !failed.iter().any(|e| e.starts_with("Could not lock")),
            "an edit that was made is told as a failed write: {failed:?}"
        );
        let warning = lock_warnings();
        assert!(warning.starts_with("Could not lock"), "{warning:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The warning of an edit without its lock is told once for each folder of locks, so a lock
    /// planted beside a downloaded collection does not keep the warning of Glimt's own files, or
    /// of another folder, from being told. Before, one warning for each Glimt covered every kind
    /// of lock, and the planted one used it up.
    #[test]
    fn a_planted_lock_does_not_hide_the_warning_of_another() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-lock-folders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (downloads, own) = (dir.join("downloads"), dir.join("state"));
        std::fs::create_dir_all(downloads.join(".trip.gqv.lock")).unwrap();
        std::fs::create_dir_all(downloads.join(".other.gqv.lock")).unwrap();
        std::fs::create_dir_all(own.join(".marks.lock")).unwrap();
        super::take_lock_warnings();
        assert!(super::file_lock(&downloads.join("trip.gqv")).is_none());
        let first = lock_warnings();
        assert!(first.contains("trip.gqv"), "{first:?}");
        assert!(super::file_lock(&downloads.join("other.gqv")).is_none());
        assert_eq!(lock_warnings(), "", "told twice for one folder");
        assert!(super::file_lock(&own.join("marks")).is_none());
        let other = lock_warnings();
        assert!(other.contains(".marks.lock"), "{other:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A lock file planted beside a collection that came with a download is never waited on,
    /// and never made where a dangling link points. Before, a pipe there held the thread for
    /// good, and the link made an empty file at its target.
    #[test]
    fn a_planted_pipe_or_dangling_link_is_no_lock() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-planted-lock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (with_pipe, with_link) = (dir.join("a.gqv"), dir.join("b.gqv"));
        let made = std::process::Command::new("mkfifo")
            .arg(dir.join(".a.gqv.lock"))
            .status()
            .unwrap();
        assert!(made.success());
        let target = dir.join("never-made");
        std::os::unix::fs::symlink(&target, dir.join(".b.gqv.lock")).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        crate::support::threads::spawn_in_a_test(move || {
            let pipe_locked = super::file_lock(&with_pipe).is_some();
            let link_locked = super::file_lock(&with_link).is_some();
            tx.send((pipe_locked, link_locked)).unwrap();
        });
        let locked = rx.recv_timeout(std::time::Duration::from_secs(5));
        assert_eq!(
            locked,
            Ok((false, false)),
            "waited on the pipe or locked through the link"
        );
        assert!(!target.exists(), "the link's target was made");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A plan or log is locked open for writing, which the Linux NFS client needs for a flock.
    /// Before, it was opened to be read only, and on an NFS home every plan and log looked held
    /// by another window. A length set needs a file open for writing. The file is not changed,
    /// a second open finds it held, and a name that is not there is not made.
    #[test]
    fn a_file_is_locked_open_for_writing() {
        let dir = std::env::temp_dir().join(format!("glimt-test-locked-rw-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plan = dir.join("plan");
        std::fs::write(&plan, "steps").unwrap();
        let held = super::open_if_unlocked(&plan, super::Opening::Existing).unwrap();
        held.set_len(5).expect("the file is not open for writing");
        assert_eq!(std::fs::read(&plan).unwrap(), b"steps");
        let again = super::open_if_unlocked(&plan, super::Opening::Existing).map(|_| ());
        assert!(
            matches!(again, Err(super::NotLocked::HeldByAnother)),
            "{again:?}"
        );
        let gone = super::open_if_unlocked(&dir.join("gone"), super::Opening::Existing).map(|_| ());
        assert!(matches!(gone, Err(super::NotLocked::Gone)), "{gone:?}");
        assert!(!dir.join("gone").exists());
        drop(held);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A temporary name holds a number of this process's own after its ID: two Glimts with the
    /// same process ID (on two computers with one home) never take each other's.
    #[test]
    fn temporary_names_are_this_process_own() {
        let path = std::path::Path::new("/x/a.png");
        let (a, b) = (super::tmp_path(path), super::tmp_path(path));
        assert_ne!(a, b);
        let name = a.file_name().unwrap().to_str().unwrap();
        let rest = name.strip_prefix(".glimt-tmp-").unwrap();
        let rest = rest
            .strip_prefix(crate::features::remote::instance_id())
            .unwrap();
        let own = rest.strip_prefix('-').unwrap().split('-').next().unwrap();
        assert!(
            own.len() == 8 && own.chars().all(|c| c.is_ascii_hexdigit()),
            "{name}"
        );
        assert_eq!(a.parent(), path.parent());
    }
}
