//! What a Move, a Copy and the Undo of a Move decide for each photo and its sidecars, as pure
//! functions without I/O. The part that carries them out (`file_ops::put_files`, `move_back` and
//! `follow_or_go_back`, and `xmp::follow`) looks at the disk, gives what it saw here as values,
//! and does the steps that come back through file_io. So each decision is tested on values,
//! without a disk.
//!
//! A photo is looked at twice, both times under its sidecar lock. Right before its step, its
//! name and its new one are looked at. Right after its step, its sidecars are found
//! (`xmp::sidecars_moving_with`), and each gets its step here (`sidecar_step`). The sidecars are
//! seen after the photo's step, not with the photo, as they were before this plan. So a sidecar
//! that another program writes while a large photo is copied to another disk still goes with
//! it. And Adobe's rule of a name stem, which tells a RAW file on a camera card by who it is
//! (`xmp::adobe_sidecars_of`), sees the photo gone from its old name, as it sees every photo
//! that went.

use crate::files::file_io::Transfer;
use crate::metadata::xmp;
use crate::support::format::{ShownText, escaped_name};
use crate::tf;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Where a photo is after one of its sidecars could not follow it (`after_failure`): back at the
/// name it was moved from, or still at its new one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum FileIs {
    Back,
    AtNewName,
}

/// How a step ended that failed, as file_io's questions judge its error
/// (`file_io::may_have_been_done`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum StepFailed {
    /// The file system answered that it did nothing.
    SurelyNot,
    /// A share may have done the step and lost its answer, so the file may be under both names
    /// or only the new one.
    MayHaveBeenDone,
}

impl StepFailed {
    /// Returns how a step ended whose error `may_have_been_done` judged.
    pub(crate) fn judged(may_have_been_done: bool) -> StepFailed {
        match may_have_been_done {
            true => StepFailed::MayHaveBeenDone,
            false => StepFailed::SurelyNot,
        }
    }
}

/// How a sidecar follows its photo (`sidecar_step`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SidecarStep {
    /// A link stays where it is when its photo is copied, as a link is no sidecar to copy.
    LinkStays,
    /// A link is moved as itself on its disk (`file_io::rename_never_over`).
    LinkMoved,
    /// A sidecar is copied or moved as its photo was (`file_io::put_file`).
    Put(Transfer),
}

/// What is done when the step of a sidecar failed (`after_sidecar_step_failed`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum AfterSidecarStep {
    /// The sidecar could not follow, so its photo goes back (`after_failure`).
    CouldNotFollow,
    /// A link that could not be moved stays at its old name, which is told, and its photo stays
    /// moved.
    LinkLeftBehind,
    /// The sidecar is copied, as it could not be moved, so the keywords go with the photo. It
    /// stays at its old name too, which is told.
    CopiedInstead,
}

/// How a photo's way back went after one of its sidecars could not follow it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum WayBack {
    /// The photo is back at its old name.
    Went,
    /// The file system answered that the photo did not go back, so it is at its new name.
    Refused,
    /// A share may have taken the photo back and lost its answer, or a look before the way back
    /// failed so, and the photo may be at either name.
    MayHaveBeenDone,
}

/// What is done with a photo whose sidecar could not follow it, after its way back
/// (`after_failure`).
#[derive(Debug, PartialEq)]
pub(crate) struct Recovery {
    /// Where the photo counts as being, for its marks and its Undo.
    pub(crate) file_is: FileIs,
    /// Whether the sidecars that followed the photo go back to it, last first.
    pub(crate) followed_go_back: bool,
    /// Whether the log notes that the way back failed, so that it stays for the next start,
    /// which finds where the photo is.
    pub(crate) notes_the_way_back_failed: bool,
    /// What is done with each sidecar that could not follow, in their order.
    pub(crate) failed: Vec<SidecarAfter>,
}

/// What is done with a sidecar that could not follow its photo, once the photo's way back went
/// as it went.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SidecarAfter {
    /// It stays where its failed step left it, beside its photo or not.
    Stays { is_beside: bool },
    /// Its step may have been done, so it may be under both names or only the new one. The step
    /// is finished toward one of them (`journal::finish_step`): its old name, or its new name.
    FinishedToward(FileIs),
}

/// A sidecar that could not follow its photo, as `told_after_failure` tells it: the name where
/// it stays, the new name where it could not be put, the error, and how its step ended.
pub(crate) struct SidecarFailed<'a> {
    pub(crate) side: &'a Path,
    pub(crate) at: &'a Path,
    pub(crate) error: &'a std::io::Error,
    pub(crate) failed: StepFailed,
    /// Whether it is beside its photo once the recovery was done.
    pub(crate) is_beside: bool,
}

/// The RAW files that leave with a Move or its Undo, and how many of each name stem are still to
/// come. Lightroom's sidecar of a name stem belongs to neither of two RAW files, so it goes with
/// the last of them, once the job knows which of them went (`xmp::adobe_sidecars_of`). A copy
/// leaves no file, so its sidecars stay theirs alone.
pub(crate) struct Leaving<'a> {
    moving: HashSet<&'a PathBuf>,
    stems_to_come: HashMap<(PathBuf, String), usize>,
    none: HashSet<&'a PathBuf>,
}

impl<'a> Leaving<'a> {
    /// Returns the files leaving with a job that copies or moves `paths` (`transfer`).
    pub(crate) fn new(paths: &'a [PathBuf], transfer: Transfer) -> Leaving<'a> {
        let moving: HashSet<&PathBuf> = (paths.iter())
            .filter(|_| transfer == Transfer::Move)
            .collect();
        let stems_to_come = raw_files_by_stem(moving.iter().copied());
        Leaving {
            moving,
            stems_to_come,
            none: HashSet::new(),
        }
    }

    /// Counts `path` as reached by the job. Returns the files that Adobe's rule of a name stem
    /// counts as leaving with the job when `path`'s sidecars follow it: none while another RAW
    /// file of its stem is still to come, so that it takes only its own sidecar at once and a
    /// kill never leaves the two apart, and otherwise those that went and those yet to come.
    pub(crate) fn reached(&mut self, path: &Path) -> &HashSet<&'a PathBuf> {
        match is_another_of_its_stem_to_come(path, &mut self.stems_to_come) {
            true => &self.none,
            false => &self.moving,
        }
    }

    /// Takes `path` out of the files leaving, as it stays, so that its stem's sidecar stays
    /// beside it.
    pub(crate) fn stays(&mut self, path: &Path) {
        self.moving.remove(&path.to_path_buf());
    }
}

/// Returns how a sidecar follows its photo that was copied or moved (`transfer`), as a link
/// (`is_link`) or not.
pub(crate) fn sidecar_step(is_link: bool, transfer: Transfer) -> SidecarStep {
    match (is_link, transfer) {
        (true, Transfer::Copy) => SidecarStep::LinkStays,
        (true, Transfer::Move) => SidecarStep::LinkMoved,
        (false, _) => SidecarStep::Put(transfer),
    }
}

/// Returns what is done when the step `step` of a sidecar failed as `failed` says, its photo
/// copied or moved (`transfer`). A move that may have been done is not tried again as a copy,
/// which would only find the sidecar at both names or at neither, and hide the lost answer. Its
/// photo goes back instead, and where the sidecar is gets settled then (#282). A link is never
/// copied, and a sidecar that cannot be moved (someone else's in a shared folder) is copied, so
/// that the keywords go with the photo.
pub(crate) fn after_sidecar_step_failed(
    step: SidecarStep,
    transfer: Transfer,
    failed: StepFailed,
) -> AfterSidecarStep {
    match (transfer, failed, step) {
        (Transfer::Move, StepFailed::MayHaveBeenDone, _) => AfterSidecarStep::CouldNotFollow,
        (_, _, SidecarStep::LinkMoved) => AfterSidecarStep::LinkLeftBehind,
        (Transfer::Move, _, _) => AfterSidecarStep::CopiedInstead,
        (Transfer::Copy, _, _) => AfterSidecarStep::CouldNotFollow,
    }
}

/// Returns what is done with a photo copied or moved (`transfer`) whose sidecars `failed` could
/// not follow it, once its way back went as `way_back` says. A photo that went back takes back
/// the sidecars that followed it, so that it ends with every sidecar that could reach it. A
/// sidecar whose step may have been done is finished toward its old name when the photo went
/// back, and otherwise toward its new name, where the photo was put. A photo whose way back may
/// have been done counts as back, so that its marks stay at its old name, and its step in the log
/// keeps the log for the next start, which finds where it is.
pub(crate) fn after_failure(
    transfer: Transfer,
    way_back: WayBack,
    failed: &[StepFailed],
) -> Recovery {
    let file_is = match way_back {
        WayBack::Went | WayBack::MayHaveBeenDone => FileIs::Back,
        WayBack::Refused => FileIs::AtNewName,
    };
    let toward = match way_back {
        WayBack::Went => FileIs::Back,
        WayBack::Refused | WayBack::MayHaveBeenDone => FileIs::AtNewName,
    };
    let failed = (failed.iter())
        .map(|failed| match (transfer, failed) {
            (Transfer::Copy, _) => SidecarAfter::Stays {
                is_beside: way_back == WayBack::Went,
            },
            (Transfer::Move, StepFailed::SurelyNot) => SidecarAfter::Stays {
                is_beside: toward == FileIs::Back,
            },
            (Transfer::Move, StepFailed::MayHaveBeenDone) => SidecarAfter::FinishedToward(toward),
        })
        .collect();
    Recovery {
        file_is,
        followed_go_back: way_back == WayBack::Went,
        notes_the_way_back_failed: way_back != WayBack::Went,
        failed,
    }
}

/// Returns the texts that tell where the photo `file`, copied or moved (`transfer`) to `to`, and
/// its sidecars are after the recovery of `after_failure`. `way_back` is the error of its way
/// back when it did not go back, `not_back` each sidecar that followed and could not be taken
/// back with the error, `failed` each sidecar that could not follow, and `left_behind` the texts
/// of the sidecars that were copied or left as links and stay at their old names too. The window
/// shows the first text, so a sidecar apart from its photo comes first, and the photo is then not
/// said to be with its sidecar.
pub(crate) fn told_after_failure(
    (file, to, transfer): (&Path, &Path, Transfer),
    way_back: Option<&std::io::Error>,
    not_back: &[(&Path, &Path, std::io::Error)],
    failed: &[SidecarFailed],
    left_behind: Vec<ShownText>,
) -> Vec<ShownText> {
    let file_name = escaped_name(file);
    let Some(error) = way_back else {
        let mut told: Vec<ShownText> = (not_back.iter())
            .map(|(side, at, e)| {
                let (side, at) = (escaped_name(side), escaped_name(at));
                tf!(
                    "{file} went back, but its sidecar {side} could not ({e}), so the sidecar is at {at}",
                    file = file_name,
                    side,
                    e,
                    at
                )
            })
            .collect();
        let is_whole = told.is_empty() && failed.iter().all(|f| f.is_beside);
        told.extend(failed.iter().map(|f| {
            let side = escaped_name(f.at);
            match is_whole {
                true => tf!(
                    "{side}: {e}, so {file} stays where it was, with its sidecar",
                    side,
                    e = f.error,
                    file = file_name
                ),
                false => tf!("{name}: {e}", name = side, e = f.error),
            }
        }));
        return told;
    };
    let to = escaped_name(to);
    (failed.iter().filter(|f| !f.is_beside))
        .map(|f| {
            // A move that may have been done and could not be finished may have left the
            // sidecar at either name, or lost it on the way.
            let is_in_doubt =
                transfer == Transfer::Move && f.failed == StepFailed::MayHaveBeenDone;
            let (side, at) = (escaped_name(f.side), escaped_name(f.at));
            match is_in_doubt {
                true => tf!(
                    "{side} could not follow {file} ({e}), and {file} could not go back ({error}), so the file is at {to}, and this sidecar may be at {side} or at {at}, or at neither; check both names",
                    side,
                    file = file_name,
                    e = f.error,
                    error,
                    to,
                    at
                ),
                false => tf!(
                    "{side} could not follow {file} ({e}), and {file} could not go back ({error}), so the file is at {to} and this sidecar at {side}",
                    side,
                    file = file_name,
                    e = f.error,
                    error,
                    to
                ),
            }
        })
        .chain(left_behind)
        .collect()
}

/// Counts the RAW files of each name stem among `paths`. Lightroom's sidecar of a stem belongs to
/// neither of two RAW files, so while a job has another of them yet to come, it does not know
/// whether the sidecar leaves (`is_another_of_its_stem_to_come`).
pub(crate) fn raw_files_by_stem<'a>(
    paths: impl Iterator<Item = &'a PathBuf>,
) -> HashMap<(PathBuf, String), usize> {
    let mut to_come: HashMap<(PathBuf, String), usize> = HashMap::new();
    for (dir, stem) in paths.filter_map(|p| xmp::adobe_stem(p)) {
        *to_come.entry((dir.to_owned(), stem)).or_default() += 1;
    }
    to_come
}

/// Counts `path` as reached in `to_come`, from `raw_files_by_stem`. Returns whether another RAW
/// file of its name stem is still to come. The file then takes only its own sidecar, and the
/// last of them takes the stem's, once the job knows which of them went.
pub(crate) fn is_another_of_its_stem_to_come(
    path: &Path,
    to_come: &mut HashMap<(PathBuf, String), usize>,
) -> bool {
    let stem = xmp::adobe_stem(path).map(|(dir, stem)| (dir.to_owned(), stem));
    stem.and_then(|stem| to_come.get_mut(&stem))
        .is_some_and(|n| {
            *n = n.saturating_sub(1);
            *n > 0
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use FileIs::{AtNewName, Back};
    use StepFailed::{MayHaveBeenDone, SurelyNot};
    use Transfer::{Copy, Move};

    /// Each row: a sidecar that is a link or not, its photo copied or moved, how the sidecar's
    /// step failed, and then its step and what is done after the failure.
    /// Risk: a sidecar left at its old name without a word, or one whose lost answer is hidden
    /// by a copy.
    #[test]
    fn a_sidecar_follows_or_is_copied_or_left_as_before() {
        use AfterSidecarStep::{CopiedInstead, CouldNotFollow, LinkLeftBehind};
        use SidecarStep::{LinkMoved, Put};
        let rows = [
            (false, Move, SurelyNot, Put(Move), CopiedInstead),
            (false, Move, MayHaveBeenDone, Put(Move), CouldNotFollow),
            (false, Copy, SurelyNot, Put(Copy), CouldNotFollow),
            (false, Copy, MayHaveBeenDone, Put(Copy), CouldNotFollow),
            (true, Move, SurelyNot, LinkMoved, LinkLeftBehind),
            (true, Move, MayHaveBeenDone, LinkMoved, CouldNotFollow),
        ];
        for (is_link, transfer, failed, step, after) in rows {
            let row = (is_link, transfer, failed);
            assert_eq!(sidecar_step(is_link, transfer), step, "{row:?}");
            let decided = after_sidecar_step_failed(step, transfer, failed);
            assert_eq!(decided, after, "{row:?}");
        }
        // A link is no sidecar to copy, so it stays with the original of a copy, untold.
        assert_eq!(sidecar_step(true, Copy), SidecarStep::LinkStays);
    }

    /// Each row: the photo copied or moved, how its way back went, how each sidecar that could
    /// not follow failed, and then where the photo counts as being and what is done with each
    /// sidecar that failed. The sidecars that followed go back, and the log keeps the way back,
    /// as the way back went or failed.
    /// Risk: after a failure, a photo counted at the wrong name, or a sidecar finished toward
    /// the name away from its photo.
    #[test]
    fn after_a_sidecar_failed_the_recovery_is_as_before() {
        use SidecarAfter::{FinishedToward, Stays};
        let stays = |is_beside| Stays { is_beside };
        type Row = (
            Transfer,
            WayBack,
            &'static [StepFailed],
            FileIs,
            Vec<SidecarAfter>,
        );
        let rows: [Row; 8] = [
            (Move, WayBack::Went, &[SurelyNot], Back, vec![stays(true)]),
            (
                Move,
                WayBack::Went,
                &[MayHaveBeenDone],
                Back,
                vec![FinishedToward(Back)],
            ),
            (
                Move,
                WayBack::Refused,
                &[SurelyNot],
                AtNewName,
                vec![stays(false)],
            ),
            (
                Move,
                WayBack::Refused,
                &[MayHaveBeenDone, SurelyNot],
                AtNewName,
                vec![FinishedToward(AtNewName), stays(false)],
            ),
            // The photo counts as back, and its sidecar is finished toward its new name.
            (
                Move,
                WayBack::MayHaveBeenDone,
                &[MayHaveBeenDone, SurelyNot],
                Back,
                vec![FinishedToward(AtNewName), stays(false)],
            ),
            (
                Copy,
                WayBack::Went,
                &[MayHaveBeenDone],
                Back,
                vec![stays(true)],
            ),
            (
                Copy,
                WayBack::Refused,
                &[SurelyNot],
                AtNewName,
                vec![stays(false)],
            ),
            (
                Copy,
                WayBack::MayHaveBeenDone,
                &[SurelyNot],
                Back,
                vec![stays(false)],
            ),
        ];
        for (transfer, way_back, failed, file_is, after) in rows {
            let recovery = after_failure(transfer, way_back, failed);
            let went = way_back == WayBack::Went;
            let expected = Recovery {
                file_is,
                followed_go_back: went,
                notes_the_way_back_failed: !went,
                failed: after,
            };
            assert_eq!(recovery, expected, "{transfer:?} {way_back:?} {failed:?}");
        }
    }

    /// The contract on values of a photo whose sidecar could not follow, for each way back that
    /// tells where the photo is: once the recovery is done, every sidecar that could not follow
    /// is beside the photo, or a text names it. A photo that went back with all its sidecars is
    /// said to be with its sidecar. One that did not go back counts as at its new name, and the
    /// log keeps its way back. Each finished step is tried both ways, as one that reached the
    /// name beside the photo and one that did not.
    /// Risk: a sidecar left apart from its photo without a word.
    #[test]
    fn after_a_failure_each_sidecar_is_beside_its_photo_or_told() {
        let (file, to) = (Path::new("/o/a.jpg"), Path::new("/n/a.jpg"));
        let (side, at) = (Path::new("/o/a.jpg.xmp"), Path::new("/n/a.jpg.xmp"));
        let error = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let kinds = [SurelyNot, MayHaveBeenDone];
        let cases = kinds.iter().flat_map(|f| [(*f, true), (*f, false)]);
        let names = |text: &ShownText, path: &Path| text.contains(&*escaped_name(path));
        for (transfer, way_back) in [Move, Copy].into_iter().flat_map(|transfer| {
            [WayBack::Went, WayBack::Refused].map(|way_back| (transfer, way_back))
        }) {
            for (failed, finished) in cases.clone() {
                let recovery = after_failure(transfer, way_back, &[failed]);
                let is_beside = match recovery.failed[..] {
                    [SidecarAfter::Stays { is_beside }] => is_beside,
                    [SidecarAfter::FinishedToward(toward)] => {
                        assert_eq!(toward, recovery.file_is);
                        finished
                    }
                    _ => panic!("{recovery:?}"),
                };
                let seen = SidecarFailed {
                    side,
                    at,
                    error: &error,
                    failed,
                    is_beside,
                };
                let way_back_error = (way_back != WayBack::Went).then_some(&error);
                let how = (file, to, transfer);
                let told = told_after_failure(how, way_back_error, &[], &[seen], Vec::new());
                let row = format!("{transfer:?} {way_back:?} {failed:?} {finished}: {told:?}");
                let is_told = told.iter().any(|t| names(t, side) || names(t, at));
                assert!(is_beside || is_told, "{row}");
                match way_back {
                    WayBack::Went => {
                        assert_eq!(recovery.file_is, Back, "{row}");
                        let whole = told.iter().all(|t| t.contains("with its sidecar"));
                        assert_eq!(whole, is_beside, "{row}");
                    }
                    WayBack::Refused | WayBack::MayHaveBeenDone => {
                        assert_eq!(recovery.file_is, AtNewName, "{row}");
                        assert!(recovery.notes_the_way_back_failed, "{row}");
                    }
                }
            }
        }
    }

    /// The RAW files of one name stem that a Move takes: the first of two counts no file as
    /// leaving, so that Adobe's sidecar of the stem waits for the last, and a file that stays no
    /// longer counts as leaving. A Copy counts none.
    /// Risk: Adobe's sidecar of a stem leaves with one RAW file while another stays, or stays
    /// behind when both went.
    #[test]
    fn adobes_sidecar_of_a_stem_waits_for_the_last_of_its_raw_files() {
        let paths = ["/d/a.cr2", "/d/a.nef", "/d/b.cr2"].map(PathBuf::from);
        let mut leaving = Leaving::new(&paths, Move);
        assert!(leaving.reached(&paths[0]).is_empty());
        assert_eq!(leaving.reached(&paths[1]).len(), 3);
        leaving.stays(&paths[0]);
        let left = leaving.reached(&paths[2]);
        assert!(
            !left.contains(&paths[0]) && left.contains(&paths[1]),
            "{left:?}"
        );
        let mut copying = Leaving::new(&paths, Copy);
        assert!(copying.reached(&paths[1]).is_empty());
    }
}
