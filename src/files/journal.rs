//! Rename Many's steps on disk while they run, its plan, a job log (`JobLog`). A crash or a power
//! cut halfway leaves files under their new names, their old ones, or hidden temporary ones. The
//! next start finds the plan and puts the old names back or finishes. The plan is locked while it
//! runs, so another window leaves it alone. Once its renames are done, it stays until the window
//! has followed them with the marks and collections (`RenamesDone`), and a start after a kill
//! before then follows them again. The logs of Glimt 0.92 or older, in folders of their own, are no
//! longer read.
//!
//! A delete for good keeps a log (`DeleteLog`) of the sidecars it puts aside under hidden names,
//! made at the first one, so that the next start after a kill gives each back beside its photo, or
//! deletes it when the photo went. A name whose folder is not there at that start, as on a stick
//! not plugged in yet, keeps its log for a later start. The other jobs leave the marks as they are
//! after a sudden end: they may stay at the old names, and a sidecar may stay in the trash or at
//! its photo's old name (docs/adr/0011).

use crate::files::file_io::{
    Checked, FileFingerprint, Spelt, StandsAlone, StepOutcome, Stepped, is_surely_dir,
    is_surely_gone, is_surely_there,
};
use crate::files::file_io::{NotLocked, remove_job_log, same_file_by_opening};
use crate::files::job_decisions;
use crate::files::job_decisions::{
    DeleteRecords, DeleteSorted, DiskNow, FolderNoted, FolderSeen, KeySeen, Observations, Seen,
    delete_records, folders_noted,
};
use crate::files::job_log::{AtStart, CannotTell, JobLog, JobLogPath, JobsFolder, Record, Sure};
use crate::files::rename_plan::{RenamePlan, middle_of_swap, names_of_each_file, pairs};
use crate::images::save::same_file;
use crate::support::format::escaped_name;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// The start of the hidden name that a swap gives a file between its two steps
/// (`rename_steps::rename_files_planned_in`). No other file takes such a name.
pub const HIDDEN_NAME: &str = ".glimt-rename-";

// The files of the deletes' logs that `DeleteLog::note_aside` synced on this thread, so that a test
// can see that a sidecar is noted on disk before it is put aside.
#[cfg(test)]
thread_local! {
    pub(crate) static LOG_FILES_SYNCED: std::cell::RefCell<Vec<PathBuf>> =
        const { std::cell::RefCell::new(Vec::new()) };
    // Each sidecar that a delete for good on this thread put aside, with the files of the log and
    // the folders synced on this thread by the moment of its rename, so that a test can see that
    // the note came before the rename and not only before the test's kill.
    pub(crate) static SYNCED_AT_PUT_ASIDE: std::cell::RefCell<Vec<(PathBuf, Vec<PathBuf>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    // The folders that a start on this thread sees on another device than the one they are on, as
    // an empty mount point is while its share or stick is not mounted.
    pub(crate) static ON_ANOTHER_DEVICE: std::cell::RefCell<Vec<PathBuf>> =
        const { std::cell::RefCell::new(Vec::new()) };
    // The volume that a test gives a folder and the folders below it on this thread, as if a card
    // with that serial number were mounted there (`volume_of`). A test never looks in the real
    // /dev/disk/by-uuid.
    pub(crate) static TEST_VOLUMES: std::cell::RefCell<Vec<(PathBuf, std::ffi::OsString)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    // The medium that a test gives a folder and the folders below it on this thread, as if a card
    // that the kernel gave that number were in the reader there (`medium_of`).
    pub(crate) static TEST_MEDIA: std::cell::RefCell<Vec<(PathBuf, String)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    // How many times `volume_of` was asked on this thread.
    pub(crate) static VOLUME_LOOKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    // A start on this thread fails to read the volumes, as when /dev/disk/by-uuid cannot be read.
    pub(crate) static VOLUMES_UNREADABLE: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
    // The folders that a start on this thread sees on a block device, with the folders below them,
    // as a card in a reader or a stick is (`is_on_a_block_device`). A test's own folder is not on
    // one.
    pub(crate) static ON_A_BLOCK_DEVICE: std::cell::RefCell<Vec<PathBuf>> =
        const { std::cell::RefCell::new(Vec::new()) };
    // The mounts that a test gives on this thread, each a mount point with the folder of its file
    // system it shows, as a bind mount (`place_in_file_system`). A test's own folder is in none of
    // them, and gets no place.
    pub(crate) static TEST_MOUNTS_SHOWING: std::cell::RefCell<Vec<(PathBuf, PathBuf)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    // What a start on this thread does once after it looked at the folders and before it looks at
    // the first name (`name_seen`), as a stick pulled out at that moment.
    pub(crate) static BEFORE_THE_NAMES: std::cell::Cell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::Cell::new(None) };
}

/// That /dev/disk/by-uuid names now, by their devices. A test gives them by folder with
/// `TEST_VOLUMES` instead.
#[derive(Debug)]
struct VolumesNow {
    #[cfg(not(test))]
    by_device: HashMap<u64, Option<std::ffi::OsString>>,
    #[cfg(test)]
    by_folder: Vec<(PathBuf, std::ffi::OsString)>,
}

impl VolumesNow {
    /// `None` when they cannot be read. It waits for the disk.
    fn read() -> Option<Self> {
        #[cfg(test)]
        {
            VOLUME_LOOKS.set(VOLUME_LOOKS.get() + 1);
            let by_folder = TEST_VOLUMES.with_borrow(|volumes| volumes.clone());
            (!VOLUMES_UNREADABLE.get()).then_some(Self { by_folder })
        }
        #[cfg(not(test))]
        {
            let by_device = crate::files::file_io::volumes_by_device()?;
            Some(Self { by_device })
        }
    }

    /// `None` when `folder` is on none.
    fn volume_of_folder(&self, folder: &Path, device: u64) -> Option<std::ffi::OsString> {
        #[cfg(test)]
        {
            let _ = device;
            (self.by_folder.iter().find(|(at, _)| folder.starts_with(at))).map(|(_, v)| v.clone())
        }
        #[cfg(not(test))]
        {
            let _ = folder;
            self.by_device.get(&device).cloned().flatten()
        }
    }

    /// Looked up afresh (`file_io::device_of_volume_now`), and `false` when the look fails. A test
    /// gives the volume with `TEST_VOLUMES` as it is at the moment of the look.
    fn is_still_on_device(volume: &std::ffi::OsStr, folder: &Path, device: u64) -> bool {
        #[cfg(test)]
        {
            let _ = device;
            let is_there = TEST_VOLUMES.with_borrow(|volumes| {
                let now = volumes.iter().find(|(at, _)| folder.starts_with(at));
                now.is_some_and(|(_, now)| now == volume)
            });
            is_there && !VOLUMES_UNREADABLE.get()
        }
        #[cfg(not(test))]
        {
            let _ = folder;
            crate::files::file_io::device_of_volume_now(volume) == Some(device)
        }
    }
}

/// How the start reads a job log that a kill cut short. `jobs_cut_short_holding_their_names` has an
/// arm for each, so a new kind of job gets a reader or the build fails.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ReadAtStart {
    /// A delete for good, or a Save As over a file: the sidecars it put aside under hidden names
    /// are given back or deleted (`put_right_a_delete`).
    Delete,
    /// A Rename Folder to another case of its name: a folder left at its hidden name is renamed on
    /// to its new name (`folder_job_done`).
    Folder,
    /// One whose renames are all done is followed (`RenamesDone`), and any other is asked about,
    /// after the others (`cut_short_plans`).
    Rename,
}

/// With the names that stay held back for the rest of the session: every name of a plan of Rename
/// Many that stays as it was found. A delete's and a Rename Folder's log hold none.
#[derive(Debug, PartialEq)]
enum LogAfterTheStart {
    /// The start decided the log, or it is a plan of Rename Many, which the window follows or asks
    /// about (`cut_short_plans`). Its names are free.
    Done,
    /// The start could not tell what the job had done. The log stays for a later start, the names
    /// it still holds stay held, and the start tells it once.
    Kept(Vec<PathBuf>),
}

/// For a plan of Rename Many that a kill left (`renames_done_found`).
enum PlanAtStart {
    /// Its renames are all done, or its names were answered for (a `left` record): the window
    /// follows it.
    Followed(Box<RenamesDone>),
    /// It was cut short (`cut_short_plans`).
    AskedAbout,
    /// Its names were answered for, but cannot be told now, as on a card not mounted, or it cannot
    /// be read as a plan, which no answer could put right. It stays for a later start, held and
    /// told (`LogAfterTheStart::Kept`).
    Kept,
}

/// In the order they are done, as (from, to).
pub type Moves = Vec<(PathBuf, PathBuf)>;

/// The marks and stars that the window knew at each new name of a Rename Many's photos when the job
/// began, (0, 0) for none. A new name that is also an old name of the job (a swap or a shift) is
/// not among them, as its marks are then another photo's. A mark set at the new name while the job
/// ran, on the photo shown under that name, differs from them and follows the photo
/// (`marks::follow_pairs`). An old mark that a file gone from the name left behind never goes on
/// the photo.
pub type MarksAtNewNames = HashMap<PathBuf, (u8, u8)>;

/// The marks and stars that the window knew at each old name of a Rename Many's photos when the job
/// began, (0, 0) for none. The plan holds them, synced before the first rename, so that a start
/// that finds its renames done gives each photo its marks again whether or not the window had
/// followed them before a kill (`RenamesDone`).
pub type MarksAtOldNames = HashMap<PathBuf, (u8, u8)>;

/// That the window knew: at each photo's old name, and at each new name that is no old name of the
/// job.
#[derive(Clone, Debug, Default)]
pub struct MarksWhenBegun {
    pub at_old_names: MarksAtOldNames,
    pub at_new_names: MarksAtNewNames,
}

/// How far the entries of the collections have followed a plan of Rename Many whose renames swap or
/// shift names, which they follow in two halves through the plan's hidden names
/// (`collections::follow_through_hidden_names`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EntriesFollowed {
    /// The entries may be at the old names still, or some of them at the hidden names.
    NotYet,
    /// The plan's `followed` record says that every entry is past its old name: at its hidden name,
    /// or at its new name already.
    ToHiddenNames,
}

/// Of a plan of Rename Many: the fingerprint of each step's photo, and the folders it noted
/// (`folders_noted`).
type PlanKnown = (Vec<Option<FileFingerprint>>, HashMap<PathBuf, FolderNoted>);

/// A plan left by a Rename Many that was cut short: its file, the renames, and how many of them
/// were done, which is `None` for a plan of Glimt 0.34 or older, because those did not count them.
/// Only the start's reader makes one, so the repair (`repair_cut_short`, `leave_names`) takes its
/// steps from the plan it opens, never from its caller.
#[derive(Debug)]
pub struct CutShort {
    plan: JobLogPath,
    moves: Moves,
    done: Option<usize>,
}

impl CutShort {
    pub fn path(&self) -> &JobLogPath {
        &self.plan
    }

    /// In their order, as (old name, new name).
    pub fn moves(&self) -> &[(PathBuf, PathBuf)] {
        &self.moves
    }

    #[cfg(test)]
    pub fn done(&self) -> Option<usize> {
        self.done
    }

    #[cfg(test)]
    pub fn in_a_test(plan: &JobLogPath, moves: &[(PathBuf, PathBuf)], done: Option<usize>) -> Self {
        CutShort {
            plan: plan.clone(),
            moves: moves.to_vec(),
            done,
        }
    }
}

/// After a Rename Many cut short (`leave_names`).
#[derive(Debug)]
pub enum NotLeft {
    /// Another window has put the plan right already.
    PutRightElsewhere,
    /// The plan could not be opened, or another window has it open. It stays, to be asked about at
    /// the next start.
    Untouched(std::io::Error),
    /// A folder of the plan cannot be told now, as on a card not mounted, or the plan cannot be
    /// read. It stays, and is asked about again at once, as a refused repair is
    /// (`repair_cut_short`), so that its files stay held until the user answers.
    AskedAgain(std::io::Error),
}

/// That a step of a plan may change the file at its old name (`Journal::rename_step`): for a photo
/// the look at it right before its first step (`PickedFingerprints::still_the_one_picked`), for a
/// sidecar the one that xmp found beside its photo as the renames were planned
/// (`rename_plan::PhotoToRename`), and for a step of a swap's second half the hidden name that the
/// plan's own step half a plan before gave the file.
pub(crate) enum StepProof<'a> {
    Photo(Checked<'a>),
    Sidecar(&'a crate::metadata::xmp::FoundSidecar),
    HiddenName,
}

/// What becomes of a plan of Rename Many on disk (`Journal`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum WhenDropped {
    /// Its renames run, or are undone: it goes, once their folders are synced, unless a step could
    /// not tell what it did (`Journal::keep_on_disk`).
    Removed,
    /// Its renames are all done, and the window has not followed them yet: the next start follows
    /// them (`RenamesDone`).
    Kept,
    /// The window has followed its renames, whose folders were synced when they were all done. A
    /// plan that a power cut brings back is followed again, which is harmless.
    RemovedAsFollowed,
}

/// How long the window holds back the names of a plan of Rename Many that it follows, from every
/// change of their files and from every mark and star (`NamesOfAPlan`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PlanHold {
    /// A start after a kill in that time follows the plan again from the marks it holds, which
    /// would undo a mark set meanwhile, and a second Rename Many of the files would leave two plans
    /// of them.
    UntilFollowed,
    /// For the rest of the session, as the plan stays on disk for a later start, which follows it
    /// again.
    UntilALaterStart,
    /// The plan went.
    LetGo,
}

/// That the window follows, and how long they are held (`PlanHold`). The window keeps one and
/// refuses meanwhile, and the plan keeps the other and says, when it is dropped, whether it went or
/// stays for a later start.
#[derive(Clone)]
pub struct NamesOfAPlan(std::sync::Arc<std::sync::Mutex<(PlanHold, Vec<PathBuf>)>>);

impl NamesOfAPlan {
    pub fn with_names<T>(&self, look: impl FnOnce(PlanHold, &[PathBuf]) -> T) -> T {
        let held = crate::support::threads::lock_even_if_poisoned(&self.0);
        look(held.0, &held.1)
    }

    fn hold(&self, hold: PlanHold) {
        crate::support::threads::lock_even_if_poisoned(&self.0).0 = hold;
    }
}

/// The plan of a Rename Many being carried out, a job log (`JobLog`) of the kind "rename": a `step`
/// record for each rename, with the fingerprint of its photo, all written and synced before the
/// first rename, and a `done` record after each rename. It is removed when dropped, as the renames
/// are undone, and kept once they are all done until the window has followed them
/// (`into_renames_done`). It is left on disk when Glimt stops halfway.
pub struct Journal {
    log: JobLog,
    /// In their order, as (old name, new name). Rename Many does each as a step of this plan
    /// (`rename_step`), so it never renames a name that the plan does not hold.
    moves: Vec<(PathBuf, PathBuf)>,
    /// Also the number of the next `done` record.
    done: usize,
    /// The steps this plan has done itself, which are those it may undo (`undo_steps`).
    stepped: usize,
    /// Those folders are synced before the plan is removed, so that the plan never goes before the
    /// renames are on disk.
    one_name_per_folder: Vec<PathBuf>,
    /// The step that puts the last file of a swap under its hidden name, which is counted with the
    /// disk synced (`count_middle_of_swap_done`), or `None` when the renames are no swap.
    middle_of_swap: Option<usize>,
    when_dropped: WhenDropped,
    /// That the window holds back while it follows the plan, with its busy pointer, which goes with
    /// the plan, and `None` while no window follows it (`RenamesDone::hold_names`).
    names_held: Option<(NamesOfAPlan, crate::support::threads::Working)>,
}

impl Journal {
    /// The file names cannot tell which renames were done, because a swap has the same names before
    /// and after.
    // Not synced, because a crash of Glimt does not need that. A power cut may lose the last steps'
    // records, and `repair_cut_short` finds them again by the names (`done_by_names`).
    fn count_step_done(&mut self) {
        // Not told: a count that did not reach the plan is found again by the names, as above.
        let _ = self.log.add_records(&[Record::Done(self.done)]);
        self.done += 1;
    }

    /// For the step that puts the last file of a swap under its hidden name, with the disk synced
    /// before and after. Once the swap is done, the names on disk are those of the start again, and
    /// the plan could not tell a power cut after the swap from one before it. The names reach the
    /// disk before the count does, so a count of half is never there without them, and a count
    /// below half tells a swap not begun (`done_by_names`). The caller undoes the swap after an
    /// error: the names did not get to the disk (a USB stick pulled out during the sync), or the
    /// count did not (a full state disk). A swap left done without its count would be read at the
    /// next start as one not begun, and finishing it would swap the photos back.
    fn count_middle_of_swap_done(&mut self) -> std::io::Result<()> {
        sync_folders(&self.one_name_per_folder).map_err(|(_, e)| e)?;
        self.log.add_records_synced(&[Record::Done(self.done)])?;
        self.done += 1;
        Ok(())
    }

    /// The next of the plan's steps in their order. An error when the middle of a swap did not
    /// reach the disk (`count_middle_of_swap_done`).
    pub fn count_rename_done(&mut self) -> std::io::Result<()> {
        if self.middle_of_swap == Some(self.done) {
            return self.count_middle_of_swap_done();
        }
        self.count_step_done();
        Ok(())
    }

    /// The step `k` of the plan (the free `rename_step`), with `proof` that it may change the file
    /// at the step's old name. Nothing is renamed when `proof` is of another name, or names a
    /// hidden name that is not the one the plan's own step gave the file.
    pub(crate) fn rename_step(
        &mut self,
        k: usize,
        proof: StepProof<'_>,
    ) -> Stepped<crate::files::file_io::Renamed> {
        let (from, to) = &self.moves[k];
        let checked = match proof {
            StepProof::Photo(checked) if checked.path() == from => checked,
            StepProof::Sidecar(found) if found.path() == from => Checked::sidecar_found(found),
            StepProof::HiddenName if self.is_hidden_name_of_its_own(k) => {
                Checked::step_of_a_plan(PlanStep(from))
            }
            _ => {
                let refused = crate::files::file_io::changed_meanwhile();
                let refused = crate::files::file_io::StepError::new(refused, from, to);
                return Stepped::judged(Err(refused));
            }
        };
        let stepped = rename_step(checked, to);
        if let StepOutcome::Done(_) = stepped.outcome_ref() {
            self.stepped = self.stepped.max(k + 1);
        }
        stepped
    }

    /// Step `k` takes its file from the hidden name that the step half a plan before gave it, in
    /// the second half of a swap, and that step was done by this plan.
    fn is_hidden_name_of_its_own(&self, k: usize) -> bool {
        self.middle_of_swap.is_some_and(|middle| {
            k > middle
                && self.moves[k].0 == self.moves[k - middle - 1].1
                && k - middle - 1 < self.stepped
        })
    }

    /// Those that this plan has done itself, last first, as the next start does (`undo`). Returns
    /// (renamed, left), a step that this plan did not do counted as left.
    pub(crate) fn undo_steps(&self, steps: std::ops::Range<usize>) -> (usize, usize) {
        let done_here = steps.start.min(self.stepped)..steps.end.min(self.stepped);
        let not_done_here = steps.len() - done_here.len();
        let (renamed, left) = undo(&self.moves[done_here.clone()], done_here.len());
        (renamed, left + not_done_here)
    }
}

impl Journal {
    /// As on a full disk.
    #[cfg(test)]
    pub fn refuse_writes(&mut self) {
        let path = self.log.path().clone();
        let mut read_only = JobLog::found(path.clone(), File::open(&path).unwrap());
        if let Some(sure) = self.log.end_of_job() {
            read_only = read_only.read_surely(sure);
        }
        // The file that holds the lock is forgotten open, so that the lock stays.
        std::mem::forget(std::mem::replace(&mut self.log, read_only));
    }

    #[cfg(test)]
    pub fn path(&self) -> &JobLogPath {
        self.log.path()
    }

    /// The renames could not all be undone, so the next start offers to put the files right. The
    /// lock goes with this Glimt.
    pub fn keep_on_disk(mut self) {
        self.log.keep_for_the_next_start();
    }

    /// All done, and kept on disk until the window has followed them with the marks and
    /// collections. The renames' folders and the plan's count of its steps are synced first, so
    /// that a start after a power cut finds either the renames done and counted, or a plan cut
    /// short that it asks about. When the count cannot be synced, it is told, the plan goes at
    /// once, and the window follows the renames without a plan to keep (`None`).
    pub fn into_renames_done(self) -> Option<RenamesDone> {
        let (done, every_file) = (self.moves.len(), pairs(&self.moves));
        // Nothing is added: the sync makes the counts written so far lasting.
        self.into_kept(&[], done, every_file)
    }

    /// All undone, and kept on disk until the window has followed the marks set at the new names
    /// back to the old ones (`left 0`). The renames' folders are synced first, and then the record.
    /// When it cannot be written, it is told, the plan goes at once, and `None` is returned.
    pub fn into_put_back(self) -> Option<RenamesDone> {
        self.into_kept(&[Record::Left(0)], 0, Vec::new())
    }

    /// Of its renames the first `left` were done, and the window follows the files `followed`
    /// (`RenamesDone::kept`). The renames' folders are synced first, and then `records`, which end
    /// the plan, so that the end never reaches the disk before the names it tells of. When the
    /// records cannot be written, it is told, the plan is dropped as it is, and `None` is returned.
    fn into_kept(
        mut self,
        records: &[Record],
        left: usize,
        followed: Moves,
    ) -> Option<RenamesDone> {
        tell_when_not_synced(sync_folders(&self.one_name_per_folder));
        if let Err(e) = self.log.add_records_synced(records) {
            crate::files::file_io::save_failed(crate::tf!(
                "Could not save {name}: {e}",
                name = escaped_name(&**self.log.path()),
                e
            ));
            return None;
        }
        self.when_dropped = WhenDropped::Kept;
        Some(RenamesDone::kept(self, left, followed))
    }
}

impl Drop for Journal {
    fn drop(&mut self) {
        let is_gone = match (self.log.end_of_job(), self.when_dropped) {
            (Some(sure), WhenDropped::Removed) => {
                remove_plan(self.log.path(), &self.one_name_per_folder, sure);
                false
            }
            (Some(sure), WhenDropped::RemovedAsFollowed) => remove_job_log(self.log.path(), sure),
            (None, _) | (Some(_), WhenDropped::Kept) => false,
        };
        // A plan that stays is followed again by a later start, so its names stay held.
        if let Some((names, _pointer)) = &self.names_held {
            names.hold(match is_gone {
                true => PlanHold::LetGo,
                false => PlanHold::UntilALaterStart,
            });
        }
    }
}

/// A plan of Rename Many whose renames are all done, held locked and kept on disk until the window
/// has followed them with the marks and collections, and removed after their writes
/// (`remove_once_followed`). Removed first, a kill before the marks are written would leave them at
/// the old names, in a swap on the other photo. Dropped without that, it stays, and the next start
/// follows it again (`jobs_cut_short_holding_their_names`), which is harmless done twice: the marks
/// are given from the marks the plan holds (`MarksWhenBegun`), and the entries of a swap go through
/// its hidden names (`EntriesFollowed`). Until it goes, the window holds its names back from every
/// change, mark and star (`hold_names`), as the second follow would undo one made meanwhile.
pub struct RenamesDone {
    /// It stays on disk when dropped (`WhenDropped::Kept`).
    plan: Journal,
    /// From the plan's records, of a plan found at a start. One that this window's job hands on has
    /// none, as this window follows the marks it knows, and one that a start's Finish or Leave
    /// names hands on has only those at the new names (`kept_until_followed`).
    marks: MarksWhenBegun,
    entries: EntriesFollowed,
    /// The files that the window follows, as (first name, name now): those the plan renamed, or of
    /// a plan whose names were left as they are, those that may be at the names left
    /// (`followed_when_left`).
    pairs: Moves,
    /// The photos whose old names were put back, as (new name, old name), whose marks set at the
    /// new name while the job ran go back with them (`rename_plan::marks_put_back`).
    put_back: Moves,
    /// The steps by which the entries of `pairs` follow through the hidden names of a plan that
    /// swaps or shifts names.
    halves: Option<crate::files::rename_plan::Halves>,
    /// Every old and new name of the plan's renames, done or not, which the window holds back until
    /// it goes (`hold_names`), as the start holds them (`names_held`).
    names: Vec<PathBuf>,
}

impl std::fmt::Debug for RenamesDone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RenamesDone")
            .field("plan", &self.path())
            .finish_non_exhaustive()
    }
}

impl RenamesDone {
    /// Of its renames the first `left` were done, and its window follows the files `followed`, as
    /// (first name, name now). What it follows and holds is set here from the whole plan, for every
    /// way a plan is kept: its job's end, its job's put back, a start's Finish, Put back and Leave,
    /// and a start after a kill.
    fn kept(plan: Journal, left: usize, followed: Moves) -> Self {
        RenamesDone {
            halves: crate::files::rename_plan::halves(&plan.moves, left, &followed),
            names: (plan.moves.iter())
                .flat_map(|(from, to)| [from.clone(), to.clone()])
                .collect(),
            pairs: followed,
            put_back: Vec::new(),
            plan,
            marks: MarksWhenBegun::default(),
            entries: EntriesFollowed::NotYet,
        }
    }

    /// Read surely at a start: `records` count the renames `moves` as all done, or as ended by a
    /// `left` record after the steps it names. Of two `marks` records of one step, the later
    /// counts: a start's Finish, and the answer that left the names, write the marks they began
    /// from after those of the job's start.
    fn found(log: JobLog, moves: Moves, records: &[Record], followed: Moves) -> RenamesDone {
        let left = left_after(records).unwrap_or(moves.len()).min(moves.len());
        // A swap left in its second half follows the steps done through its hidden names.
        let middle = middle_of_swap(&moves).filter(|middle| middle + 1 < left);
        let mut marks = MarksWhenBegun::default();
        let mut entries = EntriesFollowed::NotYet;
        for record in records {
            match record {
                Record::Marks {
                    number,
                    bits,
                    stars,
                } => {
                    // Only the old names of the steps done, whose marks the follow moves on.
                    if let Some((from, _)) = moves[..left].get(*number) {
                        marks.at_old_names.insert(from.clone(), (*bits, *stars));
                    }
                }
                Record::NewMarks {
                    number,
                    bits,
                    stars,
                } => {
                    if let Some((_, to)) = moves.get(*number) {
                        marks.at_new_names.insert(to.clone(), (*bits, *stars));
                    }
                }
                Record::Followed(_) => entries = EntriesFollowed::ToHiddenNames,
                _ => {}
            }
        }
        // Followed again, a mark that went back from a new name that held none before the job stays
        // where it went, as that name holds none again. One that held a mark is left out, as its
        // mark now would be taken for one set while the job ran (docs/adr/0006).
        let put_back = match left {
            0 => {
                let held_none = (marks.at_new_names.iter())
                    .filter(|(_, then)| **then == (0, 0))
                    .map(|(name, then)| (name.clone(), *then))
                    .collect();
                crate::files::rename_plan::marks_put_back(&pairs(&moves), &held_none)
            }
            _ => Vec::new(),
        };
        let plan = Journal {
            log,
            done: left,
            stepped: 0,
            one_name_per_folder: one_name_per_folder(&moves),
            middle_of_swap: middle,
            moves,
            when_dropped: WhenDropped::Kept,
            names_held: None,
        };
        let mut kept = RenamesDone::kept(plan, left, followed);
        (kept.put_back, kept.marks, kept.entries) = (put_back, marks, entries);
        kept
    }

    /// As (first name, last name), a swap's hidden names followed to their ends.
    pub fn pairs(&self) -> Vec<(PathBuf, PathBuf)> {
        self.pairs.clone()
    }

    /// As (new name, old name), for the photos whose old names the plan's renames put back, whose
    /// marks set at the new names while the job ran go back with them.
    pub fn marks_put_back(&self) -> Vec<(PathBuf, PathBuf)> {
        self.put_back.clone()
    }

    /// A plan of Glimt 0.114 and older has none at the old names.
    #[cfg(feature = "marks")]
    pub fn marks_when_begun(&self) -> &MarksWhenBegun {
        &self.marks
    }

    /// Of a plan that swaps or shifts names: the steps that give each file it follows its hidden
    /// name, and those that take it on to its new name. `None` for a plan whose entries follow in
    /// one go.
    pub fn halves(&self) -> Option<(Moves, Moves)> {
        self.halves.clone()
    }

    /// Back from every change, mark and star until the plan goes, and for the rest of the session
    /// when it stays for a later start. The window refuses by the hold returned
    /// (`App::are_free_of_jobs_cut_short`). The busy `pointer` shows until the plan goes or stays.
    pub fn hold_names(&mut self, pointer: crate::support::threads::Working) -> NamesOfAPlan {
        let held = NamesOfAPlan(std::sync::Arc::new(std::sync::Mutex::new((
            PlanHold::UntilFollowed,
            self.names.clone(),
        ))));
        self.plan.names_held = Some((held.clone(), pointer));
        held
    }

    /// As on a full disk.
    #[cfg(all(test, feature = "marks"))]
    pub fn refuse_writes(&mut self) {
        self.plan.refuse_writes();
    }

    pub fn entries_followed(&self) -> EntriesFollowed {
        self.entries
    }

    pub fn path(&self) -> &Path {
        self.plan.log.path()
    }

    /// Synced: every entry of the collections is past its old name, at the hidden name of the
    /// plan's first half (a `followed` record).
    pub fn note_entries_at_hidden_names(&mut self) -> std::io::Result<()> {
        let Some(middle) = self.plan.middle_of_swap else {
            return Ok(());
        };
        self.plan
            .log
            .add_records_synced(&[Record::Followed(middle)])?;
        self.entries = EntriesFollowed::ToHiddenNames;
        Ok(())
    }

    /// After the writes the window has sent to the thread of the user's folders (collections), and
    /// then after those it has sent to the thread of Glimt's own files (marks).
    pub fn remove_once_followed(self) {
        crate::files::file_io::write_later_in_user_folders(move || {
            crate::files::file_io::write_later(move || self.remove_as_followed());
        });
    }

    /// It goes as it is dropped.
    fn remove_as_followed(self) {
        let mut plan = self.plan;
        plan.when_dropped = WhenDropped::RemovedAsFollowed;
    }

    /// As the window does once it has followed the plan.
    #[cfg(test)]
    pub fn remove_now(self) {
        self.remove_as_followed();
    }
}

/// By `repair_cut_short`: how many files it renamed and how many it left, and the plan when it
/// finished the renames, kept until the window has followed them.
pub struct Repaired {
    pub renamed: usize,
    pub left: usize,
    pub finished: Option<RenamesDone>,
}

impl Repaired {
    /// A file of the plan was refused or could not be told, so nothing is renamed and the plan is
    /// asked about again.
    fn left_alone() -> Repaired {
        Repaired {
            renamed: 0,
            left: 1,
            finished: None,
        }
    }
}

/// The proof that a name is the old name of a step of a plan that was written down before the step,
/// whose records judge the file: the hidden name that a swap's own step gave a file
/// (`Journal::rename_step`), a step that the plan did itself and undoes (`Journal::undo_steps`), or
/// one put right or undone from the records of a plan that the start read under its lock
/// (`CutShort`, `repair_step`). Only this module makes one, so no other module can give a user's
/// file as a step of a plan (`Checked::step_of_a_plan`).
pub(crate) struct PlanStep<'a>(&'a Path);

impl<'a> PlanStep<'a> {
    pub(crate) fn path(&self) -> &'a Path {
        self.0
    }
}

/// The proof that a name is the hidden name that a delete for good, or Save As, put a sidecar aside
/// at, as its log notes it (an `aside` record), for the start that puts it right
/// (`give_back_from_hiding`, `sidecars_back_from_hiding`), or that a Rename Folder to another case
/// of the name put its folder at (a `via` record, `finished_through`). Only this module makes one,
/// so no other module can give a user's file as a sidecar put aside (`Checked::noted_aside`).
pub(crate) struct NotedAside<'a>(&'a Path);

impl<'a> NotedAside<'a> {
    pub(crate) fn path(&self) -> &'a Path {
        self.0
    }
}

/// A job log (`JobLog`) of the kind "delete", made only once a delete for good puts a sidecar
/// aside: for each such photo a `step` record, with its fingerprint, and an `aside` record for each
/// of its sidecars under a hidden name, written down before the sidecar is hidden, and a `done`
/// record once the photo went. It is removed in the delete's own thread as the job ends
/// (`remove_unless_kept`). Left on disk by a kill, it is found at the next start, which puts the
/// hidden sidecars right (`put_right_a_delete`). It is locked while in use, so the start of another
/// window leaves it alone. After a sudden end the marks may stay at the names of the files that
/// went (docs/adr/0011).
pub struct DeleteLog {
    /// Of the job logs, where the log is made at its first record.
    dir: PathBuf,
    /// Once made.
    log: Option<JobLog>,
    /// By which the later records of a file name it.
    steps: HashMap<PathBuf, usize>,
    /// Each with a `folder` record before the first step in it.
    folders: HashSet<PathBuf>,
    /// The first write of the log that failed, its making included, on a full disk say. The log
    /// takes no more records after it, and the delete goes on without them.
    failure: Option<std::io::Error>,
    /// The log stays on disk for a later start: it names a sidecar that may still be under its
    /// hidden name.
    has_names_left: bool,
}

impl DeleteLog {
    /// The files `paths`, which the log names, are gone. It is not synced: a power cut that loses
    /// it leaves a step without `done`, which the next starts read as a delete that may not have
    /// happened (`put_right_a_delete`).
    pub fn note_done(&mut self, paths: &[PathBuf]) {
        let done: Vec<Record> = (paths.iter())
            .filter_map(|path| self.steps.get(path))
            .map(|number| Record::Done(*number))
            .collect();
        self.write_records(&done, false);
    }

    /// Before a delete for good puts the sidecars of the file `photo` aside under hidden names,
    /// given as pairs `(sidecar, hidden)`: the photo's step, with its fingerprint and its folder,
    /// the first time, and an `aside` record for each. A kill before the delete deleted them or
    /// took them back leaves them under those names, which nothing else finds, and the photo, if
    /// still there, without its keywords. The next start puts them right
    /// (`sidecars_back_from_hiding`). The records are synced in one write, as a power cut could
    /// otherwise leave the sidecar hidden with no note of it on disk. The step is written only
    /// here, so a photo without a sidecar costs no write. A write that fails is kept for
    /// `take_failure`, and the files go all the same: a delete is how a full disk is cleared.
    pub fn note_aside(&mut self, photo: &Path, aside: &[(PathBuf, PathBuf)]) {
        if aside.is_empty() {
            return;
        }
        let mut records = Vec::new();
        let number = match self.steps.get(photo) {
            Some(&number) => number,
            None => {
                let folder = photo.parent().unwrap_or(Path::new("/"));
                if self.folders.insert(folder.to_path_buf()) {
                    records.extend(folder_record(folder));
                }
                let number = self.steps.len();
                self.steps.insert(photo.to_path_buf(), number);
                records.push(Record::Step {
                    number,
                    from: photo.to_path_buf(),
                    to: None,
                    fingerprint: crate::files::file_io::fingerprint(photo),
                });
                number
            }
        };
        records.extend(aside.iter().map(|(sidecar, hidden)| Record::Aside {
            number,
            sidecar: sidecar.clone(),
            hidden: hidden.clone(),
        }));
        self.write_records(&records, true);
    }

    /// Unless a write failed before. The first records make the log.
    fn write_records(&mut self, records: &[Record], is_synced: bool) {
        if self.failure.is_some() || records.is_empty() {
            return;
        }
        let log = match &mut self.log {
            Some(log) => log,
            None => match JobLog::start_new(&self.dir, "delete", &[]) {
                Ok(log) => self.log.insert(log),
                Err(e) => {
                    self.failure = Some(e);
                    return;
                }
            },
        };
        let added = match is_synced {
            true => log.add_records_synced(records),
            false => log.add_records(records),
        };
        #[cfg(test)]
        if is_synced && added.is_ok() {
            let path = log.path().to_path_buf();
            LOG_FILES_SYNCED.with_borrow_mut(|synced| synced.push(path));
        }
        self.failure = added.err();
    }

    /// The first write of the log that failed.
    pub fn take_failure(&mut self) -> Option<std::io::Error> {
        self.failure.take()
    }

    /// A sidecar of `photo`, a photo that stays, may still be under its hidden name: the rename
    /// that hides it or gives it back failed, and on a share that lost its answer it may have been
    /// done all the same. The next start gives it back when the photo is still there as the log
    /// knew it. The photo is written down as kept, synced, so that a later start does not take it
    /// for one that the delete deleted when the user has moved it away since, and does not delete
    /// its hidden sidecar. A write that fails is kept, as in `note_aside`.
    pub fn keep_for_a_later_start(&mut self, photo: &Path) {
        self.keep_log_for_a_later_start();
        if let Some(&number) = self.steps.get(photo) {
            self.write_records(&[Record::Kept(number)], true);
        }
    }

    /// Synced, without keeping the log after the job: the sidecars of `photo` stay under their
    /// hidden names, and a start after a kill tells them rather than delete them. A write that
    /// fails is kept, as in `note_aside`.
    pub fn note_kept(&mut self, photo: &Path) {
        if let Some(&number) = self.steps.get(photo) {
            self.write_records(&[Record::Kept(number)], true);
        }
    }

    /// Without a photo written down as kept: for a photo deleted when the look after the delete
    /// failed and the rename back of a sidecar failed too, so that the sidecar may still be hidden.
    pub fn keep_log_for_a_later_start(&mut self) {
        if let Some(log) = &mut self.log {
            log.keep_for_the_next_start();
        }
        self.has_names_left = true;
    }

    /// The log stays for a later start when it names a sidecar that may still be under its hidden
    /// name. It is then dropped, which lets go of its lock. The delete has synced each sidecar it
    /// gave back before this.
    pub fn remove_unless_kept(self) {
        if let Some(log) = self.log
            && !self.has_names_left
        {
            log.remove_log();
        }
    }
}

/// In the folder of job logs `dir`. It is made, locked and with its header on disk, at its first
/// record (`DeleteLog::note_aside`).
pub fn delete_log_in(dir: &Path) -> DeleteLog {
    DeleteLog {
        dir: dir.to_path_buf(),
        log: None,
        steps: HashMap::new(),
        folders: HashSet::new(),
        failure: None,
        has_names_left: false,
    }
}

/// Of a Rename Folder of `folder` to `to` ("rename-folder"), with the folder's device and inode,
/// and the hidden name `via` that a rename to another case of the name goes through. Every record
/// is on disk before this returns, so that the next start after a kill between the two renames
/// finishes them (`folder_job_done`). A Rename Folder in one step keeps no log (docs/adr/0011).
pub fn start_folder_log(
    dir: &Path,
    folder: &Path,
    to: &Path,
    via: &Path,
) -> std::io::Result<JobLog> {
    let mut records: Vec<Record> = Vec::new();
    // The folders that hold it before and after too, so that a start can tell them from an empty
    // mount point at their path (`job_decisions::is_gone`).
    let mut noted: Vec<&Path> = vec![folder];
    for path in [folder, to] {
        noted.extend(path.parent().filter(|p| !noted.contains(p)));
    }
    records.extend(noted.into_iter().flat_map(folder_record));
    records.push(Record::Tree {
        from: folder.to_path_buf(),
        to: Some(to.to_path_buf()),
    });
    records.push(Record::Via {
        hidden: via.to_path_buf(),
    });
    JobLog::start_new(dir, "rename-folder", &records)
}

/// A Rename Folder as a kill left it: a folder at the hidden name of its `via` record is renamed on
/// to its new name, or back to its old one when that is taken (`finished_through`). A log without
/// `via`, which Glimt 0.123 and older also wrote for a rename in one step, has nothing left to do.
/// The hidden name counts as free only when `job_decisions::is_gone` is sure of it by the folder
/// records, so a card not mounted, or an empty mount point at its folder, keeps the log for a later
/// start, and the folder is never left under the hidden name without its log. No marks follow
/// (docs/adr/0011).
fn folder_job_done(records: &[Record]) -> AtStart<()> {
    let tree = records.iter().rev().find_map(|record| match record {
        Record::Tree { from, to } => Some((from.as_path(), to.as_deref())),
        _ => None,
    });
    let via = records.iter().rev().find_map(|record| match record {
        Record::Via { hidden } => Some(hidden.as_path()),
        _ => None,
    });
    let (Some(hidden), Some((from, Some(to)))) = (via, tree) else {
        return Ok(());
    };
    let obs = observe(folders_noted(records), &[hidden], &[]);
    match job_decisions::is_gone(&obs, hidden) {
        Ok(true) => Ok(()),
        Ok(false) => finished_through(hidden, from, to),
        Err(_) => Err(CannotTell),
    }
}

/// The folder at `hidden`, where a kill between the two renames of a Rename Folder to another case
/// of its name left it, on to `to`, or back to `from` when `to` is taken. `CannotTell` when both
/// renames failed, or the folder's sync did, so that the log stays for a later start.
fn finished_through(hidden: &Path, from: &Path, to: &Path) -> AtStart<()> {
    use crate::files::file_io::rename_never_over;
    let noted = || Checked::noted_aside(NotedAside(hidden));
    let (renamed, at) = match rename_never_over(noted(), to).outcome() {
        StepOutcome::Done(renamed) => (renamed, to),
        StepOutcome::NotDone(e) if e.is_name_taken() => {
            match rename_never_over(noted(), from).outcome() {
                StepOutcome::Done(back) => (back, from),
                StepOutcome::NotDone(_) | StepOutcome::MaybeDone(_) => return Err(CannotTell),
            }
        }
        StepOutcome::NotDone(_) | StepOutcome::MaybeDone(_) => return Err(CannotTell),
    };
    // The log goes once the name is on disk.
    renamed.sync_folder_of(at).map_err(|_| CannotTell)
}

/// The job logs in `dir` that no running window holds locked, which Glimt was killed during. A
/// delete's log (`put_right_a_delete`) and a Rename Folder's (`folder_job_done`) are put right and
/// removed here, and a Rename Many's plan is followed or asked about. A log of
/// `job_log::DROPPED_JOB_KINDS` is removed unread. A log that the start cannot finish stays as it
/// was found.
///
/// First it gives `hold` the names that the plans of Rename Many hold (`names_held`), so that the
/// window holds them back while it looks, which on a share that stopped answering takes as long as
/// the share does: a photo renamed at a plan's name meanwhile would take the marks that the plan
/// follows to it. A delete's and a Rename Folder's log hold no names, as their marks are best
/// effort after a sudden end (docs/adr/0011). Returns also the plans of Rename Many whose renames
/// are all done, which the window follows (`RenamesDone`), and the names that the plans which stay
/// for a later start still hold, for the rest of the session (`LogAfterTheStart`).
pub fn jobs_cut_short_holding_their_names(
    dir: &JobsFolder,
    hold: impl FnOnce(Vec<PathBuf>),
) -> (Vec<RenamesDone>, Vec<PathBuf>) {
    // A log of a kind that `read_at_start` has no reader for is not found here: it is kept on disk
    // and told by `logs_left_by_a_kill`.
    let found = crate::files::job_log::logs_left_by_a_kill(dir);
    let names: Vec<Vec<PathBuf>> = (found.iter())
        .map(|found| match found.read_as {
            ReadAtStart::Rename => names_held(&found.records),
            ReadAtStart::Delete | ReadAtStart::Folder => Vec::new(),
        })
        .collect();
    hold(names.concat());
    let mut renamed = Vec::new();
    // The names that the logs which stay for a later start still hold, and whether this start could
    // not tell what the job of any of them had done.
    let (mut kept, mut is_any_kept) = (Vec::new(), false);
    for (found, names) in found.into_iter().zip(names) {
        let left = match found.read_as {
            ReadAtStart::Delete => {
                let records = delete_records(&found.records);
                match put_right_a_delete(found.log, records) {
                    true => LogAfterTheStart::Kept(names),
                    false => LogAfterTheStart::Done,
                }
            }
            // A log whose folder cannot be looked at now stays for a later start.
            ReadAtStart::Folder => match Sure::of(&folder_job_done(&found.records)) {
                Some(sure) => {
                    remove_job_log(found.log.path(), sure);
                    LogAfterTheStart::Done
                }
                None => LogAfterTheStart::Kept(names),
            },
            ReadAtStart::Rename => match renames_done_found(found) {
                PlanAtStart::Followed(plan) => {
                    renamed.push(*plan);
                    LogAfterTheStart::Done
                }
                PlanAtStart::AskedAbout => LogAfterTheStart::Done,
                PlanAtStart::Kept => LogAfterTheStart::Kept(names),
            },
        };
        match left {
            LogAfterTheStart::Done => {}
            LogAfterTheStart::Kept(names) => {
                kept.extend(names);
                is_any_kept = true;
            }
        }
    }
    // A log kept without a word would stay for ever unseen, as on a card that the start can never
    // tell, with the marks of its files at their old names.
    if is_any_kept {
        crate::files::file_io::save_failed(crate::tf!(
            "{folder} holds logs of jobs that Glimt stopped during, which this start could not finish yet. They are kept, with the marks and stars of their files, for a later start.",
            folder = escaped_name(&**dir)
        ));
    }
    (renamed, kept)
}

/// In a test's job logs, as `jobs_cut_short_holding_their_names` finds them.
#[cfg(test)]
pub fn renames_done_in(dir: &Path) -> Vec<RenamesDone> {
    jobs_cut_short_holding_their_names(&JobsFolder::in_a_test(dir), |_| {}).0
}

/// For the plan `found`, held locked. One whose renames are all done
/// (`job_decisions::renames_are_done`) was ended by its job, or by a start's Finish, and kept until
/// the window had followed them, which a kill cut short. A sidecar written at another name of a
/// photo goes to the photo's new name first, as after a Finish
/// (`unplanned_sidecars_follow_their_photos`). A plan whose names were answered for is followed as
/// `left_plan_found` says, and kept when it cannot be. A plan that cannot be read as one (a step
/// with no new name) is kept and told by its file. Any other plan, also one whose names cannot be
/// told now, is let go of here and asked about (`cut_short_plans`).
fn renames_done_found(found: crate::files::job_log::FoundLog) -> PlanAtStart {
    // Only a plan of Rename Many is read here (`read_at_start`), so `None` is a damaged one.
    let Some((moves, done, known)) = rename_records(found.job, &found.records) else {
        crate::files::file_io::save_failed(crate::tf!(
            "{name}: {e}",
            name = escaped_name(&**found.log.path()),
            e = crate::support::lang::tr("the file looks incomplete or damaged")
        ));
        return PlanAtStart::Kept;
    };
    if let Some(left) = left_after(&found.records) {
        return match left_plan_found(found, moves, left, &known) {
            Some(plan) => PlanAtStart::Followed(Box::new(plan)),
            None => PlanAtStart::Kept,
        };
    }
    let names: Vec<&Path> = (moves.iter())
        .flat_map(|(a, b)| [a.as_path(), b.as_path()])
        .collect();
    // A hidden name is in two steps, and is not a pair of names that fold together.
    let unique: std::collections::HashSet<&Path> = names.iter().copied().collect();
    let folding = names_that_fold_together(unique.into_iter());
    let obs = observe(folders_noted(&found.records), &names, &[])
        .with_spellings(folding.into_iter(), crate::files::file_io::names_in_folder);
    let decided = job_decisions::renames_are_done(&moves, done, &obs);
    let Some(sure) = Sure::of(&decided) else {
        return PlanAtStart::AskedAbout;
    };
    if decided != Ok(true) || !holds_the_marks_it_follows_from(&found.records) {
        return PlanAtStart::AskedAbout;
    }
    unplanned_sidecars_follow_their_photos(&moves, |file| file.last().copied());
    let log = found.log.read_surely(sure);
    let every_file = pairs(&moves);
    let plan = RenamesDone::found(log, moves, &found.records, every_file);
    PlanAtStart::Followed(Box::new(plan))
}

/// The plan `found`, of the renames `moves` whose names the user left as they are after its first
/// `left` steps (a `left` record): a kill came before the window had followed it. The files
/// followed are those that may be at the names left, as when the names were left
/// (`followed_when_left`), with `known`, the fingerprints of the steps' photos. `None` for one
/// whose names cannot be told now, as on a card not mounted, which stays for a later start.
fn left_plan_found(
    found: crate::files::job_log::FoundLog,
    moves: Moves,
    left: usize,
    known: &[Option<FileFingerprint>],
) -> Option<RenamesDone> {
    let files = files_of(&moves, left.min(moves.len()), known);
    let (followed, told) =
        followed_when_left(&moves, folders_noted(&found.records), &files).ok()?;
    let sure = Sure::of(&told)?;
    // A plan put back follows no marks from its old names, only those back from its new ones.
    if left > 0 && !holds_the_marks_it_follows_from(&found.records) {
        return None;
    }
    let log = found.log.read_surely(sure);
    Some(RenamesDone::found(log, moves, &found.records, followed))
}

/// By a `left` record: the steps after which the names were left as they are. `None` for a plan
/// without one.
fn left_after(records: &[Record]) -> Option<usize> {
    (records.iter()).find_map(|record| match record {
        Record::Left(count) => Some(*count),
        _ => None,
    })
}

/// At its old names (`marks` records), so that a second follow after a kill gives the same marks. A
/// plan of Glimt 0.114 and older holds none: followed twice, a swap's marks would go back to the
/// other photo, so it is asked about as one cut short, and a Finish writes them
/// (`kept_until_followed`). Without marks built in, every plan holds what it needs.
fn holds_the_marks_it_follows_from(records: &[Record]) -> bool {
    !cfg!(feature = "marks") || (records.iter()).any(|r| matches!(r, Record::Marks { .. }))
}

/// The names of the user's files and folders in the `records` of a job log: the old and the new
/// name of each step, and of each folder renamed.
fn names_held(records: &[Record]) -> Vec<PathBuf> {
    (records.iter())
        .flat_map(|record| match record {
            Record::Step { from, to, .. } | Record::Tree { from, to } => [Some(from), to.as_ref()],
            Record::Via { hidden } => [Some(hidden), None],
            _ => [None, None],
        })
        .flatten()
        .cloned()
        .collect()
}

/// `None` for a kind of job it has no reader for. `every_job_kind_is_read_at_start` fails when a
/// kind of `JOB_KINDS` has none.
pub(crate) fn read_at_start(job: &str) -> Option<ReadAtStart> {
    match job {
        "delete" => Some(ReadAtStart::Delete),
        "rename-folder" => Some(ReadAtStart::Folder),
        "rename" => Some(ReadAtStart::Rename),
        _ => None,
    }
}

/// With the folder `dir` of a test's logs. Returns the names that the plans it kept for a later
/// start still hold.
#[cfg(test)]
pub fn start_on(dir: &Path) -> Vec<PathBuf> {
    jobs_cut_short_holding_their_names(&JobsFolder::in_a_test(dir), |_| {}).1
}

/// The delete whose log `log` says `records`, found at the start. The log is removed, or left as it
/// was found for a later start when it names a file that this start could not tell about. Returns
/// whether the log stays.
///
/// A file still there as the log knew it takes back its sidecars from a hidden name that the delete
/// put them aside under (`sidecars_back_from_hiding`). A sidecar put aside of a file that went,
/// whose step is `done`, goes too (`job_decisions::sort_deleted`). A photo that the delete kept
/// (`DeleteLog::keep_for_a_later_start`) never counts as one that went, because the user may have
/// moved it away after the delete. No marks are forgotten (docs/adr/0011).
///
/// A step that has no `done` may have been cut by the kill before its photo went or after. Its
/// photo takes its sidecar back beside its name, untold, also when it is gone. A look that fails
/// keeps everything for the next start.
fn put_right_a_delete(log: JobLog, records: DeleteRecords) -> bool {
    let r = &records;
    let names: Vec<&Path> = r.names.iter().map(PathBuf::as_path).collect();
    let obs = observe(r.folders.clone(), &names, &[]);
    let DeleteSorted {
        gone,
        stayed,
        not_as_left,
        mut untold,
    } = job_decisions::sort_deleted(r, &obs);
    let (still_hidden, unseen) = sidecars_back_from_hiding(&r.aside, &gone, &stayed, &not_as_left);
    untold.extend(still_hidden.iter().chain(&unseen).cloned());
    // A log whose every name the start could tell about goes.
    let is_told = untold.is_empty().then_some(()).ok_or(CannotTell);
    match Sure::of(&is_told) {
        Some(sure) => {
            log.read_surely(sure).remove_log();
            false
        }
        None => true,
    }
}

/// Each sidecar that a delete for good put aside under a hidden name, as its log notes them,
/// `noted`, as (photo, sidecar, hidden name) (`DeleteLog::note_aside`), when Glimt was killed
/// before the delete deleted it or took it back:
/// - It comes back beside its photo, never over a file, when the photo is among those that
///   `stayed`: still there as the log's list knew it.
/// - It is deleted when the photo is among those `gone`, as the delete would have done.
/// - It stays hidden, and the hidden name is told, once, as the log goes, when the photo is among
///   those `not_as_left`: a photo the delete kept and the user moved away since, and a photo
///   changed or written anew since.
/// - Any other stays hidden: a photo that cannot be told about yet, whose log stays too, and a
///   different file that took the photo's name since, which must not get the keywords of the photo
///   deleted.
///
/// Only a hidden name that `file_io::tmp_path` gives, beside the photo, is touched. A failure is
/// told. Returns the photos whose sidecar may still be hidden, as its rename back failed in a way
/// that a later start may not meet, and those, among the photos that went or are not as left, whose
/// hidden name could not be looked at, so that the log stays for them.
fn sidecars_back_from_hiding(
    noted: &[[PathBuf; 3]],
    gone: &[PathBuf],
    stayed: &[PathBuf],
    not_as_left: &[PathBuf],
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    use crate::files::file_io::{TMP_PREFIX, save_failed};
    use std::collections::HashSet;
    let (mut still_hidden, mut unseen) = (Vec::new(), Vec::new());
    let (gone, stayed, not_as_left): (HashSet<&PathBuf>, HashSet<&PathBuf>, HashSet<&PathBuf>) = (
        gone.iter().collect(),
        stayed.iter().collect(),
        not_as_left.iter().collect(),
    );
    let photos: Vec<PathBuf> = noted.iter().map(|[photo, _, _]| photo.clone()).collect();
    let _locks = crate::metadata::xmp::lock_sidecars(&photos);
    for [photo, side, hidden] in noted {
        let folder = photo.parent();
        let is_hidden_beside = (hidden.file_name())
            .is_some_and(|name| name.as_bytes().starts_with(TMP_PREFIX.as_bytes()))
            && hidden.parent() == folder
            && side.parent() == folder;
        if !is_hidden_beside {
            continue;
        }
        if !is_surely_there(hidden) {
            // A look that failed is no answer. A photo that stayed is written down as kept, so that
            // a later start that finds it moved away does not delete its sidecar.
            if !is_surely_gone(hidden) {
                if stayed.contains(photo) {
                    still_hidden.push(photo.clone());
                } else if gone.contains(photo) || not_as_left.contains(photo) {
                    unseen.push(photo.clone());
                }
            }
            continue;
        }
        let put_right = if stayed.contains(photo) {
            if give_back_from_hiding(photo, side, hidden) {
                still_hidden.push(photo.clone());
            }
            continue;
        } else if gone.contains(photo) {
            // One that may still be there is told, and stays under its hidden name, which no file
            // takes.
            remove_noted_aside(hidden)
        } else if not_as_left.contains(photo) {
            save_failed(crate::tf!(
                "{photo} is not there as the delete left it, so its sidecar {sidecar} stays under the hidden name {hidden}",
                photo = escaped_name(photo),
                sidecar = escaped_name(side),
                hidden = escaped_name(hidden)
            ));
            continue;
        } else {
            continue;
        };
        if let Err(e) = put_right {
            save_failed(crate::tf!("{name}: {e}", name = escaped_name(side), e));
        }
    }
    (still_hidden, unseen)
}

/// The sidecar that a delete for good put aside under the name `hidden`, as the log notes it, of a
/// photo that went. A remove that may have been done is given as one that was not, so that its
/// caller tells it by the sidecar's own name, and the log goes all the same.
fn remove_noted_aside(hidden: &Path) -> Result<(), crate::files::file_io::StepError> {
    let aside = Checked::noted_aside(NotedAside(hidden));
    match crate::files::file_io::remove_checked(aside).outcome() {
        StepOutcome::Done(_) => Ok(()),
        StepOutcome::NotDone(e) | StepOutcome::MaybeDone(e) => Err(e),
    }
}

/// The sidecar `side` of `photo`, a photo that stayed, gets its own name back from the name
/// `hidden`, never over a file, on disk before the log goes. A sidecar under both names, which a
/// share that linked it and lost the answer of the unlink leaves, loses its hidden name. One whose
/// own name another file has taken since, such as a sidecar written for the photo after the delete,
/// stays hidden, and both names are told. Returns whether the sidecar may still be hidden after an
/// error that a later start may not meet, such as a share that did not answer
/// (`StepOutcome::MaybeDone`), so that the log stays for it. A lasting refusal, such as a disk
/// mounted read-only, is told once with the hidden name, as every later start would only tell it
/// again. Each failure is told.
fn give_back_from_hiding(photo: &Path, side: &Path, hidden: &Path) -> bool {
    use crate::files::file_io::{rename_never_over, save_failed};
    let noted = || Checked::noted_aside(NotedAside(hidden));
    let given_back = match rename_never_over(noted(), side).outcome() {
        StepOutcome::Done(renamed) => renamed.sync_folder_of(side),
        // A second name of the sidecar, which `rename_step` takes away as Rename Many's does.
        StepOutcome::NotDone(e)
            if e.is_name_taken() && same_file_by_opening(hidden, side).is_some() =>
        {
            match rename_step(noted(), side).outcome() {
                StepOutcome::Done(renamed) => {
                    renamed.stands_alone(StandsAlone::SecondNameRemoved);
                    Ok(())
                }
                // A second name that may still be there is told, and the sidecar is under its own
                // name all the same.
                StepOutcome::NotDone(e) | StepOutcome::MaybeDone(e) => Err(std::io::Error::from(e)),
            }
        }
        StepOutcome::NotDone(e) if e.is_name_taken() => {
            save_failed(crate::tf!(
                "The name {sidecar} is taken by another file now, so the sidecar put aside stays under the hidden name {hidden}",
                sidecar = escaped_name(side),
                hidden = escaped_name(hidden)
            ));
            return false;
        }
        StepOutcome::NotDone(e) => {
            let e = may_be_hidden(e, photo, hidden);
            save_failed(crate::tf!("{name}: {e}", name = escaped_name(side), e));
            return false;
        }
        StepOutcome::MaybeDone(e) => {
            let e = may_be_hidden(e, photo, hidden);
            save_failed(crate::tf!("{name}: {e}", name = escaped_name(side), e));
            return true;
        }
    };
    if let Err(e) = given_back {
        save_failed(crate::tf!("{name}: {e}", name = escaped_name(side), e));
    }
    false
}

/// The error `e` of a rename that was to hide a sidecar of `photo` under the name `hidden`, or to
/// give it back its own name from there, with that hidden name in it. The rename may have been done
/// all the same, on a share that lost its answer, so the sidecar may be under either name, and
/// nothing guesses which.
pub(crate) fn may_be_hidden(
    e: impl crate::support::format::Shown,
    photo: &Path,
    hidden: &Path,
) -> std::io::Error {
    std::io::Error::other(crate::tf!(
        "it may be under the hidden name {hidden} now; if {photo} is still there and this sidecar is not at its own name, give it back that name ({e})",
        hidden = escaped_name(hidden),
        photo = escaped_name(photo),
        e
    ))
}

/// With its device and inode now, or none where the look fails. The inode is 0, which no folder
/// has, where its file system does not keep a folder's inode across mounts (FAT, exFAT,
/// `DiskFacts::inodes_last`) or its type is not known. Then only the device is compared. After it
/// come:
/// - `in-file-system`, where the folder is in its file system (`place_in_file_system`), which tells
///   it from an empty mount point at its path or above it;
/// - `volume` (`volume_of`), on any file system on a block device that has a name in
///   /dev/disk/by-uuid (FAT, ext4, NTFS, ...), so that a start can tell the card or stick from
///   another one at the same path, and find it again under another device number. A share, FUSE
///   without a block device and tmpfs have no such name, and are told by their device;
/// - `medium` (`medium_of`), on a block device whose medium is known, which tells the card from
///   another one in the same reader also where no volume can be read, as in a Flatpak's sandbox.
fn folder_record(folder: &Path) -> Vec<Record> {
    let is_lasting = crate::files::file_io::disk_facts(folder).inodes_last();
    let Some((Some((device, inode)), _, _)) =
        crate::files::file_io::fingerprint_of_file_read(folder)
    else {
        return Vec::new();
    };
    let mut records = vec![Record::Folder {
        path: folder.to_path_buf(),
        device,
        inode: if is_lasting { inode } else { 0 },
    }];
    if let Some(volume) = volume_of(folder, device) {
        let path = folder.to_path_buf();
        records.push(Record::Volume { path, volume });
    }
    if let Some(medium) = medium_of(folder, device) {
        let path = folder.to_path_buf();
        records.push(Record::Medium { path, medium });
    }
    if let Some(in_file_system) = place_in_file_system(folder) {
        let path = folder.to_path_buf();
        records.push(Record::InFileSystem {
            path,
            in_file_system,
        });
    }
    records
}

/// Now (`file_io::path_in_file_system`), and `None` where that is not known. A test gives it with
/// `TEST_MOUNTS_SHOWING` instead.
fn place_in_file_system(folder: &Path) -> Option<PathBuf> {
    #[cfg(test)]
    {
        TEST_MOUNTS_SHOWING.with_borrow(|mounts| {
            let (at, shows) = (mounts.iter())
                .filter(|(at, _)| folder.starts_with(at))
                .max_by_key(|(at, _)| at.as_os_str().len())?;
            Some(shows.join(folder.strip_prefix(at).ok()?))
        })
    }
    #[cfg(not(test))]
    {
        crate::files::file_io::path_in_file_system(folder)
    }
}

/// Now (`file_io::medium_of_device`), and `None` where it is not known. A test gives it with
/// `TEST_MEDIA` instead.
fn medium_of(folder: &Path, device: u64) -> Option<String> {
    #[cfg(test)]
    {
        let _ = device;
        TEST_MEDIA.with_borrow(|media| {
            (media.iter().find(|(at, _)| folder.starts_with(at))).map(|(_, m)| m.clone())
        })
    }
    #[cfg(not(test))]
    {
        let _ = folder;
        crate::files::file_io::medium_of_device(device)
    }
}

/// The id of this boot. A test's boot is `b007`.
fn boot_now() -> Option<&'static str> {
    #[cfg(test)]
    {
        Some("b007")
    }
    #[cfg(not(test))]
    {
        crate::files::file_io::boot_id()
    }
}

/// A test gives it with `TEST_VOLUMES` instead, and gets `None` for a folder it gave none. It waits
/// for the disk.
fn volume_of(folder: &Path, device: u64) -> Option<std::ffi::OsString> {
    #[cfg(test)]
    {
        let _ = device;
        VOLUME_LOOKS.set(VOLUME_LOOKS.get() + 1);
        TEST_VOLUMES.with_borrow(|volumes| {
            (volumes.iter().find(|(at, _)| folder.starts_with(at))).map(|(_, v)| v.clone())
        })
    }
    #[cfg(not(test))]
    {
        let _ = folder;
        crate::files::file_io::volume_of_device(device)
    }
}

/// Looks once at everything a start needs to decide about a log that noted the folders `noted`: the
/// `folders`, the folders of the `names` and the `names`, in the order of `Observations::look`. The
/// volumes are read once for the log, and a volume found is looked up afresh for each folder
/// (`VolumesNow::is_still_on_device`), so that a card swapped meanwhile under the same device
/// number is not taken for the one noted (#284). It waits for the disk.
fn observe(
    noted: HashMap<PathBuf, FolderNoted>,
    names: &[&Path],
    folders: &[&Path],
) -> Observations {
    // A log that noted no folder is read by the names alone, and needs no look at a disk.
    let volumes = (!noted.is_empty()).then(VolumesNow::read);
    Observations::look(
        noted,
        folders.iter().copied(),
        names,
        |folder| look_at_folder(folder, volumes.as_ref()),
        name_seen,
        boot_now().map(str::to_owned),
    )
}

/// Not through a link. Only NotFound is `Gone`. A test can run `BEFORE_THE_NAMES` before the first
/// name is looked at.
fn name_seen(path: &Path) -> Seen {
    #[cfg(test)]
    if let Some(between) = BEFORE_THE_NAMES.take() {
        between();
    }
    match crate::files::file_io::fingerprint_if_there(path) {
        Ok(Some(fingerprint)) => Seen::There(fingerprint),
        Ok(None) => Seen::Gone,
        Err(_) => Seen::CannotTell,
    }
}

/// Whether it is surely gone, surely a folder, and its device and inode with the disk on that
/// device (`disk_now`). `volumes` is `None` for a log that noted no folder, whose disk is never
/// compared.
fn look_at_folder(folder: &Path, volumes: Option<&Option<VolumesNow>>) -> FolderSeen {
    let is_gone = is_surely_gone(folder);
    let is_dir = is_surely_dir(folder);
    let key = match key_now(folder) {
        None => KeySeen::Failed,
        Some(None) => KeySeen::NoKey,
        Some(Some((device, inode))) => KeySeen::Key {
            device,
            inode,
            disk: volumes
                .map(|v| disk_now(folder, device, v.as_ref()))
                .unwrap_or_default(),
        },
    };
    FolderSeen {
        is_gone,
        is_dir,
        key,
    }
}

/// On the device `device` of `folder`. `volumes` is `None` when they could not be read. Only this
/// function looks these up for a start (`source_rules::one_rule_tells_the_folder_a_log_noted`).
fn disk_now(folder: &Path, device: u64, volumes: Option<&VolumesNow>) -> DiskNow {
    let volume = volumes.and_then(|volumes| volumes.volume_of_folder(folder, device));
    let is_volume_still_on_device = (volume.as_deref())
        .is_some_and(|volume| VolumesNow::is_still_on_device(volume, folder, device));
    DiskNow {
        place: place_in_file_system(folder),
        medium: medium_of(folder, device),
        volume,
        is_volume_still_on_device,
        are_volumes_readable: volumes.is_some(),
        is_on_a_block_device: is_on_a_block_device(folder, device),
    }
}

/// A disk, card or stick, whose number the next one in the same reader or port gets. A test gives a
/// folder one with `ON_A_BLOCK_DEVICE`.
fn is_on_a_block_device(folder: &Path, device: u64) -> bool {
    #[cfg(test)]
    {
        let _ = device;
        ON_A_BLOCK_DEVICE.with_borrow(|on| on.iter().any(|at| folder.starts_with(at)))
    }
    #[cfg(not(test))]
    {
        let _ = folder;
        // A share, FUSE without a disk, tmpfs, overlay and btrfs get numbers of major 0.
        libc::major(device) != 0
    }
}

/// The device and the inode that `folder` has now, through a link: `None` when the look fails, and
/// `Some(None)` when its file system gives none.
fn key_now(folder: &Path) -> Option<Option<(u64, u64)>> {
    let (key, _, _) = crate::files::file_io::fingerprint_of_file_read(folder)?;
    let Some((device, inode)) = key else {
        return Some(None);
    };
    #[cfg(test)]
    if ON_ANOTHER_DEVICE.with_borrow(|moved| moved.iter().any(|m| m == folder)) {
        return Some(Some((device.wrapping_add(1), inode)));
    }
    Some(Some((device, inode)))
}

/// With no marks known, as a plan of Glimt 0.98 has none.
#[cfg(test)]
pub fn start_journal(dir: &Path, moves: &[(PathBuf, PathBuf)]) -> std::io::Result<Journal> {
    start_journal_of(dir, moves.to_vec(), &MarksWhenBegun::default())
}

/// For a test that plans its own renames.
#[cfg(all(test, feature = "marks"))]
pub fn start_journal_marked(
    dir: &Path,
    moves: &[(PathBuf, PathBuf)],
    marks: &MarksWhenBegun,
) -> std::io::Result<Journal> {
    start_journal_of(dir, moves.to_vec(), marks)
}

/// The renames of `plan`, written down in `dir`, the folder of the job logs, as a job log of the
/// kind "rename", locked and on disk with its name, before the first of them is done. Each step has
/// the fingerprint of the photo it moves (`known_fingerprints`), a `new-marks` record when its new
/// name is among the `marks` at the new names (`read_marks_at_new_names`), and a `marks` record
/// when its old name is among those at the old names, by which a start gives the photo its marks
/// again (`RenamesDone`). After an error the renames are not started: without the plan, a crash
/// halfway would leave names that no start puts right. A plan not written whole is removed
/// (`JobLog::start`), because finishing a plan left half written would undo renames done without
/// it.
pub(crate) fn start_journal_with_marks(
    dir: &Path,
    plan: &RenamePlan,
    marks: &MarksWhenBegun,
) -> std::io::Result<Journal> {
    start_journal_of(dir, plan.moves().to_vec(), marks)
}

/// As `start_journal_with_marks` says.
fn start_journal_of(
    dir: &Path,
    moves: Vec<(PathBuf, PathBuf)>,
    marks: &MarksWhenBegun,
) -> std::io::Result<Journal> {
    let names = one_name_per_folder(&moves);
    // Before the steps, so that a start can tell them from an empty mount point at their path
    // (`job_decisions::is_gone`).
    let mut records: Vec<Record> = (names.iter())
        .filter_map(|name| name.parent())
        .flat_map(folder_record)
        .collect();
    records.extend(rename_steps(&moves, &known_fingerprints(&moves)));
    for (number, (_, to)) in moves.iter().enumerate() {
        if let Some(&(bits, stars)) = marks.at_new_names.get(to) {
            records.push(Record::NewMarks {
                number,
                bits,
                stars,
            });
        }
    }
    records.extend(marks_records(&moves, &marks.at_old_names));
    Ok(Journal {
        log: JobLog::start_new(dir, "rename", &records)?,
        done: 0,
        stepped: 0,
        one_name_per_folder: names,
        middle_of_swap: middle_of_swap(&moves),
        moves,
        when_dropped: WhenDropped::Removed,
        names_held: None,
    })
}

/// For each step of `moves` whose old name is among `at_old_names`.
fn marks_records(moves: &[(PathBuf, PathBuf)], at_old_names: &MarksAtOldNames) -> Vec<Record> {
    (moves.iter().enumerate())
        .filter_map(|(number, (from, _))| {
            let &(bits, stars) = at_old_names.get(from)?;
            Some(Record::Marks {
                number,
                bits,
                stars,
            })
        })
        .collect()
}

/// Each with the fingerprint at its place in `known`, and with none where `known` has none.
fn rename_steps(moves: &[(PathBuf, PathBuf)], known: &[Option<FileFingerprint>]) -> Vec<Record> {
    (moves.iter().enumerate())
        .map(|(number, (from, to))| Record::Step {
            number,
            from: from.clone(),
            to: Some(to.clone()),
            fingerprint: known.get(number).copied().flatten(),
        })
        .collect()
}

/// The photo each of `moves` moves, by its fingerprint now: one for each step, and `None` where no
/// file is there and for a sidecar. A sidecar follows its photo by name and is not tied to its
/// file, because Glimt itself writes it anew when a keyword is saved after "Later", and the repair
/// would then be refused at every start. A step that moves on a file that an earlier step moved
/// (the second step of a swap) names that file.
fn known_fingerprints(moves: &[(PathBuf, PathBuf)]) -> Vec<Option<FileFingerprint>> {
    let is_sidecar = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("xmp"));
    let mut made: HashMap<&Path, Option<FileFingerprint>> = HashMap::new();
    let mut fingerprints = Vec::new();
    for (a, b) in moves {
        let known = match made.get(a.as_path()) {
            Some(known) => *known,
            None if is_sidecar(a) => None,
            None => crate::files::file_io::fingerprint(a),
        };
        made.insert(b, known);
        fingerprints.push(known);
    }
    fingerprints
}

/// As a line of text, with its line break, as the lists of Glimt 0.92 and older had it. A job log
/// writes a fingerprint as this line without its line break.
pub(crate) fn known_line(known: Option<FileFingerprint>) -> String {
    match known {
        Some((Some((dev, ino)), size, (s, ns))) => format!("{dev} {ino} {size} {s} {ns}\n"),
        Some((None, size, (s, ns))) => format!("- - {size} {s} {ns}\n"),
        None => "-\n".to_owned(),
    }
}

/// In the plans cut short whose steps (`known_fingerprints`) knew the photo at `path` by `before`:
/// Glimt has just written it anew in its place (a turn saved, a copy saved over it). The repair
/// would else take Glimt's own edit for another program's, and refuse to rename the photo at every
/// start. A step's photo is known by its size and time, and by its name before or after the step. A
/// list that cannot be written is told.
pub fn note_written_anew(path: &Path, before: FileFingerprint) {
    if let Some(dir) = crate::files::job_log::jobs_dir() {
        note_written_anew_in_job_logs(&dir, path, before);
    }
}

/// `note_written_anew` for the folder of the job logs `dir`. A `written` record is added to each
/// plan whose step moves the photo known by `before`, as a job log is never written over. A plan
/// that a window holds locked is passed over: a running Rename Many took its fingerprints after the
/// save, which held the photo's sidecar lock that Rename Many waits for, and one being put right
/// has read them already. A failed write is told.
fn note_written_anew_in_job_logs(dir: &JobsFolder, path: &Path, before: FileFingerprint) {
    use crate::files::job_log::{LogRead, NotRead, read_job_log_without_lock};
    let mut now = None;
    let tell = |plan: &Path, e: std::io::Error| {
        crate::files::file_io::save_failed(crate::tf!(
            "Could not save {name}: {e}",
            name = escaped_name(plan),
            e
        ));
    };
    // Without a pipe or a link planted in the state folder, or an entry whose kind cannot be told.
    for plan in dir.log_files() {
        // Looked at without its lock first, so that a save waits for no running job's. One put
        // right and removed since is passed over. One that cannot be read is told, as it may rename
        // the photo, and would then lack the photo's new fingerprint.
        let (job, records) = match read_job_log_without_lock(&plan) {
            Ok(LogRead::Log { job, records, .. }) => (job, records),
            Ok(LogRead::Newer(_) | LogRead::Dropped | LogRead::NotALog) | Err(NotRead::Gone) => {
                continue;
            }
            Err(NotRead::Failed(e)) => {
                tell(&plan, e);
                continue;
            }
        };
        let Some((moves, _, known)) = rename_records(job, &records) else {
            continue;
        };
        let is_it =
            |k: &Option<FileFingerprint>| k.is_some_and(|k| (k.1, k.2) == (before.1, before.2));
        let numbers: Vec<usize> = (moves.iter().zip(&known).enumerate())
            .filter(|(_, ((a, b), known))| (a == path || b == path) && is_it(known))
            .map(|(number, _)| number)
            .collect();
        if numbers.is_empty() {
            continue;
        }
        // The photo is looked at only when a plan moves it, and once.
        let fingerprint = *now.get_or_insert_with(|| crate::files::file_io::fingerprint(path));
        let Some(fingerprint) = fingerprint else {
            return;
        };
        let written: Vec<Record> = (numbers.into_iter())
            .map(|number| Record::Written {
                number,
                fingerprint,
            })
            .collect();
        // A plan that a window holds now, running or being put right, is passed over, and so is one
        // put right and removed since. One that cannot be opened is told.
        let file = match crate::files::file_io::open_if_unlocked(
            &plan,
            crate::files::file_io::Opening::Existing,
        ) {
            Ok(file) => file,
            Err(NotLocked::HeldByAnother | NotLocked::Gone) => continue,
            Err(NotLocked::Failed(e)) => {
                tell(&plan, e);
                continue;
            }
        };
        if let Err(e) = JobLog::found(plan.clone(), file).add_records(&written) {
            crate::files::file_io::save_failed(crate::tf!(
                "Could not save {name}: {e}",
                name = escaped_name(&*plan),
                e
            ));
        }
    }
}

/// For a Rename Many's log: its renames, how many of them were done, and the fingerprint of each
/// step's photo, that of its last `written` record where it has one. `None` for a log of another
/// kind of job, and for one with a step with no new name, which no Rename Many writes.
fn rename_records(
    job: &str,
    records: &[Record],
) -> Option<(Moves, usize, Vec<Option<FileFingerprint>>)> {
    if job != "rename" {
        return None;
    }
    let (mut moves, mut known, mut done) = (Vec::new(), Vec::new(), HashSet::new());
    for record in records {
        match record {
            Record::Step {
                from,
                to,
                fingerprint,
                ..
            } => {
                moves.push((from.clone(), to.clone()?));
                known.push(*fingerprint);
            }
            Record::Done(number) => {
                done.insert(*number);
            }
            // The parser leaves out a record about a step that the log does not have before it.
            Record::Written {
                number,
                fingerprint,
            } => known[*number] = Some(*fingerprint),
            _ => {}
        }
    }
    // The renames are done in order, so the count is that of the first ones done.
    let done = (0..moves.len()).take_while(|n| done.contains(n)).count();
    Some((moves, done, known))
}

/// As the window knew them when the plan's Rename Many began. None for a plan that is gone or
/// cannot be read, which is told, and for one of Glimt 0.98 or older, which did not write them
/// down.
pub fn read_marks_at_new_names(plan: &Path) -> MarksAtNewNames {
    use crate::files::job_log::{LogRead, NotRead, read_job_log_without_lock};
    let (job, records) = match read_job_log_without_lock(plan) {
        Ok(LogRead::Log { job, records, .. }) => (job, records),
        Ok(LogRead::Newer(_) | LogRead::Dropped | LogRead::NotALog) | Err(NotRead::Gone) => {
            return MarksAtNewNames::new();
        }
        Err(NotRead::Failed(e)) => {
            let name = escaped_name(plan);
            crate::files::file_io::save_failed(crate::tf!("{name}: {e}", name, e));
            return MarksAtNewNames::new();
        }
    };
    let Some((moves, ..)) = rename_records(job, &records) else {
        return MarksAtNewNames::new();
    };
    (records.iter())
        .filter_map(|record| match record {
            Record::NewMarks {
                number,
                bits,
                stars,
            } => Some((moves.get(*number)?.1.clone(), (*bits, *stars))),
            _ => None,
        })
        .collect()
}

/// Of `known_line`. `None` for "-" and for a damaged line.
pub(crate) fn parse_known_line(line: &str) -> Option<FileFingerprint> {
    let parts: Vec<&str> = line.split(' ').collect();
    let [dev, ino, size, s, ns] = parts[..] else {
        return None;
    };
    let id = match (dev, ino) {
        ("-", "-") => None,
        _ => Some((dev.parse().ok()?, ino.parse().ok()?)),
    };
    Some((id, size.parse().ok()?, (s.parse().ok()?, ns.parse().ok()?)))
}

/// The first name of `steps` (from, the step's file) that holds another file than the step's own,
/// with the error to tell. A file is told by its size and time, not by its device, which a share, a
/// FUSE mount or a card reader gets anew after a reboot. Its time is compared to the nanosecond, as
/// a rename keeps it, so a file of the same size written a moment later is still another file. A
/// name that is not there is left to the step itself (`repair_step`), and so is a swap's hidden
/// name. A name whose look failed is refused, as it may be another file all the same. Each name is
/// looked at before any step is taken, as no earlier step of the repair fills a name of the user's
/// that a later step takes a file from.
fn another_file_at<'a>(
    mut steps: impl Iterator<Item = (&'a Path, Option<FileFingerprint>)>,
) -> Option<(&'a Path, std::io::Error)> {
    use crate::files::file_io::{KnownAs, is_still_the_file};
    steps.find_map(|(from, known)| {
        let hidden = (from.file_name()?.as_bytes()).starts_with(HIDDEN_NAME.as_bytes());
        let error = is_still_the_file(from, KnownAs::size_and_time(known.filter(|_| !hidden)?));
        error
            .err()
            .filter(|e| e.kind() != std::io::ErrorKind::NotFound)
            .map(|e| (from, e))
    })
}

/// Without the plan's lock, which the caller may hold. An error when the plan cannot be read, or is
/// no longer one of `steps` renames. A plan that a share could not read is no reason to rename by
/// the names alone, without the check of each file.
fn read_plan_known(plan: &Path, steps: usize) -> std::io::Result<PlanKnown> {
    use crate::files::job_log::{LogRead, NotRead, read_job_log_without_lock};
    // The caller holds the plan's lock or only looks, and tells the error as it tells others.
    let read = read_job_log_without_lock(plan).map_err(|not_read| match not_read {
        NotRead::Gone => std::io::Error::from(std::io::ErrorKind::NotFound),
        NotRead::Failed(e) => e,
    });
    let LogRead::Log { job, records, .. } = read? else {
        return Err(std::io::ErrorKind::InvalidData.into());
    };
    match rename_records(job, &records) {
        Some((moves, _, known)) if moves.len() == steps => Ok((known, folders_noted(&records))),
        _ => Err(std::io::ErrorKind::InvalidData.into()),
    }
}

/// For a new plan or log, never one that is there, so a plan left by a crash, of a Glimt that had
/// the same process ID before a restart, is not written over and lost. It is this window's name and
/// a time in nanoseconds, and no two calls in one window give the same time, also when the clock
/// does not move between them or goes back. `JobLog::start` counts on that, as it renames a new log
/// to this name with a rename that would write over a file there.
pub(crate) fn new_name() -> String {
    static LAST: std::sync::Mutex<u128> = std::sync::Mutex::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let nanos = later_than_last(
        &mut crate::support::threads::lock_even_if_poisoned(&LAST),
        now,
    );
    format!("{}-{nanos}", crate::features::remote::instance_id())
}

/// `now`, or one more than `last` when `now` is not later, and it is kept in `last`, so every call
/// gives a time of its own.
fn later_than_last(last: &mut u128, now: u128) -> u128 {
    *last = now.max(*last + 1);
    *last
}

/// In `dir`, the folder of the job logs, those no running window holds locked. Each is let go of
/// again, and locked anew when it is put right (`repair_cut_short`).
pub fn cut_short_plans_in(dir: &JobsFolder) -> Vec<CutShort> {
    use crate::files::job_log::{LogRead, read_job_log};
    // Without a pipe or a link planted in the state folder, or an entry whose kind cannot be told.
    // Opening a pipe would hold the start for good.
    (dir.log_files().into_iter())
        .filter_map(|plan| {
            // A plan that a window holds, or that one put right and removed, is passed over. So is
            // one that cannot be read, which `logs_left_by_a_kill` told a moment before at this
            // start, as it reads every log.
            let (file, read) = match read_job_log(&plan) {
                Ok(read) => read,
                Err(NotLocked::HeldByAnother | NotLocked::Gone | NotLocked::Failed(_)) => {
                    return None;
                }
            };
            // A plan another window was finishing is skipped. That window deletes the plan before
            // it lets go of the lock, so a file opened just before then is no longer linked.
            is_linked(&file).ok().filter(|is_linked| *is_linked)?;
            let LogRead::Log { job, records, .. } = read else {
                return None;
            };
            let (moves, done, _) = rename_records(job, &records)?;
            // The names of a plan left as they are were answered for, and a start follows it again
            // (`left_plan_found`).
            if left_after(&records).is_some() {
                return None;
            }
            (!moves.is_empty()).then_some(CutShort {
                plan,
                moves,
                done: Some(done),
            })
        })
        .collect()
}

/// In a test's job logs, as `cut_short_plans_in` finds them.
#[cfg(test)]
pub fn cut_short_plans(dir: &Path) -> Vec<CutShort> {
    cut_short_plans_in(&JobsFolder::in_a_test(dir))
}

/// In a test's job logs, each as (its file, its renames, how many were done).
#[cfg(test)]
pub fn cut_short_parts(dir: &Path) -> Vec<(JobLogPath, Moves, Option<usize>)> {
    (cut_short_plans(dir).into_iter())
        .map(|cut_short| (cut_short.plan, cut_short.moves, cut_short.done))
        .collect()
}

/// `a` to `b`, never over another file (`move_never_over`). A step cut short between its link and
/// its unlink, where both names are the file, is finished by taking the old name away. This is the
/// one way a step is done, whether as Rename Many runs, as it is undone, or as it is put right at
/// the next start. `checked` is the step's old name.
pub(crate) fn rename_step(
    checked: crate::files::file_io::Checked<'_>,
    b: &Path,
) -> Stepped<crate::files::file_io::Renamed> {
    let a = checked.path();
    if let Some(same) = same_file_by_opening(b, a) {
        let removed = crate::files::file_io::Renamed::by_removing_second_name(same);
        return Stepped::judged(
            removed.map_err(|e| crate::files::file_io::StepError::new(e, a, b)),
        );
    }
    crate::files::file_io::move_never_over(checked, b)
}

/// From `checked` to `b`, after it failed in a way that may have been done (a share that lost its
/// answer), so that the file is at `b` alone. It may be at both names, one file under two, and then
/// the name `checked` goes (`rename_step`), or still only at `checked`, and then it is moved. The
/// caller gives the old name as a `Checked` whose maker names why it may be changed, as for the
/// failed step it finishes. Returns where the file is then: at `b` alone, at the old name alone, or
/// neither, as a failed look tells nothing, and a file at neither name was lost on the way.
pub fn finish_step(
    checked: Checked<'_>,
    b: &Path,
    pending: &mut crate::files::file_io::PendingSync,
) -> crate::files::file_io::StepLeft {
    // A step that failed again, also one that may have been done, is judged by sure looks at both
    // names, because a share may lose the file in a failed rename.
    match rename_step(checked, b).outcome() {
        StepOutcome::Done(renamed) => {
            pending.add(renamed);
            crate::files::file_io::StepLeft::AtNewName
        }
        StepOutcome::NotDone(e) | StepOutcome::MaybeDone(e) => e.where_the_file_is(),
    }
}

/// The first `done` steps, last first. Returns (renamed, left). A name that is no longer there is
/// nothing of ours to put back, and it is left out of both.
fn undo(moves: &[(PathBuf, PathBuf)], done: usize) -> (usize, usize) {
    let back = moves[..done.min(moves.len())].iter().rev();
    do_steps(back.map(|(a, b)| (b.as_path(), a.as_path())))
}

/// The first `done` steps of the plan's renames `moves`, last first, under each photo's sidecar
/// locks, by the one rule of the window's undo (`rename_steps::undo_photo_by_photo`). Returns
/// (renamed, left).
fn undo_photo_by_photo(moves: &[(PathBuf, PathBuf)], done: usize) -> (usize, usize) {
    use crate::metadata::xmp;
    let photos = crate::files::rename_plan::PhotosOfSteps::of_a_read_plan(moves);
    let mut folders = xmp::FolderIds::new();
    let mut lock_photo = |p| {
        let (from, to) = photos.names_of_photo(p);
        xmp::lock_sidecars_among([from, to], &mut folders)
    };
    let undo_steps = &mut |steps: std::ops::Range<usize>| undo(&moves[steps.clone()], steps.len());
    let names = &mut xmp::AdobeNames::default();
    crate::files::rename_steps::undo_photo_by_photo(
        (moves, &photos),
        done,
        &mut lock_photo,
        names,
        undo_steps,
    )
}

/// The steps of `moves` after the first `done`. Returns (renamed, left). At the first step that
/// fails, it stops and undoes the steps it did, so the names on disk stay those of the count that
/// the plan keeps. Otherwise files would stay under hidden names that no count describes, and
/// putting the old names back later would miss them.
fn finish(moves: &[(PathBuf, PathBuf)], done: usize) -> (usize, usize) {
    let mut done_here: Vec<(&Path, &Path)> = Vec::new();
    for (a, b) in &moves[done.min(moves.len())..] {
        match repair_step(a, b) {
            Some(true) => done_here.push((b, a)),
            Some(false) => {
                let (_, stuck) = do_steps(done_here.into_iter().rev());
                return (0, 1 + stuck);
            }
            None => {}
        }
    }
    (done_here.len(), 0)
}

/// As `repair_step` does each. Returns (renamed, left).
fn do_steps<'a>(steps: impl Iterator<Item = (&'a Path, &'a Path)>) -> (usize, usize) {
    let (mut renamed, mut left) = (0, 0);
    for (a, b) in steps {
        match repair_step(a, b) {
            Some(true) => renamed += 1,
            Some(false) => left += 1,
            None => {}
        }
    }
    (renamed, left)
}

/// `a` to `b`. Returns whether it was done, and `None` when `a` is surely not there, so there is
/// nothing of ours to move.
fn repair_step(a: &Path, b: &Path) -> Option<bool> {
    // A name that cannot be looked at (a share that answers EIO) may still hold a file, so the plan
    // is kept for it.
    match crate::files::file_io::look_at(a).metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some(false),
        // A step that failed, also one that may have been done, counts as not done, which keeps the
        // plan for the next start, so its error is not needed.
        Ok(_) => match rename_step(Checked::step_of_a_plan(PlanStep(a)), b).outcome() {
            StepOutcome::Done(renamed) => {
                renamed.stands_alone(StandsAlone::SyncedByItsCaller);
                Some(true)
            }
            StepOutcome::NotDone(_) | StepOutcome::MaybeDone(_) => Some(false),
        },
    }
}

/// Each photo of a plan's `moves` that had no sidecar of Glimt's when the renames were planned gets
/// the sidecar that another window wrote at one of its other names while the renames ran, or while
/// the plan waited for the start. `photo_now` gives the name each photo has now, from the names the
/// steps give it in turn: its first when the renames were undone, its last when they were finished,
/// and the name it was left at when the user left the names as they are. A sidecar is looked for at
/// a hidden name of the photo, where an undo in the window cut short leaves it, and at its first or
/// last name, when no file is there. This is the rule of the window's undo
/// (`unplanned_sidecar_follows`). A name that the plan moves a sidecar through is passed over, as
/// the sidecar there may be another photo's. Each failure is told.
fn unplanned_sidecars_follow_their_photos<'a>(
    moves: &'a [(PathBuf, PathBuf)],
    photo_now: impl Fn(&[&'a Path]) -> Option<&'a Path>,
) {
    use crate::metadata::xmp;
    let files = names_of_each_file(moves);
    let firsts: HashSet<&Path> = files
        .iter()
        .filter_map(|names| names.first().copied())
        .collect();
    let is_sidecar = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("xmp"));
    // Every name of a sidecar that the plan moves, from its first to its last. A swap gives a
    // photo's other end to the other photo, so the sidecar at one may be the one the plan moved for
    // that photo, not one that another window wrote for this one (#321).
    let planned_sidecars: HashSet<&Path> = (files.iter())
        .filter(|names| names.first().is_some_and(|&first| is_sidecar(first)))
        .flatten()
        .copied()
        .collect();
    let mut names = xmp::AdobeNames::default();
    let mut folders = xmp::FolderIds::new();
    for file in &files {
        let (Some(&first), Some(&last), Some(at)) = (file.first(), file.last(), photo_now(file))
        else {
            continue;
        };
        // A sidecar's own steps, and a photo whose sidecar the plan moved, are passed over.
        if is_sidecar(first) || firsts.contains(xmp::sidecar(first).as_path()) {
            continue;
        }
        let is_hidden = |p: &Path| {
            (p.file_name().unwrap_or_default().as_bytes()).starts_with(HIDDEN_NAME.as_bytes())
        };
        let is_an_end = |p: &Path| p == first || p == last;
        // The other end of a swap holds another photo again, whose sidecar it may be.
        let left_at: Vec<&Path> = (file.iter().copied())
            .filter(|&n| n != at && (is_hidden(n) || is_an_end(n)) && is_surely_gone(n))
            .filter(|&n| {
                let side = xmp::sidecar(n);
                !planned_sidecars.contains(side.as_path()) && !is_surely_gone(&side)
            })
            .collect();
        if left_at.is_empty() || !is_surely_there(at) {
            continue;
        }
        for name in left_at {
            let both = [name.to_path_buf(), at.to_path_buf()];
            let _locks = xmp::lock_sidecars_among(&both, &mut folders);
            if let Err((side, e)) = unplanned_sidecar_follows(name, at, &mut names) {
                crate::files::file_io::save_failed(crate::tf!(
                    "{name}: {e}",
                    name = escaped_name(side),
                    e
                ));
            }
        }
    }
}

/// From the photo's name `now` to the sidecar's name for `to`, the name the photo has or is given.
/// The photo had no sidecar when its renames were planned, so a sidecar there was written by
/// another window after the photo's locks were let go. Left behind, it would lose the photo its
/// keywords and give them to the next file of that name. Only Glimt's own sidecar is wanted.
/// Adobe's are found through `names`, the folders read already, as a fresh read for each RAW photo
/// would list its folder once for each. It is the one rule for this of the window's undo and the
/// start's repair. Returns the sidecar and the error when there is such a sidecar and it is not
/// surely at its new name.
pub fn unplanned_sidecar_follows(
    now: &Path,
    to: &Path,
    names: &mut crate::metadata::xmp::AdobeNames,
) -> Result<(), (PathBuf, crate::files::file_io::StepError)> {
    use crate::metadata::xmp;
    let own = xmp::sidecar(now);
    let sides = xmp::sidecars_moving_with(now, to, &HashSet::new(), names);
    let Some((side, to)) = sides.into_iter().find(|(side, _)| side.path() == own) else {
        return Ok(());
    };
    match rename_step(Checked::sidecar_found(&side), &to).outcome() {
        StepOutcome::Done(renamed) => {
            renamed.stands_alone(StandsAlone::SyncedByItsCaller);
            Ok(())
        }
        StepOutcome::NotDone(e) | StepOutcome::MaybeDone(e) => match e.where_the_file_is() {
            crate::files::file_io::StepLeft::AtNewName => Ok(()),
            crate::files::file_io::StepLeft::AtOldName
            | crate::files::file_io::StepLeft::CannotTell => Err((side.into_path(), e)),
        },
    }
}

/// Puts the old names back, by undoing the steps done, or finishes the renames, by doing the rest.
/// For a plan that did not count its steps, it takes every step, by the names alone. The old names
/// go back photo by photo, by the rule of the window's undo (`undo_photo_by_photo`): a photo whose
/// sidecar, written at its new name by another window, is not surely back stays there with it, and
/// the plan stays for the next start. Once nothing is left, a sidecar written at another name of a
/// photo follows it (`unplanned_sidecars_follow_their_photos`).
///
/// When nothing is left, the plan is returned to be kept until the window has followed it
/// (`RenamesDone`, `kept_until_followed`): put back, with a `left 0` record, until the marks set at
/// the new names have gone back with their photos (#356), and finished, with its steps counted,
/// until the marks and collections have followed its renames, holding `marks_now`, the marks that
/// the window knows at the old names as the Finish begins, as those its follow starts from.
/// Otherwise the plan is asked about again at the next start.
///
/// Returns `None` when another window has the plan or has put it right already. Then nothing was
/// done here, and the caller must not tell marks and collections of the moves a second time (a
/// swap's marks would be swapped back).
pub fn repair_cut_short(
    cut_short: &CutShort,
    undo_them: bool,
    marks_now: &MarksAtOldNames,
) -> Option<Repaired> {
    let (plan, moves, done) = (&cut_short.plan, &cut_short.moves[..], cut_short.done);
    // Only one window at a time works on the plan, and only while it is there. A second window that
    // asked about it too would do the same steps again, on files already put right, also when it
    // opened the plan just before the first deleted it. Only the lock's answer means another
    // window. A plan that cannot be opened, or whose open file cannot be looked at, is told and
    // left, and asked about again (#371).
    let tell = |e: std::io::Error| {
        let name = escaped_name(&**plan);
        crate::files::file_io::save_failed(crate::tf!("{name}: {e}", name, e));
        Some(Repaired::left_alone())
    };
    let held = match crate::files::file_io::open_if_unlocked(
        plan,
        crate::files::file_io::Opening::Existing,
    ) {
        Ok(held) => held,
        Err(NotLocked::HeldByAnother | NotLocked::Gone) => return None,
        Err(NotLocked::Failed(e)) => return tell(e),
    };
    match is_linked(&held) {
        Ok(true) => {}
        Ok(false) => return None,
        Err(e) => return tell(e),
    }
    let done = done.map(|d| done_by_names(moves, d));
    // After "Later", another file may have taken the name of a step's photo. Nothing is renamed
    // then, so that a photo and its sidecar are not split, and the plan is asked about again. A
    // sidecar is not looked at, as it follows its photo by name (`known_fingerprints`).
    let (known, folders) = match read_plan_known(plan, moves.len()) {
        Ok(read) => read,
        Err(e) => {
            crate::files::file_io::save_failed(crate::tf!(
                "{name}: {e}",
                name = escaped_name(&**plan),
                e
            ));
            return Some(Repaired::left_alone());
        }
    };
    // A name that the start cannot tell about, as on a stick not mounted or an empty mount point at
    // its folder, keeps the plan, and the user is asked again with the names left. A plan of Glimt
    // 0.92, which noted no folders, is read by the names.
    if !folders.is_empty() {
        let names: Vec<&Path> = (moves.iter())
            .flat_map(|(a, b)| [a.as_path(), b.as_path()])
            .collect();
        let obs = observe(folders, &names, &[]);
        if job_decisions::plan_can_be_put_right(moves, &obs).is_err() {
            return Some(Repaired::left_alone());
        }
    }
    let taken = match (undo_them, done) {
        (_, _) if known.is_empty() => Vec::new(),
        (true, done) => (0..done.unwrap_or(moves.len()).min(moves.len()))
            .rev()
            .map(|k| (moves[k].1.as_path(), known[k]))
            .collect(),
        (false, done) => (done.unwrap_or(0).min(moves.len())..moves.len())
            .map(|k| (moves[k].0.as_path(), known[k]))
            .collect(),
    };
    if let Some((name, e)) = another_file_at(taken.into_iter()) {
        crate::files::file_io::save_failed(crate::tf!("{name}: {e}", name = escaped_name(name), e));
        return Some(Repaired::left_alone());
    }
    let mut first = 0;
    // The step cut short between its link and its unlink, the first one not counted, has its new
    // name taken away first, so the steps before it can be undone. A remove that failed, also one
    // that may have been done, only leaves the step uncounted: the file stays at `a`, under one or
    // two names, so its error is not needed.
    if undo_them
        && let Some((a, b)) = done.and_then(|d| moves.get(d))
        && let Some(same) = same_file_by_opening(a, b)
        && let Ok(()) = same.remove_second_name()
    {
        first = 1;
    }
    let (renamed, left) = match (undo_them, done) {
        (true, Some(done)) => undo_photo_by_photo(moves, done),
        (false, Some(done)) => finish(moves, done),
        // When the steps were not counted, every step is undone or finished, by the names alone.
        (true, None) => undo_photo_by_photo(moves, moves.len()),
        (false, None) => finish(moves, 0),
    };
    // Before the plan goes, which tells which names are the photo's.
    if left == 0 {
        unplanned_sidecars_follow_their_photos(moves, |file| match undo_them {
            true => file.first().copied(),
            false => file.last().copied(),
        });
    }
    // Every step was done, or surely had nothing of the plan's to rename.
    let is_put_right = (left == 0).then_some(()).ok_or(CannotTell);
    let finished = match (Sure::of(&is_put_right), undo_them) {
        (Some(sure), false) => {
            let ended = (None, pairs(moves));
            kept_until_followed(plan, (held, sure), moves, ended, marks_now)
        }
        (Some(sure), true) => {
            let ended = (Some(0), Vec::new());
            kept_until_followed(plan, (held, sure), moves, ended, marks_now)
        }
        (None, _) => None,
    };
    Some(Repaired {
        renamed: renamed + first,
        left,
        finished,
    })
}

/// The plan `plan`, held by `held`, of the renames `moves` that a start has ended, as `sure`
/// proves: all done by its Finish, with every step counted, or with the names left as they are
/// after the first `left` steps (`Some`), as a `left` record says, the window following the files
/// `followed`. A start after a kill then follows them again from `marks_now`, the marks at the old
/// names that this window's follow starts from, written in the plan with the count. Those of the
/// job's start would undo a mark changed at an old name since, and a plan of Glimt 0.114 has none,
/// so a second follow would swap a swap's marks back. When the count cannot be written, it is told,
/// the plan goes, and the window follows the renames without a plan to keep (`None`).
fn kept_until_followed(
    plan: &JobLogPath,
    (held, sure): (File, Sure),
    moves: &[(PathBuf, PathBuf)],
    (left, followed): (Option<usize>, Moves),
    marks_now: &MarksAtOldNames,
) -> Option<RenamesDone> {
    let done = left.unwrap_or(moves.len()).min(moves.len());
    let journal = Journal {
        log: JobLog::found(plan.clone(), held).read_surely(sure),
        done,
        stepped: 0,
        one_name_per_folder: one_name_per_folder(moves),
        middle_of_swap: middle_of_swap(moves).filter(|middle| middle + 1 < done),
        moves: moves.to_vec(),
        // Dropped with its proof when the count cannot be written, the plan goes.
        when_dropped: WhenDropped::Removed,
        names_held: None,
    };
    let mut counted: Vec<Record> = match left {
        Some(left) => vec![Record::Left(left)],
        None => (0..moves.len()).map(Record::Done).collect(),
    };
    counted.extend(marks_records(moves, marks_now));
    let mut finished = journal.into_kept(&counted, done, followed)?;
    // They tell a mark set there while the job ran, which stays with its photo. Those at the old
    // names are left out: this window has not followed the renames yet, so it follows the marks at
    // the old names as they are now, which a mark changed there while this Finish ran is among.
    finished.marks.at_new_names = read_marks_at_new_names(plan);
    // Put back, a mark set at a new name while the job ran goes back with its photo.
    if done == 0 {
        finished.put_back =
            crate::files::rename_plan::marks_put_back(&pairs(moves), &finished.marks.at_new_names);
    }
    Some(finished)
}

/// As `repair_cut_short`, with a plan finished removed at once, as the window does once it has
/// followed it. Returns (renamed, left).
#[cfg(test)]
pub fn repaired(
    plan: &JobLogPath,
    moves: &[(PathBuf, PathBuf)],
    done: Option<usize>,
    undo_them: bool,
) -> Option<(usize, usize)> {
    let cut_short = CutShort::in_a_test(plan, moves, done);
    let repaired = repair_cut_short(&cut_short, undo_them, &MarksAtOldNames::new())?;
    if let Some(finished) = repaired.finished {
        finished.remove_now();
    }
    Some((repaired.renamed, repaired.left))
}

/// The files of the plan `cut_short` that are not under the names they were to get: their old names
/// when `undo_them`, and otherwise their new ones. Each line names a file as it is now, a swap's
/// hidden name included, then the name it was to get, and why the repair refused it where it did.
/// The user is given it to save or copy before the names are left as they are (`leave_names`), to
/// rename those files by hand. Empty when every file is under the name it was to get.
pub fn names_left(cut_short: &CutShort, undo_them: bool) -> String {
    let (plan, moves, done): (&Path, _, _) =
        (&cut_short.plan, &cut_short.moves[..], cut_short.done);
    use crate::files::file_io::{KnownAs, is_still_the_file};
    let (known, unread) = match read_plan_known(plan, moves.len()) {
        Ok((known, _)) => (known, String::new()),
        Err(e) => (Vec::new(), format!("{}: {e}\n", escaped_name(plan))),
    };
    let mut text = unread;
    let done = done_by_names(moves, done.unwrap_or(0)).min(moves.len());
    for (first, now, last, known) in files_of(moves, done, &known) {
        let meant = if undo_them { first } else { last };
        if now == meant || is_surely_gone(now) {
            continue;
        }
        text += &format!("{} → {}", escaped_name(now), escaped_name(meant));
        let hidden =
            (now.file_name().unwrap_or_default().as_bytes()).starts_with(HIDDEN_NAME.as_bytes());
        let refused = known
            .filter(|_| !hidden)
            .and_then(|known| is_still_the_file(now, KnownAs::size_and_time(known)).err());
        if let Some(e) = refused {
            text += &format!(": {e}");
        }
        text.push('\n');
    }
    text
}

/// The files of the plan `cut_short` stay under the names they have now, and nothing is deleted.
/// Only a sidecar that another window wrote at another name of a photo is moved to the photo's name
/// now (`unplanned_sidecars_follow_their_photos`). Returns the renames done, `(old name, name
/// now)`, which the marks and collections follow, and the plan, ended by a `left` record and kept
/// until the window has followed them (`kept_until_followed`, from `marks_now`), so that a start
/// after a kill before then follows them again. The plan is `None` when the names cannot all be
/// told, as it then stays for a later start, or when its record cannot be written, as it then goes.
pub fn leave_names(
    cut_short: &CutShort,
    marks_now: &MarksAtOldNames,
) -> Result<(Moves, Option<RenamesDone>), NotLeft> {
    let (plan, moves, done) = (&cut_short.plan, &cut_short.moves[..], cut_short.done);
    // Only one window at a time, and only while the plan is there, as `repair_cut_short`.
    let held =
        crate::files::file_io::open_if_unlocked(plan, crate::files::file_io::Opening::Existing)
            .map_err(|e| match e {
                NotLocked::Gone => NotLeft::PutRightElsewhere,
                NotLocked::HeldByAnother => NotLeft::Untouched(std::io::Error::other(
                    crate::support::lang::tr("another window has them open"),
                )),
                NotLocked::Failed(e) => NotLeft::Untouched(e),
            })?;
    if !is_linked(&held).map_err(NotLeft::Untouched)? {
        return Err(NotLeft::PutRightElsewhere);
    }
    // Each file is followed to the name the count says it has now, and a pair is given only where
    // the file may be there (`is_followed`). By the count alone, a repair that stopped half way
    // would give a photo that went back to its old name the marks of a name where nothing is. The
    // files' fingerprints of the plan tell a photo that went back. The user chose to leave the
    // names, and the plan was read whole, so it may go.
    let read = read_plan_known(plan, moves.len());
    let sure = Sure::of(&read);
    let (known, folders) = read.map_err(NotLeft::AskedAgain)?;
    let left = done_by_names(moves, done.unwrap_or(0)).min(moves.len());
    let files = files_of(moves, left, &known);
    // Nothing is left as it is while a folder of the plan cannot be told, and the plan is asked
    // about again.
    let (followed, told) = followed_when_left(moves, folders, &files).map_err(|CannotTell| {
        NotLeft::AskedAgain(std::io::Error::other(crate::support::lang::tr(
            "their folder cannot be looked at now",
        )))
    })?;
    let mut kept = None;
    if let (Some(sure), Some(_)) = (sure, Sure::of(&told)) {
        // Before the plan goes, which tells which names are the photo's, as in the other two ways
        // out (`repair_cut_short`).
        let name_now: HashMap<&Path, &Path> = (files.iter())
            .map(|&(first, now, ..)| (first, now))
            .collect();
        unplanned_sidecars_follow_their_photos(moves, |file| {
            file.first().and_then(|first| name_now.get(first).copied())
        });
        let ended = (Some(left), followed.clone());
        kept = kept_until_followed(plan, (held, sure), moves, ended, marks_now);
    }
    Ok((followed, kept))
}

/// As `leave_names`, with the plan kept removed, as the window does once it has followed it.
/// Returns the renames done.
#[cfg(test)]
pub fn left_as_they_are(cut_short: &CutShort) -> Result<Moves, NotLeft> {
    let (followed, kept) = leave_names(cut_short, &MarksAtOldNames::new())?;
    kept.into_iter().for_each(RenamesDone::remove_now);
    Ok(followed)
}

/// Of the `files` of a plan of the renames `moves` whose names are left as they are (`files_of`),
/// those whose marks and collection entries follow them, as (first name, name now): each that a
/// step moved, where it may be at its name now (`job_decisions::is_followed`). A file whose first
/// name cannot be told follows unless nothing is at its name now, and the second answer is then
/// `CannotTell`, so that the plan stays for a later start. One whose names fold together and whose
/// folder cannot be listed does not follow. `CannotTell`, with nothing followed, when a folder of
/// `moves` cannot be told by the `folders` that the plan noted
/// (`job_decisions::folders_can_be_told`), as on a card not mounted or at an empty mount point,
/// where every name looks gone. The names are judged by the same looks as their folders, which are
/// looked at before and after them, so that a card pulled out between the two does not count as the
/// folder its names left.
fn followed_when_left(
    moves: &[(PathBuf, PathBuf)],
    folders: HashMap<PathBuf, FolderNoted>,
    files: &[(&Path, &Path, &Path, Option<FileFingerprint>)],
) -> AtStart<(Moves, AtStart<()>)> {
    let of_names: Vec<&Path> = (moves.iter())
        .flat_map(|(a, b)| [a.parent(), b.parent()])
        .flatten()
        .collect();
    let names: Vec<&Path> = (files.iter())
        .filter(|&&(first, now, ..)| first != now)
        .flat_map(|&(first, now, ..)| [first, now])
        .collect();
    // A file whose first name and name now fold together is told by the listing of its folder
    // (`job_decisions::is_followed`).
    let folding = (files.iter())
        .filter(|&&(first, now, ..)| crate::images::save::names_fold_together(first, now))
        .map(|&(_, now, ..)| now);
    let obs = observe(folders, &names, &of_names)
        .with_spellings(folding, crate::files::file_io::names_in_folder);
    job_decisions::folders_can_be_told(moves, &obs).map_err(|_| CannotTell)?;
    let mut told = Ok(());
    let followed = (files.iter())
        .filter(|&&(first, now, _, known)| {
            let is_followed = first != now
                && job_decisions::is_followed(&obs, (first, now), known).unwrap_or_else(|_| {
                    told = Err(CannotTell);
                    // A name that folds with the first is told by its listing alone, never by a
                    // look, which finds the file still at its first name.
                    !crate::images::save::names_fold_together(first, now)
                        && obs.name(now) != Seen::Gone
                });
            // A file followed though the look at its name now failed is told, with the error of a
            // look again (`is_followed_to`). The looks of `obs` alone decide whether it follows.
            if is_followed && obs.name(now) == Seen::CannotTell {
                crate::files::file_io::is_followed_to(now);
            }
            is_followed
        })
        .map(|&(first, now, ..)| (first.to_path_buf(), now.to_path_buf()))
        .collect();
    Ok((followed, told))
}

/// Of the renames `moves` of which the first `done` were done, each as (its first name, its name
/// now, its last name, its fingerprint in `known`). A step that moves on a file an earlier step
/// moved (a swap's second step) moves the same file. Its callers take `done` from the names on disk
/// where they show more than the plan's count (`done_by_names`), or from the `left` record of a
/// plan whose names were left as they are.
fn files_of<'a>(
    moves: &'a [(PathBuf, PathBuf)],
    done: usize,
    known: &[Option<FileFingerprint>],
) -> Vec<(&'a Path, &'a Path, &'a Path, Option<FileFingerprint>)> {
    let mut files: Vec<(&Path, &Path, &Path, Option<FileFingerprint>)> = Vec::new();
    let mut file_at: HashMap<&Path, usize> = HashMap::new();
    for (k, (a, b)) in moves.iter().enumerate() {
        let (a, b) = (a.as_path(), b.as_path());
        let n = file_at.remove(a).unwrap_or_else(|| {
            files.push((a, a, a, known.get(k).copied().flatten()));
            files.len() - 1
        });
        files[n].2 = b;
        if k < done {
            files[n].1 = b;
        }
        file_at.insert(b, n);
    }
    files
}

/// `done`, or more where the names on disk show it, because a power cut may lose the last counts.
/// The names each step leaves are followed from the start, and the first count from `done` on whose
/// names are all as on disk is taken. By the count alone, a swap cut short after a → .t0 and b →
/// .t1 but counted at one would leave b's photo under its hidden name for good. A step cut short
/// between its link and its unlink has both names for one file, and then that count is taken, with
/// the step as the first not done. When no count from `done` on fits, the last earlier count that
/// fits is taken, because the count may also have reached the disk before the names did (photos on
/// a USB stick pulled out, the plan on another disk). Where no count fits at all (a file changed by
/// hand since), the count stays. A swap's names at its start are also those of its end, and below
/// half its count tells that it was not begun. It looks once at each name.
fn done_by_names(moves: &[(PathBuf, PathBuf)], done: usize) -> usize {
    // For each name, whether it is there after the steps so far, and whether it is on disk.
    let mut number: std::collections::HashMap<&Path, usize> = Default::default();
    let steps: Vec<[usize; 2]> = (moves.iter())
        .map(|(a, b)| {
            [a, b].map(|p| {
                let n = number.len();
                *number.entry(p.as_path()).or_insert(n)
            })
        })
        .collect();
    let mut on_disk = vec![false; number.len()];
    // On a file system that ignores case, a look at a.jpg finds A.jpg, so where the plan has both,
    // the listing of their folder tells which one is on disk. A folder that cannot be read counts
    // its names as there, as a failed look does.
    let folding = names_that_fold_together(number.keys().copied());
    let mut listings = std::collections::HashMap::new();
    for (p, &n) in &number {
        on_disk[n] = match folding.contains(p) {
            false => !is_surely_gone(p),
            true => {
                let folder = p.parent().unwrap_or(Path::new(""));
                let listed = (listings.entry(folder))
                    .or_insert_with(|| crate::files::file_io::names_in_folder(folder));
                Spelt::among(listed.as_ref(), p) != Spelt::NotListed
            }
        };
    }
    // Before the first step, each step's old name that no earlier step made is there.
    let (mut there, mut made) = (vec![false; number.len()], vec![false; number.len()]);
    for &[a, b] in &steps {
        there[a] |= !made[a];
        made[b] = true;
    }
    let mut wrong = (0..there.len()).filter(|&n| there[n] != on_disk[n]).count();
    let mut earlier = None;
    for (k, &[a, b]) in steps.iter().enumerate() {
        // When cut short between this step's link and its unlink, the names are those of the count
        // before it, and its new name too, the same file as its old one. `repair_cut_short` takes
        // that name away.
        let (from, to) = (&moves[k].0, &moves[k].1);
        let fits = wrong == 0
            || (wrong == 1 && !there[b] && on_disk[b] && same_file(from, to).unwrap_or(false));
        match (fits, k >= done) {
            (true, true) => return k,
            (true, false) => earlier = Some(k),
            (false, _) => {}
        }
        for (n, now) in [(a, false), (b, true)] {
            if there[n] != now {
                wrong =
                    wrong + usize::from(now != on_disk[n]) - usize::from(there[n] != on_disk[n]);
                there[n] = now;
            }
        }
    }
    // A swap ends under the names it started with. Its count passes half only after its middle is
    // on disk (`rename_files_planned_in`), so with a count below half those names say that it was
    // not begun.
    match (wrong == 0 && steps.len() >= done, earlier) {
        (true, Some(k)) if done < steps.len() / 2 => k,
        (true, _) => steps.len(),
        (false, _) => earlier.unwrap_or(done),
    }
}

/// With another of `names` (`save::fold_key`). A plan with no case-only rename has none, and no
/// folder is read for it.
fn names_that_fold_together<'a>(
    names: impl Iterator<Item = &'a Path>,
) -> std::collections::HashSet<&'a Path> {
    let mut by_folded: std::collections::HashMap<_, Vec<&Path>> = Default::default();
    for name in names {
        if let Some(key) = crate::images::save::fold_key(name) {
            by_folded.entry(key).or_default().push(name);
        }
    }
    (by_folded.into_values())
        .filter(|names| names.len() > 1)
        .flatten()
        .collect()
}

/// For `sync_folders`. A Rename Many in one folder gives one name, however many files it renames.
fn one_name_per_folder(moves: &[(PathBuf, PathBuf)]) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    (moves.iter().flat_map(|(a, b)| [a, b]))
        .filter(|p| seen.insert(p.parent()))
        .cloned()
        .collect()
}

/// The folder of each of `names`, so that the renames in them are on disk before the plan that
/// could put them right is changed or removed. The renames are not synced one by one: a Rename Many
/// of 500 files on a slow USB stick would wait for 1,000 syncs instead of one. Returns the first
/// name whose folder the disk said it did not take. A folder that cannot be synced at all is passed
/// over by `sync_folder_of`.
fn sync_folders(names: &[PathBuf]) -> Result<(), (&Path, std::io::Error)> {
    let mut first_failed = Ok(());
    // Every folder is synced, also after one that failed.
    for name in names {
        if let Err(e) = crate::files::file_io::sync_folder_of(name)
            && first_failed.is_ok()
        {
            first_failed = Err((name.as_path(), e));
        }
    }
    first_failed
}

/// For the answer of `sync_folders`.
fn tell_when_not_synced(synced: Result<(), (&Path, std::io::Error)>) {
    if let Err((name, e)) = synced {
        let folder = name.parent().unwrap_or(name);
        crate::files::file_io::save_failed(crate::tf!(
            "Could not save {name}: {e}",
            name = escaped_name(folder),
            e
        ));
    }
}

/// After syncing the folders of `names`. The plan goes also when the disk says a folder did not get
/// there, and the user is told. A plan whose renames were done, put back or left as they are goes
/// only once the window has followed them (`RenamesDone`).
fn remove_plan(plan: &JobLogPath, names: &[PathBuf], sure: Sure) {
    let renames_synced = sync_folders(names);
    // A plan left behind would be offered again at the next start, and putting its old names back
    // would undo a finished rename, so a failure is told.
    remove_job_log(plan, sure);
    // A plan brought back by a power cut would be asked about again. A disk that fails both is told
    // once.
    let plan_name = [plan.to_path_buf()];
    tell_when_not_synced(renames_synced.and(sync_folders(&plan_name)));
}

/// `file` still has a name. A plan that another window put right and deleted has none. A failed
/// look is passed on, because it says nothing about the name. The listings skip such a file, as one
/// they cannot read, and `leave_names` keeps the plan and says why.
fn is_linked(file: &File) -> std::io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    Ok(crate::files::file_io::look_at_open(file)
        .metadata()?
        .nlink()
        > 0)
}

#[cfg(test)]
mod tests {
    /// And its old name is gone. Risk: a sidecar that a share lost in a failed move counts as
    /// beside its file, and the loss is not told.
    #[test]
    fn a_step_is_finished_only_when_its_new_name_holds_the_file() {
        let dir = crate::support::test_support::temp_dir();
        let (a, b) = (dir.join("a.jpg.xmp"), dir.join("b.jpg.xmp"));
        use crate::files::file_io::Checked;
        use crate::files::file_io::StepLeft::{AtNewName, CannotTell};
        assert_eq!(
            super::finish_step(
                Checked::in_a_test(&a),
                &b,
                &mut crate::files::file_io::PendingSync::new()
            ),
            CannotTell
        );
        std::fs::write(&b, "b").unwrap();
        assert_eq!(
            super::finish_step(
                Checked::in_a_test(&a),
                &b,
                &mut crate::files::file_io::PendingSync::new()
            ),
            AtNewName
        );
        std::fs::write(&a, "a").unwrap();
        assert_eq!(
            super::finish_step(
                Checked::in_a_test(&a),
                &b,
                &mut crate::files::file_io::PendingSync::new()
            ),
            CannotTell
        );
        assert!(a.exists() && b.exists());
    }

    /// Also after the clock went back. Risk: two logs of one moment have one name.
    #[test]
    fn two_new_names_at_one_moment_differ() {
        let mut last = 0;
        assert_eq!(super::later_than_last(&mut last, 5), 5);
        assert_eq!(super::later_than_last(&mut last, 5), 6);
        assert_eq!(super::later_than_last(&mut last, 3), 7);
        assert_eq!(super::later_than_last(&mut last, 10), 10);
    }

    /// A log of a kind of job that the start has no reader for would stay in `jobs/` for good.
    #[test]
    fn every_job_kind_is_read_at_start() {
        for kind in crate::files::job_log::JOB_KINDS {
            assert!(
                super::read_at_start(kind).is_some(),
                "{kind} has no reader at start"
            );
        }
        assert_eq!(super::read_at_start("later-kind"), None);
    }

    /// A power cut lost the count of the last step done. Risk: a photo stays under a hidden name.
    #[test]
    fn puts_back_the_steps_whose_count_was_lost() {
        let dir = crate::support::test_support::temp_dir();
        let plans = dir.join("plans");
        std::fs::create_dir_all(&plans).unwrap();
        let p = |n: &str| dir.join(n);
        let text = |n| std::fs::read_to_string(p(n)).unwrap();
        let moves = vec![
            (p("a.jpg"), p(".tmp-0")),
            (p("b.jpg"), p(".tmp-1")),
            (p(".tmp-0"), p("b.jpg")),
            (p(".tmp-1"), p("a.jpg")),
        ];
        // Made with the photos under their old names, as rename_many makes it, so that it holds
        // their fingerprints, and then `steps` of its renames are done.
        let start = |moves: &super::Moves, steps: usize| {
            let cut = super::start_journal(&plans, moves).unwrap();
            for (from, to) in &moves[..steps] {
                std::fs::rename(from, to).unwrap();
            }
            cut
        };
        // Three steps are done and one counted, and b is there again, made by the third.
        write_with_time(&p("a.jpg"), "a", 0);
        write_with_time(&p("b.jpg"), "b", 1);
        let plan = super::JobLogPath::in_a_test(&plans.join("cut"));
        let mut cut = start(&moves, 3);
        cut.count_step_done();
        std::fs::copy(cut.path(), &plan).unwrap();
        drop(cut);
        assert_eq!(super::repaired(&plan, &moves, Some(1), true), Some((3, 0)));
        assert_eq!((text("a.jpg"), text("b.jpg")), ("a".into(), "b".into()));
        assert!(!p(".tmp-0").exists() && !p(".tmp-1").exists() && !plan.exists());
        std::fs::remove_file(p("a.jpg")).unwrap();
        std::fs::remove_file(p("b.jpg")).unwrap();
        for undo in [true, false] {
            // Two steps are done and the third linked, with one counted, so b and .tmp-0 are one
            // file. When put back, the link goes first. When finished, the third step is the link's
            // unlink.
            write_with_time(&p("a.jpg"), "a", 0);
            write_with_time(&p("b.jpg"), "b", 1);
            let plan = super::JobLogPath::in_a_test(&plans.join("cut"));
            let mut cut = start(&moves, 2);
            std::fs::hard_link(p(".tmp-0"), p("b.jpg")).unwrap();
            cut.count_step_done();
            std::fs::copy(cut.path(), &plan).unwrap();
            drop(cut);
            let (a, b, steps) = match undo {
                true => ("a", "b", 3),
                false => ("b", "a", 2),
            };
            assert_eq!(
                super::repaired(&plan, &moves, Some(1), undo),
                Some((steps, 0))
            );
            assert_eq!((text("a.jpg"), text("b.jpg")), (a.into(), b.into()));
            assert!(!p(".tmp-0").exists() && !p(".tmp-1").exists() && !plan.exists());
            std::fs::remove_file(p("a.jpg")).unwrap();
            std::fs::remove_file(p("b.jpg")).unwrap();
            // A chain without swaps, a → A … d → D, with three done, the fourth linked, and one
            // counted.
            let chain: Vec<_> = ["a", "b", "c", "d"]
                .map(|n| {
                    (
                        p(&format!("{n}.png")),
                        p(&format!("{}.png", n.to_uppercase())),
                    )
                })
                .into();
            for (k, n) in ["a", "b", "c", "d"].into_iter().enumerate() {
                write_with_time(&p(&format!("{n}.png")), n, k);
            }
            let mut cut = start(&chain, 3);
            std::fs::hard_link(p("d.png"), p("D.png")).unwrap();
            cut.count_step_done();
            std::fs::copy(cut.path(), &plan).unwrap();
            drop(cut);
            let steps = if undo { 4 } else { 1 };
            assert_eq!(
                super::repaired(&plan, &chain, Some(1), undo),
                Some((steps, 0))
            );
            for n in ["a", "b", "c", "d"] {
                let (keep, gone) = match undo {
                    true => (n.to_string(), n.to_uppercase()),
                    false => (n.to_uppercase(), n.to_string()),
                };
                assert_eq!(
                    std::fs::read_to_string(p(&format!("{keep}.png"))).unwrap(),
                    n
                );
                assert!(!p(&format!("{gone}.png")).exists());
                std::fs::remove_file(p(&format!("{keep}.png"))).unwrap();
            }
        }
        for undo in [true, false] {
            // Two steps done, one counted.
            write_with_time(&p("a.jpg"), "a", 0);
            write_with_time(&p("b.jpg"), "b", 1);
            let plan = super::JobLogPath::in_a_test(&plans.join("cut"));
            let mut cut = start(&moves, 2);
            cut.count_step_done();
            std::fs::copy(cut.path(), &plan).unwrap();
            drop(cut);
            let (a, b) = match undo {
                true => ("a", "b"),
                false => ("b", "a"),
            };
            assert_eq!(super::repaired(&plan, &moves, Some(1), undo), Some((2, 0)));
            assert_eq!((text("a.jpg"), text("b.jpg")), (a.into(), b.into()));
            assert!(!p(".tmp-0").exists() && !p(".tmp-1").exists() && !plan.exists());
            std::fs::remove_file(p("a.jpg")).unwrap();
            std::fs::remove_file(p("b.jpg")).unwrap();
        }
    }

    /// Risk: a photo stays under a hidden name that the plan's count does not describe.
    #[test]
    fn a_finish_that_fails_undoes_its_own_steps() {
        let dir = crate::support::test_support::temp_dir();
        let p = |n: &str| dir.join(n);
        std::fs::write(p("a.jpg"), "a").unwrap();
        // A file put at the new name by hand stops the second step.
        std::fs::write(p("b.jpg"), "other").unwrap();
        let moves = vec![(p("a.jpg"), p(".tmp-0")), (p(".tmp-0"), p("b.jpg"))];
        assert_eq!(super::finish(&moves, 0), (0, 1));
        assert_eq!(std::fs::read_to_string(p("a.jpg")).unwrap(), "a");
        assert_eq!(std::fs::read_to_string(p("b.jpg")).unwrap(), "other");
        assert!(!p(".tmp-0").exists());
    }

    /// Only the first half was counted (synced there), and the swap is finished. By the names alone
    /// it would be taken for not begun, and finishing it would swap the files back.
    #[test]
    fn a_whole_swap_counted_at_half_stays_swapped() {
        let dir = crate::support::test_support::temp_dir();
        let plans = dir.join("plans");
        std::fs::create_dir_all(&plans).unwrap();
        let p = |n: &str| dir.join(n);
        let moves = vec![
            (p("a.jpg"), p(".tmp-0")),
            (p("b.jpg"), p(".tmp-1")),
            (p(".tmp-0"), p("b.jpg")),
            (p(".tmp-1"), p("a.jpg")),
        ];
        std::fs::write(p("a.jpg"), "b").unwrap();
        std::fs::write(p("b.jpg"), "a").unwrap();
        let plan = super::JobLogPath::in_a_test(&plans.join("cut"));
        let mut cut = super::start_journal(&plans, &moves).unwrap();
        cut.count_step_done();
        cut.count_step_done();
        std::fs::copy(cut.path(), &plan).unwrap();
        drop(cut);
        assert_eq!(super::repaired(&plan, &moves, Some(2), false), Some((0, 0)));
        let text = |n| std::fs::read_to_string(p(n)).unwrap();
        assert_eq!((text("a.jpg"), text("b.jpg")), ("b".into(), "a".into()));
        assert!(!plan.exists());
    }

    /// Opening it would hold Glimt's start for good.
    #[test]
    fn passes_over_a_pipe_among_the_plans() {
        let dir = crate::support::test_support::temp_dir();
        let pipe = dir.join("rename-pipe");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&pipe)
                .status()
                .unwrap()
                .success()
        );
        assert!(super::cut_short_parts(&dir).is_empty());
    }

    /// A plan locked by a running rename is not taken for a cut-short one, nor written over by a
    /// second. One left by a crash is, and its files get their old names back, or their new ones.
    #[test]
    fn puts_cut_short_renames_right() {
        let dir = crate::support::test_support::temp_dir();
        let plans = dir.join("plans");
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n);
        // Rename Many swapping a and b through temporary names.
        let moves = vec![
            (p("a.jpg"), p(".tmp-0")),
            (p("b.jpg"), p(".tmp-1")),
            (p(".tmp-0"), p("b.jpg")),
            (p(".tmp-1"), p("a.jpg")),
        ];
        let running = super::start_journal(&plans, &moves).unwrap();
        // A second rename has a plan of its own, and neither is taken for one cut short.
        let second = super::start_journal(&plans, &moves[..1]).unwrap();
        assert_ne!(running.path(), second.path());
        assert!(super::cut_short_parts(&plans).is_empty());
        drop(second);
        // The plan is a job log of a rename, with a step for each rename and nothing done yet.
        let plan_now = crate::files::job_log::read_job_log_without_lock(running.path()).unwrap();
        let crate::files::job_log::LogRead::Log { job, records, .. } = plan_now else {
            panic!("not a job log");
        };
        assert_eq!(
            super::rename_records(job, &records).map(|(m, done, _)| (m, done)),
            Some((moves.clone(), 0))
        );
        drop(running);
        assert!(std::fs::read_dir(&plans).unwrap().next().is_none());
        // A plan finished while another window waits for its lock is not taken for one cut short.
        let finishing = super::start_journal(&plans, &moves).unwrap();
        let ends = crate::support::threads::spawn_in_a_test(move || {
            std::thread::sleep(std::time::Duration::from_millis(30));
            drop(finishing);
        });
        assert!(super::cut_short_parts(&plans).is_empty());
        ends.join().unwrap();
        // Cut short after two steps: both files under hidden names.
        std::fs::write(p(".tmp-0"), "a").unwrap();
        std::fs::write(p(".tmp-1"), "b").unwrap();
        let mut cut = super::start_journal(&plans, &moves).unwrap();
        cut.count_step_done();
        cut.count_step_done();
        let plan = cut.path().to_path_buf();
        std::mem::forget(cut);
        // As after a crash, the lock is gone with the process.
        let found = {
            std::fs::copy(&plan, plans.join("crashed")).unwrap();
            super::cut_short_parts(&plans)
        };
        let (path, read, done) = found
            .into_iter()
            .find(|f| f.0.ends_with("crashed"))
            .unwrap();
        assert_eq!((&read, done), (&moves, Some(2)));
        let text = |n| std::fs::read_to_string(p(n)).unwrap();
        // Cut short between the link and the unlink of the third step, b.jpg and .tmp-0 are one
        // file. When finished, the old name goes, and nothing is left to ask about again.
        std::fs::hard_link(p(".tmp-0"), p("b.jpg")).unwrap();
        std::fs::copy(&path, plans.join("linked")).unwrap();
        assert_eq!(
            super::repaired(
                &super::JobLogPath::in_a_test(&plans.join("linked")),
                &read,
                Some(2),
                false
            ),
            Some((2, 0))
        );
        assert_eq!((text("a.jpg"), text("b.jpg")), ("b".into(), "a".into()));
        assert!(!p(".tmp-0").exists());
        std::fs::rename(p("a.jpg"), p(".tmp-1")).unwrap();
        std::fs::rename(p("b.jpg"), p(".tmp-0")).unwrap();
        // The same is put back. The new name of the half-done step goes, then the two before.
        std::fs::hard_link(p(".tmp-0"), p("b.jpg")).unwrap();
        std::fs::copy(&path, plans.join("linked")).unwrap();
        assert_eq!(
            super::repaired(
                &super::JobLogPath::in_a_test(&plans.join("linked")),
                &read,
                Some(2),
                true
            ),
            Some((3, 0))
        );
        assert_eq!((text("a.jpg"), text("b.jpg")), ("a".into(), "b".into()));
        std::fs::rename(p("a.jpg"), p(".tmp-0")).unwrap();
        std::fs::rename(p("b.jpg"), p(".tmp-1")).unwrap();
        // While another window puts it right, this one does nothing.
        let other = std::fs::File::open(&path).unwrap();
        other.lock().unwrap();
        assert_eq!(super::repaired(&path, &read, done, true), None);
        drop(other);
        assert_eq!(super::repaired(&path, &read, done, true), Some((2, 0)));
        assert_eq!((text("a.jpg"), text("b.jpg")), ("a".into(), "b".into()));
        assert!(!path.exists());
        // One that opened it before it was deleted finds it has no name left.
        std::fs::write(&path, "x").unwrap();
        let opened = std::fs::File::open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(!super::is_linked(&opened).unwrap());
        // A second window that asked about it too finds it gone, and does nothing.
        assert_eq!(super::repaired(&path, &read, done, true), None);
        assert_eq!((text("a.jpg"), text("b.jpg")), ("a".into(), "b".into()));
        // Finishing instead gives the new names.
        std::fs::rename(p("a.jpg"), p(".tmp-0")).unwrap();
        std::fs::rename(p("b.jpg"), p(".tmp-1")).unwrap();
        std::fs::copy(&plan, plans.join("crashed")).unwrap();
        assert_eq!(
            super::repaired(
                &super::JobLogPath::in_a_test(&plans.join("crashed")),
                &moves,
                Some(2),
                false
            ),
            Some((2, 0))
        );
        assert_eq!((text("a.jpg"), text("b.jpg")), ("b".into(), "a".into()));
        // Cut short after three steps, where the names alone look like after one, the plan is
        // finished. The swap is whole and the plan gone, so it is not done a second time. It can
        // also be undone.
        let after_three = || {
            std::fs::write(p(".tmp-1"), "b").unwrap();
            std::fs::write(p("b.jpg"), "a").unwrap();
            std::fs::remove_file(p("a.jpg")).unwrap();
            std::fs::copy(&plan, plans.join("crashed")).unwrap();
        };
        after_three();
        assert_eq!(
            super::repaired(
                &super::JobLogPath::in_a_test(&plans.join("crashed")),
                &moves,
                Some(3),
                false
            ),
            Some((1, 0))
        );
        assert_eq!((text("a.jpg"), text("b.jpg")), ("b".into(), "a".into()));
        assert!(!plans.join("crashed").exists());
        after_three();
        assert_eq!(
            super::repaired(
                &super::JobLogPath::in_a_test(&plans.join("crashed")),
                &moves,
                Some(3),
                true
            ),
            Some((3, 0))
        );
        assert_eq!((text("a.jpg"), text("b.jpg")), ("a".into(), "b".into()));
    }

    /// "Put the old names back", chosen after "Later", renames nothing until that file has gone.
    /// Risk: another file is given a photo's old name.
    #[test]
    fn a_name_another_file_took_after_later_is_left() {
        let dir = crate::support::test_support::temp_dir();
        let (plans, p) = (dir.join("plans"), |n: &str| dir.join(n));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(p("a.jpg"), "a").unwrap();
        std::fs::write(p("c.jpg"), "c").unwrap();
        let moves = vec![(p("a.jpg"), p("b.jpg")), (p("c.jpg"), p("d.jpg"))];
        let mut plan = super::start_journal(&plans, &moves).unwrap();
        for (a, b) in &moves {
            super::rename_step(crate::files::file_io::Checked::in_a_test(a), b)
                .done_in_a_test()
                .in_a_test();
            plan.count_step_done();
        }
        plan.keep_on_disk();
        // After "Later", the photo at d.jpg goes, and another file takes its name.
        std::fs::remove_file(p("d.jpg")).unwrap();
        std::fs::write(p("d.jpg"), "another").unwrap();
        let (plan, moves, done) = super::cut_short_parts(&plans).remove(0);
        assert_eq!(super::repaired(&plan, &moves, done, true), Some((0, 1)));
        let read = |n: &str| std::fs::read_to_string(p(n)).unwrap();
        assert_eq!(
            (read("b.jpg"), read("d.jpg")),
            ("a".into(), "another".into())
        );
        assert!(!p("a.jpg").exists() && !p("c.jpg").exists());
        assert_eq!(super::cut_short_parts(&plans).len(), 1);
        std::fs::remove_file(p("d.jpg")).unwrap();
        assert_eq!(super::repaired(&plan, &moves, done, true), Some((1, 0)));
        assert_eq!(read("a.jpg"), "a");
        assert!(super::cut_short_parts(&plans).is_empty());
        assert!(!plan.exists());
    }

    /// A rename keeps a file's time to the nanosecond, so the plan's checks compare it exactly.
    /// Risk: the 2 seconds that a Move to another disk allows reach them too, and a photo of a
    /// batch export written a second later is given the plan's photo's old name.
    #[test]
    fn a_file_of_the_same_size_a_second_off_is_another_file() {
        let dir = crate::support::test_support::temp_dir();
        let (plans, p) = (dir.join("plans"), |n: &str| dir.join(n));
        std::fs::create_dir_all(&dir).unwrap();
        let set_time = |path: &std::path::Path, seconds| {
            let file = std::fs::File::options().write(true).open(path).unwrap();
            let time = std::time::UNIX_EPOCH + std::time::Duration::new(seconds, 500_000_000);
            file.set_modified(time).unwrap();
        };
        std::fs::write(p("a.jpg"), "a").unwrap();
        set_time(&p("a.jpg"), 1_700_000_000);
        let moves = vec![(p("a.jpg"), p("b.jpg"))];
        let mut plan = super::start_journal(&plans, &moves).unwrap();
        super::rename_step(
            crate::files::file_io::Checked::in_a_test(&moves[0].0),
            &moves[0].1,
        )
        .done_in_a_test()
        .in_a_test();
        plan.count_step_done();
        plan.keep_on_disk();
        // Another photo of the batch, of the same size and a second later, takes b.jpg's name.
        std::fs::remove_file(p("b.jpg")).unwrap();
        std::fs::write(p("b.jpg"), "x").unwrap();
        set_time(&p("b.jpg"), 1_700_000_001);
        let (plan, moves, done) = super::cut_short_parts(&plans).remove(0);
        assert!(
            super::names_left(&super::CutShort::in_a_test(&plan, &moves, done), true)
                .contains(": ")
        );
        assert_eq!(super::repaired(&plan, &moves, done, true), Some((0, 1)));
        assert_eq!(std::fs::read_to_string(p("b.jpg")).unwrap(), "x");
        assert!(!p("a.jpg").exists());
    }

    /// Glimt itself writes it anew when a keyword is saved. Risk: every start refuses the repair.
    #[test]
    fn a_sidecar_rewritten_after_later_still_goes_back() {
        let dir = crate::support::test_support::temp_dir();
        let (plans, p) = (dir.join("plans"), |n: &str| dir.join(n));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(p("a.jpg"), "a").unwrap();
        std::fs::write(p("a.jpg.xmp"), "old").unwrap();
        let moves = vec![(p("a.jpg"), p("b.jpg")), (p("a.jpg.xmp"), p("b.jpg.xmp"))];
        let mut plan = super::start_journal(&plans, &moves).unwrap();
        for (a, b) in &moves {
            super::rename_step(crate::files::file_io::Checked::in_a_test(a), b)
                .done_in_a_test()
                .in_a_test();
            plan.count_step_done();
        }
        plan.keep_on_disk();
        // After "Later", a keyword is saved: the sidecar is written anew, as a new file.
        std::fs::remove_file(p("b.jpg.xmp")).unwrap();
        std::fs::write(p("b.jpg.xmp"), "new keyword").unwrap();
        let (plan, moves, done) = super::cut_short_parts(&plans).remove(0);
        assert_eq!(super::repaired(&plan, &moves, done, true), Some((2, 0)));
        let read = |n: &str| std::fs::read_to_string(p(n)).unwrap();
        assert_eq!(
            (read("a.jpg"), read("a.jpg.xmp")),
            ("a".into(), "new keyword".into())
        );
        assert!(super::cut_short_parts(&plans).is_empty());
    }

    /// As on a share that dropped for a moment. The plan stays. Risk: a failed look taken for
    /// NotFound lets the step run without its check.
    #[test]
    fn a_photo_that_cannot_be_looked_at_stops_the_repair() {
        let dir = crate::support::test_support::temp_dir();
        let (plans, p) = (dir.join("plans"), |n: &str| dir.join(n));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(p("a.jpg"), "a").unwrap();
        let moves = vec![(p("a.jpg"), p("b.jpg"))];
        let mut plan = super::start_journal(&plans, &moves).unwrap();
        super::rename_step(
            crate::files::file_io::Checked::in_a_test(&moves[0].0),
            &moves[0].1,
        )
        .done_in_a_test()
        .in_a_test();
        plan.count_step_done();
        plan.keep_on_disk();
        let (plan, moves, done) = super::cut_short_parts(&plans).remove(0);
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.fails(&p("b.jpg"), libc::EIO);
        let repaired = super::repaired(&plan, &moves, done, true);
        drop(share);
        assert_eq!(repaired, Some((0, 1)));
        assert_eq!(std::fs::read_to_string(p("b.jpg")).unwrap(), "a");
        assert_eq!(super::cut_short_parts(&plans).len(), 1);
    }

    /// Damaged here, a share's EIO alike. It is left as it is. Risk: the steps are taken by the
    /// names alone, without the check of the files.
    #[test]
    fn a_plan_that_cannot_be_read_stops_the_repair() {
        let dir = crate::support::test_support::temp_dir();
        let (plans, p) = (dir.join("plans"), |n: &str| dir.join(n));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(p("a.jpg"), "a").unwrap();
        let moves = vec![(p("a.jpg"), p("b.jpg"))];
        let mut plan = super::start_journal(&plans, &moves).unwrap();
        super::rename_step(
            crate::files::file_io::Checked::in_a_test(&moves[0].0),
            &moves[0].1,
        )
        .done_in_a_test()
        .in_a_test();
        plan.count_step_done();
        plan.keep_on_disk();
        let (plan, moves, done) = super::cut_short_parts(&plans).remove(0);
        std::fs::write(&plan, [0xff, 0xfe]).unwrap();
        assert_eq!(super::repaired(&plan, &moves, done, true), Some((0, 1)));
        assert_eq!(std::fs::read_to_string(p("b.jpg")).unwrap(), "a");
        let shown = plan.display().to_string();
        assert!(
            super::names_left(&super::CutShort::in_a_test(&plan, &moves, done), true)
                .starts_with(&shown)
        );
        assert!(matches!(
            super::left_as_they_are(&super::CutShort::in_a_test(&plan, &moves, done)),
            Err(super::NotLeft::AskedAgain(_))
        ));
        assert!(plan.exists());
    }

    /// As a share's, a FUSE mount's or a card reader's is at a reboot. Risk: every start refuses
    /// the repair, for good.
    #[test]
    fn a_photo_on_a_device_numbered_anew_still_goes_back() {
        let dir = crate::support::test_support::temp_dir();
        let (plans, p) = (dir.join("plans"), |n: &str| dir.join(n));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(p("a.jpg"), "a").unwrap();
        let moves = vec![(p("a.jpg"), p("b.jpg"))];
        let mut plan = super::start_journal(&plans, &moves).unwrap();
        super::rename_step(
            crate::files::file_io::Checked::in_a_test(&moves[0].0),
            &moves[0].1,
        )
        .done_in_a_test()
        .in_a_test();
        plan.count_step_done();
        plan.keep_on_disk();
        let (plan, moves, done) = super::cut_short_parts(&plans).remove(0);
        // The plan names the photo by another device, as after a reboot.
        let (Some((device, inode)), size, time) =
            crate::files::file_io::fingerprint(&p("b.jpg")).unwrap()
        else {
            panic!("no device");
        };
        let written = super::Record::Written {
            number: 0,
            fingerprint: (Some((device + 1, inode)), size, time),
        };
        let file = std::fs::File::options().append(true).open(&plan).unwrap();
        (super::JobLog::found(plan.clone(), file).add_records(&[written])).unwrap();
        assert_eq!(super::repaired(&plan, &moves, done, true), Some((1, 0)));
        assert_eq!(std::fs::read_to_string(p("a.jpg")).unwrap(), "a");
    }

    /// It is turned and saved after "Later", and then a copy is saved over it (Save As, Crop). The
    /// plan takes its new size and time with each save. Risk: every start refuses the repair.
    #[test]
    fn a_photo_glimt_rewrote_after_later_still_goes_back() {
        let dir = crate::support::test_support::temp_dir();
        let plans = crate::files::job_log::jobs_dir().unwrap();
        let p = |n: &str| dir.join(n);
        std::fs::create_dir_all(&dir).unwrap();
        image::RgbImage::new(2, 3).save(p("a.png")).unwrap();
        let moves = vec![(p("a.png"), p("b.png"))];
        let mut plan = super::start_journal(&plans, &moves).unwrap();
        super::rename_step(
            crate::files::file_io::Checked::in_a_test(&moves[0].0),
            &moves[0].1,
        )
        .done_in_a_test()
        .in_a_test();
        plan.count_step_done();
        plan.keep_on_disk();
        let png = |w, h| {
            let mut bytes = std::io::Cursor::new(Vec::new());
            let image = image::RgbImage::new(w, h);
            image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
            bytes.into_inner()
        };
        // After "Later", the photo at b.png is turned and saved, then a copy is saved over it.
        let read = crate::files::file_io::fingerprint_before_reading(&p("b.png")).unwrap();
        let turned = crate::images::save::Derived::Turned;
        crate::images::save::replace_with_sidecar(
            &p("b.png"),
            &p("b.png"),
            read,
            png(3, 2),
            turned,
        )
        .unwrap();
        let asked = crate::files::file_io::fingerprint(&p("b.png"));
        let copy = crate::images::save::MadeCopy::in_a_test(png(4, 4), None);
        crate::images::save::save_copy_with_sidecar(&copy, &p("b.png"), asked).unwrap();
        let (plan, moves, done) = (super::cut_short_parts(&plans).into_iter())
            .find(|(_, moves, _)| moves[0].0 == p("a.png"))
            .expect("the plan is kept");
        assert_eq!(super::repaired(&plan, &moves, done, true), Some((1, 0)));
        assert_eq!(image::image_dimensions(p("a.png")).unwrap(), (4, 4));
    }

    /// The way out of a repair refused for good (another program changed a photo): the list of the
    /// files not under the names they were to get, a swap's hidden names among them, and then the
    /// names left as they are, with the plan gone and nothing renamed or deleted. The marks follow
    /// the renames that were done.
    #[test]
    fn a_refused_repair_can_leave_the_names_as_they_are() {
        let dir = crate::support::test_support::temp_dir();
        let (plans, p) = (dir.join("plans"), |n: &str| dir.join(n));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(p("a.jpg"), "a").unwrap();
        std::fs::write(p("b.jpg"), "b").unwrap();
        std::fs::write(p("c.jpg"), "c").unwrap();
        let hidden = |n: &str| p(&format!("{}x-{n}", super::HIDDEN_NAME));
        // A swap of a.jpg and b.jpg, then c.jpg to d.jpg, cut short with a.jpg's photo under its
        // hidden name and c.jpg's at d.jpg.
        let moves = vec![
            (p("a.jpg"), hidden("0")),
            (p("b.jpg"), p("a.jpg")),
            (hidden("0"), p("b.jpg")),
            (p("c.jpg"), p("d.jpg")),
        ];
        let mut plan = super::start_journal(&plans, &moves).unwrap();
        for k in [0, 1] {
            super::rename_step(
                crate::files::file_io::Checked::in_a_test(&moves[k].0),
                &moves[k].1,
            )
            .done_in_a_test()
            .in_a_test();
            plan.count_step_done();
        }
        plan.keep_on_disk();
        // Another program changes the photo now at a.jpg (b's), so the repair is refused.
        std::fs::write(p("a.jpg"), "b, edited").unwrap();
        let (plan, moves, done) = super::cut_short_parts(&plans).remove(0);
        assert_eq!(super::repaired(&plan, &moves, done, true), Some((0, 1)));
        let list = super::names_left(&super::CutShort::in_a_test(&plan, &moves, done), true);
        let line = |now: &str, meant: &str| {
            (list.lines()).find(|l| l.starts_with(&format!("{now} → {meant}")))
        };
        let (a, b, c, d, h) = (p("a.jpg"), p("b.jpg"), p("c.jpg"), p("d.jpg"), hidden("0"));
        let shown = |p: &std::path::PathBuf| p.display().to_string();
        assert!(line(&shown(&h), &shown(&a)).is_some(), "{list}");
        assert!(
            line(&shown(&a), &shown(&b)).is_some_and(|l| l.contains(": ")),
            "{list}"
        );
        assert!(line(&shown(&c), &shown(&c)).is_none(), "{list}");
        assert!(!list.contains(&shown(&d)), "{list}");
        let followed =
            super::left_as_they_are(&super::CutShort::in_a_test(&plan, &moves, done)).unwrap();
        assert_eq!(
            followed,
            vec![(a.clone(), h.clone()), (b.clone(), a.clone())]
        );
        assert!(super::cut_short_parts(&plans).is_empty());
        assert!(!plan.exists());
        let read = |p: &std::path::PathBuf| std::fs::read_to_string(p).unwrap();
        assert_eq!(
            (read(&h), read(&a), read(&c)),
            ("a".into(), "b, edited".into(), "c".into())
        );
        assert!(!b.exists() && !d.exists());
    }

    /// In a swap cut short, the photo with a sidecar went to its hidden name, its sidecar's step
    /// failed, and Glimt was killed while the window put the names back. Risk: the sidecar lies at
    /// the sidecar's name of the other photo's new name, and is given to the other photo as one
    /// that another window wrote (#321).
    #[test]
    fn leaving_the_names_gives_no_photo_the_sidecar_planned_for_another() {
        let dir = crate::support::test_support::temp_dir();
        let (plans, p) = (dir.join("plans"), |n: &str| dir.join(n));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(p("a.jpg"), "a").unwrap();
        std::fs::write(p("a.jpg.xmp"), "a's keywords").unwrap();
        std::fs::write(p("b.jpg"), "b").unwrap();
        let hidden = |k: usize| p(&format!("{}x-{k}", super::HIDDEN_NAME));
        // The swap of a.jpg, with its sidecar, and b.jpg, as Rename Many plans it.
        let moves = vec![
            (p("a.jpg"), hidden(0)),
            (p("a.jpg.xmp"), hidden(1)),
            (p("b.jpg"), hidden(2)),
            (hidden(0), p("b.jpg")),
            (hidden(1), p("b.jpg.xmp")),
            (hidden(2), p("a.jpg")),
        ];
        let mut plan = super::start_journal(&plans, &moves).unwrap();
        super::rename_step(
            crate::files::file_io::Checked::in_a_test(&moves[0].0),
            &moves[0].1,
        )
        .done_in_a_test()
        .in_a_test();
        plan.count_step_done();
        plan.keep_on_disk();
        let (plan, moves, done) = super::cut_short_parts(&plans).remove(0);
        assert!(super::left_as_they_are(&super::CutShort::in_a_test(&plan, &moves, done)).is_ok());
        assert!(!plan.exists());
        let text = |n: &str| std::fs::read_to_string(p(n)).ok();
        assert_eq!(text("a.jpg.xmp").as_deref(), Some("a's keywords"));
        assert_eq!(text("b.jpg.xmp"), None);
    }

    /// The marks and collections follow only the files that are at their new names now. Risk:
    /// IMG_2.jpg's marks go to Trip_2.jpg, where nothing is, after IMG_2.jpg went back to its old
    /// name.
    #[test]
    fn leaving_the_names_after_a_repair_half_done_follows_each_file() {
        let dir = crate::support::test_support::temp_dir();
        let (plans, p) = (dir.join("plans"), |n: &str| dir.join(n));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(p("IMG_1.jpg"), "1").unwrap();
        std::fs::write(p("IMG_2.jpg"), "2").unwrap();
        let moves = vec![
            (p("IMG_1.jpg"), p("Trip_1.jpg")),
            (p("IMG_2.jpg"), p("Trip_2.jpg")),
        ];
        let mut plan = super::start_journal(&plans, &moves).unwrap();
        for (a, b) in &moves {
            super::rename_step(crate::files::file_io::Checked::in_a_test(a), b)
                .done_in_a_test()
                .in_a_test();
            plan.count_step_done();
        }
        plan.keep_on_disk();
        // The card is imported again, so IMG_1.jpg's name is taken: only IMG_2.jpg goes back.
        std::fs::write(p("IMG_1.jpg"), "new").unwrap();
        let (plan, moves, done) = super::cut_short_parts(&plans).remove(0);
        assert_eq!(super::repaired(&plan, &moves, done, true), Some((1, 1)));
        let followed =
            super::left_as_they_are(&super::CutShort::in_a_test(&plan, &moves, done)).unwrap();
        assert_eq!(followed, vec![(p("IMG_1.jpg"), p("Trip_1.jpg"))]);
    }

    /// The file was there, and it is told. Risk: a failed look leaves the pair out without a word,
    /// the plan goes, and the photo loses its marks for good.
    #[test]
    fn leaving_the_names_follows_a_file_that_cannot_be_looked_at() {
        let dir = crate::support::test_support::temp_dir();
        let (plans, p) = (dir.join("plans"), |n: &str| dir.join(n));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(p("a.jpg"), "a").unwrap();
        let moves = vec![(p("a.jpg"), p("b.jpg"))];
        let mut plan = super::start_journal(&plans, &moves).unwrap();
        super::rename_step(
            crate::files::file_io::Checked::in_a_test(&moves[0].0),
            &moves[0].1,
        )
        .done_in_a_test()
        .in_a_test();
        plan.count_step_done();
        plan.keep_on_disk();
        let (plan, moves, done) = super::cut_short_parts(&plans).remove(0);
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.fails(&p("b.jpg"), libc::EIO);
        let _ = crate::files::file_io::take_saves_failed();
        let followed =
            super::left_as_they_are(&super::CutShort::in_a_test(&plan, &moves, done)).ok();
        drop(share);
        assert_eq!(followed, Some(vec![(p("a.jpg"), p("b.jpg"))]));
        let told = crate::files::file_io::take_saves_failed();
        assert!(told.iter().any(|t| t.contains("b.jpg")), "{told:?}");
    }

    /// A case-only rename on a disk that ignores case, whose plan stays for a later start. Risk: a
    /// look at A.jpg, which finds a.jpg on such a disk, gives the marks to a name the photo may not
    /// have (#385).
    #[test]
    fn leaving_a_folding_name_whose_listing_fails_follows_nothing() {
        let dir = crate::support::test_support::temp_dir();
        let (plans, photos) = (dir.join("plans"), dir.join("photos"));
        let p = |n: &str| photos.join(n);
        std::fs::create_dir_all(&photos).unwrap();
        std::fs::write(p("a.jpg"), "a").unwrap();
        let moves = vec![(p("a.jpg"), p("A.jpg"))];
        let mut plan = super::start_journal(&plans, &moves).unwrap();
        super::rename_step(
            crate::files::file_io::Checked::in_a_test(&moves[0].0),
            &moves[0].1,
        )
        .done_in_a_test()
        .in_a_test();
        plan.count_step_done();
        plan.keep_on_disk();
        let (plan, moves, _) = super::cut_short_parts(&plans).remove(0);
        let (known, folders) = super::read_plan_known(&plan, moves.len()).unwrap();
        // The one step done, as the count tells it; a look cannot tell it on such a disk.
        let files = super::files_of(&moves, 1, &known);
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.folds_case();
        share.listing_fails(&photos, libc::EIO);
        let left = super::followed_when_left(&moves, folders, &files).ok();
        share.take_rules_not_reached();
        drop(share);
        let followed = left.map(|(followed, told)| (followed, told.is_err()));
        assert_eq!(followed, Some((Vec::new(), true)));
    }

    /// After a repair that stopped half way, as the plan's fingerprint of the photo shows. Risk: a
    /// failed look at Trip_2.jpg gives it IMG_2.jpg's marks, though nothing is there.
    #[test]
    fn leaving_the_names_keeps_the_marks_of_a_photo_back_at_its_old_name() {
        let dir = crate::support::test_support::temp_dir();
        let (plans, p) = (dir.join("plans"), |n: &str| dir.join(n));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(p("IMG_1.jpg"), "1").unwrap();
        std::fs::write(p("IMG_2.jpg"), "2").unwrap();
        let moves = vec![
            (p("IMG_1.jpg"), p("Trip_1.jpg")),
            (p("IMG_2.jpg"), p("Trip_2.jpg")),
        ];
        let mut plan = super::start_journal(&plans, &moves).unwrap();
        for (a, b) in &moves {
            super::rename_step(crate::files::file_io::Checked::in_a_test(a), b)
                .done_in_a_test()
                .in_a_test();
            plan.count_step_done();
        }
        plan.keep_on_disk();
        // IMG_1.jpg's name is taken, so only IMG_2.jpg goes back.
        std::fs::write(p("IMG_1.jpg"), "new").unwrap();
        let (plan, moves, done) = super::cut_short_parts(&plans).remove(0);
        assert_eq!(super::repaired(&plan, &moves, done, true), Some((1, 1)));
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.fails(&p("Trip_2.jpg"), libc::EIO);
        let followed =
            super::left_as_they_are(&super::CutShort::in_a_test(&plan, &moves, done)).ok();
        drop(share);
        assert_eq!(followed, Some(vec![(p("IMG_1.jpg"), p("Trip_1.jpg"))]));
    }

    /// The plan is on disk with its name before the first rename, and the folder of the renames is
    /// synced once before the plan is removed. A plan kept on disk needs no such sync.
    #[test]
    fn the_plan_goes_only_after_the_renames_are_on_disk() {
        let dir = crate::support::test_support::temp_dir();
        let plans = dir.join("plans");
        let p = |n: &str| dir.join("photos").join(n);
        let moves = vec![(p("a.jpg"), p("b.jpg")), (p("c.jpg"), p("d.jpg"))];
        crate::files::file_io::FOLDERS_SYNCED.take();
        let plan = super::start_journal(&plans, &moves).unwrap();
        assert_eq!(
            crate::files::file_io::FOLDERS_SYNCED.take(),
            [plans.clone(), dir.clone()]
        );
        drop(plan);
        assert_eq!(
            crate::files::file_io::FOLDERS_SYNCED.take(),
            [dir.join("photos"), plans.clone()]
        );
        let kept = super::start_journal(&plans, &moves).unwrap();
        crate::files::file_io::FOLDERS_SYNCED.take();
        kept.keep_on_disk();
        assert!(crate::files::file_io::FOLDERS_SYNCED.take().is_empty());
    }

    /// Once, both after a Rename Many and after a repair that finished the renames, once the window
    /// has followed them.
    #[test]
    fn the_plan_goes_and_the_user_is_told_when_the_renames_did_not_reach_the_disk() {
        use crate::files::file_io::take_saves_failed;
        let dir = crate::support::test_support::temp_dir();
        let plans = dir.join("plans");
        let moves = vec![(dir.join("a.jpg"), dir.join("b.jpg"))];
        // What this thread told, which no other test can take.
        let told_once = || take_saves_failed().len() == 1;
        let plan = super::start_journal(&plans, &moves).unwrap();
        let path = plan.path().to_path_buf();
        take_saves_failed();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.syncs_fail(libc::EIO);
        drop(plan);
        drop(share);
        assert!(!path.exists() && told_once());
        let plan = super::start_journal(&plans, &moves).unwrap();
        let path = plan.path().clone();
        plan.keep_on_disk();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.syncs_fail(libc::EIO);
        assert_eq!(super::repaired(&path, &moves, Some(1), false), Some((0, 0)));
        drop(share);
        assert!(!path.exists() && told_once());
    }

    /// A count of half would tell the next start that the swap was done while the names are those
    /// of the start.
    #[test]
    fn the_middle_of_a_swap_is_not_counted_when_its_names_did_not_reach_the_disk() {
        let own = crate::support::test_support::temp_dir();
        // Not there yet.
        let dir = own.join("new");
        let moves = vec![(dir.join("a"), dir.join("b"))];
        let mut plan = super::start_journal(&dir, &moves).unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.syncs_fail(libc::EIO);
        let counted = plan.count_middle_of_swap_done();
        drop(share);
        assert!(counted.is_err());
        plan.keep_on_disk();
        assert_eq!(super::cut_short_parts(&dir)[0].2, Some(0));
    }

    /// On a full state disk. The caller then undoes the swap. Risk: a kill just after the swap
    /// leaves a plan that the next start reads as a swap not begun, whose Finish swaps the photos
    /// back and puts the marks on the other photo.
    #[test]
    fn the_middle_of_a_swap_is_not_counted_when_its_count_did_not_reach_the_disk() {
        let own = crate::support::test_support::temp_dir();
        // Not there yet.
        let dir = own.join("new");
        let moves = vec![(dir.join("a"), dir.join("b"))];
        let mut plan = super::start_journal(&dir, &moves).unwrap();
        plan.refuse_writes();
        assert!(plan.count_middle_of_swap_done().is_err());
        drop(plan);
    }

    /// Risk: a step of Rename Many changes a name with the proof of another name, or takes a file
    /// from a name as a hidden one that is no hidden name of the plan's own.
    #[test]
    fn a_step_takes_only_the_proof_of_its_own_name() {
        use super::StepProof;
        use crate::files::file_io::Checked;
        let dir = crate::support::test_support::temp_dir();
        let p = |n: &str| dir.join(n);
        for n in ["a", "b"] {
            std::fs::write(p(n), n).unwrap();
        }
        let swap = vec![
            (p("a"), p(".t0")),
            (p("b"), p(".t1")),
            (p(".t0"), p("b")),
            (p(".t1"), p("a")),
        ];
        let mut plan = super::start_journal(&p("plans"), &swap).unwrap();
        let other = Checked::in_a_test(&swap[1].0);
        assert!(
            plan.rename_step(0, StepProof::Photo(other))
                .has_failed_in_a_test()
        );
        assert!(
            plan.rename_step(0, StepProof::HiddenName)
                .has_failed_in_a_test()
        );
        assert!(p("a").exists() && !p(".t0").exists());
        // Risk: a file planted at a hidden name before the plan's own step gave it is renamed as
        // the plan's file.
        std::fs::write(p(".t0"), "planted").unwrap();
        std::fs::rename(p("b"), p("b.kept")).unwrap();
        assert!(
            plan.rename_step(2, StepProof::HiddenName)
                .has_failed_in_a_test()
        );
        assert!(!p("b").exists());
        std::fs::rename(p("b.kept"), p("b")).unwrap();
        std::fs::remove_file(p(".t0")).unwrap();
        for (k, (from, _)) in swap[..2].iter().enumerate() {
            let own = Checked::in_a_test(from);
            plan.rename_step(k, StepProof::Photo(own))
                .done_in_a_test()
                .in_a_test();
        }
        for k in 2..4 {
            plan.rename_step(k, StepProof::HiddenName)
                .done_in_a_test()
                .in_a_test();
        }
        assert_eq!(std::fs::read_to_string(p("a")).unwrap(), "b");
        assert_eq!(std::fs::read_to_string(p("b")).unwrap(), "a");
        drop(plan);
    }

    /// Its renames could not be undone, and the next start finds it with the steps it had done.
    #[test]
    fn a_kept_plan_stays() {
        let own = crate::support::test_support::temp_dir();
        // Not there yet.
        let dir = own.join("new");
        let moves = vec![(dir.join("a"), dir.join("b"))];
        let mut plan = super::start_journal(&dir, &moves).unwrap();
        plan.count_step_done();
        plan.keep_on_disk();
        let left = super::cut_short_parts(&dir);
        assert_eq!((left.len(), left[0].2), (1, Some(1)));
    }

    /// It counts as left, not as gone, so the plan is kept. Here the error is "not a folder"; on a
    /// share it is EIO.
    #[test]
    fn a_name_that_cannot_be_read_is_left() {
        let dir = crate::support::test_support::temp_dir();
        std::fs::write(dir.join("f"), b"").unwrap();
        let moves = [(dir.join("f/a.jpg"), dir.join("b.jpg"))];
        assert_eq!(super::finish(&moves, 0), (0, 1));
        assert_eq!(
            super::finish(&[(dir.join("gone"), dir.join("b.jpg"))], 0),
            (0, 0)
        );
    }

    /// One of them may be gone from a share whose cache still shows it, both as the step is done
    /// and as the plan is put back.
    #[test]
    fn a_second_name_goes_only_when_the_other_opens() {
        let dir = crate::support::test_support::temp_dir();
        let plans = dir.join("plans");
        std::fs::create_dir_all(&plans).unwrap();
        let p = |n: &str| dir.join(n);
        let moves = vec![(p("a.jpg"), p("b.jpg"))];
        std::fs::write(p("a.jpg"), "a").unwrap();
        std::fs::hard_link(p("a.jpg"), p("b.jpg")).unwrap();
        // The share's cache still shows b.jpg, which an open finds gone.
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.opens_fail(&p("b.jpg"), libc::ENOENT);
        let step = super::rename_step(
            crate::files::file_io::Checked::in_a_test(&p("a.jpg")),
            &p("b.jpg"),
        );
        drop(share);
        assert!(step.has_failed_in_a_test() && p("a.jpg").exists());
        let plan = super::JobLogPath::in_a_test(&plans.join("cut"));
        let cut = super::start_journal(&plans, &moves).unwrap();
        std::fs::copy(cut.path(), &plan).unwrap();
        drop(cut);
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.opens_fail(&p("a.jpg"), libc::ENOENT);
        super::repaired(&plan, &moves, Some(0), true);
        drop(share);
        assert!(p("b.jpg").exists());
    }

    /// With a step that has no new name, by its file, and no question asks about it. Risk: a
    /// damaged plan is kept without a word, its photos' names free for other renames.
    #[test]
    fn a_damaged_plan_is_held_and_told() {
        let dir = crate::support::test_support::temp_dir();
        let (plans, p) = (dir.join("plans"), |n: &str| dir.join(n));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(p("a.jpg"), "a").unwrap();
        let moves = vec![(p("a.jpg"), p("c.jpg"))];
        let plan = super::start_journal(&plans, &moves).unwrap();
        let path = plan.path().clone();
        plan.keep_on_disk();
        let text = std::fs::read(&path).unwrap();
        let to = p("c.jpg").into_os_string().into_encoded_bytes();
        let at = text.windows(to.len()).position(|w| w == to).unwrap();
        let damaged = [&text[..at], b"-", &text[at + to.len()..]].concat();
        std::fs::write(&path, damaged).unwrap();
        let _ = crate::files::file_io::take_saves_failed();
        let folder = super::JobsFolder::in_a_test(&plans);
        let (found, held) = super::jobs_cut_short_holding_their_names(&folder, |_| {});
        assert!(found.is_empty());
        assert!(held.contains(&p("a.jpg")), "{held:?}");
        let told = crate::files::file_io::take_saves_failed();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(told.iter().any(|t| t.contains(&name)), "{told:?}");
        assert!(super::cut_short_plans(&plans).is_empty());
        assert!(path.exists());
    }

    /// Once by a start, which goes on, and again when it is put right, which renames nothing and
    /// asks about it again. Only the lock's answer means another window. Risk: an EIO or EACCES on
    /// Glimt's own folder leaves a plan cut short without a word (#371).
    #[test]
    fn a_plan_that_cannot_be_opened_is_told() {
        let dir = crate::support::test_support::temp_dir();
        let (plans, p) = (dir.join("plans"), |n: &str| dir.join(n));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(p("a.jpg"), "a").unwrap();
        let moves = vec![(p("a.jpg"), p("c.jpg"))];
        let plan = super::start_journal(&plans, &moves).unwrap();
        let path = plan.path().clone();
        plan.keep_on_disk();
        let [cut_short] = &super::cut_short_plans(&plans)[..] else {
            panic!("not one plan cut short");
        };
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let told_of_it = || {
            let told = crate::files::file_io::take_saves_failed();
            told.iter().filter(|t| t.contains(&name)).count()
        };
        let _ = crate::files::file_io::take_saves_failed();
        let share = crate::support::test_support::SimulatedShare::over(&plans);
        share.opens_fail(&path, libc::EIO);
        let folder = super::JobsFolder::in_a_test(&plans);
        let _ = super::jobs_cut_short_holding_their_names(&folder, |_| {});
        assert!(super::cut_short_plans(&plans).is_empty());
        assert_eq!(told_of_it(), 1, "told other than once at the start");
        let repaired = super::repair_cut_short(cut_short, true, &super::MarksAtOldNames::new());
        drop(share);
        let repaired = repaired.expect("taken for a plan that another window has");
        assert_eq!((repaired.renamed, repaired.left), (0, 1));
        assert_eq!(told_of_it(), 1, "the repair did not tell it");
        assert!(path.exists() && p("a.jpg").exists());
    }

    /// Once for the save, whether the plan cannot be read, or not opened to be locked. A read of
    /// the plan's marks at the new names tells it too. Risk: the plan's error taken for another
    /// window's work, so that it lacks the photo's new fingerprint untold, and the repair refuses
    /// the photo as another file.
    #[test]
    fn a_plan_a_save_cannot_note_in_is_told() {
        let dir = crate::support::test_support::temp_dir();
        let (plans, p) = (dir.join("plans"), |n: &str| dir.join(n));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(p("a.jpg"), "a").unwrap();
        let moves = vec![(p("a.jpg"), p("c.jpg"))];
        let plan = super::start_journal(&plans, &moves).unwrap();
        let path = plan.path().clone();
        plan.keep_on_disk();
        let before = crate::files::file_io::fingerprint(&p("a.jpg")).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let told_of_it = || {
            let told = crate::files::file_io::take_saves_failed();
            told.iter()
                .filter(|t| t.contains("Could not save") && t.contains(&name))
                .count()
        };
        let _ = crate::files::file_io::take_saves_failed();
        let folder = super::JobsFolder::in_a_test(&plans);
        // The plan cannot be read.
        let share = crate::support::test_support::SimulatedShare::over(&plans);
        share.opens_fail(&path, libc::EIO);
        super::note_written_anew_in_job_logs(&folder, &p("a.jpg"), before);
        assert_eq!(told_of_it(), 1, "a plan that cannot be read");
        // Nor can its marks at the new names, which are told too.
        assert!(super::read_marks_at_new_names(&path).is_empty());
        drop(share);
        let told = crate::files::file_io::take_saves_failed();
        assert_eq!(told.iter().filter(|t| t.contains(&name)).count(), 1);
        // The plan can be read, but not opened to be locked, which opens it for writing too.
        let share = crate::support::test_support::SimulatedShare::over(&plans);
        share.lock_opens_fail(&path, libc::EROFS);
        super::note_written_anew_in_job_logs(&folder, &p("a.jpg"), before);
        drop(share);
        assert_eq!(told_of_it(), 1, "a plan that cannot be opened to be locked");
    }

    /// The window's Leave leaves the plan, and a start keeps it, holds its names and tells it,
    /// until the stick is back. Risk: the names are followed to where nothing is, and the photos'
    /// marks are lost when the stick comes back.
    #[test]
    fn names_left_as_they_are_wait_for_their_stick() {
        let dir = crate::support::test_support::temp_dir();
        let (stick, plans) = (dir.join("stick"), dir.join("plans"));
        std::fs::create_dir_all(&stick).unwrap();
        let p = |n: &str| stick.join(n);
        // Its folder on another device, as an empty mount point is.
        let take_out = || {
            super::ON_ANOTHER_DEVICE.with_borrow_mut(|folders| folders.push(stick.clone()));
        };
        let moves = vec![(p("a.jpg"), p("c.jpg"))];
        std::fs::write(p("a.jpg"), "a").unwrap();
        let mut plan = super::start_journal(&plans, &moves).unwrap();
        std::fs::rename(p("a.jpg"), p("c.jpg")).unwrap();
        plan.count_step_done();
        let path = plan.path().clone();
        plan.keep_on_disk();
        let cut_short = super::CutShort::in_a_test(&path, &moves, Some(1));
        // Left as they are, and killed before the window followed them.
        let marks_now = super::MarksAtOldNames::from([(p("a.jpg"), (0, 2))]);
        let (_, kept) = super::leave_names(&cut_short, &marks_now).unwrap();
        drop(kept.unwrap());
        // A start without the stick keeps the plan, holds its names and tells it.
        take_out();
        let folder = super::JobsFolder::in_a_test(&plans);
        let (found, held) = super::jobs_cut_short_holding_their_names(&folder, |_| {});
        assert!(found.is_empty());
        assert!(held.contains(&p("c.jpg")), "{held:?}");
        assert_eq!(crate::files::file_io::take_saves_failed().len(), 1);
        assert!(path.exists());
        // The stick back, the start follows the plan.
        super::ON_ANOTHER_DEVICE.with_borrow_mut(Vec::clear);
        let mut found = super::renames_done_in(&plans);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].pairs(), moves);
        found.remove(0).remove_now();
        // The window's Leave without the stick leaves nothing, and the plan is asked about again.
        std::fs::write(p("a.jpg"), "a").unwrap();
        let mut plan = super::start_journal(&plans, &moves).unwrap();
        std::fs::rename(p("a.jpg"), p("c.jpg")).unwrap();
        plan.count_step_done();
        let path = plan.path().clone();
        plan.keep_on_disk();
        take_out();
        let cut_short = super::CutShort::in_a_test(&path, &moves, Some(1));
        let left = super::leave_names(&cut_short, &marks_now);
        assert!(
            matches!(left, Err(super::NotLeft::AskedAgain(_))),
            "{:?}",
            left.map(|l| l.0)
        );
        assert_eq!(super::cut_short_plans(&plans).len(), 1);
        super::ON_ANOTHER_DEVICE.with_borrow_mut(Vec::clear);
    }

    /// At the window's Leave and at a start: the folder, looked at again after the names, is then
    /// an empty mount point on another device. Risk: a card pulled out during the looks takes its
    /// names for gone, and the plan goes with the photos' marks left at their old names.
    #[test]
    fn a_stick_pulled_out_while_names_left_are_looked_at_keeps_the_plan() {
        let dir = crate::support::test_support::temp_dir();
        let (stick, plans) = (dir.join("stick"), dir.join("plans"));
        std::fs::create_dir_all(&stick).unwrap();
        let p = |n: &str| stick.join(n);
        let pull_out_during_the_looks = || {
            let pulled = stick.clone();
            super::BEFORE_THE_NAMES.set(Some(Box::new(move || {
                std::fs::rename(pulled.join("c.jpg"), pulled.join("c.jpg.away")).unwrap();
                super::ON_ANOTHER_DEVICE.with_borrow_mut(|folders| folders.push(pulled));
            })));
        };
        let put_back = || {
            assert!(
                super::BEFORE_THE_NAMES.take().is_none(),
                "the names were not looked at"
            );
            super::ON_ANOTHER_DEVICE.with_borrow_mut(Vec::clear);
            std::fs::rename(p("c.jpg.away"), p("c.jpg")).unwrap();
        };
        let moves = vec![(p("a.jpg"), p("c.jpg"))];
        std::fs::write(p("a.jpg"), "a").unwrap();
        let mut plan = super::start_journal(&plans, &moves).unwrap();
        std::fs::rename(p("a.jpg"), p("c.jpg")).unwrap();
        plan.count_step_done();
        let path = plan.path().clone();
        plan.keep_on_disk();
        let cut_short = super::CutShort::in_a_test(&path, &moves, Some(1));
        let marks_now = super::MarksAtOldNames::from([(p("a.jpg"), (0, 2))]);
        // The window's Leave.
        pull_out_during_the_looks();
        let left = super::leave_names(&cut_short, &marks_now);
        put_back();
        assert!(left.is_err(), "{:?}", left.map(|l| l.0));
        assert_eq!(super::cut_short_plans(&plans).len(), 1);
        // Left as they are, and killed before the window followed them: a start.
        let (_, kept) = super::leave_names(&cut_short, &marks_now).unwrap();
        drop(kept.unwrap());
        pull_out_during_the_looks();
        let folder = super::JobsFolder::in_a_test(&plans);
        let (found, held) = super::jobs_cut_short_holding_their_names(&folder, |_| {});
        put_back();
        assert!(found.is_empty(), "followed while pulled out");
        assert!(held.contains(&p("c.jpg")), "{held:?}");
        assert_eq!(crate::files::file_io::take_saves_failed().len(), 1);
        let mut found = super::renames_done_in(&plans);
        assert_eq!(found[0].pairs(), moves);
        found.remove(0).remove_now();
    }

    /// With the marks the window began from: of a plain rename, and of a swap left in its second
    /// half, through its hidden names. Risk: a kill right after "Leave the names as they are" loses
    /// the photos' marks (#357).
    #[test]
    fn names_left_as_they_are_are_followed_again_after_a_kill() {
        let dir = crate::support::test_support::temp_dir();
        let plans = dir.join("plans");
        let p = |n: &str| dir.join(n);
        let hidden = |k: usize| p(&format!("{}x-{k}", super::HIDDEN_NAME));
        let plain = vec![(p("a.jpg"), p("c.jpg")), (p("b.jpg"), p("d.jpg"))];
        let swap = vec![
            (p("a.jpg"), hidden(0)),
            (p("b.jpg"), hidden(1)),
            (hidden(0), p("b.jpg")),
            (hidden(1), p("a.jpg")),
        ];
        // Each plan, how many steps it did, where its photos are, and what follows them, the
        // entries of a swap through its hidden names.
        let hidden_1 = format!("{}x-1", super::HIDDEN_NAME);
        let cases = [
            (
                &plain,
                1,
                ["c.jpg", "b.jpg"],
                vec![(p("a.jpg"), p("c.jpg"))],
                None,
            ),
            (
                &swap,
                3,
                ["b.jpg", &hidden_1],
                vec![(p("a.jpg"), p("b.jpg")), (p("b.jpg"), hidden(1))],
                Some((swap[..2].to_vec(), swap[2..3].to_vec())),
            ),
            // A repair that stopped half way put a back, so neither its marks nor its entry follow
            // it to b, where nothing is.
            (
                &swap,
                3,
                ["a.jpg", &hidden_1],
                vec![(p("b.jpg"), hidden(1))],
                Some((swap[1..2].to_vec(), Vec::new())),
            ),
        ];
        for (moves, done, photos, pairs, halves) in cases {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            for (n, text) in photos.iter().zip(["a", "b"]) {
                std::fs::write(p(n), text).unwrap();
            }
            let mut plan = super::start_journal(&plans, moves).unwrap();
            (0..done).for_each(|_| plan.count_step_done());
            let path = plan.path().clone();
            plan.keep_on_disk();
            let marks_now = super::MarksAtOldNames::from([(p("a.jpg"), (1, 3))]);
            let cut_short = super::CutShort::in_a_test(&path, moves, Some(done));
            let (followed, kept) = super::leave_names(&cut_short, &marks_now).unwrap();
            assert_eq!(followed, pairs);
            let kept = kept.unwrap();
            assert_eq!(kept.halves(), halves);
            // Killed before the window followed them: the plan stays.
            drop(kept);
            assert!(super::cut_short_plans(&plans).is_empty());
            let mut found = super::renames_done_in(&plans);
            assert_eq!(found.len(), 1);
            let again = found.remove(0);
            assert_eq!(again.pairs(), pairs);
            assert_eq!(again.halves(), halves);
            #[cfg(feature = "marks")]
            assert_eq!(again.marks_when_begun().at_old_names, marks_now);
            again.remove_now();
            assert!(!path.exists());
            assert_eq!(std::fs::read_to_string(p(photos[0])).unwrap(), "a");
        }
    }

    /// Those of a new name that held no mark before the job. One that held a mark is left out, as
    /// its mark then would be taken for one set while the job ran (docs/adr/0006). Risk: a kill
    /// right after "Put the old names back" loses a photo's mark (#356).
    #[cfg(feature = "marks")]
    #[test]
    fn marks_put_back_are_followed_again_after_a_kill() {
        let dir = crate::support::test_support::temp_dir();
        let plans = dir.join("plans");
        let p = |n: &str| dir.join(n);
        let moves = vec![(p("a.jpg"), p("c.jpg"))];
        let back = vec![(p("c.jpg"), p("a.jpg"))];
        for (then, again) in [((0, 0), back.clone()), ((1, 0), Vec::new())] {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(p("c.jpg"), "a").unwrap();
            let marks = super::MarksWhenBegun {
                at_old_names: super::MarksAtOldNames::from([(p("a.jpg"), (0, 2))]),
                at_new_names: super::MarksAtNewNames::from([(p("c.jpg"), then)]),
            };
            let mut plan = super::start_journal_marked(&plans, &moves, &marks).unwrap();
            plan.count_step_done();
            let path = plan.path().clone();
            plan.keep_on_disk();
            let cut_short = super::CutShort::in_a_test(&path, &moves, Some(1));
            let repaired = super::repair_cut_short(&cut_short, true, &marks.at_old_names).unwrap();
            assert_eq!((repaired.renamed, repaired.left), (1, 0));
            let kept = repaired.finished.unwrap();
            assert_eq!(kept.marks_put_back(), back);
            assert!(kept.pairs().is_empty());
            // Killed before the window followed them: the plan stays.
            drop(kept);
            assert!(super::cut_short_plans(&plans).is_empty());
            let mut found = super::renames_done_in(&plans);
            assert_eq!(found.len(), 1);
            let again_found = found.remove(0);
            assert_eq!(again_found.marks_put_back(), again, "{then:?}");
            assert!(again_found.pairs().is_empty());
            assert!(again_found.marks_when_begun().at_old_names.is_empty());
            again_found.remove_now();
            assert!(!path.exists());
            assert_eq!(std::fs::read_to_string(p("a.jpg")).unwrap(), "a");
        }
    }

    /// The sidecar was written at the photo's new name by another window. The plan stays for the
    /// next start. Risk: a start parts a photo from the keywords another window wrote while it was
    /// renamed.
    #[test]
    fn a_start_keeps_a_photo_whose_sidecar_cannot_go_back() {
        let dir = crate::support::test_support::temp_dir();
        let p = |n: &str| dir.join(n);
        let text = |n: &str| std::fs::read_to_string(p(n)).ok();
        std::fs::write(p("c.jpg"), "a").unwrap();
        std::fs::write(p("c.jpg.xmp"), "keywords").unwrap();
        // Another file at the sidecar's old name, where it cannot go.
        std::fs::write(p("a.jpg.xmp"), "another's").unwrap();
        let renamed = [(p("a.jpg"), p("c.jpg"))];
        let mut plan = super::start_journal(&dir.join("plans"), &renamed).unwrap();
        plan.count_step_done();
        let path = plan.path().clone();
        plan.keep_on_disk();
        assert_eq!(
            super::repaired(&path, &renamed, Some(1), true),
            Some((0, 1))
        );
        assert_eq!(text("c.jpg").as_deref(), Some("a"));
        assert_eq!(text("c.jpg.xmp").as_deref(), Some("keywords"));
        assert_eq!(text("a.jpg.xmp").as_deref(), Some("another's"));
        assert_eq!(text("a.jpg"), None);
        assert!(path.exists());
    }

    /// Another window wrote it while Rename Many ran, or a window's undo cut short left it at the
    /// photo's old name or at a swap's hidden name, and the start finishes the renames, puts them
    /// back or leaves the names as they are. Risk: after a kill, the start leaves a photo's sidecar
    /// to the next file of its name (#310).
    #[test]
    fn a_sidecar_written_at_a_new_name_follows_its_photo_at_the_start() {
        let dir = crate::support::test_support::temp_dir();
        let plans = dir.join("plans");
        let p = |n: &str| dir.join(n);
        let text = |n: &str| std::fs::read_to_string(p(n)).ok();
        // Cut short with `done` steps counted.
        let cut_short = |moves: &[(std::path::PathBuf, std::path::PathBuf)], done: usize| {
            let mut plan = super::start_journal(&plans, moves).unwrap();
            (0..done).for_each(|_| plan.count_step_done());
            let path = plan.path().clone();
            plan.keep_on_disk();
            path
        };
        let renamed = [(p("a.jpg"), p("c.jpg"))];
        for (undo, sidecar_at, photo_at, sidecar_to) in [
            // Killed during the renames, and put back.
            (true, "c.jpg.xmp", "c.jpg", "a.jpg.xmp"),
            // A window's undo moved the sidecar back and was killed before the photo, and the start
            // finishes the renames.
            (false, "a.jpg.xmp", "c.jpg", "c.jpg.xmp"),
        ] {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(p(photo_at), "a").unwrap();
            std::fs::write(p(sidecar_at), "keywords").unwrap();
            let plan = cut_short(&renamed, 1);
            assert_eq!(
                super::repaired(&plan, &renamed, Some(1), undo).map(|(_, left)| left),
                Some(0)
            );
            assert_eq!(
                text(sidecar_to).as_deref(),
                Some("keywords"),
                "{sidecar_to}"
            );
            assert_eq!(text(sidecar_at), None, "{sidecar_at}");
        }
        // The same undo cut short, and the user leaves the names as they are: the sidecar goes to
        // the name the photo is left at, before the plan goes.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(p("c.jpg"), "a").unwrap();
        std::fs::write(p("a.jpg.xmp"), "keywords").unwrap();
        let plan = cut_short(&renamed, 1);
        assert!(
            super::left_as_they_are(&super::CutShort::in_a_test(&plan, &renamed, Some(1))).is_ok()
        );
        assert!(!plan.exists());
        assert_eq!(text("c.jpg.xmp").as_deref(), Some("keywords"));
        assert_eq!(text("a.jpg.xmp"), None);
        // A swap whose undo in the window was cut short with the sidecar of a.jpg's photo, which
        // was at b.jpg, under the hidden name between. Both photos are back.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let hidden = |k: usize| format!("{}x-{k}", super::HIDDEN_NAME);
        let swap = [
            (p("a.jpg"), p(&hidden(0))),
            (p("b.jpg"), p(&hidden(1))),
            (p(&hidden(0)), p("b.jpg")),
            (p(&hidden(1)), p("a.jpg")),
        ];
        std::fs::write(p("a.jpg"), "a").unwrap();
        std::fs::write(p("b.jpg"), "b").unwrap();
        std::fs::write(p(&format!("{}.xmp", hidden(0))), "a's").unwrap();
        let plan = cut_short(&swap, 0);
        assert_eq!(
            super::repaired(&plan, &swap, Some(0), true).map(|(_, left)| left),
            Some(0)
        );
        assert_eq!(text("a.jpg.xmp").as_deref(), Some("a's"));
        assert_eq!(text("b.jpg.xmp"), None);
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            4,
            "a, b, a's sidecar and plans/"
        );
    }

    /// Two steps of a swap are done and then undone, last first. One of them put back by hand
    /// already is left out, and not counted as stuck.
    #[test]
    fn undoes_the_steps_done() {
        let dir = crate::support::test_support::temp_dir();
        let p = |n: &str| dir.join(n);
        std::fs::write(p("a"), "a").unwrap();
        std::fs::write(p("b"), "b").unwrap();
        let moves = vec![(p("a"), p(".t0")), (p("b"), p(".t1")), (p(".t0"), p("b"))];
        assert_eq!(super::finish(&moves, 0), (3, 0));
        assert!(!p("a").exists() && p(".t1").exists());
        assert_eq!(std::fs::read_to_string(p("b")).unwrap(), "a");
        assert_eq!(super::undo(&moves, 3), (3, 0));
        assert_eq!(std::fs::read_to_string(p("a")).unwrap(), "a");
        assert_eq!(std::fs::read_to_string(p("b")).unwrap(), "b");
        // Two are done, and one of them is put back by hand, so only the other is undone.
        std::fs::rename(p("a"), p(".t0")).unwrap();
        std::fs::rename(p("b"), p(".t1")).unwrap();
        std::fs::rename(p(".t1"), p("b")).unwrap();
        assert_eq!(super::undo(&moves, 2), (1, 0));
        assert!(p("a").exists() && p("b").exists() && !p(".t0").exists());
    }

    /// Also between the link and the unlink of one step, for a swap, a cycle of three, a shift and
    /// plain new names. No hidden name is left, and a second repair does nothing.
    #[test]
    fn repairs_every_cut() {
        let dir = crate::support::test_support::temp_dir();
        let plans = dir.join("plans");
        let p = |n: &str| dir.join(n);
        let cases: [(&[&str], &[&str]); 4] = [
            (&["a", "b"], &["b", "a"]),
            (&["a", "b", "c"], &["b", "c", "a"]),
            (&["a", "b"], &["b", "c"]),
            (&["a", "b"], &["x", "y"]),
        ];
        for (from, to) in cases {
            // As rename_many makes it, through hidden names when a new name is an old one.
            let mut moves: super::Moves = Vec::new();
            if to.iter().any(|t| from.contains(t)) {
                let tmp = |k: usize| p(&format!(".tmp-{k}"));
                moves.extend(from.iter().enumerate().map(|(k, f)| (p(f), tmp(k))));
                moves.extend(to.iter().enumerate().map(|(k, t)| (tmp(k), p(t))));
            } else {
                moves.extend(from.iter().zip(to).map(|(f, t)| (p(f), p(t))));
            }
            for cut in 0..=moves.len() {
                for half in [false, true] {
                    if half && cut == moves.len() {
                        continue;
                    }
                    for undo in [false, true] {
                        let _ = std::fs::remove_dir_all(&dir);
                        std::fs::create_dir_all(&dir).unwrap();
                        for (k, f) in from.iter().enumerate() {
                            write_with_time(&p(f), f, k);
                        }
                        let mut plan = super::start_journal(&plans, &moves).unwrap();
                        for (a, b) in &moves[..cut] {
                            std::fs::rename(a, b).unwrap();
                            plan.count_step_done();
                        }
                        if half {
                            std::fs::hard_link(&moves[cut].0, &moves[cut].1).unwrap();
                        }
                        // As after a crash, the plan is on disk and no longer locked.
                        let bytes = std::fs::read(plan.path()).unwrap();
                        drop(plan);
                        std::fs::write(plans.join("crashed"), bytes).unwrap();
                        let [(path, read, done)] = &super::cut_short_parts(&plans)[..] else {
                            panic!("one plan");
                        };
                        assert_eq!((read, *done), (&moves, Some(cut)));
                        let (_, left) = super::repaired(path, read, *done, undo).unwrap();
                        let case = format!("{from:?} -> {to:?}, cut {cut}, half {half}");
                        assert_eq!(left, 0, "{case}");
                        assert!(!path.exists(), "{case}");
                        let names = if undo { from } else { to };
                        for (f, n) in from.iter().zip(names) {
                            assert_eq!(std::fs::read_to_string(p(n)).unwrap(), *f, "{case}");
                        }
                        let mut there: Vec<String> = (std::fs::read_dir(&dir).unwrap())
                            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                            .filter(|n| n != "plans")
                            .collect();
                        there.sort();
                        let mut want: Vec<String> = names.iter().map(|n| n.to_string()).collect();
                        want.sort();
                        assert_eq!(there, want, "{case}");
                        assert_eq!(super::repaired(path, read, *done, undo), None, "{case}");
                    }
                }
            }
            for cut in 0..moves.len() {
                for counted in cut + 1..=moves.len() {
                    for undo in [false, true] {
                        let case = format!("{from:?} -> {to:?}, cut {cut}, counted {counted}");
                        let cuts = (cut, counted);
                        repair_counted_ahead(&dir, &moves, (from, to), cuts, undo, &case);
                    }
                }
            }
        }
    }

    /// With a time of its own, `k` seconds after a fixed one. Files written a moment apart often
    /// get the same time, and the repair's check of each file by its size and time then passes also
    /// on the wrong file.
    fn write_with_time(path: &std::path::Path, text: &str, k: usize) {
        std::fs::write(path, text).unwrap();
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000 + k as u64);
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    }

    /// Cuts `moves` short after `cut` steps on disk, with `counted` of them counted in the plan, as
    /// when the count reached its disk and the photos' folder did not. Then it puts them right, and
    /// checks that no photo is left under a hidden name or lost.
    fn repair_counted_ahead(
        dir: &std::path::Path,
        moves: &super::Moves,
        (from, to): (&[&str], &[&str]),
        (cut, counted): (usize, usize),
        undo: bool,
        case: &str,
    ) {
        let plans = dir.join("plans");
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir).unwrap();
        for (k, f) in from.iter().enumerate() {
            write_with_time(&dir.join(f), f, k);
        }
        let mut plan = super::start_journal(&plans, moves).unwrap();
        for (a, b) in &moves[..cut] {
            std::fs::rename(a, b).unwrap();
        }
        for _ in 0..counted {
            plan.count_step_done();
        }
        let bytes = std::fs::read(plan.path()).unwrap();
        drop(plan);
        std::fs::write(plans.join("crashed"), bytes).unwrap();
        let [(path, read, done)] = &super::cut_short_parts(&plans)[..] else {
            panic!("one plan");
        };
        // A swap not begun has the names of one done. Its count is below half then, because the
        // middle of a swap is on disk, names first, before its count (`rename_files_planned_in`). A
        // count of half or more with no step on disk cannot happen, and which of the two it was
        // cannot be told. The repair then takes the swap as done, and an undo is refused when a
        // photo's check by its size and time finds the other photo's name holding it, which leaves
        // every name as it is.
        let cannot_be_told =
            cut == 0 && counted >= moves.len() / 2 && to.iter().all(|t| from.contains(t));
        let (_, left) = super::repaired(path, read, *done, undo).unwrap();
        if !cannot_be_told {
            assert_eq!(left, 0, "{case}");
            assert!(!path.exists(), "{case}");
        }
        // Each photo is under a name it is meant to have, and none under a hidden one.
        let mut there: Vec<(String, String)> = (std::fs::read_dir(dir).unwrap())
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n != "plans")
            .map(|n| (std::fs::read_to_string(dir.join(&n)).unwrap(), n))
            .collect();
        there.sort();
        assert!(
            there.iter().all(|(_, n)| !n.starts_with('.')),
            "{case}: {there:?}"
        );
        let photos: Vec<&str> = there.iter().map(|(photo, _)| photo.as_str()).collect();
        assert_eq!(photos, from, "{case}");
        if cannot_be_told {
            return;
        }
        let names = if undo { from } else { to };
        for (f, n) in from.iter().zip(names) {
            assert_eq!(std::fs::read_to_string(dir.join(n)).unwrap(), *f, "{case}");
        }
    }

    /// The next start would offer it again and could undo the finished rename.
    #[test]
    fn a_plan_not_removed_is_told() {
        let dir = crate::support::test_support::temp_dir();
        // A plan below a file, which no file system removes.
        std::fs::write(dir.join("file"), "").unwrap();
        let _ = crate::files::file_io::take_saves_failed();
        let sure = crate::files::job_log::Sure::of(&Ok::<(), ()>(())).unwrap();
        let plan = super::JobLogPath::in_a_test(&dir.join("file").join("plan"));
        super::remove_plan(&plan, &[], sure);
        let failed = crate::files::file_io::take_saves_failed();
        assert!(
            failed.iter().any(|e| e.contains("Could not remove")),
            "{failed:?}"
        );
    }

    /// Of a Delete for good of the photo `a` that kept the photo, as a share that lost an answer
    /// leaves it: the photo's sidecar is at the name `hidden`, put there by `hide`, and the log
    /// stays for a later start.
    fn leave_a_kept_log(
        logs: &std::path::Path,
        a: &std::path::Path,
        hidden: &std::path::Path,
        hide: impl FnOnce(&std::path::Path, &std::path::Path),
    ) {
        let side = crate::metadata::xmp::sidecar(a);
        let mut log = super::delete_log_in(logs);
        log.note_aside(a, &[(side.clone(), hidden.to_path_buf())]);
        hide(&side, hidden);
        log.keep_for_a_later_start(a);
        log.remove_unless_kept();
        crate::files::file_io::wait_for_queued_writes();
        crate::files::file_io::wait_for_queued_writes();
    }

    fn logs_in(logs: &std::path::Path) -> usize {
        let Ok(entries) = std::fs::read_dir(logs) else {
            return 0;
        };
        entries.flatten().filter(|e| e.path().is_file()).count()
    }

    fn start_counting(logs: &std::path::Path) -> usize {
        let count = logs_in(logs);
        super::start_on(logs);
        count
    }

    /// The log in `logs` of a Delete for good of `photos` that Glimt was killed during, after each
    /// photo's sidecar was put aside under a hidden name, and before it was deleted. The photos in
    /// `went` have their `done`; the others have none, as photos that stayed. The photos are not
    /// removed here. Returns the hidden names, each holding "hidden".
    fn leave_hidden_sidecars(
        logs: &std::path::Path,
        photos: &[std::path::PathBuf],
        went: &[std::path::PathBuf],
    ) -> Vec<std::path::PathBuf> {
        let mut log = super::delete_log_in(logs);
        let mut hidden_names = Vec::new();
        for photo in photos {
            let side = crate::metadata::xmp::sidecar(photo);
            let hidden = crate::files::file_io::tmp_path(&side);
            // A sidecar that an earlier start gave back would take the name.
            let _ = std::fs::remove_file(&side);
            std::fs::write(&hidden, "hidden").unwrap();
            log.note_aside(photo, &[(side, hidden.clone())]);
            if went.contains(photo) {
                log.note_done(std::slice::from_ref(photo));
            }
            hidden_names.push(hidden);
        }
        drop(log);
        hidden_names
    }

    /// Its name is told once, as the log goes. Risk: the start takes the photo for one deleted, and
    /// deletes its hidden sidecar with its keywords for good.
    #[test]
    fn a_kept_log_keeps_the_hidden_sidecar_of_a_photo_moved_away_since() {
        let dir = crate::support::test_support::contract_folder();
        let logs = dir.join("logs");
        let a = dir.join("a.png");
        let hidden = crate::files::file_io::tmp_path(&crate::metadata::xmp::sidecar(&a));
        leave_a_kept_log(&logs, &a, &hidden, |side, hidden| {
            std::fs::rename(side, hidden).unwrap();
        });
        std::fs::rename(&a, dir.join("moved.png")).unwrap();
        let _ = crate::files::file_io::take_saves_failed();
        assert_eq!(start_counting(&logs), 1);
        assert_eq!(std::fs::read_to_string(&hidden).unwrap(), "a");
        let told = crate::files::file_io::take_saves_failed().join("\n");
        assert!(told.contains(&hidden.display().to_string()), "{told}");
        assert_eq!(start_counting(&logs), 0, "the kept log stayed");
        assert!(crate::files::file_io::take_saves_failed().is_empty());
    }

    /// As a share that linked it and lost the answer of the unlink leaves it. The log goes. Risk:
    /// every start fails to give the sidecar back over its own name, tells it, and keeps the log.
    #[test]
    fn a_kept_log_of_a_sidecar_under_both_names_takes_the_hidden_name_away() {
        let dir = crate::support::test_support::contract_folder();
        let logs = dir.join("logs");
        let a = dir.join("a.png");
        let side = crate::metadata::xmp::sidecar(&a);
        let hidden = crate::files::file_io::tmp_path(&side);
        leave_a_kept_log(&logs, &a, &hidden, |side, hidden| {
            std::fs::hard_link(side, hidden).unwrap();
        });
        let _ = crate::files::file_io::take_saves_failed();
        assert_eq!(start_counting(&logs), 1);
        let told = crate::files::file_io::take_saves_failed();
        assert!(told.is_empty(), "{told:?}");
        assert!(!hidden.exists());
        assert_eq!(std::fs::read_to_string(&side).unwrap(), "a");
        assert_eq!(start_counting(&logs), 0, "the kept log stayed");
    }

    /// Another sidecar was written at its name since. Both names are told, and the log goes. Risk:
    /// every start tells the same failure again.
    #[test]
    fn a_kept_log_of_a_sidecar_whose_name_is_taken_tells_it_once() {
        let dir = crate::support::test_support::contract_folder();
        let logs = dir.join("logs");
        let a = dir.join("a.png");
        let side = crate::metadata::xmp::sidecar(&a);
        let hidden = crate::files::file_io::tmp_path(&side);
        leave_a_kept_log(&logs, &a, &hidden, |side, hidden| {
            std::fs::rename(side, hidden).unwrap();
        });
        std::fs::write(&side, "another").unwrap();
        let _ = crate::files::file_io::take_saves_failed();
        assert_eq!(start_counting(&logs), 1);
        let told = crate::files::file_io::take_saves_failed().join("\n");
        assert!(told.contains(&hidden.display().to_string()), "{told}");
        assert!(told.contains(&side.display().to_string()), "{told}");
        assert_eq!(start_counting(&logs), 0, "the kept log stayed");
        let told = crate::files::file_io::take_saves_failed();
        assert!(told.is_empty(), "told again: {told:?}");
        assert_eq!(std::fs::read_to_string(&hidden).unwrap(), "a");
        assert_eq!(std::fs::read_to_string(&side).unwrap(), "another");
    }

    /// Of a Delete for good of the photo `a` that Glimt was killed during, after it put the photo's
    /// sidecar aside at the name `hidden` and before it deleted the photo.
    fn leave_a_killed_log(logs: &std::path::Path, a: &std::path::Path, hidden: &std::path::Path) {
        let side = crate::metadata::xmp::sidecar(a);
        let mut log = super::delete_log_in(logs);
        log.note_aside(a, &[(side.clone(), hidden.to_path_buf())]);
        std::fs::rename(&side, hidden).unwrap();
        drop(log);
    }

    /// As two cards of one camera are. The log is kept, and a start with the card back deletes the
    /// hidden sidecar of the photo that went. Risk: the files not on the other card count as
    /// deleted (#179), and a file of the other card at a noted hidden name goes.
    #[test]
    fn a_killed_delete_leaves_another_card_at_its_path_alone() {
        let dir = crate::support::test_support::contract_folder();
        crate::files::new_names::test_mount(&dir, Some("ext4"));
        let logs = dir.join("logs");
        let (card, card_a) = (dir.join("card"), dir.join("card-a"));
        std::fs::create_dir(&card).unwrap();
        let a = card.join("a.png");
        let hidden =
            leave_hidden_sidecars(&logs, std::slice::from_ref(&a), std::slice::from_ref(&a));
        // Card A comes out, and card B, with a file at a.png's hidden name, is mounted at the same
        // path.
        std::fs::rename(&card, &card_a).unwrap();
        std::fs::create_dir(&card).unwrap();
        std::fs::write(&hidden[0], "card B's").unwrap();
        assert_eq!(start_counting(&logs), 1);
        assert_eq!(std::fs::read_to_string(&hidden[0]).unwrap(), "card B's");
        assert_eq!(logs_in(&logs), 1, "the log did not stay for card A");
        // Card A is back.
        std::fs::remove_dir_all(&card).unwrap();
        std::fs::rename(&card_a, &card).unwrap();
        assert_eq!(start_counting(&logs), 1);
        assert!(!hidden[0].exists(), "the hidden sidecar of a.png stayed");
        assert_eq!(logs_in(&logs), 0);
        crate::files::new_names::test_mount(&dir, None);
    }

    /// As a JPEG turned in another program. The sidecar stays under its hidden name, told once.
    /// Risk: the log goes without a word, and the sidecar stays hidden.
    #[test]
    fn a_killed_delete_for_good_tells_the_hidden_sidecar_of_a_photo_changed_since() {
        let dir = crate::support::test_support::contract_folder();
        let logs = dir.join("logs");
        let a = dir.join("a.png");
        let hidden = crate::files::file_io::tmp_path(&crate::metadata::xmp::sidecar(&a));
        leave_a_killed_log(&logs, &a, &hidden);
        std::fs::write(&a, "turned, of another size").unwrap();
        let _ = crate::files::file_io::take_saves_failed();
        assert_eq!(start_counting(&logs), 1);
        assert_eq!(std::fs::read_to_string(&hidden).unwrap(), "a");
        let told = crate::files::file_io::take_saves_failed().join("\n");
        assert!(told.contains(&hidden.display().to_string()), "{told}");
        assert_eq!(start_counting(&logs), 0);
    }

    /// As on a share that stopped answering for a moment. A later start gives the sidecar back.
    /// Risk: the log goes, and the sidecar stays hidden for good without a word.
    #[test]
    fn a_hidden_sidecar_that_cannot_be_looked_at_keeps_its_log() {
        let dir = crate::support::test_support::contract_folder();
        let logs = dir.join("logs");
        let a = dir.join("a.png");
        let side = crate::metadata::xmp::sidecar(&a);
        let hidden = crate::files::file_io::tmp_path(&side);
        leave_a_killed_log(&logs, &a, &hidden);
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.fails(&hidden, libc::EIO);
        let found = start_counting(&logs);
        drop(share);
        assert_eq!(found, 1);
        assert_eq!(start_counting(&logs), 1, "the log went");
        assert_eq!(std::fs::read_to_string(&side).unwrap(), "a");
    }

    /// By a disk mounted read-only, say. The log goes. Risk: every start tells the same failure
    /// again until the user gives the sidecar back by hand.
    #[test]
    fn a_hidden_sidecar_refused_for_good_is_told_once() {
        let dir = crate::support::test_support::contract_folder();
        let logs = dir.join("logs");
        let a = dir.join("a.png");
        let hidden = crate::files::file_io::tmp_path(&crate::metadata::xmp::sidecar(&a));
        leave_a_kept_log(&logs, &a, &hidden, |side, hidden| {
            std::fs::rename(side, hidden).unwrap();
        });
        // The link at the sidecar's name is made, and the unlink of the hidden one refused.
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.cannot_rename_in_one_step();
        share.unlink_fails(&hidden, libc::EACCES);
        let _ = crate::files::file_io::take_saves_failed();
        let found = start_counting(&logs);
        drop(share);
        assert_eq!(found, 1);
        let told = crate::files::file_io::take_saves_failed().join("\n");
        assert!(told.contains(&hidden.display().to_string()), "{told}");
        assert_eq!(std::fs::read_to_string(&hidden).unwrap(), "a");
        assert_eq!(start_counting(&logs), 0, "the log stayed to tell it again");
    }

    /// Its rename out of the trash may have been done: its own name holds a file with the
    /// fingerprint it had in the trash, and the trash's name is gone. Risk: every Undo again fails
    /// on the name the file has taken, and its marks stay only in the Undo's memory.
    #[test]
    fn an_undo_again_takes_a_file_out_without_answer_as_back() {
        let dir = crate::support::test_support::temp_dir();
        let (trash, x) = (dir.join("trash"), dir.join("x"));
        for d in [trash.join("files"), trash.join("info"), x.clone()] {
            std::fs::create_dir_all(d).unwrap();
        }
        let now = std::time::SystemTime::now();
        let secs = now.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let date = crate::support::format::local_time(secs).replacen(' ', "T", 1);
        let (in_trash, a) = (trash.join("files/a.jpg"), x.join("a.jpg"));
        let info = trash.join("info/a.jpg.trashinfo");
        std::fs::write(&in_trash, "a").unwrap();
        let text = format!("[Trash Info]\nPath={}\nDeletionDate={date}\n", a.display());
        std::fs::write(&info, text).unwrap();
        let fingerprint = crate::files::file_io::fingerprint(&in_trash).unwrap();
        // The first Undo's rename was done, and its answer lost.
        std::fs::rename(&in_trash, &a).unwrap();
        let trash_move = crate::files::trash::TrashMove {
            out_without_answer: [(a.clone(), fingerprint)].into(),
            files: vec![a.clone()],
            sidecars: Vec::new(),
            sidecars_left: Vec::new(),
            since: now - std::time::Duration::from_secs(1),
            marks: Default::default(),
            collection: None,
        };
        let dirs = |_: &std::path::Path| vec![(trash.clone(), "/".into(), None)];
        let crate::files::trash::Restored { back, error, .. } =
            crate::files::trash::restore(&trash_move, dirs);
        assert_eq!((back, error), (vec![a], None));
        assert!(crate::files::file_io::is_surely_gone(&info));
    }

    /// Glimt 0.123 and older wrote it for a rename in one step, so there is nothing left to do, and
    /// the folder stays where the kill left it. Risk: such a log is kept for good, and told at
    /// every start.
    #[test]
    fn a_folder_log_without_via_goes_at_the_start() {
        use super::Record;
        let dir = crate::support::test_support::contract_folder();
        let (old, new, jobs) = (dir.join("old"), dir.join("new"), dir.join("jobs"));
        std::fs::create_dir_all(&old).unwrap();
        for is_renamed in [false, true] {
            let tree = Record::Tree {
                from: old.clone(),
                to: Some(new.clone()),
            };
            let folders: Vec<Record> = (super::folder_record(&old).into_iter())
                .chain(super::folder_record(&dir))
                .chain([tree])
                .collect();
            drop(super::JobLog::start_new(&jobs, "rename-folder", &folders).unwrap());
            if is_renamed {
                std::fs::rename(&old, &new).unwrap();
            }
            super::start_on(&jobs);
            assert_eq!(std::fs::read_dir(&jobs).unwrap().count(), 0, "{is_renamed}");
            assert!(if is_renamed { &new } else { &old }.is_dir());
        }
    }

    /// A Rename Folder to another case of its name, killed between its two renames, leaves its
    /// folder at the hidden name of its `via` record, on a share whose mount point is an empty
    /// folder on another device at the start. Risk: the hidden name, not seen there, is taken for
    /// free, the log goes, and the folder stays under the hidden name for good, where its photos
    /// are seen as lost.
    #[test]
    fn a_killed_job_waits_while_its_folder_is_an_empty_mount_point() {
        let dir = crate::support::test_support::contract_folder();
        let (nas, jobs, away) = (dir.join("nas"), dir.join("jobs"), dir.join("away"));
        let (album, renamed) = (nas.join("album"), nas.join("Album"));
        let hidden = nas.join(format!("{}t-folder", super::HIDDEN_NAME));
        std::fs::create_dir_all(&album).unwrap();
        std::fs::create_dir(&away).unwrap();
        std::fs::write(album.join("a.jpg"), "a").unwrap();
        drop(super::start_folder_log(&jobs, &album, &renamed, &hidden).unwrap());
        std::fs::rename(&album, &hidden).unwrap();
        // The share is not mounted: nas is an empty folder on another device, and the folder at the
        // hidden name is on the share.
        std::fs::rename(&hidden, away.join("share")).unwrap();
        super::ON_ANOTHER_DEVICE.with_borrow_mut(|folders| folders.push(nas.clone()));
        let _ = crate::files::file_io::take_saves_failed();
        let kept = super::start_on(&jobs);
        super::ON_ANOTHER_DEVICE.with_borrow_mut(Vec::clear);
        assert_eq!(
            std::fs::read_dir(&jobs).unwrap().count(),
            1,
            "the hidden name was taken for free"
        );
        // Its names are not held for the rest of the session.
        assert!(kept.is_empty(), "{kept:?}");
        assert_eq!(crate::files::file_io::take_saves_failed().len(), 1);
        // The share is back.
        std::fs::rename(away.join("share"), &hidden).unwrap();
        super::start_on(&jobs);
        assert_eq!(std::fs::read_dir(&jobs).unwrap().count(), 0);
        assert_eq!(std::fs::read(renamed.join("a.jpg")).unwrap(), b"a");
        assert!(crate::files::file_io::is_surely_gone(&hidden));
    }

    /// Its stick is not mounted when the user asks to put it right. Risk: each name there is not
    /// found, counts as nothing of the plan's to rename, and the plan goes, so that the files under
    /// hidden names on the stick have no plan to put them right.
    #[test]
    fn a_rename_cut_short_on_an_empty_mount_point_keeps_its_plan() {
        let dir = crate::support::test_support::contract_folder();
        let (stick, jobs, away) = (dir.join("stick"), dir.join("jobs"), dir.join("away"));
        let (a, b) = (stick.join("a.jpg"), stick.join("b.jpg"));
        std::fs::create_dir_all(&stick).unwrap();
        std::fs::create_dir(&away).unwrap();
        std::fs::write(&a, "a").unwrap();
        let moves = vec![(a.clone(), b.clone())];
        let journal = super::start_journal(&jobs, &moves).unwrap();
        let plan = journal.path().clone();
        std::fs::rename(&a, &b).unwrap();
        journal.keep_on_disk();
        // The stick is not mounted: its mount point is an empty folder on another device.
        std::fs::rename(&b, away.join("b.jpg")).unwrap();
        super::ON_ANOTHER_DEVICE.with_borrow_mut(|folders| folders.push(stick.clone()));
        let found = super::cut_short_parts(&jobs);
        let repaired = super::repaired(&plan, &found[0].1, found[0].2, false);
        super::ON_ANOTHER_DEVICE.with_borrow_mut(Vec::clear);
        assert_eq!(repaired, Some((0, 1)));
        assert!(
            plan.exists(),
            "the plan went while its names could not be told"
        );
    }

    /// No reader read it surely, so it has no proof that it may go (`Sure`).
    #[test]
    fn a_found_log_not_read_surely_stays() {
        let dir = crate::support::test_support::contract_folder();
        let log = super::JobLog::start_new(&dir.join("jobs"), "delete", &[]).unwrap();
        let (path, file) = log.into_path_and_file();
        assert!(!super::JobLog::found(path.clone(), file).remove_log());
        assert!(path.exists(), "a log not read surely was removed");
    }

    /// A folder of its own for a test about a FAT card, the `card` in it as a card mounted there,
    /// and the folder of the logs.
    fn fat_card() -> (
        crate::support::test_support::TempDir,
        std::path::PathBuf,
        std::path::PathBuf,
    ) {
        let dir = crate::support::test_support::temp_dir();
        let (card, logs) = (dir.join("card"), dir.join("logs"));
        std::fs::create_dir_all(&card).unwrap();
        crate::files::new_names::test_mount(&card, Some("vfat"));
        (dir, card, logs)
    }

    fn card_volume(card: &std::path::Path, volume: Option<&str>) {
        super::TEST_VOLUMES.with_borrow_mut(|volumes| {
            volumes.clear();
            volumes.extend(volume.map(|v| (card.to_path_buf(), v.into())));
        })
    }

    fn card_medium(card: &std::path::Path, medium: Option<&str>) {
        super::TEST_MEDIA.with_borrow_mut(|media| {
            media.clear();
            media.extend(medium.map(|m| (card.to_path_buf(), m.into())));
        })
    }

    /// For a delete's log: the hidden sidecar of `a`, the photo that went with its `done`, is
    /// deleted with no sidecar at its name, and the one of `b`, a photo still on the card, is back
    /// at its name. `hidden` holds both hidden names.
    fn assert_put_right_on_the_card(
        a: &std::path::Path,
        b: &std::path::Path,
        hidden: &[std::path::PathBuf],
    ) {
        assert!(
            hidden.iter().all(|h| !h.exists()),
            "a hidden sidecar stayed"
        );
        assert!(
            !crate::metadata::xmp::sidecar(a).exists(),
            "a's sidecar came back"
        );
        let side = std::fs::read_to_string(crate::metadata::xmp::sidecar(b));
        assert_eq!(side.ok().as_deref(), Some("hidden"), "b's sidecar went");
    }

    fn remove_fat_card(dir: &std::path::Path, card: &std::path::Path) {
        card_volume(card, None);
        card_medium(card, None);
        crate::files::new_names::test_mount(card, None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Its folder has no lasting inode. The start deletes the hidden sidecar of the photo that went
    /// only while the card the log noted is there, and keeps it and the log while another card is,
    /// or one whose volume cannot be found. Risk: two cards in one reader share a device, so
    /// another card's files are taken for the log's (#266).
    #[test]
    fn a_killed_delete_on_a_fat_card_is_told_from_another_card_by_its_volume() {
        let (dir, card, logs) = fat_card();
        let (a, b) = (card.join("a.png"), card.join("b.png"));
        std::fs::write(&b, "b").unwrap();
        card_volume(&card, Some("1111-AAAA"));
        let hidden =
            leave_hidden_sidecars(&logs, &[a.clone(), b.clone()], std::slice::from_ref(&a));
        for volume in [Some("2222-BBBB"), None] {
            card_volume(&card, volume);
            let found = start_counting(&logs);
            assert!(hidden.iter().all(|h| h.exists()), "a hidden sidecar went");
            assert_eq!(found, 1);
        }
        card_volume(&card, Some("1111-AAAA"));
        let found = start_counting(&logs);
        assert_put_right_on_the_card(&a, &b, &hidden);
        assert_eq!(found, 1);
        assert_eq!(logs_in(&logs), 0);
        remove_fat_card(&dir, &card);
    }

    /// The folder, looked at again after the names, is then an empty mount point on another device.
    /// Risk: the first look at the folder stands for all its names, which then answer NotFound, and
    /// the log is removed.
    #[test]
    fn a_card_pulled_out_while_a_start_looks_at_its_names_keeps_the_log() {
        let (dir, card, logs) = fat_card();
        let (a, b) = (card.join("a.png"), card.join("b.png"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        card_volume(&card, Some("1111-AAAA"));
        let hidden = leave_hidden_sidecars(&logs, &[a.clone(), b.clone()], &[a.clone(), b.clone()]);
        let pulled = card.clone();
        super::BEFORE_THE_NAMES.set(Some(Box::new(move || {
            std::fs::remove_file(pulled.join("a.png")).unwrap();
            std::fs::remove_file(pulled.join("b.png")).unwrap();
            card_volume(&pulled, None);
            super::ON_ANOTHER_DEVICE.with_borrow_mut(|moved| moved.push(pulled));
        })));
        let found = start_counting(&logs);
        super::ON_ANOTHER_DEVICE.with_borrow_mut(Vec::clear);
        assert!(hidden.iter().all(|h| h.exists()), "a hidden sidecar went");
        assert_eq!(found, 1);
        assert_eq!(logs_in(&logs), 1, "the log was removed");
        std::fs::remove_dir_all(&logs).unwrap();
        // A Rename Folder to another case of its name, killed with the folder at its hidden name on
        // the card, and the card pulled out after the first look at its folder: the hidden name,
        // then not there, is not taken for free.
        let (album, hidden) = (card.join("album"), card.join(".glimt-rename-t-folder"));
        std::fs::create_dir(&album).unwrap();
        card_volume(&card, Some("1111-AAAA"));
        drop(super::start_folder_log(&logs, &album, &card.join("Album"), &hidden).unwrap());
        std::fs::rename(&album, &hidden).unwrap();
        let (pulled, away) = (card.clone(), dir.join("pulled"));
        super::BEFORE_THE_NAMES.set(Some(Box::new(move || {
            std::fs::rename(pulled.join(".glimt-rename-t-folder"), away).unwrap();
            card_volume(&pulled, None);
            super::ON_ANOTHER_DEVICE.with_borrow_mut(|moved| moved.push(pulled));
        })));
        let _ = crate::files::file_io::take_saves_failed();
        super::start_on(&logs);
        super::ON_ANOTHER_DEVICE.with_borrow_mut(Vec::clear);
        assert_eq!(
            std::fs::read_dir(&logs).unwrap().count(),
            1,
            "the hidden name was taken for free"
        );
        remove_fat_card(&dir, &card);
    }

    /// Whether it finds the card's volume, finds none or cannot read them. Risk: /dev/disk/by-uuid
    /// is read for each name, about a million times for a log of 500,000 files.
    #[test]
    fn a_start_looks_up_a_folders_volume_once() {
        let (dir, card, logs) = fat_card();
        let files: Vec<_> = (0..200).map(|i| card.join(format!("{i}.png"))).collect();
        card_volume(&card, Some("1111-AAAA"));
        // A medium of this boot not known at the start, so that the log stays where no volume can
        // be read.
        card_medium(&card, Some("b007:1"));
        let hidden = leave_hidden_sidecars(&logs, &files, &files);
        card_medium(&card, None);
        for (volume, unreadable) in [(None, false), (Some("1111-AAAA"), true)] {
            card_volume(&card, volume);
            super::VOLUMES_UNREADABLE.set(unreadable);
            super::VOLUME_LOOKS.set(0);
            let found = start_counting(&logs);
            assert!(hidden.iter().all(|h| h.exists()), "a hidden sidecar went");
            assert_eq!(super::VOLUME_LOOKS.get(), 1, "{volume:?} {unreadable}");
            assert_eq!(found, 1);
        }
        super::VOLUMES_UNREADABLE.set(false);
        card_volume(&card, Some("1111-AAAA"));
        super::VOLUME_LOOKS.set(0);
        let found = start_counting(&logs);
        assert!(
            hidden.iter().all(|h| !h.exists()),
            "a hidden sidecar stayed"
        );
        assert_eq!(super::VOLUME_LOOKS.get(), 1);
        assert_eq!(found, 1);
        remove_fat_card(&dir, &card);
    }

    /// A FAT card or an ext4 stick with the same volume, while another disk under the old device
    /// number still keeps the log. Risk: the log stays until the disk gets its old device number
    /// again, or the file missing from another stick counts as deleted.
    #[test]
    fn a_disk_back_under_another_device_number_finishes_its_log() {
        for file_system in ["vfat", "ext4"] {
            let (dir, card, logs) = fat_card();
            crate::files::new_names::test_mount(&card, Some(file_system));
            let (a, b) = (card.join("a.png"), card.join("b.png"));
            std::fs::write(&b, "b").unwrap();
            card_volume(&card, Some("1111-AAAA"));
            let hidden =
                leave_hidden_sidecars(&logs, &[a.clone(), b.clone()], std::slice::from_ref(&a));
            card_volume(&card, Some("2222-BBBB"));
            let found = start_counting(&logs);
            assert!(hidden.iter().all(|h| h.exists()), "{file_system}");
            assert_eq!(found, 1, "{file_system}");
            card_volume(&card, Some("1111-AAAA"));
            super::ON_ANOTHER_DEVICE.with_borrow_mut(|folders| folders.push(card.clone()));
            let found = start_counting(&logs);
            super::ON_ANOTHER_DEVICE.with_borrow_mut(Vec::clear);
            assert_put_right_on_the_card(&a, &b, &hidden);
            assert_eq!(found, 1, "{file_system}");
            assert_eq!(logs_in(&logs), 0, "{file_system}");
            remove_fat_card(&dir, &card);
        }
    }

    /// Another card is at the same path in the same reader. Risk: the folder, only missing from the
    /// other card, counts as gone with its files (#266).
    #[test]
    fn a_folder_gone_from_a_fat_card_is_told_from_another_card_by_its_volume() {
        let (dir, card, logs) = fat_card();
        let sub = card.join("sub");
        std::fs::create_dir(&sub).unwrap();
        let a = sub.join("a.png");
        card_volume(&card, Some("1111-AAAA"));
        leave_hidden_sidecars(&logs, std::slice::from_ref(&a), std::slice::from_ref(&a));
        std::fs::remove_dir_all(&sub).unwrap();
        card_volume(&card, Some("2222-BBBB"));
        assert_eq!(start_counting(&logs), 1);
        assert_eq!(
            logs_in(&logs),
            1,
            "the log went while another card is there"
        );
        card_volume(&card, Some("1111-AAAA"));
        assert_eq!(start_counting(&logs), 1);
        assert_eq!(logs_in(&logs), 0);
        remove_fat_card(&dir, &card);
    }

    /// A photo of the same name is on it. Once the card the log noted is back, the start reads the
    /// log again. Risk: the other card's photo counts as the one that stayed, and the log goes
    /// (#266).
    #[test]
    fn a_fat_card_whose_volume_cannot_be_found_keeps_the_log() {
        let (dir, card, logs) = fat_card();
        let deleted = card.join("b.jpg");
        card_volume(&card, Some("1111-AAAA"));
        let hidden = leave_hidden_sidecars(
            &logs,
            std::slice::from_ref(&deleted),
            std::slice::from_ref(&deleted),
        );
        card_volume(&card, None);
        std::fs::write(&deleted, "another card's").unwrap();
        assert_eq!(start_counting(&logs), 1);
        std::fs::remove_file(&deleted).unwrap();
        card_volume(&card, Some("1111-AAAA"));
        let found = start_counting(&logs);
        assert!(
            hidden.iter().all(|h| !h.exists()),
            "a hidden sidecar stayed"
        );
        assert_eq!(found, 1);
        remove_fat_card(&dir, &card);
    }

    /// Renamed to another case of its name and killed with the folder at its hidden name. The
    /// folder gets its new name once its own card is back. Risk: the hidden name, not on another
    /// card at the path, is taken for free, and the folder is left under it (#266).
    #[test]
    fn a_folder_renamed_on_a_fat_card_is_told_from_another_card_by_its_volume() {
        let (dir, card, logs) = fat_card();
        let (album, renamed) = (card.join("album"), card.join("Album"));
        let (hidden, away) = (card.join(".glimt-rename-t-folder"), dir.join("other-card"));
        std::fs::create_dir(&album).unwrap();
        card_volume(&card, Some("1111-AAAA"));
        drop(super::start_folder_log(&logs, &album, &renamed, &hidden).unwrap());
        std::fs::rename(&album, &hidden).unwrap();
        std::fs::rename(&hidden, &away).unwrap();
        card_volume(&card, Some("2222-BBBB"));
        let _ = crate::files::file_io::take_saves_failed();
        super::start_on(&logs);
        assert_eq!(std::fs::read_dir(&logs).unwrap().count(), 1);
        std::fs::rename(&away, &hidden).unwrap();
        card_volume(&card, Some("1111-AAAA"));
        super::start_on(&logs);
        assert_eq!(std::fs::read_dir(&logs).unwrap().count(), 0);
        assert!(renamed.is_dir() && crate::files::file_io::is_surely_gone(&hidden));
        remove_fat_card(&dir, &card);
    }

    /// For a card in a reader, or a stick, whose volume could not be noted, whether the file's
    /// folder is there or gone: another one in the same reader or port gets that number too. Off a
    /// block device, as on a share, the number is the share's own, and the start finishes the log.
    /// Risk: the files missing from another card are taken for deleted (#179, #266, #270).
    #[test]
    fn a_block_device_number_alone_tells_no_card_from_another() {
        let (dir, card, logs) = fat_card();
        let (sub, b) = (card.join("sub"), card.join("b.png"));
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(&b, "b").unwrap();
        let (a, c) = (card.join("a.png"), sub.join("c.png"));
        let hidden = leave_hidden_sidecars(
            &logs,
            &[a.clone(), b.clone(), c.clone()],
            &[a.clone(), b.clone(), c.clone()],
        );
        std::fs::remove_dir_all(&sub).unwrap();
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(|on| on.push(card.clone()));
        let found = start_counting(&logs);
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(Vec::clear);
        // c.png's hidden sidecar went with its folder.
        assert!(
            hidden[..2].iter().all(|h| h.exists()),
            "a hidden sidecar went"
        );
        assert_eq!(found, 1);
        let found = start_counting(&logs);
        assert!(
            hidden.iter().all(|h| !h.exists()),
            "a hidden sidecar stayed"
        );
        let side = crate::metadata::xmp::sidecar(&b);
        assert_eq!(
            std::fs::read_to_string(side).unwrap(),
            "hidden",
            "b.png's sidecar"
        );
        assert_eq!(found, 1);
        remove_fat_card(&dir, &card);
    }

    /// As in the Flatpak's sandbox. The card noted is told by its medium: the delete deletes the
    /// hidden sidecars of its files, also in a folder gone since, and a Rename Folder to another
    /// case of its name, killed after both renames, counts its hidden name as free and goes. Risk:
    /// the card's folders, which keep no lasting inode, can never be told on a block device, and
    /// each log stays for ever.
    #[test]
    fn a_job_killed_on_a_fat_card_finishes_where_no_volume_can_be_read() {
        let (dir, card, logs) = fat_card();
        card_medium(&card, Some("b007:7"));
        let (sub, album) = (card.join("sub"), card.join("album"));
        for folder in [&sub, &album] {
            std::fs::create_dir(folder).unwrap();
        }
        let (b, c) = (card.join("b.png"), sub.join("c.png"));
        let sidecars =
            leave_hidden_sidecars(&logs, &[b.clone(), c.clone()], &[b.clone(), c.clone()]);
        let (renamed, hidden) = (card.join("Album"), card.join(".glimt-rename-t-folder"));
        drop(super::start_folder_log(&logs, &album, &renamed, &hidden).unwrap());
        std::fs::remove_dir_all(&sub).unwrap();
        std::fs::rename(&album, &renamed).unwrap();
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(|on| on.push(card.clone()));
        super::VOLUMES_UNREADABLE.set(true);
        let deletes = start_counting(&logs);
        super::VOLUMES_UNREADABLE.set(false);
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(Vec::clear);
        assert!(
            sidecars.iter().all(|h| !h.exists()),
            "a hidden sidecar stayed"
        );
        assert_eq!(deletes, 2);
        assert_eq!(std::fs::read_dir(&logs).unwrap().count(), 0, "a log stayed");
        remove_fat_card(&dir, &card);
    }

    /// From another card in the same reader, at the same path and device number: in the Flatpak's
    /// sandbox, where no volume was noted either (#305), and where an entry of /dev/disk/by-uuid
    /// could not be read, at the job or only at the start (#306). Risk: another card's files are
    /// taken for the log's, or a log with a volume noted stays although its card is there.
    #[test]
    fn a_killed_delete_on_a_fat_card_is_told_by_its_medium_where_no_volume_can_be_read() {
        let (dir, card, logs) = fat_card();
        let (a, b) = (card.join("a.png"), card.join("b.png"));
        std::fs::write(&b, "b").unwrap();
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(|on| on.push(card.clone()));
        for volume_at_the_job in [None, Some("1111-AAAA")] {
            card_volume(&card, volume_at_the_job);
            card_medium(&card, Some("b007:1"));
            let hidden =
                leave_hidden_sidecars(&logs, &[a.clone(), b.clone()], std::slice::from_ref(&a));
            super::VOLUMES_UNREADABLE.set(true);
            for medium in [Some("b007:2"), None] {
                card_medium(&card, medium);
                let found = start_counting(&logs);
                assert!(hidden.iter().all(|h| h.exists()), "a hidden sidecar went");
                assert_eq!(found, 1);
            }
            card_medium(&card, Some("b007:1"));
            let found = start_counting(&logs);
            super::VOLUMES_UNREADABLE.set(false);
            assert_put_right_on_the_card(&a, &b, &hidden);
            assert_eq!(found, 1);
            assert_eq!(logs_in(&logs), 0);
        }
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(Vec::clear);
        remove_fat_card(&dir, &card);
    }

    /// Where no volume can be read, as in the Flatpak, and its medium was noted in an earlier boot,
    /// or not at all, also when its volume was noted, as after a switch to the Flatpak (#278). The
    /// kernel numbers the cards again in a new boot, so the medium cannot tell. Risk: such a log
    /// stays for good, told at every start.
    #[test]
    fn a_killed_delete_on_a_fat_card_read_in_a_new_boot_is_told_by_its_device() {
        let (dir, card, logs) = fat_card();
        let (a, b) = (card.join("a.png"), card.join("b.png"));
        std::fs::write(&b, "b").unwrap();
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(|on| on.push(card.clone()));
        for (volume_at_the_job, medium_at_the_job, medium_now) in [
            (None, Some("0ld-b007:1"), Some("b007:1")),
            (None, Some("0ld-b007:1"), None),
            (None, None, Some("b007:1")),
            (None, None, None),
            (Some("1111-AAAA"), Some("0ld-b007:1"), Some("b007:1")),
            (Some("1111-AAAA"), None, Some("b007:1")),
        ] {
            super::VOLUMES_UNREADABLE.set(volume_at_the_job.is_none());
            card_volume(&card, volume_at_the_job);
            card_medium(&card, medium_at_the_job);
            let hidden =
                leave_hidden_sidecars(&logs, &[a.clone(), b.clone()], std::slice::from_ref(&a));
            super::VOLUMES_UNREADABLE.set(true);
            card_volume(&card, None);
            card_medium(&card, medium_now);
            let found = start_counting(&logs);
            let what = format!("{volume_at_the_job:?} {medium_at_the_job:?} {medium_now:?}");
            assert_put_right_on_the_card(&a, &b, &hidden);
            assert_eq!(found, 1, "{what}");
            assert_eq!(logs_in(&logs), 0, "{what}");
        }
        super::VOLUMES_UNREADABLE.set(false);
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(Vec::clear);
        remove_fat_card(&dir, &card);
    }

    /// With the folder of the logs. A start that finishes them says nothing. A delete's log holds
    /// no names, neither while the start looks nor after it kept the log (docs/adr/0011). Risk:
    /// such a log stays unseen, for ever where the start can never tell, or its files refuse every
    /// act for the rest of the session.
    #[test]
    fn logs_kept_for_a_later_start_are_told_once() {
        let (dir, card, logs) = fat_card();
        let (a, c) = (card.join("a.png"), dir.join("c.png"));
        for _ in 0..2 {
            leave_hidden_sidecars(&logs, &[a.clone(), c.clone()], &[a.clone(), c.clone()]);
        }
        crate::files::file_io::take_saves_failed();
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(|on| on.push(card.clone()));
        let mut held = Vec::new();
        let (_, kept) = super::jobs_cut_short_holding_their_names(
            &super::JobsFolder::in_a_test(&logs),
            |names| held = names,
        );
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(Vec::clear);
        assert_eq!(logs_in(&logs), 2);
        assert!(held.is_empty(), "held while the start looked: {held:?}");
        assert!(kept.is_empty(), "held after the start: {kept:?}");
        let told = crate::files::file_io::take_saves_failed();
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(told[0].contains("could not finish"), "{told:?}");
        let (_, kept) =
            super::jobs_cut_short_holding_their_names(&super::JobsFolder::in_a_test(&logs), |_| {});
        assert!(kept.is_empty());
        assert_eq!(logs_in(&logs), 0);
        let told = crate::files::file_io::take_saves_failed();
        assert!(told.is_empty(), "{told:?}");
        remove_fat_card(&dir, &card);
    }

    /// With the same device number. The card's volume is looked up afresh before a folder is taken
    /// for the one noted. Risk: the volumes, read once for the log, make the swapped card pass for
    /// the one they named (#284).
    #[test]
    fn a_card_swapped_during_a_start_is_not_taken_for_the_one_noted() {
        use std::os::unix::fs::MetadataExt;
        let (dir, card, _) = fat_card();
        let device = std::fs::metadata(&card).unwrap().dev();
        let records = [
            super::Record::Folder {
                path: card.clone(),
                device,
                inode: 0,
            },
            super::Record::Volume {
                path: card.clone(),
                volume: "1111-AAAA".into(),
            },
        ];
        let folders = super::folders_noted(&records);
        card_volume(&card, Some("1111-AAAA"));
        let noted = &folders[&card];
        // The volumes are read once for the log, and the card is looked at after that.
        let volumes = super::VolumesNow::read();
        let is_the_folder_noted = || {
            let seen = super::look_at_folder(&card, Some(&volumes));
            let super::KeySeen::Key { disk, .. } = seen.key else {
                panic!("no key");
            };
            let judged = super::job_decisions::folder_of(&card, noted, (device, None), &disk, None);
            match judged {
                super::job_decisions::Disk::Same => Ok(true),
                super::job_decisions::Disk::Another => Ok(false),
                _ => Err(super::CannotTell),
            }
        };
        assert_eq!(is_the_folder_noted(), Ok(true));
        card_volume(&card, Some("2222-BBBB"));
        let swapped = is_the_folder_noted();
        assert_eq!(swapped, Err(super::CannotTell));
        remove_fat_card(&dir, &card);
    }

    /// It may have the volume noted, as a card cloned with dd has (#272), or the lasting inode
    /// noted where no volume can be read, as the top folder of every ext4 stick has in the
    /// Flatpak's sandbox (#314). The log waits until the medium noted is back. Risk: a killed
    /// delete on one card takes another card's files at that path for its own.
    #[test]
    fn another_medium_in_the_same_boot_is_not_taken_for_the_one_noted() {
        let (dir, card, logs) = fat_card();
        let (a, b) = (card.join("a.png"), card.join("b.png"));
        std::fs::write(&b, "b").unwrap();
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(|on| on.push(card.clone()));
        for (kind, volume) in [("vfat", Some("1111-AAAA")), ("ext4", None)] {
            crate::files::new_names::test_mount(&card, Some(kind));
            super::VOLUMES_UNREADABLE.set(volume.is_none());
            card_volume(&card, volume);
            card_medium(&card, Some("b007:1"));
            let hidden =
                leave_hidden_sidecars(&logs, &[a.clone(), b.clone()], std::slice::from_ref(&a));
            card_medium(&card, Some("b007:2"));
            let found = start_counting(&logs);
            assert!(hidden.iter().all(|h| h.exists()), "a hidden sidecar went");
            assert_eq!(found, 1);
            card_medium(&card, Some("b007:1"));
            let found = start_counting(&logs);
            assert_put_right_on_the_card(&a, &b, &hidden);
            assert_eq!(found, 1);
            assert_eq!(logs_in(&logs), 0, "{kind}");
        }
        super::VOLUMES_UNREADABLE.set(false);
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(Vec::clear);
        remove_fat_card(&dir, &card);
    }

    /// The folder is gone from the empty mount point, which is on the device, the volume and the
    /// medium noted. The start finishes the log only once the bind is back and the folder is surely
    /// deleted. Risk: files behind a bind mount not mounted are taken for deleted (#270).
    #[test]
    fn a_folder_behind_a_bind_mount_not_mounted_is_not_taken_for_deleted() {
        let dir = crate::support::test_support::temp_dir();
        let (bind, logs) = (dir.join("photos"), dir.join("logs"));
        let folder = bind.join("2024");
        std::fs::create_dir_all(&folder).unwrap();
        let a = folder.join("a.png");
        let showing = |shows: &str| {
            super::TEST_MOUNTS_SHOWING.with_borrow_mut(|mounts| {
                mounts.clear();
                mounts.push((dir.clone(), "/home/u".into()));
                mounts.push((bind.clone(), shows.into()));
            })
        };
        showing("/srv/photos");
        leave_hidden_sidecars(&logs, std::slice::from_ref(&a), std::slice::from_ref(&a));
        std::fs::remove_dir_all(&folder).unwrap();
        // The bind is not mounted: its mount point shows itself on the disk above.
        showing("/home/u/photos");
        assert_eq!(start_counting(&logs), 1);
        assert_eq!(
            logs_in(&logs),
            1,
            "the log went while the bind is not mounted"
        );
        showing("/srv/photos");
        assert_eq!(start_counting(&logs), 1);
        assert_eq!(logs_in(&logs), 0);
        super::TEST_MOUNTS_SHOWING.with_borrow_mut(Vec::clear);
    }

    /// And the other one, so that the plan stays for them. Risk: the plan goes with a file under a
    /// name the plan alone knows.
    #[test]
    fn a_finish_whose_undo_is_stuck_counts_the_stuck_file() {
        let dir = crate::support::test_support::temp_dir();
        let (a, b, c, d) = (dir.join("a"), dir.join("b"), dir.join("c"), dir.join("d"));
        for name in [&a, &c, &d] {
            std::fs::write(name, "x").unwrap();
        }
        // a → b is done, c → d is refused (d is taken), and the look at b fails after a's step, so
        // the undo of a → b is stuck.
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.fails_after_step(&a, &[&b], libc::EIO);
        let moves = [(a.clone(), b.clone()), (c.clone(), d.clone())];
        let finished = super::finish(&moves, 0);
        drop(share);
        assert_eq!(finished, (0, 2));
    }

    /// The other steps are counted without a sync of their own. A share whose syncs fail refuses
    /// the middle alone.
    #[test]
    fn only_the_middle_of_a_swap_waits_for_its_names_on_disk() {
        let dir = crate::support::test_support::temp_dir();
        let name = |n: &str| dir.join(n);
        let swap = vec![
            (name("a"), name(".t0")),
            (name("b"), name(".t1")),
            (name(".t0"), name("b")),
            (name(".t1"), name("a")),
        ];
        let mut plan = super::start_journal(&dir, &swap).unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.syncs_fail(libc::EIO);
        let first = plan.count_rename_done();
        let middle = plan.count_rename_done();
        drop(share);
        assert!(first.is_ok() && middle.is_err(), "{first:?} {middle:?}");
        plan.keep_on_disk();
    }

    /// The photo was deleted for good, or is not as the delete left it. The log is kept for a later
    /// start.
    #[test]
    fn a_hidden_sidecar_of_a_photo_that_went_that_cannot_be_looked_at_waits() {
        let dir = crate::support::test_support::temp_dir();
        let photo = dir.join("a.png");
        let side = crate::metadata::xmp::sidecar(&photo);
        let hidden = crate::files::file_io::tmp_path(&side);
        std::fs::write(&hidden, "x").unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.fails(&hidden, libc::EIO);
        let noted = [[photo.clone(), side, hidden]];
        let (_, unseen) =
            super::sidecars_back_from_hiding(&noted, std::slice::from_ref(&photo), &[], &[]);
        drop(share);
        assert_eq!(unseen, [photo]);
    }

    /// One whose own name another file has taken since stays hidden, and that is what is told; a
    /// failure of another kind is told as one that may have left it hidden.
    #[test]
    fn a_hidden_sidecar_is_told_by_why_it_could_not_go_back() {
        let dir = crate::support::test_support::temp_dir();
        let photo = dir.join("a.png");
        let side = crate::metadata::xmp::sidecar(&photo);
        let hidden = crate::files::file_io::tmp_path(&side);
        std::fs::write(&hidden, "hidden").unwrap();
        std::fs::write(&side, "another").unwrap();
        let _ = crate::files::file_io::take_save_error();
        assert!(!super::give_back_from_hiding(&photo, &side, &hidden));
        let told = crate::files::file_io::take_save_error().map(|f| f.text());
        assert!(
            told.as_deref().is_some_and(|t| t.contains("taken")),
            "{told:?}"
        );
        std::fs::remove_file(&side).unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.fails(&hidden, libc::EIO);
        super::give_back_from_hiding(&photo, &side, &hidden);
        drop(share);
        let told = crate::files::file_io::take_save_error().map(|f| f.text());
        assert!(
            told.as_deref().is_some_and(|t| t.contains("hidden name")),
            "{told:?}"
        );
        assert!(
            told.as_deref().is_some_and(|t| !t.contains("taken")),
            "{told:?}"
        );
    }

    /// Another window wrote it. It stays while no photo is at the new name.
    #[test]
    fn a_sidecar_at_a_photos_old_name_follows_it_after_a_finish() {
        let dir = crate::support::test_support::temp_dir();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        std::fs::write(&b, "photo").unwrap();
        let (at_a, at_b) = (
            crate::metadata::xmp::sidecar(&a),
            crate::metadata::xmp::sidecar(&b),
        );
        std::fs::write(&at_a, "keywords").unwrap();
        let moves = [(a, b.clone())];
        // Not while the photo is not at its new name: the sidecar then has no photo to follow.
        std::fs::rename(&b, dir.join("away.png")).unwrap();
        super::unplanned_sidecars_follow_their_photos(&moves, |file| file.last().copied());
        assert!(at_a.exists() && !at_b.exists());
        std::fs::rename(dir.join("away.png"), &b).unwrap();
        super::unplanned_sidecars_follow_their_photos(&moves, |file| file.last().copied());
        assert!(!at_a.exists() && at_b.exists());
    }

    /// As a damaged plan may be, with no panic: its list of fingerprints has one entry for each
    /// step.
    #[test]
    fn a_plan_without_fingerprints_is_put_right_by_its_names() {
        let dir = crate::support::test_support::temp_dir();
        let (jobs, a, b) = (dir.join("jobs"), dir.join("a.png"), dir.join("b.png"));
        std::fs::write(&b, "photo").unwrap();
        let records = [super::Record::Step {
            number: 0,
            from: a.clone(),
            to: Some(b.clone()),
            fingerprint: None,
        }];
        let plan = super::JobLog::start_new(&jobs, "rename", &records).unwrap();
        let path = plan.path().clone();
        drop(plan);
        let moves = [(a.clone(), b.clone())];
        assert_eq!(super::repaired(&path, &moves, Some(1), true), Some((1, 0)));
        assert!(a.exists() && !b.exists());
    }

    /// Another file has its new name. Only a step that left it there counts as done.
    #[test]
    fn a_sidecar_that_cannot_follow_is_told() {
        let dir = crate::support::test_support::temp_dir();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        std::fs::write(&b, "photo").unwrap();
        let (at_a, at_b) = (
            crate::metadata::xmp::sidecar(&a),
            crate::metadata::xmp::sidecar(&b),
        );
        std::fs::write(&at_a, "keywords").unwrap();
        std::fs::write(&at_b, "another").unwrap();
        let mut names = crate::metadata::xmp::AdobeNames::default();
        let followed = super::unplanned_sidecar_follows(&a, &b, &mut names);
        assert!(followed.is_err(), "{followed:?}");
    }

    /// A.jpg (`there`, else a.jpg) in the folder `dir`, under a share that ignores case, with the
    /// plan of a Rename Many of a.jpg to A.jpg through a hidden name.
    fn case_only_plan_on_a_folding_disk(
        dir: &std::path::Path,
        there: bool,
    ) -> (
        Vec<(std::path::PathBuf, std::path::PathBuf)>,
        crate::support::test_support::SimulatedShare,
    ) {
        let p = |name: &str| dir.join(name);
        let hidden = p(&format!("{}0", super::HIDDEN_NAME));
        let moves = vec![(p("a.jpg"), hidden.clone()), (hidden, p("A.jpg"))];
        std::fs::write(p(if there { "A.jpg" } else { "a.jpg" }), "a").unwrap();
        let share = crate::support::test_support::SimulatedShare::over(dir);
        share.folds_case();
        (moves, share)
    }

    /// Risk: a look at a.jpg finds A.jpg, so a start whose count was lost after a.jpg went to A.jpg
    /// through a hidden name finds no count that fits.
    #[test]
    fn a_case_only_plan_on_a_folding_disk_is_counted_by_the_listing() {
        let dir = crate::support::test_support::temp_dir();
        let (moves, share) = case_only_plan_on_a_folding_disk(&dir, true);
        assert_eq!(super::done_by_names(&moves, 0), 2);
        share.take_rules_not_reached();
        drop(share);
    }

    /// Risk: a look at A.jpg finds a.jpg, so the marks of a file still at a.jpg follow it to A.jpg.
    #[test]
    fn a_case_only_plan_on_a_folding_disk_left_as_it_is_follows_by_the_listing() {
        let dir = crate::support::test_support::temp_dir();
        let (moves, share) = case_only_plan_on_a_folding_disk(&dir, false);
        let files = super::files_of(&moves, 2, &[None, None]);
        let (followed, _) = super::followed_when_left(&moves, Default::default(), &files).unwrap();
        assert!(followed.is_empty(), "{followed:?}");
        share.take_rules_not_reached();
        drop(share);
    }
}
