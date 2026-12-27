//! The thread that reads the place shown (`Listing`): a folder, a tree, several folders or a
//! collection, what it sends of it, a tree's images in parts, and what of a tree it reads again.
//! folder.rs starts it and takes what it sends.

use crate::files::file_io::{Look, forget_passing_identities, look_at, look_through};
use crate::model::folder::{file_size, modified, send_folder_sizes};
use crate::model::folder::{send_sizes, send_sizes_unless_on_a_share};
use crate::model::listing::{
    FolderRead, FolderReadWhole, FolderState, FoldersRead, ListedName, ListedTree, ListingCounter,
    NameHashes, PassedOver, ReadAlone, ReadWhole, Rows, SortKey, Types, Unread, is_listed,
    list_folder_counted, walk_tree,
};
use crate::model::saved_list;
use crate::model::saved_list::{ListKey, SaveTicket, SavedListUse};
use crate::support::threads;
use crate::{model::collections, model::listing};
use eframe::egui;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// How many changed folders of a tree are kept to be read again on their own. When more have
/// changed, the whole tree is read, so a tree that a sync client writes into every second does
/// not grow what is kept during a long rest.
pub(super) const MOST_FOLDERS_READ_AGAIN: usize = 1_000;

/// A part of a tree as a listing thread sends it.
pub(crate) struct TreePart {
    /// The images found since the part before that the list lacks, in the listing's order,
    /// each with what it is sorted by in an order that looks at the files.
    pub(super) rows: Rows,
    /// The folders read whole where the list may hold a name that is gone.
    pub(super) read: ReadWhole,
    /// In the first part of a listing that began while the list was in another order than the
    /// listing's, the list's rows as the listing began, put in the listing's order with what
    /// each is sorted by in it (`PartsFrom`'s `to_sort_anew`). The list takes them before the
    /// part goes in, so every part goes into a list of the listing's own order.
    pub(super) list_sorted_anew: Option<Rows>,
}

/// What a listing thread sends when it has read the folder.
pub(crate) struct Listed {
    /// The subfolders of the folder listed.
    pub(super) dirs: Vec<PathBuf>,
    /// The images, or an error with what could not be read when the listing failed.
    pub(super) files: Result<ListedRows, Unread>,
    /// The parts that could not be read and are left out of `files`: folders of a tree or of
    /// several folders, and entries of a collection.
    pub(super) left_out: Vec<Unread>,
    /// The folders of the place shown, each with what it was when it was read (`FolderState`), for
    /// the folder watcher and for the next listing of some of them.
    pub(super) read: FoldersRead,
    /// What it found of the names of the tree's folders.
    pub(super) tree_names: TreeNames,
    /// How long the reading took in the listing thread.
    pub(super) read_in: Duration,
}

/// What a listing reads of the place shown, and what an operation asks to have read again.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ListingReads {
    /// All of it.
    Whole,
    /// Only these folders of the open folder's tree, by their full paths, each alone, with the
    /// folders in it that are new or no longer the ones that were read. The rest of the list
    /// stays as it is.
    Folders(BTreeSet<PathBuf>),
}

impl Default for ListingReads {
    /// Nothing.
    fn default() -> Self {
        ListingReads::Folders(BTreeSet::new())
    }
}

impl ListingReads {
    /// Returns the folders that hold `files`.
    pub(crate) fn folders_of<'a>(files: impl IntoIterator<Item = &'a PathBuf>) -> ListingReads {
        let mut reads = ListingReads::default();
        reads.add_folders_of(files);
        reads
    }

    /// Adds the folders that hold `files`. The files of a folder mostly come together, so it is
    /// added once for them.
    pub(crate) fn add_folders_of<'a>(&mut self, files: impl IntoIterator<Item = &'a PathBuf>) {
        let mut last = None;
        for folder in files.into_iter().filter_map(|file| file.parent()) {
            if last.replace(folder) != Some(folder) {
                self.add(folder.to_path_buf());
            }
        }
    }

    /// Adds `folder` to what is read, or has all of it read when that is more than
    /// `MOST_FOLDERS_READ_AGAIN` folders.
    pub(super) fn add(&mut self, folder: PathBuf) {
        if let ListingReads::Folders(folders) = self {
            folders.insert(folder);
            if folders.len() > MOST_FOLDERS_READ_AGAIN {
                *self = ListingReads::Whole;
            }
        }
    }
}

/// The number of a listing, which grows with each that starts.
pub(crate) type ListingNumber = u64;

/// What is known of a tree from the listings before, for one that reads some of its folders again.
#[derive(Default)]
pub(super) struct TreeKnown {
    /// The folders watched, each with what it was when it was read.
    pub(super) watched: FoldersRead,
    /// The folders that could not be read. They are not watched, so they are tried again with the
    /// folders that changed, as the walk of the whole tree tried them before.
    pub(super) left_out: Vec<PathBuf>,
    /// What was found of the names of its folders.
    pub(super) names: TreeNames,
}

impl TreeKnown {
    /// Returns the folders that a read of some of the tree may leave as they were read. With a
    /// link in the tree there are none, as one that did not change may hold a link to what is no
    /// longer there.
    fn to_go_by(&self) -> &[FolderRead] {
        match self.names.has_link {
            true => &[],
            false => &self.watched,
        }
    }
}

/// What a listing found of the names of a tree's folders, by which a later one tells whether some
/// of the folders can be read again on their own.
#[derive(Clone, Default)]
pub(super) struct TreeNames {
    /// Whether the list holds the images of a folder that only a walk of the whole tree finds or
    /// names: one reached through a link alone, as a hidden folder is, or one that has a second
    /// name in the tree, as a bind mount gives it. A change of the link or of the other name is
    /// seen in another folder than the one it is about.
    pub(super) only_whole: bool,
    /// The mounts below the tree, now or before, with which a walk of the whole tree found no
    /// folder under two names. Another one may give a folder a second name, and one of these that
    /// goes or comes back does not. Before, any difference had the whole tree read, and an
    /// automount, which comes with a read and goes when it rests, had it read again each time.
    pub(super) mounts: HashSet<(PathBuf, OsString)>,
    /// Whether there is a link in the tree. A change in the open folder may change what it leads
    /// to, such as a photo that is gone or a hidden folder made there, with no change in the
    /// folder that holds the link.
    pub(super) has_link: bool,
}

impl TreeNames {
    /// Returns whether the whole tree has to be read for changes in some of its folders, the open
    /// folder itself among them or not (`has_open_folder`).
    pub(super) fn need_the_whole_tree(&self, has_open_folder: bool) -> bool {
        self.only_whole || (self.has_link && has_open_folder)
    }
}

/// The images of a listing as its thread sends them.
pub(crate) enum ListedRows {
    /// The images in the listing's order, or in a collection's own.
    Rows(Rows),
    /// The names of the list as the listing began, in the list's order, with the identities
    /// the listing gave them, when no name is new and the listing kept that order
    /// (`listing::kept_order`). No file was looked at, so the window gives each name what it is
    /// sorted by from its own rows (`Rows::in_step`).
    InListOrder(Vec<ListedName>),
    /// Some folders of the tree were read again, and their parts brought the names new there.
    /// The rest of the list stays as it is (`App::rows_with_folders_read_again`).
    InParts(FoldersReadAgain),
    /// Some folders of the tree were to be read again, but the whole tree has to be read, and
    /// nothing is taken from this listing.
    WholeNeeded,
}

/// The folders of a tree that a listing read again, by their names relative to the tree.
pub(crate) struct FoldersReadAgain {
    /// The folders read, each alone, and those in them that are still what was read before.
    pub(super) folders: ReadAlone,
    /// Every name they hold now, with the identities it was found with, which the names that
    /// stayed take.
    pub(super) names: Vec<ListedName>,
    /// What each of the names is sorted by now, by its place among them, in an order that looks at
    /// the files, and `None` for one that keeps what it was sorted by (`PartsSent::keys_again`).
    pub(super) keys: Vec<Option<SortKey>>,
    /// What the list is saved as for the next time the tree opens (`saved_list`), or `None` when it
    /// is not saved: the setting is off, or a folder could not be read.
    pub(super) saved_as: Option<(ListKey, SaveTicket)>,
}

/// What a listing of a tree makes its parts from, as the window gives it to the listing thread
/// when the listing starts (`App::parts_from`). The thread makes what it sends of the parts
/// from it in one way (`PartsFrom::parts_sent`), and so do the tests that feed a listing, so
/// the two cannot differ.
pub(super) struct PartsFrom {
    /// The folder listed, or the one the paths of several folders are relative to.
    pub(super) dir: PathBuf,
    /// The places listed, the folder or the several folders, which tell whether the looks at
    /// the files wait for the reads on a share.
    pub(super) places: Vec<PathBuf>,
    pub(super) recursive: bool,
    /// The listing's order, as (order, ascending, case), which its parts go into the list in.
    pub(super) order: (listing::Sort, bool, bool),
    /// Set when another listing starts, which ends the looks' waits.
    pub(super) stop: Arc<AtomicBool>,
    /// The images that the window waits for, which the looks on a share wait for.
    pub(super) awaited: crate::model::listing::ImagesAwaited,
    /// The hashes of the names that the list held when the listing began, for a listing that
    /// sends parts, which hold only the images new to the list, and none otherwise. Glimt's own
    /// changes to the list's names start another listing, so the list holds no other name of
    /// the tree until the whole list comes.
    pub(super) listed_before: NameHashes,
    /// The list's names when the listing began, for a listing that sends parts while the list
    /// is in another order than the listing's, and none otherwise. The thread puts them in the
    /// listing's order, with a look at each file in an order that looks at the files, and
    /// sends them with the first part, so that every part goes into a list of its own order.
    pub(super) to_sort_anew: Vec<ListedName>,
}

impl PartsFrom {
    /// Returns what the listing sends of a tree's parts before it has sent any. Its looks at the
    /// files wait for the reads that go first when one of the places listed is on a share.
    pub(super) fn parts_sent(&mut self) -> PartsSent {
        let (by, ascending, case) = self.order;
        let on_a_share = (self.places.iter()).any(|d| listing::is_on_a_share(d, self.recursive));
        PartsSent {
            on_a_share,
            reads_first: listing::ReadsFirst::new(
                self.stop.clone(),
                self.awaited.clone(),
                on_a_share,
            ),
            last: None,
            up_to: 0,
            listed_before: std::mem::take(&mut self.listed_before).sorted(),
            read_whole: ReadWhole::default(),
            order: (self.dir.clone(), by, ascending, case),
            keys: Vec::new(),
            to_sort_anew: std::mem::take(&mut self.to_sort_anew),
            list_sorted_anew: None,
            keys_sorted_anew: Vec::new(),
        }
    }
}

/// What a listing thread reads with, and where it sends the list and then the sizes.
pub(super) struct Listing {
    /// The folder listed, or the one the paths of a collection or of several folders are
    /// relative to.
    pub(super) dir: PathBuf,
    pub(super) types: Types,
    pub(super) by: listing::Sort,
    pub(super) ascending: bool,
    pub(super) case: bool,
    pub(super) recursive: bool,
    /// What it reads of the place.
    pub(super) reads: ListingReads,
    /// What is known of the tree when only some of its folders are read again.
    pub(super) known: TreeKnown,
    /// Set when another listing starts, so this one stops reading a tree.
    pub(super) stop: Arc<AtomicBool>,
    /// The images that the window waits for, which the walk of a tree on a share waits for.
    pub(super) awaited: crate::model::listing::ImagesAwaited,
    /// What the parts of a tree are made from.
    pub(super) parts: PartsFrom,
    /// Counts the folders and images read, which the window shows (`Folder`'s
    /// `listing_progress`).
    pub(super) counted: ListingCounter,
    /// How long the window took to take the last part, in microseconds (`Folder`'s
    /// `part_taken_in`).
    pub(super) part_taken_in: Arc<AtomicU64>,
    pub(super) tx: mpsc::Sender<Listed>,
    pub(super) size_tx: mpsc::Sender<u64>,
    /// What the listing does with the saved list of its place.
    pub(super) saved: SavedListUse,
    /// Where it sends the saved list it read, which the window shows until the listing's own
    /// list comes.
    pub(super) saved_tx: mpsc::Sender<Rows>,
    /// When the thread started reading. The time it took is measured here, in the thread,
    /// because a window that is not drawn takes the list late, and that wait is no listing.
    pub(super) started: Instant,
    pub(super) ctx: egui::Context,
}

impl Listing {
    /// Lists several folders, each folder (with its subfolders) after the other, as one list in
    /// the sort order, which in the default order by name is the names' byte order across the
    /// folders. A folder that cannot be read is left out, and sent with the list, so the others
    /// are still listed.
    /// With their subfolders, their images come in parts as they are found, as a tree's do, by
    /// their names in the list: the folder's path without its leading "/" and the name below it.
    pub(super) fn folders(mut self, folders: &[PathBuf], part_tx: mpsc::SyncSender<TreePart>) {
        let (mut read, mut left_out) = (Vec::new(), Vec::new());
        let mut files: Vec<ListedName> = Vec::new();
        let nested = (folders.iter()).any(|d| folders.iter().any(|o| o != d && d.starts_with(o)));
        let mut sent = self.parts.parts_sent();
        // The images found so far, by their names in the list, which the parts are made of.
        let mut so_far: Vec<ListedName> = Vec::new();
        // A folder inside another one given is read twice, and its second read is no part.
        let mut folders_read: HashSet<PathBuf> = HashSet::new();
        for d in folders {
            let at = d.strip_prefix("/").unwrap_or(d).to_path_buf();
            let mut part = |read: &FolderReadWhole| {
                let folder = at.join(read.folder);
                if !folders_read.insert(folder.clone()) {
                    return;
                }
                let first = so_far.len();
                let images = read.so_far[read.first..].iter();
                so_far.extend(images.map(|(n, id)| (at.join(n).into_os_string(), *id)));
                let read = FolderReadWhole {
                    so_far: &so_far,
                    first,
                    folder: &folder,
                    dirs: read.dirs,
                    types: read.types,
                };
                self.send_part(&read, &mut sent, &part_tx);
            };
            // The images of a tree are those of its parts, in the order they were found, as
            // what the parts looked at is kept by that order.
            let listed = match self.recursive {
                true => {
                    walk_tree(
                        (d, None),
                        self.types,
                        &self.stop,
                        &self.awaited,
                        &self.counted,
                        |_| {},
                        &mut part,
                    )
                }
                .map(|((_, _, tree, unread), _)| (Vec::new(), tree, unread)),
                false => {
                    let tree = vec![(d.clone(), only_time(d))];
                    (list_folder_counted(d, self.types, &self.counted))
                        .map(|(_, files)| (files, tree, Vec::new()))
                        .map_err(|e| (d.clone(), e))
                }
            };
            match listed {
                Ok((names, tree, unread)) => {
                    read.extend(tree);
                    left_out.extend(unread);
                    let at = d.strip_prefix("/").unwrap_or(d).to_path_buf();
                    files.extend(
                        (names.into_iter()).map(|(n, id)| (at.join(n).into_os_string(), id)),
                    );
                }
                // It is not watched, as a folder of a tree that cannot be read is not
                // (`walk_tree`).
                Err(unread) => left_out.push(unread),
            }
        }
        let mut known = Vec::new();
        if self.recursive {
            files = so_far;
            known = sent.take_keys();
        }
        // A folder inside another one given has its images listed once.
        if nested || !self.recursive {
            let mut seen = HashSet::new();
            let known_too = known.into_iter().chain(std::iter::repeat_with(|| None));
            let kept = (files.into_iter().zip(known_too)).filter(|(f, _)| seen.insert(f.0.clone()));
            (files, known) = kept.unzip();
        }
        forget_passing_identities(&self.dir, &mut files);
        // The whole list is in the order its parts go in by (`listing::in_order`): byte order of
        // the names for the default order, by name with Case, and the sort order otherwise. So
        // the rows never move when the whole list comes after the parts. Before, each folder's
        // images came in name order one folder after the other, in the order the folders were
        // given, while the parts went in by byte order across them.
        let rows = sent.sorted(files, known);
        // The sizes come after, as for a folder, so the list shows first.
        let paths: Vec<PathBuf> = rows.files().iter().map(|f| self.dir.join(f)).collect();
        let listed = Listed {
            dirs: Vec::new(),
            files: Ok(ListedRows::Rows(rows)),
            left_out,
            read,
            tree_names: TreeNames::default(),
            read_in: threads::now().saturating_duration_since(self.started),
        };
        if self.tx.send(listed).is_ok() {
            self.ctx.request_repaint();
            let sizes = (paths.into_iter()).filter_map(|p| file_size(&p));
            send_sizes_unless_on_a_share(folders, self.recursive, sizes, self.size_tx, &self.ctx);
        }
    }

    /// Sends that the listing failed on `unread`. The window keeps the list it shows, and
    /// watches no folder until it is listed again (`listing_failed`).
    fn send_unread(self, unread: Unread) {
        let failed = Listed {
            dirs: Vec::new(),
            files: Err(unread),
            left_out: Vec::new(),
            read: Vec::new(),
            tree_names: TreeNames::default(),
            read_in: threads::now().saturating_duration_since(self.started),
        };
        if self.tx.send(failed).is_ok() {
            self.ctx.request_repaint();
        }
    }

    /// Returns the key of the saved list of the folder listed, with its real path, or `None`
    /// when the listing neither shows nor saves one.
    fn saved_list_key(&self) -> Option<ListKey> {
        if matches!(self.saved, SavedListUse::Off) {
            return None;
        }
        let order = (self.by, self.ascending, self.case);
        let dir = listing::real_dir(&self.dir);
        Some(ListKey::of(&dir, self.recursive, self.types, order))
    }

    /// Sends the window the saved list of `key`, when there is one. The parts of a tree then
    /// bring only the images that the saved list lacks, and take out those that the folders
    /// they read no longer hold, as for a list read again.
    fn send_saved_list(&mut self, key: &ListKey) {
        let Some(rows) = saved_list::read(key) else {
            return;
        };
        if self.recursive {
            self.parts.listed_before = NameHashes::of(rows.files());
        }
        if self.saved_tx.send(rows).is_ok() {
            self.ctx.request_repaint();
        }
    }

    /// A collection's files that still exist, from its file when it has one (`saved`), in
    /// its own order unless `sort`.
    pub(super) fn collection(self, files: Vec<OsString>, saved: Option<PathBuf>, sort: bool) {
        // The window's edits of the file are written in the writer thread, and those asked for
        // before this listing are read with it.
        if saved.is_some() {
            crate::files::file_io::wait_for_queued_writes();
        }
        let paths = match saved.map(|f| collections::load_with_window_changes(&f)) {
            Some(Ok(paths)) => paths,
            _ => files.iter().map(|f| self.dir.join(f)).collect(),
        };
        // Each entry is listed by its real path, as a folder's files are, so that an entry named
        // through a link has its marks and stars and is found by `--remote select`.
        let mut files: Vec<ListedName> = (collections::by_real_path(&paths).into_iter())
            .filter_map(|(p, _)| Some(p.strip_prefix(&self.dir).ok()?.as_os_str().to_owned()))
            .map(|f| (f, None))
            .collect();
        // A list keeps only files, as `listing::kind` does in a folder. A folder or `/` named
        // in a downloaded list was kept, shown as broken, and Delete sent the whole folder to
        // the trash. Until this listing has come, `are_free_to_change` holds every file operation
        // back. Each file's identity is that of its own name, a link's and not its target's, as
        // a folder entry gives it. An entry that is gone is left out. One that could not be
        // looked at for another reason is left out too, and sent with the list, so that the
        // window tells it, or keeps the list when it shows the entry (a share that failed for a
        // moment).
        let mut left_out: Vec<Unread> = Vec::new();
        // Each look at an entry waits on a share for the image that the window waits for, as
        // a folder's looks do (`ReadsFirst`). Before, a sorted collection on a share read the
        // EXIF of every entry in a row, and the next image of a slideshow waited behind them.
        let mut gate =
            listing::ReadsFirst::for_files_anywhere(&self.awaited).ended_by(self.stop.clone());
        let sizes = keep_files_with_size(&mut files, &self.stop, |(f, identity)| {
            let path = self.dir.join(f);
            gate.before_a_look(&path);
            let m = looked_at(look_at(&path).metadata(), &path, &mut left_out)?;
            *identity = crate::files::file_io::identity_from_metadata(&path, &m);
            let meta = match m.is_symlink() {
                true => looked_at(look_through(&path).metadata(), &path, &mut left_out)?,
                false => m,
            };
            // The file types and hidden names shown in a folder are those shown in a list too.
            // A `.m3u` or downloaded list named music, documents and dot files.
            (meta.is_file() && is_listed(&path, self.types)).then_some(meta.len())
        });
        forget_passing_identities(&self.dir, &mut files);
        // Sorted, each row carries what it is sorted by in an order that looks at the files, as
        // a folder's rows do, and otherwise the collection keeps its own order.
        let (by, dir) = (self.by, &self.dir);
        let rows = match sort {
            true => Rows::sorted(files, (by, self.ascending, self.case), |_, name| {
                gate.sort_key(&dir.join(name), by)
            }),
            false => Rows::unsorted(files),
        };
        // Another listing took its place, and the entries not looked at are missing.
        if self.stop.load(Ordering::Relaxed) {
            return;
        }
        let listed = Listed {
            dirs: Vec::new(),
            files: Ok(ListedRows::Rows(rows)),
            left_out,
            read: Vec::new(),
            tree_names: TreeNames::default(),
            read_in: threads::now().saturating_duration_since(self.started),
        };
        if self.tx.send(listed).is_ok() {
            self.ctx.request_repaint();
            send_sizes(sizes.into_iter(), self.size_tx, &self.ctx);
        }
    }

    /// Notes the folder of the tree just read whole, `read`, and sends the window a part of
    /// the tree read so far, unless the part before was sent too short a time ago, as `sent`
    /// holds.
    fn send_part(
        &self,
        read: &FolderReadWhole,
        sent: &mut PartsSent,
        part_tx: &mpsc::SyncSender<TreePart>,
    ) {
        sent.listed_before.note_folder(read, &mut sent.read_whole);
        if sent.last.is_some_and(|(t, wait)| t.elapsed() < wait) {
            return;
        }
        let began = Instant::now();
        let Some(part) = sent.next_part(read.so_far) else {
            return;
        };
        // When the channel is full, the part before is not taken yet, so this one is left out,
        // and its new images and the folders it read go with the next one. What was looked at
        // of its images stays, so they are not looked at again.
        match part_tx.try_send(part) {
            Ok(()) => {
                sent.part_sent(read.so_far.len());
                self.ctx.request_repaint();
            }
            Err(mpsc::TrySendError::Full(part) | mpsc::TrySendError::Disconnected(part)) => {
                sent.read_whole = part.read;
                sent.list_sorted_anew = part.list_sorted_anew;
            }
        }
        let in_window = self.part_taken_in.load(Ordering::Relaxed);
        let wait = next_part_after(began.elapsed(), Duration::from_micros(in_window));
        sent.last = Some((Instant::now(), wait));
    }

    /// Returns the folders to read of `changed`, those of the tree that changed, and of those left
    /// out before, relative to the open folder and each above those below it.
    /// A folder that is gone, renamed or removed, or whose name a file or a link has taken, is
    /// read as the nearest one above it that is still there, which also holds what took its
    /// place. So is one that is not in the tree any more, which the watcher told late: read on
    /// its own, a hidden folder that no link leads to any more came back into the list. Returns
    /// `None` when the whole tree has to be read: when the open folder is gone, when there is a
    /// mount below it that is new, and when the names in the tree need it
    /// (`TreeNames::need_the_whole_tree`).
    fn folders_to_walk(&self, changed: &BTreeSet<PathBuf>) -> Option<Vec<PathBuf>> {
        let mounts = crate::files::new_names::mounts_below_or_test(&self.dir);
        if !mounts.is_subset(&self.known.names.mounts) {
            return None;
        }
        let mut gate = listing::ReadsFirst::for_files_anywhere(&self.awaited);
        let mut there: BTreeSet<PathBuf> = BTreeSet::new();
        let watched = self.known.watched.iter().map(|w| &w.0);
        let in_the_tree: HashSet<&Path> =
            (watched.chain(&self.known.left_out).map(PathBuf::as_path)).collect();
        let asked: BTreeSet<&PathBuf> = changed.iter().chain(&self.known.left_out).collect();
        for folder in asked {
            let mut folder = folder.as_path();
            loop {
                if in_the_tree.contains(folder) {
                    gate.before_a_look(folder);
                    let is_there = match look_at(folder) {
                        // The open folder may be named by a link.
                        Look::There(..) if folder == self.dir => true,
                        Look::There(meta, _) => meta.is_dir(),
                        Look::Gone(_) => false,
                        Look::CannotTell(..) => true,
                    };
                    if is_there {
                        break;
                    }
                }
                folder = folder.parent()?;
            }
            there.insert(folder.to_path_buf());
        }
        let has_open_folder = there.contains(&self.dir);
        if self.known.names.need_the_whole_tree(has_open_folder) {
            return None;
        }
        (there.iter())
            .map(|folder| Some(folder.strip_prefix(&self.dir).ok()?.to_path_buf()))
            .collect()
    }

    /// Sends that the whole tree has to be read in place of some of its folders.
    fn send_whole_needed(self) {
        let listed = Listed {
            dirs: Vec::new(),
            files: Ok(ListedRows::WholeNeeded),
            left_out: Vec::new(),
            read: Vec::new(),
            tree_names: TreeNames::default(),
            read_in: threads::now().saturating_duration_since(self.started),
        };
        if self.tx.send(listed).is_ok() {
            self.ctx.request_repaint();
        }
    }

    /// Sends what the walk of some folders found, `files`, as the last part, and then the listing
    /// as done with the folders it `read` and those `left_out`, the open folder's own folders
    /// `dirs` when it was read, and with every name of the folders and the identity it was found
    /// with. The list takes the parts in, which replace the folders' names with what they hold
    /// now, and keeps the rest of the tree as it is. The folders watched are those watched before
    /// that are still in the tree, with the ones read again as they were read. As a whole listing
    /// does, it looks at what the names are sorted by. The folder's size is summed later
    /// (`App::sum_folder_when_owed`). `before` is the list in an order that looks at the files.
    fn send_folders_read_again(
        mut self,
        (dirs, mut files, before): (Vec<PathBuf>, Vec<ListedName>, Option<Vec<ListedName>>),
        (read, left_out): (FoldersRead, Vec<Unread>),
        passed_over: Vec<PassedOver>,
        mut sent: PartsSent,
        part_tx: &mpsc::SyncSender<TreePart>,
    ) {
        let TreeKnown {
            mut watched, names, ..
        } = std::mem::take(&mut self.known);
        let in_tree = |path: &Path| path.strip_prefix(&self.dir).unwrap_or(path).to_path_buf();
        let mut folders = ReadAlone {
            read: read.iter().map(|(path, _)| in_tree(path)).collect(),
            ..ReadAlone::default()
        };
        let (mut second_name, mut has_link) = (false, names.has_link);
        let mut led_to: Vec<PathBuf> = Vec::new();
        for passed in passed_over {
            match passed {
                PassedOver::StillAsRead(folder) => drop(folders.still_as_read.insert(folder)),
                PassedOver::SecondName => second_name = true,
                PassedOver::LinkLeadsTo(folder) => led_to.push(self.dir.join(folder)),
                PassedOver::ALink => has_link = true,
            }
        }
        let unread: HashSet<&Path> = left_out.iter().map(|(path, _)| path.as_path()).collect();
        // What was known below a folder that cannot be read now is known no more.
        watched.retain(|(path, _)| {
            !folders.replaces(&in_tree(path)) && !path.ancestors().any(|at| unread.contains(at))
        });
        watched.extend(read);
        // A link to a folder that the tree does not hold otherwise, or a folder found under two
        // names, takes a walk of the whole tree. A folder that cannot be read is held too, as
        // the walk could not read it either.
        let whole_needed = second_name || {
            let in_the_tree: HashSet<&Path> = watched.iter().map(|w| w.0.as_path()).collect();
            (led_to.iter().map(PathBuf::as_path))
                .any(|to| !in_the_tree.contains(to) && !unread.contains(to))
        };
        if whole_needed {
            return self.send_whole_needed();
        }
        // The last part is sent whatever the time since the part before, and the listing waits
        // until the window has room for it, so that the list takes it before the listing ends.
        if let Some(part) = sent.next_part(&files) {
            if part_tx.send(part).is_err() {
                return;
            }
            self.ctx.request_repaint();
        }
        forget_passing_identities(&self.dir, &mut files);
        let keys = sent.keys_again(&files, &before.unwrap_or_default());
        let saved_as = (self.saved_list_key())
            .zip(self.saved.ticket())
            .filter(|_| left_out.is_empty());
        let tree_names = TreeNames {
            only_whole: holds_folder_reached_by_link(&self.dir, (&watched, &left_out), self.types),
            has_link,
            ..names
        };
        let listed = Listed {
            dirs,
            files: Ok(ListedRows::InParts(FoldersReadAgain {
                folders,
                names: files,
                keys,
                saved_as,
            })),
            left_out,
            read: watched,
            tree_names,
            read_in: threads::now().saturating_duration_since(self.started),
        };
        if self.tx.send(listed).is_ok() {
            self.ctx.request_repaint();
        }
    }

    /// Lists the open folder without those below it, as `walk_tree` answers.
    fn list_alone(&self) -> Result<(ListedTree, Vec<PassedOver>), Unread> {
        // The time is taken before the folder is read, so a change made while it is read is seen
        // too.
        let read = vec![(self.dir.clone(), only_time(&self.dir))];
        (list_folder_counted(&self.dir, self.types, &self.counted))
            .map(|(dirs, files)| ((dirs, files, read, Vec::new()), Vec::new()))
            .map_err(|e| (self.dir.clone(), e))
    }

    /// Lists a folder, or its tree, whose images it sends as they are read. `before` is the
    /// list in EXIF date order, which is kept if no name is new.
    pub(super) fn folder(
        mut self,
        before: Option<Vec<ListedName>>,
        part_tx: mpsc::SyncSender<TreePart>,
        subdirs_tx: mpsc::Sender<Vec<PathBuf>>,
    ) {
        // The folder is read once, also with the folders below it. Its own subfolders show at
        // once, because a large tree takes long to read whole.
        // Its images come too, a folder of the tree at a time, each part in the order the list
        // is in. The first images are sent at once, and after them at most four times a second,
        // because the window merges each part into the whole list.
        // The saved list of a folder just opened goes first, so that the window shows it while
        // the folder is read. Its key holds the folder's real path, which is looked up here.
        let key = self.saved_list_key();
        if let (SavedListUse::ShowThenSave(_), Some(key)) = (&self.saved, &key) {
            self.send_saved_list(key);
        }
        let starts = match &self.reads {
            ListingReads::Whole => None,
            ListingReads::Folders(changed) => match self.folders_to_walk(changed) {
                None => return self.send_whole_needed(),
                starts => starts,
            },
        };
        // The mounts are looked at before the walk, so that one made during it is seen later.
        let mounts = match self.recursive {
            true => crate::files::new_names::mounts_below_or_test(&self.dir),
            false => HashSet::new(),
        };
        let mut sent = self.parts.parts_sent();
        let some = (starts.as_deref()).map(|starts| (starts, self.known.to_go_by()));
        // The images of a tree come in the order the walk found them, which is the order that
        // what the parts looked at is kept by, for the sort of the whole list.
        let listed = match self.recursive {
            true => walk_tree(
                (&self.dir, some),
                self.types,
                &self.stop,
                &self.awaited,
                &self.counted,
                |dirs| {
                    if subdirs_tx.send(dirs.to_vec()).is_ok() {
                        self.ctx.request_repaint();
                    }
                },
                |read| self.send_part(read, &mut sent, &part_tx),
            ),
            false => self.list_alone(),
        };
        // It stops when another folder is listed.
        if self.stop.load(Ordering::Relaxed) {
            return;
        }
        let ((dirs, files, read, left_out), passed_over) = match listed {
            Ok(listed) => listed,
            Err(unread) => return self.send_unread(unread),
        };
        if starts.is_some() {
            let (files, read) = ((dirs, files, before), (read, left_out));
            return self.send_folders_read_again(files, read, passed_over, sent, &part_tx);
        }
        let has_second_name = (passed_over.iter()).any(|p| matches!(p, PassedOver::SecondName));
        let mut tree_names = TreeNames {
            only_whole: has_second_name
                || holds_folder_reached_by_link(&self.dir, (&read, &left_out), self.types),
            mounts: std::mem::take(&mut self.known.names.mounts),
            has_link: passed_over.contains(&PassedOver::ALink),
        };
        if !has_second_name {
            tree_names.mounts.extend(mounts);
        }
        // In an order that looks at the files, each image that a part looked at is not looked
        // at again, so each is looked at once in the walk.
        let before = before.map(|names| names.into_iter().map(|(name, _)| name).collect());
        let rows = match before.and_then(|before| listing::kept_order(before, &files)) {
            Some(mut kept) => {
                forget_passing_identities(&self.dir, &mut kept);
                ListedRows::InListOrder(kept)
            }
            None => {
                let mut files = files;
                forget_passing_identities(&self.dir, &mut files);
                let known = sent.take_keys();
                ListedRows::Rows(sent.sorted(files, known))
            }
        };
        // The whole list is saved for the next time the folder opens, only when every folder of
        // it was read. Its bytes are made before the list is sent, and packed after.
        let to_save = match (&rows, &key) {
            (ListedRows::Rows(rows), Some(key)) if left_out.is_empty() => {
                saved_list::unpacked(key, rows)
            }
            _ => None,
        };
        // The receiver is gone if another folder was opened meanwhile; then we stop.
        let listed = Listed {
            dirs,
            files: Ok(rows),
            left_out,
            read,
            tree_names,
            read_in: threads::now().saturating_duration_since(self.started),
        };
        if self.tx.send(listed).is_err() {
            return;
        }
        self.ctx.request_repaint();
        if let (Some(plain), Some(key), Some(ticket)) = (to_save, &key, self.saved.ticket()) {
            saved_list::save(key, &plain, ticket);
        }
        // The sizes come afterwards.
        send_folder_sizes(
            (&self.dir, self.recursive),
            self.types,
            self.size_tx,
            &self.ctx,
        );
    }
}

/// What a listing thread sent of a tree's parts.
pub(super) struct PartsSent {
    /// Whether one of the places listed is on a share, where each look at a file may be a round
    /// trip over the network.
    pub(super) on_a_share: bool,
    /// When it sent the last part, and how long it waits after it before the next.
    last: Option<(Instant, Duration)>,
    /// How many of the images found so far the parts sent have held.
    pub(super) up_to: usize,
    /// The hashes of the names that the list held when the listing began, sorted, which a part
    /// of new names only leaves out (`Listing`'s `listed_before`).
    pub(super) listed_before: NameHashes,
    /// The folders read whole since the last part sent where the list may hold a name that
    /// is gone, which the next part carries.
    pub(super) read_whole: ReadWhole,
    /// The folder listed, and the listing's order, which the parts go into the list in: (order,
    /// ascending, case).
    order: (PathBuf, listing::Sort, bool, bool),
    /// In an order that looks at the files, what each image found so far is sorted by, at its
    /// place among them, once a part has looked at it. A part that could not be sent keeps
    /// what it looked at here, and the whole list is sorted by it, so each image is looked at
    /// once in the walk. The thread keeps no names of the list beside it: a copy of them with
    /// their keys held 56 to 64 MB at 500,000 names.
    keys: Vec<Option<SortKey>>,
    /// The list's names to put in the listing's order with the first part, when the list was
    /// in another order (`PartsFrom`'s `to_sort_anew`), until the first part puts them in it.
    pub(super) to_sort_anew: Vec<ListedName>,
    /// The list's rows put in the listing's order, until a part that holds them is sent.
    list_sorted_anew: Option<Rows>,
    /// What the list's names put in the listing's order are sorted by, by the hashes of the
    /// names (`listing::name_hash`), sorted, for the sort of the whole list, so that each of
    /// them is looked at once in the walk. A hash that two names share is left out, and both
    /// names are looked at again.
    keys_sorted_anew: Vec<(u64, SortKey)>,
    /// The reads on a share that each look at a file waits for, the parts' looks, the list's
    /// rows put in another order and the sort of the whole list alike. Before, a part looked at
    /// the new images of every folder since the part before, 600 to 900 EXIF reads in a row,
    /// after one wait before the folder, and the image awaited queued behind them (#256).
    reads_first: listing::ReadsFirst,
}

impl PartsSent {
    /// Returns the next part of the tree read so far, `so_far`: the images found since the
    /// part before that the list did not hold, in the listing's order, with the folders read
    /// whole since the part before where a name may be gone, and in an order that looks at the
    /// files what each image is sorted by. The first part also brings the list's rows put in the
    /// listing's order, when the list was in another. Each image is looked at once, also when
    /// a part that held it could not be sent. Returns `None` when it would hold nothing.
    pub(super) fn next_part(&mut self, so_far: &[ListedName]) -> Option<TreePart> {
        // A part holds only the images found since the part before. A copy of the whole tree
        // so far cost the window a look at every name of it for each part, about half a second
        // at 500,000 names.
        let before = &self.listed_before;
        let new: Vec<usize> = (self.up_to..so_far.len())
            .filter(|&i| before.is_empty() || !before.holds(&so_far[i].0))
            .collect();
        let nothing_anew = self.to_sort_anew.is_empty() && self.list_sorted_anew.is_none();
        if new.is_empty() && self.read_whole.is_empty() && nothing_anew {
            self.up_to = so_far.len();
            return None;
        }
        let (dir, by, ascending, case) = self.order.clone();
        let order = (by, ascending, case);
        if by.looks_at_files() {
            self.keys.resize(so_far.len(), None);
        }
        // Each look waits for the reads that go first (`ReadsFirst`).
        let reads_first = &mut self.reads_first;
        let mut look = |name: &OsString| reads_first.sort_key(&dir.join(name), by);
        // The list's own rows are put in the listing's order once, before the walk's parts go
        // into them.
        if !self.to_sort_anew.is_empty() {
            let names = std::mem::take(&mut self.to_sort_anew);
            let rows = Rows::sorted(names, order, |_, name| look(name));
            self.keys_sorted_anew = keys_by_name_hash(&rows);
            self.list_sorted_anew = Some(rows);
        }
        let keys = &mut self.keys;
        let mut part: Vec<ListedName> = new.iter().map(|&i| so_far[i].clone()).collect();
        forget_passing_identities(&dir, &mut part);
        let rows = Rows::sorted(part, order, |j, name| {
            (keys[new[j]].get_or_insert_with(|| look(name))).clone()
        });
        Some(TreePart {
            rows,
            read: std::mem::take(&mut self.read_whole),
            list_sorted_anew: self.list_sorted_anew.take(),
        })
    }

    /// Notes that the part made of the first `so_far` images found was sent, so the next one
    /// holds only the images found after them.
    pub(super) fn part_sent(&mut self, so_far: usize) {
        self.up_to = so_far;
    }

    /// Takes what the parts looked at of each image found so far, by its place among them, for
    /// the sort of the whole list.
    pub(super) fn take_keys(&mut self) -> Vec<Option<SortKey>> {
        std::mem::take(&mut self.keys)
    }

    /// Returns `files`, the images of the whole list, as rows in the listing's order. Each image
    /// is sorted by what `known` holds at its place (what a part looked at), or else by what it
    /// was sorted by when the list's names were put in the listing's order, and the others are
    /// looked at now, each look after the wait for the reads that go first (`ReadsFirst`). So
    /// each image is looked at once in the walk.
    pub(super) fn sorted(
        &mut self,
        files: Vec<ListedName>,
        mut known: Vec<Option<SortKey>>,
    ) -> Rows {
        let (_, by, ascending, case) = self.order;
        let rows = Rows::sorted(files, (by, ascending, case), |i, name| {
            let known = known.get_mut(i).and_then(Option::take);
            known.unwrap_or_else(|| self.key_now(name))
        });
        self.keys_sorted_anew = Vec::new();
        rows
    }

    /// Returns what the image `name` is sorted by: as it was when the list's names were put in the
    /// listing's order, or else looked at now.
    fn key_now(&mut self, name: &OsString) -> SortKey {
        let hash = listing::name_hash(name.as_encoded_bytes());
        match (self.keys_sorted_anew).binary_search_by_key(&hash, |k| k.0) {
            Ok(at) => self.keys_sorted_anew[at].1.clone(),
            Err(_) => (self.reads_first).sort_key(&self.order.0.join(name), self.order.1),
        }
    }

    /// Returns what each of `files`, every image of the folders of a tree read again, is sorted by
    /// now, in an order that looks at the files, or `None` for one that keeps what it was sorted
    /// by. An image that is new, or whose name another file has taken since `before`, the list as
    /// the listing began, is looked at once. Before, the images that stayed all kept their keys,
    /// and a photo that another program saved anew kept its old place in the list until F5.
    ///
    /// In an order by time or size on a local disk the others are looked at too, because a file
    /// written in place kept its identity, and a look costs little there. On a share only those
    /// without an identity to compare are, as on cifs, where nothing else tells that a file is
    /// another. In an EXIF date order, where a look reads a part of the file, none of them is.
    pub(super) fn keys_again(
        &mut self,
        files: &[ListedName],
        before: &[ListedName],
    ) -> Vec<Option<SortKey>> {
        let by = self.order.1;
        let mut keys = self.take_keys();
        if !by.looks_at_files() {
            return keys;
        }
        keys.resize(files.len(), None);
        let is_exif = matches!(
            by,
            listing::Sort::ExifOriginal | listing::Sort::ExifDigitized
        );
        let before: HashMap<&OsString, crate::files::file_io::Identity> = before
            .iter()
            .map(|(name, identity)| (name, *identity))
            .collect();
        for ((name, identity), key) in files.iter().zip(&mut keys) {
            let keeps_its_key = before.get(name).is_some_and(|was| match is_exif {
                true => !crate::files::file_io::is_another_file(*was, *identity),
                false => self.on_a_share && was.is_some() && was == identity,
            });
            if key.is_none() && !keeps_its_key {
                *key = Some(self.key_now(name));
            }
        }
        keys
    }
}

/// Returns what each of `rows` is sorted by, in an order that looks at the files, by the hash
/// of its name (`listing::name_hash`), sorted by the hashes, for the whole list's sort to take
/// it from. A hash that two names share is left out, so that neither takes the other's.
fn keys_by_name_hash(rows: &Rows) -> Vec<(u64, SortKey)> {
    let mut keys: Vec<(u64, SortKey)> = (0..rows.len())
        .filter_map(|i| {
            let hash = listing::name_hash(rows.files()[i].as_encoded_bytes());
            Some((hash, rows.key(i)?.clone()))
        })
        .collect();
    keys.sort_unstable_by_key(|k| k.0);
    let shared: HashSet<u64> = (keys.windows(2))
        .filter(|w| w[0].0 == w[1].0)
        .map(|w| w[0].0)
        .collect();
    keys.retain(|k| !shared.contains(&k.0));
    keys
}

/// Returns how long a listing thread waits after it sent a part of a tree before it sends the
/// next one: four times as long as the part took `in_thread` to copy and sort or `in_window` to
/// take, whichever is longer, and at least a quarter second. Copying a long list then does not
/// slow the reading down, and the window spends at most a fifth of its time on the parts. The
/// window's merge of a part into a long list can take four times as long as the thread's copy
/// of the part (0.4 s for 500,000 names). Paced by the thread's time alone, the window then did
/// little else, and the slideshow's next image waited behind it.
pub(super) fn next_part_after(in_thread: Duration, in_window: Duration) -> Duration {
    (in_thread.max(in_window) * 4).max(Duration::from_millis(250))
}

/// Keeps the `files` that `size` finds, and returns their sizes in the order kept. `size` is
/// called once for each file, because a collection of 500,000 entries on a share would
/// otherwise take a second system call for each. Once `stop` is set no more files are looked at,
/// and they are left out: before, a collection left at once was looked through to its end, on a
/// share for a long time (#405).
fn keep_files_with_size(
    files: &mut Vec<ListedName>,
    stop: &AtomicBool,
    mut size: impl FnMut(&mut ListedName) -> Option<u64>,
) -> Vec<u64> {
    let mut sizes = Vec::new();
    files.retain_mut(|f| !stop.load(Ordering::Relaxed) && size(f).map(|n| sizes.push(n)).is_some());
    sizes
}

/// Returns the metadata that a look at `path` gave, or `None` when the look failed. A failure
/// other than a file that cannot be reached (`file_io::names_no_file`) is kept in `left_out`, to
/// be told. Before, an entry under a folder replaced by a file, or a loop of links, was kept
/// as a broken row until the collection was opened again.
fn looked_at(
    look: std::io::Result<std::fs::Metadata>,
    path: &Path,
    left_out: &mut Vec<Unread>,
) -> Option<std::fs::Metadata> {
    match look {
        Ok(meta) => Some(meta),
        Err(e) if crate::files::file_io::names_no_file(&e) => None,
        Err(e) => {
            left_out.push((path.to_path_buf(), e));
            None
        }
    }
}

/// Returns what a folder listed alone is watched by, its modification time.
fn only_time(folder: &Path) -> FolderState {
    FolderState::of_time(modified(folder))
}

/// Returns whether the tree at `dir`, whose folders are those `read` and those `left_out`, holds
/// one that the walk reached only through a link: a hidden folder that `types` leave out, or one
/// in a folder that was not read.
fn holds_folder_reached_by_link(
    dir: &Path,
    (read, left_out): (&FoldersRead, &[Unread]),
    types: Types,
) -> bool {
    let read = read.iter().map(|(path, _)| path.as_path());
    let folders: HashSet<&Path> = read.chain(left_out.iter().map(|u| u.0.as_path())).collect();
    (folders.iter()).filter(|path| **path != dir).any(|path| {
        let name = path.file_name().unwrap_or_default();
        !listing::lists_folder_named(name.as_encoded_bytes(), types)
            || path.parent().is_none_or(|above| !folders.contains(above))
    })
}

#[cfg(test)]
mod tests {
    /// A collection's entry that no file can be reached at is left out as gone, not kept to be
    /// told: one under a folder replaced by a file (ENOTDIR), and a loop of links (ELOOP).
    /// Before, either stayed as a broken row until the collection was opened again.
    #[test]
    fn an_entry_that_names_no_file_is_gone() {
        let dir = crate::support::test_support::temp_dir();
        std::fs::write(dir.join("f"), "").unwrap();
        std::os::unix::fs::symlink(dir.join("loop"), dir.join("loop")).unwrap();
        let mut left_out = Vec::new();
        let under_a_file = dir.join("f").join("a.png");
        let look = std::fs::symlink_metadata(&under_a_file);
        assert!(super::looked_at(look, &under_a_file, &mut left_out).is_none());
        let link = dir.join("loop");
        assert!(super::looked_at(link.metadata(), &link, &mut left_out).is_none());
        assert!(left_out.is_empty(), "{left_out:?}");
    }

    /// A collection's entries are looked at with one call each: those found are kept with
    /// their sizes, and those gone leave the list. None is looked at after a stop.
    #[test]
    fn a_collection_is_checked_with_one_call_per_entry() {
        let mut files = vec![("a.jpg".into(), None), ("gone.jpg".into(), None)];
        let mut calls = 0;
        let stop = std::sync::atomic::AtomicBool::new(false);
        let sizes = super::keep_files_with_size(&mut files, &stop, |f| {
            calls += 1;
            (f.0 != "gone.jpg").then_some(7)
        });
        assert_eq!(
            (files, sizes, calls),
            (vec![("a.jpg".into(), None)], vec![7], 2)
        );
        let mut files = vec![("a.jpg".into(), None), ("b.jpg".into(), None)];
        let mut calls = 0;
        super::keep_files_with_size(&mut files, &stop, |_| {
            calls += 1;
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            Some(7)
        });
        assert_eq!(calls, 1);
    }
}
