//! Rename Folder and Move Folder to Trash, and the window that follows a folder renamed.

use crate::files::delete_plan;
use crate::files::file_io::{StepOutcome, Through, Transfer, rename_never_over};
use crate::files::file_ops::{
    Names, OperationReport, ReportedUndo, Undo, forget_in_collection, job_log_dir, log_not_saved,
};
use crate::files::journal;
use crate::files::new_names::{file_system_type_or_test, not_renamed, refused_on_fat};
use crate::files::transfer_plan::StepFailed;
use crate::model::listing_thread::ListingReads;
use crate::support::format::escaped_name;
use crate::support::threads::Told;
use crate::viewer::view::Failure;
use eframe::egui;
use std::path::{Path, PathBuf};

/// What became of a Rename Folder (`rename_folder_logged`).
pub(super) enum FolderRenameEnded {
    /// The folder has its new name, and a failed sync of the new name is told.
    HasItsNewName(Option<Told>),
    /// Another folder is at its path now, which keeps its name.
    NotThePicked(Told),
    /// The folder kept its name, as its log or its rename failed.
    KeptItsName(Told),
}

impl crate::App {
    /// Renames `folder_target` within its parent, never over another folder. The open folder,
    /// or one inside it, is followed to the new name.
    pub(crate) fn rename_folder(&mut self, ctx: &egui::Context, name: &str) {
        let Some(picked) = self.dialogs.take_picked_folder() else {
            return;
        };
        let Some(old) = picked.paths().first().cloned() else {
            return;
        };
        let new = old.with_file_name(name);
        if new == old {
            return;
        }
        // This runs in the background, because a folder on a share that stopped answering
        // would hold the window until the rename returns. What follows it comes back through
        // `report_tx`. The new name is held too, as the marks of the folder's files follow
        // there and would replace those that a job log cut short keeps under it.
        let report_tx = self.file_operations.report_sender();
        let renamed = vec![old.clone(), new.clone()];
        self.run_in_background(ctx, renamed, Names::Moved, move || {
            // A camera card refuses some characters, and its own error would not say which. The
            // look at its file system reads only the mount table, but that is a file, which the
            // window's thread never reads, so the look is made here.
            let new_name = std::slice::from_ref(&new);
            if let Some(refused) = refused_on_fat(new_name, file_system_type_or_test) {
                return Some(Told::Error(not_renamed(refused)));
            }
            let (_, picked) = picked.wait_for_fingerprints();
            match rename_folder_logged(&old, &new, &picked) {
                FolderRenameEnded::HasItsNewName(error) => {
                    let _ = report_tx.send(OperationReport {
                        folder_renamed: Some((old, new)),
                        ..Default::default()
                    });
                    error
                }
                FolderRenameEnded::NotThePicked(told) => {
                    // The tree and the list show the folder as it was, so they are read again.
                    let _ = report_tx.send(OperationReport {
                        read_again: ListingReads::folders_of([&old]),
                        ..Default::default()
                    });
                    Some(told)
                }
                FolderRenameEnded::KeptItsName(told) => Some(told),
            }
        });
    }

    /// Makes the window follow the folder `old`, which was renamed to `new`.
    pub(super) fn folder_renamed(&mut self, ctx: &egui::Context, old: PathBuf, new: PathBuf) {
        self.tree.forget(&old);
        // When several folders are shown together, the renamed one is read under its new
        // name. In a collection, its own file follows the folder it is in, and its images in
        // the folder follow it to the new name, in its file too.
        self.folder.follow_rename(&old, &new);
        self.follow_moved_paths(vec![(old.clone(), new.clone())], Transfer::Move);
        #[cfg(feature = "marks")]
        self.marks.follow_folder(old.clone(), new.clone());
        match self.folder.dir_renamed(&old, &new) {
            // The shown file is under the new name now, also for a turn not saved yet.
            Some(dir) => self.visit(ctx, dir),
            None => self.start_listing(ctx),
        }
        // The collection's file or a folder shown together may have moved with the folder, and
        // the watcher looks at the old name.
        if self.folder.collection().is_some() || !self.folder.folders().is_empty() {
            self.start_watching(ctx);
        }
    }

    /// Moves `folder_target` and everything in it to the trash, in the background. When the
    /// open folder is it or inside it, the window first goes to the folder above.
    pub(crate) fn trash_folder(&mut self, ctx: &egui::Context) {
        let Some(picked) = self.dialogs.take_picked_folder() else {
            return;
        };
        let Some(dir) = picked.paths().first().cloned() else {
            return;
        };
        if !self.are_free_to_change(std::slice::from_ref(&dir)) {
            return;
        }
        self.tree.forget(&dir);
        self.folder.forget_subdir(&dir);
        if self.folder.dir().starts_with(&dir)
            && let Some(parent) = dir.parent()
        {
            self.visit(ctx, parent.to_path_buf());
        }
        let report_tx = self.file_operations.report_sender();
        let collection = self.folder.collection().map(Path::to_path_buf);
        let undo_on_the_way = self.file_operations.undo_on_the_way();
        self.run_in_background(ctx, vec![dir.clone()], Names::Moved, move || {
            let since = std::time::SystemTime::now();
            let (_, picked) = picked.wait_for_fingerprints();
            let (trashed, error) = crate::files::delete_steps::trash_folder(&dir, &picked);
            let gone = trashed.gone(&dir);
            let (removed, forgotten) = match forget_in_collection(collection.as_deref(), &gone) {
                Ok(removed) => (removed, None),
                Err(e) => (Vec::new(), Some(e)),
            };
            let undo =
                delete_plan::undo_of_the_folder(gone.clone(), since, collection.zip(Some(removed)));
            let _ = report_tx.send(OperationReport {
                requested: vec![dir],
                gone,
                any_failed: error.is_some(),
                undo: undo.map(|undo| ReportedUndo::New(Undo::Trash(undo), undo_on_the_way)),
                ..Default::default()
            });
            delete_plan::told_after_the_folder(error, forgotten)
        });
    }
}

/// Makes the log of a Rename Folder of `folder` to `to` through the hidden name `via`, as only the
/// case changes (`journal::start_folder_log`). Returns `None` where no log is kept (in the
/// tests), and the words of the failure when the log cannot be made, as the job then does not
/// start: a kill between its two renames would leave the folder at the hidden name, where the
/// user sees its photos as gone, with no log to bring it back.
fn folder_log(
    folder: &Path,
    to: &Path,
    via: &Path,
) -> Result<Option<crate::files::job_log::JobLog>, Failure> {
    let Some(dir) = job_log_dir(folder) else {
        return Ok(None);
    };
    match journal::start_folder_log(&dir, folder, to, via) {
        Ok(log) => Ok(Some(log)),
        Err(e) => Err(log_not_saved((dir, e))),
    }
}

/// Renames the folder `old`, picked as `picked`, to `new`, never over another folder, as
/// `App::rename_folder`'s thread does, with a log of the hidden name that a rename to another
/// case of the name goes through.
pub(super) fn rename_folder_logged(
    old: &Path,
    new: &Path,
    picked: &crate::files::file_io::PickedFingerprints,
) -> FolderRenameEnded {
    // Another folder put at its path while the dialog was open keeps its name.
    let checked = match picked.still_the_one_picked(old) {
        Ok(checked) => checked,
        Err(e) => {
            let told = crate::tf!("{name}: {e}", name = escaped_name(old), e);
            return FolderRenameEnded::NotThePicked(Told::FailedWrite(told.into()));
        }
    };
    // A new name that differs only in case is the folder itself on a disk that ignores case,
    // which keeps the old spelling after a rename onto it (FAT, rclone), so the folder goes
    // through a hidden name, in two renames each to a free name, with a log of the hidden name.
    // Any other rename is one step and keeps no log: after a sudden end, the marks of the files
    // in the folder may stay at the old path (docs/adr/0011). Never over an empty folder of that
    // name, also one made since the look.
    let via = crate::images::save::names_fold_together(old, new).then(|| {
        let tag = crate::files::file_io::instance_tag();
        old.with_file_name(format!("{}{tag}-folder", journal::HIDDEN_NAME))
    });
    let (renamed, log) = match via {
        None => (rename_never_over(checked, new), None),
        Some(hidden) => {
            let log = match folder_log(old, new, &hidden) {
                Ok(log) => log,
                Err(warning) => return FolderRenameEnded::KeptItsName(Told::FailedWrite(warning)),
            };
            match crate::files::file_io::rename_through(checked, &hidden, new) {
                Through::Ended(renamed) => (renamed, log),
                Through::LeftHidden(e) => {
                    // The log stays, and the next start puts the folder right.
                    drop(log);
                    let told = crate::tf!(
                        "{old} could not be renamed to {new} ({e}) and is at the hidden name {hidden}, which the next start puts right",
                        old = crate::files::file_io::shown_path(old),
                        new = crate::files::file_io::shown_path(new),
                        e,
                        hidden = crate::files::file_io::shown_path(&hidden)
                    );
                    return FolderRenameEnded::KeptItsName(Told::FailedWrite(told.into()));
                }
            }
        }
    };
    let renamed = match renamed.outcome() {
        StepOutcome::Done(renamed) => renamed,
        StepOutcome::NotDone(e) => return failed_folder_rename(e, StepFailed::SurelyNot, log, new),
        StepOutcome::MaybeDone(e) => {
            return failed_folder_rename(e, StepFailed::MayHaveBeenDone, log, new);
        }
    };
    // The marks and collections follow the new name, so it is on disk first. A failed sync is
    // told, but the window still follows the folder, which has its new name. The log goes once
    // the name is on disk, and stays for the next start when the sync failed, as a power cut
    // could still leave the folder at the hidden name.
    let synced = renamed.sync_folder_of(new);
    if let (Some(log), Ok(())) = (log, &synced) {
        log.remove_log();
    }
    let error = synced
        .err()
        .map(|e| Told::FailedWrite(crate::tf!("{name}: {e}", name = escaped_name(new), e).into()));
    FolderRenameEnded::HasItsNewName(error)
}

/// Ends a Rename Folder to `new` whose rename failed with `e`, as `failed`, and tells it. Its
/// `log`, kept for one to another case of its name, goes, unless its first rename may have been
/// done all the same: then it stays, so that the next start finishes or undoes it when the folder
/// is at the hidden name.
fn failed_folder_rename(
    e: crate::files::file_io::StepError,
    failed: StepFailed,
    log: Option<crate::files::job_log::JobLog>,
    new: &Path,
) -> FolderRenameEnded {
    if let Some(mut log) = log {
        log.note_last_step_failed(failed);
        log.remove_log();
    }
    let told = crate::tf!("{name}: {e}", name = escaped_name(new), e);
    FolderRenameEnded::KeptItsName(Told::FailedWrite(told.into()))
}
