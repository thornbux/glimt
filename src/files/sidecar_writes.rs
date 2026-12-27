//! The writes of sidecars in the background (keywords, comments, stars, imports): each a job in the
//! one thread that writes them in order, or waiting for a rename or for the list to be checked.

use crate::files::file_io::ListedFile;
use crate::files::file_ops::{broke_here, moves_by_source, new_place};
use crate::files::jobs::{Job, JobWrites, StopReader};
use crate::metadata::xmp;
use crate::support::format::{ShownText, count};
use crate::support::threads::{Tellings, Told, Working, catch_panic, told_work};
use crate::tf;
use crate::viewer::view::Failure;
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

/// What words the end of a sidecar job, from how many files failed (`write_sidecars`).
type SidecarReport = Box<dyn FnOnce(usize, &Job) -> Option<ShownText> + Send>;

/// Writes the sidecar of the file at a place in a sidecar write's list, given by that place and
/// the file's name now (`write_sidecars`). Returns the text of its failure.
type SidecarWrite = Box<dyn Fn(usize, &Path) -> Result<(), ShownText> + Send>;

/// A sidecar write that waited and is settled: its activity, its files with their places among
/// the files it was asked for, its write and its report.
type SettledWrite = (
    ShownText,
    Vec<(ListedFile, usize)>,
    SidecarWrite,
    SidecarReport,
);

/// A sidecar write asked for while a rename runs or the list's entries are not yet checked to
/// be files (`write_sidecars`). It is sent once the rename is over, to the names its files have
/// then, and once the list is checked.
pub(super) struct WaitingSidecarWrite {
    activity: ShownText,
    files: Vec<ListedFile>,
    /// For each file, whether it was an entry of the list while the list was unchecked. Such
    /// an entry is written only when the checked list still has it, as one may be a folder.
    is_unchecked_entry: Vec<bool>,
    write: SidecarWrite,
    report: SidecarReport,
    /// Closing waits for a write that waits for a rename, as for one that was sent. A write
    /// that waits for the list does not hold it, because a close ends it
    /// (`end_sidecar_writes_waiting_for_the_list`) and then waits for what that sends.
    _writing: Option<Working>,
}

impl crate::App {
    /// Writes the sidecars of `paths` in the background. This window's keywords, stars and
    /// Lightroom import all go through one thread (`sidecar_writer`), so changes to one file
    /// land in the order they were made and never cross. The status bar counts them, and
    /// `report` words the end from how many failed. A failure that `report` gives no words
    /// is told by the text that `write` returned for it, the first of them, so `write` itself
    /// tells nothing. The thread is its own rather than
    /// `file_io::write_later`'s, so settings saved meanwhile do not wait behind 3,000 sidecars.
    ///
    /// Every sidecar write of the user's metadata goes through here, and this is the one rule
    /// for when it runs beside other work on its files. It is never refused, because an edit
    /// would be lost. Other work refuses to start while it runs (`are_free_to_change`). Work
    /// that already runs takes each sidecar under its lock, so a write that comes later finds
    /// the file gone and says so. Only a rename puts another photo under a name, as Rename Many
    /// does when it swaps names. A write asked for while one runs therefore waits until it is
    /// over, and is then sent to the names its files have (`send_waiting_sidecar_writes`).
    /// Stop leaves a write of one file, which is an edit the user made (`stop_jobs`).
    ///
    /// Each file is checked right before its write, under its sidecar's lock, to be the one the
    /// list showed under its name (`xmp::write_for`). One that another file has taken the name
    /// of is left alone, told, and counted as failed.
    ///
    /// Each file in `files` comes with what is written to it, and `write` is given both. So
    /// `write` never looks up its data by the path it is given: after a rename, that path may
    /// be another photo's old name, and the data found under it would be that photo's. Before,
    /// Lightroom's import did, and put each photo's keywords and stars on the other photo of a
    /// swap.
    pub(crate) fn write_sidecars<T: Send + 'static>(
        &mut self,
        ctx: &egui::Context,
        activity: impl Into<ShownText>,
        files: Vec<(ListedFile, T)>,
        write: impl Fn(&Path, &T) -> Result<(), ShownText> + Send + 'static,
        report: impl FnOnce(usize, &Job) -> Option<ShownText> + Send + 'static,
    ) {
        let (files, data): (Vec<ListedFile>, Vec<T>) = files.into_iter().unzip();
        let write = move |k: usize, path: &Path| {
            let d = data.get(k).ok_or_else(broke_here)?;
            write(path, d)
        };
        // An entry of a list not yet checked may be a folder, which must get no sidecar. So the
        // write waits for the listing that checks the list, rather than being refused after the
        // panel has counted the edit as saved.
        // Whether a file is such an entry is judged on the list shown now, never on what the
        // list was when the file was picked: an edit kept in the info panel may be saved after
        // the listing, or after another list took its place.
        let is_unchecked = self.list.has_unchecked_entries();
        if self.file_operations.is_renaming() || is_unchecked {
            let is_unchecked_entry = match is_unchecked {
                true => self.are_list_entries(&files),
                false => vec![false; files.len()],
            };
            let waiting = WaitingSidecarWrite {
                activity: activity.into(),
                files,
                is_unchecked_entry,
                write: Box::new(write),
                report: Box::new(report),
                _writing: (!is_unchecked).then(|| Working::new(&crate::files::file_io::WRITING)),
            };
            return self.file_operations.hold_sidecar_writes([waiting]);
        }
        let writes = JobWrites::TheirSidecars;
        self.send_sidecar_write(ctx, (activity.into(), writes), files, write, report);
    }

    /// Sends the sidecar write of `write_sidecars` to the thread of the sidecar writes as a job,
    /// once it waits for no rename and no listing. `write` is given the place of each of `files`
    /// and its name. The new sidecars that nobody asked for (`JobWrites::NewSidecars`) come here
    /// at once, as they are only started while no job runs and the list is checked.
    pub(crate) fn send_sidecar_write(
        &mut self,
        ctx: &egui::Context,
        (activity, writes): (ShownText, JobWrites),
        files: Vec<ListedFile>,
        write: impl Fn(usize, &Path) -> Result<(), ShownText> + Send + 'static,
        report: impl FnOnce(usize, &Job) -> Option<ShownText> + Send + 'static,
    ) {
        let paths: Vec<PathBuf> = files.iter().map(|f| f.path().to_path_buf()).collect();
        let Some(job) = self.start_job_of(activity, paths.len(), writes, paths.clone()) else {
            return;
        };
        // A write of one file is an edit the user made, such as the info panel's save, which may
        // wait behind a long job. Stop acts between files, so it has nothing to cut short there,
        // and the edit would only be lost while the panel shows it as saved.
        let stop = (paths.len() > 1).then(|| job.offer_stop());
        // "exif:" searches find keywords, comments and stars too, and "date:" searches read the
        // same index, so these files are read again. That holds also when the first index is
        // still being read, because it may have read them before this write.
        let names = paths
            .iter()
            .filter_map(|p| p.strip_prefix(self.folder.dir()).ok());
        (self.search).read_exif_again(names.map(|n| n.as_os_str().to_owned()));
        // The job goes after its failure is told, so that a close that waited for it takes the
        // failure first.
        let held = (job.clone(), Working::new(&self.busy));
        self.write_in_sidecar_thread(ctx, held, move || {
            let (mut failed, mut refused, mut first_failure) = (0, None, None);
            for (k, file) in files.iter().enumerate() {
                if stop.as_ref().is_some_and(StopReader::is_stopped) {
                    break;
                }
                // A file that another file has taken the name of since the list was read is
                // left alone: `write_for` has it checked under the sidecar's lock, and the first
                // refusal is told. A file that makes the writing panic counts as one that
                // failed, and the files after it are still written.
                let written = catch_panic(|| xmp::write_for(file, || write(k, file.path())));
                match written.unwrap_or_else(|| (Err(broke_here()), None)) {
                    (_, Some(refusal)) => {
                        failed += 1;
                        refused.get_or_insert(refusal);
                    }
                    (Err(e), None) => {
                        failed += 1;
                        first_failure.get_or_insert(e);
                    }
                    (Ok(()), None) => {}
                }
                job.count_done(1);
            }
            drop(stop);
            if let Some(first) = refused {
                crate::files::file_io::save_failed(first);
            }
            // The count that `report` gives is told with the first failure's own words beside
            // it, and a Stop beside the failures. Before, the words and the Stop were dropped.
            let mut told = Tellings::default();
            match report(failed, &job) {
                Some(text) if failed > 0 => {
                    told.add(Told::FailedWrite(text.into()));
                    told.add(first_failure.map(|e| Told::FailedWrite(e.into())));
                }
                Some(text) => told.add(Told::Notice(text)),
                None => told.add(first_failure.map(|e| Told::FailedWrite(e.into()))),
            }
            if failed > 0 && job.was_stopped() {
                told.add(Told::Notice(job.stopped_text()));
            }
            told.told()
        });
    }

    /// Sends `work` to the thread of this window's sidecar writes (`sidecar_writer`), to be done
    /// after the writes sent before it. The work runs through `told_work`, which tells what it
    /// returns and a panic in it, and keeps what it `held` until it has told. So no work reaches
    /// that thread that could end with nothing told. When the send fails, the work is dropped,
    /// and what it held goes with it.
    pub(super) fn write_in_sidecar_thread(
        &self,
        ctx: &egui::Context,
        held: impl Send + 'static,
        work: impl FnOnce() -> Option<Told> + Send + 'static,
    ) {
        let work = told_work(self.notice_sender.clone(), ctx, held, work);
        let _ = sidecar_writer().send(Box::new(work));
    }

    /// Sends the sidecar writes that waited for a rename to the names their files have now, in
    /// the order they were asked for. `renamed` holds the `(from, to)` names that the rename
    /// changed. When it is `None`, the rename stopped without saying which names it changed.
    /// A write could then land on another photo, so the writes are dropped. Returns the text
    /// that tells the user so, or `None` when no write was dropped.
    #[must_use]
    pub(crate) fn send_waiting_sidecar_writes(
        &mut self,
        ctx: &egui::Context,
        renamed: Option<&[(PathBuf, PathBuf)]>,
    ) -> Option<Failure> {
        let waiting = self.file_operations.take_waiting_sidecar_writes();
        let Some(renamed) = renamed else {
            let files: usize = waiting.iter().map(|w| w.files.len()).sum();
            return (files > 0).then(|| {
                Failure::from(tf!(
                    "Rename Many stopped, so the metadata edited for {count} was not saved",
                    count = count(files, "file")
                ))
            });
        };
        let moved = moves_by_source(renamed);
        // Each write goes back in the queue, in its order, with its files at their new names
        // and what it knew of the list kept. `settle_sidecar_writes_waiting_for_the_list` then
        // sends them, or keeps them for the listing, as any write that waits for the list.
        // Sent from here as it was, an unchecked entry of a collection, such as a folder, got
        // a sidecar.
        for mut waiting in waiting {
            waiting.files = (waiting.files.iter())
                .map(|f| {
                    let path = new_place(f.path(), &moved).unwrap_or_else(|| f.path().into());
                    f.moved_to(path)
                })
                .collect();
            self.file_operations.hold_sidecar_writes([waiting]);
        }
        self.settle_sidecar_writes_waiting_for_the_list(ctx);
        None
    }

    /// Settles the sidecar writes that wait for the list's entries to be checked. This is the
    /// one place they are sent or dropped: the window calls it every frame (`receive_answers`),
    /// and the end of a listing and of Rename Many call it at once. When no rename runs, each
    /// write is sent whose files are no unchecked entries of the list, and the others once the
    /// list is checked. When the list stays unchecked with no listing coming, as after a
    /// listing that failed, those others are ended (`end_sidecar_writes_waiting_for_the_list`),
    /// so that a `--wait` does not answer done for an edit that is never written. A new list
    /// ends them (`forget_old_list`), and so does a close (`refuse_or_delay_close`).
    pub(crate) fn settle_sidecar_writes_waiting_for_the_list(&mut self, ctx: &egui::Context) {
        if !self.file_operations.has_waiting_sidecar_writes() || self.file_operations.is_renaming()
        {
            return;
        }
        self.send_sidecar_writes_waiting_for_the_list(ctx);
        if self.list.has_unchecked_entries() && !self.folder.is_listing() {
            self.end_sidecar_writes_waiting_for_the_list(ctx);
        }
    }

    /// Ends the sidecar writes that wait for the list's entries to be checked, because the list
    /// they were asked on will not be checked: a close, a new list and a listing that failed end
    /// them. A file known by an identity that a read of the disk looked up (the info panel's
    /// edit) is written, with that identity checked right before the write
    /// (`ListedFile::check`), and so is a file that is no entry of the list. An entry known by
    /// none may be a folder or no file at all, so it is left out, and told as a failed write.
    pub(crate) fn end_sidecar_writes_waiting_for_the_list(&mut self, ctx: &egui::Context) {
        let (waiting, still_waiting): (Vec<_>, Vec<_>) = (self
            .file_operations
            .take_waiting_sidecar_writes()
            .into_iter())
        .partition(|w| w._writing.is_none());
        self.file_operations.hold_sidecar_writes(still_waiting);
        let mut left_out = 0;
        let mut writes = Vec::new();
        for waiting in waiting {
            let mut files = Vec::new();
            for (k, (file, &is_entry)) in (waiting.files.iter())
                .zip(&waiting.is_unchecked_entry)
                .enumerate()
            {
                match is_entry && file.identity().is_none() {
                    true => left_out += 1,
                    false => files.push((file.clone(), k)),
                }
            }
            writes.push((waiting.activity, files, waiting.write, waiting.report));
        }
        self.send_settled_sidecar_writes(ctx, writes);
        if left_out > 0 {
            self.tell_failed_write(tf!(
                "The list is not yet read, so the metadata edited for {count} was not saved",
                count = count(left_out, "file")
            ));
        }
    }

    /// Returns, for each of `files`, whether the list has it as an entry.
    fn are_list_entries(&self, files: &[ListedFile]) -> Vec<bool> {
        let names: HashSet<&OsStr> = self.list.files().iter().map(OsString::as_os_str).collect();
        let dir = self.folder.dir();
        (files.iter())
            .map(|f| (f.path().strip_prefix(dir)).is_ok_and(|n| names.contains(n.as_os_str())))
            .collect()
    }

    /// Sends the sidecar writes that waited for a rename or for the list's entries to be
    /// checked, once no rename runs: a write of no unchecked entries at once, and the others once
    /// the list is checked. A write asked for on a checked list, also one opened before the one
    /// shown now, has no entries to check, and waits for no later list (#263). An entry that the
    /// checked list no longer has, such as a folder, is left out and told. One it has is sent
    /// with the identity the listing gave it, which the write's thread checks
    /// (`ListedFile::check`). An edit known by the identity its read looked up is left out and
    /// told too when the listing found another file at its name (`ListedFile::settled_on`).
    fn send_sidecar_writes_waiting_for_the_list(&mut self, ctx: &egui::Context) {
        if self.file_operations.is_renaming() {
            return;
        }
        let is_unchecked = self.list.has_unchecked_entries();
        let (waiting, still_waiting): (Vec<_>, Vec<_>) = (self
            .file_operations
            .take_waiting_sidecar_writes()
            .into_iter())
        .partition(|w| !is_unchecked || !w.is_unchecked_entry.contains(&true));
        self.file_operations.hold_sidecar_writes(still_waiting);
        let places: HashMap<&OsStr, usize> = (self.list.files().iter().enumerate())
            .map(|(i, n)| (n.as_os_str(), i))
            .collect();
        let mut left_out = 0;
        let mut writes = Vec::new();
        for waiting in waiting {
            let mut files = Vec::new();
            for (k, (file, &is_entry)) in waiting
                .files
                .iter()
                .zip(&waiting.is_unchecked_entry)
                .enumerate()
            {
                let name = file.path().strip_prefix(self.folder.dir()).ok();
                let found_at = name.and_then(|n| places.get(n.as_os_str()));
                let listed = |&i| self.list.listed_identity(&self.folder, i);
                let settled = found_at.map(listed).and_then(|row| file.settled_on(row));
                match (is_entry, settled) {
                    (false, _) => files.push((file.clone(), k)),
                    (true, Some(settled)) => files.push((settled, k)),
                    (true, None) => left_out += 1,
                }
            }
            writes.push((waiting.activity, files, waiting.write, waiting.report));
        }
        self.send_settled_sidecar_writes(ctx, writes);
        if left_out > 0 {
            self.tell_failed_write(tf!(
                "The metadata edited for {count} was not saved, as the list no longer has them",
                count = count(left_out, "file")
            ));
        }
    }

    /// Sends `writes`, the sidecar writes that waited and are settled, each with its files and
    /// their places among the files it was asked for. They are sent as they are, as they were
    /// settled. Through `write_sidecars`, a write of another list went back to wait for this one.
    fn send_settled_sidecar_writes(&mut self, ctx: &egui::Context, writes: Vec<SettledWrite>) {
        for (activity, files, write, report) in writes {
            let (files, places): (Vec<ListedFile>, Vec<usize>) = files.into_iter().unzip();
            let write =
                move |j: usize, path: &Path| write(*places.get(j).ok_or_else(broke_here)?, path);
            let writes = JobWrites::TheirSidecars;
            self.send_sidecar_write(ctx, (activity, writes), files, write, report);
        }
    }
}

/// The thread for this window's sidecar writes, so keywords, comments, stars and imports land
/// in the order they were made.
fn sidecar_writer() -> &'static mpsc::Sender<crate::files::file_io::QueuedWrite> {
    static WRITER: std::sync::OnceLock<mpsc::Sender<crate::files::file_io::QueuedWrite>> =
        std::sync::OnceLock::new();
    WRITER.get_or_init(crate::files::file_io::start_ordered_worker)
}
