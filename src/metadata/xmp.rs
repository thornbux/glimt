//! Keywords and comment, as Geeqie's info sidebar edits them, which are dc:subject and
//! dc:description in XMP. It also handles IPTC's alt text and extended description, and the
//! keywords' tree paths (lr:hierarchicalSubject). They are written to the sidecar
//! `<file>.xmp`, which darktable and digiKam read too, and read from it, or else from the XMP
//! inside the image. `update_sidecar` writes the stars too, and `follow` takes sidecars along
//! when their files move.

use crate::files::config::fits_on_a_line;
use crate::files::file_io::{
    Checked, IfMissing, ListedFile, StandsAlone, StepOutcome, Stepped, Transfer, copy_never_over,
    move_never_over,
};
use crate::files::file_io::{
    KnownAs, fingerprint, fingerprint_before_reading, is_still_the_file, still_as_fingerprinted,
};
use crate::files::transfer_plan::{self, AfterSidecarStep, SidecarStep, StepFailed};
use crate::images::save::DiskIdentity;
use crate::metadata::xmp_packet::Packet;
use crate::support::format::ShownText;
use crate::support::format::escaped_name;
use crate::support::threads::{OneJob, lock_even_if_poisoned};
use std::path::{Path, PathBuf};

/// Why a sidecar without an rdf:Description is not written.
const UNREADABLE: &str = "unreadable XMP sidecar";

const ALT: &str = "Iptc4xmpCore:AltTextAccessibility";

const EXTENDED: &str = "Iptc4xmpCore:ExtDescrAccessibility";

/// The keyword tree lists that digiKam and Windows Photo Gallery keep beside
/// lr:hierarchicalSubject, with "/" between the levels, each with its container and namespace.
/// digiKam reads them before dc:subject. Glimt reads their paths with Lightroom's
/// (`tree_paths_in`) and writes them again from the paths it writes (`with_slashed_tree_lists`),
/// so they never hold a keyword taken out or lack one added. Media Pro's catalog sets and
/// ACDSee's categories are not keywords, and stay as they are.
const SLASHED_TREE_LISTS: [(&str, &str, &str); 2] = [
    ("digiKam:TagsList", "Seq", "http://www.digikam.org/ns/1.0/"),
    (
        "MicrosoftPhoto:LastKeywordXMP",
        "Bag",
        "http://ns.microsoft.com/photo/1.0/",
    ),
];

/// The most of the 64 sidecar locks that a delete holds at once (`chunks_by_sidecar_lock`).
/// It holds them across a gio call, which waits for ever on a share that stopped answering.
const MOST_LOCKS_IN_A_CHUNK: usize = 4;

/// Why there are no sidecar locks without a runtime folder, which the warning of `locks_in`
/// shows in the user's language.
const NO_RUNTIME_FOLDER: &str = "it is not set, or is not a folder of this user's own";

/// The 64 locks within this Glimt, by `sidecar_lock_number`.
#[cfg(not(test))]
static SIDECAR_LOCKS: [std::sync::Mutex<()>; LOCK_FILES as usize] =
    [const { std::sync::Mutex::new(()) }; LOCK_FILES as usize];

/// The number of lock files of sidecars, in `LOCK_FOLDER`. Windows of every version must take the
/// same lock file for a sidecar, so this, the folder's name and how a sidecar's lock file is
/// numbered (`lock_file_number`) are pinned in src/frozen-1.0.txt.
pub(crate) const LOCK_FILES: u64 = 64;

/// The folder of the lock files of sidecars, in Glimt's runtime folder (`lock_dir`).
pub(crate) const LOCK_FOLDER: &str = "sidecar-locks";

thread_local! {
    /// The file the sidecar write of this thread is for (`write_for`), which `update` checks
    /// under the sidecar's lock, and the refusal of that check.
    static WRITING_FOR: std::cell::RefCell<Option<(ListedFile, Option<ShownText>)>> =
        const { std::cell::RefCell::new(None) };
    /// The folders whose sidecars this thread's job locked one at a time (`lock_sidecar`), each
    /// with who it was when it was looked at (`disk_identity`) and who it is for its sidecars'
    /// locks (`folder_id`), while the job holds `FoldersOfOneJob`. A folder that is still who it
    /// was is not looked at again within the job, so stars set on 500,000 files of one folder
    /// read the mount table once, not once for each file. It is `None` outside a job, where
    /// each lock looks its folder up.
    static FOLDERS_OF_THE_JOB: std::cell::RefCell<Option<FoldersLocked>> =
        const { std::cell::RefCell::new(None) };
    /// How many times this thread read a sidecar (`own_sidecar`), for the test that a writer
    /// reads it once.
    #[cfg(test)]
    pub(crate) static SIDECAR_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many folders this thread listed for Adobe's sidecars (`list_adobe_names`), for the
    /// test that an undo of Rename Many lists none again for each photo.
    #[cfg(test)]
    pub(crate) static FOLDERS_LISTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct KeywordsAndComment {
    pub keywords: Vec<String>,
    pub comment: String,
}

impl KeywordsAndComment {
    /// The keywords as typed, separated by commas.
    pub fn keywords_text(&self) -> String {
        self.keywords.join(", ")
    }

    /// Keywords from text separated by commas, without empty or repeated ones. It is private,
    /// because such a split breaks a keyword that holds a comma ("Smith, John"): the keywords
    /// field is read through `KeywordChange::made_by_field`, which keeps such a keyword whole.
    fn parse_keywords(text: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for k in text.split(',').map(str::trim).filter(|k| !k.is_empty()) {
            if !out.iter().any(|o| o == k) {
                out.push(k.to_owned());
            }
        }
        out
    }

    /// Keywords and comment as one line, for searching.
    pub fn text(&self) -> String {
        format!("{} {}", self.keywords.join(" "), self.comment)
    }
}

/// An edit of the keywords field: the keywords it added and those it took out. `write_changed`
/// applies it to the keywords on disk, so keywords that another window or a background job set
/// meanwhile stay, and so do keywords the edit did not touch, also one that holds a comma.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct KeywordChange {
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

impl KeywordChange {
    /// The change from the keywords `saved` to the keywords `typed`, which the field gives split
    /// at commas. A saved keyword that holds a comma ("Smith, John") stays when each of its parts
    /// is still typed. Otherwise it is taken out whole, and its parts still typed are added as
    /// keywords of their own. A keyword written in another letter case counts as taken out and
    /// added, so the new spelling is written.
    pub fn between(saved: &[String], typed: &[String]) -> Self {
        let (mut kept_parts, mut removed) = (Vec::new(), Vec::new());
        for keyword in saved {
            let parts = KeywordsAndComment::parse_keywords(keyword);
            match parts.iter().all(|p| typed.contains(p)) {
                true => kept_parts.extend(parts),
                false => removed.push(keyword.clone()),
            }
        }
        KeywordChange {
            added: (typed.iter())
                .filter(|k| !kept_parts.contains(k))
                .cloned()
                .collect(),
            removed,
        }
    }

    /// The change that the keywords field makes when it holds the text `field` and the file's
    /// keywords as read or saved are `saved`. This is the one way the field's text is read, by
    /// the save and by "Add the keywords to the selected" alike.
    pub fn made_by_field(saved: &[String], field: &str) -> Self {
        Self::between(saved, &KeywordsAndComment::parse_keywords(field))
    }

    /// Takes the removed keywords out of `keywords` and adds the added ones at its end. A removed
    /// keyword is taken out only as it is spelled, because `between` chose it by its spelling,
    /// and "Rose" stays when "rose" goes.
    pub fn apply(&self, keywords: &mut Vec<String>) {
        keywords.retain(|k| !self.removed.contains(k));
        add_to(keywords, &self.added);
    }
}

/// IPTC's fields for accessibility (Photo Metadata 2021), in XMP. They are a short text for
/// someone who cannot see the picture, and a longer description of it. Web pages, publishing
/// tools and screen readers use them. They are kept apart from the keywords and comment, which
/// Geeqie edits.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct AltText {
    pub text: String,
    pub extended_description: String,
}

/// An edit of the alt text and extended description, with each field that was edited, and
/// `None` for one that stays as the file has it. Only what the user changed is written, as for
/// the keywords (`KeywordChange`) and the comment.
#[derive(Clone, Default, Debug)]
pub struct AltTextChange {
    pub text: Option<String>,
    pub extended_description: Option<String>,
}

/// The namespaces one XMP packet declares, each as (prefix, URI), shared by its properties.
pub(crate) type Namespaces = std::sync::Arc<Vec<(String, String)>>;

/// The top-level properties of XMP packets, as Copy for Sharing reads them to write a new packet
/// of those the user keeps (`packet`). Each property is held by its name ("dc:subject"), its
/// element as written (`<dc:subject>…</dc:subject>`), and the namespaces of the packet it came
/// from, which bind its element's prefixes. The packets of the image and its sidecar may bind
/// one prefix to two namespaces, so each property keeps its own. The name has the prefix of
/// its namespace in `xmp_packet::KNOWN_NAMESPACES`, which may differ from the element's.
#[derive(Clone, Default, Debug)]
pub(crate) struct Properties {
    pub(crate) list: Vec<(String, String, Namespaces)>,
}

impl Properties {
    /// Adds the properties of `other`, each in place of one of the same name.
    pub(crate) fn add_over(&mut self, other: Properties) {
        for property in other.list {
            self.list.retain(|(name, ..)| *name != property.0);
            self.list.push(property);
        }
    }

    /// Adds the properties of `other` whose names it lacks.
    pub(crate) fn add_missing(&mut self, other: Properties) {
        for property in other.list {
            if !self.list.iter().any(|(name, ..)| *name == property.0) {
                self.list.push(property);
            }
        }
    }
}

/// The fields that Check Sidecars looks for in a sidecar, each on when it is to be written.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct SidecarFields {
    pub(crate) stars: bool,
    pub(crate) keywords: bool,
    pub(crate) comment: bool,
    pub(crate) alt_text: bool,
}

/// What a sidecar still lacks after `fill_in_sidecar`, and whether anything was written to it.
pub(crate) type FilledIn = (Lacking, bool);

/// What an image has and its sidecar has no field for (`lacking`). A field that the sidecar has is
/// not lacking, also when it is empty, as one cleared in Glimt is, or differs from the image's.
#[derive(Clone, Default, PartialEq, Debug)]
pub(crate) struct Lacking {
    pub(crate) has_sidecar: bool,
    /// The stars, 0 when none are lacking.
    pub(crate) stars: u8,
    /// The stars inside the image, or `None` when the sidecar has a rating.
    stars_in_image: Option<u8>,
    /// How many keywords.
    pub(crate) keywords: usize,
    pub(crate) comment: bool,
    /// Whether the sidecar lacks the image's comment, but gets it from no write, as the comment
    /// would hide the image's keywords (`lacking_in`).
    pub(crate) comment_left_out: bool,
    /// The alt text or the extended description, which are read as one.
    pub(crate) alt_text: bool,
}

impl SidecarFields {
    pub(crate) const ALL: SidecarFields = SidecarFields {
        stars: true,
        keywords: true,
        comment: true,
        alt_text: true,
    };
}

impl Lacking {
    /// Whether any of `fields` is lacking.
    pub(crate) fn has_any_of(&self, fields: SidecarFields) -> bool {
        (fields.stars && self.stars > 0)
            || (fields.keywords && self.keywords > 0)
            || (fields.comment && self.comment)
            || (fields.alt_text && self.alt_text)
    }

    /// Takes the stars that Glimt has for the file now, as `lacking` takes them.
    pub(crate) fn take_own_stars(&mut self, own_stars: Option<u8>) {
        if let Some(in_image) = self.stars_in_image {
            self.stars = own_stars.unwrap_or(in_image);
        }
    }
}

/// The fields a write of `write_keywords` changes. The others stay as the sidecar has them.
#[derive(Clone, Copy, PartialEq)]
enum Edited {
    Keywords,
    Comment,
    Both,
}

/// A sidecar's lock while it is held. It holds the lock file, if it could be made, and the
/// mutex in `SIDECAR_LOCKS` that its number picks.
pub(crate) type SidecarLock = (Option<std::fs::File>, std::sync::MutexGuard<'static, ()>);

/// The folders of the sidecars that one operation locks, each with who it is (`folder_id`).
/// Each folder is looked at once for the whole operation, as finding its file system's type
/// reads the mount table, so a Move of 500,000 files of one folder reads it once.
pub(crate) type FolderIds = std::collections::HashMap<PathBuf, Option<DiskIdentity>>;

/// The folders of `FOLDERS_OF_THE_JOB`, each with who it was when it was looked at and its
/// `folder_id`.
type FoldersLocked = std::collections::HashMap<PathBuf, (DiskIdentity, Option<DiskIdentity>)>;

/// Keeps the folders that the sidecar locks of this thread look up (`FOLDERS_OF_THE_JOB`) for
/// one job, from `for_this_job` until it is dropped at the job's end (`threads::told_work`).
/// The next job on the same thread looks each folder up again, as the folder may since have
/// been mounted anew with another file system at the same device and inode, or a link to it
/// pointed elsewhere. Before, the sidecar writer's thread, which lasts the whole session, kept
/// the lock it first found for a folder (#171). It is not `Send`, so it is dropped on the
/// thread whose folders it keeps, and it borrows the `threads::OneJob` that only `told_work`
/// makes, so it cannot outlive that job (#346).
pub(crate) struct FoldersOfOneJob<'job>(std::marker::PhantomData<(*const (), &'job OneJob)>);

impl<'job> FoldersOfOneJob<'job> {
    /// Starts keeping the folders that this thread's sidecar locks look up, for `job`.
    pub(crate) fn for_this_job(_job: &'job OneJob) -> Self {
        FOLDERS_OF_THE_JOB.set(Some(FoldersLocked::new()));
        FoldersOfOneJob(std::marker::PhantomData)
    }
}

impl Drop for FoldersOfOneJob<'_> {
    fn drop(&mut self) {
        FOLDERS_OF_THE_JOB.set(None);
    }
}

/// The RAW files and Adobe sidecars of each folder that one operation looks at, by their name
/// stem (`adobe_stem`). A folder is read once for the whole operation, and only when a RAW file
/// in it is asked about, so a folder of JPEG files is never read. Before, every RAW extension
/// was looked up in two cases for each file, about 56 lookups a file on a network share.
#[derive(Default)]
pub(crate) struct AdobeNames {
    folders: std::collections::HashMap<PathBuf, std::collections::HashMap<String, StemNames>>,
    /// The RAW files that the operation brings into a folder, by folder and name stem.
    arriving: std::collections::HashMap<(PathBuf, String), Vec<PathBuf>>,
}

impl AdobeNames {
    /// Returns the names for an operation that brings files to the names `arriving` (an Undo, a
    /// move, a rename). A RAW file among them counts as another RAW file of its name stem for
    /// each of the others, because it will be there too.
    pub(crate) fn arriving(arriving: impl IntoIterator<Item = PathBuf>) -> Self {
        let mut names = Self::default();
        for path in arriving.into_iter().filter(|p| is_adobe_raw(p)) {
            if let Some((dir, stem)) = adobe_stem(&path) {
                let key = (dir.to_owned(), stem);
                names.arriving.entry(key).or_default().push(path);
            }
        }
        names
    }

    /// Returns the names for an operation that takes the files `leaving` away (a move, its
    /// Undo), with the folders of the RAW files among them read now, before the first one goes.
    /// A folder read later would miss a RAW file that was away at that moment and then came
    /// back, and the stem's sidecar would leave without it.
    pub(crate) fn leaving<'a>(leaving: impl IntoIterator<Item = &'a PathBuf>) -> Self {
        let mut names = Self::default();
        for path in leaving.into_iter().filter(|p| is_adobe_raw(p)) {
            names.of_stem(path);
        }
        names
    }

    /// Returns the RAW files and Adobe sidecars in the folder of `path` that have its name stem.
    /// Returns `None` when there are none, also when the folder cannot be read.
    fn of_stem(&mut self, path: &Path) -> Option<&StemNames> {
        let (dir, stem) = adobe_stem(path)?;
        let folder = (self.folders.entry(dir.to_owned())).or_insert_with(|| list_adobe_names(dir));
        folder.get(&stem)
    }
}

/// The RAW files and Adobe sidecars of one name stem in a folder, by their names there.
#[derive(Default)]
struct StemNames {
    raw_files: Vec<std::ffi::OsString>,
    sidecars: Vec<std::ffi::OsString>,
}

/// A sidecar that an act found right then beside its photo (`sidecars_moving_with`,
/// `sidecar_found`), and so did not pick before a wait, or that it put at a new name itself
/// (`follow`). Only this module makes one, so no other module can give a user's file as a
/// sidecar found (`Checked::sidecar_found`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct FoundSidecar(PathBuf);

impl FoundSidecar {
    /// Returns the sidecar's name.
    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    /// Returns the sidecar's name, for what keeps it past the act, which no longer counts as
    /// found then.
    pub(crate) fn into_path(self) -> PathBuf {
        self.0
    }

    /// The sidecar at `path` in a test, which plans renames of names it made up.
    #[cfg(test)]
    pub(crate) fn in_a_test(path: PathBuf) -> FoundSidecar {
        FoundSidecar(path)
    }
}

/// A sidecar found is compared with a path in the tests.
#[cfg(test)]
impl PartialEq<PathBuf> for FoundSidecar {
    fn eq(&self, other: &PathBuf) -> bool {
        self.0 == *other
    }
}

/// The sidecars of a file that all followed it (`follow`).
#[derive(Debug)]
pub struct Followed {
    /// Each sidecar that followed, `(from, to, how)`, copied or moved, which its caller takes
    /// back when the file goes back after all (a copy whose file is not the one copied).
    pub followed: Vec<(PathBuf, FoundSidecar, Transfer)>,
    /// Each sidecar among those that followed that was copied, as it could not be moved.
    pub left_behind: Vec<LeftBehind>,
}

/// The sidecars of a file that could not all follow it (`follow`).
#[derive(Debug)]
pub struct NotFollowed {
    /// Each sidecar that could not follow, by its name where it stays and by its new name, where
    /// it could not be put, with the error and how its step failed.
    pub failed: Vec<(FoundSidecar, FoundSidecar, std::io::Error, StepFailed)>,
    /// Each sidecar that followed, `(from, to, how)`, copied or moved. The caller takes these
    /// back only once the file itself is back, so that they never part from it.
    pub followed: Vec<(PathBuf, FoundSidecar, Transfer)>,
    /// Each sidecar among those that followed that was copied, as it could not be moved.
    pub left_behind: Vec<LeftBehind>,
}

/// A sidecar that could not be moved with its file (`follow`). One of someone else's in a shared
/// folder was copied to its new name instead. A symbolic link is never copied, so it has no
/// copy. Either way it stays at its old name, where the next file of that name would read it as
/// its own, so the user is told.
#[derive(Debug)]
pub struct LeftBehind {
    pub sidecar: PathBuf,
    /// The copy at the new name, or `None` for a link, which was not copied.
    pub copy: Option<PathBuf>,
    /// Why it could not be moved.
    pub error: std::io::Error,
}

impl LeftBehind {
    /// Returns the text that tells the user where the sidecar is still, and why.
    pub fn told(&self) -> crate::support::format::ShownText {
        let (sidecar, e) = (escaped_name(&self.sidecar), &self.error);
        let Some(copy) = &self.copy else {
            return crate::tf!(
                "{sidecar} is a link and could not be moved ({e}), so it stays at its old name",
                sidecar,
                e
            );
        };
        let copy = escaped_name(copy);
        crate::tf!(
            "{sidecar} could not be moved ({e}), so it was copied to {copy} and is still at its old name too",
            sidecar,
            e,
            copy
        )
    }
}

fn parse_alt_text(xmp: &Packet) -> AltText {
    AltText {
        text: language_text(xmp, ALT),
        extended_description: language_text(xmp, EXTENDED),
    }
}

/// `read` and `tree_paths` of `path`, and its alt text and extended description (from its
/// sidecar if that has them, and otherwise from the image), for the panel. Its sidecar and the
/// XMP inside it are each read once, because on a network share each reading of a large photo
/// costs.
pub fn read_all(path: &Path) -> (KeywordsAndComment, Vec<String>, AltText) {
    let side = own_sidecar_text(path);
    let inside = std::cell::OnceCell::new();
    let inside = || inside.get_or_init(|| embedded(path)).clone();
    let source = (side.clone())
        .filter(has_keywords_or_comment)
        .or_else(inside);
    let alt_text = side.filter(has_alt_text).or_else(inside);
    (
        source
            .as_ref()
            .map_or_else(KeywordsAndComment::default, parse),
        source.map_or_else(Vec::new, |x| tree_paths_in(&x)),
        alt_text.map_or_else(AltText::default, |x| parse_alt_text(&x)),
    )
}

/// Writes the fields of `change` that were edited to the sidecar of `path`, and everything else
/// in it stays, also the field that was not edited. So an extended description that another
/// window saved after the panel read the file is not written over by an edit of the alt text.
/// Fields the image holds itself and that were cleared are written empty, as the comment is.
pub fn write_alt_text(path: &Path, change: &AltTextChange) -> Result<(), ShownText> {
    // The image's own XMP is read before the lock, because its read may wait for the decodes'
    // budget, and every other write of a sidecar under this lock would wait with it.
    let inside = read_embedded(path)?;
    let _lock = lock_sidecar(path);
    let own = (inside.as_ref()).is_some_and(|x| parse_alt_text(x) != AltText::default());
    let fields = [&change.text, &change.extended_description];
    let clears_only = fields
        .iter()
        .all(|f| f.as_deref().is_none_or(str::is_empty));
    let if_missing = match clears_only && !own {
        true => IfMissing::LeaveMissing,
        false => IfMissing::Create,
    };
    update(path, if_missing, |x| {
        set_alt_text(x, change, inside.as_ref(), own)
    })
}

/// `xmp` with the fields of `change` that were edited, each in place of the language shown, and
/// their other languages kept (`language_alternative`). A field that was not edited stays as
/// `xmp` has it. When `xmp` has neither field, they are taken from `inside`, the image's own
/// XMP, and the field not edited is written as the image has it. The alt text is read whole from
/// a sidecar that has either field (`read_all`), so before, an edit of one hid the image's
/// other. Returns `None` if `xmp` has no rdf:Description.
fn set_alt_text(
    xmp: &Packet,
    change: &AltTextChange,
    inside: Option<&Packet>,
    say_empty: bool,
) -> Option<Packet> {
    let from_image = !has_alt_text(xmp);
    let from = inside.filter(|_| from_image).unwrap_or(xmp);
    let fields = [
        (ALT, &change.text),
        (EXTENDED, &change.extended_description),
    ];
    // A field not edited is written with its own text, and nothing when the image has none.
    let written: Vec<(&str, String, bool)> = (fields.into_iter())
        .filter_map(|(tag, text)| match text {
            Some(text) => Some((tag, text.clone(), say_empty)),
            None if from_image => Some((tag, language_text(from, tag), false)),
            None => None,
        })
        .collect();
    let mut edited_out = xmp.clone();
    for (tag, ..) in &written {
        edited_out = edited_out.without_property(tag);
    }
    let uri = "http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/";
    edited_out.with_elements_added("Iptc4xmpCore", uri, |prefix| {
        (written.iter())
            .map(|(tag, text, say_empty)| {
                language_alternative(from, tag, text, *say_empty, &named(prefix, tag))
            })
            .collect()
    })
}

/// Whether two keywords are the same one. Letter case does not count ("Oslo" and "oslo").
pub fn same_keyword(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The keywords without repeats, each as first written.
fn unique(keywords: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for k in keywords {
        if !out.iter().any(|o| same_keyword(o, &k)) {
            out.push(k);
        }
    }
    out
}

/// The keyword of a keyword tree path, which is its last level.
fn keyword_of_path(tag: &str) -> &str {
    tag.rsplit('|').next().unwrap_or(tag)
}

/// Whether an image with `keywords` and keyword tree `paths` has `tag`. It must have the
/// keyword, and the path too unless no path ends in that keyword (as when a program that
/// writes keywords only set it).
pub fn has_tag(keywords: &[String], paths: &[String], tag: &str) -> bool {
    let name = keyword_of_path(tag);
    keywords.iter().any(|k| same_keyword(k, name))
        && (paths.iter().any(|p| same_keyword(p, tag))
            || !paths.iter().any(|p| same_keyword(keyword_of_path(p), name)))
}

/// Set keyword tree path `tag` on or off in `keywords` and `paths`. Its keyword is added once,
/// and taken off only when no other path ends in it ("Events|Oslo" off keeps Oslo for
/// "Places|Norway|Oslo").
pub fn set_tag(keywords: &mut Vec<String>, paths: &mut Vec<String>, tag: &str, on: bool) {
    let name = keyword_of_path(tag);
    paths.retain(|p| !same_keyword(p, tag));
    if on {
        paths.push(tag.to_owned());
        if !keywords.iter().any(|k| same_keyword(k, name)) {
            keywords.push(name.to_owned());
        }
    } else if !paths.iter().any(|p| same_keyword(keyword_of_path(p), name)) {
        keywords.retain(|k| !same_keyword(k, name));
    }
}

/// The keyword tree paths (lr:hierarchicalSubject) of `path`, from where `read` takes the
/// keywords: the sidecar, or else the XMP inside the image. The writers read them with the
/// keywords from the sidecar they write (`write_keywords`), and the panel with everything else
/// (`read_all`).
#[cfg(test)]
fn tree_paths(path: &Path) -> Vec<String> {
    source(path).map_or_else(Vec::new, |x| tree_paths_in(&x))
}

/// The keyword tree paths that the XMP packet `xmp` holds: those of lr:hierarchicalSubject and
/// of the lists with "/" between the levels (`SLASHED_TREE_LISTS`), together. A program may have
/// written one list and not the others, so a path that only one holds is kept, and the writers
/// write it into each of them.
fn tree_paths_in(xmp: &Packet) -> Vec<String> {
    let piped = list_items(xmp, "lr:hierarchicalSubject");
    // A slashed entry that is a path of lr:hierarchicalSubject with "/" for "|" is that path.
    // So a level that holds a "/" itself, as in Music|AC/DC, is not split into two.
    let slashed: Vec<String> = (SLASHED_TREE_LISTS.iter())
        .flat_map(|(list, ..)| list_items(xmp, list))
        .filter(|entry| !piped.iter().any(|p| p.replace('|', "/") == *entry))
        .map(|p| p.replace('/', "|"))
        .collect();
    unique(piped.into_iter().chain(slashed))
}

/// The XMP the keywords and comment of `path` come from. It is the sidecar if that has them,
/// and otherwise the image's own.
fn source(path: &Path) -> Option<Packet> {
    own_sidecar_text(path)
        .filter(has_keywords_or_comment)
        .or_else(|| embedded(path))
}

/// Whether `xmp` has keywords or a comment, as top-level elements (`has_property`).
fn has_keywords_or_comment(xmp: &Packet) -> bool {
    xmp.has_property("dc:subject") || xmp.has_property("dc:description")
}

/// Whether `xmp` has alt text or an extended description, as top-level elements
/// (`has_property`). The panel reads both from a sidecar that has either, and an edit takes
/// them from the same packet.
fn has_alt_text(xmp: &Packet) -> bool {
    xmp.has_property(ALT) || xmp.has_property(EXTENDED)
}

/// Reads the sidecar of `path` as text for the panel and the search. Returns `None` when there
/// is none, when it cannot be read or is not UTF-8, and when it is a link (`own_sidecar`).
fn own_sidecar_text(path: &Path) -> Option<Packet> {
    let bytes = own_sidecar(path).ok()??;
    std::str::from_utf8(&bytes)
        .is_ok()
        .then(|| Packet::from_bytes(bytes))
}

/// Reads the sidecar of `path`, the one way a sidecar is read. Returns `None` when there is
/// none or when it is a link, and an error when one is there that cannot be read (no
/// permission, a folder), which a writer must not write over. A sidecar that is a link is not
/// the photo's own, because a downloaded folder could point it at another file of the user's,
/// whose contents would then show for this photo or be copied with it. The link is refused by
/// the open itself, so one swapped in after a look at the name is not read through either. A
/// photo whose name is too long for ".xmp" after it has no sidecar (ENAMETOOLONG). Before, that
/// was an error, and every crop or Save As of such a photo was refused.
pub(crate) fn own_sidecar(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    #[cfg(test)]
    SIDECAR_READS.set(SIDECAR_READS.get() + 1);
    match crate::images::decode::read_unlinked(&sidecar(path)) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) if matches!(e.raw_os_error(), Some(libc::ELOOP | libc::ENAMETOOLONG)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Looks whether a new image that Glimt names may take `path` as far as its sidecar goes: no
/// sidecar is at its sidecar name. A sidecar left there without its image holds keywords that
/// are not the new image's, and may be their only copy, so the name is not used, and the error
/// names that sidecar and says what to do, as the file list does not show it. A name too long
/// for a sidecar has none there, which leaves the name free unless `will_have_one`, a new image
/// that gets a sidecar of its own. Returns the error to tell: `AlreadyExists` for a sidecar
/// there, or the look's own error when it failed, which says nothing either way.
///
/// The caller holds the sidecar's lock `_sidecar_lock` (`lock_sidecar`) from this look until
/// the new image has its name, so that no sidecar is written at that name in between.
pub(crate) fn check_no_sidecar(
    path: &Path,
    will_have_one: bool,
    _sidecar_lock: &SidecarLock,
) -> std::io::Result<()> {
    let side = sidecar(path);
    let named = escaped_name(&side);
    match crate::files::file_io::check_free(&side) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(libc::ENAMETOOLONG) && !will_have_one => Ok(()),
        Err(e) if e.raw_os_error() == Some(libc::ENAMETOOLONG) => {
            Err(std::io::Error::new(e.kind(), format!("{named}: {e}")))
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(std::io::Error::new(
            e.kind(),
            crate::tf!(
                "{sidecar} is a sidecar left there without its image, so the name is not used; move or delete it to use the name",
                sidecar = named
            ),
        )),
        Err(e) => Err(std::io::Error::new(
            e.kind(),
            crate::tf!("could not look at {name}: {e}", name = named, e),
        )),
    }
}

/// `<file>.xmp`, next to the file.
pub fn sidecar(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".xmp");
    path.with_file_name(name)
}

/// The keywords and comment of `path`, from its sidecar if that has them, and otherwise from
/// the image.
pub fn read(path: &Path) -> KeywordsAndComment {
    source(path).map_or_else(KeywordsAndComment::default, |x| parse(&x))
}

/// `read`, and the stars that the file holds (`stars_from`), or `None` when they could not be read,
/// for the search. Its sidecar and the XMP inside it are each read once.
pub(crate) fn read_with_stars(path: &Path) -> (KeywordsAndComment, Option<u8>) {
    let side = own_sidecar(path).map(|side| side.map(Packet::from_bytes));
    let inside = std::cell::OnceCell::new();
    let inside = || inside.get_or_init(|| read_embedded(path).ok()).clone();
    let stars = stars_from(&side, inside);
    let side = side.ok().flatten().filter(Packet::is_text);
    let source = (side.filter(has_keywords_or_comment)).or_else(|| inside().flatten());
    let read = source.map_or_else(KeywordsAndComment::default, |x| parse(&x));
    (read, stars)
}

/// Returns the stars that the file at `path` holds (`stars_from`), without its keywords.
#[cfg(feature = "marks")]
pub(crate) fn stars(path: &Path) -> Option<u8> {
    let side = own_sidecar(path).map(|side| side.map(Packet::from_bytes));
    stars_from(&side, || match crate::files::external::is_video(path) {
        true => Some(None),
        false => read_embedded(path).ok(),
    })
}

/// Returns the stars that a file holds, 0 to 5: from its sidecar `side` if that has a rating, and
/// otherwise from the XMP `inside` it. Returns `None` when either could not be read. It is the
/// one rule for a row, the search and `--remote info`, so that they never tell different stars.
fn stars_from(
    side: &std::io::Result<Option<Packet>>,
    inside: impl FnOnce() -> Option<Option<Packet>>,
) -> Option<u8> {
    match side.as_ref().ok()?.as_ref().and_then(rating) {
        Some(stars) => Some(stars),
        None => Some(inside()?.as_ref().and_then(rating).unwrap_or(0)),
    }
}

/// Returns the stars of xmp:Rating in `xmp`, or `None` when it has no rating. A rejected image
/// (-1) and a value that is no number have no stars, and one above 5 has 5.
fn rating(xmp: &Packet) -> Option<u8> {
    let rating = xmp.property_text("xmp:Rating")?.trim().parse::<f32>();
    // The cast takes a number below 0, or none, as 0.
    Some((rating.unwrap_or(0.0) as u8).min(5))
}

/// The XMP packet inside the image, for the panel and the search, which show one that could
/// not be read as none (`read_embedded`).
fn embedded(path: &Path) -> Option<Packet> {
    read_embedded(path).ok().flatten()
}

/// Reads the XMP packet inside the image. A JPEG's is read from its first 256 KB, as its EXIF
/// is. Returns `None` when the image has no XMP that Glimt reads. Returns an error that names the
/// image when its file could not be read, as on a share that stopped answering, or its reader
/// refused the packet, judged as a copy judges it (`save::is_failed_read`). A sidecar written
/// then would start without the image's own keywords, and hide them from then on.
fn read_embedded(path: &Path) -> Result<Option<Packet>, ShownText> {
    const JPEG: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
    let is_raw = crate::model::listing::has_ext(path, crate::images::raw::EXTS);
    let judged = |e: image::ImageError| match crate::images::save::is_failed_read(&e, is_raw) {
        true => Err(crate::tf!(
            "the metadata of {name} could not be read, and its sidecar is not written without it: {e}",
            name = escaped_name(path),
            e
        )),
        false => Ok(None),
    };
    let bytes = match crate::metadata::exif::jpeg_app1(path, JPEG) {
        Some(found) => found.map(|found| found[JPEG.len()..].to_vec()),
        None => {
            use image::ImageDecoder;
            // A JPEG under another name is read whole, which counts in the decodes' budget.
            let _job = crate::images::decode::start_decode_job();
            let reader = match crate::images::decode::image_reader(path) {
                Ok(reader) => reader,
                // A write refuses an image that is gone by itself, and a file too large to be
                // read whole has no XMP that it could give, as a copy of it has none.
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::FileTooLarge
                    ) =>
                {
                    return Ok(None);
                }
                Err(e) => return judged(image::ImageError::IoError(e)),
            };
            let read = match reader.format() {
                // The image crate reads no TIFF's XMP of more than a 32nd of its pixels' bytes,
                // and a DNG's first image is a small preview, so their keywords were not shown.
                // An ORF or RW2 is a TIFF with a header of its own, so its format is not known.
                Some(image::ImageFormat::Tiff) => tiff_xmp(path),
                None if is_raw => tiff_xmp(path),
                _ => (reader.into_decoder()).and_then(|mut decoder| decoder.xmp_metadata()),
            };
            match read {
                Ok(bytes) => bytes,
                Err(e) => return judged(e),
            }
        }
    };
    // A packet that is not UTF-8 is none that the panel and the search read.
    let text = bytes.filter(|bytes| std::str::from_utf8(bytes).is_ok());
    Ok(text.map(Packet::from_bytes))
}

/// Reads the XMP packet of a TIFF, or of a RAW read as one such as a DNG (tag 700 of its first
/// image), for the info panel, the search and a copy alike. A classic TIFF's first IFD is read
/// without its image (`exif::first_ifd_entry`), because a first image of a kind the tiff crate
/// does not decode, such as a DNG's raw sensor data, made its XMP look absent. A BigTIFF is read
/// by the tiff crate. The packet is counted in the decodes' budget before it is read, and a
/// count that claims more bytes than the file holds, or more than the read cap of a decode
/// (`MAX_DECODE_BYTES`), is refused as a limit before anything is allocated. Returns `None` when
/// the TIFF has no XMP.
pub(crate) fn tiff_xmp<'a>(
    file: impl crate::images::decode::ImageBytes<'a>,
) -> image::ImageResult<Option<Vec<u8>>> {
    use crate::metadata::exif::FirstIfdEntry;
    use std::io::{Read, Seek};
    use tiff::tags::{Tag, Type};
    let xmp_tag = Tag::Unknown(700);
    let read = || -> tiff::TiffResult<Option<Vec<u8>>> {
        let mut reader = file.open_reader()?;
        let length = reader.seek(std::io::SeekFrom::End(0))?;
        // Returns the bytes to read the packet into, with their reservation in the budget.
        let room_for = |kind: Option<Type>, count: u64| {
            if !matches!(kind, Some(Type::BYTE | Type::UNDEFINED)) {
                return Err(tiff::TiffError::FormatError(
                    tiff::TiffFormatError::InvalidTypeForTag,
                ));
            }
            if count > length.min(crate::images::decode::MAX_DECODE_BYTES) {
                return Err(tiff::TiffError::LimitsExceeded);
            }
            let counted = crate::images::decode::reserve_from_budget(count)
                .map_err(|_| tiff::TiffError::LimitsExceeded)?;
            Ok((counted, vec![0u8; usize::try_from(count)?]))
        };
        match crate::metadata::exif::first_ifd_entry(&mut reader, xmp_tag.to_u16())? {
            FirstIfdEntry::Missing => Ok(None),
            FirstIfdEntry::Found {
                field_type,
                count,
                at,
            } => {
                let (_counted, mut packet) = room_for(Type::from_u16(field_type), count.into())?;
                reader.seek(std::io::SeekFrom::Start(at))?;
                reader.read_exact(&mut packet)?;
                Ok(Some(packet))
            }
            FirstIfdEntry::NotClassicTiff => {
                reader.rewind()?;
                let mut decoder = tiff::decoder::Decoder::new(reader)?;
                let mut ifd = decoder.image_ifd();
                let Some(entry) = ifd.find_entry(xmp_tag) else {
                    return Ok(None);
                };
                let (_counted, mut packet) = room_for(Some(entry.field_type()), entry.count())?;
                ifd.find_tag_bytes(xmp_tag, &mut packet, 0)?;
                Ok(Some(packet))
            }
        }
    };
    read().map_err(|e| match e {
        tiff::TiffError::IoError(e) => image::ImageError::IoError(e),
        tiff::TiffError::LimitsExceeded => image::ImageError::Limits(
            image::error::LimitError::from_kind(image::error::LimitErrorKind::InsufficientMemory),
        ),
        e => image::ImageError::Decoding(image::error::DecodingError::new(
            image::ImageFormat::Tiff.into(),
            e,
        )),
    })
}

/// Writes the fields that were edited (`None` means as it is on disk). The keywords' change is
/// applied to the keywords on disk, read and written as one change under the sidecar's lock. So
/// keywords that another window or a background job set since the panel read the file stay,
/// and everything else in the sidecar stays too. Keywords or a comment the image holds itself
/// and that were cleared are written as empty elements, because if they were left out, the
/// image's own would be read again. Returns the keywords and comment as written.
pub fn write_changed(
    path: &Path,
    keywords: Option<KeywordChange>,
    comment: Option<String>,
) -> Result<KeywordsAndComment, ShownText> {
    let edited = match (&keywords, &comment) {
        (_, None) => Edited::Keywords,
        (None, Some(_)) => Edited::Comment,
        (Some(_), Some(_)) => Edited::Both,
    };
    write_keywords(path, edited, |meta, _| {
        if let Some(change) = keywords {
            change.apply(&mut meta.keywords);
        }
        if let Some(c) = comment {
            meta.comment = c;
        }
    })
}

/// Adds each of `keywords` that `have` lacks to it, at its end.
pub fn add_to(have: &mut Vec<String>, keywords: &[String]) {
    for k in keywords {
        if !have.iter().any(|m| same_keyword(m, k)) {
            have.push(k.clone());
        }
    }
}

/// Add `keywords` to those `path` has, read and written as one change.
pub fn add_keywords(path: &Path, keywords: &[String]) -> Result<(), ShownText> {
    let added = write_keywords(path, Edited::Keywords, |meta, _| {
        add_to(&mut meta.keywords, keywords)
    });
    added.map(drop)
}

/// Changes the keywords, comment and keyword tree paths of `path` with `edit`, and writes the
/// fields that were `edited` and the paths to its sidecar, under the sidecar's lock.
/// Returns the keywords and comment as written. It is the one way keywords are written. `edit`
/// is given them as read from the sidecar that is written, when that has keywords or a comment,
/// and otherwise from the image, so the sidecar is read once. Before, the writers read the
/// keywords first and the sidecar again to write it, and a first read that failed on a share
/// while the second did not wrote the image's keywords over the sidecar's own. The paths come
/// from where the keywords come from, so a hierarchy that only the image holds is not flattened
/// when its first sidecar is made. An edit of the comment alone leaves every keyword list as the
/// sidecar has it. Keywords or a comment that the image holds itself and that were cleared are
/// written as empty elements, because if they were left out, the image's own would be read
/// again. Nothing is written when `edit` changes nothing.
fn write_keywords(
    path: &Path,
    edited: Edited,
    edit: impl FnOnce(&mut KeywordsAndComment, &mut Vec<String>),
) -> Result<KeywordsAndComment, ShownText> {
    // The image's own XMP is read before the lock, as `write_alt_text` reads it.
    let inside = read_embedded(path)?;
    let _lock = lock_sidecar(path);
    let own = inside
        .as_ref()
        .is_some_and(|x| parse(x) != KeywordsAndComment::default());
    // The image's own lists are countered in the sidecar, as its dc:subject is.
    let lists_in_image: Vec<&str> = (SLASHED_TREE_LISTS.iter())
        .map(|(list, ..)| *list)
        .filter(|list| inside.as_ref().is_some_and(|x| x.has_property(list)))
        .collect();
    let mut written = KeywordsAndComment::default();
    // An image without XMP of its own gives nothing to read.
    let no_packet = Packet::default();
    update(path, IfMissing::Create, |x| {
        let from = match has_keywords_or_comment(x) {
            true => x,
            false => inside.as_ref().unwrap_or(&no_packet),
        };
        let (mut meta, mut paths) = (parse(from), tree_paths_in(from));
        let read = (meta.clone(), paths.clone());
        edit(&mut meta, &mut paths);
        written = meta.clone();
        if (&meta, &paths) == (&read.0, &read.1) {
            return Some(x.clone());
        }
        let (meta, paths) = (&meta, &paths);
        // A sidecar without dc:subject takes the keywords that were read, so that a new one
        // does not hide the image's.
        if edited == Edited::Comment && x.has_property("dc:subject") {
            return set_comment(x, from, &meta.comment, own);
        }
        let x = with_paths(x.clone(), paths)?;
        let x = match edited {
            Edited::Keywords => set_keywords(&x, from, meta, own)?,
            Edited::Comment | Edited::Both => set_keywords_and_comment(&x, from, meta, own)?,
        };
        with_slashed_tree_lists(x, &lists_in_image)
    })?;
    Ok(written)
}

/// Returns what the image at `path` has that its sidecar has no field for. `own_stars` are the
/// stars that Glimt has for it, 0 when the user took them off, and `None` when those inside the
/// image count. Returns an error when either could not be read, or when the sidecar is one that
/// no write changes.
pub(crate) fn lacking(path: &Path, own_stars: Option<u8>) -> Result<Lacking, ShownText> {
    let side = sidecar(path);
    refuse_link(&side)?;
    let unread = |e: ShownText| crate::untranslated!("{name}: {e}", name = escaped_name(&side), e);
    let packet = match own_sidecar(path).map_err(|e| unread(ShownText::of_error(&e)))? {
        None => None,
        Some(bytes) => match String::from_utf8(bytes) {
            Ok(text) => Some(Packet::from_bytes(text.into_bytes())),
            Err(e) => return Err(unread(ShownText::of_error(&e))),
        },
    };
    let inside = read_embedded(path)?;
    let Some(side) = packet else {
        return Ok(Lacking {
            has_sidecar: false,
            ..lacking_in(&Packet::default(), inside.as_ref(), own_stars)
        });
    };
    let lacking = lacking_in(&side, inside.as_ref(), own_stars);
    // One without an rdf:Description takes no field, so its write would fail.
    if lacking.has_any_of(SidecarFields::ALL)
        && with_lacking(&side, inside.as_ref(), own_stars, SidecarFields::ALL).is_none()
    {
        return Err(unread(ShownText::untranslated(UNREADABLE)));
    }
    Ok(lacking)
}

/// `lacking` of the packets of a sidecar, `side`, and of the image, `inside`.
///
/// The comment is not lacking in a sidecar with a keyword tree and no dc:subject, when the image
/// has keywords. Glimt reads keywords and comment from the image then (`has_keywords_or_comment`),
/// and a comment in the sidecar would hide the image's keywords.
fn lacking_in(side: &Packet, inside: Option<&Packet>, own_stars: Option<u8>) -> Lacking {
    let read = inside.map_or_else(KeywordsAndComment::default, parse);
    let stars_in_image =
        (!side.has_property("xmp:Rating")).then(|| inside.and_then(rating).unwrap_or(0));
    // Another program may have written the keywords as a tree alone, which are keywords too.
    let has_tree = std::iter::once("lr:hierarchicalSubject")
        .chain(SLASHED_TREE_LISTS.iter().map(|(list, ..)| *list))
        .any(|list| side.has_property(list));
    let has_subject = side.has_property("dc:subject");
    // The image may have its keywords as a tree alone too.
    let keywords = match read.keywords.len() {
        0 => inside.map_or(0, |x| tree_paths_in(x).len()),
        n => n,
    };
    let would_hide_keywords = has_tree && !has_subject && keywords > 0;
    let lacks_comment = !side.has_property("dc:description") && !read.comment.is_empty();
    Lacking {
        has_sidecar: true,
        stars: stars_in_image.map_or(0, |in_image| own_stars.unwrap_or(in_image)),
        stars_in_image,
        keywords: match has_tree || has_subject {
            true => 0,
            false => keywords,
        },
        comment: lacks_comment && !would_hide_keywords,
        comment_left_out: lacks_comment && would_hide_keywords,
        alt_text: !has_alt_text(side)
            && inside.is_some_and(|x| parse_alt_text(x) != AltText::default()),
    }
}

/// Writes those of `fields` that the sidecar of `path` lacks (`lacking`) to it, or to a new one.
/// What it lacks is judged again under its lock, so a field that another program wrote meanwhile
/// stays as it is.
pub(crate) fn fill_in_sidecar(
    path: &Path,
    own_stars: Option<u8>,
    fields: SidecarFields,
) -> Result<FilledIn, ShownText> {
    // The image's own XMP is read before the lock, as `write_alt_text` reads it. A photo that took
    // the name after the read would get it, which a disk without inodes tells by this alone.
    let before = fingerprint_before_reading(path).map_err(|e| ShownText::of(&e))?;
    let inside = read_embedded(path)?;
    let _lock = lock_sidecar(path);
    is_still_the_file(path, KnownAs::fingerprint(before)).map_err(|e| ShownText::of(&e))?;
    let (mut left, mut is_written) = (Lacking::default(), false);
    update(path, IfMissing::Create, |x| {
        let filled = with_lacking(x, inside.as_ref(), own_stars, fields)?;
        left = lacking_in(&filled, inside.as_ref(), own_stars);
        is_written = filled != *x;
        Some(filled)
    })?;
    Ok((left, is_written))
}

/// Makes a sidecar for the image at `path` with all that `lacking` finds, and returns whether it
/// did. One that is there, or that cannot be looked at, is left as it is, and none is made for an
/// image that was moved, renamed or deleted, or is no longer the `image` listed, nor when the work
/// `is_put_off`.
pub(crate) fn make_sidecar(
    image: &ListedFile,
    own_stars: Option<u8>,
    is_put_off: &std::sync::atomic::AtomicBool,
) -> Result<bool, ShownText> {
    use crate::files::file_io::is_surely_gone;
    let path = image.path();
    let is_left_out = || {
        is_put_off.load(std::sync::atomic::Ordering::Relaxed)
            || !is_surely_gone(&sidecar(path))
            || is_surely_gone(path)
            || image.check().is_err()
    };
    if is_left_out() {
        return Ok(false);
    }
    let before = fingerprint(path);
    let inside = read_embedded(path)?;
    let _lock = lock_sidecar(path);
    // As in `fill_in_sidecar`, but nothing is told, as nobody asked for this sidecar.
    let is_the_one_read = before.is_some_and(|f| still_as_fingerprinted(path, f).is_some());
    if is_left_out() || !is_the_one_read {
        return Ok(false);
    }
    let mut is_made = false;
    update(path, IfMissing::Create, |x| {
        let filled = with_lacking(x, inside.as_ref(), own_stars, SidecarFields::ALL)?;
        is_made = filled != *x;
        Some(filled)
    })?;
    Ok(is_made)
}

/// `side` with those of `fields` that it lacks, from `inside` and `own_stars`. The keywords and
/// the comment are read from a sidecar that has either (`source`), so one that has neither gets
/// both when either is asked for, or it would hide the other in the image. Returns `None` if
/// `side` has no rdf:Description.
fn with_lacking(
    side: &Packet,
    inside: Option<&Packet>,
    own_stars: Option<u8>,
    fields: SidecarFields,
) -> Option<Packet> {
    let lacking = lacking_in(side, inside, own_stars);
    let no_packet = Packet::default();
    let from = inside.unwrap_or(&no_packet);
    let read = parse(from);
    let mut filled = side.clone();
    if fields.stars && lacking.stars > 0 {
        filled = set_rating(&filled, lacking.stars)?;
    }
    let (keywords, comment) = (
        fields.keywords && lacking.keywords > 0,
        fields.comment && lacking.comment,
    );
    let both = (keywords || comment) && !has_keywords_or_comment(side);
    if keywords || (both && lacking.keywords > 0) {
        let lists_in_image: Vec<&str> = (SLASHED_TREE_LISTS.iter())
            .map(|(list, ..)| *list)
            .filter(|list| from.has_property(list))
            .collect();
        filled = with_paths(filled, &tree_paths_in(from))?;
        // Without keywords of its own, the image's tree is all there is to write.
        if !read.keywords.is_empty() {
            filled = with_keywords(&filled, &read.keywords, |_| String::new(), false)?;
        }
        filled = with_slashed_tree_lists(filled, &lists_in_image)?;
    }
    if comment || (both && lacking.comment) {
        filled = set_comment(&filled, from, &read.comment, false)?;
    }
    if fields.alt_text && lacking.alt_text {
        let alt_text = parse_alt_text(from);
        let change = AltTextChange {
            text: Some(alt_text.text),
            extended_description: Some(alt_text.extended_description),
        };
        filled = set_alt_text(&filled, &change, inside, false)?;
    }
    Some(filled)
}

/// Runs `write`, a sidecar write of `file`, which has `file` checked to be the file the list
/// showed (`ListedFile::check`) under the sidecar's lock, right before its sidecar is written
/// (`update`). Another window's Rename Many holds that lock while it swaps names, so a check
/// before the lock passed, waited for the swap, and wrote on the other photo's sidecar.
/// Returns what `write` returns, and the error of the check when it refused the write.
pub(crate) fn write_for<R>(file: &ListedFile, write: impl FnOnce() -> R) -> (R, Option<ShownText>) {
    WRITING_FOR.set(Some((file.clone(), None)));
    let written = write();
    let refused = WRITING_FOR.take().and_then(|(_, refused)| refused);
    (written, refused)
}

/// Holds the lock of the sidecar of `path` while it is read and written again, by this
/// window's threads and by every other Glimt window. So keywords added in the background, stars
/// saved and a comment edited in another window meanwhile each keep what the others wrote.
///
/// It is one of 64 locks, chosen by the sidecar's folder and name (`sidecar_hash`). Within this
/// Glimt it is a mutex, and across windows a lock file in Glimt's runtime folder, not one beside
/// the sidecar in the user's folder. The mutex is always taken, so two threads of this Glimt
/// wait for each other also when the lock file cannot be made for one of them (a full runtime
/// folder) and can for the other. There are 64 locks, so a sidecar on a share that stopped
/// answering holds up only the sidecars of its own lock, not every write of the window. A move
/// holds it too, so a write that waited finds the photo gone, not its old name free for a
/// sidecar.
pub(crate) fn lock_sidecar(path: &Path) -> SidecarLock {
    let side = sidecar(path);
    let hash = sidecar_hash(&side, known_folder_id(&side).as_ref());
    lock_by_hash(lock_dir().as_deref(), hash)
}

/// `lock_sidecar` for one file of an operation over many, which looks at each folder once
/// (`FolderIds`).
pub(crate) fn lock_sidecar_among(path: &Path, folders: &mut FolderIds) -> SidecarLock {
    lock_sidecar_in(lock_dir().as_deref(), path, folders)
}

fn lock_sidecar_in(dir: Option<&Path>, path: &Path, folders: &mut FolderIds) -> SidecarLock {
    lock_by_hash(dir, sidecar_hash_among(&sidecar(path), folders))
}

/// Takes the lock of the sidecar whose hash is `hash` (`sidecar_hash`): its mutex, and its lock
/// file in `dir` when there is one.
fn lock_by_hash(dir: Option<&Path>, hash: u64) -> SidecarLock {
    let guard = lock_even_if_poisoned(lock_of(sidecar_lock_key(hash)));
    (
        dir.and_then(|d| lock_file(d, lock_file_number(hash))),
        guard,
    )
}

/// Returns `folder_id` of the folder of the sidecar `side`. The folder is looked at once for
/// each file, as in 0.82, and its `folder_id` is worked out again only when this thread's job
/// has not seen it before or another folder has taken its place since (`FOLDERS_OF_THE_JOB`).
/// So the mount table is not read for each file of a write over many files. Outside a job it is
/// worked out for each file. Returns `None` when the folder cannot be looked at.
///
/// shortcut: within one job, a folder mounted anew at the same device and inode keeps the lock
/// it had at the job's start; look it up for each file if a remount in the middle of a job is
/// seen to take two locks.
fn known_folder_id(side: &Path) -> Option<DiskIdentity> {
    let folder = folder_of(side);
    let meta = crate::files::file_io::look_through(folder)
        .metadata()
        .ok()?;
    let now = crate::images::save::disk_identity_from_metadata(folder, &meta);
    FOLDERS_OF_THE_JOB.with_borrow_mut(|known| {
        let Some(known) = known else {
            return folder_id_from(folder, &meta);
        };
        if let Some((was, id)) = known.get(folder)
            && *was == now
        {
            return id.clone();
        }
        let id = folder_id_from(folder, &meta);
        // shortcut: past 4,096 folders the job forgets them all, so the map stays small;
        // forget only the oldest instead if a write over more folders is seen to slow down.
        if known.len() >= 4096 {
            known.clear();
        }
        known.insert(folder.to_path_buf(), (now, id.clone()));
        id
    })
}

/// `lock_sidecar` for many files at once, as a delete moves a photo and then its sidecar. Each
/// lock is taken once, because taking one twice would wait for itself. They are taken in the
/// order of their numbers, which every Glimt and every thread takes them in, so two of these
/// never wait for each other.
pub(crate) fn lock_sidecars<'a>(paths: impl IntoIterator<Item = &'a PathBuf>) -> Vec<SidecarLock> {
    lock_sidecars_in(lock_dir().as_deref(), paths)
}

/// `lock_sidecars` for a few files of an operation over many, which looks at each folder once
/// (`FolderIds`). Rename Many locks the old and the new name of one photo at a time with it.
pub(crate) fn lock_sidecars_among<'a>(
    paths: impl IntoIterator<Item = &'a PathBuf>,
    folders: &mut FolderIds,
) -> Vec<SidecarLock> {
    let hashes = (paths.into_iter())
        .map(|p| sidecar_hash_among(&sidecar(p), folders))
        .collect();
    lock_hashes(lock_dir().as_deref(), hashes)
}

fn lock_sidecars_in<'a>(
    dir: Option<&Path>,
    paths: impl IntoIterator<Item = &'a PathBuf>,
) -> Vec<SidecarLock> {
    lock_hashes(dir, sidecar_hashes(paths))
}

/// Takes the locks of the sidecars whose hashes are `hashes` (`sidecar_hash`), each once and in
/// the order of their numbers, as `lock_sidecars` says.
fn lock_hashes(dir: Option<&Path>, mut hashes: Vec<u64>) -> Vec<SidecarLock> {
    hashes.sort_by_key(|&h| sidecar_lock_key(h));
    hashes.dedup_by_key(|h| sidecar_lock_key(*h));
    (hashes.iter())
        .map(|&hash| {
            let guard = lock_even_if_poisoned(lock_of(sidecar_lock_key(hash)));
            (
                dir.and_then(|d| lock_file(d, lock_file_number(hash))),
                guard,
            )
        })
        .collect()
}

/// Returns `sidecar_hash` of the sidecar of each of `paths`, in their order. Each folder is
/// looked at once, so 500,000 photos of one folder cost one look.
fn sidecar_hashes<'a>(paths: impl IntoIterator<Item = &'a PathBuf>) -> Vec<u64> {
    let mut folders = FolderIds::new();
    (paths.into_iter())
        .map(|p| sidecar_hash_among(&sidecar(p), &mut folders))
        .collect()
}

/// Returns `sidecar_hash` of the sidecar `side`, with its folder looked at only when `folders`
/// does not have it yet.
fn sidecar_hash_among(side: &Path, folders: &mut FolderIds) -> u64 {
    let folder = side.parent().unwrap_or(Path::new("")).to_path_buf();
    let id = folders.entry(folder).or_insert_with(|| folder_id(side));
    sidecar_hash(side, id.as_ref())
}

/// Splits `paths` into the chunks whose sidecar locks a delete holds at once: at most
/// `most_files` files, whose sidecars take at most `MOST_LOCKS_IN_A_CHUNK` of the 64 locks.
/// The files are sorted by the number of their lock first, so a large delete still has chunks
/// of `most_files`. Before, a chunk of 100 files held about 51 of the 64 locks across its gio
/// call, and on a share that stopped answering most sidecar writes in every window waited for
/// good.
pub(crate) fn chunks_by_sidecar_lock(paths: &[PathBuf], most_files: usize) -> Vec<Vec<PathBuf>> {
    let numbers = sidecar_hashes(paths).into_iter().map(lock_file_number);
    let mut numbered: Vec<(u64, &PathBuf)> = numbers.zip(paths).collect();
    numbered.sort_by_key(|n| n.0);
    let mut chunks: Vec<Vec<PathBuf>> = Vec::new();
    let (mut locks_in_chunk, mut last_number) = (0, None);
    for (number, path) in numbered {
        let is_new_lock = last_number != Some(number);
        let starts_a_chunk = chunks.last().is_none_or(|c| c.len() >= most_files)
            || (is_new_lock && locks_in_chunk >= MOST_LOCKS_IN_A_CHUNK);
        if starts_a_chunk {
            chunks.push(Vec::new());
            locks_in_chunk = 0;
        }
        if starts_a_chunk || is_new_lock {
            locks_in_chunk += 1;
        }
        last_number = Some(number);
        if let Some(chunk) = chunks.last_mut() {
            chunk.push(path.clone());
        }
    }
    chunks
}

/// The folder of the lock files, where there is a runtime folder. Tests take only the mutexes,
/// because the runtime folder's lock files are shared with a Glimt that runs there, and two
/// tests' sidecars of one number would wait for each other at their lock file. The tests of the
/// lock files name a folder of their own.
fn lock_dir() -> Option<PathBuf> {
    #[cfg(test)]
    return None;
    #[cfg(not(test))]
    return locks_in(crate::features::remote::sidecar_locks_runtime_dir());
}

/// Returns the folder of the sidecar locks in Glimt's runtime folder `runtime`. Without one
/// ($XDG_RUNTIME_DIR unset, relative or another user's), windows edit a sidecar without
/// keeping each other out, and the user is told so once, as when a lock cannot be had.
fn locks_in(runtime: Option<PathBuf>) -> Option<PathBuf> {
    let Some(dir) = runtime else {
        let why = crate::support::lang::tr(NO_RUNTIME_FOLDER);
        crate::files::file_io::tell_unlocked(
            PathBuf::new(),
            &ShownText::untranslated("$XDG_RUNTIME_DIR"),
            why,
        );
        return None;
    };
    Some(dir.join(LOCK_FOLDER))
}

/// Takes the lock file `number` in `dir`, the number that `sidecar_lock_number` gives a sidecar.
fn lock_file(dir: &Path, number: u64) -> Option<std::fs::File> {
    use std::os::unix::fs::DirBuilderExt;
    // Not told: `lock_or_tell` below tells a lock that cannot be made in a folder not there.
    let _ = std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir);
    crate::files::file_io::lock_or_tell(&lock_file_path(dir, number))
}

/// Returns the name of the lock file `number` in `dir`. Windows of every version must take the
/// same lock file for one sidecar, so the name is pinned in src/frozen-1.0.txt.
pub(crate) fn lock_file_path(dir: &Path, number: u64) -> PathBuf {
    dir.join(number.to_string())
}

/// Which of the 64 lock files a sidecar has (`sidecar_hash`), for the tests that pick sidecars
/// of other locks.
#[cfg(test)]
pub(crate) fn sidecar_lock_number(side: &Path) -> u64 {
    lock_file_number(sidecar_hash(side, folder_id(side).as_ref()))
}

/// Returns the number of the lock file, in `LOCK_FOLDER`, of the sidecar of the hash `hash`
/// (`sidecar_hash`).
pub(crate) fn lock_file_number(hash: u64) -> u64 {
    hash % LOCK_FILES
}

/// Returns who the folder of the sidecar `side` is (`save::disk_identity`). Where its file system
/// makes up its inode numbers (`DiskFacts::inodes_last`), that is the folder's real path, with its
/// links resolved, as an `Err`. Returns `None` when the folder cannot be looked at.
///
/// The type of the file system is found for the real path, because the identity follows links
/// too. When it was found for the path as written, a link into a FAT card took the type of the
/// folder that holds the link, and a sidecar on the card had a lock by inode and another by path.
fn folder_id(side: &Path) -> Option<DiskIdentity> {
    let folder = folder_of(side);
    folder_id_from(
        folder,
        &crate::files::file_io::look_through(folder)
            .metadata()
            .ok()?,
    )
}

/// Returns `folder_id` of `folder`, whose metadata the caller looked up as `meta`. A sidecar's
/// lock goes by its folder's inode only where the inodes last (`DiskFacts::inodes_last`). FAT,
/// exFAT, CIFS with noserverino and sshfs make inode numbers up, and they can change while the
/// path stays, so two writers of one sidecar there could take two locks. There a sidecar is
/// locked by its real path, which never changes, as every sidecar was by its path before 0.82.
fn folder_id_from(folder: &Path, meta: &std::fs::Metadata) -> Option<DiskIdentity> {
    let real = crate::model::listing::real_dir(folder);
    let inodes_last = crate::files::file_io::disk_facts(&real).inodes_last();
    Some(match inodes_last {
        true => crate::images::save::disk_identity_from_metadata(folder, meta),
        false => Err(real),
    })
}

/// Returns the folder of the sidecar `side`, which is "." for a sidecar named without one.
fn folder_of(side: &Path) -> &Path {
    let folder = side.parent().filter(|f| !f.as_os_str().is_empty());
    folder.unwrap_or(Path::new("."))
}

/// Returns FNV-1a of who the folder of the sidecar `side` is, `folder` (`folder_id`), and of
/// the sidecar's name. It is the same in every Glimt from 0.82 on, also one built with another
/// Rust, whose own hasher may differ. On a file system known by inode, two windows that reach
/// one folder by two paths (a link to it, a bind mount) take the same lock for its sidecars. A
/// folder known by its real path gives the hash of the sidecar's real path, as 0.81 hashed a
/// sidecar's path. There a link to the folder takes the same lock, but each bind mount of it
/// has a real path, and so a lock, of its own. A folder that could not be looked at is taken by
/// the sidecar's path as written.
pub(crate) fn sidecar_hash(side: &Path, folder: Option<&DiskIdentity>) -> u64 {
    use std::os::unix::ffi::OsStrExt;
    let name = side.file_name().unwrap_or_default().as_bytes();
    let bytes = match folder {
        Some(Ok((device, inode))) => {
            [&device.to_le_bytes()[..], &inode.to_le_bytes(), name].concat()
        }
        Some(Err(real)) => [real.as_os_str().as_bytes(), b"/", name].concat(),
        None => side.as_os_str().as_bytes().to_vec(),
    };
    fnv(&bytes)
}

/// Returns FNV-1a of `bytes`.
fn fnv(bytes: &[u8]) -> u64 {
    (bytes.iter()).fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    })
}

/// Returns the number of the mutex that the sidecar of the hash `hash` (`sidecar_hash`) takes,
/// which is its lock file's number. In tests every sidecar has a mutex of its own, because the
/// tests run side by side in one process. A test that held a lock on purpose for seconds held up
/// another test's sidecar of the same number, and that test timed out.
fn sidecar_lock_key(hash: u64) -> u64 {
    #[cfg(test)]
    return hash;
    #[cfg(not(test))]
    return lock_file_number(hash);
}

/// Returns the mutex of the lock number `key` (`sidecar_lock_key`).
fn lock_of(key: u64) -> &'static std::sync::Mutex<()> {
    #[cfg(not(test))]
    return &SIDECAR_LOCKS[key as usize];
    // Each lock is made when it is first taken, and kept for the rest of the tests.
    #[cfg(test)]
    {
        static LOCKS: std::sync::Mutex<
            std::collections::BTreeMap<u64, &'static std::sync::Mutex<()>>,
        > = std::sync::Mutex::new(std::collections::BTreeMap::new());
        let mut made = lock_even_if_poisoned(&LOCKS);
        made.entry(key).or_insert_with(|| Box::leak(Box::default()))
    }
}

/// Changes the sidecar of `path` with `change`, or a new, empty sidecar with
/// `IfMissing::Create`. With `LeaveMissing` a file without a sidecar keeps having none, and that
/// counts as done. It is written to a temporary file
/// first, so a crash never leaves half a sidecar. The stars are written with it; a turn holds the
/// lock on after the change, so it takes the lock itself (`update_locked_sidecar`).
#[cfg(any(feature = "marks", test))]
pub fn update_sidecar(
    path: &Path,
    if_missing: IfMissing,
    change: impl FnOnce(&Packet) -> Option<Packet>,
) -> Result<(), ShownText> {
    let _lock = lock_sidecar(path);
    update(path, if_missing, change)
}

/// Changes the sidecar of `path` as `update_sidecar` does, with its lock already taken by the
/// caller, who holds it on after the change (`save::replace_with_sidecar`).
pub(crate) fn update_locked_sidecar(
    _lock: &SidecarLock,
    path: &Path,
    if_missing: IfMissing,
    change: impl FnOnce(&Packet) -> Option<Packet>,
) -> Result<(), ShownText> {
    update(path, if_missing, change)
}

fn update(
    path: &Path,
    if_missing: IfMissing,
    change: impl FnOnce(&Packet) -> Option<Packet>,
) -> Result<(), ShownText> {
    // When the image was moved, renamed or deleted while this waited, no sidecar of its old
    // name is made, and it does not count as done.
    if !crate::files::file_io::is_surely_there(path) {
        return Err(crate::support::lang::tr(
            "the image was moved, renamed or deleted meanwhile",
        ));
    }
    // The file the write is for is still the one the list showed, looked at under the lock.
    let refused = WRITING_FOR.with_borrow_mut(|writing| {
        let (file, refused) = writing.as_mut().filter(|(file, _)| file.path() == path)?;
        let e = file.check().err()?;
        let e = crate::untranslated!("{name}: {e}", name = escaped_name(path), e);
        Some(refused.insert(e).clone())
    });
    if let Some(e) = refused {
        return Err(e);
    }
    let side = sidecar(path);
    // A link is not written through, because a downloaded folder may point IMG.jpg.xmp at
    // another file of the user's, which a keyword added here would then change. A sidecar
    // that cannot be looked at is not written either, as it may be such a link.
    refuse_link(&side)?;
    let named =
        |e: std::io::Error| crate::untranslated!("{name}: {e}", name = escaped_name(&side), e);
    // The sidecar is looked at before it is read, so that one another program writes after the
    // read is not written over with what was read.
    let read = crate::files::file_io::fingerprint_if_there(&side).map_err(named)?;
    // A sidecar that is there but cannot be read (no permission, not UTF-8) is not written
    // over, because it may hold another program's edits.
    let old = match own_sidecar(path) {
        Err(e) => {
            return Err(crate::untranslated!(
                "{name}: {e}",
                name = escaped_name(&side),
                e
            ));
        }
        Ok(Some(bytes)) => match String::from_utf8(bytes) {
            Ok(text) => Packet::from_bytes(text.into_bytes()),
            Err(e) => {
                let e = ShownText::of_error(&e);
                return Err(crate::untranslated!(
                    "{name}: {e}",
                    name = escaped_name(&side),
                    e
                ));
            }
        },
        Ok(None) if if_missing == IfMissing::LeaveMissing => return Ok(()),
        Ok(None) => Packet::new_sidecar(),
    };
    let text = change(&old).ok_or(ShownText::untranslated(UNREADABLE))?;
    // A change that changes nothing is not written, and makes no sidecar where there is none.
    if text == old {
        return Ok(());
    }
    // A link put there since the look above is replaced, and the file it points to is left
    // alone. A sidecar changed or made since the read is left alone too.
    let named =
        |e: std::io::Error| crate::untranslated!("{name}: {e}", name = escaped_name(&side), e);
    let write = |f: &mut std::fs::File| std::io::Write::write_all(f, text.bytes_to_write());
    crate::files::file_io::replace_what_was_read(&side, read, write).map_err(named)
}

/// Returns an error when the sidecar at `side` is a link, or could not be looked at.
fn refuse_link(side: &Path) -> Result<(), ShownText> {
    let name = escaped_name(side);
    match crate::files::file_io::is_link(side) {
        Err(e) => Err(crate::untranslated!("{name}: {e}", name, e)),
        Ok(true) => Err(crate::tf!("{name} is a link: not written through", name)),
        Ok(false) => Ok(()),
    }
}

/// Returns the sidecar of `path` when there is one, as a name in the folder. A link counts, also
/// one that points nowhere, so that it goes with its file rather than stay behind under the old
/// name for the next file of that name. So does a sidecar that could not be looked at, so that
/// its move is tried and a failure told. Whether it may be read or copied is for `is_link` to say.
pub(crate) fn sidecar_of(path: &Path) -> Option<PathBuf> {
    let side = sidecar(path);
    (!crate::files::file_io::is_surely_gone(&side)).then_some(side)
}

/// Whether `path` is a camera RAW file that Lightroom, Camera Raw, Bridge and Capture One write
/// a sidecar beside: `IMG_1.xmp` for `IMG_1.CR2`. A DNG, like a JPEG, has Adobe's metadata
/// inside it, and so is no such file. Glimt never reads or writes Adobe's sidecar. It only
/// keeps it with its RAW file.
fn is_adobe_raw(path: &Path) -> bool {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    ext.is_some_and(|ext| ext != "dng" && crate::images::raw::EXTS.contains(&ext.as_str()))
}

/// Whether `path` has the name of an Adobe sidecar: `NAME.xmp`, with the extension in any case,
/// because Capture One and Photo Mechanic write `NAME.XMP`.
fn is_adobe_sidecar_name(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("xmp"))
}

/// Returns the folder and the name stem, in lowercase, that tie a RAW file and its Adobe
/// sidecar together: `IMG_1` for both `IMG_1.CR2` and `IMG_1.XMP`. The case is left out, as
/// Lightroom's own disks ignore it. Returns `None` for a path that is neither.
pub(crate) fn adobe_stem(path: &Path) -> Option<(&Path, String)> {
    let is_either = is_adobe_raw(path) || is_adobe_sidecar_name(path);
    let stem = path.file_stem().filter(|_| is_either)?;
    Some((path.parent()?, stem.to_string_lossy().to_lowercase()))
}

/// Returns the RAW files and Adobe sidecars in the folder `dir`, by name stem. A folder that
/// cannot be read has none.
fn list_adobe_names(dir: &Path) -> std::collections::HashMap<String, StemNames> {
    #[cfg(test)]
    FOLDERS_LISTED.with(|listed| listed.set(listed.get() + 1));
    let mut stems: std::collections::HashMap<String, StemNames> = Default::default();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let Some((_, stem)) = adobe_stem(Path::new(&name)) else {
            continue;
        };
        let names = stems.entry(stem).or_default();
        match is_adobe_sidecar_name(Path::new(&name)) {
            true => names.sidecars.push(name),
            false => names.raw_files.push(name),
        }
    }
    stems
}

/// Returns the Adobe sidecars that belong to the RAW file `path`, whether or not it is there
/// yet. This is the one rule of whose such a sidecar is. It is the file's when no other RAW file
/// of its name stem is in its folder. Another one (an `IMG_1.NEF` beside `IMG_1.CR2`, also as
/// `IMG_1.Nef`) could own it as well, and then it belongs to neither and stays where it is. A
/// RAW file whose path is in `ours` is leaving with the operation, and so does not count, while
/// one that `names` has arriving does. A JPEG beside the RAW owns none, because Lightroom writes
/// a JPEG's metadata into the JPEG.
pub(crate) fn adobe_sidecars_of(
    path: &Path,
    ours: &std::collections::HashSet<&PathBuf>,
    names: &mut AdobeNames,
) -> Vec<PathBuf> {
    let Some((dir, stem)) = adobe_stem(path).filter(|_| is_adobe_raw(path)) else {
        return Vec::new();
    };
    let another_arriving = (names.arriving.get(&(dir.to_owned(), stem)))
        .is_some_and(|arriving| arriving.iter().any(|p| p != path));
    let Some(stem) = names.of_stem(path).filter(|s| !s.sidecars.is_empty()) else {
        return Vec::new();
    };
    if has_another_raw(path, dir, stem, ours) || another_arriving {
        return Vec::new();
    }
    // The folder was read once for the whole operation, so each sidecar is looked at again.
    (stem.sidecars.iter())
        .map(|n| dir.join(n))
        .filter(|p| !crate::files::file_io::is_surely_gone(p))
        .collect()
}

/// Returns whether `stem`, the names of one name stem in the folder `dir`, holds another RAW
/// file than `path`, not among the files `ours` that leave with the operation.
fn has_another_raw(
    path: &Path,
    dir: &Path,
    stem: &StemNames,
    ours: &std::collections::HashSet<&PathBuf>,
) -> bool {
    let own_name = path.file_name();
    let mut others = (stem.raw_files.iter())
        .filter(|n| Some(n.as_os_str()) != own_name)
        .map(|n| dir.join(n))
        .filter(|p| !ours.contains(p));
    match stem
        .raw_files
        .iter()
        .any(|n| Some(n.as_os_str()) == own_name)
    {
        true => others.next().is_some(),
        // The file is gone (a move or delete), or named in another case on a camera card,
        // where IMG_1.cr2 names IMG_1.CR2 too. The other names are then told by who they are.
        false => {
            let identity = |p: &Path| {
                let meta = crate::files::file_io::look_at(p).metadata().ok()?;
                Some(crate::images::save::disk_identity_from_metadata(p, &meta))
            };
            let own = identity(path);
            others.any(|other| identity(&other).is_some_and(|i| Some(i) != own))
        }
    }
}

/// Returns each sidecar of `path` that is there, Glimt's own and Adobe's, paired with its name
/// for the file at `to`. Every operation that moves, renames, copies or deletes a file asks
/// this, so a sidecar never stays behind for the next file of the old name. `names` holds the
/// folders that the operation has read already, and `ours` the RAW files leaving with it
/// (`adobe_sidecars_of`).
pub(crate) fn sidecars_moving_with(
    path: &Path,
    to: &Path,
    ours: &std::collections::HashSet<&PathBuf>,
    names: &mut AdobeNames,
) -> Vec<(FoundSidecar, PathBuf)> {
    let own = sidecar_of(path).map(|side| (side, sidecar(to)));
    // Adobe's sidecar keeps the case of its extension: IMG_1.XMP goes to IMG_2.XMP.
    let adobe = adobe_sidecars_of(path, ours, names).into_iter();
    let adobe = adobe.map(|side| {
        let to = to.with_extension(side.extension().unwrap_or_default());
        (side, to)
    });
    let found = own.into_iter().chain(adobe);
    found.map(|(side, to)| (FoundSidecar(side), to)).collect()
}

/// Returns the sidecar of Glimt's of `photo` by its name, found at the act, whether or not a
/// file is there: Save As sets aside the sidecar of the file it replaces, when there is one. It
/// takes the photo as the `Checked` of the look right before, that it is still the file read or
/// asked about, so that no module names a sidecar found of a path no look was made at.
pub(crate) fn sidecar_found(photo: &crate::files::file_io::Checked<'_>) -> FoundSidecar {
    FoundSidecar(sidecar(photo.path()))
}

/// Copies or moves the sidecars of `from` (`sidecars_moving_with`) with the file that went to
/// `to`. Every sidecar is tried, also after one that could not follow. Returns those that
/// followed, among them those that could not be moved and were copied, which stay at their old
/// names too, for the caller to tell. Returns, when one could not follow, those that failed and
/// those that followed: the caller then moves the file back first and takes these back only
/// once it is there, so that the file and its sidecars end in one place.
/// `names` holds the folders that the operation has read already. `moving` are all the files
/// that a move takes, so that two RAW files of one name stem moved together take Adobe's
/// sidecar with the first of them, whatever their order. A copy passes none, because both
/// files stay, and the sidecar then stays theirs alone. Its caller syncs the folders of a
/// sidecar moved, before a later step counts on the move.
pub fn follow(
    from: &Path,
    to: &Path,
    transfer: Transfer,
    moving: &std::collections::HashSet<&PathBuf>,
    names: &mut AdobeNames,
) -> Result<Followed, NotFollowed> {
    // Each sidecar is found here, at the move, not picked before it, so it is the photo's
    // sidecar by what it is now. They are all found before the first of them moves.
    let sidecars = sidecars_moving_with(from, to, moving, names);
    // Each step returns how the sidecar went, copied or moved, with the error of the move when
    // it was copied as it could not be moved, or `None` when nothing was put at its new name.
    type SidecarWent = Option<(Transfer, Option<std::io::Error>)>;
    type SidecarFailed = (std::io::Error, StepFailed);
    let follow_one = |side: &FoundSidecar, to: &Path| -> Result<SidecarWent, SidecarFailed> {
        // A link is no sidecar to copy. Moved, it goes as itself on the same disk, or it stays
        // and the caller tells it (`LeftBehind` without a copy). The photo's move goes on.
        // One that cannot be looked at may be a link, so it is not copied, and its failure is
        // told as the sidecar's, judged as its step's own error.
        let is_link = crate::files::file_io::is_link(side.path()).map_err(|e| {
            let looked = Stepped::<std::convert::Infallible>::of_a_look_before(e, side.path(), to);
            let (e, how) = looked.into_failure();
            (e.into(), how)
        })?;
        let step = transfer_plan::sidecar_step(is_link, transfer);
        // The sidecar goes as the file went. It is on disk before the original goes, and never
        // over a sidecar there, which belongs to another file or is a copy kept on purpose. What
        // is done when it cannot go is decided on values (`after_sidecar_step_failed`).
        let sidecar = || Checked::sidecar_found(side);
        // A copy leaves its sidecar, so it renames nothing that a later step counts on.
        let put = match step {
            SidecarStep::LinkStays => return Ok(None),
            SidecarStep::LinkMoved => {
                crate::files::file_io::rename_never_over(sidecar(), to).outcome()
            }
            SidecarStep::Put(Transfer::Move) => move_never_over(sidecar(), to).outcome(),
            SidecarStep::Put(Transfer::Copy) => match copy_never_over(side.path(), to).outcome() {
                StepOutcome::Done(_) => return Ok(Some((transfer, None))),
                StepOutcome::NotDone(e) => StepOutcome::NotDone(e),
                StepOutcome::MaybeDone(e) => StepOutcome::MaybeDone(e),
            },
        };
        let (error, failed) = match put {
            StepOutcome::Done(renamed) => {
                renamed.stands_alone(StandsAlone::SyncedByItsCaller);
                return Ok(Some((transfer, None)));
            }
            StepOutcome::NotDone(error) => (error, StepFailed::SurelyNot),
            StepOutcome::MaybeDone(error) => (error, StepFailed::MayHaveBeenDone),
        };
        match transfer_plan::after_sidecar_step_failed(step, transfer, failed) {
            AfterSidecarStep::CouldNotFollow => Err((error.into(), failed)),
            AfterSidecarStep::LinkLeftBehind => Ok(Some((Transfer::Move, Some(error.into())))),
            AfterSidecarStep::CopiedInstead => match copy_never_over(side.path(), to).outcome() {
                StepOutcome::Done(_) => Ok(Some((Transfer::Copy, Some(error.into())))),
                StepOutcome::NotDone(e) => Err((e.into(), StepFailed::SurelyNot)),
                StepOutcome::MaybeDone(e) => Err((e.into(), StepFailed::MayHaveBeenDone)),
            },
        }
    };
    let (mut followed, mut failed, mut left_behind) = (Vec::new(), Vec::new(), Vec::new());
    for (side, to) in sidecars {
        match follow_one(&side, &to) {
            Ok(Some((went, not_moved))) => {
                // The sidecar this act put at its new name is found there by the act.
                let Some(error) = not_moved else {
                    followed.push((side.into_path(), FoundSidecar(to), went));
                    continue;
                };
                // A link that stayed was not copied, so nothing of it is at `to`.
                let copy = (went == Transfer::Copy).then(|| to.clone());
                left_behind.push(LeftBehind {
                    sidecar: side.path().to_path_buf(),
                    copy,
                    error,
                });
                if went == Transfer::Copy {
                    followed.push((side.into_path(), FoundSidecar(to), went));
                }
            }
            Ok(None) => {}
            // Its step at the new name may have been done, so that name is the act's too.
            Err((error, how)) => failed.push((side, FoundSidecar(to), error, how)),
        }
    }
    match failed.is_empty() {
        true => Ok(Followed {
            followed,
            left_behind,
        }),
        false => Err(NotFollowed {
            failed,
            followed,
            left_behind,
        }),
    }
}

fn parse(xmp: &Packet) -> KeywordsAndComment {
    KeywordsAndComment {
        keywords: list_items(xmp, "dc:subject"),
        comment: language_text(xmp, "dc:description"),
    }
}

/// The texts of the rdf:li items of element `tag`.
fn list_items(xmp: &Packet, tag: &str) -> Vec<String> {
    (xmp.items_with_languages(tag).into_iter())
        .map(|(_, text)| text)
        .collect()
}

/// Returns which of the items of a language alternative (an rdf:Alt) the panel shows and an
/// edit replaces: the x-default one, or else the first. Returns `None` when there are none.
fn shown_language(items: &[(String, String)]) -> Option<usize> {
    let default = items
        .iter()
        .position(|(language, _)| language == "x-default");
    default.or((!items.is_empty()).then_some(0))
}

/// The text of the language alternative `tag` in `xmp` that the panel shows (`shown_language`).
fn language_text(xmp: &Packet, tag: &str) -> String {
    let mut items = languages(xmp, tag);
    shown_language(&items).map_or_else(String::new, |i| items.swap_remove(i).1)
}

/// The items of the language alternative `tag` in `xmp` (`items_with_languages`), one for each
/// language. An item without a language is the x-default one, as `language_alternative`
/// writes it so. When a language is written twice, the text of the first is the one read,
/// edited and written. Before, an item without a language and an x-default item were read as
/// two languages and written as one, so an edit read back as the old text.
fn languages(xmp: &Packet, tag: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for mut item in xmp.items_with_languages(tag) {
        if item.0.is_empty() {
            item.0 = "x-default".into();
        }
        if !out.iter().any(|(language, _)| *language == item.0) {
            out.push(item);
        }
    }
    out
}

/// The element `tag` as a language alternative, to be put in place of the one in a sidecar,
/// with `text` in place of the item shown (`shown_language`), or as x-default when there is
/// none. The other languages are those of `read_from`, which must be the packet the text shown
/// was read from: the sidecar, or the image when the panel read the field there. Only
/// `set_alt_text` and `comment_element` call it, as they choose that packet
/// (`source_rules::language_fields_keep_the_languages_read`). An empty `text` clears every
/// language, as the field shows no other. The element is written with the name `written_as`,
/// `tag` with the prefix in force where it goes (`insert`). Returns an empty text for no
/// element, or an empty rdf:Alt when `say_empty`.
fn language_alternative(
    read_from: &Packet,
    tag: &str,
    text: &str,
    say_empty: bool,
    written_as: &str,
) -> String {
    let mut items = languages(read_from, tag);
    match shown_language(&items) {
        _ if text.is_empty() => items.clear(),
        Some(i) => items[i].1 = text.to_owned(),
        None => items.push(("x-default".into(), text.to_owned())),
    }
    if items.is_empty() {
        return match say_empty {
            true => format!("\n   <{written_as}>\n    <rdf:Alt/>\n   </{written_as}>"),
            false => String::new(),
        };
    }
    let mut out = format!("\n   <{written_as}>\n    <rdf:Alt>\n");
    for (language, text) in items {
        out += &format!(
            "     <rdf:li xml:lang=\"{}\">{}</rdf:li>\n",
            escape(&language),
            escape(&text)
        );
    }
    out + &format!("    </rdf:Alt>\n   </{written_as}>")
}

/// `set_keywords_and_comment` for a change of keywords only. A comment the sidecar has stays as
/// it is, in all its languages. A comment only inside the image is copied into a new sidecar in
/// all its languages, because the sidecar would hide it otherwise.
fn set_keywords(
    xmp: &Packet,
    read_from: &Packet,
    meta: &KeywordsAndComment,
    say_empty: bool,
) -> Option<Packet> {
    if !xmp.has_property("dc:description") {
        return set_keywords_and_comment(xmp, read_from, meta, say_empty);
    }
    with_keywords(xmp, &meta.keywords, |_| String::new(), say_empty)
}

/// `xmp` with the keywords and comment of `meta`, in its first rdf:Description. The comment
/// goes in place of the language shown, and its other languages stay as `read_from` has them
/// (`comment_element`). Empty ones are written as empty elements when `say_empty` is set.
/// Returns `None` if `xmp` has no rdf:Description.
fn set_keywords_and_comment(
    xmp: &Packet,
    read_from: &Packet,
    meta: &KeywordsAndComment,
    say_empty: bool,
) -> Option<Packet> {
    let description = comment_element(read_from, &meta.comment, say_empty);
    let comment_out = xmp.without_property("dc:description");
    with_keywords(&comment_out, &meta.keywords, description, say_empty)
}

/// Writes the dc:description element with `comment` in place of the language shown, given the
/// prefix it is written with. Its other languages are those of `read_from`, the packet the
/// comment was read from: the sidecar when it has keywords or a comment, and otherwise the
/// image (`write_keywords`). Before, they were taken from the sidecar alone, so the first
/// sidecar of an image whose comment had several languages kept only the one shown, and every
/// program that reads the sidecar first lost the others.
fn comment_element<'a>(
    read_from: &'a Packet,
    comment: &'a str,
    say_empty: bool,
) -> impl FnOnce(&str) -> String + 'a {
    move |prefix| {
        let written_as = named(prefix, "dc:description");
        language_alternative(read_from, "dc:description", comment, say_empty, &written_as)
    }
}

/// `xmp` with `keywords` in its first rdf:Description, followed by the elements of the same
/// namespace that `also` writes with the prefix it is given, and the keyword tree paths for
/// them (`tree_paths_for`). No keywords are written as an empty element when `say_empty` is
/// set. Returns `None` if `xmp` has no rdf:Description.
fn with_keywords(
    xmp: &Packet,
    keywords: &[String],
    also: impl FnOnce(&str) -> String,
    say_empty: bool,
) -> Option<Packet> {
    let xmp = xmp.without_property("dc:subject");
    let xmp = xmp.with_elements_added("dc", "http://purl.org/dc/elements/1.1/", |prefix| {
        let subject = named(prefix, "dc:subject");
        let mut add = String::new();
        if keywords.is_empty() && say_empty {
            add += &format!("\n   <{subject}>\n    <rdf:Bag/>\n   </{subject}>");
        }
        if !keywords.is_empty() {
            add += &format!("\n   <{subject}>\n    <rdf:Bag>\n");
            for k in keywords {
                add += &format!("     <rdf:li>{}</rdf:li>\n", escape(k));
            }
            add += &format!("    </rdf:Bag>\n   </{subject}>");
        }
        add + &also(prefix)
    })?;
    let paths = tree_paths_for(keywords, list_items(&xmp, "lr:hierarchicalSubject"));
    with_paths(xmp, &paths)
}

/// The keyword tree paths for `keywords`, as Lightroom writes them. They are those of `paths`
/// that end in one of them, and each keyword without one as a path of its own (Immich, which
/// shows tags, reads only these). A keyword's own path goes when a longer one ends in it.
fn tree_paths_for(keywords: &[String], paths: Vec<String>) -> Vec<String> {
    let is_keyword = |p: &str| keywords.iter().any(|k| same_keyword(k, keyword_of_path(p)));
    // A path whose keyword was taken out is cut back to its longest start that ends in a keyword
    // still there. So Places|Norway stays when Oslo goes from Places|Norway|Oslo, and Norway is
    // not written as a keyword at the top of the tree.
    let cut_back = |p: String| -> Option<String> {
        let mut levels: Vec<&str> = p.split('|').collect();
        while !levels.is_empty() && !is_keyword(&levels.join("|")) {
            levels.pop();
        }
        (!levels.is_empty()).then(|| levels.join("|"))
    };
    let kept: Vec<String> = unique(paths.into_iter().filter_map(cut_back));
    // Lightroom writes the levels above a keyword as keywords too, Places, Norway and Oslo for
    // Places|Norway|Oslo. They are in that path, not paths of their own.
    let in_path = |p: &str, name: &str| p.split('|').any(|level| same_keyword(level, name));
    let longer = |name: &str| kept.iter().any(|q| q.contains('|') && in_path(q, name));
    let mut out: Vec<String> = (kept.iter())
        .filter(|p| p.contains('|') || !longer(p))
        .cloned()
        .collect();
    for k in keywords {
        if !out.iter().any(|p| in_path(p, k)) {
            out.push(k.clone());
        }
    }
    out
}

/// `xmp` with its rating set to `stars`, as an attribute of its first rdf:Description. Returns
/// `None` if it has no rdf:Description to put it in.
pub(crate) fn set_rating(xmp: &Packet, stars: u8) -> Option<Packet> {
    // The rating it has goes first, under any prefix bound to XMP's namespace and in whatever
    // form and quotes it was written, so the sidecar never holds two, which darktable and
    // digiKam refuse as broken XML.
    let xmp = xmp.without_property("xmp:Rating");
    // It is written with the prefix that the sidecar binds to XMP's namespace, such as an old
    // packet's xap, so it is the same property as the rating there.
    let uri = "http://ns.adobe.com/xap/1.0/";
    xmp.with_attribute_added("xmp", uri, "Rating", &stars.to_string())
}

/// `xmp` with `comment` in place of its comment's language shown, and the other languages of
/// `read_from` kept (`comment_element`). An empty one is written as an empty element when
/// `say_empty` is set. Returns `None` if `xmp` has no rdf:Description.
fn set_comment(xmp: &Packet, read_from: &Packet, comment: &str, say_empty: bool) -> Option<Packet> {
    let comment_out = xmp.without_property("dc:description");
    let description = comment_element(read_from, comment, say_empty);
    comment_out.with_elements_added("dc", "http://purl.org/dc/elements/1.1/", description)
}

/// `xmp` with each list of `SLASHED_TREE_LISTS` that it has, or that `lists_in_image` names,
/// written again from its lr:hierarchicalSubject with "/" between the levels. A path with a "/"
/// inside a level is left out of them. digiKam has no escape for it there and would read the
/// "/" as one more level. It reads lr:hierarchicalSubject itself with the "/" kept in the
/// level, as a backslash. A list the image has is written also when it is empty, because if it
/// were left out, the image's own would be read in its place. Returns `None` if `xmp` has no
/// rdf:Description.
fn with_slashed_tree_lists(xmp: Packet, lists_in_image: &[&str]) -> Option<Packet> {
    let paths = list_items(&xmp, "lr:hierarchicalSubject");
    let mut xmp = xmp;
    for (list, container, uri) in SLASHED_TREE_LISTS {
        if !xmp.has_property(list) && !lists_in_image.contains(&list) {
            continue;
        }
        let prefix = list.split(':').next().unwrap_or(list);
        let list_taken_out = xmp.without_property(list);
        xmp = list_taken_out.with_elements_added(prefix, uri, |in_force| {
            let name = named(in_force, list);
            let mut add = format!("\n   <{name}>\n    <rdf:{container}>\n");
            for p in paths.iter().filter(|p| !p.contains('/')) {
                add += &format!("     <rdf:li>{}</rdf:li>\n", escape(&p.replace('|', "/")));
            }
            add + &format!("    </rdf:{container}>\n   </{name}>")
        })?;
    }
    Some(xmp)
}

/// `xmp` with lr:hierarchicalSubject holding `paths`, or without it if there are none.
fn with_paths(xmp: Packet, paths: &[String]) -> Option<Packet> {
    let xmp = xmp.without_property("lr:hierarchicalSubject");
    if paths.is_empty() {
        return Some(xmp);
    }
    xmp.with_elements_added("lr", "http://ns.adobe.com/lightroom/1.0/", |prefix| {
        let name = named(prefix, "lr:hierarchicalSubject");
        let mut add = format!("\n   <{name}>\n    <rdf:Bag>\n");
        for p in paths {
            add += &format!("     <rdf:li>{}</rdf:li>\n", escape(p));
        }
        add + &format!("    </rdf:Bag>\n   </{name}>")
    })
}

/// Returns `tag`, a name such as "dc:subject", with `prefix` in place of its own.
fn named(prefix: &str, tag: &str) -> String {
    let local = tag.split_once(':').map_or(tag, |(_, local)| local);
    format!("{prefix}:{local}")
}

/// Returns the prefix that a property of the namespace `uri` is written with in a Description
/// whose namespaces in force are `declared` (`xmp_packet::first_description`), and the
/// declaration to add to its start tag, which is empty when the prefix is declared already. It
/// is the prefix that `declared` binds to `uri`, so that a property is written as the same one
/// as the packet has (`ns1:subject`). When none is bound, it is `prefix`, or `prefix` with a
/// number when that is bound to another namespace. exiftool gives each namespace a Description
/// of its own, and a prefix declared on a later one is not in force in the first.
pub(crate) fn prefix_in_force(
    declared: &[(&str, &str)],
    prefix: &str,
    uri: &str,
) -> (String, String) {
    // A later declaration of a prefix is the one in force, as it is on an inner element.
    let bound: std::collections::HashMap<&str, &str> = declared.iter().copied().collect();
    if let Some((p, _)) = declared.iter().find(|(p, _)| bound.get(p) == Some(&uri)) {
        return ((*p).to_owned(), String::new());
    }
    let (mut free, mut number) = (prefix.to_owned(), 0);
    while bound.contains_key(free.as_str()) {
        number += 1;
        free = format!("{prefix}{number}");
    }
    let ns = format!(" xmlns:{free}=\"{uri}\"");
    (free, ns)
}

/// Sets a keyword of the keyword tree, "Places|Norway|Oslo", on `path` or takes it off. Its
/// name (Oslo) goes among the keywords, and the whole path in lr:hierarchicalSubject, where
/// darktable, digiKam and Lightroom keep the tree's place of a keyword.
pub fn tag_file(path: &Path, tag: &str, on: bool) -> Result<(), ShownText> {
    let tagged = write_keywords(path, Edited::Keywords, |meta, paths| {
        set_tag(&mut meta.keywords, paths, tag, on)
    });
    tagged.map(drop)
}

/// Sets the keyword tree paths `tags` on `path` in one write, as `tag` sets one. Each name goes
/// among its keywords and each path in lr:hierarchicalSubject, beside what it has, which stays.
/// Nothing is written when it has them all.
pub fn add_tags(path: &Path, tags: &[String]) -> Result<(), ShownText> {
    let tagged = write_keywords(path, Edited::Keywords, |meta, paths| {
        for t in tags {
            set_tag(&mut meta.keywords, paths, t, true);
        }
    });
    tagged.map(drop)
}

/// Writes a new XMP packet of the properties of `properties`. The properties of each packet
/// they came from go into an rdf:Description of their own, with the namespaces they use
/// declared on it, so a prefix that two packets bind to two namespaces keeps both. It writes
/// markup and walks none, so it has no comment to pass over (`not_element_length`): a '<' in a
/// namespace's URI is escaped.
pub(crate) fn packet(properties: &Properties) -> Packet {
    let mut out = String::from(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n \
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n",
    );
    let mut packets: Vec<&Namespaces> = Vec::new();
    for (.., namespaces) in &properties.list {
        if !packets.iter().any(|p| Namespaces::ptr_eq(p, namespaces)) {
            packets.push(namespaces);
        }
    }
    for namespaces in packets {
        let elements: Vec<&String> = (properties.list.iter())
            .filter(|(.., n)| Namespaces::ptr_eq(n, namespaces))
            .map(|(_, element, _)| element)
            .collect();
        out += "  <rdf:Description rdf:about=\"\"";
        for (prefix, uri) in namespaces.iter() {
            let used = (elements.iter()).any(|e| e.contains(&format!("{prefix}:")));
            if used && prefix != "x" && prefix != "rdf" {
                let uri = uri.replace('"', "&quot;").replace('<', "&lt;");
                out += &format!("\n    xmlns:{prefix}=\"{uri}\"");
            }
        }
        out += ">\n";
        for element in elements {
            out += &format!("   {element}\n");
        }
        out += "  </rdf:Description>\n";
    }
    out += " </rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>";
    Packet::from_bytes(out.into_bytes())
}

/// `text` as XML character data or an attribute's value. The characters that XML 1.0 does not
/// allow (the control characters below U+0020 but tab, line feed and carriage return, and the
/// noncharacters U+FFFE and U+FFFF) are left out, as no entity can stand for them either. Left
/// in, they make the whole sidecar unreadable for exiv2, and so for darktable and digiKam. A
/// comment pasted from a PDF may hold a form feed. The text is a value, not markup, so it has
/// no comment to pass over (`not_element_length`).
pub(crate) fn escape(text: &str) -> String {
    let not_allowed = |c: char| {
        (c < ' ' && !matches!(c, '\t' | '\n' | '\r')) || matches!(c, '\u{fffe}' | '\u{ffff}')
    };
    text.replace(not_allowed, "")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Keyword tree paths cleaned up: trimmed around each level, without empty ones, sorted, and
/// each once. A path with a line break, which a sidecar can give as `&#10;`, is left out, because
/// the keyword tree file would read it back as two paths.
pub(crate) fn keyword_paths<'a>(paths: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = paths
        .map(|p| {
            p.split('|')
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join("|")
        })
        .filter(|p| !p.is_empty() && fits_on_a_line(Path::new(p)))
        .collect();
    // A path in another letter case is the same path, and the first spelling stays.
    out.sort_by_key(|p| p.to_lowercase());
    out.dedup_by(|a, b| same_keyword(a, b));
    out
}

/// The keyword tree that the keyword tree file's bytes `file` hold. A line that is not UTF-8 is
/// skipped, so the rest of the tree still shows.
pub(crate) fn keyword_tree_of(file: &[u8]) -> Vec<String> {
    let lines = file.split(|&b| b == b'\n');
    keyword_paths(lines.filter_map(|line| std::str::from_utf8(line).ok()))
}

/// The keyword tree file `file` with `add` added, or `remove` and the paths below it taken out
/// (`keyword_tree_changed`), and the tree it then holds. A line that is not UTF-8, which the user
/// typed in by hand, is kept as it is after the tree, not changed into another character.
pub(crate) fn keyword_tree_file_changed(
    file: &[u8],
    add: Vec<String>,
    remove: Option<String>,
) -> (Vec<u8>, Vec<String>) {
    let tree = keyword_tree_changed(&keyword_tree_of(file), add, remove);
    let mut out = (tree.join("\n") + "\n").into_bytes();
    for line in file.split(|&b| b == b'\n') {
        if std::str::from_utf8(line).is_err() {
            out.extend(line);
            out.push(b'\n');
        }
    }
    (out, tree)
}

/// The keyword tree `tree` with `add` added, or `remove` and the paths below it taken out (an
/// inner level is only there for the paths under it).
pub(crate) fn keyword_tree_changed(
    tree: &[String],
    add: Vec<String>,
    remove: Option<String>,
) -> Vec<String> {
    let under = remove.as_ref().map(|p| format!("{p}|"));
    let kept = (tree.iter()).filter(|t| {
        remove.as_ref().is_none_or(|p| *t != p)
            && under.as_ref().is_none_or(|u| !t.starts_with(u.as_str()))
    });
    let all: Vec<&str> = kept
        .map(String::as_str)
        .chain(add.iter().map(String::as_str))
        .collect();
    keyword_paths(all.into_iter())
}

/// Writes a small JPEG at `path` with an XMP packet of `properties` (`tests::packet_of`).
#[cfg(test)]
pub(crate) fn jpeg_holding(path: &Path, properties: &str) {
    tests::jpeg_with_xmp(path, &tests::packet_of(properties));
}

#[cfg(test)]
mod tests {
    /// Without a runtime folder, sidecars are edited without the locks between windows, and
    /// the user is told so once. Before, nothing was told.
    #[test]
    fn no_runtime_folder_is_told() {
        let _ = crate::files::file_io::take_lock_warnings();
        let dir = std::path::PathBuf::from("/run/user/1000/glimt");
        assert_eq!(
            super::locks_in(Some(dir.clone())),
            Some(dir.join(super::LOCK_FOLDER))
        );
        assert!(crate::files::file_io::take_lock_warnings().is_empty());
        assert_eq!(super::locks_in(None), None);
        let told = crate::files::file_io::take_lock_warnings();
        let told: Vec<String> = told
            .iter()
            .map(crate::viewer::view::Failure::text)
            .collect();
        let told = told.join("\n");
        assert!(told.contains("$XDG_RUNTIME_DIR"), "{told}");
        assert!(told.contains(super::NO_RUNTIME_FOLDER), "{told}");
        super::locks_in(None);
        assert!(crate::files::file_io::take_lock_warnings().is_empty());
        // The reason is translated as the rest of the warning is. Before, it stayed English.
        let msgid = format!("msgid \"{}\"", super::NO_RUNTIME_FOLDER);
        for (code, _, _, po) in crate::support::lang::LANGUAGES {
            assert!(po.contains(&msgid), "{code}");
        }
    }

    /// Returns each sidecar of `paths` that is there, Glimt's own and Adobe's, each named once,
    /// as a delete with no RAW file leaving with it finds them.
    fn sidecars_of(paths: &[PathBuf]) -> Vec<PathBuf> {
        let mut names = AdobeNames::default();
        let sides: std::collections::BTreeSet<PathBuf> = (paths.iter())
            .flat_map(|path| sidecars_moving_with(path, path, &Default::default(), &mut names))
            .map(|(side, _)| side.into_path())
            .collect();
        sides.into_iter().collect()
    }

    /// The readers and editors see only the photo's own properties, the top-level ones of its
    /// Descriptions. Before, the keywords of another document in xmpMM:Pantry were read as the
    /// photo's, and an edit of the keywords, the rating or the orientation changed that
    /// document's too.
    #[test]
    fn what_is_inside_a_property_is_left_alone() {
        use super::KeywordsAndComment;
        let pantry = "<xmpMM:Pantry><rdf:Bag><rdf:li><rdf:Description xmp:Rating=\"2\" \
             tiff:Orientation=\"6\"><dc:subject><rdf:Bag><rdf:li>theirs</rdf:li></rdf:Bag>\
             </dc:subject><tiff:Orientation>8</tiff:Orientation></rdf:Description></rdf:li>\
             </rdf:Bag></xmpMM:Pantry>";
        let packet = format!(
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF><rdf:Description rdf:about=\"\" \
             xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
             xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" \
             xmlns:xmpMM=\"http://ns.adobe.com/xap/1.0/mm/\" \
             xmlns:tiff=\"http://ns.adobe.com/tiff/1.0/\" tiff:Orientation=\"3\">{pantry}\
             <dc:subject><rdf:Bag><rdf:li>mine</rdf:li></rdf:Bag></dc:subject>\
             </rdf:Description></rdf:RDF></x:xmpmeta>"
        );
        assert_eq!(parse(&packet).keywords, ["mine"]);
        let meta = KeywordsAndComment {
            keywords: vec!["new".into()],
            comment: String::new(),
        };
        let edited = set_keywords_and_comment(&packet, &packet, &meta, false).unwrap();
        assert!(edited.contains(pantry), "{edited}");
        assert_eq!(parse(&edited).keywords, ["new"]);
        assert!(without_property(&packet, "xmp:Rating").contains(pantry));
        let turned = Packet::for_test(&packet).with_orientation(1);
        let turned = String::from_utf8(turned.into_bytes()).unwrap();
        assert!(turned.contains(pantry), "{turned}");
        assert!(turned.contains("tiff:Orientation=\"1\">"), "{turned}");
        let subjects = (properties(&packet).list.into_iter())
            .filter(|(name, ..)| name == "dc:subject")
            .count();
        assert_eq!(subjects, 1);
    }

    /// Sidecars as Lightroom, darktable and digiKam write them, with a CDATA section that holds
    /// a quote and a '<', a processing instruction with a quote and a Description in a comment.
    /// Each is read whole, and an edit of the keywords, the rating or the orientation leaves one
    /// of each property. Before, the walk read the CDATA section's quote as the start of an
    /// attribute's value and stopped there, so the panel showed no comment and no keywords, and
    /// a keyword edit wrote a second dc:subject.
    #[test]
    fn markup_that_is_no_element_is_passed_over() {
        use super::KeywordsAndComment;
        let lightroom = "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
            <x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"Adobe XMP Core 7.0-c000 1.000000\">\n \
            <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  \
            <rdf:Description rdf:about=\"\"\n    \
            xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"\n    \
            xmlns:tiff=\"http://ns.adobe.com/tiff/1.0/\"\n    \
            xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n    \
            xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\"\n    \
            xmlns:lr=\"http://ns.adobe.com/lightroom/1.0/\"\n    \
            xmp:Rating=\"3\" tiff:Orientation=\"6\" crs:Version=\"15.0\" crs:Exposure2012=\"+0.50\">\n   \
            <dc:description>\n    <rdf:Alt>\n     <rdf:li xml:lang=\"x-default\">\
            <![CDATA[It's <b>bold</b>]]></rdf:li>\n    </rdf:Alt>\n   </dc:description>\n   \
            <dc:subject>\n    <rdf:Bag>\n     <rdf:li>Oslo</rdf:li>\n    </rdf:Bag>\n   \
            </dc:subject>\n   <lr:hierarchicalSubject>\n    <rdf:Bag>\n     \
            <rdf:li>Places|Oslo</rdf:li>\n    </rdf:Bag>\n   </lr:hierarchicalSubject>\n  \
            </rdf:Description>\n </rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>";
        let darktable = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
            <x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"XMP Core 4.4.0-Exiv2\">\n \
            <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  \
            <!-- <rdf:Description rdf:about='old' xmp:Rating='1'> -->\n  \
            <rdf:Description rdf:about=\"\"\n    \
            xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"\n    \
            xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n    \
            xmlns:darktable=\"http://darktable.sf.net/\"\n    \
            xmp:Rating=\"2\" darktable:xmp_version=\"5\" darktable:history_end=\"1\">\n   \
            <?darktable note='it's mine'?>\n   \
            <darktable:history>\n    <rdf:Seq>\n     <rdf:li darktable:operation=\"exposure\" \
            darktable:enabled=\"1\" darktable:params=\"0000\"/>\n    </rdf:Seq>\n   \
            </darktable:history>\n   <dc:description>\n    <rdf:Alt>\n     \
            <rdf:li xml:lang=\"x-default\"><![CDATA[Bob's \"boat\" <b>]]></rdf:li>\n    \
            </rdf:Alt>\n   </dc:description>\n   <dc:subject>\n    <rdf:Seq>\n     \
            <rdf:li>Oslo</rdf:li>\n    </rdf:Seq>\n   </dc:subject>\n  </rdf:Description>\n \
            </rdf:RDF>\n</x:xmpmeta>\n";
        let digikam = "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
            <x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"XMP Core 4.4.0-Exiv2\">\n \
            <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  \
            <rdf:Description rdf:about=\"\"\n    \
            xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"\n    \
            xmlns:tiff=\"http://ns.adobe.com/tiff/1.0/\"\n    \
            xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n    \
            xmlns:digiKam=\"http://www.digikam.org/ns/1.0/\"\n    \
            xmp:Rating=\"4\">\n   <dc:title>\n    <rdf:Alt>\n     <rdf:li xml:lang=\"x-default\">\
            <![CDATA[Where's </dc:title> <dc:subject>]]></rdf:li>\n    </rdf:Alt>\n   \
            </dc:title>\n   <dc:description>\n    <rdf:Alt>\n     \
            <rdf:li xml:lang=\"x-default\">It's<!-- a ' --> <![CDATA[<b>]]>bold</rdf:li>\n    \
            </rdf:Alt>\n   </dc:description>\n   <tiff:Orientation>6</tiff:Orientation>\n   \
            <digiKam:TagsList>\n    <rdf:Seq>\n     \
            <rdf:li>Places/Oslo</rdf:li>\n    </rdf:Seq>\n   </digiKam:TagsList>\n   \
            <dc:subject>\n    <rdf:Bag>\n     <rdf:li>Oslo</rdf:li>\n    </rdf:Bag>\n   \
            </dc:subject>\n  </rdf:Description>\n </rdf:RDF>\n</x:xmpmeta>\n\
            <?xpacket end=\"w\"?>";
        let comments = [
            (lightroom, "It's <b>bold</b>"),
            (darktable, "Bob's \"boat\" <b>"),
            (digikam, "It's <b>bold"),
        ];
        let count = |xmp: &str, name: &str| {
            (properties(xmp).list.into_iter())
                .filter(|(found, ..)| found == name)
                .count()
        };
        for (packet, comment) in comments {
            let read = parse(packet);
            assert_eq!(read.keywords, ["Oslo"], "{packet}");
            assert_eq!(read.comment, comment, "{packet}");
            let meta = KeywordsAndComment {
                keywords: vec!["Oslo".into(), "Beach".into()],
                comment: comment.into(),
            };
            let edited = set_keywords(packet, packet, &meta, false).unwrap();
            assert_eq!(parse(&edited), meta, "{edited}");
            for name in ["dc:subject", "dc:description", "xmp:Rating"] {
                assert_eq!(count(&edited, name), 1, "{name} in {edited}");
            }
            assert_eq!(
                count(&without_property(packet, "xmp:Rating"), "xmp:Rating"),
                0
            );
            let both = set_keywords_and_comment(packet, packet, &meta, false).unwrap();
            assert_eq!(count(&both, "dc:subject"), 1, "{both}");
        }
        // The Description in darktable's comment is not the one the writers put a property in.
        let added =
            set_keywords_and_comment(darktable, darktable, &KeywordsAndComment::default(), true);
        let added = added.unwrap();
        assert!(added.contains("<!-- <rdf:Description rdf:about='old' xmp:Rating='1'> -->"));
        assert_eq!(count(&added, "dc:subject"), 1, "{added}");
        // The orientation after digiKam's CDATA section is found and turned.
        let turned = Packet::for_test(digikam).with_orientation(1);
        let turned = String::from_utf8(turned.into_bytes()).unwrap();
        assert!(
            turned.contains("<tiff:Orientation>1</tiff:Orientation>"),
            "{turned}"
        );
        assert!(turned.contains("<![CDATA[Where's </dc:title> <dc:subject>]]>"));
        // A namespace declared only inside a comment, a CDATA section or a processing
        // instruction is not in force, so a writer declares it where it writes. Before, a
        // keyword went in with its prefix bound to nothing.
        let hidden = "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
            <!-- <rdf:Description xmlns:lr=\"http://ns.adobe.com/lightroom/1.0/\"/> -->\
            <?note xmlns:dc='http://purl.org/dc/elements/1.1/'?>\
            <![CDATA[ xmlns:x='u' ]]><rdf:Description rdf:about=\"\"/></rdf:RDF>";
        // The declarations in force there are read in xmp_packet's
        // `a_namespace_declared_in_markup_that_is_no_element_is_not_in_force`.
        let tagged = with_paths(hidden.into(), &["Places|Oslo".into()]).unwrap();
        assert!(
            tagged.contains("<rdf:Description rdf:about=\"\" xmlns:lr="),
            "{tagged}"
        );
        let meta = KeywordsAndComment {
            keywords: vec!["Oslo".into()],
            comment: String::new(),
        };
        let keyworded = set_keywords_and_comment(hidden, hidden, &meta, false).unwrap();
        assert!(
            keyworded.contains("rdf:about=\"\" xmlns:dc="),
            "{keyworded}"
        );
        assert_eq!(parse(&keyworded).keywords, ["Oslo"]);
    }

    /// A keyword tree file damaged in any way is read without a panic.
    #[test]
    fn survives_broken_keyword_tree() {
        for bytes in crate::support::test_support::broken(b"Animals\nPlaces|Oslo\nPlaces|Bergen\n")
        {
            super::keyword_tree_of(&bytes);
        }
    }

    /// A keyword written while the photo is moved, which waited for the move, lands on no old
    /// name. No sidecar is left there without its photo, for a later file of that name.
    #[test]
    fn a_write_that_waits_for_a_move_leaves_no_sidecar() {
        let dir = crate::support::test_support::temp_dir();
        std::fs::create_dir_all(dir.join("to")).unwrap();
        let (from, to) = (dir.join("IMG.jpg"), dir.join("to/IMG.jpg"));
        std::fs::write(&from, b"photo").unwrap();
        let move_lock = super::lock_sidecar(&from);
        let writer = {
            let from = from.clone();
            crate::support::threads::spawn_in_a_test(move || {
                super::add_keywords(&from, &["Oslo".to_owned()])
            })
        };
        std::thread::sleep(std::time::Duration::from_millis(50));
        crate::files::file_io::move_never_over(
            crate::files::file_io::Checked::in_a_test(&from),
            &to,
        )
        .done_in_a_test()
        .in_a_test();
        super::follow(
            &from,
            &to,
            super::Transfer::Move,
            &Default::default(),
            &mut Default::default(),
        )
        .unwrap();
        drop(move_lock);
        assert!(writer.join().unwrap().is_err());
        assert!(!super::sidecar(&from).exists());
    }

    /// Two tests never wait for each other's sidecar locks. A sidecar whose lock number
    /// another test's sidecar shares is locked at once while that test holds its own, as
    /// `a_copy_waits_for_its_sidecar_lock` does for seconds. Before, file operations' contract
    /// timed out now and then on "save frame over b".
    #[test]
    fn tests_never_share_a_sidecar_lock() {
        let dir = crate::support::test_support::temp_dir();
        let mine = dir.join("b.png");
        let number = super::sidecar_lock_number(&super::sidecar(&mine));
        let other = (0..)
            .map(|k| dir.join(format!("other-{k}.png")))
            .find(|p| super::sidecar_lock_number(&super::sidecar(p)) == number)
            .unwrap();
        let others_lock = super::lock_sidecar(&other);
        let (tx, rx) = std::sync::mpsc::channel();
        crate::support::threads::spawn_in_a_test(move || {
            let _lock = super::lock_sidecar(&mine);
            tx.send(()).unwrap();
        });
        let taken = rx.recv_timeout(std::time::Duration::from_secs(2));
        drop(others_lock);
        assert_eq!(
            taken,
            Ok(()),
            "a test waited for another test's sidecar lock"
        );
    }

    /// The lock file of a sidecar is the same in every Glimt, by FNV-1a, as known for these
    /// sidecars: by their folder's device and inode and their name, and by the path as written
    /// when the folder could not be looked at.
    #[test]
    fn lock_slots_stay() {
        use std::path::Path;
        let in_folder = super::sidecar_hash(Path::new("/x/a.xmp"), Some(&Ok((1, 2))));
        assert_eq!(in_folder, 0xb566_284c_907b_9f86);
        assert_eq!(
            super::sidecar_hash(Path::new(""), None),
            0xcbf2_9ce4_8422_2325
        );
        assert_eq!(
            super::sidecar_hash(Path::new("a"), None),
            0xaf63_dc4c_8601_ec8c
        );
    }

    /// A sidecar on a file system that makes up its inode numbers is locked by its real path, so
    /// one sidecar always takes one lock, also through a link to its folder. Before 0.83 it went
    /// by the folder's inode there too, which FAT and sshfs can change while the path stays, and
    /// two writers took two locks. Then the type was found for the path as written, which a link
    /// into a FAT card took past, and the sidecar there was locked by its inode through the link
    /// and by its path without it.
    #[test]
    fn a_sidecar_is_locked_by_its_real_path_where_inodes_change() {
        let dir = crate::support::test_support::temp_dir();
        let (card, link) = (dir.join("card"), dir.join("link"));
        std::fs::create_dir_all(&card).unwrap();
        std::os::unix::fs::symlink(&card, &link).unwrap();
        let card = crate::model::listing::real_dir(&card);
        // A file system whose type could not be read is in `DiskFacts`' own test, as no test
        // can make the mount table unreadable for one folder.
        let folder_id_on = |kind: &str| {
            crate::files::new_names::test_mount(&card, Some(kind));
            let id = super::folder_id(&super::sidecar(&card.join("a.jpg")));
            crate::files::new_names::test_mount(&card, None);
            id
        };
        for kind in ["vfat", "exfat", "fuse.sshfs", "cifs", "fuseblk"] {
            assert_eq!(folder_id_on(kind), Some(Err(card.clone())), "{kind}");
        }
        for kind in ["ext4", "btrfs", "xfs", "tmpfs", "overlay", "nfs4"] {
            assert!(matches!(folder_id_on(kind), Some(Ok(_))), "{kind}");
        }
        crate::files::new_names::test_mount(&card, Some("vfat"));
        let real = super::sidecar(&card.join("a.jpg"));
        let by_path = super::sidecar_hash(&real, None);
        let through_link = super::sidecar(&link.join("a.jpg"));
        let hashes = [&real, &through_link]
            .map(|side| super::sidecar_hash(side, super::folder_id(side).as_ref()));
        crate::files::new_names::test_mount(&card, None);
        assert_eq!(hashes, [by_path, by_path]);
    }

    /// Two windows that name one folder differently, through a link to it, take the same lock
    /// for a sidecar in it, and so wait for each other. Before, the lock went by the path as
    /// written, and both read the old sidecar, so the last write dropped the other's change.
    #[test]
    fn one_folder_named_two_ways_has_one_sidecar_lock() {
        let dir = crate::support::test_support::temp_dir();
        let (photos, link) = (dir.join("photos"), dir.join("link"));
        std::fs::create_dir_all(&photos).unwrap();
        std::os::unix::fs::symlink(&photos, &link).unwrap();
        let (real, through_link) = (photos.join("a.jpg"), link.join("a.jpg"));
        assert_eq!(
            super::sidecar_lock_number(&super::sidecar(&real)),
            super::sidecar_lock_number(&super::sidecar(&through_link))
        );
        let lock = super::lock_sidecar(&real);
        let (tx, rx) = std::sync::mpsc::channel();
        let waiter = crate::support::threads::spawn_in_a_test(move || {
            let all = super::lock_sidecars([&through_link]);
            tx.send(()).unwrap();
            drop(all);
        });
        let waited = rx
            .recv_timeout(std::time::Duration::from_millis(200))
            .is_err();
        drop(lock);
        waiter.join().unwrap();
        assert!(waited, "the lock through the link did not wait");
    }

    /// Stars, keywords, tags and a comment written to many files of one folder, one file at a
    /// time in one job as `write_sidecars` writes them, read the mount table for their locks
    /// once, not once for each file. A folder that another has taken the place of is looked up
    /// again. Before, each file's lock read and parsed /proc/self/mountinfo again, which for
    /// 500,000 files took tens of seconds more than 0.82.
    #[test]
    fn sidecar_writes_of_one_folder_read_the_mount_table_once() {
        use crate::files::file_io::MOUNT_TABLES_PARSED;
        let dir = crate::support::test_support::temp_dir();
        let photos = dir.join("photos");
        std::fs::create_dir_all(&photos).unwrap();
        // The job that `threads::told_work` runs each write in.
        let job = crate::support::threads::OneJob::in_a_test();
        let _folders = super::FoldersOfOneJob::for_this_job(&job);
        MOUNT_TABLES_PARSED.set(0);
        for i in 0..20 {
            let file = photos.join(format!("{i}.jpg"));
            std::fs::write(&file, "jpg").unwrap();
            super::add_keywords(&file, &["Oslo".into()]).unwrap();
            super::tag_file(&file, "Places|Norway|Bergen", true).unwrap();
            super::write_changed(&file, None, Some("Trip".into())).unwrap();
            super::update_sidecar(&file, crate::files::file_io::IfMissing::LeaveMissing, |x| {
                Some(x.to_owned())
            })
            .unwrap();
        }
        assert!(
            MOUNT_TABLES_PARSED.get() <= 1,
            "{}",
            MOUNT_TABLES_PARSED.get()
        );
        // Another folder put in its place, here one that a test takes for a FAT card, is not
        // taken for the folder that was there.
        std::fs::rename(&photos, dir.join("old")).unwrap();
        std::fs::create_dir_all(&photos).unwrap();
        let real = crate::model::listing::real_dir(&photos);
        crate::files::new_names::test_mount(&real, Some("vfat"));
        let side = super::sidecar(&photos.join("0.jpg"));
        let (known, fresh) = (super::known_folder_id(&side), super::folder_id(&side));
        crate::files::new_names::test_mount(&real, None);
        assert_eq!(known, fresh);
        assert_eq!(known, Some(Err(real)));
    }

    /// Each job of the sidecar writer, whose thread lasts the whole session, looks the folders of
    /// its sidecars up again. So a folder mounted anew with another file system at the same
    /// device and inode gets the lock that another window's fresh look gives its sidecar. Before,
    /// the thread kept the lock it found first for the rest of the session, and two windows
    /// could write one sidecar at once (#171).
    #[test]
    fn each_sidecar_job_looks_its_folders_up_again() {
        use crate::support::test_support::{app_on, run_background_until, unlisted_with};
        let dir = crate::support::test_support::temp_dir();
        let dir = crate::model::listing::real_dir(&dir);
        let photo = dir.join("a.jpg");
        std::fs::write(&photo, "jpg").unwrap();
        let side = super::sidecar(&photo);
        let (mut app, ctx) = app_on(&dir);
        // Each job sends the hash by which `lock_sidecar` would lock the photo's sidecar in it.
        let (locked_by, hashes) = std::sync::mpsc::channel();
        let lock_in_a_job = |app: &mut crate::App| {
            let locked_by = locked_by.clone();
            app.write_sidecars(
                &ctx,
                "Keywords",
                unlisted_with(vec![(photo.clone(), ())]),
                move |p, _| {
                    let side = super::sidecar(p);
                    let hash = super::sidecar_hash(&side, super::known_folder_id(&side).as_ref());
                    locked_by.send(hash).unwrap();
                    Ok(())
                },
                |_, _| None,
            );
        };
        // Another window's fresh look at the sidecar's folder, as it locks the sidecar.
        let fresh = || super::sidecar_hash(&side, super::folder_id(&side).as_ref());
        let wait = std::time::Duration::from_secs(5);
        let done = |app: &crate::App| !app.file_operations.is_writing_sidecars();
        crate::files::new_names::test_mount(&dir, Some("ext4"));
        lock_in_a_job(&mut app);
        let first = hashes.recv_timeout(wait);
        assert!(run_background_until(&mut app, &ctx, done));
        // The folder is now a FAT card at the same device and inode, whose sidecars are locked
        // by their real paths.
        crate::files::new_names::test_mount(&dir, Some("vfat"));
        lock_in_a_job(&mut app);
        let second = hashes.recv_timeout(wait);
        let fresh_on_fat = fresh();
        crate::files::new_names::test_mount(&dir, None);
        assert_ne!(first.unwrap(), fresh_on_fat);
        assert_eq!(
            second.unwrap(),
            fresh_on_fat,
            "the second job took another lock"
        );
        assert!(run_background_until(&mut app, &ctx, done));
    }

    /// Within one Glimt, a holder whose lock file could not be made waits for one whose could,
    /// and the other way round, because neither goes by another lock than the other.
    #[test]
    fn a_failed_lock_file_still_waits_in_this_glimt() {
        let own = crate::support::test_support::temp_dir();
        // Not there yet.
        let dir = own.join("new");
        let photo = std::path::PathBuf::from("/photos/slot.jpg");
        for (first, then) in [(Some(dir.as_path()), None), (None, Some(dir.as_path()))] {
            let lock = super::lock_sidecar_in(first, &photo, &mut super::FolderIds::new());
            let (tx, rx) = std::sync::mpsc::channel();
            let (dir2, p) = (then.map(|d| d.to_path_buf()), photo.clone());
            let waiter = crate::support::threads::spawn_in_a_test(move || {
                let all = super::lock_sidecars_in(dir2.as_deref(), [&p]);
                tx.send(()).unwrap();
                drop(all);
            });
            let waited = rx
                .recv_timeout(std::time::Duration::from_millis(200))
                .is_err();
            drop(lock);
            waiter.join().unwrap();
            assert!(waited, "{first:?} then {then:?}");
        }
    }

    /// A delete's chunks each take at most four of the 64 sidecar locks, as each holds them
    /// across a gio call that a share that stopped answering keeps for good. Each file is in
    /// one chunk, and a large delete still has chunks of about 100 files. Before, a chunk of 100
    /// files took about 51 of the locks.
    #[test]
    fn a_chunk_takes_few_sidecar_locks() {
        let dir = crate::support::test_support::temp_dir();
        let paths: Vec<PathBuf> = (0..2000).map(|k| dir.join(format!("{k}.jpg"))).collect();
        let chunks = super::chunks_by_sidecar_lock(&paths, 100);
        for chunk in &chunks {
            let lock = |p: &PathBuf| super::sidecar_lock_number(&super::sidecar(p));
            let numbers: std::collections::HashSet<u64> = chunk.iter().map(lock).collect();
            assert!(
                chunk.len() <= 100 && numbers.len() <= 4,
                "{} locks",
                numbers.len()
            );
        }
        assert!(chunks.len() <= 2000 / 100 + 64, "{} chunks", chunks.len());
        let mut all: Vec<&PathBuf> = chunks.iter().flatten().collect();
        all.sort();
        let mut want: Vec<&PathBuf> = paths.iter().collect();
        want.sort();
        assert_eq!(all, want);
    }

    /// The lock of a sidecar holds off another holder of it, as another window would be, until
    /// it is let go.
    #[test]
    fn sidecar_lock_waits() {
        let own = crate::support::test_support::temp_dir();
        // Not there yet.
        let dir = own.join("new");
        let side = std::path::PathBuf::from("/photos/a.xmp");
        let first = super::lock_file(&dir, super::sidecar_lock_number(&side)).unwrap();
        let (dir2, side2) = (dir.clone(), side.clone());
        let started = std::time::Instant::now();
        let other = crate::support::threads::spawn_in_a_test(move || {
            drop(super::lock_file(&dir2, super::sidecar_lock_number(&side2)).unwrap());
            started.elapsed()
        });
        std::thread::sleep(std::time::Duration::from_millis(300));
        drop(first);
        assert!(other.join().unwrap() >= std::time::Duration::from_millis(300));
    }

    /// A link planted in the folder of the sidecar locks is not followed, so the file it points
    /// to is neither emptied nor locked. Before, the lock was opened with `File::create`, which
    /// emptied it.
    #[test]
    fn a_sidecar_lock_leaves_a_planted_link_alone() {
        let dir = crate::support::test_support::temp_dir();
        let side = std::path::PathBuf::from("/photos/b.xmp");
        let target = dir.join("notes.txt");
        std::fs::write(&target, "keep").unwrap();
        let lock = dir.join(super::sidecar_lock_number(&side).to_string());
        std::os::unix::fs::symlink(&target, lock).unwrap();
        assert!(super::lock_file(&dir, super::sidecar_lock_number(&side)).is_none());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
    }

    /// Read together, the keywords, their tree paths and the alt text are those read one by
    /// one, the sidecar's where it has them and otherwise the image's own.
    #[test]
    fn reads_all_as_one_by_one() {
        let dir = crate::support::test_support::temp_dir();
        let img = dir.join("a.jpg");
        std::fs::write(&img, b"not a jpeg").unwrap();
        std::fs::write(
            super::sidecar(&img),
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:lr="http://ns.adobe.com/lightroom/1.0/"><dc:subject><rdf:Bag><rdf:li>Oslo</rdf:li></rdf:Bag></dc:subject><lr:hierarchicalSubject><rdf:Bag><rdf:li>Places|Oslo</rdf:li></rdf:Bag></lr:hierarchicalSubject></rdf:Description></rdf:RDF></x:xmpmeta>"#,
        )
        .unwrap();
        let (meta, paths, alt_text) = super::read_all(&img);
        assert_eq!(meta.keywords, super::read(&img).keywords);
        assert_eq!(paths, super::tree_paths(&img));
        assert_eq!(paths, ["Places|Oslo"]);
        assert_eq!(alt_text, super::AltText::default());
    }

    use super::*;

    // The readers and editors take a `Packet`. These give them a packet's text and give back
    // text, so that a test reads as the packet it writes.

    /// `super::parse` of the packet `xmp`.
    fn parse(xmp: &str) -> KeywordsAndComment {
        super::parse(&Packet::for_test(xmp))
    }

    /// `super::list_items` of the packet `xmp`.
    fn list_items(xmp: &str, tag: &str) -> Vec<String> {
        super::list_items(&Packet::for_test(xmp), tag)
    }

    /// `super::tree_paths_in` of the packet `xmp`.
    fn tree_paths_in(xmp: &str) -> Vec<String> {
        super::tree_paths_in(&Packet::for_test(xmp))
    }

    /// `Packet::items_with_languages` of the packet `xmp`.
    fn items_with_languages(xmp: &str, tag: &str) -> Vec<(String, String)> {
        Packet::for_test(xmp).items_with_languages(tag)
    }

    /// `Packet::properties` of the packet `xmp`.
    fn properties(xmp: &str) -> Properties {
        Packet::for_test(xmp).properties()
    }

    /// `Packet::without_property` of the packet `xmp`, as text.
    fn without_property(xmp: &str, tag: &str) -> String {
        text(Some(Packet::for_test(xmp).without_property(tag))).unwrap_or_default()
    }

    /// `super::set_keywords_and_comment` of the packets `xmp` and `read_from`, as text.
    fn set_keywords_and_comment(
        xmp: &str,
        read_from: &str,
        meta: &KeywordsAndComment,
        say_empty: bool,
    ) -> Option<String> {
        let (xmp, read_from) = (Packet::for_test(xmp), Packet::for_test(read_from));
        text(super::set_keywords_and_comment(
            &xmp, &read_from, meta, say_empty,
        ))
    }

    /// `super::set_keywords` of the packets `xmp` and `read_from`, as text.
    fn set_keywords(
        xmp: &str,
        read_from: &str,
        meta: &KeywordsAndComment,
        say_empty: bool,
    ) -> Option<String> {
        let (xmp, read_from) = (Packet::for_test(xmp), Packet::for_test(read_from));
        text(super::set_keywords(&xmp, &read_from, meta, say_empty))
    }

    /// `super::set_comment` of the packets `xmp` and `read_from`, as text.
    fn set_comment(xmp: &str, read_from: &str, comment: &str, say_empty: bool) -> Option<String> {
        let (xmp, read_from) = (Packet::for_test(xmp), Packet::for_test(read_from));
        text(super::set_comment(&xmp, &read_from, comment, say_empty))
    }

    /// `super::set_alt_text` of the packets `xmp` and `inside`, as text.
    fn set_alt_text(
        xmp: &str,
        change: &AltTextChange,
        inside: Option<&str>,
        say_empty: bool,
    ) -> Option<String> {
        let (xmp, inside) = (Packet::for_test(xmp), inside.map(Packet::for_test));
        text(super::set_alt_text(
            &xmp,
            change,
            inside.as_ref(),
            say_empty,
        ))
    }

    /// `super::with_paths` of the packet `xmp`, as text.
    fn with_paths(xmp: String, paths: &[String]) -> Option<String> {
        text(super::with_paths(Packet::for_test(&xmp), paths))
    }

    /// `super::with_slashed_tree_lists` of the packet `xmp`, as text.
    fn with_slashed_tree_lists(xmp: String, lists_in_image: &[&str]) -> Option<String> {
        text(super::with_slashed_tree_lists(
            Packet::for_test(&xmp),
            lists_in_image,
        ))
    }

    /// `super::parse_alt_text` of the packet `xmp`.
    fn parse_alt_text(xmp: &str) -> AltText {
        super::parse_alt_text(&Packet::for_test(xmp))
    }

    /// `super::languages` of the packet `xmp`.
    fn languages(xmp: &str, tag: &str) -> Vec<(String, String)> {
        super::languages(&Packet::for_test(xmp), tag)
    }

    /// `super::has_keywords_or_comment` of the packet `xmp`.
    fn has_keywords_or_comment(xmp: &str) -> bool {
        super::has_keywords_or_comment(&Packet::for_test(xmp))
    }

    /// `super::has_alt_text` of the packet `xmp`.
    fn has_alt_text(xmp: &str) -> bool {
        super::has_alt_text(&Packet::for_test(xmp))
    }

    /// The text of the packet `packet`, if there is one.
    fn text(packet: Option<Packet>) -> Option<String> {
        packet.map(|p| p.text_for_test().to_owned())
    }

    /// The change that adds `keywords`, as an edit of the panel's empty field sends it.
    fn adding(keywords: &[String]) -> Option<KeywordChange> {
        Some(KeywordChange::between(&[], keywords))
    }

    /// The change that writes both fields of `alt_text`, as an edit of both sends it.
    fn both(alt_text: &AltText) -> AltTextChange {
        AltTextChange {
            text: Some(alt_text.text.clone()),
            extended_description: Some(alt_text.extended_description.clone()),
        }
    }

    /// Writes a JPEG at `path` with the XMP packet `packet` inside it.
    pub(super) fn jpeg_with_xmp(path: &Path, packet: &str) {
        let mut base = Vec::new();
        let mut out = std::io::Cursor::new(&mut base);
        (image::RgbImage::new(4, 2).write_to(&mut out, image::ImageFormat::Jpeg)).unwrap();
        let mut app1 = b"http://ns.adobe.com/xap/1.0/\0".to_vec();
        app1.extend(packet.as_bytes());
        let mut bytes = vec![0xff, 0xd8, 0xff, 0xe1];
        bytes.extend(((app1.len() + 2) as u16).to_be_bytes());
        bytes.extend(app1);
        bytes.extend(&base[2..]);
        std::fs::write(path, bytes).unwrap();
    }

    /// The stars of a file are its sidecar's when that has a rating, also 0, and else the image's,
    /// in every form tools write them, for a row and for the search. A sidecar that cannot be read
    /// is not a file without stars.
    /// Risk: a photo shown with the camera's stars after the user changed them in darktable.
    #[test]
    #[cfg(feature = "marks")]
    fn stars_come_from_the_sidecar_and_then_the_image() {
        let dir = crate::support::test_support::temp_dir();
        let photo = dir.join("a.jpg");
        let packet = |rating: &str| {
            format!(
                "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
                 xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description \
                 xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" \
                 xmlns:ns1=\"http://ns.adobe.com/xap/1.0/\"{rating}</rdf:Description>\
                 </rdf:RDF></x:xmpmeta>"
            )
        };
        let stars = |inside: &str, side: Option<&str>| {
            jpeg_with_xmp(&photo, &packet(inside));
            let _ = std::fs::remove_file(super::sidecar(&photo));
            if let Some(side) = side {
                std::fs::write(super::sidecar(&photo), packet(side)).unwrap();
            }
            let stars = super::stars(&photo).unwrap();
            assert_eq!(
                super::read_with_stars(&photo).1,
                Some(stars),
                "{inside} {side:?}"
            );
            stars
        };
        // One byte that is not UTF-8 hides no rating, for a row or for the search.
        jpeg_with_xmp(&photo, &packet(" xmp:Rating=\"5\">"));
        let mut side = packet(" xmp:Rating=\"1\"><xmp:Label>?</xmp:Label>").into_bytes();
        *side.iter_mut().rfind(|b| **b == b'?').unwrap() = 0xe9;
        std::fs::write(super::sidecar(&photo), side).unwrap();
        let read = (super::stars(&photo), super::read_with_stars(&photo).1);
        assert_eq!(read, (Some(1), Some(1)));
        for (written, expected) in [
            (" xmp:Rating=\"4\">", 4),
            ("><xmp:Rating> 3 </xmp:Rating>", 3),
            (" ns1:Rating=\"2.0\">", 2),
            (" xmp:Rating=\"-1\">", 0),
            (" xmp:Rating=\"9\">", 5),
            (" xmp:Rating=\"many\">", 0),
            (">", 0),
        ] {
            assert_eq!(stars(written, None), expected, "{written}");
        }
        assert_eq!(stars(" xmp:Rating=\"4\">", Some(" xmp:Rating=\"1\">")), 1);
        assert_eq!(stars(" xmp:Rating=\"4\">", Some(" xmp:Rating=\"0\">")), 0);
        assert_eq!(stars(" xmp:Rating=\"4\">", Some(">")), 4);
        std::fs::remove_file(super::sidecar(&photo)).unwrap();
        std::fs::create_dir(super::sidecar(&photo)).unwrap();
        jpeg_with_xmp(&photo, &packet(" xmp:Rating=\"4\">"));
        assert_eq!(super::stars(&photo), None);
        assert_eq!(super::read_with_stars(&photo).1, None, "not the image's");
    }

    /// A keyword hierarchy that only the image holds, as Lightroom exports it, goes into the
    /// first sidecar whole, whichever writer makes it. Before, adding a keyword wrote its paths
    /// flat, so the tree's box of Places|Norway|Oslo was no longer ticked.
    #[test]
    fn the_first_sidecar_keeps_the_images_hierarchy() {
        let dir = crate::support::test_support::temp_dir();
        let packet = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF><rdf:Description rdf:about=\"\" \
             xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:lr=\"http://ns.adobe.com/lightroom/1.0/\">\
             <dc:subject><rdf:Bag><rdf:li>Places</rdf:li><rdf:li>Norway</rdf:li><rdf:li>Oslo</rdf:li></rdf:Bag></dc:subject>\
             <lr:hierarchicalSubject><rdf:Bag><rdf:li>Places|Norway|Oslo</rdf:li></rdf:Bag></lr:hierarchicalSubject>\
             </rdf:Description></rdf:RDF></x:xmpmeta>";
        let (a, b) = (dir.join("a.jpg"), dir.join("b.jpg"));
        jpeg_with_xmp(&a, packet);
        jpeg_with_xmp(&b, packet);
        add_keywords(&a, &["beach".into()]).unwrap();
        write_changed(&b, adding(&["beach".into()]), None).unwrap();
        for file in [&a, &b] {
            assert!(sidecar(file).exists());
            assert_eq!(tree_paths(file), ["Places|Norway|Oslo", "beach"]);
            let (keywords, paths) = (read(file).keywords, tree_paths(file));
            assert!(has_tag(&keywords, &paths, "Places|Norway|Oslo"));
        }
    }

    /// The keyword and alt-text writers read the image's own XMP before they take the sidecar's
    /// lock, because that read may wait for the decodes' budget, and every other sidecar write
    /// under the lock would wait with it. The image is changed while another writer holds the
    /// lock, and the writers must have read it before.
    #[test]
    fn the_images_own_xmp_is_read_before_the_sidecar_lock() {
        let dir = crate::support::test_support::temp_dir();
        let packet = |word: &str| {
            format!(
                "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF><rdf:Description rdf:about=\"\" \
                 xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
                 xmlns:Iptc4xmpCore=\"http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/\">\
                 <dc:subject><rdf:Bag><rdf:li>{word}</rdf:li></rdf:Bag></dc:subject>\
                 <Iptc4xmpCore:ExtDescrAccessibility><rdf:Alt><rdf:li xml:lang=\"x-default\">{word}</rdf:li></rdf:Alt></Iptc4xmpCore:ExtDescrAccessibility>\
                 </rdf:Description></rdf:RDF></x:xmpmeta>"
            )
        };
        let a = dir.join("a.jpg");
        jpeg_with_xmp(&a, &packet("old"));
        let other_writers_lock = lock_sidecar(&a);
        let (a_too, b_too) = (a.clone(), a.clone());
        let keywords =
            crate::support::threads::spawn_in_a_test(move || add_keywords(&a_too, &["new".into()]));
        let change = AltTextChange {
            text: Some("alt".into()),
            extended_description: None,
        };
        let alt_text =
            crate::support::threads::spawn_in_a_test(move || write_alt_text(&b_too, &change));
        std::thread::sleep(std::time::Duration::from_millis(300));
        jpeg_with_xmp(&a, &packet("changed"));
        drop(other_writers_lock);
        keywords.join().unwrap().unwrap();
        alt_text.join().unwrap().unwrap();
        assert_eq!(read(&a).keywords, ["old", "new"]);
        assert_eq!(read_all(&a).2.extended_description, "old");
    }

    /// digiKam's lists follow a keyword added and one taken out. digiKam reads its own TagsList
    /// before dc:subject, so the writers write it again from the paths they write, as they write
    /// Windows' LastKeywordXMP. Before 0.76.0 the lists kept a keyword taken out.
    #[test]
    fn digikams_own_keyword_lists_follow_an_edit() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"").unwrap();
        std::fs::write(
            sidecar(&file),
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF><rdf:Description rdf:about=""
    xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:digiKam="http://www.digikam.org/ns/1.0/"
    xmlns:MicrosoftPhoto="http://ns.microsoft.com/photo/1.0/">
   <digiKam:TagsList><rdf:Seq><rdf:li>Places/Oslo</rdf:li><rdf:li>Private</rdf:li></rdf:Seq></digiKam:TagsList>
   <MicrosoftPhoto:LastKeywordXMP><rdf:Bag><rdf:li>Places/Oslo</rdf:li><rdf:li>Private</rdf:li></rdf:Bag></MicrosoftPhoto:LastKeywordXMP>
   <dc:subject><rdf:Bag><rdf:li>Oslo</rdf:li><rdf:li>Private</rdf:li></rdf:Bag></dc:subject>
  </rdf:Description></rdf:RDF></x:xmpmeta>"#,
        )
        .unwrap();
        assert_eq!(tree_paths(&file), ["Places|Oslo", "Private"]);
        let change = KeywordChange::between(&["Private".into()], &["Beach".into()]);
        write_changed(&file, Some(change), None).unwrap();
        let written = std::fs::read_to_string(sidecar(&file)).unwrap();
        for list in ["digiKam:TagsList", "MicrosoftPhoto:LastKeywordXMP"] {
            assert_eq!(
                list_items(&written, list),
                ["Places/Oslo", "Beach"],
                "{list}"
            );
        }
        assert_eq!(read(&file).keywords, ["Oslo", "Beach"]);
        assert_eq!(tree_paths(&file), ["Places|Oslo", "Beach"]);
    }

    /// A keyword level with a "/" in it, as Lightroom allows, is kept out of digiKam's and
    /// Windows' lists, where the "/" would be one more level: Music|AC/DC would be the tag DC
    /// under AC. lr:hierarchicalSubject keeps it.
    #[test]
    fn a_slash_inside_a_level_stays_out_of_the_slashed_lists() {
        let xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF><rdf:Description rdf:about=""
    xmlns:lr="http://ns.adobe.com/lightroom/1.0/" xmlns:digiKam="http://www.digikam.org/ns/1.0/">
   <digiKam:TagsList><rdf:Seq><rdf:li>Old</rdf:li></rdf:Seq></digiKam:TagsList>
   <lr:hierarchicalSubject><rdf:Bag><rdf:li>Music|AC/DC</rdf:li><rdf:li>Places|Oslo</rdf:li></rdf:Bag></lr:hierarchicalSubject>
  </rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let written = with_slashed_tree_lists(xmp.to_owned(), &[]).unwrap();
        assert_eq!(list_items(&written, "digiKam:TagsList"), ["Places/Oslo"]);
        assert_eq!(
            list_items(&written, "lr:hierarchicalSubject"),
            ["Music|AC/DC", "Places|Oslo"]
        );
        // A slashed list that already holds the path as Music/AC/DC reads as that one path,
        // not as Music|AC|DC beside it.
        let both = xmp.replace("<rdf:li>Old</rdf:li>", "<rdf:li>Music/AC/DC</rdf:li>");
        assert_eq!(tree_paths_in(&both), ["Music|AC/DC", "Places|Oslo"]);
        // Without that path in lr:hierarchicalSubject, each "/" is a level.
        let alone = both.replace("<rdf:li>Music|AC/DC</rdf:li>", "");
        assert_eq!(tree_paths_in(&alone), ["Places|Oslo", "Music|AC|DC"]);
    }

    /// A path that only digiKam's TagsList holds stays after an edit of the comment and of the
    /// keywords, and goes into lr:hierarchicalSubject too. ACDSee's categories, which are not
    /// keywords, stay as they are. Before, any edit took TagsList out, and People/Ann became
    /// Ann at the top of the tree.
    #[test]
    fn a_hierarchy_that_only_one_list_holds_stays() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"").unwrap();
        let categories = "<acdsee:categories>&lt;Categories&gt;People&lt;/Categories&gt;\
            </acdsee:categories>";
        std::fs::write(
            sidecar(&file),
            format!(
                r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF><rdf:Description rdf:about=""
    xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:digiKam="http://www.digikam.org/ns/1.0/"
    xmlns:lr="http://ns.adobe.com/lightroom/1.0/" xmlns:acdsee="http://ns.acdsee.com/iptc/1.0/">
   <lr:hierarchicalSubject><rdf:Bag><rdf:li>Places|Oslo</rdf:li></rdf:Bag></lr:hierarchicalSubject>
   <digiKam:TagsList><rdf:Seq><rdf:li>Places/Oslo</rdf:li><rdf:li>People/Ann</rdf:li></rdf:Seq></digiKam:TagsList>
   <dc:subject><rdf:Bag><rdf:li>Oslo</rdf:li><rdf:li>Ann</rdf:li></rdf:Bag></dc:subject>
   {categories}
  </rdf:Description></rdf:RDF></x:xmpmeta>"#
            ),
        )
        .unwrap();
        write_changed(&file, None, Some("Trip".into())).unwrap();
        let written = std::fs::read_to_string(sidecar(&file)).unwrap();
        assert_eq!(
            list_items(&written, "digiKam:TagsList"),
            ["Places/Oslo", "People/Ann"]
        );
        assert_eq!(
            list_items(&written, "lr:hierarchicalSubject"),
            ["Places|Oslo"]
        );
        assert!(written.contains(categories));
        assert_eq!(read(&file).comment, "Trip");
        write_changed(&file, adding(&["Beach".into()]), None).unwrap();
        let written = std::fs::read_to_string(sidecar(&file)).unwrap();
        let paths = ["Places|Oslo", "People|Ann", "Beach"];
        assert_eq!(list_items(&written, "lr:hierarchicalSubject"), paths);
        assert_eq!(
            list_items(&written, "digiKam:TagsList"),
            ["Places/Oslo", "People/Ann", "Beach"]
        );
        assert!(written.contains(categories));
        assert_eq!(read(&file).comment, "Trip");
    }

    /// A keyword taken out of a photo whose own XMP has digiKam's TagsList is taken out of that
    /// list in the sidecar too, which is written even when it is left empty. Otherwise the
    /// image's list would still hold the keyword for a program that reads both.
    #[test]
    fn the_images_own_tree_list_is_countered() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("a.jpg");
        jpeg_with_xmp(
            &file,
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF><rdf:Description rdf:about=\"\" \
             xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:digiKam=\"http://www.digikam.org/ns/1.0/\">\
             <dc:subject><rdf:Bag><rdf:li>Private</rdf:li></rdf:Bag></dc:subject>\
             <digiKam:TagsList><rdf:Seq><rdf:li>Private</rdf:li></rdf:Seq></digiKam:TagsList>\
             </rdf:Description></rdf:RDF></x:xmpmeta>",
        );
        let taken_out = KeywordChange::between(&["Private".into()], &[]);
        write_changed(&file, Some(taken_out), None).unwrap();
        let written = std::fs::read_to_string(sidecar(&file)).unwrap();
        assert!(written.contains("<digiKam:TagsList>"));
        assert!(list_items(&written, "digiKam:TagsList").is_empty());
        assert!(read(&file).keywords.is_empty());
    }

    /// The comment and the alt text show the x-default language, or else the first, and an
    /// edit replaces only that one. Before, the first was shown, and an edit wrote it alone as
    /// x-default, so the other languages were lost.
    #[test]
    fn an_edit_keeps_the_other_languages() {
        let xmp = r#"<rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/">
   <dc:description><rdf:Alt><rdf:li xml:lang="de">Hallo</rdf:li><rdf:li xml:lang="x-default">Helo</rdf:li></rdf:Alt></dc:description>
   <Iptc4xmpCore:AltTextAccessibility><rdf:Alt><rdf:li xml:lang="de">Ein Hund</rdf:li><rdf:li xml:lang="en-US">A dgo</rdf:li></rdf:Alt></Iptc4xmpCore:AltTextAccessibility>
  </rdf:Description>"#;
        assert_eq!(parse(xmp).comment, "Helo");
        assert_eq!(parse_alt_text(xmp).text, "Ein Hund");
        let meta = KeywordsAndComment {
            keywords: Vec::new(),
            comment: "Hello".into(),
        };
        let written = set_keywords_and_comment(xmp, xmp, &meta, false).unwrap();
        let alt_text = AltText {
            text: "Ein Hund am Strand".into(),
            extended_description: String::new(),
        };
        let written = set_alt_text(&written, &both(&alt_text), None, false).unwrap();
        let languages = |tag| items_with_languages(&written, tag);
        let pair = |l: &str, t: &str| (l.to_owned(), t.to_owned());
        assert_eq!(
            languages("dc:description"),
            [pair("de", "Hallo"), pair("x-default", "Hello")]
        );
        assert_eq!(
            languages(ALT),
            [pair("de", "Ein Hund am Strand"), pair("en-US", "A dgo")]
        );
        assert_eq!(parse(&written).comment, "Hello");
    }

    /// A comment written as an attribute, which is an item without a language, and an
    /// x-default item are one language. An edit replaces the text shown, and the next read
    /// shows the new text. Before, both were written as x-default, and it showed the old one.
    /// Risk: an edited comment is written beside the old one, and the old text still shows.
    #[test]
    fn an_item_without_a_language_is_the_default_one() {
        let xmp = r#"<rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/"
    dc:description="Old"><dc:description><rdf:Alt><rdf:li xml:lang="x-default">Shown</rdf:li>
    <rdf:li xml:lang="de">Alt</rdf:li></rdf:Alt></dc:description></rdf:Description>"#;
        let edited = set_comment(xmp, xmp, "New", false).unwrap();
        assert_eq!(parse(&edited).comment, "New", "{edited}");
        let pair = |l: &str, t: &str| (l.to_owned(), t.to_owned());
        assert_eq!(
            languages(&edited, "dc:description"),
            [pair("x-default", "New"), pair("de", "Alt")]
        );
    }

    /// The writers read the first Description's start tag as the reader does: a namespace
    /// declared with spaces around its equals sign is not declared again, and a '>' inside an
    /// attribute's value does not end the tag.
    #[test]
    fn writers_read_the_start_tag_as_the_reader_does() {
        let xmp = r#"<rdf:Description rdf:about="" xmlns:dc = "http://purl.org/dc/elements/1.1/"
    photoshop:Headline="a>b"/>"#;
        let meta = KeywordsAndComment {
            keywords: vec!["beach".into()],
            comment: String::new(),
        };
        let written = set_keywords_and_comment(xmp, xmp, &meta, false).unwrap();
        assert_eq!(written.matches("xmlns:dc").count(), 1, "{written}");
        assert!(written.contains(r#"photoshop:Headline="a>b""#), "{written}");
        assert_eq!(parse(&written).keywords, ["beach"]);
        let names: Vec<String> = (properties(&written).list.into_iter())
            .map(|(name, ..)| name)
            .collect();
        assert!(names.contains(&"dc:subject".to_owned()), "{names:?}");
    }

    /// A control character or noncharacter in a comment or keyword, typed, pasted or read as
    /// `&#1;`, is left out of the sidecar, which stays well-formed XML for exiv2.
    #[test]
    fn control_characters_are_not_written() {
        let meta = KeywordsAndComment {
            keywords: vec![crate::metadata::xmp_packet::unescape("Oslo&#1;&#xFFFF;")],
            comment: "page\u{c}break\ttab\nline\u{fffe}".into(),
        };
        let empty = "<rdf:Description rdf:about=\"\">";
        let written = set_keywords_and_comment(empty, empty, &meta, false);
        let written = written.unwrap();
        let allowed = |c: char| {
            (c >= ' ' || matches!(c, '\t' | '\n' | '\r')) && !matches!(c, '\u{fffe}' | '\u{ffff}')
        };
        assert!(written.chars().all(allowed), "{written:?}");
        assert_eq!(parse(&written).keywords, ["Oslo"]);
        assert_eq!(parse(&written).comment, "pagebreak\ttab\nline");
    }

    /// A keyword taken out of a path cuts the path back to the level above it, when that level
    /// is still a keyword, instead of writing the levels above it as keywords at the top.
    #[test]
    fn a_path_without_its_keyword_keeps_its_levels_above() {
        let k = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let paths = k(&["Places|Norway|Oslo"]);
        assert_eq!(
            tree_paths_for(&k(&["Places", "Norway"]), paths.clone()),
            ["Places|Norway"]
        );
        assert_eq!(tree_paths_for(&k(&["Places"]), paths.clone()), ["Places"]);
        assert_eq!(tree_paths_for(&k(&["beach"]), paths), ["beach"]);
    }

    /// A keyword that holds a comma is taken out or changed whole in the field. Before, the
    /// change was made from the saved keywords split at commas, so taking "Smith, John" out took
    /// nothing out, and changing it to "Smith, Jon" kept it beside Jon.
    #[test]
    fn a_keyword_with_a_comma_is_changed_whole() {
        let k = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let saved = k(&["Smith, John", "x"]);
        let edited = |field: &str| {
            let mut keywords = saved.clone();
            let typed = KeywordsAndComment::parse_keywords(field);
            KeywordChange::between(&saved, &typed).apply(&mut keywords);
            keywords
        };
        assert_eq!(edited("Smith, John, x"), saved);
        assert_eq!(edited("x"), ["x"]);
        assert_eq!(edited("Smith, Jon, x"), ["x", "Smith", "Jon"]);
    }

    /// Taking out one of two keywords that differ only in letter case keeps the other. Before,
    /// `apply` took out every keyword the same but for letter case, so both went.
    #[test]
    fn taking_out_one_spelling_keeps_the_other() {
        let k = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let saved = k(&["Rose", "rose"]);
        let mut keywords = saved.clone();
        KeywordChange::between(&saved, &k(&["Rose"])).apply(&mut keywords);
        assert_eq!(keywords, ["Rose"]);
        let mut keywords = k(&["rose"]);
        KeywordChange::between(&keywords.clone(), &k(&["Rose"])).apply(&mut keywords);
        assert_eq!(
            keywords,
            ["Rose"],
            "a change of letter case is still written"
        );
    }

    /// An edit of the keywords field changes only the keywords it added or took out. A keyword
    /// that another window or a Lightroom import wrote after the panel read the file stays, and
    /// so does one that holds a comma, which the field would split in two.
    #[test]
    fn an_edit_keeps_keywords_written_after_the_panel_read() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"").unwrap();
        write_changed(&file, adding(&["Smith, John".into(), "x".into()]), None).unwrap();
        // The panel shows what it read, and then another window adds Oslo.
        let shown = read(&file).keywords;
        add_keywords(&file, &["Oslo".into()]).unwrap();
        // The user adds beach and takes x out in the field.
        let edited = KeywordsAndComment::parse_keywords("Smith, John, beach");
        write_changed(&file, Some(KeywordChange::between(&shown, &edited)), None).unwrap();
        assert_eq!(read(&file).keywords, ["Smith, John", "Oslo", "beach"]);
    }

    /// A JPEG with an empty APP1 segment followed by the XMP name gives no keywords, and no
    /// panic.
    #[test]
    fn reads_an_empty_xmp_segment() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("file.jpg");
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1, 0, 2];
        jpeg.extend(b"http://ns.adobe.com/xap/1.0/\0");
        std::fs::write(&file, jpeg).unwrap();
        assert!(read(&file).keywords.is_empty());
    }

    /// A sidecar that cannot be read as text is left as it is, not replaced by a new one.
    #[test]
    fn keeps_a_sidecar_it_cannot_read() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"").unwrap();
        std::fs::write(sidecar(&file), b"\xff\xfe not UTF-8").unwrap();
        let meta = KeywordsAndComment {
            keywords: vec!["x".into()],
            comment: String::new(),
        };
        assert!(write_changed(&file, adding(&meta.keywords), Some(meta.comment.clone())).is_err());
        assert_eq!(
            std::fs::read(sidecar(&file)).unwrap(),
            b"\xff\xfe not UTF-8"
        );
    }

    /// A read-only sidecar is refused with its own name in the error. Before, the bare "the
    /// file is read-only" was shown against the image, which is not read-only.
    #[test]
    fn a_read_only_sidecar_is_named() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"").unwrap();
        std::fs::write(sidecar(&file), "<x:xmpmeta/>").unwrap();
        let ro = std::fs::Permissions::from_mode(0o444);
        std::fs::set_permissions(sidecar(&file), ro).unwrap();
        let refused = update_sidecar(&file, crate::files::file_io::IfMissing::LeaveMissing, |x| {
            Some(Packet::for_test(&format!("{} ", x.text_for_test())))
        })
        .unwrap_err();
        assert!(
            refused.starts_with(&sidecar(&file).display().to_string()),
            "{refused}"
        );
    }

    /// A sidecar that is a link, as a downloaded folder may hold, is not written through. The
    /// XMP file it points to, elsewhere among the user's files, keeps what it had.
    #[test]
    fn never_writes_through_a_linked_sidecar() {
        let dir = crate::support::test_support::temp_dir();
        let (file, elsewhere) = (dir.join("a.jpg"), dir.join("other.xmp"));
        std::fs::write(&file, b"").unwrap();
        let theirs = "<x:xmpmeta><rdf:RDF><rdf:Description rdf:about=\"\"/></rdf:RDF></x:xmpmeta>";
        std::fs::write(&elsewhere, theirs).unwrap();
        std::os::unix::fs::symlink(&elsewhere, sidecar(&file)).unwrap();
        let written = write_changed(&file, adding(&["x".into()]), None);
        assert!(written.is_err_and(|e| e.contains("a link")));
        assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), theirs);
        let link = std::fs::symlink_metadata(sidecar(&file)).unwrap();
        assert!(link.file_type().is_symlink());
    }

    /// A sidecar that another program writes, or makes, between the read and the write keeps
    /// what that program wrote, and the write fails. Before, Glimt wrote over it with what it
    /// had read.
    #[test]
    fn never_writes_over_a_sidecar_changed_after_its_read() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"").unwrap();
        let theirs = "<x:xmpmeta><rdf:RDF><rdf:Description rdf:about=\"\"/></rdf:RDF></x:xmpmeta>";
        for was_there in [false, true] {
            if was_there {
                std::fs::write(sidecar(&file), "<x:xmpmeta/>").unwrap();
            }
            let written = update_sidecar(&file, crate::files::file_io::IfMissing::Create, |old| {
                std::fs::write(sidecar(&file), theirs).unwrap();
                Some(Packet::for_test(&format!("{} ", old.text_for_test())))
            });
            assert!(written.is_err(), "was there: {was_there}");
            assert_eq!(std::fs::read_to_string(sidecar(&file)).unwrap(), theirs);
            std::fs::remove_file(sidecar(&file)).unwrap();
        }
    }

    /// An image renamed with its folder while its keywords waited does not make a folder of the
    /// old name again, with a sidecar of nothing in it.
    #[test]
    fn no_sidecar_for_an_image_gone() {
        let own = crate::support::test_support::temp_dir();
        // Not there yet.
        let dir = own.join("new");
        let file = dir.join("trip").join("a.jpg");
        assert!(write_changed(&file, adding(&["x".into()]), None).is_err());
        assert!(!dir.exists());
    }

    /// In exiftool's layout, with a Description for each namespace, "dc" declared on the second
    /// one is declared again on the first, where the keywords go.
    #[test]
    fn declares_dc_where_it_writes() {
        let exiftool = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF>\
                        <rdf:Description rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\">\
                        </rdf:Description><rdf:Description rdf:about=\"\" \
                        xmlns:dc=\"http://purl.org/dc/elements/1.1/\"></rdf:Description>\
                        </rdf:RDF></x:xmpmeta>";
        let meta = KeywordsAndComment {
            keywords: vec!["x".into()],
            comment: String::new(),
        };
        let written = set_keywords_and_comment(exiftool, exiftool, &meta, false).unwrap();
        let first = &written[..written.find("<dc:subject").unwrap()];
        assert_eq!(first.matches("xmlns:dc=").count(), 1, "{written}");
    }

    /// A keyword of the tree is set on and off. Its name goes among the keywords and its path in
    /// lr:hierarchicalSubject, and the other keywords and paths are kept.
    #[test]
    fn tags_with_the_tree_path() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"").unwrap();
        let paths = |file: &Path| {
            list_items(
                &std::fs::read_to_string(sidecar(file)).unwrap(),
                "lr:hierarchicalSubject",
            )
        };
        tag_file(&file, "Places|Norway|Oslo", true).unwrap();
        tag_file(&file, "Places|Norway|Bergen", true).unwrap();
        assert_eq!(read(&file).keywords, ["Oslo", "Bergen"]);
        assert_eq!(paths(&file), ["Places|Norway|Oslo", "Places|Norway|Bergen"]);
        assert!(
            std::fs::read_to_string(sidecar(&file))
                .unwrap()
                .contains("xmlns:lr=")
        );
        tag_file(&file, "Places|Norway|Oslo", false).unwrap();
        assert_eq!(read(&file).keywords, ["Bergen"]);
        assert_eq!(paths(&file), ["Places|Norway|Bergen"]);
    }

    /// One keyword for two paths that end in it, also in another letter case, is set once. It
    /// is kept while one of the paths is on, and only that path's box is ticked.
    #[test]
    fn keeps_a_keyword_another_path_ends_in() {
        let (mut keywords, mut paths) = (vec!["oslo".to_owned()], Vec::new());
        // When a program that writes keywords only set it, both boxes are ticked.
        assert!(has_tag(&keywords, &paths, "Events|Oslo"));
        set_tag(&mut keywords, &mut paths, "Places|Norway|Oslo", true);
        set_tag(&mut keywords, &mut paths, "Events|Oslo", true);
        assert_eq!(keywords, ["oslo"]);
        set_tag(&mut keywords, &mut paths, "events|oslo", false);
        assert_eq!(
            (&keywords[..], &paths[..]),
            (
                &["oslo".to_owned()][..],
                &["Places|Norway|Oslo".to_owned()][..]
            )
        );
        assert!(has_tag(&keywords, &paths, "Places|Norway|Oslo"));
        assert!(!has_tag(&keywords, &paths, "Events|Oslo"));
        set_tag(&mut keywords, &mut paths, "Places|Norway|Oslo", false);
        assert!(keywords.is_empty() && paths.is_empty());
        assert_eq!(
            KeywordsAndComment::parse_keywords("Oslo, beach, oslo,, beach"),
            ["Oslo", "beach", "oslo"]
        );
    }

    /// Keywords typed in the field get paths of their own, which Immich reads. A keyword taken
    /// away takes its paths along, and a longer path replaces a keyword's own.
    #[test]
    fn writes_a_path_for_every_keyword() {
        let paths = |k: &[&str], p: &[&str]| {
            let k: Vec<String> = k.iter().map(|s| s.to_string()).collect();
            tree_paths_for(&k, p.iter().map(|s| s.to_string()).collect())
        };
        assert_eq!(paths(&["beach", "Oslo"], &[]), ["beach", "Oslo"]);
        assert_eq!(paths(&["beach"], &["Places|Oslo", "beach"]), ["beach"]);
        assert_eq!(paths(&["oslo"], &["Oslo", "Places|Oslo"]), ["Places|Oslo"]);
        let meta = KeywordsAndComment {
            keywords: vec!["beach".into()],
            comment: String::new(),
        };
        let empty = r#"<rdf:Description rdf:about="">"#;
        let xmp = set_keywords_and_comment(empty, empty, &meta, false).unwrap();
        assert_eq!(list_items(&xmp, "lr:hierarchicalSubject"), ["beach"]);
    }

    /// Keywords inside a JPEG that are cleared stay cleared, and are not read from the image
    /// again.
    #[test]
    fn clears_the_image_own_keywords() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("a.jpg");
        let mut base = Vec::new();
        let jpeg = image::ImageFormat::Jpeg;
        let mut out = std::io::Cursor::new(&mut base);
        image::RgbImage::new(4, 2).write_to(&mut out, jpeg).unwrap();
        let own = KeywordsAndComment {
            keywords: vec!["beach".into()],
            comment: String::new(),
        };
        let empty = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF><rdf:Description \
                     rdf:about=\"\"/></rdf:RDF></x:xmpmeta>";
        let packet = set_keywords_and_comment(empty, empty, &own, false).unwrap();
        let mut app1 = b"http://ns.adobe.com/xap/1.0/\0".to_vec();
        app1.extend(packet.as_bytes());
        let mut bytes = vec![0xff, 0xd8, 0xff, 0xe1];
        bytes.extend(((app1.len() + 2) as u16).to_be_bytes());
        bytes.extend(app1);
        bytes.extend(&base[2..]);
        std::fs::write(&file, bytes).unwrap();
        assert_eq!(read(&file), own);
        write_changed(
            &file,
            Some(KeywordChange::between(&own.keywords, &[])),
            Some(String::new()),
        )
        .unwrap();
        assert_eq!(read(&file), KeywordsAndComment::default());
    }

    #[test]
    fn keywords_and_comment_round_trip() {
        let meta = KeywordsAndComment {
            keywords: vec!["beach".into(), "Tom & Ann".into()],
            comment: "Summer <2024>\nsecond line".into(),
        };
        // A darktable sidecar has an attribute-only Description with a rating, which is kept as
        // it is.
        let dt = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF><rdf:Description rdf:about=\"\" \
                  xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmp:Rating=\"3\"/></rdf:RDF></x:xmpmeta>";
        let written = set_keywords_and_comment(dt, dt, &meta, false).unwrap();
        assert!(written.contains("xmp:Rating=\"3\" xmlns:dc="));
        assert_eq!(parse(&written), meta);
        // Written again with other values, they are replaced, not added.
        let other = KeywordsAndComment {
            keywords: vec!["snow".into()],
            comment: String::new(),
        };
        let again = set_keywords_and_comment(&written, &written, &other, false).unwrap();
        assert_eq!(parse(&again), other);
        assert_eq!(again.matches("<dc:subject>").count(), 1);
        assert_eq!(again.matches("xmlns:dc=").count(), 1);
        // With everything removed, the sidecar is as it was, but for the name space.
        let none = set_keywords_and_comment(&again, &again, &KeywordsAndComment::default(), false)
            .unwrap();
        assert_eq!(parse(&none), KeywordsAndComment::default());
        assert!(none.contains("xmp:Rating=\"3\""));
        assert_eq!(
            crate::metadata::xmp_packet::unescape("a&#x41;&#66;&bogus c&amp;"),
            "aAB&bogus c&"
        );
        assert_eq!(
            KeywordsAndComment::parse_keywords(" a, b,,a ,c "),
            ["a", "b", "c"].map(String::from)
        );
    }

    /// The IPTC alt text and extended description are written, read back, replaced and
    /// cleared, and the keywords, comment and other fields are kept.
    #[test]
    fn alt_text_round_trip() {
        let meta = KeywordsAndComment {
            keywords: vec!["beach".into()],
            comment: "Summer".into(),
        };
        let empty = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF><rdf:Description \
                     rdf:about=\"\"/></rdf:RDF></x:xmpmeta>";
        let with_meta = set_keywords_and_comment(empty, empty, &meta, false).unwrap();
        let alt_text = AltText {
            text: "A dog <on> a beach".into(),
            extended_description: "Long & detailed".into(),
        };
        let written = set_alt_text(&with_meta, &both(&alt_text), None, false).unwrap();
        assert_eq!(parse_alt_text(&written), alt_text);
        assert_eq!(parse(&written), meta);
        assert_eq!(written.matches("xmlns:Iptc4xmpCore=").count(), 1);
        let other = AltText {
            text: "A cat".into(),
            extended_description: String::new(),
        };
        let again = set_alt_text(&written, &both(&other), None, false).unwrap();
        assert_eq!(parse_alt_text(&again), other);
        assert_eq!(again.matches("AltTextAccessibility>").count(), 2);
        let none = set_alt_text(&again, &both(&AltText::default()), None, false).unwrap();
        assert_eq!(parse_alt_text(&none), AltText::default());
        assert_eq!(parse(&none), meta);
        // The image's own fields that are cleared are written empty, so they are not read from
        // the image again.
        assert!(
            set_alt_text(&none, &both(&AltText::default()), None, true)
                .unwrap()
                .contains("<rdf:Alt/>")
        );
        // Keywords written after the alt text leave it.
        assert_eq!(
            parse_alt_text(
                &set_keywords_and_comment(
                    &written,
                    &written,
                    &KeywordsAndComment::default(),
                    false
                )
                .unwrap()
            ),
            alt_text
        );
    }

    /// Each keyword writer reads the sidecar once, under its lock. Before, each read the keywords
    /// and then the sidecar again to write it, and a first read that failed on a share while the
    /// second did not wrote the image's keywords over the sidecar's own.
    #[test]
    fn keyword_writers_read_the_sidecar_once() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"").unwrap();
        write_changed(&file, adding(&["x".into()]), None).unwrap();
        let reads = |write: &dyn Fn() -> Result<(), ShownText>| {
            SIDECAR_READS.set(0);
            write().unwrap();
            SIDECAR_READS.get()
        };
        assert_eq!(reads(&|| add_keywords(&file, &["Oslo".into()])), 1);
        assert_eq!(reads(&|| tag_file(&file, "Places|Bergen", true)), 1);
        assert_eq!(reads(&|| add_tags(&file, &["Places|Bergen".into()])), 1);
        let comment = || write_changed(&file, None, Some("Pier".into())).map(drop);
        assert_eq!(reads(&comment), 1);
        assert_eq!(read(&file).keywords, ["x", "Oslo", "Bergen"]);
    }

    /// An edit of one of the alt text's two fields leaves the other as the sidecar has it. Before,
    /// the panel sent both as it had read them, and an extended description that another
    /// window saved meanwhile was cleared by an edit of the alt text.
    #[test]
    fn an_alt_text_edit_keeps_the_other_field_written_meanwhile() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"").unwrap();
        let only = |text: Option<&str>, extended: Option<&str>| AltTextChange {
            text: text.map(String::from),
            extended_description: extended.map(String::from),
        };
        write_alt_text(&file, &only(None, Some("Two children on a pier"))).unwrap();
        write_alt_text(&file, &only(Some("Pier"), None)).unwrap();
        let expected = AltText {
            text: "Pier".into(),
            extended_description: "Two children on a pier".into(),
        };
        assert_eq!(read_all(&file).2, expected);
        write_alt_text(&file, &only(None, Some(""))).unwrap();
        assert_eq!(read_all(&file).2.text, "Pier");
    }

    /// An edit of one alt text field in a sidecar without either field keeps the image's own
    /// other field. Before, only the edited field went into the sidecar, and the panel then read
    /// the whole alt text from it, so the image's extended description read as empty.
    #[test]
    fn an_alt_text_edit_keeps_the_images_other_field() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("a.jpg");
        jpeg_with_xmp(
            &file,
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF><rdf:Description rdf:about=\"\" \
             xmlns:Iptc4xmpCore=\"http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/\">\
             <Iptc4xmpCore:AltTextAccessibility><rdf:Alt><rdf:li xml:lang=\"x-default\">Dog\
             </rdf:li></rdf:Alt></Iptc4xmpCore:AltTextAccessibility>\
             <Iptc4xmpCore:ExtDescrAccessibility><rdf:Alt><rdf:li xml:lang=\"x-default\">A dog \
             on a beach</rdf:li><rdf:li xml:lang=\"de\">Ein Hund</rdf:li></rdf:Alt>\
             </Iptc4xmpCore:ExtDescrAccessibility></rdf:Description></rdf:RDF></x:xmpmeta>",
        );
        let only_text = |text: &str| AltTextChange {
            text: Some(text.into()),
            extended_description: None,
        };
        write_alt_text(&file, &only_text("Brown dog")).unwrap();
        let read = read_all(&file).2;
        assert_eq!(read.text, "Brown dog");
        assert_eq!(read.extended_description, "A dog on a beach");
        let side = std::fs::read_to_string(sidecar(&file)).unwrap();
        assert_eq!(items_with_languages(&side, EXTENDED).len(), 2, "{side}");
        std::fs::remove_file(sidecar(&file)).unwrap();
        write_alt_text(&file, &only_text("")).unwrap();
        let read = read_all(&file).2;
        assert_eq!(read.text, "");
        assert_eq!(read.extended_description, "A dog on a beach");
    }

    /// Every writer of a sidecar keeps each language of the image's comment, alt text and
    /// extended description in the first sidecar it makes, and replaces only the language shown
    /// of the field it edits. A field is checked where the panel reads it: in the sidecar when
    /// the sidecar has it or its sibling, and otherwise in the image. Before, a keyword added to
    /// a photo whose comment had two languages wrote the shown one alone into the new sidecar,
    /// and from then on every program that reads the sidecar first saw only that one.
    #[test]
    fn the_first_sidecar_keeps_every_language_of_the_image() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("a.jpg");
        let two = |tag: &str, shown: &str, other: &str| {
            format!(
                "<{tag}><rdf:Alt><rdf:li xml:lang=\"x-default\">{shown}</rdf:li>\
                 <rdf:li xml:lang=\"de\">{other}</rdf:li></rdf:Alt></{tag}>"
            )
        };
        let packet = format!(
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
             xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description \
             rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
             xmlns:Iptc4xmpCore=\"http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/\">{}{}{}\
             </rdf:Description></rdf:RDF></x:xmpmeta>",
            two("dc:description", "Beach", "Am Strand"),
            two(ALT, "Dog", "Hund"),
            two(EXTENDED, "A dog", "Ein Hund"),
        );
        let oslo = || vec!["Oslo".to_owned()];
        let alt = |text: Option<&str>, extended: Option<&str>| AltTextChange {
            text: text.map(str::to_owned),
            extended_description: extended.map(str::to_owned),
        };
        // Each writer with the field it edits and the text it writes there, if any.
        type Writer = (
            &'static str,
            Option<(&'static str, &'static str)>,
            Box<dyn Fn(&Path) -> Result<(), ShownText>>,
        );
        let writers: Vec<Writer> = vec![
            (
                "add_keywords",
                None,
                Box::new(move |p| add_keywords(p, &oslo())),
            ),
            ("tag_file", None, Box::new(|p| tag_file(p, "Oslo", true))),
            (
                "add_tags",
                None,
                Box::new(|p| add_tags(p, &["Places|Oslo".into()])),
            ),
            (
                "write_changed, keywords",
                None,
                Box::new(move |p| write_changed(p, adding(&oslo()), None).map(drop)),
            ),
            (
                "write_changed, comment",
                Some(("dc:description", "Shore")),
                Box::new(|p| write_changed(p, None, Some("Shore".into())).map(drop)),
            ),
            (
                "write_changed, both",
                Some(("dc:description", "Shore")),
                Box::new(move |p| {
                    write_changed(p, adding(&oslo()), Some("Shore".into())).map(drop)
                }),
            ),
            (
                "write_alt_text, text",
                Some((ALT, "Brown dog")),
                Box::new(move |p| write_alt_text(p, &alt(Some("Brown dog"), None))),
            ),
            (
                "write_alt_text, extended",
                Some((EXTENDED, "A brown dog")),
                Box::new(move |p| write_alt_text(p, &alt(None, Some("A brown dog")))),
            ),
        ];
        let mut lost = Vec::new();
        for (name, edited, write) in writers {
            jpeg_with_xmp(&file, &packet);
            write(&file).unwrap();
            let side = std::fs::read_to_string(sidecar(&file)).unwrap();
            for tag in ["dc:description", ALT, EXTENDED] {
                let read_from = match tag {
                    "dc:description" if has_keywords_or_comment(&side) => &side,
                    ALT | EXTENDED if has_alt_text(&side) => &side,
                    _ => &packet,
                };
                let mut expected = languages(&packet, tag);
                if let Some((_, text)) = edited.filter(|(field, _)| *field == tag) {
                    expected[0].1 = text.into();
                }
                if languages(read_from, tag) != expected {
                    lost.push(format!("{name}: {tag} in\n{side}"));
                }
            }
            std::fs::remove_file(sidecar(&file)).unwrap();
        }
        assert!(lost.is_empty(), "{}", lost.join("\n\n"));
    }

    /// A property written twice, under two prefixes bound to its namespace, is read whole, as
    /// the editors take out both. Glimt 0.83 wrote a `dc:subject` beside a sidecar's
    /// `ns1:subject`, and before, the next keyword edit read only the first and wrote it alone,
    /// so the keywords of the second were lost.
    #[test]
    fn a_property_written_twice_is_read_and_kept_whole() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"").unwrap();
        let bag = |name: &str, item: &str| {
            format!("<{name}><rdf:Bag><rdf:li>{item}</rdf:li></rdf:Bag></{name}>")
        };
        let alt = |name: &str, language: &str, text: &str| {
            format!(
                "<{name}><rdf:Alt><rdf:li xml:lang=\"{language}\">{text}</rdf:li></rdf:Alt>\
                 </{name}>"
            )
        };
        let packet = format!(
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF><rdf:Description rdf:about=\"\" \
             xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
             xmlns:ns1=\"http://purl.org/dc/elements/1.1/\" \
             xmlns:lr=\"http://ns.adobe.com/lightroom/1.0/\" \
             xmlns:ns2=\"http://ns.adobe.com/lightroom/1.0/\" \
             xmlns:Iptc4xmpCore=\"http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/\" \
             xmlns:ns3=\"http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/\">\
             {}{}{}{}{}{}{}{}</rdf:Description></rdf:RDF></x:xmpmeta>",
            bag("dc:subject", "Beach"),
            bag("ns1:subject", "Oslo"),
            alt("dc:description", "x-default", "Pier"),
            alt("ns1:description", "de", "Steg"),
            bag("lr:hierarchicalSubject", "Beach"),
            bag("ns2:hierarchicalSubject", "Places|Oslo"),
            alt("Iptc4xmpCore:AltTextAccessibility", "x-default", "Dog"),
            alt("ns3:AltTextAccessibility", "de", "Hund"),
        );
        std::fs::write(sidecar(&file), &packet).unwrap();
        assert_eq!(read(&file).keywords, ["Beach", "Oslo"]);
        add_keywords(&file, &["Sun".into()]).unwrap();
        let alt_text = AltTextChange {
            text: Some("Brown dog".into()),
            extended_description: None,
        };
        write_alt_text(&file, &alt_text).unwrap();
        let written = std::fs::read_to_string(sidecar(&file)).unwrap();
        assert_eq!(read(&file).keywords, ["Beach", "Oslo", "Sun"], "{written}");
        assert_eq!(read(&file).comment, "Pier");
        let languages = |tag| items_with_languages(&written, tag);
        assert_eq!(languages("dc:description").len(), 2, "{written}");
        assert_eq!(languages(ALT).len(), 2, "{written}");
        assert_eq!(
            tree_paths(&file),
            ["Beach", "Places|Oslo", "Sun"],
            "{written}"
        );
        assert_eq!(written.matches("subject>").count(), 2, "{written}");
        // A property written as an attribute is read too, as the editors take it out too.
        let attribute = "<rdf:Description xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
                         dc:subject=\"Fjord &amp; sea\"/>";
        assert_eq!(parse(attribute).keywords, ["Fjord & sea"]);
        assert!(has_keywords_or_comment(attribute));
    }

    /// A sidecar that binds Dublin Core to another prefix, as a tool that makes up its prefixes
    /// writes it, shows its keywords, and an edit changes that property rather than writing a
    /// second `dc:subject` beside it, which exiv2 refuses. A prefix `dc` bound to another
    /// namespace is not taken for Dublin Core's.
    #[test]
    fn properties_are_found_by_their_namespace() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"").unwrap();
        let packet = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF><rdf:Description \
                      rdf:about=\"\" xmlns:ns1=\"http://purl.org/dc/elements/1.1/\"><ns1:subject>\
                      <rdf:Bag><rdf:li>Oslo</rdf:li></rdf:Bag></ns1:subject></rdf:Description>\
                      </rdf:RDF></x:xmpmeta>";
        std::fs::write(sidecar(&file), packet).unwrap();
        assert_eq!(read(&file).keywords, ["Oslo"]);
        add_keywords(&file, &["Beach".into()]).unwrap();
        write_changed(&file, None, Some("Pier".into())).unwrap();
        let written = std::fs::read_to_string(sidecar(&file)).unwrap();
        assert_eq!(read(&file).keywords, ["Oslo", "Beach"]);
        assert_eq!(read(&file).comment, "Pier");
        assert_eq!(written.matches("subject>").count(), 2, "{written}");
        assert!(!written.contains("dc:"), "{written}");
        let other = "<rdf:Description xmlns:dc=\"urn:other\"><dc:subject>x</dc:subject>\
                     </rdf:Description>";
        let meta = KeywordsAndComment {
            keywords: vec!["Oslo".into()],
            comment: String::new(),
        };
        let written = set_keywords_and_comment(other, other, &meta, false).unwrap();
        assert!(written.contains("<dc:subject>x</dc:subject>"), "{written}");
        assert!(written.contains("<dc1:subject>"), "{written}");
        assert_eq!(parse(&written).keywords, ["Oslo"]);
    }

    /// Keyword tree paths from another program are added to an image in one write. Its own
    /// keyword stays, each name and path is there once, and nothing is written when all are
    /// there.
    #[test]
    fn adds_tags_of_another_program() {
        let dir = crate::support::test_support::temp_dir();
        let photo = dir.join("a.jpg");
        std::fs::write(&photo, b"").unwrap();
        super::write_changed(&photo, adding(&["Mine".into()]), None).unwrap();
        let tags = ["Places|Norway|Oslo".to_owned(), "People|Ann".to_owned()];
        super::add_tags(&photo, &tags).unwrap();
        super::add_tags(&photo, &tags).unwrap();
        let mut keywords = super::read(&photo).keywords;
        keywords.sort();
        assert_eq!(keywords, ["Ann", "Mine", "Oslo"]);
        let mut paths = super::tree_paths(&photo);
        paths.sort();
        assert_eq!(paths, ["Mine", "People|Ann", "Places|Norway|Oslo"]);
    }

    /// Keywords added from several threads at once are not lost.
    #[test]
    fn changes_at_once_are_all_kept() {
        let dir = crate::support::test_support::temp_dir();
        let path = dir.join("a.png");
        image::RgbaImage::new(2, 2).save(&path).unwrap();
        let photo = &path;
        let adds = (0..8).map(|k| {
            move || {
                for n in 0..10 {
                    add_keywords(photo, &[format!("k{k}-{n}")]).unwrap();
                }
            }
        });
        crate::support::threads::at_once(adds, drop);
        assert_eq!(read(&path).keywords.len(), 80);
    }

    /// Keywords and a comment written again replace those a sidecar has in any form: an element
    /// with attributes, an empty element and an attribute. Before, only `<dc:subject>` was
    /// found, and the others stayed beside the new ones, a property twice.
    #[test]
    fn replaces_a_property_in_any_form() {
        let xmp = r#"<rdf:Description rdf:about="" dc:title='t'>
   <dc:subject xmlns:dc="http://purl.org/dc/elements/1.1/"><rdf:Bag><rdf:li>a</rdf:li></rdf:Bag></dc:subject>
   <dc:description/>
   <lr:hierarchicalSubject rdf:parseType="Resource"><rdf:Bag/></lr:hierarchicalSubject>
  </rdf:Description>"#;
        let meta = KeywordsAndComment {
            keywords: vec!["b".into()],
            comment: "c".into(),
        };
        let new = set_keywords_and_comment(xmp, xmp, &meta, false).unwrap();
        for tag in ["<dc:subject", "<dc:description", "<lr:hierarchicalSubject"] {
            assert_eq!(new.matches(tag).count(), 1, "{tag} in {new}");
        }
        assert_eq!(parse(&new), meta);
        assert!(new.contains("dc:title='t'") && !new.contains("\n\n"));
    }

    /// An empty `<dc:subject/>` or `<dc:description/>` ends where it stands. Before, the
    /// readers looked for its end tag, read the items of the lists after it as keywords and
    /// comment, and a keyword edit wrote them into the sidecar.
    #[test]
    fn an_empty_element_holds_nothing() {
        let xmp = r#"<rdf:Description rdf:about="">
   <dc:subject/>
   <dc:description/>
   <lr:hierarchicalSubject><rdf:Bag><rdf:li>Places|Oslo</rdf:li></rdf:Bag></lr:hierarchicalSubject>
  </rdf:Description>"#;
        assert_eq!(parse(xmp), KeywordsAndComment::default());
        let meta = KeywordsAndComment {
            keywords: vec!["Beach".into()],
            comment: String::new(),
        };
        let new = set_keywords(xmp, xmp, &meta, false).unwrap();
        assert_eq!(parse(&new), meta, "{new}");
    }

    #[test]
    fn keeps_what_other_programs_wrote() {
        let k = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // Lightroom's levels above a keyword are in its path, also when 0.21.0 wrote one bare.
        let lr = k(&["Places", "Norway", "Oslo"]);
        assert_eq!(
            tree_paths_for(&lr, k(&["Places|Norway|Oslo"])),
            ["Places|Norway|Oslo"]
        );
        assert_eq!(
            tree_paths_for(&lr, k(&["Places|Norway|Oslo", "Norway"])),
            ["Places|Norway|Oslo"]
        );
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"").unwrap();
        std::fs::write(
            sidecar(&file),
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF><rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/">
   <dc:subject><rdf:Bag><rdf:li>Rose</rdf:li><rdf:li>rose</rdf:li></rdf:Bag></dc:subject>
   <dc:description><rdf:Alt><rdf:li xml:lang="x-default">Hello</rdf:li><rdf:li xml:lang="de">Hallo</rdf:li></rdf:Alt></dc:description>
  </rdf:Description></rdf:RDF></x:xmpmeta>"#,
        )
        .unwrap();
        // The person and the flower stay two, and a tag and an added keyword leave both
        // comments.
        assert_eq!(read(&file).keywords, ["Rose", "rose"]);
        tag_file(&file, "Places|Oslo", true).unwrap();
        add_keywords(&file, &k(&["ROSE"])).unwrap();
        let x = std::fs::read_to_string(sidecar(&file)).unwrap();
        assert_eq!(read(&file).keywords, ["Rose", "rose", "Oslo"]);
        assert!(x.contains(">Hello<") && x.contains(">Hallo<"), "{x}");
    }

    /// Saving an edited comment keeps keywords set in the background since it was read, and the
    /// tree paths inside an image count as the keywords there do.
    #[test]
    fn edits_keep_what_others_set() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"").unwrap();
        write_changed(&file, adding(&["a".into()]), None).unwrap();
        tag_file(&file, "b", true).unwrap();
        let meta = write_changed(&file, None, Some("c".into())).unwrap();
        assert_eq!(
            (meta.keywords, meta.comment),
            (vec!["a".into(), "b".into()], "c".into())
        );
        // A JPEG exported with its paths inside has them count until a sidecar has its own.
        let jpeg = dir.join("b.jpg");
        let mut base = Vec::new();
        let mut out = std::io::Cursor::new(&mut base);
        image::RgbImage::new(4, 2)
            .write_to(&mut out, image::ImageFormat::Jpeg)
            .unwrap();
        let packet = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF><rdf:Description rdf:about=\"\" \
             xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:lr=\"http://ns.adobe.com/lightroom/1.0/\">\
             <dc:subject><rdf:Bag><rdf:li>Oslo</rdf:li></rdf:Bag></dc:subject>\
             <lr:hierarchicalSubject><rdf:Bag><rdf:li>Places|Oslo</rdf:li></rdf:Bag></lr:hierarchicalSubject>\
             </rdf:Description></rdf:RDF></x:xmpmeta>";
        let mut app1 = b"http://ns.adobe.com/xap/1.0/\0".to_vec();
        app1.extend(packet.as_bytes());
        let mut bytes = vec![0xff, 0xd8, 0xff, 0xe1];
        bytes.extend(((app1.len() + 2) as u16).to_be_bytes());
        bytes.extend(app1);
        bytes.extend(&base[2..]);
        std::fs::write(&jpeg, bytes).unwrap();
        assert_eq!(tree_paths(&jpeg), ["Places|Oslo"]);
        tag_file(&jpeg, "Events|Party", true).unwrap();
        assert_eq!(tree_paths(&jpeg), ["Places|Oslo", "Events|Party"]);
    }

    #[test]
    fn sidecar_follows_the_file() {
        let dir = crate::support::test_support::temp_dir();
        let (a, b, c) = (dir.join("a.png"), dir.join("b.png"), dir.join("c.png"));
        image::RgbaImage::new(2, 2).save(&a).unwrap();
        assert_eq!(read(&a), KeywordsAndComment::default());
        let meta = KeywordsAndComment {
            keywords: vec!["x".into()],
            comment: "y".into(),
        };
        write_changed(&a, adding(&meta.keywords), Some(meta.comment.clone())).unwrap();
        assert_eq!(read(&a), meta);
        std::fs::rename(&a, &b).unwrap();
        follow(
            &a,
            &b,
            super::Transfer::Move,
            &Default::default(),
            &mut Default::default(),
        )
        .unwrap();
        assert_eq!(read(&b), meta);
        std::fs::copy(&b, &c).unwrap();
        follow(
            &b,
            &c,
            super::Transfer::Copy,
            &Default::default(),
            &mut Default::default(),
        )
        .unwrap();
        assert_eq!(read(&c), meta);
        // A sidecar at the target belongs to another file, so it is kept, not replaced.
        image::RgbaImage::new(2, 2).save(&a).unwrap();
        let other = KeywordsAndComment {
            keywords: vec!["other".into()],
            comment: String::new(),
        };
        write_changed(&a, adding(&other.keywords), Some(other.comment.clone())).unwrap();
        assert!(
            follow(
                &b,
                &a,
                super::Transfer::Copy,
                &Default::default(),
                &mut Default::default()
            )
            .is_err()
        );
        assert_eq!(read(&a), other);
    }

    /// Lightroom's `IMG_1.xmp` belongs to the RAW file `IMG_1.CR2`, also with an `IMG_1.JPG`
    /// beside it, but to neither of two RAW files of that name, nor to a DNG or a JPEG.
    #[test]
    fn adobe_sidecars_belong_to_their_raw_file_alone() {
        let dir = crate::support::test_support::temp_dir();
        let p = |name: &str| dir.join(name);
        let moving = |found: Vec<(FoundSidecar, PathBuf)>| -> Vec<(PathBuf, PathBuf)> {
            found
                .into_iter()
                .map(|(side, to)| (side.into_path(), to))
                .collect()
        };
        let ours = std::collections::HashSet::new();
        for name in ["IMG_1.CR2", "IMG_1.JPG", "IMG_1.xmp", "IMG_1.CR2.xmp"] {
            std::fs::write(p(name), name).unwrap();
        }
        assert_eq!(
            moving(sidecars_moving_with(
                &p("IMG_1.CR2"),
                &p("IMG_2.CR2"),
                &ours,
                &mut Default::default()
            )),
            [
                (p("IMG_1.CR2.xmp"), p("IMG_2.CR2.xmp")),
                (p("IMG_1.xmp"), p("IMG_2.xmp"))
            ]
        );
        assert!(sidecars_of(&[p("IMG_1.JPG")]).is_empty());
        std::fs::write(p("IMG_1.NEF"), "").unwrap();
        assert_eq!(sidecars_of(&[p("IMG_1.CR2")]), [p("IMG_1.CR2.xmp")]);
        for name in ["IMG_1.NEF", "IMG_1.CR2"] {
            std::fs::remove_file(p(name)).unwrap();
        }
        std::fs::write(p("IMG_1.dng"), "").unwrap();
        assert!(sidecars_of(&[p("IMG_1.dng")]).is_empty());
        // A file gone (a delete, a move) still takes it, as nothing else of its name is RAW.
        assert_eq!(
            sidecars_of(&[p("IMG_1.CR2")]),
            [p("IMG_1.CR2.xmp"), p("IMG_1.xmp")]
        );
        // `IMG_3.XMP` is Adobe's too and keeps its case, and a RAW file of the stem in mixed
        // case (`IMG_4.Nef`) is another RAW file.
        for name in [
            "IMG_3.CR2",
            "IMG_3.XMP",
            "IMG_4.CR2",
            "IMG_4.Nef",
            "IMG_4.xmp",
        ] {
            std::fs::write(p(name), name).unwrap();
        }
        assert_eq!(
            moving(sidecars_moving_with(
                &p("IMG_3.CR2"),
                &p("IMG_5.CR2"),
                &ours,
                &mut Default::default()
            )),
            [(p("IMG_3.XMP"), p("IMG_5.XMP"))]
        );
        assert!(sidecars_of(&[p("IMG_4.CR2")]).is_empty());
        // A RAW file that an operation brings to the stem counts as another one.
        let mut arriving = AdobeNames::arriving([p("IMG_3.NEF"), p("IMG_3.CR2")]);
        assert!(adobe_sidecars_of(&p("IMG_3.CR2"), &ours, &mut arriving).is_empty());
    }

    /// A sidecar that is a link is not read, because a downloaded folder could point it at
    /// another file of the user's. Neither the search nor the panel reads through it.
    #[test]
    fn a_linked_sidecar_is_not_read() {
        let dir = crate::support::test_support::temp_dir();
        let (other, a) = (dir.join("other.png"), dir.join("a.png"));
        image::RgbaImage::new(2, 2).save(&other).unwrap();
        image::RgbaImage::new(2, 2).save(&a).unwrap();
        write_changed(&other, adding(&["secret".into()]), None).unwrap();
        std::os::unix::fs::symlink(sidecar(&other), sidecar(&a)).unwrap();
        assert!(read(&a).keywords.is_empty(), "read through the link");
        assert!(
            read_all(&a).0.keywords.is_empty(),
            "the panel read through the link"
        );
    }

    /// A sidecar that is a link (a downloaded folder pointing IMG.jpg.xmp at a private key) is
    /// not copied through, so a copy and a crop get none. Moved, the link goes as itself.
    #[test]
    fn a_linked_sidecar_is_not_copied_through() {
        let dir = crate::support::test_support::temp_dir();
        let (secret, a, b, c) = (
            dir.join("key"),
            dir.join("a.png"),
            dir.join("b.png"),
            dir.join("c.png"),
        );
        std::fs::write(&secret, "PRIVATE KEY").unwrap();
        image::RgbaImage::new(2, 2).save(&a).unwrap();
        std::os::unix::fs::symlink(&secret, sidecar(&a)).unwrap();
        std::fs::copy(&a, &b).unwrap();
        follow(
            &a,
            &b,
            super::Transfer::Copy,
            &Default::default(),
            &mut Default::default(),
        )
        .unwrap();
        assert!(
            std::fs::symlink_metadata(sidecar(&b)).is_err(),
            "copied through the link"
        );
        let read = super::own_sidecar(&a).unwrap();
        let copy = crate::images::save::MadeCopy::in_a_test(b"x".to_vec(), read);
        crate::images::save::save_copy_with_sidecar(&copy, &c, None).unwrap();
        assert!(
            std::fs::symlink_metadata(sidecar(&c)).is_err(),
            "landed through the link"
        );
        std::fs::rename(&a, b.with_file_name("d.png")).unwrap();
        follow(
            &a,
            &dir.join("d.png"),
            super::Transfer::Move,
            &Default::default(),
            &mut Default::default(),
        )
        .unwrap();
        let moved = crate::files::file_io::is_link(&sidecar(&dir.join("d.png")));
        assert!(moved.unwrap(), "moved as itself");
        assert_eq!(std::fs::read_to_string(&secret).unwrap(), "PRIVATE KEY");
    }

    /// A sidecar that is a link, whose move may have been done (a share that linked it at its
    /// new name and lost the answer of the unlink), is not counted as left at its old name, and
    /// its caller settles where it is, as for any other sidecar. Before, it counted as left
    /// behind, also when it was only at its new name (#282).
    #[test]
    fn a_linked_sidecar_whose_move_may_have_been_done_is_not_left_behind() {
        let dir = crate::support::test_support::temp_dir();
        std::fs::create_dir_all(dir.join("to")).unwrap();
        let (a, moved) = (dir.join("a.png"), dir.join("to/a.png"));
        std::fs::write(dir.join("key"), "key").unwrap();
        std::fs::write(&moved, "a").unwrap();
        std::os::unix::fs::symlink(dir.join("key"), sidecar(&a)).unwrap();
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.cannot_rename_in_one_step();
        share.unlink_fails(&sidecar(&a), libc::EIO);
        let followed = follow(
            &a,
            &moved,
            super::Transfer::Move,
            &Default::default(),
            &mut Default::default(),
        );
        drop(share);
        let Err(not_followed) = followed else {
            panic!("counted as left behind");
        };
        assert_eq!(not_followed.failed.len(), 1);
        assert_eq!(not_followed.failed[0].0, sidecar(&a));
        assert!(not_followed.left_behind.is_empty());
    }

    /// A link swapped in at a sidecar's name, again and again while it is read, is never read
    /// through. The old look at the name and the read after it were two steps, so a link put
    /// there between them showed another file of the user's as the photo's keywords.
    #[test]
    fn a_link_swapped_in_is_not_read_through() {
        let dir = crate::support::test_support::temp_dir();
        let (secret, photo) = (dir.join("key"), dir.join("a.jpg"));
        let (file, link) = (dir.join("file"), dir.join("link"));
        std::fs::write(&secret, "PRIVATE KEY").unwrap();
        let stop = std::sync::atomic::AtomicBool::new(false);
        let swap = || {
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                std::fs::write(&file, "own").unwrap();
                std::fs::rename(&file, sidecar(&photo)).unwrap();
                std::os::unix::fs::symlink(&secret, &link).unwrap();
                std::fs::rename(&link, sidecar(&photo)).unwrap();
            }
            false
        };
        let read = || {
            let start = std::time::Instant::now();
            let mut found = false;
            while !found && start.elapsed() < std::time::Duration::from_secs(2) {
                found = own_sidecar(&photo)
                    .unwrap()
                    .is_some_and(|b| b == b"PRIVATE KEY");
            }
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            found
        };
        type Work<'a> = Box<dyn FnOnce() -> bool + Send + 'a>;
        let mut read_through = false;
        let works: [Work; 2] = [Box::new(swap), Box::new(read)];
        crate::support::threads::at_once(works, |found| read_through |= found);
        assert!(!read_through, "read through a link swapped in");
    }

    /// Sidecars broken in thousands of ways are read and written to without a panic.
    #[test]
    fn survives_broken_sidecars() {
        let meta = KeywordsAndComment {
            keywords: vec!["beach".into(), "Tom & Ann".into()],
            comment: "Summer".into(),
        };
        let empty = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF><rdf:Description \
                     rdf:about=\"\"/></rdf:RDF></x:xmpmeta>";
        let alt_text = AltText {
            text: "A dog".into(),
            extended_description: "On a beach".into(),
        };
        let seed = set_alt_text(
            &set_keywords_and_comment(empty, empty, &meta, false).unwrap(),
            &both(&alt_text),
            None,
            false,
        )
        .unwrap();
        for bytes in crate::support::test_support::broken(seed.as_bytes()) {
            let xmp = String::from_utf8_lossy(&bytes);
            parse(&xmp);
            set_keywords_and_comment(&xmp, &xmp, &meta, true);
            set_keywords_and_comment(&xmp, &xmp, &KeywordsAndComment::default(), false);
            parse_alt_text(&xmp);
            set_alt_text(&xmp, &both(&AltText::default()), None, true);
            let only_text = AltTextChange {
                text: Some("A cat".into()),
                extended_description: None,
            };
            set_alt_text(empty, &only_text, Some(&xmp), false);
            set_keywords(&xmp, &xmp, &meta, true);
        }
    }

    /// Copy for Sharing reads a packet's properties, written as attributes or as elements, past
    /// a comment, with their namespaces, and writes a packet of them that reads back the same.
    #[test]
    fn reads_and_writes_properties() {
        let xmp = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF><rdf:Description \
                   rdf:about=\"\" xml:lang=\"en\" xmlns:tiff=\"http://ns.adobe.com/tiff/1.0/\" \
                   xmlns:dc='http://purl.org/dc/elements/1.1/' tiff:Make=\"Canon\">\
                   <!-- <dc:title>x</dc:title> --><dc:subject><rdf:Bag><rdf:li>a</rdf:li>\
                   </rdf:Bag></dc:subject><dc:rights/></rdf:Description></rdf:RDF></x:xmpmeta>";
        let read = properties(xmp);
        let names: Vec<&str> = read.list.iter().map(|(n, ..)| n.as_str()).collect();
        assert_eq!(names, ["tiff:Make", "dc:subject", "dc:rights"]);
        assert!(
            read.list[0]
                .2
                .iter()
                .any(|(p, u)| p == "dc" && u.contains("purl"))
        );
        let written = String::from_utf8(super::packet(&read).into_bytes()).unwrap();
        let again = properties(&written);
        let elements = |p: &super::Properties| -> Vec<(String, String)> {
            (p.list.iter())
                .map(|(n, e, _)| (n.clone(), e.clone()))
                .collect()
        };
        assert_eq!(elements(&again), elements(&read));
        assert!(written.contains("xmlns:tiff=") && !written.contains("xml:lang"));
    }

    /// A property is named by its namespace, not by the prefix the packet gave it, so Exif's GPS
    /// under "ns1:" is "exif:" and the old "xap:" is "xmp:".
    #[test]
    fn names_properties_by_their_namespace() {
        let xmp = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF><rdf:Description \
                   rdf:about=\"\" xmlns:ns1=\"http://ns.adobe.com/exif/1.0/\" \
                   xmlns:xap=\"http://ns.adobe.com/xap/1.0/\" xmlns:my=\"urn:my\" \
                   ns1:GPSLatitude=\"59,55N\" my:Thing=\"x\"><xap:CreateDate>2023\
                   </xap:CreateDate></rdf:Description></rdf:RDF></x:xmpmeta>";
        let read = properties(xmp);
        let names: Vec<&str> = read.list.iter().map(|(n, ..)| n.as_str()).collect();
        assert_eq!(names, ["exif:GPSLatitude", "my:Thing", "xmp:CreateDate"]);
        let written = String::from_utf8(super::packet(&read).into_bytes()).unwrap();
        assert!(written.contains("xmlns:ns1=\"http://ns.adobe.com/exif/1.0/\""));
        assert!(written.contains("<ns1:GPSLatitude>59,55N</ns1:GPSLatitude>"));
    }

    /// A known prefix bound to another namespace, or to none, names its property by that
    /// namespace, so Copy for Sharing does not take it for the known one and leaves it out with
    /// any group.
    #[test]
    fn a_known_prefix_of_another_namespace_is_not_known() {
        let xmp = "<rdf:Description rdf:about=\"\" xmlns:aux=\"http://example.com/x\" \
                   xmlns:exif=\"urn:other\" aux:SerialNumber=\"1\" exif:Make=\"x\" \
                   tiff:Model=\"y\"/>";
        let read = properties(xmp);
        let names: Vec<&str> = read.list.iter().map(|(n, ..)| n.as_str()).collect();
        assert_eq!(
            names,
            [
                "{http://example.com/x}SerialNumber",
                "{urn:other}Make",
                "{}Model"
            ]
        );
        for name in names {
            let groups = crate::images::shared_copy::Group::groups_of(name);
            assert_eq!(groups.len(), crate::images::shared_copy::Group::ALL.len());
        }
    }

    /// digiKam 4's keyword list, in the namespace that version wrote, is named as digiKam's, so
    /// Copy for Sharing leaves it out with Keywords only and keeps it with Place.
    #[test]
    fn digikam_4s_namespace_is_known() {
        let xmp = "<rdf:Description rdf:about=\"\" xmlns:digiKam=\"http://www.digikam.org/\">\
                   <digiKam:TagsList><rdf:Seq><rdf:li>Adrien</rdf:li></rdf:Seq>\
                   </digiKam:TagsList></rdf:Description>";
        let read = properties(xmp);
        assert_eq!(read.list[0].0, "digiKam:TagsList");
        let groups = crate::images::shared_copy::Group::groups_of(&read.list[0].0);
        assert_eq!(groups, [crate::images::shared_copy::Group::Keywords]);
    }

    /// A namespace declared with spaces around its "=", as XML allows, is read, so the
    /// orientation and an HDR gain map's properties keep the names a copy for sharing always
    /// keeps them by, and the copy's packet declares their namespaces.
    #[test]
    fn reads_a_namespace_with_spaces_around_its_equals_sign() {
        let xmp = "<rdf:Description rdf:about=\"\" \
                   xmlns:tiff = \"http://ns.adobe.com/tiff/1.0/\"\n\
                   xmlns:hdrgm\t=\t'http://ns.adobe.com/hdr-gain-map/1.0/' \
                   xmlns:Container =\"http://ns.google.com/photos/1.0/container/\" \
                   tiff:Orientation=\"6\" hdrgm:Version=\"1.0\"><Container:Directory/>\
                   </rdf:Description>";
        let read = properties(xmp);
        let names: Vec<&str> = read.list.iter().map(|(n, ..)| n.as_str()).collect();
        assert_eq!(
            names,
            ["tiff:Orientation", "hdrgm:Version", "Container:Directory"]
        );
        let written = String::from_utf8(super::packet(&read).into_bytes()).unwrap();
        assert!(written.contains("xmlns:tiff=\"http://ns.adobe.com/tiff/1.0/\""));
    }

    /// A prefix is read as it is bound where the property is written. A second Description that
    /// binds dc to DCMI's terms keeps its subject out of the keywords, and an edit leaves it
    /// there. A third that binds dc to nothing has its dc:subject read as written. A copy for
    /// sharing names each by its own namespace and writes it under that one. Before, every
    /// prefix was read as the first declaration of the packet binds it.
    /// Risk: a property of another namespace is read, edited or shared as keywords.
    #[test]
    fn a_prefix_is_read_as_its_own_description_binds_it() {
        const DC: &str = "http://purl.org/dc/elements/1.1/";
        const TERMS: &str = "http://purl.org/dc/terms/";
        let xmp = format!(
            "<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF>\
             <rdf:Description xmlns:dc='{DC}'><dc:subject><rdf:Bag><rdf:li>Beach</rdf:li>\
             </rdf:Bag></dc:subject></rdf:Description>\
             <rdf:Description xmlns:dc='{TERMS}'><dc:subject>Geography</dc:subject>\
             </rdf:Description></rdf:RDF></x:xmpmeta>"
        );
        assert_eq!(parse(&xmp).keywords, ["Beach"]);
        let meta = KeywordsAndComment {
            keywords: vec!["Sea".into()],
            comment: String::new(),
        };
        let edited = set_keywords_and_comment(&xmp, &xmp, &meta, false).unwrap();
        assert_eq!(parse(&edited).keywords, ["Sea"]);
        assert!(
            edited.contains("<dc:subject>Geography</dc:subject>"),
            "{edited}"
        );
        let read = properties(&xmp);
        let names: Vec<&str> = read.list.iter().map(|(n, ..)| n.as_str()).collect();
        assert_eq!(names, ["dc:subject", "{http://purl.org/dc/terms/}subject"]);
        let copy = String::from_utf8(packet(&read).into_bytes()).unwrap();
        let terms = copy.find(TERMS).unwrap();
        assert!(copy.find("Geography").unwrap() > terms, "{copy}");
        assert!(
            copy[terms..].find(DC).is_none() && copy.find(DC) < Some(terms),
            "{copy}"
        );
        // A dc:subject whose prefix its Description binds to nothing is read as written.
        let unbound = xmp.replace(&format!(" xmlns:dc='{DC}'"), "");
        let unbound = unbound.replace(TERMS, "urn:other");
        assert_eq!(parse(&unbound).keywords, ["Beach"]);
    }

    /// The writers declare a prefix by the namespaces in force in the first Description: those
    /// of the elements around it, not those of an element that ended before it.
    /// Risk: a writer declares a prefix by a namespace that is no longer in force.
    #[test]
    fn a_writer_reads_only_the_declarations_around_the_description() {
        let xmp = "<x:xmpmeta xmlns:x='adobe:ns:meta/'><x:other xmlns:dc='urn:other'/>\
                   <rdf:RDF><rdf:Description rdf:about=''/></rdf:RDF></x:xmpmeta>";
        let meta = KeywordsAndComment {
            keywords: vec!["Sea".into()],
            comment: String::new(),
        };
        let written = set_keywords_and_comment(xmp, xmp, &meta, false).unwrap();
        assert!(written.contains("<dc:subject>"), "{written}");
        assert_eq!(parse(&written).keywords, ["Sea"]);
    }

    /// A name made from a namespace holds no control character, so it cannot add a line, and
    /// with it a word, to Copy for Sharing's saved choice.
    #[test]
    fn a_property_name_holds_no_control_character() {
        let xmp = "<rdf:Description xmlns:aux=\"u\nkeep:GPSLatitude\n\" aux:A=\"1\"/>";
        let read = properties(xmp);
        let names: Vec<&str> = read.list.iter().map(|(n, ..)| n.as_str()).collect();
        assert_eq!(names.len(), 1);
        assert!(!names[0].chars().any(char::is_control), "{names:?}");
    }

    /// A GPS field inside a kept keyword list is known by its namespace, not by its prefix's
    /// text: also in a default namespace, and with the prefix dc bound to Exif's namespace
    /// inside the list, while the packet binds dc to Dublin Core.
    #[test]
    fn a_name_inside_a_property_is_read_by_its_namespace() {
        let namespaces = [
            ("dc", "http://purl.org/dc/elements/1.1/"),
            ("rdf", "http://www.w3.org/1999/02/22-rdf-syntax-ns#"),
        ]
        .map(|(p, u)| (p.to_owned(), u.to_owned()));
        let keeps = |name: &str| name != "exif:GPSLatitude";
        for inside in [
            "<GPSLatitude xmlns=\"http://ns.adobe.com/exif/1.0/\">59N</GPSLatitude>",
            "<rdf:Description xmlns:dc=\"http://ns.adobe.com/exif/1.0/\" dc:GPSLatitude=\"59N\"/>",
        ] {
            let element = format!(
                "<dc:subject><rdf:Bag><rdf:li>Oslo</rdf:li><rdf:li>{inside}</rdf:li>\
                 </rdf:Bag></dc:subject>"
            );
            let kept =
                crate::metadata::xmp_packet::with_own_value_only(&element, &namespaces, &keeps);
            assert!(!kept.contains("59N"), "{kept}");
            assert!(kept.contains("<rdf:li>Oslo</rdf:li>"), "{kept}");
            assert!(kept.ends_with("</dc:subject>"), "{kept}");
        }
    }

    /// A property whose value does not read as balanced XML is left out whole, so the copy's
    /// packet stays XML, and a CDATA section with a quote is kept as the text it is.
    #[test]
    fn a_property_that_is_not_balanced_is_left_out_whole() {
        let namespaces = [
            ("dc", "http://purl.org/dc/elements/1.1/"),
            ("exif", "http://ns.adobe.com/exif/1.0/"),
            ("rdf", "http://www.w3.org/1999/02/22-rdf-syntax-ns#"),
        ]
        .map(|(p, u)| (p.to_owned(), u.to_owned()));
        let keeps = |name: &str| name != "exif:GPSLatitude";
        for broken in [
            "<dc:subject><rdf:Bag><rdf:li><exif:GPSLatitude>59N</rdf:li></rdf:Bag></dc:subject>",
            "<dc:subject><rdf:Bag><rdf:li>Oslo</rdf:Bag></dc:subject>",
            "<dc:subject><rdf:Bag><rdf:li>Oslo</rdf:li><!-- not closed",
            "<dc:subject><rdf:Bag><rdf:li xml:lang='x",
        ] {
            assert_eq!(
                crate::metadata::xmp_packet::with_own_value_only(broken, &namespaces, &keeps),
                ""
            );
        }
        let cdata = "<dc:description><rdf:Alt><rdf:li xml:lang=\"x-default\">\
                     <![CDATA[It's <b>bold</b>]]></rdf:li></rdf:Alt></dc:description>";
        assert_eq!(
            crate::metadata::xmp_packet::with_own_value_only(cdata, &namespaces, &keeps),
            cdata
        );
    }

    /// A packet whose text puts a letter of two bytes across the 1 KB after a namespace is read
    /// without a panic, also with the cut one byte later.
    #[test]
    fn reads_a_namespace_before_long_text() {
        for pad in ["", "a"] {
            let xmp = format!(
                "<rdf:Description xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\
                 <dc:title>{pad}{}</dc:title></rdf:Description>",
                "ø".repeat(700)
            );
            let read = properties(&xmp);
            assert_eq!(read.list.len(), 1, "{pad:?}");
        }
    }

    /// The embedded packet and the sidecar may bind one prefix to two namespaces. Each property
    /// is written with the namespace of the packet it came from.
    #[test]
    fn keeps_each_packets_own_namespaces() {
        let packet = |uri: &str, name: &str| {
            format!("<rdf:Description rdf:about=\"\" xmlns:my=\"{uri}\" my:{name}=\"x\"/>")
        };
        let mut merged = properties(&packet("urn:a", "One"));
        merged.add_over(properties(&packet("urn:b", "Two")));
        let written = String::from_utf8(super::packet(&merged).into_bytes()).unwrap();
        let declares = |name: &str, uri: &str| {
            (written.split("<rdf:Description"))
                .find(|d| d.contains(&format!("<my:{name}>")))
                .is_some_and(|d| d.contains(&format!("xmlns:my=\"{uri}\"")))
        };
        assert!(
            declares("One", "urn:a") && declares("Two", "urn:b"),
            "{written}"
        );
    }

    /// Keyword tree paths are trimmed around each level, sorted and kept once.
    #[test]
    fn cleans_keyword_paths() {
        let paths = [
            " places | Norway|Oslo ",
            "Animals",
            "",
            "Places||x|",
            "Animals",
        ];
        let got = super::keyword_paths(paths.into_iter());
        assert_eq!(got, ["Animals", "places|Norway|Oslo", "Places|x"]);
    }

    /// The keyword tree changed by one window keeps what another added. Removing a level takes
    /// the levels below it.
    #[test]
    fn changes_the_keyword_tree_alone() {
        let on_disk = [
            "Animals".to_string(),
            "Places|Oslo".into(),
            "People|Kari".into(),
        ];
        let added = super::keyword_tree_changed(&on_disk, vec!["Places|Bergen".into()], None);
        assert_eq!(
            added,
            ["Animals", "People|Kari", "Places|Bergen", "Places|Oslo"]
        );
        let removed = super::keyword_tree_changed(&added, Vec::new(), Some("Places".into()));
        assert_eq!(removed, ["Animals", "People|Kari"]);
    }

    /// A line of the keyword tree file that is not UTF-8 keeps its bytes when the tree is
    /// changed, and the other lines still show. Before, it became U+FFFD at the next change,
    /// and at the start the whole tree showed empty.
    #[test]
    fn the_keyword_tree_file_keeps_bytes_that_are_not_utf8() {
        let file = b"Places|Oslo\nCaf\xe9\nAnimals\n";
        assert_eq!(super::keyword_tree_of(file), ["Animals", "Places|Oslo"]);
        let (written, tree) = super::keyword_tree_file_changed(file, vec!["People".into()], None);
        assert_eq!(tree, ["Animals", "People", "Places|Oslo"]);
        assert_eq!(written, b"Animals\nPeople\nPlaces|Oslo\nCaf\xe9\n");
    }

    /// A keyword with a line break is not put into the keyword tree, whose file would hold it
    /// as two lines and so as two paths.
    #[test]
    fn a_keyword_with_a_line_break_stays_out_of_the_tree() {
        let added = vec!["Places|Os\nlo".into(), "Animals".into()];
        let (written, tree) = super::keyword_tree_file_changed(b"", added, None);
        assert_eq!(tree, ["Animals"]);
        assert_eq!(written, b"Animals\n");
    }

    /// A sidecar whose look fails (a share that dropped for a moment) is not written, because it
    /// may be a link to another file of the user's. Before, a failed look counted as no link, and
    /// the keywords went into whatever was there.
    #[test]
    fn a_sidecar_that_cannot_be_looked_at_is_not_written() {
        let dir = crate::support::test_support::temp_dir();
        let photo = dir.join("a.jpg");
        std::fs::write(&photo, "a").unwrap();
        let side = super::sidecar(&photo);
        let share = crate::support::test_support::SimulatedShare::over(&dir);
        share.fails(&side, libc::EIO);
        let written = super::add_tags(&photo, &["Oslo".into()]);
        drop(share);
        assert!(written.is_err());
        assert!(!side.exists());
    }

    /// Returns a grey TIFF of one pixel whose XMP (tag 700) claims `claimed` bytes, followed by
    /// `xmp`. The image crate reads no XMP of more than a 32nd of one pixel's byte.
    fn tiff_of_one_pixel(xmp: &[u8], claimed: u32) -> Vec<u8> {
        let entry = |tag: u16, kind: u16, count: u32, value: u32| {
            [
                &tag.to_le_bytes()[..],
                &kind.to_le_bytes(),
                &count.to_le_bytes(),
                &value.to_le_bytes(),
            ]
            .concat()
        };
        let mut tiff = b"II*\0\x08\0\0\0\x0a\0".to_vec();
        for (tag, value) in [(256, 1), (257, 1), (258, 8), (259, 1), (262, 1)] {
            tiff.extend(entry(tag, 3, 1, value));
        }
        // IFD0 ends at 134, where the pixel is, and the XMP follows it.
        tiff.extend(entry(273, 4, 1, 134));
        tiff.extend(entry(277, 3, 1, 1));
        tiff.extend(entry(278, 3, 1, 1));
        tiff.extend(entry(279, 4, 1, 1));
        tiff.extend(entry(700, 1, claimed, 135));
        tiff.extend([0; 4 + 1]);
        tiff.extend(xmp);
        tiff
    }

    /// The panel and the search show the keywords of a TIFF or a DNG whose XMP is long for its
    /// first image's pixels, as a DNG's small preview makes it. Before, the image crate's
    /// read refused such an XMP, and the panel showed no keywords.
    #[test]
    fn a_tiffs_xmp_long_for_its_pixels_is_shown() {
        let dir = crate::support::test_support::temp_dir();
        let xmp = b"<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'><rdf:Description rdf:about='' xmlns:dc='http://purl.org/dc/elements/1.1/'><dc:subject><rdf:Bag><rdf:li>KeptWord</rdf:li></rdf:Bag></dc:subject></rdf:Description></rdf:RDF></x:xmpmeta>";
        let tiff = tiff_of_one_pixel(xmp, xmp.len() as u32);
        let mut shown = Vec::new();
        for name in ["a.tif", "a.dng"] {
            let path = dir.join(name);
            std::fs::write(&path, &tiff).unwrap();
            shown.push(
                super::embedded(&path).is_some_and(|x| x.text_for_test().contains("KeptWord")),
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(shown, [true, true]);
    }

    /// A TIFF's XMP is counted in the decodes' budget, and a count that claims more than the
    /// file holds is refused before anything is allocated. Before, a file of 1 KB that claimed
    /// 511 MB made the tiff crate zero-fill them outside the budget before its read failed.
    #[test]
    fn a_tiffs_xmp_is_counted_and_a_count_past_its_file_refused() {
        let dir = crate::support::test_support::temp_dir();
        let (counted, lying) = (dir.join("counted.tif"), dir.join("lying.tif"));
        std::fs::write(&counted, tiff_of_one_pixel(&[b' '; 1000], 1000)).unwrap();
        std::fs::write(&lying, tiff_of_one_pixel(&[b' '; 1000], 511 << 20)).unwrap();
        let job = crate::images::decode::start_decode_job();
        let before = crate::images::decode::free_in_this_threads_budget();
        let read = super::tiff_xmp(counted.as_path()).map(|x| x.map(|x| x.len()));
        let taken = before - crate::images::decode::free_in_this_threads_budget();
        drop(job);
        let refused = super::tiff_xmp(lying.as_path());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(read.unwrap(), Some(1000));
        assert_eq!(taken, 1000);
        assert!(
            matches!(refused, Err(image::ImageError::Limits(_))),
            "{refused:?}"
        );
    }

    /// A keyword or alt text added to an image whose own XMP could not be read is refused and
    /// told, and no sidecar is started, as one without the image's keywords would hide them from
    /// then on. The refusal says that the image's metadata could not be read. The panel shows
    /// that image as without keywords, as before. Before, the sidecar was written.
    #[test]
    fn no_sidecar_is_started_when_the_images_xmp_cannot_be_read() {
        let dir = crate::support::test_support::temp_dir();
        let path = dir.join("a.tif");
        std::fs::write(&path, tiff_of_one_pixel(&[b' '; 1000], 511 << 20)).unwrap();
        let keyword = super::add_keywords(&path, &["Oslo".into()]);
        let alt_text = super::AltTextChange {
            text: Some("A bridge".into()),
            extended_description: None,
        };
        let alt_text = super::write_alt_text(&path, &alt_text);
        let started = crate::files::file_io::is_surely_there(&super::sidecar(&path));
        let shown = super::read(&path);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(
            keyword
                .as_ref()
                .is_err_and(|e| e.contains("a.tif could not be read")),
            "{keyword:?}"
        );
        assert!(alt_text.is_err(), "{alt_text:?}");
        assert!(!started);
        assert_eq!(shown, super::KeywordsAndComment::default());
    }

    /// A sidecar read into a `Packet` and handed back unchanged is left byte for byte as it was,
    /// with its line ends and byte order mark, and one that is not UTF-8 is refused and left as
    /// it was. The risk is that the type's way in or out changes a sidecar that nobody edited.
    #[test]
    fn a_sidecar_handed_back_unchanged_stays_byte_for_byte() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"").unwrap();
        let text = "\u{feff}<x:xmpmeta xmlns:x='adobe:ns:meta/'>\r\n<rdf:RDF>\
            <rdf:Description rdf:about='' xmp:Rating='3'/></rdf:RDF></x:xmpmeta>\r\n";
        let latin1 = b"<x:xmpmeta><rdf:Description dc:title='\xc5lesund'/></x:xmpmeta>".to_vec();
        for (bytes, is_refused) in [(text.as_bytes().to_vec(), false), (latin1, true)] {
            std::fs::write(sidecar(&file), &bytes).unwrap();
            let handed_back = update_sidecar(&file, IfMissing::LeaveMissing, |x| Some(x.clone()));
            assert_eq!(handed_back.is_err(), is_refused);
            assert_eq!(std::fs::read(sidecar(&file)).unwrap(), bytes);
        }
    }

    /// A packet whose rdf:Description ends its start tag with the start of `properties`, and
    /// holds the rest.
    pub(super) fn packet_of(properties: &str) -> String {
        format!(
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
             xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description \
             rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" \
             xmlns:dc=\"http://purl.org/dc/elements/1.1/\"{properties}</rdf:Description>\
             </rdf:RDF></x:xmpmeta>"
        )
    }

    /// A sidecar gets only the fields it lacks. One it has stays, also when it is empty, as a
    /// comment cleared in Glimt is, or differs from the image's. With neither keywords nor a
    /// comment it gets both, as it would otherwise hide the other in the image.
    #[test]
    fn only_what_a_sidecar_lacks_is_filled_in() {
        use super::{SidecarFields, lacking_in, with_lacking};
        let subject =
            |k: &str| format!("<dc:subject><rdf:Bag><rdf:li>{k}</rdf:li></rdf:Bag></dc:subject>");
        let comment = "<dc:description><rdf:Alt><rdf:li xml:lang=\"x-default\">Harbour</rdf:li>\
                       </rdf:Alt></dc:description>";
        let packet = |properties: String| Packet::for_test(&packet_of(&properties));
        let inside = packet(format!(" xmp:Rating=\"3\">{}{comment}", subject("Oslo")));
        let all = SidecarFields::ALL;
        let only_keywords = SidecarFields {
            stars: false,
            comment: false,
            alt_text: false,
            ..all
        };
        let fill = |side: &Packet, own, fields| {
            let filled = with_lacking(side, Some(&inside), own, fields).unwrap();
            let read = super::parse(&filled);
            let rating = super::rating(&filled).map_or(String::new(), |n| n.to_string());
            [rating, read.keywords.join(","), read.comment]
        };
        let new = Packet::new_sidecar();
        assert_eq!(fill(&new, None, all), ["3", "Oslo", "Harbour"]);
        // Glimt's own stars go before the image's, also when they were taken off.
        assert_eq!(fill(&new, Some(5), all)[0], "5");
        assert_eq!(fill(&new, Some(0), all)[0], "");
        assert_eq!(fill(&new, None, only_keywords), ["", "Oslo", "Harbour"]);
        let bergen = subject("Bergen");
        let cleared = "<dc:description><rdf:Alt/></dc:description>";
        let own = packet(format!(" xmp:Rating=\"1\">{bergen}{cleared}"));
        let filled = with_lacking(&own, Some(&inside), Some(5), all);
        assert_eq!(text(filled), text(Some(own.clone())));
        assert!(!lacking_in(&own, Some(&inside), Some(5)).has_any_of(all));
        let half = packet(format!(">{bergen}"));
        assert_eq!(fill(&half, None, all), ["3", "Bergen", "Harbour"]);
        // Beside a tree alone a comment would hide the image's keywords, so it is left out.
        let tree = "<lr:hierarchicalSubject><rdf:Bag><rdf:li>Places|Norway</rdf:li></rdf:Bag>\
                    </lr:hierarchicalSubject>";
        let only_tree = packet(format!(">{tree}"));
        assert_eq!(fill(&only_tree, None, all), ["3", "", ""]);
        assert!(lacking_in(&only_tree, Some(&inside), None).comment_left_out);
        // The stars Glimt has now go before those it had, and a rating in the sidecar before both.
        let mut lacking = lacking_in(&half, Some(&inside), Some(5));
        for (own, stars) in [(Some(2), 2), (Some(0), 0), (None, 3)] {
            lacking.take_own_stars(own);
            assert_eq!(lacking.stars, stars);
        }
        let mut rated = lacking_in(&own, Some(&inside), None);
        rated.take_own_stars(Some(5));
        assert_eq!(rated.stars, 0);
        // An image with a tree alone gives it along with the comment.
        let inside = packet(format!(">{tree}{comment}"));
        let filled = with_lacking(&new, Some(&inside), None, all).unwrap();
        assert_eq!(super::tree_paths_in(&filled), ["Places|Norway"]);
        assert_eq!(super::parse(&filled).comment, "Harbour");
    }

    /// A photo that takes the name of another between the read of that one's metadata and the
    /// write gets none of it, also on a disk that gives no identities. The photos are swapped while
    /// the write waits for the sidecar's lock, some time after its read began.
    #[test]
    fn a_photo_swapped_in_gets_none_of_the_others_metadata() {
        use crate::files::file_io::{ListedFile, Unlisted};
        let dir = crate::support::test_support::temp_dir();
        let image = dir.join("a.jpg");
        let subject = "><dc:subject><rdf:Bag><rdf:li>Oslo</rdf:li></rdf:Bag></dc:subject>";
        for asked_for in [false, true] {
            super::jpeg_holding(&image, subject);
            let lock = super::lock_sidecar(&image);
            let path = image.clone();
            let write = std::thread::spawn(move || {
                let file = ListedFile::not_from_the_list(path, Unlisted::Test);
                match asked_for {
                    true => super::fill_in_sidecar(file.path(), None, super::SidecarFields::ALL)
                        .is_ok_and(|(_, is_written)| is_written),
                    false => super::make_sidecar(&file, None, &false.into()).unwrap(),
                }
            });
            // Swapped before the read, the test passes without showing anything.
            std::thread::sleep(std::time::Duration::from_millis(100));
            image::RgbImage::new(9, 9).save(dir.join("b.jpg")).unwrap();
            std::fs::rename(dir.join("b.jpg"), &image).unwrap();
            drop(lock);
            assert!(!write.join().unwrap(), "asked for: {asked_for}");
            assert!(!super::sidecar(&image).exists());
        }
    }
}
