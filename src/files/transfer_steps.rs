//! The carrying-out of a Move, a Copy and the Undo of a Move: the looks at the disk and
//! file_io's steps for each photo and its sidecars, done as `transfer_plan` decides on values.
//! `put_files` and `move_back` are the ways in from the jobs of file_ops.rs, and `put_photos` is
//! the one loop over the photos that both of them run.

use crate::files::file_io::{
    Checked, CopyMade, CopyTakenBack, FileFingerprint, PendingSync, PickedFingerprints, Stepped,
    Transfer, copy_never_over_until_stopped, fingerprint, move_never_over_until_stopped,
};
use crate::files::file_ops::{Job, Moved, name_in_the_way, name_put_in};
use crate::files::journal;
use crate::files::transfer_plan::{FileIs, InTheUndo, Leaving, PhotoOutcome, Stayed, StepFailed};
use crate::metadata::xmp;
use crate::metadata::xmp::FoundSidecar;
use crate::support::format::{ShownText, escaped_name};
use crate::support::threads::catch_panic;
use crate::tf;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// The number of photos of a Move or its Undo whose steps its log writes down at once, ahead of
/// them, with one sync (`journal::MoveLog::note_ahead`). A Move of 500,000 photos syncs its log
/// about 500 times, and after a kill the next start looks at no more than this many steps of
/// photos that the Move had not reached.
const STEPS_WRITTEN_AHEAD: usize = 1024;

/// What an Undo of a move did: the pairs moved back as `(now, before)`, the files left to be
/// undone again, and the errors to tell.
type MovedBack = (Vec<(PathBuf, PathBuf)>, Vec<Moved>, Vec<ShownText>);

/// What became of the copy of a photo that did not take its name (`copy_named_last`): the
/// sidecars that could not follow it and those that followed, how its way back went, with its
/// hidden part to remove once the copies of its sidecars are taken back, and why it stopped when
/// every sidecar followed.
type CopyNotNamed = (
    xmp::NotFollowed,
    Stepped<Option<CopyTakenBack>, std::io::Error>,
    Option<CopyStopped>,
);

/// The fingerprints by which a photo is told apart from another file at its name right before
/// its step (`put_photos`): those taken when the user picked the photos, for a Move or a Copy,
/// or the one each photo had at the move that the Undo of a Move takes back, in their order.
#[derive(Clone, Copy)]
enum Fingerprints<'a> {
    Picked(&'a PickedFingerprints),
    AtTheMove(&'a [FileFingerprint]),
}

impl Fingerprints<'_> {
    /// Looks whether the photo at `path`, the `i`th of the job, is still the one its
    /// fingerprint names, as another window or program may have given the name to another photo
    /// meanwhile. Returns the proof that its step may change it, with the fingerprint it was
    /// picked or moved with, which a copy holds the file it opens to. Returns why it stays when
    /// it is not, or when its fingerprint was not taken in time.
    fn still_the_one<'p>(
        &self,
        i: usize,
        path: &'p Path,
    ) -> Result<(Checked<'p>, FileFingerprint), Stayed> {
        match self {
            Fingerprints::Picked(picked) => {
                let checked = picked
                    .still_the_one_picked(path)
                    .map_err(Stayed::NotAsPicked)?;
                let not_taken = || Stayed::NotAsPicked(crate::files::file_io::changed_meanwhile());
                Ok((checked, picked.picked_as(path).ok_or_else(not_taken)?))
            }
            Fingerprints::AtTheMove(prints) => {
                let still = crate::files::file_io::still_as_fingerprinted(path, prints[i]);
                Ok((still.ok_or(Stayed::Replaced)?, prints[i]))
            }
        }
    }

    /// Returns the fingerprint that the photo at `path`, the `i`th of the job, is held to right
    /// before its step (`still_the_one`), with which a Move's log writes its step down ahead of
    /// it: the one it was picked with, or the one it had at the move. A photo that goes has it,
    /// so the next start finds the photo at its new name by it. Returns `None` when it was not
    /// taken in time, and the photo then stays.
    fn held_to(&self, i: usize, path: &Path) -> Option<FileFingerprint> {
        match self {
            Fingerprints::Picked(picked) => picked.picked_as(path),
            Fingerprints::AtTheMove(prints) => Some(prints[i]),
        }
    }

    /// Returns the fingerprint of the photo at `path` after it went back to its old name, for
    /// the Undo of a Move, which keeps the photo with it. A Move or a Copy makes no look at its
    /// old name, right after a step failed, as it does not read it.
    fn of_a_photo_back(&self, path: &Path) -> Option<FileFingerprint> {
        match self {
            Fingerprints::AtTheMove(_) => fingerprint(path),
            Fingerprints::Picked(_) => None,
        }
    }
}

/// How a photo was put at its new name: moved, or copied whole under a hidden name of its own,
/// which it gives up for the photo's name only once the copies of its sidecars have theirs and
/// the photo's name still holds the file that the copy opened (#347, `copy_named_last`). The
/// copy is boxed, as it holds what its writer found of it, which a move needs none of.
#[derive(Debug)]
enum PhotoPut {
    Moved,
    Copied(Box<CopyMade>),
}

impl PhotoPut {
    /// Returns whether the photo was copied or moved.
    fn transfer(&self) -> Transfer {
        match self {
            PhotoPut::Moved => Transfer::Move,
            PhotoPut::Copied(_) => Transfer::Copy,
        }
    }
}

/// Why the copy of a photo whose sidecars all followed did not take its name
/// (`copy_named_last`).
#[derive(Debug)]
enum CopyStopped {
    /// The photo's name holds another file than the one the copy opened, as this error says, so
    /// the sidecars copied by their names may be that file's (#347).
    NotTheFileCopied(std::io::Error),
    /// The copy could not take its name, or its name did not hold all of it, as this error says.
    NotNamed(std::io::Error),
}

impl CopyStopped {
    /// Returns the text that tells why the copy of the photo `from`, which was to be at `to`,
    /// did not take its name, once its way back went as `way_back` says.
    fn told(
        self,
        (from, to): (&Path, &Path),
        way_back: crate::files::transfer_plan::WayBack,
    ) -> ShownText {
        match self {
            CopyStopped::NotTheFileCopied(changed) => {
                let told = crate::files::transfer_plan::told_when_not_the_file_copied;
                told((from, to), way_back, &changed)
            }
            CopyStopped::NotNamed(error) => tf!("{name}: {e}", name = escaped_name(to), e = error),
        }
    }
}

/// Copies or moves `paths` into the folder `dest` for `transfer`, each with its sidecars, until
/// `job` is stopped (`put_photos`). A Move with its log, `move_log`, writes each file down in the
/// log before it goes. A file that is no longer the one `picked` is left where it is. Returns the
/// errors to tell and the files put there, `(from, to)`.
pub(crate) fn put_files(
    paths: &[PathBuf],
    (picked, dest): (&PickedFingerprints, &Path),
    (transfer, move_log): (Transfer, Option<&mut journal::MoveLog>),
    job: &Job,
) -> (Vec<ShownText>, Vec<(PathBuf, PathBuf)>) {
    let to = paths.iter().map(|path| name_put_in(dest, path)).collect();
    let how = (transfer, move_log);
    let (outcomes, synced) = put_photos((paths, to), Fingerprints::Picked(picked), how, Some(job));
    let (mut errors, mut put) = (Vec::new(), Vec::new());
    for (path, (target, outcome)) in paths.iter().zip(outcomes) {
        let is_put = outcome.is_put(transfer);
        errors.extend(outcome.told(path, &target));
        if is_put {
            put.push((path.clone(), target));
        }
    }
    errors.extend(synced);
    (errors, put)
}

/// Moves the files of an Undo of a move back to where they came from, each with its sidecar
/// (`put_photos`). A file whose place another file has taken since the move is left where it
/// is, and so is one that cannot go back. Returns the pairs moved back, `(now, before)`, the
/// files left to be undone again (a name taken, a share that did not answer), and the errors to
/// tell. A file that another file has replaced is not among those left, as no later Undo can
/// take it back. Each file is written down in `move_log` before it goes back, as a Move writes
/// its files, so that the marks and collections of the files moved back before a kill follow
/// them at the next start.
pub(crate) fn move_back(pairs: Vec<Moved>, move_log: Option<&mut journal::MoveLog>) -> MovedBack {
    let pairs = pairs
        .into_iter()
        .map(|(before, now, at_move)| (before, (now, at_move)));
    let (before, (now, at_move)): (Vec<PathBuf>, (Vec<PathBuf>, Vec<_>)) = pairs.unzip();
    let how = (Transfer::Move, move_log);
    let (outcomes, synced) =
        put_photos((&now, before), Fingerprints::AtTheMove(&at_move), how, None);
    let (mut errors, mut back, mut left) = (Vec::new(), Vec::new(), Vec::new());
    for ((now, at_move), (before, outcome)) in now.iter().zip(at_move).zip(outcomes) {
        let in_the_undo = outcome.in_the_undo(at_move);
        errors.extend(outcome.told(now, &before));
        match in_the_undo {
            InTheUndo::MovedBack => back.push((now.clone(), before)),
            InTheUndo::Kept(fingerprint) => left.push((before, now.clone(), fingerprint)),
            InTheUndo::Dropped => {}
        }
    }
    errors.extend(synced);
    (back, left, errors)
}

/// Copies or moves (`transfer`) each photo of `from` to the name at its place in `to`, with its
/// sidecars. It is the one carrying-out of a Move, a Copy and the Undo of a Move, which `put_files`
/// and `move_back` call, and what is done and told is decided on values (`transfer_plan`). Right
/// before its step, each photo is looked at whether it is still the one its `fingerprints` name,
/// under its sidecar lock when it is moved. Its step is on disk in `log` before it goes, written
/// down ahead with the steps of the next photos (`STEPS_WRITTEN_AHEAD`), so that neither a kill
/// nor a power cut leaves one gone without its line. `job` is the Move's or the Copy's: its Stop
/// ends the work between photos and inside a large copy, and it counts each photo. The Undo of a
/// Move has none, as it cannot be stopped. A photo whose work breaks (a panic) costs only that
/// photo, also in the Undo. Returns what became of each photo, with its new name, in their
/// order, and the errors of the folders' syncs.
fn put_photos(
    (from, to): (&[PathBuf], Vec<PathBuf>),
    fingerprints: Fingerprints,
    (transfer, mut log): (Transfer, Option<&mut journal::MoveLog>),
    job: Option<&Job>,
) -> (Vec<(PathBuf, PhotoOutcome)>, Vec<ShownText>) {
    // Each folder is read once for the whole job (`xmp::AdobeNames`).
    let mut names = xmp::AdobeNames::arriving(to.iter().cloned());
    let mut sidecar_names = xmp::AdobeNames::leaving(from);
    // The RAW files that leave with this move: those that went and those yet to come. One
    // that could not go stays, so that its stem's sidecar stays beside it.
    let mut leaving = Leaving::new(from, transfer);
    let (mut folders, mut pending) = (xmp::FolderIds::new(), PendingSync::new());
    let is_stopped = || job.is_some_and(Job::is_stopped);
    let mut outcomes = Vec::with_capacity(from.len());
    let photos = from.iter().zip(&to).enumerate();
    for (i, (path, target)) in photos.take_while(|_| !is_stopped()) {
        // The steps of this photo and of the next ones are on disk before the first of them
        // goes, as a step that a power cut keeps must not lose its line.
        if let Some(log) = log.as_deref_mut().filter(|_| i % STEPS_WRITTEN_AHEAD == 0) {
            let batch = i..from.len().min(i + STEPS_WRITTEN_AHEAD);
            let held_to = |k: usize| fingerprints.held_to(k, &from[k]);
            log.note_ahead(batch.map(|k| (from[k].as_path(), to[k].as_path(), held_to(k))));
        }
        let mut put_one = || {
            // A RAW file with another of its name stem still to come takes only its own
            // sidecar, at once, so that a kill never leaves the two apart. Adobe's sidecar
            // of the stem goes with the last of them, as only then is it known which went.
            let leaving_now = leaving.reached(path);
            // The file is moved first and then its sidecar, and a sidecar that cannot follow
            // takes the file back (`xmp::follow`, `put_file_back`). A move holds the
            // sidecar as a write does, so a write that waited lands on no old name. A copy
            // does not hold it, because the photo stays. A move to another disk holds it
            // while the photo is copied, which only makes writes under the same lock wait.
            let _lock =
                (transfer == Transfer::Move).then(|| xmp::lock_sidecar_among(path, &mut folders));
            let (checked, picked) = match fingerprints.still_the_one(i, path) {
                Ok(found) => found,
                Err(stayed) => return PhotoOutcome::Stayed(stayed),
            };
            if let Some(at) = name_in_the_way(target, &HashSet::new(), &mut names) {
                return PhotoOutcome::Stayed(Stayed::NameInTheWay(at));
            }
            // A copy leaves its source, so it needs no proof, and renames nothing to sync. It
            // copies only the file picked, and refuses another that it opened.
            let put = match transfer {
                Transfer::Move => (move_never_over_until_stopped(checked, target, &is_stopped))
                    .into_result()
                    .map(|renamed| {
                        pending.add(renamed);
                        PhotoPut::Moved
                    }),
                Transfer::Copy => {
                    (copy_never_over_until_stopped(path, target, picked, &is_stopped))
                        .into_result()
                        .map(|made| PhotoPut::Copied(Box::new(made)))
                }
            };
            let put = match put {
                Ok(put) => put,
                Err((e, StepFailed::SurelyNot)) if e.is_not_the_file_picked() => {
                    return PhotoOutcome::Stayed(Stayed::NotAsPicked(e.into()));
                }
                Err((e, failed)) => {
                    // A file stopped halfway is not there, and the stop itself is told.
                    let is_stop = e.is_interrupted() && is_stopped();
                    if let Some(log) = log.as_deref_mut() {
                        log.note_step_failed(path, failed);
                    }
                    return PhotoOutcome::Stayed(match is_stop {
                        true => Stayed::Stopped,
                        false => Stayed::StepFailed(e.into()),
                    });
                }
            };
            // The file and its sidecars go together or not at all, so a later file of the
            // old name never picks up a sidecar left behind. A copy takes its name last, so a
            // copy of a photo never has its name without the copies of its sidecars. A kill
            // just before leaves those beside the name it was to take, with the copy whole
            // under a hidden name (`copy_named_last`).
            #[cfg(test)]
            crate::support::threads::panic_in_a_test_at(target);
            let how = (&mut sidecar_names, log.as_deref_mut(), &mut pending);
            match follow_or_go_back((path, target), put, leaving_now, how) {
                Ok(()) => PhotoOutcome::AtNewName(Vec::new()),
                Err((FileIs::AtNewName, told)) => PhotoOutcome::AtNewName(told),
                Err((FileIs::Back, told)) => {
                    PhotoOutcome::WentBack(told, fingerprints.of_a_photo_back(path))
                }
            }
        };
        // A file that breaks the work costs only that file. One that went before the panic is
        // still reported, so that its marks follow it and Undo brings it back, and in an Undo
        // one not back stays in it.
        let finished = catch_panic(|| {
            #[cfg(test)]
            crate::support::threads::panic_in_a_test_at(path);
            put_one()
        });
        if let Some(job) = job {
            job.count_done(1);
        }
        // A photo whose work broke may have its sidecars apart from it, so its log stays for the
        // next start. A photo the start finds at its new name has its sidecars brought to it; one
        // at its old name keeps its marks there, and its sidecars are left where they are.
        if let (None, Some(log)) = (&finished, log.as_deref_mut()) {
            log.keep_for_the_next_start();
        }
        let left = || crate::files::file_io::where_a_step_left_the_file(path, target);
        let outcome = finished.unwrap_or_else(|| PhotoOutcome::Broke(left()));
        if !outcome.is_put(transfer) {
            leaving.stays(path);
        }
        outcomes.push((target.clone(), outcome));
    }
    let errors = sync_the_folders_of(from, &outcomes, transfer, pending.into_syncs());
    (outcomes, errors)
}

/// Syncs the folders of the photos of a Move or its Undo, `from` and what became of each
/// (`outcomes`), once each, through `syncs`, after every step of their batch. A move on one disk is
/// a rename, which is on disk only with its folder. The marks and collections follow the new names
/// once the report arrives, so after a stick pulled out the file and its marks must not be under
/// different names. A photo that went back may have had a sidecar's step finished after its own way
/// back, in either folder, so both of its folders are synced (#337). A copy renames nothing that a
/// later step counts on. Returns the errors to tell.
fn sync_the_folders_of(
    from: &[PathBuf],
    outcomes: &[(PathBuf, PhotoOutcome)],
    transfer: Transfer,
    syncs: crate::files::file_io::FolderSyncs,
) -> Vec<ShownText> {
    let moved = (from.iter().zip(outcomes)).filter(|_| transfer == Transfer::Move);
    let folders: HashSet<&Path> = (moved.flat_map(|(path, (to, outcome))| match outcome {
        PhotoOutcome::WentBack(..) => vec![path.parent(), to.parent()],
        outcome if outcome.is_put(transfer) => vec![to.parent()],
        _ => Vec::new(),
    }))
    .flatten()
    .collect();
    let mut errors = Vec::new();
    for folder in folders {
        if let Err(e) = syncs.sync_folder(folder) {
            errors.push(tf!("{name}: {e}", name = escaped_name(folder), e));
        }
    }
    errors
}

/// Lets the sidecars of the file just put from `from` at `to` follow it (`xmp::follow`). When
/// one cannot, the file goes back first, and what is done then is decided on values
/// (`transfer_plan::after_failure`): the sidecars that followed are taken back only once it is
/// there, each of them also after one that failed, and when it cannot go back, those sidecars
/// stay with it at `to`. So the file always ends with every sidecar that could reach it. A
/// sidecar whose move may have been done (a share that lost its answer) may be at both names or
/// at the new one, so it is put where the file ends (`finish_sidecar_step`). A sidecar that was
/// copied, as it could not be moved, is still at its old name, where the next file of that name
/// would take it. It is told too, with the file at `to`, unless the file went back. Returns, when
/// a sidecar could not follow, whether the file is back at `from`, with the errors to tell, each
/// saying where the file and that sidecar are. A file whose way back may have been done (a share
/// that lost its answer) counts as back, so that its marks stay at `from`, and its step in `log`
/// keeps the log for the next start, which finds where it is. Its sidecars, those that could not
/// follow and those that did, stay where their steps left them, and are told at both of its
/// names. A sidecar that followed a file that went back, and whose own way back may have been
/// done, is finished beside the file, or told at both of its own names. A copy (`put`) takes its
/// name only once its sidecars were copied (`copy_named_last`). One whose file at `from` is not
/// the one it opened any more then, or that cannot take its name, goes back with them as when
/// one could not follow, and is told why. A copy that goes back is removed from its hidden name
/// after the copies of its sidecars.
fn follow_or_go_back(
    (from, to): (&Path, &Path),
    put: PhotoPut,
    moving: &HashSet<&PathBuf>,
    (names, log, pending): (
        &mut xmp::AdobeNames,
        Option<&mut journal::MoveLog>,
        &mut PendingSync,
    ),
) -> Result<(), (FileIs, Vec<ShownText>)> {
    use crate::files::file_io::fingerprint_or_error;
    use crate::files::transfer_plan::{FollowedAfter, SidecarAfter, SidecarFailed, WayBack};
    let transfer = put.transfer();
    let all_followed = |left_behind: Vec<xmp::LeftBehind>| match left_behind.is_empty() {
        true => Ok(()),
        false => Err((
            FileIs::AtNewName,
            (left_behind.iter()).map(|l| l.told()).collect(),
        )),
    };
    let (not, put_back, copy_stopped) = match put {
        PhotoPut::Moved => {
            // The file is looked at before its sidecars follow, which may take a while, so that
            // only this file goes back, not one that another program put at `to` meanwhile. A
            // look that failed tells nothing, and the file stays.
            let at_put = fingerprint_or_error(to);
            let not = match xmp::follow(from, to, transfer, moving, names) {
                Ok(done) => return all_followed(done.left_behind),
                Err(not) => not,
            };
            (
                not,
                put_moved_photo_back((from, to), at_put, transfer),
                None,
            )
        }
        PhotoPut::Copied(made) => {
            match copy_named_last(*made, xmp::follow(from, to, transfer, moving, names)) {
                Ok(left_behind) => return all_followed(left_behind),
                Err(not_named) => not_named,
            }
        }
    };
    let (failure, taken_back) = match put_back {
        Stepped::Done(taken_back) => (None, taken_back),
        Stepped::NotDone(error) => (Some((error, StepFailed::SurelyNot)), None),
        Stepped::MaybeDone(error) => (Some((error, StepFailed::MayHaveBeenDone)), None),
    };
    let way_back = match &failure {
        None => WayBack::Went,
        Some((error, StepFailed::SurelyNot)) => WayBack::Refused(error),
        Some((error, StepFailed::MayHaveBeenDone)) => WayBack::MayHaveBeenDone(error),
    };
    let judged: Vec<StepFailed> = (not.failed.iter()).map(|(_, _, _, how)| *how).collect();
    let recovery = crate::files::transfer_plan::after_failure(transfer, way_back, &judged);
    // The put-back is the photo's own step, taken back from its new name.
    if let (Some(log), Some((_, failed))) = (log, &failure)
        && recovery.notes_the_way_back_failed
    {
        log.note_step_failed(from, *failed);
    }
    let not_back = match recovery.followed {
        FollowedAfter::GoBack => followed_go_back(&not.followed, pending),
        FollowedAfter::StayWithThePhoto | FollowedAfter::StayAndAreTold => Vec::new(),
    };
    // A copy's hidden part goes after the copies of its sidecars, so that a kill between them
    // never leaves the copy of a sidecar without a whole copy of its photo.
    if let Some(taken_back) = taken_back {
        taken_back.remove_hidden_part();
    }
    let not_back: Vec<SidecarFailed> = (not_back.iter())
        .map(|(side, at, error, failed, is_beside)| SidecarFailed {
            side,
            at,
            error,
            failed: *failed,
            is_beside: *is_beside,
        })
        .collect();
    // Each sidecar is put beside the file, also after one that could not be.
    let failed: Vec<SidecarFailed> = (not.failed.iter().zip(judged).zip(&recovery.failed))
        .map(|(((side, at, error, _), failed), after)| SidecarFailed {
            side: side.path(),
            at: at.path(),
            error,
            failed,
            is_beside: match *after {
                SidecarAfter::Stays { is_beside } => is_beside,
                SidecarAfter::FinishedToward(toward) => {
                    finish_sidecar_step((side, at), toward, pending)
                }
            },
        })
        .collect();
    let left_behind = match recovery.followed {
        FollowedAfter::GoBack => Vec::new(),
        FollowedAfter::StayWithThePhoto | FollowedAfter::StayAndAreTold => {
            not.left_behind.iter().map(|l| l.told()).collect()
        }
    };
    let followed: Vec<(&Path, &Path)> = (not.followed.iter())
        .map(|(side, at, _)| (side.as_path(), at.path()))
        .collect();
    let mut told = crate::files::transfer_plan::told_after_failure(
        (from, to, transfer),
        way_back,
        (&not_back, &failed, &followed),
        left_behind,
    );
    if let Some(stopped) = copy_stopped {
        told.insert(0, stopped.told((from, to), way_back));
    }
    Err((recovery.file_is, told))
}

/// Puts the photo moved from `from` to `to` back, when `to` still holds the file whose
/// fingerprint the look before its sidecars followed took (`at_put`). A look that fails is
/// judged as the way back's own error, by `to`: on a share a NotFound there may mean that the
/// photo went back all the same.
fn put_moved_photo_back(
    (from, to): (&Path, &Path),
    at_put: std::io::Result<FileFingerprint>,
    transfer: Transfer,
) -> Stepped<Option<CopyTakenBack>, std::io::Error> {
    use crate::files::file_io::{KnownAs, is_still_the_file, put_file_back};
    let checked = match at_put.and_then(|at| is_still_the_file(to, KnownAs::fingerprint(at))) {
        Ok(checked) => put_file_back(from, checked, transfer),
        Err(e) => Stepped::of_a_look_before(e, to, from),
    };
    match checked {
        Stepped::Done(()) => Stepped::Done(None),
        Stepped::NotDone(e) => Stepped::NotDone(e.into()),
        Stepped::MaybeDone(e) => Stepped::MaybeDone(e.into()),
    }
}

/// Gives the copy `made` of a photo its name once the photo's sidecars were copied by their
/// names, as `followed` says, and the photo's name still holds the file that the copy opened, so
/// that a copy of a photo never has its name without the copies of its sidecars. Returns the
/// sidecars left behind when it took its name. Returns otherwise what became of the copy
/// (`CopyNotNamed`). When a sidecar could not follow, or the photo's name holds another file now,
/// whose own the sidecars copied may be (#347), the copy goes back (`CopyMade::take_back`). When
/// it could not take its name, its hidden part waits to be removed until the copies of its
/// sidecars are taken back. A share that gave it its name and lost the answer leaves it there
/// without them, as before the copy took its name last, and the error is told at that name.
fn copy_named_last(
    made: CopyMade,
    followed: Result<xmp::Followed, xmp::NotFollowed>,
) -> Result<Vec<xmp::LeftBehind>, CopyNotNamed> {
    let take_back = |made: CopyMade| match made.take_back() {
        Stepped::Done(taken_back) => Stepped::Done(Some(taken_back)),
        Stepped::NotDone(e) => Stepped::NotDone(e.into()),
        Stepped::MaybeDone(e) => Stepped::MaybeDone(e.into()),
    };
    let done = match followed {
        Ok(done) => done,
        Err(not) => return Err((not, take_back(made), None)),
    };
    let not = xmp::NotFollowed {
        failed: Vec::new(),
        followed: done.followed,
        left_behind: done.left_behind,
    };
    if let Err(changed) = made.source_is_still_the_file_copied() {
        let stopped = Some(CopyStopped::NotTheFileCopied(changed));
        return Err((not, take_back(made), stopped));
    }
    match made.take_its_name() {
        Stepped::Done(_) => Ok(not.left_behind),
        Stepped::NotDone((error, hidden_part)) | Stepped::MaybeDone((error, hidden_part)) => {
            let stopped = Some(CopyStopped::NotNamed(error.into()));
            Err((not, Stepped::Done(Some(hidden_part)), stopped))
        }
    }
}

/// Takes the sidecars of `followed`, which followed a file that went back, back with it, last
/// first. A sidecar whose way back may have been done is finished beside the file, as one that
/// could not follow is (`transfer_plan::after_way_back_failed`), its step taken into the batch
/// `pending`. Returns each that could not go back, by its old and new name, with the error of
/// its way back, how that failed, and whether it is beside the file all the same.
fn followed_go_back<'a>(
    followed: &'a [(PathBuf, FoundSidecar, Transfer)],
    pending: &mut PendingSync,
) -> Vec<(&'a Path, &'a Path, std::io::Error, StepFailed, bool)> {
    use crate::files::file_io::put_file_back;
    use crate::files::transfer_plan::{SidecarAfter, after_way_back_failed};
    let mut not_back = Vec::new();
    for (side, at, went) in followed.iter().rev() {
        let (e, failed) = match put_file_back(side, Checked::sidecar_found(at), *went) {
            Stepped::Done(()) => continue,
            Stepped::NotDone(e) => (std::io::Error::from(e), StepFailed::SurelyNot),
            Stepped::MaybeDone(e) => (std::io::Error::from(e), StepFailed::MayHaveBeenDone),
        };
        let is_beside = match after_way_back_failed(*went, failed) {
            SidecarAfter::Stays { is_beside } => is_beside,
            SidecarAfter::FinishedToward(_) => {
                let finished = journal::finish_step(Checked::sidecar_found(at), side, pending);
                finished == crate::files::file_io::StepLeft::AtNewName
            }
        };
        not_back.push((side.as_path(), at.path(), e, failed, is_beside));
    }
    not_back
}

/// Finishes the move of a sidecar from `side` to `at` whose step may have been done, so that it
/// is under one name alone: `side` when its file went back (`toward` is `FileIs::Back`), and
/// otherwise `at`. It may be under both names, one file under two, or only under the new one,
/// which `journal::finish_step` puts right. Its step is taken into the batch `pending`, whose
/// folders `put_photos` syncs. Returns whether the sidecar is surely there alone now.
fn finish_sidecar_step(
    (side, at): (&FoundSidecar, &FoundSidecar),
    toward: FileIs,
    pending: &mut PendingSync,
) -> bool {
    let (away, beside) = match toward {
        FileIs::Back => (at, side),
        FileIs::AtNewName => (side, at),
    };
    // The sidecar was found beside its file when the move started, and its new name is the
    // one the move gave it (`xmp::follow`).
    let sidecar = Checked::sidecar_found(away);
    let left = journal::finish_step(sidecar, beside.path(), pending);
    left == crate::files::file_io::StepLeft::AtNewName
}

#[cfg(test)]
mod tests {
    use crate::files::file_io::PendingSync;
    use crate::support::test_support::contract_folder;
    use std::path::PathBuf;

    /// A Move or Copy whose sidecar cannot follow puts the file back, with the sidecars that
    /// had followed, and says so. Before, the photo was left at the target without its keywords
    /// and the sidecar at the source, where a later file of that name would pick it up.
    #[test]
    fn a_file_goes_only_with_its_sidecars() {
        let dir = std::env::temp_dir().join(format!("glimt-test-split-{}", std::process::id()));
        let (from, to) = (dir.join("from"), dir.join("to"));
        for transfer in [super::Transfer::Copy, super::Transfer::Move] {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&from).unwrap();
            std::fs::create_dir_all(&to).unwrap();
            std::fs::write(from.join("a.cr2"), "raw").unwrap();
            std::fs::write(from.join("a.cr2.xmp"), "own").unwrap();
            // Adobe's sidecar, which follows second, is a socket, which cannot be read to
            // copy it. A move cannot take it either: its old name cannot be unlinked.
            let _socket = std::os::unix::net::UnixListener::bind(from.join("a.xmp")).unwrap();
            let share = crate::support::test_support::SimulatedShare::over(&dir);
            share.cannot_rename_in_one_step();
            // A Copy unlinks no old name.
            if transfer == super::Transfer::Move {
                share.unlink_fails(&from.join("a.xmp"), libc::EPERM);
            }
            let job = super::Job::new(
                "Moving",
                1,
                crate::files::file_ops::JobWrites::TheFiles,
                Vec::new(),
            );
            let paths = [from.join("a.cr2")];
            let picked = crate::files::file_io::PickedFiles::new(paths.to_vec());
            let (_, picked) = picked.wait_for_fingerprints();
            let (errors, put) = super::put_files(&paths, (&picked, &to), (transfer, None), &job);
            drop(share);
            assert!(put.is_empty(), "{transfer:?}");
            assert_eq!(errors.len(), 1, "{transfer:?}");
            assert!(errors[0].contains("stays where it was"), "{}", errors[0]);
            assert_eq!(std::fs::read_to_string(from.join("a.cr2")).unwrap(), "raw");
            assert_eq!(
                std::fs::read_to_string(from.join("a.cr2.xmp")).unwrap(),
                "own"
            );
            assert_eq!(std::fs::read_dir(&to).unwrap().count(), 0, "{transfer:?}");
        }
        // The Undo of a Move: the file stays with its sidecars, and the Undo is left to try
        // again.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(to.join("a.cr2"), "raw").unwrap();
        std::fs::write(to.join("a.cr2.xmp"), "own").unwrap();
        let _socket = std::os::unix::net::UnixListener::bind(to.join("a.xmp")).unwrap();
        let now = crate::files::file_io::fingerprint(&to.join("a.cr2")).unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.cannot_rename_in_one_step();
        share.unlink_fails(&to.join("a.xmp"), libc::EPERM);
        let (back, left, errors) =
            super::move_back(vec![(from.join("a.cr2"), to.join("a.cr2"), now)], None);
        drop(share);
        assert!(back.is_empty() && left.len() == 1, "{errors:?}");
        assert!(errors[0].contains("stays where it was"), "{}", errors[0]);
        assert_eq!(
            std::fs::read_to_string(to.join("a.cr2.xmp")).unwrap(),
            "own"
        );
        assert_eq!(std::fs::read_dir(&from).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Two RAW files of one name stem move together. The first one's own sidecar follows it at
    /// once, and when it cannot, that file goes back to it before the second file is moved, as
    /// any other file does, also in the Undo of a Move. Adobe's sidecar of the stem then stays
    /// beside the file that went back. Before, the first file's own sidecar waited until the
    /// job's end, so a kill in between left it apart from its photo, and when it then could not
    /// follow, the photo went back without the stem's sidecar, which had gone with the second.
    #[test]
    fn a_raw_file_goes_only_with_its_own_sidecar() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-stem-split-{}", std::process::id()));
        let (from, to) = (dir.join("from"), dir.join("to"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(from.join("a.cr2"), "cr2").unwrap();
        std::fs::write(from.join("a.nef"), "nef").unwrap();
        std::fs::write(from.join("a.xmp"), "stem").unwrap();
        // a.cr2's own sidecar is a socket, which can be neither moved (its old name cannot be
        // unlinked) nor copied.
        let _socket = std::os::unix::net::UnixListener::bind(from.join("a.cr2.xmp")).unwrap();
        let job = super::Job::new(
            "Moving",
            2,
            crate::files::file_ops::JobWrites::TheFiles,
            Vec::new(),
        );
        let paths = [from.join("a.cr2"), from.join("a.nef")];
        let picked = crate::files::file_io::PickedFiles::new(paths.to_vec());
        let (_, picked) = picked.wait_for_fingerprints();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.cannot_rename_in_one_step();
        share.unlink_fails(&from.join("a.cr2.xmp"), libc::EPERM);
        let (errors, put) =
            super::put_files(&paths, (&picked, &to), (super::Transfer::Move, None), &job);
        drop(share);
        assert_eq!(put, [(from.join("a.nef"), to.join("a.nef"))], "{errors:?}");
        assert!(errors[0].contains("stays where it was"), "{errors:?}");
        assert_eq!(std::fs::read_to_string(from.join("a.cr2")).unwrap(), "cr2");
        assert_eq!(std::fs::read_to_string(from.join("a.xmp")).unwrap(), "stem");
        // The Undo of the Move, with the socket now beside the moved file.
        std::fs::rename(from.join("a.cr2"), to.join("a.cr2")).unwrap();
        std::fs::rename(from.join("a.xmp"), to.join("a.xmp")).unwrap();
        std::fs::remove_file(from.join("a.cr2.xmp")).unwrap();
        let _socket = std::os::unix::net::UnixListener::bind(to.join("a.cr2.xmp")).unwrap();
        let moved = |n: &str| {
            let now = crate::files::file_io::fingerprint(&to.join(n)).unwrap();
            (from.join(n), to.join(n), now)
        };
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.cannot_rename_in_one_step();
        share.unlink_fails(&to.join("a.cr2.xmp"), libc::EPERM);
        let (back, left, errors) = super::move_back(vec![moved("a.cr2"), moved("a.nef")], None);
        drop(share);
        assert_eq!(back, [(to.join("a.nef"), from.join("a.nef"))], "{errors:?}");
        assert_eq!(left.len(), 1, "{errors:?}");
        assert_eq!(left[0].1, to.join("a.cr2"));
        assert_eq!(std::fs::read_to_string(to.join("a.cr2")).unwrap(), "cr2");
        assert_eq!(std::fs::read_to_string(to.join("a.xmp")).unwrap(), "stem");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// An Undo of a Move in which one photo's work breaks (a panic) puts the other photos back,
    /// and keeps the broken one, still at its new name, in the Undo.
    /// Risk: the panic ends the whole Undo, and the photos after it stay where the Move put them.
    #[test]
    fn an_undo_of_a_move_puts_the_others_back_after_one_photo_broke() {
        use crate::support::threads::{BREAKING_FILES, catch_panic, lock_even_if_poisoned};
        let dir = contract_folder("undo-after-a-panic");
        let (from, to) = (dir.join("from"), dir.join("to"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        let moved = |n: &str| {
            std::fs::write(to.join(n), n).unwrap();
            let now = crate::files::file_io::fingerprint(&to.join(n)).unwrap();
            (from.join(n), to.join(n), now)
        };
        let pairs = vec![moved("a.jpg"), moved("b.jpg"), moved("c.jpg")];
        lock_even_if_poisoned(&BREAKING_FILES).push(to.join("b.jpg"));
        let undone = catch_panic(|| super::move_back(pairs, None));
        lock_even_if_poisoned(&BREAKING_FILES).retain(|p| *p != to.join("b.jpg"));
        let (back, left, _) = undone.expect("the panic of one photo ended the Undo");
        let back: Vec<_> = back.into_iter().map(|(_, before)| before).collect();
        assert_eq!(back, [from.join("a.jpg"), from.join("c.jpg")]);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].1, to.join("b.jpg"));
        assert_eq!(std::fs::read_to_string(to.join("b.jpg")).unwrap(), "b.jpg");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// An Undo of a Move in which one photo's work breaks (a panic) after the photo went back,
    /// before its sidecar followed, keeps its log for the next start.
    /// Risk: the log goes as for an Undo that went well, and the sidecar stays apart from it.
    #[test]
    fn an_undo_whose_photo_broke_after_going_back_keeps_its_log() {
        use crate::support::threads::{BREAKING_FILES, catch_panic, lock_even_if_poisoned};
        let dir = contract_folder("undo-broke-log");
        let (from, to, logs) = (dir.join("from"), dir.join("to"), dir.join("logs"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(to.join("b.jpg"), "b").unwrap();
        std::fs::write(to.join("b.jpg.xmp"), "xmp").unwrap();
        let now = crate::files::file_io::fingerprint(&to.join("b.jpg")).unwrap();
        let mut log = super::journal::start_move_log(&logs).unwrap();
        lock_even_if_poisoned(&BREAKING_FILES).push(from.join("b.jpg"));
        let pairs = vec![(from.join("b.jpg"), to.join("b.jpg"), now)];
        let undone = catch_panic(|| super::move_back(pairs, Some(&mut log)));
        lock_even_if_poisoned(&BREAKING_FILES).retain(|p| *p != from.join("b.jpg"));
        let (back, _, errors) = undone.expect("the panic of one photo ended the Undo");
        assert_eq!(back.len(), 1, "{errors:?}");
        assert!(to.join("b.jpg.xmp").exists());
        log.remove_once_followed();
        crate::files::file_io::wait_for_queued_writes();
        crate::files::file_io::wait_for_queued_writes();
        let found = super::journal::move_jobs_cut_short(&logs);
        assert_eq!(
            found.len(),
            1,
            "the log of a photo apart from its sidecar went"
        );
        drop(found);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A Move of many files of one folder, and its Undo, read the mount table for the sidecars'
    /// locks once each, not once for each file. Before, each file's lock read and parsed
    /// /proc/self/mountinfo again, which for 500,000 files took tens of seconds more.
    /// An Undo of a Move writes each file down in a Move's log before it goes back, so that a
    /// kill before the marks and collections followed leaves a log that the next start finds.
    /// Before, it kept no log, and the marks stayed at the names the files had left.
    #[test]
    fn an_undo_of_a_move_keeps_a_log_that_outlives_a_kill() {
        let dir = contract_folder("undo-move-log");
        let (moved, before, logs) = (dir.join("sub/a.png"), dir.join("a.png"), dir.join("logs"));
        std::fs::rename(&before, &moved).unwrap();
        std::fs::rename(dir.join("a.png.xmp"), dir.join("sub/a.png.xmp")).unwrap();
        let now = crate::files::file_io::fingerprint(&moved).unwrap();
        let mut log = super::journal::start_move_log(&logs).unwrap();
        let (back, _, errors) =
            super::move_back(vec![(before.clone(), moved.clone(), now)], Some(&mut log));
        assert_eq!(back, vec![(moved.clone(), before.clone())], "{errors:?}");
        // Killed before the report was taken: the log is let go, not removed.
        drop(log);
        let found = super::journal::move_jobs_cut_short(&logs);
        let went: Vec<_> = found.into_iter().flat_map(|(_, went)| went).collect();
        assert_eq!(went, vec![(moved, before)]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_move_and_its_undo_read_the_mount_table_once() {
        use crate::files::file_io::MOUNT_TABLES_PARSED;
        let dir =
            std::env::temp_dir().join(format!("glimt-test-move-mounts-{}", std::process::id()));
        let (from, to) = (dir.join("from"), dir.join("to"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        let paths: Vec<_> = (0..20).map(|i| from.join(format!("{i}.jpg"))).collect();
        for path in &paths {
            std::fs::write(path, "jpg").unwrap();
        }
        let job = super::Job::new(
            "Moving",
            paths.len(),
            crate::files::file_ops::JobWrites::TheFiles,
            Vec::new(),
        );
        let picked = crate::files::file_io::PickedFiles::new(paths.clone());
        let (_, picked) = picked.wait_for_fingerprints();
        MOUNT_TABLES_PARSED.set(0);
        let (errors, put) =
            super::put_files(&paths, (&picked, &to), (super::Transfer::Move, None), &job);
        assert_eq!(put.len(), paths.len(), "{errors:?}");
        assert!(
            MOUNT_TABLES_PARSED.get() <= 2,
            "{}",
            MOUNT_TABLES_PARSED.get()
        );
        let moved = (put.iter())
            .map(|(from, to)| {
                (
                    from.clone(),
                    to.clone(),
                    crate::files::file_io::fingerprint(to).unwrap(),
                )
            })
            .collect();
        MOUNT_TABLES_PARSED.set(0);
        let (back, _, errors) = super::move_back(moved, None);
        assert_eq!(back.len(), paths.len(), "{errors:?}");
        assert!(
            MOUNT_TABLES_PARSED.get() <= 2,
            "{}",
            MOUNT_TABLES_PARSED.get()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A file whose sidecar cannot follow goes back first, and the sidecars that followed go
    /// back only once it is there, every one of them. When it cannot go back, it keeps every
    /// sidecar that reached it, and the error says where it and the sidecar left behind are.
    /// Before, the sidecars were taken back first, stopping at the first that could not go,
    /// and a file that then could not go back stayed at the target without them.
    #[test]
    fn a_file_ends_with_every_sidecar_that_could_reach_it() {
        let dir = std::env::temp_dir().join(format!("glimt-test-way-back-{}", std::process::id()));
        let (from, to) = (dir.join("from"), dir.join("to"));
        let read = |p: &std::path::Path| std::fs::read_to_string(p).unwrap();
        for can_go_back in [false, true] {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&from).unwrap();
            std::fs::create_dir_all(&to).unwrap();
            // The file is at the target already. Its own sidecar cannot follow, as a sidecar
            // of that name is there, and Adobe's, which comes second, can.
            std::fs::write(to.join("a.cr2"), "raw").unwrap();
            std::fs::write(from.join("a.cr2.xmp"), "own").unwrap();
            std::fs::write(to.join("a.cr2.xmp"), "there").unwrap();
            std::fs::write(from.join("a.xmp"), "adobe").unwrap();
            if !can_go_back {
                // Another file has taken the old name.
                std::fs::write(from.join("a.cr2"), "another").unwrap();
            }
            let photo = from.join("a.cr2");
            let moving = std::collections::HashSet::from([&photo]);
            // Adobe's sidecar, once it followed, cannot be taken back, which only a file that
            // goes back tries.
            let share = crate::support::test_support::SimulatedShare::over(&dir);
            share.cannot_rename_in_one_step();
            if can_go_back {
                share.unlink_fails(&to.join("a.xmp"), libc::EPERM);
            }
            let result = super::follow_or_go_back(
                (&photo, &to.join("a.cr2")),
                super::PhotoPut::Moved,
                &moving,
                (&mut Default::default(), None, &mut PendingSync::new()),
            );
            drop(share);
            let Err((file_is, told)) = result else {
                panic!("every sidecar followed")
            };
            assert_eq!(file_is == super::FileIs::Back, can_go_back, "{told:?}");
            assert_eq!(read(&to.join("a.xmp")), "adobe", "{told:?}");
            assert!(!from.join("a.xmp").exists());
            assert_eq!(read(&from.join("a.cr2.xmp")), "own");
            match can_go_back {
                true => {
                    assert_eq!(read(&from.join("a.cr2")), "raw");
                    assert!(told[0].contains("went back, but its sidecar"), "{told:?}");
                    assert!(!told[1].contains("with its sidecar"), "{told:?}");
                }
                false => {
                    assert_eq!(read(&to.join("a.cr2")), "raw");
                    assert_eq!(told.len(), 1, "{told:?}");
                    assert!(told[0].contains("could not go back"), "{told:?}");
                }
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A sidecar that followed a photo which went back, and whose own way back lost its answer,
    /// is told at both names when its finish cannot tell where it is, and not told apart from
    /// the photo when the finish put it back beside it.
    /// Risk: a sidecar left apart from its photo without a word, or one beside it told apart.
    #[test]
    fn a_sidecar_whose_way_back_lost_its_answer_is_told_only_when_apart() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-side-back-lost-{}", std::process::id()));
        let (from, to) = (dir.join("from"), dir.join("to"));
        for can_finish in [true, false] {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&from).unwrap();
            std::fs::create_dir_all(&to).unwrap();
            // The photo is at the target already. Its own sidecar cannot follow, as a sidecar
            // of that name is there, so the photo goes back, and Adobe's, which followed, too.
            std::fs::write(to.join("a.cr2"), "raw").unwrap();
            std::fs::write(from.join("a.cr2.xmp"), "own").unwrap();
            std::fs::write(to.join("a.cr2.xmp"), "there").unwrap();
            std::fs::write(from.join("a.xmp"), "adobe").unwrap();
            let photo = from.join("a.cr2");
            let moving = std::collections::HashSet::from([&photo]);
            // Adobe's sidecar is linked at its old name on the way back, and the unlink of its
            // new one loses its answer. The finish then opens both names to tell them one file,
            // which it cannot when the open of the new name fails.
            let share = crate::support::test_support::SimulatedShare::over(&dir);
            share.cannot_rename_in_one_step();
            share.unlink_fails(&to.join("a.xmp"), libc::EIO);
            if !can_finish {
                share.opens_fail(&to.join("a.xmp"), libc::EIO);
            }
            let result = super::follow_or_go_back(
                (&photo, &to.join("a.cr2")),
                super::PhotoPut::Moved,
                &moving,
                (&mut Default::default(), None, &mut PendingSync::new()),
            );
            drop(share);
            let Err((file_is, told)) = result else {
                panic!("every sidecar followed")
            };
            assert_eq!(file_is, super::FileIs::Back, "{told:?}");
            let apart = told.iter().any(|t| t.contains("check both names"));
            assert_eq!(apart, !can_finish, "{told:?}");
            assert_eq!(to.join("a.xmp").exists(), !can_finish, "{told:?}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A sidecar whose move may have been done (its old name's unlink lost its answer, so it is
    /// under both names) is not tried again as a copy, and ends beside its file alone: at its
    /// old name when the file went back, else at the new one. Before, the copy found the new
    /// name taken, the file went back "with its sidecar", and the sidecar stayed at the new name
    /// too, for the next file of that name.
    #[test]
    fn a_sidecar_that_may_have_moved_ends_beside_its_file() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-side-maybe-{}", std::process::id()));
        let (from, to) = (dir.join("from"), dir.join("to"));
        for can_go_back in [true, false] {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&from).unwrap();
            std::fs::create_dir_all(&to).unwrap();
            std::fs::write(to.join("a.jpg"), "photo").unwrap();
            std::fs::write(from.join("a.jpg.xmp"), "own").unwrap();
            if !can_go_back {
                std::fs::write(from.join("a.jpg"), "another").unwrap();
            }
            let photo = from.join("a.jpg");
            let moving = std::collections::HashSet::from([&photo]);
            let share = crate::support::test_support::SimulatedShare::over(&dir);
            share.cannot_rename_in_one_step();
            share.unlink_fails(&from.join("a.jpg.xmp"), libc::EIO);
            let result = super::follow_or_go_back(
                (&photo, &to.join("a.jpg")),
                super::PhotoPut::Moved,
                &moving,
                (&mut Default::default(), None, &mut PendingSync::new()),
            );
            drop(share);
            let Err((file_is, told)) = result else {
                panic!("the sidecar followed")
            };
            assert_eq!(file_is == super::FileIs::Back, can_go_back, "{told:?}");
            let (beside, away) = match can_go_back {
                true => (from.join("a.jpg.xmp"), to.join("a.jpg.xmp")),
                false => (to.join("a.jpg.xmp"), from.join("a.jpg.xmp")),
            };
            assert_eq!(std::fs::read_to_string(&beside).unwrap(), "own");
            assert!(!away.exists(), "{told:?}");
            match can_go_back {
                true => assert!(told[0].contains("with its sidecar"), "{told:?}"),
                false => assert!(told.is_empty(), "{told:?}"),
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A Move whose photo went back after its sidecar's move may have been done finishes the
    /// sidecar's step beside the photo, and syncs the folders of both of the photo's names after
    /// that step, before the move log can go. Before, only the photo's own way back synced its
    /// folder, before the sidecar's step, so a power cut after the log's removal could leave the
    /// sidecar apart from the photo (#337).
    /// Risk: a sidecar's step after a lost answer undone by a power cut once the log is gone.
    #[test]
    fn a_sidecar_finished_beside_a_photo_that_went_back_is_synced() {
        use crate::files::file_io::STEPS_AND_SYNCS;
        let dir =
            std::env::temp_dir().join(format!("glimt-test-side-back-sync-{}", std::process::id()));
        let (from, to) = (dir.join("from"), dir.join("to"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(from.join("a.jpg"), "photo").unwrap();
        std::fs::write(from.join("a.jpg.xmp"), "own").unwrap();
        let paths = [from.join("a.jpg")];
        let picked = crate::files::file_io::PickedFiles::new(paths.to_vec());
        let (_, picked) = picked.wait_for_fingerprints();
        let writes = crate::files::file_ops::JobWrites::TheFiles;
        let job = super::Job::new("Moving", 1, writes, Vec::new());
        // The sidecar is linked at its new name, and the unlink of its old one loses its answer.
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.cannot_rename_in_one_step();
        share.unlink_fails(&from.join("a.jpg.xmp"), libc::EIO);
        STEPS_AND_SYNCS.take();
        let how = (super::Transfer::Move, None);
        let (errors, put) = super::put_files(&paths, (&picked, &to), how, &job);
        drop(share);
        let steps = STEPS_AND_SYNCS.take();
        assert!(put.is_empty(), "{errors:?}");
        assert_eq!(
            std::fs::read_to_string(from.join("a.jpg.xmp")).unwrap(),
            "own"
        );
        assert!(!to.join("a.jpg.xmp").exists(), "{steps:?}");
        // The sidecar's second name at the new one was taken away after the photo went back.
        let finished = steps
            .iter()
            .position(|step| *step == ("removed", to.join("a.jpg.xmp")));
        let finished = finished.unwrap_or_else(|| panic!("{steps:?}"));
        for folder in [&from, &to] {
            assert!(
                steps[finished..].contains(&("synced", folder.clone())),
                "{steps:?}"
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Copy To copies only the photo picked, with its own sidecar. Another program that swaps
    /// two photos, each with its sidecar, between the look before the copy and the copy's open
    /// gets no copy of the other photo made: the file opened is not the one picked. One that swaps
    /// them after the open, before the sidecars are copied by their names, gets the copy taken
    /// back with the sidecar copied for it, as the name holds another file once the sidecars
    /// went. Each is told at the photo's name. Before, the copy got the other photo's pixels, or
    /// the photo's pixels with the other photo's keywords (#347).
    /// Risk: a copy of one photo with another photo's pixels or keywords.
    #[test]
    fn copy_to_copies_only_the_photo_picked_with_its_own_sidecar() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-copy-swapped-{}", std::process::id()));
        let (from, to) = (dir.join("from"), dir.join("to"));
        for swapped_before_the_open in [true, false] {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&from).unwrap();
            std::fs::create_dir_all(&to).unwrap();
            // Two photos of different sizes, so that their fingerprints differ.
            for (name, text) in [("a.jpg", "a"), ("a.jpg.xmp", "a's"), ("b.jpg", "bb")] {
                std::fs::write(from.join(name), text).unwrap();
            }
            std::fs::write(from.join("b.jpg.xmp"), "b's").unwrap();
            let paths = [from.join("a.jpg")];
            let picked = crate::files::file_io::PickedFiles::new(paths.to_vec());
            let (_, picked) = picked.wait_for_fingerprints();
            let job = super::Job::new(
                "Copying",
                1,
                crate::files::file_ops::JobWrites::TheFiles,
                Vec::new(),
            );
            let names = from.clone();
            let swap = move || {
                for (a, b) in [("a.jpg", "b.jpg"), ("a.jpg.xmp", "b.jpg.xmp")] {
                    std::fs::rename(names.join(a), names.join("swap")).unwrap();
                    std::fs::rename(names.join(b), names.join(a)).unwrap();
                    std::fs::rename(names.join("swap"), names.join(b)).unwrap();
                }
            };
            let share = crate::support::test_support::SimulatedShare::over(&dir);
            match swapped_before_the_open {
                true => share.before_open_to_copy(&paths[0], swap),
                false => share.after_open_to_copy(&paths[0], swap),
            }
            let how = (super::Transfer::Copy, None);
            let (errors, put) = super::put_files(&paths, (&picked, &to), how, &job);
            drop(share);
            let row = format!("{swapped_before_the_open}: {errors:?}");
            assert!(put.is_empty(), "{row}");
            let copied: Vec<_> = (std::fs::read_dir(&to).unwrap())
                .map(|e| e.unwrap().file_name())
                .collect();
            assert!(copied.is_empty(), "{copied:?} {row}");
            assert_eq!(errors.len(), 1, "{row}");
            let photo = crate::support::format::escaped_name(&paths[0]);
            assert!(errors[0].contains(&*photo), "{row}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A photo picked through a link is copied as the file the link leads to, which is held to
    /// the link picked: its fingerprint is the link's own, which no file opened through it has.
    /// Risk: every Copy To of a photo listed through a link refused as not the file picked.
    #[test]
    fn copy_to_copies_a_photo_picked_through_a_link() {
        let dir = std::env::temp_dir().join(format!("glimt-test-copy-link-{}", std::process::id()));
        let (from, to) = (dir.join("from"), dir.join("to"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(dir.join("photo.jpg"), "photo").unwrap();
        std::os::unix::fs::symlink(dir.join("photo.jpg"), from.join("a.jpg")).unwrap();
        let paths = [from.join("a.jpg")];
        let picked = crate::files::file_io::PickedFiles::new(paths.to_vec());
        let (_, picked) = picked.wait_for_fingerprints();
        let writes = crate::files::file_ops::JobWrites::TheFiles;
        let job = super::Job::new("Copying", 1, writes, Vec::new());
        let how = (super::Transfer::Copy, None);
        let (errors, put) = super::put_files(&paths, (&picked, &to), how, &job);
        assert_eq!(put.len(), 1, "{errors:?}");
        assert_eq!(std::fs::read_to_string(to.join("a.jpg")).unwrap(), "photo");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A sidecar whose move may have been done, and that no look can then find beside its file,
    /// which could not go back, is told as being at either name or at neither. Before, it was
    /// told as being at its old name, where it was not: here the share moved it and lost the
    /// answer, and the look at its new name failed.
    #[test]
    fn a_sidecar_in_doubt_is_told_at_either_name() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-side-doubt-{}", std::process::id()));
        let (from, to) = (dir.join("from"), dir.join("to"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(to.join("a.jpg"), "photo").unwrap();
        std::fs::write(from.join("a.jpg.xmp"), "own").unwrap();
        // Another file has taken the old name, so the photo cannot go back.
        std::fs::write(from.join("a.jpg"), "another").unwrap();
        let (side, at) = (from.join("a.jpg.xmp"), to.join("a.jpg.xmp"));
        let photo = from.join("a.jpg");
        let moving = std::collections::HashSet::from([&photo]);
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.loses_answers_from(&side, libc::EIO);
        share.fails_after_step(&side, &[&at], libc::EIO);
        let result = super::follow_or_go_back(
            (&photo, &to.join("a.jpg")),
            super::PhotoPut::Moved,
            &moving,
            (&mut Default::default(), None, &mut PendingSync::new()),
        );
        drop(share);
        let Err((file_is, told)) = result else {
            panic!("the sidecar followed")
        };
        assert_eq!(file_is, super::FileIs::AtNewName, "{told:?}");
        assert_eq!(std::fs::read_to_string(&at).unwrap(), "own");
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(told[0].contains("or at neither"), "{told:?}");
        assert!(told[0].contains(&at.display().to_string()), "{told:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A sidecar that cannot be moved (someone else's in a shared folder) is copied with its
    /// file, and the move tells that it is still at the old name, where the next file of that
    /// name would take it. Before, it was left there without a word.
    #[test]
    fn a_sidecar_left_behind_is_told() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-left-behind-{}", std::process::id()));
        let (from, to) = (dir.join("from"), dir.join("to"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(to.join("a.jpg"), "photo").unwrap();
        std::fs::write(from.join("a.jpg.xmp"), "keywords").unwrap();
        let photo = from.join("a.jpg");
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.cannot_rename_in_one_step();
        share.unlink_fails(&from.join("a.jpg.xmp"), libc::EPERM);
        let result = super::follow_or_go_back(
            (&photo, &to.join("a.jpg")),
            super::PhotoPut::Moved,
            &std::collections::HashSet::from([&photo]),
            (&mut Default::default(), None, &mut PendingSync::new()),
        );
        drop(share);
        let Err((super::FileIs::AtNewName, told)) = &result else {
            panic!("{result:?}")
        };
        assert!(told[0].contains("is still at its old name"), "{told:?}");
        assert_eq!(std::fs::read(to.join("a.jpg.xmp")).unwrap(), b"keywords");
        assert_eq!(std::fs::read(to.join("a.jpg")).unwrap(), b"photo");
        assert!(from.join("a.jpg.xmp").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A sidecar that is a symbolic link is never copied, so when it cannot be moved with its
    /// file (here a name taken at the new place) it stays at its old name, and the move tells
    /// it. The photo stays moved. Before, the failure was dropped without a word.
    #[test]
    fn a_linked_sidecar_that_cannot_follow_is_told() {
        let dir = std::env::temp_dir().join(format!("glimt-test-left-link-{}", std::process::id()));
        let (from, to) = (dir.join("from"), dir.join("to"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(to.join("a.jpg"), "photo").unwrap();
        std::fs::write(dir.join("target.xmp"), "keywords").unwrap();
        std::os::unix::fs::symlink(dir.join("target.xmp"), from.join("a.jpg.xmp")).unwrap();
        std::fs::write(to.join("a.jpg.xmp"), "other").unwrap();
        let photo = from.join("a.jpg");
        let result = super::follow_or_go_back(
            (&photo, &to.join("a.jpg")),
            super::PhotoPut::Moved,
            &std::collections::HashSet::from([&photo]),
            (&mut Default::default(), None, &mut PendingSync::new()),
        );
        let Err((super::FileIs::AtNewName, told)) = &result else {
            panic!("{result:?}")
        };
        assert!(told[0].contains("is a link"), "{told:?}");
        assert!(
            std::fs::symlink_metadata(from.join("a.jpg.xmp"))
                .unwrap()
                .is_symlink()
        );
        assert_eq!(std::fs::read(to.join("a.jpg.xmp")).unwrap(), b"other");
        assert_eq!(std::fs::read(to.join("a.jpg")).unwrap(), b"photo");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A Move whose sidecar cannot follow, and whose file's way back was done on a share that
    /// lost its answer, counts the file as back, so that its marks stay at its old name, and
    /// keeps its log for the next start. Before, the file counted as moved, its marks followed it
    /// to a name where nothing may be, and the log went with the job.
    #[test]
    fn a_move_whose_way_back_cannot_tell_keeps_its_log() {
        let dir = contract_folder("move-back-cannot-tell");
        let (from, to, logs) = (dir.join("from"), dir.join("to"), dir.join("logs"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        let (photo, moved) = (from.join("a.jpg"), to.join("a.jpg"));
        std::fs::write(&moved, "photo").unwrap();
        std::fs::write(from.join("a.jpg.xmp"), "own").unwrap();
        std::fs::write(to.join("a.jpg.xmp"), "other").unwrap();
        let mut log = super::journal::start_move_log(&logs).unwrap();
        log.note_in_a_test(&photo, &moved);
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.loses_answers_from(&moved, libc::EIO);
        share.fails(&photo, libc::EIO);
        let result = super::follow_or_go_back(
            (&photo, &moved),
            super::PhotoPut::Moved,
            &std::collections::HashSet::from([&photo]),
            (
                &mut Default::default(),
                Some(&mut log),
                &mut PendingSync::new(),
            ),
        );
        drop(share);
        assert!(
            matches!(result, Err((super::FileIs::Back, _))),
            "{result:?}"
        );
        log.remove_once_followed();
        crate::files::file_io::wait_for_queued_writes();
        crate::files::file_io::wait_for_queued_writes();
        let found = super::journal::move_jobs_cut_short(&logs);
        assert_eq!(found.len(), 1, "the log of a file that may be back went");
        drop(found);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A Move to a share whose sidecar cannot follow, and whose file's way back answers ENOENT
    /// there, keeps its log, and the next start makes the marks follow the file at its new name.
    /// The way back is judged by the name it took the file from, the step's new name on the
    /// share. Before, the log judged it by the old name on a local disk, took the ENOENT for a
    /// sure answer and went with the job, and the marks stayed at the old name for good.
    #[test]
    fn a_put_back_that_may_have_been_done_keeps_its_log() {
        let dir = contract_folder("put-back-on-a-share");
        let (from, to, logs) = (dir.join("from"), dir.join("to"), dir.join("logs"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        let (photo, moved) = (from.join("a.jpg"), to.join("a.jpg"));
        std::fs::write(&photo, "photo").unwrap();
        std::fs::write(from.join("a.jpg.xmp"), "own").unwrap();
        std::fs::write(to.join("a.jpg.xmp"), "other").unwrap();
        let mut log = super::journal::start_move_log(&logs).unwrap();
        log.note_in_a_test(&photo, &moved);
        std::fs::rename(&photo, &moved).unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.mounts_nfs_at(&to);
        share.fails(&moved, libc::ENOENT);
        let result = super::follow_or_go_back(
            (&photo, &moved),
            super::PhotoPut::Moved,
            &std::collections::HashSet::from([&photo]),
            (
                &mut Default::default(),
                Some(&mut log),
                &mut PendingSync::new(),
            ),
        );
        drop(share);
        assert!(
            matches!(result, Err((super::FileIs::Back, _))),
            "{result:?}"
        );
        log.remove_once_followed();
        crate::files::file_io::wait_for_queued_writes();
        crate::files::file_io::wait_for_queued_writes();
        let found = super::journal::move_jobs_cut_short(&logs);
        let went: Vec<_> = found.into_iter().flat_map(|(_, went)| went).collect();
        assert_eq!(
            went,
            vec![(photo, moved)],
            "the log of a file that may be away went"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// An Undo of a Move whose file went back to its sidecars keeps the Undo when the look at
    /// the file then fails, and does not count the file as moved back. Before, the file was
    /// counted at its old name, where its marks would have followed it, or its Undo was lost.
    #[test]
    fn a_failed_look_keeps_the_undo_of_a_move() {
        let dir = std::env::temp_dir().join(format!("glimt-test-undo-look-{}", std::process::id()));
        let (from, to) = (dir.join("from"), dir.join("to"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(to.join("a.cr2"), "cr2").unwrap();
        std::fs::write(to.join("a.nef"), "nef").unwrap();
        // a.cr2's own sidecar is a socket, which can be neither moved (its old name cannot be
        // unlinked) nor copied.
        let _socket = std::os::unix::net::UnixListener::bind(to.join("a.cr2.xmp")).unwrap();
        let moved = |n: &str| {
            let now = crate::files::file_io::fingerprint(&to.join(n)).unwrap();
            (from.join(n), to.join(n), now)
        };
        // a.cr2 alone, and then with another RAW file of its stem, which takes the stem's sidecar.
        for pairs in [vec![moved("a.cr2")], vec![moved("a.cr2"), moved("a.nef")]] {
            let share = crate::support::test_support::SimulatedShare::over(&dir);
            share.cannot_rename_in_one_step();
            share.unlink_fails(&to.join("a.cr2.xmp"), libc::EPERM);
            // The look before the move back answers, and the one after the file went back to
            // its sidecars does not.
            share.fails_after_step(&from.join("a.cr2"), &[&to.join("a.cr2")], libc::EIO);
            let at_move = pairs[0].2;
            let (back, left, errors) = super::move_back(pairs, None);
            drop(share);
            assert!(
                back.iter().all(|(now, _)| *now != to.join("a.cr2")),
                "{errors:?}"
            );
            assert_eq!(left.len(), 1, "{errors:?}");
            assert_eq!((&left[0].1, left[0].2), (&to.join("a.cr2"), at_move));
            assert_eq!(std::fs::read_to_string(to.join("a.cr2")).unwrap(), "cr2");
            // The second round starts again from the target.
            if from.join("a.nef").exists() {
                std::fs::rename(from.join("a.nef"), to.join("a.nef")).unwrap();
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// What the folder `dir` holds, sorted: each name with the text of its file (`a.jpg=photo`),
    /// a link as `a.jpg.xmp@` and anything else, such as a socket, as `a.jpg.xmp#`.
    fn contents_of(dir: &std::path::Path) -> Vec<String> {
        let mut held: Vec<String> = (std::fs::read_dir(dir).unwrap())
            .map(|entry| {
                let entry = entry.unwrap();
                let name = entry.file_name().to_string_lossy().into_owned();
                let kind = entry.file_type().unwrap();
                if kind.is_symlink() {
                    format!("{name}@")
                } else if kind.is_file() {
                    let text = std::fs::read_to_string(entry.path()).unwrap();
                    format!("{name}={text}")
                } else {
                    format!("{name}#")
                }
            })
            .collect();
        held.sort();
        held
    }

    /// The names `names` as owned texts, to compare with what `contents_of` returns.
    fn owned(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    /// Each row: the files of a folder, the photos picked in it, and the names in the folder they
    /// go to after a Move and after a Copy. The Undo of the Move brings every name back.
    /// Risk: a sidecar left behind for the next photo of its old name, or taken along by a photo
    /// that does not own it, once the transfer plan decides which sidecars go.
    #[test]
    fn each_photo_takes_its_own_sidecars_through_a_move_a_copy_and_its_undo() {
        // The files, those picked, the names moved, and the names copied.
        type Names = &'static [&'static str];
        let rows: [(Names, Names, Names, Names); 8] = [
            (
                &["a.jpg", "a.jpg.xmp"],
                &["a.jpg"],
                &["a.jpg", "a.jpg.xmp"],
                &["a.jpg", "a.jpg.xmp"],
            ),
            // A JPEG keeps Lightroom's metadata inside, so a.xmp is no sidecar of it.
            (&["a.jpg", "a.xmp"], &["a.jpg"], &["a.jpg"], &["a.jpg"]),
            (
                &["a.cr2", "a.cr2.xmp", "a.xmp"],
                &["a.cr2"],
                &["a.cr2", "a.cr2.xmp", "a.xmp"],
                &["a.cr2", "a.cr2.xmp", "a.xmp"],
            ),
            (
                &["a.CR2", "a.XMP"],
                &["a.CR2"],
                &["a.CR2", "a.XMP"],
                &["a.CR2", "a.XMP"],
            ),
            // Adobe's sidecar of two RAW files of one stem goes with the last of them moved, in
            // either order, and is neither's to copy.
            (
                &["a.cr2", "a.nef", "a.xmp"],
                &["a.cr2", "a.nef"],
                &["a.cr2", "a.nef", "a.xmp"],
                &["a.cr2", "a.nef"],
            ),
            (
                &["a.cr2", "a.nef", "a.xmp"],
                &["a.nef", "a.cr2"],
                &["a.cr2", "a.nef", "a.xmp"],
                &["a.cr2", "a.nef"],
            ),
            (
                &["a.cr2", "a.nef", "a.xmp"],
                &["a.cr2"],
                &["a.cr2"],
                &["a.cr2"],
            ),
            // A DNG, like a JPEG, has Adobe's metadata inside it.
            (&["a.dng", "a.xmp"], &["a.dng"], &["a.dng"], &["a.dng"]),
        ];
        let dir =
            std::env::temp_dir().join(format!("glimt-test-own-sidecars-{}", std::process::id()));
        let (from, to) = (dir.join("from"), dir.join("to"));
        let names = |d: &std::path::Path| -> Vec<String> {
            let mut names: Vec<String> = (contents_of(d).into_iter())
                .map(|held| held.split('=').next().unwrap().to_owned())
                .collect();
            names.sort();
            names
        };
        let sorted = |names: &[&str]| -> Vec<String> {
            let mut names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
            names.sort();
            names
        };
        for (files, picked, moved, copied) in rows {
            for transfer in [super::Transfer::Move, super::Transfer::Copy] {
                let _ = std::fs::remove_dir_all(&dir);
                std::fs::create_dir_all(&from).unwrap();
                std::fs::create_dir_all(&to).unwrap();
                for file in files {
                    std::fs::write(from.join(file), file).unwrap();
                }
                let paths: Vec<PathBuf> = picked.iter().map(|p| from.join(p)).collect();
                let job = super::Job::new(
                    "Moving",
                    paths.len(),
                    crate::files::file_ops::JobWrites::TheFiles,
                    Vec::new(),
                );
                let picked_now = crate::files::file_io::PickedFiles::new(paths.clone());
                let (_, fingerprints) = picked_now.wait_for_fingerprints();
                let how = (transfer, None);
                let (errors, put) = super::put_files(&paths, (&fingerprints, &to), how, &job);
                let case = format!("{transfer:?} of {picked:?} among {files:?}: {errors:?}");
                assert!(errors.is_empty() && put.len() == paths.len(), "{case}");
                let (went, stayed): (Vec<&str>, Vec<&str>) = match transfer {
                    super::Transfer::Move => files.iter().partition(|f| moved.contains(f)),
                    super::Transfer::Copy => (copied.to_vec(), files.to_vec()),
                };
                assert_eq!(names(&to), sorted(&went), "{case}");
                assert_eq!(names(&from), sorted(&stayed), "{case}");
                if transfer == super::Transfer::Copy {
                    continue;
                }
                let pairs = (put.iter())
                    .map(|(f, t)| {
                        let now = crate::files::file_io::fingerprint(t).unwrap();
                        (f.clone(), t.clone(), now)
                    })
                    .collect();
                let (back, left, errors) = super::move_back(pairs, None);
                assert!(
                    back.len() == paths.len() && left.is_empty(),
                    "{case}: {errors:?}"
                );
                assert!(errors.is_empty(), "{case}: {errors:?}");
                assert_eq!(names(&from), sorted(files), "{case}");
                assert!(names(&to).is_empty(), "{case}");
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Each row: a failure at one step of moving `a.jpg` with its sidecar `a.jpg.xmp`, and what a
    /// Move and a Copy from `from` to `to`, and the Undo of a Move from `to` back to `from`, each
    /// end with: what the folder the photo leaves and the folder it goes to hold, how the job
    /// counts the photo, and words of the first error told, `""` when none is told.
    /// Risk: after a failed step, the photo, its sidecar or its Undo end elsewhere than before,
    /// or another failure is told, once the transfer plan and its carrying-out take over.
    #[test]
    fn each_failed_step_ends_the_photo_and_its_sidecar_as_before() {
        use crate::support::test_support::SimulatedShare;
        use std::path::Path;
        use std::sync::atomic::Ordering;
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Way {
            Move,
            Copy,
            Undo,
        }
        // A fault made after the pick, in the folder `source` the photo leaves, the folder
        // `target` it goes to, or through the rules of the share over both and the test hooks,
        // which may stop the job.
        type Fault = fn(&Path, &Path, &std::sync::Arc<super::Job>, &Share);
        // What the source and the target hold after it, how the photo is counted (`put` or
        // `stays` by a Move or Copy; `back`, `left` to be undone again or `dropped` by an Undo),
        // and words of the first error told.
        type Ended = (
            &'static [&'static str],
            &'static [&'static str],
            &'static str,
            &'static str,
        );
        // The share over the test's folder, for the way the photo goes. A Copy unlinks no old
        // name and moves nothing, so it gets no rule for either.
        struct Share(SimulatedShare, Way);
        impl Share {
            fn unlink_fails(&self, name: PathBuf, errno: i32) {
                self.0.cannot_rename_in_one_step();
                if self.1 != Way::Copy {
                    self.0.unlink_fails(&name, errno);
                }
            }
            fn moves_cross_devices(&self) {
                if self.1 != Way::Copy {
                    self.0.moves_cross_devices();
                }
            }
            fn after_open_to_copy(&self, name: PathBuf, work: impl FnOnce() + Send + 'static) {
                self.0.after_open_to_copy(&name, work);
            }
        }
        const PHOTO: &[&str] = &["a.jpg.xmp=own", "a.jpg=photo"];
        const NONE: &[&str] = &[];
        let rows: [(&str, Fault, [Ended; 3]); 10] = [
            (
                "the photo replaced after its pick",
                |source, _, _, _| std::fs::write(source.join("a.jpg"), "other photo").unwrap(),
                [
                    (
                        &["a.jpg.xmp=own", "a.jpg=other photo"],
                        NONE,
                        "stays",
                        "changed meanwhile",
                    ),
                    (
                        &["a.jpg.xmp=own", "a.jpg=other photo"],
                        NONE,
                        "stays",
                        "changed meanwhile",
                    ),
                    (
                        &["a.jpg.xmp=own", "a.jpg=other photo"],
                        NONE,
                        "dropped",
                        "another file has taken its place",
                    ),
                ],
            ),
            (
                "the new name taken",
                |_, target, _, _| std::fs::write(target.join("a.jpg"), "taken").unwrap(),
                [
                    (PHOTO, &["a.jpg=taken"], "stays", "already exists"),
                    (PHOTO, &["a.jpg=taken"], "stays", "already exists"),
                    (PHOTO, &["a.jpg=taken"], "left", "already exists"),
                ],
            ),
            (
                "a sidecar at the new name",
                |_, target, _, _| std::fs::write(target.join("a.jpg.xmp"), "taken").unwrap(),
                [
                    (PHOTO, &["a.jpg.xmp=taken"], "stays", "already exists"),
                    (PHOTO, &["a.jpg.xmp=taken"], "stays", "already exists"),
                    (PHOTO, &["a.jpg.xmp=taken"], "left", "already exists"),
                ],
            ),
            (
                "the photo's step refused",
                |source, _, _, share| share.unlink_fails(source.join("a.jpg"), libc::EPERM),
                [
                    (PHOTO, NONE, "stays", "not permitted"),
                    (PHOTO, PHOTO, "put", ""),
                    (PHOTO, NONE, "left", "not permitted"),
                ],
            ),
            (
                "the photo's step done with its answer lost",
                |source, _, _, share| share.unlink_fails(source.join("a.jpg"), libc::EIO),
                [
                    (PHOTO, &["a.jpg=photo"], "stays", "under both names"),
                    (PHOTO, PHOTO, "put", ""),
                    (PHOTO, &["a.jpg=photo"], "left", "under both names"),
                ],
            ),
            (
                "the sidecar's step refused, so it is copied",
                |source, _, _, share| share.unlink_fails(source.join("a.jpg.xmp"), libc::EPERM),
                [
                    (&["a.jpg.xmp=own"], PHOTO, "put", "still at its old name"),
                    (PHOTO, PHOTO, "put", ""),
                    (&["a.jpg.xmp=own"], PHOTO, "back", "still at its old name"),
                ],
            ),
            (
                "the sidecar's step done with its answer lost",
                |source, _, _, share| share.unlink_fails(source.join("a.jpg.xmp"), libc::EIO),
                [
                    (PHOTO, NONE, "stays", "with its sidecar"),
                    (PHOTO, PHOTO, "put", ""),
                    (PHOTO, NONE, "left", "with its sidecar"),
                ],
            ),
            (
                "a sidecar that can be neither moved nor copied",
                |source, _, _, share| {
                    let side = source.join("a.jpg.xmp");
                    std::fs::remove_file(&side).unwrap();
                    drop(std::os::unix::net::UnixListener::bind(&side).unwrap());
                    // A Copy's photo takes its name only after its sidecar, so it renames
                    // nothing here.
                    if share.1 != Way::Copy {
                        share.unlink_fails(side, libc::EPERM);
                    }
                },
                [
                    (
                        &["a.jpg.xmp#", "a.jpg=photo"],
                        NONE,
                        "stays",
                        "stays where it was",
                    ),
                    (
                        &["a.jpg.xmp#", "a.jpg=photo"],
                        NONE,
                        "stays",
                        "stays where it was",
                    ),
                    (
                        &["a.jpg.xmp#", "a.jpg=photo"],
                        NONE,
                        "left",
                        "stays where it was",
                    ),
                ],
            ),
            (
                "a sidecar that is a link and cannot move",
                |source, _, _, share| {
                    let side = source.join("a.jpg.xmp");
                    std::fs::remove_file(&side).unwrap();
                    std::os::unix::fs::symlink("elsewhere.xmp", &side).unwrap();
                    share.unlink_fails(side, libc::EPERM);
                },
                [
                    (&["a.jpg.xmp@"], &["a.jpg=photo"], "put", "is a link"),
                    (&["a.jpg.xmp@", "a.jpg=photo"], &["a.jpg=photo"], "put", ""),
                    (&["a.jpg.xmp@"], &["a.jpg=photo"], "back", "is a link"),
                ],
            ),
            // The Undo has no Stop, and goes on.
            (
                "a Stop while the photo is copied to another disk",
                |source, _, job, share| {
                    share.moves_cross_devices();
                    let job = std::sync::Arc::clone(job);
                    let stop = move || job.stop_requested.store(true, Ordering::Relaxed);
                    share.after_open_to_copy(source.join("a.jpg"), stop);
                },
                [
                    (PHOTO, NONE, "stays", ""),
                    (PHOTO, NONE, "stays", ""),
                    (NONE, PHOTO, "back", ""),
                ],
            ),
        ];
        let dir = std::env::temp_dir().join(format!(
            "glimt-test-each-failed-step-{}",
            std::process::id()
        ));
        let (from, to) = (dir.join("from"), dir.join("to"));
        let mut wrong = Vec::new();
        for (fault_name, fault, ends) in rows {
            let ways = [Way::Move, Way::Copy, Way::Undo].into_iter().zip(ends);
            for (way, (source_holds, target_holds, counted, told)) in ways {
                let _ = std::fs::remove_dir_all(&dir);
                std::fs::create_dir_all(&from).unwrap();
                std::fs::create_dir_all(&to).unwrap();
                let (source, target) = match way {
                    Way::Undo => (&to, &from),
                    Way::Move | Way::Copy => (&from, &to),
                };
                let (photo, put_at) = (source.join("a.jpg"), target.join("a.jpg"));
                std::fs::write(&photo, "photo").unwrap();
                std::fs::write(source.join("a.jpg.xmp"), "own").unwrap();
                let job = super::Job::new(
                    "Moving",
                    1,
                    crate::files::file_ops::JobWrites::TheFiles,
                    Vec::new(),
                );
                let job = std::sync::Arc::new(job);
                let picked = crate::files::file_io::PickedFiles::new(vec![photo.clone()]);
                let (_, picked) = picked.wait_for_fingerprints();
                let at_move = crate::files::file_io::fingerprint(&photo).unwrap();
                let share = Share(SimulatedShare::over(&dir), way);
                fault(source, target, &job, &share);
                let (errors, counted_as) = match way {
                    Way::Undo => {
                        let moved = (put_at.clone(), photo.clone(), at_move);
                        let (back, left, errors) = super::move_back(vec![moved.clone()], None);
                        let counted_as = match (&back[..], &left[..]) {
                            ([], []) => "dropped",
                            ([pair], []) if *pair == (photo.clone(), put_at.clone()) => "back",
                            ([], [one]) if *one == moved => "left",
                            _ => panic!("{fault_name}: {back:?} {left:?} {errors:?}"),
                        };
                        (errors, counted_as)
                    }
                    Way::Move | Way::Copy => {
                        let transfer = match way {
                            Way::Move => super::Transfer::Move,
                            _ => super::Transfer::Copy,
                        };
                        let paths = [photo.clone()];
                        let how = (transfer, None);
                        let (errors, put) = super::put_files(&paths, (&picked, target), how, &job);
                        let counted_as = match &put[..] {
                            [] => "stays",
                            [pair] if *pair == (photo.clone(), put_at.clone()) => "put",
                            _ => panic!("{way:?}, {fault_name}: {put:?} {errors:?}"),
                        };
                        (errors, counted_as)
                    }
                };
                drop(share);
                let is_told = match told {
                    "" => errors.is_empty(),
                    words => errors.first().is_some_and(|e| e.contains(words)),
                };
                let ended = (contents_of(source), contents_of(target), counted_as);
                let expected = (owned(source_holds), owned(target_holds), counted);
                if ended != expected || !is_told {
                    wrong.push(format!("{way:?}, {fault_name}: {ended:?} {errors:?}"));
                }
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// Each row: how the sidecar of a photo already at its new name failed to follow it, how the
    /// photo's way back went, and then where the photo counts as being, what its old folder and
    /// its new one hold, and words of each error told. Rows for a Move and for a Copy.
    /// Risk: after a failure, the photo and its sidecar end apart, or the user is not told where
    /// they may be.
    #[test]
    fn where_the_photo_and_its_sidecar_end_after_the_sidecar_failed() {
        use super::FileIs::{AtNewName, Back};
        use super::Transfer::{Copy, Move};
        use crate::support::test_support::SimulatedShare;
        use std::path::Path;
        // A fault made in the photo's old folder `from` or its new one `to`, by the files or by
        // the rules of the share over both.
        type Fault = fn(&Path, &Path, &SimulatedShare);
        // The sidecar's new name is taken, or its move is done and the answer lost.
        let sidecar_name_taken: Fault =
            |_, to, _| std::fs::write(to.join("a.jpg.xmp"), "other").unwrap();
        let lost: Fault = |from, _, share| {
            share.cannot_rename_in_one_step();
            share.unlink_fails(&from.join("a.jpg.xmp"), libc::EIO);
        };
        // The way back goes; the old name is taken (a Move) or the original is gone (a Copy); or
        // the look before it answers NotFound on a share, which may have moved the photo.
        let goes: Fault = |_, _, _| {};
        let old_name_taken: Fault =
            |from, _, _| std::fs::write(from.join("a.jpg"), "another").unwrap();
        let original_gone: Fault = |from, _, _| std::fs::remove_file(from.join("a.jpg")).unwrap();
        let in_doubt: Fault = |_, to, share| {
            share.mounts_nfs_at(to);
            share.fails(&to.join("a.jpg"), libc::ENOENT);
        };
        // The look at a Copy's original fails, so that it cannot be told there.
        let original_not_looked_at: Fault =
            |from, _, share| share.fails(&from.join("a.jpg"), libc::EIO);
        type Row<'a> = (
            super::Transfer,
            Fault,
            Fault,
            super::FileIs,
            &'a [&'a str],
            &'a [&'a str],
            &'a [&'a str],
        );
        let with_sidecar = "stays where it was, with its sidecar";
        let at_side = "and this sidecar at";
        let not_known = "went back is not known";
        let both = ["a.jpg.xmp=own", "a.jpg=photo"];
        let rows: [Row; 9] = [
            (
                Move,
                sidecar_name_taken,
                goes,
                Back,
                &both,
                &["a.jpg.xmp=other"],
                &[with_sidecar],
            ),
            (
                Move,
                sidecar_name_taken,
                old_name_taken,
                AtNewName,
                &["a.jpg.xmp=own", "a.jpg=another"],
                &["a.jpg.xmp=other", "a.jpg=photo"],
                &[at_side],
            ),
            (
                Move,
                sidecar_name_taken,
                in_doubt,
                Back,
                &["a.jpg.xmp=own"],
                &["a.jpg.xmp=other", "a.jpg=photo"],
                &[not_known],
            ),
            (Move, lost, goes, Back, &both, &[], &[with_sidecar]),
            (
                Move,
                lost,
                old_name_taken,
                AtNewName,
                &["a.jpg=another"],
                &both,
                &[],
            ),
            // The photo counts as back at its old name, and may be at either name, so its
            // sidecar stays at both names, where its failed step left it, and both are told.
            // Before, the sidecar was finished at the new name, and nothing was told.
            (
                Move,
                lost,
                in_doubt,
                Back,
                &["a.jpg.xmp=own"],
                &both,
                &[not_known],
            ),
            (
                Copy,
                sidecar_name_taken,
                goes,
                Back,
                &both,
                &["a.jpg.xmp=other"],
                &[with_sidecar],
            ),
            (
                Copy,
                sidecar_name_taken,
                original_gone,
                AtNewName,
                &["a.jpg.xmp=own"],
                &["a.jpg.xmp=other", "a.jpg=photo"],
                &[at_side],
            ),
            // A copy's way back is no longer in doubt on the share of `in_doubt`: the copy has
            // no name until the copies of its sidecars have theirs, and goes back by the removal
            // of its own hidden part, which no look at the photo's name decides, and no rule of
            // that share answers. Before, the look at its name answered ENOENT, and the copy
            // stayed there, its way back not known. What it cannot tell now is whether its
            // original is there, and then it takes its name, as it may be the only one left.
            (
                Copy,
                sidecar_name_taken,
                original_not_looked_at,
                AtNewName,
                &both,
                &["a.jpg.xmp=other", "a.jpg=photo"],
                &[at_side],
            ),
        ];
        let dir = std::env::temp_dir().join(format!(
            "glimt-test-after-a-sidecar-failed-{}",
            std::process::id()
        ));
        let (from, to) = (dir.join("from"), dir.join("to"));
        let mut wrong = Vec::new();
        for (row, (transfer, fails, way_back, file_is, from_holds, to_holds, told)) in
            rows.into_iter().enumerate()
        {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&from).unwrap();
            std::fs::create_dir_all(&to).unwrap();
            std::fs::write(from.join("a.jpg.xmp"), "own").unwrap();
            let photo = from.join("a.jpg");
            // A Move put the photo at its new name. A Copy made its copy under a hidden name,
            // which takes the photo's name only once the copies of its sidecars have theirs.
            let put = match transfer {
                Move => {
                    std::fs::write(to.join("a.jpg"), "photo").unwrap();
                    super::PhotoPut::Moved
                }
                Copy => {
                    std::fs::write(&photo, "photo").unwrap();
                    let picked = crate::files::file_io::fingerprint(&photo).unwrap();
                    let at = to.join("a.jpg");
                    let made = super::copy_never_over_until_stopped(&photo, &at, picked, &|| false);
                    super::PhotoPut::Copied(Box::new(made.done_in_a_test()))
                }
            };
            let share = SimulatedShare::over(&dir);
            fails(&from, &to, &share);
            way_back(&from, &to, &share);
            let moving = match transfer {
                Move => std::collections::HashSet::from([&photo]),
                Copy => std::collections::HashSet::new(),
            };
            let result = super::follow_or_go_back(
                (&photo, &to.join("a.jpg")),
                put,
                &moving,
                (&mut Default::default(), None, &mut PendingSync::new()),
            );
            drop(share);
            let ended = (contents_of(&from), contents_of(&to));
            let is_as_before = result.as_ref().is_err_and(|(is, said)| {
                *is == file_is
                    && said.len() == told.len()
                    && said
                        .iter()
                        .zip(told)
                        .all(|(said, words)| said.contains(words))
            });
            if !is_as_before || ended != (owned(from_holds), owned(to_holds)) {
                wrong.push(format!("row {row}, {transfer:?}: {result:?} {ended:?}"));
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A Move whose rename was done on a share that lost its answer, and whose new name could
    /// then not be looked at, counts the file as not moved, and keeps its log for the next
    /// start, which finds the file at its new name by its fingerprint. Before, the log went with
    /// the job, and the file's marks stayed at its old name for good.
    #[test]
    fn a_move_that_cannot_tell_keeps_its_log_for_the_next_start() {
        let dir = contract_folder("move-cannot-tell");
        let (to, logs, a) = (dir.join("sub"), dir.join("logs"), dir.join("a.png"));
        let job = super::Job::new(
            "Moving",
            1,
            crate::files::file_ops::JobWrites::TheFiles,
            Vec::new(),
        );
        let mut log = super::journal::start_move_log(&logs).unwrap();
        let picked = crate::files::file_io::PickedFiles::new(vec![a.clone()]);
        let (_, picked) = picked.wait_for_fingerprints();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.loses_answers_from(&a, libc::EIO);
        share.fails_after_step(&a, &[&to.join("a.png")], libc::EIO);
        let (errors, put) = super::put_files(
            std::slice::from_ref(&a),
            (&picked, &to),
            (super::Transfer::Move, Some(&mut log)),
            &job,
        );
        drop(share);
        assert!(put.is_empty() && errors.len() == 1, "{errors:?}");
        log.remove_once_followed();
        crate::files::file_io::wait_for_queued_writes();
        crate::files::file_io::wait_for_queued_writes();
        let found = super::journal::move_jobs_cut_short(&logs);
        let went: Vec<_> = found.into_iter().map(|(_, went)| went).collect();
        assert_eq!(went, vec![vec![(a.clone(), to.join("a.png"))]]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A Move whose first photo's rename may have been done, on an NFS share that lost its
    /// answer, keeps its log, also when the photo after it in the same batch is on a local disk.
    /// The failure is judged by the failed step's own line, not by the last line of the batch
    /// that the log wrote ahead.
    /// Risk: a step of a batch judged by another step's names, so that the log that the next
    /// start needs goes with the job, and the photo's marks stay at its old name.
    #[test]
    fn a_failed_step_of_a_batch_is_judged_by_its_own_line() {
        let dir = contract_folder("move-batch-judged");
        let (nfs, local) = (dir.join("nfs"), dir.join("local"));
        let (to, logs) = (dir.join("to"), dir.join("logs"));
        for folder in [&nfs, &local, &to] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let (a, b) = (nfs.join("a.png"), local.join("b.png"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        let writes = crate::files::file_ops::JobWrites::TheFiles;
        let job = super::Job::new("Moving", 2, writes, Vec::new());
        let mut log = super::journal::start_move_log(&logs).unwrap();
        let picked = crate::files::file_io::PickedFiles::new(vec![a.clone(), b.clone()]);
        let (_, picked) = picked.wait_for_fingerprints();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.mounts_nfs_at(&nfs);
        share.loses_answers_from(&a, libc::ENOENT);
        share.fails_after_step(&a, &[&to.join("a.png")], libc::EIO);
        let (errors, put) = super::put_files(
            &[a.clone(), b.clone()],
            (&picked, &to),
            (super::Transfer::Move, Some(&mut log)),
            &job,
        );
        drop(share);
        assert_eq!(put, vec![(b, to.join("b.png"))], "{errors:?}");
        log.remove_once_followed();
        crate::files::file_io::wait_for_queued_writes();
        crate::files::file_io::wait_for_queued_writes();
        let found = super::journal::move_jobs_cut_short(&logs);
        let went: Vec<_> = found.into_iter().flat_map(|(_, went)| went).collect();
        assert!(
            went.contains(&(a, to.join("a.png"))),
            "the log of a photo that may have gone went: {went:?}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A Move whose log cannot be written, on a full home disk say, still moves its files, and
    /// the log keeps the failure to be told once. Before, every file stayed, because its line
    /// could not be written, and a Move is how a full disk is cleared.
    #[test]
    fn a_move_goes_on_when_its_log_cannot_be_written() {
        let dir = contract_folder("move-log-full");
        let to = dir.join("sub");
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        let job = super::Job::new(
            "Moving",
            2,
            crate::files::file_ops::JobWrites::TheFiles,
            Vec::new(),
        );
        let mut log = super::journal::MoveLog::refusing_writes(&dir.join("log"));
        let paths = [a.clone(), b.clone()];
        let picked = crate::files::file_io::PickedFiles::new(paths.to_vec());
        let (_, picked) = picked.wait_for_fingerprints();
        let moved = super::put_files(
            &paths,
            (&picked, &to),
            (super::Transfer::Move, Some(&mut log)),
            &job,
        );
        let went = vec![(a, to.join("a.png")), (b, to.join("b.png"))];
        assert_eq!(moved, (Vec::new(), went));
        assert!(log.take_failure().is_some());
        assert!(log.take_failure().is_none(), "told once");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The case of a Move, a Copy or the Undo of a Move (`job`) of photos with their sidecars
    /// between the folders `from` and `to` in `dir`, on `disk`: a JPEG with its sidecar, a RAW
    /// file with its own sidecar and Adobe's beside a JPEG of its name stem that stays, and a
    /// photo whose name another file has taken where it goes. The Undo of a Move starts where
    /// the Move put the photos.
    fn photos_moved(
        dir: &std::path::Path,
        job: crate::support::test_support::CaseJob,
        disk: crate::support::test_support::CaseDisk,
    ) -> crate::support::test_support::Case {
        use crate::support::test_support::{Case, CaseFile, CaseFileIs, CaseJob, CaseTo};
        let (from, to) = (dir.join("from"), dir.join("to"));
        // An Undo takes the photos back from where the Move put them.
        let (there, back) = match job {
            CaseJob::UndoOfAMove => (&to, &from),
            _ => (&from, &to),
        };
        let (a, raw, taken) = (
            there.join("a.jpg"),
            there.join("IMG_1.CR2"),
            there.join("c.jpg"),
        );
        let file = |path: PathBuf, is, marks| CaseFile { path, is, marks };
        let sidecar = |path: PathBuf, of: &PathBuf, marks| {
            file(path, CaseFileIs::Sidecar(vec![of.clone()]), marks)
        };
        let files = vec![
            file(a.clone(), CaseFileIs::Photo, (1, 1)),
            sidecar(there.join("a.jpg.xmp"), &a, (0, 0)),
            file(raw.clone(), CaseFileIs::Photo, (2, 2)),
            sidecar(there.join("IMG_1.CR2.xmp"), &raw, (0, 0)),
            sidecar(there.join("IMG_1.XMP"), &raw, (0, 0)),
            file(there.join("IMG_1.JPG"), CaseFileIs::Photo, (4, 3)),
            file(taken.clone(), CaseFileIs::Photo, (8, 4)),
            file(back.join("c.jpg"), CaseFileIs::Other, (16, 5)),
        ];
        let picked = vec![a, raw, taken];
        let to = match job {
            CaseJob::UndoOfAMove => CaseTo::Names(
                picked
                    .iter()
                    .map(|p| back.join(p.file_name().unwrap()))
                    .collect(),
            ),
            _ => CaseTo::Folder(back.clone()),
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

    /// Does the job of `case`, a Move, a Copy or the Undo of a Move, as the window's job does,
    /// with a log for a Move and its Undo.
    fn transfer_job(case: &crate::support::test_support::Case) {
        use crate::support::test_support::{CaseJob, CaseTo};
        let log = (case.job != CaseJob::Copy).then(|| super::journal::start_move_log(&case.logs()));
        let mut log = log.map(Result::unwrap);
        match (&case.to, case.job) {
            (CaseTo::Names(before), CaseJob::UndoOfAMove) => {
                let fingerprint = |now| crate::files::file_io::fingerprint(now).unwrap();
                let moved = (before.iter().zip(&case.picked))
                    .map(|(before, now)| (before.clone(), now.clone(), fingerprint(now)))
                    .collect();
                let (_back, _left, _errors) = super::move_back(moved, log.as_mut());
            }
            (CaseTo::Folder(to), job) => {
                let transfer = match job {
                    CaseJob::Copy => super::Transfer::Copy,
                    _ => super::Transfer::Move,
                };
                let writes = crate::files::file_ops::JobWrites::TheFiles;
                let job = super::Job::new("Moving", case.picked.len(), writes, Vec::new());
                let picked = crate::files::file_io::PickedFiles::new(case.picked.clone());
                let (_, picked) = picked.wait_for_fingerprints();
                let how = (transfer, log.as_mut());
                let (_errors, _put) = super::put_files(&case.picked, (&picked, to), how, &job);
            }
            (to, job) => panic!("no transfer {job:?} to {to:?}"),
        }
    }

    /// Does what the next start does with the logs of Moves that `case` left: the marks follow
    /// the files that went, and each log goes once they have.
    fn start_after_a_transfer(
        case: &crate::support::test_support::Case,
    ) -> crate::support::test_support::Started {
        let mut went = Vec::new();
        for (log, files) in super::journal::move_jobs_cut_short(&case.logs()) {
            went.extend(files);
            log.remove_once_followed();
        }
        // The log goes after the writes of the user's folders and then of Glimt's own files.
        crate::files::file_io::wait_for_queued_writes();
        crate::files::file_io::wait_for_queued_writes();
        crate::support::test_support::Started {
            followed: went,
            ..Default::default()
        }
    }

    /// Returns which job the case of `seed` of a property test does: a Move, a Copy or the Undo
    /// of a Move.
    fn transfer_of(seed: u64) -> crate::support::test_support::CaseJob {
        use crate::support::test_support::CaseJob;
        [CaseJob::Move, CaseJob::Copy, CaseJob::UndoOfAMove][(seed % 3) as usize]
    }

    /// Returns the moment that a property test picks for the case of `seed`, whose job passes
    /// through `moments` moments, and how the job is stopped there: a kill, or a power cut that
    /// leaves the bytes of the job's log that were synced and those after them up to a length it
    /// picks, with the changes of names synced in each folder, up to the last sync, or up to a
    /// moment it picks.
    fn random_stop_of_a_transfer(
        seed: u64,
        moments: usize,
    ) -> Option<(usize, crate::support::test_support::Stop)> {
        use crate::support::test_support::{KeptBytes, KeptNames, Seeded, Stop};
        // Other numbers than those that made the case.
        let mut random = Seeded::new(seed.wrapping_mul(0x2545_f491_4f6c_dd1d));
        let at = 1 + random.below(moments + 1);
        let bytes = KeptBytes::UpToALength(random.number() as u64);
        let stops = [
            Stop::Kill,
            Stop::PowerCut(KeptNames::SyncedInEachFolder, bytes),
            Stop::PowerCut(KeptNames::UpToTheLastSync, bytes),
            Stop::PowerCut(KeptNames::UpToAMoment(random.number() as u64), bytes),
        ];
        Some((at, stops[random.below(stops.len())]))
    }

    /// A Move of photos with their sidecars, killed, and cut off by a power cut, at each moment
    /// of its job and after its end, on a disk that renames in one step and on one that renames
    /// by a link and an unlink, and the next start.
    /// Risk: a kill between two steps of a Move loses a photo or a sidecar, parts them, or
    /// leaves a photo's marks at another name than its own once the next start has followed it.
    #[test]
    fn a_move_killed_at_any_moment_is_put_right_at_the_next_start() {
        use crate::support::test_support::{CaseDisk, CaseJob, KilledJob};
        let disks = [CaseDisk::Local, CaseDisk::NoRenameInOneStep];
        let case = |dir: &std::path::Path, seed: u64| {
            photos_moved(dir, CaseJob::Move, disks[seed as usize])
        };
        let killed = KilledJob {
            name: "move",
            case: &case,
            job: &transfer_job,
            start: &|case, _| start_after_a_transfer(case),
        };
        let every_stop = |_, _| crate::support::test_support::EVERY_STOP.to_vec();
        killed.at_every_moment(&[0, 1], &every_stop);
    }

    /// The Undo of a Move of photos with their sidecars, killed, and cut off by a power cut, at
    /// each moment of its job and after its end, on a disk that renames in one step and on one
    /// that renames by a link and an unlink, and the next start.
    /// Risk: a kill between two steps of the Undo of a Move loses a photo or a sidecar, parts
    /// them, or leaves a photo's marks at another name than its own after the next start.
    #[test]
    fn an_undo_of_a_move_killed_at_any_moment_is_put_right_at_the_next_start() {
        use crate::support::test_support::{CaseDisk, CaseJob, KilledJob};
        let disks = [CaseDisk::Local, CaseDisk::NoRenameInOneStep];
        let case = |dir: &std::path::Path, seed: u64| {
            photos_moved(dir, CaseJob::UndoOfAMove, disks[seed as usize])
        };
        let killed = KilledJob {
            name: "undo-of-a-move",
            case: &case,
            job: &transfer_job,
            start: &|case, _| start_after_a_transfer(case),
        };
        let every_stop = |_, _| crate::support::test_support::EVERY_STOP.to_vec();
        killed.at_every_moment(&[0, 1], &every_stop);
    }

    /// A Copy of photos with their sidecars, killed, and cut off by a power cut, at each moment
    /// of its job and after its end.
    /// It keeps no log, so the next start has nothing to do. The copy of a photo takes its name
    /// only after the copies of its sidecars, so a kill never leaves it without them. One just
    /// before leaves those beside the name it was to take, with the copy whole under a hidden
    /// name. Before, a kill between the photo and its sidecar left the copy without it.
    /// Risk: a kill during a Copy changes or takes away a photo, a sidecar or its marks, or
    /// leaves a part of a copy under a name of its own, a copy of a sidecar without its photo,
    /// or a copy of a photo without the copies of its sidecars.
    #[test]
    fn a_copy_killed_at_any_moment_leaves_the_photos_as_they_were() {
        use crate::support::test_support::{CaseDisk, CaseJob, KilledJob};
        let case = |dir: &std::path::Path, _| photos_moved(dir, CaseJob::Copy, CaseDisk::Local);
        let killed = KilledJob {
            name: "copy",
            case: &case,
            job: &transfer_job,
            start: &|_, _| Default::default(),
        };
        let every_stop = |_, _| crate::support::test_support::EVERY_STOP.to_vec();
        killed.at_every_moment(&[0], &every_stop);
    }

    /// Property: folders of photos made from a seed (`Case::generated`), with and without their
    /// own sidecars, RAW files of one name stem or two with JPEGs beside them and Adobe's
    /// sidecars, and other files at names they would take, Moved, Copied, or Moved back by an
    /// Undo, on a disk that renames in one step, by a link and an unlink, or onto another disk.
    /// Each job is killed, or cut off by a power cut, at a moment its seed picks, and then the
    /// next start puts it right. A failure names its seed, which GLIMT_FUZZ=1 GLIMT_FUZZ_SEED=S
    /// runs again alone.
    /// Risk: a kill or a power cut between two steps of a Move, a Copy or an Undo of a Move, in a
    /// folder and on a disk that no fixed test has, loses a photo or a sidecar, parts them, or
    /// leaves a photo's marks at another name than its own once the next start has followed it.
    #[test]
    fn transfers_of_random_folders_stopped_at_random_moments_are_put_right() {
        use crate::support::test_support::{Case, KilledJob};
        let case = |dir: &std::path::Path, seed: u64| Case::generated(dir, seed, transfer_of(seed));
        let killed = KilledJob {
            name: "transfers",
            case: &case,
            job: &transfer_job,
            start: &|case, _| start_after_a_transfer(case),
        };
        killed.at_random_moments(128, &random_stop_of_a_transfer);
    }

    /// A Move of more photos than its log writes down ahead at once (`STEPS_WRITTEN_AHEAD`)
    /// writes down the steps of every later batch too, so that a kill late in a large Move leaves
    /// no photo's marks at its old name.
    #[test]
    fn every_batch_of_a_large_move_is_written_down() {
        let dir = contract_folder("move-every-batch");
        let (from, to, logs) = (dir.join("from"), dir.join("to"), dir.join("logs"));
        for folder in [&from, &to] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let paths: Vec<PathBuf> = (0..=super::STEPS_WRITTEN_AHEAD)
            .map(|n| from.join(format!("{n}.png")))
            .collect();
        for path in &paths {
            std::fs::write(path, "x").unwrap();
        }
        let writes = crate::files::file_ops::JobWrites::TheFiles;
        let job = super::Job::new("Moving", paths.len(), writes, Vec::new());
        let mut log = super::journal::start_move_log(&logs).unwrap();
        let picked = crate::files::file_io::PickedFiles::new(paths.clone());
        let (_, picked) = picked.wait_for_fingerprints();
        let (errors, put) = super::put_files(
            &paths,
            (&picked, &to),
            (super::Transfer::Move, Some(&mut log)),
            &job,
        );
        assert_eq!(put.len(), paths.len(), "{errors:?}");
        // Left on disk, as a kill leaves it.
        drop(log);
        let found = super::journal::move_jobs_cut_short(&logs);
        let went: usize = found.into_iter().map(|(_, went)| went.len()).sum();
        assert_eq!(went, paths.len());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
