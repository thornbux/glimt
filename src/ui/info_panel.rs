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
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// How long the panel keeps drawing what it read of the image before, while the read of the
/// image shown now has not answered. A read answers within a frame or two from a local disk, so
/// the panel does not blink at each image. A read that hangs on a share leaves the panel without
/// the rows after this, so they are never taken for the shown image's own for long.
const KEPT_WHILE_READING: Duration = Duration::from_millis(500);

/// The label of the panel's row of the file's size, which the template field %file_size% fills
/// from too.
pub(crate) const FILE_SIZE: &str = "File size";

/// A file's EXIF from the reader thread.
pub(crate) struct ExifRead {
    path: PathBuf,
    /// The identity of the file at the path, taken before it was read.
    identity: IdentityRead,
    /// The info panel's rows, and every field for the EXIF window.
    rows: Vec<(&'static str, String)>,
    all: Vec<(&'static str, String, String)>,
    /// Keywords and comment, their keyword tree paths, and the alt text and description.
    meta: xmp::KeywordsAndComment,
    paths: Vec<String>,
    alt_text: xmp::AltText,
}

/// How what the panel read of a file is drawn while another file may be shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Drawn {
    /// It was read of the shown file, and is drawn as it is.
    AsRead,
    /// It was read of the file shown before, and is drawn without being edited while the read
    /// of the shown file is young (`KEPT_WHILE_READING`).
    KeptWhileReading,
    /// It is not drawn.
    Not,
}

/// Keywords, comment, alt text and extended description of the shown image as being edited in
/// the info panel, and as last read or saved, to tell whether they changed.
pub(crate) struct MetadataEdit {
    /// The file it was read from, at its path and known by the identity the look before the
    /// read found, as the list's row of that path judges it (`ListedFile::read_for_an_edit`):
    /// the list's where that look could not tell, and none where the listing found no identity
    /// on the file's disk, as on a FAT card, also when the listing comes after the read
    /// (`request_and_take_exif`). When it is known, its save is refused when another file has
    /// taken the name since. What the list knows of its entries is asked at the save
    /// (`write_sidecars`), not kept from the read, as the list may have been checked or replaced
    /// in between.
    pub(crate) file: ListedFile,
    keywords: String,
    comment: String,
    pub(crate) saved: xmp::KeywordsAndComment,
    /// Its keyword tree paths, which tick the tree's boxes with `saved`'s keywords.
    paths: Vec<String>,
    /// The IPTC alt text and extended description as edited, and as last read or saved.
    alt_text: String,
    extended_description: String,
    pub(crate) saved_alt_text: xmp::AltText,
}

impl MetadataEdit {
    /// Returns the keywords that the keywords field means: the saved keywords with the field's
    /// change applied. A saved keyword that holds a comma ("Smith, John") stays one keyword
    /// while the field still holds it, where a split of the text at commas makes two.
    fn keywords_meant(&self) -> Vec<String> {
        let mut keywords = self.saved.keywords.clone();
        KeywordChange::made_by_field(&self.saved.keywords, &self.keywords).apply(&mut keywords);
        keywords
    }
}

/// A keyword of the keyword tree, by its whole path, and the keywords below it by name. The
/// root has an empty path.
#[derive(Default)]
pub(crate) struct KeywordNode {
    path: String,
    children: std::collections::BTreeMap<String, KeywordNode>,
}

impl KeywordNode {
    /// Builds the tree of the keyword tree's `paths`, with a keyword for each level of a path
    /// also when the tree has no line of its own for it.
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

    /// The rows of the tree as it is shown: each keyword with its depth and name, and the
    /// keywords below one only when it is in `open`.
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

/// The info panel and the EXIF window: what is read of the shown image, and what is being edited.
pub(crate) struct InfoPanel {
    /// To the EXIF reader, and its answers. The reader skips a request when the newest one it
    /// shares with the panel names another file, so fast browsing never queues up.
    exif_requests: mpsc::Sender<PathBuf>,
    exif_newest_request: Arc<Mutex<PathBuf>>,
    exif_answers: mpsc::Receiver<ExifRead>,
    /// The file the info panel asked for last, with the identity the list knew it by then, and
    /// the panel's rows as read for a file.
    exif_asked: Option<(PathBuf, Identity)>,
    exif: Option<(PathBuf, Vec<(&'static str, String)>)>,
    /// The moment the panel turned to another file than the one it read last, while that read
    /// has not answered. It is None once the read of the file asked for has answered.
    reading_since: Option<Instant>,
    /// The moment that the panel, the EXIF window and the full screen info are drawn at
    /// (`drawn`). `request_and_take_exif` reads the clock once before they are drawn, so the
    /// rows and whether they are kept of the image before are decided at one moment. Before,
    /// each read the clock, and at the end of `KEPT_WHILE_READING` the rows of the image before
    /// could be drawn enabled for a frame, with their GPS link live.
    drawn_at: Instant,
    /// Every EXIF field of the shown image, for the EXIF window (Ctrl+E).
    exif_all: Vec<(&'static str, String, String)>,
    /// View → EXIF Window is open.
    is_exif_window_open: bool,
    /// Keywords, comment, alt text and extended description in the info panel; saved when a field
    /// loses the focus, or another image is shown.
    metadata_edit: Option<MetadataEdit>,
    /// The file whose panel is to be read once the sidecar jobs that write it are over
    /// (`read_info_again`, or an image shown while its own save waits in the writer). Read at
    /// once, it could read the file before the writer reached it. The panel's fields cannot be
    /// edited meanwhile, as they show the file as it was.
    reread_after_write: Option<(PathBuf, Vec<std::sync::Weak<crate::files::file_ops::Job>>)>,
    /// Alt+K: put the focus in the keywords field when the panel shows next.
    keywords_take_focus: bool,
    /// The keyword tree (Geeqie's), as paths "Places|Norway|Oslo", sorted; in the info panel.
    keyword_tree: Vec<String>,
    /// The keyword tree's levels, built when the tree changes and not in every frame, because
    /// a Lightroom import can give it thousands of keywords.
    keyword_nodes: KeywordNode,
    /// The last name of each path in the keyword tree, in lower case, built with the levels.
    keyword_names: HashSet<String>,
    /// The paths of the keywords opened in the tree, which show the keywords below them.
    open_keywords: HashSet<String>,
    /// A path being typed to add to the keyword tree.
    new_keyword: String,
    /// The keyword tree as its file has it once this window's last change is written, with
    /// what other windows wrote there meanwhile.
    keyword_tree_written: Receiving<Vec<String>>,
}

impl InfoPanel {
    /// The EXIF reader started, with the keyword tree as `main` read it (`read_keyword_tree`).
    /// On a share it waits for the images `awaited` first.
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

    /// Takes the keyword tree as its file has it once this window's last change is written.
    /// So another window's keywords show here after this window's next change, as they did
    /// when the window wrote the file itself.
    pub(crate) fn receive_keyword_tree(&mut self) {
        if let Took::Answer(tree) = self.keyword_tree_written.take() {
            self.set_keyword_tree(tree);
        }
    }

    /// Makes `tree` the keyword tree, and builds its levels and names once for the frames that
    /// draw it.
    pub(crate) fn set_keyword_tree(&mut self, tree: Vec<String>) {
        self.keyword_nodes = KeywordNode::of(&tree);
        self.keyword_names = (tree.iter())
            .map(|p| p.rsplit('|').next().unwrap_or(p).to_lowercase())
            .collect();
        self.keyword_tree = tree;
    }

    /// Returns how what was read of `read` is drawn for the shown file `shown`, at the moment
    /// `drawn_at` that the drawing reads as now.
    fn drawn(&self, read: &Path, shown: &Path) -> Drawn {
        drawn(read, shown, self.reading_since, self.drawn_at)
    }

    /// Returns the info panel's rows to draw for the shown file `shown`, and how they are drawn,
    /// decided at one moment. The EXIF window's fields are read with the rows, so they are drawn
    /// in the same way. Returns `None` when none are drawn.
    fn rows_drawn_for(&self, shown: &Path) -> Option<(&[(&'static str, String)], Drawn)> {
        let (read, rows) = self.exif.as_ref()?;
        let drawn = self.drawn(read, shown);
        (drawn != Drawn::Not).then_some((rows.as_slice(), drawn))
    }

    /// Returns the edit to draw for the shown file `shown` and how it is drawn, or None when
    /// none is drawn.
    fn edit_drawn_for(&self, shown: &Path) -> Option<(&MetadataEdit, Drawn)> {
        let edit = self.metadata_edit.as_ref()?;
        Some((edit, self.drawn(edit.file.path(), shown))).filter(|(_, d)| *d != Drawn::Not)
    }

    /// Returns the info panel's row `label` as it is drawn for the shown file `shown`.
    pub(crate) fn exif_row(&self, shown: &Path, label: &str) -> Option<&str> {
        let (rows, _) = self.rows_drawn_for(shown)?;
        rows.iter().find(|r| r.0 == label).map(|r| r.1.as_str())
    }

    /// Returns the keywords and comment as they are drawn for the shown file `shown`.
    pub(crate) fn saved_drawn_for(&self, shown: &Path) -> Option<&xmp::KeywordsAndComment> {
        self.edit_drawn_for(shown).map(|(edit, _)| &edit.saved)
    }

    /// What the panel edits of `path`, when it is that file's. A screen reader reads only
    /// this, never what is kept of the image before, as it would be read out as this image's.
    #[cfg(feature = "accessibility")]
    pub(crate) fn metadata_edit_of(&self, path: &Path) -> Option<&MetadataEdit> {
        self.metadata_edit
            .as_ref()
            .filter(|m| m.file.path() == path)
    }

    /// View → EXIF Window, open or closed.
    pub(crate) fn toggle_exif_window(&mut self) {
        self.is_exif_window_open = !self.is_exif_window_open;
    }

    pub(crate) fn exif_window_open(&self) -> bool {
        self.is_exif_window_open
    }

    /// Alt+K: the keywords field takes the focus when the panel shows next.
    pub(crate) fn focus_keywords(&mut self) {
        self.keywords_take_focus = true;
    }
}

impl crate::App {
    // ---- EXIF, keywords, comment and marks ----

    /// Ask the EXIF reader for the shown image (once per image) and take what has arrived.
    pub(crate) fn request_and_take_exif(&mut self, ctx: &egui::Context) {
        self.info_panel.drawn_at = Instant::now();
        self.reread_when_written();
        let path = self.path(self.list.shown());
        // A file whose listing found no identity on its disk (on a FAT card, say) is not told
        // apart by an identity that a read looked up before the listing came, as such a file
        // system may make up another one once the file has left its cache. So the edit read
        // from it takes the listing's none, as a read after the listing would have
        // (`ListedFile::settled_on`). The identity read counts only in the moment before the
        // listing.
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
        // The edit of the image before is saved as soon as another image is shown, before this
        // one's read is asked for. Saved only at the next answer, it could still wait when the
        // user came back, and the panel then read the file as it was before the edit.
        if (self.info_panel.metadata_edit.as_ref())
            .is_some_and(|e| is_another(e.file.path(), e.file.identity()))
        {
            self.save_metadata_edit(ctx);
        }
        let asked_again =
            (self.info_panel.exif_asked.as_ref()).is_none_or(|(file, of)| is_another(file, *of));
        // An image shown again while its own save still waits behind a long job (a Lightroom
        // import) is read once the save is written, or the panel would show it without the save.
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
        // Only the answer for the file asked last is taken. A reader given up as stuck answers
        // when its read returns at last, and that answer is of a file shown long before.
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
            // The shown file's row judges the identity read. A file whose listing found no
            // identity on its disk (on a FAT card, say) is not told apart by the one read, which
            // such a file system may make up anew at each look. Every other file keeps the
            // identity read. That holds for a file not listed yet, which has no identity from the
            // list: an entry that no listing has checked, whose edit is written with the identity
            // read checked when its list goes away (`end_sidecar_writes_waiting_for_the_list`),
            // and the file given at open, shown before its folder's listing. A read whose look
            // could not tell, as on a share that dropped, takes the list's identity, so that its
            // edit is checked (`ListedFile::read_for_an_edit`).
            let listed = self.list.listed_identity(&self.folder, self.list.shown());
            // An answer of a file that is no longer shown makes no edit, because the row of
            // the shown file tells nothing of it. That happens when the file shown now waits
            // for its own write (`reread_after_write`) and so was not asked for. The file is
            // asked for again when it is shown, and its answer is then judged by its own row.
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
                self.info_panel.metadata_edit = Some(MetadataEdit {
                    file,
                    keywords: meta.keywords_text(),
                    comment: meta.comment.clone(),
                    saved: meta,
                    paths,
                    alt_text: alt_text.text.clone(),
                    extended_description: alt_text.extended_description.clone(),
                    saved_alt_text: alt_text,
                });
            }
            self.info_panel.exif = Some((path, rows));
            self.info_panel.exif_all = all;
            self.info_panel.reading_since = None;
        }
        // The frame after the read of the file before stops being drawn, also when nothing
        // else asks for one.
        let (since, now) = (self.info_panel.reading_since, self.info_panel.drawn_at);
        if let Some(left) = kept_for(since, now) {
            ctx.request_repaint_after(left);
        }
    }

    /// File and EXIF details of the shown image, read in the background (Ctrl+K). The panel
    /// slides in and out as `is_shown` changes, and reads nothing while it is not shown.
    pub(crate) fn info_panel(&mut self, ui: &mut egui::Ui, is_shown: bool) {
        if is_shown {
            self.request_and_take_exif(ui.ctx());
        }
        egui::Panel::right("exif")
            .resizable(true)
            .default_size(240.0)
            .drag_to_open(false)
            // The panel's own flips (a double-click on its edge, a drag past its smallest size)
            // go to a copy, so that only Ctrl+K and the menu change the setting.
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
                        // The rows of the image before stay only while the read of this one is
                        // young, as a read that does not answer would leave them for good.
                        let shown = self.path(self.list.shown());
                        // The rows kept of the image before are disabled, as its fields below
                        // are, so that its GPS link cannot be clicked under this image's name
                        // and a screen reader reads them as unavailable.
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

    /// Keywords and comment of the shown image, as in Geeqie's info sidebar, with its alt text and
    /// extended description.
    pub(crate) fn meta_fields(&mut self, ui: &mut egui::Ui) {
        let path = self.path(self.list.shown());
        // While the file is to be read again, its fields show it as it was: an edit there would
        // write that over what changed it.
        if self.info_panel.reread_after_write.is_some() {
            ui.disable();
        }
        // The fields of the image before stay, but cannot be edited, while this one's read is
        // young. Typed there, the text would go to the image before.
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
            self.save_metadata_edit(ui.ctx());
        }
    }

    /// The keyword tree as in Geeqie's sidebar: a box for each keyword, ticked when the shown
    /// image has it; a click sets it on the selected images (or the shown one), or takes it off.
    pub(crate) fn keyword_tree(&mut self, ui: &mut egui::Ui) {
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
        // The button first, from the right, so the field takes exactly what is left: a field
        // too wide makes the panel grow a little on every frame.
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
            // The edit is saved also when the search refuses the targets.
            self.save_metadata_edit(ui.ctx());
            if let Some(targets) = self.targets() {
                self.set_keyword_on_files(ui.ctx(), targets, tag, on);
            }
        }
    }

    /// Add `add` to the keyword tree in `$XDG_CONFIG_HOME/glimt/keywords`, or take `remove` and
    /// the paths below it out: this change alone, on the file as it is now, so what another
    /// window changed meanwhile stays. The window's tree changes at once, and the file in the
    /// writer's thread, as a home on a share that stopped answering would hold the window.
    pub(crate) fn change_keyword_tree(&mut self, add: Vec<String>, remove: Option<String>) {
        let tree =
            xmp::keyword_tree_changed(&self.info_panel.keyword_tree, add.clone(), remove.clone());
        self.info_panel.set_keyword_tree(tree);
        // Locked settings (--lock-settings, a kiosk): the tree changes for this session only,
        // as the other settings do, and the file is not written.
        let Some(p) = keyword_tree_path().filter(|_| !config::locked()) else {
            return;
        };
        // The tree as written comes back, with what other windows wrote there meanwhile.
        let (tx, rx) = mpsc::channel();
        self.info_panel.keyword_tree_written = Receiving::of(rx);
        let ctx = self.ctx.clone();
        crate::files::file_io::write_later(move || {
            // A file that cannot be read is not written over, because its keywords would be
            // lost.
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

    /// Set the keyword `tag` (a tree path) on the selected images, or the shown one, or take it
    /// off, in the background; the shown image's keywords show it at once.
    pub(crate) fn set_keyword_on_files(
        &mut self,
        ctx: &egui::Context,
        targets: Targets,
        tag: String,
        on: bool,
    ) {
        self.save_metadata_edit(ctx);
        if targets.contains(&self.list.shown())
            && let Some(edit) = &mut self.info_panel.metadata_edit
        {
            xmp::set_tag(&mut edit.saved.keywords, &mut edit.paths, &tag, on);
            edit.keywords = edit.saved.keywords_text();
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
            move |path, _| xmp::tag_file(path, &written, on),
            move |failed, job| match () {
                _ if failed > 0 => Some(tf!(
                    "The keyword could not be saved for {count}",
                    count = count(failed, "file")
                )),
                _ if job.is_stopped() => Some(job.stopped_text()),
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

    /// Reads the shown image's EXIF, keywords, comment and alt text again, after something else
    /// changed them, such as a tool. An edit in the panel that is not saved yet is saved
    /// first, so it is not lost. While a sidecar job still writes the file, the panel is read
    /// again only once that job is over (`request_and_take_exif`): read at once, it could show
    /// the file as it was before the edit, and a later edit would then save the edit away again.
    pub(crate) fn read_info_again(&mut self, ctx: &egui::Context) {
        self.save_metadata_edit(ctx);
        let path = self.path(self.list.shown());
        let writes = self.file_operations.jobs_writing_sidecar_of(&path);
        self.info_panel.reread_after_write = Some((path, writes));
        self.reread_when_written();
    }

    /// Lets the panel read the shown image again, when it waits for the sidecar jobs that write
    /// it and they are over. Jobs of other files do not hold it up.
    /// Another image shown meanwhile is read for itself, so its edit is never dropped by this.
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

    /// Save the keywords, comment, alt text and extended description being edited, if they changed:
    /// in the thread that writes this window's sidecars, which closing waits for, not in the
    /// window's, as a sidecar on a slow share would hold the window up for its read, write and
    /// sync. The fields show what was saved at once; a failure is told.
    pub(crate) fn save_metadata_edit(&mut self, ctx: &egui::Context) {
        let Some(edit) = &mut self.info_panel.metadata_edit else {
            return;
        };
        // Saved only when edited, as the keywords: browsing writes nothing. Only the field that
        // was edited is sent, so that the other stays as the file has it, also when another
        // window or program wrote it after the panel read the file.
        let edited = |typed: &mut String, saved: &mut String| {
            let trimmed = typed.trim().to_owned();
            if *typed == *saved || trimmed == *saved {
                return None;
            }
            (*typed, *saved) = (trimmed.clone(), trimmed.clone());
            Some(trimmed)
        };
        let alt_text = xmp::AltTextChange {
            text: edited(&mut edit.alt_text, &mut edit.saved_alt_text.text),
            extended_description: edited(
                &mut edit.extended_description,
                &mut edit.saved_alt_text.extended_description,
            ),
        };
        if alt_text.text.is_some() || alt_text.extended_description.is_some() {
            let file = edit.file.clone();
            // A sidecar job like the keywords': Move, Rename and Delete wait for it.
            self.write_sidecars(
                ctx,
                tr("Saving the alt text"),
                vec![(file, ())],
                move |p, _| {
                    xmp::write_alt_text(p, &alt_text)
                        .map_err(|e| tf!("Could not save the alt text: {e}", e))
                },
                |_, _| None,
            );
        }
        let Some(edit) = &mut self.info_panel.metadata_edit else {
            return;
        };
        // Fields as they were shown are no change, also when splitting them again at commas
        // would read them differently ("Smith, John" as one keyword, a comment's last newline).
        if edit.keywords == edit.saved.keywords_text() && edit.comment == edit.saved.comment {
            return;
        }
        // Only what was edited is sent: the keywords added and taken out, not the whole list.
        // The writer applies them to the file as it is then, so keywords that another window or
        // a background job set since the panel read it stay. The change is made from the saved
        // keywords themselves, so one that holds a comma ("Smith, John") stays whole when it was
        // not touched, and is taken out whole when it was.
        let keywords = (edit.keywords != edit.saved.keywords_text())
            .then(|| KeywordChange::made_by_field(&edit.saved.keywords, &edit.keywords));
        let comment = (edit.comment != edit.saved.comment).then(|| edit.comment.trim().to_owned());
        if let Some(change) = &keywords {
            change.apply(&mut edit.saved.keywords);
        }
        if let Some(c) = &comment {
            edit.saved.comment = c.clone();
        }
        edit.keywords = edit.saved.keywords_text();
        edit.comment = edit.saved.comment.clone();
        let file = edit.file.clone();
        // A sidecar job, so that a Move, Rename or Delete of the file waits until it has
        // landed, instead of leaving the new keywords behind under the old name.
        self.write_sidecars(
            ctx,
            tr("Saving keywords"),
            vec![(file, ())],
            move |p, _| match xmp::write_changed(p, keywords.clone(), comment.clone()) {
                Ok(_) => Ok(()),
                Err(e) => Err(tf!("Could not save the keywords: {e}", e)),
            },
            |_, _| None,
        );
    }

    /// Saves the panel's edit under the new name of its file, when a move or rename in `moved`
    /// took the file there, and lets the panel read the file again under that name. Without
    /// this, an edit typed while Rename Many swapped two names was saved under the old name,
    /// which then belonged to the other photo.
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
        self.save_metadata_edit(ctx);
        self.info_panel.metadata_edit = None;
        self.info_panel.exif = None;
        self.info_panel.exif_asked = None;
        self.info_panel.reread_after_write = None;
    }

    /// Adds the keywords that the info panel's keywords field means to every selected file, in
    /// the background ("Add the keywords to the selected").
    fn add_field_keywords_to_selected(&mut self, ctx: &egui::Context) {
        let Some(edit) = &self.info_panel.metadata_edit else {
            return;
        };
        let keywords = edit.keywords_meant();
        if !keywords.is_empty() {
            // The edit is saved also when the search refuses the targets.
            self.save_metadata_edit(ctx);
            if let Some(targets) = self.targets() {
                self.add_keywords_to_selected(ctx, targets, keywords);
            }
        }
    }

    /// Add `keywords` to every selected file, in the background.
    pub(crate) fn add_keywords_to_selected(
        &mut self,
        ctx: &egui::Context,
        targets: Targets,
        keywords: Vec<String>,
    ) {
        // The shown image's own edit is saved first. The panel then shows the added keywords at
        // once, as `set_keyword_on_files` does. When it read them back from the file instead, it
        // could read the file before the writer reached it, and a later edit saved them away
        // again.
        self.save_metadata_edit(ctx);
        if targets.contains(&self.list.shown())
            && let Some(edit) = &mut self.info_panel.metadata_edit
        {
            xmp::add_to(&mut edit.saved.keywords, &keywords);
            edit.keywords = edit.saved.keywords_text();
        }
        let files: Vec<_> = targets.iter().map(|&i| (self.listed_file(i), ())).collect();
        let n = files.len();
        // Through the sidecar writer, with keywords ticked and stars: in the order asked.
        self.write_sidecars(
            ctx,
            tr("Adding keywords"),
            files,
            move |path, _| xmp::add_keywords(path, &keywords),
            move |failed, job| match () {
                _ if failed > 0 => Some(tf!(
                    "Keywords could not be saved for {count}",
                    count = count(failed, "file")
                )),
                _ if job.is_stopped() => Some(job.stopped_text()),
                _ => Some(tf!("Keywords added to {count}", count = count(n, "file"))),
            },
        );
    }

    /// Stars and marks of file `i` as text ("★★★  1 4"). Returns an empty text without the marks
    /// feature.
    #[cfg(feature = "marks")]
    pub(crate) fn mark_text(&self, i: usize) -> crate::support::format::ShownText {
        if !self.config.show_marks {
            return crate::support::format::ShownText::default();
        }
        marks::text(self.marks.get(&self.path(i)))
    }

    #[cfg(not(feature = "marks"))]
    pub(crate) fn mark_text(&self, _: usize) -> crate::support::format::ShownText {
        crate::support::format::ShownText::default()
    }

    /// View → EXIF Window (Ctrl+E): every EXIF field of the shown image.
    pub(crate) fn exif_fields_window(&mut self, ctx: &egui::Context) {
        if self.info_panel.is_exif_window_open && !self.list.files().is_empty() {
            self.request_and_take_exif(ctx);
            let mut open = true;
            let title = tf!("EXIF: {name}", name = self.name(self.list.shown()));
            // The fields of the image before stay only while the read of this one is young, as
            // in the info panel.
            let shown = self.path(self.list.shown());
            // The fields kept of the image before are disabled, as the panel's rows are, so
            // that a screen reader does not read them as this image's.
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

/// The EXIF reader: a pool of one worker, which skips each request but the newest one
/// (`newest_request`), so fast browsing never queues up. It sends the panel's rows, every field,
/// and the keywords and comment. A read stuck on a share that stopped answering is given up, and
/// another worker reads the files shown after it (`spawn_worker_pool`). On a share each read
/// waits first for the other images `awaited` (`ReadsFirst::before_work_nobody_waits_for`).
pub(crate) fn spawn_exif_reader(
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
            // A file the user has moved past is not read, also when it was left while the
            // read waited at the gate.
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
            // Not opened unless it is a file: a pipe would block this thread for good. A decoder
            // that panics on the file leaves the panel without EXIF for it, not for good.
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

/// Decides how what was read of `read` is drawn at `now` for the shown file `shown`, when the
/// panel turned to another file at `reading_since` and that read has not answered. What was read
/// of another file is kept a moment (`KEPT_WHILE_READING`), so the panel does not blink at each
/// image, but not for longer, so a read that hangs never leaves it standing for the shown image.
fn drawn(read: &Path, shown: &Path, reading_since: Option<Instant>, now: Instant) -> Drawn {
    match reading_since {
        None if read == shown => Drawn::AsRead,
        Some(since) if now.saturating_duration_since(since) < KEPT_WHILE_READING => {
            Drawn::KeptWhileReading
        }
        _ => Drawn::Not,
    }
}

/// Returns how much longer, from `now`, what was read of another file is kept while the read
/// that started at `reading_since` has not answered, so that a frame is asked for when it
/// stops being drawn. Returns `None` when it is not kept at `now`. It reads the same moment
/// as `drawn`, so rows that `drawn` keeps always have a frame after them. Before, the time
/// left was read from the clock a second time, and a frame begun just before the end drew
/// the kept rows and asked for no frame after them.
fn kept_for(reading_since: Option<Instant>, now: Instant) -> Option<Duration> {
    let left = KEPT_WHILE_READING.saturating_sub(now.saturating_duration_since(reading_since?));
    (!left.is_zero()).then_some(left)
}

/// Returns the keyword tree as its file has it. It waits for the disk, so `main` calls it before
/// the window opens.
pub(crate) fn read_keyword_tree() -> Vec<String> {
    // Parsed by `keyword_tree_of`, which xmp's survives_broken_keyword_tree feeds broken input.
    (keyword_tree_path().and_then(|p| crate::images::decode::read_limited(p).ok()))
        .map_or_else(Vec::new, |file| xmp::keyword_tree_of(&file))
}

#[cfg(test)]
mod tests {
    use crate::support::test_support::{app_on, run_background_until};
    use std::path::Path;
    use std::time::Instant;

    /// Another window's keyword, written to the tree's file meanwhile, shows in this window's
    /// tree once this window's own change is written, as it did when the window's thread wrote
    /// the file and took the tree it wrote.
    #[test]
    fn another_windows_keywords_show_after_a_change() {
        let id = std::process::id();
        let dir = std::env::temp_dir().join(format!("glimt-test-kw-other-{id}"));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut app, ctx) = app_on(&dir);
        let (other, mine) = (format!("GlimtTestOther{id}"), format!("GlimtTestMine{id}"));
        let file = crate::files::config::keyword_tree_path().unwrap();
        let change = |add: Vec<String>, remove: Option<String>| {
            let edit =
                |old: &[u8]| crate::metadata::xmp::keyword_tree_file_changed(old, add, remove);
            crate::files::file_io::edit_shared(&file, edit).unwrap();
        };
        change(vec![other.clone()], None);
        app.change_keyword_tree(vec![mine.clone()], None);
        let has_both = |a: &crate::App| {
            let tree = &a.info_panel.keyword_tree;
            tree.contains(&other) && tree.contains(&mine)
        };
        let shown = run_background_until(&mut app, &ctx, has_both);
        crate::files::file_io::wait_for_queued_writes();
        change(Vec::new(), Some(other.clone()));
        change(Vec::new(), Some(mine.clone()));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(shown, "the other window's keyword is not in the tree");
    }

    /// Keywords added to the selection show in the panel at once, and they stay after the
    /// writer is done, so a later edit in the panel keeps them.
    #[test]
    fn added_keywords_show_in_the_panel_at_once() {
        let dir = std::env::temp_dir().join(format!("glimt-test-add-kw-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        image::RgbImage::new(4, 4).save(dir.join("a.png")).unwrap();
        let (mut app, ctx) = app_on(&dir);
        // The panel asks in each frame it is drawn, and takes the answer then.
        for _ in 0..500 {
            app.request_and_take_exif(&ctx);
            if app.info_panel.metadata_edit.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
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
        assert!(run_background_until(&mut app, &ctx, written));
        assert!(shown(&app));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// "Add the keywords to the selected" adds a keyword that holds a comma ("Smith, John", as
    /// Lightroom and digiKam write a person's name) whole, as the field's save keeps it. It was
    /// split at the comma, and every selected file got "Smith" and "John".
    #[test]
    fn keywords_added_to_the_selected_keep_a_keyword_with_a_comma_whole() {
        use crate::metadata::xmp;
        let id = std::process::id();
        let dir = std::env::temp_dir().join(format!("glimt-test-add-comma-kw-{id}"));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.png", "b.png", "c.png"] {
            image::RgbImage::new(4, 4).save(dir.join(name)).unwrap();
        }
        let name = vec!["Smith, John".to_owned()];
        let change = xmp::KeywordChange::between(&[], &name);
        xmp::write_changed(&dir.join("a.png"), Some(change), None).unwrap();
        let (mut app, ctx) = app_on(&dir);
        for _ in 0..500 {
            app.request_and_take_exif(&ctx);
            if app.info_panel.metadata_edit.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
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
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(all_written, "the files have {on_disk:?}");
        assert_eq!(shown_keywords, (name, "Smith, John".to_owned()));
    }

    /// A keyword tree of thousands of keywords, as a Lightroom import makes, is laid out only
    /// where it is seen. It was laid out whole in every frame, a checkbox for each keyword,
    /// which made each frame slow while the info panel was open.
    #[test]
    fn a_large_keyword_tree_is_laid_out_only_where_it_is_seen() {
        use eframe::egui;
        let dir = std::env::temp_dir().join(format!("glimt-test-kw-tree-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        image::RgbImage::new(4, 4).save(dir.join("a.png")).unwrap();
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
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An answer of the EXIF reader for another file than the one asked last is dropped. A
    /// reader given up as stuck on a share that stopped answering sends its answer only when
    /// its read returns, long after. Before, the panel took any answer, and showed that file's
    /// rows under the name of the image shown.
    #[test]
    fn an_answer_for_another_file_is_dropped() {
        let dir = std::env::temp_dir().join(format!("glimt-test-exif-late-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.png", "b.png"] {
            image::RgbImage::new(4, 4).save(dir.join(name)).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        read_panel(&mut app, &ctx);
        let a = dir.join("a.png");
        assert_eq!(app.path(app.list.shown()), a);
        // A stand-in for the reader, whose answers the test sends.
        let (answers, rx) = std::sync::mpsc::channel();
        app.info_panel.exif_answers = rx;
        app.show_file(&ctx, 1);
        app.request_and_take_exif(&ctx);
        answers
            .send(super::ExifRead {
                path: a.clone(),
                identity: crate::files::file_io::IdentityRead::in_a_test(a.clone(), None),
                rows: vec![("Camera", "late".into())],
                all: Vec::new(),
                meta: Default::default(),
                paths: Vec::new(),
                alt_text: Default::default(),
            })
            .unwrap();
        app.request_and_take_exif(&ctx);
        assert_eq!(app.info_panel.exif_row(&a, "Camera"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// What was read of the image before is drawn while the read of the shown image is young,
    /// and not after. Before, the panel drew only the shown image's rows, so every image change
    /// drew a frame without them and the panel blinked. Before that, it drew the rows of the
    /// image before for as long as a read that hung did not answer.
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

    /// A frame is asked for after every moment at which the rows before are kept, also one just
    /// before the end, worked out when the clock has passed it. Before, the time left was read
    /// from the clock again, and rows drawn just before the end asked for no frame after them.
    #[test]
    fn kept_rows_always_ask_for_a_frame_after_them() {
        use super::{Drawn, KEPT_WHILE_READING, drawn, kept_for};
        let (a, b) = (Path::new("/p/a.jpg"), Path::new("/p/b.jpg"));
        let since = Instant::now();
        let tiny = std::time::Duration::from_micros(1);
        let last = since + KEPT_WHILE_READING - tiny;
        // The clock is past the end when the frame's moment is looked at.
        std::thread::sleep(KEPT_WHILE_READING + tiny);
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

    /// The panel keeps the rows and the fields of the image before, which cannot be edited, while
    /// a read that does not answer is young, and drops them after.
    #[test]
    fn a_read_that_does_not_answer_keeps_the_rows_before_a_moment() {
        let dir = std::env::temp_dir().join(format!("glimt-test-exif-kept-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.png", "b.png"] {
            image::RgbImage::new(4, 4).save(dir.join(name)).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        read_panel(&mut app, &ctx);
        // A stand-in for a reader that does not answer.
        let (_answers, rx) = std::sync::mpsc::channel::<super::ExifRead>();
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
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The rows kept of the image before and whether they are kept are decided at one moment,
    /// also when the time they are kept runs out between the two. Before, each read the clock,
    /// so for one frame the rows could be drawn but not as kept, with their GPS link enabled.
    #[test]
    fn the_rows_and_whether_they_are_kept_are_decided_at_one_moment() {
        let name = format!("glimt-test-exif-one-moment-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.png", "b.png"] {
            image::RgbImage::new(4, 4).save(dir.join(name)).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        read_panel(&mut app, &ctx);
        // A stand-in for a reader that does not answer.
        let (_answers, rx) = std::sync::mpsc::channel::<super::ExifRead>();
        app.info_panel.exif_answers = rx;
        app.show_file(&ctx, 1);
        let edge = std::time::Duration::from_millis(50);
        let since = Instant::now().checked_sub(super::KEPT_WHILE_READING - edge);
        app.info_panel.reading_since = since;
        app.request_and_take_exif(&ctx);
        // The time runs out after the drawing has begun.
        std::thread::sleep(edge * 2);
        let b = dir.join("b.png");
        let drawn = app.info_panel.rows_drawn_for(&b).map(|(_, drawn)| drawn);
        assert_eq!(drawn, Some(super::Drawn::KeptWhileReading));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The rows kept of the image before while the next one is read are disabled: their GPS
    /// link cannot be clicked, and a screen reader reads them as unavailable. Before, the link
    /// opened the place of the image before under the new image's name.
    #[cfg(feature = "accessibility")]
    #[test]
    fn the_rows_kept_of_the_image_before_are_disabled() {
        let name = format!("glimt-test-exif-kept-disabled-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.png", "b.png"] {
            image::RgbImage::new(4, 4).save(dir.join(name)).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        read_panel(&mut app, &ctx);
        // A stand-in for a reader that does not answer.
        let (_answers, rx) = std::sync::mpsc::channel::<super::ExifRead>();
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
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The EXIF window's fields kept of the image before while the next one is read are
    /// disabled, as the panel's rows are, so that a screen reader reads them as unavailable.
    /// Before, the window titled with the new image's name drew them as its own (#192).
    /// Risk: a screen reader reads the image before's EXIF as the new image's.
    #[cfg(feature = "accessibility")]
    #[test]
    fn the_exif_windows_fields_kept_of_the_image_before_are_disabled() {
        let name = format!("glimt-test-exif-window-kept-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.png", "b.png"] {
            image::RgbImage::new(4, 4).save(dir.join(name)).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        read_panel(&mut app, &ctx);
        // A stand-in for a reader that does not answer.
        let (_answers, rx) = std::sync::mpsc::channel::<super::ExifRead>();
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
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The info panel slides in and out, as Ctrl+K turns it on and off, and draws nothing once
    /// it is out. Before, it popped in and out in one frame.
    #[test]
    fn the_info_panel_slides_and_then_rests() {
        let name = format!("glimt-test-info-slides-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        image::RgbImage::new(4, 4).save(dir.join("a.png")).unwrap();
        let (mut app, ctx) = app_on(&dir);
        // The image and its EXIF are in first.
        crate::support::test_support::draw_until_answered(
            &mut app,
            &ctx,
            |app, ui| app.info_panel(ui, true),
            |app| app.list.decodes_pending().is_empty() && app.info_panel.metadata_edit.is_some(),
        );
        crate::support::test_support::assert_panel_slides(|ui, is_shown| {
            app.info_panel(ui, is_shown)
        });
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Waits for the info panel to read the shown file, as it does in each frame it is drawn.
    fn read_panel(app: &mut crate::App, ctx: &eframe::egui::Context) {
        for _ in 0..500 {
            app.request_and_take_exif(ctx);
            if app.info_panel.metadata_edit.is_some() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the panel never read the file");
    }

    /// Another window's Rename Many that swaps two names leaves the same names in the folder.
    /// Once the folder is read again, the panel reads the shown name again, as it holds the
    /// other photo now. It kept the keywords it had read of the photo before, and an edit of
    /// them was saved onto the other photo.
    #[test]
    fn the_panel_reads_again_a_name_that_another_file_has_taken() {
        let dir = std::env::temp_dir().join(format!("glimt-test-kw-swap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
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
            std::fs::rename(from, to).unwrap();
            std::fs::rename(side(from), side(to)).unwrap();
        }
        app.start_listing(&ctx);
        assert!(run_background_until(&mut app, &ctx, |a| a.list.identity(0) != before));
        let read_again = (0..500).any(|_| {
            app.request_and_take_exif(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(10));
            keywords(&app) == Some(vec!["second".to_owned()])
        });
        assert!(
            read_again,
            "the panel shows the keywords of the photo before"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An edit typed in the panel while Rename Many swaps two names is saved to its photo under
    /// the new name. Before, it was saved under the old name, which then held the other photo.
    #[test]
    fn an_edit_follows_its_photo_through_a_rename() {
        let d = crate::support::test_support::contract_folder("panel-edit-rename");
        let (a, b) = (d.join("a.png"), d.join("b.png"));
        // The fixture's sidecars only say whose they are, which is not XMP to write into.
        for p in [&a, &b] {
            std::fs::remove_file(crate::metadata::xmp::sidecar(p)).unwrap();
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
            crate::support::test_support::unlisted(vec![a.clone(), b.clone()]),
            vec![b.clone(), a.clone()],
            crate::files::file_io::PickedFiles::new(vec![a.clone(), b.clone()]),
        );
        app.info_panel.metadata_edit.as_mut().unwrap().comment = "Red".into();
        let comment = |p: &std::path::Path| crate::metadata::xmp::read(p).comment;
        assert!(run_background_until(&mut app, &ctx, |_| comment(&b) == "Red"));
        assert_eq!(comment(&a), "");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Coming back to an image whose edit was not saved yet, while the next image is still being
    /// read, shows the edit. Before, the edit was saved only when the next image's answer came,
    /// after this image's read was asked for, so the panel showed the file as it was before.
    #[test]
    fn an_edit_is_saved_when_its_image_is_left() {
        let dir = std::env::temp_dir().join(format!("glimt-test-edit-left-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.png");
        for p in [&a, &dir.join("b.png")] {
            image::RgbImage::new(4, 4).save(p).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        assert!(run_background_until(&mut app, &ctx, |a| !a
            .folder
            .is_listing()));
        app.show_file(&ctx, 0);
        read_panel(&mut app, &ctx);
        // A long sidecar job of another file holds the one sidecar thread, so the save of the
        // edit cannot land before the panel reads the image again, however fast the computer.
        let (release, released) = std::sync::mpsc::channel::<()>();
        let other = vec![(dir.join("c.png"), ())];
        app.write_sidecars(
            &ctx,
            "Other",
            crate::support::test_support::unlisted_with(other),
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
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(shows_a(&app), "the panel never read the image again");
        let edit = app.info_panel.metadata_edit.as_ref().unwrap();
        assert_eq!(edit.saved_alt_text.text, "Red");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A keyword written to the shown file behind the panel's back, as another window or a
    /// Lightroom import does, stays when the user then edits the keywords field.
    #[test]
    fn an_edit_in_the_panel_keeps_keywords_written_meanwhile() {
        let dir = std::env::temp_dir().join(format!("glimt-test-kw-behind-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        image::RgbImage::new(4, 4).save(&file).unwrap();
        let (mut app, ctx) = app_on(&dir);
        read_panel(&mut app, &ctx);
        crate::metadata::xmp::add_keywords(&file, &["Oslo".into()]).unwrap();
        app.info_panel.metadata_edit.as_mut().unwrap().keywords = "beach".into();
        app.save_metadata_edit(&ctx);
        assert!(run_background_until(&mut app, &ctx, |a| {
            !a.file_operations.is_writing_sidecars()
        }));
        assert_eq!(
            crate::metadata::xmp::read(&file).keywords,
            ["Oslo", "beach"]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An edit the panel read from a saved list's row before the listing checked the list is
    /// written when another folder opens: saved after the listing ended, and saved while the
    /// rows were unchecked with the other folder opened before the listing ended. Risk: the
    /// keyword lost. Before, the edit kept the row's unchecked judgement and was looked up by
    /// name in the other folder's list, and an edit that waited was dropped with the old list.
    #[test]
    fn an_edit_read_from_a_saved_row_is_saved_when_another_folder_opens() {
        let _lists = crate::support::test_support::saved_lists_held();
        let dir = std::env::temp_dir().join(format!("glimt-test-kw-saved-{}", std::process::id()));
        let other = dir.with_extension("other");
        for d in [&dir, &other] {
            let _ = std::fs::remove_dir_all(d);
            std::fs::create_dir_all(d).unwrap();
        }
        image::RgbImage::new(4, 4).save(dir.join("a.png")).unwrap();
        image::RgbImage::new(4, 4)
            .save(other.join("c.png"))
            .unwrap();
        let (mut app, ctx) = app_on(&dir);
        let dir = crate::model::listing::real_dir(&dir);
        let other = crate::model::listing::real_dir(&other);
        let file = dir.join("a.png");
        app.set_remember_file_lists(true);
        app.refresh(&ctx);
        assert!(run_background_until(&mut app, &ctx, |a| !a
            .folder
            .is_listing()));
        let c = &app.config;
        let order = (c.sort, c.sort_ascending, c.sort_case_sensitive);
        let key = crate::model::saved_list::ListKey::of(&dir, false, app.shown_types(), order);
        // The listing saves after it sent its list, so the test waits for the file.
        let saved = || {
            (0..250).find_map(|_| {
                crate::files::file_io::wait_for_queued_writes();
                crate::model::saved_list::read(&key).or_else(|| {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    None
                })
            })
        };
        assert!(saved().is_some());
        // The folder opened again shows its saved rows, and the panel reads the first one.
        let show_saved_rows = |app: &mut crate::App| {
            crate::support::test_support::open_now(app, &ctx, dir.clone());
            app.take_saved_list(&ctx, saved().unwrap());
            assert!(app.list.has_unchecked_entries());
            app.info_panel.metadata_edit = None;
            read_panel(app, &ctx);
        };
        let sidecars_written = |app: &mut crate::App| {
            assert!(run_background_until(app, &ctx, |a| {
                !a.file_operations.is_writing_sidecars()
            }));
        };
        // The listing ends, the keyword is typed, another folder opens, and the edit is saved.
        show_saved_rows(&mut app);
        assert!(run_background_until(&mut app, &ctx, |a| {
            !a.folder.is_listing() && !a.list.has_unchecked_entries()
        }));
        app.info_panel.metadata_edit.as_mut().unwrap().keywords = "beach".into();
        crate::support::test_support::open_now(&mut app, &ctx, other.clone());
        assert!(run_background_until(&mut app, &ctx, |a| !a
            .folder
            .is_listing()));
        app.request_and_take_exif(&ctx);
        sidecars_written(&mut app);
        assert_eq!(crate::metadata::xmp::read(&file).keywords, ["beach"]);
        // Saved while the rows are unchecked, the edit waits, and is written when another
        // folder opens before the listing ends.
        show_saved_rows(&mut app);
        app.info_panel.metadata_edit.as_mut().unwrap().keywords = "beach, sea".into();
        app.save_metadata_edit(&ctx);
        crate::support::test_support::open_now(&mut app, &ctx, other.clone());
        sidecars_written(&mut app);
        assert_eq!(crate::metadata::xmp::read(&file).keywords, ["beach", "sea"]);
        app.set_remember_file_lists(false);
        crate::files::file_io::wait_for_queued_writes();
        for d in [&dir, &other] {
            std::fs::remove_dir_all(d).unwrap();
        }
    }

    /// An edit whose read could not look at its file, as on a share that dropped for a moment,
    /// is checked against the file the list showed. Risk: it was saved unchecked, and a keyword
    /// typed then went into the sidecar of a file another program put at the name.
    #[test]
    fn an_edit_whose_look_failed_takes_the_lists_identity() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-edit-unseen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        image::RgbImage::new(4, 4).save(dir.join("a.png")).unwrap();
        let (mut app, ctx) = app_on(&dir);
        // The folder is read again only for a refusal (`ListIsOld`), not for the change.
        app.config.auto_refresh = false;
        let a = app.path(0);
        assert!(
            app.list.identity(0).is_some(),
            "the listing gave no identity"
        );
        let share = crate::support::test_support::SimulatedShare::over(a.parent().unwrap());
        share.fails(&a, libc::EIO);
        read_panel(&mut app, &ctx);
        drop(share);
        std::fs::rename(&a, dir.join("kept.png")).unwrap();
        image::RgbImage::new(2, 2).save(&a).unwrap();
        let before = app.folder.whole_listings();
        app.info_panel.metadata_edit.as_mut().unwrap().keywords = "beach".into();
        app.save_metadata_edit(&ctx);
        assert!(run_background_until(&mut app, &ctx, |a| {
            !a.file_operations.is_writing_sidecars()
        }));
        assert!(std::fs::symlink_metadata(crate::metadata::xmp::sidecar(&a)).is_err());
        let refused = |a: &crate::App| a.folder.whole_listings() > before;
        assert!(
            run_background_until(&mut app, &ctx, refused),
            "not read again"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An edit read from a file that Glimt wrote anew, before the listing that follows, keeps
    /// the identity its read looked up, on a disk that keeps inodes. Risk: the list forgot the
    /// file's identity until that listing, the read's was dropped as on a FAT card, and a
    /// keyword typed then went into the sidecar of a file another program put at the name
    /// (#348).
    #[test]
    fn an_edit_of_a_file_glimt_wrote_anew_keeps_the_identity_read() {
        let dir = std::env::temp_dir().join(format!("glimt-test-edit-anew-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        image::RgbImage::new(4, 4).save(dir.join("a.png")).unwrap();
        let (mut app, ctx) = app_on(&dir);
        // The folder is read again only for a refusal (`ListIsOld`), not for the changes.
        app.config.auto_refresh = false;
        let a = app.path(0);
        assert!(
            app.list.identity(0).is_some(),
            "the listing gave no identity"
        );
        // Glimt writes the file anew under another inode, as a turn saved does.
        image::RgbImage::new(3, 3)
            .save(dir.join("new.png"))
            .unwrap();
        std::fs::rename(dir.join("new.png"), &a).unwrap();
        app.files_changed(&ctx, std::slice::from_ref(&a));
        read_panel(&mut app, &ctx);
        // Another program puts another file at the name before the listing.
        std::fs::rename(&a, dir.join("kept.png")).unwrap();
        image::RgbImage::new(2, 2).save(&a).unwrap();
        app.info_panel.metadata_edit.as_mut().unwrap().keywords = "beach".into();
        app.save_metadata_edit(&ctx);
        assert!(run_background_until(&mut app, &ctx, |a| {
            !a.file_operations.is_writing_sidecars()
        }));
        assert!(std::fs::symlink_metadata(crate::metadata::xmp::sidecar(&a)).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An edit read from the file given at open, shown alone before its folder's listing comes,
    /// keeps the identity its read looked up. Risk: the file's row had no identity yet, the
    /// read's was dropped as on a FAT card, and a keyword typed then went into the sidecar of a
    /// file another program put at the name.
    #[test]
    fn an_edit_of_a_file_shown_before_its_listing_keeps_the_identity_read() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-edit-given-{}", std::process::id()));
        let start = dir.with_extension("start");
        for d in [&dir, &start] {
            let _ = std::fs::remove_dir_all(d);
            std::fs::create_dir_all(d).unwrap();
        }
        image::RgbImage::new(4, 4).save(dir.join("a.png")).unwrap();
        let (mut app, ctx) = app_on(&start);
        // The folder is read again only for a refusal (`ListIsOld`), not for the change.
        app.config.auto_refresh = false;
        let a = crate::model::listing::real_dir(&dir).join("a.png");
        crate::support::test_support::open_now(&mut app, &ctx, a.clone());
        assert_eq!(app.list.files(), ["a.png"]);
        assert!(app.folder.is_listing() && app.list.identity(0).is_none());
        read_panel(&mut app, &ctx);
        // Another program puts another file at the name before the listing is taken.
        std::fs::rename(&a, dir.join("kept.png")).unwrap();
        image::RgbImage::new(2, 2).save(&a).unwrap();
        app.info_panel.metadata_edit.as_mut().unwrap().keywords = "beach".into();
        app.save_metadata_edit(&ctx);
        assert!(run_background_until(&mut app, &ctx, |a| {
            !a.file_operations.is_writing_sidecars() && !a.folder.is_listing()
        }));
        assert!(std::fs::symlink_metadata(crate::metadata::xmp::sidecar(&a)).is_err());
        for d in [&dir, &start] {
            std::fs::remove_dir_all(d).unwrap();
        }
    }

    /// An edit read before the listing forgets the identity its read looked up once the
    /// listing finds none on the file's disk, as on a FAT card. A whole listing whose rows have
    /// no identity stands in for such a card's listing, as `forget_passing_identities` leaves
    /// them so there, and the file put anew under another inode stands in for the inode such a
    /// file system makes up anew once the file has left its cache. Risk: an edit typed long
    /// after a photo on a card was opened was refused as of another file, and had to be typed
    /// again.
    #[test]
    fn an_edit_forgets_the_identity_read_when_the_listing_finds_none() {
        let dir = std::env::temp_dir().join(format!("glimt-test-edit-none-{}", std::process::id()));
        let start = dir.with_extension("start");
        for d in [&dir, &start] {
            let _ = std::fs::remove_dir_all(d);
            std::fs::create_dir_all(d).unwrap();
        }
        image::RgbImage::new(4, 4).save(dir.join("a.png")).unwrap();
        let (mut app, ctx) = app_on(&start);
        app.config.auto_refresh = false;
        let a = crate::model::listing::real_dir(&dir).join("a.png");
        crate::support::test_support::open_now(&mut app, &ctx, a.clone());
        read_panel(&mut app, &ctx);
        let read = app.info_panel.metadata_edit.as_ref().unwrap();
        assert!(read.file.identity().is_some(), "the read kept no identity");
        app.take_listed_files(&ctx, vec![("a.png".into(), None)], true);
        app.request_and_take_exif(&ctx);
        // The same picture under another inode.
        std::fs::copy(&a, dir.join("copy.png")).unwrap();
        std::fs::rename(dir.join("copy.png"), &a).unwrap();
        app.info_panel.metadata_edit.as_mut().unwrap().keywords = "beach".into();
        app.save_metadata_edit(&ctx);
        assert!(run_background_until(&mut app, &ctx, |a| {
            !a.file_operations.is_writing_sidecars() && !a.folder.is_listing()
        }));
        assert_eq!(crate::metadata::xmp::read(&a).keywords, ["beach"]);
        for d in [&dir, &start] {
            std::fs::remove_dir_all(d).unwrap();
        }
    }

    /// An extended description written to the shown file behind the panel's back, as another
    /// window or digiKam saves it, stays when the user then edits the alt text. Before, the
    /// panel sent both fields as it had read them, and the empty one cleared it.
    #[test]
    fn an_alt_text_edit_in_the_panel_keeps_a_description_written_meanwhile() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-alt-behind-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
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
        assert!(run_background_until(&mut app, &ctx, |a| {
            !a.file_operations.is_writing_sidecars()
        }));
        let alt_text = crate::metadata::xmp::read_all(&file).2;
        assert_eq!(alt_text.text, "Pier");
        assert_eq!(alt_text.extended_description, "Two children on a pier");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// When something else changes the shown file, such as a tool that describes it, the
    /// panel shows its new keywords, not those it read before.
    #[test]
    fn a_changed_shown_file_is_read_again_in_the_info_panel() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-info-again-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        image::RgbImage::new(4, 4).save(&file).unwrap();
        let (mut app, ctx) = app_on(&dir);
        read_panel(&mut app, &ctx);
        crate::metadata::xmp::add_keywords(&file, &["beach".into()]).unwrap();
        app.files_changed(&ctx, std::slice::from_ref(&file));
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
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An edit not saved yet when a tool changes the shown file is saved, and the panel keeps
    /// showing it, not to be edited, until no sidecar job runs, then reads the file again with
    /// the edit in. Another image shown meanwhile ends the wait.
    #[test]
    fn a_reread_waits_for_the_panels_own_save() {
        let name = format!("glimt-test-reread-save-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        image::RgbImage::new(4, 4).save(&file).unwrap();
        image::RgbImage::new(4, 4).save(dir.join("b.png")).unwrap();
        let (mut app, ctx) = app_on(&dir);
        assert!(crate::support::test_support::run_background_until(
            &mut app,
            &ctx,
            |a| !a.folder.is_listing()
        ));
        app.show_file(&ctx, 0);
        read_panel(&mut app, &ctx);
        // A long sidecar job of another file runs meanwhile. It holds the one sidecar thread
        // until `other` is dropped, so the panel's own save waits behind it however fast the
        // computer is. A job that is only counted let the save end before the panel looked.
        let (other, hold) = std::sync::mpsc::channel::<()>();
        let b = vec![(dir.join("b.png"), ())];
        app.write_sidecars(
            &ctx,
            "Other",
            crate::support::test_support::unlisted_with(b),
            move |_, _| hold.recv().map_or(Ok(()), |()| Err(Default::default())),
            |_, _| None,
        );
        app.info_panel.metadata_edit.as_mut().unwrap().keywords = "sea".into();
        app.files_changed(&ctx, std::slice::from_ref(&file));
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
        assert!(crate::support::test_support::run_background_until(
            &mut app, &ctx, written
        ));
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
            .start_job_of(
                "Other",
                1,
                crate::files::file_ops::JobWrites::TheirSidecars,
                Vec::new(),
            )
            .unwrap();
        app.files_changed(&ctx, std::slice::from_ref(&file));
        app.show_file(&ctx, 1);
        app.request_and_take_exif(&ctx);
        assert!(app.info_panel.reread_after_write.is_none());
        drop(other);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The panel waits only for the sidecar jobs that write the shown file: a long job of
    /// other files does not hold up its reread, and an image shown again while a job still
    /// writes it is read once that job is over.
    #[test]
    fn the_panel_waits_only_for_writes_of_its_file() {
        let name = format!("glimt-test-reread-own-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        image::RgbImage::new(4, 4).save(&a).unwrap();
        image::RgbImage::new(4, 4).save(&b).unwrap();
        let (mut app, ctx) = app_on(&dir);
        assert!(crate::support::test_support::run_background_until(
            &mut app,
            &ctx,
            |a| !a.folder.is_listing()
        ));
        app.show_file(&ctx, 0);
        read_panel(&mut app, &ctx);
        let other = app
            .start_job_of(
                "Other",
                1,
                crate::files::file_ops::JobWrites::TheirSidecars,
                vec![b.clone()],
            )
            .unwrap();
        app.files_changed(&ctx, std::slice::from_ref(&a));
        app.request_and_take_exif(&ctx);
        assert!(
            app.info_panel.reread_after_write.is_none(),
            "it waits for b.png's job"
        );
        drop(other);
        let writing = app
            .start_job_of(
                "Saving",
                1,
                crate::files::file_ops::JobWrites::TheirSidecars,
                vec![a.clone()],
            )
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
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The answer for a file taken while another file is shown, one that waits for its own
    /// write, makes no edit, and the file is read again when it is shown, so that an edit of it
    /// is saved. Risk (0.114 audit, R4-1): the answer was judged by the row of the file shown,
    /// and the keywords typed in its edit were refused for good while the panel showed them as
    /// saved.
    #[test]
    fn an_answer_taken_while_another_file_waits_is_read_again() {
        let name = format!("glimt-test-exif-waits-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        image::RgbImage::new(4, 4).save(&a).unwrap();
        image::RgbImage::new(4, 4).save(&b).unwrap();
        let (mut app, ctx) = app_on(&dir);
        assert!(run_background_until(&mut app, &ctx, |a| !a
            .folder
            .is_listing()));
        // A stand-in for the reader, whose answers the test sends.
        let (answers, rx) = std::sync::mpsc::channel();
        app.info_panel.exif_answers = rx;
        let answer_of_a = |app: &crate::App| super::ExifRead {
            path: a.clone(),
            identity: crate::files::file_io::IdentityRead::in_a_test(
                a.clone(),
                app.list.identity(0),
            ),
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
            .start_job_of(
                "Saving",
                1,
                crate::files::file_ops::JobWrites::TheirSidecars,
                vec![b.clone()],
            )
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
        assert!(run_background_until(&mut app, &ctx, written));
        assert_eq!(crate::metadata::xmp::read(&a).keywords, ["sea"]);
        assert_eq!(app.window.failed_writes_told(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
