//! Edit → Check Sidecars: the images of the list or the selection whose sidecars lack stars,
//! keywords, a comment or an alt text that the image or Glimt has, and the writing of those.

use crate::files::file_io::ListedFile;
use crate::metadata::xmp::{self, FilledIn, Lacking, SidecarFields};
use crate::support::format::{ShownText, count, escaped_name, thousands};
use crate::support::lang::tr;
use crate::support::threads::{self, Receiving, Took, Working, answer_channel};
use crate::tf;
use crate::ui::menus::{DrawShown, ShownTip, button, button_enabled, checkbox, radio_choice};
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

/// The RAW types whose metadata Glimt does not read, as they are no TIFFs.
const RAW_NOT_READ: &[&str] = &["cr3", "raf", "crw", "mrw", "x3f"];

/// The types that are no RAW whose metadata Glimt reads, by extension, each with its name here.
const IMAGES_READ: &[(&str, &str)] = &[
    ("jpg", "JPEG"),
    ("jpeg", "JPEG"),
    ("jpe", "JPEG"),
    ("jfif", "JPEG"),
    ("png", "PNG"),
    ("tif", "TIFF"),
    ("tiff", "TIFF"),
    ("webp", "WEBP"),
    ("gif", "GIF"),
];

/// The Check Sidecars window: what to look in, the check and what it found.
pub(crate) struct CheckSidecars {
    in_selection: bool,
    types: Vec<TypeInList>,
    /// What `types` was counted of: the files, the search's version, the selected files, and
    /// when only those are looked in.
    counted_of: Option<(usize, usize, Option<usize>)>,
    /// The fields to show and write.
    fields: SidecarFields,
    check: Option<SidecarCheck>,
    /// Whether the window asks before it writes.
    asks: bool,
    /// How the write of each file went, by its place in `SidecarCheck::found`.
    written_rx: Receiving<(usize, Result<FilledIn, ShownText>)>,
    /// How many sidecars the last write changed or made.
    written: Option<usize>,
}

/// A file type among the files looked in.
pub(super) struct TypeInList {
    name: String,
    files: usize,
    /// Whether Glimt reads the metadata in such a file.
    pub(super) is_read: bool,
    is_raw: bool,
}

/// A check that runs or has ended.
struct SidecarCheck {
    done: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    total: usize,
    found_rx: Receiving<(Vec<Checked>, Working)>,
    /// The files whose sidecars lack something, in the list's order.
    found: Vec<(ListedFile, Lacking)>,
    /// The files that could not be read or written, each with why.
    failed: Vec<(PathBuf, ShownText)>,
    /// How many of `failed`, the first ones, the check could not read.
    unread: usize,
    /// The places in `found` that lack one of the fields chosen, and how many of them have no
    /// sidecar.
    chosen: (Vec<usize>, usize),
    /// How many of `found` have a comment that no write puts in (`Lacking::comment_left_out`).
    left_out: usize,
}

/// A file whose sidecar lacks something, or that could not be read.
type Checked = (ListedFile, Result<Lacking, ShownText>);

impl Default for CheckSidecars {
    fn default() -> Self {
        CheckSidecars {
            in_selection: false,
            types: Vec::new(),
            counted_of: None,
            fields: SidecarFields::ALL,
            check: None,
            asks: false,
            written_rx: Receiving::none(),
            written: None,
        }
    }
}

impl CheckSidecars {
    /// Stops the check, because its window closed or the list it checks is gone.
    pub(crate) fn stop(&self) {
        if let Some(check) = &self.check {
            check.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Takes how the writes went. A file written leaves the results, unless it lacks a field
    /// that was not chosen, and one that failed is listed with why.
    fn take_written(&mut self) {
        let Some(check) = &mut self.check else {
            return;
        };
        let (mut is_changed, mut has_ended) = (false, false);
        loop {
            let (k, result) = match self.written_rx.next() {
                Took::Nothing => break,
                Took::Gone => {
                    has_ended = true;
                    break;
                }
                Took::Answer(answer) => answer,
            };
            is_changed = true;
            let (file, lacking) = &mut check.found[k];
            match result {
                Ok((left, is_written)) => {
                    *self.written.get_or_insert(0) += usize::from(is_written);
                    *lacking = left;
                }
                Err(e) => {
                    check.failed.push((file.path().to_path_buf(), e));
                }
            }
        }
        if has_ended {
            // The places that the writes answer by hold until the last answer.
            check.found.retain(|(_, lacking)| is_to_be_told(lacking));
        }
        if is_changed || has_ended {
            check.choose(self.fields);
        }
    }

    /// Draws what to look in and the file types.
    fn scope(&mut self, ui: &mut egui::Ui, [listed, selected]: [usize; 2], changed: &mut String) {
        ui.show_label(tr("Look in"));
        let all = tf!("The {count} in the list", count = count(listed, "image"));
        radio_choice(ui, &mut self.in_selection, false, all);
        let some = tf!("The {n} selected", n = thousands(selected));
        ui.add_enabled_ui(selected > 0, |ui| {
            radio_choice(ui, &mut self.in_selection, true, some);
        });
        ui.show_label(tr("File types"));
        ui.horizontal_wrapped(|ui| {
            for kind in &self.types {
                let name = escaped_name(Path::new(&kind.name));
                let text = crate::untranslated!("{name} ({n})", name, n = thousands(kind.files));
                let mut on = kind.is_read && is_on(kind, changed);
                ui.add_enabled_ui(kind.is_read, |ui| {
                    if checkbox(ui, &mut on, text).changed() {
                        toggle_type(changed, &kind.name);
                    }
                });
            }
        });
        if self.types.iter().any(|kind| !kind.is_read) {
            ui.show_weak(tr(
                "The types in grey are not checked, as Glimt does not read their metadata.",
            ));
        }
    }

    /// Draws the check's progress and what it found. Returns the file clicked, and sets `write`
    /// when the user said yes to the writing.
    fn results(&mut self, ui: &mut egui::Ui, busy: bool, write: &mut bool) -> Option<PathBuf> {
        let check = self.check.as_mut()?;
        let (done, is_checking) = (check.done.load(Ordering::Relaxed), check.found_rx.is_some());
        ui.horizontal(|ui| {
            let progress = done as f32 / check.total.max(1) as f32;
            ui.add(egui::ProgressBar::new(progress).desired_width(260.0));
            ui.show_label(tf!(
                "{done} of {total}",
                done = thousands(done),
                total = thousands(check.total)
            ));
            if is_checking && button(ui, tr("Stop")).clicked() {
                check.stop.store(true, Ordering::Relaxed);
            }
        });
        if is_checking {
            let again = std::time::Duration::from_millis(200);
            ui.ctx().request_repaint_after(again);
            return None;
        }
        if done < check.total {
            ui.show_label(tf!(
                "Stopped: {done} of {total}",
                done = thousands(done),
                total = thousands(check.total)
            ));
        }
        if let Some(n) = self.written {
            ui.show_label(tf!("Sidecars written: {n}", n = thousands(n)));
        }
        let writing = self.written_rx.is_some();
        ui.add_enabled_ui(!writing, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.show_label(tr("Missing:"));
                let before = self.fields;
                checkbox(ui, &mut self.fields.stars, tr("Stars"));
                let together = tr(
                    "A sidecar with neither keywords nor a comment gets both, as it \
                     would otherwise hide the other in the image.",
                );
                checkbox(ui, &mut self.fields.keywords, tr("Keywords")).tip(&together);
                checkbox(ui, &mut self.fields.comment, tr("Comment")).tip(&together);
                checkbox(ui, &mut self.fields.alt_text, tr("Alt text"));
                if self.fields != before {
                    check.choose(self.fields);
                    self.asks = false;
                }
            });
        });
        let (rows, new) = (check.chosen.0.len(), check.chosen.1);
        let left_out = if self.fields.comment {
            check.left_out
        } else {
            0
        };
        if left_out > 0 {
            ui.show_label(tf!(
                "Comments left out, as they would hide the keywords in the image: {n}",
                n = thousands(left_out)
            ));
        }
        match rows {
            0 if left_out > 0 => {}
            // Said only of files that were all looked at.
            0 if done == check.total && check.failed.is_empty() => {
                ui.show_label(tr("No sidecar lacks any of these."));
            }
            0 => {}
            n => {
                ui.show_label(tf!(
                    "Sidecars that lack some of these: {n}",
                    n = thousands(n)
                ));
            }
        }
        if writing {
            ui.show_weak(tr("Waits for the file operations in the status bar."));
        } else if self.asks && rows > 0 {
            ui.show_strong(tf!(
                "Make {new} new sidecars and add to {old}? The image files are not changed.",
                new = thousands(new),
                old = thousands(rows - new)
            ));
            ui.horizontal(|ui| {
                *write = button_enabled(ui, !busy, tr("Write")).clicked();
                self.asks = !button(ui, tr("Cancel")).clicked() && !*write;
            });
        } else if rows > 0 {
            self.asks = button_enabled(ui, !busy, tr("Write Sidecars…")).clicked();
        }
        check.rows(ui, self.fields)
    }
}

impl SidecarCheck {
    /// Takes what the check found, once it has ended. Returns false when its thread died.
    fn take_found(&mut self, fields: SidecarFields) -> bool {
        let checked = match self.found_rx.take() {
            Took::Nothing => return true,
            Took::Gone => return false,
            Took::Answer((checked, _pointer)) => checked,
        };
        for (file, lacking) in checked {
            match lacking {
                Ok(lacking) => self.found.push((file, lacking)),
                Err(e) => self.failed.push((file.path().to_path_buf(), e)),
            }
        }
        self.unread = self.failed.len();
        self.choose(fields);
        true
    }

    /// Finds the files that lack one of `fields`, once for each change, and not in each frame.
    fn choose(&mut self, fields: SidecarFields) {
        let chosen: Vec<usize> = (self.found.iter().enumerate())
            .filter(|(_, (_, lacking))| lacking.has_any_of(fields))
            .map(|(k, _)| k)
            .collect();
        let is_new = |k: &&usize| !self.found[**k].1.has_sidecar;
        let new = chosen.iter().filter(is_new).count();
        self.chosen = (chosen, new);
        let is_left_out = |(_, lacking): &&(ListedFile, Lacking)| lacking.comment_left_out;
        self.left_out = self.found.iter().filter(is_left_out).count();
    }

    /// Draws a row for each file chosen, and for each that failed. Returns the file clicked.
    fn rows(&self, ui: &mut egui::Ui, fields: SidecarFields) -> Option<PathBuf> {
        let mut clicked = None;
        let height = ui.text_style_height(&egui::TextStyle::Body) + 4.0;
        let (failed, chosen) = (self.failed.len(), &self.chosen.0);
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(
            ui,
            height,
            failed + chosen.len(),
            |ui, rows| {
                for row in rows {
                    let (path, text) = match self.failed.get(row) {
                        Some((path, why)) => {
                            let name = escaped_name(path.file_name().unwrap_or_default());
                            let text = match why.as_str().contains(name.as_str()) {
                                true => why.clone(),
                                false => crate::untranslated!("{name}: {why}", name, why),
                            };
                            (path.as_path(), text)
                        }
                        None => {
                            let (file, lacking) = &self.found[chosen[row - failed]];
                            let path = file.path();
                            (path, row_text(path, lacking, fields))
                        }
                    };
                    let row = crate::ui::menus::selectable(ui, false, &text);
                    if row.tip(escaped_name(path)).clicked() {
                        clicked = Some(path.to_path_buf());
                    }
                }
            },
        );
        clicked
    }
}

impl crate::App {
    // ---- Windows: Check Sidecars ----

    /// The Check Sidecars window: looks for what the sidecars lack, which changes nothing, and
    /// writes it once the user says yes.
    pub(crate) fn check_sidecars_window(&mut self, ctx: &egui::Context) {
        let Some(mut window) = self.dialogs.check_sidecars().take() else {
            return;
        };
        if let Some(check) = &mut window.check
            && check.found_rx.is_some()
            && !check.take_found(window.fields)
        {
            window.check = None;
            self.tell_background_stopped(tr("Check Sidecars"));
        }
        if window.written_rx.is_some() {
            window.take_written();
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        window.in_selection &= !self.list.selected().is_empty();
        self.count_types(&mut window);
        let counts = [
            self.list
                .matches()
                .map_or(self.list.files().len(), <[usize]>::len),
            self.list.selected().len(),
        ];
        let busy = self.file_operations.is_any_job_running();
        let types_before = self.config.check_sidecars_types.clone();
        let asked_before = window.asks;
        let (mut open, mut start, mut write, mut show) = (true, false, false, None);
        crate::ui::menus::window(tr("Check Sidecars"))
            .open(&mut open)
            .default_size([560.0, 480.0])
            .show(ctx, |ui| {
                crate::ui::menus::framed_buttons(ui);
                let is_at_work = window.written_rx.is_some()
                    || window.check.as_ref().is_some_and(|c| c.found_rx.is_some());
                let changed = &mut self.config.check_sidecars_types;
                ui.add_enabled_ui(!is_at_work, |ui| {
                    window.scope(ui, counts, changed);
                    let any =
                        (window.types.iter()).any(|kind| kind.is_read && is_on(kind, changed));
                    start = button_enabled(ui, any, tr("Check")).clicked();
                });
                show = window.results(ui, busy, &mut write);
            });
        if self.config.check_sidecars_types != types_before {
            self.config.save();
        }
        // The write refuses the entries of a list not yet checked (`ListedFile::check`).
        if start && self.is_list_checked() {
            self.start_check_sidecars(ctx, &mut window);
        }
        if window.asks && !asked_before {
            self.take_own_stars_anew(&mut window);
        }
        if write {
            self.write_what_sidecars_lack(ctx, &mut window);
        }
        if let Some(path) = show {
            match (0..self.list.files().len()).find(|&i| self.is_file(i, &path)) {
                Some(i) => self.show_file(ctx, i),
                None => self.visit(ctx, path),
            }
        }
        match open {
            true => *self.dialogs.check_sidecars() = Some(window),
            false => window.stop(),
        }
    }

    /// The places in the list that the window looks in: the selected ones, or those the list
    /// shows, as no action writes to a file that the search hides.
    fn places_to_check(&self, in_selection: bool) -> Vec<usize> {
        match (in_selection, self.list.matches()) {
            (true, _) => self.list.selected().iter().copied().collect(),
            (false, Some(matches)) => matches.to_vec(),
            (false, None) => (0..self.list.files().len()).collect(),
        }
    }

    /// Counts the file types of what the window looks in, when that changed.
    /// shortcut: another selection of as many files keeps the counts shown; the check itself
    /// always takes the files as they are when it starts.
    fn count_types(&self, window: &mut CheckSidecars) {
        let of = (
            self.list.files().len(),
            self.list.matches_version(),
            (window.in_selection).then(|| self.list.selected().len()),
        );
        if window.counted_of == Some(of) {
            return;
        }
        window.counted_of = Some(of);
        let mut files = std::collections::BTreeMap::<&str, usize>::new();
        let places = self.places_to_check(window.in_selection);
        let mut by_extension = std::collections::HashMap::<&std::ffi::OsStr, usize>::new();
        for i in places {
            let extension = Path::new(&self.list.files()[i]).extension();
            *by_extension
                .entry(extension.unwrap_or_default())
                .or_default() += 1;
        }
        let named: Vec<(TypeInList, usize)> = (by_extension.into_iter())
            .map(|(extension, n)| (type_of(extension), n))
            .collect();
        for (kind, n) in &named {
            *files.entry(&kind.name).or_default() += n;
        }
        let mut types: Vec<TypeInList> = Vec::new();
        for (name, n) in files {
            if let Some((kind, _)) = named.iter().find(|(kind, _)| kind.name == name) {
                types.push(TypeInList {
                    name: name.to_owned(),
                    files: n,
                    ..*kind
                });
            }
        }
        types.sort_by_key(|kind| (!kind.is_read, !kind.is_raw));
        window.types = types;
    }

    /// Check: reads the files of the chosen types and their sidecars in background threads.
    fn start_check_sidecars(&mut self, ctx: &egui::Context, window: &mut CheckSidecars) {
        // An edit in the info panel is sent to be written first. The check may still read its
        // file before that write, and Write then leaves what the sidecar got meanwhile.
        self.save_metadata_edit(ctx);
        let changed = self.config.check_sidecars_types.clone();
        let mut files = Vec::new();
        for i in self.places_to_check(window.in_selection) {
            let extension = Path::new(&self.list.files()[i]).extension();
            let kind = type_of(extension.unwrap_or_default());
            if kind.is_read && is_on(&kind, &changed) {
                let file = self.listed_file(i);
                let own_stars = self.own_stars(file.path());
                files.push((file, own_stars));
            }
        }
        let (tx, found) = answer_channel(&self.busy);
        let check = SidecarCheck {
            done: Arc::default(),
            stop: Arc::default(),
            total: files.len(),
            found_rx: Receiving::of(found),
            found: Vec::new(),
            failed: Vec::new(),
            unread: 0,
            chosen: Default::default(),
            left_out: 0,
        };
        let (done, stop) = (check.done.clone(), check.stop.clone());
        threads::spawn_answering(tx, ctx, move || {
            threads::in_parts(&files, threads::small_alloc_threads(), |part, _| {
                let mut checked = Vec::new();
                for (file, own_stars) in part {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    // One file that breaks its reader takes no other's answer with it.
                    let lacking = crate::images::decode::catch_panic_as_error(|| {
                        #[cfg(test)]
                        threads::panic_in_a_test_at(file.path());
                        xmp::lacking(file.path(), *own_stars)
                    });
                    let is_whole = |l: &Lacking| !is_to_be_told(l);
                    if !lacking.as_ref().is_ok_and(is_whole) {
                        checked.push((file.clone(), lacking));
                    }
                    done.fetch_add(1, Ordering::Relaxed);
                }
                checked
            })
        });
        window.check = Some(check);
        window.asks = false;
        window.written = None;
    }

    /// The stars Glimt has for the file at `path`, or `None` when those inside the image count.
    #[cfg(feature = "marks")]
    pub(super) fn own_stars(&mut self, path: &Path) -> Option<u8> {
        let own = self.marks.get(path);
        crate::metadata::marks::decides_the_stars(own).then_some(own.1)
    }

    #[cfg(not(feature = "marks"))]
    pub(super) fn own_stars(&mut self, _: &Path) -> Option<u8> {
        None
    }

    /// Has the rows and the question tell the stars that Glimt has now, which are the ones
    /// written, as the user may have changed them since the check.
    fn take_own_stars_anew(&mut self, window: &mut CheckSidecars) {
        if let Some(check) = &mut window.check {
            for (file, lacking) in &mut check.found {
                lacking.take_own_stars(self.own_stars(file.path()));
            }
            check.choose(window.fields);
        }
    }

    /// Write: the fields chosen go into the sidecars that lack them, through the one thread that
    /// writes sidecars. Each file's result comes back to the window. Glimt's own stars are taken
    /// anew, as the user may have changed them since the check.
    fn write_what_sidecars_lack(&mut self, ctx: &egui::Context, window: &mut CheckSidecars) {
        let Some(check) = &mut window.check else {
            return;
        };
        check.failed.truncate(check.unread);
        let files: Vec<(ListedFile, (usize, Option<u8>))> = (check.chosen.0.iter())
            .map(|&k| {
                let file = &check.found[k].0;
                (file.clone(), (k, self.own_stars(file.path())))
            })
            .collect();
        let fields = window.fields;
        let (tx, written) = mpsc::channel();
        window.written_rx = Receiving::of(written);
        window.written = None;
        self.write_sidecars(
            ctx,
            tr("Writing sidecars"),
            files,
            move |path, &(k, own_stars)| {
                let written = xmp::fill_in_sidecar(path, own_stars, fields);
                let _ = tx.send((k, written.clone()));
                written.map(drop)
            },
            |failed, job| match () {
                _ if failed > 0 => Some(tf!(
                    "The sidecar could not be written for {count}",
                    count = count(failed, "file")
                )),
                _ if job.was_stopped() => Some(job.stopped_text()),
                _ => None,
            },
        );
    }
}

/// Whether the window tells of a file whose sidecar is `lacking`.
fn is_to_be_told(lacking: &Lacking) -> bool {
    lacking.has_any_of(SidecarFields::ALL) || lacking.comment_left_out
}

/// The type of the files with `extension`, with no files counted.
pub(super) fn type_of(extension: &std::ffi::OsStr) -> TypeInList {
    let extension = extension.to_string_lossy().to_ascii_lowercase();
    let image = IMAGES_READ.iter().find(|(e, _)| *e == extension);
    let is_raw = crate::images::raw::EXTS.contains(&extension.as_str());
    TypeInList {
        name: image.map_or_else(|| extension.to_uppercase(), |(_, name)| (*name).to_owned()),
        files: 0,
        is_read: image.is_some() || (is_raw && !RAW_NOT_READ.contains(&extension.as_str())),
        is_raw,
    }
}

/// Whether files of `kind` are checked. RAW files are and others are not, but for the types named
/// in `changed` (the setting `check_sidecars_types`), which are the other way.
pub(super) fn is_on(kind: &TypeInList, changed: &str) -> bool {
    kind.is_raw != changed.split(' ').any(|name| name == kind.name)
}

/// Puts the type `name` into `changed`, or takes it out.
fn toggle_type(changed: &mut String, name: &str) {
    let mut names: Vec<&str> = changed.split_whitespace().collect();
    match names.iter().position(|n| *n == name) {
        Some(k) => drop(names.remove(k)),
        None => names.push(name),
    }
    *changed = names.join(" ");
}

/// The row of the file at `path`: its name, what of `fields` its sidecar lacks, and whether a new
/// sidecar is made.
fn row_text(path: &Path, lacking: &Lacking, fields: SidecarFields) -> ShownText {
    let mut what = Vec::new();
    if fields.stars && lacking.stars > 0 {
        let star = ShownText::untranslated("★");
        what.push(ShownText::concat((0..lacking.stars).map(|_| &star)));
    }
    if fields.keywords && lacking.keywords > 0 {
        what.push(count(lacking.keywords, "keyword"));
    }
    if fields.comment && lacking.comment {
        what.push(tr("Comment").to_owned());
    }
    if fields.alt_text && lacking.alt_text {
        what.push(tr("Alt text").to_owned());
    }
    let (name, what) = (
        escaped_name(path.file_name().unwrap_or_default()),
        ShownText::join(&what, &ShownText::untranslated(", ")),
    );
    match lacking.has_sidecar {
        true => tf!("{name}: {what} (added to the sidecar)", name, what),
        false => tf!("{name}: {what} (new sidecar)", name, what),
    }
}

#[cfg(test)]
mod tests {
    use super::CheckSidecars;
    use crate::support::test_support::{app_on, click_at, middle_of, temp_dir, texts_drawn};
    use eframe::egui;

    /// Draws `window` until its check and its writes have ended, as it takes the answers when it
    /// is drawn, and returns it.
    fn ended(app: &mut crate::App, ctx: &egui::Context, window: CheckSidecars) -> CheckSidecars {
        *app.dialogs.check_sidecars() = Some(window);
        let start = std::time::Instant::now();
        loop {
            drop(ctx.run_ui(Default::default(), |ui| app.frame_ui(ui)));
            let window = app.dialogs.check_sidecars().as_ref().unwrap();
            let is_checking = window.check.as_ref().unwrap().found_rx.is_some();
            if !is_checking && window.written_rx.is_none() {
                return app.dialogs.check_sidecars().take().unwrap();
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(30));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// A file that breaks its reader and a sidecar that takes no field are told with the rest
    /// checked, and so are a comment left out and a check that died.
    #[test]
    fn what_a_check_cannot_do_is_told() {
        use crate::support::threads::{BREAKING_FILES, lock_even_if_poisoned};
        let dir = temp_dir();
        let packet = |inside: &str| {
            format!(
                "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
                 xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">{inside}</rdf:RDF>\
                 </x:xmpmeta>"
            )
        };
        let both = "><dc:subject><rdf:Bag><rdf:li>Oslo</rdf:li></rdf:Bag></dc:subject>\
            <dc:description><rdf:Alt><rdf:li xml:lang=\"x-default\">Harbour</rdf:li></rdf:Alt>\
            </dc:description>";
        for name in ["breaks.jpg", "no_field.jpg", "tree.jpg"] {
            crate::metadata::xmp::jpeg_holding(&dir.join(name), both);
        }
        std::fs::write(dir.join("no_field.jpg.xmp"), packet("")).unwrap();
        let tree = "<rdf:Description rdf:about=\"\" \
            xmlns:lr=\"http://ns.adobe.com/lightroom/1.0/\"><lr:hierarchicalSubject><rdf:Bag>\
            <rdf:li>Places|Norway</rdf:li></rdf:Bag></lr:hierarchicalSubject></rdf:Description>";
        std::fs::write(dir.join("tree.jpg.xmp"), packet(tree)).unwrap();
        let (mut app, ctx) = app_on(&dir);
        super::toggle_type(&mut app.config.check_sidecars_types, "JPEG");
        let broken = dir.join("breaks.jpg");
        lock_even_if_poisoned(&BREAKING_FILES).push(broken.clone());
        let mut window = CheckSidecars::default();
        app.start_check_sidecars(&ctx, &mut window);
        let mut window = ended(&mut app, &ctx, window);
        lock_even_if_poisoned(&BREAKING_FILES).retain(|p| *p != broken);
        let check = window.check.as_mut().unwrap();
        let failed: Vec<_> = check.failed.iter().map(|(path, _)| path.clone()).collect();
        assert_eq!(failed, [broken, dir.join("no_field.jpg")]);
        assert_eq!((check.chosen.0.len(), check.left_out), (0, 1));

        // A check whose thread died answers nothing.
        check.found_rx = super::Receiving::of(super::mpsc::channel().1);
        *app.dialogs.check_sidecars() = Some(window);
        drop(ctx.run_ui(Default::default(), |ui| app.frame_ui(ui)));
        let window = app.dialogs.check_sidecars().as_ref().unwrap();
        assert!(window.check.is_none(), "it can be started again");
        assert!(app.notice.text().is_some(), "nothing was told");
    }

    /// A file type turned on in the window is saved with the settings, a selection changed while
    /// the whole list is looked in counts no types again, and the entries of a list not yet
    /// checked are not looked in, as Write would refuse them.
    #[test]
    fn the_window_saves_the_types_and_waits_for_the_list() {
        use crate::files::{config::config_path, file_io::WRITING};
        let dir = temp_dir();
        std::fs::write(dir.join("a.jpg"), b"x").unwrap();
        let (mut app, ctx) = app_on(&dir);
        *app.dialogs.check_sidecars() = Some(CheckSidecars::default());
        let draw = |app: &mut crate::App, events| {
            texts_drawn(&ctx, events, |ui| app.check_sidecars_window(ui.ctx()))
        };
        // A window is measured in its first frame.
        draw(&mut app, Vec::new());
        let texts = draw(&mut app, Vec::new());
        draw(&mut app, click_at(middle_of(&texts, "JPEG (1)")));
        assert_eq!(app.config.check_sidecars_types, "JPEG");
        let is_saved = WRITING.load(super::Ordering::Relaxed) > 0
            || std::fs::read_to_string(config_path().unwrap())
                .is_ok_and(|text| text.contains("check_sidecars_types=JPEG"));
        assert!(is_saved);

        let mut window = app.dialogs.check_sidecars().take().unwrap();
        window.types.clear();
        app.list.set_selected(0, true);
        app.count_types(&mut window);
        assert!(window.types.is_empty(), "counted again");

        // Another folder's saved list, whose listing has not come.
        let dir = temp_dir();
        let (mut app, ctx) = app_on(&dir);
        let rows = crate::model::listing::Rows::unsorted(vec![("a.jpg".into(), None)]);
        app.take_saved_list(&ctx, rows);
        app.config.check_sidecars_types = "JPEG".into();
        *app.dialogs.check_sidecars() = Some(CheckSidecars::default());
        let draw = |app: &mut crate::App, events| {
            texts_drawn(&ctx, events, |ui| app.check_sidecars_window(ui.ctx()))
        };
        draw(&mut app, Vec::new());
        let texts = draw(&mut app, Vec::new());
        let check = texts.iter().find(|(text, _)| text == "Check").unwrap();
        draw(&mut app, click_at(check.1.center()));
        let window = app.dialogs.check_sidecars().as_ref().unwrap();
        assert!(window.check.is_none());
        assert!(app.notice.text().is_some(), "nothing was told");
    }

    /// Check finds what a sidecar lacks and writes nothing, and Write puts only that in, also
    /// the stars that Glimt has. A type that is off is not looked at, and what could not be
    /// written is listed with why. The image files stay as they are.
    #[test]
    fn what_sidecars_lack_is_found_and_written_on_request() {
        let dir = temp_dir();
        let keywords = "><dc:subject><rdf:Bag><rdf:li>Oslo</rdf:li></rdf:Bag></dc:subject>";
        for name in ["a.jpg", "b.jpg", "link.jpg"] {
            crate::metadata::xmp::jpeg_holding(&dir.join(name), keywords);
        }
        image::RgbImage::new(4, 4).save(dir.join("c.png")).unwrap();
        std::fs::write(dir.join("d.raf"), b"raw").unwrap();
        std::os::unix::fs::symlink(dir.join("away"), dir.join("link.jpg.xmp")).unwrap();
        let before = std::fs::read(dir.join("a.jpg")).unwrap();
        let (mut app, ctx) = app_on(&dir);
        #[cfg(feature = "marks")]
        app.marks.rate(&[app.listed_file(0)], 4);
        let mut window = CheckSidecars::default();
        app.count_types(&mut window);
        let types: Vec<_> = (window.types.iter())
            .map(|kind| (kind.name.as_str(), kind.files, kind.is_read))
            .collect();
        let expected = [("JPEG", 3, true), ("PNG", 1, true), ("RAF", 1, false)];
        assert_eq!(types, expected);
        let is_checked = |kind: &super::TypeInList| kind.is_read && super::is_on(kind, "");
        assert!(!window.types.iter().any(is_checked));

        super::toggle_type(&mut app.config.check_sidecars_types, "JPEG");
        app.start_check_sidecars(&ctx, &mut window);
        let mut window = ended(&mut app, &ctx, window);
        let check = window.check.as_ref().unwrap();
        assert_eq!(
            (check.total, check.chosen.0.len(), check.chosen.1),
            (3, 2, 2)
        );
        assert_eq!(check.failed.len(), 1, "a link is not written through");
        assert!(!dir.join("a.jpg.xmp").exists(), "Check only reads");

        // b.jpg gets a sidecar from another program before the write, whose keywords stay.
        let other = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
            xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description \
            rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:subject><rdf:Bag>\
            <rdf:li>Bergen</rdf:li></rdf:Bag></dc:subject></rdf:Description></rdf:RDF></x:xmpmeta>";
        std::fs::write(dir.join("b.jpg.xmp"), other).unwrap();
        // The stars given since the check are the ones written.
        #[cfg(feature = "marks")]
        {
            app.marks.rate(&[app.listed_file(0)], 2);
            app.take_own_stars_anew(&mut window);
            let stars = window.check.as_ref().unwrap().found[0].1.stars;
            assert_eq!(stars, 2, "the row and the question tell the same");
        }
        app.write_what_sidecars_lack(&ctx, &mut window);
        let window = ended(&mut app, &ctx, window);
        assert_eq!(window.written, Some(1), "b.jpg.xmp was not written");
        let check = window.check.unwrap();
        assert!(check.chosen.0.is_empty());
        assert_eq!(
            check.failed.len(),
            1,
            "what the check could not read is still told"
        );
        let a = std::fs::read_to_string(dir.join("a.jpg.xmp")).unwrap();
        assert!(a.contains("Oslo"), "{a}");
        assert_eq!(a.contains("Rating=\"2\""), cfg!(feature = "marks"), "{a}");
        assert_eq!(
            std::fs::read_to_string(dir.join("b.jpg.xmp")).unwrap(),
            other
        );
        assert_eq!(std::fs::read(dir.join("a.jpg")).unwrap(), before);
    }
}
