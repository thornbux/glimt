//! The info panel (Ctrl+K) and what it edits: EXIF, keywords and the keyword tree, comment, alt
//! text, and marks.

use crate::files::config::keyword_tree_path;
use crate::files::external::open_url;
use crate::files::file_io::{Identity, IdentityRead, ListedFile, is_another_file};
use crate::images::colour::colour_source;
#[cfg(feature = "marks")]
use crate::metadata::marks;
use crate::metadata::xmp::KeywordChange;
use crate::model::list::IdentityInTheList;
use crate::model::selection::Targets;
use crate::support::format::{ShownText, count, human_size, thousands};
use crate::support::lang::tr;
use crate::support::threads::{
    Receiving, STUCK_AFTER, Took, lock_even_if_poisoned, spawn_worker_pool,
};
use crate::ui::dialogs::entered;
use crate::ui::menus::{DrawShown, ShownHint, ShownTip};
use crate::{files::config, metadata::exif, metadata::xmp, tf};
use eframe::egui;
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// How long the panel keeps drawing what it read of the image before, while the read of the image
/// shown now has not answered. A read answers within a frame or two from a local disk, so the panel
/// does not blink at each image, and the rows are never taken for long for those of an image whose
/// read hangs.
const KEPT_WHILE_READING: Duration = Duration::from_millis(500);

/// The label of the panel's row, which the template field %file_size% fills from too.
pub(crate) const FILE_SIZE: &str = "File size";

/// How a `SentWrite` went.
const WRITE_PENDING: u8 = 0;
const WRITE_SAVED: u8 = 1;
const WRITE_FAILED: u8 = 2;

struct ExifRead {
    path: PathBuf,
    /// Taken before the file was read.
    identity: IdentityRead,
    /// The info panel's rows, and every field for the EXIF window.
    rows: Vec<(&'static str, String)>,
    all: Vec<(&'static str, String, String)>,
    meta: xmp::KeywordsAndComment,
    paths: Vec<String>,
    alt_text: xmp::AltText,
}

/// How what the panel read of a file is drawn while another file may be shown.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Drawn {
    /// It was read of the shown file.
    AsRead,
    /// It was read of the file shown before, and is drawn without being edited while the read of
    /// the shown file is young (`KEPT_WHILE_READING`).
    KeptWhileReading,
    Not,
}

/// The fields of the panel that one save sets, with `None` for one it leaves as the file has it.
#[derive(Clone, Default, Debug, PartialEq)]
struct FieldChanges {
    keywords: Option<KeywordChange>,
    comment: Option<TextChange>,
    alt_text: Option<TextChange>,
    extended_description: Option<TextChange>,
}

/// A text is written whole, so one sent again after a failed write could take the place of a newer
/// one that another window or a tool wrote meanwhile. It is then written only while the file has
/// `was`, the text itself, or none.
#[derive(Clone, Default, Debug, PartialEq)]
struct TextChange {
    text: String,
    /// What the file had when the text was typed, as far as the panel knows.
    was: String,
    has_failed: bool,
}

impl TextChange {
    /// `now` is what the file has. An empty one is no newer text that could be lost, as when the
    /// sidecar that could not be read was deleted.
    fn is_outdated(&self, now: &str) -> bool {
        let is = |text: &str| now.trim() == text.trim();
        self.has_failed && !is("") && !is(&self.was) && !is(&self.text)
    }
}

impl FieldChanges {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// What is left of this change when `later` was made after it. What the user did last counts,
    /// for each keyword and each other field.
    fn without(mut self, later: &FieldChanges) -> Self {
        if let (Some(mine), Some(later)) = (&mut self.keywords, &later.keywords) {
            let is_untouched = |k: &String| {
                let mut changed = later.added.iter().chain(&later.removed);
                !changed.any(|c| xmp::same_keyword(c, k))
            };
            mine.added.retain(is_untouched);
            mine.removed.retain(is_untouched);
        }
        self.keywords = self.keywords.filter(|k| *k != KeywordChange::default());
        self.comment = self.comment.filter(|_| later.comment.is_none());
        self.alt_text = self.alt_text.filter(|_| later.alt_text.is_none());
        self.extended_description =
            (self.extended_description).filter(|_| later.extended_description.is_none());
        self
    }

    fn texts(&mut self) -> [&mut Option<TextChange>; 3] {
        [
            &mut self.comment,
            &mut self.alt_text,
            &mut self.extended_description,
        ]
    }

    /// `failed` was made before this change and did not reach the file, so the file still has what
    /// it had before that.
    fn comes_after_failed(&mut self, failed: &mut FieldChanges) {
        for (mine, failed) in self.texts().into_iter().zip(failed.texts()) {
            if let (Some(mine), Some(failed)) = (mine, failed) {
                mine.was.clone_from(&failed.was);
            }
        }
    }

    /// Without the texts that another window or a tool has written over since they were typed, and
    /// whether there were any. What cannot be read now is left to the write, which refuses it.
    fn without_outdated(mut self, path: &Path) -> (Self, bool) {
        let has_failed = self.texts().into_iter().flatten().any(|t| t.has_failed);
        let now = has_failed.then(|| xmp::texts_unless_unreadable(path));
        let Some(now) = now.flatten() else {
            return (self, false);
        };
        let mut any = false;
        for (text, now) in self.texts().into_iter().zip(now) {
            any |= text.take_if(|t| t.is_outdated(&now)).is_some();
        }
        (self, any)
    }

    /// Both as one change, `later` made after this one, which failed.
    fn then(mut self, mut later: FieldChanges) -> Self {
        later.comes_after_failed(&mut self);
        let mine = self.without(&later);
        FieldChanges {
            keywords: match (mine.keywords, later.keywords) {
                (Some(mut first), Some(then)) => {
                    first.added.extend(then.added);
                    first.removed.extend(then.removed);
                    Some(first)
                }
                (first, then) => then.or(first),
            },
            comment: later.comment.or(mine.comment),
            alt_text: later.alt_text.or(mine.alt_text),
            extended_description: later.extended_description.or(mine.extended_description),
        }
    }
}

/// Held by a write of the shown file. A write that is dropped without having saved the file counts
/// as failed, whatever ended it: an error, a panic, a refusal, or a wait that was given up.
struct WriteOutcome(Arc<AtomicU8>);

impl WriteOutcome {
    fn saved(&self) {
        self.0.store(WRITE_SAVED, Ordering::Release);
    }
}

impl Drop for WriteOutcome {
    fn drop(&mut self) {
        let (from, to) = (WRITE_PENDING, WRITE_FAILED);
        let _ = (self.0).compare_exchange(from, to, Ordering::AcqRel, Ordering::Acquire);
    }
}

/// What the panel does when a write of the shown file fails.
enum IfFailed {
    SendAgain,
    /// The box ticked in the keyword tree, and whether it was ticked on, goes back, as the tree's
    /// path is not in the changes.
    Untick(String, bool),
    /// The keywords added go out of the panel. They were added to all the files selected, and a
    /// Stop may be why this one did not get them.
    TakeOut,
}

/// A write of the shown file that the fields already count as saved.
struct SentWrite {
    changes: FieldChanges,
    if_failed: IfFailed,
    outcome: Arc<AtomicU8>,
}

/// Keywords, comment, alt text and extended description of the shown image as being edited, and as
/// last read or sent to be saved, to tell whether they changed.
pub(crate) struct MetadataEdit {
    /// The file it was read from, known by the identity the look before the read found, as the
    /// list's row of that path judges it (`ListedFile::read_for_an_edit`), also when the listing
    /// comes after the read. Its save is refused when another file has taken the name since. What
    /// the list knows of its entries is asked at the save (`write_sidecars`), as the list may have
    /// been checked or replaced in between.
    file: ListedFile,
    keywords: String,
    comment: String,
    pub(crate) saved: xmp::KeywordsAndComment,
    /// They tick the tree's boxes with `saved`'s keywords.
    paths: Vec<String>,
    /// As edited, and as last read or saved.
    alt_text: String,
    extended_description: String,
    pub(crate) saved_alt_text: xmp::AltText,
    /// In the order they were sent.
    sent: VecDeque<SentWrite>,
    /// What the fields show as saved but a write failed to save. It goes with the next change, or
    /// when a field is left again. It is never sent for itself by the saves that each frame and a
    /// close ask for, as those would fail without end.
    unsaved: FieldChanges,
    /// The next save sends `unsaved` also when no field changed.
    tries_again: bool,
}

impl MetadataEdit {
    fn new(
        file: ListedFile,
        meta: xmp::KeywordsAndComment,
        paths: Vec<String>,
        alt_text: xmp::AltText,
    ) -> Self {
        MetadataEdit {
            file,
            keywords: meta.keywords_text(),
            comment: meta.comment.clone(),
            saved: meta,
            paths,
            alt_text: alt_text.text.clone(),
            extended_description: alt_text.extended_description.clone(),
            saved_alt_text: alt_text,
            sent: VecDeque::new(),
            unsaved: FieldChanges::default(),
            tries_again: false,
        }
    }

    fn send(&mut self, changes: FieldChanges, if_failed: IfFailed) -> WriteOutcome {
        let outcome = Arc::new(AtomicU8::new(WRITE_PENDING));
        self.sent.push_back(SentWrite {
            changes,
            if_failed,
            outcome: outcome.clone(),
        });
        WriteOutcome(outcome)
    }

    /// Takes the writes that are over. Of one that failed, what no later write changes again is
    /// kept in `unsaved`.
    fn settle_sent_writes(&mut self) {
        while let Some(first) = self.sent.front() {
            let outcome = first.outcome.load(Ordering::Acquire);
            if outcome == WRITE_PENDING {
                return;
            }
            let Some(write) = self.sent.pop_front().filter(|_| outcome == WRITE_FAILED) else {
                continue;
            };
            let mut left = write.changes;
            for later in &mut self.sent {
                later.changes.comes_after_failed(&mut left);
                left = left.without(&later.changes);
            }
            if left.is_empty() {
                continue;
            }
            match write.if_failed {
                IfFailed::Untick(tag, on) => self.show_tick(&tag, !on),
                IfFailed::TakeOut => {
                    for keyword in left.keywords.into_iter().flat_map(|k| k.added) {
                        self.show_tick(&keyword, false);
                    }
                }
                IfFailed::SendAgain => {
                    for text in left.texts().into_iter().flatten() {
                        text.has_failed = true;
                    }
                    self.unsaved = std::mem::take(&mut self.unsaved).then(left);
                }
            }
        }
    }

    /// Text being typed in the field stays.
    fn show_tick(&mut self, tag: &str, on: bool) {
        let is_typing = self.keywords != self.saved.keywords_text();
        xmp::set_tag(&mut self.saved.keywords, &mut self.paths, tag, on);
        if !is_typing {
            self.keywords = self.saved.keywords_text();
        }
    }

    /// The fields edited since they were read or sent, which count as saved from now on. A field
    /// that was not edited is left out, so that it stays as the file has it, also when another
    /// window or program wrote it since.
    fn take_changes(&mut self) -> FieldChanges {
        let edited = |typed: &mut String, saved: &mut String| {
            let trimmed = typed.trim().to_owned();
            if *typed == *saved || trimmed == *saved {
                return None;
            }
            *typed = trimmed.clone();
            Some(TextChange {
                was: std::mem::replace(saved, trimmed.clone()),
                text: trimmed,
                has_failed: false,
            })
        };
        let alt_text = edited(&mut self.alt_text, &mut self.saved_alt_text.text);
        let extended_description = edited(
            &mut self.extended_description,
            &mut self.saved_alt_text.extended_description,
        );
        // Fields as they were shown are no change, also when splitting them again at commas would
        // read them differently ("Smith, John" as one keyword, a comment's last newline).
        //
        // Only the keywords added and taken out are sent, and applied to the file as it is then, so
        // keywords that another window set since the panel read it stay. The change is made from
        // the saved keywords, so one that holds a comma ("Smith, John") stays whole, and is taken
        // out whole.
        let keywords = (self.keywords != self.saved.keywords_text())
            .then(|| KeywordChange::made_by_field(&self.saved.keywords, &self.keywords));
        if let Some(change) = &keywords {
            change.apply(&mut self.saved.keywords);
            self.keywords = self.saved.keywords_text();
        }
        let comment = (self.comment != self.saved.comment).then(|| {
            self.comment = self.comment.trim().to_owned();
            TextChange {
                was: std::mem::replace(&mut self.saved.comment, self.comment.clone()),
                text: self.comment.clone(),
                has_failed: false,
            }
        });
        FieldChanges {
            keywords: keywords.filter(|k| *k != KeywordChange::default()),
            comment,
            alt_text,
            extended_description,
        }
    }

    /// The saved keywords with the field's change applied. A saved keyword that holds a comma
    /// ("Smith, John") stays one keyword while the field still holds it.
    fn keywords_meant(&self) -> Vec<String> {
        let mut keywords = self.saved.keywords.clone();
        KeywordChange::made_by_field(&self.saved.keywords, &self.keywords).apply(&mut keywords);
        keywords
    }
}

/// By its whole path, and the keywords below it by name. The root has an empty path.
#[derive(Default)]
struct KeywordNode {
    path: String,
    children: std::collections::BTreeMap<String, KeywordNode>,
}

impl KeywordNode {
    /// With a keyword for each level of a path also when the tree has no line of its own for it.
    fn of(paths: &[String]) -> Self {
        let mut root = KeywordNode::default();
        for path in paths {
            let mut node = &mut root;
            for level in path.split('|') {
                let whole = match node.path.is_empty() {
                    true => level.to_owned(),
                    false => format!("{}|{level}", node.path),
                };
                node = (node.children.entry(level.to_owned())).or_insert_with(|| KeywordNode {
                    path: whole,
                    children: Default::default(),
                });
            }
        }
        root
    }

    /// The rows as shown: each keyword with its depth and name, and those below one only when it is
    /// in `open`.
    fn rows<'a>(&'a self, open: &HashSet<String>) -> Vec<(usize, &'a str, &'a KeywordNode)> {
        let mut rows = Vec::new();
        let mut stack: Vec<_> = (self.children.iter().rev())
            .map(|(name, node)| (0, name.as_str(), node))
            .collect();
        while let Some((depth, name, node)) = stack.pop() {
            rows.push((depth, name, node));
            if open.contains(&node.path) {
                let below = node.children.iter().rev();
                stack.extend(below.map(|(name, child)| (depth + 1, name.as_str(), child)));
            }
        }
        rows
    }
}

pub(crate) struct InfoPanel {
    /// To the EXIF reader, and its answers. The reader skips a request when the newest one names
    /// another file, so fast browsing never queues up.
    exif_requests: mpsc::Sender<PathBuf>,
    exif_newest_request: Arc<Mutex<PathBuf>>,
    exif_answers: mpsc::Receiver<ExifRead>,
    /// The file asked for last, with the identity the list knew it by then, and the panel's rows as
    /// read for a file.
    exif_asked: Option<(PathBuf, Identity)>,
    exif: Option<(PathBuf, Vec<(&'static str, String)>)>,
    /// When the panel turned to another file than the one it read last, `None` once that read has
    /// answered.
    reading_since: Option<Instant>,
    /// The moment that the panel, the EXIF window and the full screen info are drawn at. The clock
    /// is read once before them, so the rows and whether they are kept of the image before are
    /// decided at one moment.
    drawn_at: Instant,
    /// For the EXIF window (Ctrl+E).
    exif_all: Vec<(&'static str, String, String)>,
    is_exif_window_open: bool,
    /// Saved when a field loses the focus, or another image is shown.
    metadata_edit: Option<MetadataEdit>,
    /// The file whose panel is to be read once the sidecar jobs that write it are over, as a read
    /// at once could come before the writer. The fields cannot be edited meanwhile, as they show
    /// the file as it was.
    reread_after_write: Option<(PathBuf, Vec<std::sync::Weak<crate::files::jobs::Job>>)>,
    /// Alt+K, when the panel shows next.
    keywords_take_focus: bool,
    /// Paths such as "Places|Norway|Oslo", sorted.
    keyword_tree: Vec<String>,
    /// Built when the tree changes and not in every frame, because a Lightroom import can give it
    /// thousands of keywords.
    keyword_nodes: KeywordNode,
    /// The last name of each path in the tree, in lower case.
    keyword_names: HashSet<String>,
    open_keywords: HashSet<String>,
    /// A path being typed to add to the tree.
    new_keyword: String,
    /// The tree as its file has it once this window's last change is written, with what other
    /// windows wrote.
    keyword_tree_written: Receiving<Vec<String>>,
}

impl InfoPanel {
    /// `keyword_tree` is as `main` read it. On a share the reader waits for the images `awaited`
    /// first.
    pub(crate) fn new(
        ctx: &egui::Context,
        keyword_tree: Vec<String>,
        awaited: &crate::model::listing::ImagesAwaited,
    ) -> Self {
        let exif_newest_request = Arc::default();
        let (exif_requests, exif_answers) = spawn_exif_reader(ctx, &exif_newest_request, awaited);
        let mut panel = InfoPanel {
            exif_requests,
            exif_newest_request,
            exif_answers,
            exif_asked: None,
            exif: None,
            reading_since: None,
            drawn_at: Instant::now(),
            exif_all: Vec::new(),
            reread_after_write: None,
            is_exif_window_open: false,
            metadata_edit: None,
            keywords_take_focus: false,
            keyword_tree: Vec::new(),
            keyword_nodes: KeywordNode::default(),
            keyword_names: HashSet::new(),
            open_keywords: HashSet::new(),
            new_keyword: String::new(),
            keyword_tree_written: Receiving::none(),
        };
        panel.set_keyword_tree(keyword_tree);
        panel
    }

    /// Another window's keywords show here after this window's next change.
    pub(crate) fn receive_keyword_tree(&mut self) {
        if let Took::Answer(tree) = self.keyword_tree_written.take() {
            self.set_keyword_tree(tree);
        }
    }

    /// Builds its levels and names once for the frames that draw it.
    fn set_keyword_tree(&mut self, tree: Vec<String>) {
        self.keyword_nodes = KeywordNode::of(&tree);
        self.keyword_names = (tree.iter())
            .map(|p| p.rsplit('|').next().unwrap_or(p).to_lowercase())
            .collect();
        self.keyword_tree = tree;
    }

    /// At the moment `drawn_at`.
    fn drawn(&self, read: &Path, shown: &Path) -> Drawn {
        drawn(read, shown, self.reading_since, self.drawn_at)
    }

    /// The rows to draw, and how, decided at one moment. The EXIF window's fields are read with the
    /// rows, so they are drawn in the same way.
    fn rows_drawn_for(&self, shown: &Path) -> Option<(&[(&'static str, String)], Drawn)> {
        let (read, rows) = self.exif.as_ref()?;
        let drawn = self.drawn(read, shown);
        (drawn != Drawn::Not).then_some((rows.as_slice(), drawn))
    }

    fn edit_drawn_for(&self, shown: &Path) -> Option<(&MetadataEdit, Drawn)> {
        let edit = self.metadata_edit.as_ref()?;
        Some((edit, self.drawn(edit.file.path(), shown))).filter(|(_, d)| *d != Drawn::Not)
    }

    pub(crate) fn exif_row(&self, shown: &Path, label: &str) -> Option<&str> {
        let (rows, _) = self.rows_drawn_for(shown)?;
        rows.iter().find(|r| r.0 == label).map(|r| r.1.as_str())
    }

    pub(crate) fn saved_drawn_for(&self, shown: &Path) -> Option<&xmp::KeywordsAndComment> {
        self.edit_drawn_for(shown).map(|(edit, _)| &edit.saved)
    }

    /// Only when the edit is of `path`: a screen reader must not read out what is kept of the image
    /// before as this image's.
    #[cfg(feature = "accessibility")]
    pub(crate) fn metadata_edit_of(&self, path: &Path) -> Option<&MetadataEdit> {
        self.metadata_edit
            .as_ref()
            .filter(|m| m.file.path() == path)
    }

    pub(crate) fn toggle_exif_window(&mut self) {
        self.is_exif_window_open = !self.is_exif_window_open;
    }

    pub(crate) fn exif_window_open(&self) -> bool {
        self.is_exif_window_open
    }

    /// Alt+K, when the panel shows next.
    pub(crate) fn focus_keywords(&mut self) {
        self.keywords_take_focus = true;
    }
}

impl crate::App {
    /// Asks once per image.
    pub(crate) fn request_and_take_exif(&mut self, ctx: &egui::Context) {
        self.info_panel.drawn_at = Instant::now();
        if let Some(edit) = &mut self.info_panel.metadata_edit {
            edit.settle_sent_writes();
        }
        self.reread_when_written();
        let path = self.path(self.list.shown());
        // On a disk without identities (a FAT card, say) a file system may make up another one once
        // the file has left its cache. So the edit read before the listing takes the listing's none
        // (`ListedFile::settled_on`), and the identity read counts only until then.
        let shown = self.list.shown();
        if self.list.identity_in_the_list(shown) == IdentityInTheList::NoneOnThisDisk
            && let Some(edit) = (self.info_panel.metadata_edit.as_mut())
                .filter(|edit| edit.file.path() == path && edit.file.identity().is_some())
            && let Some(file) = edit
                .file
                .settled_on(self.list.listed_identity(&self.folder, shown))
        {
            edit.file = file;
        }
        // A file whose name another file has taken since is another image, read anew.
        let identity = self.list.identity(self.list.shown());
        let is_another = |file: &Path, of: Identity| file != path || is_another_file(of, identity);
        // Saved before this image's read is asked for. Saved only at the next answer, it could
        // still wait when the user came back, and the panel then read the file as it was before the
        // edit.
        if (self.info_panel.metadata_edit.as_ref())
            .is_some_and(|e| is_another(e.file.path(), e.file.identity()))
        {
            self.save_metadata_edit(ctx);
        }
        let asked_again =
            (self.info_panel.exif_asked.as_ref()).is_none_or(|(file, of)| is_another(file, *of));
        // An image shown again while its own save still waits behind a long job (a Lightroom
        // import) is read once the save is written.
        if asked_again && self.info_panel.reread_after_write.is_none() {
            let writes = self.file_operations.jobs_writing_sidecar_of(&path);
            if !writes.is_empty() {
                // The wait ends by forgetting the panel, so the image before keeps its edit.
                self.save_metadata_edit(ctx);
                self.info_panel.reread_after_write = Some((path.clone(), writes));
            }
        }
        if asked_again && self.info_panel.reading_since.is_none() {
            self.info_panel.reading_since = Some(Instant::now());
        }
        if asked_again && self.info_panel.reread_after_write.is_none() {
            *lock_even_if_poisoned(&self.info_panel.exif_newest_request) = path.clone();
            let _ = self.info_panel.exif_requests.send(path.clone());
            self.info_panel.exif_asked = Some((path, identity));
        }
        // A reader given up as stuck answers when its read returns at last, and that answer is of a
        // file shown long before.
        let asked = self
            .info_panel
            .exif_asked
            .as_ref()
            .map(|(file, _)| file.clone());
        let done: Vec<ExifRead> = (self.info_panel.exif_answers.try_iter())
            .filter(|read| asked.as_ref() == Some(&read.path))
            .collect();
        for ExifRead {
            path,
            identity: read_identity,
            rows,
            all,
            meta,
            paths,
            alt_text,
        } in done
        {
            // The shown file's row judges the identity read (`ListedFile::read_for_an_edit`):
            // dropped for a file on a disk without identities, and replaced by the list's when the
            // look could not tell, as on a share that dropped. A file not listed yet keeps the one
            // read, and an edit of an unchecked entry is checked with it when its list goes away
            // (`end_sidecar_writes_waiting_for_the_list`).
            let listed = self.list.listed_identity(&self.folder, self.list.shown());
            // The row of the shown file tells nothing of a file that is no longer shown. That
            // happens when the file shown now waits for its own write and so was not asked for. The
            // file is asked for again when it is shown.
            let Some(file) =
                ListedFile::read_for_an_edit(read_identity, listed, self.folder.list_is_old())
            else {
                self.info_panel.exif_asked = None;
                continue;
            };
            // Kept while being edited: the reader may answer for the image again. An answer of
            // another file under the name replaces it.
            if (self.info_panel.metadata_edit.as_ref()).is_none_or(|m| {
                m.file.path() != path || is_another_file(m.file.identity(), file.identity())
            }) {
                self.save_metadata_edit(ctx);
                self.info_panel.metadata_edit =
                    Some(MetadataEdit::new(file, meta, paths, alt_text));
            }
            self.info_panel.exif = Some((path, rows));
            self.info_panel.exif_all = all;
            self.info_panel.reading_since = None;
        }
        // The frame after the read of the file before stops being drawn, also when nothing else
        // asks for one.
        let (since, now) = (self.info_panel.reading_since, self.info_panel.drawn_at);
        if let Some(left) = kept_for(since, now) {
            ctx.request_repaint_after(left);
        }
    }

    /// Ctrl+K. The panel slides in and out as `is_shown` changes, and reads nothing while it is not
    /// shown.
    pub(crate) fn info_panel(&mut self, ui: &mut egui::Ui, is_shown: bool) {
        if is_shown {
            self.request_and_take_exif(ui.ctx());
        }
        egui::Panel::right("exif")
            .resizable(true)
            .default_size(240.0)
            .drag_to_open(false)
            // The panel's own flips (a double-click on its edge, a drag past its smallest size) go
            // to a copy, so that only Ctrl+K and the menu change the setting.
            .show_collapsible(ui, &mut { is_shown }, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    egui::Grid::new("exif rows").striped(true).num_columns(2).show(ui, |ui| {
                        ui.show_weak(tr("File"));
                        ui.show_label(self.name(self.list.shown()));
                        ui.end_row();
                        if let Some(s) = self.list.loaded_images().get(&self.list.shown()) {
                            ui.show_weak(tr("Dimensions"));
                            ui.show_label(tf!("{w} × {h}", w = s.original_size[0], h = s.original_size[1]));
                            ui.end_row();
                        }
                        let shown = self.path(self.list.shown());
                        // The rows kept of the image before are disabled, so that its GPS link
                        // cannot be clicked under this image's name and a screen reader reads them
                        // as unavailable.
                        let (rows, drawn) = (self.info_panel.rows_drawn_for(&shown))
                            .unwrap_or((&[], Drawn::Not));
                        let is_kept = drawn == Drawn::KeptWhileReading;
                        for (label, value) in rows {
                            ui.add_enabled_ui(!is_kept, |ui| ui.show_weak(tr(label)));
                            ui.add_enabled_ui(!is_kept, |ui| {
                                // The place opens on a map in the browser.
                                if *label == "GPS" {
                                    let link = crate::ui::menus::link(ui, ShownText::from_file_text(value))
                                        .tip(tr("Show on OpenStreetMap"));
                                    if link.clicked()
                                        && let Some((lat, lon)) = value.split_once(", ")
                                    {
                                        open_url(&format!(
                                            "https://www.openstreetmap.org/?mlat={lat}&mlon={lon}#map=15/{lat}/{lon}"
                                        ));
                                    }
                                } else {
                                    ui.show_label(exif::shown_value(label, value));
                                }
                            });
                            ui.end_row();
                        }
                    });
                    ui.separator();
                    self.meta_fields(ui);
                    self.keyword_tree(ui);
                });
            });
    }

    /// As in Geeqie's info sidebar, with the alt text and extended description.
    fn meta_fields(&mut self, ui: &mut egui::Ui) {
        let path = self.path(self.list.shown());
        // While the file is to be read again, an edit of the fields as it was would write them over
        // what changed it.
        if self.info_panel.reread_after_write.is_some() {
            ui.disable();
        }
        // The fields of the image before cannot be edited: text typed there would go to that image.
        let Some((_, drawn)) = self.info_panel.edit_drawn_for(&path) else {
            return;
        };
        if drawn == Drawn::KeptWhileReading {
            ui.disable();
        }
        let Some(edit) = self.info_panel.metadata_edit.as_mut() else {
            return;
        };
        ui.show_weak(tr("Keywords"));
        let keywords = ui.add(
            egui::TextEdit::singleline(&mut edit.keywords)
                .hint(tr("Separated by commas"))
                .desired_width(f32::INFINITY),
        );
        if drawn == Drawn::AsRead && std::mem::take(&mut self.info_panel.keywords_take_focus) {
            keywords.request_focus();
        }
        ui.show_weak(tr("Comment"));
        let comment = ui.add(
            egui::TextEdit::multiline(&mut edit.comment)
                .desired_rows(3)
                .desired_width(f32::INFINITY),
        );
        // IPTC's accessibility fields, which screen readers and web pages read.
        ui.show_weak(tr("Alt text"));
        let alt = ui.add(
            egui::TextEdit::multiline(&mut edit.alt_text)
                .hint(tr("What the picture shows, for someone who cannot see it"))
                .desired_rows(2)
                .desired_width(f32::INFINITY),
        );
        ui.show_weak(tr("Extended description"));
        let extended = ui.add(
            egui::TextEdit::multiline(&mut edit.extended_description)
                .desired_rows(2)
                .desired_width(f32::INFINITY),
        );
        let has_keywords = !edit.keywords_meant().is_empty();
        let n = self.list.selected().len();
        if n > 1
            && has_keywords
            && crate::ui::menus::button(
                ui,
                &tf!("Add the keywords to the {n} selected", n = thousands(n)),
            )
            .tip(tr("Each file keeps its own keywords and gets these too"))
            .clicked()
        {
            self.add_field_keywords_to_selected(ui.ctx());
        }
        if [keywords, comment, alt, extended]
            .iter()
            .any(egui::Response::lost_focus)
        {
            self.save_metadata_edit_and_what_failed(ui.ctx());
        }
    }

    /// As in Geeqie's sidebar: a box for each keyword, ticked when the shown image has it. A click
    /// sets it on the targets, or takes it off.
    fn keyword_tree(&mut self, ui: &mut egui::Ui) {
        let path = self.path(self.list.shown());
        let Some((have, paths, drawn)) = (self.info_panel.edit_drawn_for(&path))
            .map(|(m, drawn)| (m.saved.keywords.clone(), m.paths.clone(), drawn))
        else {
            return;
        };
        // The tree of the image before cannot be ticked while it is kept (`meta_fields`).
        if self.info_panel.reread_after_write.is_some() || drawn == Drawn::KeptWhileReading {
            ui.disable();
        }
        ui.separator();
        ui.show_weak(tr("Keyword tree"));
        let (mut tick, mut drop, mut toggled) = (None, None, None);
        let panel = &self.info_panel;
        // shortcut: the open rows are listed again in each frame, without a String for each; keep
        // them until the tree or an opened keyword changes if trees of millions are opened.
        let rows = panel.keyword_nodes.rows(&panel.open_keywords);
        // Only the rows on screen are laid out, in a box as high as the panel shows.
        let row_h = ui.spacing().interact_size.y;
        egui::ScrollArea::vertical()
            .id_salt("keyword tree")
            .max_height(ui.clip_rect().height().max(8.0 * row_h))
            .show_rows(ui, row_h, rows.len(), |ui, range| {
                for &(depth, name, node) in &rows[range] {
                    ui.horizontal(|ui| {
                        ui.add_space(depth as f32 * ui.spacing().indent);
                        if node.children.is_empty() {
                            ui.add_space(ui.spacing().icon_width);
                        } else {
                            let open = panel.open_keywords.contains(&node.path);
                            if crate::ui::menus::caret(ui, open, &ShownText::from_file_text(name))
                                .clicked()
                            {
                                toggled = Some(node.path.clone());
                            }
                        }
                        let mut on = xmp::has_tag(&have, &paths, &node.path);
                        let response = crate::ui::menus::checkbox(
                            ui,
                            &mut on,
                            ShownText::from_file_text(name),
                        );
                        if response.changed() {
                            tick = Some((node.path.clone(), on));
                        }
                        response.context_menu(|ui| {
                            let remove = tr("Remove from the tree");
                            if crate::ui::menus::button(ui, remove).clicked() {
                                drop = Some(node.path.clone());
                            }
                        });
                    });
                }
            });
        if let Some(path) = toggled
            && !self.info_panel.open_keywords.remove(&path)
        {
            self.info_panel.open_keywords.insert(path);
        }
        // The button first, from the right, so the field takes exactly what is left: a field too
        // wide makes the panel grow a little on every frame.
        let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        let layout = egui::Layout::right_to_left(egui::Align::Center);
        ui.allocate_ui_with_layout(row, layout, |ui| {
            let add = crate::ui::menus::button(ui, tr("Add")).clicked();
            let field = egui::TextEdit::singleline(&mut self.info_panel.new_keyword)
                .hint(tr("Places|Norway|Oslo"))
                .desired_width(ui.available_width());
            let enter = entered(&ui.add(field));
            if (add || enter) && !self.info_panel.new_keyword.trim().is_empty() {
                let new = std::mem::take(&mut self.info_panel.new_keyword);
                self.change_keyword_tree(vec![new], None);
            }
        });
        // The image's own keywords that the tree does not have yet, at its top.
        let names = &self.info_panel.keyword_names;
        let missing: Vec<String> = (have.iter())
            .filter(|k| !names.contains(&k.to_lowercase()))
            .cloned()
            .collect();
        if !missing.is_empty()
            && crate::ui::menus::small_button(ui, tr("Add this image's keywords to the tree"))
                .clicked()
        {
            self.change_keyword_tree(missing, None);
        }
        if let Some(p) = drop {
            self.change_keyword_tree(Vec::new(), Some(p));
        }
        if let Some((tag, on)) = tick {
            // Also when the search refuses the targets.
            self.save_metadata_edit(ui.ctx());
            if let Some(targets) = self.targets() {
                self.set_keyword_on_files(ui.ctx(), targets, tag, on);
            }
        }
    }

    /// Adds `add` to the keyword tree's file, or takes `remove` and the paths below it out: this
    /// change alone, on the file as it is now, so what another window changed stays. The window's
    /// tree changes at once, and the file in the writer's thread, as a home on a share that stopped
    /// answering would hold the window.
    pub(crate) fn change_keyword_tree(&mut self, add: Vec<String>, remove: Option<String>) {
        let tree =
            xmp::keyword_tree_changed(&self.info_panel.keyword_tree, add.clone(), remove.clone());
        self.info_panel.set_keyword_tree(tree);
        // Locked settings (--lock-settings, a kiosk): the tree changes for this session only.
        let Some(p) = keyword_tree_path().filter(|_| !config::locked()) else {
            return;
        };
        // With what other windows wrote there meanwhile.
        let (tx, rx) = mpsc::channel();
        self.info_panel.keyword_tree_written = Receiving::of(rx);
        let ctx = self.ctx.clone();
        crate::files::file_io::write_later(move || {
            // A file that cannot be read is not written over, because its keywords would be lost.
            let change = |old: &[u8]| xmp::keyword_tree_file_changed(old, add, remove);
            match crate::files::file_io::edit_shared(&p, change) {
                Ok(tree) => {
                    let _ = tx.send(tree);
                    ctx.request_repaint();
                }
                Err(e) => crate::files::file_io::save_failed(tf!(
                    "Could not save the keyword tree: {e}",
                    e
                )),
            }
        });
    }

    /// On the targets, in the background. `tag` is a tree path. The shown image's keywords show it
    /// at once.
    fn set_keyword_on_files(
        &mut self,
        ctx: &egui::Context,
        targets: Targets,
        tag: String,
        on: bool,
    ) {
        self.save_metadata_edit_and_what_failed(ctx);
        let shown = self.path(self.list.shown());
        let mut outcome = None;
        if targets.contains(&self.list.shown())
            && let Some(edit) = &mut self.info_panel.metadata_edit
            && edit.file.path() == shown
        {
            edit.show_tick(&tag, on);
            let keyword = vec![xmp::keyword_of_path(&tag).to_owned()];
            let (added, removed) = match on {
                true => (keyword, Vec::new()),
                false => (Vec::new(), keyword),
            };
            let changes = FieldChanges {
                keywords: Some(KeywordChange { added, removed }),
                ..FieldChanges::default()
            };
            outcome = Some((shown, edit.send(changes, IfFailed::Untick(tag.clone(), on))));
        }
        let files: Vec<_> = targets.iter().map(|&i| (self.listed_file(i), ())).collect();
        let activity = match on {
            true => tr("Setting keywords"),
            false => tr("Taking keywords off"),
        };
        let (n, written) = (files.len(), tag.clone());
        let shown_tag = ShownText::from_file_text_on_one_line(&tag);
        self.write_sidecars(
            ctx,
            activity,
            files,
            move |path, _| {
                xmp::tag_file(path, &written, on)?;
                tell_saved(&outcome, path);
                Ok(())
            },
            move |failed, job| match () {
                _ if failed > 0 => Some(tf!(
                    "The keyword could not be saved for {count}",
                    count = count(failed, "file")
                )),
                _ if job.was_stopped() => Some(job.stopped_text()),
                // One sentence, so each language can put the words in its own order.
                _ if n > 1 => Some(match on {
                    true => tf!(
                        "{tag} set on {count}",
                        tag = shown_tag,
                        count = count(n, "file")
                    ),
                    false => tf!(
                        "{tag} taken off {count}",
                        tag = shown_tag,
                        count = count(n, "file")
                    ),
                }),
                _ => None,
            },
        );
    }

    /// After something else changed the shown image's metadata, such as a tool. An edit in the
    /// panel that is not saved yet is saved first. While a sidecar job still writes the file, the
    /// panel is read again once it is over: read at once, it could show the file as it was before
    /// the edit, and a later edit would then save the edit away again.
    pub(crate) fn read_info_again(&mut self, ctx: &egui::Context) {
        self.save_metadata_edit_and_what_failed(ctx);
        let path = self.path(self.list.shown());
        let writes = self.file_operations.jobs_writing_sidecar_of(&path);
        self.info_panel.reread_after_write = Some((path, writes));
        self.reread_when_written();
    }

    /// When the sidecar jobs that write the shown image are over. Another image shown meanwhile is
    /// read for itself, so its edit is never dropped by this.
    fn reread_when_written(&mut self) {
        let Some((file, writes)) = &self.info_panel.reread_after_write else {
            return;
        };
        if *file != self.path(self.list.shown()) {
            self.info_panel.reread_after_write = None;
        } else if writes.iter().all(|w| w.strong_count() <= 1) {
            self.info_panel.reread_after_write = None;
            self.info_panel.metadata_edit = None;
            self.info_panel.exif = None;
            self.info_panel.exif_asked = None;
        }
    }

    /// After something the user did, so what an earlier write failed to save is tried again also
    /// when no field changed since.
    fn save_metadata_edit_and_what_failed(&mut self, ctx: &egui::Context) {
        if let Some(edit) = &mut self.info_panel.metadata_edit {
            edit.tries_again = true;
        }
        self.save_metadata_edit(ctx);
    }

    /// If it changed: in the thread that writes this window's sidecars, which closing waits for, as
    /// a sidecar on a slow share would hold the window. The fields show what was sent at once. A
    /// failure is told, and what failed is sent again with the next change. They are sidecar jobs,
    /// so that a Move, Rename or Delete of the file waits until they are done.
    pub(crate) fn save_metadata_edit(&mut self, ctx: &egui::Context) {
        let Some(edit) = &mut self.info_panel.metadata_edit else {
            return;
        };
        edit.settle_sent_writes();
        let changes = edit.take_changes();
        if !std::mem::take(&mut edit.tries_again) && changes.is_empty() {
            return;
        }
        let changes = std::mem::take(&mut edit.unsaved).then(changes);
        let file = edit.file.clone();
        let alt_text = FieldChanges {
            keywords: None,
            comment: None,
            ..changes.clone()
        };
        let keywords = FieldChanges {
            keywords: changes.keywords,
            comment: changes.comment,
            ..FieldChanges::default()
        };
        let alt_text = (!alt_text.is_empty())
            .then(|| (edit.send(alt_text.clone(), IfFailed::SendAgain), alt_text));
        let keywords = (!keywords.is_empty())
            .then(|| (edit.send(keywords.clone(), IfFailed::SendAgain), keywords));
        if let Some((outcome, changes)) = alt_text {
            self.write_sidecars(
                ctx,
                tr("Saving the alt text"),
                vec![(file.clone(), ())],
                move |p, _| {
                    let (changes, outdated) = changes.clone().without_outdated(p);
                    let change = xmp::AltTextChange {
                        text: changes.alt_text.map(|t| t.text),
                        extended_description: changes.extended_description.map(|t| t.text),
                    };
                    (xmp::write_alt_text(p, &change).map(|_| outcome.saved()))
                        .and_then(|()| unless_outdated(outdated))
                        .map_err(|e| tf!("Could not save the alt text: {e}", e))
                },
                |_, _| None,
            );
        }
        if let Some((outcome, changes)) = keywords {
            self.write_sidecars(
                ctx,
                tr("Saving keywords"),
                vec![(file, ())],
                move |p, _| {
                    let (changes, outdated) = changes.clone().without_outdated(p);
                    let comment = changes.comment.map(|t| t.text);
                    xmp::write_changed(p, changes.keywords, comment)
                        .map(|_| outcome.saved())
                        .map_err(|e| tf!("Could not save the keywords: {e}", e))?;
                    // Only the comment can be outdated, and the keywords are saved.
                    unless_outdated(outdated)
                        .map_err(|e| crate::untranslated!("{field}: {e}", field = tr("Comment"), e))
                },
                |_, _| None,
            );
        }
    }

    /// Saves the panel's edit under the new name of its file, when a move or rename in `moved` took
    /// the file there. After Rename Many swapped two names, the old name belongs to the other
    /// photo.
    pub(crate) fn follow_metadata_edit(
        &mut self,
        ctx: &egui::Context,
        moved: &std::collections::HashMap<&Path, &Path>,
    ) {
        let Some(edit) = &mut self.info_panel.metadata_edit else {
            return;
        };
        let Some(to) = crate::files::file_ops::new_place(edit.file.path(), moved) else {
            return;
        };
        edit.file = edit.file.moved_to(to);
        self.save_metadata_edit_and_what_failed(ctx);
        self.info_panel.metadata_edit = None;
        self.info_panel.exif = None;
        self.info_panel.exif_asked = None;
        self.info_panel.reread_after_write = None;
    }

    /// The keywords that the field means, in the background.
    fn add_field_keywords_to_selected(&mut self, ctx: &egui::Context) {
        let Some(edit) = &self.info_panel.metadata_edit else {
            return;
        };
        let keywords = edit.keywords_meant();
        if !keywords.is_empty() {
            // Also when the search refuses the targets.
            self.save_metadata_edit(ctx);
            if let Some(targets) = self.targets() {
                self.add_keywords_to_selected(ctx, targets, keywords);
            }
        }
    }

    /// In the background.
    pub(crate) fn add_keywords_to_selected(
        &mut self,
        ctx: &egui::Context,
        targets: Targets,
        keywords: Vec<String>,
    ) {
        // The shown image's own edit is saved first, and the panel shows the added keywords at
        // once. Read back from the file instead, it could come before the writer, and a later edit
        // would save them away again.
        self.save_metadata_edit_and_what_failed(ctx);
        let shown = self.path(self.list.shown());
        let mut outcome = None;
        if targets.contains(&self.list.shown())
            && let Some(edit) = &mut self.info_panel.metadata_edit
            && edit.file.path() == shown
        {
            let had = edit.saved.keywords.len();
            xmp::add_to(&mut edit.saved.keywords, &keywords);
            edit.keywords = edit.saved.keywords_text();
            let changes = FieldChanges {
                keywords: Some(KeywordChange {
                    added: edit.saved.keywords[had..].to_vec(),
                    removed: Vec::new(),
                }),
                ..FieldChanges::default()
            };
            outcome = Some((shown, edit.send(changes, IfFailed::TakeOut)));
        }
        let files: Vec<_> = targets.iter().map(|&i| (self.listed_file(i), ())).collect();
        let n = files.len();
        // Through the sidecar writer, with keywords ticked and stars: in the order asked.
        self.write_sidecars(
            ctx,
            tr("Adding keywords"),
            files,
            move |path, _| {
                xmp::add_keywords(path, &keywords)?;
                tell_saved(&outcome, path);
                Ok(())
            },
            move |failed, job| match () {
                _ if failed > 0 => Some(tf!(
                    "Keywords could not be saved for {count}",
                    count = count(failed, "file")
                )),
                _ if job.was_stopped() => Some(job.stopped_text()),
                _ => Some(tf!("Keywords added to {count}", count = count(n, "file"))),
            },
        );
    }

    /// "★★★  1 4", empty without the marks feature.
    #[cfg(feature = "marks")]
    pub(crate) fn mark_text(&mut self, i: usize) -> crate::support::format::ShownText {
        if !self.config.show_marks {
            return crate::support::format::ShownText::default();
        }
        marks::text(self.marks_shown(&self.path(i)))
    }

    #[cfg(not(feature = "marks"))]
    pub(crate) fn mark_text(&mut self, _: usize) -> crate::support::format::ShownText {
        crate::support::format::ShownText::default()
    }

    /// Ctrl+E.
    pub(crate) fn exif_fields_window(&mut self, ctx: &egui::Context) {
        if self.info_panel.is_exif_window_open && !self.list.files().is_empty() {
            self.request_and_take_exif(ctx);
            let mut open = true;
            let title = tf!("EXIF: {name}", name = self.name(self.list.shown()));
            // The fields of the image before stay only while the read of this one is young, as in
            // the info panel.
            let shown = self.path(self.list.shown());
            // Disabled as the panel's rows are, so that a screen reader does not read them as this
            // image's.
            let drawn = self
                .info_panel
                .rows_drawn_for(&shown)
                .map(|(_, drawn)| drawn);
            let all: &[_] = match drawn {
                Some(_) => &self.info_panel.exif_all,
                None => &[],
            };
            let is_kept = drawn == Some(Drawn::KeptWhileReading);
            crate::ui::menus::window(title)
                .id(egui::Id::unique("exif window"))
                .open(&mut open)
                .default_size([560.0, 600.0])
                .vscroll(true)
                .show(ctx, |ui| {
                    crate::ui::menus::framed_buttons(ui);
                    if all.is_empty() {
                        ui.show_weak(tr("No EXIF data"));
                    }
                    ui.add_enabled_ui(!is_kept, |ui| {
                        egui::Grid::new("exif all")
                            .striped(true)
                            .num_columns(3)
                            .show(ui, |ui| {
                                for (group, name, value) in all {
                                    ui.show_weak(tr(group));
                                    ui.show_label(ShownText::from_file_text(name));
                                    ui.show_label(ShownText::from_file_text(value));
                                    ui.end_row();
                                }
                            });
                    });
                });
            self.info_panel.is_exif_window_open = open;
        }
    }
}

/// A pool of one worker, which skips each request but the newest one. A read stuck on a share that
/// stopped answering is given up, and another worker reads the files shown after it
/// (`spawn_worker_pool`). On a share each read waits first for the other images `awaited`.
fn spawn_exif_reader(
    ctx: &egui::Context,
    newest_request: &Arc<Mutex<PathBuf>>,
    awaited: &crate::model::listing::ImagesAwaited,
) -> (mpsc::Sender<PathBuf>, mpsc::Receiver<ExifRead>) {
    let (exif_requests, paths_rx) = mpsc::channel::<PathBuf>();
    let (exif_tx, exif_answers) = mpsc::channel();
    let (ctx, newest_request, awaited) = (ctx.clone(), newest_request.clone(), awaited.clone());
    spawn_worker_pool(
        1,
        STUCK_AFTER,
        paths_rx,
        |_| {},
        // The info of the shown image is never set aside.
        |_| None,
        move |path: PathBuf| {
            // A file the user has moved past is not read, also when it was left while the read
            // waited at the gate.
            let is_newest = || *lock_even_if_poisoned(&newest_request) == path;
            let Some(_turn) = crate::model::listing::ReadsFirst::for_files_anywhere(&awaited)
                .before_work_nobody_waits_for(&path, is_newest)
            else {
                return;
            };
            let identity = IdentityRead::looked_up(&path);
            // A size that could not be looked at is left out, never shown as 0 bytes.
            let size = crate::files::file_io::look_through(&path)
                .metadata()
                .map(|m| m.len());
            let mut rows: Vec<_> = (size.ok().into_iter())
                .map(|size| (FILE_SIZE, human_size(size).to_string()))
                .collect();
            let (mut all, mut meta, mut paths, mut alt_text) = Default::default();
            // A pipe would block this thread for good. A decoder that panics on the file leaves the
            // panel without EXIF for it, not for good.
            if crate::files::file_io::is_surely_file(&path) {
                let read = crate::support::threads::catch_panic(|| {
                    let mut rows = vec![("Colour profile", colour_source(&path).to_string())];
                    let (exif_rows, all) = exif::read_and_all(&path);
                    rows.extend(exif_rows);
                    let (meta, paths, alt_text) = xmp::read_all(&path);
                    (rows, all, meta, paths, alt_text)
                });
                if let Some((more, a, m, p, x)) = read {
                    rows.extend(more);
                    (all, meta, paths, alt_text) = (a, m, p, x);
                }
            }
            let read = ExifRead {
                path,
                identity,
                rows,
                all,
                meta,
                paths,
                alt_text,
            };
            // A window that is gone takes no answer, and its reader ends with the requests.
            let _ = exif_tx.send(read);
            ctx.request_repaint();
        },
    );
    (exif_requests, exif_answers)
}

/// A text left out of a write because the file has a newer one is told, as the panel still shows
/// it. It is not tried again, so the newer one stays unless the user types again.
fn unless_outdated(outdated: bool) -> Result<(), ShownText> {
    match outdated {
        true => Err(tr("the file was changed meanwhile")),
        false => Ok(()),
    }
}

/// Of a write of several files, once it has saved `path`, when that is the shown file.
fn tell_saved(shown: &Option<(PathBuf, WriteOutcome)>, path: &Path) {
    if let Some((file, outcome)) = shown
        && file == path
    {
        outcome.saved();
    }
}

/// How what was read of `read` is drawn at `now` for `shown`, when the panel turned to another file
/// at `reading_since` and that read has not answered.
fn drawn(read: &Path, shown: &Path, reading_since: Option<Instant>, now: Instant) -> Drawn {
    match reading_since {
        None if read == shown => Drawn::AsRead,
        Some(since) if now.saturating_duration_since(since) < KEPT_WHILE_READING => {
            Drawn::KeptWhileReading
        }
        _ => Drawn::Not,
    }
}

/// How much longer than `now` the rows of another file are kept, so that a frame is asked for when
/// they stop being drawn, and `None` when they are not. `drawn` goes by the same moment, so rows
/// that are kept always have a frame after them.
fn kept_for(reading_since: Option<Instant>, now: Instant) -> Option<Duration> {
    let left = KEPT_WHILE_READING.saturating_sub(now.saturating_duration_since(reading_since?));
    (!left.is_zero()).then_some(left)
}

/// It waits for the disk, so `main` calls it before the window opens.
pub(crate) fn read_keyword_tree() -> Vec<String> {
    // Parsed by `keyword_tree_of`, which xmp's survives_broken_keyword_tree feeds broken input.
    (keyword_tree_path().and_then(|p| crate::images::decode::read_limited(p).ok()))
        .map_or_else(Vec::new, |file| xmp::keyword_tree_of(&file))
}

#[cfg(test)]
mod tests {
    use crate::files::file_io;
    use crate::files::jobs;
    use crate::support::test_support::{
        SimulatedShare, app_on, assert_panel_slides, contract_folder, draw_until_answered,
        open_now, run_background_until, save_images, saved_lists_held, temp_dir, unlisted,
        unlisted_with, wait_until,
    };
    use std::fs;
    use std::path::Path;
    use std::slice;
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    /// Written to the tree's file meanwhile.
    #[test]
    fn another_windows_keywords_show_after_a_change() {
        let id = std::process::id();
        let dir = temp_dir();
        let (mut app, ctx) = app_on(&dir);
        let (other, mine) = (format!("GlimtTestOther{id}"), format!("GlimtTestMine{id}"));
        let file = crate::files::config::keyword_tree_path().unwrap();
        let change = |add: Vec<String>, remove: Option<String>| {
            let edit =
                |old: &[u8]| crate::metadata::xmp::keyword_tree_file_changed(old, add, remove);
            file_io::edit_shared(&file, edit).unwrap();
        };
        change(vec![other.clone()], None);
        app.change_keyword_tree(vec![mine.clone()], None);
        let has_both = |a: &crate::App| {
            let tree = &a.info_panel.keyword_tree;
            tree.contains(&other) && tree.contains(&mine)
        };
        let shown = run_background_until(&mut app, &ctx, has_both);
        file_io::wait_for_queued_writes();
        change(Vec::new(), Some(other.clone()));
        change(Vec::new(), Some(mine.clone()));
        fs::remove_dir_all(&dir).unwrap();
        assert!(shown, "the other window's keyword is not in the tree");
    }

    /// And they stay after the writer is done, so a later edit in the panel keeps them.
    #[test]
    fn added_keywords_show_in_the_panel_at_once() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png"]);
        let (mut app, ctx) = app_on(&dir);
        // The panel asks in each frame it is drawn, and takes the answer then.
        for _ in 0..500 {
            app.request_and_take_exif(&ctx);
            if app.info_panel.metadata_edit.is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let targets = app.targets().unwrap();
        app.add_keywords_to_selected(&ctx, targets, vec!["beach".into()]);
        let shown = |app: &crate::App| {
            let edit = app.info_panel.metadata_edit.as_ref().unwrap();
            edit.saved.keywords == ["beach"] && edit.keywords.contains("beach")
        };
        assert!(shown(&app));
        let written =
            |_: &crate::App| crate::metadata::xmp::read(&dir.join("a.png")).keywords == ["beach"];
        wait_until(&mut app, &ctx, written);
        assert!(shown(&app));
    }

    /// Such as "Smith, John", as Lightroom and digiKam write a person's name.
    #[test]
    fn keywords_added_to_the_selected_keep_a_keyword_with_a_comma_whole() {
        use crate::metadata::xmp;
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png", "b.png", "c.png"]);
        let name = vec!["Smith, John".to_owned()];
        let change = xmp::KeywordChange::between(&[], &name);
        xmp::write_changed(&dir.join("a.png"), Some(change), None).unwrap();
        let (mut app, ctx) = app_on(&dir);
        for _ in 0..500 {
            app.request_and_take_exif(&ctx);
            if app.info_panel.metadata_edit.is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            app.info_panel.metadata_edit.as_ref().unwrap().keywords,
            "Smith, John"
        );
        app.select_range(0, 2);
        app.add_field_keywords_to_selected(&ctx);
        let has_the_name = |file: &str| xmp::read(&dir.join(file)).keywords == name;
        let written = |_: &crate::App| ["a.png", "b.png", "c.png"].iter().all(|f| has_the_name(f));
        let all_written = run_background_until(&mut app, &ctx, written);
        let edit = app.info_panel.metadata_edit.as_ref().unwrap();
        let shown_keywords = (edit.saved.keywords.clone(), edit.keywords.clone());
        let on_disk: Vec<_> = ["a.png", "b.png", "c.png"]
            .iter()
            .map(|f| xmp::read(&dir.join(f)).keywords)
            .collect();
        fs::remove_dir_all(&dir).unwrap();
        assert!(all_written, "the files have {on_disk:?}");
        assert_eq!(shown_keywords, (name, "Smith, John".to_owned()));
    }

    /// Risk: thousands of keywords from a Lightroom import, a checkbox for each, make every frame
    /// slow.
    #[test]
    fn a_large_keyword_tree_is_laid_out_only_where_it_is_seen() {
        use eframe::egui;
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png"]);
        let (mut app, ctx) = app_on(&dir);
        read_panel(&mut app, &ctx);
        let tree: Vec<String> = (0..10_000).map(|i| format!("Keyword {i:05}")).collect();
        app.info_panel.set_keyword_tree(tree);
        let mut height = 0.0;
        let _ = ctx.run_ui(Default::default(), |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                app.keyword_tree(ui);
                height = ui.min_rect().height();
            });
        });
        let row = ctx.global_style().spacing.interact_size.y;
        assert!(height > 0.0 && height < 2_000.0 * row, "{height}");
    }

    /// Risk: a reader given up as stuck answers long after, and its rows show under the name of the
    /// image shown.
    #[test]
    fn an_answer_for_another_file_is_dropped() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png", "b.png"]);
        let (mut app, ctx) = app_on(&dir);
        read_panel(&mut app, &ctx);
        let a = dir.join("a.png");
        assert_eq!(app.path(app.list.shown()), a);
        // A stand-in for the reader, whose answers the test sends.
        let (answers, rx) = mpsc::channel();
        app.info_panel.exif_answers = rx;
        app.show_file(&ctx, 1);
        app.request_and_take_exif(&ctx);
        answers
            .send(super::ExifRead {
                path: a.clone(),
                identity: file_io::IdentityRead::in_a_test(a.clone(), None),
                rows: vec![("Camera", "late".into())],
                all: Vec::new(),
                meta: Default::default(),
                paths: Vec::new(),
                alt_text: Default::default(),
            })
            .unwrap();
        app.request_and_take_exif(&ctx);
        assert_eq!(app.info_panel.exif_row(&a, "Camera"), None);
    }

    /// Risk: the panel blinks at every image change, or shows the image before for as long as a
    /// read hangs.
    #[test]
    fn the_rows_before_stay_only_while_the_read_is_young() {
        use super::{Drawn, KEPT_WHILE_READING, drawn};
        let (a, b) = (Path::new("/p/a.jpg"), Path::new("/p/b.jpg"));
        let since = Instant::now();
        let young = since + KEPT_WHILE_READING / 5;
        let old = since + KEPT_WHILE_READING;
        assert_eq!(drawn(a, a, None, since), Drawn::AsRead);
        assert_eq!(drawn(a, b, None, since), Drawn::Not);
        assert_eq!(drawn(a, b, Some(since), since), Drawn::KeptWhileReading);
        assert_eq!(drawn(a, b, Some(since), young), Drawn::KeptWhileReading);
        assert_eq!(drawn(a, b, Some(since), old), Drawn::Not);
        // A name read again (another file has taken it) is kept a moment too, and no longer.
        assert_eq!(drawn(a, a, Some(since), young), Drawn::KeptWhileReading);
        assert_eq!(drawn(a, a, Some(since), old), Drawn::Not);
    }

    /// Also just before the end, worked out when the clock has passed it.
    #[test]
    fn kept_rows_always_ask_for_a_frame_after_them() {
        use super::{Drawn, KEPT_WHILE_READING, drawn, kept_for};
        let (a, b) = (Path::new("/p/a.jpg"), Path::new("/p/b.jpg"));
        let since = Instant::now();
        let tiny = Duration::from_micros(1);
        let last = since + KEPT_WHILE_READING - tiny;
        // The clock is past the end when the frame's moment is looked at.
        thread::sleep(KEPT_WHILE_READING + tiny);
        for now in [since, since + KEPT_WHILE_READING / 2, last] {
            assert_eq!(drawn(a, b, Some(since), now), Drawn::KeptWhileReading);
            assert_eq!(
                kept_for(Some(since), now),
                Some(since + KEPT_WHILE_READING - now)
            );
        }
        let end = since + KEPT_WHILE_READING;
        assert_eq!(drawn(a, b, Some(since), end), Drawn::Not);
        assert_eq!(kept_for(Some(since), end), None);
        assert_eq!(kept_for(None, last), None);
    }

    /// They cannot be edited meanwhile.
    #[test]
    fn a_read_that_does_not_answer_keeps_the_rows_before_a_moment() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png", "b.png"]);
        let (mut app, ctx) = app_on(&dir);
        read_panel(&mut app, &ctx);
        // A stand-in for a reader that does not answer.
        let (_answers, rx) = mpsc::channel::<super::ExifRead>();
        app.info_panel.exif_answers = rx;
        app.show_file(&ctx, 1);
        app.request_and_take_exif(&ctx);
        let b = dir.join("b.png");
        assert!(app.info_panel.exif_row(&b, "File size").is_some());
        let edit = app.info_panel.edit_drawn_for(&b).map(|(_, drawn)| drawn);
        assert_eq!(edit, Some(super::Drawn::KeptWhileReading));
        let past = Instant::now()
            .checked_sub(super::KEPT_WHILE_READING)
            .unwrap();
        app.info_panel.reading_since = Some(past);
        app.request_and_take_exif(&ctx);
        assert_eq!(app.info_panel.exif_row(&b, "File size"), None);
        assert!(app.info_panel.edit_drawn_for(&b).is_none());
    }

    /// Risk: for one frame the rows are drawn but not as kept, with their GPS link enabled.
    #[test]
    fn the_rows_and_whether_they_are_kept_are_decided_at_one_moment() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png", "b.png"]);
        let (mut app, ctx) = app_on(&dir);
        read_panel(&mut app, &ctx);
        // A stand-in for a reader that does not answer.
        let (_answers, rx) = mpsc::channel::<super::ExifRead>();
        app.info_panel.exif_answers = rx;
        app.show_file(&ctx, 1);
        let edge = Duration::from_millis(50);
        let since = Instant::now().checked_sub(super::KEPT_WHILE_READING - edge);
        app.info_panel.reading_since = since;
        app.request_and_take_exif(&ctx);
        // The time runs out after the drawing has begun.
        thread::sleep(edge * 2);
        let b = dir.join("b.png");
        let drawn = app.info_panel.rows_drawn_for(&b).map(|(_, drawn)| drawn);
        assert_eq!(drawn, Some(super::Drawn::KeptWhileReading));
    }

    /// Risk: the GPS link opens the place of the image before under the new image's name.
    #[cfg(feature = "accessibility")]
    #[test]
    fn the_rows_kept_of_the_image_before_are_disabled() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png", "b.png"]);
        let (mut app, ctx) = app_on(&dir);
        read_panel(&mut app, &ctx);
        // A stand-in for a reader that does not answer.
        let (_answers, rx) = mpsc::channel::<super::ExifRead>();
        app.info_panel.exif_answers = rx;
        let place = "59.9, 10.7";
        app.info_panel.exif = Some((dir.join("a.png"), vec![("GPS", place.into())]));
        ctx.enable_accesskit();
        let is_disabled = |app: &mut crate::App| {
            let mut found = None;
            for _ in 0..2 {
                let out = ctx.run_ui(Default::default(), |ui| app.info_panel(ui, true));
                let update = out.platform_output.accesskit_update.map(|u| u.nodes);
                for (_, node) in update.into_iter().flatten() {
                    if node.role() == eframe::egui::Role::Link && node.label() == Some(place) {
                        found = Some(node.is_disabled());
                    }
                }
            }
            found
        };
        assert_eq!(is_disabled(&mut app), Some(false));
        app.show_file(&ctx, 1);
        assert_eq!(is_disabled(&mut app), Some(true));
    }

    /// Risk: a screen reader reads the image before's EXIF as the new image's (#192).
    #[cfg(feature = "accessibility")]
    #[test]
    fn the_exif_windows_fields_kept_of_the_image_before_are_disabled() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png", "b.png"]);
        let (mut app, ctx) = app_on(&dir);
        read_panel(&mut app, &ctx);
        // A stand-in for a reader that does not answer.
        let (_answers, rx) = mpsc::channel::<super::ExifRead>();
        app.info_panel.exif_answers = rx;
        let model = "Test Camera 1";
        app.info_panel.exif_all = vec![("Camera", "Model".into(), model.into())];
        app.info_panel.is_exif_window_open = true;
        ctx.enable_accesskit();
        let is_disabled = |app: &mut crate::App| {
            let mut found = None;
            for _ in 0..2 {
                let out = ctx.run_ui(Default::default(), |ui| {
                    app.exif_fields_window(&ui.ctx().clone())
                });
                let update = out.platform_output.accesskit_update.map(|u| u.nodes);
                for (_, node) in update.into_iter().flatten() {
                    if node.role() == eframe::egui::Role::Label && node.value() == Some(model) {
                        found = Some(node.is_disabled());
                    }
                }
            }
            found
        };
        assert_eq!(is_disabled(&mut app), Some(false));
        app.show_file(&ctx, 1);
        assert_eq!(is_disabled(&mut app), Some(true));
    }

    /// It draws nothing once it is out.
    #[test]
    fn the_info_panel_slides_and_then_rests() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png"]);
        let (mut app, ctx) = app_on(&dir);
        // The image and its EXIF are in first.
        draw_until_answered(
            &mut app,
            &ctx,
            |app, ui| app.info_panel(ui, true),
            |app| app.list.decodes_pending().is_empty() && app.info_panel.metadata_edit.is_some(),
        );
        assert_panel_slides(|ui, is_shown| app.info_panel(ui, is_shown));
    }

    /// As it does in each frame it is drawn.
    fn read_panel(app: &mut crate::App, ctx: &eframe::egui::Context) {
        for _ in 0..500 {
            app.request_and_take_exif(ctx);
            if app.info_panel.metadata_edit.is_some() {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("the panel never read the file");
    }

    /// Risk: after another window's Rename Many swapped two names, an edit of the old photo's
    /// keywords is saved onto the other photo.
    #[test]
    fn the_panel_reads_again_a_name_that_another_file_has_taken() {
        let dir = temp_dir();
        for (name, keyword) in [("a.png", "first"), ("b.png", "second")] {
            image::RgbImage::new(4, 4).save(dir.join(name)).unwrap();
            crate::metadata::xmp::add_keywords(&dir.join(name), &[keyword.into()]).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        let before = app.list.identity(0);
        assert!(before.is_some(), "the listing gave no identity");
        read_panel(&mut app, &ctx);
        let keywords = |a: &crate::App| {
            let edit = a.info_panel.metadata_edit.as_ref();
            edit.map(|e| e.saved.keywords.clone())
        };
        assert_eq!(keywords(&app), Some(vec!["first".to_owned()]));
        let side = crate::metadata::xmp::sidecar;
        let (a, b, c) = (dir.join("a.png"), dir.join("b.png"), dir.join("c.png"));
        for (from, to) in [(&a, &c), (&b, &a), (&c, &b)] {
            fs::rename(from, to).unwrap();
            fs::rename(side(from), side(to)).unwrap();
        }
        app.start_listing(&ctx);
        wait_until(&mut app, &ctx, |a| a.list.identity(0) != before);
        let read_again = (0..500).any(|_| {
            app.request_and_take_exif(&ctx);
            thread::sleep(Duration::from_millis(10));
            keywords(&app) == Some(vec!["second".to_owned()])
        });
        assert!(
            read_again,
            "the panel shows the keywords of the photo before"
        );
    }

    /// Risk: an edit typed while Rename Many swaps two names is saved to the other photo.
    #[test]
    fn an_edit_follows_its_photo_through_a_rename() {
        let d = contract_folder();
        let (a, b) = (d.join("a.png"), d.join("b.png"));
        // The fixture's sidecars only say whose they are, which is not XMP to write into.
        for p in [&a, &b] {
            fs::remove_file(crate::metadata::xmp::sidecar(p)).unwrap();
        }
        let (mut app, ctx) = app_on(&d);
        app.show_file(&ctx, 0);
        read_panel(&mut app, &ctx);
        assert_eq!(
            app.info_panel.metadata_edit.as_ref().unwrap().file.path(),
            a
        );
        app.rename_in_background(
            &ctx,
            unlisted(vec![a.clone(), b.clone()]),
            vec![b.clone(), a.clone()],
            file_io::PickedFiles::new(vec![a.clone(), b.clone()]),
        );
        app.info_panel.metadata_edit.as_mut().unwrap().comment = "Red".into();
        let comment = |p: &std::path::Path| crate::metadata::xmp::read(p).comment;
        wait_until(&mut app, &ctx, |_| comment(&b) == "Red");
        assert_eq!(comment(&a), "");
    }

    /// Risk: coming back to the image while the next one is still being read shows the file as it
    /// was before the edit.
    #[test]
    fn an_edit_is_saved_when_its_image_is_left() {
        let dir = temp_dir();
        let a = dir.join("a.png");
        for p in [&a, &dir.join("b.png")] {
            image::RgbImage::new(4, 4).save(p).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        app.show_file(&ctx, 0);
        read_panel(&mut app, &ctx);
        // A long sidecar job of another file holds the one sidecar thread, so the save of the edit
        // cannot land before the panel reads the image again.
        let (release, released) = mpsc::channel::<()>();
        let other = vec![(dir.join("c.png"), ())];
        app.write_sidecars(
            &ctx,
            "Other",
            unlisted_with(other),
            move |_, _| released.recv().map_or(Ok(()), |()| Err(Default::default())),
            |_, _| None,
        );
        app.info_panel.metadata_edit.as_mut().unwrap().alt_text = "Red".into();
        app.show_file(&ctx, 1);
        app.request_and_take_exif(&ctx);
        app.show_file(&ctx, 0);
        app.request_and_take_exif(&ctx);
        drop(release);
        let shows_a = |app: &crate::App| {
            !app.file_operations.is_writing_sidecars()
                && app.info_panel.reread_after_write.is_none()
                && (app.info_panel.metadata_edit.as_ref()).is_some_and(|edit| edit.file.path() == a)
        };
        for _ in 0..500 {
            app.request_and_take_exif(&ctx);
            if shows_a(&app) {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(shows_a(&app), "the panel never read the image again");
        let edit = app.info_panel.metadata_edit.as_ref().unwrap();
        assert_eq!(edit.saved_alt_text.text, "Red");
    }

    /// Risk: text whose save failed counts as saved, so it is never written, though the panel shows
    /// it. Or it is tried again in each frame.
    #[test]
    fn text_that_could_not_be_saved_is_saved_when_a_field_is_left_again() {
        use crate::metadata::xmp;
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png"]);
        let file = dir.join("a.png");
        let (mut app, ctx) = app_on(&dir);
        read_panel(&mut app, &ctx);
        let written = |a: &crate::App| !a.file_operations.is_writing_sidecars();
        // No sidecar that Glimt can read, so its writes refuse it.
        fs::write(xmp::sidecar(&file), b"\xff\xfe not UTF-8").unwrap();
        let edit = app.info_panel.metadata_edit.as_mut().unwrap();
        (edit.keywords, edit.alt_text) = ("beach".into(), "A beach".into());
        app.save_metadata_edit(&ctx);
        // Typed while that save is on its way.
        app.info_panel.metadata_edit.as_mut().unwrap().comment = "Warm".into();
        wait_until(&mut app, &ctx, written);
        fs::remove_file(xmp::sidecar(&file)).unwrap();
        // As a close asks: the comment was never tried, and takes what failed with it.
        app.save_metadata_edit(&ctx);
        wait_until(&mut app, &ctx, written);
        let read = xmp::read(&file);
        assert_eq!(
            (read.keywords, &*read.comment),
            (vec!["beach".into()], "Warm")
        );
        let sidecar = fs::read_to_string(xmp::sidecar(&file)).unwrap();
        assert!(sidecar.contains(">A beach<"));

        fs::write(xmp::sidecar(&file), b"\xff\xfe not UTF-8").unwrap();
        app.info_panel.metadata_edit.as_mut().unwrap().comment = "Cold".into();
        app.save_metadata_edit(&ctx);
        wait_until(&mut app, &ctx, written);
        app.save_metadata_edit(&ctx);
        assert!(written(&app), "a failed save is tried again by itself");
        fs::remove_file(xmp::sidecar(&file)).unwrap();
        app.save_metadata_edit_and_what_failed(&ctx);
        wait_until(&mut app, &ctx, written);
        assert_eq!(xmp::read(&file).comment, "Cold");
    }

    /// Risk: a keyword that the user corrected is written, or taken off, when the save of the
    /// correction was on its way as the first one failed.
    #[test]
    fn a_failed_save_gives_way_to_what_was_changed_after_it() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png"]);
        let (mut app, ctx) = app_on(&dir);
        read_panel(&mut app, &ctx);
        let edit = app.info_panel.metadata_edit.as_mut().unwrap();
        let save = |edit: &mut super::MetadataEdit, field: &str| {
            edit.keywords = field.into();
            let changes = edit.take_changes();
            edit.send(changes, super::IfFailed::SendAgain)
        };
        let typo = save(edit, "Oslo, beech");
        let corrected = save(edit, "Oslo, beach");
        drop(typo);
        corrected.saved();
        edit.settle_sent_writes();
        assert_eq!(edit.keywords, "Oslo, beach");
        let unsaved = edit.unsaved.keywords.take().unwrap();
        assert_eq!(
            (unsaved.added, unsaved.removed),
            (vec!["Oslo".into()], vec![])
        );

        let taken_out = save(edit, "beach");
        let put_back = save(edit, "beach, Oslo");
        drop(taken_out);
        put_back.saved();
        edit.settle_sent_writes();
        assert!(edit.unsaved.is_empty() && edit.keywords == "beach, Oslo");

        // A box ticked in the tree goes back, and text being typed stays.
        edit.show_tick("Places|Bergen", true);
        let keywords = super::KeywordChange::between(&[], &["Bergen".into()]);
        let changes = super::FieldChanges {
            keywords: Some(keywords),
            ..super::FieldChanges::default()
        };
        let untick = super::IfFailed::Untick("Places|Bergen".into(), true);
        drop(edit.send(changes, untick));
        edit.settle_sent_writes();
        assert!(edit.paths.is_empty() && edit.keywords == "beach, Oslo");
    }

    /// Risk: a comment that a tool or another window wrote after a failed save is lost, with
    /// nothing typed since. Or the text is refused though nobody else wrote.
    #[test]
    fn text_sent_again_never_replaces_a_newer_one() {
        use crate::metadata::xmp;
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png"]);
        let file = dir.join("a.png");
        let (mut app, ctx) = app_on(&dir);
        read_panel(&mut app, &ctx);
        let written = |a: &crate::App| !a.file_operations.is_writing_sidecars();
        let mut save = |comment: &str| {
            let edit = app.info_panel.metadata_edit.as_mut().unwrap();
            (edit.comment, edit.alt_text) = (comment.into(), format!("{comment}!"));
            app.save_metadata_edit_and_what_failed(&ctx);
            wait_until(&mut app, &ctx, written);
        };
        let fail = || fs::write(xmp::sidecar(&file), b"\xff\xfe not UTF-8").unwrap();
        let read = || {
            let (meta, _, alt) = xmp::read_all(&file);
            (meta.comment, alt.text)
        };
        fail();
        save("Old");
        save("Older");
        fs::remove_file(xmp::sidecar(&file)).unwrap();
        save("Older");
        assert_eq!(read(), ("Older".into(), "Older!".into()));
        fail();
        save("Oldest");
        fs::remove_file(xmp::sidecar(&file)).unwrap();
        xmp::write_changed(&file, None, Some("New".into())).unwrap();
        let alt = xmp::AltTextChange {
            text: Some("New!".into()),
            ..Default::default()
        };
        xmp::write_alt_text(&file, &alt).unwrap();
        for _ in 0..2 {
            save("Oldest");
            assert_eq!(read(), ("New".into(), "New!".into()));
        }
        // Typed after it, so it counts.
        save("Newest");
        assert_eq!(read(), ("Newest".into(), "Newest!".into()));
    }

    /// Risk: keywords whose adding to the selected files was stopped are written to the shown one
    /// with the next edit.
    #[test]
    fn keywords_not_added_leave_the_panel_again() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png"]);
        let (mut app, ctx) = app_on(&dir);
        crate::metadata::xmp::add_keywords(&dir.join("a.png"), &["beach".into()]).unwrap();
        read_panel(&mut app, &ctx);
        fs::write(
            crate::metadata::xmp::sidecar(&dir.join("a.png")),
            b"\xff\xfe",
        )
        .unwrap();
        let targets = app.targets().unwrap();
        app.add_keywords_to_selected(&ctx, targets, vec!["Beach".into(), "Oslo".into()]);
        wait_until(&mut app, &ctx, |a| !a.file_operations.is_writing_sidecars());
        let edit = app.info_panel.metadata_edit.as_mut().unwrap();
        edit.settle_sent_writes();
        assert!(
            edit.unsaved.is_empty() && edit.keywords == "beach",
            "{}",
            edit.keywords
        );
    }

    /// As another window or a Lightroom import writes them.
    #[test]
    fn an_edit_in_the_panel_keeps_keywords_written_meanwhile() {
        let dir = temp_dir();
        let file = dir.join("a.png");
        image::RgbImage::new(4, 4).save(&file).unwrap();
        let (mut app, ctx) = app_on(&dir);
        read_panel(&mut app, &ctx);
        crate::metadata::xmp::add_keywords(&file, &["Oslo".into()]).unwrap();
        app.info_panel.metadata_edit.as_mut().unwrap().keywords = "beach".into();
        app.save_metadata_edit(&ctx);
        wait_until(&mut app, &ctx, |a| !a.file_operations.is_writing_sidecars());
        assert_eq!(
            crate::metadata::xmp::read(&file).keywords,
            ["Oslo", "beach"]
        );
    }

    /// Saved after the listing ended, and saved while the rows were unchecked with the other folder
    /// opened before the listing ended. Risk: the keyword is lost.
    #[test]
    fn an_edit_read_from_a_saved_row_is_saved_when_another_folder_opens() {
        let _lists = saved_lists_held();
        let dir = temp_dir();
        let other = dir.with_extension("other");
        for d in [&dir, &other] {
            let _ = fs::remove_dir_all(d);
            fs::create_dir_all(d).unwrap();
        }
        save_images(&dir, 4, &["a.png"]);
        save_images(&other, 4, &["c.png"]);
        let (mut app, ctx) = app_on(&dir);
        let dir = crate::files::base::paths::real_dir(&dir);
        let other = crate::files::base::paths::real_dir(&other);
        let file = dir.join("a.png");
        app.set_remember_file_lists(true);
        app.refresh(&ctx);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        let c = &app.config;
        let order = (c.sort, c.sort_ascending, c.sort_case_sensitive);
        let key = crate::model::saved_list::ListKey::of(&dir, false, app.config.show_hidden, order);
        // The listing saves after it sent its list, so the test waits for the file.
        let saved = || {
            (0..250).find_map(|_| {
                file_io::wait_for_queued_writes();
                crate::model::saved_list::read(&key).or_else(|| {
                    thread::sleep(Duration::from_millis(20));
                    None
                })
            })
        };
        assert!(saved().is_some());
        // The folder opened again shows its saved rows, and the panel reads the first one.
        let show_saved_rows = |app: &mut crate::App| {
            open_now(app, &ctx, dir.clone());
            app.take_saved_list(&ctx, saved().unwrap());
            assert!(app.list.has_unchecked_entries());
            app.info_panel.metadata_edit = None;
            read_panel(app, &ctx);
        };
        let sidecars_written = |app: &mut crate::App| {
            wait_until(app, &ctx, |a| !a.file_operations.is_writing_sidecars());
        };
        // The listing ends, the keyword is typed, another folder opens, and the edit is saved.
        show_saved_rows(&mut app);
        wait_until(&mut app, &ctx, |a| {
            !a.folder.is_listing() && !a.list.has_unchecked_entries()
        });
        app.info_panel.metadata_edit.as_mut().unwrap().keywords = "beach".into();
        open_now(&mut app, &ctx, other.clone());
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        app.request_and_take_exif(&ctx);
        sidecars_written(&mut app);
        assert_eq!(crate::metadata::xmp::read(&file).keywords, ["beach"]);
        // Saved while the rows are unchecked, the edit waits, and is written when another folder
        // opens before the listing ends.
        show_saved_rows(&mut app);
        app.info_panel.metadata_edit.as_mut().unwrap().keywords = "beach, sea".into();
        app.save_metadata_edit(&ctx);
        open_now(&mut app, &ctx, other.clone());
        sidecars_written(&mut app);
        assert_eq!(crate::metadata::xmp::read(&file).keywords, ["beach", "sea"]);
        app.set_remember_file_lists(false);
        file_io::wait_for_queued_writes();
        for d in [&dir, &other] {
            fs::remove_dir_all(d).unwrap();
        }
    }

    /// Risk: after a look that failed on a share, a keyword goes into the sidecar of a file another
    /// program put at the name.
    #[test]
    fn an_edit_whose_look_failed_takes_the_lists_identity() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png"]);
        let (mut app, ctx) = app_on(&dir);
        // The folder is read again only for a refusal (`ListIsOld`), not for the change.
        app.config.auto_refresh = false;
        let a = app.path(0);
        assert!(
            app.list.identity(0).is_some(),
            "the listing gave no identity"
        );
        let share = SimulatedShare::over(a.parent().unwrap());
        share.fails(&a, libc::EIO);
        read_panel(&mut app, &ctx);
        drop(share);
        fs::rename(&a, dir.join("kept.png")).unwrap();
        image::RgbImage::new(2, 2).save(&a).unwrap();
        let before = app.folder.last_listed();
        app.info_panel.metadata_edit.as_mut().unwrap().keywords = "beach".into();
        app.save_metadata_edit(&ctx);
        wait_until(&mut app, &ctx, |a| !a.file_operations.is_writing_sidecars());
        assert!(fs::symlink_metadata(crate::metadata::xmp::sidecar(&a)).is_err());
        let refused = |a: &crate::App| a.folder.last_listed() > before;
        assert!(
            run_background_until(&mut app, &ctx, refused),
            "not read again"
        );
    }

    /// The list forgot the file's identity until the next listing. Risk: a keyword typed before it
    /// goes into the sidecar of a file another program put at the name (#348).
    #[test]
    fn an_edit_of_a_file_glimt_wrote_anew_keeps_the_identity_read() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png"]);
        let (mut app, ctx) = app_on(&dir);
        // The folder is read again only for a refusal (`ListIsOld`), not for the changes.
        app.config.auto_refresh = false;
        let a = app.path(0);
        assert!(
            app.list.identity(0).is_some(),
            "the listing gave no identity"
        );
        // Glimt writes the file anew under another inode, as a turn saved does.
        save_images(&dir, 3, &["new.png"]);
        fs::rename(dir.join("new.png"), &a).unwrap();
        app.files_changed(&ctx, slice::from_ref(&a));
        read_panel(&mut app, &ctx);
        // Another program puts another file at the name before the listing.
        fs::rename(&a, dir.join("kept.png")).unwrap();
        image::RgbImage::new(2, 2).save(&a).unwrap();
        app.info_panel.metadata_edit.as_mut().unwrap().keywords = "beach".into();
        app.save_metadata_edit(&ctx);
        wait_until(&mut app, &ctx, |a| !a.file_operations.is_writing_sidecars());
        assert!(fs::symlink_metadata(crate::metadata::xmp::sidecar(&a)).is_err());
    }

    /// The file given at open has no identity in the list yet. Risk: a keyword goes into the
    /// sidecar of a file another program put at the name.
    #[test]
    fn an_edit_of_a_file_shown_before_its_listing_keeps_the_identity_read() {
        let dir = temp_dir();
        let start = dir.with_extension("start");
        for d in [&dir, &start] {
            let _ = fs::remove_dir_all(d);
            fs::create_dir_all(d).unwrap();
        }
        save_images(&dir, 4, &["a.png"]);
        let (mut app, ctx) = app_on(&start);
        // The folder is read again only for a refusal (`ListIsOld`), not for the change.
        app.config.auto_refresh = false;
        let a = crate::files::base::paths::real_dir(&dir).join("a.png");
        open_now(&mut app, &ctx, a.clone());
        assert_eq!(app.list.files(), ["a.png"]);
        assert!(app.folder.is_listing() && app.list.identity(0).is_none());
        read_panel(&mut app, &ctx);
        // Another program puts another file at the name before the listing is taken.
        fs::rename(&a, dir.join("kept.png")).unwrap();
        image::RgbImage::new(2, 2).save(&a).unwrap();
        app.info_panel.metadata_edit.as_mut().unwrap().keywords = "beach".into();
        app.save_metadata_edit(&ctx);
        wait_until(&mut app, &ctx, |a| {
            !a.file_operations.is_writing_sidecars() && !a.folder.is_listing()
        });
        assert!(fs::symlink_metadata(crate::metadata::xmp::sidecar(&a)).is_err());
        for d in [&dir, &start] {
            fs::remove_dir_all(d).unwrap();
        }
    }

    /// A listing whose rows have no identity stands in for a FAT card's, and the file put anew
    /// under another inode for the one such a file system makes up. Risk: an edit typed long after
    /// a photo on a card was opened is refused as of another file.
    #[test]
    fn an_edit_forgets_the_identity_read_when_the_listing_finds_none() {
        let dir = temp_dir();
        let start = dir.with_extension("start");
        for d in [&dir, &start] {
            let _ = fs::remove_dir_all(d);
            fs::create_dir_all(d).unwrap();
        }
        save_images(&dir, 4, &["a.png"]);
        let (mut app, ctx) = app_on(&start);
        app.config.auto_refresh = false;
        let a = crate::files::base::paths::real_dir(&dir).join("a.png");
        open_now(&mut app, &ctx, a.clone());
        read_panel(&mut app, &ctx);
        let read = app.info_panel.metadata_edit.as_ref().unwrap();
        assert!(read.file.identity().is_some(), "the read kept no identity");
        app.take_listed_files(&ctx, vec![("a.png".into(), None)], true);
        app.request_and_take_exif(&ctx);
        // The same picture under another inode.
        fs::copy(&a, dir.join("copy.png")).unwrap();
        fs::rename(dir.join("copy.png"), &a).unwrap();
        app.info_panel.metadata_edit.as_mut().unwrap().keywords = "beach".into();
        app.save_metadata_edit(&ctx);
        wait_until(&mut app, &ctx, |a| {
            !a.file_operations.is_writing_sidecars() && !a.folder.is_listing()
        });
        assert_eq!(crate::metadata::xmp::read(&a).keywords, ["beach"]);
        for d in [&dir, &start] {
            fs::remove_dir_all(d).unwrap();
        }
    }

    /// Risk: the panel sends both fields as it read them, and the empty one clears the description.
    #[test]
    fn an_alt_text_edit_in_the_panel_keeps_a_description_written_meanwhile() {
        let dir = temp_dir();
        let file = dir.join("a.png");
        image::RgbImage::new(4, 4).save(&file).unwrap();
        let (mut app, ctx) = app_on(&dir);
        read_panel(&mut app, &ctx);
        let elsewhere = crate::metadata::xmp::AltTextChange {
            text: None,
            extended_description: Some("Two children on a pier".into()),
        };
        crate::metadata::xmp::write_alt_text(&file, &elsewhere).unwrap();
        app.info_panel.metadata_edit.as_mut().unwrap().alt_text = "Pier".into();
        app.save_metadata_edit(&ctx);
        wait_until(&mut app, &ctx, |a| !a.file_operations.is_writing_sidecars());
        let alt_text = crate::metadata::xmp::read_all(&file).2;
        assert_eq!(alt_text.text, "Pier");
        assert_eq!(alt_text.extended_description, "Two children on a pier");
    }

    /// Such as by a tool that describes it.
    #[test]
    fn a_changed_shown_file_is_read_again_in_the_info_panel() {
        let dir = temp_dir();
        let file = dir.join("a.png");
        image::RgbImage::new(4, 4).save(&file).unwrap();
        let (mut app, ctx) = app_on(&dir);
        read_panel(&mut app, &ctx);
        crate::metadata::xmp::add_keywords(&file, &["beach".into()]).unwrap();
        app.files_changed(&ctx, slice::from_ref(&file));
        read_panel(&mut app, &ctx);
        assert_eq!(
            app.info_panel
                .metadata_edit
                .as_ref()
                .unwrap()
                .saved
                .keywords,
            ["beach"]
        );
    }

    /// The panel keeps showing the edit, not to be edited, until no sidecar job runs. Another image
    /// shown meanwhile ends the wait.
    #[test]
    fn a_reread_waits_for_the_panels_own_save() {
        let dir = temp_dir();
        let file = dir.join("a.png");
        image::RgbImage::new(4, 4).save(&file).unwrap();
        save_images(&dir, 4, &["b.png"]);
        let (mut app, ctx) = app_on(&dir);
        crate::support::test_support::wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        app.show_file(&ctx, 0);
        read_panel(&mut app, &ctx);
        // A long sidecar job of another file holds the one sidecar thread until `other` is dropped,
        // so the panel's own save waits behind it. A job that is only counted would let the save
        // end before the panel looked.
        let (other, hold) = mpsc::channel::<()>();
        let b = vec![(dir.join("b.png"), ())];
        app.write_sidecars(
            &ctx,
            "Other",
            unlisted_with(b),
            move |_, _| hold.recv().map_or(Ok(()), |()| Err(Default::default())),
            |_, _| None,
        );
        app.info_panel.metadata_edit.as_mut().unwrap().keywords = "sea".into();
        app.files_changed(&ctx, slice::from_ref(&file));
        app.request_and_take_exif(&ctx);
        assert!(
            app.info_panel.metadata_edit.is_some() && app.info_panel.reread_after_write.is_some()
        );
        // Its fields show the file as it was, so they cannot be edited while it waits.
        let mut enabled = true;
        let _ = ctx.run_ui(Default::default(), |ui| {
            app.meta_fields(ui);
            enabled = ui.is_enabled();
        });
        assert!(!enabled, "the waiting panel's fields can be edited");
        drop(other);
        let written = |a: &crate::App| !a.file_operations.is_writing_sidecars();
        crate::support::test_support::wait_until(&mut app, &ctx, written);
        app.request_and_take_exif(&ctx);
        assert!(app.info_panel.reread_after_write.is_none());
        read_panel(&mut app, &ctx);
        assert_eq!(
            app.info_panel
                .metadata_edit
                .as_ref()
                .unwrap()
                .saved
                .keywords,
            ["sea"]
        );
        // Another image shown while the wait runs ends it, and its own panel is read.
        let other = app
            .start_job_of("Other", 1, jobs::JobWrites::TheirSidecars, Vec::new())
            .unwrap();
        app.files_changed(&ctx, slice::from_ref(&file));
        app.show_file(&ctx, 1);
        app.request_and_take_exif(&ctx);
        assert!(app.info_panel.reread_after_write.is_none());
        drop(other);
    }

    /// A long job of other files does not hold up its reread, and an image shown again while a job
    /// still writes it is read once that job is over.
    #[test]
    fn the_panel_waits_only_for_writes_of_its_file() {
        let dir = temp_dir();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        image::RgbImage::new(4, 4).save(&a).unwrap();
        image::RgbImage::new(4, 4).save(&b).unwrap();
        let (mut app, ctx) = app_on(&dir);
        crate::support::test_support::wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        app.show_file(&ctx, 0);
        read_panel(&mut app, &ctx);
        let other = app
            .start_job_of("Other", 1, jobs::JobWrites::TheirSidecars, vec![b.clone()])
            .unwrap();
        app.files_changed(&ctx, slice::from_ref(&a));
        app.request_and_take_exif(&ctx);
        assert!(
            app.info_panel.reread_after_write.is_none(),
            "it waits for b.png's job"
        );
        drop(other);
        let writing = app
            .start_job_of("Saving", 1, jobs::JobWrites::TheirSidecars, vec![a.clone()])
            .unwrap();
        app.show_file(&ctx, 1);
        app.request_and_take_exif(&ctx);
        assert!(
            app.info_panel.reread_after_write.is_none(),
            "b.png waits for a.png's job"
        );
        app.show_file(&ctx, 0);
        app.request_and_take_exif(&ctx);
        assert!(
            app.info_panel.reread_after_write.is_some(),
            "a.png is read before its save"
        );
        assert_ne!(app.info_panel.exif_asked.as_ref().map(|a| &a.0), Some(&a));
        drop(writing);
        app.request_and_take_exif(&ctx);
        assert!(app.info_panel.reread_after_write.is_none());
        assert_eq!(app.info_panel.exif_asked.as_ref().map(|a| &a.0), Some(&a));
    }

    /// Risk: the answer is judged by the row of the file shown, and the keywords typed in its edit
    /// are refused for good while the panel shows them as saved.
    #[test]
    fn an_answer_taken_while_another_file_waits_is_read_again() {
        let dir = temp_dir();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        image::RgbImage::new(4, 4).save(&a).unwrap();
        image::RgbImage::new(4, 4).save(&b).unwrap();
        let (mut app, ctx) = app_on(&dir);
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        // A stand-in for the reader, whose answers the test sends.
        let (answers, rx) = mpsc::channel();
        app.info_panel.exif_answers = rx;
        let answer_of_a = |app: &crate::App| super::ExifRead {
            path: a.clone(),
            identity: file_io::IdentityRead::in_a_test(a.clone(), app.list.identity(0)),
            rows: Vec::new(),
            all: Vec::new(),
            meta: Default::default(),
            paths: Vec::new(),
            alt_text: Default::default(),
        };
        app.show_file(&ctx, 0);
        app.request_and_take_exif(&ctx);
        // b's sidecar is being written, so b is read only once that job is over.
        let writing = app
            .start_job_of("Saving", 1, jobs::JobWrites::TheirSidecars, vec![b.clone()])
            .unwrap();
        app.show_file(&ctx, 1);
        app.request_and_take_exif(&ctx);
        assert!(app.info_panel.reread_after_write.is_some());
        answers.send(answer_of_a(&app)).unwrap();
        app.request_and_take_exif(&ctx);
        // Back on a, whose read the reader answers again if it is asked for again.
        app.show_file(&ctx, 0);
        app.request_and_take_exif(&ctx);
        answers.send(answer_of_a(&app)).unwrap();
        app.request_and_take_exif(&ctx);
        app.info_panel.metadata_edit.as_mut().unwrap().keywords = "sea".into();
        app.save_metadata_edit(&ctx);
        drop(writing);
        let written = |a: &crate::App| !a.file_operations.is_writing_sidecars();
        wait_until(&mut app, &ctx, written);
        assert_eq!(crate::metadata::xmp::read(&a).keywords, ["sea"]);
        assert_eq!(app.window.failed_writes_told(), 0);
    }
}
