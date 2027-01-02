//! Opening a folder, a collection or several folders, listing them, and following changes.

use crate::files::config::Config;
use crate::files::config::sort_folders_from;
use crate::files::config::sort_folders_path;
use crate::files::external::Mounted;
use crate::files::external::{Login, gio_mount};
use crate::files::file_io::{ListIsOld, Look, is_another_file, look_through};
use crate::model::list::{Carry, List, LoadedImage};
use crate::model::listing::{
    FolderState, FoldersRead, ListedName, ListingCounter, ListingProgress, NameHashes, ReadWhole,
    Rows, SortKey, Types, Unread, is_listed, walk,
};
use crate::model::listing_thread::{
    FoldersReadAgain, Listed, ListedRows, Listing, ListingNumber, ListingReads, NothingFound,
    PartsFrom, TreeKnown, TreeNames, TreePart, WhatWasListed,
};
use crate::model::saved_list;
use crate::model::saved_list::{ListKey, SaveTicket, SavedListUse, SavesStopped};
use crate::support::format::{NOT_COUNTED_ON_A_SHARE, ShownText, escaped_name};
use crate::support::lang::tr;
use crate::support::notice::Failure;
use crate::support::threads::{self, Busy, ShownBy, Unwaited};
use crate::support::threads::{KeptAnswerSender, Receiving, Took};
use crate::ui::actions::Action;
use crate::ui::menus::DrawShown;
use crate::ui::menus::{scroll_menu, with_icon};
use crate::viewer::view::Viewing;
use crate::{files::config, files::external, model::collections, model::listing, tf, ui::theme};
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// How many of a tree's subfolders the folder watcher looks at each second, besides the open
/// folders: a tree of 10,000 takes ten seconds, not 10,000 stats every second.
const SUBFOLDERS_A_SECOND: usize = 1_000;

/// How long those looks may take in each second on a share. A share such as gvfsd-smb serves its
/// calls one at a time, so the image the window waits for has the rest of its time.
const SHARE_LOOKS_A_SECOND: Duration = Duration::from_millis(100);

/// How many times as long as the last listing took the window rests before a change lists the
/// folder again. A sync client that writes into a tree of 500,000 files every second then has it
/// read at most a fifth of the time, while a small folder is read again at once.
pub(crate) const REST_AFTER_LISTING: u32 = 4;

/// How long a look-up runs before a notice says that the place is still opening.
const STILL_OPENING_AFTER: std::time::Duration = std::time::Duration::from_secs(3);

/// It numbers each `Folder`. A window has one, and tests make many in one process.
static FOLDERS_MADE: AtomicUsize = AtomicUsize::new(0);

/// What is open (a folder, a collection or several folders), its listing in the background, the way
/// back and forward, and the folders sorted into.
pub(crate) struct Folder {
    /// Its changes to a plain list are kept by it (`collections::keep_window_list_of`).
    number: usize,
    dir: PathBuf,
    subdirs: Vec<PathBuf>,
    /// In the toolbar, as typed.
    path_text: String,
    /// The type of the file opened directly, listed even when the Types menu leaves it out.
    opened_type: Types,
    /// The list holds the images of the subfolders too.
    recursive: bool,
    /// View → Include Subfolders This Session. It starts as the setting says and is not saved.
    subfolders_this_session: bool,
    /// The open collection's file. The list is then its images, with `dir` "/" and the paths
    /// without their leading "/" as names, so `path()` works unchanged.
    collection: Option<PathBuf>,
    /// The collection's next listing is sorted, and saved in that order.
    sort_collection: bool,
    /// Several folders shown as one list. The names are relative to /, as in a collection.
    folders: Vec<PathBuf>,
    /// Chosen in a folder's menu, and opened after the frame.
    together: Option<Vec<PathBuf>>,
    /// The paths asked to be opened, looked up in the background before anything changes: a share
    /// that stopped answering holds only that thread, not the window.
    looking_up: Receiving<(Opening, Found)>,
    /// When the look-up started, and its path, until the notice that it is still opening has been
    /// given.
    looking_up_since: Option<(Instant, PathBuf)>,
    /// Taken away when the look-up answers or another one replaces it.
    still_opening_notice: Option<ShownText>,
    /// What Remember Last Folder keeps while the place shown cannot be kept: the place remembered
    /// at the start, until the first look-up answers, or the one shown before several folders were
    /// shown together.
    place_before: Option<PathBuf>,
    listing_rx: Receiving<Listed>,
    /// For the status bar, made with the listing's own counter. `None` for a collection's listing,
    /// which reads no folder.
    listing_progress: Option<ListingProgress>,
    /// The parts left out of a listing that have been told since the place was opened or F5 read it
    /// again.
    told_left_out: HashSet<PathBuf>,
    /// The list's version when the listing that runs started. A collection's listing works from the
    /// list as it was then.
    listing_version: usize,
    /// Sent before the tree is read, which may take long.
    subdirs_rx: Receiving<Vec<PathBuf>>,
    /// The images of the tree found so far, as it is read.
    part_rx: Receiving<TreePart>,
    /// The saved list of the folder just opened (`saved_list`).
    saved_rx: Receiving<Rows>,
    /// How long the window took to take the last part, in microseconds. The listing thread waits
    /// for four times as long before it sends the next.
    part_taken_in: Arc<AtomicU64>,
    /// The next listing is of a folder just opened or of its tree just asked for, which keeps no
    /// order of the list before it (`listing::kept_order`).
    lists_tree_in_parts: bool,
    /// The listing of a folder just opened does too. Every listing of a tree does
    /// (`source_rules::every_listing_of_a_tree_sends_parts`).
    listing_sends_parts: bool,
    /// What the list shown was read and sorted as, and whether it was read whole.
    listed_as: Option<(ListedAs, ListRead)>,
    /// The types shown when the listing that runs started, by which it tells the rows it sends from
    /// the files not shown.
    listing_shows: Types,
    /// A type was ticked, or a listing brought files as not shown that are shown now
    /// (`App::show_types_ticked`).
    has_types_to_show: bool,
    /// The files of the types just ticked, sorted.
    ticked_rx: Receiving<Ticked>,
    /// Ends its looks at files, whose answer is then not taken.
    ticked_stop: Arc<AtomicBool>,
    /// The last listing failed, so the list is not of what the folder holds.
    could_not_be_read: bool,
    /// The list's own rows put in the order chosen in the Sort menu (`App::sort_changed`), and the
    /// list's version when they were taken.
    resorted_rx: Receiving<Rows>,
    resorted_version: usize,
    /// The image that the first part of a tree showed by itself. The whole list then goes to its
    /// first image instead.
    first_part_shown: Option<OsString>,
    /// The list is a part of the tree being read, so the next part, and the whole list after the
    /// parts, carry the sizes and dates over.
    list_is_a_part: bool,
    /// Set to stop the listing of the tree before, when another one starts.
    listing_stop: Arc<AtomicBool>,
    /// The folder changed while a listing was running.
    relist_when_done: bool,
    /// The watcher saw a change, which is read once the window has rested from the last listing
    /// (`rest_of_the_change`).
    change_waits: bool,
    /// Since the last listing began, by the watcher and by the operations here.
    changes_seen: ChangesSeen,
    listings_started: ListingNumber,
    /// The last listing taken.
    last_listed: ListingNumber,
    /// Something other than the watcher asked for the folder (`relist_later`), so it is read whole.
    relist_whole: bool,
    /// Refresh was asked for, and no whole listing has come since, so what is saved of the folders
    /// is not used.
    reads_anew: bool,
    /// Whether the tree was read whole before the listing that runs. The parts clear `listed_as`,
    /// so it is taken when the listing starts.
    tree_read_before: ListRead,
    /// What the last listing could not read: folders, and entries that could not be looked at, or
    /// their folder when they were many. All but such a folder are not watched, so a listing of
    /// some of the tree's folders tries them again too.
    left_out: Vec<PathBuf>,
    /// What a listing of some of the tree's folders goes by.
    tree_names: TreeNames,
    /// How long the last listing took when it found that the whole tree has to be read, until that
    /// listing starts.
    took_for_nothing: Duration,
    /// The folders that the watcher watches, as the last listings read them.
    watched: FoldersRead,
    rest_until: Instant,
    /// Each new watcher counts it up, which ends the old thread.
    watcher_generation: Arc<AtomicUsize>,
    /// The watcher sends the folders it saw change.
    changed_tx: mpsc::Sender<Vec<PathBuf>>,
    changed_rx: mpsc::Receiver<Vec<PathBuf>>,
    /// File → Open Recent, newest first.
    recent: Vec<PathBuf>,
    /// Go → Back and Forward. Each is the file shown, or the folder if it had no images.
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    /// A network location being mounted. It answers with its local path, or with why it failed.
    mounting_rx: Receiving<(Mounted, Login)>,
    /// The login dialog for a network share that needs one.
    login: Option<Login>,
    /// The sort manager's, kept in `$XDG_CONFIG_HOME/glimt/sort-folders`.
    sort_folders: Vec<PathBuf>,
    saved_collections: crate::model::collections::SavedCollections,
    /// The sort manager's folders as their file has them once this window's last change is written,
    /// with what other windows wrote.
    sort_folders_written: Receiving<Vec<PathBuf>>,
    /// Raised by a write that found another file at a name this window's list showed
    /// (`ListedFile::check`). Each file the window picks carries it.
    list_is_old: ListIsOld,
    /// A save of a saved list failed, and this window saves none until the setting is turned on
    /// again.
    saves_stopped: SavesStopped,
}

impl Folder {
    /// `recent` and `sort_folders` are as `main` read them, and `remembered` is the last folder
    /// kept from the window before.
    pub(crate) fn new(
        remembered: Option<PathBuf>,
        recent: Vec<PathBuf>,
        sort_folders: Vec<PathBuf>,
    ) -> Self {
        let (changed_tx, changed_rx) = mpsc::channel();
        Folder {
            number: FOLDERS_MADE.fetch_add(1, Ordering::Relaxed),
            dir: PathBuf::new(),
            subdirs: Vec::new(),
            path_text: String::new(),
            opened_type: Types::NONE,
            recursive: false,
            subfolders_this_session: false,
            collection: None,
            sort_collection: false,
            folders: Vec::new(),
            together: None,
            looking_up: Receiving::none(),
            looking_up_since: None,
            still_opening_notice: None,
            place_before: remembered,
            listing_rx: Receiving::none(),
            listing_progress: None,
            told_left_out: HashSet::new(),
            listing_version: 0,
            subdirs_rx: Receiving::none(),
            part_rx: Receiving::none(),
            saved_rx: Receiving::none(),
            part_taken_in: Arc::default(),
            lists_tree_in_parts: false,
            listing_sends_parts: false,
            listed_as: None,
            listing_shows: Types::NONE,
            has_types_to_show: false,
            ticked_rx: Receiving::none(),
            ticked_stop: Arc::default(),
            could_not_be_read: false,
            resorted_rx: Receiving::none(),
            resorted_version: 0,
            first_part_shown: None,
            list_is_a_part: false,
            listing_stop: Arc::default(),
            relist_when_done: false,
            change_waits: false,
            changes_seen: ChangesSeen::default(),
            listings_started: 0,
            last_listed: 0,
            relist_whole: false,
            reads_anew: false,
            tree_read_before: ListRead::PartsLeftOut,
            left_out: Vec::new(),
            tree_names: TreeNames::default(),
            took_for_nothing: Duration::ZERO,
            watched: Vec::new(),
            rest_until: Instant::now(),
            watcher_generation: Arc::new(AtomicUsize::new(0)),
            changed_tx,
            changed_rx,
            recent,
            back: Vec::new(),
            forward: Vec::new(),
            mounting_rx: Receiving::none(),
            login: None,
            sort_folders,
            saved_collections: Default::default(),
            sort_folders_written: Receiving::none(),
            list_is_old: ListIsOld::default(),
            saves_stopped: SavesStopped::default(),
        }
    }

    pub(crate) fn list_is_old(&self) -> &ListIsOld {
        &self.list_is_old
    }

    /// Whether a write found, since this was last asked, that another file has taken a name this
    /// window's list showed. The next listing then reads every folder, as what was saved of one may
    /// hold the file that is gone.
    pub(crate) fn take_list_is_old(&mut self) -> bool {
        let is_old = self.list_is_old.take();
        self.reads_anew |= is_old;
        is_old
    }

    pub(crate) fn saves_stopped(&self) -> &SavesStopped {
        &self.saves_stopped
    }

    pub(crate) fn saved_collections(&mut self) -> &mut crate::model::collections::SavedCollections {
        &mut self.saved_collections
    }

    /// "/" for a collection or several folders, whose names are relative to it.
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// The folders shown together, or else `dir`, which for a collection is "/".
    pub(crate) fn places(&self) -> Vec<PathBuf> {
        match self.folders.is_empty() {
            true => vec![self.dir.clone()],
            false => self.folders.clone(),
        }
    }

    /// What Remember Last Folder keeps: the collection or the one folder shown, and otherwise the
    /// place kept before. The "/" of several folders shown together is never kept, and neither is
    /// the empty folder before the first look-up answers.
    pub(crate) fn place_to_remember(&self) -> Option<&Path> {
        if let Some(file) = &self.collection {
            return Some(file);
        }
        match self.folders.is_empty() && !self.dir.as_os_str().is_empty() {
            true => Some(&self.dir),
            false => self.place_before.as_deref(),
        }
    }

    pub(crate) fn collection(&self) -> Option<&Path> {
        self.collection.as_deref()
    }

    pub(crate) fn collection_renamed(&mut self, new: PathBuf) {
        self.collection = Some(new);
    }

    pub(crate) fn recursive(&self) -> bool {
        self.recursive
    }

    /// Whether the list walks the trees of `places`, so that a share mounted below one of them is
    /// read too. The "/" of a collection is no tree walked: asked about the mounts below it, it
    /// would see every mount on the system.
    pub(crate) fn walks_subfolders(&self) -> bool {
        self.recursive && self.collection.is_none()
    }

    /// Whether files put in `folder` join the list: it is one of the places, or below one while
    /// their trees are walked. Both paths are real, as `listing::walk` lists a folder reached
    /// through a link only when its real path is inside.
    pub(crate) fn takes_files_put_in(&self, folder: &Path) -> bool {
        self.takes_files_put_in_any([folder])
    }

    pub(crate) fn takes_files_put_in_any(
        &self,
        folders: impl IntoIterator<Item = impl AsRef<Path>>,
    ) -> bool {
        let (places, walks) = (self.places(), self.walks_subfolders());
        folders.into_iter().any(|folder| {
            let folder = folder.as_ref();
            (places.iter()).any(|place| folder == place || (walks && folder.starts_with(place)))
        })
    }

    /// From the next listing on.
    pub(crate) fn set_recursive(&mut self, on: bool) {
        self.recursive = on;
    }

    pub(crate) fn subfolders_this_session(&self) -> bool {
        self.subfolders_this_session
    }

    pub(crate) fn include_subfolders(&mut self, on: bool) {
        self.subfolders_this_session = on;
        self.recursive = on;
        self.lists_tree_in_parts = on;
    }

    /// Empty when one folder or a collection is open.
    pub(crate) fn folders(&self) -> &[PathBuf] {
        &self.folders
    }

    /// Of the open folder, for the folder list.
    pub(crate) fn subdirs(&self) -> &[PathBuf] {
        &self.subdirs
    }

    /// It was moved to the trash.
    pub(crate) fn forget_subdir(&mut self, dir: &Path) {
        self.subdirs.retain(|d| d != dir);
    }

    /// The folders shown together, and the collection's own file, follow the folder `old`, renamed
    /// to `new`.
    pub(crate) fn follow_rename(&mut self, old: &Path, new: &Path) {
        for folder in &mut self.folders {
            if let Ok(rest) = folder.strip_prefix(old) {
                *folder = new.join(rest);
            }
        }
        if let Some(file) = &mut self.collection
            && let Ok(rest) = file.strip_prefix(old)
        {
            *file = new.join(rest);
        }
    }

    /// The open folder's new place when it was `old` or inside it, and `None` otherwise.
    pub(crate) fn dir_renamed(&mut self, old: &Path, new: &Path) -> Option<PathBuf> {
        let rest = self.dir.strip_prefix(old).ok()?;
        self.dir = new.join(rest);
        Some(self.dir.clone())
    }

    /// Those it sorted are still to show.
    fn stop_sorting_ticked(&mut self) {
        self.ticked_stop.store(true, Ordering::Relaxed);
        self.has_types_to_show |= self.ticked_rx.is_some();
        self.ticked_rx.clear();
    }

    /// Also while the place to open is looked up before it is read.
    pub(crate) fn is_listing(&self) -> bool {
        self.listing_rx.is_some()
            || self.looking_up.is_some()
            || self.resorted_rx.is_some()
            || self.ticked_rx.is_some()
    }

    pub(crate) fn could_not_be_read(&self) -> bool {
        self.could_not_be_read
    }

    /// Whether or not it was read whole.
    fn listed_as(&self) -> Option<&ListedAs> {
        self.listed_as.as_ref().map(|(listed, _)| listed)
    }

    /// How many folders the listing that runs has opened, and how many images it found in them.
    /// `None` while no listing of folders runs.
    pub(crate) fn listing_counts(&self) -> Option<(usize, usize)> {
        let progress = self.listing_progress.as_ref()?;
        (self.listing_rx.is_some() && self.looking_up.is_none())
            .then(|| progress.folders_and_images())
    }

    /// An image was shown since, or the slideshow stopped, so a whole list that comes later keeps
    /// the image shown and does not go to its first.
    pub(crate) fn forget_image_shown_by_itself(&mut self) {
        self.first_part_shown = None;
    }

    /// Whether `name` is an image of the folder shown, or of the folders shown together, and not of
    /// a subfolder. The names of several folders are their paths without the leading "/", so a name
    /// of the folder itself is no name without "/" there.
    pub(crate) fn holds_as_its_own(&self, name: &OsString) -> bool {
        if self.collection.is_some() {
            return true;
        }
        let parent = Path::new(name).parent().unwrap_or(Path::new(""));
        match self.folders.is_empty() {
            true => parent.as_os_str().is_empty(),
            false => (self.folders.iter()).any(|d| d.strip_prefix("/").unwrap_or(d) == parent),
        }
    }

    pub(crate) fn reads_tree_in_parts(&self) -> bool {
        self.listing_rx.is_some() && self.listing_sends_parts && self.recursive
    }

    /// Waits up to five seconds for the next part, and takes its names. The whole list stays in its
    /// channel.
    #[cfg(test)]
    pub(crate) fn wait_for_part(&mut self) -> Option<Vec<ListedName>> {
        (0..250).find_map(|_| match self.part_rx.next() {
            Took::Answer(part) => Some(part.rows.listed_names()),
            _ => {
                std::thread::sleep(std::time::Duration::from_millis(20));
                None
            }
        })
    }

    /// The window then still shows the list from before.
    fn is_looking_up(&self) -> bool {
        self.looking_up.is_some()
    }

    /// Being looked up or mounted, so that the window still shows the list from before.
    pub(crate) fn is_opening(&self) -> bool {
        self.is_looking_up() || self.is_mounting()
    }

    pub(crate) fn is_mounting(&self) -> bool {
        self.mounting_rx.is_some()
    }

    pub(crate) fn take_mounted(&mut self) -> Took<(Mounted, Login)> {
        self.mounting_rx.take()
    }

    /// Once the listing that runs is done, or at once when none runs.
    pub(crate) fn relist_later(&mut self) {
        self.relist_when_done = true;
        self.relist_whole = true;
    }

    /// Has what `reads` says read again, once the listing that runs is done. Of a tree, only those
    /// folders are read, and one that no place shown holds is left out. A collection's images lie
    /// anywhere, so it is read whole. Returns the number of the listing that reads them, `None`
    /// when nothing is to be read.
    pub(crate) fn read_again(&mut self, reads: ListingReads) -> Option<ListingNumber> {
        match reads {
            ListingReads::Folders(folders) if self.collection.is_none() => {
                let shown: Vec<PathBuf> = (folders.into_iter())
                    .filter(|folder| self.takes_files_put_in(folder))
                    .collect();
                if shown.is_empty() {
                    return None;
                }
                shown
                    .into_iter()
                    .for_each(|f| self.changes_seen.reads.add(f));
                self.relist_when_done = true;
            }
            ListingReads::Folders(folders) if folders.is_empty() => return None,
            _ => self.relist_later(),
        }
        Some(self.listings_started + 1)
    }

    /// A later number means that the list was read again since.
    pub(crate) fn last_listed(&self) -> ListingNumber {
        self.last_listed
    }

    /// Notes, when `changed`, that the watcher saw the folder change. Returns how long the change
    /// still waits for the rest after the last listing, zero when it is over, and `None` when no
    /// change waits for it.
    pub(crate) fn rest_of_the_change(&mut self, changed: bool) -> Option<std::time::Duration> {
        self.change_waits |= changed;
        // A listing that runs sets a new rest when it is done.
        if !self.change_waits || self.listing_rx.is_some() {
            return None;
        }
        Some(self.rest_until.saturating_duration_since(threads::now()))
    }

    pub(crate) fn read_the_changes(&mut self) {
        self.change_waits = false;
        self.relist_when_done = true;
    }

    pub(crate) fn read_whole_after_rest(&mut self) {
        self.change_waits = true;
        self.relist_whole = true;
    }

    /// Stands in for the watcher, which is stopped, and ends the rest after the last listing.
    #[cfg(test)]
    pub(crate) fn tell_changed(&mut self, changed: Vec<PathBuf>) {
        self.watcher_generation.fetch_add(1, Ordering::Relaxed);
        self.changed_tx.send(changed).unwrap();
        self.rest_until = threads::now();
    }

    /// Nothing is watched until the next listing.
    fn stop_watching(&mut self) {
        self.watcher_generation.fetch_add(1, Ordering::Relaxed);
        self.watched = Vec::new();
    }

    pub(crate) fn wants_relist(&self) -> bool {
        self.relist_when_done
    }

    /// Whether the watcher saw a change since this was last asked. The folders are kept for the
    /// next listing (`App::relist_changes`).
    pub(crate) fn changed_on_disk(&mut self) -> bool {
        self.receive_changes();
        std::mem::take(&mut self.changes_seen.not_told)
    }

    /// Has the folder of `path` read again, because the file was written in place, which changes no
    /// folder, and so has an old place in the list. Only of a tree, as the change is else read with
    /// the next one in the folder.
    pub(crate) fn note_written_in_place(&self, path: &Path) {
        if let Some(folder) = path.parent().filter(|_| self.walks_subfolders()) {
            let _ = self.changed_tx.send(vec![folder.to_path_buf()]);
        }
    }

    /// Keeps what the watcher saw for the next listing, without a frame, as a minimized window
    /// draws none (#188). A folder outside the open one, told by the watcher of a folder shown
    /// before, is left out.
    pub(crate) fn receive_changes(&mut self) {
        let one_folder = self.collection.is_none() && self.folders.is_empty();
        for folder in self.changed_rx.try_iter().flatten() {
            if !one_folder || folder.starts_with(&self.dir) {
                self.changes_seen.not_told = true;
                self.changes_seen.reads.add(folder);
            }
        }
    }

    /// The folders that changed, when the whole tree is listed and watched, nothing asked for it to
    /// be read whole, and its names do not need it either (`TreeNames::need_the_whole_tree`).
    /// Otherwise the whole tree.
    fn reads_for_changes(&self, listed_whole_as: &ListedAs) -> ListingReads {
        let one_tree = self.collection.is_none() && self.folders.is_empty() && self.recursive;
        let listed = self.listed_as() == Some(listed_whole_as);
        let watched = self.watched.iter().any(|(path, _)| *path == self.dir);
        let in_parts = one_tree && listed && watched && !self.relist_whole;
        match &self.changes_seen.reads {
            ListingReads::Folders(changed)
                if in_parts
                    && !changed.is_empty()
                    && !(self.tree_names).need_the_whole_tree(changed.contains(&self.dir)) =>
            {
                ListingReads::Folders(changed.clone())
            }
            _ => ListingReads::Whole,
        }
    }

    /// After the frame.
    pub(crate) fn show_together(&mut self, all: Vec<PathBuf>) {
        self.together = Some(all);
    }

    pub(crate) fn take_together(&mut self) -> Option<Vec<PathBuf>> {
        self.together.take()
    }

    pub(crate) fn sort_folders(&self) -> &[PathBuf] {
        &self.sort_folders
    }

    /// Shows `dirs` at once, and what `written` sends once they are in their file, with another
    /// window's folders.
    pub(crate) fn set_sort_folders(
        &mut self,
        dirs: Vec<PathBuf>,
        written: std::sync::mpsc::Receiver<Vec<PathBuf>>,
    ) {
        self.sort_folders = dirs;
        self.sort_folders_written = Receiving::of(written);
    }

    /// Another window's folders show here after this window's next change.
    pub(crate) fn receive_sort_folders(&mut self) {
        if let Took::Answer(dirs) = self.sort_folders_written.take() {
            self.sort_folders = dirs;
        }
    }

    /// Listed even when the Types menu leaves it out.
    pub(crate) fn opened_type(&self) -> Types {
        self.opened_type
    }

    /// Has the next listing sorted anew. A collection is then saved in the new order.
    fn sort_again(&mut self) {
        self.sort_collection = self.collection.is_some();
        self.listed_as = None;
    }

    /// What a listing of `reads` goes by of the tree as found before. One of the whole tree keeps
    /// the mounts it was read with.
    fn known_for(&self, reads: &ListingReads, listed_whole_as: &ListedAs) -> TreeKnown {
        match reads {
            ListingReads::Whole if self.listed_as() != Some(listed_whole_as) => {
                TreeKnown::default()
            }
            ListingReads::Whole => TreeKnown {
                names: self.tree_names.clone(),
                ..TreeKnown::default()
            },
            ListingReads::Folders(_) => TreeKnown {
                watched: self.watched.clone(),
                left_out: self.left_out.clone(),
                names: self.tree_names.clone(),
            },
        }
    }

    /// Now, or as long before as the read of some folders took that found that the whole tree has
    /// to be read, so that the rest after it is as long as both ask for.
    fn time_counts_from(&mut self) -> Instant {
        let now = threads::now();
        now.checked_sub(std::mem::take(&mut self.took_for_nothing))
            .unwrap_or(now)
    }

    /// It reads every change seen before it, so what asked for the folder to be read again is
    /// forgotten.
    fn listing_starts(&mut self) {
        self.listings_started += 1;
        self.relist_when_done = false;
        self.change_waits = false;
        self.changes_seen = ChangesSeen::default();
        self.relist_whole = false;
    }

    pub(crate) fn path_text(&self) -> &str {
        &self.path_text
    }

    pub(crate) fn path_text_mut(&mut self) -> &mut String {
        &mut self.path_text
    }

    /// While it is not being typed in.
    pub(crate) fn show_path(&mut self) {
        let shown = self.collection.as_ref().unwrap_or(&self.dir);
        self.path_text = match self.folders.is_empty() {
            true => shown.to_string_lossy().into_owned(),
            false => (self.folders.iter())
                .map(|f| f.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(" + "),
        };
    }

    pub(crate) fn ask_login(&mut self, login: Login) {
        self.login = Some(login);
    }

    /// The dialog stays open only when the fields are given back with `ask_login`.
    pub(crate) fn take_login(&mut self) -> Option<Login> {
        self.login.take()
    }

    pub(crate) fn asks_login(&self) -> bool {
        self.login.is_some()
    }
}

#[cfg(test)]
impl Folder {
    pub(crate) fn hold_listing(&mut self, listing: mpsc::Receiver<Listed>) {
        self.listing_rx = Receiving::of(listing);
    }

    /// As when it is done.
    pub(crate) fn drop_listing(&mut self) {
        self.listing_rx = Receiving::none();
    }

    /// As on a share that stopped answering, until the value returned is dropped.
    pub(crate) fn hold_look_up(&mut self) -> impl Sized + use<> {
        let (tx, rx) = mpsc::channel();
        self.looking_up = Receiving::of(rx);
        tx
    }
}

/// (folder, types shown, order, ascending, case, subfolders).
pub(crate) type ListedAs = (PathBuf, Types, listing::Sort, bool, bool, bool);

/// A list is saved only when it was read whole, by the listing and by a change of order after it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ListRead {
    Whole,
    /// A folder was left out, or the rows were not taken and the folder is read again.
    PartsLeftOut,
}

/// The rows of the types ticked, and the types and files not shown that they were made of.
type Ticked = (Rows, Types, Arc<listing::NotShown>);

/// Since the last listing began.
#[derive(Default)]
struct ChangesSeen {
    /// The folders that changed, or everything when they are too many.
    reads: ListingReads,
    /// `Folder::changed_on_disk` has not told it yet.
    not_told: bool,
}

/// What was asked to be opened, and how it opens once its paths are looked up.
struct Opening {
    /// One path, or several folders shown as one list.
    paths: Vec<PathBuf>,
    history: HistoryStep,
    if_gone: IfGone,
}

/// How opening a place changes Go → Back and Forward's history. The change is made when the look-up
/// answers, so one that another replaces changes nothing.
#[derive(Clone, Copy)]
enum HistoryStep {
    None,
    /// The place before goes onto Back, and Forward is emptied.
    New,
    /// The last place of Back is taken off, and the place before goes onto Forward.
    Back,
    /// The last place of Forward is taken off, and the place before goes onto Back.
    Forward,
}

#[derive(Clone, Copy)]
enum IfGone {
    /// As for a file named on the command line.
    OpenItsFolder,
    /// The notice says so, nothing opens, and the path leaves Open Recent.
    Tell(fn(&Path) -> Failure),
    /// As for the last folder shown, which may be gone since.
    OpenCurrentFolder,
}

/// What `look_up` found on disk.
enum Found {
    /// A folder by its real path, with the file to show in it and that file's type, and whether the
    /// path asked for is there at all. The type is found here because an added format's folder is
    /// read for it.
    Folder {
        dir: PathBuf,
        file: Option<PathBuf>,
        file_type: Types,
        is_there: bool,
    },
    /// A collection's file, made absolute, with its entries by their real paths relative to "/", or
    /// why it could not be read.
    Collection {
        file: PathBuf,
        entries: std::io::Result<Vec<OsString>>,
    },
    /// Each by its real path, to show as one list.
    Folders(Vec<PathBuf>),
}

impl crate::App {
    /// Opens a folder, a collection, or the folder of a file with that file shown, once the path is
    /// looked up in the background.
    pub(crate) fn open(&mut self, ctx: &egui::Context, path: PathBuf) {
        let opening = Opening {
            paths: vec![path],
            history: HistoryStep::None,
            if_gone: IfGone::OpenItsFolder,
        };
        self.look_up(ctx, opening);
    }

    /// At start. When the place is gone, the current folder opens instead. It is looked up as any
    /// other path, because a share that stopped answering would otherwise hold the start before the
    /// window opens.
    pub(crate) fn open_last_folder(&mut self, ctx: &egui::Context, path: PathBuf) {
        let opening = Opening {
            paths: vec![path],
            history: HistoryStep::None,
            if_gone: IfGone::OpenCurrentFolder,
        };
        self.look_up(ctx, opening);
    }

    /// Nothing changes in the window until the answer comes (`receive_looked_up`). A later look-up
    /// replaces this one, so the place the user went to last is the one that opens.
    fn look_up(&mut self, ctx: &egui::Context, opening: Opening) {
        // A share that answers late is not opened over the place the user goes to now. Its own
        // success comes through here too, after its answer was taken.
        if self.folder.is_mounting() {
            self.folder.mounting_rx = Receiving::none();
            self.notice.clear();
        }
        self.clear_still_opening();
        let path = opening.paths.first().cloned().unwrap_or_default();
        self.folder.looking_up_since = Some((Instant::now(), path));
        ctx.request_repaint_after(STILL_OPENING_AFTER);
        let (tx, rx) = mpsc::channel();
        self.folder.looking_up = Receiving::of(rx);
        let ctx = ctx.clone();
        // Its busy pointer is `is_listing`, while `looking_up` waits for this answer.
        threads::spawn(Busy::ShownBy(ShownBy::IsListing), move || {
            let found = look_up(&opening.paths);
            let _ = tx.send((opening, found));
            ctx.request_repaint();
        });
    }

    /// Waits for the answer up to `wait`.
    pub(crate) fn receive_looked_up(&mut self, ctx: &egui::Context, wait: std::time::Duration) {
        let (opening, found) = match self.folder.looking_up.wait(wait) {
            Took::Answer(answer) => answer,
            Took::Gone => {
                self.clear_still_opening();
                return self.tell_background_stopped(tr("Reading the folder"));
            }
            Took::Nothing => return self.tell_still_opening(ctx),
        };
        self.clear_still_opening();
        if let Found::Folder {
            is_there: false, ..
        } = &found
            && let Some(path) = opening.paths.first()
        {
            match opening.if_gone {
                IfGone::OpenItsFolder => {}
                // The path is gone since it was named, so it leaves Open Recent too.
                IfGone::Tell(gone) => {
                    self.notice.give_error(gone(path));
                    return self.forget_recent(path);
                }
                IfGone::OpenCurrentFolder => return self.open(ctx, ".".into()),
            }
        }
        // It is told and opens nothing, so the history stays as it is.
        if let Found::Collection {
            file,
            entries: Err(e),
        } = &found
        {
            let failure = Failure::because(escaped_name(file), ShownText::of(e));
            return self.notice.give_error(failure);
        }
        self.step_history(opening.history);
        match found {
            Found::Folder {
                dir,
                file,
                file_type,
                ..
            } => self.open_folder_found(ctx, dir, file, file_type),
            Found::Collection {
                file,
                entries: Ok(files),
            } => self.open_collection(ctx, file, files),
            // Told above.
            Found::Collection {
                entries: Err(_), ..
            } => {}
            Found::Folders(folders) => self.open_folders_found(ctx, folders),
        }
    }

    /// Tells once that the place being looked up has not answered after `STILL_OPENING_AFTER`, and
    /// how to stop waiting for it.
    fn tell_still_opening(&mut self, ctx: &egui::Context) {
        let Some((since, path)) = &self.folder.looking_up_since else {
            return;
        };
        // Each frame forgets the repaint asked for before it, so it is asked for again.
        if let Some(left) = STILL_OPENING_AFTER.checked_sub(since.elapsed()) {
            return ctx.request_repaint_after(left);
        }
        let text = tf!(
            "Still opening {name}… Open another folder to stop waiting.",
            name = escaped_name(path)
        );
        self.folder.looking_up_since = None;
        self.folder.still_opening_notice = Some(text.clone());
        self.notice.give(text);
    }

    fn clear_still_opening(&mut self) {
        self.folder.looking_up_since = None;
        let Some(told) = self.folder.still_opening_notice.take() else {
            return;
        };
        // A warning kept under the notice adds lines after its own, which stay after the clear.
        let is_shown = |text: &str| text == told.as_str() || text.starts_with(&format!("{told}\n"));
        if self.notice.text().is_some_and(is_shown) {
            self.notice.clear();
        }
    }

    /// When the place it opens has been looked up.
    fn step_history(&mut self, step: HistoryStep) {
        let here = self.back_step();
        let folder = &mut self.folder;
        match step {
            HistoryStep::None => {}
            HistoryStep::New => {
                folder.back.push(here);
                // A slideshow of folders, or a script's --remote open, visits many.
                if folder.back.len() > 200 {
                    folder.back.remove(0);
                }
                folder.forward.clear();
            }
            HistoryStep::Back if folder.back.pop().is_some() => folder.forward.push(here),
            HistoryStep::Forward if folder.forward.pop().is_some() => folder.back.push(here),
            HistoryStep::Back | HistoryStep::Forward => {}
        }
    }

    /// By its real path, with `file` shown when there is one.
    fn open_folder_found(
        &mut self,
        ctx: &egui::Context,
        dir: PathBuf,
        file: Option<PathBuf>,
        file_type: Types,
    ) {
        // A file of the folder shown is only gone to. The folder is not read again, which matters
        // with 500,000 images.
        if let Some(i) = (file.as_deref()).and_then(|f| self.listed_here(&dir, f)) {
            return self.show_file(ctx, i);
        }
        self.leave_image(ctx);
        self.folder.collection = None;
        self.folder.folders.clear();
        // A given file is shown at once, and the list is merged in afterwards.
        let shown = file
            .as_deref()
            .and_then(Path::file_name)
            .map(OsString::from);
        self.forget_old_list(ctx);
        // A file of a type the menu does not list (a RAW with RAW off) is listed with the folder it
        // opens. A folder opened later goes by the menu again.
        self.folder.opened_type = file_type;
        // In another folder, a file of the same name is another image, and opens as one.
        if dir != self.folder.dir {
            self.list.forget_files();
        }
        self.folder.recursive = self.folder.subfolders_this_session;
        self.folder.dir = dir.clone();
        self.remember_recent(&dir);
        let files = shown.iter().map(|name| (name.clone(), None)).collect();
        self.replace_list(ctx, Rows::unsorted(files), shown.clone(), Carry::Opened);
        // The row has no identity until the listing comes, as its disk is not known yet.
        if let Some(name) = shown {
            self.list.note_shown_before_its_listing(name);
        }
        self.folder.lists_tree_in_parts = true;
        self.folder.reads_anew = false;
        self.start_listing(ctx);
        self.start_watching(ctx);
        self.update_window_title(ctx);
    }

    /// Also in the file the other windows read when they start, merged with what they wrote
    /// meanwhile.
    fn remember_recent(&mut self, path: &Path) {
        if !self.config.keep_recent || self.folder.recent.first().is_some_and(|p| p == path) {
            return;
        }
        self.folder.recent = config::add_recent(&self.folder.recent, path);
        let path = path.to_path_buf();
        edit_recent(move |all| config::add_recent(&all, &path));
    }

    /// In its file too. It is taken out also when Open Recent is not kept, because an entry from
    /// before that setting would otherwise stay in the file.
    fn forget_recent(&mut self, path: &Path) {
        self.folder.recent.retain(|p| p != path);
        let path = path.to_path_buf();
        edit_recent(move |mut all| {
            all.retain(|p| *p != path);
            all
        });
    }

    /// In its file too.
    pub(crate) fn clear_recent(&mut self) {
        self.folder.recent.clear();
        if let Some(file) = config::recent_path() {
            crate::files::file_io::write_later(move || crate::files::file_io::remove_shared(&file));
        }
    }

    pub(crate) fn recent_menu(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        scroll_menu(
            ui,
            with_icon(ui, theme::icon::RECENT, tr("Open Recent")),
            |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                if self.folder.recent.is_empty() {
                    ui.show_weak(tr("Nothing opened yet"));
                    return;
                }
                let mut chosen = None;
                for path in &self.folder.recent {
                    let text = escaped_name(path);
                    if crate::ui::menus::button(ui, &text).clicked() {
                        chosen = Some(path.clone());
                    }
                }
                ui.separator();
                if crate::ui::menus::button(ui, tr("Clear Recent")).clicked() {
                    self.clear_recent();
                }
                // A path gone since is told, and leaves the list.
                if let Some(path) = chosen {
                    let gone =
                        |p: &Path| Failure::from(tf!("{name} is gone", name = escaped_name(p)));
                    self.visit_if_there(&ctx, path, gone);
                }
            },
        );
    }

    /// Lets go of what belongs to the list shown before.
    pub(crate) fn forget_old_list(&mut self, ctx: &egui::Context) {
        // A check still running would find names of the old list.
        if let Some(Some(check)) = self.check_images.take() {
            check.stop();
        }
        if let Some(window) = self.dialogs.check_sidecars().take() {
            window.stop();
        }
        self.folder.opened_type = Types::NONE;
        // A folder opened next starts its own watcher.
        self.folder
            .watcher_generation
            .fetch_add(1, Ordering::Relaxed);
        self.broken_files.clear();
        self.folder.subdirs.clear();
        self.folder.told_left_out.clear();
        self.file_operations.forget_deleting();
        self.slideshow.forget_names();
        // A sort carried over would put another collection in order and rewrite its file.
        self.folder.sort_collection = false;
        self.folder.resorted_rx.clear();
        // The types ticked were the old list's.
        self.folder.stop_sorting_ticked();
        self.folder.has_types_to_show = false;
        self.thumbs.forget_all();
        self.status_bar.forget_sizes_and_dates_asked();
        #[cfg(feature = "marks")]
        self.marks.held_by_files().forget_all();
        self.search.forget_exif_index();
        // The Pan view's dates are by name in the old folder.
        if let Some(pan) = &mut self.pan_view {
            pan.forget_dates();
        }
        // The unchecked entries are the old list's, and `open_collection` marks its own again. An
        // edit that waits for the old list to be checked ends now: sent once the new list is
        // checked, it would go by the new list's names and could write over a newer edit of the
        // same file.
        self.end_sidecar_writes_waiting_for_the_list(ctx);
        self.list.set_unchecked_entries(false);
    }

    /// With the entries `files` that `look_up` read from it.
    fn open_collection(&mut self, ctx: &egui::Context, file: PathBuf, files: Vec<OsString>) {
        self.leave_image(ctx);
        let root = Path::new("/");
        // When the same collection is read again, a delete still running keeps its names, so a
        // failed delete brings its images back.
        let deleting = if self.folder.collection.as_ref() == Some(&file) {
            self.file_operations.take_deleting()
        } else {
            HashSet::new()
        };
        self.forget_old_list(ctx);
        self.file_operations.keep_deleting(deleting);
        self.folder.recursive = false;
        self.folder.dir = root.to_path_buf();
        self.remember_recent(&file);
        collections::start_window_list(self.folder.number, &file);
        self.folder.collection = Some(file);
        self.folder.folders.clear();
        let first = files.first().cloned();
        let files = files.into_iter().map(|f| (f, None)).collect();
        self.replace_list(ctx, Rows::unsorted(files), first, Carry::Opened);
        self.list.set_unchecked_entries(true);
        self.start_listing(ctx);
        self.start_watching(ctx);
        self.update_window_title(ctx);
    }

    /// Shows the images of several folders as one list, once they are looked up. One folder is
    /// opened as usual, and a file stands for its folder.
    pub(crate) fn open_folders(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let opening = Opening {
            paths,
            history: HistoryStep::None,
            if_gone: IfGone::OpenItsFolder,
        };
        self.look_up(ctx, opening);
    }

    /// Each by its real path.
    fn open_folders_found(&mut self, ctx: &egui::Context, folders: Vec<PathBuf>) {
        self.folder.place_before = self.folder.place_to_remember().map(Path::to_path_buf);
        self.leave_image(ctx);
        self.folder.collection = None;
        // As when a folder is opened, whatever was shown.
        self.folder.recursive = self.folder.subfolders_this_session;
        self.forget_old_list(ctx);
        self.folder.dir = PathBuf::from("/");
        self.folder.folders = folders;
        self.replace_list(ctx, Rows::default(), None, Carry::Opened);
        self.start_listing(ctx);
        self.start_watching(ctx);
        self.update_window_title(ctx);
    }

    /// The collection shown, and otherwise the file shown or the folder.
    fn back_step(&self) -> PathBuf {
        self.folder
            .collection
            .clone()
            .unwrap_or_else(|| self.location())
    }

    /// As a new step in the Back/Forward history.
    pub(crate) fn visit(&mut self, ctx: &egui::Context, path: PathBuf) {
        // A message about the folder before goes with it.
        self.notice.clear();
        let opening = Opening {
            paths: vec![path],
            history: HistoryStep::New,
            if_gone: IfGone::OpenItsFolder,
        };
        self.look_up(ctx, opening);
    }

    /// When `path` is not there, the notice `gone` makes says so, and it leaves Open Recent.
    pub(crate) fn visit_if_there(
        &mut self,
        ctx: &egui::Context,
        path: PathBuf,
        gone: fn(&Path) -> Failure,
    ) {
        self.notice.clear();
        let opening = Opening {
            paths: vec![path],
            history: HistoryStep::New,
            if_gone: IfGone::Tell(gone),
        };
        self.look_up(ctx, opening);
    }

    /// The file shown, or the folder when it has no images.
    pub(crate) fn location(&self) -> PathBuf {
        match self.list.files().get(self.list.shown()) {
            Some(name) => self.folder.dir.join(name),
            None => self.folder.dir.clone(),
        }
    }

    /// Opens a network location such as smb://server/share/folder, mounting it in the background.
    pub(crate) fn mount(&mut self, ctx: &egui::Context, uri: String) {
        // A password typed into the address is given as gio's answer, not on its command line,
        // which other users can read.
        let (uri, password) = external::without_password(&uri);
        let answer = password.is_some();
        let login = Login {
            uri,
            password: password.unwrap_or_default(),
            ..Login::default()
        };
        self.mount_as(ctx, login, answer);
    }

    /// Answers gio's questions from `login` if `answer`.
    pub(crate) fn mount_as(&mut self, ctx: &egui::Context, login: Login, answer: bool) {
        // It replaces what an attempt before left.
        self.notice
            .give(tf!("Connecting to {uri}…", uri = escaped_name(&login.uri)));
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        // Its busy pointer is `is_mounting`, while `mounting_rx` waits for this answer.
        threads::spawn(Busy::ShownBy(ShownBy::IsMounting), move || {
            let result = gio_mount(&login.uri, answer.then_some(&login));
            let _ = tx.send((result, login));
            ctx.request_repaint();
        });
        self.folder.mounting_rx = Receiving::of(rx);
    }

    /// Reads the folder (and then the sizes) in the background, and `receive_listing` merges it in.
    /// A collection is checked for files that are gone instead.
    pub(crate) fn start_listing(&mut self, ctx: &egui::Context) {
        self.start_listing_of(ctx, ListingReads::Whole);
    }

    /// Only `relist_changes` asks for some folders of the tree.
    fn start_listing_of(&mut self, ctx: &egui::Context, reads: ListingReads) {
        let (tx, rx) = mpsc::channel();
        let (size_tx, size_rx) = mpsc::channel();
        let (list_dir, ctx2, shown) = (self.folder.dir.clone(), ctx.clone(), self.shown_types());
        self.folder.listing_shows = shown;
        // The files may have been written since, so those of a type ticked while it runs are looked
        // at anew.
        self.folder.stop_sorting_ticked();
        self.list.forget_keys_not_shown();
        let c = &self.config;
        let (by, ascending, case) = (c.sort, c.sort_ascending, c.sort_case_sensitive);
        let recursive = self.folder.recursive;
        let some_folders = reads != ListingReads::Whole;
        // Only a whole read sums the folder itself, so a sum under way goes on beside the others.
        match some_folders {
            true => self.status_bar.folder_size().owe_a_sum(),
            false => self.status_bar.sum_folder(size_rx),
        }
        // The work may end before a frame sees it beside this sum, so the debt is noted here.
        if self.a_job_may_change_the_size() {
            self.status_bar.folder_size().owe_a_sum();
        }
        let known = self.folder.known_for(&reads, &self.tree_listed_as());
        self.folder.tree_read_before =
            (self.folder.listed_as.as_ref()).map_or(ListRead::PartsLeftOut, |(_, read)| *read);
        let collection = self
            .folder
            .collection
            .is_some()
            .then(|| self.list.files().to_vec());
        // Every move writes a collection's file at once, so reading it again gives what moved after
        // the list was copied. A plain list is never written, and is read with this window's own
        // changes laid over it (`collections::load_with_window_changes`).
        let saved = self.folder.collection.clone();
        collections::keep_window_list_of(self.folder.number, saved.as_deref());
        // A collection keeps its own order unless the Sort menu was used.
        let sort = collection.is_none() || self.folder.sort_collection;
        let folders = self.folder.folders.clone();
        // The listing before stops, and the ticket holds the new stop.
        self.folder.listing_stop.store(true, Ordering::Relaxed);
        self.folder.listing_stop = Arc::default();
        let stop = self.folder.listing_stop.clone();
        let saved_list_use = self.saved_list_use();
        let (saved_tx, saved_rx) = mpsc::channel();
        self.folder.saved_rx = Receiving::of(saved_rx);
        let before = self.list_to_compare(some_folders);
        let (subdirs_tx, subdirs_rx) = mpsc::channel();
        self.folder.subdirs_rx = Receiving::of(subdirs_rx);
        // Room for one part. A window that is not drawn takes none, and the parts would pile up.
        let (part_tx, part_rx) = mpsc::sync_channel(1);
        self.folder.part_rx = Receiving::of(part_rx);
        self.folder.part_taken_in = Arc::default();
        // Every listing of a tree sends parts, whatever started it. Each holds only the images new
        // to the list, and the names gone from the folders it read, so a list read again does not
        // shrink and grow. After another order is chosen, the first part brings the list's own rows
        // in it (`PartsFrom`), so the list grows in the new order from the start.
        // So does one of a large folder on a share that was just opened.
        let just_opened = std::mem::take(&mut self.folder.lists_tree_in_parts);
        self.folder.listing_sends_parts = (recursive || just_opened) && collection.is_none();
        let parts = self.parts_from((by, ascending, case), stop.clone());
        self.folder.first_part_shown = None;
        self.folder.list_is_a_part = false;
        // The listing before, told to stop, may still count into its own.
        let (counted, progress) = ListingCounter::new(shown);
        self.folder.listing_progress = collection.is_none().then_some(progress);
        let listing = Listing {
            dir: list_dir,
            types: match collection.is_some() {
                true => shown,
                false => Types::every(shown.hidden),
            },
            shown,
            by,
            ascending,
            case,
            recursive,
            reads,
            reads_anew: self.folder.reads_anew,
            known,
            stop,
            awaited: self.decoding.images_awaited().clone(),
            parts,
            sends_parts: self.folder.listing_sends_parts,
            counted,
            part_taken_in: self.folder.part_taken_in.clone(),
            tx,
            size_tx,
            saved: saved_list_use,
            saved_tx,
            ctx: ctx2,
            started: self.folder.time_counts_from(),
        };
        // Its busy pointer is `is_listing`, while `listing_rx` waits for this answer.
        threads::spawn(
            Busy::ShownBy(ShownBy::IsListing),
            move || match collection {
                _ if !folders.is_empty() => listing.folders(&folders, part_tx),
                Some(files) => listing.collection(files, saved, sort),
                None => listing.folder(before, part_tx, subdirs_tx),
            },
        );
        self.folder.listing_rx = Receiving::of(rx);
        self.folder.listing_version = self.list.version();
        self.folder.listing_starts();
    }

    /// The list that the listing compares with what it reads, `None` when it compares none. A
    /// folder read again in EXIF date order (mostly after Glimt's own sidecar writes) keeps the
    /// order shown when no name is new, instead of reading every file's EXIF again. Some folders
    /// read again are compared in each order that looks at the files (`PartsSent::keys_again`).
    /// shortcut: the list is copied in the UI thread, which takes 7-9 ms for 500,000 names, once
    /// for each such read; share it with the thread (an Arc in List) if folders grow far past that.
    fn list_to_compare(&self, some_folders: bool) -> Option<Vec<ListedName>> {
        let (f, by) = (&self.folder, self.config.sort);
        let exif = matches!(
            by,
            listing::Sort::ExifOriginal | listing::Sort::ExifDigitized
        );
        let (dir, types, by_now, ascending, case, _) = self.tree_listed_as();
        let same = (dir, types, by_now, ascending, case, f.recursive);
        let is_compared = exif || (some_folders && by.looks_at_files());
        let one_place = f.collection.is_none() && f.folders.is_empty();
        let is_same = !f.lists_tree_in_parts && one_place && f.listed_as() == Some(&same);
        (is_compared && is_same).then(|| self.list.listed_names())
    }

    /// Puts the list in the order the Sort menu now holds. A listing or sort that runs is started
    /// again in it. Otherwise the list's own rows are sorted in a thread, with no read of the
    /// folder (#396), and only an order whose keys the rows lack looks at the files. A whole
    /// folder's list is then saved in the new order.
    pub(crate) fn sort_changed(&mut self, ctx: &egui::Context) {
        self.folder.stop_sorting_ticked();
        // Not `is_listing`, which counts a sort that runs, as that would read the folder.
        if self.folder.listing_rx.is_some() || self.folder.looking_up.is_some() {
            self.folder.sort_again();
            return self.start_listing(ctx);
        }
        let c = &self.config;
        let order = (c.sort, c.sort_ascending, c.sort_case_sensitive);
        // shortcut: the list's rows are copied in the UI thread, which takes about 10 ms for
        // 500,000 names, once for each change of the order; share them with the thread (an Arc in
        // List) if folders grow far past that.
        let rows = self.list.rows().clone();
        self.folder.listing_stop.store(true, Ordering::Relaxed);
        self.folder.listing_stop = Arc::default();
        let save = match (&self.folder.listed_as, c.remember_file_lists) {
            (Some((listed, ListRead::Whole)), true) => Some((
                listed.0.clone(),
                listed.1.hidden,
                listed.5,
                self.save_ticket(),
            )),
            _ => None,
        };
        let mut gate = listing::ReadsFirst::for_files_anywhere(self.decoding.images_awaited())
            .ended_by(self.folder.listing_stop.clone());
        self.folder.sort_collection = self.folder.collection.is_some();
        self.folder.first_part_shown = None;
        self.folder.list_is_a_part = false;
        self.folder.resorted_version = self.list.version();
        let (dir, ctx) = (self.folder.dir.clone(), ctx.clone());
        let (tx, rx) = mpsc::channel();
        // Its busy pointer is `is_listing`, while `resorted_rx` waits for this answer.
        threads::spawn(Busy::ShownBy(ShownBy::IsListing), move || {
            let by = order.0;
            let keeps_keys = rows.order().is_some_and(|o| o.0 == by);
            let sorted = Rows::sorted(rows.listed_names(), order, |i, name| {
                match rows.key(i).filter(|_| keeps_keys) {
                    Some(key) => key.clone(),
                    None => gate.sort_key(&dir.join(name), by),
                }
            });
            let sorted = sorted.with_not_shown(rows.not_shown().clone());
            let plain = save.as_ref().and_then(|(dir, hidden, recursive, _)| {
                let key = ListKey::of(
                    &crate::files::base::paths::real_dir(dir),
                    *recursive,
                    *hidden,
                    order,
                );
                Some((saved_list::unpacked(&key, &sorted)?, key))
            });
            if tx.send(sorted).is_err() {
                return;
            }
            ctx.request_repaint();
            if let (Some((plain, key)), Some((.., ticket))) = (plain, save) {
                saved_list::save(&key, &plain, ticket);
            }
        });
        self.folder.resorted_rx = Receiving::of(rx);
    }

    /// A list changed meanwhile is sorted again as it is now.
    fn receive_resorted(&mut self, ctx: &egui::Context) {
        // A listing started since is in the new order, and its answer takes the sort's place.
        if self.folder.listing_rx.is_some() {
            return self.folder.resorted_rx.clear();
        }
        let rows = match self.folder.resorted_rx.take() {
            Took::Answer(rows) => rows,
            Took::Gone => return self.tell_background_stopped(tr("Reading the folder")),
            Took::Nothing => return,
        };
        if self.list.version() != self.folder.resorted_version {
            return self.sort_changed(ctx);
        }
        let c = &self.config;
        let listed_as = (self.folder.listed_as.take()).map(|(l, read)| {
            let (dir, types, .., recursive) = l;
            let (by, ascending, case) = (c.sort, c.sort_ascending, c.sort_case_sensitive);
            ((dir, types, by, ascending, case, recursive), read)
        });
        self.take_listing(ctx, rows, true, (&ReadWhole::default(), None));
        self.folder.listed_as = listed_as;
    }

    /// Under the listing stop just made: stopped, it saves no list, whose keys may not all be
    /// looked at (#399).
    fn save_ticket(&self) -> SaveTicket {
        SaveTicket::now(&self.folder.saves_stopped, &self.folder.listing_stop)
    }

    /// A saved list is kept of one folder or tree, with the setting on, and shown when the folder
    /// was just opened and the list is empty.
    fn saved_list_use(&self) -> SavedListUse {
        let f = &self.folder;
        let whole_place = f.collection.is_none() && f.folders.is_empty();
        let just_opened = self.folder.lists_tree_in_parts && self.list.files().is_empty();
        match (self.config.remember_file_lists && whole_place, just_opened) {
            (false, _) => SavedListUse::Off,
            (true, false) => SavedListUse::Save(self.save_ticket()),
            (true, true) => SavedListUse::ShowThenSave(self.save_ticket()),
        }
    }

    /// Reads the folder again after the watcher saw it change: only the folders of the tree that
    /// changed, when that is enough (`Folder::reads_for_changes`), as the whole tree takes minutes
    /// on a share.
    pub(crate) fn relist_changes(&mut self, ctx: &egui::Context) {
        let reads = self.folder.reads_for_changes(&self.tree_listed_as());
        self.start_listing_of(ctx, reads);
    }

    /// What a whole listing of the open folder's tree is read and sorted as now.
    fn tree_listed_as(&self) -> ListedAs {
        let c = &self.config;
        let types = Types::every(self.shown_types().hidden);
        (
            self.folder.dir.clone(),
            types,
            c.sort,
            c.sort_ascending,
            c.sort_case_sensitive,
            true,
        )
    }

    /// Whether the list is the whole tree of the open folder as it would be listed now, so that a
    /// slideshow of the subfolders plays it without reading the tree again. A change that the
    /// watcher saw is read afterwards.
    pub(crate) fn lists_the_tree_whole(&self) -> bool {
        let f = &self.folder;
        let listed = f.listed_as() == Some(&self.tree_listed_as());
        f.recursive && !f.is_listing() && !f.relist_whole && listed
    }

    /// What the parts of the listing that starts are made from. They leave out the names the list
    /// has, by their hashes. A list in another order than `order` also gives its names, to put in
    /// it in the thread: the parts would otherwise go in by keys the list lacks or has of another
    /// order.
    fn parts_from(&self, order: (listing::Sort, bool, bool), stop: Arc<AtomicBool>) -> PartsFrom {
        let sends_parts = self.folder.listing_sends_parts;
        // shortcut: the list's names are hashed in the UI thread, which takes about 10 ms and 4 MB
        // for 500,000 names, once for each listing of a tree that sends parts; share the names with
        // the thread (an Arc in List) if folders grow far past that.
        let listed_before = match sends_parts {
            true => NameHashes::of(self.list.rows().names_of_every_type()),
            false => NameHashes::default(),
        };
        // shortcut: the list's names are copied in the UI thread, which takes about 10 ms for
        // 500,000 names, once for a listing of a tree after another order was chosen; share them
        // with the thread (an Arc in List) if folders grow far past that.
        let in_another_order = self.list.rows().order() != Some(order);
        let to_sort_anew = match sends_parts && in_another_order {
            true => self.list.listed_names(),
            false => Vec::new(),
        };
        let places = match self.folder.folders.is_empty() {
            true => vec![self.folder.dir.clone()],
            false => self.folder.folders.clone(),
        };
        PartsFrom {
            dir: self.folder.dir.clone(),
            places,
            recursive: self.folder.recursive,
            order,
            stop,
            awaited: self.decoding.images_awaited().clone(),
            listed_before,
            to_sort_anew,
            shown: self.shown_types(),
        }
    }

    /// Looks at the open folders' modification times once a second in the background, as adding,
    /// removing or renaming a file changes them. For a collection it is its file, so a move that
    /// another window follows in it is read here too. Each listing then watches the folders it read
    /// (`watch_folders_read`).
    pub(crate) fn start_watching(&mut self, ctx: &egui::Context) {
        let watched: Vec<PathBuf> = match (&self.folder.collection, &self.folder.folders) {
            (Some(file), _) => vec![file.clone()],
            (None, folders) if !folders.is_empty() => folders.clone(),
            (None, _) => vec![self.folder.dir.clone()],
        };
        // Their times are taken in the watcher's thread, as a share that stopped answering would
        // hold the window.
        let read = (watched.into_iter())
            .map(|path| (path, FolderState::default()))
            .collect();
        self.watch_folders_read(ctx, read, true);
    }

    /// Watches the folders `read` in place of the watcher before, from the times they had when they
    /// were read, or from their times now when `times_unknown`. Every second the open folders are
    /// looked at, and of a tree's subfolders the next `SUBFOLDERS_A_SECOND`, or on a share as many
    /// as fit in `SHARE_LOOKS_A_SECOND`, each through the gate. The folders that changed in a
    /// second go in one message.
    fn watch_folders_read(
        &mut self,
        ctx: &egui::Context,
        mut read: FoldersRead,
        times_unknown: bool,
    ) {
        if !times_unknown {
            self.folder.watched = read.clone();
        }
        let generation = self
            .folder
            .watcher_generation
            .fetch_add(1, Ordering::Relaxed)
            + 1;
        let mut open_paths = self.folder.folders.clone();
        open_paths.extend(self.folder.collection.clone());
        open_paths.push(self.folder.dir.clone());
        // Never for the "/" of several folders shown together, whose mounts below are every mount
        // on the system.
        let mut places = self.folder.places();
        places.extend(self.folder.collection.clone());
        let with_subfolders = self.folder.walks_subfolders();
        let (watcher_generation, tx, ctx, awaited) = (
            self.folder.watcher_generation.clone(),
            self.folder.changed_tx.clone(),
            ctx.clone(),
            self.decoding.images_awaited().clone(),
        );
        threads::spawn(Busy::NoPointer(Unwaited::LastsWithTheWindow), move || {
            // Whether the places are on a share is asked through a gate too, as each later look
            // goes through the gate made from its answer (#294).
            let mut asks_first = listing::ReadsFirst::for_files_anywhere(&awaited);
            let on_a_share = (places.iter()).any(|place| {
                asks_first.before_a_look(place);
                listing::is_on_a_share(place, with_subfolders)
            });
            let mut gate = listing::ReadsFirst::new(Arc::default(), awaited, on_a_share);
            // Through the gate as every look after them, so that on a share the image the window
            // waits for goes first (#294).
            if times_unknown {
                let is_wanted = || watcher_generation.load(Ordering::Relaxed) == generation;
                for (path, state) in read.iter_mut() {
                    let Some(_turn) = gate.before_work_nobody_waits_for(path, is_wanted) else {
                        break;
                    };
                    *state = FolderState::of(path, look_through);
                }
            }
            // The open folders first. The sort is made here rather than in the window's thread.
            let is_open = |p: &Path| open_paths.iter().any(|o| o == p);
            read.sort_by_key(|(p, _)| !is_open(p));
            let open = read.iter().take_while(|(p, _)| is_open(p)).count();
            let mut next = 0;
            while watcher_generation.load(Ordering::Relaxed) == generation {
                std::thread::sleep(std::time::Duration::from_secs(1));
                // A program started on a file of the share reads its start first.
                if on_a_share && listing::a_program_is_starting() {
                    continue;
                }
                let is_wanted = || watcher_generation.load(Ordering::Relaxed) == generation;
                let (changed, looked) = look_this_second(
                    &mut read,
                    (open, next),
                    on_a_share,
                    (&mut gate, &is_wanted),
                    |folder: &Path| {
                        let began = Instant::now();
                        (FolderState::of(folder, look_through), began.elapsed())
                    },
                );
                next = (next + looked) % (read.len() - open).max(1);
                if !changed.is_empty() && watcher_generation.load(Ordering::Relaxed) == generation {
                    let _ = tx.send(changed);
                    ctx.request_repaint();
                }
            }
        });
    }

    fn receive_parts(&mut self, ctx: &egui::Context) {
        let began = Instant::now();
        let mut took_parts = false;
        while let Took::Answer(part) = self.folder.part_rx.next() {
            let anew = part.list_sorted_anew;
            let rows = self.by_types_shown_now(part.rows);
            self.take_listing(ctx, rows, false, (&part.read, anew));
            if part.has_first_folder {
                self.go_to_first_of_tree(ctx);
            }
            took_parts = true;
        }
        if took_parts {
            let took = u64::try_from(began.elapsed().as_micros()).unwrap_or(u64::MAX);
            self.folder.part_taken_in.store(took, Ordering::Relaxed);
        }
    }

    /// Glimt showed the first image that a slow share gave by itself. Once the first folder is
    /// read, it goes to the list's first image, unless the user chose another meanwhile.
    fn go_to_first_of_tree(&mut self, ctx: &egui::Context) {
        let shown = self.list.files().get(self.list.shown());
        if shown.is_some()
            && self.folder.first_part_shown.as_ref() == shown
            && !self.slideshow.is_running()
        {
            self.show_file(ctx, 0);
            self.folder.first_part_shown = self.list.files().first().cloned();
        }
    }

    /// Waits for the listing up to `wait`.
    pub(crate) fn receive_listing(&mut self, ctx: &egui::Context, wait: std::time::Duration) {
        // The place to open comes first, as its listing starts when it is opened.
        self.receive_looked_up(ctx, wait);
        // While Rename Many renames files of the folder shown, a listing waits in its channel. It
        // may hold a name between two steps of a swap, and the shown image would then move to
        // another file, which the next key would act on. The rename's report reads the folder
        // again.
        if self.file_operations.renames_files_in(&self.folder.dir) {
            return;
        }
        if let Took::Answer(dirs) = self.folder.subdirs_rx.take() {
            self.folder.subdirs = dirs;
        }
        self.receive_resorted(ctx);
        self.receive_types_ticked(ctx);
        self.show_types_ticked(ctx);
        self.receive_saved_list(ctx);
        self.receive_parts(ctx);
        let listed = match self.folder.listing_rx.wait(wait) {
            Took::Answer(listed) => listed,
            // When the listing thread broke, a notice says so once, and nothing waits for it any
            // more.
            Took::Gone => {
                self.folder.subdirs_rx.clear();
                self.folder.part_rx.clear();
                self.folder.saved_rx.clear();
                // What it was to read is not known any more, so the next listing reads it all.
                self.folder.listed_as = None;
                self.folder.could_not_be_read = true;
                return self.tell_background_stopped(tr("Reading the folder"));
            }
            Took::Nothing => return,
        };
        // A collection's listing works from the list as it was when it started. An image moved or
        // taken out since would be put back by it, so the list is read as it is now instead.
        if self.folder.collection.is_some() && self.list.version() != self.folder.listing_version {
            return self.start_listing(ctx);
        }
        // A part sent after the parts were taken above and before this answer is taken too, as only
        // the parts bring the new names of what is read again.
        let is_in_parts = |found: &WhatWasListed| matches!(found.rows, ListedRows::InParts(_));
        if listed.found.as_ref().is_ok_and(is_in_parts) {
            self.receive_parts(ctx);
        }
        self.folder.subdirs_rx.clear();
        self.folder.part_rx.clear();
        // It was sent before this answer, and is not shown after it.
        self.folder.saved_rx.clear();
        let Listed { found, read_in } = listed;
        // The rest after the listing counts all that the window makes of it.
        let listed_from = threads::now();
        let WhatWasListed {
            dirs,
            rows,
            left_out,
            read,
            tree_names,
        } = match found {
            Ok(found) => found,
            Err(NothingFound::WholeNeeded) => {
                self.folder.took_for_nothing = read_in;
                return self.folder.relist_later();
            }
            Err(NothingFound::Unread(unread)) => return self.listing_failed(unread),
        };
        // A folder that could not be read is told, and the list shown stays with its selection: a
        // share that failed for a moment must not empty it. A part left out keeps the files of it
        // that the list shows, and the rest is listed anew, as the part may stay unreadable. A
        // whole list that kept the list's order takes its keys from the list's own rows. When a
        // name of it has left the list since, the list stays as it is and the folder is read again.
        let (rows, dirs, tree_read) = match rows {
            ListedRows::Rows(rows) => {
                let rows = self.with_shown_files_of_parts(rows, &left_out);
                (Some(rows), dirs, ListRead::Whole)
            }
            ListedRows::InListOrder(mut kept, mut not_shown) => {
                // Those of a type unticked since have left the list's rows.
                let types = self.shown_types();
                if types != self.folder.listing_shows {
                    let (shown, _, others) = types.split(kept, Vec::new());
                    (kept, not_shown) = (shown, not_shown.with(others));
                }
                let rows = (self.list.rows().in_step(kept))
                    .map(|rows| rows.with_not_shown(not_shown.into()))
                    .map(|rows| self.with_shown_files_of_parts(rows, &left_out));
                (rows, dirs, ListRead::Whole)
            }
            // Folders read again end as a whole listing does. They leave the rest of the tree as it
            // was read, so the tree counts as read whole only when it was before.
            ListedRows::InParts(again) => {
                let dirs = match again.folders.read.contains(Path::new("")) {
                    true => dirs,
                    false => self.folder.subdirs.clone(),
                };
                let rows = self.rows_with_folders_read_again(again, &left_out);
                (rows, dirs, self.folder.tree_read_before)
            }
        };
        self.folder.left_out = left_out.iter().map(|(path, _)| path.clone()).collect();
        self.folder.tree_names = tree_names;
        // Several folders shown together are listed as "/" with no subfolders, which are not the
        // tree's.
        if self.folder.collection.is_none() && self.folder.folders.is_empty() {
            self.tree
                .add_subfolders(self.folder.dir.clone(), dirs.clone());
        }
        self.folder.subdirs = dirs;
        // A collection's listing reads no folder, and its file stays watched.
        if !read.is_empty() {
            self.watch_folders_read(ctx, read, false);
        }
        self.end_listing(ctx, (rows, tree_read), left_out, (read_in, listed_from));
    }

    /// Saves the whole list of a tree after some of its folders were read again, as only the window
    /// has it here.
    /// shortcut: the rows are copied in the UI thread, which takes about 10 ms for 500,000 names,
    /// with the setting on; share them with the thread (an Arc in List) if folders grow far past
    /// that.
    fn save_list_read_again(&self, rows: &Rows, saved_as: Option<(ListKey, SaveTicket)>) {
        let is_whole = self.folder.tree_read_before == ListRead::Whole;
        if let Some((key, ticket)) = saved_as.filter(|_| is_whole) {
            saved_list::save_later(key, rows.clone(), ticket);
        }
    }

    /// Takes the whole list's `rows`, or has the folder read again without them. The rest before
    /// the next listing goes by the time that the thread took, `read_in`, and the window since
    /// `listed_from`.
    fn end_listing(
        &mut self,
        ctx: &egui::Context,
        (rows, tree_read): (Option<Rows>, ListRead),
        left_out: Vec<Unread>,
        (read_in, listed_from): (Duration, Instant),
    ) {
        self.folder.last_listed = self.folder.listings_started;
        self.status_bar.folder_size().listing_is_done();
        if tree_read == ListRead::Whole {
            self.folder.reads_anew = false;
        }
        let read = match (&rows, left_out.is_empty(), tree_read) {
            (Some(_), true, ListRead::Whole) => ListRead::Whole,
            _ => ListRead::PartsLeftOut,
        };
        match rows {
            Some(rows) => {
                // Also of the file given at open that was shown before it. A new order of the same
                // rows tells nothing of it.
                let dir = self.folder.dir.clone();
                self.list.note_listed_whole(|name| {
                    let path = dir.join(name);
                    (left_out.iter()).any(|(part, _)| path.starts_with(part))
                });
                let rows = self.by_types_shown_now(rows);
                self.take_listing(ctx, rows, true, (&ReadWhole::default(), None));
            }
            None => self.folder.relist_later(),
        }
        // In the same frame, so that the list is never told as done without them.
        self.show_types_ticked(ctx);
        // The time taken counts the list made from it in this thread too.
        let listed = threads::now();
        let took = read_in + listed.saturating_duration_since(listed_from);
        self.folder.rest_until = listed + took * REST_AFTER_LISTING;
        self.note_list_checked(ctx);
        self.settle_sidecar_writes_waiting_for_the_list(ctx);
        self.note_listed_as(read);
        self.tell_left_out(left_out);
    }

    /// After a whole listing. An exif: search that waited for the entries is searched again. The
    /// marks are read again, because a mark set on an unchecked entry was shown but refused by the
    /// marks file's writer (`ListedFile::check`).
    fn note_list_checked(&mut self, ctx: &egui::Context) {
        if self.list.has_unchecked_entries() {
            self.list.set_unchecked_entries(false);
            #[cfg(feature = "marks")]
            self.marks.read_again();
            self.update_search(ctx);
        }
    }

    /// None for a collection or several folders.
    fn note_listed_as(&mut self, read: ListRead) {
        self.folder.could_not_be_read = false;
        let types = Types::every(self.shown_types().hidden);
        let c = &self.config;
        self.folder.listed_as =
            (self.folder.collection.is_none() && self.folder.folders.is_empty()).then(|| {
                (
                    (
                        self.folder.dir.clone(),
                        types,
                        c.sort,
                        c.sort_ascending,
                        c.sort_case_sensitive,
                        self.folder.recursive,
                    ),
                    read,
                )
            });
    }

    fn receive_saved_list(&mut self, ctx: &egui::Context) {
        if let Took::Answer(rows) = self.folder.saved_rx.take() {
            self.take_saved_list(ctx, rows);
        }
    }

    /// The list's rows, whose parts brought the new names of the folders read `again`, with the
    /// identities found given to the names that stayed. A name of those folders that the listing
    /// did not find leaves, unless it lies in a part `left_out`: the parts leave the images of a
    /// folder that a link of its name took the place of. A file written since goes to its new
    /// place. What it returns is the whole list of the tree as it is now, so these reads end as a
    /// whole listing does.
    fn rows_with_folders_read_again(
        &self,
        again: FoldersReadAgain,
        left_out: &[Unread],
    ) -> Option<Rows> {
        let keys = (again.keys.into_iter()).chain(std::iter::repeat_with(|| None));
        let mut found: HashMap<OsString, (crate::files::file_io::Identity, Option<SortKey>)> =
            (again.names.into_iter().zip(keys))
                .map(|((name, identity), key)| (name, (identity, key)))
                .collect();
        let left_out: HashSet<&Path> = (left_out.iter())
            .filter_map(|(path, _)| path.strip_prefix(&self.folder.dir).ok())
            .collect();
        // The names of a folder mostly come together, so its place is worked out once for them.
        let mut last: Option<(PathBuf, bool)> = None;
        let mut is_read_again = |name: &OsString| {
            let folder = Path::new(name).parent().unwrap_or(Path::new(""));
            if let Some((_, is_read)) = last.as_ref().filter(|(at, _)| at == folder) {
                return *is_read;
            }
            let is_read = again.folders.replaces(folder)
                && !folder.ancestors().any(|at| left_out.contains(at));
            last = Some((folder.to_path_buf(), is_read));
            is_read
        };
        let mut rows = self.list.rows().listed_names();
        let (mut kept, mut new_keys) = (0, Vec::new());
        rows.retain_mut(|(name, identity)| {
            let stays = match found.get_mut(name) {
                Some((now, key)) => {
                    *identity = *now;
                    new_keys.extend(key.take().map(|key| (kept, key)));
                    true
                }
                None => !is_read_again(name) || left_out.contains(Path::new(name)),
            };
            kept += usize::from(stays);
            stays
        });
        let mut not_shown = self.list.rows().not_shown().clone();
        let not_shown_now = Arc::make_mut(&mut not_shown);
        not_shown_now.forget_keys(|name| found.contains_key(name));
        not_shown_now.retain_mut(|name, identity| match found.get(name) {
            Some((now, _)) => {
                *identity = *now;
                true
            }
            None => !is_read_again(name) || left_out.contains(Path::new(name)),
        });
        let c = &self.config;
        let order = (c.sort, c.sort_ascending, c.sort_case_sensitive);
        let rows = self.list.rows().in_step(rows)?;
        let rows = (rows.with_new_keys(new_keys, order)).with_not_shown(not_shown);
        self.save_list_read_again(&rows, again.saved_as);
        Some(rows)
    }

    /// Tells it, and keeps the list shown. No folder is watched until F5 or opening it again lists
    /// it: on cifs a folder without access answers a new time at each look, and it would be read
    /// and told again every few seconds (#382).
    fn listing_failed(&mut self, unread: Unread) {
        self.folder.could_not_be_read = true;
        let (path, e) = unread;
        let heading = tf!("Could not open {name}", name = escaped_name(path));
        self.notice
            .give_error(Failure::because(heading, ShownText::of(&e)));
        self.folder.stop_watching();
    }

    /// Adds to a listing's `rows` the files shown that lie in a part `left_out`. Each keeps its
    /// identity, so an action on it still checks that it is the file listed, and what it is sorted
    /// by. It goes into its place by its own key and name, or, in a collection's own order, after
    /// the file it followed.
    fn with_shown_files_of_parts(&self, rows: Rows, left_out: &[Unread]) -> Rows {
        if left_out.is_empty() || self.list.has_unchecked_entries() {
            return rows;
        }
        let parts: HashSet<&[u8]> = (left_out.iter())
            .filter_map(|(path, _)| {
                let part = path.strip_prefix(&self.folder.dir).ok()?;
                Some(part.as_os_str().as_encoded_bytes())
            })
            .collect();
        // Each name is looked up whole, and up to each "/" in it: a few hash lookups per file, once
        // per listing that left a part out.
        let is_in_a_part = |name: &OsString| {
            let name = name.as_encoded_bytes();
            let slashes = (name.iter().enumerate()).filter(|(_, b)| **b == b'/');
            // The first is the folder listed, left out when much of it could not be looked at.
            ([0].into_iter()
                .chain(slashes.map(|(end, _)| end))
                .chain([name.len()]))
            .any(|end| parts.contains(&name[..end]))
        };
        let place: HashMap<&OsString, usize> = (rows.names_of_every_type().enumerate())
            .map(|(i, f)| (f, i))
            .collect();
        let mut not_shown = self.list.rows().not_shown().clone();
        Arc::make_mut(&mut not_shown)
            .retain_mut(|name, _| !place.contains_key(name) && is_in_a_part(name));
        // The places of the files kept, and for each the number of the listing's files before it,
        // which places it only in a collection's own order.
        let (mut kept, mut listed_before) = (HashSet::new(), Vec::new());
        let mut before = 0;
        for (i, name) in self.list.files().iter().enumerate() {
            match place.get(name) {
                Some(&at) => before = at + 1,
                None if is_in_a_part(name) => {
                    kept.insert(i);
                    listed_before.push(before);
                }
                None => {}
            }
        }
        let kept = (self.list.rows().only(|i| kept.contains(&i))).with_not_shown(not_shown);
        rows.with_kept_rows(kept, &listed_before)
    }

    /// Each the first time it is left out since the place was opened or F5 read it again, so a
    /// folder watched does not tell a locked subfolder at every change.
    fn tell_left_out(&mut self, left_out: Vec<Unread>) {
        let told = &mut self.folder.told_left_out;
        let new: Vec<Unread> = (left_out.into_iter())
            .filter(|(path, _)| told.insert(path.clone()))
            .collect();
        let Some((path, e)) = new.first() else {
            return;
        };
        let mut cause = ShownText::of(e);
        if new.len() > 1 {
            let n = new.len() - 1;
            cause += &tf!(", and {n} more", n);
        }
        let heading = tf!("Could not open {name}", name = escaped_name(path));
        self.notice.give_error(Failure::because(heading, cause));
    }

    /// As `take_listing`, from a listing that read no folder whole and looked at no file, as the
    /// tests give them.
    #[cfg(test)]
    pub(crate) fn take_listed_files(
        &mut self,
        ctx: &egui::Context,
        files: Vec<ListedName>,
        whole: bool,
    ) {
        let c = &self.config;
        let order = (c.sort, c.sort_ascending, c.sort_case_sensitive);
        assert!(!order.0.looks_at_files(), "a test's list in {order:?}");
        let rows = Rows::sorted(files, order, |_, _| SortKey::Name);
        if whole {
            self.list.note_listed_whole(|_| false);
        }
        self.take_listing(ctx, rows, whole, (&ReadWhole::default(), None));
    }

    /// Shows the saved list of the folder just opened until its listing's own list takes its place
    /// by name. The rows are entries that no listing has checked, so every file operation waits for
    /// that list (`is_list_checked`), and so do the thumbnails, the EXIF index and the Pan view's
    /// days. Nothing is shown when the list holds files already.
    pub(crate) fn take_saved_list(&mut self, ctx: &egui::Context, rows: Rows) {
        if !self.list.files().is_empty() {
            return;
        }
        // A type may have been unticked since the listing that read it started, and the files may
        // have been written since it was saved.
        let mut rows = rows;
        if self.shown_types() != self.folder.listing_shows {
            rows.leave_out_types_not_in(self.shown_types());
        }
        rows.forget_keys_not_shown();
        let first = rows.files().first().cloned();
        self.replace_list(ctx, rows, first.clone(), Carry::Opened);
        // It may have been saved while other types were shown.
        self.folder.has_types_to_show = true;
        self.list.set_unchecked_entries(true);
        self.folder.first_part_shown = first;
    }

    /// Takes the images read in the background as the list: all of them when `whole`, and otherwise
    /// a part of a tree, the images new to the list, which leave out the names that the folders it
    /// `read` whole no longer hold. A part goes in by the keys the rows carry, with no look at a
    /// file. The first part of a listing that began in another order brings the list's rows put in
    /// the listing's order (`list_sorted_anew`), which the list takes first.
    fn take_listing(
        &mut self,
        ctx: &egui::Context,
        rows: Rows,
        whole: bool,
        (read, list_sorted_anew): (&ReadWhole, Option<Rows>),
    ) {
        let shown_before = self.list.shown();
        // For a part merged into the list, which carries what is held by place with no look at a
        // name.
        let mut moved = None;
        // The tree's images are shown while the tree is read, which on a share can take minutes
        // (#256).
        let mut rows = match whole {
            true => rows,
            false => match self.merged_with_part(rows, read, list_sorted_anew) {
                Some((rows, places)) => {
                    moved = places;
                    rows
                }
                // Another listing puts the list in the listing's order first. Left out in silence,
                // so would every later part of the walk be.
                None => return self.folder.relist_later(),
            },
        };
        // Files still being deleted in the background must not come back with a refresh.
        let listed = rows.len();
        self.file_operations.leave_out_deleting(&mut rows);
        if rows.len() != listed {
            moved = None;
        }
        // The same walk read the parts and the whole list after them, so the sizes and dates go
        // from one to the next. Read again at each part, they would keep a slow share busy until
        // the tree was read.
        let after_a_part = std::mem::replace(&mut self.folder.list_is_a_part, !whole);
        // Another program may have given the files other stars, in sidecars the list does not show.
        #[cfg(feature = "marks")]
        if !after_a_part {
            self.marks.held_by_files().forget_all();
            self.read_stars_of_search_again(ctx);
        }
        // When nothing changed (most refreshes), the list, the selection and the search stay. A
        // name that another file has taken since is a change.
        if !self.folder.sort_collection {
            match self.list.take_order_of(rows) {
                Ok(()) => {
                    // A file may have been saved over under its own name, so its size and date are
                    // read again, but not after a part, which the same walk read.
                    if !after_a_part {
                        self.list.forget_sizes_and_dates();
                    }
                    // A rename keeps the list as it is but forgot the file's decoded image.
                    self.refill_preload();
                    return;
                }
                Err(other) => rows = other,
            }
        }
        // Glimt went to the first of a tree's first images by itself. The whole list starts at its
        // own first image, unless the user chose another meanwhile.
        let mut shown = self.list.files().get(self.list.shown()).cloned();
        let plays = self.slideshow.is_running();
        // When that is the same image, it stays as it is.
        if whole
            && shown.is_some()
            && std::mem::take(&mut self.folder.first_part_shown) == shown
            && !plays
        {
            shown = rows.files().first().cloned();
        }
        // In a slideshow, an image that is gone gives its place to the next one that stays, not to
        // the first.
        if plays {
            shown = shown.map(|name| self.next_name_that_stays(name, shown_before, &rows));
        }
        let first = self.list.files().is_empty() && !whole;
        let read = after_a_part.then(|| self.list.take_sizes_and_dates());
        // The selected files that the search hides stay selected too.
        let carry = match &moved {
            Some(moved) => Carry::Moved(moved),
            None => Carry::ByName,
        };
        self.replace_list(ctx, rows, shown, carry);
        if let Some(read) = read {
            self.list.keep_sizes_and_dates(read);
        }
        if first {
            self.folder.first_part_shown = self.list.files().get(self.list.shown()).cloned();
        }
        if whole && std::mem::take(&mut self.folder.sort_collection) {
            self.save_collection_order();
        }
    }

    /// The list with the part merged into it, and where the list's rows went when they stayed in
    /// their order. Rows put in the listing's order (`list_sorted_anew`) take the list's place
    /// first, without the names the list no longer holds. `None` when the part is in another order
    /// than the list, or when the list holds a name that those rows lack.
    fn merged_with_part(
        &self,
        rows: Rows,
        read: &ReadWhole,
        list_sorted_anew: Option<Rows>,
    ) -> Option<(Rows, Option<listing::PlacesMoved>)> {
        let Some(mut anew) = list_sorted_anew else {
            let (merged, places) = self.list.rows().merged(rows, read).ok()?;
            return Some((merged, Some(places)));
        };
        // The list changed since the listing began, so the rows keep only the names that it still
        // holds.
        if self.list.version() != self.folder.listing_version {
            let holds: HashSet<&OsString> = self.list.files().iter().collect();
            anew.retain(|name| holds.contains(name));
            if anew.len() != holds.len() {
                return None;
            }
        }
        let anew = anew.with_not_shown(self.list.rows().not_shown().clone());
        Some((anew.merged_into(rows, read).ok()?, None))
    }

    /// `shown`, or when `rows` lacks it, the first name after it in the list that `rows` holds, or
    /// the last one before it, or `shown` when there is none.
    fn next_name_that_stays(&self, shown: OsString, at: usize, rows: &Rows) -> OsString {
        if rows.files().contains(&shown) {
            return shown;
        }
        let stays: HashSet<&OsString> = rows.files().iter().collect();
        let old = self.list.files();
        let following = old.iter().skip(at + 1).find(|f| stays.contains(f));
        let preceding = || {
            old[..at.min(old.len())]
                .iter()
                .rev()
                .find(|f| stays.contains(f))
        };
        following.or_else(preceding).cloned().unwrap_or(shown)
    }

    /// Gives files in the list new names. A file whose new name keeps its place in the order stays
    /// there. Otherwise the list is put in its order again by the rows' own comparison, with no
    /// look at a file, and what is held by place follows the files. A renamed file's decode on the
    /// way is asked for again.
    pub(crate) fn rename_in_list(&mut self, ctx: &egui::Context, names: Vec<(usize, OsString)>) {
        if names.is_empty() {
            return;
        }
        let renames: Vec<(OsString, OsString)> = (names.iter())
            .filter_map(|(i, name)| Some((self.list.files().get(*i)?.clone(), name.clone())))
            .collect();
        let in_order = self.list.rename(&names);
        self.list.note_names_changed();
        self.slideshow.follow_renames(&renames);
        if let Some(rows) = in_order {
            let shown = self.list.files().get(self.list.shown()).cloned();
            // The list is still the one listed, in its sort order, so a listing that follows may
            // keep that order.
            let listed_as = self.folder.listed_as.take();
            self.replace_list(ctx, rows, shown, Carry::ByName);
            self.folder.listed_as = listed_as;
            return;
        }
        self.update_search(ctx);
        self.follow_list_in_slideshow();
        self.refill_preload();
    }

    /// The place of `file` when `dir`, by its real path, is the folder shown, and the list is that
    /// folder's, read whole, as it is listed now.
    fn listed_here(&self, dir: &Path, file: &Path) -> Option<usize> {
        let folder = &self.folder;
        let as_listed = folder.collection.is_none()
            && folder.folders.is_empty()
            && !folder.is_listing()
            && folder.recursive == folder.subfolders_this_session;
        if !as_listed || dir != folder.dir {
            return None;
        }
        let name = file.file_name()?;
        self.list.files().iter().position(|f| f == name)
    }

    /// Replaces the file list with the same files, read again or put in another order, and goes to
    /// `shown` (otherwise the first image). What was made from a file follows it by name and
    /// identity. When the same file is still shown, it keeps its zoom, turn and place. A name that
    /// another file has taken since keeps nothing of the file it held.
    pub(in crate::model) fn replace_files(
        &mut self,
        ctx: &egui::Context,
        files: Vec<ListedName>,
        shown: Option<OsString>,
    ) {
        self.replace_list(ctx, Rows::unsorted(files), shown, Carry::ByName);
    }

    /// As `replace_files`, carrying what is held by place as `carry` says.
    fn replace_list(
        &mut self,
        ctx: &egui::Context,
        rows: Rows,
        shown: Option<OsString>,
        carry: Carry,
    ) {
        // The list may have another order (a collection's), so only a listing in sort order sets
        // this again.
        self.folder.listed_as = None;
        let (old_shown, later_page) = (self.list.shown(), self.viewing.page() > 0);
        let shown_stays = shown.is_some() && self.list.files().get(old_shown) == shown.as_ref();
        // The file must be shown now and be in the new list. When another program removed or
        // renamed it, its turn not saved would otherwise go to the image shown in its place.
        let new = rows.files();
        let found = match shown_stays {
            true => self.list.places_by_name_in(&rows, &[old_shown], &carry)[0],
            false => (shown.as_ref()).and_then(|p| new.iter().position(|f| f == p)),
        };
        let still = shown_stays
            && found
                .is_some_and(|k| !is_another_file(rows.identity(k), self.list.identity(old_shown)));
        // No file is decoded twice while the parts of a tree come in. The shown file's decodes of a
        // later page are not kept, because it is shown again from its first page.
        let mut decodes: Vec<_> = (self.list.take_decodes().into_iter())
            .filter(|((i, _), _)| !later_page || *i != old_shown)
            .collect();
        if !still {
            self.leave_image(ctx);
        }
        // The neighbours read ahead stay.
        let loaded_images: Vec<(usize, LoadedImage)> =
            self.list.take_loaded_images().into_iter().collect();
        // A name that another file has taken since keeps nothing that was read of the file it held.
        let taken = match carry {
            Carry::Moved(_) => Vec::new(),
            Carry::ByName | Carry::Opened => self.list.names_another_file_took(&rows),
        };
        if !taken.is_empty() {
            let taken: HashSet<&OsString> = taken.iter().collect();
            let old = self.list.files();
            decodes.retain(|((i, _), _)| old.get(*i).is_none_or(|name| !taken.contains(name)));
        }
        // The places in the new list of the decodes and then the decoded images.
        let old_places: Vec<usize> = (decodes.iter().map(|((i, _), _)| *i))
            .chain(loaded_images.iter().map(|(i, _)| *i))
            .collect();
        let new_places = self.list.places_by_name_in(&rows, &old_places, &carry);
        let mut new_places = new_places.into_iter();
        // A new List means every place held in the old one goes with it, and only what is carried
        // over comes back. The shown file is set there before anything refills the list, because
        // with Compare on a `refill_preload` at place 0 would drop the decode of the image shown.
        let shown = found.unwrap_or(0);
        self.list = List::replacing(&self.list, rows, shown, carry);
        if !taken.is_empty() {
            let dir = self.folder.dir().to_path_buf();
            self.forget_names(&taken.iter().map(|name| dir.join(name)).collect::<Vec<_>>());
        }
        self.index_new_names();
        let asked: Vec<_> = decodes.into_iter().zip(&mut new_places).collect();
        let kept: Vec<_> = loaded_images.into_iter().zip(&mut new_places).collect();
        for ((_, loaded), i) in kept {
            if let Some(i) = i.filter(|&i| {
                self.is_file(i, &loaded.path)
                    && !is_another_file(loaded.identity(), self.list.identity(i))
            }) {
                self.list.keep_loaded_image(i, loaded);
            }
        }
        for (((_, full), job), i) in asked {
            if let Some(i) = i.filter(|&i| self.is_file(i, &job.1)) {
                self.list.ask_decode((i, full), job);
            }
        }
        // First, because with Compare on the selection refills, and the compared image and the
        // neighbours are counted among the matches, not in the whole folder.
        self.update_search(ctx);
        self.selection_changed(ctx);
        // Before its images are read ahead.
        self.follow_list_in_slideshow();
        if still {
            self.refill_preload();
            self.update_window_title(ctx);
            return;
        }
        // `show_file` clears the notice for a new image. A new list is not one, and a notice is
        // often why the list was read again.
        let notice = self.notice.set_aside();
        self.show_file_anew(ctx, shown);
        self.notice.put_back(notice);
    }

    /// Takes the files at the sorted places `removed` out of the list, and moves what the others
    /// hold by place with them (`List::remove`).
    pub(crate) fn remove_indices(&mut self, ctx: &egui::Context, removed: &[usize]) {
        self.take_out(ctx, removed, List::remove);
    }

    /// As `remove_indices`, by `how` the list does it.
    fn take_out(
        &mut self,
        ctx: &egui::Context,
        removed: &[usize],
        how: impl Fn(&mut List, &[usize]),
    ) {
        let gone = removed.binary_search(&self.list.shown()).is_ok();
        if gone {
            self.viewing = Viewing::default();
        }
        let version = self.list.version();
        // Before anything reads the list, because with Compare on `refill_preload` at the old place
        // would drop the decode of the image shown.
        how(&mut self.list, removed);
        // First, as in `replace_list`.
        self.update_search(ctx);
        self.selection_changed(ctx);
        self.follow_list_in_slideshow();
        if let Some(pan) = &mut self.pan_view {
            pan.follow(removed, version, self.list.version());
        }
        if gone && !self.list.files().is_empty() {
            self.show_file_anew(ctx, self.list.shown());
        } else {
            // The shown image stays, so it keeps its zoom, turn and page.
            self.refill_preload();
            self.update_window_title(ctx);
        }
    }

    /// Sums the folder's size once more when that is owed and due (`FolderSize::is_sum_due`). It
    /// waits for a listing that runs: a file written after the sum passed its folder and before the
    /// listing read it is told by no watcher, so a sum beside the listing could miss it for good.
    /// It waits too while a delete, a move or a rename takes files out of the folder. Both end with
    /// a frame.
    pub(crate) fn sum_folder_when_owed(&mut self, ctx: &egui::Context) {
        if !self.status_bar.folder_size().is_sum_due(ctx)
            || self.folder.listing_rx.is_some()
            || self.a_job_may_change_the_size()
        {
            return;
        }
        if self.folder.collection.is_some() || !self.folder.folders.is_empty() {
            // shortcut: the list's names are copied in the UI thread, which takes about 10 ms for
            // 500,000, once for each sum owed. Share the names with the thread if it is felt.
            let sums = self.sum_in_background(ctx, self.list.files().to_vec());
            return self.status_bar.folder_size().sum_again(sums);
        }
        let (tx, rx) = mpsc::channel();
        self.status_bar.folder_size().sum_again(Receiving::of(rx));
        let (dir, recursive) = (self.folder.dir.clone(), self.folder.recursive);
        let (types, ctx) = (self.shown_types(), ctx.clone());
        let mut gate = listing::ReadsFirst::for_files_anywhere(self.decoding.images_awaited());
        threads::spawn(Busy::NoPointer(threads::Unwaited::LookUp), move || {
            gate.before_a_look(&dir);
            send_folder_sizes((&dir, recursive), types, tx, &ctx);
        });
    }

    pub(crate) fn receive_sizes(&mut self) {
        // Asked before the sums are taken, as a sum of a small folder may begin and end between two
        // frames. The bytes of a delete are subtracted at its start, so a sum that ran beside it is
        // not right.
        if self.status_bar.folder_size().is_summed() && self.a_job_may_change_the_size() {
            self.status_bar.folder_size().owe_a_sum();
        }
        self.status_bar.receive_sizes();
        let mut size = self.list.match_size();
        self.search.receive_match_size(&mut size);
        self.list.set_match_size(size);
    }

    /// The history changes once the place is looked up (`step_history`), so Back pressed twice
    /// before the answer goes back one step.
    pub(crate) fn back_or_forward(&mut self, ctx: &egui::Context, action: Action) {
        let (from, history) = if action == Action::Back {
            (&self.folder.back, HistoryStep::Back)
        } else {
            (&self.folder.forward, HistoryStep::Forward)
        };
        if let Some(path) = from.last().cloned() {
            self.notice.clear();
            let opening = Opening {
                paths: vec![path],
                history,
                if_gone: IfGone::OpenItsFolder,
            };
            self.look_up(ctx, opening);
        }
    }

    /// Turned off, the hidden images leave the list at once.
    pub(crate) fn toggle_hidden_files(&mut self, ctx: &egui::Context) {
        self.config.show_hidden = !self.config.show_hidden;
        self.config.save();
        self.tree.read_again_and_reopen();
        self.leave_out_hidden_names(ctx);
        self.start_listing(ctx);
    }

    /// Shows the list by the types just ticked or unticked, with no read of the folder, also while
    /// the folder is read: the list holds the files of every type (`listing::NotShown`). Those
    /// unticked leave at once. Those ticked come once they are sorted in the background, as an
    /// order by date or size looks at them then. A collection holds only the types shown, and is
    /// read again.
    pub(crate) fn fit_list_to_types(&mut self, ctx: &egui::Context) {
        // Those ticked before may be unticked now, and their files many to look at. Those still
        // ticked are sorted again with the others.
        self.folder.stop_sorting_ticked();
        let types = self.shown_types();
        let left: Vec<usize> = (self.list.files().iter().enumerate())
            .filter(|(_, name)| !types.hold_name(Path::new(name)))
            .map(|(i, _)| i)
            .collect();
        if !left.is_empty() {
            self.take_out(ctx, &left, List::stop_showing);
            if self.folder.listing_rx.is_some() {
                self.list.forget_keys_not_shown();
            }
        }
        if self.folder.collection.is_some() {
            return self.start_listing(ctx);
        }
        self.folder.forget_image_shown_by_itself();
        self.status_bar.folder_size().owe_a_sum();
        self.folder.has_types_to_show = true;
        self.show_types_ticked(ctx);
    }

    /// Sorts the files not shown whose types are ticked, in a thread, when there may be any. It
    /// waits for the list to be in the order chosen, as after the first part of a listing that runs
    /// in another.
    fn show_types_ticked(&mut self, ctx: &egui::Context) {
        let c = &self.config;
        let order = (c.sort, c.sort_ascending, c.sort_case_sensitive);
        let (rows, f) = (self.list.rows(), &self.folder);
        let in_order = rows.files().is_empty() || rows.order() == Some(order);
        let is_sorting = f.ticked_rx.is_some() || f.resorted_rx.is_some();
        if !f.has_types_to_show || is_sorting || !in_order || f.collection.is_some() {
            return;
        }
        self.folder.has_types_to_show = false;
        if self.list.rows().not_shown().names().next().is_none() {
            return;
        }
        let (not_shown, types) = (self.list.rows().not_shown().clone(), self.shown_types());
        self.folder.ticked_stop = Arc::default();
        let mut gate = listing::ReadsFirst::for_files_anywhere(self.decoding.images_awaited())
            .ended_by(self.folder.ticked_stop.clone());
        let (dir, ctx) = (self.folder.dir.clone(), ctx.clone());
        let (tx, rx) = mpsc::channel();
        // Its busy pointer is `is_listing`, while `ticked_rx` waits for this answer.
        threads::spawn(Busy::ShownBy(ShownBy::IsListing), move || {
            let rows =
                not_shown.sorted(types, order, |name| gate.sort_key(&dir.join(name), order.0));
            if tx.send((rows, types, not_shown)).is_ok() {
                ctx.request_repaint();
            }
        });
        self.folder.ticked_rx = Receiving::of(rx);
    }

    /// Merges them into the list, which may have changed meanwhile: only those still not shown come
    /// in, and in another order they are sorted again.
    fn receive_types_ticked(&mut self, ctx: &egui::Context) {
        let (mut rows, sorted_for, made_of) = match self.folder.ticked_rx.take() {
            Took::Answer(ticked) => ticked,
            Took::Gone => return self.tell_background_stopped(tr("Reading the folder")),
            Took::Nothing => return,
        };
        let own = self.list.rows();
        let c = &self.config;
        let order = Some((c.sort, c.sort_ascending, c.sort_case_sensitive));
        if rows.order() != order || (!own.files().is_empty() && own.order() != order) {
            self.folder.has_types_to_show = true;
            return;
        }
        let types = self.shown_types();
        if types != sorted_for {
            self.folder.has_types_to_show = true;
            return;
        }
        self.list.take_ticked(&mut rows, made_of, types);
        if rows.files().is_empty() {
            return;
        }
        let Ok((rows, moved)) = self.list.rows().merged(rows, &ReadWhole::default()) else {
            return self.folder.relist_later();
        };
        // No listing brought them, so what the list was listed as stays, and so do the sizes read.
        let listed_as = self.folder.listed_as.take();
        let sizes_and_dates = self.list.take_sizes_and_dates();
        let shown = self.list.files().get(self.list.shown()).cloned();
        self.replace_list(ctx, rows, shown, Carry::Moved(&moved));
        self.list.keep_sizes_and_dates(sizes_and_dates);
        self.folder.listed_as = listed_as;
    }

    /// `rows` of the listing that runs, by the types shown now, as one may have been ticked or
    /// unticked since it started. Files ticked that the list shows already stay in it.
    fn by_types_shown_now(&mut self, mut rows: Rows) -> Rows {
        let (types, then) = (self.shown_types(), self.folder.listing_shows);
        if types == then || self.folder.collection.is_some() {
            return rows;
        }
        rows.leave_out_types_not_in(types);
        self.folder.has_types_to_show = true;
        let own = self.list.rows();
        if own.order() != rows.order() {
            return rows;
        }
        let mut ticked = own.only(|i| {
            let name = Path::new(&own.files()[i]);
            types.hold_name(name) && !then.hold_name(name)
        });
        rows.take_ticked(&mut ticked);
        match ticked.files().is_empty() {
            true => rows,
            // They are in the same order, so the merge refuses nothing.
            false => (rows.merged_into(ticked, &ReadWhole::default())).unwrap_or_else(|rows| rows),
        }
    }

    /// Takes the hidden images out of the list at once when they are not shown. It goes by the
    /// names alone, so the listing that follows brings back those that the walk reaches through a
    /// link.
    pub(crate) fn leave_out_hidden_names(&mut self, ctx: &egui::Context) {
        if self.shown_types().hidden {
            return;
        }
        // The names of several folders and of a collection start at "/", where a hidden folder
        // above the places shown does not count.
        let folder = self.folder.collection.is_none() && self.folder.folders.is_empty();
        let in_hidden_folder = |name: &Path| {
            let folders = name.parent().into_iter().flat_map(Path::components);
            folders
                .into_iter()
                .any(|step| step.as_os_str().as_encoded_bytes().starts_with(b"."))
        };
        self.leave_out(ctx, |name| {
            crate::support::file_kinds::is_hidden(name) || (folder && in_hidden_folder(name))
        });
    }

    fn leave_out(&mut self, ctx: &egui::Context, is_left_out: impl Fn(&Path) -> bool) {
        self.list.retain_not_shown(|name| !is_left_out(name));
        let removed: Vec<usize> = (self.list.files().iter().enumerate())
            .filter(|(_, name)| is_left_out(Path::new(name)))
            .map(|(i, _)| i)
            .collect();
        if !removed.is_empty() {
            self.remove_indices(ctx, &removed);
        }
    }

    /// F5. Also the image shown, the thumbnails and the sizes are made again.
    pub(crate) fn refresh(&mut self, ctx: &egui::Context) {
        // The list is sorted anew, also in an EXIF date order whose names stayed.
        self.folder.listed_as = None;
        self.folder.reads_anew = true;
        // A part that still cannot be read is told again.
        self.folder.told_left_out.clear();
        self.tree.read_again();

        self.list.forget_loaded_images();
        // A folder read again unchanged keeps its list and asks for no decode.
        self.refill_preload();
        self.thumbs_changed();
        self.list.forget_sizes_and_dates();
        // Another program may have set the stars that the files hold.
        #[cfg(feature = "marks")]
        self.marks.held_by_files().forget_all();
        self.search.read_whole_index_again();
        // A file edited elsewhere may have a new date.
        if let Some(pan) = &mut self.pan_view {
            pan.forget_dates();
        }
        self.start_listing(ctx);
        if self.search.is_in_the_index() {
            self.update_search(ctx);
        }
    }
}

/// Looks up on disk what `paths` are, in a thread of its own, because on a share that stopped
/// answering that is for ever.
fn look_up(paths: &[PathBuf]) -> Found {
    let mut folders: Vec<PathBuf> = Vec::new();
    let mut first_there = None;
    for p in paths.iter().filter(|_| paths.len() > 1) {
        // Taken for a file, a path that is not there would stand for its parent folder, whose
        // images the user never asked for.
        let Some(is_dir) = is_dir_if_there(p) else {
            continue;
        };
        first_there.get_or_insert(p);
        // By its real path, as one folder opened alone, because marks and stars are kept by that
        // name. A file stands for its folder.
        let dir = match is_dir {
            true => crate::files::base::paths::real_dir(p),
            false => {
                let real = listing::real_path(p);
                real.parent().map_or(real.clone(), Path::to_path_buf)
            }
        };
        if !folders.contains(&dir) {
            folders.push(dir);
        }
    }
    if folders.len() > 1 {
        return Found::Folders(folders);
    }
    // One folder (several of its files, from a file manager) opens at the first file that is there.
    let path = first_there.or(paths.first()).cloned().unwrap_or_default();
    if collections::is_collection(&path) {
        // Absolute, because it is kept in Open Recent and as the last folder, which a window
        // started elsewhere reads.
        let file = std::path::absolute(&path).unwrap_or(path);
        // By its real path, as the listing names it, so that the image gone to and the selection
        // are found again.
        let entries = collections::load(&file).map(|paths| {
            let real: Vec<PathBuf> = (collections::by_real_path(&paths).into_iter())
                .map(|(p, _)| p)
                .collect();
            (real.iter())
                .filter_map(|p| Some(p.strip_prefix("/").ok()?.as_os_str().to_owned()))
                .collect()
        });
        return Found::Collection { file, entries };
    }
    let is_dir = is_dir_if_there(&path);
    let (is_there, is_dir) = (is_dir.is_some(), is_dir.unwrap_or(false));
    let (dir, file) = match is_dir {
        true => (path, None),
        false => (
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
                .to_path_buf(),
            Some(path),
        ),
    };
    // The real path once here, so ⬆ .. and "remember folder" need no system calls later, and marks,
    // stars and `--remote select` find the files whichever way the folder was named.
    Found::Folder {
        dir: crate::files::base::paths::real_dir(&dir),
        file_type: file.as_deref().map_or(Types::NONE, Types::of),
        file,
        is_there,
    }
}

/// `change` gets the recent file's paths as they are now, in the writer thread, and gives back the
/// new ones. Two windows that change it at once keep both changes, and a file that cannot be read
/// is not written over.
fn edit_recent(change: impl FnOnce(Vec<PathBuf>) -> Vec<PathBuf> + Send + 'static) {
    crate::files::file_io::write_later(move || {
        let Some(file) = config::recent_path() else {
            return;
        };
        let changed = |old: &[u8]| (config::recent_text(&change(config::parse_recent(old))), ());
        if let Err(e) = crate::files::file_io::edit_shared(&file, changed) {
            crate::files::file_io::save_failed(tf!(
                "Could not save {name}: {e}",
                name = escaped_name(&*file),
                e
            ));
        }
    });
}

/// Whether `path` is a folder, through a link, and `None` only when it is surely not there. A path
/// that could not be looked at (a share that dropped for a moment) counts as a folder, whose
/// failure to be read is told when it opens.
fn is_dir_if_there(path: &Path) -> Option<bool> {
    match look_through(path) {
        Look::There(meta, _) => Some(meta.is_dir()),
        Look::Gone(_) => None,
        Look::CannotTell(..) => Some(true),
    }
}

/// Through a link.
pub(super) fn file_size(path: &Path) -> Option<u64> {
    Some(look_through(path).metadata().ok()?.len())
}

pub(super) fn modified(path: &Path) -> Option<std::time::SystemTime> {
    look_through(path)
        .metadata()
        .and_then(|m| m.modified())
        .ok()
}

/// The places in the watched list to look at in a second: the `open` folders first in it, and
/// `SUBFOLDERS_A_SECOND` after them, from the `next`th on and round.
fn folders_this_second(open: usize, all: usize, next: usize) -> impl Iterator<Item = usize> {
    let subfolders = all - open;
    let turn = subfolders.min(SUBFOLDERS_A_SECOND);
    (0..open).chain((0..turn).map(move |k| open + (next + k) % subfolders))
}

/// Looks at the folders of this second (`folders_this_second`), each through `gate` while
/// `is_wanted`, and keeps the times found. `look` gives a folder's time and how long the look took.
/// On a share the subfolders are looked at only while their looks have taken less than
/// `SHARE_LOOKS_A_SECOND`, the wait at the gate not counted. Returns the folders whose times
/// changed, and how many subfolders it looked at.
fn look_this_second(
    read: &mut FoldersRead,
    (open, next): (usize, usize),
    on_a_share: bool,
    (gate, is_wanted): (&mut listing::ReadsFirst, &dyn Fn() -> bool),
    look: impl Fn(&Path) -> (FolderState, Duration),
) -> (Vec<PathBuf>, usize) {
    let (mut changed, mut looked, mut spent) = (Vec::new(), 0, Duration::ZERO);
    for i in folders_this_second(open, read.len(), next) {
        if i >= open {
            if on_a_share && spent >= SHARE_LOOKS_A_SECOND {
                break;
            }
            looked += 1;
        }
        // A watcher that a newer one replaced looks at nothing more.
        let Some(_turn) = gate.before_work_nobody_waits_for(&read[i].0, is_wanted) else {
            break;
        };
        let (now, took) = look(&read[i].0);
        // Only the subfolders' looks count. The open folders are looked at every second, and slow
        // ones would take all the subfolders' time.
        if i >= open {
            spent += took;
        }
        if now.differs_from(&read[i].1) {
            changed.push(read[i].0.clone());
        }
        read[i].1 = now;
    }
    (changed, looked)
}

/// Reads the folder once more and sends the sizes of its images in chunks, so the status bar fills
/// in gradually without a copy of the whole list in memory. On a share they are not summed, as that
/// is a look at each file and the tree read again.
pub(super) fn send_folder_sizes(
    (dir, recursive): (&Path, bool),
    types: Types,
    size_tx: mpsc::Sender<u64>,
    ctx: &egui::Context,
) {
    let places = [dir.to_path_buf()];
    if recursive {
        let sizes = walk(dir, types).flatten().flat_map(|(rel, _, files, _)| {
            let folder = dir.join(rel);
            (files.into_iter()).filter_map(move |f| file_size(&folder.join(f.0)))
        });
        return send_sizes_unless_on_a_share(&places, true, sizes, size_tx, ctx);
    }
    let images = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| listing::kind(e).0 && is_listed(&e.path(), types));
    // Through a link, as the list shows that.
    let sizes = images.filter_map(|e| file_size(&e.path()));
    send_sizes_unless_on_a_share(&places, false, sizes, size_tx, ctx);
}

/// Sends partial sums of 10,000 files. It stops when the receiver is gone, and the closed channel
/// tells the window that the sum is complete.
pub(crate) fn send_sizes(
    sizes: impl Iterator<Item = u64>,
    tx: mpsc::Sender<u64>,
    ctx: &egui::Context,
) {
    let mut sizes = sizes.peekable();
    while sizes.peek().is_some() {
        if tx.send(sizes.by_ref().take(10_000).sum()).is_err() {
            return;
        }
        ctx.request_repaint();
    }
    drop(tx);
    ctx.request_repaint();
}

/// As `send_sizes`, unless a folder of `places` is on a share, or with `with_subfolders` has one
/// mounted below it. Then it sends `NOT_COUNTED_ON_A_SHARE` and looks at no file, because a program
/// the user started on the share, such as a video player, would wait behind each look.
pub(crate) fn send_sizes_unless_on_a_share(
    places: &[PathBuf],
    with_subfolders: bool,
    sizes: impl Iterator<Item = u64>,
    tx: mpsc::Sender<u64>,
    ctx: &egui::Context,
) {
    match is_any_on_a_share(places, with_subfolders) {
        true => send_sizes(std::iter::once(NOT_COUNTED_ON_A_SHARE), tx, ctx),
        false => send_sizes(sizes, tx, ctx),
    }
}

/// The sum of the sizes of `paths`, or `NOT_COUNTED_ON_A_SHARE` as `send_sizes_unless_on_a_share`.
/// Each look goes through the gate and is made only while `is_wanted`.
pub(crate) fn total_size_unless_on_a_share(
    places: &[PathBuf],
    with_subfolders: bool,
    paths: &[PathBuf],
    (awaited, is_wanted): (&listing::ImagesAwaited, &dyn Fn() -> bool),
) -> u64 {
    if is_any_on_a_share(places, with_subfolders) {
        return NOT_COUNTED_ON_A_SHARE;
    }
    let mut gate = gate_for_sizes(places, awaited);
    (paths.iter())
        .filter_map(|path| size_through(&mut gate, path, is_wanted))
        .sum()
}

/// The gate for the looks at the sizes of a list shown from `places`. A collection's list is under
/// "/", so each of its files is asked about on its own, and one on a share waits for the images
/// `awaited`. Elsewhere `places` were asked about, and a list on a share has no size summed.
pub(crate) fn gate_for_sizes(
    places: &[PathBuf],
    awaited: &listing::ImagesAwaited,
) -> listing::ReadsFirst {
    match places {
        [only] if only == Path::new("/") => listing::ReadsFirst::for_files_anywhere(awaited),
        _ => listing::ReadsFirst::new(Arc::default(), awaited.clone(), false),
    }
}

/// The size of the file at `path`, looked at through `gate`. `None` when it cannot be looked at, or
/// is not wanted any more: on a share each look takes the turn ahead of the thumbnails and the
/// images read ahead.
pub(crate) fn size_through(
    gate: &mut listing::ReadsFirst,
    path: &Path,
    is_wanted: &dyn Fn() -> bool,
) -> Option<u64> {
    let _turn = gate.before_work_nobody_waits_for(path, is_wanted)?;
    file_size(path)
}

/// A collection's list is under "/", so its files are summed, each through the gate
/// (`gate_for_sizes`).
fn is_any_on_a_share(places: &[PathBuf], with_subfolders: bool) -> bool {
    (places.iter()).any(|place| listing::is_on_a_share(place, with_subfolders))
}

/// `rx` becomes `None` when the sum is done.
pub(crate) fn add_sent_sizes(rx: &mut Receiving<u64>, total: &mut u64) {
    while let Took::Answer(sum) = rx.next() {
        // A sum not counted on a share stays as it is.
        *total = total.saturating_add(sum);
    }
}

/// Tells the status bar how many bytes a delete or a move of `paths` is about to free. On a share
/// it looks at no file, as each look would hold back the first file to go. The places are asked
/// about here, because a folder still being read has no total that says so yet.
pub(crate) fn send_bytes_to_free(
    freed_tx: &KeptAnswerSender<u64>,
    (places, with_subfolders): (&[PathBuf], bool),
    paths: &[PathBuf],
) {
    if !is_any_on_a_share(places, with_subfolders) {
        let _ = freed_tx.send(total_size(paths));
    }
}

/// Files that cannot be read are not counted.
fn total_size(paths: &[PathBuf]) -> u64 {
    paths
        .iter()
        .filter_map(|p| look_through(p).metadata().ok())
        .map(|m| m.len())
        .sum()
}
/// File → Open Recent's places. When no list is kept, one from before goes too, also when the
/// setting was changed in the file. It waits for the disk, so `main` calls it before the window
/// opens.
pub(crate) fn read_recent(config: &Config) -> Vec<PathBuf> {
    match config::recent_path() {
        Some(file) if !config.keep_recent => {
            crate::files::file_io::write_later(move || crate::files::file_io::remove_shared(&file));
            Vec::new()
        }
        // Parsed by `parse_recent`, which config's survives_broken_files feeds broken input.
        Some(file) => crate::images::decode::read_limited(file)
            .map_or_else(|_| Vec::new(), |t| config::parse_recent(&t)),
        None => Vec::new(),
    }
}

/// It waits for the disk, so `main` calls it before the window opens.
pub(crate) fn read_sort_folders() -> Vec<PathBuf> {
    // Parsed by `sort_folders_from`, which config's survives_broken_files feeds broken input.
    (sort_folders_path().and_then(|p| crate::images::decode::read_limited(p).ok()))
        .map_or_else(Vec::new, |t| sort_folders_from(&t))
}

#[cfg(test)]
mod tests {
    use crate::files::file_io;
    use crate::files::jobs;
    use crate::model::listing;
    use crate::support::format;
    use crate::support::test_support::{
        TempDir, app_on, app_starting_on, contract_folder, exif_with_every_row, open_now,
        run_background_until, save_images, saved_lists_held, temp_dir, test_config, wait_until,
    };
    use crate::support::threads;
    use crate::ui::actions;
    use eframe::egui;
    use std::ffi::OsStr;
    use std::fs;
    use std::io;
    use std::path::Path;
    use std::slice;
    use std::sync::Arc;
    use std::sync::mpsc;
    use std::thread;
    use std::time::UNIX_EPOCH;

    /// Risk: after another window's Rename Many swapped two names, a name keeps the old photo's
    /// `exif:` entry, and a search finds the other photo.
    #[test]
    fn a_name_another_file_took_is_read_again() {
        let dir = temp_dir();
        for name in ["a.png", "b.png", "c.png"] {
            fs::write(dir.join(name), name).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        let listing = |names: &[&str]| -> Vec<listing::ListedName> {
            let id = |n: &str| file_io::identity_of(&dir.join(n));
            names.iter().map(|n| (n.into(), id(n))).collect()
        };
        app.replace_files(&ctx, listing(&["a.png", "b.png", "c.png"]), None);
        let index = [("a.png", "canon"), ("b.png", "nikon"), ("c.png", "pentax")];
        (app.search).set_exif_index(index.map(|(n, t)| (n.into(), t.into())).into());
        // Another window swaps a.png and c.png, and the listing comes in another order.
        fs::rename(dir.join("a.png"), dir.join("t.png")).unwrap();
        fs::rename(dir.join("c.png"), dir.join("a.png")).unwrap();
        fs::rename(dir.join("t.png"), dir.join("c.png")).unwrap();
        app.replace_files(&ctx, listing(&["a.png", "c.png", "b.png"]), None);
        assert!(app.search.reads_exif_again("a.png") && app.search.reads_exif_again("c.png"));
        assert!(!app.search.reads_exif_again("b.png"));
    }

    /// Risk: a refresh selects a name that another file has taken since, and a Delete trashes a
    /// photo the user never picked.
    #[test]
    fn a_name_another_file_took_is_not_selected_again() {
        let dir = temp_dir();
        for name in ["a.png", "b.png", "c.png", "d.png"] {
            fs::write(dir.join(name), name).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        let listing = |names: &[&str]| -> Vec<listing::ListedName> {
            let id = |n: &str| file_io::identity_of(&dir.join(n));
            names.iter().map(|n| (n.into(), id(n))).collect()
        };
        app.take_listed_files(&ctx, listing(&["a.png", "b.png", "c.png", "d.png"]), true);
        // a.png and b.png are selected, and so is d.png, which the search hides.
        app.list.set_matches(Some(vec![0, 1, 2]));
        app.list.select([0, 1, 3].into());
        assert_eq!(app.list.hidden_selected(), &[3].into());
        // Another window gives a.png's name to c.png, c.png's to d.png and d.png's to a.png.
        for (from, to) in [("a", "t"), ("c", "a"), ("d", "c"), ("t", "d")] {
            fs::rename(
                dir.join(format!("{from}.png")),
                dir.join(format!("{to}.png")),
            )
            .unwrap();
        }
        app.take_listed_files(&ctx, listing(&["a.png", "b.png", "c.png", "d.png"]), true);
        let selected: Vec<_> = (app.list.selected_with_hidden().iter())
            .map(|&i| app.list.files()[i].clone())
            .collect();
        assert_eq!(selected, ["b.png"]);
    }

    /// Risk: each part of a tree has the neighbours decoded again, which on a slow share queues the
    /// next image behind them all.
    #[test]
    fn decodes_being_made_follow_their_files_to_a_new_list() {
        let dir = temp_dir();
        let names = ["a.png", "b.png", "c.png", "d.png"];
        for name in names {
            image::RgbImage::new(8, 8).save(dir.join(name)).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        app.refill_preload();
        let asked = |app: &crate::App| -> std::collections::BTreeMap<_, _> {
            (app.list.decodes_pending().iter())
                .map(|(&(i, full), job)| ((app.list.files()[i].clone(), full), job.0))
                .collect()
        };
        let before = asked(&app);
        assert_eq!(before.len(), 3, "{before:?}");
        let identity = |n: &str| file_io::identity_of(&dir.join(n));
        let reversed = names
            .iter()
            .rev()
            .map(|n| (n.into(), identity(n)))
            .collect();
        app.replace_files(&ctx, reversed, Some("a.png".into()));
        assert_eq!(app.list.shown(), 3);
        app.refill_preload();
        // d.png is asked for too, now the slideshow's next image after a.png.
        let asked_now = asked(&app);
        assert!(
            before.iter().all(|(k, n)| asked_now.get(k) == Some(n)),
            "{asked_now:?}"
        );
        let decoded = |app: &crate::App| {
            app.list.decodes_pending().is_empty()
                && [1, 2, 3]
                    .iter()
                    .all(|i| app.list.loaded_images().contains_key(i))
        };
        wait_until(&mut app, &ctx, decoded);
    }

    #[test]
    fn a_whole_list_like_its_last_part_keeps_the_sizes_read() {
        let dir = temp_dir();
        for name in ["a.png", "b.png"] {
            fs::write(dir.join(name), name).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        let part = || vec![("a.png".into(), file_io::identity_of(&dir.join("a.png")))];
        // The first part of a tree, into a list still empty.
        app.replace_files(&ctx, Vec::new(), None);
        app.take_listed_files(&ctx, part(), false);
        let read =
            std::collections::HashMap::from([(std::ffi::OsString::from("a.png"), Some((5, 6)))]);
        app.list.keep_sizes_and_dates(read.clone());
        app.take_listed_files(&ctx, part(), true);
        assert_eq!(app.list.sizes_and_dates(), &read);
    }

    #[test]
    fn a_last_folder_that_is_gone_opens_the_current_one() {
        let dir = contract_folder();
        let (mut app, ctx) = app_on(&dir);
        let wait = std::time::Duration::from_secs(5);
        app.open_last_folder(&ctx, dir.join("gone"));
        // The first answer says it is gone and asks for the current folder.
        app.receive_looked_up(&ctx, wait);
        app.receive_looked_up(&ctx, wait);
        let here = std::env::current_dir().unwrap().canonicalize().unwrap();
        assert_eq!(app.folder.dir(), here);
        app.open_last_folder(&ctx, dir.join("sub"));
        app.receive_looked_up(&ctx, wait);
        assert_eq!(app.folder.dir(), dir.join("sub").canonicalize().unwrap());
    }

    /// Risk: the window keeps the old names of files that another window moved.
    #[test]
    fn a_collection_follows_its_file_changed_by_another_window() {
        let dir = contract_folder();
        let (mut app, ctx) = app_on(&dir.join("col.gqv"));
        assert_eq!(app.list.files().len(), 2);
        // The watcher reads the file's time when it starts, which is to be before the change.
        thread::sleep(std::time::Duration::from_millis(100));
        // Another window moves a.png to c.png, and its writer follows it in the collection.
        let (a, c) = (dir.join("a.png"), dir.join("c.png"));
        fs::rename(&a, &c).unwrap();
        let follow = |all: &mut Vec<std::path::PathBuf>| {
            for p in all.iter_mut().filter(|p| p.ends_with("a.png")) {
                *p = c.clone();
            }
        };
        crate::model::collections::edit(
            &dir.join("col.gqv"),
            file_io::IfMissing::LeaveMissing,
            follow,
        )
        .unwrap();
        let has_c =
            |app: &crate::App| (app.list.files().iter()).any(|f| Path::new(f).ends_with("c.png"));
        wait_until(&mut app, &ctx, has_c);
    }

    /// A change in a folder that is not shown lists nothing.
    #[test]
    fn folders_shown_together_are_watched() {
        let dir = temp_dir();
        let (x, y, z) = (dir.join("x"), dir.join("y"), dir.join("z"));
        for d in [&x, &y, &z] {
            fs::create_dir_all(d).unwrap();
            save_images(d, 2, &["a.png"]);
        }
        let (mut app, ctx) = app_on(&x);
        app.open_folders(&ctx, vec![x.clone(), y.clone()]);
        app.receive_looked_up(&ctx, std::time::Duration::from_secs(5));
        // A part shows the files before its listing ends, which is counted only then.
        let count =
            |n| move |app: &crate::App| app.list.files().len() == n && !app.folder.is_listing();
        wait_until(&mut app, &ctx, count(2));
        // The watcher reads the folders' times when it starts, which is to be before the change.
        thread::sleep(std::time::Duration::from_millis(100));
        save_images(&y, 2, &["b.png"]);
        wait_until(&mut app, &ctx, count(3));
        let listings_before = app.folder.last_listed();
        save_images(&z, 2, &["b.png"]);
        // The watcher looks once a second.
        thread::sleep(std::time::Duration::from_millis(1500));
        app.poll_background(&ctx);
        app.receive_listing(&ctx, std::time::Duration::from_millis(500));
        assert_eq!(app.folder.last_listed(), listings_before);
    }

    /// Risk: files put anywhere have the folders shown read again, as their `dir` is "/".
    #[test]
    fn files_join_the_list_only_in_the_places_shown() {
        let dir = temp_dir();
        let (x, y) = (dir.join("x"), dir.join("y"));
        for d in [&x, &y] {
            fs::create_dir_all(d.join("sub")).unwrap();
            save_images(d, 2, &["a.png"]);
        }
        let dir = crate::files::base::paths::real_dir(&dir);
        let (x, y, z) = (dir.join("x"), dir.join("y"), dir.join("z"));
        let (mut app, ctx) = app_on(&x);
        app.open_folders(&ctx, vec![x.clone(), y.clone()]);
        app.receive_looked_up(&ctx, std::time::Duration::from_secs(5));
        assert!(app.folder.collection().is_none() && app.folder.places().len() == 2);
        for on in [false, true] {
            app.folder.set_recursive(on);
            assert!(app.folder.takes_files_put_in(&y), "{on}");
            assert_eq!(app.folder.takes_files_put_in(&x.join("sub")), on);
            assert!(!app.folder.takes_files_put_in(&z), "{on}");
        }
        let collection = dir.join("c.gqv");
        let entry = format!("#GQview collection\n\"{}\"\n", x.join("a.png").display());
        fs::write(&collection, entry).unwrap();
        open_now(&mut app, &ctx, collection);
        assert!(app.folder.collection().is_some());
        app.folder.include_subfolders(true);
        assert!(!app.folder.takes_files_put_in(&z));
    }

    /// Risk: it is taken for a file and stands for its parent folder.
    #[test]
    fn a_missing_path_among_several_is_left_out() {
        let dir = temp_dir();
        let (x, y) = (dir.join("x"), dir.join("y"));
        for d in [&x, &y] {
            fs::create_dir_all(d).unwrap();
        }
        let typo = dir.join("typo");
        let real = |p: &Path| crate::files::base::paths::real_dir(p);
        let found = super::look_up(&[x.clone(), typo.clone(), y.clone()]);
        assert!(matches!(found, super::Found::Folders(f) if f == [real(&x), real(&y)]));
        // With one left, it opens alone.
        let found = super::look_up(&[typo.clone(), x.clone()]);
        assert!(
            matches!(found, super::Found::Folder { dir, is_there: true, .. } if dir == real(&x))
        );
    }

    /// Risk: Open Recent forgets a path on a share that failed for a moment.
    #[test]
    fn a_path_that_cannot_be_looked_at_is_not_gone() {
        let dir = temp_dir();
        std::os::unix::fs::symlink(dir.join("loop"), dir.join("loop")).unwrap();
        let unseen = dir.join("loop").join("photos");
        let found = super::look_up(slice::from_ref(&unseen));
        assert!(matches!(
            found,
            super::Found::Folder {
                is_there: true,
                file: None,
                ..
            }
        ));
        // Among the several paths of a file manager, it is kept too.
        let other = dir.join("other");
        fs::create_dir_all(&other).unwrap();
        let found = super::look_up(&[unseen, other]);
        assert!(matches!(found, super::Found::Folders(f) if f.len() == 2));
    }

    /// Risk: a share that fails for a moment empties the list, and the files come back unselected.
    #[test]
    fn a_folder_that_cannot_be_read_is_told_and_the_list_stays() {
        let dir = temp_dir();
        for name in ["a.png", "b.png"] {
            fs::write(dir.join(name), name).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        // A link to itself cannot be read through, also by root.
        std::os::unix::fs::symlink(dir.join("loop"), dir.join("loop")).unwrap();
        let unread = dir.join("loop").join("photos");
        app.open(&ctx, unread.clone());
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        let told = app.notice.text().unwrap_or_default().to_owned();
        let start = format!("Could not open {}\n", unread.display());
        assert!(told.starts_with(&start), "{told}");
        // A refresh that fails keeps the list and the selection.
        open_now(&mut app, &ctx, dir.clone());
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        app.set_selection(&ctx, [0, 1].into());
        assert!(!app.folder.watched.is_empty());
        let generation = app.folder.watcher_generation.clone();
        let watcher = generation.load(std::sync::atomic::Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        app.folder.hold_listing(rx);
        let failed = (dir.clone(), io::Error::other("the share failed"));
        let no_time = std::time::Duration::ZERO;
        let listed = super::Listed {
            found: Err(super::NothingFound::Unread(failed)),
            read_in: no_time,
        };
        tx.send(listed).unwrap();
        app.receive_listing(&ctx, no_time);
        assert_eq!(app.list.files(), ["a.png", "b.png"]);
        assert_eq!(app.list.selected(), &[0, 1].into());
        let told = app.notice.text().unwrap_or_default();
        assert!(told.ends_with("the share failed"), "{told}");
        // The folder is watched no more, as on cifs its time changes at each look (#382).
        assert!(app.folder.watched.is_empty(), "{:?}", app.folder.watched);
        assert!(generation.load(std::sync::atomic::Ordering::Relaxed) > watcher);
    }

    /// Risk: `--remote … --wait` answers done for an edit that was never written.
    #[test]
    fn a_failed_listing_tells_the_edits_that_waited_for_it() {
        let dir = contract_folder();
        fs::write(dir.join("show.m3u"), "a.png\n").unwrap();
        let (mut app, ctx) = app_on(&dir);
        open_now(&mut app, &ctx, dir.join("show.m3u"));
        assert!(app.list.has_unchecked_entries());
        let files = vec![(app.listed_file(0), ())];
        app.write_sidecars(&ctx, "Keywords", files, |_, ()| Ok(()), |_, _| None);
        let (tx, rx) = mpsc::channel();
        app.folder.hold_listing(rx);
        let failed = (dir.clone(), io::Error::other("the share failed"));
        let no_time = std::time::Duration::ZERO;
        let listed = super::Listed {
            found: Err(super::NothingFound::Unread(failed)),
            read_in: no_time,
        };
        tx.send(listed).unwrap();
        app.receive_answers(&ctx);
        assert_eq!(app.window.failed_writes_told(), 1);
    }

    /// (#437)
    #[test]
    fn a_folder_that_failed_to_open_gets_new_sidecars_after_f5() {
        let dir = temp_dir();
        let keywords = "><dc:subject><rdf:Bag><rdf:li>Oslo</rdf:li></rdf:Bag></dc:subject>";
        crate::metadata::xmp::jpeg_holding(&dir.join("a.jpg"), keywords);
        let (mut app, ctx) = app_on(&dir);
        app.config.make_missing_sidecars = true;
        app.config.check_sidecars_types = "JPEG".into();
        app.list.set_files(Vec::new());
        let (tx, rx) = mpsc::channel();
        app.folder.hold_listing(rx);
        let listed = super::Listed {
            found: Err(super::NothingFound::Unread((
                dir.clone(),
                io::Error::other("the disk failed"),
            ))),
            read_in: std::time::Duration::ZERO,
        };
        tx.send(listed).unwrap();
        use crate::support::test_support::wait_until;
        wait_until(&mut app, &ctx, |a| !a.working());
        app.poll_background(&ctx);
        app.refresh(&ctx);
        wait_until(&mut app, &ctx, |_| dir.join("a.jpg.xmp").exists());
    }

    /// Risk: one part that cannot be read fails the whole listing, and a collection holds every
    /// file operation back for good.
    #[test]
    fn a_part_that_cannot_be_read_is_left_out_and_told_once() {
        let dir = temp_dir();
        for sub in ["a", "b"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
            image::RgbImage::new(2, 2)
                .save(dir.join(sub).join("1.png"))
                .unwrap();
        }
        // A link to itself cannot be read through, also by root.
        std::os::unix::fs::symlink(dir.join("loop"), dir.join("loop")).unwrap();
        let (mut app, ctx) = app_on(&dir);
        let real = crate::files::base::paths::real_dir(&dir);
        let folders = ["a", "b", "loop"].map(|f| real.join(f)).to_vec();
        app.open_folders_found(&ctx, folders);
        let listed = |app: &mut crate::App| {
            wait_until(app, &ctx, |a| !a.folder.is_listing());
        };
        listed(&mut app);
        let in_root = |f: &str| real.join(f).strip_prefix("/").unwrap().to_owned();
        assert_eq!(app.list.files(), [in_root("a/1.png"), in_root("b/1.png")]);
        let start = format!("Could not open {}\n", real.join("loop").display());
        let told = app.notice.text().unwrap_or_default().to_owned();
        assert!(told.starts_with(&start), "{told}");
        // A change that lists the folders again does not tell it again, and F5 does.
        app.notice.clear();
        app.start_listing(&ctx);
        listed(&mut app);
        assert_eq!(app.notice.text(), None);
        app.refresh(&ctx);
        listed(&mut app);
        assert!(app.notice.text().unwrap_or_default().starts_with(&start));
        // An entry that names a path through a file is left out as gone, without a word, and the
        // collection's files can be worked on.
        let list = dir.join("show.m3u");
        fs::write(&list, "a/1.png\na/1.png/x.png\n").unwrap();
        app.notice.clear();
        open_now(&mut app, &ctx, list);
        listed(&mut app);
        assert_eq!(app.list.files(), [in_root("a/1.png")]);
        assert!(!app.list.has_unchecked_entries());
        assert_eq!(app.notice.text(), None);
    }

    /// Risk: a locked subfolder has the whole tree read again for ever, as on cifs it answers a new
    /// time at each look (#382), or one that is gone is told as an error.
    #[test]
    fn a_subfolder_that_cannot_be_read_again_keeps_the_tree_as_listed() {
        let dir = temp_dir();
        fs::create_dir_all(dir.join("sub")).unwrap();
        save_images(&dir, 2, &["a.png"]);
        save_images(&dir, 2, &["sub/b.png"]);
        let (mut app, ctx) = app_on(&dir);
        let dir = crate::files::base::paths::real_dir(&dir);
        app.folder.subfolders_this_session = true;
        open_now(&mut app, &ctx, dir.clone());
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(app.list.files(), ["a.png", "sub/b.png"]);
        assert!(
            app.folder
                .watched
                .iter()
                .any(|(p, _)| p == &dir.join("sub"))
        );
        // The watcher saw sub change, which is gone by now: the folder above it is read, with no
        // notice, and the gone name is no longer watched.
        silence_the_watcher(&app);
        fs::rename(dir.join("sub"), dir.join("sub2")).unwrap();
        read_changes(&mut app, &ctx, vec![dir.join("sub")]);
        assert_eq!(app.notice.text(), None);
        assert_eq!(app.list.files(), ["a.png", "sub2/b.png"]);
        let watched: Vec<_> = app.folder.watched.iter().map(|(p, _)| p.clone()).collect();
        assert!(!watched.contains(&dir.join("sub")) && watched.contains(&dir.join("sub2")));
        fs::rename(dir.join("sub2"), dir.join("sub")).unwrap();
        app.start_listing(&ctx);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(app.list.files(), ["a.png", "sub/b.png"]);
        let (last_listed, listed_as) = (app.folder.last_listed(), app.folder.listed_as.clone());
        // The watcher saw sub change, and it cannot be read.
        silence_the_watcher(&app);
        app.start_listing_of(&ctx, super::ListingReads::Folders([dir.join("sub")].into()));
        let (tx, rx) = mpsc::channel();
        app.folder.hold_listing(rx);
        let unread = (dir.join("sub"), io::Error::other("Permission denied"));
        let failed = super::Listed {
            found: Ok(super::WhatWasListed {
                dirs: Vec::new(),
                rows: super::ListedRows::InParts(super::FoldersReadAgain {
                    folders: listing::ReadAlone {
                        read: ["sub".into()].into(),
                        ..Default::default()
                    },
                    names: Vec::new(),
                    keys: Vec::new(),
                    saved_as: None,
                }),
                left_out: vec![unread],
                read: vec![(dir.clone(), Default::default())],
                tree_names: Default::default(),
            }),
            read_in: std::time::Duration::ZERO,
        };
        tx.send(failed).unwrap();
        app.receive_listing(&ctx, std::time::Duration::ZERO);
        assert!(!app.folder.wants_relist(), "the whole tree is read again");
        assert_eq!(app.list.files(), ["a.png", "sub/b.png"]);
        assert_eq!(app.folder.last_listed(), last_listed + 1);
        let left_out = listed_as.map(|(listed, _)| (listed, super::ListRead::PartsLeftOut));
        assert_eq!(app.folder.listed_as, left_out);
        assert_eq!(app.folder.left_out, [dir.join("sub")]);
        let told = app.notice.text().unwrap_or_default();
        assert!(told.ends_with("Permission denied"), "{told}");
        let watched: Vec<_> = app.folder.watched.iter().map(|(p, _)| p.clone()).collect();
        assert_eq!(watched, slice::from_ref(&dir));
    }

    /// Risk: a share that failed for a moment takes the files of the part away unselected, or holds
    /// the whole listing back.
    #[test]
    fn a_part_left_out_keeps_its_shown_files_and_the_rest_is_listed() {
        let dir = temp_dir();
        fs::create_dir_all(dir.join("sub")).unwrap();
        save_images(&dir, 2, &["a.png"]);
        // Larger than a.png, so that an order by size tells the two apart.
        let noise = |x: u32, y: u32| image::Rgb([(x * 7 + y * 13) as u8, (x * y) as u8, 9]);
        let larger = image::RgbImage::from_fn(64, 64, noise);
        larger.save(dir.join("sub/b.png")).unwrap();
        let (mut app, ctx) = app_on(&dir);
        let dir = crate::files::base::paths::real_dir(&dir);
        app.folder.subfolders_this_session = true;
        open_now(&mut app, &ctx, dir.clone());
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(app.list.files(), ["a.png", "sub/b.png"]);
        app.set_selection(&ctx, [0, 1].into());
        let a_and_c = || vec![("a.png".into(), None), ("c.png".into(), None)];
        let send_listed = |app: &mut crate::App, part: &str, rows: super::ListedRows| {
            let (tx, rx) = mpsc::channel();
            app.folder.hold_listing(rx);
            let listed = super::Listed {
                found: Ok(super::WhatWasListed {
                    dirs: Vec::new(),
                    rows,
                    left_out: vec![(dir.join(part), io::Error::other("the share failed"))],
                    read: Vec::new(),
                    tree_names: Default::default(),
                }),
                read_in: std::time::Duration::ZERO,
            };
            tx.send(listed).unwrap();
            app.receive_listing(&ctx, std::time::Duration::ZERO);
        };
        let send_rows = |app: &mut crate::App, part: &str, rows: super::Rows| {
            send_listed(app, part, super::ListedRows::Rows(rows));
        };
        let send = |app: &mut crate::App, part: &str| {
            send_rows(app, part, super::Rows::unsorted(a_and_c()));
        };
        send(&mut app, "sub");
        assert_eq!(app.list.files(), ["a.png", "sub/b.png", "c.png"]);
        assert_eq!(app.list.selected(), &[0, 1].into());
        let told = app.notice.text().unwrap_or_default();
        assert!(told.ends_with("the share failed"), "{told}");
        // The next listing that leaves it out does not tell it again.
        app.notice.clear();
        send(&mut app, "sub");
        assert_eq!(app.list.files(), ["a.png", "sub/b.png", "c.png"]);
        assert_eq!(app.notice.text(), None);
        // In a sort order the files kept go into their places, and the list is in the order it
        // claims (#285).
        let is_in_its_order = |app: &crate::App| {
            let (rows, none) = (app.list.rows(), super::SortKey::Name);
            let order = rows.order().unwrap();
            let row = |i: usize| (rows.key(i).unwrap_or(&none), &rows.files()[i]);
            (1..rows.len()).all(|i| listing::in_order(row(i - 1), row(i), order).is_lt())
        };
        let by_name = (listing::Sort::Name, true, true);
        let rows = super::Rows::sorted(a_and_c(), by_name, |_, _| super::SortKey::Name);
        send_rows(&mut app, "sub", rows);
        assert_eq!(app.list.files(), ["a.png", "c.png", "sub/b.png"]);
        assert!(is_in_its_order(&app));
        // By size, the file kept keeps its own size, and goes between a.png and c.png.
        app.config.sort = listing::Sort::Size;
        app.start_listing(&ctx);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(app.list.files(), ["a.png", "sub/b.png"]);
        let b_key = app.list.rows().key(1).cloned();
        let a_size = fs::metadata(dir.join("a.png")).unwrap().len();
        let by_size = app.list.rows().order().unwrap();
        let rows = super::Rows::sorted(a_and_c(), by_size, |i, _| {
            super::SortKey::Size(Some(a_size + i as u64))
        });
        send_rows(&mut app, "sub", rows);
        assert_eq!(app.list.files(), ["a.png", "c.png", "sub/b.png"]);
        assert_eq!(app.list.rows().key(2).cloned(), b_key);
        assert!(is_in_its_order(&app));
        // In EXIF date order a listing with no new name keeps the order shown, and the file kept is
        // in it too.
        app.config.sort = listing::Sort::ExifOriginal;
        app.start_listing(&ctx);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(app.list.files(), ["a.png", "sub/b.png"]);
        app.set_selection(&ctx, [0, 1].into());
        let only_a = vec![("a.png".into(), None)];
        send_listed(
            &mut app,
            "sub",
            super::ListedRows::InListOrder(only_a, Default::default()),
        );
        assert_eq!(app.list.files(), ["a.png", "sub/b.png"]);
        assert_eq!(app.list.selected(), &[0, 1].into());
        assert!(is_in_its_order(&app));
        // "su" is no folder of "sub/b.png".
        send(&mut app, "su");
        assert_eq!(app.list.files(), ["a.png", "c.png"]);
        // The listing did not learn whether a file of the part left out has an identity.
        for (part, known) in [
            ("c.png", crate::model::list::IdentityInTheList::NotListedYet),
            ("sub", crate::model::list::IdentityInTheList::NoneOnThisDisk),
        ] {
            app.list.note_shown_before_its_listing("c.png".into());
            send(&mut app, part);
            let at = app.list.files().iter().position(|f| f == "c.png").unwrap();
            assert_eq!(app.list.identity_in_the_list(at), known);
        }
    }

    /// `glimt --slideshow a.png` without Repeat. Risk: it starts before the folder is read, finds
    /// the one image opened and stops.
    #[test]
    fn a_slideshow_from_one_image_starts_once_its_folder_is_read() {
        let (start, dir) = (temp_dir(), temp_dir());
        save_images(&start, 2, &["first.png"]);
        save_images(&dir, 2, &["a.png", "b.png", "c.png"]);
        let (mut app, ctx) = app_on(&start);
        (app.config.slideshow_repeat, app.config.slideshow_delay) = (false, 3600);
        app.slideshow = crate::viewer::slideshow::Slideshow::new(true);
        app.open(&ctx, dir.join("a.png"));
        app.receive_looked_up(&ctx, std::time::Duration::from_secs(5));
        assert!(app.folder.is_listing() && !app.folder.reads_tree_in_parts());
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        wait_until(&mut app, &ctx, |a| a.slideshow.is_running());
        assert_eq!(app.list.files().len(), 3);
    }

    /// Risk: the window stays empty until a large folder opened alone on a slow share is read, and
    /// then holds an image twice.
    #[test]
    fn a_large_folder_on_a_slow_share_shows_while_it_is_read() {
        let (start, dir) = (temp_dir(), temp_dir());
        save_images(&start, 2, &["first.png"]);
        let names: Vec<OsString> = (0..300).map(|i| format!("{i:03}.png").into()).collect();
        for name in &names {
            fs::write(dir.join(name), "x").unwrap();
        }
        crate::support::test_support::make_folder_slow(&dir);
        crate::files::base::mounts::test_mount(&dir, Some("cifs"));
        let (mut app, ctx) = app_on(&start);
        open_now(&mut app, &ctx, dir.to_path_buf());
        wait_until(&mut app, &ctx, |a| !a.list.files().is_empty());
        assert!(app.folder.is_listing() && app.list.files().len() < 300);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(app.list.files(), names);
        crate::files::base::mounts::test_mount(&dir, None);
    }

    /// A folder of a share that is as it was is taken from what was saved of it, here a name that
    /// it does not hold. Risks: a change is not seen, F5 does not read the folder, or a listing
    /// that was stopped midway saved nothing.
    #[test]
    fn a_folder_of_a_share_that_is_as_it_was_is_not_read_again() {
        use crate::model::listing::{FolderTimes, Types};
        let _lists = saved_lists_held();
        let made = temp_dir();
        let dir = crate::files::base::paths::real_dir(&made);
        for folder in ["same", "changed", "linked", "phone"] {
            fs::create_dir(dir.join(folder)).unwrap();
            save_images(&dir.join(folder), 2, &["a.png"]);
        }
        fs::create_dir(dir.join("empty")).unwrap();
        std::os::unix::fs::symlink(dir.join("same/a.png"), dir.join("linked/b.png")).unwrap();
        let (mut app, ctx) = app_on(&dir);
        // The mount found first is the one a folder is on.
        crate::files::base::mounts::test_mount(&dir.join("phone"), Some("fuse.go-mtpfs"));
        crate::files::base::mounts::test_mount(&dir, Some("cifs"));
        app.set_remember_file_lists(true);
        app.folder.subfolders_this_session = true;
        let listed = |app: &mut crate::App| {
            wait_until(app, &ctx, |a| !a.folder.is_listing());
            file_io::wait_for_queued_writes();
        };
        let saved = crate::model::saved_folders::SavedFolders::for_listing(
            &dir,
            Types::every(app.config.show_hidden),
            app.save_ticket(),
            false,
        );
        let times = |folder: &Path| FolderTimes::settled_now(folder).unwrap();
        for folder in ["same", "changed"] {
            let folder = dir.join(folder);
            saved.keep(
                &folder,
                times(&folder),
                (&[], &[("saved.png".into(), None)]),
            );
        }
        file_io::wait_for_queued_writes();
        save_images(&dir.join("changed"), 2, &["b.png"]);
        open_now(&mut app, &ctx, dir.clone());
        listed(&mut app);
        let rest = ["linked/a.png", "linked/b.png", "phone/a.png"];
        let now = [
            &["changed/a.png", "changed/b.png"],
            &rest[..],
            &["same/saved.png"],
        ]
        .concat();
        assert_eq!(app.list.files(), now);
        for never in ["linked", "phone", "empty"] {
            let folder = dir.join(never);
            assert!(saved.recall(&folder, times(&folder)).is_none(), "{never}");
        }
        let (_, images) =
            (saved.recall(&dir.join("changed"), times(&dir.join("changed")))).unwrap();
        assert_eq!(images.len(), 2, "read and saved");
        app.run(&ctx, actions::Action::Refresh);
        listed(&mut app);
        let now = [
            &["changed/a.png", "changed/b.png"],
            &rest[..],
            &["same/a.png"],
        ]
        .concat();
        assert_eq!(app.list.files(), now, "F5 reads all");
        assert!(!app.folder.reads_anew);
        // Turned off, nothing of the folders stays.
        app.set_remember_file_lists(false);
        file_io::wait_for_queued_writes();
        assert!(
            saved
                .recall(&dir.join("same"), times(&dir.join("same")))
                .is_none()
        );
        crate::files::base::mounts::test_mount(&dir.join("phone"), None);
        crate::files::base::mounts::test_mount(&dir, None);
    }

    /// The risks: an action on a file that is no longer there, a saved list shown in place of the
    /// folder read, and a saved list left after the user turned the setting off.
    #[test]
    fn a_saved_list_shows_at_once_and_the_listing_puts_it_right() {
        use std::os::unix::fs::PermissionsExt;
        let _lists = saved_lists_held();
        let dir = temp_dir();
        save_images(&dir, 2, &["a.png", "b.png"]);
        let (mut app, ctx) = app_on(&dir);
        let dir = crate::files::base::paths::real_dir(&dir);
        let listed = |app: &mut crate::App| {
            wait_until(app, &ctx, |a| !a.folder.is_listing());
        };
        // A listing with the setting on saves the list, only the user's.
        app.set_remember_file_lists(true);
        app.refresh(&ctx);
        listed(&mut app);
        let c = &app.config;
        let order = (c.sort, c.sort_ascending, c.sort_case_sensitive);
        let key = crate::model::saved_list::ListKey::of(&dir, false, app.config.show_hidden, order);
        let file = key.file().unwrap();
        // The listing saves after it sent its list, so the test waits for the file.
        let saved_as = |names: &[&str]| {
            (0..250).any(|_| {
                file_io::wait_for_queued_writes();
                let rows = crate::model::saved_list::read(&key);
                rows.is_some_and(|r| r.files() == names) || {
                    thread::sleep(std::time::Duration::from_millis(20));
                    false
                }
            })
        };
        assert!(saved_as(&["a.png", "b.png"]));
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&file), 0o600);
        assert_eq!(mode(file.parent().unwrap()), 0o700);
        // The folder changes, and is opened again.
        fs::remove_file(dir.join("a.png")).unwrap();
        save_images(&dir, 2, &["c.png"]);
        open_now(&mut app, &ctx, dir.clone());
        let waited = app.folder.saved_rx.wait(std::time::Duration::from_secs(5));
        let super::Took::Answer(rows) = waited else {
            panic!("no saved list was sent");
        };
        assert_eq!(rows.files(), ["a.png", "b.png"], "the list saved");
        app.take_saved_list(&ctx, rows);
        assert_eq!(app.list.files(), ["a.png", "b.png"]);
        assert!(app.list.has_unchecked_entries());
        assert!(!app.are_free_to_change(&[dir.join("a.png")]));
        let told = app.notice.text().unwrap_or_default();
        assert!(told.starts_with("Still working on these files"), "{told}");
        listed(&mut app);
        assert_eq!(app.list.files(), ["b.png", "c.png"]);
        assert!(!app.list.has_unchecked_entries());
        assert!(saved_as(&["b.png", "c.png"]));
        // At the start, the folder emptied since: whatever the short wait before the first frame
        // took, the list ends as the folder is, and checked.
        fs::remove_file(dir.join("b.png")).unwrap();
        fs::remove_file(dir.join("c.png")).unwrap();
        let config = crate::files::config::Config {
            remember_file_lists: true,
            ..test_config()
        };
        let (mut started, ctx) = app_starting_on(&dir, config);
        wait_until(&mut started, &ctx, |a| {
            !a.folder.is_listing() && !a.folder.is_looking_up()
        });
        for _ in 0..5 {
            started.poll_background(&ctx);
        }
        assert!(
            started.list.files().is_empty(),
            "{:?}",
            started.list.files()
        );
        assert!(!started.list.has_unchecked_entries());
        // Turned off, the lists go, and a listing that began before saves none. The next listing
        // ends a ticket too, so a sort it stopped saves no list with keys not looked at (#399).
        let ticket = app.save_ticket();
        assert!(!ticket.listing_was_stopped());
        app.start_listing(&ctx);
        assert!(ticket.listing_was_stopped());
        listed(&mut app);
        let tree = crate::model::saved_list::ListKey::of(&dir, true, app.config.show_hidden, order);
        let tree_file = tree.file().unwrap();
        crate::model::saved_list::save(&tree, b"a.png", ticket);
        file_io::wait_for_queued_writes();
        assert!(!tree_file.exists(), "a stopped listing saved its list");
        let before = app.save_ticket();
        let plain = crate::model::saved_list::unpacked(&key, app.list.rows()).unwrap();
        app.set_remember_file_lists(false);
        file_io::wait_for_queued_writes();
        assert!(file_io::is_surely_gone(file.parent().unwrap()));
        crate::model::saved_list::save(&key, &plain, before);
        file_io::wait_for_queued_writes();
        assert!(file_io::is_surely_gone(&file));
    }

    /// Risk: "" is kept, and the remembered folder is lost, or "/", and the next start lists the
    /// whole disk.
    #[test]
    fn the_place_remembered_is_one_that_opened() {
        let dir = temp_dir();
        let (x, y) = (dir.join("x"), dir.join("y"));
        for d in [&x, &y] {
            fs::create_dir_all(d).unwrap();
        }
        let kept = Some(std::path::PathBuf::from("/kept"));
        let not_opened = super::Folder::new(kept.clone(), Vec::new(), Vec::new());
        assert_eq!(not_opened.place_to_remember(), kept.as_deref());
        let nothing_kept = super::Folder::new(None, Vec::new(), Vec::new());
        assert_eq!(nothing_kept.place_to_remember(), None);
        let (mut app, ctx) = app_on(&x);
        let x = crate::files::base::paths::real_dir(&x);
        assert_eq!(app.folder.place_to_remember(), Some(x.as_path()));
        app.open_folders(&ctx, vec![x.clone(), y.clone()]);
        app.receive_looked_up(&ctx, std::time::Duration::from_secs(5));
        assert_eq!(app.folder.folders().len(), 2);
        assert_eq!(app.folder.place_to_remember(), Some(x.as_path()));
    }

    /// A change in a folder outside the tree reads nothing again.
    #[test]
    fn subfolders_of_a_tree_are_watched() {
        let base = temp_dir();
        let (top, sub, outside) = (base.join("top"), base.join("top/sub"), base.join("outside"));
        for d in [&sub, &outside] {
            fs::create_dir_all(d).unwrap();
        }
        save_images(&sub, 2, &["a.png"]);
        let (mut app, ctx) = app_on(&top);
        app.folder.include_subfolders(true);
        app.start_listing(&ctx);
        // A part shows the files before its listing ends, which is counted only then.
        let count =
            |n| move |app: &crate::App| app.list.files().len() == n && !app.folder.is_listing();
        wait_until(&mut app, &ctx, count(1));
        // The folders' times are read with the listing, which is to be before the change.
        thread::sleep(std::time::Duration::from_millis(100));
        save_images(&sub, 2, &["b.png"]);
        wait_until(&mut app, &ctx, count(2));
        let listings_before = app.folder.last_listed();
        save_images(&outside, 2, &["c.png"]);
        // The watcher looks once a second.
        thread::sleep(std::time::Duration::from_millis(1500));
        app.poll_background(&ctx);
        app.receive_listing(&ctx, std::time::Duration::from_millis(500));
        assert_eq!(app.folder.last_listed(), listings_before);
    }

    /// Risk: a sync client has a large tree read about once a second.
    #[test]
    fn a_burst_of_changes_is_listed_once_after_a_rest() {
        let dir = temp_dir();
        save_images(&dir, 2, &["a.png"]);
        let (mut app, ctx) = app_on(&dir);
        // As after a listing of a large tree that took a quarter of a second.
        app.folder.rest_until = std::time::Instant::now() + std::time::Duration::from_secs(1);
        let before = app.folder.last_listed();
        for _ in 0..3 {
            app.folder
                .changed_tx
                .send(vec![app.folder.dir.clone()])
                .unwrap();
            app.poll_background(&ctx);
            assert!(!app.folder.is_listing(), "listed during the rest");
            thread::sleep(std::time::Duration::from_millis(100));
        }
        let listed = |app: &crate::App| app.folder.last_listed() > before;
        wait_until(&mut app, &ctx, listed);
        assert!(!run_background_until(&mut app, &ctx, |app| app
            .folder
            .is_listing()));
        assert_eq!(app.folder.last_listed(), before + 1);
    }

    /// Risk: any change reads the whole tree again, which on a share takes minutes.
    #[test]
    fn a_change_in_one_subfolder_reads_only_that_subfolder_again() {
        let dir = temp_dir();
        for sub in ["s1", "s2/deep"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
        }
        save_images(&dir, 2, &["a.png", "s1/b.png", "s2/c.png", "s2/deep/d.png"]);
        let (mut app, ctx) = app_on(&dir);
        app.folder.include_subfolders(true);
        app.start_listing(&ctx);
        let last_listed = |app: &crate::App| app.folder.last_listed();
        let before = last_listed(&app);
        wait_until(&mut app, &ctx, |app| last_listed(app) > before);
        let names = |app: &crate::App| -> Vec<String> {
            let files = app.list.files().iter();
            files.map(|f| f.to_string_lossy().into_owned()).collect()
        };
        assert_eq!(
            names(&app),
            ["a.png", "s1/b.png", "s2/c.png", "s2/deep/d.png"]
        );
        // The test sends the change itself. The real watcher, seeing the change of s1 between these
        // changes, would have it read otherwise.
        (app.folder.watcher_generation).fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // s1 loses its image unseen: only a walk of the whole tree would take it out.
        fs::remove_file(dir.join("s1/b.png")).unwrap();
        fs::remove_file(dir.join("s2/c.png")).unwrap();
        fs::remove_dir_all(dir.join("s2/deep")).unwrap();
        fs::create_dir_all(dir.join("s2/new")).unwrap();
        save_images(&dir, 2, &["s2/e.png", "s2/new/f.png"]);
        // The watcher looks every second, so it would have seen s1 change by now.
        thread::sleep(std::time::Duration::from_millis(1500));
        let changed = vec![dir.join("s2"), dir.join("s2/deep")];
        app.folder.changed_tx.send(changed).unwrap();
        app.folder.rest_until = std::time::Instant::now();
        let before = last_listed(&app);
        wait_until(&mut app, &ctx, |app| last_listed(app) > before);
        assert_eq!(
            names(&app),
            ["a.png", "s1/b.png", "s2/e.png", "s2/new/f.png"]
        );
        // The list is still the tree listed whole, so the next change reads only its subfolder.
        let read = app.folder.listed_as.as_ref().map(|(_, read)| *read);
        assert_eq!(read, Some(super::ListRead::Whole), "its lists are saved");
        // A change of the open folder itself finds s1 no longer as it was read.
        app.folder.changed_tx.send(vec![dir.clone()]).unwrap();
        app.folder.rest_until = std::time::Instant::now();
        let before = last_listed(&app);
        wait_until(&mut app, &ctx, |app| last_listed(app) > before);
        assert_eq!(names(&app), ["a.png", "s2/e.png", "s2/new/f.png"]);
    }

    /// For a test that tells the changes itself.
    fn silence_the_watcher(app: &crate::App) {
        (app.folder.watcher_generation).fetch_add(1, super::Ordering::Relaxed);
    }

    /// Tells that the folders `changed` changed, as the watcher does, and waits until what they ask
    /// for is listed. Returns whether the whole tree was read for them.
    /// Told again when nothing has changed since, they must not read some folders first and then
    /// the whole tree, or a link or a mount that stays has a share's tree read twice at every
    /// change. The list must stay as it was too, so that a second read cannot hide a wrong list
    /// that the first one gave.
    fn read_changes(app: &mut crate::App, ctx: &egui::Context, changed: Vec<PathBuf>) -> bool {
        let read = read_changes_once(app, ctx, changed.clone());
        // The watcher tells no more of a folder that is gone.
        let watched: HashSet<PathBuf> = app.folder.watched.iter().map(|w| w.0.clone()).collect();
        let there: Vec<PathBuf> = changed
            .into_iter()
            .filter(|f| watched.contains(f))
            .collect();
        if !there.is_empty() {
            let listed = app.list.files().to_vec();
            let again = read_changes_once(app, ctx, there.clone());
            assert_ne!(again, WasRead::SomeThenWhole, "{there:?}");
            assert_eq!(app.list.files(), listed, "{there:?}");
        }
        read != WasRead::Some
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum WasRead {
        Some,
        Whole,
        SomeThenWhole,
    }

    fn read_changes_once(
        app: &mut crate::App,
        ctx: &egui::Context,
        changed: Vec<PathBuf>,
    ) -> WasRead {
        app.folder.changed_tx.send(changed).unwrap();
        app.folder.rest_until = std::time::Instant::now();
        assert!(app.folder.changed_on_disk());
        let mut read = None;
        loop {
            let whole =
                app.folder.reads_for_changes(&app.tree_listed_as()) == super::ListingReads::Whole;
            read = Some(match (read, whole) {
                (None, false) => WasRead::Some,
                (None, true) => WasRead::Whole,
                (Some(_), _) => WasRead::SomeThenWhole,
            });
            app.relist_changes(ctx);
            let start = std::time::Instant::now();
            while app.folder.is_listing() {
                assert!(start.elapsed() < std::time::Duration::from_secs(20));
                app.receive_listing(ctx, std::time::Duration::from_millis(10));
            }
            // Some folders read again may need the whole tree instead (`WholeNeeded`).
            if !app.folder.wants_relist() {
                break;
            }
        }
        silence_the_watcher(app);
        read.unwrap()
    }

    /// Opens a tree of its own that holds `files`, small images, and links as `(link, target)`,
    /// with the watcher silenced.
    fn tree_shown(files: &[&str], links: &[(&str, &str)]) -> (TempDir, crate::App, egui::Context) {
        let dir = temp_dir();
        for file in files {
            fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
            image::RgbImage::new(2, 2).save(dir.join(file)).unwrap();
        }
        for (link, target) in links {
            std::os::unix::fs::symlink(target, dir.join(link)).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        app.config.auto_refresh = false;
        app.folder.include_subfolders(true);
        app.start_listing(&ctx);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        silence_the_watcher(&app);
        assert_list_holds_the_tree(&app, "as opened");
        (dir, app, ctx)
    }

    /// A folder that is gone is read as the nearest one above it that is there (#418).
    #[test]
    fn changes_in_two_subfolders_read_only_those_two_again() {
        let files = [
            "a.png",
            "s1/b.png",
            "s2/c.png",
            "s2/deep/er/d.png",
            "s3/e.png",
        ];
        let (dir, mut app, ctx) = tree_shown(&files, &[]);
        for gone in ["s1/b.png", "s2/c.png", "s3/e.png"] {
            fs::remove_file(dir.join(gone)).unwrap();
        }
        fs::remove_dir_all(dir.join("s2/deep")).unwrap();
        save_images(&dir, 2, &["s1/f.png", "s2/g.png"]);
        let changed = vec![dir.join("s1"), dir.join("s2/deep/er")];
        assert!(!read_changes(&mut app, &ctx, changed));
        assert_eq!(
            app.list.files(),
            ["a.png", "s1/f.png", "s2/g.png", "s3/e.png"]
        );
        let mut watched: Vec<_> = app.folder.watched.iter().map(|w| w.0.clone()).collect();
        watched.sort();
        let still_there = ["", "s1", "s2", "s3"].map(|sub| dir.join(sub));
        assert_eq!(watched, still_there);
        // A change in the open folder itself reads it and what is new or changed in it (#423).
        fs::create_dir(dir.join("s4")).unwrap();
        (image::RgbImage::new(2, 2).save(dir.join("s4/h.png"))).unwrap();
        let changed = vec![dir.join("s1"), dir.clone()];
        assert!(!read_changes(&mut app, &ctx, changed));
        assert_list_holds_the_tree(&app, "the open folder read again");
    }

    /// A photo written in place changes no folder. Risk: it keeps its old place in an order by size
    /// or date until F5 (#432).
    #[test]
    fn a_photo_written_in_place_in_a_subfolder_goes_to_its_new_place() {
        use crate::model::{listing::Sort, listing_thread::ListingReads};
        for sort in [Sort::Size, Sort::Modified] {
            let (dir, mut app, ctx) = tree_shown(&["s1/a.png", "s1/b.png", "s2/c.png"], &[]);
            // A decode begun before the images are written tells that they changed since.
            wait_until(&mut app, &ctx, |a| a.list.decodes_pending().is_empty());
            let time = |secs| UNIX_EPOCH + std::time::Duration::from_secs(secs);
            for (name, size) in [("s1/a.png", 10), ("s1/b.png", 20), ("s2/c.png", 30)] {
                image::RgbImage::from_fn(size, size, |x, y| image::Rgb([x as u8, y as u8, 7]))
                    .save(dir.join(name))
                    .unwrap();
                let file = fs::File::open(dir.join(name)).unwrap();
                file.set_modified(time(u64::from(size))).unwrap();
            }
            app.config.sort = sort;
            app.start_listing(&ctx);
            wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
            silence_the_watcher(&app);
            assert_eq!(app.list.files(), ["s1/a.png", "s1/b.png", "s2/c.png"]);
            let decode = |app: &mut crate::App, i: usize| {
                app.list.forget_loaded_images();
                app.request_decode(i, false);
                let is_decoded = |a: &crate::App| a.list.loaded_images().contains_key(&i);
                wait_until(app, &ctx, is_decoded);
            };
            // Nothing is read for them by itself, as Auto refresh is off (`tree_shown`).
            let nothing = ListingReads::default();
            decode(&mut app, 0);
            assert_eq!(app.folder.changes_seen.reads, nothing);

            image::RgbImage::from_fn(40, 40, |x, y| image::Rgb([x as u8, y as u8, 7]))
                .save(dir.join("s1/a.png"))
                .unwrap();
            decode(&mut app, 0);
            let written = ListingReads::folders_of([&dir.join("s1/a.png")]);
            assert_eq!(app.folder.changes_seen.reads, written, "{sort:?}");
            let read_whole = read_changes(&mut app, &ctx, vec![dir.join("s1")]);
            assert!(!read_whole, "the whole tree");
            assert_eq!(app.list.files(), ["s1/b.png", "s2/c.png", "s1/a.png"]);
            decode(&mut app, 2);
            assert_eq!(app.folder.changes_seen.reads, nothing, "asked for again");
        }
    }

    /// Risk: a hidden folder that no link leads to any more, read on its own, brings its images
    /// into the list.
    #[test]
    fn a_folder_told_late_that_left_the_tree_stays_out_of_the_list() {
        let files = ["s1/a.png", "s2/b.png", "s2/.hidden/c.png"];
        let (dir, mut app, ctx) = tree_shown(&files, &[]);
        save_images(&dir, 2, &["s2/d.png"]);
        let changed = vec![dir.join("s1"), dir.join("s2/.hidden")];
        assert!(!read_changes(&mut app, &ctx, changed));
        assert_eq!(app.list.files(), ["s1/a.png", "s2/b.png", "s2/d.png"]);
    }

    /// Risk: an Undo of a delete in one subfolder leaves the size without the photo it put back.
    #[test]
    fn subfolders_read_again_sum_the_folder_anew() {
        let (dir, mut app, ctx) = tree_shown(&["s1/a.png", "s2/b.png"], &[]);
        let total = |a: &crate::App| a.status_bar.folder_total();
        wait_until(&mut app, &ctx, |a| total(a).is_some());
        let mut want = total(&app).unwrap();
        let mut add = |name: &str| {
            want += fs::copy(dir.join("s1/a.png"), dir.join(name)).unwrap();
            want
        };
        let sum = add("s1/c.png");
        read_changes(&mut app, &ctx, vec![dir.join("s1"), dir.join("s2")]);
        wait_until(&mut app, &ctx, |a| total(a) == Some(sum));
        let sum = add("s1/d.png");
        read_changes(&mut app, &ctx, vec![dir.join("s1")]);
        wait_until(&mut app, &ctx, |a| total(a) == Some(sum));
        let sum = add("s2/e.png");
        let asked = super::ListingReads::Folders([dir.join("s2")].into());
        assert!(app.folder.read_again(asked).is_some());
        wait_until(&mut app, &ctx, |a| total(a) == Some(sum));
    }

    /// Risk: a photo written every second into a large tree leaves the size unknown for good, and
    /// its files looked at all the time.
    #[test]
    fn changes_faster_than_a_sum_leave_it_to_end() {
        let clock = threads::TestClock::on_this_thread();
        let second = std::time::Duration::from_secs(1);
        let (dir, mut app, ctx) = tree_shown(&["s1/a.png", "s2/b.png"], &[]);
        wait_until(&mut app, &ctx, |a| a.status_bar.folder_total().is_some());
        let mut want = app.status_bar.folder_total().unwrap();
        // The sum under way is the test's, and takes ten changes.
        let (sums, rx) = mpsc::channel();
        app.status_bar
            .folder_size()
            .sum_again(super::Receiving::of(rx));
        let mut change = |app: &mut crate::App, n: usize| {
            let new = dir.join(format!("s1/n{n}.png"));
            want += fs::copy(dir.join("s1/a.png"), new).unwrap();
            read_changes_once(app, &ctx, vec![dir.join("s1")]);
            app.poll_background(&ctx);
            clock.advance(second);
            want
        };
        for n in 0..10 {
            change(&mut app, n);
            sums.send(1).expect("a change dropped the sum under way");
        }
        drop(sums);
        app.poll_background(&ctx);
        assert_eq!(app.status_bar.folder_total(), Some(10));
        // It took ten seconds, so the next one starts after forty, whatever changes meanwhile.
        for n in 10..49 {
            change(&mut app, n);
            assert!(!app.status_bar.is_summing_the_folder(), "after change {n}");
            assert_eq!(app.status_bar.folder_total(), Some(10));
        }
        clock.advance(second);
        let want = change(&mut app, 49);
        wait_until(&mut app, &ctx, |a| {
            !a.status_bar.is_summing_the_folder() && a.status_bar.folder_total() == Some(want)
        });
    }

    /// Risk: a sum beside the read misses a file written after the sum passed its folder and before
    /// the read came to it.
    #[test]
    fn a_sum_owed_starts_after_the_read_that_runs() {
        // The time stands still, so no sum rests, and only the read holds it back.
        let _clock = threads::TestClock::on_this_thread();
        let (dir, mut app, ctx) = tree_shown(&["s1/a.png", "s2/b.png"], &[]);
        app.config.auto_refresh = false;
        wait_until(&mut app, &ctx, |a| {
            !a.folder.is_listing() && a.status_bar.folder_total().is_some()
        });
        let mut want = app.status_bar.folder_total().unwrap();
        for is_summing_already in [false, true] {
            let new = dir.join(format!("s1/{is_summing_already}.png"));
            want += fs::copy(dir.join("s1/a.png"), new).unwrap();
            let (sums, rx) = mpsc::channel();
            if is_summing_already {
                app.status_bar
                    .folder_size()
                    .sum_again(super::Receiving::of(rx));
            }
            let asked = super::ListingReads::Folders([dir.join("s1")].into());
            assert!(app.folder.read_again(asked).is_some());
            app.poll_background(&ctx);
            drop(sums);
            app.receive_sizes();
            app.sum_folder_when_owed(&ctx);
            assert!(app.folder.is_listing());
            assert!(!app.status_bar.is_summing_the_folder(), "beside the read");
            // Looked at in the frame that takes the read, as the sum may be done by the next one.
            wait_until(&mut app, &ctx, |a| {
                let is_read = !a.folder.is_listing();
                let is_summing = a.status_bar.is_summing_the_folder();
                assert!(!is_read || is_summing, "not after the read");
                is_read
            });
            wait_until(&mut app, &ctx, |a| !a.status_bar.is_summing_the_folder());
            assert_eq!(app.status_bar.folder_total(), Some(want));
        }
    }

    /// Risk: the size keeps files that went while it was summed, also when the sum is done before a
    /// frame sees it.
    #[test]
    fn a_delete_and_its_undo_beside_a_sum_end_with_the_right_size() {
        use jobs::JobWrites;
        // The time stands still, so no sum owed rests, and only the delete holds it back.
        let _clock = threads::TestClock::on_this_thread();
        let (dir, mut app, ctx) = tree_shown(&["s1/a.png", "s2/b.png"], &[]);
        // Only what the operations ask for is read.
        app.config.auto_refresh = false;
        let ends = |app: &mut crate::App, want: u64| {
            wait_until(app, &ctx, |a| {
                !a.status_bar.is_summing_the_folder() && a.status_bar.folder_total() == Some(want)
            });
        };
        let (a, away) = (dir.join("s1/a.png"), dir.with_extension("away"));
        let one = fs::metadata(&a).unwrap().len();
        ends(&mut app, 2 * one);
        for (counted, is_job_seen) in [(2 * one, true), (one, true), (one, false)] {
            // The delete starts, and tells what it frees, beside a sum of the test's. A short one
            // is over before a frame sees its job.
            let (sums, rx) = mpsc::channel();
            app.status_bar
                .folder_size()
                .sum_again(super::Receiving::of(rx));
            let job = is_job_seen
                .then(|| app.start_job_of("Deleting", 1, JobWrites::TheFiles, vec![a.clone()]));
            app.status_bar.freed_sender().send(one).unwrap();
            if job.is_none() {
                fs::rename(&a, &away).unwrap();
            }
            app.poll_background(&ctx);
            sums.send(counted).unwrap();
            drop(sums);
            if job.is_some() {
                for _ in 0..3 {
                    app.poll_background(&ctx);
                    assert!(!app.status_bar.is_summing_the_folder(), "summed beside it");
                }
                assert_eq!(app.status_bar.folder_total(), Some(counted - one));
                fs::rename(&a, &away).unwrap();
            }
            drop(job);
            ends(&mut app, one);
            // The Undo puts the file back beside a sum that has not counted it.
            let (sums, rx) = mpsc::channel();
            app.status_bar
                .folder_size()
                .sum_again(super::Receiving::of(rx));
            fs::rename(&away, &a).unwrap();
            let undone = super::ListingReads::folders_of([&a]);
            assert!(app.folder.read_again(undone).is_some());
            wait_until(&mut app, &ctx, |a| {
                !a.folder.is_listing() && !a.folder.wants_relist()
            });
            sums.send(one).unwrap();
            drop(sums);
            ends(&mut app, 2 * one);
        }
        // A whole read beside a delete, whose sum counts a file that then goes.
        let job = app.start_job_of("Deleting", 1, JobWrites::TheFiles, vec![a.clone()]);
        app.start_listing(&ctx);
        // Owed at once, as the delete may end before the next frame.
        assert!(app.status_bar.folder_size().owes_a_sum());
        ends(&mut app, 2 * one);
        let (sums, rx) = mpsc::channel();
        app.status_bar.sum_folder(rx);
        sums.send(2 * one).unwrap();
        drop(sums);
        app.poll_background(&ctx);
        assert_eq!(app.status_bar.folder_total(), Some(2 * one));
        fs::remove_file(&a).unwrap();
        drop(job);
        ends(&mut app, one);
    }

    /// Bytes that a delete in the folder before tells late are not taken off the list opened since.
    #[test]
    fn files_gone_leave_the_size_of_every_kind_of_list() {
        use jobs::JobWrites;
        let ends = |app: &mut crate::App, ctx: &egui::Context, want: u64| {
            assert!(
                run_background_until(app, ctx, |a| {
                    !a.status_bar.is_summing_the_folder()
                        && a.status_bar.folder_total() == Some(want)
                }),
                "{:?} files, {:?}, not {want}",
                app.list.files(),
                app.status_bar.folder_total()
            );
        };
        let (dir, mut app, ctx) = tree_shown(&["s1/a.png", "s2/b.png", "s2/c.png"], &[]);
        let one = fs::metadata(dir.join("s1/a.png")).unwrap().len();
        ends(&mut app, &ctx, 3 * one);
        let away = temp_dir();
        app.transfer(
            file_io::PickedFiles::new(vec![dir.join("s1/a.png")]),
            away.to_path_buf(),
            file_io::Transfer::Move,
        );
        ends(&mut app, &ctx, 2 * one);
        wait_until(&mut app, &ctx, |a| !a.working());
        fs::copy(away.join("a.png"), dir.join("s1/a.png")).unwrap();
        let list = dir.join("list.gqv");
        let (a, b) = (dir.join("s1/a.png"), dir.join("s2/b.png"));
        let text = format!(
            "#Geeqie collection\n\"{}\"\n\"{}\"\n",
            a.display(),
            b.display()
        );
        fs::write(&list, text).unwrap();
        for (places, all) in [(vec![dir.join("s1"), dir.join("s2")], 3), (vec![list], 2)] {
            let told_of_before = app.status_bar.freed_sender();
            app.open_folders(&ctx, places);
            app.receive_looked_up(&ctx, std::time::Duration::from_secs(5));
            ends(&mut app, &ctx, all * one);
            assert!(told_of_before.send(one).is_err(), "taken off the next list");
            let job = app.start_job_of("Deleting", 1, JobWrites::TheFiles, vec![a.clone()]);
            app.start_listing(&ctx);
            wait_until(&mut app, &ctx, |a| {
                !a.folder.is_listing() && !a.status_bar.is_summing_the_folder()
            });
            // The file goes, and leaves the list, after the read's sum counted it.
            fs::rename(&a, away.join("a.png")).unwrap();
            let at = app
                .list
                .files()
                .iter()
                .position(|f| f.as_encoded_bytes().ends_with(b"a.png"));
            app.remove_indices(&ctx, &[at.unwrap()]);
            drop(job);
            ends(&mut app, &ctx, (all - 1) * one);
            fs::rename(away.join("a.png"), &a).unwrap();
        }
    }

    #[test]
    fn subfolders_read_again_are_in_the_saved_list() {
        let _lists = saved_lists_held();
        let (dir, mut app, ctx) = tree_shown(&["s1/a.png", "s2/b.png"], &[]);
        app.set_remember_file_lists(true);
        fs::copy(dir.join("s1/a.png"), dir.join("s1/c.png")).unwrap();
        assert!(!read_changes(&mut app, &ctx, vec![dir.join("s1")]));
        let c = &app.config;
        let order = (c.sort, c.sort_ascending, c.sort_case_sensitive);
        let key = crate::model::saved_list::ListKey::of(&dir, true, app.config.show_hidden, order);
        // The list is saved after it is shown, so the test waits for the file.
        assert!((0..250).any(|_| {
            file_io::wait_for_queued_writes();
            let rows = crate::model::saved_list::read(&key);
            rows.is_some_and(|r| r.files() == ["s1/a.png", "s1/c.png", "s2/b.png"]) || {
                thread::sleep(std::time::Duration::from_millis(20));
                false
            }
        }));
        app.set_remember_file_lists(false);
        file_io::wait_for_queued_writes();
    }

    /// Risk: each new photo in a subfolder of 100,000 on a share has every one of them looked at. A
    /// share that keeps no identities, as cifs, has every image looked at in an order by time or
    /// size.
    #[test]
    fn a_folder_read_again_looks_at_each_image_once() {
        use crate::model::listing::{FILES_LOOKED_AT, FolderReadWhole, Sort, Types};
        let files = ["s/a.png", "s/b.png", "s/c.png"];
        let (dir, app, _ctx) = tree_shown(&files, &[]);
        let before = app.list.listed_names();
        let (new, taken) = (dir.join("s/d.png"), dir.join("s/new.png"));
        fs::copy(dir.join("s/a.png"), &new).unwrap();
        fs::copy(dir.join("s/a.png"), &taken).unwrap();
        fs::rename(&taken, dir.join("s/b.png")).unwrap();
        let mut now = tree_on_disk(&app).0;
        now.sort();
        let unknown = |names: &[super::ListedName]| -> Vec<super::ListedName> {
            names.iter().map(|(name, _)| (name.clone(), None)).collect()
        };
        let without = (unknown(&now), unknown(&before));
        // On a local disk, on a share, and on a share without identities.
        let looks_in = [
            (Sort::Name, [0, 0, 0]),
            (Sort::Modified, [4, 2, 4]),
            (Sort::Created, [4, 2, 4]),
            (Sort::Size, [4, 2, 4]),
            (Sort::ExifOriginal, [2, 2, 1]),
            (Sort::ExifDigitized, [2, 2, 1]),
        ];
        let cases = [
            (false, (&now, &before)),
            (true, (&now, &before)),
            (true, (&without.0, &without.1)),
        ];
        for (by, k, looks) in looks_in
            .iter()
            .flat_map(|(by, looks)| (0..3).map(|k| (*by, k, looks[k])))
        {
            let (on_a_share, (now, before)) = cases[k];
            let mut parts = app.parts_from((by, true, true), Default::default());
            // The list is in this order already.
            parts.to_sort_anew.clear();
            let mut sent = parts.parts_sent();
            sent.on_a_share = on_a_share;
            let read = FolderReadWhole {
                images: now,
                folder: Path::new("s"),
                dirs: &[],
                unseen: Some(&[]),
                types: Types::of(&new),
            };
            sent.listed_before.note_folder(&read, &mut sent.read_whole);
            FILES_LOOKED_AT.set(0);
            assert_eq!(sent.next_part(now).unwrap().rows.files(), ["s/d.png"]);
            let keys = sent.keys_again(now, before);
            assert_eq!(FILES_LOOKED_AT.get(), looks, "{by:?}, case {k}");
            assert_eq!(keys.iter().flatten().count(), looks, "{by:?}, case {k}");
        }
    }

    #[test]
    fn a_photo_replaced_in_a_subfolder_moves_in_an_exif_order() {
        let files = ["s1/a.jpg", "s1/b.jpg", "s2/c.jpg"];
        let (dir, mut app, ctx) = tree_shown(&files, &[]);
        app.config.sort = listing::Sort::ExifOriginal;
        app.sort_changed(&ctx);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(app.list.files(), files);
        let exif = exif_with_every_row();
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
        jpeg.extend(u16::try_from(exif.len() + 2).unwrap().to_be_bytes());
        jpeg.extend(&exif);
        // The rest of a JPEG, after its start.
        jpeg.extend(&fs::read(dir.join("s1/a.jpg")).unwrap()[2..]);
        fs::write(dir.join("new"), &jpeg).unwrap();
        fs::rename(dir.join("new"), dir.join("s1/b.jpg")).unwrap();
        // A photo with a date comes before those without one.
        assert!(!read_changes(&mut app, &ctx, vec![dir.join("s1")]));
        assert_eq!(app.list.files(), ["s1/b.jpg", "s1/a.jpg", "s2/c.jpg"]);
    }

    /// What it was to read is forgotten.
    #[test]
    fn a_listing_of_some_folders_that_broke_has_the_whole_tree_read() {
        let (dir, mut app, ctx) = tree_shown(&["s1/a.png", "s2/b.png"], &[]);
        app.start_listing_of(&ctx, super::ListingReads::Folders([dir.join("s1")].into()));
        let (tx, rx) = mpsc::channel::<super::Listed>();
        app.folder.hold_listing(rx);
        drop(tx);
        app.receive_listing(&ctx, std::time::Duration::ZERO);
        fs::remove_file(dir.join("s1/a.png")).unwrap();
        assert!(read_changes(&mut app, &ctx, vec![dir.join("s2")]));
        assert_list_holds_the_tree(&app, "read whole");
    }

    /// The link and the folder lie in different subfolders, and a read of the link's folder alone
    /// does not walk the folder it leads to.
    #[test]
    fn a_folder_reached_by_a_link_alone_has_the_whole_tree_read() {
        let files = ["s1/a.png", "s2/.hidden/b.png", "s3/c.png"];
        let (dir, mut app, ctx) = tree_shown(&files, &[]);
        assert_eq!(app.list.files(), ["s1/a.png", "s3/c.png"]);
        let link = dir.join("s1/in");
        std::os::unix::fs::symlink("../s2/.hidden", &link).unwrap();
        let changed = || vec![dir.join("s1"), dir.join("s3")];
        assert!(read_changes(&mut app, &ctx, changed()));
        assert_eq!(
            app.list.files(),
            ["s1/a.png", "s2/.hidden/b.png", "s3/c.png"]
        );
        fs::remove_file(&link).unwrap();
        assert!(read_changes(&mut app, &ctx, changed()));
        assert_eq!(app.list.files(), ["s1/a.png", "s3/c.png"]);
        // Without such a folder, only the folders that changed are read again.
        assert!(!read_changes(&mut app, &ctx, changed()));
    }

    /// It may give a folder a second name, whose images would be listed twice. An automount that
    /// goes and comes back has the tree read no more.
    #[test]
    fn a_mount_made_below_the_tree_has_it_read_whole_once() {
        let (dir, mut app, ctx) = tree_shown(&["s1/a.png", "s2/b.png"], &[]);
        let mut read = |sub: &str, mounted: Option<&str>| {
            crate::files::base::mounts::test_mount(&dir.join(sub), mounted);
            read_changes(&mut app, &ctx, vec![dir.join("s1")])
        };
        let one = [
            read("s2", Some("nfs")),
            read("s2", None),
            read("s2", Some("nfs")),
        ];
        // Another one is new, though it is of the same type and the first is gone, which is still
        // known when it comes back.
        let two = [
            read("s2", None),
            read("s1", Some("nfs")),
            read("s2", Some("nfs")),
        ];
        read("s2", None);
        read("s1", None);
        assert_eq!((one, two), ([true, false, false], [false, true, false]));
    }

    #[test]
    fn the_rest_counts_the_read_that_found_the_whole_tree_needed() {
        use std::time::Duration;
        let (dir, mut app, ctx) = tree_shown(&["s1/a.png"], &[]);
        let (tx, rx) = mpsc::channel();
        app.folder.hold_listing(rx);
        let needed = super::Listed {
            found: Err(super::NothingFound::WholeNeeded),
            read_in: Duration::from_secs(10),
        };
        tx.send(needed).unwrap();
        app.receive_listing(&ctx, Duration::ZERO);
        let rest = |app: &crate::App| {
            (app.folder.rest_until).saturating_duration_since(std::time::Instant::now())
        };
        read_changes_once(&mut app, &ctx, vec![dir.join("s1")]);
        assert!(rest(&app) > Duration::from_secs(35), "{:?}", rest(&app));
        // The listing after that rests for itself alone.
        read_changes_once(&mut app, &ctx, vec![dir.join("s1")]);
        assert!(rest(&app) < Duration::from_secs(35), "{:?}", rest(&app));
    }

    /// Whatever changes in the folders of a tree, the list then holds what a walk of the whole tree
    /// finds, each image once, in its place and with what it is sorted by now. A change is told as
    /// the watcher tells it, by the folders whose time changed or that are gone.
    #[test]
    fn the_changed_folders_read_again_give_the_list_of_the_whole_tree() {
        use crate::support::test_support::Seeded;
        use listing::Sort;
        for seed in 1..=20 {
            let files = [
                "a.png",
                "s0/b.png",
                "s1/d1/c.png",
                "s2/.h/d.png",
                "s3/e.png",
            ];
            let (dir, mut app, ctx) = tree_shown(&files, &[]);
            let orders = [Sort::Name, Sort::Modified, Sort::Size, Sort::Created];
            let sort = orders[usize::try_from(seed).unwrap() % orders.len()];
            let order = (sort, seed % 3 == 0, true);
            (app.config.sort, app.config.sort_ascending) = (order.0, order.1);
            app.config.sort_case_sensitive = order.2;
            app.sort_changed(&ctx);
            wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
            let mut random = Seeded::new(seed);
            let mut whole = 0;
            for step in 0..25 {
                let mut changed: Vec<PathBuf> = Vec::new();
                for change in 0..=random.below(3) {
                    // With a link in the tree, a change in the open folder reads it whole, so half
                    // of the trees get none.
                    let links = seed % 2 == 0;
                    changed.extend(change_the_tree(&dir, &mut random, (step, change), links));
                }
                if changed.is_empty() {
                    continue;
                }
                whole += usize::from(read_changes(&mut app, &ctx, changed.clone()));
                let at = format!("seed {seed}, step {step}, changed {changed:?}");
                assert_list_holds_the_tree(&app, &at);
                assert_keys_of_now(&app, order, &at);
                let read: HashSet<PathBuf> = walk_of(&app)
                    .flatten()
                    .map(|(rel, ..)| dir.join(rel))
                    .collect();
                let watched: HashSet<PathBuf> =
                    app.folder.watched.iter().map(|w| w.0.clone()).collect();
                assert_eq!(watched, read, "the folders watched: {at}");
            }
            assert!(whole < 25, "seed {seed} only read the whole tree");
        }
    }

    /// With what each image is sorted by as its file is now.
    fn assert_keys_of_now(app: &crate::App, order: (listing::Sort, bool, bool), at: &str) {
        let (dir, rows) = (app.folder.dir(), app.list.rows());
        assert_eq!(rows.order(), Some(order), "{at}");
        let names: Vec<&OsString> = rows.files().iter().collect();
        assert_in_order(dir, &names, order, at);
        for (i, name) in names.iter().enumerate() {
            let now = order
                .0
                .looks_at_files()
                .then(|| sort_key_of(dir, name, order.0));
            assert_eq!(rows.key(i), now.as_ref(), "{name:?}: {at}");
        }
    }

    /// Risk: images are listed at both names of a folder renamed and linked to, or what a link
    /// leads to is missed because the folder that holds the link did not change.
    #[test]
    fn a_link_in_a_folders_place_and_one_that_led_nowhere_give_the_whole_list() {
        use std::os::unix::fs::symlink;
        let (dir, mut app, ctx) = tree_shown(&["s1/d/a.png", "s2/b.png"], &[]);
        fs::rename(dir.join("s1/d"), dir.join("s2/k")).unwrap();
        symlink("../s2/k", dir.join("s1/d")).unwrap();
        // The watcher tells s1 itself first when it comes to it.
        let changed = vec![dir.join("s1/d"), dir.join("s2")];
        assert!(!read_changes(&mut app, &ctx, changed));
        assert_eq!(app.list.files(), ["s2/b.png", "s2/k/a.png"]);

        symlink("../.h", dir.join("s1/to")).unwrap();
        assert!(!read_changes(&mut app, &ctx, vec![dir.join("s1")]));
        fs::create_dir(dir.join(".h")).unwrap();
        (image::RgbImage::new(2, 2).save(dir.join(".h/c.png"))).unwrap();
        assert!(read_changes(&mut app, &ctx, vec![dir.clone()]));
        assert_eq!(app.list.files(), [".h/c.png", "s2/b.png", "s2/k/a.png"]);

        let (dir, mut app, ctx) = tree_shown(&["s1/a.png", "s2/b.png"], &[]);
        symlink("../.h", dir.join("s2/to")).unwrap();
        read_changes(&mut app, &ctx, vec![dir.join("s2")]);
        fs::rename(dir.join("s1"), dir.join(".h")).unwrap();
        read_changes(&mut app, &ctx, vec![dir.join("s1")]);
        assert_eq!(app.list.files(), [".h/a.png", "s2/b.png"]);

        let (dir, mut app, ctx) = tree_shown(&["a.png", "b.png", "s1/c.png"], &[]);
        symlink("../b.png", dir.join("s1/d.png")).unwrap();
        read_changes(&mut app, &ctx, vec![dir.join("s1")]);
        assert_eq!(app.list.files(), ["a.png", "b.png", "s1/c.png", "s1/d.png"]);
        fs::remove_file(dir.join("b.png")).unwrap();
        read_changes(&mut app, &ctx, vec![dir.clone()]);
        assert_eq!(app.list.files(), ["a.png", "s1/c.png"]);

        // The same below a subfolder, when only that one is told.
        let (dir, mut app, ctx) = tree_shown(&["s1/b.png", "s1/d/c.png"], &[]);
        symlink("../b.png", dir.join("s1/d/e.png")).unwrap();
        symlink("../.h", dir.join("s1/d/to")).unwrap();
        read_changes(&mut app, &ctx, vec![dir.join("s1/d")]);
        assert_eq!(app.list.files(), ["s1/b.png", "s1/d/c.png", "s1/d/e.png"]);
        fs::remove_file(dir.join("s1/b.png")).unwrap();
        fs::create_dir(dir.join("s1/.h")).unwrap();
        (image::RgbImage::new(2, 2).save(dir.join("s1/.h/f.png"))).unwrap();
        read_changes(&mut app, &ctx, vec![dir.join("s1")]);
        assert_eq!(app.list.files(), ["s1/.h/f.png", "s1/d/c.png"]);
    }

    /// Makes one random change in the tree at `dir`, with names made of the numbers `at`, and
    /// returns the folders to tell as changed: those whose time it changed, and those that it
    /// removed.
    fn change_the_tree(
        dir: &Path,
        random: &mut crate::support::test_support::Seeded,
        at: (usize, usize),
        links: bool,
    ) -> Vec<PathBuf> {
        let mut folders = vec![dir.to_path_buf()];
        let mut todo = vec![dir.to_path_buf()];
        while let Some(folder) = todo.pop() {
            for entry in fs::read_dir(&folder).unwrap().flatten() {
                if entry.file_type().unwrap().is_dir() {
                    todo.push(entry.path());
                    folders.push(entry.path());
                }
            }
        }
        folders.sort();
        let folder = folders[random.below(folders.len())].clone();
        let other = folders[random.below(folders.len())].clone();
        let new = |kind: &str| format!("{kind}{}-{}", at.0, at.1);
        // The open folder itself stays.
        let is_kept = |f: &PathBuf| f == dir;
        let above = |f: &PathBuf| f.parent().unwrap().to_path_buf();
        let mut names: Vec<PathBuf> = (fs::read_dir(&folder).unwrap().flatten())
            .filter(|e| !e.file_type().unwrap().is_dir())
            .map(|e| e.path())
            .collect();
        names.sort();
        match random.below(12) {
            0 | 1 => {
                let image = folder.join(new("i") + ".png");
                image::RgbImage::new(2, 2).save(image).unwrap();
                vec![folder]
            }
            2 => {
                let sub = folder.join(new("d"));
                fs::create_dir(&sub).unwrap();
                save_images(&sub, 2, &["n.png"]);
                vec![folder]
            }
            3 if !is_kept(&folder) && !other.starts_with(&folder) => {
                fs::rename(&folder, other.join(new("m"))).unwrap();
                vec![above(&folder), folder, other]
            }
            4 if !is_kept(&folder) => {
                fs::remove_dir_all(&folder).unwrap();
                vec![above(&folder), folder]
            }
            5 if links => {
                std::os::unix::fs::symlink(&other, folder.join(new("l"))).unwrap();
                vec![folder]
            }
            // Two folders swap names, and only those that hold them are told.
            8 if !is_kept(&folder)
                && !is_kept(&other)
                && !other.starts_with(&folder)
                && !folder.starts_with(&other) =>
            {
                let aside = dir.join("aside");
                fs::rename(&folder, &aside).unwrap();
                fs::rename(&other, &folder).unwrap();
                fs::rename(&aside, &other).unwrap();
                vec![dir.to_path_buf(), above(&folder), above(&other)]
            }
            // Another folder with the same modification time takes its place, as `cp -a` makes.
            9 if !is_kept(&folder) => {
                let time = fs::metadata(&folder).unwrap().modified().unwrap();
                fs::remove_dir_all(&folder).unwrap();
                fs::create_dir(&folder).unwrap();
                let image = folder.join(new("c") + ".png");
                image::RgbImage::new(2, 2).save(image).unwrap();
                let made = fs::File::open(&folder).unwrap();
                made.set_modified(time).unwrap();
                vec![above(&folder)]
            }
            // It moves, and a link at its old name leads to the new one.
            10 if links && !is_kept(&folder) && !other.starts_with(&folder) => {
                let to = other.join(new("k"));
                fs::rename(&folder, &to).unwrap();
                std::os::unix::fs::symlink(&to, &folder).unwrap();
                vec![above(&folder), other]
            }
            // An image is saved over, by another file that takes its name or in place, where the
            // folder is told for another change in it.
            how @ (6 | 7) => {
                let Some(image) = names.iter().rfind(|n| n.is_file()) else {
                    return Vec::new();
                };
                let size = u32::try_from(3 + at.0 * 3 + at.1).unwrap();
                let written = match how {
                    6 => folder.join("new.tmp"),
                    _ => image.clone(),
                };
                image::RgbImage::new(size, size)
                    .save_with_format(&written, image::ImageFormat::Png)
                    .unwrap();
                fs::rename(&written, image).unwrap();
                vec![folder]
            }
            _ => {
                let Some(first) = names.first() else {
                    return Vec::new();
                };
                fs::remove_file(first).unwrap();
                vec![folder]
            }
        }
    }

    /// Risk: the name keeps the identity of the file it held, and every decode of the new file is
    /// dropped as another file's until F5.
    #[test]
    fn a_subfolder_read_again_gives_a_name_its_new_file() {
        let dir = temp_dir();
        fs::create_dir_all(dir.join("s2")).unwrap();
        save_images(&dir, 4, &["s2/a.png"]);
        save_images(&dir, 6, &["s2/b.png"]);
        let (mut app, ctx) = app_on(&dir);
        app.folder.include_subfolders(true);
        app.start_listing(&ctx);
        let last_listed = |app: &crate::App| app.folder.last_listed();
        let before = last_listed(&app);
        wait_until(&mut app, &ctx, |a| last_listed(a) > before);
        (app.folder.watcher_generation).fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(app.list.files(), ["s2/a.png", "s2/b.png"]);
        let identity = app.list.identity(0);
        assert!(identity.is_some(), "the listing gave no identity");
        app.refill_preload();
        let size = |a: &crate::App| a.list.loaded_images().get(&0).map(|s| s.original_size);
        wait_until(&mut app, &ctx, |a| size(a) == Some([4, 4]));
        for (from, to) in [("a.png", "c.png"), ("b.png", "a.png"), ("c.png", "b.png")] {
            fs::rename(dir.join("s2").join(from), dir.join("s2").join(to)).unwrap();
        }
        app.folder.changed_tx.send(vec![dir.join("s2")]).unwrap();
        app.folder.rest_until = std::time::Instant::now();
        let before = last_listed(&app);
        wait_until(&mut app, &ctx, |a| last_listed(a) > before);
        assert_ne!(
            app.list.identity(0),
            identity,
            "s2/a.png keeps the old file's identity"
        );
        assert_ne!(size(&app), Some([4, 4]), "s2/a.png shows the photo it held");
        wait_until(&mut app, &ctx, |a| size(a) == Some([6, 6]));
    }

    /// Risk: a new image in a subfolder never comes into the list.
    #[test]
    fn a_part_sent_while_the_window_waits_for_the_listing_is_taken() {
        let dir = temp_dir();
        fs::create_dir_all(dir.join("s")).unwrap();
        save_images(&dir, 2, &["s/a.png"]);
        let (mut app, ctx) = app_on(&dir);
        app.folder.include_subfolders(true);
        app.start_listing(&ctx);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        (app.folder.watcher_generation).fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        save_images(&dir, 2, &["s/b.png"]);
        app.folder.changed_tx.send(vec![dir.join("s")]).unwrap();
        assert!(app.folder.changed_on_disk());
        app.relist_changes(&ctx);
        // The thread sends the part and the end while the window waits here.
        app.receive_listing(&ctx, std::time::Duration::from_secs(10));
        assert!(!app.folder.is_listing());
        assert_eq!(app.list.files(), ["s/a.png", "s/b.png"]);
    }

    #[test]
    fn a_name_taken_in_one_window_has_only_that_window_read_its_folder() {
        let base = temp_dir();
        let (one, other) = (base.join("one"), base.join("other"));
        for dir in [&one, &other] {
            fs::create_dir_all(dir).unwrap();
            save_images(dir, 2, &["a.png"]);
        }
        let (mut first, ctx) = app_on(&one);
        let (mut second, other_ctx) = app_on(&other);
        let listed = first.listed_file(0);
        // Made before the old one goes, so it has another inode.
        fs::write(one.join("new"), "new").unwrap();
        fs::rename(one.join("new"), one.join("a.png")).unwrap();
        assert!(listed.check().is_err());
        second.poll_background(&other_ctx);
        assert!(
            !second.folder.is_listing(),
            "the other window read its folder"
        );
        first.poll_background(&ctx);
        assert!(first.folder.is_listing());
    }

    /// The rest is measured from the time the thread took, not from the start to the frame that
    /// took the list. Risk: a window on another workspace that takes a list an hour late rests four
    /// hours. The clock stands still but for that wait (#387).
    #[test]
    fn the_rest_after_a_listing_does_not_count_the_time_the_window_was_not_drawn() {
        let dir = temp_dir();
        save_images(&dir, 2, &["a.png"]);
        let (mut app, ctx) = app_on(&dir);
        let before = app.folder.last_listed();
        use crate::support::threads::{Receiving, TestClock, Took};
        use std::time::Duration;
        let clock = TestClock::on_this_thread();
        app.start_listing(&ctx);
        // The thread is done, and the window takes its answer half a second later.
        let Took::Answer(listed) = app.folder.listing_rx.wait(Duration::from_secs(5)) else {
            panic!("no listing");
        };
        clock.advance(Duration::from_millis(500));
        let (tx, rx) = mpsc::channel();
        tx.send(listed).unwrap();
        app.folder.listing_rx = Receiving::of(rx);
        let listed = |app: &crate::App| app.folder.last_listed() > before;
        wait_until(&mut app, &ctx, listed);
        let rest = app.folder.rest_until.saturating_duration_since(clock.now());
        assert_eq!(rest, Duration::ZERO);
    }

    /// Risk: a sync client that writes into a tree grows the list of changes during a long rest
    /// (#291).
    #[test]
    fn changes_seen_between_listings_keep_each_folder_once() {
        use crate::model::listing_thread::{ListingReads, MOST_FOLDERS_READ_AGAIN};
        let dir = contract_folder();
        let (mut app, _ctx) = app_on(&dir);
        silence_the_watcher(&app);
        // A folder outside the open one, told late by the watcher of another, starts nothing.
        let elsewhere = dir.parent().unwrap().join("elsewhere");
        app.folder.changed_tx.send(vec![elsewhere]).unwrap();
        assert!(!app.folder.changed_on_disk());
        let changed = vec![dir.join("s2/a"), dir.join("s2/b/c")];
        for _ in 0..1000 {
            app.folder.changed_tx.send(changed.clone()).unwrap();
            assert!(app.folder.changed_on_disk());
        }
        let both = ListingReads::Folders(changed.into_iter().collect());
        assert_eq!(app.folder.changes_seen.reads, both);
        let many = |n: usize| (0..n).map(|i| dir.join(format!("s{i}"))).collect();
        app.folder.changes_seen = Default::default();
        app.folder
            .changed_tx
            .send(many(MOST_FOLDERS_READ_AGAIN))
            .unwrap();
        app.folder.receive_changes();
        assert_ne!(app.folder.changes_seen.reads, ListingReads::Whole);
        app.folder
            .changed_tx
            .send(many(MOST_FOLDERS_READ_AGAIN + 1))
            .unwrap();
        app.folder.receive_changes();
        assert_eq!(app.folder.changes_seen.reads, ListingReads::Whole);
    }

    /// Risk: a minimized window piles up the watcher's changes in its channel (#188).
    #[test]
    fn the_watchers_changes_are_taken_without_a_frame() {
        let dir = contract_folder();
        let (mut app, ctx) = app_on(&dir);
        (app.folder.watcher_generation).fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        app.folder.changed_tx.send(vec![dir.join("sub")]).unwrap();
        app.receive_answers(&ctx);
        assert!(
            app.folder.changed_rx.try_recv().is_err(),
            "left in the channel"
        );
        assert!(app.folder.changed_on_disk());
        assert!(!app.folder.changed_on_disk());
    }

    /// Risk: a change already read starts a listing of the whole tree again.
    #[test]
    fn a_listing_reads_the_changes_taken_before_it() {
        let dir = contract_folder();
        let (mut app, ctx) = app_on(&dir);
        (app.folder.watcher_generation).fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        app.folder.changed_tx.send(vec![dir.join("sub")]).unwrap();
        app.receive_answers(&ctx);
        app.start_listing(&ctx);
        assert!(
            !app.folder.changed_on_disk(),
            "told after the listing read it"
        );
    }

    #[test]
    fn the_watcher_looks_through_every_subfolder_in_turn() {
        let (open, all) = (2, 2 + 2_500);
        let (mut seen, mut next) = (std::collections::HashSet::new(), 0);
        for _ in 0..3 {
            let now: Vec<usize> = super::folders_this_second(open, all, next).collect();
            assert_eq!(now.len(), open + super::SUBFOLDERS_A_SECOND);
            assert!(now.starts_with(&[0, 1]));
            seen.extend(now);
            next = (next + super::SUBFOLDERS_A_SECOND) % (all - open);
        }
        assert_eq!(seen.len(), all);
        // Without subfolders, only the open folders are looked at.
        assert_eq!(super::folders_this_second(1, 1, 0).collect::<Vec<_>>(), [0]);
    }

    /// Risk: the looks fill a share that serves one call at a time.
    #[test]
    fn the_watcher_takes_a_small_share_of_a_shares_time() {
        use std::time::Duration;
        let look_ms = 20;
        let read = |n: usize| -> listing::FoldersRead {
            (0..n)
                .map(|k| (format!("/watched-{k}").into(), Default::default()))
                .collect()
        };
        let look = |_: &Path| {
            let found = Some(std::time::SystemTime::UNIX_EPOCH);
            let found = listing::FolderState::of_time(found);
            (found, Duration::from_millis(look_ms))
        };
        let gate = || listing::ReadsFirst::new(Default::default(), Default::default(), true);
        let mut on_share = read(2 + 500);
        let (changed, looked) =
            super::look_this_second(&mut on_share, (2, 0), true, (&mut gate(), &|| true), look);
        let most = (super::SHARE_LOOKS_A_SECOND.as_millis() / look_ms as u128) as usize + 1;
        assert_eq!(changed.len(), 2 + looked);
        // The open folders' looks take none of the subfolders' time, also when they are slow.
        let slow_open = |p: &Path| {
            let open = p.ends_with("watched-0") || p.ends_with("watched-1");
            (
                Default::default(),
                Duration::from_millis(if open { 150 } else { look_ms }),
            )
        };
        let (_, looked) = super::look_this_second(
            &mut read(2 + 500),
            (2, 0),
            true,
            (&mut gate(), &|| true),
            slow_open,
        );
        assert!(
            looked >= 2,
            "looked at {looked} subfolders after slow open folders"
        );
        assert!((1..=most).contains(&looked), "looked at {looked}");
        assert!(
            on_share[..2].iter().all(|(_, t)| t.modified.is_some()),
            "the open folders"
        );
        let mut local = read(2 + 1_500);
        let (_, looked) =
            super::look_this_second(&mut local, (2, 0), false, (&mut gate(), &|| true), |_| {
                (Default::default(), Duration::ZERO)
            });
        assert_eq!(looked, super::SUBFOLDERS_A_SECOND);
    }

    /// Risk: after two names are swapped, the window shows the photo that has left the name.
    #[test]
    fn a_name_another_file_has_taken_keeps_nothing_of_the_file_before() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png"]);
        save_images(&dir, 6, &["b.png"]);
        let (mut app, ctx) = app_on(&dir);
        let before = app.list.identity(0);
        assert!(before.is_some(), "the listing gave no identity");
        app.refill_preload();
        let size = |a: &crate::App| a.list.loaded_images().get(&0).map(|s| s.original_size);
        wait_until(&mut app, &ctx, |a| size(a) == Some([4, 4]));
        for (from, to) in [("a.png", "c.png"), ("b.png", "a.png"), ("c.png", "b.png")] {
            fs::rename(dir.join(from), dir.join(to)).unwrap();
        }
        app.start_listing(&ctx);
        wait_until(&mut app, &ctx, |a| a.list.identity(0) != before);
        assert_ne!(size(&app), Some([4, 4]), "a.png shows the photo it held");
        wait_until(&mut app, &ctx, |a| size(a) == Some([6, 6]));
    }

    #[test]
    fn a_new_list_keeps_the_last_slide() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png", "b.png", "c.png", "d.png", "e.png"]);
        let (mut app, ctx) = app_on(&dir);
        wait_until(&mut app, &ctx, |a| a.list.files().len() == 5);
        app.config.layout = "2x1".into();
        app.config.slideshow_one_image_at_a_time = "2x1".into();
        app.start_slideshow(&ctx);
        app.refill_preload();
        assert_eq!(app.list.panes(), [1]);
        app.list.set_last_slide(3);
        let mut files = app.list.listed_names();
        files.reverse();
        let shown = app.list.files().first().cloned();
        app.replace_files(&ctx, files, shown);
        let last = &app.list.files()[app.list.last_slide()];
        assert_eq!(last, "d.png");
    }

    #[test]
    fn a_new_list_keeps_the_selected_files_a_search_hides() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png", "b.png", "c.png"]);
        let (mut app, ctx) = app_on(&dir);
        wait_until(&mut app, &ctx, |a| a.list.files().len() == 3);
        app.set_selection(&ctx, [0, 1].into());
        app.search.set_query("b.png");
        app.update_search(&ctx);
        assert_eq!(app.list.selected(), &[1].into());
        let files = ["0.png", "a.png", "b.png", "c.png"]
            .map(|f| (f.into(), None))
            .to_vec();
        app.take_listed_files(&ctx, files, true);
        app.search.set_query("");
        app.update_search(&ctx);
        assert_eq!(app.list.selected(), &[1, 2].into());
    }

    /// Risk: a slow share is asked for the sizes again at each part. A whole list read again after
    /// a whole one reads them anew.
    #[test]
    fn the_parts_of_a_tree_keep_the_sizes_read() {
        let dir = temp_dir();
        let (mut app, ctx) = app_on(&dir);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        let listed = |names: &[&str]| names.iter().map(|f| ((*f).into(), None)).collect();
        let known = |app: &crate::App| {
            app.list
                .sizes_and_dates()
                .get(OsStr::new("b/x.png"))
                .copied()
        };
        app.take_listed_files(&ctx, listed(&["b/x.png"]), false);
        app.list.remember_size_and_date("b/x.png".into(), (7, 1));
        app.take_listed_files(&ctx, listed(&["a/w.png"]), false);
        assert_eq!(known(&app), Some(Some((7, 1))));
        app.take_listed_files(&ctx, listed(&["a/w.png", "b/x.png", "c/y.png"]), true);
        assert_eq!(known(&app), Some(Some((7, 1))));
        app.take_listed_files(&ctx, listed(&["a/w.png", "b/x.png"]), true);
        assert_eq!(known(&app), None);
    }

    /// Risk: a tree on a slow share stays at the image that the server happened to give first,
    /// until the whole tree is read.
    #[test]
    fn a_tree_goes_to_its_first_image_once_its_first_folder_is_read() {
        let dir = temp_dir();
        for user_moves in [false, true] {
            let (mut app, ctx) = app_on(&dir);
            wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
            let listed = |names: &[&str]| names.iter().map(|f| ((*f).into(), None)).collect();
            app.take_listed_files(&ctx, listed(&["m.png", "n.png"]), false);
            app.take_listed_files(&ctx, listed(&["a.png"]), false);
            assert_eq!(app.list.files()[app.list.shown()], "m.png");
            if user_moves {
                app.show_file(&ctx, 2);
            }
            app.go_to_first_of_tree(&ctx);
            let shown = if user_moves { "n.png" } else { "a.png" };
            assert_eq!(app.list.files()[app.list.shown()], shown);
        }
        // The thread tells the window so once, and only when some came early.
        for (early, tells) in [(true, [false, true, false]), (false, [false; 3])] {
            let (app, _) = app_on(&dir);
            let order = (listing::Sort::Name, true, true);
            let mut sent = app.parts_from(order, Default::default()).parts_sent();
            let images: Vec<super::ListedName> = ["m.png", "a.png", "s/b.png"]
                .map(|f| (f.into(), None))
                .to_vec();
            // The top folder holds none.
            sent.note_folder_read(0);
            let told = [(1, !early), (2, true), (3, true)].map(|(n, is_whole)| {
                if is_whole {
                    sent.note_folder_read(1);
                }
                let part = sent.next_part(&images[..n]).unwrap();
                sent.part_sent(n);
                part.has_first_folder
            });
            assert_eq!(told, tells, "early {early}");
        }
    }

    /// Risk: an image that cannot be decoded is read again for each part, and the tree on a slow
    /// share took twice as long to read.
    #[test]
    fn an_image_that_failed_is_not_read_again_at_each_part() {
        let dir = temp_dir();
        fs::create_dir(dir.join("b")).unwrap();
        fs::write(dir.join("b/broken.png"), "x").unwrap();
        let (mut app, ctx) = app_on(&dir);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        let listed = |names: &[&str]| names.iter().map(|f| ((*f).into(), None)).collect();
        app.take_listed_files(&ctx, listed(&["b/broken.png"]), false);
        wait_until(&mut app, &ctx, |a| a.list.decode_errors().contains_key(&0));
        app.take_listed_files(&ctx, listed(&["a/w.png"]), false);
        assert_eq!(app.list.files(), ["a/w.png", "b/broken.png"]);
        assert!(app.list.decode_errors().contains_key(&1));
        assert!(!app.list.decodes_pending().contains_key(&(1, false)));
    }

    /// The wait is four times as long as the window took, when that is longer than the thread's own
    /// copy (#256).
    #[test]
    fn the_parts_of_a_tree_wait_for_the_window() {
        use crate::model::listing_thread::next_part_after;
        let ms = std::time::Duration::from_millis;
        assert_eq!(next_part_after(ms(90), ms(400)), ms(1600));
        assert_eq!(next_part_after(ms(90), ms(20)), ms(360));
        assert_eq!(next_part_after(ms(1), ms(1)), ms(250));
        let dir = temp_dir();
        fs::create_dir_all(dir.join("sub")).unwrap();
        (image::RgbImage::new(2, 2))
            .save(dir.join("sub").join("a.png"))
            .unwrap();
        let (mut app, ctx) = app_on(&dir);
        app.folder.include_subfolders(true);
        app.start_listing(&ctx);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(app.list.files(), ["sub/a.png"]);
        assert!(app.folder.part_taken_in.load(super::Ordering::Relaxed) > 0);
    }

    /// Risk: a random slideshow of a folder with few images of its own stands still until the whole
    /// tree on a share is read (#256).
    #[test]
    fn a_random_slideshow_takes_its_tree_in_parts() {
        let dir = temp_dir();
        fs::create_dir_all(dir.join("sub")).unwrap();
        for i in 0..6 {
            (image::RgbImage::new(2, 2))
                .save(dir.join("sub").join(format!("{i}.png")))
                .unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        assert!(app.list.files().is_empty());
        app.config.slideshow_subfolders = true;
        app.config.slideshow_random = true;
        app.config.slideshow_repeat = false;
        app.config.slideshow_delay = 3600;
        app.start_slideshow(&ctx);
        // The part waits in its channel, beside the whole list, until it is taken here.
        let part = (0..250).find_map(|_| match app.folder.part_rx.next() {
            super::Took::Answer(part) => Some(part.rows.listed_names()),
            _ => {
                thread::sleep(std::time::Duration::from_millis(20));
                None
            }
        });
        let part = part.expect("no part of the tree in random order");
        app.take_listed_files(&ctx, part, false);
        let all: Vec<std::ffi::OsString> = (0..6).map(|i| format!("sub/{i}.png").into()).collect();
        assert_eq!(
            app.list.files(),
            all,
            "every image of the part, once, in the sort order"
        );
        app.show_file(&ctx, 2);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(app.list.files(), all);
        assert_eq!(app.list.shown(), 2, "the image shown");
        assert!(app.slideshow.is_running());
    }

    /// Risk: a part takes the next image's decode away, and on a share the slide waits for a new
    /// one (#256).
    #[test]
    fn a_part_keeps_the_next_slide_and_the_images_shown() {
        let dir = temp_dir();
        let add = |names: std::ops::Range<usize>, end: &str| {
            for i in names {
                (image::RgbImage::new(2, 2))
                    .save(dir.join(format!("{i:02}{end}.png")))
                    .unwrap();
            }
        };
        // As the walk sends it: the images new to the list, in name order.
        let part = |app: &crate::App| -> Vec<super::ListedName> {
            let mut names: Vec<super::ListedName> = (fs::read_dir(&dir).unwrap())
                .map(|e| (e.unwrap().file_name(), None))
                .filter(|(name, _)| !app.list.files().contains(name))
                .collect();
            names.sort();
            names
        };
        add(0..20, "");
        let (mut app, ctx) = app_on(&dir);
        app.config.slideshow_subfolders = false;
        app.config.slideshow_random = true;
        app.config.slideshow_delay = 3600;
        app.start_slideshow(&ctx);
        let shown = |app: &crate::App| app.list.files()[app.list.shown()].clone();
        let tick = |app: &mut crate::App| {
            decode_all(app, &ctx);
            app.move_along(&ctx, actions::Action::Next);
        };
        let mut seen = vec![shown(&app)];
        for _ in 0..9 {
            tick(&mut app);
            seen.push(shown(&app));
        }
        for _ in 0..3 {
            app.move_along(&ctx, actions::Action::Previous);
        }
        assert_eq!(shown(&app), seen[6]);
        add(0..10, "a");
        app.take_listed_files(&ctx, part(&app), false);
        for _ in 0..3 {
            app.move_along(&ctx, actions::Action::Next);
        }
        assert_eq!(shown(&app), seen[9], "the images shown");
        // The next image is decoded, and a part comes right before its slide.
        let next = app.slideshow.planned_places().next().unwrap();
        let start = std::time::Instant::now();
        while !app.list.loaded_images().contains_key(&next)
            && start.elapsed() < std::time::Duration::from_secs(5)
        {
            app.receive_decoded(&ctx);
        }
        let name = app.list.files()[next].clone();
        add(10..20, "a");
        app.take_listed_files(&ctx, part(&app), false);
        assert_eq!(app.list.files().len(), 40);
        let next = app.slideshow.planned_places().next().unwrap();
        assert_eq!(app.list.files()[next], name, "the next image");
        assert!(app.list.loaded_images().contains_key(&next), "decoded");
        assert!(!app.list.decodes_pending().contains_key(&(next, false)));
        let mut sorted = app.list.files().to_vec();
        sorted.sort();
        assert_eq!(app.list.files(), sorted, "the list in its order");
        app.move_along(&ctx, actions::Action::Next);
        assert_eq!(shown(&app), name, "the next slide");
    }

    /// Risk: each part is the whole tree so far, and the window looks at every name of it, 0.65 s
    /// for 500,000 names (#256).
    #[test]
    fn the_parts_of_a_slideshows_tree_hold_only_the_new_images() {
        let dir = temp_dir();
        for name in ["top.png", "a/1.png", "b/2.png"] {
            fs::create_dir_all(dir.join(name).parent().unwrap()).unwrap();
            (image::RgbImage::new(2, 2)).save(dir.join(name)).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        assert_eq!(app.list.files(), ["top.png"]);
        // On a share, with an image awaited, the walk waits a second between folders, so each
        // folder comes in a part of its own. gvfs has one reader, which takes them in order.
        crate::files::base::mounts::test_mount(&dir, Some("fuse.gvfsd-fuse"));
        app.config.slideshow_subfolders = true;
        app.config.slideshow_random = false;
        app.config.slideshow_delay = 3600;
        app.start_slideshow(&ctx);
        // The parts are merged after they are taken, so that no image the window asks for meanwhile
        // changes the images awaited. The top folder's image is in the list already, so its folder
        // sends no part.
        let mut parts = Vec::new();
        while parts.len() < 2
            && let Some(part) = app.folder.wait_for_part()
        {
            parts.push(part);
            // Another image, as the walk waits for each for five seconds at most.
            (app.decoding.images_awaited()).set(vec![dir.join("awaited.png")]);
        }
        crate::files::base::mounts::test_mount(&dir, None);
        let names_of =
            |part: &[super::ListedName]| part.iter().map(|f| f.0.clone()).collect::<Vec<_>>();
        let parts_names: Vec<Vec<std::ffi::OsString>> = parts.iter().map(|p| names_of(p)).collect();
        for part in parts {
            app.take_listed_files(&ctx, part, false);
        }
        let names =
            |names: &[&str]| -> Vec<std::ffi::OsString> { names.iter().map(Into::into).collect() };
        let all = names(&["a/1.png", "b/2.png", "top.png"]);
        let one_each: Vec<Vec<std::ffi::OsString>> =
            all[..2].iter().map(|n| vec![n.clone()]).collect();
        assert_eq!(parts_names, one_each, "each part the images new to it");
        assert_eq!(app.list.files(), all, "every image once, in the sort order");
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(app.list.files(), all);
    }

    /// Its turn not saved yet and its zoom stay, also when it moves up to another place.
    #[test]
    fn removing_other_files_keeps_the_shown_image_as_it_is() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png", "b.png", "c.png"]);
        let (mut app, ctx) = app_on(&dir);
        (app.config.save_orientation, app.config.keep_zoom) = (false, false);
        app.show_file(&ctx, 2);
        app.viewing.set_turn((1, false), dir.join("c.png"));
        app.zoom.one_to_one();
        app.remove_indices(&ctx, &[0]);
        assert_eq!(app.list.files(), ["b.png", "c.png"]);
        assert_eq!(app.list.shown(), 1);
        assert_eq!(
            (app.viewing.turn(), app.zoom.is_fitted()),
            ((1, false), false)
        );
        // When the shown image itself is taken out, the next one shows afresh.
        app.remove_indices(&ctx, &[1]);
        assert_eq!((app.list.shown(), app.viewing.turn()), (0, (0, false)));
    }

    /// Risk: the list is refilled before the shown file's new place is set or before its search
    /// runs, and drops the decode of the shown image or of the compared match.
    #[test]
    fn a_delete_in_compare_keeps_the_shown_decode() {
        let dir = temp_dir();
        for k in 0..12 {
            image::RgbImage::new(4, 4)
                .save(dir.join(format!("{k:02}.png")))
                .unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        app.show_file(&ctx, 5);
        app.is_comparing = true;
        app.search.set_query("re:0[59]");
        app.update_search(&ctx);
        app.refill_preload();
        let both = |a: &crate::App, x, y| {
            a.list.loaded_images().contains_key(&x) && a.list.loaded_images().contains_key(&y)
        };
        wait_until(&mut app, &ctx, |a| both(a, 5, 9));
        app.remove_indices(&ctx, &[0]);
        assert_eq!((app.list.shown(), app.compared_image()), (4, Some(8)));
        assert!(both(&app, 4, 8));
        // A refresh that finds a new file first moves both one place on, and keeps them too.
        save_images(&dir, 4, &["00a.png"]);
        let mut files = app.list.listed_names();
        files.insert(0, ("00a.png".into(), None));
        let shown = app.list.files().get(app.list.shown()).cloned();
        app.replace_files(&ctx, files, shown);
        assert_eq!((app.list.shown(), app.compared_image()), (5, Some(9)));
        assert!(both(&app, 5, 9));
    }

    /// The list's names change in place, and the listing that follows finds nothing new.
    #[test]
    fn a_rename_in_a_collection_runs_the_search_again() {
        let dir = temp_dir();
        let (a, b) = (dir.join("apple.png"), dir.join("banana.png"));
        image::RgbImage::new(2, 2).save(&a).unwrap();
        let file = dir.join("c.gqv");
        fs::write(&file, format!("#GQview collection\n\"{}\"\n", a.display())).unwrap();
        let (mut app, ctx) = app_on(&dir);
        open_now(&mut app, &ctx, file);
        wait_until(&mut app, &ctx, |a| {
            !a.folder.is_listing() && !a.list.files().is_empty()
        });
        app.search.set_query("apple");
        app.update_search(&ctx);
        assert_eq!(app.list.matches().map(<[usize]>::len), Some(1));
        fs::rename(&a, &b).unwrap();
        app.follow_moved_paths(vec![(a, b)], file_io::Transfer::Move);
        assert_eq!(app.list.matches().map(<[usize]>::len), Some(0));
        // The collection follows in the writer thread, which is let finish before the folder goes.
        file_io::wait_for_queued_writes();
    }

    #[test]
    fn opening_a_file_of_the_folder_shown_keeps_the_list() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png", "b.png"]);
        let (mut app, ctx) = app_on(&dir);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        let version = app.list.version();
        open_now(&mut app, &ctx, dir.join("b.png"));
        assert_eq!((app.list.shown(), app.list.version()), (1, version));
        assert!(!app.folder.is_listing());
    }

    /// Risk: the listing puts back the list it copied when it started, and in a plain list a
    /// removal is lost for good.
    #[test]
    fn a_collection_edited_while_it_is_read_keeps_the_edit() {
        let d = contract_folder();
        let txt = d.join("list.txt");
        let text = format!(
            "{}\n{}\n",
            d.join("a.png").display(),
            d.join("b.png").display()
        );
        fs::write(&txt, text).unwrap();
        let (mut app, ctx) = app_on(&txt);
        let names = |app: &crate::App| -> Vec<String> {
            (app.list.files().iter())
                .map(|f| Path::new(f).file_name().unwrap().to_string_lossy().into())
                .collect()
        };
        assert_eq!(names(&app), ["a.png", "b.png"]);
        app.start_listing(&ctx);
        app.run(&ctx, actions::Action::MoveLast);
        wait_until(&mut app, &ctx, |app| !app.folder.is_listing());
        assert_eq!(names(&app), ["b.png", "a.png"]);
        app.start_listing(&ctx);
        let targets = app.targets().unwrap();
        app.remove_from_collection(&ctx, targets);
        wait_until(&mut app, &ctx, |app| !app.folder.is_listing());
        assert_eq!(names(&app), ["b.png"]);
    }

    /// Marks and stars are kept by the real path, and `--remote select` finds the files by it.
    #[test]
    fn several_folders_through_a_link_are_listed_by_their_real_paths() {
        let dir = temp_dir();
        for sub in ["a", "b"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
            image::RgbImage::new(4, 4)
                .save(dir.join(sub).join("x.png"))
                .unwrap();
        }
        std::os::unix::fs::symlink(dir.join("a"), dir.join("link")).unwrap();
        let (mut app, ctx) = app_on(&dir);
        app.open_folders(&ctx, vec![dir.join("link"), dir.join("b/x.png")]);
        app.receive_looked_up(&ctx, std::time::Duration::from_secs(5));
        wait_until(&mut app, &ctx, |a| a.list.files().len() == 2);
        let real = dir.canonicalize().unwrap();
        let want: Vec<std::path::PathBuf> = vec![real.join("a/x.png"), real.join("b/x.png")];
        let mut got: Vec<std::path::PathBuf> = (0..2).map(|i| app.path(i)).collect();
        got.sort();
        assert_eq!(got, want);
        let link = listing::real_path(&dir.join("link/x.png"));
        let missing = app.remote_select(&ctx, &format!("select {}\0", link.display()));
        assert!(missing.is_empty(), "{}", String::from_utf8_lossy(&missing));
        // The same folder named twice, once through the link, is one folder.
        app.open_folders(&ctx, vec![dir.join("link"), dir.join("a")]);
        app.receive_looked_up(&ctx, std::time::Duration::from_secs(5));
        assert!(app.folder.folders.is_empty() && app.folder.dir == real.join("a"));
    }

    /// Risk: the rows move when the whole list comes after the parts.
    #[test]
    fn several_folders_are_one_list_in_the_order_of_their_parts() {
        let dir = temp_dir();
        for name in ["b/1.png", "b/s/2.png", "a/3.png", "a/s/4.png"] {
            fs::create_dir_all(dir.join(name).parent().unwrap()).unwrap();
            image::RgbImage::new(2, 2).save(dir.join(name)).unwrap();
        }
        let real = dir.canonicalize().unwrap();
        let at = real.strip_prefix("/").unwrap().to_path_buf();
        for subfolders in [false, true] {
            let (mut app, ctx) = app_on(&dir);
            app.folder.subfolders_this_session = subfolders;
            app.open_folders(&ctx, vec![real.join("b"), real.join("a")]);
            app.receive_looked_up(&ctx, std::time::Duration::from_secs(5));
            wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
            let mut want: Vec<OsString> = match subfolders {
                true => vec!["a/3.png", "a/s/4.png", "b/1.png", "b/s/2.png"],
                false => vec!["a/3.png", "b/1.png"],
            }
            .into_iter()
            .map(|n| at.join(n).into_os_string())
            .collect();
            assert_eq!(app.list.files(), want, "with subfolders {subfolders}");
            // Descending, the other way round.
            app.config.sort_ascending = false;
            app.sort_changed(&ctx);
            wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
            want.reverse();
            assert_eq!(
                app.list.files(),
                want,
                "descending, with subfolders {subfolders}"
            );
        }
    }

    /// Risk: the image is lost from the list, or its entry from the file.
    #[test]
    fn a_collection_refreshed_before_a_rename_landed_keeps_it() {
        let d = contract_folder();
        let gqv = d.join("col.gqv");
        let (mut app, ctx) = app_on(&gqv);
        let (a, c) = (d.join("a.png"), d.join("c.png"));
        // Renamed on disk, the refresh reads, and only then the rename is reported.
        fs::rename(&a, &c).unwrap();
        app.start_listing(&ctx);
        wait_until(&mut app, &ctx, |app| app.folder.listing_rx.is_none());
        app.follow_moved_paths(vec![(a, c)], file_io::Transfer::Move);
        let has_c =
            |app: &crate::App| (app.list.files().iter()).any(|f| Path::new(f).ends_with("c.png"));
        wait_until(&mut app, &ctx, |app| {
            app.folder.listing_rx.is_none() && has_c(app)
        });
        assert!(fs::read_to_string(&gqv).unwrap().contains("c.png"));
    }

    /// A date may have been changed by another program under the same name.
    #[test]
    fn refresh_sorts_an_exif_date_order_anew() {
        let dir = temp_dir();
        save_images(&dir, 2, &["a.png", "b.png"]);
        let (mut app, ctx) = app_on(&dir);
        app.config.sort = listing::Sort::ExifOriginal;
        app.start_listing(&ctx);
        wait_until(&mut app, &ctx, |app| app.folder.listing_rx.is_none());
        assert!(app.folder.listed_as.is_some());
        app.run(&ctx, actions::Action::Refresh);
        assert!(app.folder.listed_as.is_none());
    }

    /// An editor may have saved it under its own name.
    #[test]
    fn refresh_decodes_the_shown_image_again() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png"]);
        let (mut app, ctx) = app_on(&dir);
        let shown = app.list.shown();
        wait_until(&mut app, &ctx, |a| {
            a.list.loaded_images().contains_key(&shown)
        });
        app.run(&ctx, actions::Action::Refresh);
        wait_until(&mut app, &ctx, |a| a.folder.listing_rx.is_none());
        let asked = |a: &crate::App| {
            a.list.loaded_images().contains_key(&shown)
                || a.list.decodes_pending().keys().any(|k| k.0 == shown)
        };
        assert!(asked(&app), "the image shown decoded again");
    }

    /// Risk: a photo saved anew by another program is not drawn, and the one before it stands under
    /// its name, in a collection and where the folder is not followed.
    #[test]
    fn a_decode_of_another_file_reads_the_list_again() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png"]);
        let (mut app, ctx) = app_on(&dir);
        app.config.auto_refresh = false;
        let width = |a: &crate::App| {
            (a.list.loaded_images().get(&a.list.shown())).map(|image| image.original_size[0])
        };
        wait_until(&mut app, &ctx, |a| width(a) == Some(4));
        // The last has the inode of the first, as a file system gives a freed one to a new file.
        let aside = temp_dir();
        save_images(&aside, 8, &["first.png"]);
        fs::hard_link(aside.join("first.png"), aside.join("last.png")).unwrap();
        save_images(&aside, 16, &["second.png"]);
        for (name, side) in [("first.png", 8), ("second.png", 16), ("last.png", 8)] {
            fs::rename(aside.join(name), dir.join("a.png")).unwrap();
            app.list.forget_loaded_images();
            app.refill_preload();
            wait_until(&mut app, &ctx, |a| width(a) == Some(side));
        }
    }

    /// (#396)
    #[test]
    fn a_name_order_sorts_the_list_without_reading_the_folder() {
        let _lists = saved_lists_held();
        let dir = temp_dir();
        save_images(&dir, 2, &["a.png", "b.png", "c.png"]);
        let (mut app, ctx) = app_on(&dir);
        // d.png below must not be read by the folder watcher, after a stall of more than 1 s.
        app.config.auto_refresh = false;
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        app.set_remember_file_lists(true);
        app.list.select([0, 2].into());
        app.list.set_shown(1);
        let whole = app.folder.last_listed();
        save_images(&dir, 2, &["d.png"]);
        app.config.sort_ascending = false;
        app.sort_changed(&ctx);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(app.list.files(), ["c.png", "b.png", "a.png"]);
        assert_eq!(app.folder.last_listed(), whole);
        assert_eq!(app.list.files()[app.list.shown()], "b.png");
        assert_eq!(app.list.selected(), &[0, 2].into());
        let c = &app.config;
        let order = (c.sort, c.sort_ascending, c.sort_case_sensitive);
        let real = crate::files::base::paths::real_dir(&dir);
        let key =
            crate::model::saved_list::ListKey::of(&real, false, app.config.show_hidden, order);
        wait_until(&mut app, &ctx, |_| {
            file_io::wait_for_queued_writes();
            let rows = crate::model::saved_list::read(&key);
            rows.is_some_and(|r| r.files() == ["c.png", "b.png", "a.png"])
        });
        app.set_remember_file_lists(false);
        file_io::wait_for_queued_writes();
    }

    /// (#396)
    #[test]
    fn an_order_that_looks_at_files_takes_its_keys_on_a_thread() {
        use crate::model::listing::{FILES_LOOKED_AT, Sort, SortKey};
        let dir = temp_dir();
        for (name, side) in [("a.png", 64), ("b.png", 2), ("c.png", 16)] {
            let noise = image::RgbImage::from_fn(side, side, |x, y| {
                image::Rgb([(x * 37 + y * 11) as u8, (x * y) as u8, (x ^ y) as u8])
            });
            noise.save(dir.join(name)).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        // d.png below must not be read by the folder watcher, after a stall of more than 1 s.
        app.config.auto_refresh = false;
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        let whole = app.folder.last_listed();
        save_images(&dir, 2, &["d.png"]);
        FILES_LOOKED_AT.set(0);
        app.config.sort = Sort::Size;
        app.sort_changed(&ctx);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(FILES_LOOKED_AT.get(), 0, "a look on the window's thread");
        assert_eq!(app.list.files(), ["b.png", "c.png", "a.png"]);
        assert_eq!(app.folder.last_listed(), whole);
        let rows = app.list.rows();
        assert!((0..rows.len()).all(|i| matches!(rows.key(i), Some(SortKey::Size(Some(_))))));
    }

    #[test]
    fn a_second_order_during_a_sort_does_not_read_the_folder() {
        let dir = temp_dir();
        save_images(&dir, 2, &["a.png", "b.png", "c.png"]);
        let (mut app, ctx) = app_on(&dir);
        // d.png below must not be read by the folder watcher, after a stall of more than 1 s.
        app.config.auto_refresh = false;
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        let whole = app.folder.last_listed();
        save_images(&dir, 2, &["d.png"]);
        app.config.sort_ascending = false;
        app.sort_changed(&ctx);
        app.config.sort_case_sensitive = !app.config.sort_case_sensitive;
        app.sort_changed(&ctx);
        assert!(app.folder.listing_rx.is_none(), "a listing started");
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(app.list.files(), ["c.png", "b.png", "a.png"]);
        assert_eq!(app.folder.last_listed(), whole);
    }

    /// Risk: the sort saves the list without the images of the folder left out.
    #[test]
    fn a_sort_saves_no_list_of_a_tree_with_a_folder_left_out() {
        use super::ListRead;
        let dir = temp_dir();
        fs::create_dir_all(dir.join("sub")).unwrap();
        save_images(&dir, 2, &["a.png"]);
        save_images(&dir, 2, &["sub/b.png"]);
        let (mut app, ctx) = app_on(&dir);
        let dir = crate::files::base::paths::real_dir(&dir);
        app.folder.subfolders_this_session = true;
        open_now(&mut app, &ctx, dir.clone());
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        let read = |app: &crate::App| app.folder.listed_as.as_ref().map(|l| l.1);
        assert_eq!(read(&app), Some(ListRead::Whole));
        // The listing that follows cannot read sub, as a share that dropped for a moment.
        let (tx, rx) = mpsc::channel();
        app.folder.hold_listing(rx);
        let a = vec![("a.png".into(), None)];
        tx.send(super::Listed {
            found: Ok(super::WhatWasListed {
                dirs: Vec::new(),
                rows: super::ListedRows::Rows(super::Rows::unsorted(a)),
                left_out: vec![(dir.join("sub"), io::Error::other("the share failed"))],
                read: Vec::new(),
                tree_names: Default::default(),
            }),
            read_in: std::time::Duration::ZERO,
        })
        .unwrap();
        app.receive_listing(&ctx, std::time::Duration::ZERO);
        assert_eq!(read(&app), Some(ListRead::PartsLeftOut));
        app.config.sort_ascending = false;
        app.sort_changed(&ctx);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(app.list.files(), ["sub/b.png", "a.png"]);
        // The sort's thread saves after its answer and cannot be waited for, so what the save is
        // decided from is checked.
        assert_eq!(read(&app), Some(ListRead::PartsLeftOut));
    }

    /// Two links to images, one of them shown, whose looks fail while the tree is read again. Risk:
    /// they leave the list, and the image shown changes, until F5.
    #[test]
    fn entries_that_cannot_be_looked_at_stay_in_the_list() {
        let dir = temp_dir();
        let places = ["a.png", "sub/b.png", "elsewhere/e.png"];
        for place in places {
            fs::create_dir_all(dir.join("tree").join(place).parent().unwrap()).unwrap();
            save_images(&dir.join("tree"), 2, &[place]);
        }
        let tree = crate::files::base::paths::real_dir(&dir.join("tree"));
        std::os::unix::fs::symlink("../elsewhere/e.png", tree.join("sub/link.png")).unwrap();
        std::os::unix::fs::symlink("a.png", tree.join("z.png")).unwrap();
        let (mut app, ctx) = app_on(&tree);
        app.config.auto_refresh = false;
        app.folder.subfolders_this_session = true;
        open_now(&mut app, &ctx, tree.clone());
        let is_listed = |a: &crate::App| !a.folder.is_listing();
        wait_until(&mut app, &ctx, is_listed);
        let all = [
            "a.png",
            "elsewhere/e.png",
            "sub/b.png",
            "sub/link.png",
            "z.png",
        ];
        assert_eq!(app.list.files(), all);
        app.show_file(&ctx, 3);
        let share = crate::support::test_support::SimulatedShare::over(&tree);
        share.fails(&tree.join("sub/link.png"), libc::EIO);
        fs::remove_file(tree.join("sub/b.png")).unwrap();
        let with_them = ["a.png", "elsewhere/e.png", "sub/link.png", "z.png"];
        let links = [tree.join("sub/link.png"), tree.join("z.png")];
        // First the folder that changed alone, and then the whole tree. After a change elsewhere,
        // what still fails does not have the whole tree read again.
        for (reads, not_seen) in [
            (super::ListingReads::Folders([tree.join("sub")].into()), 1),
            (super::ListingReads::Whole, 2),
            (
                super::ListingReads::Folders([tree.join("elsewhere")].into()),
                2,
            ),
        ] {
            if reads == super::ListingReads::Whole {
                share.fails(&links[1], libc::EIO);
            }
            app.start_listing_of(&ctx, reads);
            let start = std::time::Instant::now();
            while !is_listed(&app) {
                assert!(start.elapsed() < std::time::Duration::from_secs(10));
                app.receive_listing(&ctx, std::time::Duration::from_millis(1));
                let shown = app.list.files().get(app.list.shown()).cloned();
                assert_eq!(shown, Some("sub/link.png".into()));
            }
            assert_eq!(app.list.files(), with_them);
            let mut left_out = app.folder.left_out.clone();
            left_out.sort();
            assert_eq!(left_out, links[..not_seen]);
            assert!(!app.folder.wants_relist(), "the whole tree is read again");
            let told = app.notice.text().unwrap_or_default();
            let name = links[not_seen - 1].file_name().unwrap().to_str().unwrap();
            assert!(told.contains(name), "{told}");
        }
        // The share answers again, and the next change reads both.
        drop(share);
        fs::remove_file(tree.join("z.png")).unwrap();
        app.start_listing_of(
            &ctx,
            super::ListingReads::Folders([tree.join("elsewhere")].into()),
        );
        wait_until(&mut app, &ctx, is_listed);
        assert_eq!(
            app.list.files(),
            ["a.png", "elsewhere/e.png", "sub/link.png"]
        );
        assert!(app.folder.left_out.is_empty());
    }

    /// Of more entries than are kept, the folder is left out once, and keeps what it showed.
    #[test]
    fn a_folder_with_very_many_entries_not_looked_at_keeps_its_images() {
        let dir = temp_dir();
        save_images(&dir, 2, &["a.png"]);
        let dir = crate::files::base::paths::real_dir(&dir);
        let links: Vec<_> = (0..60).map(|n| dir.join(format!("l{n:02}.png"))).collect();
        for link in &links {
            std::os::unix::fs::symlink("a.png", link).unwrap();
        }
        for recursive in [false, true] {
            let (mut app, ctx) = app_on(&dir);
            app.config.auto_refresh = false;
            app.folder.subfolders_this_session = recursive;
            open_now(&mut app, &ctx, dir.clone());
            let is_listed = |a: &crate::App| !a.folder.is_listing();
            wait_until(&mut app, &ctx, is_listed);
            assert_eq!(app.list.files().len(), 61);
            let share = crate::support::test_support::SimulatedShare::over(&dir);
            links.iter().for_each(|link| share.fails(link, libc::EIO));
            app.start_listing(&ctx);
            wait_until(&mut app, &ctx, is_listed);
            assert_eq!(app.list.files().len(), 61);
            assert_eq!(app.folder.left_out, slice::from_ref(&dir));
        }
    }

    /// Risk: a file whose folder could not be listed is taken for one on a disk without identities,
    /// and an edit of it is saved without the check for another file at its name.
    #[test]
    fn a_new_order_after_a_failed_listing_lists_nothing() {
        use crate::model::list::IdentityInTheList::NotListedYet;
        let dir = temp_dir();
        save_images(&dir, 2, &["a.png", "b.png"]);
        let (mut app, ctx) = app_on(&dir);
        app.config.auto_refresh = false;
        app.list.set_files(vec!["a.png".into(), "b.png".into()]);
        app.list.note_shown_before_its_listing("a.png".into());
        app.config.sort_ascending = false;
        app.sort_changed(&ctx);
        wait_until(&mut app, &ctx, |a| {
            a.folder.resorted_rx.is_none() && !a.folder.is_listing()
        });
        assert_eq!(app.list.files(), ["b.png", "a.png"]);
        assert_eq!(app.list.identity_in_the_list(1), NotListedYet);
    }

    /// Risk: the tree is noted as read whole, and the next change of order saves it without the
    /// folder left out.
    #[test]
    fn a_subfolder_read_again_keeps_a_folder_left_out() {
        use super::ListRead;
        let dir = temp_dir();
        for sub in ["x", "y"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
            image::RgbImage::new(2, 2)
                .save(dir.join(sub).join("a.png"))
                .unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        app.config.auto_refresh = false;
        let dir = crate::files::base::paths::real_dir(&dir);
        app.folder.subfolders_this_session = true;
        open_now(&mut app, &ctx, dir.clone());
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        // The listing that follows cannot read y, as a share that dropped for a moment.
        let (tx, rx) = mpsc::channel();
        app.folder.hold_listing(rx);
        tx.send(super::Listed {
            found: Ok(super::WhatWasListed {
                dirs: Vec::new(),
                rows: super::ListedRows::Rows(super::Rows::unsorted(vec![(
                    "x/a.png".into(),
                    None,
                )])),
                left_out: vec![(dir.join("y"), io::Error::other("the share failed"))],
                read: Vec::new(),
                tree_names: Default::default(),
            }),
            read_in: std::time::Duration::ZERO,
        })
        .unwrap();
        app.receive_listing(&ctx, std::time::Duration::ZERO);
        let read = |app: &crate::App| app.folder.listed_as.as_ref().map(|l| l.1);
        assert_eq!(read(&app), Some(ListRead::PartsLeftOut));
        // The watcher saw x change, and x alone is read again (`relist_changes`).
        save_images(&dir, 2, &["x/b.png"]);
        fs::copy(dir.join("x/b.png"), dir.join("y/c.png")).unwrap();
        app.start_listing_of(&ctx, super::ListingReads::Folders([dir.join("x")].into()));
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        // y is not watched, so it was tried again with x, and can be read again.
        assert_eq!(
            app.list.files(),
            ["x/a.png", "x/b.png", "y/a.png", "y/c.png"]
        );
        assert!(app.folder.left_out.is_empty(), "y is still left out");
        assert_eq!(read(&app), Some(ListRead::PartsLeftOut));
    }

    /// Risk: the sort's answer gives the file its old identity back, and its next edit is refused.
    #[test]
    fn a_file_written_during_a_sort_stays_forgotten() {
        use crate::model::list::IdentityInTheList;
        let dir = temp_dir();
        save_images(&dir, 2, &["a.png", "b.png"]);
        let (mut app, ctx) = app_on(&dir);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        app.config.sort_ascending = false;
        app.sort_changed(&ctx);
        app.files_changed(&ctx, &[dir.join("a.png")]);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(app.list.files(), ["b.png", "a.png"]);
        let forgotten = app.list.identity_in_the_list(1);
        assert!(matches!(forgotten, IdentityInTheList::ForgottenUntilListed));
    }

    #[test]
    fn sort_by_name_orders_a_collection() {
        let dir = temp_dir();
        let mut gqv = String::from("#GQview collection\n");
        for name in ["b.png", "a.png"] {
            image::RgbImage::new(2, 2).save(dir.join(name)).unwrap();
            gqv.push_str(&format!("\"{}\"\n", dir.join(name).display()));
        }
        let file = dir.join("c.gqv");
        fs::write(&file, gqv).unwrap();
        let (mut app, ctx) = app_on(&file);
        app.config.sort = listing::Sort::Name;
        app.config.sort_case_sensitive = true;
        app.folder.sort_collection = true;
        app.start_listing(&ctx);
        wait_until(&mut app, &ctx, |a| a.folder.listing_rx.is_none());
        let names: Vec<String> = (app.list.files().iter())
            .map(|f| {
                Path::new(f)
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, ["a.png", "b.png"]);
        // The order is saved in the writer thread, which is let finish before the folder goes.
        file_io::wait_for_queued_writes();
    }

    /// Risk: the next collection is sorted, and its file rewritten in the new order.
    #[test]
    fn a_sort_asked_of_one_collection_does_not_reach_the_next() {
        let dir = temp_dir();
        let collection = |name: &str, files: &[&str]| {
            let mut gqv = String::from("#GQview collection\n");
            for f in files {
                image::RgbImage::new(2, 2).save(dir.join(f)).unwrap();
                gqv.push_str(&format!("\"{}\"\n", dir.join(f).display()));
            }
            let file = dir.join(name);
            file_io::create_file(&file, gqv).unwrap();
            file
        };
        let first = collection("first.gqv", &["c.png", "a.png"]);
        let second = collection("second.gqv", &["d.png", "b.png"]);
        let before = fs::read_to_string(&second).unwrap();
        let (mut app, ctx) = app_on(&first);
        app.config.sort = listing::Sort::Name;
        app.sort_changed(&ctx);
        open_now(&mut app, &ctx, second.clone());
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(fs::read_to_string(&second).unwrap(), before);
        let names: Vec<&OsStr> = (app.list.files().iter())
            .map(|f| Path::new(f).file_name().unwrap())
            .collect();
        assert_eq!(names, ["d.png", "b.png"]);
    }

    /// Risk: a window started elsewhere opens another list from Open Recent, or none.
    #[test]
    fn a_list_opened_by_a_relative_name_is_kept_absolute() {
        let dir = std::path::PathBuf::from(format!("glimt-test-app-list-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        save_images(&dir, 4, &["a.png"]);
        fs::write(dir.join("show.m3u"), "a.png\n").unwrap();
        let (app, _ctx) = app_on(&dir.join("show.m3u"));
        let here = std::env::current_dir().unwrap().join(&dir);
        assert_eq!(app.folder.collection, Some(here.join("show.m3u")));
        assert_eq!(app.list.files().len(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    /// Risk: a folder, `..` or `/` named in the list is deleted as an entry of it.
    #[test]
    fn a_list_keeps_only_files() {
        let dir = temp_dir();
        fs::create_dir_all(dir.join("sub")).unwrap();
        save_images(&dir, 4, &["a.png"]);
        fs::write(dir.join("show.m3u"), "sub\n.\n..\n/\na.png\n").unwrap();
        let (app, _ctx) = app_on(&dir.join("show.m3u"));
        let files: Vec<&Path> = (app.list.files().iter()).map(Path::new).collect();
        assert_eq!(files, [dir.join("a.png").strip_prefix("/").unwrap()]);
    }

    /// Risk: a downloaded list names a document or a dot file for Select All and Delete to act on.
    #[test]
    fn a_list_shows_only_the_files_a_folder_would() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png", ".b.png"]);
        fs::write(dir.join("thesis.odt"), "x").unwrap();
        fs::write(dir.join("show.m3u"), "a.png\n.b.png\nthesis.odt\n").unwrap();
        let (app, _ctx) = app_on(&dir.join("show.m3u"));
        let real = dir.canonicalize().unwrap().join("a.png");
        assert_eq!(app.list.files().len(), 1);
        assert_eq!(app.path(0), real);
    }

    /// Marks and stars are kept by the real path, and `--remote select`'s client gives it.
    #[test]
    fn collection_entries_through_a_link_are_listed_by_their_real_paths() {
        let dir = temp_dir();
        fs::create_dir_all(dir.join("real")).unwrap();
        save_images(&dir, 4, &["real/a.png"]);
        std::os::unix::fs::symlink(dir.join("real"), dir.join("link")).unwrap();
        let entry = dir.join("link/a.png");
        fs::write(
            dir.join("c.gqv"),
            format!("#GQview collection\n\"{}\"\n", entry.display()),
        )
        .unwrap();
        fs::write(dir.join("show.m3u"), "link/a.png\n").unwrap();
        let real = dir.canonicalize().unwrap().join("real/a.png");
        for file in ["c.gqv", "show.m3u"] {
            let (mut app, ctx) = app_on(&dir.join(file));
            assert_eq!(app.list.files().len(), 1, "{file}");
            assert_eq!(app.path(0), real, "{file}");
            let missing = app.remote_select(&ctx, &format!("select {}\0", real.display()));
            assert!(missing.is_empty(), "{file}");
        }
    }

    /// Risk: the listing's real names are other files than those named as written, and the view
    /// goes back to the first image.
    #[test]
    fn a_collection_through_a_link_keeps_the_image_gone_to_when_listed() {
        let dir = temp_dir();
        fs::create_dir_all(dir.join("real")).unwrap();
        for name in ["a.png", "b.png"] {
            image::RgbImage::new(4, 4)
                .save(dir.join("real").join(name))
                .unwrap();
        }
        std::os::unix::fs::symlink(dir.join("real"), dir.join("link")).unwrap();
        let link = dir.join("link");
        fs::write(
            dir.join("c.gqv"),
            format!(
                "#GQview collection\n\"{}\"\n\"{}\"\n",
                link.join("a.png").display(),
                link.join("b.png").display()
            ),
        )
        .unwrap();
        let (mut app, ctx) = app_on(&dir);
        open_now(&mut app, &ctx, dir.join("c.gqv"));
        app.show_file(&ctx, 1);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(app.list.shown(), 1);
        let real = dir.canonicalize().unwrap().join("real/b.png");
        assert_eq!(app.path(1), real);
    }

    /// Risk: a share that stopped answering holds the window for ever.
    #[test]
    fn opening_waits_for_its_look_up_in_the_background() {
        let dir = temp_dir();
        fs::create_dir_all(dir.join("a")).unwrap();
        fs::create_dir_all(dir.join("b")).unwrap();
        std::os::unix::fs::symlink(dir.join("b"), dir.join("link")).unwrap();
        let (mut app, ctx) = app_on(&dir.join("a"));
        let a = dir.join("a").canonicalize().unwrap();
        assert_eq!(app.folder.dir(), a);
        app.open(&ctx, dir.join("link"));
        assert!(app.folder.dir() == a && app.folder.is_listing());
        let b = dir.join("b").canonicalize().unwrap();
        wait_until(&mut app, &ctx, |app| app.folder.dir() == b);
    }

    /// Opening another place takes the notice away.
    #[test]
    fn a_look_up_that_takes_long_is_told() {
        let dir = temp_dir();
        fs::create_dir_all(dir.join("share")).unwrap();
        let (mut app, ctx) = app_on(&dir);
        let share = dir.join("share");
        app.open(&ctx, share.clone());
        let _held = app.folder.hold_look_up();
        app.receive_looked_up(&ctx, std::time::Duration::ZERO);
        assert!(app.notice.text().is_none(), "told at once");
        // A frame between the open and the notice forgets the repaint that the open asked for.
        for _ in 0..3 {
            ctx.begin_pass(Default::default());
            let _ = ctx.end_pass();
        }
        ctx.begin_pass(Default::default());
        app.receive_looked_up(&ctx, std::time::Duration::ZERO);
        assert!(ctx.has_requested_repaint(), "no repaint asked for");
        let _ = ctx.end_pass();
        let long_ago = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(60));
        app.folder.looking_up_since.as_mut().unwrap().0 = long_ago.unwrap();
        app.receive_looked_up(&ctx, std::time::Duration::ZERO);
        let told = app.notice.text().unwrap_or_default().to_owned();
        assert!(
            told.starts_with(&format!("Still opening {}", share.display())),
            "{told}"
        );
        app.open(&ctx, dir.clone());
        assert!(app.notice.text().is_none());
        // A warning kept under the notice leaves only itself shown when the place opens.
        app.open(&ctx, share.clone());
        app.folder.looking_up_since.as_mut().unwrap().0 = long_ago.unwrap();
        app.receive_looked_up(&ctx, std::time::Duration::ZERO);
        app.notice.keep_until_drawn("a warning".into());
        app.open(&ctx, dir.clone());
        assert_eq!(app.notice.text(), Some("a warning"));
    }

    /// Back pressed twice before the look-up of the place answers goes back one step, and Back
    /// followed by a click on another folder leaves the history as that click makes it.
    #[test]
    fn back_changes_the_history_at_the_answer() {
        let dir = temp_dir();
        for sub in ["a", "b", "c"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let (mut app, ctx) = app_on(&dir.join("a"));
        let real = |sub: &str| dir.join(sub).canonicalize().unwrap();
        let visit = |app: &mut crate::App, sub: &str| {
            app.visit(&ctx, dir.join(sub));
            app.receive_looked_up(&ctx, std::time::Duration::from_secs(5));
        };
        visit(&mut app, "b");
        visit(&mut app, "c");
        app.back_or_forward(&ctx, actions::Action::Back);
        app.back_or_forward(&ctx, actions::Action::Back);
        app.receive_looked_up(&ctx, std::time::Duration::from_secs(5));
        assert_eq!(app.folder.dir(), real("b"));
        assert_eq!(app.folder.back, [real("a")]);
        assert_eq!(app.folder.forward, [real("c")]);
        app.back_or_forward(&ctx, actions::Action::Back);
        app.visit(&ctx, dir.join("c"));
        app.receive_looked_up(&ctx, std::time::Duration::from_secs(5));
        assert_eq!(app.folder.dir(), real("c"));
        assert_eq!(app.folder.back, [real("a"), real("b")]);
        assert!(app.folder.forward.is_empty());
    }

    /// It leaves the recent file too, or it comes back after a restart.
    #[test]
    fn a_path_gone_is_told_and_leaves_open_recent() {
        use crate::files::config;
        let dir = temp_dir();
        let (mut app, ctx) = app_on(&dir);
        let gone = dir.join("gone");
        let kept = dir.join("kept");
        let recent_file = config::recent_path().unwrap();
        file_io::edit_shared(&recent_file, |old| {
            let all = config::add_recent(&config::parse_recent(old), &kept);
            (config::recent_text(&config::add_recent(&all, &gone)), ())
        })
        .unwrap();
        app.folder.recent = vec![gone.clone()];
        app.visit_if_there(&ctx, gone.clone(), |p| {
            crate::tf!("{name} is gone", name = format::escaped_name(p)).into()
        });
        assert!(app.notice.text().is_none());
        wait_until(&mut app, &ctx, |a| a.notice.text().is_some());
        let told = format!("{} is gone", gone.display());
        assert_eq!(app.notice.text(), Some(told.as_str()));
        assert!(app.folder.recent.is_empty() && app.folder.back.is_empty());
        assert_eq!(app.folder.dir(), dir.canonicalize().unwrap());
        file_io::wait_for_queued_writes();
        let read = config::parse_recent(&fs::read(&recent_file).unwrap());
        assert!(!read.contains(&gone) && read.contains(&kept), "{read:?}");
        // The test's own entry is taken out of the file again.
        file_io::edit_shared(&recent_file, |old| {
            let mut all = config::parse_recent(old);
            all.retain(|p| *p != kept);
            (config::recent_text(&all), ())
        })
        .unwrap();
    }

    #[test]
    fn a_collection_that_cannot_be_read_leaves_the_history() {
        let dir = temp_dir();
        // Larger than any file Glimt reads, so that root cannot read it either. It is sparse, so it
        // takes no room on the disk.
        let unreadable = dir.join("bad.gqv");
        fs::create_dir_all(&dir).unwrap();
        (fs::File::create(&unreadable).unwrap())
            .set_len(crate::files::base::read::MAX_DECODE_BYTES + 1)
            .unwrap();
        let (mut app, ctx) = app_on(&dir);
        let ahead = dir.join("ahead");
        app.folder.forward = vec![ahead.clone()];
        app.visit(&ctx, unreadable.clone());
        app.receive_looked_up(&ctx, std::time::Duration::from_secs(5));
        let told = app.notice.text().unwrap_or_default().to_owned();
        assert!(
            told.starts_with(&unreadable.display().to_string()),
            "{told}"
        );
        assert!(app.folder.back.is_empty(), "{:?}", app.folder.back);
        assert_eq!(app.folder.forward, [ahead]);
        assert!(app.folder.collection().is_none());
    }

    /// Risk: a mount that stalled for half a minute takes the window back to the share, and the
    /// files selected meanwhile are gone.
    #[test]
    fn a_late_mount_leaves_the_folder_opened_since() {
        let dir = temp_dir();
        let (here, share) = (dir.join("here"), dir.join("share"));
        fs::create_dir_all(&here).unwrap();
        fs::create_dir_all(&share).unwrap();
        let (mut app, ctx) = app_on(&dir);
        let (tx, rx) = mpsc::channel();
        app.folder.mounting_rx = threads::Receiving::of(rx);
        app.visit(&ctx, here.clone());
        app.receive_looked_up(&ctx, std::time::Duration::from_secs(5));
        let mounted = (Ok(share), crate::files::external::Login::default());
        // The window no longer waits for it, so the answer may find no one to take it.
        let _ = tx.send(mounted);
        app.receive_mount(&ctx);
        assert_eq!(app.folder.dir(), here.canonicalize().unwrap());
    }

    /// The same file opened again keeps its zoom. Both are decided when the look-up's answer is
    /// applied.
    #[test]
    fn the_same_name_in_another_folder_opens_fitted() {
        let dir = temp_dir();
        for sub in ["a", "b"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
            image::RgbImage::new(4, 4)
                .save(dir.join(sub).join("x.png"))
                .unwrap();
        }
        let (mut app, ctx) = app_on(&dir.join("a/x.png"));
        app.config.keep_zoom = false;
        let visit = |app: &mut crate::App, path: std::path::PathBuf| {
            app.visit(&ctx, path);
            app.receive_looked_up(&ctx, std::time::Duration::from_secs(5));
            wait_until(app, &ctx, |a| !a.folder.is_listing());
        };
        app.zoom.one_to_one();
        visit(&mut app, dir.join("a/x.png"));
        assert!(!app.zoom.is_fitted(), "the same file keeps its zoom");
        visit(&mut app, dir.join("b/x.png"));
        assert!(app.folder.dir().ends_with("b"));
        assert!(app.zoom.is_fitted(), "another folder's x.png opens fitted");
    }

    /// Risk: a video player started on the share waits behind 500,000 looks that nobody waits for.
    #[test]
    fn sizes_on_a_share_are_not_summed() {
        use crate::files::base::mounts::test_mount;
        use crate::support::format::{NOT_COUNTED_ON_A_SHARE, size_text};
        let dir = temp_dir();
        fs::create_dir_all(dir.join("sub")).unwrap();
        save_images(&dir, 2, &["a.png", "sub/b.png"]);
        let dir = crate::files::base::paths::real_dir(&dir);
        test_mount(&dir, Some("cifs"));
        let (mut app, ctx) = app_on(&dir);
        app.folder.subfolders_this_session = true;
        open_now(&mut app, &ctx, dir.clone());
        wait_until(&mut app, &ctx, |a| {
            !a.folder.is_listing() && a.status_bar.folder_total().is_some()
        });
        assert_eq!(app.list.files(), ["a.png", "sub/b.png"]);
        assert_eq!(app.status_bar.folder_total(), Some(NOT_COUNTED_ON_A_SHARE));
        // A delete looks at no file for its size, also while the folder is still read (#433).
        let (freed_tx, freed) = threads::kept_answer_channel(&app.busy);
        let paths = [dir.join("a.png")];
        super::send_bytes_to_free(&freed_tx, (&app.folder.places(), true), &paths);
        assert!(freed.try_recv().is_err(), "looked at for nothing");
        assert_eq!(
            size_text(Some(NOT_COUNTED_ON_A_SHARE)),
            "not counted on a network folder"
        );
        // The sums of the selection and of the matches look at no file either.
        let looked = std::cell::Cell::new(0);
        let sizes = std::iter::repeat_with(|| {
            looked.set(looked.get() + 1);
            1
        })
        .take(3);
        let (tx, rx) = mpsc::channel();
        super::send_sizes_unless_on_a_share(&app.folder.places(), true, sizes, tx, &ctx);
        assert_eq!(rx.iter().collect::<Vec<_>>(), [NOT_COUNTED_ON_A_SHARE]);
        assert_eq!(looked.get(), 0);
        let paths = [dir.join("a.png")];
        let total = super::total_size_unless_on_a_share(
            &app.folder.places(),
            true,
            &paths,
            (&Default::default(), &|| true),
        );
        assert_eq!(total, NOT_COUNTED_ON_A_SHARE);
        // On a disk of its own they are summed.
        test_mount(&dir, None);
        assert!(
            super::total_size_unless_on_a_share(
                &app.folder.places(),
                true,
                &paths,
                (&Default::default(), &|| true)
            ) > 0
        );
    }

    /// Such as a NAS at ~/Pictures/nas. The folder alone, without its subfolders, is summed.
    #[test]
    fn a_share_mounted_inside_the_tree_is_not_summed() {
        use crate::files::base::mounts::test_mount;
        use format::NOT_COUNTED_ON_A_SHARE;
        let dir = temp_dir();
        fs::create_dir_all(dir.join("nas")).unwrap();
        save_images(&dir, 2, &["a.png", "nas/b.png"]);
        let dir = crate::files::base::paths::real_dir(&dir);
        test_mount(&dir.join("nas"), Some("cifs"));
        let (mut app, ctx) = app_on(&dir);
        app.folder.subfolders_this_session = true;
        open_now(&mut app, &ctx, dir.clone());
        wait_until(&mut app, &ctx, |a| {
            !a.folder.is_listing() && a.status_bar.folder_total().is_some()
        });
        assert_eq!(app.list.files(), ["a.png", "nas/b.png"]);
        assert_eq!(app.status_bar.folder_total(), Some(NOT_COUNTED_ON_A_SHARE));
        let (places, paths) = (app.folder.places(), [dir.join("a.png")]);
        let total = super::total_size_unless_on_a_share(
            &places,
            true,
            &paths,
            (&Default::default(), &|| true),
        );
        assert_eq!(total, NOT_COUNTED_ON_A_SHARE);
        assert!(
            super::total_size_unless_on_a_share(
                &places,
                false,
                &paths,
                (&Default::default(), &|| true)
            ) > 0
        );
        test_mount(&dir.join("nas"), None);
    }

    /// Risk: a share mounted anywhere, such as GNOME's gvfs folder, has the sizes of local files
    /// said to be on a network folder.
    #[test]
    fn a_collection_with_subfolders_on_is_not_taken_for_a_tree() {
        use crate::files::base::mounts::test_mount;
        let dir = temp_dir();
        fs::create_dir_all(dir.join("nas")).unwrap();
        save_images(&dir, 2, &["a.png"]);
        let dir = crate::files::base::paths::real_dir(&dir);
        let collection = dir.join("c.gqv");
        let entry = format!("#GQview collection\n\"{}\"\n", dir.join("a.png").display());
        fs::write(&collection, entry).unwrap();
        test_mount(&dir.join("nas"), Some("cifs"));
        let (mut app, ctx) = app_on(&dir);
        open_now(&mut app, &ctx, collection);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert!(app.folder.collection().is_some());
        app.folder.include_subfolders(true);
        assert!(!app.folder.walks_subfolders());
        let (places, paths) = (app.folder.places(), [dir.join("a.png")]);
        let total = super::total_size_unless_on_a_share(
            &places,
            app.folder.walks_subfolders(),
            &paths,
            (&Default::default(), &|| true),
        );
        assert!(total > 0 && total != format::NOT_COUNTED_ON_A_SHARE);
        test_mount(&dir.join("nas"), None);
    }

    /// Risk: a part merged by its bytes puts the tree's images in the wrong places in an order by
    /// date until the whole tree is read.
    #[test]
    fn the_parts_of_a_tree_go_into_the_list_in_its_order() {
        use listing::Sort;
        let dir = temp_dir();
        let names = [
            "c.png", "B.png", "a/1.png", "a/10.png", "a/2.png", "b/x.png", "b/Y.png",
        ];
        for (k, name) in names.iter().enumerate() {
            fs::create_dir_all(dir.join(name).parent().unwrap()).unwrap();
            image::RgbImage::new(2, 2).save(dir.join(name)).unwrap();
            let when = UNIX_EPOCH + std::time::Duration::from_secs(9_000 - k as u64 * 7 % 5);
            let file = fs::File::options().write(true).open(dir.join(name));
            file.unwrap().set_modified(when).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        let orders = [
            (Sort::Modified, true, true),
            (Sort::Modified, false, true),
            (Sort::Name, true, false),
            (Sort::Number, false, true),
        ];
        for order in orders {
            let c = &mut app.config;
            (c.sort, c.sort_ascending, c.sort_case_sensitive) = order;
            // A folder opened, with its tree.
            app.replace_files(&ctx, Vec::new(), None);
            app.folder.include_subfolders(true);
            app.start_listing(&ctx);
            let mut fed = feed(&mut app);
            let mut parts = 0;
            while send_part(&mut app, &ctx, &mut fed) {
                let files: Vec<&OsString> = app.list.files().iter().collect();
                assert_in_order(&dir, &files, order, &format!("part {parts}"));
                parts += 1;
            }
            assert!(
                parts > 2 && app.list.files().len() == names.len(),
                "{order:?}"
            );
            let before = app.list.files().to_vec();
            send_whole(&mut app, &ctx, &fed);
            assert_eq!(
                app.list.files(),
                before,
                "the whole list as the parts: {order:?}"
            );
        }
    }

    /// A part looks at its new images, a part that could not be sent keeps its looks for the next
    /// one, and for the whole list only the images that the list held before are looked at. The
    /// window looks at none.
    #[test]
    fn a_tree_in_date_order_looks_at_each_image_once() {
        use crate::model::listing::{FILES_LOOKED_AT, Sort};
        let dir = temp_dir();
        // The dates go the other way to the names, so a part put in by its names would be in the
        // wrong place.
        let names: Vec<String> = (["x.png", "y.png"].map(String::from).into_iter())
            .chain((0..12).map(|k| format!("d{}/{k:02}.png", k % 3)))
            .collect();
        for (k, name) in names.iter().enumerate() {
            fs::create_dir_all(dir.join(name).parent().unwrap()).unwrap();
            image::RgbImage::new(2, 2).save(dir.join(name)).unwrap();
            let when = UNIX_EPOCH + std::time::Duration::from_secs(9_000 - k as u64);
            let file = fs::File::options().write(true).open(dir.join(name));
            file.unwrap().set_modified(when).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        let order = (Sort::Modified, true, true);
        let c = &mut app.config;
        (c.sort, c.sort_ascending, c.sort_case_sensitive) = order;
        // The folder's own images, in that order, and then its tree.
        app.start_listing(&ctx);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(app.list.files(), ["y.png", "x.png"].map(OsString::from));
        app.folder.include_subfolders(true);
        app.start_listing(&ctx);
        let mut fed = feed(&mut app);
        FILES_LOOKED_AT.set(0);
        let mut parts = 0;
        while send_part(&mut app, &ctx, &mut fed) {
            // The test's own looks are not counted.
            let looks = FILES_LOOKED_AT.get();
            let files: Vec<&OsString> = app.list.files().iter().collect();
            assert_in_order(&dir, &files, order, &format!("part {parts}"));
            FILES_LOOKED_AT.set(looks);
            parts += 1;
            if parts == 2 {
                // A part that could not be sent, as the window had not taken the one before: its
                // images and the folder it read go with the next one.
                let Some(Ok((rel, _, files, _))) = fed.walk.next() else {
                    panic!("no folder left to read");
                };
                let images = files.into_iter().map(|(n, id)| (rel.join(n).into(), id));
                fed.so_far.extend(images);
                let dropped = fed.sent.next_part(&fed.so_far).expect("a part");
                fed.sent.read_whole = dropped.read;
            }
        }
        assert_eq!(app.list.files().len(), names.len());
        assert_eq!(FILES_LOOKED_AT.get(), names.len() - 2, "the parts' looks");
        let known = fed.sent.take_keys();
        let whole = fed.sent.sorted(fed.so_far.clone(), known);
        assert_eq!(
            FILES_LOOKED_AT.get(),
            names.len(),
            "one look for each image"
        );
        assert_eq!(
            app.list.files(),
            whole.files(),
            "the parts in the order of the whole list"
        );
    }

    /// Risk: a slideshow of a tree on a share goes on showing for minutes the images just hidden.
    #[test]
    fn images_no_longer_shown_leave_the_list_at_once() {
        let dir = temp_dir();
        for name in ["a.png", ".b.png", ".h/c.png", "s/d.png"] {
            fs::create_dir_all(dir.join(name).parent().unwrap()).unwrap();
            image::RgbImage::new(2, 2).save(dir.join(name)).unwrap();
        }
        fs::write(dir.join("s/e.raf"), "raw").unwrap();
        let (mut app, ctx) = app_on(&dir);
        app.config.show_hidden = true;
        app.config.list_raw = true;
        app.folder.include_subfolders(true);
        app.start_listing(&ctx);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        let names = |names: &[&str]| -> Vec<OsString> { names.iter().map(Into::into).collect() };
        let all = names(&[".b.png", ".h/c.png", "a.png", "s/d.png", "s/e.raf"]);
        assert_eq!(app.list.files(), all);
        app.toggle_hidden_files(&ctx);
        assert!(app.folder.is_listing(), "the tree is read again");
        assert_eq!(
            app.list.files(),
            names(&["a.png", "s/d.png", "s/e.raf"]),
            "at once"
        );
        app.config.list_raw = false;
        app.types_changed(&ctx);
        assert_eq!(app.list.files(), names(&["a.png", "s/d.png"]));
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
    }

    /// The names with the file types shown, and whether a new listing of the folder gives the same.
    fn names_as_a_new_listing_gives_them(
        app: &mut crate::App,
        ctx: &egui::Context,
    ) -> Vec<OsString> {
        let shown = app.list.files().to_vec();
        app.start_listing(ctx);
        wait_until(app, ctx, |a| !a.folder.is_listing());
        assert_eq!(shown, app.list.files(), "as a new listing gives them");
        shown
    }

    /// Every choice of types shows the list that a new listing makes, in every kind of order, with
    /// no read of the folder. Risk: a type ticked waits for minutes on a share, an image of a
    /// hidden folder that the walk reaches through a link is lost with its type, or the files come
    /// back in another order.
    #[test]
    fn the_types_ticked_change_the_list_without_a_listing() {
        let dir = temp_dir();
        for name in ["a.png", ".h/c.png", "s/d.png"] {
            fs::create_dir_all(dir.join(name).parent().unwrap()).unwrap();
            image::RgbImage::new(2, 2).save(dir.join(name)).unwrap();
        }
        std::os::unix::fs::symlink(".h", dir.join("link")).unwrap();
        fs::write(dir.join("s/e.raf"), "raw").unwrap();
        fs::write(dir.join("b.raf"), "longer raw").unwrap();
        let (mut app, ctx) = app_on(&dir);
        app.folder.include_subfolders(true);
        let orders = [listing::Sort::Name, listing::Sort::Size];
        for sort in orders {
            app.config.sort = sort;
            for first in [(true, true), (true, false), (false, true)] {
                (app.config.list_images, app.config.list_raw) = first;
                app.start_listing(&ctx);
                wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
                for (images, raw, count) in [
                    (true, false, 3),
                    (false, true, 2),
                    (true, true, 5),
                    (false, false, 0),
                    (true, true, 5),
                ] {
                    let listings = app.folder.listings_started;
                    (app.config.list_images, app.config.list_raw) = (images, raw);
                    app.types_changed(&ctx);
                    assert!(app.status_bar.folder_size().owes_a_sum());
                    wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
                    assert_eq!(app.folder.listings_started, listings, "the folder was read");
                    assert!(app.lists_the_tree_whole(), "a change is read as before");
                    assert_eq!(app.list.files().len(), count, "{:?}", app.list.files());
                    names_as_a_new_listing_gives_them(&mut app, &ctx);
                }
            }
        }
    }

    /// Risk: an order by date or size on a share looks at every RAW file again each time RAW is
    /// ticked, or looks at files that are not shown.
    #[test]
    fn a_file_is_looked_at_once_its_type_is_shown() {
        let dir = temp_dir();
        save_images(&dir, 2, &["a.png"]);
        fs::write(dir.join("b.raf"), "raw").unwrap();
        let (mut app, ctx) = app_on(&dir);
        (app.config.sort, app.config.list_raw) = (listing::Sort::Size, false);
        app.start_listing(&ctx);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        let not_shown = |a: &crate::App| a.list.rows().not_shown().as_ref().clone();
        let rows_now = |a: &crate::App, types, looks: &mut usize| {
            let order = (
                a.config.sort,
                a.config.sort_ascending,
                a.config.sort_case_sensitive,
            );
            (not_shown(a).sorted(types, order, |_| {
                *looks += 1;
                super::SortKey::Size(Some(3))
            }))
            .len()
        };
        let (mut looks, every) = (0, listing::Types::every(false));
        assert_eq!(rows_now(&app, every, &mut looks), 1);
        assert_eq!(looks, 1, "it was never shown");
        for raw in [true, false] {
            app.config.list_raw = raw;
            app.types_changed(&ctx);
            wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        }
        assert_eq!(rows_now(&app, every, &mut looks), 1);
        assert_eq!(looks, 1, "its size is known from when it was shown");
    }

    /// A file gone while its type is not shown does not come back with it, and a new one does.
    /// Taking every row out takes none of those not shown out. Risk: a file deleted elsewhere is
    /// shown again, or Delete acts on a file that the user cannot see.
    #[test]
    fn files_not_shown_follow_the_folder_and_are_no_rows() {
        let dir = temp_dir();
        save_images(&dir, 2, &["a.png", "c.png"]);
        for name in ["b.raf", "d.raf"] {
            fs::write(dir.join(name), "raw").unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        app.config.list_raw = false;
        app.start_listing(&ctx);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(app.list.files(), ["a.png", "c.png"]);
        app.remove_indices(&ctx, &[0, 1]);
        assert!(app.list.files().is_empty());
        fs::remove_file(dir.join("b.raf")).unwrap();
        fs::write(dir.join("new.raf"), "raw").unwrap();
        app.start_listing(&ctx);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        app.config.list_raw = true;
        app.types_changed(&ctx);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(app.list.files(), ["a.png", "c.png", "d.raf", "new.raf"]);
    }

    /// Risk: an order chosen while the files of a type just ticked are sorted leaves them out, or
    /// puts them in by sizes that were never read. The folders shown together are read again.
    #[test]
    fn types_ticked_come_in_the_order_chosen_meanwhile() {
        let dir = temp_dir();
        for name in ["d/c.png", "e/a.png"] {
            fs::create_dir(dir.join(name).parent().unwrap()).unwrap();
            image::RgbImage::new(2, 2).save(dir.join(name)).unwrap();
        }
        fs::write(dir.join("d/b.raf"), "raw").unwrap();
        fs::write(dir.join("e/a.raf"), "longer raw").unwrap();
        let (mut app, ctx) = app_on(&dir);
        app.config.list_raw = false;
        app.open_folders(&ctx, vec![dir.join("d"), dir.join("e")]);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(app.list.files().len(), 2);
        let listings = app.folder.listings_started;
        app.config.list_raw = true;
        app.types_changed(&ctx);
        for sort in [
            listing::Sort::Size,
            listing::Sort::Name,
            listing::Sort::Size,
        ] {
            app.config.sort = sort;
            app.sort_changed(&ctx);
        }
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(app.folder.listings_started, listings);
        assert_eq!(names_as_a_new_listing_gives_them(&mut app, &ctx).len(), 4);
    }

    /// Risk: a file written since it was last shown comes back in its old place by date or size, or
    /// a share goes on being read for a type that is no longer ticked.
    #[test]
    fn a_type_ticked_while_the_folder_is_read_is_looked_at_anew() {
        let dir = temp_dir();
        save_images(&dir, 2, &["a.png", "b.png"]);
        fs::write(dir.join("c.raf"), "raw").unwrap();
        let (mut app, ctx) = app_on(&dir);
        (app.config.sort, app.config.sort_ascending) = (listing::Sort::Size, true);
        app.config.list_raw = true;
        app.start_listing(&ctx);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        for (length, unticked_first) in [(2_000, true), (3_000, false)] {
            let grown = if unticked_first { "a.png" } else { "b.png" };
            let show_images = |app: &mut crate::App, on| {
                app.config.list_images = on;
                app.types_changed(&ctx);
            };
            if unticked_first {
                show_images(&mut app, false);
            }
            let file = fs::OpenOptions::new().append(true).open(dir.join(grown));
            file.unwrap().set_len(length).unwrap();
            app.start_listing(&ctx);
            if !unticked_first {
                show_images(&mut app, false);
            }
            show_images(&mut app, true);
            wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
            assert_eq!(app.list.files().last().unwrap(), grown);
            names_as_a_new_listing_gives_them(&mut app, &ctx);
        }
        // Unticked again before its files are sorted.
        app.config.list_raw = false;
        app.types_changed(&ctx);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        app.config.list_raw = true;
        app.types_changed(&ctx);
        let sorts_raw = app.folder.ticked_stop.clone();
        app.config.list_raw = false;
        app.types_changed(&ctx);
        assert!(sorts_raw.load(std::sync::atomic::Ordering::Relaxed));
    }

    /// Risk: a type unticked just after a folder is opened stays shown until a large tree is read.
    #[test]
    fn a_saved_list_shows_only_the_types_ticked_now() {
        let dir = temp_dir();
        let (mut app, ctx) = app_on(&dir);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        app.config.list_raw = false;
        let names = vec![("a.png".into(), None), ("b.raf".into(), None)];
        let order = (listing::Sort::Name, true, true);
        let rows = super::Rows::sorted(names, order, |_, _| super::SortKey::Name);
        app.take_saved_list(&ctx, rows);
        assert_eq!(app.list.files(), ["a.png"]);
    }

    /// Risk: a type ticked while a large tree is read starts the reading over, or its files found
    /// before or after are missing at the end.
    #[test]
    fn types_ticked_while_a_tree_is_read_take_effect_at_once() {
        let order = (listing::Sort::Name, true, true);
        let dir = temp_dir();
        for folder in ["s", "t"] {
            fs::create_dir(dir.join(folder)).unwrap();
        }
        save_images(&dir, 2, &["a.png", "s/b.png", "t/c.png"]);
        for name in ["r.raf", "s/r.raf", "t/r.raf"] {
            fs::write(dir.join(name), "raw").unwrap();
        }
        for (raw_before, raw_after) in [(false, true), (true, false)] {
            let (mut app, ctx) = app_on(&dir);
            (app.config.sort, app.config.sort_ascending) = (order.0, order.1);
            app.config.sort_case_sensitive = order.2;
            app.config.list_raw = raw_before;
            app.folder.include_subfolders(true);
            app.start_listing(&ctx);
            // What the listing sends stays in its channels until the window takes it.
            let waited = std::mem::replace(&mut app.config.list_raw, raw_after);
            assert_eq!(waited, raw_before);
            let listings = app.folder.listings_started;
            app.types_changed(&ctx);
            wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
            assert_eq!(
                app.folder.listings_started, listings,
                "it was not started over"
            );
            let shown = names_as_a_new_listing_gives_them(&mut app, &ctx);
            assert_eq!(shown.len(), if raw_after { 6 } else { 3 });
        }
    }

    /// A hundred looks wait at most `WALK_WAITS_FOR_IMAGES_AT_MOST` in all, so the walk never stops
    /// for good. Risk: a part looks at 600 to 900 images in a row, and the image awaited queues
    /// behind them (#256).
    #[test]
    fn a_parts_looks_wait_for_the_image_awaited() {
        use std::time::{Duration, Instant};
        let dir = temp_dir();
        fs::create_dir_all(dir.join("s")).unwrap();
        save_images(&dir, 2, &["a.png"]);
        let (mut app, ctx) = app_on(&dir);
        app.config.sort = listing::Sort::Modified;
        app.folder.include_subfolders(true);
        // The list in Date order, whose parts go in by the files' dates.
        app.start_listing(&ctx);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        // A part of 40 new images, found in a folder after the walk's wait before it.
        let part_of = |fed: &mut FedListing, from: usize| {
            fed.so_far = (0..from + 40)
                .map(|i| (format!("s/{i}.png").into(), None))
                .collect();
            fed.sent.up_to = from;
            let began = Instant::now();
            assert!(fed.sent.next_part(&fed.so_far).is_some());
            began.elapsed()
        };
        let awaited = app.decoding.images_awaited().clone();
        awaited.set(vec![dir.join("a.png")]);
        app.start_listing(&ctx);
        let mut fed = feed(&mut app);
        let took = part_of(&mut fed, 0);
        assert!(
            took < Duration::from_millis(200),
            "a disk of its own: {took:?}"
        );
        crate::files::base::mounts::test_mount(&dir, Some("cifs"));
        app.start_listing(&ctx);
        let mut fed = feed(&mut app);
        // The image became awaited after the walk's wait before the folder, and is decoded while
        // the part looks at its images.
        awaited.set(vec![dir.join("a.png")]);
        let decoded = awaited.clone();
        let later = threads::spawn_in_a_test(move || {
            thread::sleep(Duration::from_millis(400));
            decoded.set(Vec::new());
        });
        let took = part_of(&mut fed, 0);
        later.join().unwrap();
        assert!(
            took >= Duration::from_millis(350),
            "the looks waited: {took:?}"
        );
        // An image awaited all along holds a part's 40 looks for a second in all, not for each.
        app.start_listing(&ctx);
        let mut fed = feed(&mut app);
        awaited.set(vec![dir.join("a.png")]);
        let took = part_of(&mut fed, 0);
        assert!(
            took >= Duration::from_millis(900) && took < Duration::from_millis(2500),
            "a second in all: {took:?}"
        );
        crate::files::base::mounts::test_mount(&dir, None);
        awaited.set(Vec::new());
    }

    /// The looks that put the list in another order and those of the sort of the whole list wait
    /// too, up to a second in every hundred looks. Risk: minutes of EXIF reads on a share go before
    /// the slideshow's next image.
    #[test]
    fn every_look_of_a_walk_waits_for_the_image_awaited() {
        use std::time::{Duration, Instant};
        let dir = temp_dir();
        fs::create_dir_all(dir.join("s")).unwrap();
        save_images(&dir, 2, &["a.png"]);
        let (mut app, ctx) = app_on(&dir);
        app.config.sort = listing::Sort::Modified;
        app.folder.include_subfolders(true);
        app.start_listing(&ctx);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        crate::files::base::mounts::test_mount(&dir, Some("cifs"));
        let awaited = app.decoding.images_awaited().clone();
        let names = |prefix: &str, n: usize| -> Vec<super::ListedName> {
            (0..n)
                .map(|i| (format!("{prefix}/{i}.png").into(), None))
                .collect()
        };
        // The list's 250 names put in the listing's order with the first part: three budgets.
        app.start_listing(&ctx);
        let mut fed = feed(&mut app);
        fed.sent.to_sort_anew = names("s", 250);
        awaited.set(vec![dir.join("a.png")]);
        let began = Instant::now();
        assert!(fed.sent.next_part(&[]).is_some());
        let took = began.elapsed();
        assert!(
            took >= Duration::from_millis(2700) && took < Duration::from_millis(6000),
            "the list put in another order paused in each hundred looks: {took:?}"
        );
        // The sort of a whole list of 150 names: two budgets. The image is awaited anew, as one
        // awaited for longer than `IMAGE_AWAITED_FOR` no longer holds the walk.
        app.start_listing(&ctx);
        let mut fed = feed(&mut app);
        awaited.set(Vec::new());
        awaited.set(vec![dir.join("a.png")]);
        let began = Instant::now();
        let whole = fed.sent.sorted(names("w", 150), Vec::new());
        let took = began.elapsed();
        assert_eq!(whole.len(), 150);
        assert!(
            took >= Duration::from_millis(1800) && took < Duration::from_millis(4500),
            "the whole list's sort paused in each hundred looks: {took:?}"
        );
        crate::files::base::mounts::test_mount(&dir, None);
        awaited.set(Vec::new());
    }

    /// Risk: the late answer is dropped as another file's, and the image stays blank and the window
    /// busy.
    #[test]
    fn a_rename_asks_again_for_a_decode_on_the_way() {
        let dir = temp_dir();
        save_images(&dir, 2, &["b.png"]);
        let (mut app, ctx) = app_on(&dir);
        app.config.auto_refresh = false;
        wait_until(&mut app, &ctx, |a| !a.working());
        // A decode is on its way and its answer has not come (none is sent here).
        app.list.forget_loaded_image(0);
        let job = (u64::MAX, dir.join("b.png"), [2, 2]);
        app.list.ask_decode((0, false), job);
        fs::rename(dir.join("b.png"), dir.join("c.png")).unwrap();
        app.rename_in_list(&ctx, vec![(0, "c.png".into())]);
        // A finished rename reads the folder again, as `finish_rename_many` does.
        app.start_listing(&ctx);
        wait_until(&mut app, &ctx, |a| !a.working());
        let loaded = app.list.loaded_images().get(&0).map(|s| s.path.clone());
        assert_eq!(loaded, Some(dir.join("c.png")));
    }

    /// Risk: a later part of the tree is placed by a binary search over rows out of order.
    #[test]
    fn a_rename_keeps_the_rows_in_their_order() {
        use listing::Sort;
        for order in [(Sort::Name, true, true), (Sort::ExifOriginal, true, true)] {
            let dir = temp_dir();
            for name in ["a.png", "b.png", "c.png", "d.png", "m/1.png", "m/2.png"] {
                fs::create_dir_all(dir.join(name).parent().unwrap()).unwrap();
                image::RgbImage::new(2, 2).save(dir.join(name)).unwrap();
            }
            let (mut app, ctx) = app_on(&dir);
            let c = &mut app.config;
            (c.sort, c.sort_ascending, c.sort_case_sensitive) = order;
            app.start_listing(&ctx);
            wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
            // The tree is read a folder at a time, and the folder m is not read yet.
            app.folder.include_subfolders(true);
            app.start_listing(&ctx);
            let mut fed = feed(&mut app);
            assert!(send_part(&mut app, &ctx, &mut fed));
            app.show_file(&ctx, 0);
            app.set_selection(&ctx, [0, 2].into());
            fs::rename(dir.join("a.png"), dir.join("z.png")).unwrap();
            app.rename_in_list(&ctx, vec![(0, "z.png".into())]);
            let at = format!("after the rename, {order:?}");
            let files: Vec<&OsString> = app.list.files().iter().collect();
            assert_in_order(&dir, &files, order, &at);
            assert_eq!(app.list.rows().order(), Some(order), "{at}");
            let name = |i: usize| app.list.files()[i].to_str().unwrap().to_owned();
            assert_eq!(name(app.list.shown()), "z.png", "the image shown: {at}");
            let selected: Vec<String> = app.list.selected().iter().map(|&i| name(i)).collect();
            assert_eq!(selected, ["c.png", "z.png"], "the selection: {at}");
            while send_part(&mut app, &ctx, &mut fed) {}
            let names = ["b.png", "c.png", "d.png", "m/1.png", "m/2.png", "z.png"];
            assert_eq!(
                app.list.files(),
                names.map(OsString::from),
                "the folder read after the rename: {order:?}"
            );
        }
    }

    /// The listing that `start_listing` started, read by the test a folder at a time in place of
    /// its thread, so that the test chooses the order of its parts and the other events.
    struct FedListing {
        listing: mpsc::Sender<super::Listed>,
        parts: mpsc::SyncSender<super::TreePart>,
        /// As the listing thread holds it.
        sent: crate::model::listing_thread::PartsSent,
        so_far: Vec<super::ListedName>,
        walk: Walk,
        /// Another listing replaces it.
        stop: Arc<std::sync::atomic::AtomicBool>,
    }

    use std::collections::HashSet;
    use std::ffi::OsString;
    use std::path::PathBuf;

    /// A folder at a time.
    type Walk = Box<dyn Iterator<Item = Result<listing::WalkedFolder, super::Unread>>>;

    /// The walk of the folder shown as the listing thread makes it, except that a folder named
    /// `locked` cannot be read, as one without permission on a share (the tests run as root, which
    /// reads every folder).
    fn walk_of(app: &crate::App) -> Walk {
        let list = |path: &Path, types| match path.file_name() == Some("locked".as_ref()) {
            true => Err(io::Error::from(io::ErrorKind::PermissionDenied)),
            false => listing::list_folder(path, types),
        };
        Box::new(listing::walk_by(
            app.folder.dir(),
            app.shown_types(),
            crate::files::base::identity::disk_identity,
            |p| fs::canonicalize(p),
            list,
        ))
    }

    /// The images that the tree on disk holds, by their names in the list, and the folders that
    /// `walk_of` could not read.
    fn tree_on_disk(app: &crate::App) -> (Vec<super::ListedName>, Vec<super::Unread>) {
        let (mut files, mut left_out) = (Vec::new(), Vec::new());
        for walked in walk_of(app) {
            match walked {
                Ok((rel, _, images, _)) => files
                    .extend((images.into_iter()).map(|(n, id)| (rel.join(n).into_os_string(), id))),
                Err(unread) => left_out.push(unread),
            }
        }
        (files, left_out)
    }

    /// And no other name, each once.
    fn assert_list_holds_the_tree(app: &crate::App, at: &str) {
        let disk: HashSet<OsString> = tree_on_disk(app).0.into_iter().map(|f| f.0).collect();
        let list: HashSet<&OsString> = app.list.files().iter().collect();
        assert_eq!(list.len(), app.list.files().len(), "a name twice: {at}");
        let lacks: Vec<&OsString> = disk.iter().filter(|f| !list.contains(f)).collect();
        let gone: Vec<&&OsString> = list.iter().filter(|f| !disk.contains(**f)).collect();
        assert!(
            lacks.is_empty() && gone.is_empty(),
            "lacks {lacks:?}, gone {gone:?}: {at}"
        );
    }

    /// Takes the listing that runs from its thread, which stops, and feeds it from the test. What
    /// it sends is made as the thread makes it (`App::parts_from`, `PartsFrom::parts_sent`).
    fn feed(app: &mut crate::App) -> FedListing {
        assert!(
            app.folder.listing_sends_parts,
            "a listing of a tree that sends no parts"
        );
        let c = &app.config;
        let order = (c.sort, c.sort_ascending, c.sort_case_sensitive);
        // The thread's own stop is set below, and the test's parts wait on.
        let sent = app.parts_from(order, Arc::default()).parts_sent();
        app.folder
            .listing_stop
            .store(true, super::Ordering::Relaxed);
        let (listing, rx) = mpsc::channel();
        let (parts, part_rx) = mpsc::sync_channel(64);
        app.folder.listing_rx = super::Receiving::of(rx);
        app.folder.part_rx = super::Receiving::of(part_rx);
        FedListing {
            listing,
            parts,
            sent,
            so_far: Vec::new(),
            walk: walk_of(app),
            stop: app.folder.listing_stop.clone(),
        }
    }

    /// Feeds a listing that started since `fed` was made, after the window's frame has started the
    /// one that a change asked for (`relist_later`).
    fn feed_what_runs(app: &mut crate::App, ctx: &egui::Context, fed: &mut Option<FedListing>) {
        if app.folder.wants_relist() && !app.folder.is_listing() {
            app.start_listing(ctx);
        }
        let same = (fed.as_ref()).is_some_and(|f| Arc::ptr_eq(&f.stop, &app.folder.listing_stop));
        if !app.folder.is_listing() {
            *fed = None;
        } else if !same {
            *fed = Some(feed(app));
        }
    }

    /// Reads the next folder of the walk and sends the images in it that are new to the list as a
    /// part, which the window takes. Afterwards the list holds every image of that folder, and no
    /// name of it that it lacks now, nor one below a folder of it that is gone, judged by the
    /// walk's rules. Returns false when the walk has read every folder.
    fn send_part(app: &mut crate::App, ctx: &egui::Context, fed: &mut FedListing) -> bool {
        let (rel, dirs, files) = loop {
            match fed.walk.next() {
                None => return false,
                Some(Ok((rel, dirs, files, _))) => break (rel, dirs, files),
                Some(Err(_)) => continue,
            }
        };
        let types = app.shown_types();
        let first = fed.so_far.len();
        let images: Vec<OsString> = (files.into_iter())
            .map(|(name, _)| rel.join(name).into_os_string())
            .collect();
        (fed.so_far).extend(images.iter().map(|name| (name.clone(), None)));
        let read = listing::FolderReadWhole {
            images: &fed.so_far[first..],
            folder: &rel,
            dirs: &dirs,
            unseen: Some(&[]),
            types,
        };
        fed.sent
            .listed_before
            .note_folder(&read, &mut fed.sent.read_whole);
        if let Some(part) = fed.sent.next_part(&fed.so_far) {
            fed.parts.send(part).unwrap();
            fed.sent.part_sent(fed.so_far.len());
        }
        app.receive_listing(ctx, std::time::Duration::ZERO);
        // Nothing of the folder read is in the list that the folder no longer holds: a folder below
        // it is there when the walk of the tree reaches it.
        let subfolders: Vec<PathBuf> = (dirs.iter())
            .filter_map(|d| d.file_name())
            .map(|n| rel.join(n))
            .collect();
        let walked: HashSet<PathBuf> = (walk_of(app).flatten()).map(|(rel, ..)| rel).collect();
        for name in app.list.files() {
            let Ok(below) = Path::new(name).strip_prefix(&rel) else {
                continue;
            };
            let mut steps = below.components();
            let Some(step) = steps.next() else {
                continue;
            };
            let step = step.as_os_str();
            let there = match steps.next() {
                None => images.contains(name),
                // A hidden folder that its parent's read leaves out is not judged by it: only its
                // own read through a link, or the whole list, tells which of its names are gone.
                Some(_) => {
                    let folder = app.folder.dir().join(&rel).join(step);
                    let hidden_there = step.as_encoded_bytes().starts_with(b".")
                        && file_io::is_surely_dir(&folder);
                    subfolders.contains(&rel.join(step))
                        || walked.contains(&rel.join(step))
                        || hidden_there
                }
            };
            assert!(there, "{name:?} is gone from {rel:?}, which was read whole");
        }
        // And every image it holds is in the list.
        let lacks: Vec<&OsString> = (images.iter())
            .filter(|f| !app.list.files().contains(f))
            .collect();
        assert!(
            lacks.is_empty(),
            "{lacks:?} of {rel:?}, read whole, not in the list"
        );
        true
    }

    /// The tree as it is now in the sort order, with the folders it could not read.
    fn send_whole(app: &mut crate::App, ctx: &egui::Context, fed: &FedListing) {
        let dir = app.folder.dir().to_path_buf();
        let (files, left_out) = tree_on_disk(app);
        let c = &app.config;
        let order = (c.sort, c.sort_ascending, c.sort_case_sensitive);
        let key = |_, name: &OsString| sort_key_of(&dir, name, order.0);
        let rows = super::Rows::sorted(files, order, key);
        let listed = super::Listed {
            found: Ok(super::WhatWasListed {
                dirs: Vec::new(),
                rows: super::ListedRows::Rows(rows),
                left_out,
                read: Vec::new(),
                tree_names: Default::default(),
            }),
            read_in: std::time::Duration::ZERO,
        };
        fed.listing.send(listed).unwrap();
        app.receive_listing(ctx, std::time::Duration::ZERO);
    }

    /// So that the slideshow's next step does not wait for a decode.
    fn decode_all(app: &mut crate::App, ctx: &egui::Context) {
        let start = std::time::Instant::now();
        while !app.list.decodes_pending().is_empty()
            && start.elapsed() < std::time::Duration::from_secs(5)
        {
            app.receive_decoded(ctx);
            thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// A slideshow of a tree never changes the order of the file list, whatever comes in whatever
    /// order. `play_a_tree_through_events` draws the events from a seeded xorshift: parts of the
    /// walk, whole lists, file operations, other sort orders, hidden files, searches, the
    /// slideshow's keys, stops and starts. The tree has a link into a hidden folder, a folder
    /// reached by two paths and one that cannot be read, and its images have dates in another order
    /// than their names. Risk: images lost from the list or shown twice.
    /// After each event:
    /// - no name is twice in the list, the list is in the order that its rows hold, with a key of
    ///   it for each row, and no image that the tree on disk holds has left it;
    /// - after a part the list is in the listing's order, and after a whole list or a stop it is
    ///   the tree on disk in its sort order;
    /// - the slideshow shows no image twice in a round, and neither shows nor plans one that the
    ///   search hides. Without Repeat it ends when every image was shown, and with Repeat the next
    ///   round begins only then;
    /// - Left goes back through the images shown and Right forward again, and a stop keeps the
    ///   image shown.
    #[test]
    fn a_slideshow_keeps_its_order_through_every_listing() {
        for seed in [0x9e37_79b9_u64, 0x85eb_ca6b, 0xc2b2_ae35] {
            for random in [false, true] {
                for repeat in [false, true] {
                    play_a_tree_through_events(seed, random, repeat);
                }
            }
        }
    }

    /// What the test knows of the slideshow from what it showed: the names of this round, all the
    /// names, the oldest first, and how many steps Left has gone back from the newest.
    #[derive(Default)]
    struct SlidesSeen {
        round: HashSet<OsString>,
        history: Vec<OsString>,
        back: usize,
    }

    impl SlidesSeen {
        /// `on_screen` is the newest in the history.
        fn begin(&mut self, on_screen: OsString) {
            self.round = [on_screen.clone()].into();
            self.history.push(on_screen);
            self.back = 0;
        }

        /// The image the history shows `back` steps back, past the images the list no longer holds.
        fn step(&self, files: &[OsString], older: bool) -> Option<(usize, OsString)> {
            let mut back = self.back;
            loop {
                back = match older {
                    true => back + 1,
                    false => back.checked_sub(1)?,
                };
                let name = &self.history[self.history.len().checked_sub(1 + back)?];
                if files.contains(name) {
                    return Some((back, name.clone()));
                }
            }
        }

        /// Notes the image on screen as shown in this round when it is not `same_image`, and so
        /// came into the first pane in another way than by the slideshow: the image shown was
        /// deleted or left the list. The slideshow notes it too (`follow_list_in_slideshow`).
        fn note_shown_elsewhere(&mut self, app: &crate::App, same_image: &mut Option<OsString>) {
            let now = app.list.files().get(app.list.shown()).cloned();
            if app.slideshow.is_running() && now.is_some() && now != *same_image {
                self.round.extend(now.clone());
                self.history.extend(now.clone());
                self.back = 0;
                *same_image = now;
            }
        }
    }

    /// Looked at through a gate of a disk of its own, which never waits.
    fn sort_key_of(dir: &Path, name: &OsString, by: listing::Sort) -> listing::SortKey {
        let mut gate = listing::ReadsFirst::new(Default::default(), Default::default(), false);
        gate.sort_key(&dir.join(name), by)
    }

    fn assert_in_order(
        dir: &Path,
        names: &[&OsString],
        order: (listing::Sort, bool, bool),
        at: &str,
    ) {
        let key = |name: &OsString| sort_key_of(dir, name, order.0);
        let keys: Vec<_> = names.iter().map(|name| key(name)).collect();
        for k in 1..names.len() {
            let (a, b) = ((&keys[k - 1], names[k - 1]), (&keys[k], names[k]));
            assert!(
                listing::in_order(a, b, order).is_le(),
                "{:?} before {:?}, in {order:?}: {at}",
                names[k - 1],
                names[k]
            );
        }
    }

    /// As `listing::walk` reads them.
    fn walk_by_folder(dir: &Path) -> Vec<listing::WalkedFolder> {
        let types = listing::Types {
            images: true,
            raw: false,
            videos: false,
            hidden: true,
        };
        let walked = listing::walk(dir, types).flatten();
        walked
            .map(|(rel, d, images, m)| (dir.join(rel), d, images, m))
            .collect()
    }

    /// The next row after the image shown that `round` lacks, among the rows that the list shows,
    /// going on from the first row after the last. A shown image that the search hides counts as
    /// before the first row. `None` when the round has shown every row.
    fn next_unshown(app: &crate::App, round: &HashSet<OsString>) -> Option<OsString> {
        let files = app.list.files();
        let rows: Vec<usize> = match app.list.matches() {
            Some(m) => m.to_vec(),
            None => (0..files.len()).collect(),
        };
        let start = (rows.iter().position(|&i| i == app.list.shown())).map_or(0, |r| r + 1);
        (0..rows.len())
            .map(|d| &files[rows[(start + d) % rows.len()]])
            .find(|f| !round.contains(*f))
            .cloned()
    }

    /// A `--slideshow` start with the first two folders of `subfolders`, each with its subfolders.
    /// Once their trees are read the list holds every image of both. Then `dir` is opened again.
    fn several_folders_with_slideshow(
        app: &mut crate::App,
        ctx: &egui::Context,
        dir: &Path,
        subfolders: &[String],
        at: &str,
    ) {
        app.stop_slideshow(ctx);
        // The slideshow takes its first step at once and then none, and with Repeat it does not end
        // when the search shows few images, so that it runs at the end of the listing.
        let delay = std::mem::replace(&mut app.config.slideshow_delay, 3600);
        let repeat = std::mem::replace(&mut app.config.slideshow_repeat, true);
        let both: Vec<PathBuf> = subfolders[..2].iter().map(|s| dir.join(s)).collect();
        app.slideshow = crate::viewer::slideshow::Slideshow::new(true);
        app.open_folders(ctx, both.clone());
        app.receive_looked_up(ctx, std::time::Duration::from_secs(5));
        assert!(
            app.folder.reads_tree_in_parts(),
            "several folders read whole, without parts, so --slideshow waits: {at}"
        );
        wait_until(app, ctx, |a| !a.folder.is_listing());
        assert!(
            app.slideshow.is_running(),
            "--slideshow did not start: {at}"
        );
        let types = app.shown_types();
        let walked = |folder: &PathBuf| {
            let name = folder.strip_prefix("/").unwrap().to_path_buf();
            let images = (listing::walk(folder, types).flatten())
                .flat_map(|(rel, _, images, _)| images.into_iter().map(move |f| rel.join(f.0)));
            images
                .map(move |f| name.join(f).into_os_string())
                .collect::<Vec<_>>()
        };
        let want: HashSet<OsString> = both.iter().flat_map(walked).collect();
        let list: HashSet<OsString> = app.list.files().iter().cloned().collect();
        assert_eq!(list, want, "the images of both folders: {at}");
        app.stop_slideshow(ctx);
        app.config.slideshow_delay = delay;
        app.config.slideshow_repeat = repeat;
        open_now(app, ctx, dir.to_path_buf());
    }

    /// Opens the image `name` while a listing runs, so that its folder is read anew and the list is
    /// that image alone, and then starts the slideshow. With `slideshow_first`, the slideshow of
    /// the subfolders starts before the folder is read, as `--slideshow photo.jpg` with Include
    /// Subfolders starts it.
    fn open_one_image(
        app: &mut crate::App,
        ctx: &egui::Context,
        name: &OsString,
        order: (listing::Sort, bool, bool),
        slideshow_first: bool,
        at: &str,
    ) {
        app.stop_slideshow(ctx);
        let c = &mut app.config;
        (c.sort, c.sort_ascending, c.sort_case_sensitive) = order;
        if !app.folder.is_listing() {
            app.start_listing(ctx);
        }
        app.folder.subfolders_this_session = !slideshow_first;
        let path = app.folder.dir().join(name);
        open_now(app, ctx, path);
        assert_eq!(
            app.list.files(),
            slice::from_ref(name),
            "the image alone: {at}"
        );
        app.start_slideshow(ctx);
        app.folder.subfolders_this_session = true;
        assert!(app.folder.reads_tree_in_parts(), "its tree in parts: {at}");
    }

    /// A `--slideshow` with the first two folders of `subfolders`, stopped on an image of the first
    /// folder itself: the list goes back to the own images of both folders, and the image stays
    /// shown. Every name of several folders holds a "/", so that does not tell a subfolder. Then
    /// `dir` is opened again.
    fn several_folders_stopped_on_their_own(
        app: &mut crate::App,
        ctx: &egui::Context,
        dir: &Path,
        subfolders: &[String],
        at: &str,
    ) {
        app.stop_slideshow(ctx);
        // As in `several_folders_with_slideshow`, the slideshow does not end before the stop.
        let delay = std::mem::replace(&mut app.config.slideshow_delay, 3600);
        let repeat = std::mem::replace(&mut app.config.slideshow_repeat, true);
        let include_subfolders = std::mem::replace(&mut app.folder.subfolders_this_session, false);
        let both: Vec<PathBuf> = subfolders[..2].iter().map(|s| dir.join(s)).collect();
        app.slideshow = crate::viewer::slideshow::Slideshow::new(true);
        app.open_folders(ctx, both.clone());
        app.receive_looked_up(ctx, std::time::Duration::from_secs(5));
        wait_until(app, ctx, |a| !a.folder.is_listing());
        assert!(
            app.slideshow.is_running(),
            "--slideshow did not start: {at}"
        );
        let own = |folder: &PathBuf| {
            let name = folder.strip_prefix("/").unwrap().to_path_buf();
            let images = listing::list_folder(folder, app.shown_types()).unwrap().1;
            (images.into_iter()).map(move |f| name.join(f.0).into_os_string())
        };
        let want: HashSet<OsString> = both.iter().flat_map(own).collect();
        let first = app.list.files().iter().position(|f| want.contains(f));
        if let Some(i) = first {
            app.show_file(ctx, i);
            let stopped_on = app.list.files().get(i).cloned();
            app.stop_slideshow(ctx);
            wait_until(app, ctx, |a| !a.folder.is_listing());
            let list: HashSet<OsString> = app.list.files().iter().cloned().collect();
            assert_eq!(list, want, "the folders' own images after a stop: {at}");
            let now = app.list.files().get(app.list.shown()).cloned();
            assert_eq!(now, stopped_on, "the image stopped on: {at}");
        }
        app.stop_slideshow(ctx);
        app.config.slideshow_delay = delay;
        app.config.slideshow_repeat = repeat;
        app.folder.subfolders_this_session = include_subfolders;
        open_now(app, ctx, dir.to_path_buf());
    }

    /// One run of `a_slideshow_keeps_its_order_through_every_listing`.
    fn play_a_tree_through_events(seed: u64, random: bool, repeat: bool) {
        use actions::Action;
        let case = format!("seed {seed:x}, random {random}, repeat {repeat}");
        let dir = temp_dir();
        let mut subfolders: Vec<String> = (0..4).map(|k| format!("s{k}")).collect();
        for name in ["t0.png", "t1.png", "t2.png", "U.png", "a.png"] {
            fs::create_dir_all(&dir).unwrap();
            image::RgbImage::new(2, 2).save(dir.join(name)).unwrap();
        }
        for sub in subfolders
            .iter()
            .chain(&[".hidden".into(), "locked".into()])
        {
            fs::create_dir_all(dir.join(sub)).unwrap();
            for i in 0..5 {
                image::RgbImage::new(2, 2)
                    .save(dir.join(sub).join(format!("{i}.png")))
                    .unwrap();
            }
        }
        // The hidden folder is reached through a link only, and s2 also through s1/twice.
        std::os::unix::fs::symlink("../.hidden", dir.join("s0/in")).unwrap();
        std::os::unix::fs::symlink("../s2", dir.join("s1/twice")).unwrap();
        // Each image has a date of its own, in another order than their names.
        let mut day = seed;
        for (folder, _, images, _) in walk_by_folder(&dir) {
            for (name, _) in images {
                day = day.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                let when = UNIX_EPOCH + std::time::Duration::from_secs(day >> 34);
                let file = fs::File::options().write(true).open(folder.join(name));
                file.unwrap().set_modified(when).unwrap();
            }
        }
        let few: Vec<TempDir> = (1..=3).map(|k| few_names_tree(seed, k)).collect();
        let (mut app, ctx) = app_on(&dir);
        app.config.sort = listing::Sort::Name;
        app.config.sort_ascending = true;
        app.config.sort_case_sensitive = true;
        // On, so that a stop keeps the tree that the test's walk reads.
        app.folder.subfolders_this_session = true;
        app.config.slideshow_subfolders = true;
        app.config.slideshow_random = random;
        app.config.slideshow_repeat = repeat;
        // Each step of the slideshow comes when the test asks for it.
        app.config.slideshow_delay = 0;
        let mut x = seed;
        let mut next = |n: usize| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % n as u64) as usize
        };
        let shown_file = |app: &crate::App| app.list.files().get(app.list.shown()).cloned();
        app.show_file(&ctx, 0);
        app.start_slideshow(&ctx);
        let mut fed = None;
        feed_what_runs(&mut app, &ctx, &mut fed);
        let mut seen = SlidesSeen::default();
        seen.begin(shown_file(&app).unwrap());
        let mut renamed = 0;
        let in_config = |app: &crate::App| {
            let c = &app.config;
            (c.sort, c.sort_ascending, c.sort_case_sensitive)
        };
        for step in 0..200 {
            let mut event = next(33);
            let at = format!("{case}, step {step}, event {event}");
            // Images picked with Ctrl+click, and then an arrow key, Home or End in the slideshow,
            // half of the time with Shift held: the move clears the selection, so a Delete, Move,
            // keyword or mark after it acts on the image on screen. In a slideshow a move with
            // Shift is a plain move too.
            let rows: Vec<usize> = (0..app.list.files().len())
                .filter(|&i| app.list.shows_file(i))
                .collect();
            let picked_first = event == 29 && rows.len() > 2;
            let with_shift = picked_first && next(2) == 0;
            if picked_first {
                let picked = [rows[next(rows.len())], rows[next(rows.len())]];
                app.set_selection(&ctx, picked.into_iter().collect());
                app.panel.set_extends_selection(with_shift);
                event = [12, 13, 15, 16][next(4)];
            }
            let order_before = app.list.files().to_vec();
            let mut shown_before = shown_file(&app);
            // The names that the list shows before the event: the search's matches, or all.
            let rows_before: Vec<OsString> = (order_before.iter().enumerate())
                .filter(|&(i, _)| app.list.shows_file(i))
                .map(|(_, name)| name.clone())
                .collect();
            // Under its new name when the event renamed it.
            let mut same_image = shown_before.clone();
            // The step of the slideshow that this event made: a new image (true), or a step through
            // the history (false).
            let mut picked = None;
            match event {
                0..=2 => {
                    if let Some(f) = fed.as_mut()
                        && !send_part(&mut app, &ctx, f)
                    {
                        send_whole(&mut app, &ctx, f);
                        assert_list_holds_the_tree(&app, &at);
                    }
                    // A part goes in only into a list of the listing's order, which the first part
                    // after another order was chosen puts the list in.
                    if fed.is_some() {
                        let order = Some(in_config(&app));
                        assert_eq!(app.list.rows().order(), order, "after a part: {at}");
                    }
                }
                3 => {
                    if let Some(f) = fed.as_ref() {
                        send_whole(&mut app, &ctx, f);
                        assert_list_holds_the_tree(&app, &at);
                    }
                }
                4 => app.refresh(&ctx),
                5 => {
                    let on = !app.config.slideshow_random;
                    app.set_random_order(&ctx, on);
                    assert_eq!(app.list.files(), order_before, "R changed the list: {at}");
                    // After R off, the next image is the next one in the list after the one shown
                    // that the round has not shown.
                    if !on && seen.back == 0 && app.list.files().len() > 1 {
                        seen.round.extend(shown_before.clone());
                        let expected = next_unshown(&app, &seen.round);
                        decode_all(&mut app, &ctx);
                        let before = seen.round.clone();
                        app.slideshow_tick(&ctx);
                        picked = Some(true);
                        if let Some(expected) = expected.filter(|_| app.slideshow.is_running()) {
                            assert_eq!(shown_file(&app), Some(expected), "after R off: {at}");
                        }
                        assert_eq!(seen.round, before);
                    }
                }
                6 | 7 if !app.list.files().is_empty() => {
                    // A delete, or a move to another subfolder, of an image of the list. An entry
                    // whose file is gone (under a subfolder renamed) is left alone.
                    let i = next(app.list.files().len());
                    let from = dir.join(&app.list.files()[i]);
                    let to = dir
                        .join(&subfolders[next(subfolders.len())])
                        .join(format!("moved{step}.png"));
                    let done = match event {
                        6 => fs::remove_file(&from),
                        _ => fs::rename(&from, &to),
                    };
                    if done.is_ok() {
                        app.remove_indices(&ctx, &[i]);
                        app.folder.relist_later();
                    }
                }
                8 if !app.list.files().is_empty() => {
                    // A rename of a file, in its folder or to a name at the top that comes after
                    // every subfolder, also those not read yet.
                    let i = next(app.list.files().len());
                    let old = app.list.files()[i].clone();
                    let new = match next(2) {
                        0 => PathBuf::from(&old).with_file_name(format!("renamed{step}.png")),
                        _ => PathBuf::from(format!("zz{step}.png")),
                    };
                    if fs::rename(dir.join(&old), dir.join(&new)).is_err() {
                        continue;
                    }
                    let new = new.into_os_string();
                    if same_image.as_ref() == Some(&old) {
                        same_image = Some(new.clone());
                    }
                    if seen.round.remove(&old) {
                        seen.round.insert(new.clone());
                    }
                    for name in seen.history.iter_mut().filter(|n| **n == old) {
                        *name = new.clone();
                    }
                    app.rename_in_list(&ctx, vec![(i, new)]);
                    app.start_listing(&ctx);
                }
                9 | 10 => {
                    // A rename of a subfolder, or a move of one into another, or a delete of one.
                    let k = next(subfolders.len());
                    renamed += 1;
                    let from = subfolders[k].clone();
                    let old = dir.join(&from);
                    // The subfolders listed below it go with it.
                    let below = |s: &String| *s == from || s.starts_with(&format!("{from}/"));
                    if event == 10 && subfolders.iter().any(|s| !below(s)) {
                        fs::remove_dir_all(&old).unwrap();
                        subfolders.retain(|s| !below(s));
                        app.folder.relist_later();
                    } else {
                        let into = subfolders.iter().find(|s| !s.contains('/') && !below(s));
                        let new = match (step % 2, into) {
                            (1, Some(into)) => format!("{into}/m{renamed}"),
                            _ => format!("{from}r{renamed}"),
                        };
                        fs::rename(&old, dir.join(&new)).unwrap();
                        for s in subfolders.iter_mut().filter(|s| below(s)) {
                            *s = format!("{new}{}", &s[from.len()..]);
                        }
                        app.follow_moved_paths(
                            vec![(old, dir.join(&new))],
                            file_io::Transfer::Move,
                        );
                        app.start_listing(&ctx);
                    }
                }
                11 => {
                    app.toggle_hidden_files(&ctx);
                    // Turned off, no image in a hidden folder is left in the list at once, until
                    // the walk brings some again through a link.
                    if !app.config.show_hidden {
                        let hidden: Vec<&OsString> = (app.list.files().iter())
                            .filter(|f| f.as_encoded_bytes().starts_with(b"."))
                            .collect();
                        assert!(hidden.is_empty(), "hidden images left: {hidden:?}, {at}");
                    }
                }
                12 | 13 => {
                    let older = event == 12;
                    let expected = seen.step(app.list.files(), older);
                    let key = if older {
                        Action::Previous
                    } else {
                        Action::Next
                    };
                    decode_all(&mut app, &ctx);
                    app.move_along(&ctx, key);
                    match expected {
                        Some((back, name)) => {
                            assert_eq!(shown_file(&app), Some(name), "the history: {at}");
                            seen.back = back;
                            picked = Some(false);
                        }
                        // Left past the oldest image stays.
                        None if older => assert_eq!(shown_file(&app), shown_before, "{at}"),
                        None => picked = Some(true),
                    }
                }
                14 => {
                    let expected = seen.step(app.list.files(), false);
                    decode_all(&mut app, &ctx);
                    app.slideshow_tick(&ctx);
                    if let Some((back, name)) = expected {
                        assert_eq!(shown_file(&app), Some(name), "the history: {at}");
                        seen.back = back;
                        picked = Some(false);
                    } else {
                        picked = Some(true);
                    }
                }
                15 | 16 if !app.list.files().is_empty() => {
                    let key = if event == 15 {
                        Action::First
                    } else {
                        Action::Last
                    };
                    app.move_along(&ctx, key);
                    let now = shown_file(&app).unwrap();
                    // Of the search's matches.
                    let files = app.list.files();
                    let expected = match (app.list.matches(), event) {
                        (None, 15) => files.first(),
                        (None, _) => files.last(),
                        (Some(m), 15) => m.first().map(|&i| &files[i]),
                        (Some(m), _) => m.last().map(|&i| &files[i]),
                    };
                    // When the search shows no image, Home and End do nothing.
                    if let Some(expected) = expected {
                        assert_eq!(&now, expected, "Home or End: {at}");
                        // Shown as a click shows it, it joins the history when it is another image.
                        if Some(&now) != same_image.as_ref() {
                            seen.history.push(now.clone());
                            seen.back = 0;
                        }
                        match event {
                            15 => seen.round = [now].into(),
                            _ => _ = seen.round.insert(now),
                        }
                    }
                }
                17 => app.config.slideshow_repeat = !app.config.slideshow_repeat,
                18 => {
                    // Another order, as the sort menu chooses it: the list is read again in it.
                    use listing::Sort;
                    let orders = [
                        (Sort::Name, true, true),
                        (Sort::Name, true, false),
                        (Sort::Name, false, true),
                        (Sort::Modified, true, true),
                        (Sort::Modified, false, false),
                        (Sort::Number, true, false),
                        (Sort::Created, true, true),
                        (Sort::Size, false, true),
                        (Sort::ExifOriginal, true, true),
                        (Sort::ExifDigitized, false, false),
                    ];
                    let (by, ascending, case) = orders[next(orders.len())];
                    let c = &mut app.config;
                    (c.sort, c.sort_ascending, c.sort_case_sensitive) = (by, ascending, case);
                    app.folder.sort_again();
                    app.start_listing(&ctx);
                }
                21 | 22 if !app.list.files().is_empty() => {
                    // An image shown by hand: a click in the file list, on a pane or `--remote
                    // show`.
                    let i = next(app.list.files().len());
                    app.show_file(&ctx, i);
                    let now = shown_file(&app).unwrap();
                    let another = Some(&now) != same_image.as_ref();
                    if another {
                        seen.round.insert(now.clone());
                        seen.history.push(now.clone());
                        seen.back = 0;
                        same_image = Some(now.clone());
                    }
                    if another && !app.config.slideshow_random {
                        let expected = next_unshown(&app, &seen.round);
                        shown_before = Some(now);
                        decode_all(&mut app, &ctx);
                        app.slideshow_tick(&ctx);
                        picked = Some(true);
                        if let Some(expected) = expected.filter(|_| app.slideshow.is_running()) {
                            let what = "after an image shown by hand";
                            assert_eq!(shown_file(&app), Some(expected), "{what}: {at}");
                        }
                    }
                }
                25 if subfolders.len() > 1 => {
                    several_folders_with_slideshow(&mut app, &ctx, &dir, &subfolders, &at);
                    // The tree again, read whole by the test's walk, and its slideshow anew.
                    app.start_slideshow(&ctx);
                    fed = None;
                    feed_what_runs(&mut app, &ctx, &mut fed);
                    if let Some(f) = fed.as_ref() {
                        send_whole(&mut app, &ctx, f);
                    }
                    feed_what_runs(&mut app, &ctx, &mut fed);
                    seen = SlidesSeen::default();
                    seen.begin(shown_file(&app).unwrap());
                    same_image = shown_file(&app);
                }
                26 | 27 => {
                    // One image opened in an order that looks at the files, and then its tree read
                    // in parts, or `--slideshow photo.jpg` with Include Subfolders. The list is
                    // that image alone, with no key, and every part goes in by the keys.
                    let top = app
                        .list
                        .files()
                        .iter()
                        .find(|f| !f.as_encoded_bytes().contains(&b'/'));
                    let Some(name) = top.cloned() else {
                        continue;
                    };
                    use listing::Sort;
                    let orders = [
                        (Sort::Modified, true, true),
                        (Sort::Modified, false, false),
                        (Sort::Created, true, true),
                        (Sort::Size, false, true),
                        (Sort::ExifOriginal, true, true),
                    ];
                    let order = orders[next(orders.len())];
                    open_one_image(&mut app, &ctx, &name, order, event == 27, &at);
                    fed = None;
                    feed_what_runs(&mut app, &ctx, &mut fed);
                    seen = SlidesSeen::default();
                    seen.begin(shown_file(&app).unwrap());
                    same_image = shown_file(&app);
                }
                30 if subfolders.len() > 1 => {
                    // A stop on an image of one of several folders given, itself and not in a
                    // subfolder.
                    several_folders_stopped_on_their_own(&mut app, &ctx, &dir, &subfolders, &at);
                    app.start_slideshow(&ctx);
                    fed = None;
                    feed_what_runs(&mut app, &ctx, &mut fed);
                    if let Some(f) = fed.as_ref() {
                        send_whole(&mut app, &ctx, f);
                    }
                    feed_what_runs(&mut app, &ctx, &mut fed);
                    seen = SlidesSeen::default();
                    seen.begin(shown_file(&app).unwrap());
                    same_image = shown_file(&app);
                }
                31 => {
                    // The tree opened anew in an order by date, and stopped on the image that its
                    // first part showed by itself. The whole list that comes after keeps it.
                    app.stop_slideshow(&ctx);
                    let c = &mut app.config;
                    (c.sort, c.sort_ascending, c.sort_case_sensitive) =
                        (listing::Sort::Modified, next(2) == 0, true);
                    open_now(&mut app, &ctx, dir.clone());
                    app.start_slideshow(&ctx);
                    fed = None;
                    feed_what_runs(&mut app, &ctx, &mut fed);
                    let Some(f) = fed.as_mut() else {
                        continue;
                    };
                    send_part(&mut app, &ctx, f);
                    app.stop_slideshow(&ctx);
                    let stopped_on = shown_file(&app);
                    if let Some(f) = fed.as_ref() {
                        send_whole(&mut app, &ctx, f);
                    }
                    // A list still empty after the first part shows no image to keep.
                    if stopped_on.is_some() {
                        let now = shown_file(&app);
                        assert_eq!(now, stopped_on, "a whole list after a stop: {at}");
                    }
                    feed_what_runs(&mut app, &ctx, &mut fed);
                    app.start_slideshow(&ctx);
                    feed_what_runs(&mut app, &ctx, &mut fed);
                    seen = SlidesSeen::default();
                    if let Some(name) = shown_file(&app) {
                        seen.begin(name);
                    }
                    same_image = shown_file(&app);
                }
                28 => {
                    // A sidecar written in an order that looks at the files: the folder is read
                    // again. In an EXIF date order its whole list keeps the list's order and comes
                    // without keys (`listing::kept_order`). Half of the time a file is deleted
                    // between the start of that listing and its whole list, which still holds it.
                    use listing::Sort;
                    let orders = [
                        (Sort::ExifOriginal, true, true),
                        (Sort::ExifDigitized, false, true),
                        (Sort::Modified, true, true),
                        (Sort::Created, false, false),
                        (Sort::Size, true, false),
                    ];
                    let order = orders[next(orders.len())];
                    let c = &mut app.config;
                    (c.sort, c.sort_ascending, c.sort_case_sensitive) = order;
                    app.folder.sort_again();
                    app.start_listing(&ctx);
                    feed_what_runs(&mut app, &ctx, &mut fed);
                    if let Some(f) = fed.as_ref() {
                        send_whole(&mut app, &ctx, f);
                    }
                    // The whole list may have taken the image shown out, and the next one is shown
                    // before the image deleted below, which may be that one.
                    seen.note_shown_elsewhere(&app, &mut same_image);
                    app.start_listing(&ctx);
                    feed_what_runs(&mut app, &ctx, &mut fed);
                    let before = app.list.files().to_vec();
                    let (tree, left_out) = tree_on_disk(&app);
                    if next(2) == 0 && !before.is_empty() {
                        let i = next(before.len());
                        if fs::remove_file(dir.join(&before[i])).is_ok() {
                            app.remove_indices(&ctx, &[i]);
                            app.folder.relist_later();
                        }
                    }
                    let exif = matches!(order.0, Sort::ExifOriginal | Sort::ExifDigitized);
                    let kept = (exif).then(|| listing::kept_order(before, &tree)).flatten();
                    let rows = match kept {
                        Some(kept) => super::ListedRows::InListOrder(kept, Default::default()),
                        None => {
                            super::ListedRows::Rows(super::Rows::sorted(tree, order, |_, name| {
                                sort_key_of(&dir, name, order.0)
                            }))
                        }
                    };
                    if let Some(f) = fed.as_ref() {
                        let listed = super::Listed {
                            found: Ok(super::WhatWasListed {
                                dirs: Vec::new(),
                                rows,
                                left_out,
                                read: Vec::new(),
                                tree_names: Default::default(),
                            }),
                            read_in: std::time::Duration::ZERO,
                        };
                        f.listing.send(listed).unwrap();
                        app.receive_listing(&ctx, std::time::Duration::ZERO);
                    }
                }
                32 => {
                    // One to three names listed in an order that looks at the files, then another
                    // such order chosen, and the parts of the walk in it.
                    use listing::Sort;
                    let orders = [
                        (Sort::Modified, true, true),
                        (Sort::Modified, false, false),
                        (Sort::Created, true, true),
                        (Sort::Size, true, true),
                        (Sort::Size, false, true),
                        (Sort::ExifOriginal, true, true),
                        (Sort::ExifDigitized, false, true),
                    ];
                    let a = next(orders.len());
                    let b = (a + 1 + next(orders.len() - 1)) % orders.len();
                    let k = next(few.len());
                    let few = (few[k].as_path(), k + 1, next(2) == 0);
                    let orders = (orders[a], orders[b]);
                    few_names_then_another_order(&mut app, &ctx, few, orders, &dir, &at);
                    app.start_slideshow(&ctx);
                    fed = None;
                    feed_what_runs(&mut app, &ctx, &mut fed);
                    if let Some(f) = fed.as_ref() {
                        send_whole(&mut app, &ctx, f);
                    }
                    feed_what_runs(&mut app, &ctx, &mut fed);
                    seen = SlidesSeen::default();
                    seen.begin(shown_file(&app).unwrap());
                    same_image = shown_file(&app);
                }
                23 | 24 => {
                    // A search narrowed, widened or cleared while the slideshow runs.
                    let queries = ["", "re:^s", "re:^s[01]/", r"re:[0-2]\.png$", "re:^t"];
                    app.search.set_query(queries[next(queries.len())]);
                    app.update_search(&ctx);
                }
                _ => {
                    app.stop_slideshow(&ctx);
                    assert_eq!(
                        shown_file(&app),
                        shown_before,
                        "a stop keeps the image: {at}"
                    );
                    assert!(app.panel.scrolls_to_shown(), "scrolled to it: {at}");
                }
            }
            // An image that came into the first pane in another way than by the slideshow is shown
            // in this round.
            if picked.is_none() && !matches!(event, 15 | 16) {
                seen.note_shown_elsewhere(&app, &mut same_image);
            }
            let now = shown_file(&app);
            if picked == Some(true) {
                // A new image: one the round has not shown, or the first of a new round with Repeat
                // once every image was shown. The image on screen counts as shown, also when it
                // came there because the one before it was deleted.
                seen.round.extend(shown_before.clone());
                let all_shown = rows_before.iter().all(|f| seen.round.contains(f));
                if !app.slideshow.is_running() {
                    assert!(all_shown, "stopped before every match was shown: {at}");
                    assert!(!app.config.slideshow_repeat, "stopped with Repeat: {at}");
                } else if now != shown_before {
                    let now = now.clone().unwrap();
                    assert!(
                        app.list.shows_file(app.list.shown()),
                        "a slide that the search hides: {now:?}, {at}"
                    );
                    if all_shown {
                        assert!(app.config.slideshow_repeat, "went on without Repeat: {at}");
                        seen.round = shown_before.iter().cloned().collect();
                    }
                    assert!(
                        !seen.round.contains(&now),
                        "shown twice in a round: {now:?}, {at}"
                    );
                    seen.round.insert(now.clone());
                    seen.history.push(now);
                    seen.back = 0;
                } else {
                    // It stays only when the search shows no other image than the one on screen.
                    let others = rows_before.iter().any(|f| Some(f) != shown_before.as_ref());
                    assert!(!others, "a tick held the slideshow: {at}");
                    // With Repeat the tick began a new round, in which only the image on screen
                    // counts as shown. An empty list has no tick.
                    if !order_before.is_empty() {
                        seen.round = shown_before.iter().cloned().collect();
                    }
                }
            }
            if picked_first {
                app.panel.set_extends_selection(false);
                let on_screen = Some(vec![app.list.shown()]);
                let shift = match with_shift {
                    true => "Shift and ",
                    false => "",
                };
                assert_eq!(
                    app.targets().map(|t| t.to_vec()),
                    on_screen,
                    "the targets after {shift}a key: {at}"
                );
                // Nothing is selected but images that were on screen.
                let never_shown: Vec<&OsString> = (app.list.selected().iter())
                    .map(|&i| &app.list.files()[i])
                    .filter(|name| !seen.history.contains(name))
                    .collect();
                assert!(
                    never_shown.is_empty(),
                    "selected, never shown: {never_shown:?}, {at}"
                );
            }
            feed_what_runs(&mut app, &ctx, &mut fed);
            // Nothing that the slideshow plans to show next is an image the search hides.
            if app.slideshow.is_running() {
                app.follow_list_in_slideshow();
                let hidden: Vec<usize> = (app.slideshow.planned_places())
                    .chain(app.slideshow.pool().iter().copied())
                    .filter(|&i| !app.list.shows_file(i))
                    .collect();
                assert!(
                    hidden.is_empty(),
                    "planned, the search hides {hidden:?}: {at}"
                );
            }
            // The round the test keeps is the slideshow's own, for every image of the list.
            if app.slideshow.is_running() {
                let differ: Vec<(&OsString, bool)> = (app.list.files().iter())
                    .map(|f| (f, seen.round.contains(f)))
                    .filter(|&(f, in_ours)| in_ours != app.slideshow.has_shown(f))
                    .collect();
                assert!(
                    differ.is_empty(),
                    "the round differs, (name, in ours): {differ:?}, {at}"
                );
            }
            let files = app.list.files().to_vec();
            let unique: HashSet<&OsString> = files.iter().collect();
            assert_eq!(unique.len(), files.len(), "a name twice in the list: {at}");
            // No image the list held is gone from it while the tree on disk holds it.
            let disk: HashSet<OsString> = tree_on_disk(&app).0.into_iter().map(|f| f.0).collect();
            // But for the names that are gone, whose files the order cannot look at.
            let in_place: Vec<&OsString> = files.iter().filter(|f| disk.contains(*f)).collect();
            // And in an order that looks at the files every row carries a key of that order.
            if let Some(order) = app.list.rows().order() {
                assert_in_order(&dir, &in_place, order, &at);
            }
            assert_keys_of_the_order(&app, &at);
            // Show Hidden Files turned off takes out the images of a hidden folder by their names,
            // also those that the walk reaches through a link, and brings those back.
            let hidden_off = event == 11 && !app.config.show_hidden;
            // One image opened is the list alone until its tree is read, and so is a tree opened
            // anew until its walk is read.
            let one_opened = matches!(event, 26 | 27 | 31);
            let lost: Vec<&OsString> = (order_before.iter())
                .filter(|f| !one_opened && disk.contains(*f) && !unique.contains(f))
                .filter(|f| !(hidden_off && f.as_encoded_bytes().starts_with(b".")))
                .collect();
            assert!(
                lost.is_empty(),
                "gone from the list, still on disk: {lost:?}, {at}"
            );
            if !app.slideshow.is_running() {
                // Stopped by the test or at the end of a round without Repeat. The list is the tree
                // on disk once it is read, and the slideshow starts again where it stopped.
                let kept = shown_file(&app);
                if let Some(f) = fed.as_ref() {
                    send_whole(&mut app, &ctx, f);
                }
                feed_what_runs(&mut app, &ctx, &mut fed);
                assert_list_holds_the_tree(&app, &at);
                let all: Vec<&OsString> = app.list.files().iter().collect();
                let order = in_config(&app);
                assert_eq!(app.list.rows().order(), Some(order), "a whole list: {at}");
                assert_in_order(&dir, &all, order, &at);
                if kept.as_ref().is_some_and(|k| disk.contains(k)) {
                    assert_eq!(shown_file(&app), kept, "the image kept after a stop: {at}");
                }
                app.config.slideshow_repeat = repeat;
                app.start_slideshow(&ctx);
                feed_what_runs(&mut app, &ctx, &mut fed);
                seen = SlidesSeen::default();
                if let Some(name) = shown_file(&app) {
                    seen.begin(name);
                }
            }
        }
        app.stop_slideshow(&ctx);
        fs::remove_dir_all(&dir).unwrap();
        for few in few {
            fs::remove_dir_all(&few).unwrap();
        }
    }

    /// A tree for a run of `play_a_tree_through_events`, with `k` images at its top and two folders
    /// below. Its images have sizes and dates in other orders than their names.
    fn few_names_tree(seed: u64, k: usize) -> TempDir {
        let dir = temp_dir();
        let mut x = seed ^ k as u64;
        let mut next = || {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            x >> 34
        };
        let names = (0..k).map(|i| format!("f{i}.png"));
        let below = (0..4).map(|i| format!("deeper/{i}.png"));
        let further = (0..3).map(|i| format!("deeper/more/{i}.png"));
        for name in names.chain(below).chain(further) {
            let path = dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            image::RgbImage::new(1 + (next() % 9) as u32, 2)
                .save(&path)
                .unwrap();
            let when = UNIX_EPOCH + std::time::Duration::from_secs(next());
            let file = fs::File::options().write(true).open(&path);
            file.unwrap().set_modified(when).unwrap();
        }
        dir
    }

    /// Opens the tree `few` in the first of `orders`, and takes the first part of its walk, that
    /// folder alone. Then the second order is chosen, and the parts of the walk in it and its whole
    /// list come. When `moved`, an image of the list is moved into a subfolder before the first of
    /// them. Then `dir` is opened again.
    fn few_names_then_another_order(
        app: &mut crate::App,
        ctx: &egui::Context,
        (few, k, moved): (&Path, usize, bool),
        (first, then): ((listing::Sort, bool, bool), (listing::Sort, bool, bool)),
        dir: &Path,
        at: &str,
    ) {
        app.stop_slideshow(ctx);
        let c = &mut app.config;
        (c.sort, c.sort_ascending, c.sort_case_sensitive) = first;
        open_now(app, ctx, few.to_path_buf());
        let mut fed = None;
        feed_what_runs(app, ctx, &mut fed);
        assert!(send_part(app, ctx, fed.as_mut().unwrap()), "{at}");
        assert_eq!(app.list.files().len(), k, "the names at the top: {at}");
        let c = &mut app.config;
        (c.sort, c.sort_ascending, c.sort_case_sensitive) = then;
        app.folder.sort_again();
        app.start_listing(ctx);
        feed_what_runs(app, ctx, &mut fed);
        let (from, to) = (few.join("f0.png"), few.join("deeper/f0-moved.png"));
        if moved {
            fs::rename(&from, &to).unwrap();
            let i = app.list.files().iter().position(|f| f == "f0.png").unwrap();
            app.remove_indices(ctx, &[i]);
            app.folder.relist_later();
        }
        // From the first part on, the list is in the order chosen, and every part goes in by it.
        while let Some(f) = fed.as_mut() {
            if !send_part(app, ctx, f) {
                send_whole(app, ctx, f);
                break;
            }
            assert_eq!(app.list.rows().order(), Some(then), "after a part, {at}");
            let names: Vec<&OsString> = app.list.files().iter().collect();
            assert_in_order(few, &names, then, &format!("after a part, {at}"));
            assert_keys_of_the_order(app, at);
        }
        let names: Vec<&OsString> = app.list.files().iter().collect();
        assert_in_order(few, &names, then, &format!("the whole list, {at}"));
        if moved {
            fs::rename(&to, &from).unwrap();
        }
        open_now(app, ctx, dir.to_path_buf());
    }

    /// In an order that looks at the files, every row carries a key of that order. The types make
    /// this so (`Rows`), and this checks that they do.
    fn assert_keys_of_the_order(app: &crate::App, at: &str) {
        use crate::model::listing::{Sort, SortKey};
        let rows = app.list.rows();
        let Some((by, ..)) = rows.order().filter(|o| o.0.looks_at_files()) else {
            return;
        };
        for i in 0..rows.len() {
            let of_the_order = matches!(
                (by, rows.key(i)),
                (Sort::Modified | Sort::Created, Some(SortKey::Time(_)))
                    | (Sort::Size, Some(SortKey::Size(_)))
                    | (
                        Sort::ExifOriginal | Sort::ExifDigitized,
                        Some(SortKey::Exif(..))
                    )
            );
            let (name, key) = (&rows.files()[i], rows.key(i));
            assert!(of_the_order, "{name:?} has the key {key:?} in {by:?}: {at}");
        }
    }

    /// Risk: a collection's list is under "/", which is on no share, and its files are looked at
    /// before the slideshow's next image.
    #[test]
    fn a_collections_sizes_on_a_share_wait_for_the_images_awaited() {
        use crate::files::base::mounts::test_mount;
        use std::time::{Duration, Instant};
        let dir = temp_dir();
        save_images(&dir, 2, &["a.png"]);
        test_mount(&dir, Some("cifs"));
        let awaited = listing::ImagesAwaited::default();
        awaited.set(vec![dir.join("shown.jpg")]);
        let given_up = awaited.clone();
        let decoded = threads::spawn_in_a_test(move || {
            thread::sleep(Duration::from_millis(300));
            given_up.set(Vec::new());
        });
        let began = Instant::now();
        let places = [std::path::PathBuf::from("/")];
        let total = super::total_size_unless_on_a_share(
            &places,
            false,
            &[dir.join("a.png")],
            (&awaited, &|| true),
        );
        assert!(
            began.elapsed() >= Duration::from_millis(250),
            "{:?}",
            began.elapsed()
        );
        assert!(total > 0 && total != format::NOT_COUNTED_ON_A_SHARE);
        decoded.join().unwrap();
        // A sum whose receiver is dropped, as a new selection or search drops it, looks at no more
        // files, also while it waits at the gate.
        awaited.set(vec![dir.join("shown.jpg")]);
        let (tx, rx) = mpsc::channel();
        let mut sum = threads::Receiving::of(rx);
        let (is_wanted, paths) = (sum.is_waited_for(), [dir.join("a.png")]);
        let given = awaited.clone();
        let began = Instant::now();
        let summing = threads::spawn_in_a_test(move || {
            let total =
                super::total_size_unless_on_a_share(&places, false, &paths, (&given, &is_wanted));
            tx.send(total).unwrap_or_default();
            began.elapsed()
        });
        thread::sleep(Duration::from_millis(100));
        sum.clear();
        let took = summing.join().unwrap();
        assert!(took < Duration::from_secs(1), "{took:?}");
        awaited.set(Vec::new());
        test_mount(&dir, None);
    }

    /// And another listing ends the wait. A hundred files use up one budget of looks with their
    /// sizes (`LOOKS_PER_PAUSE`), so the keys wait with a budget of their own.
    #[test]
    fn a_sorted_collections_keys_on_a_share_wait_for_the_images_awaited() {
        use crate::files::base::mounts::test_mount;
        use std::sync::atomic::Ordering;
        use std::time::{Duration, Instant};
        use threads::Took;
        let dir = temp_dir();
        let mut gqv = String::from("#GQview collection\n");
        for k in 0..100 {
            let path = dir.join(format!("{k:03}.png"));
            image::RgbImage::new(2, 2).save(&path).unwrap();
            gqv.push_str(&format!("\"{}\"\n", path.display()));
        }
        let file = dir.join("c.gqv");
        fs::write(&file, gqv).unwrap();
        let (mut app, ctx) = app_on(&file);
        app.config.sort = listing::Sort::Modified;
        app.folder.sort_collection = true;
        test_mount(&dir, Some("cifs"));
        let awaited = app.decoding.images_awaited().clone();
        awaited.set(vec![dir.join("shown.jpg")]);
        let began = Instant::now();
        app.start_listing(&ctx);
        let listed = app.folder.listing_rx.wait(Duration::from_secs(10));
        let took = began.elapsed();
        assert!(matches!(listed, Took::Answer(_)));
        // One second of waits for the sizes and one for the keys.
        assert!(took >= Duration::from_millis(1700), "{took:?}");
        // Another listing ends the wait, and this one sends no answer.
        awaited.set(vec![dir.join("shown.jpg")]);
        let began = Instant::now();
        app.start_listing(&ctx);
        app.folder.listing_stop.store(true, Ordering::Relaxed);
        let listed = app.folder.listing_rx.wait(Duration::from_secs(10));
        let took = began.elapsed();
        assert!(matches!(listed, Took::Gone));
        assert!(took < Duration::from_millis(700), "{took:?}");
        awaited.set(Vec::new());
        test_mount(&dir, None);
        file_io::wait_for_queued_writes();
    }
}
