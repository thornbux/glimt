//! The carrying-out of Rename Many and of its Undo: the steps of the renames with their
//! sidecars, each photo under its sidecar locks, the plan on disk while they run, and the steps
//! done put back after a failure or a Stop, each step through file_io and the plan (`journal`).

use crate::files::file_io::{
    FileFingerprint, ListedFile, PickedFingerprints, StandsAlone, fingerprint,
};
use crate::files::file_ops::{
    Job, Moved, NamesAfterAFailure, RenameFailed, RenameOutcome, ReportedUndo, Undo, UndoOnTheWay,
    UndoTaken, name_in_the_way, with_fingerprint,
};
use crate::support::format::{ShownText, escaped_file_name, escaped_name};
use crate::support::lang::tr;
use crate::{files::journal, metadata::xmp, tf};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Renames `from` to `to` as `rename_files` does, for a rename's thread. Each file at `from` that
/// is no longer the one `picked` is left out, so a file that another program put at the name
/// since keeps it. Returns how it went, with the places left out and the Undo it leaves: of a
/// rename that went through, or of an Undo (`undoing`) that failed, what it still has to put
/// back. `undoing` is the token of Ctrl+Z's take when this rename is an Undo. A new Undo carries
/// `undo_on_the_way` and a remainder carries `undoing`, and a token goes here when no Undo is
/// left.
pub(super) fn rename_undoable(
    (listed, to): (Vec<ListedFile>, Vec<PathBuf>),
    (picked, undoing, undo_on_the_way): (&PickedFingerprints, Option<UndoTaken>, UndoOnTheWay),
    job: &Job,
    marks: &journal::MarksWhenBegun,
) -> RenameOutcome {
    let from: Vec<PathBuf> = listed.iter().map(|f| f.path().to_path_buf()).collect();
    // This first look leaves out the files changed already. Each file is looked at again under
    // its sidecar's lock, right before it is renamed (`rename_files`), because another window's
    // Rename Many may swap its name meanwhile.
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
        false => rename_files(kept_from, kept_to, job, picked, marks),
    };
    let (result, plan) = match renamed {
        Ok(plan) => (Ok(()), plan),
        Err(e) => (Err(e), None),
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
/// another file's. When names swap, it goes through temporary names. The plan is on disk while
/// it runs, and a failure is undone. It never replaces a file, also not one that another
/// program makes meanwhile. Each photo is checked to be still the one `picked` right before it
/// is renamed, under its sidecar's lock (`rename_files_planned_in`). Returns the plan of the
/// renames done, to be removed once the window has followed them, and `None` when it went
/// already.
pub(super) fn rename_files(
    from: Vec<PathBuf>,
    to: Vec<PathBuf>,
    job: &Job,
    picked: &PickedFingerprints,
    marks: &journal::MarksWhenBegun,
) -> Result<Option<journal::RenamesDone>, RenameFailed> {
    rename_files_planned_in(
        crate::files::job_log::jobs_dir().map(|jobs| jobs.to_path_buf()),
        (from, to),
        job,
        picked,
        marks,
    )
}

/// Renames `from` to `to` as `rename_files` does, with the plan in the folder `plans`. Nothing
/// is renamed when the plan cannot be written there.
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
    // Sidecars go with their files, through the same steps. The folders read for Adobe's
    // sidecars here are not read again by an undo.
    let mut names = xmp::AdobeNames::default();
    let (from, to, photo, staying) = with_their_sidecars(&photos_from, &photos_to, &mut names);
    let (moves, swap) = steps_of_the_renames(&from, &to, &staying)?;
    // The plan is on disk while the renames run, so a crash halfway is put right at the next
    // start. Without it, nothing is renamed (`start_journal`).
    let plan = match plans {
        Some(dir) => journal::start_journal_with_marks(&dir, moves, marks),
        None => Err(std::io::ErrorKind::NotFound.into()),
    };
    let mut plan = plan.map_err(|e| {
        tf!(
            "Could not save the plan of the renames ({e}), so nothing was renamed",
            e
        )
    })?;
    // The photo whose name or sidecar step `k` renames. A swap's two halves each go through
    // every entry.
    let photo_of_step = |k: usize| photo[k % from.len()];
    let had_sidecar: HashSet<usize> = (from.iter().zip(&photo))
        .filter(|&(f, &p)| *f == xmp::sidecar(&photos_from[p]))
        .map(|(_, &p)| p)
        .collect();
    // Whether step `k` renames a photo itself, not a sidecar, and one that had no sidecar.
    let is_bare_photo_step = |k: usize| {
        let j = k % from.len();
        (j == 0 || photo[j - 1] != photo[j]) && !had_sidecar.contains(&photo[j])
    };
    let mut folders = xmp::FolderIds::new();
    let mut lock_photo =
        |p: usize| xmp::lock_sidecars_among([&photos_from[p], &photos_to[p]], &mut folders);
    let mut locks = Vec::new();
    for k in 0..plan.moves().len() {
        // On Stop, the names done so far go back, by the same steps a failure takes.
        let stopped = job.is_stopped();
        let p = photo_of_step(k);
        let mut checked = Ok(());
        if k == 0 || photo_of_step(k - 1) != p {
            // The locks of the photo before go first, as both may hold one lock.
            locks.clear();
            locks = lock_photo(p);
            // The second half of a swap takes a photo from its hidden name, which is ours.
            if !swap || k < from.len() {
                checked = still_as_planned(&photos_from[p], had_sidecar.contains(&p), picked);
            }
        }
        let refused = checked.is_err();
        let step = match (stopped, checked) {
            (true, _) => Err(std::io::Error::other(tr("stopped"))),
            (false, Err(e)) => Err(e),
            (false, Ok(())) => (plan.rename_step(k))
                .map(|renamed| renamed.stands_alone(StandsAlone::SyncedByItsCaller))
                .map_err(std::io::Error::from),
        };
        // A step is counted in the plan once done. When the middle of a swap cannot be
        // counted, because its names did not reach the disk, it is undone with the rest.
        let step = step
            .map_err(|e| (e, k))
            .and_then(|()| (plan.count_rename_done()).map_err(|e| (e, k + 1)));
        if let Err((e, done)) = step {
            // Named by the file and its new name, not a temporary one.
            let j = k % from.len();
            let name = |p: &PathBuf| escaped_file_name(p);
            // A step whose answer was lost (a share's EIO or timeout) may have been done.
            // Nothing is undone then, because an undo counts on knowing which steps were done.
            // The plan stays as it is, and the next start finds the step by the names, once the
            // share's cache has expired. Any other failure did nothing, and is undone at once.
            let may_be_done = !stopped
                && !refused
                && done == k
                && crate::files::file_io::may_have_been_done(&e, &plan.moves()[k].0);
            // Otherwise the renames are undone so that no file is left under a hidden
            // temporary name, by the same steps the next start would take.
            locks.clear();
            let stuck = match may_be_done {
                true => 1,
                false => undo_photo_by_photo(
                    &plan.moves()[..done],
                    &photo_of_step,
                    &is_bare_photo_step,
                    &mut lock_photo,
                    &mut names,
                ),
            };
            let (f, t) = (name(&from[j]), name(&to[j]));
            // When not all were put back (a share that stopped answering, say), the plan stays,
            // and the next start offers to put the files right.
            if stuck > 0 {
                return Err(names_left_for_the_next_start(plan, (&f, &t), &e));
            }
            return Err(RenameFailed {
                text: tf!("Could not rename {f} to {t}: {e}; nothing renamed", f, t, e),
                names: NamesAfterAFailure::all_put_back(stopped),
            });
        }
        // A file is counted when it lands under its name. That is the later half of a swap's
        // steps, and the sidecars do not count.
        let landed = if swap {
            k.checked_sub(plan.moves().len() / 2)
        } else {
            Some(k)
        };
        if landed.is_some_and(|e| e == 0 || photo[e - 1] != photo[e]) {
            job.count_done(1);
        }
    }
    drop(locks);
    // The plan stays until the window has followed the new names with the marks and
    // collections, so that a kill before their writes leaves it for the next start.
    Ok(plan.into_renames_done())
}

/// Returns the steps that rename `from` to `to`, and whether they swap names, which they then
/// do through temporary names, first all to those names and then from them. `staying` are the
/// sidecars that keep their names, which are still the renames' own. Returns the failure when a
/// new name is another file's.
fn steps_of_the_renames(
    from: &[PathBuf],
    to: &[PathBuf],
    staying: &[PathBuf],
) -> Result<(Vec<(PathBuf, PathBuf)>, bool), RenameFailed> {
    let sources: HashSet<&PathBuf> = from.iter().chain(staying).collect();
    let mut names = xmp::AdobeNames::arriving(to.iter().cloned());
    let mut in_the_way = to
        .iter()
        .filter_map(|t| name_in_the_way(t, &sources, &mut names))
        .peekable();
    let case_only = in_the_way.peek().is_some();
    if case_only {
        ours_but_case(from, in_the_way, names_in)?;
    }
    let swap = case_only || to.iter().any(|t| sources.contains(t));
    // The temporary name is next to the file, because in a collection the files are in
    // different folders.
    let tmp = |f: &Path, k: usize| {
        // It has this Glimt's name, because Flatpak windows can share a process ID.
        f.with_file_name(format!(
            "{}{}-{k}",
            journal::HIDDEN_NAME,
            crate::files::file_io::instance_tag()
        ))
    };
    let mut moves: Vec<(PathBuf, PathBuf)> = Vec::new();
    if swap {
        moves.extend(from.iter().enumerate().map(|(k, f)| (f.clone(), tmp(f, k))));
        moves.extend(to.iter().enumerate().map(|(k, t)| (tmp(t, k), t.clone())));
    } else {
        moves.extend(from.iter().cloned().zip(to.iter().cloned()));
    }
    Ok((moves, swap))
}

/// Returns the renames of the photos `from` to `to` with those of their sidecars
/// (`xmp::sidecars_moving_with`), each photo's sidecars right after it, as (from, to, and the
/// number of the photo of each). Returns too the Adobe sidecars that keep their names, as only
/// the case of the photo's extension changes (IMG_1.cr2). Their names are still the rename's
/// own. `names` keeps the folders read for Adobe's sidecars.
pub(super) fn with_their_sidecars(
    from: &[PathBuf],
    to: &[PathBuf],
    names: &mut xmp::AdobeNames,
) -> (Vec<PathBuf>, Vec<PathBuf>, Vec<usize>, Vec<PathBuf>) {
    let (mut froms, mut tos, mut photo, mut staying) = (vec![], vec![], vec![], vec![]);
    for (p, (f, t)) in from.iter().zip(to).enumerate() {
        let sides = xmp::sidecars_moving_with(f, t, &HashSet::new(), names);
        let sides = sides.into_iter().map(|(side, to)| (side.into_path(), to));
        let (stay, go): (Vec<_>, Vec<_>) = sides.partition(|(f, t)| f == t);
        staying.extend(stay.into_iter().map(|(side, _)| side));
        for (f, t) in [(f.clone(), t.clone())].into_iter().chain(go) {
            froms.push(f);
            tos.push(t);
            photo.push(p);
        }
    }
    (froms, tos, photo, staying)
}

/// Checks the photo at `photo`, under its sidecar's lock right before Rename Many renames it,
/// to be still the one `picked`. When it had no sidecar of Glimt's as the renames were planned
/// (`had_sidecar`), it checks too that none was written since, as such a sidecar would stay
/// behind under the old name. Returns the error that stops the renames.
fn still_as_planned(
    photo: &Path,
    had_sidecar: bool,
    picked: &PickedFingerprints,
) -> std::io::Result<()> {
    picked.still_the_one_picked(photo)?;
    match had_sidecar || xmp::sidecar_of(photo).is_none() {
        true => Ok(()),
        false => Err(crate::files::file_io::changed_meanwhile()),
    }
}

/// Undoes the steps `done` of Rename Many, last first, as `journal::undo` does, with each
/// photo's steps under the sidecar locks that `lock_photo` takes for it, as they were done.
/// `photo_of_step` gives the photo of each step, and `is_bare_photo_step` whether a step renames
/// a photo that had no sidecar when the renames were planned. Under the locks, each photo is
/// checked again, as `still_as_planned` checks it on the way there: a sidecar that another
/// window wrote at its new name after its locks were let go goes back with it. `names` holds the
/// folders that the renames read for Adobe's sidecars, so that no folder is read again for each
/// photo. Returns how many steps could not be undone.
pub(super) fn undo_photo_by_photo(
    done: &[(PathBuf, PathBuf)],
    photo_of_step: &dyn Fn(usize) -> usize,
    is_bare_photo_step: &dyn Fn(usize) -> bool,
    lock_photo: &mut dyn FnMut(usize) -> Vec<xmp::SidecarLock>,
    names: &mut xmp::AdobeNames,
) -> usize {
    let (mut end, mut left) = (done.len(), 0);
    while end > 0 {
        let p = photo_of_step(end - 1);
        let mut start = end - 1;
        while start > 0 && photo_of_step(start - 1) == p {
            start -= 1;
        }
        let _locks = lock_photo(p);
        let photo_steps: Vec<&(PathBuf, PathBuf)> = (start..end)
            .filter(|&k| is_bare_photo_step(k))
            .map(|k| &done[k])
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
        left += match sidecar_went_back {
            true => journal::undo(&done[start..end], end - start).1,
            false => end - start,
        };
        end = start;
    }
    left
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
    }
}

/// Checks that every name in the way of a rename is one of the files being renamed, under a
/// name that differs only in case. On a file system that ignores case (FAT and exFAT on a camera
/// card), IMG.JPG is also found as img.jpg. Such a name is freed by the step through hidden
/// names. A hard link under another name is the same file too, but a name of its own, which a
/// rename must not take away. On a disk that keeps case, img.jpg and IMG.JPG can be two links of
/// one file, so a name counts as ours only when `listed` (the names in its folder) does not hold
/// it as it is written. Returns the error to tell for the first other name. `from` holds the
/// sidecars being renamed too, so their names count as ours.
pub(super) fn ours_but_case(
    from: &[PathBuf],
    in_the_way: impl Iterator<Item = PathBuf>,
    listed: impl Fn(&Path) -> Option<HashSet<OsString>>,
) -> Result<(), ShownText> {
    let folded = |p: &Path| p.to_string_lossy().to_lowercase();
    // It is built once, so a rename of 20,000 files on a card does not compare every pair.
    let ours: HashSet<(String, FileFingerprint)> = from
        .iter()
        .filter_map(|f| Some((folded(f), fingerprint(f)?)))
        .collect();
    // Each folder is read once, and only on this rare path. One that cannot be read counts as
    // listing every name, so nothing is taken for ours that might not be.
    let mut folders: HashMap<PathBuf, Option<HashSet<OsString>>> = HashMap::new();
    for at in in_the_way {
        let dir = at.parent().unwrap_or(Path::new("")).to_owned();
        let names = folders.entry(dir).or_insert_with_key(|d| listed(d));
        let own_name = names
            .as_ref()
            .is_none_or(|n| at.file_name().is_none_or(|f| n.contains(f)));
        if own_name || !fingerprint(&at).is_some_and(|i| ours.contains(&(folded(&at), i))) {
            return Err(tf!(
                "{name} exists already; nothing renamed",
                name = escaped_name(at)
            ));
        }
    }
    Ok(())
}

/// Returns the names in the folder `dir`, or `None` when it cannot be read.
fn names_in(dir: &Path) -> Option<HashSet<OsString>> {
    let entries = std::fs::read_dir(dir).ok()?;
    Some(entries.flatten().map(|e| e.file_name()).collect())
}
