//! Rename and Rename Many: the job that renames the files (its steps are in rename_steps.rs), and
//! the window that follows the new names when it ends.

use crate::files::file_io::{ListedFile, PickedFiles};
use crate::files::file_ops::{JobAfterLookUp, Names, ReportedUndo, UndoUntilStarted};
use crate::files::journal;
use crate::files::new_names::{NOT_ON_FAT, file_system_type_or_test, not_renamed, refused_on_fat};
#[cfg(feature = "marks")]
use crate::metadata::marks::MovesKnownFrom;
use crate::model::listing::pattern_name;
use crate::model::selection::Targets;
use crate::support::format::{ShownText, count, escaped_name};
use crate::support::lang::tr;
use crate::support::threads::{self, Busy, Unwaited, answer_channel};
use crate::tf;
use crate::viewer::view::Failure;
use eframe::egui;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

/// A Rename Many running in the background. It holds the files renamed with their new names,
/// and which of them was shown.
pub(crate) struct RenameJob {
    /// The old names, for the marks and a collection's entries to follow.
    pub(super) from: Vec<PathBuf>,
    pub(super) to: Vec<PathBuf>,
    /// The deepest folder that holds every file renamed, found once at the start, so that a
    /// frame can tell whether the folder shown holds any of them.
    pub(super) folder: PathBuf,
    pub(super) shown: Option<usize>,
    /// Whether this is an Undo giving the old names back. Such a rename is not undone itself.
    pub(super) undoing: bool,
    /// The marks that the window knew at the new names when the job began, by which a mark set
    /// there during the job is told from an old one (`journal::MarksAtNewNames`).
    pub(super) marks_at_new_names: journal::MarksAtNewNames,
}

/// What a rename's thread answers: how it went, the places in the job of the files that an
/// Undo left alone because other files have taken their names (in order), and the Undo it
/// leaves. That is the Undo of a rename that went through, or the part that a failed Undo
/// still has to do.
pub(crate) struct RenameOutcome {
    pub(super) result: Result<(), RenameFailed>,
    pub(super) left_alone: Vec<usize>,
    /// The Undo of a rename that went through, with the token the rename took when it
    /// started, or the remainder of an Undo that failed, with the token of Ctrl+Z's take. The
    /// outcome holds the token until the window has taken the Undo, so Ctrl+Z waits for it,
    /// and no outcome can leave an Undo without one.
    pub(super) undo: Option<ReportedUndo>,
    /// The plan of the renames done, kept on disk until the window has followed them with the
    /// marks and collections, or of those put back after a failure, until the marks set at the
    /// new names have gone back with their photos. `None` when its plan went already, or stays
    /// for the next start.
    pub(super) plan: Option<journal::RenamesDone>,
}

/// Why `rename_files_planned_in` failed, and where the names of its files are now.
#[derive(Debug)]
pub(crate) struct RenameFailed {
    pub(super) text: ShownText,
    pub(super) names: NamesAfterAFailure,
    /// The plan of the renames put back, kept until the window has followed the marks set at
    /// the new names back to the old ones (`journal::Journal::into_put_back`).
    pub(super) put_back: Option<Box<journal::RenamesDone>>,
}

impl From<ShownText> for RenameFailed {
    /// A failure before the first rename, which leaves every name as it was.
    fn from(text: ShownText) -> Self {
        RenameFailed {
            text,
            names: NamesAfterAFailure::PutBack,
            put_back: None,
        }
    }
}

/// Where the names are after a Rename Many failed. One value says it, where two bools allowed
/// a stop that left names unknown, which no rename ends with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum NamesAfterAFailure {
    /// Every file has its old name back.
    PutBack,
    /// A Stop, also that of a second close, ended the rename with every old name back. That is
    /// told as a stop, not as a failed write that would keep the window open.
    PutBackByAStop,
    /// Not every old name could be put back, so a file may be under a name the rename does not
    /// know.
    NotAllPutBack,
}

impl NamesAfterAFailure {
    /// Returns where the names are when every old name is back, `stopped` saying whether a
    /// Stop ended the rename.
    pub(super) fn all_put_back(stopped: bool) -> NamesAfterAFailure {
        match stopped {
            true => NamesAfterAFailure::PutBackByAStop,
            false => NamesAfterAFailure::PutBack,
        }
    }
}

impl crate::App {
    /// Renames the selected files by `pattern`, numbered in list order. Nothing is overwritten.
    /// If a new name is taken by a file outside the selection, nothing is renamed. When new
    /// names swap with old ones, the files go through temporary names.
    pub(crate) fn rename_many(
        &mut self,
        ctx: &egui::Context,
        pattern: &str,
        targets: Targets,
        picked: PickedFiles,
    ) {
        let listed: Vec<ListedFile> = targets.iter().map(|&i| self.listed_file(i)).collect();
        let from: Vec<PathBuf> = targets.iter().map(|&i| self.path(i)).collect();
        if !self.are_free_to_change(&from) {
            return;
        }
        let to: Vec<PathBuf> = (from.iter().enumerate())
            .map(|(k, p)| p.with_file_name(pattern_name(pattern, p, k + 1)))
            .collect();
        let unique: HashSet<&PathBuf> = to.iter().collect();
        if unique.len() < to.len() {
            self.notice.give_error(tr(
                "The pattern gives several files the same name; add # for a number",
            ));
            return;
        }
        self.rename_in_background(ctx, listed, to, picked);
    }

    /// Renames `from` to `to`, one file or many, in the background, because thousands of files
    /// or a network share that stalls would hold the window. `finish_rename_many` takes the result.
    /// Each file of `from` that is no longer the one `picked` keeps its name, and is told.
    pub(crate) fn rename_in_background(
        &mut self,
        ctx: &egui::Context,
        from: Vec<ListedFile>,
        to: Vec<PathBuf>,
        picked: PickedFiles,
    ) {
        self.rename_files_of(ctx, (from, to), picked, None);
    }

    /// Renames `from` to `to` in the background, as `rename_in_background` says. Each file at
    /// `from` that is no longer the one `picked` is left alone. An Undo (`undoing`) gives the
    /// fingerprints the files had after the rename it undoes, and is put back when its job
    /// does not start.
    pub(super) fn rename_files_of(
        &mut self,
        ctx: &egui::Context,
        (listed, to): (Vec<ListedFile>, Vec<PathBuf>),
        picked: PickedFiles,
        undoing: Option<UndoUntilStarted>,
    ) {
        // A camera card refuses some characters. Saying so before the job starts names the
        // reason, where a rename that fails halfway would only give the system's error. Only a
        // new name with such a character needs the look at its folder's file system. That look
        // reads only the mount table, which never waits for a share, but it reads a file, and
        // the window's thread reads none (`the_window_thread_never_waits_for_the_disk`). So it
        // is made in the background before the job starts.
        let Some(folder) = (to.iter())
            .find(|t| (t.file_name()).is_some_and(|n| n.to_string_lossy().contains(NOT_ON_FAT)))
            .and_then(|t| t.parent())
            .map(Path::to_path_buf)
        else {
            return self.start_renaming(ctx, (listed, to), picked, undoing);
        };
        let held_back_files = (listed.iter().map(|f| f.path().to_path_buf()))
            .chain(to.iter().cloned())
            .collect();
        let (found_tx, found) = mpsc::channel();
        let names = to.clone();
        // One given up ends when the share answers, or never.
        threads::spawn(Busy::NoPointer(Unwaited::LookUpBeforeAJob), move || {
            drop(found_tx.send(refused_on_fat(&names, file_system_type_or_test)));
        });
        self.wait_for_look_up_before_the_job(
            folder,
            (held_back_files, JobAfterLookUp::Rename),
            found,
            move |app, ctx, refused| match refused {
                Some(refused) => app.notice.give_error(not_renamed(refused)),
                None => app.start_renaming(ctx, (listed, to), picked, undoing),
            },
        );
    }

    /// Starts the job of `rename_files_of`, once no new name is one that its file system
    /// refuses.
    fn start_renaming(
        &mut self,
        ctx: &egui::Context,
        (listed, to): (Vec<ListedFile>, Vec<PathBuf>),
        picked: PickedFiles,
        undoing: Option<UndoUntilStarted>,
    ) {
        let from: Vec<PathBuf> = listed.iter().map(|f| f.path().to_path_buf()).collect();
        // It is a job like every other writer. Closing waits for it, the status bar counts it,
        // and its Stop puts back the names done so far.
        let held_back_files = from.iter().chain(&to).cloned().collect();
        let Some(steps) = self.start_job(tr("Renaming"), from.len(), held_back_files) else {
            return;
        };
        let stop = steps.offer_stop();
        let undoing = undoing.and_then(UndoUntilStarted::started);
        let shown = from.iter().position(|f| self.is_file(self.list.shown(), f));
        let marks = journal::MarksWhenBegun {
            at_old_names: self.marks_at_old_names(&from),
            at_new_names: self.marks_at_new_names(&from, &to),
        };
        let job = RenameJob {
            folder: folder_of_all(&from),
            from: from.clone(),
            to: to.clone(),
            shown,
            undoing: undoing.is_some(),
            marks_at_new_names: marks.at_new_names.clone(),
        };
        let (tx, rx) = answer_channel(&self.busy);
        let undo_on_the_way = self.file_operations.undo_on_the_way();
        // Its failures are told when the window takes the answer (`finish_rename_many`), and a
        // panic by `run_in_background`.
        self.run_in_background(ctx, Vec::new(), Names::Kept, move || {
            #[cfg(test)]
            from.iter()
                .for_each(|p| crate::support::threads::panic_in_a_test_at(p));
            let (_, picked) = picked.wait_for_fingerprints();
            // A sidecar being written now (`put_off_new_sidecars`) is there before the renames are
            // planned, as one that came after the plan would stop them.
            let mut folders = crate::metadata::xmp::FolderIds::new();
            for photo in &from {
                drop(crate::metadata::xmp::lock_sidecar_among(
                    photo,
                    &mut folders,
                ));
            }
            let plans = crate::files::job_log::jobs_dir().map(|jobs| jobs.to_path_buf());
            let renamed = crate::files::rename_steps::rename_undoable(
                plans,
                (listed, to),
                (&picked, undoing, undo_on_the_way),
                (&steps, stop),
                &marks,
            );
            let _ = tx.send(renamed);
            drop(steps);
            None
        });
        self.file_operations.rename_started(job, rx);
    }

    /// Returns the marks that this window knows at each old name `from` of a Rename Many, (0, 0)
    /// for none (`journal::MarksAtOldNames`).
    pub(crate) fn marks_at_old_names(&self, from: &[PathBuf]) -> journal::MarksAtOldNames {
        #[cfg(feature = "marks")]
        {
            (from.iter())
                .map(|from| (from.clone(), self.marks.get(from)))
                .collect()
        }
        #[cfg(not(feature = "marks"))]
        {
            let _ = from;
            journal::MarksAtOldNames::new()
        }
    }

    /// Returns the marks that this window knows at each new name `to` of a Rename Many of the
    /// files `from`, but for a new name that is also an old one, whose marks are another photo's
    /// (`journal::MarksAtNewNames`).
    pub(super) fn marks_at_new_names(
        &self,
        from: &[PathBuf],
        to: &[PathBuf],
    ) -> journal::MarksAtNewNames {
        #[cfg(feature = "marks")]
        {
            let old: HashSet<&PathBuf> = from.iter().collect();
            (to.iter())
                .filter(|to| !old.contains(to))
                .map(|to| (to.clone(), self.marks.get(to)))
                .collect()
        }
        #[cfg(not(feature = "marks"))]
        {
            let _ = (from, to);
            journal::MarksAtNewNames::new()
        }
    }

    /// Brings the list along after Rename Many has run, with the shown image under its new
    /// name.
    pub(crate) fn finish_rename_many(
        &mut self,
        ctx: &egui::Context,
        job: RenameJob,
        answer: RenameOutcome,
    ) {
        let RenameOutcome {
            result,
            left_alone,
            undo,
            plan,
        } = answer;
        let names = result.as_ref().err().map(|e| e.names);
        // Each file is under a name the rename knows: its new one, or its old one again.
        let names_known = names != Some(NamesAfterAFailure::NotAllPutBack);
        let stopped = names == Some(NamesAfterAFailure::PutBackByAStop);
        let result = result.map_err(|e| e.text);
        let failed = result.is_err();
        // The files left alone are told by name, as an Undo of a move tells them.
        let other = match job.undoing {
            true => tr("another file has taken its place"),
            false => tr("the file was changed meanwhile"),
        };
        let mut errors: Vec<ShownText> = (left_alone.iter())
            .map(|&k| {
                tf!(
                    "{name}: {e}",
                    name = escaped_name(&job.from[k]),
                    e = other.clone()
                )
            })
            .collect();
        let told = if !errors.is_empty() {
            errors.extend(result.err());
            let (count, first) = (count(errors.len(), "error"), &errors[0]);
            Some(match job.undoing {
                true => tf!("Undo failed ({count}): {first}", count, first),
                false => tf!("Rename failed ({count}): {first}", count, first),
            })
        } else if stopped {
            // A Stop that put every name back is no failure, and a second close then closes.
            if let Err(text) = &result {
                self.notice.give(text.clone());
            }
            None
        } else {
            result.err()
        };
        self.set_selection(ctx, Default::default());
        // A rename that was itself an undo is not undone again, so Ctrl+Z twice does not give
        // the new names back. A failed Undo stays to be done again, unless an operation that
        // finished meanwhile left a newer Undo. The token goes once the Undo is in place.
        if let Some(undo) = undo {
            self.file_operations.keep_reported(undo);
        }
        // The files are found by their old names, because the list may have changed while they
        // were renamed. When nothing was renamed, the names stay.
        let renamed: Vec<(PathBuf, PathBuf)> = (job.from.iter().zip(&job.to).enumerate())
            .filter(|(k, _)| left_alone.binary_search(k).is_err())
            .map(|(_, (f, t))| (f.clone(), t.clone()))
            .collect();
        // A failed rename that put every old name back takes back to each photo the marks set
        // at its new name while the job ran.
        #[cfg(feature = "marks")]
        if failed && names_known {
            let back = crate::files::rename_plan::marks_put_back(&renamed, &job.marks_at_new_names);
            self.marks.follow_renames(
                back,
                MovesKnownFrom::ARecord,
                job.marks_at_new_names.clone(),
            );
        }
        let pairs = match failed {
            true => Vec::new(),
            false => renamed,
        };
        // The writes asked for during the rename go first, as they were asked for before
        // anything that follows the files now. When a failed rename left names it does not
        // know, a write could land on another photo, so the writes are dropped.
        let dropped = self.send_waiting_sidecar_writes(ctx, names_known.then_some(&pairs[..]));
        // Each failure told here is a failed write of its own, which a close must not hide.
        for failure in (told.map(Failure::from).into_iter()).chain(dropped) {
            self.tell_failed_write(failure);
        }
        self.follow_renames_of_the_job(&pairs, job.marks_at_new_names, plan);
        if self.folder.collection().is_some() {
            return self.start_listing(ctx);
        }
        // When the image shown at the start is still shown (the user may have moved on), it
        // stays shown under its new name, with any turn not saved yet, while the list is read
        // again. It is read again rather than opened, so the view stays in the folder,
        // subfolders or folders it shows. The shown image is checked by its name, so this holds
        // also when the list changed while the files were renamed. Before, a list changed
        // meanwhile was only read again, and the shown image's old name, gone from it, moved
        // the view to another file.
        if let Some(k) = job.shown
            && !failed
            && left_alone.binary_search(&k).is_err()
            && self.is_file(self.list.shown(), &job.from[k])
            && let Ok(rel) = job.to[k].strip_prefix(self.folder.dir())
        {
            let shown = self.list.shown();
            self.rename_in_list(ctx, vec![(shown, rel.as_os_str().to_owned())]);
        }
        self.start_listing(ctx)
    }
}

/// Returns the deepest folder that holds every file of `paths`, or `/` when they share none.
pub(super) fn folder_of_all(paths: &[PathBuf]) -> PathBuf {
    let mut folder = (paths.first())
        .and_then(|p| p.parent())
        .map_or_else(|| PathBuf::from("/"), Path::to_path_buf);
    for path in paths {
        while !path.starts_with(&folder) && folder.pop() {}
    }
    folder
}
