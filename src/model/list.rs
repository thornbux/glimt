//! The model of what is open: the file list with everything that holds a place in it
//! (`List`), and the decoded images (`LoadedImage`).

use crate::files::file_io::{FileFingerprint, Identity, ListedFile, is_another_file};
use crate::images::decode::HistogramCounts;
use crate::model::folder::Folder;
use crate::model::listing::{ListedName, PlacesMoved, Rows};
use crate::support::format::ShownText;
use crate::ui::file_list::RubberBand;
use eframe::egui;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// An image decoded for the view: the shown one or a neighbour read ahead, at the size shown or
/// (`is_full_resolution`) at full resolution.
pub(crate) struct LoadedImage {
    pub(crate) texture: egui::TextureHandle,
    /// The file the texture was made from; decides whether it can be kept when the file list
    /// changes.
    pub(crate) path: PathBuf,
    pub(crate) is_full_resolution: bool,
    /// Original size after EXIF rotation.
    pub(crate) original_size: [usize; 2],
    /// Frames of an animated GIF or WebP with their delays in ms; empty for a still image.
    pub(crate) frames: Vec<(egui::TextureHandle, u32)>,
    /// Of the decoded image (the first frame of an animation).
    pub(crate) histogram: Box<HistogramCounts>,
    /// Pages of a multi-page TIFF; 1 for other files.
    pub(crate) pages: usize,
    /// The box it was decoded into (`decode_box`): decoded again only for a larger one.
    pub(crate) decoded_for: [u32; 2],
    /// The fingerprint of the file it was decoded from, taken before the file was read. It
    /// tells whether the file under its name is still that one, and a turn saved into the file
    /// is refused when it is not.
    pub(crate) read: Option<FileFingerprint>,
}

impl LoadedImage {
    /// The identity of the file it was decoded from, as its folder entry gives it.
    pub(crate) fn identity(&self) -> Identity {
        std::num::NonZeroU64::new(self.read?.0?.1)
    }

    /// Whether any pixel of the (first) frame is less than opaque.
    pub(crate) fn has_transparency(&self) -> bool {
        self.histogram[4][..255].iter().any(|&n| n > 0)
    }

    /// The frame to show `t` after the image was opened; asks for a repaint when the next is due.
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

/// A row of the list: the path of its file and the identity a listing gave it
/// (`List::listed_identity`). Only the list makes one, from its own row, so a file picked in the
/// list (`ListedFile::new`) is never given another path or identity, or none, by its caller, and
/// what is judged by the list's row (`ListedFile::read_for_an_edit`, `ListedFile::settled_on`)
/// is judged only by the row of its own path.
pub(crate) struct ListedIdentity {
    path: PathBuf,
    in_the_list: IdentityInTheList,
}

impl ListedIdentity {
    /// The path of the row's file.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Returns the identity the listing gave the file, or `None` when it is not known.
    pub(crate) fn identity(&self) -> Identity {
        match self.in_the_list {
            IdentityInTheList::Known(identity) => Some(identity),
            IdentityInTheList::NoneOnThisDisk
            | IdentityInTheList::ForgottenUntilListed
            | IdentityInTheList::NotListedYet => None,
        }
    }

    /// Returns what the list knows of the file's identity.
    pub(crate) fn in_the_list(&self) -> IdentityInTheList {
        self.in_the_list
    }

    /// The file at `path` known by `identity` in a test, which makes its files itself. A file
    /// with none is on a disk that keeps no identities.
    #[cfg(test)]
    pub(crate) fn in_a_test(path: PathBuf, identity: Identity) -> ListedIdentity {
        let in_the_list =
            identity.map_or(IdentityInTheList::NoneOnThisDisk, IdentityInTheList::Known);
        ListedIdentity { path, in_the_list }
    }
}

/// What the list knows of the identity of a file it shows. A row of the list holds only an
/// `Identity`, so that 500,000 rows take 8 bytes each. `List` keeps apart the few names it
/// forgot the identity of (`List::forget_identities`), and the rows that no listing has given an
/// identity yet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum IdentityInTheList {
    /// The identity its folder entry gave the file at the listing.
    Known(std::num::NonZeroU64),
    /// None, because the listing found that the file's file system does not keep a file's inode
    /// (`DiskFacts::inodes_last`).
    NoneOnThisDisk,
    /// None, because the name came from elsewhere than a listing, and no listing has given the
    /// file its identity yet. An entry of a list's file that no listing has checked is one
    /// (`List::has_unchecked_entries`), and so is the file given at open, which is shown alone
    /// while its folder is listed (`List::note_shown_before_its_listing`). The list does not know
    /// its disk yet, so an identity looked up meanwhile still tells the file.
    NotListedYet,
    /// None until the next listing, because Glimt wrote the file anew since (a turn saved, a
    /// tool's change), which may have given it another inode. Its disk keeps inodes, as the
    /// listing knew one, so an identity looked up after the write still tells the file (#348).
    ForgottenUntilListed,
}

/// A file of the list by its name and the identity its listing gave it. A place in the list
/// holds only for the list it was taken in, so what keeps a file past that (a question that
/// waits for its answer, a check in the background) keeps a `FileId`, and finds the file again
/// in the list of the moment with `List::places_of`. Only the list makes one (`List::file_id`),
/// so its identity is always the listing's.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct FileId {
    name: OsString,
    identity: Identity,
}

impl FileId {
    /// The file's name in the list.
    pub(crate) fn name(&self) -> &OsStr {
        &self.name
    }

    /// The file `name` with the identity `identity`, in a test, which makes its files itself.
    #[cfg(test)]
    pub(crate) fn in_a_test(name: &str, identity: Identity) -> FileId {
        FileId {
            name: name.into(),
            identity,
        }
    }
}

/// What a new list carries over of what the list before it held by place: the selection, the
/// panes and the image a slideshow showed last (`List::replacing`), and the decoded images and
/// the decodes on their way (`App::replace_list`).
pub(crate) enum Carry<'a> {
    /// The same files, read again or put in another order. Each is found again by its name. The
    /// selection also by its identity, so that a name another file has taken since is not
    /// selected.
    ByName,
    /// A part of a tree merged into the list (`Rows::merged`). Each goes where the merge put its
    /// row, with no look at a name, as the part brought only names the list lacked.
    Moved(&'a PlacesMoved),
    /// A folder or collection opened. Nothing is selected in it. The panes and the image a
    /// slideshow showed last are found again by name, which only the same folder or collection
    /// opened again has.
    Opened,
}

/// The file list and everything that holds a place in it: made anew when the list is another
/// (`List::replacing`), so nothing indexed into one list can outlive it. What follows a file
/// from one list to the next (the shown image, the selection, the panes, the decoded images) is
/// carried over by its name and identity there. When files are taken out of the list in place,
/// what holds a place goes to its file's new place in `List::remove`. Every field is named in
/// both, so a new field does not compile until it is given its fate in each.
#[derive(Default)]
pub(crate) struct List {
    /// The images in `dir`, file name only (the full path is built on demand by `path`), which
    /// saves memory in large folders, where the path would otherwise be repeated for every
    /// file. Each row has the identity of its file as the listing read it, which tells that
    /// another file has taken the name since: what was read of the old file is then dropped,
    /// and a write of the name is refused. The rows hold the order they are in, and in an order
    /// that looks at the files each row's time, size or EXIF date in that order, by which a
    /// part of a tree goes into its place with no look at a file (`Rows`).
    rows: Rows,
    shown: usize,
    /// Selected files (Ctrl/Shift+click in the file list) that Delete acts on. They are always
    /// files the list shows, so while searching they are matches only. No action then acts on
    /// a file the search hides.
    selected: std::collections::BTreeSet<usize>,
    /// The selected files that the search hides. They are kept apart from `selected`, so no
    /// action acts on them, and they come back when the search shows them again. A query typed
    /// letter by letter (`re:` before `re:IMG`) would otherwise lose them for good.
    hidden_selected: std::collections::BTreeSet<usize>,
    /// Where a Shift selection started (file index).
    anchor: Option<usize>,
    /// Where the Shift selection made by the keys last ended (file index), while nothing else
    /// changed the selection or the search since: the selection is then that range.
    range_end: Option<usize>,
    /// The images of a layout's panes after the first, which shows `shown`.
    panes: Vec<usize>,
    loaded_images: HashMap<usize, LoadedImage>,
    decode_errors: HashMap<usize, ShownText>,
    /// Why the full-resolution decode of images failed, by their places in the list. It is kept
    /// apart from `decode_errors`, because the screen-size version of such an image is still
    /// shown and decoded again. Only full resolution is not asked for again.
    full_resolution_errors: HashMap<usize, ShownText>,
    /// The decodes asked for, each with the number of its job and the box it was asked for in.
    /// Only the result of that job is taken, so one asked for before the page, the look or the
    /// file changed is dropped. A new list carries them by name, as the decoded images.
    decodes_pending: HashMap<(usize, bool), (u64, PathBuf, [u32; 2])>,
    matches: Option<Vec<usize>>,
    /// Whether each file is among `matches`, by its place, so the selection can be kept to the
    /// files shown in one step per selected file. Empty when there is no search.
    is_match: Vec<bool>,
    /// Goes up whenever the search's matches are set, so what was worked out from them (the
    /// slideshow's plan) can tell that they are others.
    matches_version: usize,
    /// Total size of the search matches, summed in the background like `total_size`.
    match_size: u64,
    /// A rectangle being dragged in the icon grid to select.
    rubber_band: Option<RubberBand>,
    /// Images of a collection being dragged in the file list, and the place they would go.
    dragging: Option<(HashSet<usize>, Option<usize>)>,
    last_slide: usize,
    /// The files whose cells pan view draws this frame: their thumbnails are made and kept,
    /// also while the file list shows others.
    pan_thumbs: Vec<usize>,
    /// File list size and date columns: (bytes, mtime) by file name. It is `None` while the
    /// file is looked at in the background.
    sizes_and_dates: HashMap<OsString, Option<(u64, i64)>>,
    /// Goes up whenever the file list changes, so what was worked out from its indices can tell
    /// that it is old, also when the list kept its length (another order).
    version: usize,
    /// The entries are the names in a list's file, not yet checked to be files, so no file
    /// operation may start. A new `List` keeps it, because a move in the collection puts the
    /// same names in another order. The whole listing clears it, and so
    /// does another folder opened.
    has_unchecked_entries: bool,
    /// The names of the files whose identity the list knew and forgot, because Glimt wrote them
    /// anew since the listing (`forget_identities`). Their rows have none, which on their disk
    /// means not yet listed, not none at all. A name stays here while its row has no identity,
    /// so the listing that gives the row its new one ends it, and another folder opened ends
    /// them all.
    forgotten_identities: HashSet<OsString>,
    /// The name of the file given at open (`glimt photo.jpg`, the file manager), which is shown
    /// alone at once while its folder is listed. Its row has no identity until the listing's
    /// whole list comes (`note_listed_whole`), which means not listed yet, not none on its disk.
    /// It follows a rename, and goes when its row leaves the list or another folder opens.
    shown_before_its_listing: Option<OsString>,
    /// The mark that Select Mark selected by and the selection it made, kept while the marks
    /// file is read again, so that it selects again by the marks read only when the user has
    /// not changed the selection meanwhile.
    #[cfg(feature = "marks")]
    selected_by_mark: Option<(u8, std::collections::BTreeSet<usize>)>,
}

impl List {
    /// The images in `dir`, by file name only.
    pub(crate) fn files(&self) -> &[OsString] {
        self.rows.files()
    }

    /// The rows of the list: the names with their identities, in the order they are in, and in
    /// an order that looks at the files with what each is sorted by.
    pub(crate) fn rows(&self) -> &Rows {
        &self.rows
    }

    /// Returns the identity of the file at place `i` as it was listed, or `None` when it is not
    /// known.
    pub(crate) fn identity(&self, i: usize) -> Identity {
        self.rows.identity(i)
    }

    /// Returns the row at place `i` of the list of `folder`, the folder open: the path of its file
    /// and the identity it was listed with, for a file picked in the list (`ListedFile::new`)
    /// and for what is judged by the row of its file.
    pub(crate) fn listed_identity(&self, folder: &Folder, i: usize) -> ListedIdentity {
        ListedIdentity {
            path: folder.dir().join(&self.files()[i]),
            in_the_list: self.identity_in_the_list(i),
        }
    }

    /// Image `i` of the list of `folder`, the folder open, as a file a write can check is still
    /// the one listed (`ListedFile::check`). While no listing has checked the list's entries (a
    /// saved list's rows, a collection's entries), it is an unchecked entry, which no change
    /// passes.
    pub(crate) fn listed_file(&self, folder: &Folder, i: usize) -> ListedFile {
        let list_is_old = folder.list_is_old();
        match self.has_unchecked_entries {
            true => ListedFile::unchecked_entry(folder.dir().join(&self.files()[i]), list_is_old),
            false => ListedFile::new(self.listed_identity(folder, i), list_is_old),
        }
    }

    /// Returns what the list knows of the identity of the file at place `i`: the identity it
    /// was listed with, or why a row without one has none: not listed yet, forgotten since the
    /// listing, or none on its disk.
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

    /// Returns the files with their identities, in the list's order, to put in another order.
    pub(crate) fn listed_names(&self) -> Vec<ListedName> {
        self.rows.listed_names()
    }

    /// Returns the names of `files`, a new listing, that another file has taken since this list
    /// was made: a name of both whose identities are known and differ. The names at the same
    /// places are compared in one pass, and only those at places that differ are looked up, so
    /// a listing of 500,000 files in the same order costs no lookup, and nor does each place
    /// after a few names shuffled in, as a tree's part in random order puts them. Before, every
    /// name after the first place that differed was looked up.
    pub(crate) fn names_another_file_took(&self, rows: &Rows) -> Vec<OsString> {
        let (own, files) = (self.files(), rows.files());
        let both = own.len().min(files.len());
        let mut taken: Vec<OsString> = Vec::new();
        // The places of both where the names differ, in one pass of comparisons.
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
        // This list's names at those places and past the end of the new listing, by name.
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

    /// Takes the order of `rows`, and in an order that looks at the files what each row is
    /// sorted by, when `rows` hold the files of the list, in its order and with the identities
    /// it knows them by. A name that another file has taken counts as another file. The list
    /// stays the same list otherwise, with its selection and search. Returns `rows` back when
    /// they hold other files, or the same ones in another order.
    pub(crate) fn take_order_of(&mut self, rows: Rows) -> Result<(), Rows> {
        match self.rows.holds_the_files_of(&rows) {
            true => {
                self.rows = rows;
                Ok(())
            }
            false => Err(rows),
        }
    }

    /// Forgets the identities of the files named `names`, because Glimt wrote them anew (a
    /// turn saved, a tool's change), which may have given them other inodes. The listing that
    /// follows gives them their new ones. It is one pass over the list. A file that had one is
    /// noted as forgotten until then, apart from a file on a disk that keeps none. The version
    /// goes up, so that rows copied before (a sort in a thread, a listing's) do not bring the
    /// old identities back.
    pub(crate) fn forget_identities(&mut self, names: &HashSet<&std::ffi::OsStr>) {
        let forgotten = self.rows.forget_identities(names);
        self.forgotten_identities.extend(forgotten);
        self.version += 1;
    }

    /// Notes that the file named `name`, given at open and shown alone, has no identity because
    /// its folder's listing has not come yet (`IdentityInTheList::NotListedYet`).
    pub(crate) fn note_shown_before_its_listing(&mut self, name: OsString) {
        self.shown_before_its_listing = Some(name);
    }

    /// Notes that a whole listing gave every row the identity its disk gives it, so that a row
    /// without one now has none on its disk.
    pub(in crate::model) fn note_listed_whole(&mut self) {
        self.shown_before_its_listing = None;
    }

    /// The place of the shown image in the list.
    pub(crate) fn shown(&self) -> usize {
        self.shown
    }

    /// The selected files, by their places in the list.
    pub(crate) fn selected(&self) -> &std::collections::BTreeSet<usize> {
        &self.selected
    }

    /// Returns the selected files that the search hides, kept apart until it shows them again.
    pub(crate) fn hidden_selected(&self) -> &std::collections::BTreeSet<usize> {
        &self.hidden_selected
    }

    /// Returns whether every selected file is one the search hides. An action on the
    /// selection then acts on nothing, not on the shown image in their place.
    pub(crate) fn only_hidden_selected(&self) -> bool {
        self.selected.is_empty() && !self.hidden_selected.is_empty()
    }

    /// Returns the selected files together with those the search hides, which a new list selects
    /// again by name and a rectangle drawn with Ctrl adds to.
    pub(crate) fn selected_with_hidden(&self) -> std::collections::BTreeSet<usize> {
        self.selected
            .union(&self.hidden_selected)
            .copied()
            .collect()
    }

    /// Returns the file at place `i` by its name and identity, to find it again after the list
    /// has changed, or `None` past the end of the list.
    pub(crate) fn file_id(&self, i: usize) -> Option<FileId> {
        Some(FileId {
            name: self.files().get(i)?.clone(),
            identity: self.identity(i),
        })
    }

    /// Returns the place in the list of each file of `ids`, or `None` for one the list lacks,
    /// also for a name that another file has taken since its id was made. This is the one way
    /// from a file kept past a change of the list back to a place. It is one pass over the
    /// names, so it is called once for each change of the list or answer, never in each frame.
    pub(crate) fn places_of(&self, ids: &[FileId]) -> Vec<Option<usize>> {
        let wanted: Vec<_> = (ids.iter())
            .map(|id| Some((&id.name, id.identity)))
            .collect();
        places_in(&self.rows, &wanted)
    }

    /// Returns the place in `rows`, the rows of a list that replaces this one, of the file at
    /// each of `places` in this one, as `carry` says, or `None` for one that `rows` lack. A file
    /// is found by its name alone, also when another file has taken it since. The caller judges
    /// what it carries by the file it finds (`App::replace_list`).
    pub(crate) fn places_by_name_in(
        &self,
        rows: &Rows,
        places: &[usize],
        carry: &Carry,
    ) -> Vec<Option<usize>> {
        let held: Vec<(usize, Identity)> = places.iter().map(|&i| (i, None)).collect();
        self.places_in_rows(rows, &held, carry)
    }

    /// Returns the place in `rows`, the rows of a list that replaces this one, of the file at
    /// each place of `held` in this one, or `None` for one that `rows` lack. Through where a
    /// part moved the rows (`Carry::Moved`) each takes a few comparisons. Otherwise each is
    /// found by its name, and a name whose file is not the identity held with it is not found.
    /// An identity of `None` finds any file of the name.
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

    /// Where the Shift selection made by the keys last ended.
    pub(crate) fn range_end(&self) -> Option<usize> {
        self.range_end
    }

    /// The images of a layout's panes after the first.
    pub(crate) fn panes(&self) -> &[usize] {
        &self.panes
    }

    /// The decoded images, by their places in the list.
    pub(crate) fn loaded_images(&self) -> &HashMap<usize, LoadedImage> {
        &self.loaded_images
    }

    /// Why images could not be decoded, by their places in the list.
    pub(crate) fn decode_errors(&self) -> &HashMap<usize, ShownText> {
        &self.decode_errors
    }

    /// The decodes asked for and not yet answered.
    pub(crate) fn decodes_pending(&self) -> &HashMap<(usize, bool), (u64, PathBuf, [u32; 2])> {
        &self.decodes_pending
    }

    /// The search matches, by their places in the list. Returns `None` when there is no
    /// search.
    pub(crate) fn matches(&self) -> Option<&[usize]> {
        self.matches.as_deref()
    }

    /// The version of the search's matches, which goes up whenever they are set.
    pub(crate) fn matches_version(&self) -> usize {
        self.matches_version
    }

    /// The total size of the search matches, as far as it is summed.
    pub(crate) fn match_size(&self) -> u64 {
        self.match_size
    }

    /// The rectangle being dragged in the icon grid, if one is.
    pub(crate) fn rubber_band(&self) -> Option<&RubberBand> {
        self.rubber_band.as_ref()
    }

    /// The images of a collection being dragged, and the place they would go.
    pub(crate) fn dragging(&self) -> Option<&(HashSet<usize>, Option<usize>)> {
        self.dragging.as_ref()
    }

    /// The image a slideshow of several panes showed last.
    pub(crate) fn last_slide(&self) -> usize {
        self.last_slide
    }

    /// The files whose cells pan view draws this frame.
    pub(crate) fn pan_thumbs(&self) -> &[usize] {
        &self.pan_thumbs
    }

    /// The size and date columns, as (bytes, mtime) by file name.
    pub(crate) fn sizes_and_dates(&self) -> &HashMap<OsString, Option<(u64, i64)>> {
        &self.sizes_and_dates
    }

    /// The list's version, which goes up whenever the list changes.
    pub(crate) fn version(&self) -> usize {
        self.version
    }

    /// A new list of `rows` in place of `old`, which shows the file at place `shown`. The
    /// selection, the panes and the image a slideshow showed last go to their files' places in
    /// it, as `carry` says, in one pass over the names or none. Of the rest of `old`, only its
    /// versions, which go up, so that what was worked out from the old places can tell that it
    /// is old, and whether its entries are still unchecked. For the same folder or collection, it
    /// also keeps the names whose identity it forgot and the name of the file shown before its
    /// listing, while the new rows still have them without an identity. Every field is named
    /// here, so a new field does not compile until it is given its fate.
    pub(in crate::model) fn replacing(old: &List, rows: Rows, shown: usize, carry: Carry) -> List {
        // The selected files keep their identities, so that a name another file has taken
        // since is not selected. The user picked the file it held, not the one that holds it
        // now (another window's Rename Many gave the name to the next photo). The panes show
        // whatever file has the name now, as the shown image does.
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
        // A slideshow of one pane at a time goes on from the image it showed last, or else from
        // the last pane or the shown image.
        let last_slide = (places.next().flatten())
            .or(panes.last().copied())
            .unwrap_or(shown);
        // A file of another folder or collection with the same name is another file.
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
            // The search, which runs again on the new list (`update_search`), sets the selected
            // files it hides apart again.
            hidden_selected: BTreeSet::new(),
            anchor: None,
            range_end: None,
            panes,
            // `App::replace_list` carries the decoded images and the decodes on their way, as it
            // checks each against the file at its new place.
            loaded_images: HashMap::new(),
            // An image that could not be decoded is decoded again.
            decode_errors: HashMap::new(),
            full_resolution_errors: HashMap::new(),
            decodes_pending: HashMap::new(),
            // The search runs again on the new list.
            matches: None,
            is_match: Vec::new(),
            matches_version: old.matches_version + 1,
            match_size: 0,
            rubber_band: None,
            dragging: None,
            last_slide,
            // Pan view names its cells again in its next frame.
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

    /// Whether the entries are a list's names not yet checked to be files.
    pub(crate) fn has_unchecked_entries(&self) -> bool {
        self.has_unchecked_entries
    }

    /// Marks the entries as a list's names not yet checked to be files, or as checked.
    pub(in crate::model) fn set_unchecked_entries(&mut self, unchecked: bool) {
        self.has_unchecked_entries = unchecked;
    }

    /// Shows the image at place `i`.
    pub(crate) fn set_shown(&mut self, i: usize) {
        self.shown = i;
    }

    /// Gives the file at place `i` the name `name`, because it was renamed or moved within the
    /// list. It keeps its identity, as a rename keeps the inode, and an identity forgotten since
    /// the listing stays forgotten under its new name. A file not listed yet stays so too. Its
    /// decodes on the way go, as their answers come under the old name and are dropped, and the
    /// window asks for it again under the new one (`refill_preload`).
    pub(in crate::model) fn rename(&mut self, renames: &[(usize, OsString)]) -> Option<Rows> {
        for (i, _) in renames {
            self.forget_decodes_of(*i);
        }
        // All the old names go before the new ones come, as a swap gives each the other's.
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

    /// Marks the list as another, because names in it changed in place. What was made for the
    /// old names (the matches, Pan view's days) is then made again.
    pub(crate) fn note_names_changed(&mut self) {
        self.version += 1;
    }

    /// Forgets the files, because another folder opens, where a file of the same name is
    /// another image.
    pub(crate) fn forget_files(&mut self) {
        self.rows = Rows::default();
        self.forgotten_identities.clear();
        self.shown_before_its_listing = None;
    }

    /// Takes the files at the sorted places `removed` out of the list in one pass. What the
    /// others hold by place goes to their new places: the shown image (the next file that stays
    /// when it is one of them), the selection, the decoded images and their errors, and the
    /// image a slideshow showed last. The panes are cleared, so `refill_preload` fills them again
    /// from the list as it is. What cannot follow its files so is let go: the anchor and the end
    /// of a Shift range, a rectangle or a collection drag, the decodes on their way, which
    /// `refill_preload` asks for again, and the selection Select Mark made. The search runs
    /// again after it (`App::remove_indices`), and the version goes up. Every field is named
    /// here, so a new field does not compile until it is given its fate.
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
            // These are by name, not by place.
            sizes_and_dates: _,
            version,
            has_unchecked_entries: _,
            forgotten_identities,
            shown_before_its_listing,
            #[cfg(feature = "marks")]
            selected_by_mark,
        } = self;
        let new_place = |i: usize| i - removed.partition_point(|&r| r < i);
        // A name taken out has no row left whose identity was forgotten. Most lists have none,
        // and a delete of 500,000 files then hashes no name.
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
        // The rest of the selection stays selected. Before, files that left the list (Show
        // Hidden Files turned off, a type left out, a delete or move of some of them) took the
        // whole selection with them.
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
        // The cells pan view drew are named again in its next frame. Before, they were kept, and
        // pan view read a place past the end of the shorter list, and the window crashed.
        pan_thumbs.clear();
        *version += 1;
        #[cfg(feature = "marks")]
        {
            *selected_by_mark = None;
        }
    }

    /// Returns whether the list shows the file at `i`. While searching, that is whether the
    /// file is a match.
    pub(crate) fn shows_file(&self, i: usize) -> bool {
        self.matches.is_none() || self.is_match.get(i).copied().unwrap_or(false)
    }

    /// Selects the files at `places` and nothing else. Those that the search hides are kept
    /// apart in `hidden_selected` until it shows them.
    pub(crate) fn select(&mut self, places: std::collections::BTreeSet<usize>) {
        (self.selected, self.hidden_selected) =
            places.into_iter().partition(|&i| self.shows_file(i));
    }

    /// Notes that the selection now is the one Select Mark made for `mark`.
    #[cfg(feature = "marks")]
    pub(crate) fn note_selected_by_mark(&mut self, mark: u8) {
        self.selected_by_mark = Some((mark, self.selected.clone()));
    }

    /// Returns the mark that Select Mark selected by, once, when the selection is still the
    /// one it made. Returns `None` when the user changed it since, or when none was noted.
    #[cfg(feature = "marks")]
    pub(crate) fn take_selected_by_mark(&mut self) -> Option<u8> {
        let (mark, made) = self.selected_by_mark.take()?;
        (made == self.selected).then_some(mark)
    }

    /// Selects the file at `i` alone, and starts a Shift selection there.
    pub(crate) fn select_one(&mut self, i: usize) {
        self.clear_selection();
        self.set_selected(i, true);
        self.anchor = Some(i);
    }

    /// A right-click on the file at `i`. It selects that file alone when it is outside the
    /// selection, as in a file manager, so the menu acts on it. The shown image counts as
    /// selected only while nothing else is, also among the files the search hides. Returns
    /// whether the selection changed.
    pub(crate) fn select_on_right_click(&mut self, i: usize) -> bool {
        let others = !self.selected.is_empty() || !self.hidden_selected.is_empty();
        let outside = !self.selected.contains(&i) && (i != self.shown || others);
        if outside {
            self.select_one(i);
        }
        outside
    }

    /// Selects the file at `i`, or takes it out of the selection when it was in it.
    pub(crate) fn toggle_selected(&mut self, i: usize) {
        if !self.selected.remove(&i) {
            self.set_selected(i, true);
        }
    }

    /// Selects the file at `i` too when `on` is true and the list shows it, and takes it out of
    /// the selection otherwise.
    pub(crate) fn set_selected(&mut self, i: usize, on: bool) {
        match on && self.shows_file(i) {
            true => self.selected.insert(i),
            false => self.selected.remove(&i),
        };
    }

    /// Adds those of the files at `places` that the list shows to the selection.
    pub(crate) fn add_to_selection(&mut self, places: impl IntoIterator<Item = usize>) {
        for i in places {
            self.set_selected(i, true);
        }
    }

    /// Selects nothing, also among the files the search hides.
    pub(crate) fn clear_selection(&mut self) {
        self.selected.clear();
        self.hidden_selected.clear();
    }

    /// Starts a Shift selection at `i`, or at nothing.
    pub(crate) fn set_anchor(&mut self, i: Option<usize>) {
        self.anchor = i;
    }

    /// Where a Shift selection started. When none has, it starts at the shown image.
    pub(crate) fn anchor_or_shown(&mut self) -> usize {
        *self.anchor.get_or_insert(self.shown)
    }

    /// Notes where the Shift selection made by the keys ended, or that the selection is no
    /// longer such a range.
    pub(crate) fn set_range_end(&mut self, i: Option<usize>) {
        self.range_end = i;
    }

    /// Sets the images of a layout's panes after the first.
    pub(crate) fn set_panes(&mut self, panes: Vec<usize>) {
        self.panes = panes;
    }

    /// Notes the image a slideshow of several panes showed last.
    pub(crate) fn set_last_slide(&mut self, i: usize) {
        self.last_slide = i;
    }

    /// Shows the image at place `i` in pane `k` after the first.
    pub(crate) fn set_pane(&mut self, k: usize, i: usize) {
        self.panes[k] = i;
    }

    /// Takes the decoded images, by their places, to carry them into a new list by name.
    pub(crate) fn take_loaded_images(&mut self) -> HashMap<usize, LoadedImage> {
        std::mem::take(&mut self.loaded_images)
    }

    /// Keeps the decoded image `loaded` at place `i`.
    pub(crate) fn keep_loaded_image(&mut self, i: usize, loaded: LoadedImage) {
        self.loaded_images.insert(i, loaded);
    }

    /// Lets go of the decoded image at place `i`.
    pub(crate) fn forget_loaded_image(&mut self, i: usize) {
        self.loaded_images.remove(&i);
    }

    /// Keeps only the decoded images for which `keep` says so.
    pub(crate) fn keep_loaded_images(
        &mut self,
        mut keep: impl FnMut(&usize, &LoadedImage) -> bool,
    ) {
        self.loaded_images.retain(|i, s| keep(i, s));
    }

    /// Keeps only the images decoded at full resolution, and the decodes at full resolution
    /// asked for, so the others are decoded again to a new size.
    pub(crate) fn keep_full_resolution_only(&mut self) {
        self.loaded_images.retain(|_, s| s.is_full_resolution);
        self.decodes_pending.retain(|&(_, full), _| full);
    }

    /// Lets go of every decoded image, every decode asked for and every decode error, so all
    /// are decoded again.
    pub(crate) fn forget_loaded_images(&mut self) {
        self.loaded_images.clear();
        self.decodes_pending.clear();
        self.decode_errors.clear();
        self.full_resolution_errors.clear();
    }

    /// Notes that decode `key` was asked for, as `job`.
    pub(crate) fn ask_decode(&mut self, key: (usize, bool), job: (u64, PathBuf, [u32; 2])) {
        self.decodes_pending.insert(key, job);
    }

    /// Takes every decode asked for, by its place, to carry them into a new list by name.
    pub(crate) fn take_decodes(&mut self) -> HashMap<(usize, bool), (u64, PathBuf, [u32; 2])> {
        std::mem::take(&mut self.decodes_pending)
    }

    /// Takes decode `key` as answered. Returns the job it was asked as, or `None` when it is no
    /// longer asked for.
    pub(crate) fn take_decode(&mut self, key: (usize, bool)) -> Option<(u64, PathBuf, [u32; 2])> {
        self.decodes_pending.remove(&key)
    }

    /// Forgets the decodes asked for of the image at place `i`.
    pub(crate) fn forget_decodes_of(&mut self, i: usize) {
        self.decodes_pending.retain(|p, _| p.0 != i);
    }

    /// Notes why the image at place `i` could not be decoded.
    pub(crate) fn decode_failed(&mut self, i: usize, why: ShownText) {
        self.decode_errors.insert(i, why);
    }

    /// Notes why the image at place `i` could not be decoded at full resolution.
    pub(crate) fn full_resolution_failed(&mut self, i: usize, why: ShownText) {
        self.full_resolution_errors.insert(i, why);
    }

    /// Returns whether the full-resolution decode of the image at place `i` failed.
    pub(crate) fn has_full_resolution_failed(&self, i: usize) -> bool {
        self.full_resolution_errors.contains_key(&i)
    }

    /// Forgets why the image at place `i` could not be decoded, at the size shown and at full
    /// resolution, so it is tried again.
    pub(crate) fn forget_decode_error(&mut self, i: usize) {
        self.decode_errors.remove(&i);
        self.full_resolution_errors.remove(&i);
    }

    /// Sets the search matches, or `None` when there is no search. The selected files that the
    /// search hides are kept apart, and those it shows again are selected again. Returns whether
    /// the selection changed.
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

    /// Sets the total size of the search matches, as far as it is summed.
    pub(crate) fn set_match_size(&mut self, size: u64) {
        self.match_size = size;
    }

    /// Starts dragging a rectangle in the icon grid.
    pub(crate) fn start_rubber_band(&mut self, band: RubberBand) {
        self.rubber_band = Some(band);
    }

    /// Takes the rectangle being dragged, to change it as the pointer moves. It ends unless it
    /// is given back with `start_rubber_band`.
    pub(crate) fn take_rubber_band(&mut self) -> Option<RubberBand> {
        self.rubber_band.take()
    }

    /// Starts dragging the images of a collection at `picked`.
    pub(crate) fn start_drag(&mut self, picked: HashSet<usize>) {
        self.dragging = Some((picked, None));
    }

    /// The place the dragged images would go, to change it as the pointer moves. Returns
    /// `None` when nothing is dragged.
    pub(crate) fn drag_target_mut(&mut self) -> Option<&mut Option<usize>> {
        self.dragging.as_mut().map(|(_, to)| to)
    }

    /// Ends the drag, and returns the images dragged and where they would go. Returns `None`
    /// when nothing is dragged.
    pub(crate) fn take_drag(&mut self) -> Option<(HashSet<usize>, Option<usize>)> {
        self.dragging.take()
    }

    /// Takes the files whose cells pan view drew, so it can draw them again.
    pub(crate) fn take_pan_thumbs(&mut self) -> Vec<usize> {
        std::mem::take(&mut self.pan_thumbs)
    }

    /// Notes that pan view draws the cell of the file at place `i` this frame.
    pub(crate) fn note_pan_thumb(&mut self, i: usize) {
        self.pan_thumbs.push(i);
    }

    /// Keeps the size and date `d` of the file `name` for the list's columns.
    pub(crate) fn remember_size_and_date(&mut self, name: OsString, d: (u64, i64)) {
        self.sizes_and_dates.insert(name, Some(d));
    }

    /// Notes that the size and date of the file `name` are being looked at in the background,
    /// so they are asked for once.
    pub(crate) fn note_size_and_date_asked(&mut self, name: OsString) {
        self.sizes_and_dates.insert(name, None);
    }

    /// Forgets the size and date of the file `name`, because it changed.
    pub(crate) fn forget_size_and_date_of(&mut self, name: &std::ffi::OsStr) {
        self.sizes_and_dates.remove(name);
    }

    /// Takes every file's size and date, to carry them to the next list of the same files.
    pub(crate) fn take_sizes_and_dates(&mut self) -> HashMap<OsString, Option<(u64, i64)>> {
        std::mem::take(&mut self.sizes_and_dates)
    }

    /// Keeps `read`, the sizes and dates of a list of the same files before this one.
    pub(crate) fn keep_sizes_and_dates(&mut self, read: HashMap<OsString, Option<(u64, i64)>>) {
        self.sizes_and_dates = read;
    }

    /// Forgets every file's size and date, so the rows on screen read them again.
    pub(crate) fn forget_sizes_and_dates(&mut self) {
        self.sizes_and_dates.clear();
    }
}

/// For tests of other modules, which set up a list without reading a folder.
#[cfg(test)]
impl List {
    /// Makes `files` the list.
    pub(crate) fn set_files(&mut self, files: Vec<OsString>) {
        self.rows = Rows::unsorted(files.into_iter().map(|f| (f, None)).collect());
    }

    /// A list of `rows`, the names with the identities a listing gave them, in their order.
    pub(crate) fn in_a_test(rows: Vec<ListedName>) -> List {
        List::replacing(&List::default(), Rows::unsorted(rows), 0, Carry::Opened)
    }
}

/// A file of the list and its row among the search matches (`None`: not among them).
pub(crate) type FileRow = (usize, Option<usize>);

/// Returns the names of `forgotten` whose rows in `rows` still have no identity, as no listing
/// has given them their new ones yet. It is one pass over the rows when any name is forgotten,
/// and none otherwise.
fn still_forgotten(forgotten: &HashSet<OsString>, rows: &Rows) -> HashSet<OsString> {
    if forgotten.is_empty() {
        return HashSet::new();
    }
    (rows.files().iter().enumerate())
        .filter(|&(i, name)| rows.identity(i).is_none() && forgotten.contains(name))
        .map(|(_, name)| name.clone())
        .collect()
}

/// Returns whether `rows` hold the name `name` in a row without an identity, as no listing has
/// given it one yet. It is one pass over the rows.
fn still_without_identity(name: &OsString, rows: &Rows) -> bool {
    (rows.files().iter().enumerate()).any(|(i, row)| row == name && rows.identity(i).is_none())
}

/// Returns the place in `rows` of each file of `wanted`, a name with the identity its file
/// must have, or `None` for one that the rows lack or whose name another file has taken
/// (`is_another_file`). An identity of `None` finds any file of the name. It is one pass over
/// the rows, which ends when every file is found.
fn places_in(rows: &Rows, wanted: &[Option<(&OsString, Identity)>]) -> Vec<Option<usize>> {
    let mut found = vec![None; wanted.len()];
    // `first` holds the first file wanted of each name, and `next_of_name` holds for each file
    // the next one of the same name.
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

/// Returns `places` without those at the sorted places `removed`, and the others moved down to
/// their places once those are gone. It is one pass over both, so a selection of 500,000 files
/// costs no search for each.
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

/// `map` with the entries at the sorted places `removed` left out, and the others moved down to
/// their places once those are gone.
fn without_indices<T>(map: HashMap<usize, T>, removed: &[usize]) -> HashMap<usize, T> {
    map.into_iter()
        .filter_map(|(i, v)| Some((i - removed.binary_search(&i).err()?, v)))
        .collect()
}

#[cfg(test)]
mod tests {
    /// Pan view takes the cells it drew last frame after files left the list, as after a Move,
    /// without reading a place past the end of the shorter list. Before, the window crashed.
    #[test]
    fn pan_view_after_files_left_the_list_does_not_crash() {
        use crate::support::test_support::{app_on, contract_folder, run_background_until};
        let dir = contract_folder("pan-after-remove");
        let (mut app, ctx) = app_on(&dir);
        assert!(run_background_until(&mut app, &ctx, |app| app
            .list
            .files()
            .len()
            == 2));
        app.list.note_pan_thumb(1);
        app.remove_indices(&ctx, &[0]);
        app.pan_view(&ctx);
        assert_eq!(app.list.files().len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Files taken out of the list (here a hidden file, as Show Hidden Files is off) leave the
    /// rest of the selection selected, also the selected files the search hides, each at its
    /// file's new place. Before, the whole selection was let go.
    /// Risk: a selection that moves onto other files when files before them leave the list.
    #[test]
    fn files_that_leave_the_list_keep_the_rest_of_the_selection() {
        use crate::support::test_support::app_on;
        let dir = std::env::temp_dir().join(format!("glimt-test-rest-kept-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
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
        app.leave_out_names_not_shown(&ctx);
        let named = |places: &std::collections::BTreeSet<usize>| -> Vec<_> {
            places
                .iter()
                .map(|&i| app.list.files()[i].clone())
                .collect()
        };
        assert_eq!(named(app.list.selected()), ["cherry.jpg", "cherry2.jpg"]);
        assert_eq!(named(app.list.hidden_selected()), ["apple.jpg"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A file whose identity the list forgot, as Glimt wrote it anew, counts as forgotten until
    /// a listing gives its row an identity again, also under its new name after a rename and in
    /// the list put in another order, and no longer once it leaves the list or another folder
    /// opens. A file whose disk keeps no identities stays one with none on its disk.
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
            crate::model::listing::Rows::unsorted(rows.collect())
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

    /// The file given at open, shown before its folder's listing, counts as not listed yet,
    /// also under its new name after a rename and in a new list of its folder that still has it
    /// without an identity, and no longer once the whole listing comes, its row leaves the list
    /// or another folder opens. An entry of a list's file that no listing has checked counts as
    /// not listed yet too.
    /// Risk: a file not listed yet taken for a FAT card's none, and an edit of it saved
    /// unchecked.
    #[test]
    fn a_file_shown_before_its_listing_is_not_listed_yet() {
        use super::{Carry, IdentityInTheList, IdentityInTheList::*, List};
        let rows = |names: &[&str]| {
            let rows = names.iter().map(|&name| (name.into(), None));
            crate::model::listing::Rows::unsorted(rows.collect())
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
        listed.note_listed_whole();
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

    /// A file kept by its name and identity is found at its place in the list, but not under
    /// a name that another file has taken since. One with no identity is found by its name
    /// alone, and two kept of one name are both found.
    /// Risk: a file kept past a change of the list is found again as another file.
    #[test]
    fn places_of_finds_a_file_by_its_name_and_identity() {
        use super::FileId;
        let id = std::num::NonZeroU64::new;
        let list = super::List {
            rows: crate::model::listing::Rows::unsorted(vec![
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
        let places = std::collections::BTreeSet::from([0, 1, 2, 4, 6, 7]);
        let expected = std::collections::BTreeSet::from([0, 2, 3]);
        assert_eq!(super::without_places(&places, &[1, 2, 4, 5]), expected);
    }

    #[test]
    fn without_indices_shifts_down() {
        let map = std::collections::HashMap::from([(1, 'a'), (2, 'b'), (4, 'c'), (6, 'd')]);
        let expected = std::collections::HashMap::from([(1, 'a'), (3, 'd')]);
        assert_eq!(super::without_indices(map, &[2, 4, 5]), expected);
    }
}
