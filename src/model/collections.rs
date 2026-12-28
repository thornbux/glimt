//! Collections, as in Geeqie: named lists of images from any folders. Each is a Geeqie `.gqv` file,
//! one quoted path per line, kept in `$XDG_DATA_HOME/glimt/collections`; Geeqie's own can be opened
//! too.

use crate::files::config::fits_on_a_line;
use crate::files::file_io::IfMissing;
use crate::files::file_ops::{HeldBackFiles, Names, Waits};
use crate::files::journal::{EntriesFollowed, RenamesDone};
use crate::model::listing::real_dir;
use crate::model::selection::Targets;
use crate::support::format::ShownText;
use crate::support::format::escaped_name;
use crate::support::lang::tr;
use crate::support::threads::{self, Busy, Unwaited};
use crate::support::threads::{Receiving, Took, lock_even_if_poisoned};
use crate::ui::actions::Action;
use crate::ui::menus::DrawShown;
use crate::ui::menus::{icon_button, menu_item, scroll_menu, submenu, with_icon};
use crate::viewer::view::Failure;
use crate::{tf, ui::theme};
use eframe::egui;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// Plain lists of images, as a script or a music player writes them: one path on each line,
/// relative to the list or absolute, `#` for comments. Opened as a collection, never written.
const LIST_EXTS: &[&str] = &["txt", "m3u", "m3u8"];

/// The window's own changes to the plain list it shows, by the list's file. Glimt never writes a
/// list, so what the window took out, moved or renamed in it is kept here, and laid over what the
/// file says each time it is read. `edit_open_collection` makes them, the one way every operation
/// edits the open collection. A window keeps only those of the list it shows
/// (`keep_window_list_of`). Tests run several windows in one process, so each has the window's
/// number.
static WINDOW_LISTS: std::sync::Mutex<std::collections::BTreeMap<PathBuf, WindowList>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Read in the background while the File menu that lists them is open.
#[derive(Default)]
pub(crate) struct SavedCollections {
    /// `None` before the first read has answered.
    listed: Option<Vec<(String, PathBuf)>>,
    answer: Receiving<Vec<(String, PathBuf)>>,
    read_at: Option<std::time::Instant>,
}

impl SavedCollections {
    /// `None` before the first read has answered. They are read again when they were read more than
    /// a second ago, so a menu kept open shows a collection made meanwhile.
    pub(crate) fn listed(&mut self, ctx: &egui::Context) -> Option<Vec<(String, PathBuf)>> {
        if let Took::Answer(listed) = self.answer.take() {
            self.listed = Some(listed);
        }
        let is_old = (self.read_at).is_none_or(|at| at.elapsed().as_secs() >= 1);
        if self.answer.is_none() && is_old {
            self.read_at = Some(std::time::Instant::now());
            let (tx, rx) = std::sync::mpsc::channel();
            let ctx = ctx.clone();
            threads::spawn(Busy::NoPointer(Unwaited::LookUp), move || {
                let _ = tx.send(saved_collections());
                ctx.request_repaint();
            });
            self.answer = Receiving::of(rx);
        }
        self.listed.clone()
    }
}

/// One saved already, or a new one by its name.
pub(crate) enum CollectionAddedTo {
    Saved(PathBuf),
    New(String),
}

/// Photos whose entries a window may add to a collection or take out of one, as no job log holds
/// their names back. A plan of Rename Many that the window follows, or that a kill left, moves the
/// entries at its names again, and would move an entry changed meanwhile to the other photo of a
/// swap.
pub(crate) struct EntriesFreeToChange {
    paths: Vec<PathBuf>,
    /// Held back until the add has written them, so that every other operation that moves their
    /// names is refused meanwhile: an entry written after their names had followed would name
    /// another photo or none. A take-out holds none, as it goes to the writer of the user's folders
    /// behind every follow sent before it.
    _held_while_added: Option<HeldBackFiles>,
}

/// A change that the window makes to the open collection's entries.
pub(crate) enum CollectionEdit {
    TakeOut(EntriesFreeToChange),
    /// The entries that the window lists, in its order. Only their order changes, so no hold is
    /// asked.
    Reorder(Vec<PathBuf>),
}

/// A name that the user picked to save a list's text at, with the fingerprint of the file there at
/// the pick. Every list that Glimt writes at a picked name is written through one of these, so none
/// can take the place of an image, whose sidecar and stars would then stay on the text, or of a
/// `.gqv` collection, whose entries would be lost.
pub(crate) struct PickedListName {
    file: PathBuf,
    at_pick: Option<crate::files::file_io::FileFingerprint>,
}

impl PickedListName {
    /// Refuses a name that does not open as a plain list (`is_list`).
    pub(crate) fn picked(
        file: PathBuf,
        at_pick: Option<crate::files::file_io::FileFingerprint>,
    ) -> Result<Self, Failure> {
        match is_list(&file) {
            true => Ok(PickedListName { file, at_pick }),
            false => Err(tr("Not saved: a list's name must end in .txt or .m3u").into()),
        }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.file
    }

    /// Replaces only the file that was there at the pick.
    pub(crate) fn write_list_text(
        &self,
        write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        crate::files::file_io::write_picked_name(&self.file, self.at_pick, write)
    }
}

/// A window's own changes to a plain list. Every entry is named by its real path. Only what the
/// window changed is kept, so that a list of 500,000 entries that the window took a few out of
/// costs those few.
struct WindowList {
    /// The number of its `Folder`.
    window: usize,
    /// While the file still has them.
    taken_out: HashSet<PathBuf>,
    /// A rename's new name, or an entry that Undo put back, that the file does not have.
    put_in: HashSet<PathBuf>,
    /// The window's own order, once it made a change other than taking entries out. Until then the
    /// file's order is the window's.
    order: Option<Vec<PathBuf>>,
}

impl WindowList {
    fn new(window: usize) -> WindowList {
        WindowList {
            window,
            taken_out: HashSet::new(),
            put_in: HashSet::new(),
            order: None,
        }
    }

    /// The entries as this window has them, when the file gives `now`. An entry that the file took
    /// out goes, and one it added comes after the window's entries. The window's order, renames and
    /// entries taken out stay.
    fn laid_over(&mut self, mut now: Vec<PathBuf>) -> Vec<PathBuf> {
        if self.taken_out.is_empty() && self.order.is_none() {
            return now;
        }
        let there: HashSet<&PathBuf> = now.iter().collect();
        // An entry the file no longer has is no change of the window's any more, and an entry put
        // in that the file now has is the file's own.
        self.taken_out.retain(|p| there.contains(p));
        self.put_in.retain(|p| !there.contains(p));
        let Some(order) = &mut self.order else {
            now.retain(|p| !self.taken_out.contains(p));
            return now;
        };
        order.retain(|p| there.contains(p) || self.put_in.contains(p));
        let ours: HashSet<&PathBuf> = order.iter().collect();
        let added: Vec<PathBuf> = (now.iter())
            .filter(|p| !ours.contains(p) && !self.taken_out.contains(*p))
            .cloned()
            .collect();
        order.extend(added);
        order.clone()
    }

    /// Makes `change` to the entries as this window has them, when the file gives `now`, and keeps
    /// what it changed.
    fn edit(&mut self, now: Vec<PathBuf>, change: impl FnOnce(&mut Vec<PathBuf>)) {
        let before = self.laid_over(now);
        let mut after = before.clone();
        change(&mut after);
        if after == before {
            return;
        }
        let was: HashSet<&PathBuf> = before.iter().collect();
        let is: HashSet<&PathBuf> = after.iter().collect();
        for p in before.iter().filter(|p| !is.contains(p)) {
            self.put_in.remove(p);
            self.taken_out.insert(p.clone());
        }
        for p in after.iter().filter(|p| !was.contains(p)) {
            self.taken_out.remove(p);
            self.put_in.insert(p.clone());
        }
        // Entries only taken out leave the rest in the file's order, which needs no copy.
        let only_taken_out = (before.iter().filter(|p| is.contains(p))).eq(after.iter());
        if !only_taken_out || self.order.is_some() {
            self.order = Some(after);
        }
    }
}

impl crate::App {
    /// Read but never written.
    pub(crate) fn collection_is_list(&self) -> bool {
        self.folder.collection().is_some_and(is_list)
    }

    /// `None`, with a notice, while a job log holds one of `paths` back. Every entry the window
    /// adds or takes out passes here.
    pub(crate) fn entries_free_to_change(
        &mut self,
        paths: Vec<PathBuf>,
    ) -> Option<EntriesFreeToChange> {
        let is_free = self.are_free_of_jobs_cut_short(&paths);
        is_free.then_some(EntriesFreeToChange {
            paths,
            _held_while_added: None,
        })
    }

    /// Makes `edit` to the open collection's file as it is then, with what other windows changed.
    /// It runs in the writer thread for the user's folders, because a share that stopped answering
    /// would hold the window.
    pub(crate) fn edit_collection(&mut self, edit: CollectionEdit) {
        let Some(file) = self.folder.collection() else {
            return;
        };
        let file = file.to_path_buf();
        let change = move |all: &mut Vec<PathBuf>| match edit {
            CollectionEdit::TakeOut(out) => {
                let out: HashSet<PathBuf> = out.paths.into_iter().collect();
                all.retain(|p| !out.contains(p));
            }
            CollectionEdit::Reorder(ours) => reorder(all, &ours),
        };
        crate::files::file_io::write_later_in_user_folders(move || {
            if let Err(e) = edit_open_collection(&file, change) {
                crate::files::file_io::save_failed(e);
            }
        });
    }

    pub(crate) fn save_collection_order(&mut self) {
        let ours: Vec<PathBuf> = (0..self.list.files().len()).map(|i| self.path(i)).collect();
        self.edit_collection(CollectionEdit::Reorder(ours));
    }

    /// Moves images of the open collection one place earlier or later, or to its start or end, and
    /// saves its new order. Several keep their order among themselves, and the shown image and the
    /// selection follow. `picked` are the targets' places, or those of the images the user dragged,
    /// which `Targets` does not hold.
    // shortcut: the whole list is put together again for each move, which takes some milliseconds
    // for 100,000 images; move the indices alone if collections that large are moved image by
    // image.
    pub(crate) fn move_in_collection(
        &mut self,
        ctx: &egui::Context,
        picked: HashSet<usize>,
        order: Vec<usize>,
    ) {
        if self.folder.collection().is_none() {
            self.notice
                .give_error(tr("Only the images of a collection can be moved"));
            return;
        }
        if self.list.files().is_empty() {
            return;
        }
        // A fuzzy search shows the best matches first, and terms joined by "|" each term's in turn.
        // A move or a line drawn between two such rows would land somewhere else in the collection
        // than it shows. Both keys and drags come here.
        if !self.search_rows_are_in_list_order() {
            self.notice.give_error(tr(
                "The search shows the images in another order: clear it to move them",
            ));
            return;
        }
        // An image that the search hides, such as the shown one with nothing selected, has no row
        // to move. The rows are in the list's order here, so the matches are sorted.
        if let Some(rows) = self.list.matches()
            && picked.iter().any(|i| rows.binary_search(i).is_err())
        {
            self.notice.give_error(tr(
                "The search hides files this would act on: clear it first",
            ));
            return;
        }
        let shown = self.list.files().get(self.list.shown()).cloned();
        // The images moved stay selected when they were, and so do those that the search hides. A
        // row dragged from outside the selection takes the selection's place, as a click on it
        // would, also when only hidden images were selected. With nothing selected at all, the
        // moved images stay unselected.
        let selected = self.list.selected();
        let any = !selected.is_empty() || !self.list.hidden_selected().is_empty();
        let replaced = any && !picked.iter().all(|i| selected.contains(i));
        let moved = picked.iter().filter(|_| !selected.is_empty() || replaced);
        let hidden = self.list.hidden_selected().iter().filter(|_| !replaced);
        // The new list carries this selection to the files' new places.
        let kept = moved.chain(hidden).copied().collect();
        self.list.select(kept);
        let files = order
            .iter()
            .map(|&i| (self.list.files()[i].clone(), self.list.identity(i)))
            .collect();
        self.replace_files(ctx, files, shown);
        self.save_collection_order();
    }

    /// Saves `paths`, the list as it was shown, as the plain list `list`, in the background. An
    /// entry left out is told as a failed write.
    pub(crate) fn save_list(
        &mut self,
        ctx: &egui::Context,
        paths: Vec<PathBuf>,
        list: PickedListName,
    ) {
        use crate::support::threads::Told;
        let list_file = vec![list.path().to_path_buf()];
        self.run_in_background(ctx, list_file, Names::Kept, move || {
            use std::io::Write;
            let file = list.path();
            let name = escaped_name(file);
            // Relative paths are made from absolute ones, as the reader makes them from the list's
            // folder as an absolute path (`load`).
            let made = (paths.iter().map(std::path::absolute))
                .collect::<std::io::Result<Vec<PathBuf>>>()
                .and_then(|paths| Ok((paths, std::path::absolute(file)?)));
            let saved = made.and_then(|(paths, file)| {
                // The window's paths are real paths: a list saved through a link to its folder
                // would otherwise write its own images absolute.
                let folder = real_dir(file.parent().unwrap_or(Path::new("/")));
                let (text, left_out) = list_text(&paths, &folder);
                let write = |f: &mut std::fs::File| f.write_all(&text);
                list.write_list_text(write)?;
                Ok(left_out)
            });
            match saved {
                Ok(left_out) => {
                    let mut tellings = crate::support::threads::Tellings::default();
                    tellings.add(Told::Notice(tf!("Saved {file}", file = name)));
                    let left_out = crate::files::config::left_out_for_line_breaks(left_out);
                    tellings.add(left_out.map(Told::FailedWrite));
                    tellings.told()
                }
                Err(e) => Some(Told::FailedWrite(
                    tf!("Could not save {name}: {e}", name, e).into(),
                )),
            }
        });
    }

    /// Without a search, or with one whose matches keep the list's order (`re:`, `exif:`,
    /// `stars:`).
    fn search_rows_are_in_list_order(&self) -> bool {
        (self.list.matches()).is_none_or(|m| m.windows(2).all(|w| w[0] < w[1]))
    }

    /// Moves the collection's file to the trash while it is still the file the question asked
    /// about. The images stay. A window that still shows it goes to the shown image's folder.
    pub(crate) fn trash_collection(
        &mut self,
        ctx: &egui::Context,
        picked: crate::files::file_io::PickedFiles,
    ) {
        let Some(file) = picked.paths().first().cloned() else {
            return;
        };
        let shown = self.folder.collection() == Some(file.as_path());
        if !self.run_in_background(ctx, vec![file.clone()], Names::Kept, move || {
            let name = escaped_name(file.file_stem().unwrap_or_default());
            let (_, picked) = picked.wait_for_fingerprints();
            let trashed = picked
                .still_the_one_picked(&file)
                .map_err(|e| ShownText::of_error(&e))
                .and_then(|checked| {
                    let failed = crate::files::trash::trash(&[checked]);
                    let told = crate::files::trash::told_failure(&failed);
                    told.map_or(Ok(()), |t| Err(ShownText::of_error(&t)))
                });
            Some(match trashed {
                Ok(()) => crate::support::threads::Told::Notice(tf!(
                    "Collection {name} moved to the trash",
                    name
                )),
                Err(err) => crate::support::threads::Told::FailedWrite(
                    tf!("Could not trash {name}: {err}", name, err).into(),
                ),
            })
        }) || !shown
        {
            return;
        }
        let folder = (!self.list.files().is_empty())
            .then(|| self.path(self.list.shown()))
            .and_then(|p| p.parent().map(Path::to_path_buf));
        if let Some(folder) = folder.or_else(std::env::home_dir) {
            self.visit(ctx, folder);
        }
    }

    /// Adds the selected files, or the shown image, to the collection. It is written in the
    /// background, because Select All in a large folder adds hundreds of thousands of files. A file
    /// whose name has a line break is left out with a notice, because the collection keeps a name
    /// on a line. The files are held back while the add runs (`EntriesFreeToChange`). The add
    /// itself is refused only by a job log of them and by running work that takes their names away
    /// or gives them to other files (`Waits::ForTheirNames`), not by a Copy, a sidecar write,
    /// another add or a list being read.
    pub(crate) fn add_to_collection(
        &mut self,
        ctx: &egui::Context,
        targets: Targets,
        added_to: CollectionAddedTo,
    ) {
        let mut paths: Vec<PathBuf> = targets.iter().map(|&i| self.path(i)).collect();
        let left_out = crate::files::config::keep_those_that_fit_on_a_line(&mut paths);
        let Some(held) = self.hold_back_while_writing(paths.clone(), Waits::ForTheirNames) else {
            return;
        };
        // The hold asked `are_free_of_jobs_cut_short`, and the work drops it once written.
        let paths = EntriesFreeToChange {
            paths,
            _held_while_added: Some(held),
        };
        self.run_in_background(ctx, Vec::new(), Names::Kept, move || {
            // One the menu listed may have been renamed or trashed in another window since, and is
            // then not made again under its old name.
            let (file, if_missing) = match added_to {
                CollectionAddedTo::Saved(file) => (file, IfMissing::LeaveMissing),
                CollectionAddedTo::New(name) => match new_file(&name) {
                    Ok(file) => (file, IfMissing::Create),
                    Err(why) => {
                        return Some(crate::support::threads::Told::FailedWrite(why.into()));
                    }
                },
            };
            let name = escaped_name(file.file_stem().unwrap_or_default());
            let (told, failed) = match append(&file, &paths, if_missing) {
                Ok(n) => (
                    tf!("{n} added to the collection \"{name}\"", n, name),
                    false,
                ),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (
                    tf!(
                        "The collection {file} is gone (renamed or removed in another window): not saved",
                        file = escaped_name(file)
                    ),
                    true,
                ),
                Err(e) => (tf!("Could not save the collection: {e}", e), true),
            };
            use crate::support::threads::Told;
            let told = match failed {
                true => Told::FailedWrite(told.into()),
                false => Told::Notice(told),
            };
            // The names refused are an error of their own beside what was added.
            let mut tellings = crate::support::threads::Tellings::default();
            tellings.add(told);
            tellings.add(left_out.map(Told::Error));
            tellings.told()
        });
    }

    /// The folder is read only while the menu is open.
    pub(crate) fn collections_menu(&mut self, ui: &mut egui::Ui, chosen: &mut Option<Action>) {
        menu_item(ui, chosen, Action::NewCollection);
        menu_item(ui, chosen, Action::OpenCollection);
        menu_item(ui, chosen, Action::ImportLightroom);
        menu_item(ui, chosen, Action::SaveListAs);
        let mut open = None;
        scroll_menu(
            ui,
            with_icon(ui, theme::icon::STACK, tr("Collections")),
            |ui| {
                let all = self.folder.saved_collections().listed(ui.ctx());
                if all.as_ref().is_some_and(Vec::is_empty) {
                    ui.show_label(tr("No collections yet"));
                }
                for (name, file) in all.into_iter().flatten() {
                    if icon_button(ui, theme::icon::STACK, escaped_name(&name)).clicked() {
                        open = Some(file);
                    }
                }
            },
        );
        if !self.list.files().is_empty() {
            scroll_menu(
                ui,
                with_icon(ui, theme::icon::STACK_PLUS, tr("Add to Collection")),
                |ui| {
                    let all = self.folder.saved_collections().listed(ui.ctx());
                    if all.as_ref().is_some_and(Vec::is_empty) {
                        ui.show_label(tr("No collections yet"));
                    }
                    for (name, file) in all.into_iter().flatten() {
                        if icon_button(ui, theme::icon::STACK, escaped_name(&name)).clicked()
                            && let Some(targets) = self.targets()
                        {
                            let added_to = CollectionAddedTo::Saved(file);
                            self.add_to_collection(ui.ctx(), targets, added_to);
                        }
                    }
                },
            );
        }
        if let Some(file) = self.folder.collection() {
            menu_item(ui, chosen, Action::RemoveFromCollection);
            // A plain list is the user's own file: Glimt never writes it.
            if !is_list(file) {
                menu_item(ui, chosen, Action::RenameCollection);
                menu_item(ui, chosen, Action::TrashCollection);
            }
            submenu(
                ui,
                with_icon(ui, theme::icon::MOVE_IN, tr("Move in Collection")),
                |ui| {
                    for action in [
                        Action::MoveEarlier,
                        Action::MoveLater,
                        Action::MoveFirst,
                        Action::MoveLast,
                    ] {
                        menu_item(ui, chosen, action);
                    }
                },
            );
        }
        if let Some(file) = open {
            self.visit(ui.ctx(), file);
        }
    }

    /// The files stay where they are.
    pub(crate) fn remove_from_collection(&mut self, ctx: &egui::Context, targets: Targets) {
        let out: Vec<PathBuf> = targets.iter().map(|&i| self.path(i)).collect();
        let Some(out) = self.entries_free_to_change(out) else {
            return;
        };
        self.edit_collection(CollectionEdit::TakeOut(out));
        self.remove_indices(ctx, &targets);
    }
}

pub fn collections_dir() -> Option<PathBuf> {
    crate::files::config::xdg_dir("XDG_DATA_HOME", ".local/share", "glimt")
        .map(|d| d.join("collections"))
}

/// A `.gqv` collection, or a plain list.
pub fn is_collection(path: &Path) -> bool {
    path.extension().is_some_and(|e| {
        e.eq_ignore_ascii_case("gqv") || LIST_EXTS.iter().any(|l| e.eq_ignore_ascii_case(l))
    }) && crate::files::file_io::is_surely_file(path)
}

/// A plain list, which Glimt shows but never writes.
pub fn is_list(file: &Path) -> bool {
    (file.extension()).is_some_and(|e| LIST_EXTS.iter().any(|l| e.eq_ignore_ascii_case(l)))
}

/// (name, file), by name.
pub fn saved_collections() -> Vec<(String, PathBuf)> {
    let entries = collections_dir().and_then(|d| std::fs::read_dir(d).ok());
    let mut all: Vec<(String, PathBuf)> = (entries.into_iter().flatten().flatten())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "gqv"))
        .filter_map(|p| Some((p.file_stem()?.to_string_lossy().into_owned(), p)))
        .collect();
    all.sort();
    all
}

/// Makes the entries of the `open` collection and of every saved one follow the files or folders
/// moved `(from, to)`, so that an entry never stays on a name that another file takes later. It
/// runs in the writer thread for the user's folders.
pub(crate) fn follow_in_collections(pairs: &[(PathBuf, PathBuf)], open: Option<&Path>) {
    // A delete has no pairs, and skips the read of every saved collection.
    if pairs.is_empty() {
        return;
    }
    let (pairs, open) = (pairs.to_vec(), open.map(Path::to_path_buf));
    crate::files::file_io::write_later_in_user_folders(move || {
        follow_entries_now(&pairs, open.as_deref());
    });
}

/// Makes the entries follow the files of a Rename Many whose renames swap or shift names, through
/// their hidden names: each to its hidden name, a `followed` record synced in the plan, and then on
/// to its new name. Each half moves only entries at names that the other half does not give, so
/// either may be done twice, as a start after a kill does. In one move, a second follow would take
/// an entry at its new name, which is the old name of the other file, back to its own old name. The
/// plan goes once these and the marks sent before are written. Another window that shows the
/// collection may see the hidden names for that moment.
pub(crate) fn follow_through_hidden_names(open: Option<PathBuf>, mut plan: RenamesDone) {
    crate::files::file_io::write_later_in_user_folders(move || {
        let Some((first, second)) = plan.halves() else {
            return plan.remove_once_followed();
        };
        if plan.entries_followed() == EntriesFollowed::NotYet {
            follow_entries_now(&first, open.as_deref());
            // Without the record, a later follow of the first half would take the entries back to
            // the other file of a swap. So they stay at the hidden names, and the plan stays, with
            // its names held, for the next start.
            if let Err(e) = plan.note_entries_at_hidden_names() {
                return crate::files::file_io::save_failed(tf!(
                    "Could not save {name}: {e}",
                    name = escaped_name(plan.path()),
                    e
                ));
            }
        }
        follow_entries_now(&second, open.as_deref());
        plan.remove_once_followed();
    });
}

/// As `follow_in_collections`, now, in the writer thread. Each failure is told. A collection that
/// holds none of the files is not written.
// shortcut: each move reads every saved collection whole; keep an index of their entries if someone
// keeps thousands of large collections.
fn follow_entries_now(pairs: &[(PathBuf, PathBuf)], open: Option<&Path>) {
    use crate::files::file_ops::{moves_by_source, new_place};
    let moved = moves_by_source(pairs);
    let follow = |all: &mut Vec<PathBuf>| {
        for p in all {
            if let Some(to) = new_place(p, &moved) {
                *p = to;
            }
        }
    };
    // Also when the list holds none of the files, as a refresh that started before they moved left
    // them out.
    if let Some(file) = open
        && let Err(e) = edit_open_collection(file, follow)
    {
        crate::files::file_io::save_failed(e);
    }
    let is_open = |file: &Path| {
        // A failed look counts as the open one, which is then left alone, so that no entry follows
        // twice.
        open.is_some_and(|o| crate::images::save::same_file(o, file).unwrap_or(true))
    };
    for (_, file) in saved_collections().into_iter().filter(|(_, f)| !is_open(f)) {
        // A collection removed since the folder was read has no entries left to follow.
        match edit(&file, IfMissing::LeaveMissing, follow) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                crate::files::file_io::save_failed(tf!(
                    "Could not save {name}: {e}",
                    name = escaped_name(file),
                    e
                ));
            }
            _ => {}
        }
    }
}

/// `name` trimmed, if it can be the name of a collection's file.
fn valid_collection_name(name: &str) -> Result<&str, ShownText> {
    let name = name.trim();
    match crate::model::listing::refused_name(name, false).is_some() {
        true => Err(tf!(
            "Not a valid collection name: \"{name}\"",
            name = escaped_name(name)
        )),
        false => Ok(name),
    }
}

/// The file of a new collection called `name`, or why there can be none.
pub fn new_file(name: &str) -> Result<PathBuf, ShownText> {
    let name = valid_collection_name(name)?;
    let file = collections_dir()
        .ok_or(tr("no data folder ($HOME is not set)"))?
        .join(format!("{name}.gqv"));
    match !crate::files::file_io::is_surely_gone(&file) {
        true => Err(tf!(
            "There is a collection called \"{name}\" already",
            name = escaped_name(name)
        )),
        false => Ok(file),
    }
}

/// In the same folder, when it is still the one `picked`. Returns the new file.
pub fn rename(
    file: &Path,
    name: &str,
    picked: &crate::files::file_io::PickedFingerprints,
) -> Result<PathBuf, ShownText> {
    let name = valid_collection_name(name)?;
    // Another window's edit lands before or after the rename, never in between, where it would make
    // the old name again.
    #[allow(clippy::disallowed_methods)] // a collection's own lock, as edit
    let _held = crate::files::file_io::file_lock(file);
    // Another program may have put another file at the name while the question was open.
    let checked = (picked.still_the_one_picked(file))
        .map_err(|e| tf!("Could not rename the collection: {e}", e))?;
    let new = file.with_file_name(format!("{name}.gqv"));
    // Never over one of that name, also one another window makes between the look and the rename. A
    // new name that differs only in case is the collection itself on a disk that ignores case, so
    // it goes through a hidden name, as a folder does. A collection left there is listed under that
    // name.
    use crate::files::file_io::{StepOutcome, Through};
    let renamed = match crate::images::save::names_fold_together(file, &new) {
        false => crate::files::file_io::rename_never_over(checked, &new),
        true => {
            let tag = crate::files::file_io::instance_tag();
            let hidden_name = format!("{}{tag}-collection.gqv", crate::files::journal::HIDDEN_NAME);
            match crate::files::file_io::rename_through(
                checked,
                &file.with_file_name(hidden_name),
                &new,
            ) {
                Through::Ended(renamed) => renamed,
                Through::LeftHidden(e) => {
                    return Err(tf!("Could not rename the collection: {e}", e));
                }
            }
        }
    };
    match renamed.outcome() {
        StepOutcome::Done(renamed) => {
            renamed.stands_alone(crate::files::file_io::StandsAlone::CollectionRenamed);
            Ok(new)
        }
        StepOutcome::NotDone(e) if e.is_name_taken() => Err(tf!(
            "There is a collection called \"{name}\" already",
            name = escaped_name(name)
        )),
        StepOutcome::NotDone(e) | StepOutcome::MaybeDone(e) => {
            Err(tf!("Could not rename the collection: {e}", e))
        }
    }
}

/// Makes `change` to the plain list `file` as the window that shows it has it. A list that no
/// window shows has nothing to change. A file that is gone is no error, as the listing shows it.
// shortcut: the list's file is read again for each edit, in the writer thread, so that the window
// keeps no copy of its entries until it makes an order of its own (a move, a rename or an entry put
// back), and then one copy until another place is listed; keep the copy from the start if edits of
// lists of 500,000 entries grow slow.
fn edit_window_list(file: &Path, change: impl FnOnce(&mut Vec<PathBuf>)) -> std::io::Result<()> {
    // Without the lock, which is never held while the disk is waited for.
    let now = match entries_by_real_path(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        now => now?,
    };
    if let Some(list) = lock_even_if_poisoned(&WINDOW_LISTS).get_mut(file) {
        list.edit(now, change);
    }
    Ok(())
}

/// The entries of a collection for a listing. Every change the window makes to a `.gqv` is in its
/// file. A plain list is read with the window's own changes laid over it, so F5 and Auto Refresh
/// show what a script wrote since, and an entry the window took out stays out.
pub fn load_with_window_changes(file: &Path) -> std::io::Result<Vec<PathBuf>> {
    if !is_list(file) {
        return load(file);
    }
    let now = entries_by_real_path(file)?;
    Ok(match lock_even_if_poisoned(&WINDOW_LISTS).get_mut(file) {
        Some(list) => list.laid_over(now),
        None => now,
    })
}

/// Drops the changes made to the plain list `file` when it was shown before, as File → Open shows
/// the list as its file has it. It runs in the writer thread for the user's folders, after the
/// edits asked for before it.
pub fn start_window_list(window: usize, file: &Path) {
    if is_list(file) {
        let file = file.to_path_buf();
        crate::files::file_io::write_later_in_user_folders(move || {
            lock_even_if_poisoned(&WINDOW_LISTS).insert(file, WindowList::new(window));
        });
    }
}

/// Lets go the changes of `window` to every plain list but `open`. It runs in the writer thread for
/// the user's folders, after the edits asked for before it, so an edit of the list left is made or
/// dropped whole.
pub fn keep_window_list_of(window: usize, open: Option<&Path>) {
    let open = open.filter(|f| is_list(f)).map(Path::to_path_buf);
    crate::files::file_io::write_later_in_user_folders(move || {
        let mut lists = lock_even_if_poisoned(&WINDOW_LISTS);
        lists.retain(|file, list| list.window != window || Some(file) == open.as_ref());
        if let Some(file) = open {
            lists.entry(file).or_insert_with(|| WindowList::new(window));
        }
    });
}

fn entries_by_real_path(file: &Path) -> std::io::Result<Vec<PathBuf>> {
    let entries = load(file)?;
    Ok((by_real_path(&entries).into_iter())
        .map(|(real, _)| real)
        .collect())
}

pub fn load(file: &Path) -> std::io::Result<Vec<PathBuf>> {
    let text = crate::images::decode::read_limited(file)?;
    // `glimt show.m3u` in its own folder gives "" as that folder otherwise, and every entry is left
    // out.
    let file = std::path::absolute(file)?;
    Ok(match is_list(&file) {
        true => parse_list(&text, file.parent().unwrap_or(Path::new("/"))),
        false => parse(&text),
    })
}

/// The paths of a plain list, those relative to it joined to `base`, its folder; each once. Lines
/// may be quoted, end in CR, or be file:// URIs, as players write them; a URI of another computer
/// is left out.
fn parse_list(text: &[u8], base: &Path) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    (text.split(|&b| b == b'\n'))
        .map(|line| line.trim_ascii())
        .filter(|line| !line.is_empty() && !line.starts_with(b"#"))
        .map(|line| match line {
            [b'"', inner @ .., b'"'] => inner,
            line => line,
        })
        .filter_map(|line| match line.strip_prefix(b"file://") {
            Some(uri) => {
                let uri = uri.strip_prefix(b"localhost").unwrap_or(uri);
                let path = PathBuf::from(OsStr::from_bytes(&percent_decoded(uri)));
                path.is_absolute().then_some(path)
            }
            None => Some(lexically_normal(&base.join(OsStr::from_bytes(line)))),
        })
        .filter(|p| seen.insert(p.clone()))
        .collect()
}

/// The text of a plain list of `paths`, absolute paths, saved in `list_folder`, and how many were
/// left out, as a path with a line break cannot be written on a line. A path in the folder is
/// written relative to it, so that the list and its images can be moved together, and any other
/// absolute: a `..` step read back through a symbolic link is another folder. A line that
/// `parse_list` would read as another path or as a comment is written in quotes.
pub(crate) fn list_text(paths: &[PathBuf], list_folder: &Path) -> (Vec<u8>, usize) {
    let mut text = format!("# Saved by Glimt {}\n", env!("CARGO_PKG_VERSION")).into_bytes();
    let list_folder = lexically_normal(list_folder);
    let mut left_out = 0;
    for path in paths {
        if !fits_on_a_line(path) {
            left_out += 1;
            continue;
        }
        let path = lexically_normal(path);
        let written = match path.strip_prefix(&list_folder) {
            Ok(in_folder) => in_folder,
            Err(_) => &path,
        };
        let line = written.as_os_str().as_bytes();
        // The list's folder itself, as a list may name folders.
        let line: &[u8] = if line.is_empty() { b"." } else { line };
        let is_read_otherwise =
            line.trim_ascii() != line || line.starts_with(b"#") || line.starts_with(b"\"");
        let quote: &[u8] = if is_read_otherwise { b"\"" } else { b"" };
        for part in [quote, line, quote, b"\n"] {
            text.extend_from_slice(part);
        }
    }
    (text, left_out)
}

/// `path` with its `.` and `..` worked out as written, without looking at the disk:
/// "../Pictures/a.jpg" in a list is "/home/u/Pictures/a.jpg", the key its stars are kept by.
fn lexically_normal(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => drop(out.pop()),
            part => out.push(part),
        }
    }
    out
}

pub fn percent_decoded(uri: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(uri.len());
    let mut i = 0;
    while i < uri.len() {
        // from_str_radix alone takes "+4" too.
        let hex = (uri.get(i + 1..i + 3))
            .filter(|h| h.iter().all(u8::is_ascii_hexdigit))
            .and_then(|h| std::str::from_utf8(h).ok());
        match (uri[i], hex.and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(b)) => {
                out.push(b);
                i += 3;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    out
}

/// The one way an operation edits the open collection. A change to a plain list (.m3u, .txt), which
/// is never written, is made to the list as this window has it (`WINDOW_LISTS`). A file renamed or
/// trashed in another window is not made again.
pub(crate) fn edit_open_collection(
    file: &Path,
    change: impl FnOnce(&mut Vec<PathBuf>),
) -> Result<(), Failure> {
    if is_list(file) {
        return edit_window_list(file, change)
            .map_err(|e| tf!("Could not save the collection: {e}", e).into());
    }
    edit(file, IfMissing::LeaveMissing, change).map_err(|e| {
        Failure::from(match e.kind() {
            std::io::ErrorKind::NotFound => tf!(
                "The collection {file} is gone (renamed or removed in another window): not saved",
                file = escaped_name(file)
            ),
            _ => tf!("Could not save the collection: {e}", e),
        })
    })
}

/// Makes `change` to the collection in `file` as it is on disk now, under its lock: each window
/// writes only its own change, so what other windows changed stays. With `IfMissing::Create` a file
/// not there yet starts empty, and with `LeaveMissing` that is a NotFound error. One that cannot be
/// read is never written over.
pub fn edit(
    file: &Path,
    if_missing: IfMissing,
    change: impl FnOnce(&mut Vec<PathBuf>),
) -> std::io::Result<()> {
    #[allow(clippy::disallowed_methods)] // edit_shared cannot refuse to make one that went
    let _held = crate::files::file_io::file_lock(file);
    // A script or a music player may write the file after it is read here, and its change is then
    // not written over (`replace_what_was_read`).
    let read = crate::files::file_io::fingerprint_if_there(file)?;
    // Through a link, the list is read from the file the link points to, which the link's own
    // fingerprint does not show.
    let target_read = crate::files::file_io::fingerprint_of_file_read(file);
    let (text, was_new) = match crate::images::decode::read_limited(file) {
        Err(e) if if_missing == IfMissing::Create && e.kind() == std::io::ErrorKind::NotFound => {
            (Vec::new(), true)
        }
        read => (read?, false),
    };
    // The change sees each entry by its real path, the name every operation gives the file. An
    // entry the change leaves is written as the user spelled it.
    let written = parse(&text);
    let (mut all, spelled): (Vec<PathBuf>, std::collections::HashMap<PathBuf, &PathBuf>) =
        (by_real_path(&written).into_iter())
            .map(|(real, w)| (real.clone(), (real, w)))
            .unzip();
    let before = all.clone();
    change(&mut all);
    // Such as an unrelated folder renamed: the file stays as it is.
    if all == before {
        return Ok(());
    }
    let mut all: Vec<PathBuf> = (all.into_iter())
        .map(|p| spelled.get(&p).map_or(p, |&w| w.clone()))
        .collect();
    // Refused here whatever the change: an add, an entry that follows a move, or a new order. The
    // entry is checked as it is written, so one through a link to a folder whose name holds a line
    // break is kept.
    if let Some(left_out) = crate::files::config::keep_those_that_fit_on_a_line(&mut all) {
        crate::files::file_io::save_failed(left_out);
    }
    // Written whole or not at all; a new one never lands over a collection another window made
    // meanwhile. What else the file held (Geeqie's #geometry line) goes back in.
    let out = to_text(&all, &non_entry_lines(&text));
    // A collection opened from a downloaded folder may be a link to another file of the user's. The
    // link itself is replaced, so that file is never written over.
    match was_new {
        true => crate::files::file_io::create_file(file, out),
        false => {
            let is_link = crate::files::file_io::is_link(file)?;
            if is_link && crate::files::file_io::fingerprint_of_file_read(file) != target_read {
                return Err(crate::files::file_io::changed_meanwhile());
            }
            let write = |f: &mut std::fs::File| std::io::Write::write_all(f, &out);
            crate::files::file_io::replace_what_was_read(file, read, write)
        }
    }
}

/// Each of `entries` by its real path, the name the list, the marks and `--remote select` know the
/// file by, with the entry as written. An image named twice, also through a link, is given once.
/// Each folder is looked up once, and waits for the disk, so this runs only in a background thread.
pub fn by_real_path(entries: &[PathBuf]) -> Vec<(PathBuf, &PathBuf)> {
    let mut folders: std::collections::HashMap<&Path, PathBuf> = Default::default();
    let mut seen = HashSet::new();
    (entries.iter())
        .map(|p| match (p.parent(), p.file_name()) {
            (Some(dir), Some(name)) => {
                let real = folders.entry(dir).or_insert_with(|| real_dir(dir));
                (real.join(name), p)
            }
            _ => (p.clone(), p),
        })
        .filter(|(real, _)| seen.insert(real.clone()))
        .collect()
}

/// The lines of a collection that are not Glimt's to write, such as Geeqie's #geometry and
/// comments, which stay when Glimt edits the file. Only lines starting with `#` are kept: a
/// collection that is a link to another file of the user's would else copy that file's text into
/// the one written in the link's place.
fn non_entry_lines(text: &[u8]) -> Vec<&[u8]> {
    let ours = |line: &[u8]| {
        line.is_empty()
            || line.starts_with(b"#GQview collection")
            || line.starts_with(b"#created with ")
            || line == b"#end"
            || line.starts_with(b"\"/")
    };
    text.split(|&b| b == b'\n')
        .filter(|line| line.starts_with(b"#") && !ours(line))
        .collect()
}

/// Leaves out those `all` has. Returns how many were added.
pub fn add(all: &mut Vec<PathBuf>, paths: &[PathBuf]) -> usize {
    // A set, as Select All in a large folder adds hundreds of thousands at once.
    let mut have: HashSet<PathBuf> = all.iter().cloned().collect();
    let before = all.len();
    all.extend(paths.iter().filter(|p| have.insert((*p).clone())).cloned());
    all.len() - before
}

/// Puts the entries of `all` that `ours`, a window's list, holds in the order of `ours`, in the
/// places those entries had. An entry the window does not list keeps its place: one on a disk that
/// is not mounted, or one added elsewhere since. An entry only in `ours` (taken out elsewhere) is
/// left out.
/// shortcut: two windows that change one collection's order within the moment before the other's
/// watcher listed it end in the later window's order (a decided limit, docs/adr/0007); no entry is
/// lost. Writing a move as the relative change (an entry placed by its neighbour) would keep both
/// orders, if two windows ever reorder one collection often.
pub fn reorder(all: &mut [PathBuf], ours: &[PathBuf]) {
    let placed: HashSet<&PathBuf> = ours.iter().collect();
    let there: HashSet<&PathBuf> = all.iter().filter(|p| placed.contains(p)).collect();
    let in_order: Vec<PathBuf> = ours.iter().filter(|p| there.contains(p)).cloned().collect();
    let mut in_order = in_order.into_iter();
    for slot in all.iter_mut().filter(|p| placed.contains(&**p)) {
        if let Some(path) = in_order.next() {
            *slot = path;
        }
    }
}

/// Leaves out those the collection has. For one not there yet, `if_missing` is as in `edit`.
pub(crate) fn append(
    file: &Path,
    added: &EntriesFreeToChange,
    if_missing: IfMissing,
) -> std::io::Result<usize> {
    let paths = &added.paths;
    // The first collection of a new install: its folder is not there yet.
    if let Some(dir) = file.parent().filter(|_| if_missing == IfMissing::Create) {
        std::fs::create_dir_all(dir)?;
    }
    let mut added = 0;
    edit(file, if_missing, |all| added = add(all, paths))?;
    Ok(added)
}

/// Geeqie's format: comment lines start with #, a path is in double quotes.
fn parse(text: &[u8]) -> Vec<PathBuf> {
    // A file listed twice (in a .gqv edited by hand) is one image.
    let mut seen = std::collections::HashSet::new();
    text.split(|&b| b == b'\n')
        .filter_map(|line| {
            let rest = line.strip_prefix(b"\"")?;
            let end = rest.iter().rposition(|&b| b == b'"')?;
            Some(PathBuf::from(OsStr::from_bytes(&rest[..end])))
        })
        .filter(|p| p.is_absolute() && seen.insert(p.clone()))
        .collect()
}

fn to_text(paths: &[PathBuf], other: &[&[u8]]) -> Vec<u8> {
    // Geeqie still writes the marker of GQview, which it came from.
    let head = format!(
        "#GQview collection\n#created with Glimt version {}\n",
        env!("CARGO_PKG_VERSION")
    );
    let mut text = head.into_bytes();
    for line in other {
        text.extend(*line);
        text.push(b'\n');
    }
    for path in paths {
        if fits_on_a_line(path) {
            text.push(b'"');
            text.extend(path.as_os_str().as_bytes());
            text.extend(b"\"\n");
        }
    }
    text.extend(b"#end\n");
    text
}

/// The new order of a list of `n` after `action` moves the `picked` places among the `shown` ones,
/// the rows as the user sees them. Each picked image passes one shown image that is not picked, or
/// all go to the start or end of the rows, in the order they had.
pub(crate) fn moved(
    n: usize,
    shown: &[usize],
    picked: &HashSet<usize>,
    action: Action,
) -> Vec<usize> {
    let mut rows = shown.to_vec();
    let (first, rest): (Vec<usize>, Vec<usize>) = rows.iter().partition(|i| picked.contains(i));
    let count = rows.len();
    match action {
        Action::MoveFirst => rows = [first, rest].concat(),
        Action::MoveLast => rows = [rest, first].concat(),
        Action::MoveEarlier => {
            for at in 1..count {
                if picked.contains(&rows[at]) && !picked.contains(&rows[at - 1]) {
                    rows.swap(at - 1, at);
                }
            }
        }
        Action::MoveLater => {
            for at in (0..count.saturating_sub(1)).rev() {
                if picked.contains(&rows[at]) && !picked.contains(&rows[at + 1]) {
                    rows.swap(at, at + 1);
                }
            }
        }
        _ => {}
    }
    // An image the search hides stays where it is.
    let mut order: Vec<usize> = (0..n).collect();
    for (&slot, file) in shown.iter().zip(rows) {
        order[slot] = file;
    }
    order
}

/// The new order of a list of `n` after the `picked` places are dragged before place `to` (`n`: to
/// the end), in the order they had.
pub(crate) fn dropped(n: usize, picked: &HashSet<usize>, to: usize) -> Vec<usize> {
    let (first, mut rest): (Vec<usize>, Vec<usize>) = (0..n).partition(|i| picked.contains(i));
    let at = rest.iter().take_while(|&&i| i < to).count();
    rest.splice(at..at, first);
    rest
}

#[cfg(test)]
mod tests {
    /// Risk: the rename is refused as a collection of that name being there already (#381).
    #[test]
    fn a_collection_renamed_to_another_case_on_a_folding_disk_has_its_new_name() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("trip.gqv");
        std::fs::write(&file, "#GQview collection\n#end\n").unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        // As FAT through a FUSE driver, which renames by a plain rename only.
        share.folds_case();
        share.cannot_rename_in_one_step();
        share.cannot_link();
        let picked = crate::files::file_io::PickedFiles::new(vec![file.clone()]);
        let (_, picked) = picked.wait_for_fingerprints();
        let renamed = super::rename(&file, "Trip", &picked);
        drop(share);
        assert_eq!(renamed.map_err(|e| e.to_string()), Ok(dir.join("Trip.gqv")));
        let names: Vec<_> = (std::fs::read_dir(&dir).unwrap())
            .map(|e| e.unwrap().file_name())
            .filter(|name| !name.to_string_lossy().ends_with(".lock"))
            .collect();
        assert_eq!(names, ["Trip.gqv"]);
    }

    /// Risk: only the link's own fingerprint is looked at, and what another program wrote to its
    /// target is lost from the list.
    #[test]
    fn a_linked_collection_changed_meanwhile_is_not_written() {
        let dir = crate::support::test_support::temp_dir();
        let (target, link) = (dir.join("target.gqv"), dir.join("link.gqv"));
        std::fs::write(&target, "\"/a.png\"\n").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let edited = super::edit(
            &link,
            crate::files::file_io::IfMissing::LeaveMissing,
            |all| {
                std::fs::write(&target, "\"/a.png\"\n\"/other.png\"\n").unwrap();
                all.push("/b.png".into());
            },
        );
        assert!(edited.is_err());
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        let kept = std::fs::read_to_string(&target).unwrap();
        assert!(kept.contains("other.png"), "{kept}");
    }

    #[test]
    fn a_collection_trashed_after_its_question_leaves_another_file_alone() {
        use crate::support::test_support::{app_on, run_background_until};
        let dir = crate::support::test_support::temp_dir();
        let gqv = dir.join("trip.gqv");
        std::fs::write(&gqv, "#GQview collection\n").unwrap();
        let picked = (
            gqv.clone(),
            crate::files::file_io::fingerprint(&gqv).unwrap(),
        );
        let picked = crate::files::file_io::PickedFiles::recorded(vec![picked]);
        std::fs::remove_file(&gqv).unwrap();
        std::fs::write(&gqv, "#GQview collection\n\"/another\"\n").unwrap();
        let (mut app, ctx) = app_on(&dir);
        app.trash_collection(&ctx, picked);
        assert!(run_background_until(&mut app, &ctx, |app| !app.working()));
        assert!(std::fs::read_to_string(&gqv).unwrap().contains("another"));
    }

    /// As a click on the row would, also when only hidden images were selected.
    #[test]
    fn a_row_dragged_from_outside_the_selection_lets_the_hidden_selected_go() {
        use std::collections::{BTreeSet, HashSet};
        let d = crate::support::test_support::contract_folder();
        image::RgbImage::new(2, 2).save(d.join("c.png")).unwrap();
        let gqv = (["a", "b", "c"].iter())
            .map(|n| format!("\"{}\"\n", d.join(format!("{n}.png")).display()))
            .collect::<String>();
        for first in [BTreeSet::from([0, 1]), BTreeSet::from([0])] {
            // The move of the round before is saved in the writer thread, before the file is
            // written anew here.
            crate::files::file_io::wait_for_queued_writes();
            std::fs::write(d.join("col.gqv"), format!("#GQview collection\n{gqv}")).unwrap();
            let (mut app, ctx) = crate::support::test_support::app_on(&d.join("col.gqv"));
            assert_eq!(app.list.files().len(), 3);
            app.list.select(first);
            app.list.set_matches(Some(vec![1, 2]));
            assert_eq!(app.list.hidden_selected(), &BTreeSet::from([0]));
            let picked = HashSet::from([2]);
            let order = super::dropped(3, &picked, 0);
            app.move_in_collection(&ctx, picked, order);
            let names: Vec<_> = (app.list.selected_with_hidden().into_iter())
                .map(|i| app.list.files()[i].clone())
                .collect();
            assert_eq!(names.len(), 1, "{names:?}");
            assert!(
                std::path::Path::new(&names[0]).ends_with("c.png"),
                "{names:?}"
            );
        }
        crate::files::file_io::wait_for_queued_writes();
    }

    /// A script opened another one while the dialog was open, which the window then keeps showing.
    #[test]
    fn rename_collection_acts_on_the_one_it_asked_about() {
        let dir = crate::support::test_support::temp_dir();
        let (trip, home) = (dir.join("trip.gqv"), dir.join("home.gqv"));
        for file in [&trip, &home] {
            std::fs::write(file, "#GQview collection\n#end\n").unwrap();
        }
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        crate::support::test_support::open_now(&mut app, &ctx, trip.clone());
        app.run(&ctx, crate::ui::actions::Action::RenameCollection);
        crate::support::test_support::open_now(&mut app, &ctx, home.clone());
        app.act_on_prompt_answer(&ctx, crate::ui::dialogs::Prompt::RenameCollection, "summer");
        let summer = dir.join("summer.gqv");
        assert!(crate::support::test_support::run_background_until(
            &mut app,
            &ctx,
            |_| summer.is_file()
        ));
        assert!(!trip.exists() && home.is_file());
        assert_eq!(app.folder.collection(), Some(home.as_path()));
    }

    #[test]
    fn rename_collection_leaves_another_file_at_the_name_alone() {
        let dir = crate::support::test_support::temp_dir();
        let trip = dir.join("trip.gqv");
        std::fs::write(&trip, "#GQview collection\n#end\n").unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        crate::support::test_support::open_now(&mut app, &ctx, trip.clone());
        app.run(&ctx, crate::ui::actions::Action::RenameCollection);
        app.dialogs.wait_until_folder_taken();
        std::fs::remove_file(&trip).unwrap();
        std::fs::write(&trip, "#GQview collection\n\"/other.png\"\n#end\n").unwrap();
        app.act_on_prompt_answer(&ctx, crate::ui::dialogs::Prompt::RenameCollection, "summer");
        crate::files::file_io::wait_for_queued_writes();
        assert!(trip.is_file() && !dir.join("summer.gqv").exists());
    }

    /// Risk: a collection's lock that waits holds the window.
    #[test]
    fn renames_a_collection_in_the_background() {
        let dir = crate::support::test_support::temp_dir();
        let trip = dir.join("trip.gqv");
        std::fs::write(&trip, "#GQview collection\n#end\n").unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        crate::support::test_support::open_now(&mut app, &ctx, trip.clone());
        // Another window's edit holds the lock until the window has acted, or for two seconds when
        // the window waits for it. It is let go at once after, because the writer thread that waits
        // for it is shared with the other tests.
        let held = crate::files::file_io::file_lock(&trip).unwrap();
        let (release, released) = std::sync::mpsc::channel::<()>();
        crate::support::threads::spawn_in_a_test(move || {
            let _ = released.recv_timeout(std::time::Duration::from_secs(2));
            drop(held);
        });
        app.run(&ctx, crate::ui::actions::Action::RenameCollection);
        let started = std::time::Instant::now();
        app.act_on_prompt_answer(&ctx, crate::ui::dialogs::Prompt::RenameCollection, "summer");
        let waited = started.elapsed();
        drop(release);
        assert!(
            waited < std::time::Duration::from_secs(1),
            "the window waited"
        );
        let summer = dir.join("summer.gqv");
        assert!(crate::support::test_support::run_background_until(
            &mut app,
            &ctx,
            |app| app.folder.collection() == Some(summer.as_path())
        ));
    }

    #[test]
    fn adds_to_a_collection_in_the_background() {
        let dir = crate::support::test_support::temp_dir();
        let a = dir.join("a.png");
        image::RgbImage::new(2, 2).save(&a).unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        assert!(crate::support::test_support::run_background_until(
            &mut app,
            &ctx,
            |a| !a.folder.is_listing()
        ));
        let file = dir.join("trip.gqv");
        std::fs::write(&file, b"").unwrap();
        let targets = app.targets().unwrap();
        app.add_to_collection(&ctx, targets, super::CollectionAddedTo::Saved(file.clone()));
        let told = |app: &crate::App| app.notice.text().is_some_and(|n| n.contains("trip"));
        assert!(crate::support::test_support::run_background_until(
            &mut app, &ctx, told
        ));
        assert_eq!(super::load(&file).unwrap(), [a]);
    }

    /// Risk: the entry is written after a Rename Many moved the names, and names another photo.
    #[test]
    fn an_add_holds_its_files_until_it_is_written() {
        let dir = crate::support::test_support::temp_dir();
        let a = dir.join("a.png");
        image::RgbImage::new(2, 2).save(&a).unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        assert!(crate::support::test_support::run_background_until(
            &mut app,
            &ctx,
            |a| !a.folder.is_listing()
        ));
        let file = dir.join("trip.gqv");
        std::fs::write(&file, b"").unwrap();
        let held = crate::support::threads::HeldStarts::on_this_thread();
        let targets = app.targets().unwrap();
        app.add_to_collection(&ctx, targets, super::CollectionAddedTo::Saved(file.clone()));
        let is_free = app.are_free_to_change(std::slice::from_ref(&a));
        drop(held);
        assert!(!is_free, "a.png was free to change while its add ran");
        assert!(crate::support::test_support::run_background_until(
            &mut app,
            &ctx,
            |app| !app.working()
        ));
        assert_eq!(super::load(&file).unwrap(), std::slice::from_ref(&a));
        assert!(app.are_free_to_change(std::slice::from_ref(&a)));
    }

    /// Not for an unchecked list, keywords written to other files, a Copy of its files or another
    /// add of them.
    #[test]
    fn an_add_waits_only_for_what_moves_its_files() {
        use crate::files::jobs::JobWrites;
        use crate::support::test_support::run_background_until;
        let dir = crate::support::test_support::temp_dir();
        let a = dir.join("a.png");
        image::RgbImage::new(2, 2).save(&a).unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        assert!(run_background_until(&mut app, &ctx, |a| !a
            .folder
            .is_listing()));
        let (file, other) = (dir.join("trip.gqv"), dir.join("other.gqv"));
        std::fs::write(&file, b"").unwrap();
        std::fs::write(&other, b"").unwrap();
        let copying = app.start_job_of("Copying", 1, JobWrites::Copies, vec![a.clone()]);
        let keywords =
            app.start_job_of("Writing", 1, JobWrites::TheirSidecars, vec![dir.join("b")]);
        assert!(copying.is_some() && keywords.is_some());
        app.list.set_unchecked_entries(true);
        // Another add of a.png, held until the test lets it go.
        let held = crate::support::threads::HeldStarts::on_this_thread();
        let targets = app.targets().unwrap();
        app.add_to_collection(
            &ctx,
            targets,
            super::CollectionAddedTo::Saved(other.clone()),
        );
        let other_add = held.next();
        drop(held);
        let targets = app.targets().unwrap();
        app.add_to_collection(&ctx, targets, super::CollectionAddedTo::Saved(file.clone()));
        let added = run_background_until(&mut app, &ctx, |_| {
            super::load(&file).is_ok_and(|entries| entries == std::slice::from_ref(&a))
        });
        other_add.run();
        assert!(added, "refused: {:?}", app.notice.text());
        drop((copying, keywords));
        app.list.set_unchecked_entries(false);
        assert!(run_background_until(&mut app, &ctx, |app| !app.working()));
        assert_eq!(super::load(&other).unwrap(), std::slice::from_ref(&a));
        // A Move of a.png takes its name away, so the add is refused.
        let moving = app.start_job_of("Moving", 1, JobWrites::TheFiles, vec![a.clone()]);
        assert!(moving.is_some());
        std::fs::write(&file, b"").unwrap();
        let targets = app.targets().unwrap();
        app.add_to_collection(&ctx, targets, super::CollectionAddedTo::Saved(file.clone()));
        assert!(run_background_until(&mut app, &ctx, |app| !app.working()));
        assert!(super::load(&file).unwrap().is_empty());
        assert!(
            app.notice
                .text()
                .is_some_and(|t| t.contains("Still working"))
        );
        drop(moving);
        // Work that moves names and is not a job refuses it too: the finish of a Rename Many cut
        // short can swap names.
        app.notice.clear();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let moves_names = crate::files::file_ops::Names::Moved;
        assert!(
            app.run_in_background(&ctx, vec![a.clone()], moves_names, move || {
                let _ = wait.recv();
                None
            })
        );
        let targets = app.targets().unwrap();
        app.add_to_collection(&ctx, targets, super::CollectionAddedTo::Saved(file.clone()));
        assert!(
            app.notice
                .text()
                .is_some_and(|t| t.contains("Still working"))
        );
        go.send(()).unwrap();
        assert!(run_background_until(&mut app, &ctx, |app| !app.working()));
        let targets = app.targets().unwrap();
        app.add_to_collection(&ctx, targets, super::CollectionAddedTo::Saved(file.clone()));
        assert!(run_background_until(&mut app, &ctx, |_| {
            super::load(&file).is_ok_and(|entries| entries == std::slice::from_ref(&a))
        }));
    }

    /// Risk: it is counted as added and then left out of the file without a word.
    #[test]
    fn a_name_with_a_line_break_is_refused_at_the_add() {
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        app.list
            .set_files(["a\nb.png", "c.png"].map(Into::into).to_vec());
        app.list.select([0, 1].into());
        let file = dir.join("trip.gqv");
        std::fs::write(&file, b"").unwrap();
        let targets = app.targets().unwrap();
        app.add_to_collection(&ctx, targets, super::CollectionAddedTo::Saved(file.clone()));
        let told = |app: &crate::App| app.notice.text().is_some_and(|n| n.contains("trip"));
        assert!(crate::support::test_support::run_background_until(
            &mut app, &ctx, told
        ));
        let notice = app.notice.text().unwrap();
        assert!(
            notice.contains("1 added") && notice.contains("line break"),
            "{notice}"
        );
        let errors = app.notice.error_texts();
        assert!(
            errors.len() == 1 && errors[0].contains("line break"),
            "{errors:?}"
        );
        assert_eq!(super::load(&file).unwrap(), [dir.join("c.png")]);
        // The file's own writer leaves such a name out too.
        let text = super::to_text(&[dir.join("a\n/b.png"), dir.join("c.png")], &[]);
        assert_eq!(super::parse(&text), [dir.join("c.png")]);
    }

    #[test]
    fn trashing_a_collection_asks_first() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("trip.gqv");
        std::fs::write(&file, "#GQview collection\n#end\n").unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        crate::support::test_support::open_now(&mut app, &ctx, file.clone());
        app.run(&ctx, crate::ui::actions::Action::TrashCollection);
        assert!(app.dialog_open());
        assert!(file.is_file());
    }

    #[test]
    fn an_edit_keeps_geeqies_lines() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("trip.gqv");
        let geeqie = "#GQview collection\n#created with Geeqie version 2.0\n#geometry: 0 0 400 300\n\"/a.jpg\"\n\"/b.jpg\"\n#end\n";
        std::fs::write(&file, geeqie).unwrap();
        super::edit(
            &file,
            crate::files::file_io::IfMissing::LeaveMissing,
            |all| all.retain(|p| p.as_os_str() != "/a.jpg"),
        )
        .unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("#geometry: 0 0 400 300\n") && text.contains("\"/b.jpg\""));
        assert!(!text.contains("/a.jpg") && text.ends_with("#end\n"));
    }

    #[test]
    fn an_edit_never_writes_over_a_change_made_after_its_read() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("trip.gqv");
        std::fs::write(&file, "#GQview collection\n\"/a.jpg\"\n#end\n").unwrap();
        let theirs = "#GQview collection\n\"/a.jpg\"\n\"/their.jpg\"\n#end\n";
        let edited = super::edit(
            &file,
            crate::files::file_io::IfMissing::LeaveMissing,
            |all| {
                std::fs::write(&file, theirs).unwrap();
                all.push("/b.jpg".into());
            },
        );
        assert!(edited.is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs);
    }

    /// The link itself is replaced.
    #[test]
    fn an_edit_never_writes_through_a_link() {
        let dir = crate::support::test_support::temp_dir();
        let target = dir.join("notes.txt");
        // The file linked to holds a line of its own, which must not be copied in.
        let text = "#GQview collection\n\"/a.jpg\"\nsecret\n\"/b.jpg\"\n#end\n";
        std::fs::write(&target, text).unwrap();
        let file = dir.join("trip.gqv");
        std::os::unix::fs::symlink(&target, &file).unwrap();
        super::edit(
            &file,
            crate::files::file_io::IfMissing::LeaveMissing,
            |all| all.retain(|p| p.as_os_str() != "/a.jpg"),
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), text);
        assert!(!std::fs::symlink_metadata(&file).unwrap().is_symlink());
        assert_eq!(super::load(&file).unwrap(), [PathBuf::from("/b.jpg")]);
        assert!(!std::fs::read_to_string(&file).unwrap().contains("secret"));
    }

    /// Risk: Remove leaves the entry in the file, and a reorder puts it last. The entries left are
    /// written as the user spelled them.
    #[test]
    fn an_edit_finds_an_entry_named_through_a_link() {
        let dir = crate::support::test_support::temp_dir();
        std::fs::create_dir_all(dir.join("real")).unwrap();
        std::os::unix::fs::symlink(dir.join("real"), dir.join("link")).unwrap();
        let (real, file) = (dir.canonicalize().unwrap().join("real"), dir.join("c.gqv"));
        let spelled = [
            dir.join("real/b.jpg"),
            dir.join("link/a.jpg"),
            dir.join("real/c.jpg"),
        ];
        let text: String = spelled
            .iter()
            .map(|p| format!("\"{}\"\n", p.display()))
            .collect();
        std::fs::write(&file, format!("#GQview collection\n{text}#end\n")).unwrap();
        let ours = ["a.jpg", "b.jpg", "c.jpg"].map(|n| real.join(n));
        super::edit(
            &file,
            crate::files::file_io::IfMissing::LeaveMissing,
            |all| super::reorder(all, &ours),
        )
        .unwrap();
        let order = [&spelled[1], &spelled[0], &spelled[2]].map(|p| p.to_path_buf());
        assert_eq!(super::load(&file).unwrap(), order);
        super::edit(
            &file,
            crate::files::file_io::IfMissing::LeaveMissing,
            |all| all.retain(|p| *p != ours[0]),
        )
        .unwrap();
        assert_eq!(super::load(&file).unwrap(), &order[1..]);
    }

    #[test]
    fn a_list_opened_by_a_relative_path_keeps_its_entries() {
        let dir = std::path::PathBuf::from(format!("glimt-test-list-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("show.m3u"), "a.jpg\nsub/b.jpg\n").unwrap();
        let got = super::load(&dir.join("show.m3u")).unwrap();
        let here = std::env::current_dir().unwrap().join(&dir);
        assert_eq!(got, [here.join("a.jpg"), here.join("sub/b.jpg")]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Such as /home on /var/home: the rename names the folder by its real path.
    #[test]
    fn an_entry_through_a_link_follows_its_folder_renamed() {
        let dir = crate::support::test_support::temp_dir();
        std::fs::create_dir_all(dir.join("base/pics")).unwrap();
        std::os::unix::fs::symlink(dir.join("base"), dir.join("top")).unwrap();
        let file = dir.join("c.gqv");
        let entry = dir.join("top/pics/a.jpg");
        let text = format!("#GQview collection\n\"{}\"\n#end\n", entry.display());
        std::fs::write(&file, text).unwrap();
        let base = dir.canonicalize().unwrap().join("base");
        let pairs = [(base.join("pics"), base.join("new"))];
        std::fs::rename(&pairs[0].0, &pairs[0].1).unwrap();
        let moved = crate::files::file_ops::moves_by_source(&pairs);
        super::edit(
            &file,
            crate::files::file_io::IfMissing::LeaveMissing,
            |all| {
                for p in all {
                    if let Some(to) = crate::files::file_ops::new_place(p, &moved) {
                        *p = to;
                    }
                }
            },
        )
        .unwrap();
        assert_eq!(super::load(&file).unwrap(), [base.join("new/a.jpg")]);
    }

    /// Images only in the file (added elsewhere) go last, those taken out elsewhere stay out.
    #[test]
    fn reorders_what_is_there() {
        let p = |names: &[&str]| -> Vec<PathBuf> { names.iter().map(PathBuf::from).collect() };
        let mut all = p(&["/a", "/b", "/c", "/new"]);
        super::reorder(&mut all, &p(&["/c", "/gone", "/a", "/b"]));
        assert_eq!(all, p(&["/c", "/a", "/b", "/new"]));
    }

    /// Risk: an entry on a disk not mounted goes to the end of the file at each move.
    #[test]
    fn entries_the_window_does_not_list_keep_their_place() {
        let p = |names: &[&str]| -> Vec<PathBuf> { names.iter().map(PathBuf::from).collect() };
        let mut all = p(&["/usb/a", "/b", "/c", "/d"]);
        super::reorder(&mut all, &p(&["/d", "/b", "/c"]));
        assert_eq!(all, p(&["/usb/a", "/d", "/b", "/c"]));
        let mut all = p(&["/c", "/usb/a", "/b"]);
        super::reorder(&mut all, &p(&["/b", "/c"]));
        assert_eq!(all, p(&["/b", "/usb/a", "/c"]));
    }

    use std::path::PathBuf;

    #[test]
    fn reads_plain_lists() {
        let text = b"#EXTM3U\r\nb.jpg\r\n\n  \"sub/a b.jpg\"\n/abs/c.png\n\
                     file:///abs/with%20space.jpg\n# a comment\nb.jpg\n../Pictures/./d.jpg\n\
                     file://localhost/abs/e.jpg\nfile://nas/abs/f.jpg\nfile:///abs/100%+4.jpg\n";
        let paths = super::parse_list(text, std::path::Path::new("/lists"));
        assert_eq!(
            paths,
            [
                "/lists/b.jpg",
                "/lists/sub/a b.jpg",
                "/abs/c.png",
                "/abs/with space.jpg",
                "/Pictures/d.jpg",
                "/abs/e.jpg",
                "/abs/100%+4.jpg"
            ]
            .map(PathBuf::from)
        );
        assert!(super::is_list(std::path::Path::new("x.M3U")));
        assert!(!super::is_list(std::path::Path::new("x.gqv")));
    }

    #[test]
    fn survives_broken_lists() {
        let seed = b"#EXTM3U\nb.jpg\n\"sub/a.jpg\"\nfile:///x%2Fy%zz.jpg\n";
        for bytes in crate::support::test_support::broken(seed) {
            super::parse_list(&bytes, std::path::Path::new("/"));
        }
    }

    /// As Rename Collection takes it.
    fn picked(file: &std::path::Path) -> crate::files::file_io::PickedFingerprints {
        let picked = crate::files::file_io::PickedFiles::new(vec![file.to_path_buf()]);
        picked.wait_for_fingerprints().1
    }

    /// Risk: another window's edit lands in a new file of the old name.
    #[test]
    fn rename_waits_for_an_edit() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("trip.gqv");
        std::fs::write(&file, "#GQview collection\n\"/a.jpg\"\n").unwrap();
        let held = crate::files::file_io::file_lock(&file).unwrap();
        let renaming = {
            let file = file.clone();
            crate::support::threads::spawn_in_a_test(move || {
                super::rename(&file, "trip 2024", &picked(&file))
            })
        };
        std::thread::sleep(std::time::Duration::from_millis(150));
        assert!(file.exists(), "renamed while the edit held the lock");
        drop(held);
        let new = renaming.join().unwrap().unwrap();
        assert!(!file.exists() && new.exists());
    }

    /// Never over another collection or to a name that is no file.
    #[test]
    fn renames_in_place() {
        let dir = crate::support::test_support::temp_dir();
        let (a, b) = (dir.join("a.gqv"), dir.join("b.gqv"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        assert!(super::rename(&a, "b", &picked(&a)).is_err());
        assert!(super::rename(&a, "x/y", &picked(&a)).is_err());
        assert_eq!(
            super::rename(&a, " Travel ", &picked(&a)).unwrap(),
            dir.join("Travel.gqv")
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("Travel.gqv")).unwrap(),
            "a"
        );
    }

    #[test]
    fn reads_and_writes_geeqie_collections() {
        let paths = [
            PathBuf::from("/a b/c.jpg"),
            PathBuf::from("/x/\"quoted\".png"),
        ];
        let text = super::to_text(&paths, &[]);
        assert!(text.starts_with(b"#GQview collection\n"));
        assert_eq!(super::parse(&text), paths);
        // As Geeqie writes it, with its geometry line; relative paths and a second line of the same
        // file are left out.
        let geeqie =
            b"#GQview collection\n#geometry: 0 0 400 300\n\"/p/1.jpg\"\n\"rel.jpg\"\n\"/p/1.jpg\"\n#end\n";
        assert_eq!(super::parse(geeqie), [PathBuf::from("/p/1.jpg")]);
        // A new one is made, also in a folder not there yet (a new install), and one that cannot be
        // read is left as it is.
        let own = crate::support::test_support::temp_dir();
        let dir = own.join("new");
        let file = dir.join("a.gqv");
        let free = |paths: &[PathBuf]| super::EntriesFreeToChange {
            paths: paths.to_vec(),
            _held_while_added: None,
        };
        assert_eq!(
            super::append(
                &file,
                &free(&paths),
                crate::files::file_io::IfMissing::Create
            )
            .unwrap(),
            2
        );
        assert_eq!(
            super::append(
                &file,
                &free(&paths[..1]),
                crate::files::file_io::IfMissing::LeaveMissing
            )
            .unwrap(),
            0
        );
        let new = PathBuf::from("/n.jpg");
        assert_eq!(
            super::append(
                &file,
                &free(&[new.clone(), new]),
                crate::files::file_io::IfMissing::LeaveMissing
            )
            .unwrap(),
            1
        );
        // A collection picked from the menu that was renamed or trashed since is not made again.
        let gone = dir.join("gone.gqv");
        let e = super::append(
            &gone,
            &free(&paths),
            crate::files::file_io::IfMissing::LeaveMissing,
        )
        .unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
        assert!(crate::files::file_io::is_surely_gone(&gone));
        // A link to itself: reading fails, though not as missing.
        let unreadable = dir.join("b.gqv");
        std::os::unix::fs::symlink(&unreadable, &unreadable).unwrap();
        assert!(
            super::append(
                &unreadable,
                &free(&paths),
                crate::files::file_io::IfMissing::Create
            )
            .is_err()
        );
        assert!(unreadable.symlink_metadata().unwrap().is_symlink());
    }

    /// One takes an image out, the other renames another. A gone collection is not made again.
    #[test]
    fn keeps_what_other_windows_changed() {
        let p = |s: &str| PathBuf::from(s);
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("c.gqv");
        std::fs::write(&file, super::to_text(&[p("/a"), p("/b"), p("/c")], &[])).unwrap();
        super::edit(
            &file,
            crate::files::file_io::IfMissing::LeaveMissing,
            |all| all.retain(|x| x != &p("/a")),
        )
        .unwrap();
        super::edit(
            &file,
            crate::files::file_io::IfMissing::LeaveMissing,
            |all| (all.iter_mut().filter(|x| **x == p("/c"))).for_each(|x| *x = p("/d")),
        )
        .unwrap();
        assert_eq!(super::load(&file).unwrap(), [p("/b"), p("/d")]);
        // A change that changes nothing leaves the file as it was.
        let written = std::fs::metadata(&file).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        super::edit(
            &file,
            crate::files::file_io::IfMissing::LeaveMissing,
            |all| all.retain(|_| true),
        )
        .unwrap();
        assert_eq!(
            std::fs::metadata(&file).unwrap().modified().unwrap(),
            written
        );
        let gone = dir.join("gone.gqv");
        assert!(
            super::edit(
                &gone,
                crate::files::file_io::IfMissing::LeaveMissing,
                |all| all.clear()
            )
            .is_err()
        );
        assert!(!gone.exists());
    }

    /// Risk: it keeps the old names, and the user is not told.
    #[test]
    fn a_saved_collection_that_cannot_follow_its_files_is_told() {
        use std::os::unix::fs::PermissionsExt;
        let dir = super::collections_dir().unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let saved = dir.join(format!("read-only-{}.gqv", std::process::id()));
        let from = PathBuf::from(format!("/glimt-test-moved-{}/a.png", std::process::id()));
        std::fs::write(&saved, super::to_text(std::slice::from_ref(&from), &[])).unwrap();
        std::fs::set_permissions(&saved, std::fs::Permissions::from_mode(0o444)).unwrap();
        crate::files::file_io::take_saves_failed();
        super::follow_in_collections(&[(from.clone(), from.with_file_name("b.png"))], None);
        crate::files::file_io::wait_for_queued_writes();
        let told = crate::files::file_io::take_saves_failed();
        std::fs::remove_file(&saved).unwrap();
        let name = saved.display().to_string();
        assert!(told.iter().any(|e| e.contains(&name)), "{told:?}");
    }

    /// A line of the collection cannot hold it. Risk: it is left out of the file without a word.
    #[test]
    fn an_entry_moved_to_a_name_with_a_line_break_is_told() {
        let dir = super::collections_dir().unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let saved = dir.join(format!("line-break-{}.gqv", std::process::id()));
        let from = PathBuf::from(format!(
            "/glimt-test-line-break-{}/a.png",
            std::process::id()
        ));
        let kept = from.with_file_name("b.png");
        std::fs::write(&saved, super::to_text(&[from.clone(), kept.clone()], &[])).unwrap();
        crate::files::file_io::take_saves_failed();
        let to = from.parent().unwrap().join("new\nline/a.png");
        super::follow_in_collections(&[(from, to)], None);
        crate::files::file_io::wait_for_queued_writes();
        let told = crate::files::file_io::take_saves_failed();
        let now = super::load(&saved).unwrap();
        std::fs::remove_file(&saved).unwrap();
        assert_eq!(now, [kept]);
        assert!(told.iter().any(|e| e.contains("line break")), "{told:?}");
    }

    /// The entry is written as it was spelled, whatever its real path.
    #[test]
    fn an_entry_through_a_link_to_a_name_with_a_line_break_is_kept() {
        let dir = crate::support::test_support::temp_dir();
        std::fs::create_dir_all(dir.join("new\nline")).unwrap();
        std::os::unix::fs::symlink(dir.join("new\nline"), dir.join("link")).unwrap();
        let (kept, taken_out) = (dir.join("link/a.png"), dir.join("b.png"));
        let saved = dir.join("c.gqv");
        std::fs::write(
            &saved,
            super::to_text(&[kept.clone(), taken_out.clone()], &[]),
        )
        .unwrap();
        crate::files::file_io::take_saves_failed();
        super::edit(
            &saved,
            crate::files::file_io::IfMissing::LeaveMissing,
            |all| all.retain(|p| *p != taken_out),
        )
        .unwrap();
        let now = super::load(&saved).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(now, [kept]);
    }

    #[test]
    fn survives_broken_files() {
        let paths = [PathBuf::from("/a b/c.jpg"), PathBuf::from("/x/\"q\".png")];
        for text in crate::support::test_support::broken(&super::to_text(&paths, &[])) {
            super::parse(&text);
        }
    }

    /// Risk: Delete acts on a file that the list no longer names.
    #[test]
    fn a_plain_list_read_again_shows_its_files_change_and_keeps_the_windows() {
        use crate::support::test_support::{app_on, run_background_until};
        use crate::ui::actions::Action;
        let dir = crate::support::test_support::temp_dir();
        for name in ["a.png", "b.png", "c.png", "d.png"] {
            image::RgbImage::new(2, 2).save(dir.join(name)).unwrap();
        }
        let list = dir.join("show.m3u");
        std::fs::write(&list, "a.png\nb.png\nc.png\n").unwrap();
        let (mut app, ctx) = app_on(&list);
        let names = |app: &crate::App| -> Vec<String> {
            (0..app.list.files().len())
                .map(|i| {
                    app.path(i)
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect()
        };
        let refresh = |app: &mut crate::App| {
            app.run(&ctx, Action::Refresh);
            assert!(run_background_until(app, &ctx, |a| !a.folder.is_listing()));
        };
        assert_eq!(names(&app), ["a.png", "b.png", "c.png"]);
        // The window takes b out, and moves c first.
        app.list.select([1].into());
        app.run(&ctx, Action::RemoveFromCollection);
        app.list.select([1].into());
        app.run(&ctx, Action::MoveFirst);
        assert_eq!(names(&app), ["c.png", "a.png"]);
        // A script appends d and takes a out.
        crate::files::file_io::wait_for_queued_writes();
        std::fs::write(&list, "b.png\nc.png\nd.png\n").unwrap();
        refresh(&mut app);
        assert_eq!(names(&app), ["c.png", "d.png"]);
        // The list is never written.
        assert_eq!(
            std::fs::read_to_string(&list).unwrap(),
            "b.png\nc.png\nd.png\n"
        );
    }

    /// Risk: copies of every list shown stay for the life of the process, 70 MB for one of 500,000
    /// photos.
    #[test]
    fn the_changes_to_a_plain_list_go_with_the_list() {
        use crate::support::test_support::{open_now, run_background_until};
        let dir = crate::support::test_support::temp_dir();
        for name in ["a.png", "b.png", "c.png"] {
            image::RgbImage::new(2, 2).save(dir.join(name)).unwrap();
        }
        let list = dir.join("left.m3u");
        std::fs::write(&list, "a.png\nb.png\nc.png\n").unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&list);
        let list = std::path::absolute(&list).unwrap();
        app.list.select([1].into());
        app.run(&ctx, crate::ui::actions::Action::RemoveFromCollection);
        crate::files::file_io::wait_for_queued_writes();
        {
            let lists = super::lock_even_if_poisoned(&super::WINDOW_LISTS);
            let kept = &lists[&list];
            assert_eq!(kept.taken_out.len(), 1);
            assert!(kept.order.is_none() && kept.put_in.is_empty());
        }
        open_now(&mut app, &ctx, dir.clone());
        assert!(run_background_until(&mut app, &ctx, |a| !a
            .folder
            .is_listing()));
        crate::files::file_io::wait_for_queued_writes();
        assert!(!super::lock_even_if_poisoned(&super::WINDOW_LISTS).contains_key(&list));
    }

    /// Here the shown image with nothing selected. Risk: Move First does nothing and says nothing.
    #[test]
    fn a_move_of_an_image_the_search_hides_is_refused() {
        use crate::ui::actions::Action;
        let dir = crate::support::test_support::temp_dir();
        let names = ["a.png", "b.png", "c.png"];
        let mut gqv = String::from("#GQview collection\n");
        for name in names {
            image::RgbImage::new(2, 2).save(dir.join(name)).unwrap();
            gqv += &format!("\"{}\"\n", dir.join(name).display());
        }
        std::fs::write(dir.join("hid.gqv"), gqv).unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir.join("hid.gqv"));
        let order = |app: &crate::App| -> Vec<String> {
            (0..app.list.files().len())
                .map(|i| {
                    app.path(i)
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect()
        };
        app.show_file(&ctx, 2);
        app.list.clear_selection();
        app.search.set_query(r"re:/a\.png$");
        app.update_search(&ctx);
        app.notice.clear();
        app.run(&ctx, Action::MoveFirst);
        assert_eq!(order(&app), names);
        let hides =
            crate::support::lang::tr("The search hides files this would act on: clear it first");
        assert_eq!(app.notice.text(), Some(hides.as_str()));
    }

    /// The image passes the one shown before it, and an image the search hides keeps its place. A
    /// search that shows another order than the collection's refuses the move.
    #[test]
    fn a_move_under_a_search_moves_a_row_as_shown() {
        use crate::ui::actions::Action;
        let dir = crate::support::test_support::temp_dir();
        let names = ["a1.png", "x.png", "a2.png"];
        let mut gqv = String::from("#GQview collection\n");
        for name in names {
            image::RgbImage::new(2, 2).save(dir.join(name)).unwrap();
            gqv += &format!("\"{}\"\n", dir.join(name).display());
        }
        std::fs::write(dir.join("rows.gqv"), gqv).unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir.join("rows.gqv"));
        let order = |app: &crate::App| -> Vec<String> {
            (0..app.list.files().len())
                .map(|i| {
                    app.path(i)
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect()
        };
        assert_eq!(order(&app), names);
        app.search.set_query(r"re:/a\d\.png$");
        app.update_search(&ctx);
        app.list.select([2].into());
        app.run(&ctx, Action::MoveEarlier);
        assert_eq!(order(&app), ["a2.png", "x.png", "a1.png"]);
        // Fuzzy, a2 ranks before a1 here: the rows are not in the collection's order.
        app.search.set_query("a1");
        app.update_search(&ctx);
        app.list.set_matches(Some(vec![2, 0]));
        app.list.select([0].into());
        app.run(&ctx, Action::MoveEarlier);
        assert_eq!(order(&app), ["a2.png", "x.png", "a1.png"]);
        assert!(
            app.notice
                .text()
                .unwrap_or_default()
                .contains("another order")
        );
        crate::files::file_io::wait_for_queued_writes();
    }

    /// Never past another moved one, and to the start or the end in their own order.
    #[test]
    fn moves_in_a_collection() {
        use super::{Action, moved};
        let set = |v: &[usize]| v.iter().copied().collect();
        // 0 1 2 3 4 5 with 1, 2 and 5 picked.
        let picked = set(&[1, 2, 5]);
        let all = [0, 1, 2, 3, 4, 5];
        assert_eq!(
            moved(6, &all, &picked, Action::MoveEarlier),
            [1, 2, 0, 3, 5, 4]
        );
        assert_eq!(
            moved(6, &all, &picked, Action::MoveLater),
            [0, 3, 1, 2, 4, 5]
        );
        assert_eq!(
            moved(6, &all, &picked, Action::MoveFirst),
            [1, 2, 5, 0, 3, 4]
        );
        assert_eq!(
            moved(6, &all, &picked, Action::MoveLast),
            [0, 3, 4, 1, 2, 5]
        );
        // At the edge already: where it was.
        assert_eq!(
            moved(3, &[0, 1, 2], &set(&[0]), Action::MoveEarlier),
            [0, 1, 2]
        );
        assert_eq!(
            moved(0, &[], &set(&[]), Action::MoveLater),
            Vec::<usize>::new()
        );
        // [a1, x, a2] under a search that shows a1 and a2: a2 passes a1, the row before it, and x
        // keeps its place.
        assert_eq!(
            moved(3, &[0, 2], &set(&[2]), Action::MoveEarlier),
            [2, 1, 0]
        );
        assert_eq!(moved(3, &[0, 2], &set(&[0]), Action::MoveLater), [2, 1, 0]);
        assert_eq!(moved(3, &[0, 2], &set(&[2]), Action::MoveFirst), [2, 1, 0]);
        // Dragged before 4, before 0, to the end, and onto a place of their own.
        use super::dropped;
        assert_eq!(dropped(6, &picked, 4), [0, 3, 1, 2, 5, 4]);
        assert_eq!(dropped(6, &picked, 0), [1, 2, 5, 0, 3, 4]);
        assert_eq!(dropped(6, &picked, 6), [0, 3, 4, 1, 2, 5]);
        assert_eq!(dropped(6, &picked, 2), [0, 1, 2, 5, 3, 4]);
    }

    /// Risk: an image outside the list's folder is written with `..` steps from the link, which
    /// read back from the real path name another folder.
    #[test]
    fn a_list_saved_through_a_link_reads_back_by_either_path() {
        use crate::support::test_support::run_background_until;
        let dir = crate::support::test_support::temp_dir();
        let photos = dir.join("data/photos");
        std::fs::create_dir_all(photos.join("trip")).unwrap();
        std::fs::create_dir_all(photos.join("lists")).unwrap();
        let photos = std::fs::canonicalize(&photos).unwrap();
        std::os::unix::fs::symlink(&photos, dir.join("link")).unwrap();
        let images = [photos.join("trip/a.png"), photos.join("lists/b.png")];
        for image in &images {
            image::RgbImage::new(2, 2).save(image).unwrap();
        }
        let (mut app, ctx) = crate::support::test_support::app_on(&photos);
        let through_link = dir.join("link/lists/l.txt");
        let list = super::PickedListName::picked(through_link.clone(), None).unwrap();
        app.save_list(&ctx, images.to_vec(), list);
        assert!(run_background_until(&mut app, &ctx, |app| !app.working()));
        let text = std::fs::read_to_string(&through_link).unwrap();
        assert!(text.ends_with("\nb.png\n"), "{text}");
        assert_eq!(super::entries_by_real_path(&through_link).unwrap(), images);
        let through_real_path = photos.join("lists/l.txt");
        assert_eq!(
            super::entries_by_real_path(&through_real_path).unwrap(),
            images
        );
    }

    /// Also names that a plain line would read as another name or a comment. A name with a line
    /// break is left out and counted.
    #[test]
    fn a_saved_list_reads_back_as_the_same_files() {
        use std::os::unix::ffi::OsStrExt;
        use std::path::Path;
        let base = Path::new("/lists/sub");
        let names: [&[u8]; 12] = [
            b"/lists/sub/a.jpg",
            b"/lists/sub/deeper/b c.jpg",
            b"/lists/other/d.jpg",
            b"/e.jpg",
            b"/lists/sub/#f.jpg",
            b"/lists/sub/ g.jpg ",
            b"/lists/sub/h.jpg\r",
            b"/lists/sub/\"i\".jpg",
            "/lists/sub/æøå.jpg".as_bytes(),
            b"/lists/sub/\xff.jpg",
            b"/lists/sub",
            b"/lists/sub/line\nbreak.jpg",
        ];
        let paths: Vec<PathBuf> = (names.iter())
            .map(|n| PathBuf::from(std::ffi::OsStr::from_bytes(n)))
            .collect();
        let (text, left_out) = super::list_text(&paths, base);
        assert_eq!(left_out, 1);
        let lines: Vec<&[u8]> = text.split(|&b| b == b'\n').collect();
        let head = format!("# Saved by Glimt {}", env!("CARGO_PKG_VERSION"));
        assert_eq!(lines[0], head.as_bytes());
        assert_eq!(
            lines[1..5],
            [
                &b"a.jpg"[..],
                b"deeper/b c.jpg",
                b"/lists/other/d.jpg",
                b"/e.jpg"
            ]
        );
        assert_eq!(super::parse_list(&text, base), paths[..11]);
    }
}
