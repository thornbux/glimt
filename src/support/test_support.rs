//! What tests start from. `app_on` makes an `App` on a folder without a window,
//! `run_background_until` runs its background work until a condition holds, and `contract_folder`
//! makes the folder the file operations' contract works on. `broken` gives damaged forms of a good
//! input for the parsers' `survives_broken_*` tests. `png_with_raw_profile` writes a PNG with its
//! EXIF only in a text chunk. `set_attribute` and `attribute` set and read a file's extended
//! attribute. `assert_panel_slides` checks that a panel slides out and then rests, after
//! `draw_until_answered` has waited for the background work that the panel asked for.
//! `SimulatedShare` puts a share that drops for a moment, or lacks a way to rename, over a test's
//! folder, whose answers file_io takes before the disk's and after them (`simulated_share_before`,
//! `simulated_share_after`). `KilledJob` runs a job of a `Case` in a child process that the share
//! kills at a moment of the job, does what the next start does, and checks what must hold after
//! it (`assert_put_right`). `Seeded` gives the numbers of a seed, for `broken` and for the cases
//! of a property test (`Case::generated`, `case_seeds`).

use crate::support::threads::lock_even_if_poisoned;

/// The EXIF block of a photo of a Canon taken on 2020:01:02 at 03:04:05, stored turned a
/// quarter (orientation 6), big-endian.
pub(crate) const CANON_EXIF: &[u8] = b"MM\0*\0\0\0\x08\0\x03\
    \x01\x0f\0\x02\0\0\0\x06\0\0\0\x32\
    \x01\x12\0\x03\0\0\0\x01\0\x06\0\0\
    \x87\x69\0\x04\0\0\0\x01\0\0\0\x38\
    \0\0\0\0Canon\0\0\x01\
    \x90\x03\0\x02\0\0\0\x14\0\0\0\x4a\
    \0\0\0\x002020:01:02 03:04:05\0";

/// The settings that every window of the process shares, as one window is one process: the
/// colour settings, View → Filter, the large thumbnails, the language, the own keys, the limits
/// of animations and added formats, the processor use and the locked settings. They are statics
/// that the decode and thumbnail threads read. In tests many `App`s share them, so a test that
/// changes one holds this lock to change them (`change_shared_settings`), and every test with an
/// `App` holds it to read them for the rest of its test (`app_on`). A test then never sees
/// another test's settings, and `shared_setting_set` fails a change made without the lock.
static SHARED_SETTINGS: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// Whether a test holds the shared settings to change them.
static SHARED_SETTINGS_CHANGING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Glimt's own writer thread (`file_io::write_later`), which every test shares. A test that holds
/// it on purpose holds this lock for as long, and a test that times `file_io::flush` holds it for
/// its run (`own_writer_held_or_timed`). A writer held on purpose then never runs out the time
/// of a test that times it, as it did now and then under load.
static OWN_WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The saved file lists, which every test shares: turning the setting off clears them all and
/// skips every save begun before (`saved_list::clear_saved_lists`). A test that turns it on holds
/// this lock, so another such test's clearing never drops its saves, as it did now and then.
static SAVED_LISTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The rules of every simulated share that a test has put over its folder (`SimulatedShare`).
/// They are shared by every thread, as the work that looks runs in threads of its own, and each
/// share holds rules only for the names in its own folder.
static SHARES: std::sync::Mutex<Vec<ShareRules>> = std::sync::Mutex::new(Vec::new());

/// The variables by which a test tells the child process that runs it again
/// (`run_killed_at`) the folder of its case, the seed the case was made from, the moment at
/// which its share kills it, and whether the share writes down each moment for a power cut.
const CHILD_FOLDER: &str = "GLIMT_TEST_KILLED_FOLDER";
const CHILD_SEED: &str = "GLIMT_TEST_KILLED_SEED";
const CHILD_KILLED_AT: &str = "GLIMT_TEST_KILLED_AT";
const CHILD_NOTES_MOMENTS: &str = "GLIMT_TEST_KILLED_NOTES_MOMENTS";

/// The folder of a case where its job keeps its log or plan (`Case::logs`).
const CASE_LOGS: &str = "jobs";

/// What a child process writes in the file of its mark beside its case's folder
/// (`run_killed_at`) when its share kills it, when it was not killed after all, and when its
/// job ended before that moment came, so that its test tells these from a failure of the child.
const KILLED_MARK: &str = "killed";
const NOT_KILLED_MARK: &str = "not killed";
const ENDED_MARK: &str = "ended";

/// The ways a test stops a job at each of its moments (`KilledJob::at_every_moment`): a kill,
/// and a power cut that leaves only the bytes of the job logs that were synced, with every
/// change of names, with those up to the last sync, and with those synced in each folder.
pub(crate) const EVERY_STOP: [Stop; 4] = [
    Stop::Kill,
    Stop::PowerCut(KeptNames::All, KeptBytes::Synced),
    Stop::PowerCut(KeptNames::UpToTheLastSync, KeptBytes::Synced),
    Stop::PowerCut(KeptNames::SyncedInEachFolder, KeptBytes::Synced),
];

// What this thread's test holds of the shared settings: their lock to read them, kept until the
// test's thread ends, and whether it holds them to change them.
thread_local! {
    static READS_SHARED_SETTINGS: std::cell::RefCell<Option<std::sync::RwLockReadGuard<'static, ()>>> =
        const { std::cell::RefCell::new(None) };
    static CHANGES_SHARED_SETTINGS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The shared settings held by a test to change them. When it is dropped, they are put back as
/// `app_on` sets them, and the tests with an `App` go on.
pub(crate) struct SharedSettingsChanged {
    _held: std::sync::RwLockWriteGuard<'static, ()>,
}

impl Drop for SharedSettingsChanged {
    fn drop(&mut self) {
        let config = test_config();
        // Not told: the test's own settings have no screen or input profile to read.
        let _ = crate::images::colour::set_up_colour(&config);
        crate::support::lang::set_language(&config.language);
        crate::ui::actions::use_user_keys(&config.keys);
        crate::images::decode::set_animation_limit(config.animation_mb);
        crate::images::added_formats::set_memory_limit(config.added_format_memory_mb);
        crate::support::threads::set_cpu_use(config.cpu_use);
        crate::ui::file_list::LARGE_THUMBS.store(false, std::sync::atomic::Ordering::Relaxed);
        // The settings locked, the name given and the name listened as, as a test starts.
        crate::files::config::unlock();
        crate::features::remote::keep_given_name(None);
        crate::features::remote::keep_listening_as(None);
        SHARED_SETTINGS_CHANGING.store(false, std::sync::atomic::Ordering::Relaxed);
        CHANGES_SHARED_SETTINGS.set(false);
    }
}

/// A raw call on a name that the simulated share over its folder answers before the disk
/// (`simulated_share_before`), or after it (`simulated_share_after`).
#[derive(Debug, PartialEq)]
pub(crate) enum RawCall {
    /// A look at the name (stat or lstat), which the share counts.
    Look,
    /// A reading of the folder of that name.
    ReadFolder,
    /// A rename from the name in one step that never replaces a file (RENAME_NOREPLACE).
    RenameInOneStep,
    /// A hard link of the name, by which a rename that cannot be made in one step is made.
    Link,
    /// The unlink of the name, the old name of a file that was linked or copied at its new one.
    Unlink,
    /// The rename by which a replace gives a new version the name.
    Replace,
    /// The removal of the name, a file deleted for good.
    Remove,
    /// A move from the name, which may cross to another file system.
    Move,
    /// A sync of the folder of that name to disk.
    SyncFolder,
    /// The open of the file at the name to copy it, right before it.
    OpenToCopy,
    /// The open of the file at the name to copy it, right after it.
    OpenedToCopy,
    /// The lock of a file that was made new at the name, right before it.
    LockNewFile,
    /// A look at a file picked at the name, for its fingerprint (`file_io::PickedFiles`).
    LookAtPicked,
    /// The look at the name by which two names are told one file or two (`save::same_file`).
    LookToTellOneFile,
    /// An open of the file at the name to read it (`decode::open_regular`) or to lock it
    /// (`file_io::open_if_unlocked`, `open_and_lock`).
    Open,
    /// The open of the file at the name to lock it, which opens it for writing too
    /// (`file_io::open_if_unlocked`, `open_and_lock`), right after its `Open`.
    OpenToLock,
    /// The look by which a copy finds the file at the name still the one shown
    /// (`save::CopyAs::is_still_the_file_shown`), right after it.
    LookedAtTheFileShown,
}

impl RawCall {
    /// Returns whether the call changes the names on the disk or makes them lasting, so that a
    /// kill right before it leaves another state of the disk than one after the call before
    /// (`SimulatedShare::kills_at`). A look changes nothing. Nor does the lock of a new file for
    /// a start: a job log is made and locked in a hidden folder of its own before it takes its
    /// name, which a start does not read (`JobLog::start`).
    fn changes_names(&self) -> bool {
        matches!(
            self,
            RawCall::RenameInOneStep
                | RawCall::Link
                | RawCall::Unlink
                | RawCall::Replace
                | RawCall::Remove
                | RawCall::Move
                | RawCall::SyncFolder
                | RawCall::OpenToCopy
        )
    }
}

/// A share that a test puts over its folder, as one that drops for a moment or whose file
/// system lacks a way to rename. Its rules say what it answers to the calls on the names in its
/// folder, before the disk does or after it: a look that fails, a step whose answer is lost, an
/// unlink that fails, a rename that cannot be made in one step. A test names each error itself,
/// such as EIO, the lost answer of a share. The share answers the calls of every thread, and it
/// counts the looks at the names in its folder. Its rules go when it is dropped, and a rule that
/// no call reached then fails the test, as the test tested nothing with it.
pub(crate) struct SimulatedShare {
    dir: std::path::PathBuf,
}

impl SimulatedShare {
    /// Puts a share over the folder `dir`, with no rules yet.
    pub(crate) fn over(dir: &std::path::Path) -> SimulatedShare {
        let mut shares = lock_even_if_poisoned(&SHARES);
        assert!(
            !shares.iter().any(|share| share.dir == dir),
            "a second share over {dir:?}"
        );
        shares.push(ShareRules {
            dir: dir.into(),
            rules: Vec::new(),
            looks: 0,
            folded_looks: 0,
            kill: None,
        });
        SimulatedShare { dir: dir.into() }
    }

    /// Makes the looks at the name `name` fail with the error number `errno` from now on.
    pub(crate) fn fails(&self, name: &std::path::Path, errno: i32) {
        self.add(Names::these(&[name]), None, Answer::LooksFail(errno));
    }

    /// Makes the listing of the folder `folder` fail with the error number `errno` from now on,
    /// while each look at it or at a name in it answers.
    pub(crate) fn listing_fails(&self, folder: &std::path::Path, errno: i32) {
        self.add(Names::these(&[folder]), None, Answer::ListingFails(errno));
    }

    /// Makes the next look at the name `name` fail with the error number `errno`, and the looks
    /// after it answer, as a share that drops for a moment.
    pub(crate) fn fails_one_look(&self, name: &std::path::Path, errno: i32) {
        self.add(Names::these(&[name]), None, Answer::OneLookFails(errno));
    }

    /// Makes the look at the name `name` by which two names are told one file or two
    /// (`save::same_file`) fail with the error number `errno`, while every other look at it
    /// answers, as a share that drops for a moment at that look.
    pub(crate) fn fails_the_look_of_same_file(&self, name: &std::path::Path, errno: i32) {
        let answer = Answer::SameFileLookFails(errno);
        self.add(Names::these(&[name]), None, answer);
    }

    /// Makes each open of the file at the name `name` to read or lock it (`decode::open_regular`,
    /// `file_io::open_if_unlocked`) fail with the error number `errno`, while a look at it still
    /// answers, as a share whose cache still shows a name that the server removed (ENOENT), or
    /// one that stopped answering while the file keeps its inode and time (EIO).
    pub(crate) fn opens_fail(&self, name: &std::path::Path, errno: i32) {
        self.add(Names::these(&[name]), None, Answer::OpensFail(errno));
    }

    /// Makes each open of the file at the name `name` to lock it fail with the error number
    /// `errno`, while it can still be read, as on a mount that went read-only (EROFS).
    pub(crate) fn lock_opens_fail(&self, name: &std::path::Path, errno: i32) {
        self.add(Names::these(&[name]), None, Answer::LockOpensFail(errno));
    }

    /// Makes the looks at the names `names` fail with the error number `errno` from the moment a
    /// step from the name `step` was done (`simulated_share_after_step`), as on a share that
    /// drops right after the step. A copy of `step` closed counts as such a step, so that the
    /// looks at the copy's name can fail as on a mount whose upload at the close failed.
    pub(crate) fn fails_after_step(
        &self,
        step: &std::path::Path,
        names: &[&std::path::Path],
        errno: i32,
    ) {
        let answer = Answer::LooksFail(errno);
        self.add(Names::these(names), Some(step.into()), answer);
    }

    /// Makes each step from the name `name` be done and then fail with the error number
    /// `errno`, as on a share that did the step and lost its answer: a rename in one step, the
    /// rename by which a replace gives a new version this name, and a delete for good.
    pub(crate) fn loses_answers_from(&self, name: &std::path::Path, errno: i32) {
        self.add(Names::these(&[name]), None, Answer::LosesAnswers(errno));
    }

    /// Makes each step from a name in `folder` that Glimt hides a file under (a sidecar put
    /// aside) be done and then fail with the error number `errno`, as `loses_answers_from` does.
    pub(crate) fn loses_answers_from_hidden_names_in(&self, folder: &std::path::Path, errno: i32) {
        let answer = Answer::LosesAnswers(errno);
        self.add(Names::HiddenIn(folder.to_path_buf()), None, answer);
    }

    /// Makes the unlink of the name `name`, the old name of a file linked or copied at its new
    /// one, fail with the error number `errno` while the name stays, as a share does that lost
    /// its answer, or a folder whose file cannot be removed.
    pub(crate) fn unlink_fails(&self, name: &std::path::Path, errno: i32) {
        self.add(Names::these(&[name]), None, Answer::UnlinkFails(errno));
    }

    /// Makes the rename by which a replace gives a new version the name `name` fail with the
    /// error number `errno`, as a share does whose file is held open elsewhere (EBUSY), or a
    /// folder with the sticky bit for another user's file (EPERM).
    pub(crate) fn replace_fails(&self, name: &std::path::Path, errno: i32) {
        self.add(Names::these(&[name]), None, Answer::ReplaceFails(errno));
    }

    /// Makes the rename by which a replace gives a new version the name `name` copy the new
    /// version to the name as a new file with the replaced file's time, and then fail with the
    /// error number `errno`, with the new version still beside it. rclone and s3fs on S3 rename
    /// so, by a copy and a delete, and the delete can fail on the network.
    pub(crate) fn replace_copies_then_fails(&self, name: &std::path::Path, errno: i32) {
        let answer = Answer::ReplaceCopiesThenFails(errno);
        self.add(Names::these(&[name]), None, answer);
    }

    /// Makes a hard link of the name `name` be made and then answer AlreadyExists, as an NFSv3
    /// LINK sent again after its first answer was lost does.
    pub(crate) fn link_answers_already_there(&self, name: &std::path::Path) {
        self.add(Names::these(&[name]), None, Answer::LinkAnswersExists);
    }

    /// Makes the share's file system lack a rename in one step that never replaces a file
    /// (RENAME_NOREPLACE), as FAT, NTFS or exFAT through FUSE, NFS and many FUSE shares do.
    pub(crate) fn cannot_rename_in_one_step(&self) {
        self.add(Names::Everywhere, None, Answer::NoRenameInOneStep);
    }

    /// Makes the share's file system lack hard links, as rclone, s3fs and MTP do.
    pub(crate) fn cannot_link(&self) {
        self.add(Names::Everywhere, None, Answer::NoLinks);
    }

    /// Makes a hard link of the name `name` fail with the error number `errno`, on a file system
    /// that has links, as a share does that drops for a moment.
    pub(crate) fn link_fails(&self, name: &std::path::Path, errno: i32) {
        self.add(Names::these(&[name]), None, Answer::LinkFails(errno));
    }

    /// Makes the share's file system ignore case, as FAT and rclone with
    /// --vfs-case-insensitive do: the probe of its renames tells so (`file_io::rename_facts`),
    /// and a look at a name finds the entry spelt another way, while its folder's listing shows
    /// the one spelling (`simulated_share_spelling`).
    pub(crate) fn folds_case(&self) {
        self.add(Names::Everywhere, None, Answer::FoldsCase);
    }

    /// Makes a look at the name `name`, or its opening, find the entry spelt another way in its
    /// folder, while the probe of renames still finds case kept everywhere else, as an ext4
    /// folder marked +F on a mount that keeps case.
    pub(crate) fn folds_case_of(&self, name: &std::path::Path) {
        self.add(Names::these(&[name]), None, Answer::FoldsCase);
    }

    /// Makes a look at the name `name` find an entry (the share's folder) while its folder lists
    /// none of that spelling, as a FUSE mount that ignores case does for a spelling the kernel
    /// looked up a moment before the entry was renamed away (rclone with
    /// --vfs-case-insensitive).
    pub(crate) fn keeps_a_stale_name(&self, name: &std::path::Path) {
        self.add(Names::these(&[name]), None, Answer::StaleName);
    }

    /// Makes the unlink of every name in the share's folder, the old name of a file linked or
    /// copied at its new one, fail with the error number `errno` while the name stays, as NFS
    /// and sshfs do for a file unlinked while it is open (EBUSY).
    pub(crate) fn unlinks_of_every_name_fail(&self, errno: i32) {
        self.add(Names::Everywhere, None, Answer::UnlinkFails(errno));
    }

    /// Makes an empty file of Glimt's own in the share's folder come back after its removal, as
    /// rclone uploads a file never written to only once the kernel lets go of it, after its
    /// close has returned, so that the upload can come after the removal
    /// (`simulated_share_uploads_late`).
    pub(crate) fn uploads_unwritten_files_late(&self) {
        self.add(Names::Everywhere, None, Answer::UploadsUnwrittenLate);
    }

    /// Makes a move from a name in the share's folder cross to another file system, so that it
    /// is a copy and an unlink, as a move to another disk is, and a test needs no second disk.
    pub(crate) fn moves_cross_devices(&self) {
        self.add(Names::Everywhere, None, Answer::MovesCrossDevices);
    }

    /// Makes the sync of every folder in the share's folder, the folder itself among them, fail
    /// with the error number `errno`, as a disk that fails does.
    pub(crate) fn syncs_fail(&self, errno: i32) {
        self.add(Names::Everywhere, None, Answer::SyncFails(errno));
    }

    /// Makes the sync of the folder `folder` alone fail with the error number `errno`, so that a
    /// test can let the other folders sync while the folder of the renames fails.
    pub(crate) fn sync_fails(&self, folder: &std::path::Path, errno: i32) {
        self.add(Names::these(&[folder]), None, Answer::SyncFails(errno));
    }

    /// Makes the names in the folder `folder`, the share's own or one inside it, count as names
    /// on an NFS mount where a failed step is judged (`file_io::may_have_been_done`), so that a
    /// test needs no share.
    pub(crate) fn mounts_nfs_at(&self, folder: &std::path::Path) {
        self.add(Names::Below(folder.into()), None, Answer::MountedAsNfs);
    }

    /// Makes the work `work` run once right before a copy opens the file at the name `name`, as
    /// another program that puts another file at the name after the look before the copy.
    pub(crate) fn before_open_to_copy(
        &self,
        name: &std::path::Path,
        work: impl FnOnce() + Send + 'static,
    ) {
        let work = Work(Box::new(move |_| work()));
        let answer = Answer::Runs(RawCall::OpenToCopy, Some(work));
        self.add(Names::these(&[name]), None, answer);
    }

    /// Makes the work `work` run once right before the file at the name `name` is deleted for
    /// good, as on a share that takes its time.
    pub(crate) fn before_remove(
        &self,
        name: &std::path::Path,
        work: impl FnOnce() + Send + 'static,
    ) {
        let work = Work(Box::new(move |_| work()));
        let answer = Answer::Runs(RawCall::Remove, Some(work));
        self.add(Names::these(&[name]), None, answer);
    }

    /// Makes the work `work` run once right after a copy opened the file at the name `name`, as
    /// a sync client that puts a new version at the name in that moment.
    pub(crate) fn after_open_to_copy(
        &self,
        name: &std::path::Path,
        work: impl FnOnce() + Send + 'static,
    ) {
        let work = Work(Box::new(move |_| work()));
        let answer = Answer::Runs(RawCall::OpenedToCopy, Some(work));
        self.add(Names::these(&[name]), None, answer);
    }

    /// Makes the work `work` run once right after a copy found the file at the name `name` still
    /// the one shown (`save::CopyAs::is_still_the_file_shown`), as another program that renames
    /// files in that moment.
    pub(crate) fn after_the_look_at_the_file_shown(
        &self,
        name: &std::path::Path,
        work: impl FnOnce() + Send + 'static,
    ) {
        let work = Work(Box::new(move |_| work()));
        let answer = Answer::Runs(RawCall::LookedAtTheFileShown, Some(work));
        self.add(Names::these(&[name]), None, answer);
    }

    /// Makes the work `work` run once with the path of a file that a lock without a wait
    /// (`file_io::open_if_unlocked`) made new in the share's folder and has not locked yet, as
    /// another window could act in that moment.
    pub(crate) fn before_new_file_is_locked(
        &self,
        work: impl FnOnce(&std::path::Path) + Send + 'static,
    ) {
        let answer = Answer::Runs(RawCall::LockNewFile, Some(Work(Box::new(work))));
        self.add(Names::Everywhere, None, answer);
    }

    /// Makes the look at the file picked at the name `name` (`file_io::PickedFiles`) give no
    /// answer until the share is dropped, as on a share that stopped answering.
    pub(crate) fn stalls_the_pick_of(&self, name: &std::path::Path) {
        self.add(Names::these(&[name]), None, Answer::StallsThePick);
    }

    /// Takes the rules that no call reached away, and returns how many there were. A test whose
    /// rules guard a way that the code must not take asserts that they were not reached, and
    /// the share then fails no test for them.
    pub(crate) fn take_rules_not_reached(&self) -> usize {
        let mut shares = lock_even_if_poisoned(&SHARES);
        let Some(share) = shares.iter_mut().find(|share| share.dir == self.dir) else {
            return 0;
        };
        let before = share.rules.len();
        share.rules.retain(|rule| rule.hits > 0);
        before - share.rules.len()
    }

    /// Returns how many looks at names in the share's folder found an entry spelt another way
    /// since it was put there (`folds_case`). On rclone with --vfs-case-insensitive such a look
    /// leaves the kernel a name that answers for the entry after it was renamed away.
    pub(crate) fn folded_looks_made(&self) -> usize {
        let shares = lock_even_if_poisoned(&SHARES);
        (shares.iter().find(|share| share.dir == self.dir)).map_or(0, |share| share.folded_looks)
    }

    /// Returns how many looks at the names in the share's folder were made since it was put
    /// there, by every thread.
    pub(crate) fn looks_made(&self) -> usize {
        let shares = lock_even_if_poisoned(&SHARES);
        (shares.iter().find(|share| share.dir == self.dir)).map_or(0, |share| share.looks)
    }

    /// Makes the share kill the process it is in at its `at`th moment from now, as a SIGKILL
    /// would: no `Drop` runs, nothing unwinds, every thread stops where it is, and the kernel
    /// lets go of the process's locks. A moment is the time right before each call on a name in
    /// its folder that changes the names there or makes them lasting (`RawCall::changes_names`),
    /// and right after each such call. Between two moments the disk changes by one call or by
    /// none, so a kill at each moment of a job leaves each state its steps pass through. A test
    /// runs such a job in a child process (`run_killed_at`).
    pub(crate) fn kills_at(&self, at: usize) {
        let mut shares = lock_even_if_poisoned(&SHARES);
        if let Some(share) = shares.iter_mut().find(|share| share.dir == self.dir) {
            share.kill = Some(KillAt {
                at,
                counted: 0,
                notes: None,
            });
        }
    }

    /// Makes the share write down, at each moment of its kill (`kills_at`), the names in its
    /// folder and the bytes of its job logs, in the file `notes`, and keep a name of each file
    /// that a step unlinks or removes in the folder `kept`, so that the test that ran the killed
    /// process can put the folder back as a power cut would leave it (`put_names_back`). The
    /// names as they are now are written down first.
    pub(crate) fn notes_each_moment(&self, notes: &std::path::Path, kept: &std::path::Path) {
        std::fs::create_dir_all(kept).unwrap();
        let mut shares = lock_even_if_poisoned(&SHARES);
        let share = shares
            .iter_mut()
            .find(|share| share.dir == self.dir)
            .unwrap();
        let kill = share.kill.as_mut().expect("a share that kills");
        let file = std::fs::File::options()
            .create_new(true)
            .append(true)
            .open(notes);
        let mut noted = MomentNotes {
            file: file.unwrap(),
            kept: kept.to_path_buf(),
            logs_noted: Default::default(),
        };
        noted.write_moment(&share.dir, None);
        kill.notes = Some(noted);
    }

    /// Returns how many moments the share has counted since `kills_at`.
    pub(crate) fn moments_counted(&self) -> usize {
        let shares = lock_even_if_poisoned(&SHARES);
        let share = shares.iter().find(|share| share.dir == self.dir);
        (share.and_then(|share| share.kill.as_ref())).map_or(0, |kill| kill.counted)
    }

    /// Adds the rule that the calls on `names` get the answer `answer`, from the moment a step
    /// from `after_step` was done, or from now on when it is `None`.
    fn add(&self, names: Names, after_step: Option<std::path::PathBuf>, answer: Answer) {
        let named = match &names {
            Names::These(names) => names.as_slice(),
            Names::Below(folder) | Names::HiddenIn(folder) => std::slice::from_ref(folder),
            Names::Everywhere => &[],
        };
        let outside = (named.iter().chain(&after_step)).find(|name| !name.starts_with(&self.dir));
        assert!(outside.is_none(), "{outside:?} is outside {:?}", self.dir);
        let mut shares = lock_even_if_poisoned(&SHARES);
        if let Some(share) = shares.iter_mut().find(|share| share.dir == self.dir) {
            share.rules.push(Rule {
                names,
                after_step,
                answer,
                hits: 0,
            });
        }
    }
}

impl Drop for SimulatedShare {
    fn drop(&mut self) {
        let mut shares = lock_even_if_poisoned(&SHARES);
        let Some(at) = shares.iter().position(|share| share.dir == self.dir) else {
            return;
        };
        let share = shares.remove(at);
        drop(shares);
        let unused: Vec<_> = (share.rules.iter()).filter(|rule| rule.hits == 0).collect();
        // A test that failed already is not failed again, which would abort the run.
        if !unused.is_empty() && !std::thread::panicking() {
            panic!(
                "rules of the share over {:?} that no call reached: {unused:?}",
                self.dir
            );
        }
    }
}

/// The rules of one simulated share over the folder `dir`, the looks it counted, and the moment
/// at which it kills the process, when it does (`SimulatedShare::kills_at`).
struct ShareRules {
    dir: std::path::PathBuf,
    rules: Vec<Rule>,
    looks: usize,
    /// The looks that found an entry spelt another way (`simulated_share_spelling`).
    folded_looks: usize,
    kill: Option<KillAt>,
}

impl ShareRules {
    /// Counts a moment toward the share's kill (`SimulatedShare::kills_at`), at the call `call`
    /// on `path` or after a call (`None`), and kills the process when it is the one. A share
    /// that plays a power cut first writes the moment down (`notes_each_moment`).
    fn count_moment(&mut self, call: Option<&RawCall>, path: &std::path::Path) {
        let Some(kill) = &mut self.kill else {
            return;
        };
        kill.counted += 1;
        if let Some(notes) = &mut kill.notes {
            let synced = (call == Some(&RawCall::SyncFolder)).then_some(path);
            notes.write_moment(&self.dir, synced);
            if matches!(call, Some(RawCall::Unlink | RawCall::Remove)) {
                notes.keep(path);
            }
        }
        if kill.counted == kill.at {
            kill_this_process(&self.dir, kill.at);
        }
    }
}

/// The moment at which a simulated share kills its process (`SimulatedShare::kills_at`), the
/// moments it has counted so far, and what it writes down of each for a power cut.
struct KillAt {
    at: usize,
    counted: usize,
    notes: Option<MomentNotes>,
}

/// What a share that plays a power cut writes down at each moment of its kill
/// (`SimulatedShare::notes_each_moment`), so that the test that ran the killed process can put
/// the folder back as a power cut would leave it (`put_names_back`). Each moment is a line
/// `moment`, or `moment synced FOLDER` when its call syncs a folder, then a line `name INODE
/// KIND NAME` for each name in the folder (`d` for a folder, `f` otherwise), and `log INODE
/// BYTES` for each job log whose length changed since it was last written down, its bytes in
/// hex. A line `synced NAME LENGTH` tells that a job log's bytes are on disk
/// (`simulated_share_synced`). Names are relative to the share's folder, and fields are parted by
/// tabs.
struct MomentNotes {
    file: std::fs::File,
    /// The folder that keeps a name of each file that a step unlinks or removes, by its inode.
    kept: std::path::PathBuf,
    /// The length of each job log whose bytes were last written down, by its inode.
    logs_noted: std::collections::HashMap<u64, u64>,
}

impl MomentNotes {
    /// Writes down the names in the folder `dir` at a moment whose call syncs the folder
    /// `synced`, when it does, and the bytes of each job log that changed since they were last
    /// written down.
    fn write_moment(&mut self, dir: &std::path::Path, synced: Option<&std::path::Path>) {
        use std::os::unix::fs::MetadataExt;
        let relative = |path: &std::path::Path| {
            (path.strip_prefix(dir).unwrap().to_string_lossy()).into_owned()
        };
        let mut text = match synced {
            Some(folder) => format!("moment\tsynced\t{}\n", relative(folder)),
            None => "moment\n".to_owned(),
        };
        for (path, meta) in names_below(dir) {
            let (ino, name) = (meta.ino(), relative(&path));
            let kind = if meta.is_dir() { "d" } else { "f" };
            text.push_str(&format!("name\t{ino}\t{kind}\t{name}\n"));
            let is_log = meta.is_file() && path.starts_with(dir.join(CASE_LOGS));
            if is_log && self.logs_noted.insert(ino, meta.len()) != Some(meta.len()) {
                let bytes = std::fs::read(&path).unwrap();
                let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
                text.push_str(&format!("log\t{ino}\t{hex}\n"));
            }
        }
        self.write(&text);
    }

    /// Keeps a name of the file at `path`, which a step is about to unlink or a delete for good
    /// to remove, in the folder of the names kept, so that a power cut can bring its name back.
    fn keep(&self, path: &std::path::Path) {
        use std::os::unix::fs::MetadataExt;
        let ino = std::fs::symlink_metadata(path).unwrap().ino();
        // Not told: a name kept already of this file is as good.
        let _ = std::fs::hard_link(path, self.kept.join(ino.to_string()));
    }

    /// Writes `text` at the end of the notes.
    fn write(&mut self, text: &str) {
        std::io::Write::write_all(&mut self.file, text.as_bytes()).unwrap();
    }
}

/// The names in a folder and below it, each with its inode and whether it is a folder.
type NamesOnDisk = std::collections::BTreeMap<std::path::PathBuf, (u64, bool)>;

/// What a child process that a share killed wrote down of the moments of its job
/// (`MomentNotes`): the names in the case's folder at each moment, from before the first one to
/// the kill, each with the folder that its call synced, when it did; the last bytes written down
/// of each job log, by its inode; and the length of each log's bytes that were on disk, by its
/// name.
#[derive(Default)]
struct MomentsNoted {
    moments: Vec<(Option<std::path::PathBuf>, NamesOnDisk)>,
    log_bytes: std::collections::HashMap<u64, Vec<u8>>,
    log_synced: std::collections::HashMap<std::path::PathBuf, u64>,
}

impl MomentsNoted {
    /// Reads what a killed child process wrote down in the file `notes`.
    fn read(notes: &std::path::Path) -> MomentsNoted {
        let text = std::fs::read_to_string(notes).unwrap();
        let mut noted = MomentsNoted::default();
        let number = |field: &str| -> u64 { field.parse().unwrap() };
        for line in text.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields[..] {
                ["moment"] => noted.moments.push((None, NamesOnDisk::new())),
                ["moment", "synced", folder] => noted
                    .moments
                    .push((Some(folder.into()), NamesOnDisk::new())),
                ["name", ino, kind, name] => {
                    let names = &mut noted.moments.last_mut().unwrap().1;
                    names.insert(name.into(), (number(ino), kind == "d"));
                }
                ["log", ino, hex] => {
                    let byte = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).unwrap();
                    let bytes = (0..hex.len()).step_by(2).map(byte).collect();
                    noted.log_bytes.insert(number(ino), bytes);
                }
                ["synced", name, length] => {
                    let synced = noted.log_synced.entry(name.into()).or_default();
                    *synced = (*synced).max(number(length));
                }
                _ => panic!("no line of the notes: {line:?}"),
            }
        }
        noted
    }

    /// Returns the names that a power cut at the last moment leaves on the disk, as `kept`
    /// says which changes of names stay. A sync of a folder at a moment before the last was
    /// made, and made the changes before it lasting.
    fn names_after_a_power_cut(&self, kept: KeptNames) -> NamesOnDisk {
        let cut = self.moments.len() - 1;
        let last_sync = (0..cut).rev().find(|&m| self.moments[m].0.is_some());
        let last_sync = last_sync.unwrap_or(0);
        let at = |moment: usize| self.moments[moment].1.clone();
        match kept {
            KeptNames::All => at(cut),
            KeptNames::UpToTheLastSync => at(last_sync),
            KeptNames::UpToAMoment(pick) => {
                at(last_sync + (pick % (cut - last_sync + 1) as u64) as usize)
            }
            KeptNames::SyncedInEachFolder => self.names_synced_in_each_folder(),
        }
    }

    /// Adds the names in the folder `dir` now as the last moment, with the bytes of its job logs,
    /// for a job that ended after its last moment.
    fn add_the_names_now(&mut self, dir: &std::path::Path) {
        use std::os::unix::fs::MetadataExt;
        let mut names = NamesOnDisk::new();
        for (path, meta) in names_below(dir) {
            let name = path.strip_prefix(dir).unwrap().to_path_buf();
            if meta.is_file() && name.starts_with(CASE_LOGS) {
                self.log_bytes
                    .insert(meta.ino(), std::fs::read(&path).unwrap());
            }
            names.insert(name, (meta.ino(), meta.is_dir()));
        }
        self.moments.push((None, names));
    }

    /// Returns the bytes of the job log `name` of the inode `ino` that a power cut leaves, as
    /// `bytes` says.
    fn bytes_of_log(&self, (name, ino): (&std::path::Path, u64), bytes: KeptBytes) -> Vec<u8> {
        let all = self.log_bytes.get(&ino).cloned().unwrap_or_default();
        let synced = self.log_synced.get(name).copied().unwrap_or(0) as usize;
        let synced = synced.min(all.len());
        let length = match bytes {
            KeptBytes::Synced => synced,
            KeptBytes::UpToALength(pick) => {
                synced + (pick % (all.len() - synced + 1) as u64) as usize
            }
        };
        all[..length].to_vec()
    }

    /// Returns the names that a power cut at the last moment leaves when only a sync of a folder
    /// makes the changes of names in it lasting: a change between two moments stays only when
    /// each folder it touches was synced after it. Any other change is undone whole, and so is
    /// every later change of one of its names. A folder that the change removed is left out, as
    /// its removal is a change of the folder it was in. Fails when a change that stays would be
    /// undone after one undone before it, which this model cannot show without a rename done by
    /// half.
    fn names_synced_in_each_folder(&self) -> NamesOnDisk {
        let cut = self.moments.len() - 1;
        let syncs: Vec<(usize, &std::path::Path)> = (0..cut)
            .filter_map(|m| Some((m, self.moments[m].0.as_deref()?)))
            .collect();
        let mut undone_names = std::collections::HashSet::new();
        let mut undone = Vec::new();
        for m in 1..=cut {
            let (before, after) = (&self.moments[m - 1].1, &self.moments[m].1);
            let gone: Vec<_> = (before.iter())
                .filter(|(name, was)| after.get(*name) != Some(was))
                .collect();
            let came: Vec<_> = (after.iter())
                .filter(|(name, is)| before.get(*name) != Some(is))
                .collect();
            let names: std::collections::HashSet<&std::path::PathBuf> =
                gone.iter().chain(&came).map(|(name, _)| *name).collect();
            let still_there = |folder: &&std::path::Path| {
                folder.as_os_str().is_empty() || after.contains_key(*folder)
            };
            let folders: std::collections::HashSet<&std::path::Path> = names
                .iter()
                .filter_map(|name| name.parent())
                .filter(still_there)
                .collect();
            let lasts = (folders.iter())
                .all(|folder| syncs.iter().any(|(s, synced)| *s >= m && synced == folder));
            let follows_one_undone = names.iter().any(|name| undone_names.contains(*name));
            if lasts && follows_one_undone {
                panic!("the change of {names:?} at moment {m} lasts, but follows one undone");
            }
            if !lasts || follows_one_undone {
                undone_names.extend(names);
                undone.push((gone, came));
            }
        }
        let mut names = self.moments[cut].1.clone();
        for (gone, came) in undone.into_iter().rev() {
            for (name, _) in came {
                names.remove(name);
            }
            for (name, was) in gone {
                names.insert(name.clone(), *was);
            }
        }
        names
    }
}

/// A rule of a simulated share: the calls on `names` get the answer `answer` from the moment a
/// step from `after_step` was done, or now when it is `None`. `hits` counts the calls it
/// answered.
#[derive(Debug)]
struct Rule {
    names: Names,
    after_step: Option<std::path::PathBuf>,
    answer: Answer,
    hits: usize,
}

impl Rule {
    /// Returns whether the rule answers the calls on the name `path` now.
    fn holds_for(&self, path: &std::path::Path) -> bool {
        self.after_step.is_none()
            && match &self.names {
                Names::These(names) => names.iter().any(|name| name == path),
                Names::Below(folder) => path.starts_with(folder),
                Names::HiddenIn(folder) => {
                    use std::os::unix::ffi::OsStrExt;
                    let prefix = crate::files::file_io::TMP_PREFIX.as_bytes();
                    path.parent() == Some(folder.as_path())
                        && (path.file_name()).is_some_and(|n| n.as_bytes().starts_with(prefix))
                }
                Names::Everywhere => true,
            }
    }
}

/// The names whose calls a rule of a simulated share answers.
#[derive(Debug)]
enum Names {
    /// These names only.
    These(Vec<std::path::PathBuf>),
    /// Every name in this folder, the folder itself among them.
    Below(std::path::PathBuf),
    /// The names in this folder that Glimt hides a file under (`file_io::tmp_path`), which a
    /// test cannot name ahead, as they hold a count of their own.
    HiddenIn(std::path::PathBuf),
    /// Every name in the share's folder, the folder itself among them.
    Everywhere,
}

impl Names {
    /// Returns the names `names` alone.
    fn these(names: &[&std::path::Path]) -> Names {
        Names::These(names.iter().map(|&name| name.into()).collect())
    }
}

/// What a rule of a simulated share answers to the calls on its names. Each error number is the
/// test's own.
#[derive(Debug)]
enum Answer {
    /// The looks fail with this error number, and the folders of the names cannot be read.
    LooksFail(i32),
    /// The next look fails with this error number, and the rule is spent.
    OneLookFails(i32),
    /// The look by which two names are told one file or two fails with this error number.
    SameFileLookFails(i32),
    /// The opens to read the file fail with this error number.
    OpensFail(i32),
    /// The opens to lock the file fail with this error number.
    LockOpensFail(i32),
    /// A step from the name is done, and then answers this error number.
    LosesAnswers(i32),
    /// The unlink fails with this error number, and the name stays.
    UnlinkFails(i32),
    /// The replace's rename to the name fails with this error number.
    ReplaceFails(i32),
    /// The replace's rename copies the new version to the name, and then fails with this error
    /// number.
    ReplaceCopiesThenFails(i32),
    /// A hard link is made, and then answers AlreadyExists.
    LinkAnswersExists,
    /// The listing of the folder fails with this error number, while looks answer.
    ListingFails(i32),
    /// A rename in one step that never replaces a file is not supported.
    NoRenameInOneStep,
    /// A hard link is not supported.
    NoLinks,
    /// A hard link fails with this error number.
    LinkFails(i32),
    /// A look at the name finds an entry though the folder lists none, as a stale name in the
    /// kernel's cache does.
    StaleName,
    /// The file system ignores case: the probe of its renames finds so, and a look at a name
    /// finds the entry spelt another way (`simulated_share_spelling`).
    FoldsCase,
    /// A move crosses to another file system.
    MovesCrossDevices,
    /// The sync of a folder fails with this error number.
    SyncFails(i32),
    /// The names are on an NFS mount.
    MountedAsNfs,
    /// An empty file removed comes back (`simulated_share_uploads_late`).
    UploadsUnwrittenLate,
    /// The work is done once at the moment of the call, as another program would act then.
    Runs(RawCall, Option<Work>),
    /// The look at a file picked gives no answer while the rule stands.
    StallsThePick,
}

impl Answer {
    /// Returns whether this is the share's answer to the call `call` before the disk gets it.
    fn is_before(&self, call: &RawCall) -> bool {
        if let Answer::Runs(at, work) = self {
            return at == call && work.is_some();
        }
        matches!(
            (self, call),
            (Answer::LooksFail(_), RawCall::Look | RawCall::ReadFolder)
                | (Answer::ListingFails(_), RawCall::ReadFolder)
                | (Answer::OneLookFails(_), RawCall::Look)
                | (Answer::SameFileLookFails(_), RawCall::LookToTellOneFile)
                | (Answer::OpensFail(_), RawCall::Open)
                | (Answer::LockOpensFail(_), RawCall::OpenToLock)
                | (Answer::UnlinkFails(_), RawCall::Unlink)
                | (Answer::ReplaceFails(_), RawCall::Replace)
                | (Answer::NoRenameInOneStep, RawCall::RenameInOneStep)
                | (Answer::NoLinks, RawCall::Link)
                | (Answer::LinkFails(_), RawCall::Link)
                | (Answer::MovesCrossDevices, RawCall::Move)
                | (Answer::SyncFails(_), RawCall::SyncFolder)
                | (Answer::StallsThePick, RawCall::LookAtPicked)
        )
    }

    /// Returns whether this is the share's answer to the call `call` after the disk did it.
    fn is_after(&self, call: &RawCall) -> bool {
        matches!(
            (self, call),
            (
                Answer::LosesAnswers(_),
                RawCall::RenameInOneStep | RawCall::Replace | RawCall::Remove
            ) | (Answer::LinkAnswersExists, RawCall::Link)
        )
    }
}

/// What a rule of a simulated share does once at the moment of a call, given the name called.
struct Work(Box<dyn FnOnce(&std::path::Path) + Send>);

impl std::fmt::Debug for Work {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Work")
    }
}

/// What the job of a case does with the photos it takes (`KilledJob`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CaseJob {
    Move,
    Copy,
    UndoOfAMove,
    RenameMany,
    /// A delete for good of the photos picked, with their sidecars.
    DeleteForGood,
    /// A Move to Trash of the photos picked, with their sidecars, into the tests' own trash.
    MoveToTrash,
    /// The Undo of a Move to Trash, which puts the photos picked back out of the tests' own
    /// trash with their sidecars, where the case puts them when it is made (`Case::make`).
    UndoFromTheTrash,
}

impl CaseJob {
    /// Whether a sudden end of the job may leave the marks of a photo it moved, and a sidecar
    /// that had not followed yet, at the photo's old name: a Move, a Move to Trash and their
    /// Undos keep no log, so the next start puts neither right (docs/adr/0011). The photo and the
    /// sidecar are still never lost.
    fn may_leave_marks_and_sidecars_behind(self) -> bool {
        matches!(
            self,
            CaseJob::Move | CaseJob::UndoOfAMove | CaseJob::MoveToTrash | CaseJob::UndoFromTheTrash
        )
    }

    /// Whether a sudden end of the job may leave the marks of a photo at a name it left: the
    /// jobs of `may_leave_marks_and_sidecars_behind`, and a Delete for good, whose log keeps only
    /// the sidecars it put aside (docs/adr/0011).
    fn may_leave_marks_behind(self) -> bool {
        self.may_leave_marks_and_sidecars_behind() || self == CaseJob::DeleteForGood
    }

    /// Whether a sidecar of the job may stay at its own name when its photo is gone: the jobs of
    /// `may_leave_marks_and_sidecars_behind`, and a Delete for good, whose next start gives a
    /// sidecar put aside back beside its name when the step's photo is gone without its `done`,
    /// as nothing on disk tells that from a photo moved away by another program. It is still never
    /// lost nor left under its hidden name.
    fn may_leave_a_sidecar_at_its_name(self) -> bool {
        self.may_leave_marks_and_sidecars_behind() || self == CaseJob::DeleteForGood
    }

    /// Whether the job moves files into the tests' own trash or out of it, so that a file of
    /// the case may be there instead of in the case's folder.
    fn is_a_trash_job(self) -> bool {
        matches!(self, CaseJob::MoveToTrash | CaseJob::UndoFromTheTrash)
    }
}

/// The disk that the folder of a case plays, through the rules of its simulated share, both in
/// the child process that does the job and at the next start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CaseDisk {
    /// A local disk, which renames a file in one step.
    Local,
    /// A file system without a rename in one step that never replaces a file. It renames by a
    /// hard link and an unlink, as FAT, NTFS or exFAT through FUSE and NFS do.
    NoRenameInOneStep,
    /// Another disk than the one the photos come from, so that a move is a copy and an unlink.
    AnotherDisk,
    /// A file system that ignores case, as FAT and rclone with --vfs-case-insensitive do.
    FoldsCase,
}

impl CaseDisk {
    /// Gives the share `share` the rules of this disk.
    fn put_under(self, share: &SimulatedShare) {
        match self {
            CaseDisk::Local => {}
            CaseDisk::NoRenameInOneStep => share.cannot_rename_in_one_step(),
            CaseDisk::AnotherDisk => share.moves_cross_devices(),
            CaseDisk::FoldsCase => share.folds_case(),
        }
    }
}

/// What a file of a case is to the job.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum CaseFileIs {
    /// A photo.
    Photo,
    /// A sidecar of these photos, by the names they were made at: Glimt's own of one photo, or
    /// Adobe's of the RAW files of one name stem, which it must stay beside.
    Sidecar(Vec<std::path::PathBuf>),
    /// A file that the job does not take, such as one at a name that a photo would go to.
    Other,
}

/// A file of a case: the name it was made at, what it is, and its marks and stars, which no
/// other file of the case has. It holds the text of the name it was made at, by which it is
/// found wherever a job left it.
#[derive(Clone, Debug)]
pub(crate) struct CaseFile {
    pub(crate) path: std::path::PathBuf,
    pub(crate) is: CaseFileIs,
    pub(crate) marks: (u8, u8),
}

/// Where the photos that the job of a case takes go.
#[derive(Clone, Debug)]
pub(crate) enum CaseTo {
    /// Into this folder, for a Move or a Copy.
    Folder(std::path::PathBuf),
    /// To these names, one for each photo picked, for Rename Many and the Undo of a Move.
    Names(Vec<std::path::PathBuf>),
    /// Nowhere, for a delete.
    Nowhere,
}

/// A folder of photos, their sidecars and other files that a test makes for a job it kills in a
/// child process (`KilledJob`), with the photos that the job takes, where they go, and the disk.
#[derive(Clone, Debug)]
pub(crate) struct Case {
    pub(crate) dir: std::path::PathBuf,
    pub(crate) files: Vec<CaseFile>,
    pub(crate) picked: Vec<std::path::PathBuf>,
    pub(crate) to: CaseTo,
    pub(crate) job: CaseJob,
    pub(crate) disk: CaseDisk,
}

impl Case {
    /// Returns the folder where the job of the case keeps its log or plan.
    pub(crate) fn logs(&self) -> std::path::PathBuf {
        self.dir.join(CASE_LOGS)
    }

    /// Returns the marks and stars of the files of the case, by the names they were made at.
    pub(crate) fn marks(&self) -> std::collections::HashMap<std::path::PathBuf, (u8, u8)> {
        (self.files.iter())
            .filter(|file| file.marks != (0, 0))
            .map(|file| (file.path.clone(), file.marks))
            .collect()
    }

    /// Returns the case that `seed` makes in the folder `dir` for `job`, as a property test
    /// takes it. It has one to five photos, of names and extensions in either case, each with
    /// Glimt's own sidecar or not, among them RAW files of one name stem or two (`IMG_1.CR2`,
    /// `img_1.NEF`) with Adobe's sidecar of their stem or not, and JPEGs beside them. A random
    /// choice of the photos is picked, in a random order. A Move, a Copy and the Undo of a Move
    /// find other files at some of the names they would take, and the photos of a Rename Many get
    /// names of their own, take each other's or the next one's, or one that another photo has.
    /// The disk is local, or one that renames by a link and an unlink, and for a Move or its Undo
    /// another disk too. Each photo and other file has marks of its own.
    pub(crate) fn generated(dir: &std::path::Path, seed: u64, job: CaseJob) -> Case {
        let mut random = Seeded::new(seed);
        let disks = [
            CaseDisk::Local,
            CaseDisk::NoRenameInOneStep,
            CaseDisk::AnotherDisk,
        ];
        let disks = match job {
            CaseJob::Move | CaseJob::UndoOfAMove => &disks[..],
            CaseJob::Copy
            | CaseJob::RenameMany
            | CaseJob::DeleteForGood
            | CaseJob::MoveToTrash
            | CaseJob::UndoFromTheTrash => &disks[..2],
        };
        let disk = disks[random.below(disks.len())];
        let (there, other) = match job {
            CaseJob::UndoOfAMove => (dir.join("to"), dir.join("from")),
            CaseJob::RenameMany
            | CaseJob::DeleteForGood
            | CaseJob::MoveToTrash
            | CaseJob::UndoFromTheTrash => (dir.join("photos"), dir.join("photos")),
            CaseJob::Move | CaseJob::Copy => (dir.join("from"), dir.join("to")),
        };
        let mut files = generated_photos(&mut random, &there);
        let photos: Vec<std::path::PathBuf> = (files.iter())
            .filter(|file| file.is == CaseFileIs::Photo)
            .map(|file| file.path.clone())
            .collect();
        let mut picked = photos.clone();
        // A random order: each place takes the photo of a place at or after it.
        for k in 0..picked.len() {
            let other = k + random.below(picked.len() - k);
            picked.swap(k, other);
        }
        picked.truncate(1 + random.below(picked.len()));
        if matches!(job, CaseJob::Move | CaseJob::Copy | CaseJob::UndoOfAMove) {
            for photo in &picked {
                let own = crate::metadata::xmp::sidecar(photo);
                let has_own = files.iter().any(|file| file.path == own);
                let taken = match random.below(4) {
                    0 => Some(other.join(photo.file_name().unwrap())),
                    1 if has_own => Some(other.join(own.file_name().unwrap())),
                    _ => None,
                };
                files.extend(taken.map(|path| CaseFile {
                    path,
                    is: CaseFileIs::Other,
                    marks: (0, 0),
                }));
            }
        }
        for (k, file) in files.iter_mut().enumerate() {
            if file.is != CaseFileIs::Photo && file.is != CaseFileIs::Other {
                continue;
            }
            file.marks = ((k + 1) as u8, (k % 6) as u8);
        }
        let to = match job {
            CaseJob::RenameMany => CaseTo::Names(new_names(&mut random, &picked, &photos)),
            CaseJob::UndoOfAMove => CaseTo::Names(
                picked
                    .iter()
                    .map(|p| other.join(p.file_name().unwrap()))
                    .collect(),
            ),
            CaseJob::Move | CaseJob::Copy => CaseTo::Folder(other),
            CaseJob::DeleteForGood | CaseJob::MoveToTrash | CaseJob::UndoFromTheTrash => {
                CaseTo::Nowhere
            }
        };
        Case {
            dir: dir.to_path_buf(),
            files,
            picked,
            to,
            job,
            disk,
        }
    }

    /// Makes the folder of the case anew, with its files, the folder they go to and the folder
    /// of its logs. For an Undo from the trash, the photos picked and their sidecars are then
    /// moved into the tests' own trash, as a Move to Trash leaves them.
    fn make(&self) {
        // Not told: a folder is there only when an earlier run left one.
        let _ = std::fs::remove_dir_all(&self.dir);
        std::fs::create_dir_all(self.logs()).unwrap();
        if let CaseTo::Folder(folder) = &self.to {
            std::fs::create_dir_all(folder).unwrap();
        }
        for file in &self.files {
            std::fs::create_dir_all(file.path.parent().unwrap()).unwrap();
            std::fs::write(&file.path, file.path.as_os_str().as_encoded_bytes()).unwrap();
        }
        if self.job == CaseJob::UndoFromTheTrash {
            let going: Vec<std::path::PathBuf> = (self.files.iter())
                .filter(|file| match &file.is {
                    CaseFileIs::Photo => self.picked.contains(&file.path),
                    CaseFileIs::Sidecar(photos) => photos.iter().all(|p| self.picked.contains(p)),
                    CaseFileIs::Other => false,
                })
                .map(|file| file.path.clone())
                .collect();
            let picked = crate::files::file_io::PickedFiles::new(going.clone());
            let (_, picked) = picked.wait_for_fingerprints();
            let checked: Vec<_> = (going.iter())
                .map(|path| picked.still_the_one_picked(path).unwrap())
                .collect();
            let failed = crate::files::trash::trash(&checked);
            assert!(failed.is_empty(), "not trashed: {:?}", failed.len());
        }
    }
}

/// What the next start did with what a killed job left (`KilledJob::start`).
#[derive(Debug, Default)]
pub(crate) struct Started {
    /// The renames whose marks and stars the window then follows, as (old name, new name).
    pub(crate) followed: Vec<(std::path::PathBuf, std::path::PathBuf)>,
    pub(crate) names: NamesAfterTheStart,
}

/// Whether the next start after a kill put every name right, or left the names of a Rename
/// Many as they are (`journal::leave_names`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum NamesAfterTheStart {
    #[default]
    PutRight,
    /// A sidecar may then be apart from its photo, and a photo under a hidden name, as the user
    /// is offered this only with the list of those files to rename by hand
    /// (`journal::names_left`).
    LeftAsTheyAre,
}

/// What became of the job of a child process that a test ran to kill it (`run_killed_at`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ChildRun {
    /// The share killed it at its moment.
    Killed,
    /// The job ended before that moment came.
    Ended,
}

/// How the process of a job is stopped at one of its moments (`KilledJob::killed_at`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Stop {
    /// A kill alone, after which every change that the job made stays.
    Kill,
    /// A kill and a power cut, after which the changes of names stay that the first says, and
    /// the bytes of the job logs that the second says.
    PowerCut(KeptNames, KeptBytes),
}

/// Which changes of names a power cut leaves (`Stop::PowerCut`). A rename is one step, so a
/// power cut leaves the file under its old name or its new one, never both and never neither.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum KeptNames {
    /// Every change, as when the disk wrote each one before the power cut on its own.
    All,
    /// The changes up to the last sync of any folder, which on a disk with one journal (ext4,
    /// xfs) makes every change before it lasting, and none after it.
    UpToTheLastSync,
    /// The changes up to a moment between the last sync and the kill, picked by this number.
    UpToAMoment(u64),
    /// Only the changes each of whose folders was synced after it, as on a disk where a sync
    /// makes only its own folder lasting (`MomentsNoted::names_synced_in_each_folder`).
    SyncedInEachFolder,
}

/// Which bytes of the job logs a power cut leaves (`Stop::PowerCut`). A log's bytes that were
/// synced stay, and those written after its last sync may go, whatever became of the names.
/// A copy's bytes are synced before the copy takes its name (`file_io::copy_into`), so they
/// stay.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum KeptBytes {
    /// Only the bytes that were synced.
    Synced,
    /// The bytes that were synced, and those after them up to a length picked by this number.
    UpToALength(u64),
}

/// Numbers from a seed, for the cases of a property test (`Case::generated`) and the broken
/// inputs of a parser's test (`broken`): a xorshift, which always gives the same numbers for a
/// seed, so that a failure comes again.
pub(crate) struct Seeded(u64);

impl Seeded {
    /// Returns the numbers of `seed`. A seed of 0, which a xorshift keeps at 0, gives those of
    /// another seed.
    pub(crate) fn new(seed: u64) -> Seeded {
        Seeded(if seed == 0 {
            0x9e37_79b9_7f4a_7c15
        } else {
            seed
        })
    }

    /// Returns the next number.
    pub(crate) fn number(&mut self) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as usize
    }

    /// Returns the next number below `n`, which is more than 0.
    pub(crate) fn below(&mut self, n: usize) -> usize {
        self.number() % n
    }

    /// Returns whether a chance of one in `n` came up.
    pub(crate) fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
}

/// How a test plays a job that the share over the folder of its case kills in a child process
/// (`SimulatedShare::kills_at`), and the next start in its own process after the kill.
pub(crate) struct KilledJob<'a> {
    /// A name of the test's own, for the folders of its cases.
    pub(crate) name: &'a str,
    /// Returns the case that a seed makes in a folder.
    pub(crate) case: &'a dyn Fn(&std::path::Path, u64) -> Case,
    /// Does the job on the case: in the child process that is killed, or in the test's own
    /// process to count its moments.
    pub(crate) job: &'a dyn Fn(&Case),
    /// Does what the next start does with what the job left, given the case and its seed.
    pub(crate) start: &'a dyn Fn(&Case, u64) -> Started,
}

impl KilledJob<'_> {
    /// Stops the job of the case of each of `seeds` at each of its moments, and once after its
    /// end, each time in a child process, in each of the ways that `stops` gives for the moment
    /// and the number of moments of the job. After each stop, it checks what must hold once the
    /// next start has put things right (`killed_at`). In the child process, it does the job alone
    /// (`is_done_in_a_child`).
    pub(crate) fn at_every_moment(&self, seeds: &[u64], stops: &dyn Fn(usize, usize) -> Vec<Stop>) {
        if self.is_done_in_a_child() {
            return;
        }
        for &seed in seeds {
            let moments = self.moments_of(seed);
            for at in 1..=moments + 1 {
                for stop in stops(at, moments) {
                    self.killed_at(seed, at, stop);
                }
            }
        }
    }

    /// Does the job, killed at the moment its test asked for, when this process is a child that
    /// a test runs to kill it (`run_killed_at`). Returns whether it is such a child.
    pub(crate) fn is_done_in_a_child(&self) -> bool {
        let Some((dir, seed, at, notes_moments)) = child_case() else {
            return false;
        };
        let case = (self.case)(&dir, seed);
        let share = SimulatedShare::over(&case.dir);
        case.disk.put_under(&share);
        share.kills_at(at);
        if notes_moments {
            share.notes_each_moment(&beside(&dir, "moments"), &beside(&dir, "kept"));
        }
        (self.job)(&case);
        // A rule of the disk that this job never reached tested nothing, and fails nothing.
        share.take_rules_not_reached();
        std::fs::write(beside(&dir, "mark"), ENDED_MARK).unwrap();
        true
    }

    /// Returns how many moments the job of the case of `seed` passes through
    /// (`SimulatedShare::kills_at`), done in this process on a folder of its own.
    pub(crate) fn moments_of(&self, seed: u64) -> usize {
        let dir = self.folder(seed, 0);
        let case = (self.case)(&dir, seed);
        case.make();
        let share = SimulatedShare::over(&dir);
        case.disk.put_under(&share);
        share.kills_at(usize::MAX);
        (self.job)(&case);
        let moments = share.moments_counted();
        share.take_rules_not_reached();
        drop(share);
        std::fs::remove_dir_all(&dir).unwrap();
        moments
    }

    /// Stops the job of the case of each seed of `case_seeds(cases)` once, in a child process,
    /// at the moment and in the way that `pick` gives for the seed and the job's number of
    /// moments, or not at all when it gives none. After the stop, it checks what must hold once
    /// the next start has put things right (`killed_at`). In the child process, it does the job
    /// alone (`is_done_in_a_child`).
    pub(crate) fn at_random_moments(
        &self,
        cases: u64,
        pick: &dyn Fn(u64, usize) -> Option<(usize, Stop)>,
    ) {
        if self.is_done_in_a_child() {
            return;
        }
        for seed in case_seeds(cases) {
            if let Some((at, stop)) = pick(seed, self.moments_of(seed)) {
                let again = format!("; GLIMT_FUZZ=1 GLIMT_FUZZ_SEED={seed} runs it again");
                self.stopped_at(seed, (at, stop), &again);
            }
        }
    }

    /// Kills the job of the case of `seed` at its moment `at` in a child process
    /// (`run_killed_at`), or lets it end when it has fewer moments, and plays a power cut then
    /// when `stop` says so. Then plays the next start, and checks that every file and its marks
    /// were put right (`assert_put_right`), and that a second start finds nothing more to do and
    /// changes nothing.
    pub(crate) fn killed_at(&self, seed: u64, at: usize, stop: Stop) {
        self.stopped_at(seed, (at, stop), "");
    }

    /// Stops the job of the case of `seed` as `killed_at` does, and adds `again` to what a
    /// failure tells, how to run the case again.
    fn stopped_at(&self, seed: u64, (at, stop): (usize, Stop), again: &str) {
        let dir = self.folder(seed, at);
        let case = (self.case)(&dir, seed);
        case.make();
        let run = run_killed_at(&dir, seed, (at, stop != Stop::Kill));
        let when = format!(
            "{}, the case of seed {seed} at moment {at} ({run:?}, {stop:?}){again}",
            self.name
        );
        if let Stop::PowerCut(names, bytes) = stop {
            let mut noted = MomentsNoted::read(&beside(&dir, "moments"));
            // A job that ended made its last changes after its last moment.
            if run == ChildRun::Ended {
                noted.add_the_names_now(&dir);
            }
            put_names_back(&dir, &noted, (names, bytes));
        }
        let share = SimulatedShare::over(&dir);
        case.disk.put_under(&share);
        let started = (self.start)(&case, seed);
        let marks = marks_followed(&case.marks(), &started.followed);
        assert_put_right(&case, (&marks, started.names), &when);
        // Every look of the start was answered, so it was sure of each log and removed it.
        let logs = std::fs::read_dir(case.logs())
            .unwrap()
            .map(|entry| entry.unwrap().path());
        let logs: Vec<_> = logs.filter(|path| !path.is_dir()).collect();
        assert!(logs.is_empty(), "{when}: the start left the logs {logs:?}");
        let left = disk_state(&dir);
        let again = (self.start)(&case, seed).followed;
        assert!(
            again.is_empty(),
            "{when}: a second start followed {again:?}"
        );
        assert_eq!(
            disk_state(&dir),
            left,
            "{when}: a second start changed the disk"
        );
        share.take_rules_not_reached();
        drop(share);
        std::fs::remove_dir_all(&dir).unwrap();
        take_out_of_the_tests_trash(&dir);
        // Not told: the notes are there only after a power cut.
        let _ = std::fs::remove_file(beside(&dir, "moments"));
        // Not told: the names kept are there only after a power cut.
        let _ = std::fs::remove_dir_all(beside(&dir, "kept"));
        std::fs::remove_file(beside(&dir, "mark")).unwrap();
    }

    /// Returns the folder of the case of `seed` killed at the moment `at`, of this test alone.
    fn folder(&self, seed: u64, at: usize) -> std::path::PathBuf {
        let (name, id) = (self.name, std::process::id());
        std::env::temp_dir().join(format!("glimt-test-killed-{name}-{id}-{seed}-{at}"))
    }
}

/// A folder of a test's own in the temporary folder. It is there from the start, and goes with
/// all it holds when the value is dropped, also when the test fails.
#[derive(Debug)]
pub(crate) struct TempDir(std::path::PathBuf);

impl std::ops::Deref for TempDir {
    type Target = std::path::PathBuf;
    fn deref(&self) -> &std::path::PathBuf {
        &self.0
    }
}

impl AsRef<std::path::Path> for TempDir {
    fn as_ref(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // Not told: a test may have removed it itself.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An `App` for a test, on folder `dir`, listed: its own settings, no remote control,
/// nothing kept in the user's files (no recent list, thumbnails or last folder; marks are
/// not written in tests). The window's logic without a window. The settings that the whole
/// process shares are held to read them for the rest of the test (`SHARED_SETTINGS`).
pub(crate) fn app_on(dir: &std::path::Path) -> (crate::App, eframe::egui::Context) {
    let (mut app, ctx) = app_starting_on(dir, test_config());
    app.receive_listing(&ctx, std::time::Duration::from_secs(5));
    // The start's search for jobs cut short counts as work until its answer is taken, which
    // the window's first frame does, so a test reads only its own work in the busy count. Its
    // last report, sent before that answer, lets go of every name it held back.
    app.file_operations.take_cut_short_found_at_start();
    app.receive_operation_report(&ctx);
    (app, ctx)
}

/// An `App` for a test as `app_on` makes it, with the settings `config`, just started on folder
/// `dir`: its look-up and listing still run in the background.
pub(crate) fn app_starting_on(
    dir: &std::path::Path,
    config: crate::files::config::Config,
) -> (crate::App, eframe::egui::Context) {
    let ctx = eframe::egui::Context::default();
    let start = crate::cli::Start::default();
    // A new window sets the shared settings as they are, and empties the colour transforms that
    // a test which changes them may be looking at. So no such test runs while it is made.
    read_shared_settings();
    let read = crate::ReadAtStart {
        colour_error: crate::images::colour::set_up_colour(&config),
        config,
        problems: Vec::new(),
        desktop_file_problem: None,
        old_desktop_files: Vec::new(),
        old_marks_file_left: None,
        #[cfg(feature = "marks")]
        marks: crate::metadata::marks::read_marks(),
        window_state: None,
        recent: Vec::new(),
        sort_folders: Vec::new(),
        keyword_tree: Vec::new(),
    };
    let app = crate::App::with_config(&ctx, read, Some(dir.into()), start);
    (app, ctx)
}

/// `paths` as files a write takes, none of them picked in the list, so no identity is checked.
pub(crate) fn unlisted<P: AsRef<std::path::Path>>(
    paths: impl IntoIterator<Item = P>,
) -> Vec<crate::files::file_io::ListedFile> {
    (paths.into_iter())
        .map(|p| {
            crate::files::file_io::ListedFile::not_from_the_list(
                p.as_ref().into(),
                crate::files::file_io::Unlisted::Test,
            )
        })
        .collect()
}

/// `files` with what is written to each, none of them picked in the list (`unlisted`).
pub(crate) fn unlisted_with<T>(
    files: Vec<(std::path::PathBuf, T)>,
) -> Vec<(crate::files::file_io::ListedFile, T)> {
    (files.into_iter())
        .map(|(p, t)| {
            (
                crate::files::file_io::ListedFile::not_from_the_list(
                    p,
                    crate::files::file_io::Unlisted::Test,
                ),
                t,
            )
        })
        .collect()
}

/// Makes a temporary folder that no other test has.
pub(crate) fn temp_dir() -> TempDir {
    static MADE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("glimt-test-{}-{n}", std::process::id()));
    // Not told: there is a folder here only when an earlier run with this process id left one.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    TempDir(dir)
}

/// A folder for the contract: a.png (red) and b.png (blue), each with a sidecar saying whose
/// it is, a folder sub, and a collection naming both images.
pub(crate) fn contract_folder() -> TempDir {
    let dir = temp_dir();
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    for (file, colour) in [("a", [255, 0, 0]), ("b", [0, 0, 255])] {
        let png = dir.join(format!("{file}.png"));
        image::RgbImage::from_pixel(8, 8, image::Rgb(colour))
            .save(&png)
            .unwrap();
        std::fs::write(crate::metadata::xmp::sidecar(&png), file).unwrap();
    }
    let gqv = format!(
        "#GQview collection\n\"{}\"\n\"{}\"\n",
        dir.join("a.png").to_string_lossy(),
        dir.join("b.png").to_string_lossy()
    );
    std::fs::write(dir.join("col.gqv"), gqv).unwrap();
    dir
}

/// Opens `path` as `open` does, and waits for its look-up in the background but not for its
/// listing, so a test sees the window as it is between the two.
pub(crate) fn open_now(
    app: &mut crate::App,
    ctx: &eframe::egui::Context,
    path: std::path::PathBuf,
) {
    app.open(ctx, path);
    app.receive_looked_up(ctx, std::time::Duration::from_secs(5));
}

/// Runs the window's background work until `done` holds, for at most five seconds. Returns
/// whether it held. Once it holds, what the work told is taken once more, as work tells before
/// it stops counting as work, and the window takes what was told after it looks whether work
/// runs (`answer_awaited_outcomes`). Between its looks it waits for a thread to ask for a
/// frame, as each does once it has sent its answer, or 20 ms at most, for what `done` reads
/// that no frame is asked for, such as a file.
pub(crate) fn run_background_until(
    app: &mut crate::App,
    ctx: &eframe::egui::Context,
    done: impl Fn(&crate::App) -> bool,
) -> bool {
    run_background_until_woken(app, ctx, done, std::time::Duration::from_millis(20))
}

/// `run_background_until`, waiting `at_most` between its looks when no thread asks for a frame.
fn run_background_until_woken(
    app: &mut crate::App,
    ctx: &eframe::egui::Context,
    done: impl Fn(&crate::App) -> bool,
    at_most: std::time::Duration,
) -> bool {
    use std::sync::{Arc, Condvar, Mutex};
    let asked = Arc::new((Mutex::new(0u64), Condvar::new()));
    let seen = asked.clone();
    ctx.set_repaint_observer(move |_| {
        *lock_even_if_poisoned(&seen.0) += 1;
        seen.1.notify_all();
    });
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        app.poll_background(ctx);
        // Read after the look, whose own frames do not count, and before `done`, so a thread
        // that changes what `done` reads and then asks for a frame is never missed.
        let before = *lock_even_if_poisoned(&asked.0);
        if done(app) {
            app.poll_background(ctx);
            return true;
        }
        let left = end.saturating_duration_since(std::time::Instant::now());
        let count = lock_even_if_poisoned(&asked.0);
        // A poisoned lock only means a panic elsewhere: the count is read again either way.
        drop((asked.1).wait_timeout_while(count, left.min(at_most), |n| *n == before));
        // The last wait ends it, as the last of the 250 sleeps did before.
        if std::time::Instant::now() >= end {
            return false;
        }
    }
}

/// Draws a frame with `events`, and returns each text drawn with its place.
pub(crate) fn texts_drawn(
    ctx: &eframe::egui::Context,
    events: Vec<eframe::egui::Event>,
    draw: impl FnMut(&mut eframe::egui::Ui),
) -> Vec<(String, eframe::egui::Rect)> {
    use eframe::egui::{RawInput, Shape};
    let input = RawInput {
        events,
        ..Default::default()
    };
    let output = ctx.run_ui(input, draw);
    let mut texts = Vec::new();
    let mut shapes: Vec<_> = output.shapes.into_iter().map(|c| c.shape).collect();
    while let Some(shape) = shapes.pop() {
        match shape {
            Shape::Vec(more) => shapes.extend(more),
            Shape::Text(t) => texts.push((t.galley.text().to_owned(), t.visual_bounding_rect())),
            _ => {}
        }
    }
    texts
}

/// Returns the middle of the text among `texts` that starts with `start`.
pub(crate) fn middle_of(texts: &[(String, eframe::egui::Rect)], start: &str) -> eframe::egui::Pos2 {
    let found = texts.iter().find(|(t, _)| t.starts_with(start));
    let Some((_, place)) = found else {
        panic!("no {start:?} drawn: {texts:?}");
    };
    place.center()
}

/// Returns the events of a click at `at`.
pub(crate) fn click_at(at: eframe::egui::Pos2) -> Vec<eframe::egui::Event> {
    use eframe::egui::{Event, PointerButton};
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    vec![Event::PointerMoved(at), button(true), button(false)]
}

/// Answers the raw call `call` on the name `path` as the simulated share over its folder does,
/// before the disk: with the error of a rule of the share that answers that call on that name.
/// A look is counted. Returns `Ok(())` when no share is over `path`, or when no rule answers the
/// call, and the disk is then asked.
pub(crate) fn simulated_share_before(call: RawCall, path: &std::path::Path) -> std::io::Result<()> {
    let mut shares = lock_even_if_poisoned(&SHARES);
    let Some(share) = shares.iter_mut().find(|share| path.starts_with(&share.dir)) else {
        return Ok(());
    };
    if matches!(call, RawCall::Look) {
        share.looks += 1;
    }
    if call.changes_names() {
        share.count_moment(Some(&call), path);
    }
    let answering =
        (share.rules.iter_mut()).find(|rule| rule.holds_for(path) && rule.answer.is_before(&call));
    let Some(rule) = answering else {
        return Ok(());
    };
    rule.hits += 1;
    let failed = |errno: i32| Err(std::io::Error::from_raw_os_error(errno));
    match &mut rule.answer {
        Answer::NoRenameInOneStep | Answer::NoLinks => Err(std::io::ErrorKind::Unsupported.into()),
        Answer::MovesCrossDevices => Err(std::io::ErrorKind::CrossesDevices.into()),
        Answer::StallsThePick => Err(std::io::ErrorKind::WouldBlock.into()),
        // Spent: a `Runs` without work answers no call.
        Answer::OneLookFails(errno) => {
            let errno = *errno;
            rule.answer = Answer::Runs(RawCall::Look, None);
            failed(errno)
        }
        // The work runs without the lock, as it may call on the share's names itself.
        Answer::Runs(_, work) => {
            let work = work.take();
            drop(shares);
            if let Some(Work(work)) = work {
                work(path);
            }
            Ok(())
        }
        Answer::LooksFail(errno)
        | Answer::SameFileLookFails(errno)
        | Answer::OpensFail(errno)
        | Answer::LockOpensFail(errno)
        | Answer::LosesAnswers(errno)
        | Answer::UnlinkFails(errno)
        | Answer::ReplaceFails(errno)
        | Answer::LinkFails(errno)
        | Answer::ListingFails(errno)
        | Answer::SyncFails(errno) => failed(*errno),
        Answer::ReplaceCopiesThenFails(_)
        | Answer::LinkAnswersExists
        | Answer::MountedAsNfs
        | Answer::UploadsUnwrittenLate
        | Answer::StaleName
        | Answer::FoldsCase => Ok(()),
    }
}

/// Answers the rename by which a replace gives the new version `new_version` the name `path`, as
/// the simulated share over its folder does before the disk: with the error of a rule that fails
/// it, after a copy of the new version to the name when the rule renames by a copy
/// (`SimulatedShare::replace_copies_then_fails`). Returns `Ok(())` when no rule answers it. The
/// copy is made here alone, so that no look reaches a change on the disk.
pub(crate) fn simulated_share_before_replace(
    new_version: &std::path::Path,
    path: &std::path::Path,
) -> std::io::Result<()> {
    let copies_then_fails = {
        let mut shares = lock_even_if_poisoned(&SHARES);
        let share = shares.iter_mut().find(|share| path.starts_with(&share.dir));
        let rule = share.and_then(|share| {
            (share.rules.iter_mut()).find(|rule| {
                rule.holds_for(path) && matches!(rule.answer, Answer::ReplaceCopiesThenFails(_))
            })
        });
        match rule {
            Some(Rule {
                answer: Answer::ReplaceCopiesThenFails(errno),
                hits,
                ..
            }) => {
                *hits += 1;
                Some(*errno)
            }
            _ => None,
        }
    };
    let Some(errno) = copies_then_fails else {
        return simulated_share_before(RawCall::Replace, path);
    };
    copy_as_a_rename_by_copy(new_version, path)?;
    Err(std::io::Error::from_raw_os_error(errno))
}

/// Answers the raw call `call` on the name `path`, which the disk answered with `result`, as the
/// simulated share over its folder does after the disk: a step done is told to the share
/// (`simulated_share_after_step`), and a rule of the share may then lose its answer. Returns
/// `result` when no rule answers the call after the disk.
pub(crate) fn simulated_share_after(
    call: RawCall,
    path: &std::path::Path,
    result: std::io::Result<()>,
) -> std::io::Result<()> {
    // A link is no step of its own: the rename it is a part of is told when it ends.
    if !matches!(call, RawCall::Link) {
        tell_step_done(path, &result);
    }
    let mut shares = lock_even_if_poisoned(&SHARES);
    let Some(share) = shares.iter_mut().find(|share| path.starts_with(&share.dir)) else {
        return result;
    };
    share.count_moment(None, path);
    result?;
    let answering =
        (share.rules.iter_mut()).find(|rule| rule.holds_for(path) && rule.answer.is_after(&call));
    let Some(rule) = answering else {
        return Ok(());
    };
    rule.hits += 1;
    match rule.answer {
        Answer::LosesAnswers(errno) => Err(std::io::Error::from_raw_os_error(errno)),
        _ => Err(std::io::ErrorKind::AlreadyExists.into()),
    }
}

/// Returns what the probe of renames finds on the file system that the simulated share over
/// `path` plays (`file_io::rename_facts`): whether it renames in one step never over a file,
/// whether it links, and whether it ignores case, from its rules, each of which counts as
/// reached. Links are asked only without the rename in one step, as the probe asks them.
/// Returns `None` when no share is over `path`.
pub(crate) fn simulated_share_rename_facts(path: &std::path::Path) -> Option<(bool, bool, bool)> {
    let mut shares = lock_even_if_poisoned(&SHARES);
    let share = shares
        .iter_mut()
        .find(|share| path.starts_with(&share.dir))?;
    let mut has = |is: fn(&Answer) -> bool| {
        let rule = (share.rules.iter_mut()).find(|rule| rule.holds_for(path) && is(&rule.answer));
        rule.map(|rule| rule.hits += 1).is_some()
    };
    let one_step = !has(|a| matches!(a, Answer::NoRenameInOneStep));
    let links = one_step || !has(|a| matches!(a, Answer::NoLinks));
    let folds = has(|a| matches!(a, Answer::FoldsCase));
    Some((one_step, links, folds))
}

/// Returns the name at which a look at `path` finds its entry on the simulated share over it.
/// A name the share keeps stale (`SimulatedShare::keeps_a_stale_name`) finds the share's folder
/// where no entry spelt another way answers first. Where the share ignores case
/// (`SimulatedShare::folds_case`), each part of the name below the share's folder that its
/// folder does not list as it is spelt finds the one entry there spelt another way, as a look on
/// FAT or rclone with --vfs-case-insensitive does. Elsewhere, and where no entry folds to the
/// part, it is `path` itself.
pub(crate) fn simulated_share_spelling(path: &std::path::Path) -> std::path::PathBuf {
    let mut shares = lock_even_if_poisoned(&SHARES);
    // A stale name answers only until an entry of that spelling is there.
    let is_listed = || {
        let entries = path.parent().and_then(|d| std::fs::read_dir(d).ok());
        entries.is_some_and(|mut entries| {
            entries.any(|e| e.is_ok_and(|e| Some(e.file_name().as_os_str()) == path.file_name()))
        })
    };
    let stale = (shares.iter_mut())
        .filter(|share| path.starts_with(&share.dir))
        .find_map(|share| {
            let dir = share.dir.clone();
            let rule = (share.rules.iter_mut())
                .find(|rule| rule.holds_for(path) && matches!(rule.answer, Answer::StaleName))?;
            rule.hits += 1;
            Some(dir)
        })
        .filter(|_| !is_listed());
    let folds = |share: &ShareRules| {
        (share.rules.iter())
            .any(|rule| rule.holds_for(path) && matches!(rule.answer, Answer::FoldsCase))
    };
    let folding = (shares.iter())
        .find(|share| path.starts_with(&share.dir) && folds(share))
        .map(|share| share.dir.clone());
    drop(shares);
    // The fold answers first, so that a look at a stale name while an entry spelt another way
    // is there counts as a folded look (`SimulatedShare::folded_looks_made`).
    let Some(dir) = folding else {
        return stale.unwrap_or_else(|| path.to_path_buf());
    };
    let mut at = dir.clone();
    for part in path.strip_prefix(&dir).unwrap().components() {
        let part = part.as_os_str();
        let folded = part.to_string_lossy().to_lowercase();
        let listed: Vec<std::ffi::OsString> = std::fs::read_dir(&at)
            .map(|entries| entries.flatten().map(|e| e.file_name()).collect())
            .unwrap_or_default();
        let spelt = match listed.iter().any(|name| name == part) {
            true => None,
            false => (listed.iter()).find(|name| name.to_string_lossy().to_lowercase() == folded),
        };
        at.push(spelt.map_or(part, |name| name.as_os_str()));
    }
    if at == path {
        return stale.unwrap_or(at);
    }
    let mut shares = lock_even_if_poisoned(&SHARES);
    if let Some(share) = shares.iter_mut().find(|share| share.dir == dir) {
        share.folded_looks += 1;
    }
    at
}

/// Returns the type of the mount that the simulated share over `path` gives its folder, where a
/// failed step is judged (`SimulatedShare::mounts_nfs_at`). Returns `None` when no share
/// over `path` gives one, and the mount table is then read.
pub(crate) fn simulated_share_mounted_as(path: &std::path::Path) -> Option<&'static str> {
    let mut shares = lock_even_if_poisoned(&SHARES);
    let share = shares
        .iter_mut()
        .find(|share| path.starts_with(&share.dir))?;
    let rule = (share.rules.iter_mut())
        .find(|rule| rule.holds_for(path) && matches!(rule.answer, Answer::MountedAsNfs))?;
    rule.hits += 1;
    Some("nfs")
}

/// Returns the upload that the simulated share over `path` makes after the removal of `path`,
/// Glimt's own, about to be removed: the empty file again, where the share uploads files never
/// written to late (`SimulatedShare::uploads_unwritten_files_late`) and `path` is empty. Returns
/// `None` elsewhere.
pub(crate) fn simulated_share_uploads_late(path: &std::path::Path) -> Option<impl FnOnce()> {
    let mut shares = lock_even_if_poisoned(&SHARES);
    let share = shares
        .iter_mut()
        .find(|share| path.starts_with(&share.dir))?;
    let rule = (share.rules.iter_mut())
        .find(|rule| rule.holds_for(path) && matches!(rule.answer, Answer::UploadsUnwrittenLate))?;
    rule.hits += 1;
    let is_empty = std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() == 0);
    let path = path.to_path_buf();
    is_empty.then_some(move || std::fs::write(path, "").unwrap())
}

/// Tells the simulated share over `path` the answer `result` of a step from that name, which
/// also is a moment of its kill (`SimulatedShare::kills_at`). When the step was done, the looks
/// that its rules fail after such a step fail from now on.
pub(crate) fn simulated_share_after_step(path: &std::path::Path, result: &std::io::Result<()>) {
    let mut shares = lock_even_if_poisoned(&SHARES);
    if let Some(share) = shares.iter_mut().find(|share| path.starts_with(&share.dir)) {
        share.count_moment(None, path);
    }
    drop(shares);
    tell_step_done(path, result);
}

/// Counts a moment of the kill of the simulated share over `to` (`SimulatedShare::kills_at`),
/// right before a rename from `from` to `to` and right after it, when no share is over `from`.
/// A file that comes into the share's folder from outside it, as one out of the trash, changes
/// the names there too. A share over `from` counts the rename's moments itself.
pub(crate) fn simulated_share_arriving(from: &std::path::Path, to: &std::path::Path) {
    let mut shares = lock_even_if_poisoned(&SHARES);
    if shares.iter().any(|share| from.starts_with(&share.dir)) {
        return;
    }
    if let Some(share) = shares.iter_mut().find(|share| to.starts_with(&share.dir)) {
        share.count_moment(None, to);
    }
}

/// Tells the simulated share over `path` the answer `result` of a step from that name, as
/// `simulated_share_after_step` does, without a moment of its own.
fn tell_step_done(path: &std::path::Path, result: &std::io::Result<()>) {
    if result.is_err() {
        return;
    }
    let mut shares = lock_even_if_poisoned(&SHARES);
    for share in shares
        .iter_mut()
        .filter(|share| path.starts_with(&share.dir))
    {
        (share.rules.iter_mut())
            .filter(|rule| rule.after_step.as_deref() == Some(path))
            .for_each(|rule| rule.after_step = None);
    }
}

/// Copies the new version `new_version` to the name `path` as a new file with the time of the
/// file it replaces, as a share that renames by a copy and a delete (rclone, s3fs on S3) does
/// before its delete fails.
fn copy_as_a_rename_by_copy(
    new_version: &std::path::Path,
    path: &std::path::Path,
) -> std::io::Result<()> {
    // The copy keeps the time of the file it replaced, as two versions written in one second
    // show on a mount that keeps whole seconds.
    let replaced = std::fs::symlink_metadata(path)?.modified()?;
    std::fs::remove_file(path)?;
    std::fs::copy(new_version, path)?;
    std::fs::File::options()
        .write(true)
        .open(path)?
        .set_modified(replaced)
}

/// Runs this thread's test again in a child process, as a test that runs a `KilledJob` does: on
/// the case of `seed` in the folder `dir`, made already, whose share kills the child at its
/// moment `at`, and writes each moment down for a power cut when `notes_moments` says so
/// (`SimulatedShare::notes_each_moment`). Returns whether it was killed, or its job ended
/// before that moment, as the child marks in a file beside `dir`. Fails the test when the child
/// failed otherwise.
pub(crate) fn run_killed_at(
    dir: &std::path::Path,
    seed: u64,
    (at, notes_moments): (usize, bool),
) -> ChildRun {
    // The test harness names each test's thread after the test.
    let test = std::thread::current().name().unwrap().to_owned();
    let program = std::env::current_exe().unwrap();
    let mut command = crate::files::external::stoppable_command(program.to_str().unwrap());
    command
        .args(["--exact", &test, "--nocapture", "--test-threads=1"])
        .env(CHILD_FOLDER, dir)
        .env(CHILD_SEED, seed.to_string())
        .env(CHILD_KILLED_AT, at.to_string());
    if notes_moments {
        command.env(CHILD_NOTES_MOMENTS, "yes");
    }
    let limit = std::time::Duration::from_secs(120);
    let ran = crate::files::external::run_limited(command, 1 << 20, limit);
    let mark = std::fs::read_to_string(beside(dir, "mark")).unwrap_or_default();
    match (ran, mark.as_str()) {
        (Err(_), KILLED_MARK) => ChildRun::Killed,
        (Ok(_), ENDED_MARK) => ChildRun::Ended,
        (ran, mark) => {
            let ran = ran.map(|out| String::from_utf8_lossy(&out).into_owned());
            panic!("{test} of seed {seed} at moment {at} failed in its child ({mark:?}): {ran:?}")
        }
    }
}

/// Kills this process with SIGKILL, as a logout or `kill -9` does, at the moment `at` of the
/// share over the folder `dir` (`SimulatedShare::kills_at`), and first marks so in a file beside
/// it. No `Drop` runs and nothing unwinds, and the kernel lets go of the process's locks. An
/// abort would do the same, but it writes a core file of the process, which takes long and lands
/// in the folder the process runs in.
fn kill_this_process(dir: &std::path::Path, at: usize) -> ! {
    let mark = beside(dir, "mark");
    std::fs::write(&mark, KILLED_MARK).unwrap();
    let kill = format!("kill -KILL {}", std::process::id());
    let killed = crate::files::external::command("sh")
        .args(["-c", &kill])
        .status();
    // The signal ends this process before the wait for the shell returns. A shell that could
    // not send it leaves the mark of a process not killed.
    std::fs::write(&mark, NOT_KILLED_MARK).unwrap();
    panic!("the process was not killed at moment {at}: {killed:?}");
}

/// Returns the folder, the seed and the moment of the kill of the case that a test runs this
/// process for (`run_killed_at`), and whether its share writes each moment down for a power
/// cut. Returns `None` in a test's own run.
fn child_case() -> Option<(std::path::PathBuf, u64, usize, bool)> {
    let folder = std::env::var_os(CHILD_FOLDER)?;
    let number = |name| std::env::var(name).ok()?.parse().ok();
    let notes_moments = std::env::var_os(CHILD_NOTES_MOMENTS).is_some();
    let (seed, at) = (number(CHILD_SEED)?, number(CHILD_KILLED_AT)? as usize);
    Some((folder.into(), seed, at, notes_moments))
}

/// Returns one to five photos in the folder `there` that `random` makes for a property test's
/// case (`Case::generated`), each with Glimt's own sidecar or not, and Adobe's sidecar of the RAW
/// files of each name stem, in either case, or not. The marks are left to the case.
fn generated_photos(random: &mut Seeded, there: &std::path::Path) -> Vec<CaseFile> {
    let (stems, extensions) = (
        ["a", "b", "IMG_1", "img_1"],
        ["jpg", "JPG", "png", "CR2", "cr2", "NEF", "dng"],
    );
    let mut files: Vec<CaseFile> = Vec::new();
    let file = |path: std::path::PathBuf, is| CaseFile {
        path,
        is,
        marks: (0, 0),
    };
    for _ in 0..1 + random.below(5) {
        let stem = stems[random.below(stems.len())];
        let photo = there.join(format!(
            "{stem}.{}",
            extensions[random.below(extensions.len())]
        ));
        if files.iter().any(|file| file.path == photo) {
            continue;
        }
        files.push(file(photo.clone(), CaseFileIs::Photo));
        if random.one_in(2) {
            let own = crate::metadata::xmp::sidecar(&photo);
            files.push(file(own, CaseFileIs::Sidecar(vec![photo])));
        }
    }
    // Adobe's sidecar belongs to the RAW files of its name stem in either case, but not to a
    // DNG or a JPEG.
    let is_raw = |path: &std::path::Path| {
        (path.extension())
            .is_some_and(|e| e.eq_ignore_ascii_case("cr2") || e.eq_ignore_ascii_case("nef"))
    };
    let stem = |path: &std::path::Path| path.file_stem().unwrap().to_string_lossy().to_lowercase();
    let raws: Vec<std::path::PathBuf> = (files.iter())
        .filter(|file| file.is == CaseFileIs::Photo && is_raw(&file.path))
        .map(|file| file.path.clone())
        .collect();
    let mut stems_seen = Vec::new();
    for raw in &raws {
        if stems_seen.contains(&stem(raw)) || random.one_in(2) {
            stems_seen.push(stem(raw));
            continue;
        }
        stems_seen.push(stem(raw));
        let of_stem: Vec<_> = raws
            .iter()
            .filter(|r| stem(r) == stem(raw))
            .cloned()
            .collect();
        let extension = ["xmp", "XMP"][random.below(2)];
        let name = format!("{}.{extension}", raw.file_stem().unwrap().to_string_lossy());
        files.push(file(there.join(name), CaseFileIs::Sidecar(of_stem)));
    }
    files
}

/// Returns the new names of the photos `picked` of a Rename Many that `random` picks, among the
/// photos `photos` of their folder: names of their own with their extensions, each other's
/// names in a ring, or the next one's with a name of its own for the last. Or one of them takes
/// the name of a photo not picked, which refuses the renames.
fn new_names(
    random: &mut Seeded,
    picked: &[std::path::PathBuf],
    photos: &[std::path::PathBuf],
) -> Vec<std::path::PathBuf> {
    let own = |k: usize, photo: &std::path::PathBuf| {
        let extension = photo.extension().unwrap().to_string_lossy();
        photo.with_file_name(format!("n{k}.{extension}"))
    };
    let mut names: Vec<_> = picked.iter().enumerate().map(|(k, p)| own(k, p)).collect();
    let n = picked.len();
    match random.below(4) {
        1 if n > 1 => names = (0..n).map(|k| picked[(k + 1) % n].clone()).collect(),
        2 if n > 1 => names[..n - 1].clone_from_slice(&picked[1..]),
        3 => {
            if let Some(taken) = photos.iter().find(|photo| !picked.contains(photo)) {
                names[n - 1] = taken.clone();
            }
        }
        _ => {}
    }
    names
}

/// Returns the seeds of a property test's `cases` cases, 1, 2, 3 and on. GLIMT_FUZZ=N gives N of
/// them instead, and GLIMT_FUZZ_SEED=S makes S the first, so that GLIMT_FUZZ=1
/// GLIMT_FUZZ_SEED=S runs the case of seed S alone again, as a failure says.
pub(crate) fn case_seeds(cases: u64) -> std::ops::Range<u64> {
    let number = |name| std::env::var(name).ok()?.parse::<u64>().ok();
    let first = number("GLIMT_FUZZ_SEED").unwrap_or(1);
    first..first + number("GLIMT_FUZZ").unwrap_or(cases)
}

/// Returns the file or folder named `what` beside the folder `dir` of a case, where a child
/// process killed on it marks how it ended, and writes down its moments and the names it kept
/// for a power cut.
fn beside(dir: &std::path::Path, what: &str) -> std::path::PathBuf {
    let mut name = dir.file_name().unwrap().to_owned();
    name.push(format!(".{what}"));
    dir.with_file_name(name)
}

/// Takes the files that a Move to Trash of the case in the folder `dir` put in the tests' own
/// trash out of it again, with their `.trashinfo` files, so that the runs of a test leave
/// nothing there. A file's `.trashinfo` names the folder it came from, whose name is the case's
/// own.
fn take_out_of_the_tests_trash(dir: &std::path::Path) {
    let trash = crate::files::config::host_xdg_dir("XDG_DATA_HOME", ".local/share", "Trash");
    let Some(trash) = trash else {
        return;
    };
    let Ok(infos) = std::fs::read_dir(trash.join("info")) else {
        return;
    };
    let folder = format!("/{}/", dir.file_name().unwrap().to_string_lossy());
    for info in infos.map(Result::unwrap).map(|entry| entry.path()) {
        // Not told: another test may take its own file out of the trash at the same time.
        let Ok(text) = std::fs::read_to_string(&info) else {
            continue;
        };
        if text.contains(&folder) {
            let name = info.file_stem().unwrap();
            let file = trash.join("files").join(name);
            // Not told: the start may have taken the file back out of the trash. A folder that
            // a Move Folder to Trash put there goes with what is in it.
            let _ = std::fs::remove_file(&file).or_else(|_| std::fs::remove_dir_all(&file));
            std::fs::remove_file(&info).unwrap();
        }
    }
}

/// Returns the paths in the folder `dir` that the files and folders in the tests' own trash came
/// from, as their `.trashinfo` files name them, for those whose file is in the trash.
fn in_the_tests_trash(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let trash = crate::files::config::host_xdg_dir("XDG_DATA_HOME", ".local/share", "Trash");
    let Some(infos) = trash
        .as_ref()
        .and_then(|t| std::fs::read_dir(t.join("info")).ok())
    else {
        return Vec::new();
    };
    let files = trash.unwrap().join("files");
    (infos.flatten().map(|entry| entry.path()))
        .filter(|info| std::fs::symlink_metadata(files.join(info.file_stem().unwrap())).is_ok())
        .filter_map(|info| {
            let text = std::fs::read_to_string(info).ok()?;
            let path = text.lines().find_map(|line| line.strip_prefix("Path="))?;
            let path = crate::model::collections::percent_decoded(path.as_bytes());
            Some(std::path::PathBuf::from(std::ffi::OsString::from_vec(path)))
        })
        .filter(|path| path.starts_with(dir))
        .collect()
}

/// Puts the folder `dir` of a killed job's case as a power cut leaves it after what the child
/// process `noted`: at the names that `kept` says stay (`MomentsNoted::names_after_a_power_cut`),
/// each file under the inode it had, and each job log with the bytes that `bytes` says stay. A
/// name comes back as a hard link to its inode, from a name the inode has now or from the folder
/// beside `dir` that kept a name of each file unlinked.
fn put_names_back(
    dir: &std::path::Path,
    noted: &MomentsNoted,
    (kept, bytes): (KeptNames, KeptBytes),
) {
    use std::os::unix::fs::MetadataExt;
    let names = noted.names_after_a_power_cut(kept);
    let is_log = |name: &std::path::Path| name.starts_with(CASE_LOGS);
    // A name of each file that stays is kept beside the folder while the names in it change.
    let staging = beside(dir, "staging");
    std::fs::create_dir_all(&staging).unwrap();
    let (now, kept_names) = (names_below(dir), names_below(&beside(dir, "kept")));
    let inodes: std::collections::HashMap<u64, &std::path::PathBuf> =
        (now.iter().chain(&kept_names))
            .filter(|(_, meta)| meta.is_file())
            .map(|(path, meta)| (meta.ino(), path))
            .collect();
    for (name, &(ino, is_folder)) in &names {
        if !is_folder && !is_log(name) {
            let from = inodes
                .get(&ino)
                .unwrap_or_else(|| panic!("no name of {name:?} is left"));
            // Not told: a name of this inode staged already is as good.
            let _ = std::fs::hard_link(from, staging.join(ino.to_string()));
        }
    }
    let mut stayed = std::collections::HashSet::new();
    for (path, meta) in &now {
        let name = path.strip_prefix(dir).unwrap();
        let is_a_log = meta.is_file() && is_log(name);
        if !is_a_log && names.get(name) == Some(&(meta.ino(), meta.is_dir())) {
            stayed.insert(name.to_path_buf());
            continue;
        }
        // Not told: a name in a folder removed before it went with the folder.
        let _ = match meta.is_dir() {
            true => std::fs::remove_dir_all(path),
            false => std::fs::remove_file(path),
        };
    }
    // A folder sorts before the names in it.
    for (name, &(ino, is_folder)) in names.iter().filter(|(name, _)| !stayed.contains(*name)) {
        let path = dir.join(name);
        match (is_folder, is_log(name)) {
            (true, _) => std::fs::create_dir_all(&path).unwrap(),
            (false, true) => std::fs::write(&path, noted.bytes_of_log((name, ino), bytes)).unwrap(),
            (false, false) => std::fs::hard_link(staging.join(ino.to_string()), &path).unwrap(),
        }
    }
    std::fs::remove_dir_all(&staging).unwrap();
}

/// Writes down, for the power cut that the simulated share over `path` plays, that the first
/// `length` bytes of the job log at `path` are on disk now (`SimulatedShare::notes_each_moment`).
pub(crate) fn simulated_share_synced(path: &std::path::Path, length: u64) {
    let mut shares = lock_even_if_poisoned(&SHARES);
    let Some(share) = shares.iter_mut().find(|share| path.starts_with(&share.dir)) else {
        return;
    };
    let name = path
        .strip_prefix(&share.dir)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    if let Some(notes) = share.kill.as_mut().and_then(|kill| kill.notes.as_mut()) {
        notes.write(&format!("synced\t{name}\t{length}\n"));
    }
}

/// Returns `marks` after the window followed the renames `followed`, (old name, new name), all
/// at once, as it follows the names of a swap.
pub(crate) fn marks_followed(
    marks: &std::collections::HashMap<std::path::PathBuf, (u8, u8)>,
    followed: &[(std::path::PathBuf, std::path::PathBuf)],
) -> std::collections::HashMap<std::path::PathBuf, (u8, u8)> {
    let mut after = marks.clone();
    for (from, _) in followed {
        after.remove(from);
    }
    for (from, to) in followed {
        if let Some(&moved) = marks.get(from) {
            after.insert(to.clone(), moved);
        }
    }
    after
}

/// Checks what must hold of the folder of `case` once the next start after a kill of its job has
/// put it right, with the marks and stars `marks` that the window then has. `when` says which run
/// it is. Each file of the case is still there, but one that a delete took
/// (`is_taken_by_a_delete`), or one in the tests' own trash after a job that moves files into it or
/// out of it. A Copy leaves each where it was made, and puts only whole copies in its folder. Any
/// other job leaves each under one name, or under two that are one file, or two whole copies after
/// a move to another disk cut short between its copy and its unlink. Each file's marks are at one
/// of its names (not checked for a Delete for good, `may_leave_marks_behind`), and no name holds a
/// file with the marks of another. Unless the start left the `names` of a Rename Many as they are,
/// no file is left under a hidden name of Rename Many, and each sidecar is beside one name of a
/// photo it belongs to.
pub(crate) fn assert_put_right(
    case: &Case,
    (marks, names): (
        &std::collections::HashMap<std::path::PathBuf, (u8, u8)>,
        NamesAfterTheStart,
    ),
    when: &str,
) {
    let are_put_right = names == NamesAfterTheStart::PutRight;
    let found = files_found(case, when);
    let in_trash = match case.job.is_a_trash_job() {
        true => in_the_tests_trash(&case.dir),
        false => Vec::new(),
    };
    let names_of = |k: usize| -> Vec<&(std::path::PathBuf, u64, usize)> {
        found.iter().filter(|(_, _, of)| *of == k).collect()
    };
    for (k, file) in case.files.iter().enumerate() {
        let names = names_of(k);
        let path = &file.path;
        // A file in the trash is kept there. Its marks may stay at its name (docs/adr/0011).
        if names.is_empty() && in_trash.iter().any(|at| path.starts_with(at)) {
            continue;
        }
        // A file that a delete for good took is gone. Its marks may stay at its name
        // (docs/adr/0011).
        if names.is_empty() && is_taken_by_a_delete(case, &found, k) {
            continue;
        }
        assert!(!names.is_empty(), "{when}: {path:?} is lost");
        let files: std::collections::HashSet<u64> = names.iter().map(|(_, ino, _)| *ino).collect();
        match case.job {
            CaseJob::Copy => assert!(
                names.iter().any(|(name, _, _)| name == path),
                "{when}: a Copy took {path:?} away: {names:?}"
            ),
            _ => assert!(
                files.len() == 1 || (case.disk == CaseDisk::AnotherDisk && names.len() == 2),
                "{when}: {path:?} is under {names:?}"
            ),
        }
        let hidden = crate::files::journal::HIDDEN_NAME;
        let is_hidden = |name: &std::path::Path| {
            (name.file_name().unwrap().to_string_lossy()).starts_with(hidden)
        };
        assert!(
            !are_put_right || !names.iter().any(|(name, _, _)| is_hidden(name)),
            "{when}: {path:?} is left under a hidden name: {names:?}"
        );
        if let (CaseFileIs::Sidecar(photos), true) = (&file.is, are_put_right) {
            assert_beside_its_photo(case, &found, (k, photos), when);
        }
        let has_its_marks = names
            .iter()
            .any(|(name, _, _)| marks.get(name) == Some(&file.marks));
        assert!(
            file.marks == (0, 0) || has_its_marks || case.job.may_leave_marks_behind(),
            "{when}: the marks of {path:?} are at none of its names {names:?}: {marks:?}"
        );
    }
    for (name, marked) in marks {
        let at_name = found.iter().find(|(found, _, _)| found == name);
        if let Some((_, _, k)) = at_name {
            let holds = &case.files[*k];
            assert!(
                holds.marks == *marked,
                "{when}: {name:?} holds {:?} with the marks of another file",
                holds.path
            );
        }
    }
}

/// Returns whether the file of `case` at its place `k` in `case.files` may be gone once the next
/// start after a kill of a delete has put it right: a photo that the delete took, or a sidecar
/// none of whose photos is among the files `found`, as a sidecar goes with the last of them.
fn is_taken_by_a_delete(case: &Case, found: &[(std::path::PathBuf, u64, usize)], k: usize) -> bool {
    let file = &case.files[k];
    let is_a_delete = case.job == CaseJob::DeleteForGood;
    match &file.is {
        _ if !is_a_delete => false,
        CaseFileIs::Photo => case.picked.contains(&file.path),
        CaseFileIs::Sidecar(photos) => {
            !(found.iter()).any(|(_, _, of)| photos.contains(&case.files[*of].path))
        }
        CaseFileIs::Other => false,
    }
}

/// Checks that the sidecar of `case` at its place `k` in `case.files`, of the `photos`, is beside
/// one name of one of them in what was `found`: Glimt's own sidecar at the photo's name with
/// `.xmp` added, and Adobe's in its folder with its name stem in any case. A Copy leaves the
/// sidecar where it was, beside its photo, and each copy of it is beside a copy of a photo.
fn assert_beside_its_photo(
    case: &Case,
    found: &[(std::path::PathBuf, u64, usize)],
    (k, photos): (usize, &[std::path::PathBuf]),
    when: &str,
) {
    let side = &case.files[k].path;
    let is_own = photos.len() == 1 && *side == crate::metadata::xmp::sidecar(&photos[0]);
    let stem = |p: &std::path::Path| p.file_stem().unwrap().to_string_lossy().to_lowercase();
    let is_beside = |at: &std::path::Path, photo: &std::path::Path| match is_own {
        true => at == crate::metadata::xmp::sidecar(photo),
        false => at.parent() == photo.parent() && stem(at) == stem(photo),
    };
    let photo_names: Vec<&std::path::PathBuf> = (found.iter())
        .filter(|(_, _, of)| photos.contains(&case.files[*of].path))
        .map(|(name, _, _)| name)
        .collect();
    let mut names = (found.iter().filter(|(_, _, of)| *of == k)).map(|(name, _, _)| name);
    // Adobe's sidecar of several RAW files belongs to neither while one of them stays, and
    // stays where it is (`xmp::adobe_sidecars_of`), also when Rename Many gives each a new name.
    if photos.len() > 1 && found.iter().any(|(name, _, of)| *of == k && name == side) {
        return;
    }
    match case.job {
        CaseJob::Copy => {
            let copies: Vec<&std::path::PathBuf> = (photo_names.iter())
                .filter(|photo| !photos.contains(photo))
                .copied()
                .collect();
            let sidecar_copies: Vec<&std::path::PathBuf> = names.filter(|at| *at != side).collect();
            // Each copy of the one photo that the sidecar belongs to has a copy of it beside it,
            // as the copy of a photo takes its name only after the copies of its sidecars.
            for copy in copies.iter().filter(|_| photos.len() == 1) {
                assert!(
                    sidecar_copies.iter().any(|at| is_beside(at, copy)),
                    "{when}: the copy {copy:?} of {photos:?} is without a copy of {side:?}"
                );
            }
            // A kill between the names of the copies of a photo's sidecars and the name of its
            // own copy leaves those beside the name that the copy is to take, while the copy is
            // whole under a hidden name (the maintainer's choice in 0.115).
            let hidden = hidden_copies(case);
            let is_beside_a_hidden_copy = |at: &std::path::Path| {
                (hidden.iter()).any(|(folder, photo)| {
                    photos.contains(photo)
                        && at.parent() == Some(folder.as_path())
                        && is_beside(at, &folder.join(photo.file_name().unwrap()))
                })
            };
            for at in sidecar_copies {
                assert!(
                    copies.iter().any(|photo| is_beside(at, photo)) || is_beside_a_hidden_copy(at),
                    "{when}: the copy {at:?} of {side:?} is beside no copy of {photos:?}"
                );
            }
        }
        _ => assert!(
            names.any(|at| {
                photo_names.iter().any(|photo| is_beside(at, photo))
                    || (case.job.may_leave_a_sidecar_at_its_name() && at == side)
            }),
            "{when}: {side:?} is beside none of {photos:?}: {found:?}"
        ),
    }
}

/// Returns each whole copy of a photo of `case` under a hidden name of a copy's part
/// (`file_io::TMP_PREFIX`), by its folder and the name the photo was made at.
fn hidden_copies(case: &Case) -> Vec<(std::path::PathBuf, std::path::PathBuf)> {
    let hidden = |path: &std::path::Path| {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        name.starts_with(crate::files::file_io::TMP_PREFIX)
    };
    (names_below(&case.dir).into_iter())
        .filter(|(path, meta)| meta.is_file() && hidden(path) && !path.starts_with(case.logs()))
        .filter_map(|(path, _)| {
            let bytes = std::fs::read(&path).unwrap();
            let photo = (case.files.iter()).find(|file| {
                file.is == CaseFileIs::Photo && file.path.as_os_str().as_encoded_bytes() == bytes
            })?;
            Some((path.parent()?.to_path_buf(), photo.path.clone()))
        })
        .collect()
}

/// Returns each file in the folder of `case` but its logs, with its inode and its place in
/// `case.files`, the file of the case whose text it holds. A copy's hidden part is left out, as
/// a kill during the copy leaves it there and nothing removes it, which
/// `file_io::copy_under_a_hidden_name` names as a shortcut. Fails `when` on any other file.
fn files_found(case: &Case, when: &str) -> Vec<(std::path::PathBuf, u64, usize)> {
    use std::os::unix::fs::MetadataExt;
    let logs = case.logs();
    let mut found = Vec::new();
    for (path, meta) in names_below(&case.dir) {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.starts_with(&logs) || meta.is_dir() {
            continue;
        }
        if name.starts_with(crate::files::file_io::TMP_PREFIX) {
            continue;
        }
        assert!(meta.is_file(), "{when}: {path:?} is no file");
        let bytes = std::fs::read(&path).unwrap();
        let of =
            (case.files.iter()).position(|file| file.path.as_os_str().as_encoded_bytes() == bytes);
        let of = of.unwrap_or_else(|| panic!("{when}: {path:?} holds no file of the case"));
        found.push((path, meta.ino(), of));
    }
    found
}

/// Returns every name in the folder `dir` and below it, with the inode and the bytes of each
/// file, sorted, to tell whether anything there changed.
fn disk_state(dir: &std::path::Path) -> Vec<(std::path::PathBuf, u64, Vec<u8>)> {
    use std::os::unix::fs::MetadataExt;
    let mut state: Vec<_> = (names_below(dir).into_iter())
        .map(|(path, meta)| {
            let bytes = match meta.is_file() {
                true => std::fs::read(&path).unwrap(),
                false => Vec::new(),
            };
            (path, meta.ino(), bytes)
        })
        .collect();
    state.sort();
    state
}

/// Returns every name in the folder `dir` and below it, with what a look at it without
/// following a link finds.
fn names_below(dir: &std::path::Path) -> Vec<(std::path::PathBuf, std::fs::Metadata)> {
    let mut names = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                folders.push(path.clone());
            }
            names.push((path, meta));
        }
    }
    names
}

/// Broken forms of `seed`, as a damaged or crafted file has them, for the parsers' tests: bits
/// flipped, bytes changed, cut short, a piece doubled. Always the same ones for a seed, so a
/// failure comes again; GLIMT_FUZZ=N for N of them instead of 2,000, GLIMT_FUZZ_SEED=S for
/// other ones.
pub(crate) fn broken(seed: &[u8]) -> impl Iterator<Item = Vec<u8>> + '_ {
    let n = std::env::var("GLIMT_FUZZ")
        .ok()
        .and_then(|n| n.parse().ok());
    // Another seed (GLIMT_FUZZ_SEED) gives other mutations.
    let seed_value = (std::env::var("GLIMT_FUZZ_SEED").ok()).and_then(|s| s.parse::<u64>().ok());
    let mut numbers = Seeded::new(seed_value.unwrap_or(0));
    let mut next = move || numbers.number();
    (0..n.unwrap_or(2000)).map(move |_| {
        let mut v = seed.to_vec();
        for _ in 0..1 + next() % 4 {
            if v.is_empty() {
                break;
            }
            let at = next() % v.len();
            match next() % 4 {
                0 => v[at] ^= 1 << (next() % 8),
                1 => v[at] = next() as u8,
                2 => v.truncate(at),
                _ => {
                    let piece = v[at..(at + next() % 16).min(v.len())].to_vec();
                    v.splice(at..at, piece);
                }
            }
        }
        v
    })
}

/// Writes a red 8×4 PNG at `path` with the EXIF `block` only in a text chunk named `key`, as
/// ImageMagick and exiv2 write it: the type, the length and the bytes in hex lines. The chunk is
/// tEXt, zTXt or iTXt as `chunk` says.
pub(crate) fn png_with_raw_profile(path: &std::path::Path, chunk: &str, key: &str, block: &[u8]) {
    let text = raw_profile_text("exif", block);
    let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    let mut enc = png::Encoder::new(file, 8, 4);
    enc.set_color(png::ColorType::Rgb);
    match chunk {
        "tEXt" => enc.add_text_chunk(key.into(), text),
        "zTXt" => enc.add_ztxt_chunk(key.into(), text),
        _ => enc.add_itxt_chunk(key.into(), text),
    }
    .unwrap();
    let pixels: Vec<u8> = [200, 30, 30].repeat(8 * 4);
    enc.write_header()
        .unwrap()
        .write_image_data(&pixels)
        .unwrap();
}

/// Returns `bytes` as the text of an ImageMagick raw profile of the type `kind`: the type, the
/// length and the bytes in hex lines of 36 bytes.
pub(crate) fn raw_profile_text(kind: &str, bytes: &[u8]) -> String {
    let hex: Vec<String> = (bytes.chunks(36))
        .map(|line| line.iter().map(|b| format!("{b:02x}")).collect())
        .collect();
    format!("\n{kind}\n{:8}\n{}\n", bytes.len(), hex.join("\n"))
}

/// Returns a black 4×2 PNG with the text chunks `texts`, each (chunk, keyword, text). A chunk is
/// tEXt, zTXt or iTXt, and the iTXt is compressed too. They come before the pixels when `before`
/// says so, and after them otherwise, where ExifTool adds its chunks.
pub(crate) fn png_with_texts(texts: &[(&str, &str, &str)], before: bool) -> Vec<u8> {
    use png::text_metadata::{ITXtChunk, TEXtChunk, ZTXtChunk};
    let write = |writer: &mut png::Writer<&mut Vec<u8>>| {
        for &(chunk, key, text) in texts {
            match chunk {
                "tEXt" => writer.write_text_chunk(&TEXtChunk::new(key, text)),
                "zTXt" => writer.write_text_chunk(&ZTXtChunk::new(key, text)),
                _ => {
                    let mut itxt = ITXtChunk::new(key, text);
                    itxt.compressed = true;
                    writer.write_text_chunk(&itxt)
                }
            }
            .unwrap();
        }
    };
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, 4, 2);
    enc.set_color(png::ColorType::Rgb);
    let mut writer = enc.write_header().unwrap();
    if before {
        write(&mut writer);
    }
    writer.write_image_data(&[0; 4 * 2 * 3]).unwrap();
    if !before {
        write(&mut writer);
    }
    writer.finish().unwrap();
    out
}

/// Sets the extended attribute `name` of the file at `path` to `value`. Returns false where the
/// file system has no such attributes, so a test can say that it could not run.
pub(crate) fn set_attribute(path: &std::path::Path, name: &str, value: &[u8]) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    let name = std::ffi::CString::new(name).unwrap();
    #[allow(unsafe_code)]
    // SAFETY: both C strings and `value`, of the length given, live through the call.
    let set = unsafe {
        libc::setxattr(
            path.as_ptr(),
            name.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
        )
    };
    set == 0
}

/// Returns the extended attribute `name` of the file at `path`, or `None` when it has none.
pub(crate) fn attribute(path: &std::path::Path, name: &str) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    let name = std::ffi::CString::new(name).unwrap();
    let mut value = vec![0u8; 65_536];
    #[allow(unsafe_code)]
    // SAFETY: both C strings and `value`, of the length given, live through the call.
    let size = unsafe {
        libc::getxattr(
            path.as_ptr(),
            name.as_ptr(),
            value.as_mut_ptr().cast(),
            value.len(),
        )
    };
    value.truncate(usize::try_from(size).ok()?);
    Some(value)
}

/// Draws the panel `draw` shown, and runs the window's background until `answered` holds, so
/// that the panel has what it asked for (a thumbnail, a size, the EXIF read, the image's
/// decode) and asks for no new work while `assert_panel_slides` counts its frames.
pub(crate) fn draw_until_answered(
    app: &mut crate::App,
    ctx: &eframe::egui::Context,
    mut draw: impl FnMut(&mut crate::App, &mut eframe::egui::Ui),
    answered: impl Fn(&crate::App) -> bool,
) {
    let is_answered = (0..250).any(|_| {
        let _ = ctx.run_ui(eframe::egui::RawInput::default(), |ui| draw(app, ui));
        app.poll_background(ctx);
        let now = answered(app);
        if !now {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        now
    });
    assert!(
        is_answered,
        "the panel's work was not answered in five seconds"
    );
}

/// Checks that the panel `draw` draws slides out over a few frames once it is no longer
/// shown, then asks for no frame at all, and goes at once when the animation time is zero.
/// `draw` is given whether the panel is shown.
///
/// The frames are drawn on a context of their own, so that only what the panel asks for counts.
/// The app's background threads hold its own context, and one that asked it for a frame after
/// its answer was taken, as under a loaded test run, made the last frame counted ask for another.
pub(crate) fn assert_panel_slides(mut draw: impl FnMut(&mut eframe::egui::Ui, bool)) {
    use eframe::egui;
    let ctx = &egui::Context::default();
    // Draws one frame at `seconds` in a window of 800 points, and returns the width left
    // beside the panel and how long egui may wait before the next frame.
    let mut frame_at = |seconds: f64, is_shown: bool| {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let input = egui::RawInput {
            time: Some(seconds),
            screen_rect: Some(screen),
            ..Default::default()
        };
        let mut left = 0.0;
        let out = ctx.run_ui(input, |ui| {
            draw(ui, is_shown);
            left = ui.available_rect_before_wrap().width();
        });
        (
            left,
            out.viewport_output[&egui::ViewportId::ROOT].repaint_delay,
        )
    };
    // Frames 1/60 s apart, as egui moves an animation by at most one frame's time.
    let frame = |n: u32| f64::from(n) / 60.0;
    let (shown, _) = frame_at(frame(0), true);
    assert!(shown < 800.0, "the panel takes no room: {shown}");
    frame_at(frame(1), true);
    frame_at(frame(2), false);
    let (sliding, wait) = frame_at(frame(3), false);
    assert!(
        shown < sliding && sliding < 800.0,
        "no slide: {shown} {sliding}"
    );
    assert_eq!(
        wait,
        std::time::Duration::ZERO,
        "the slide asks for no next frame"
    );
    for n in 4..60 {
        frame_at(frame(n), false);
    }
    let (out, wait) = frame_at(frame(60), false);
    assert_eq!(out, 800.0);
    assert_eq!(
        wait,
        std::time::Duration::MAX,
        "the hidden panel still asks for frames"
    );
    // A reduced motion: the theme's animation time of zero shows and hides it at once.
    ctx.all_styles_mut(|style| style.animation_time = 0.0);
    frame_at(frame(61), true);
    assert_eq!(frame_at(frame(62), false).0, 800.0);
}

/// Returns an EXIF block, after "Exif\0\0" as in a JPEG, with a value for every row of the info
/// panel's `exif::FIELDS`: the camera, the lens, the date taken, the exposure, the aperture,
/// the ISO, the focal length, the exposure bias, the flash and the GPS position.
pub(crate) fn exif_with_every_row() -> Vec<u8> {
    let mut d = b"Exif\0\0II*\0\x08\0\0\0".to_vec();
    let entry = |d: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: u32| {
        d.extend(tag.to_le_bytes());
        d.extend(kind.to_le_bytes());
        d.extend(count.to_le_bytes());
        d.extend(value.to_le_bytes());
    };
    // The offsets count from "II", 6 bytes into the block.
    let at = |d: &Vec<u8>| d.len() - 6;
    // IFD0 at 8, with the make at 50, the Exif directory at 56 and the GPS one at 215.
    d.extend(3u16.to_le_bytes());
    entry(&mut d, 0x010f, 2, 6, 50);
    entry(&mut d, 0x8769, 4, 1, 56);
    entry(&mut d, 0x8825, 4, 1, 215);
    d.extend(0u32.to_le_bytes());
    d.extend(b"Canon\0");
    assert_eq!(at(&d), 56);
    // The Exif directory, its values from 158: the date, the lens, and the rationals of
    // the exposure, aperture, focal length and exposure bias. ISO and flash are inline.
    d.extend(8u16.to_le_bytes());
    entry(&mut d, 0xa434, 2, 5, 178);
    entry(&mut d, 0x9003, 2, 20, 158);
    entry(&mut d, 0x829a, 5, 1, 183);
    entry(&mut d, 0x829d, 5, 1, 191);
    entry(&mut d, 0x8827, 3, 1, 400);
    entry(&mut d, 0x920a, 5, 1, 199);
    entry(&mut d, 0x9204, 10, 1, 207);
    entry(&mut d, 0x9209, 3, 1, 1);
    d.extend(0u32.to_le_bytes());
    assert_eq!(at(&d), 158);
    d.extend(b"2020:01:02 03:04:05\0Lens\0");
    for v in [1u32, 250, 28, 10, 50, 1, 1, 1] {
        d.extend(v.to_le_bytes());
    }
    assert_eq!(at(&d), 215);
    // The GPS directory, its two rationals at 269.
    d.extend(4u16.to_le_bytes());
    entry(&mut d, 1, 2, 2, u32::from(b'N'));
    entry(&mut d, 2, 5, 1, 269);
    entry(&mut d, 3, 2, 2, u32::from(b'E'));
    entry(&mut d, 4, 5, 1, 277);
    d.extend(0u32.to_le_bytes());
    assert_eq!(at(&d), 269);
    for v in [60u32, 1, 10, 1] {
        d.extend(v.to_le_bytes());
    }
    d
}

/// The settings of a test's `App`: its own, with no remote control and nothing kept in the
/// user's files.
pub(crate) fn test_config() -> crate::files::config::Config {
    crate::files::config::Config {
        remote_control: false,
        keep_recent: false,
        save_thumbnails: false,
        desktop_profile: false,
        remember_folder: false,
        // English, not the system's language: other tests read the texts and numbers it sets.
        language: "en".into(),
        ..Default::default()
    }
}

/// Keeps this test apart from the other tests that save file lists (`SAVED_LISTS`), until the
/// guard it returns is dropped.
pub(crate) fn saved_lists_held() -> std::sync::MutexGuard<'static, ()> {
    lock_even_if_poisoned(&SAVED_LISTS)
}

/// Keeps this test apart from the other tests that hold Glimt's own writer thread on purpose or
/// time `file_io::flush` (`OWN_WRITER`), until the guard it returns is dropped.
pub(crate) fn own_writer_held_or_timed() -> std::sync::MutexGuard<'static, ()> {
    lock_even_if_poisoned(&OWN_WRITER)
}

/// Holds the settings that the whole process shares (`SHARED_SETTINGS`) for this test to change
/// them, and waits until no other test with an `App` runs. This thread's own hold to read them
/// is let go of first, as one lock cannot be held both ways. They are put back when the guard is
/// dropped. A test that changes one of them without this fails at the change.
pub(crate) fn change_shared_settings() -> SharedSettingsChanged {
    assert!(
        !CHANGES_SHARED_SETTINGS.get(),
        "the shared settings are held twice by one test"
    );
    READS_SHARED_SETTINGS.with_borrow_mut(|read| *read = None);
    let held = crate::support::threads::write_even_if_poisoned(&SHARED_SETTINGS);
    SHARED_SETTINGS_CHANGING.store(true, std::sync::atomic::Ordering::Relaxed);
    CHANGES_SHARED_SETTINGS.set(true);
    SharedSettingsChanged { _held: held }
}

/// Holds the shared settings to read them for the rest of this thread's test, unless it holds
/// them already.
fn read_shared_settings() {
    // The statics start as Glimt starts, which is not as the tests set them (their language),
    // so they are put as the tests set them once, before any test reads them.
    static PUT_AS_THE_TESTS_SET_THEM: std::sync::Once = std::sync::Once::new();
    if !CHANGES_SHARED_SETTINGS.get() {
        PUT_AS_THE_TESTS_SET_THEM.call_once(|| drop(change_shared_settings()));
        READS_SHARED_SETTINGS.with_borrow_mut(|read| {
            read.get_or_insert_with(|| {
                crate::support::threads::read_even_if_poisoned(&SHARED_SETTINGS)
            });
        });
    }
}

/// Fails the test when a setting that the whole process shares was `changed` while no test held
/// the shared settings to change them (`change_shared_settings`). Each setter of one calls it,
/// so a test cannot change what the other tests' windows read.
pub(crate) fn shared_setting_set(changed: bool) {
    // This thread's test, not any test: another test that holds them does not let this one
    // change them (#303).
    assert!(
        !changed || CHANGES_SHARED_SETTINGS.get(),
        "a test changed a setting that every window of the process shares: hold \
         test_support::change_shared_settings() while it is changed"
    );
}

#[cfg(test)]
mod tests {
    /// A rule of a simulated share fails the looks at its name with EIO, and one that no look
    /// reaches fails the test when the share is dropped.
    /// Risk: a test whose rule no code reaches passes without testing anything.
    #[test]
    #[should_panic(expected = "no call reached")]
    fn a_rule_that_fails_no_look_fails_the_test() {
        let dir = crate::support::test_support::temp_dir();
        let share = super::SimulatedShare::over(&dir);
        share.fails(&dir.join("looked.jpg"), libc::EIO);
        share.fails(&dir.join("never.jpg"), libc::EIO);
        let looked = crate::files::file_io::look_at(&dir.join("looked.jpg"));
        assert!(matches!(
            looked,
            crate::files::file_io::Look::CannotTell(..)
        ));
        assert_eq!(share.looks_made(), 1);
        drop(share);
    }

    /// A test's window speaks English whatever the system's language. With LANG=de_DE it took
    /// German, and a test of the sizes beside it read "850,0 kB".
    #[test]
    fn a_window_for_a_test_speaks_english() {
        let dir = crate::support::test_support::temp_dir();
        let (app, _) = super::app_on(&dir);
        assert_eq!(crate::support::lang::tr("Open Folder"), "Open Folder");
        assert_eq!(app.config.language, "en");
    }

    /// A setting that every window of the process shares is changed by a test only while it
    /// holds the shared settings (`change_shared_settings`), and is put back after. Before, a
    /// test changed one unseen, and the windows of the tests beside it read its value.
    #[test]
    fn a_shared_setting_is_changed_only_while_held() {
        use std::sync::atomic::Ordering;
        let limit = || crate::images::decode::MAX_ANIMATION_BYTES.load(Ordering::Relaxed);
        // Held to read them, so no other test changes them meanwhile.
        super::read_shared_settings();
        let before = limit();
        let unheld = std::panic::catch_unwind(|| crate::images::decode::set_animation_limit(7));
        assert!(unheld.is_err(), "changed without the shared settings held");
        assert_eq!(limit(), before);
        {
            let _held = super::change_shared_settings();
            crate::images::decode::set_animation_limit(7);
            assert_eq!(limit(), 7 << 20);
        }
        assert_eq!(limit(), before, "put back");
    }

    /// A test that does not hold the shared settings cannot change one while another test holds
    /// them. Before, the check asked whether any test held them, so such a change passed (#303).
    /// Risk: two tests change the shared settings at once, and one fails now and then.
    #[test]
    fn a_change_is_refused_while_another_test_holds_the_settings() {
        use std::sync::atomic::Ordering;
        let (held, is_held) = std::sync::mpsc::channel();
        let (done, is_done) = std::sync::mpsc::channel::<()>();
        let holder = crate::support::threads::spawn_in_a_test(move || {
            let _held = super::change_shared_settings();
            held.send(()).unwrap();
            is_done.recv().unwrap();
        });
        is_held.recv().unwrap();
        let limit = crate::images::decode::MAX_ANIMATION_BYTES.load(Ordering::Relaxed);
        let other = limit / 1_000_000 + 3;
        let unheld = std::panic::catch_unwind(|| crate::images::decode::set_animation_limit(other));
        done.send(()).unwrap();
        holder.join().unwrap();
        assert!(
            unheld.is_err(),
            "changed while another test held the settings"
        );
    }

    /// The settings locked, the name given and the name listened as are put back when a test
    /// that changed them lets the shared settings go. Before, they stayed as it left them (#303).
    /// Risk: a test leaves the shared settings changed for the next one.
    #[test]
    fn the_settings_a_test_changed_are_put_back() {
        {
            let _held = super::change_shared_settings();
            crate::files::config::lock();
            crate::features::remote::set_name("glimt-test-put-back".into());
            crate::features::remote::keep_listening_as(Some("glimt-test-put-back".into()));
        }
        super::read_shared_settings();
        assert!(!crate::files::config::locked());
        assert_eq!(crate::features::remote::given_name(), None);
    }

    /// What background work told just before it ended is taken before `run_background_until`
    /// returns. Before, work that ended between the last poll and the look at `done` left its
    /// notice in the channel, and New Collection's test now and then read the notice before it.
    #[test]
    fn what_work_told_before_it_ended_is_taken() {
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = super::app_on(&dir);
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let kept = crate::files::file_ops::Names::Kept;
        assert!(app.run_in_background(&ctx, Vec::new(), kept, move || {
            wait.recv().unwrap();
            Some(crate::support::threads::Told::Notice(
                "told at the end".into(),
            ))
        }));
        // The work ends after the poll and before `done` looks, as it may in any run.
        let ended = super::run_background_until(&mut app, &ctx, |app| {
            go.send(()).unwrap_or_default();
            (0..500).any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(10));
                !app.working_besides_image()
            })
        });
        assert!(ended);
        assert_eq!(app.notice.text(), Some("told at the end"));
    }

    /// Risk: `run_background_until` sleeping past an answer that asked for a frame, so every
    /// test that waits for work takes longer than the work.
    #[test]
    fn a_frame_asked_for_wakes_the_wait_for_work() {
        use std::sync::{Arc, atomic::AtomicBool, atomic::Ordering};
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = super::app_on(&dir);
        let answered = Arc::new(AtomicBool::new(false));
        let (set, asks) = (answered.clone(), ctx.clone());
        let answering = crate::support::threads::spawn_in_a_test(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            set.store(true, Ordering::SeqCst);
            asks.request_repaint();
        });
        // With no wait between looks but for the frame, only the frame ends it within 5 s.
        let an_hour = std::time::Duration::from_secs(3600);
        let woken = super::run_background_until_woken(
            &mut app,
            &ctx,
            |_| answered.load(Ordering::SeqCst),
            an_hour,
        );
        answering.join().unwrap();
        assert!(woken);
    }
}
