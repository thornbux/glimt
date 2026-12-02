//! What a Move, a Copy and the Undo of a Move decide for each photo and its sidecars, as pure
//! functions without I/O. The part that carries them out (transfer_steps.rs, and `xmp::follow`)
//! looks at the disk, gives what it saw here as values, and does the steps that come back
//! through file_io. So each decision is tested on values, without a disk.
//!
//! A photo is looked at twice, under its sidecar lock when it is moved (a copy takes no lock, as
//! its photo stays). Right before its step, its name and its new one are looked at. Right after its
//! step, its sidecars are found (`xmp::sidecars_moving_with`), and each gets its step here
//! (`sidecar_step`). A copy's photo is held to the one picked when it is opened, and looked at
//! again once its sidecars are copied by their names (#347). The sidecars are found after the
//! photo's step, as before this plan, and not when the photo is looked at. So a sidecar that
//! another program writes while a large photo is copied to another disk still goes with it. And
//! Adobe's rule of a name stem, which tells a RAW file on a camera card by who it is
//! (`xmp::adobe_sidecars_of`), sees the photo gone from its old name, as it sees every photo that
//! went.

use crate::files::file_io::{FileFingerprint, StepLeft, Transfer};
use crate::metadata::xmp;
use crate::support::format::{Shown, ShownText, escaped_name};
use crate::support::lang::tr;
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

/// Why a photo stays at its old name, before or at its own step.
#[derive(Debug)]
pub(crate) enum Stayed {
    /// The name holds another file than the one picked, as the look's error says.
    NotAsPicked(std::io::Error),
    /// Another file has taken the place of the one that a Move put there, which its Undo was to
    /// take back.
    Replaced,
    /// A file is in the way at this name (`file_ops::name_in_the_way`).
    NameInTheWay(PathBuf),
    /// The photo's step failed with this error.
    StepFailed(std::io::Error),
    /// The user's Stop cut the photo's step short, which the job tells as its stop.
    Stopped,
}

/// What became of one photo of a Move, a Copy or the Undo of a Move.
#[derive(Debug)]
pub(crate) enum PhotoOutcome {
    /// It is at its new name, with each sidecar that could follow it. The texts tell those that
    /// could not.
    AtNewName(Vec<ShownText>),
    /// It went back to its old name, as a sidecar could not follow it, with the texts to tell
    /// and its fingerprint there, which the Undo of a Move keeps. It is `None` when no look
    /// found one, and for a Move or a Copy, which makes no look, as they do not read it.
    WentBack(Vec<ShownText>, Option<FileFingerprint>),
    /// It stayed at its old name, before or at its own step.
    Stayed(Stayed),
    /// The work on it broke (a panic), and sure looks at both of its names found it as this
    /// says (`file_io::where_a_step_left_the_file`).
    Broke(StepLeft),
}

impl PhotoOutcome {
    /// Returns whether a Move or a Copy (`transfer`) counts the photo as at its new name, so
    /// that its marks follow it and the Undo of the Move brings it back. A photo whose work broke
    /// counts so only after a move that sure looks found at its new name alone.
    pub(crate) fn is_put(&self, transfer: Transfer) -> bool {
        match self {
            PhotoOutcome::AtNewName(_) => true,
            PhotoOutcome::Broke(left) => transfer == Transfer::Move && *left == StepLeft::AtNewName,
            PhotoOutcome::WentBack(..) | PhotoOutcome::Stayed(_) => false,
        }
    }

    /// Returns what the Undo of a Move does with the photo, which the Move left with the
    /// fingerprint `at_move`. A photo that went back to its sidecars stays in the Undo with the
    /// fingerprint it has now. A look at it that failed is no answer that it is gone, so it then
    /// keeps `at_move`, which a file moved back and forth keeps. A photo whose way was refused
    /// stays with `at_move`, and one whose place another file has taken is let go, as no later
    /// Undo can take it back.
    pub(crate) fn in_the_undo(&self, at_move: FileFingerprint) -> InTheUndo {
        match self {
            PhotoOutcome::AtNewName(_) | PhotoOutcome::Broke(StepLeft::AtNewName) => {
                InTheUndo::MovedBack
            }
            PhotoOutcome::WentBack(_, now) => InTheUndo::Kept(now.unwrap_or(at_move)),
            PhotoOutcome::Stayed(Stayed::NotAsPicked(_) | Stayed::Replaced) => InTheUndo::Dropped,
            PhotoOutcome::Stayed(
                Stayed::NameInTheWay(_) | Stayed::StepFailed(_) | Stayed::Stopped,
            )
            | PhotoOutcome::Broke(StepLeft::AtOldName | StepLeft::CannotTell) => {
                InTheUndo::Kept(at_move)
            }
        }
    }

    /// Returns the texts that tell what became of the photo at `from` that was to go to `to`. A
    /// Stop is told by the job, not here.
    pub(crate) fn told(self, from: &Path, to: &Path) -> Vec<ShownText> {
        let at =
            |name: &Path, e: &dyn Shown| vec![tf!("{name}: {e}", name = escaped_name(name), e)];
        match self {
            PhotoOutcome::AtNewName(told) | PhotoOutcome::WentBack(told, _) => told,
            PhotoOutcome::Stayed(Stayed::NotAsPicked(e)) => at(from, &e),
            PhotoOutcome::Stayed(Stayed::Replaced) => {
                at(from, &tr("another file has taken its place"))
            }
            PhotoOutcome::Stayed(Stayed::NameInTheWay(name)) => {
                let e = std::io::Error::from(std::io::ErrorKind::AlreadyExists);
                at(&name, &e)
            }
            PhotoOutcome::Stayed(Stayed::StepFailed(e)) => at(to, &e),
            PhotoOutcome::Stayed(Stayed::Stopped) => Vec::new(),
            PhotoOutcome::Broke(_) => at(from, &crate::files::file_ops::broke_here()),
        }
    }
}

/// What the Undo of a Move does with one of its photos after its way back
/// (`PhotoOutcome::in_the_undo`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum InTheUndo {
    /// The photo was moved back, so the Undo lets go of it.
    MovedBack,
    /// The photo stays in the Undo, to be undone again, with this fingerprint.
    Kept(FileFingerprint),
    /// Another file has taken the photo's place, so the Undo lets go of it.
    Dropped,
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
    /// A sidecar is copied or moved as its photo was (`file_io::copy_never_over`,
    /// `move_never_over`).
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

/// How a photo's way back went after one of its sidecars could not follow it, with the error of
/// a way back that failed.
#[derive(Clone, Copy, Debug)]
pub(crate) enum WayBack<'a> {
    /// The photo is back at its old name.
    Went,
    /// The file system answered that the photo did not go back, so it is at its new name.
    Refused(&'a std::io::Error),
    /// A share may have taken the photo back and lost its answer, or a look before the way back
    /// failed so, and the photo may be at either name.
    MayHaveBeenDone(&'a std::io::Error),
}

/// What is done with a photo whose sidecar could not follow it, after its way back
/// (`after_failure`).
#[derive(Debug, PartialEq)]
pub(crate) struct Recovery {
    /// Where the photo counts as being, for its marks and its Undo.
    pub(crate) file_is: FileIs,
    /// What is done with the sidecars that followed the photo.
    pub(crate) followed: FollowedAfter,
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

/// What is done with the sidecars that followed a photo, once the photo's way back went as it
/// went, after another of its sidecars could not follow it (`after_failure`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum FollowedAfter {
    /// They go back with the photo, last first.
    GoBack,
    /// They stay at their new names, with the photo, which surely did not go back.
    StayWithThePhoto,
    /// They stay at their new names, as the photo may be at either of its names, and each is
    /// told with both of the photo's names.
    StayAndAreTold,
}

/// A sidecar that could not follow its photo, or that followed it and could not go back with it,
/// as `told_after_failure` tells it: its old name, its new name, the error of the step that
/// failed, and how that step ended.
pub(crate) struct SidecarFailed<'a> {
    pub(crate) side: &'a Path,
    pub(crate) at: &'a Path,
    pub(crate) error: &'a std::io::Error,
    pub(crate) failed: StepFailed,
    /// Whether it is surely beside its photo once the recovery was done.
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
/// sidecar whose step may have been done is finished toward the photo's name: its old name when
/// the photo went back, and its new name when the photo surely did not. A photo whose way back
/// may have been done counts as back, so that its marks stay at its old name, and its step in
/// the log keeps the log for the next start, which finds where it is. Its sidecars stay where
/// their steps left them, as neither name is surely the photo's, and are told with both of the
/// photo's names. Before, they were finished toward its new name, so that a photo back at its
/// old name could end apart from its sidecar, without a word. The sidecars that followed go back
/// with a photo that went back, stay with one that surely did not, and stay at their new names,
/// told, beside one whose way back may have been done. Before, those were told nowhere.
pub(crate) fn after_failure(
    transfer: Transfer,
    way_back: WayBack,
    failed: &[StepFailed],
) -> Recovery {
    let went = matches!(way_back, WayBack::Went);
    let (file_is, toward) = match way_back {
        WayBack::Went => (FileIs::Back, Some(FileIs::Back)),
        WayBack::Refused(_) => (FileIs::AtNewName, Some(FileIs::AtNewName)),
        WayBack::MayHaveBeenDone(_) => (FileIs::Back, None),
    };
    let failed = (failed.iter())
        .map(|failed| match (transfer, failed, toward) {
            (Transfer::Move, StepFailed::MayHaveBeenDone, Some(toward)) => {
                SidecarAfter::FinishedToward(toward)
            }
            (Transfer::Move, StepFailed::SurelyNot, Some(toward)) => SidecarAfter::Stays {
                is_beside: toward == FileIs::Back,
            },
            (Transfer::Copy, _, _) | (_, _, None) => SidecarAfter::Stays { is_beside: went },
        })
        .collect();
    let followed = match way_back {
        WayBack::Went => FollowedAfter::GoBack,
        WayBack::Refused(_) => FollowedAfter::StayWithThePhoto,
        WayBack::MayHaveBeenDone(_) => FollowedAfter::StayAndAreTold,
    };
    Recovery {
        file_is,
        followed,
        notes_the_way_back_failed: !went,
        failed,
    }
}

/// Returns what is done with a sidecar that followed its photo, copied or moved as `went` says,
/// when its way back with the photo failed as `failed` says. A move that may have been done may
/// have left it under both names or at its old one, so it is finished toward its old name,
/// beside the photo, which went back, as a sidecar that could not follow is. Before, it was told
/// as being at its new name, where it may not be. Any other stays where its step left it, at its
/// new name.
pub(crate) fn after_way_back_failed(went: Transfer, failed: StepFailed) -> SidecarAfter {
    match (went, failed) {
        (Transfer::Move, StepFailed::MayHaveBeenDone) => SidecarAfter::FinishedToward(FileIs::Back),
        _ => SidecarAfter::Stays { is_beside: false },
    }
}

/// Returns the texts that tell where the photo `file`, copied or moved (`transfer`) to `to`, and
/// its sidecars are after the recovery of `after_failure`, its way back gone as `way_back` says.
/// `not_back` is each sidecar that followed and could not be taken back, `failed` each sidecar
/// that could not follow, `followed` each that followed, by its old and new name, and
/// `left_behind` the texts of the sidecars that were copied or left as links and stay at their
/// old names too. Every name that may hold a sidecar apart from its photo is told, and when the
/// photo's way back may have been done, both of the photo's names too. The window shows the first
/// text, so a sidecar apart from its photo comes first, and the photo is then not said to be
/// with its sidecar.
pub(crate) fn told_after_failure(
    (file, to, transfer): (&Path, &Path, Transfer),
    way_back: WayBack,
    (not_back, failed, followed): (&[SidecarFailed], &[SidecarFailed], &[(&Path, &Path)]),
    left_behind: Vec<ShownText>,
) -> Vec<ShownText> {
    let file_name = escaped_name(file);
    let error = match way_back {
        WayBack::Went => return told_after_going_back(&file_name, not_back, failed),
        WayBack::Refused(error) | WayBack::MayHaveBeenDone(error) => error,
    };
    let to = escaped_name(to);
    // A sidecar that followed a photo whose way back may have been done stays at its new name,
    // and the photo may be at either of its names.
    let followed = (followed.iter()).filter(|_| matches!(way_back, WayBack::MayHaveBeenDone(_)));
    let followed: Vec<ShownText> = followed
        .map(|(side, at)| {
            tf!(
                "{side} followed {file} to {at}, but whether {file} went back is not known ({error}), so the file may be at {file} or at {to}, and this sidecar is at {at}; check both names",
                side = escaped_name(side),
                file = file_name,
                at = escaped_name(at),
                error,
                to
            )
        })
        .collect();
    (failed.iter().filter(|f| !f.is_beside))
        .map(|f| {
            // A move that may have been done and could not be finished may have left the
            // sidecar at either name, or lost it on the way.
            let is_in_doubt =
                transfer == Transfer::Move && f.failed == StepFailed::MayHaveBeenDone;
            let (side, at) = (escaped_name(f.side), escaped_name(f.at));
            match (way_back, is_in_doubt) {
                // A photo whose way back may have been done may be at either name, and is told
                // at both, with its sidecar where its failed step left it.
                (WayBack::MayHaveBeenDone(_), true) => tf!(
                    "{side} could not follow {file} ({e}), and whether {file} went back is not known ({error}), so the file may be at {file} or at {to}, and this sidecar at {side} or at {at}, or at neither; check both names",
                    side,
                    file = file_name,
                    e = f.error,
                    error,
                    to,
                    at
                ),
                (WayBack::MayHaveBeenDone(_), false) => tf!(
                    "{side} could not follow {file} ({e}), and whether {file} went back is not known ({error}), so the file may be at {file} or at {to}, and this sidecar is at {side}; check both names",
                    side,
                    file = file_name,
                    e = f.error,
                    error,
                    to
                ),
                (WayBack::Refused(_) | WayBack::Went, true) => tf!(
                    "{side} could not follow {file} ({e}), and {file} could not go back ({error}), so the file is at {to}, and this sidecar may be at {side} or at {at}, or at neither; check both names",
                    side,
                    file = file_name,
                    e = f.error,
                    error,
                    to,
                    at
                ),
                (WayBack::Refused(_) | WayBack::Went, false) => tf!(
                    "{side} could not follow {file} ({e}), and {file} could not go back ({error}), so the file is at {to} and this sidecar at {side}",
                    side,
                    file = file_name,
                    e = f.error,
                    error,
                    to
                ),
            }
        })
        .chain(followed)
        .chain(left_behind)
        .collect()
}

/// Returns the text that tells why the copy at `to` of the photo `file` went back with its
/// sidecars, or could not, its way back gone as `way_back` says: the name `file` holds another
/// file since the copy opened it, as `changed` says, so the sidecars copied by their names may be
/// that file's (#347).
pub(crate) fn told_when_not_the_file_copied(
    (file, to): (&Path, &Path),
    way_back: WayBack,
    changed: &std::io::Error,
) -> ShownText {
    let (file, to) = (escaped_name(file), escaped_name(to));
    match way_back {
        WayBack::Went => tf!(
            "{file} is not the file copied any more ({e}), so its copy {to} was taken back with the copy's sidecars",
            file,
            e = changed,
            to
        ),
        WayBack::Refused(error) | WayBack::MayHaveBeenDone(error) => tf!(
            "{file} is not the file copied any more ({e}), and its copy {to} could not be taken back ({error}), so check that the copy's sidecars are its own",
            file,
            e = changed,
            to,
            error
        ),
    }
}

/// Returns the texts that tell where the sidecars of the photo `file_name` are, once it went
/// back after one of them could not follow it: each sidecar that followed and could not be taken
/// back (`not_back`), and each that could not follow (`failed`). Only when every sidecar is
/// beside the photo is the photo said to be with its sidecar. A sidecar whose step may have been
/// done and that is not surely beside the photo now may be at either of its names, and is told
/// at both. Before, it was told at its new name alone.
fn told_after_going_back(
    file_name: &ShownText,
    not_back: &[SidecarFailed],
    failed: &[SidecarFailed],
) -> Vec<ShownText> {
    let in_doubt = |f: &SidecarFailed| {
        tf!(
            "{file} went back, but where its sidecar is is not known ({e}): it may be at {side} or at {at}, or at neither; check both names",
            file = file_name,
            e = f.error,
            side = escaped_name(f.side),
            at = escaped_name(f.at)
        )
    };
    let mut told: Vec<ShownText> = (not_back.iter().filter(|f| !f.is_beside))
        .map(|f| match f.failed {
            StepFailed::MayHaveBeenDone => in_doubt(f),
            StepFailed::SurelyNot => tf!(
                "{file} went back, but its sidecar {side} could not ({e}), so the sidecar is at {at}",
                file = file_name,
                side = escaped_name(f.side),
                e = f.error,
                at = escaped_name(f.at)
            ),
        })
        .collect();
    let is_whole = told.is_empty() && failed.iter().all(|f| f.is_beside);
    told.extend(failed.iter().map(|f| match (is_whole, f.is_beside) {
        (true, _) => tf!(
            "{side}: {e}, so {file} stays where it was, with its sidecar",
            side = escaped_name(f.at),
            e = f.error,
            file = file_name
        ),
        (false, true) => tf!("{name}: {e}", name = escaped_name(f.at), e = f.error),
        (false, false) => in_doubt(f),
    }));
    told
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
    /// the name away from its photo or toward a name the photo may not have.
    #[test]
    fn what_is_done_after_a_sidecar_could_not_follow() {
        use SidecarAfter::{FinishedToward, Stays};
        let stays = |is_beside| Stays { is_beside };
        let error = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let (refused, in_doubt) = (WayBack::Refused(&error), WayBack::MayHaveBeenDone(&error));
        type Row<'a> = (
            Transfer,
            WayBack<'a>,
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
            (Move, refused, &[SurelyNot], AtNewName, vec![stays(false)]),
            (
                Move,
                refused,
                &[MayHaveBeenDone, SurelyNot],
                AtNewName,
                vec![FinishedToward(AtNewName), stays(false)],
            ),
            // The photo counts as back, but it may be at either name, so no sidecar is finished
            // toward one of them. Before, its sidecar was finished toward its new name.
            (
                Move,
                in_doubt,
                &[MayHaveBeenDone, SurelyNot],
                Back,
                vec![stays(false), stays(false)],
            ),
            (
                Copy,
                WayBack::Went,
                &[MayHaveBeenDone],
                Back,
                vec![stays(true)],
            ),
            (Copy, refused, &[SurelyNot], AtNewName, vec![stays(false)]),
            (Copy, in_doubt, &[SurelyNot], Back, vec![stays(false)]),
        ];
        for (transfer, way_back, failed, file_is, after) in rows {
            let recovery = after_failure(transfer, way_back, failed);
            let went = matches!(way_back, WayBack::Went);
            let followed = match way_back {
                WayBack::Went => FollowedAfter::GoBack,
                WayBack::Refused(_) => FollowedAfter::StayWithThePhoto,
                WayBack::MayHaveBeenDone(_) => FollowedAfter::StayAndAreTold,
            };
            let expected = Recovery {
                file_is,
                followed,
                notes_the_way_back_failed: !went,
                failed: after,
            };
            assert_eq!(recovery, expected, "{transfer:?} {way_back:?} {failed:?}");
        }
        // A sidecar that followed and whose way back may have been done is finished beside the
        // photo, when it was moved. Any other stays at its new name.
        assert_eq!(
            after_way_back_failed(Move, MayHaveBeenDone),
            FinishedToward(Back)
        );
        for (went, failed) in [
            (Move, SurelyNot),
            (Copy, SurelyNot),
            (Copy, MayHaveBeenDone),
        ] {
            assert_eq!(
                after_way_back_failed(went, failed),
                stays(false),
                "{went:?}"
            );
        }
    }

    /// The contract on values of a photo whose sidecar could not follow: once the recovery is
    /// done, every sidecar of the photo, one that could not follow and one that followed, is
    /// surely beside the photo, or a text names every name it may be at, and both of the photo's
    /// names when the photo's own place is not known. Where the photo and each sidecar are is
    /// worked out here from what happened (how the way back and each step went, and whether a
    /// finished step reached its name), not taken from what the plan says of them. A photo that
    /// went back with all its sidecars is said to be with its sidecar. One that surely did not go
    /// back counts as at its new name, and the log keeps its way back. One whose way back may
    /// have been done counts as back, and the log keeps its way back, and no sidecar of it is
    /// finished toward one of its names. Before, a sidecar that followed was told nowhere when
    /// the photo's way back may have been done, and one whose own way back may have been done
    /// was told at its new name alone, as was one that could not follow and whose step could not
    /// be finished beside the photo that went back.
    /// Risk: a sidecar left apart from its photo without a word, also when the photo's own place
    /// is not known.
    #[test]
    fn after_a_failure_each_sidecar_is_beside_its_photo_or_told() {
        /// A name of the photo or of a sidecar: its old one or its new one.
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Name {
            Old,
            New,
        }
        let name_of = |file_is: FileIs| match file_is {
            Back => Name::Old,
            AtNewName => Name::New,
        };
        let (file, to) = (Path::new("/o/a.jpg"), Path::new("/n/a.jpg"));
        let (side, at) = (Path::new("/o/s.xmp"), Path::new("/n/s.xmp"));
        let (followed_side, followed_at) = (Path::new("/o/f.xmp"), Path::new("/n/f.xmp"));
        let error = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let names = |text: &ShownText, path: &Path| text.contains(&*escaped_name(path));
        let way_backs = [
            WayBack::Went,
            WayBack::Refused(&error),
            WayBack::MayHaveBeenDone(&error),
        ];
        // How the way back of the sidecar that followed went: `None` when it went.
        let followed_ways = [None, Some(SurelyNot), Some(MayHaveBeenDone)];
        let rows = [Move, Copy]
            .into_iter()
            .flat_map(|t| way_backs.map(|w| (t, w)));
        for (transfer, way_back) in rows {
            let photo = match way_back {
                WayBack::Went => Some(Name::Old),
                WayBack::Refused(_) => Some(Name::New),
                WayBack::MayHaveBeenDone(_) => None,
            };
            let ways = [SurelyNot, MayHaveBeenDone].into_iter();
            let ways = ways.flat_map(|f| followed_ways.map(|w| (f, w)));
            for ((failed, followed_way), finished) in ways.flat_map(|w| [(w, true), (w, false)]) {
                let recovery = after_failure(transfer, way_back, &[failed]);
                // Where a step that is finished toward a name leaves its sidecar.
                let finish = |toward: FileIs| match finished {
                    true => vec![name_of(toward)],
                    false => vec![Name::Old, Name::New],
                };
                // The sidecar that could not follow: a move that may have been done may have
                // left it at either name, and the recovery may finish it.
                let failed_at = match (transfer, failed) {
                    (Move, MayHaveBeenDone) => vec![Name::Old, Name::New],
                    _ => vec![Name::Old],
                };
                let (failed_at, failed_is_beside) = match recovery.failed[..] {
                    [SidecarAfter::Stays { is_beside }] => (failed_at, is_beside),
                    [SidecarAfter::FinishedToward(toward)] => {
                        assert_eq!(toward, recovery.file_is, "{way_back:?} {recovery:?}");
                        (finish(toward), finished)
                    }
                    _ => panic!("{recovery:?}"),
                };
                // The sidecar that followed is at its new name, and goes back with the photo.
                let goes_back = recovery.followed == FollowedAfter::GoBack;
                let (followed_at_names, not_back) = match (goes_back, followed_way) {
                    (false, _) => (vec![Name::New], None),
                    (true, None) => (vec![Name::Old], None),
                    // A move back that may have been done may have left it at either name.
                    (true, Some(how)) => {
                        let at_names = match (transfer, how) {
                            (Move, MayHaveBeenDone) => vec![Name::Old, Name::New],
                            _ => vec![Name::New],
                        };
                        match after_way_back_failed(transfer, how) {
                            SidecarAfter::Stays { is_beside } => (at_names, Some((how, is_beside))),
                            SidecarAfter::FinishedToward(toward) => {
                                (finish(toward), Some((how, finished)))
                            }
                        }
                    }
                };
                let seen = SidecarFailed {
                    side,
                    at,
                    error: &error,
                    failed,
                    is_beside: failed_is_beside,
                };
                let not_back: Vec<SidecarFailed> = (not_back.into_iter())
                    .map(|(how, is_beside)| SidecarFailed {
                        side: followed_side,
                        at: followed_at,
                        error: &error,
                        failed: how,
                        is_beside,
                    })
                    .collect();
                let how = (file, to, transfer);
                let lists = (
                    &not_back[..],
                    &[seen][..],
                    &[(followed_side, followed_at)][..],
                );
                let told = told_after_failure(how, way_back, lists, Vec::new());
                let row = format!(
                    "{transfer:?} {way_back:?} {failed:?} {followed_way:?} {finished}: {told:?}"
                );
                // Each sidecar is surely beside the photo, or a text names every name it may
                // be at, and both of the photo's names when its place is not known.
                let is_beside = |at_names: &[Name]| photo.is_some_and(|p| at_names == [p]);
                let sidecars = [
                    (&failed_at, side, at),
                    (&followed_at_names, followed_side, followed_at),
                ];
                for (at_names, old, new) in sidecars {
                    let path = |n: &Name| match n {
                        Name::Old => old,
                        Name::New => new,
                    };
                    let mut places: Vec<&Path> = at_names.iter().map(path).collect();
                    if photo.is_none() {
                        places.extend([file, to]);
                    }
                    let is_told = told.iter().any(|t| places.iter().all(|p| names(t, p)));
                    assert!(is_beside(at_names) || is_told, "{at_names:?} {row}");
                }
                match way_back {
                    WayBack::Went => {
                        assert_eq!(recovery.file_is, Back, "{row}");
                        let whole = told.iter().all(|t| t.contains("with its sidecar"));
                        let all_beside = is_beside(&failed_at) && is_beside(&followed_at_names);
                        assert_eq!(whole, all_beside, "{row}");
                    }
                    WayBack::Refused(_) => {
                        assert_eq!(recovery.file_is, AtNewName, "{row}");
                        assert!(recovery.notes_the_way_back_failed, "{row}");
                    }
                    WayBack::MayHaveBeenDone(_) => {
                        assert_eq!(recovery.file_is, Back, "{row}");
                        assert!(recovery.notes_the_way_back_failed, "{row}");
                    }
                }
            }
        }
    }

    /// Each outcome of a photo, whether a Move and a Copy count it as at its new name, what the
    /// Undo of a Move does with it, and whether it is told. The Undo lets go of exactly the
    /// photos that a Move counts as moved, and every photo that stays is told, unless Stop
    /// stopped it.
    /// Risk: a photo's marks follow it to a name where it is not, its Undo is lost or kept with
    /// the wrong fingerprint, or it stays without a word.
    #[test]
    fn each_photo_is_counted_and_told_by_what_became_of_it() {
        use InTheUndo::{Dropped, Kept, MovedBack};
        use PhotoOutcome::{AtNewName as PutThere, Broke, WentBack};
        let (at_move, now) = ((Some((1, 2)), 5, (6, 0)), (Some((1, 2)), 5, (7, 0)));
        let error = || std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let told = || vec![ShownText::from("a sidecar left behind")];
        let stayed = PhotoOutcome::Stayed;
        let (from, to) = (Path::new("/o/a.jpg"), Path::new("/n/a.jpg"));
        // The outcome, counted by a Move, by a Copy, what the Undo does, and whether it is told.
        let rows: Vec<(PhotoOutcome, bool, bool, InTheUndo, bool)> = vec![
            (PutThere(Vec::new()), true, true, MovedBack, false),
            (PutThere(told()), true, true, MovedBack, true),
            (WentBack(told(), Some(now)), false, false, Kept(now), true),
            (WentBack(told(), None), false, false, Kept(at_move), true),
            (
                stayed(Stayed::NotAsPicked(error())),
                false,
                false,
                Dropped,
                true,
            ),
            (stayed(Stayed::Replaced), false, false, Dropped, true),
            (
                stayed(Stayed::NameInTheWay(to.to_owned())),
                false,
                false,
                Kept(at_move),
                true,
            ),
            (
                stayed(Stayed::StepFailed(error())),
                false,
                false,
                Kept(at_move),
                true,
            ),
            (stayed(Stayed::Stopped), false, false, Kept(at_move), false),
            (Broke(StepLeft::AtNewName), true, false, MovedBack, true),
            (
                Broke(StepLeft::AtOldName),
                false,
                false,
                Kept(at_move),
                true,
            ),
            (
                Broke(StepLeft::CannotTell),
                false,
                false,
                Kept(at_move),
                true,
            ),
        ];
        for (outcome, by_a_move, by_a_copy, undo, is_told) in rows {
            let row = format!("{outcome:?}");
            assert_eq!(outcome.is_put(Move), by_a_move, "{row}");
            assert_eq!(outcome.is_put(Copy), by_a_copy, "{row}");
            assert_eq!(outcome.in_the_undo(at_move), undo, "{row}");
            assert_eq!(undo == MovedBack, by_a_move, "{row}");
            assert_eq!(!outcome.told(from, to).is_empty(), is_told, "{row}");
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
