//! What Rename Many and its Undo decide, as pure functions without I/O. The part that carries
//! them out (rename_steps.rs) looks at the disk, gives what it found here as values, and does
//! the steps that come back, each through the plan on disk (`journal::Journal`). So each
//! decision is tested on values, without a disk.
//!
//! The order of the steps is that of every plan since Glimt 0.34, which a start reads back
//! (`middle_of_swap`, `journal::done_by_names`): each photo followed by its sidecars, and in a
//! swap first all of them to hidden names, then all of them from there, in the same order.

use crate::files::journal::MarksAtNewNames;
use crate::files::transfer_plan::StepFailed;
use crate::metadata::xmp;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};

/// The steps of a plan's two halves, as (old name, new name): those that give files their hidden
/// names, and those that take them on to their new names.
pub(crate) type Halves = (Vec<(PathBuf, PathBuf)>, Vec<(PathBuf, PathBuf)>);

/// A photo that a Rename Many renames, with its new name and the sidecars that move with it, as
/// `xmp::sidecars_moving_with` found them beside it when the renames were planned.
pub(crate) struct PhotoToRename {
    pub(crate) from: PathBuf,
    pub(crate) to: PathBuf,
    pub(crate) sidecars: Vec<(xmp::FoundSidecar, PathBuf)>,
}

/// The steps of a Rename Many and what each of them renames. Each photo comes with its
/// sidecars right after it, and when names swap, every file goes first to a hidden name of its
/// own and then on to its new name.
pub(crate) struct RenamePlan {
    /// The steps in their order, as (old name, new name).
    moves: Vec<(PathBuf, PathBuf)>,
    /// The photo whose name or sidecar each step renames.
    photos: PhotosOfSteps,
    /// The sidecar that each entry renames, as xmp found it beside its photo, and `None` for the
    /// photo itself.
    sidecars: Vec<Option<xmp::FoundSidecar>>,
}

impl RenamePlan {
    /// Plans the renames of `photos`. `is_swap` looks at the disk: given every old name, every
    /// new name and the names of the sidecars that keep theirs (Adobe's, when only the case of
    /// a RAW photo's extension changes), it answers whether the steps must go through hidden
    /// names, or the failure when a new name is another file's. `hidden_name` gives the hidden
    /// name beside a file for its entry's number. Returns the plan, or that failure.
    pub(crate) fn new<E>(
        photos: Vec<PhotoToRename>,
        is_swap: impl FnOnce(&[PathBuf], &[PathBuf], &[PathBuf]) -> Result<bool, E>,
        hidden_name: impl Fn(&Path, usize) -> PathBuf,
    ) -> Result<RenamePlan, E> {
        let (mut entries, mut photo, mut staying) = (Vec::new(), Vec::new(), Vec::new());
        let (mut sidecars, mut had_sidecar) = (Vec::new(), HashSet::new());
        for (p, file) in photos.into_iter().enumerate() {
            let own = xmp::sidecar(&file.from);
            entries.push((file.from, file.to));
            photo.push(p);
            sidecars.push(None);
            for (side, to) in file.sidecars {
                if side.path() == to {
                    staying.push(side.into_path());
                    continue;
                }
                if side.path() == own {
                    had_sidecar.insert(p);
                }
                entries.push((side.path().to_path_buf(), to));
                photo.push(p);
                sidecars.push(Some(side));
            }
        }
        let (from, to): (Vec<PathBuf>, Vec<PathBuf>) = entries.iter().cloned().unzip();
        let swap = is_swap(&from, &to, &staying)?;
        let moves: Vec<_> = match swap {
            true => (from.iter().enumerate())
                .map(|(k, f)| (f.clone(), hidden_name(f, k)))
                .chain((to.iter().enumerate()).map(|(k, t)| (hidden_name(t, k), t.clone())))
                .collect(),
            false => entries.clone(),
        };
        let photos = PhotosOfSteps {
            steps: moves.len(),
            entries,
            photo,
            had_sidecar,
            swap,
        };
        Ok(RenamePlan {
            moves,
            photos,
            sidecars,
        })
    }

    /// Returns the steps in their order, as (old name, new name).
    pub(crate) fn moves(&self) -> &[(PathBuf, PathBuf)] {
        &self.moves
    }

    /// Returns the photo whose name or sidecar each step renames.
    pub(crate) fn photos(&self) -> &PhotosOfSteps {
        &self.photos
    }

    /// Returns what step `k` is given as the proof that it may change the file at its old name
    /// (`journal::StepProof`). A photo is looked at right before its step, to be still the one
    /// picked, a sidecar is the one that xmp found beside its photo, and a step of a swap's second
    /// half takes its file from the hidden name that the plan's own step gave it.
    pub(crate) fn step_needs(&self, k: usize) -> StepNeeds<'_> {
        if self.photos.swap && k >= self.photos.entries.len() {
            return StepNeeds::HiddenName;
        }
        match &self.sidecars[k] {
            Some(found) => StepNeeds::Sidecar(found),
            None => StepNeeds::PhotosLook,
        }
    }
}

/// The photo whose name or sidecar each step of a Rename Many renames, by which its steps are
/// done and undone photo by photo. It holds no proof that a step may change a file, so a start
/// reads it back from a plan's renames alone (`of_a_read_plan`).
#[derive(Debug, PartialEq)]
pub(crate) struct PhotosOfSteps {
    /// How many steps the plan has.
    steps: usize,
    /// The old and new name of each file the steps rename, photos and sidecars, which a swap's
    /// two halves each go through. A failure is told by these names, not by a hidden one.
    entries: Vec<(PathBuf, PathBuf)>,
    /// The photo of each entry, by its number in the photos given.
    photo: Vec<usize>,
    /// The photos that had a sidecar of Glimt's when the renames were planned.
    had_sidecar: HashSet<usize>,
    /// Whether the steps go through hidden names, as a new name is an old one.
    swap: bool,
}

impl PhotosOfSteps {
    /// Returns the photos of the steps `moves` of a plan read back at a start, as `RenamePlan::new`
    /// planned them: each photo followed by its sidecars, which are told by their extension, and
    /// in a swap (`middle_of_swap`) both halves in the same order.
    pub(crate) fn of_a_read_plan(moves: &[(PathBuf, PathBuf)]) -> PhotosOfSteps {
        let swap = middle_of_swap(moves).is_some();
        let entries: Vec<(PathBuf, PathBuf)> = match swap {
            true => {
                let (first, second) = moves.split_at(moves.len() / 2);
                (first.iter().zip(second))
                    .map(|((from, _), (_, to))| (from.clone(), to.clone()))
                    .collect()
            }
            false => moves.to_vec(),
        };
        let is_sidecar = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("xmp"));
        let (mut photo, mut had_sidecar, mut own) = (Vec::new(), HashSet::new(), PathBuf::new());
        for (from, _) in &entries {
            match photo.last() {
                Some(&p) if is_sidecar(from) => {
                    if *from == own {
                        had_sidecar.insert(p);
                    }
                    photo.push(p);
                }
                last => {
                    own = xmp::sidecar(from);
                    photo.push(last.map_or(0, |p| p + 1));
                }
            }
        }
        PhotosOfSteps {
            steps: moves.len(),
            entries,
            photo,
            had_sidecar,
            swap,
        }
    }

    /// Returns the old and new name of the file that step `k` renames, a photo or a sidecar, by
    /// which a failure of the step is told.
    pub(crate) fn names_of_step(&self, k: usize) -> &(PathBuf, PathBuf) {
        &self.entries[k % self.entries.len()]
    }

    /// Returns the first and the last name of photo `p`, whose sidecars' locks its steps are done
    /// and undone under.
    pub(crate) fn names_of_photo(&self, p: usize) -> &(PathBuf, PathBuf) {
        &self.entries[self.photo.partition_point(|&q| q < p)]
    }

    /// Returns the number of the photo whose name or sidecar step `k` renames.
    pub(crate) fn photo_of_step(&self, k: usize) -> usize {
        self.photo[k % self.entries.len()]
    }

    /// Returns whether step `k` is the first of its photo's steps in a row, before which its
    /// locks are taken.
    pub(crate) fn is_first_step_of_photo(&self, k: usize) -> bool {
        k == 0 || self.photo_of_step(k - 1) != self.photo_of_step(k)
    }

    /// Returns whether photo `p` had a sidecar of Glimt's when the renames were planned.
    pub(crate) fn had_sidecar(&self, p: usize) -> bool {
        self.had_sidecar.contains(&p)
    }

    /// Returns whether step `k` renames a photo itself, not a sidecar, and one that had no
    /// sidecar of Glimt's when the renames were planned.
    pub(crate) fn is_bare_photo_step(&self, k: usize) -> bool {
        let j = k % self.entries.len();
        (j == 0 || self.photo[j - 1] != self.photo[j]) && !self.had_sidecar(self.photo[j])
    }

    /// Returns whether step `k` puts a photo under its new name, which the job counts: the
    /// photo's own step, in the later half of a swap. The sidecars do not count.
    pub(crate) fn lands_a_photo(&self, k: usize) -> bool {
        let landed = match self.swap {
            true => k.checked_sub(self.steps / 2),
            false => Some(k),
        };
        landed.is_some_and(|e| e == 0 || self.photo[e - 1] != self.photo[e])
    }

    /// Returns the first `done` steps by photo, as the undo puts them back, last first: each
    /// photo's number with the steps of it that come one after the other.
    pub(crate) fn photos_to_put_back(&self, done: usize) -> Vec<(usize, Range<usize>)> {
        let (mut end, mut photos) = (done.min(self.steps), Vec::new());
        while end > 0 {
            let p = self.photo_of_step(end - 1);
            let mut start = end - 1;
            while start > 0 && self.photo_of_step(start - 1) == p {
                start -= 1;
            }
            photos.push((p, start..end));
            end = start;
        }
        photos
    }
}

/// What a step of a Rename Many is given as the proof that it may change the file at its old
/// name (`RenamePlan::step_needs`).
#[derive(Debug, PartialEq)]
pub(crate) enum StepNeeds<'a> {
    /// The look at the photo right before its step, which is the first of the photo's steps.
    PhotosLook,
    /// The sidecar as xmp found it beside its photo when the renames were planned.
    Sidecar(&'a xmp::FoundSidecar),
    /// The hidden name that the plan's own step half a plan before gave the file.
    HiddenName,
}

/// How a step of a Rename Many ended that stops the renames.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum StepEnded {
    /// The user's Stop came before the step.
    Stopped,
    /// The look at the photo right before its first step found it changed.
    Refused,
    /// The step failed, as its error was judged.
    Failed(StepFailed),
    /// The step was done, and its count did not reach the disk (the middle of a swap).
    NotCounted,
}

/// What the renames do after a step that stopped them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum AfterAFailure {
    /// Nothing is undone, as an undo counts on knowing which steps were done, and the step may
    /// have been. The plan stays as it is, and the next start finds the step by the names.
    KeepForTheNextStart,
    /// The steps done, this many, are undone at once, so that no file is left under a hidden
    /// name.
    PutBack(usize),
}

/// Returns what the renames do after step `k` ended as `ended`.
pub(crate) fn after_a_failure(k: usize, ended: StepEnded) -> AfterAFailure {
    match ended {
        StepEnded::Failed(StepFailed::MayHaveBeenDone) => AfterAFailure::KeepForTheNextStart,
        StepEnded::Stopped | StepEnded::Refused | StepEnded::Failed(StepFailed::SurelyNot) => {
            AfterAFailure::PutBack(k)
        }
        StepEnded::NotCounted => AfterAFailure::PutBack(k + 1),
    }
}

/// Returns the number of the step of `moves` that puts the last file of a swap under its hidden
/// name: the last of the first half, when each step of the second half takes its file from the
/// name that the step half a plan before gave it (`RenamePlan::new`). Returns
/// `None` for renames that are no swap, where no new name is an old name of the renames, so no
/// step takes a file from another's new name.
pub(crate) fn middle_of_swap(moves: &[(PathBuf, PathBuf)]) -> Option<usize> {
    let half = moves.len() / 2;
    let (first, second) = moves.split_at(half);
    let is_swap = half > 0
        && first.len() == second.len()
        && (first.iter().zip(second)).all(|((_, hidden), (from, _))| hidden == from);
    is_swap.then(|| half - 1)
}

/// Returns the steps by which the collections' entries of a plan that swaps or shifts names
/// follow its files through their hidden names, in its two halves: of the first `left` steps
/// done, those of the files `followed`, by their first names. Returns `None` for a plan that
/// renames in one go, and for one whose first half was not all done, whose entries then follow
/// in one go too. A file that its plan's count moved but that is not at its name now keeps its
/// entry, as its marks stay.
pub(crate) fn halves(
    moves: &[(PathBuf, PathBuf)],
    left: usize,
    followed: &[(PathBuf, PathBuf)],
) -> Option<Halves> {
    let middle = middle_of_swap(moves).filter(|middle| middle + 1 < left)?;
    let followed: HashSet<&Path> = followed.iter().map(|(first, _)| first.as_path()).collect();
    let (mut first, mut second) = (Vec::new(), Vec::new());
    for (k, step) in moves[..left.min(moves.len())].iter().enumerate() {
        // A step of the second half takes on the file of the step half a plan before.
        let (file, half) = match k <= middle {
            true => (&step.0, &mut first),
            false => (&moves[k - middle - 1].0, &mut second),
        };
        if followed.contains(file.as_path()) {
            half.push(step.clone());
        }
    }
    Some((first, second))
}

/// Returns the pairs by which the marks of photos whose renames were undone go back, as (new
/// name, old name): only those whose new name the window knew the marks of when the job began
/// (`MarksAtNewNames`), as only there a mark set during the job can be told from an old one.
/// `renamed` are the photos as (old name, new name).
pub(crate) fn marks_put_back(
    renamed: &[(PathBuf, PathBuf)],
    marks_at_new_names: &MarksAtNewNames,
) -> Vec<(PathBuf, PathBuf)> {
    (renamed.iter())
        .filter(|(_, to)| marks_at_new_names.contains_key(to))
        .map(|(from, to)| (to.clone(), from.clone()))
        .collect()
}

/// The files a plan's `moves` take from their old names to their new ones, as (from, to). The
/// hidden steps of a swap (a → .t0, b → a, .t0 → b) are followed to their ends, so marks and
/// collections can follow the files as after a finished Rename Many.
pub(crate) fn pairs(moves: &[(PathBuf, PathBuf)]) -> Vec<(PathBuf, PathBuf)> {
    (names_of_each_file(moves).into_iter())
        .filter_map(|names| Some((names.first()?.to_path_buf(), names.last()?.to_path_buf())))
        .collect()
}

/// Each file of a plan's `moves`, as the names that the steps give it in turn, from its first to
/// its last, a swap's hidden name among them.
pub(crate) fn names_of_each_file(moves: &[(PathBuf, PathBuf)]) -> Vec<Vec<&Path>> {
    // A file's own name is never the hidden name an earlier step gave another file. Its chain
    // runs forward through the later steps only, because a swap's steps lead round in a ring.
    // Both are looked up in maps, so a swap of 100,000 files is followed in one pass.
    let mut first_to: HashMap<&Path, usize> = HashMap::new();
    let mut steps_from: HashMap<&Path, Vec<usize>> = HashMap::new();
    for (k, (a, b)) in moves.iter().enumerate() {
        first_to.entry(b).or_insert(k);
        steps_from.entry(a).or_default().push(k);
    }
    let starts = (moves.iter().enumerate())
        .filter(|(k, (a, _))| first_to.get(a.as_path()).is_none_or(|first| first >= k));
    starts
        .map(|(k, (a, b))| {
            let (mut at, mut names): (usize, Vec<&Path>) = (k, vec![a, b]);
            // The first step after `at` that takes the file on from `end`.
            let next = |at: usize, end: &Path| {
                let ks = steps_from.get(end)?;
                ks.get(ks.partition_point(|&n| n <= at)).copied()
            };
            while let Some(n) = names.last().and_then(|end| next(at, end)) {
                at = n;
                names.push(&moves[n].1);
            }
            names
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Photos as (old name, new name, sidecars as (old name, new name)).
    type Photos<'a> = &'a [(&'a str, &'a str, &'a [(&'a str, &'a str)])];

    /// Makes a plan of the photos `photos`, (old name, new name, sidecars as (old, new)), with
    /// the swap `swap`, whose hidden names are `.tK`.
    fn planned(photos: Photos<'_>, swap: bool) -> RenamePlan {
        let p = |n: &str| PathBuf::from(n);
        let photos = (photos.iter())
            .map(|(from, to, sides)| PhotoToRename {
                from: p(from),
                to: p(to),
                sidecars: (sides.iter())
                    .map(|(s, t)| (xmp::FoundSidecar::in_a_test(p(s)), p(t)))
                    .collect(),
            })
            .collect();
        let hidden = |f: &Path, k: usize| f.with_file_name(format!(".t{k}"));
        let plan: Result<RenamePlan, ()> = RenamePlan::new(photos, |_, _, _| Ok(swap), hidden);
        plan.unwrap()
    }

    /// Risk: the steps come in another order than every plan since 0.34 has, which a start reads
    /// back, so a 0.116 plan or a swap's middle is read wrong.
    #[test]
    fn the_steps_keep_their_order() {
        let p = |n: &str| PathBuf::from(n);
        let photos: Photos<'_> = &[
            ("a.jpg", "b.jpg", &[("a.jpg.xmp", "b.jpg.xmp")]),
            ("c.cr2", "d.cr2", &[("c.xmp", "d.xmp"), ("C.XMP", "C.XMP")]),
        ];
        let plain = planned(photos, false);
        assert_eq!(
            plain.moves(),
            [
                (p("a.jpg"), p("b.jpg")),
                (p("a.jpg.xmp"), p("b.jpg.xmp")),
                (p("c.cr2"), p("d.cr2")),
                (p("c.xmp"), p("d.xmp")),
            ]
        );
        let swap = planned(photos, true);
        assert_eq!(
            swap.moves(),
            [
                (p("a.jpg"), p(".t0")),
                (p("a.jpg.xmp"), p(".t1")),
                (p("c.cr2"), p(".t2")),
                (p("c.xmp"), p(".t3")),
                (p(".t0"), p("b.jpg")),
                (p(".t1"), p("b.jpg.xmp")),
                (p(".t2"), p("d.cr2")),
                (p(".t3"), p("d.xmp")),
            ]
        );
        assert_eq!(middle_of_swap(swap.moves()), Some(3));
        assert_eq!(middle_of_swap(plain.moves()), None);
        assert_eq!(
            swap.photos().names_of_step(5),
            &(p("a.jpg.xmp"), p("b.jpg.xmp"))
        );
    }

    /// Risk: a photo is not looked at before its step, a sidecar or a swap's second half is
    /// looked at as a photo or given another proof than its own, or the job counts sidecars or
    /// hidden names as photos renamed.
    #[test]
    fn each_step_knows_its_photo() {
        let photos: Photos<'_> = &[
            ("a.jpg", "b.jpg", &[("a.jpg.xmp", "b.jpg.xmp")]),
            ("c.cr2", "d.cr2", &[("c.xmp", "d.xmp")]),
            ("e.jpg", "f.jpg", &[]),
        ];
        let plain = planned(photos, false);
        let swap = planned(photos, true);
        let steps = |plan: &RenamePlan, ask: &dyn Fn(&RenamePlan, usize) -> bool| {
            (0..plan.moves().len())
                .filter(|&k| ask(plan, k))
                .collect::<Vec<_>>()
        };
        let photo: Vec<usize> = (0..10).map(|k| swap.photos().photo_of_step(k)).collect();
        assert_eq!(photo, [0, 0, 1, 1, 2, 0, 0, 1, 1, 2]);
        let looks = |plan: &RenamePlan, k: usize| plan.step_needs(k) == StepNeeds::PhotosLook;
        assert_eq!(steps(&plain, &looks), [0, 2, 4]);
        assert_eq!(steps(&swap, &looks), [0, 2, 4]);
        let hidden = |plan: &RenamePlan, k: usize| plan.step_needs(k) == StepNeeds::HiddenName;
        assert_eq!(steps(&swap, &hidden), [5, 6, 7, 8, 9]);
        assert_eq!(steps(&plain, &hidden), []);
        let sidecar = |plan: &RenamePlan, k: usize| match plan.step_needs(k) {
            StepNeeds::Sidecar(found) => found.path() == plan.moves()[k].0,
            _ => false,
        };
        assert_eq!(steps(&swap, &sidecar), [1, 3]);
        let first = |plan: &RenamePlan, k| plan.photos().is_first_step_of_photo(k);
        assert_eq!(steps(&swap, &first), [0, 2, 4, 5, 7, 9]);
        let lands = |plan: &RenamePlan, k| plan.photos().lands_a_photo(k);
        assert_eq!(steps(&plain, &lands), [0, 2, 4]);
        assert_eq!(steps(&swap, &lands), [5, 7, 9]);
        // Only a.jpg had Glimt's own sidecar; c.xmp is Adobe's.
        let had = |p| swap.photos().had_sidecar(p);
        assert!(had(0) && !had(1) && !had(2));
        let bare = |plan: &RenamePlan, k| plan.photos().is_bare_photo_step(k);
        assert_eq!(steps(&swap, &bare), [2, 4, 7, 9]);
        assert_eq!(
            swap.photos().names_of_photo(1),
            &("c.cr2".into(), "d.cr2".into())
        );
        // A start reads the same photos back from the plan's renames alone.
        for plan in [&plain, &swap] {
            assert_eq!(&PhotosOfSteps::of_a_read_plan(plan.moves()), plan.photos());
        }
    }

    /// Risk: an undo after a failure puts back the steps of two photos under one photo's locks,
    /// or misses a step.
    #[test]
    fn the_undo_goes_photo_by_photo_last_first() {
        let photos: Photos<'_> = &[
            ("a.jpg", "b.jpg", &[("a.jpg.xmp", "b.jpg.xmp")]),
            ("c.jpg", "d.jpg", &[]),
        ];
        let swap = planned(photos, true);
        assert_eq!(
            swap.photos().photos_to_put_back(5),
            vec![(0, 3..5), (1, 2..3), (0, 0..2)]
        );
        assert_eq!(swap.photos().photos_to_put_back(1), vec![(0, 0..1)]);
        assert_eq!(swap.photos().photos_to_put_back(0), vec![]);
    }

    /// Risk: a step that may have been done is undone (counting on steps not known to be done),
    /// or a step whose count did not reach the disk is left out of the undo.
    #[test]
    fn a_failure_is_put_back_or_kept_for_the_next_start() {
        use AfterAFailure::{KeepForTheNextStart, PutBack};
        let cases = [
            (StepEnded::Stopped, PutBack(3)),
            (StepEnded::Refused, PutBack(3)),
            (StepEnded::Failed(StepFailed::SurelyNot), PutBack(3)),
            (
                StepEnded::Failed(StepFailed::MayHaveBeenDone),
                KeepForTheNextStart,
            ),
            (StepEnded::NotCounted, PutBack(4)),
        ];
        for (ended, after) in cases {
            assert_eq!(after_a_failure(3, ended), after, "{ended:?}");
        }
    }

    /// The plan finds the middle of a swap from its renames alone, so that it is counted with the
    /// disk synced, and finds none in renames that are no swap.
    #[test]
    fn the_plan_finds_the_middle_of_a_swap_by_its_renames() {
        let p = |s: &str| std::path::PathBuf::from(s);
        let swap = [
            (p("/d/a"), p("/d/.t0")),
            (p("/d/b"), p("/d/.t1")),
            (p("/d/.t0"), p("/d/b")),
            (p("/d/.t1"), p("/d/a")),
        ];
        assert_eq!(super::middle_of_swap(&swap), Some(1));
        let plain = [(p("/d/a"), p("/d/A")), (p("/d/b"), p("/d/B"))];
        assert_eq!(super::middle_of_swap(&plain), None);
        assert_eq!(super::middle_of_swap(&plain[..1]), None);
        assert_eq!(super::middle_of_swap(&[]), None);
    }

    /// Risk: a swap left in its second half moves the entry of a file that is not at the name
    /// its count gives it, apart from its marks.
    #[test]
    fn the_halves_move_only_the_files_followed() {
        let p = |s: &str| std::path::PathBuf::from(s);
        let swap = [
            (p("a"), p(".t0")),
            (p("b"), p(".t1")),
            (p(".t0"), p("b")),
            (p(".t1"), p("a")),
        ];
        let both = [(p("a"), p("b")), (p("b"), p("a"))];
        let whole = (swap[..2].to_vec(), swap[2..].to_vec());
        assert_eq!(super::halves(&swap, 4, &both), Some(whole));
        // Left after three steps, with a back at a: only b follows, to its hidden name.
        let b_only = [(p("b"), p(".t1"))];
        let only_b = (vec![swap[1].clone()], vec![]);
        assert_eq!(super::halves(&swap, 3, &b_only), Some(only_b));
        assert_eq!(super::halves(&swap, 2, &both), None);
        let plain = [(p("a"), p("A"))];
        assert_eq!(super::halves(&plain, 1, &plain), None);
    }

    /// A swap's steps are followed to their ends. a goes to b and b to a, and a plain rename is
    /// itself.
    #[test]
    fn pairs_follow_the_steps() {
        let p = |n: &str| std::path::PathBuf::from(n);
        let moves = vec![
            (p("a"), p(".t0")),
            (p("b"), p(".t1")),
            (p(".t0"), p("b")),
            (p(".t1"), p("a")),
        ];
        assert_eq!(
            super::pairs(&moves),
            vec![(p("a"), p("b")), (p("b"), p("a"))]
        );
        assert_eq!(super::pairs(&[(p("c"), p("d"))]), vec![(p("c"), p("d"))]);
        // A swap of 40,000 files is followed in a moment, not in minutes.
        let n = 20_000;
        let mut moves = Vec::new();
        for k in 0..n {
            moves.push((p(&format!("a{k}")), p(&format!(".t{k}"))));
            moves.push((p(&format!("b{k}")), p(&format!("a{k}"))));
        }
        moves.extend((0..n).map(|k| (p(&format!(".t{k}")), p(&format!("b{k}")))));
        let start = std::time::Instant::now();
        let pairs = super::pairs(&moves);
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        assert_eq!(pairs.len(), 2 * n);
        assert_eq!(pairs[0], (p("a0"), p("b0")));
        assert_eq!(pairs[1], (p("b0"), p("a0")));
    }
}
