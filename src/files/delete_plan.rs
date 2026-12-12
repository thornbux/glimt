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
use crate::support::threads::{Tellings, Told};
use crate::tf;
use crate::viewer::view::Failure;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// What became of a folder that Trash Folder moved to the trash, by the trash's answer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum FolderTrashed {
    /// The trash answered that it went.
    Gone,
    /// The trash's step failed and may have been done, so the folder's log stays for the next
    /// start, which looks again.
    MayHaveGone,
    /// It stayed: the trash surely did nothing, or the job never reached the trash.
    Failed,
}

impl FolderTrashed {
    /// Returns whether the folder's log stays for the next start.
    pub(crate) fn keeps_the_log(self) -> bool {
        self == FolderTrashed::MayHaveGone
    }

    /// Returns the folders that count as gone: `dir` when it went, and none after a failure, so
    /// that the folder is listed again, as after a failed delete of files.
    pub(crate) fn gone(self, dir: &Path) -> Vec<PathBuf> {
        match self {
            FolderTrashed::Gone => vec![dir.to_path_buf()],
            FolderTrashed::MayHaveGone | FolderTrashed::Failed => Vec::new(),
        }
    }
}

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
    photo: PathBuf,
    sidecar: PathBuf,
    went: SidecarWent,
}

impl TrashedSidecar {
    /// Makes the sidecar `sidecar` of `photo`, which a move to the trash or a delete for good
    /// took, placed by its step's answer `failed`: `None` when no failure was told of it
    /// (`sidecar_went`).
    pub(crate) fn new(photo: PathBuf, sidecar: PathBuf, failed: Option<StepFailed>) -> Self {
        TrashedSidecar {
            photo,
            sidecar,
            went: sidecar_went(failed),
        }
    }

    /// Returns the sidecar's name before the move.
    #[cfg(test)]
    pub(crate) fn sidecar(&self) -> &Path {
        &self.sidecar
    }
}

/// A photo that the trash answered went, with its sidecars by the trash's answer for each.
#[derive(Debug, PartialEq)]
pub(crate) struct WentToTheTrash {
    photo: PathBuf,
    sidecars: Vec<TrashedSidecar>,
}

impl WentToTheTrash {
    /// Returns the photo that went.
    pub(crate) fn photo(&self) -> &Path {
        &self.photo
    }

    /// Returns its sidecars, each by its step's answer.
    pub(crate) fn sidecars(&self) -> &[TrashedSidecar] {
        &self.sidecars
    }

    /// Returns the photo and its sidecars.
    pub(crate) fn into_parts(self) -> (PathBuf, Vec<TrashedSidecar>) {
        (self.photo, self.sidecars)
    }
}

/// What a chunk moved to the trash does after the trash's answers (`after_the_trash`).
#[derive(Debug, PartialEq)]
pub(crate) struct AfterTheTrash {
    /// The photos that went, in the order they were given.
    went: Vec<WentToTheTrash>,
    /// The sidecars that went or may have gone of photos whose step surely did nothing, which
    /// come back out of the trash to them when they are there. Adobe's sidecar of a stem that
    /// went with another RAW file of the stem is among them for a RAW file of the stem that
    /// stayed. Each is given after its photo.
    sidecars_back: Vec<(PathBuf, PathBuf)>,
    /// The photos that did not surely go: those whose step surely did nothing, and those that
    /// may have gone.
    stayed: Vec<PathBuf>,
    /// Whether a photo may have gone all the same, so that the log stays for the next start,
    /// which looks again.
    keeps_the_log: bool,
}

impl AfterTheTrash {
    /// Returns whether a photo may have gone all the same, so that the log stays for the next
    /// start, which looks again.
    pub(crate) fn keeps_the_log(&self) -> bool {
        self.keeps_the_log
    }

    /// Returns the photos that went, the sidecars that come back out of the trash to photos
    /// that stayed, and the photos that did not surely go, as the fields say.
    pub(crate) fn into_parts(self) -> (Vec<WentToTheTrash>, Vec<(PathBuf, PathBuf)>, Vec<PathBuf>) {
        (self.went, self.sidecars_back, self.stayed)
    }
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

/// What the delete for good of a photo answered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Removed {
    /// It was not deleted: a sidecar could not be put aside, or the delete failed and was not
    /// done after all.
    No,
    /// The delete answered done.
    Answered,
    /// The delete failed and was judged done after all (`done_after_all`).
    AfterAnError,
}

/// What the look at a photo's name after its delete found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum LookAfter {
    /// The name is surely gone.
    Gone,
    /// The name is there, or the look failed.
    NotSurelyGone,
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
    // A sidecar whose move may have been done is looked for in the trash too, as for an Undo;
    // one that the trash surely left stays at its name, and is never looked for there.
    let sidecars_back = (stayed.iter())
        .filter(|(p, _)| did_surely_nothing(p))
        .flat_map(|(p, sides)| sides.iter().map(move |side| (p, side)))
        .filter(|(_, side)| sidecar_went(failed.get(*side).copied()) != SidecarWent::Left)
        .map(|(p, side)| (p.clone(), side.clone()))
        .collect();
    let went = (went_with.into_iter())
        .map(|(photo, sides)| WentToTheTrash {
            sidecars: (sides.into_iter())
                .map(|side| {
                    let failed = failed.get(&side).copied();
                    TrashedSidecar::new(photo.clone(), side, failed)
                })
                .collect(),
            photo,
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
fn sidecar_went(failed: Option<StepFailed>) -> SidecarWent {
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
/// name back, by what its photo's delete answered (`removed`). A photo deleted all the same is
/// not kept, so that the next start, which finds it gone, deletes its hidden sidecar and forgets
/// its marks.
pub(crate) fn kept_after_a_failed_give_back(removed: Removed) -> KeepLog {
    match removed {
        Removed::Answered | Removed::AfterAnError => KeepLog::WithoutThePhoto,
        Removed::No => KeepLog::ForThePhoto,
    }
}

/// Returns what a delete for good does with a photo by what its delete answered (`removed`) and
/// what the look after it found (`look`). A delete that was done, followed by a look that failed,
/// may have deleted the photo, so the log stays for the next start. A photo gone without an
/// answer keeps its sidecars hidden, as another program may have moved it away at that moment
/// (#176).
pub(crate) fn after_the_delete(removed: Removed, look: LookAfter) -> AfterTheDelete {
    match (removed, look) {
        (Removed::No, _) => AfterTheDelete::GiveBack(KeepLog::No),
        (_, LookAfter::NotSurelyGone) => AfterTheDelete::GiveBack(KeepLog::WithoutThePhoto),
        (Removed::AfterAnError, LookAfter::Gone) => AfterTheDelete::KeepAside,
        (Removed::Answered, LookAfter::Gone) => AfterTheDelete::RemoveHidden,
    }
}

/// Returns what a delete of `requested` files (`removal`) tells when it ends: its first error and
/// how many there were, with how far it got when it was stopped too, or else what `job` reports.
pub(crate) fn told(
    removal: Removal,
    requested: usize,
    errors: &[ShownText],
    job: &Job,
) -> Tellings {
    if let Some(first) = errors.first() {
        return job.failed(tf!(
            "Delete failed ({count}): {first}",
            count = count(errors.len(), "error"),
            first
        ));
    }
    let mut told = Tellings::default();
    told.add(
        job.report(|| match removal {
            Removal::Trash => tf!(
                "{count} moved to the trash",
                count = count(requested, "file")
            ),
            Removal::ForGood => tf!("{count} deleted", count = count(requested, "file")),
        })
        .map(Told::Notice),
    );
    told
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

/// Returns what became of a folder that Trash Folder moved, from the trash's answers `failed`,
/// one for each step that failed. `reached_the_trash` is false when the job stopped before it,
/// as the folder was no longer the one picked or its log could not be started.
pub(crate) fn folder_trashed(reached_the_trash: bool, failed: &[StepFailed]) -> FolderTrashed {
    match (reached_the_trash, failed) {
        (false, _) => FolderTrashed::Failed,
        (true, []) => FolderTrashed::Gone,
        (true, failed) if failed.contains(&StepFailed::MayHaveBeenDone) => {
            FolderTrashed::MayHaveGone
        }
        (true, _) => FolderTrashed::Failed,
    }
}

/// Returns the Undo of a Trash Folder that moved the folders `gone` to the trash, beginning at
/// `since`, with the `collection` shown and the places of its entries it took out. Returns
/// `None` when nothing went.
pub(crate) fn undo_of_the_folder(
    gone: Vec<PathBuf>,
    since: std::time::SystemTime,
    collection: Option<(PathBuf, Vec<(usize, PathBuf)>)>,
) -> Option<TrashMove> {
    (!gone.is_empty()).then(|| TrashMove {
        out_without_answer: Default::default(),
        files: gone,
        sidecars: Vec::new(),
        sidecars_left: Vec::new(),
        since,
        marks: Default::default(),
        collection,
    })
}

/// Returns what a Trash Folder tells: the failure of its move to the trash, `error`, or else
/// that the collection shown could not forget the folder's entries, `forgotten`. Returns `None`
/// when both went well.
pub(crate) fn told_after_the_folder(
    error: Option<Failure>,
    forgotten: Option<Failure>,
) -> Option<Told> {
    error
        .map(|e| e.reworded(|e| tf!("Could not move the folder to the trash: {e}", e)))
        .or(forgotten)
        .map(Told::FailedWrite)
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
        let went = |photo: &str, sides: &[(&str, Option<StepFailed>)]| WentToTheTrash {
            photo: p(photo),
            sidecars: (sides.iter())
                .map(|(n, failed)| TrashedSidecar::new(p(photo), p(n), *failed))
                .collect(),
        };
        assert_eq!(
            judged,
            AfterTheTrash {
                went: vec![
                    went("a.jpg", &[("a.jpg.xmp", None)]),
                    went("r.nef", &[("r.nef.xmp", None)]),
                    went("b.jpg", &[("b.jpg.xmp", Some(MayHaveBeenDone))]),
                ],
                sidecars_back: vec![(p("r.cr2"), p("r.cr2.xmp")), (p("r.cr2"), p("r.xmp"))],
                stayed: vec![p("r.cr2"), p("c.jpg")],
                keeps_the_log: true,
            }
        );
        // Risk: the steps read the plan through keeps_the_log(), and a photo that may have gone
        // loses its log, with its marks at its name for the next file there.
        let photos = vec![(p("c.jpg"), vec![p("c.jpg.xmp")])];
        let may_have_gone = HashMap::from([(p("c.jpg"), MayHaveBeenDone)]);
        assert!(after_the_trash(photos, &may_have_gone).keeps_the_log());
        // Without a photo that may have gone, the log goes as usual.
        let only_surely = HashMap::from([(p("a.jpg"), SurelyNot)]);
        let judged = after_the_trash(vec![(p("a.jpg"), vec![p("a.jpg.xmp")])], &only_surely);
        assert!(!judged.keeps_the_log);
        assert_eq!(judged.sidecars_back, [(p("a.jpg"), p("a.jpg.xmp"))]);
        // Risk: a sidecar whose move lost its answer, of a photo that surely stayed, waits in
        // the trash with no record, also Adobe's given to a RAW file that stayed; one that the
        // trash surely left is never looked for there.
        let photos = vec![
            (p("d.jpg"), vec![p("d.jpg.xmp")]),
            (p("e.jpg"), vec![p("e.jpg.xmp")]),
            (p("s.cr2"), Vec::new()),
            (p("s.nef"), vec![p("s.xmp")]),
        ];
        let failed = HashMap::from([
            (p("d.jpg"), SurelyNot),
            (p("d.jpg.xmp"), MayHaveBeenDone),
            (p("e.jpg"), SurelyNot),
            (p("e.jpg.xmp"), SurelyNot),
            (p("s.cr2"), SurelyNot),
            (p("s.xmp"), MayHaveBeenDone),
        ]);
        let judged = after_the_trash(photos, &failed);
        let back = [(p("d.jpg"), p("d.jpg.xmp")), (p("s.cr2"), p("s.xmp"))];
        assert_eq!(judged.sidecars_back, back);
        assert!(!judged.keeps_the_log);
    }

    /// Risk: an Undo that takes a sidecar still at its name for one in the trash, so that its
    /// photo cannot come back beside it, or one in the trash for one at its name.
    #[test]
    fn the_undo_counts_each_sidecar_by_its_answer() {
        let side = |name: &str, failed| TrashedSidecar::new(p("a.jpg"), p(name), failed);
        let sides = [
            side("gone.xmp", None),
            side("left.xmp", Some(SurelyNot)),
            side("doubt.xmp", Some(MayHaveBeenDone)),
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
            (Removed::No, LookAfter::NotSurelyGone, GiveBack(KeepLog::No)),
            (
                Removed::Answered,
                LookAfter::NotSurelyGone,
                GiveBack(KeepLog::WithoutThePhoto),
            ),
            (Removed::AfterAnError, LookAfter::Gone, KeepAside),
            (Removed::Answered, LookAfter::Gone, RemoveHidden),
        ];
        for (removed, look, after) in rows {
            assert_eq!(
                after_the_delete(removed, look),
                after,
                "{removed:?} {look:?}"
            );
        }
        assert_eq!(
            kept_after_a_failed_put_aside(MayHaveBeenDone),
            KeepLog::ForThePhoto
        );
        assert_eq!(kept_after_a_failed_put_aside(SurelyNot), KeepLog::No);
        assert_eq!(
            kept_after_a_failed_give_back(Removed::Answered),
            KeepLog::WithoutThePhoto
        );
        assert_eq!(
            kept_after_a_failed_give_back(Removed::No),
            KeepLog::ForThePhoto
        );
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
        // Only a file still in the trash keeps its rename out that may have been done.
        let fingerprint = (None, 1, (2, 3));
        let out = HashMap::from([(p("a.jpg"), fingerprint), (p("b.jpg"), fingerprint)]);
        let left = left_after_undo(trash_move, &back, out, vec![(p("b.jpg"), (1, 2))]).unwrap();
        assert_eq!(left.files, [p("b.jpg")]);
        assert_eq!(
            left.out_without_answer,
            HashMap::from([(p("b.jpg"), fingerprint)])
        );
        assert_eq!(left.collection, Some((p("c.gqv"), vec![(1, p("b.jpg"))])));
        let marks = crate::support::threads::lock_even_if_poisoned(&left.marks);
        assert_eq!(*marks, [(p("b.jpg"), (1, 2))]);
    }

    /// Risk: a Trash Folder whose move may have been done drops the log that the next start
    /// needs, counts a folder as gone that stayed, or leaves no Undo of one that went.
    #[test]
    fn a_folder_is_judged_by_the_trashs_answer() {
        assert_eq!(folder_trashed(true, &[]), FolderTrashed::Gone);
        assert_eq!(folder_trashed(true, &[SurelyNot]), FolderTrashed::Failed);
        let may_have = folder_trashed(true, &[SurelyNot, MayHaveBeenDone]);
        assert_eq!(may_have, FolderTrashed::MayHaveGone);
        assert_eq!(folder_trashed(false, &[]), FolderTrashed::Failed);
        assert!(may_have.keeps_the_log());
        assert!(!FolderTrashed::Gone.keeps_the_log() && !FolderTrashed::Failed.keeps_the_log());
        assert_eq!(FolderTrashed::Gone.gone(&p("dir")), [p("dir")]);
        assert!(may_have.gone(&p("dir")).is_empty());
        assert!(FolderTrashed::Failed.gone(&p("dir")).is_empty());
        let since = std::time::UNIX_EPOCH;
        assert!(undo_of_the_folder(Vec::new(), since, None).is_none());
        let removed = Some((p("c.gqv"), vec![(0, p("dir/a.jpg"))]));
        let undo = undo_of_the_folder(vec![p("dir")], since, removed.clone()).unwrap();
        assert_eq!((undo.files, undo.collection), (vec![p("dir")], removed));
        assert!(told_after_the_folder(None, None).is_none());
    }

    /// Risk: a delete or a Move that failed and was stopped tells its failure but not how far it
    /// got, so the user does not know that the files after the Stop were not reached.
    #[test]
    fn a_stopped_job_that_failed_tells_both() {
        let job = Job::new(
            "Deleting",
            3,
            crate::files::file_ops::JobWrites::TheFiles,
            Vec::new(),
        );
        job.count_done(1);
        job.stop_requested
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let errors = [ShownText::untranslated("a.jpg: no room")];
        let Some(Told::Several(all)) = told(Removal::Trash, 3, &errors, &job).told() else {
            panic!("one telling only");
        };
        assert!(matches!(&all[0], Told::FailedWrite(f) if f.text().contains("no room")));
        assert!(matches!(&all[1], Told::Notice(t) if t.contains("Stopped: 1 of 3")));
    }
}
