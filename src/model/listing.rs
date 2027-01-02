//! The file list: which files are listed, reading a folder or a tree of them, and sorting them.

use crate::files::base::identity::DiskIdentity;
use crate::files::base::paths::real_dir;
use crate::files::file_io::Identity;
use crate::metadata::exif;
use crate::model::read_ahead;
use crate::model::saved_folders::SavedFolders;
use crate::support::file_kinds::{
    AVIF_EXTS, EXTS, HEIC_EXTS, JXL_EXTS, RAW_EXTS, SVG_EXTS, VIDEO_EXTS, has_ext, is_hidden,
    is_video,
};
use crate::support::notice::Failure;
use crate::support::threads::lock_even_if_poisoned;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Each order with its config value and menu label. "modified" is what the menu calls "date", the
/// name it had before the other dates came. Glimt 0.106 and older wrote it "date", which the
/// settings read once (`old_names_mapped`).
pub const SORTS: [(Sort, &str, &str); 8] = [
    (Sort::Name, "name", "Sort by name"),
    (Sort::Number, "number", "Sort by number"),
    (Sort::Modified, "modified", "Sort by date"),
    (Sort::Created, "created", "Sort by file creation date"),
    (
        Sort::ExifOriginal,
        "exif_original",
        "Sort by EXIF date original",
    ),
    (
        Sort::ExifDigitized,
        "exif_digitized",
        "Sort by EXIF date digitized",
    ),
    (Sort::Size, "size", "Sort by size"),
    (Sort::Extension, "extension", "Sort by extension"),
];

/// How long Glimt's own reading of a share waits after a program was started on a file. A video
/// player reads the start of its file then, and the share would serve Glimt's looks between the
/// player's reads.
const PROGRAM_STARTS_FOR: std::time::Duration = std::time::Duration::from_secs(3);
/// Of the entries of a folder that could not be looked at.
const MOST_UNSEEN_KEPT: usize = 50;

/// How long the walk of a tree on a share waits for an image that the window waits for. An image
/// whose decode takes longer, on a share that stopped answering, no longer holds the walk. The
/// readers of a walk wait longer on a slow share (`waits_for_an_image`).
const IMAGE_AWAITED_FOR: std::time::Duration = std::time::Duration::from_secs(5);

/// How long the walk of a tree on a share waits at most, between two folders, for the images that
/// the window waits for. A slideshow of four panes or a held arrow key awaits one decode after the
/// other, and would hold the walk for as long as they go on. An image awaited still has a second of
/// the share to itself before each folder.
const WALK_WAITS_FOR_IMAGES_AT_MOST: std::time::Duration = std::time::Duration::from_secs(1);

/// How often the images of a folder on a share that is still being read go to the list.
const EARLY_NAMES_EVERY: std::time::Duration = std::time::Duration::from_millis(250);

/// How many looks at files share one budget of `WALK_WAITS_FOR_IMAGES_AT_MOST`. On a share, where a
/// look at a file's EXIF date takes about 5 ms, that is a pause of at most a second after about
/// half a second of looks.
const LOOKS_PER_PAUSE: u64 = 100;

/// The shortest time that an answer of a share takes when it says something of how busy the share
/// is. Names that came with an answer before take less.
const ANSWER_TAKES: std::time::Duration = std::time::Duration::from_millis(5);

/// The most that the readers of a walk wait for one image, on a share that answers slowly. An
/// answer older than this says nothing of the share any more (`took_at`).
const READERS_WAIT_FOR_AN_IMAGE_AT_MOST: std::time::Duration = std::time::Duration::from_secs(30);

/// How long after the last image was decoded the user may still go on to the next one.
const USER_BROWSES_FOR: std::time::Duration = std::time::Duration::from_secs(10);

/// An answer that takes this long is one the user sees an image wait for.
const SLOW_ANSWER: std::time::Duration = std::time::Duration::from_millis(250);

/// The folders where a listing found a link to a file (`holds_links`).
/// shortcut: it only grows, by one path for each such folder listed; forget a folder at its next
/// listing when a session lists very many of them.
static FOLDERS_WITH_LINKS: std::sync::Mutex<std::collections::BTreeSet<PathBuf>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

/// The turns for a look or read on a share that nobody waits for, one for each share. Such work
/// goes one at a time, so that a share that serves its calls one at a time always has the image the
/// window waits for next in its queue. A share that stopped answering does not hold the work on the
/// others.
static BACKGROUND_TURN: TurnHolder = TurnHolder::new();

/// When Play Video, Open With or a tool was last started.
static PROGRAM_STARTED_AT: std::sync::Mutex<Option<std::time::Instant>> =
    std::sync::Mutex::new(None);

/// How long a thread keeps what it found of the folders that it asked whether they are on a share.
/// A share mounted or unmounted since is mistaken for at most this long, which only lets a look go
/// without the wait at the gate, or wait there.
const SHARES_ASKED_FOR: std::time::Duration = std::time::Duration::from_secs(1);

/// The images that Glimt reads itself.
const IMAGE_EXTS: [&[&str]; 5] = [EXTS, HEIC_EXTS, AVIF_EXTS, JXL_EXTS, SVG_EXTS];

/// How long a folder must have stayed as it is before what it holds is saved (`SavedFolders`), so
/// that no change since its read can have the times it had then. sshfs tells whole seconds, FAT
/// every other one, and a server's clock may be off by some seconds.
const SETTLED_AFTER: std::time::Duration = std::time::Duration::from_secs(60);

/// The longest time that a file system gives one and the same change time: some keep whole seconds,
/// as ext3 does. In tests it is nothing, as their folders are made right before they are read.
const LONGEST_TICK: std::time::Duration =
    std::time::Duration::from_secs(if cfg!(test) { 0 } else { 2 });

thread_local! {
    /// The answers of the last `SHARES_ASKED_FOR`, and when the first was asked
    /// (`ReadsFirst::is_on_a_share`).
    static SHARES_ASKED: AskedInThisThread<bool> = std::cell::RefCell::new((None, HashMap::new()));
    /// As `SHARES_ASKED`, for `mount_point`.
    static MOUNTS_ASKED: AskedInThisThread<PathBuf> =
        std::cell::RefCell::new((None, HashMap::new()));
}

#[cfg(test)]
thread_local! {
    // So that a test can see that a way to start a program on the user's files notes it, whatever
    // other tests start.
    pub(crate) static PROGRAMS_STARTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    // By `sort_key`, so that a test can count the looks of a listing that it drives in its own
    // thread.
    pub(crate) static FILES_LOOKED_AT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    // By `in_order`, so that a test can count the comparisons that a rename makes.
    static ROWS_COMPARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What a file is sorted by besides its name. Each row of the list carries it in an order that
/// looks at the files, so that a part of a tree goes into its place by it, and the window looks at
/// no file.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum SortKey {
    #[default]
    Name,
    /// The modification or creation time in nanoseconds since 1970 (0 when unknown, and the largest
    /// number after the year 2554), `None` when the file could not be looked at. Its 8 bytes keep
    /// the key at 32 bytes, where 16 bytes made it 48.
    Time(Option<u64>),
    /// In bytes, `None` when the file could not be looked at.
    Size(Option<u64>),
    /// Whether the file has no EXIF date, so that those come last, and the date.
    Exif(bool, Option<String>),
}

impl SortKey {
    /// The key of a file that could not be looked at, as `sort_key` gives it.
    fn not_looked_at(by: Sort) -> SortKey {
        match by {
            Sort::Name | Sort::Number | Sort::Extension => SortKey::Name,
            Sort::Modified | Sort::Created => SortKey::Time(None),
            Sort::Size => SortKey::Size(None),
            Sort::ExifOriginal | Sort::ExifDigitized => SortKey::Exif(true, None),
        }
    }

    /// Whether the file was written since the list was sorted: this key is of another size or
    /// modification time than the file read as `file` had.
    pub(crate) fn is_older_than(
        &self,
        by: Sort,
        (_, size, (secs, nanos)): crate::files::file_io::FileFingerprint,
    ) -> bool {
        match (by, self) {
            (Sort::Size, SortKey::Size(Some(was))) => *was != size,
            (Sort::Modified, SortKey::Time(Some(was))) => {
                let now = i128::from(secs) * 1_000_000_000 + i128::from(nanos);
                // Times before 1970 and after 2554 are not told apart in a key.
                u64::try_from(now).is_ok_and(|now| now != *was)
            }
            _ => false,
        }
    }
}

/// Where the names of a list went when a part of a tree was merged into it. The window carries what
/// it holds by place through it, with no look at a name.
#[derive(Debug, Default, PartialEq)]
pub struct PlacesMoved {
    /// The places in the list before, in order.
    gone: Vec<usize>,
    /// For each name of the part, the place among the names that stayed before which it went.
    at: Vec<usize>,
}

impl PlacesMoved {
    /// `None` when the part left the name out.
    pub fn new_place(&self, i: usize) -> Option<usize> {
        if self.gone.binary_search(&i).is_ok() {
            return None;
        }
        let stayed = i - self.gone.partition_point(|&g| g < i);
        Some(stayed + self.at.partition_point(|&a| a <= stayed))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
enum RowOrder {
    /// A collection's or a plain list's own order, or names taken as they came, such as the one
    /// image opened.
    #[default]
    Unsorted,
    /// (order, ascending, case).
    ByName((Sort, bool, bool)),
    /// (order, ascending, case), with what each row is sorted by, at the row's place.
    ByKey((Sort, bool, bool), Vec<SortKey>),
}

/// Where a part's rows go among a list's rows (`Rows::places_of_part`).
enum Places {
    /// The part is in another order than the list.
    Refused,
    /// The part brings nothing new and takes nothing out.
    AsTheyAre,
    /// As in `PlacesMoved`: the list's rows that the part takes out, and the place of each of the
    /// part's rows.
    Moved(Vec<usize>, Vec<usize>),
}

/// The rows of the file list, or of a part of a tree's listing: the names with the identities they
/// were listed with, in the order the rows are in, and in an order that looks at the files with a
/// key of that very order for each. Rows are made only in this module, so no list in such an order
/// exists without its keys, and the keys of two orders are never compared: a part goes into a list
/// only in the order the list is in. Beside them are the files that the listing found of the types
/// not shown, so that a type ticked comes back with no read of the folder (`NotShown`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rows {
    files: Vec<OsString>,
    identities: Vec<Identity>,
    order: RowOrder,
    /// Shared with the threads that read a copy of the rows, so a copy costs nothing for these.
    not_shown: Arc<NotShown>,
}

/// The files of a listing whose types are not shown, in no order. They are no rows, so nothing acts
/// on them, and none is looked at until its type is ticked. One whose type was shown before keeps
/// what it was sorted by until a listing starts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NotShown {
    names: Vec<ListedName>,
    /// By name, in the order of `sorted_by`.
    keys: HashMap<OsString, SortKey>,
    sorted_by: Option<Sort>,
}

impl NotShown {
    pub fn of(names: Vec<ListedName>) -> NotShown {
        NotShown {
            names,
            ..NotShown::default()
        }
    }

    pub fn with(mut self, others: NotShown) -> NotShown {
        self.add(others);
        self
    }

    pub fn names(&self) -> impl Iterator<Item = &OsString> {
        self.names.iter().map(|(name, _)| name)
    }

    /// The files of `types` as rows in `order`, where `key` looks at one that has no key of it.
    pub fn sorted(
        &self,
        types: Types,
        order: (Sort, bool, bool),
        mut key: impl FnMut(&OsString) -> SortKey,
    ) -> Rows {
        let names = (self.names.iter()).filter(|(name, _)| types.hold_name(Path::new(name)));
        let has_keys = self.sorted_by == Some(order.0);
        Rows::sorted(names.cloned().collect(), order, |_, name| {
            let known = self.keys.get(name).filter(|_| has_keys);
            known.cloned().unwrap_or_else(|| key(name))
        })
    }

    /// `judge` tells which stay, and gives each the identity it is known by now.
    pub fn retain_mut(&mut self, mut judge: impl FnMut(&OsString, &mut Identity) -> bool) {
        let keys = &mut self.keys;
        self.names.retain_mut(|(name, identity)| {
            let stays = judge(name, identity);
            if !stays && !keys.is_empty() {
                keys.remove(name);
            }
            stays
        });
    }

    /// Of files read again, which may have been written since.
    pub fn forget_keys(&mut self, is_read_again: impl Fn(&OsString) -> bool) {
        self.keys.retain(|name, _| !is_read_again(name));
    }

    fn add(&mut self, other: NotShown) {
        if other.sorted_by.is_some() && other.sorted_by != self.sorted_by {
            (self.keys, self.sorted_by) = (HashMap::new(), other.sorted_by);
        }
        self.keys.extend(other.keys);
        self.names.extend(other.names);
    }
}

impl Rows {
    pub fn unsorted(names: Vec<ListedName>) -> Rows {
        let (files, identities) = names.into_iter().unzip();
        Rows {
            files,
            identities,
            order: RowOrder::Unsorted,
            not_shown: Arc::default(),
        }
    }

    pub fn with_not_shown(mut self, not_shown: Arc<NotShown>) -> Rows {
        self.add_not_shown(not_shown);
        self
    }

    pub fn add_not_shown(&mut self, others: Arc<NotShown>) {
        if self.not_shown.names.is_empty() {
            self.not_shown = others;
        } else if !others.names.is_empty() {
            Arc::make_mut(&mut self.not_shown).add(Arc::unwrap_or_clone(others));
        }
    }

    pub fn not_shown(&self) -> &Arc<NotShown> {
        &self.not_shown
    }

    pub fn retain_not_shown(&mut self, mut keep: impl FnMut(&OsString) -> bool) {
        if !self.not_shown.names.is_empty() {
            Arc::make_mut(&mut self.not_shown).retain_mut(|name, _| keep(name));
        }
    }

    /// As `take_ticked`, for every file of `types`, when the rows ticked were made of these very
    /// files not shown.
    pub fn forget_not_shown_of(&mut self, types: Types) {
        self.retain_not_shown(|name| !types.hold_name(Path::new(name)));
    }

    /// A listing reads them, and what they were sorted by may be old.
    pub fn forget_keys_not_shown(&mut self) {
        if !self.not_shown.keys.is_empty() {
            Arc::make_mut(&mut self.not_shown).keys.clear();
        }
    }

    /// Of every type, the shown ones first.
    pub fn names_of_every_type(&self) -> impl Iterator<Item = &OsString> {
        self.files.iter().chain(self.not_shown.names())
    }

    /// Puts the rows that are not of `types` among the files not shown.
    pub fn leave_out_types_not_in(&mut self, types: Types) {
        let of_types = |name: &OsString| types.hold_name(Path::new(name));
        let places: Vec<usize> = (0..self.len())
            .filter(|&i| !of_types(&self.files[i]))
            .collect();
        self.stop_showing(&places);
    }

    /// Puts the rows at the sorted `places` among the files not shown, each with its key.
    pub fn stop_showing(&mut self, places: &[usize]) {
        let left = self.as_not_shown(places);
        self.remove_places(places);
        self.add_not_shown(left);
    }

    /// The rows at the sorted `places` as files not shown.
    pub fn as_not_shown(&self, places: &[usize]) -> Arc<NotShown> {
        let by = self.order().map(|o| o.0).filter(|by| by.looks_at_files());
        let name = |&i: &usize| (self.files[i].clone(), self.identities[i]);
        let key = |&i: &usize| Some((self.files[i].clone(), self.key(i)?.clone()));
        Arc::new(NotShown {
            names: places.iter().map(name).collect(),
            keys: match by {
                Some(_) => places.iter().filter_map(key).collect(),
                None => HashMap::new(),
            },
            sorted_by: by,
        })
    }

    /// Leaves in `ticked` the rows that are among the files not shown, with the identities they
    /// have there, and takes them out of them, for the caller to merge in.
    pub fn take_ticked(&mut self, ticked: &mut Rows) {
        let wanted: HashSet<&OsString> = ticked.files.iter().collect();
        if wanted.is_empty() {
            return;
        }
        let mut found = HashMap::new();
        Arc::make_mut(&mut self.not_shown).retain_mut(|name, identity| {
            let is_wanted = wanted.contains(name);
            if is_wanted {
                found.insert(name.clone(), *identity);
            }
            !is_wanted
        });
        ticked.retain(|name| found.contains_key(name));
        for (name, identity) in ticked.files.iter().zip(&mut ticked.identities) {
            *identity = found[name];
        }
    }

    /// In an order that looks at the files, `key` is asked once for each name, with its place in
    /// `names`. It is where a file is looked at, so the window passes none that looks.
    pub fn sorted(
        mut names: Vec<ListedName>,
        order: (Sort, bool, bool),
        mut key: impl FnMut(usize, &OsString) -> SortKey,
    ) -> Rows {
        let (by, ascending, case) = order;
        if !by.looks_at_files() {
            // The names come in any order, and `sort_by_names` keeps those that the order holds
            // equal as they came, so they are put in byte order first, which is how `in_order`
            // tells them apart.
            names.sort_unstable();
            sort_by_names(&mut names, by, ascending, case);
            let (files, identities) = names.into_iter().unzip();
            return Rows {
                files,
                identities,
                order: RowOrder::ByName(order),
                not_shown: Arc::default(),
            };
        }
        // The name as the order compares it is made once for each file.
        let name = |f: &OsString| {
            let s = f.to_string_lossy();
            match case {
                true => s.into_owned(),
                false => s.to_lowercase(),
            }
        };
        let mut keyed: Vec<(SortKey, String, ListedName)> = (names.into_iter().enumerate())
            .map(|(i, f)| (key(i, &f.0), name(&f.0), f))
            .collect();
        keyed.sort_unstable_by(|a, b| {
            (a.0.cmp(&b.0))
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.0.as_encoded_bytes().cmp(b.2.0.as_encoded_bytes()))
        });
        if !ascending {
            keyed.reverse();
        }
        let mut rows = Rows::empty_in(&RowOrder::ByKey(order, Vec::new()), keyed.len());
        for (key, _, (file, identity)) in keyed {
            rows.push((file, identity), Some(key));
        }
        rows
    }

    /// Rows read from a saved list, in `order`, with their `keys`. No row has an identity, as no
    /// listing has seen its file yet. `None` unless each key is of that order and every row comes
    /// after the one before it, so that rows read from a file never claim an order they are not in.
    pub fn from_saved(
        names: Vec<OsString>,
        order: (Sort, bool, bool),
        keys: Vec<SortKey>,
    ) -> Option<Rows> {
        let looks = order.0.looks_at_files();
        let kind = std::mem::discriminant(&SortKey::not_looked_at(order.0));
        let keys_fit = match looks {
            true => {
                keys.len() == names.len()
                    && (keys.iter()).all(|k| std::mem::discriminant(k) == kind)
            }
            false => keys.is_empty(),
        };
        let none = SortKey::Name;
        let row = |i: usize| (keys.get(i).unwrap_or(&none), &names[i]);
        let is_in_order = (1..names.len()).all(|i| in_order(row(i - 1), row(i), order).is_lt());
        if !keys_fit || !is_in_order {
            return None;
        }
        let identities = vec![None; names.len()];
        let order = match looks {
            true => RowOrder::ByKey(order, keys),
            false => RowOrder::ByName(order),
        };
        Some(Rows {
            files: names,
            identities,
            order,
            not_shown: Arc::default(),
        })
    }

    /// With room for `n`.
    fn empty_in(like: &RowOrder, n: usize) -> Rows {
        Rows {
            files: Vec::with_capacity(n),
            identities: Vec::with_capacity(n),
            order: match like {
                RowOrder::Unsorted => RowOrder::Unsorted,
                RowOrder::ByName(order) => RowOrder::ByName(*order),
                RowOrder::ByKey(order, _) => RowOrder::ByKey(*order, Vec::with_capacity(n)),
            },
            not_shown: Arc::default(),
        }
    }

    /// A key that is missing in an order that needs one is taken as that of a file that could not
    /// be looked at, so that it costs that row its place and every later row keeps its own key.
    fn push(&mut self, (file, identity): ListedName, key: Option<SortKey>) {
        self.files.push(file);
        self.identities.push(identity);
        if let RowOrder::ByKey((by, ..), keys) = &mut self.order {
            keys.push(key.unwrap_or_else(|| SortKey::not_looked_at(*by)));
        }
    }

    pub fn files(&self) -> &[OsString] {
        &self.files
    }

    /// `None` when it is not known.
    pub fn identity(&self, i: usize) -> Identity {
        self.identities.get(i).copied().flatten()
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// (order, ascending, case), `None` when they are in no sort order.
    pub fn order(&self) -> Option<(Sort, bool, bool)> {
        match &self.order {
            RowOrder::Unsorted => None,
            RowOrder::ByName(order) | RowOrder::ByKey(order, _) => Some(*order),
        }
    }

    /// `None` in an order by the names.
    pub fn key(&self, i: usize) -> Option<&SortKey> {
        match &self.order {
            RowOrder::ByKey(_, keys) => keys.get(i),
            _ => None,
        }
    }

    pub fn listed_names(&self) -> Vec<ListedName> {
        (self.files.iter().cloned())
            .zip(self.identities.iter().copied())
            .collect()
    }

    /// With the identities they have here, and in the same order.
    pub fn holds_the_files_of(&self, other: &Rows) -> bool {
        self.files == other.files && self.identities == other.identities
    }

    /// Of the files not shown too.
    pub fn retain(&mut self, mut keep: impl FnMut(&OsString) -> bool) {
        self.retain_not_shown(&mut keep);
        let kept: Vec<bool> = self.files.iter().map(keep).collect();
        self.keep_places(|i| kept[i]);
    }

    /// Sorted places, in one pass.
    pub fn remove_places(&mut self, removed: &[usize]) {
        self.keep_places(|i| removed.binary_search(&i).is_err());
    }

    fn keep_places(&mut self, keep: impl Fn(usize) -> bool) {
        fn retain<T>(items: &mut Vec<T>, keep: &impl Fn(usize) -> bool) {
            let mut i = 0;
            items.retain(|_| {
                i += 1;
                keep(i - 1)
            });
        }
        retain(&mut self.files, &keep);
        retain(&mut self.identities, &keep);
        if let RowOrder::ByKey(_, keys) = &mut self.order {
            retain(keys, &keep);
        }
    }

    /// Gives the rows at the places of `renames` their new names. Each keeps its identity and its
    /// key, as a rename keeps the file's inode, times and size. Returns `None` when every row is
    /// still in its order. Otherwise it returns the rows put in their order, for the caller to
    /// replace these with, and leaves these in no order, so that they never claim one they are not
    /// in. Only the renamed rows are put back, by a binary search, as a sort of 500,000 names takes
    /// 40 ms on the window thread.
    pub fn rename(&mut self, renames: &[(usize, OsString)]) -> Option<Rows> {
        for (i, name) in renames {
            if let Some(file) = self.files.get_mut(*i) {
                *file = name.clone();
            }
        }
        let order = self.order()?;
        let none = SortKey::Name;
        let row = |i: usize| (self.key(i).unwrap_or(&none), &self.files[i]);
        let in_place = |i: usize| {
            let after =
                |a: usize| a + 1 >= self.len() || in_order(row(a), row(a + 1), order).is_le();
            (i == 0 || after(i - 1)) && after(i)
        };
        if (renames.iter()).all(|(i, _)| *i >= self.len() || in_place(*i)) {
            return None;
        }
        let mut gone: Vec<usize> = (renames.iter().map(|(i, _)| *i))
            .filter(|&i| i < self.len())
            .collect();
        gone.sort_unstable();
        gone.dedup();
        let sorted = self.with_rows_put_in_place(&gone, order);
        self.order = RowOrder::Unsorted;
        Some(sorted)
    }

    /// Gives the rows at the places of `keys`, which are sorted, what a listing in `order` found
    /// their files sorted by now, and puts those whose key changed in their places. Rows in another
    /// order stay as they are.
    pub fn with_new_keys(mut self, keys: Vec<(usize, SortKey)>, order: (Sort, bool, bool)) -> Rows {
        let own = match &mut self.order {
            RowOrder::ByKey(own_order, own) if *own_order == order => own,
            _ => return self,
        };
        let mut changed = Vec::new();
        for (i, key) in keys {
            if let Some(own) = own.get_mut(i).filter(|own| **own != key) {
                *own = key;
                changed.push(i);
            }
        }
        match changed.is_empty() {
            true => self,
            false => self.with_rows_put_in_place(&changed, order),
        }
    }

    /// Puts the rows at the sorted places `gone`, whose names or keys changed, back in their order
    /// by a binary search among the others.
    fn with_rows_put_in_place(&self, gone: &[usize], order: (Sort, bool, bool)) -> Rows {
        let none = SortKey::Name;
        let row = |i: usize| (self.key(i).unwrap_or(&none), &self.files[i]);
        let mut moved = gone.to_vec();
        moved.sort_by(|&a, &b| in_order(row(a), row(b), order));
        let mut new = Rows::empty_in(&self.order, moved.len());
        for i in moved {
            new.push(
                (self.files[i].clone(), self.identities[i]),
                self.key(i).cloned(),
            );
        }
        let at = self.places_among_staying(gone, &new, order);
        let old = (0..self.len()).map(|i| {
            let row = (self.files[i].clone(), self.identities[i]);
            (row, self.key(i).cloned())
        });
        Rows::interleaved(&self.order, (old, self.len()), gone, new, &at)
            .with_not_shown(self.not_shown.clone())
    }

    /// Returns the names of those that had one.
    pub fn forget_identities(&mut self, names: &HashSet<&OsStr>) -> Vec<OsString> {
        let mut forgotten = Vec::new();
        for (name, identity) in self.files.iter().zip(&mut self.identities) {
            if names.contains(name.as_os_str()) && identity.take().is_some() {
                forgotten.push(name.clone());
            }
        }
        // Glimt writes no file that is not shown, but a type may have been unticked meanwhile.
        if (self.not_shown.names()).any(|name| names.contains(name.as_os_str())) {
            for (name, identity) in &mut Arc::make_mut(&mut self.not_shown).names {
                if names.contains(name.as_os_str()) && identity.take().is_some() {
                    forgotten.push(name.clone());
                }
            }
        }
        forgotten
    }

    /// Of every type.
    pub fn names_without_identity(&self) -> impl Iterator<Item = &OsString> {
        let rows = self.files.iter().zip(&self.identities);
        let not_shown = self.not_shown.names.iter().map(|(name, id)| (name, id));
        (rows.chain(not_shown)).filter_map(|(name, identity)| identity.is_none().then_some(name))
    }

    /// Merges `new`, a part of a tree of only images that these rows lack, into these rows, and
    /// leaves out those that the folders it `read` whole no longer hold. Returns the merged rows
    /// with where the rows went, or `new` back when it is in another order. An empty list takes the
    /// part in its order. It takes a few comparisons for each row of the part and a copy of the
    /// others, and no look at a file. The files not shown are merged the same way.
    pub fn merged(&self, mut new: Rows, read: &ReadWhole) -> Result<(Rows, PlacesMoved), Rows> {
        let (gone, at) = match self.places_of_part(&new, read) {
            Places::Refused => return Err(new),
            Places::AsTheyAre => {
                let mut rows = self.clone();
                rows.merge_not_shown(new.not_shown, read);
                return Ok((rows, PlacesMoved::default()));
            }
            Places::Moved(gone, at) => (gone, at),
        };
        let new_not_shown = std::mem::take(&mut new.not_shown);
        let like = self.order_after_merging(&new);
        let old = (0..self.len()).map(|i| {
            let row = (self.files[i].clone(), self.identities[i]);
            (row, self.key(i).cloned())
        });
        let mut merged = Rows::interleaved(&like, (old, self.len()), &gone, new, &at);
        merged.not_shown = self.not_shown.clone();
        merged.merge_not_shown(new_not_shown, read);
        Ok((merged, PlacesMoved { gone, at }))
    }

    /// Leaves out those that the folders it `read` whole no longer hold.
    fn merge_not_shown(&mut self, new: Arc<NotShown>, read: &ReadWhole) {
        if !read.is_empty() {
            self.retain_not_shown(|name| !read.leaves_out(name));
        }
        self.add_not_shown(new);
    }

    /// As `merged`, taking these rows' names and keys instead of copying them.
    pub fn merged_into(mut self, mut new: Rows, read: &ReadWhole) -> Result<Rows, Rows> {
        let places = self.places_of_part(&new, read);
        if matches!(places, Places::Refused) {
            return Err(new);
        }
        self.merge_not_shown(std::mem::take(&mut new.not_shown), read);
        let Places::Moved(gone, at) = places else {
            return Ok(self);
        };
        let (like, n) = (self.order_after_merging(&new), self.len());
        let Rows {
            files,
            identities,
            order,
            not_shown,
        } = self;
        let mut keys = match order {
            RowOrder::ByKey(_, keys) => keys.into_iter(),
            _ => Vec::new().into_iter(),
        };
        let old = (files.into_iter().zip(identities)).map(|row| (row, keys.next()));
        Ok(Rows::interleaved(&like, (old, n), &gone, new, &at).with_not_shown(not_shown))
    }

    /// Without keys: their own, or the part's when they are none.
    fn order_after_merging(&self, new: &Rows) -> RowOrder {
        let like = match self.is_empty() {
            true => &new.order,
            false => &self.order,
        };
        Rows::empty_in(like, 0).order
    }

    fn places_of_part(&self, new: &Rows, read: &ReadWhole) -> Places {
        let same_order = match (&self.order, &new.order) {
            (RowOrder::ByName(a), RowOrder::ByName(b))
            | (RowOrder::ByKey(a, _), RowOrder::ByKey(b, _)) => a == b,
            _ => false,
        };
        let Some(order) = new.order().filter(|_| same_order || self.is_empty()) else {
            return Places::Refused;
        };
        // A look at each name only when a folder read may have lost one.
        let gone: Vec<usize> = match read.is_empty() {
            true => Vec::new(),
            false => (0..self.len())
                .filter(|&i| read.leaves_out(&self.files[i]))
                .collect(),
        };
        if new.is_empty() && gone.is_empty() {
            return Places::AsTheyAre;
        }
        let at = self.places_among_staying(&gone, new, order);
        Places::Moved(gone, at)
    }

    /// For each row of `new`, the place among the rows that stay before which it goes, when those
    /// at the sorted places `gone` are taken out.
    fn places_among_staying(
        &self,
        gone: &[usize],
        new: &Rows,
        order: (Sort, bool, bool),
    ) -> Vec<usize> {
        let stayed: Vec<usize> = match gone.is_empty() {
            true => Vec::new(),
            false => (0..self.len())
                .filter(|i| gone.binary_search(i).is_err())
                .collect(),
        };
        let old_place = |s: usize| match gone.is_empty() {
            true => s,
            false => stayed[s],
        };
        let staying = self.len() - gone.len();
        let none = SortKey::Name;
        let old_key = |i: usize| self.key(i).unwrap_or(&none);
        let new_key = |j: usize| new.key(j).unwrap_or(&none);
        // The new names are in order, so each one is looked for after the one before.
        let mut from = 0;
        (0..new.len())
            .map(|j| {
                let (mut low, mut high) = (from, staying);
                while low < high {
                    let middle = (low + high) / 2;
                    let i = old_place(middle);
                    let before = (old_key(i), &self.files[i]);
                    match in_order(before, (new_key(j), &new.files[j]), order).is_le() {
                        true => low = middle + 1,
                        false => high = middle,
                    }
                }
                from = low;
                low
            })
            .collect()
    }

    /// The rows `old`, but for those at the sorted places `gone`, with the rows of `new` put in
    /// among them, each before the row at its place of `at`, counted among the rows that stay.
    fn interleaved(
        like: &RowOrder,
        (old, n): (impl Iterator<Item = (ListedName, Option<SortKey>)>, usize),
        gone: &[usize],
        new: Rows,
        at: &[usize],
    ) -> Rows {
        let mut merged = Rows::empty_in(like, n - gone.len() + new.len());
        let Rows {
            files,
            identities,
            order: new_order,
            not_shown: _,
        } = new;
        let mut new_keys = match new_order {
            RowOrder::ByKey(_, keys) => keys.into_iter(),
            _ => Vec::new().into_iter(),
        };
        let mut new_rows = (files.into_iter().zip(identities))
            .zip(at.iter().copied())
            .peekable();
        let staying = old
            .enumerate()
            .filter(|(i, _)| gone.binary_search(i).is_err());
        for (s, (_, (row, key))) in staying.enumerate() {
            while let Some((new_row, _)) = new_rows.next_if(|&(_, at)| at <= s) {
                merged.push(new_row, new_keys.next());
            }
            merged.push(row, key);
        }
        for (row, _) in new_rows {
            merged.push(row, new_keys.next());
        }
        merged
    }

    /// The rows of `kept`, names of these rows in their order with the identities that a new
    /// listing gave them, each with its key here: a whole list that kept the list's order
    /// (`kept_order`). `None` when a name is not among these rows, as when its file left the list
    /// after the listing began.
    pub fn in_step(&self, kept: Vec<ListedName>) -> Option<Rows> {
        let mut own = 0..self.len();
        let mut rows = Rows::empty_in(&self.order, kept.len());
        for (file, identity) in kept {
            let i = own.find(|&i| self.files[i] == file)?;
            rows.push((file, identity), self.key(i).cloned());
        }
        Some(rows)
    }

    pub fn only(&self, keep: impl Fn(usize) -> bool) -> Rows {
        let mut rows = Rows::empty_in(&self.order, 0);
        for i in (0..self.len()).filter(|&i| keep(i)) {
            let row = (self.files[i].clone(), self.identities[i]);
            rows.push(row, self.key(i).cloned());
        }
        rows
    }

    /// These rows, a listing's, with `kept` put in: rows of the list shown that the listing could
    /// not read. In a sort order each goes into its place by its own key and name, so that the rows
    /// are in the order they claim (#285). Kept rows of another order get the key of a file that
    /// could not be looked at. In a collection's own order, each goes after as many rows as
    /// `listed_before` says at its place.
    pub fn with_kept_rows(mut self, mut kept: Rows, listed_before: &[usize]) -> Rows {
        self.add_not_shown(std::mem::take(&mut kept.not_shown));
        if kept.is_empty() {
            return self;
        }
        let n = self.len();
        let not_shown = std::mem::take(&mut self.not_shown);
        let Some(order) = self.order() else {
            return Rows::interleaved(
                &RowOrder::Unsorted,
                (self.rows_with_keys(), n),
                &[],
                kept,
                listed_before,
            )
            .with_not_shown(not_shown);
        };
        let kept = match kept.order() == Some(order) {
            true => kept,
            false => Rows::sorted(kept.listed_names(), order, |_, _| {
                SortKey::not_looked_at(order.0)
            }),
        };
        let at = self.places_among_staying(&[], &kept, order);
        let like = Rows::empty_in(&self.order, 0).order;
        Rows::interleaved(&like, (self.rows_with_keys(), n), &[], kept, &at)
            .with_not_shown(not_shown)
    }

    fn rows_with_keys(self) -> impl Iterator<Item = (ListedName, Option<SortKey>)> {
        let Rows {
            files,
            identities,
            order,
            not_shown: _,
        } = self;
        let mut keys = match order {
            RowOrder::ByKey(_, keys) => keys.into_iter(),
            _ => Vec::new().into_iter(),
        };
        (files.into_iter().zip(identities)).map(move |row| (row, keys.next()))
    }
}

/// The names that the list held when a listing began, as 64-bit hashes, 8 bytes a name, where a
/// copy and a set of 500,000 names hold about 37 MB for the whole walk. A name whose hash another
/// one shares only waits for the whole list. The names of each folder are counted, by which the
/// thread tells a folder that no longer holds all of them.
#[derive(Default)]
pub struct NameHashes {
    hashes: Vec<u64>,
    /// How many names lie directly in each folder, relative to the tree ("" is its top).
    in_folder: std::collections::HashMap<Vec<u8>, u32>,
    /// The folders of the list directly in each folder, worked out by `sorted`.
    below: std::collections::HashMap<Vec<u8>, HashSet<Vec<u8>>>,
}

impl NameHashes {
    /// `sorted` puts them in order to be looked up.
    pub fn of<'a>(names: impl IntoIterator<Item = &'a OsString>) -> NameHashes {
        let names = names.into_iter();
        let mut in_folder: std::collections::HashMap<&[u8], u32> = Default::default();
        // The names of a folder mostly come together, so its count is looked up once for them.
        let mut last: Option<(&[u8], u32)> = None;
        let mut hashes = Vec::with_capacity(names.size_hint().0);
        for name in names {
            hashes.push(name_hash(name.as_encoded_bytes()));
            let folder = folder_of(name.as_encoded_bytes());
            match &mut last {
                Some((at, count)) if *at == folder => *count += 1,
                _ => {
                    if let Some((at, count)) = last {
                        *in_folder.entry(at).or_default() += count;
                    }
                    last = Some((folder, 1));
                }
            }
        }
        if let Some((at, count)) = last {
            *in_folder.entry(at).or_default() += count;
        }
        let in_folder = (in_folder.into_iter())
            .map(|(folder, count)| (folder.to_vec(), count))
            .collect();
        NameHashes {
            hashes,
            in_folder,
            below: Default::default(),
        }
    }

    /// In the listing thread, for `holds` and `note_folder`.
    pub fn sorted(mut self) -> NameHashes {
        self.hashes.sort_unstable();
        for folder in self.in_folder.keys() {
            let slashes = (folder.iter().enumerate()).filter(|(_, b)| **b == b'/');
            let ends = slashes.map(|(at, _)| at).chain([folder.len()]);
            let mut above: &[u8] = b"";
            for end in ends.filter(|&end| end > 0) {
                let child = &folder[..end];
                self.below
                    .entry(above.to_vec())
                    .or_default()
                    .insert(child.to_vec());
                above = child;
            }
        }
        self
    }

    /// The hashes must be sorted.
    pub fn holds(&self, name: &std::ffi::OsStr) -> bool {
        (self.hashes)
            .binary_search(&name_hash(name.as_encoded_bytes()))
            .is_ok()
    }

    /// As for a listing whose parts are not new names only.
    pub fn is_empty(&self) -> bool {
        self.hashes.is_empty()
    }

    /// Notes the folder in `read` when the list may hold a name in or below it that is gone: fewer
    /// of the list's names were found in it than it had, or a folder of the list below it is not
    /// among those it holds now. A folder is judged gone only by the rules the walk read its parent
    /// by (`lists_folder_named`). The hidden ones left the list before the listing began
    /// (`App::leave_out_hidden_names`).
    pub fn note_folder(&self, folder: &FolderReadWhole, read: &mut ReadWhole) {
        let at = folder.folder.as_os_str().as_encoded_bytes();
        let images = folder.images;
        // Too many of its entries could not be looked at to tell which names are gone.
        let Some(unseen) = folder.unseen else {
            return;
        };
        // They may be images or folders, and are there.
        let unseen: Vec<OsString> = (unseen.iter())
            .map(|n| folder.folder.join(n).into_os_string())
            .collect();
        let found = (images.iter().map(|f| &f.0).chain(&unseen))
            .filter(|name| self.holds(name))
            .count();
        let fewer = self
            .in_folder
            .get(at)
            .is_some_and(|&had| had as usize > found);
        let subfolders: HashSet<Vec<u8>> = (folder.dirs.iter())
            .filter_map(|d| d.file_name())
            .map(|n| folder.folder.join(n).into_os_string())
            .chain(unseen)
            .map(OsString::into_encoded_bytes)
            .collect();
        let mut below = self.below.get(at).into_iter().flatten();
        let is_read_by_rule = |child: &Vec<u8>| {
            let name = child.rsplit(|&b| b == b'/').next().unwrap_or(child);
            lists_folder_named(name, folder.types)
        };
        let vanished = below.any(|child| is_read_by_rule(child) && !subfolders.contains(child));
        if fewer || vanished {
            read.types = Some(folder.types);
            read.folders.insert(at.to_vec());
            let names = images.iter().map(|f| name_hash(f.0.as_encoded_bytes()));
            let subfolders = subfolders.iter().map(|f| name_hash(f));
            read.found.extend(names.chain(subfolders));
        }
    }
}

/// What a walk has found of a tree so far, as its `part` callback gets it after each folder. On a
/// share it comes also while a folder is still being read.
pub struct TreeSoFar<'a> {
    /// The images found.
    pub images: &'a [ListedName],
    /// How many of them the callback has had before.
    pub first: usize,
    /// `None` while the folder is still being read. What the list holds of it may then not be taken
    /// out.
    pub folder: Option<FolderReadWhole<'a>>,
}

/// A folder of a tree read whole.
pub struct FolderReadWhole<'a> {
    /// Its images, by their paths relative to the tree.
    pub images: &'a [ListedName],
    /// Relative to the tree.
    pub folder: &'a Path,
    /// As full paths.
    pub dirs: &'a [PathBuf],
    /// The names of the entries that could not be looked at, or `None` when they were too many to
    /// keep (`keep_unseen`).
    pub unseen: Option<&'a [OsString]>,
    /// By which the walk left out a hidden folder.
    pub types: Types,
}

/// The folders that a part of a tree read whole where the list may hold a name that is gone, with
/// the hashes of every image and folder found in them. Without them, a folder renamed or an image
/// moved is shown twice. The window looks at its names only when a part has one.
#[derive(Default, Debug)]
pub struct ReadWhole {
    folders: HashSet<Vec<u8>>,
    found: HashSet<u64>,
    /// Set once a folder is here.
    types: Option<Types>,
}

impl ReadWhole {
    pub fn is_empty(&self) -> bool {
        self.folders.is_empty()
    }

    /// Whether `name`, relative to the tree, lies in a folder read whole that no longer holds it,
    /// or below one that no longer holds the folder on its way. A folder on its way that the walk
    /// leaves out by rule, a hidden one, is in the list because the walk reached it through a link,
    /// so only its own read tells which of its names are gone.
    fn leaves_out(&self, name: &std::ffi::OsStr) -> bool {
        if self.folders.is_empty() {
            return false;
        }
        let name = name.as_encoded_bytes();
        let slashes = (name.iter().enumerate()).filter(|(_, b)| **b == b'/');
        let ends: Vec<usize> = slashes.map(|(at, _)| at).chain([name.len()]).collect();
        // The folder above each step on the way to the name.
        let mut above = 0;
        for end in ends {
            let folder = &name[..above];
            if self.folders.contains(folder) && !self.found.contains(&name_hash(&name[..end])) {
                let step = name[above..end]
                    .strip_prefix(b"/")
                    .unwrap_or(&name[above..end]);
                let is_judged = |types| end == name.len() || lists_folder_named(step, types);
                if self.types.is_none_or(is_judged) {
                    return true;
                }
            }
            above = end;
        }
        false
    }
}

/// What a folder was before it was read, by which the watcher sees a change made after it, and a
/// later listing tells whether the folder is still the one read.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FolderState {
    /// `None` when it could not be read.
    pub modified: Option<std::time::SystemTime>,
    /// In seconds and nanoseconds, which no program can put back. `None` when the folder could not
    /// be looked at or has no inode of its own.
    changed: Option<(i64, i64)>,
    /// Its device and inode, and its change time, which tells it from another folder that was given
    /// the inode of one removed (`cp -a` keeps the modification time). `None` as `changed`, and
    /// while the change time is so new (`LONGEST_TICK`) that a change made after the look may have
    /// been given the same.
    who: Option<((u64, u64), (i64, i64))>,
}

impl FolderState {
    pub(crate) fn of_time(modified: Option<std::time::SystemTime>) -> FolderState {
        FolderState {
            modified,
            changed: None,
            who: None,
        }
    }

    /// Looked at with `look`.
    pub(crate) fn of(
        path: &Path,
        look: impl FnOnce(&Path) -> crate::files::file_io::Look,
    ) -> FolderState {
        use crate::files::file_io::Look;
        use std::os::unix::fs::MetadataExt;
        // Taken before the look, as a file may be made while a slow answer is on its way.
        let before = std::time::SystemTime::now();
        let meta = match look(path) {
            Look::There(meta, _) => meta,
            Look::Gone(_) | Look::CannotTell(..) => return FolderState::default(),
        };
        let changed = (meta.ctime(), meta.ctime_nsec());
        let id = crate::files::base::identity::disk_identity_from_metadata(path, &meta).ok();
        FolderState {
            modified: meta.modified().ok(),
            changed: id.map(|_| changed),
            who: (id.map(|id| (id, changed))).filter(|_| is_past(changed, before, LONGEST_TICK)),
        }
    }

    /// By its times. A change time counts only when both have one.
    pub(crate) fn differs_from(&self, was: &FolderState) -> bool {
        let put_back = self
            .changed
            .zip(was.changed)
            .is_some_and(|(now, was)| now != was);
        self.modified != was.modified || put_back
    }

    /// What tells the folder as it was from what it is in a later session, when it had settled at
    /// `looked_at`, before its read. Its device and inode are left out: a share gets another device
    /// each time it is mounted, and may keep no inodes. In tests a folder settles at once.
    fn settled_times(&self, looked_at: std::time::SystemTime) -> Option<FolderTimes> {
        let after = match cfg!(test) {
            true => std::time::Duration::ZERO,
            false => SETTLED_AFTER,
        };
        self.times_unchanged_for(after, looked_at)
    }

    /// `None` also for the time 0, which some file systems give every folder, as they do not know
    /// it.
    fn times_unchanged_for(
        &self,
        after: std::time::Duration,
        looked_at: std::time::SystemTime,
    ) -> Option<FolderTimes> {
        let modified = (self.modified?.duration_since(std::time::UNIX_EPOCH)).ok()?;
        let modified = (
            i64::try_from(modified.as_secs()).ok()?,
            modified.subsec_nanos(),
        );
        let modified = (modified.0, i64::from(modified.1));
        let times = [Some(modified), self.changed];
        (times
            .into_iter()
            .flatten()
            .all(|t| t != (0, 0) && is_past(t, looked_at, after)))
        .then_some(FolderTimes(times))
    }

    /// Whether nothing in the folder was surely made, renamed or removed since. A folder that could
    /// not be told by its inode is never.
    fn is_still(&self, was: &FolderState) -> bool {
        self.who.is_some() && self == was
    }
}

/// When a folder was modified and, where that is known, changed.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FolderTimes([Option<(i64, i64)>; 2]);

impl FolderTimes {
    /// `None` when the folder cannot be looked at or has not settled.
    pub(crate) fn settled_now(folder: &Path) -> Option<FolderTimes> {
        let looked_at = std::time::SystemTime::now();
        FolderState::of(folder, crate::files::file_io::look_through).settled_times(looked_at)
    }

    pub(crate) fn as_bytes(&self) -> Vec<u8> {
        let (known, unknown) = (|(s, n)| [1, s, n], [0; 3]);
        let numbers = self.0.iter().flat_map(|t| t.map_or(unknown, known));
        numbers.flat_map(i64::to_le_bytes).collect()
    }

    #[cfg(test)]
    pub(crate) fn of_test(seconds: i64) -> FolderTimes {
        FolderTimes([Some((seconds, 0)), None])
    }
}

pub type FoldersRead = Vec<FolderRead>;

pub type FolderRead = (PathBuf, FolderState);

/// Some folders of a tree to read, and those that a listing before read, which the walk may leave
/// as they are.
type SomeOfATree<'a> = (&'a [PathBuf], &'a [FolderRead]);

/// The top folder's own folders, the images of the tree, the folders read, and those below the top
/// that could not be read.
pub type ListedTree = (Vec<PathBuf>, Vec<ListedName>, FoldersRead, Vec<Unread>);

/// Its path relative to the tree, its folders, its images, and what it was before it was read.
pub type WalkedFolder = (PathBuf, Vec<PathBuf>, Vec<ListedName>, FolderState);

/// What a reader read of a folder that is no link, before the walk came to it.
struct FolderReadAhead {
    identity: Option<DiskIdentity>,
    /// Taken before the folder was read, as the walk does.
    state: FolderState,
    listed: FolderListed,
    unseen: Vec<UnseenEntry>,
}

/// The folders and the images of a folder.
type FolderListed = std::io::Result<(Vec<PathBuf>, Vec<ListedName>)>;

/// Gets the images of a folder found so far, and whether they are all. An error ends the reading.
type SoFar<'a> = dyn FnMut(&[ListedName], bool) -> std::io::Result<()> + 'a;

/// The name of an entry that could not be looked at, with why.
type UnseenEntry = (OsString, std::io::Error);

/// What the listing of a folder is told of an entry beside its kind.
enum EntryFound {
    ALink,
    /// It may be an image, a folder or a link to one.
    Unseen(UnseenEntry),
}

impl EntryFound {
    fn unseen(self) -> Option<UnseenEntry> {
        match self {
            EntryFound::ALink => None,
            EntryFound::Unseen(entry) => Some(entry),
        }
    }
}

/// A folder or file that a listing could not read, with why. When it is the one folder listed, the
/// listing fails, and the list shown stays. A part of the listing is left out instead, and told.
pub type Unread = (PathBuf, std::io::Error);

/// A name with the identity its folder entry gave it, by which a write can tell when another file
/// has taken the name since.
pub type ListedName = (OsString, Identity);

/// The file types the list shows, as Geeqie's file classes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Types {
    pub images: bool,
    pub raw: bool,
    /// With the video feature.
    pub videos: bool,
    /// Names starting with a dot, files and folders.
    pub hidden: bool,
}

impl Types {
    #[cfg(test)]
    const EVERY: Types = Types {
        images: true,
        raw: true,
        videos: true,
        hidden: false,
    };

    #[cfg(test)]
    pub(crate) const IMAGES: Types = Types {
        images: true,
        ..Types::NONE
    };

    /// A name in a list, by its ending alone. An added format counts as an image, as looking it up
    /// reads the formats' files, and it never has the ending of a RAW file or a video.
    pub fn hold_name(self, name: &Path) -> bool {
        if self.images && self.raw && self.videos {
            return true;
        }
        let (raw, video) = (has_ext(name, RAW_EXTS), is_video(name));
        (raw && self.raw) || (video && self.videos) || (!raw && !video && self.images)
    }

    /// What a folder is read for, whichever types are shown.
    pub fn every(hidden: bool) -> Types {
        Types {
            images: true,
            raw: true,
            videos: true,
            hidden,
        }
    }

    /// `files`, each with what `keys` holds at its place, without those of other types, and those.
    pub fn split(
        self,
        files: Vec<ListedName>,
        keys: Vec<Option<SortKey>>,
    ) -> (Vec<ListedName>, Vec<Option<SortKey>>, NotShown) {
        // No name is looked at when every type is shown.
        if self == Types::every(self.hidden) {
            return (files, keys, NotShown::default());
        }
        let (mut shown, mut shown_keys, mut others) = (Vec::new(), Vec::new(), Vec::new());
        let keys = keys.into_iter().chain(std::iter::repeat_with(|| None));
        for (file, key) in files.into_iter().zip(keys) {
            match self.hold_name(Path::new(&file.0)) {
                true => {
                    shown.push(file);
                    shown_keys.push(key);
                }
                false => others.push(file),
            }
        }
        (shown, shown_keys, NotShown::of(others))
    }

    /// For reading only the folders.
    pub const NONE: Types = Types {
        images: false,
        raw: false,
        videos: false,
        hidden: false,
    };

    pub fn of(path: &Path) -> Types {
        let only = |t: Types| is_listed(path, t);
        Types {
            images: only(Types {
                images: true,
                ..Types::NONE
            }),
            raw: only(Types {
                raw: true,
                ..Types::NONE
            }),
            videos: only(Types {
                videos: true,
                ..Types::NONE
            }),
            hidden: is_hidden(path),
        }
    }
}

/// As in Geeqie's sort menu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sort {
    Name,
    /// Numbers in names compared by value: "img2" before "img10".
    Number,
    Modified,
    Created,
    ExifOriginal,
    ExifDigitized,
    Size,
    /// "jpg" before "mp4" before "png"; then by name.
    Extension,
}

impl Sort {
    /// Its date, size or EXIF date, which only a thread may do.
    pub fn looks_at_files(self) -> bool {
        !matches!(self, Sort::Name | Sort::Number | Sort::Extension)
    }

    pub fn row(self) -> (Sort, &'static str, &'static str) {
        SORTS.into_iter().find(|s| s.0 == self).unwrap_or(SORTS[0])
    }
}

impl std::str::FromStr for Sort {
    type Err = ();
    fn from_str(text: &str) -> Result<Self, ()> {
        SORTS
            .into_iter()
            .find(|s| s.1 == text)
            .map(|s| s.0)
            .ok_or(())
    }
}

impl std::fmt::Display for Sort {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(self.row().1)
    }
}

/// The answers that a walk's readers have asked a share for, such as the next names of a folder. A
/// server may work on one answer at a time, and then an image waits for each of them.
#[derive(Default)]
struct AnswersAsked {
    /// When each was asked for that has not come yet, by its number.
    asked: std::collections::BTreeMap<u64, std::time::Instant>,
    /// The last number given to a reader that queued.
    numbers: u64,
    /// When the last one came that took `ANSWER_TAKES` or longer, and how long it took.
    last: Option<(std::time::Instant, std::time::Duration)>,
    /// The readers waiting to ask, numbered in the order they came, so that the folders are read
    /// in the order of the walk.
    waiting: std::collections::BTreeSet<u64>,
    /// Every image being decoded while the user goes from image to image, the one shown and those
    /// ahead of it. Empty during a slideshow.
    images_ahead: Vec<AwaitedSince>,
    /// When the images being decoded were last others than before.
    browsed: Option<std::time::Instant>,
}

impl AnswersAsked {
    fn queue(&mut self) -> u64 {
        self.numbers += 1;
        self.waiting.insert(self.numbers);
        self.numbers
    }

    /// How long that answer took. One that came long ago says nothing of the share now.
    fn took_at(&self, now: std::time::Instant) -> std::time::Duration {
        let last = self.last.filter(|(came, _)| {
            now.saturating_duration_since(*came) < READERS_WAIT_FOR_AN_IMAGE_AT_MOST
        });
        last.map_or(std::time::Duration::ZERO, |(_, took)| took)
    }

    /// Whether no answer is on its way. One that takes longer than an image may is passed, as its
    /// share may have stopped answering.
    fn is_idle_at(&self, now: std::time::Instant) -> bool {
        let at_most = self.waits_for_an_image(now);
        (self.asked.values()).all(|since| now.saturating_duration_since(*since) >= at_most)
    }

    /// Whether the share has had no answer to work on for twice as long as the last one took, for
    /// a second at least. An image takes several calls, each behind what was asked before it.
    fn share_was_quiet_at(&self, now: std::time::Instant) -> bool {
        self.is_idle_at(now)
            && self.last.is_none_or(|(came, took)| {
                let quiet = (2 * took).clamp(WALK_WAITS_FOR_IMAGES_AT_MOST, 2 * IMAGE_AWAITED_FOR);
                now.saturating_duration_since(came) >= quiet
            })
    }

    /// Whether the reader with `number` may ask although no image is awaited. While the user goes
    /// from image to image on a slow share, the next one waits behind a single answer and not one
    /// for each reader.
    fn may_ask_at(&self, now: std::time::Instant, number: u64) -> bool {
        let browses =
            (self.browsed).is_some_and(|at| now.saturating_duration_since(at) < USER_BROWSES_FOR);
        let one_at_a_time = browses && self.took_at(now) >= SLOW_ANSWER;
        !one_at_a_time || (self.waiting.first() == Some(&number) && self.is_idle_at(now))
    }

    /// How long the readers wait for one image. Each of its four or five calls may stand behind an
    /// answer asked for before it, so this is longer on a share that answers slowly.
    fn waits_for_an_image(&self, now: std::time::Instant) -> std::time::Duration {
        (4 * self.took_at(now)).clamp(IMAGE_AWAITED_FOR, READERS_WAIT_FOR_AN_IMAGE_AT_MOST)
    }
}

/// One answer asked for, until it is dropped when the answer came.
struct AnswerAsked {
    answers: std::sync::Arc<std::sync::Mutex<AnswersAsked>>,
    number: u64,
    /// Or since the last name that came with it.
    since: std::time::Instant,
}

impl Drop for AnswerAsked {
    fn drop(&mut self) {
        let took = self.since.elapsed();
        let mut answers = lock_even_if_poisoned(&self.answers);
        answers.asked.remove(&self.number);
        if took >= ANSWER_TAKES {
            answers.last = Some((std::time::Instant::now(), took));
        }
    }
}

/// An image and when the wait for it began.
type AwaitedSince = (PathBuf, std::time::Instant);

/// The images that the window waits for and that are not decoded yet: the shown one, the other
/// panes, and the next one that the slideshow or an arrow key shows. The window says which whenever
/// they change (`App::publish_awaited_images`), so an image read ahead counts as soon as it becomes
/// the next one. While one is there, background reads of a share wait, for at most
/// `IMAGE_AWAITED_FOR` from the time held with it.
#[derive(Clone, Default)]
pub(crate) struct ImagesAwaited(
    std::sync::Arc<std::sync::Mutex<Vec<AwaitedSince>>>,
    /// What the window's listings have asked shares for, so that its readers pause together.
    std::sync::Arc<std::sync::Mutex<AnswersAsked>>,
);

impl ImagesAwaited {
    /// The images `paths` and no others. An image waited for before keeps the time it began.
    pub(crate) fn set(&self, paths: Vec<PathBuf>) {
        set_awaited(&mut lock_even_if_poisoned(&self.0), paths);
    }

    /// Every image being decoded while the user goes from image to image, the one shown and those
    /// ahead of it, and no others. Only the readers of a walk wait for them
    /// (`ReadsFirst::between_answers`): with each in time, the next image shows at once although
    /// folders are read.
    pub(crate) fn set_read_ahead(&self, paths: Vec<PathBuf>) {
        let mut answers = lock_even_if_poisoned(&self.1);
        let ahead = &answers.images_ahead;
        if paths.len() != ahead.len() || !ahead.iter().all(|(path, _)| paths.contains(path)) {
            answers.browsed = Some(std::time::Instant::now());
        }
        set_awaited(&mut answers.images_ahead, paths);
    }

    #[cfg(test)]
    pub(crate) fn are_any_read_ahead(&self) -> bool {
        !lock_even_if_poisoned(&self.1).images_ahead.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn paths(&self) -> Vec<PathBuf> {
        (lock_even_if_poisoned(&self.0).iter())
            .map(|(p, _)| p.clone())
            .collect()
    }

    /// Whether the window waits for an image that it began to wait for less than
    /// `IMAGE_AWAITED_FOR` before `now`, unless it waits for `except` too. A decode read ahead so
    /// goes on as soon as its own image is awaited.
    fn holds_the_walk_at(&self, now: std::time::Instant, except: Option<&Path>) -> bool {
        let awaited = lock_even_if_poisoned(&self.0);
        (except.is_none_or(|own| !awaited.iter().any(|(path, _)| path == own)))
            && is_any_awaited_at(&awaited, now, IMAGE_AWAITED_FOR)
    }

    fn awaits(&self, path: &Path) -> bool {
        (lock_even_if_poisoned(&self.0).iter()).any(|(p, _)| p == path)
    }
}

/// What a thread was answered about each folder, and when it was first answered.
type AskedInThisThread<T> = std::cell::RefCell<(Option<std::time::Instant>, HashMap<PathBuf, T>)>;

/// The one gate that every look and read in the background on a share goes through. A share such as
/// gvfsd-smb serves its calls largely one at a time, so they would stand in the same queue as the
/// reads of the image that the window waits for. The gate waits while a program started on a file
/// may still be reading its start, and while the window waits for an image. Elsewhere nothing
/// waits.
/// Two kinds of work go through it, and neither ever stops for good:
/// - Work that someone waits for, such as a listing or the EXIF index, goes through
///   `before_a_look`: every `LOOKS_PER_PAUSE` looks wait at most `WALK_WAITS_FOR_IMAGES_AT_MOST`
///   together. The readers of a walk also wait before each answer they ask for, while an image is
///   decoded for a user who browses, or for a while after on a slow share (`ask_for_names`).
/// - Work that nobody waits for, such as the folder watcher, a thumbnail or an image read ahead,
///   goes through `before_work_nobody_waits_for`, which waits at most `IMAGE_AWAITED_FOR` for each
///   image.
pub(crate) struct ReadsFirst {
    /// Another listing sets it, which ends the wait.
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    awaited: ImagesAwaited,
    /// `None` when each path is asked about on its own (`for_files_anywhere`).
    on_a_share: Option<bool>,
    looks: u64,
    /// Since the budget was last renewed.
    waited: std::time::Duration,
    /// The looks come between the names of a folder, and the share is asked for the next ones
    /// (`between_answers`).
    asks_for_names: bool,
    /// What the work asked for after its last wait.
    asked: Option<AnswerAsked>,
    /// Whether it waited before an answer, for an image or for another reader, so that the time
    /// says nothing of the share.
    gave_way: bool,
    /// `BACKGROUND_TURN`, or in a test a holder of its own, so that no other test's work takes its
    /// turns.
    turns: &'static TurnHolder,
}

impl ReadsFirst {
    /// For a listing whose places are `on_a_share`.
    pub(crate) fn new(
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        awaited: ImagesAwaited,
        on_a_share: bool,
    ) -> Self {
        ReadsFirst {
            stop,
            awaited,
            on_a_share: Some(on_a_share),
            looks: 0,
            waited: std::time::Duration::ZERO,
            asks_for_names: false,
            asked: None,
            gave_way: false,
            turns: &BACKGROUND_TURN,
        }
    }

    /// Asks for each path whether it is on a share.
    pub(crate) fn for_files_anywhere(awaited: &ImagesAwaited) -> Self {
        ReadsFirst {
            on_a_share: None,
            ..ReadsFirst::new(Default::default(), awaited.clone(), false)
        }
    }

    pub(crate) fn ended_by(self, stop: std::sync::Arc<std::sync::atomic::AtomicBool>) -> Self {
        ReadsFirst { stop, ..self }
    }

    /// For a walk that reads folders, also several at once. While an image is awaited, or one is
    /// decoded ahead, its readers ask the share for one answer at a time, and only once the share
    /// was quiet for a while. Each on its own would pause while another one keeps the share busy,
    /// and the image would get no pause at all.
    fn between_answers(self) -> Self {
        ReadsFirst {
            asks_for_names: true,
            ..self
        }
    }

    /// The folder is read, or the next names of it came.
    fn answer_came(&mut self) {
        self.asked = None;
    }

    /// Waits while an image is awaited and the share was not quiet, or while the user browses a
    /// slow share and another reader has asked, for at most twice the time that one image may take.
    fn ask_for_names(&mut self, number: u64) {
        let began = std::time::Instant::now();
        loop {
            let now = std::time::Instant::now();
            let mut answers = lock_even_if_poisoned(&self.awaited.1);
            let at_most = answers.waits_for_an_image(now);
            let is_stopped = self.stop.load(std::sync::atomic::Ordering::Relaxed);
            let is_awaited = is_any_awaited_at(&answers.images_ahead, now, at_most);
            let may_ask = match is_awaited {
                true => answers.waiting.first() == Some(&number) && answers.share_was_quiet_at(now),
                false => answers.may_ask_at(now, number),
            };
            if is_stopped || may_ask || now.duration_since(began) >= 2 * at_most {
                answers.waiting.remove(&number);
                answers.asked.insert(number, now);
                break;
            }
            drop(answers);
            self.gave_way = true;
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        self.asked = Some(AnswerAsked {
            answers: self.awaited.1.clone(),
            number,
            since: std::time::Instant::now(),
        });
    }

    /// What the file at `path` is sorted by in `by`, after the wait of a look at it. The path is
    /// the file's, not its folder's: a collection's folder is "/", which is on no share.
    /// A gate that was stopped looks at no file and gives the key of one that could not be looked
    /// at, as the answer of another listing takes the place of the one it serves (#399).
    pub(crate) fn sort_key(&mut self, path: &Path, by: Sort) -> SortKey {
        if self.stop.load(std::sync::atomic::Ordering::Relaxed) {
            return SortKey::not_looked_at(by);
        }
        self.before_a_look(path);
        sort_key(path, by)
    }

    /// Waits, when `path` is on a share, for the reads that go first, with what is left of the
    /// budget.
    pub(crate) fn before_a_look(&mut self, path: &Path) {
        if !self.is_on_a_share(path) {
            return;
        }
        // Many names come with one answer, and only the next answer is asked for.
        let has_come = (self.asked.as_ref()).is_some_and(|a| a.since.elapsed() < ANSWER_TAKES);
        let asks = self.asks_for_names && !has_come;
        if asks {
            self.answer_came();
        }
        let number = asks.then(|| lock_even_if_poisoned(&self.awaited.1).queue());
        if self.looks.is_multiple_of(LOOKS_PER_PAUSE) {
            self.waited = std::time::Duration::ZERO;
        }
        self.looks += 1;
        let at_most = WALK_WAITS_FOR_IMAGES_AT_MOST.saturating_sub(self.waited);
        let began = std::time::Instant::now();
        wait_for_reads_that_go_first(&self.stop, &self.awaited, None, at_most);
        self.waited += began.elapsed();
        if let Some(number) = number {
            self.ask_for_names(number);
        } else if let Some(asked) = &mut self.asked {
            asked.since = std::time::Instant::now();
        }
    }

    /// Waits, when `path` is on a share and is not itself an image that the window waits for, for
    /// the reads that go first, for at most `IMAGE_AWAITED_FOR`, and then for the turn, which the
    /// work holds until it is done. `None` when `is_wanted` says that the work is no longer wanted,
    /// asked before, during and after the wait: images the user has moved past must not fill the
    /// decoders.
    pub(crate) fn before_work_nobody_waits_for(
        &mut self,
        path: &Path,
        is_wanted: impl Fn() -> bool,
    ) -> Option<BackgroundTurn> {
        if !is_wanted() {
            return None;
        }
        if !self.is_on_a_share(path) {
            return Some(BackgroundTurn { held: None });
        }
        let began = std::time::Instant::now();
        // In the order it came, so that a thread that takes and gives back the turn in a loop lets
        // the work that waited go first.
        let ticket = self.turns.queue(mount_point(path));
        loop {
            if !is_wanted() {
                return None;
            }
            if self.awaited.awaits(path) || self.stop.load(std::sync::atomic::Ordering::Relaxed) {
                return Some(BackgroundTurn { held: None });
            }
            // The images awaited are asked about before each try, so that an image awaited since
            // goes first too. The wait for them is timed from this work's start, so that the work
            // never stops for good. The wait for the turn is not, so that the work still goes one
            // at a time after it.
            let now = std::time::Instant::now();
            let goes_first = a_program_is_starting()
                || (now.duration_since(began) < IMAGE_AWAITED_FOR
                    && self.awaited.holds_the_walk_at(now, Some(path)));
            // A turn given back ends the wait at once, and the images awaited are asked about again
            // at least every 20 ms.
            let at_most = std::time::Duration::from_millis(20);
            if let Some(turn) = ticket.take_or_wait(now, !goes_first, at_most) {
                return Some(turn);
            }
        }
    }

    /// For a reader of files anywhere, the mount table is asked once for each folder in each
    /// `SHARES_ASKED_FOR` in this thread.
    fn is_on_a_share(&mut self, path: &Path) -> bool {
        match self.on_a_share {
            Some(on_a_share) => on_a_share,
            None => asked_in_this_thread(&SHARES_ASKED, path, || is_on_a_share(path, false)),
        }
    }
}

/// The turns and tickets given so far, numbered across every share, and the turn of each share
/// whose turn is held or waited for, by its mount.
struct Turns {
    given: u64,
    tickets: u64,
    shares: std::collections::BTreeMap<PathBuf, ShareTurn>,
}

impl Turns {
    /// When nobody holds it or waits for it, so that a long session does not keep the turns of
    /// every share it read.
    fn forget_if_unused(&mut self, mount: &Path) {
        let is_unused = (self.shares.get(mount))
            .is_some_and(|share| share.held.is_none() && share.waiting.is_empty());
        if is_unused {
            self.shares.remove(mount);
        }
    }
}

/// The number of the turn held with the time it was taken, and the tickets of the work that still
/// waits for it.
#[derive(Default)]
struct ShareTurn {
    held: Option<(u64, std::time::Instant)>,
    waiting: std::collections::BTreeSet<u64>,
}

/// The turns, and what wakes the work waiting when a turn is given back or a ticket leaves a queue.
struct TurnHolder(std::sync::Mutex<Turns>, std::sync::Condvar);

impl TurnHolder {
    const fn new() -> Self {
        let turns = Turns {
            given: 0,
            tickets: 0,
            shares: std::collections::BTreeMap::new(),
        };
        TurnHolder(std::sync::Mutex::new(turns), std::sync::Condvar::new())
    }

    /// The ticket leaves the queue when it is dropped.
    fn queue(&'static self, mount: PathBuf) -> TurnTicket {
        let mut turns = lock_even_if_poisoned(&self.0);
        turns.tickets += 1;
        let number = turns.tickets;
        let share = turns.shares.entry(mount.clone()).or_default();
        share.waiting.insert(number);
        TurnTicket {
            holder: self,
            mount,
            number,
        }
    }
}

struct TurnTicket {
    holder: &'static TurnHolder,
    mount: PathBuf,
    number: u64,
}

impl TurnTicket {
    /// Without a wait. The tests take turns with it.
    #[cfg(test)]
    fn take(&self, now: std::time::Instant) -> Option<BackgroundTurn> {
        self.take_or_wait(now, true, std::time::Duration::ZERO)
    }

    /// Takes the turn of its share when `may_take`, this ticket is the oldest still waiting there,
    /// and nobody holds the turn, or its holder took it `IMAGE_AWAITED_FOR` or longer before `now`:
    /// a holder stuck on a share that stopped answering is passed, and the work after it still goes
    /// one at a time.
    /// `None` when it did not take the turn, after a wait of at most `at_most` that ends as soon as
    /// a turn is given back or a ticket leaves a queue. The lock is held from the try to the wait,
    /// so that no such change is missed between them.
    fn take_or_wait(
        &self,
        now: std::time::Instant,
        may_take: bool,
        at_most: std::time::Duration,
    ) -> Option<BackgroundTurn> {
        let mut turns = lock_even_if_poisoned(&self.holder.0);
        let given = turns.given + 1;
        let share = turns.shares.get_mut(&self.mount)?;
        let is_held = (share.held)
            .is_some_and(|(_, since)| now.saturating_duration_since(since) < IMAGE_AWAITED_FOR);
        if !may_take || is_held || share.waiting.first() != Some(&self.number) {
            if !at_most.is_zero() {
                let (_turns, _) = (self.holder.1.wait_timeout(turns, at_most))
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
            return None;
        }
        share.waiting.remove(&self.number);
        share.held = Some((given, now));
        turns.given = given;
        Some(BackgroundTurn {
            held: Some((self.holder, self.mount.clone(), given)),
        })
    }
}

impl Drop for TurnTicket {
    fn drop(&mut self) {
        let mut turns = lock_even_if_poisoned(&self.holder.0);
        if let Some(share) = turns.shares.get_mut(&self.mount) {
            share.waiting.remove(&self.number);
        }
        turns.forget_if_unused(&self.mount);
        // The next ticket in the queue may now take the turn.
        self.holder.1.notify_all();
    }
}

/// Held until the work is done. One made elsewhere than on a share, or for an image awaited, holds
/// nothing.
#[must_use = "the work holds the turn until it is done"]
pub(crate) struct BackgroundTurn {
    /// The holder of the turn, the mount of its share and the number of this turn. Its drop gives
    /// the turn back only while no other work has passed it.
    held: Option<(&'static TurnHolder, PathBuf, u64)>,
}

impl Drop for BackgroundTurn {
    fn drop(&mut self) {
        if let Some((holder, mount, number)) = &self.held {
            let mut turns = lock_even_if_poisoned(&holder.0);
            if let Some(share) = turns.shares.get_mut(mount)
                && share.held.is_some_and(|(held, _)| held == *number)
            {
                share.held = None;
            }
            turns.forget_if_unused(mount);
            holder.1.notify_all();
        }
    }
}

/// Of one listing: the folders it has opened and the images it has found in them.
#[derive(Default)]
struct ListingCounts {
    folders: std::sync::atomic::AtomicUsize,
    images: std::sync::atomic::AtomicUsize,
}

/// The counting side of one listing. It cannot be cloned, so only that listing's thread counts into
/// the numbers its `ListingProgress` shows.
pub(crate) struct ListingCounter {
    counts: std::sync::Arc<ListingCounts>,
    /// Only their images are counted, as the others are not in the list shown.
    shown: Types,
}

impl ListingCounter {
    /// The one reader is made only here, so it never shows the counts of a listing before it, whose
    /// thread may still be counting.
    pub(crate) fn new(shown: Types) -> (ListingCounter, ListingProgress) {
        let counts = std::sync::Arc::new(ListingCounts::default());
        let counter = ListingCounter {
            counts: counts.clone(),
            shown,
        };
        (counter, ListingProgress(counts))
    }

    /// The count takes the folder and the images it found back again unless its reading ends with
    /// `done`.
    fn folder_opened(&self) -> FolderCounted<'_> {
        use std::sync::atomic::Ordering::Relaxed;
        self.counts.folders.fetch_add(1, Relaxed);
        FolderCounted {
            counter: self,
            images: 0,
        }
    }

    fn images_shown<'a>(&self, files: impl Iterator<Item = &'a OsString>) -> usize {
        files.filter(|f| self.shown.hold_name(Path::new(f))).count()
    }

    /// Of a folder that is counted once it is read whole.
    fn images_read_ahead(&self, files: &[ListedName]) {
        let images = self.images_shown(files.iter().map(|(f, _)| f));
        (self.counts.images).fetch_add(images, std::sync::atomic::Ordering::Relaxed);
    }

    /// Of a folder read whole, whose names in `early` were counted as they came. What the walk read
    /// itself is counted too, and by another name than the early ones when it came through a link.
    fn folder_told(
        &self,
        files: &[ListedName],
        early: Option<&HashSet<OsString>>,
        (was_ahead, is_through_link): (bool, bool),
    ) {
        use std::sync::atomic::Ordering::Relaxed;
        if was_ahead {
            self.folder_opened().done();
            let is_new = |f: &&OsString| early.is_none_or(|early| !early.contains(*f));
            let images = self.images_shown(files.iter().map(|(f, _)| f).filter(is_new));
            self.counts.images.fetch_add(images, Relaxed);
        } else if is_through_link && let Some(early) = early {
            (self.counts.images).fetch_sub(self.images_shown(early.iter()), Relaxed);
        }
    }
}

/// The window's side of one listing's counts.
pub(crate) struct ListingProgress(std::sync::Arc<ListingCounts>);

impl ListingProgress {
    pub(crate) fn folders_and_images(&self) -> (usize, usize) {
        use std::sync::atomic::Ordering::Relaxed;
        (self.0.folders.load(Relaxed), self.0.images.load(Relaxed))
    }
}

/// What a walk came to and did not read, which a read of only a part of the tree goes by.
#[derive(Debug, PartialEq)]
pub(crate) enum PassedOver {
    /// The folder, relative to the tree, is still what a listing before read.
    StillAsRead(PathBuf),
    /// A folder that the walk had read under another name, as a bind mount gives it two.
    SecondName,
    /// The folder of the tree, relative to it, that a link leads to, in a walk of only some
    /// folders.
    LinkLeadsTo(PathBuf),
    /// There is a link in the folders read, told once. What it leads to may change with no change
    /// in the folder that holds it.
    ALink,
}

/// A folder whose reading fails partway is not listed, so when this is dropped without `done`, it
/// takes its folder and images back out of the counts.
struct FolderCounted<'a> {
    counter: &'a ListingCounter,
    images: usize,
}

impl FolderCounted<'_> {
    fn image_found(&mut self, name: &OsStr) {
        use std::sync::atomic::Ordering::Relaxed;
        if !self.counter.shown.hold_name(Path::new(name)) {
            return;
        }
        self.images += 1;
        self.counter.counts.images.fetch_add(1, Relaxed);
    }

    /// Its drop does not take them back. It holds nothing that must be let go.
    fn done(self) {
        std::mem::forget(self);
    }
}

impl Drop for FolderCounted<'_> {
    fn drop(&mut self) {
        use std::sync::atomic::Ordering::Relaxed;
        self.counter.counts.folders.fetch_sub(1, Relaxed);
        self.counter.counts.images.fetch_sub(self.images, Relaxed);
    }
}

/// Tells which images of a folder on a slow share to show while it is still being read.
struct EarlyNames {
    given: usize,
    last: std::time::Instant,
}

impl EarlyNames {
    fn new() -> Self {
        EarlyNames {
            given: 0,
            last: std::time::Instant::now(),
        }
    }

    /// Those of `images` not given before, a few times a second. A folder read faster gives none.
    /// With `is_all` the rest of one that gave some.
    fn next(&mut self, images: &[ListedName], is_all: bool) -> Option<Vec<ListedName>> {
        let is_time = match is_all {
            true => self.given > 0,
            false => images.len() >= self.given + 16 && self.last.elapsed() >= EARLY_NAMES_EVERY,
        };
        if !is_time {
            return None;
        }
        let new = images[self.given..].to_vec();
        (self.given, self.last) = (images.len(), std::time::Instant::now());
        Some(new)
    }
}

/// The images of a tree in the order they came, each told once.
struct ImagesFound<Part> {
    images: Vec<ListedName>,
    /// The names that came of each folder not told whole yet. Those of a folder whose reading
    /// failed stay in the list, as those of a folder left out do.
    early: HashMap<PathBuf, HashSet<OsString>>,
    /// The folders that the walk read itself through a link. A reader may read the same one by its
    /// own name, and what it gives is then told already.
    through_links: HashSet<PathBuf>,
    part: Part,
}

impl<Part: FnMut(&TreeSoFar)> ImagesFound<Part> {
    fn new(part: Part) -> Self {
        ImagesFound {
            images: Vec::new(),
            early: HashMap::new(),
            through_links: HashSet::new(),
            part,
        }
    }

    fn early(&mut self, folder: &Path, names: Vec<ListedName>) {
        let first = self.images.len();
        let came = names.iter().map(|(name, _)| name.clone());
        match self.early.get_mut(folder) {
            Some(before) => before.extend(came),
            None => drop(self.early.insert(folder.to_path_buf(), came.collect())),
        }
        self.images.extend(in_folder(folder, names));
        (self.part)(&TreeSoFar {
            images: &self.images,
            first,
            folder: None,
        });
    }

    fn whole(
        &mut self,
        files: Vec<ListedName>,
        (folder, dirs, is_through_link): (&Path, &[PathBuf], bool),
        unseen: Option<&[OsString]>,
        types: Types,
    ) {
        if is_through_link {
            self.through_links.insert(folder.to_path_buf());
        }
        let first = self.images.len();
        let early = self.early.remove(folder).unwrap_or_default();
        let mut own = Vec::new();
        if early.is_empty() {
            self.images.extend(in_folder(folder, files));
        } else {
            let new = files.iter().filter(|(name, _)| !early.contains(name));
            self.images
                .extend(in_folder(folder, new.cloned().collect()));
            own.extend(in_folder(folder, files));
        }
        let images = match own.is_empty() {
            true => &self.images[first..],
            false => &own,
        };
        (self.part)(&TreeSoFar {
            images: &self.images,
            first,
            folder: Some(FolderReadWhole {
                images,
                folder,
                dirs,
                unseen,
                types,
            }),
        });
    }
}

/// The folders of a tree that were read alone, and those directly in them that were still what a
/// listing before read, all relative to the tree.
#[derive(Default)]
pub(crate) struct ReadAlone {
    pub(crate) read: HashSet<PathBuf>,
    pub(crate) still_as_read: HashSet<PathBuf>,
}

impl ReadAlone {
    /// Whether `folder`, or a folder on its way, lies in a folder read that no longer holds the one
    /// that was there before: it is gone, or another folder or a link has its name.
    fn no_longer_holds(&self, folder: &Path) -> bool {
        folder.ancestors().any(|step| {
            step.parent().is_some_and(|above| self.read.contains(above))
                && !self.read.contains(step)
                && !self.still_as_read.contains(step)
        })
    }

    /// Whether what was known of the images in `folder` holds no more: it was read again, or is no
    /// longer in the tree.
    pub(crate) fn replaces(&self, folder: &Path) -> bool {
        self.read.contains(folder) || self.no_longer_holds(folder)
    }
}

/// `*` is the old name without extension, a run of `#` the number `n` with that many digits; the
/// old extension is kept. As bytes: an old name that is not UTF-8 (Latin-1 from an old camera)
/// keeps its letters.
pub fn pattern_name(pattern: &str, old: &Path, n: usize) -> OsString {
    let (mut out, mut chars) = (OsString::new(), pattern.chars().peekable());
    while let Some(c) = chars.next() {
        match c {
            '*' => out.push(old.file_stem().unwrap_or_default()),
            '#' => {
                let mut width = 1;
                while chars.next_if_eq(&'#').is_some() {
                    width += 1;
                }
                out.push(format!("{n:0width$}"));
            }
            c => out.push(c.encode_utf8(&mut [0; 4])),
        }
    }
    if let Some(ext) = old.extension() {
        out.push(".");
        out.push(ext);
    }
    out
}

/// An image, a RAW file or a video, of the `types` on.
pub fn is_listed(path: &Path, types: Types) -> bool {
    (types.hidden || !is_hidden(path)) && is_listed_type(path, types)
}

/// Why `name` cannot be the new name of a file, a folder or a collection. One that starts with a
/// dot is refused unless `hidden_shown`, because the file would vanish from the list.
pub fn refused_name(name: &str, hidden_shown: bool) -> Option<Failure> {
    if name.is_empty() || name.contains('/') || name == "." || name == ".." {
        return Some(
            crate::tf!(
                "Not a valid name: \"{text}\"",
                text = crate::support::format::escaped_name(name)
            )
            .into(),
        );
    }
    (name.starts_with('.') && !hidden_shown).then(|| {
        Failure::from(crate::tf!(
            "{text} starts with a dot and would be hidden: choose another name",
            text = crate::support::format::escaped_name(name)
        ))
    })
}

fn is_listed_type(path: &Path, types: Types) -> bool {
    (types.images
        && (built_in_image(path) || crate::images::added_formats::for_path(path).is_some()))
        || (types.raw && has_ext(path, RAW_EXTS))
        || (types.videos && is_video(path))
}

fn built_in_image(path: &Path) -> bool {
    IMAGE_EXTS.iter().any(|exts| has_ext(path, exts))
}

/// Of every file that a listing holds, those of the added formats with their dot.
pub(crate) fn listed_endings() -> Vec<&'static str> {
    let built_in = IMAGE_EXTS.into_iter().chain([RAW_EXTS, VIDEO_EXTS]);
    (built_in.flatten().copied())
        .chain(crate::images::added_formats::endings())
        .collect()
}

/// An added format is not asked.
pub fn built_in_format(path: &Path) -> bool {
    built_in_image(path) || has_ext(path, RAW_EXTS) || is_video(path)
}

/// `dir` and every folder below it, one at a time. A folder reached again through a link or a bind
/// mount is read once. A link is followed only when the folder it leads to is inside `dir`'s real
/// path: a downloaded folder with `pics -> ~/Pictures` or `root -> /` would else list the user's
/// own photos or the whole disk, for Select All and Delete to act on.
/// After an error for `dir` itself it stops, and after one for a folder below it goes on, so a
/// damaged or locked subfolder costs only its own images. A folder below `dir` that is gone is
/// walked as empty.
pub fn walk(dir: &Path, types: Types) -> impl Iterator<Item = Result<WalkedFolder, Unread>> {
    walk_by(
        dir,
        types,
        crate::files::base::identity::disk_identity,
        |p| std::fs::canonicalize(p),
        list_folder,
    )
}

/// As `walk`, with `disk_identity`, `canonical` (a link's real path) and `list` given, so that a
/// test can stand in for the disk.
pub(crate) fn walk_by<Id, Real, List>(
    dir: &Path,
    types: Types,
    disk_identity: Id,
    canonical: Real,
    list: List,
) -> impl Iterator<Item = Result<WalkedFolder, Unread>> + use<Id, Real, List>
where
    Id: Fn(&Path) -> Option<DiskIdentity>,
    Real: Fn(&Path) -> std::io::Result<PathBuf>,
    List: Fn(&Path, Types) -> std::io::Result<(Vec<PathBuf>, Vec<ListedName>)>,
{
    let nothing_known = |_: &Path| false;
    walk_by_from(
        (dir, None),
        types,
        (disk_identity, canonical),
        list,
        nothing_known,
        |_| {},
        |folder, _| (folder, None),
    )
}

/// As `walk_by`, or with `starts` only those folders, paths relative to `dir`, each above those
/// below it. Each start is read alone: the walk goes on only into the folders in it that are not
/// what they were (`is_still_as_read`), and follows no link, as the walk of the whole tree reads
/// what it leads to by its own name. The names are relative to `dir` as in a walk of the whole
/// tree. `passed_over` gets what the walk came to and did not read. `read_ahead` is asked for each
/// folder, with the folders that come next last, all relative to `dir`. It gives the folder to take
/// now, that one or one of the next (`ReadAhead::take`), and what was read of it already.
fn walk_by_from<Id, Real, List, Still, Passed, Ahead>(
    (dir, starts): (&Path, Option<&[PathBuf]>),
    types: Types,
    (disk_identity, canonical): (Id, Real),
    list: List,
    mut is_still_as_read: Still,
    mut passed_over: Passed,
    mut read_ahead: Ahead,
) -> impl Iterator<Item = Result<WalkedFolder, Unread>> + use<Id, Real, List, Still, Passed, Ahead>
where
    Id: Fn(&Path) -> Option<DiskIdentity>,
    Real: Fn(&Path) -> std::io::Result<PathBuf>,
    List: Fn(&Path, Types) -> std::io::Result<(Vec<PathBuf>, Vec<ListedName>)>,
    Still: FnMut(&Path) -> bool,
    Passed: FnMut(PassedOver),
    Ahead: FnMut(PathBuf, &mut Vec<PathBuf>) -> (PathBuf, Option<FolderReadAhead>),
{
    let only_some = starts.is_some();
    let starts = starts.map_or_else(|| vec![PathBuf::new()], <[PathBuf]>::to_vec);
    let mut starts = starts.into_iter();
    let dir = dir.to_path_buf();
    // The folders found below the start read last. Last in, first out: pushed backwards, they are
    // read in name order.
    let mut todo: Vec<PathBuf> = Vec::new();
    let mut failed = false;
    // With the name in the tree it was read by.
    let mut seen: HashMap<DiskIdentity, PathBuf> = HashMap::new();
    let folder_id = move |full: &Path, known: Option<DiskIdentity>| {
        (known.or_else(|| disk_identity(full))).unwrap_or_else(|| Err(real_dir(full)))
    };
    let real = real_dir(&dir);
    std::iter::from_fn(move || {
        loop {
            if failed {
                return None;
            }
            let (rel, is_start) = match todo.pop() {
                Some(rel) => (rel, false),
                None => (starts.next()?, true),
            };
            let (mut rel, ahead) = read_ahead(rel, &mut todo);
            let full = dir.join(&rel);
            let is_top = rel.as_os_str().is_empty();
            // A followed link's folder is named by its real path in the tree, so every file has one
            // name, by which marks and stars are kept. A folder that could not be looked at may be
            // a link, so its real path is worked out too. A top folder without one is told as one
            // that cannot be read.
            let look = || crate::files::file_io::is_link(&full);
            let link = ahead.as_ref().map_or_else(look, |_| Ok(false));
            if *link.as_ref().unwrap_or(&true) {
                match canonical(&full) {
                    Err(e) if is_top => {
                        failed = true;
                        return Some(Err((full, e)));
                    }
                    // A subfolder read again that is a link now and leads nowhere is told, as one
                    // that cannot be read.
                    Err(e) if is_start => return Some(Err((full, e))),
                    // So is a folder whose look failed, as on a share that failed for a moment.
                    Err(e) if link.is_err() && e.kind() != std::io::ErrorKind::NotFound => {
                        return Some(Err((full, e)));
                    }
                    // A link from a folder read again is left out: followed, a link to the top
                    // reads the whole tree again, and adds its folders to the watched ones at every
                    // change.
                    real_path => match inside(real_path, &real) {
                        Some(real_rel) if !only_some || is_top => rel = real_rel,
                        Some(real_rel) => {
                            passed_over(PassedOver::LinkLeadsTo(real_rel));
                            continue;
                        }
                        None => continue,
                    },
                }
            }
            match seen.entry(folder_id(
                &full,
                ahead.as_ref().and_then(|a| a.identity.clone()),
            )) {
                Entry::Occupied(read) => {
                    if *read.get() != rel {
                        passed_over(PassedOver::SecondName);
                    }
                    continue;
                }
                Entry::Vacant(new) => drop(new.insert(rel.clone())),
            }
            // Taken before the folder is read, so the watcher sees a file made while it is read,
            // which the read may have missed.
            let read_now = || {
                let state = FolderState::of(&full, crate::files::file_io::look_through);
                (state, list(&full, types))
            };
            let (state, listed) = ahead.map_or_else(read_now, |a| (a.state, a.listed));
            let (dirs, files) = match listed {
                Ok(listed) => listed,
                Err(e) if !is_top && e.kind() == std::io::ErrorKind::NotFound => Default::default(),
                // Named by its path in the tree, so the window can tell whether the list shown
                // holds files of it.
                Err(e) => {
                    failed = is_top;
                    let at = if is_top { full } else { dir.join(&rel) };
                    return Some(Err((at, e)));
                }
            };
            for folder in dirs.iter().rev() {
                let Some(name) = folder.file_name() else {
                    continue;
                };
                let below = rel.join(name);
                if only_some && is_still_as_read(folder) {
                    passed_over(PassedOver::StillAsRead(below));
                } else {
                    todo.push(below);
                }
            }
            return Some(Ok((rel, dirs, files, state)));
        }
    })
}

/// Whether `changed`, in seconds and nanoseconds, is `tick` or more before `now`. One after `now`,
/// as the clock of a server gives, is not.
fn is_past(
    (secs, nanos): (i64, i64),
    now: std::time::SystemTime,
    tick: std::time::Duration,
) -> bool {
    let (Ok(secs), Ok(nanos)) = (u64::try_from(secs), u32::try_from(nanos)) else {
        return true; // before 1970
    };
    let changed = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::new(secs, nanos);
    (now.duration_since(changed)).is_ok_and(|ago| ago >= tick)
}

/// The reading of a share that nobody waits for then waits a moment.
/// `external::start_users_program` calls it.
pub(crate) fn program_started() {
    #[cfg(test)]
    PROGRAMS_STARTED.set(PROGRAMS_STARTED.get() + 1);
    *crate::support::threads::lock_even_if_poisoned(&PROGRAM_STARTED_AT) =
        Some(std::time::Instant::now());
}

/// In the last `PROGRAM_STARTS_FOR` before `now`.
fn is_starting(started: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    started.is_some_and(|at| now.saturating_duration_since(at) < PROGRAM_STARTS_FOR)
}

/// It may still be reading the start of its file.
pub(crate) fn a_program_is_starting() -> bool {
    let started = *crate::support::threads::lock_even_if_poisoned(&PROGRAM_STARTED_AT);
    is_starting(started, std::time::Instant::now())
}

fn set_awaited(awaited: &mut Vec<AwaitedSince>, paths: Vec<PathBuf>) {
    if paths.is_empty() && awaited.is_empty() {
        return;
    }
    let now = std::time::Instant::now();
    let since = |path: &PathBuf| (awaited.iter()).find(|(p, _)| p == path).map(|(_, t)| *t);
    *awaited = (paths.into_iter())
        .map(|path| (since(&path).unwrap_or(now), path))
        .map(|(began, path)| (path, began))
        .collect();
}

/// Whether the wait for any of them began less than `at_most` before `now`.
fn is_any_awaited_at(
    awaited: &[AwaitedSince],
    now: std::time::Instant,
    at_most: std::time::Duration,
) -> bool {
    (awaited.iter()).any(|(_, since)| now.saturating_duration_since(*since) < at_most)
}

/// Waits while a program started on a file may still be reading its start, or while the window
/// waits for an image other than `except`, for at most `at_most`, or until `stop` is set.
fn wait_for_reads_that_go_first(
    stop: &std::sync::atomic::AtomicBool,
    awaited: &ImagesAwaited,
    except: Option<&Path>,
    at_most: std::time::Duration,
) {
    let began = std::time::Instant::now();
    let awaited = || {
        let now = std::time::Instant::now();
        now.duration_since(began) < at_most && awaited.holds_the_walk_at(now, except)
    };
    while (a_program_is_starting() || awaited()) && !stop.load(std::sync::atomic::Ordering::Relaxed)
    {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Where each look at a file is a round trip over the network. With `with_subfolders`, also whether
/// a share is mounted in a folder below `dir`, such as a NAS at ~/Pictures/nas. That is one read of
/// the mount table. A mount whose type cannot be read counts as none.
// shortcut: a share mounted in a hidden folder, which the walk leaves out, counts too; look at the
// folders the walk reads if that leaves a tree's sizes uncounted for nothing.
pub(crate) fn is_on_a_share(dir: &Path, with_subfolders: bool) -> bool {
    use crate::files::base::mount_table::is_network;
    // The mount table's own type is enough. For a disk through FUSE the file system is read from
    // udev as well, and no disk is a share.
    crate::files::base::mounts::mounted_type_or_test(dir).is_some_and(|kind| is_network(&kind))
        || (with_subfolders
            && (crate::files::base::mounts::mounted_types_below_or_test(dir).iter())
                .any(|kind| is_network(kind)))
}

/// The mount, or the share on gvfs, that holds `path`, asked once for each folder in each
/// `SHARES_ASKED_FOR` in this thread. An empty path when the mount table cannot be read, so that
/// all such work shares one turn.
pub(crate) fn mount_point(path: &Path) -> PathBuf {
    asked_in_this_thread(&MOUNTS_ASKED, path, || {
        crate::files::base::mounts::mount_point_of_or_test(path).unwrap_or_default()
    })
}

/// What `ask` answers about the folder of `path`, kept in `asked` for `SHARES_ASKED_FOR` from the
/// first answer there. Each job of a pool of workers would otherwise read the mount table again.
fn asked_in_this_thread<T: Clone>(
    asked: &'static std::thread::LocalKey<AskedInThisThread<T>>,
    path: &Path,
    ask: impl FnOnce() -> T,
) -> T {
    let folder = path.parent().unwrap_or(path);
    asked.with_borrow_mut(|(since, answers)| {
        let now = std::time::Instant::now();
        if since.is_none_or(|at| now.saturating_duration_since(at) >= SHARES_ASKED_FOR) {
            answers.clear();
            *since = Some(now);
        }
        if let Some(answer) = answers.get(folder) {
            return answer.clone();
        }
        let answer = ask();
        answers.insert(folder.to_path_buf(), answer.clone());
        answer
    })
}

/// The path relative to the tree at `top` of the folder a link leads to. `None` when the walk does
/// not follow it: the folder is outside, or its real path cannot be worked out. Made absolute
/// instead, as `real_dir` does, it would always lie inside, and a chain of short links to a folder
/// with too long a real path would lead anywhere.
fn inside(real: std::io::Result<PathBuf>, top: &Path) -> Option<PathBuf> {
    Some(real.ok()?.strip_prefix(top).ok()?.to_path_buf())
}

/// As `walk_tree`, with the images in name order. The tests read a tree with this.
#[cfg(test)]
pub fn list_tree(
    dir: &Path,
    types: Types,
    stop: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    awaited: &ImagesAwaited,
    top: impl FnOnce(&[PathBuf]),
    part: impl FnMut(&TreeSoFar),
) -> Result<ListedTree, Unread> {
    let (counted, _) = ListingCounter::new(types);
    walk_tree((dir, None, None), types, stop, awaited, &counted, top, part).map(
        |((own, mut out, read, left_out), _)| {
            // In name order, as list_folder gives a single folder; sort_by_names builds on that.
            out.sort_unstable();
            (own, out, read, left_out)
        },
    )
}

/// Reads the tree at `dir`, its images by paths relative to it, in the order the walk found them:
/// the listing keeps what it looked at of each image by its place in that order. `top` gets `dir`'s
/// own folders as soon as they are read, and `part` what is found so far. It ends when `stop` is
/// set, and on a share waits between folders while the window waits for an image. With `starts` it
/// reads only those folders, and the folders in them that are not what `known` says they were
/// (`walk_by_from`). An error when `dir` itself could not be read. Returns with the tree what the
/// walk passed over. A folder that is still what was `saved` of it is not read (`SavedFolders`). On
/// a share that may serve several readers, the folders that come next are read ahead
/// (`read_ahead::readers_on`), and one that is read goes before one that is still being read. Which
/// name a folder with two gets may then differ from one walk to the next.
pub fn walk_tree(
    (dir, some, saved): (&Path, Option<SomeOfATree>, Option<&SavedFolders>),
    types: Types,
    stop: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    awaited: &ImagesAwaited,
    counted: &ListingCounter,
    top: impl FnOnce(&[PathBuf]),
    part: impl FnMut(&TreeSoFar),
) -> Result<(ListedTree, Vec<PassedOver>), Unread> {
    use std::sync::atomic::Ordering::Relaxed;
    // A folder with a mount below the tree may have two names, and the images of the second are
    // not listed. Some folders read again give their names only once each is read whole.
    let gives_early = some.is_none()
        && is_on_a_share(dir, true)
        && crate::files::base::mounts::mounts_below_or_test(dir).is_empty();
    let readers = match some {
        Some(_) => 1,
        None => {
            read_ahead::readers_on(crate::files::base::mounts::mounted_type_or_test(dir).as_deref())
        }
    };
    let has_link = std::sync::atomic::AtomicBool::new(false);
    let read = |rel: &Path, ahead: &read_ahead::ReadAhead<_, _>| {
        let folder = &dir.join(rel);
        let gives_way = || {
            a_program_is_starting() || awaited.holds_the_walk_at(std::time::Instant::now(), None)
        };
        let gave_way = gives_way();
        let gate = ReadsFirst::new(stop.clone(), awaited.clone(), true);
        let mut gate = gate.between_answers();
        gate.before_a_look(folder);
        // The walk works out itself where a link leads.
        let is_folder = || matches!(crate::files::file_io::is_link(folder), Ok(false));
        let what = (!stop.load(Relaxed) && is_folder()).then(|| {
            let identity = crate::files::base::identity::disk_identity(folder);
            let looked_at = std::time::SystemTime::now();
            let state = FolderState::of(folder, crate::files::file_io::look_through);
            let saved = saved.zip(state.settled_times(looked_at));
            let mut early = gives_early.then(EarlyNames::new);
            let so_far = &mut |images: &[ListedName], is_all: bool| {
                goes_on(stop)?;
                gate.before_a_look(folder);
                if let Some(names) = early.as_mut().and_then(|e| e.next(images, is_all)) {
                    ahead.give_early((rel.to_path_buf(), names));
                }
                Ok(())
            };
            let (listed, unseen) = list_unless_saved(folder, types, so_far, &has_link, None, saved);
            FolderReadAhead {
                identity,
                state,
                listed,
                unseen,
            }
        });
        let listed = what.as_ref().and_then(|read| read.listed.as_ref().ok());
        read_ahead::Read {
            names: listed.map_or(0, |(folders, files)| folders.len() + files.len()),
            what,
            gave_way: gave_way || gives_way() || gate.gave_way,
        }
    };
    read_ahead::with_readers(readers, read, |ahead| {
        let told = (awaited, counted, &has_link, gives_early);
        walk_tree_with((dir, some, saved), types, stop, told, top, part, ahead)
    })
}

/// As `walk_tree`, in one thread, with the folders that `ahead` has read.
fn walk_tree_with(
    (dir, some, saved): (&Path, Option<SomeOfATree>, Option<&SavedFolders>),
    types: Types,
    stop: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    (awaited, counted, has_link, gives_early): (
        &ImagesAwaited,
        &ListingCounter,
        &std::sync::atomic::AtomicBool,
        bool,
    ),
    top: impl FnOnce(&[PathBuf]),
    part: impl FnMut(&TreeSoFar),
    ahead: &read_ahead::ReadAhead<FolderReadAhead, (PathBuf, Vec<ListedName>)>,
) -> Result<(ListedTree, Vec<PassedOver>), Unread> {
    use std::sync::atomic::Ordering::Relaxed;
    let (mut own, mut top) = (Vec::new(), Some(top));
    let found = std::cell::RefCell::new(ImagesFound::new(part));
    let (mut read, mut left_out) = (Vec::new(), Vec::new());
    let on_a_share = is_on_a_share(dir, true);
    // For the looks at the entries of a folder.
    let gate = ReadsFirst::new(stop.clone(), awaited.clone(), on_a_share);
    let gate = std::cell::RefCell::new(gate.between_answers());
    let passed = std::cell::RefCell::new(Vec::new());
    // Whether the folder walked last was read ahead, and so is not counted yet.
    let was_ahead = std::cell::Cell::new(false);
    // Of the folder walked last.
    let unseen = std::cell::RefCell::new(Vec::new());
    // The folder that the walk has come to, or `None` for one reached through a link, whose images
    // have other names than the link's.
    let named = std::cell::RefCell::new(None::<PathBuf>);
    let list = |folder: &Path, types: Types| {
        let named = named.borrow();
        let mut early = EarlyNames::new();
        let so_far = &mut |images: &[ListedName], is_all: bool| {
            goes_on(stop)?;
            gate.borrow_mut().before_a_look(folder);
            if let Some(rel) = named.as_ref().filter(|_| gives_early)
                && let Some(names) = early.next(images, is_all)
            {
                found.borrow_mut().early(rel, names);
            }
            Ok(())
        };
        let saved = saved.and_then(|saved| saved.with_times_of(folder));
        let (listed, not_seen) =
            list_unless_saved(folder, types, so_far, has_link, Some(counted), saved);
        gate.borrow_mut().answer_came();
        unseen.replace(not_seen);
        listed
    };
    let canonical = |p: &Path| {
        named.replace(None);
        std::fs::canonicalize(p)
    };
    let is_still_as_read = still_as_read(some.map_or(&[], |(_, known)| known), &gate);
    let walked = walk_by_from(
        (dir, some.map(|(starts, _)| starts)),
        types,
        (crate::files::base::identity::disk_identity, canonical),
        list,
        is_still_as_read,
        |folder| passed.borrow_mut().push(folder),
        |folder, todo| {
            let (folder, mut read) = ahead.take(folder, todo, |(rel, names)| {
                let mut found = found.borrow_mut();
                if !found.through_links.contains(&rel) {
                    counted.images_read_ahead(&names);
                    found.early(&rel, names);
                }
            });
            named.replace(Some(folder.clone()));
            was_ahead.set(read.is_some());
            if let Some(read) = &mut read {
                unseen.replace(std::mem::take(&mut read.unseen));
            }
            (folder, read)
        },
    );
    for walked in walked.take_while(|_| !stop.load(Relaxed)) {
        let (rel, dirs, files, state) = match walked {
            Ok(walked) => walked,
            // The walk stops after an error for `dir`, so that one is the only error that comes
            // before `dir` itself was read.
            Err(unread) if unread.0 == dir => return Err(unread),
            // The folder is not watched. On cifs a folder without access answers a new time at each
            // look, and the tree would be read from the start for ever (#382). A change of its name
            // or a removal changes its parent, which is watched.
            Err(unread) => {
                left_out.push(unread);
                continue;
            }
        };
        let unseen = keep_unseen(&dir.join(&rel), unseen.take(), &mut left_out);
        // One that was gone is not counted, as `list_folder_after` counts none either.
        // A look at it may have failed before its read worked.
        let was_there = state != FolderState::default() || !(dirs.is_empty() && files.is_empty());
        let is_link = named.borrow().is_none();
        let mut found = found.borrow_mut();
        let how = (was_ahead.get() && was_there, is_link);
        counted.folder_told(&files, found.early.get(&*rel), how);
        read.push((dir.join(&rel), state));
        let is_top = rel.as_os_str().is_empty();
        if is_top && let Some(top) = top.take() {
            top(&dirs);
        }
        // Before the folder's part, whose looks at each new image wait on their own.
        if on_a_share {
            wait_for_reads_that_go_first(stop, awaited, None, WALK_WAITS_FOR_IMAGES_AT_MOST);
        }
        found.whole(files, (&rel, &dirs, is_link), unseen.as_deref(), types);
        if is_top {
            own = dirs;
        }
    }
    let mut passed = passed.into_inner();
    if has_link.load(Relaxed) {
        passed.push(PassedOver::ALink);
    }
    Ok(((own, found.into_inner().images, read, left_out), passed))
}

/// Tells whether a folder is what `known` says it was, looked at after the wait at `gate`.
fn still_as_read<'a>(
    known: &'a [FolderRead],
    gate: &'a std::cell::RefCell<ReadsFirst>,
) -> impl FnMut(&Path) -> bool + use<'a> {
    let known: HashMap<&Path, &FolderState> =
        (known.iter().map(|(path, state)| (path.as_path(), state))).collect();
    // Asked once for each device in the walk.
    let mut keeps_inodes: HashMap<u64, bool> = HashMap::new();
    move |folder: &Path| {
        let Some(was) = known.get(folder) else {
            return false;
        };
        gate.borrow_mut().before_a_look(folder);
        // Not through a link, which is no folder read.
        let now = FolderState::of(folder, crate::files::file_io::look_at);
        gate.borrow_mut().answer_came();
        now.is_still(was)
            && now.who.is_some_and(|((device, _), _)| {
                *(keeps_inodes.entry(device))
                    .or_insert_with(|| crate::files::file_io::mount_keeps_inodes(folder))
            })
    }
}

/// An error once another listing has taken this one's place, which ends the reading of a folder
/// that may have a hundred thousand names to go.
fn goes_on(stop: &std::sync::atomic::AtomicBool) -> std::io::Result<()> {
    match stop.load(std::sync::atomic::Ordering::Relaxed) {
        true => Err(std::io::ErrorKind::Interrupted.into()),
        false => Ok(()),
    }
}

/// By their paths relative to the tree.
fn in_folder(folder: &Path, files: Vec<ListedName>) -> impl Iterator<Item = ListedName> {
    (files.into_iter()).map(move |(f, id)| (folder.join(f).into_os_string(), id))
}

/// Adds an entry that could not be looked at to `unseen`, up to one more than `keep_unseen` keeps.
fn keep_some(unseen: &mut Vec<UnseenEntry>, found: EntryFound) {
    if unseen.len() <= MOST_UNSEEN_KEPT {
        unseen.extend(found.unseen());
    }
}

/// Adds to `left_out` what could not be looked at in the folder `dir`: each entry, or the folder
/// once when they are more than `MOST_UNSEEN_KEPT`, as on a share that gives no entry's type and
/// dropped. Returns their names, or `None` when they were too many.
fn keep_unseen(
    dir: &Path,
    unseen: Vec<UnseenEntry>,
    left_out: &mut Vec<Unread>,
) -> Option<Vec<OsString>> {
    if unseen.len() > MOST_UNSEEN_KEPT {
        left_out.extend((unseen.into_iter().next()).map(|(_, e)| (dir.to_path_buf(), e)));
        return None;
    }
    let keep = |(name, e): UnseenEntry| {
        left_out.push((dir.join(&name), e));
        name
    };
    Some(unseen.into_iter().map(keep).collect())
}

/// Lists a folder for the walk, with what could not be looked at in it, and notes in `has_link` an
/// entry that is a link or may be one.
fn list_for_walk(
    folder: &Path,
    types: Types,
    so_far: &mut SoFar,
    has_link: &std::sync::atomic::AtomicBool,
    counted: Option<&ListingCounter>,
) -> (FolderListed, Vec<UnseenEntry>) {
    let mut unseen = Vec::new();
    let found = &mut |found: EntryFound| {
        has_link.store(true, std::sync::atomic::Ordering::Relaxed);
        keep_some(&mut unseen, found);
    };
    let listed = list_folder_after(folder, types, so_far, found, counted);
    (listed, unseen)
}

/// As `list_for_walk`, or what was `saved` of the folder when it still has the times it had then. A
/// folder read whole is saved. One with a link in it never is, as what the link leads to may change
/// with no change in the folder.
fn list_unless_saved(
    folder: &Path,
    types: Types,
    so_far: &mut SoFar,
    has_link: &std::sync::atomic::AtomicBool,
    counted: Option<&ListingCounter>,
    saved: Option<(&SavedFolders, FolderTimes)>,
) -> (FolderListed, Vec<UnseenEntry>) {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    if let Some((dirs, images)) = saved.and_then(|(saved, times)| saved.recall(folder, times)) {
        if let Some(mut folder) = counted.map(ListingCounter::folder_opened) {
            images.iter().for_each(|(name, _)| folder.image_found(name));
            folder.done();
        }
        return (Ok((dirs, images)), Vec::new());
    }
    let holds_link = AtomicBool::new(false);
    let (listed, unseen) = list_for_walk(folder, types, so_far, &holds_link, counted);
    if holds_link.load(Relaxed) {
        has_link.store(true, Relaxed);
    } else if let (Ok((dirs, images)), Some((saved, times))) = (&listed, saved) {
        saved.keep(folder, times, (dirs, images));
    }
    (listed, unseen)
}

/// The form Glimt keeps and compares files by: its folder's real path with its own name. The file's
/// own link is not followed, because the list shows a link under its own name.
pub fn real_path(path: &Path) -> PathBuf {
    let name = path.file_name();
    match (path.parent().filter(|p| !p.as_os_str().is_empty()), name) {
        (parent, Some(name)) => real_dir(parent.unwrap_or(Path::new("."))).join(name),
        (_, None) => real_dir(path),
    }
}

/// Whether a listing found a link to a file in `folder`. Its thumbnails are then never set aside,
/// because the folder's name does not tell where a link leads.
pub fn holds_links(folder: &Path) -> bool {
    lock_even_if_poisoned(&FOLDERS_WITH_LINKS).contains(folder)
}

/// (is a file, is a folder), from the entry's own type (no `stat`), a link as what it points to.
/// Only files are images: a pipe or a link to /dev/zero named a.jpg would block or fill memory when
/// read.
pub fn kind(entry: &std::fs::DirEntry) -> (bool, bool) {
    let (file, folder, _) = kind_and_found(entry);
    (file, folder)
}

/// As `kind`, and what else the listing of a folder is told of the entry.
fn kind_and_found(entry: &std::fs::DirEntry) -> (bool, bool, Option<EntryFound>) {
    use crate::files::file_io::{Look, look_through};
    // One that the user may not look at stays so, and counts as a link, as it may be one.
    let unseen = |e: std::io::Error| match crate::files::file_io::names_no_file(&e)
        || e.kind() == std::io::ErrorKind::PermissionDenied
    {
        true => EntryFound::ALink,
        false => EntryFound::Unseen((entry.file_name(), e)),
    };
    match crate::files::file_io::entry_kind(entry) {
        // A link that cannot be followed is neither, so it is not read as an image or folder.
        Look::There(kind, _) if kind.is_symlink() => {
            let path = entry.path();
            let leads_to = match look_through(&path) {
                Look::There(meta, _) => meta,
                Look::Gone(_) => return (false, false, Some(EntryFound::ALink)),
                Look::CannotTell(e, _) => return (false, false, Some(unseen(e))),
            };
            if leads_to.is_file()
                && let Some(folder) = path.parent()
            {
                lock_even_if_poisoned(&FOLDERS_WITH_LINKS).insert(folder.to_owned());
            }
            let link = Some(EntryFound::ALink);
            (leads_to.is_file(), leads_to.is_dir(), link)
        }
        Look::There(kind, _) => (kind.is_file(), kind.is_dir(), None),
        Look::Gone(_) => (false, false, None),
        Look::CannotTell(e, _) => (false, false, Some(unseen(e))),
    }
}

/// One pass over the folder: (subfolders, image file names with their identities), both sorted by
/// name. The file type and the inode come from the directory entry, so there is no `stat` per file.
/// A folder that is gone has nothing in it.
/// An error when the folder could not be opened or its reading failed partway: taken as empty, a
/// share that failed for a moment would empty the list, and the selection with it.
pub fn list_folder(dir: &Path, types: Types) -> std::io::Result<(Vec<PathBuf>, Vec<ListedName>)> {
    list_folder_after(dir, types, &mut |_, _| Ok(()), &mut |_| {}, None)
}

/// As `list_folder`, with the images counted as they are found, and what could not be looked at
/// added to `left_out`. An error once `stop` is set.
pub(crate) fn list_folder_counted(
    dir: &Path,
    types: Types,
    (counted, stop): (&ListingCounter, &std::sync::atomic::AtomicBool),
    left_out: &mut Vec<Unread>,
) -> std::io::Result<(Vec<PathBuf>, Vec<ListedName>)> {
    let mut unseen = Vec::new();
    let found = &mut |found: EntryFound| keep_some(&mut unseen, found);
    let listed = list_folder_after(dir, types, &mut |_, _| goes_on(stop), found, Some(counted))?;
    keep_unseen(dir, unseen, left_out);
    Ok(listed)
}

/// As `list_folder_counted`, for a folder on a share. `part` is told what is found so far, as
/// `walk_tree` tells it of a tree, and between two answers of the share the reading waits for the
/// images that the window waits for. The images come in the order they were told. A folder read so
/// fast that none was told early is not told at all, as the whole list follows at once.
pub(crate) fn list_share_folder(
    (dir, saved): (&Path, Option<&SavedFolders>),
    types: Types,
    (counted, stop): (
        &ListingCounter,
        &std::sync::Arc<std::sync::atomic::AtomicBool>,
    ),
    awaited: &ImagesAwaited,
    left_out: &mut Vec<Unread>,
    part: impl FnMut(&TreeSoFar),
) -> std::io::Result<(Vec<PathBuf>, Vec<ListedName>)> {
    let top = Path::new("");
    let (mut found, mut early) = (ImagesFound::new(part), EarlyNames::new());
    let mut gate = ReadsFirst::new(stop.clone(), awaited.clone(), true).between_answers();
    gate.before_a_look(dir);
    let saved = saved.and_then(|saved| saved.with_times_of(dir));
    let so_far = &mut |images: &[ListedName], is_all: bool| {
        goes_on(stop)?;
        gate.before_a_look(dir);
        if let Some(names) = early.next(images, is_all) {
            found.early(top, names);
        }
        Ok(())
    };
    let no_walk = &Default::default();
    let (listed, unseen) = list_unless_saved(dir, types, so_far, no_walk, Some(counted), saved);
    gate.answer_came();
    let (dirs, files) = listed?;
    let unseen = keep_unseen(dir, unseen, left_out);
    if found.images.is_empty() {
        return Ok((dirs, files));
    }
    found.whole(files, (top, &dirs, false), unseen.as_deref(), types);
    Ok((dirs, found.images))
}

/// As `list_folder`, with `so_far` called before the look at each entry and after the last. A share
/// that gives no entry's type with its names, as gvfsd-fuse does, has each one looked at on its
/// own, and the image awaited would wait behind hundreds of calls.
/// `found` is called for each entry that is a link or may be one, hidden ones too, but what could
/// not be looked at comes as one only when the listing would show its name.
fn list_folder_after(
    dir: &Path,
    types: Types,
    so_far: &mut SoFar,
    found: &mut dyn FnMut(EntryFound),
    counted: Option<&ListingCounter>,
) -> std::io::Result<(Vec<PathBuf>, Vec<ListedName>)> {
    use crate::files::base::identity::identity_of_entry;
    let (mut dirs, mut images) = (Vec::new(), Vec::new());
    let entries = match std::fs::read_dir(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((dirs, images)),
        entries => entries?,
    };
    let mut folder_counted = counted.map(ListingCounter::folder_opened);
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        #[cfg(test)]
        crate::support::test_support::wait_in_slow_folder(dir);
        so_far(&images, false)?;
        let (file, folder, what) = kind_and_found(&entry);
        match what {
            Some(EntryFound::Unseen(_))
                if !lists_folder_named(entry.file_name().as_encoded_bytes(), types) =>
            {
                found(EntryFound::ALink);
            }
            Some(what) => found(what),
            None => {}
        }
        if file && is_listed(&path, types) {
            let name = entry.file_name();
            if let Some(folder_counted) = &mut folder_counted {
                folder_counted.image_found(&name);
            }
            images.push((name, identity_of_entry(&entry)));
        } else if folder && lists_folder_named(entry.file_name().as_encoded_bytes(), types) {
            dirs.push(path);
        }
    }
    so_far(&images, true)?;
    // Byte-wise comparison of the whole path gives name order for paths in one folder, and is ~9×
    // faster than Path::cmp, which re-parses the path in every comparison.
    dirs.sort_unstable_by(|a, b| a.as_os_str().cmp(b.as_os_str()));
    images.sort_unstable(); // byte-wise on Unix
    if let Some(folder_counted) = folder_counted {
        folder_counted.done();
    }
    Ok((dirs, images))
}

/// A hidden one only while hidden files are shown. The walk of a tree reads only the folders
/// listed, and those it reaches through a link.
pub fn lists_folder_named(name: &[u8], types: Types) -> bool {
    types.hidden || !name.starts_with(b".")
}

/// Sorts in an order by the names alone, ties by the name. An order that looks at the files leaves
/// them as they are, for `Rows::sorted`.
fn sort_by_names(files: &mut [ListedName], by: Sort, ascending: bool, case: bool) {
    let name = |(f, _): &ListedName| {
        let s = f.to_string_lossy();
        if case {
            s.into_owned()
        } else {
            s.to_lowercase()
        }
    };
    match by {
        // Files are listed byte-wise, which is case-sensitive name order.
        Sort::Name if case => {}
        Sort::Name => files.sort_by_cached_key(name),
        Sort::Number => {
            // Each name made once, not twice in each of millions of comparisons.
            let mut keyed: Vec<(String, ListedName)> = (files.iter_mut())
                .map(|f| (name(f), std::mem::take(f)))
                .collect();
            // Equal numbers ("img010", "img10") in name order.
            keyed.sort_by(|a, b| natural_cmp(&a.0, &b.0).then_with(|| a.0.cmp(&b.0)));
            for (f, (_, k)) in files.iter_mut().zip(keyed) {
                *f = k;
            }
        }
        Sort::Extension => files.sort_by_cached_key(|f| {
            let n = name(f);
            let ext = n.rsplit_once('.').map_or("", |e| e.1).to_owned();
            (ext, n)
        }),
        Sort::Modified | Sort::Created | Sort::Size | Sort::ExifOriginal | Sort::ExifDigitized => {}
    }
    if !ascending {
        files.reverse();
    }
}

/// `before` in its order without the names gone, if `listed` has no name it lacks: a folder read
/// again after a sidecar was written keeps its EXIF date order instead of reading every file.
/// shortcut: a file whose date changed under the same name keeps its place until Refresh (F5), the
/// Sort menu or opening the folder again sorts it anew; read again the dates of the files whose
/// modification time changed, if users miss their new places.
pub fn kept_order(before: Vec<OsString>, listed: &[ListedName]) -> Option<Vec<ListedName>> {
    let identities: std::collections::HashMap<&OsString, Identity> =
        listed.iter().map(|(f, id)| (f, *id)).collect();
    let kept: Vec<ListedName> = (before.into_iter())
        .filter_map(|f| Some((identities.get(&f).copied()?, f)))
        .map(|(id, f)| (f, id))
        .collect();
    (kept.len() == listed.len()).then_some(kept)
}

/// Compares runs of digits by value, so "img2" comes before "img10".
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut a, mut b) = (a, b);
    loop {
        let (Some(ca), Some(cb)) = (a.chars().next(), b.chars().next()) else {
            return a.len().cmp(&b.len());
        };
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let end_a = a.find(|c: char| !c.is_ascii_digit()).unwrap_or(a.len());
            let end_b = b.find(|c: char| !c.is_ascii_digit()).unwrap_or(b.len());
            let (na, nb) = (
                a[..end_a].trim_start_matches('0'),
                b[..end_b].trim_start_matches('0'),
            );
            let ord = na.len().cmp(&nb.len()).then(na.cmp(nb));
            if ord.is_ne() {
                return ord;
            }
            (a, b) = (&a[end_a..], &b[end_b..]);
        } else {
            if ca != cb {
                return ca.cmp(&cb);
            }
            (a, b) = (&a[ca.len_utf8()..], &b[cb.len_utf8()..]);
        }
    }
}

/// A look at the file in an order that looks at the files, which only a thread may make. It is
/// private, so that every such look goes through the gate (`ReadsFirst::sort_key`).
fn sort_key(path: &Path, by: Sort) -> SortKey {
    #[cfg(test)]
    if by.looks_at_files() {
        FILES_LOOKED_AT.set(FILES_LOOKED_AT.get() + 1);
    }
    let meta = || crate::files::file_io::look_through(path).metadata().ok();
    let nanos = |t: std::io::Result<std::time::SystemTime>| {
        let since = t
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
        since.map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
    };
    match by {
        Sort::Name | Sort::Number | Sort::Extension => SortKey::Name,
        Sort::Modified => SortKey::Time(meta().map(|m| nanos(m.modified()))),
        // Not every file system records creation time; then the modification time.
        Sort::Created => {
            SortKey::Time(meta().map(|m| nanos(m.created().or_else(|_| m.modified()))))
        }
        Sort::Size => SortKey::Size(meta().map(|m| m.len())),
        Sort::ExifOriginal | Sort::ExifDigitized => {
            let date = exif::date(path, by == Sort::ExifDigitized);
            SortKey::Exif(date.is_none(), date)
        }
    }
}

/// Compares two files, each with its `sort_key` and its name, in the order `(by, ascending, case)`:
/// by their keys, then by their names as the order takes them, and then byte by byte. Descending is
/// the other way round.
pub fn in_order(
    a: (&SortKey, &OsString),
    b: (&SortKey, &OsString),
    (by, ascending, case): (Sort, bool, bool),
) -> std::cmp::Ordering {
    #[cfg(test)]
    ROWS_COMPARED.set(ROWS_COMPARED.get() + 1);
    let bytes = || a.1.as_encoded_bytes().cmp(b.1.as_encoded_bytes());
    let name = |f: &OsString| {
        let s = f.to_string_lossy();
        match case {
            true => s.into_owned(),
            false => s.to_lowercase(),
        }
    };
    let by_name = || {
        let (x, y) = (name(a.1), name(b.1));
        match by {
            Sort::Number => natural_cmp(&x, &y).then_with(|| x.cmp(&y)),
            Sort::Extension => {
                let ext = |n: &str| n.rsplit_once('.').map_or("", |e| e.1).to_owned();
                ext(&x).cmp(&ext(&y)).then_with(|| x.cmp(&y))
            }
            _ => x.cmp(&y),
        }
    };
    let order = match (by, case) {
        // Files are listed byte-wise, which is case-sensitive name order.
        (Sort::Name, true) => bytes(),
        _ => (a.0.cmp(b.0)).then_with(by_name).then_with(bytes),
    };
    match ascending {
        true => order,
        false => order.reverse(),
    }
}

/// The same in every thread of this Glimt, for `NameHashes`. Its keys are drawn at random at each
/// start, so that no one can make names that share a hash ahead of time.
pub fn name_hash(name: &[u8]) -> u64 {
    use std::hash::{BuildHasher, Hasher};
    static KEYS: std::sync::OnceLock<std::hash::RandomState> = std::sync::OnceLock::new();
    let mut hasher = KEYS.get_or_init(std::hash::RandomState::new).build_hasher();
    hasher.write(name);
    hasher.finish()
}

/// What comes before the last "/", or nothing for a name at the top.
fn folder_of(name: &[u8]) -> &[u8] {
    let last = name.iter().rposition(|&b| b == b'/');
    last.map_or(&name[..0], |at| &name[..at])
}

#[cfg(test)]
mod tests {
    use crate::support::test_support::temp_dir;
    use crate::support::threads;
    use std::ffi::{OsStr, OsString};
    use std::fs;
    use std::io;
    use std::path::PathBuf;
    use std::thread;

    /// Risk: the slideshow shows a renamed folder's images twice and tries the old names until the
    /// whole list comes. A folder read that holds every name of the list is not noted, so its part
    /// costs the window no look at the list.
    #[test]
    fn a_part_leaves_out_what_its_folders_no_longer_hold() {
        let names = |v: &[&str]| -> Vec<OsString> { v.iter().map(Into::into).collect() };
        let list = names(&["t.png", "a/1.png", "a/2.png", "b/c/3.png", "d/4.png"]);
        let hashes = super::NameHashes::of(&list).sorted();
        let found = |v: &[&str]| -> Vec<super::ListedName> {
            v.iter().map(|n| ((*n).into(), None)).collect()
        };
        let mut read = super::ReadWhole::default();
        // The top holds t.png and the folders a and d, and b is renamed to e.
        let top = found(&["t.png"]);
        let dirs = [PathBuf::from("/x/a"), "/x/d".into(), "/x/e".into()];
        let folder = |so_far, folder, dirs| super::FolderReadWhole {
            images: so_far,
            folder,
            dirs,
            unseen: Some(&[]),
            types: super::Types::NONE,
        };
        hashes.note_folder(&folder(&top, std::path::Path::new(""), &dirs), &mut read);
        // a holds 1.png only, and d all it had.
        let a = found(&["a/1.png"]);
        hashes.note_folder(&folder(&a, std::path::Path::new("a"), &[]), &mut read);
        let d = found(&["d/4.png"]);
        hashes.note_folder(&folder(&d, std::path::Path::new("d"), &[]), &mut read);
        assert!(!read.folders.contains(b"d".as_slice()), "d lost nothing");
        let gone: Vec<&OsString> = list.iter().filter(|n| read.leaves_out(n)).collect();
        assert_eq!(gone, [&list[2], &list[3]]);
        let names = ["a/1.png", "a/2.png", "b/c/3.png", "d/4.png", "t.png"];
        let by_name = (super::Sort::Name, true, true);
        let old = rows_of(found(&names), &[], by_name);
        let new = rows_of(found(&["e/c/3.png"]), &[], by_name);
        let (merged, _) = old.merged(new, &read).unwrap();
        let want = found(&["a/1.png", "d/4.png", "e/c/3.png", "t.png"]);
        assert_eq!(merged.listed_names(), want);
        // In an order by date, the keys of the names left out go with them.
        let time = |t| super::SortKey::Time(Some(t));
        let by_date = (super::Sort::Modified, true, true);
        let old = rows_of(found(&names), &[1, 2, 3, 4, 5].map(time), by_date);
        let new = rows_of(found(&["e/c/3.png"]), &[time(4)], by_date);
        let (merged, _) = old.merged(new, &read).unwrap();
        assert_eq!(merged.listed_names(), want);
        assert_eq!(keys_of(&merged), [1, 4, 4, 5].map(time));
    }

    /// Risk: the read of the folder that holds the hidden one drops its names, which then come back
    /// only with the whole list, minutes later on a share.
    #[test]
    fn a_hidden_folder_reached_through_a_link_keeps_its_names() {
        let list: Vec<OsString> = ["a.png", ".inner/c.png", "b/1.png", "sub/2.png"]
            .map(Into::into)
            .to_vec();
        let hashes = super::NameHashes::of(&list).sorted();
        let found = |v: &[&str]| -> Vec<super::ListedName> {
            v.iter().map(|n| ((*n).into(), None)).collect()
        };
        // The top holds a.png and sub, which holds the link in -> ../.inner, and b is gone.
        let top = found(&["a.png"]);
        let dirs = [PathBuf::from("/x/sub")];
        for hidden in [false, true] {
            let types = super::Types {
                hidden,
                ..super::Types::NONE
            };
            let mut read = super::ReadWhole::default();
            let folder = super::FolderReadWhole {
                images: &top,
                folder: std::path::Path::new(""),
                dirs: &dirs,
                unseen: Some(&[]),
                types,
            };
            hashes.note_folder(&folder, &mut read);
            let inner = found(&["a.png", ".inner/c.png"]);
            let through_link = super::FolderReadWhole {
                images: &inner[1..],
                folder: std::path::Path::new(".inner"),
                dirs: &[],
                unseen: Some(&[]),
                types,
            };
            hashes.note_folder(&through_link, &mut read);
            assert!(
                !read.folders.contains(b".inner".as_slice()),
                "it lost nothing"
            );
            let gone: Vec<&OsString> = list.iter().filter(|n| read.leaves_out(n)).collect();
            match hidden {
                false => assert_eq!(gone, [&list[2]], "hidden off"),
                true => assert_eq!(gone, [&list[1], &list[2]], "hidden on"),
            }
            // One that a new link leads to, which the list did not hold, stays as well.
            let new_there = OsStr::new("..new/d.png");
            assert_eq!(read.leaves_out(new_there), hidden, "a new hidden folder");
        }
    }

    #[test]
    fn the_names_listed_before_cost_eight_bytes_each() {
        let names: Vec<OsString> = (0..10_000)
            .map(|i| format!("{:02}/IMG_{i:06}.JPG", i / 1000).into())
            .collect();
        let hashes = super::NameHashes::of(&names).sorted();
        assert_eq!(
            std::mem::size_of_val(hashes.hashes.as_slice()),
            8 * names.len()
        );
        assert!(names.iter().all(|n| hashes.holds(n)));
        assert!(!hashes.holds(OsStr::new("10/IMG_010000.JPG")));
        assert!(super::NameHashes::default().is_empty() && !hashes.is_empty());
    }

    /// Risk: a video player's reads wait behind a look at each file of the tree.
    #[test]
    fn a_tree_on_a_share_waits_while_a_program_starts() {
        use super::{PROGRAM_STARTS_FOR, is_starting};
        use std::sync::atomic::AtomicBool;
        use std::time::{Duration, Instant};
        let now = Instant::now();
        assert!(is_starting(Some(now), now) && !is_starting(None, now));
        assert!(!is_starting(Some(now), now + PROGRAM_STARTS_FOR));
        let dir = temp_dir();
        for sub in ["a", "b"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
            fs::write(dir.join(sub).join("1.jpg"), "x").unwrap();
        }
        let list = || {
            let began = Instant::now();
            let types = super::Types::IMAGES;
            super::list_tree(
                &dir,
                types,
                &std::sync::Arc::new(AtomicBool::new(false)),
                &Default::default(),
                |_| {},
                |_| {},
            )
            .unwrap();
            began.elapsed()
        };
        // The program was started long enough ago that 400 ms of its time are left.
        let started = Instant::now().checked_sub(PROGRAM_STARTS_FOR - Duration::from_millis(400));
        *threads::lock_even_if_poisoned(&super::PROGRAM_STARTED_AT) = started;
        assert!(list() < Duration::from_millis(300), "a disk of its own");
        crate::files::base::mounts::test_mount(&dir, Some("fuse.gvfsd-fuse"));
        assert!(list() >= Duration::from_millis(200), "a share");
        crate::files::base::mounts::test_mount(&dir, None);
        // A share mounted in a folder of a tree on a disk of its own, such as ~/Pictures/nas.
        let started = Instant::now().checked_sub(PROGRAM_STARTS_FOR - Duration::from_millis(400));
        *threads::lock_even_if_poisoned(&super::PROGRAM_STARTED_AT) = started;
        crate::files::base::mounts::test_mount(&dir.join("b"), Some("cifs"));
        assert!(
            list() >= Duration::from_millis(200),
            "a share inside the tree"
        );
        crate::files::base::mounts::test_mount(&dir.join("b"), None);
    }

    /// An image awaited for `IMAGE_AWAITED_FOR` no longer holds the walk, so a share that stopped
    /// answering never stops it for good (#256).
    #[test]
    fn a_tree_on_a_share_waits_for_the_image_awaited() {
        use super::{IMAGE_AWAITED_FOR, ImagesAwaited};
        use std::sync::atomic::AtomicBool;
        use std::time::{Duration, Instant};
        let awaited = ImagesAwaited::default();
        let now = Instant::now();
        assert!(!awaited.holds_the_walk_at(now, None));
        awaited.set(vec!["a.jpg".into()]);
        assert!(awaited.holds_the_walk_at(Instant::now(), None));
        // An image still awaited keeps the time the window began to wait for it.
        awaited.set(vec!["a.jpg".into(), "b.jpg".into()]);
        assert!(!awaited.holds_the_walk_at(now + IMAGE_AWAITED_FOR + Duration::from_secs(1), None));
        awaited.set(Vec::new());
        assert!(!awaited.holds_the_walk_at(Instant::now(), None));
        let dir = temp_dir();
        for sub in ["a", "b"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
            fs::write(dir.join(sub).join("1.jpg"), "x").unwrap();
        }
        let list = |awaited: &ImagesAwaited| {
            let began = Instant::now();
            let types = super::Types::IMAGES;
            let stop = std::sync::Arc::new(AtomicBool::new(false));
            super::list_tree(&dir, types, &stop, awaited, |_| {}, |_| {}).unwrap();
            began.elapsed()
        };
        awaited.set(vec![dir.join("a/1.jpg")]);
        assert!(
            list(&awaited) < Duration::from_millis(300),
            "a disk of its own"
        );
        crate::files::base::mounts::test_mount(&dir, Some("cifs"));
        let decoded = awaited.clone();
        let decoded = threads::spawn_in_a_test(move || {
            thread::sleep(Duration::from_millis(400));
            decoded.set(Vec::new());
        });
        let took = list(&awaited);
        decoded.join().unwrap();
        crate::files::base::mounts::test_mount(&dir, None);
        assert!(took >= Duration::from_millis(300), "a share: {took:?}");
        assert!(
            took < Duration::from_secs(3),
            "on once the image is decoded: {took:?}"
        );
    }

    /// Runs `run` again when another test noted a program as started meanwhile, which holds each
    /// look for up to `PROGRAM_STARTS_FOR`, as it should.
    fn without_a_program_started<T>(run: impl Fn() -> T) -> T {
        let noted = || *threads::lock_even_if_poisoned(&super::PROGRAM_STARTED_AT);
        for _ in 0..5 {
            while super::a_program_is_starting() {
                thread::sleep(std::time::Duration::from_millis(20));
            }
            let before = noted();
            let result = run();
            if noted() == before {
                return result;
            }
        }
        panic!("other tests noted a program started during every run");
    }

    fn reader_of(awaited: &super::ImagesAwaited) -> super::ReadsFirst {
        super::ReadsFirst::new(Default::default(), awaited.clone(), true).between_answers()
    }

    /// Two readers of a share, one of which still waits for an answer when the other goes on. Risk:
    /// each pauses while the other keeps the server busy, and the image awaited waits for both
    /// again and again.
    #[test]
    fn readers_of_a_share_pause_together_for_the_image_awaited() {
        use std::time::{Duration, Instant};
        let (at_first, went_on, for_one_ahead) = without_a_program_started(|| {
            let awaited = super::ImagesAwaited::default();
            let (mut one, mut other) = (reader_of(&awaited), reader_of(&awaited));
            let path = std::path::Path::new("/share");
            let began = Instant::now();
            one.before_a_look(path);
            other.before_a_look(path);
            let at_first = began.elapsed();
            awaited.set_read_ahead(vec!["next.jpg".into()]);
            let went_on = thread::scope(|s| {
                let went_on = s.spawn(|| {
                    thread::sleep(Duration::from_millis(100));
                    one.before_a_look(path);
                    began.elapsed()
                });
                thread::sleep(Duration::from_millis(1500));
                other.answer_came();
                thread::sleep(Duration::from_millis(1000));
                awaited.set_read_ahead(Vec::new());
                went_on.join().unwrap()
            });
            // An image decoded ahead holds no other work.
            awaited.set_read_ahead(vec!["after.jpg".into()]);
            assert!(!awaited.holds_the_walk_at(Instant::now(), None));
            one.answer_came();
            let began = Instant::now();
            other.before_a_look(path);
            (at_first, went_on, (began.elapsed(), other.gave_way))
        });
        assert!(at_first < Duration::from_millis(500), "both at once");
        // The pause of a second was over at 1.1 s, and the answer of the other came at 1.5 s.
        assert!(went_on >= Duration::from_millis(2400), "{went_on:?}");
        assert!(for_one_ahead.0 >= Duration::from_millis(900));
        assert!(for_one_ahead.1, "the time says nothing of the share");
    }

    /// Four readers with their names in hand, without an image awaited and with one decoded ahead
    /// all the time. Risk: they wait for each other at each name, and a large tree takes minutes.
    #[test]
    fn readers_wait_for_answers_and_not_for_each_name() {
        for is_browsing in [false, true] {
            let took = without_a_program_started(|| {
                let awaited = super::ImagesAwaited::default();
                if is_browsing {
                    awaited.set_read_ahead(vec!["after.jpg".into()]);
                }
                let began = std::time::Instant::now();
                thread::scope(|s| {
                    for _ in 0..4 {
                        let mut gate = reader_of(&awaited);
                        s.spawn(move || {
                            let path = std::path::Path::new("/share");
                            (0..2_000).for_each(|_| gate.before_a_look(path));
                        });
                    }
                });
                began.elapsed()
            });
            // One wait is 20 ms, and the image holds them for five seconds.
            assert!(took < std::time::Duration::from_secs(3), "{took:?}");
        }
    }

    /// Risk: on a server that takes 6 s for an answer the readers stop waiting before the image has
    /// come, and ask for more. Or a call that never ends holds the readers of every other share.
    #[test]
    fn readers_wait_as_long_as_the_shares_pace_asks_for() {
        use std::time::{Duration, Instant};
        let secs = Duration::from_secs;
        for (took, waits, quiet) in [(0, 5, 1), (1, 5, 2), (3, 12, 6), (20, 30, 10)] {
            let came = Instant::now();
            let mut answers = super::AnswersAsked {
                last: Some((came, secs(took))),
                ..Default::default()
            };
            assert_eq!(answers.waits_for_an_image(came), secs(waits), "{took}");
            assert!(!answers.share_was_quiet_at(came + secs(quiet) - Duration::from_millis(1)));
            assert!(answers.share_was_quiet_at(came + secs(quiet)), "{took}");
            // An answer that came long ago says nothing of the share now.
            assert_eq!(answers.waits_for_an_image(came + secs(30)), secs(5));
            answers.asked.insert(1, came);
            assert!(!answers.is_idle_at(came + secs(waits - 1)), "{took}");
            assert!(answers.is_idle_at(came + secs(waits)), "{took}");
        }
        // While the user browses, a slow share has one answer to work on, and a fast one several.
        for (took, browsed, one_more) in [(6, true, false), (0, true, true), (6, false, true)] {
            let now = Instant::now();
            let mut answers = super::AnswersAsked {
                last: Some((now, secs(took))),
                browsed: browsed.then_some(now),
                ..Default::default()
            };
            let (first, second) = (answers.queue(), answers.queue());
            assert!(answers.may_ask_at(now, first));
            assert_eq!(answers.may_ask_at(now, second), one_more);
            answers.waiting.remove(&first);
            answers.asked.insert(first, now);
            assert_eq!(answers.may_ask_at(now + secs(9), second), one_more);
            assert!(answers.may_ask_at(now + secs(10), second));
        }
    }

    /// Risk: a slideshow of four panes with a delay of a second holds the walk for as long as it
    /// runs.
    #[test]
    fn a_tree_on_a_share_is_read_on_while_images_are_awaited_one_after_another() {
        use super::ImagesAwaited;
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        use std::time::{Duration, Instant};
        let dir = temp_dir();
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("1.jpg"), "x").unwrap();
        fs::write(dir.join("sub").join("2.jpg"), "x").unwrap();
        crate::files::base::mounts::test_mount(&dir, Some("cifs"));
        let (awaited, walked) = (
            ImagesAwaited::default(),
            std::sync::Arc::new(AtomicBool::new(false)),
        );
        // A new image is awaited every 50 ms, for 8 s at most. The first one is awaited before the
        // walk begins, however late the thread starts.
        awaited.set(vec!["first.jpg".into()]);
        let decodes = {
            let (awaited, walked) = (awaited.clone(), walked.clone());
            threads::spawn_in_a_test(move || {
                for n in 0..160 {
                    if walked.load(Relaxed) {
                        break;
                    }
                    awaited.set(vec![format!("{n}.jpg").into()]);
                    thread::sleep(Duration::from_millis(50));
                }
            })
        };
        let types = super::Types::IMAGES;
        let began = Instant::now();
        let (_, files, _, _) = super::list_tree(
            &dir,
            types,
            &std::sync::Arc::new(AtomicBool::new(false)),
            &awaited,
            |_| {},
            |_| {},
        )
        .unwrap();
        let took = began.elapsed();
        walked.store(true, Relaxed);
        decodes.join().unwrap();
        crate::files::base::mounts::test_mount(&dir, None);
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(files.len(), 2);
        assert!(took >= Duration::from_millis(1500), "it waited: {took:?}");
        assert!(took < Duration::from_secs(4), "it read on: {took:?}");
    }

    /// Such as a KDE Vault, a mergerfs pool or the Flatpak's document portal, whose sizes are
    /// summed.
    #[test]
    fn a_local_fuse_folder_is_not_a_share() {
        use crate::files::base::mounts::test_mount;
        let dir = temp_dir();
        for (kind, is_share) in [
            ("fuse.gocryptfs", false),
            ("fuse.cryfs", false),
            ("fuse.mergerfs", false),
            ("fuse.bindfs", false),
            ("fuse.portal", false),
            ("fuseblk", false),
            ("ext4", false),
            ("fuse.sshfs", true),
            ("fuse.rclone", true),
            ("fuse.gvfsd-fuse", true),
            ("fuse.simple-mtpfs", true),
            ("fuse.jmtpfs", true),
            ("fuse.onedriver", true),
            ("fuse.google-drive-ocamlfuse", true),
            ("fuse.goofys", true),
            ("fuse.juicefs", true),
            ("cifs", true),
            ("nfs4", true),
        ] {
            test_mount(&dir, Some(kind));
            assert_eq!(super::is_on_a_share(&dir, false), is_share, "{kind}");
        }
        test_mount(&dir, None);
    }

    /// In name order: the first told are a's own, before any of b.
    #[test]
    fn tree_told_a_folder_at_a_time() {
        use std::sync::atomic::AtomicBool;
        let dir = temp_dir();
        for (sub, name) in [
            ("a/deep", "1.jpg"),
            ("a", "2.jpg"),
            ("b", "3.jpg"),
            ("c", "4.jpg"),
        ] {
            fs::create_dir_all(dir.join(sub)).unwrap();
            fs::write(dir.join(sub).join(name), "x").unwrap();
        }
        let types = super::Types::EVERY;
        let mut parts: Vec<Vec<OsString>> = Vec::new();
        let (_, all, _, _) = super::list_tree(
            &dir,
            types,
            &std::sync::Arc::new(AtomicBool::new(false)),
            &Default::default(),
            |_| {},
            |p| {
                if p.images.len() > p.first {
                    parts.push(p.images.iter().map(|f| f.0.clone()).collect())
                }
            },
        )
        .unwrap();
        assert_eq!(all.len(), 4);
        assert_eq!(parts.len(), 4);
        assert_eq!(parts[0], [OsString::from("a/2.jpg")]);
        assert_eq!(parts[1].last().unwrap(), "a/deep/1.jpg");
        assert_eq!(parts[2].last().unwrap(), "b/3.jpg");
    }

    /// Risk: `up -> ../..` lists the user's own photos, or a link to `/` the whole disk.
    #[test]
    fn a_tree_follows_a_link_only_inside_it() {
        use std::os::unix::fs::symlink;
        let base = temp_dir();
        let tree = base.join("tree");
        fs::create_dir_all(tree.join("sub")).unwrap();
        fs::create_dir_all(tree.join(".inner")).unwrap();
        fs::create_dir_all(base.join("beside")).unwrap();
        for f in [
            "outside.jpg",
            "tree/a.jpg",
            "beside/b.jpg",
            "tree/.inner/c.jpg",
        ] {
            fs::write(base.join(f), "x").unwrap();
        }
        symlink("../..", tree.join("sub/up")).unwrap();
        symlink("../../beside", tree.join("sub/beside")).unwrap();
        symlink(base.join("beside"), tree.join("sub/far")).unwrap();
        symlink("../.inner", tree.join("sub/in")).unwrap();
        let types = super::Types::EVERY;
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        // Also when the tree is named through a link, as its real path is what counts.
        symlink(&tree, base.join("named")).unwrap();
        for top in [tree.clone(), base.join("named")] {
            let (_, files, _, _) =
                super::list_tree(&top, types, &stop, &Default::default(), |_| {}, |_| {}).unwrap();
            let files: Vec<_> = files.into_iter().map(|f| f.0).collect();
            // The hidden folder is seen only through the link, and its image is named by its real
            // path in the tree.
            assert_eq!(files, [".inner/c.jpg", "a.jpg"], "{top:?}");
        }
    }

    /// Risk: its images leave the list with nothing told (#432).
    #[test]
    fn a_subfolder_whose_look_fails_is_told() {
        let dir = temp_dir();
        // The system refuses to look at a name this long, but not because it is gone.
        let fails = dir.join("x".repeat(300));
        let walked: Vec<_> = super::walk_by(
            &dir,
            super::Types::EVERY,
            crate::files::base::identity::disk_identity,
            |p: &std::path::Path| fs::canonicalize(p),
            |_, _| Ok((vec![fails.clone()], Vec::new())),
        )
        .collect();
        let left_out: Vec<_> = walked.into_iter().filter_map(Result::err).collect();
        assert_eq!(left_out.len(), 1, "{left_out:?}");
        assert_eq!(left_out[0].0, fails);
    }

    /// By its change time (#432).
    #[test]
    fn a_folder_with_its_time_put_back_is_seen_to_change() {
        use crate::files::file_io::look_through;
        let dir = temp_dir();
        let was = super::FolderState::of(&dir, look_through);
        assert!(!super::FolderState::of(&dir, look_through).differs_from(&was));
        let start = std::time::Instant::now();
        // The clock of the change times goes in ticks, so the change is made until one has passed.
        loop {
            fs::write(dir.join("a.jpg"), "x").unwrap();
            let folder = fs::File::open(&*dir).unwrap();
            folder.set_modified(was.modified.unwrap()).unwrap();
            let now = super::FolderState::of(&dir, look_through);
            assert_eq!(now.modified, was.modified);
            if now.differs_from(&was) {
                break;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(10));
        }
    }

    /// On a file system that keeps whole seconds, files made in the second the folder was read
    /// would else never be listed.
    #[test]
    fn a_new_change_time_proves_nothing() {
        use std::time::{Duration, SystemTime};
        let now = SystemTime::UNIX_EPOCH + Duration::from_millis(100_900);
        let is_past = |secs, nanos| super::is_past((secs, nanos), now, Duration::from_secs(2));
        assert!(is_past(98, 900_000_000) && is_past(-1, 0));
        assert!(!is_past(99, 0) && !is_past(100, 0) && !is_past(200, 0));
    }

    /// Risk: a link to the top reads the whole tree again at every change (#290).
    #[test]
    fn a_subfolder_read_again_stays_inside_it() {
        use std::os::unix::fs::symlink;
        let dir = temp_dir();
        for sub in ["s1/deep", "s2"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
        }
        for f in ["a.jpg", "s1/b.jpg", "s1/deep/c.jpg", "s2/d.jpg"] {
            fs::write(dir.join(f), "x").unwrap();
        }
        symlink("..", dir.join("s1/up")).unwrap();
        symlink("../s2", dir.join("s1/side")).unwrap();
        symlink("deep", dir.join("s1/inner")).unwrap();
        let types = super::Types::EVERY;
        let real = |p: &std::path::Path| fs::canonicalize(p);
        let mut led_to = Vec::new();
        let walked = super::walk_by_from(
            (&dir, Some(&["s1".into()])),
            types,
            (crate::files::base::identity::disk_identity, real),
            super::list_folder,
            |_| false,
            |passed| match passed {
                super::PassedOver::LinkLeadsTo(folder) => led_to.push(folder),
                other => panic!("{other:?}"),
            },
            |folder, _| (folder, None),
        );
        let mut folders: Vec<PathBuf> = walked.map(Result::unwrap).map(|(rel, ..)| rel).collect();
        folders.sort();
        led_to.sort();
        assert_eq!(led_to, ["", "s1/deep", "s2"].map(PathBuf::from));
        assert_eq!(folders, ["s1", "s1/deep"].map(PathBuf::from));
    }

    /// By both tellings the listing knows that a walk of the whole tree could not read the folder
    /// either.
    #[test]
    fn a_link_to_a_folder_left_out_leads_to_a_folder_tried_again() {
        let dir = temp_dir();
        for sub in ["s1", "s2/locked"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
        }
        // Not told: an earlier run may have left the link.
        let _ = std::os::unix::fs::symlink("../s2/locked", dir.join("s1/in"));
        let types = super::Types::EVERY;
        let mut passed_over = Vec::new();
        let walked: Vec<_> = super::walk_by_from(
            (&dir, Some(&["s1".into(), "s2/locked".into()])),
            types,
            (
                crate::files::base::identity::disk_identity,
                |p: &std::path::Path| fs::canonicalize(p),
            ),
            |p, types| match p.ends_with("locked") || p.ends_with("in") {
                true => Err(io::ErrorKind::PermissionDenied.into()),
                false => super::list_folder(p, types),
            },
            |_| false,
            |passed| passed_over.push(passed),
            |folder, _| (folder, None),
        )
        .collect();
        let led_to = super::PassedOver::LinkLeadsTo("s2/locked".into());
        assert_eq!(passed_over, [led_to]);
        let left_out: Vec<_> = walked.into_iter().filter_map(Result::err).collect();
        assert_eq!(left_out.len(), 1, "{left_out:?}");
        assert_eq!(left_out[0].0, dir.join("s2/locked"));
    }

    /// Only a walk of the whole tree knows which name it has.
    #[test]
    fn a_folder_with_a_second_name_is_told() {
        let dir = temp_dir();
        for sub in ["s1/twin", "s2/twin"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let types = super::Types::EVERY;
        let identity = |p: &std::path::Path| match p.ends_with("twin") {
            true => Some(Ok((0, 0))),
            false => crate::files::base::identity::disk_identity(p),
        };
        let mut second_names = 0;
        let walked = super::walk_by_from(
            (&dir, Some(&["s1".into(), "s2".into()])),
            types,
            (identity, |p: &std::path::Path| fs::canonicalize(p)),
            super::list_folder,
            |_| false,
            |passed| second_names += usize::from(matches!(passed, super::PassedOver::SecondName)),
            |folder, _| (folder, None),
        );
        let folders: Vec<_> = walked.map(Result::unwrap).map(|(rel, ..)| rel).collect();
        assert_eq!(folders, ["s1", "s1/twin", "s2"].map(PathBuf::from));
        assert_eq!(second_names, 1);
    }

    /// Risk: with several readers a tree gets another order, a folder twice through a link, a link
    /// that is not told or another count.
    #[test]
    fn a_tree_read_by_several_readers_is_the_one_that_one_reader_gives() {
        let dir = fs::canonicalize(temp_dir()).unwrap();
        for folder in (0..40).map(|i| dir.join(format!("{}/{i}", i % 7))) {
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("a.jpg"), "x").unwrap();
            fs::write(folder.join("b.mp4"), "x").unwrap();
        }
        std::os::unix::fs::symlink("../3", dir.join("1/link")).unwrap();
        std::os::unix::fs::symlink("/", dir.join("2/out")).unwrap();
        fs::write(dir.join("5/gone.jpg"), "x").unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let read_on = |kind: &str| {
            crate::files::base::mounts::test_mount(&dir, Some(kind));
            // Removed once its parent is listed, and not counted.
            let gone = dir.join("gone");
            fs::create_dir(&gone).unwrap();
            let (counted, progress) = super::ListingCounter::new(super::Types::IMAGES);
            let types = super::Types::EVERY;
            let (awaited, mut parts) = (Default::default(), Vec::new());
            let part =
                |p: &super::TreeSoFar| parts.extend(p.folder.as_ref().map(|f| f.folder.to_owned()));
            let (tree, passed) = super::walk_tree(
                (&dir, None, None),
                types,
                &stop,
                &awaited,
                &counted,
                |_| fs::remove_dir(&gone).unwrap(),
                part,
            )
            .unwrap();
            crate::files::base::mounts::test_mount(&dir, None);
            let (own, files, read, left_out) = tree;
            assert!(left_out.is_empty());
            let mut folders: Vec<_> = read.into_iter().map(|(folder, _)| folder).collect();
            // A folder that is read goes before one that is still being read.
            let mut files = files;
            folders.sort();
            files.sort();
            parts.sort();
            (
                own,
                files,
                folders,
                passed,
                parts,
                progress.folders_and_images(),
            )
        };
        let by_one = read_on("ext4");
        assert_eq!(by_one.5, (48, 41));
        for kind in ["cifs", "nfs4", "fuse.sshfs"] {
            assert_eq!(read_on(kind), by_one, "{kind}");
        }
    }

    /// The first folder gives a name each 5 ms. Risk: its names, or the folders after it, show only
    /// once it is read to its end, which took more than a quarter of an hour on a slow server.
    #[test]
    fn a_slow_folder_shows_its_images_as_they_come_and_holds_back_no_other() {
        for kind in ["cifs", "fuse.gvfsd-fuse"] {
            let dir = fs::canonicalize(temp_dir()).unwrap();
            for (folder, images) in [("a", 400), ("b", 2), ("c", 2)] {
                fs::create_dir_all(dir.join(folder)).unwrap();
                for i in 0..images {
                    fs::write(dir.join(format!("{folder}/{i}.jpg")), "x").unwrap();
                }
            }
            crate::support::test_support::make_folder_slow(&dir.join("a"));
            crate::files::base::mounts::test_mount(&dir, Some(kind));
            let (counted, progress) = super::ListingCounter::new(super::Types::IMAGES);
            let (mut told, mut came) = (Vec::new(), Vec::new());
            let part = |p: &super::TreeSoFar| {
                assert_eq!(progress.folders_and_images().1, p.images.len());
                let folder = p
                    .folder
                    .as_ref()
                    .map(|f| (f.folder.to_owned(), f.images.len()));
                told.push(folder);
                came.extend(p.images[p.first..].iter().map(|f| f.0.clone()));
            };
            let tree = super::walk_tree(
                (&dir, None, None),
                super::Types::EVERY,
                &Default::default(),
                &Default::default(),
                &counted,
                |_| {},
                part,
            );
            crate::files::base::mounts::test_mount(&dir, None);
            let (_, files, read, left_out) = tree.unwrap().0;
            assert!(left_out.is_empty());
            assert_eq!((read.len(), files.len()), (4, 404), "{kind}");
            // Each image is told once, and the slow folder whole with all of its own.
            assert_eq!(came, files.into_iter().map(|f| f.0).collect::<Vec<_>>());
            let of = |name: &str| {
                told.iter()
                    .position(|t| matches!(t, Some((f, _)) if f == std::path::Path::new(name)))
            };
            assert_eq!(told[of("a").unwrap()], Some(("a".into(), 400)));
            assert!(
                told.iter().filter(|t| t.is_none()).count() >= 2,
                "{kind}: {told:?}"
            );
            assert_eq!(progress.folders_and_images(), (4, 404), "{kind}");
            // With one reader the folders are read one after the other.
            if kind == "cifs" {
                assert!(of("b") < of("a") && of("c") < of("a"), "{told:?}");
            }
        }
    }

    /// Risks: a file made in the same second as the folder was read is never seen, and nor is any
    /// in a folder whose file system gives no time.
    #[test]
    fn only_a_folder_unchanged_for_a_minute_has_settled() {
        let at = |secs| std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
        let settled = |modified, now| {
            super::FolderState::of_time(Some(at(modified)))
                .times_unchanged_for(super::SETTLED_AFTER, at(now))
                .is_some()
        };
        assert!(settled(1000, 1061));
        assert!(!settled(1000, 1059));
        assert!(!settled(1000, 900), "the server's clock is ahead");
        assert!(!settled(0, 1000), "a time that is not known");
    }

    /// Risk: a large folder opened alone stays empty until all of it is read, minutes on a slow
    /// share, or the image chosen meanwhile waits behind the reading.
    #[test]
    fn a_slow_folder_alone_shows_its_images_as_they_come() {
        let dir = temp_dir();
        for i in 0..400 {
            fs::write(dir.join(format!("{i}.jpg")), "x").unwrap();
        }
        crate::support::test_support::make_folder_slow(&dir);
        crate::files::base::mounts::test_mount(&dir, Some("cifs"));
        let (counted, _) = super::ListingCounter::new(super::Types::IMAGES);
        let (mut told, mut came) = (0, Vec::new());
        let (dirs, files) = super::list_share_folder(
            (&dir, None),
            super::Types::EVERY,
            (&counted, &Default::default()),
            &Default::default(),
            &mut Vec::new(),
            |p| {
                told += 1;
                came.extend_from_slice(&p.images[p.first..]);
            },
        )
        .unwrap();
        crate::files::base::mounts::test_mount(&dir, None);
        assert!(dirs.is_empty() && told >= 3, "{told}");
        assert_eq!(
            (files.len(), &files),
            (400, &came),
            "each told once, in order"
        );
    }

    /// The link is read at once, and the folder it leads to slowly by its own name. Risk: each
    /// image of it is in the list twice, and an operation on them gets each file twice.
    #[test]
    fn a_slow_folder_that_a_link_leads_to_is_listed_once() {
        for (link, after) in [("a", false), ("z", true)] {
            let dir = fs::canonicalize(temp_dir()).unwrap();
            fs::create_dir_all(dir.join("m")).unwrap();
            (0..400).for_each(|i| fs::write(dir.join(format!("m/{i}.jpg")), "x").unwrap());
            std::os::unix::fs::symlink("m", dir.join(link)).unwrap();
            crate::support::test_support::make_folder_slow(&dir.join("m"));
            crate::files::base::mounts::test_mount(&dir, Some("cifs"));
            let (counted, progress) = super::ListingCounter::new(super::Types::IMAGES);
            let mut told = 0;
            let part = |p: &super::TreeSoFar| {
                told += p.images.len() - p.first;
            };
            let types = super::Types::EVERY;
            let whole = (dir.as_path(), None, None);
            let (stop, awaited) = Default::default();
            let tree = super::walk_tree(whole, types, &stop, &awaited, &counted, |_| {}, part);
            crate::files::base::mounts::test_mount(&dir, None);
            let files = tree.unwrap().0.1;
            let names: std::collections::HashSet<_> = files.iter().map(|f| &f.0).collect();
            assert_eq!((files.len(), names.len(), told), (400, 400, 400), "{after}");
            assert_eq!(progress.folders_and_images().1, 400, "{after}");
        }
    }

    /// Risk: the folder left is read for a quarter of an hour more, while the one opened waits for
    /// the same slow disk.
    #[test]
    fn a_folder_left_is_read_no_further() {
        let dir = temp_dir();
        (0..400).for_each(|i| fs::write(dir.join(format!("{i}.jpg")), "x").unwrap());
        crate::support::test_support::make_folder_slow(&dir);
        crate::files::base::mounts::test_mount(&dir, Some("cifs"));
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (counted, _) = super::ListingCounter::new(super::Types::IMAGES);
        let began = std::time::Instant::now();
        let part = |_: &super::TreeSoFar| stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let whole = (&dir, None);
        let types = super::Types::EVERY;
        let _ = super::walk_tree(
            (whole.0, whole.1, None),
            types,
            &stop,
            &Default::default(),
            &counted,
            |_| {},
            part,
        );
        crate::files::base::mounts::test_mount(&dir, None);
        assert!(began.elapsed() < std::time::Duration::from_millis(1500));
        // And one opened without the folders below it.
        let stop = &std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let listed = std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(50));
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
            });
            super::list_folder_counted(&dir, types, (&counted, stop), &mut Vec::new())
        });
        assert!(listed.is_err());
    }

    /// An image and a subfolder whose look fails while the folder's own read answers, as on a share
    /// that gives links and drops for a moment. Risk: they are missing from the list, untold, until
    /// F5.
    #[test]
    fn an_entry_that_cannot_be_looked_at_is_left_out_and_told() {
        let dir = fs::canonicalize(temp_dir()).unwrap();
        fs::create_dir_all(dir.join("real")).unwrap();
        for name in ["real/a.jpg", "b.jpg"] {
            fs::write(dir.join(name), "x").unwrap();
        }
        let links = ["c.jpg", "folder", ".hidden.jpg", "denied.jpg", "loop.jpg"];
        let links = links.map(|name| dir.join(name));
        let to = ["b.jpg", "real", "b.jpg", "b.jpg", "loop.jpg"];
        for (link, to) in links.iter().zip(to) {
            std::os::unix::fs::symlink(to, link).unwrap();
        }
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        (links[..3].iter()).for_each(|link| share.fails(link, libc::EIO));
        share.fails(&links[3], libc::EACCES);
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut unseen = Vec::new();
        // The names of the list while the tree is read again, the last one gone.
        let list: Vec<OsString> = ["b.jpg", "c.jpg", "folder/a.jpg", "real/a.jpg", "gone.jpg"]
            .map(Into::into)
            .to_vec();
        let hashes = super::NameHashes::of(&list).sorted();
        let mut parts = super::ReadWhole::default();
        let (_, files, read, mut left_out) = super::list_tree(
            &dir,
            super::Types::EVERY,
            &stop,
            &Default::default(),
            |_| {},
            |found| {
                let part = found.folder.as_ref().unwrap();
                hashes.note_folder(part, &mut parts);
                unseen.push((part.folder.to_owned(), part.unseen.unwrap().to_vec()));
            },
        )
        .unwrap();
        let gone: Vec<&OsString> = list.iter().filter(|n| parts.leaves_out(n)).collect();
        assert_eq!(
            gone,
            ["gone.jpg"],
            "left out of the list by the tree's parts"
        );
        assert_eq!((files.len(), read.len()), (2, 2));
        left_out.sort_by(|a, b| a.0.cmp(&b.0));
        let told: Vec<_> = (left_out.iter())
            .map(|(path, e)| (path, e.raw_os_error()))
            .collect();
        let eio = Some(libc::EIO);
        assert_eq!(told, [(&links[0], eio), (&links[1], eio)]);
        unseen[0].1.sort();
        let of_top = (PathBuf::new(), vec!["c.jpg".into(), "folder".into()]);
        assert_eq!(unseen, [of_top, ("real".into(), Vec::new())]);
        // And in a folder without those below it.
        let (counted, _) = super::ListingCounter::new(super::Types::EVERY);
        let mut left_out = Vec::new();
        super::list_folder_counted(
            &dir,
            super::Types::EVERY,
            (&counted, &Default::default()),
            &mut left_out,
        )
        .unwrap();
        assert_eq!(left_out.len(), 2);
    }

    /// Risk: `--remote select` misses it in a tree with Include Subfolders.
    #[test]
    fn a_file_through_a_link_in_the_tree_has_its_real_name() {
        let dir = temp_dir();
        fs::create_dir_all(dir.join("real")).unwrap();
        fs::write(dir.join("real/x.jpg"), "x").unwrap();
        // Before "real" in name order, so the walk reaches the folder through the link first.
        std::os::unix::fs::symlink("real", dir.join("a-link")).unwrap();
        let types = super::Types::EVERY;
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (_, files, _, _) =
            super::list_tree(&dir, types, &stop, &Default::default(), |_| {}, |_| {}).unwrap();
        assert_eq!(files[0].0, "real/x.jpg");
        assert_eq!(files.len(), 1);
    }

    /// Risk: a folder of the tree that cannot be read is watched by its time, which a cifs share
    /// gives anew at each look, so the tree is read again and again (#382).
    #[test]
    fn a_folder_of_the_tree_that_cannot_be_read_is_left_out_and_not_watched() {
        let dir = temp_dir();
        fs::create_dir_all(dir.join("locked")).unwrap();
        fs::write(dir.join("1.jpg"), "x").unwrap();
        let types = super::Types::EVERY;
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        // Once the top folder is read, "locked" becomes a file, which no one, also root, can read
        // as a folder.
        let locked = dir.join("locked");
        let lock = |_: &[PathBuf]| {
            fs::remove_dir(&locked).unwrap();
            fs::write(&locked, "").unwrap();
        };
        let (_, files, read, left_out) =
            super::list_tree(&dir, types, &stop, &Default::default(), lock, |_| {}).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(left_out.len(), 1);
        assert_eq!(left_out[0].0, locked);
        let watched: Vec<_> = read.iter().map(|(p, _)| p).collect();
        assert_eq!(watched, [&*dir]);
    }

    /// All folders have inode 0 (sshfs with `-o use_ino`). Risk: every folder below the one opened
    /// counts as read already.
    #[test]
    fn a_tree_without_unique_inodes_is_listed_whole() {
        let dir = temp_dir();
        fs::create_dir_all(dir.join("a/deep")).unwrap();
        for f in ["1.jpg", "a/2.jpg", "a/deep/3.jpg"] {
            fs::write(dir.join(f), "x").unwrap();
        }
        std::os::unix::fs::symlink("..", dir.join("a/again")).unwrap();
        let types = super::Types::EVERY;
        let disk_identity = |p: &std::path::Path| {
            Some(crate::files::base::identity::disk_identity_from_inode(
                p,
                (1, 0),
            ))
        };
        let real = |p: &std::path::Path| fs::canonicalize(p);
        let mut files: Vec<PathBuf> =
            super::walk_by(&dir, types, disk_identity, real, super::list_folder)
                .map(Result::unwrap)
                .flat_map(|(rel, _, files, _)| files.into_iter().map(move |f| rel.join(f.0)))
                .collect();
        files.sort();
        assert_eq!(
            files,
            ["1.jpg", "a/2.jpg", "a/deep/3.jpg"].map(PathBuf::from)
        );
    }

    /// Risk: a share that failed for a moment empties the list, or a damaged subfolder leaves the
    /// whole tree unlisted. A folder that is gone has nothing in it.
    #[test]
    fn only_the_top_folder_that_cannot_be_read_fails_the_walk() {
        let dir = temp_dir();
        for sub in ["a", "b", "c"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
            fs::write(dir.join(sub).join("1.jpg"), "x").unwrap();
        }
        let types = super::Types::IMAGES;
        let real = |p: &std::path::Path| fs::canonicalize(p);
        let walked = |failing: PathBuf, kind: io::ErrorKind| {
            let list = move |folder: &std::path::Path, types| match folder == failing {
                true => Err(io::Error::from(kind)),
                false => super::list_folder(folder, types),
            };
            let found: Vec<_> = super::walk_by(
                &dir,
                types,
                crate::files::base::identity::disk_identity,
                real,
                list,
            )
            .map(|w| w.map(|(rel, _, files, _)| (rel, files.len())))
            .map(|w| w.map_err(|(path, e)| (path, e.kind())))
            .collect();
            found
        };
        let top = walked(dir.clone(), io::ErrorKind::PermissionDenied);
        assert_eq!(top, [Err((dir.clone(), io::ErrorKind::PermissionDenied))]);
        for kind in [io::ErrorKind::Other, io::ErrorKind::PermissionDenied] {
            let broken = walked(dir.join("b"), kind);
            let ok = |r: &str, n| Ok((PathBuf::from(r), n));
            assert_eq!(
                broken,
                [
                    ok("", 0),
                    ok("a", 1),
                    Err((dir.join("b"), kind)),
                    ok("c", 1)
                ]
            );
        }
        let gone = walked(dir.join("b"), io::ErrorKind::NotFound);
        assert_eq!(gone.len(), 4);
        assert!(gone.iter().all(Result::is_ok), "{gone:?}");

        let gone = super::list_folder(&dir.join("gone"), types).unwrap();
        assert_eq!(gone, (Vec::new(), Vec::new()));
    }

    /// Risk: counts that run ahead of the list, or the old listing's counts shown.
    #[test]
    fn a_listing_counts_only_the_folders_and_images_it_read() {
        let dir = temp_dir();
        for (sub, images) in [("a", 2), ("b", 1), ("c", 1)] {
            fs::create_dir_all(dir.join(sub)).unwrap();
            for i in 0..images {
                fs::write(dir.join(sub).join(format!("{i}.jpg")), "x").unwrap();
            }
        }
        fs::write(dir.join("c/notes.txt"), "x").unwrap();
        let types = super::Types::IMAGES;
        let (counted, progress) = super::ListingCounter::new(super::Types::IMAGES);
        // A file is no folder, and cannot be read as one.
        let not_a_folder = dir.join("a/0.jpg");
        assert!(
            super::list_folder_counted(
                &not_a_folder,
                types,
                (&counted, &Default::default()),
                &mut Vec::new()
            )
            .is_err()
        );
        assert_eq!(progress.folders_and_images(), (0, 0));
        // The walk goes on past b, which cannot be read, and counts the top, a and c.
        let failing = dir.join("b");
        let list = |folder: &std::path::Path, types| match folder == failing {
            true => Err(io::Error::from(io::ErrorKind::PermissionDenied)),
            false => super::list_folder_counted(
                folder,
                types,
                (&counted, &Default::default()),
                &mut Vec::new(),
            ),
        };
        let real = |p: &std::path::Path| fs::canonicalize(p);
        let walked = super::walk_by(
            &dir,
            types,
            crate::files::base::identity::disk_identity,
            real,
            list,
        );
        assert_eq!(walked.count(), 4);
        assert_eq!(progress.folders_and_images(), (3, 3));
        // A folder whose reading fails after two images is taken back out with them.
        let mut cut_short = counted.folder_opened();
        cut_short.image_found("a.png".as_ref());
        cut_short.image_found("a.png".as_ref());
        assert_eq!(progress.folders_and_images(), (4, 5));
        drop(cut_short);
        assert_eq!(progress.folders_and_images(), (3, 3));
        // The listing before, told to stop, still counts into its own counts alone.
        let (_newer_counter, newer) = super::ListingCounter::new(super::Types::IMAGES);
        super::list_folder_counted(
            &dir.join("a"),
            types,
            (&counted, &Default::default()),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(newer.folders_and_images(), (0, 0));
        assert_eq!(progress.folders_and_images(), (4, 5));
    }

    /// Its real path is too long to work out. Risk: `real_dir` makes it absolute, which lies inside
    /// the tree.
    #[test]
    fn a_link_whose_real_path_is_unknown_is_not_followed() {
        let top = std::path::Path::new("/home/a/pics");
        assert_eq!(super::inside(Ok(top.join("sub")), top), Some("sub".into()));
        assert_eq!(super::inside(Ok("/home/a".into()), top), None);
        let dir = temp_dir();
        // The folder is hidden, so it is reached only through the link.
        fs::create_dir_all(dir.join(".in")).unwrap();
        fs::write(dir.join(".in/b.jpg"), "x").unwrap();
        fs::write(dir.join("a.jpg"), "x").unwrap();
        std::os::unix::fs::symlink(".in", dir.join("long")).unwrap();
        let types = super::Types::EVERY;
        let real = |p: &std::path::Path| match p.ends_with("long") {
            true => Err(io::Error::from_raw_os_error(36)),
            false => fs::canonicalize(p),
        };
        let files: Vec<PathBuf> = super::walk_by(
            &dir,
            types,
            crate::files::base::identity::disk_identity,
            real,
            super::list_folder,
        )
        .map(Result::unwrap)
        .flat_map(|(rel, _, files, _)| files.into_iter().map(move |f| rel.join(f.0)))
        .collect();
        assert_eq!(files, [PathBuf::from("a.jpg")]);
    }

    #[test]
    fn real_path_follows_the_folder_not_the_file() {
        let dir = temp_dir();
        fs::create_dir_all(dir.join("real")).unwrap();
        std::os::unix::fs::symlink(dir.join("real"), dir.join("link")).unwrap();
        std::os::unix::fs::symlink(dir.join("real/a.jpg"), dir.join("real/b.jpg")).unwrap();
        let real = dir.canonicalize().unwrap().join("real");
        assert_eq!(
            super::real_path(&dir.join("link/b.jpg")),
            real.join("b.jpg")
        );
        assert_eq!(
            super::real_path(&dir.join("link/../link/a.jpg")),
            real.join("a.jpg")
        );
        assert_eq!(
            crate::files::base::paths::real_dir(&dir.join("link/..")),
            real.parent().unwrap()
        );
        // A folder that is not there keeps the real path of the folders above it that are, here
        // only /.
        assert_eq!(
            crate::files::base::paths::real_dir(std::path::Path::new("/no/such")),
            std::path::Path::new("/no/such")
        );
    }

    /// Risk: a file made while the folder is read, which the read misses, stays out of the list.
    #[test]
    fn a_folder_is_timed_before_it_is_read() {
        let dir = temp_dir();
        fs::create_dir_all(dir.join("sub")).unwrap();
        // The folder's own changes are left a clock tick behind, so the file made below is the only
        // change in its tick.
        thread::sleep(std::time::Duration::from_millis(50));
        let types = super::Types::EVERY;
        let list = |folder: &std::path::Path, types| {
            let listed = super::list_folder(folder, types);
            fs::write(folder.join("late.jpg"), "x").unwrap();
            listed
        };
        let real = |p: &std::path::Path| fs::canonicalize(p);
        for (rel, _, files, state) in super::walk_by(
            &dir,
            types,
            crate::files::base::identity::disk_identity,
            real,
            list,
        )
        .map(Result::unwrap)
        {
            assert!(files.is_empty());
            let now = fs::metadata(dir.join(&rel)).unwrap().modified().unwrap();
            assert_ne!(state.modified, Some(now), "{rel:?}");
        }
    }

    #[test]
    fn tree_listing_stops() {
        use std::sync::atomic::AtomicBool;
        let dir = temp_dir();
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("sub/a.jpg"), "x").unwrap();
        let types = super::Types::EVERY;
        assert_eq!(
            super::list_tree(
                &dir,
                types,
                &std::sync::Arc::new(AtomicBool::new(false)),
                &Default::default(),
                |_| {},
                |_| {}
            )
            .unwrap()
            .1
            .len(),
            1
        );
        let stopped = super::list_tree(
            &dir,
            types,
            &std::sync::Arc::new(AtomicBool::new(true)),
            &Default::default(),
            |_| {},
            |_| {},
        )
        .unwrap();
        let (own, files, read, left_out) = stopped;
        assert!(own.is_empty() && files.is_empty() && read.is_empty() && left_out.is_empty());
        // The top folder's own folders are told before any folder below is read: stopped there,
        // nothing of sub is listed.
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let mut told = Vec::new();
        let (_, files, _, _) = super::list_tree(
            &dir,
            types,
            &stop,
            &Default::default(),
            |dirs| {
                told = dirs.to_vec();
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
            },
            |_| {},
        )
        .unwrap();
        assert_eq!(told, [dir.join("sub")]);
        assert!(files.is_empty());
    }

    /// A folder named like an image is a folder, and a pipe or a link to a device is left out.
    #[test]
    fn lists_only_files_as_images() {
        use std::os::unix::fs::symlink;
        let dir = temp_dir();
        fs::create_dir_all(dir.join("2019.jpg")).unwrap();
        fs::write(dir.join("a.jpg"), "").unwrap();
        symlink(dir.join("a.jpg"), dir.join("b.jpg")).unwrap();
        symlink("/dev/zero", dir.join("zero.jpg")).unwrap();
        symlink(dir.join("gone"), dir.join("broken.jpg")).unwrap();
        let fifo = std::process::Command::new("mkfifo")
            .arg(dir.join("pipe.jpg"))
            .status();
        assert!(fifo.is_ok_and(|s| s.success()));
        let types = super::Types::IMAGES;
        let (dirs, images) = super::list_folder(&dir, types).unwrap();
        let images: Vec<_> = images.into_iter().map(|f| f.0).collect();
        assert_eq!(images, ["a.jpg", "b.jpg"]);
        assert_eq!(dirs, [dir.join("2019.jpg")]);
    }

    #[test]
    fn lists_by_type() {
        use super::{Types, is_listed};
        use std::path::Path;
        let raw = Types {
            raw: true,
            ..Types::NONE
        };
        let images = Types {
            images: true,
            ..Types::NONE
        };
        assert!(is_listed(Path::new("a.CR2"), raw) && !is_listed(Path::new("a.cr2"), images));
        assert!(is_listed(Path::new("a.jpg"), images) && !is_listed(Path::new("a.jpg"), raw));
        assert!(!is_listed(
            Path::new("a.txt"),
            Types {
                videos: true,
                images: true,
                raw: true,
                hidden: false
            }
        ));
        let t = Types::of(Path::new("x/a.nef"));
        assert!(t.raw && !t.images && !t.videos && !t.hidden);
        assert!(Types::of(Path::new("x/.a.nef")).hidden);
        assert!(!Types::of(Path::new("a.txt")).images);
    }

    #[test]
    fn pattern_names() {
        let old = std::path::Path::new("/p/IMG_4711.JPG");
        assert_eq!(super::pattern_name("trip_###", old, 7), "trip_007.JPG");
        // Latin-1 "r\xf8ntgen.jpg": its ø kept as the byte it is, not made "\u{fffd}".
        use std::os::unix::ffi::OsStrExt;
        let latin = std::path::Path::new(OsStr::from_bytes(b"/p/r\xf8ntgen.jpg"));
        assert_eq!(
            super::pattern_name("*-#", latin, 1).as_bytes(),
            b"r\xf8ntgen-1.jpg"
        );
        assert_eq!(super::pattern_name("*-#", old, 12), "IMG_4711-12.JPG");
        assert_eq!(
            super::pattern_name("x", std::path::Path::new("/p/noext"), 1),
            "x"
        );
    }

    #[test]
    fn sorts_numbers_by_value() {
        use std::cmp::Ordering::*;
        assert_eq!(super::natural_cmp("img2.jpg", "img10.jpg"), Less);
        assert_eq!(super::natural_cmp("img010", "img10"), Equal);
        assert_eq!(super::natural_cmp("a", "a1"), Less);
        // As a browser names downloads: a(2) before a(10) before a(100).
        assert_eq!(super::natural_cmp("a(2).jpg", "a(10).jpg"), Less);
        assert_eq!(super::natural_cmp("a(10).jpg", "a(100).jpg"), Less);
        let mut v = listed(&["b10", "B2", "a1", "b9"]);
        super::sort_by_names(&mut v, super::Sort::Number, false, false);
        assert_eq!(v, listed(&["b10", "b9", "B2", "a1"]));
        // Equal numbers in name order.
        let mut v = listed(&["a1", "a01"]);
        super::sort_by_names(&mut v, super::Sort::Number, true, false);
        let os = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
        let kept = super::kept_order(os(&["c", "a", "gone", "b"]), &listed(&["a", "b", "c"]));
        assert_eq!(kept, Some(listed(&["c", "a", "b"])));
        assert_eq!(
            super::kept_order(os(&["c", "a"]), &listed(&["a", "b", "c"])),
            None
        );
        assert_eq!(v, listed(&["a01", "a1"]));
        let mut v = listed(&["b.png", "c.JPG", "a.mp4", "d.jpg", "e"]);
        super::sort_by_names(&mut v, super::Sort::Extension, true, false);
        assert_eq!(v, listed(&["e", "c.JPG", "d.jpg", "a.mp4", "b.png"]));
    }

    /// Each with an identity of its own, as a listing gives them.
    fn listed(names: &[&str]) -> Vec<super::ListedName> {
        let identity = |n: &str| std::num::NonZeroU64::new(n.bytes().map(u64::from).sum());
        (names.iter()).map(|n| ((*n).into(), identity(n))).collect()
    }

    /// As a listing's thread makes them, each sorted by the key at its place in `keys`, with no
    /// file looked at.
    fn rows_of(
        names: Vec<super::ListedName>,
        keys: &[super::SortKey],
        order: (super::Sort, bool, bool),
    ) -> super::Rows {
        super::Rows::sorted(names, order, |i, _| keys[i].clone())
    }

    fn keys_of(rows: &super::Rows) -> Vec<super::SortKey> {
        (0..rows.len())
            .filter_map(|i| rows.key(i).cloned())
            .collect()
    }

    /// Risk: one row without a key sorts every later row by another file's key.
    #[test]
    fn a_row_without_a_key_shifts_no_other_key() {
        use super::{Sort, SortKey};
        let size = |n| SortKey::Size(Some(n));
        let mut rows = rows_of(
            listed(&["a", "b"]),
            &[size(1), size(2)],
            (Sort::Size, true, true),
        );
        rows.push(listed(&["c"]).remove(0), None);
        rows.push(listed(&["d"]).remove(0), Some(size(4)));
        assert_eq!(
            keys_of(&rows),
            [size(1), size(2), SortKey::Size(None), size(4)]
        );
    }

    /// Risk: names planted to share a hash slow down a folder's listing.
    #[test]
    fn name_hashes_have_keys_of_their_own() {
        use std::hash::Hasher;
        let fixed = |name: &[u8]| {
            let mut hasher = std::hash::DefaultHasher::new();
            hasher.write(name);
            hasher.finish()
        };
        let names: [&[u8]; 3] = [b"a.jpg", b"b/c.png", b""];
        assert!(names.iter().all(|n| super::name_hash(n) != fixed(n)));
        assert!(
            names
                .iter()
                .all(|n| super::name_hash(n) == super::name_hash(n))
        );
    }

    /// About 2·log2(n) comparisons for each renamed row, and the same rows as `Rows::sorted` gives
    /// for the new names.
    #[test]
    fn a_rename_puts_its_rows_back_by_a_binary_search() {
        use super::{ROWS_COMPARED, Sort, SortKey};
        let n = 10_000;
        let names: Vec<String> = (0..n)
            .map(|i| match i % 2 {
                0 => format!("img{i}.png"),
                _ => format!("IMG{i}.png"),
            })
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let renames = [("img0.png", "zzz.png"), ("img5000.png", "aaa.png")];
        let orders = [
            (Sort::Name, true, false),
            (Sort::Name, true, true),
            (Sort::Number, true, false),
            (Sort::Name, false, false),
            (Sort::ExifOriginal, true, true),
        ];
        for order in orders {
            // Every third file has no EXIF date, and the others have dates that run backwards.
            let key = |i: usize| match order.0 {
                Sort::ExifOriginal if i.is_multiple_of(3) => SortKey::Exif(true, None),
                Sort::ExifOriginal => SortKey::Exif(false, Some(format!("{:05}", n - i))),
                _ => SortKey::Name,
            };
            let keys: Vec<SortKey> = (0..n).map(key).collect();
            let mut rows = rows_of(listed(&names), &keys, order);
            let place = |rows: &super::Rows, name: &str| {
                rows.files().iter().position(|f| f == name).unwrap()
            };
            let at: Vec<(usize, OsString)> = (renames.iter())
                .map(|(old, new)| (place(&rows, old), (*new).into()))
                .collect();
            ROWS_COMPARED.set(0);
            let renamed = rows.rename(&at).expect("the renamed rows are out of place");
            let compared = ROWS_COMPARED.get();
            let bound = renames.len() * 2 * (n as f64).log2().ceil() as usize;
            assert!(compared <= bound, "{compared} comparisons, {order:?}");
            let mut new_names = listed(&names);
            for (old, new) in renames {
                let row = new_names.iter_mut().find(|(f, _)| f == old).unwrap();
                row.0 = new.into();
            }
            let expected = rows_of(new_names, &keys, order);
            assert_eq!(renamed.listed_names(), expected.listed_names(), "{order:?}");
            assert_eq!(keys_of(&renamed), keys_of(&expected), "{order:?}");
            assert_eq!(renamed.order(), Some(order));
            assert_eq!(rows.order(), None, "the rows left behind claim no order");
        }
    }

    /// A name that another file has taken since is told apart.
    #[test]
    fn the_order_kept_has_the_identities_listed() {
        let names = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
        let mut new = listed(&["a", "b", "d"]);
        new[0].1 = std::num::NonZeroU64::new(1000);
        let kept = super::kept_order(names(&["b", "d", "a"]), &new).unwrap();
        assert_eq!(kept[2], new[0]);
    }

    /// In every kind of order, and with no file looked at. A part with nothing new leaves the list
    /// as it is, and an empty list takes the part whole.
    #[test]
    fn a_part_of_new_names_goes_into_the_list_in_its_order() {
        use super::{Sort, SortKey};
        let none = super::ReadWhole::default();
        let by = |by, ascending, case| (by, ascending, case);
        let merge = |old: &[&str], new: &[&str], order| {
            let old = rows_of(listed(old), &[], order);
            let (merged, _) = old.merged(rows_of(listed(new), &[], order), &none).unwrap();
            merged.listed_names()
        };
        let cases = [
            (
                by(Sort::Name, true, true),
                ["B", "d", "m"],
                ["A", "c", "z"],
                "A B c d m z",
            ),
            (
                by(Sort::Name, true, false),
                ["b", "D", "m"],
                ["A", "c", "Z"],
                "A b c D m Z",
            ),
            (
                by(Sort::Name, false, true),
                ["m", "d", "b"],
                ["z", "c", "a"],
                "z m d c b a",
            ),
            (
                by(Sort::Number, true, false),
                ["i2", "i9", "i20"],
                ["i3", "i10", "i30"],
                "i2 i3 i9 i10 i20 i30",
            ),
        ];
        for (order, old, new, merged) in cases {
            let part = merge(&old, &new, order);
            assert_eq!(part, listed(&merged.split(' ').collect::<Vec<_>>()));
        }
        // By date, by the keys of both: x first, y between b and c, and z after c, whose time is
        // the same, by its name. Descending, the other way round.
        let time = |t| SortKey::Time(Some(t));
        for ascending in [true, false] {
            let order = by(Sort::Modified, ascending, true);
            let old = rows_of(listed(&["a", "b", "c"]), &[2, 4, 9].map(time), order);
            let new = rows_of(listed(&["x", "y", "z"]), &[1, 5, 9].map(time), order);
            let (mut want, mut keys) = (["x", "a", "b", "y", "c", "z"], [1, 2, 4, 5, 9, 9]);
            if !ascending {
                want.reverse();
                keys.reverse();
            }
            let (merged, _) = old.merged(new, &none).unwrap();
            assert_eq!(merged.listed_names(), listed(&want));
            assert_eq!(keys_of(&merged), keys.map(time));
        }
        let name = by(Sort::Name, true, true);
        assert_eq!(merge(&["b", "d", "m"], &[], name), listed(&["b", "d", "m"]));
        assert_eq!(merge(&[], &["a", "b"], name), listed(&["a", "b"]));
    }

    /// Risk: a list keyed by date takes the parts of an order by size by its dates.
    #[test]
    fn a_part_goes_into_a_list_of_its_own_order_or_not_at_all() {
        use super::{Sort, SortKey};
        let time = |t| SortKey::Time(Some(t));
        let size = |n| SortKey::Size(Some(n));
        let none = super::ReadWhole::default();
        let (by_date, by_size) = ((Sort::Modified, true, true), (Sort::Size, true, true));
        let part = || rows_of(listed(&["n", "o"]), &[1, 3].map(size), by_size);
        let lists = [
            rows_of(listed(&["a"]), &[time(2)], by_date),
            rows_of(listed(&["a"]), &[time(2)], (Sort::Created, true, true)),
            rows_of(listed(&["a"]), &[size(2)], (Sort::Size, false, true)),
            rows_of(listed(&["a"]), &[], (Sort::Name, true, true)),
            super::Rows::unsorted(listed(&["a"])),
        ];
        for list in lists {
            let order = list.order();
            assert_eq!(list.merged(part(), &none).err(), Some(part()), "{order:?}");
        }
        let empty = super::Rows::default();
        assert_eq!(empty.merged(part(), &none).unwrap().0, part());
        let list = rows_of(listed(&["a"]), &[size(2)], by_size);
        let (merged, _) = list.merged(part(), &none).unwrap();
        assert_eq!(merged.listed_names(), listed(&["n", "a", "o"]));
        assert_eq!(keys_of(&merged), [1, 2, 3].map(size));
        // The places through the merge, with a folder read whole that lost a name: d/2.png goes.
        let hashes = super::NameHashes::of(&["d/1.png".into(), "d/2.png".into()]).sorted();
        let mut read = super::ReadWhole::default();
        let so_far = listed(&["d/1.png"]);
        let folder = super::FolderReadWhole {
            images: &so_far,
            folder: std::path::Path::new("d"),
            dirs: &[],
            unseen: Some(&[]),
            types: super::Types::NONE,
        };
        hashes.note_folder(&folder, &mut read);
        let by_name = (Sort::Name, true, true);
        let old = listed(&["a.png", "d/1.png", "d/2.png", "x.png"]);
        let new = listed(&["0.png", "b.png", "e.png", "y.png"]);
        let list = rows_of(old.clone(), &[], by_name);
        let (merged, places) = list.merged(rows_of(new, &[], by_name), &read).unwrap();
        for (i, name) in old.iter().enumerate() {
            let place = places.new_place(i);
            match name.0 == "d/2.png" {
                true => assert_eq!(place, None),
                false => assert_eq!(place.map(|k| &merged.files()[k]), Some(&name.0)),
            }
        }
    }

    /// `None` when a name of it is not among the list's rows, as when its file left the list after
    /// the listing began.
    #[test]
    fn a_whole_list_in_the_lists_order_takes_the_lists_keys() {
        use super::{Sort, SortKey};
        let exif = |d: &str| SortKey::Exif(false, Some(d.into()));
        let order = (Sort::ExifOriginal, true, true);
        let keys = ["2001", "2002", "2003"].map(exif);
        let list = rows_of(listed(&["c", "a", "b"]), &keys, order);
        assert_eq!(list.files(), ["c", "a", "b"]);
        let mut kept = listed(&["c", "b"]);
        kept[1].1 = std::num::NonZeroU64::new(7);
        let rows = list.in_step(kept.clone()).unwrap();
        assert_eq!(rows.listed_names(), kept);
        assert_eq!(rows.order(), Some(order));
        assert_eq!(keys_of(&rows), [exif("2001"), exif("2003")]);
        assert_eq!(list.in_step(listed(&["c", "d"])), None, "d left the list");
        assert_eq!(list.in_step(listed(&["b", "c"])), None, "another order");
    }

    /// `in_order` and `Rows::sorted` agree in every order.
    #[test]
    fn a_part_goes_in_by_the_order_of_the_whole_list() {
        use super::{SORTS, in_order, sort_key};
        let dir = temp_dir();
        let names = [
            "b.png",
            "B.png",
            "a10.jpg",
            "a9.JPG",
            "a09.png",
            "c.webp",
            "img2.png",
            "IMG10.png",
            "é.png",
            "z.gif",
        ];
        for (k, name) in names.iter().enumerate() {
            fs::write(dir.join(name), vec![0; (k * 7) % 4]).unwrap();
            let when =
                std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000 + (k as u64 * 5) % 3);
            let file = fs::File::options()
                .write(true)
                .open(dir.join(name))
                .unwrap();
            file.set_modified(when).unwrap();
        }
        for (sort, _, _) in SORTS {
            for (ascending, case) in [(true, true), (true, false), (false, true), (false, false)] {
                let order = (sort, ascending, case);
                let rows = super::Rows::sorted(listed(&names), order, |_, name| {
                    sort_key(&dir.join(name), sort)
                });
                let files = rows.listed_names();
                let key = |f: &super::ListedName| sort_key(&dir.join(&f.0), sort);
                for pair in files.windows(2) {
                    let (a, b) = ((&key(&pair[0]), &pair[0].0), (&key(&pair[1]), &pair[1].0));
                    assert!(
                        in_order(a, b, order).is_lt(),
                        "{:?} before {:?} in {order:?}",
                        pair[0].0,
                        pair[1].0
                    );
                }
            }
        }
    }

    /// The image the window waits for goes at once, and so does all work on a disk of its own. A
    /// turn waited for is not taken while an image is awaited, also one awaited after the wait
    /// began. The test has a holder of the turn of its own, so that no other test's work can take
    /// its turns.
    #[test]
    fn work_nobody_waits_for_goes_one_at_a_time_after_the_images_awaited() {
        use super::{IMAGE_AWAITED_FOR, ImagesAwaited, ReadsFirst, TurnHolder};
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, mpsc};
        use std::time::{Duration, Instant};
        static TURN: TurnHolder = TurnHolder::new();
        let awaited = ImagesAwaited::default();
        let gate = |on_a_share| ReadsFirst {
            turns: &TURN,
            ..ReadsFirst::new(Default::default(), awaited.clone(), on_a_share)
        };
        let share = || gate(true);
        let (a, b) = (
            std::path::Path::new("/share/a.jpg"),
            std::path::Path::new("/share/b.jpg"),
        );
        let take = || TURN.queue(super::mount_point(a)).take(Instant::now());
        let held = take().unwrap();
        // The image awaited, work elsewhere than on a share and work not wanted go at once.
        awaited.set(vec![a.into()]);
        let now = Instant::now();
        let goes = share().before_work_nobody_waits_for(a, || true).unwrap();
        assert!(goes.held.is_none());
        assert!(
            (gate(false)
                .before_work_nobody_waits_for(b, || true)
                .unwrap()
                .held)
                .is_none()
        );
        assert!(share().before_work_nobody_waits_for(b, || false).is_none());
        assert!(now.elapsed() < Duration::from_millis(500));
        // Work that waits for the image awaited leaves once it is no longer wanted.
        let wanted = Arc::new(AtomicBool::new(true));
        let (tx, rx) = mpsc::channel();
        let (gate_b, still) = (share(), wanted.clone());
        let waiter = threads::spawn_in_a_test(move || {
            let mut gate = gate_b;
            tx.send(
                gate.before_work_nobody_waits_for(b, || still.load(Ordering::Relaxed))
                    .is_none(),
            )
            .unwrap();
        });
        thread::sleep(Duration::from_millis(200));
        assert!(rx.try_recv().is_err(), "it waits for the image awaited");
        wanted.store(false, Ordering::Relaxed);
        assert!(rx.recv_timeout(Duration::from_secs(1)).unwrap());
        waiter.join().unwrap();
        // Work waits while the turn is held, and while an image is awaited that the window began to
        // wait for after the work began to wait.
        awaited.set(Vec::new());
        let ((tx, rx), (release, released)) = (mpsc::channel(), mpsc::channel::<()>());
        let gate_b = share();
        let waiter = threads::spawn_in_a_test(move || {
            let mut gate = gate_b;
            let turn = gate.before_work_nobody_waits_for(b, || true).unwrap();
            tx.send(turn.held.is_some()).unwrap();
            // Held until the test has seen that another work cannot take it.
            released.recv().unwrap();
        });
        thread::sleep(Duration::from_millis(200));
        assert!(rx.try_recv().is_err(), "the turn is held");
        awaited.set(vec![a.into()]);
        drop(held);
        thread::sleep(Duration::from_millis(200));
        assert!(rx.try_recv().is_err(), "an image is awaited");
        awaited.set(Vec::new());
        assert!(rx.recv_timeout(Duration::from_secs(5)).unwrap());
        assert!(take().is_none(), "one at a time");
        release.send(()).unwrap();
        waiter.join().unwrap();
        // The turn was given back when it was dropped.
        drop(take().unwrap());
        // Work that waited `IMAGE_AWAITED_FOR` for an image no longer waits for it, but still waits
        // for the turn, which work that came before it takes meanwhile.
        awaited.set(vec![a.into()]);
        let before = TURN.queue(super::mount_point(a));
        let (tx, rx) = mpsc::channel();
        let gate_b = share();
        let waiter = threads::spawn_in_a_test(move || {
            let mut gate = gate_b;
            let turn = gate.before_work_nobody_waits_for(b, || true).unwrap();
            tx.send(turn.held.is_some()).unwrap();
        });
        thread::sleep(IMAGE_AWAITED_FOR - Duration::from_secs(1));
        let held = before.take(Instant::now()).unwrap();
        thread::sleep(Duration::from_millis(1500));
        assert!(rx.try_recv().is_err(), "the turn is held");
        drop(held);
        assert!(rx.recv_timeout(Duration::from_secs(5)).unwrap());
        waiter.join().unwrap();
        awaited.set(Vec::new());
        // A holder stuck on a share is passed after `IMAGE_AWAITED_FOR`, and only by one.
        let now = Instant::now();
        let at = |later| TURN.queue(super::mount_point(a)).take(now + later);
        let stuck = at(Duration::ZERO).unwrap();
        assert!(at(Duration::from_secs(1)).is_none());
        let passing = at(IMAGE_AWAITED_FOR).unwrap();
        drop(stuck);
        assert!(
            at(IMAGE_AWAITED_FOR).is_none(),
            "the stuck one gave back no turn"
        );
        drop(passing);
        assert!(at(IMAGE_AWAITED_FOR).is_some());
    }

    /// Risk: the thumbnails and the images read ahead of a collection on a share wait behind the
    /// sum of its 2,000 sizes.
    #[test]
    fn a_loop_of_turns_lets_the_work_waiting_go_first() {
        use std::time::Duration;
        let longest = without_a_program_started(longest_wait_behind_a_loop_of_turns);
        assert!(longest < Duration::from_millis(250), "{longest:?}");
    }

    /// The longest of five waits, one after the other, while a thread takes and gives back the turn
    /// in a loop.
    fn longest_wait_behind_a_loop_of_turns() -> std::time::Duration {
        use super::{ReadsFirst, TurnHolder};
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, mpsc};
        use std::time::{Duration, Instant};
        static TURN: TurnHolder = TurnHolder::new();
        let share = || ReadsFirst {
            turns: &TURN,
            ..ReadsFirst::new(Default::default(), Default::default(), true)
        };
        let looping = Arc::new(AtomicBool::new(true));
        let (still, mut gate) = (looping.clone(), share());
        let looper = threads::spawn_in_a_test(move || {
            let is_wanted = || still.load(Ordering::Relaxed);
            while is_wanted() {
                let _turn = gate
                    .before_work_nobody_waits_for(std::path::Path::new("/share/a.jpg"), is_wanted);
                thread::sleep(Duration::from_millis(20));
            }
        });
        thread::sleep(Duration::from_millis(100));
        // Each waits for at most about one turn of the loop.
        let (tx, rx) = mpsc::channel();
        let mut gate = share();
        let waiter = threads::spawn_in_a_test(move || {
            let mut longest = Duration::ZERO;
            for _ in 0..5 {
                thread::sleep(Duration::from_millis(30));
                let began = Instant::now();
                let turn = gate
                    .before_work_nobody_waits_for(std::path::Path::new("/share/b.jpg"), || true);
                assert!(turn.is_some_and(|t| t.held.is_some()));
                longest = longest.max(began.elapsed());
            }
            tx.send(longest).unwrap();
        });
        let longest = rx.recv_timeout(Duration::from_secs(10));
        looping.store(false, Ordering::Relaxed);
        looper.join().unwrap();
        waiter.join().unwrap();
        longest.expect("the work waiting got the turn while the loop ran")
    }

    /// Risk: each hand-over leaves the share idle for about 10 ms (#293). The ticket is driven as
    /// `before_work_nobody_waits_for` drives it, without the wait for a program started, which
    /// another test may have noted.
    #[test]
    fn a_turn_given_back_is_taken_at_once() {
        use super::TurnHolder;
        use std::time::{Duration, Instant};
        static TURN: TurnHolder = TurnHolder::new();
        let mount = PathBuf::from("/share");
        let mut hand_overs = Vec::new();
        for _ in 0..20 {
            let held = TURN.queue(mount.clone()).take(Instant::now()).unwrap();
            let ticket = TURN.queue(mount.clone());
            let waiter = threads::spawn_in_a_test(move || {
                loop {
                    let at_most = Duration::from_millis(20);
                    if let Some(_turn) = ticket.take_or_wait(Instant::now(), true, at_most) {
                        return Instant::now();
                    }
                }
            });
            thread::sleep(Duration::from_millis(50));
            let given_back = Instant::now();
            drop(held);
            hand_overs.push(waiter.join().unwrap().duration_since(given_back));
        }
        hand_overs.sort();
        assert!(hand_overs[10] < Duration::from_millis(5), "{hand_overs:?}");
    }

    /// Risk: a share that stopped answering holds the work on every other share (#292), also the
    /// thumbnails of a tree's own disk beside a share mounted inside it (#264).
    #[test]
    fn each_share_has_a_turn_of_its_own() {
        use super::{ReadsFirst, TurnHolder};
        use crate::files::base::mounts::test_mount;
        use std::sync::mpsc;
        use std::time::{Duration, Instant};
        static TURN: TurnHolder = TurnHolder::new();
        let share = || {
            let dir = temp_dir();
            test_mount(&dir, Some("cifs"));
            dir
        };
        let (one, other) = (share(), share());
        let gate = || ReadsFirst {
            turns: &TURN,
            ..ReadsFirst::for_files_anywhere(&Default::default())
        };
        let held = gate().before_work_nobody_waits_for(&one.join("a.jpg"), || true);
        assert!(held.as_ref().is_some_and(|t| t.held.is_some()));
        let began = Instant::now();
        let elsewhere = gate().before_work_nobody_waits_for(&other.join("b.jpg"), || true);
        assert!(elsewhere.is_some_and(|t| t.held.is_some()));
        assert!(
            began.elapsed() < Duration::from_secs(1),
            "{:?}",
            began.elapsed()
        );
        let (tx, rx) = mpsc::channel();
        let path = one.join("c.jpg");
        let waiter = threads::spawn_in_a_test(move || {
            let turn = gate().before_work_nobody_waits_for(&path, || true);
            tx.send(turn.is_some_and(|t| t.held.is_some())).unwrap();
        });
        thread::sleep(Duration::from_millis(300));
        assert!(rx.try_recv().is_err(), "the turn of its share is held");
        drop(held);
        assert!(rx.recv_timeout(Duration::from_secs(2)).unwrap());
        waiter.join().unwrap();
        assert!(threads::lock_even_if_poisoned(&TURN.0).shares.is_empty());
        test_mount(&one, None);
        test_mount(&other, None);
    }

    /// Risk: the key loop of a listing left for another goes on looking at every remaining file
    /// (#399).
    #[test]
    fn a_stopped_gate_looks_at_no_file() {
        use super::{ImagesAwaited, ReadsFirst, Sort, SortKey};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = temp_dir();
        let file = dir.join("a.jpg");
        fs::write(&file, [0u8; 7]).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let mut gate =
            ReadsFirst::for_files_anywhere(&ImagesAwaited::default()).ended_by(stop.clone());
        assert_eq!(gate.sort_key(&file, Sort::Size), SortKey::Size(Some(7)));
        stop.store(true, Ordering::Relaxed);
        assert_eq!(gate.sort_key(&file, Sort::Size), SortKey::Size(None));
    }
}
