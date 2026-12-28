//! Moving through the list (next, previous, first, last, a page, random) and the selection.

use crate::files::file_io::PickedFiles;
use crate::model::folder::total_size_unless_on_a_share;
use crate::support::format::{ShownText, count, escaped_file_name, escaped_name, thousands};
use crate::support::lang::tr;
use crate::support::threads::Receiving;
use crate::support::threads::{self, Busy, Unwaited};
use crate::tf;
use crate::ui::actions::Action;
use crate::ui::file_list::SizeDue;
use crate::viewer::view::Viewing;
use eframe::egui;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

/// The places in the list of the files that an action on the selection acts on: the selected files,
/// or the shown image when none is selected. Only `App::targets`, `App::asked_targets` and
/// `App::select_for_action` make one, so a function that takes it cannot be given the shown image
/// in place of the files the user picked (AGENTS.md, rule 2).
/// The places hold only for the list of the frame they were made in, so a `Targets` is never kept
/// in a struct, a channel or a dialog's state. A wait goes through `PickedFiles` or `Asked`, and
/// `asked_targets` finds the files again after it. The type is not `Send`, which keeps it out of a
/// thread. A field of `App` that held one is for review to find.
pub(crate) struct Targets {
    places: Vec<usize>,
    /// Makes the type neither `Send` nor `Sync`.
    _in_the_window_thread: std::marker::PhantomData<*const ()>,
}

impl Targets {
    /// Only for the three ways in that `Targets` names.
    fn new(places: Vec<usize>) -> Targets {
        Targets {
            places,
            _in_the_window_thread: std::marker::PhantomData,
        }
    }

    #[cfg(test)]
    pub(crate) fn at(places: Vec<usize>) -> Targets {
        Targets::new(places)
    }
}

impl std::ops::Deref for Targets {
    type Target = [usize];

    fn deref(&self) -> &[usize] {
        &self.places
    }
}

impl crate::App {
    /// Relative to the folder, or in a collection the file name. Empty when there is no image `i`:
    /// a frame drawn while the list is empty asks for the shown image's name too.
    pub(crate) fn name(&self, i: usize) -> ShownText {
        (self.list.files().get(i)).map_or_else(ShownText::default, |name| self.name_shown(name))
    }

    /// With its control characters written as escapes (`escaped_name`).
    pub(crate) fn name_shown(&self, name: &std::ffi::OsStr) -> ShownText {
        // The folder and the file, "Holiday/IMG_0012.jpg".
        if !self.folder.folders().is_empty() {
            let path = Path::new(name);
            let folder = path.parent().and_then(Path::file_name).unwrap_or_default();
            let parts = [escaped_name(folder), escaped_file_name(path)];
            return ShownText::join(&parts, &ShownText::untranslated("/"));
        }
        match self.folder.collection() {
            Some(_) => escaped_file_name(Path::new(name)),
            None => escaped_name(name),
        }
    }

    pub(crate) fn path(&self, i: usize) -> PathBuf {
        self.folder.dir().join(&self.list.files()[i])
    }

    pub(crate) fn listed_file(&self, i: usize) -> crate::files::file_io::ListedFile {
        self.list.listed_file(&self.folder, i)
    }

    /// Without building the path.
    pub(crate) fn is_file(&self, i: usize, path: &Path) -> bool {
        // Names are relative to the folder; in a slideshow with subfolders they have folders too.
        self.list.files().get(i).is_some_and(|name| {
            path.strip_prefix(self.folder.dir())
                .is_ok_and(|rest| rest.as_os_str() == name)
        })
    }

    /// When it is the image shown already, whatever the caller, its zoom, turn and page stay. Only
    /// a decode that failed is tried again.
    pub(crate) fn show_file(&mut self, ctx: &egui::Context, idx: usize) {
        if self.list.files().is_empty() {
            return;
        }
        let idx = idx.min(self.list.files().len() - 1);
        if idx != self.list.shown() {
            self.show_file_anew(ctx, idx);
        } else if self.list.decode_errors().contains_key(&idx)
            || self.list.has_full_resolution_failed(idx)
        {
            self.list.forget_decode_error(idx);
            self.refill_preload();
        }
    }

    /// Also when it is the image shown. The image before is left, with its turn saved or dropped. A
    /// new list calls it after it has set the shown file itself.
    pub(crate) fn show_file_anew(&mut self, ctx: &egui::Context, idx: usize) {
        if self.list.files().is_empty() {
            return;
        }
        // Browsing by hand shows the image at once; the slideshow sets a fade after this.
        self.decoding.stop_fade();
        // A whole list that comes later does not go to its first image instead. A new list that
        // shows its first part's image notes it again after this.
        self.folder.forget_image_shown_by_itself();
        // Saving the old image's rotation may leave a notice, which must outlive the move.
        let saved = self.config.save_orientation && self.viewing.is_turned();
        self.leave_image(ctx);
        let notice = if saved { self.notice.set_aside() } else { None };
        self.list.set_shown(idx.min(self.list.files().len() - 1));
        self.notice.put_back(notice);
        // Tried again, as a share may have been away for a moment.
        self.list.forget_decode_error(self.list.shown());
        // Geeqie's "keep zoom": the next image at the same zoom and place, to compare a series.
        if !self.config.keep_zoom {
            self.zoom.fit();
        }
        self.decoding.image_opened();
        self.panel.scroll_to_shown();
        // Every image gets the full delay, also when the user moves by hand.
        self.slideshow.restart_delay();
        self.refill_preload();
        self.update_window_title(ctx);
    }

    /// Its rotation is saved (with Save Orientation on) or dropped. Called while `dir` and `shown`
    /// still name the image, so before the folder or the list changes.
    pub(crate) fn leave_image(&mut self, ctx: &egui::Context) {
        // The decoded page must not stay for when the TIFF is shown again from the first page.
        if self.viewing.page() > 0 {
            self.list.forget_loaded_image(self.list.shown());
        }
        if self.config.save_orientation && self.viewing.is_turned() {
            self.save_orientation(ctx);
        }
        self.viewing = Viewing::default();
        self.decoding.forget_zoomed_part();
    }

    /// The file `delta` rows from the shown one, in the order the list shows; clamped at the ends,
    /// or going round with `wrap`. A file the search hides counts as being before the first row.
    pub(crate) fn step(&self, delta: isize, wrap: bool) -> Option<usize> {
        self.step_from(self.list.shown(), delta, wrap)
    }

    pub(crate) fn step_from(&self, from: usize, delta: isize, wrap: bool) -> Option<usize> {
        let m = self.list.matches();
        let n = m.map_or(self.list.files().len(), <[usize]>::len);
        let row = match m {
            Some(m) => self.row_of(m, from),
            None => Some(from),
        };
        let r = next_row(row, delta, n, wrap)?;
        Some(m.map_or(r, |m| m[r]))
    }

    /// `None` if the search hides the shown file.
    pub(crate) fn shown_row(&self, m: &[usize]) -> Option<usize> {
        self.row_of(m, self.list.shown())
    }

    /// Kept for the shown file and one other.
    pub(crate) fn row_of(&self, m: &[usize], file: usize) -> Option<usize> {
        (self.search).row_of(file, self.list.shown(), || {
            m.iter().position(|&i| i == file)
        })
    }

    /// "[3/16]", or "[–/12]" when a search hides the image.
    pub(crate) fn position_text(&self) -> ShownText {
        let (row, total) = self.shown_position();
        let parts = [ShownText::untranslated("["), position_of(row, total, "/")];
        let mut text = ShownText::concat(&parts);
        text.push(&ShownText::untranslated("]"));
        text
    }

    /// "3 / 16", or "– / 12" when a search hides the image.
    pub(crate) fn status_position(&self) -> ShownText {
        let (row, total) = self.shown_position();
        position_of(row, total, " / ")
    }

    /// From 1, `None` when a search hides the image, and the length of the list as shown.
    fn shown_position(&self) -> (Option<usize>, usize) {
        match self.list.matches() {
            Some(m) => (self.shown_row(m).map(|row| row + 1), m.len()),
            None => (Some(self.list.shown() + 1), self.list.files().len()),
        }
    }

    /// Of image `idx` in another pane. The search matches are looked through once for each image,
    /// not in every frame.
    pub(crate) fn status_position_of(&mut self, idx: usize) -> ShownText {
        let total = self
            .list
            .matches()
            .map_or(self.list.files().len(), <[usize]>::len);
        let matches = self.list.matches();
        self.status_bar.position_text(idx, total, || {
            let row = match matches {
                Some(m) => m.iter().position(|&x| x == idx),
                None => Some(idx),
            };
            position_of(row.map(|r| r + 1), total, " / ")
        })
    }

    /// The search matches, or all.
    pub(crate) fn shown_files(&self) -> Vec<usize> {
        (self.list.matches().map(<[usize]>::to_vec))
            .unwrap_or_else(|| (0..self.list.files().len()).collect())
    }

    /// In the order the list shows the rows.
    pub(crate) fn select_range(&mut self, a: usize, b: usize) {
        match self.list.matches().map(<[usize]>::to_vec) {
            Some(rows) => self.select_range_in(&rows, a, b),
            None => self.list.add_to_selection(a.min(b)..=a.max(b)),
        }
    }

    /// In `order`, such as the Pan view's days. When either file is not in it, only `b` is
    /// selected.
    pub(crate) fn select_range_in(&mut self, order: &[usize], a: usize, b: usize) {
        let position = |i| order.iter().position(|&x| x == i);
        match (position(a), position(b)) {
            (Some(pa), Some(pb)) => {
                self.list
                    .add_to_selection(order[pa.min(pb)..=pa.max(pb)].iter().copied());
            }
            _ => self.list.add_to_selection([b]),
        }
    }

    /// Moves the end of the selection from file `anchor` to file `from` to `to`, only the rows
    /// between changed: Shift+↓ held in a selection of 500,000. False when the selection is not
    /// that range.
    pub(crate) fn move_range_end(&mut self, anchor: usize, from: usize, to: usize) -> bool {
        if self.list.range_end() != Some(from) {
            return false;
        }
        let m = self.list.matches();
        let row = |i| m.map_or(Some(i), |m| m.iter().position(|&x| x == i));
        let (Some(a), Some(f), Some(t)) = (row(anchor), row(from), row(to)) else {
            return false;
        };
        // Every row that is in one range and not the other lies between the two ends.
        let file = |r: usize| m.map_or(r, |m| m[r]);
        let rows: Vec<(usize, bool)> = (f.min(t)..=f.max(t))
            .map(|r| (file(r), (a.min(t)..=a.max(t)).contains(&r)))
            .collect();
        for (i, on) in rows {
            self.list.set_selected(i, on);
        }
        true
    }

    /// The one way the window sets a whole selection, so no writer can leave out the title, the
    /// range's end or the size in the status bar. A new list carries its own (`List::replacing`).
    pub(crate) fn set_selection(
        &mut self,
        ctx: &egui::Context,
        places: std::collections::BTreeSet<usize>,
    ) {
        self.list.select(places);
        self.selection_changed(ctx);
    }

    /// Selects the files at `places` for an action such as Find Duplicates' or a dialog's answer.
    /// `None`, with a notice and the selection left as it was, when the search hides any of them,
    /// as the action would then act on fewer files than meant. An empty set is selected too and
    /// gives `None`: `targets()` would give the shown image, which nobody picked here.
    pub(crate) fn select_for_action(
        &mut self,
        ctx: &egui::Context,
        places: std::collections::BTreeSet<usize>,
    ) -> Option<Targets> {
        if !places.iter().all(|&i| self.list.shows_file(i)) {
            self.notice.give_error(tr(
                "The search hides files this would act on: clear it first",
            ));
            return None;
        }
        let is_empty = places.is_empty();
        self.set_selection(ctx, places);
        if is_empty {
            return None;
        }
        self.targets()
    }

    pub(crate) fn selection_changed(&mut self, ctx: &egui::Context) {
        self.list.set_range_end(None);
        self.update_window_title(ctx);
        if self.is_comparing {
            self.refill_preload();
        }
        let wait = self
            .status_bar
            .selection_changed(!self.list.selected().is_empty());
        ctx.request_repaint_after(wait);
    }

    /// Once the selection has stayed the same a moment.
    pub(crate) fn sum_selection_size(&mut self, ctx: &egui::Context) {
        match self.status_bar.size_due() {
            SizeDue::No => return,
            // Asked again each frame: a frame drawn before it is due drops the earlier request.
            SizeDue::Later(wait) => return ctx.request_repaint_after(wait),
            SizeDue::Now => {}
        }
        if self.list.selected().is_empty() {
            return;
        }
        // All of them (Select All in a folder of 500,000): the folder's size, summed already.
        if self.list.selected().len() == self.list.files().len()
            && let Some(total) = self.status_bar.folder_total()
        {
            return self.status_bar.set_selection_size(total);
        }
        // The paths are made in the thread: only the names are copied here.
        let names: Vec<OsString> = self
            .list
            .selected()
            .iter()
            .map(|&i| self.list.files()[i].clone())
            .collect();
        let with_subfolders = self.folder.walks_subfolders();
        let (dir, places, ctx) = (
            self.folder.dir().to_path_buf(),
            self.folder.places(),
            ctx.clone(),
        );
        let awaited = self.decoding.images_awaited().clone();
        let (tx, rx) = mpsc::channel();
        // A new selection drops the receiver, which stops the looks of this sum.
        let sum = Receiving::of(rx);
        let is_wanted = sum.is_waited_for();
        threads::spawn(Busy::NoPointer(Unwaited::LookUp), move || {
            let paths: Vec<PathBuf> = names.iter().map(|n| dir.join(n)).collect();
            // The receiver is gone if the selection changed again.
            if tx
                .send(total_size_unless_on_a_share(
                    &places,
                    with_subfolders,
                    &paths,
                    (&awaited, &is_wanted),
                ))
                .is_ok()
            {
                ctx.request_repaint();
            }
        });
        self.status_bar.sum_selection(sum);
    }

    /// The files that an action on the selection acts on, sorted: the one place that decides it.
    /// `None`, with a notice, when every selected file is one the search hides, because the shown
    /// image would then stand in for files the user picked. When only some are hidden, the action
    /// acts on the others.
    pub(crate) fn targets(&mut self) -> Option<Targets> {
        let targets = self.targets_without_notice();
        if targets.is_none() {
            self.notice.give_error(tr(
                "The search hides files this would act on: clear it first",
            ));
        }
        targets.map(Targets::new)
    }

    /// The places now of the files the dialog asked about, and the files as they were picked, with
    /// their fingerprints. A name that another file has taken since is not one of them. `None`,
    /// with a notice, when none is left, or when another folder or collection is shown.
    pub(crate) fn asked_targets(&mut self) -> Option<(Targets, PickedFiles)> {
        let (opened_folder_hash, files, picked) = self.dialogs.take_asked()?;
        let mut found: Vec<usize> = match opened_folder_hash == self.opened_folder_hash() {
            true => self.list.places_of(&files).into_iter().flatten().collect(),
            false => Vec::new(),
        };
        found.sort_unstable();
        if found.is_empty() {
            self.notice.give_error(tr(
                "The files asked about are no longer in the list: nothing was done",
            ));
            return None;
        }
        Some((Targets::new(found), picked))
    }

    /// How many selected files an action leaves out, `None` when the search hides none.
    pub(crate) fn hidden_selection_notice(&self) -> Option<ShownText> {
        let files = match self.list.hidden_selected().len() {
            0 => return None,
            n => count(n, "file"),
        };
        Some(tf!(
            "Not included, as the search hides them: {files}",
            files
        ))
    }

    /// For a query that changes nothing.
    pub(crate) fn targets_without_notice(&self) -> Option<Vec<usize>> {
        if self.list.only_hidden_selected() {
            return None;
        }
        Some(match self.list.selected().is_empty() {
            true => vec![self.list.shown()],
            false => self.list.selected().iter().copied().collect(),
        })
    }

    /// Without copying a selection that may hold every file.
    pub(crate) fn first_target(&self) -> usize {
        self.list
            .selected()
            .first()
            .copied()
            .unwrap_or(self.list.shown())
    }

    /// First, Previous, Next and Last, along the list as shown, or through the images a running
    /// slideshow showed. With Shift the selection runs from where it started to the new image, and
    /// moving without Shift clears it, also in a slideshow, so that an action after it acts on the
    /// image on screen. In a slideshow a move with Shift is a plain move: its moves are not steps
    /// along the rows, and a range would select rows that were never on screen.
    pub(crate) fn move_along(&mut self, ctx: &egui::Context, action: Action) {
        let from = self.list.shown();
        let in_slideshow = self.move_in_slideshow(ctx, action);
        // The anchor is where the selection started, or the image shown before the move.
        let shift = self.panel.extends_selection() && !in_slideshow;
        let anchor = shift.then(|| self.list.anchor_or_shown());
        let to = match in_slideshow {
            true => self.list.shown(),
            false => {
                let row = self.panel.row_step();
                let delta = match action {
                    Action::First => -isize::MAX / 2,
                    Action::Previous => -row,
                    Action::Next => row,
                    _ => isize::MAX / 2,
                };
                let Some(to) = self.step(delta, false) else {
                    return;
                };
                to
            }
        };
        if let Some(anchor) = anchor {
            if !self.move_range_end(anchor, from, to) {
                self.list.clear_selection();
                self.select_range(anchor, to);
            }
            self.selection_changed(ctx);
        } else {
            self.list.set_anchor(None);
            if !self.list.selected().is_empty() {
                self.list.clear_selection();
                self.selection_changed(ctx);
            }
        }
        if !in_slideshow {
            self.show_file(ctx, to);
        }
        if shift {
            self.list.set_range_end(Some(to));
        }
    }
}

/// Wrapping round or stopping at the ends; from before the first row (`None`, the shown file hidden
/// by a search) the step counts from there.
pub(crate) fn next_row(row: Option<usize>, delta: isize, n: usize, wrap: bool) -> Option<usize> {
    if n == 0 {
        return None;
    }
    let (row, n) = (row.map_or(-1, |r| r as isize), n as isize);
    let r = match wrap {
        true => (row + delta).rem_euclid(n),
        false => (row + delta).clamp(0, n - 1),
    };
    Some(r as usize)
}

/// "5/16", the place `row` (from 1) of `total` with `separator` between, or "–/16" for no place.
fn position_of(row: Option<usize>, total: usize, separator: &'static str) -> ShownText {
    let row = row.map_or_else(|| ShownText::untranslated("–"), thousands);
    ShownText::join(
        [&row, &thousands(total)],
        &ShownText::untranslated(separator),
    )
}

#[cfg(test)]
mod tests {
    use crate::support::test_support::app_on;

    /// Risk: a mark or stars set on a name where no listed file is, which the next file of that
    /// name then shows.
    #[test]
    fn an_entry_no_listing_has_checked_is_refused() {
        let dir = crate::support::test_support::contract_folder();
        std::fs::write(dir.join("show.m3u"), "a.png\n").unwrap();
        let (mut app, ctx) = app_on(&dir);
        crate::support::test_support::open_now(&mut app, &ctx, dir.join("show.m3u"));
        assert!(app.list.has_unchecked_entries());
        assert!(app.listed_file(0).check().is_err());
        assert!(crate::support::test_support::run_background_until(
            &mut app,
            &ctx,
            |a| !a.list.has_unchecked_entries() && !a.folder.is_listing()
        ));
        assert!(app.listed_file(0).check().is_ok());
    }

    /// Risk: a planted name adds words of its own to the list, the title or the delete question
    /// (#189).
    #[test]
    fn a_name_is_shown_with_its_control_characters_escaped() {
        let dir = crate::support::test_support::temp_dir();
        let planted = "a.jpg\"?\n\nOnly the cached copy goes.\u{202e}.png";
        image::RgbImage::new(2, 2).save(dir.join(planted)).unwrap();
        let (app, _ctx) = app_on(&dir);
        assert_eq!(
            app.name(0),
            "a.jpg\"?\\n\\nOnly the cached copy goes.\\u{202e}.png"
        );
    }

    /// Risk: its turn is dropped, or written into the file, by Next on the last image or a click on
    /// its own row.
    #[test]
    fn the_shown_image_stays_as_it_is_when_it_stays() {
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = app_on(&dir);
        app.list.set_files(vec!["a.png".into(), "b.png".into()]);
        app.list.set_shown(1);
        app.viewing.set_turn((1, false), dir.join("b.png"));
        app.move_along(&ctx, crate::ui::actions::Action::Next);
        assert_eq!((app.list.shown(), app.viewing.turn()), (1, (1, false)));
        app.show_file(&ctx, 1);
        assert_eq!(app.viewing.turn(), (1, false));
        app.list.set_shown(0);
        app.viewing.set_turn((1, false), dir.join("a.png"));
        app.go_to_pane(&ctx, crate::ui::actions::Action::PaneLeft);
        assert_eq!((app.list.shown(), app.viewing.turn()), (0, (1, false)));
        // A decode of the shown image that failed is tried again when it is gone to again.
        app.list.decode_failed(0, "the share is away".into());
        app.show_file(&ctx, 0);
        assert!(!app.list.decode_errors().contains_key(&0));
        assert_eq!(app.viewing.turn(), (1, false));
        // So is a full-resolution decode that failed.
        app.list
            .full_resolution_failed(0, "the share is away".into());
        app.show_file(&ctx, 0);
        assert!(!app.list.has_full_resolution_failed(0));
        assert_eq!(app.viewing.turn(), (1, false));
    }

    /// A right-click on the shown image selects it, so its menu acts on it.
    #[test]
    fn a_selection_the_search_hides_is_not_the_shown_image() {
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = app_on(&dir);
        let names = ["apple.jpg", "banana.jpg", "cherry.jpg"];
        app.list.set_files(names.iter().map(Into::into).collect());
        app.list.select([1].into());
        app.search.set_query("cherry");
        app.update_search(&ctx);
        assert!(app.list.only_hidden_selected());
        assert!(app.targets().is_none());
        assert!(app.notice.set_aside().is_some());
        // Neither the delete's question nor a query names the shown image.
        app.run(&ctx, crate::ui::actions::Action::Delete);
        assert!(!app.asking_about_selection());
        assert!(app.notice.set_aside().is_some());
        assert!(app.remote_query("selection").is_empty());
        let shown = app.list.shown();
        assert!(app.list.select_on_right_click(shown));
        assert_eq!(app.targets().as_deref(), Some(&[shown][..]));
        assert!(app.list.hidden_selected().is_empty());
    }

    /// Risk: Find Duplicates' "Move to Trash Anyway" after "Uncheck all" asks to trash the shown
    /// image.
    #[test]
    fn selecting_no_files_for_an_action_gives_no_targets() {
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = app_on(&dir);
        app.list.set_files(vec!["a.jpg".into(), "b.jpg".into()]);
        app.list.set_shown(1);
        app.list.select([0].into());
        assert!(app.select_for_action(&ctx, Default::default()).is_none());
        assert!(app.list.selected().is_empty());
        assert_eq!(
            app.select_for_action(&ctx, [0].into()).as_deref(),
            Some(&[0][..])
        );
    }

    /// The count when it asked, whatever changes while the question is open.
    #[test]
    fn a_partly_hidden_selection_says_what_it_leaves_out() {
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = app_on(&dir);
        let names = ["apple.jpg", "banana.jpg", "cherry.jpg", "cherry2.jpg"];
        app.list.set_files(names.iter().map(Into::into).collect());
        app.list.select([0, 1, 2].into());
        app.search.set_query("cherry");
        app.update_search(&ctx);
        assert_eq!(app.targets().as_deref(), Some(&[2][..]));
        let left_out = app.hidden_selection_notice().unwrap();
        assert!(left_out.contains("2 files"), "{left_out}");
        app.config.confirm_trash = true;
        app.request_delete(&ctx, crate::files::file_ops::Removal::Trash);
        app.list.select([0, 2].into());
        assert_eq!(app.dialogs.asked_left_out(), Some(&left_out));
        assert_eq!(
            app.asked_targets().map(|(found, _)| found.to_vec()),
            Some(vec![2])
        );
        assert_eq!(app.dialogs.asked_left_out(), None);
        app.list.select([2, 3].into());
        assert_eq!(app.targets().as_deref(), Some(&[2, 3][..]));
        assert_eq!(app.hidden_selection_notice(), None);
        app.request_delete(&ctx, crate::files::file_ops::Removal::Trash);
        assert_eq!(app.dialogs.asked_left_out(), None);
    }

    /// Risk: an answer takes in the photo that took the name of the one asked about.
    #[test]
    fn an_answer_leaves_out_a_name_another_file_took_meanwhile() {
        let dir = crate::support::test_support::temp_dir();
        for name in ["a.png", "b.png", "c.png"] {
            std::fs::write(dir.join(name), name).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        assert!(crate::support::test_support::run_background_until(
            &mut app,
            &ctx,
            |a| !a.folder.is_listing()
        ));
        let listed = |names: [&str; 3]| {
            let identity = |n: &str| crate::files::file_io::identity_of(&dir.join(n));
            names
                .map(|n| (std::ffi::OsString::from(n), identity(n)))
                .to_vec()
        };
        app.take_listed_files(&ctx, listed(["a.png", "b.png", "c.png"]), true);
        app.list.select([0, 1].into());
        app.config.confirm_trash = true;
        app.request_delete(&ctx, crate::files::file_ops::Removal::Trash);
        // Another program gives a.png's name to c.png, and the folder is read again.
        std::fs::rename(dir.join("a.png"), dir.join("t.png")).unwrap();
        std::fs::rename(dir.join("c.png"), dir.join("a.png")).unwrap();
        app.take_listed_files(&ctx, listed(["a.png", "b.png", "t.png"]), true);
        assert_eq!(
            app.asked_targets().map(|(found, _)| found.to_vec()),
            Some(vec![1])
        );
    }

    /// In the list and among search matches, also across the anchor.
    #[test]
    fn a_range_end_moved_is_the_range_anew() {
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = app_on(&dir);
        app.list
            .set_files((0..10).map(|i| format!("{i}.png").into()).collect());
        for matches in [None, Some(vec![1, 3, 4, 6, 8, 9])] {
            app.list.set_matches(matches.clone());
            let shown = app.shown_files();
            let (anchor, mut end) = (shown[2], shown[2]);
            app.list.select([anchor].into());
            app.list.set_range_end(Some(end));
            for &to in [shown[4], shown[5], shown[0], shown[3], shown[5]].iter() {
                assert!(app.move_range_end(anchor, end, to));
                let moved = app.list.selected().clone();
                app.list.clear_selection();
                app.select_range(anchor, to);
                assert_eq!(&moved, app.list.selected(), "{matches:?} to {to}");
                end = to;
                app.list.set_range_end(Some(end));
            }
        }
        // Ctrl-clicks since (on 9, then 2, the image shown 0): a selection of three that looks like
        // the range 2..=0 but holds 9; it is made anew, not moved.
        app.list.set_matches(None);
        app.list.select([0, 2, 9].into());
        app.selection_changed(&ctx);
        assert!(!app.move_range_end(2, 0, 1));
    }
}
