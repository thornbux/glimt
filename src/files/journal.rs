//! Rename Many's steps on disk while they run, its plan, a job log (`JobLog`). A crash or a power
//! cut halfway leaves files under their new names, their old ones, or hidden temporary ones. The
//! next start finds the plan and puts the old names back or finishes. The plan is locked while
//! it runs, so a plan that another window is still carrying out is left alone. Once its renames
//! are done, it stays until the window has followed them with the marks and collections
//! (`RenamesDone`), and a start after a kill before then follows them again. The logs of Glimt
//! 0.92 or older, in folders of their own, are no longer read
//! (`job_log::clear_old_log_folders`).
//!
//! A Move keeps a log of the same kind (`MoveLog`), so that the marks and collections of the
//! files that went before Glimt was killed follow them at the next start. A Delete and a Move to
//! Trash keep one too (`DeleteLog`), so that the marks and stars of the files that went before a
//! kill are forgotten at the next start. A name whose folder is not there at that start, as on a
//! stick not plugged in yet, keeps its marks, and its log stays for a later start. The files
//! that went also leave the collection that was shown during the delete, and a photo that
//! stayed takes back its sidecars that the kill left in the trash, or put aside under a hidden
//! name.

use crate::files::file_io::{
    Checked, FileFingerprint, Spelt, StandsAlone, Stepped, is_surely_dir, is_surely_gone,
    is_surely_there,
};
use crate::files::file_io::{remove_job_log, same_file_by_opening};
use crate::files::job_decisions;
use crate::files::job_decisions::{
    DeleteRecords, DeleteSorted, DiskNow, FolderDone, FolderNoted, FolderSeen, KeySeen,
    Observations, Seen, Tell, delete_records, folders_noted,
};
use crate::files::job_log::{
    AtStart, CannotTell, JobLog, JobLogPath, JobsFolder, LogTimes, Record, Sure,
};
use crate::files::rename_plan::{RenamePlan, middle_of_swap, names_of_each_file, pairs};
use crate::files::transfer_plan::StepFailed;
use crate::images::save::same_file;
use crate::support::format::escaped_name;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// The start of the hidden name that a swap gives a file between its two steps
/// (`rename_steps::rename_files_planned_in`). No other file takes such a name, and the plan's
/// own steps fill it.
pub const HIDDEN_NAME: &str = ".glimt-rename-";

// The files of the deletes' logs that `DeleteLog::note_aside` synced on this thread, so that a
// test can see that a sidecar is noted on disk before it is put aside. A power cut cannot be
// simulated in a test.
#[cfg(test)]
thread_local! {
    pub(crate) static LOG_FILES_SYNCED: std::cell::RefCell<Vec<PathBuf>> =
        const { std::cell::RefCell::new(Vec::new()) };
    // Each sidecar that a delete for good on this thread put aside, with the files of the log
    // and the folders synced on this thread by the moment of its rename, so that a test can see
    // that the note came before the rename and not only before the test's kill.
    pub(crate) static SYNCED_AT_PUT_ASIDE: std::cell::RefCell<Vec<(PathBuf, Vec<PathBuf>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    // The folders that a start on this thread sees on another device than the one they are
    // on, as an empty mount point is while its share or stick is not mounted.
    pub(crate) static ON_ANOTHER_DEVICE: std::cell::RefCell<Vec<PathBuf>> =
        const { std::cell::RefCell::new(Vec::new()) };
    // The volume that a test gives a folder and the folders below it on this thread, as if a
    // card with that serial number were mounted there (`volume_of`). A test never looks in the
    // real /dev/disk/by-uuid.
    pub(crate) static TEST_VOLUMES: std::cell::RefCell<Vec<(PathBuf, std::ffi::OsString)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    // The medium that a test gives a folder and the folders below it on this thread, as if a
    // card that the kernel gave that number were in the reader there (`medium_of`).
    pub(crate) static TEST_MEDIA: std::cell::RefCell<Vec<(PathBuf, String)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    // How many times `volume_of` was asked on this thread, so that a test can see that a start
    // looks up a folder's volume once and not once for each file.
    pub(crate) static VOLUME_LOOKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    // Whether a start on this thread fails to read the volumes, as when /dev/disk/by-uuid
    // cannot be read.
    pub(crate) static VOLUMES_UNREADABLE: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
    // The folders that a start on this thread sees on a block device, with the folders below
    // them, as a card in a reader or a stick is (`is_on_a_block_device`). A test's own folder
    // is not on one.
    pub(crate) static ON_A_BLOCK_DEVICE: std::cell::RefCell<Vec<PathBuf>> =
        const { std::cell::RefCell::new(Vec::new()) };
    // The mounts that a test gives on this thread, each a mount point with the folder of its
    // file system it shows, as a bind mount (`place_in_file_system`). A test's own folder is in
    // none of them, and gets no place.
    pub(crate) static TEST_MOUNTS_SHOWING: std::cell::RefCell<Vec<(PathBuf, PathBuf)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    // What a start on this thread does once after it looked at the folders and before it looks
    // at the first name (`name_seen`), as a stick pulled out at that moment.
    pub(crate) static BEFORE_THE_NAMES: std::cell::Cell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::Cell::new(None) };
}

/// The volumes that /dev/disk/by-uuid names now, by their devices. A test gives them by folder
/// with `TEST_VOLUMES` instead.
#[derive(Debug)]
struct VolumesNow {
    #[cfg(not(test))]
    by_device: HashMap<u64, Option<std::ffi::OsString>>,
    #[cfg(test)]
    by_folder: Vec<(PathBuf, std::ffi::OsString)>,
}

impl VolumesNow {
    /// Reads the volumes once. Returns `None` when they cannot be read. It waits for the disk.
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

    /// Returns the volume that `folder`, on the device `device`, is on, and `None` when it is
    /// on none.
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

    /// Returns whether the volume `volume` is on the device `device` of `folder` now, looked up
    /// afresh (`file_io::device_of_volume_now`), and `false` when the look fails. A test gives
    /// the volume with `TEST_VOLUMES` as it is at the moment of the look.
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

/// The job logs a start found: the Moves with the files that went, the deletes with the files
/// whose marks are to be forgotten, and the other jobs with what each did (`jobs_cut_short`).
pub type JobsCutShort = (
    Vec<(MoveLog, Moves)>,
    Vec<(DeleteLog, Vec<PathBuf>)>,
    Vec<(JobLog, JobDoneBeforeAKill)>,
);

/// What a job that is neither a Move nor a delete had done when Glimt was killed during it, as
/// the start reads it from the job's log. The window follows it as the job's report would have,
/// and the log goes after the writes that follow (`remove_once_written`).
pub enum JobDoneBeforeAKill {
    /// An Undo from the trash put these files back: each with the marks and stars it had.
    BackFromTrash(Vec<(PathBuf, (u8, u8))>),
    /// Rename Folder gave the folder (first) its new name (second).
    FolderRenamed(PathBuf, PathBuf),
    /// Move Folder to Trash took the folder away.
    FolderTrashed(PathBuf),
    /// The job had not changed the folder yet, or the start cannot tell what it did.
    NothingToFollow,
}

/// How the start reads a job log that a kill cut short, for each kind of job in `JOB_KINDS`
/// (`read_at_start`). `jobs_cut_short` has an arm for each, so a new kind of job gets a reader
/// or the build fails.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ReadAtStart {
    /// A Move, or an Undo of one: the marks follow the files that went.
    Move,
    /// A delete or a move to the trash: the marks of the files that went are forgotten.
    Delete,
    /// An Undo from the trash: the files put back get their marks again.
    UndoTrash,
    /// A Rename Folder or a Move Folder to Trash.
    Folder,
    /// A Rename Many: one whose renames are all done is followed (`RenamesDone`), and any other
    /// is asked about, after the others (`cut_short_plans`).
    Rename,
}

/// What a start left of a job log that a kill cut short, with the names that stay held back for
/// the rest of the session (`jobs_cut_short_holding_their_names`). The names are those that the
/// log still holds for a later start: every name of a log that stays as it was found, and only
/// the steps left in a delete's log written anew (`put_right_a_delete`).
#[derive(Debug, PartialEq)]
enum LogAfterTheStart {
    /// The start is done with the log: it decided it, or the log is a plan of Rename Many, which
    /// the window follows or asks about (`cut_short_plans`). Its names are free.
    Done,
    /// The start found a photo of a delete for good gone for the first time, and told it on its
    /// own (`Tell::FoundGone`). The log and the photo's marks stay for a later start, and the
    /// names it still holds stay held, so that a photo put back meanwhile keeps the marks that
    /// wait for it.
    FoundGone(Vec<PathBuf>),
    /// The start could not tell what the job had done. The log stays for a later start, the
    /// names it still holds stay held, and the start tells it once.
    Kept(Vec<PathBuf>),
}

/// What a start does with a plan of Rename Many that a kill left (`renames_done_found`).
enum PlanAtStart {
    /// Its renames are all done, or its names were answered for (a `left` record): the window
    /// follows it.
    Followed(Box<RenamesDone>),
    /// It was cut short, and is asked about (`cut_short_plans`).
    AskedAbout,
    /// Its names were answered for, but cannot be told now, as on a card not mounted, or it
    /// cannot be read as a plan, which no answer could put right. It stays for a later start,
    /// held and told, as any log the start cannot decide (`LogAfterTheStart::Kept`).
    Kept,
}

/// The renames in the order they are done, as (from, to).
pub type Moves = Vec<(PathBuf, PathBuf)>;

/// The marks and stars that the window knew at each new name of a Rename Many's photos when the
/// job began, (0, 0) for none. A new name that is also an old name of the job (a swap or a
/// shift) is not among them, as its marks are then another photo's. The marks writer compares
/// them with the marks at the new name as the job ends: a mark set there while the job ran, on
/// the photo shown under that name, follows the photo (`marks::follow_pairs`). An old mark that
/// a file gone from the name left behind is as it was, and never goes on the photo.
pub type MarksAtNewNames = HashMap<PathBuf, (u8, u8)>;

/// The marks and stars that the window knew at each old name of a Rename Many's photos when the
/// job began, (0, 0) for none. The plan holds them, synced before the first rename, so that a
/// start that finds its renames done gives each photo its marks again whether or not the window
/// had followed them before a kill (`RenamesDone`).
pub type MarksAtOldNames = HashMap<PathBuf, (u8, u8)>;

/// The marks and stars that the window knew when a Rename Many began: at each photo's old name,
/// and at each new name that is no old name of the job.
#[derive(Clone, Debug, Default)]
pub struct MarksWhenBegun {
    pub at_old_names: MarksAtOldNames,
    pub at_new_names: MarksAtNewNames,
}

/// How far the entries of the collections have followed a plan of Rename Many whose renames swap
/// or shift names, which they follow in two halves through the plan's hidden names
/// (`collections::follow_through_hidden_names`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EntriesFollowed {
    /// The plan has no record that they reached the hidden names, so they may be at the old
    /// names still, or some of them at the hidden names.
    NotYet,
    /// The plan's `followed` record says that every entry is past its old name: at its hidden
    /// name, or at its new name already.
    ToHiddenNames,
}

/// What a plan of Rename Many knows of its files: the fingerprint of each step's photo, and the
/// folders it noted (`folders_noted`).
type PlanKnown = (Vec<Option<FileFingerprint>>, HashMap<PathBuf, FolderNoted>);

/// A plan left by a Rename Many that was cut short, as the start read it (`cut_short_plans_in`).
/// It holds its file, the renames, and how many of them were done, which is `None` for a plan of
/// Glimt 0.34 or older, because those did not count them. Only the start's reader makes one, so
/// the repair (`repair_cut_short`, `leave_names`) takes its steps from the plan it opens, never
/// from its caller.
#[derive(Debug)]
pub struct CutShort {
    plan: JobLogPath,
    moves: Moves,
    done: Option<usize>,
}

impl CutShort {
    /// Returns the plan's file.
    pub fn path(&self) -> &JobLogPath {
        &self.plan
    }

    /// Returns the renames of the plan, in their order, as (old name, new name).
    pub fn moves(&self) -> &[(PathBuf, PathBuf)] {
        &self.moves
    }

    /// Returns how many of the renames the plan counts as done.
    #[cfg(test)]
    pub fn done(&self) -> Option<usize> {
        self.done
    }

    /// The plan `plan` of the renames `moves`, of which `done` were done, in a test.
    #[cfg(test)]
    pub fn in_a_test(plan: &JobLogPath, moves: &[(PathBuf, PathBuf)], done: Option<usize>) -> Self {
        CutShort {
            plan: plan.clone(),
            moves: moves.to_vec(),
            done,
        }
    }
}

/// Why the names of a plan of Rename Many cut short were not left as they are (`leave_names`).
#[derive(Debug)]
pub enum NotLeft {
    /// The plan is gone, as another window has put it right already.
    PutRightElsewhere,
    /// The plan could not be opened, or another window has it open. It stays, to be asked about
    /// at the next start.
    Untouched(std::io::Error),
    /// A folder of the plan cannot be told now, as on a card not mounted, or the plan cannot be
    /// read. It stays, and is asked about again at once, as a refused repair is
    /// (`repair_cut_short`), so that its files stay held until the user answers.
    AskedAgain(std::io::Error),
}

/// How a caller of `Journal::rename_step` proves that the step may change the file at its old
/// name. Each step takes the proof of what it renames: a photo the look at it right before its
/// first step (`PickedFingerprints::still_the_one_picked`), a sidecar the sidecar that xmp found
/// beside its photo as the renames were planned (`rename_plan::PhotoToRename`), and a step of a
/// swap's second half the hidden name that the plan's own step half a plan before gave the file.
pub(crate) enum StepProof<'a> {
    Photo(Checked<'a>),
    Sidecar(&'a crate::metadata::xmp::FoundSidecar),
    HiddenName,
}

/// What dropping a plan of Rename Many does with it on disk (`Journal`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum WhenDropped {
    /// Its renames run, or are undone: it goes, once their folders are synced, unless a step
    /// could not tell what it did (`Journal::keep_on_disk`).
    Removed,
    /// Its renames are all done, and the window has not followed them yet: it stays, and the
    /// next start follows them (`RenamesDone`).
    Kept,
    /// The window has followed its renames, whose folders were synced when they were all done:
    /// it goes. A plan that a power cut brings back is followed again, which is harmless.
    RemovedAsFollowed,
}

/// How long the window holds back the names of a plan of Rename Many that it follows, from
/// every change of their files and from every mark and star (`NamesOfAPlan`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PlanHold {
    /// Until the plan goes, once the marks and collections have followed it. A start after a
    /// kill in that time follows the plan again from the marks it holds, which would undo a mark
    /// set meanwhile, and a second Rename Many of the files would leave two plans of them.
    UntilFollowed,
    /// For the rest of the session, as the plan stays on disk for a later start, which follows
    /// it again.
    UntilALaterStart,
    /// The plan went, and holds nothing.
    LetGo,
}

/// The names of a plan of Rename Many that the window follows, and how long they are held
/// (`PlanHold`). The window keeps one and refuses meanwhile, and the plan keeps the other and
/// says, when it is dropped, whether it went or stays for a later start.
#[derive(Clone)]
pub struct NamesOfAPlan(std::sync::Arc<std::sync::Mutex<(PlanHold, Vec<PathBuf>)>>);

impl NamesOfAPlan {
    /// Returns what `look` returns, given how long the names are held and the names.
    pub fn with_names<T>(&self, look: impl FnOnce(PlanHold, &[PathBuf]) -> T) -> T {
        let held = crate::support::threads::lock_even_if_poisoned(&self.0);
        look(held.0, &held.1)
    }

    /// Sets how long the names are held now.
    fn hold(&self, hold: PlanHold) {
        crate::support::threads::lock_even_if_poisoned(&self.0).0 = hold;
    }
}

/// The plan of a Rename Many being carried out, a job log (`JobLog`) in `jobs/` of the kind
/// "rename": a `step` record for each rename, with the fingerprint of its photo, all written
/// and synced before the first rename, and a `done` record after each rename. It is removed
/// when dropped, as the renames are undone, and kept once they are all done until the window
/// has followed them (`into_renames_done`). It is left on disk when Glimt stops halfway.
pub struct Journal {
    log: JobLog,
    /// The renames of the plan, in their order, as (old name, new name). Rename Many does each
    /// as a step of this plan (`rename_step`), so it never renames a name that the plan does not
    /// hold.
    moves: Vec<(PathBuf, PathBuf)>,
    /// The number of renames done so far, which is the number of the next `done` record.
    done: usize,
    /// How many of the steps this plan has done itself, which are those it may undo
    /// (`undo_steps`).
    stepped: usize,
    /// One name in each folder that the renames touch. Those folders are synced before the
    /// plan is removed, so that the plan never goes before the renames are on disk.
    one_name_per_folder: Vec<PathBuf>,
    /// The number of the step that puts the last file of a swap under its hidden name, which is
    /// counted with the disk synced (`count_middle_of_swap_done`), or `None` when the renames
    /// are no swap. It is taken from the renames themselves (`middle_of_swap`).
    middle_of_swap: Option<usize>,
    when_dropped: WhenDropped,
    /// The names that the window holds back while it follows the plan, with its busy pointer,
    /// which goes with the plan, and `None` while no window follows it
    /// (`RenamesDone::hold_names`).
    names_held: Option<(NamesOfAPlan, crate::support::threads::Working)>,
}

impl Journal {
    /// Counts one more rename done with a `done` record, so that the next start knows which
    /// were done. The file names cannot tell, because a swap has the same names before and
    /// after.
    // It is not synced, because a crash of Glimt does not need that. A power cut may lose the
    // last steps' records, and `repair_cut_short` finds them again by the names
    // (`done_by_names`).
    fn count_step_done(&mut self) {
        // Not told: a count that did not reach the plan is found again by the names, as above.
        let _ = self.log.add_records(&[Record::Done(self.done)]);
        self.done += 1;
    }

    /// Counts the step that puts the last file of a swap under its hidden name, with the disk
    /// synced before and after. Once the swap is done, the names on disk are those of the start
    /// again, and the plan could not tell a power cut after the swap from one before it. The
    /// names reach the disk before the count does, so a count of half is never there without
    /// them, and a count below half tells a swap not begun (`done_by_names`). Returns an error,
    /// so that the caller undoes the swap, when the disk says that the names did not get there
    /// (a USB stick pulled out during the sync), and also when the count itself did not (a full
    /// state disk). A swap left done without its count would be read at the next start after a
    /// kill as one not begun, and finishing it would swap the photos back.
    fn count_middle_of_swap_done(&mut self) -> std::io::Result<()> {
        sync_folders(&self.one_name_per_folder).map_err(|(_, e)| e)?;
        self.log.add_records_synced(&[Record::Done(self.done)])?;
        self.done += 1;
        Ok(())
    }

    /// Counts one more rename done, the next of the plan's steps in their order: through
    /// `count_middle_of_swap_done` when it is the middle of a swap, and otherwise through
    /// `count_step_done`. Returns an error when the middle did not reach the disk.
    pub fn count_rename_done(&mut self) -> std::io::Result<()> {
        if self.middle_of_swap == Some(self.done) {
            return self.count_middle_of_swap_done();
        }
        self.count_step_done();
        Ok(())
    }

    /// Does the step `k` of the plan as every step is done (the free `rename_step`), with
    /// `proof` that it may change the file at the step's old name. Returns a step not done, and
    /// renames nothing, when `proof` is of another name, or names a hidden name that is not the
    /// one the plan's own step gave the file.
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
        if let Stepped::Done(_) = &stepped {
            self.stepped = self.stepped.max(k + 1);
        }
        stepped
    }

    /// Returns whether step `k` takes its file from the hidden name that the plan's own step half
    /// a plan before gave it, in the second half of a swap, and that step was done by this plan.
    fn is_hidden_name_of_its_own(&self, k: usize) -> bool {
        self.middle_of_swap.is_some_and(|middle| {
            k > middle
                && self.moves[k].0 == self.moves[k - middle - 1].1
                && k - middle - 1 < self.stepped
        })
    }

    /// Undoes those of the steps `steps` that this plan has done itself, last first, as the next
    /// start does (`undo`). Returns (renamed, left), a step that this plan did not do counted as
    /// left.
    pub(crate) fn undo_steps(&self, steps: std::ops::Range<usize>) -> (usize, usize) {
        let done_here = steps.start.min(self.stepped)..steps.end.min(self.stepped);
        let not_done_here = steps.len() - done_here.len();
        let (renamed, left) = undo(&self.moves[done_here.clone()], done_here.len());
        (renamed, left + not_done_here)
    }
}

impl Journal {
    /// Makes every later write of the plan fail, as on a full disk.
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

    /// Returns the plan's path.
    #[cfg(test)]
    pub fn path(&self) -> &JobLogPath {
        self.log.path()
    }

    /// Leaves the plan on disk, because the renames could not all be undone, so the next start
    /// offers to put the files right. Its lock goes with this Glimt.
    pub fn keep_on_disk(mut self) {
        self.log.keep_for_the_next_start();
    }

    /// Returns the plan, whose renames are all done, to be kept on disk until the window has
    /// followed them with the marks and collections (`RenamesDone`). The renames' folders and
    /// the plan's count of its steps are synced first, so that a start after a power cut finds
    /// either the renames done and counted, or a plan cut short that it asks about. When the
    /// count cannot be synced, it is told, the plan goes at once as before, and `None` is
    /// returned: the window then follows the renames without a plan to keep.
    pub fn into_renames_done(self) -> Option<RenamesDone> {
        let (done, every_file) = (self.moves.len(), pairs(&self.moves));
        // Nothing is added: the sync makes the counts written so far lasting.
        self.into_kept(&[], done, every_file)
    }

    /// Returns the plan, whose renames were all undone, to be kept on disk until the window has
    /// followed the marks set at the new names back to the old ones (`left 0`). The renames'
    /// folders are synced first, and then the record. A start after a kill before then follows
    /// them again (`RenamesDone::found`). When the record cannot be written, it is told, the plan
    /// goes at once as before, and `None` is returned.
    pub fn into_put_back(self) -> Option<RenamesDone> {
        self.into_kept(&[Record::Left(0)], 0, Vec::new())
    }

    /// Returns the plan, of whose renames the first `left` were done, to be kept
    /// on disk until the window has followed the files `followed` (`RenamesDone::kept`). The
    /// renames' folders are synced first, and then `records`, which end the plan, so that the
    /// end never reaches the disk before the names it tells of. When the records cannot be
    /// written, it is told, the plan is dropped as it is, and `None` is returned.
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

/// A plan of Rename Many whose renames are all done, held locked and kept on disk until the
/// window has followed them with the marks and collections, and removed after their writes
/// (`remove_once_followed`). Before, the plan went first, and Glimt killed before the marks were
/// written left them at the old names, in a swap on the other photo. Dropped without that, it
/// stays, and the next start follows it again (`jobs_cut_short`), which is harmless done twice:
/// the marks are given from the marks the plan holds (`MarksWhenBegun`), and the entries of a
/// swap go through its hidden names (`EntriesFollowed`). Until it goes, the window holds its
/// names back from every change, mark and star (`hold_names`), as the second follow would undo
/// one made meanwhile.
pub struct RenamesDone {
    /// The plan, which stays on disk when dropped (`WhenDropped::Kept`).
    plan: Journal,
    /// The marks that the plan's records hold, of a plan found at a start. One that this window's
    /// job hands on has none, as this window follows the marks it knows, and one that a start's
    /// Finish or Leave names hands on has only those at the new names (`kept_until_followed`).
    marks: MarksWhenBegun,
    entries: EntriesFollowed,
    /// The files that the window follows, as (first name, name now): those the plan renamed, or
    /// of a plan whose names were left as they are, those that may be at the names left
    /// (`followed_when_left`).
    pairs: Moves,
    /// The photos whose old names were put back, as (new name, old name), whose marks set at the
    /// new name while the job ran go back with them (`rename_plan::marks_put_back`).
    put_back: Moves,
    /// The steps by which the entries of `pairs` follow through the hidden names of a plan that
    /// swaps or shifts names (`rename_plan::halves`).
    halves: Option<crate::files::rename_plan::Halves>,
    /// Every old and new name of the plan's renames, done or not, which the window holds back
    /// until it goes (`hold_names`), as the start holds them (`names_held`).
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
    /// Returns the plan `plan`, kept on disk, of whose renames the first `left` were done, whose
    /// window follows the files `followed`, as (first name, name now). What it follows and holds
    /// is set here from the whole plan, for every way a plan is kept: its job's end, its job's
    /// put back, a start's Finish, Put back and Leave, and a start after a kill. It has no marks
    /// yet, nothing put back, and no entries followed.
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

    /// Returns the plan `log`, read surely at a start, of the renames `moves` that its
    /// `records` count as all done, or as ended by a `left` record after the steps it names,
    /// whose window follows the files `followed`. Of two `marks` records of one step, the later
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
        // Followed again, a mark that went back from a new name that held none before the job
        // stays where it went, as that name holds none again. One that held a mark is left out,
        // as its mark now would be taken for one set while the job ran (docs/adr/0006).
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

    /// Returns the files that the plan renamed, as (first name, last name), a swap's hidden
    /// names followed to their ends (`pairs`).
    pub fn pairs(&self) -> Vec<(PathBuf, PathBuf)> {
        self.pairs.clone()
    }

    /// Returns the photos whose old names the plan's renames put back, as (new name, old name),
    /// whose marks set at the new names while the job ran go back with them.
    pub fn marks_put_back(&self) -> Vec<(PathBuf, PathBuf)> {
        self.put_back.clone()
    }

    /// Returns the marks that the plan holds of when its Rename Many began, as `marks` says. A
    /// plan of Glimt 0.114 and older has none at the old names.
    #[cfg(feature = "marks")]
    pub fn marks_when_begun(&self) -> &MarksWhenBegun {
        &self.marks
    }

    /// Returns the renames of a plan that swaps or shifts names in its two halves, of the files
    /// it follows: the steps that give each its hidden name, and those that take it on to its
    /// new name (`rename_plan::halves`). Returns `None` for a plan whose entries follow in one go.
    pub fn halves(&self) -> Option<(Moves, Moves)> {
        self.halves.clone()
    }

    /// Holds the names of the plan back from every change, mark and star until it goes, and for
    /// the rest of the session when it stays for a later start. Returns the hold, which the
    /// window keeps and refuses by (`App::are_free_of_jobs_cut_short`). The busy `pointer` shows
    /// until the plan goes or stays.
    pub fn hold_names(&mut self, pointer: crate::support::threads::Working) -> NamesOfAPlan {
        let held = NamesOfAPlan(std::sync::Arc::new(std::sync::Mutex::new((
            PlanHold::UntilFollowed,
            self.names.clone(),
        ))));
        self.plan.names_held = Some((held.clone(), pointer));
        held
    }

    /// Makes every later write of the plan fail, as on a full disk.
    #[cfg(all(test, feature = "marks"))]
    pub fn refuse_writes(&mut self) {
        self.plan.refuse_writes();
    }

    /// Returns how far the entries of the collections have followed the plan.
    pub fn entries_followed(&self) -> EntriesFollowed {
        self.entries
    }

    /// Returns the plan's path.
    pub fn path(&self) -> &Path {
        self.plan.log.path()
    }

    /// Notes in the plan, synced, that every entry of the collections is past its old name, at
    /// the hidden name of the plan's first half (a `followed` record). Returns the error when
    /// it cannot be written.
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

    /// Removes the plan once the window has followed its renames: after the writes it has sent
    /// to the thread of the user's folders (collections), and then after those it has sent to
    /// the thread of Glimt's own files (marks), as a Move's log goes (`remove_after_the_writes`).
    pub fn remove_once_followed(self) {
        crate::files::file_io::write_later_in_user_folders(move || {
            crate::files::file_io::write_later(move || self.remove_as_followed());
        });
    }

    /// Removes the plan now, as its renames have been followed. It goes as it is dropped.
    fn remove_as_followed(self) {
        let mut plan = self.plan;
        plan.when_dropped = WhenDropped::RemovedAsFollowed;
    }

    /// Removes the plan at once, as the window does once it has followed it.
    #[cfg(test)]
    pub fn remove_now(self) {
        self.remove_as_followed();
    }
}

/// What `repair_cut_short` did with a plan cut short: how many files it renamed and how many it
/// left, and the plan when it finished the renames, kept until the window has followed them.
pub struct Repaired {
    pub renamed: usize,
    pub left: usize,
    pub finished: Option<RenamesDone>,
}

impl Repaired {
    /// Returns the repair of a plan that renamed nothing, as a file of it was refused or could
    /// not be told, so that it is asked about again.
    fn left_alone() -> Repaired {
        Repaired {
            renamed: 0,
            left: 1,
            finished: None,
        }
    }
}

/// The proof that a name is the old name of a step of a plan that was written down before the
/// step, whose records judge the file: the hidden name that a swap's own step gave a file, which
/// its second half takes it from (`Journal::rename_step`), a step that the plan did itself and
/// undoes (`Journal::undo_steps`), or one put right or undone from the records of a plan that
/// the start read under its lock (`CutShort`, `repair_step`). Only this module makes one, so no
/// other module can give a user's file as a step of a plan (`Checked::step_of_a_plan`).
pub(crate) struct PlanStep<'a>(&'a Path);

impl<'a> PlanStep<'a> {
    /// Returns the old name of the step.
    pub(crate) fn path(&self) -> &'a Path {
        self.0
    }
}

/// The proof that a name is the hidden name that a delete for good, or Save As, put a sidecar
/// aside at, as its log notes it (an `aside` record), for the start that puts it right
/// (`give_back_from_hiding`, `sidecars_back_from_hiding`), or that a Rename Folder to another
/// case of the name put its folder at (a `via` record, `finished_through`). Only this module
/// makes one, so no other module can give a user's file as a sidecar put aside
/// (`Checked::noted_aside`).
pub(crate) struct NotedAside<'a>(&'a Path);

impl<'a> NotedAside<'a> {
    /// Returns the hidden name.
    pub(crate) fn path(&self) -> &'a Path {
        self.0
    }
}

/// The log of a Move while it runs, a job log (`JobLog`) in `jobs/`: a `step` record for each
/// file, with its old and new name and its fingerprint, on disk before the file goes. The
/// marks and collections follow the files only once the Move has ended, so Glimt killed halfway
/// (a logout's SIGKILL, Ctrl+C, a third close) left the marks and stars of every file that went
/// under the old names. The log is removed once they have followed (`remove_once_followed`).
/// Left on disk by a kill, it is found at the next start (`move_jobs_cut_short`). It is locked
/// while in use, so the start of another window leaves it alone.
pub struct MoveLog {
    log: JobLog,
    /// The number of steps written down so far, which is the number of the next.
    steps: usize,
    /// Whether the log was found at the start, left by a Glimt that was killed.
    is_found_at_start: bool,
    /// The folders that the files go to, each with a `folder` record before its first step.
    folders: HashSet<PathBuf>,
    /// The steps of the last batch written down (`note_ahead`), each new name by its old name,
    /// by which a failure of one of them is judged (`note_step_failed`).
    ahead: HashMap<PathBuf, PathBuf>,
    /// The first write of the log that failed, on a full disk say. The log takes no more steps
    /// after it, and the Move goes on without them.
    failure: Option<std::io::Error>,
}

impl MoveLog {
    /// Writes down a batch of steps, each file's old name, its new name and the fingerprint it
    /// goes with, before the first of them goes, in one write that is synced before this
    /// returns. A power cut then never keeps a step whose line it lost: a rename lasts once its
    /// folder is synced, which the Move does at its end and a move to another disk after each
    /// copy, and the disk may write it sooner on its own. Before, the lines were not synced, and
    /// a power cut could leave a file at its new name and its marks at its old one. A line of a
    /// file that then stays (refused, failed, or not reached after a Stop) is passed over by the
    /// next start, which finds the file at its old name as the line knows it
    /// (`job_decisions::moves_that_went`). A write that fails is kept for `take_failure`, and
    /// the files go all the same: a Move is how a full disk is cleared, and without their steps a
    /// kill only leaves the files' marks behind, as before there was a log.
    pub fn note_ahead<'a>(
        &mut self,
        steps: impl IntoIterator<Item = (&'a Path, &'a Path, Option<FileFingerprint>)>,
    ) {
        self.ahead.clear();
        if self.is_found_at_start || self.failure.is_some() {
            return;
        }
        let (mut records, mut ahead) = (Vec::new(), HashMap::new());
        for (from, to, fingerprint) in steps {
            // The folder it leaves is noted too, so that a start can tell a file at its old name
            // on another card at the same path from the one that stayed
            // (`job_decisions::moves_that_went`).
            for path in [from, to] {
                let folder = path.parent().unwrap_or(Path::new("/"));
                if self.folders.insert(folder.to_path_buf()) {
                    records.extend(folder_record(folder));
                }
            }
            records.push(Record::Step {
                number: self.steps,
                from: from.to_path_buf(),
                to: Some(to.to_path_buf()),
                fingerprint,
            });
            self.steps += 1;
            ahead.insert(from.to_path_buf(), to.to_path_buf());
        }
        match self.log.add_records_synced(&records) {
            Ok(()) => self.ahead = ahead,
            Err(e) => self.failure = Some(e),
        }
    }

    /// Writes down the step of the file `from` to `to` alone, with the fingerprint the file has
    /// now, as a batch of one (`note_ahead`). It is the tests' helper, for a log they make by
    /// hand.
    #[cfg(test)]
    pub fn note_in_a_test(&mut self, from: &Path, to: &Path) {
        self.note_ahead([(from, to, crate::files::file_io::fingerprint(from))]);
    }

    /// Notes that the step of the file at `from`, written down in the last batch, failed as
    /// `failed`, forward or back when the file was put back from the step's new name. The step
    /// judged itself where it was made (`file_io::Stepped`). When it may have been done, or the
    /// log has no line of it, the log stays for the next start, which makes the marks follow when
    /// the file is at its new name with its fingerprint. The step counts as not done here, so its
    /// marks stay at the old name.
    pub fn note_step_failed(&mut self, from: &Path, failed: StepFailed) {
        match (self.ahead.contains_key(from), failed) {
            (false, _) | (true, StepFailed::MayHaveBeenDone) => self.log.keep_for_the_next_start(),
            (true, StepFailed::SurelyNot) => {}
        }
    }

    /// Keeps the log for the next start, as the job cannot tell where a file and its sidecars
    /// are: the work of one of them broke (a panic) somewhere among its steps.
    pub fn keep_for_the_next_start(&mut self) {
        self.log.keep_for_the_next_start();
    }

    /// Returns the first write of the log that failed, and `None` when every one worked.
    pub fn take_failure(&mut self) -> Option<std::io::Error> {
        self.failure.take()
    }

    /// Returns a log at `path` that refuses every write, as on a full disk.
    #[cfg(test)]
    pub fn refusing_writes(path: &Path) -> MoveLog {
        std::fs::write(path, b"").unwrap();
        MoveLog {
            log: JobLog::found(JobLogPath::in_a_test(path), File::open(path).unwrap()),
            steps: 0,
            is_found_at_start: false,
            folders: HashSet::new(),
            ahead: HashMap::new(),
            failure: None,
        }
    }

    /// Whether the log was found at the start, left by a Glimt that was killed during its Move.
    pub fn is_found_at_start(&self) -> bool {
        self.is_found_at_start
    }

    /// Removes the log once the marks and collections have followed its files. The window sent
    /// their edits before, to the thread of Glimt's own files and to that of the user's folders,
    /// and the log goes after both. A log that is dropped instead stays on disk, and the next
    /// start makes them follow.
    pub fn remove_once_followed(self) {
        remove_after_the_writes(self.log);
    }
}

/// The log of an Undo from the trash while it runs, a job log (`JobLog`) in `jobs/` of the kind
/// "undo-trash". A Move to Trash takes the files' marks and stars out of the marks file, and the
/// Undo holds them, with the files' places in the collection shown, only in memory until the
/// files are back. So before the first file comes back, the log holds, synced, a `step` record
/// for each file or folder put back and for each file in such a folder that had marks or a
/// place, with its `marks` and `place` records. Before the first of them comes back, one synced
/// write adds a `written` record for each file or folder, with the fingerprint it has in the
/// trash, which the rename keeps, and a `trashed-sidecar` record for each sidecar that comes
/// back with a file, by its file in the trash (`note_ahead`). A `done` record follows, unsynced,
/// once each is back. The next start after a kill gives the marks and places back to each file
/// whose step, or whose folder's step, is done, or has a file with that fingerprint at its path,
/// and takes each such file's sidecar left in the trash back beside it (`back_from_the_trash`).
pub struct UndoTrashLog {
    log: JobLog,
    /// The number of the step of each file or folder put back.
    steps: HashMap<PathBuf, usize>,
    /// The first write of the log that failed. The Undo goes on without the later records.
    failure: Option<std::io::Error>,
}

impl UndoTrashLog {
    /// Writes down the fingerprints of the files and folders that the Undo is about to put
    /// back (`note_ahead`), or that one of them is back.
    pub fn note(&mut self, step: crate::files::trash::Restoring) {
        use crate::files::trash::Restoring;
        let path = match step {
            Restoring::Ahead(coming, sidecars) => return self.note_ahead(coming, sidecars),
            // Its fingerprint was written down ahead, with the others' (`Restoring::Ahead`).
            Restoring::Coming(..) => return,
            Restoring::Back(path) => path,
            // The step judged itself where it was made. The log stays too when it holds no
            // record of either name.
            Restoring::Failed(source, destination, failed) => {
                let has_step = [source, destination]
                    .into_iter()
                    .any(|path| self.steps.contains_key(path));
                match (has_step, failed) {
                    (false, _) | (true, StepFailed::MayHaveBeenDone) => {
                        self.log.keep_for_the_next_start();
                    }
                    (true, StepFailed::SurelyNot) => {}
                }
                return;
            }
        };
        let Some(&number) = self.steps.get(path).filter(|_| self.failure.is_none()) else {
            return;
        };
        self.failure = self.log.add_records(&[Record::Done(number)]).err();
    }

    /// Writes down the fingerprint that each file or folder of `coming` has in the trash, before
    /// the first of them comes back, in one write that is synced before it returns, as a Move
    /// writes its steps ahead (`MoveLog::note_ahead`). A power cut then never keeps a rename out
    /// of the trash while it loses the line by which the next start knows the file at its name
    /// as the one put back (`job_decisions::back_from_the_trash`). Before, each line was written
    /// unsynced right before its rename, and such a power cut lost the marks and stars of the
    /// file. Each of the `sidecars` is written down in the same write, by its file in the trash,
    /// so that a start after a kill between a file and its sidecar takes the sidecar back beside
    /// the file. Before, it stayed in the trash.
    fn note_ahead(
        &mut self,
        coming: &[(PathBuf, Option<FileFingerprint>)],
        sidecars: &[crate::files::trash::SidecarComing],
    ) {
        if self.failure.is_some() {
            return;
        }
        let written = (coming.iter()).filter_map(|(path, fingerprint)| {
            Some(Record::Written {
                number: *self.steps.get(path)?,
                fingerprint: (*fingerprint)?,
            })
        });
        let trashed = (sidecars.iter()).filter_map(|side| {
            Some(Record::TrashedSidecar {
                number: *self.steps.get(&side.file)?,
                sidecar: side.sidecar.clone(),
                in_trash: side.in_trash.clone(),
                fingerprint: side.fingerprint,
            })
        });
        let records: Vec<Record> = written.chain(trashed).collect();
        if !records.is_empty() {
            self.failure = self.log.add_records_synced(&records).err();
        }
    }

    /// Returns the first write of the log that failed, and `None` when every one worked.
    pub fn take_failure(&mut self) -> Option<std::io::Error> {
        self.failure.take()
    }

    /// Returns the log, to be removed once the marks and places have been written
    /// (`remove_once_written`). The window gives the marks and places back to the files
    /// `given_back` and to those in them. When the log stays for the next start, because a step
    /// could not tell what it did, it is written anew without their steps.
    pub fn into_log(mut self, given_back: &[PathBuf]) -> JobLog {
        self.log.note_steps_applied(given_back);
        self.log
    }
}

/// The log of a Delete or a Move to Trash while it runs, a job log (`JobLog`) in `jobs/` of the
/// kind "delete" or "trash": a `step` record for each file, with its fingerprint, written down
/// before the file goes, and a `done` record once it went. The marks and stars of the files
/// that went are forgotten only once the job has ended, so Glimt killed halfway left them at the
/// names of files that are gone, where the next file of that name showed them. The log is
/// removed once they are forgotten (`remove_once_forgotten`). Left on disk by a kill, it is
/// found at the next start (`jobs_cut_short`). It is locked while in use, so the start of
/// another window leaves it alone.
pub struct DeleteLog {
    log: JobLog,
    /// The kind of the log's job, "delete" or "trash".
    job: &'static str,
    /// The number of each file written down, by which its later records name it.
    steps: HashMap<PathBuf, usize>,
    /// The folders of the files written down so far, each with a `folder` record before the
    /// first step in it.
    folders: HashSet<PathBuf>,
    /// The first write of the log that failed, on a full disk say. The log takes no more records
    /// after it, and the delete goes on without them, as a Move does without its log.
    failure: Option<std::io::Error>,
    /// Whether the log stays on disk for a later start: it names a file that the start could not
    /// tell went or stayed, or a sidecar that may still be under its hidden name.
    has_names_left: bool,
    /// For a log found at the start, the log that is written in its place when it stays for a
    /// later start: the folder of the job logs, the times of the log, which the new one keeps,
    /// and the records of the steps left. A later start then does not look again at every file
    /// that this one could tell about.
    written_anew: Option<(PathBuf, LogTimes, Vec<Record>)>,
}

impl DeleteLog {
    /// Notes that the delete of `from` failed as `failed`, which the step judged where it was
    /// made (`file_io::Stepped`), so that the log stays for the next start when the delete may
    /// have been done. It stays too when the log has no step of `from`, as then no record tells
    /// which name the step took.
    pub fn note_step_failed(&mut self, from: &Path, failed: StepFailed) {
        match (self.steps.contains_key(from), failed) {
            (false, _) | (true, StepFailed::MayHaveBeenDone) => self.log.keep_for_the_next_start(),
            (true, StepFailed::SurelyNot) => {}
        }
    }

    /// Keeps the log for the next start, as the job cannot tell whether a file went.
    pub fn keep_for_the_next_start(&mut self) {
        self.log.keep_for_the_next_start();
    }

    /// Writes down that the files `paths` go, each with its fingerprint, in one write that is
    /// synced before the first of them goes. A delete does this for each of its chunks
    /// (`file_ops::delete_in_chunks`). A power cut then never keeps a file's delete or its move
    /// into the trash while it loses the file's line: the disk may write the change of names
    /// sooner than the log. Before, the lines were not synced, and such a power cut left the
    /// marks and stars of a file gone at its name, where the next file of that name showed them.
    /// A line of a file that then stays is passed over by the next start, which finds the file
    /// at its name as the line knows it (`job_decisions::sort_deleted`). A write that fails is
    /// kept for `take_failure`, and the files go all the same: a delete is how a full disk is
    /// cleared.
    pub fn note(&mut self, paths: &[PathBuf]) {
        let mut steps = Vec::new();
        for path in paths {
            let folder = path.parent().unwrap_or(Path::new("/"));
            if self.folders.insert(folder.to_path_buf()) {
                steps.extend(folder_record(folder));
            }
            let number = self.steps.len();
            self.steps.insert(path.clone(), number);
            steps.push(Record::Step {
                number,
                from: path.clone(),
                to: None,
                fingerprint: crate::files::file_io::fingerprint(path),
            });
        }
        self.add(&steps, true);
    }

    /// Writes down that the files `paths`, which the log names, are gone. It is not synced: a
    /// power cut that loses it leaves a step without `done`, which the next starts read as a
    /// delete that may not have happened (`put_right_a_delete`).
    pub fn note_done(&mut self, paths: &[PathBuf]) {
        let done: Vec<Record> = (paths.iter())
            .filter_map(|path| self.steps.get(path))
            .map(|number| Record::Done(*number))
            .collect();
        self.add(&done, false);
    }

    /// Writes down, before it is done, that a delete for good puts the sidecars of the file
    /// `photo`, which the log names, aside under hidden names, given as pairs
    /// `(sidecar, hidden)`. Glimt killed before the delete deleted them or took them back left
    /// them under those names, which nothing else finds, and the photo, if still there, without
    /// its keywords, comment and alt text. The next start puts them right
    /// (`sidecars_back_from_hiding`). The records are synced, with the steps before them, as the
    /// rename that puts a sidecar aside is made lasting before the photo goes, and a power cut
    /// could otherwise leave the sidecar hidden with no note of it on disk.
    pub fn note_aside(&mut self, photo: &Path, aside: &[(PathBuf, PathBuf)]) {
        let Some(&number) = self.steps.get(photo) else {
            return;
        };
        let records: Vec<Record> = (aside.iter())
            .map(|(sidecar, hidden)| Record::Aside {
                number,
                sidecar: sidecar.clone(),
                hidden: hidden.clone(),
            })
            .collect();
        if !records.is_empty() {
            self.add(&records, true);
        }
    }

    /// Adds `records` to the log, synced when `is_synced`, unless a write failed before.
    fn add(&mut self, records: &[Record], is_synced: bool) {
        if self.failure.is_some() || records.is_empty() {
            return;
        }
        let added = match is_synced {
            true => self.log.add_records_synced(records),
            false => self.log.add_records(records),
        };
        #[cfg(test)]
        if is_synced && added.is_ok() {
            let path = self.log.path().to_path_buf();
            LOG_FILES_SYNCED.with_borrow_mut(|synced| synced.push(path));
        }
        self.failure = added.err();
    }

    /// Returns the first write of the log that failed, and `None` when every one worked.
    pub fn take_failure(&mut self) -> Option<std::io::Error> {
        self.failure.take()
    }

    /// Keeps the log on disk after the job for a later start, because a sidecar of `photo`, a
    /// photo that stays, may still be under its hidden name. The rename that hides it or gives
    /// it back failed, and on a share that lost its answer it may have been done all the same.
    /// The next start gives it back when the photo is still there as the log knew it. The photo
    /// is written down as kept, synced, so that a later start does not take it for one that the
    /// delete deleted when the user has moved it away since, and does not delete its hidden
    /// sidecar. A write that fails is kept, as in `note`.
    pub fn keep_for_a_later_start(&mut self, photo: &Path) {
        self.keep_log_for_a_later_start();
        if let Some(&number) = self.steps.get(photo) {
            self.add(&[Record::Kept(number)], true);
        }
    }

    /// Writes down `photo`, which the log names, as kept, synced, without keeping the log after
    /// the job: its sidecars stay under their hidden names, and a start after a kill tells them
    /// rather than delete them. A write that fails is kept, as in `note`.
    pub fn note_kept(&mut self, photo: &Path) {
        if let Some(&number) = self.steps.get(photo) {
            self.add(&[Record::Kept(number)], true);
        }
    }

    /// Keeps the log on disk after the job for a later start, without writing down a photo as
    /// kept. A delete for good does this for a photo that it deleted when the look after the
    /// delete failed and the rename back of a sidecar failed too, so that the sidecar may still
    /// be hidden.
    pub fn keep_log_for_a_later_start(&mut self) {
        self.log.keep_for_the_next_start();
        self.has_names_left = true;
    }

    /// Removes the log once the marks and stars of its files that went are forgotten. The window
    /// sent their edit before, to the thread of Glimt's own files, and the log goes after it. A
    /// log that is dropped instead stays on disk, and the next start forgets them. A log found
    /// at the start that names a file the start could not tell about is written anew in
    /// `jobs/` with only those steps, and goes once the new one is on disk (`write_anew`).
    pub fn remove_once_forgotten(self) {
        if !self.has_names_left {
            remove_after_the_writes(self.log);
            return;
        }
        let (Some((dir, times, records)), job) = (self.written_anew, self.job) else {
            return;
        };
        let (path, file) = self.log.into_path_and_file();
        crate::files::file_io::write_later(move || {
            if let Err(e) = write_anew(&dir, job, times, &records, &path) {
                crate::files::file_io::save_failed(crate::tf!(
                    "{name}: {e}",
                    name = escaped_name(dir),
                    e
                ));
            }
            drop(file);
        });
    }
}

/// Makes a new job log in `dir` of a Move, or of the Undo of one, which a start reads the same
/// way, locked and with its header on disk.
pub fn start_move_log(dir: &Path) -> std::io::Result<MoveLog> {
    Ok(MoveLog {
        log: JobLog::start_new(dir, "move", &[])?,
        steps: 0,
        is_found_at_start: false,
        folders: HashSet::new(),
        ahead: HashMap::new(),
        failure: None,
    })
}

/// Makes a new job log in `dir` of a delete for good ("delete") or a Move to Trash ("trash"),
/// as `job` says, locked and with its header on disk, with the path of the `collection` shown,
/// so that the next start can take the files that went out of it when Glimt is killed during
/// the delete.
pub fn start_delete_log(
    dir: &Path,
    job: &'static str,
    collection: Option<&Path>,
) -> std::io::Result<DeleteLog> {
    let shown: Vec<Record> = collection
        .map(|c| Record::Shown(c.to_path_buf()))
        .into_iter()
        .collect();
    Ok(DeleteLog {
        log: JobLog::start_new(dir, job, &shown)?,
        job,
        steps: HashMap::new(),
        folders: HashSet::new(),
        failure: None,
        has_names_left: false,
        written_anew: None,
    })
}

/// Makes a new job log in `dir` of an Undo from the trash that puts `files` back, with the
/// `marks` and stars that the Move to Trash took from them, and the places in the `collection`
/// shown that it took them out of, `places`. Every record is on disk before this returns.
pub fn start_undo_trash_log(
    dir: &Path,
    files: &[PathBuf],
    marks: &[(PathBuf, (u8, u8))],
    collection: Option<(&Path, &[(usize, PathBuf)])>,
) -> std::io::Result<UndoTrashLog> {
    let mut records: Vec<Record> = (collection.iter())
        .map(|(c, _)| Record::Shown(c.to_path_buf()))
        .collect();
    let mut steps: HashMap<PathBuf, usize> = HashMap::new();
    let mut number_of = |path: &Path, records: &mut Vec<Record>| {
        let next = steps.len();
        let number = *steps.entry(path.to_path_buf()).or_insert(next);
        if number == next {
            records.push(Record::Step {
                number,
                from: path.to_path_buf(),
                to: None,
                fingerprint: None,
            });
        }
        number
    };
    let mut folders = HashSet::new();
    for file in files {
        let folder = file.parent().unwrap_or(Path::new("/"));
        if folders.insert(folder) {
            records.extend(folder_record(folder));
        }
        number_of(file, &mut records);
    }
    for (path, (bits, stars)) in marks {
        let number = number_of(path, &mut records);
        records.push(Record::Marks {
            number,
            bits: *bits,
            stars: *stars,
        });
    }
    for (index, path) in collection.into_iter().flat_map(|(_, places)| places) {
        let number = number_of(path, &mut records);
        records.push(Record::Place {
            number,
            index: *index,
        });
    }
    let put_back: HashSet<&PathBuf> = files.iter().collect();
    steps.retain(|path, _| put_back.contains(path));
    Ok(UndoTrashLog {
        log: JobLog::start_new(dir, "undo-trash", &records)?,
        steps,
        failure: None,
    })
}

/// Makes a new job log in `dir` of a Rename Folder of `folder` to `to` ("rename-folder"), or of
/// a Move Folder to Trash of it ("trash-folder", `to` is `None`), with the folder's device and
/// inode and the `collection` shown, and the hidden name `via` that a rename to another case of
/// the name goes through. Every record is on disk before this returns, so that the next start
/// after a kill can make the marks and collection entries of the files in the folder follow it,
/// or forget them (`folder_job_done`).
pub fn start_folder_log(
    dir: &Path,
    folder: &Path,
    to: Option<&Path>,
    collection: Option<&Path>,
    via: Option<&Path>,
) -> std::io::Result<JobLog> {
    let mut records: Vec<Record> = collection
        .map(|c| Record::Shown(c.to_path_buf()))
        .into_iter()
        .collect();
    // The folders that hold it before and after too, so that a start can tell them from an
    // empty mount point at their path (`job_decisions::is_gone`).
    let mut noted: Vec<&Path> = vec![folder];
    for path in std::iter::once(folder).chain(to) {
        noted.extend(path.parent().filter(|p| !noted.contains(p)));
    }
    records.extend(noted.into_iter().flat_map(folder_record));
    records.push(Record::Tree {
        from: folder.to_path_buf(),
        to: to.map(Path::to_path_buf),
    });
    records.extend(via.map(|hidden| Record::Via {
        hidden: hidden.to_path_buf(),
    }));
    let job = if to.is_some() {
        "rename-folder"
    } else {
        "trash-folder"
    };
    JobLog::start_new(dir, job, &records)
}

/// Returns what a Rename Folder or a Move Folder to Trash whose log says `records` had done when
/// Glimt was killed (`job_decisions::folder_done`). A folder that a kill left at the hidden name
/// of a `via` record is renamed on to its new name first (`finished_through`). The files of a
/// folder trashed leave the collection shown here. Returns `CannotTell` when a look cannot tell
/// or the write to the collection shown failed, so that the log stays for a later start.
fn folder_job_done(records: &[Record]) -> AtStart<JobDoneBeforeAKill> {
    let tree = records.iter().rev().find_map(|record| match record {
        Record::Tree { from, to } => Some((from.as_path(), to.as_deref())),
        _ => None,
    });
    let via = records.iter().rev().find_map(|record| match record {
        Record::Via { hidden } => Some(hidden.as_path()),
        _ => None,
    });
    if let (Some(hidden), Some((from, Some(to)))) = (via, tree)
        && is_left_at(hidden)?
    {
        return finished_through(hidden, from, to);
    }
    let paths: Vec<&Path> = (tree.into_iter())
        .flat_map(|(from, to)| std::iter::once(from).chain(to))
        .collect();
    // After a rename to another case of the name through `hidden`, which is gone now, the
    // listing tells which spelling the folder has (`job_decisions::folder_done`).
    let spelt = via
        .and(tree)
        .into_iter()
        .flat_map(|(from, to)| std::iter::once(from).chain(to));
    let obs = observe(folders_noted(records), &paths, &paths)
        .with_spellings(spelt, crate::files::file_io::names_in_folder);
    let done = job_decisions::folder_done(records, &obs).map_err(|_| CannotTell)?;
    Ok(match done {
        FolderDone::NothingToFollow => JobDoneBeforeAKill::NothingToFollow,
        FolderDone::Renamed(from, to) => JobDoneBeforeAKill::FolderRenamed(from, to),
        FolderDone::Trashed { folder, collection } => {
            forget_in_the_collection_shown(collection.as_deref(), std::slice::from_ref(&folder))?;
            JobDoneBeforeAKill::FolderTrashed(folder)
        }
    })
}

/// Returns whether something is at `hidden`, the name of a `via` record, where a kill between
/// the two renames of a Rename Folder to another case of its name left the folder.
fn is_left_at(hidden: &Path) -> AtStart<bool> {
    use crate::files::file_io::{Look, look_at};
    match look_at(hidden) {
        Look::There(..) => Ok(true),
        Look::Gone(_) => Ok(false),
        Look::CannotTell(..) => Err(CannotTell),
    }
}

/// Renames the folder at `hidden`, where a kill between the two renames of a Rename Folder to
/// another case of its name left it (`is_left_at`), on to `to`, or back to `from` when `to` is
/// taken. Returns what was done then, and `CannotTell` when both renames failed, so that the
/// log stays for a later start.
fn finished_through(hidden: &Path, from: &Path, to: &Path) -> AtStart<JobDoneBeforeAKill> {
    use crate::files::file_io::rename_never_over;
    let noted = || Checked::noted_aside(NotedAside(hidden));
    let (renamed, at, done) = match rename_never_over(noted(), to) {
        Stepped::Done(renamed) => (
            renamed,
            to,
            JobDoneBeforeAKill::FolderRenamed(from.into(), to.into()),
        ),
        Stepped::NotDone(e) if e.is_name_taken() => match rename_never_over(noted(), from) {
            Stepped::Done(back) => (back, from, JobDoneBeforeAKill::NothingToFollow),
            Stepped::NotDone(_) | Stepped::MaybeDone(_) => return Err(CannotTell),
        },
        Stepped::NotDone(_) | Stepped::MaybeDone(_) => return Err(CannotTell),
    };
    // The log goes once the marks have followed, so the name is on disk first.
    renamed.sync_folder_of(at).map_err(|_| CannotTell)?;
    Ok(done)
}

/// Removes the job log `log` once what the window sent before to the thread of the user's
/// folders and to that of Glimt's own files has been written. A log that is dropped instead
/// stays on disk, and the next start reads it again.
pub fn remove_once_written(log: JobLog) {
    remove_after_the_writes(log);
}

/// Returns what an Undo from the trash whose log says `records` had put back when Glimt was
/// killed (`job_decisions::back_from_the_trash`), each file with its marks and stars. The places
/// of those files in the collection shown are given back there first, and the sidecars that a
/// kill left in the trash come out beside their files. Returns `CannotTell` when a step's path
/// cannot be told, or the places cannot be written to the collection, so that the log stays for
/// a later start.
fn back_from_the_trash(records: &[Record]) -> AtStart<JobDoneBeforeAKill> {
    let steps: Vec<&Path> = (records.iter())
        .filter_map(|record| match record {
            Record::Step { from, .. } => Some(from.as_path()),
            _ => None,
        })
        .collect();
    // Only the steps with a fingerprint from the trash are looked at.
    let coming: Vec<&Path> = (records.iter())
        .filter_map(|record| match record {
            Record::Written { number, .. } => steps.get(*number).copied(),
            _ => None,
        })
        .collect();
    let trashed = (records.iter()).flat_map(|record| match record {
        Record::TrashedSidecar {
            sidecar, in_trash, ..
        } => vec![sidecar.as_path(), in_trash.as_path()],
        _ => Vec::new(),
    });
    let names: Vec<&Path> = coming.into_iter().chain(trashed).collect();
    let obs = observe(folders_noted(records), &names, &[]);
    let back = job_decisions::back_from_the_trash(records, &obs).map_err(|_| CannotTell)?;
    for (file, sidecar, in_trash) in &back.sidecars {
        let _lock = crate::metadata::xmp::lock_sidecars([file]);
        // The log goes all the same, as the sidecar stays in the trash, where the user finds it
        // by what is told.
        if let Some(error) = crate::files::trash::sidecar_back_from(sidecar, in_trash) {
            crate::files::file_io::save_failed(error);
        }
    }
    if let Some(collection) = back.collection.filter(|_| !back.places.is_empty())
        && !is_surely_gone(&collection)
    {
        let places = &back.places;
        let put_back = |all: &mut Vec<PathBuf>| crate::files::file_ops::put_back(all, places);
        if let Err(e) = crate::model::collections::edit_open_collection(&collection, put_back) {
            crate::files::file_io::save_failed(e);
            // The log stays, so that a later start gives the places back.
            return Err(CannotTell);
        }
    }
    Ok(JobDoneBeforeAKill::BackFromTrash(back.marks))
}

/// Removes the job log `log`, held locked, after the writes the window has sent
/// so far: to the thread of the user's folders (collections), and then to that of Glimt's own
/// files (marks). A log found at the start that no reader read surely has no proof that it may
/// go (`Sure`), and stays for a later start.
///
/// A log that stays for the next start, because a step could not tell what it did, is written
/// anew there instead, without the steps whose marks, stars and places the window applied
/// (`JobLog::note_steps_applied`). The next start would else give them again, over what the
/// user changed since, or to another file that took the name.
fn remove_after_the_writes(mut log: JobLog) {
    let sure = log.end_of_job();
    let applied = log.take_steps_applied();
    if sure.is_none() && applied.is_empty() {
        return;
    }
    let (path, file) = log.into_path_and_file();
    crate::files::file_io::write_later_in_user_folders(move || {
        // A log left behind is read again at every start, so a failure is told.
        crate::files::file_io::write_later(move || {
            match sure {
                Some(sure) => {
                    remove_job_log(&path, sure);
                }
                None => {
                    if let Err(e) = written_anew_without(&path, &applied) {
                        crate::files::file_io::save_failed(crate::tf!(
                            "{name}: {e}",
                            name = escaped_name(&*path),
                            e
                        ));
                    }
                }
            }
            drop(file);
        });
    });
}

/// Writes the job log at `path` anew beside it without the steps on the files `applied`, or in
/// folders among them, and then removes it. The new log keeps the time its job began, from
/// which a start looks in the trash. A kill in between leaves both, and the next start removes
/// the old one unread, as the new one names it (`jobs_cut_short`). The old log stays whole when
/// the new one cannot be written, and the error is returned.
fn written_anew_without(path: &JobLogPath, applied: &[PathBuf]) -> std::io::Result<()> {
    let crate::files::job_log::LogRead::Log {
        job,
        started,
        records,
        ..
    } = crate::files::job_log::read_job_log_without_lock(path)?
    else {
        return Err(std::io::Error::other("not a job log of this version"));
    };
    let dir = path.parent().unwrap_or(Path::new("/"));
    let mut left = records_without_steps(records, applied);
    // The `from-log` record comes last, so that a new log cut off by a kill while it is written
    // never names the old log, which then stays and is read again.
    left.push(Record::FromLog(path.to_path_buf()));
    let started = JobLog::start_anew(dir, job, &left, started);
    if let Some(sure) = Sure::of(&started) {
        remove_job_log(path, sure);
    }
    started.map(drop)
}

/// Returns `records` without the steps on the files `applied`, or in folders among them, and
/// without the records of those steps. The other steps are numbered anew in their order. An
/// `from-log` record is kept while its log is there, as the start may have failed to remove the
/// log it names, which would then be read again as a log of its own and give its marks and
/// places a second time. One whose log is surely gone is left out, so that a log written anew
/// again and again does not grow by one record each time (#302).
fn records_without_steps(records: Vec<Record>, applied: &[PathBuf]) -> Vec<Record> {
    let applied: HashSet<&Path> = applied.iter().map(PathBuf::as_path).collect();
    let mut new_numbers = HashMap::new();
    for record in &records {
        if let Record::Step { number, from, .. } = record
            && !from.ancestors().any(|a| applied.contains(a))
        {
            new_numbers.insert(*number, new_numbers.len());
        }
    }
    (records.into_iter())
        .filter(|record| !matches!(record, Record::FromLog(log) if is_surely_gone(log)))
        .filter_map(|mut record| {
            if let Some(number) = record.step_number_mut() {
                *number = *new_numbers.get(number)?;
            }
            Some(record)
        })
        .collect()
}

/// Gives `file`, one of a delete log's own, the time `time` that its delete wrote it last, on
/// disk.
fn keep_time(file: &File, time: std::time::SystemTime) -> std::io::Result<()> {
    #[allow(clippy::disallowed_methods)] // a delete log's own file, which keeps its delete's time
    file.set_modified(time)?;
    file.sync_all()
}

/// Returns the Move log `log` as a start found it and read it surely, as `sure` proves.
fn found_move_log(log: JobLog, sure: Sure) -> MoveLog {
    MoveLog {
        log: log.read_surely(sure),
        steps: 0,
        is_found_at_start: true,
        folders: HashSet::new(),
        ahead: HashMap::new(),
        failure: None,
    }
}

/// The job logs in `dir` that Glimt was killed during, which are those no running window holds
/// locked: the Moves (as `move_jobs_cut_short` gives them) and the deletes (as
/// `put_right_a_delete` gives them). A log in `dir` that another log there names in its
/// `from-log` record was written anew as that one, which a kill left beside it, and is removed
/// unread. So is a log of Glimt 0.92 or older that such a record names directly in one of the old
/// folders beside `dir` (`job_log::remove_old_log_written_anew`), with its lists, as Glimt 0.93
/// and 0.94 wrote it anew and a kill kept it. A path that such a record names anywhere else is no
/// log, and nothing is done to it: the folders of Glimt 0.92 and older are no longer read
/// (`job_log::clear_old_log_folders`).
///
/// Before it looks at any of the logs, it gives `hold` the names that they hold
/// (`names_held`), so that the window holds them back while it looks, which on a share that
/// stopped answering takes as long as the share does. A photo renamed at its new name meanwhile
/// would leave its marks at its old name. Returns also the plans of Rename Many whose renames are
/// all done, which the window follows (`RenamesDone`), and the names that the logs which stay for
/// a later start still hold, which the window holds back for the rest of the session: every name
/// of a log it kept as it was, and the names left in a delete's log written anew, also one whose
/// photo it found gone for the first time (`LogAfterTheStart`).
pub fn jobs_cut_short_holding_their_names(
    dir: &JobsFolder,
    hold: impl FnOnce(Vec<PathBuf>),
) -> (JobsCutShort, Vec<RenamesDone>, Vec<PathBuf>) {
    // A log of a kind that `read_at_start` has no reader for is not found here: it is kept on
    // disk and told by `logs_left_by_a_kill`.
    let found = crate::files::job_log::logs_left_by_a_kill(dir);
    let names: Vec<Vec<PathBuf>> = (found.iter())
        .map(|found| names_held(&found.records))
        .collect();
    hold(names.concat());
    let written_anew: HashSet<PathBuf> = (found.iter())
        .flat_map(|found| &found.records)
        .filter_map(|record| match record {
            Record::FromLog(path) => Some(path.clone()),
            _ => None,
        })
        .collect();
    for path in &written_anew {
        crate::files::job_log::remove_old_log_written_anew(dir, path);
    }
    let (mut moves, mut deletes, mut others) = (Vec::new(), Vec::new(), Vec::new());
    let mut renamed = Vec::new();
    // The names that the logs which stay for a later start still hold, and whether this start
    // could not tell what the job of any of them had done.
    let (mut kept, mut is_any_kept) = (Vec::new(), false);
    for (found, names) in found.into_iter().zip(names) {
        if let Some(sure) = Sure::of(&is_named_anew(&written_anew, found.log.path())) {
            remove_job_log(found.log.path(), sure);
            continue;
        }
        let left = match found.read_as {
            ReadAtStart::Move => match move_job_cut_short(found) {
                Some(done) => {
                    moves.push(done);
                    LogAfterTheStart::Done
                }
                None => LogAfterTheStart::Kept(names),
            },
            ReadAtStart::Delete => {
                let times = found.times();
                let records = delete_records(found.job, &found.records);
                let jobs = dir.to_path_buf();
                let (log, gone, left) = put_right_a_delete(found.log, records, times, jobs);
                deletes.push((log, gone));
                left
            }
            ReadAtStart::UndoTrash => {
                // A log whose files cannot be looked at now stays for a later start.
                let done = back_from_the_trash(&found.records);
                if let (Some(sure), Ok(done)) = (Sure::of(&done), done) {
                    others.push((found.log.read_surely(sure), done));
                    LogAfterTheStart::Done
                } else {
                    LogAfterTheStart::Kept(names)
                }
            }
            ReadAtStart::Folder => {
                // A log whose folder cannot be looked at now stays for a later start.
                let done = folder_job_done(&found.records);
                if let (Some(sure), Ok(done)) = (Sure::of(&done), done) {
                    others.push((found.log.read_surely(sure), done));
                    LogAfterTheStart::Done
                } else {
                    LogAfterTheStart::Kept(names)
                }
            }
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
            LogAfterTheStart::FoundGone(names) => kept.extend(names),
            LogAfterTheStart::Kept(names) => {
                kept.extend(names);
                is_any_kept = true;
            }
        }
    }
    // A log kept without a word would stay for ever unseen, as on a card that the start can
    // never tell, with the marks of its files at their old names.
    if is_any_kept {
        crate::files::file_io::save_failed(crate::tf!(
            "{folder} holds logs of jobs that Glimt stopped during, which this start could not finish yet. They are kept, with the marks and stars of their files, for a later start.",
            folder = escaped_name(&**dir)
        ));
    }
    ((moves, deletes, others), renamed, kept)
}

/// The job logs in `dir` that Glimt was killed during, as `jobs_cut_short_holding_their_names`
/// finds them, with their names held by nothing.
#[cfg(test)]
pub fn jobs_cut_short(dir: &Path) -> JobsCutShort {
    jobs_cut_short_holding_their_names(&JobsFolder::in_a_test(dir), |_| {}).0
}

/// The plans of Rename Many in the folder `dir` of a test's job logs whose renames are all done,
/// as `jobs_cut_short_holding_their_names` finds them.
#[cfg(test)]
pub fn renames_done_in(dir: &Path) -> Vec<RenamesDone> {
    jobs_cut_short_holding_their_names(&JobsFolder::in_a_test(dir), |_| {}).1
}

/// Returns the plan of Rename Many `found`, held locked, when its renames are all done
/// (`job_decisions::renames_are_done`): ended by its job, or by a start's Finish, and kept until
/// the window had followed them, which a kill cut short. A sidecar written at another name of a
/// photo goes to the photo's new name first, as after a Finish
/// (`unplanned_sidecars_follow_their_photos`). A plan whose names were answered for is followed
/// as `left_plan_found` says, and kept when it cannot be. A plan that cannot be read as one (a
/// step with no new name) is kept and told by its file, as `cut_short_plans` cannot ask about
/// it. Any other plan, also one whose names cannot be told now, is let go of here and asked
/// about (`cut_short_plans`).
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

/// Returns the plan of Rename Many `found`, of the renames `moves` whose names the user left as
/// they are after its first `left` steps (a `left` record), held locked, to be followed again:
/// the answer was given, and a kill came before the window had followed it. The files followed
/// are those that may be at the names left, as when the names were left (`followed_when_left`),
/// with `known`, the fingerprints of the steps' photos. Returns `None` for one whose names cannot
/// be told now, as on a card not mounted, which stays for a later start.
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

/// Returns the count of a `left` record of the `records` of a plan of Rename Many: the steps
/// after which the names were left as they are. Returns `None` for a plan without one.
fn left_after(records: &[Record]) -> Option<usize> {
    (records.iter()).find_map(|record| match record {
        Record::Left(count) => Some(*count),
        _ => None,
    })
}

/// Returns whether a plan of Rename Many, of the `records`, holds the marks at its old names
/// that a follow of it starts from (`marks` records), so that a second follow after a kill
/// gives the same marks. A plan of Glimt 0.114 and older holds none: followed twice, a swap's
/// marks would go back to the other photo, so it is asked about as one cut short, as that
/// Glimt did, and a Finish writes them (`finished_plan`). Without marks built in, no marks
/// follow, and every plan holds what it needs.
fn holds_the_marks_it_follows_from(records: &[Record]) -> bool {
    !cfg!(feature = "marks") || (records.iter()).any(|r| matches!(r, Record::Marks { .. }))
}

/// Returns the names of the user's files and folders that the `records` of a job log name: the
/// old and the new name of each step, and of each folder renamed or trashed.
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

/// Returns how the start reads a job log of the kind `job`, and `None` for a kind it has no
/// reader for. `every_job_kind_is_read_at_start` fails when a kind of `JOB_KINDS` has none.
pub(crate) fn read_at_start(job: &str) -> Option<ReadAtStart> {
    match job {
        "move" => Some(ReadAtStart::Move),
        "delete" | "trash" => Some(ReadAtStart::Delete),
        "undo-trash" => Some(ReadAtStart::UndoTrash),
        "rename-folder" | "trash-folder" => Some(ReadAtStart::Folder),
        "rename" => Some(ReadAtStart::Rename),
        _ => None,
    }
}

/// The job logs in `dir` of Moves, and of Undos of Moves, that Glimt was killed during, as
/// `jobs_cut_short` finds them.
#[cfg(test)]
pub fn move_jobs_cut_short(dir: &Path) -> Vec<(MoveLog, Moves)> {
    jobs_cut_short(dir).0
}

/// The job logs in `dir` of deletes that Glimt was killed during, as `jobs_cut_short` finds
/// them.
#[cfg(test)]
pub fn delete_jobs_cut_short(dir: &Path) -> Vec<(DeleteLog, Vec<PathBuf>)> {
    jobs_cut_short(dir).1
}

/// Returns the Move's log `found`, with the files that went: each step whose new name holds
/// the file with the step's fingerprint (`job_decisions::moves_that_went`). A sidecar that the
/// kill left at a file's old name is moved to the file (`sidecars_follow_the_files_that_went`),
/// unless another file is at that name now, whose own it may be (`sidecars_that_follow`).
/// Returns `None` when the start cannot tell, and the log stays.
fn move_job_cut_short(found: crate::files::job_log::FoundLog) -> Option<(MoveLog, Moves)> {
    let (pairs, known): (Moves, Vec<Option<FileFingerprint>>) = (found.records.iter())
        .filter_map(|record| match record {
            Record::Step {
                from,
                to: Some(to),
                fingerprint,
                ..
            } => Some(((from.clone(), to.clone()), *fingerprint)),
            _ => None,
        })
        .unzip();
    let names: Vec<&Path> = (pairs.iter())
        .flat_map(|(from, to)| [from.as_path(), to.as_path()])
        .collect();
    let obs = observe(folders_noted(&found.records), &names, &[]);
    let (went, tells) = job_decisions::moves_that_went(&pairs, &known, &obs);
    tell(&tells);
    let sure = Sure::of(&went)?;
    let went = went.ok()?;
    sidecars_follow_the_files_that_went(&job_decisions::sidecars_that_follow(&went, &obs));
    Some((found_move_log(found.log, sure), went))
}

/// Tells the user each of `tells`, which a start's decision gave, as a failed write.
fn tell(tells: &[Tell]) {
    use crate::files::file_io::{changed_meanwhile, gone_meanwhile, save_failed};
    for told in tells {
        let text = match told {
            Tell::ChangedAtNewName(path) | Tell::AnotherFileAtOldName(path) => crate::tf!(
                "{name}: {e}",
                name = escaped_name(path),
                e = changed_meanwhile()
            ),
            Tell::GoneFromNewName(to) => {
                crate::tf!("{name}: {e}", name = escaped_name(to), e = gone_meanwhile())
            }
            Tell::FoundGone(photo) => crate::tf!(
                "{photo} was being deleted for good when Glimt stopped. It is gone, but its marks and stars, and any sidecar put aside under a hidden name beside it, are kept until the next start.",
                photo = escaped_name(photo)
            ),
            Tell::StillGone(photo) => crate::tf!(
                "{photo} is still gone, so its delete is finished: its marks and stars are forgotten, and its sidecar put aside is deleted.",
                photo = escaped_name(photo)
            ),
            Tell::ThereAgain(photo) => crate::tf!(
                "{photo} is there again, so it keeps its marks and stars, and its sidecar put aside gets its name back.",
                photo = escaped_name(photo)
            ),
        };
        save_failed(text);
    }
}

/// Returns whether a job log in `written_anew` names the log at `path` in its `from-log` record:
/// it was written anew as that one, whole, before it named it, so it may go unread.
fn is_named_anew(written_anew: &HashSet<PathBuf>, path: &Path) -> AtStart<()> {
    written_anew.contains(path).then_some(()).ok_or(CannotTell)
}

/// Puts right the delete whose log `log` says `records`, found at the start, begun and last written
/// at `times`. Returns the log, held locked until it is removed or written anew in `jobs`, with the
/// files whose marks and stars are to be forgotten: those whose name is surely not there any more
/// in a folder that surely is (`job_decisions::sort_deleted`). Returns also what the start left of
/// the log (`LogAfterTheStart`): done with it, kept for a photo found gone for the first time,
/// which is told on its own, or kept for a name that this start could not tell about. A log kept
/// comes with the names it still holds, which are those of the steps left in the log written anew.
///
/// A file that had not gone yet is still at its name, and keeps them. A file still there as
/// the log knew it takes back its sidecars, from a hidden name that a delete for good put them
/// aside under (`sidecars_back_from_hiding`) and from the trash (`sidecars_back_from_the_trash`).
/// A sidecar put aside of a file that went goes too. A photo that the delete kept
/// (`DeleteLog::keep_for_a_later_start`) never counts as one that went, because the user may
/// have moved it away after the delete.
///
/// A delete for good whose step has no `done` may have been cut by the kill before its photo
/// went or after. When its photo is surely gone, the start that first finds it keeps its marks,
/// its hidden sidecar and the log, writes down that it found it (`found`), and tells once. A
/// later start finishes the step: when the photo is still surely gone, its marks are forgotten
/// and its hidden sidecar deleted, and when it is there, it takes its sidecar back. Each is told
/// once. A look that fails keeps everything for the next start.
fn put_right_a_delete(
    log: JobLog,
    records: DeleteRecords,
    times: LogTimes,
    jobs: PathBuf,
) -> (DeleteLog, Vec<PathBuf>, LogAfterTheStart) {
    let time = times.last_written();
    let r = &records;
    // A Move to Trash's photo is looked at with its sidecar of Glimt's own, which the trash may
    // have refused (`job_decisions::sort_deleted`).
    let sidecars: Vec<PathBuf> = match r.job {
        "trash" => (r.names.iter())
            .map(|name| crate::metadata::xmp::sidecar(name))
            .collect(),
        _ => Vec::new(),
    };
    let names: Vec<&Path> = (r.names.iter().chain(&sidecars))
        .map(PathBuf::as_path)
        .collect();
    let obs = observe(r.folders.clone(), &names, &[]);
    let written = (time.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()))
        .map(|d| (d.as_secs() as i64, i64::from(d.subsec_nanos())));
    let sorted = job_decisions::sort_deleted(r, &obs, written);
    tell(&sorted.tells);
    let DeleteSorted {
        mut gone,
        stayed,
        not_as_left,
        mut untold,
        found_now,
        taken_back,
        ..
    } = sorted;
    let (went, may_be_back) = photos_back_from_the_trash(&taken_back, times);
    gone.extend(went);
    untold.extend(may_be_back);
    // The files that went stay in the log while the collection cannot be written, so that a
    // later start takes them out of it.
    if forget_in_the_collection_shown(r.collection.as_deref(), &gone).is_err() {
        untold.extend(gone.iter().cloned());
    }
    // Before the trash is looked in, where a sidecar put aside is not.
    let (still_hidden, unseen) = sidecars_back_from_hiding(&r.aside, &gone, &stayed, &not_as_left);
    untold.extend(still_hidden.iter().chain(&unseen).cloned());
    // A log whose time cannot be read takes no sidecar back, as it cannot tell which went
    // after it.
    if let Some(latest) = time {
        sidecars_back_from_the_trash(&stayed, (times.began().time(), latest));
    }
    let kept: HashSet<&PathBuf> = r.kept.iter().chain(&still_hidden).collect();
    let found: HashSet<&PathBuf> = r.found.iter().chain(&found_now).collect();
    let records_left = steps_left(r, &untold, &kept, &found, log.path());
    // The names that the start decided are free: only those of the log written anew stay held.
    let held = names_held(&records_left);
    // Every photo found now is untold too, and stays in the log.
    let left = match (untold.len() > found_now.len(), found_now.is_empty()) {
        (true, _) => LogAfterTheStart::Kept(held),
        (false, false) => LogAfterTheStart::FoundGone(held),
        (false, true) => LogAfterTheStart::Done,
    };
    // A log whose every name the start could tell about goes once the marks are forgotten.
    let is_told = untold.is_empty().then_some(()).ok_or(CannotTell);
    let log = match Sure::of(&is_told) {
        Some(sure) => log.read_surely(sure),
        None => log,
    };
    let log = DeleteLog {
        log,
        job: r.job,
        steps: HashMap::new(),
        folders: HashSet::new(),
        failure: None,
        has_names_left: !untold.is_empty(),
        written_anew: Some((jobs, times, records_left)),
    };
    (log, gone, left)
}

/// Returns the records of the log written anew for the steps of `r` that are `untold`, numbered
/// anew: each step with its fingerprint, its sidecars put aside, and whether it is `kept`,
/// `done` or `found`. They come after the collection shown and before the `from-log` records:
/// those of `r`, and the one that names the log at `old`, which a kill may leave beside the new
/// one.
fn steps_left(
    r: &DeleteRecords,
    untold: &HashSet<PathBuf>,
    kept: &HashSet<&PathBuf>,
    found: &HashSet<&PathBuf>,
    old: &Path,
) -> Vec<Record> {
    let mut records: Vec<Record> = r
        .collection
        .clone()
        .map(Record::Shown)
        .into_iter()
        .collect();
    let left = (r.names.iter().zip(&r.known)).filter(|(name, _)| untold.contains(*name));
    let folders_left: HashSet<&Path> = left.clone().filter_map(|(n, _)| n.parent()).collect();
    for (path, noted) in &r.folders {
        if folders_left.contains(path.as_path()) {
            records.push(Record::Folder {
                path: path.clone(),
                device: noted.noted_device,
                inode: noted.noted_inode,
            });
            records.extend(noted.noted_volume.clone().map(|volume| Record::Volume {
                path: path.clone(),
                volume,
            }));
            records.extend(noted.noted_medium.clone().map(|medium| Record::Medium {
                path: path.clone(),
                medium,
            }));
            let place = noted.noted_in_file_system.clone();
            records.extend(place.map(|in_file_system| Record::InFileSystem {
                path: path.clone(),
                in_file_system,
            }));
        }
    }
    for (number, (name, known)) in left.enumerate() {
        records.push(Record::Step {
            number,
            from: name.clone(),
            to: None,
            fingerprint: *known,
        });
        for [_, sidecar, hidden] in r.aside.iter().filter(|[photo, ..]| photo == name) {
            records.push(Record::Aside {
                number,
                sidecar: sidecar.clone(),
                hidden: hidden.clone(),
            });
        }
        let marks = [
            (kept.contains(name), Record::Kept(number)),
            (r.done.contains(name), Record::Done(number)),
            (found.contains(name), Record::Found(number)),
        ];
        records.extend(marks.into_iter().filter(|(is, _)| *is).map(|(_, r)| r));
    }
    // The logs that the old log names stay named while they are there, as the start may have
    // failed to remove one, which would then be read again as a log of its own. One surely gone
    // is named no more, so a log that stays for many starts does not grow at each (#302).
    let still_there = (r.from_logs.iter()).filter(|log| !is_surely_gone(log));
    records.extend(still_there.cloned().map(Record::FromLog));
    // The `from-log` record of the old log comes last, so that a new log cut off by a kill while
    // it is written never names the old log, which then stays and is read again.
    records.push(Record::FromLog(old.to_path_buf()));
    records
}

/// Writes the log of a delete's steps left, `records`, anew in the folder of the job logs
/// `dir` as a job of kind `job`, with the times `times` of the log at `old` that it takes the
/// place of: the time its job began in its header, and its last write on disk, or now where
/// that could not be read. Then it removes the old one. A kill in between leaves both, and
/// the next start removes the old one unread, as the new one names it (`jobs_cut_short`).
fn write_anew(
    dir: &Path,
    job: &str,
    times: LogTimes,
    records: &[Record],
    old: &JobLogPath,
) -> std::io::Result<()> {
    let new = JobLog::start_anew(dir, job, records, times.began())?;
    let (_path, file) = new.into_path_and_file();
    // The old log goes only once the new one is whole on disk, with its time.
    let written = (times.last_written()).unwrap_or_else(std::time::SystemTime::now);
    let written = keep_time(&file, written);
    if let Some(sure) = Sure::of(&written) {
        remove_job_log(old, sure);
    }
    drop(file);
    written
}

/// Takes the files `gone` out of the `collection` that was shown during a delete, as the delete
/// would have at its end. A log without one, or of a Glimt before this
/// was written down, leaves the entries. So does a collection that is surely gone, as there is
/// nothing to take them out of. A failure to write it is told, and returns `CannotTell`, so
/// that the log stays for a later start.
fn forget_in_the_collection_shown(collection: Option<&Path>, gone: &[PathBuf]) -> AtStart<()> {
    let Some(collection) = collection else {
        return Ok(());
    };
    if gone.is_empty() || is_surely_gone(collection) {
        return Ok(());
    }
    let forgotten = crate::files::file_ops::forget_in_collection(Some(collection), gone);
    forgotten.map(drop).map_err(|e| {
        crate::files::file_io::save_failed(e);
        CannotTell
    })
}

/// Puts right each sidecar that a delete for good put aside under a hidden name, as its log
/// notes them, `noted`, as (photo, sidecar, hidden name) (`DeleteLog::note_aside`), when
/// Glimt was killed before the delete deleted it or took it back. It comes back beside its
/// photo, never over a file, when
/// the photo is among those that `stayed`: still there as the log's list knew it, by the same
/// look that takes a sidecar back from the trash. It is deleted when the photo is among those
/// `gone`, as the delete would have done. Any other stays hidden: a photo that cannot be told
/// about yet, whose log stays too, and a different file that took the photo's name since,
/// which must not get the keywords of the photo deleted. A photo that is not there as the
/// delete left it any more, among those `not_as_left`, keeps its sidecar hidden, and the hidden
/// name is told, once, as the log goes: a photo the delete kept and the user moved away since,
/// and a photo changed or written anew since. Only a hidden name that `file_io::tmp_path`
/// gives, beside the photo, is touched. A failure is told. Returns the photos whose sidecar may
/// still be hidden, as its rename back failed in a way that a later start may not meet, so that
/// the log stays for them. Returns too the photos, among those that went or are not as left,
/// whose hidden name could not be looked at, as on a share that stopped answering for a moment,
/// so that the log stays for a later start that can.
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
            // A look that failed is no answer. A photo that stayed is written down as kept, so
            // that a later start that finds it moved away does not delete its sidecar.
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
            // The sidecar put aside of a photo deleted, as the log notes it. One that may still
            // be there is told, and stays under its hidden name, which no file takes.
            let aside = Checked::noted_aside(NotedAside(hidden));
            (crate::files::file_io::remove_checked(aside).into_result())
                .map(drop)
                .map_err(|(e, _)| e)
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

/// Gives the sidecar `side` of `photo`, a photo that stayed, back its own name from the name
/// `hidden` that a delete for good put it aside under, never over a file. It is on disk before
/// the log goes, as a power cut would otherwise leave it hidden. A sidecar under both names,
/// which a share that linked it and lost the answer of the unlink leaves, loses its hidden name.
/// One whose own name another file has taken since, such as a sidecar written for the photo
/// after the delete, stays hidden, and both names are told. Returns whether the sidecar may
/// still be hidden after an error that a later start may not meet, such as a share that did not
/// answer (`Stepped::MaybeDone`), so that the log stays for it. A lasting refusal, such as a
/// disk mounted read-only, is told once with the hidden name, as every later start would only
/// tell it again until the user gives the sidecar back by hand. Each failure is told.
fn give_back_from_hiding(photo: &Path, side: &Path, hidden: &Path) -> bool {
    use crate::files::file_io::{rename_never_over, save_failed};
    let noted = || Checked::noted_aside(NotedAside(hidden));
    // The sidecar that the log notes put aside under a hidden name, given back.
    let given_back = match rename_never_over(noted(), side) {
        Stepped::Done(renamed) => renamed.sync_folder_of(side),
        // A second name of the sidecar, which `rename_step` takes away as Rename Many's does.
        Stepped::NotDone(e)
            if e.is_name_taken() && same_file_by_opening(hidden, side).is_some() =>
        {
            match rename_step(noted(), side) {
                Stepped::Done(renamed) => {
                    renamed.stands_alone(StandsAlone::SecondNameRemoved);
                    Ok(())
                }
                // A second name that may still be there is told, and the sidecar is under its
                // own name all the same.
                Stepped::NotDone(e) | Stepped::MaybeDone(e) => Err(std::io::Error::from(e)),
            }
        }
        Stepped::NotDone(e) if e.is_name_taken() => {
            save_failed(crate::tf!(
                "The name {sidecar} is taken by another file now, so the sidecar put aside stays under the hidden name {hidden}",
                sidecar = escaped_name(side),
                hidden = escaped_name(hidden)
            ));
            return false;
        }
        Stepped::NotDone(e) => {
            let e = may_be_hidden(e, photo, hidden);
            save_failed(crate::tf!("{name}: {e}", name = escaped_name(side), e));
            return false;
        }
        Stepped::MaybeDone(e) => {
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

/// Returns the error `e` of a rename that was to hide a sidecar of `photo` under the name
/// `hidden`, or to give it back its own name from there, with that hidden name in it. The error
/// may mean that the rename was done all the same, on a share that lost its answer, so the
/// sidecar may be under either name, and nothing guesses which.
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

/// Takes each photo of `taken_back`, given as (photo, sidecar), back out of the trash beside its
/// sidecar: a Move to Trash cut short by a kill moved the photo there while the trash refused the
/// sidecar, which stayed at its name. The Move to Trash takes it back so when no kill comes between
/// (`delete_steps::take_back_from_the_trash`). Only what went between the time the job began and
/// the log's last write, as `times` gives them, comes back. Returns the photos that did not come
/// back, which went: their marks are forgotten, as the trash could not be read or no longer holds
/// them, which is told. Returns apart from them the photos whose rename out of the trash failed and
/// may have been done (`trash::Restored::may_be_back`), which may be at either name, so that the
/// log keeps them for the next start, which looks again.
fn photos_back_from_the_trash(
    taken_back: &[(PathBuf, PathBuf)],
    times: LogTimes,
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let photos: Vec<PathBuf> = taken_back.iter().map(|(photo, _)| photo.clone()).collect();
    // The decision takes back none without the log's time.
    let Some(latest) = times.last_written().filter(|_| !photos.is_empty()) else {
        return (photos, Vec::new());
    };
    let _locks = crate::metadata::xmp::lock_sidecars(&photos);
    let trash_move = crate::files::trash::TrashMove {
        out_without_answer: Default::default(),
        files: photos.clone(),
        sidecars: Vec::new(),
        sidecars_left: taken_back.iter().map(|(_, side)| side.clone()).collect(),
        since: times.began().time(),
        marks: Default::default(),
        collection: None,
    };
    let trash_dirs = crate::files::trash::trash_dirs;
    let restored = crate::files::trash::restore_until(&trash_move, trash_dirs, latest);
    if let Some(error) = restored.error {
        crate::files::file_io::save_failed(error);
    }
    let may_be_back: Vec<PathBuf> = (restored.may_be_back.into_iter())
        .map(|(photo, _)| photo)
        .collect();
    let not_gone: HashSet<&PathBuf> = restored.back.iter().chain(&may_be_back).collect();
    let gone = (photos.iter())
        .filter(|p| !not_gone.contains(p))
        .cloned()
        .collect();
    (gone, may_be_back)
}

/// Takes back from the trash the sidecars of the files `stayed`, which a delete's log names and
/// which are still there as they were, when they went to the trash between the times `since`, when
/// the job began, and `latest`, when the log was last written. A Move to Trash sends each photo's
/// sidecars just before the photo, so Glimt killed between the two left the photo without its
/// keywords, comment and alt text. One trashed later is one the user trashed on purpose, also when
/// the log is read again at a start weeks later (`trash::restore_until`). Only a sidecar whose name
/// is surely free is looked for, and none comes back over a file. Adobe's sidecar comes back only
/// to a RAW file that owns it alone (`xmp::shares_its_adobe_stem`), by any name that the rule of
/// `xmp::is_adobe_sidecar_of` gives it, which the trash is read for. One that cannot come back is
/// told.
fn sidecars_back_from_the_trash(
    stayed: &[PathBuf],
    (since, latest): (std::time::SystemTime, std::time::SystemTime),
) {
    use crate::metadata::xmp;
    let mut names = xmp::AdobeNames::default();
    let raws: Vec<PathBuf> = (stayed.iter())
        .filter(|p| xmp::adobe_stem(p).is_some() && !xmp::shares_its_adobe_stem(p, &mut names))
        .cloned()
        .collect();
    let trash_dirs = crate::files::trash::trash_dirs;
    let adobe = crate::files::trash::adobe_sidecars_in_the_trash(&raws, trash_dirs);
    let sidecars: Vec<(PathBuf, PathBuf)> = (stayed.iter())
        .map(|p| (p.clone(), xmp::sidecar(p)))
        .chain(adobe)
        .filter(|(_, side)| is_surely_gone(side))
        .collect();
    if sidecars.is_empty() {
        return;
    }
    let _locks = xmp::lock_sidecars(stayed);
    let trash_move = crate::files::trash::TrashMove {
        out_without_answer: Default::default(),
        files: Vec::new(),
        sidecars,
        sidecars_left: Vec::new(),
        since,
        marks: Default::default(),
        collection: None,
    };
    let restored = crate::files::trash::restore_until(&trash_move, trash_dirs, latest);
    if let Some(error) = restored.error {
        crate::files::file_io::save_failed(error);
    }
}

/// Returns the `folder` record of `folder`, with its device and inode now, and `None` where the
/// look fails. The inode is 0, which no folder has, where its file system does not keep a
/// folder's inode across mounts (FAT, exFAT, `DiskFacts::inodes_last`) or its type is not known.
/// Then only the device is compared.
///
/// An `in-file-system` record follows where the folder is in its file system
/// (`place_in_file_system`), which tells it from an empty mount point at its path or above it.
///
/// A `volume` record follows it with the volume the folder is on (`volume_of`), on any file
/// system on a block device that has a name in /dev/disk/by-uuid (FAT, ext4, NTFS, ...), so that
/// a start can tell the card or stick from another one at the same path, and find it again under
/// another device number. A share, FUSE without a block device and tmpfs have no such name, get
/// no `volume` record, and are told by their device, as before. A `medium` record follows on a
/// block device whose medium is known (`medium_of`), which tells the card from another one in the
/// same reader also where no volume can be read, as in a Flatpak's sandbox.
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

/// Returns where `folder` is in its file system now (`file_io::path_in_file_system`), and
/// `None` where that is not known. A test gives it with `TEST_MOUNTS_SHOWING` instead.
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

/// Returns the medium in the block device `device` of `folder` now
/// (`file_io::medium_of_device`), and `None` where it is not known. A test gives it with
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

/// Returns the id of this boot (`file_io::boot_id`). A test's boot is `b007`.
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

/// Returns the volume that `folder`, on the device `device`, is on
/// (`file_io::volume_of_device`). A test gives it with `TEST_VOLUMES` instead, and gets `None`
/// for a folder it gave none. It waits for the disk.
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

/// Looks once at everything a start needs to decide about a log that noted the folders `noted`:
/// the `folders`, the folders of the `names` and the `names`, in the order of
/// `Observations::look`. The volumes are read once for the log, and a volume found is looked up
/// afresh for each folder (`VolumesNow::is_still_on_device`), so that a card swapped meanwhile
/// under the same device number is not taken for the one noted (#284). It waits for the disk.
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

/// Looks at the name `path`, not through a link. Only NotFound is `Gone`. A test can run
/// `BEFORE_THE_NAMES` before the first name is looked at.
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

/// Looks at the folder `folder`: whether it is surely gone, surely a folder, and its device and
/// inode with the disk on that device (`disk_now`), seen with the `volumes` read for the log.
/// `volumes` is `None` for a log that noted no folder, whose disk is never compared.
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

/// Returns what is seen now of the disk on the device `device` of `folder`: where the folder is
/// in its file system, the medium in the device, the volume that `volumes` (`None` when they
/// could not be read) name for it with a fresh look whether it is on the device still, and
/// whether the device is a block device. Only this function looks these up for a start
/// (`source_rules::one_rule_tells_the_folder_a_log_noted`).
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

/// Returns whether the device `device` of `folder` is a block device, a disk, card or stick,
/// whose number the next one in the same reader or port gets. A test gives a folder one with
/// `ON_A_BLOCK_DEVICE`.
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

/// Returns the device and the inode that `folder` has now, through a link: `None` when the look
/// fails, and `Some(None)` when its file system gives none.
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

/// Moves each sidecar that a Move killed between a photo and its sidecars left at the photo's
/// old name to the photo, for the files that `went`, as the Move would have. Otherwise the next
/// file of that old name would pick up the keywords. A sidecar never goes over one at the new
/// name (`xmp::follow`), and one that cannot follow is told as a failed write. The folders of
/// both names of each are synced before this returns, so before the move log can go: a power
/// cut after the log's removal would otherwise leave a sidecar at the old name with no log to
/// put it right (#337).
fn sidecars_follow_the_files_that_went(went: &[(PathBuf, PathBuf)]) {
    use crate::metadata::xmp;
    let moving: std::collections::HashSet<&PathBuf> = went.iter().map(|(from, _)| from).collect();
    let mut names = xmp::AdobeNames::default();
    let mut folders = xmp::FolderIds::new();
    for (from, to) in went {
        let _lock = xmp::lock_sidecar_among(from, &mut folders);
        // The file stays at `to`, so the sidecars that followed stay with it. One copied, as it
        // could not be moved, is still at the old name too, and is told.
        let (failed, left_behind) = match xmp::follow(
            from,
            to,
            crate::files::file_io::Transfer::Move,
            &moving,
            &mut names,
        ) {
            Ok(followed) => (Vec::new(), followed.left_behind),
            Err(not) => (not.failed, not.left_behind),
        };
        for (_, at, error, _) in failed {
            crate::files::file_io::save_failed(crate::tf!(
                "{name}: {e}",
                name = escaped_name(at.path()),
                e = error
            ));
        }
        for left in left_behind {
            crate::files::file_io::save_failed(left.told());
        }
    }
    let both_names = went.iter().flat_map(|(from, to)| [from, to]);
    let folders: HashSet<&Path> = both_names.filter_map(|name| name.parent()).collect();
    for folder in folders {
        if let Err(e) = crate::files::file_io::sync_folder(folder) {
            let name = escaped_name(folder);
            crate::files::file_io::save_failed(crate::tf!("{name}: {e}", name, e));
        }
    }
}

/// Writes the plan of `moves` as `start_journal_with_marks` does, with no marks known, as a
/// plan of Glimt 0.98 has none.
#[cfg(test)]
pub fn start_journal(dir: &Path, moves: &[(PathBuf, PathBuf)]) -> std::io::Result<Journal> {
    start_journal_of(dir, moves.to_vec(), &MarksWhenBegun::default())
}

/// Writes the plan of `moves` as `start_journal_with_marks` does, with the marks `marks`, in a
/// test that plans its own renames.
#[cfg(all(test, feature = "marks"))]
pub fn start_journal_marked(
    dir: &Path,
    moves: &[(PathBuf, PathBuf)],
    marks: &MarksWhenBegun,
) -> std::io::Result<Journal> {
    start_journal_of(dir, moves.to_vec(), marks)
}

/// Writes `moves` down in `dir`, the folder of the job logs, as a job log of the kind "rename",
/// locked and on disk with its name, before the first of them is done. Each step has the
/// fingerprint of the photo it moves (`known_fingerprints`), a `new-marks` record when its new
/// name is among the `marks` at the new names, so that a start knows them too
/// (`read_marks_at_new_names`), and a `marks` record when its old name is among those at the old
/// names, by which a start gives the photo its marks again (`RenamesDone`).
/// Returns the plan, or the error when it cannot be written, and the renames are then not
/// started: without the plan, a crash halfway would leave names that no start puts right, and
/// the marks file, in the same folder, could not follow the new names either. A plan not
/// written whole is removed (`JobLog::start`), because finishing a plan left half written would
/// undo renames done without it. Each step is then done with the proof of what it renames
/// (`Journal::rename_step`).
pub(crate) fn start_journal_with_marks(
    dir: &Path,
    plan: &RenamePlan,
    marks: &MarksWhenBegun,
) -> std::io::Result<Journal> {
    start_journal_of(dir, plan.moves().to_vec(), marks)
}

/// Writes the plan of `moves` as `start_journal_with_marks` says.
fn start_journal_of(
    dir: &Path,
    moves: Vec<(PathBuf, PathBuf)>,
    marks: &MarksWhenBegun,
) -> std::io::Result<Journal> {
    let names = one_name_per_folder(&moves);
    // The folders of the renames come first, so that a start can tell them from an empty mount
    // point at their path (`job_decisions::is_gone`).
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

/// Returns a `marks` record for each step of `moves` whose old name is among `at_old_names`,
/// with the marks and stars there.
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

/// Returns the `step` records of the renames `moves`, each with the fingerprint at its place
/// in `known`, and with none where `known` has none.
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

/// Returns the photo each of `moves` moves, by its fingerprint now: one for each step, and
/// `None` where no file is there and for a sidecar. A sidecar follows its photo by name and is
/// not tied to its file, because Glimt itself writes it anew when a keyword is saved after
/// "Later", and the repair would then be refused at every start. A step that moves on a file
/// that an earlier step moved (the second step of a swap) names that file.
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

/// Returns the fingerprint `known` of a step's photo as a line of text, with its line break, as
/// the lists of Glimt 0.92 and older had it. A job log writes a fingerprint as this line without
/// its line break.
pub(crate) fn known_line(known: Option<FileFingerprint>) -> String {
    match known {
        Some((Some((dev, ino)), size, (s, ns))) => format!("{dev} {ino} {size} {s} {ns}\n"),
        Some((None, size, (s, ns))) => format!("- - {size} {s} {ns}\n"),
        None => "-\n".to_owned(),
    }
}

/// Notes in the plans cut short that the photo at `path`, which Glimt has just written anew in
/// its place (a turn saved, a copy saved over it), now has the fingerprint it has after the
/// write, where their steps (`known_fingerprints`) knew it by `before`. The repair would else
/// take Glimt's own edit for another program's, and refuse to rename the photo at every start.
/// A step's photo is known by its size and time, and by its name before or after the step. A
/// list that cannot be written is told.
pub fn note_written_anew(path: &Path, before: FileFingerprint) {
    if let Some(dir) = crate::files::job_log::jobs_dir() {
        note_written_anew_in_job_logs(&dir, path, before);
    }
}

/// `note_written_anew` for the plans cut short in the folder of the job logs `dir`. A `written`
/// record is added to each plan whose step moves the photo known by `before`, as a job log is
/// never written over. A plan that a window holds locked is passed over: a running Rename Many
/// took its fingerprints after the save, which held the photo's sidecar lock that Rename Many
/// waits for, and one being put right has read them already. A failed write is told.
fn note_written_anew_in_job_logs(dir: &JobsFolder, path: &Path, before: FileFingerprint) {
    use crate::files::job_log::{LogRead, read_job_log_without_lock};
    let mut now = None;
    // A pipe or a link planted in the state folder is no plan, nor is an entry whose kind
    // cannot be told (`JobsFolder::log_files`).
    for plan in dir.log_files() {
        // It is looked at without its lock first, so that a save waits for no running job's.
        let Ok(LogRead::Log { job, records, .. }) = read_job_log_without_lock(&plan) else {
            continue;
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
        // A plan that a window holds now, running or being put right, is passed over.
        let Ok(file) = crate::files::file_io::open_if_unlocked(
            &plan,
            crate::files::file_io::Opening::Existing,
        ) else {
            continue;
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

/// Returns what the records of the job log of a job of kind `job` say, when it is a Rename
/// Many's: its renames, how many of them were done, and the fingerprint of each step's photo,
/// that of its last `written` record where it has one. Returns `None` for a log of another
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

/// Returns the marks and stars that the window knew at the new names of the plan `plan` when its
/// Rename Many began (`MarksAtNewNames`). Returns none for a plan that cannot be read, and for
/// one of Glimt 0.98 or older, which did not write them down: its marks then follow as they did.
pub fn read_marks_at_new_names(plan: &Path) -> MarksAtNewNames {
    use crate::files::job_log::{LogRead, read_job_log_without_lock};
    let Ok(LogRead::Log { job, records, .. }) = read_job_log_without_lock(plan) else {
        return MarksAtNewNames::new();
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

/// Returns the fingerprint that a line of a list of files (`known_line`) names, and `None` for
/// "-" and for a damaged line.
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

/// Returns the first name of `steps` (from, the step's file) that holds another file than the
/// step's own, with the error to tell. A file is told by its size and time, not by its device,
/// which a share, a FUSE mount or a card reader gets anew after the reboot the plan is kept
/// for. Its time is compared to the nanosecond, as a rename keeps it, so a file of the same
/// size written a moment later is still another file. A name that is not there is left to the
/// step itself (`repair_step`), and so is a swap's
/// hidden name. A name whose look failed is refused, as it may be another file all the same.
/// Each name is looked at before any step is taken, as no earlier step of the repair fills a
/// name of the user's that a later step takes a file from.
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

/// Reads the fingerprints of the `steps` files of the plan `plan`, a job log, without its lock,
/// which the caller may hold. Returns the error when the plan cannot be read, or is no longer
/// one of `steps` renames. A plan that a share could not read is no reason to rename by the
/// names alone, without the check of each file.
fn read_plan_known(plan: &Path, steps: usize) -> std::io::Result<PlanKnown> {
    use crate::files::job_log::{LogRead, read_job_log_without_lock};
    let LogRead::Log { job, records, .. } = read_job_log_without_lock(plan)? else {
        return Err(std::io::ErrorKind::InvalidData.into());
    };
    match rename_records(job, &records) {
        Some((moves, _, known)) if moves.len() == steps => Ok((known, folders_noted(&records))),
        _ => Err(std::io::ErrorKind::InvalidData.into()),
    }
}

/// Returns a name for a new plan or log. It is a name of its own, never one that is there, so a
/// plan left by a crash, of a Glimt that had the same process ID before a restart, is not
/// written over and lost. It is this window's name and a time in nanoseconds, and no two calls
/// in one window give the same time, also when the clock does not move between them or goes
/// back. `JobLog::start` counts on that, as it renames a new log to this name with a rename
/// that would write over a file there.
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

/// Returns `now`, or one more than `last` when `now` is not later, and keeps it in `last`. So
/// every call gives a time of its own, also from two threads, which take turns at the lock.
fn later_than_last(last: &mut u128, now: u128) -> u128 {
    *last = now.max(*last + 1);
    *last
}

/// The plans in `dir`, the folder of the job logs, of renames that were cut short, which are
/// those no running window holds locked. Each is let go of again, and locked anew when it is
/// put right (`repair_cut_short`).
pub fn cut_short_plans_in(dir: &JobsFolder) -> Vec<CutShort> {
    use crate::files::job_log::{LogRead, read_job_log};
    // A pipe or a link planted in the state folder is no plan, and opening a pipe would hold the
    // start for good. An entry whose kind cannot be told is passed over too
    // (`JobsFolder::log_files`).
    (dir.log_files().into_iter())
        .filter_map(|plan| {
            // It reads no more than a decode would.
            let (file, read) = read_job_log(&plan).ok()?;
            // A plan another window was finishing is skipped. That window deletes the plan
            // before it lets go of the lock, so a file opened just before then is no longer linked.
            is_linked(&file).ok().filter(|is_linked| *is_linked)?;
            let LogRead::Log { job, records, .. } = read else {
                return None;
            };
            let (moves, done, _) = rename_records(job, &records)?;
            // The names of a plan left as they are were answered for, and a start follows it
            // again (`left_plan_found`).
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

/// The plans in the folder `dir` of a test's job logs, as `cut_short_plans_in` finds them.
#[cfg(test)]
pub fn cut_short_plans(dir: &Path) -> Vec<CutShort> {
    cut_short_plans_in(&JobsFolder::in_a_test(dir))
}

/// The plans in the folder `dir` of a test's job logs, as `cut_short_plans` finds them, each as
/// (its file, its renames, how many were done).
#[cfg(test)]
pub fn cut_short_parts(dir: &Path) -> Vec<(JobLogPath, Moves, Option<usize>)> {
    (cut_short_plans(dir).into_iter())
        .map(|cut_short| (cut_short.plan, cut_short.moves, cut_short.done))
        .collect()
}

/// Does one step of a plan, `a` to `b`, never over another file (`move_never_over`). A step cut
/// short between its link and its unlink, where both names are the file, is finished by taking the
/// old name away. This is the one way a step is done, whether as Rename Many runs, as it is
/// undone, or as it is put right at the next start. The name `checked` is the step's old name,
/// as the proof that it may be changed.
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

/// Finishes a step from `checked` to `b` that failed in a way that may have been done (a share
/// that lost its answer), so that the file is at `b` alone. It may be at both names, one file
/// under two, and then the name `checked` goes (`rename_step`), or still only at `checked`, and
/// then it is moved. The caller gives the old name as a `Checked` whose maker names why it may
/// be changed, as for the failed step it finishes. Returns where the file is then: at `b` alone,
/// at the old name alone, or neither, as a failed look tells nothing, and a file at neither name
/// was lost on the way.
pub fn finish_step(
    checked: Checked<'_>,
    b: &Path,
    pending: &mut crate::files::file_io::PendingSync,
) -> crate::files::file_io::StepLeft {
    // A step that failed again, also one that may have been done, is judged by sure looks at
    // both names (`StepError::where_the_file_is`), because a share may lose the file in a
    // failed rename.
    match rename_step(checked, b) {
        Stepped::Done(renamed) => {
            pending.add(renamed);
            crate::files::file_io::StepLeft::AtNewName
        }
        Stepped::NotDone(e) | Stepped::MaybeDone(e) => e.where_the_file_is(),
    }
}

/// Undoes the first `done` steps of `moves`, last first. Returns (renamed, left). A name that is
/// no longer there is nothing of ours to put back, and it is left out of both.
fn undo(moves: &[(PathBuf, PathBuf)], done: usize) -> (usize, usize) {
    let back = moves[..done.min(moves.len())].iter().rev();
    do_steps(back.map(|(a, b)| (b.as_path(), a.as_path())))
}

/// Undoes the first `done` steps of the plan's renames `moves`, last first, photo by photo under
/// each photo's sidecar locks, by the one rule of the window's undo
/// (`rename_steps::undo_photo_by_photo`), with the photos read back from the renames
/// (`PhotosOfSteps::of_a_read_plan`). Returns (renamed, left).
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

/// Does the steps of `moves` after the first `done`. Returns (renamed, left). At the first step
/// that fails, it stops and undoes the steps it did, so the names on disk stay those of the
/// count that the plan keeps. Gone on, it left files under hidden names that no count
/// described, and putting the old names back later missed them.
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

/// Does each of `steps`, as `repair_step` does. Returns (renamed, left).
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

/// Does one step of a repair, `a` to `b`. Returns whether it was done, and `None` when `a` is
/// surely not there, so there is nothing of ours to move.
fn repair_step(a: &Path, b: &Path) -> Option<bool> {
    // Only a name that is surely not there is passed over. One that cannot be looked at (a
    // share that answers EIO) may still hold a file, so the plan is kept for it.
    match crate::files::file_io::look_at(a).metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some(false),
        // A step that failed, also one that may have been done, counts as not done, which keeps
        // the plan for the next start, so its error is not needed.
        Ok(_) => match rename_step(Checked::step_of_a_plan(PlanStep(a)), b) {
            Stepped::Done(renamed) => {
                renamed.stands_alone(StandsAlone::SyncedByItsCaller);
                Some(true)
            }
            Stepped::NotDone(_) | Stepped::MaybeDone(_) => Some(false),
        },
    }
}

/// Gives each photo of a plan's `moves` that had no sidecar of Glimt's when the renames were
/// planned the sidecar that another window wrote at one of its other names while the renames
/// ran, or while the plan waited for the start. `photo_now` gives the name each photo has now,
/// from the names the steps give it in turn: its first when the renames were undone, its last
/// when they were finished, and the name it was left at when the user left the names as they
/// are. A sidecar is looked for at a hidden name of the photo, where an undo in the window cut
/// short leaves it, and at its first or last name, when no file is there. This is the rule of
/// the window's undo (`unplanned_sidecar_follows`), so a sidecar written at a photo's new name
/// follows the photo also after a kill, whichever way the start ends the plan. A name that the
/// plan moves a sidecar through is passed over, as the sidecar there may be another photo's.
/// Each failure is told.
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
    // photo's other end to the other photo, so the sidecar at one may be the one the plan moved
    // for that photo. Taken for one that another window wrote, it went to this photo when the
    // names were left after a swap cut short (#321).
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

/// Moves the sidecar of Glimt's of the photo at `now` to the sidecar's name for `to`, the name
/// the photo has or is given. The photo had no sidecar when its renames were planned, so a
/// sidecar there was written by another window after the photo's locks were let go. Left
/// behind, it would lose the photo its keywords and give them to the next file of that name.
/// Only Glimt's own sidecar is wanted. Adobe's are found through `names`, the folders read
/// already, as a fresh read for each RAW photo would list its folder once for each. It is the one
/// rule for this of the window's undo and the start's repair. Returns the sidecar and the error
/// when there is such a sidecar and it is not surely at its new name.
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
    match rename_step(Checked::sidecar_found(&side), &to) {
        Stepped::Done(renamed) => {
            renamed.stands_alone(StandsAlone::SyncedByItsCaller);
            Ok(())
        }
        Stepped::NotDone(e) | Stepped::MaybeDone(e) => match e.where_the_file_is() {
            crate::files::file_io::StepLeft::AtNewName => Ok(()),
            crate::files::file_io::StepLeft::AtOldName
            | crate::files::file_io::StepLeft::CannotTell => Err((side.into_path(), e)),
        },
    }
}

/// Puts the old names back or finishes the renames, by undoing the `done` steps or doing the rest.
/// For a plan that did not count them, it takes every step, by the names alone. The old names go
/// back photo by photo, by the rule of the window's undo (`undo_photo_by_photo`): a photo whose
/// sidecar, written at its new name by another window, is not surely back stays there with it, and
/// the plan stays for the next start. Once nothing is left, a sidecar written at another name of a
/// photo follows it, as in the window's undo (`unplanned_sidecars_follow_their_photos`). Returns
/// how many files were renamed and how many were left. When nothing is left, the plan is returned
/// to be kept until the window has followed it (`RenamesDone`, `kept_until_followed`): put back,
/// with a `left 0` record, until the marks set at the new names have gone back with their photos,
/// and finished, with its steps counted, until the marks and collections have followed its renames,
/// holding `marks_now`, the marks that the window knows at the old names as the Finish begins, as
/// those its follow starts from. Before, a plan put back went first, and a kill before the window's
/// follow lost a mark set at a new name while the job ran (#356). Otherwise the plan is asked about
/// again at the next start. Returns `None` when another window has the plan or has put it right
/// already. Then nothing was done here, and the caller must not tell marks and collections of the
/// moves a second time (a swap's marks would be swapped back).
pub fn repair_cut_short(
    cut_short: &CutShort,
    undo_them: bool,
    marks_now: &MarksAtOldNames,
) -> Option<Repaired> {
    let (plan, moves, done) = (&cut_short.plan, &cut_short.moves[..], cut_short.done);
    // Only one window at a time works on the plan, and only while it is there. A second window
    // that asked about it too would do the same steps again, on files already put right. That
    // also holds for one that opened it just before the first deleted it, and got the lock once
    // that one let go.
    let held =
        crate::files::file_io::open_if_unlocked(plan, crate::files::file_io::Opening::Existing)
            .ok()
            .filter(|file| is_linked(file).unwrap_or(false))?;
    let done = done.map(|d| done_by_names(moves, d));
    // A step whose photo's name another file has taken since the plan was made (while the
    // question waited for "Later") is not taken. Nothing is renamed then, so that a photo and its
    // sidecar are not split, and the plan is asked about again. A sidecar is not looked at, as it
    // follows its photo by name (`known_fingerprints`).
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
    // A name that the start cannot tell about, as on a stick not mounted or an empty mount point
    // at its folder, keeps the plan. Its file counts as left, and the user is asked again with
    // the names left. A plan of Glimt 0.92, which noted no folders, is read as before.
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
    // When the names are put back, the step cut short between its link and its unlink, the
    // first one not counted, has its new name taken away first, so the steps before it can be
    // undone.
    // A remove that failed, also one that may have been done, only leaves the step uncounted:
    // the file stays at `a`, under one or two names, so its error is not needed.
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
        // When the steps were not counted, every step is undone or finished, by the names
        // alone.
        (true, None) => undo_photo_by_photo(moves, moves.len()),
        (false, None) => finish(moves, 0),
    };
    // Every photo is under the name it was to get, so a sidecar written at another of its names
    // goes there too, before the plan that tells which names are the photo's goes.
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

/// Returns the plan `plan`, held by `held`, of the renames `moves` that a start has ended, as
/// `sure` proves, to be kept until the window has followed them (`RenamesDone`): all done by its
/// Finish, with every step counted, or with the names left as they are after the first `left`
/// steps (`Some`), as a `left` record says, the window following the files `followed`. A start
/// after a kill then follows them again, as it follows a plan that its job ended, from
/// `marks_now`, the marks at the old names that this window's follow starts from, written in the
/// plan with the count. Those of the job's start would undo a mark changed at an old name since,
/// and a plan of Glimt 0.114 has none, so a second follow would swap a swap's marks back. When
/// the count cannot be written, it is told, the plan goes as before, and `None` is returned: the
/// window then follows the renames without a plan to keep.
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
    // The marks at the new names tell a mark set there while the job ran, which stays with its
    // photo. Those at the old names are left out: this window has not followed the renames
    // yet, so it follows the marks at the old names as they are now, which a mark changed
    // there while this Finish ran is among.
    finished.marks.at_new_names = read_marks_at_new_names(plan);
    // Put back, a mark set at a new name while the job ran goes back with its photo.
    if done == 0 {
        finished.put_back =
            crate::files::rename_plan::marks_put_back(&pairs(moves), &finished.marks.at_new_names);
    }
    Some(finished)
}

/// Repairs the plan as `repair_cut_short` does, and removes a plan finished at once, as the
/// window does once it has followed it. Returns (renamed, left).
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

/// Returns the list of the files of the plan `cut_short`, of its renames of which the plan counts
/// some as done, that are not under the names they were to get: their old names when `undo_them`,
/// and otherwise their new ones. Each line names a file as it is now, a swap's hidden name
/// included, then the name it was to get, and why the repair refused it where it did. It is what
/// the user is given to save or copy before the names are left as they are (`leave_names`), to
/// rename those files by hand. Returns an empty text when every file is under the name it was to
/// get.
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

/// Leaves the files of the plan `cut_short`, of its renames of which the plan counts some as done,
/// under the names they have now. No photo is renamed and nothing is deleted. Only a sidecar that
/// another window wrote at another name of a photo is moved to the photo's name now
/// (`unplanned_sidecars_follow_their_photos`). Returns the renames done, `(old name, name now)`,
/// which the marks and collections follow, and the plan, ended by a `left` record and kept until
/// the window has followed them (`kept_until_followed`, from `marks_now`), so that a start after a
/// kill before then follows them again. Before, the plan went first, and such a kill left the
/// marks at the old names. The plan is `None` when the names cannot all be told, as it then stays
/// for a later start, or when its record cannot be written, as it then goes as before. Returns
/// why nothing was left as it is otherwise (`NotLeft`).
pub fn leave_names(
    cut_short: &CutShort,
    marks_now: &MarksAtOldNames,
) -> Result<(Moves, Option<RenamesDone>), NotLeft> {
    let (plan, moves, done) = (&cut_short.plan, &cut_short.moves[..], cut_short.done);
    // Only one window at a time, and only while the plan is there, as `repair_cut_short`.
    let held =
        crate::files::file_io::open_if_unlocked(plan, crate::files::file_io::Opening::Existing)
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => NotLeft::PutRightElsewhere,
                std::io::ErrorKind::WouldBlock => NotLeft::Untouched(std::io::Error::other(
                    crate::support::lang::tr("another window has them open"),
                )),
                _ => NotLeft::Untouched(e),
            })?;
    if !is_linked(&held).map_err(NotLeft::Untouched)? {
        return Err(NotLeft::PutRightElsewhere);
    }
    // Each file is followed to the name the count says it has now, and a pair is given only
    // where the file may be there (`is_followed`). Taken from the count alone, a repair that
    // stopped half way gave a photo that went back to its old name the marks of a name where
    // nothing was. The files' fingerprints of the plan tell a photo that went back.
    // The user chose to leave the names, and the plan was read whole, so it may go.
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
        // A sidecar written at another name of a photo goes to the name the photo is left at,
        // before the plan that tells which names are the photo's goes, as in the other two
        // ways out (`repair_cut_short`).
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

/// Leaves the names of the plan `cut_short` as they are, as `leave_names` does, and removes the
/// plan kept, as the window does once it has followed it. Returns the renames done.
#[cfg(test)]
pub fn left_as_they_are(cut_short: &CutShort) -> Result<Moves, NotLeft> {
    let (followed, kept) = leave_names(cut_short, &MarksAtOldNames::new())?;
    kept.into_iter().for_each(RenamesDone::remove_now);
    Ok(followed)
}

/// Returns, of the `files` of a plan of Rename Many of the renames `moves` whose names are left
/// as they are (`files_of`), those whose marks and collection entries follow them, as (first
/// name, name now): each that a step moved, where it may be at its name now
/// (`job_decisions::is_followed`). A file whose first name cannot be told follows unless nothing
/// is at its name now, and the second answer is then `CannotTell`, so that the plan stays for a
/// later start. One whose names fold together and whose folder cannot be listed does not follow.
/// Returns `CannotTell`, with nothing followed, when the folder of a name of `moves`
/// cannot be told by the `folders` that the plan noted (`job_decisions::folders_can_be_told`),
/// as on a card not mounted or at an empty mount point, where every name looks gone. The names
/// are judged by the same looks as their folders, which are looked at before and after them, so
/// that a card pulled out between the two does not count as the folder its names left.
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
            // A file followed though the look at its name now failed is told, with the error of
            // a look again (`is_followed_to`). The looks of `obs` alone decide whether it follows.
            if is_followed && obs.name(now) == Seen::CannotTell {
                crate::files::file_io::is_followed_to(now);
            }
            is_followed
        })
        .map(|&(first, now, ..)| (first.to_path_buf(), now.to_path_buf()))
        .collect();
    Ok((followed, told))
}

/// Each file of the renames `moves` of which the first `done` were done, as (its first name,
/// its name now, its last name, its fingerprint in `known`). A step that moves on a file an
/// earlier step moved (a swap's second step) moves the same file. Its callers take `done` from
/// the names on disk where they show more than the plan's count (`done_by_names`), or from the
/// `left` record of a plan whose names were left as they are.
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

/// How many steps were done. It is `done`, or more where the names on disk show it, because a
/// power cut may lose the last counts. The names each step leaves are followed from the start,
/// and the first count from `done` on whose names are all as on disk is taken. Undone from the
/// count alone, a swap cut short after a → .t0 and b → .t1 but counted at one put a back and
/// left b's photo under its hidden name for good, with the plan deleted. A step cut short
/// between its link and its unlink has both names for one file, and then that count is taken,
/// with the step as the first not done. When no count from `done` on fits, the last earlier
/// count that fits is taken, because the count may also have reached the disk before the names
/// did (photos on a USB stick pulled out, the plan on another disk). Where no count fits at all
/// (a file changed by hand since), the count stays. A swap's names at its start are also those
/// of its end, and below half its count tells that it was not begun. It looks once at each
/// name.
fn done_by_names(moves: &[(PathBuf, PathBuf)], done: usize) -> usize {
    // Each name gets a number, once. It records whether the name is there after the steps so
    // far, and whether it is on disk.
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
    // On a file system that ignores case, a look at a.jpg finds A.jpg, so where the plan has
    // both, the listing of their folder tells which one is on disk. A folder that cannot be read
    // counts its names as there, as a failed look does.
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
        // When cut short between this step's link and its unlink, the names are those of the
        // count before it, and its new name too, the same file as its old one. `repair_cut_short`
        // takes that name away.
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
    // A swap ends under the names it started with. Its count passes half only after its
    // middle is on disk (`rename_files_planned_in`), so with a count below half those names say
    // that it was not begun.
    match (wrong == 0 && steps.len() >= done, earlier) {
        (true, Some(k)) if done < steps.len() / 2 => k,
        (true, _) => steps.len(),
        (false, _) => earlier.unwrap_or(done),
    }
}

/// Returns those of `names` that fold together with another of them (`save::fold_key`). A
/// plan with no case-only rename has none, and no folder is read for it.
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

/// Returns one name in each folder that `moves` rename in, for `sync_folders`. A Rename Many in
/// one folder gives one name, however many files it renames.
fn one_name_per_folder(moves: &[(PathBuf, PathBuf)]) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    (moves.iter().flat_map(|(a, b)| [a, b]))
        .filter(|p| seen.insert(p.parent()))
        .cloned()
        .collect()
}

/// Syncs the folder of each of `names` to disk, so that the renames in them are there before
/// the plan that could put them right is changed or removed. The renames themselves are not
/// synced one by one: a Rename Many of 500 files on a slow USB stick would wait for 1,000
/// syncs instead of one. Returns the first name whose folder the disk said it did not take, with
/// the error. A folder that cannot be synced at all is passed over by `sync_folder_of`.
fn sync_folders(names: &[PathBuf]) -> Result<(), (&Path, std::io::Error)> {
    let mut first_failed = Ok(());
    // Every folder is synced, also after one that failed, so the loop does not stop at the first.
    for name in names {
        if let Err(e) = crate::files::file_io::sync_folder_of(name)
            && first_failed.is_ok()
        {
            first_failed = Err((name.as_path(), e));
        }
    }
    first_failed
}

/// Tells the user when `synced`, the answer of `sync_folders`, says that a folder did not get
/// to the disk.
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

/// Removes `plan`, as `sure` proves it may go, after syncing the folders of `names`. The plan
/// goes also when the disk says a folder did not get there, and the user is told. A plan whose
/// renames were done, put back or left as they are goes only once the window has followed them
/// (`RenamesDone`).
fn remove_plan(plan: &JobLogPath, names: &[PathBuf], sure: Sure) {
    let renames_synced = sync_folders(names);
    // A plan left behind would be offered again at the next start, and putting its old names
    // back would undo a finished rename, so a failure is told.
    remove_job_log(plan, sure);
    // The plan's folder is synced too, because a plan brought back by a power cut would be
    // asked about again. A disk that fails both is told once.
    let plan_name = [plan.to_path_buf()];
    tell_when_not_synced(renames_synced.and(sync_folders(&plan_name)));
}

/// Returns whether `file` still has a name. A plan that another window put right and deleted
/// has none. A failed look is passed on, because it says nothing about the name. The listings
/// skip such a file, as one they cannot read, and `leave_names` keeps the plan and says why.
fn is_linked(file: &File) -> std::io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    Ok(crate::files::file_io::look_at_open(file)
        .metadata()?
        .nlink()
        > 0)
}

#[cfg(test)]
mod tests {
    /// A step that failed counts as finished only when its file is at its new name and gone
    /// from its old one. Before, a gone old name was enough, and a sidecar that a share lost in
    /// a failed move counted as beside its file, so the loss was not told.
    #[test]
    fn a_step_is_finished_only_when_its_new_name_holds_the_file() {
        let dir = std::env::temp_dir().join(format!("glimt-test-finish-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Two names asked for at one moment of the clock, or after the clock went back, differ.
    /// Before, a name was the clock's time alone, and two logs of one moment had one name.
    #[test]
    fn two_new_names_at_one_moment_differ() {
        let mut last = 0;
        assert_eq!(super::later_than_last(&mut last, 5), 5);
        assert_eq!(super::later_than_last(&mut last, 5), 6);
        assert_eq!(super::later_than_last(&mut last, 3), 7);
        assert_eq!(super::later_than_last(&mut last, 10), 10);
    }

    /// A log of a kind of job that the start has no reader for would stay in `jobs/` for good.
    /// So every kind in `JOB_KINDS` must have one, and a kind added without its reader fails
    /// here.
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

    /// A Move killed after a photo went and before its sidecar did leaves the sidecar at the old
    /// name. The next start moves it to the photo, but never over a sidecar at the new name.
    /// Before, the sidecar stayed behind, and the photo had no keywords. The sidecar's move is
    /// on disk with the folders of both of its names before the log can go. Before, nothing
    /// synced them, so a power cut after the log's removal could bring the sidecar back to its
    /// old name, with no log to put it right (#337).
    /// Risk: a sidecar apart from its photo after a kill and a power cut.
    #[test]
    fn a_sidecar_left_by_a_killed_move_follows_its_photo() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-killed-side-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (from, to, logs) = (dir.join("from"), dir.join("to"), dir.join("logs"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        for n in ["a.jpg", "a.jpg.xmp", "b.jpg", "b.jpg.xmp"] {
            std::fs::write(from.join(n), n).unwrap();
        }
        std::fs::write(to.join("b.jpg.xmp"), "another's").unwrap();
        let mut log = super::start_move_log(&logs).unwrap();
        // The kill came after each photo went and before its sidecar did.
        for n in ["a.jpg", "b.jpg"] {
            log.note_in_a_test(&from.join(n), &to.join(n));
            std::fs::rename(from.join(n), to.join(n)).unwrap();
        }
        drop(log);
        crate::files::file_io::STEPS_AND_SYNCS.take();
        let found = super::move_jobs_cut_short(&logs);
        let steps = crate::files::file_io::STEPS_AND_SYNCS.take();
        assert_eq!(found.len(), 1);
        let moved = steps
            .iter()
            .position(|step| *step == ("renamed", to.join("a.jpg.xmp")));
        let moved = moved.unwrap_or_else(|| panic!("{steps:?}"));
        for folder in [&from, &to] {
            assert!(
                steps[moved..].contains(&("synced", folder.clone())),
                "{steps:?}"
            );
        }
        let read = |p: std::path::PathBuf| std::fs::read_to_string(p).unwrap();
        assert_eq!(read(to.join("a.jpg.xmp")), "a.jpg.xmp");
        assert!(!from.join("a.jpg.xmp").exists());
        assert_eq!(read(to.join("b.jpg.xmp")), "another's");
        assert_eq!(read(from.join("b.jpg.xmp")), "b.jpg.xmp");
        drop(found);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A Move killed after a file went to a stick that is not mounted at the next start leaves
    /// a pair whose new name cannot be told. The log stays for a later start. Before, the pair
    /// counted as not gone, the log went, and the file's marks never followed it.
    #[test]
    fn a_killed_move_to_a_stick_not_mounted_keeps_its_log() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-killed-stick-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (from, stick, logs) = (dir.join("from"), dir.join("stick"), dir.join("logs"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&stick).unwrap();
        std::fs::write(from.join("a.jpg"), "a").unwrap();
        let mut log = super::start_move_log(&logs).unwrap();
        log.note_in_a_test(&from.join("a.jpg"), &stick.join("a.jpg"));
        std::fs::rename(from.join("a.jpg"), stick.join("a.jpg")).unwrap();
        drop(log);
        // The stick is out: its mount point is an empty folder on another device.
        std::fs::remove_dir_all(&stick).unwrap();
        std::fs::create_dir(&stick).unwrap();
        super::ON_ANOTHER_DEVICE.with_borrow_mut(|folders| folders.push(stick.clone()));
        assert!(super::move_jobs_cut_short(&logs).is_empty());
        super::ON_ANOTHER_DEVICE.with_borrow_mut(Vec::clear);
        std::fs::write(stick.join("a.jpg"), "a").unwrap();
        assert_eq!(super::move_jobs_cut_short(&logs).len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A Move's log found at the start gives only the pairs whose new name still holds the file
    /// that went, and tells the others. Before, a photo that another program put at a new name
    /// since got the marks and the sidecar of the file that went.
    #[test]
    fn a_killed_move_follows_only_the_files_that_went() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-killed-who-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (from, to, logs) = (dir.join("from"), dir.join("to"), dir.join("logs"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        for n in ["a.jpg", "b.jpg", "b.jpg.xmp"] {
            std::fs::write(from.join(n), n).unwrap();
        }
        let mut log = super::start_move_log(&logs).unwrap();
        for n in ["a.jpg", "b.jpg"] {
            log.note_in_a_test(&from.join(n), &to.join(n));
            std::fs::rename(from.join(n), to.join(n)).unwrap();
        }
        drop(log);
        // Another program put another photo at b.jpg's new name since.
        std::fs::write(to.join("b.jpg"), "another photo").unwrap();
        crate::files::file_io::take_saves_failed();
        let found = super::move_jobs_cut_short(&logs);
        let a = (from.join("a.jpg"), to.join("a.jpg"));
        assert_eq!(found[0].1, vec![a]);
        // The sidecar left at b.jpg's old name stays, and the pair left alone is told.
        assert!(from.join("b.jpg.xmp").exists() && !to.join("b.jpg.xmp").exists());
        assert_eq!(crate::files::file_io::take_saves_failed().len(), 1);
        drop(found);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A file that a killed Move put on a disk whose file system keeps coarser times (FAT,
    /// exFAT, NTFS, SMB) is still the file that went, and its sidecar follows it. Before, the
    /// time cut to the disk's resolution was taken for another file, so no marks or sidecar
    /// followed. A file whose time is further off is still another file.
    #[test]
    fn a_killed_move_to_a_disk_of_coarser_times_follows_the_files() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-killed-coarse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (from, to, logs) = (dir.join("from"), dir.join("to"), dir.join("logs"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        let at = |seconds, nanoseconds| {
            std::time::UNIX_EPOCH + std::time::Duration::new(seconds, nanoseconds)
        };
        let set_time = |path: &std::path::Path, time| {
            let file = std::fs::File::options().write(true).open(path).unwrap();
            file.set_modified(time).unwrap();
        };
        for n in ["a.jpg", "b.jpg", "a.jpg.xmp"] {
            std::fs::write(from.join(n), "photo").unwrap();
        }
        let mut log = super::start_move_log(&logs).unwrap();
        for n in ["a.jpg", "b.jpg"] {
            set_time(&from.join(n), at(1_700_000_001, 234_567_891));
            log.note_in_a_test(&from.join(n), &to.join(n));
            std::fs::rename(from.join(n), to.join(n)).unwrap();
        }
        drop(log);
        // FAT keeps a.jpg's time to 2 seconds, and b.jpg's name holds a later photo.
        set_time(&to.join("a.jpg"), at(1_700_000_000, 0));
        set_time(&to.join("b.jpg"), at(1_700_000_004, 0));
        crate::files::file_io::take_saves_failed();
        let found = super::move_jobs_cut_short(&logs);
        assert_eq!(found[0].1, vec![(from.join("a.jpg"), to.join("a.jpg"))]);
        assert!(to.join("a.jpg.xmp").exists() && !from.join("a.jpg.xmp").exists());
        assert_eq!(crate::files::file_io::take_saves_failed().len(), 1);
        drop(found);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A power cut lost the count of the last step done. The plan is undone by the names too, so
    /// no photo stays under a hidden name, and it is finished all the same.
    #[test]
    fn puts_back_the_steps_whose_count_was_lost() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-lost-count-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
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
        // The plan is made with the photos under their old names, as rename_many makes it, so
        // that it holds their fingerprints, and then `steps` of its renames are done.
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
            // file. When put back, the link goes first. When finished, the third step is the
            // link's unlink.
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A finish that fails halfway undoes its own steps, so no photo stays under a hidden name
    /// that the plan's count does not describe.
    #[test]
    fn a_finish_that_fails_undoes_its_own_steps() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-finish-fails-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n);
        std::fs::write(p("a.jpg"), "a").unwrap();
        // A file put at the new name by hand stops the second step.
        std::fs::write(p("b.jpg"), "other").unwrap();
        let moves = vec![(p("a.jpg"), p(".tmp-0")), (p(".tmp-0"), p("b.jpg"))];
        assert_eq!(super::finish(&moves, 0), (0, 1));
        assert_eq!(std::fs::read_to_string(p("a.jpg")).unwrap(), "a");
        assert_eq!(std::fs::read_to_string(p("b.jpg")).unwrap(), "other");
        assert!(!p(".tmp-0").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A swap done to the end with only its first half counted (synced there) is finished, and
    /// the files stay swapped. With nothing counted, the names alone would take it for not
    /// begun, and finishing it would swap them back.
    #[test]
    fn a_whole_swap_counted_at_half_stays_swapped() {
        let dir = std::env::temp_dir().join(format!("glimt-test-half-swap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A pipe in the plans folder is passed over, not opened, because opening it would hold
    /// Glimt's start for good.
    #[test]
    fn passes_over_a_pipe_among_the_plans() {
        let dir = std::env::temp_dir().join(format!("glimt-test-plan-pipe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pipe = dir.join("rename-pipe");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&pipe)
                .status()
                .unwrap()
                .success()
        );
        assert!(super::cut_short_parts(&dir).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A plan locked by a running rename is not taken for a cut-short one, nor written over by a
    /// second. One left by a crash is, and its files get their old names back, or their new ones.
    #[test]
    fn puts_cut_short_renames_right() {
        let dir = std::env::temp_dir().join(format!("glimt-test-journal-{}", std::process::id()));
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
        // Nothing is left.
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
        // finished. The swap is whole and the plan gone, so it is not done a second time. It
        // can also be undone.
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// "Put the old names back", chosen after "Later", renames nothing while another file has
    /// taken the name of a step's file since the plan was made, and the plan stays. Once that
    /// file has gone, the old names come back. Before, the other file was given the old name.
    #[test]
    fn a_name_another_file_took_after_later_is_left() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-plan-known-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A file of the same size whose time is 1 second off the plan's file is another file, and
    /// the repair leaves it alone. A rename keeps a file's time to the nanosecond, so the plan's
    /// checks compare it exactly. Before, the 2 seconds that a Move to another disk allows
    /// reached them too, and a photo of a batch export written a second later was taken for the
    /// plan's photo and given its old name.
    #[test]
    fn a_file_of_the_same_size_a_second_off_is_another_file() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-plan-second-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A sidecar that Glimt itself rewrote after "Later" (a keyword saved) does not stop "Put
    /// the old names back". A sidecar follows its photo by name, and only the photos are tied to
    /// their files. Before, every start refused the repair.
    #[test]
    fn a_sidecar_rewritten_after_later_still_goes_back() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-plan-sidecar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A photo of the plan whose look fails, as on a share that dropped for a moment, is not
    /// taken for a photo that is gone: the repair renames nothing, and the plan stays. Before,
    /// the failed look was told as NotFound, and the step ran without its check.
    #[test]
    fn a_photo_that_cannot_be_looked_at_stops_the_repair() {
        let dir = std::env::temp_dir().join(format!("glimt-test-plan-eio-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A plan that was listed but cannot be read when it is put right (damaged here, a share's
    /// EIO alike) renames nothing and is left as it is, as the files cannot be checked. Before,
    /// a plan's list that could not be read counted as none, and the steps were taken by the
    /// names alone.
    #[test]
    fn a_plan_that_cannot_be_read_stops_the_repair() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-plan-unread-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A photo whose device number changed since the plan was made, as a share's, a FUSE
    /// mount's or a card reader's does at a reboot, still goes back. Before, every start refused
    /// the repair, for good.
    #[test]
    fn a_photo_on_a_device_numbered_anew_still_goes_back() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-plan-device-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A photo that Glimt itself turns and saves after "Later", and then saves a copy over (Save
    /// As, Crop), still goes back. Its plan takes the photo's new size and time with each save,
    /// so the repair does not take Glimt's own edit for another program's. Before, every start
    /// refused the repair.
    #[test]
    fn a_photo_glimt_rewrote_after_later_still_goes_back() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-plan-turned-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A repair refused for good (another program changed a photo) has a way out: the list of
    /// the files not under the names they were to get, a swap's hidden names among them, and
    /// then the names left as they are, with the plan gone and nothing renamed or deleted. The
    /// marks follow the renames that were done.
    #[test]
    fn a_refused_repair_can_leave_the_names_as_they_are() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-plan-leave-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (plans, p) = (dir.join("plans"), |n: &str| dir.join(n));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(p("a.jpg"), "a").unwrap();
        std::fs::write(p("b.jpg"), "b").unwrap();
        std::fs::write(p("c.jpg"), "c").unwrap();
        let hidden = |n: &str| p(&format!("{}x-{n}", super::HIDDEN_NAME));
        // A swap of a.jpg and b.jpg, then c.jpg to d.jpg, cut short with a.jpg's photo under
        // its hidden name and c.jpg's at d.jpg.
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Leaving the names after a swap cut short keeps the sidecar that the plan moves for one
    /// photo where it is: here the photo with a sidecar went to its hidden name, its sidecar's
    /// step failed, and Glimt was killed while the window put the names back. Risk: the sidecar
    /// lay at the sidecar's name of the other photo's new name, and was given to the other
    /// photo as one that another window wrote (#321).
    #[test]
    fn leaving_the_names_gives_no_photo_the_sidecar_planned_for_another() {
        let dir = std::env::temp_dir().join(format!("glimt-test-plan-321-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Leaving the names after a repair that stopped half way gives the marks and collections
    /// only the files that are at their new names now. Before, the count gave IMG_2.jpg's
    /// marks to Trip_2.jpg, where nothing was, after IMG_2.jpg had gone back to its old name.
    #[test]
    fn leaving_the_names_after_a_repair_half_done_follows_each_file() {
        let dir = std::env::temp_dir().join(format!("glimt-test-plan-half-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Leaving the names gives the marks and collections a file whose name now cannot be looked
    /// at, as the file was there, and tells it. Before, the failed look left the pair out
    /// without a word, and the plan was removed, so the photo lost its marks for good.
    #[test]
    fn leaving_the_names_follows_a_file_that_cannot_be_looked_at() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-plan-leave-eio-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Leaving the names of a case-only rename on a disk that ignores case, whose folder cannot
    /// be listed, follows nothing, and the plan stays for a later start.
    /// Risk: a look at A.jpg, which finds a.jpg on such a disk, gave the marks to a name the
    /// photo may not have (#385, the fix of 0.119's 6aa658ef had no test).
    #[test]
    fn leaving_a_folding_name_whose_listing_fails_follows_nothing() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-plan-leave-fold-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Leaving the names after a repair that stopped half way gives no marks to a name that
    /// cannot be looked at when the photo is back at its old name, as the plan's fingerprint of
    /// it shows. Before, the failed look at Trip_2.jpg gave it IMG_2.jpg's marks, though
    /// nothing was there.
    #[test]
    fn leaving_the_names_keeps_the_marks_of_a_photo_back_at_its_old_name() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-plan-back-eio-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The plan is on disk with its name before the first rename, and the folder of the renames
    /// is synced before the plan is removed, once however many files it renames. A plan kept on
    /// disk needs no such sync.
    #[test]
    fn the_plan_goes_only_after_the_renames_are_on_disk() {
        let dir = std::env::temp_dir().join(format!("glimt-test-plan-sync-{}", std::process::id()));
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// When the disk says that the renames' folder did not get there, the user is told once, and
    /// the plan goes all the same, both after a Rename Many and after a repair that finished the
    /// renames, once the window has followed them.
    #[test]
    fn the_plan_goes_and_the_user_is_told_when_the_renames_did_not_reach_the_disk() {
        use crate::files::file_io::take_saves_failed;
        let dir =
            std::env::temp_dir().join(format!("glimt-test-sync-fails-{}", std::process::id()));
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// When the middle of a swap does not reach the disk, it is not counted. A count of half
    /// would otherwise tell the next start that the swap was done while the names are those
    /// of the start.
    #[test]
    fn the_middle_of_a_swap_is_not_counted_when_its_names_did_not_reach_the_disk() {
        let dir = std::env::temp_dir().join(format!("glimt-test-middle-{}", std::process::id()));
        let moves = vec![(dir.join("a"), dir.join("b"))];
        let mut plan = super::start_journal(&dir, &moves).unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.syncs_fail(libc::EIO);
        let counted = plan.count_middle_of_swap_done();
        drop(share);
        assert!(counted.is_err());
        plan.keep_on_disk();
        assert_eq!(super::cut_short_parts(&dir)[0].2, Some(0));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The middle of a swap whose count cannot be written (a full state disk) is not taken as
    /// counted, so that the caller undoes the swap. Before, the failure was dropped, and a kill
    /// just after the swap left a plan that the next start read as a swap not begun, whose
    /// Finish swapped the photos back and put the marks on the other photo.
    #[test]
    fn the_middle_of_a_swap_is_not_counted_when_its_count_did_not_reach_the_disk() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-middle-count-{}", std::process::id()));
        let moves = vec![(dir.join("a"), dir.join("b"))];
        let mut plan = super::start_journal(&dir, &moves).unwrap();
        plan.refuse_writes();
        assert!(plan.count_middle_of_swap_done().is_err());
        drop(plan);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Risk: a step of Rename Many changes a name with the proof of another name, or takes a
    /// file from a name as a hidden one that is no hidden name of the plan's own.
    #[test]
    fn a_step_takes_only_the_proof_of_its_own_name() {
        use super::StepProof;
        use crate::files::file_io::Checked;
        let dir =
            std::env::temp_dir().join(format!("glimt-test-step-proof-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A plan kept when its renames could not be undone is there at the next start, with the
    /// steps it had done.
    #[test]
    fn a_kept_plan_stays() {
        let dir = std::env::temp_dir().join(format!("glimt-test-kept-{}", std::process::id()));
        let moves = vec![(dir.join("a"), dir.join("b"))];
        let mut plan = super::start_journal(&dir, &moves).unwrap();
        plan.count_step_done();
        plan.keep_on_disk();
        let left = super::cut_short_parts(&dir);
        assert_eq!((left.len(), left[0].2), (1, Some(1)));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A step whose old name cannot be looked at counts as left, not as gone, so the plan is
    /// kept. Here the error is "not a folder"; on a share it is EIO.
    #[test]
    fn a_name_that_cannot_be_read_is_left() {
        let dir = std::env::temp_dir().join(format!("glimt-test-eio-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("f"), b"").unwrap();
        let moves = [(dir.join("f/a.jpg"), dir.join("b.jpg"))];
        assert_eq!(super::finish(&moves, 0), (0, 1));
        assert_eq!(
            super::finish(&[(dir.join("gone"), dir.join("b.jpg"))], 0),
            (0, 0)
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A step left under both names, where one of them may be gone from a share whose cache
    /// still shows it, keeps the other name. It is removed only when an open of each name finds
    /// one file, both as the step is done and as the plan is put back.
    #[test]
    fn a_second_name_goes_only_when_the_other_opens() {
        let dir = std::env::temp_dir().join(format!("glimt-test-cached-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A plan of Rename Many that cannot be read as one, with a step that has no new name, is
    /// kept by a start, with its names held, and told by its file, and no question asks about it.
    /// Risk: a damaged plan is kept without a word, its photos' names free for other renames.
    #[test]
    fn a_damaged_plan_is_held_and_told() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-plan-damaged-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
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
        let (_, found, held) = super::jobs_cut_short_holding_their_names(&folder, |_| {});
        assert!(found.is_empty());
        assert!(held.contains(&p("a.jpg")), "{held:?}");
        let told = crate::files::file_io::take_saves_failed();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(told.iter().any(|t| t.contains(&name)), "{told:?}");
        assert!(super::cut_short_plans(&plans).is_empty());
        assert!(path.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Names left as they are while their stick is not mounted are not followed: the window's
    /// Leave leaves the plan, and a start keeps it, holds its names and tells it, until the stick
    /// is back.
    /// Risk: names left as they are on a stick not mounted are followed to where nothing is, and
    /// the photos' marks are lost when it comes back.
    #[test]
    fn names_left_as_they_are_wait_for_their_stick() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-left-stick-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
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
        let (_, found, held) = super::jobs_cut_short_holding_their_names(&folder, |_| {});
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A stick pulled out while the names of a plan left as they are are looked at, after its
    /// folder was, keeps the plan, at the window's Leave and at a start: the folder, looked at
    /// again after the names, is then an empty mount point on another device.
    /// Risk: a card pulled out during the looks takes its names for gone, and the plan goes with
    /// the photos' marks left at their old names.
    #[test]
    fn a_stick_pulled_out_while_names_left_are_looked_at_keeps_the_plan() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-left-pulled-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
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
        let (_, found, held) = super::jobs_cut_short_holding_their_names(&folder, |_| {});
        put_back();
        assert!(found.is_empty(), "followed while pulled out");
        assert!(held.contains(&p("c.jpg")), "{held:?}");
        assert_eq!(crate::files::file_io::take_saves_failed().len(), 1);
        let mut found = super::renames_done_in(&plans);
        assert_eq!(found[0].pairs(), moves);
        found.remove(0).remove_now();
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The plan of names left as they are stays until the window has followed them, and a start
    /// after a kill before then follows them again, with the marks the window began from: of a
    /// plain rename, and of a swap left in its second half, through its hidden names. Before, the
    /// plan went first, and the kill left the marks and collection entries at the old names
    /// (#357).
    /// Risk: a kill right after "Leave the names as they are" loses the photos' marks.
    #[test]
    fn names_left_as_they_are_are_followed_again_after_a_kill() {
        let dir = std::env::temp_dir().join(format!("glimt-test-left-kill-{}", std::process::id()));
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
            // A repair that stopped half way put a back, so neither its marks nor its entry
            // follow it to b, where nothing is.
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A start that puts the old names back keeps the plan until the window has followed the
    /// marks set at the new names back to their photos, and a start after a kill before then
    /// follows them again: those of a new name that held no mark before the job, which the
    /// first follow left without one. One that held a mark is left out, as its mark then would be
    /// taken for one set while the job ran (docs/adr/0006). Before, the plan went first, and the
    /// kill left a mark set at a new name while the job ran there, parted from its photo (#356).
    /// Risk: a kill right after "Put the old names back" loses a photo's mark.
    #[cfg(feature = "marks")]
    #[test]
    fn marks_put_back_are_followed_again_after_a_kill() {
        let dir = std::env::temp_dir().join(format!("glimt-test-back-kill-{}", std::process::id()));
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A start that puts the names back does as the window's undo: a photo whose sidecar,
    /// written at its new name by another window, cannot go back with it stays at its new name
    /// with the sidecar, and the plan stays for the next start. Before, the start put the photo
    /// back and left the sidecar at the new name, parted from it.
    /// Risk: a start parts a photo from the keywords another window wrote while it was renamed.
    #[test]
    fn a_start_keeps_a_photo_whose_sidecar_cannot_go_back() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-plan-xmp-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A sidecar that another window wrote at a photo's new name while Rename Many ran goes with
    /// the photo when the start puts the names back after a kill, as the window's own undo
    /// moves it. So does one that a window's undo cut short left at the photo's old name or at a
    /// swap's hidden name, when the start finishes the renames, puts them back or leaves the
    /// names as they are, which 0.99's first fix missed. Before, the
    /// start undid only the planned steps, and the photo lost its keywords to the next file of
    /// the name (#310).
    /// Risk: after a kill, the start leaves a photo's sidecar to the next file of its name.
    #[test]
    fn a_sidecar_written_at_a_new_name_follows_its_photo_at_the_start() {
        let dir = std::env::temp_dir().join(format!("glimt-test-plan-xmp-{}", std::process::id()));
        let plans = dir.join("plans");
        let p = |n: &str| dir.join(n);
        let text = |n: &str| std::fs::read_to_string(p(n)).ok();
        // A plan of `moves`, cut short with `done` steps counted.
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
            // A window's undo moved the sidecar back and was killed before the photo, and the
            // start finishes the renames.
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
        // The same undo cut short, and the user leaves the names as they are: the sidecar goes
        // to the name the photo is left at, before the plan goes.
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The failing path and the recovery share one undo. Two steps of a swap are done and then
    /// undone, last first. One of them put back by hand already is left out, and not counted as
    /// stuck.
    #[test]
    fn undoes_the_steps_done() {
        let dir = std::env::temp_dir().join(format!("glimt-test-undo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Every place a Rename Many can be cut short is tried, also between the link and the
    /// unlink of one step, for a swap, a cycle of three, a shift and plain new names. Putting
    /// back gives every old name, finishing gives every new one, no hidden name is left, and a
    /// second repair does nothing.
    #[test]
    fn repairs_every_cut() {
        let dir = std::env::temp_dir().join(format!("glimt-test-cuts-{}", std::process::id()));
        let plans = dir.join("plans");
        let p = |n: &str| dir.join(n);
        let cases: [(&[&str], &[&str]); 4] = [
            (&["a", "b"], &["b", "a"]),
            (&["a", "b", "c"], &["b", "c", "a"]),
            (&["a", "b"], &["b", "c"]),
            (&["a", "b"], &["x", "y"]),
        ];
        for (from, to) in cases {
            // This is the plan as rename_many makes it, through hidden names when a new name is
            // an old one.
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Writes `text` to `path` with a time of its own, `k` seconds after a fixed one. Files written
    /// a moment apart often get the same time, and the repair's check of each file by its size
    /// and time then passed also on the wrong file, so a test passed or failed by chance.
    fn write_with_time(path: &std::path::Path, text: &str, k: usize) {
        std::fs::write(path, text).unwrap();
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000 + k as u64);
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    }

    /// Cuts `moves` short after `cut` steps on disk, with `counted` of them counted in the plan,
    /// as when the count reached its disk and the photos' folder did not. Then it puts them
    /// right, and checks that no photo is left under a hidden name or lost.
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
        // middle of a swap is on disk, names first, before its count
        // (`rename_files_planned_in`). A count of half or more with no step on disk cannot
        // happen, and which of the two it was cannot be told. The repair then takes the swap as
        // done, and an undo is refused when a photo's check by its size and time finds the other
        // photo's name holding it, which leaves every name as it is. It passed only when both
        // files had the same time.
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

    /// A plan that could not be removed is told as a failed write, as the next start would
    /// offer it again and could undo the finished rename. Before, the failure was dropped.
    #[test]
    fn a_plan_not_removed_is_told() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-plan-stays-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Leaves in `logs` the log of a Delete for good of the photo `a` that kept the photo, as a
    /// share that lost an answer leaves it: the photo's sidecar is at the name `hidden`, put
    /// there by `hide`, and the log stays for a later start.
    fn leave_a_kept_log(
        logs: &std::path::Path,
        a: &std::path::Path,
        hidden: &std::path::Path,
        hide: impl FnOnce(&std::path::Path, &std::path::Path),
    ) {
        let side = crate::metadata::xmp::sidecar(a);
        let mut log = super::start_delete_log(logs, "delete", None).unwrap();
        log.note(&[a.to_path_buf()]);
        log.note_aside(a, &[(side.clone(), hidden.to_path_buf())]);
        hide(&side, hidden);
        log.keep_for_a_later_start(a);
        log.remove_once_forgotten();
        crate::files::file_io::wait_for_queued_writes();
        crate::files::file_io::wait_for_queued_writes();
    }

    /// Lets go of each log that a start found, and returns how many there were.
    fn let_go(found: Vec<(super::DeleteLog, Vec<std::path::PathBuf>)>) -> usize {
        let count = found.len();
        found
            .into_iter()
            .for_each(|(log, _)| log.remove_once_forgotten());
        crate::files::file_io::wait_for_queued_writes();
        crate::files::file_io::wait_for_queued_writes();
        count
    }

    /// A log that a Delete for good kept for a later start, because the photo stayed while its
    /// sidecar may still be hidden, does not take the photo for one that the delete deleted
    /// when the user has moved it away since. Its hidden sidecar stays, and its name is told
    /// once, as the log goes. Before, the start took the photo for one deleted, and deleted its
    /// hidden sidecar with its keywords for good.
    #[test]
    fn a_kept_log_keeps_the_hidden_sidecar_of_a_photo_moved_away_since() {
        let dir = crate::support::test_support::contract_folder("start-kept-moved");
        let logs = dir.join("logs");
        let a = dir.join("a.png");
        let hidden = crate::files::file_io::tmp_path(&crate::metadata::xmp::sidecar(&a));
        leave_a_kept_log(&logs, &a, &hidden, |side, hidden| {
            std::fs::rename(side, hidden).unwrap();
        });
        std::fs::rename(&a, dir.join("moved.png")).unwrap();
        let _ = crate::files::file_io::take_saves_failed();
        let found = super::delete_jobs_cut_short(&logs);
        assert!(
            found.iter().all(|(_, gone)| gone.is_empty()),
            "{:?}",
            found[0].1
        );
        assert_eq!(std::fs::read_to_string(&hidden).unwrap(), "a");
        let told = crate::files::file_io::take_saves_failed().join("\n");
        assert!(told.contains(&hidden.display().to_string()), "{told}");
        assert_eq!(let_go(found), 1);
        assert_eq!(
            let_go(super::delete_jobs_cut_short(&logs)),
            0,
            "the kept log stayed"
        );
        assert!(crate::files::file_io::take_saves_failed().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A kept log whose sidecar is under both its own name and the hidden name, as a share that
    /// linked it and lost the answer of the unlink leaves it, loses the hidden name, and the log
    /// goes. Before, every start failed to give the sidecar back over its own name, told it, and
    /// kept the log.
    #[test]
    fn a_kept_log_of_a_sidecar_under_both_names_takes_the_hidden_name_away() {
        let dir = crate::support::test_support::contract_folder("start-kept-both-names");
        let logs = dir.join("logs");
        let a = dir.join("a.png");
        let side = crate::metadata::xmp::sidecar(&a);
        let hidden = crate::files::file_io::tmp_path(&side);
        leave_a_kept_log(&logs, &a, &hidden, |side, hidden| {
            std::fs::hard_link(side, hidden).unwrap();
        });
        let _ = crate::files::file_io::take_saves_failed();
        assert_eq!(let_go(super::delete_jobs_cut_short(&logs)), 1);
        let told = crate::files::file_io::take_saves_failed();
        assert!(told.is_empty(), "{told:?}");
        assert!(!hidden.exists());
        assert_eq!(std::fs::read_to_string(&side).unwrap(), "a");
        assert_eq!(
            let_go(super::delete_jobs_cut_short(&logs)),
            0,
            "the kept log stayed"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A kept log whose sidecar cannot be given back its own name, because another sidecar was
    /// written at that name since, tells both names once, and the log goes. Before, the log
    /// stayed and every start told the same failure again.
    #[test]
    fn a_kept_log_of_a_sidecar_whose_name_is_taken_tells_it_once() {
        let dir = crate::support::test_support::contract_folder("start-kept-taken");
        let logs = dir.join("logs");
        let a = dir.join("a.png");
        let side = crate::metadata::xmp::sidecar(&a);
        let hidden = crate::files::file_io::tmp_path(&side);
        leave_a_kept_log(&logs, &a, &hidden, |side, hidden| {
            std::fs::rename(side, hidden).unwrap();
        });
        std::fs::write(&side, "another").unwrap();
        let _ = crate::files::file_io::take_saves_failed();
        assert_eq!(let_go(super::delete_jobs_cut_short(&logs)), 1);
        let told = crate::files::file_io::take_saves_failed().join("\n");
        assert!(told.contains(&hidden.display().to_string()), "{told}");
        assert!(told.contains(&side.display().to_string()), "{told}");
        assert_eq!(
            let_go(super::delete_jobs_cut_short(&logs)),
            0,
            "the kept log stayed"
        );
        let told = crate::files::file_io::take_saves_failed();
        assert!(told.is_empty(), "told again: {told:?}");
        assert_eq!(std::fs::read_to_string(&hidden).unwrap(), "a");
        assert_eq!(std::fs::read_to_string(&side).unwrap(), "another");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A delete's log whose folder the user has since deleted, with the folder above it, gives
    /// its files as gone, and their marks are forgotten. A folder gone under an empty mount point
    /// on another device, as on a stick taken out, keeps the log. Before, a deleted folder counted
    /// as a stick taken out, the log stayed for ever, and the marks waited for a later photo at
    /// the name.
    #[test]
    fn a_log_whose_folder_was_deleted_forgets_its_files() {
        let dir = crate::support::test_support::contract_folder("start-folder-deleted");
        let logs = dir.join("logs");
        let (album, stick) = (dir.join("new/album"), dir.join("stick"));
        let (deleted, on_stick) = (album.join("a.png"), stick.join("photos/b.png"));
        for file in [&deleted, &on_stick] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "a").unwrap();
        }
        let mut log = super::start_delete_log(&logs, "trash", None).unwrap();
        log.note(&[deleted.clone(), on_stick.clone()]);
        drop(log);
        std::fs::remove_dir_all(dir.join("new")).unwrap();
        std::fs::remove_dir_all(stick.join("photos")).unwrap();
        super::ON_ANOTHER_DEVICE.with_borrow_mut(|folders| folders.push(stick.clone()));
        let found = super::delete_jobs_cut_short(&logs);
        super::ON_ANOTHER_DEVICE.with_borrow_mut(Vec::clear);
        assert_eq!(found[0].1, std::slice::from_ref(&deleted));
        assert_eq!(let_go(found), 1, "the stick's file keeps the log");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Risk: a start reads a log that Glimt 0.117 wrote anew at a start, with that start's time
    /// in its header and the job's last write as its time on disk, from its header, after the
    /// photos went to the trash, and does not find them there.
    #[test]
    fn a_log_whose_header_is_later_than_its_last_write_is_read_from_that_write() {
        use crate::files::job_log::{JobsFolder, LogRead, logs_left_by_a_kill};
        let dir = crate::support::test_support::contract_folder("start-header-later");
        let logs = dir.join("logs");
        drop(super::start_delete_log(&logs, "trash", None).unwrap());
        let old = the_log_in(&logs);
        let written = std::time::SystemTime::now() - std::time::Duration::from_secs(10);
        let file = std::fs::File::options().write(true).open(&old).unwrap();
        file.set_modified(written).unwrap();
        drop(file);
        let found = logs_left_by_a_kill(&JobsFolder::in_a_test(&logs));
        let times = found[0].times();
        assert_eq!(times.began().time(), written);
        super::write_anew(&logs, "trash", times, &[], found[0].log.path()).unwrap();
        drop(found);
        let new = the_log_in(&logs);
        assert_ne!(new, old);
        let read = crate::files::job_log::read_job_log_without_lock(&new).unwrap();
        let LogRead::Log { started, .. } = read else {
            panic!("not a log: {read:?}");
        };
        assert_eq!(started.time(), written);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A log let go for a later start is written anew in the folder of the job logs with only
    /// the steps that the start could not tell about, each with its fingerprint, and keeps its
    /// time. Before, every later start looked again at every name of the log, three looks for
    /// each of the 500,000 files of a killed delete. A kill after the new log is on disk and
    /// before the old one went leaves both, and the next start removes the old one unread.
    #[test]
    fn a_log_let_go_for_a_later_start_keeps_only_the_names_left() {
        use crate::files::job_log::{LogRead, Record};
        let dir = crate::support::test_support::contract_folder("start-names-left");
        let logs = dir.join("logs");
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        let stick = dir.join("stick");
        std::fs::create_dir(&stick).unwrap();
        let on_stick = stick.join("c.png");
        std::fs::write(&on_stick, "c").unwrap();
        let known = crate::files::file_io::fingerprint(&on_stick);
        let (device, inode) = crate::files::file_io::fingerprint(&stick)
            .unwrap()
            .0
            .unwrap();
        let mut log = super::start_delete_log(&logs, "trash", None).unwrap();
        log.note(&[a.clone(), b.clone(), on_stick.clone()]);
        drop(log);
        std::fs::remove_file(&b).unwrap();
        // The stick is not plugged in at the start: its mount point is an empty folder on
        // another device.
        std::fs::rename(&stick, dir.join("stick-away")).unwrap();
        std::fs::create_dir(&stick).unwrap();
        super::ON_ANOTHER_DEVICE.with_borrow_mut(|folders| folders.push(stick.clone()));
        let old = the_log_in(&logs);
        let old_bytes = std::fs::read(&old).unwrap();
        let written = std::fs::metadata(&old).unwrap().modified().unwrap();
        let LogRead::Log { started: began, .. } =
            crate::files::job_log::read_job_log_without_lock(&old).unwrap()
        else {
            panic!("not a log");
        };
        std::thread::sleep(std::time::Duration::from_millis(20));
        let found = super::delete_jobs_cut_short(&logs);
        assert_eq!(found[0].1, std::slice::from_ref(&b));
        assert_eq!(let_go(found), 1);
        let new = the_log_in(&logs);
        assert_ne!(new, old);
        assert!(std::fs::metadata(&new).unwrap().modified().unwrap() <= written);
        let (held, read) = crate::files::job_log::read_job_log(&new).unwrap();
        drop(held);
        let LogRead::Log {
            job,
            started,
            records,
            ..
        } = read
        else {
            panic!("not a log: {read:?}");
        };
        assert_eq!(job, "trash");
        // The time the job began, from which the next start looks in the trash, is kept.
        assert_eq!(started, began);
        let step = Record::Step {
            number: 0,
            from: on_stick.clone(),
            to: None,
            fingerprint: known,
        };
        let folder = Record::Folder {
            path: stick.clone(),
            device,
            inode,
        };
        assert_eq!(records, [folder, step, Record::FromLog(old.clone())]);
        // A kill cut the new log off while it was written: it does not name the old one, which
        // the next start then reads again instead of removing it unread.
        let new_bytes = std::fs::read(&new).unwrap();
        let cut = dir.join("cut-off");
        std::fs::write(&cut, &new_bytes[..new_bytes.len() - 1]).unwrap();
        let (held, read) = crate::files::job_log::read_job_log(&cut).unwrap();
        drop(held);
        let LogRead::Log { records, .. } = read else {
            panic!("not a log: {read:?}");
        };
        assert!(!records.contains(&Record::FromLog(old.clone())));
        std::fs::remove_file(&cut).unwrap();
        // A kill came before the old log went: the next start removes it unread.
        std::fs::write(&old, &old_bytes).unwrap();
        let found = super::delete_jobs_cut_short(&logs);
        assert_eq!(found.len(), 1);
        assert!(found[0].1.is_empty(), "{:?}", found[0].1);
        assert!(!old.exists(), "the old log was read again");
        assert_eq!(let_go(found), 1);
        // The stick is back, without c.png, which went before the kill: the log goes.
        super::ON_ANOTHER_DEVICE.with_borrow_mut(Vec::clear);
        std::fs::remove_dir(&stick).unwrap();
        std::fs::rename(dir.join("stick-away"), &stick).unwrap();
        std::fs::remove_file(&on_stick).unwrap();
        let found = super::delete_jobs_cut_short(&logs);
        assert_eq!(found[0].1, std::slice::from_ref(&on_stick));
        assert_eq!(let_go(found), 1);
        let left = std::fs::read_dir(&logs).unwrap().flatten();
        assert_eq!(left.filter(|e| e.path().is_file()).count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Returns the path of the one log in the folder of logs `logs`.
    fn the_log_in(logs: &std::path::Path) -> std::path::PathBuf {
        (std::fs::read_dir(logs).unwrap().flatten())
            .map(|e| e.path())
            .find(|p| p.is_file())
            .unwrap()
    }

    /// Leaves in `logs` the log of a Delete for good of the photo `a` that Glimt was killed
    /// during, after it put the photo's sidecar aside at the name `hidden` and before it deleted
    /// the photo.
    fn leave_a_killed_log(logs: &std::path::Path, a: &std::path::Path, hidden: &std::path::Path) {
        let side = crate::metadata::xmp::sidecar(a);
        let mut log = super::start_delete_log(logs, "delete", None).unwrap();
        log.note(&[a.to_path_buf()]);
        log.note_aside(a, &[(side.clone(), hidden.to_path_buf())]);
        std::fs::rename(&side, hidden).unwrap();
        drop(log);
    }

    /// A start with another card mounted at the path of the folder of a killed delete, as two
    /// cards of one camera are, keeps the marks of the files that are not on it, and the log,
    /// and a start with the card back finds the files there. Before, the files not on the other
    /// card counted as deleted, and their marks were forgotten (#179).
    #[test]
    fn a_killed_delete_keeps_the_marks_while_another_card_is_at_its_path() {
        let dir = crate::support::test_support::contract_folder("start-other-card");
        crate::files::file_ops::test_mount(&dir, Some("ext4"));
        let logs = dir.join("logs");
        let (card, card_a) = (dir.join("card"), dir.join("card-a"));
        std::fs::create_dir(&card).unwrap();
        let a = card.join("a.png");
        std::fs::write(&a, "a").unwrap();
        let mut log = super::start_delete_log(&logs, "trash", None).unwrap();
        log.note(std::slice::from_ref(&a));
        drop(log);
        // Card A comes out, and card B, without a.png, is mounted at the same path.
        std::fs::rename(&card, &card_a).unwrap();
        std::fs::create_dir(&card).unwrap();
        let found = super::delete_jobs_cut_short(&logs);
        assert!(found[0].1.is_empty(), "a.png's marks were forgotten");
        assert_eq!(let_go(found), 1);
        // Card A is back.
        std::fs::remove_dir(&card).unwrap();
        std::fs::rename(&card_a, &card).unwrap();
        let found = super::delete_jobs_cut_short(&logs);
        assert_eq!(found.len(), 1, "the log did not stay for card A");
        assert!(found[0].1.is_empty());
        assert_eq!(let_go(found), 1);
        assert_eq!(let_go(super::delete_jobs_cut_short(&logs)), 0);
        crate::files::file_ops::test_mount(&dir, None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A start long after the delete of a log takes back from the trash only a sidecar that went
    /// there about the time of the delete. Before, it took back any sidecar of a photo that
    /// stayed trashed since then, so one the user trashed on purpose weeks after the kill came
    /// back, also at every start of a log kept for a later one.
    #[test]
    fn a_late_start_takes_back_no_sidecar_trashed_after_the_delete() {
        let dir = crate::support::test_support::contract_folder("start-late-trash");
        let logs = dir.join("logs");
        let a = dir.join("a.png");
        let side = crate::metadata::xmp::sidecar(&a);
        let mut log = super::start_delete_log(&logs, "delete", None).unwrap();
        log.note(std::slice::from_ref(&a));
        drop(log);
        // The kill was two hours ago, and the user trashed the sidecar now.
        let two_hours_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(7200);
        let opened = std::fs::File::options().write(true).open(the_log_in(&logs));
        opened.unwrap().set_modified(two_hours_ago).unwrap();
        assert!(
            crate::files::trash::trash(&[crate::files::file_io::Checked::in_a_test(&side)])
                .is_empty()
        );
        assert_eq!(let_go(super::delete_jobs_cut_short(&logs)), 1);
        assert!(!side.exists(), "the sidecar trashed on purpose came back");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A start after a killed Move to Trash takes back Adobe's sidecar of a RAW file that stayed
    /// only when no other RAW file of its name stem is in the folder, as the move itself asks
    /// (`xmp::adobe_sidecars_of`). Before, IMG_1.xmp came back beside IMG_1.CR2 also with an
    /// IMG_1.NEF beside it, whose sidecar it may be.
    #[test]
    fn a_start_takes_back_no_adobe_sidecar_that_two_raw_files_share() {
        let dir = crate::support::test_support::contract_folder("start-adobe-shared");
        let logs = dir.join("logs");
        let (cr2, nef) = (dir.join("IMG_1.CR2"), dir.join("IMG_1.NEF"));
        std::fs::write(&cr2, "cr2").unwrap();
        std::fs::write(&nef, "nef").unwrap();
        let side = dir.join("IMG_1.xmp");
        std::fs::write(&side, "whose").unwrap();
        let mut log = super::start_delete_log(&logs, "delete", None).unwrap();
        log.note(std::slice::from_ref(&cr2));
        assert!(
            crate::files::trash::trash(&[crate::files::file_io::Checked::in_a_test(&side)])
                .is_empty()
        );
        drop(log);
        let _ = crate::files::file_io::take_saves_failed();
        assert_eq!(let_go(super::delete_jobs_cut_short(&logs)), 1);
        assert!(
            !side.exists(),
            "the sidecar of two RAW files came back to one"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A start after a killed Delete for good, whose photo stayed but was changed before it, as
    /// a JPEG turned in another program, keeps the photo's sidecar under its hidden name and
    /// tells that name, once. Before, the log went without a word, and the sidecar stayed
    /// hidden.
    #[test]
    fn a_killed_delete_for_good_tells_the_hidden_sidecar_of_a_photo_changed_since() {
        let dir = crate::support::test_support::contract_folder("start-changed-hidden");
        let logs = dir.join("logs");
        let a = dir.join("a.png");
        let hidden = crate::files::file_io::tmp_path(&crate::metadata::xmp::sidecar(&a));
        leave_a_killed_log(&logs, &a, &hidden);
        std::fs::write(&a, "turned, of another size").unwrap();
        let _ = crate::files::file_io::take_saves_failed();
        assert_eq!(let_go(super::delete_jobs_cut_short(&logs)), 1);
        assert_eq!(std::fs::read_to_string(&hidden).unwrap(), "a");
        let told = crate::files::file_io::take_saves_failed().join("\n");
        assert!(told.contains(&hidden.display().to_string()), "{told}");
        assert_eq!(let_go(super::delete_jobs_cut_short(&logs)), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A start whose look at a hidden sidecar fails, as on a share that stopped answering for a
    /// moment, keeps the log, and a later start gives the sidecar back. Before, the start passed
    /// over the sidecar and the log went, so it stayed hidden for good without a word.
    #[test]
    fn a_hidden_sidecar_that_cannot_be_looked_at_keeps_its_log() {
        let dir = crate::support::test_support::contract_folder("start-hidden-unseen");
        let logs = dir.join("logs");
        let a = dir.join("a.png");
        let side = crate::metadata::xmp::sidecar(&a);
        let hidden = crate::files::file_io::tmp_path(&side);
        leave_a_killed_log(&logs, &a, &hidden);
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.fails(&hidden, libc::EIO);
        let found = super::delete_jobs_cut_short(&logs);
        drop(share);
        assert_eq!(let_go(found), 1);
        assert_eq!(
            let_go(super::delete_jobs_cut_short(&logs)),
            1,
            "the log went"
        );
        assert_eq!(std::fs::read_to_string(&side).unwrap(), "a");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A kept log whose sidecar's rename back the disk refuses for good, as one mounted
    /// read-only, tells the hidden name once, and the log goes. Before, the log stayed, and every
    /// start told the same failure again until the user gave the sidecar back by hand.
    #[test]
    fn a_hidden_sidecar_refused_for_good_is_told_once() {
        let dir = crate::support::test_support::contract_folder("start-kept-refused");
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
        let found = super::delete_jobs_cut_short(&logs);
        drop(share);
        assert_eq!(let_go(found), 1);
        let told = crate::files::file_io::take_saves_failed().join("\n");
        assert!(told.contains(&hidden.display().to_string()), "{told}");
        assert_eq!(std::fs::read_to_string(&hidden).unwrap(), "a");
        assert_eq!(
            let_go(super::delete_jobs_cut_short(&logs)),
            0,
            "the log stayed to tell it again"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A planted job log whose `from-log` record names a file outside the folder of the job logs
    /// does not get that file removed: neither a photo, also by a path through `..`, nor a file
    /// deeper in a folder of Glimt 0.92 or older. The start removes only a log of the job logs'
    /// own folder that such a record names, as a kill leaves one beside the log written from it,
    /// and an old log directly in an old folder (`an_old_log_written_anew_goes_after_a_kill`).
    #[test]
    fn an_old_log_record_removes_nothing_outside_the_log_folders() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-old-log-out-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (jobs, deletes, photo) = (dir.join("jobs"), dir.join("deletes"), dir.join("a.jpg"));
        std::fs::create_dir_all(&jobs).unwrap();
        std::fs::create_dir_all(&deletes).unwrap();
        std::fs::write(&photo, "a").unwrap();
        let old = deletes.join("sub").join("w-1");
        std::fs::create_dir_all(deletes.join("sub")).unwrap();
        std::fs::write(&old, b"/p/a.jpg\0").unwrap();
        let through_parent = deletes.join("..").join("a.jpg");
        let (written_from, _) = super::JobLog::start_new(&jobs, "move", &[])
            .unwrap()
            .into_path_and_file();
        let written_from = written_from.to_path_buf();
        for job in ["rename", "delete", "move"] {
            for named in [&photo, &through_parent, &old, &written_from] {
                let planted = [super::Record::FromLog(named.clone())];
                drop(super::JobLog::start_new(&jobs, job, &planted).unwrap());
            }
        }
        drop(super::jobs_cut_short(&jobs));
        drop(super::cut_short_parts(&jobs));
        assert!(photo.exists() && old.exists());
        assert!(
            !written_from.exists(),
            "the log named in jobs/ was not removed"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Glimt 0.93 and 0.94 wrote an old log anew as a job log with an `from-log` record, and then
    /// removed the old one. A kill between the two leaves both. The start puts the job log right
    /// and removes the old log with its lists, so the old folder goes and nothing is told. Before,
    /// the old log stayed, and the user was sent to Glimt 0.94, which put it right a second time.
    #[test]
    fn an_old_log_written_anew_goes_after_a_kill() {
        let state =
            std::env::temp_dir().join(format!("glimt-test-old-anew-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        let (jobs, deletes) = (state.join("jobs"), state.join("deletes"));
        std::fs::create_dir_all(&jobs).unwrap();
        std::fs::create_dir_all(deletes.join("files")).unwrap();
        std::fs::write(deletes.join("files").join(".lock"), "").unwrap();
        let old = deletes.join("w-1");
        std::fs::write(&old, b"/p/a.jpg\0").unwrap();
        std::fs::write(deletes.join("files").join("w-1"), "-\n").unwrap();
        let planted = [super::Record::FromLog(old.clone())];
        drop(super::JobLog::start_new(&jobs, "delete", &planted).unwrap());
        crate::files::file_io::take_saves_failed();
        drop(super::jobs_cut_short(&jobs));
        assert!(!old.exists() && !deletes.join("files").join("w-1").exists());
        crate::files::job_log::clear_old_log_folders(&super::JobsFolder::in_a_test(&jobs));
        assert!(!deletes.exists(), "the old folder stayed");
        let told = crate::files::file_io::take_saves_failed();
        assert!(told.is_empty(), "{told:?}");
        std::fs::remove_dir_all(state).unwrap();
    }

    /// A folder of the logs of Glimt 0.92 or older that holds no log, only folders of lists
    /// with their lock file or nothing at all, is removed at the start. One that still holds a
    /// log, or a link where a folder of lists was, is left as it is and told once, and nothing
    /// is read or removed through the link.
    #[test]
    fn old_log_folders_are_removed_when_empty_and_told_when_not() {
        let state =
            std::env::temp_dir().join(format!("glimt-test-old-log-folders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        let (renames, moves, deletes) = (
            state.join("renames"),
            state.join("moves"),
            state.join("deletes"),
        );
        std::fs::create_dir_all(renames.join("files")).unwrap();
        std::fs::write(renames.join("files").join(".lock"), "").unwrap();
        std::fs::create_dir_all(deletes.join("files")).unwrap();
        std::fs::create_dir_all(deletes.join("kept")).unwrap();
        std::fs::write(deletes.join("w-1"), b"/p/a.jpg\0").unwrap();
        std::fs::write(deletes.join("files").join("w-1"), "-\n").unwrap();
        let outside = state.join("outside");
        std::fs::create_dir_all(&moves).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("photo.jpg"), "a").unwrap();
        std::os::unix::fs::symlink(&outside, moves.join("files")).unwrap();
        crate::files::file_io::take_saves_failed();
        let jobs = super::JobsFolder::in_a_test(&state.join("jobs"));
        crate::files::job_log::clear_old_log_folders(&jobs);
        assert!(
            !renames.exists(),
            "an old folder with only a lock file stayed"
        );
        assert!(deletes.join("w-1").exists() && deletes.join("files").join("w-1").exists());
        assert!(moves.join("files").exists() && outside.join("photo.jpg").exists());
        let told = crate::files::file_io::take_saves_failed();
        assert_eq!(told.len(), 2, "{told:?}");
        // Once the log has gone, as a start of Glimt 0.94 removes it, the folder goes too.
        std::fs::remove_file(deletes.join("w-1")).unwrap();
        std::fs::remove_file(deletes.join("files").join("w-1")).unwrap();
        std::fs::remove_file(moves.join("files")).unwrap();
        crate::files::job_log::clear_old_log_folders(&jobs);
        assert!(!deletes.exists() && !moves.exists());
        assert!(crate::files::file_io::take_saves_failed().is_empty());
        std::fs::remove_dir_all(state).unwrap();
    }

    /// An Undo from the trash keeps a log of the marks, stars and places of what it puts back,
    /// with the fingerprint of each file or folder before it comes back. Glimt killed between a
    /// file's rename and its `done` leaves the log, and the next start gives the marks back to
    /// a file at its name with that fingerprint, and to the files of a folder whose step is
    /// done, and their places to the collection. Another file at the name, and a file that
    /// stayed in the trash, get none. Before, only a step with its `done` got its marks back.
    #[test]
    fn an_undo_from_the_trash_keeps_its_marks_through_a_kill() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-undo-trash-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (trash, x, jobs) = (dir.join("trash"), dir.join("x"), dir.join("jobs"));
        for d in [trash.join("files/f"), trash.join("info"), x.clone()] {
            std::fs::create_dir_all(d).unwrap();
        }
        let now = std::time::SystemTime::now();
        let secs = now.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let date = crate::support::format::local_time(secs).replacen(' ', "T", 1);
        std::fs::write(trash.join("files/a.jpg"), "a").unwrap();
        std::fs::write(trash.join("files/f/in.jpg"), "in").unwrap();
        for name in ["a.jpg", "f"] {
            let text = format!(
                "[Trash Info]\nPath={}\nDeletionDate={date}\n",
                x.join(name).display()
            );
            std::fs::write(trash.join("info").join(format!("{name}.trashinfo")), text).unwrap();
        }
        let collection = dir.join("c.gqv");
        let kept = x.join("kept.jpg");
        std::fs::write(&collection, format!("\"{}\"\n", kept.display())).unwrap();
        let (a, f) = (x.join("a.jpg"), x.join("f"));
        let (inside, stayed) = (x.join("f/in.jpg"), x.join("b.jpg"));
        let marks = vec![
            (a.clone(), (1, 2)),
            (inside.clone(), (4, 0)),
            (stayed.clone(), (8, 5)),
        ];
        let places = vec![(0, a.clone()), (2, inside.clone())];
        let files = vec![a.clone(), f.clone(), stayed.clone()];
        let shown = Some((collection.as_path(), places.as_slice()));
        let mut log = super::start_undo_trash_log(&jobs, &files, &marks, shown).unwrap();
        let trash_move = crate::files::trash::TrashMove {
            out_without_answer: Default::default(),
            files,
            sidecars: Vec::new(),
            sidecars_left: Vec::new(),
            since: now - std::time::Duration::from_secs(1),
            marks: Default::default(),
            collection: None,
        };
        let dirs = |_: &std::path::Path| vec![(trash.clone(), "/".into(), None)];
        // Killed between a.jpg's rename and its `done`: its `done` is not written.
        let mut note = |step: crate::files::trash::Restoring| {
            if !matches!(step, crate::files::trash::Restoring::Back(p) if p == a) {
                log.note(step);
            }
        };
        let crate::files::trash::Restored { back, .. } =
            crate::files::trash::restore_noting(&trash_move, dirs, &mut note);
        assert_eq!(back, vec![a.clone(), f.clone()]);
        // A log whose file's name holds another file than the one in the trash gives no marks.
        let written = |size| super::Record::Written {
            number: 0,
            fingerprint: (
                None,
                size,
                crate::files::file_io::fingerprint(&a).unwrap().2,
            ),
        };
        let records = |size| {
            vec![
                super::Record::Step {
                    number: 0,
                    from: a.clone(),
                    to: None,
                    fingerprint: None,
                },
                super::Record::Marks {
                    number: 0,
                    bits: 1,
                    stars: 0,
                },
                written(size),
            ]
        };
        let given_for = |size| match super::back_from_the_trash(&records(size)) {
            Ok(super::JobDoneBeforeAKill::BackFromTrash(given)) => given.len(),
            _ => panic!("not an Undo from the trash"),
        };
        assert_eq!((given_for(1), given_for(2)), (1, 0));
        // A file whose folder is not there at this start, as on a stick not mounted, cannot be
        // told: the log stays rather than its marks being forgotten.
        let mut unmounted = records(1);
        if let super::Record::Step { from, .. } = &mut unmounted[0] {
            *from = x.join("stick/a.jpg");
        }
        let told = super::back_from_the_trash(&unmounted);
        assert!(told.is_err());
        // Killed before the report was taken: the log is let go, not removed.
        drop(log);
        let (_, _, found) = super::jobs_cut_short(&jobs);
        let [(log, super::JobDoneBeforeAKill::BackFromTrash(given))] = &found[..] else {
            panic!("{} logs found", found.len());
        };
        assert_eq!(given, &vec![(a.clone(), (1, 2)), (inside.clone(), (4, 0))]);
        let entries = crate::model::collections::load(&collection).unwrap();
        assert_eq!(entries, vec![a, kept, inside]);
        let path = log.path().to_path_buf();
        found
            .into_iter()
            .for_each(|(log, _)| super::remove_once_written(log));
        crate::files::file_io::wait_for_queued_writes();
        crate::files::file_io::wait_for_queued_writes();
        assert!(!path.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// An Undo from the trash that puts a.jpg back and cannot tell about b.jpg keeps its log for
    /// b.jpg only. The window gave a.jpg its stars back, and the user may change them before
    /// the next start, which must not set them back. Before, the start gave both again.
    #[test]
    fn a_kept_undo_from_the_trash_gives_back_only_what_the_window_did_not() {
        let dir = std::env::temp_dir().join(format!(
            "glimt-test-undo-trash-kept-applied-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let (trash, x, jobs) = (dir.join("trash"), dir.join("x"), dir.join("jobs"));
        for d in [trash.join("files"), trash.join("info"), x.clone()] {
            std::fs::create_dir_all(d).unwrap();
        }
        let now = std::time::SystemTime::now();
        let secs = now.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let date = crate::support::format::local_time(secs).replacen(' ', "T", 1);
        let (a, b) = (x.join("a.jpg"), x.join("b.jpg"));
        for (name, path) in [("a.jpg", &a), ("b.jpg", &b)] {
            std::fs::write(trash.join("files").join(name), name).unwrap();
            let text = format!(
                "[Trash Info]\nPath={}\nDeletionDate={date}\n",
                path.display()
            );
            let info = trash.join("info").join(format!("{name}.trashinfo"));
            std::fs::write(info, text).unwrap();
        }
        let marks = vec![(a.clone(), (0, 3)), (b.clone(), (0, 5))];
        let files = vec![a.clone(), b.clone()];
        let mut log = super::start_undo_trash_log(&jobs, &files, &marks, None).unwrap();
        let trash_move = crate::files::trash::TrashMove {
            out_without_answer: Default::default(),
            files,
            sidecars: Vec::new(),
            sidecars_left: Vec::new(),
            since: now - std::time::Duration::from_secs(1),
            marks: Default::default(),
            collection: None,
        };
        let dirs = |_: &std::path::Path| vec![(trash.clone(), "/".into(), None)];
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        // The rename out of the trash is done and its answer lost, and the look at the file's
        // name then fails.
        let in_trash = trash.join("files/b.jpg");
        share.loses_answers_from(&in_trash, libc::EIO);
        share.fails_after_step(&in_trash, &[&b], libc::EIO);
        let mut note = |step: crate::files::trash::Restoring| log.note(step);
        let crate::files::trash::Restored { back, error, .. } =
            crate::files::trash::restore_noting(&trash_move, dirs, &mut note);
        drop(share);
        assert!(back == [a.clone()] && error.is_some());
        super::remove_once_written(log.into_log(&back));
        crate::files::file_io::wait_for_queued_writes();
        crate::files::file_io::wait_for_queued_writes();
        let (_, _, found) = super::jobs_cut_short(&jobs);
        let [(_, super::JobDoneBeforeAKill::BackFromTrash(given))] = &found[..] else {
            panic!("{} logs found", found.len());
        };
        assert_eq!(given, &vec![(b, (0, 5))]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A log of any kind of job that stays for the next start while the window runs is written
    /// anew without the steps that the window applied, so that a new kind gets the rule too. It
    /// still names the log that it was itself written anew from, whose removal at the start may
    /// have failed. Before, that `from-log` record was left out, and the next start read the
    /// older log as one of its own and gave its marks and places again (#279). It keeps the time
    /// its job began, as a start looks in the trash from then on.
    #[test]
    fn a_kept_log_of_every_kind_leaves_out_the_steps_the_window_applied() {
        let dir = std::env::temp_dir().join(format!(
            "glimt-test-kept-log-applied-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let (a, b) = (dir.join("x/a.jpg"), dir.join("x/b.jpg"));
        let step = |number, from: &std::path::PathBuf| super::Record::Step {
            number,
            from: from.clone(),
            to: None,
            fingerprint: None,
        };
        // The older log is still there, as the start failed to remove it.
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("older"), "").unwrap();
        for job in crate::files::job_log::JOB_KINDS {
            assert!(super::read_at_start(job).is_some(), "{job}");
            let jobs = dir.join(job);
            std::fs::create_dir_all(&jobs).unwrap();
            let records = [
                step(0, &a),
                super::Record::Done(0),
                step(1, &b),
                super::Record::Marks {
                    number: 1,
                    bits: 0,
                    stars: 5,
                },
                super::Record::FromLog(dir.join("older")),
            ];
            let mut log = super::JobLog::start_new(&jobs, job, &records).unwrap();
            let read = crate::files::job_log::read_job_log_without_lock(log.path());
            let Ok(crate::files::job_log::LogRead::Log { started: began, .. }) = read else {
                panic!("{job}: no log");
            };
            log.note_steps_applied(std::slice::from_ref(&a));
            log.keep_for_the_next_start();
            super::remove_once_written(log);
            crate::files::file_io::wait_for_queued_writes();
            crate::files::file_io::wait_for_queued_writes();
            let logs: Vec<_> = std::fs::read_dir(&jobs).unwrap().flatten().collect();
            assert_eq!(logs.len(), 1, "{job}");
            let read = crate::files::job_log::read_job_log_without_lock(&logs[0].path());
            let Ok(crate::files::job_log::LogRead::Log {
                records: left,
                started,
                ..
            }) = read
            else {
                panic!("{job}: no log");
            };
            // The time the job began, from which a start looks in the trash, is kept.
            assert_eq!(started, began, "{job}");
            let marks = super::Record::Marks {
                number: 0,
                bits: 0,
                stars: 5,
            };
            assert_eq!(left[..2], [step(0, &b), marks], "{job}");
            let older = super::Record::FromLog(dir.join("older"));
            assert!(
                left.contains(&older),
                "{job}: the older log no longer named"
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A delete's log that a start writes anew for the names it could not tell about still names
    /// the logs that it was itself written anew from, before the one it takes the place of, as
    /// the start may have failed to remove them (#279). A log that is gone is named no more.
    #[test]
    fn a_delete_log_written_anew_keeps_naming_its_older_logs() {
        use super::Record;
        let p = std::path::PathBuf::from;
        let dir =
            std::env::temp_dir().join(format!("glimt-test-older-logs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (older, gone) = (dir.join("older"), dir.join("gone"));
        std::fs::write(&older, "").unwrap();
        let records = || {
            vec![
                Record::Step {
                    number: 0,
                    from: p("/x/a.jpg"),
                    to: None,
                    fingerprint: None,
                },
                Record::FromLog(older.clone()),
                Record::FromLog(gone.clone()),
            ]
        };
        let named = |records: Vec<Record>| -> Vec<std::path::PathBuf> {
            (records.into_iter())
                .filter_map(|r| match r {
                    Record::FromLog(log) => Some(log),
                    _ => None,
                })
                .collect()
        };
        let read = super::delete_records("trash", &records());
        let untold = [p("/x/a.jpg")].into_iter().collect();
        let none = Default::default();
        let left = super::steps_left(&read, &untold, &none, &none, &p("/jobs/old"));
        // A log that the start removed is named no more, so a log that stays for many starts
        // does not grow by one record at each (#302).
        assert_eq!(named(left), [older.clone(), p("/jobs/old")]);
        // So with a log that the window writes anew without the steps it applied.
        let anew = super::records_without_steps(records(), &[]);
        assert_eq!(named(anew), [older]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Risk: a start that takes a photo back out of the trash beside its sidecar, on a share
    /// that did the rename and lost its answer, forgets the photo's marks and removes the log.
    #[test]
    fn a_photo_that_may_be_back_from_the_trash_keeps_its_marks_and_the_log() {
        let pid = std::process::id();
        let dir = std::env::temp_dir().join(format!("glimt-test-start-may-be-back-{pid}"));
        let _ = std::fs::remove_dir_all(&dir);
        let (x, logs) = (dir.join("x"), dir.join("jobs"));
        std::fs::create_dir_all(&x).unwrap();
        let name = format!("may-be-back-{pid}.jpg");
        let a = x.join(&name);
        std::fs::write(&a, "a").unwrap();
        std::fs::write(crate::metadata::xmp::sidecar(&a), "own").unwrap();
        let mut log = super::start_delete_log(&logs, "trash", None).unwrap();
        log.note(std::slice::from_ref(&a));
        drop(log);
        // The kill came after the photo went to the trash, whose own sidecar it refused.
        let home = crate::files::config::host_xdg_dir("XDG_DATA_HOME", ".local/share", "Trash");
        let home = home.unwrap();
        let (in_trash, info) = (
            home.join("files").join(&name),
            home.join("info").join(format!("{name}.trashinfo")),
        );
        std::fs::create_dir_all(home.join("files")).unwrap();
        std::fs::create_dir_all(home.join("info")).unwrap();
        std::fs::rename(&a, &in_trash).unwrap();
        let secs = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH))
            .unwrap()
            .as_secs() as i64;
        let date = crate::support::format::local_time(secs).replacen(' ', "T", 1);
        let text = format!("[Trash Info]\nPath={}\nDeletionDate={date}\n", a.display());
        std::fs::write(&info, text).unwrap();
        // The share over the photo's name in the trash alone, as no other test looks there.
        let share = crate::support::test_support::SimulatedShare::over(&in_trash);
        share.loses_answers_from(&in_trash, libc::EIO);
        share.fails_after_step(&in_trash, &[&in_trash], libc::EIO);
        let found = super::delete_jobs_cut_short(&logs);
        drop(share);
        assert!(found[0].1.is_empty(), "marks forgotten: {:?}", found[0].1);
        assert_eq!(let_go(found), 1);
        // The next start finds the photo back at its name, as the log knows it.
        let found = super::delete_jobs_cut_short(&logs);
        assert!(found[0].1.is_empty(), "marks forgotten: {:?}", found[0].1);
        assert_eq!(let_go(found), 1);
        assert!(super::delete_jobs_cut_short(&logs).is_empty());
        let _ = std::fs::remove_file(info);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// An Undo from the trash whose rename a share did and lost the answer of, with the look at
    /// the file's own name failing too, keeps its log, and the next start gives the file its
    /// marks back. Before, the log went with the report, and the marks were held only in the
    /// Undo's memory, which a quit lost.
    #[test]
    fn an_undo_from_the_trash_that_cannot_tell_keeps_its_log() {
        let dir = std::env::temp_dir().join(format!(
            "glimt-test-undo-trash-cannot-tell-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let (trash, x, jobs) = (dir.join("trash"), dir.join("x"), dir.join("jobs"));
        for d in [trash.join("files"), trash.join("info"), x.clone()] {
            std::fs::create_dir_all(d).unwrap();
        }
        let now = std::time::SystemTime::now();
        let secs = now.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let date = crate::support::format::local_time(secs).replacen(' ', "T", 1);
        let (in_trash, a) = (trash.join("files/a.jpg"), x.join("a.jpg"));
        std::fs::write(&in_trash, "a").unwrap();
        let text = format!("[Trash Info]\nPath={}\nDeletionDate={date}\n", a.display());
        std::fs::write(trash.join("info/a.jpg.trashinfo"), text).unwrap();
        let marks = vec![(a.clone(), (1, 2))];
        let files = vec![a.clone()];
        let mut log = super::start_undo_trash_log(&jobs, &files, &marks, None).unwrap();
        let trash_move = crate::files::trash::TrashMove {
            out_without_answer: Default::default(),
            files,
            sidecars: Vec::new(),
            sidecars_left: Vec::new(),
            since: now - std::time::Duration::from_secs(1),
            marks: Default::default(),
            collection: None,
        };
        let dirs = |_: &std::path::Path| vec![(trash.clone(), "/".into(), None)];
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.loses_answers_from(&in_trash, libc::EIO);
        share.fails_after_step(&in_trash, &[&a], libc::EIO);
        let mut note = |step: crate::files::trash::Restoring| log.note(step);
        let crate::files::trash::Restored { back, error, .. } =
            crate::files::trash::restore_noting(&trash_move, dirs, &mut note);
        drop(share);
        assert!(back.is_empty() && error.is_some());
        super::remove_once_written(log.into_log(&back));
        crate::files::file_io::wait_for_queued_writes();
        crate::files::file_io::wait_for_queued_writes();
        let (_, _, found) = super::jobs_cut_short(&jobs);
        let [(_, super::JobDoneBeforeAKill::BackFromTrash(given))] = &found[..] else {
            panic!("{} logs found", found.len());
        };
        assert_eq!(given, &vec![(a, (1, 2))]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// An Undo again of a file whose rename out of the trash may have been done counts it as
    /// back when its own name holds a file with the fingerprint it had in the trash, and the
    /// trash's name is gone. Before, every Undo again failed on the name it had taken, and the
    /// file's marks stayed only in the Undo's memory.
    #[test]
    fn an_undo_again_takes_a_file_out_without_answer_as_back() {
        let dir = std::env::temp_dir().join(format!(
            "glimt-test-undo-trash-again-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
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
            crate::files::trash::restore_noting(&trash_move, dirs, &mut |_| {});
        assert_eq!((back, error), (vec![a], None));
        assert!(crate::files::file_io::is_surely_gone(&info));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Rename Folder and Move Folder to Trash keep a log of the folder, with its inode. Glimt
    /// killed after the folder was renamed or trashed, before the window took the report,
    /// leaves the log, and the next start makes the marks follow the folder's new name, or
    /// forgets them and takes its files out of the collection shown. A folder still where it
    /// was is left alone. Before, these jobs kept no log, and the marks stayed under the old
    /// path, where a later folder of that name showed them.
    #[test]
    fn a_folder_renamed_or_trashed_is_followed_after_a_kill() {
        use super::JobDoneBeforeAKill::{FolderRenamed, FolderTrashed, NothingToFollow};
        let dir =
            std::env::temp_dir().join(format!("glimt-test-folder-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (old, new, jobs) = (dir.join("old"), dir.join("new"), dir.join("jobs"));
        std::fs::create_dir_all(&old).unwrap();
        // A file system that keeps a folder's inode, so that the log notes it.
        crate::files::file_ops::test_mount(&dir, Some("ext4"));
        let found_after_a_kill = |log: crate::files::job_log::JobLog| {
            drop(log);
            let (_, _, mut found) = super::jobs_cut_short(&jobs);
            assert_eq!(found.len(), 1);
            let (log, done) = found.remove(0);
            super::remove_once_written(log);
            crate::files::file_io::wait_for_queued_writes();
            crate::files::file_io::wait_for_queued_writes();
            done
        };
        // Killed before the rename: nothing follows.
        let log = super::start_folder_log(&jobs, &old, Some(&new), None, None).unwrap();
        assert!(matches!(found_after_a_kill(log), NothingToFollow));
        // Killed after it.
        let log = super::start_folder_log(&jobs, &old, Some(&new), None, None).unwrap();
        std::fs::rename(&old, &new).unwrap();
        let done = found_after_a_kill(log);
        assert!(matches!(&done, FolderRenamed(from, to) if *from == old && *to == new));
        // A trashed folder, with another folder made at its path since.
        let collection = dir.join("c.gqv");
        let (inside, kept) = (new.join("a.jpg"), dir.join("kept.jpg"));
        let text = format!("\"{}\"\n\"{}\"\n", inside.display(), kept.display());
        std::fs::write(&collection, text).unwrap();
        let log = super::start_folder_log(&jobs, &new, None, Some(&collection), None).unwrap();
        std::fs::rename(&new, dir.join("in-the-trash")).unwrap();
        std::fs::create_dir(&new).unwrap();
        let done = found_after_a_kill(log);
        assert!(matches!(&done, FolderTrashed(folder) if *folder == new));
        let entries = crate::model::collections::load(&collection).unwrap();
        assert_eq!(entries, vec![kept]);
        assert_eq!(std::fs::read_dir(&jobs).unwrap().count(), 0);
        // A trashed folder whose parent is not there at this start, as on a stick not
        // mounted: the start cannot tell, and leaves the log for a later one.
        let unmounted = dir.join("stick/photos");
        std::fs::create_dir_all(&unmounted).unwrap();
        let log = super::start_folder_log(&jobs, &unmounted, None, None, None).unwrap();
        std::fs::remove_dir_all(dir.join("stick")).unwrap();
        std::fs::create_dir(dir.join("stick")).unwrap();
        super::ON_ANOTHER_DEVICE.with_borrow_mut(|folders| folders.push(dir.join("stick")));
        drop(log);
        let (_, _, found) = super::jobs_cut_short(&jobs);
        assert!(found.is_empty());
        assert_eq!(std::fs::read_dir(&jobs).unwrap().count(), 1);
        // A folder renamed onto a stick that is not mounted at this start: its old path is
        // free, and its new one cannot be told, so the log stays too.
        let (moved, on_stick) = (dir.join("moved"), dir.join("stick2/moved"));
        std::fs::create_dir_all(&moved).unwrap();
        let log = super::start_folder_log(&jobs, &moved, Some(&on_stick), None, None).unwrap();
        std::fs::remove_dir(&moved).unwrap();
        drop(log);
        let (_, _, found) = super::jobs_cut_short(&jobs);
        assert!(found.is_empty());
        assert_eq!(std::fs::read_dir(&jobs).unwrap().count(), 2);
        super::ON_ANOTHER_DEVICE.with_borrow_mut(Vec::clear);
        crate::files::file_ops::test_mount(&dir, None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A start with an empty mount point at the folder of a killed job, as `/mnt/nas` is while
    /// its share is not mounted, cannot tell what the job did there, and keeps the log until the
    /// share is back. Before, the empty folder counted as the one the job wrote to: a folder
    /// trashed from it counted as trashed while it was not seen, and a Move into it as one whose
    /// file never arrived, so that the marks of their files were lost.
    #[test]
    fn a_killed_job_waits_while_its_folder_is_an_empty_mount_point() {
        use super::JobDoneBeforeAKill::FolderTrashed;
        let dir = crate::support::test_support::contract_folder("start-empty-mount-point");
        let (nas, jobs, away) = (dir.join("nas"), dir.join("jobs"), dir.join("away"));
        let (album, a, moved) = (nas.join("Album"), dir.join("a.jpg"), nas.join("a.jpg"));
        std::fs::create_dir_all(&album).unwrap();
        std::fs::create_dir(&away).unwrap();
        std::fs::write(&a, "a").unwrap();
        // Move Folder to Trash of nas/Album, and a Move of a.jpg into nas, both done and killed.
        drop(super::start_folder_log(&jobs, &album, None, None, None).unwrap());
        std::fs::rename(&album, dir.join("in-the-trash")).unwrap();
        let mut log = super::start_move_log(&jobs).unwrap();
        log.note_in_a_test(&a, &moved);
        drop(log);
        std::fs::rename(&a, &moved).unwrap();
        // The share is not mounted: nas is an empty folder on another device.
        std::fs::rename(&moved, away.join("a.jpg")).unwrap();
        super::ON_ANOTHER_DEVICE.with_borrow_mut(|folders| folders.push(nas.clone()));
        let (moves, _, others) = super::jobs_cut_short(&jobs);
        assert!(moves.is_empty(), "the Move was put right without its file");
        assert!(others.is_empty(), "the folder counted as trashed");
        drop(moves);
        assert_eq!(std::fs::read_dir(&jobs).unwrap().count(), 2);
        // The share is back.
        super::ON_ANOTHER_DEVICE.with_borrow_mut(Vec::clear);
        std::fs::rename(away.join("a.jpg"), &moved).unwrap();
        let (moves, _, others) = super::jobs_cut_short(&jobs);
        assert_eq!(moves[0].1, vec![(a.clone(), moved.clone())]);
        assert!(matches!(&others[0].1, FolderTrashed(folder) if *folder == album));
        drop((moves, others));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A start that cannot give the files of a killed Undo from the trash their places back in
    /// the collection shown, which cannot be written, keeps the log for a later start. Before,
    /// the failure was told but the log went, and the places were lost.
    #[test]
    fn an_undo_from_the_trash_whose_collection_cannot_be_written_keeps_its_log() {
        let dir = crate::support::test_support::contract_folder("start-undo-collection");
        // A folder at the collection's name, which no edit can write.
        let collection = dir.join("c.gqv");
        std::fs::create_dir(&collection).unwrap();
        let records = vec![
            super::Record::Shown(collection),
            super::Record::Step {
                number: 0,
                from: dir.join("a.png"),
                to: None,
                fingerprint: None,
            },
            super::Record::Place {
                number: 0,
                index: 0,
            },
            super::Record::Done(0),
        ];
        assert!(super::back_from_the_trash(&records).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A start that cannot look at the old name of a killed Move's file, and cannot tell its
    /// new one either, as on a share that stopped answering and a stick not mounted, keeps the
    /// log. Before, the failed look at the old name counted as "not gone", the pair was left
    /// out, and the log went with the marks of a file that may have moved.
    #[test]
    fn a_killed_move_whose_old_name_cannot_be_looked_at_keeps_its_log() {
        let dir = crate::support::test_support::contract_folder("start-old-name-unread");
        let (nas, jobs, away) = (dir.join("nas"), dir.join("jobs"), dir.join("away"));
        let (a, moved) = (dir.join("a.jpg"), nas.join("a.jpg"));
        std::fs::create_dir_all(&nas).unwrap();
        std::fs::create_dir(&away).unwrap();
        std::fs::write(&a, "a").unwrap();
        let mut log = super::start_move_log(&jobs).unwrap();
        log.note_in_a_test(&a, &moved);
        drop(log);
        std::fs::rename(&a, &moved).unwrap();
        std::fs::rename(&moved, away.join("a.jpg")).unwrap();
        super::ON_ANOTHER_DEVICE.with_borrow_mut(|folders| folders.push(nas.clone()));
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.fails(&a, libc::EIO);
        let (moves, _, _) = super::jobs_cut_short(&jobs);
        drop(share);
        super::ON_ANOTHER_DEVICE.with_borrow_mut(Vec::clear);
        assert!(
            moves.is_empty(),
            "the Move was put right without a look at its names"
        );
        drop(moves);
        assert_eq!(std::fs::read_dir(&jobs).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A start that cannot take a killed delete's files out of the collection shown, which
    /// cannot be written, keeps them in the log for a later start. Before, the failure was told
    /// but the log went, and the collection kept the entries of files that are gone.
    #[test]
    fn a_delete_whose_collection_cannot_be_written_keeps_its_files_in_the_log() {
        let dir = crate::support::test_support::contract_folder("start-delete-collection");
        let (jobs, a, collection) = (dir.join("jobs"), dir.join("a.png"), dir.join("c.gqv"));
        // A folder at the collection's name, which no edit can write.
        std::fs::create_dir(&collection).unwrap();
        std::fs::write(&a, "a").unwrap();
        let mut log = super::start_delete_log(&jobs, "delete", Some(&collection)).unwrap();
        log.note(std::slice::from_ref(&a));
        std::fs::remove_file(&a).unwrap();
        log.note_done(std::slice::from_ref(&a));
        drop(log);
        let (_, deletes, _) = super::jobs_cut_short(&jobs);
        assert_eq!(deletes[0].1, vec![a.clone()]);
        deletes
            .into_iter()
            .for_each(|(log, _)| log.remove_once_forgotten());
        crate::files::file_io::wait_for_queued_writes();
        crate::files::file_io::wait_for_queued_writes();
        let _ = crate::files::file_io::take_saves_failed();
        let (_, deletes, _) = super::jobs_cut_short(&jobs);
        assert_eq!(
            deletes.len(),
            1,
            "the log went with the collection not written"
        );
        assert_eq!(deletes[0].1, vec![a.clone()]);
        drop(deletes);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A start that cannot take a folder that a killed Move Folder to Trash trashed out of the
    /// collection shown, which cannot be written, keeps the log for a later start. Before, the
    /// failure was told but the log went.
    #[test]
    fn a_folder_trashed_whose_collection_cannot_be_written_keeps_its_log() {
        let dir = crate::support::test_support::contract_folder("start-folder-collection");
        let (jobs, album, collection) = (dir.join("jobs"), dir.join("Album"), dir.join("c.gqv"));
        // A folder at the collection's name, which no edit can write.
        std::fs::create_dir(&collection).unwrap();
        std::fs::create_dir(&album).unwrap();
        drop(super::start_folder_log(&jobs, &album, None, Some(&collection), None).unwrap());
        std::fs::remove_dir(&album).unwrap();
        let (_, _, others) = super::jobs_cut_short(&jobs);
        let _ = crate::files::file_io::take_saves_failed();
        assert!(
            others.is_empty(),
            "the log went with the collection not written"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A Rename Many cut short on a stick that is not mounted at the next start, where its
    /// mount point is an empty folder, keeps its plan when the user asks to put it right. Before,
    /// each name there was not found, counted as nothing of the plan's to rename, and the plan
    /// went, so that the files under hidden names on the stick had no plan to put them right.
    #[test]
    fn a_rename_cut_short_on_an_empty_mount_point_keeps_its_plan() {
        let dir = crate::support::test_support::contract_folder("start-rename-mount-point");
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
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A log found at the start that no reader read surely has no proof that it may go
    /// (`Sure`), so the removal after the writes leaves it on disk for a later start.
    #[test]
    fn a_found_log_not_read_surely_stays() {
        let dir = crate::support::test_support::contract_folder("start-not-read-surely");
        let log = super::JobLog::start_new(&dir.join("jobs"), "move", &[]).unwrap();
        let (path, file) = log.into_path_and_file();
        super::remove_once_written(super::JobLog::found(path.clone(), file));
        crate::files::file_io::wait_for_queued_writes();
        crate::files::file_io::wait_for_queued_writes();
        assert!(path.exists(), "a log not read surely was removed");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Makes a folder of its own for a test about a FAT card, with `card` in it as a card mounted
    /// there, and returns the folder, the card and the folder of the logs.
    fn fat_card(name: &str) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
        let temporary = format!("glimt-test-fat-card-{name}-{}", std::process::id());
        let dir = std::env::temp_dir().join(temporary);
        let _ = std::fs::remove_dir_all(&dir);
        let (card, logs) = (dir.join("card"), dir.join("logs"));
        std::fs::create_dir_all(&card).unwrap();
        crate::files::file_ops::test_mount(&card, Some("vfat"));
        (dir, card, logs)
    }

    /// Gives the card at `card` the volume `volume` in this test, or none.
    fn card_volume(card: &std::path::Path, volume: Option<&str>) {
        super::TEST_VOLUMES.with_borrow_mut(|volumes| {
            volumes.clear();
            volumes.extend(volume.map(|v| (card.to_path_buf(), v.into())));
        })
    }

    /// Gives the card at `card` the medium `medium` in this test, or none.
    fn card_medium(card: &std::path::Path, medium: Option<&str>) {
        super::TEST_MEDIA.with_borrow_mut(|media| {
            media.clear();
            media.extend(medium.map(|m| (card.to_path_buf(), m.into())));
        })
    }

    /// Takes the test's card and its folder away.
    fn remove_fat_card(dir: &std::path::Path, card: &std::path::Path) {
        card_volume(card, None);
        card_medium(card, None);
        crate::files::file_ops::test_mount(card, None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A killed delete on a FAT card, whose folder has no lasting inode, is told from another
    /// card mounted at the same path by the card's volume. The start forgets the marks of the
    /// file that went only while the card the log noted is there, and keeps the log while
    /// another card is, or one whose volume cannot be found. Before, the device alone was
    /// compared, which two cards in one reader share, so the marks of another card's file at the
    /// same path were forgotten (#266).
    #[test]
    fn a_killed_delete_on_a_fat_card_is_told_from_another_card_by_its_volume() {
        let (dir, card, logs) = fat_card("start-fat-card");
        let (a, b) = (card.join("a.png"), card.join("b.png"));
        std::fs::write(&b, "b").unwrap();
        card_volume(&card, Some("1111-AAAA"));
        let mut log = super::start_delete_log(&logs, "trash", None).unwrap();
        log.note(&[a.clone(), b.clone()]);
        drop(log);
        for volume in [Some("2222-BBBB"), None] {
            card_volume(&card, volume);
            let found = super::delete_jobs_cut_short(&logs);
            assert!(found[0].1.is_empty(), "{volume:?}: {:?}", found[0].1);
            assert_eq!(let_go(found), 1);
        }
        card_volume(&card, Some("1111-AAAA"));
        let found = super::delete_jobs_cut_short(&logs);
        assert_eq!(found[0].1, std::slice::from_ref(&a));
        assert_eq!(let_go(found), 1);
        assert!(super::delete_jobs_cut_short(&logs).is_empty());
        remove_fat_card(&dir, &card);
    }

    /// A card pulled out while a start looks at the names of a killed Move to Trash on it, after
    /// it looked at the card's folder, keeps the log and the files' marks: the folder, looked at
    /// again after the names, is then an empty mount point on another device. Before, the first
    /// look at the folder stood for all its names, which then answered NotFound, so their
    /// marks were forgotten and the log was removed. A trashed folder's own look that changed
    /// so keeps its log too, where its name's look alone took it for trashed.
    #[test]
    fn a_card_pulled_out_while_a_start_looks_at_its_names_keeps_the_log() {
        let (dir, card, logs) = fat_card("start-card-pulled");
        let (a, b) = (card.join("a.png"), card.join("b.png"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        card_volume(&card, Some("1111-AAAA"));
        let mut log = super::start_delete_log(&logs, "trash", None).unwrap();
        log.note(&[a.clone(), b.clone()]);
        drop(log);
        let pulled = card.clone();
        super::BEFORE_THE_NAMES.set(Some(Box::new(move || {
            std::fs::remove_file(pulled.join("a.png")).unwrap();
            std::fs::remove_file(pulled.join("b.png")).unwrap();
            card_volume(&pulled, None);
            super::ON_ANOTHER_DEVICE.with_borrow_mut(|moved| moved.push(pulled));
        })));
        let found = super::delete_jobs_cut_short(&logs);
        super::ON_ANOTHER_DEVICE.with_borrow_mut(Vec::clear);
        assert!(found[0].1.is_empty(), "marks forgotten: {:?}", found[0].1);
        assert_eq!(let_go(found), 1);
        assert_eq!(
            super::delete_jobs_cut_short(&logs).len(),
            1,
            "the log was removed"
        );
        std::fs::remove_dir_all(&logs).unwrap();
        // A Move Folder to Trash of a folder on the card, whose folder answers from another
        // device after its first look while its name is still there, is not taken as trashed.
        let album = card.join("album");
        std::fs::create_dir(&album).unwrap();
        card_volume(&card, Some("1111-AAAA"));
        drop(super::start_folder_log(&logs, &album, None, None, None).unwrap());
        let pulled = album.clone();
        super::BEFORE_THE_NAMES.set(Some(Box::new(move || {
            super::ON_ANOTHER_DEVICE.with_borrow_mut(|moved| moved.push(pulled));
        })));
        let (_, _, found) = super::jobs_cut_short(&logs);
        super::ON_ANOTHER_DEVICE.with_borrow_mut(Vec::clear);
        assert!(found.is_empty(), "taken as trashed");
        assert_eq!(std::fs::read_dir(&logs).unwrap().count(), 1);
        remove_fat_card(&dir, &card);
    }

    /// A start that reads a killed delete of many files on one card reads the volumes once,
    /// not once or twice for each file, whether it finds the card's volume, finds none or cannot
    /// read them. Before, /dev/disk/by-uuid was read for each name, about a million times for a
    /// log of 500,000 files, and later still for each name where no volume was found.
    #[test]
    fn a_start_looks_up_a_folders_volume_once() {
        let (dir, card, logs) = fat_card("start-volume-once");
        let files: Vec<_> = (0..200).map(|i| card.join(format!("{i}.png"))).collect();
        card_volume(&card, Some("1111-AAAA"));
        // A medium of this boot not known at the start, so that the log stays where no volume
        // can be read.
        card_medium(&card, Some("b007:1"));
        let mut log = super::start_delete_log(&logs, "trash", None).unwrap();
        log.note(&files);
        drop(log);
        card_medium(&card, None);
        for (volume, unreadable) in [(None, false), (Some("1111-AAAA"), true)] {
            card_volume(&card, volume);
            super::VOLUMES_UNREADABLE.set(unreadable);
            super::VOLUME_LOOKS.set(0);
            let found = super::delete_jobs_cut_short(&logs);
            assert!(found[0].1.is_empty(), "{volume:?} {unreadable}");
            assert_eq!(super::VOLUME_LOOKS.get(), 1, "{volume:?} {unreadable}");
            assert_eq!(let_go(found), 1);
        }
        super::VOLUMES_UNREADABLE.set(false);
        card_volume(&card, Some("1111-AAAA"));
        super::VOLUME_LOOKS.set(0);
        let found = super::delete_jobs_cut_short(&logs);
        assert_eq!(found[0].1.len(), files.len());
        assert_eq!(super::VOLUME_LOOKS.get(), 1);
        assert_eq!(let_go(found), 1);
        remove_fat_card(&dir, &card);
    }

    /// A killed delete on a FAT card plugged in again under another device number, with the
    /// same volume, finishes its log, while another card under the old device number still keeps
    /// it. Before, the device was compared beside the volume, so such a log stayed until the card
    /// got its old device number again.
    #[test]
    fn a_fat_card_back_under_another_device_number_finishes_its_log() {
        let (dir, card, logs) = fat_card("start-fat-card-device");
        let (a, b) = (card.join("a.png"), card.join("b.png"));
        std::fs::write(&b, "b").unwrap();
        card_volume(&card, Some("1111-AAAA"));
        let mut log = super::start_delete_log(&logs, "trash", None).unwrap();
        log.note(&[a.clone(), b.clone()]);
        drop(log);
        card_volume(&card, Some("2222-BBBB"));
        let found = super::delete_jobs_cut_short(&logs);
        assert!(found[0].1.is_empty(), "{:?}", found[0].1);
        assert_eq!(let_go(found), 1);
        card_volume(&card, Some("1111-AAAA"));
        super::ON_ANOTHER_DEVICE.with_borrow_mut(|folders| folders.push(card.clone()));
        let found = super::delete_jobs_cut_short(&logs);
        super::ON_ANOTHER_DEVICE.with_borrow_mut(Vec::clear);
        assert_eq!(found[0].1, std::slice::from_ref(&a));
        assert_eq!(let_go(found), 1);
        assert!(super::delete_jobs_cut_short(&logs).is_empty());
        remove_fat_card(&dir, &card);
    }

    /// A killed delete of a folder's files on a FAT card, whose folder is gone at the next start
    /// while another card is at the same path in the same reader, cannot tell: the folder may
    /// only be missing from the other card. Before, the device alone was asked, and the files
    /// counted as gone (#266).
    #[test]
    fn a_folder_gone_from_a_fat_card_is_told_from_another_card_by_its_volume() {
        let (dir, card, logs) = fat_card("start-fat-card-gone");
        let sub = card.join("sub");
        std::fs::create_dir(&sub).unwrap();
        let a = sub.join("a.png");
        card_volume(&card, Some("1111-AAAA"));
        let mut log = super::start_delete_log(&logs, "trash", None).unwrap();
        log.note(std::slice::from_ref(&a));
        drop(log);
        std::fs::remove_dir(&sub).unwrap();
        card_volume(&card, Some("2222-BBBB"));
        let found = super::delete_jobs_cut_short(&logs);
        assert!(found[0].1.is_empty(), "{:?}", found[0].1);
        assert_eq!(let_go(found), 1);
        card_volume(&card, Some("1111-AAAA"));
        let found = super::delete_jobs_cut_short(&logs);
        assert_eq!(found[0].1, std::slice::from_ref(&a));
        assert_eq!(let_go(found), 1);
        remove_fat_card(&dir, &card);
    }

    /// A Move killed after a photo left a FAT card, read while another card with a photo of the
    /// same name is at the same path, follows the photo by its new name. Before, the photo at
    /// the old name counted as the one that stayed, and its marks never followed the photo that
    /// went (#266).
    #[test]
    fn a_killed_move_from_a_fat_card_is_told_from_another_card_by_its_volume() {
        let (dir, card, logs) = fat_card("start-fat-card-move");
        let to = dir.join("to");
        std::fs::create_dir(&to).unwrap();
        let (from, moved) = (card.join("a.jpg"), to.join("a.jpg"));
        std::fs::write(&from, "the card's").unwrap();
        card_volume(&card, Some("1111-AAAA"));
        let mut log = super::start_move_log(&logs).unwrap();
        log.note_in_a_test(&from, &moved);
        std::fs::rename(&from, &moved).unwrap();
        drop(log);
        card_volume(&card, Some("2222-BBBB"));
        std::fs::write(&from, "another card's").unwrap();
        let found = super::move_jobs_cut_short(&logs);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].1, [(from.clone(), moved.clone())]);
        drop(found);
        remove_fat_card(&dir, &card);
    }

    /// A killed Move or delete on a FAT card, read while a card whose volume cannot be found is
    /// at the same path with a photo of the same name, keeps its log, and the start reads it
    /// again once the card it noted is back. Before, a volume not found counted as the same
    /// card, so the other card's photo counted as the one that stayed, and the log went with
    /// the marks of the photo that left (#266).
    #[test]
    fn a_fat_card_whose_volume_cannot_be_found_keeps_the_log() {
        let (dir, card, logs) = fat_card("start-fat-card-no-volume");
        let to = dir.join("to");
        std::fs::create_dir(&to).unwrap();
        let (from, moved, deleted) = (card.join("a.jpg"), to.join("a.jpg"), card.join("b.jpg"));
        std::fs::write(&from, "the card's").unwrap();
        card_volume(&card, Some("1111-AAAA"));
        let mut log = super::start_move_log(&logs).unwrap();
        log.note_in_a_test(&from, &moved);
        std::fs::rename(&from, &moved).unwrap();
        drop(log);
        let mut log = super::start_delete_log(&logs, "trash", None).unwrap();
        log.note(std::slice::from_ref(&deleted));
        drop(log);
        card_volume(&card, None);
        std::fs::write(&from, "another card's").unwrap();
        std::fs::write(&deleted, "another card's").unwrap();
        assert!(super::move_jobs_cut_short(&logs).is_empty());
        assert_eq!(let_go(super::delete_jobs_cut_short(&logs)), 1);
        std::fs::remove_file(&from).unwrap();
        std::fs::remove_file(&deleted).unwrap();
        card_volume(&card, Some("1111-AAAA"));
        let found = super::move_jobs_cut_short(&logs);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].1, [(from.clone(), moved.clone())]);
        drop(found);
        let found = super::delete_jobs_cut_short(&logs);
        assert_eq!(found[0].1, std::slice::from_ref(&deleted));
        assert_eq!(let_go(found), 1);
        remove_fat_card(&dir, &card);
    }

    /// A Move Folder to Trash killed on a FAT card, read while another card with a folder of the
    /// same name is at the same path, keeps its log, and follows the folder once its own card is
    /// back. Before, any folder at the path counted as the one that stayed, and the log went
    /// (#266).
    #[test]
    fn a_folder_trashed_on_a_fat_card_is_told_from_another_card_by_its_volume() {
        use super::JobDoneBeforeAKill::FolderTrashed;
        let (dir, card, logs) = fat_card("start-fat-card-folder");
        let album = card.join("album");
        std::fs::create_dir(&album).unwrap();
        card_volume(&card, Some("1111-AAAA"));
        drop(super::start_folder_log(&logs, &album, None, None, None).unwrap());
        std::fs::remove_dir(&album).unwrap();
        card_volume(&card, Some("2222-BBBB"));
        std::fs::create_dir(&album).unwrap();
        let (_, _, found) = super::jobs_cut_short(&logs);
        assert!(found.is_empty());
        assert_eq!(std::fs::read_dir(&logs).unwrap().count(), 1);
        std::fs::remove_dir(&album).unwrap();
        card_volume(&card, Some("1111-AAAA"));
        let (_, _, mut found) = super::jobs_cut_short(&logs);
        assert_eq!(found.len(), 1);
        let (log, done) = found.remove(0);
        assert!(matches!(&done, FolderTrashed(folder) if *folder == album));
        super::remove_once_written(log);
        crate::files::file_io::wait_for_queued_writes();
        crate::files::file_io::wait_for_queued_writes();
        remove_fat_card(&dir, &card);
    }

    /// A killed delete on an ext4 stick, plugged in again under another device number with the
    /// same volume, finishes its log. Before, only FAT and exFAT noted a volume, so the device
    /// was compared, and the log stayed until the stick got its old device number again.
    #[test]
    fn an_ext4_stick_back_under_another_device_number_finishes_its_log() {
        let (dir, card, logs) = fat_card("start-ext4-device");
        crate::files::file_ops::test_mount(&card, Some("ext4"));
        let a = card.join("a.png");
        card_volume(&card, Some("aaaa-1111"));
        let mut log = super::start_delete_log(&logs, "trash", None).unwrap();
        log.note(std::slice::from_ref(&a));
        drop(log);
        super::ON_ANOTHER_DEVICE.with_borrow_mut(|folders| folders.push(card.clone()));
        let found = super::delete_jobs_cut_short(&logs);
        super::ON_ANOTHER_DEVICE.with_borrow_mut(Vec::clear);
        assert_eq!(found[0].1, std::slice::from_ref(&a));
        assert_eq!(let_go(found), 1);
        remove_fat_card(&dir, &card);
    }

    /// A Move killed after a photo left a folder on an ext4 stick, whose folder was deleted and
    /// made again with a photo of the same name before the stick came back under another device
    /// number, follows the photo by its new name: the volume is the noted one, but the folder's
    /// inode is not. The volume alone would take the new folder for the noted one, and its
    /// later photo for the one that stayed.
    #[test]
    fn a_folder_made_again_on_the_noted_volume_is_another_folder() {
        let (dir, card, logs) = fat_card("start-ext4-made-again");
        crate::files::file_ops::test_mount(&card, Some("ext4"));
        let (sub, to) = (card.join("sub"), dir.join("to"));
        std::fs::create_dir(&sub).unwrap();
        std::fs::create_dir(&to).unwrap();
        let (from, moved) = (sub.join("a.jpg"), to.join("a.jpg"));
        std::fs::write(&from, "the stick's").unwrap();
        card_volume(&card, Some("aaaa-1111"));
        let mut log = super::start_move_log(&logs).unwrap();
        log.note_in_a_test(&from, &moved);
        std::fs::rename(&from, &moved).unwrap();
        drop(log);
        // The old folder is kept under another name, so that the new one cannot get its inode.
        std::fs::rename(&sub, card.join("old-sub")).unwrap();
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(&from, "a later photo").unwrap();
        super::ON_ANOTHER_DEVICE.with_borrow_mut(|folders| folders.push(sub.clone()));
        let found = super::move_jobs_cut_short(&logs);
        super::ON_ANOTHER_DEVICE.with_borrow_mut(Vec::clear);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].1, [(from.clone(), moved.clone())]);
        drop(found);
        remove_fat_card(&dir, &card);
    }

    /// A killed delete on an ext4 stick, read while another stick with another volume is at the
    /// same path under the old device number, keeps the marks and the log. Before, the device
    /// was compared alone, and the other stick's missing file counted as deleted.
    #[test]
    fn another_volume_under_the_old_device_number_is_another_disk() {
        let (dir, card, logs) = fat_card("start-ext4-other");
        crate::files::file_ops::test_mount(&card, Some("ext4"));
        let a = card.join("a.png");
        card_volume(&card, Some("aaaa-1111"));
        let mut log = super::start_delete_log(&logs, "trash", None).unwrap();
        log.note(std::slice::from_ref(&a));
        drop(log);
        card_volume(&card, Some("bbbb-2222"));
        let found = super::delete_jobs_cut_short(&logs);
        assert!(found[0].1.is_empty(), "{:?}", found[0].1);
        assert_eq!(let_go(found), 1);
        remove_fat_card(&dir, &card);
    }

    /// A killed delete on a card in a reader, or a stick, whose volume could not be noted, keeps
    /// the marks and the log while the folder's device number is the only thing that tells it,
    /// whether the file's folder is there or gone: another card in the same reader, or another
    /// stick at the same port, gets that number too. Off a block device, as on a share, the
    /// number is the share's own, and the start finishes the log. Before, the number alone was
    /// compared, and the marks of the files missing from another card were forgotten (#179,
    /// #266, #270).
    #[test]
    fn a_block_device_number_alone_tells_no_card_from_another() {
        let (dir, card, logs) = fat_card("start-block-device");
        let (sub, b) = (card.join("sub"), card.join("b.png"));
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(&b, "b").unwrap();
        let (a, c) = (card.join("a.png"), sub.join("c.png"));
        let mut log = super::start_delete_log(&logs, "trash", None).unwrap();
        log.note(&[a.clone(), b.clone(), c.clone()]);
        drop(log);
        std::fs::remove_dir(&sub).unwrap();
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(|on| on.push(card.clone()));
        let found = super::delete_jobs_cut_short(&logs);
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(Vec::clear);
        assert!(found[0].1.is_empty(), "{:?}", found[0].1);
        assert_eq!(let_go(found), 1);
        let found = super::delete_jobs_cut_short(&logs);
        assert_eq!(found[0].1, [a, c]);
        assert_eq!(let_go(found), 1);
        remove_fat_card(&dir, &card);
    }

    /// A Move, a delete and a Move Folder to Trash killed on a FAT card, where no volume can be
    /// read, as in the Flatpak's sandbox, finish at the next start while the card noted, told by
    /// its medium, is there: the Move follows its photo that went and leaves the one still on the
    /// card, the delete forgets the marks of its files, also of one in a folder gone since, and
    /// the folder counts as trashed. Before, the card's folders, which keep no lasting inode,
    /// could never be told on a block device, and each log stayed for ever, with the marks at the
    /// card's old names.
    #[test]
    fn a_job_killed_on_a_fat_card_finishes_where_no_volume_can_be_read() {
        use super::JobDoneBeforeAKill::FolderTrashed;
        let (dir, card, logs) = fat_card("start-fat-card-no-volumes");
        card_medium(&card, Some("b007:7"));
        let (sub, album, to) = (card.join("sub"), card.join("album"), dir.join("to"));
        for folder in [&sub, &album, &to] {
            std::fs::create_dir(folder).unwrap();
        }
        let (from, moved) = (card.join("a.jpg"), to.join("a.jpg"));
        let (stayed, not_moved) = (card.join("d.jpg"), to.join("d.jpg"));
        std::fs::write(&from, "the card's").unwrap();
        std::fs::write(&stayed, "not moved yet").unwrap();
        let mut log = super::start_move_log(&logs).unwrap();
        log.note_in_a_test(&from, &moved);
        std::fs::rename(&from, &moved).unwrap();
        // The kill came before this step's file went, so the start must tell its folder.
        log.note_in_a_test(&stayed, &not_moved);
        drop(log);
        let (b, c) = (card.join("b.png"), sub.join("c.png"));
        let mut log = super::start_delete_log(&logs, "trash", None).unwrap();
        log.note(&[b.clone(), c.clone()]);
        drop(log);
        drop(super::start_folder_log(&logs, &album, None, None, None).unwrap());
        std::fs::remove_dir(&sub).unwrap();
        std::fs::remove_dir(&album).unwrap();
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(|on| on.push(card.clone()));
        super::VOLUMES_UNREADABLE.set(true);
        let (moves, deletes, mut others) = super::jobs_cut_short(&logs);
        super::VOLUMES_UNREADABLE.set(false);
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(Vec::clear);
        assert_eq!(moves.len(), 1);
        let (log, went) = moves.into_iter().next().unwrap();
        assert_eq!(went, [(from, moved)]);
        log.remove_once_followed();
        assert_eq!(deletes[0].1, [b, c]);
        assert_eq!(let_go(deletes), 1);
        assert_eq!(others.len(), 1);
        let (log, done) = others.remove(0);
        assert!(matches!(&done, FolderTrashed(folder) if *folder == album));
        super::remove_once_written(log);
        crate::files::file_io::wait_for_queued_writes();
        crate::files::file_io::wait_for_queued_writes();
        remove_fat_card(&dir, &card);
    }

    /// A killed delete on a FAT card is told from another card in the same reader, at the same
    /// path and device number, by the card's medium where the volumes cannot be read at the
    /// start: in the Flatpak's sandbox, where no volume was noted either (#305), and where an
    /// entry of /dev/disk/by-uuid could not be read, at the job or only at the start (#306). The
    /// start forgets the marks of the file that went only while the card noted is there, and
    /// keeps the log while another card is, or one whose medium is not known. Before, the device
    /// alone told it there, and the marks of another card's file at the same path were
    /// forgotten, or a log with a volume noted stayed although its card was there.
    #[test]
    fn a_killed_delete_on_a_fat_card_is_told_by_its_medium_where_no_volume_can_be_read() {
        let (dir, card, logs) = fat_card("start-fat-card-medium");
        let (a, b) = (card.join("a.png"), card.join("b.png"));
        std::fs::write(&b, "b").unwrap();
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(|on| on.push(card.clone()));
        for volume_at_the_job in [None, Some("1111-AAAA")] {
            card_volume(&card, volume_at_the_job);
            card_medium(&card, Some("b007:1"));
            let mut log = super::start_delete_log(&logs, "trash", None).unwrap();
            log.note(&[a.clone(), b.clone()]);
            drop(log);
            super::VOLUMES_UNREADABLE.set(true);
            for medium in [Some("b007:2"), None] {
                card_medium(&card, medium);
                let found = super::delete_jobs_cut_short(&logs);
                assert!(found[0].1.is_empty(), "{volume_at_the_job:?} {medium:?}");
                assert_eq!(let_go(found), 1);
            }
            card_medium(&card, Some("b007:1"));
            let found = super::delete_jobs_cut_short(&logs);
            super::VOLUMES_UNREADABLE.set(false);
            assert_eq!(
                found[0].1,
                std::slice::from_ref(&a),
                "{volume_at_the_job:?}"
            );
            assert_eq!(let_go(found), 1);
            assert!(super::delete_jobs_cut_short(&logs).is_empty());
        }
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(Vec::clear);
        remove_fat_card(&dir, &card);
    }

    /// A killed delete on a FAT card, read where no volume can be read, as in the Flatpak, is
    /// told by its device as in Glimt 0.97 when its medium was noted in an earlier boot, or not
    /// at all, as in a log of 0.97. A job killed by a power cut is read in a new boot, where
    /// the kernel numbers the cards again, so the medium cannot tell. Before, such a log stayed
    /// for good, told at every start, and the marks of its files were never forgotten.
    #[test]
    fn a_killed_delete_on_a_fat_card_read_in_a_new_boot_is_told_by_its_device() {
        let (dir, card, logs) = fat_card("start-fat-card-new-boot");
        let (a, b) = (card.join("a.png"), card.join("b.png"));
        std::fs::write(&b, "b").unwrap();
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(|on| on.push(card.clone()));
        super::VOLUMES_UNREADABLE.set(true);
        for medium_at_the_job in [Some("0ld-b007:1"), None] {
            for medium_now in [Some("b007:1"), None] {
                card_medium(&card, medium_at_the_job);
                let mut log = super::start_delete_log(&logs, "trash", None).unwrap();
                log.note(&[a.clone(), b.clone()]);
                drop(log);
                card_medium(&card, medium_now);
                let found = super::delete_jobs_cut_short(&logs);
                let what = format!("{medium_at_the_job:?} {medium_now:?}");
                assert_eq!(found[0].1, std::slice::from_ref(&a), "{what}");
                assert_eq!(let_go(found), 1);
                assert!(super::delete_jobs_cut_short(&logs).is_empty(), "{what}");
            }
        }
        super::VOLUMES_UNREADABLE.set(false);
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(Vec::clear);
        remove_fat_card(&dir, &card);
    }

    /// A start that keeps logs because it cannot tell what their jobs had done says so once,
    /// with the folder of the logs, and a start that finishes them says nothing. Before, such a
    /// log stayed unseen, for ever where the start could never tell. The names the logs hold are
    /// given to be held back before the start looks, and those that the logs kept still hold
    /// are returned to stay held: before, the window let the user rename a photo meanwhile, and
    /// its marks stayed at its old name (R3-1). Risk: c.png, which the start found gone in a
    /// folder it could tell, stayed held for the rest of the session, and refused every act
    /// (R5-1).
    #[test]
    fn logs_kept_for_a_later_start_are_told_once() {
        let (dir, card, logs) = fat_card("start-kept-told");
        let (a, c) = (card.join("a.png"), dir.join("c.png"));
        for _ in 0..2 {
            let mut log = super::start_delete_log(&logs, "trash", None).unwrap();
            log.note(&[a.clone(), c.clone()]);
            drop(log);
        }
        crate::files::file_io::take_saves_failed();
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(|on| on.push(card.clone()));
        let mut held = Vec::new();
        let ((_, found, _), _, kept) = super::jobs_cut_short_holding_their_names(
            &super::JobsFolder::in_a_test(&logs),
            |names| held = names,
        );
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(Vec::clear);
        assert_eq!(let_go(found), 2);
        assert_eq!(held, [a.clone(), c.clone(), a.clone(), c]);
        assert_eq!(
            kept,
            [a.clone(), a.clone()],
            "a name the start decided is held"
        );
        let told = crate::files::file_io::take_saves_failed();
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(told[0].contains("could not finish"), "{told:?}");
        let logs = super::JobsFolder::in_a_test(&logs);
        let ((_, found, _), _, kept) = super::jobs_cut_short_holding_their_names(&logs, |_| {});
        assert!(kept.is_empty());
        assert_eq!(let_go(found), 2);
        let told = crate::files::file_io::take_saves_failed();
        assert!(told.is_empty(), "{told:?}");
        remove_fat_card(&dir, &card);
    }

    /// A start that reads a log of a card with a volume noted looks up the card's volume afresh
    /// before it takes a folder for the one noted, so that a card swapped during the start, with
    /// the same device number, is not taken for it. Before, the volumes were read once for the
    /// log, and the swapped card passed for the one they named (#284).
    #[test]
    fn a_card_swapped_during_a_start_is_not_taken_for_the_one_noted() {
        use std::os::unix::fs::MetadataExt;
        let (dir, card, _) = fat_card("start-card-swapped");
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

    /// A killed delete on a card or stick is not taken for done while another medium is in the
    /// same reader or port in the same boot, though it has the volume noted, as a card cloned
    /// with dd has (#272), or the lasting inode noted where no volume can be read, as the top
    /// folder of every ext4 stick has in the Flatpak's sandbox (#314). The log waits until the
    /// medium noted is back. Before, the volume or the inode alone told the disk, and the marks
    /// of another card's file at the same path were forgotten.
    /// Risk: a killed delete on one card forgets the marks of another card's file at that path.
    #[test]
    fn another_medium_in_the_same_boot_is_not_taken_for_the_one_noted() {
        let (dir, card, logs) = fat_card("start-another-medium");
        let (a, b) = (card.join("a.png"), card.join("b.png"));
        std::fs::write(&b, "b").unwrap();
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(|on| on.push(card.clone()));
        for (kind, volume) in [("vfat", Some("1111-AAAA")), ("ext4", None)] {
            crate::files::file_ops::test_mount(&card, Some(kind));
            super::VOLUMES_UNREADABLE.set(volume.is_none());
            card_volume(&card, volume);
            card_medium(&card, Some("b007:1"));
            let mut log = super::start_delete_log(&logs, "trash", None).unwrap();
            log.note(&[a.clone(), b.clone()]);
            drop(log);
            card_medium(&card, Some("b007:2"));
            let found = super::delete_jobs_cut_short(&logs);
            assert!(found[0].1.is_empty(), "{kind}: {:?}", found[0].1);
            assert_eq!(let_go(found), 1);
            card_medium(&card, Some("b007:1"));
            let found = super::delete_jobs_cut_short(&logs);
            assert_eq!(found[0].1, std::slice::from_ref(&a), "{kind}");
            assert_eq!(let_go(found), 1);
            assert!(super::delete_jobs_cut_short(&logs).is_empty(), "{kind}");
        }
        super::VOLUMES_UNREADABLE.set(false);
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(Vec::clear);
        remove_fat_card(&dir, &card);
    }

    /// A killed delete on a FAT card whose volume was noted, read in a later boot where no
    /// volume can be read, as after a switch to the Flatpak, is told by its device, as one
    /// without a volume noted is. Before, only the medium could tell it there, which a new boot
    /// numbers anew, so the log stayed for good, told at every start (#278).
    /// Risk: a killed delete's log on a FAT card stays for good, told at every start.
    #[test]
    fn a_card_whose_volume_cannot_be_found_in_a_later_boot_is_told_by_its_device() {
        let (dir, card, logs) = fat_card("start-volume-later-boot");
        let (a, b) = (card.join("a.png"), card.join("b.png"));
        std::fs::write(&b, "b").unwrap();
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(|on| on.push(card.clone()));
        for medium_at_the_job in [Some("0ld-b007:1"), None] {
            card_volume(&card, Some("1111-AAAA"));
            card_medium(&card, medium_at_the_job);
            let mut log = super::start_delete_log(&logs, "trash", None).unwrap();
            log.note(&[a.clone(), b.clone()]);
            drop(log);
            card_volume(&card, None);
            card_medium(&card, Some("b007:1"));
            super::VOLUMES_UNREADABLE.set(true);
            let found = super::delete_jobs_cut_short(&logs);
            super::VOLUMES_UNREADABLE.set(false);
            assert_eq!(
                found[0].1,
                std::slice::from_ref(&a),
                "{medium_at_the_job:?}"
            );
            assert_eq!(let_go(found), 1);
            assert!(super::delete_jobs_cut_short(&logs).is_empty());
        }
        super::ON_A_BLOCK_DEVICE.with_borrow_mut(Vec::clear);
        remove_fat_card(&dir, &card);
    }

    /// A killed delete in a folder of a bind mount of another folder of the same disk, read
    /// while the bind is not mounted, keeps its log: the folder is gone from the empty mount
    /// point, which is on the device, the volume and the medium noted. The start forgets the
    /// marks only once the bind is back and the folder is surely deleted. Before, the folder
    /// counted as deleted, and the marks of its files, still there behind the bind, were
    /// forgotten (#270).
    /// Risk: the marks of files behind a bind mount not mounted are forgotten as deleted.
    #[test]
    fn a_folder_behind_a_bind_mount_not_mounted_is_not_taken_for_deleted() {
        let temporary = format!("glimt-test-bind-not-mounted-{}", std::process::id());
        let dir = std::env::temp_dir().join(temporary);
        let _ = std::fs::remove_dir_all(&dir);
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
        let mut log = super::start_delete_log(&logs, "trash", None).unwrap();
        log.note(std::slice::from_ref(&a));
        drop(log);
        std::fs::remove_dir(&folder).unwrap();
        // The bind is not mounted: its mount point shows itself on the disk above.
        showing("/home/u/photos");
        let found = super::delete_jobs_cut_short(&logs);
        assert!(found[0].1.is_empty(), "{:?}", found[0].1);
        assert_eq!(let_go(found), 1);
        showing("/srv/photos");
        let found = super::delete_jobs_cut_short(&logs);
        assert_eq!(found[0].1, std::slice::from_ref(&a));
        assert_eq!(let_go(found), 1);
        super::TEST_MOUNTS_SHOWING.with_borrow_mut(Vec::clear);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A temporary folder of its own for one of the tests below, made anew.
    fn mutants_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "glimt-test-journal-left-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A Finish that fails, and whose undo of its own steps leaves a file stuck, counts both files
    /// as left, so that the plan stays for them. Counted as nothing left, the plan would go with
    /// a file under a name the plan alone knows.
    #[test]
    fn a_finish_whose_undo_is_stuck_counts_the_stuck_file() {
        let dir = mutants_dir("finish-stuck");
        let (a, b, c, d) = (dir.join("a"), dir.join("b"), dir.join("c"), dir.join("d"));
        for name in [&a, &c, &d] {
            std::fs::write(name, "x").unwrap();
        }
        // a → b is done, c → d is refused (d is taken), and the look at b fails after a's step,
        // so the undo of a → b is stuck.
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.fails_after_step(&a, &[&b], libc::EIO);
        let moves = [(a.clone(), b.clone()), (c.clone(), d.clone())];
        let finished = super::finish(&moves, 0);
        drop(share);
        assert_eq!(finished, (0, 2));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A delete that cannot tell whether a file went keeps its log for the next start, which then
    /// finds out, so that the marks of a file that stayed are not forgotten with the log.
    #[test]
    fn a_delete_that_cannot_tell_keeps_its_log() {
        let dir = mutants_dir("delete-kept");
        let (jobs, photo) = (dir.join("jobs"), dir.join("a.png"));
        std::fs::write(&photo, "x").unwrap();
        let mut log = super::start_delete_log(&jobs, "delete", None).unwrap();
        log.note(std::slice::from_ref(&photo));
        log.keep_for_the_next_start();
        log.remove_once_forgotten();
        crate::files::file_io::wait_for_queued_writes();
        crate::files::file_io::wait_for_queued_writes();
        assert_eq!(std::fs::read_dir(&jobs).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Only the middle of a swap waits for its names on disk before its count; the other steps
    /// are counted without a sync of their own. A share whose syncs fail refuses the middle alone.
    #[test]
    fn only_the_middle_of_a_swap_waits_for_its_names_on_disk() {
        let dir = mutants_dir("swap-middle");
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A photo deleted for good, or not as the delete left it, whose hidden sidecar cannot be
    /// looked at keeps the log for a later start, so that its sidecar is put right then.
    #[test]
    fn a_hidden_sidecar_of_a_photo_that_went_that_cannot_be_looked_at_waits() {
        let dir = mutants_dir("hidden-unseen");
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A sidecar put aside whose own name another file has taken since stays hidden, and that is
    /// what is told; a failure of another kind is told as one that may have left it hidden.
    #[test]
    fn a_hidden_sidecar_is_told_by_why_it_could_not_go_back() {
        let dir = mutants_dir("hidden-back");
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A sidecar that another window wrote at a photo's old name follows the photo to the name a
    /// finished plan gave it, so that the photo keeps its keywords, and stays while no photo is
    /// at that name.
    #[test]
    fn a_sidecar_at_a_photos_old_name_follows_it_after_a_finish() {
        let dir = mutants_dir("unplanned-follows");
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A plan whose steps have no fingerprints, as a damaged plan may have, is still put right by
    /// its names, with no panic: its list of fingerprints has one entry for each step.
    #[test]
    fn a_plan_without_fingerprints_is_put_right_by_its_names() {
        let dir = mutants_dir("plan-no-prints");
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A sidecar that cannot follow its photo, as another file has its new name, is an error to
    /// tell, as the sidecar is not at its new name; only a step that left it there counts as done.
    #[test]
    fn a_sidecar_that_cannot_follow_is_told() {
        let dir = mutants_dir("unplanned-taken");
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Makes the folder `dir` with A.jpg (`there`, else a.jpg), under a share that ignores
    /// case, and returns it with the plan of a Rename Many of a.jpg to A.jpg through a hidden
    /// name, and the share.
    fn case_only_plan_on_a_folding_disk(
        dir: std::path::PathBuf,
        there: bool,
    ) -> (
        std::path::PathBuf,
        Vec<(std::path::PathBuf, std::path::PathBuf)>,
        crate::support::test_support::SimulatedShare,
    ) {
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = |name: &str| dir.join(name);
        let hidden = p(&format!("{}0", super::HIDDEN_NAME));
        let moves = vec![(p("a.jpg"), hidden.clone()), (hidden, p("A.jpg"))];
        std::fs::write(p(if there { "A.jpg" } else { "a.jpg" }), "a").unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.folds_case();
        (dir, moves, share)
    }

    /// Risk: on a disk that ignores case, a look at a.jpg finds A.jpg, so a start whose count
    /// was lost after a.jpg went to A.jpg through a hidden name finds no count that fits.
    #[test]
    fn a_case_only_plan_on_a_folding_disk_is_counted_by_the_listing() {
        let (dir, moves, share) = case_only_plan_on_a_folding_disk(
            std::env::temp_dir().join(format!("glimt-test-plan-fold-count-{}", std::process::id())),
            true,
        );
        assert_eq!(super::done_by_names(&moves, 0), 2);
        share.take_rules_not_reached();
        drop(share);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Risk: on a disk that ignores case, a look at A.jpg finds a.jpg, so the marks of a file
    /// still at a.jpg follow it to A.jpg when the names are left as they are.
    #[test]
    fn a_case_only_plan_on_a_folding_disk_left_as_it_is_follows_by_the_listing() {
        let (dir, moves, share) = case_only_plan_on_a_folding_disk(
            std::env::temp_dir().join(format!("glimt-test-plan-fold-left-{}", std::process::id())),
            false,
        );
        let files = super::files_of(&moves, 2, &[None, None]);
        let (followed, _) = super::followed_when_left(&moves, Default::default(), &files).unwrap();
        assert!(followed.is_empty(), "{followed:?}");
        share.take_rules_not_reached();
        drop(share);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
