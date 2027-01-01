//! The file chooser (zenity or kdialog) and the small dialogs: a name asked for, a delete
//! confirmed, a share's login, a job cut short.

use crate::features::copy_for_sharing::SharingDialog;
use crate::features::print::{PrintJob, PrintTo};
use crate::files::config::xdg_dir;
use crate::files::external::Login;
use crate::files::file_io::{FileFingerprint, PickedFiles, Transfer, fingerprint, save_failed};
use crate::files::file_ops::{FilesMoved, Names, OperationReport, Removal};
use crate::files::new_names::{NOT_ON_FAT, fat_file_system_type};
use crate::files::rename_plan;
use crate::model::list::FileId;
use crate::model::listing::pattern_name;
use crate::support::format::{ShownText, count, escaped_file_name, escaped_name};
use crate::support::lang::tr;
use crate::support::threads::{self, Busy, ShownBy, Unwaited};
use crate::support::threads::{KeptAnswerSender, Receiving, Told, Took, Working, answer_channel};
use crate::ui::menus::DrawShown;
use crate::{files::journal, images::save, model::collections, tf, ui::theme};
use eframe::egui;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

/// How long the question to delete for good what the trash refused is on screen before Enter
/// answers it. It opens by itself, so an Enter pressed for something else at that moment must not
/// delete files for good unseen.
const ENTER_IGNORED_FOR: f64 = 0.5;

/// Where the file dialog for a colour profile starts when the user has none of their own.
const SYSTEM_PROFILES: &str = "/usr/share/color/icc";

/// What zenity puts between the folders picked in Open Several Folders. A folder's name may hold a
/// line break, but a full path as zenity prints it never holds "//".
const FOLDERS_SEPARATOR: &[u8] = b"\n//\n";

/// In a test, the folder that the file chooser answers with, or `None` for Cancel.
#[cfg(test)]
static CHOOSER_PICKS: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// What a file dialog was opened for.
pub(crate) enum Pick {
    /// A file to show, in its folder.
    OpenFile,
    OpenFolder,
    /// To show as one list.
    Folders,
    /// A folder with the images of every folder below it.
    Recursive,
    Collection,
    CopyTo(PickedFiles),
    MoveTo(PickedFiles),
    SavePdf(PrintJob),
    /// For the sort manager.
    SortFolder,
    /// An ICC profile for the screen.
    ScreenProfile,
    /// An ICC profile for images without one.
    InputProfile,
    /// A Lightroom Classic catalog to import.
    Lightroom,
    /// A backup of Glimt's own files.
    BackUp,
    /// Frame (or page) number .1 of the file .0, as PNG, turned as the view showed it (.2).
    SaveFrame(PathBuf, usize, save::CopyAs),
    /// The copy .1 of the file .0, starting at the name .2.
    SaveAs(PickedFiles, save::CopyAs, PathBuf),
    /// Every frame (or page) of the file .0, as PNG files turned as the view showed it (.1).
    ExportFrames(PathBuf, save::CopyAs),
    /// Copies of these images, which keep the tags named, and get a new name when theirs is taken
    /// if .2.
    CopyForSharing(
        PickedFiles,
        std::collections::HashSet<String>,
        crate::features::copy_for_sharing::Naming,
    ),
    /// The files that a Rename Many cut short left not under the names they were to get
    /// (`journal::names_left`). Only a name that opens as a plain list is taken (`PickedListName`).
    SaveNamesLeft(String),
    /// The list as it was shown. Only a name that opens as a plain list is taken
    /// (`PickedListName`).
    SaveList(Vec<PathBuf>),
}

impl Pick {
    /// It follows from what the dialog is for, so that no caller can open a dialog of files for a
    /// folder.
    fn wants_folder(&self) -> bool {
        match self {
            Pick::OpenFolder
            | Pick::Folders
            | Pick::Recursive
            | Pick::CopyTo(_)
            | Pick::MoveTo(_)
            | Pick::SortFolder
            | Pick::BackUp
            | Pick::ExportFrames(..)
            | Pick::CopyForSharing(..) => true,
            Pick::OpenFile
            | Pick::Collection
            | Pick::SavePdf(_)
            | Pick::ScreenProfile
            | Pick::InputProfile
            | Pick::Lightroom
            | Pick::SaveFrame(..)
            | Pick::SaveAs(..)
            | Pick::SaveNamesLeft(_)
            | Pick::SaveList(_) => false,
        }
    }
}

/// The path picked, `None` when cancelled. A name to save at comes with the fingerprint of the file
/// there when it was picked, so that the save replaces only the file the user let it replace.
type PickedPath = (Option<PathBuf>, Option<FileFingerprint>);

/// What the one-line text dialog is asking for.
#[derive(Clone, Copy)]
pub(crate) enum Prompt {
    /// In the folder `Subject::In`.
    NewFolder,
    /// The folder `Subject::Picked`.
    RenameFolder,
    /// The shown image.
    Rename,
    /// A pattern for the selected files: * = old name, # = number.
    RenameMany,
    /// With the selected files.
    NewCollection,
    /// The collection file `Subject::Picked`.
    RenameCollection,
    /// The look shown, as a theme file of this name.
    SaveTheme,
    /// A template as in Preferences.
    WindowTitle,
    /// This window's --name, which `--remote` reaches it by.
    WindowName,
}

/// The files a dialog asks about, by their names and identities in the list, where the list was,
/// and how many selected files the search hid and the question leaves out. A dialog about files
/// opens only with one, made by `App::ask_about_targets`. The answer finds them again in the list
/// of the moment (`App::asked_targets`), and their fingerprints are taken while it is open
/// (`picked`), so that it leaves alone a file that another has replaced meanwhile.
pub(crate) struct Asked {
    opened_folder_hash: u64,
    files: Vec<FileId>,
    left_out: Option<ShownText>,
    /// How many groups of Find Duplicates lose every file (`Dialogs::tell_none_left`).
    none_left: Option<ShownText>,
    picked: PickedFiles,
}

impl Asked {
    /// `opened_folder_hash` stands for what the list showed, and `left_out` tells of the selected
    /// files the question leaves out. `picked` are the same files by their paths.
    pub(crate) fn new(
        opened_folder_hash: u64,
        files: Vec<FileId>,
        left_out: Option<ShownText>,
        picked: PickedFiles,
    ) -> Asked {
        Asked {
            opened_folder_hash,
            files,
            left_out,
            none_left: None,
            picked,
        }
    }
}

/// What a question is about, taken when it was asked, so that a script that opens another folder or
/// changes the selection while it is open does not change what the answer acts on.
#[derive(Default)]
enum Subject {
    #[default]
    Nothing,
    /// What the question leaves out is kept as said when it asked.
    Files(Asked),
    /// The folder a new one is made in.
    In(PathBuf),
    /// A folder or a collection file, with its device and inode or its fingerprint taken while the
    /// question is open, so that the answer leaves alone another one put at its path meanwhile.
    Picked(PickedFiles),
}

impl Subject {
    fn files(&self) -> &[FileId] {
        match self {
            Subject::Files(asked) => &asked.files,
            _ => &[],
        }
    }
}

/// A question in a modal dialog, with all it needs to be answered.
enum Question {
    Text(TextQuestion),
    Delete(DeleteQuestion),
    /// The folder and all in it.
    TrashFolder(PickedFiles),
    /// The collection file.
    TrashCollection(PickedFiles),
    Sharing(SharingDialog),
    /// Whether Open With Default App opens these, each in its default application.
    OpenFiles(Vec<PathBuf>),
}

struct TextQuestion {
    prompt: Prompt,
    /// Typed so far.
    text: String,
    /// An answer left as it was does nothing, because the name shown is not always the name on
    /// disk: bytes that are not UTF-8 are shown as a replacement character, and the answer is
    /// trimmed of the spaces a name may start or end with.
    opened_with: String,
    about: Subject,
}

impl TextQuestion {
    /// Rename Many's is a pattern to apply, so it is never unchanged.
    fn is_unchanged(&self) -> bool {
        !matches!(self.prompt, Prompt::RenameMany) && self.text == self.opened_with
    }
}

struct DeleteQuestion {
    asked: Asked,
    removal: Removal,
    /// The type of the network or cloud mount whose files the trash refused, when the question is
    /// to delete them for good instead.
    trash_refused: Option<ShownText>,
    /// In egui's input time.
    opened_at: Option<f64>,
}

/// Its name and its file.
type SavedTheme = (String, PathBuf);

/// What is done in the background with the renames of a Rename Many cut short.
enum CutShortWork {
    /// The old names put back (true), or the renames finished.
    PutRight(bool),
    /// The names left as they are, and the plans removed.
    LeaveNames,
    /// The list of the files not under the names they were to get, saved at the name picked.
    SaveList(String, collections::PickedListName),
}

#[derive(Default)]
pub(crate) struct Dialogs {
    /// The one that is open. A question asked while another is open takes its place, which then
    /// counts as cancelled.
    question: Option<Question>,
    /// What the question answered last was about, until the answer has taken it.
    answered: Subject,
    check_sidecars: Option<crate::features::check_sidecars::CheckSidecars>,
    /// Of the folder opened last. No dialog shows them.
    new_sidecars: crate::features::new_sidecars::NewSidecars,
    file_dialog: Option<Pick>,
    /// The busy pointer stays until the answer is handled.
    picked_path: Receiving<(PickedPath, Working)>,
    /// While the theme's file is written.
    saved_theme: Receiving<(SavedTheme, Working)>,
    /// The FAT or exFAT file system that Rename Many renames on, looked up once as the dialog
    /// opens, so that its preview can warn. `None` on any other file system, and until the look-up
    /// has answered.
    fat_file_system_type: Option<String>,
    /// In the background, because the mount table is read for it.
    fat_file_system_answer: Receiving<Option<String>>,
}

impl Dialogs {
    pub(crate) fn check_sidecars(
        &mut self,
    ) -> &mut Option<crate::features::check_sidecars::CheckSidecars> {
        &mut self.check_sidecars
    }

    pub(crate) fn new_sidecars(&mut self) -> &mut crate::features::new_sidecars::NewSidecars {
        &mut self.new_sidecars
    }

    /// For a test that only looks.
    #[cfg(test)]
    pub(crate) fn new_sidecars_seen(&self) -> &crate::features::new_sidecars::NewSidecars {
        &self.new_sidecars
    }

    fn receive_fat_file_system_type(&mut self) {
        if let Took::Answer(kind) = self.fat_file_system_answer.take() {
            self.fat_file_system_type = kind;
        }
    }

    fn ask(&mut self, prompt: Prompt, text: String, about: Subject) {
        self.question = Some(Question::Text(TextQuestion {
            prompt,
            opened_with: text.clone(),
            text,
            about,
        }));
    }

    pub(crate) fn ask_about(&mut self, asked: Asked, prompt: Prompt, text: String) {
        self.ask(prompt, text, Subject::Files(asked));
    }

    pub(crate) fn ask_theme_name(&mut self) {
        self.ask(Prompt::SaveTheme, String::new(), Subject::Nothing);
    }

    pub(crate) fn ask_window_title(&mut self, title: String) {
        self.ask(Prompt::WindowTitle, title, Subject::Nothing);
    }

    pub(crate) fn ask_window_name(&mut self, name: String) {
        self.ask(Prompt::WindowName, name, Subject::Nothing);
    }

    /// Also keeps it open after a frame drew it.
    pub(crate) fn show_sharing(&mut self, dialog: SharingDialog) {
        self.question = Some(Question::Sharing(dialog));
    }

    /// Taken to be drawn.
    pub(crate) fn take_sharing(&mut self) -> Option<SharingDialog> {
        match self.question.take() {
            Some(Question::Sharing(dialog)) => Some(dialog),
            other => {
                self.question = other;
                None
            }
        }
    }

    /// Each in its default application.
    pub(crate) fn ask_open_files(&mut self, files: Vec<PathBuf>) {
        self.question = Some(Question::OpenFiles(files));
    }

    pub(crate) fn confirm_delete(&mut self, asked: Asked, removal: Removal) {
        self.question = Some(Question::Delete(DeleteQuestion {
            asked,
            removal,
            trash_refused: None,
            opened_at: None,
        }));
    }

    /// The question just asked also says of how many groups no file is left.
    pub(crate) fn tell_none_left(&mut self, none_left: Option<ShownText>) {
        if let Some(Question::Delete(delete)) = &mut self.question {
            delete.asked.none_left = none_left;
        }
    }

    /// The trash refused them on a network or cloud mount of type `kind`.
    pub(crate) fn confirm_delete_instead(&mut self, asked: Asked, kind: ShownText) {
        self.question = Some(Question::Delete(DeleteQuestion {
            asked,
            removal: Removal::ForGood,
            trash_refused: Some(kind),
            opened_at: None,
        }));
    }

    pub(crate) fn asks_about_files(&self) -> bool {
        matches!(self.question, Some(Question::Text(_) | Question::Delete(_)))
    }

    /// Of the open question, for a test.
    #[cfg(test)]
    fn asked(&self) -> Option<&Asked> {
        match self.question.as_ref()? {
            Question::Text(TextQuestion {
                about: Subject::Files(asked),
                ..
            }) => Some(asked),
            Question::Delete(delete) => Some(&delete.asked),
            _ => None,
        }
    }

    /// As said when it was asked.
    #[cfg(test)]
    pub(crate) fn asked_left_out(&self) -> Option<&ShownText> {
        self.asked()?.left_out.as_ref()
    }

    #[cfg(test)]
    pub(crate) fn asked_files(&self) -> &[FileId] {
        self.asked().map_or(&[], |asked| &asked.files)
    }

    /// Of the question answered, or of the open one, which closes.
    fn take_subject(&mut self) -> Subject {
        match self.question.take() {
            Some(Question::Text(text)) => text.about,
            Some(Question::Delete(delete)) => Subject::Files(delete.asked),
            Some(Question::TrashFolder(picked) | Question::TrashCollection(picked)) => {
                Subject::Picked(picked)
            }
            Some(Question::Sharing(_) | Question::OpenFiles(_)) => Subject::Nothing,
            None => std::mem::take(&mut self.answered),
        }
    }

    /// For the answer to act on: where the list was, the files by their names and identities, and
    /// the files picked.
    pub(crate) fn take_asked(&mut self) -> Option<(u64, Vec<FileId>, PickedFiles)> {
        match self.take_subject() {
            Subject::Files(asked) => Some((asked.opened_folder_hash, asked.files, asked.picked)),
            _ => None,
        }
    }

    pub(crate) fn ask_rename_folder(&mut self, dir: &Path) {
        let name = dir.file_name().unwrap_or_default().to_string_lossy();
        let picked = PickedFiles::new(vec![dir.to_path_buf()]);
        let about = Subject::Picked(picked);
        self.ask(Prompt::RenameFolder, name.into_owned(), about);
    }

    pub(crate) fn ask_new_folder(&mut self, dir: &Path) {
        let about = Subject::In(dir.to_path_buf());
        self.ask(Prompt::NewFolder, String::new(), about);
    }

    /// Taken with its fingerprint.
    pub(crate) fn ask_rename_collection(&mut self, file: &Path) {
        let name = file.file_stem().unwrap_or_default().to_string_lossy();
        let picked = PickedFiles::new(vec![file.to_path_buf()]);
        let about = Subject::Picked(picked);
        self.ask(Prompt::RenameCollection, name.into_owned(), about);
    }

    pub(crate) fn ask_trash_collection(&mut self, file: &Path) {
        let picked = PickedFiles::new(vec![file.to_path_buf()]);
        self.question = Some(Question::TrashCollection(picked));
    }

    pub(crate) fn ask_trash_folder(&mut self, dir: &Path) {
        let picked = PickedFiles::new(vec![dir.to_path_buf()]);
        self.question = Some(Question::TrashFolder(picked));
    }

    fn take_folder(&mut self) -> Option<PathBuf> {
        match self.take_subject() {
            Subject::In(dir) => Some(dir),
            _ => None,
        }
    }

    /// With its device and inode, or a collection's fingerprint, at the question. `None` when no
    /// such question was asked.
    pub(crate) fn take_picked_folder(&mut self) -> Option<PickedFiles> {
        match self.take_subject() {
            Subject::Picked(picked) => Some(picked),
            _ => None,
        }
    }

    /// Until its device and inode are taken, in a test.
    #[cfg(test)]
    pub(crate) fn wait_until_folder_taken(&mut self) {
        let picked = match (&mut self.question, &mut self.answered) {
            (Some(Question::Text(text)), _) => match &mut text.about {
                Subject::Picked(picked) => Some(picked),
                _ => None,
            },
            (Some(Question::TrashFolder(picked) | Question::TrashCollection(picked)), _) => {
                Some(picked)
            }
            (None, Subject::Picked(picked)) => Some(picked),
            _ => None,
        };
        if let Some(picked) = picked {
            picked.wait_until_taken();
        }
    }

    /// Without a dialog, for a test of the answer alone.
    #[cfg(test)]
    pub(crate) fn act_on_folder(&mut self, dir: PathBuf) {
        self.answered = Subject::Picked(PickedFiles::new(vec![dir]));
    }
}

impl crate::App {
    /// The file system of the first file's folder is looked up in the background, for the preview
    /// of its new name.
    pub(crate) fn ask_rename_many(&mut self, asked: Asked) {
        let first = (asked.files.first()).map(|f| self.folder.dir().join(f.name()));
        let folder = first
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        let (tx, rx) = mpsc::channel();
        let ctx = self.ctx.clone();
        threads::spawn(Busy::NoPointer(Unwaited::LookUp), move || {
            let _ = tx.send(folder.and_then(|f| fat_file_system_type(&f)));
            ctx.request_repaint();
        });
        self.dialogs.fat_file_system_type = None;
        self.dialogs.fat_file_system_answer = Receiving::of(rx);
        self.dialogs
            .ask_about(asked, Prompt::RenameMany, "*_###".into());
    }

    /// In a thread of its own, so the window does not freeze.
    pub(crate) fn pick(&mut self, ctx: &egui::Context, purpose: Pick) {
        // One at a time: a second dialog's answer would replace the first's, whose copy or move
        // would then never happen.
        if self.dialogs.file_dialog.is_some() {
            self.notice.give_error(tr("A file dialog is open already"));
            return;
        }
        let (tx, rx) = answer_channel(&self.busy);
        let start = self.dialog_start(&purpose);
        let save = matches!(
            purpose,
            Pick::SavePdf(_)
                | Pick::SaveFrame(..)
                | Pick::SaveAs(..)
                | Pick::SaveNamesLeft(_)
                | Pick::SaveList(_)
        );
        let several = matches!(purpose, Pick::Folders);
        let folder = purpose.wants_folder();
        let ctx = ctx.clone();
        let title = match purpose {
            Pick::OpenFolder => tr("Open Folder"),
            Pick::OpenFile => tr("Open File"),
            Pick::Folders => tr("Open Folders (Ctrl+click for several)"),
            Pick::Recursive => tr("Open Folder with Its Subfolders"),
            Pick::Collection => tr("Open Collection"),
            Pick::CopyTo(_) | Pick::CopyForSharing(..) => tr("Copy to Folder"),
            Pick::MoveTo(_) => tr("Move to Folder"),
            Pick::SavePdf(_) => tr("Save as PDF"),
            Pick::SortFolder => tr("Add to the Sort Manager"),
            Pick::ScreenProfile => tr("Screen Profile"),
            Pick::InputProfile => tr("Profile of Images Without One"),
            Pick::Lightroom => tr("Import Lightroom Catalog"),
            Pick::BackUp => tr("Back Up Glimt's Data To"),
            Pick::SaveFrame(..) => tr("Save This Frame as PNG"),
            Pick::ExportFrames(..) => tr("Export Every Frame To"),
            Pick::SaveAs(..) => tr("Save As"),
            Pick::SaveNamesLeft(_) => tr("Save the list…"),
            Pick::SaveList(_) => tr("Save List As"),
        };
        let notices = self.notice_sender.clone();
        let make_start_first = matches!(purpose, Pick::Collection);
        let is_profile = matches!(purpose, Pick::ScreenProfile | Pick::InputProfile);
        threads::spawn(Busy::ShownBy(ShownBy::TheChoosersAnswer), move || {
            if make_start_first {
                // Not told: the chooser starts in another folder then, and a collection saved into
                // this one tells its own failure.
                drop(std::fs::create_dir_all(&start));
            }
            let start = match is_profile && !crate::files::file_io::is_surely_dir(&start) {
                true => Path::new(SYSTEM_PROFILES).join(""),
                false => start,
            };
            let output = run_chooser(&title, &start, (save, folder, several));
            // From the chooser's answer until the window has taken it, the work counts, so that
            // `--remote … --wait` does not answer in between: the look at the name picked, and then
            // the answer, which carries this pointer on.
            let pointer = tx.pointer();
            let picked = output
                .map_err(|e| tf!("No file dialog (install zenity or kdialog): {e}", e))
                .and_then(path_picked)
                .unwrap_or_else(|why| {
                    let _ = notices.send_error(why);
                    None
                });
            // The save replaces only the file the chooser asked to replace, or, when nothing was
            // there, never a file that came since.
            let at_pick = match &picked {
                Some(path) if save => fingerprint(path),
                _ => None,
            };
            let _ = tx.send_with_pointer((picked, at_pick), pointer);
            ctx.request_repaint();
        });
        self.dialogs.file_dialog = Some(purpose);
        self.dialogs.picked_path = Receiving::of(rx);
    }

    /// The folder shown, or for a file to save, its name beside the image it is made from.
    fn dialog_start(&self, purpose: &Pick) -> PathBuf {
        match purpose {
            // In a collection, several folders or with subfolders the folder shown is not the
            // image's.
            Pick::SavePdf(job) => (job.paths.first()).map_or_else(
                || self.folder.dir().join("print.pdf"),
                |p| p.with_extension("pdf"),
            ),
            // "name-frame-3.png" beside the file.
            Pick::SaveFrame(path, k, _) => path.with_file_name(save::stem_with_suffix(
                path,
                &format!("-frame-{}.png", k + 1),
            )),
            Pick::SaveAs(_, _, start) => start.clone(),
            Pick::SaveNamesLeft(_) => self.folder.dir().join("rename-many-left.txt"),
            Pick::SaveList(_) => self.folder.dir().join("list.txt"),
            // Made first in the dialog's thread (`pick`): the file dialog cannot start in a folder
            // that is not there.
            Pick::Collection => (collections::collections_dir())
                .unwrap_or_default()
                .join(""),
            // Where colord and the user keep them. The dialog's thread starts in the system's
            // folder when the user's is not there (`pick`).
            Pick::ScreenProfile | Pick::InputProfile => {
                (xdg_dir("XDG_DATA_HOME", ".local/share", "icc"))
                    .unwrap_or_else(|| SYSTEM_PROFILES.into())
                    .join("")
            }
            _ => self.folder.dir().join(""),
        }
    }

    /// In the thread of Glimt's own files, as a home on a share that stopped answering would hold
    /// the window. A close waits for it there, and a failure is told as a failed write.
    /// `receive_saved_theme` takes the theme saved.
    fn save_theme(&mut self, ctx: &egui::Context, text: &str) {
        // Never in the place of a built-in theme, which a file of its name would hide for good.
        let file = match theme::own_themes_dir() {
            _ if theme::is_built_in(text) => Err(tf!(
                "{text} is a built-in theme: choose another name",
                text = escaped_name(text)
            )),
            Some(dir) => Ok(dir.join(format!("{text}.theme"))),
            None => Err(tr("no home folder").to_owned()),
        };
        let file = match file {
            Ok(file) => file,
            Err(e) => {
                return self
                    .notice
                    .give_error(tf!("Could not save the theme: {e}", e));
            }
        };
        let bytes = theme::Theme::file_from(ctx, self.shown_accent());
        let text = text.to_owned();
        let (tx, rx) = answer_channel(&self.busy);
        let (ctx, pointer) = (ctx.clone(), Working::new(&self.busy));
        crate::files::file_io::write_later(move || {
            // Not told: without the folder the theme's write below fails, and is told.
            drop(std::fs::create_dir_all(file.parent().unwrap_or(&file)));
            // Whole or not at all, and never over a theme there, hand-edited perhaps.
            match crate::files::file_io::create_file(&file, bytes) {
                Ok(()) => drop(tx.send((text, file))),
                Err(e) => save_failed(tf!(
                    "Could not save the theme: {e}",
                    e = match e.kind() {
                        std::io::ErrorKind::AlreadyExists => {
                            tf!(
                                "{text} exists already: choose another name",
                                text = escaped_name(&text)
                            )
                        }
                        _ => ShownText::of_error(&e),
                    }
                )),
            }
            drop(pointer);
            ctx.request_repaint();
        });
        self.dialogs.saved_theme = Receiving::of(rx);
    }

    /// The theme saved is the one in use from then on.
    pub(crate) fn receive_saved_theme(&mut self, ctx: &egui::Context) {
        // The busy pointer stays until the answer is handled. A failure, also a panic, was told by
        // the writer.
        let Took::Answer(((text, file), _pointer)) = self.dialogs.saved_theme.take() else {
            return;
        };
        self.config.theme = text;
        self.config.save();
        self.desktop_settings.read_theme_files_again(ctx);
        self.notice.give(tf!(
            "Saved as {file}: edit it, then choose it again",
            file = escaped_name(file)
        ));
    }

    pub(crate) fn receive_picked(&mut self, ctx: &egui::Context) {
        // The busy pointer stays until the answer is handled.
        let ((picked, at_pick), _pointer) = match self.dialogs.picked_path.take() {
            Took::Answer(answer) => answer,
            // The thread ended without an answer: the next dialog may open.
            Took::Gone => return self.dialogs.file_dialog = None,
            Took::Nothing => return,
        };
        {
            let Some(purpose) = self.dialogs.file_dialog.take() else {
                return;
            };
            match (purpose, picked) {
                (_, None) => {}
                (Pick::OpenFile | Pick::OpenFolder | Pick::Collection, Some(path)) => {
                    self.visit(ctx, path)
                }
                // As View → Include Subfolders This Session, which turns it off again.
                (Pick::Recursive, Some(path)) => {
                    self.folder.include_subfolders(true);
                    self.visit(ctx, path);
                }
                (Pick::Folders, Some(paths)) => {
                    match picked_folders(&paths.into_os_string().into_encoded_bytes()) {
                        Some(all) => self.open_folders(ctx, all),
                        None => self.notice.give_error(tr(
                            "The file dialog did not answer with full paths, so nothing was opened",
                        )),
                    }
                }
                (Pick::CopyTo(picked), Some(dest)) => self.transfer(picked, dest, Transfer::Copy),
                (Pick::MoveTo(picked), Some(dest)) => self.transfer(picked, dest, Transfer::Move),
                (Pick::SavePdf(job), Some(file)) => {
                    self.print(ctx, job, PrintTo::File(file, at_pick))
                }
                (Pick::SortFolder, Some(dir)) => self.add_sort_folder(dir),
                (Pick::ScreenProfile, Some(file)) => {
                    self.set_screen_profile(ctx, file.to_string_lossy().into_owned())
                }
                (Pick::InputProfile, Some(file)) => {
                    self.set_input_profile(ctx, file.to_string_lossy().into_owned())
                }
                (Pick::Lightroom, Some(file)) => self.read_lightroom(ctx, file),
                (Pick::BackUp, Some(dir)) => self.back_up(ctx, dir),
                (Pick::SaveFrame(path, k, how), Some(file)) => {
                    self.export_frames(ctx, path, Some(k), (file, at_pick), how)
                }
                (Pick::ExportFrames(path, how), Some(dir)) => {
                    self.export_frames(ctx, path, None, (dir, None), how)
                }
                (Pick::SaveAs(picked, how, _), Some(to)) => {
                    self.save_as_to(ctx, picked, how, (to, at_pick))
                }
                (Pick::CopyForSharing(picked, kept, naming), Some(dir)) => {
                    self.copy_for_sharing(picked, dir, kept, naming)
                }
                (Pick::SaveNamesLeft(list), Some(file)) => {
                    match collections::PickedListName::picked(file, at_pick) {
                        Ok(file) => self.work_on_cut_short(ctx, CutShortWork::SaveList(list, file)),
                        Err(failure) => self.notice.give_error(failure),
                    }
                }
                (Pick::SaveList(paths), Some(file)) => {
                    match collections::PickedListName::picked(file, at_pick) {
                        Ok(file) => self.save_list(ctx, paths, file),
                        Err(failure) => self.notice.give_error(failure),
                    }
                }
            }
        }
    }

    /// Opens its folder, or tells the error, or asks for a login.
    pub(crate) fn receive_mount(&mut self, ctx: &egui::Context) {
        let done = match self.folder.take_mounted() {
            Took::Nothing => return,
            Took::Gone => return self.tell_background_stopped(tr("Connecting")),
            Took::Answer(done) => done,
        };
        {
            // "Connecting to …" goes.
            self.notice.clear();
            match done {
                (Ok(path), _) => self.visit(ctx, path),
                (Err(Some(e)), _) => self.notice.give_error(e),
                // The user name defaults to this one, as gio's does.
                (Err(None), login) => {
                    let user = std::env::var("USER").unwrap_or_default();
                    self.folder.ask_login(Login {
                        user,
                        domain: "WORKGROUP".into(),
                        ..login
                    });
                }
            }
        }
    }

    pub(crate) fn prompt_dialog(&mut self, ctx: &egui::Context) {
        if let Some(Question::Text(_)) = &self.dialogs.question
            && let Some(Question::Text(mut question)) = self.dialogs.question.take()
        {
            let prompt = question.prompt;
            let title = match prompt {
                Prompt::NewFolder => tr("New folder name:").to_owned(),
                Prompt::RenameFolder => tr("New folder name:").to_owned(),
                Prompt::SaveTheme => tr("Name of the new theme:").to_owned(),
                Prompt::WindowTitle => tr(
                    "Title of this window (%name%, %path%, %folder%, %app%, %id%; empty: as \
                     in Preferences):",
                )
                .to_owned(),
                Prompt::WindowName => tr(
                    "Name of this window, which glimt --name NAME --remote reaches it by \
                     (empty: its process ID):",
                )
                .to_owned(),
                Prompt::RenameCollection => tr("New name of the collection:").to_owned(),
                Prompt::Rename => tr("New file name:").to_owned(),
                Prompt::NewCollection => tf!(
                    "Name of a new collection with {count}:",
                    count = count(question.about.files().len(), "image")
                ),
                Prompt::RenameMany => tf!(
                    "New names for {count} (* = old name, # = number, ### = 001):",
                    count = count(question.about.files().len(), "file")
                ),
            };
            // The first new name, so the pattern can be checked before renaming.
            let first = (question.about.files().first()).map(|f| self.folder.dir().join(f.name()));
            self.dialogs.receive_fat_file_system_type();
            let fat = self.dialogs.fat_file_system_type.clone();
            let mut is_answered = false;
            let mut field = None;
            let modal = question_modal("prompt").show(ctx, |ui| {
                crate::ui::menus::framed_buttons(ui);
                ui.show_label(title);
                let edit = ui.text_edit_singleline(&mut question.text);
                let enter = entered(&edit);
                field = Some(edit.id);
                if let (Prompt::RenameMany, Some(first)) = (prompt, &first) {
                    let name = pattern_name(question.text.trim(), first, 1);
                    ui.show_weak(tf!("First: {name}", name = escaped_name(&name)));
                    if let Some(warning) = fat_warning(&name, fat.as_deref()) {
                        let colour = ui.visuals().warn_fg_color;
                        ui.show_styled(warning, |t| t.color(colour));
                    }
                }
                ui.horizontal(|ui| {
                    if crate::ui::menus::button(ui, tr("OK (Enter)")).clicked() || enter {
                        is_answered = true;
                    }
                    if crate::ui::menus::button(ui, tr("Cancel (Esc)")).clicked() {
                        ui.close();
                    }
                });
            });
            if is_answered {
                self.take_prompt_answer(ctx, question);
            } else if !modal.should_close() {
                self.dialogs.question = Some(Question::Text(question));
                focus_on_open(ctx, field);
            }
        }
    }

    /// In the writer thread for the user's folders, after this window's edits of the collection,
    /// because the rename waits for the collection's lock. A collection that another file has taken
    /// the name of since the question keeps its name.
    fn rename_collection(&mut self, ctx: &egui::Context, text: &str) {
        let Some(picked) = self.dialogs.take_picked_folder() else {
            return;
        };
        let Some(old) = picked.paths().first().cloned() else {
            return;
        };
        let report_tx = self.file_operations.report_sender();
        let (text, ctx) = (text.to_owned(), ctx.clone());
        let pointer = crate::support::threads::Working::new(&self.busy);
        crate::files::file_io::write_later_in_user_folders(move || {
            let (_, picked) = picked.wait_for_fingerprints();
            match collections::rename(&old, &text, &picked) {
                Ok(new) => drop(report_tx.send(OperationReport {
                    collection_renamed: Some((old, new)),
                    ..Default::default()
                })),
                Err(e) => crate::files::file_io::save_failed(e),
            }
            drop(pointer);
            ctx.request_repaint();
        });
    }

    /// When the window still shows that collection.
    pub(crate) fn collection_renamed(&mut self, ctx: &egui::Context, old: &Path, new: PathBuf) {
        if self.folder.collection() == Some(old) {
            self.folder.collection_renamed(new);
            self.start_watching(ctx);
            self.update_window_title(ctx);
        }
    }

    /// An answer left as the dialog opened with does nothing, as Cancel
    /// (`TextQuestion::opened_with`).
    fn take_prompt_answer(&mut self, ctx: &egui::Context, question: TextQuestion) {
        if !question.is_unchanged() {
            self.dialogs.answered = question.about;
            self.act_on_prompt_answer(ctx, question.prompt, question.text.trim());
        }
    }

    /// The notice says why when the name is not taken.
    fn name_window(&mut self, ctx: &egui::Context, name: &str) {
        // Told in the user's language. The other reasons come from the system, rarely, and are the
        // English ones that `--remote name` prints too. Whether it fits the socket's path is looked
        // up in the background.
        if !name.is_empty() && !crate::features::remote::valid_name(name) {
            let why = tr(
                "Could not name this window: a name holds letters, digits, - and _, \
                 not only digits, and at most 64 bytes",
            );
            return self.notice.give_error(why.to_owned());
        }
        let asked_by = crate::features::remote::NameAskedBy::Dialog;
        self.set_window_name(ctx, name, asked_by);
    }

    /// `text` is trimmed.
    pub(crate) fn act_on_prompt_answer(&mut self, ctx: &egui::Context, prompt: Prompt, text: &str) {
        if let Prompt::WindowTitle = prompt {
            return self.set_window_title(ctx, text);
        }
        if let Prompt::WindowName = prompt {
            return self.name_window(ctx, text);
        }
        if let Prompt::NewCollection = prompt {
            // The images it asked about, not the selection now.
            let Some((found, _)) = self.asked_targets() else {
                return;
            };
            let Some(targets) = self.select_for_action(ctx, found.iter().copied().collect()) else {
                return;
            };
            let added_to = collections::CollectionAddedTo::New(text.to_owned());
            return self.add_to_collection(ctx, targets, added_to);
        }
        if let Prompt::RenameCollection = prompt {
            return self.rename_collection(ctx, text);
        }
        let hidden_shown = matches!(prompt, Prompt::SaveTheme) || self.shown_types().hidden;
        if let Some(why) = crate::model::listing::refused_name(text, hidden_shown) {
            return self.notice.give_error(why);
        }
        if let Prompt::SaveTheme = prompt {
            return self.save_theme(ctx, text);
        }
        if let Prompt::RenameFolder = prompt {
            return self.rename_folder(ctx, text);
        }
        let (mut picked, mut selected) = (None, None);
        if matches!(prompt, Prompt::Rename | Prompt::RenameMany) {
            let Some((found, asked)) = self.asked_targets() else {
                return;
            };
            match prompt {
                // Rename asks about the one file it names (`start_rename`).
                Prompt::Rename => match found[..] {
                    [i] => self.show_file(ctx, i),
                    _ => return,
                },
                _ => match self.select_for_action(ctx, found.iter().copied().collect()) {
                    Some(targets) => selected = Some(targets),
                    None => return,
                },
            }
            picked = Some(asked);
        }
        if matches!(prompt, Prompt::Rename)
            && !self.list.files().is_empty()
            && !self.are_free_to_change(&[self.path(self.list.shown())])
        {
            return;
        }
        // A renamed file stays in its own folder, also a subfolder in the list with subfolders.
        let target = match prompt {
            Prompt::Rename if !self.list.files().is_empty() => {
                self.path(self.list.shown()).with_file_name(text)
            }
            Prompt::NewFolder => match self.dialogs.take_folder() {
                Some(dir) => dir.join(text),
                None => return,
            },
            _ => self.folder.dir().join(text),
        };
        match prompt {
            // In the background, as a share that stopped answering would hold the window.
            // `folder_made` reads the folder again.
            Prompt::NewFolder => {
                // A folder made at the old name of a Rename Folder cut short would make a later
                // start take the renamed folder for still there, and its marks would not follow its
                // files.
                if !self.are_free_of_jobs_cut_short(std::slice::from_ref(&target)) {
                    return;
                }
                let report_tx = self.file_operations.report_sender();
                self.run_in_background(ctx, Vec::new(), Names::Kept, move || {
                    if let Err(e) = std::fs::create_dir(&target) {
                        let told = tf!("{name}: {e}", name = escaped_name(target), e);
                        return Some(Told::FailedWrite(told.into()));
                    }
                    let _ = report_tx.send(OperationReport {
                        folder_made: Some(target),
                        ..Default::default()
                    });
                    None
                });
            }
            Prompt::Rename if self.list.files().is_empty() => {}
            Prompt::Rename if target == self.path(self.list.shown()) => {}
            Prompt::RenameMany => {
                if let (Some(targets), Some(picked)) = (selected, picked) {
                    self.rename_many(ctx, text, targets, picked);
                }
            }
            Prompt::NewCollection
            | Prompt::RenameCollection
            | Prompt::SaveTheme
            | Prompt::RenameFolder
            | Prompt::WindowTitle
            | Prompt::WindowName => {}
            // As Rename Many: in its thread, never over a file or another file's sidecar there;
            // `renamed` puts the list right.
            Prompt::Rename => {
                if let Some(picked) = picked {
                    let file = self.listed_file(self.list.shown());
                    self.rename_in_background(ctx, vec![file], vec![target], picked);
                }
            }
        }
    }

    /// Renames cut short by a crash or a power cut: put the old names back, or finish them, or ask
    /// again at the next start. When a repair was refused (another program changed a photo), it
    /// also offers to save or copy the list of the files not under the names they were to get, and
    /// then to leave the names as they are.
    pub(crate) fn cut_short_dialog(&mut self, ctx: &egui::Context) {
        let cut_short = self.file_operations.cut_short();
        if cut_short.is_empty() {
            return;
        }
        let files: usize = cut_short.iter().map(|c| c.moves().len()).sum();
        let folder = (cut_short.iter())
            .find_map(|c| c.moves().first())
            .and_then(|m| m.0.parent())
            .map_or_else(ShownText::default, escaped_name);
        let is_list_kept = self.file_operations.names_left().map(|(_, kept)| kept);
        let (mut choice, mut save, mut copy, mut leave) = (None, false, false, false);
        egui::Modal::new(egui::Id::unique("cut short")).show(ctx, |ui| {
            crate::ui::menus::framed_buttons(ui);
            ui.show_strong(tr("Rename Many was cut short"));
            ui.show_label(tf!(
                "A crash or a power cut stopped it in {folder}. Some files may have their new \
                 names, some their old ones, and some hidden temporary names ({steps} to put \
                 right).",
                folder,
                steps = count(files, "step")
            ));
            if let Some(is_list_kept) = is_list_kept {
                ui.show_label(tr(
                    "The names could not all be put right. Save or copy the list of the files \
                     that are not under the names they were to get. Then the names can be left \
                     as they are, and those files renamed by hand.",
                ));
                ui.horizontal(|ui| {
                    save = crate::ui::menus::button(ui, tr("Save the list…")).clicked();
                    copy = crate::ui::menus::button(ui, tr("Copy the list")).clicked();
                    ui.add_enabled_ui(is_list_kept, |ui| {
                        let left = crate::ui::menus::button(ui, tr("Leave the names as they are"));
                        leave = left.clicked();
                    });
                });
            }
            ui.horizontal(|ui| {
                if crate::ui::menus::button(ui, tr("Put the old names back")).clicked() {
                    choice = Some(true);
                }
                if crate::ui::menus::button(ui, tr("Finish the renaming")).clicked() {
                    choice = Some(false);
                }
                if crate::ui::menus::button(ui, tr("Later")).clicked() {
                    choice = None;
                    self.file_operations.take_cut_short();
                }
            });
        });
        let list = || {
            self.file_operations
                .names_left()
                .map(|(list, _)| list.to_owned())
        };
        if let Some(list) = list().filter(|_| copy) {
            self.file_operations.copies_something_else();
            ctx.copy_text(list);
            if let Some(kept) = self.file_operations.names_left_kept() {
                kept.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            // Nothing confirms that the clipboard took the list, so the notice says to paste it.
            self.notice.give(tr(
                "The list was copied to the clipboard. Paste it into a file before the names \
                    are left as they are.",
            ));
        }
        if let Some(list) = list().filter(|_| save) {
            self.pick(ctx, Pick::SaveNamesLeft(list));
        }
        if leave {
            return self.work_on_cut_short(ctx, CutShortWork::LeaveNames);
        }
        if let Some(undo) = choice {
            self.work_on_cut_short(ctx, CutShortWork::PutRight(undo));
        }
    }

    /// With every name the renames touch held back from other work. Nothing starts while other work
    /// holds one of those names, and the plans are then asked about again.
    fn work_on_cut_short(&mut self, ctx: &egui::Context, work: CutShortWork) {
        // Asked before the plans are taken: one held back is asked about again.
        let held_back_files: Vec<PathBuf> = (self.file_operations.cut_short().iter())
            .flat_map(|plan| (plan.moves().iter()).flat_map(|(a, b)| [a.clone(), b.clone()]))
            .collect();
        if !self.are_free_to_change(&held_back_files) {
            return;
        }
        // Taken before the plans are, which lets go of it: a plan that is asked about again gets it
        // back.
        let list = (self.file_operations.names_left())
            .map_or_else(String::new, |(list, _)| list.to_owned());
        let plans = match work {
            CutShortWork::SaveList(..) => Vec::new(),
            _ => self.file_operations.take_cut_short(),
        };
        // The marks that a Finish's follow starts from, which its plan keeps for a start that
        // follows it again after a kill (`journal::repair_cut_short`).
        let old_names: Vec<PathBuf> = (plans.iter())
            .flat_map(|plan| {
                rename_plan::pairs(plan.moves())
                    .into_iter()
                    .map(|(from, _)| from)
            })
            .collect();
        let marks_now = self.marks_at_old_names(&old_names);
        let (report_tx, kept) = (
            self.file_operations.report_sender(),
            self.file_operations.names_left_kept(),
        );
        self.run_in_background(ctx, held_back_files, Names::Moved, move || match work {
            CutShortWork::PutRight(undo) => {
                put_cut_short_right(plans, (undo, &marks_now), &report_tx)
            }
            CutShortWork::LeaveNames => {
                leave_names_as_they_are((plans, list), &marks_now, &report_tx)
            }
            CutShortWork::SaveList(list, file) => save_names_left(&list, &file, kept),
        });
    }

    pub(crate) fn login_dialog(&mut self, ctx: &egui::Context) {
        if let Some(mut login) = self.folder.take_login() {
            let mut connect = false;
            let mut password = None;
            let modal = egui::Modal::new(egui::Id::unique("asks login")).show(ctx, |ui| {
                crate::ui::menus::framed_buttons(ui);
                ui.show_label(tf!("Log in to {uri}", uri = escaped_name(&login.uri)));
                egui::Grid::new("login fields").show(ui, |ui| {
                    // Sized outright: in the grid of a modal, desired_width left them a few letters
                    // wide.
                    let size = egui::vec2(220.0, ui.spacing().interact_size.y);
                    let field = |text| egui::TextEdit::singleline(text);
                    ui.show_label(tr("User:"));
                    ui.add_sized(size, field(&mut login.user));
                    ui.end_row();
                    ui.show_label(tr("Domain:"));
                    ui.add_sized(size, field(&mut login.domain));
                    ui.end_row();
                    ui.show_label(tr("Password:"));
                    let edit = ui.add_sized(size, field(&mut login.password).password(true));
                    // The password field first, as the rest has defaults.
                    if login.password.is_empty() {
                        password = Some(edit.id);
                    }
                    connect = entered(&edit);
                    ui.end_row();
                });
                ui.horizontal(|ui| {
                    connect |= crate::ui::menus::button(ui, tr("Connect (Enter)")).clicked();
                    if crate::ui::menus::button(ui, tr("Cancel (Esc)")).clicked() {
                        ui.close();
                    }
                });
            });
            if connect {
                self.mount_as(ctx, login, true);
            } else if !modal.should_close() {
                self.folder.ask_login(login);
                focus_on_open(ctx, password);
            }
        }
    }

    /// The one file it asks about, or how many: not the selection now, which may have changed while
    /// the dialog was open.
    fn delete_dialog_subject(&self, files: &[FileId]) -> ShownText {
        match files {
            [file] => tf!("\"{name}\"", name = self.name_shown(file.name())),
            many => count(many.len(), "file"),
        }
    }

    pub(crate) fn confirm_delete_dialog(&mut self, ctx: &egui::Context) {
        if let Some(Question::Delete(_)) = &self.dialogs.question
            && let Some(Question::Delete(mut question)) = self.dialogs.question.take()
        {
            let removal = question.removal;
            let what = self.delete_dialog_subject(&question.asked.files);
            let mut delete = false;
            let now = ctx.input(|i| i.time);
            let shown = *question.opened_at.get_or_insert(now);
            let enter_answers =
                question.trash_refused.is_none() || now - shown >= ENTER_IGNORED_FOR;
            let enter = enter_answers && self.answers(ctx, egui::Key::Enter);
            let modal = question_modal("delete").show(ctx, |ui| {
                crate::ui::menus::framed_buttons(ui);
                if removal == Removal::Trash {
                    // Noted, so the release tests see how many files the dialog names.
                    let question = tf!("Move {what} to the trash?", what);
                    crate::support::test_hooks::noted(&ui.show_label(&question), &question);
                } else {
                    if let Some(kind) = &question.trash_refused {
                        ui.show_label(tf!(
                            "The trash does not take files in this folder ({kind}), as on network and cloud folders.",
                            kind
                        ));
                    }
                    ui.show_label(tf!("Permanently delete {what}?", what));
                    if let Some(none_left) = &question.asked.none_left {
                        ui.show_label(none_left);
                    }
                    ui.show_weak(tr("This cannot be undone."));
                }
                if let Some(left_out) = &question.asked.left_out {
                    crate::support::test_hooks::noted(&ui.show_weak(left_out), left_out);
                }
                ui.horizontal(|ui| {
                    delete = crate::ui::menus::destructive_button(ui, true, tr("Delete (Enter)")).clicked() || enter;
                    if crate::ui::menus::button(ui, tr("Cancel (Esc)")).clicked() {
                        ui.close();
                    }
                });
            });
            if !enter_answers {
                // The frame that lets Enter answer comes without another event.
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(ENTER_IGNORED_FOR));
            }
            if delete {
                self.dialogs.answered = Subject::Files(question.asked);
                if let Some((targets, picked)) = self.asked_targets() {
                    self.delete_now(ctx, removal, targets, picked);
                }
            } else if !modal.should_close() {
                self.dialogs.question = Some(Question::Delete(question));
            }
        }
    }

    pub(crate) fn confirm_folder_dialog(&mut self, ctx: &egui::Context) {
        if let Some(Question::TrashFolder(picked)) = &self.dialogs.question {
            let target = picked.paths().first();
            let name = target.map(|p| escaped_file_name(p)).unwrap_or_default();
            let mut trash = false;
            let enter = self.answers(ctx, egui::Key::Enter);
            let modal = question_modal("trash folder").show(ctx, |ui| {
                crate::ui::menus::framed_buttons(ui);
                ui.show_label(tf!(
                    "Move the folder \"{name}\" and all in it to the trash?",
                    name
                ));
                ui.horizontal(|ui| {
                    trash =
                        crate::ui::menus::destructive_button(ui, true, tr("Move to Trash (Enter)"))
                            .clicked()
                            || enter;
                    if crate::ui::menus::button(ui, tr("Cancel (Esc)")).clicked() {
                        ui.close();
                    }
                });
            });
            if trash {
                self.trash_folder(ctx);
            } else if modal.should_close() {
                self.dialogs.question = None;
            }
        }
    }

    /// The collection's images stay.
    pub(crate) fn confirm_collection_dialog(&mut self, ctx: &egui::Context) {
        let Some(Question::TrashCollection(picked)) = &self.dialogs.question else {
            return;
        };
        let Some(file) = picked.paths().first().cloned() else {
            return;
        };
        // A collection is shown by its name without ".gqv".
        let name = escaped_name(file.file_stem().unwrap_or_default());
        let question = tf!(
            "Move the collection \"{name}\" to the trash? Its images stay where they are.",
            name
        );
        let mut trash = false;
        let enter = self.answers(ctx, egui::Key::Enter);
        let modal = question_modal("trash collection").show(ctx, |ui| {
            crate::ui::menus::framed_buttons(ui);
            ui.show_label(&question);
            ui.horizontal(|ui| {
                trash = crate::ui::menus::destructive_button(ui, true, tr("Move to Trash (Enter)"))
                    .clicked()
                    || enter;
                if crate::ui::menus::button(ui, tr("Cancel (Esc)")).clicked() {
                    ui.close();
                }
            });
        });
        let picked = match trash || modal.should_close() {
            true => self.dialogs.take_picked_folder(),
            false => None,
        };
        if let Some(picked) = picked.filter(|_| trash) {
            self.trash_collection(ctx, picked);
        }
    }

    /// Asks before Open With Default App opens many files, because each starts a program of its
    /// own.
    pub(crate) fn confirm_open_dialog(&mut self, ctx: &egui::Context) {
        let Some(Question::OpenFiles(files)) = &self.dialogs.question else {
            return;
        };
        let n = files.len();
        let question = tf!(
            "Open {files}, each in its default application?",
            files = count(n, "file")
        );
        let mut open = false;
        let enter = self.answers(ctx, egui::Key::Enter);
        let modal = question_modal("open files").show(ctx, |ui| {
            crate::ui::menus::framed_buttons(ui);
            ui.show_label(&question);
            ui.horizontal(|ui| {
                open = crate::ui::menus::button(ui, tr("Open (Enter)")).clicked() || enter;
                if crate::ui::menus::button(ui, tr("Cancel (Esc)")).clicked() {
                    ui.close();
                }
            });
        });
        if (open || modal.should_close())
            && let Some(Question::OpenFiles(files)) = self.dialogs.question.take()
            && open
        {
            self.open_in("", files);
        }
    }

    /// Preferences or a modal dialog. The keys then go there, not to the shortcuts.
    pub(crate) fn dialog_open(&self) -> bool {
        self.preferences.is_open() || self.modal_open()
    }

    /// It takes Esc before anything under it. This is the one list of them, and Preferences leaves
    /// Esc to it.
    pub(crate) fn modal_open(&self) -> bool {
        self.dialogs.question.is_some()
            || self.folder.asks_login()
            || self.print_dialog.is_some()
            || self.lightroom.is_some()
            || self.save_as.is_some()
            || !self.file_operations.cut_short().is_empty()
    }

    /// Whether `key`, Enter or Esc, gives the default answer of what is open. The key is taken when
    /// it does. Only a new press without Ctrl or Alt answers, and only while no widget has the
    /// keyboard focus (`focus_held`), as a focused button answers Enter with its own click. Every
    /// dialog and window reads its Enter or Esc here
    /// (`source_rules::keys_answer_through_one_place`).
    pub(crate) fn answers(&self, ctx: &egui::Context, key: egui::Key) -> bool {
        if self.focus_held(ctx, |_| true) {
            return false;
        }
        ctx.input_mut(|i| {
            let new = |e: &egui::Event| {
                matches!(e, egui::Event::Key { key: k, pressed: true, repeat: false, modifiers, .. }
                    if *k == key && !modifiers.ctrl && !modifiers.alt && !modifiers.command)
            };
            let at = i.events.iter().position(new);
            at.map(|at| i.events.remove(at)).is_some()
        })
    }

    /// Whether a widget has the keyboard focus, so that the keys of this frame are its own. An open
    /// menu or drop-down list has the Esc that closes it. egui takes a text field's focus away at
    /// the start of the frame Esc is pressed in, and the field gives it up as it reads Enter, so
    /// for those keys the focus the last frame ended with counts too, but only when egui says it
    /// held then: a widget gone from the window keeps the focus until the end of a frame. The image
    /// area does not count, because it holds the focus for a screen reader, and neither does a
    /// widget for which `counts` is false. `answers` and the shortcuts in `read_keys` both ask
    /// here.
    pub(crate) fn focus_held(
        &self,
        ctx: &egui::Context,
        counts: impl Fn(egui::Id) -> bool,
    ) -> bool {
        let pressed = |keys: &[egui::Key]| {
            let is_one = |e: &egui::Event| matches!(e, egui::Event::Key { key, pressed: true, .. } if keys.contains(key));
            ctx.input(|i| i.events.iter().any(is_one))
        };
        if egui::Popup::is_any_open(ctx) && pressed(&[egui::Key::Escape]) {
            return true;
        }
        let before = ctx
            .data(|d| d.get_temp::<Option<egui::Id>>(focus_before()))
            .flatten()
            .filter(|&id| ctx.memory(|m| m.had_focus_last_frame(id)))
            .filter(|_| pressed(&[egui::Key::Enter, egui::Key::Escape]));
        let now = ctx.memory(|m| m.focused());
        [before, now]
            .into_iter()
            .flatten()
            .any(|f| Some(f) != self.image_area_id && counts(f))
    }

    /// For `answers` in the next frame.
    pub(crate) fn note_focus(&self, ctx: &egui::Context) {
        let focused = ctx.memory(|m| m.focused());
        ctx.data_mut(|d| d.insert_temp(focus_before(), focused));
    }
}

/// Puts the old names of the plans back (`undo`), or finishes them, and sends what follows the
/// files to `report_tx`. A plan finished keeps `marks_now`, the marks at the old names as it began.
/// The plans whose repair is refused are asked about again at once. Returns what to tell.
fn put_cut_short_right(
    plans: Vec<journal::CutShort>,
    (undo, marks_now): (bool, &journal::MarksAtOldNames),
    report_tx: &KeptAnswerSender<OperationReport>,
) -> Option<Told> {
    let (mut renamed, mut left) = (0, 0);
    let (mut moved, mut left_plans, mut names_left) = (Vec::new(), Vec::new(), String::new());
    let (mut marks_at_new_names, mut marks_put_back) = (Default::default(), Vec::new());
    let mut renames_done = Vec::new();
    for plan in plans {
        // Read before the repair, which removes the plan.
        let known = journal::read_marks_at_new_names(plan.path());
        // Put right by another window: nothing done here, nothing to tell.
        let Some(repaired) = journal::repair_cut_short(&plan, undo, marks_now) else {
            continue;
        };
        let l = repaired.left;
        (renamed, left) = (renamed + repaired.renamed, left + l);
        // Finished: marks and collections follow the files. Put back: a mark set at a new name
        // while the job ran goes back with its photo. The plan goes once they are written.
        match (undo, l, repaired.finished) {
            (_, 0, Some(kept)) => renames_done.push(kept),
            (false, 0, None) => moved.extend(rename_plan::pairs(plan.moves())),
            (true, 0, None) => marks_put_back.extend(rename_plan::marks_put_back(
                &rename_plan::pairs(plan.moves()),
                &known,
            )),
            _ => {}
        }
        Extend::extend(&mut marks_at_new_names, known);
        if l > 0 {
            names_left += &journal::names_left(&plan, undo);
            left_plans.push(plan);
        }
    }
    let header = tr(
        "Rename Many was cut short, and these files are not under the names it was to give \
         them. Each line names a file as it is now, then the name it was to get.",
    );
    // One report when the steps are done, as the folder is read again for it: read before, the list
    // would show the names of the middle.
    let _ = report_tx.send(OperationReport {
        read_again: crate::model::listing_thread::ListingReads::Whole,
        moved: FilesMoved::FromARecord(moved),
        cut_short_left: (!left_plans.is_empty())
            .then(|| (left_plans, format!("{header}\n{names_left}"))),
        marks_at_new_names,
        marks_put_back,
        renames_done,
        ..Default::default()
    });
    let files = count(renamed, "file");
    let mut message = match undo {
        true => tf!("{files} given their old names back", files),
        false => tf!("{files} renamed", files),
    };
    if left > 0 {
        let files = count(left, "file");
        message += &tf!("; {files} could not be, asked about again", files);
        return Some(Told::FailedWrite(message.into()));
    }
    Some(Told::Notice(message))
}

/// Nothing is renamed or deleted. The marks and collections follow the renames that were done, from
/// `marks_now`, the marks at the old names as the answer was given, and each plan goes once they
/// are written (`journal::leave_names`). A plan whose folder cannot be told now, or that cannot be
/// read, is asked about again at once with `list`. Returns what to tell.
fn leave_names_as_they_are(
    (plans, list): (Vec<journal::CutShort>, String),
    marks_now: &journal::MarksAtOldNames,
    report_tx: &KeptAnswerSender<OperationReport>,
) -> Option<Told> {
    use journal::NotLeft;
    let (mut left, mut failed, mut renames_done) = (Vec::new(), Vec::new(), Vec::new());
    let (mut asked_again, mut failed_again) = (Vec::new(), Vec::new());
    let mut marks_at_new_names = journal::MarksAtNewNames::new();
    let mut answered = false;
    for plan in plans {
        // Read before the plan goes.
        let known = journal::read_marks_at_new_names(plan.path());
        match journal::leave_names(&plan, marks_now) {
            // Kept until followed, the plan holds the marks at the new names.
            Ok((_, Some(kept))) => renames_done.push(kept),
            Ok((followed, None)) => {
                marks_at_new_names.extend(known);
                left.extend(followed);
            }
            Err(NotLeft::PutRightElsewhere) => continue,
            Err(NotLeft::Untouched(e)) => {
                failed.push(e);
                continue;
            }
            Err(NotLeft::AskedAgain(e)) => {
                failed_again.push(e);
                asked_again.push(plan);
            }
        }
        answered = true;
    }
    let _ = report_tx.send(OperationReport {
        read_again: crate::model::listing_thread::ListingReads::Whole,
        moved: FilesMoved::FromARecord(left),
        marks_at_new_names,
        renames_done,
        cut_short_left: (!asked_again.is_empty()).then_some((asked_again, list)),
        ..Default::default()
    });
    // Each plan's failure is told, those asked about again first.
    let mut failures = crate::support::threads::Tellings::default();
    for e in failed_again {
        failures.add(Told::FailedWrite(
            tf!(
                "Could not leave the names as they are: {e}. They are asked about again.",
                e
            )
            .into(),
        ));
    }
    // A plan that could not be opened or is open in another window stays, and is told, also beside
    // a plan asked about again.
    for e in failed {
        failures.add(Told::FailedWrite(
            tf!(
                "Could not leave the names as they are: {e}. Rename Many asks about them again at \
             the next start.",
                e
            )
            .into(),
        ));
    }
    if let Some(told) = failures.told() {
        return Some(told);
    }
    // Another window had every plan, so nothing was left as it is here.
    if !answered {
        return Some(Told::Notice(tr(
            "Another window has put these renames right already. Nothing was changed here.",
        )));
    }
    Some(Told::Notice(tr("The names were left as they are")))
}

/// Once `list` is written, `kept` is raised, and the names may be left as they are. Returns what to
/// tell.
fn save_names_left(
    list: &str,
    file: &collections::PickedListName,
    kept: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
) -> Option<Told> {
    use std::io::Write;
    let write = |f: &mut std::fs::File| f.write_all(list.as_bytes());
    let name = escaped_name(file.path());
    Some(match file.write_list_text(write) {
        Ok(()) => {
            if let Some(kept) = kept {
                kept.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            Told::Notice(tf!("Saved {file}", file = name))
        }
        Err(e) => Told::FailedWrite(tf!("Could not save {name}: {e}", name, e).into()),
    })
}

/// The one modal that a `Question` is drawn in. `kind` keeps egui's memory of one question's size
/// from the next one's.
pub(crate) fn question_modal(kind: &str) -> egui::Modal {
    egui::Modal::new(egui::Id::unique("question").with(kind))
}

/// While no widget has the focus. Only for a dialog that stays open: focus given in the frame it
/// closes would stay on a field that is gone, and take the next key.
fn focus_on_open(ctx: &egui::Context, field: Option<egui::Id>) {
    if let Some(id) = field
        && ctx.memory(|m| m.focused().is_none())
    {
        ctx.memory_mut(|m| m.request_focus(id));
    }
}

/// The key in egui's memory under which `note_focus` keeps the last frame's focus.
fn focus_before() -> egui::Id {
    egui::Id::unique("glimt focus before this frame")
}

/// A field's own Enter is the one Enter read beside `App::answers`, as the field lets the focus go
/// with it.
pub(crate) fn entered(field: &egui::Response) -> bool {
    field.lost_focus() && field.ctx.input(|i| i.key_pressed(egui::Key::Enter))
}

/// For Rename Many's preview, when `name`, the first new name, has a character that the FAT or
/// exFAT file system `fat` of its folder refuses.
fn fat_warning(name: &std::ffi::OsStr, fat: Option<&str>) -> Option<ShownText> {
    let kind = fat.filter(|_| name.to_string_lossy().contains(NOT_ON_FAT))?;
    Some(tf!(
        "A {kind} file system, as on a camera card, allows none of : ? * \" < > | \\ in a name.",
        kind = escaped_name(kind)
    ))
}

/// zenity's, or kdialog's where zenity is missing. It waits for the user.
#[cfg(not(test))]
fn run_chooser(
    title: &str,
    start: &Path,
    (save, folder, several): (bool, bool, bool),
) -> std::io::Result<std::process::Output> {
    use crate::files::external;
    use std::os::unix::ffi::OsStringExt;
    let zenity = || {
        let mut cmd = external::command("zenity");
        cmd.arg("--file-selection").arg("--title").arg(title);
        cmd.arg("--filename").arg(start);
        if save {
            cmd.arg("--save").arg("--confirm-overwrite");
        }
        if folder {
            cmd.arg("--directory");
        }
        if several {
            cmd.arg("--multiple")
                .arg("--separator")
                .arg(OsString::from_vec(FOLDERS_SEPARATOR.to_vec()));
        }
        #[allow(clippy::disallowed_methods)] // waits for the user, in the chooser's own thread
        cmd.output()
    };
    // KDE desktops often have kdialog but not zenity. Its folder dialog picks one folder only, also
    // for Open Several Folders.
    let kdialog = || {
        let mode = if save {
            "--getsavefilename"
        } else if folder {
            "--getexistingdirectory"
        } else {
            "--getopenfilename"
        };
        let mut cmd = external::command("kdialog");
        cmd.arg("--title").arg(title).arg(mode).arg(start);
        #[allow(clippy::disallowed_methods)] // waits for the user, in the chooser's own thread
        cmd.output()
    };
    match (
        external::has_program("zenity"),
        external::has_program("kdialog"),
    ) {
        (true, _) => zenity(),
        (false, true) => kdialog(),
        (false, false) => Err(std::io::ErrorKind::NotFound.into()),
    }
}

/// `None` for Cancel, which exits with status 1 in both choosers. Any other failure is told, with
/// the last line of its errors, as GTK's warnings come before it.
fn path_picked(mut chooser: std::process::Output) -> Result<Option<PathBuf>, ShownText> {
    use std::os::unix::ffi::OsStringExt;
    match chooser.status.code() {
        Some(0) => {
            chooser.stdout.pop_if(|b| *b == b'\n');
            Ok(Some(PathBuf::from(OsString::from_vec(chooser.stdout))))
        }
        Some(1) => Ok(None),
        _ => {
            let errors = String::from_utf8_lossy(&chooser.stderr);
            let last = errors.lines().rev().find(|line| !line.trim().is_empty());
            let status = chooser.status.to_string();
            let why = ShownText::from_file_text_on_one_line(last.unwrap_or(&status));
            Err(tf!("The file dialog failed: {why}", why))
        }
    }
}

/// Split at `FOLDERS_SEPARATOR`. `None` when a part is not a full path, as opening the parts could
/// then open other folders than those picked.
fn picked_folders(answer: &[u8]) -> Option<Vec<PathBuf>> {
    use std::os::unix::ffi::OsStringExt;
    if answer.is_empty() {
        return Some(Vec::new());
    }
    let mut parts = Vec::new();
    let mut rest = answer;
    while let Some(at) =
        (rest.windows(FOLDERS_SEPARATOR.len())).position(|w| w == FOLDERS_SEPARATOR)
    {
        parts.push(&rest[..at]);
        rest = &rest[at + FOLDERS_SEPARATOR.len()..];
    }
    parts.push(rest);
    (parts.iter().all(|part| part.starts_with(b"/"))).then(|| {
        parts
            .iter()
            .map(|part| PathBuf::from(OsString::from_vec(part.to_vec())))
            .collect()
    })
}

/// With the folder of `CHOOSER_PICKS`, or as Cancel.
#[cfg(test)]
fn run_chooser(
    _title: &str,
    _start: &Path,
    _kind: (bool, bool, bool),
) -> std::io::Result<std::process::Output> {
    use std::os::unix::{ffi::OsStringExt, process::ExitStatusExt};
    let picked = crate::support::threads::lock_even_if_poisoned(&CHOOSER_PICKS).clone();
    Ok(std::process::Output {
        // Cancel exits with status 1, which is 256 in a raw wait status.
        status: std::process::ExitStatus::from_raw(if picked.is_some() { 0 } else { 256 }),
        stdout: picked.map_or_else(Vec::new, |p| p.into_os_string().into_vec()),
        stderr: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use crate::files::file_io;
    use crate::files::file_ops;
    use crate::model::collections;
    use crate::support::lang;
    use crate::support::test_support::{
        SimulatedShare, app_on, broken, open_now, save_images, temp_dir,
    };
    use crate::support::threads;
    use crate::ui::actions;
    use eframe::egui;
    use std::fs;
    use std::process;
    use std::time::Duration;

    /// Risk: a file dialog that cannot open its window does nothing and says nothing, as Cancel.
    #[test]
    fn a_chooser_that_fails_is_told() {
        use std::os::unix::process::ExitStatusExt;
        let ended = |raw: i32, stdout: &str, stderr: &str| {
            super::path_picked(process::Output {
                status: process::ExitStatus::from_raw(raw),
                stdout: stdout.into(),
                stderr: stderr.into(),
            })
        };
        assert_eq!(ended(0, "/a.png\n", ""), Ok(Some("/a.png".into())));
        assert_eq!(ended(1 << 8, "", "a warning"), Ok(None));
        let failed = ended(255 << 8, "", "a warning\ncannot open display\n\n").unwrap_err();
        assert_eq!(failed, "The file dialog failed: cannot open display");
        let killed = ended(11, "", "").unwrap_err();
        assert!(killed.contains("signal: 11"), "{killed}");
    }

    /// Risk: an image the search hides goes into the list, or the rows' order is lost.
    #[test]
    fn save_list_as_saves_the_rows_shown_in_their_order() {
        use super::Pick;
        use crate::support::test_support::wait_until;
        let dir = temp_dir();
        fs::create_dir_all(dir.join("lists")).unwrap();
        save_images(&dir, 2, &["a.png", "b.png", "c.png"]);
        let (mut app, ctx) = app_on(&dir);
        app.search.set_query(r"re:/[ac]\.png$");
        app.update_search(&ctx);
        // The rows of a fuzzy search, best first, in another order than the list's.
        app.list.set_matches(Some(vec![2, 0]));
        app.run(&ctx, actions::Action::SaveListAs);
        // The test's chooser is shared with other tests, so the answer is given here.
        let Some(Pick::SaveList(paths)) = app.dialogs.file_dialog.take() else {
            panic!("Save List As opened no chooser to save a list");
        };
        assert_eq!(paths, [dir.join("c.png"), dir.join("a.png")]);
        let file = dir.join("lists/shown.txt");
        let list = collections::PickedListName::picked(file.clone(), None);
        let list = list.unwrap();
        app.save_list(&ctx, paths.clone(), list);
        wait_until(&mut app, &ctx, |app| !app.working());
        assert_eq!(collections::load(&file).unwrap(), paths);
        let text = fs::read_to_string(&file).unwrap();
        // Outside the list's folder, so written absolute.
        let (c, a) = (paths[0].to_str().unwrap(), paths[1].to_str().unwrap());
        assert!(text.ends_with(&format!("\n{c}\n{a}\n")), "{text}");
    }

    /// Risk: a list writer that takes the chooser's name unchecked writes over a user's image or
    /// collection (#329).
    #[test]
    fn a_list_is_saved_only_at_a_name_that_is_a_list() {
        use super::Pick;
        use crate::support::test_support::wait_until;
        let dir = temp_dir();
        save_images(&dir, 2, &["a.png"]);
        fs::write(dir.join("c.gqv"), "#GQview collection\n").unwrap();
        let (mut app, ctx) = app_on(&dir);
        let refused = lang::tr("Not saved: a list's name must end in .txt or .m3u");
        for is_names_left in [false, true] {
            for name in ["a.png", "c.gqv", "list"] {
                let pick = match is_names_left {
                    false => Pick::SaveList(vec![dir.join("a.png")]),
                    true => Pick::SaveNamesLeft("a.png → b.png\n".into()),
                };
                let before = fs::read(dir.join(name)).ok();
                app.notice.clear();
                // As the chooser answers when the user let it replace the file there.
                let at_pick = file_io::fingerprint(&dir.join(name));
                let (tx, rx) = threads::answer_channel(&app.busy);
                tx.send((Some(dir.join(name)), at_pick)).unwrap();
                app.dialogs.file_dialog = Some(pick);
                app.dialogs.picked_path = threads::Receiving::of(rx);
                app.receive_picked(&ctx);
                wait_until(&mut app, &ctx, |app| !app.working());
                assert_eq!(fs::read(dir.join(name)).ok(), before, "{name}");
                assert_eq!(app.notice.text(), Some(refused.as_str()), "{name}");
            }
        }
    }

    /// Risk: a list of only the images found so far is told as saved.
    #[test]
    fn save_list_as_waits_until_the_folder_is_read() {
        use super::Pick;
        use crate::support::test_support::{app_on, wait_until};
        let dir = temp_dir();
        save_images(&dir, 2, &["a.png"]);
        let (mut app, ctx) = app_on(&dir);
        app.visit(&ctx, dir.clone());
        assert!(app.folder.is_listing());
        app.run(&ctx, actions::Action::SaveListAs);
        assert!(app.dialogs.file_dialog.is_none());
        let wait = lang::tr("The folder is still being read: save the list when it is whole");
        assert_eq!(app.notice.text(), Some(wait.as_str()));
        wait_until(&mut app, &ctx, |app| !app.folder.is_listing());
        app.run(&ctx, actions::Action::SaveListAs);
        assert!(matches!(
            app.dialogs.file_dialog.take(),
            Some(Pick::SaveList(_))
        ));
    }

    /// Risk: a folder named "trip" and a line break and "etc" opens the folder "trip" beside it.
    #[test]
    fn a_line_break_in_a_picked_folder_does_not_split_it() {
        use std::path::PathBuf;
        let picked = |answer: &[u8]| super::picked_folders(answer);
        assert_eq!(
            picked(b"/x/trip\netc\n//\n/y"),
            Some(vec![PathBuf::from("/x/trip\netc"), PathBuf::from("/y")])
        );
        // A name that ends with a line break, and one inside a folder whose name does.
        assert_eq!(
            picked(b"/x/a\n\n//\n/x/a\n/b"),
            Some(vec![PathBuf::from("/x/a\n"), PathBuf::from("/x/a\n/b")])
        );
        assert_eq!(picked(b"/"), Some(vec![PathBuf::from("/")]));
        assert_eq!(picked(b""), Some(Vec::new()));
        // An answer whose parts are not full paths is refused whole.
        assert_eq!(picked(b"/x\n//\netc"), None);
        assert_eq!(picked(b"etc"), None);
    }

    /// Each folder taken from a damaged answer is a full path.
    #[test]
    fn survives_broken_folder_answers() {
        for bytes in broken(b"/x/trip\netc\n//\n/y\n//\n/") {
            for folder in super::picked_folders(&bytes).unwrap_or_default() {
                assert!(folder.is_absolute());
            }
        }
    }

    /// The list of names can be saved, and then the names left as they are. Risk: the dialog comes
    /// back at every start with no way out.
    #[test]
    fn a_refused_repair_is_asked_about_again_with_a_way_out() {
        use crate::files::journal;
        use crate::support::test_support::wait_until;
        let dir = temp_dir();
        let (plans, p) = (dir.join("plans"), |n: &str| dir.join(n));
        fs::create_dir_all(&dir).unwrap();
        fs::write(p("a.txt"), "a").unwrap();
        let moves = vec![(p("a.txt"), p("b.txt"))];
        let mut plan = journal::start_journal(&plans, &moves).unwrap();
        journal::rename_step(file_io::Checked::in_a_test(&moves[0].0), &moves[0].1)
            .done_in_a_test()
            .in_a_test();
        plan.count_rename_done().unwrap();
        plan.keep_on_disk();
        // Another program changes the photo after "Later".
        fs::write(p("b.txt"), "a, edited").unwrap();
        let (mut app, ctx) = app_on(&dir);
        let found = journal::cut_short_plans(&plans);
        app.file_operations
            .ask_again_about_cut_short(found, String::new());
        app.work_on_cut_short(&ctx, super::CutShortWork::PutRight(true));
        wait_until(&mut app, &ctx, |app| !app.working());
        let (list, is_kept) = app.file_operations.names_left().unwrap();
        let line = format!("{} → {}", p("b.txt").display(), p("a.txt").display());
        assert!(list.contains(&line), "{list}");
        assert!(!is_kept);
        assert_eq!(app.file_operations.cut_short().len(), 1);
        let list = list.to_owned();
        let left = collections::PickedListName::picked(p("left.txt"), None);
        let left = left.unwrap();
        let save = super::CutShortWork::SaveList(list.clone(), left);
        app.work_on_cut_short(&ctx, save);
        wait_until(&mut app, &ctx, |app| !app.working());
        assert_eq!(fs::read_to_string(p("left.txt")).unwrap(), list);
        assert_eq!(
            app.file_operations.names_left().map(|(_, kept)| kept),
            Some(true)
        );
        app.work_on_cut_short(&ctx, super::CutShortWork::LeaveNames);
        wait_until(&mut app, &ctx, |app| !app.working());
        assert!(app.file_operations.cut_short().is_empty());
        assert!(journal::cut_short_plans(&plans).is_empty());
        assert_eq!(fs::read_to_string(p("b.txt")).unwrap(), "a, edited");
        assert!(!p("a.txt").exists());
    }

    /// Whether the start finishes the renames or puts them back (#311). Risk: the start's repair
    /// after a kill loses a mark set during Rename Many, or puts an old mark left at the new name
    /// on the photo.
    #[cfg(feature = "marks")]
    #[test]
    fn the_start_gives_a_photo_the_mark_set_at_its_new_name_during_rename_many() {
        use crate::files::journal;
        use crate::support::test_support::wait_until;
        // Whether the renames are put back, the marks known at c.png when the job began (`None` for
        // a plan of Glimt 0.98), the stars set at c.png meanwhile, and the stars of a.png and c.png
        // at the end.
        for (undo, known, meanwhile, stars_a, stars_c) in [
            (true, Some((0, 0)), 5, 5, 0),
            (true, Some((0, 4)), 4, 2, 4),
            (false, Some((0, 0)), 5, 0, 5),
            (false, Some((0, 4)), 4, 0, 2),
            (true, None, 5, 2, 5),
        ] {
            let dir = temp_dir();
            let (plans, p) = (dir.join("plans"), |n: &str| dir.join(n));
            fs::create_dir_all(&dir).unwrap();
            fs::write(p("a.png"), "a").unwrap();
            let (mut app, ctx) = app_on(&dir);
            let rate = |app: &mut crate::App, n: &str, stars: u8| {
                let file = crate::support::test_support::unlisted(&[p(n)]);
                app.marks.rate(&file, stars);
            };
            rate(&mut app, "a.png", 2);
            let moves = vec![(p("a.png"), p("c.png"))];
            let marks = journal::MarksWhenBegun {
                at_new_names: known.map(|k| (p("c.png"), k)).into_iter().collect(),
                ..Default::default()
            };
            let mut plan = journal::start_journal_marked(&plans, &moves, &marks).unwrap();
            journal::rename_step(file_io::Checked::in_a_test(&moves[0].0), &moves[0].1)
                .done_in_a_test()
                .in_a_test();
            plan.count_rename_done().unwrap();
            plan.keep_on_disk();
            // Another window rates the photo at its new name before Glimt is killed.
            rate(&mut app, "c.png", meanwhile);
            wait_until(&mut app, &ctx, |app| !app.working());
            let found = journal::cut_short_plans(&plans);
            app.file_operations
                .ask_again_about_cut_short(found, String::new());
            app.work_on_cut_short(&ctx, super::CutShortWork::PutRight(undo));
            wait_until(&mut app, &ctx, |app| !app.working());
            let stars = |n: &str| app.marks.get(&p(n)).1;
            let case = (undo, known);
            assert_eq!(
                (stars("a.png"), stars("c.png")),
                (stars_a, stars_c),
                "{case:?}"
            );
        }
    }

    /// Its plan holds no marks at the old names, so the start asks about it rather than following
    /// it. Risk: a second follow after a kill swaps the stars back to the other photo.
    #[cfg(feature = "marks")]
    #[test]
    fn a_swap_left_by_glimt_0_114_is_finished_once_with_its_marks() {
        use crate::files::journal;
        use crate::support::test_support::{run_background_until, wait_until};
        use file_io::write_later_in_user_folders;
        let dir = temp_dir();
        let (plans, p) = (dir.join("plans"), |n: &str| dir.join(n));
        fs::create_dir_all(&dir).unwrap();
        fs::write(p("a.png"), "a").unwrap();
        fs::write(p("b.png"), "b").unwrap();
        let moves = vec![
            (p("a.png"), p("a.hidden")),
            (p("b.png"), p("b.hidden")),
            (p("a.hidden"), p("b.png")),
            (p("b.hidden"), p("a.png")),
        ];
        let mut plan = journal::start_journal(&plans, &moves).unwrap();
        for (from, to) in &moves {
            let checked = file_io::Checked::in_a_test(from);
            journal::rename_step(checked, to)
                .done_in_a_test()
                .in_a_test();
            plan.count_rename_done().unwrap();
        }
        plan.keep_on_disk();
        let (mut app, ctx) = app_on(&dir);
        for (name, n) in [("a.png", 1), ("b.png", 2)] {
            let file = crate::support::test_support::unlisted(&[p(name)]);
            app.marks.rate(&file, n);
        }
        wait_until(&mut app, &ctx, |app| !app.working());
        assert!(
            journal::renames_done_in(&plans).is_empty(),
            "followed unasked"
        );
        let found = journal::cut_short_plans(&plans);
        let plan_path = found[0].path().to_path_buf();
        app.file_operations
            .ask_again_about_cut_short(found, String::new());
        // The writes of the user's folders wait, so that the plan is copied after the window
        // followed it and before it goes, where a kill leaves it.
        let (release, held) = std::sync::mpsc::channel::<()>();
        write_later_in_user_folders(move || held.recv().unwrap());
        app.work_on_cut_short(&ctx, super::CutShortWork::PutRight(false));
        let stars = |app: &crate::App, n: &str| app.marks.get(&p(n)).1;
        let swapped = |app: &crate::App| (stars(app, "a.png"), stars(app, "b.png")) == (2, 1);
        assert!(
            run_background_until(&mut app, &ctx, swapped),
            "the Finish's follow"
        );
        let at_the_kill = dir.join("plan-at-the-kill");
        let (from_plan, to_copy) = (plan_path.clone(), at_the_kill.clone());
        write_later_in_user_folders(move || {
            fs::copy(from_plan, to_copy).unwrap();
        });
        release.send(()).unwrap();
        let is_followed = |app: &crate::App| !app.working() && !plan_path.exists();
        wait_until(&mut app, &ctx, is_followed);
        fs::rename(&at_the_kill, &plan_path).unwrap();
        let found = journal::renames_done_in(&plans);
        assert_eq!(found.len(), 1, "the Finish's plan");
        let report = file_ops::OperationReport {
            renames_done: found,
            ..Default::default()
        };
        let _ = app.file_operations.report_sender().send(report);
        wait_until(&mut app, &ctx, is_followed);
        assert_eq!((stars(&app, "a.png"), stars(&app, "b.png")), (2, 1));
    }

    /// Risk: one file that a share no longer answers about keeps every chooser from opening. A file
    /// whose fingerprint did not come in time counts as changed and stays, told.
    #[test]
    fn the_chooser_opens_while_a_picked_file_cannot_be_looked_at() {
        use super::{CHOOSER_PICKS, Pick};
        use crate::support::test_support::{run_background_until, wait_until};
        use file_io::PickedFiles;
        use threads::lock_even_if_poisoned;
        let dir = temp_dir();
        fs::create_dir_all(dir.join("sub")).unwrap();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        for path in [&a, &b] {
            image::RgbImage::new(2, 2).save(path).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        *lock_even_if_poisoned(&CHOOSER_PICKS) = Some(dir.join("sub"));
        let share = SimulatedShare::over(&dir);
        share.stalls_the_pick_of(&a);
        let picked =
            PickedFiles::new(vec![a.clone(), b.clone()]).given_up_after(Duration::from_millis(200));
        app.pick(&ctx, Pick::MoveTo(picked));
        let answered =
            run_background_until(&mut app, &ctx, |app| app.dialogs.file_dialog.is_none());
        assert!(answered, "the chooser's answer never came");
        let done = run_background_until(&mut app, &ctx, |app| !app.working());
        drop(share);
        assert!(done);
        assert!(a.exists() && b.exists());
        let told = app.notice.text().unwrap_or_default().to_owned();
        assert!(told.contains("changed"), "{told}");
        app.pick(&ctx, Pick::MoveTo(PickedFiles::new(vec![b.clone()])));
        wait_until(&mut app, &ctx, |app| {
            app.dialogs.file_dialog.is_none() && !app.working() && !b.exists()
        });
        *lock_even_if_poisoned(&CHOOSER_PICKS) = None;
        assert!(dir.join("sub/b.png").exists());
    }

    /// And not with the English reason that `--remote name` prints. The name is kept as it was.
    #[test]
    fn a_window_name_refused_is_told_in_the_users_language() {
        let dir = temp_dir();
        let (mut app, ctx) = app_on(&dir);
        app.name_window(&ctx, "4242");
        let told = "Could not name this window: a name holds letters, digits, - and _, \
                    not only digits, and at most 64 bytes";
        assert_eq!(app.notice.text(), Some(told));
        assert!(include_str!("../../po/no_nb.po").contains(told));
    }

    /// Esc opens none of them. (Five or fewer would start the programs, so they are not tried
    /// here.)
    #[test]
    fn opening_many_files_in_their_default_applications_asks_first() {
        use actions::Action;
        let dir = temp_dir();
        for i in 0..6 {
            image::RgbImage::new(2, 2)
                .save(dir.join(format!("{i}.png")))
                .unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        app.run(&ctx, Action::SelectAll);
        app.run(&ctx, Action::OpenWith);
        assert!(
            matches!(&app.dialogs.question, Some(super::Question::OpenFiles(f)) if f.len() == 6)
        );
        assert!(app.modal_open());
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.confirm_open_dialog(ui.ctx())
        });
        assert!(
            matches!(&app.dialogs.question, Some(super::Question::OpenFiles(f)) if f.len() == 6)
        );
        let esc = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        let input = egui::RawInput {
            events: vec![esc],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| app.confirm_open_dialog(ui.ctx()));
        assert!(app.dialogs.question.is_none());
    }

    /// Risk: the files vanish from the list.
    #[test]
    fn a_new_name_that_would_be_hidden_is_refused() {
        use super::Prompt;
        use actions::Action;
        let dir = temp_dir();
        save_images(&dir, 2, &["a.png", "b.png"]);
        let (mut app, ctx) = app_on(&dir);
        let told = |name: &str| {
            format!("{name} starts with a dot and would be hidden: choose another name")
        };
        app.run(&ctx, Action::Rename);
        app.act_on_prompt_answer(&ctx, Prompt::Rename, ".a.png");
        assert_eq!(app.notice.text(), Some(told(".a.png").as_str()));
        app.notice.clear();
        app.run(&ctx, Action::SelectAll);
        app.run(&ctx, Action::Rename);
        app.act_on_prompt_answer(&ctx, Prompt::RenameMany, ".#");
        assert_eq!(app.notice.text(), Some(told(".#").as_str()));
        assert!(dir.join("a.png").exists() && dir.join("b.png").exists());
        assert!(include_str!("../../po/no_nb.po").contains(&told("{text}")));
        assert!(crate::model::listing::refused_name(".a.png", true).is_none());
    }

    /// The card's file system is looked up once, in the background, as the dialog opens.
    #[test]
    fn rename_many_warns_of_what_fat_refuses() {
        use crate::files::new_names::test_mount;
        use std::ffi::OsStr;
        let d = temp_dir();
        save_images(&d, 2, &["a.png"]);
        let (mut app, ctx) = app_on(&d);
        let listed = |a: &crate::App| !a.list.files().is_empty();
        crate::support::test_support::wait_until(&mut app, &ctx, listed);
        // The file system is looked up in the background.
        let answered = |app: &mut crate::App| {
            (0..250).any(|_| {
                app.dialogs.receive_fat_file_system_type();
                let done = app.dialogs.fat_file_system_answer.is_none();
                if !done {
                    std::thread::sleep(Duration::from_millis(20));
                }
                done
            })
        };
        test_mount(&d, Some("ext4"));
        let asked = app.ask_about_targets().unwrap();
        app.ask_rename_many(asked);
        assert!(answered(&mut app));
        assert_eq!(app.dialogs.fat_file_system_type, None);
        test_mount(&d, Some("vfat"));
        let asked = app.ask_about_targets().unwrap();
        app.ask_rename_many(asked);
        assert!(answered(&mut app));
        test_mount(&d, None);
        let fat = app.dialogs.fat_file_system_type.as_deref();
        assert_eq!(fat, Some("vfat"));
        let told = super::fat_warning(OsStr::new("12:30_001.png"), fat).unwrap_or_default();
        assert!(told.contains("vfat"), "{told}");
        assert_eq!(super::fat_warning(OsStr::new("a_001.png"), fat), None);
        assert_eq!(super::fat_warning(OsStr::new("12:30_001.png"), None), None);
    }

    /// Nor does the repeat of an Enter held down since then.
    #[test]
    fn an_enter_as_the_trash_refused_question_opens_does_not_delete() {
        let dir = temp_dir();
        let (mut app, ctx) = app_on(&dir);
        // Only whether the dialog answers is tested here: what it then deletes is file_ops.rs's
        // `asks_to_delete_for_good_what_the_trash_refused_on_a_network_mount`.
        let none = file_io::PickedFiles::new(Vec::new());
        let a = crate::model::list::FileId::in_a_test("a.png", None);
        let asked = super::Asked::new(0, vec![a], None, none);
        app.dialogs
            .confirm_delete_instead(asked, "fuse.rclone".into());
        // Each key is (pressed, repeat). egui takes a press of a key that is down as a repeat.
        let enter_at = |app: &mut crate::App, time: f64, keys: &[(bool, bool)]| {
            let key = |&(pressed, repeat)| egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed,
                repeat,
                modifiers: Default::default(),
            };
            let input = egui::RawInput {
                time: Some(time),
                events: keys.iter().map(key).collect(),
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| app.confirm_delete_dialog(ui.ctx()));
        };
        enter_at(&mut app, 10.0, &[(true, false)]);
        assert!(app.dialogs.question.is_some(), "the first Enter answered");
        enter_at(&mut app, 10.0 + super::ENTER_IGNORED_FOR, &[(true, true)]);
        assert!(
            app.dialogs.question.is_some(),
            "a held Enter's repeat answered"
        );
        // The Enter is let go and pressed again.
        enter_at(
            &mut app,
            10.6 + super::ENTER_IGNORED_FOR,
            &[(false, false), (true, false)],
        );
        assert!(
            app.dialogs.question.is_none(),
            "a later Enter did not answer"
        );
    }

    /// Risk: the dialog also reads the Enter from the whole input, and deletes the file for good.
    #[test]
    fn enter_on_a_focused_cancel_deletes_nothing() {
        let dir = temp_dir();
        save_images(&dir, 2, &["a.png"]);
        let (mut app, ctx) = app_on(&dir);
        let listed = |a: &crate::App| !a.list.files().is_empty();
        crate::support::test_support::wait_until(&mut app, &ctx, listed);
        // Each key is pressed and let go in one frame. None is a frame without a key.
        let press = |app: &mut crate::App, key: Option<egui::Key>| {
            let event = |key, pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Default::default(),
            };
            let input = egui::RawInput {
                events: key.map_or(vec![], |k| vec![event(k, true), event(k, false)]),
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                app.confirm_delete_dialog(ui.ctx());
                app.note_focus(ui.ctx());
            });
        };
        let done = |a: &crate::App| !a.working_besides_image();
        app.run(&ctx, actions::Action::DeletePermanently);
        // The dialog is drawn once, then Tab moves to "Delete" and to "Cancel".
        for key in [
            None,
            Some(egui::Key::Tab),
            Some(egui::Key::Tab),
            Some(egui::Key::Enter),
        ] {
            press(&mut app, key);
        }
        assert!(app.dialogs.question.is_none(), "Cancel did not answer");
        crate::support::test_support::wait_until(&mut app, &ctx, done);
        assert!(
            dir.join("a.png").exists(),
            "Enter on Cancel deleted the file"
        );
        // The focus goes with the button once the dialog is no longer drawn.
        press(&mut app, None);
        press(&mut app, None);
        app.run(&ctx, actions::Action::DeletePermanently);
        press(&mut app, Some(egui::Key::Enter));
        crate::support::test_support::wait_until(&mut app, &ctx, done);
        assert!(
            !dir.join("a.png").exists(),
            "Enter with no focus did not delete"
        );
    }

    /// Risk: the window under it (Check Images, a crop, the pan view) closes too.
    #[test]
    fn esc_in_a_text_field_only_leaves_it() {
        let dir = temp_dir();
        let (app, ctx) = app_on(&dir);
        let field = egui::Id::unique("a text field");
        let esc = |focus: bool| {
            let event = |pressed| egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Default::default(),
            };
            let input = egui::RawInput {
                events: vec![event(true), event(false)],
                ..Default::default()
            };
            let mut answered = false;
            let _ = ctx.run_ui(input, |ui| {
                answered = app.answers(ui.ctx(), egui::Key::Escape);
                if focus {
                    ui.memory_mut(|m| m.request_focus(field));
                }
                app.note_focus(ui.ctx());
            });
            answered
        };
        esc(true);
        assert!(!esc(false), "Esc that left a text field answered");
        assert!(esc(false), "Esc with nothing focused did not answer");
    }

    /// It stays for the user's own shortcut.
    #[test]
    fn enter_with_ctrl_or_alt_is_no_answer() {
        let dir = temp_dir();
        let (app, ctx) = app_on(&dir);
        let enter = |modifiers: egui::Modifiers| {
            let event = |pressed| egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            };
            let input = egui::RawInput {
                events: vec![event(true), event(false)],
                ..Default::default()
            };
            let mut answered = false;
            let _ = ctx.run_ui(input, |ui| {
                answered = app.answers(ui.ctx(), egui::Key::Enter);
                app.note_focus(ui.ctx());
            });
            answered
        };
        assert!(!enter(egui::Modifiers::CTRL), "Ctrl+Enter answered");
        assert!(!enter(egui::Modifiers::ALT), "Alt+Enter answered");
        assert!(enter(egui::Modifiers::SHIFT), "Shift+Enter did not answer");
        assert!(enter(egui::Modifiers::NONE), "Enter did not answer");
    }

    /// Risk: a file whose name has bytes that are not UTF-8, or a space at its end, is renamed to
    /// the name shown.
    #[test]
    fn an_unchanged_name_renames_nothing() {
        use std::os::unix::ffi::OsStrExt;
        let dir = temp_dir();
        let latin1 = std::ffi::OsStr::from_bytes(b"caf\xe9.png");
        let answer_unchanged = |app: &mut crate::App| {
            let Some(super::Question::Text(question)) = app.dialogs.question.take() else {
                panic!("no name is asked for");
            };
            app.take_prompt_answer(&app.ctx.clone(), question);
        };
        for name in [latin1, " holiday.png".as_ref()] {
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("trip ")).unwrap();
            save_images(&dir, 2, &["a.png"]);
            fs::rename(dir.join("a.png"), dir.join(name)).unwrap();
            let (mut app, ctx) = app_on(&dir);
            let listed = |a: &crate::App| !a.list.files().is_empty();
            crate::support::test_support::wait_until(&mut app, &ctx, listed);
            app.run(&ctx, actions::Action::Rename);
            app.dialogs.ask_rename_folder(&dir.join("trip "));
            answer_unchanged(&mut app);
            let done = |a: &crate::App| !a.working_besides_image();
            crate::support::test_support::wait_until(&mut app, &ctx, done);
            assert!(dir.join("trip ").is_dir(), "the folder was renamed");
            app.run(&ctx, actions::Action::Rename);
            answer_unchanged(&mut app);
            crate::support::test_support::wait_until(&mut app, &ctx, done);
            assert!(dir.join(name).is_file(), "{name:?} was renamed");
        }
    }

    /// Through set_selection, so that what follows a selection happens too.
    #[test]
    fn new_collection_selects_what_it_asked_about() {
        let dir = temp_dir();
        let (mut app, ctx) = app_on(&dir);
        app.list
            .set_files(["a.png", "b.png", "c.png"].map(Into::into).to_vec());
        app.list.select([0, 1].into());
        app.run(&ctx, actions::Action::NewCollection);
        app.list.set_range_end(Some(2));
        // A name of its own, so a run never finds the collection of the run before.
        let name = format!("trip-{}", process::id());
        app.act_on_prompt_answer(&ctx, super::Prompt::NewCollection, &name);
        assert_eq!(
            app.list.selected().iter().copied().collect::<Vec<_>>(),
            [0, 1]
        );
        assert_eq!(app.list.range_end(), None);
        // When a search hid one of the files meanwhile, the answer makes nothing, and says so, as
        // it would act on the files left or on the shown image instead.
        app.run(&ctx, actions::Action::NewCollection);
        app.list.set_matches(Some(vec![1, 2]));
        let other = format!("{name}-hidden");
        app.notice.clear();
        app.act_on_prompt_answer(&ctx, super::Prompt::NewCollection, &other);
        let hides = lang::tr("The search hides files this would act on: clear it first");
        assert_eq!(app.notice.text(), Some(hides.as_str()));
        assert_eq!(app.list.selected_with_hidden(), [0, 1].into());
        let dir_of = collections::collections_dir().unwrap();
        assert!(!dir_of.join(format!("{other}.gqv")).exists());
        app.list.set_matches(None);
        // Written in the background, and removed once it is.
        let file = collections::collections_dir()
            .unwrap()
            .join(format!("{name}.gqv"));
        let written = |a: &crate::App| !a.working_besides_image();
        crate::support::test_support::wait_until(&mut app, &ctx, written);
        // A name taken already is told too, though it is looked up in the background.
        app.run(&ctx, actions::Action::NewCollection);
        app.act_on_prompt_answer(&ctx, super::Prompt::NewCollection, &name);
        crate::support::test_support::wait_until(&mut app, &ctx, written);
        let taken = crate::tf!(
            "There is a collection called \"{name}\" already",
            name = crate::support::format::escaped_name(&name)
        );
        assert_eq!(app.notice.text(), Some(taken.as_str()));
        fs::remove_file(&file).unwrap();
    }

    /// Also after the selection changed while it was open.
    #[test]
    fn the_delete_dialog_names_the_files_it_asked_about() {
        let dir = temp_dir();
        let (mut app, ctx) = app_on(&dir);
        app.list
            .set_files(["a.png", "b.png", "c.png"].map(Into::into).to_vec());
        app.list.select([0].into());
        app.config.confirm_trash = true;
        app.request_delete(&ctx, file_ops::Removal::Trash);
        app.list.select([1, 2].into());
        assert_eq!(
            app.delete_dialog_subject(app.dialogs.asked_files()),
            "\"a.png\""
        );
        assert_eq!(
            app.asked_targets().map(|(found, _)| found.to_vec()),
            Some(vec![0])
        );
    }

    /// Also in a collection, whose folder is not the image's.
    #[test]
    fn a_frame_is_saved_beside_its_image() {
        let d = temp_dir();
        let images = d.join("images");
        fs::create_dir_all(&images).unwrap();
        let image = images.join("a.png");
        image::RgbImage::new(4, 4).save(&image).unwrap();
        let list = d.join("trip.gqv");
        let entry = format!("#GQview collection\n\"{}\"\n#end\n", image.display());
        fs::write(&list, entry).unwrap();
        let (mut app, ctx) = app_on(&d);
        open_now(&mut app, &ctx, list);
        let how = app.shown_copy();
        let start = app.dialog_start(&super::Pick::SaveFrame(image.clone(), 2, how));
        assert_eq!(start, images.join("a-frame-3.png"));
    }

    /// Draws one frame with `key` pressed and let go in it, and `draw` for the windows the test
    /// needs. Returns the action the keys ran.
    fn frame(
        app: &mut crate::App,
        ctx: &egui::Context,
        key: Option<egui::Key>,
        mut draw: impl FnMut(&mut crate::App, &egui::Context),
    ) -> Option<actions::Action> {
        let event = |key, pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Default::default(),
        };
        let input = egui::RawInput {
            events: key.map_or(vec![], |k| vec![event(k, true), event(k, false)]),
            ..Default::default()
        };
        let mut action = None;
        let _ = ctx.run_ui(input, |ui| {
            action = app.read_keys(ui.ctx());
            draw(app, ui.ctx());
            app.note_focus(ui.ctx());
        });
        action
    }

    /// egui lets a widget gone keep the focus to the end of a frame.
    #[test]
    fn a_key_after_the_focused_widget_is_gone_runs() {
        use actions::Action;
        let dir = temp_dir();
        let (mut app, ctx) = app_on(&dir);
        let field = egui::Id::unique("a field that is drawn once");
        frame(&mut app, &ctx, None, |_, ctx| {
            ctx.memory_mut(|m| m.request_focus(field))
        });
        frame(&mut app, &ctx, None, |_, _| {});
        let key = Some(egui::Key::ArrowRight);
        assert_eq!(
            frame(&mut app, &ctx, key, |_, _| {}),
            Some(Action::Next),
            "the key after the focused widget was gone did nothing"
        );
    }

    /// Risk: the prompt gives its field the focus again in the frame it closes in, and the field
    /// takes the next key.
    #[test]
    fn the_key_after_esc_closed_a_prompt_runs() {
        use actions::Action;
        let dir = temp_dir();
        save_images(&dir, 2, &["a.png"]);
        let (mut app, ctx) = app_on(&dir);
        let listed = |a: &crate::App| !a.list.files().is_empty();
        crate::support::test_support::wait_until(&mut app, &ctx, listed);
        app.run(&ctx, Action::Rename);
        let prompt = |app: &mut crate::App, ctx: &egui::Context| app.prompt_dialog(ctx);
        frame(&mut app, &ctx, None, prompt);
        assert_eq!(frame(&mut app, &ctx, Some(egui::Key::Escape), prompt), None);
        assert!(
            app.dialogs.question.is_none(),
            "Esc did not close the prompt"
        );
        let key = Some(egui::Key::ArrowRight);
        assert_eq!(
            frame(&mut app, &ctx, key, prompt),
            Some(Action::Next),
            "the key after Esc closed the prompt did nothing"
        );
    }

    /// Risk: a close does not wait for the theme.
    #[test]
    fn a_theme_not_saved_is_a_failed_write() {
        let dir = temp_dir();
        let (mut app, ctx) = app_on(&dir);
        let name = format!("glimt-test-saved-theme-{}", process::id());
        let themes = crate::ui::theme::own_themes_dir().unwrap();
        fs::create_dir_all(&themes).unwrap();
        let file = themes.join(format!("{name}.theme"));
        fs::write(&file, "hand-edited").unwrap();
        let _ = file_io::take_saves_failed();
        app.save_theme(&ctx, &name);
        file_io::wait_for_queued_writes();
        let failed = file_io::take_saves_failed();
        assert!(
            failed.iter().any(|e| e.contains("exists already")),
            "{failed:?}"
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), "hand-edited");
        fs::remove_file(file).unwrap();
    }

    #[test]
    fn leaving_names_another_window_put_right_says_nothing_was_changed() {
        let dir = temp_dir();
        let (app, _ctx) = crate::support::test_support::app_on(&dir);
        // The plan is gone: another window took it.
        let moves = vec![(dir.join("a.jpg"), dir.join("b.jpg"))];
        let plan = crate::files::job_log::JobLogPath::in_a_test(&dir.join("plan-gone"));
        let plans = vec![crate::files::journal::CutShort::in_a_test(
            &plan,
            &moves,
            Some(1),
        )];
        let told = super::leave_names_as_they_are(
            (plans, String::new()),
            &Default::default(),
            &app.file_operations.report_sender(),
        );
        let Some(super::Told::Notice(text)) = told else {
            panic!("{told:?}")
        };
        assert!(text.contains("Nothing was changed here"), "{text}");
    }

    /// The plan is named by its own path and read at the end without its lock, because a child that
    /// another test's thread starts holds a copy of each open file, and with it its lock, until it
    /// runs its program.
    #[test]
    fn leaving_names_of_a_plan_open_elsewhere_is_told_as_not_done() {
        use crate::files::job_log::{LogRead, Record, read_job_log_without_lock};
        use crate::files::journal;
        let dir = temp_dir();
        let plans = dir.join("plans");
        fs::create_dir_all(&dir).unwrap();
        let (app, _ctx) = crate::support::test_support::app_on(&dir);
        fs::write(dir.join("a.jpg"), "a").unwrap();
        let moves = vec![(dir.join("a.jpg"), dir.join("b.jpg"))];
        let started = journal::start_journal(&plans, &moves).unwrap();
        let plan = started.path().clone();
        started.keep_on_disk();
        let held = vec![journal::CutShort::in_a_test(&plan, &moves, Some(0))];
        let other = fs::File::open(&plan).unwrap();
        other.lock().unwrap();
        let told = super::leave_names_as_they_are(
            (held, String::new()),
            &Default::default(),
            &app.file_operations.report_sender(),
        );
        drop(other);
        let Some(super::Told::FailedWrite(failure)) = told else {
            panic!("{told:?}")
        };
        let text = failure.text();
        assert!(text.contains("another window has them open"), "{text}");
        // The plan stays, still the plan of the one rename.
        let Ok(LogRead::Log { job, records, .. }) = read_job_log_without_lock(&plan) else {
            panic!("the plan did not stay")
        };
        let steps = (records.iter())
            .filter(|record| matches!(record, Record::Step { .. }))
            .count();
        assert_eq!((job, steps), ("rename", 1));
    }

    /// Risk: a Leave on a card not mounted leaves the plan neither asked about nor held for the
    /// rest of the session, and another rename takes its photos' names.
    #[test]
    fn leaving_names_whose_stick_is_not_mounted_asks_again() {
        use crate::files::journal;
        use crate::support::test_support::wait_until;
        let dir = temp_dir();
        let (stick, plans) = (dir.join("stick"), dir.join("plans"));
        fs::create_dir_all(&stick).unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        fs::write(stick.join("a.jpg"), "a").unwrap();
        let moves = vec![(stick.join("a.jpg"), stick.join("c.jpg"))];
        let mut plan = journal::start_journal(&plans, &moves).unwrap();
        journal::rename_step(file_io::Checked::in_a_test(&moves[0].0), &moves[0].1)
            .done_in_a_test()
            .in_a_test();
        plan.count_rename_done().unwrap();
        let path = plan.path().clone();
        plan.keep_on_disk();
        // Its folder on another device, as an empty mount point is.
        journal::ON_ANOTHER_DEVICE.with_borrow_mut(|folders| folders.push(stick.clone()));
        let told = super::leave_names_as_they_are(
            (
                vec![journal::CutShort::in_a_test(&path, &moves, Some(1))],
                "the list".into(),
            ),
            &Default::default(),
            &app.file_operations.report_sender(),
        );
        journal::ON_ANOTHER_DEVICE.with_borrow_mut(Vec::clear);
        let Some(super::Told::FailedWrite(failure)) = told else {
            panic!("{told:?}")
        };
        assert!(
            failure.text().contains("asked about again."),
            "{}",
            failure.text()
        );
        let asked = |app: &crate::App| !app.file_operations.cut_short().is_empty();
        wait_until(&mut app, &ctx, asked);
        assert_eq!(app.file_operations.cut_short()[0].path(), &path);
        let list = app.file_operations.names_left().map(|(list, _)| list);
        assert_eq!(list, Some("the list"));
        assert_eq!(journal::cut_short_plans(&plans).len(), 1);
    }

    /// Risk: a Leave that asks one plan again drops the failure of another plan it could not open,
    /// or of all but the last of two such plans, which then wait for the next start untold.
    #[test]
    fn leaving_names_tells_a_plan_held_elsewhere_beside_one_asked_again() {
        use crate::files::journal;
        let dir = temp_dir();
        let (stick, plans) = (dir.join("stick"), dir.join("plans"));
        fs::create_dir_all(&stick).unwrap();
        let (app, _ctx) = crate::support::test_support::app_on(&dir);
        // A plan that another window has open.
        fs::write(dir.join("a.jpg"), "a").unwrap();
        let held_moves = vec![(dir.join("a.jpg"), dir.join("b.jpg"))];
        let started = journal::start_journal(&plans, &held_moves).unwrap();
        let held = started.path().clone();
        started.keep_on_disk();
        // A second one, of another photo.
        fs::write(dir.join("e.jpg"), "e").unwrap();
        let held_moves_2 = vec![(dir.join("e.jpg"), dir.join("f.jpg"))];
        let started = journal::start_journal(&plans, &held_moves_2).unwrap();
        let held_2 = started.path().clone();
        started.keep_on_disk();
        // A plan whose stick is not mounted.
        fs::write(stick.join("c.jpg"), "c").unwrap();
        let moves = vec![(stick.join("c.jpg"), stick.join("d.jpg"))];
        let mut plan = journal::start_journal(&plans, &moves).unwrap();
        journal::rename_step(file_io::Checked::in_a_test(&moves[0].0), &moves[0].1)
            .done_in_a_test()
            .in_a_test();
        plan.count_rename_done().unwrap();
        let path = plan.path().clone();
        plan.keep_on_disk();
        let other = fs::File::open(&held).unwrap();
        other.lock().unwrap();
        let other_2 = fs::File::open(&held_2).unwrap();
        other_2.lock().unwrap();
        journal::ON_ANOTHER_DEVICE.with_borrow_mut(|folders| folders.push(stick.clone()));
        let told = super::leave_names_as_they_are(
            (
                vec![
                    journal::CutShort::in_a_test(&path, &moves, Some(1)),
                    journal::CutShort::in_a_test(&held, &held_moves, Some(0)),
                    journal::CutShort::in_a_test(&held_2, &held_moves_2, Some(0)),
                ],
                "the list".into(),
            ),
            &Default::default(),
            &app.file_operations.report_sender(),
        );
        journal::ON_ANOTHER_DEVICE.with_borrow_mut(Vec::clear);
        drop((other, other_2));
        let Some(super::Told::Several(all)) = told else {
            panic!("{told:?}")
        };
        let texts: Vec<String> = (all.iter())
            .map(|told| match told {
                super::Told::FailedWrite(failure) => failure.text().to_string(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert!(texts[0].contains("asked about again."), "{texts:?}");
        assert_eq!(texts.len(), 3, "{texts:?}");
        assert!(
            (texts[1..].iter()).all(|t| t.contains("another window has them open")),
            "{texts:?}"
        );
    }
}
