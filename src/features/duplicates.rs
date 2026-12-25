//! Find Duplicates, as in Geeqie: groups of images that are the same file, have the same name,
//! size or dimensions, or look alike. Runs over the images of the list in background threads.

use crate::files::delete_plan::{DeleteEnded, NotDeleted, RanTo, came_back};
use crate::files::file_io::{AsSeen, FileFingerprint, fingerprint, fingerprint_of_file_read};
use crate::files::file_ops::{AsksFirst, Job, Removal};
use crate::support::format::{
    ShownText, count, escaped_file_name, escaped_name, human_size, thousands,
};
use crate::support::lang::tr;
use crate::support::threads;
use crate::support::threads::{Receiving, Took, Working, answer_channel, in_parts};
use crate::ui::file_list::stop_or_stopping;
use crate::ui::menus::{DrawShown, ShownChoice};
use crate::{features::duplicates, tf};
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::hash::Hasher;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Weak};

pub const ALL: [(By, &str); 7] = [
    (By::Checksum, "Checksum (identical files)"),
    (By::Name, "Name"),
    (By::Size, "Size"),
    (By::Dimensions, "Dimensions"),
    (By::Similar(95), "Similarity (high, 95%)"),
    (By::Similar(90), "Similarity (90%)"),
    (By::Similar(85), "Similarity (low, 85%)"),
];

/// The size that the window of Find Duplicates opens in, inside its frame.
const WINDOW_SIZE: [f32; 2] = [620.0, 480.0];

/// Side of the small picture two pictures are compared by.
const SIGNATURE_SIDE: u32 = 16;

#[derive(Clone, Copy, PartialEq)]
pub enum By {
    /// The same content, by checksum (only files of the same size are read).
    Checksum,
    Name,
    Size,
    Dimensions,
    /// Looking alike, at least this many percent.
    Similar(u8),
}

/// A pass of a search, which counts its files from 0 to its own total. `steps` says which
/// passes each way to compare makes.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Step {
    /// The same file reached twice, found by its disk identity. Every search starts with it.
    #[default]
    Identity,
    Sizes,
    Dimensions,
    /// The files of the same size, looked at before their bytes are read.
    Candidates,
    Checksums,
    /// The files of one checksum, compared byte by byte.
    Bytes,
    /// The small pictures that pictures are compared by.
    Signatures,
    Likeness,
}

impl Step {
    /// What the window says while this pass runs.
    fn label(self, done: usize, total: usize) -> ShownText {
        let (done, total) = (thousands(done), thousands(total));
        match self {
            Step::Identity => tf!(
                "Looking for files reached twice… {done} of {total}",
                done,
                total
            ),
            Step::Sizes => tf!("Reading sizes… {done} of {total}", done, total),
            Step::Dimensions => tf!("Reading dimensions… {done} of {total}", done, total),
            Step::Candidates => tf!("Looking at the candidates… {done} of {total}", done, total),
            Step::Checksums => tf!("Reading checksums… {done} of {total}", done, total),
            Step::Bytes => tf!("Comparing byte by byte… {done} of {total}", done, total),
            Step::Signatures => tf!("Reading the pictures… {done} of {total}", done, total),
            Step::Likeness => tf!("Comparing the pictures… {done} of {total}", done, total),
        }
    }

    fn bit(self) -> u32 {
        1 << self as u32
    }
}

/// How far a search is, and a way to stop it.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicUsize,
    pub total: AtomicUsize,
    /// The pass running.
    step: std::sync::Mutex<Step>,
    /// A bit for each `Step` begun.
    begun: AtomicU32,
    pub is_cancelled: AtomicBool,
}

impl Progress {
    /// Starts the pass `step` of `total` files. This is the one place where a pass begins, so
    /// that the pass shown and its count always belong together.
    fn begin(&self, step: Step, total: usize) {
        self.total.store(total, Ordering::Relaxed);
        self.done.store(0, Ordering::Relaxed);
        *threads::lock_even_if_poisoned(&self.step) = step;
        self.begun.fetch_or(step.bit(), Ordering::Relaxed);
    }
}

/// A picture to compare.
struct Picture {
    mean: f32,
    /// Its place in the list.
    at: usize,
    /// The means of its four bands and of its 16 rows.
    bands: [f32; 4],
    rows: [f32; 16],
    signature: Vec<u8>,
}

/// The groups that a search found, with the size of each file in them and the fingerprint it
/// had when the search saw it (`Seen`).
type FoundGroups = (Vec<Vec<PathBuf>>, HashMap<PathBuf, u64>, Seen);

/// What each file of the groups was when the search saw it, or `None` for one that it could not
/// look at. A delete leaves out a file that is no longer so, as it may no longer be what the
/// search found.
type Seen = HashMap<PathBuf, Option<SeenAs>>;

/// A group's checked files, and its unchecked ones with their fingerprints as the search saw
/// them (`FindDuplicates::kept_beside_checked`). An unchecked file has `None` when the search
/// has no fingerprint of it.
type CheckedAndKept = (Vec<PathBuf>, crate::files::file_io::KeptBeside);

/// The fingerprints a file of the groups had when the search saw it. The two differ only for a
/// link: the trash takes the link itself, and the bytes compared are those of the file the link
/// points to.
#[derive(Clone, Copy)]
pub(crate) struct SeenAs {
    /// The fingerprint of the name, which a checked file is trashed by.
    name: FileFingerprint,
    /// The fingerprint of the file whose bytes were read, which an unchecked file is looked at by.
    read: FileFingerprint,
}

/// The Find Duplicates window: what to compare by, the search running and its results.
pub(crate) struct FindDuplicates {
    by: duplicates::By,
    progress: Arc<duplicates::Progress>,
    groups_rx: Receiving<(FoundGroups, Working)>,
    groups: Vec<Vec<PathBuf>>,
    /// (group, file) of each row: the file `usize::MAX` for the group's heading.
    rows: Vec<(usize, usize)>,
    checked: HashSet<PathBuf>,
    /// Images searched, for the line above the results.
    searched: usize,
    /// The size of each file in the groups, looked at with the search in its thread, because
    /// the window's thread does not wait for the disk.
    sizes: HashMap<PathBuf, u64>,
    /// The fingerprints of each file in the groups as the search saw it.
    seen: Seen,
    /// What the groups shown were found by. Only Checksum finds copies; the other ways group
    /// images that may differ, so trashing their files asks first.
    found_by: duplicates::By,
    /// The removal of the checked files that the window warns about, as they may be different
    /// images, while it waits for Move to Trash Anyway or Delete Permanently Anyway.
    warning_before: Option<Removal>,
    /// How the last delete of files that the search found went, until the next search, the next
    /// such delete, or an Undo that brings one of them back.
    result: Option<ShownText>,
    /// The last delete of files that the search found. It is no longer among the jobs once it
    /// has ended.
    delete: Weak<Job>,
}

impl FindDuplicates {
    /// Each group with a checked file and a file left unchecked: its checked files, and the
    /// unchecked ones with their fingerprints as the search saw them. An unchecked file whose
    /// fingerprint the search could not take stays in, so that the look counts it as changed.
    fn kept_beside_checked(&self) -> Vec<CheckedAndKept> {
        let groups = self.groups.iter().map(|group| {
            let (checked, kept): (Vec<&PathBuf>, Vec<&PathBuf>) =
                group.iter().partition(|p| self.checked.contains(*p));
            let kept = (kept.into_iter())
                .map(|p| {
                    (
                        p.clone(),
                        self.seen.get(p).and_then(|seen| Some((*seen)?.read)),
                    )
                })
                .collect::<Vec<_>>();
            (checked.into_iter().cloned().collect::<Vec<_>>(), kept)
        });
        groups
            .filter(|(checked, kept)| !checked.is_empty() && !kept.is_empty())
            .collect()
    }

    /// Returns the line that tells of how many groups no file is left, as every one of them is
    /// checked and goes, or `None` when each group keeps one. Only Checksum's groups are of copies.
    fn none_left(&self) -> Option<ShownText> {
        // A file that the search could not look at is left alone.
        let goes = |p| self.checked.contains(p) && self.seen.get(p).is_some_and(Option::is_some);
        let n = (self.groups.iter().filter(|group| group.iter().all(goes))).count();
        Some(match (n, self.found_by) {
            (0, _) => return None,
            (1, By::Checksum) => tr("No copy is left of 1 group."),
            (_, By::Checksum) => tf!("No copy is left of {n} groups.", n = thousands(n)),
            (1, _) => tr("No file is left of 1 group."),
            (_, _) => tf!("No file is left of {n} groups.", n = thousands(n)),
        })
    }

    /// Shows the delete `job` in the window when any of `paths` was found by the search.
    pub(crate) fn follow_delete(&mut self, paths: &[PathBuf], job: &Arc<Job>) {
        if paths.iter().any(|p| self.seen.contains_key(p)) {
            self.delete = Arc::downgrade(job);
        }
    }

    /// The groups found: their count, the buttons (`buttons`), and the list, where a click on a
    /// name sets `show`. Returns the removal of the checked files that was asked for, one of
    /// those `offered`. While a file job runs (`busy`) the buttons are off, as the groups are put
    /// right when it ends.
    fn results(
        &mut self,
        ui: &mut egui::Ui,
        show: &mut Option<PathBuf>,
        offered: &[Removal],
        busy: bool,
    ) -> Option<Removal> {
        let files: usize = self.groups.iter().map(Vec::len).sum();
        // While a job runs, its line is shown, and the result may be of the delete before it.
        if let Some(result) = self.result.as_ref().filter(|_| !busy) {
            let label = ui.show_label(result);
            crate::support::test_hooks::noted(&label, result);
        }
        ui.show_label(tf!(
            "{groups}, {files}, among {images}",
            groups = count(self.groups.len(), "group"),
            files = count(files, "file"),
            images = count(self.searched, "image")
        ));
        let clicked = ui
            .add_enabled_ui(!busy, |ui| self.buttons(ui, offered))
            .inner;
        let mut asked = clicked.filter(|removal| self.may_go_without_warning(*removal));
        // The trash is no longer offered when the setting was changed under the warning.
        self.warning_before = self.warning_before.filter(|r| offered.contains(r));
        if let Some(removal) = self.warning_before.filter(|_| !busy) {
            asked = self.warning(ui, removal);
        }
        ui.separator();
        let row_h = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(
            ui,
            row_h,
            self.rows.len(),
            |ui, range| {
                for &(g, f) in &self.rows[range] {
                    let group = &self.groups[g];
                    if f == usize::MAX {
                        ui.show_strong(tf!(
                            "Group {n} ({files})",
                            n = g + 1,
                            files = count(group.len(), "file")
                        ));
                        continue;
                    }
                    let path = &group[f];
                    ui.horizontal(|ui| {
                        let mut on = self.checked.contains(path);
                        if crate::ui::menus::checkbox(ui, &mut on, ShownText::default()).changed() {
                            match on {
                                true => self.checked.insert(path.clone()),
                                false => self.checked.remove(path),
                            };
                        }
                        let name = escaped_file_name(path);
                        if crate::ui::menus::link(ui, &name).clicked() {
                            *show = Some(path.clone());
                        }
                        let size = self
                            .sizes
                            .get(path)
                            .map_or_else(ShownText::default, |&s| human_size(s));
                        let folder = escaped_name(path.parent().unwrap_or(path));
                        ui.show_weak(ShownText::join(
                            [&size, &folder],
                            &ShownText::untranslated("  "),
                        ));
                    });
                }
            },
        );
        asked
    }

    /// The buttons that check and uncheck files, and in a row of their own, as they are too wide
    /// for one, those that remove the checked files, one for each removal `offered`. Returns
    /// the removal whose button was clicked.
    fn buttons(&mut self, ui: &mut egui::Ui, offered: &[Removal]) -> Option<Removal> {
        use crate::ui::menus::{button, destructive_button};
        ui.horizontal(|ui| {
            if self.offers_check_all_but_first()
                && button(ui, tr("Check all but the first of each group")).clicked()
            {
                self.checked = (self.groups.iter())
                    .flat_map(|g| g[1..].iter().cloned())
                    .collect();
            }
            if button(ui, tr("Uncheck all")).clicked() {
                self.checked.clear();
            }
        });
        let n = self.checked.len();
        let mut clicked = None;
        ui.horizontal(|ui| {
            for &removal in offered {
                let text = match removal {
                    Removal::Trash => tf!("Move {n} checked to trash…", n),
                    Removal::ForGood => tf!("Delete {n} permanently…", n),
                };
                if destructive_button(ui, n > 0, &text).clicked() {
                    clicked = Some(removal);
                }
            }
        });
        clicked
    }

    /// The warning before `removal` that the checked files may be different images. Returns
    /// `removal` when the user goes on with it.
    fn warning(&mut self, ui: &mut egui::Ui, removal: Removal) -> Option<Removal> {
        ui.show_label(tf!(
            "These groups were found by {by}, so the checked files may be different images, not copies.",
            by = tr(label_of(self.found_by))
        ));
        let anyway = match removal {
            Removal::Trash => tr("Move to Trash Anyway"),
            Removal::ForGood => tr("Delete Permanently Anyway"),
        };
        let goes_on = ui.horizontal(|ui| {
            let goes_on = crate::ui::menus::destructive_button(ui, true, anyway).clicked();
            if goes_on || crate::ui::menus::button(ui, tr("Cancel")).clicked() {
                self.warning_before = None;
            }
            goes_on
        });
        goes_on.inner.then_some(removal)
    }

    pub(crate) fn new() -> Self {
        FindDuplicates {
            by: duplicates::By::Checksum,
            progress: Arc::default(),
            groups_rx: Receiving::none(),
            groups: Vec::new(),
            sizes: HashMap::new(),
            seen: HashMap::new(),
            rows: Vec::new(),
            checked: HashSet::new(),
            searched: 0,
            found_by: duplicates::By::Checksum,
            warning_before: None,
            result: None,
            delete: Weak::new(),
        }
    }

    /// Whether the window offers to check all but the first file of each group. It does only
    /// for groups of identical files, because in the other ways a group's files may be
    /// different images.
    fn offers_check_all_but_first(&self) -> bool {
        self.found_by == By::Checksum
    }

    /// Answers a click on the button of `removal`. Returns whether the checked files may go now,
    /// which they may only when they are copies; otherwise the window warns first.
    fn may_go_without_warning(&mut self, removal: Removal) -> bool {
        self.warning_before = (self.found_by != By::Checksum).then_some(removal);
        self.warning_before.is_none()
    }

    /// Stops the search and leaves it at once. A file being read on a stalled share holds its
    /// thread, which then finishes on its own, and nobody waits for its answer.
    fn stop(&mut self) {
        self.progress.is_cancelled.store(true, Ordering::Relaxed);
        self.groups_rx = Receiving::none();
        self.searched = 0;
    }

    /// Follows the report of a file operation: takes the files that went out of the groups, and
    /// keeps how a delete (`ended`) of the search's files went. The files that were asked for are
    /// `requested`, those that surely went `gone`, and `back` those that an Undo put back from the
    /// trash. A file with nothing at its name leaves the groups too, as it is no copy any more.
    ///
    /// The result is in numbers of the search's files alone, whatever else the delete was asked
    /// for. The search's files are those of `seen`, which keeps the files that left the groups, so
    /// that a file refused by the trash is still known when it is deleted for good, though its
    /// group fell to one.
    pub(crate) fn follow_report(
        &mut self,
        requested: &[PathBuf],
        gone: &[PathBuf],
        ended: Option<&DeleteEnded>,
        back: &[PathBuf],
    ) {
        let taken_away = (ended.iter().flat_map(|ended| &ended.not_deleted))
            .filter(|(_, how)| *how == NotDeleted::NothingAtItsName)
            .map(|(p, _)| p);
        self.remove(
            &gone
                .iter()
                .chain(taken_away)
                .map(PathBuf::as_path)
                .collect(),
        );
        let back: HashSet<&Path> = back.iter().map(PathBuf::as_path).collect();
        if !back.is_empty() && self.seen.keys().any(|p| came_back(&back, p)) {
            self.result = None;
        }
        let is_found = |p: &&PathBuf| self.seen.contains_key(*p);
        let requested = requested.iter().filter(is_found).count();
        if let Some(ended) = ended.filter(|_| requested > 0) {
            let gone = gone.iter().filter(is_found).count();
            let not_deleted = (ended.not_deleted.iter())
                .filter(|(p, _)| is_found(&p))
                .map(|(_, how)| *how);
            let mut told = delete_result(ended, (requested, gone), not_deleted);
            // Told once, at the delete: a Move could empty the groups later, and its Undo would
            // bring the copies back.
            if self.groups.is_empty() {
                told.push(&ShownText::untranslated(" "));
                told.push(&tr("No duplicates left."));
            }
            self.result = Some(told);
        }
    }

    /// Takes the files `gone`, and those in the folders `gone`, out of the groups, and drops each
    /// group left with one file. This is the one place that changes the groups shown, and
    /// afterwards only files in them are checked, as a file in no row cannot be unchecked and has
    /// no kept file to look at. A group that lost its last unchecked file is unchecked, as its
    /// checked files were picked to go beside that one. A group checked in full stays so. A
    /// warning with nothing left to act on goes.
    fn remove(&mut self, gone: &HashSet<&Path>) {
        for group in &mut self.groups {
            let had_a_kept_file = group.iter().any(|p| !self.checked.contains(p));
            group.retain(|p| !p.ancestors().any(|a| gone.contains(a)));
            if had_a_kept_file && group.iter().all(|p| self.checked.contains(p)) {
                group.iter().for_each(|p| {
                    self.checked.remove(p);
                });
            }
        }
        self.groups.retain(|g| g.len() > 1);
        let shown: HashSet<&PathBuf> = self.groups.iter().flatten().collect();
        self.checked.retain(|p| shown.contains(p));
        if self.checked.is_empty() {
            self.warning_before = None;
        }
        self.rows = (self.groups.iter().enumerate())
            .flat_map(|(g, files)| {
                std::iter::once((g, usize::MAX)).chain((0..files.len()).map(move |f| (g, f)))
            })
            .collect();
    }
}

impl crate::App {
    /// The Find Duplicates window: compares the images of the list in the background, and
    /// lists the groups found; checked files can go to the trash or be deleted for good.
    pub(crate) fn duplicates_window(&mut self, ctx: &egui::Context) {
        let Some(mut find_duplicates) = self.find_duplicates.take() else {
            return;
        };
        match find_duplicates.groups_rx.take() {
            Took::Nothing => {}
            Took::Gone => {
                find_duplicates.searched = 0;
                self.tell_background_stopped(tr("Find Duplicates"));
            }
            Took::Answer(((groups, sizes, seen), _pointer)) => {
                // Stopped: no result, not "0 groups" as if every image had been compared.
                if find_duplicates
                    .progress
                    .is_cancelled
                    .load(Ordering::Relaxed)
                {
                    find_duplicates.searched = 0;
                }
                find_duplicates.groups = groups;
                find_duplicates.sizes = sizes;
                find_duplicates.seen = seen;
                find_duplicates.checked.clear();
                find_duplicates.warning_before = None;
                find_duplicates.result = None;
                find_duplicates.remove(&HashSet::new());
            }
        }
        let (mut open, mut start, mut asked, mut show) = (true, false, None, None);
        let busy = self.file_operations.is_any_job_running();
        crate::ui::menus::window(tr("Find Duplicates"))
            .open(&mut open)
            .default_size(WINDOW_SIZE)
            .show(ctx, |ui| {
                crate::ui::menus::framed_buttons(ui);
                ui.horizontal(|ui| {
                    ui.show_label(tf!(
                        "Among the {count} in the list, compare by",
                        count = count(self.list.files().len(), "image")
                    ));
                    egui::ComboBox::from_id_salt("compare by")
                        .selected(tr(label_of(find_duplicates.by)))
                        .show_ui(ui, |ui| {
                            for (by, label) in ALL {
                                crate::ui::menus::choice(
                                    ui,
                                    &mut find_duplicates.by,
                                    by,
                                    tr(label),
                                );
                            }
                        });
                    if find_duplicates.groups_rx.is_some() {
                        if crate::ui::menus::button(ui, tr("Stop")).clicked() {
                            find_duplicates.stop();
                        }
                    } else {
                        let on = self.list.files().len() > 1 && !busy;
                        start = crate::ui::menus::button_enabled(ui, on, tr("Find")).clicked();
                    }
                });
                self.file_job_lines(ctx, ui, &find_duplicates.delete);
                if find_duplicates.groups_rx.is_some() {
                    step_boxes(ui, find_duplicates.found_by, &find_duplicates.progress);
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                    return;
                }
                if find_duplicates.searched == 0 {
                    if !self.folder.recursive() {
                        ui.show_weak(tr(
                            "Include Subfolders This Session in the View menu searches the folders below too.",
                        ));
                    }
                    return;
                }
                let offered = removals_offered(self.config.delete_to_trash);
                asked = find_duplicates.results(ui, &mut show, offered, busy);
            });
        if start {
            self.start_find(ctx, &mut find_duplicates);
        }
        if let Some(path) = show {
            match (0..self.list.files().len()).find(|&i| self.is_file(i, &path)) {
                Some(i) => self.show_file(ctx, i),
                None => self.visit(ctx, path),
            }
        }
        if open {
            self.find_duplicates = Some(find_duplicates);
        } else {
            find_duplicates
                .progress
                .is_cancelled
                .store(true, Ordering::Relaxed);
        }
        if let Some(removal) = asked {
            self.delete_checked(ctx, removal);
        }
    }

    /// Draws the window's own `delete`, with a bar and Stop, until the groups are put right at its
    /// end. While any other job runs, it says that the window's buttons wait.
    fn file_job_lines(&self, ctx: &egui::Context, ui: &mut egui::Ui, delete: &Weak<Job>) {
        let is_own = |job: &Arc<Job>| std::ptr::eq(Arc::as_ptr(job), delete.as_ptr());
        let jobs = self.file_operations.jobs();
        if let Some(job) = jobs.iter().find(|job| is_own(job)) {
            ui.horizontal(|ui| {
                // The count beside the bar, not on it, as in Check Images.
                ui.add(egui::ProgressBar::new(job.progress()).desired_width(200.0));
                ui.show_label(job.line());
                stop_or_stopping(ui, job, |ui| crate::ui::menus::button(ui, tr("Stop")));
            });
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        if !jobs.iter().all(is_own) {
            ui.show_weak(tr("Waits for the file operations in the status bar."));
        }
    }

    /// Find: the images of the list compared by `find_duplicates.by` in the background, with
    /// the busy pointer until the window has the groups.
    fn start_find(&mut self, ctx: &egui::Context, find_duplicates: &mut FindDuplicates) {
        let paths: Vec<PathBuf> = (0..self.list.files().len()).map(|i| self.path(i)).collect();
        let (sender, rx) = answer_channel(&self.busy);
        let (by, progress) = (find_duplicates.by, Arc::new(Progress::default()));
        let (rotate, save) = (self.config.auto_rotate, self.config.save_thumbnails);
        find_duplicates.searched = paths.len();
        find_duplicates.result = None;
        find_duplicates.found_by = by;
        find_duplicates.progress = progress.clone();
        find_duplicates.groups_rx = Receiving::of(rx);
        threads::spawn_answering(sender, ctx, move || {
            let (groups, seen) = find(paths, by, rotate, save, &progress);
            let sizes = (groups.iter().flatten())
                // A size that could not be looked at is left out, never shown as 0 bytes.
                .filter_map(|p| {
                    Some((
                        p.clone(),
                        crate::files::file_io::look_through(p)
                            .metadata()
                            .ok()?
                            .len(),
                    ))
                })
                .collect();
            (groups, sizes, seen)
        });
    }

    /// Removes the checked files of the list, to the trash or for good as `removal` says, through
    /// the usual delete. The trash asks first as the settings say, and a delete for good always
    /// does, as it takes many files at once that nothing brings back. A file that is no longer as
    /// the search saw it (`Seen`) is left out and told, as one edited since may no longer be a
    /// copy. So are the checked files of a group whose unchecked file is no longer as seen, as an
    /// edit of that one may have made it the last copy of the original. Both are looked at in the
    /// delete's thread, just before each file goes (`PickedFingerprints::still_the_one_picked`), so
    /// an edit made while the question is open counts too.
    fn delete_checked(&mut self, ctx: &egui::Context, removal: Removal) {
        let Some(find_duplicates) = &self.find_duplicates else {
            return;
        };
        let names = (find_duplicates.seen.iter())
            .filter_map(|(path, seen)| Some((path.clone(), (*seen)?.name)));
        let mut as_seen = AsSeen {
            names: names.collect(),
            kept_beside: HashMap::new(),
        };
        for (checked, kept) in find_duplicates.kept_beside_checked() {
            let kept = Arc::new(kept);
            (as_seen.kept_beside).extend(checked.into_iter().map(|path| (path, kept.clone())));
        }
        let checked = &find_duplicates.checked;
        let checked_rows: std::collections::BTreeSet<usize> = (0..self.list.files().len())
            .filter(|&i| checked.contains(&self.path(i)))
            .collect();
        // Only when the list still has every checked file, as the delete would otherwise take
        // too few, or none and say nothing (another folder opened since the search).
        if checked_rows.len() != checked.len() {
            return self
                .notice
                .give_error(tr("The checked files are no longer all in the list"));
        }
        let none_left = find_duplicates.none_left();
        let Some(targets) = self.select_for_action(ctx, checked_rows) else {
            return;
        };
        let asks = match removal {
            Removal::Trash => AsksFirst::AsSet,
            Removal::ForGood => AsksFirst::Always,
        };
        self.request_delete_as_seen(ctx, (removal, asks), targets, Some(&as_seen));
        if removal == Removal::ForGood {
            self.dialogs.tell_none_left(none_left);
        }
    }
}

/// Returns the removals that the window has a button for: both, or the delete for good alone when
/// Preferences has "Use no trash at all" on (`delete_to_trash` off).
fn removals_offered(delete_to_trash: bool) -> &'static [Removal] {
    match delete_to_trash {
        true => &[Removal::Trash, Removal::ForGood],
        false => &[Removal::ForGood],
    }
}

/// Returns the text of how a delete, `ended`, of `requested` files went, of which `gone` surely
/// went and the others are as `not_deleted` says. Each number comes from what the delete judged
/// of each file, not from its count of files handled.
fn delete_result(
    ended: &DeleteEnded,
    (requested, gone): (usize, usize),
    not_deleted: impl Iterator<Item = NotDeleted>,
) -> ShownText {
    let (files, some) = (count(requested, "file"), thousands(gone));
    let mut went = match (ended.removal, gone == requested) {
        (Removal::Trash, true) => tf!("{files} moved to the trash.", files),
        (Removal::Trash, false) => tf!("{gone} of {files} moved to the trash.", gone = some, files),
        (Removal::ForGood, true) => tf!("{files} deleted.", files),
        (Removal::ForGood, false) => tf!("{gone} of {files} deleted.", gone = some, files),
    };
    if ended.ran_to == RanTo::AStop {
        went = tf!("Stopped: {result}", result = went);
    }
    let (mut there, mut maybe, mut taken) = (0, 0, 0);
    for how in not_deleted {
        *match how {
            NotDeleted::LeftAlone | NotDeleted::StillThere => &mut there,
            NotDeleted::MayBeThere => &mut maybe,
            NotDeleted::NothingAtItsName => &mut taken,
        } += 1;
    }
    let there = match there {
        0 => None,
        1 => Some(tr("1 is still there.")),
        n => Some(tf!("{n} are still there.", n = thousands(n))),
    };
    let maybe = match maybe {
        0 => None,
        1 => Some(tr("1 may still be there.")),
        n => Some(tf!("{n} may still be there.", n = thousands(n))),
    };
    let taken = match taken {
        0 => None,
        1 => Some(tr("1 is no longer there.")),
        n => Some(tf!("{n} are no longer there.", n = thousands(n))),
    };
    let sentences = [Some(went), there, maybe, taken];
    ShownText::join(sentences.iter().flatten(), &ShownText::untranslated(" "))
}

/// Returns the fingerprints of the name `path` and of the file read through it, or `None` when
/// either look failed. It waits for the disk.
fn seen_as(path: &Path) -> Option<SeenAs> {
    let name = fingerprint(path)?;
    let read = fingerprint_of_file_read(path)?;
    Some(SeenAs { name, read })
}

/// Groups of two or more of `paths` that match `by`, largest groups first, with the fingerprint
/// of each file in them as the search saw it. `rotate` and `save` are passed on to the
/// thumbnails used for similarity.
pub(crate) fn find(
    paths: Vec<PathBuf>,
    by: By,
    rotate: bool,
    save: bool,
    progress: &Progress,
) -> (Vec<Vec<PathBuf>>, Seen) {
    // The files compared by their bytes are looked at before they are read, so that one changed
    // after it was compared is not taken for a copy. The other ways look at the files found.
    let mut read_as: Option<Seen> = None;
    // The same file reached twice, by a link to it, through a linked folder or through a bind
    // mount, would be its own "duplicate", and checked and trashed the only copy would go: each
    // file once. Hard links of one file are one file too, since trashing one frees nothing.
    let ids = on_all_cores(
        &paths,
        progress,
        Step::Identity,
        crate::images::save::disk_identity,
    );
    let mut seen = std::collections::HashSet::new();
    let paths: Vec<PathBuf> = (paths.into_iter().zip(ids))
        .filter_map(|(path, id)| {
            seen.insert(id.unwrap_or_else(|| Err(path.clone())))
                .then_some(path)
        })
        .collect();
    let mut groups = match by {
        By::Name => {
            let names = paths
                .iter()
                .map(|p| p.file_name().map(|n| n.to_owned()))
                .collect();
            groups(paths, names)
        }
        By::Size => {
            let sizes = on_all_cores(&paths, progress, Step::Sizes, size);
            groups(paths, sizes)
        }
        By::Checksum => {
            // Only files of the same size can be the same; most are never read.
            let sizes = on_all_cores(&paths, progress, Step::Sizes, size);
            let candidates: Vec<PathBuf> = groups(paths, sizes).into_iter().flatten().collect();
            let looked = on_all_cores(&candidates, progress, Step::Candidates, seen_as);
            read_as = Some(candidates.iter().cloned().zip(looked).collect());
            let sums = on_all_cores(&candidates, progress, Step::Checksums, |path| {
                checksum(path, progress)
            });
            // The hash only finds them: the files of a group are compared byte by byte, as two
            // that differ could share a 64-bit hash, and these are offered for the trash.
            // A second reading of each file: counted in the progress, and stopped by Cancel.
            let found = groups(candidates, sums);
            progress.begin(Step::Bytes, found.iter().map(Vec::len).sum());
            (found.into_iter())
                .take_while(|_| !progress.is_cancelled.load(Ordering::Relaxed))
                .flat_map(|group| same_contents(group, progress))
                .collect()
        }
        By::Dimensions => {
            let dims = on_all_cores(
                &paths,
                progress,
                Step::Dimensions,
                crate::images::decode::dimensions,
            );
            groups(paths, dims)
        }
        By::Similar(percent) => {
            let signatures = on_all_cores(&paths, progress, Step::Signatures, |path| {
                let thumb = crate::images::thumbs::thumbnail(path, rotate, save, false).ok()?;
                Some(signature(&thumb))
            });
            similar(paths, signatures, percent, progress)
        }
    };
    if progress.is_cancelled.load(Ordering::Relaxed) {
        return (Vec::new(), Seen::new());
    }
    for g in &mut groups {
        g.sort();
    }
    groups.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    let seen = (groups.iter().flatten())
        .map(|path| {
            let seen = match &mut read_as {
                Some(read_as) => read_as.remove(path).flatten(),
                None => seen_as(path),
            };
            (path.clone(), seen)
        })
        .collect();
    (groups, seen)
}

/// The passes a search by `by` makes, in order. `find` begins each of them, also one with
/// nothing to do, and the window draws a box for each.
fn steps(by: By) -> &'static [Step] {
    match by {
        By::Name => &[Step::Identity],
        By::Size => &[Step::Identity, Step::Sizes],
        By::Dimensions => &[Step::Identity, Step::Dimensions],
        By::Checksum => &[
            Step::Identity,
            Step::Sizes,
            Step::Candidates,
            Step::Checksums,
            Step::Bytes,
        ],
        By::Similar(_) => &[Step::Identity, Step::Signatures, Step::Likeness],
    }
}

/// The name of the way `by` to compare, in English as `ALL` has it.
fn label_of(by: By) -> &'static str {
    ALL.iter().find(|a| a.0 == by).map_or("", |a| a.1)
}

/// A box for each pass of a search by `by`: green when done, outlined when running, empty
/// when still to come. Then the running pass and its count.
fn step_boxes(ui: &mut egui::Ui, by: By, progress: &Progress) {
    // egui's visuals have no colour for "done", so the green is fixed, one for each kind of
    // theme. Each stands out at least 3:1 against the window of the dark and the light themes.
    const GREEN_ON_DARK: egui::Color32 = egui::Color32::from_rgb(0x4c, 0xaf, 0x50);
    const GREEN_ON_LIGHT: egui::Color32 = egui::Color32::from_rgb(0x2e, 0x7d, 0x32);
    let running = *threads::lock_even_if_poisoned(&progress.step);
    let begun = progress.begun.load(Ordering::Relaxed);
    let visuals = ui.visuals();
    let green = match visuals.dark_mode {
        true => GREEN_ON_DARK,
        false => GREEN_ON_LIGHT,
    };
    let current = egui::Stroke::new(2.0, visuals.strong_text_color());
    let (faint, empty) = (
        visuals.faint_bg_color,
        visuals.widgets.noninteractive.bg_stroke,
    );
    ui.horizontal(|ui| {
        for &step in steps(by) {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
            let painter = ui.painter();
            if step == running {
                painter.rect_filled(rect, 2.0, faint);
                painter.rect_stroke(rect, 2.0, current, egui::StrokeKind::Inside);
            } else if begun & step.bit() != 0 {
                painter.rect_filled(rect, 2.0, green);
            } else {
                painter.rect_stroke(rect, 2.0, empty, egui::StrokeKind::Inside);
            }
        }
    });
    let (done, total) = (
        progress.done.load(Ordering::Relaxed),
        progress.total.load(Ordering::Relaxed),
    );
    ui.show_label(running.label(done, total));
}

fn size(path: &Path) -> Option<u64> {
    crate::files::file_io::look_through(path)
        .metadata()
        .ok()
        .map(|m| m.len())
}

/// The paths with the same key, in groups of two or more (`None`: left out).
fn groups<K: std::hash::Hash + Eq>(paths: Vec<PathBuf>, keys: Vec<Option<K>>) -> Vec<Vec<PathBuf>> {
    let mut by_key: HashMap<K, Vec<PathBuf>> = HashMap::new();
    for (path, key) in paths.into_iter().zip(keys) {
        if let Some(k) = key {
            by_key.entry(k).or_default().push(path);
        }
    }
    by_key.into_values().filter(|g| g.len() > 1).collect()
}

/// Runs `f` on every path, on all cores, as the pass `step` counted in `progress`. Returns
/// `None` for all once cancelled.
fn on_all_cores<T: Send>(
    paths: &[PathBuf],
    progress: &Progress,
    step: Step,
    f: impl Fn(&Path) -> Option<T> + Sync,
) -> Vec<Option<T>> {
    progress.begin(step, paths.len());
    let next = AtomicUsize::new(0);
    let threads = crate::support::threads::background_threads();
    let worker = || {
        let mut out = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= paths.len() || progress.is_cancelled.load(Ordering::Relaxed) {
                return out;
            }
            // A file that breaks its reader is left out alone, not the worker's whole share of
            // the list with it.
            let found = crate::support::threads::catch_panic(|| f(&paths[i]));
            out.push((i, found.flatten()));
            progress.done.fetch_add(1, Ordering::Relaxed);
        }
    };
    let mut results: Vec<(usize, Option<T>)> = Vec::new();
    // A panic outside the catch of each file is passed on, not taken for no results.
    let workers = (0..threads).map(|_| &worker);
    crate::support::threads::at_once(workers, |out| results.extend(out));
    results.sort_unstable_by_key(|r| r.0);
    let mut all: Vec<Option<T>> = (0..paths.len()).map(|_| None).collect();
    for (i, v) in results {
        all[i] = v;
    }
    all
}

/// `group` split into the files whose bytes are the same, groups of one left out.
/// Counted in `progress` file by file, and stopped by its Cancel: one group may hold thousands.
fn same_contents(group: Vec<PathBuf>, progress: &Progress) -> Vec<Vec<PathBuf>> {
    let mut alike: Vec<Vec<PathBuf>> = Vec::new();
    for path in group {
        if progress.is_cancelled.load(Ordering::Relaxed) {
            break;
        }
        progress.done.fetch_add(1, Ordering::Relaxed);
        match alike
            .iter_mut()
            .find(|a| same_bytes(&a[0], &path, progress))
        {
            Some(a) => a.push(path),
            None => alike.push(vec![path]),
        }
    }
    alike.retain(|a| a.len() > 1);
    alike
}

/// Whether files `a` and `b` hold the same bytes; not when one cannot be read. The answer is
/// false once `p` is cancelled, which is looked at between the reads of a large file.
fn same_bytes(a: &Path, b: &Path, progress: &Progress) -> bool {
    let (Ok(mut a), Ok(mut b)) = (
        crate::images::decode::open_regular(a),
        crate::images::decode::open_regular(b),
    ) else {
        return false;
    };
    let (mut x, mut y) = (vec![0; 1 << 16], vec![0; 1 << 16]);
    loop {
        if progress.is_cancelled.load(Ordering::Relaxed) {
            return false;
        }
        let Ok(n) = a.read(&mut x) else { return false };
        // A read may return less than asked: as much of `b` as `a` gave.
        if b.read_exact(&mut y[..n]).is_err() || x[..n] != y[..n] {
            return false;
        }
        if n == 0 {
            // At the end of both: `b` has no byte more.
            return b.read(&mut y[..1]).is_ok_and(|m| m == 0);
        }
    }
}

/// A 64-bit hash of the whole file. Returns `None` once `p` is cancelled, which is looked at
/// between the reads of a large file.
fn checksum(path: &Path, progress: &Progress) -> Option<u64> {
    let mut file = crate::images::decode::open_regular(path).ok()?;
    let mut hasher = std::hash::DefaultHasher::new();
    let mut buf = vec![0; 1 << 16];
    loop {
        if progress.is_cancelled.load(Ordering::Relaxed) {
            return None;
        }
        match file.read(&mut buf).ok()? {
            0 => return Some(hasher.finish()),
            n => hasher.write(&buf[..n]),
        }
    }
}

/// The picture shrunk to 16×16, its red, green and blue values in a row.
fn signature(img: &image::RgbaImage) -> Vec<u8> {
    let small = image::imageops::resize(
        img,
        SIGNATURE_SIDE,
        SIGNATURE_SIDE,
        image::imageops::FilterType::Triangle,
    );
    small.pixels().flat_map(|p| [p[0], p[1], p[2]]).collect()
}

fn mean(s: &[u8]) -> f32 {
    s.iter().map(|&v| v as f32).sum::<f32>() / s.len() as f32
}

/// The means of `N` equal parts of a signature, top to bottom: four bands, or its 16 rows.
fn part_means<const N: usize>(s: &[u8]) -> [f32; N] {
    let mut each = s.chunks(s.len().div_ceil(N)).map(mean);
    [(); N].map(|_| each.next().unwrap_or(0.0))
}

fn bands(s: &[u8]) -> [f32; 4] {
    part_means(s)
}

/// The sum of the differences of two lists of part means.
fn difference(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum()
}

/// How alike two signatures are, 0–100: 100 less the mean difference of their values.
fn likeness(a: &[u8], b: &[u8]) -> f32 {
    let diff: u32 = a.iter().zip(b).map(|(&x, &y)| x.abs_diff(y) as u32).sum();
    100.0 - diff as f32 * 100.0 / (255.0 * a.len() as f32)
}

/// Whether two signatures are at least `percent` alike, as `likeness` says; given up on, a row
/// at a time, once they differ too much.
fn are_alike(a: &[u8], b: &[u8], percent: u8) -> bool {
    let most = ((100 - percent) as u32 * 255 * a.len() as u32) / 100;
    let mut diff = 0;
    for (x, y) in a.chunks(48).zip(b.chunks(48)) {
        diff += x
            .iter()
            .zip(y)
            .map(|(&p, &q)| p.abs_diff(q) as u32)
            .sum::<u32>();
        if diff > most {
            return false;
        }
    }
    likeness(a, b) >= percent as f32
}

/// Groups of pictures at least `percent` alike, each around its first picture as in Geeqie,
/// so a chain of small changes does not make one long group. Pictures are taken in order of
/// mean value, and each is compared only with those whose mean is close enough to match at
/// all: pictures `percent` alike differ by at most that much in mean too, so none are missed.
/// Within that, the means of the four bands and then of the 16 rows rule out most pairs before
/// all 768 values are compared: their differences add up to at most 4 and 16 times as much.
/// The pairs left are still about n × n / 50 (100,000 photos: 86 s on one thread), so a block of
/// pictures finds its matches on all cores, and the groups are then made in order from them,
/// as one thread would make them.
fn similar(
    paths: Vec<PathBuf>,
    signatures: Vec<Option<Vec<u8>>>,
    percent: u8,
    progress: &Progress,
) -> Vec<Vec<PathBuf>> {
    let mut pictures: Vec<Picture> = (signatures.into_iter().enumerate())
        .filter_map(|(i, s)| {
            let s = s?;
            Some(Picture {
                mean: mean(&s),
                at: i,
                bands: bands(&s),
                rows: part_means(&s),
                signature: s,
            })
        })
        .collect();
    pictures.sort_by(|a, b| a.mean.total_cmp(&b.mean));
    let reach = (100.0 - percent as f32) * 255.0 / 100.0;
    // Those alike enough with `k` after it, of those not in a group when its block began.
    let matches = |k: usize, grouped: &[bool]| -> Vec<usize> {
        let this = &pictures[k];
        let mut out = Vec::new();
        for (n, other) in pictures.iter().enumerate().skip(k + 1) {
            if other.mean - this.mean > reach {
                break;
            }
            // A little room for rounding: these only rule out pairs that cannot match.
            if !grouped[n]
                && difference(&this.bands, &other.bands) <= 4.0 * reach + 0.01
                && difference(&this.rows, &other.rows) <= 16.0 * reach + 0.01
                && are_alike(&this.signature, &other.signature, percent)
            {
                out.push(n);
            }
        }
        out
    };
    progress.begin(Step::Likeness, pictures.len());
    let mut grouped = vec![false; pictures.len()];
    let mut found = Vec::new();
    let threads = crate::support::threads::background_threads();
    // Small while many match (thousands of copies of one picture), so the matches kept for a
    // block stay few; up to 512 pictures once they match few.
    let (mut k, mut block) = (0, 1);
    while k < pictures.len() {
        if progress.is_cancelled.load(Ordering::Relaxed) {
            return Vec::new();
        }
        let ks: Vec<usize> = (k..(k + block).min(pictures.len()))
            .filter(|&k| !grouped[k])
            .collect();
        let matches_kept = group_block(&ks, threads, &mut grouped, &mut found, matches);
        k += block;
        progress
            .done
            .store(k.min(pictures.len()), Ordering::Relaxed);
        block = match matches_kept > 1_000_000 {
            true => (block / 2).max(1),
            false => (block * 2).min(512),
        };
    }
    (found.into_iter())
        .map(|group| {
            group
                .into_iter()
                .map(|n| paths[pictures[n].at].clone())
                .collect()
        })
        .collect()
}

/// Groups the pictures `ks` of one block (in order, from low to high) as one thread would,
/// from their matches found on `threads` at once, and adds the groups to `found`. Returns how
/// many matches were kept at once. A part's matches count even when its first picture went to
/// a group before it, as they were kept all the same, and the next block is chosen by them.
/// A picture that `block_matches` left out, as one before it in its part found it, needs its own
/// matches when another group took that picture. It is then found again on all cores, with
/// the pictures left out after it, rather than on this thread while the others wait.
fn group_block(
    ks: &[usize],
    threads: usize,
    grouped: &mut [bool],
    found: &mut Vec<Vec<usize>>,
    matches: impl Fn(usize, &[bool]) -> Vec<usize> + Sync,
) -> usize {
    let now: &[bool] = grouped;
    let mut each = block_matches(ks, threads, |k| matches(k, now));
    let mut matches_kept: usize = each.iter().flatten().map(Vec::len).sum();
    for i in 0..ks.len() {
        let k = ks[i];
        // Taken by a picture before it in the block: not a group of its own.
        if grouped[k] {
            continue;
        }
        if each[i].is_none() {
            let left: Vec<usize> = (i..ks.len())
                .filter(|&j| each[j].is_none() && !grouped[ks[j]])
                .collect();
            let again: Vec<usize> = left.iter().map(|&j| ks[j]).collect();
            let now: &[bool] = grouped;
            let found_again = block_matches(&again, threads, |k| matches(k, now));
            matches_kept += found_again.iter().flatten().map(Vec::len).sum::<usize>();
            for (j, alike) in left.into_iter().zip(found_again) {
                each[j] = alike;
            }
        }
        // The first of those found again is never left out, as nothing before it is in its part.
        let alike = each[i].take().unwrap_or_default();
        let mut group = vec![k];
        for n in alike {
            if !grouped[n] {
                grouped[n] = true;
                group.push(n);
            }
        }
        if group.len() > 1 {
            found.push(group);
        }
    }
    matches_kept
}

/// `matches` of each of `ks` (in order, from low to high), on `threads` at once; `None` for one
/// that a picture before it in the same part found, which then takes it. Without that, a block
/// of 512 that met 50,000 copies of one picture kept every copy 512 times over.
fn block_matches(
    ks: &[usize],
    threads: usize,
    matches: impl Fn(usize) -> Vec<usize> + Sync,
) -> Vec<Option<Vec<usize>>> {
    in_parts(ks, threads, |part, _| {
        let mut found = std::collections::HashSet::new();
        (part.iter())
            .map(|&k| {
                if found.contains(&k) {
                    return None;
                }
                let alike = matches(k);
                found.extend(alike.iter().copied());
                Some(alike)
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::{DeleteEnded, NotDeleted, RanTo, Removal};
    use crate::support::threads::lock_even_if_poisoned;
    /// Move to Trash with a checked file that the search hides trashes nothing, says why, and
    /// leaves the selection as it was. It said the checked files were no longer in the list,
    /// and the user's selection was gone.
    #[test]
    fn checked_files_the_search_hides_are_not_trashed() {
        let dir = std::env::temp_dir().join(format!("glimt-test-dup-hid-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        app.list
            .set_files(["a.png", "b.png", "c.png"].map(Into::into).to_vec());
        app.list.select([2].into());
        app.list.set_matches(Some(vec![1, 2]));
        let mut find_duplicates = super::FindDuplicates::new();
        find_duplicates.checked = [dir.join("a.png"), dir.join("b.png")].into();
        app.find_duplicates = Some(find_duplicates);
        app.delete_checked(&ctx, Removal::Trash);
        let hides = "The search hides files this would act on: clear it first";
        assert_eq!(
            app.notice.text(),
            Some(crate::support::lang::tr(hides).as_str())
        );
        assert_eq!(app.list.selected(), &[2].into());
        assert!(!app.asking_about_selection());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Move to Trash with checked files that the list no longer has (another folder opened
    /// since the search) trashes nothing, says so, and leaves the selection as it was.
    /// Risk: the click does nothing and says nothing, or clears the user's selection.
    #[test]
    fn checked_files_no_longer_listed_are_told() {
        let dir = std::env::temp_dir().join(format!("glimt-test-dup-gone-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        app.list
            .set_files(["c.png", "d.png"].map(Into::into).to_vec());
        app.list.select([1].into());
        let mut find_duplicates = super::FindDuplicates::new();
        find_duplicates.checked = [dir.join("a.png"), dir.join("b.png")].into();
        app.find_duplicates = Some(find_duplicates);
        app.delete_checked(&ctx, Removal::Trash);
        let gone = "The checked files are no longer all in the list";
        assert_eq!(
            app.notice.text(),
            Some(crate::support::lang::tr(gone).as_str())
        );
        assert_eq!(app.list.selected(), &[1].into());
        assert!(!app.asking_about_selection());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Move to Trash leaves out a checked file that was edited after the search found it, and
    /// says so, as it may no longer be a copy. Before, the delete looked at the files only when
    /// asked, so such a file went to the trash as a copy of the other.
    #[test]
    fn a_file_edited_after_the_search_is_not_trashed_as_a_copy() {
        use crate::support::test_support::{app_on, run_background_until};
        let dir =
            std::env::temp_dir().join(format!("glimt-test-dup-edited-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        image::RgbImage::new(3, 3).save(&a).unwrap();
        std::fs::copy(&a, &b).unwrap();
        let (mut app, ctx) = app_on(&dir);
        assert!(run_background_until(&mut app, &ctx, |a| !a
            .folder
            .is_listing()));
        let mut find_duplicates = super::FindDuplicates::new();
        app.start_find(&ctx, &mut find_duplicates);
        let took = (find_duplicates.groups_rx).wait(std::time::Duration::from_secs(5));
        let super::Took::Answer(((groups, _, seen), pointer)) = took else {
            panic!("no groups");
        };
        drop(pointer);
        assert_eq!(groups, [[a.clone(), b.clone()]]);
        (find_duplicates.groups, find_duplicates.seen) = (groups, seen);
        std::fs::write(&b, "edited").unwrap();
        find_duplicates.checked = [b.clone()].into();
        app.config.confirm_trash = false;
        app.find_duplicates = Some(find_duplicates);
        app.delete_checked(&ctx, Removal::Trash);
        let told = |app: &crate::App| {
            (app.notice.text()).is_some_and(|n| n.contains("b.png") && n.contains("changed"))
        };
        assert!(
            run_background_until(&mut app, &ctx, told),
            "{:?}",
            app.notice.text()
        );
        assert_eq!(std::fs::read(&b).unwrap(), b"edited");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A group whose unchecked file the search has no fingerprint of keeps its checked files,
    /// as nothing can tell that the unchecked one is still a copy (F1-2 of round 3 of the review
    /// before 1.0). Before, that file was left out of the look, and with no other unchecked
    /// file the group's checked ones went to the trash unlooked at.
    #[test]
    fn a_group_whose_unchecked_file_has_no_fingerprint_is_not_trashed() {
        let (a, b) = (
            PathBuf::from("/dup-unseen/a.png"),
            PathBuf::from("/dup-unseen/b.png"),
        );
        let mut find_duplicates = super::FindDuplicates::new();
        find_duplicates.groups = vec![vec![a.clone(), b.clone()]];
        find_duplicates.checked = [b.clone()].into();
        let groups = find_duplicates.kept_beside_checked();
        assert_eq!(groups.len(), 1, "the group is not looked at");
        assert!(!crate::files::file_io::are_as_seen(&groups[0].1));
    }

    /// The look at an unchecked file that is a link looks at the file the link points to, whose
    /// bytes the search compared, so an edit of that file keeps the checked copy (F1-1 of round 3
    /// of the review before 1.0). Before, it looked at the link itself, which an edit of its
    /// target leaves as it was, and the copy, now the only one of the original, was trashed.
    #[test]
    fn a_copy_whose_original_behind_a_link_was_edited_is_not_trashed() {
        let dir = std::env::temp_dir().join(format!("glimt-test-dup-link-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("elsewhere")).unwrap();
        let (original, copy, link) = (
            dir.join("elsewhere/original.png"),
            dir.join("copy.png"),
            dir.join("link.png"),
        );
        std::fs::write(&original, "the same bytes").unwrap();
        std::fs::write(&copy, "the same bytes").unwrap();
        std::os::unix::fs::symlink(&original, &link).unwrap();
        let progress = super::Progress::default();
        let paths = vec![copy.clone(), link.clone()];
        let (groups, seen) = super::find(paths, super::By::Checksum, false, false, &progress);
        assert_eq!(groups, [[copy.clone(), link.clone()]]);
        let mut find_duplicates = super::FindDuplicates::new();
        (find_duplicates.groups, find_duplicates.seen) = (groups, seen);
        find_duplicates.checked = [copy.clone()].into();
        std::fs::write(&original, "edited by its own path").unwrap();
        let groups = find_duplicates.kept_beside_checked();
        assert!(!crate::files::file_io::are_as_seen(&groups[0].1));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Move to Trash leaves out the checked copy of a group whose unchecked file was edited
    /// after the search, also while the question was open, and says so, as the copy may now be
    /// the last of the original. Before, only the checked files were looked at, so the copy went
    /// to the trash, and then the unchecked one was looked at before the question only.
    #[test]
    fn a_copy_whose_original_was_edited_is_not_trashed() {
        use crate::support::test_support::{app_on, run_background_until};
        let dir = std::env::temp_dir().join(format!("glimt-test-dup-kept-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        image::RgbImage::new(3, 3).save(&a).unwrap();
        std::fs::copy(&a, &b).unwrap();
        let (mut app, ctx) = app_on(&dir);
        assert!(run_background_until(&mut app, &ctx, |a| !a
            .folder
            .is_listing()));
        let mut find_duplicates = super::FindDuplicates::new();
        app.start_find(&ctx, &mut find_duplicates);
        let took = (find_duplicates.groups_rx).wait(std::time::Duration::from_secs(5));
        let super::Took::Answer(((groups, _, seen), pointer)) = took else {
            panic!("no groups");
        };
        drop(pointer);
        (find_duplicates.groups, find_duplicates.seen) = (groups, seen);
        find_duplicates.checked = [b.clone()].into();
        app.config.confirm_trash = true;
        app.find_duplicates = Some(find_duplicates);
        app.delete_checked(&ctx, Removal::Trash);
        assert!(app.modal_open(), "no question");
        // The original is edited while the question is open.
        std::fs::write(&a, "edited").unwrap();
        let (found, picked) = app.asked_targets().unwrap();
        app.delete_now(&ctx, crate::files::file_ops::Removal::Trash, found, picked);
        let told = |app: &crate::App| {
            (app.notice.text()).is_some_and(|n| n.contains("another file of its group"))
        };
        assert!(
            run_background_until(&mut app, &ctx, told),
            "{:?}",
            app.notice.text()
        );
        assert!(run_background_until(&mut app, &ctx, |app| !app.working()));
        assert!(b.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Find Duplicates tells how a delete of its files went by what the delete judged of each,
    /// not by how many files it handled.
    /// Risk: the user cannot tell whether every duplicate is gone (#421), or is told so when a
    /// file is still there.
    #[test]
    fn the_result_tells_how_a_delete_went() {
        use crate::files::delete_plan::NotDeleted::{
            LeftAlone, MayBeThere, NothingAtItsName, StillThere,
        };
        use Removal::{ForGood, Trash};
        let told = |removal, ran_to, gone: usize, not_deleted: &[NotDeleted]| {
            let ended = DeleteEnded {
                removal,
                ran_to,
                not_deleted: Vec::new(),
            };
            let asked = (gone + not_deleted.len(), gone);
            super::delete_result(&ended, asked, not_deleted.iter().copied()).to_string()
        };
        let end = RanTo::TheEnd;
        assert_eq!(
            told(Trash, end, 1200, &[]),
            "1,200 files moved to the trash."
        );
        assert_eq!(told(ForGood, end, 1, &[]), "1 file deleted.");
        assert_eq!(
            told(Trash, end, 4, &[StillThere, LeftAlone]),
            "4 of 6 files moved to the trash. 2 are still there."
        );
        assert_eq!(
            told(ForGood, end, 0, &[MayBeThere, MayBeThere]),
            "0 of 2 files deleted. 2 may still be there."
        );
        assert_eq!(
            told(Trash, end, 1, &[StillThere, MayBeThere, NothingAtItsName]),
            "1 of 4 files moved to the trash. 1 is still there. 1 may still be there. 1 is no \
             longer there."
        );
        assert_eq!(
            told(ForGood, end, 1, &[NothingAtItsName, NothingAtItsName]),
            "1 of 3 files deleted. 2 are no longer there."
        );
        assert_eq!(
            told(Trash, RanTo::AStop, 1, &[StillThere]),
            "Stopped: 1 of 2 files moved to the trash. 1 is still there."
        );
    }

    /// An `App` on a folder of its own named after `name`, with a.png and its copy b.png found by
    /// Find Duplicates and b.png checked.
    fn copies_found(
        name: &str,
    ) -> (
        crate::App,
        egui::Context,
        super::FindDuplicates,
        [PathBuf; 2],
    ) {
        use crate::support::test_support::{app_on, contract_folder, run_background_until};
        let dir = contract_folder(name).join("copies");
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        image::RgbImage::new(3, 3).save(&a).unwrap();
        std::fs::copy(&a, &b).unwrap();
        let (mut app, ctx) = app_on(&dir);
        assert!(run_background_until(&mut app, &ctx, |a| !a
            .folder
            .is_listing()));
        let progress = super::Progress::default();
        let paths = vec![a.clone(), b.clone()];
        let (groups, seen) = super::find(paths, super::By::Checksum, false, false, &progress);
        let mut found = super::FindDuplicates::new();
        (found.groups, found.seen) = (groups, seen);
        found.checked = [b.clone()].into();
        (app, ctx, found, [a, b])
    }

    /// Delete permanently in Find Duplicates asks also with "Confirm permanent file delete" off,
    /// while Shift+Delete then asks nothing, and the answer deletes the checked copy for good.
    /// Risk: one click deletes thousands of files that nothing brings back (#422).
    #[test]
    fn the_permanent_button_always_asks() {
        use crate::support::test_support::run_background_until;
        let (mut app, ctx, found, [a, b]) = copies_found("dup-for-good");
        app.config.confirm_delete = false;
        app.find_duplicates = Some(found);
        app.delete_checked(&ctx, Removal::ForGood);
        assert!(app.modal_open() && b.exists(), "no question");
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        let input = egui::RawInput {
            events: vec![enter],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| app.confirm_delete_dialog(ui.ctx()));
        assert!(!app.modal_open(), "Enter did not answer");
        assert!(run_background_until(&mut app, &ctx, |app| !app.working()));
        assert!(a.exists() && !b.exists());
        let result = (app.find_duplicates.as_ref()).and_then(|f| f.result.as_ref());
        let result = result.map(|t| t.to_string());
        assert_eq!(
            result.as_deref(),
            Some("1 file deleted. No duplicates left.")
        );
        app.request_delete(&ctx, Removal::ForGood);
        assert!(!app.modal_open(), "Shift+Delete asks");
        assert!(run_background_until(&mut app, &ctx, |app| !app.working()));
        assert!(!a.exists());
        let dir = a.parent().and_then(Path::parent).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A file that is gone takes with it the checks that its group was made for: those of a group
    /// left with one file, which is shown no more, and those of a group whose last unchecked file
    /// it was. A group checked in full keeps its checks, as after a refusal of some of its files.
    /// Risk: the permanent button deletes a file that is in no row, or every copy of an original,
    /// though the user kept one (round 1 of the audit of 0.127.0).
    #[test]
    fn a_file_gone_unchecks_what_was_kept_beside_it() {
        let paths = |names: &str| -> Vec<PathBuf> {
            (names.chars())
                .map(|n| PathBuf::from(format!("/dup/{n}")))
                .collect()
        };
        let mut wrong = Vec::new();
        // (the groups, the files checked, those gone, those checked afterwards)
        for (groups, checked, gone, left) in [
            // The kept file is deleted from the main list: its copy is in no row any more.
            (&["ab", "cd"][..], "bd", "a", "d"),
            // The trash took one of a group checked in full and refused the other.
            (&["ab", "cd"], "abd", "a", "d"),
            // The kept file of three goes, and both copies left were checked.
            (&["abc", "de"], "bce", "a", "e"),
            // One of a group checked in full goes, and the two left were picked to go too.
            (&["abc"], "abc", "a", "bc"),
            // A checked file goes, and the kept one is still there.
            (&["abc"], "bc", "b", "c"),
        ] {
            let mut window = super::FindDuplicates::new();
            window.groups = groups.iter().map(|g| paths(g)).collect();
            window.checked = paths(checked).into_iter().collect();
            window.warning_before = Some(Removal::ForGood);
            window.follow_report(&[], &paths(gone), None, &[]);
            let left: std::collections::HashSet<PathBuf> = paths(left).into_iter().collect();
            if window.checked != left || window.warning_before.is_none() {
                wrong.push(format!("{groups:?} {checked} {gone}: {:?}", window.checked));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        // The last checked file goes from the window, and the warning about it with it.
        let mut window = super::FindDuplicates::new();
        window.groups = vec![paths("ab")];
        window.checked = paths("b").into_iter().collect();
        window.warning_before = Some(Removal::ForGood);
        window.follow_report(&[], &paths("a"), None, &[]);
        assert_eq!(window.warning_before, None);
    }

    /// Delete permanently leaves the checked copy alone when it was edited since the search,
    /// before the question or while it was open, and when the file kept beside it was, or was
    /// deleted while the question was open.
    /// Risk: an edited photo, or the last copy of an original, is deleted for good (#422).
    #[test]
    fn the_permanent_button_leaves_a_changed_copy_alone() {
        use crate::support::test_support::run_background_until;
        // (the case, the file changed, whether before the question, its new bytes or deleted)
        let changes = [
            ("kept-before", 0, true, Some("edited")),
            ("kept", 0, false, Some("edited")),
            ("kept-deleted", 0, false, None),
            ("before", 1, true, Some("edited")),
            ("meanwhile", 1, false, Some("edited")),
        ];
        for (case, at, is_before, new_bytes) in changes {
            let change = |file: &Path| match new_bytes {
                Some(bytes) => std::fs::write(file, bytes),
                None => std::fs::remove_file(file),
            };
            let (mut app, ctx, found, files) = copies_found(&format!("dup-changed-{case}"));
            if is_before {
                change(&files[at]).unwrap();
            }
            app.find_duplicates = Some(found);
            app.delete_checked(&ctx, Removal::ForGood);
            if !is_before {
                change(&files[at]).unwrap();
            }
            let (targets, picked) = app.asked_targets().unwrap();
            app.delete_now(&ctx, Removal::ForGood, targets, picked);
            assert!(run_background_until(&mut app, &ctx, |app| !app.working()));
            let told = app.notice.text().unwrap_or_default();
            assert!(files[1].exists(), "{case}: {told}");
            assert!(told.contains("b.png") && told.contains("changed"), "{told}");
            let dir = files[0].parent().and_then(Path::parent).unwrap();
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    /// With "Use no trash at all" on, the window offers the delete for good alone, and a warning
    /// open for the trash goes. With the trash in use it offers both.
    /// Risk: Find Duplicates fills a trash that the user turned off.
    #[test]
    fn no_trash_button_without_a_trash() {
        use super::removals_offered;
        assert_eq!(removals_offered(true), [Removal::Trash, Removal::ForGood]);
        assert_eq!(removals_offered(false), [Removal::ForGood]);
        let ctx = egui::Context::default();
        let mut found = super::FindDuplicates::new();
        found.found_by = super::By::Name;
        for (offered, warned) in [(true, Some(Removal::Trash)), (false, None)] {
            found.warning_before = Some(Removal::Trash);
            let _ = ctx.run_ui(Default::default(), |ui| {
                let asked = found.results(ui, &mut None, removals_offered(offered), false);
                assert_eq!(asked, None);
            });
            assert_eq!(found.warning_before, warned);
        }
    }

    /// Both rows of buttons fit in the window as it opens, in every language and with a
    /// five-digit count, so that it does not open wider than it is meant to.
    #[test]
    fn the_buttons_fit_the_window_in_every_language() {
        use crate::support::lang;
        let (app, ctx) = crate::support::test_support::app_on(Path::new("/none"));
        drop(app);
        let mut wide = Vec::new();
        for code in std::iter::once("en").chain(lang::LANGUAGES.iter().map(|l| l.0)) {
            lang::set_language_of_this_test(code);
            let mut found = super::FindDuplicates::new();
            found.checked = (0..10_000)
                .map(|i| PathBuf::from(format!("/{i}")))
                .collect();
            let mut width = 0.0;
            let _ = ctx.run_ui(Default::default(), |ui| {
                ui.scope(|ui| {
                    found.buttons(ui, super::removals_offered(true));
                    width = ui.min_rect().width();
                });
            });
            if width > super::WINDOW_SIZE[0] {
                wide.push(format!("{code}: {width}"));
            }
        }
        lang::set_language_of_this_test(lang::ENGLISH);
        assert!(wide.is_empty(), "too wide: {wide:?}");
    }

    /// The question that comes after the trash refused a checked copy, as on a network share,
    /// carries the unchecked file as the search saw it, so that an edit of it while that question
    /// is open keeps the copy.
    /// Risk: the last copy of an original is deleted for good.
    #[test]
    fn a_copy_the_trash_refused_stays_when_its_original_was_edited() {
        use crate::support::test_support::{SimulatedShare, app_on, run_background_until};
        let dir =
            std::env::temp_dir().join(format!("glimt-test-dup-refused-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        image::RgbImage::new(3, 3).save(&a).unwrap();
        std::fs::copy(&a, &b).unwrap();
        let (mut app, ctx) = app_on(&dir);
        assert!(run_background_until(&mut app, &ctx, |a| !a
            .folder
            .is_listing()));
        let progress = super::Progress::default();
        let paths = vec![a.clone(), b.clone()];
        let (groups, seen) = super::find(paths, super::By::Checksum, false, false, &progress);
        let mut find_duplicates = super::FindDuplicates::new();
        (find_duplicates.groups, find_duplicates.seen) = (groups, seen);
        find_duplicates.checked = [b.clone()].into();
        let share = SimulatedShare::over(&dir);
        share.mounts_nfs_at(&dir);
        // The trash cannot take the file: its rename is a link here, which fails.
        share.cannot_rename_in_one_step();
        share.link_fails(&b, libc::EIO);
        app.config.confirm_trash = false;
        app.find_duplicates = Some(find_duplicates);
        app.delete_checked(&ctx, Removal::Trash);
        assert!(
            run_background_until(&mut app, &ctx, |app| app.modal_open()),
            "no question: {:?}",
            app.notice.text()
        );
        std::fs::write(&a, "edited").unwrap();
        let (found, picked) = app.asked_targets().unwrap();
        app.notice.clear();
        app.delete_now(&ctx, Removal::ForGood, found, picked);
        assert!(run_background_until(&mut app, &ctx, |app| !app.working()));
        assert!(b.exists(), "the copy was deleted for good");
        let told = app.notice.text().unwrap_or_default();
        assert!(told.contains("another file of its group"), "{told}");
        drop(share);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The result follows the reports of deletes of the files that the search found, whoever
    /// started them, and no other. Each step here is one report after the one before it.
    /// Risk: an old result stays beside a newer delete or an Undo, or "No duplicates left." is
    /// told while a group is left.
    #[test]
    fn the_result_follows_the_deletes_of_the_searchs_files() {
        use crate::files::delete_plan::NotDeleted::{MayBeThere, NothingAtItsName};
        let p = |n: &str| PathBuf::from(format!("/dup/{n}"));
        let mut window = super::FindDuplicates::new();
        window.groups = vec![vec![p("a"), p("b")], vec![p("c"), p("d")]];
        let print = (None, 1, (2, 3));
        window.seen = ["a", "b", "c", "d"]
            .map(|n| {
                let seen = super::SeenAs {
                    name: print,
                    read: print,
                };
                // The search could not look at "c".
                (p(n), (n != "c").then_some(seen))
            })
            .into();
        let mut report = |removal, gone: &[&str], left: &[(&str, NotDeleted)], back: &[&str]| {
            let gone: Vec<PathBuf> = gone.iter().map(|n| p(n)).collect();
            let not_deleted: Vec<_> = left.iter().map(|(n, how)| (p(n), *how)).collect();
            let requested: Vec<PathBuf> = (gone.iter().cloned())
                .chain(not_deleted.iter().map(|(p, _)| p.clone()))
                .collect();
            let back: Vec<PathBuf> = back.iter().map(|n| p(n)).collect();
            let ended = (!requested.is_empty()).then_some(DeleteEnded {
                removal,
                ran_to: RanTo::TheEnd,
                not_deleted,
            });
            window.follow_report(&requested, &gone, ended.as_ref(), &back);
            window.result.as_ref().map(|t| t.to_string())
        };
        // Both files of a group were asked for, from the main list too, beside another file.
        let refused = [("b", MayBeThere)];
        let one_left = Some("1 of 2 files moved to the trash. 1 may still be there.".to_owned());
        assert_eq!(
            report(Removal::Trash, &["a", "other"], &refused, &[]),
            one_left
        );
        // A delete of other files, and an Undo of them, change nothing.
        assert_eq!(report(Removal::Trash, &["other"], &[], &[]), one_left);
        assert_eq!(report(Removal::Trash, &[], &[], &["other"]), one_left);
        // The delete for good of the file refused, whose group is gone, takes the place.
        assert_eq!(
            report(Removal::ForGood, &["b"], &[], &[]).as_deref(),
            Some("1 file deleted.")
        );
        // Another program took one of the last group.
        assert_eq!(
            report(Removal::Trash, &[], &[("c", NothingAtItsName)], &[]).as_deref(),
            Some("0 of 1 file moved to the trash. 1 is no longer there. No duplicates left.")
        );
        // An Undo that brings a file of the search back, or a folder of them.
        assert_eq!(report(Removal::Trash, &[], &[], &["a"]), None);
        assert!(report(Removal::Trash, &["d"], &[], &[]).is_some());
        assert_eq!(report(Removal::Trash, &[], &[], &[""]), None);
        // Move Folder to Trash takes the folder's files out of the groups (#426).
        window.groups = vec![
            vec![p("sub/a"), p("sub/b")],
            vec![p("sub/a"), p("c"), p("d")],
        ];
        window.follow_report(&[p("sub")], &[p("sub")], None, &[]);
        assert_eq!(window.groups, [[p("c"), p("d")]]);
    }

    /// A Move to Trash of checked files, and its Undo, reach the result in the window through
    /// the job's own reports.
    /// Risk: the report of a job leaves out what the result is told from.
    #[test]
    fn a_delete_and_its_undo_reach_the_result() {
        use crate::support::test_support::{app_on, run_background_until};
        let dir = std::env::temp_dir().join(format!("glimt-test-dup-told-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let pid = std::process::id();
        let (a, b) = (
            dir.join(format!("a{pid}.png")),
            dir.join(format!("b{pid}.png")),
        );
        image::RgbImage::new(3, 3).save(&a).unwrap();
        std::fs::copy(&a, &b).unwrap();
        let (mut app, ctx) = app_on(&dir);
        assert!(run_background_until(&mut app, &ctx, |a| !a
            .folder
            .is_listing()));
        let progress = super::Progress::default();
        let (groups, seen) = super::find(
            vec![a.clone(), b.clone()],
            super::By::Checksum,
            false,
            false,
            &progress,
        );
        let mut window = super::FindDuplicates::new();
        (window.groups, window.seen) = (groups, seen);
        app.find_duplicates = Some(window);
        let at = (0..2).find(|&i| app.is_file(i, &b)).unwrap();
        let targets = crate::model::selection::Targets::at(vec![at]);
        app.delete_targets(&ctx, Removal::Trash, targets, None);
        let result = |app: &crate::App| {
            let window = app.find_duplicates.as_ref().unwrap();
            window.result.as_ref().map(|t| t.to_string())
        };
        assert!(run_background_until(&mut app, &ctx, |app| !app.working()));
        assert_eq!(
            result(&app).as_deref(),
            Some("1 file moved to the trash. No duplicates left.")
        );
        app.undo(&ctx);
        assert!(run_background_until(&mut app, &ctx, |app| !app.working() && b.exists()));
        assert_eq!(result(&app), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The question before a delete for good says of how many groups no file is left.
    /// Risk: every copy of a photo is deleted for good without a word that none stays.
    #[test]
    fn the_question_tells_of_groups_with_no_file_left() {
        use crate::support::test_support::texts_drawn;
        let (mut app, ctx, found, [a, b]) = copies_found("dup-none-left");
        app.find_duplicates = Some(found);
        let mut told = |checked: &[&PathBuf], by| {
            let found = app.find_duplicates.as_mut().unwrap();
            found.checked = checked.iter().map(|&p| p.clone()).collect();
            found.found_by = by;
            app.delete_checked(&ctx, Removal::ForGood);
            let mut draw =
                || texts_drawn(&ctx, Vec::new(), |ui| app.confirm_delete_dialog(ui.ctx()));
            draw();
            let texts = draw().into_iter().map(|(text, _)| text);
            texts.filter(|t| t.starts_with("No ")).collect::<Vec<_>>()
        };
        assert!(told(&[&b], super::By::Checksum).is_empty());
        let all = [&a, &b];
        assert_eq!(
            told(&all, super::By::Checksum),
            ["No copy is left of 1 group."]
        );
        assert_eq!(told(&all, super::By::Size), ["No file is left of 1 group."]);
        std::fs::remove_dir_all(a.parent().and_then(Path::parent).unwrap()).unwrap();
    }

    /// The window shows its own delete, whose Stop leaves a copy beside it alone, and only says
    /// that its buttons wait for the copy.
    /// Risk: a Stop in the window also ends a copy started elsewhere (#427).
    #[test]
    fn the_window_stops_only_its_own_delete() {
        use crate::support::test_support::{
            click_at, middle_of, run_background_until, texts_drawn,
        };
        let (mut app, ctx, found, [_, b]) = copies_found("dup-own-job");
        let copies = crate::files::file_ops::JobWrites::Copies;
        let copying = app.start_job_of("Copying", 3, copies, Vec::new()).unwrap();
        let stop = copying.offer_stop();
        let draw = |app: &mut crate::App, events| {
            texts_drawn(&ctx, events, |ui| app.duplicates_window(ui.ctx()))
        };
        app.find_duplicates = Some(found);
        app.config.confirm_trash = false;
        // The delete waits for this lock, with its Stop.
        let lock = crate::metadata::xmp::lock_sidecar(&b);
        draw(&mut app, Vec::new());
        let texts = draw(&mut app, Vec::new());
        middle_of(&texts, "Waits for the file operations");
        let is_drawn = |start: &str| texts.iter().any(|(t, _)| t.starts_with(start));
        assert!(!is_drawn("Copying") && !is_drawn("Stop"), "{texts:?}");
        app.delete_checked(&ctx, Removal::Trash);
        draw(&mut app, Vec::new());
        let texts = draw(&mut app, Vec::new());
        middle_of(&texts, "Deleting 0 of 1…");
        draw(&mut app, click_at(middle_of(&texts, "Stop")));
        middle_of(&draw(&mut app, Vec::new()), "Stopping…");
        assert!(!copying.was_stopped());
        drop((lock, stop, copying));
        assert!(run_background_until(&mut app, &ctx, |app| !app.working()));
        let dir = b.parent().and_then(Path::parent).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Only groups of identical files offer to check all but the first, and go at once.
    /// Groups by name, size, dimensions or likeness hold different images, and two clicks
    /// sent hundreds of them to the trash without a word when confirming was off.
    #[test]
    fn only_copies_go_without_a_warning() {
        use super::By;
        for by in [
            By::Checksum,
            By::Name,
            By::Size,
            By::Dimensions,
            By::Similar(95),
        ] {
            let mut find_duplicates = super::FindDuplicates::new();
            find_duplicates.found_by = by;
            let copies = by == By::Checksum;
            assert_eq!(find_duplicates.offers_check_all_but_first(), copies);
            for removal in [Removal::Trash, Removal::ForGood] {
                assert_eq!(find_duplicates.may_go_without_warning(removal), copies);
                let warned = (!copies).then_some(removal);
                assert_eq!(find_duplicates.warning_before, warned);
            }
        }
    }

    /// One file that breaks its reader is left out alone; every other file keeps its result,
    /// and the count of files done still reaches the total.
    #[test]
    fn a_broken_file_costs_only_itself() {
        let paths: Vec<std::path::PathBuf> = (0..40).map(|i| format!("/p/{i}").into()).collect();
        let p = super::Progress::default();
        let got = super::on_all_cores(&paths, &p, super::Step::Sizes, |path| {
            match path.ends_with("7") {
                true => panic!("a reader that breaks"),
                false => Some(1),
            }
        });
        assert_eq!(got.len(), 40);
        assert_eq!(got.iter().filter(|g| g.is_none()).count(), 1);
        assert!(got[7].is_none() && got[8].is_some());
    }

    /// Files of one hash are grouped only when their bytes are the same.
    #[test]
    fn compares_the_bytes() {
        let dir = std::env::temp_dir().join(format!("glimt-test-bytes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<std::path::PathBuf> = ["a", "b", "c"].iter().map(|n| dir.join(n)).collect();
        std::fs::write(&files[0], vec![7u8; 100_000]).unwrap();
        std::fs::write(&files[1], vec![7u8; 100_000]).unwrap();
        let mut other = vec![7u8; 100_000];
        other[99_999] = 8;
        std::fs::write(&files[2], other).unwrap();
        let groups = super::same_contents(files.clone(), &super::Progress::default());
        assert_eq!(groups, [files[..2].to_vec()]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// One file reached by two paths whose real paths differ, through a bind mount or a hard
    /// link, is no duplicate of itself, so "all but the first" never checks its only copy.
    #[test]
    fn one_file_reached_twice_is_one_file() {
        let dir = std::env::temp_dir().join(format!("glimt-test-twice-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<std::path::PathBuf> = ["a", "b", "c"].iter().map(|n| dir.join(n)).collect();
        std::fs::write(&files[0], vec![7u8; 1000]).unwrap();
        std::fs::hard_link(&files[0], &files[1]).unwrap();
        std::fs::write(&files[2], vec![7u8; 1000]).unwrap();
        let p = super::Progress::default();
        let (groups, _) = super::find(files.clone(), super::By::Checksum, false, false, &p);
        assert_eq!(groups, [vec![files[0].clone(), files[2].clone()]]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Stop leaves a file being read, and the search, at once: the reads look at Cancel, and
    /// the window no longer waits for the thread's answer.
    #[test]
    fn stop_leaves_at_once() {
        let dir = std::env::temp_dir().join(format!("glimt-test-stop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a");
        std::fs::write(&file, vec![7u8; 100_000]).unwrap();
        let p = super::Progress::default();
        assert!(super::checksum(&file, &p).is_some());
        assert!(super::same_bytes(&file, &file, &p));
        p.is_cancelled.store(true, Ordering::Relaxed);
        assert!(super::checksum(&file, &p).is_none());
        assert!(!super::same_bytes(&file, &file, &p));
        std::fs::remove_dir_all(dir).unwrap();
        let mut find_duplicates = FindDuplicates::new();
        let (_tx, rx) = std::sync::mpsc::channel();
        find_duplicates.groups_rx = Receiving::of(rx);
        find_duplicates.searched = 5;
        find_duplicates.stop();
        assert!(
            find_duplicates
                .progress
                .is_cancelled
                .load(Ordering::Relaxed)
        );
        assert!(!find_duplicates.groups_rx.is_some() && find_duplicates.searched == 0);
    }

    /// The size beside each file found comes with the groups from the search's thread. Before,
    /// the window's thread looked at each file as its row was drawn, which a share that stopped
    /// answering held for ever. The busy pointer shows from the start of the search until the
    /// window has taken the groups; before, the search ran without it.
    #[test]
    fn the_sizes_come_with_the_groups() {
        let dir = std::env::temp_dir().join(format!("glimt-test-dup-sizes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        image::RgbImage::new(3, 3).save(&a).unwrap();
        std::fs::copy(&a, &b).unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        let mut find_duplicates = FindDuplicates::new();
        app.start_find(&ctx, &mut find_duplicates);
        assert!(app.busy.load(Ordering::Relaxed) > 0);
        let took = find_duplicates
            .groups_rx
            .wait(std::time::Duration::from_secs(5));
        let Took::Answer(((groups, sizes, _), pointer)) = took else {
            panic!("no groups");
        };
        drop(pointer);
        let start = std::time::Instant::now();
        while app.busy.load(Ordering::Relaxed) > 0 && start.elapsed().as_secs() < 5 {
            std::thread::yield_now();
        }
        assert_eq!(app.busy.load(Ordering::Relaxed), 0);
        assert_eq!(groups.len(), 1);
        let size = std::fs::metadata(&a).unwrap().len();
        assert_eq!((sizes[&a], sizes[&b]), (size, size));
        std::fs::remove_dir_all(dir).unwrap();
    }

    use super::*;

    /// The band and row means never rule out a pair that is alike enough.
    #[test]
    fn bands_never_miss_a_match() {
        let mut seed = 1u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        };
        for _ in 0..2000 {
            let a: Vec<u8> = (0..768).map(|_| next()).collect();
            // Changed by up to ±40 here and there, more in one band than the others.
            let b: Vec<u8> = (a.iter().enumerate())
                .map(|(i, &v)| match (i < 192, next() % 3) {
                    (true, 0) => v.saturating_add(next() % 40),
                    (_, 1) => v.saturating_sub(next() % 20),
                    _ => v,
                })
                .collect();
            let alike = likeness(&a, &b);
            let apart: f32 = (bands(&a).iter().zip(bands(&b)))
                .map(|(x, y)| (x - y).abs())
                .sum();
            let reach = (100.0 - alike) * 255.0 / 100.0;
            assert!(apart <= 4.0 * reach + 0.01, "{apart} > 4 × {reach}");
            let rows = super::difference(&part_means::<16>(&a), &part_means::<16>(&b));
            assert!(rows <= 16.0 * reach + 0.01, "{rows} > 16 × {reach}");
        }
    }

    /// A block that meets 5,000 copies of one picture keeps them once for each part, not once
    /// for each picture of the block: a picture found by one before it in its part is not
    /// compared again.
    #[test]
    fn a_block_keeps_a_crowd_once_a_part() {
        let ks: Vec<usize> = (0..512).collect();
        let each = block_matches(&ks, 4, |k| (k + 1..5000).collect());
        let kept: Vec<usize> = (each.iter().flatten()).map(Vec::len).collect();
        assert_eq!(kept, [4999, 4871, 4743, 4615]);
        assert_eq!(each.len(), 512);
    }

    /// The matches kept for a part count toward the next block's size also when the part's
    /// first picture went to a group before it: here 4 takes 1,000 that are never replayed.
    #[test]
    fn a_block_counts_what_its_parts_held() {
        let ks: Vec<usize> = (0..8).collect();
        let mut grouped = vec![false; 2000];
        let mut found = Vec::new();
        let matches_kept = group_block(&ks, 2, &mut grouped, &mut found, |k, _| match k {
            0 => vec![4],
            4 => (1000..2000).collect(),
            _ => Vec::new(),
        });
        assert_eq!(found, [[0, 4]]);
        assert_eq!(matches_kept, 1001);
    }

    /// Pictures left out of a part, as its first picture found them, are found again on all
    /// cores when another group takes that first picture, not one at a time on this thread.
    #[test]
    fn matches_left_out_are_found_again_in_parallel() {
        let ks: Vec<usize> = (0..8).collect();
        let mut grouped = vec![false; 8];
        let mut found = Vec::new();
        let on = std::sync::Mutex::new(Vec::new());
        let here = std::thread::current().id();
        group_block(&ks, 2, &mut grouped, &mut found, |k, _| {
            if k > 4 {
                lock_even_if_poisoned(&on).push(std::thread::current().id());
            }
            match k {
                0 => vec![4],
                4 => vec![5, 6, 7],
                5 => vec![6],
                _ => Vec::new(),
            }
        });
        assert_eq!(found, [[0, 4], [5, 6]]);
        let on = on.into_inner().unwrap();
        assert!(!on.is_empty() && !on.contains(&here), "{on:?}");
    }

    /// Groups made on all cores are those one thread makes comparing every pair, also with
    /// thousands of copies of one picture and pictures that chain.
    #[test]
    fn groups_as_one_thread_makes_them() {
        let mut seed = 5u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed >> 16
        };
        // Pictures, and near copies of the one before.
        let mut sigs: Vec<Option<Vec<u8>>> = Vec::new();
        for k in 0..3000 {
            let sig: Vec<u8> = match (k % 3, sigs.last()) {
                (2, Some(Some(last))) => last
                    .iter()
                    .map(|&v| v.saturating_add((next() % 12) as u8))
                    .collect(),
                _ => {
                    // Of a few brightnesses, each row its own.
                    let base = 60 + (next() % 4) as i32 * 40;
                    let rows: Vec<i32> = (0..16).map(|_| (next() % 200) as i32 - 100).collect();
                    (0..768)
                        .map(|i| (base + rows[i / 48]).clamp(0, 255) as u8)
                        .collect()
                }
            };
            sigs.push(Some(sig));
        }
        // Then 2,000 copies of one, and one that could not be read.
        let first = sigs[0].clone();
        sigs.extend((0..2000).map(|_| first.clone()));
        sigs.push(None);
        let paths: Vec<PathBuf> = (0..sigs.len()).map(|i| format!("/p/{i}").into()).collect();
        for percent in [95, 90, 85] {
            let got = similar(paths.clone(), sigs.clone(), percent, &Progress::default());
            // One thread, every pair, in the same order of means.
            let mut pictures: Vec<(f32, usize)> = (sigs.iter().enumerate())
                .filter_map(|(i, s)| Some((mean(s.as_ref()?), i)))
                .collect();
            pictures.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut grouped = vec![false; pictures.len()];
            let mut want = Vec::new();
            for k in 0..pictures.len() {
                if grouped[k] {
                    continue;
                }
                let mut group = vec![paths[pictures[k].1].clone()];
                for n in k + 1..pictures.len() {
                    let (a, b) = (sigs[pictures[k].1].as_ref(), sigs[pictures[n].1].as_ref());
                    if !grouped[n] && likeness(a.unwrap(), b.unwrap()) >= percent as f32 {
                        grouped[n] = true;
                        group.push(paths[pictures[n].1].clone());
                    }
                }
                if group.len() > 1 {
                    want.push(group);
                }
            }
            assert!(want.len() > 10, "{percent}%: {} groups", want.len());
            assert_eq!(got, want, "{percent}%");
        }
    }

    /// Similarity on many pictures, timed: run by hand with photos in GLIMT_PHOTOS, as
    /// `GLIMT_PHOTOS=~/Pictures cargo test --release similarity_at_scale -- --ignored
    /// --nocapture`. Each picture is a crop of one of them at its own place and size, so each has
    /// a photo's light and shapes, and few are alike.
    #[test]
    #[ignore]
    fn similarity_at_scale() {
        let dir = std::env::var("GLIMT_PHOTOS").expect("GLIMT_PHOTOS, a folder of photos");
        let photos: Vec<image::RgbaImage> = (walkdir_images(std::path::Path::new(&dir)).iter())
            .filter_map(|p| image::open(p).ok())
            .map(|i| i.thumbnail(256, 256).to_rgba8())
            .filter(|i| i.width().min(i.height()) > 32)
            .collect();
        println!("{} photos", photos.len());
        let mut seed = 13u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed >> 8
        };
        for n in [5_000, 20_000, 50_000, 100_000] {
            let sigs: Vec<Option<Vec<u8>>> = (0..n)
                .map(|k| {
                    let photo = &photos[k % photos.len()];
                    let (w, h) = photo.dimensions();
                    let side = 32 + next() % (w.min(h) - 32);
                    let (x, y) = (next() % (w - side + 1), next() % (h - side + 1));
                    Some(signature(
                        &image::imageops::crop_imm(photo, x, y, side, side).to_image(),
                    ))
                })
                .collect();
            let paths: Vec<PathBuf> = (0..n).map(|i| format!("/p/{i}").into()).collect();
            for percent in [95, 90, 85] {
                let start = std::time::Instant::now();
                let groups = similar(paths.clone(), sigs.clone(), percent, &Progress::default());
                println!(
                    "{n:>7} {percent}%: {:>6.0} ms, {} groups",
                    start.elapsed().as_secs_f64() * 1000.0,
                    groups.len()
                );
            }
        }
    }

    /// `find` by similarity over every file in `GLIMT_PHOTOS`, on all threads: the signatures
    /// made, then read from the thumbnail cache.
    #[test]
    #[ignore]
    fn find_similar_at_scale() {
        let dir = std::env::var("GLIMT_PHOTOS").expect("GLIMT_PHOTOS, a folder of photos");
        let paths = walkdir_images(std::path::Path::new(&dir));
        let n = paths.len();
        // Saved to the cache the first time and read from it the second.
        for _ in 0..2 {
            let start = std::time::Instant::now();
            let (groups, _) = find(
                paths.clone(),
                By::Similar(90),
                true,
                true,
                &Progress::default(),
            );
            let s = start.elapsed().as_secs_f64();
            println!(
                "{n} files: {s:.1} s, {:.2} ms each, {} groups",
                s * 1000.0 / n as f64,
                groups.len()
            );
        }
    }

    /// The JPEG and PNG files in `dir` and below.
    fn walkdir_images(dir: &std::path::Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(walkdir_images(&p));
            } else if (p.extension().and_then(|e| e.to_str()))
                .is_some_and(|e| matches!(e.to_lowercase().as_str(), "jpg" | "jpeg" | "png"))
            {
                out.push(p);
            }
        }
        out
    }

    /// Every search begins each pass that the window draws a box for, and no other, and ends
    /// in the last of them.
    #[test]
    fn a_search_makes_the_passes_the_window_shows() {
        let dir = std::env::temp_dir().join(format!("glimt-test-steps-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<PathBuf> = ["a.png", "b.png"].iter().map(|n| dir.join(n)).collect();
        image::RgbaImage::from_pixel(8, 8, image::Rgba([9, 0, 0, 255]))
            .save(&files[0])
            .unwrap();
        std::fs::copy(&files[0], &files[1]).unwrap();
        for (by, _) in ALL {
            let p = Progress::default();
            find(files.clone(), by, false, false, &p);
            let all = steps(by).iter().fold(0, |bits, s| bits | s.bit());
            assert_eq!(p.begun.load(Ordering::Relaxed), all, "{:?}", steps(by));
            assert_eq!(
                Some(&*threads::lock_even_if_poisoned(&p.step)),
                steps(by).last()
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn finds_duplicates() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-find_duplicates-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let (a, b, c, d) = (
            dir.join("a.png"),
            dir.join("sub/a.png"),
            dir.join("c.png"),
            dir.join("d.png"),
        );
        let gradient =
            image::RgbaImage::from_fn(64, 48, |x, _| image::Rgba([x as u8 * 4, 0, 0, 255]));
        gradient.save(&a).unwrap();
        std::fs::copy(&a, &b).unwrap();
        // c looks like a but is another file; d is something else.
        image::RgbaImage::from_fn(64, 48, |x, y| {
            image::Rgba([x as u8 * 4, (y == 0) as u8, 0, 255])
        })
        .save(&c)
        .unwrap();
        image::RgbaImage::from_pixel(64, 48, image::Rgba([0, 0, 255, 255]))
            .save(&d)
            .unwrap();
        let all = vec![a.clone(), b.clone(), c.clone(), d.clone()];
        let p = Progress::default();
        assert_eq!(
            find(all.clone(), By::Checksum, false, false, &p).0,
            [[a.clone(), b.clone()]]
        );
        assert_eq!(
            find(all.clone(), By::Name, false, false, &p).0,
            [[a.clone(), b.clone()]]
        );
        assert_eq!(
            find(all.clone(), By::Dimensions, false, false, &p).0.len(),
            1
        );
        assert_eq!(
            find(all.clone(), By::Similar(95), false, false, &p).0,
            [[a.clone(), c, b]]
        );
        assert_eq!(p.done.load(Ordering::Relaxed), 4);
        // A link to a is not a duplicate of it.
        let link = dir.join("0link.png");
        std::os::unix::fs::symlink(&a, &link).unwrap();
        let linked = vec![a.clone(), link, d.clone()];
        assert!(find(linked, By::Checksum, false, false, &p).0.is_empty());
        // Nor is a reached through a linked folder.
        let folder = dir.join("linked");
        std::os::unix::fs::symlink(&dir, &folder).unwrap();
        let twice = vec![a.clone(), folder.join("a.png"), d.clone()];
        assert!(find(twice, By::Checksum, false, false, &p).0.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
