//! The side panel. It holds the folder list, the file list or icon grid with its thumbnails,
//! dragging and the rubber band, and the status bar under it.

use crate::files::config::{sort_folders_from, sort_folders_path};
use crate::files::external::is_video;
use crate::files::file_io::{Identity, is_another_file};
use crate::files::file_ops::{Job, JobState, StopButton};
use crate::model::folder::{REST_AFTER_LISTING, add_sent_sizes};
use crate::model::listing::{ImagesAwaited, ReadsFirst, SORTS, Types, list_folder};
use crate::support::format::{
    NOT_COUNTED_ON_A_SHARE, ShownText, count, escaped_file_name, escaped_name, human_size,
    middle_cut, shown_time, size_text, thousands,
};
use crate::support::lang::tr;
use crate::support::threads::lock_even_if_poisoned;
use crate::support::threads::{self, Busy, Unwaited};
use crate::support::threads::{KeptAnswerSender, Receiving, Took, Working, kept_answer_channel};
use crate::ui::actions::Action;
use crate::ui::dialogs::{Pick, entered};
use crate::ui::menus::{DrawShown, PaintShown, ShownTip};
use crate::ui::menus::{
    button, checkbox, radio_choice, scroll_menu, selectable, small_button, submenu,
};
use crate::ui::workers::spawn_thumbnailers;
use crate::viewer::view::{Failure, broken_mark, pane_map};
use crate::{files::config, model::collections, tf, ui::theme};
use eframe::egui;
use std::collections::HashMap;
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Thumbnail box in the file list, in points (Geeqie's default 96×72).
pub(crate) const THUMB_SIZES: [egui::Vec2; 3] = [
    egui::vec2(96.0, 72.0),
    egui::vec2(128.0, 96.0),
    egui::vec2(192.0, 144.0),
];

/// What a cell of the thumbnail grid adds to the thumbnail, which has its name below.
pub(crate) const CELL_PADDING: egui::Vec2 = egui::vec2(8.0, 26.0);

/// What a cell adds to the thumbnail without the name: the same margin all round.
const CELL_PADDING_NO_NAME: egui::Vec2 = egui::vec2(8.0, 8.0);

/// Whether thumbnails come from the freedesktop "large" cache, for big ones or a scaled
/// screen. The workers read it.
pub(crate) static LARGE_THUMBS: AtomicBool = AtomicBool::new(false);

/// Thumbnail jobs further than this from the visible rows are skipped.
pub(crate) const THUMB_MARGIN: usize = 20;

/// Width of the size and date columns in the file list (points).
pub(crate) const DATE_WIDTH: f32 = 140.0;

pub(crate) const DETAILS_WIDTH: f32 = DATE_WIDTH + 90.0;

/// Thumbnails kept in memory (≈ 64 kB each) before those far from view are dropped.
pub(crate) const MAX_THUMBS: usize = 600;

/// The most questions about sizes and dates that wait in the thread that answers them. The
/// newest are answered first, as they are the rows on screen. The older ones are about rows
/// scrolled past, and they are dropped, so that on a slow share the rows on screen do not wait
/// behind thousands of them. A row dropped and still drawn is asked about again.
const SIZES_AND_DATES_WAITING: usize = 500;

/// The time of one pulse of the activity line, in seconds.
const ACTIVITY_PULSE: f64 = 1.2;

/// The faintest the activity line pulses to, so that it never goes out while a folder is read.
const ACTIVITY_FAINTEST: f32 = 0.25;

/// A rectangle being dragged in the icon grid to select.
pub(crate) struct RubberBand {
    /// Where it started, from the top left of the grid's content, so it scrolls along.
    start: egui::Vec2,
    /// The selection before it, kept with Ctrl or Shift.
    before: std::collections::BTreeSet<usize>,
    /// Whether the pointer has moved far enough to be a rectangle and not a click.
    moved: bool,
    /// The rows and columns it touched when the selection was last made from it.
    touched: Option<[usize; 4]>,
}

/// The files whose thumbnails are on screen, sorted, for the thumbnail workers to make first.
/// `[0]` is for the file list, and `[1]` for pan view. They are paths, not places in the list,
/// because a listing moves the files while the jobs wait.
pub(crate) type OnScreenFiles = Arc<Mutex<[Vec<PathBuf>; 2]>>;

/// The thumbnails for the file list. It holds those made, those being made, and the workers
/// that make them.
pub(crate) struct Thumbs {
    /// The file list's thumbnails by file name, each with the identity the list knew the file
    /// by when it was asked for. `None` means it could not be made. A thumbnail whose name
    /// another file has taken since is made again.
    textures: HashMap<OsString, (Identity, Option<egui::TextureHandle>)>,
    /// The thumbnails being made, by file name, with the number of the last request and the
    /// identity it was asked for. An answer to an earlier request, made before the file changed
    /// or a setting changed the look, is dropped, also when it comes after the later one's: the
    /// workers run side by side.
    pending: HashMap<OsString, (u64, Identity)>,
    /// The number of the last request made.
    last_request_number: u64,
    /// (file, the folder opened, request number)
    requests: mpsc::Sender<(PathBuf, PathBuf, u64)>,
    /// The answers as (file, request number, thumbnail). The outer `None` means it was skipped
    /// because it scrolled out of view.
    answers: mpsc::Receiver<(PathBuf, u64, Option<Option<egui::ColorImage>>)>,
    /// The files the file list (or film strip) shows, with some rows around them, and those pan
    /// view shows, both sorted. A thumbnail job for another file is skipped. It holds files
    /// rather than a range, because the matches of a search, or pan view's days, are spread
    /// over the whole folder.
    on_screen: OnScreenFiles,
    /// The rows the file list showed last, in the list as shown. Thumbnails near them are kept.
    list_rows: std::ops::Range<usize>,
    /// Workers write new thumbnails to the shared cache (Preferences).
    saves_to_cache: Arc<AtomicBool>,
}

impl Thumbs {
    /// Thumbnails with workers of their own, so scrolling the list never delays the shown
    /// image. `rotate` is the decoders' Auto Rotate, and on a share each thumbnail waits for
    /// the images `awaited` first.
    pub(crate) fn new(
        ctx: &egui::Context,
        workers: usize,
        (rotate, awaited): (&Arc<AtomicBool>, &ImagesAwaited),
        save: bool,
    ) -> Self {
        let on_screen: OnScreenFiles = Arc::default();
        let saves_to_cache = Arc::new(AtomicBool::new(save));
        let (requests, answers) =
            spawn_thumbnailers(ctx, workers, (rotate, awaited), &on_screen, &saves_to_cache);
        Thumbs {
            textures: HashMap::new(),
            pending: HashMap::new(),
            last_request_number: 0,
            requests,
            answers,
            on_screen,
            list_rows: 0..0,
            saves_to_cache,
        }
    }

    /// The thumbnail of `name`, if one was made of the file with the identity `identity`.
    pub(crate) fn thumbnail_of(
        &self,
        name: &OsStr,
        identity: Identity,
    ) -> Option<&egui::TextureHandle> {
        self.made_of(name, identity)?.as_ref()
    }

    /// Returns whether a thumbnail is being made.
    #[cfg(test)]
    pub(crate) fn is_making_any(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Keeps `texture` as the thumbnail of `name`, made of the file with `identity`, as a
    /// worker's answer would.
    #[cfg(test)]
    pub(crate) fn keep_thumbnail(
        &mut self,
        name: &OsStr,
        identity: Identity,
        texture: egui::TextureHandle,
    ) {
        self.textures.insert(name.into(), (identity, Some(texture)));
    }

    /// The thumbnail of `name` made of the file with the identity `identity`, or `None` when
    /// none was. A thumbnail made of another file of that name does not count.
    fn made_of(&self, name: &OsStr, identity: Identity) -> Option<&Option<egui::TextureHandle>> {
        let (made_of, texture) = self.textures.get(name)?;
        (!is_another_file(*made_of, identity)).then_some(texture)
    }

    /// Forgets the thumbnail of `name`, made or being made, so it is made again. The answer of
    /// one being made is dropped when it comes, because it shows the file's old contents.
    pub(crate) fn forget(&mut self, name: &OsStr) {
        self.textures.remove(name);
        self.pending.remove(name);
    }

    /// Forgets every thumbnail, as another folder opens.
    pub(crate) fn forget_all(&mut self) {
        self.textures.clear();
        self.pending.clear();
    }

    /// Asks the workers for the thumbnail of the file at `path`, named `name` in the list with
    /// the identity `identity`, unless it is being made already. `listed` is the folder opened,
    /// by which a tree's thumbnails are set aside while its share does not answer.
    fn ask(&mut self, name: &OsStr, path: PathBuf, listed: &Path, identity: Identity) {
        let asked = self.pending.get(name);
        if asked.is_none_or(|&(_, asked)| is_another_file(asked, identity)) {
            self.last_request_number += 1;
            (self.pending).insert(name.to_owned(), (self.last_request_number, identity));
            let _ = self
                .requests
                .send((path, listed.to_owned(), self.last_request_number));
        }
    }

    /// Returns, when the answer to request `n` for `name` is the one to show, the identity it
    /// was asked for, and takes the request as answered. Returns `None` otherwise.
    fn answered(&mut self, name: &OsStr, n: u64) -> Option<Identity> {
        let (asked, identity) = *self.pending.get(name)?;
        (asked == n).then(|| {
            self.pending.remove(name);
            identity
        })
    }

    /// Whether the workers write new thumbnails to the shared cache.
    pub(crate) fn save_to_cache(&self, save: bool) {
        self.saves_to_cache.store(save, Ordering::Relaxed);
    }

    /// The files pan view shows, sorted, for the workers to make.
    pub(crate) fn pan_view_shows(&self, files: Vec<PathBuf>) {
        lock_even_if_poisoned(&self.on_screen)[1] = files;
    }

    /// The rows the file list showed last.
    pub(crate) fn list_rows(&self) -> std::ops::Range<usize> {
        self.list_rows.clone()
    }
}

/// The file list in the side panel. It knows whether it is hidden, the shape of the icon grid,
/// and whether it scrolls to the shown image.
pub(crate) struct Panel {
    /// View → Hide File List. It shows only the image, as in full screen but in a window.
    is_hidden: bool,
    /// The columns of the icon grid in the last frame. It is 1 when the list is rows or hidden.
    grid_columns: usize,
    /// How far Previous and Next move this frame. It is a row of the icon grid for ↑ and ↓, and
    /// otherwise 1.
    row_step: isize,
    /// Whether Previous and Next extend the selection in this frame, as they do with Shift held
    /// on one of `RANGE_KEYS`. It is set by the keys read and cleared when the frame's action
    /// has run, so a menu, the wheel or `--remote` never extends it.
    extends_selection: bool,
    /// Scroll the file list to the current image on the next frame.
    scroll_to_shown: bool,
    /// The scroll asked for before this frame, which every list drawn in it makes: the side
    /// panel and the grid in the image area both, and neither while the list is hidden.
    scroll_now: bool,
    /// View → Thumbnails in Image Area (G): whether the image area shows the files as a grid.
    area_grid: AreaGrid,
}

/// What the image area shows with View → Thumbnails in Image Area.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
enum AreaGrid {
    /// The image, as without the grid.
    #[default]
    Off,
    /// The grid of thumbnails.
    Shown,
    /// An image opened from the grid with Enter or a double-click. Esc goes back to the grid.
    Opened,
}

impl Default for Panel {
    fn default() -> Self {
        Panel {
            is_hidden: false,
            grid_columns: 1,
            row_step: 1,
            extends_selection: false,
            scroll_to_shown: true,
            scroll_now: false,
            area_grid: AreaGrid::Off,
        }
    }
}

impl Panel {
    /// View → Hide File List, or showing it again.
    pub(crate) fn toggle_hidden(&mut self) {
        self.is_hidden = !self.is_hidden;
    }

    /// The file list shows again, as for a search.
    pub(crate) fn show(&mut self) {
        self.is_hidden = false;
    }

    pub(crate) fn is_hidden(&self) -> bool {
        self.is_hidden
    }

    /// The file list scrolls to the shown image on the next frame.
    pub(crate) fn scroll_to_shown(&mut self) {
        self.scroll_to_shown = true;
    }

    /// One column until the icon grid, drawn later in the frame, says how many it has. The
    /// scroll asked for so far is made by the lists this frame draws, and then it is done.
    /// When the frame draws no list (`lists` is false in full screen or with the file list
    /// hidden), the scroll waits for the first frame that draws one. The list then shows the
    /// image shown when it comes back.
    pub(crate) fn start_frame(&mut self, lists: bool) {
        self.grid_columns = 1;
        self.extends_selection = false;
        self.scroll_now = lists && std::mem::take(&mut self.scroll_to_shown);
    }

    /// Sets how far Previous and Next move, a row of the icon grid for ↑ and ↓, and otherwise
    /// one image.
    pub(crate) fn set_row_step(&mut self, vertical: bool) {
        self.row_step = if vertical {
            self.grid_columns as isize
        } else {
            1
        };
    }

    /// Whether the lists drawn now scroll to the shown image. A scroll asked for while this
    /// frame draws is made at once, and again in the next frame for the lists drawn before it
    /// was asked.
    fn scrolls_to_shown_image(&self) -> bool {
        self.scroll_now || self.scroll_to_shown
    }

    /// Whether the lists drawn next scroll to the shown image.
    #[cfg(test)]
    pub(crate) fn scrolls_to_shown(&self) -> bool {
        self.scrolls_to_shown_image()
    }

    pub(crate) fn row_step(&self) -> isize {
        self.row_step
    }

    /// Sets whether Previous and Next extend the selection in this frame.
    pub(crate) fn set_extends_selection(&mut self, extends: bool) {
        self.extends_selection = extends;
    }

    pub(crate) fn extends_selection(&self) -> bool {
        self.extends_selection
    }

    /// View → Thumbnails in Image Area. It shows the grid, and hides it again, but from an image
    /// opened from the grid it goes back to the grid, as Esc does.
    pub(crate) fn toggle_area_grid(&mut self) {
        self.area_grid = match self.area_grid {
            AreaGrid::Shown => AreaGrid::Off,
            AreaGrid::Off | AreaGrid::Opened => AreaGrid::Shown,
        };
        self.scroll_to_shown = true;
    }

    /// Whether the image area shows the grid of thumbnails instead of the image.
    pub(crate) fn is_area_grid_shown(&self) -> bool {
        self.area_grid == AreaGrid::Shown
    }

    /// Whether the grid is on, shown or behind an image opened from it.
    pub(crate) fn is_area_grid_on(&self) -> bool {
        self.area_grid != AreaGrid::Off
    }

    /// Shows the image in place of the grid, after Enter or a double-click in it.
    pub(crate) fn open_from_grid(&mut self) {
        if self.area_grid == AreaGrid::Shown {
            self.area_grid = AreaGrid::Opened;
        }
    }

    /// Goes back to the grid from an image opened from it, as Esc does. Returns whether it did.
    pub(crate) fn back_to_grid(&mut self) -> bool {
        let opened = self.area_grid == AreaGrid::Opened;
        if opened {
            self.area_grid = AreaGrid::Shown;
            self.scroll_to_shown = true;
        }
        opened
    }
}

/// The folder tree. It holds the subfolders read so far, the folders opened in it and the one
/// shown.
pub(crate) struct Tree {
    /// The subfolders of each folder for the folder tree. It is `None` while they are read.
    children: HashMap<PathBuf, Option<Vec<PathBuf>>>,
    /// The subfolders read in the background, as (folder, its subfolders).
    subfolders_sender: mpsc::Sender<(PathBuf, Vec<PathBuf>)>,
    subfolders_read: mpsc::Receiver<(PathBuf, Vec<PathBuf>)>,
    /// The folder the tree was last opened up to. The tree opens again when the folder changes.
    opened_up_to: PathBuf,
    /// The folders expanded in the tree.
    expanded: HashSet<PathBuf>,
}

impl Default for Tree {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Tree {
            children: HashMap::new(),
            subfolders_sender: tx,
            subfolders_read: rx,
            opened_up_to: PathBuf::new(),
            expanded: HashSet::new(),
        }
    }
}

impl Tree {
    /// Every folder is read again when the tree shows it, as after a folder came back from the
    /// trash.
    pub(crate) fn read_again(&mut self) {
        self.children.clear();
    }

    /// Every folder is read again, and the tree opens up to the open folder once more.
    pub(crate) fn read_again_and_reopen(&mut self) {
        self.children.clear();
        self.opened_up_to = PathBuf::new();
    }

    /// The subfolders of `dir`, read with the folder's listing.
    pub(crate) fn add_subfolders(&mut self, dir: PathBuf, subfolders: Vec<PathBuf>) {
        self.children.insert(dir, Some(subfolders));
    }

    /// Forgets what was read of `dir`, its subfolders and its parent, so they are read again.
    pub(crate) fn forget(&mut self, dir: &Path) {
        self.children.retain(|d, _| !d.starts_with(dir));
        if let Some(parent) = dir.parent() {
            self.children.remove(parent);
        }
    }
}

/// The status bar's numbers. It holds the shown image's position, the folder's total, and the
/// size of the selection. It also asks for the sizes and dates of the list's files.
pub(crate) struct StatusBar {
    /// Where the sizes and dates of the files in the list are asked for, with the shown file's
    /// size among them. The thread that looks at the files and answers is made when the first
    /// is asked for, and let go when another folder opens. A share that stopped answering may
    /// hold that thread for ever, and the next folder's sizes then come from a new one.
    sizes_and_dates_asked: Option<mpsc::Sender<(OsString, PathBuf)>>,
    /// The answers: the file's name in the list, its path, and its size and date, or `None`
    /// when the question was dropped.
    sizes_and_dates_found: Receiving<SizeAndDate>,
    /// Image and scale in each pane of the last frame, the pane the status bar tells about (the
    /// one under the pointer, else the first) and the panes as [columns, rows]. They are empty
    /// when the last frame did not draw the image area, as with the grid in its place (G).
    pane_images: PaneImages,
    pane: usize,
    pane_layout: [usize; 2],
    /// What the image area drew in this frame, which `start_frame` makes the panes above. The
    /// status bar is drawn before the image area, so it tells about the frame before.
    panes_drawn: Option<PanesDrawn>,
    /// The position "[n/m]" of an image in another pane than the first, by image and list length.
    position_text: Option<(usize, usize, ShownText)>,
    /// The size of the images in the folder.
    folder_size: FolderSize,
    /// Bytes freed by deletions in the background.
    freed_sender: KeptAnswerSender<u64>,
    freed_bytes: mpsc::Receiver<(u64, Working)>,
    /// The size of the selected files. It is worked out in the background when the selection
    /// changes.
    selected_size: Option<u64>,
    selection_sum: Receiving<u64>,
    /// When to work out that size, once the selection has stayed the same for a moment.
    selected_size_due: Option<Instant>,
}

/// The size of the images in the folder, summed in the background after a listing. Only sums are
/// sent (no per-file table), so memory use does not grow with the folder. A sum looks at every
/// file of a tree, so when only some of its folders were read again, the sum under way goes on, and
/// one more is owed, which rests after it as a listing does after the one before
/// (`REST_AFTER_LISTING`). Before, each such read started the sum anew, and with a change every
/// second in a large tree none was ever done.
#[derive(Default)]
pub(crate) struct FolderSize {
    /// The size, or `None` until the first sum after the folder was read whole is done.
    total: Option<u64>,
    /// The partial sums from the background. It is `None` once all have arrived.
    sums: Receiving<u64>,
    so_far: u64,
    /// The bytes that deletes freed since the sum under way began. It may have counted their files
    /// or not, so another sum is then owed.
    freed_meanwhile: u64,
    /// When the sum under way began, or `None` while its listing still reads the folder.
    began: Option<Instant>,
    /// Whether the folder changed since the sum began, so that it is summed once more.
    is_sum_owed: bool,
    /// Until when the sum owed rests from the one before.
    rest_until: Option<Instant>,
}

impl FolderSize {
    /// Notes that a listing has read the folder whole, after which its thread sums it.
    pub(crate) fn listing_is_done(&mut self) {
        self.began.get_or_insert_with(threads::now);
    }

    /// Has the folder summed once more, unless it is on a share, where no size is counted.
    pub(crate) fn owe_a_sum(&mut self) {
        self.is_sum_owed |= self.total != Some(NOT_COUNTED_ON_A_SHARE);
    }

    /// Returns whether another sum is owed.
    #[cfg(test)]
    pub(crate) fn owes_a_sum(&self) -> bool {
        self.is_sum_owed
    }

    /// Returns whether a sum is under way, or done and not taken yet.
    pub(crate) fn is_summed(&self) -> bool {
        self.sums.is_some()
    }

    /// Returns whether a sum is owed that nothing in the size itself holds back. It waits for the
    /// sum under way, and for the rest after it, at whose end it asks for a frame.
    pub(crate) fn is_sum_due(&self, ctx: &egui::Context) -> bool {
        if self.sums.is_some() || !self.is_sum_owed {
            return false;
        }
        let now = threads::now();
        let rest = self.rest_until.filter(|&until| until > now);
        if let Some(until) = rest {
            ctx.request_repaint_after(until - now);
        }
        rest.is_none()
    }

    /// Takes the sum owed from `sums`, which starts now. The size known stays until it is done.
    pub(crate) fn sum_again(&mut self, sums: mpsc::Receiver<u64>) {
        *self = FolderSize {
            total: self.total,
            sums: Receiving::of(sums),
            began: Some(threads::now()),
            ..FolderSize::default()
        };
    }

    /// Takes the partial sums that came, and the size when they are all there.
    fn receive(&mut self) {
        let was_summing = self.sums.is_some();
        add_sent_sizes(&mut self.sums, &mut self.so_far);
        if !was_summing || self.sums.is_some() {
            return;
        }
        self.total = Some(match self.so_far {
            NOT_COUNTED_ON_A_SHARE => NOT_COUNTED_ON_A_SHARE,
            sum => sum.saturating_sub(self.freed_meanwhile),
        });
        let now = threads::now();
        let took = now - self.began.unwrap_or(now);
        self.rest_until = Some(now + took * REST_AFTER_LISTING);
    }
}

/// A file's name in the list, its path, and its size and date, or `None` when the question
/// about it was dropped (`SIZES_AND_DATES_WAITING`) or the look at the file failed.
pub(crate) type SizeAndDate = (OsString, PathBuf, Option<(u64, i64)>);

/// The pane the status bar tells about, the panes as [columns, rows], and each pane's image and
/// scale, as the image area drew them.
type PanesDrawn = (usize, [usize; 2], PaneImages);

/// Each pane's image, by its place in the list, and its scale, with the version of the list
/// whose places they are. A delete, a listing or a type left out after the image area was drawn
/// gives the list other places, so they are read only through `of`, which gives them only for
/// that version.
#[derive(Default)]
struct PaneImages {
    list_version: usize,
    images: Vec<(usize, Option<f32>)>,
}

impl PaneImages {
    /// The panes' images and scales when `list` is the list they were drawn from, else none.
    fn of(&self, list: &crate::model::list::List) -> &[(usize, Option<f32>)] {
        match self.list_version == list.version() {
            true => &self.images,
            false => &[],
        }
    }
}

/// Whether the selection's size is to be worked out now.
pub(crate) enum SizeDue {
    /// The size is not asked for, because nothing is selected, or it is known.
    No,
    /// The selection may change again within this time.
    Later(std::time::Duration),
    Now,
}

impl StatusBar {
    /// A status bar with nothing counted yet, whose bytes freed keep the busy pointer `busy` on
    /// until it has taken them.
    pub(crate) fn new(busy: &Arc<AtomicUsize>) -> Self {
        let (freed_tx, freed_rx) = kept_answer_channel(busy);
        StatusBar {
            sizes_and_dates_asked: None,
            sizes_and_dates_found: Receiving::none(),
            pane_images: PaneImages::default(),
            pane: 0,
            pane_layout: [1, 1],
            panes_drawn: None,
            position_text: None,
            folder_size: FolderSize {
                total: Some(0),
                ..FolderSize::default()
            },
            freed_sender: freed_tx,
            freed_bytes: freed_rx,
            selected_size: None,
            selection_sum: Receiving::none(),
            selected_size_due: None,
        }
    }

    /// Where the background tells of bytes freed by a delete.
    pub(crate) fn freed_sender(&self) -> KeptAnswerSender<u64> {
        self.freed_sender.clone()
    }

    /// Asks the background for the size and date of the file `name` of the list, at `path`.
    /// On a share each look waits for the images `awaited` first.
    pub(crate) fn ask_size_and_date(
        &mut self,
        (ctx, awaited): (&egui::Context, &ImagesAwaited),
        name: OsString,
        path: PathBuf,
    ) {
        let asked = self.sizes_and_dates_asked.get_or_insert_with(|| {
            let (asked, questions) = mpsc::channel::<(OsString, PathBuf)>();
            let (found, answers) = mpsc::channel();
            let (ctx, gate) = (ctx.clone(), ReadsFirst::for_files_anywhere(awaited));
            threads::spawn(Busy::NoPointer(Unwaited::LookUp), move || {
                answer_sizes_and_dates(&questions, &found, &ctx, gate)
            });
            self.sizes_and_dates_found = Receiving::of(answers);
            asked
        });
        let _ = asked.send((name, path));
    }

    /// Returns the next size and date found in the background, as the file's name in the list,
    /// its path, and its size and date, or `None` when the question was dropped.
    pub(crate) fn next_size_and_date(&mut self) -> Took<SizeAndDate> {
        let took = self.sizes_and_dates_found.next();
        // A thread that ended is made again at the next question.
        if matches!(took, Took::Gone) {
            self.sizes_and_dates_asked = None;
        }
        took
    }

    /// Lets go of the thread that looks at the files of the folder before, which another folder
    /// opening leaves behind, also when a share holds it.
    pub(crate) fn forget_sizes_and_dates_asked(&mut self) {
        self.sizes_and_dates_asked = None;
        self.sizes_and_dates_found = Receiving::none();
    }

    /// The folder's total, summed anew from `sums` once its listing, which starts now, has read
    /// it whole. It is not known until then.
    pub(crate) fn sum_folder(&mut self, sums: mpsc::Receiver<u64>) {
        self.folder_size = FolderSize {
            sums: Receiving::of(sums),
            ..FolderSize::default()
        };
    }

    /// The folder's size, to have it summed again.
    pub(crate) fn folder_size(&mut self) -> &mut FolderSize {
        &mut self.folder_size
    }

    /// Returns whether a sum of the folder is under way.
    #[cfg(test)]
    pub(crate) fn is_summing_the_folder(&self) -> bool {
        self.folder_size.sums.is_some()
    }

    /// The folder's total, once it is known.
    pub(crate) fn folder_total(&self) -> Option<u64> {
        self.folder_size.total
    }

    /// Takes what the background sent: the bytes freed, the selection's size and the folder's
    /// sums.
    pub(crate) fn receive_sizes(&mut self) {
        while let Ok((freed, _pointer)) = self.freed_bytes.try_recv() {
            let size = &mut self.folder_size;
            if size.sums.is_some() {
                size.freed_meanwhile = size.freed_meanwhile.saturating_add(freed);
                size.owe_a_sum();
            }
            if let Some(total) = (size.total.as_mut()).filter(|t| **t != NOT_COUNTED_ON_A_SHARE) {
                *total = total.saturating_sub(freed);
            }
        }
        match self.selection_sum.take() {
            Took::Answer(size) => self.selected_size = Some(size),
            // When the summing thread broke, the size is none, instead of "calculating…" for
            // good.
            Took::Gone => self.selected_size = Some(0),
            Took::Nothing => {}
        }
        self.folder_size.receive();
    }

    /// The position "[n/m]" of image `idx` among `total`. `make` makes it only when another image
    /// or another total asks, so the search matches are looked through once for each image.
    pub(crate) fn position_text(
        &mut self,
        idx: usize,
        total: usize,
        make: impl FnOnce() -> ShownText,
    ) -> ShownText {
        if let Some((i, t, text)) = &self.position_text
            && (*i, *t) == (idx, total)
        {
            return text.clone();
        }
        let text = make();
        self.position_text = Some((idx, total, text.clone()));
        text
    }

    /// Makes the position told for another pane again, because another search may have as many
    /// matches.
    pub(crate) fn forget_position_text(&mut self) {
        self.position_text = None;
    }

    /// Marks the selection's size as unknown, because the selection changed. It is worked out
    /// once the selection has stayed the same for a moment, which this returns. It is not
    /// worked out at once, because Shift+↓ held in a selection of 500,000 changes it every
    /// frame, and each time a path for every file would be made.
    pub(crate) fn selection_changed(&mut self, any: bool) -> std::time::Duration {
        let wait = std::time::Duration::from_millis(200);
        self.selected_size = None;
        self.selection_sum = Receiving::none();
        self.selected_size_due = any.then(|| Instant::now() + wait);
        wait
    }

    /// Whether the selection's size is due. Once it is, it is no longer asked for.
    pub(crate) fn size_due(&mut self) -> SizeDue {
        let Some(due) = self.selected_size_due else {
            return SizeDue::No;
        };
        if let Some(wait) = due.checked_duration_since(Instant::now()) {
            return SizeDue::Later(wait);
        }
        self.selected_size_due = None;
        SizeDue::Now
    }

    /// The selection's size, known already.
    pub(crate) fn set_selection_size(&mut self, size: u64) {
        self.selected_size = Some(size);
        self.selection_sum = Receiving::none();
    }

    /// The selection's size, summed in the background.
    pub(crate) fn sum_selection(&mut self, sum: Receiving<u64>) {
        self.selection_sum = sum;
    }

    /// Keeps what the image area showed: the pane the status bar tells about, the panes as
    /// [columns, rows], and each pane's image and scale, by its place in `list`.
    pub(crate) fn panes_shown(
        &mut self,
        pane: usize,
        pane_layout: [usize; 2],
        panes: Vec<(usize, Option<f32>)>,
        list: &crate::model::list::List,
    ) {
        let images = PaneImages {
            list_version: list.version(),
            images: panes,
        };
        self.panes_drawn = Some((pane, pane_layout, images));
    }

    /// Takes the panes that the image area drew in the frame before, for the status bar to tell
    /// about in this frame. A frame that did not draw the image area leaves none, so the status
    /// bar tells about the shown image and not about the panes of an earlier frame, which may
    /// have shown another image or a file of another folder.
    pub(crate) fn start_frame(&mut self) {
        let drawn = self.panes_drawn.take();
        (self.pane, self.pane_layout, self.pane_images) =
            drawn.unwrap_or((0, [1, 1], PaneImages::default()));
    }
}

impl crate::App {
    // ---- The file list, folders and thumbnails ----

    /// The thumbnail box in the file list, by the size chosen in Preferences.
    pub(crate) fn thumb(&self) -> egui::Vec2 {
        THUMB_SIZES[self.config.thumbnail_size.min(2) as usize]
    }

    /// Takes thumbnails from the freedesktop "large" cache when the box is wider than a
    /// "normal" one on the screen. At 150 % scaling even the smallest box is 144 pixels wide.
    /// It is read again when the scale or the size changes.
    pub(crate) fn sync_thumb_source(&mut self, ppp: f32) {
        let large = self.thumb().x * ppp > 128.0;
        #[cfg(test)]
        crate::support::test_support::shared_setting_set(
            LARGE_THUMBS.load(Ordering::Relaxed) != large,
        );
        if LARGE_THUMBS.swap(large, Ordering::Relaxed) != large {
            self.thumbs_changed();
        }
    }

    /// Lets go of the thumbnails, because they look otherwise now (their size, source or
    /// colours). The made ones go, and those being made are marked stale, so the results are
    /// made again.
    pub(crate) fn thumbs_changed(&mut self) {
        self.thumbs.textures.clear();
        self.thumbs.pending.clear();
    }

    /// The size of a cell of a grid, the thumbnail with its name below, or without the name
    /// when View → Show File Names Under Thumbnails is off. Every grid shows the names or none,
    /// so the setting is read here and not passed by each view as its form.
    pub(crate) fn cell(&self) -> egui::Vec2 {
        let extra = if self.config.grid_names {
            CELL_PADDING
        } else {
            CELL_PADDING_NO_NAME
        };
        self.thumb() + extra
    }

    pub(crate) fn set_thumbnail_size(&mut self, size: u8) {
        self.config.thumbnail_size = size;
        self.config.save();
        self.thumbs_changed();
        self.panel.scroll_to_shown = true;
    }

    /// Shows the file names under the thumbnails of every grid, or none.
    pub(crate) fn set_grid_names(&mut self, on: bool) {
        self.config.grid_names = on;
        self.config.save();
        // The rows change height, so the shown image is scrolled to again.
        self.panel.scroll_to_shown = true;
    }

    /// Thumbnails in the file list, or none.
    pub(crate) fn set_thumbnails(&mut self, on: bool) {
        self.config.thumbnails = on;
        self.config.save();
        if !on {
            self.thumbs.textures.clear();
            self.thumbs.pending.clear();
        }
        self.panel.scroll_to_shown = true;
    }

    /// List the images of all subfolders too, or only the folder's own, for this session: the
    /// setting is left as it is.
    pub(crate) fn set_subfolders(&mut self, ctx: &egui::Context, on: bool) {
        self.folder.include_subfolders(on);
        self.start_listing(ctx);
    }

    /// Include subfolders when Glimt starts, and in this session from now on.
    pub(crate) fn set_subfolders_at_start(&mut self, ctx: &egui::Context, on: bool) {
        self.config.include_subfolders = on;
        self.config.save();
        self.set_subfolders(ctx, on);
    }

    pub(crate) fn receive_thumbs(&mut self, ctx: &egui::Context) {
        while let Ok((path, n, result)) = self.thumbs.answers.try_recv() {
            // The name is the one the list has, with its folders in a slideshow with
            // subfolders.
            let Ok(name) = path.strip_prefix(self.folder.dir()).map(Path::as_os_str) else {
                continue;
            };
            // A thumbnail asked for before the file or the look changed is asked for again.
            let Some(identity) = self.thumbs.answered(name, n) else {
                continue;
            };
            if let Some(img) = result {
                let tex = img.map(|img| {
                    ctx.load_texture(
                        format!("thumb {}", path.to_string_lossy()),
                        img,
                        egui::TextureOptions::LINEAR,
                    )
                });
                self.thumbs
                    .textures
                    .insert(name.to_owned(), (identity, tex));
            }
        }
    }

    /// Drop thumbnails far from view once there are many, so memory stays flat in huge folders.
    /// Over the budget, drop the thumbnails of all but the rows `rows` of the list as shown (the
    /// search matches, or all files) and those near them.
    pub(crate) fn trim_thumbs(&mut self, rows: std::ops::Range<usize>) {
        // Big thumbnails take four times the memory, so a quarter as many are kept.
        let max = if LARGE_THUMBS.load(Ordering::Relaxed) {
            MAX_THUMBS / 4
        } else {
            MAX_THUMBS
        };
        if self.thumbs.textures.len() <= max {
            return;
        }
        let mut keep = thumbs_to_keep(self.list.files(), self.list.matches(), rows, max);
        keep.extend(
            self.list
                .pan_thumbs()
                .iter()
                .filter_map(|&i| self.list.files().get(i)),
        );
        self.thumbs.textures.retain(|name, _| keep.contains(name));
    }

    /// A file list row, with a thumbnail when `thumbs` is set. The list that draws it decides
    /// that, not the setting, as the side panel has names while the grid in the image area
    /// shows.
    pub(crate) fn file_row(
        &mut self,
        ui: &mut egui::Ui,
        i: usize,
        height: f32,
        marked: bool,
        thumbs: bool,
    ) -> egui::Response {
        let size = egui::vec2(ui.available_width(), height);
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
        speak_item(&response, marked, &self.name(i));
        let visuals = ui.visuals();
        if marked || response.hovered() {
            paint_highlight(ui.painter(), rect, visuals, marked);
        }
        let text_color = selected_text_colour(visuals, marked);
        let frame = egui::Rect::from_min_size(
            rect.min + egui::vec2(2.0, 2.0),
            if thumbs {
                self.thumb()
            } else {
                egui::vec2(0.0, height)
            },
        );
        if thumbs {
            self.paint_thumb(ui, i, frame);
        }
        let font = egui::TextStyle::Body.resolve(ui.style());
        let gap = if thumbs { 8.0 } else { 2.0 };
        let mut name_rect = rect.with_min_x(frame.right() + gap);
        if self.config.file_details {
            // The size and date columns are at the right, as in Geeqie, and the name is cut off
            // before them.
            name_rect.max.x -= DETAILS_WIDTH;
            // They are blank until the file is looked at in the background.
            let (bytes, mtime) = match self.file_details(i) {
                Some((bytes, mtime)) => (thousands(bytes as usize), shown_time(mtime)),
                None => (ShownText::default(), ShownText::default()),
            };
            let y = rect.center().y;
            let size_right = name_rect.max.x + DETAILS_WIDTH - DATE_WIDTH - 8.0;
            let p = ui.painter();
            p.show_text(
                egui::pos2(size_right, y),
                egui::Align2::RIGHT_CENTER,
                bytes,
                font.clone(),
                text_color,
            );
            p.show_text(
                egui::pos2(rect.max.x - DATE_WIDTH, y),
                egui::Align2::LEFT_CENTER,
                mtime,
                font.clone(),
                text_color,
            );
        }
        // Stars and marks at the right of the name, which is cut off before them.
        let marks = self.mark_text(i);
        if !marks.is_empty() {
            let gold = egui::Color32::from_rgb(255, 190, 40);
            let at = egui::pos2(name_rect.max.x - 6.0, rect.center().y);
            let r =
                ui.painter()
                    .show_text(at, egui::Align2::RIGHT_CENTER, marks, font.clone(), gold);
            name_rect.max.x = r.left() - 8.0;
        }
        // A file Check Images found broken gets a warning sign at the right.
        if self.broken_files.contains(&self.list.files()[i]) {
            let c = egui::pos2(name_rect.max.x - 12.0, rect.center().y);
            broken_mark(ui.painter(), c, font.size);
            name_rect.max.x = c.x - 14.0;
        }
        // Cut in the middle, so the end of the name and its extension stay.
        let width = name_rect.width() - 4.0;
        let p = ui.painter();
        let fits = |s: &ShownText| p.layout_shown(s, font.clone(), text_color).size().x <= width;
        let name = middle_cut(&self.name(i), fits);
        p.with_clip_rect(name_rect).show_text(
            egui::pos2(name_rect.min.x, rect.center().y),
            egui::Align2::LEFT_CENTER,
            name,
            font,
            text_color,
        );
        response
    }

    /// A cell of the thumbnail grid. It shows the thumbnail with the name below, cut off to
    /// fit, unless the names are turned off. The name is still read to a screen reader and shown
    /// when the pointer rests on the cell. The cell is marked as every view of the list marks a
    /// file (`is_marked`), so no view can mark only the shown one.
    ///
    /// A view that shows the files in an order of its own (the Pan view) gives that `order`, and
    /// the cell then takes its clicks as the list's rows take theirs, with a Shift range taken
    /// in that order, never in the list's. A right-click there changes nothing, because such a
    /// view has no menu of the selection. Returns the file that a plain click shows. Without
    /// `order`, the caller takes the clicks, as the list does for its rows.
    pub(crate) fn file_cell(
        &mut self,
        ui: &mut egui::Ui,
        i: usize,
        rect: egui::Rect,
        order: Option<&dyn Fn() -> Vec<usize>>,
    ) -> (egui::Response, Option<usize>) {
        let marked = self.is_marked(i);
        let response = ui.interact(rect, ui.scope_id().with(("cell", i)), egui::Sense::click());
        let go_to =
            order.and_then(|order| self.select_on_click(ui.ctx(), &response, i, Some(order)));
        let name = self.name(i);
        speak_item(&response, marked, &name);
        let visuals = ui.visuals();
        if marked || response.hovered() {
            paint_highlight(ui.painter(), rect, visuals, marked);
        }
        let color = selected_text_colour(visuals, marked);
        let frame = egui::Rect::from_min_size(rect.min + egui::vec2(4.0, 4.0), self.thumb());
        self.paint_thumb(ui, i, frame);
        if self.config.grid_names {
            let font = egui::TextStyle::Small.resolve(ui.style());
            let mut job = crate::ui::menus::single_line(&name, font, color);
            job.wrap = egui::text::TextWrapping::truncate_at_width(self.cell().x - 6.0);
            let galley = ui.painter().layout_job(job);
            let at = egui::pos2(
                rect.center().x - galley.size().x / 2.0,
                frame.bottom() + 4.0,
            );
            ui.painter().galley(at, galley, color);
        }
        // A file Check Images found broken gets the warning sign on the thumbnail's top left.
        if self.broken_files.contains(&self.list.files()[i]) {
            let size = egui::TextStyle::Body.resolve(ui.style()).size;
            broken_mark(
                ui.painter(),
                frame.left_top() + egui::vec2(10.0, 10.0),
                size,
            );
        }
        let marks = self.mark_text(i);
        if !marks.is_empty() {
            let p = ui.painter();
            let gold = egui::Color32::from_rgb(255, 190, 40);
            let small = egui::TextStyle::Small.resolve(ui.style());
            let galley = p.layout_shown(&marks, small, gold);
            let at = egui::Rect::from_min_size(
                frame.right_top() + egui::vec2(-galley.size().x - 4.0, 3.0),
                galley.size(),
            );
            p.rect_filled(at.expand(2.0), 3.0, egui::Color32::from_black_alpha(170));
            p.galley(at.min, galley, gold);
        }
        let response = response.tip_at_pointer(match self.folder.collection() {
            Some(_) => escaped_name(self.path(i)),
            None => self.name(i),
        });
        (response, go_to)
    }

    /// Thumbnail `i` fitted into `frame`, or a request for it.
    pub(crate) fn paint_thumb(&mut self, ui: &egui::Ui, i: usize, frame: egui::Rect) {
        let name = &self.list.files()[i];
        let identity = self.list.identity(i);
        match self.thumbs.made_of(name, identity) {
            Some(Some(tex)) => {
                // Fit the box, but never enlarge a small image. One the cache cut down to its
                // size (256 pixels) does fill a box larger on a scaled screen.
                let px = tex.resolution_vec2() / ui.ctx().pixels_per_point();
                let cut = tex.resolution().into_iter().max() >= Some(256);
                // The thumbnail fits the frame given, because a narrow calendar day has less
                // room than a list row.
                let fit = (frame.width() / px.x).min(frame.height() / px.y);
                let scale = if cut { fit } else { fit.min(1.0) };
                let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                let at = egui::Rect::from_center_size(frame.center(), px * scale);
                let radius = ui.visuals().widgets.noninteractive.corner_radius;
                let rounded = egui::epaint::RectShape::filled(at, radius, egui::Color32::WHITE)
                    .with_texture(tex.id(), uv);
                ui.painter().add(rounded);
                // Videos get a small play badge in the corner.
                if is_video(Path::new(name)) {
                    let c = at.left_bottom() + egui::vec2(13.0, -13.0);
                    let p = ui.painter();
                    p.circle_filled(c, 10.0, egui::Color32::from_black_alpha(170));
                    let triangle = vec![
                        c + egui::vec2(-3.0, -5.5),
                        c + egui::vec2(6.0, 0.0),
                        c + egui::vec2(-3.0, 5.5),
                    ];
                    p.add(egui::Shape::convex_polygon(
                        triangle,
                        egui::Color32::WHITE,
                        egui::Stroke::NONE,
                    ));
                }
            }
            Some(None) => {}
            // An entry that no listing has checked (a saved list's row, a collection's entry)
            // gets its thumbnail once a listing has seen its file.
            None if self.list.has_unchecked_entries() => {}
            None => {
                let path = self.path(i);
                self.thumbs.ask(name, path, self.folder.dir(), identity);
            }
        }
    }

    /// The film strip along the bottom of `area` in full screen, shown while the pointer is
    /// near the bottom. It has thumbnails of the images before and after the shown one, which
    /// is outlined. Returns the image clicked.
    pub(crate) fn filmstrip(&mut self, ui: &egui::Ui, area: egui::Rect) -> Option<usize> {
        let cell = self.thumb() + egui::vec2(8.0, 8.0);
        let height = cell.y + 16.0;
        let strip =
            egui::Rect::from_min_max(egui::pos2(area.left(), area.bottom() - height), area.max);
        if !ui.rect_contains_pointer(strip) {
            return None;
        }
        let k = ((area.width() / cell.x) as isize - 1).max(0) / 2;
        let mut shown: Vec<usize> = (-k..=k).filter_map(|d| self.step(d, false)).collect();
        shown.dedup();
        // Thumbnails for these, as for the rows of the file list.
        if !shown.is_empty() {
            let mut view: Vec<PathBuf> = shown.iter().map(|&i| self.path(i)).collect();
            view.sort_unstable();
            lock_even_if_poisoned(&self.thumbs.on_screen)[0] = view;
            let row = match self.list.matches() {
                Some(m) => self.shown_row(m).unwrap_or(0),
                None => self.list.shown(),
            };
            let k = k as usize;
            self.trim_thumbs(row.saturating_sub(k)..row + k + 1);
        }
        ui.painter()
            .rect_filled(strip, 0.0, egui::Color32::from_black_alpha(190));
        // The shown image in the middle, where it is when there are images on both sides.
        let at = shown
            .iter()
            .position(|&i| i == self.list.shown())
            .unwrap_or(0) as f32;
        let x0 = strip.center().x - (at + 0.5) * cell.x;
        let mut clicked = None;
        for (n, &i) in shown.iter().enumerate() {
            let min = egui::pos2(x0 + n as f32 * cell.x, strip.top() + 8.0);
            let frame = egui::Rect::from_min_size(min, cell).shrink(4.0);
            self.paint_thumb(ui, i, frame);
            if i == self.list.shown() {
                let stroke = egui::Stroke::new(2.0, ui.visuals().selection.bg_fill);
                ui.painter()
                    .rect_stroke(frame.expand(2.0), 3.0, stroke, egui::StrokeKind::Outside);
            }
            let id = ui.scope_id().with(("strip", i));
            let response = ui.interact(frame, id, egui::Sense::click());
            speak_item(&response, i == self.list.shown(), &self.name(i));
            if response.clicked() {
                clicked = Some(i);
            }
        }
        clicked
    }

    /// Returns the size and modification time of file `i`, once they are known. Returns `None`
    /// while they are looked at in the background, which the first call asks for.
    pub(crate) fn file_details(&mut self, i: usize) -> Option<(u64, i64)> {
        let name = &self.list.files()[i];
        if let Some(&d) = self.list.sizes_and_dates().get(name) {
            return d;
        }
        let name = name.clone();
        // The cache is bounded, because scrolling through a folder of 500,000 would keep some
        // 50 MB. Only the rows on screen are read again.
        if self.list.sizes_and_dates().len() >= 20_000 {
            self.list.forget_sizes_and_dates();
        }
        let (ctx, awaited) = (self.ctx.clone(), self.decoding.images_awaited().clone());
        (self.status_bar).ask_size_and_date((&ctx, &awaited), name.clone(), self.path(i));
        self.list.note_size_and_date_asked(name);
        None
    }

    /// Takes the sizes and dates found in the background, for the rows and the status bar.
    pub(crate) fn receive_sizes_and_dates(&mut self) {
        while let Took::Answer((name, path, d)) = self.status_bar.next_size_and_date() {
            // An answer about a file of the folder before, or about one forgotten since because
            // it changed, is dropped.
            if !self.list.sizes_and_dates().contains_key(&name)
                || self.folder.dir().join(&name) != path
            {
                continue;
            }
            match d {
                Some(d) => self.list.remember_size_and_date(name, d),
                // The row had left the screen, so its question was dropped, or the look failed. It
                // is asked again when it is drawn again.
                None if self.list.sizes_and_dates().get(&name) == Some(&None) => {
                    self.list.forget_size_and_date_of(&name)
                }
                None => {}
            }
        }
    }

    /// Folders as a tree from /, opened up to the current folder. Subfolders are read in the
    /// background when a folder is opened in the tree.
    pub(crate) fn folder_tree(&mut self, ui: &mut egui::Ui, open_dir: &mut Option<PathBuf>) {
        while let Ok((dir, subdirs)) = self.tree.subfolders_read.try_recv() {
            self.tree.children.insert(dir, Some(subdirs));
        }
        // Opened up to the folder shown when that changes.
        let follow = self.tree.opened_up_to != self.folder.dir();
        if follow {
            self.tree
                .expanded
                .extend(self.folder.dir().ancestors().map(Path::to_path_buf));
        }
        // The open folders are rows, so only those on screen are drawn, also when a folder of
        // 100,000 folders is opened. An empty path is a folder still being read.
        // shortcut: the rows are made again in each frame, with a lookup for each; keep them
        // until the tree changes if trees of millions of folders are opened.
        let tree = std::mem::take(&mut self.tree.children);
        let mut rows: Vec<(usize, &Path)> = Vec::new();
        let mut unread = Vec::new();
        let mut stack = vec![(0, Path::new("/"))];
        while let Some((depth, path)) = stack.pop() {
            rows.push((depth, path));
            if !self.tree.expanded.contains(path) {
                continue;
            }
            match tree.get(path) {
                Some(Some(subdirs)) => {
                    stack.extend(subdirs.iter().rev().map(|d| (depth + 1, d.as_path())))
                }
                Some(None) => rows.push((depth + 1, Path::new(""))),
                None => unread.push(path.to_path_buf()),
            }
        }
        let row_h = ui.spacing().interact_size.y;
        let mut area = egui::ScrollArea::both().id_salt("tree").auto_shrink(false);
        // Shown once the folders above it are read.
        if follow && let Some(i) = rows.iter().position(|r| r.1 == self.folder.dir()) {
            // A row and the space below it, as show_rows lays them out.
            let (step, view) = (row_h + ui.spacing().item_spacing.y, ui.available_height());
            let height = rows.len() as f32 * step - ui.spacing().item_spacing.y;
            area = scrolled_within(ui, area, i as f32 * step - view / 2.0, height);
            self.tree.opened_up_to = self.folder.dir().to_path_buf();
        }
        let mut toggled = None;
        let scrolled = area.show_rows(ui, row_h, rows.len(), |ui, range| {
            for &(depth, path) in &rows[range] {
                ui.horizontal(|ui| {
                    ui.add_space(depth as f32 * ui.spacing().indent);
                    if path.as_os_str().is_empty() {
                        return drop(ui.show_label(ShownText::untranslated("…")));
                    }
                    let open = self.tree.expanded.contains(path);
                    let name = path
                        .file_name()
                        .map_or_else(|| ShownText::untranslated("/"), escaped_name);
                    if crate::ui::menus::caret(ui, open, &name).clicked() {
                        toggled = Some(path.to_path_buf());
                    }
                    let label = selectable(ui, path == self.folder.dir(), &name);
                    if label.clicked() {
                        *open_dir = Some(path.to_path_buf());
                    }
                    if path.parent().is_some() {
                        self.folder_menu(&label, path);
                    }
                });
            }
        });
        fade_scrolled_edges(ui, &scrolled);
        drop(rows);
        self.tree.children = tree;
        if let Some(path) = toggled
            && !self.tree.expanded.remove(&path)
        {
            self.tree.expanded.insert(path);
        }
        let folders = Types {
            hidden: self.config.show_hidden,
            ..Types::NONE
        };
        for dir in unread {
            self.tree.children.insert(dir.clone(), None);
            let (tx, ctx) = (self.tree.subfolders_sender.clone(), ui.ctx().clone());
            let mut gate = ReadsFirst::for_files_anywhere(self.decoding.images_awaited());
            threads::spawn(Busy::NoPointer(Unwaited::LookUp), move || {
                // Always wanted: the tree marks the folder as asked about and asks no more, so
                // it shows the folder's subfolders only from this answer.
                let _turn = gate.before_work_nobody_waits_for(&dir, || true);
                // Not told: the tree shows no subfolders of a folder it could not read, and
                // opening that folder tells why.
                let subdirs = list_folder(&dir, folders).map(|l| l.0).unwrap_or_default();
                let _ = tx.send((dir, subdirs));
                ctx.request_repaint();
            });
        }
    }

    /// The menu of a right-click on a folder in the list or the tree. It renames the folder, or
    /// moves it to the trash.
    pub(crate) fn folder_menu(&mut self, response: &egui::Response, dir: &Path) {
        response.context_menu(|ui| {
            // Its images in the list together with those shown now.
            let shown =
                self.folder.folders().contains(&dir.to_path_buf()) || dir == self.folder.dir();
            if !shown
                && self.folder.collection().is_none()
                && crate::ui::menus::button(ui, tr("Show Together with These Images")).clicked()
            {
                let mut all = match self.folder.folders().is_empty() {
                    true => vec![self.folder.dir().to_path_buf()],
                    false => self.folder.folders().to_vec(),
                };
                all.push(dir.to_path_buf());
                self.folder.show_together(all);
            }
            if crate::ui::menus::button(ui, tr("Rename Folder…")).clicked() {
                self.dialogs.ask_rename_folder(dir);
            }
            if crate::ui::menus::button(ui, tr("Move Folder to Trash…")).clicked() {
                self.dialogs.ask_trash_folder(dir);
            }
        });
    }

    /// The sort manager (Shift+S), as in Geeqie. A click on a folder copies or moves the
    /// selected files, or the shown one, there.
    pub(crate) fn sort_manager(&mut self, ui: &mut egui::Ui) {
        let mut remove = None;
        egui::Panel::right("sort manager")
            .resizable(true)
            .default_size(200.0)
            .show(ui, |ui| {
                ui.show_strong(tr("Sort Manager"));
                ui.horizontal(|ui| {
                    let c = &mut self.config;
                    let changed = radio_choice(ui, &mut c.sort_move, false, tr("Copy")).changed()
                        | radio_choice(ui, &mut c.sort_move, true, tr("Move")).changed();
                    if changed {
                        c.save();
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for (k, dir) in self.folder.sort_folders().to_vec().into_iter().enumerate() {
                        ui.horizontal(|ui| {
                            if crate::ui::menus::small_button(
                                ui,
                                ShownText::untranslated(theme::icon::CLOSE),
                            )
                            .tip(tr("Remove"))
                            .clicked()
                            {
                                remove = Some(k);
                            }
                            let name = dir.file_name().unwrap_or(dir.as_os_str());
                            let here = dir == self.folder.dir();
                            let on = !here && !self.list.files().is_empty();
                            let button =
                                crate::ui::menus::button_enabled(ui, on, escaped_name(name));
                            if button.tip(escaped_name(&dir)).clicked()
                                && let Some(targets) = self.targets()
                            {
                                let files = targets.iter().map(|&i| self.listed_file(i));
                                let picked =
                                    crate::files::file_io::PickedFiles::listed(files.collect());
                                use crate::files::file_io::Transfer;
                                let transfer = match self.config.sort_move {
                                    true => Transfer::Move,
                                    false => Transfer::Copy,
                                };
                                self.transfer(picked, dir, transfer);
                            }
                        });
                    }
                    ui.horizontal(|ui| {
                        if crate::ui::menus::button(ui, tr("Add This Folder")).clicked() {
                            self.add_sort_folder(self.folder.dir().to_path_buf());
                        }
                        if crate::ui::menus::button(ui, tr("Add…")).clicked() {
                            self.pick(ui.ctx(), Pick::SortFolder);
                        }
                    });
                });
            });
        if let Some(k) = remove {
            let dir = self.folder.sort_folders()[k].clone();
            self.change_sort_folders(None, Some(&dir));
        }
    }

    pub(crate) fn add_sort_folder(&mut self, dir: PathBuf) {
        if !self.folder.sort_folders().contains(&dir) {
            self.change_sort_folders(Some(&dir), None);
        }
    }

    /// Adds a folder to the sort manager or takes one out. The change goes to the file as it is
    /// now, so another window's folders stay, and it is written whole or not at all.
    pub(crate) fn change_sort_folders(&mut self, add: Option<&Path>, remove: Option<&Path>) {
        if config::locked() {
            return self
                .notice
                .give_error(tr("The settings are locked (--lock-settings)"));
        }
        let Some(path) = sort_folders_path() else {
            return self.notice.give_error(tr(
                "Could not save the sort manager's folders: no home folder",
            ));
        };
        let shown = self.folder.sort_folders().to_vec();
        let (tx, written) = mpsc::channel();
        let dirs = config::sort_folders_changed(shown, add, remove);
        self.folder.set_sort_folders(dirs, written);
        // The change is made on the file as it is now, so another window's folders stay, and
        // the folders as written come back. A file that cannot be read is not written over. It
        // is written in the writer's thread, as a home on a share that stopped answering would
        // hold the window.
        let (add, remove) = (add.map(Path::to_path_buf), remove.map(Path::to_path_buf));
        let ctx = self.ctx.clone();
        crate::files::file_io::write_later(move || {
            let change = |old: &[u8]| {
                let changed = (add.as_deref(), remove.as_deref());
                let dirs =
                    config::sort_folders_changed(sort_folders_from(old), changed.0, changed.1);
                (config::sort_folders_text(&dirs), dirs)
            };
            match crate::files::file_io::edit_shared(&path, change) {
                Ok(dirs) => {
                    let _ = tx.send(dirs);
                    ctx.request_repaint();
                }
                Err(e) => {
                    let told = tf!("Could not save the sort manager's folders: {e}", e);
                    crate::files::file_io::save_failed(told);
                }
            }
        });
    }

    /// The file types the list shows, from the Types menu.
    /// The type of a file opened directly is listed too, in its folder.
    pub(crate) fn shown_types(&self) -> Types {
        let o = self.folder.opened_type();
        Types {
            images: self.config.list_images || o.images,
            raw: self.config.list_raw || o.raw,
            videos: self.config.list_videos || o.videos,
            hidden: self.config.show_hidden || o.hidden,
        }
    }

    /// The Types menu in the status bar, beside the sort menu: the file types to list, as the
    /// file classes of Geeqie's file filter. Returns whether a type was ticked or unticked, which
    /// the caller acts on once the bar is drawn, as leaving the type out changes the list.
    #[must_use]
    fn types_menu(&mut self, ui: &mut egui::Ui) -> bool {
        let c = &mut self.config;
        let mut all = vec![
            (tr("Images"), &mut c.list_images),
            (ShownText::untranslated("RAW"), &mut c.list_raw),
        ];
        if cfg!(feature = "video") {
            all.push((tr("Videos"), &mut c.list_videos));
        }
        let on: Vec<&ShownText> = all.iter().filter(|t| *t.1).map(|t| &t.0).collect();
        let title = match on.len() {
            n if n == all.len() => tr("All types"),
            0 => tr("No types"),
            _ => ShownText::join(on, &ShownText::untranslated(", ")),
        };
        let mut changed = false;
        submenu(ui, with_caret(&title, theme::icon::CARET_DOWN), |ui| {
            for (label, on) in all {
                changed |= checkbox(ui, on, label).changed();
            }
        });
        changed
    }

    /// Saves the types the Types menu shows, and leaves out at once the files of a type no
    /// longer shown.
    fn types_changed(&mut self, ctx: &egui::Context) {
        self.config.save();
        self.leave_out_names_not_shown(ctx);
        self.start_listing(ctx);
    }

    /// Geeqie's sort menu in the status bar.
    pub(crate) fn sort_menu(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let mut changed = false;
        let title = with_caret(&tr(self.config.sort.row().2), theme::icon::CARET_DOWN);
        scroll_menu(ui, title, |ui| {
            for (sort, _, label) in SORTS {
                if selectable(ui, self.config.sort == sort, tr(label)).clicked() {
                    self.config.sort = sort;
                    changed = true;
                }
            }
            ui.separator();
            changed |= checkbox(ui, &mut self.config.sort_ascending, tr("Ascending")).changed();
            changed |= checkbox(ui, &mut self.config.sort_case_sensitive, tr("Case")).changed();
        });
        if changed {
            self.config.save();
            self.sort_changed(ctx);
        }
    }

    /// The folder path above the folder list, as one button for each folder. A click on a folder
    /// opens it. A click on the empty part of the bar, or the keyboard's focus there, turns the
    /// bar into Geeqie's text field, where Enter opens what was typed. Several folders open at
    /// once have no one path, so they are shown in the text field.
    pub(crate) fn path_field(&mut self, ui: &mut egui::Ui) {
        let field = egui::Id::unique("path field");
        let is_typed_in = ui.memory(|m| m.has_focus(field));
        // The field is filled here, as the buttons take its place while it has no focus, so it
        // opens with the folder that is open now.
        if !is_typed_in {
            self.folder.show_path();
        }
        let shown = match self.folder.folders().is_empty() {
            true => Some(self.folder.collection().unwrap_or(self.folder.dir())),
            false => None,
        };
        let chosen = match shown {
            Some(path) if !is_typed_in => path_buttons(ui, path, field),
            _ => {
                self.path_text_field(ui, field);
                None
            }
        };
        if let Some(folder) = chosen {
            let gone =
                |p: &Path| Failure::from(tf!("No such folder: {folder}", folder = escaped_name(p)));
            self.visit_if_there(ui.ctx(), folder, gone);
        }
    }

    /// The folder path as a text field, with the id `field`, as in Geeqie. Enter opens what was
    /// typed: a folder, a path that starts with `~`, or a network location such as smb://.
    fn path_text_field(&mut self, ui: &mut egui::Ui, field: egui::Id) {
        let edit = egui::TextEdit::singleline(self.folder.path_text_mut())
            .id(field)
            .desired_width(f32::INFINITY);
        let response = ui.add(edit);
        if entered(&response) {
            let text = self.folder.path_text().trim().to_owned();
            let text = text.as_str();
            let path = match (text.strip_prefix('~'), std::env::var_os("HOME")) {
                (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => {
                    PathBuf::from(home).join(rest.trim_start_matches('/'))
                }
                _ => PathBuf::from(text),
            };
            if let Some(uri) = crate::files::external::network_location(text) {
                self.mount(ui.ctx(), uri.to_owned());
            } else {
                let gone = |p: &Path| {
                    Failure::from(tf!("No such folder: {folder}", folder = escaped_name(p)))
                };
                self.visit_if_there(ui.ctx(), path, gone);
            }
        }
    }

    /// The left side, as in Geeqie, with the path, the folders at the top, the search, and the
    /// files below. It slides in and out as `is_shown` changes, and is not drawn once it is
    /// out. Returns what a click there asked for.
    pub(crate) fn side_panel(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, is_shown: bool) {
        let (mut open_dir, mut go_to, mut chosen, mut opened) = (None, None, None, None);
        // The grid in the image area has the thumbnails, so the list has names.
        let form = if self.panel.is_area_grid_on() {
            [false, false]
        } else {
            [self.config.icon_grid, self.config.thumbnails]
        };
        // Room for a name next to the size and date columns, and the thumbnail before it.
        let thumb = if form[1] { self.thumb().x + 10.0 } else { 0.0 };
        let min = if self.config.file_details {
            DETAILS_WIDTH + 140.0 + thumb
        } else {
            80.0 + thumb
        };
        egui::Panel::left("left")
            .resizable(true)
            .default_size(240.0)
            .min_size(min)
            .drag_to_open(false)
            // The panel's own flips (a double-click on its edge, a drag past its smallest size)
            // go to a copy, as hiding the file list also hides the menu bar.
            .show_collapsible(ui, &mut { is_shown }, |ui| {
                if self.config.path_bar {
                    self.path_field(ui);
                }
                egui::Panel::top("folders")
                    .resizable(true)
                    .default_size(200.0)
                    .show(ui, |ui| {
                        if self.config.folder_tree {
                            self.folder_tree(ui, &mut open_dir);
                        } else {
                            self.folder_list(ui, &mut open_dir);
                        }
                    });
                if self.config.search_bar {
                    self.search_field(ui);
                }
                opened = self.file_list(ctx, ui, &mut go_to, &mut chosen, form);
                self.activity_line(ctx, ui);
            });
        // A double-click opens the file clicked, also with Ctrl or Shift, whose clicks change
        // the selection and go to no file. A plain click before it has already gone there.
        if let Some(d) = open_dir {
            self.visit(ctx, d);
        } else if let Some(i) = opened.or(go_to) {
            self.show_file(ctx, i);
        }
        if let Some(action) = chosen {
            self.run(ctx, action);
        }
    }

    /// Draws a thin pulsing line in the accent colour along the bottom of the side panel, right
    /// above the status bar, while a folder or tree is read. It is drawn here once, not in
    /// `file_list`, which the grid in the image area draws too. A screen reader hears nothing of
    /// it, as the status bar's counts already tell.
    fn activity_line(&self, ctx: &egui::Context, ui: &egui::Ui) {
        let Some(alpha) = self.activity_line_strength(ctx.input(|i| i.time)) else {
            return;
        };
        // A pulse needs smooth frames, and only while it is drawn.
        ctx.request_repaint_after(std::time::Duration::from_millis(33));
        // The panel's whole width and its very bottom, past the margins of its frame, as egui
        // clips the panel's contents to its outer edges.
        let panel = ui.clip_rect();
        let line = egui::Rect::from_min_max(
            egui::pos2(panel.left(), panel.bottom() - 2.0),
            panel.right_bottom(),
        );
        let colour = ui.visuals().selection.bg_fill.gamma_multiply(alpha);
        ui.painter().rect_filled(line, 0.0, colour);
    }

    /// Returns how strongly the activity line is drawn at `time` seconds. Returns `None` when it
    /// is not drawn: no folder is read, the setting turned it off, or the desktop asks for less
    /// motion.
    fn activity_line_strength(&self, time: f64) -> Option<f32> {
        if !self.config.activity_line || !self.folder.is_listing() {
            return None;
        }
        activity_line_alpha(time, self.desktop_settings.look().motion)
    }

    /// View → Thumbnails in Image Area: the files as a grid of thumbnails where the image is.
    /// The arrow keys move in it as in the icon grid, and Enter or a double-click shows the
    /// image there.
    pub(crate) fn area_grid(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let (mut go_to, mut chosen) = (None, None);
        let opened = egui::CentralPanel::default()
            .show(ui, |ui| {
                // The grid takes the image's place for a screen reader too. The image shown is
                // read out as the arrows move in the grid, as it is over the image.
                #[cfg(feature = "accessibility")]
                {
                    let id = ui.scope_id().with("grid");
                    let response = ui.interact(ui.max_rect(), id, egui::Sense::click());
                    self.speak_image(ui, &response);
                }
                let opened = self.file_list(ctx, ui, &mut go_to, &mut chosen, [true, true]);
                // A failed copy or delete says so here too, as over the image.
                self.paint_notice(ui, ui.max_rect());
                self.paint_window_id(ui, ui.max_rect());
                opened
            })
            .inner;
        // A double-click opens the file clicked, also with Ctrl or Shift, whose clicks change
        // the selection and go to no file.
        if let Some(i) = opened.or(go_to) {
            self.show_file(ctx, i);
        }
        if opened.is_some() {
            self.panel.open_from_grid();
        }
        if let Some(action) = chosen {
            self.run(ctx, action);
        }
    }

    /// The folder list, with ⬆ .. for the parent folder and then the subfolders.
    pub(crate) fn folder_list(&mut self, ui: &mut egui::Ui, open_dir: &mut Option<PathBuf>) {
        // Row 0 is ⬆ .. (when there is a parent folder), the rest are subfolders.
        let up = self.folder.dir().parent().map(Path::to_path_buf);
        let rows = up.is_some() as usize + self.folder.subdirs().len();
        let row_h = ui.spacing().interact_size.y;
        let scrolled = egui::ScrollArea::vertical()
            .id_salt("folders")
            .auto_shrink(false)
            .show_rows(ui, row_h, rows, |ui, range| {
                for row in range {
                    let is_up = row == 0 && up.is_some();
                    let (label, target) = match (row, &up) {
                        (0, Some(parent)) => (
                            ShownText::concat([
                                &ShownText::untranslated(theme::icon::UP),
                                &ShownText::untranslated("  .."),
                            ]),
                            parent,
                        ),
                        _ => {
                            let d = &self.folder.subdirs()[row - up.is_some() as usize];
                            let icon = ShownText::untranslated(theme::icon::FOLDER);
                            let gap = ShownText::untranslated("  ");
                            (ShownText::concat([&icon, &gap, &escaped_file_name(d)]), d)
                        }
                    };
                    let target = target.clone();
                    let response = selectable(ui, false, &label);
                    if response.clicked() {
                        *open_dir = Some(target.clone());
                    }
                    if !is_up {
                        self.folder_menu(&response, &target);
                    }
                }
            });
        fade_scrolled_edges(ui, &scrolled);
    }

    /// The file list (names, details, thumbnails or icons), drawn only where it is visible.
    /// Returns the file double-clicked, if any.
    #[must_use]
    pub(crate) fn file_list(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        go_to: &mut Option<usize>,
        chosen: &mut Option<Action>,
        [icons, thumbs]: [bool; 2],
    ) -> Option<usize> {
        // The rows shown are the search matches, or all files.
        let count = self
            .list
            .matches()
            .map_or(self.list.files().len(), <[usize]>::len);
        let row_of = |i: usize, m: Option<&[usize]>| match m {
            Some(m) => m.iter().position(|&x| x == i),
            None => Some(i),
        };
        // Only visible rows are drawn, so the list is as fast with 10 files as with 300,000.
        let thumbs = thumbs || icons;
        let mut opened = None;
        let row_h = self.row_height(ui, icons, thumbs);
        let pitch = row_h + ui.spacing().item_spacing.y;
        // As icons, a row holds as many cells as fit the width.
        let gap = ui.spacing().item_spacing.x;
        let cols = if icons {
            (((ui.available_width() + gap) / (self.cell().x + gap)) as usize).max(1)
        } else {
            1
        };
        self.panel.grid_columns = cols;
        let mut area = egui::ScrollArea::vertical()
            .id_salt("files")
            .auto_shrink(false);
        if self.panel.scrolls_to_shown_image()
            && let Some(row) = row_of(self.list.shown(), self.list.matches()).map(|r| r / cols)
        {
            // Scroll only when the current image is out of view, and centre it.
            let (top, view) = (row as f32 * pitch, ui.available_height());
            let off = egui::scroll_area::State::load(ctx, ui.make_persistent_id("files"))
                .map_or(0.0, |s| s.clamped_offset().y);
            if top < off || top + pitch > off + view {
                let height = count.div_ceil(cols) as f32 * pitch - ui.spacing().item_spacing.y;
                area = scrolled_within(ui, area, top - view / 2.0, height);
            }
        }
        let scrolled = area.show_rows(ui, row_h, count.div_ceil(cols), |ui, rows| {
            let first_row = rows.start;
            let rows = rows.start * cols..(rows.end * cols).min(count);
            let shown: Vec<usize> = match self.list.matches() {
                Some(m) => m[rows.clone()].to_vec(),
                None => rows.clone().collect(),
            };

            if thumbs && !shown.is_empty() {
                self.keep_thumbs_near(rows.clone(), count);
            }
            let mut line = egui::Rect::NOTHING;
            let pointer = ctx.input(|i| i.pointer.interact_pos());
            // While the grid in the image area shows, the side panel and the grid both take a
            // drag in a collection. Each scrolls at its edge only while the pointer is not over
            // the other.
            let clip = ui.clip_rect();
            let mine = match pointer {
                Some(p) if self.panel.is_area_grid_shown() && icons => p.x >= clip.left(),
                Some(p) if self.panel.is_area_grid_shown() => p.x <= clip.right(),
                _ => true,
            };
            if mine {
                self.drag_scroll(ctx, ui, row_h, pointer);
            }
            let mut cells = Vec::new();
            for (k, i) in shown.into_iter().enumerate() {
                let marked = self.is_marked(i);
                let row = if icons {
                    if k % cols == 0 {
                        let size = egui::vec2(ui.available_width(), self.cell().y);
                        line = ui.allocate_exact_size(size, egui::Sense::hover()).0;
                    }
                    let x = (k % cols) as f32 * (self.cell().x + gap);
                    let cell =
                        egui::Rect::from_min_size(line.min + egui::vec2(x, 0.0), self.cell());
                    cells.push((i, cell));
                    self.file_cell(ui, i, cell, None).0
                } else if thumbs || self.config.file_details {
                    self.file_row(ui, i, row_h, marked, thumbs)
                } else {
                    let name = self.name(i);
                    let marks = self.mark_text(i);
                    if marks.is_empty() {
                        selectable(ui, marked, &name)
                    } else {
                        selectable(
                            ui,
                            marked,
                            ShownText::join([&name, &marks], &ShownText::untranslated("   ")),
                        )
                    }
                };
                // The release tests click a row by its file's name.
                let row = crate::support::test_hooks::noted(&row, &self.name(i));
                if let Some(i) = self.row_clicked(ctx, &row, i) {
                    *go_to = Some(i);
                }
                opened = row.double_clicked().then_some(i).or(opened);
                row.context_menu(|ui| self.file_menu(ui, chosen));
                if self.folder.collection().is_some() {
                    self.drag_row(ui, &row, i, icons, pointer);
                }
            }
            if icons {
                self.drag_rubber_band(ui, &cells, row_h, first_row);
            }
            // The list drawn last drops, once the row under the pointer has set the target.
            if icons || !self.panel.is_area_grid_shown() {
                self.drop_dragged(ctx);
            }
        });
        fade_scrolled_edges(ui, &scrolled);
        opened
    }

    /// Returns the height of a row of the file list: a row of icons, of thumbnails or of names.
    fn row_height(&self, ui: &egui::Ui, icons: bool, thumbs: bool) -> f32 {
        if icons {
            self.cell().y
        } else if thumbs {
            self.thumb().y + 4.0
        } else {
            ui.spacing().interact_size.y
        }
    }

    /// Keeps the thumbnails of the list's `rows` shown, and some around them, being made while
    /// they are near, and lets the others go.
    fn keep_thumbs_near(&mut self, rows: std::ops::Range<usize>, count: usize) {
        // The rows shown and some around them, as files, are kept being made while they are
        // near.
        let near = rows.start.saturating_sub(THUMB_MARGIN)..(rows.end + THUMB_MARGIN).min(count);
        let mut view: Vec<PathBuf> = match self.list.matches() {
            Some(m) => m[near].iter().map(|&i| self.path(i)).collect(),
            None => near.map(|i| self.path(i)).collect(),
        };
        view.sort_unstable();
        lock_even_if_poisoned(&self.thumbs.on_screen)[0] = view;
        self.thumbs.list_rows = rows.clone();
        self.trim_thumbs(rows);
    }

    /// Scrolls the list on while rows are dragged in a collection near its top or bottom edge.
    fn drag_scroll(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        row_h: f32,
        pointer: Option<egui::Pos2>,
    ) {
        if self.list.drag_target_mut().is_some() {
            let clip = ui.clip_rect();
            match pointer {
                Some(p) if p.y < clip.top() + row_h / 2.0 => {
                    ui.scroll_with_delta(egui::vec2(0.0, 10.0))
                }
                Some(p) if p.y > clip.bottom() - row_h / 2.0 => {
                    ui.scroll_with_delta(egui::vec2(0.0, -10.0))
                }
                _ => {}
            }
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            ctx.request_repaint();
        }
    }

    /// Drops the dragged images before the row the line was at. A drag let go elsewhere ends.
    fn drop_dragged(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.pointer.any_released())
            && let Some((picked, Some(to))) = self.list.take_drag()
        {
            let order = collections::dropped(self.list.files().len(), &picked, to);
            self.move_in_collection(ctx, picked, order);
        } else if !ctx.input(|i| i.pointer.any_down()) {
            self.list.take_drag();
        }
    }

    /// Selects in the icon grid by dragging a rectangle, as in a file manager. Every image it
    /// touches is selected, and added to the selection with Ctrl or Shift. It starts anywhere,
    /// but in a collection, where dragging an image moves it, it starts from the space between
    /// the images. It counts once the pointer has moved a little, so a click stays a click.
    /// `cells` are the cells shown.
    pub(crate) fn drag_rubber_band(
        &mut self,
        ui: &egui::Ui,
        cells: &[(usize, egui::Rect)],
        row_h: f32,
        first_row: usize,
    ) {
        let ctx = ui.ctx().clone();
        // The rectangle is kept from the grid's top, above the rows drawn, so it moves with the
        // images as they scroll.
        let pitch = row_h + ui.spacing().item_spacing.y;
        let origin = ui.max_rect().min - egui::vec2(0.0, first_row as f32 * pitch);
        let (cell, gap) = (self.cell(), ui.spacing().item_spacing.x);
        let cols = self.panel.grid_columns.max(1);
        let count = self
            .list
            .matches()
            .map_or(self.list.files().len(), <[usize]>::len);
        let clip = ui.clip_rect();
        let (pressed, down, pos, add) = ctx.input(|i| {
            let m = i.modifiers;
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.interact_pos(),
                m.command || m.shift,
            )
        });
        if pressed
            && self.list.rubber_band().is_none()
            && self.list.dragging().is_none()
            && !self.dialog_open()
            // Not on the scroll bar, which is dragged too.
            && let Some(p) = pos.filter(|p| clip.contains(*p))
            && p.x < clip.right() - ui.spacing().scroll.allocated_width()
            && (self.folder.collection().is_none() || !cells.iter().any(|c| c.1.contains(p)))
        {
            let before = if add {
                self.list.selected_with_hidden()
            } else {
                Default::default()
            };
            self.list.start_rubber_band(RubberBand {
                start: p - origin,
                before,
                moved: false,
                touched: None,
            });
        }
        // The rectangle is taken while it is worked on, and given back unless it ends.
        let Some(mut band_now) = self.list.take_rubber_band() else {
            return;
        };
        let start = origin + band_now.start;
        let Some(p) = pos.filter(|_| down) else {
            // When it is released, the size of what is selected is worked out, once.
            if band_now.moved {
                self.selection_changed(&ctx);
            }
            return;
        };
        // When something else is being dragged (the panel's edge, a scroll bar), it is not a
        // rectangle.
        if !band_now.moved && ctx.dragged_id().is_some() {
            return;
        }
        band_now.moved |= p.distance(start) > 6.0;
        if !band_now.moved {
            self.list.start_rubber_band(band_now);
            return;
        }
        let band = egui::Rect::from_two_pos(start, p);
        // Every cell under it, also those scrolled out of view, from where they are in the grid.
        let rel = band.translate(-origin.to_vec2());
        let rows = places_overlapped(rel.top(), rel.bottom(), pitch, row_h);
        let columns = places_overlapped(rel.left(), rel.right(), cell.x + gap, cell.x);
        // The selection is made again only when the rectangle touches other cells, because the
        // selection before it may be large (Ctrl+A in a big folder, then Ctrl and a rectangle),
        // and frames come many times a second.
        let touches = [rows.start, rows.end, columns.start, columns.end];
        if band_now.touched != Some(touches) {
            band_now.touched = Some(touches);
            let mut selected = band_now.before.clone();
            for r in rows {
                for c in columns.start..columns.end.min(cols) {
                    let k = r * cols + c;
                    if k < count {
                        selected.insert(self.list.matches().map_or(k, |m| m[k]));
                    }
                }
            }
            self.list.select(selected);
        }
        self.list.start_rubber_band(band_now);
        let v = ui.visuals();
        let painter = ui.painter().with_clip_rect(clip);
        painter.rect_filled(band, 2.0, v.selection.bg_fill.gamma_multiply(0.25));
        let stroke = egui::Stroke::new(1.0, v.selection.bg_fill);
        painter.rect_stroke(band, 2.0, stroke, egui::StrokeKind::Inside);
        // Near the top or bottom edge, the grid scrolls on.
        if p.y < clip.top() + row_h / 2.0 {
            ui.scroll_with_delta(egui::vec2(0.0, 10.0));
        } else if p.y > clip.bottom() - row_h / 2.0 {
            ui.scroll_with_delta(egui::vec2(0.0, -10.0));
        }
        ctx.request_repaint();
    }

    /// Row `i` of a collection, dragged to another place. It drags the selection when the row is
    /// in it, and otherwise the row. A line in the accent colour shows where the images go.
    pub(crate) fn drag_row(
        &mut self,
        ui: &egui::Ui,
        row: &egui::Response,
        i: usize,
        icons: bool,
        pointer: Option<egui::Pos2>,
    ) {
        let row = row.interact(egui::Sense::drag());
        if row.drag_started() {
            let picked = if self.list.selected().contains(&i) {
                self.list.selected().iter().copied().collect()
            } else {
                HashSet::from([i])
            };
            self.list.start_drag(picked);
        }
        let Some(to) = self.list.drag_target_mut() else {
            return;
        };
        let r = row.rect.expand(ui.spacing().item_spacing.y / 2.0);
        let Some(p) = pointer.filter(|p| r.contains(*p)) else {
            return;
        };
        let accent = egui::Stroke::new(2.0, ui.visuals().selection.bg_fill);
        let before = if icons {
            p.x < r.center().x
        } else {
            p.y < r.center().y
        };
        *to = Some(i + !before as usize);
        let p = ui.painter();
        let _ = match (icons, before) {
            (true, true) => p.vline(r.left(), r.y_range(), accent),
            (true, false) => p.vline(r.right(), r.y_range(), accent),
            (false, true) => p.hline(r.x_range(), r.top(), accent),
            (false, false) => p.hline(r.x_range(), r.bottom(), accent),
        };
    }

    /// Returns whether the file at `i` is drawn marked in a view of the list: the shown one and
    /// the selected ones, which an action on the selection acts on.
    pub(crate) fn is_marked(&self, i: usize) -> bool {
        i == self.list.shown() || self.list.selected().contains(&i)
    }

    /// A click on row `i` of the list. Ctrl and Shift change the selection, with a Shift range
    /// in the list's order, and a plain click gives the image to show. A right-click outside the
    /// selection selects just that row, because the row's menu acts on the selection.
    fn row_clicked(
        &mut self,
        ctx: &egui::Context,
        row: &egui::Response,
        i: usize,
    ) -> Option<usize> {
        let go_to = self.select_on_click(ctx, row, i, None);
        // A right-click on a file outside the selection selects just that file, as in a file
        // manager, and the menu acts on the selection.
        if row.secondary_clicked() && self.list.select_on_right_click(i) {
            self.selection_changed(ctx);
        }
        go_to
    }

    /// A click on file `i` in a view that shows the files in `order`, or in the list's order
    /// without it. Ctrl adds the file to the selection or takes it out, Shift selects the files
    /// between where the selection started and this one in that order, and a plain click
    /// clears the selection. Returns the file that a plain click shows. The function is private
    /// to this module, so a view reaches it only through `row_clicked` or `file_cell`, which
    /// `source_rules::the_list_is_drawn_by_known_views` watches.
    fn select_on_click(
        &mut self,
        ctx: &egui::Context,
        row: &egui::Response,
        i: usize,
        order: Option<&dyn Fn() -> Vec<usize>>,
    ) -> Option<usize> {
        let mut go_to = None;
        if row.clicked() {
            let m = row.ctx.input(|i| i.modifiers);
            if m.command {
                // Ctrl+click toggles the selection (the shown image is included the first time).
                if self.list.selected().is_empty() {
                    self.list.add_to_selection([self.list.shown()]);
                }
                self.list.toggle_selected(i);
                self.list.set_anchor(Some(i));
                self.selection_changed(ctx);
            } else if m.shift {
                // Shift+click selects the rows from where the selection started.
                let anchor = self.list.anchor_or_shown();
                self.list.clear_selection();
                match order {
                    Some(order) => self.select_range_in(&order(), anchor, i),
                    None => self.select_range(anchor, i),
                }
                self.selection_changed(ctx);
            } else {
                self.list.set_anchor(None);
                self.set_selection(ctx, Default::default());
                go_to = Some(i);
            }
        }
        go_to
    }

    /// The status bar, as in Geeqie. The counts and sizes are on the left, and the shown image
    /// (or the pane under the pointer) on the right.
    pub(crate) fn status_bar(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        // A change of the types shown changes the list, so it waits until the bar is drawn,
        // which reads the list's length and places as they were when it began.
        let mut types_changed = false;
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                let n = self.list.files().len();
                let size = size_text(self.status_bar.folder_total());
                let counts = self.folder.listing_counts();
                // The counts of a listing move while it runs. A repaint a few times a second
                // shows them, as the listing itself asks for none per file.
                if counts.is_some() {
                    ctx.request_repaint_after(std::time::Duration::from_millis(250));
                }
                // The release tests look for the counts on their own, as a selection adds to
                // the text after them.
                let counted = counts.map(|(folders, images)| {
                    tf!(
                        "Reading folders… {folders}, {images}",
                        folders = count(folders, "folder"),
                        images = count(images, "image")
                    )
                });
                let mut left = match self.list.matches() {
                    _ if self.folder.is_listing() => match &counted {
                        Some(counted) => counted.clone(),
                        None => tr("Reading folder…"),
                    },
                    // A search shows the matches, with the count and size of what the list
                    // shows.
                    Some(found) => {
                        let size = size_text(
                            (self.search.match_size_known()).then_some(self.list.match_size()),
                        );
                        tf!(
                            "{found} of {images} ({size})",
                            found = thousands(found.len()),
                            images = count(n, "image"),
                            size
                        )
                    }
                    None => ShownText::concat([
                        &count(n, "image"),
                        &ShownText::untranslated(" ("),
                        &size,
                        &ShownText::untranslated(")"),
                    ]),
                };
                if !self.list.selected().is_empty() {
                    let m = thousands(self.list.selected().len());
                    let size = size_text(self.status_bar.selected_size);
                    left.push(&tf!(", {m} selected ({size})", m, size));
                }
                let mut hidden = ShownText::default();
                if !self.list.hidden_selected().is_empty() {
                    let h = thousands(self.list.hidden_selected().len());
                    hidden = tf!(", {h} selected but hidden by the search", h);
                    left += &hidden;
                }
                self.sort_menu(ctx, ui);
                types_changed = self.types_menu(ui);
                ui.separator();
                // The release tests look for the hidden count on its own.
                let label = ui.show_label(left);
                crate::support::test_hooks::noted(&label, &hidden);
                if let Some(counted) = &counted {
                    crate::support::test_hooks::noted(&label, counted);
                }
                if let Some(job) = self.file_operations.job_told() {
                    ui.separator();
                    ui.show_label(job.line());
                    match self.file_operations.jobs() {
                        [job] => stop_or_stopping(ui, job, |ui| small_button(ui, tr("Stop"))),
                        jobs => jobs_menu(ui, jobs),
                    }
                }
                self.update_offer(ui);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.status_of_shown_image(ui, n);
                });
            });
        });
        if types_changed {
            self.types_changed(ctx);
        }
    }

    /// The status bar's right side: the size, place and zoom of the shown image, or of the pane
    /// under the pointer, in a list of `n` files.
    fn status_of_shown_image(&mut self, ui: &mut egui::Ui, n: usize) {
        if n == 0 {
            return;
        }
        // "4000 × 3000 · 2.3 MB · 3 / 16" comes first, then the zoom. With several panes, it
        // tells about the one under the pointer.
        let (idx, scale) = self.image_in_status_bar();
        // The size is looked at in the background, as for the list's rows, and left out until
        // it is known.
        let bytes = self.file_details(idx).map(|(bytes, _)| bytes);
        let position = if idx == self.list.shown() {
            self.status_position()
        } else {
            self.status_position_of(idx)
        };
        match self.list.loaded_images().get(&idx) {
            Some(loaded) => {
                if let Some(scale) = scale {
                    let percent = ShownText::number((scale * 100.0).round());
                    ui.show_label(ShownText::concat([
                        &percent,
                        &ShownText::untranslated(" %"),
                    ]));
                    ui.separator();
                }
                let page = if loaded.pages > 1 && idx == self.list.shown() {
                    tf!(
                        " page {n}/{pages}",
                        n = self.viewing.page() + 1,
                        pages = loaded.pages
                    )
                } else if let Some(k) = self.viewing.frame().filter(|_| idx == self.list.shown()) {
                    tf!(
                        " frame {n}/{frames}",
                        n = k + 1,
                        frames = loaded.frames.len()
                    )
                } else {
                    ShownText::default()
                };
                ui.show_label(status_line(
                    Some(loaded.original_size),
                    bytes,
                    &position,
                    &page,
                ));
            }
            None => {
                ui.show_label(status_line(None, bytes, &position, &ShownText::default()));
            }
        }
        if self.status_bar.pane_layout != [1, 1] {
            pane_map(ui, self.status_bar.pane_layout, self.status_bar.pane);
        }
    }

    /// Returns the image the status bar tells about, and its scale: the one in the pane under
    /// the pointer in the frame before, while the list is the one it was drawn from, else the
    /// shown image.
    fn image_in_status_bar(&self) -> (usize, Option<f32>) {
        let panes = self.status_bar.pane_images.of(&self.list);
        (panes.get(self.status_bar.pane).copied())
            .unwrap_or((self.list.shown(), Some(self.zoom.scale_shown())))
    }
}

/// The names whose thumbnails stay, for rows `rows` of the list as shown (`matches`, or all of
/// `files`) and a third of `max` rows on each side. It goes by rows rather than file indices,
/// because search matches are spread over the whole folder, and a range of indices would keep
/// almost every file.
pub(crate) fn thumbs_to_keep<'a>(
    files: &'a [OsString],
    matches: Option<&[usize]>,
    rows: std::ops::Range<usize>,
    max: usize,
) -> HashSet<&'a OsString> {
    let count = matches.map_or(files.len(), <[usize]>::len);
    let around = rows.start.saturating_sub(max / 3)..(rows.end + max / 3).min(count);
    around
        .map(|row| &files[matches.map_or(row, |m| m[row])])
        .collect()
}

/// Returns how strongly the activity line is drawn at `time` seconds, from `ACTIVITY_FAINTEST`
/// to 1. It goes from full to faint and back once each `ACTIVITY_PULSE`. Returns `None` when the
/// desktop asks for less motion, as a line that does not pulse would look like a border, and
/// while the desktop has not answered, which may be a desktop that asks for less.
fn activity_line_alpha(time: f64, motion: theme::Motion) -> Option<f32> {
    match motion {
        theme::Motion::Unknown | theme::Motion::Reduced => None,
        theme::Motion::Full => {
            let wave = (time * std::f64::consts::TAU / ACTIVITY_PULSE).cos() as f32;
            Some(ACTIVITY_FAINTEST + (1.0 - ACTIVITY_FAINTEST) * (wave + 1.0) / 2.0)
        }
    }
}

/// Paints the highlight of a selected or hovered row or cell, rounded as the theme's widgets.
/// A selected one gets a soft tint of the selection colour, which keeps the text in its own
/// colour, and an outline in the full colour, which keeps it plain to see in every theme.
fn paint_highlight(
    painter: &egui::Painter,
    rect: egui::Rect,
    visuals: &egui::Visuals,
    marked: bool,
) {
    let (fill, stroke) = highlight_look(visuals, marked);
    let radius = visuals.widgets.noninteractive.corner_radius;
    painter.rect(rect, radius, fill, stroke, egui::StrokeKind::Inside);
}

/// Returns the fill and the outline of a selected or hovered row or cell.
fn highlight_look(visuals: &egui::Visuals, marked: bool) -> (egui::Color32, egui::Stroke) {
    if marked {
        let accent = visuals.selection.bg_fill;
        // The strongest tint that keeps the text readable on it (WCAG AA, 4.5).
        let tint_of = |share: f32| visuals.panel_fill.lerp_to_gamma(accent, share);
        let tint = [0.35, 0.3, 0.25, 0.2, 0.15, 0.1]
            .into_iter()
            .map(tint_of)
            .find(|&tint| contrast(visuals.strong_text_color(), tint) >= 4.5)
            .unwrap_or(tint_of(0.1));
        // The outline is in the text's colour where the accent is too faint on the panel.
        let outline = if contrast(accent, visuals.panel_fill) >= 3.0 {
            accent
        } else {
            visuals.strong_text_color()
        };
        (tint, egui::Stroke::new(1.5, outline))
    } else {
        (visuals.widgets.hovered.weak_bg_fill, egui::Stroke::NONE)
    }
}

/// Returns the colour of a row's or cell's text: the strong text colour when it is selected,
/// which `highlight_look` keeps readable on the tint.
fn selected_text_colour(visuals: &egui::Visuals, marked: bool) -> egui::Color32 {
    if marked {
        visuals.strong_text_color()
    } else {
        visuals.text_color()
    }
}

/// Returns the WCAG contrast ratio of two colours, from 1 to 21.
pub(crate) fn contrast(a: egui::Color32, b: egui::Color32) -> f32 {
    let luminance = |c: egui::Color32| {
        let linear = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b())
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Tells a screen reader what a file's row or cell is: an item of the list with the file's name,
/// and whether it is selected. The rows of names get this from egui's own widget.
pub(crate) fn speak_item(response: &egui::Response, marked: bool, name: &ShownText) {
    response.widget_info(|| crate::ui::menus::spoken(egui::Role::ListItem, true, name));
    (response.ctx).accesskit_node_builder(response.id, |node| node.set_selected(marked));
}

/// Answers the questions about sizes and dates that come in `questions` through `found`, the
/// newest first. Only the newest `SIZES_AND_DATES_WAITING` wait, and the older ones are answered
/// as dropped, with no look at the disk. It returns when the window no longer asks or listens.
fn answer_sizes_and_dates(
    questions: &mpsc::Receiver<(OsString, PathBuf)>,
    found: &mpsc::Sender<SizeAndDate>,
    ctx: &egui::Context,
    mut gate: ReadsFirst,
) {
    use std::os::unix::fs::MetadataExt;
    let mut waiting = Vec::new();
    loop {
        if waiting.is_empty() {
            match questions.recv() {
                Ok(question) => waiting.push(question),
                Err(_) => return,
            }
        }
        waiting.extend(questions.try_iter());
        let stale = waiting.len().saturating_sub(SIZES_AND_DATES_WAITING);
        for (name, path) in waiting.drain(..stale) {
            if found.send((name, path, None)).is_err() {
                return;
            }
        }
        let Some((name, path)) = waiting.pop() else {
            continue;
        };
        // A look that failed (a share that dropped for a moment, a file just deleted) is no size
        // and no date. It is answered as unknown, so the row stays blank and is asked again
        // when it is drawn again, never shown as 0 bytes of 1970.
        // Always wanted: a question that waits is one of the newest, as the older ones were
        // answered as dropped above, and the row drawn waits for it.
        let _turn = gate.before_work_nobody_waits_for(&path, || true);
        let d = crate::files::file_io::look_through(&path)
            .metadata()
            .map(|m| (m.len(), m.mtime()))
            .ok();
        let is_known = d.is_some();
        if found.send((name, path, d)).is_err() {
            return;
        }
        if is_known {
            ctx.request_repaint();
        }
    }
}

/// Returns `area`, to be shown in `ui`, set to scroll to `offset`, kept between the top and the
/// end of its content of `height` in the height that `ui` has left. This is the one place a
/// scroll area is given its offset (`source_rules::scroll_offsets_stay_within_the_content`).
///
/// egui takes an offset past the end for an overscroll that a finger dragged. It springs that
/// back over about a second, and asks for each frame at once, so a list scrolled to one of its
/// last rows was drawn as fast as the window could. egui judges the overscroll by the end of
/// the content in the frame before, which can be a point off when the panel's height changed.
/// So `ui` also draws its scroll areas without that spring in this frame, and egui then puts
/// the offset within this frame's content at once.
pub(crate) fn scrolled_within(
    ui: &mut egui::Ui,
    area: egui::ScrollArea,
    offset: f32,
    height: f32,
) -> egui::ScrollArea {
    ui.spacing_mut().scroll.kinetic.rubber_band = false;
    let end = height - ui.available_height();
    area.vertical_scroll_offset(offset.min(end).max(0.0))
}

/// The places along a row or column of items `size` long, one every `step`, that the span
/// `lo..hi` (from the first item's start) overlaps.
pub(crate) fn places_overlapped(lo: f32, hi: f32, step: f32, size: f32) -> std::ops::Range<usize> {
    let first = ((lo - size) / step).floor() + 1.0;
    first.max(0.0) as usize..(hi / step).ceil().max(0.0) as usize
}

/// Draws `path` as one button for each folder in it, the last one selected, with "…" before
/// them for the first folders when they do not all fit. The empty part after them takes the
/// id `field` of the path's text field, so a click there or the keyboard's focus turns the bar
/// into that field. Returns the folder clicked, or `None`.
fn path_buttons(ui: &mut egui::Ui, path: &Path, field: egui::Id) -> Option<PathBuf> {
    let mut folders: Vec<&Path> = (path.ancestors())
        .filter(|p| !p.as_os_str().is_empty())
        .collect();
    folders.reverse();
    let name = escaped_file_name;
    let font = egui::TextStyle::Button.resolve(ui.style());
    // The folders are drawn with half the buttons' padding and no spacing, as the padding
    // already parts them from the "/". So the folder above the open one fits beside the empty
    // part at the panel's default width.
    let padding = ui.spacing().button_padding.x / 2.0;
    let width = |text: ShownText| {
        let galley = ui
            .painter()
            .layout_shown(text, font.clone(), egui::Color32::PLACEHOLDER);
        galley.size().x + 2.0 * padding
    };
    // Each folder with the "/" before it, and room left over for the empty part to click.
    let separator = width(ShownText::untranslated("/")) - 2.0 * padding;
    let widths: Vec<f32> = folders.iter().map(|p| width(name(p)) + separator).collect();
    let room = ui.available_width() - room_to_click(ui);
    let first = first_folder_that_fits(&widths, room, width(ShownText::untranslated("…")));
    let mut chosen = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.spacing_mut().button_padding.x = padding;
        // The folders get no more than the room, and a name too long for it is cut short. A
        // row wider than the panel would widen the panel for good.
        let size = egui::vec2(room.max(0.0), ui.spacing().interact_size.y);
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(size, layout, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            if first > 0 {
                let more = submenu(ui, ShownText::untranslated("…"), |ui| {
                    for folder in &folders[..first] {
                        if button(ui, name(folder)).clicked() {
                            chosen = Some(folder.to_path_buf());
                        }
                    }
                });
                // "…" alone says nothing to a screen reader, nor that the row is a path.
                let said = tf!("Folders before {folder}", folder = name(folders[first]));
                more.widget_info(|| crate::ui::menus::spoken(egui::Role::Button, true, &said));
                more.tip(said);
            }
            for (i, folder) in folders.iter().enumerate().skip(first) {
                // The root, "/", has no "/" after it.
                if i > 0 && folders[i - 1].file_name().is_some() {
                    ui.show_weak(ShownText::untranslated("/"));
                }
                if selectable(ui, i + 1 == folders.len(), name(folder)).clicked() {
                    chosen = Some(folder.to_path_buf());
                }
            }
        });
        let empty = ui.available_rect_before_wrap();
        let response = ui.interact(empty, field, egui::Sense::click());
        response.widget_info(|| {
            crate::ui::menus::spoken(egui::Role::TextInput, true, &tr("Type a path"))
        });
        let response = crate::support::test_hooks::noted(&response, &tr("Type a path"))
            .on_hover_cursor(egui::CursorIcon::Text);
        if response.clicked() {
            ui.memory_mut(|m| m.request_focus(field));
            ui.ctx().request_repaint();
        }
    });
    chosen
}

/// Returns the width kept free after the folders of the path, for a click that turns it into
/// the text field. The width is one row's height, and never less than 24 points, the width of
/// the smallest target that WCAG 2.2 asks for. Its height is the row's own, 18 points with
/// egui's spacing, so the room is 24 points wide but not 24 high. A narrower room lets more
/// folders fit beside it.
fn room_to_click(ui: &egui::Ui) -> f32 {
    ui.spacing().interact_size.y.max(24.0)
}

/// Returns the first of the folders of a path, `widths` wide each, to show as a button when
/// they are to fit in `room`. The folders before it go behind a button `more` wide. The last
/// folder is always shown, also when it alone does not fit.
fn first_folder_that_fits(widths: &[f32], room: f32, more: f32) -> usize {
    if widths.iter().sum::<f32>() <= room {
        return 0;
    }
    let mut first = widths.len().saturating_sub(1);
    let mut used = more + widths.get(first).copied().unwrap_or(0.0);
    while first > 0 && used + widths[first - 1] <= room {
        first -= 1;
        used += widths[first];
    }
    first
}

/// The status bar's text about an image: "1800 × 1200 · 920.0 kB · 5 / 16", then the page or
/// frame. The dimensions and the size are left out while they are not known, and the position
/// comes as `position_text` gives it ("[5/16]").
fn status_line(
    size: Option<[usize; 2]>,
    bytes: Option<u64>,
    position: &ShownText,
    page: &ShownText,
) -> ShownText {
    let parts = [
        size.map(|[w, h]| tf!("{w} × {h}", w, h)),
        bytes.map(human_size),
        Some(position.clone()),
        Some(page.trimmed()),
    ];
    let parts: Vec<ShownText> = parts
        .into_iter()
        .flatten()
        .filter(|p| !p.is_empty())
        .collect();
    ShownText::join(&parts, &ShownText::untranslated(" · "))
}

/// Draws the Stop of `job` with `button` while one reaches it, and that it stops once pressed. The
/// Stop is named by the job, so that a click or a key begun on another button, or on another job's
/// Stop, does not reach it when it comes in that one's place.
pub(crate) fn stop_or_stopping(
    ui: &mut egui::Ui,
    job: &Job,
    button: impl FnOnce(&mut egui::Ui) -> egui::Response,
) {
    match job.state() {
        JobState::Running(StopButton::Shown) => {
            if ui.push_id(std::ptr::from_ref(job), button).inner.clicked() {
                job.ask_to_stop();
            }
        }
        JobState::Stopping => {
            ui.show_label(tr("Stopping…"));
        }
        JobState::Running(StopButton::Hidden) | JobState::Finishing => {}
    }
}

/// Draws the button that opens the list of the running `jobs` above the status bar. Each has a
/// Stop of its own there.
fn jobs_menu(ui: &mut egui::Ui, jobs: &[Arc<Job>]) {
    let text = with_caret(&count(jobs.len(), "job"), theme::icon::CARET_UP);
    egui::Popup::menu(&small_button(ui, text))
        .align(egui::RectAlign::TOP_START)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            crate::ui::menus::framed_buttons(ui);
            egui::Grid::new("jobs").show(ui, |ui| {
                for job in jobs {
                    job_row(ui, job);
                    ui.end_row();
                }
            });
        });
}

fn job_row(ui: &mut egui::Ui, job: &Job) {
    ui.show_label(&job.activity);
    ui.add(egui::ProgressBar::new(job.progress()).desired_width(120.0));
    ui.show_label(tf!(
        "{done} of {total}",
        done = thousands(job.done.load(Ordering::Relaxed)),
        total = thousands(job.total)
    ));
    if job.state() == JobState::Finishing {
        ui.show_label(tr("Finishing…"));
    }
    stop_or_stopping(ui, job, |ui| {
        let stop = button(ui, tr("Stop"));
        let said = ShownText::join([&tr("Stop"), &job.line()], &ShownText::untranslated(", "));
        stop.widget_info(|| crate::ui::menus::spoken(egui::Role::Button, true, &said));
        crate::support::test_hooks::noted(&stop, &format!("Stop, {}", job.activity))
    });
}

/// Returns `text` with `caret`, the icon that says it opens a menu, after it.
fn with_caret(text: &ShownText, caret: &'static str) -> ShownText {
    ShownText::join(
        [text, &ShownText::untranslated(caret)],
        &ShownText::untranslated(" "),
    )
}

/// Says which edges of a scrolled view, `[top, bottom]`, have more content beyond them.
fn edges_with_more(offset: f32, content: f32, view: f32) -> [bool; 2] {
    // Half a pixel of slack, so that rounding at an end does not leave a fade there.
    [offset > 0.5, offset + view < content - 0.5]
}

/// Fades the content out at the top and bottom edges of a scrolled view where it can scroll
/// further. It only paints over the view, in the panel's colour, so it takes no clicks.
fn fade_scrolled_edges<R>(ui: &egui::Ui, scrolled: &egui::scroll_area::ScrollAreaOutput<R>) {
    const FADE: f32 = 20.0;
    let rect = scrolled.inner_rect;
    let [top, bottom] = edges_with_more(
        scrolled.state.clamped_offset().y,
        scrolled.content_size.y,
        rect.height(),
    );
    let solid = ui.visuals().panel_fill;
    let clear = solid.gamma_multiply(0.0);
    let mut mesh = egui::Mesh::default();
    let mut band = |y0: f32, y1: f32, colour0, colour1| {
        let i = mesh.vertices.len() as u32;
        let (left, right) = (rect.left(), rect.right());
        for (x, y, colour) in [
            (left, y0, colour0),
            (right, y0, colour0),
            (left, y1, colour1),
            (right, y1, colour1),
        ] {
            mesh.colored_vertex(egui::pos2(x, y), colour);
        }
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i + 1, i + 2, i + 3);
    };
    let fade = FADE.min(rect.height() / 4.0);
    if top {
        band(rect.top(), rect.top() + fade, solid, clear);
    }
    if bottom {
        band(rect.bottom() - fade, rect.bottom(), clear, solid);
    }
    if !mesh.is_empty() {
        ui.painter().add(mesh);
    }
}

#[cfg(test)]
mod tests {
    use super::Panel;

    /// A folder `a.png` with a subfolder `sub/b.png`, made for the test `name`.
    fn small_tree(name: &str) -> std::path::PathBuf {
        let pid = std::process::id();
        let d = std::env::temp_dir().join(format!("glimt-test-subfolders-{name}-{pid}"));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sub")).unwrap();
        for file in ["a.png", "sub/b.png"] {
            image::RgbImage::new(2, 2).save(d.join(file)).unwrap();
        }
        d
    }

    /// Whether the list holds the tree's two images, read whole.
    fn lists_both(app: &crate::App) -> bool {
        !app.folder.is_listing() && app.list.files().len() == 2
    }

    /// View → Include Subfolders This Session and `--remote subfolders` list the subfolders'
    /// images and leave the setting as it is.
    /// Risk: a choice for one run is saved, and every later start lists a whole tree.
    #[test]
    fn the_menu_includes_subfolders_for_this_session_only() {
        use crate::support::test_support::{app_on, run_background_until};
        let d = small_tree("session");
        let (mut app, ctx) = app_on(&d);
        assert!(!app.folder.subfolders_this_session());
        app.run(&ctx, crate::ui::actions::Action::Subfolders);
        assert!(run_background_until(&mut app, &ctx, lists_both));
        assert!(app.folder.subfolders_this_session() && !app.config.include_subfolders);
        app.remote_command(&ctx, "subfolders off").unwrap();
        app.remote_command(&ctx, "subfolders on").unwrap();
        assert!(app.folder.subfolders_this_session() && !app.config.include_subfolders);
        std::fs::remove_dir_all(d).unwrap();
    }

    /// Include subfolders when Glimt starts, in Preferences, sets the setting and this
    /// session's state, and a window started with the setting on lists the subfolders.
    /// Risk: the setting changes but the list does not follow it until the next start.
    #[test]
    fn preferences_include_subfolders_now_and_at_each_start() {
        use crate::support::test_support::{app_on, app_starting_on, run_background_until};
        let d = small_tree("at-start");
        let (mut app, ctx) = app_on(&d);
        app.set_subfolders_at_start(&ctx, true);
        assert!(app.config.include_subfolders && app.folder.subfolders_this_session());
        assert!(run_background_until(&mut app, &ctx, lists_both));
        let config = crate::files::config::Config {
            include_subfolders: true,
            ..crate::support::test_support::test_config()
        };
        let (mut app, ctx) = app_starting_on(&d, config);
        assert!(app.folder.subfolders_this_session());
        assert!(run_background_until(&mut app, &ctx, lists_both));
        std::fs::remove_dir_all(d).unwrap();
    }

    /// The activity line pulses within its bounds, once each pulse, and is not drawn when the
    /// desktop asks for less motion.
    /// Risk: the line goes out in the middle of a listing, or pulses for a user who asked for
    /// less motion.
    #[test]
    fn the_activity_line_pulses_within_its_bounds() {
        use super::{ACTIVITY_FAINTEST, ACTIVITY_PULSE, activity_line_alpha};
        use crate::ui::theme::Motion;
        for step in 0..1000 {
            let time = step as f64 * 0.0137;
            let alpha = activity_line_alpha(time, Motion::Full).unwrap();
            assert!(
                (ACTIVITY_FAINTEST..=1.0).contains(&alpha),
                "{alpha} at {time}"
            );
            let next = activity_line_alpha(time + ACTIVITY_PULSE, Motion::Full).unwrap();
            assert!((alpha - next).abs() < 1e-3, "{alpha} and {next} at {time}");
            assert_eq!(activity_line_alpha(time, Motion::Reduced), None);
            assert_eq!(activity_line_alpha(time, Motion::Unknown), None);
        }
        let faintest = activity_line_alpha(ACTIVITY_PULSE / 2.0, Motion::Full).unwrap();
        assert!(faintest < ACTIVITY_FAINTEST + 1e-3);
    }

    /// The activity line shows while a folder is read, and not with its setting off, once the
    /// folder is read, or before the desktop has said how much motion it wants.
    /// Risk: the line stays after the listing, shows for a user who turned it off, or pulses
    /// for a user who asked for less motion while the slow desktop answers.
    #[test]
    fn the_activity_line_shows_only_while_a_folder_is_read() {
        use crate::support::test_support::{app_on, contract_folder, run_background_until};
        use crate::ui::theme::Motion;
        let dir = contract_folder("activity-line");
        let (mut app, ctx) = app_on(&dir);
        assert_eq!(app.activity_line_strength(0.0), None);
        app.start_listing(&ctx);
        assert!(app.folder.is_listing());
        app.desktop_settings.answer_motion(Motion::Unknown);
        assert_eq!(app.activity_line_strength(0.0), None);
        app.desktop_settings.answer_motion(Motion::Full);
        assert_eq!(app.activity_line_strength(0.0), Some(1.0));
        app.config.activity_line = false;
        assert_eq!(app.activity_line_strength(0.0), None);
        app.config.activity_line = true;
        assert!(run_background_until(&mut app, &ctx, |a| !a
            .folder
            .is_listing()));
        assert_eq!(app.activity_line_strength(0.0), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A path that does not fit keeps its last folders and puts the first ones behind "…". The
    /// folder shown stays, also when it alone is wider than the room.
    #[test]
    fn a_long_path_keeps_its_last_folders() {
        use super::first_folder_that_fits;
        let widths = [10.0, 20.0, 30.0, 40.0];
        assert_eq!(first_folder_that_fits(&widths, 100.0, 5.0), 0);
        assert_eq!(first_folder_that_fits(&widths, 99.0, 5.0), 1);
        assert_eq!(first_folder_that_fits(&widths, 75.0, 5.0), 2);
        assert_eq!(first_folder_that_fits(&widths, 74.0, 5.0), 3);
        assert_eq!(first_folder_that_fits(&widths, 1.0, 5.0), 3);
        assert_eq!(first_folder_that_fits(&[50.0], 1.0, 5.0), 0);
        assert_eq!(first_folder_that_fits(&[], -10.0, 5.0), 0);
    }

    /// The path's text field opens with the folder that is open, also when the buttons were
    /// shown in its place until then. Before, it opened empty, or with the folder that was open
    /// the last time it was drawn.
    #[test]
    fn the_path_field_opens_with_the_open_folder() {
        let name = format!("glimt-test-path-field-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(dir.join("summer")).unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir.join("summer"));
        let field = eframe::egui::Id::unique("path field");
        let shown = |app: &mut crate::App| {
            let _ = ctx.run_ui(Default::default(), |ui| app.path_field(ui));
            app.folder.dir().display().to_string()
        };
        // The buttons are drawn, then the field is clicked into.
        let open = shown(&mut app);
        ctx.memory_mut(|m| m.request_focus(field));
        shown(&mut app);
        assert_eq!(app.folder.path_text(), open);
        // Esc, the parent folder opened by its button, then the field again.
        ctx.memory_mut(|m| m.surrender_focus(field));
        app.visit(&ctx, dir.clone());
        app.receive_looked_up(&ctx, std::time::Duration::from_secs(5));
        let open = shown(&mut app);
        ctx.memory_mut(|m| m.request_focus(field));
        shown(&mut app);
        assert_eq!(app.folder.path_text(), open);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A folder name wider than the side panel, such as a share's in GVfs, is cut short, so
    /// the path never asks for more width than the panel has, and the empty part after it can
    /// still be clicked. Before, the name widened the panel for good.
    #[test]
    fn a_long_folder_name_is_cut_to_the_room() {
        let ctx = eframe::egui::Context::default();
        let path = std::path::Path::new("/run/gvfs/smb-share:server=nas.local,share=photographs");
        let field = eframe::egui::Id::unique("a field of the test");
        let (mut used, mut click_room, mut wanted) = (f32::INFINITY, 0.0, 0.0);
        for _ in 0..2 {
            let _ = ctx.run_ui(Default::default(), |ui| {
                wanted = super::room_to_click(ui) - 1.0;
                ui.allocate_ui(eframe::egui::vec2(160.0, 30.0), |ui| {
                    super::path_buttons(ui, path, field);
                    used = ui.min_rect().width();
                });
                click_room = ctx.read_response(field).map_or(0.0, |r| r.rect.width());
            });
        }
        assert!(used <= 160.0, "the path took {used} of 160");
        assert!(click_room >= wanted, "{click_room} to click, want {wanted}");
    }

    /// At the side panel's default width, the path shows the folder above the one open as a
    /// button of its own, beside the empty part to click. Before, every folder above it went
    /// into "…", as the room kept for the empty part left none for a second button.
    #[test]
    fn the_parent_folder_has_a_button_at_the_default_width() {
        for (path, parent) in [
            ("/tmp/path-buttons/summer", "path-buttons"),
            ("/tmp/glimt-demo/Pictures/Summer", "Pictures"),
        ] {
            // The window's own fonts and spacing, as the names' widths decide what fits.
            let ctx = eframe::egui::Context::default();
            crate::ui::theme::fonts(&ctx);
            crate::ui::theme::apply(
                &ctx,
                &crate::ui::theme::built_in_theme("Desktop"),
                None,
                None,
            );
            ctx.enable_accesskit();
            let field = eframe::egui::Id::unique("a field of the test");
            let (mut nodes, mut click_room, mut wanted) = (Vec::new(), 0.0, 0.0);
            for _ in 0..2 {
                let out = ctx.run_ui(Default::default(), |ui| {
                    wanted = super::room_to_click(ui) - 1.0;
                    eframe::egui::Panel::left("a panel of the test")
                        .resizable(true)
                        .default_size(240.0)
                        .show(ui, |ui| {
                            super::path_buttons(ui, path.as_ref(), field);
                            // The lists below the path fill the panel's width, as in the window.
                            ui.allocate_space(ui.available_size());
                        });
                    click_room = ctx.read_response(field).map_or(0.0, |r| r.rect.width());
                });
                // Only the last frame counts, as the panel takes its width from the frame before.
                let update = out.platform_output.accesskit_update.map(|u| u.nodes);
                nodes = update.into_iter().flatten().map(|(_, n)| n).collect();
            }
            let labels: Vec<_> = nodes.iter().filter_map(|n| n.label()).collect();
            assert!(labels.contains(&parent), "{path}: {labels:?}");
            assert!(
                click_room >= wanted,
                "{path}: {click_room} to click, want {wanted}"
            );
        }
    }

    /// The "…" before a path cut short says which folders it holds, to a screen reader too.
    #[test]
    fn the_first_folders_of_a_path_say_what_they_are() {
        let ctx = eframe::egui::Context::default();
        ctx.enable_accesskit();
        let path = std::path::Path::new("/home/someone/pictures/summer");
        let field = eframe::egui::Id::unique("a field of the test");
        let mut nodes = Vec::new();
        for _ in 0..2 {
            let out = ctx.run_ui(Default::default(), |ui| {
                ui.allocate_ui(eframe::egui::vec2(150.0, 30.0), |ui| {
                    super::path_buttons(ui, path, field);
                });
            });
            let update = out.platform_output.accesskit_update.map(|u| u.nodes);
            nodes.extend(update.into_iter().flatten().map(|(_, n)| n));
        }
        let labels: Vec<_> = nodes.iter().filter_map(|n| n.label()).collect();
        assert!(labels.contains(&"Folders before summer"), "{labels:?}");
    }

    /// A scrolled view fades only the edges with more beyond them: none at its ends.
    #[test]
    fn only_edges_with_more_content_fade() {
        use super::edges_with_more;
        assert_eq!(edges_with_more(0.0, 1000.0, 300.0), [false, true]);
        assert_eq!(edges_with_more(700.0, 1000.0, 300.0), [true, false]);
        assert_eq!(edges_with_more(200.0, 1000.0, 300.0), [true, true]);
        assert_eq!(edges_with_more(0.0, 200.0, 300.0), [false, false]);
    }

    /// The file list slides in and out, as full screen and Hide File List hide it, and draws
    /// nothing once it is out. Before, it popped in and out in one frame.
    #[test]
    fn the_side_panel_slides_and_then_rests() {
        let name = format!("glimt-test-side-slides-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        image::RgbImage::new(4, 4).save(dir.join("a.png")).unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        let ctx_for_panel = ctx.clone();
        // The image, its thumbnail, the sizes and dates asked for and the folder's size are in
        // first.
        crate::support::test_support::draw_until_answered(
            &mut app,
            &ctx,
            |app, ui| app.side_panel(&ctx_for_panel, ui, true),
            |app| {
                app.list.decodes_pending().is_empty()
                    && !app.thumbs.is_making_any()
                    && app.list.sizes_and_dates().values().all(Option::is_some)
                    && app.status_bar.folder_total().is_some()
            },
        );
        crate::support::test_support::assert_panel_slides(|ui, is_shown| {
            app.side_panel(&ui.ctx().clone(), ui, is_shown)
        });
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The status bar is compact: "1800 × 1200 · 920.0 kB · 5 / 16", the page after it, and
    /// only what is known.
    #[test]
    fn the_status_line_is_compact() {
        use super::status_line;
        let (position, none) = (
            super::ShownText::from("5 / 16"),
            super::ShownText::default(),
        );
        assert_eq!(
            status_line(Some([1800, 1200]), Some(920_000), &position, &none),
            "1800 × 1200 · 920.0 kB · 5 / 16"
        );
        assert_eq!(
            status_line(Some([1800, 1200]), None, &position, &" page 2/3".into()),
            "1800 × 1200 · 5 / 16 · page 2/3"
        );
        let hidden = super::ShownText::from("– / 12");
        assert_eq!(
            status_line(None, Some(512), &hidden, &none),
            "512 B · – / 12"
        );
    }

    /// A selected row or cell is a soft tint of the selection colour, outlined in the full
    /// colour (or the text's, where that is too faint), rather than a block of the full
    /// colour. In every built-in theme, with a dark and
    /// a light desktop, its text keeps a contrast of 4.5 to the tint (WCAG AA) and its outline
    /// one of 3 to the panel, so that the selection stays plain to see.
    #[test]
    fn a_selected_row_is_a_soft_tint_with_a_strong_outline() {
        use crate::ui::theme::{BUILT_IN, apply, built_in_theme};
        use eframe::egui::{Context, Visuals};
        let mut looks = vec![("egui dark".to_owned(), Visuals::dark())];
        looks.push(("egui light".to_owned(), Visuals::light()));
        for (name, _) in BUILT_IN {
            for desktop_dark in [true, false] {
                let ctx = Context::default();
                apply(&ctx, &built_in_theme(name), Some(desktop_dark), None);
                looks.push((
                    format!("{name}, dark {desktop_dark}"),
                    ctx.global_style().visuals.clone(),
                ));
            }
        }
        for (name, visuals) in looks {
            let accent = visuals.selection.bg_fill;
            let (fill, stroke) = super::highlight_look(&visuals, true);
            assert_ne!(
                fill, accent,
                "{name}: the fill is a tint, not the full colour"
            );
            assert_ne!(fill, visuals.panel_fill, "{name}: the tint still shows");
            let outline_colours = [accent, visuals.strong_text_color()];
            assert!(
                outline_colours.contains(&stroke.color),
                "{name}: a strong outline"
            );
            assert!(stroke.width >= 1.0);
            let text = super::contrast(super::selected_text_colour(&visuals, true), fill);
            assert!(
                text >= 4.5,
                "{name}: text on the tint has a contrast of {text}"
            );
            let edge = super::contrast(stroke.color, visuals.panel_fill);
            assert!(
                edge >= 3.0,
                "{name}: the outline on the panel has a contrast of {edge}"
            );
        }
    }

    /// Another window's sort folder, written to the file meanwhile, shows in this window's sort
    /// manager once this window's own change is written, as it did when the window's thread
    /// wrote the file and took the folders it wrote.
    #[test]
    fn another_windows_sort_folders_show_after_a_change() {
        use crate::files::config::{sort_folders_changed, sort_folders_from, sort_folders_text};
        let dir =
            std::env::temp_dir().join(format!("glimt-test-sort-other-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        let (other, mine) = (dir.join("other"), dir.join("mine"));
        let file = crate::files::config::sort_folders_path().unwrap();
        let change = |add: Option<&std::path::Path>, remove: Option<&std::path::Path>| {
            let edit = |old: &[u8]| {
                let dirs = sort_folders_changed(sort_folders_from(old), add, remove);
                (sort_folders_text(&dirs), ())
            };
            crate::files::file_io::edit_shared(&file, edit).unwrap();
        };
        change(Some(&other), None);
        app.change_sort_folders(Some(&mine), None);
        let has_both = |a: &crate::App| {
            let shown = a.folder.sort_folders();
            shown.contains(&other) && shown.contains(&mine)
        };
        let shown = crate::support::test_support::run_background_until(&mut app, &ctx, has_both);
        crate::files::file_io::wait_for_queued_writes();
        change(None, Some(&other));
        change(None, Some(&mine));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(
            shown,
            "the other window's folder is not in the sort manager"
        );
    }

    /// A scroll to the shown image is made by every list of the frame after it was asked, the
    /// side panel and the grid both, and then it is done. One asked while a frame draws is made
    /// in that frame and in the next, so the lists drawn before it get it too.
    #[test]
    fn a_scroll_reaches_every_list_of_one_frame() {
        let mut panel = Panel::default();
        panel.start_frame(true);
        assert!(
            panel.scrolls_to_shown_image(),
            "the first frame scrolls to the first image"
        );
        panel.start_frame(true);
        assert!(!panel.scrolls_to_shown_image());
        panel.scroll_to_shown();
        assert!(panel.scrolls_to_shown_image());
        panel.start_frame(true);
        assert!(panel.scrolls_to_shown_image());
        panel.start_frame(true);
        assert!(!panel.scrolls_to_shown_image());
        // Frames without a list (the list hidden, full screen) keep the scroll for the first
        // frame that draws one again.
        panel.scroll_to_shown();
        panel.start_frame(false);
        panel.start_frame(false);
        assert_eq!(panel.grid_columns, 1);
        panel.start_frame(true);
        assert!(
            panel.scrolls_to_shown_image(),
            "the list scrolls once it is drawn again"
        );
        panel.start_frame(true);
        assert!(!panel.scrolls_to_shown_image());
    }

    /// G shows the grid in the image area and Enter an image from it. Esc goes back to the
    /// grid, G from there too, and a second G hides the grid. Esc without the grid keeps it off.
    #[test]
    fn the_image_area_grid_opens_and_goes_back() {
        let dir = std::env::temp_dir().join(format!("glimt-test-area-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        use crate::ui::actions::Action::{ImageAreaGrid, LeaveFullScreen};
        app.run(&ctx, LeaveFullScreen);
        assert!(!app.panel.is_area_grid_on());
        app.run(&ctx, ImageAreaGrid);
        assert!(app.panel.is_area_grid_shown());
        app.panel.open_from_grid();
        assert!(app.panel.is_area_grid_on() && !app.panel.is_area_grid_shown());
        app.run(&ctx, LeaveFullScreen);
        assert!(app.panel.is_area_grid_shown());
        app.panel.open_from_grid();
        app.run(&ctx, ImageAreaGrid);
        assert!(app.panel.is_area_grid_shown());
        app.run(&ctx, ImageAreaGrid);
        assert!(!app.panel.is_area_grid_on());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// With the grid in the image area (G) the status bar tells about the image shown now, and
    /// not about the panes of the last frame that drew the image area. It told about the image
    /// shown before G while the arrows moved on in the grid.
    #[test]
    fn the_status_bar_tells_about_the_shown_image_under_the_grid() {
        let id = std::process::id();
        let dir = std::env::temp_dir().join(format!("glimt-test-status-grid-{id}"));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.png", "b.png", "c.png", "d.png"] {
            image::RgbImage::new(4, 4).save(dir.join(name)).unwrap();
        }
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        let listed = |a: &crate::App| a.list.files().len() == 4;
        assert!(crate::support::test_support::run_background_until(
            &mut app, &ctx, listed
        ));
        let frame = |app: &mut crate::App| {
            drop(ctx.run_ui(Default::default(), |ui| app.frame_ui(ui)));
        };
        app.show_file(&ctx, 1);
        frame(&mut app);
        frame(&mut app);
        assert!(
            !app.status_bar.pane_images.images.is_empty(),
            "the image area drew no panes"
        );
        assert_eq!(app.image_in_status_bar().0, 1);
        app.run(&ctx, crate::ui::actions::Action::ImageAreaGrid);
        assert!(app.panel.is_area_grid_shown());
        app.show_file(&ctx, 3);
        frame(&mut app);
        frame(&mut app);
        let told = app.image_in_status_bar();
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(
            told.0, 3,
            "the status bar tells about another image than the shown one"
        );
    }

    /// A file taken out of the list after the image area was drawn moves the shown image to
    /// another place, and the status bar tells about it there. Before, it told about the file
    /// now at the pane's old place.
    #[test]
    fn the_status_bar_tells_about_the_shown_image_after_a_file_left_the_list() {
        let id = std::process::id();
        let dir = std::env::temp_dir().join(format!("glimt-test-status-removed-{id}"));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.png", "b.png", "c.png", "d.png"] {
            image::RgbImage::new(4, 4).save(dir.join(name)).unwrap();
        }
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        let listed = |a: &crate::App| a.list.files().len() == 4;
        assert!(crate::support::test_support::run_background_until(
            &mut app, &ctx, listed
        ));
        let frame = |app: &mut crate::App| {
            drop(ctx.run_ui(Default::default(), |ui| app.frame_ui(ui)));
        };
        app.show_file(&ctx, 2);
        frame(&mut app);
        frame(&mut app);
        assert!(
            !app.status_bar.pane_images.images.is_empty(),
            "the image area drew no panes"
        );
        assert_eq!(app.image_in_status_bar().0, 2);
        app.remove_indices(&ctx, &[0]);
        app.status_bar.start_frame();
        let told = app.image_in_status_bar().0;
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(app.list.shown(), 1);
        assert_eq!(
            told, 1,
            "the status bar tells about the file at the old place"
        );
    }

    /// A type unticked in the status bar's Types menu that empties the list leaves the files out
    /// once the bar is drawn, and the next frame draws the bar from the empty list. Before, the
    /// files went out in the middle of the bar, which went on with the count and the pane of the
    /// list before, and the window crashed on a place past the end of the list.
    #[test]
    fn unticking_every_shown_type_leaves_the_files_out_once_the_bar_is_drawn() {
        use crate::support::test_support::{click_at, middle_of, texts_drawn};
        let id = std::process::id();
        let dir = std::env::temp_dir().join(format!("glimt-test-types-off-{id}"));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.png", "b.png", "c.png", "d.png"] {
            image::RgbImage::new(4, 4).save(dir.join(name)).unwrap();
        }
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        let listed = |a: &crate::App| a.list.files().len() == 4;
        assert!(crate::support::test_support::run_background_until(
            &mut app, &ctx, listed
        ));
        let frame = |app: &mut crate::App, events| texts_drawn(&ctx, events, |ui| app.frame_ui(ui));
        app.show_file(&ctx, 3);
        frame(&mut app, Vec::new());
        let texts = frame(&mut app, Vec::new());
        assert!(
            !app.status_bar.pane_images.images.is_empty(),
            "the image area drew no panes"
        );
        assert_eq!(app.image_in_status_bar().0, 3);
        let texts = frame(&mut app, click_at(middle_of(&texts, "All types")));
        // The menu opens in the frame of the click, and is drawn in the next.
        let texts = [texts, frame(&mut app, Vec::new())].concat();
        frame(&mut app, click_at(middle_of(&texts, "Images")));
        frame(&mut app, Vec::new());
        let left = app.list.files().len();
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(left, 0, "the images were not left out");
    }

    /// With two jobs the status bar has no Stop but a list of them, in which each has its own. The
    /// list stays open until one job is left, whose Stop is then in the bar.
    /// Risk: a Stop meant for one job also ends the other (#427).
    #[test]
    fn a_stop_in_the_list_of_jobs_reaches_only_its_job() {
        use crate::files::file_ops::JobWrites::Copies;
        use crate::support::test_support::{app_on, click_at, middle_of, texts_drawn};
        use eframe::egui;
        let (mut app, ctx) = app_on(std::path::Path::new("/none"));
        let mut start = |activity: &'static str| {
            let job = app.start_job_of(activity, 3, Copies, Vec::new()).unwrap();
            let stop = job.offer_stop();
            (job, stop)
        };
        let (copying, exporting) = (start("Copying"), start("Exporting"));
        let frame =
            |app: &mut crate::App, events| texts_drawn(&ctx, events, |ui| app.status_bar(&ctx, ui));
        let is_drawn = |texts: &[(String, egui::Rect)], start: &str| {
            texts.iter().any(|(t, _)| t.starts_with(start))
        };
        frame(&mut app, Vec::new());
        let texts = frame(&mut app, Vec::new());
        assert!(!is_drawn(&texts, "Stop"), "{texts:?}");
        frame(&mut app, click_at(middle_of(&texts, "2 jobs")));
        // The list is measured in its first frame.
        frame(&mut app, Vec::new());
        let texts = frame(&mut app, Vec::new());
        // The Stop beside "Exporting", in the last row.
        let row = middle_of(&texts, "Exporting").y;
        let stop = |(t, r): &&(String, egui::Rect)| t == "Stop" && (r.center().y - row).abs() < 5.0;
        let stop = texts.iter().find(stop).unwrap().1.center();
        frame(&mut app, click_at(stop));
        assert!(exporting.0.was_stopped() && !copying.0.was_stopped());
        let texts = frame(&mut app, Vec::new());
        assert!(
            is_drawn(&texts, "Stopping…") && is_drawn(&texts, "Stop"),
            "{texts:?}"
        );
        // A click outside closes the list and stops nothing.
        frame(&mut app, click_at(egui::Pos2::ZERO));
        let texts = frame(&mut app, Vec::new());
        assert!(!is_drawn(&texts, "Exporting") && !copying.0.was_stopped());
        frame(&mut app, click_at(middle_of(&texts, "2 jobs")));
        // The Stop takes the place of the button while the mouse is pressed on it, and is not
        // clicked by the release.
        let (_, button) = texts.iter().find(|(t, _)| t.starts_with("2 jobs")).unwrap();
        let mut press = click_at(button.left_center() + egui::vec2(2.0, 0.0));
        let release = press.pop().unwrap();
        frame(&mut app, press);
        drop(exporting);
        app.file_operations.drop_ended_jobs();
        frame(&mut app, vec![release]);
        assert!(!copying.0.was_stopped());
        frame(&mut app, Vec::new());
        let texts = frame(&mut app, Vec::new());
        assert!(!is_drawn(&texts, "2 jobs") && !is_drawn(&texts, "Exporting"));
        frame(&mut app, click_at(middle_of(&texts, "Stop")));
        assert!(copying.0.was_stopped());
    }

    /// Without file names a cell of the grid is as wide, and shorter by the name's line, so more
    /// rows fit. The toggle turns them off and on again.
    #[test]
    fn a_cell_without_its_name_is_shorter() {
        let dir = std::env::temp_dir().join(format!("glimt-test-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        let named = app.cell();
        app.run(&ctx, crate::ui::actions::Action::GridNames);
        let bare = app.cell();
        assert_eq!(bare.x, named.x);
        assert_eq!(bare.y, app.thumb().y + 8.0);
        assert!(bare.y < named.y);
        app.run(&ctx, crate::ui::actions::Action::GridNames);
        assert_eq!(app.cell(), named);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A slideshow started from the grid in the image area shows the images, and Esc, which
    /// stops it, goes back to the grid.
    #[test]
    fn a_slideshow_from_the_grid_shows_the_images() {
        let dir = std::env::temp_dir().join(format!("glimt-test-area-show-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        use crate::ui::actions::Action::{ImageAreaGrid, LeaveFullScreen, Slideshow};
        app.run(&ctx, ImageAreaGrid);
        app.run(&ctx, Slideshow);
        assert!(app.panel.is_area_grid_on() && !app.panel.is_area_grid_shown());
        app.run(&ctx, LeaveFullScreen);
        assert!(app.panel.is_area_grid_shown() && !app.slideshow.is_running());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// With cells 100 high every 110, a band from 50 to 230 touches rows 0, 1 and 2. One in the
    /// gap from 101 to 109 touches none, and one above the grid none.
    #[test]
    fn finds_the_cells_a_rectangle_touches() {
        use super::places_overlapped;
        assert_eq!(places_overlapped(50.0, 230.0, 110.0, 100.0), 0..3);
        assert_eq!(places_overlapped(101.0, 109.0, 110.0, 100.0), 1..1);
        assert_eq!(places_overlapped(-80.0, -10.0, 110.0, 100.0), 0..0);
    }

    /// Thumbnails are kept by rows of the list as shown. With search matches spread over a
    /// large folder, that is a few hundred names, not the whole folder.
    #[test]
    fn keeps_thumbnails_near_the_rows() {
        use std::ffi::OsString;
        let files: Vec<OsString> = (0..100_000)
            .map(|i| OsString::from(i.to_string()))
            .collect();
        let matches = [12, 99_000, 50_000, 7, 80_000];
        let keep = super::thumbs_to_keep(&files, Some(&matches), 0..2, 6);
        let mut names: Vec<_> = keep.into_iter().map(|n| n.to_str().unwrap()).collect();
        names.sort();
        assert_eq!(names, ["12", "50000", "7", "99000"]);
        assert_eq!(
            super::thumbs_to_keep(&files, None, 500..510, 600).len(),
            410
        );
    }

    /// A thumbnail forgotten while a worker makes it is dropped when it comes, because it
    /// shows the old contents, also when the answer to the new request comes first.
    #[test]
    fn a_thumbnail_forgotten_while_made_is_stale() {
        let ctx = eframe::egui::Context::default();
        let mut thumbs =
            super::Thumbs::new(&ctx, 0, (&Default::default(), &Default::default()), false);
        let name = std::ffi::OsStr::new("a.jpg");
        thumbs.ask(name, "a.jpg".into(), std::path::Path::new("/"), None);
        let old = thumbs.last_request_number;
        thumbs.forget(name);
        thumbs.ask(name, "a.jpg".into(), std::path::Path::new("/"), None);
        let new = thumbs.last_request_number;
        assert!(
            thumbs.answered(name, new).is_some(),
            "the new answer is dropped"
        );
        assert!(
            thumbs.answered(name, old).is_none(),
            "the old answer is shown after the new one"
        );
        // In the other order, the old answer neither shows nor ends the new request.
        thumbs.forget(name);
        thumbs.ask(name, "a.jpg".into(), std::path::Path::new("/"), None);
        assert!(thumbs.answered(name, new).is_none());
        assert!(thumbs.answered(name, thumbs.last_request_number).is_some());
    }

    /// A thumbnail made of the file that a name held is not shown once another file has taken
    /// the name, and the new file's is asked for, once. Another window's Rename Many that swapped
    /// two names left each name with the other photo's thumbnail.
    #[test]
    fn a_thumbnail_of_a_file_whose_name_another_took_is_made_again() {
        let ctx = eframe::egui::Context::default();
        let mut thumbs =
            super::Thumbs::new(&ctx, 0, (&Default::default(), &Default::default()), false);
        let name = std::ffi::OsStr::new("a.jpg");
        let (first, second) = (std::num::NonZeroU64::new(1), std::num::NonZeroU64::new(2));
        thumbs.ask(name, "a.jpg".into(), std::path::Path::new("/"), first);
        let identity = thumbs.answered(name, thumbs.last_request_number).unwrap();
        let image = eframe::egui::ColorImage::new([1, 1], vec![eframe::egui::Color32::RED]);
        let texture = ctx.load_texture("t", image, Default::default());
        thumbs
            .textures
            .insert(name.into(), (identity, Some(texture)));
        assert!(thumbs.thumbnail_of(name, first).is_some());
        // An identity not known, as after Glimt's own write, takes it for the same file.
        assert!(thumbs.thumbnail_of(name, None).is_some());
        assert!(thumbs.thumbnail_of(name, second).is_none());
        thumbs.ask(name, "a.jpg".into(), std::path::Path::new("/"), second);
        let asked = thumbs.last_request_number;
        thumbs.ask(name, "a.jpg".into(), std::path::Path::new("/"), second);
        assert_eq!(thumbs.last_request_number, asked, "asked for twice");
    }

    /// A file's size and date are looked at in the background, for its row and the status bar,
    /// and come with the next frames. Before, each row on screen and each image shown waited
    /// for a stat in the window's thread, which a share that stopped answering held for ever.
    #[test]
    fn sizes_and_dates_come_from_the_background() {
        use crate::support::test_support::{app_on, run_background_until};
        let dir = std::env::temp_dir().join(format!("glimt-test-details-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        image::RgbImage::new(4, 4).save(dir.join("a.png")).unwrap();
        let size = std::fs::metadata(dir.join("a.png")).unwrap().len();
        let (mut app, ctx) = app_on(&dir);
        assert_eq!(app.file_details(0), None);
        let known = |a: &crate::App| a.list.sizes_and_dates().values().any(Option::is_some);
        assert!(run_background_until(&mut app, &ctx, known));
        assert_eq!(app.file_details(0).map(|d| d.0), Some(size));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The thread that looks at sizes and dates answers the newest question first, and drops
    /// those older than the newest `SIZES_AND_DATES_WAITING`, which are about rows scrolled
    /// past. Before, it answered every question in order, so on a slow share the rows on
    /// screen waited behind every row scrolled past.
    #[test]
    fn sizes_and_dates_answer_the_newest_first() {
        use super::{SIZES_AND_DATES_WAITING, answer_sizes_and_dates};
        use std::ffi::OsString;
        let (asked, questions) = std::sync::mpsc::channel();
        let (found, answers) = std::sync::mpsc::channel();
        let count = SIZES_AND_DATES_WAITING + 100;
        for k in 0..count {
            let name = OsString::from(k.to_string());
            asked.send((name, std::env::temp_dir())).unwrap();
        }
        drop(asked);
        let gate = crate::model::listing::ReadsFirst::for_files_anywhere(&Default::default());
        answer_sizes_and_dates(&questions, &found, &eframe::egui::Context::default(), gate);
        drop(found);
        let answers: Vec<_> = answers.into_iter().collect();
        assert_eq!(answers.len(), count);
        let dropped: Vec<_> = (answers.iter()).take_while(|a| a.2.is_none()).collect();
        assert_eq!(dropped.len(), 100);
        assert_eq!(dropped[0].0, "0");
        assert_eq!(answers[100].0, OsString::from((count - 1).to_string()));
        assert!(answers[100..].iter().all(|a| a.2.is_some()));
    }

    /// A file whose look fails is answered as unknown, so its row stays blank and is asked again.
    /// Before, it was answered as 0 bytes of 1970, which the row and the status bar kept showing
    /// until the folder was read again.
    #[test]
    fn a_failed_look_is_no_size_and_no_date() {
        use super::answer_sizes_and_dates;
        let (asked, questions) = std::sync::mpsc::channel();
        let (found, answers) = std::sync::mpsc::channel();
        let gone = std::env::temp_dir().join(format!("glimt-test-no-size-{}", std::process::id()));
        asked.send(("gone".into(), gone)).unwrap();
        drop(asked);
        let gate = crate::model::listing::ReadsFirst::for_files_anywhere(&Default::default());
        answer_sizes_and_dates(&questions, &found, &eframe::egui::Context::default(), gate);
        drop(found);
        let answers: Vec<_> = answers.into_iter().collect();
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0].2, None);
    }

    /// A random slideshow asks between two slides only for the frames of its timer and of the
    /// decodes that come in, in every layout: one pane, two and four panes together or one at
    /// a time, and Compare. Only a few of its frames ask for the next one at once. The frames
    /// run on a clock of the test's own, which goes on by the time each frame asks to wait, so
    /// the test needs no real seconds. The slides are counted only once the window is settled:
    /// the thumbnails, the sizes and the decodes that the folder started are in, as nothing
    /// waits for them and their answers would otherwise fall into a slide by timing. A thread
    /// that wakes the window, as a slide's decode does when it is done, makes egui ask for that
    /// frame and the next one at once, and the frame that takes its answer may ask for one
    /// more. Those frames are left out of the count, because under load the answers come in
    /// one at a time over many frames, and they once added up to 13. The wakes in a slide are
    /// then bounded by that slide's decodes and preloads, at most four panes and their
    /// neighbours: at most 4 were measured, and the limit is 8. All the frames asked for at
    /// once, those after a wake among them, are at most the 12 of the slide's own and three
    /// for each wake, so their limit is 12 + 3 × 8 = 36, and at most 8 were measured. So a
    /// repaint loop that a thread drives is caught, and so is the spring below, about 48
    /// frames, however the wakes fall. Before, the file list scrolled to an image in its last
    /// rows past the end of its content, and egui sprang it back over about a second of
    /// frames, each one asked for at once. Without a vertical sync the window then drew as
    /// fast as it could, 576 ticks in 3 s in the release tests.
    #[test]
    fn a_slideshow_asks_only_for_the_frames_it_needs() {
        use eframe::egui;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::{Duration, Instant};
        let dir = std::env::temp_dir().join(format!(
            "glimt-test-slideshow-frames-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mut names: Vec<String> = (1..7).map(|i| format!("alpha{i}.png")).collect();
        names.push("omega.png".into());
        for name in &names {
            image::RgbImage::new(4, 4).save(dir.join(name)).unwrap();
        }
        let last = names.len() - 1;
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
        let frame_time = Duration::from_secs_f64(1.0 / 60.0);
        for (layout, one_pane_at_a_time, comparing) in [
            ("1", false, false),
            ("1", false, true),
            ("2x1", false, false),
            ("2x1", true, false),
            ("2x2", false, false),
            ("2x2", true, false),
        ] {
            let case =
                format!("{layout}, one pane at a time {one_pane_at_a_time}, Compare {comparing}");
            let (mut app, ctx) = crate::support::test_support::app_on(&dir);
            app.config.layout = layout.into();
            app.config.slideshow_one_image_at_a_time = match one_pane_at_a_time {
                true => layout.into(),
                false => String::new(),
            };
            app.config.slideshow_random = true;
            app.config.slideshow_repeat = true;
            app.config.slideshow_delay = 1;
            app.config.slideshow_fade = 0;
            app.is_comparing = comparing;
            // The picks are the same in every run. In 2x2 one pane at a time the first pane
            // changes only every fourth slide, so with a new seed in each run the last image
            // missed it for all 300 slides now and then (#330), as with seed 88769. With this
            // seed it comes there twice within 33 slides in every layout.
            app.slideshow.seed_random_order(7);
            // The work that the folder started and nobody waits for, the thumbnails and the
            // sizes, is in before the slides are counted, so that none of its answers can wake
            // the window in a counted slide. So are the decodes of the images shown, and the
            // threads that every window starts for the desktop's look and the theme files
            // (#309).
            let is_settled = |app: &crate::App| {
                app.desktop_settings.is_answered()
                    && app.list.decodes_pending().is_empty()
                    && !app.thumbs.is_making_any()
                    && app.list.sizes_and_dates().values().all(Option::is_some)
                    && app.status_bar.folder_total().is_some()
            };
            let (mut clock, settling) = (0.0, Instant::now());
            while !is_settled(&app) {
                assert!(
                    settling.elapsed() < Duration::from_secs(30),
                    "the folder's work was not answered: {case}"
                );
                let input = egui::RawInput {
                    time: Some(clock),
                    screen_rect: Some(screen),
                    ..Default::default()
                };
                let _ = ctx.run_ui(input, |ui| app.frame_ui(ui));
                std::thread::sleep(Duration::from_millis(10));
                clock += frame_time.as_secs_f64();
            }
            // A thread that asks for a frame, as a decode or a thumbnail does when it is done,
            // wakes the window. The frame's own requests come from this thread and are no wake.
            let wakes = Arc::new(AtomicUsize::new(0));
            let counted = Arc::clone(&wakes);
            let this_thread = std::thread::current().id();
            ctx.set_request_repaint_callback(move |_| {
                if std::thread::current().id() != this_thread {
                    counted.fetch_add(1, Ordering::Relaxed);
                }
            });
            app.start_slideshow(&ctx);
            let on_screen = |app: &crate::App| {
                let mut all = vec![app.list.shown()];
                all.extend(app.images_in_other_panes());
                all
            };
            let mut before = on_screen(&app);
            let (mut slides, mut at_once, mut most, mut last_shown) = (0, 0, 0, 0);
            let (mut frame, mut last_woken_frame, mut wakes_seen) = (0, None, 0);
            // The frames at once, those after a wake among them, and the wakes, in a slide.
            let (mut at_once_with_wakes, mut most_with_wakes) = (0, 0);
            let (mut wakes_before_slide, mut most_wakes) = (0, 0);
            while last_shown < 2 && slides < 300 {
                let input = egui::RawInput {
                    time: Some(clock),
                    screen_rect: Some(screen),
                    ..Default::default()
                };
                let out = ctx.run_ui(input, |ui| app.frame_ui(ui));
                // A thread woke the window while the test waited for this frame, or during it.
                if wakes.load(Ordering::Relaxed) != wakes_seen {
                    (last_woken_frame, wakes_seen) = (Some(frame), wakes.load(Ordering::Relaxed));
                }
                let delay = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
                assert!(delay < Duration::MAX, "no next frame asked for: {case}");
                let follows_a_wake = last_woken_frame.is_some_and(|woken| frame <= woken + 2);
                at_once += usize::from(delay.is_zero() && !follows_a_wake);
                at_once_with_wakes += usize::from(delay.is_zero());
                frame += 1;
                // A frame asked for later comes then, unless a thread wakes the window first.
                let mut passed = delay.max(frame_time);
                let waited = Instant::now();
                while passed > frame_time && waited.elapsed() < Duration::from_millis(10) {
                    if wakes.load(Ordering::Relaxed) != wakes_seen {
                        passed = frame_time;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                clock += passed.as_secs_f64();
                app.slideshow.let_time_pass(passed);
                let now = on_screen(&app);
                if now != before {
                    slides += 1;
                    let wakes_now = wakes.load(Ordering::Relaxed);
                    // The first two slides are left out, because in them the file list scrolls
                    // to the first image shown, over about ten frames, each one asked for at
                    // once.
                    if slides > 2 {
                        most = most.max(at_once);
                        most_with_wakes = most_with_wakes.max(at_once_with_wakes);
                        most_wakes = most_wakes.max(wakes_now - wakes_before_slide);
                        if now[0] == last && before[0] != last {
                            last_shown += 1;
                        }
                    }
                    (before, at_once, at_once_with_wakes) = (now, 0, 0);
                    wakes_before_slide = wakes_now;
                }
            }
            assert_eq!(last_shown, 2, "the last image was not shown: {case}");
            assert!(
                most <= 12,
                "{most} frames asked for at once in a slide: {case}"
            );
            // The threads answer only the slide's own decodes and preloads, as the folder's
            // other work was in before the count, so a thread that wakes the window every frame
            // fails here.
            let most_wakes_allowed = 8;
            assert!(
                most_wakes <= most_wakes_allowed,
                "{most_wakes} wakes from other threads in a slide: {case}"
            );
            // Each wake leaves out at most three frames, so this follows from the two limits
            // above.
            assert!(
                most_with_wakes <= 12 + 3 * most_wakes_allowed,
                "{most_with_wakes} frames asked for at once in a slide, those after a wake \
                 among them: {case}"
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
