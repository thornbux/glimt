//! The saved file lists (Preferences → Remember file lists for faster loading). The list of a
//! folder or a tree, as its last whole listing found it, is kept in `$XDG_CACHE_HOME/glimt/lists/`,
//! one file for each place listed. A folder opened again shows it at once, while it is read again
//! as usual. No file operation acts on a row of it: the rows are entries not yet checked
//! (`List::has_unchecked_entries`) until the listing's own list comes.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::model::listing::{NotShown, Rows, Sort, SortKey, Types, Unread};
use crate::support::threads::lock_even_if_poisoned;

const MAGIC: &[u8; 8] = b"GLMTLIST";

/// A file of another version is removed, and its folder is read as usual. Since version 2 the files
/// not shown come after the rows.
const VERSION: u32 = 2;

/// The most bytes that a saved list's rows may take unpacked.
/// shortcut: a list larger than 512 MiB unpacked (about 5 million names of 100 bytes) is not saved,
/// and its folder is read as usual; raise it if folders grow past that.
const MOST_UNPACKED: usize = 512 << 20;

/// A save carries the count from when its listing began (`SaveTicket`), and is not written when the
/// lists were cleared since, so that turning the setting off leaves no list behind.
static TIMES_CLEARED: AtomicU64 = AtomicU64::new(0);

/// The number of the last ticket made. The listing that began last has the highest.
static TICKETS: AtomicU64 = AtomicU64::new(0);

/// The ticket that the list in each file was saved by, so that a list packed slowly never takes the
/// place of a newer one.
static WRITTEN_BY: Mutex<BTreeMap<PathBuf, u64>> = Mutex::new(BTreeMap::new());

/// The newest list of each file that waits to be packed (`save_later`).
static TO_PACK: Mutex<BTreeMap<PathBuf, (ListKey, Rows, SaveTicket)>> = Mutex::new(BTreeMap::new());

/// Held while a thread that reads folders writes one (`SavedFolders::keep`), and while the saved
/// lists are removed, so that no file comes into the folder that is being removed.
pub(super) static WRITES_A_FOLDER: Mutex<()> = Mutex::new(());

/// What makes the listings of a place differ, as the text that the file of its saved list holds and
/// is named by: the folder's real path, whether its tree is listed, whether hidden files are, and
/// the order. It holds the files of every type, whichever are shown.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ListKey {
    text: Vec<u8>,
    hidden: bool,
    recursive: bool,
    order: (Sort, bool, bool),
}

impl ListKey {
    /// `real_dir` is the folder's real path, and `order` is (order, ascending, case).
    pub(crate) fn of(
        real_dir: &Path,
        recursive: bool,
        hidden: bool,
        order: (Sort, bool, bool),
    ) -> ListKey {
        let (by, ascending, case) = order;
        let word = |on: bool, yes: &str, no: &str| if on { yes } else { no }.to_owned();
        let sort = crate::model::listing::SORTS.iter().find(|s| s.0 == by);
        let fields = [
            word(recursive, "tree", "folder"),
            // Glimt 1.1 kept a list for each choice of types, and this one takes the place of the
            // one for every type.
            "images".to_owned(),
            "raw".to_owned(),
            "videos".to_owned(),
            word(hidden, "hidden", "-"),
            sort.map_or("", |s| s.1).to_owned(),
            word(ascending, "ascending", "descending"),
            word(case, "case", "no-case"),
        ];
        let mut text = real_dir.as_os_str().as_encoded_bytes().to_vec();
        for field in fields {
            text.push(0);
            text.extend(field.as_bytes());
        }
        ListKey {
            text,
            hidden,
            recursive,
            order,
        }
    }

    /// Named by the MD5 of the key, `None` when there is no cache folder.
    pub(crate) fn file(&self) -> Option<crate::files::config::OwnPath> {
        crate::files::config::saved_list_file(&crate::images::thumbs::md5(&self.text))
    }

    /// Whether `name`, read from a saved list, can be a row of a listing of this key. One that
    /// leads out of the folder ("..", "/") is refused, as the window would show and decode it.
    fn allows(&self, name: &OsString) -> bool {
        let bytes = name.as_encoded_bytes();
        let path = Path::new(name);
        let plain = (path.components()).all(|c| matches!(c, Component::Normal(_)));
        !bytes.is_empty()
            && !bytes.contains(&0)
            && plain
            && (self.recursive || !bytes.contains(&b'/'))
            && crate::model::listing::is_listed(path, Types::every(self.hidden))
    }
}

/// A save of a saved list failed in a window, which then saves none until the setting is turned on
/// again or Glimt starts again: a cache that cannot be written is told once, and not at every
/// listing, each of which would also have a `--remote … --wait` answer "not done".
#[derive(Clone, Debug, Default)]
pub(crate) struct SavesStopped(std::sync::Arc<AtomicBool>);

impl SavesStopped {
    fn stop(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// When the setting is turned on again.
    fn go_on(&self) {
        self.0.store(false, Ordering::SeqCst);
    }

    fn is_stopped(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// When a listing that may save its list began, counted by the times the saved lists were cleared,
/// and what stops its save.
#[derive(Clone, Debug)]
pub(crate) struct SaveTicket {
    number: u64,
    times_cleared: u64,
    stopped: SavesStopped,
    /// Set before the list is handed to `save`, the list is not saved.
    listing_stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl SaveTicket {
    pub(crate) fn now(
        stopped: &SavesStopped,
        listing_stop: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> SaveTicket {
        SaveTicket {
            number: TICKETS.fetch_add(1, Ordering::SeqCst),
            times_cleared: TIMES_CLEARED.load(Ordering::SeqCst),
            stopped: stopped.clone(),
            listing_stop: listing_stop.clone(),
        }
    }

    /// No clearing of the saved lists came after this ticket was made, and no save of its window
    /// failed.
    pub(super) fn is_current(&self) -> bool {
        TIMES_CLEARED.load(Ordering::SeqCst) == self.times_cleared && !self.stopped.is_stopped()
    }

    /// Asked once, when the list is handed over, and not again in the writing thread, so a list
    /// that ended whole is still written when the next listing starts while it waits to be.
    pub(crate) fn listing_was_stopped(&self) -> bool {
        self.listing_stop.load(Ordering::SeqCst)
    }
}

/// What a listing does with the saved list of its place.
#[derive(Clone, Debug)]
pub(crate) enum SavedListUse {
    /// The setting is off, or the listing is not of one folder or tree.
    Off,
    /// The listing saves its list when it ends whole. One that read some folders of a tree again
    /// has the window save the list they are now part of (`App::save_list_read_again`).
    Save(SaveTicket),
    /// For a folder just opened, whose list is empty: the listing first sends the saved list to the
    /// window.
    ShowThenSave(SaveTicket),
}

impl SavedListUse {
    pub(crate) fn ticket(&self) -> Option<SaveTicket> {
        match self {
            SavedListUse::Off => None,
            SavedListUse::Save(ticket) | SavedListUse::ShowThenSave(ticket) => Some(ticket.clone()),
        }
    }
}

/// The unpacked bytes that are not read yet.
pub(super) struct Fields<'a>(pub(super) &'a [u8]);

impl<'a> Fields<'a> {
    /// `None` when fewer are left.
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(taken)
    }

    pub(super) fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    pub(super) fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    /// After their length as a 32-bit number.
    pub(super) fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = u32::from_le_bytes(self.take(4)?.try_into().ok()?);
        self.take(usize::try_from(n).ok()?)
    }

    /// As `put_sort_key` wrote it.
    fn sort_key(&mut self) -> Option<SortKey> {
        let bool_of = |b: u8| match b {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        };
        Some(match self.u8()? {
            0 => SortKey::Name,
            1 => SortKey::Time(None),
            2 => SortKey::Time(Some(self.u64()?)),
            3 => SortKey::Size(None),
            4 => SortKey::Size(Some(self.u64()?)),
            5 => SortKey::Exif(bool_of(self.u8()?)?, None),
            6 => {
                let no_date = bool_of(self.u8()?)?;
                let date = String::from_utf8(self.bytes()?.to_vec()).ok()?;
                SortKey::Exif(no_date, Some(date))
            }
            _ => return None,
        })
    }
}

impl crate::App {
    /// Turned off, every saved list is removed. Turned on, the window saves lists again after a
    /// save that failed.
    pub(crate) fn set_remember_file_lists(&mut self, on: bool) {
        self.config.remember_file_lists = on;
        match on {
            true => self.folder.saves_stopped().go_on(),
            false => clear_saved_lists(),
        }
    }
}

/// In the thread that writes Glimt's own files, after the saves queued there before. A save of a
/// listing that began before is not written (`SaveTicket`).
pub(crate) fn clear_saved_lists() {
    TIMES_CLEARED.fetch_add(1, Ordering::SeqCst);
    let Some(dir) = crate::files::config::saved_lists_dir() else {
        return;
    };
    crate::files::file_io::write_later(move || {
        let _removing = lock_even_if_poisoned(&WRITES_A_FOLDER);
        crate::files::file_io::remove_own_or_tell(&dir);
    });
}

/// The saved list of `key`, read in the listing thread. The file is untrusted: it is read with a
/// size cap and its rows are checked, and one that cannot be the list of this key is removed. Every
/// action waits for the listing's own list.
pub(crate) fn read(key: &ListKey) -> Option<Rows> {
    let path = key.file()?;
    let rows = match crate::images::decode::read_limited(&path) {
        Ok(bytes) => parse(&bytes, key),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => None,
    };
    if rows.is_none() {
        crate::files::file_io::write_later(move || {
            crate::files::file_io::remove_own_or_tell(&path);
        });
    }
    rows
}

/// `None` when the file is of another version or key, damaged, or its rows are not in the key's
/// order.
fn parse(bytes: &[u8], key: &ListKey) -> Option<Rows> {
    let plain = unpack(bytes)?;
    let mut fields = Fields(&plain);
    if fields.bytes()? != key.text.as_slice() {
        return None;
    }
    let count = fields.u64()?;
    // Each row takes at least four bytes, so a larger count cannot be.
    if count > (fields.0.len() / 4) as u64 {
        return None;
    }
    // No room is made from the count, which is the file's word: a name takes six times its four
    // bytes there, and a small file that unpacks to 256 MiB of zeros would make room for 1.6 GB
    // before its first row is refused.
    let looks = key.order.0.looks_at_files();
    let (mut names, mut keys) = (Vec::new(), Vec::new());
    for _ in 0..count {
        let name = OsString::from_vec(fields.bytes()?.to_vec());
        if !key.allows(&name) {
            return None;
        }
        names.push(name);
        if looks {
            keys.push(fields.sort_key()?);
        }
    }
    let mut not_shown = Vec::new();
    while !fields.0.is_empty() {
        let name = OsString::from_vec(fields.bytes()?.to_vec());
        if !key.allows(&name) {
            return None;
        }
        not_shown.push((name, None));
    }
    let rows = Rows::from_saved(names, key.order, keys)?;
    Some(rows.with_not_shown(NotShown::of(not_shown).into()))
}

/// Whether a list without the parts `left_out` is saved: those the user may not read, such as
/// lost+found, will most often be left out the next time too. Any other failure, as of a share that
/// dropped, would have a list with most of it missing take the place of a whole one.
pub(crate) fn is_saved_without(left_out: &[Unread]) -> bool {
    (left_out.iter()).all(|(_, e)| e.kind() == std::io::ErrorKind::PermissionDenied)
}

/// `None` when the rows are in another order than the key's, or take more than `read` takes. The
/// listing thread makes the bytes before it sends the rows, and packs and saves them after
/// (`save`).
pub(crate) fn unpacked(key: &ListKey, rows: &Rows) -> Option<Vec<u8>> {
    unpacked_up_to(MOST_UNPACKED, key, rows)
}

fn unpacked_up_to(most: usize, key: &ListKey, rows: &Rows) -> Option<Vec<u8>> {
    if rows.order() != Some(key.order) {
        return None;
    }
    let mut out = Vec::new();
    put_bytes(&mut out, &key.text);
    out.extend((rows.len() as u64).to_le_bytes());
    for (i, name) in rows.files().iter().enumerate() {
        put_bytes(&mut out, name.as_encoded_bytes());
        if let Some(sort_key) = rows.key(i) {
            put_sort_key(&mut out, sort_key);
        }
        if out.len() > most {
            return None;
        }
    }
    for name in rows.not_shown().names() {
        put_bytes(&mut out, name.as_encoded_bytes());
        if out.len() > most {
            return None;
        }
    }
    Some(out)
}

/// What `packed` packed, or `None` when it is damaged or of another version.
pub(super) fn unpack(bytes: &[u8]) -> Option<Vec<u8>> {
    let rest = bytes.strip_prefix(MAGIC.as_slice())?;
    let (version, packed) = rest.split_first_chunk::<4>()?;
    if u32::from_le_bytes(*version) != VERSION {
        return None;
    }
    miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(packed, MOST_UNPACKED).ok()
}

/// The magic, the version and the bytes packed with zlib.
pub(super) fn packed(plain: &[u8]) -> Vec<u8> {
    let mut file = MAGIC.to_vec();
    file.extend(VERSION.to_le_bytes());
    file.extend(miniz_oxide::deflate::compress_to_vec_zlib(plain, 1));
    file
}

/// Packs `plain` in the listing thread, and writes it in the thread that writes Glimt's own files,
/// unless `ticket` says otherwise. The folder and the file are made only the user's from the start.
/// A failed write is told, and stops the window's saves.
/// shortcut: nothing limits how many lists are kept or how large they grow. A list is removed only
/// when Clear saved lists, or the setting turned off, removes them all, or when `read` cannot take
/// it as the list of its place; remove the oldest past a total if the caches grow.
pub(crate) fn save(key: &ListKey, plain: &[u8], ticket: SaveTicket) {
    let Some(path) = key.file() else {
        return;
    };
    if !ticket.is_current() || ticket.listing_was_stopped() {
        return;
    }
    let file = packed(plain);
    crate::files::file_io::write_later(move || save_at(&path, &file, &ticket));
}

/// As `save`, for a list that the window has and no listing thread. It is packed in the thread that
/// writes collections, so that marks and settings do not wait behind it (#425). With a change every
/// second, a newer list takes the place of one that still waits to be packed.
pub(crate) fn save_later(key: ListKey, rows: Rows, ticket: SaveTicket) {
    let Some(path) = key.file() else {
        return;
    };
    lock_even_if_poisoned(&TO_PACK).insert(path.to_path_buf(), (key, rows, ticket));
    crate::files::file_io::write_later_in_user_folders(move || {
        let newest = lock_even_if_poisoned(&TO_PACK).remove(&*path);
        // None when the work queued before this one packed it.
        let Some((key, rows, ticket)) = newest.filter(|(.., ticket)| ticket.is_current()) else {
            return;
        };
        if let Some(plain) = unpacked(&key, &rows) {
            let file = packed(&plain);
            crate::files::file_io::write_later(move || save_at(&path, &file, &ticket));
        }
    });
}

/// In the thread that writes Glimt's own files.
fn save_at(path: &Path, file: &[u8], ticket: &SaveTicket) {
    if !ticket.is_current() {
        return;
    }
    // Only this thread writes the lists, so none is written between the look and the write.
    let written_by = lock_even_if_poisoned(&WRITTEN_BY).get(path).copied();
    if written_by.is_some_and(|number| number > ticket.number) {
        return;
    }
    lock_even_if_poisoned(&WRITTEN_BY).insert(path.to_path_buf(), ticket.number);
    write_or_tell(path, file, ticket);
}

/// A failed write stops the window's saves.
pub(super) fn write_or_tell(path: &Path, file: &[u8], ticket: &SaveTicket) {
    if let Err(e) = write_saved(path, file) {
        ticket.stopped.stop();
        crate::files::file_io::save_failed(crate::tf!(
            "Could not save {name}: {e}",
            name = crate::files::file_io::shown_path(path),
            e
        ));
    }
}

/// The folder is made only the user's when it is not there.
fn write_saved(path: &Path, file: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    crate::files::file_io::replace_private_file(path, file)
}

/// After their length as a 32-bit number.
pub(super) fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend((bytes.len() as u32).to_le_bytes());
    out.extend(bytes);
}

/// A tag, and the number or date it holds.
fn put_sort_key(out: &mut Vec<u8>, key: &SortKey) {
    match key {
        SortKey::Name => out.push(0),
        SortKey::Time(None) => out.push(1),
        SortKey::Time(Some(t)) => {
            out.push(2);
            out.extend(t.to_le_bytes());
        }
        SortKey::Size(None) => out.push(3),
        SortKey::Size(Some(s)) => {
            out.push(4);
            out.extend(s.to_le_bytes());
        }
        SortKey::Exif(no_date, None) => out.extend([5, u8::from(*no_date)]),
        SortKey::Exif(no_date, Some(date)) => {
            out.extend([6, u8::from(*no_date)]);
            put_bytes(out, date.as_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ListKey, SaveTicket, SavesStopped, is_saved_without, packed, parse, put_bytes, save_at,
        unpacked, unpacked_up_to,
    };
    use crate::files::file_io;
    use crate::model::listing::{NotShown, Rows, Sort, SortKey};
    use crate::support::test_support::{broken, temp_dir};
    use std::ffi::OsString;
    use std::path::Path;

    fn tree_key(order: (Sort, bool, bool)) -> ListKey {
        ListKey::of(Path::new("/photos"), true, false, order)
    }

    /// Each name with its key from `keys`.
    fn rows_of(names: &[&str], order: (Sort, bool, bool), keys: &[SortKey]) -> Rows {
        let listed = (names.iter()).map(|n| (OsString::from(n), None)).collect();
        Rows::sorted(listed, order, |i, _| {
            keys.get(i).cloned().unwrap_or_default()
        })
    }

    /// In the order given, in a name order.
    fn file_of(key: &ListKey, names: &[&str]) -> Vec<u8> {
        let mut plain = Vec::new();
        put_bytes(&mut plain, &key.text);
        plain.extend((names.len() as u64).to_le_bytes());
        for name in names {
            put_bytes(&mut plain, name.as_bytes());
        }
        packed(&plain)
    }

    #[test]
    fn a_saved_list_reads_back_as_it_was_saved() {
        let names = ["b.png", "a.jpg", "sub/c.jpg"];
        let date = |d: &str| SortKey::Exif(false, Some(d.to_owned()));
        let cases = [
            (Sort::Name, Vec::new()),
            (Sort::Number, Vec::new()),
            (
                Sort::Modified,
                vec![
                    SortKey::Time(Some(3)),
                    SortKey::Time(None),
                    SortKey::Time(Some(1)),
                ],
            ),
            (
                Sort::Size,
                vec![
                    SortKey::Size(Some(9)),
                    SortKey::Size(Some(2)),
                    SortKey::Size(None),
                ],
            ),
            (
                Sort::ExifOriginal,
                vec![
                    date("2021:01:01"),
                    SortKey::Exif(true, None),
                    date("2020:05:05"),
                ],
            ),
        ];
        for (by, keys) in cases {
            for ascending in [true, false] {
                let order = (by, ascending, false);
                let raw = NotShown::of(vec![("sub/r.raf".into(), None), ("q.raf".into(), None)]);
                let rows = rows_of(&names, order, &keys).with_not_shown(raw.into());
                let key = tree_key(order);
                let file = packed(&unpacked(&key, &rows).unwrap());
                let back = parse(&file, &key).unwrap();
                assert_eq!(back.files(), rows.files(), "{order:?}");
                assert_eq!(back.order(), Some(order));
                assert_eq!(back.not_shown(), rows.not_shown(), "{order:?}");
                for i in 0..rows.len() {
                    assert_eq!(back.key(i), rows.key(i), "{order:?}");
                    assert_eq!(back.identity(i), None);
                }
            }
        }
        // Rows in another order than the key's are not saved.
        let by_name = rows_of(&names, (Sort::Name, true, true), &[]);
        assert_eq!(
            unpacked(&tree_key((Sort::Name, false, true)), &by_name),
            None
        );
    }

    /// Damaged as a packed file, or with its rows damaged inside a whole stream.
    #[test]
    fn survives_broken_saved_list() {
        let order = (Sort::ExifDigitized, true, true);
        let date = SortKey::Exif(false, Some("2020:01:01 10:00:00".to_owned()));
        let keys = [date, SortKey::Exif(true, None)];
        let key = tree_key(order);
        let plain = unpacked(
            &key,
            &rows_of(&["a.jpg", "sub/b.jpg"], order, &keys)
                .with_not_shown(NotShown::of(vec![("c.raf".into(), None)]).into()),
        )
        .unwrap();
        let file = packed(&plain);
        for broken in broken(&file) {
            let _ = parse(&broken, &key);
        }
        for broken in broken(&plain) {
            let _ = parse(&packed(&broken), &key);
        }
    }

    /// Rows out of their order or twice, a name that leads out of the folder or is not an image,
    /// another key, another version.
    #[test]
    fn a_saved_list_that_cannot_be_the_places_is_refused() {
        let key = tree_key((Sort::Name, true, true));
        assert!(parse(&file_of(&key, &["a.jpg", "sub/b.jpg"]), &key).is_some());
        let refused: [&[&str]; 7] = [
            &["b.jpg", "a.jpg"],
            &["a.jpg", "a.jpg"],
            &["../a.jpg"],
            &["/etc/a.jpg"],
            &["sub/../a.jpg"],
            &["a.txt"],
            &[""],
        ];
        let and_not_shown = |name: &str| {
            let others = NotShown::of(vec![(name.into(), None)]);
            let rows = rows_of(&["a.jpg"], (Sort::Name, true, true), &[]);
            packed(&unpacked(&key, &rows.with_not_shown(others.into())).unwrap())
        };
        assert!(parse(&and_not_shown("b.raf"), &key).is_some());
        for names in refused.iter().filter(|names| names.len() == 1) {
            assert!(parse(&and_not_shown(names[0]), &key).is_none(), "{names:?}");
        }
        for names in refused {
            assert!(parse(&file_of(&key, names), &key).is_none(), "{names:?}");
        }
        let folder = ListKey::of(Path::new("/photos"), false, false, (Sort::Name, true, true));
        assert!(parse(&file_of(&folder, &["sub/b.jpg"]), &folder).is_none());
        let other = tree_key((Sort::Name, false, true));
        assert!(parse(&file_of(&key, &["a.jpg"]), &other).is_none());
        let mut next_version = file_of(&key, &["a.jpg"]);
        next_version[8] = 3;
        assert!(parse(&next_version, &key).is_none());
        // A count larger than the rows a small file holds, also one that unpacks to 16 MiB of
        // zeros, and no room is made for it.
        for (count, zeros) in [(u64::MAX, 0), ((16 << 20) / 4, 16 << 20)] {
            let mut plain = Vec::new();
            put_bytes(&mut plain, &key.text);
            plain.extend(u64::to_le_bytes(count));
            plain.resize(plain.len() + zeros, 0);
            assert!(parse(&packed(&plain), &key).is_none(), "{count}");
        }
        // In an order by date, each row needs a date's key.
        let by_date = tree_key((Sort::Modified, true, true));
        assert!(parse(&file_of(&by_date, &["a.jpg"]), &by_date).is_none());
    }

    /// Risk: a cache that cannot be written is told at every listing, each of which has a `--remote
    /// open … --wait` answer "not done".
    #[test]
    fn a_failed_save_is_told_once_until_the_setting_is_on_again() {
        let dir = temp_dir();
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, "a file where the folder of the lists would be").unwrap();
        let path = blocker.join("lists").join("list");
        let stopped = SavesStopped::default();
        // Another test's clearing of the lists between the ticket and the save skips the save, so
        // it is tried until one fails.
        let fails = || {
            (0..10).any(|_| {
                save_at(
                    &path,
                    b"list",
                    &SaveTicket::now(&stopped, &Default::default()),
                );
                stopped.is_stopped()
            })
        };
        assert!(fails());
        save_at(
            &path,
            b"list",
            &SaveTicket::now(&stopped, &Default::default()),
        );
        assert_eq!(file_io::take_saves_failed().len(), 1);
        stopped.go_on();
        assert!(fails());
        assert_eq!(file_io::take_saves_failed().len(), 1);
    }

    /// Risk: a list that ended whole and waits in the writing thread is dropped when the next
    /// listing starts, as holding Down through folders on a slow disk does.
    #[test]
    fn a_list_handed_to_the_writer_is_written_after_its_listing_stops() {
        let own = temp_dir();
        // Not there yet.
        let dir = own.join("new");
        let path = dir.join("list");
        let (stopped, stop) = (SavesStopped::default(), std::sync::Arc::default());
        // Tried again, as another test's clearing of the lists between the ticket and the save
        // skips it.
        let written = (0..10).any(|_| {
            let ticket = SaveTicket::now(&stopped, &stop);
            stop.store(true, std::sync::atomic::Ordering::SeqCst);
            assert!(ticket.listing_was_stopped());
            save_at(&path, b"list", &ticket);
            file_io::wait_for_queued_writes();
            path.exists()
        });
        assert!(written);
    }

    /// Risk: a whole list packed slowly is written after the newer list of a folder read again
    /// since, and is shown at the next open (#425).
    #[test]
    fn an_older_list_does_not_take_the_place_of_a_newer_one() {
        let path = temp_dir().join("list");
        let (stopped, stop) = (SavesStopped::default(), std::sync::Arc::default());
        // Tried again, as another test's clearing of the lists skips a save.
        let newer_stays = (0..10).any(|_| {
            let older = SaveTicket::now(&stopped, &stop);
            let newer = SaveTicket::now(&stopped, &stop);
            save_at(&path, b"newer", &newer);
            save_at(&path, b"older", &older);
            std::fs::read(&path).is_ok_and(|file| file == b"newer")
        });
        assert!(newer_stays);
    }

    /// Risk: a list too large to be read back is packed and written at every listing.
    #[test]
    fn a_list_too_large_to_be_read_back_is_not_saved() {
        let order = (Sort::Name, true, true);
        let key = tree_key(order);
        let raw = NotShown::of(vec![("b.raf".into(), None)]);
        let rows = rows_of(&["a.jpg"], order, &[]).with_not_shown(raw.into());
        let size = unpacked(&key, &rows).unwrap().len();
        assert!(unpacked_up_to(size, &key, &rows).is_some());
        assert!(unpacked_up_to(size - 1, &key, &rows).is_none());
    }

    /// Risk: a tree with a lost+found is never saved, or a share that dropped has a list of its
    /// first few folders saved over the whole one.
    #[test]
    fn a_list_is_saved_without_what_the_user_may_not_read() {
        use std::io::{Error, ErrorKind};
        let denied = || {
            (
                "lost+found".into(),
                Error::from(ErrorKind::PermissionDenied),
            )
        };
        let dropped = ("s".into(), Error::from(ErrorKind::HostUnreachable));
        assert!(is_saved_without(&[denied(), denied()]));
        assert!(!is_saved_without(&[denied(), dropped]));
    }

    #[test]
    fn the_key_tells_each_kind_of_listing_apart() {
        let order = (Sort::Name, true, true);
        let of = |dir: &str, tree: bool, hidden: bool, order| {
            ListKey::of(Path::new(dir), tree, hidden, order)
                .file()
                .unwrap()
        };
        let files = [
            of("/photos", false, false, order),
            of("/photos/2020", false, false, order),
            of("/photos", true, false, order),
            of("/photos", false, true, order),
            of("/photos", false, false, (Sort::Modified, true, true)),
            of("/photos", false, false, (Sort::Name, false, true)),
            of("/photos", false, false, (Sort::Name, true, false)),
        ];
        let distinct: std::collections::HashSet<_> = files.iter().collect();
        assert_eq!(distinct.len(), files.len());
        assert_eq!(of("/photos", false, false, order), files[0], "the same key");
        let dir = crate::files::config::saved_lists_dir().unwrap();
        assert!(files.iter().all(|f| f.parent() == Some(&*dir)));
    }
}
