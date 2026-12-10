//! The carrying-out of Rename Many and of its Undo: the steps of the renames with their
//! sidecars, each photo under its sidecar locks, the plan on disk while they run, and the steps
//! done put back after a failure or a Stop, each step through file_io and the plan (`journal`).

use crate::files::file_io::{
    Checked, FileFingerprint, ListedFile, PickedFingerprints, Spelt, StandsAlone, fingerprint,
};
use crate::files::file_ops::{
    Job, Moved, NamesAfterAFailure, RenameFailed, RenameOutcome, ReportedUndo, Undo, UndoOnTheWay,
    UndoTaken, name_in_the_way_told, with_fingerprint,
};
use crate::files::journal::StepProof;
use crate::files::rename_plan::{
    AfterAFailure, PhotoToRename, PhotosOfSteps, RenamePlan, StepEnded, StepNeeds, after_a_failure,
};
use crate::files::transfer_plan::StepFailed;
use crate::support::format::{ShownText, escaped_file_name, escaped_name};
use crate::support::lang::tr;
use crate::{files::journal, metadata::xmp, tf};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Renames `from` to `to` as `rename_files_planned_in` does, for a rename's thread. Each file at
/// `from` that is no longer the one `picked` is left out, so a file that another program put at
/// the name since keeps it. Returns how it went, with the places left out and the Undo it
/// leaves: of a rename that went through, or of an Undo (`undoing`) that failed, what it still
/// has to put back. `undoing` is the token of Ctrl+Z's take when this rename is an Undo. A new
/// Undo carries `undo_on_the_way` and a remainder carries `undoing`, and a token goes here when
/// no Undo is left. The plan is kept in the folder `plans` (`rename_files_planned_in`).
pub(super) fn rename_undoable(
    plans: Option<PathBuf>,
    (listed, to): (Vec<ListedFile>, Vec<PathBuf>),
    (picked, undoing, undo_on_the_way): (&PickedFingerprints, Option<UndoTaken>, UndoOnTheWay),
    job: &Job,
    marks: &journal::MarksWhenBegun,
) -> RenameOutcome {
    let from: Vec<PathBuf> = listed.iter().map(|f| f.path().to_path_buf()).collect();
    // This first look leaves out the files changed already. Each file is looked at again under
    // its sidecar's lock, right before it is renamed (`rename_files_planned_in`), because another
    // window's Rename Many may swap its name meanwhile.
    let left_alone: Vec<usize> = (0..from.len())
        .filter(|&k| picked.still_the_one_picked(&from[k]).is_err())
        .collect();
    let pairs: Vec<(PathBuf, PathBuf)> = (from.into_iter().zip(to).enumerate())
        .filter(|(k, _)| left_alone.binary_search(k).is_err())
        .map(|(_, pair)| pair)
        .collect();
    let (kept_from, kept_to) = pairs.iter().cloned().unzip();
    let renamed = match pairs.is_empty() {
        true => Ok(None),
        false => rename_files_planned_in(plans, (kept_from, kept_to), job, picked, marks),
    };
    let (result, plan) = match renamed {
        Ok(plan) => (Ok(()), plan),
        Err(mut e) => {
            let plan = e.put_back.take().map(|plan| *plan);
            (Err(e), plan)
        }
    };
    // An Undo that failed put the names back, so what it still has to do is the rename it was
    // asked to undo, from the old name to the name the file has now. A file left under a
    // hidden name has nothing at its name, so it drops out here and the journal repairs it.
    let undo = match (undoing, result.is_ok()) {
        (None, true) => {
            let undo: Vec<Moved> = pairs.iter().filter_map(with_fingerprint).collect();
            (!undo.is_empty()).then_some(ReportedUndo::New(Undo::Rename(undo), undo_on_the_way))
        }
        (Some(undo_taken), false) => {
            let undo: Vec<Moved> = (pairs.iter())
                .filter_map(|(now, before)| with_fingerprint(&(before.clone(), now.clone())))
                .collect();
            (!undo.is_empty()).then_some(ReportedUndo::Remainder(Undo::Rename(undo), undo_taken))
        }
        _ => None,
    };
    RenameOutcome {
        result,
        left_alone,
        undo,
        plan,
    }
}

/// Renames `from` to `to` with their sidecars, all or none. It is refused when a new name is
/// another file's. When names swap, it goes through temporary names. The plan is on disk in the
/// folder `plans` while it runs, and nothing is renamed when it cannot be written there. A
/// failure is undone. It never replaces a file, also not one that another program makes
/// meanwhile. Returns the plan of the renames done, to be removed once the window has followed
/// them, and `None` when it went already.
///
/// Each photo's steps and those of its sidecars come one after the other, and they are done
/// under the sidecar locks of the photo's old and new name, as a sidecar write holds them. So
/// another window never reads or writes a sidecar between its photo's rename and its own. Only
/// one photo's locks are held at a time, so a share that stops answering holds up only the
/// sidecar writes of those locks. Before, the locks of every photo were held for the whole job
/// (#153). Under its locks, before its first step, the photo is checked to be still the one
/// `picked` and to have no sidecar written since the plan was made, which would stay behind
/// under the old name. Either stops the renames, and the steps done go back.
pub(super) fn rename_files_planned_in(
    plans: Option<PathBuf>,
    (photos_from, photos_to): (Vec<PathBuf>, Vec<PathBuf>),
    job: &Job,
    picked: &PickedFingerprints,
    marks: &journal::MarksWhenBegun,
) -> Result<Option<journal::RenamesDone>, RenameFailed> {
    // The folders read for Adobe's sidecars here are not read again by an undo.
    let mut names = xmp::AdobeNames::default();
    let plan = plan_the_renames(&photos_from, &photos_to, &mut names)?;
    // The plan is on disk while the renames run, so a crash halfway is put right at the next
    // start. Without it, nothing is renamed (`start_journal`).
    let journal = match plans {
        Some(dir) => journal::start_journal_with_marks(&dir, &plan, marks),
        None => Err(std::io::ErrorKind::NotFound.into()),
    };
    let mut journal = journal.map_err(|e| {
        tf!(
            "Could not save the plan of the renames ({e}), so nothing was renamed",
            e
        )
    })?;
    let mut folders = xmp::FolderIds::new();
    let mut lock_photo =
        |p: usize| xmp::lock_sidecars_among([&photos_from[p], &photos_to[p]], &mut folders);
    let mut locks = Vec::new();
    for k in 0..plan.moves().len() {
        // On Stop, the names done so far go back, by the same steps a failure takes.
        let stopped = job.is_stopped();
        let p = plan.photos().photo_of_step(k);
        if plan.photos().is_first_step_of_photo(k) {
            // The locks of the photo before go first, as both may hold one lock.
            locks.clear();
            locks = lock_photo(p);
        }
        // The photo is looked at under its locks, right before its step, which is the first of
        // its steps. A swap's second half takes it from its hidden name, which is the plan's own.
        let proof = match plan.step_needs(k) {
            StepNeeds::PhotosLook => {
                still_as_planned(&photos_from[p], plan.photos().had_sidecar(p), picked)
                    .map(StepProof::Photo)
            }
            StepNeeds::Sidecar(found) => Ok(StepProof::Sidecar(found)),
            StepNeeds::HiddenName => Ok(StepProof::HiddenName),
        };
        let step = match (stopped, proof) {
            (true, _) => Err((StepEnded::Stopped, std::io::Error::other(tr("stopped")))),
            (false, Err(e)) => Err((StepEnded::Refused, e)),
            (false, Ok(proof)) => do_a_step(&mut journal, k, proof),
        };
        if let Err((ended, e)) = step {
            // Otherwise the renames are undone so that no file is left under a hidden
            // temporary name, by the same steps the next start would take.
            locks.clear();
            let stuck = match after_a_failure(k, ended) {
                AfterAFailure::KeepForTheNextStart => 1,
                AfterAFailure::PutBack(done) => {
                    let undo_steps = &mut |steps| journal.undo_steps(steps);
                    let photos = (plan.moves(), plan.photos());
                    undo_photo_by_photo(photos, done, &mut lock_photo, &mut names, undo_steps).1
                }
            };
            // Named by the file and its new name, not a temporary one.
            let (f, t) = plan.photos().names_of_step(k);
            let (f, t) = (escaped_file_name(f), escaped_file_name(t));
            // When not all were put back (a share that stopped answering, say), the plan stays,
            // and the next start offers to put the files right.
            if stuck > 0 {
                return Err(names_left_for_the_next_start(journal, (&f, &t), &e));
            }
            // The plan stays until the window has followed the marks put back.
            return Err(RenameFailed {
                text: tf!("Could not rename {f} to {t}: {e}; nothing renamed", f, t, e),
                names: NamesAfterAFailure::all_put_back(ended == StepEnded::Stopped),
                put_back: journal.into_put_back().map(Box::new),
            });
        }
        if plan.photos().lands_a_photo(k) {
            job.count_done(1);
        }
    }
    drop(locks);
    // The plan stays until the window has followed the new names with the marks and
    // collections, so that a kill before their writes leaves it for the next start.
    Ok(journal.into_renames_done())
}

/// Does step `k` of the plan `journal`, with `proof` that it may change its file, and counts it
/// there. Returns how it ended when it failed
/// or was not counted, with the error. A step whose answer was lost (a share's EIO or timeout)
/// may have been done, which the error says (`may_have_been_done`). When the middle of a swap
/// cannot be counted, because its names did not reach the disk, the step counts as done but not
/// counted, and it is undone with the rest.
fn do_a_step(
    journal: &mut journal::Journal,
    k: usize,
    proof: StepProof<'_>,
) -> Result<(), (StepEnded, std::io::Error)> {
    match journal.rename_step(k, proof) {
        Ok(renamed) => {
            renamed.stands_alone(StandsAlone::SyncedByItsCaller);
            (journal.count_rename_done()).map_err(|e| (StepEnded::NotCounted, e))
        }
        Err(e) => {
            let e = std::io::Error::from(e);
            let done = crate::files::file_io::may_have_been_done(&e, &journal.moves()[k].0);
            Err((StepEnded::Failed(StepFailed::judged(done)), e))
        }
    }
}

/// Plans the renames of the photos `from` to `to` with their sidecars
/// (`with_their_sidecars`), through hidden names when a new name is an old one
/// (`is_a_swap`). `names` keeps the folders read for Adobe's sidecars. Returns the failure when
/// a new name is another file's.
pub(super) fn plan_the_renames(
    from: &[PathBuf],
    to: &[PathBuf],
    names: &mut xmp::AdobeNames,
) -> Result<RenamePlan, RenameFailed> {
    // The temporary name is next to the file, because in a collection the files are in
    // different folders. It has this Glimt's name, because Flatpak windows can share a process
    // ID.
    let tag = crate::files::file_io::instance_tag();
    let hidden_name =
        |f: &Path, k: usize| f.with_file_name(format!("{}{tag}-{k}", journal::HIDDEN_NAME));
    RenamePlan::new(with_their_sidecars(from, to, names), is_a_swap, hidden_name)
}

/// Returns whether the renames of the files `from` to `to` swap names, which they then do
/// through temporary names, first all to those names and then from them. `staying` are the
/// sidecars that keep their names, which are still the renames' own. Returns the failure when a
/// new name is another file's.
/// A new name that folds together with one of the renames' own names (a.jpg to A.jpg, or
/// IMG_3 to img_1 beside IMG_1) is never looked at: on a file system that ignores case such a
/// look finds our own file, and on rclone with --vfs-case-insensitive it leaves the kernel a
/// name that still answers once the file was renamed away. Its folder's listing tells instead
/// whether another entry has that very spelling (`Spelt`), and such renames go through hidden
/// names.
fn is_a_swap(from: &[PathBuf], to: &[PathBuf], staying: &[PathBuf]) -> Result<bool, RenameFailed> {
    let sources: HashSet<&PathBuf> = from.iter().chain(staying).collect();
    let folded = crate::images::save::fold_key;
    let folded_ours: HashSet<_> = sources.iter().filter_map(|p| folded(p)).collect();
    let mut names = xmp::AdobeNames::arriving(to.iter().cloned());
    // Each folder is read once, and only for a name that folds together with one of ours.
    let mut folders: HashMap<PathBuf, Option<HashSet<OsString>>> = HashMap::new();
    let mut there = |p: &Path| match folded(p).is_some_and(|key| folded_ours.contains(&key)) {
        true => {
            let dir = p.parent().unwrap_or(Path::new("")).to_owned();
            let listed = (folders.entry(dir))
                .or_insert_with_key(|d| crate::files::file_io::names_in_folder(d));
            Spelt::among(listed.as_ref(), p) != Spelt::NotListed
        }
        false => !crate::files::file_io::is_surely_gone(p),
    };
    let in_the_way: Vec<PathBuf> = (to.iter())
        .filter_map(|t| name_in_the_way_told(t, &sources, &mut names, &mut there))
        .collect();
    let case_only = !in_the_way.is_empty();
    if case_only {
        ours_but_case(
            from,
            in_the_way.into_iter(),
            crate::files::file_io::names_in_folder,
        )?;
    }
    Ok(case_only || (to.iter()).any(|t| folded(t).is_some_and(|key| folded_ours.contains(&key))))
}

/// Returns the photos `from` to be renamed to `to`, each with the sidecars that move with it
/// (`xmp::sidecars_moving_with`), among them the Adobe sidecars that keep their names, as only
/// the case of the photo's extension changes (IMG_1.cr2). `names` keeps the folders read for
/// Adobe's sidecars.
fn with_their_sidecars(
    from: &[PathBuf],
    to: &[PathBuf],
    names: &mut xmp::AdobeNames,
) -> Vec<PhotoToRename> {
    (from.iter().zip(to))
        .map(|(f, t)| PhotoToRename {
            from: f.clone(),
            to: t.clone(),
            sidecars: xmp::sidecars_moving_with(f, t, &HashSet::new(), names),
        })
        .collect()
}

/// Checks the photo at `photo`, under its sidecar's lock right before Rename Many renames it,
/// to be still the one `picked`. When it had no sidecar of Glimt's as the renames were planned
/// (`had_sidecar`), it checks too that none was written since, as such a sidecar would stay
/// behind under the old name. Returns the proof that the step may rename it, or the error that
/// stops the renames.
fn still_as_planned<'a>(
    photo: &'a Path,
    had_sidecar: bool,
    picked: &PickedFingerprints,
) -> std::io::Result<Checked<'a>> {
    let checked = picked.still_the_one_picked(photo)?;
    match had_sidecar || xmp::sidecar_of(photo).is_none() {
        true => Ok(checked),
        false => Err(crate::files::file_io::changed_meanwhile()),
    }
}

/// Undoes the first `done` steps `moves` of a Rename Many, last first, with `undo_steps`, each
/// photo's steps under the sidecar locks that `lock_photo` takes for it, as they were done
/// (`PhotosOfSteps::photos_to_put_back`). Under the locks, each photo is checked again, as
/// `still_as_planned` checks it on the way there: a sidecar that another window wrote at its new
/// name after its locks were let go goes back with it. This is the one rule of the window's
/// undo after a failure (`Journal::undo_steps`) and of a start that puts the names back
/// (`journal::repair_cut_short`). `names` holds the folders read for Adobe's sidecars, so that
/// no folder is read again for each photo. Returns (renamed, left), the steps that could not be
/// undone counted as left.
pub(crate) fn undo_photo_by_photo(
    (moves, photos): (&[(PathBuf, PathBuf)], &PhotosOfSteps),
    done: usize,
    lock_photo: &mut dyn FnMut(usize) -> Vec<xmp::SidecarLock>,
    names: &mut xmp::AdobeNames,
    undo_steps: &mut dyn FnMut(std::ops::Range<usize>) -> (usize, usize),
) -> (usize, usize) {
    let (mut renamed, mut left) = (0, 0);
    for (p, steps) in photos.photos_to_put_back(done) {
        let _locks = lock_photo(p);
        let photo_steps: Vec<&(PathBuf, PathBuf)> = (steps.clone())
            .filter(|&k| photos.is_bare_photo_step(k))
            .map(|k| &moves[k])
            .collect();
        let sidecar_went_back = match (photo_steps.first(), photo_steps.last()) {
            (Some((before, _)), Some((_, now))) => {
                journal::unplanned_sidecar_follows(now, before, names).is_ok()
            }
            _ => true,
        };
        // A sidecar that is not surely back keeps its photo under the new name, and the plan
        // stays for the next start. Its repair moves the sidecar by the same rule, wherever this
        // left it, and tells a move that fails again.
        let (here, stuck) = match sidecar_went_back {
            true => undo_steps(steps),
            false => (0, steps.len()),
        };
        (renamed, left) = (renamed + here, left + stuck);
    }
    (renamed, left)
}

/// Keeps the `plan` of a Rename Many whose names were not all put back after the rename of `f`
/// to `t` failed with `e`, so that the next start offers the repair. Returns the failure to
/// tell.
fn names_left_for_the_next_start(
    plan: journal::Journal,
    (f, t): (&ShownText, &ShownText),
    e: &std::io::Error,
) -> RenameFailed {
    plan.keep_on_disk();
    RenameFailed {
        text: tf!(
            "Could not rename {f} to {t}: {e}; not all names could be put back, Glimt offers to put them right at the next start",
            f,
            t,
            e
        ),
        names: NamesAfterAFailure::NotAllPutBack,
        put_back: None,
    }
}

/// Checks that every name in the way of a rename is one of the files being renamed, under a
/// name that differs only in case. On a file system that ignores case (FAT and exFAT on a camera
/// card), IMG.JPG is also found as img.jpg. Such a name is freed by the step through hidden
/// names. A hard link under another name is the same file too, but a name of its own, which a
/// rename must not take away. On a disk that keeps case, img.jpg and IMG.JPG can be two links of
/// one file, so a name counts as ours only when `listed` (the names in its folder) does not hold
/// it as it is written. On a disk that the probe found to ignore case, the name is ours when
/// its file has our file's size and time, as rclone gives each spelling an inode of its own.
/// Returns the error to tell for the first other name. `from` holds the
/// sidecars being renamed too, so their names count as ours.
pub(super) fn ours_but_case(
    from: &[PathBuf],
    in_the_way: impl Iterator<Item = PathBuf>,
    listed: impl Fn(&Path) -> Option<HashSet<OsString>>,
) -> Result<(), ShownText> {
    let folded = crate::images::save::fold_key;
    // It is built once, so a rename of 20,000 files on a card does not compare every pair.
    let ours: HashMap<_, FileFingerprint> = from
        .iter()
        .filter_map(|f| Some((folded(f)?, fingerprint(f)?)))
        .collect();
    // The name in the way finds one of ours: the same file, or, on a file system that ignores
    // case, an entry of the same size and time, as rclone gives each spelling an inode of its
    // own. Only one entry can answer to a folded name there.
    let is_ours = |at: &Path| {
        let known = folded(at).and_then(|key| ours.get(&key).copied());
        let (Some(now), Some(known)) = (fingerprint(at), known) else {
            return false;
        };
        now == known
            || ((now.1, now.2) == (known.1, known.2) && crate::files::file_io::folds_case(at))
    };
    // Each folder is read once, and only on this rare path. One that cannot be read counts as
    // listing every name, so nothing is taken for ours that might not be.
    let mut folders: HashMap<PathBuf, Option<HashSet<OsString>>> = HashMap::new();
    for at in in_the_way {
        let dir = at.parent().unwrap_or(Path::new("")).to_owned();
        let names = folders.entry(dir).or_insert_with_key(|d| listed(d));
        let own_name = Spelt::among(names.as_ref(), &at) != Spelt::NotListed;
        if own_name || !is_ours(&at) {
            return Err(tf!(
                "{name} exists already; nothing renamed",
                name = escaped_name(at)
            ));
        }
    }
    Ok(())
}
