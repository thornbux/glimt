//! Glimt's own files: the settings (the config! macro, with one line per setting and its default
//! and range), the window state, the XDG paths they live in, and `--lock-settings`. How the files
//! are written is in file_io.rs, and the backup of Glimt's folders is in backup.rs.

use crate::features::print;
use crate::files::file_io::{edit_shared, save_failed, write_later};
use crate::model::listing::Sort;
use crate::support::format::escaped_name;
use crate::support::notice::Failure;
use crate::support::threads::lock_even_if_poisoned;
use crate::ui::actions::Keys;
use eframe::egui;
use std::path::{Path, PathBuf};

/// Makes the config struct, its defaults, and the code that reads and writes it, from one list. The
/// field name is the key in the file.
macro_rules! config {
    ($($(#[$doc:meta])* $name:ident: $ty:ty = $default:expr,)*) => {
        /// Preferences, stored as `key=value` lines. Unknown or invalid lines are ignored.
        #[derive(Debug, PartialEq)]
        pub struct Config {
            $($(#[$doc])* pub $name: $ty,)*
            /// For this window only, held by no file.
            pub start_only: StartOnly,
        }

        impl Default for Config {
            fn default() -> Self {
                Config { $($name: $default,)* start_only: StartOnly::default() }
            }
        }

        impl Config {
            /// `None` for a key that is no setting, and false for a value that cannot be read,
            /// which keeps the value from before.
            #[allow(irrefutable_let_patterns)]
            // String's parse cannot fail, so its `if let` is irrefutable.
            fn set(&mut self, key: &str, value: &str) -> Option<bool> {
                let value = by_number(key, value);
                let value = value.as_str();
                match key {
                    $(stringify!($name) => {
                        if let Ok(v) = value.parse() {
                            self.$name = v;
                            return Some(true);
                        }
                        Some(false)
                    })*
                    _ => None,
                }
            }

            /// As the lines of the settings file. A value with a line break is written as its
            /// default, because its second line would be read as another setting: a theme file
            /// named so could set delete_to_trash=false.
            pub fn to_text(&self) -> String {
                let (mut text, default) = (String::new(), Config::default());
                $(let value = Some(self.$name.to_string())
                    .filter(fits_on_a_line)
                    .unwrap_or_else(|| default.$name.to_string());
                text += &format!(
                    "{}={}\n",
                    stringify!($name),
                    by_name(stringify!($name), value)
                );)*
                text
            }
        }
    };
}

/// Images kept decoded on each side of the shown one.
const DEFAULT_PRELOAD: usize = 2;

/// Seconds between images.
const DEFAULT_SLIDESHOW_DELAY: u64 = 3;

pub(crate) const MAX_SLIDESHOW_DELAY: u64 = 60;

/// As Geeqie writes its overlay template: fields are in percent signs, `|` stands between the parts
/// of a line, and `\n` starts a new line. A part whose fields are all empty is left out.
pub(crate) const FULL_SCREEN_INFO_TEMPLATE: &str = "%name%  %position%\\n%dimensions%|%file_size%|%taken%|%exposure%|%aperture%|ISO %iso%|\
     %focal_length%|%marks%";

/// The default of Glimt 0.95 and older, whose EXIF fields were the info panel's English labels.
/// Each save wrote the default into the settings file too, so a file that holds this text is read
/// as the default of now (`old_default_template_mapped`).
const OLD_FULL_SCREEN_INFO_TEMPLATE: &str = "%name%  %position%\\n%dimensions%|%File size%|%Taken%|%Exposure%|%Aperture%|ISO %ISO%|\
     %Focal length%|%marks%";

/// Preferences → CPU use, as (name, hover text). Power saving makes thumbnails one at a time, and
/// runs searches, the EXIF index, Find Duplicates and pan view on two cores. Balanced makes two
/// thumbnails at once and runs the others on every core. Full makes thumbnails on every core.
pub(crate) const CPU_LEVELS: [(&str, &str); 3] = [
    (
        "Power saving",
        "Fewer cores at once: thumbnails one at a time, searches and Find Duplicates on two \
         cores. Slower in large folders, kinder to a laptop battery.",
    ),
    (
        "Balanced",
        "Two thumbnails at once; searches and Find Duplicates on every core.",
    ),
    (
        "Full",
        "Every core: thumbnails and searches as fast as the machine allows.",
    ),
];

/// Slideshow → Fade, as (the name for slideshow_fade and --fade, the menu label, milliseconds).
pub(crate) const FADES: [(&str, &str, u64); 3] = [
    ("off", "Off", 0),
    ("short", "Short", 400),
    ("long", "Long", 1000),
];

pub(crate) const MEMORY_LEVELS: [MemoryLevel; 3] = [
    MemoryLevel {
        name: "Low",
        preload: 1,
        decode_threads: 1,
        animation_mb: 32,
        one_arena: true,
        tooltip: "Least memory: one image decoded at a time, one preloaded on each side. Slow \
                storage (SMB, NFS, USB) makes browsing wait for each file.",
    },
    MemoryLevel {
        name: "Medium",
        preload: DEFAULT_PRELOAD,
        decode_threads: 4,
        animation_mb: 128,
        one_arena: true,
        tooltip: "The default: four images decoded at once, two preloaded on each side.",
    },
    MemoryLevel {
        name: "High",
        preload: 5,
        decode_threads: 8,
        animation_mb: 256,
        one_arena: false,
        tooltip: "Fastest browsing: eight images decoded at once, five preloaded on each side; \
                hides the wait of slow storage (SMB, NFS) best.",
    },
];

/// For Open Recent.
const MAX_RECENT: usize = 10;

/// Either way, for a size or position in the window state, in points. X11 has 16-bit coordinates,
/// and a larger, infinite or NaN value in a planted or hand-edited state file would be handed to
/// the window as it is.
const MOST_WINDOW_COORDINATE: f32 = 32_767.0;

/// The settings that take one of a few values, written by name (fit_mode=width), and read by name
/// or by the number used before 1.0 (fit_mode=1). A list grows only at its end, so the numbers keep
/// their meaning.
const NAMED: [(&str, &[&str]); 7] = [
    ("slideshow_fade", &["off", "short", "long"]),
    ("fit_mode", &["whole", "width", "height", "fill"]),
    ("histogram", &["off", "rgb", "brightness"]),
    ("thumbnail_size", &["small", "medium", "large"]),
    ("toolbar_icons", &["small", "medium", "large"]),
    (
        "view_filter",
        &["none", "greyscale", "inverted", "contrast"],
    ),
    ("cpu_use", &["saving", "balanced", "full"]),
];

/// In the window state file, beside `WindowState`'s keys.
const LAST_FOLDER: &str = "last_folder";

/// The key that Glimt 0.106 and older wrote the last folder under. It is read while the state has
/// no `LAST_FOLDER`.
const OLD_LAST_FOLDER: &str = "last_dir";

/// That older releases wrote, each with the key it is read as now. The next save writes the new
/// key. When a file holds both, the new one counts (`old_names_mapped`).
const OLD_SETTING_KEYS: [(&str, &str); 8] = [
    ("show_subfolders", "include_subfolders"),
    ("remember_dir", "remember_folder"),
    ("xmp_stars", "write_xmp_stars"),
    ("enlarge", "enlarge_small_images"),
    ("desktop_profile", "use_desktop_profile"),
    ("new_sidecars", "make_missing_sidecars"),
    ("sort_move", "sort_manager_moves"),
    ("layout_names", "pane_names"),
];

/// That Glimt 0.106 and older wrote, as (key, old value, the value it is read as now), read as
/// `OLD_SETTING_KEYS` are.
const OLD_SETTING_VALUES: [(&str, &str, &str); 1] = [("sort", "date", "modified")];

/// The administrator's: while it is there, every Glimt starts with --lock-settings.
pub const LOCK_FILE: &str = "/etc/glimt/lock-settings";

/// --lock-settings: there are no Preferences, and nothing is written to the settings files.
static SETTINGS_LOCKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The settings as this window last read or wrote them.
static LAST_SAVED_TEXT: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// Memory use in Preferences. The config holds the values, and the level shown is the one they
/// match, or Custom.
#[derive(Clone, Copy)]
pub(crate) struct MemoryLevel {
    pub(crate) name: &'static str,
    /// Images on each side.
    pub(crate) preload: usize,
    pub(crate) decode_threads: usize,
    /// For an animation's frames, in MB.
    pub(crate) animation_mb: usize,
    /// One malloc arena for all threads.
    pub(crate) one_arena: bool,
    pub(crate) tooltip: &'static str,
}

/// The settings that a start option (--layout, --random, --fade) set for this window only. A save
/// writes the values read from the file in their place, until the window changes them. The save
/// takes out a setting the window changed, so it sits behind a mutex, as `save` takes the settings
/// unchanged.
#[derive(Debug, Default)]
pub struct StartOnly(std::sync::Mutex<Vec<StartOnlyLine>>);

impl PartialEq for StartOnly {
    fn eq(&self, other: &Self) -> bool {
        // The same mutex would be locked twice.
        std::ptr::eq(self, other)
            || *lock_even_if_poisoned(&self.0) == *lock_even_if_poisoned(&other.0)
    }
}

/// Of the settings file: the line that a start option made, and the line read from the file before
/// it.
#[derive(Debug, PartialEq)]
struct StartOnlyLine {
    started: String,
    read: String,
}

/// Saved at exit, in points. The position is not kept on Wayland, where apps cannot see or set it.
#[derive(Debug, Default, PartialEq)]
pub struct WindowState {
    pub size: Option<egui::Vec2>,
    pub position: Option<egui::Pos2>,
    pub maximized: bool,
}

impl WindowState {
    pub fn parse(state: &str) -> Self {
        let pair = |key| {
            let (a, b) = state_value(state, key)?.split_once(',')?;
            let (a, b) = (a.parse::<f32>().ok()?, b.parse::<f32>().ok()?);
            // A NaN fails the comparison too.
            let fits = |v: f32| v.abs() <= MOST_WINDOW_COORDINATE;
            (fits(a) && fits(b)).then_some((a, b))
        };
        WindowState {
            size: pair("window_size")
                .filter(|&(w, h)| w >= 200.0 && h >= 150.0)
                .map(|(w, h)| egui::vec2(w, h)),
            position: pair("window_position").map(|(x, y)| egui::pos2(x, y)),
            maximized: state_value(state, "maximized") == Some("true"),
        }
    }

    pub fn to_text(&self) -> String {
        let mut text = format!("maximized={}\n", self.maximized);
        if let Some(s) = self.size {
            text += &format!("window_size={},{}\n", s.x, s.y);
        }
        if let Some(p) = self.position {
            text += &format!("window_position={},{}\n", p.x, p.y);
        }
        text
    }
}

/// A colour (sRGB), written as #rrggbb in the config.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgb(pub [u8; 3]);

impl std::str::FromStr for Rgb {
    type Err = ();
    fn from_str(text: &str) -> Result<Self, ()> {
        let hex = text.trim_start_matches('#');
        let [_, r, g, b] = u32::from_str_radix(hex, 16).map_err(drop)?.to_be_bytes();
        (hex.len() == 6).then_some(Rgb([r, g, b])).ok_or(())
    }
}

impl std::fmt::Display for Rgb {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let [r, g, b] = self.0;
        write!(f, "#{r:02x}{g:02x}{b:02x}")
    }
}

/// Of a file or folder of Glimt's own, which `file_io::remove_own` takes. Only this module makes
/// one, in the functions that name Glimt's own files and folders, so no other module can give a
/// file of the user's, or a job log, to be removed as one of Glimt's own.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct OwnPath(PathBuf);

impl OwnPath {
    #[cfg(all(test, feature = "marks"))]
    pub(crate) fn in_a_test(path: &Path) -> OwnPath {
        OwnPath(path.to_path_buf())
    }
}

impl std::ops::Deref for OwnPath {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for OwnPath {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

config! {
    preload: usize = DEFAULT_PRELOAD,
    /// Seconds between images.
    slideshow_delay: u64 = DEFAULT_SLIDESHOW_DELAY,
    /// Start in it when no folder is given on the command line.
    remember_folder: bool = false,
    /// File → Open Recent's list. When this is off, no list is written and the one kept is deleted.
    keep_recent: bool = true,
    /// When this is off, a file is deleted for good.
    delete_to_trash: bool = true,
    /// Ask before deleting permanently.
    confirm_delete: bool = true,
    /// Ask before moving to the trash.
    confirm_trash: bool = true,
    /// The Delete key deletes (Ctrl+D always does).
    delete_key: bool = true,
    slideshow_random: bool = false,
    /// Zoom to fit also enlarges images smaller than the window (Geeqie: "Allow enlargement").
    enlarge_small_images: bool = true,
    /// From the first image after the last. When this is off, it stops there.
    slideshow_repeat: bool = true,
    /// Off, short or long, as an index into FADES.
    slideshow_fade: usize = 1,
    /// How many images are shown at once (View → Layout): "1", "2x1", "1x2" or "2x2" (columns ×
    /// rows).
    layout: String = String::from("1"),
    /// The layouts whose slideshow changes one image at a time, round the panes, separated by
    /// commas. The other layouts change all their images together.
    slideshow_one_image_at_a_time: String = String::new(),
    /// In layouts with several panes, each image's file name in its pane.
    pane_names: bool = false,
    /// Animated GIF and WebP files play (A). When this is off, the first frame is shown.
    animate: bool = true,
    /// Embedded ICC profiles are converted to sRGB, or to the screen profile.
    color_management: bool = true,
    /// The ICC profile file chosen in Preferences. When it is empty, the screen is taken to be
    /// sRGB.
    screen_profile: String = String::new(),
    /// From colord, before `screen_profile` when there is one (Geeqie's "Use system screen profile
    /// if available").
    use_desktop_profile: bool = true,
    /// For images that have none: srgb, adobe, p3 or an ICC file.
    input_profile: String = "srgb".to_owned(),
    /// An image's own ICC profile (or Adobe RGB from its EXIF) counts. When this is off, the input
    /// profile is used for every image.
    use_image_profile: bool = true,
    /// How colours outside the target are brought in: perceptual, relative, saturation or absolute.
    /// Only profiles with tables for it (LUT profiles) tell them apart.
    rendering_intent: String = "perceptual".to_owned(),
    /// A translation's code (nb, pt_BR), a language's code (pt), or "en". When it is empty, the
    /// system's language is used.
    language: String = String::new(),
    /// Marks and stars in the file list and overlay (marks feature).
    show_marks: bool = true,
    /// The user's own, replacing the defaults of those actions (Preferences).
    keys: Keys = Keys::default(),
    /// Listen for `glimt --remote` commands.
    remote_control: bool = true,
    /// Stars are also written as xmp:Rating to `<file>.xmp` sidecars, for darktable and digiKam.
    write_xmp_stars: bool = false,
    /// Stars in `<file>.xmp` sidecars and inside the images are shown for the files that have none
    /// in Glimt.
    read_xmp_stars: bool = false,
    /// Make XMP sidecars for the images of a folder when it is opened, from what is inside them
    /// (the file types chosen in Check Sidecars, on local disks that stay in the computer).
    make_missing_sidecars: bool = false,
    /// The file list holds the images of all subfolders too, with their folders in the name. The
    /// top folders show while the tree is read.
    include_subfolders: bool = false,
    slideshow_subfolders: bool = false,
    /// Write the view's rotation into the JPEG when going to another image.
    save_orientation: bool = false,
    /// 0–100, when a lossy WebP is saved again after turning it.
    webp_quality: u8 = 90,
    /// 0–100, of a cropped JPEG.
    jpeg_quality: u8 = 92,
    /// Zoom and position stay when going to another image, instead of fitting it.
    keep_zoom: bool = false,
    /// How an image that is not zoomed fills the view: whole, width, height or fill, which covers
    /// the whole view and cuts the image at the sides. An index into FITS.
    fit_mode: u8 = 0,
    /// When this is off, the wheel goes to the next or previous image, as in Geeqie.
    wheel_zoom: bool = true,
    /// In the file list (T).
    thumbnails: bool = true,
    /// Write new thumbnails to the shared cache (~/.cache/thumbnails), as file managers do.
    save_thumbnails: bool = true,
    /// On the right (Ctrl+K). It is off by default, because reading EXIF costs a little for each
    /// image.
    info_panel: bool = false,
    /// On the right (Shift+S), with folders to copy or move the selected files to.
    sort_manager: bool = false,
    /// The sort manager moves the files. When this is off, it copies them.
    sort_manager_moves: bool = false,
    /// Folders as a tree from / (Ctrl+T) instead of the subfolders of the current one.
    folder_tree: bool = false,
    toolbar: bool = true,
    /// When it is off, the bar shows only while a file job takes more than a moment.
    status_bar: bool = true,
    /// For all threads: much less memory, and decoding is up to about 8 % slower. It is read only
    /// at startup, because glibc must be set before threads start. It is glibc's M_ARENA_MAX, so
    /// with another C library or allocator it is ignored.
    one_malloc_arena: bool = true,
    /// Images decoded at once, at most the number of cores. It is read at startup.
    decode_threads: usize = 4,
    /// Saving, balanced or full, as an index into CPU_LEVELS.
    cpu_use: usize = 1,
    /// For the frames of an animation.
    animation_mb: usize = 128,
    /// For an added format's program. Java for microscope files may need more than the default.
    added_format_memory_mb: usize = crate::images::added_formats::DEFAULT_MEMORY_MB,
    /// Above the folder list.
    path_bar: bool = true,
    /// Restore the window's size, position and maximized state at startup.
    remember_window: bool = true,
    // The High Contrast theme while the desktop asks for high contrast (GNOME, KDE).
    follow_contrast: bool = true,
    // The size of the menus, lists and text, in percent, times the desktop's text size if followed
    // (GNOME's Large Text and text scaling).
    ui_scale: u32 = 100,
    follow_text_scale: bool = true,
    // Import Lightroom Catalog writes each image's keywords into its XMP sidecar.
    lightroom_keywords: bool = true,
    /// While in full screen.
    inhibit_screensaver: bool = true,
    /// A template of %name%, %path%, %folder%, %app% and %id%. When it is empty, the title is
    /// "image name - Glimt".
    window_title: String = String::new(),
    /// Size and date columns in the file list, as in Geeqie.
    file_details: bool = false,
    /// A thin pulsing line at the bottom of the file list while a folder is read.
    activity_line: bool = true,
    /// Keep the list of each folder or tree read whole in ~/.cache/glimt/lists, so that it shows at
    /// once when the place is opened again, while it is read again (`saved_list`).
    remember_file_lists: bool = false,
    sort: Sort = Sort::Name,
    sort_ascending: bool = true,
    sort_case_sensitive: bool = true,
    /// Small, medium or large, as an index.
    toolbar_icons: usize = 0,
    /// View → Filter: none, greyscale, inverted or contrast, as an index into colour::FILTERS.
    view_filter: usize = 0,
    search_bar: bool = true,
    /// Name, position and a few EXIF fields over the image in full screen (I), as Geeqie's image
    /// overlay.
    full_screen_info: bool = true,
    full_screen_info_template: String = FULL_SCREEN_INFO_TEMPLATE.to_owned(),
    /// In the corner of the image (K): off, rgb or brightness, as an index.
    histogram: u8 = 0,
    /// Logarithmic (J), which shows the small counts better.
    histogram_log: bool = false,
    /// Small (96×72), medium (128×96) or large (192×144, from the freedesktop "large" cache), as an
    /// index.
    thumbnail_size: u8 = 0,
    /// Under each thumbnail of a grid: the icon grid, the grid in the image area and pan view.
    /// Without it the cells are shorter, so more rows fit.
    grid_names: bool = true,
    /// The file list as a grid of thumbnails (Ctrl+I) instead of rows.
    icon_grid: bool = false,
    /// Colour behind the image (sRGB).
    background: Rgb = Rgb([0, 0, 0]),
    /// Behind transparent images, where the background shows otherwise.
    checkerboard: bool = false,
    /// A blurred, dark copy of the image behind it, in place of the background colour.
    blurred_background: bool = false,
    /// Window → Projector shows a ring on the projector where the pointer is over the image.
    projector_pointer: bool = true,
    /// Previous and Next at the sides of the image, and the zoom in full screen, while the pointer
    /// moves over the image.
    image_buttons: bool = true,
    /// In full screen while the mouse is still, unless work goes on.
    hide_pointer: bool = true,
    /// A built-in theme, or a file in `$XDG_CONFIG_HOME/glimt/themes`. "Desktop" follows the
    /// desktop's light or dark style.
    theme: String = String::from("Dark"),
    /// Like fzf. When this is off, the search field finds names by regular expression, as Geeqie's
    /// file filter does.
    fuzzy_search: bool = true,
    /// For the regular expression.
    search_case_sensitive: bool = false,
    /// Re-read the folder when files are added, removed or renamed.
    auto_refresh: bool = true,
    /// By their EXIF orientation (Geeqie: "Auto rotate image using Exif information").
    auto_rotate: bool = true,
    /// In the Types menu in the status bar and View → File Types, as the two below.
    list_images: bool = true,
    list_raw: bool = true,
    /// Files and folders whose names start with a dot.
    show_hidden: bool = false,
    /// With the video feature.
    list_videos: bool = true,
    /// The video feature's command line. When it is empty, the default application plays the video.
    video_player: String = String::new(),
    /// The print dialog's choices: the printer chosen last (print::PDF_FILE for a PDF file, empty
    /// while none was chosen) and the paper (a value of print::PAPERS).
    print_printer: String = String::new(),
    print_paper: String = String::from("A4"),
    /// "auto", "portrait" or "landscape". With "auto", a wide image alone on its page goes
    /// landscape.
    print_orientation: String = String::from("auto"),
    print_caption: bool = true,
    /// Under each printed image, as the full screen info's template (%name%, EXIF fields,
    /// %keywords% …).
    print_caption_template: String = String::from("%name%"),
    /// 1, or a contact sheet of 2 to 20 (print::PER_PAGE).
    print_per_page: usize = 1,
    /// In millimetres.
    print_margin: u32 = 10,
    /// With one image on a page, its size in per cent of the room it has.
    print_scale: u32 = 100,
    /// Each image fills its box, cut to it, instead of fitting in it.
    print_fill: bool = false,
    /// At the top and the bottom of every printed page. %page% and %pages% number the pages.
    print_header: String = String::new(),
    print_footer: String = String::new(),
    /// Turned on the long edge, where the printer can.
    print_two_sided: bool = false,
    /// Once a day, whether glimt.pario.no names a newer version (Help → Check for Updates… works
    /// also with this off).
    check_for_updates: bool = false,
    /// The day of the last daily check, as YYYY-MM-DD in UTC.
    last_update_check: String = String::new(),
    /// The newer version whose offer the user dismissed in the status bar, as X.Y.Z.
    dismissed_update_version: String = String::new(),
    /// The file types that Check Sidecars checks or leaves out other than it does by itself, which
    /// is to check RAW files and no others, such as "NEF JPEG".
    check_sidecars_types: String = String::new(),
}

impl Config {
    fn parse(text: &str) -> Self {
        let mut c = Config::default();
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            if let Some((key, value)) = old_names_mapped(key.trim(), value.trim(), text) {
                c.set(key, &value);
            }
        }
        c.preload = c.preload.min(20);
        c.decode_threads = c.decode_threads.clamp(1, 8);
        c.cpu_use = c.cpu_use.min(CPU_LEVELS.len() - 1);
        c.slideshow_fade = c.slideshow_fade.min(FADES.len() - 1);
        c.fit_mode = c.fit_mode.min(3);
        if !print::PER_PAGE.iter().any(|p| p.0 == c.print_per_page) {
            c.print_per_page = 1;
        }
        c.print_margin = c.print_margin.min(50);
        c.print_scale = c.print_scale.clamp(10, 100);
        c.animation_mb = c.animation_mb.clamp(8, 1024);
        c.added_format_memory_mb = c.added_format_memory_mb.clamp(512, 65536);
        c.ui_scale = c.ui_scale.clamp(50, 300);
        c.histogram = c.histogram.min(2);
        c.thumbnail_size = c.thumbnail_size.min(2);
        c.webp_quality = c.webp_quality.min(100);
        c.jpeg_quality = c.jpeg_quality.clamp(1, 100);
        c.slideshow_delay = c.slideshow_delay.clamp(1, MAX_SLIDESHOW_DELAY);
        c.toolbar_icons = c.toolbar_icons.min(2);
        c.view_filter = c.view_filter.min(3);
        unknown_choices_reset(&mut c);
        old_default_template_mapped(&mut c);
        c
    }

    /// With what is wrong in `text`, line by line: a line that is not key=value, a setting that
    /// does not exist or is set twice, a value that cannot be read, is out of range or is not one
    /// of its choices, or an own key that no build can use. Empty lines and lines starting with #
    /// are left alone.
    pub fn parse_checked(text: &str) -> (Self, Vec<String>) {
        let config = Config::parse(text);
        let used = config.to_text();
        let used = |key: &str| value_in(&used, key);
        let lines: Vec<(usize, &str)> = (text.lines().enumerate())
            .map(|(n, l)| (n + 1, l.trim()))
            .filter(|(_, l)| !l.is_empty() && !l.starts_with('#'))
            .collect();
        let mut problems = Vec::new();
        for (k, &(n, line)) in lines.iter().enumerate() {
            let Some((key, value)) = line.split_once('=') else {
                problems.push(format!("line {n}: “{line}” is not setting=value"));
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            // An old name is checked as the new one, and passed over when the new one is there.
            let Some((now, value)) = old_names_mapped(key, value, text) else {
                continue;
            };
            let value = value.as_str();
            // A line of an old key counts as its new key, unless it is passed over.
            let has_key = |&(_, l): &(usize, &str)| {
                let read_as_now = |(o, _): (&str, &str)| {
                    old_names_mapped(o.trim(), "", text).is_some_and(|(o, _)| o == now)
                };
                l.split_once('=').is_some_and(read_as_now)
            };
            let again = lines[..k].iter().any(has_key);
            let later = lines[k + 1..].iter().any(has_key);
            let mut alone = Config::default();
            let set = alone.set(now, value);
            old_default_template_mapped(&mut alone);
            match set {
                None => problems.push(format!("line {n}: there is no setting {key}")),
                Some(false) => problems.push(format!(
                    "line {n}: {key}={value} is not a value it takes; {} is used",
                    used(now)
                )),
                Some(true) if again => {
                    problems.push(format!("line {n}: {key} is set again; the last is used"));
                }
                // When the setting is set again later, that later line is the one checked.
                Some(true) if later => {}
                Some(true) if now == "slideshow_one_image_at_a_time" => {
                    for layout in unknown_layouts(value) {
                        problems.push(format!(
                            "line {n}: {layout} in {key} is not a layout Glimt knows; \
                             it is kept and not used"
                        ));
                    }
                }
                Some(true)
                    if now == "language"
                        && !value.is_empty()
                        && !crate::support::lang::is_language(value) =>
                {
                    problems.push(format!(
                        "line {n}: {key}={value} is not a language Glimt has; English is used"
                    ));
                }
                Some(true) if now == "keys" => {
                    for item in alone.keys.unusable_items() {
                        problems.push(format!(
                            "line {n}: {item} in keys is not an action and a key Glimt knows; \
                             it is kept and not used"
                        ));
                    }
                }
                Some(true) => {
                    let wanted = value_in(&alone.to_text(), now);
                    let wrong = match choices().iter().any(|c| c.0 == now) {
                        true => "is not a value it takes",
                        false => "is out of range",
                    };
                    // An empty value, such as language's, is the default.
                    let used_now = Some(used(now)).filter(|u| !u.is_empty());
                    if wanted != used(now) {
                        problems.push(format!(
                            "line {n}: {key}={value} {wrong}; {} is used",
                            used_now.unwrap_or_else(|| "the default".to_owned())
                        ));
                    }
                }
            }
        }
        (config, problems)
    }

    /// With what is wrong in the file: its lines, or that it cannot be read.
    pub fn load_checked() -> (Self, Vec<String>) {
        let read = config_path().map(|p| read_lossy(&p));
        let (config, problems) = match read {
            // A byte that is not UTF-8 (a path in another encoding) does not cost the rest.
            Some(Ok(text)) => Self::parse_checked(&text),
            Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => (
                Config::default(),
                vec![format!("cannot be read ({e}); the defaults are used")],
            ),
            _ => (Config::default(), Vec::new()),
        };
        *lock_even_if_poisoned(&LAST_SAVED_TEXT) = config.to_text();
        (config, problems)
    }

    /// The layout, random order and fade that the start options ask for. The saves go on writing
    /// what these settings were before, until the window changes them, so a script's start does not
    /// change the starts after it.
    pub fn change_for_this_start_only(
        &mut self,
        layout: Option<&str>,
        random: bool,
        fade: Option<usize>,
    ) {
        let read = self.to_text();
        if let Some(layout) = layout {
            self.layout = layout.to_owned();
        }
        self.slideshow_random |= random;
        if let Some(fade) = fade {
            self.slideshow_fade = fade;
        }
        let changed = start_only_lines(&read, &self.to_text());
        lock_even_if_poisoned(&self.start_only.0).extend(changed);
    }

    /// As `to_text`, with each setting that a start option set and that the window has not changed
    /// since as it was read.
    fn text_to_save(&self) -> String {
        without_start_only(
            &self.to_text(),
            &mut lock_even_if_poisoned(&self.start_only.0),
        )
    }

    /// Only the settings this window changed go over the file, and the others keep what other
    /// windows wrote meanwhile. Locked settings are never written.
    pub fn save(&self) {
        if locked() {
            return;
        }
        if let Some(p) = config_path() {
            let ours = self.text_to_save();
            // In the background, because each toggle in a menu saves, and the file's sync must not
            // hold the window.
            write_later(move || {
                if let Err(e) = write_settings(&p, &ours, &LAST_SAVED_TEXT) {
                    save_failed(crate::tf!(
                        "Could not save {name}: {e}",
                        name = escaped_name(p),
                        e
                    ));
                }
            });
        }
    }
}

/// `ours`, merged with what other windows wrote in the file, and recorded in `last_saved` once they
/// are written. A write that fails leaves `last_saved` as it was, so the next save writes this
/// window's changes again. The saves run one after another in one thread, so `last_saved` is what
/// the file last got from this window.
fn write_settings(
    path: &Path,
    ours: &str,
    last_saved: &std::sync::Mutex<String>,
) -> std::io::Result<()> {
    let before = lock_even_if_poisoned(last_saved).clone();
    let merge = |on_disk: &[u8]| {
        let on_disk = String::from_utf8_lossy(on_disk);
        (merged(ours, &before, &on_disk).into_bytes(), ())
    };
    // A file that cannot be read is not written over, because every setting would be lost.
    edit_shared(path, merge)?;
    *lock_even_if_poisoned(last_saved) = ours.to_owned();
    Ok(())
}

/// `$XDG_CONFIG_HOME/glimt/config`, otherwise `~/.config/glimt/config`.
pub fn config_path() -> Option<PathBuf> {
    xdg_file("XDG_CONFIG_HOME", ".config", "config")
}

/// `$XDG_CONFIG_HOME/glimt/keywords`, with a path such as "Places|Norway|Oslo" on each line.
pub fn keyword_tree_path() -> Option<PathBuf> {
    xdg_file("XDG_CONFIG_HOME", ".config", "keywords")
}

/// `$XDG_CONFIG_HOME/glimt/sort-folders`, the sort manager's folders, one on each line.
pub fn sort_folders_path() -> Option<PathBuf> {
    xdg_file("XDG_CONFIG_HOME", ".config", "sort-folders")
}

/// Read as bytes, so a folder name that is not UTF-8 is kept.
pub fn sort_folders_from(text: &[u8]) -> Vec<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    (text.split(|&b| b == b'\n'))
        .filter(|l| !l.is_empty())
        .map(|l| PathBuf::from(std::ffi::OsStr::from_bytes(l)))
        .collect()
}

/// A name with a line break cannot be kept in it.
pub fn sort_folders_text(dirs: &[PathBuf]) -> Vec<u8> {
    let mut text = Vec::new();
    for d in dirs {
        if fits_on_a_line(d) {
            text.extend(d.as_os_str().as_encoded_bytes());
            text.push(b'\n');
        }
    }
    text
}

/// `on_disk` with `add` added and `remove` taken out. The change is applied to the file as it is
/// now, so folders that another window added meanwhile stay.
pub fn sort_folders_changed(
    mut on_disk: Vec<PathBuf>,
    add: Option<&Path>,
    remove: Option<&Path>,
) -> Vec<PathBuf> {
    on_disk.retain(|d| Some(d.as_path()) != remove);
    if let Some(add) = add.filter(|a| !on_disk.iter().any(|d| d == a)) {
        on_disk.push(add.to_path_buf());
    }
    on_disk
}

/// `$XDG_STATE_HOME/glimt/state`, otherwise `~/.local/state/glimt/state`.
pub fn state_path() -> Option<OwnPath> {
    xdg_file("XDG_STATE_HOME", ".local/state", "state").map(OwnPath)
}

/// `$XDG_STATE_HOME/glimt/recent`, File → Open Recent's folders and collections, newest first, one
/// on each line. The windows share it.
pub fn recent_path() -> Option<OwnPath> {
    xdg_file("XDG_STATE_HOME", ".local/state", "recent").map(OwnPath)
}

/// `$XDG_CACHE_HOME/glimt/lists`.
pub(crate) fn saved_lists_dir() -> Option<OwnPath> {
    xdg_file("XDG_CACHE_HOME", ".cache", "lists").map(OwnPath)
}

/// Named by the hash of its key, in hex, in `saved_lists_dir`.
pub(crate) fn saved_list_file(hash: &[u8; 16]) -> Option<OwnPath> {
    let name: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    Some(OwnPath(saved_lists_dir()?.0.join(name)))
}

/// Where Glimt 0.95 and older kept the marks: `$XDG_STATE_HOME/glimt/marks`, the folder for state
/// that can be made again, which marks cannot.
#[cfg(feature = "marks")]
pub(crate) fn old_marks_file() -> Option<OwnPath> {
    xdg_file("XDG_STATE_HOME", ".local/state", "marks").map(OwnPath)
}

/// `$XDG_STATE_HOME/glimt/sharing`, which holds what File → Copy for Sharing left out last time
/// (`shared_copy::LeftOut`), one word on each line. The windows share it.
pub fn sharing_path() -> Option<PathBuf> {
    xdg_file("XDG_STATE_HOME", ".local/state", "sharing")
}

/// Read as bytes, because a name need not be UTF-8.
pub fn parse_recent(text: &[u8]) -> Vec<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    (text.split(|&b| b == b'\n'))
        .filter(|l| !l.is_empty())
        .map(|l| std::ffi::OsStr::from_bytes(l).into())
        .take(MAX_RECENT)
        .collect()
}

/// `recent` with `path` first, once, and no more than MAX_RECENT paths. A name with a line break in
/// it is left out.
pub fn add_recent(recent: &[PathBuf], path: &Path) -> Vec<PathBuf> {
    (fits_on_a_line(path).then(|| path.to_path_buf()).into_iter())
        .chain(recent.iter().filter(|p| *p != path).cloned())
        .take(MAX_RECENT)
        .collect()
}

/// A name with a line break cannot be kept on a line, so it is left out.
pub fn recent_text(recent: &[PathBuf]) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    (recent.iter())
        .filter(fits_on_a_line)
        .flat_map(|p| [p.as_os_str().as_bytes(), b"\n"].concat())
        .collect()
}

fn xdg_file(var: &str, home_fallback: &str, name: &str) -> Option<PathBuf> {
    Some(xdg_dir(var, home_fallback, "glimt")?.join(name))
}

/// The folder `app` under the XDG folder `var` (such as XDG_DATA_HOME), or under `home_fallback` in
/// the home. In a Flatpak the XDG folders point into the sandbox, so the host's own come from
/// HOST_XDG_*. The shared thumbnail cache and the trash are the host's.
pub fn host_xdg_dir(var: &str, home_fallback: &str, app: &str) -> Option<PathBuf> {
    let flatpak = crate::files::external::in_flatpak();
    xdg_dir(&host_var(var, flatpak), home_fallback, app)
}

/// The variable that names the host's XDG folder: HOST_ before it in a Flatpak.
fn host_var(var: &str, flatpak: bool) -> String {
    match flatpak {
        true => format!("HOST_{var}"),
        false => var.to_owned(),
    }
}

pub fn xdg_dir(var: &str, home_fallback: &str, app: &str) -> Option<PathBuf> {
    // Tests have a home of their own, or an App made in a test would remove the user's recent list.
    #[cfg(test)]
    return {
        let _ = var;
        Some(test_home().join(home_fallback).join(app))
    };
    #[cfg(not(test))]
    return xdg_base(
        std::env::var_os(var),
        std::env::var_os("HOME"),
        home_fallback,
    )
    .map(|base| base.join(app));
}

/// From an XDG variable's value `set`, or else `home` joined with `home_fallback`. A relative
/// folder is ignored, as the XDG spec says. An empty $XDG_DATA_HOME would otherwise be the current
/// folder, where a downloaded folder could hold tools and added formats.
fn xdg_base(
    set: Option<std::ffi::OsString>,
    home: Option<std::ffi::OsString>,
    home_fallback: &str,
) -> Option<PathBuf> {
    (set.map(PathBuf::from))
        .filter(|p| p.is_absolute())
        .or_else(|| home.map(|h| PathBuf::from(h).join(home_fallback)))
        .filter(|p| p.is_absolute())
}

/// Under the temporary folder, for every XDG folder. There is one for every run, so what a test
/// leaves there is never more than one tree. The files in it have names of their own.
#[cfg(test)]
pub fn test_home() -> PathBuf {
    std::env::temp_dir().join("glimt-test-home")
}

/// For a path or a value in one of Glimt's own files. Text with a line break would be read back as
/// two lines, the second of them perhaps taken for a key of its own. Every writer of a file of
/// lines leaves such text out through this one check, and
/// `every_file_of_lines_keeps_line_breaks_out` names the test of each file.
pub fn fits_on_a_line(text: &(impl AsRef<std::ffi::OsStr> + ?Sized)) -> bool {
    !text.as_ref().as_encoded_bytes().contains(&b'\n')
}

/// Takes the others out of `paths`, so that a mark or a collection entry is refused at once rather
/// than left out of the file at its next save. Returns the notice that says how many, or `None`.
pub fn keep_those_that_fit_on_a_line(paths: &mut Vec<PathBuf>) -> Option<Failure> {
    let before = paths.len();
    paths.retain(fits_on_a_line);
    left_out_for_line_breaks(before - paths.len())
}

/// The notice for so many files, or `None` for none.
pub fn left_out_for_line_breaks(left_out: usize) -> Option<Failure> {
    let files = crate::support::format::count(left_out, "file");
    (left_out > 0).then(|| {
        Failure::from(crate::tf!(
            "{files} left out: a name with a line break cannot be kept",
            files
        ))
    })
}

/// For the window state. Empty when `dir` does not fit on a line.
pub fn last_folder_line(dir: &Path) -> String {
    match fits_on_a_line(dir) {
        true => format!("{LAST_FOLDER}={}\n", dir.to_string_lossy()),
        false => String::new(),
    }
}

/// Also under the key that Glimt 0.106 and older wrote.
pub fn parse_last_folder(state: &str) -> Option<PathBuf> {
    (state_value(state, LAST_FOLDER).or_else(|| state_value(state, OLD_LAST_FOLDER)))
        .map(PathBuf::from)
}

/// The new key of an old one (`OLD_SETTING_KEYS`), and any other key as it is.
fn key_now(key: &str) -> &str {
    (OLD_SETTING_KEYS.iter())
        .find(|(old, _)| *old == key)
        .map_or(key, |(_, new)| new)
}

/// A line `key`=`value` of the settings file `text` under the names that this Glimt reads: an old
/// key or value of an older Glimt, and an old action's name in `keys`. `None` for an old key when
/// `text` also holds its new key, which counts then. This is the one place an old name is read, and
/// `Config::parse`, `parse_checked` and the save's `merged` all read the file through it.
fn old_names_mapped<'a>(key: &'a str, value: &str, text: &str) -> Option<(&'a str, String)> {
    let now = key_now(key);
    let has_new_key = |l: &str| l.split_once('=').is_some_and(|(k, _)| k.trim() == now);
    if now != key && text.lines().any(has_new_key) {
        return None;
    }
    let value = (OLD_SETTING_VALUES.iter())
        .find(|(k, old, _)| *k == now && *old == value)
        .map_or(value, |(_, _, new)| new);
    let value = match now {
        "keys" => crate::ui::actions::old_action_names_mapped(value),
        _ => value.to_owned(),
    };
    Some((now, value))
}

/// Each line of the settings file through `old_names_mapped`, without the line of an old key whose
/// new key it holds too. Other lines, such as comments, stay as they are.
fn with_old_names_mapped(text: &str) -> String {
    let line = |l: &str| match l.split_once('=') {
        Some((key, value)) => match old_names_mapped(key.trim(), value.trim(), text)? {
            (now, new) if now == key.trim() && new == value.trim() => Some(format!("{l}\n")),
            (now, new) => Some(format!("{now}={new}\n")),
        },
        None => Some(format!("{l}\n")),
    };
    text.lines().filter_map(line).collect()
}

/// Of the first line of `key` in the window state's text.
fn state_value<'a>(state: &'a str, key: &str) -> Option<&'a str> {
    state.lines().find_map(|l| {
        l.strip_prefix(key)?
            .strip_prefix('=')
            .filter(|v| !v.is_empty())
    })
}

/// The settings that take one of a few values named outside `NAMED`, each with the values of the
/// table it is read by. They are written by name, so their order does not count. `Config::parse`
/// puts a value they do not take back to its default, and the frozen names are taken from here.
fn choices() -> [(&'static str, Vec<&'static str>); 9] {
    use crate::features::print::{ORIENTATIONS, PAPERS};
    use crate::support::lang::{ENGLISH, LANGUAGES};
    let layouts = crate::viewer::view::LAYOUTS.map(|l| l.0).to_vec();
    [
        ("sort", crate::model::listing::SORTS.map(|s| s.1).to_vec()),
        ("layout", layouts.clone()),
        // This setting is a list of layouts, separated by commas.
        ("slideshow_one_image_at_a_time", layouts),
        (
            "rendering_intent",
            crate::images::colour::INTENTS.map(|i| i.0).to_vec(),
        ),
        ("print_paper", PAPERS.map(|p| p.0).to_vec()),
        ("print_orientation", ORIENTATIONS.map(|o| o.0).to_vec()),
        ("theme", crate::ui::theme::BUILT_IN.map(|t| t.0).to_vec()),
        (
            "language",
            (LANGUAGES.iter().map(|l| l.0)).chain([ENGLISH]).collect(),
        ),
        (
            "input_profile",
            crate::images::colour::INPUT_PROFILES.map(|p| p.0).to_vec(),
        ),
    ]
}

/// The full screen info's template is the default of now when the file holds that of Glimt 0.95 and
/// older (`OLD_FULL_SCREEN_INFO_TEMPLATE`), which the user never changed. A template of the user's
/// own keeps its old fields, which no longer fill.
fn old_default_template_mapped(c: &mut Config) {
    if c.full_screen_info_template == OLD_FULL_SCREEN_INFO_TEMPLATE {
        c.full_screen_info_template = FULL_SCREEN_INFO_TEMPLATE.to_owned();
    }
}

/// For the settings of `choices()`, as `Config::parse` clamps a number into its range.
/// `parse_checked` then tells the line, and the window never falls back to another value without a
/// word.
fn unknown_choices_reset(c: &mut Config) {
    let text = c.to_text();
    let defaults = Config::default().to_text();
    for (key, values) in choices() {
        if !takes(key, &value_in(&text, key), &values) {
            c.set(key, &value_in(&defaults, key));
        }
    }
}

/// For a setting of `choices()` and its `values`.
fn takes(key: &str, value: &str, values: &[&str]) -> bool {
    match key {
        // Sort is read into its own type, which takes only its values. A theme may also be a file
        // of the user's own. A language that this Glimt does not have, such as one a later Glimt
        // has, shows English (`lang::ENGLISH`), and the value is kept.
        "sort" | "theme" | "language" => true,
        // A list of layouts keeps the ones a later Glimt has, so that a save keeps them in the
        // file. `parse_checked` tells them, and the slideshow does not use them.
        "slideshow_one_image_at_a_time" => true,
        // An ICC file of the user's own is named by its path. An empty one is sRGB.
        "input_profile" => {
            values.contains(&value) || value.is_empty() || Path::new(value).is_absolute()
        }
        _ => values.contains(&value),
    }
}

/// The entries of the list `value` that are not in `LAYOUTS`.
fn unknown_layouts(value: &str) -> impl Iterator<Item = &str> {
    let layouts = crate::viewer::view::LAYOUTS;
    (value.split(',')).filter(move |l| !l.is_empty() && !layouts.iter().any(|known| known.0 == *l))
}

/// As the code holds it: a name becomes its place in its list, and other values stay as given.
fn by_number(key: &str, value: &str) -> String {
    let names = NAMED.iter().find(|n| n.0 == key).map(|n| n.1);
    let place = names.and_then(|names| names.iter().position(|n| n.eq_ignore_ascii_case(value)));
    place.map_or_else(|| value.to_owned(), |k| k.to_string())
}

/// As the file holds it: the name of a numbered choice.
fn by_name(key: &str, value: String) -> String {
    let names = NAMED.iter().find(|n| n.0 == key).map(|n| n.1);
    match names.zip(value.parse::<usize>().ok()) {
        Some((names, k)) if k < names.len() => names[k].to_owned(),
        _ => value,
    }
}

/// A byte that is not UTF-8 (a path in another encoding) becomes the replacement character. A save
/// reads the settings file this way too, because it merges into it.
fn read_lossy(path: &Path) -> std::io::Result<String> {
    Ok(String::from_utf8_lossy(&crate::images::decode::read_limited(path)?).into_owned())
}

/// In key=value lines, as `to_text` writes them.
fn value_in(text: &str, key: &str) -> String {
    let line = text
        .lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix('='));
    line.unwrap_or_default().to_owned()
}

pub fn lock() {
    #[cfg(test)]
    crate::support::test_support::shared_setting_set(!locked());
    SETTINGS_LOCKED.store(true, std::sync::atomic::Ordering::Relaxed);
}

pub fn locked() -> bool {
    SETTINGS_LOCKED.load(std::sync::atomic::Ordering::Relaxed)
}

/// For `test_support::SharedSettingsChanged`, after a test that locked the settings.
#[cfg(test)]
pub(crate) fn unlock() {
    crate::support::test_support::shared_setting_set(locked());
    SETTINGS_LOCKED.store(false, std::sync::atomic::Ordering::Relaxed);
}

/// The lines that differ between `read` and `changed`, both written by `to_text`, so that their
/// lines come in the same order.
fn start_only_lines(read: &str, changed: &str) -> Vec<StartOnlyLine> {
    (read.lines().zip(changed.lines()))
        .filter(|(read, started)| read != started)
        .map(|(read, started)| StartOnlyLine {
            started: started.to_owned(),
            read: read.to_owned(),
        })
        .collect()
}

/// `ours` (written by `to_text`) with the line read in place of each line that a start option made
/// and that is still as it made it. A setting that the window changed since is taken out of
/// `start_only`, so that it is saved from then on, also when it is changed back.
fn without_start_only(ours: &str, start_only: &mut Vec<StartOnlyLine>) -> String {
    start_only.retain(|kept| ours.lines().any(|l| l == kept.started));
    let line = |l: &str| match start_only.iter().find(|kept| kept.started == l) {
        Some(kept) => kept.read.clone(),
        None => l.to_owned(),
    };
    ours.lines().map(|l| line(l) + "\n").collect()
}

/// `ours` (key=value lines), except that where a value is as this window `saved` it, the one
/// `on_disk` is kept, because another window may have changed that setting since. The result keeps
/// the file's own order, its comments and blank lines, with the settings it lacks after them.
/// Settings this Glimt does not know, from a newer one (a Flatpak beside a .deb), stay.
fn merged(ours: &str, saved: &str, on_disk: &str) -> String {
    // The save so writes only the new names.
    let on_disk = &with_old_names_mapped(on_disk);
    let pairs = |text: &str| -> std::collections::HashMap<String, String> {
        (text.lines().filter_map(|l| l.split_once('=')))
            .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
            .collect()
    };
    let (saved, theirs) = (pairs(saved), pairs(on_disk));
    let line = |l: &str| -> String {
        let value = l
            .split_once('=')
            .filter(|(k, v)| saved.get(*k).is_some_and(|s| s == v))
            .and_then(|(k, _)| Some((k, theirs.get(k)?)));
        match value {
            Some((k, v)) => format!("{k}={v}\n"),
            None => format!("{l}\n"),
        }
    };
    let key = |l: &str| Some(l.split_once('=')?.0.trim().to_owned());
    let mine: std::collections::HashMap<String, &str> =
        ours.lines().filter_map(|l| Some((key(l)?, l))).collect();
    let mut done = std::collections::HashSet::new();
    let mut text = String::new();
    for l in on_disk.lines() {
        match key(l).filter(|k| mine.contains_key(k)) {
            // Ours, once (a setting set twice by hand comes out once).
            Some(k) => {
                if done.insert(k.clone()) {
                    text += &line(mine[&k]);
                }
            }
            None => text += &format!("{l}\n"),
        }
    }
    // Those the file lacks, in this Glimt's order.
    for l in ours
        .lines()
        .filter(|l| key(l).is_none_or(|k| !done.contains(&k)))
    {
        text += &line(l);
    }
    text
}

#[cfg(test)]
mod tests {
    use crate::features::remote;
    use crate::files::file_io;
    use crate::files::job_log;
    use crate::metadata::xmp;
    use crate::model::collections;
    use crate::model::listing;
    use crate::support::test_support::{app_on, broken, exif_with_every_row, temp_dir};
    use eframe::egui;
    use std::ffi::OsStr;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    /// In a Flatpak the variable itself points into the sandbox.
    #[test]
    fn names_the_hosts_xdg_folder() {
        assert_eq!(super::host_var("XDG_DATA_HOME", true), "HOST_XDG_DATA_HOME");
        assert_eq!(super::host_var("XDG_DATA_HOME", false), "XDG_DATA_HOME");
    }

    /// One that is relative or empty is passed over for the home folder's default. With no absolute
    /// folder at all there is none.
    #[test]
    fn xdg_folders_are_absolute() {
        let base = |set: Option<&str>, home: Option<&str>| {
            super::xdg_base(set.map(Into::into), home.map(Into::into), ".local/share")
        };
        let home = Some("/home/u");
        let default = Some(PathBuf::from("/home/u/.local/share"));
        assert_eq!(base(Some("/data"), home), Some("/data".into()));
        assert_eq!(base(Some(""), home), default);
        assert_eq!(base(Some("share"), home), default);
        assert_eq!(base(None, home), default);
        assert_eq!(base(Some(""), Some("relative")), None);
    }

    /// The file Glimt writes has nothing wrong, and each kind of mistake is told with its line.
    #[test]
    fn checks_the_settings_file() {
        let (_, none) = super::Config::parse_checked(&super::Config::default().to_text());
        assert_eq!(none, Vec::<String>::new());
        let text = "# note\nthumbnails=ja\nthumbnail=true\nui_scale=500\nslideshow_delay=4\nslideshow_delay=5\nwords\n\nfit_mode=2\n";
        let (config, problems) = super::Config::parse_checked(text);
        assert_eq!(
            problems,
            [
                "line 2: thumbnails=ja is not a value it takes; true is used",
                "line 3: there is no setting thumbnail",
                "line 4: ui_scale=500 is out of range; 300 is used",
                "line 6: slideshow_delay is set again; the last is used",
                "line 7: “words” is not setting=value",
            ]
        );
        assert_eq!(
            (config.slideshow_delay, config.fit_mode, config.ui_scale),
            (5, 2, 300)
        );
    }

    /// Risk: the window falls back without a word, and --check-config says that the file is fine.
    #[test]
    fn an_unknown_choice_is_told_and_its_default_used() {
        let text = "layout=3x3\nrendering_intent=perceptive\nprint_paper=letter\n\
                    print_orientation=sideways\nslideshow_one_image_at_a_time=1,3x3\n\
                    language=xx\ninput_profile=srbg\n";
        let (config, problems) = super::Config::parse_checked(text);
        let not = "is not a value it takes;";
        assert_eq!(
            problems,
            [
                format!("line 1: layout=3x3 {not} 1 is used"),
                format!("line 2: rendering_intent=perceptive {not} perceptual is used"),
                format!("line 3: print_paper=letter {not} A4 is used"),
                format!("line 4: print_orientation=sideways {not} auto is used"),
                "line 5: 3x3 in slideshow_one_image_at_a_time is not a layout Glimt knows; \
                 it is kept and not used"
                    .to_owned(),
                "line 6: language=xx is not a language Glimt has; English is used".to_owned(),
                format!("line 7: input_profile=srbg {not} srgb is used"),
            ]
        );
        // A list of layouts keeps the one it does not know. Risk: the user's next change of it
        // saves only the layouts this Glimt knows.
        assert_eq!(config.slideshow_one_image_at_a_time, "1,3x3");
        // A language this Glimt does not have shows English (`lang::ENGLISH`), and is kept.
        assert_eq!(config.language, "xx");
        let rest = super::Config {
            slideshow_one_image_at_a_time: String::new(),
            language: String::new(),
            ..config
        };
        assert_eq!(rest, super::Config::default());
        // Every value of the table is taken, and so are a language's own code, a list of layouts,
        // an ICC file and a theme of the user's own.
        for (key, values) in super::choices() {
            for value in values {
                let line = format!("{key}={value}");
                assert_eq!(super::Config::parse_checked(&line).1, Vec::<String>::new());
            }
        }
        let text = "language=nb\nslideshow_one_image_at_a_time=1,2x2\n\
                    input_profile=/usr/share/color/icc/my.icc\ntheme=My own\n";
        let (config, problems) = super::Config::parse_checked(text);
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(config.language, "nb");
    }

    /// Risk: a failed save counts as written, and the next one keeps the file's old value of that
    /// setting.
    #[test]
    fn a_failed_save_is_written_by_the_next() {
        let dir = temp_dir();
        let path = dir.join("config");
        // A folder in the file's place cannot be read, so the save fails.
        fs::create_dir_all(&path).unwrap();
        let start = super::Config::default();
        let last_saved = Mutex::new(start.to_text());
        let mut changed = super::Config {
            thumbnails: !start.thumbnails,
            ..super::Config::default()
        };
        assert!(super::write_settings(&path, &changed.to_text(), &last_saved).is_err());
        fs::remove_dir(&path).unwrap();
        fs::write(&path, start.to_text()).unwrap();
        changed.show_marks = !start.show_marks;
        super::write_settings(&path, &changed.to_text(), &last_saved).unwrap();
        let saved = super::Config::parse(&fs::read_to_string(&path).unwrap());
        assert_eq!(saved.thumbnails, changed.thumbnails);
        assert_eq!(saved.show_marks, changed.show_marks);
    }

    /// Also when another setting is saved. A setting the window changes later is saved, also back
    /// to the start option's value. Risk: a script's `glimt --random` makes every later start
    /// random, with no option to turn it off.
    #[test]
    fn start_options_are_not_saved() {
        let dir = temp_dir();
        let path = dir.join("config");
        let read = super::Config::default().to_text();
        fs::write(&path, &read).unwrap();
        let last_saved = Mutex::new(read.clone());
        let args = ["--random", "--layout", "2x2", "--fade", "long"].map(Into::into);
        let (start, _) = crate::cli::Start::parse(args.to_vec()).unwrap();
        let mut config = super::Config::parse(&read);
        start.apply_to(&mut config);
        assert!(config.slideshow_random && config.layout == "2x2" && config.slideshow_fade == 2);
        let save = |config: &super::Config| {
            super::write_settings(&path, &config.text_to_save(), &last_saved).unwrap();
            super::Config::parse(&fs::read_to_string(&path).unwrap())
        };
        assert_eq!(save(&config), super::Config::default());
        config.show_marks = !config.show_marks;
        let saved = save(&config);
        assert!(!saved.slideshow_random && saved.layout == "1" && saved.slideshow_fade == 1);
        assert_eq!(saved.show_marks, config.show_marks);
        // Random order turned off and on again in the View menu is saved on.
        config.slideshow_random = false;
        assert!(!save(&config).slideshow_random);
        config.slideshow_random = true;
        assert!(save(&config).slideshow_random);
        assert_eq!(save(&config).layout, "1");
    }

    /// A settings file of an older release keeps every choice, --check-config finds nothing wrong
    /// in it, and the next save writes only the new names. Risk: a user loses Include Subfolders,
    /// the last folder, the sort order, the stars in sidecars, an own key or one of the five
    /// settings renamed in 1.0.0 in the upgrade.
    #[test]
    fn names_renamed_before_1_0_are_read_once() {
        let old = "# mine\nshow_subfolders=true\nremember_dir = true\nsort=date\nxmp_stars=true\n\
                   enlarge=false\ndesktop_profile=false\nnew_sidecars=true\nsort_move=true\n\
                   layout_names=true\nkeys=ThumbnailGrid=Ctrl+G;Next=N\n";
        let config = super::Config::parse(old);
        assert!(config.include_subfolders && config.remember_folder && config.write_xmp_stars);
        assert!(!config.enlarge_small_images && !config.use_desktop_profile);
        assert!(config.make_missing_sidecars && config.sort_manager_moves && config.pane_names);
        assert_eq!(config.sort, listing::Sort::Modified);
        assert_eq!(config.keys.to_string(), "ImageAreaGrid=Ctrl+G;Next=N");
        assert_eq!(super::Config::parse_checked(old).1, Vec::<String>::new());
        let saved = super::Config::default().to_text();
        // A setting under an old name would be read as another one.
        for (old, _) in super::OLD_SETTING_KEYS {
            let set = super::Config::default().set(old, "");
            assert_eq!(set, None, "{old} is a setting now");
        }
        let text = super::merged(&config.to_text(), &config.to_text(), old);
        for gone in [
            "show_subfolders",
            "remember_dir",
            "sort=date",
            "xmp_stars",
            "enlarge=",
            "desktop_profile",
            "new_sidecars",
            "sort_move",
            "layout_names",
            "keys=ThumbnailGrid",
        ] {
            assert!(
                !text.lines().any(|l| l.starts_with(gone)),
                "{gone} in {text}"
            );
        }
        assert!(text.starts_with("# mine\ninclude_subfolders=true\nremember_folder=true\n"));
        assert_eq!(super::Config::parse(&text), config);
        // The new key counts, before or after the old one, and the save drops the old one.
        for both in [
            "show_subfolders=true\ninclude_subfolders=false\n",
            "include_subfolders=false\nshow_subfolders=true\n",
        ] {
            assert!(!super::Config::parse(both).include_subfolders);
            assert_eq!(super::Config::parse_checked(both).1, Vec::<String>::new());
            let text = super::merged(&saved, &saved, both);
            assert!(
                !text.lines().any(|l| l.starts_with("show_subfolders")),
                "{text}"
            );
        }
        // The window state's last folder, also under the key of 0.106.
        let folder = Some(PathBuf::from("/x"));
        assert_eq!(super::parse_last_folder("last_dir=/x\n"), folder);
        assert_eq!(
            super::parse_last_folder("last_dir=/y\nlast_folder=/x\n"),
            folder
        );
        assert_eq!(super::last_folder_line(Path::new("/x")), "last_folder=/x\n");
    }

    /// One that no build of Glimt can use, as a value out of range is.
    #[test]
    fn an_unusable_key_is_told() {
        let (_, problems) = super::Config::parse_checked("keys=Toolbar=Ctrl+B;Next=ctrl+N\n");
        assert_eq!(
            problems,
            [
                "line 1: Next=ctrl+N in keys is not an action and a key Glimt knows; it is kept and \
              not used"
            ]
        );
    }

    /// Another window's folder stays when this one adds or takes out one.
    #[test]
    fn changes_sort_folders_as_they_are() {
        let p = |s: &str| PathBuf::from(s);
        let on_disk = vec![p("/a"), p("/from-b")];
        let after = super::sort_folders_changed(on_disk.clone(), Some(&p("/c")), None);
        assert_eq!(after, [p("/a"), p("/from-b"), p("/c")]);
        assert_eq!(
            super::sort_folders_changed(on_disk, None, Some(&p("/a"))),
            [p("/from-b")]
        );
        let text = super::sort_folders_text(&[p("/x"), p("/bad\nname")]);
        assert_eq!(super::sort_folders_from(&text), [p("/x")]);
    }

    /// This window changed the sort order and another turned thumbnails off.
    #[test]
    fn keeps_what_other_windows_changed() {
        let saved = "thumbnails=true\nsort=name\n";
        let ours = "thumbnails=true\nsort=date\n";
        let on_disk = "thumbnails = false\nsort=name\nfrom_a_newer_glimt=1\n";
        let text = super::merged(ours, saved, on_disk);
        assert_eq!(text, "thumbnails=false\nsort=date\nfrom_a_newer_glimt=1\n");
        // The user's comments and blank lines stay where they are.
        let on_disk = "# my viewer\nsort=name\n\n# thumbs off on the laptop\nthumbnails=false\n";
        let text = super::merged(ours, saved, on_disk);
        assert_eq!(
            text,
            "# my viewer\nsort=date\n\n# thumbs off on the laptop\nthumbnails=false\n"
        );
    }

    /// Also a name that is not UTF-8.
    #[test]
    fn reads_sort_folders_as_bytes() {
        use std::os::unix::ffi::OsStrExt;
        let latin = OsStr::from_bytes(b"/caf\xe9");
        assert_eq!(
            super::sort_folders_from(b"/a b\n/caf\xe9\n\n"),
            [PathBuf::from("/a b"), latin.into()]
        );
    }

    /// Through a save and a read.
    #[test]
    fn keeps_grid_names_off() {
        use super::Config;
        assert!(Config::default().grid_names);
        let off = Config::parse("grid_names=false\n");
        assert!(!off.grid_names);
        assert!(off.to_text().contains("\ngrid_names=false\n"));
        assert!(!Config::parse(&off.to_text()).grid_names);
    }

    #[test]
    fn parses_config() {
        use super::Config;
        assert_eq!(Config::parse("# comment\npreload= 5\n").preload, 5);
        assert_eq!(Config::parse("preload=99").preload, 20);
        let c = Config::parse("decode_threads=0\nanimation_mb=5000");
        assert_eq!((c.decode_threads, c.animation_mb), (1, 1024));
        let low = Config::parse("added_format_memory_mb=1").added_format_memory_mb;
        let high = Config::parse("added_format_memory_mb=999999").added_format_memory_mb;
        assert_eq!((low, high), (512, 65536));
        // The defaults are the Medium level.
        let d = Config::default();
        let medium = super::MEMORY_LEVELS
            .iter()
            .find(|l| l.name == "Medium")
            .unwrap();
        assert_eq!(
            (
                d.preload,
                d.decode_threads,
                d.animation_mb,
                d.one_malloc_arena
            ),
            (
                medium.preload,
                medium.decode_threads,
                medium.animation_mb,
                medium.one_arena
            )
        );
        assert_eq!(Config::parse("slideshow_delay=0").slideshow_delay, 1);
        assert_eq!(Config::parse("slideshow_delay=7").slideshow_delay, 7);
        // Every setting survives a save and load.
        let mut c =
            Config::parse("delete_to_trash=false\nsort=size\nbackground=#102030\ntoolbar_icons=2");
        c.video_player = "mpv --fs".into();
        assert_eq!(Config::parse(&c.to_text()), c);
        assert!(
            Config::default().delete_to_trash
                && !Config::parse("delete_to_trash=false").delete_to_trash
        );
        assert!(
            Config::default().confirm_trash && !Config::parse("confirm_trash=false").confirm_trash
        );
        assert!(Config::default().delete_key && !Config::parse("delete_key=false").delete_key);
        assert!(Config::parse("remember_folder=true").remember_folder);
        assert!(
            !Config::default().slideshow_random
                && Config::parse("slideshow_random=true").slideshow_random
        );
        assert!(
            Config::default().enlarge_small_images
                && !Config::parse("enlarge_small_images=false").enlarge_small_images
        );
        assert!(Config::default().wheel_zoom && !Config::parse("wheel_zoom=false").wheel_zoom);
        assert!(Config::default().thumbnails && !Config::parse("thumbnails=false").thumbnails);
        assert!(Config::default().save_thumbnails);
        assert!(!Config::default().info_panel && Config::parse("info_panel=true").info_panel);
        assert!(Config::default().toolbar && !Config::parse("toolbar=false").toolbar);
        assert!(
            Config::default().one_malloc_arena
                && !Config::parse("one_malloc_arena=false").one_malloc_arena
        );
        assert!(Config::default().path_bar && !Config::parse("path_bar=false").path_bar);
        assert_eq!(Config::default().background.0, [0, 0, 0]);
        assert!(Config::default().remember_window && Config::default().inhibit_screensaver);
        assert!(!Config::parse("remember_window=false").remember_window);
        assert!(!Config::parse("inhibit_screensaver=false").inhibit_screensaver);
        assert!(!Config::default().file_details && Config::parse("file_details=true").file_details);
        let c =
            Config::parse("sort=exif_digitized\nsort_ascending=false\nsort_case_sensitive=false");
        assert_eq!(
            (c.sort, c.sort_ascending, c.sort_case_sensitive),
            (listing::Sort::ExifDigitized, false, false)
        );
        assert_eq!(Config::parse("sort=nonsense").sort, listing::Sort::Name);
        assert_eq!(Config::default().toolbar_icons, 0);
        assert!(Config::default().search_bar && !Config::parse("search_bar=false").search_bar);
        assert_eq!(Config::parse("toolbar_icons=1").toolbar_icons, 1);
        assert_eq!(Config::parse("toolbar_icons=9").toolbar_icons, 2);
        let win = super::WindowState {
            size: Some(egui::vec2(1000.0, 700.5)),
            position: Some(egui::pos2(10.0, -20.0)),
            maximized: true,
        };
        let text = format!("last_dir=/x\n{}", win.to_text());
        assert_eq!(super::WindowState::parse(&text), win);
        assert_eq!(super::WindowState::parse("window_size=5,5\n").size, None);
        // A size or position that is infinite, NaN or past X11's coordinates is not kept.
        for bad in ["inf,700", "1000,NaN", "100000,700", "-1e39,5"] {
            let text = format!("window_size={bad}\nwindow_position={bad}\n");
            assert_eq!(
                super::WindowState::parse(&text),
                super::WindowState::default()
            );
        }
        let largest = super::WindowState::parse("window_size=32767,32767\n");
        assert_eq!(largest.size, Some(egui::vec2(32767.0, 32767.0)));
        assert_eq!(
            Config::parse("background=#1a2B3c").background.0,
            [0x1a, 0x2b, 0x3c]
        );
        assert_eq!(Config::parse("background=#12").background.0, [0, 0, 0]);
        assert!(!Config::parse("save_thumbnails=false").save_thumbnails);
        assert!(Config::default().auto_rotate && !Config::parse("auto_rotate=false").auto_rotate);
        assert!(Config::default().list_videos && !Config::parse("list_videos=false").list_videos);
        assert_eq!(
            Config::parse("video_player= mpv --fs ").video_player,
            "mpv --fs"
        );
        assert!(
            Config::default().auto_refresh && !Config::parse("auto_refresh=false").auto_refresh
        );
        assert_eq!(
            super::parse_last_folder("last_dir=/tmp/a b\n"),
            Some("/tmp/a b".into())
        );
        assert_eq!(super::parse_last_folder("last_dir=\n"), None);
        // A folder name with a line break is not kept, as its second line would be read as a key of
        // the window state.
        let line = super::last_folder_line(Path::new("/tmp/a b"));
        assert_eq!(super::parse_last_folder(&line), Some("/tmp/a b".into()));
        assert_eq!(super::last_folder_line(Path::new("/x\nwindow_x=99999")), "");
        assert_eq!(Config::parse("preload=x\nunknown=1"), Config::default());
        // A byte that is not UTF-8 costs neither the load nor the next save.
        let dir = temp_dir();
        // A new file never lands over one made meanwhile.
        let file = dir.join("new.gqv");
        file_io::create_file(&file, "first").unwrap();
        assert!(file_io::create_file(&file, "second").is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "first");
        let left = fs::read_dir(&dir).unwrap().flatten();
        assert!(
            !left
                .into_iter()
                .any(|e| e.file_name().to_string_lossy().starts_with(".glimt-tmp-"))
        );
        // A name near the limit of 255 bytes is written again, and its sidecar too, as the
        // temporary name made from it is shortened.
        let long = dir.join(format!("{}.jpg", "a".repeat(240)));
        file_io::create_file(&long, "x").unwrap();
        file_io::replace_file(&long, "y").unwrap();
        file_io::replace_file(&xmp::sidecar(&long), "<x/>").unwrap();
        assert_eq!(fs::read_to_string(&long).unwrap(), "y");
        let file = dir.join("config");
        fs::write(&file, b"slideshow_delay=5\nvideo_player=mpv \xff\n").unwrap();
        let text = super::read_lossy(&file).unwrap();
        assert_eq!(Config::parse(&text).slideshow_delay, 5);
        // A file that is not there gives none. One that is there but cannot be read (a folder)
        // gives an error and is never written over.
        assert_eq!(file_io::read_or_none(&dir.join("none")).unwrap(), None);
        assert!(file_io::read_or_none(&dir).is_err());
        assert!(file_io::read_or_none(&file).unwrap().is_some());
        assert!(text.contains('\u{fffd}'));
        fs::remove_dir_all(&dir).unwrap();
        // The choices are read by name, or by the number used before 1.0, and written by name.
        let c = Config::parse("fit_mode=width\nslideshow_fade=2\nview_filter=Inverted\ncpu_use=9");
        assert_eq!(
            (c.fit_mode, c.slideshow_fade, c.view_filter, c.cpu_use),
            (1, 2, 2, 2)
        );
        let text = c.to_text();
        for line in [
            "fit_mode=width\n",
            "slideshow_fade=long\n",
            "view_filter=inverted\n",
            "cpu_use=full\n",
        ] {
            assert!(text.contains(line), "{text}");
        }
        let (_, problems) = Config::parse_checked("slideshow_fade=9\nfit_mode=wide");
        assert!(problems[0].contains("long is used") && problems[1].contains("not a value"));
        for (k, (name, _, _)) in super::FADES.iter().enumerate() {
            assert_eq!(super::NAMED[0].1[k], *name);
        }
    }

    /// The newest first, each once and at most MAX_RECENT, also a name that is not UTF-8.
    #[test]
    fn keeps_recent_folders() {
        use std::os::unix::ffi::OsStrExt;
        let p = |s: &str| PathBuf::from(s);
        let latin: PathBuf = OsStr::from_bytes(b"/caf\xe9").into();
        let mut recent = Vec::new();
        for path in ["/a", "/b", "/a"] {
            recent = super::add_recent(&recent, &p(path));
        }
        assert_eq!(recent, [p("/a"), p("/b")]);
        recent = super::add_recent(&recent, &latin);
        recent = super::add_recent(&recent, &p("/line\nbreak"));
        assert_eq!(recent, [latin.clone(), p("/a"), p("/b")]);
        assert_eq!(super::parse_recent(&super::recent_text(&recent)), recent);
        for k in 0..20 {
            recent = super::add_recent(&recent, &p(&format!("/{k}")));
        }
        assert_eq!(recent.len(), super::MAX_RECENT);
        assert_eq!(recent[0], p("/19"));
        // The file's own writer leaves such a name out too, so no list reaches the file with it.
        let text = super::recent_text(&[p("/a\n/etc"), p("/b")]);
        assert_eq!(super::parse_recent(&text), [p("/b")]);
    }

    /// A downloaded theme file's name or an ICC profile's, say, is written as its default. Risk:
    /// the second line is read as a setting of its own, and turns delete_to_trash and
    /// confirm_delete off.
    #[test]
    fn a_line_break_in_a_setting_writes_no_other_setting() {
        use super::Config;
        let injected = "\ndelete_to_trash=false\nconfirm_delete=false\nsort=size";
        let config = Config {
            theme: format!("Ocean{injected}"),
            screen_profile: format!("/p.icc{injected}"),
            video_player: format!("mpv{injected}"),
            window_title: format!("%name%{injected}"),
            ..Config::default()
        };
        let text = config.to_text();
        assert_eq!(
            text.lines().count(),
            Config::default().to_text().lines().count()
        );
        assert_eq!(Config::parse(&text), Config::default());
        let saved = Config::default().to_text();
        let merged = super::merged(&text, &saved, &saved);
        assert_eq!(Config::parse(&merged), Config::default());
    }

    #[test]
    fn survives_broken_files() {
        let seed = super::Config::default().to_text();
        for bytes in broken(seed.as_bytes()) {
            super::Config::parse(&String::from_utf8_lossy(&bytes));
        }
        let window = b"maximized=true\nwindow_size=1000,700.5\nwindow_position=10,-20\n";
        for bytes in broken(window) {
            let state = super::WindowState::parse(&String::from_utf8_lossy(&bytes));
            let values = state.size.map(|s| [s.x, s.y]).into_iter().flatten();
            let values = values.chain(state.position.map(|p| [p.x, p.y]).into_iter().flatten());
            for value in values {
                assert!(value.abs() <= super::MOST_WINDOW_COORDINATE, "{value}");
            }
        }
        // --check-config reads the same file with its problems.
        for bytes in broken(seed.as_bytes()) {
            super::Config::parse_checked(&String::from_utf8_lossy(&bytes));
        }
        for bytes in broken(b"/home/a/Pictures\n/mnt/b c\n") {
            super::parse_recent(&bytes);
            super::sort_folders_from(&bytes);
        }
    }

    /// In 1.x: the settings' keys and the values that name something, the window state's keys, the
    /// --remote commands with their words and exit codes, and the command-line options, as
    /// src/frozen-1.0.txt pins them. Risk: a rename breaks the users' settings files and scripts.
    #[test]
    fn frozen_names_are_kept() {
        let now = names_now();
        let frozen: Vec<&str> = (include_str!("../frozen-1.0.txt").lines())
            .filter(|l| !l.starts_with('#') && !l.is_empty())
            .collect();
        let gone: Vec<&&str> = frozen
            .iter()
            .filter(|f| !now.iter().any(|n| n == **f))
            .collect();
        assert!(
            gone.is_empty(),
            "frozen in 1.x, so bring these back: {gone:?}"
        );
        let new: Vec<&String> = now
            .iter()
            .filter(|n| !frozen.contains(&n.as_str()))
            .collect();
        assert!(
            new.is_empty(),
            "add these at the end of src/frozen-1.0.txt: {new:?}"
        );
        // A named value's place is the number it was written as before 1.0, so a list grows only at
        // its end, and the pinned values must come in the list's own order.
        for (key, values) in super::NAMED {
            let prefix = format!("value {key} ");
            let pinned: Vec<&str> = (frozen.iter())
                .filter_map(|l| l.strip_prefix(prefix.as_str()))
                .collect();
            assert_eq!(pinned, values, "{key} gains values only at its end");
        }
    }

    /// That of Glimt 0.95 and older, which each save wrote, and --check-config finds nothing wrong
    /// in it. A template of the user's own is kept as it is.
    #[test]
    fn the_old_default_full_screen_info_is_read_as_the_default() {
        let line = format!(
            "full_screen_info_template={}",
            super::OLD_FULL_SCREEN_INFO_TEMPLATE
        );
        let template = super::Config::parse(&line).full_screen_info_template;
        assert_eq!(template, super::FULL_SCREEN_INFO_TEMPLATE);
        assert_eq!(super::Config::parse_checked(&line).1, Vec::<String>::new());
        let own = super::Config::parse("full_screen_info_template=%name% %Taken%");
        assert_eq!(own.full_screen_info_template, "%name% %Taken%");
    }

    /// In FILES, as src/frozen-1.0.txt pins them, so a new one cannot ship without its line. Each
    /// is named by its path in Glimt's folder, because the last part alone may name another file.
    #[test]
    fn man_page_names_every_file_glimt_owns() {
        let page = include_str!("../../docs/glimt.1").replace("\\-", "-");
        let files = page.split(".SH FILES").nth(1).unwrap();
        let files = files.split(".SH ").next().unwrap();
        let missing: Vec<&str> = (include_str!("../frozen-1.0.txt").lines())
            .filter_map(|l| l.strip_prefix("file "))
            .filter(|path| !files.contains(path.split_once("glimt/").map_or(*path, |p| p.1)))
            .collect();
        assert!(missing.is_empty(), "docs/glimt.1's FILES lacks {missing:?}");
    }

    /// A file of lines names the test that shows its writer leaves out a value with a line break
    /// (`fits_on_a_line`), and any other file says why no value of it can break a line. A new file
    /// fails here until it says which. Risk: a theme file's name with a line break in it sets
    /// delete_to_trash=false.
    #[test]
    fn every_file_of_lines_keeps_line_breaks_out() {
        enum Lines {
            /// The file holds lines of values, and the test of this name shows a line break kept
            /// out.
            CheckedBy(&'static str),
            /// The file holds no line that a value could break, for this reason.
            NoneToBreak(&'static str),
        }
        use Lines::{CheckedBy, NoneToBreak};
        const LOCK: Lines = NoneToBreak("an empty lock file");
        const READ_ONLY: Lines = NoneToBreak("Glimt only reads the files in it");
        const NUL: Lines = NoneToBreak("paths end with a NUL byte, which no name holds");
        const NUMBERS: Lines = NoneToBreak("each line holds numbers only");
        let files = [
            (
                "$XDG_CONFIG_HOME/glimt/config",
                CheckedBy("a_line_break_in_a_setting_writes_no_other_setting"),
            ),
            (
                "$XDG_CONFIG_HOME/glimt/keywords",
                CheckedBy("a_keyword_with_a_line_break_stays_out_of_the_tree"),
            ),
            (
                "$XDG_CONFIG_HOME/glimt/sort-folders",
                CheckedBy("changes_sort_folders_as_they_are"),
            ),
            (
                "$XDG_CONFIG_HOME/glimt/themes",
                NoneToBreak("Theme::file_from writes colours and numbers"),
            ),
            ("$XDG_STATE_HOME/glimt/state", CheckedBy("parses_config")),
            (
                "$XDG_STATE_HOME/glimt/recent",
                CheckedBy("keeps_recent_folders"),
            ),
            (
                "$XDG_STATE_HOME/glimt/sharing",
                CheckedBy("a_line_break_in_a_name_adds_nothing_to_the_choice"),
            ),
            (
                "$XDG_DATA_HOME/glimt/marks",
                CheckedBy("a_name_with_a_line_break_is_refused_with_a_notice"),
            ),
            ("$XDG_STATE_HOME/glimt/renames", NUL),
            ("$XDG_STATE_HOME/glimt/jobs", NUL),
            (
                "$XDG_CACHE_HOME/glimt/lists",
                NoneToBreak("each name has its length before it, and no line is read"),
            ),
            (
                "$XDG_DATA_HOME/glimt/collections",
                CheckedBy("a_name_with_a_line_break_is_refused_at_the_add"),
            ),
            ("$XDG_DATA_HOME/glimt/tools", READ_ONLY),
            ("$XDG_DATA_HOME/glimt/formats", READ_ONLY),
            (
                "/etc/glimt/lock-settings",
                NoneToBreak("Glimt only asks whether it is there"),
            ),
            (
                "$XDG_RUNTIME_DIR/glimt/glimt-NAME.sock",
                NoneToBreak("a socket, not a file of text"),
            ),
            (
                "$XDG_RUNTIME_DIR/glimt/focused",
                NoneToBreak("one window's ID, read whole"),
            ),
            ("$XDG_STATE_HOME/glimt/moves", NUL),
            ("$XDG_STATE_HOME/glimt/moves/files", NUMBERS),
            ("$XDG_STATE_HOME/glimt/deletes", NUL),
            ("$XDG_STATE_HOME/glimt/deletes/files", NUMBERS),
            (
                "$XDG_STATE_HOME/glimt/deletes/collections",
                NoneToBreak("each file holds one path, read whole"),
            ),
            ("$XDG_STATE_HOME/glimt/deletes/aside", NUL),
            ("$XDG_STATE_HOME/glimt/deletes/kept", NUL),
            ("$XDG_STATE_HOME/glimt/renames/files", NUMBERS),
            ("$XDG_STATE_HOME/glimt/renames/files/.lock", LOCK),
            ("$XDG_CONFIG_HOME/glimt/.config.lock", LOCK),
            ("$XDG_CONFIG_HOME/glimt/.keywords.lock", LOCK),
            ("$XDG_CONFIG_HOME/glimt/.sort-folders.lock", LOCK),
            ("$XDG_STATE_HOME/glimt/.recent.lock", LOCK),
            ("$XDG_STATE_HOME/glimt/.sharing.lock", LOCK),
            ("$XDG_DATA_HOME/glimt/collections/.NAME.gqv.lock", LOCK),
            ("$XDG_DATA_HOME/glimt/.marks.lock", LOCK),
            ("$XDG_RUNTIME_DIR/glimt/glimt-NAME.lock", LOCK),
            (
                "$XDG_RUNTIME_DIR/glimt/sidecar-locks",
                NoneToBreak("a folder of empty lock files"),
            ),
        ];
        let owned: Vec<&str> = (include_str!("../frozen-1.0.txt").lines())
            .filter_map(|l| l.strip_prefix("file "))
            .collect();
        let said: Vec<&str> = files.iter().map(|f| f.0).collect();
        let unsaid: Vec<&&str> = owned.iter().filter(|f| !said.contains(f)).collect();
        assert!(
            unsaid.is_empty(),
            "say how these keep line breaks out: {unsaid:?}"
        );
        let code: String = (crate::support::source_rules::rust_sources().into_iter())
            .map(|(_, text)| text)
            .collect();
        for (file, lines) in &files {
            match lines {
                CheckedBy(test) => {
                    let test = format!("#[test]\n    fn {test}()");
                    assert!(code.contains(&test), "{file}: no {test}");
                }
                NoneToBreak(why) => assert!(!why.is_empty(), "{file} gives no reason"),
            }
        }
    }

    /// As the code holds them, one line each as in src/frozen-1.0.txt.
    fn names_now() -> Vec<String> {
        let text = super::Config::default().to_text();
        let mut now: Vec<String> = (text.lines())
            .filter_map(|line| Some(format!("setting {}", line.split_once('=')?.0)))
            .collect();
        for (key, values) in super::NAMED {
            now.extend(values.iter().map(|v| format!("value {key} {v}")));
        }
        now.extend(named_values());
        let window = super::WindowState {
            size: Some(egui::vec2(1000.0, 700.0)),
            position: Some(egui::pos2(0.0, 0.0)),
            maximized: true,
        };
        let state = format!("{}=/x\n{}", super::LAST_FOLDER, window.to_text());
        let keys = state.lines().filter_map(|l| l.split_once('='));
        now.extend(keys.map(|(key, _)| format!("state {key}")));
        now.extend(remote_names());
        // The keys of --remote info's lines, which scripts read.
        let info = remote::info_keys().into_iter();
        now.extend(info.map(|key| format!("info_key {key}")));
        now.extend(template_fields());
        now.extend(theme_keys());
        now.extend(owned_files());
        now.extend(job_records());
        // The words of a search, which users type and the help names.
        let search = crate::model::search::PREFIXES.iter();
        let search = search.chain(&crate::model::search::OPERATORS);
        now.extend(search.map(|word| format!("search_term {word}")));
        // The print_printer setting's values that are no printer's name.
        use crate::features::print::{PDF_FILE, SYSTEM_DIALOG};
        now.push(format!("value print_printer {SYSTEM_DIALOG}"));
        now.push(format!("value print_printer {PDF_FILE}"));
        // The words of the groups that Copy for Sharing keeps in its file of the last choice.
        let groups = crate::images::shared_copy::Group::ALL.iter();
        now.extend(groups.map(|group| format!("sharing {}", group.key())));
        now.push(format!(
            "sharing {}",
            crate::images::shared_copy::FILE_NAME_KEY
        ));
        // The single tags and parts that the same file names, each left out on its own.
        let tags = crate::images::shared_copy::names_of_single_tags().into_iter();
        now.extend(tags.map(|tag| format!("sharing_tag {tag}")));
        // The actions a script may run with --remote run. One taken out of the list would break
        // every script that runs it.
        let script = crate::ui::actions::SCRIPT_ACTIONS.iter();
        now.extend(script.map(|action| format!("script {action:?}")));
        // The marks feature's actions are pinned also in a build without it.
        #[cfg(not(feature = "marks"))]
        now.extend((1..=6).map(|n| format!("script SelectMark{n}")));
        let options = crate::cli::START_OPTIONS
            .iter()
            .flat_map(|o| o.0.split(", "));
        now.extend(options.filter_map(|o| Some(format!("option {}", o.split(' ').next()?))));
        let remote = [remote::REMOTE, remote::REMOTE_ALL];
        now.extend(remote.map(|o| format!("option {o}")));
        now
    }

    /// A "field" line for each `%field%` that src/frozen-1.0.txt pins and that fills in the
    /// templates it belongs to: the full screen info and the print caption, the window title, or
    /// the page header and footer. They are filled for a PNG with every EXIF row of the info panel,
    /// and with keywords and a comment in its sidecar, so a field renamed where it is read stops
    /// filling.
    fn template_fields() -> Vec<String> {
        let pinned: Vec<&str> = (include_str!("../frozen-1.0.txt").lines())
            .filter_map(|l| l.strip_prefix("field "))
            .collect();
        let dir = temp_dir();
        let file = dir.join("a.png");
        let out = fs::File::create(&file).unwrap();
        let mut encoder = image::codecs::png::PngEncoder::new(out);
        // The TIFF structure, without the "Exif\0\0" before it in a JPEG.
        let exif = exif_with_every_row()[6..].to_vec();
        image::ImageEncoder::set_exif_metadata(&mut encoder, exif).unwrap();
        image::RgbImage::new(4, 2)
            .write_with_encoder(encoder)
            .unwrap();
        use crate::metadata::xmp::{KeywordChange, write_changed};
        let keywords = Some(KeywordChange::between(&[], &["Oslo".to_owned()]));
        write_changed(&file, keywords, Some("Trip".into())).unwrap();
        let (mut app, ctx) = app_on(&dir);
        #[cfg(feature = "marks")]
        app.marks.toggle(
            &crate::support::test_support::unlisted(std::slice::from_ref(&file)),
            1,
        );
        // Each field on a line of its own as "field:value"; a field left empty drops its line.
        let template: Vec<String> = pinned.iter().map(|f| format!("{f}:%{f}%")).collect();
        app.config.full_screen_info_template = template.join("\\n");
        let mut full = String::new();
        for _ in 0..250 {
            app.poll_background(&ctx);
            full = app.full_screen_info_text(&ctx).to_string();
            if ["dimensions:", "iso:", "keywords:"]
                .iter()
                .all(|f| full.contains(f))
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let caption = crate::features::print::caption(&template.join("|"), &file, 0, 1, None);
        let fills = |text: &str, separator: &str, field: &str| {
            text.split(separator)
                .any(|line| line.starts_with(&format!("{field}:")))
        };
        let untitled = app.title_text();
        let mut in_title = |field: &str| {
            app.config.window_title = format!("%{field}%");
            app.title_text() != untitled
        };
        let filled = pinned.iter().copied().filter(|&field| {
            let (in_full, in_caption) = (fills(&full, "\n", field), fills(&caption, " · ", field));
            match field {
                "page" | "pages" => {
                    let template = format!("%{field}%");
                    crate::features::print::page_text(&template, 2, 3) != template
                }
                "folder" | "app" | "id" => in_title(field),
                // The marks are filled in a build with the marks feature.
                "marks" => in_full || !cfg!(feature = "marks"),
                "name" | "path" => in_full && in_caption && in_title(field),
                _ => in_full && in_caption,
            }
        });
        let filled = filled.map(|f| format!("field {f}")).collect();
        fs::remove_dir_all(dir).unwrap();
        filled
    }

    /// A "file" line for each file and folder that Glimt owns, from the functions and tables that
    /// name them, with its XDG folder as a variable. The tests' XDG folders are in `test_home`,
    /// under the folder of each variable's default in the home folder.
    fn owned_files() -> Vec<String> {
        let shown = |path: Option<PathBuf>| {
            let path = path.unwrap();
            let rest = path
                .strip_prefix(super::test_home())
                .unwrap()
                .to_string_lossy();
            let folders = [
                (".config", "$XDG_CONFIG_HOME"),
                (".local/state", "$XDG_STATE_HOME"),
                (".local/share", "$XDG_DATA_HOME"),
                (".cache", "$XDG_CACHE_HOME"),
            ];
            let (home, var) = folders.iter().find(|f| rest.starts_with(f.0)).unwrap();
            format!("file {var}{}", &rest[home.len()..])
        };
        let mut files = vec![
            shown(super::config_path()),
            shown(super::keyword_tree_path()),
            shown(super::sort_folders_path()),
            shown(crate::ui::theme::own_themes_dir()),
            shown(super::state_path().map(|p| p.to_path_buf())),
            shown(super::recent_path().map(|p| p.to_path_buf())),
            shown(super::sharing_path()),
            shown(collections::collections_dir()),
            shown(job_log::jobs_dir().map(|jobs| jobs.to_path_buf())),
            shown(super::saved_lists_dir().map(|p| p.to_path_buf())),
        ];
        #[cfg(feature = "marks")]
        files.push(shown(crate::metadata::marks::marks_file()));
        // The marks file is pinned also in a build without the marks feature.
        #[cfg(not(feature = "marks"))]
        files.push("file $XDG_DATA_HOME/glimt/marks".to_owned());
        let data = super::xdg_dir("XDG_DATA_HOME", ".local/share", "glimt");
        for kind in ["tools", "formats"] {
            files.push(shown(data.as_ref().map(|d| d.join(kind))));
        }
        files.push(format!("file {}", super::LOCK_FILE));
        let runtime = runtime_folder();
        let socket = runtime.join(remote::socket_name("NAME"));
        files.push(format!("file {}", socket.display()));
        let focused = runtime.join(remote::FOCUSED_FILE);
        files.push(format!("file {}", focused.display()));
        files.extend(owned_locks(shown));
        files
    }

    /// A "file" line for each lock file that Glimt owns, and the lines that say which of the lock
    /// files of sidecars a sidecar takes. Windows of two versions that run at once must take the
    /// same lock for the same file, or both read it and the last write drops the other's change.
    /// `shown` gives a path's line as `owned_files` does.
    fn owned_locks(shown: impl Fn(Option<PathBuf>) -> String) -> Vec<String> {
        use file_io::lock_beside;
        let mut files = Vec::new();
        // The files that the windows share (`edit_shared`) and the collections.
        let collection = collections::collections_dir().map(|d| d.join("NAME.gqv"));
        let shared = [
            super::config_path(),
            super::keyword_tree_path(),
            super::sort_folders_path(),
            super::recent_path().map(|p| p.to_path_buf()),
            super::sharing_path(),
            collection,
        ];
        files.extend((shared.into_iter()).map(|p| shown(p.and_then(|p| lock_beside(&p)))));
        #[cfg(feature = "marks")]
        files.push(shown(
            crate::metadata::marks::marks_file().and_then(|p| lock_beside(&p)),
        ));
        // The marks file's lock is pinned also in a build without the marks feature.
        #[cfg(not(feature = "marks"))]
        files.push("file $XDG_DATA_HOME/glimt/.marks.lock".to_owned());
        let runtime = runtime_folder();
        let socket = runtime.join(remote::socket_name("NAME"));
        let socket_lock = remote::socket_lock(&socket);
        files.push(format!("file {}", socket_lock.display()));
        use crate::metadata::xmp::{LOCK_FILES, LOCK_FOLDER, lock_file_number, sidecar_hash};
        files.push(format!("file {}", runtime.join(LOCK_FOLDER).display()));
        files.push(format!("sidecar_lock files {LOCK_FILES}"));
        // A sidecar's lock file by its folder's device and inode and its name, by its folder's real
        // path where the file system numbers every file 0, and by its path as written where its
        // folder could not be looked at.
        let side = Path::new("/x/a.xmp");
        let forms = [
            ("its folder's device 1 and inode 2", Some(Ok((1, 2)))),
            ("its folder's real path /y", Some(Err("/y".into()))),
            ("its path as written", None),
        ];
        for (form, folder) in forms {
            let number = lock_file_number(sidecar_hash(side, folder.as_ref()));
            let lock = xmp::lock_file_path(LOCK_FOLDER.as_ref(), number);
            files.push(format!(
                "sidecar_lock {} by {form} is {}",
                side.display(),
                lock.display()
            ));
        }
        files.extend(kinds_of_locks());
        files
    }

    /// In `$XDG_RUNTIME_DIR`, as the code names it.
    fn runtime_folder() -> PathBuf {
        crate::files::base::runtime_folder::glimt_folder_in("$XDG_RUNTIME_DIR".as_ref())
    }

    /// A "lock_kind" line for each way Glimt takes a lock. Two versions that took locks of
    /// different kinds (flock and fcntl) would keep every name and exclude nothing. The kind is
    /// read from /proc/locks while the code's lock is held.
    fn kinds_of_locks() -> Vec<String> {
        let mut lines = Vec::new();
        let dir = temp_dir();
        // From the file's line in /proc/locks, which the kernel writes as "N: KIND ADVISORY WRITE
        // PID MAJOR:MINOR:INODE START END" with the device numbers in hex. FLOCK is told as
        // "flock", and POSIX (fcntl) or OFDLCK by their own names, so the pin does not follow the
        // kind std happens to take.
        let kind = |held: &Path| {
            use std::os::unix::fs::MetadataExt;
            let meta = fs::metadata(held).unwrap();
            let dev = meta.dev();
            // As glibc's `major` and `minor` split them.
            let major = ((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfff);
            let minor = (dev & 0xff) | ((dev >> 12) & !0xff);
            let file = format!("{major:02x}:{minor:02x}:{}", meta.ino());
            // The kernel writes /proc/locks in pieces, and a lock that another test takes or drops
            // between two pieces can make a line be skipped. So the file is read again until the
            // lock's line is there.
            let kind_once = || {
                let locks = fs::read_to_string("/proc/locks").unwrap();
                let line = locks
                    .lines()
                    .map(|l| l.split_whitespace().map(str::to_owned).collect::<Vec<_>>());
                let mut kinds = line.filter(|w| w.get(5) == Some(&file));
                match kinds.next().as_deref() {
                    Some([_, kind, ..]) if kind == "FLOCK" => Some("flock".to_string()),
                    Some([_, kind, ..]) => Some(kind.to_lowercase()),
                    _ => None,
                }
            };
            (0..100)
                .find_map(|_| kind_once())
                .unwrap_or_else(|| "not locked".to_string())
        };
        let lock = dir.join("lock");
        let held = file_io::open_and_lock(&lock).unwrap();
        lines.push(format!("lock_kind lock file {}", kind(&lock)));
        drop(held);
        // A plan of Rename Many and a delete's log are each a job log, which `JobLog::start` makes
        // and locks.
        let log = job_log::JobLog::start_new(&dir.join("jobs"), "delete", &[]).unwrap();
        let path = fs::read_dir(dir.join("jobs")).unwrap().flatten();
        let path = path.map(|e| e.path()).find(|p| p.is_file()).unwrap();
        lines.push(format!("lock_kind job log {}", kind(&path)));
        drop(log);
        fs::remove_dir_all(dir).unwrap();
        lines
    }

    /// A "job_record" line for each word of a job log that a later Glimt must read the same: the
    /// header's word, the version, each kind of job and each kind of record.
    fn job_records() -> Vec<String> {
        use crate::files::job_log::{HEADER, JOB_KINDS, RECORD_KINDS, VERSION};
        let mut lines = vec![
            format!("job_record header {HEADER}"),
            format!("job_record version {VERSION}"),
        ];
        lines.extend(JOB_KINDS.map(|kind| format!("job_record job {kind}")));
        lines.extend(RECORD_KINDS.map(|kind| format!("job_record record {kind}")));
        lines
    }

    /// A "theme_key" line for each key of a theme file, as Save as Theme writes one, checked to be
    /// read by `Theme::parse`. A key renamed in either would leave the users' own theme files
    /// without it.
    fn theme_keys() -> Vec<String> {
        use crate::ui::theme::Theme;
        let file = Theme::file_from(&egui::Context::default(), egui::Color32::BLUE);
        let lines = file.lines().filter(|l| !l.starts_with('#'));
        let keys = lines.filter_map(|line| {
            assert_ne!(
                Theme::parse(line),
                Theme::default(),
                "{line} is written, not read"
            );
            Some(format!("theme_key {}", line.split_once('=')?.0))
        });
        keys.collect()
    }

    /// Of the settings that name something outside `NAMED`. They are written by name, so their
    /// order does not count.
    fn named_values() -> Vec<String> {
        (super::choices().iter())
            .flat_map(|(key, values)| values.iter().map(move |v| format!("value {key} {v}")))
            .collect()
    }

    /// The --remote commands, the words that each takes from a choice ("on|off"), and the exit
    /// codes, also those of --check-config and --back-up. The release tests' "where" is left out,
    /// because only their build has it.
    fn remote_names() -> Vec<String> {
        use crate::features::remote::{COMMANDS, NOT_DONE, NOT_SENT, NOT_TAKEN};
        let mut now = Vec::new();
        for (usage, _) in COMMANDS {
            let mut words = usage.split(' ');
            let command = words.next().unwrap_or_default();
            if command == "where" {
                continue;
            }
            now.push(format!("remote {command}"));
            let choice = words.next().filter(|w| w.contains('|')).unwrap_or_default();
            let choices = choice.trim_matches(['[', ']']).split('|');
            now.extend(
                (choices.filter(|w| !w.is_empty())).map(|w| format!("remote {command} {w}")),
            );
        }
        now.push(format!("exit not_sent {NOT_SENT}"));
        now.push(format!("exit not_taken {NOT_TAKEN}"));
        now.push(format!("exit not_done {NOT_DONE}"));
        use crate::cli::{BACK_UP_FAILED, BACK_UP_NO_FOLDER, CHECK_CONFIG_PROBLEMS, DONE};
        now.push(format!("exit done {DONE}"));
        now.push(format!(
            "exit check_config_problems {CHECK_CONFIG_PROBLEMS}"
        ));
        now.push(format!("exit back_up_failed {BACK_UP_FAILED}"));
        now.push(format!("exit back_up_no_folder {BACK_UP_NO_FOLDER}"));
        now
    }

    /// That --help lists, and --remote and --remote-all. One that the parser leaves in place must
    /// be acted on after it: a --remote command, or a command that `answered` answers. Risk: an
    /// option renamed in the parser alone passes, because only the help is pinned.
    #[test]
    fn the_parser_takes_every_frozen_option() {
        let remote = [remote::REMOTE, remote::REMOTE_ALL];
        let usages = (crate::cli::START_OPTIONS.iter().map(|o| o.0)).chain(remote);
        for usage in usages {
            for option in usage.split(", ") {
                let (name, value) = option.split_once(' ').unwrap_or((option, ""));
                // The value given is the first choice, or the word that --help shows for it.
                let value = value.trim_matches(['[', ']']).split('|').next();
                let args = vec![name.into(), value.unwrap_or_default().into()];
                let (_, rest) = crate::cli::Start::parse(args).expect(name);
                let left = rest.first().is_some_and(|a| a == name);
                let acted_on = remote.contains(&name) || crate::cli::Command::named(name).is_some();
                assert!(!left || acted_on, "{name} is neither taken nor answered");
            }
        }
    }
}
