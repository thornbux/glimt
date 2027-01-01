//! Everything the user can do from a menu or a key: the Action list with menu labels, Geeqie's
//! default keys (SHORTCUTS), and the user's own keys from Preferences.

use crate::features::duplicates::FindDuplicates;
#[cfg(feature = "marks")]
use crate::files::file_io::ListedFile;
use crate::files::file_ops::Removal;
use crate::images::colour::FILTERS;
use crate::images::decode::{catch_panic_as_error, color_image};
#[cfg(feature = "marks")]
use crate::metadata::marks;
use crate::model::selection::Targets;
use crate::support::choices::LAYOUTS;
#[cfg(feature = "marks")]
use crate::support::format::count;
use crate::support::format::{ShownText, thousands};
use crate::support::lang::tr;
use crate::support::threads::lock_even_if_poisoned;
use crate::support::threads::{self, Busy, Took, Unwaited};
use crate::ui::dialogs::{Pick, Prompt};
use crate::viewer::pan::PanView;
use crate::{
    features::remote, files::config, images::save, model::collections, new_window_program, tf,
    ui::help,
};
use eframe::egui;
use std::collections::HashSet;
use std::path::PathBuf;

const NONE: egui::Modifiers = egui::Modifiers::NONE;

const SHIFT: egui::Modifiers = egui::Modifiers::SHIFT;

pub const CTRL: egui::Modifiers = egui::Modifiers::COMMAND;

const ALT: egui::Modifiers = egui::Modifiers::ALT;

const CTRL_SHIFT: egui::Modifiers = egui::Modifiers {
    shift: true,
    ..egui::Modifiers::COMMAND
};

const NO_IMAGE: &str = "there is no image to act on";

/// When the search hides every selected file.
const HIDDEN_BY_SEARCH: &str = "the search hides the files it would act on";

/// For Save List As. A tree is listed in parts and a first listing shows nothing until it ends, so
/// a list saved then would hold only part of the images.
const STILL_LISTING: &str = "the folder is still being read";

/// The names that Glimt 0.106 and older wrote in keys=, each with the name it is read as now. The
/// next save writes the new name.
const OLD_ACTION_NAMES: [(&str, &str); 1] = [("ThumbnailGrid", "ImageAreaGrid")];

/// Geeqie's default shortcuts up to 3.1, except R (random order; Geeqie: refresh) and F5 (refresh).
/// DIFFERENCES in help.rs lists each key that Geeqie 3.2 changed. The first one for an action is
/// shown in the menu. egui ignores an extra Shift or Alt when matching, so those combinations come
/// before the plain key.
pub const SHORTCUTS: &[(Action, egui::Modifiers, egui::Key)] = {
    use Action::*;
    use egui::Key;
    &[
        (AutoRotate, ALT, Key::X),
        (SaveAs, CTRL_SHIFT, Key::S),
        (MoveEarlier, CTRL_SHIFT, Key::ArrowUp),
        (MoveLater, CTRL_SHIFT, Key::ArrowDown),
        (MoveFirst, CTRL_SHIFT, Key::Home),
        (MoveLast, CTRL_SHIFT, Key::End),
        (Rotate180, SHIFT, Key::R),
        (Mirror, SHIFT, Key::M),
        (Flip, SHIFT, Key::F),
        (NextFilter, SHIFT, Key::G),
        (RotateCw, NONE, Key::CloseBracket),
        (RotateCcw, NONE, Key::OpenBracket),
        (DeletePermanently, SHIFT, Key::Delete),
        // Only in a collection, where Delete takes the file out of it, as in Geeqie.
        (RemoveFromCollection, NONE, Key::Delete),
        (Delete, NONE, Key::Delete),
        (Delete, CTRL, Key::D),
        (NewFolder, CTRL, Key::F),
        (Rename, CTRL, Key::R),
        (Undo, CTRL, Key::Z),
        (CopyImage, CTRL_SHIFT, Key::C),
        (CopyTo, CTRL, Key::C),
        (MoveTo, CTRL, Key::M),
        (CloseWindow, CTRL, Key::W),
        (Quit, CTRL, Key::Q),
        (First, NONE, Key::Home),
        (PaneLeft, ALT, Key::ArrowLeft),
        (PaneRight, ALT, Key::ArrowRight),
        (PaneUp, ALT, Key::ArrowUp),
        (PaneDown, ALT, Key::ArrowDown),
        (Previous, NONE, Key::Backspace),
        (Previous, NONE, Key::PageUp),
        (Previous, NONE, Key::ArrowLeft),
        (Previous, NONE, Key::ArrowUp),
        (Next, NONE, Key::Space),
        (Next, NONE, Key::PageDown),
        (Next, NONE, Key::ArrowRight),
        (Next, NONE, Key::ArrowDown),
        (Last, NONE, Key::End),
        (SelectNone, CTRL_SHIFT, Key::A),
        (InvertSelection, CTRL_SHIFT, Key::I),
        (IconGrid, CTRL, Key::I),
        (SelectAll, CTRL, Key::A),
        (Preferences, CTRL, Key::O),
        (ZoomIn, NONE, Key::Equals),
        (ZoomIn, NONE, Key::Plus),
        (ZoomOut, NONE, Key::Minus),
        (Zoom1To1, NONE, Key::Z),
        (ZoomFit, NONE, Key::X),
        (FitWidth, NONE, Key::H),
        (FitHeight, NONE, Key::W),
        (FullScreen, NONE, Key::F),
        (FullScreen, NONE, Key::V),
        (FullScreen, NONE, Key::F11),
        (HideFileList, CTRL, Key::H),
        (Thumbnails, NONE, Key::T),
        (ImageAreaGrid, NONE, Key::G),
        (FullScreenInfo, NONE, Key::I),
        (Histogram, NONE, Key::K),
        (HistogramLog, NONE, Key::J),
        (Compare, NONE, Key::E),
        (OneImage, NONE, Key::Y),
        (AboveEachOther, NONE, Key::U),
        (NextLayout, NONE, Key::L),
        (Animate, NONE, Key::A),
        (NextPage, CTRL, Key::PageDown),
        (PreviousPage, CTRL, Key::PageUp),
        #[cfg(feature = "marks")]
        (Rate0, ALT, Key::Num0),
        #[cfg(feature = "marks")]
        (Rate1, ALT, Key::Num1),
        #[cfg(feature = "marks")]
        (Rate2, ALT, Key::Num2),
        #[cfg(feature = "marks")]
        (Rate3, ALT, Key::Num3),
        #[cfg(feature = "marks")]
        (Rate4, ALT, Key::Num4),
        #[cfg(feature = "marks")]
        (Rate5, ALT, Key::Num5),
        #[cfg(feature = "marks")]
        (SelectMark1, CTRL, Key::Num1),
        #[cfg(feature = "marks")]
        (SelectMark2, CTRL, Key::Num2),
        #[cfg(feature = "marks")]
        (SelectMark3, CTRL, Key::Num3),
        #[cfg(feature = "marks")]
        (SelectMark4, CTRL, Key::Num4),
        #[cfg(feature = "marks")]
        (SelectMark5, CTRL, Key::Num5),
        #[cfg(feature = "marks")]
        (SelectMark6, CTRL, Key::Num6),
        #[cfg(feature = "marks")]
        (Mark1, NONE, Key::Num1),
        #[cfg(feature = "marks")]
        (Mark2, NONE, Key::Num2),
        #[cfg(feature = "marks")]
        (Mark3, NONE, Key::Num3),
        #[cfg(feature = "marks")]
        (Mark4, NONE, Key::Num4),
        #[cfg(feature = "marks")]
        (Mark5, NONE, Key::Num5),
        #[cfg(feature = "marks")]
        (Mark6, NONE, Key::Num6),
        (InfoPanel, CTRL, Key::K),
        (ExifWindow, CTRL, Key::E),
        (FocusKeywords, ALT, Key::K),
        (PanView, CTRL, Key::J),
        (FolderTree, CTRL, Key::T),
        (Refresh, NONE, Key::F5),
        (SortManager, SHIFT, Key::S),
        (Slideshow, NONE, Key::S),
        (PauseSlideshow, NONE, Key::P),
        (RandomOrder, NONE, Key::R),
        (SlideshowFaster, CTRL, Key::Equals),
        (SlideshowSlower, CTRL, Key::Minus),
        (PlayVideo, NONE, Key::Enter),
        (LeaveFullScreen, NONE, Key::Escape),
        (LeaveFullScreen, NONE, Key::Q),
        (NewWindow, CTRL, Key::N),
        (Print, CTRL, Key::P),
        (Crop, SHIFT, Key::C),
        (NewCollection, NONE, Key::C),
        (OpenCollection, NONE, Key::O),
        (FindDuplicates, NONE, Key::D),
        (FocusSearch, NONE, Key::Slash),
        (Help, NONE, Key::F1),
    ]
};

/// In name order, also those without a default key. Kept whole by `all_lists_every_action`.
pub const ALL: &[Action] = &[
    Action::About,
    Action::AboveEachOther,
    Action::Animate,
    Action::AutoRotate,
    Action::Back,
    Action::BackUp,
    Action::CheckForUpdates,
    Action::CheckImages,
    Action::CheckSidecars,
    Action::CloseWindow,
    Action::Compare,
    Action::CopyFilesToClipboard,
    Action::CopyForSharing,
    Action::CopyImage,
    Action::CopyPath,
    Action::CopyPathUnquoted,
    Action::CopyTo,
    Action::Crop,
    Action::Delete,
    Action::DeletePermanently,
    Action::ExifWindow,
    Action::ExportFrames,
    Action::FindDuplicates,
    Action::First,
    Action::FitFill,
    Action::FitHeight,
    Action::FitWidth,
    Action::Flip,
    Action::FocusKeywords,
    Action::FocusSearch,
    Action::FolderTree,
    Action::Forward,
    Action::FullScreen,
    Action::FullScreenInfo,
    Action::GridNames,
    Action::Help,
    Action::HiddenFiles,
    Action::HideFileList,
    Action::Histogram,
    Action::HistogramLog,
    Action::HomeFolder,
    Action::IconGrid,
    Action::ImageAreaGrid,
    Action::ImportLightroom,
    Action::InfoPanel,
    Action::InvertSelection,
    Action::KeyboardMap,
    Action::Last,
    Action::LeaveFullScreen,
    #[cfg(feature = "marks")]
    Action::Mark1,
    #[cfg(feature = "marks")]
    Action::Mark2,
    #[cfg(feature = "marks")]
    Action::Mark3,
    #[cfg(feature = "marks")]
    Action::Mark4,
    #[cfg(feature = "marks")]
    Action::Mark5,
    #[cfg(feature = "marks")]
    Action::Mark6,
    Action::Mirror,
    Action::MoveEarlier,
    Action::MoveFirst,
    Action::MoveLast,
    Action::MoveLater,
    Action::MoveTo,
    Action::NewCollection,
    Action::NewFolder,
    Action::NewWindow,
    Action::Next,
    Action::NextFilter,
    Action::NextLayout,
    Action::NextPage,
    Action::OneImage,
    Action::OpenCollection,
    Action::OpenFile,
    Action::OpenFolder,
    Action::OpenFolders,
    Action::OpenRecursive,
    Action::OpenWith,
    Action::PanView,
    Action::PaneDown,
    Action::PaneLeft,
    Action::PaneRight,
    Action::PaneUp,
    Action::ParentFolder,
    Action::PathBar,
    Action::PauseSlideshow,
    Action::PlayVideo,
    Action::Preferences,
    Action::Previous,
    Action::PreviousPage,
    Action::Print,
    Action::Projector,
    Action::ProjectorPointer,
    Action::Quit,
    Action::RandomOrder,
    #[cfg(feature = "marks")]
    Action::Rate0,
    #[cfg(feature = "marks")]
    Action::Rate1,
    #[cfg(feature = "marks")]
    Action::Rate2,
    #[cfg(feature = "marks")]
    Action::Rate3,
    #[cfg(feature = "marks")]
    Action::Rate4,
    #[cfg(feature = "marks")]
    Action::Rate5,
    Action::Refresh,
    Action::RemoveFromCollection,
    Action::Rename,
    Action::RenameCollection,
    Action::Rotate180,
    Action::RotateCcw,
    Action::RotateCw,
    Action::SaveAs,
    Action::SaveFrame,
    Action::SaveListAs,
    Action::SaveOrientation,
    Action::SelectAll,
    #[cfg(feature = "marks")]
    Action::SelectMark1,
    #[cfg(feature = "marks")]
    Action::SelectMark2,
    #[cfg(feature = "marks")]
    Action::SelectMark3,
    #[cfg(feature = "marks")]
    Action::SelectMark4,
    #[cfg(feature = "marks")]
    Action::SelectMark5,
    #[cfg(feature = "marks")]
    Action::SelectMark6,
    Action::SelectNone,
    Action::SetWallpaper,
    Action::Shortcuts,
    Action::Slideshow,
    Action::SlideshowFaster,
    Action::SlideshowSlower,
    Action::SortManager,
    Action::StatusBar,
    Action::Subfolders,
    Action::Thumbnails,
    Action::Toolbar,
    Action::TrashCollection,
    Action::Undo,
    Action::WindowName,
    Action::WindowTitle,
    Action::Zoom1To1,
    Action::ZoomFit,
    Action::ZoomIn,
    Action::ZoomOut,
];

/// They replace the defaults of their actions.
static USER_KEYS: std::sync::RwLock<Vec<(Action, egui::Modifiers, egui::Key)>> =
    std::sync::RwLock::new(Vec::new());

/// The keys that select a range with Shift held, as "Selecting and file operations" in the help
/// says.
const RANGE_KEYS: [egui::Key; 8] = [
    egui::Key::ArrowLeft,
    egui::Key::ArrowRight,
    egui::Key::ArrowUp,
    egui::Key::ArrowDown,
    egui::Key::PageUp,
    egui::Key::PageDown,
    egui::Key::Home,
    egui::Key::End,
];

/// Showing and browsing, not changing files, settings or the window.
pub(crate) const KIOSK_ACTIONS: &[Action] = &[
    Action::Next,
    Action::Previous,
    Action::First,
    Action::Last,
    Action::Slideshow,
    Action::PauseSlideshow,
    Action::SlideshowFaster,
    Action::SlideshowSlower,
    Action::RandomOrder,
    Action::ZoomIn,
    Action::ZoomOut,
    Action::Zoom1To1,
    Action::ZoomFit,
    Action::FitWidth,
    Action::FitHeight,
    Action::FitFill,
    Action::FullScreenInfo,
    Action::Histogram,
    Action::HistogramLog,
    Action::Compare,
    Action::Animate,
    Action::OneImage,
    Action::AboveEachOther,
    Action::NextLayout,
    Action::PaneLeft,
    Action::PaneRight,
    Action::PaneUp,
    Action::PaneDown,
    Action::NextPage,
    Action::PreviousPage,
];

/// The actions a script may run with `glimt --remote run ACTION`. None of them changes a file, a
/// sidecar, a mark or star, or a collection, not even through a dialog or panel the user then
/// answers or clicks in, and none starts a program of the user's. So a program that reaches Glimt's
/// socket still cannot rewrite anything. The file list and the folder tree have menus that change
/// files, but the user can always open them, so a script that shows them opens no new way to a
/// change. `every_action_is_decided_for_scripts` makes each new action be put here or left out on
/// purpose.
pub(crate) const SCRIPT_ACTIONS: &[Action] = &[
    Action::About,
    Action::AboveEachOther,
    Action::Animate,
    Action::AutoRotate,
    Action::Back,
    Action::CheckImages,
    Action::CloseWindow,
    Action::Compare,
    Action::CopyFilesToClipboard,
    Action::CopyImage,
    Action::CopyPath,
    Action::CopyPathUnquoted,
    Action::ExifWindow,
    Action::First,
    Action::FitFill,
    Action::FitHeight,
    Action::FitWidth,
    Action::FocusSearch,
    Action::FolderTree,
    Action::Forward,
    Action::FullScreen,
    Action::FullScreenInfo,
    Action::GridNames,
    Action::Help,
    Action::HiddenFiles,
    Action::HideFileList,
    Action::Histogram,
    Action::HistogramLog,
    Action::HomeFolder,
    Action::IconGrid,
    Action::InvertSelection,
    Action::KeyboardMap,
    Action::Last,
    Action::LeaveFullScreen,
    Action::NewWindow,
    Action::Next,
    Action::NextFilter,
    Action::NextLayout,
    Action::NextPage,
    Action::OneImage,
    Action::OpenCollection,
    Action::OpenFile,
    Action::OpenFolder,
    Action::OpenFolders,
    Action::OpenRecursive,
    Action::PanView,
    Action::PaneDown,
    Action::PaneLeft,
    Action::PaneRight,
    Action::PaneUp,
    Action::ParentFolder,
    Action::PathBar,
    Action::PauseSlideshow,
    Action::Preferences,
    Action::Previous,
    Action::PreviousPage,
    Action::Projector,
    Action::ProjectorPointer,
    Action::Quit,
    Action::RandomOrder,
    Action::Refresh,
    Action::SelectAll,
    Action::SelectNone,
    Action::Shortcuts,
    Action::Slideshow,
    Action::SlideshowFaster,
    Action::SlideshowSlower,
    Action::StatusBar,
    Action::Subfolders,
    Action::ImageAreaGrid,
    Action::Thumbnails,
    Action::Toolbar,
    Action::WindowName,
    Action::WindowTitle,
    Action::Zoom1To1,
    Action::ZoomFit,
    Action::ZoomIn,
    Action::ZoomOut,
    #[cfg(feature = "marks")]
    Action::SelectMark1,
    #[cfg(feature = "marks")]
    Action::SelectMark2,
    #[cfg(feature = "marks")]
    Action::SelectMark3,
    #[cfg(feature = "marks")]
    Action::SelectMark4,
    #[cfg(feature = "marks")]
    Action::SelectMark5,
    #[cfg(feature = "marks")]
    Action::SelectMark6,
];

/// The variants' names are stored in the settings for the user's own keys (`{a:?}`) and taken by
/// `--remote run`. A variant renamed without a table of old names would lose the users' keys and
/// scripts for it (AGENTS.md).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    OpenFile,
    OpenFolder,
    OpenFolders,
    OpenRecursive,
    NewFolder,
    Rename,
    CopyTo,
    MoveTo,
    OpenWith,
    SetWallpaper,
    PlayVideo,
    Delete,
    DeletePermanently,
    Undo,
    CloseWindow,
    Quit,
    First,
    Previous,
    Next,
    Last,
    Back,
    Forward,
    HomeFolder,
    ParentFolder,
    SelectAll,
    SelectNone,
    InvertSelection,
    CopyPath,
    CopyPathUnquoted,
    CopyImage,
    CopyFilesToClipboard,
    Preferences,
    AutoRotate,
    NextFilter,
    RotateCw,
    RotateCcw,
    Rotate180,
    Mirror,
    Flip,
    SaveOrientation,
    Crop,
    SaveAs,
    ZoomIn,
    ZoomOut,
    Zoom1To1,
    ZoomFit,
    FitWidth,
    FitHeight,
    FitFill,
    FullScreen,
    HideFileList,
    FullScreenInfo,
    Histogram,
    HistogramLog,
    Compare,
    OneImage,
    AboveEachOther,
    NextLayout,
    PaneLeft,
    PaneRight,
    PaneUp,
    PaneDown,
    Animate,
    Subfolders,
    HiddenFiles,
    NewCollection,
    OpenCollection,
    ImportLightroom,
    RemoveFromCollection,
    RenameCollection,
    TrashCollection,
    MoveEarlier,
    MoveLater,
    MoveFirst,
    MoveLast,
    FindDuplicates,
    CheckImages,
    BackUp,
    FocusSearch,
    NextPage,
    PreviousPage,
    // Marks 1–6 (keys 1–6), selecting by mark (Ctrl+1–6), 0–5 stars (Alt+0–5).
    #[cfg(feature = "marks")]
    Mark1,
    #[cfg(feature = "marks")]
    Mark2,
    #[cfg(feature = "marks")]
    Mark3,
    #[cfg(feature = "marks")]
    Mark4,
    #[cfg(feature = "marks")]
    Mark5,
    #[cfg(feature = "marks")]
    Mark6,
    #[cfg(feature = "marks")]
    SelectMark1,
    #[cfg(feature = "marks")]
    SelectMark2,
    #[cfg(feature = "marks")]
    SelectMark3,
    #[cfg(feature = "marks")]
    SelectMark4,
    #[cfg(feature = "marks")]
    SelectMark5,
    #[cfg(feature = "marks")]
    SelectMark6,
    #[cfg(feature = "marks")]
    Rate0,
    #[cfg(feature = "marks")]
    Rate1,
    #[cfg(feature = "marks")]
    Rate2,
    #[cfg(feature = "marks")]
    Rate3,
    #[cfg(feature = "marks")]
    Rate4,
    #[cfg(feature = "marks")]
    Rate5,
    IconGrid,
    Toolbar,
    PathBar,
    Thumbnails,
    ImageAreaGrid,
    GridNames,
    InfoPanel,
    ExifWindow,
    FocusKeywords,
    SortManager,
    PanView,
    FolderTree,
    Refresh,
    Slideshow,
    PauseSlideshow,
    RandomOrder,
    SlideshowFaster,
    SlideshowSlower,
    LeaveFullScreen,
    NewWindow,
    WindowTitle,
    /// `--remote` reaches the window by its --name.
    WindowName,
    Projector,
    ProjectorPointer,
    Print,
    SaveFrame,
    ExportFrames,
    Help,
    Shortcuts,
    KeyboardMap,
    CheckForUpdates,
    CheckSidecars,
    About,
    CopyForSharing,
    /// The list as shown, as a plain list of images.
    SaveListAs,
    StatusBar,
}

impl Action {
    /// `name` is as in `keys=` and src/keys-1.0.txt. `None` when there is no such action or it is
    /// not in `SCRIPT_ACTIONS`.
    pub fn for_script(name: &str) -> Option<Action> {
        (SCRIPT_ACTIONS.iter())
            .find(|a| format!("{a:?}") == name)
            .copied()
    }

    /// PlayVideo needs the video feature, so without it Enter is not taken by an action that does
    /// nothing.
    pub fn is_in_build(self) -> bool {
        self != Action::PlayVideo || cfg!(feature = "video")
    }

    /// 'm' (toggle mark), 's' (select by mark) or 'r' (stars), and the number.
    #[cfg(feature = "marks")]
    fn mark(self) -> Option<(char, u8)> {
        use Action::*;
        let all = [
            Mark1,
            Mark2,
            Mark3,
            Mark4,
            Mark5,
            Mark6,
            SelectMark1,
            SelectMark2,
            SelectMark3,
            SelectMark4,
            SelectMark5,
            SelectMark6,
            Rate0,
            Rate1,
            Rate2,
            Rate3,
            Rate4,
            Rate5,
        ];
        let i = all.iter().position(|&a| a == self)? as u8;
        Some(match i {
            0..6 => ('m', i + 1),
            6..12 => ('s', i - 5),
            _ => ('r', i - 12),
        })
    }

    /// In menus and in the help window.
    pub fn label(self) -> ShownText {
        crate::support::lang::tr(self.english())
    }

    /// Preferences' search also looks for it.
    pub fn english(self) -> &'static str {
        use Action::*;
        match self {
            OpenFile => "Open File…",
            OpenFolder => "Open Folder…",
            OpenFolders => "Open Several Folders…",
            OpenRecursive => "Open Folder Recursive…",
            NewFolder => "New Folder…",
            Rename => "Rename…",
            CopyTo => "Copy…",
            MoveTo => "Move…",
            OpenWith => "Open With Default App",
            SetWallpaper => "Set as Wallpaper",
            PlayVideo => "Play Video",
            Delete => "Delete…",
            DeletePermanently => "Delete Permanently…",
            Undo => "Undo",
            CloseWindow => "Close Window",
            Quit => "Quit",
            First => "First Image",
            Previous => "Previous Image",
            Next => "Next Image",
            Last => "Last Image",
            Back => "Back",
            Forward => "Forward",
            HomeFolder => "Home",
            ParentFolder => "Up",
            SelectAll => "Select All",
            SelectNone => "Select None",
            InvertSelection => "Invert Selection",
            CopyPath => "Copy Path to Clipboard",
            CopyPathUnquoted => "Copy Path (Unquoted)",
            CopyImage => "Copy Image to Clipboard",
            CopyFilesToClipboard => "Copy Files to Clipboard",
            Preferences => "Preferences…",
            AutoRotate => "Auto Rotate Using EXIF",
            NextFilter => "Next Filter",
            RotateCw => "Rotate Clockwise",
            RotateCcw => "Rotate Counterclockwise",
            Rotate180 => "Rotate 180°",
            Mirror => "Mirror",
            Flip => "Flip",
            SaveOrientation => "Save Orientation to File",
            Crop => "Crop…",
            SaveAs => "Save As…",
            SaveListAs => "Save List As…",
            ZoomIn => "Zoom In",
            ZoomOut => "Zoom Out",
            Zoom1To1 => "Zoom 1:1",
            ZoomFit => "Zoom to Fit",
            FitWidth => "Fit the Width",
            FitHeight => "Fit the Height",
            FitFill => "Fill the View",
            FullScreen => "Full Screen",
            HideFileList => "Hide File List",
            FullScreenInfo => "Show Image Info in Full Screen",
            Histogram => "Histogram: Off, RGB, Brightness",
            HistogramLog => "Logarithmic Histogram",
            Compare => "Compare Side by Side",
            OneImage => "One Image",
            AboveEachOther => "Two Above Each Other",
            NextLayout => "Next Layout",
            PaneLeft => "Pane to the Left",
            PaneRight => "Pane to the Right",
            PaneUp => "Pane Above",
            PaneDown => "Pane Below",
            Animate => "Play Animations",
            Subfolders => "Include Subfolders This Session",
            HiddenFiles => "Show Hidden Files",
            NewCollection => "New Collection…",
            OpenCollection => "Open Collection…",
            ImportLightroom => "Import Lightroom Catalog…",
            RemoveFromCollection => "Remove from Collection",
            RenameCollection => "Rename Collection…",
            TrashCollection => "Move Collection to Trash",
            MoveEarlier => "Move Earlier in Collection",
            MoveLater => "Move Later in Collection",
            MoveFirst => "Move to Start of Collection",
            MoveLast => "Move to End of Collection",
            FindDuplicates => "Find Duplicates…",
            CheckImages => "Check Images…",
            BackUp => "Back Up Glimt's Data…",
            FocusSearch => "Search File Names",
            NextPage => "Next Page",
            PreviousPage => "Previous Page",
            #[cfg(feature = "marks")]
            Mark1 => "Mark 1",
            #[cfg(feature = "marks")]
            Mark2 => "Mark 2",
            #[cfg(feature = "marks")]
            Mark3 => "Mark 3",
            #[cfg(feature = "marks")]
            Mark4 => "Mark 4",
            #[cfg(feature = "marks")]
            Mark5 => "Mark 5",
            #[cfg(feature = "marks")]
            Mark6 => "Mark 6",
            #[cfg(feature = "marks")]
            SelectMark1 => "Select Mark 1",
            #[cfg(feature = "marks")]
            SelectMark2 => "Select Mark 2",
            #[cfg(feature = "marks")]
            SelectMark3 => "Select Mark 3",
            #[cfg(feature = "marks")]
            SelectMark4 => "Select Mark 4",
            #[cfg(feature = "marks")]
            SelectMark5 => "Select Mark 5",
            #[cfg(feature = "marks")]
            SelectMark6 => "Select Mark 6",
            #[cfg(feature = "marks")]
            Rate0 => "No Stars",
            #[cfg(feature = "marks")]
            Rate1 => "★",
            #[cfg(feature = "marks")]
            Rate2 => "★★",
            #[cfg(feature = "marks")]
            Rate3 => "★★★",
            #[cfg(feature = "marks")]
            Rate4 => "★★★★",
            #[cfg(feature = "marks")]
            Rate5 => "★★★★★",
            IconGrid => "View Images as Icons",
            Toolbar => "Show Toolbar",
            StatusBar => "Show Status Bar",
            PathBar => "Show Folder Path",
            Thumbnails => "Show Thumbnails",
            ImageAreaGrid => "Thumbnails in Image Area",
            GridNames => "Show File Names Under Thumbnails",
            InfoPanel => "Show Info Panel",
            SortManager => "Show Sort Manager",
            ExifWindow => "EXIF Window",
            FocusKeywords => "Keywords and Comment",
            PanView => "Pan View",
            FolderTree => "Show Folder Tree",
            Refresh => "Refresh",
            Slideshow => "Start/Stop Slideshow",
            PauseSlideshow => "Pause Slideshow",
            RandomOrder => "Random Order",
            SlideshowFaster => "Faster",
            SlideshowSlower => "Slower",
            LeaveFullScreen => "Stop Slideshow, Leave Full Screen",
            NewWindow => "New Window",
            WindowTitle => "Set Window Title…",
            WindowName => "Set Window Name…",
            Projector => "Projector",
            ProjectorPointer => "Show the Pointer on the Projector",
            Print => "Print…",
            SaveFrame => "Save This Frame…",
            ExportFrames => "Export Frames…",
            Help => "Help Manual",
            Shortcuts => "Keyboard Shortcuts",
            KeyboardMap => "Keyboard Map",
            CheckForUpdates => "Check for Updates…",
            CheckSidecars => "Check Sidecars…",
            About => "About Glimt",
            CopyForSharing => "Copy for Sharing…",
        }
    }

    /// The Phosphor icon in the menus (theme::icon has the others).
    pub fn icon(self) -> &'static str {
        use Action::*;
        match self {
            OpenFile => "\u{e230}",                            // file
            OpenFolder => "\u{e256}",                          // folder-open
            OpenFolders | Subfolders => "\u{e260}",            // folders
            OpenRecursive | FolderTree => "\u{e67c}",          // tree-structure
            NewFolder => "\u{e258}",                           // folder-plus
            Rename | RenameCollection => "\u{e3b4}",           // pencil-simple
            WindowTitle | WindowName => "\u{e3b4}",            // pencil-simple
            CopyTo => "\u{e1ca}",                              // copy
            MoveTo | Forward | PaneRight => "\u{e06c}",        // arrow-right
            OpenWith => "\u{e5de}",                            // arrow-square-out
            SetWallpaper => "\u{e32e}",                        // monitor
            PlayVideo => "\u{e792}",                           // film-strip
            Delete | TrashCollection => "\u{e4a6}",            // trash
            DeletePermanently => "\u{e4f8}",                   // x-circle
            Undo => "\u{e08a}",                                // arrow-u-up-left
            CloseWindow => "\u{e4fa}",                         // x-square
            Quit => "\u{e3da}",                                // power
            First => "\u{e5a4}",                               // skip-back
            Previous => "\u{e138}",                            // caret-left
            Next => "\u{e13a}",                                // caret-right
            Last => "\u{e5a6}",                                // skip-forward
            Back | PaneLeft => "\u{e058}",                     // arrow-left
            HomeFolder => "\u{e2c2}",                          // house
            ParentFolder | PaneUp | MoveEarlier => "\u{e08e}", // arrow-up
            SelectAll => "\u{e746}",                           // selection-all
            SelectNone => "\u{e69e}",                          // selection-slash
            InvertSelection => "\u{e744}",                     // selection-inverse
            CopyPath => "\u{e198}",                            // clipboard-text
            CopyPathUnquoted => "\u{e196}",                    // clipboard
            CopyImage => "\u{e2cc}",                           // image-square
            CopyFilesToClipboard => "\u{e710}",                // files
            Preferences => "\u{e270}",                         // gear
            AutoRotate | Rotate180 | Refresh => "\u{e094}",    // arrows-clockwise
            NextFilter | NextLayout => "\u{e83c}",             // swap
            RotateCw => "\u{e036}",                            // arrow-clockwise
            RotateCcw => "\u{e038}",                           // arrow-counter-clockwise
            Mirror => "\u{ed6a}",                              // flip-horizontal
            Flip => "\u{ed6c}",                                // flip-vertical
            SaveOrientation => "\u{e248}",                     // floppy-disk
            Crop => "\u{e1d4}",                                // crop
            SaveAs | SaveListAs => "\u{e20a}",                 // download
            ZoomIn => "\u{e310}",                              // magnifying-glass-plus
            ZoomOut => "\u{e30e}",                             // magnifying-glass-minus
            Zoom1To1 => "\u{e626}",                            // frame-corners
            ZoomFit => "\u{e1d0}",                             // corners-out
            FitWidth => "\u{eb06}",                            // arrows-horizontal
            FitHeight => "\u{eb04}",                           // arrows-vertical
            FitFill => "\u{e0a2}",                             // arrows-out
            FullScreen => "\u{e0a6}",                          // arrows-out-simple
            HideFileList => "\u{ec24}",                        // sidebar-simple
            FullScreenInfo | GridNames => "\u{e1a8}",          // subtitles
            Histogram => "\u{e150}",                           // chart-bar
            HistogramLog => "\u{ebe4}",                        // function
            Compare => "\u{e546}",                             // columns
            OneImage => "\u{e45e}",                            // square
            AboveEachOther => "\u{e5a2}",                      // rows
            PaneDown | MoveLater => "\u{e03e}",                // arrow-down
            Animate => "\u{e3d2}",                             // play-circle
            HiddenFiles => "\u{e224}",                         // eye-slash
            NewCollection => "\u{edf6}",                       // stack-plus
            OpenCollection => "\u{e466}",                      // stack
            ImportLightroom | CheckForUpdates => "\u{e20c}",   // download-simple
            RemoveFromCollection => "\u{e32c}",                // minus-circle
            MoveFirst => "\u{e066}",                           // arrow-line-up
            MoveLast => "\u{e05c}",                            // arrow-line-down
            FindDuplicates => "\u{e2d2}",                      // intersect
            CheckImages => "\u{e184}",                         // check-circle
            CheckSidecars => "\u{eadc}",                       // list-checks
            BackUp => "\u{e00c}",                              // archive
            FocusSearch => "\u{e30c}",                         // magnifying-glass
            NextPage => "\u{e12a}",                            // caret-double-right
            PreviousPage => "\u{e128}",                        // caret-double-left
            #[cfg(feature = "marks")]
            Mark1 => "\u{e36a}", // number-circle-one
            #[cfg(feature = "marks")]
            Mark2 => "\u{e382}", // number-circle-two
            #[cfg(feature = "marks")]
            Mark3 => "\u{e37c}", // number-circle-three
            #[cfg(feature = "marks")]
            Mark4 => "\u{e35e}", // number-circle-four
            #[cfg(feature = "marks")]
            Mark5 => "\u{e358}", // number-circle-five
            #[cfg(feature = "marks")]
            Mark6 => "\u{e376}", // number-circle-six
            #[cfg(feature = "marks")]
            SelectMark1 => "\u{e36c}", // number-square-one
            #[cfg(feature = "marks")]
            SelectMark2 => "\u{e384}", // number-square-two
            #[cfg(feature = "marks")]
            SelectMark3 => "\u{e37e}", // number-square-three
            #[cfg(feature = "marks")]
            SelectMark4 => "\u{e360}", // number-square-four
            #[cfg(feature = "marks")]
            SelectMark5 => "\u{e35a}", // number-square-five
            #[cfg(feature = "marks")]
            SelectMark6 => "\u{e378}", // number-square-six
            #[cfg(feature = "marks")]
            Rate0 => "\u{e3de}", // prohibit
            #[cfg(feature = "marks")]
            Rate1 => "\u{e46a}", // star
            #[cfg(feature = "marks")]
            Rate2 => "\u{e46a}", // star
            #[cfg(feature = "marks")]
            Rate3 => "\u{e46a}", // star
            #[cfg(feature = "marks")]
            Rate4 => "\u{e46a}", // star
            #[cfg(feature = "marks")]
            Rate5 => "\u{e46a}", // star
            IconGrid => "\u{ec8c}",                            // grid-nine
            Toolbar => "\u{eca0}",                             // toolbox
            StatusBar => "\u{e5a2}",                           // rows
            PathBar => "\u{e89c}",                             // signpost
            Thumbnails => "\u{e836}",                          // images
            ImageAreaGrid => "\u{e464}",                       // squares-four
            InfoPanel | About => "\u{e2ce}",                   // info
            ExifWindow | SaveFrame => "\u{e10e}",              // camera
            FocusKeywords => "\u{e478}",                       // tag
            SortManager => "\u{e444}",                         // sort-ascending
            PanView => "\u{e7b4}",                             // calendar-dots
            Slideshow => "\u{e3d0}",                           // play
            PauseSlideshow => "\u{e39e}",                      // pause
            RandomOrder => "\u{e422}",                         // shuffle
            SlideshowFaster => "\u{e6a6}",                     // fast-forward
            SlideshowSlower => "\u{e6a8}",                     // rewind
            LeaveFullScreen => "\u{e4f6}",                     // x
            NewWindow => "\u{e0f6}",                           // browsers
            Projector => "\u{e658}",                           // projector-screen
            ProjectorPointer => "\u{e1dc}",                    // cursor
            Print => "\u{e3dc}",                               // printer
            ExportFrames | CopyForSharing => "\u{eaf0}",       // export
            Help => "\u{e0e6}",                                // book-open
            Shortcuts => "\u{e2d8}",                           // keyboard
            KeyboardMap => "\u{e31a}",                         // map-trifold
        }
    }

    /// A new action names its target here, and a menu about the selection offers only actions that
    /// act on it.
    fn target(self) -> Target {
        use Action::*;
        match self {
            Rename | CopyTo | MoveTo | Delete | DeletePermanently | CopyPath | CopyPathUnquoted
            | CopyFilesToClipboard | NewCollection | RemoveFromCollection | MoveEarlier
            | MoveLater | MoveFirst | MoveLast | Print | CopyForSharing | OpenWith => {
                Target::Selection
            }
            #[cfg(feature = "marks")]
            Mark1 | Mark2 | Mark3 | Mark4 | Mark5 | Mark6 | Rate0 | Rate1 | Rate2 | Rate3
            | Rate4 | Rate5 => Target::Selection,
            SetWallpaper | PlayVideo | CopyImage | RotateCw | RotateCcw | Rotate180 | Mirror
            | Flip | SaveOrientation | Crop | SaveAs | SaveFrame | ExportFrames => Target::Shown,
            OpenFile | OpenFolder | OpenFolders | OpenRecursive | NewFolder | Undo
            | CloseWindow | Quit | First | Previous | Next | Last | Back | Forward | HomeFolder
            | ParentFolder | SelectAll | SelectNone | InvertSelection | Preferences
            | AutoRotate | NextFilter | ZoomIn | ZoomOut | Zoom1To1 | ZoomFit | FitWidth
            | FitHeight | FitFill | FullScreen | HideFileList | FullScreenInfo | Histogram
            | HistogramLog | Compare | OneImage | AboveEachOther | NextLayout | PaneLeft
            | PaneRight | PaneUp | PaneDown | Animate | Subfolders | HiddenFiles
            | OpenCollection | ImportLightroom | SaveListAs | RenameCollection
            | TrashCollection | FindDuplicates | CheckImages | BackUp | FocusSearch | NextPage
            | PreviousPage | IconGrid | Toolbar | StatusBar | PathBar | Thumbnails
            | ImageAreaGrid | GridNames | InfoPanel | ExifWindow | FocusKeywords | SortManager
            | PanView | FolderTree | Refresh | Slideshow | PauseSlideshow | RandomOrder
            | SlideshowFaster | SlideshowSlower | LeaveFullScreen | NewWindow | WindowTitle
            | WindowName | Projector | ProjectorPointer | Help | Shortcuts | KeyboardMap
            | About | CheckForUpdates | CheckSidecars => Target::NoFile,
            #[cfg(feature = "marks")]
            SelectMark1 | SelectMark2 | SelectMark3 | SelectMark4 | SelectMark5 | SelectMark6 => {
                Target::NoFile
            }
        }
    }
}

/// It decides which actions a menu about the selection may offer, and which actions do nothing in
/// an empty list.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Target {
    /// The shown image when none is selected (`App::targets`).
    Selection,
    /// Even while other files are selected.
    Shown,
    /// The view, the window, the settings, the selection itself, or something to open.
    NoFile,
}

type Shortcut = (Action, egui::Modifiers, egui::Key);

/// "Next=Ctrl+N;ZoomIn=Plus", by action and egui's key names. The second field holds the items this
/// build cannot use, such as the marks' in a build without them or an action's of a newer version.
/// They are written back unchanged, so saving the keys here does not take them from the build that
/// knows them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Keys(pub Vec<(Action, egui::Modifiers, egui::Key)>, Vec<String>);

impl Keys {
    /// The items that no build of Glimt can use either, such as "Next=ctrl+N". `--check-config`
    /// tells them.
    pub fn unusable_items(&self) -> Vec<&str> {
        // Every action of every build is in this file, also under an old name, on a line of its own
        // kind, so a key's name in the place of an action's is not found here.
        let names_of_1_0 = include_str!("../keys-1.0.txt");
        let is_action_of_1_0 =
            |name: &str| (names_of_1_0.lines()).any(|l| l.strip_prefix("action ") == Some(name));
        (self.1.iter().map(String::as_str))
            .filter(|item| {
                let (name, combo) = item.split_once('=').unwrap_or((item, ""));
                !is_action_of_1_0(name) || combo_of(combo).is_none()
            })
            .collect()
    }
}

impl std::str::FromStr for Keys {
    type Err = ();
    fn from_str(text: &str) -> Result<Self, ()> {
        let mut keys = Keys::default();
        for item in text.split(';').filter(|item| !item.is_empty()) {
            // An item this build cannot use is kept as it is for the build that wrote it.
            let (name, combo) = item.split_once('=').unwrap_or((item, ""));
            match (
                ALL.iter().find(|a| format!("{a:?}") == name),
                combo_of(combo),
            ) {
                (Some(&action), Some((m, k))) => keys.0.push((action, m, k)),
                _ => keys.1.push(item.to_owned()),
            }
        }
        Ok(keys)
    }
}

impl std::fmt::Display for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let items: Vec<String> = (self.0.iter())
            .map(|(a, m, k)| {
                let mut combo = String::new();
                for (on, name) in [(m.command, "Ctrl+"), (m.shift, "Shift+"), (m.alt, "Alt+")] {
                    if on {
                        combo += name;
                    }
                }
                format!("{a:?}={combo}{}", k.name())
            })
            .chain(self.1.iter().cloned())
            .collect();
        write!(f, "{}", items.join(";"))
    }
}

impl crate::App {
    /// What the question acts on must stay as it was when asked. Preferences and the other dialogs
    /// do not count, because a script would wait on them.
    pub(crate) fn asking_about_selection(&self) -> bool {
        self.dialogs.asks_about_files()
    }

    /// `ctx` is the main window or the projector. The keys belong to an open dialog. Every window
    /// reads its shortcuts here, so no window's keys get past one.
    pub(crate) fn shortcut_unless_dialog_open(&self, ctx: &egui::Context) -> Option<Action> {
        if self.dialog_open() {
            return None;
        }
        Self::shortcut(
            ctx,
            self.config.delete_key,
            self.folder.collection().is_some(),
        )
    }

    /// `delete_key` false: the Delete key does nothing (Ctrl+D still deletes), as in Geeqie.
    fn shortcut(ctx: &egui::Context, delete_key: bool, collection: bool) -> Option<Action> {
        ctx.input_mut(|i| {
            // egui-winit turns plain Ctrl+C and Ctrl+X, and the keyboard's own Copy and Cut keys,
            // into Copy and Cut events instead of key presses. With Shift or Alt held they come as
            // ordinary keys.
            let all = shortcuts();
            if let Some(key) = i.events.iter().find_map(clipboard_key) {
                i.events.retain(|e| clipboard_key(e).is_none());
                // The event means Ctrl+C or Ctrl+X even when no modifier is held, as it is for the
                // Copy key.
                return (all.iter())
                    .find(|s| same_keys(s, &(s.0, CTRL, key)))
                    .map(|s| s.0);
            }
            shortcuts_in_effect(delete_key, collection)
                .into_iter()
                .find(|&(_, mods, key)| i.consume_shortcut(&egui::KeyboardShortcut::new(mods, key)))
                .map(|s| s.0)
        })
    }

    /// `None` when `action` is done now. `run` and `--remote run` both ask here, so a script is
    /// told the reason the window has. The empty list is refused here, once, rather than by a guard
    /// in each arm, which a new action could leave out and then panic on
    /// `self.path(self.list.shown())` with no file.
    pub(crate) fn why_refused(&self, action: Action) -> Option<&'static str> {
        if !self.window.allows(action) {
            Some("a kiosk does not do this")
        } else if self.list.files().is_empty() && action.target() != Target::NoFile {
            Some(NO_IMAGE)
        } else if action.target() == Target::Selection && self.list.only_hidden_selected() {
            Some(HIDDEN_BY_SEARCH)
        } else if action == Action::SaveListAs && self.folder.is_listing() {
            Some(STILL_LISTING)
        } else {
            None
        }
    }

    pub(crate) fn run(&mut self, ctx: &egui::Context, action: Action) {
        // Without remote control (no $XDG_RUNTIME_DIR, the socket not made) --remote quit cannot
        // come to a kiosk, so Ctrl+Q is its way out then.
        if self.window.is_kiosk() && action == Action::Quit && !remote::listening() {
            self.window.let_kiosk_quit();
        }
        if let Some(why) = self.why_refused(action) {
            if why == NO_IMAGE && action == Action::NewCollection {
                self.notice
                    .give_error(tr("No images for a collection here"));
            } else if why == HIDDEN_BY_SEARCH {
                // `targets` tells the user so.
                let _ = self.targets();
            } else if why == STILL_LISTING {
                let text = tr("The folder is still being read: save the list when it is whole");
                self.notice.give_error(text);
            }
            return;
        }
        let fullscreen = ctx.input(|i| i.viewport().fullscreen).unwrap_or(false);
        match action {
            Action::OpenFile => self.pick(ctx, Pick::OpenFile),
            Action::OpenFolder => self.pick(ctx, Pick::OpenFolder),
            Action::OpenFolders => self.pick(ctx, Pick::Folders),
            Action::OpenRecursive => self.pick(ctx, Pick::Recursive),
            Action::NewCollection => {
                if let Some(asked) = self.ask_about_targets() {
                    self.dialogs
                        .ask_about(asked, Prompt::NewCollection, String::new());
                }
            }
            Action::OpenCollection => self.pick(ctx, Pick::Collection),
            // In the order the list shows it.
            Action::SaveListAs => {
                let paths = (self.shown_files().into_iter()).map(|i| self.path(i));
                self.pick(ctx, Pick::SaveList(paths.collect()));
            }
            Action::ImportLightroom => self.pick(ctx, Pick::Lightroom),
            Action::RemoveFromCollection if self.folder.collection().is_some() => {
                if let Some(targets) = self.targets() {
                    self.remove_from_collection(ctx, targets);
                }
            }
            Action::RemoveFromCollection => {}
            Action::RenameCollection | Action::TrashCollection if self.collection_is_list() => {
                self.notice
                    .give_error(tr("A plain list is not renamed or trashed by Glimt"));
            }
            Action::RenameCollection => {
                if let Some(file) = self.folder.collection().map(|f| f.to_path_buf()) {
                    self.dialogs.ask_rename_collection(&file);
                }
            }
            Action::TrashCollection => {
                if let Some(file) = self.folder.collection().map(|f| f.to_path_buf()) {
                    self.dialogs.ask_trash_collection(&file);
                }
            }
            Action::MoveEarlier | Action::MoveLater | Action::MoveFirst | Action::MoveLast => {
                if let Some(picked) = self.targets() {
                    let picked: HashSet<usize> = picked.iter().copied().collect();
                    let (n, shown) = (self.list.files().len(), self.shown_files());
                    let order = collections::moved(n, &shown, &picked, action);
                    self.move_in_collection(ctx, picked, order)
                }
            }
            Action::FindDuplicates => {
                self.find_duplicates.get_or_insert_with(FindDuplicates::new);
            }
            Action::CheckImages => drop(self.check_images.get_or_insert(None)),
            Action::CheckSidecars => drop(self.dialogs.check_sidecars().get_or_insert_default()),
            Action::BackUp => self.pick(ctx, Pick::BackUp),
            // A kiosk shows only the image.
            Action::FocusSearch if self.window.is_kiosk() => {}
            Action::FocusSearch => self.focus_search_field(ctx, fullscreen),
            Action::CopyTo | Action::MoveTo => {
                if let Some(targets) = self.targets() {
                    self.pick_copy_or_move(ctx, action, targets);
                }
            }
            Action::CopyForSharing => {
                if let Some(targets) = self.targets() {
                    self.start_copy_for_sharing(ctx, targets);
                }
            }
            // The default application; the Open With submenu lists the others.
            Action::OpenWith => {
                if let Some(targets) = self.targets() {
                    self.open_targets_in_default_app(targets);
                }
            }
            Action::SetWallpaper => self.set_wallpaper(),
            // Enter: videos play in a player (images have nothing to play).
            Action::PlayVideo => self.play_video(ctx),
            Action::Delete => {
                let removal = Removal::by_setting(self.config.delete_to_trash);
                self.request_delete(ctx, removal)
            }
            Action::DeletePermanently => self.request_delete(ctx, Removal::ForGood),
            Action::Undo => self.undo(ctx),
            Action::CloseWindow | Action::Quit => self.ask_to_close(ctx),
            Action::First | Action::Previous | Action::Next | Action::Last => {
                self.move_along(ctx, action)
            }
            Action::Back | Action::Forward => self.back_or_forward(ctx, action),
            Action::HomeFolder => {
                if let Some(home) = std::env::var_os("HOME") {
                    self.visit(ctx, home.into());
                }
            }
            Action::ParentFolder => {
                if let Some(parent) = self.folder.dir().parent() {
                    self.visit(ctx, parent.to_path_buf());
                }
            }
            // Select All and Invert act on the files the list shows: the matches while searching.
            Action::SelectAll => {
                self.set_selection(ctx, self.shown_files().into_iter().collect());
            }
            Action::SelectNone => {
                self.set_selection(ctx, Default::default());
            }
            Action::InvertSelection => {
                let shown = self.shown_files().into_iter();
                let inverted = shown
                    .filter(|i| !self.list.selected().contains(i))
                    .collect();
                self.set_selection(ctx, inverted);
            }
            Action::CopyPath | Action::CopyPathUnquoted => {
                if let Some(targets) = self.targets() {
                    self.copy_paths(ctx, action, targets);
                }
            }
            // Decoded at full size in the background; egui hands it to the clipboard.
            Action::CopyImage => self.copy_image(ctx),
            // As a list of files, which a file manager pastes as a copy.
            Action::CopyFilesToClipboard => {
                if let Some(targets) = self.targets() {
                    self.copy_files(ctx, targets);
                }
            }
            Action::Preferences if config::locked() => {
                self.notice
                    .give_error(tr("The settings are locked (--lock-settings)"));
            }
            Action::Preferences => self.preferences.show(),
            Action::Help => self.help = Some(help::Page::Manual),
            Action::Shortcuts => self.help = Some(help::Page::Shortcuts),
            Action::KeyboardMap => self.help = Some(help::Page::Keymap),
            Action::About => self.help = Some(help::Page::About),
            Action::CheckForUpdates => self.check_for_updates_now(ctx),
            Action::Thumbnails => self.set_thumbnails(!self.config.thumbnails),
            Action::GridNames => self.set_grid_names(!self.config.grid_names),
            Action::ImageAreaGrid => {
                // A part chosen for Crop is of the image, and Enter in the grid opens an image.
                self.viewing.stop_crop();
                self.panel.toggle_area_grid();
            }
            Action::SaveOrientation => {
                self.save_orientation(ctx);
            }
            Action::Crop => self.start_crop(),
            Action::SaveAs => self.start_save_as(ctx),
            Action::Subfolders => self.set_subfolders(ctx, !self.folder.subfolders_this_session()),
            Action::HiddenFiles => self.toggle_hidden_files(ctx),
            // An animation: stopped at the frame before or after the one shown, which A plays on.
            Action::NextPage | Action::PreviousPage if self.is_animated() => {
                self.step_frame(action)
            }
            Action::NextPage | Action::PreviousPage => self.step_page(action),
            Action::ExifWindow => self.info_panel.toggle_exif_window(),
            Action::FocusKeywords => {
                if !self.config.info_panel {
                    self.toggle_setting(Action::InfoPanel);
                }
                self.info_panel.focus_keywords();
            }
            Action::PanView => {
                self.pan_view = match self.pan_view {
                    Some(_) => None,
                    None => Some(PanView::default()),
                }
            }
            Action::OneImage => self.set_layout("1"),
            Action::AboveEachOther => self.set_layout("1x2"),
            // As a click on that pane: its image becomes the shown one, in the first pane.
            Action::PaneLeft | Action::PaneRight | Action::PaneUp | Action::PaneDown => {
                self.go_to_pane(ctx, action)
            }
            Action::NextLayout => {
                let at = LAYOUTS.iter().position(|l| l.0 == self.config.layout);
                let next = LAYOUTS[at.map_or(0, |k| (k + 1) % LAYOUTS.len())].0;
                self.set_layout(next);
            }
            Action::Compare => self.toggle_compare(),
            #[cfg(feature = "marks")]
            Action::Mark1
            | Action::Mark2
            | Action::Mark3
            | Action::Mark4
            | Action::Mark5
            | Action::Mark6
            | Action::SelectMark1
            | Action::SelectMark2
            | Action::SelectMark3
            | Action::SelectMark4
            | Action::SelectMark5
            | Action::SelectMark6
            | Action::Rate0
            | Action::Rate1
            | Action::Rate2
            | Action::Rate3
            | Action::Rate4
            | Action::Rate5 => self.apply_mark(ctx, action),
            Action::Histogram => {
                self.config.histogram = (self.config.histogram + 1) % 3;
                self.config.save();
            }
            Action::PathBar
            | Action::Toolbar
            | Action::StatusBar
            | Action::InfoPanel
            | Action::SortManager
            | Action::FullScreenInfo
            | Action::IconGrid
            | Action::FolderTree
            | Action::HistogramLog
            | Action::Animate => self.toggle_setting(action),
            // A collection, or several folders shown together, is no folder to make one in: it
            // would be made in /.
            Action::NewFolder
                if self.folder.collection().is_some() || !self.folder.folders().is_empty() =>
            {
                self.notice.give_error(tr(
                    "New Folder makes a folder in the folder shown: open one",
                ));
            }
            Action::NewFolder => {
                let dir = self.folder.dir().to_path_buf();
                self.dialogs.ask_new_folder(&dir);
            }
            Action::Print => {
                if let Some(targets) = self.targets() {
                    self.open_print(ctx, targets);
                }
            }
            Action::SaveFrame if self.frame_count() > 1 => {
                let k = self.shown_frame();
                let (path, how) = (self.path(self.list.shown()), self.shown_copy());
                self.pick(ctx, Pick::SaveFrame(path, k, how));
            }
            Action::ExportFrames if self.frame_count() > 1 => {
                let (path, how) = (self.path(self.list.shown()), self.shown_copy());
                self.pick(ctx, Pick::ExportFrames(path, how));
            }
            Action::SaveFrame | Action::ExportFrames => {}
            Action::Rename if self.list.selected().len() > 1 => {
                if let Some(asked) = self.ask_about_targets() {
                    self.ask_rename_many(asked);
                }
            }
            Action::Rename => {
                if let Some(targets) = self.targets() {
                    self.start_rename(ctx, targets);
                }
            }
            // A separate process: windows share nothing but the config file.
            Action::NewWindow => self.new_window(),
            Action::WindowTitle => {
                self.dialogs
                    .ask_window_title(self.window.title_template().to_owned());
            }
            Action::WindowName => {
                let name = crate::features::remote::given_name().unwrap_or_default();
                self.dialogs.ask_window_name(name);
            }
            Action::Projector => {
                self.window.toggle_projector();
            }
            Action::ProjectorPointer => {
                self.config.projector_pointer = !self.config.projector_pointer;
                self.config.save();
            }
            Action::AutoRotate => self.set_auto_rotate(!self.config.auto_rotate),
            Action::NextFilter => {
                self.set_view_filter((self.config.view_filter + 1) % FILTERS.len())
            }
            // Mirroring or flipping what is on screen after a turn: mirror the image first and turn
            // the other way (a flip is a mirror and half a turn).
            Action::RotateCw
            | Action::RotateCcw
            | Action::Rotate180
            | Action::Mirror
            | Action::Flip => self.turn(action),
            Action::ZoomIn => self.zoom_by(1.25),
            Action::ZoomOut => self.zoom_by(0.8),
            Action::Zoom1To1 => {
                self.zoom.one_to_one();
                self.zoom.glide();
            }
            // Modes that stay for the next images, as ImageGlass's; X goes back to the whole.
            Action::ZoomFit | Action::FitWidth | Action::FitHeight | Action::FitFill => {
                self.set_fit_mode(action)
            }
            Action::FullScreen => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fullscreen))
            }
            Action::HideFileList => self.panel.toggle_hidden(),
            Action::Refresh => self.refresh(ctx),
            Action::Slideshow if self.slideshow.is_running() => self.stop_slideshow(ctx),
            Action::Slideshow => self.start_slideshow(ctx),
            // Resuming gives the shown image the full delay again.
            Action::PauseSlideshow if self.slideshow.is_running() => {
                self.slideshow.toggle_pause();
                self.update_window_title(ctx);
            }
            Action::PauseSlideshow => {}
            Action::RandomOrder => self.set_random_order(ctx, !self.config.slideshow_random),
            Action::SlideshowFaster | Action::SlideshowSlower => self.change_delay(ctx, action),
            Action::LeaveFullScreen => self.escape(ctx, fullscreen),
        }
    }

    /// As this window holds the marks now.
    #[cfg(feature = "marks")]
    pub(crate) fn select_marked(&mut self, ctx: &egui::Context, n: u8) {
        let bit = 1 << (n - 1);
        let names = self.marked_names(|(bits, _)| bits & bit != 0);
        let picked = (self.shown_files().into_iter())
            .filter(|&i| names.contains(self.list.files()[i].as_os_str()))
            .collect();
        self.list.set_anchor(None);
        self.set_selection(ctx, picked);
    }

    #[cfg(feature = "marks")]
    pub(crate) fn apply_mark(&mut self, ctx: &egui::Context, action: Action) {
        let Some((kind, n)) = action.mark() else {
            return;
        };
        // What another window marked meanwhile counts too. The read runs in the writer's thread, so
        // the files are selected by the marks held now, and again when the read comes back with
        // other marks (`receive_marks`).
        self.marks.refresh();
        if kind == 's' {
            self.select_marked(ctx, n);
            if self.marks.is_reading() {
                self.list.note_selected_by_mark(n);
            }
            return;
        }
        if let Some(targets) = self.targets() {
            self.mark_files(ctx, targets, kind, n);
        }
    }

    /// `kind` 'm' sets mark `n` or takes it off; else `n` stars.
    #[cfg(feature = "marks")]
    fn mark_files(&mut self, ctx: &egui::Context, targets: Targets, kind: char, n: u8) {
        let mut files: Vec<ListedFile> = targets.iter().map(|&i| self.listed_file(i)).collect();
        let before = files.len();
        files.retain(|f| crate::files::config::fits_on_a_line(f.path()));
        if let Some(left_out) = crate::files::config::left_out_for_line_breaks(before - files.len())
        {
            self.notice.give_error(left_out);
        }
        let paths: Vec<PathBuf> = files.iter().map(|f| f.path().to_path_buf()).collect();
        if files.is_empty() || !self.are_free_of_jobs_cut_short(&paths) {
            return;
        }
        if kind == 'm' {
            self.marks.toggle(&files, n);
        } else {
            match n == 0 && self.config.read_xmp_stars {
                true => self.marks.take_stars_off(&files),
                false => self.marks.rate(&files, n),
            }
            // In the background: a thousand photos on a network share would hold the window.
            if self.config.write_xmp_stars {
                self.write_sidecars(
                    ctx,
                    tr("Writing stars"),
                    files.into_iter().map(|f| (f, ())).collect(),
                    move |path, _| marks::write_xmp(path, n),
                    |failed, job| match () {
                        _ if failed > 0 => Some(tf!(
                            "The stars could not be written to the XMP sidecar of {count}",
                            count = count(failed, "file")
                        )),
                        _ if job.was_stopped() => Some(job.stopped_text()),
                        _ => None,
                    },
                );
            }
        }
    }

    /// Another Glimt at this place.
    fn new_window(&mut self) {
        let exe = std::env::current_exe().map(|exe| {
            let var = std::env::var_os;
            new_window_program(exe, var("APPDIR"), var("APPIMAGE"))
        });
        // After an update (or a rebuild) Linux reports the running binary as "/path/glimt
        // (deleted)"; the new one is at the same path.
        #[allow(clippy::disallowed_methods)]
        // Glimt itself, in the sandbox where it runs, not on the host
        let started = exe.and_then(|exe| {
            let exe = exe.to_string_lossy();
            let exe = exe.strip_suffix(" (deleted)").unwrap_or(&exe);
            // Locked settings stay locked in the new window.
            (std::process::Command::new(exe))
                .args(config::locked().then_some("--lock-settings"))
                .arg(self.location())
                .spawn()
        });
        match started {
            // Reaped when it exits, so it does not linger as a zombie.
            #[allow(clippy::disallowed_methods)] // the new window, reaped in a thread of its own
            Ok(mut child) => drop(threads::spawn(
                Busy::NoPointer(Unwaited::EndsAProgram),
                move || child.wait(),
            )),
            Err(e) => self
                .notice
                .give_error(tf!("Could not open a new window: {e}", e)),
        }
    }

    /// Decoded in the background.
    fn copy_image(&mut self, ctx: &egui::Context) {
        let (path, how) = (self.path(self.list.shown()), self.shown_copy());
        let tx = self.notice_sender.clone();
        let (clip_tx, clip_rx) = crate::support::threads::answer_channel(&self.busy);
        self.file_operations.copy_image_from(clip_rx);
        threads::spawn_answering(clip_tx, ctx, move || {
            // A decoder that panics on a broken file is told, and no image comes.
            match catch_panic_as_error(|| save::shown_image(&path, &how)) {
                Ok(img) => Some(color_image(img)),
                Err(e) => {
                    let _ = tx.send_error(tf!("Could not copy the image: {e}", e));
                    None
                }
            }
        });
    }

    /// To the clipboard, as a file manager copies them. In the background, as each file is looked
    /// up on the disk.
    fn copy_files(&mut self, ctx: &egui::Context, targets: Targets) {
        let paths: Vec<PathBuf> = targets.iter().map(|&i| self.path(i)).collect();
        let (tx, rx) = threads::answer_channel(&self.busy);
        let copy = self.file_operations.copy_files_from(rx);
        threads::spawn_answering(tx, ctx, move || {
            // arboard leaves out a file that is gone. They are looked up before the copy waits for
            // its turn, so that arboard's own look finds most of them known.
            let gone = (paths.iter())
                .filter(|p| crate::files::file_io::is_surely_gone(p))
                .count();
            let set = copy.unless_outdated(|open| {
                if gone == paths.len() {
                    return Ok(());
                }
                let clipboard = match open.take() {
                    Some(clipboard) => clipboard,
                    None => arboard::Clipboard::new()?,
                };
                open.insert(clipboard).set().file_list(&paths)
            })?;
            Some((set, gone))
        });
    }

    pub(crate) fn receive_files_copied(&mut self) {
        let copied = match self.file_operations.take_files_copied() {
            Took::Answer((copied, _pointer)) => copied,
            Took::Gone => {
                return self.tell_background_stopped(tr("Copy Files to Clipboard"));
            }
            Took::Nothing => return,
        };
        let text = match copied {
            None | Some((Ok(()), 0)) => return,
            Some((Ok(()), 1)) => tr("1 is no longer there."),
            Some((Ok(()), n)) => tf!("{n} are no longer there.", n = thousands(n)),
            Some((Err(e), _)) => tf!("Could not copy to the clipboard: {e}", e),
        };
        self.notice.give_error(text);
    }

    /// The arrow keys move a zoomed image first.
    pub(crate) fn read_keys(&mut self, ctx: &egui::Context) -> Option<Action> {
        // Shortcuts go to the dialogs while one is open, and to the widget with the focus, also in
        // the frame Esc takes the focus from it.
        let typing = self.focus_held(ctx, |_| true);
        // Escape stops choosing a part to crop, and Enter saves it. Both are read before the
        // shortcuts could take them.
        if self.viewing.is_cropping() && !self.dialog_open() {
            if self.answers(ctx, egui::Key::Escape) {
                self.viewing.stop_crop();
            } else if self.answers(ctx, egui::Key::Enter) {
                self.save_crop(ctx);
            }
        }
        // Escape closes the pan view, and nothing else is done with it then.
        if self.pan_view.is_some() && !self.dialog_open() && self.answers(ctx, egui::Key::Escape) {
            self.pan_view = None;
        }
        // A check still running is stopped with its window.
        if self.check_images.is_some()
            && !self.dialog_open()
            && self.answers(ctx, egui::Key::Escape)
            && let Some(Some(check)) = self.check_images.take()
        {
            check.stop();
        }
        if self.dialogs.check_sidecars().is_some()
            && !self.dialog_open()
            && self.answers(ctx, egui::Key::Escape)
            && let Some(window) = self.dialogs.check_sidecars().take()
        {
            window.stop();
        }
        // The arrow keys move a zoomed image larger than the window, as in Geeqie; along a side
        // where it fits they still browse. Only an arrow pressed alone moves it, because
        // `consume_key` ignores an extra Shift or Alt, which belong to the selection and panes.
        if !self.dialog_open()
            && !typing
            && !self.zoom.is_fitted()
            && !self.panel.is_area_grid_shown()
        {
            let step = 100.0;
            let max = self.zoom.pan_room();
            ctx.input_mut(|i| {
                for (key, d) in [
                    (egui::Key::ArrowLeft, egui::vec2(step, 0.0)),
                    (egui::Key::ArrowRight, egui::vec2(-step, 0.0)),
                    (egui::Key::ArrowUp, egui::vec2(0.0, step)),
                    (egui::Key::ArrowDown, egui::vec2(0.0, -step)),
                ] {
                    let along = if d.x != 0.0 { max.x } else { max.y };
                    if along > 0.0
                        && i.modifiers.is_none()
                        && i.consume_key(egui::Modifiers::NONE, key)
                    {
                        self.zoom.pan_by(d);
                    }
                }
            });
        }
        // Enter in the grid shows the image there. It is read before PlayVideo takes the key.
        if self.panel.is_area_grid_shown()
            && !self.dialog_open()
            && self.answers(ctx, egui::Key::Enter)
        {
            self.panel.open_from_grid();
        }
        // Shift extends the selection only with the keys that the help names. egui matches a plain
        // key also with Shift held, so Shift+Space and Shift+Backspace run Next and Previous, and
        // they browse as Space and Backspace do.
        let extends =
            ctx.input(|i| i.modifiers.shift && RANGE_KEYS.iter().any(|&key| i.key_pressed(key)));
        self.panel.set_extends_selection(extends);
        // In the icon grid ↑ and ↓ move a row; read before the shortcut takes the key.
        let vertical =
            ctx.input(|i| i.key_pressed(egui::Key::ArrowUp) || i.key_pressed(egui::Key::ArrowDown));
        self.panel.set_row_step(vertical);
        (!typing)
            .then(|| self.shortcut_unless_dialog_open(ctx))
            .flatten()
    }

    /// Around the widget with the keyboard focus, over everything, as egui draws none in menus and
    /// on flat buttons. Text fields show their own, and the image area, which keeps the focus for a
    /// screen reader, shows none.
    /// Only the keyboard or a screen reader puts the focus elsewhere: egui gives it on a click only
    /// to a text field, and a press of the pointer takes it away. egui's `focused_via` cannot tell
    /// the keyboard from the rest, as its menus and a screen reader move the focus without a
    /// direction (`FocusDirection::None`).
    pub(crate) fn focus_ring(&self, ctx: &egui::Context) {
        let Some(id) = ctx.memory(|m| m.focused()) else {
            return;
        };
        if Some(id) == self.image_area_id || ctx.text_edit_focused() {
            return;
        }
        // Tab's focus goes at a click, also on the widget clicked, where egui keeps it: the keys
        // would go there, not to the shortcuts, with no ring to show it.
        if ctx.input(|i| i.pointer.any_pressed()) {
            ctx.memory_mut(|m| m.surrender_focus(id));
            return;
        }
        if let Some(widget) = ctx.read_response(id) {
            let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("focus ring"));
            let accent = ctx.global_style().visuals.selection.bg_fill;
            ctx.layer_painter(layer).rect_stroke(
                widget.rect.expand(1.0),
                4.0,
                egui::Stroke::new(2.0, accent),
                egui::StrokeKind::Outside,
            );
        }
    }
}

/// Each old action's name (`OLD_ACTION_NAMES`) as the name it has now, and every other item as it
/// is.
pub(crate) fn old_action_names_mapped(value: &str) -> String {
    let item = |item: &str| {
        let (name, combo) = item
            .split_once('=')
            .map_or((item, None), |(n, c)| (n, Some(c)));
        let name = (OLD_ACTION_NAMES.iter())
            .find(|(old, _)| *old == name)
            .map_or(name, |(_, new)| new);
        combo.map_or_else(|| name.to_owned(), |combo| format!("{name}={combo}"))
    };
    value.split(';').map(item).collect::<Vec<_>>().join(";")
}

/// At start and after each change in Preferences. The settings hold the keys, and `USER_KEYS` the
/// copy the key handling reads. Every change goes through here, so the copy cannot fall behind.
pub(crate) fn use_user_keys(keys: &Keys) {
    let mut in_effect = crate::support::threads::write_even_if_poisoned(&USER_KEYS);
    #[cfg(test)]
    crate::support::test_support::shared_setting_set(*in_effect != keys.0);
    in_effect.clone_from(&keys.0);
}

/// Not by `ctrl`: the defaults say Ctrl as `command` alone, where a key pressed (and an own key
/// read back) has both.
pub fn same_keys(a: &Shortcut, b: &Shortcut) -> bool {
    let (x, y) = (a.1, b.1);
    (x.command, x.shift, x.alt, a.2) == (y.command, y.shift, y.alt, b.2)
}

/// The user's own, and the defaults of the other actions. Those with more modifiers come first, as
/// egui ignores an extra Shift or Alt when matching. Made again only when the own keys change: it
/// is asked for many times in every frame.
pub fn shortcuts() -> std::sync::Arc<[Shortcut]> {
    type Made = Option<(Vec<Shortcut>, std::sync::Arc<[Shortcut]>)>;
    static MADE: std::sync::Mutex<Made> = std::sync::Mutex::new(None);
    let own = crate::support::threads::read_even_if_poisoned(&USER_KEYS).clone();
    let mut made = lock_even_if_poisoned(&MADE);
    if let Some((from, all)) = made.as_ref()
        && *from == own
    {
        return all.clone();
    }
    let all: std::sync::Arc<[Shortcut]> = shortcuts_with(&own).into();
    *made = Some((own, all.clone()));
    all
}

/// In the order `shortcuts` gives them. With `delete_key` off the Delete key does nothing, and
/// outside a `collection` Remove from Collection has no key. The keys read and the keys that Help
/// shows both come from here.
pub fn shortcuts_in_effect(delete_key: bool, collection: bool) -> Vec<Shortcut> {
    let remove = Action::RemoveFromCollection;
    (shortcuts().iter().copied())
        .filter(|s| collection || s.0 != remove)
        .filter(|s| delete_key || s.2 != egui::Key::Delete || s.0 == remove)
        .collect()
}

fn shortcuts_with(own: &[Shortcut]) -> Vec<Shortcut> {
    // Defaults of actions with own keys go, and so does a default whose key an own key took.
    let mut all = own.to_vec();
    all.extend((SHORTCUTS.iter()).filter(|s| !own.iter().any(|o| o.0 == s.0 || same_keys(o, s))));
    all.retain(|s| s.0.is_in_build());
    let weight = |m: &egui::Modifiers| m.shift as u8 + m.alt as u8 + m.command as u8;
    all.sort_by_key(|s| std::cmp::Reverse(weight(&s.1)));
    all
}

/// As shown in menus ("Ctrl+K").
pub fn shortcut_text(ctx: &egui::Context, action: Action) -> Option<ShownText> {
    let (_, mods, key) = shortcuts().iter().copied().find(|s| s.0 == action)?;
    Some(ShownText::keys_of(
        ctx,
        &egui::KeyboardShortcut::new(mods, key),
    ))
}

/// From a name in `keys=`, such as "Ctrl+Shift+N". `None` when a part of it cannot be read.
fn combo_of(combo: &str) -> Option<(egui::Modifiers, egui::Key)> {
    let mut mods = egui::Modifiers::NONE;
    let mut parts: Vec<&str> = combo.split('+').collect();
    let key = egui::Key::from_name(parts.pop()?)?;
    for part in parts {
        match part {
            "Ctrl" => mods.command = true,
            "Shift" => mods.shift = true,
            "Alt" => mods.alt = true,
            _ => return None,
        }
    }
    mods.ctrl = mods.command;
    Some((mods, key))
}

/// C or X for a Copy or Cut event, which egui-winit sends for Ctrl+C and Ctrl+X instead of a key
/// press.
pub(crate) fn clipboard_key(e: &egui::Event) -> Option<egui::Key> {
    match e {
        egui::Event::Copy => Some(egui::Key::C),
        egui::Event::Cut => Some(egui::Key::X),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{ALL, Action, Target};
    use crate::support::test_support::{change_shared_settings, save_images, temp_dir};
    use std::fs;

    /// A new action fails here until it is in `SCRIPT_ACTIONS` or in the list below, which names
    /// those that change a file, a sidecar, a mark or star, or a collection, also through a dialog.
    #[test]
    fn every_action_is_decided_for_scripts() {
        use Action::*;
        let changes_files: &[Action] = &[
            // These change files only through a window or panel that the user then clicks or types
            // in, or they start another program. InfoPanel shows the keyword tree and the marks,
            // which one click changes.
            InfoPanel,
            FindDuplicates,
            FocusKeywords,
            OpenWith,
            PlayVideo,
            SortManager,
            CopyTo,
            CopyForSharing,
            Crop,
            Delete,
            DeletePermanently,
            ExportFrames,
            Flip,
            ImportLightroom,
            Mirror,
            MoveTo,
            MoveEarlier,
            MoveFirst,
            MoveLast,
            MoveLater,
            NewCollection,
            NewFolder,
            Print,
            RemoveFromCollection,
            Rename,
            RenameCollection,
            Rotate180,
            RotateCcw,
            RotateCw,
            SaveAs,
            SaveFrame,
            SaveListAs,
            SaveOrientation,
            SetWallpaper,
            TrashCollection,
            // It starts curl and reaches the network.
            CheckForUpdates,
            CheckSidecars,
            BackUp,
            Undo,
            #[cfg(feature = "marks")]
            Mark1,
            #[cfg(feature = "marks")]
            Mark2,
            #[cfg(feature = "marks")]
            Mark3,
            #[cfg(feature = "marks")]
            Mark4,
            #[cfg(feature = "marks")]
            Mark5,
            #[cfg(feature = "marks")]
            Mark6,
            #[cfg(feature = "marks")]
            Rate0,
            #[cfg(feature = "marks")]
            Rate1,
            #[cfg(feature = "marks")]
            Rate2,
            #[cfg(feature = "marks")]
            Rate3,
            #[cfg(feature = "marks")]
            Rate4,
            #[cfg(feature = "marks")]
            Rate5,
        ];
        for action in ALL {
            let script = super::SCRIPT_ACTIONS.contains(action);
            assert!(
                script != changes_files.contains(action),
                "{action:?}: put it in SCRIPT_ACTIONS or in changes_files, in one only"
            );
        }
        for action in super::SCRIPT_ACTIONS {
            assert_eq!(Action::for_script(&format!("{action:?}")), Some(*action));
        }
        assert_eq!(Action::for_script("Delete"), None);
        assert_eq!(Action::for_script("Nothing"), None);
    }

    /// In name order, so a new action is run by the test below too.
    #[test]
    fn all_lists_every_action() {
        let variants = variants(cfg!(feature = "marks"));
        let listed: Vec<String> = ALL.iter().map(|a| format!("{a:?}")).collect();
        let missing: Vec<&String> = variants.iter().filter(|v| !listed.contains(v)).collect();
        assert!(missing.is_empty(), "ALL lacks {missing:?}");
        assert_eq!(listed.len(), variants.len(), "ALL names an action twice");
        assert!(listed.is_sorted(), "ALL is not in name order");
    }

    /// As the source of `Action` writes them, those behind the marks feature only when `marks`.
    fn variants(marks: bool) -> Vec<String> {
        let src = include_str!("actions.rs");
        let start = src.find("pub enum Action {").unwrap();
        let body = &src[start..start + src[start..].find("\n}\n").unwrap()];
        let (mut variants, mut marks_only) = (Vec::new(), false);
        for line in body.lines().skip(1).map(str::trim) {
            if line == "#[cfg(feature = \"marks\")]" {
                marks_only = true;
            } else if line.starts_with(|c: char| c.is_ascii_uppercase()) {
                let name = line.split([',', ' ', '(', '{']).next().unwrap();
                if !marks_only || marks {
                    variants.push(name.to_owned());
                }
                marks_only = false;
            }
        }
        variants
    }

    /// Risk: a new action, view or window reads the shown file without a guard and panics on a list
    /// with no file.
    #[test]
    fn every_action_is_safe_in_an_empty_folder() {
        // A test run on a desktop would show the dialog or start the program.
        const OPENS_SOMETHING: &[Action] = &[
            Action::OpenFile,
            Action::OpenFolder,
            Action::OpenFolders,
            Action::OpenRecursive,
            Action::OpenCollection,
            Action::ImportLightroom,
            Action::SaveListAs,
            Action::BackUp,
            Action::NewWindow,
            Action::OpenWith,
            // It starts curl and reaches the network.
            Action::CheckForUpdates,
            // These open the home folder and the temporary folder, with their subfolders once
            // Include Subfolders is on, so the test would decode every file of the other tests
            // there.
            Action::HomeFolder,
            Action::ParentFolder,
        ];
        let dir = temp_dir();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        // View → Filter, colour management and the other settings that the whole process shares are
        // held from the other tests while they are changed, and put back.
        let held = change_shared_settings();
        // A frame is drawn after each action, so every view and window it opens is drawn with no
        // file to show. The second round turns the toggles off again, so each view is also drawn
        // without the others.
        let frame =
            |app: &mut crate::App| drop(ctx.run_ui(Default::default(), |ui| app.frame_ui(ui)));
        for _ in 0..2 {
            for &action in ALL.iter().filter(|a| !OPENS_SOMETHING.contains(a)) {
                app.run(&ctx, action);
                frame(&mut app);
            }
        }
        drop(held);
    }

    /// Risk: a view, such as the projector, reads the shown image's name once the list is empty,
    /// and panics.
    #[test]
    fn every_view_draws_after_the_last_file_goes() {
        use crate::support::test_support::{app_on, wait_until};
        const OPENS_A_VIEW: &[Action] = &[
            Action::Projector,
            Action::ImageAreaGrid,
            Action::PanView,
            Action::ExifWindow,
            Action::FocusKeywords,
            Action::NextLayout,
            Action::FullScreenInfo,
            Action::Histogram,
            Action::Slideshow,
            Action::Crop,
            Action::SaveAs,
            Action::Print,
            Action::FindDuplicates,
            Action::CheckImages,
            Action::CheckSidecars,
            Action::Preferences,
            Action::Help,
            Action::FullScreen,
            Action::HideFileList,
        ];
        let dir = temp_dir();
        for &action in OPENS_A_VIEW {
            fs::create_dir_all(&dir).unwrap();
            save_images(&dir, 4, &["a.png"]);
            let (mut app, ctx) = app_on(&dir);
            let frame = |app: &mut crate::App| {
                drop(ctx.run_ui(Default::default(), |ui| app.frame_ui(ui)));
            };
            // Crop and Save As start from the image decoded for the view, which a frame asks for.
            frame(&mut app);
            wait_until(&mut app, &ctx, |app| !app.list.loaded_images().is_empty());
            app.run(&ctx, action);
            frame(&mut app);
            fs::remove_dir_all(&dir).unwrap();
            fs::create_dir_all(&dir).unwrap();
            app.run(&ctx, Action::Refresh);
            wait_until(&mut app, &ctx, |app| app.list.files().is_empty());
            frame(&mut app);
            frame(&mut app);
        }
    }

    /// In Help's keyboard map and shortcut list.
    #[test]
    fn the_delete_key_is_shown_only_when_it_works() {
        let on_delete = |delete_key| {
            (super::shortcuts_in_effect(delete_key, true).iter())
                .filter(|s| s.2 == eframe::egui::Key::Delete)
                .map(|s| s.0)
                .collect::<Vec<_>>()
        };
        assert!(on_delete(true).contains(&Action::Delete));
        assert!(on_delete(true).contains(&Action::DeletePermanently));
        assert_eq!(on_delete(false), [Action::RemoveFromCollection]);
    }

    /// Each "Menu → Item" of the Help Manual names an action's label or a submenu's title, drawn by
    /// the menu's function or by one it calls.
    #[test]
    fn the_manual_names_items_its_menus_have() {
        let src = [
            include_str!("menus.rs"),
            include_str!("../model/folder.rs"),
            include_str!("../model/collections.rs"),
            include_str!("../viewer/view.rs"),
        ]
        .concat();
        fn body<'a>(src: &'a str, name: &str) -> &'a str {
            let Some(start) = src.find(&format!("fn {name}(")) else {
                return "";
            };
            &src[start..start + src[start..].find("\n    }\n").unwrap_or(0)]
        }
        let names_in = |body: &str| -> Vec<String> {
            let actions = (body.split("Action::").skip(1)).filter_map(|rest| {
                let name = rest.split(|c: char| !c.is_ascii_alphanumeric()).next()?;
                let action = ALL.iter().find(|a| format!("{a:?}") == name)?;
                Some(action.english().to_owned())
            });
            let titles = (body.split("tr(\"").skip(1))
                .filter_map(|rest| rest.split('"').next().map(str::to_owned));
            actions.chain(titles).collect()
        };
        for menu in ["File", "Go", "Select", "Edit", "View", "Window", "Help"] {
            let main = body(&src, &format!("menu_{}", menu.to_lowercase()));
            assert!(!main.is_empty(), "menu_{menu}");
            let mut names = names_in(main);
            for call in main.split("self.").skip(1) {
                names.extend(names_in(body(&src, call.split('(').next().unwrap())));
            }
            for (_, text) in crate::ui::help::MANUAL {
                for after in text.split(&format!("{menu} → ")).skip(1) {
                    let has = names.iter().any(|name| {
                        let name = name.trim_end_matches('…');
                        after.starts_with(name)
                            && !after[name.len()..].starts_with(char::is_alphanumeric)
                    });
                    let named: String = after.chars().take(30).collect();
                    assert!(has, "the manual's {menu} → {named}");
                }
            }
        }
    }

    /// The menu selects the row right-clicked. Risk: Copy Image there copies the shown image
    /// instead of the file right-clicked.
    #[test]
    fn the_file_menu_acts_on_the_selection() {
        let src = include_str!("menus.rs");
        let body = |name: &str| {
            let start = src.find(&format!("fn {name}(")).unwrap();
            &src[start..start + src[start..].find("\n    }\n").unwrap()]
        };
        let actions_in = |menu: &str| -> Vec<Action> {
            (menu.split("Action::").skip(1))
                .map(|rest| {
                    let name = rest
                        .split(|c: char| !c.is_ascii_alphanumeric())
                        .next()
                        .unwrap();
                    *ALL.iter().find(|a| format!("{a:?}") == name).unwrap()
                })
                .collect()
        };
        let menu = body("file_menu");
        let named = actions_in(menu);
        assert!(
            named.len() >= 8,
            "file_menu names its actions as Action::Name"
        );
        for action in named {
            assert_eq!(
                action.target(),
                Target::Selection,
                "{action:?} in file_menu"
            );
        }
        let select = actions_in(body("menu_select"));
        assert!(select.contains(&Action::CopyFilesToClipboard));
        for action in select {
            assert_ne!(action.target(), Target::Shown, "{action:?} in menu_select");
        }
        assert!(menu.contains("self.open_with_menu(ui)"));
        let open_with = body("open_with_menu");
        assert!(
            open_with.contains("first_target()") && !open_with.contains("list.shown()"),
            "Open With asks about the first selected file (first_target), not the shown one"
        );
    }

    /// Its pixels as shown, the clipboard's one picture, the wallpaper or the video that plays.
    /// Every other action on files acts on the selection, as its menu neighbours do.
    #[test]
    fn only_actions_that_take_one_image_act_on_the_shown_one() {
        let one_image = [
            "SetWallpaper",
            "PlayVideo",
            "CopyImage",
            "RotateCw",
            "RotateCcw",
            "Rotate180",
            "Mirror",
            "Flip",
            "SaveOrientation",
            "Crop",
            "SaveAs",
            "SaveFrame",
            "ExportFrames",
        ];
        for action in ALL.iter().filter(|a| a.target() == Target::Shown) {
            let name = format!("{action:?}");
            assert!(
                one_image.contains(&name.as_str()),
                "{name} acts on the shown image: make it Target::Selection, or add it here if \
                 only one image can take it"
            );
        }
    }

    /// From its arm in `App::run`, in the arm itself or in a function it calls. `Action::target` is
    /// only a label, which a menu about the selection trusts. Risk: an arm asks for its targets,
    /// drops them and acts on the shown image. So the value they give back is followed: it is bound
    /// to a name that the function uses after. The functions that give the targets are not followed
    /// into, because their own bodies bind and use them.
    #[test]
    fn actions_on_the_selection_reach_their_targets() {
        use std::collections::HashMap;
        /// The functions that give the selected files. A call of one counts only when its value is
        /// used.
        const GIVERS: [&str; 4] = [
            "targets",
            "targets_without_notice",
            "ask_about_targets",
            "ask_about_targets_as_seen",
        ];
        /// Whether `code` binds what one of the givers gives back to a name and uses that name
        /// after for more than a look: a `name.is_empty()` or `name.len()`, a `drop(name)` or a
        /// `let _ = name` passes no file on, so the act after it may still take the shown image.
        fn uses_targets(code: &str, givers: &[String]) -> bool {
            let flat = code.split_whitespace().collect::<Vec<_>>().join(" ");
            let flat = flat.replace(" .", ".");
            givers.iter().any(|giver| {
                (flat.match_indices(&format!("self.{giver}("))).any(|(at, s)| {
                    // The call ends at its closing parenthesis, after its arguments.
                    let Some(close) = flat[at + s.len()..].find(')') else {
                        return false;
                    };
                    let s = &flat[at..at + s.len() + close + 1];
                    let Some(before) = flat[..at].trim_end().strip_suffix(" =") else {
                        return false;
                    };
                    let Some((_, pattern)) = before.rsplit_once("let ") else {
                        return false;
                    };
                    let pattern = pattern.trim_start_matches("mut ");
                    let pattern = pattern.strip_prefix("Some(").unwrap_or(pattern);
                    let is_name_char = |c: char| c.is_alphanumeric() || c == '_';
                    let name = pattern.split(|c| !is_name_char(c)).next().unwrap_or("");
                    let after = &flat[at + s.len()..];
                    let used = (after.match_indices(name)).any(|(i, _)| {
                        let before = after[..i].chars().next_back();
                        let rest = &after[i + name.len()..];
                        let next = rest.chars().next();
                        let is_look = [".is_empty(", ".len("].iter().any(|m| rest.starts_with(m))
                            || after[..i].ends_with("drop(")
                            || after[..i].ends_with("let _ = ");
                        !before.is_some_and(is_name_char)
                            && !next.is_some_and(is_name_char)
                            && !is_look
                    });
                    !name.is_empty() && !name.starts_with('_') && used
                })
            })
        }
        /// Itself, or in a function it calls on `self` up to `depth` calls down.
        fn reaches(
            code: &str,
            depth: u8,
            bodies: &HashMap<String, String>,
            givers: &[String],
        ) -> bool {
            let called = (code.match_indices("self.")).filter_map(|(at, s)| {
                let rest = &code[at + s.len()..];
                let name = rest
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .next()?;
                rest[name.len()..].starts_with('(').then_some(name)
            });
            let deeper =
                |n: &str| (bodies.get(n)).is_some_and(|b| reaches(b, depth - 1, bodies, givers));
            uses_targets(code, givers) || depth > 0 && { called }.any(deeper)
        }
        /// As written after `->` in the signatures of `givers`.
        fn types_given(bodies: &HashMap<String, String>, givers: &[String]) -> Vec<String> {
            (givers.iter().filter_map(|g| bodies.get(g)))
                .flat_map(|body| body.lines().filter(|l| l.contains("fn ")))
                .filter_map(|l| {
                    l.split_once("->")
                        .map(|(_, t)| t.trim_end_matches('{').trim())
                })
                .map(str::to_owned)
                .collect()
        }
        /// With every function of `bodies` that gives the targets on: one that gives back the type
        /// a giver gives and asks a giver for it. Its callers must then use what it gives, as a
        /// giver's must (#165).
        fn givers_of(mut givers: Vec<String>, bodies: &HashMap<String, String>) -> Vec<String> {
            let types = types_given(bodies, &givers);
            loop {
                let known = givers.len();
                let others: HashMap<String, String> = (bodies.iter())
                    .filter(|(n, _)| !givers.contains(n))
                    .map(|(n, b)| (n.clone(), b.clone()))
                    .collect();
                for (name, body) in bodies {
                    let gives_the_same = types_given(bodies, std::slice::from_ref(name))
                        .iter()
                        .any(|t| types.contains(t));
                    if !givers.contains(name)
                        && gives_the_same
                        && reaches(body, 3, &others, &givers)
                    {
                        givers.push(name.clone());
                    }
                }
                if givers.len() == known {
                    return givers;
                }
            }
        }
        // The code of every function outside the tests, by name. Functions of one name are put
        // together, which can only let an arm pass, never fail one that reaches its targets.
        let mut bodies: HashMap<String, String> = HashMap::new();
        let mut run = String::new();
        for (file, text) in crate::support::source_rules::rust_sources() {
            let lines = crate::support::source_rules::code_lines(&text);
            let end =
                (lines.iter().position(|l| l.trim_start() == "mod tests {")).unwrap_or(lines.len());
            for (i, line) in lines[..end].iter().enumerate() {
                let Some((before, after)) = line.split_once("fn ") else {
                    continue;
                };
                let name = after.split(['(', '<']).next().unwrap_or_default();
                if !(before.is_empty() || before.ends_with(' ')) || name.contains(' ') {
                    continue;
                }
                let indent = line.len() - line.trim_start().len();
                let closes = |l: &String| {
                    l.len() - l.trim_start().len() == indent && l.trim_start().starts_with('}')
                };
                if let Some(last) = (i + 1..end).find(|&j| closes(&lines[j])) {
                    let body = lines[i..=last].join("\n");
                    if file == "ui/actions.rs" && name == "run" {
                        run.clone_from(&body);
                    }
                    bodies.entry(name.to_owned()).or_default().push_str(&body);
                }
            }
        }
        // An arm that runs another action is checked as that action, not through `run` itself.
        bodies.remove("run");
        let givers = givers_of(GIVERS.map(str::to_owned).to_vec(), &bodies);
        for giver in &givers {
            bodies.remove(giver);
        }
        // The rule follows the value, also over a split line, and not a call whose value is dropped
        // or a name that only ends in targets.
        for (code, uses) in [
            (
                "let Some(t) = self.targets() else { return }; self.act(t)",
                true,
            ),
            (
                "if let Some(asked) = self\n    .ask_about_targets()\n{ self.ask(asked) }",
                true,
            ),
            ("let targets = self.targets()?; self.act(&targets)", true),
            (
                "let Some(_t) = self.targets() else { return }; self.act(self.list.shown())",
                false,
            ),
            (
                "if self.targets().is_some() { self.act(self.list.shown()) }",
                false,
            ),
            (
                "let Some(t) = self.targets() else { return }; self.act(self.list.shown())",
                false,
            ),
            (
                "let Some(found) = self.asked_targets() else { return }; self.act(found)",
                false,
            ),
            (
                "let Some(t) = self.targets() else { return }; if t.is_empty() { return } \
                 self.act(self.list.shown())",
                false,
            ),
            (
                "let Some(t) = self.targets() else { return }; drop(t); self.act(self.list.shown())",
                false,
            ),
            (
                "let Some(t) = self.targets() else { return }; say(t.len()); self.act(&t)",
                true,
            ),
            (
                "if let Some(asked) = self.ask_about_targets_as_seen(seen) { self.ask(asked) }",
                true,
            ),
            (
                "if self.ask_about_targets_as_seen(seen).is_some() { self.act(self.list.shown()) }",
                false,
            ),
        ] {
            assert_eq!(uses_targets(code, &givers), uses, "{code}");
            assert_eq!(reaches(code, 3, &bodies, &givers), uses, "{code}");
        }
        // A wrapper that gives the targets on is a giver too, so what it gives must be used.
        let wrapper: HashMap<String, String> = [
            (
                "targets".to_owned(),
                "fn targets(&mut self) -> Option<Vec<usize>> {\n}".to_owned(),
            ),
            (
                "picked".to_owned(),
                "fn picked(&mut self) -> Option<Vec<usize>> {\n    let t = self.targets()?;\n    \
                 Some(t)\n}"
                    .to_owned(),
            ),
        ]
        .into();
        let wrapped = givers_of(vec!["targets".to_owned()], &wrapper);
        assert_eq!(wrapped, ["targets", "picked"]);
        let dropped = "if self.picked().is_some() { self.act(self.list.shown()) }";
        assert!(!reaches(dropped, 3, &HashMap::new(), &wrapped));
        let used = "let Some(p) = self.picked() else { return }; self.act(p)";
        assert!(reaches(used, 3, &HashMap::new(), &wrapped));
        let (_, match_arms) = run.split_once("match action {\n").unwrap();
        // An arm starts at each line of the match's own indent that names an action.
        let mut arms: Vec<String> = Vec::new();
        for line in match_arms.lines() {
            let rest = line.strip_prefix("            ").unwrap_or("");
            if rest.starts_with("Action::") || rest.starts_with("#[") || arms.is_empty() {
                arms.push(String::new());
            }
            arms.last_mut().unwrap().push_str(&format!("{line}\n"));
        }
        let selection = ALL.iter().filter(|a| a.target() == Target::Selection);
        for name in selection.map(|a| format!("{a:?}")) {
            let names = |arm: &&String| {
                (arm.match_indices(&format!("Action::{name}"))).any(|(at, s)| {
                    let after = arm[at + s.len()..].chars().next();
                    !after.is_some_and(|c| c.is_alphanumeric() || c == '_')
                })
            };
            let mine: Vec<&String> = arms.iter().filter(names).collect();
            assert!(!mine.is_empty(), "{name} has no arm in App::run");
            for arm in mine {
                let (_, does) = arm.split_once("=>").unwrap();
                let nothing = does.trim().trim_end_matches(',') == "{}";
                assert!(
                    nothing || reaches(does, 3, &bodies, &givers),
                    "{name} acts on the selection (Action::target) but its arm in App::run \
                     reaches no targets(), targets_without_notice() or ask_about_targets():\n{arm}"
                );
            }
        }
    }

    /// It reaches tr through `english`, where the translation test, which looks for tr("…"), cannot
    /// see it. The stars are the same in every language.
    #[test]
    fn every_action_name_is_translated() {
        let src = include_str!("actions.rs");
        let start = src.find("pub fn english(").unwrap();
        let body = &src[start..start + src[start..].find("\n    }\n").unwrap()];
        let po = include_str!("../../po/no_nb.po");
        let lacking: Vec<&str> = (body.split("=> \"").skip(1))
            .map(|rest| &rest[..rest.find('"').unwrap()])
            .filter(|name| name.chars().any(char::is_alphabetic))
            .filter(|name| !po.contains(&format!("msgid \"{name}\"\n")))
            .collect();
        assert!(lacking.is_empty(), "not in no_nb.po: {lacking:?}");
    }

    /// The names in keys= of the settings file are frozen since 1.0: one changed would take every
    /// user's own keys away. src/keys-1.0.txt holds each with its kind (`action` or `key`); new
    /// ones are added there, never one taken out or changed. The kinds are checked each on its own,
    /// because some actions have a key's name (Up, Home, Delete, Escape).
    #[test]
    fn names_of_1_0_are_kept() {
        let actions = variants(true);
        let keys: std::collections::HashSet<&str> = (super::SHORTCUTS.iter())
            .map(|(_, _, k)| k.name())
            .collect();
        let (mut frozen_actions, mut frozen_keys) = (Vec::new(), Vec::new());
        for line in include_str!("../keys-1.0.txt").lines() {
            match line.split_once(' ') {
                _ if line.starts_with('#') || line.is_empty() => {}
                Some(("action", name)) => frozen_actions.push(name),
                Some(("key", name)) => frozen_keys.push(name),
                _ => panic!("src/keys-1.0.txt: {line:?} is neither `action NAME` nor `key NAME`"),
            }
        }
        let unpinned: Vec<&String> = (actions.iter())
            .filter(|a| !frozen_actions.contains(&a.as_str()))
            .collect();
        assert!(
            unpinned.is_empty(),
            "add these at the end of src/keys-1.0.txt as `action NAME`: {unpinned:?}"
        );
        let mut unpinned_keys: Vec<&&str> =
            keys.iter().filter(|k| !frozen_keys.contains(k)).collect();
        unpinned_keys.sort();
        assert!(
            unpinned_keys.is_empty(),
            "add these at the end of src/keys-1.0.txt as `key NAME`: {unpinned_keys:?}"
        );
        for name in frozen_actions {
            assert!(
                actions.iter().any(|a| a == name),
                "the action {name} is gone: it is in users' keys= since 1.0"
            );
        }
        // A key of the marks build is pinned in every build, as keys= reads it by egui's name.
        for name in frozen_keys {
            assert!(
                eframe::egui::Key::from_name(name).is_some(),
                "the key {name} is gone: it is in users' keys= since 1.0"
            );
        }
    }

    /// Read through `shortcuts_with`, not by setting `USER_KEYS`, which the tests that run at once
    /// share.
    #[test]
    fn own_keys() {
        use super::{Action, Keys};
        let keys: Keys = "Next=Ctrl+Shift+N;ZoomIn=Plus;Bogus=X;Prev=Hyper+P"
            .parse()
            .unwrap();
        // An action this build does not know, and a key it cannot read, are kept as they were.
        assert_eq!(
            keys.to_string(),
            "Next=Ctrl+Shift+N;ZoomIn=Plus;Bogus=X;Prev=Hyper+P"
        );
        assert_eq!(keys.to_string().parse::<Keys>().unwrap(), keys);
        let all = super::shortcuts_with(&keys.0);
        // PlayVideo has no shortcut in a build without video, so Enter is free there.
        let play = all.iter().any(|s| s.0 == Action::PlayVideo);
        assert_eq!(play, cfg!(feature = "video"));
        let next: Vec<_> = all.iter().filter(|s| s.0 == Action::Next).collect();
        assert_eq!(next.len(), 1);
        // More modifiers first, so Shift+R (rotate) is matched before R.
        let pos = |a| all.iter().position(|s| s.0 == a).unwrap();
        assert!(pos(Action::Rotate180) < pos(Action::RandomOrder));
        // An own key that is another action's default takes it from that action.
        let r = "ZoomFit=R".parse::<Keys>().unwrap();
        let all = super::shortcuts_with(&r.0);
        let on_r: Vec<Action> = (all.iter())
            .filter(|s| s.2 == eframe::egui::Key::R && s.1 == eframe::egui::Modifiers::NONE)
            .map(|s| s.0)
            .collect();
        assert_eq!(on_r, [Action::ZoomFit]);
        // Also a key with Ctrl, which the defaults and own keys say each their way.
        let ctrl_n = "Next=Ctrl+N".parse::<Keys>().unwrap();
        let all = super::shortcuts_with(&ctrl_n.0);
        assert!(
            !all.iter()
                .any(|s| s.0 == Action::NewWindow && super::same_keys(s, &ctrl_n.0[0]))
        );
    }

    /// Also one without a default key.
    #[test]
    fn every_action_takes_a_key_of_its_own() {
        use super::{Action, Keys};
        let keys: Keys = "Toolbar=Ctrl+B;FitFill=Ctrl+F12".parse().unwrap();
        assert_eq!(keys.1, Vec::<String>::new());
        let all = super::shortcuts_with(&keys.0);
        for action in [Action::Toolbar, Action::FitFill] {
            assert!(all.iter().any(|s| s.0 == action), "{action:?}");
        }
        // What no build can use is told, and a mark's key, which a build with marks uses, is not.
        let keys: Keys = "Bogus=X;Next=ctrl+N;Mark1=Ctrl+M;ParentFolder=Alt+Up"
            .parse()
            .unwrap();
        assert_eq!(keys.unusable_items(), ["Bogus=X", "Next=ctrl+N"]);
        // An item without "=" is kept and told too, and an empty one between ";;" is no item.
        let keys: Keys = "Next=Ctrl+N;;ZoomIn".parse().unwrap();
        assert_eq!(keys.unusable_items(), ["ZoomIn"]);
        assert!(keys.to_string().ends_with("ZoomIn"), "{keys}");
    }

    /// Risk: the projector browses on with Space behind the Delete question. No code outside the
    /// tests calls `shortcut` itself.
    #[test]
    fn no_window_reads_its_keys_past_a_dialog() {
        use eframe::egui;
        let dir = temp_dir();
        save_images(&dir, 2, &["a.png", "b.png"]);
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        let listed = |a: &crate::App| !a.list.files().is_empty();
        crate::support::test_support::wait_until(&mut app, &ctx, listed);
        let space = |app: &crate::App| {
            let key = egui::Event::Key {
                key: egui::Key::Space,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            };
            ctx.begin_pass(egui::RawInput {
                events: vec![key],
                ..Default::default()
            });
            let action = app.shortcut_unless_dialog_open(&ctx);
            let _ = ctx.end_pass();
            action
        };
        assert_eq!(space(&app), Some(Action::Next));
        app.run(&ctx, Action::DeletePermanently);
        assert!(app.dialog_open());
        assert_eq!(space(&app), None);
        fs::remove_dir_all(&dir).unwrap();
        // Own keys that a test set in USER_KEYS would take keys from this window, as the tests run
        // at once: only `use_user_keys` writes them, also in the tests.
        let writes_keys = ["write_even_if_poisoned(", "&USER_KEYS)"].concat();
        let mut writers = Vec::new();
        for (file, text) in crate::support::source_rules::rust_sources() {
            if file != "support/source_rules.rs" {
                writers.extend(
                    text.lines()
                        .filter(|l| l.contains(&writes_keys))
                        .map(|_| file.clone()),
                );
            }
        }
        assert_eq!(
            writers,
            ["ui/actions.rs"],
            "own keys set outside use_user_keys"
        );
        let mut callers = Vec::new();
        for (file, text) in crate::support::source_rules::rust_sources() {
            let lines = crate::support::source_rules::code_lines(&text);
            let end =
                (lines.iter().position(|l| l.trim_start() == "mod tests {")).unwrap_or(lines.len());
            let calls = lines[..end].iter().filter(|l| l.contains("::shortcut("));
            callers.extend(calls.map(|_| file.clone()));
        }
        assert_eq!(
            callers,
            ["ui/actions.rs"],
            "read a window's shortcuts with shortcut_unless_dialog_open"
        );
    }

    /// egui's `consume_key` ignores an extra Shift or Alt. Risk: Alt+arrow and Shift+arrow move the
    /// image instead of changing the pane and the selection.
    #[test]
    fn a_zoomed_image_moves_only_with_the_arrows_alone() {
        use eframe::egui;
        let dir = temp_dir();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        app.zoom.one_to_one();
        app.zoom.set_pan_room(egui::vec2(500.0, 500.0));
        let mut press = |modifiers: egui::Modifiers| {
            let key = egui::Event::Key {
                key: egui::Key::ArrowRight,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            };
            ctx.begin_pass(egui::RawInput {
                events: vec![egui::Event::ModifiersChanged(modifiers), key],
                ..Default::default()
            });
            let action = app.read_keys(&ctx);
            let _ = ctx.end_pass();
            action
        };
        assert_eq!(press(super::ALT), Some(Action::PaneRight));
        assert_eq!(press(super::SHIFT), Some(Action::Next));
        // Alone, the arrow moves the image and browses no further.
        assert_eq!(press(super::NONE), None);
    }

    /// Risk: Shift+Space and Shift+Backspace select a range, which the next Delete then acts on.
    #[test]
    fn only_the_range_keys_extend_the_selection_with_shift() {
        use eframe::egui;
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png", "b.png", "c.png", "d.png"]);
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        let listed = |a: &crate::App| a.list.files().len() == 4;
        crate::support::test_support::wait_until(&mut app, &ctx, listed);
        let mut press = |key: egui::Key| {
            let event = egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: super::SHIFT,
            };
            ctx.begin_pass(egui::RawInput {
                events: vec![egui::Event::ModifiersChanged(super::SHIFT), event],
                ..Default::default()
            });
            if let Some(action) = app.read_keys(&ctx) {
                app.run(&ctx, action);
            }
            app.panel.start_frame(true);
            let _ = ctx.end_pass();
            (app.list.shown(), app.list.selected().len())
        };
        let space = press(egui::Key::Space);
        let backspace = press(egui::Key::Backspace);
        let arrow = press(egui::Key::ArrowRight);
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(space, (1, 0), "Shift+Space selected a range");
        assert_eq!(backspace, (0, 0), "Shift+Backspace selected a range");
        assert_eq!(arrow, (1, 2), "Shift+→ selected no range");
    }

    /// Plain Ctrl+C comes from egui-winit as a Copy event, and so does the Copy key with no
    /// modifier held. Ctrl+Shift+C comes as an ordinary key.
    #[test]
    fn copy_keys_run_what_egui_sends_them_as() {
        use eframe::egui;
        let pressed = |modifiers: egui::Modifiers, event: egui::Event| {
            let ctx = egui::Context::default();
            ctx.begin_pass(egui::RawInput {
                events: vec![egui::Event::ModifiersChanged(modifiers), event],
                ..Default::default()
            });
            crate::App::shortcut(&ctx, true, false)
        };
        let key = |modifiers| egui::Event::Key {
            key: egui::Key::C,
            physical_key: Some(egui::Key::C),
            pressed: true,
            repeat: false,
            modifiers,
        };
        assert_eq!(
            pressed(super::CTRL, egui::Event::Copy),
            Some(super::Action::CopyTo)
        );
        assert_eq!(
            pressed(egui::Modifiers::NONE, egui::Event::Copy),
            Some(super::Action::CopyTo)
        );
        // The Cut key is Ctrl+X, which no action has by default, not X (Zoom to Fit).
        assert_eq!(pressed(egui::Modifiers::NONE, egui::Event::Cut), None);
        assert_eq!(
            pressed(super::CTRL_SHIFT, key(super::CTRL_SHIFT)),
            Some(super::Action::CopyImage)
        );
    }

    /// The next Esc does. Risk: the Esc that leaves the field or closes the menu also leaves full
    /// screen, stops the slideshow or goes back to the grid.
    #[test]
    fn esc_in_a_text_field_or_a_menu_runs_no_shortcut() {
        use eframe::egui;
        let dir = temp_dir();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        let field = egui::Id::unique("a text field");
        let menu = egui::Id::unique("a menu");
        // A frame with Esc pressed, in which the field takes the focus or the menu opens. The menu
        // is drawn after the keys are read, as in the window.
        let mut esc = |focus: bool, is_menu_opened: bool| {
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
            let mut action = None;
            let _ = ctx.run_ui(input, |ui| {
                action = app.read_keys(ui.ctx());
                if focus {
                    ui.memory_mut(|m| m.request_focus(field));
                }
                egui::Popup::new(menu, ui.ctx().clone(), egui::Pos2::ZERO, ui.layer_id())
                    .open_memory(None)
                    .show(|_| {});
                if is_menu_opened {
                    egui::Popup::open_id(ui.ctx(), menu);
                }
                app.note_focus(ui.ctx());
            });
            action
        };
        esc(true, false);
        assert_eq!(
            esc(false, false),
            None,
            "Esc that left a text field ran a shortcut"
        );
        esc(false, true);
        assert_eq!(
            esc(false, false),
            None,
            "Esc that closed a menu ran a shortcut"
        );
        assert_eq!(
            esc(false, false),
            Some(Action::LeaveFullScreen),
            "Esc with nothing focused did nothing"
        );
    }

    /// The other files take it. The marks file keeps a name on a line, so the mark would be shown
    /// and then lost without a word at its next save.
    #[cfg(feature = "marks")]
    #[test]
    fn a_name_with_a_line_break_is_refused_a_mark() {
        let dir = temp_dir();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        app.list
            .set_files(["a\nb.png", "c.png"].map(Into::into).to_vec());
        app.list.select([0, 1].into());
        app.apply_mark(&ctx, Action::Rate3);
        assert_eq!(app.marks.get(&dir.join("a\nb.png")), (0, 0));
        assert_eq!(app.marks.get(&dir.join("c.png")), (0, 3));
        let errors = app.notice.error_texts();
        assert!(
            errors.iter().any(|e| e.contains("line break")),
            "{errors:?}"
        );
    }

    /// As egui's menus give the focus with the arrow keys, and a screen reader does
    /// (`FocusDirection::None`). A press on the widget takes the focus and the ring away.
    #[test]
    fn the_focus_ring_shows_without_tab_and_goes_with_a_press() {
        use eframe::egui;
        let dir = temp_dir();
        let (app, ctx) = crate::support::test_support::app_on(&dir);
        // Draws a frame with a button, given the focus without a direction when `focus`, and
        // returns whether the ring was drawn, and where the button is.
        let frame = |events: Vec<egui::Event>, focus: bool| {
            let mut at = egui::Pos2::ZERO;
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| {
                let button = ui.button("a button");
                at = button.rect.center();
                if focus {
                    button.request_focus();
                }
                app.focus_ring(ui.ctx());
            });
            let ring = egui::Stroke::new(2.0, ctx.global_style().visuals.selection.bg_fill);
            let drawn = (output.shapes.iter())
                .any(|c| matches!(&c.shape, egui::Shape::Rect(r) if r.stroke == ring));
            (drawn, at)
        };
        let (shown, at) = frame(Vec::new(), true);
        let press = egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        };
        let (shown_at_the_press, _) = frame(vec![press], false);
        let kept = ctx.memory(|m| m.focused().is_some());
        fs::remove_dir_all(dir).unwrap();
        assert!(shown, "no ring on a widget given the focus without Tab");
        assert!(
            !shown_at_the_press && !kept,
            "a press kept the focus or its ring"
        );
    }
}
