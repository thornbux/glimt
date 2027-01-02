//! The thread that reads the place shown (`Listing`): a folder, a tree, several folders or a
//! collection. folder.rs starts it and takes what it sends.

use crate::files::file_io::{Look, forget_passing_identities, look_at, look_through};
use crate::model::folder::{file_size, modified, send_folder_sizes};
use crate::model::folder::{send_sizes, send_sizes_unless_on_a_share};
use crate::model::listing::{
    FolderRead, FolderReadWhole, FolderState, FoldersRead, ListedName, ListedTree, ListingCounter,
    NameHashes, PassedOver, ReadAlone, ReadWhole, Rows, SortKey, TreeSoFar, Types, Unread,
    is_listed, list_folder_counted, walk_tree,
};
use crate::model::saved_folders::SavedFolders;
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

/// How many changed folders of a tree are read again on their own. With more, the whole tree is
/// read, so a tree that a sync client writes into every second does not grow what is kept.
pub(super) const MOST_FOLDERS_READ_AGAIN: usize = 1_000;

pub(crate) struct TreePart {
    /// The first folder with images is read whole, and a part before held some of them, in the
    /// order that the share gave them.
    pub(super) has_first_folder: bool,
    /// The images new to the list since the part before, in the listing's order.
    pub(super) rows: Rows,
    /// The folders read whole where the list may hold a name that is gone.
    pub(super) read: ReadWhole,
    /// In the first part of a listing whose order is not the list's, the list's rows put in the
    /// listing's order (`to_sort_anew`). The list takes them first, so every part goes into a list
    /// of the listing's own order.
    pub(super) list_sorted_anew: Option<Rows>,
}

pub(crate) struct Listed {
    pub(super) found: Result<WhatWasListed, NothingFound>,
    pub(super) read_in: Duration,
}

/// Why a listing brings nothing to take.
pub(crate) enum NothingFound {
    /// The folder could not be read.
    Unread(Unread),
    /// The whole tree has to be read instead of some of its folders.
    WholeNeeded,
}

pub(crate) struct WhatWasListed {
    pub(super) dirs: Vec<PathBuf>,
    pub(super) rows: ListedRows,
    /// The parts that could not be read and are left out of `rows`.
    pub(super) left_out: Vec<Unread>,
    /// Each folder with what it was when it was read, for the folder watcher and for the next
    /// listing of some of them.
    pub(super) read: FoldersRead,
    pub(super) tree_names: TreeNames,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ListingReads {
    Whole,
    /// Only these folders of the open folder's tree, by their full paths, each alone, with the
    /// folders in it that are new or no longer the ones that were read.
    Folders(BTreeSet<PathBuf>),
}

impl Default for ListingReads {
    fn default() -> Self {
        ListingReads::Folders(BTreeSet::new())
    }
}

impl ListingReads {
    pub(crate) fn folders_of<'a>(files: impl IntoIterator<Item = &'a PathBuf>) -> ListingReads {
        let mut reads = ListingReads::default();
        reads.add_folders_of(files);
        reads
    }

    /// The files of a folder mostly come together, so it is added once for them.
    pub(crate) fn add_folders_of<'a>(&mut self, files: impl IntoIterator<Item = &'a PathBuf>) {
        let mut last = None;
        for folder in files.into_iter().filter_map(|file| file.parent()) {
            if last.replace(folder) != Some(folder) {
                self.add(folder.to_path_buf());
            }
        }
    }

    /// Adds `folder`, or has the whole tree read when that is more than `MOST_FOLDERS_READ_AGAIN`.
    pub(super) fn add(&mut self, folder: PathBuf) {
        if let ListingReads::Folders(folders) = self {
            folders.insert(folder);
            if folders.len() > MOST_FOLDERS_READ_AGAIN {
                *self = ListingReads::Whole;
            }
        }
    }
}

/// Grows with each listing that starts.
pub(crate) type ListingNumber = u64;

/// What is known of a tree from the listings before, for one that reads some of its folders again.
#[derive(Default)]
pub(super) struct TreeKnown {
    pub(super) watched: FoldersRead,
    /// As `Folder::left_out`.
    pub(super) left_out: Vec<PathBuf>,
    pub(super) names: TreeNames,
}

impl TreeKnown {
    /// Returns the folders that may be left as they were read. With a link in the tree there are
    /// none, as one that did not change may hold a link to what is no longer there.
    fn to_go_by(&self) -> &[FolderRead] {
        match self.names.has_link {
            true => &[],
            false => &self.watched,
        }
    }
}

/// What a listing found of the names of a tree's folders, by which a later one tells whether some
/// of them can be read again on their own.
#[derive(Clone, Default)]
pub(super) struct TreeNames {
    /// Whether the list holds the images of a folder that only a walk of the whole tree finds: one
    /// reached through a link alone, or one with a second name in the tree, as a bind mount gives
    /// it. A change of the link or of the other name is seen in another folder.
    only_whole: bool,
    /// The mounts below the tree, now or before, that gave no folder a second name. One of these
    /// that goes or comes back needs no walk of the whole tree, as an automount does each time it
    /// rests.
    mounts: HashSet<(PathBuf, OsString)>,
    /// A change in the open folder may change what a link leads to, with no change in the folder
    /// that holds the link.
    has_link: bool,
}

impl TreeNames {
    /// Whether the whole tree has to be read for changes in some of its folders, the open folder
    /// among them or not.
    pub(super) fn need_the_whole_tree(&self, has_open_folder: bool) -> bool {
        self.only_whole || (self.has_link && has_open_folder)
    }
}

pub(crate) enum ListedRows {
    /// In the listing's order, or in a collection's own.
    Rows(Rows),
    /// The names of the list as the listing began, in the list's order, when no name is new
    /// (`listing::kept_order`). No file was looked at, so the window gives each name what it is
    /// sorted by from its own rows. Then the files not shown.
    InListOrder(Vec<ListedName>, listing::NotShown),
    /// Some folders were read again, and their parts brought the names new there.
    InParts(FoldersReadAgain),
}

/// By their names relative to the tree.
pub(crate) struct FoldersReadAgain {
    pub(super) folders: ReadAlone,
    /// Every name they hold now, with the identities it was found with, which the names that stayed
    /// take.
    pub(super) names: Vec<ListedName>,
    /// What each of the names is sorted by now, in an order that looks at the files, and `None` for
    /// one that keeps what it was sorted by (`PartsSent::keys_again`).
    pub(super) keys: Vec<Option<SortKey>>,
    /// What the list is saved as for the next time the tree opens, or `None` when it is not saved:
    /// the setting is off, or a folder could not be read.
    pub(super) saved_as: Option<(ListKey, SaveTicket)>,
}

/// What the parts of a tree are made from, as the window gives it when the listing starts. The
/// tests that feed a listing make them from it too, so the two cannot differ.
pub(super) struct PartsFrom {
    /// The folder listed, or the one the paths of several folders are relative to.
    pub(super) dir: PathBuf,
    /// They tell whether the looks at the files wait for the reads on a share.
    pub(super) places: Vec<PathBuf>,
    pub(super) recursive: bool,
    /// (order, ascending, case).
    pub(super) order: (listing::Sort, bool, bool),
    /// Set when another listing starts, which ends the looks' waits.
    pub(super) stop: Arc<AtomicBool>,
    /// The images that the looks on a share wait for.
    pub(super) awaited: crate::model::listing::ImagesAwaited,
    /// The hashes of the names that the list held when the listing began, for a listing that sends
    /// parts, which hold only the images new to the list. Glimt's own changes to the list's names
    /// start another listing.
    pub(super) listed_before: NameHashes,
    /// The list's names when the listing began, when the list is in another order than the
    /// listing's. The thread sends them in the listing's order with the first part.
    pub(super) to_sort_anew: Vec<ListedName>,
    pub(super) shown: Types,
}

impl PartsFrom {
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
            first_folder: (false, false),
            up_to: 0,
            listed_before: std::mem::take(&mut self.listed_before).sorted(),
            read_whole: ReadWhole::default(),
            order: (self.dir.clone(), by, ascending, case),
            keys: Vec::new(),
            to_sort_anew: std::mem::take(&mut self.to_sort_anew),
            list_sorted_anew: None,
            keys_sorted_anew: Vec::new(),
            shown: self.shown,
        }
    }
}

/// The images that the trees of several folders have given, by their paths in the one list.
struct FoldersFound {
    /// A folder given lies inside another one given, and is read twice.
    nested: bool,
    images: Vec<ListedName>,
    /// The second read of a folder is no part.
    read: HashSet<PathBuf>,
}

impl FoldersFound {
    /// Adds what `tree`, at `at` in the list, has given since it was added last, and has all of it
    /// sent. With a folder read twice, its images come only once it is read whole.
    fn add(&mut self, at: &Path, tree: &TreeSoFar, send: impl FnOnce(&TreeSoFar)) {
        let in_list = |images: &[ListedName]| -> Vec<ListedName> {
            (images
                .iter()
                .map(|(n, id)| (at.join(n).into_os_string(), *id)))
            .collect()
        };
        let first = self.images.len();
        let whole = tree
            .folder
            .as_ref()
            .map(|read| (at.join(read.folder), read));
        let is_told = match &whole {
            Some((folder, _)) => !self.read.insert(folder.clone()),
            None => self.nested,
        };
        if is_told {
            return;
        }
        let own = whole
            .as_ref()
            .map_or(Vec::new(), |(_, read)| in_list(read.images));
        self.images.extend(match self.nested {
            true => own.clone(),
            false => in_list(&tree.images[tree.first..]),
        });
        let folder = whole.as_ref().map(|(folder, read)| FolderReadWhole {
            images: &own,
            folder,
            dirs: read.dirs,
            unseen: read.unseen,
            types: read.types,
        });
        send(&TreeSoFar {
            images: &self.images,
            first,
            folder,
        });
    }
}

/// What a listing thread reads with, and where it sends the list and then the sizes.
pub(super) struct Listing {
    /// The folder listed, or the one the paths of a collection or of several folders are relative
    /// to.
    pub(super) dir: PathBuf,
    /// Every type in a folder, whichever are shown, so that one ticked later needs no new read. A
    /// collection is read for those shown.
    pub(super) types: Types,
    /// The others go beside the rows (`listing::NotShown`), and none of them is looked at.
    pub(super) shown: Types,
    pub(super) by: listing::Sort,
    pub(super) ascending: bool,
    pub(super) case: bool,
    pub(super) recursive: bool,
    pub(super) reads: ListingReads,
    /// Each folder, also one that is still what was saved of it (`SavedFolders`).
    pub(super) reads_anew: bool,
    /// For when only some of the tree's folders are read again.
    pub(super) known: TreeKnown,
    /// Set when another listing starts.
    pub(super) stop: Arc<AtomicBool>,
    /// The images that the walk of a tree on a share waits for.
    pub(super) awaited: crate::model::listing::ImagesAwaited,
    pub(super) parts: PartsFrom,
    /// As `Folder::listing_sends_parts`.
    pub(super) sends_parts: bool,
    pub(super) counted: ListingCounter,
    /// In microseconds.
    pub(super) part_taken_in: Arc<AtomicU64>,
    pub(super) tx: mpsc::Sender<Listed>,
    pub(super) size_tx: mpsc::Sender<u64>,
    pub(super) saved: SavedListUse,
    /// Where it sends the saved list it read, which the window shows until the listing's own list
    /// comes.
    pub(super) saved_tx: mpsc::Sender<Rows>,
    /// Measured in the thread, because a window that is not drawn takes the list late, and that
    /// wait is no listing.
    pub(super) started: Instant,
    pub(super) ctx: egui::Context,
}

impl Listing {
    /// Lists several folders as one list in the sort order, by the folder's path without its
    /// leading "/" and the name below it. A folder that cannot be read is left out, and sent with
    /// the list. With their subfolders, their images come in parts as a tree's do.
    pub(super) fn folders(mut self, folders: &[PathBuf], part_tx: mpsc::SyncSender<TreePart>) {
        let (mut read, mut left_out) = (Vec::new(), Vec::new());
        let mut files: Vec<ListedName> = Vec::new();
        let nested = (folders.iter()).any(|d| folders.iter().any(|o| o != d && d.starts_with(o)));
        let mut sent = self.parts.parts_sent();
        let mut found = FoldersFound {
            nested,
            images: Vec::new(),
            read: HashSet::new(),
        };
        for d in folders {
            let at = d.strip_prefix("/").unwrap_or(d).to_path_buf();
            let mut part = |tree: &TreeSoFar| {
                found.add(&at, tree, |all| self.send_part(all, &mut sent, &part_tx));
            };
            // In the order they were found, as what the parts looked at is kept by that order.
            let listed = match self.recursive {
                true => {
                    walk_tree(
                        (d, None, None),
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
                    let mut unseen = Vec::new();
                    (list_folder_counted(d, self.types, (&self.counted, &self.stop), &mut unseen))
                        .map(|(_, files)| (files, tree, unseen))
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
            files = found.images;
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
        // The whole list is in the order its parts go in by (`listing::in_order`), so the rows
        // never move when it comes after them.
        let (files, known, not_shown) = self.shown.split(files, known);
        let rows = sent.sorted(files, known).with_not_shown(not_shown.into());
        // The sizes come after, so the list shows first.
        let paths: Vec<PathBuf> = rows.files().iter().map(|f| self.dir.join(f)).collect();
        let listed = self.listed(Ok(WhatWasListed {
            dirs: Vec::new(),
            rows: ListedRows::Rows(rows),
            left_out,
            read,
            tree_names: TreeNames::default(),
        }));
        if self.tx.send(listed).is_ok() {
            self.ctx.request_repaint();
            let sizes = (paths.into_iter()).filter_map(|p| file_size(&p));
            send_sizes_unless_on_a_share(folders, self.recursive, sizes, self.size_tx, &self.ctx);
        }
    }

    /// Sends that the listing failed. The window keeps the list it shows, and watches no folder
    /// until it is listed again (`listing_failed`).
    fn send_unread(self, unread: Unread) {
        self.send_nothing_found(NothingFound::Unread(unread));
    }

    fn send_nothing_found(self, why: NothingFound) {
        if self.tx.send(self.listed(Err(why))).is_ok() {
            self.ctx.request_repaint();
        }
    }

    fn listed(&self, found: Result<WhatWasListed, NothingFound>) -> Listed {
        Listed {
            found,
            read_in: threads::now().saturating_duration_since(self.started),
        }
    }

    /// The key holds the folder's real path. `None` when the listing neither shows nor saves a
    /// list.
    fn saved_list_key(&self) -> Option<ListKey> {
        if matches!(self.saved, SavedListUse::Off) {
            return None;
        }
        let order = (self.by, self.ascending, self.case);
        let dir = crate::files::base::paths::real_dir(&self.dir);
        Some(ListKey::of(&dir, self.recursive, self.types.hidden, order))
    }

    /// `None` when the listing saves no list, and for a place not on a share, whose folders are
    /// read as fast as their times are asked for.
    fn saved_folders(&self) -> Option<SavedFolders> {
        let ticket = self.saved.ticket()?;
        listing::is_on_a_share(&self.dir, self.recursive)
            .then(|| SavedFolders::for_listing(&self.dir, self.types, ticket, self.reads_anew))
    }

    /// Sends the window the saved list of `key`, when there is one. The parts of a tree then bring
    /// only the images it lacks, and take out those that are gone.
    fn send_saved_list(&mut self, key: &ListKey) {
        let Some(mut rows) = saved_list::read(key) else {
            return;
        };
        rows.leave_out_types_not_in(self.shown);
        if self.sends_parts {
            self.parts.listed_before = NameHashes::of(rows.names_of_every_type());
        }
        if self.saved_tx.send(rows).is_ok() {
            self.ctx.request_repaint();
        }
    }

    /// A collection's files that still exist, from its file when it has one (`saved`), in its own
    /// order unless `sort`.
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
        // By its real path, an entry named through a link has its marks and stars and is found by
        // `--remote select`.
        let mut files: Vec<ListedName> = (collections::by_real_path(&paths).into_iter())
            .filter_map(|(p, _)| Some(p.strip_prefix(&self.dir).ok()?.as_os_str().to_owned()))
            .map(|f| (f, None))
            .collect();
        // A list keeps only files: a folder or `/` named in a downloaded list would go to the trash
        // whole at Delete. Until this listing has come, `are_free_to_change` holds every file
        // operation back. An identity is that of the name, a link's and not its target's. An entry
        // that is gone is left out. One that could not be looked at is left out and told.
        let mut left_out: Vec<Unread> = Vec::new();
        // On a share each look waits for the image that the window waits for, as a folder's looks
        // do.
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
            // The file types and hidden names shown in a folder are those shown in a list too, as a
            // `.m3u` can name music, documents and dot files.
            (meta.is_file() && is_listed(&path, self.types)).then_some(meta.len())
        });
        forget_passing_identities(&self.dir, &mut files);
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
        let listed = self.listed(Ok(WhatWasListed {
            dirs: Vec::new(),
            rows: ListedRows::Rows(rows),
            left_out,
            read: Vec::new(),
            tree_names: TreeNames::default(),
        }));
        if self.tx.send(listed).is_ok() {
            self.ctx.request_repaint();
            send_sizes(sizes.into_iter(), self.size_tx, &self.ctx);
        }
    }

    /// Sends the window a part of the tree read so far, unless the part before was sent too short a
    /// time ago.
    fn send_part(
        &self,
        found: &TreeSoFar,
        sent: &mut PartsSent,
        part_tx: &mpsc::SyncSender<TreePart>,
    ) {
        if let Some(folder) = &found.folder {
            (sent.listed_before).note_folder(folder, &mut sent.read_whole);
            sent.note_folder_read(folder.images.len());
        }
        if sent.last.is_some_and(|(t, wait)| t.elapsed() < wait) {
            return;
        }
        let began = Instant::now();
        let Some(part) = sent.next_part(found.images) else {
            return;
        };
        // When the channel is full, this part is left out, and its new images and folders go with
        // the next one. What was looked at of its images stays.
        match part_tx.try_send(part) {
            Ok(()) => {
                sent.part_sent(found.images.len());
                self.ctx.request_repaint();
            }
            Err(mpsc::TrySendError::Full(part) | mpsc::TrySendError::Disconnected(part)) => {
                sent.read_whole = part.read;
                sent.first_folder.1 = part.has_first_folder;
                sent.list_sorted_anew = part.list_sorted_anew;
            }
        }
        let in_window = self.part_taken_in.load(Ordering::Relaxed);
        let wait = next_part_after(began.elapsed(), Duration::from_micros(in_window));
        sent.last = Some((Instant::now(), wait));
    }

    /// Returns what was left out before and still gives an error, with the error, but for what has
    /// `changed`. Reading its folder again would leave it out again, and for a link the whole tree
    /// is read with the open folder, so a link that leads to a dead mount would cost that at each
    /// change.
    fn still_left_out(&self, changed: &BTreeSet<PathBuf>) -> Vec<Unread> {
        let mut gate = listing::ReadsFirst::for_files_anywhere(&self.awaited);
        (self.known.left_out.iter())
            .filter(|path| !changed.contains(*path))
            .filter_map(|path| {
                gate.before_a_look(path);
                match look_through(path) {
                    // One that the user may not look at is asked for again, and the listing leaves
                    // such an entry out untold.
                    Look::CannotTell(e, _) if e.kind() != std::io::ErrorKind::PermissionDenied => {
                        Some((path.clone(), e))
                    }
                    Look::There(..) | Look::Gone(_) | Look::CannotTell(..) => None,
                }
            })
            .collect()
    }

    /// Returns the folders to read of `changed` and of those left out before, but for the ones
    /// `still_left_out`, each above those below it. For one that is gone, or whose name something
    /// else has taken, it is the nearest folder above it that is still there. So it is for one that
    /// is not in the tree any more, as a hidden folder that no link leads to would come back into
    /// the list. `None` when the whole tree has to be read: the open folder is gone, there is a new
    /// mount below it, or the names need it (`TreeNames::need_the_whole_tree`).
    fn folders_to_walk(
        &self,
        changed: &BTreeSet<PathBuf>,
        still_left_out: &[Unread],
    ) -> Option<Vec<PathBuf>> {
        let mounts = crate::files::base::mounts::mounts_below_or_test(&self.dir);
        if !mounts.is_subset(&self.known.names.mounts) {
            return None;
        }
        let mut gate = listing::ReadsFirst::for_files_anywhere(&self.awaited);
        let mut there: BTreeSet<PathBuf> = BTreeSet::new();
        let watched = self.known.watched.iter().map(|w| &w.0);
        let in_the_tree: HashSet<&Path> =
            (watched.chain(&self.known.left_out).map(PathBuf::as_path)).collect();
        let still: HashSet<&PathBuf> = still_left_out.iter().map(|(path, _)| path).collect();
        let answers = (self.known.left_out.iter()).filter(|path| !still.contains(path));
        let asked: BTreeSet<&PathBuf> = changed.iter().chain(answers).collect();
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

    /// Sends what the walk of some folders found as the last part, and then the listing as done,
    /// with every name of the folders. The list replaces the folders' names with what they hold
    /// now. The folders watched are those still in the tree, with the ones read again as they were
    /// read. The folder's size is summed later. `before` is the list in an order that looks at the
    /// files.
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
        // A folder read with many entries not looked at (`listing::keep_unseen`) is among them, and
        // what is below it was read.
        let was_read: HashSet<&Path> = read.iter().map(|(path, _)| path.as_path()).collect();
        let unread: HashSet<&Path> = (left_out.iter().map(|(path, _)| path.as_path()))
            .filter(|path| !was_read.contains(path))
            .collect();
        // What was known below a folder that cannot be read now is known no more.
        watched.retain(|(path, _)| {
            !folders.replaces(&in_tree(path)) && !path.ancestors().any(|at| unread.contains(at))
        });
        watched.extend(read);
        // A link to a folder that the tree does not hold otherwise, or a folder found under two
        // names, takes a walk of the whole tree. A folder that cannot be read counts as held, as
        // the walk could not read it either.
        let whole_needed = second_name || {
            let in_the_tree: HashSet<&Path> = watched.iter().map(|w| w.0.as_path()).collect();
            (led_to.iter().map(PathBuf::as_path))
                .any(|to| !in_the_tree.contains(to) && !unread.contains(to))
        };
        if whole_needed {
            return self.send_nothing_found(NothingFound::WholeNeeded);
        }
        // Sent whatever the time since the part before, and the listing waits until the window has
        // room, so that the list takes it before the listing ends.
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
        let listed = self.listed(Ok(WhatWasListed {
            dirs,
            rows: ListedRows::InParts(FoldersReadAgain {
                folders,
                names: files,
                keys,
                saved_as,
            }),
            left_out,
            read: watched,
            tree_names,
        }));
        if self.tx.send(listed).is_ok() {
            self.ctx.request_repaint();
        }
    }

    /// Lists the open folder without those below it, as `walk_tree` answers. `part` is told what is
    /// found so far on a share.
    fn list_alone(
        &self,
        part: impl FnMut(&TreeSoFar),
    ) -> Result<(ListedTree, Vec<PassedOver>), Unread> {
        // The time is taken first, so a change made while the folder is read is seen too.
        let read = vec![(self.dir.clone(), only_time(&self.dir))];
        let mut left_out = Vec::new();
        let counted = (&self.counted, &self.stop);
        let listed = match listing::is_on_a_share(&self.dir, false) {
            true => listing::list_share_folder(
                (&self.dir, self.saved_folders().as_ref()),
                self.types,
                counted,
                &self.awaited,
                &mut left_out,
                part,
            ),
            false => {
                let counted = (counted.0, &**counted.1);
                list_folder_counted(&self.dir, self.types, counted, &mut left_out)
            }
        };
        listed
            .map(|(dirs, files)| ((dirs, files, read, left_out), Vec::new()))
            .map_err(|e| (self.dir.clone(), e))
    }

    /// Lists a folder, or its tree, whose images it sends as they are read. `before` is the list in
    /// EXIF date order, which is kept if no name is new.
    pub(super) fn folder(
        mut self,
        before: Option<Vec<ListedName>>,
        part_tx: mpsc::SyncSender<TreePart>,
        subdirs_tx: mpsc::Sender<Vec<PathBuf>>,
    ) {
        // Its own subfolders and the first images show at once, because a large tree takes long to
        // read whole. After them the parts come at most four times a second, because the window
        // merges each into the whole list. The saved list goes first.
        let key = self.saved_list_key();
        if let (SavedListUse::ShowThenSave(_), Some(key)) = (&self.saved, &key) {
            self.send_saved_list(key);
        }
        let (starts, mut still_left_out) = match &self.reads {
            ListingReads::Whole => (None, Vec::new()),
            ListingReads::Folders(changed) => {
                let still = self.still_left_out(changed);
                match self.folders_to_walk(changed, &still) {
                    None => return self.send_nothing_found(NothingFound::WholeNeeded),
                    starts => (starts, still),
                }
            }
        };
        // Before the walk, so that a mount made during it is seen later.
        let mounts = match self.recursive {
            true => crate::files::base::mounts::mounts_below_or_test(&self.dir),
            false => HashSet::new(),
        };
        let mut sent = self.parts.parts_sent();
        let some = (starts.as_deref()).map(|starts| (starts, self.known.to_go_by()));
        // In the order the walk found them, which is the order that what the parts looked at is
        // kept by.
        let listed = match self.recursive {
            true => walk_tree(
                (&self.dir, some, self.saved_folders().as_ref()),
                self.types,
                &self.stop,
                &self.awaited,
                &self.counted,
                |dirs| {
                    if subdirs_tx.send(dirs.to_vec()).is_ok() {
                        self.ctx.request_repaint();
                    }
                },
                |found| self.send_part(found, &mut sent, &part_tx),
            ),
            false => self.list_alone(|found| {
                if self.sends_parts {
                    self.send_part(found, &mut sent, &part_tx);
                }
            }),
        };
        if self.stop.load(Ordering::Relaxed) {
            return;
        }
        let ((dirs, files, read, mut left_out), passed_over) = match listed {
            Ok(listed) => listed,
            Err(unread) => return self.send_unread(unread),
        };
        if starts.is_some() {
            // The walk tells itself of what is in a folder it read.
            let was_read: HashSet<&Path> = read.iter().map(|(path, _)| path.as_path()).collect();
            still_left_out.retain(|(path, _)| {
                !was_read.contains(path.as_path())
                    && !path.parent().is_some_and(|at| was_read.contains(at))
            });
            left_out.append(&mut still_left_out);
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
        let before = before.map(|names| names.into_iter().map(|(name, _)| name).collect());
        let mut files = files;
        forget_passing_identities(&self.dir, &mut files);
        let (files, known, not_shown) = self.shown.split(files, sent.take_keys());
        let rows = match before.and_then(|before| listing::kept_order(before, &files)) {
            Some(kept) => ListedRows::InListOrder(kept, not_shown),
            None => ListedRows::Rows(sent.sorted(files, known).with_not_shown(not_shown.into())),
        };
        // Saved only when every folder that the user may read was read. Its bytes are made before
        // the list is sent, and packed after.
        let to_save = match (&rows, &key) {
            (ListedRows::Rows(rows), Some(key)) if saved_list::is_saved_without(&left_out) => {
                saved_list::unpacked(key, rows)
            }
            _ => None,
        };
        // The receiver is gone if another folder was opened meanwhile.
        let listed = self.listed(Ok(WhatWasListed {
            dirs,
            rows,
            left_out,
            read,
            tree_names,
        }));
        if self.tx.send(listed).is_err() {
            return;
        }
        self.ctx.request_repaint();
        if let (Some(plain), Some(key), Some(ticket)) = (to_save, &key, self.saved.ticket()) {
            saved_list::save(key, &plain, ticket);
        }
        send_folder_sizes(
            (&self.dir, self.recursive),
            self.shown,
            self.size_tx,
            &self.ctx,
        );
    }
}

pub(super) struct PartsSent {
    shown: Types,
    /// Whether each look at a file may be a round trip over the network.
    pub(super) on_a_share: bool,
    /// When it sent the last part, and how long it waits before the next.
    last: Option<(Instant, Duration)>,
    /// Whether a folder with images was read whole, and whether the window is still to be told so
    /// (`TreePart::has_first_folder`).
    first_folder: (bool, bool),
    /// How many of the images found so far the parts sent have held.
    pub(super) up_to: usize,
    /// As in `PartsFrom`, sorted.
    pub(super) listed_before: NameHashes,
    /// The folders read whole since the last part where the list may hold a name that is gone.
    pub(super) read_whole: ReadWhole,
    /// The folder listed, and the listing's order: (order, ascending, case).
    order: (PathBuf, listing::Sort, bool, bool),
    /// In an order that looks at the files, what each image found so far is sorted by, once a part
    /// has looked at it, so that each is looked at once in the walk. The thread keeps no names of
    /// the list beside it: a copy of them with their keys held 56 to 64 MB at 500,000 names.
    keys: Vec<Option<SortKey>>,
    /// As in `PartsFrom`, until the first part puts them in order.
    pub(super) to_sort_anew: Vec<ListedName>,
    /// Until a part that holds them is sent.
    list_sorted_anew: Option<Rows>,
    /// What the list's names put in the listing's order are sorted by, by the hashes of the names,
    /// sorted, so that each is looked at once in the walk. A hash that two names share is left out,
    /// and both are looked at again.
    keys_sorted_anew: Vec<(u64, SortKey)>,
    /// The reads on a share that each look at a file waits for, whichever sort it is for. One wait
    /// before a folder is not enough, as a part can read the EXIF of 600 to 900 images in a row
    /// (#256).
    reads_first: listing::ReadsFirst,
}

impl PartsSent {
    /// Returns the next part of the tree read so far, or `None` when it would hold nothing. The
    /// first also brings the list's rows put in the listing's order, when the list was in another.
    /// Each image is looked at once, also when a part that held it could not be sent.
    pub(super) fn next_part(&mut self, so_far: &[ListedName]) -> Option<TreePart> {
        // Only the images found since the part before. A look at every name for each part cost the
        // window about half a second at 500,000 names.
        let before = &self.listed_before;
        let new: Vec<usize> = (self.up_to..so_far.len())
            .filter(|&i| before.is_empty() || !before.holds(&so_far[i].0))
            .collect();
        let nothing_anew = self.to_sort_anew.is_empty() && self.list_sorted_anew.is_none();
        if new.is_empty() && self.read_whole.is_empty() && nothing_anew && !self.first_folder.1 {
            self.up_to = so_far.len();
            return None;
        }
        let (dir, by, ascending, case) = self.order.clone();
        let order = (by, ascending, case);
        if by.looks_at_files() {
            self.keys.resize(so_far.len(), None);
        }
        let reads_first = &mut self.reads_first;
        let mut look = |name: &OsString| reads_first.sort_key(&dir.join(name), by);
        // Once, before the walk's parts go into them.
        if !self.to_sort_anew.is_empty() {
            let names = std::mem::take(&mut self.to_sort_anew);
            let rows = Rows::sorted(names, order, |_, name| look(name));
            self.keys_sorted_anew = keys_by_name_hash(&rows);
            self.list_sorted_anew = Some(rows);
        }
        let keys = &mut self.keys;
        let mut part: Vec<ListedName> = new.iter().map(|&i| so_far[i].clone()).collect();
        forget_passing_identities(&dir, &mut part);
        let is_shown = |name: &OsString| self.shown.hold_name(Path::new(name));
        let (shown, others): (Vec<_>, Vec<_>) =
            (part.into_iter().zip(new)).partition(|((name, _), _)| is_shown(name));
        let (part, places): (Vec<_>, Vec<_>) = shown.into_iter().unzip();
        let others = others.into_iter().map(|(file, _)| file).collect();
        let rows = Rows::sorted(part, order, |j, name| {
            (keys[places[j]].get_or_insert_with(|| look(name))).clone()
        });
        let rows = rows.with_not_shown(listing::NotShown::of(others).into());
        Some(TreePart {
            has_first_folder: std::mem::take(&mut self.first_folder.1),
            rows,
            read: std::mem::take(&mut self.read_whole),
            list_sorted_anew: self.list_sorted_anew.take(),
        })
    }

    pub(super) fn note_folder_read(&mut self, images: usize) {
        if images > 0 && !self.first_folder.0 {
            self.first_folder = (true, self.up_to > 0);
        }
    }

    /// Notes that the part made of the first `so_far` images found was sent.
    pub(super) fn part_sent(&mut self, so_far: usize) {
        self.up_to = so_far;
    }

    /// Takes what the parts looked at of each image found so far, by its place among them.
    pub(super) fn take_keys(&mut self) -> Vec<Option<SortKey>> {
        std::mem::take(&mut self.keys)
    }

    /// Returns the images of the whole list in the listing's order. Each is sorted by what `known`
    /// holds at its place (what a part looked at), or by what it was sorted by when the list's
    /// names were put in order, and only the others are looked at now.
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

    /// What the image `name` is sorted by, looked at now unless it was already.
    fn key_now(&mut self, name: &OsString) -> SortKey {
        let hash = listing::name_hash(name.as_encoded_bytes());
        match (self.keys_sorted_anew).binary_search_by_key(&hash, |k| k.0) {
            Ok(at) => self.keys_sorted_anew[at].1.clone(),
            Err(_) => (self.reads_first).sort_key(&self.order.0.join(name), self.order.1),
        }
    }

    /// Returns what each image of the folders read again is sorted by now, or `None` for one that
    /// keeps what it was sorted by. An image that is new, or whose name another file has taken
    /// since `before`, is looked at.
    ///
    /// By time or size on a local disk the others are looked at too, because a file written in
    /// place kept its identity, and a look costs little there. On a share only those without an
    /// identity to compare are, as on cifs. By EXIF date, where a look reads a part of the file,
    /// none is.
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
            if key.is_none() && !keeps_its_key && self.shown.hold_name(Path::new(name)) {
                *key = Some(self.key_now(name));
            }
        }
        keys
    }
}

/// Returns what each of `rows` is sorted by, by the hash of its name, sorted by the hashes. A hash
/// that two names share is left out, so that neither takes the other's.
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

/// How long a listing thread waits after a part before it sends the next one: four times as long as
/// the part took `in_thread` or `in_window`, whichever is longer, and at least a quarter second. So
/// the window spends at most a fifth of its time on the parts, and copying a long list does not
/// slow the reading down. The window's merge can take four times as long as the thread's copy (0.4
/// s for 500,000 names).
pub(super) fn next_part_after(in_thread: Duration, in_window: Duration) -> Duration {
    (in_thread.max(in_window) * 4).max(Duration::from_millis(250))
}

/// Keeps the `files` that `size` finds, with their sizes. `size` is called once for each, because a
/// collection of 500,000 entries on a share would otherwise take a second system call for each. No
/// more are looked at once `stop` is set (#405).
fn keep_files_with_size(
    files: &mut Vec<ListedName>,
    stop: &AtomicBool,
    mut size: impl FnMut(&mut ListedName) -> Option<u64>,
) -> Vec<u64> {
    let mut sizes = Vec::new();
    files.retain_mut(|f| !stop.load(Ordering::Relaxed) && size(f).map(|n| sizes.push(n)).is_some());
    sizes
}

/// Returns the metadata that a look at `path` gave, or `None` when it failed. A failure other than
/// a file that cannot be reached (`file_io::names_no_file`) is kept in `left_out`, to be told.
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

fn only_time(folder: &Path) -> FolderState {
    FolderState::of_time(modified(folder))
}

/// Whether the tree at `dir` holds a folder that the walk reached only through a link: a hidden one
/// that `types` leave out, or one in a folder that was not read.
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
    use crate::support::test_support::temp_dir;
    use std::fs;

    /// An entry under a folder replaced by a file (ENOTDIR), or in a loop of links (ELOOP), is
    /// gone, not told.
    #[test]
    fn an_entry_that_names_no_file_is_gone() {
        let dir = temp_dir();
        fs::write(dir.join("f"), "").unwrap();
        std::os::unix::fs::symlink(dir.join("loop"), dir.join("loop")).unwrap();
        let mut left_out = Vec::new();
        let under_a_file = dir.join("f").join("a.png");
        let look = fs::symlink_metadata(&under_a_file);
        assert!(super::looked_at(look, &under_a_file, &mut left_out).is_none());
        let link = dir.join("loop");
        assert!(super::looked_at(link.metadata(), &link, &mut left_out).is_none());
        assert!(left_out.is_empty(), "{left_out:?}");
    }

    /// One look at each entry, and none after a stop.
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
