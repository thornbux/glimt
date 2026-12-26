//! The carrying-out of a delete to the trash or for good: the chunks of a delete, each photo's
//! sidecars going with it or coming back, and the files that the trash refused, each step
//! through file_io.

use crate::files::delete_plan::{
    self, AfterTheDelete, KeepLog, LookAfter, NotDeleted, RanTo, Removed, TrashedSidecar,
    WentToTheTrash, after_the_delete, kept_after_a_failed_give_back, kept_after_a_failed_put_aside,
};
use crate::files::file_io::{
    Checked, PendingSync, PickedFingerprints, RemoveAnswered, StepOutcome, Transfer,
    is_surely_gone, rename_never_over,
};
use crate::files::file_ops::{PickedAs, Removal, broke_here};
use crate::files::jobs::{Job, StopReader};
use crate::files::transfer_plan::{Leaving, StepFailed};
use crate::files::trash::{Restored, TrashMove, restore, trash_dirs};
use crate::support::format::{ShownText, escaped_name};
use crate::support::threads::catch_panic;
use crate::viewer::view::Failure;
use crate::{files::journal, metadata::xmp, tf};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// What a delete did to its files. Every file it was given is either in `gone` or in
/// `not_deleted`.
#[derive(Default)]
pub(super) struct Deleted {
    /// The files that surely went.
    pub(super) gone: Vec<PathBuf>,
    /// The sidecars of those, each by its step's answer.
    pub(super) sides: Vec<TrashedSidecar>,
    /// The files that did not surely go, each with what the delete knows of it.
    pub(super) not_deleted: Vec<(PathBuf, NotDeleted)>,
    pub(super) ran_to: RanTo,
}

/// Returns the files of `paths`, which the trash refused, that are on a network or cloud mount,
/// with the mount's type as it is shown to the user (`shown_type`). Returns `None` when there are
/// none, such as when the trash failed in a local folder that cannot be written. No file is
/// looked at, as the delete has judged each (`NotDeleted`). `file_system_type` gives a folder's
/// file system, and it is asked once for each folder.
pub(super) fn left_by_trash(
    paths: &[PathBuf],
    file_system_type: impl Fn(&Path) -> Option<String>,
) -> Option<(ShownText, Vec<PathBuf>)> {
    use crate::files::file_io::is_remote;
    let mut kinds: HashMap<PathBuf, Option<String>> = HashMap::new();
    let mut remote = |p: &Path| {
        let dir = p.parent()?.to_path_buf();
        (kinds.entry(dir))
            .or_insert_with_key(|dir| file_system_type(dir).filter(|k| is_remote(k)))
            .clone()
    };
    let left: Vec<PathBuf> = (paths.iter())
        .filter(|p| remote(p).is_some())
        .cloned()
        .collect();
    let kind = remote(left.first()?)?;
    Some((crate::files::file_io::shown_type(&kind), left))
}

/// Returns the files of `refused` that the trash left on a network or cloud mount, with the
/// mount's type (`left_by_trash`), each as it was `picked`, so that the question to delete it for
/// good acts on that file only, and on none whose kept copy changed since the search. Returns
/// `None` when there are none.
pub(super) fn left_by_trash_as_picked(
    refused: &[PathBuf],
    picked: &PickedFingerprints,
) -> Option<(ShownText, Vec<PickedAs>)> {
    let (kind, left) = left_by_trash(refused, crate::files::file_io::type_of_the_steps_mount)?;
    let as_picked = |path: PathBuf| {
        Some(PickedAs {
            fingerprint: picked.picked_as(&path)?,
            kept_beside: picked.kept_beside(&path),
            path,
        })
    };
    Some((kind, left.into_iter().filter_map(as_picked).collect()))
}

/// Deletes `paths` for `delete_now`'s thread, to the trash or for good as `how` says, in chunks
/// until `job` is stopped. Each sidecar that a delete for good puts aside is written down in the
/// delete's log, when there is one, on disk before it is hidden, so that the next start puts it
/// right when Glimt is killed or the power is cut. After a sudden end the marks of the files that
/// went may stay at their names, and a Move to Trash keeps no log (docs/adr/0011). Each failure is
/// added to `errors`. A file that is no longer the one `picked` is left alone. Returns what
/// became of each file.
pub(super) fn delete_in_chunks(
    paths: &[PathBuf],
    picked: &PickedFingerprints,
    (removal, mut delete_log): (Removal, Option<&mut journal::DeleteLog>),
    (job, stop): (&Job, StopReader),
    errors: &mut Vec<ShownText>,
) -> Deleted {
    let (mut deleted, mut reached) = (Deleted::default(), 0);
    // Which RAW files of a name stem leave is decided for the whole job, as a Move does, with
    // each folder read once before the first file goes, whatever the chunks.
    let mut leaving = Leaving::new(paths, Transfer::Move);
    let mut names = xmp::AdobeNames::leaving(paths);
    // Each gio call (and each taking of the locks) handles many files, so thousands of files do
    // not become thousands of processes. The chunks are small enough that Stop and the count in
    // the status bar keep up, and each holds only a few of the sidecar locks, which a gio call
    // that hangs on a share would hold for good.
    let chunks = xmp::chunks_by_sidecar_lock(paths, 100);
    for chunk in &chunks {
        let chunk = &chunk[..];
        if stop.is_stopped() {
            break;
        }
        // A file that breaks the work costs its chunk, not the report of the chunks before it,
        // which the Undo and the marks need. What of the chunk went is still reported.
        let log = delete_log.as_deref_mut();
        let mut found = Vec::new();
        let job_so_far = (&mut leaving, &mut names, &mut found);
        let finished =
            catch_panic(|| delete_chunk(chunk, picked, (removal, log), job_so_far, errors));
        let of_chunk = finished.unwrap_or_else(|| {
            errors.push(tf!(
                "{name}: {e}",
                name = escaped_name(&chunk[0]),
                e = broke_here()
            ));
            // shortcut: a panic leaves no answer of the trash, so a look at each photo's old
            // name tells which went, which a share's cache may answer wrongly (class 2); only
            // the sidecars, found before the trash's call, are counted without a look, as ones
            // that may have gone. A step's answer kept outside the panic would end the look.
            let (gone, left): (Vec<PathBuf>, Vec<PathBuf>) =
                (chunk.iter().cloned()).partition(|p| is_surely_gone(p));
            let no_answer = Some(StepFailed::MayHaveBeenDone);
            let sides: Vec<TrashedSidecar> = (found.into_iter())
                .filter(|(photo, _)| gone.contains(photo))
                .map(|(photo, sidecar)| TrashedSidecar::new(photo, sidecar, no_answer))
                .collect();
            Deleted {
                gone,
                sides,
                not_deleted: (left.into_iter())
                    .map(|p| (p, NotDeleted::MayBeThere))
                    .collect(),
                ran_to: RanTo::TheEnd,
            }
        });
        for (p, _) in &of_chunk.not_deleted {
            leaving.stays(p);
        }
        deleted.gone.extend(of_chunk.gone);
        deleted.sides.extend(of_chunk.sides);
        deleted.not_deleted.extend(of_chunk.not_deleted);
        reached += 1;
        job.count_done(chunk.len());
    }
    drop(stop);
    if reached < chunks.len() {
        deleted.ran_to = RanTo::AStop;
    }
    let after_a_stop = chunks.into_iter().skip(reached).flatten();
    (deleted.not_deleted).extend(after_a_stop.map(|p| (p, NotDeleted::StillThere)));
    deleted
}

/// Deletes the files of `chunk` that are still the ones `picked`, to the trash or for good as
/// `removal` says, and then their sidecars, for `delete_now`'s thread. A delete for good notes the
/// sidecars it puts aside in the delete's `log`, when there is one, and a Move to Trash keeps
/// none. Each failure is added to
/// `errors`. Returns what became of each file. The RAW files of a stem leaving with the job
/// are counted in `leaving`, from the folders in `names`, and each sidecar is written in `found`
/// with its photo before the trash's call, for a panic after it.
fn delete_chunk(
    chunk: &[PathBuf],
    picked: &PickedFingerprints,
    (removal, log): (Removal, Option<&mut journal::DeleteLog>),
    (leaving, names, found): (
        &mut Leaving,
        &mut xmp::AdobeNames,
        &mut Vec<(PathBuf, PathBuf)>,
    ),
    errors: &mut Vec<ShownText>,
) -> Deleted {
    #[cfg(test)]
    chunk
        .iter()
        .for_each(|p| crate::support::threads::panic_in_a_test_at(p));
    // A chunk's sidecars are held until they are gone too. Otherwise a keyword written
    // meanwhile would make a sidecar under the name of a photo that is no longer there. They are
    // held only for the chunk, so a sidecar write in another window waits for one chunk rather
    // than the whole job.
    let _locks = xmp::lock_sidecars(chunk);
    if removal == Removal::ForGood {
        return delete_for_good(chunk, picked, (log, leaving, names), errors);
    }
    let since = std::time::SystemTime::now();
    let (checked, mut not_deleted) = still_picked(chunk, picked, leaving, errors);
    // Their sidecars go the same way, so that a new file with the same name does not get their
    // keywords. Each file's sidecars are named before it goes and go just before it, in the same
    // call, so that Glimt killed halfway never leaves a sidecar at the name of a photo that is
    // gone. Adobe's sidecar of two RAW files of one name stem goes with the last of them, as in
    // `put_files`, so that one of them that stays can take it back below.
    let mut named = HashSet::new();
    let found_of_file: Vec<(PathBuf, Vec<xmp::FoundSidecar>)> = (checked.iter())
        .map(|checked| {
            let p = checked.path();
            let sides = xmp::sidecars_moving_with(p, p, leaving.reached(p), names);
            let sides = sides.into_iter().map(|(side, _)| side);
            let sides = sides
                .filter(|s| named.insert(s.path().to_path_buf()))
                .collect();
            (p.to_path_buf(), sides)
        })
        .collect();
    found.extend(
        (found_of_file.iter()).flat_map(|(p, sides)| {
            (sides.iter()).map(|side| (p.clone(), side.path().to_path_buf()))
        }),
    );
    // Each file goes as the proof of its look above, in the order looked at, after the
    // sidecars found for it now.
    let mut proofs = checked.into_iter();
    let in_order: Vec<Checked> = (found_of_file.iter())
        .flat_map(|(_, sides)| {
            let found = sides.iter().map(Checked::sidecar_found);
            found.chain(proofs.next())
        })
        .collect();
    let failed = match in_order.is_empty() {
        true => Vec::new(),
        false => crate::files::trash::trash(&in_order),
    };
    let sidecars_of_file: Vec<(PathBuf, Vec<PathBuf>)> = (found_of_file.into_iter())
        .map(|(p, sides)| {
            (
                p,
                sides
                    .into_iter()
                    .map(xmp::FoundSidecar::into_path)
                    .collect(),
            )
        })
        .collect();
    // The trash tells each photo that did not surely go, and whether it may have gone all the
    // same. Before, a look at each photo's name judged it, which a share's cache may answer
    // wrongly (#308).
    let answers: HashMap<PathBuf, StepFailed> = (failed.iter())
        .map(|(p, step)| (p.clone(), step.failure().1))
        .collect();
    let by_step: HashMap<&PathBuf, NotDeleted> = (failed.iter())
        .map(|(p, step)| (p, NotDeleted::by_its_step(step.failure())))
        .collect();
    let judged = delete_plan::after_the_trash(sidecars_of_file, &answers);
    let (judged_went, sidecars_back, stayed) = judged.into_parts();
    // A sidecar that stays is told, as the photo's own errors are, because the next file of that
    // name would show its keywords.
    let mut back = HashMap::new();
    if let Some(e) = crate::files::trash::told_failure(&failed) {
        take_back_sidecars(sidecars_back, since, errors);
        back = take_back_from_the_trash(&judged_went, since, errors);
        errors.push(e);
    }
    let went_for_good = judged_went
        .into_iter()
        .filter(|w| !back.contains_key(w.photo()));
    let (mut gone, mut sides) = (Vec::new(), Vec::new());
    for (photo, sidecars) in went_for_good.map(WentToTheTrash::into_parts) {
        sides.extend(sidecars);
        gone.push(photo);
    }
    not_deleted.extend(back);
    // Every photo that stayed is among the trash's answers, as only those made it stay.
    not_deleted.extend((stayed.into_iter()).filter_map(|p| {
        let how = *by_step.get(&p)?;
        Some((p, how))
    }));
    for (p, _) in &not_deleted {
        leaving.stays(p);
    }
    Deleted {
        gone,
        sides,
        not_deleted,
        ran_to: RanTo::TheEnd,
    }
}

/// Looks at each file of `chunk` right before a move to the trash. Only the files that are still
/// the ones `picked` go, as another program or window may have given a name to another photo
/// while the question was open. Returns the proofs of those, and the others, each told in
/// `errors`.
fn still_picked<'a>(
    chunk: &'a [PathBuf],
    picked: &PickedFingerprints,
    leaving: &mut Leaving,
    errors: &mut Vec<ShownText>,
) -> (Vec<Checked<'a>>, Vec<(PathBuf, NotDeleted)>) {
    let (mut checked, mut not_deleted) = (Vec::with_capacity(chunk.len()), Vec::new());
    for p in chunk {
        match picked.still_the_one_picked(p) {
            Ok(proof) => checked.push(proof),
            Err(e) => {
                leaving.reached(p);
                leaving.stays(p);
                not_deleted.push((p.clone(), NotDeleted::by_the_look_before(&e)));
                errors.push(tf!("{name}: {e}", name = escaped_name(p), e));
            }
        }
    }
    (checked, not_deleted)
}

/// Deletes the files of `chunk` as `delete_chunk` does, with the RAW files leaving with the
/// delete counted over the chunk alone, for a test of one chunk.
#[cfg(test)]
pub(super) fn delete_chunk_alone(
    chunk: &[PathBuf],
    picked: &PickedFingerprints,
    how: (Removal, Option<&mut journal::DeleteLog>),
    errors: &mut Vec<ShownText>,
) -> (
    Vec<PathBuf>,
    Vec<TrashedSidecar>,
    Vec<(PathBuf, NotDeleted)>,
) {
    let mut leaving = Leaving::new(chunk, Transfer::Move);
    let mut names = xmp::AdobeNames::leaving(chunk);
    let job_so_far = (&mut leaving, &mut names, &mut Vec::new());
    let deleted = delete_chunk(chunk, picked, how, job_so_far, errors);
    (deleted.gone, deleted.sides, deleted.not_deleted)
}

/// Writes down in the delete's `log`, when there is one, that the file `path` is gone.
fn note_gone(log: Option<&mut journal::DeleteLog>, path: &Path) {
    if let Some(log) = log {
        log.note_done(&[path.to_path_buf()]);
    }
}

/// Takes `sidecars`, which went to the trash of photos that surely stayed
/// (`delete_plan::after_the_trash`), back out of it, so that each photo keeps its keywords. A
/// photo that may have gone does not take them back, as it would leave its sidecar at its name
/// for the next file of that name. The move to the trash began at `since`. A sidecar that cannot
/// come back is told in `errors`.
fn take_back_sidecars(
    sidecars: Vec<(PathBuf, PathBuf)>,
    since: std::time::SystemTime,
    errors: &mut Vec<ShownText>,
) {
    if sidecars.is_empty() {
        return;
    }
    let trash_move = TrashMove {
        out_without_answer: Default::default(),
        files: Vec::new(),
        sidecars,
        sidecars_left: Vec::new(),
        since,
        marks: Default::default(),
        collection: None,
    };
    let restored = restore(&trash_move, trash_dirs);
    let Restored {
        back,
        may_be_back,
        error,
    } = restored;
    // Both list files and folders, never a sidecar put back alone: a sidecar whose rename failed
    // is told in `error`, also one that may have been done.
    let _ = (back, may_be_back);
    errors.extend(error);
}

/// Deletes each of `chunk` that is still the one `picked` for good, with its sidecars, as
/// `delete_chunk` does with its sidecars held. A file that another program or window has given
/// its name to since the question is left alone. Each sidecar is first put aside under a
/// hidden name, noted first in the delete's `log` when there is one, so that the next start puts
/// it right when Glimt is killed before it is deleted or back. The photo is deleted only when
/// all of them could be put aside. A photo whose sidecar
/// cannot be put aside stays, with its sidecars back, and so does one whose delete did not go
/// through or could not be looked at after it. A rename to or from a hidden name that fails
/// may have been done all the same, on a share that lost its answer. Its error then names the
/// hidden name, and the log stays, so that the next start gives the sidecar back to a photo
/// still there. A sidecar put aside that then cannot be deleted
/// stays under its hidden name, which no later file takes. Each is told in `errors`. Deleted
/// first, the photo left a sidecar that could not go at the old name, where the next file of
/// that name would show its keywords. Adobe's sidecar of two RAW files of one name stem goes
/// only with the last of them that goes, so it never stays behind without one. Returns what
/// became of each file.
fn delete_for_good(
    chunk: &[PathBuf],
    picked: &PickedFingerprints,
    (mut log, leaving, names): (
        Option<&mut journal::DeleteLog>,
        &mut Leaving,
        &mut xmp::AdobeNames,
    ),
    errors: &mut Vec<ShownText>,
) -> Deleted {
    let mut deleted = Deleted::default();
    let mut failed =
        |at: &Path, e: std::io::Error| errors.push(tf!("{name}: {e}", name = escaped_name(at), e));
    for p in chunk {
        let ours = leaving.reached(p);
        let checked = match picked.still_the_one_picked(p) {
            Ok(checked) => checked,
            Err(e) => {
                leaving.stays(p);
                (deleted.not_deleted).push((p.clone(), NotDeleted::by_the_look_before(&e)));
                failed(p, e);
                continue;
            }
        };
        let (mut aside, mut all_aside, mut pending) = (Vec::new(), Ok(()), PendingSync::new());
        let to_put_aside = noted_aside(p, ours, names, log.as_deref_mut());
        for (side, hidden) in to_put_aside {
            #[cfg(test)]
            note_synced_at_put_aside(side.path());
            let put_aside =
                crate::files::file_io::put_aside(Checked::sidecar_found(&side), &hidden);
            let side = side.into_path();
            // A share may have hidden it and lost its answer. Nothing guesses, so the user is
            // told both names, and the log stays for the next start to give it back.
            let (step, e) = match put_aside.outcome() {
                StepOutcome::Done((renamed, made)) => {
                    pending.add(renamed);
                    aside.push((side, made));
                    continue;
                }
                StepOutcome::NotDone(e) => (StepFailed::SurelyNot, e.into()),
                StepOutcome::MaybeDone(e) => {
                    let e = journal::may_be_hidden(e, p, &hidden);
                    (StepFailed::MayHaveBeenDone, e)
                }
            };
            keep_the_log(log.as_deref_mut(), kept_after_a_failed_put_aside(step), p);
            all_aside = Err((side, e));
            break;
        }
        // The sidecars are aside on disk before the photo goes, so that a power cut never
        // leaves a sidecar at the name of a photo that is gone.
        if !aside.is_empty()
            && all_aside.is_ok()
            && let Err(e) = pending.into_syncs().sync_folder_of(p)
        {
            all_aside = Err((p.clone(), e));
        }
        // A test's kill comes here, between the sidecars put aside and the photo deleted.
        #[cfg(test)]
        (aside.iter()).for_each(|(side, _)| crate::support::threads::panic_in_a_test_at(side));
        let (removed, if_not_gone) = match all_aside {
            Err((at, e)) => {
                failed(&at, e);
                (Removed::No, NotDeleted::StillThere)
            }
            Ok(()) => remove_photo(checked, p, &mut failed),
        };
        let look = match removed {
            Removed::No => LookAfter::NotSurelyGone,
            Removed::Answered | Removed::AfterAnError if is_deleted(p) => LookAfter::Gone,
            Removed::Answered | Removed::AfterAnError => LookAfter::NotSurelyGone,
        };
        match after_the_delete(removed, look) {
            AfterTheDelete::GiveBack(keep) => {
                keep_the_log(log.as_deref_mut(), keep, p);
                give_back_put_aside(aside, (p, removed), log.as_deref_mut(), &mut failed);
                leaving.stays(p);
                deleted.not_deleted.push((p.clone(), if_not_gone));
                continue;
            }
            AfterTheDelete::KeepAside => {
                deleted.gone.push(p.clone());
                keep_aside_of_a_photo_gone_without_answer(
                    log.as_deref_mut(),
                    p,
                    aside,
                    &mut failed,
                );
                continue;
            }
            AfterTheDelete::RemoveHidden => deleted.gone.push(p.clone()),
        }
        // Written down before its hidden sidecars go: a step without it keeps them for a start.
        note_gone(log.as_deref_mut(), p);
        (deleted.sides).extend(remove_hidden_sidecars(p, aside, &mut failed));
    }
    deleted
}

/// Deletes the photo `p`, `checked` right before, without the trash, the one place. A delete that
/// a share did and lost the answer of is done, its sidecars kept. Returns what the delete
/// answered, and what is known of the photo when it is not found gone after it. A failure is
/// told through `failed`.
fn remove_photo(
    checked: Checked<'_>,
    p: &Path,
    failed: &mut impl FnMut(&Path, std::io::Error),
) -> (Removed, NotDeleted) {
    let (e, how) = match crate::files::file_io::remove_checked(checked).outcome() {
        StepOutcome::Done(RemoveAnswered::Done) => {
            return (Removed::Answered, NotDeleted::MayBeThere);
        }
        StepOutcome::Done(RemoveAnswered::AfterAnError) => {
            return (Removed::AfterAnError, NotDeleted::MayBeThere);
        }
        // A delete that may have been done keeps the photo's sidecars, given back, and its
        // marks after a sudden end are best effort (docs/adr/0011).
        StepOutcome::NotDone(e) => (e, StepFailed::SurelyNot),
        StepOutcome::MaybeDone(e) => (e, StepFailed::MayHaveBeenDone),
    };
    let not_deleted = NotDeleted::by_its_step((&e, how));
    failed(p, e.into());
    (Removed::No, not_deleted)
}

/// Deletes the sidecars `aside` of the photo `p`, which a delete for good deleted, from the
/// hidden names they were put aside at. Returns those deleted. One that cannot be deleted stays
/// under its hidden name, which no later file takes, and is told through `failed`.
fn remove_hidden_sidecars(
    p: &Path,
    aside: Vec<(PathBuf, crate::files::file_io::PutAside)>,
    failed: &mut impl FnMut(&Path, std::io::Error),
) -> Vec<TrashedSidecar> {
    let mut sides = Vec::new();
    for (side, made) in aside {
        // The sidecar of a file deleted for good, under the hidden name it was put aside at.
        // A removal that a share did and lost the answer of is done. Before, the user was
        // told that the sidecar could not be deleted when it was gone.
        match crate::files::file_io::remove_checked(Checked::put_aside(&made)).outcome() {
            StepOutcome::Done(_) => sides.push(TrashedSidecar::new(p.to_path_buf(), side, None)),
            StepOutcome::NotDone(e) | StepOutcome::MaybeDone(e) => failed(&side, e.into()),
        }
    }
    sides
}

/// Gives each sidecar of `aside`, which a delete for good put aside for the photo `p` that stays,
/// its own name back, last first, as a batch of its own. The batch's folder is synced before the
/// job ends and its log goes, as the log may be on another disk, whose removal could reach it
/// before them. A sidecar that cannot come back keeps the log for the next start, which gives
/// it back to a photo still there, and is told through `failed`. `removed` says what the photo's
/// delete answered, so that a photo deleted all the same is not kept.
fn give_back_put_aside(
    aside: Vec<(PathBuf, crate::files::file_io::PutAside)>,
    (p, removed): (&Path, Removed),
    mut log: Option<&mut journal::DeleteLog>,
    failed: &mut impl FnMut(&Path, std::io::Error),
) {
    let has_any_aside = !aside.is_empty();
    let mut pending = PendingSync::new();
    for (side, made) in aside.into_iter().rev() {
        // The sidecar this delete put aside under a hidden name, given back.
        let e = match rename_never_over(Checked::put_aside(&made), &side).outcome() {
            StepOutcome::Done(renamed) => {
                pending.add(renamed);
                continue;
            }
            StepOutcome::NotDone(e) | StepOutcome::MaybeDone(e) => e,
        };
        // A photo deleted all the same is not written down as kept, so that the next start,
        // which finds it gone without its `done`, gives the sidecar back beside its name, as a
        // kept photo moved away keeps it hidden.
        let keep = kept_after_a_failed_give_back(removed);
        keep_the_log(log.as_deref_mut(), keep, p);
        failed(&side, journal::may_be_hidden(e, p, made.hidden()));
    }
    if has_any_aside && let Err(e) = pending.into_syncs().sync_folder_of(p) {
        failed(p, e);
    }
}

/// Keeps the delete's `log`, when there is one, for a later start as `keep` says, for the photo
/// `p`.
fn keep_the_log(log: Option<&mut journal::DeleteLog>, keep: KeepLog, p: &Path) {
    match (log, keep) {
        (Some(log), KeepLog::ForThePhoto) => log.keep_for_a_later_start(p),
        (Some(log), KeepLog::WithoutThePhoto) => log.keep_log_for_a_later_start(),
        (_, KeepLog::No) | (None, _) => {}
    }
}

/// Returns whether the photo `p`, whose delete answered done or was judged done after all
/// (`done_after_all`), is surely gone. A look that failed (a share that dropped for a moment)
/// counts the photo as there. It is a look of its own, as no failed step is judged by one name.
fn is_deleted(p: &Path) -> bool {
    is_surely_gone(p)
}

/// Returns the sidecars of the photo `p` that a delete for good puts aside, each with its hidden
/// name, as pairs `(sidecar, hidden)`, and notes them in `log`. They are noted on disk before
/// the first rename, which the folder sync after the renames makes lasting.
fn noted_aside(
    p: &Path,
    leaving: &HashSet<&PathBuf>,
    names: &mut xmp::AdobeNames,
    log: Option<&mut journal::DeleteLog>,
) -> Vec<(xmp::FoundSidecar, PathBuf)> {
    let to_put_aside: Vec<(xmp::FoundSidecar, PathBuf)> =
        (xmp::sidecars_moving_with(p, p, leaving, names).into_iter())
            .map(|(side, _)| {
                let hidden = crate::files::file_io::tmp_path(side.path());
                (side, hidden)
            })
            .collect();
    if let Some(log) = log {
        let noted: Vec<(PathBuf, PathBuf)> = (to_put_aside.iter())
            .map(|(side, hidden)| (side.path().to_path_buf(), hidden.clone()))
            .collect();
        log.note_aside(p, &noted);
    }
    to_put_aside
}

/// Notes, in a test, what was synced when the sidecar `side` is put aside.
#[cfg(test)]
fn note_synced_at_put_aside(side: &Path) {
    journal::SYNCED_AT_PUT_ASIDE.with_borrow_mut(|at| {
        let mut synced = journal::LOG_FILES_SYNCED.with_borrow(Clone::clone);
        synced.extend(crate::files::file_io::FOLDERS_SYNCED.with_borrow(Clone::clone));
        at.push((side.to_path_buf(), synced));
    });
}

/// Keeps the sidecars `aside`, as (sidecar, hidden), of the photo `p`, which a delete for good
/// found gone only after an error, under their hidden names, and notes the photo kept in the
/// log. Another program may have moved the photo away at that moment, and nothing on disk tells
/// that from Glimt's own delete, so the sidecars do not go (#176). Each hidden name is told
/// through `failed`.
fn keep_aside_of_a_photo_gone_without_answer(
    log: Option<&mut journal::DeleteLog>,
    p: &Path,
    aside: Vec<(PathBuf, crate::files::file_io::PutAside)>,
    failed: &mut impl FnMut(&Path, std::io::Error),
) {
    if let Some(log) = log {
        log.note_kept(p);
    }
    for (side, made) in aside {
        failed(
            &side,
            journal::may_be_hidden(
                std::io::Error::from(std::io::ErrorKind::NotFound),
                p,
                made.hidden(),
            ),
        );
    }
}

/// Moves the folder `dir`, picked as `picked`, to the trash. It keeps no log: a kill before the
/// window has forgotten the marks of its files leaves them where they were (docs/adr/0011).
/// Returns what became of the folder (`delete_plan::folder_trashed`), and the failure to tell.
pub(super) fn trash_folder(
    dir: &Path,
    picked: &PickedFingerprints,
) -> (delete_plan::FolderTrashed, Option<Failure>) {
    // Another folder put at its path while the question was open stays.
    let (failed, error) = match picked.still_the_one_picked(dir) {
        Ok(checked) => {
            let failed = crate::files::trash::trash(&[checked]);
            let error = crate::files::trash::told_failure(&failed).map(Failure::from);
            (Some(failed), error)
        }
        Err(e) => (
            None,
            Some(tf!("{name}: {e}", name = escaped_name(dir), e).into()),
        ),
    };
    let answers: Vec<StepFailed> = (failed.iter().flatten())
        .map(|(_, step)| step.failure().1)
        .collect();
    (
        delete_plan::folder_trashed(failed.is_some(), &answers),
        error,
    )
}

/// Takes each photo of `went` whose sidecars did not all go to the trash back out of it, with
/// those of its sidecars that went, so that the photo and its keywords stay together.
/// Otherwise the sidecar would wait at the old name for the next file of that name. The move to
/// the trash began at `since`. A sidecar whose move may have been done is looked for in the trash
/// and not counted in the way at its name, as for an Undo (`sidecars_for_the_undo`), so that it
/// comes back to its photo wherever it is. Returns the files taken back, each told in `errors`,
/// as still there, and the files whose rename out of the trash failed and may have been done
/// (`trash::Restored::may_be_back`), which may be at either name, so they stay too. A file that
/// cannot come back stays in the trash, and its Undo puts it back beside the sidecar left.
fn take_back_from_the_trash(
    went: &[WentToTheTrash],
    since: std::time::SystemTime,
    errors: &mut Vec<ShownText>,
) -> HashMap<PathBuf, NotDeleted> {
    let mut trash_move = TrashMove {
        out_without_answer: Default::default(),
        files: Vec::new(),
        sidecars: Vec::new(),
        sidecars_left: Vec::new(),
        since,
        marks: Default::default(),
        collection: None,
    };
    let mut first_left = Vec::new();
    for photo in went {
        // A photo with no sidecar that may still be at its name went whole.
        let (in_the_trash, left) = delete_plan::sidecars_for_the_undo(photo.sidecars());
        let Some(side) = left.first() else {
            continue;
        };
        first_left.push((photo.photo().to_path_buf(), side.clone()));
        trash_move.files.push(photo.photo().to_path_buf());
        trash_move.sidecars.extend(in_the_trash);
        trash_move.sidecars_left.extend(left);
    }
    if trash_move.files.is_empty() {
        return HashMap::new();
    }
    let restored = restore(&trash_move, trash_dirs);
    let Restored {
        back,
        may_be_back,
        error,
    } = restored;
    let back: HashSet<PathBuf> = back.into_iter().collect();
    for (file, side) in first_left.iter().filter(|(file, _)| back.contains(file)) {
        errors.push(tf!(
            "{side} could not go to the trash, so {file} stays where it was, with its sidecar",
            side = escaped_name(side),
            file = escaped_name(file)
        ));
    }
    errors.extend(error);
    // A file surely back is so, also when a step of its sidecar may have been done.
    let mut not_deleted: HashMap<PathBuf, NotDeleted> = (may_be_back.into_iter())
        .map(|(photo, _)| (photo, NotDeleted::MayBeThere))
        .collect();
    not_deleted.extend(back.into_iter().map(|p| (p, NotDeleted::StillThere)));
    not_deleted
}
