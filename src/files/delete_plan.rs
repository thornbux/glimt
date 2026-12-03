//! What a delete to the trash or for good, Trash Folder and the Undo out of the trash decide, as
//! pure functions without I/O. The part that carries them out (delete_steps.rs, and the threads
//! of `App::delete_now`, `trash_folder` and `undo_trash`) gives what the trash and the disk
//! answered here as values, and does the steps that come back through file_io. So each decision
//! is tested on values, without a disk.
//!
//! Which RAW files of a name stem leave with a delete, and so who takes Adobe's sidecar of the
//! stem, is the rule of a Move (`transfer_plan::Leaving`), counted over the whole job with the
//! folders read once (`xmp::AdobeNames::leaving`), whatever the chunks.

use crate::files::file_ops::{Job, Removal};
use crate::files::transfer_plan::StepFailed;
use crate::files::trash::TrashMove;
use crate::metadata::xmp;
use crate::support::format::{ShownText, count};
use crate::support::threads::Told;
use crate::tf;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Where a sidecar of a photo moved to the trash is, by the answer of its own step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SidecarWent {
    /// The trash answered that it went.
    Gone,
    /// Its step surely did nothing, so it is still at its name.
    Left,
    /// Its step may have been done, or it has no answer, so it may be at its name or in the
    /// trash.
    MayHaveGone,
}

/// A sidecar of a photo that went to the trash, and where its step's answer left it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TrashedSidecar {
    pub(crate) photo: PathBuf,
    pub(crate) sidecar: PathBuf,
    pub(crate) went: SidecarWent,
}

/// A photo that the trash answered went, with its sidecars by the trash's answer for each.
#[derive(Debug, PartialEq)]
pub(crate) struct WentToTheTrash {
    pub(crate) photo: PathBuf,
    pub(crate) sidecars: Vec<(PathBuf, SidecarWent)>,
}

impl WentToTheTrash {
    /// Returns whether every sidecar of the photo went with it. A photo one of whose sidecars
    /// did not surely go is taken back out of the trash to it.
    pub(crate) fn went_whole(&self) -> bool {
        self.sidecars
            .iter()
            .all(|(_, went)| *went == SidecarWent::Gone)
    }
}

/// What a chunk moved to the trash does after the trash's answers (`after_the_trash`).
#[derive(Debug, Default, PartialEq)]
pub(crate) struct AfterTheTrash {
    /// The photos that went, in the order they were given.
    pub(crate) went: Vec<WentToTheTrash>,
    /// The sidecars that went of photos whose step surely did nothing, which come back out of the
    /// trash to them. Adobe's sidecar of a stem that went with another RAW file of the stem is
    /// among them for a RAW file of the stem that stayed. Each is given after its photo.
    pub(crate) sidecars_back: Vec<(PathBuf, PathBuf)>,
    /// The photos that did not surely go: those whose step surely did nothing, and those that
    /// may have gone.
    pub(crate) stayed: Vec<PathBuf>,
    /// Whether a photo may have gone all the same, so that the log stays for the next start,
    /// which looks again.
    pub(crate) keeps_the_log: bool,
}

/// What a delete for good keeps of its log for a later start, after a step that failed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum KeepLog {
    /// The log goes as usual.
    No,
    /// The log stays, with the photo written down as kept (`DeleteLog::keep_for_a_later_start`):
    /// it stays, and a sidecar of it may still be under its hidden name.
    ForThePhoto,
    /// The log stays without the photo written down as kept, as the photo may have been deleted
    /// (`DeleteLog::keep_log_for_a_later_start`).
    WithoutThePhoto,
}

/// What a delete for good does with a photo and its sidecars put aside, after the photo's delete
/// was tried (`after_the_delete`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum AfterTheDelete {
    /// The photo stays, and its sidecars get their names back.
    GiveBack(KeepLog),
    /// The photo went without an answer, so its sidecars stay under their hidden names.
    KeepAside,
    /// The photo went, and its sidecars put aside go too.
    RemoveHidden,
}

/// Judges a chunk of photos, each with its sidecars as `photos` gives them, by the trash's
/// answers: `failed` holds each file whose step did not surely go. A photo whose step surely did
/// nothing takes back from the trash the sidecars that went of it, and Adobe's sidecar of its
/// stem from a RAW file of the stem that went, which took it as the last of them.
pub(crate) fn after_the_trash(
    photos: Vec<(PathBuf, Vec<PathBuf>)>,
    failed: &HashMap<PathBuf, StepFailed>,
) -> AfterTheTrash {
    let (mut went_with, mut stayed): (Vec<_>, Vec<_>) =
        (photos.into_iter()).partition(|(p, _)| !failed.contains_key(p));
    let did_surely_nothing = |p: &PathBuf| failed.get(p) == Some(&StepFailed::SurelyNot);
    // Adobe's sidecar of a stem goes to a RAW file of the stem that is surely still there.
    for (p, sides) in stayed.iter_mut().filter(|(p, _)| did_surely_nothing(p)) {
        let Some(stem) = xmp::adobe_stem(p) else {
            continue;
        };
        for (_, went_sides) in went_with.iter_mut() {
            let (theirs, own): (Vec<_>, Vec<_>) = (std::mem::take(went_sides).into_iter())
                .partition(|side| xmp::adobe_stem(side).as_ref() == Some(&stem));
            *went_sides = own;
            sides.extend(theirs);
        }
    }
    let sidecars_back = (stayed.iter())
        .filter(|(p, _)| did_surely_nothing(p))
        .flat_map(|(p, sides)| sides.iter().map(move |side| (p, side)))
        .filter(|(_, side)| !failed.contains_key(*side))
        .map(|(p, side)| (p.clone(), side.clone()))
        .collect();
    let went = (went_with.into_iter())
        .map(|(photo, sides)| WentToTheTrash {
            photo,
            sidecars: (sides.into_iter())
                .map(|side| {
                    let went = sidecar_went(failed.get(&side).copied());
                    (side, went)
                })
                .collect(),
        })
        .collect();
    AfterTheTrash {
        went,
        sidecars_back,
        keeps_the_log: stayed.iter().any(|(p, _)| !did_surely_nothing(p)),
        stayed: stayed.into_iter().map(|(p, _)| p).collect(),
    }
}

/// Returns where a sidecar is after a move to the trash whose answer for it was `failed`: `None`
/// when the trash told no failure of it.
pub(crate) fn sidecar_went(failed: Option<StepFailed>) -> SidecarWent {
    match failed {
        None => SidecarWent::Gone,
        Some(StepFailed::SurelyNot) => SidecarWent::Left,
        Some(StepFailed::MayHaveBeenDone) => SidecarWent::MayHaveGone,
    }
}

/// Returns, of the sidecars `sides` of the photos that a move to the trash took, those that its
/// Undo looks for in the trash and those it leaves beside their photos' names, each by its
/// step's answer and never by a look afterwards, which a share's cache may answer wrongly. A
/// sidecar that may have gone is in both: the Undo takes it back when it is in the trash, and
/// does not count it as a file in the way when it is at its name. Each sidecar in the trash is
/// given with the photo it went with, which its Undo puts it back with.
pub(crate) fn sidecars_for_the_undo(
    sides: &[TrashedSidecar],
) -> (Vec<(PathBuf, PathBuf)>, Vec<PathBuf>) {
    let in_the_trash = (sides.iter())
        .filter(|s| s.went != SidecarWent::Left)
        .map(|s| (s.photo.clone(), s.sidecar.clone()))
        .collect();
    let beside = (sides.iter())
        .filter(|s| s.went != SidecarWent::Gone)
        .map(|s| s.sidecar.clone())
        .collect();
    (in_the_trash, beside)
}

/// Returns what a delete for good keeps of its log after a sidecar's rename to its hidden name
/// failed as `failed` says. One that may have been done may have hidden the sidecar.
pub(crate) fn kept_after_a_failed_put_aside(failed: StepFailed) -> KeepLog {
    match failed {
        StepFailed::MayHaveBeenDone => KeepLog::ForThePhoto,
        StepFailed::SurelyNot => KeepLog::No,
    }
}

/// Returns what a delete for good keeps of its log after a sidecar put aside could not get its
/// name back, its photo's delete having answered done (`deleted`) or not. A photo deleted all the
/// same is not kept, so that the next start, which finds it gone, deletes its hidden sidecar and
/// forgets its marks.
pub(crate) fn kept_after_a_failed_give_back(deleted: bool) -> KeepLog {
    match deleted {
        true => KeepLog::WithoutThePhoto,
        false => KeepLog::ForThePhoto,
    }
}

/// Returns what a delete for good does with a photo whose delete answered done or was judged done
/// after all (`deleted`), whose look after it found it surely gone (`is_gone`), and whose remove
/// answered at once (`answered`), or failed and was judged done after all. A delete that
/// answered done, followed by a look that failed, may have deleted the photo, so the log stays
/// for the next start. A photo gone without an answer keeps its sidecars hidden, as another
/// program may have moved it away at that moment (#176).
pub(crate) fn after_the_delete(deleted: bool, is_gone: bool, answered: bool) -> AfterTheDelete {
    match (deleted && is_gone, answered) {
        (false, _) if deleted => AfterTheDelete::GiveBack(KeepLog::WithoutThePhoto),
        (false, _) => AfterTheDelete::GiveBack(KeepLog::No),
        (true, false) => AfterTheDelete::KeepAside,
        (true, true) => AfterTheDelete::RemoveHidden,
    }
}

/// Returns what a delete of `requested` files (`removal`) tells when it ends: its first error and
/// how many there were, or else what `job` reports.
pub(crate) fn told(
    removal: Removal,
    requested: usize,
    errors: &[ShownText],
    job: &Job,
) -> Option<Told> {
    match errors.first() {
        Some(first) => Some(Told::FailedWrite(
            tf!(
                "Delete failed ({count}): {first}",
                count = count(errors.len(), "error"),
                first
            )
            .into(),
        )),
        None => job
            .report(|| match removal {
                Removal::Trash => tf!(
                    "{count} moved to the trash",
                    count = count(requested, "file")
                ),
                Removal::ForGood => tf!("{count} deleted", count = count(requested, "file")),
            })
            .map(Told::Notice),
    }
}

/// Returns the files of `paths` that the trash refused, for the question whether to delete them
/// for good: after a move to the trash (`removal`) that told an error and was not stopped, those
/// not left alone (`left_alone`), as a file left alone is another file now. Those not reached
/// after a Stop are still there, as after a failure, and no question is asked. Returns `None`
/// when no question is asked.
pub(crate) fn refused_by_the_trash(
    removal: Removal,
    (any_failed, is_stopped): (bool, bool),
    paths: &[PathBuf],
    left_alone: &HashSet<PathBuf>,
) -> Option<Vec<PathBuf>> {
    let is_refused = removal == Removal::Trash && any_failed && !is_stopped;
    is_refused.then(|| {
        (paths.iter())
            .filter(|p| !left_alone.contains(*p))
            .cloned()
            .collect()
    })
}

/// Returns whether `path` came back with an Undo out of the trash that put back the files and
/// folders `back`, by itself or inside a folder that came back.
pub(crate) fn came_back(back: &HashSet<&Path>, path: &Path) -> bool {
    path.ancestors().any(|a| back.contains(a))
}

/// Returns what stays of `trash_move` to be undone again after an Undo that put back `back`:
/// the files not put back (a name taken, a rename that failed), with their sidecars, the marks
/// `kept` of them, their places in the collection, and those of them whose rename out may have
/// been done (`out_without_answer`). Returns `None` when every file came back.
pub(crate) fn left_after_undo(
    trash_move: TrashMove,
    back: &HashSet<&Path>,
    out_without_answer: HashMap<PathBuf, crate::files::file_io::FileFingerprint>,
    kept: Vec<(PathBuf, (u8, u8))>,
) -> Option<TrashMove> {
    let left: Vec<PathBuf> = (trash_move.files.into_iter())
        .filter(|p| !came_back(back, p))
        .collect();
    (!left.is_empty()).then(|| TrashMove {
        out_without_answer: (out_without_answer.into_iter())
            .filter(|(p, _)| !came_back(back, p))
            .collect(),
        files: left,
        sidecars: trash_move.sidecars,
        sidecars_left: trash_move.sidecars_left,
        since: trash_move.since,
        marks: std::sync::Arc::new(std::sync::Mutex::new(kept)),
        collection: (trash_move.collection).map(|(file, removed)| {
            (
                file,
                (removed.into_iter())
                    .filter(|(_, p)| !came_back(back, p))
                    .collect(),
            )
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use StepFailed::{MayHaveBeenDone, SurelyNot};

    fn p(name: &str) -> PathBuf {
        PathBuf::from(format!("/pics/{name}"))
    }

    /// Risk: a sidecar of a photo that stayed is left in the trash, Adobe's sidecar stays with a
    /// RAW file that went while another of its stem stayed, or a photo that may have gone loses
    /// the log that the next start needs.
    #[test]
    fn a_chunk_is_judged_by_the_trashs_answers() {
        let photos = vec![
            (p("a.jpg"), vec![p("a.jpg.xmp")]),
            (p("r.cr2"), vec![p("r.cr2.xmp")]),
            (p("r.nef"), vec![p("r.nef.xmp"), p("r.xmp")]),
            (p("b.jpg"), vec![p("b.jpg.xmp")]),
            (p("c.jpg"), vec![p("c.jpg.xmp")]),
        ];
        let failed = HashMap::from([
            (p("r.cr2"), SurelyNot),
            (p("b.jpg.xmp"), MayHaveBeenDone),
            (p("c.jpg"), MayHaveBeenDone),
        ]);
        let judged = after_the_trash(photos, &failed);
        let went = |photo: &str, sides: &[(&str, SidecarWent)]| WentToTheTrash {
            photo: p(photo),
            sidecars: sides.iter().map(|(n, went)| (p(n), *went)).collect(),
        };
        assert_eq!(
            judged,
            AfterTheTrash {
                went: vec![
                    went("a.jpg", &[("a.jpg.xmp", SidecarWent::Gone)]),
                    went("r.nef", &[("r.nef.xmp", SidecarWent::Gone)]),
                    went("b.jpg", &[("b.jpg.xmp", SidecarWent::MayHaveGone)]),
                ],
                sidecars_back: vec![(p("r.cr2"), p("r.cr2.xmp")), (p("r.cr2"), p("r.xmp"))],
                stayed: vec![p("r.cr2"), p("c.jpg")],
                keeps_the_log: true,
            }
        );
        // Without a photo that may have gone, the log goes as usual.
        let only_surely = HashMap::from([(p("a.jpg"), SurelyNot)]);
        let judged = after_the_trash(vec![(p("a.jpg"), vec![p("a.jpg.xmp")])], &only_surely);
        assert!(!judged.keeps_the_log);
        assert_eq!(judged.sidecars_back, [(p("a.jpg"), p("a.jpg.xmp"))]);
    }

    /// Risk: an Undo that takes a sidecar still at its name for one in the trash, so that its
    /// photo cannot come back beside it, or one in the trash for one at its name.
    #[test]
    fn the_undo_counts_each_sidecar_by_its_answer() {
        let side = |name: &str, went| TrashedSidecar {
            photo: p("a.jpg"),
            sidecar: p(name),
            went,
        };
        let sides = [
            side("gone.xmp", SidecarWent::Gone),
            side("left.xmp", SidecarWent::Left),
            side("doubt.xmp", SidecarWent::MayHaveGone),
        ];
        let (in_the_trash, beside) = sidecars_for_the_undo(&sides);
        let with_the_photo = |name: &str| (p("a.jpg"), p(name));
        assert_eq!(
            in_the_trash,
            [with_the_photo("gone.xmp"), with_the_photo("doubt.xmp")]
        );
        assert_eq!(beside, [p("left.xmp"), p("doubt.xmp")]);
        assert_eq!(sidecar_went(None), SidecarWent::Gone);
        assert_eq!(sidecar_went(Some(SurelyNot)), SidecarWent::Left);
        assert_eq!(
            sidecar_went(Some(MayHaveBeenDone)),
            SidecarWent::MayHaveGone
        );
    }

    /// Risk: a delete for good that removes the hidden sidecars of a photo still there, or of
    /// one gone without an answer, or forgets the log that a later start needs.
    #[test]
    fn a_delete_for_good_decides_after_each_photo() {
        use AfterTheDelete::{GiveBack, KeepAside, RemoveHidden};
        let rows = [
            (false, false, true, GiveBack(KeepLog::No)),
            (true, false, true, GiveBack(KeepLog::WithoutThePhoto)),
            (true, true, false, KeepAside),
            (true, true, true, RemoveHidden),
        ];
        for (deleted, is_gone, answered, after) in rows {
            let row = (deleted, is_gone, answered);
            assert_eq!(
                after_the_delete(deleted, is_gone, answered),
                after,
                "{row:?}"
            );
        }
        assert_eq!(
            kept_after_a_failed_put_aside(MayHaveBeenDone),
            KeepLog::ForThePhoto
        );
        assert_eq!(kept_after_a_failed_put_aside(SurelyNot), KeepLog::No);
        assert_eq!(
            kept_after_a_failed_give_back(true),
            KeepLog::WithoutThePhoto
        );
        assert_eq!(kept_after_a_failed_give_back(false), KeepLog::ForThePhoto);
    }

    /// Risk: the question to delete for good is asked of a file left alone, or after a Stop.
    #[test]
    fn the_trash_refuses_only_after_a_failure() {
        let paths = [p("a.jpg"), p("b.jpg")];
        let alone = HashSet::from([p("b.jpg")]);
        let refused = |removal, failed_and_stopped| {
            refused_by_the_trash(removal, failed_and_stopped, &paths, &alone)
        };
        assert_eq!(
            refused(Removal::Trash, (true, false)),
            Some(vec![p("a.jpg")])
        );
        assert_eq!(refused(Removal::Trash, (true, true)), None);
        assert_eq!(refused(Removal::Trash, (false, false)), None);
        assert_eq!(refused(Removal::ForGood, (true, false)), None);
    }

    /// Risk: an Undo that lets go of a file that did not come back, or keeps one inside a folder
    /// that did.
    #[test]
    fn an_undo_keeps_what_did_not_come_back() {
        let trash_move = TrashMove {
            out_without_answer: Default::default(),
            files: vec![p("dir"), p("a.jpg"), p("b.jpg")],
            sidecars: Vec::new(),
            sidecars_left: Vec::new(),
            since: std::time::UNIX_EPOCH,
            marks: Default::default(),
            collection: Some((p("c.gqv"), vec![(0, p("dir/x.jpg")), (1, p("b.jpg"))])),
        };
        let came = [p("dir"), p("a.jpg")];
        let back: HashSet<&Path> = came.iter().map(PathBuf::as_path).collect();
        let out = HashMap::new();
        let left = left_after_undo(trash_move, &back, out, vec![(p("b.jpg"), (1, 2))]).unwrap();
        assert_eq!(left.files, [p("b.jpg")]);
        assert_eq!(left.collection, Some((p("c.gqv"), vec![(1, p("b.jpg"))])));
        let marks = crate::support::threads::lock_even_if_poisoned(&left.marks);
        assert_eq!(*marks, [(p("b.jpg"), (1, 2))]);
    }
}
