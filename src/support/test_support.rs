//! What tests start from. `app_on` makes an `App` on a folder without a window,
//! `run_background_until` runs its background work until a condition holds, and `contract_folder`
//! makes the folder the file operations' contract works on. `broken` gives damaged forms of a good
//! input for the parsers' `survives_broken_*` tests. `png_with_raw_profile` writes a PNG with its
//! EXIF only in a text chunk. `set_attribute` and `attribute` set and read a file's extended
//! attribute. `assert_panel_slides` checks that a panel slides out and then rests, after
//! `draw_until_answered` has waited for the background work that the panel asked for.
//! `SimulatedShare` puts a share that drops for a moment, or lacks a way to rename, over a test's
//! folder, whose answers file_io takes before the disk's and after them (`simulated_share_before`,
//! `simulated_share_after`).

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

/// The rules of every simulated share that a test has put over its folder (`SimulatedShare`).
/// They are shared by every thread, as the work that looks runs in threads of its own, and each
/// share holds rules only for the names in its own folder.
static SHARES: std::sync::Mutex<Vec<ShareRules>> = std::sync::Mutex::new(Vec::new());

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
    /// An open of the file at the name to read it (`decode::open_regular`).
    Open,
    /// The look by which a copy finds the file at the name still the one shown
    /// (`save::CopyAs::is_still_the_file_shown`), right after it.
    LookedAtTheFileShown,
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
        });
        SimulatedShare { dir: dir.into() }
    }

    /// Makes the looks at the name `name` fail with the error number `errno` from now on.
    pub(crate) fn fails(&self, name: &std::path::Path, errno: i32) {
        self.add(Names::these(&[name]), None, Answer::LooksFail(errno));
    }

    /// Makes the look at the name `name` by which two names are told one file or two
    /// (`save::same_file`) fail with the error number `errno`, while every other look at it
    /// answers, as a share that drops for a moment at that look.
    pub(crate) fn fails_the_look_of_same_file(&self, name: &std::path::Path, errno: i32) {
        let answer = Answer::SameFileLookFails(errno);
        self.add(Names::these(&[name]), None, answer);
    }

    /// Makes each open of the file at the name `name` to read it (`decode::open_regular`) fail
    /// with the error number `errno`, while a look at it still answers, as a share whose cache
    /// still shows a name that the server removed (ENOENT), or one that stopped answering while
    /// the file keeps its inode and time (EIO).
    pub(crate) fn opens_fail(&self, name: &std::path::Path, errno: i32) {
        self.add(Names::these(&[name]), None, Answer::OpensFail(errno));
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

    /// Makes the unlink of every name in the share's folder, the old name of a file linked or
    /// copied at its new one, fail with the error number `errno` while the name stays, as NFS
    /// and sshfs do for a file unlinked while it is open (EBUSY).
    pub(crate) fn unlinks_of_every_name_fail(&self, errno: i32) {
        self.add(Names::Everywhere, None, Answer::UnlinkFails(errno));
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

    /// Returns how many looks at the names in the share's folder were made since it was put
    /// there, by every thread.
    pub(crate) fn looks_made(&self) -> usize {
        let shares = lock_even_if_poisoned(&SHARES);
        (shares.iter().find(|share| share.dir == self.dir)).map_or(0, |share| share.looks)
    }

    /// Adds the rule that the calls on `names` get the answer `answer`, from the moment a step
    /// from `after_step` was done, or from now on when it is `None`.
    fn add(&self, names: Names, after_step: Option<std::path::PathBuf>, answer: Answer) {
        let named = match &names {
            Names::These(names) => names.as_slice(),
            Names::Below(folder) => std::slice::from_ref(folder),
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

/// The rules of one simulated share over the folder `dir`, and the looks it counted.
struct ShareRules {
    dir: std::path::PathBuf,
    rules: Vec<Rule>,
    looks: usize,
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
    /// The look by which two names are told one file or two fails with this error number.
    SameFileLookFails(i32),
    /// The opens to read the file fail with this error number.
    OpensFail(i32),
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
    /// A rename in one step that never replaces a file is not supported.
    NoRenameInOneStep,
    /// A hard link is not supported.
    NoLinks,
    /// A move crosses to another file system.
    MovesCrossDevices,
    /// The sync of a folder fails with this error number.
    SyncFails(i32),
    /// The names are on an NFS mount.
    MountedAsNfs,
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
                | (Answer::SameFileLookFails(_), RawCall::LookToTellOneFile)
                | (Answer::OpensFail(_), RawCall::Open)
                | (Answer::UnlinkFails(_), RawCall::Unlink)
                | (Answer::ReplaceFails(_), RawCall::Replace)
                | (Answer::NoRenameInOneStep, RawCall::RenameInOneStep)
                | (Answer::NoLinks, RawCall::Link)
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

/// A folder for the contract: a.png (red) and b.png (blue), each with a sidecar saying whose
/// it is, a folder sub, and a collection naming both images.
pub(crate) fn contract_folder(name: &str) -> std::path::PathBuf {
    let dir =
        std::env::temp_dir().join(format!("glimt-test-contract-{name}-{}", std::process::id()));
    // Not told: there is a folder here only when an earlier run left one.
    let _ = std::fs::remove_dir_all(&dir);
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
/// runs (`answer_awaited_outcomes`).
pub(crate) fn run_background_until(
    app: &mut crate::App,
    ctx: &eframe::egui::Context,
    done: impl Fn(&crate::App) -> bool,
) -> bool {
    (0..250).any(|_| {
        app.poll_background(ctx);
        let now = done(app);
        match now {
            true => app.poll_background(ctx),
            false => std::thread::sleep(std::time::Duration::from_millis(20)),
        }
        now
    })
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
        | Answer::LosesAnswers(errno)
        | Answer::UnlinkFails(errno)
        | Answer::ReplaceFails(errno)
        | Answer::SyncFails(errno) => failed(*errno),
        Answer::ReplaceCopiesThenFails(_) | Answer::LinkAnswersExists | Answer::MountedAsNfs => {
            Ok(())
        }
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
        simulated_share_after_step(path, &result);
    }
    result?;
    let mut shares = lock_even_if_poisoned(&SHARES);
    let Some(share) = shares.iter_mut().find(|share| path.starts_with(&share.dir)) else {
        return Ok(());
    };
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

/// Tells the simulated share over `path` the answer `result` of a step from that name. When the
/// step was done, the looks that its rules fail after such a step fail from now on.
pub(crate) fn simulated_share_after_step(path: &std::path::Path, result: &std::io::Result<()>) {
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

/// Broken forms of `seed`, as a damaged or crafted file has them, for the parsers' tests: bits
/// flipped, bytes changed, cut short, a piece doubled. Always the same ones for a seed, so a
/// failure comes again; GLIMT_FUZZ=N for N of them instead of 2,000, GLIMT_FUZZ_SEED=S for
/// other ones.
pub(crate) fn broken(seed: &[u8]) -> impl Iterator<Item = Vec<u8>> + '_ {
    let n = std::env::var("GLIMT_FUZZ")
        .ok()
        .and_then(|n| n.parse().ok());
    // Another seed (GLIMT_FUZZ_SEED) gives other mutations; never 0, which xorshift keeps.
    let seed_value = (std::env::var("GLIMT_FUZZ_SEED").ok())
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|&s| s != 0);
    let mut x: u64 = seed_value.unwrap_or(0x9e37_79b9_7f4a_7c15);
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x as usize
    };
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
        let id = std::process::id();
        let dir = std::env::temp_dir().join(format!("glimt-test-share-unused-{id}"));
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
        let dir = std::env::temp_dir().join(format!("glimt-test-english-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (app, _) = super::app_on(&dir);
        assert_eq!(crate::support::lang::tr("Open Folder"), "Open Folder");
        assert_eq!(app.config.language, "en");
        std::fs::remove_dir_all(dir).unwrap();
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
        let id = std::process::id();
        let dir = std::env::temp_dir().join(format!("glimt-test-told-before-end-{id}"));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut app, ctx) = super::app_on(&dir);
        let (go, wait) = std::sync::mpsc::channel::<()>();
        assert!(app.run_in_background(&ctx, Vec::new(), move || {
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
        std::fs::remove_dir_all(dir).unwrap();
    }
}
