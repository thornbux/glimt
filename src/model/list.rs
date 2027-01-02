//! The file list with everything that holds a place in it (`List`), and the decoded images
//! (`LoadedImage`).

use crate::files::file_io::{FileFingerprint, Identity, ListedFile, is_another_file};
use crate::images::decode::HistogramCounts;
use crate::model::folder::Folder;
use crate::model::listing::{ListedName, NotShown, PlacesMoved, Rows, Types};
use crate::support::format::ShownText;
use crate::ui::file_list::RubberBand;
use eframe::egui;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// An image decoded for the view, the shown one or a neighbour read ahead.
pub(crate) struct LoadedImage {
    pub(crate) texture: egui::TextureHandle,
    /// It decides whether the texture can be kept when the file list changes.
    pub(crate) path: PathBuf,
    pub(crate) is_full_resolution: bool,
    /// After EXIF rotation.
    pub(crate) original_size: [usize; 2],
    /// The frames of an animation with their delays in ms, empty for a still image.
    pub(crate) frames: Vec<(egui::TextureHandle, u32)>,
    /// Of the first frame of an animation.
    pub(crate) histogram: Box<HistogramCounts>,
    /// Drawn behind it with `blurred_background`.
    pub(crate) blurred: egui::TextureHandle,
    /// 1 but for a multi-page TIFF.
    pub(crate) pages: usize,
    /// The box it was decoded into. It is decoded again only for a larger one.
    pub(crate) decoded_for: [u32; 2],
    /// Taken before the file was read. It tells whether the file under its name is still that one,
    /// and a turn saved into the file is refused when it is not.
    pub(crate) read: Option<FileFingerprint>,
}

impl LoadedImage {
    pub(crate) fn identity(&self) -> Identity {
        std::num::NonZeroU64::new(self.read?.0?.1)
    }

    pub(crate) fn has_transparency(&self) -> bool {
        self.histogram[4][..255].iter().any(|&n| n > 0)
    }

    /// The frame to show `t` after the image was opened. Asks for a repaint when the next is due.
    pub(crate) fn frame(
        &self,
        t: std::time::Duration,
        ctx: &egui::Context,
    ) -> &egui::TextureHandle {
        let (k, left) = self.frame_at(t);
        if let Some(left) = left {
            ctx.request_repaint_after(std::time::Duration::from_millis(left as u64));
        }
        self.frames.get(k).map_or(&self.texture, |f| &f.0)
    }

    /// The frame shown `t` after the start, and the milliseconds it still has.
    pub(crate) fn frame_at(&self, t: std::time::Duration) -> (usize, Option<u32>) {
        let total: u32 = self.frames.iter().map(|f| f.1).sum();
        let mut at = (t.as_millis() % total.max(1) as u128) as u32;
        for (k, (_, ms)) in self.frames.iter().enumerate() {
            if at < *ms {
                return (k, Some(ms - at));
            }
            at -= ms;
        }
        (0, None)
    }
}

/// A row of the list: the path of its file and the identity a listing gave it. Only the list makes
/// one, so a file picked in the list is never given another path or identity by its caller.
pub(crate) struct ListedIdentity {
    path: PathBuf,
    in_the_list: IdentityInTheList,
}

impl ListedIdentity {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// `None` when it is not known.
    pub(crate) fn identity(&self) -> Identity {
        match self.in_the_list {
            IdentityInTheList::Known(identity) => Some(identity),
            IdentityInTheList::NoneOnThisDisk
            | IdentityInTheList::ForgottenUntilListed
            | IdentityInTheList::NotListedYet => None,
        }
    }

    pub(crate) fn in_the_list(&self) -> IdentityInTheList {
        self.in_the_list
    }

    /// A test makes its files itself. One with no identity is on a disk that keeps none.
    #[cfg(test)]
    pub(crate) fn in_a_test(path: PathBuf, identity: Identity) -> ListedIdentity {
        let in_the_list =
            identity.map_or(IdentityInTheList::NoneOnThisDisk, IdentityInTheList::Known);
        ListedIdentity { path, in_the_list }
    }
}

/// What the list knows of the identity of a file it shows. A row holds only an `Identity`, so that
/// 500,000 rows take 8 bytes each, and `List` keeps apart why a few of them have none.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum IdentityInTheList {
    Known(std::num::NonZeroU64),
    /// The file system does not keep a file's inode (`DiskFacts::inodes_last`).
    NoneOnThisDisk,
    /// The name came from elsewhere than a listing: an entry of a list's file, or the file given at
    /// open. The list does not know its disk yet, so an identity looked up meanwhile still tells
    /// the file.
    NotListedYet,
    /// Glimt wrote the file anew since the listing, which may have given it another inode. Its disk
    /// keeps inodes, so an identity looked up after the write still tells the file (#348).
    ForgottenUntilListed,
}

/// A file of the list by its name and the identity its listing gave it. A place holds only for the
/// list it was taken in, so what keeps a file past that (a question that waits, a check in the
/// background) keeps a `FileId`, and finds it again with `List::places_of`. Only the list makes
/// one.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct FileId {
    name: OsString,
    identity: Identity,
}

impl FileId {
    pub(crate) fn name(&self) -> &OsStr {
        &self.name
    }

    #[cfg(test)]
    pub(crate) fn in_a_test(name: &str, identity: Identity) -> FileId {
        FileId {
            name: name.into(),
            identity,
        }
    }
}

/// What a new list carries over of what the list before it held by place.
pub(crate) enum Carry<'a> {
    /// The same files, read again or put in another order, each found by its name. The selection
    /// also goes by identity, so that a name another file has taken since is not selected.
    ByName,
    /// A part of a tree merged into the list. Each goes where the merge put its row, with no look
    /// at a name.
    Moved(&'a PlacesMoved),
    /// A folder or collection opened. Nothing is selected in it. The panes and the slideshow's last
    /// image are found by name, which only the same place opened again has.
    Opened,
}

/// The file list and everything that holds a place in it. It is made anew when the list is another
/// (`List::replacing`), so nothing indexed into one list can outlive it, and `List::remove` moves
/// the places when files are taken out. Every field is named in both, so a new field does not
/// compile until it is given its fate in each.
#[derive(Default)]
pub(crate) struct List {
    /// The file names only, which saves memory in large folders. Each row has the identity that the
    /// listing read, which tells that another file has taken the name since, and what it is sorted
    /// by in an order that looks at the files, by which a part of a tree goes into its place.
    rows: Rows,
    shown: usize,
    /// Always files the list shows, so no action acts on a file the search hides.
    selected: std::collections::BTreeSet<usize>,
    /// They come back when the search shows them again. A query typed letter by letter (`re:`
    /// before `re:IMG`) would otherwise lose them for good.
    hidden_selected: std::collections::BTreeSet<usize>,
    /// Where a Shift selection started.
    anchor: Option<usize>,
    /// Where the Shift selection made by the keys last ended, while nothing else changed the
    /// selection or the search since.
    range_end: Option<usize>,
    /// The images of the panes after the first, which shows `shown`.
    panes: Vec<usize>,
    loaded_images: HashMap<usize, LoadedImage>,
    decode_errors: HashMap<usize, ShownText>,
    /// Apart from `decode_errors`, because the screen-size version of such an image is still shown
    /// and decoded again.
    full_resolution_errors: HashMap<usize, ShownText>,
    /// The decodes asked for, each with the number of its job and its box. Only the result of that
    /// job is taken, so one asked for before the page, the look or the file changed is dropped.
    decodes_pending: HashMap<(usize, bool), (u64, PathBuf, [u32; 2])>,
    matches: Option<Vec<usize>>,
    /// Whether each file is among `matches`, by its place, so that keeping the selection to them
    /// costs one step per selected file. Empty when there is no search.
    is_match: Vec<bool>,
    /// Goes up whenever the matches are set, so what was worked out from them can tell that they
    /// are others.
    matches_version: usize,
    /// Summed in the background.
    match_size: u64,
    rubber_band: Option<RubberBand>,
    /// The images of a collection being dragged, and the place they would go.
    dragging: Option<(HashSet<usize>, Option<usize>)>,
    last_slide: usize,
    /// The files whose cells pan view draws this frame, whose thumbnails are kept also while the
    /// file list shows others.
    pan_thumbs: Vec<usize>,
    /// (bytes, mtime) by file name, `None` while the file is looked at in the background.
    sizes_and_dates: HashMap<OsString, Option<(u64, i64)>>,
    /// Goes up whenever the list changes, also only its order, so what was worked out from its
    /// places can tell that it is old.
    version: usize,
    /// The entries are the names in a list's file, not yet checked to be files, so no file
    /// operation may start. A new `List` keeps it, because a move in the collection puts the same
    /// names in another order. The whole listing clears it.
    has_unchecked_entries: bool,
    /// The names of the files that Glimt wrote anew since the listing. Their rows have no identity,
    /// which here means not yet listed. A name stays while its row has none.
    forgotten_identities: HashSet<OsString>,
    /// The file given at open, which is shown alone while its folder is listed. Its row has no
    /// identity until the whole list comes.
    shown_before_its_listing: Option<OsString>,
    /// The mark that Select Mark selected by and the selection it made, so that it selects again
    /// when the marks file is read again, unless the user has changed the selection meanwhile.
    #[cfg(feature = "marks")]
    selected_by_mark: Option<(u8, std::collections::BTreeSet<usize>)>,
}

impl List {
    /// By file name only.
    pub(crate) fn files(&self) -> &[OsString] {
        self.rows.files()
    }

    pub(crate) fn rows(&self) -> &Rows {
        &self.rows
    }

    pub(crate) fn identity(&self, i: usize) -> Identity {
        self.rows.identity(i)
    }

    /// The row at place `i` of the list of `folder`, the folder open.
    pub(crate) fn listed_identity(&self, folder: &Folder, i: usize) -> ListedIdentity {
        ListedIdentity {
            path: folder.dir().join(&self.files()[i]),
            in_the_list: self.identity_in_the_list(i),
        }
    }

    /// Image `i` as a file a write can check is still the one listed. While no listing has checked
    /// the entries, it is an unchecked entry, which no change passes.
    pub(crate) fn listed_file(&self, folder: &Folder, i: usize) -> ListedFile {
        let list_is_old = folder.list_is_old();
        match self.has_unchecked_entries {
            true => ListedFile::unchecked_entry(folder.dir().join(&self.files()[i]), list_is_old),
            false => ListedFile::new(self.listed_identity(folder, i), list_is_old),
        }
    }

    pub(crate) fn identity_in_the_list(&self, i: usize) -> IdentityInTheList {
        let name = self.files().get(i);
        let is_shown_before_its_listing =
            || name.is_some_and(|name| self.shown_before_its_listing.as_ref() == Some(name));
        let is_not_listed_yet = || self.has_unchecked_entries || is_shown_before_its_listing();
        let is_forgotten = || name.is_some_and(|name| self.forgotten_identities.contains(name));
        match self.rows.identity(i) {
            Some(identity) => IdentityInTheList::Known(identity),
            None if is_not_listed_yet() => IdentityInTheList::NotListedYet,
            None if is_forgotten() => IdentityInTheList::ForgottenUntilListed,
            None => IdentityInTheList::NoneOnThisDisk,
        }
    }

    pub(crate) fn listed_names(&self) -> Vec<ListedName> {
        self.rows.listed_names()
    }

    /// The names of `files`, a new listing, that another file has taken since this list was made.
    /// Only the names at places that differ are looked up, so a listing of 500,000 files in the
    /// same order, or with a few new ones, costs few lookups.
    pub(crate) fn names_another_file_took(&self, rows: &Rows) -> Vec<OsString> {
        let (own, files) = (self.files(), rows.files());
        let both = own.len().min(files.len());
        let mut taken: Vec<OsString> = Vec::new();
        // In one pass of comparisons.
        let mut differ: Vec<usize> = Vec::new();
        for i in 0..both {
            if own[i] != files[i] {
                differ.push(i);
            } else if is_another_file(self.identity(i), rows.identity(i)) {
                taken.push(files[i].clone());
            }
        }
        if differ.is_empty() && both == files.len() {
            return taken;
        }
        // This list's names at those places and past the end of the new listing.
        let moved: HashMap<&OsString, Identity> = (differ.iter().copied())
            .chain(both..own.len())
            .map(|i| (&own[i], self.identity(i)))
            .collect();
        let taken_since = |i: usize| {
            (moved.get(&files[i])).is_some_and(|old| is_another_file(*old, rows.identity(i)))
        };
        taken.extend(
            (differ.into_iter().chain(both..files.len()))
                .filter(|&i| taken_since(i))
                .map(|i| files[i].clone()),
        );
        taken
    }

    /// Takes the order of `rows` when they hold the files of the list, by name and identity. The
    /// list otherwise stays, with its selection and search. Returns `rows` back when they hold
    /// other files, or the same order.
    pub(crate) fn take_order_of(&mut self, rows: Rows) -> Result<(), Rows> {
        match self.rows.holds_the_files_of(&rows) {
            true => {
                self.rows = rows;
                Ok(())
            }
            false => Err(rows),
        }
    }

    /// Forgets the identities of files that Glimt wrote anew, which may have given them other
    /// inodes, until the next listing. A file that had none is on a disk that keeps none, and is
    /// not noted. The version goes up, so that rows copied before do not bring the old identities
    /// back.
    pub(crate) fn forget_identities(&mut self, names: &HashSet<&std::ffi::OsStr>) {
        let forgotten = self.rows.forget_identities(names);
        self.forgotten_identities.extend(forgotten);
        self.version += 1;
    }

    /// Notes that the file given at open has no identity because its folder's listing has not come
    /// yet.
    pub(crate) fn note_shown_before_its_listing(&mut self, name: OsString) {
        self.shown_before_its_listing = Some(name);
    }

    /// A row without an identity now has none on its disk, but for a file that the listing left out
    /// as it could not read the part that holds it.
    pub(in crate::model) fn note_listed_whole(&mut self, is_left_out: impl Fn(&OsString) -> bool) {
        self.shown_before_its_listing = (self.shown_before_its_listing.take()).filter(is_left_out);
    }

    pub(crate) fn shown(&self) -> usize {
        self.shown
    }

    pub(crate) fn selected(&self) -> &std::collections::BTreeSet<usize> {
        &self.selected
    }

    pub(crate) fn hidden_selected(&self) -> &std::collections::BTreeSet<usize> {
        &self.hidden_selected
    }

    /// An action on the selection then acts on nothing, not on the shown image in their place.
    pub(crate) fn only_hidden_selected(&self) -> bool {
        self.selected.is_empty() && !self.hidden_selected.is_empty()
    }

    pub(crate) fn selected_with_hidden(&self) -> std::collections::BTreeSet<usize> {
        self.selected
            .union(&self.hidden_selected)
            .copied()
            .collect()
    }

    /// `None` past the end of the list.
    pub(crate) fn file_id(&self, i: usize) -> Option<FileId> {
        Some(FileId {
            name: self.files().get(i)?.clone(),
            identity: self.identity(i),
        })
    }

    /// The place of each file, `None` for one the list lacks, also for a name that another file has
    /// taken. It is one pass over the names, so it is called once for each change of the list or
    /// answer, never in each frame.
    pub(crate) fn places_of(&self, ids: &[FileId]) -> Vec<Option<usize>> {
        let wanted: Vec<_> = (ids.iter())
            .map(|id| Some((&id.name, id.identity)))
            .collect();
        places_in(&self.rows, &wanted)
    }

    /// The place in `rows`, which replace this list, of the file at each of `places`. A file is
    /// found by its name alone, and the caller judges it by the file it finds.
    pub(crate) fn places_by_name_in(
        &self,
        rows: &Rows,
        places: &[usize],
        carry: &Carry,
    ) -> Vec<Option<usize>> {
        let held: Vec<(usize, Identity)> = places.iter().map(|&i| (i, None)).collect();
        self.places_in_rows(rows, &held, carry)
    }

    /// The place in `rows` of the file at each place of `held`. By name, a file with another
    /// identity than the one held is not found, and an identity of `None` finds any file of the
    /// name.
    fn places_in_rows(
        &self,
        rows: &Rows,
        held: &[(usize, Identity)],
        carry: &Carry,
    ) -> Vec<Option<usize>> {
        let name_at = |i: usize| self.files().get(i);
        match carry {
            Carry::Moved(moved) => (held.iter())
                .map(|&(i, _)| {
                    let k = moved.new_place(i)?;
                    (name_at(i).is_some() && name_at(i) == rows.files().get(k)).then_some(k)
                })
                .collect(),
            Carry::ByName | Carry::Opened => {
                let wanted: Vec<_> = (held.iter())
                    .map(|&(i, identity)| Some((name_at(i)?, identity)))
                    .collect();
                places_in(rows, &wanted)
            }
        }
    }

    pub(crate) fn range_end(&self) -> Option<usize> {
        self.range_end
    }

    pub(crate) fn panes(&self) -> &[usize] {
        &self.panes
    }

    pub(crate) fn loaded_images(&self) -> &HashMap<usize, LoadedImage> {
        &self.loaded_images
    }

    pub(crate) fn decode_errors(&self) -> &HashMap<usize, ShownText> {
        &self.decode_errors
    }

    pub(crate) fn decodes_pending(&self) -> &HashMap<(usize, bool), (u64, PathBuf, [u32; 2])> {
        &self.decodes_pending
    }

    /// `None` when there is no search.
    pub(crate) fn matches(&self) -> Option<&[usize]> {
        self.matches.as_deref()
    }

    pub(crate) fn matches_version(&self) -> usize {
        self.matches_version
    }

    /// As far as it is summed.
    pub(crate) fn match_size(&self) -> u64 {
        self.match_size
    }

    pub(crate) fn rubber_band(&self) -> Option<&RubberBand> {
        self.rubber_band.as_ref()
    }

    pub(crate) fn dragging(&self) -> Option<&(HashSet<usize>, Option<usize>)> {
        self.dragging.as_ref()
    }

    pub(crate) fn last_slide(&self) -> usize {
        self.last_slide
    }

    pub(crate) fn pan_thumbs(&self) -> &[usize] {
        &self.pan_thumbs
    }

    /// (bytes, mtime) by file name.
    pub(crate) fn sizes_and_dates(&self) -> &HashMap<OsString, Option<(u64, i64)>> {
        &self.sizes_and_dates
    }

    pub(crate) fn version(&self) -> usize {
        self.version
    }

    /// A new list of `rows` in place of `old`, which shows the file at place `shown`. What `carry`
    /// says goes to its files' places in it. Of the rest only the versions, which go up, whether
    /// the entries are unchecked, and for the same place the notes of why rows have no identity.
    /// Every field is named here, so a new field does not compile until it is given its fate.
    pub(in crate::model) fn replacing(old: &List, rows: Rows, shown: usize, carry: Carry) -> List {
        // The user picked the file, not the one that holds its name now (another window's Rename
        // Many gave it to the next photo). The panes show whatever file has the name now, as the
        // shown image does.
        let selection = (old.selected.iter().chain(&old.hidden_selected))
            .filter(|_| !matches!(carry, Carry::Opened))
            .map(|&i| (i, old.identity(i)));
        let mut held: Vec<(usize, Identity)> = selection.collect();
        let selected_count = held.len();
        held.extend(old.panes.iter().map(|&i| (i, None)));
        held.push((old.last_slide, None));
        let mut places = old.places_in_rows(&rows, &held, &carry).into_iter();
        let mut selected: Vec<usize> = places.by_ref().take(selected_count).flatten().collect();
        selected.sort_unstable();
        let panes: Vec<usize> = places.by_ref().take(old.panes.len()).flatten().collect();
        // A slideshow of one pane at a time goes on from the image it showed last, or else from the
        // last pane or the shown image.
        let last_slide = (places.next().flatten())
            .or(panes.last().copied())
            .unwrap_or(shown);
        // Without them, an image on a share that cannot be decoded is read anew for each part of a
        // tree, and holds up the reading of the tree each time.
        let carried = |errors: &HashMap<usize, ShownText>| match carry {
            Carry::Moved(_) => {
                let (at, why): (Vec<usize>, Vec<&ShownText>) = errors.iter().unzip();
                let places = old.places_by_name_in(&rows, &at, &carry).into_iter();
                (places.zip(why))
                    .filter_map(|(at, why)| Some((at?, why.clone())))
                    .collect()
            }
            Carry::ByName | Carry::Opened => HashMap::new(),
        };
        let decode_errors = carried(&old.decode_errors);
        let full_resolution_errors = carried(&old.full_resolution_errors);
        // In another folder the same name is another file.
        let (forgotten_identities, shown_before_its_listing) = match carry {
            Carry::Opened => (HashSet::new(), None),
            Carry::ByName | Carry::Moved(_) => (
                still_forgotten(&old.forgotten_identities, &rows),
                (old.shown_before_its_listing.clone())
                    .filter(|name| still_without_identity(name, &rows)),
            ),
        };
        List {
            rows,
            shown,
            selected: selected.into_iter().collect(),
            // Set by `update_search` on the new list.
            hidden_selected: BTreeSet::new(),
            anchor: None,
            range_end: None,
            panes,
            // Carried by `App::replace_list`, which checks each against the file at its new place.
            loaded_images: HashMap::new(),
            decode_errors,
            full_resolution_errors,
            decodes_pending: HashMap::new(),
            matches: None,
            is_match: Vec::new(),
            matches_version: old.matches_version + 1,
            match_size: 0,
            rubber_band: None,
            dragging: None,
            last_slide,
            pan_thumbs: Vec::new(),
            // A tree's part carries them by name (`take_listing`).
            sizes_and_dates: HashMap::new(),
            version: old.version + 1,
            has_unchecked_entries: old.has_unchecked_entries,
            forgotten_identities,
            shown_before_its_listing,
            #[cfg(feature = "marks")]
            selected_by_mark: None,
        }
    }

    pub(crate) fn has_unchecked_entries(&self) -> bool {
        self.has_unchecked_entries
    }

    pub(in crate::model) fn set_unchecked_entries(&mut self, unchecked: bool) {
        self.has_unchecked_entries = unchecked;
    }

    pub(crate) fn set_shown(&mut self, i: usize) {
        self.shown = i;
    }

    /// Renames files in place. A file keeps its identity, as a rename keeps the inode, or why it
    /// has none. Its decodes on the way go, as their answers come under the old name, and
    /// `refill_preload` asks again.
    pub(in crate::model) fn rename(&mut self, renames: &[(usize, OsString)]) -> Option<Rows> {
        for (i, _) in renames {
            self.forget_decodes_of(*i);
        }
        // All the old names go first, as a swap gives each the other's.
        let mut followed = Vec::new();
        for (i, name) in renames {
            if let Some(old) = self.rows.files().get(*i)
                && self.forgotten_identities.remove(old)
            {
                followed.push(name.clone());
            }
        }
        self.forgotten_identities.extend(followed);
        if let Some(not_listed) = &self.shown_before_its_listing
            && let Some((_, name)) =
                (renames.iter()).find(|(i, _)| self.rows.files().get(*i) == Some(not_listed))
        {
            self.shown_before_its_listing = Some(name.clone());
        }
        self.rows.rename(renames)
    }

    /// What was made for the old names (the matches, Pan view's days) is then made again.
    pub(crate) fn note_names_changed(&mut self) {
        self.version += 1;
    }

    /// For another folder, where a file of the same name is another image.
    pub(crate) fn forget_files(&mut self) {
        self.rows = Rows::default();
        self.forgotten_identities.clear();
        self.shown_before_its_listing = None;
    }

    /// Takes the files at the sorted places `removed` out of the list in one pass. What the others
    /// hold by place goes to their new places, and the shown image becomes the next file that
    /// stays. What cannot follow is let go: a Shift range, a drag, and the decodes on their way and
    /// the panes, which `refill_preload` asks for and fills again. The search runs again after it
    /// (`App::remove_indices`). Every field is named here, so a new field does not compile until it
    /// is given its fate.
    pub(crate) fn remove(&mut self, removed: &[usize]) {
        let List {
            rows,
            shown,
            selected,
            hidden_selected,
            anchor,
            range_end,
            panes,
            loaded_images,
            decode_errors,
            full_resolution_errors,
            decodes_pending,
            // The search runs again on the list as it is.
            matches: _,
            is_match: _,
            matches_version: _,
            match_size: _,
            rubber_band,
            dragging,
            last_slide,
            pan_thumbs,
            // By name, not by place.
            sizes_and_dates: _,
            version,
            has_unchecked_entries: _,
            forgotten_identities,
            shown_before_its_listing,
            #[cfg(feature = "marks")]
            selected_by_mark,
        } = self;
        let new_place = |i: usize| i - removed.partition_point(|&r| r < i);
        // Most lists have none, and a delete of 500,000 files then hashes no name.
        if !forgotten_identities.is_empty() {
            for name in removed.iter().filter_map(|&i| rows.files().get(i)) {
                forgotten_identities.remove(name);
            }
        }
        if (shown_before_its_listing.as_ref())
            .is_some_and(|name| removed.iter().any(|&i| rows.files().get(i) == Some(name)))
        {
            *shown_before_its_listing = None;
        }
        rows.remove_places(removed);
        *shown = new_place(*shown).min(rows.len().saturating_sub(1));
        // The rest of the selection stays selected.
        *selected = without_places(selected, removed);
        *hidden_selected = without_places(hidden_selected, removed);
        (*anchor, *range_end) = (None, None);
        panes.clear();
        *loaded_images = without_indices(std::mem::take(loaded_images), removed);
        *decode_errors = without_indices(std::mem::take(decode_errors), removed);
        *full_resolution_errors = without_indices(std::mem::take(full_resolution_errors), removed);
        decodes_pending.clear();
        (*rubber_band, *dragging) = (None, None);
        *last_slide = new_place(*last_slide);
        // They hold places past the end of the shorter list.
        pan_thumbs.clear();
        *version += 1;
        #[cfg(feature = "marks")]
        {
            *selected_by_mark = None;
        }
    }

    /// As `remove`, for files whose type is shown no more: they stay beside the rows, with what is
    /// known of them (`listing::NotShown`).
    pub(in crate::model) fn stop_showing(&mut self, places: &[usize]) {
        let left = self.rows.as_not_shown(places);
        let (forgotten, not_listed) = (
            self.forgotten_identities.clone(),
            self.shown_before_its_listing.clone(),
        );
        self.remove(places);
        self.rows.add_not_shown(left);
        self.forgotten_identities = forgotten;
        self.shown_before_its_listing = not_listed;
    }

    /// As `Rows::forget_keys_not_shown`.
    pub(in crate::model) fn forget_keys_not_shown(&mut self) {
        self.rows.forget_keys_not_shown();
    }

    /// For files that leave the folder, or that a listing reads anew.
    pub(crate) fn retain_not_shown(&mut self, keep: impl Fn(&Path) -> bool) {
        self.rows.retain_not_shown(|name| keep(Path::new(name)));
    }

    /// As `Rows::take_ticked`, where `ticked` holds all files of `types` in `made_of`, the files
    /// not shown that it was made of. No name is looked up when they are the same still.
    pub(in crate::model) fn take_ticked(
        &mut self,
        ticked: &mut Rows,
        made_of: Arc<NotShown>,
        types: Types,
    ) {
        let are_the_same = Arc::ptr_eq(self.rows.not_shown(), &made_of);
        // Let go of first, so that the files not shown are changed in place and not copied.
        drop(made_of);
        match are_the_same {
            true => self.rows.forget_not_shown_of(types),
            false => self.rows.take_ticked(ticked),
        }
    }

    /// While searching, whether it is a match.
    pub(crate) fn shows_file(&self, i: usize) -> bool {
        self.matches.is_none() || self.is_match.get(i).copied().unwrap_or(false)
    }

    /// Selects the files at `places` and nothing else. Those that the search hides are kept apart.
    pub(crate) fn select(&mut self, places: std::collections::BTreeSet<usize>) {
        (self.selected, self.hidden_selected) =
            places.into_iter().partition(|&i| self.shows_file(i));
    }

    #[cfg(feature = "marks")]
    pub(crate) fn note_selected_by_mark(&mut self, mark: u8) {
        self.selected_by_mark = Some((mark, self.selected.clone()));
    }

    /// The mark that Select Mark selected by, once, when the selection is still the one it made.
    #[cfg(feature = "marks")]
    pub(crate) fn take_selected_by_mark(&mut self) -> Option<u8> {
        let (mark, made) = self.selected_by_mark.take()?;
        (made == self.selected).then_some(mark)
    }

    /// Also starts a Shift selection there.
    pub(crate) fn select_one(&mut self, i: usize) {
        self.clear_selection();
        self.set_selected(i, true);
        self.anchor = Some(i);
    }

    /// Selects the file alone when it is outside the selection, as in a file manager. The shown
    /// image counts as selected only while nothing else is, also among the files the search hides.
    /// Returns whether the selection changed.
    pub(crate) fn select_on_right_click(&mut self, i: usize) -> bool {
        let others = !self.selected.is_empty() || !self.hidden_selected.is_empty();
        let outside = !self.selected.contains(&i) && (i != self.shown || others);
        if outside {
            self.select_one(i);
        }
        outside
    }

    pub(crate) fn toggle_selected(&mut self, i: usize) {
        if !self.selected.remove(&i) {
            self.set_selected(i, true);
        }
    }

    /// A file the list does not show is never selected.
    pub(crate) fn set_selected(&mut self, i: usize, on: bool) {
        match on && self.shows_file(i) {
            true => self.selected.insert(i),
            false => self.selected.remove(&i),
        };
    }

    /// Only those that the list shows.
    pub(crate) fn add_to_selection(&mut self, places: impl IntoIterator<Item = usize>) {
        for i in places {
            self.set_selected(i, true);
        }
    }

    /// Also among the files the search hides.
    pub(crate) fn clear_selection(&mut self) {
        self.selected.clear();
        self.hidden_selected.clear();
    }

    pub(crate) fn set_anchor(&mut self, i: Option<usize>) {
        self.anchor = i;
    }

    pub(crate) fn anchor_or_shown(&mut self) -> usize {
        *self.anchor.get_or_insert(self.shown)
    }

    /// `None` when the selection is no longer such a range.
    pub(crate) fn set_range_end(&mut self, i: Option<usize>) {
        self.range_end = i;
    }

    pub(crate) fn set_panes(&mut self, panes: Vec<usize>) {
        self.panes = panes;
    }

    pub(crate) fn set_last_slide(&mut self, i: usize) {
        self.last_slide = i;
    }

    /// Pane `k` after the first.
    pub(crate) fn set_pane(&mut self, k: usize, i: usize) {
        self.panes[k] = i;
    }

    /// To carry them into a new list.
    pub(crate) fn take_loaded_images(&mut self) -> HashMap<usize, LoadedImage> {
        std::mem::take(&mut self.loaded_images)
    }

    pub(crate) fn keep_loaded_image(&mut self, i: usize, loaded: LoadedImage) {
        self.loaded_images.insert(i, loaded);
    }

    pub(crate) fn forget_loaded_image(&mut self, i: usize) {
        self.loaded_images.remove(&i);
    }

    pub(crate) fn keep_loaded_images(
        &mut self,
        mut keep: impl FnMut(&usize, &LoadedImage) -> bool,
    ) {
        self.loaded_images.retain(|i, s| keep(i, s));
    }

    /// The others are decoded again to a new size.
    pub(crate) fn keep_full_resolution_only(&mut self) {
        self.loaded_images.retain(|_, s| s.is_full_resolution);
        self.decodes_pending.retain(|&(_, full), _| full);
    }

    /// Also every decode asked for and every decode error, so all are decoded again.
    pub(crate) fn forget_loaded_images(&mut self) {
        self.loaded_images.clear();
        self.decodes_pending.clear();
        self.decode_errors.clear();
        self.full_resolution_errors.clear();
    }

    pub(crate) fn ask_decode(&mut self, key: (usize, bool), job: (u64, PathBuf, [u32; 2])) {
        self.decodes_pending.insert(key, job);
    }

    /// To carry them into a new list.
    pub(crate) fn take_decodes(&mut self) -> HashMap<(usize, bool), (u64, PathBuf, [u32; 2])> {
        std::mem::take(&mut self.decodes_pending)
    }

    /// The job it was asked as, `None` when it is no longer asked for.
    pub(crate) fn take_decode(&mut self, key: (usize, bool)) -> Option<(u64, PathBuf, [u32; 2])> {
        self.decodes_pending.remove(&key)
    }

    pub(crate) fn forget_decodes_of(&mut self, i: usize) {
        self.decodes_pending.retain(|p, _| p.0 != i);
    }

    pub(crate) fn decode_failed(&mut self, i: usize, why: ShownText) {
        self.decode_errors.insert(i, why);
    }

    pub(crate) fn full_resolution_failed(&mut self, i: usize, why: ShownText) {
        self.full_resolution_errors.insert(i, why);
    }

    pub(crate) fn has_full_resolution_failed(&self, i: usize) -> bool {
        self.full_resolution_errors.contains_key(&i)
    }

    /// At both sizes, so it is tried again.
    pub(crate) fn forget_decode_error(&mut self, i: usize) {
        self.decode_errors.remove(&i);
        self.full_resolution_errors.remove(&i);
    }

    /// The selected files that the search hides are kept apart, and those it shows again are
    /// selected again. Returns whether the selection changed.
    pub(crate) fn set_matches(&mut self, matches: Option<Vec<usize>>) -> bool {
        self.is_match.clear();
        if let Some(m) = &matches {
            self.is_match.resize(self.files().len(), false);
            for &i in m {
                self.is_match[i] = true;
            }
        }
        self.matches = matches;
        self.matches_version += 1;
        // One step per selected file, not per file, as this runs at every letter typed.
        let hidden: Vec<usize> = (self.selected.iter().copied())
            .filter(|&i| !self.shows_file(i))
            .collect();
        let shown: Vec<usize> = (self.hidden_selected.iter().copied())
            .filter(|&i| self.shows_file(i))
            .collect();
        for &i in &hidden {
            self.selected.remove(&i);
            self.hidden_selected.insert(i);
        }
        for &i in &shown {
            self.hidden_selected.remove(&i);
            self.selected.insert(i);
        }
        !hidden.is_empty() || !shown.is_empty()
    }

    /// As far as it is summed.
    pub(crate) fn set_match_size(&mut self, size: u64) {
        self.match_size = size;
    }

    pub(crate) fn start_rubber_band(&mut self, band: RubberBand) {
        self.rubber_band = Some(band);
    }

    /// It ends unless it is given back with `start_rubber_band`.
    pub(crate) fn take_rubber_band(&mut self) -> Option<RubberBand> {
        self.rubber_band.take()
    }

    pub(crate) fn start_drag(&mut self, picked: HashSet<usize>) {
        self.dragging = Some((picked, None));
    }

    /// The place the dragged images would go. `None` when nothing is dragged.
    pub(crate) fn drag_target_mut(&mut self) -> Option<&mut Option<usize>> {
        self.dragging.as_mut().map(|(_, to)| to)
    }

    /// The images dragged and where they would go. `None` when nothing is dragged.
    pub(crate) fn take_drag(&mut self) -> Option<(HashSet<usize>, Option<usize>)> {
        self.dragging.take()
    }

    pub(crate) fn take_pan_thumbs(&mut self) -> Vec<usize> {
        std::mem::take(&mut self.pan_thumbs)
    }

    pub(crate) fn note_pan_thumb(&mut self, i: usize) {
        self.pan_thumbs.push(i);
    }

    pub(crate) fn remember_size_and_date(&mut self, name: OsString, d: (u64, i64)) {
        self.sizes_and_dates.insert(name, Some(d));
    }

    /// So that they are asked for once.
    pub(crate) fn note_size_and_date_asked(&mut self, name: OsString) {
        self.sizes_and_dates.insert(name, None);
    }

    pub(crate) fn forget_size_and_date_of(&mut self, name: &std::ffi::OsStr) {
        self.sizes_and_dates.remove(name);
    }

    /// To carry them to the next list of the same files.
    pub(crate) fn take_sizes_and_dates(&mut self) -> HashMap<OsString, Option<(u64, i64)>> {
        std::mem::take(&mut self.sizes_and_dates)
    }

    pub(crate) fn keep_sizes_and_dates(&mut self, read: HashMap<OsString, Option<(u64, i64)>>) {
        self.sizes_and_dates = read;
    }

    /// The rows on screen read them again.
    pub(crate) fn forget_sizes_and_dates(&mut self) {
        self.sizes_and_dates.clear();
    }
}

#[cfg(test)]
impl List {
    pub(crate) fn set_files(&mut self, files: Vec<OsString>) {
        self.rows = Rows::unsorted(files.into_iter().map(|f| (f, None)).collect());
    }

    pub(crate) fn in_a_test(rows: Vec<ListedName>) -> List {
        List::replacing(&List::default(), Rows::unsorted(rows), 0, Carry::Opened)
    }
}

/// A file of the list and its row among the search matches.
pub(crate) type FileRow = (usize, Option<usize>);

/// The names of `forgotten` whose rows still have no identity, as no listing has given them their
/// new ones yet.
fn still_forgotten(forgotten: &HashSet<OsString>, rows: &Rows) -> HashSet<OsString> {
    if forgotten.is_empty() {
        return HashSet::new();
    }
    (rows.names_without_identity())
        .filter(|&name| forgotten.contains(name))
        .cloned()
        .collect()
}

fn still_without_identity(name: &OsString, rows: &Rows) -> bool {
    (rows.names_without_identity()).any(|row| row == name)
}

/// The place in `rows` of each file of `wanted`, a name with the identity its file must have.
/// `None` for one that the rows lack or whose name another file has taken. An identity of `None`
/// finds any file of the name. The pass over the rows ends when every file is found.
fn places_in(rows: &Rows, wanted: &[Option<(&OsString, Identity)>]) -> Vec<Option<usize>> {
    let mut found = vec![None; wanted.len()];
    // The first file wanted of each name, and for each file the next one of the same name.
    let mut first: HashMap<&OsString, usize> = HashMap::with_capacity(wanted.len());
    let mut next_of_name: Vec<Option<usize>> = vec![None; wanted.len()];
    for (j, (name, _)) in (wanted.iter().enumerate().rev()).filter_map(|(j, w)| Some((j, (*w)?))) {
        next_of_name[j] = first.insert(name, j);
    }
    for (k, name) in rows.files().iter().enumerate() {
        if first.is_empty() {
            break;
        }
        let mut next = first.remove(name);
        while let Some(j) = next {
            if wanted[j].is_some_and(|(_, identity)| !is_another_file(identity, rows.identity(k))) {
                found[j] = Some(k);
            }
            next = next_of_name[j];
        }
    }
    found
}

/// The places left, moved down. It is one pass over both, so a selection of 500,000 files costs no
/// search for each.
fn without_places(places: &BTreeSet<usize>, removed: &[usize]) -> BTreeSet<usize> {
    let mut gone = removed.iter().copied().peekable();
    let mut before = 0;
    (places.iter())
        .filter_map(|&i| {
            while gone.next_if(|&r| r < i).is_some() {
                before += 1;
            }
            (gone.peek() != Some(&i)).then(|| i - before)
        })
        .collect()
}

/// As `without_places`, for what a map holds by place.
fn without_indices<T>(map: HashMap<usize, T>, removed: &[usize]) -> HashMap<usize, T> {
    map.into_iter()
        .filter_map(|(i, v)| Some((i - removed.binary_search(&i).err()?, v)))
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::model::listing;
    use crate::support::test_support::temp_dir;
    use std::collections::{BTreeSet, HashMap};

    /// Risk: pan view reads a place past the end of the shorter list, and the window crashes.
    #[test]
    fn pan_view_after_files_left_the_list_does_not_crash() {
        use crate::support::test_support::{app_on, contract_folder, wait_until};
        let dir = contract_folder();
        let (mut app, ctx) = app_on(&dir);
        wait_until(&mut app, &ctx, |app| app.list.files().len() == 2);
        app.list.note_pan_thumb(1);
        app.remove_indices(&ctx, &[0]);
        app.pan_view(&ctx);
        assert_eq!(app.list.files().len(), 1);
    }

    /// Risk: a selection moves onto other files when files before them leave the list.
    #[test]
    fn files_that_leave_the_list_keep_the_rest_of_the_selection() {
        use crate::support::test_support::app_on;
        let dir = temp_dir();
        let (mut app, ctx) = app_on(&dir);
        let names = [
            ".apple.jpg",
            "apple.jpg",
            "banana.jpg",
            "cherry.jpg",
            "cherry2.jpg",
        ];
        app.list.set_files(names.iter().map(Into::into).collect());
        app.list.select([0, 1, 3, 4].into());
        app.search.set_query("cherry");
        app.update_search(&ctx);
        app.config.show_hidden = false;
        app.leave_out_hidden_names(&ctx);
        let named = |places: &BTreeSet<usize>| -> Vec<_> {
            places
                .iter()
                .map(|&i| app.list.files()[i].clone())
                .collect()
        };
        assert_eq!(named(app.list.selected()), ["cherry.jpg", "cherry2.jpg"]);
        assert_eq!(named(app.list.hidden_selected()), ["apple.jpg"]);
    }

    /// Risk: a forgotten identity taken for a FAT card's none, or the other way round (#348).
    #[test]
    fn an_identity_forgotten_lasts_until_the_listing() {
        use super::{Carry, IdentityInTheList, IdentityInTheList::*, List};
        let id = std::num::NonZeroU64::new;
        let known = |n: u64| Known(id(n).unwrap());
        let rows = |names: &[(&str, super::Identity)]| {
            let rows = names
                .iter()
                .map(|&(name, identity)| (name.into(), identity));
            listing::Rows::unsorted(rows.collect())
        };
        let kinds = |list: &List| -> Vec<IdentityInTheList> {
            (0..list.files().len())
                .map(|i| list.identity_in_the_list(i))
                .collect()
        };
        let mut list = List {
            rows: rows(&[("a", id(1)), ("fat", None), ("b", id(2))]),
            ..Default::default()
        };
        list.forget_identities(&["a", "fat"].map(std::ffi::OsStr::new).into());
        assert_eq!(
            kinds(&list),
            [ForgottenUntilListed, NoneOnThisDisk, known(2)]
        );
        // a and b swap names, and a's forgotten identity goes with its file.
        list.rename(&[(0, "b".into()), (2, "a".into())]);
        assert_eq!(
            kinds(&list),
            [ForgottenUntilListed, NoneOnThisDisk, known(2)]
        );
        let reordered = rows(&[("fat", None), ("b", None), ("a", id(2))]);
        let reordered = List::replacing(&list, reordered, 0, Carry::ByName);
        assert_eq!(
            kinds(&reordered),
            [NoneOnThisDisk, ForgottenUntilListed, known(2)]
        );
        let listed = rows(&[("a", id(2)), ("b", id(3)), ("fat", None)]);
        let listed = List::replacing(&reordered, listed, 0, Carry::ByName);
        assert_eq!(kinds(&listed), [known(2), known(3), NoneOnThisDisk]);
        assert!(listed.forgotten_identities.is_empty());
        let opened = List::replacing(&reordered, rows(&[("b", None)]), 0, Carry::Opened);
        assert_eq!(kinds(&opened), [NoneOnThisDisk]);
        list.remove(&[0]);
        assert!(list.forgotten_identities.is_empty());
    }

    /// Risk: a file not listed yet taken for a FAT card's none, and an edit of it saved unchecked.
    #[test]
    fn a_file_shown_before_its_listing_is_not_listed_yet() {
        use super::{Carry, IdentityInTheList, IdentityInTheList::*, List};
        let rows = |names: &[&str]| {
            let rows = names.iter().map(|&name| (name.into(), None));
            listing::Rows::unsorted(rows.collect())
        };
        let kinds = |list: &List| -> Vec<IdentityInTheList> {
            (0..list.files().len())
                .map(|i| list.identity_in_the_list(i))
                .collect()
        };
        let mut list = List::replacing(&List::default(), rows(&["a"]), 0, Carry::Opened);
        list.note_shown_before_its_listing("a".into());
        assert_eq!(kinds(&list), [NotListedYet]);
        list.rename(&[(0, "b".into())]);
        let merged = List::replacing(&list, rows(&["b", "fat"]), 0, Carry::ByName);
        assert_eq!(kinds(&merged), [NotListedYet, NoneOnThisDisk]);
        let mut listed = List::replacing(&merged, rows(&["b", "fat"]), 0, Carry::ByName);
        listed.note_listed_whole(|name| name == "b");
        assert_eq!(kinds(&listed), [NotListedYet, NoneOnThisDisk]);
        listed.note_listed_whole(|name| name == "fat");
        assert_eq!(kinds(&listed), [NoneOnThisDisk, NoneOnThisDisk]);
        let opened = List::replacing(&merged, rows(&["b"]), 0, Carry::Opened);
        assert_eq!(kinds(&opened), [NoneOnThisDisk]);
        let mut left = List::replacing(&merged, rows(&["b", "fat"]), 0, Carry::ByName);
        left.remove(&[0]);
        assert_eq!(left.shown_before_its_listing, None);
        let mut entries = List::replacing(&List::default(), rows(&["c"]), 0, Carry::Opened);
        entries.set_unchecked_entries(true);
        assert_eq!(kinds(&entries), [NotListedYet]);
    }

    /// Risk: a file kept past a change of the list is found again as another file.
    #[test]
    fn places_of_finds_a_file_by_its_name_and_identity() {
        use super::FileId;
        let id = std::num::NonZeroU64::new;
        let list = super::List {
            rows: listing::Rows::unsorted(vec![
                ("a".into(), id(1)),
                ("b".into(), id(2)),
                ("c".into(), None),
            ]),
            ..Default::default()
        };
        let kept = [
            FileId::in_a_test("b", id(2)),
            FileId::in_a_test("a", id(9)),
            FileId::in_a_test("c", id(3)),
            FileId::in_a_test("d", None),
            FileId::in_a_test("b", None),
        ];
        let found = [Some(1), None, Some(2), None, Some(1)];
        assert_eq!(list.places_of(&kept), found);
    }

    #[test]
    fn without_places_shifts_down() {
        let places = BTreeSet::from([0, 1, 2, 4, 6, 7]);
        let expected = BTreeSet::from([0, 2, 3]);
        assert_eq!(super::without_places(&places, &[1, 2, 4, 5]), expected);
    }

    #[test]
    fn without_indices_shifts_down() {
        let map = HashMap::from([(1, 'a'), (2, 'b'), (4, 'c'), (6, 'd')]);
        let expected = HashMap::from([(1, 'a'), (3, 'd')]);
        assert_eq!(super::without_indices(map, &[2, 4, 5]), expected);
    }
}
