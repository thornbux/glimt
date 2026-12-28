//! Edit → Preferences: one window of every setting, in sections, saved when one changes (when
//! a slider is let go). The settings themselves are `Config`'s (config.rs).

use crate::files::config::{
    CPU_LEVELS, FADES, FULL_SCREEN_INFO_TEMPLATE, MAX_SLIDESHOW_DELAY, MEMORY_LEVELS,
};
use crate::images::colour::{INPUT_PROFILES, INTENTS};
use crate::support::format::{ShownText, escaped_file_name, escaped_name, thousands};
use crate::support::lang::tr;
use crate::support::threads::set_cpu_use;
use crate::support::threads::{self, Busy, Unwaited};
use crate::ui::actions::{ALL, Action, SHORTCUTS, shortcuts};
use crate::ui::dialogs::Pick;
use crate::ui::menus::{DrawShown, ShownChoice, ShownHint, ShownSlider, ShownTip, ShownUnit};
use crate::ui::menus::{checkbox, radio, radio_choice};
use crate::{files::config, images::thumbs, support::lang, tf, ui::actions, ui::theme};
use eframe::egui;
use std::path::Path;

// The texts of each section that the search field looks in, its title first. The test
// `the_search_knows_every_text` keeps them the same as the texts the section shows. The
// choices that a section draws from a table are found through the same table
// (`sections_shown`).
const LOOK: &[&str] = &[
    "Look",
    "Background behind the image",
    "Black",
    "Blurred copy of the image behind it",
    "Checkerboard behind transparent images",
    "Get More Themes…",
    "High Contrast when the desktop asks for high contrast",
    "In place of the background colour, for one opaque image at a time.",
    "Language",
    "Large",
    "Larger still when the desktop's text is (GNOME's Large Text)",
    "Medium",
    "Open Themes Folder",
    "Save as Theme…",
    "Show the file name search",
    "Show the folder path",
    "Show the toolbar",
    "Small",
    "Theme",
    "Toolbar icons:",
    "size of the menus, lists and text",
];

/// The choice of the language box that follows the system's language, found by the search in
/// English and as shown (`language_names`).
const AUTOMATIC_LANGUAGE: &str = "Automatic (system language)";

const KEYBOARD: &[&str] = &[
    "Keyboard",
    "Change",
    "Keyboard shortcuts",
    "Press a key (Esc cancels)",
    "Reset",
];

const IMAGE: &[&str] = &[
    "Image",
    "Auto rotate images using EXIF (Alt+X)",
    "Brightness",
    "Default",
    "Fields: %name%, %path%, %position%, %dimensions%, %marks%, %keywords%, %comment%, %file_size%, and the EXIF fields %camera%, %lens%, %taken%, %exposure%, %aperture%, %iso%, %focal_length%, %exposure_bias%, %flash% and %gps%. A | starts a part, left out when its fields are empty.",
    "Enlarge small images to fit the window",
    "Hide the pointer in full screen when the mouse is still",
    "Histogram (K):",
    "Image info template:",
    "Keep zoom and position when changing image",
    "Logarithmic (J)",
    "Mouse wheel zooms (off: next/previous image, Ctrl+wheel zooms)",
    "Off",
    "Play animated GIF and WebP (A)",
    "Previous and next at the sides, and the zoom in full screen.",
    "RGB",
    "Save rotation to the file when changing image (JPEG; PNG and WebP are saved again)",
    "Show buttons over the image when the pointer moves",
    "Show image info in full screen (I)",
    "quality of a cropped JPEG (Edit → Crop)",
    "quality when a lossy WebP is saved again",
];

const SLIDESHOW: &[&str] = &[
    "Slideshow",
    "Fade to the next image:",
    "Include the images in subfolders",
    "Not with CPU use Power saving",
    "Random order",
    "Repeat: start again after the last image",
    "S starts and stops, R random order, Ctrl+= faster, Ctrl+- slower",
    "seconds per image",
];

const FILE_LIST: &[&str] = &[
    "File list",
    "Also read stars from XMP sidecars and image files",
    "Also write stars to XMP sidecars (photo.jpg.xmp), for darktable and digiKam",
    "Clear saved lists",
    "Copies of the pictures in your home folder: those of an encrypted volume or a stick stay readable there",
    "From the stars, keywords, comments and alt texts inside the images, for the file types chosen in Edit → Check Sidecars. Not on memory cards, USB disks or network folders.",
    "Fuzzy, best matches first (like fzf)",
    "In ~/.cache/thumbnails; kept for disks that are not plugged in",
    "Include subfolders when Glimt starts",
    "Kept in ~/.cache/glimt/lists: a folder opened again shows its list from the last time at once while it is read again, and actions on its files wait until it is read",
    "Large",
    "Make missing XMP sidecars when a folder is opened",
    "Medium",
    "Refresh the folder when files change",
    "Regular expression, in list order (like Geeqie's file filter)",
    "Remember file lists for faster loading",
    "Remove thumbnails of deleted files",
    "Save new thumbnails to ~/.cache/thumbnails (shared with other programs)",
    "Search field above the file list:",
    "Show a line at the bottom of the file list while a folder is read",
    "Show file size and date in the file list",
    "Show folders as a tree (Ctrl+T)",
    "Show marks and stars in the file list",
    "Show the info panel (Ctrl+K; reads a little from each image shown)",
    "Show the file list as icons (Ctrl+I)",
    "Show File Names Under Thumbnails",
    "Show thumbnails in the file list (T)",
    "Small",
    "Thumbnail size:",
];

const DELETING: &[&str] = &[
    "Deleting",
    "Confirm move file to Trash",
    "Confirm permanent file delete",
    "Enable Delete key",
    "Use no trash at all (Delete deletes permanently)",
];

const COLOUR: &[&str] = &[
    "Colour management",
    "Choose…",
    "Colour management",
    "From colord, which GNOME and KDE set",
    "Images without a profile:",
    "None",
    "Profile file…",
    "Rendering intent:",
    "Screen profile:",
    "Use the desktop's screen profile",
    "Use the image's own profile",
    "none, sRGB",
    "{name}, from the desktop",
];

const MEMORY: &[&str] = &[
    "Memory and CPU",
    "CPU use:",
    "Custom",
    "Decoding threads and one malloc arena take effect after a restart.",
    "Details",
    "MB at most for an animation's frames",
    "MB at most for an added format's program",
    "A program that reads an added format, such as Java for microscope files, gets at most this \
     much memory. Raise it when such a program runs out of memory.",
    "Memory use:",
    "One malloc arena: much less memory, decoding up to ~8 % slower",
    "Preload next and previous images:",
    "Up to ≈ {mb} MB, each image at most {w}×{h}",
    "images decoded at once",
    "images on each side",
];

const VIDEO: &[&str] = &[
    "Video",
    "A command line, such as mpv --fs; a path with spaces goes in \"quotes\"",
    "Player (Enter):",
    "Previews need ffmpeg",
    "Show videos in the file list",
    "default application",
];

const START: &[&str] = &[
    "Start and system",
    "Check for a new version of Glimt once a day (glimt.pario.no sees only your IP address)",
    "Custom window title (empty: \"image name - Glimt\"):",
    "Fields: %name%, %path%, %folder%, %app% and %id%. A | starts a part, left out when its fields are empty.",
    "Keep a list of recent folders (File → Open Recent)",
    "Keep the screen saver off in full screen",
    "Listen for glimt --remote commands (after restart)",
    "Remember the window size and position",
    "Start in the last used folder",
];

/// The Preferences window: open or not, its search, and the action whose key is being chosen.
#[derive(Default)]
pub(crate) struct Preferences {
    /// Edit → Preferences is open.
    open: bool,
    /// Preferences changed while the pointer is down: saved when it is let go.
    has_unsaved: bool,
    /// The search field of Preferences: only the sections with these words show.
    query: String,
    /// Preferences was just opened: its search field takes the keys.
    search_takes_focus: bool,
    /// The action whose key is being chosen in Preferences: the next key press goes to it.
    key_being_chosen_for: Option<Action>,
}

impl Preferences {
    /// Opens Preferences with an empty search, because a search from last time would hide
    /// settings without saying why. The search field takes the keys.
    pub(crate) fn show(&mut self) {
        self.open = true;
        self.query.clear();
        self.search_takes_focus = true;
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }
}

impl crate::App {
    /// Edit → Preferences: every setting, saved when one changes; Esc closes it.
    pub(crate) fn preferences_window(&mut self, ctx: &egui::Context) {
        let mut open = self.preferences.open;
        // Esc closes Preferences (shortcuts are off while it is open), and a search is cleared
        // first. A dialog on top, a popup (a combo box) or another text field takes the Esc
        // instead, to close the popup or leave the field. A focused checkbox does not, so one
        // Esc closes Preferences for a user who moves with Tab.
        let search_id = egui::Id::unique("preferences search");
        let search_had_focus =
            ctx.memory(|m| m.has_focus(search_id) || m.had_focus_last_frame(search_id));
        if open
            && !self.modal_open()
            && self.preferences.key_being_chosen_for.is_none()
            && !egui::Popup::is_any_open(ctx)
            && (search_had_focus || !self.focus_held(ctx, |id| is_text_field(ctx, id)))
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
        {
            open = !self.preferences.query.trim().is_empty();
            self.preferences.query.clear();
        }
        let mut keys_drawn = false;
        crate::ui::menus::window(tr("Preferences"))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                crate::ui::menus::framed_buttons(ui);
                // A solid scroll bar takes its own space instead of covering the text.
                ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                // Above the settings, so it stays when they scroll.
                let search = egui::TextEdit::singleline(&mut self.preferences.query)
                    .id(search_id)
                    .hint(tr("Search the settings"))
                    .desired_width(f32::INFINITY);
                let search = ui.add(search);
                // Until it has it: the window's first frame only measures it.
                if self.preferences.search_takes_focus {
                    search.request_focus();
                    self.preferences.search_takes_focus = !search.has_focus();
                }
                let query = self.preferences.query.to_lowercase();
                let shown = sections_shown(&query, &self.desktop_settings.theme_names(ctx));
                if !shown.contains(&true) {
                    ui.show_weak(tr("No setting has these words"));
                }
                egui::ScrollArea::vertical().show(ui, |ui| {
                    // Plain settings set `changed`; the config is saved once at the end.
                    let mut changed = false;
                    // The look first, where it is found (also under View → Theme).
                    if shown[0] {
                        changed |= self.look_settings(ui, ctx);
                    }
                    if shown[1] {
                        section(ui, theme::icon::KEYBOARD, tr(KEYBOARD[0]));
                        // Open on a search, with the actions it finds.
                        let keys = crate::ui::menus::collapsing(tr("Keyboard shortcuts"))
                            .open((!query.is_empty()).then_some(true))
                            .show(ui, |ui| {
                                self.key_settings(ui, &query);
                            });
                        crate::support::test_hooks::noted(
                            &keys.header_response,
                            &tr("Keyboard shortcuts"),
                        );
                        keys_drawn = keys.body_returned.is_some();
                    }
                    if shown[2] {
                        section(ui, theme::icon::IMAGE, tr(IMAGE[0]));
                        changed |= self.image_settings(ui);
                        changed |= self.histogram_settings(ui);
                        changed |= self.info_settings(ui);
                    }
                    if shown[3] {
                        section(ui, theme::icon::PLAY, tr(SLIDESHOW[0]));
                        changed |= self.slideshow_settings(ui, ctx);
                    }
                    if shown[4] {
                        section(ui, theme::icon::LIST, tr(FILE_LIST[0]));
                        changed |= self.list_settings(ui, ctx);
                        self.info_panel_setting(ui);
                        changed |= self.search_settings(ui, ctx);
                        changed |= self.refresh_setting(ui);
                        changed |= self.cache_settings(ui, ctx);
                    }
                    if shown[5] {
                        section(ui, theme::icon::TRASH, tr(DELETING[0]));
                        changed |= self.delete_settings(ui);
                    }
                    if shown[6] {
                        section(ui, theme::icon::COLOUR, tr(COLOUR[0]));
                        self.colour_settings(ui);
                    }
                    if shown[7] {
                        section(ui, theme::icon::CPU, tr(MEMORY[0]));
                        changed |= self.memory_settings(ui);
                        self.cpu_settings(ui);
                    }
                    #[cfg(feature = "video")]
                    if shown[8] {
                        section(ui, theme::icon::FILM, tr(VIDEO[0]));
                        changed |= self.video_settings(ui, ctx);
                    }
                    if shown[9] {
                        section(ui, theme::icon::DESKTOP, tr(START[0]));
                        changed |= self.window_settings(ui, ctx);
                    }
                    self.preferences.has_unsaved |= changed;
                });
            });
        self.preferences.open = open;
        // Saved once a slider is let go, not in every frame it is dragged. Outside the window,
        // so that an Esc that closes it during a drag still saves.
        if !open || !ctx.input(|i| i.pointer.any_down()) {
            self.save_unsaved_preferences();
        }
        // A key is chosen only while its row is drawn. Closing the window or the header ends
        // the choosing, so a key pressed later in another field is not taken for the action.
        if !keys_drawn {
            self.preferences.key_being_chosen_for = None;
        }
    }

    /// Saves the settings that Preferences changed while the pointer was down, if any. A quit
    /// during a drag calls it too.
    pub(crate) fn save_unsaved_preferences(&mut self) {
        if std::mem::take(&mut self.preferences.has_unsaved) {
            self.config.save();
        }
    }

    /// Preferences: the look, first where it is found (also under View → Theme): the theme,
    /// the language, contrast, the size of the interface, the background and the bars.
    fn look_settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> bool {
        let mut changed = false;
        section(ui, theme::icon::PALETTE, tr(LOOK[0]));
        let names = self.desktop_settings.theme_names(ctx);
        ui.horizontal(|ui| {
            let mut chosen = false;
            egui::ComboBox::from_id_salt("theme")
                .selected(theme::shown_name(&self.config.theme))
                .show_ui(ui, |ui| {
                    for name in names {
                        let c = &mut self.config.theme;
                        let shown = theme::shown_name(&name);
                        chosen |= crate::ui::menus::choice(ui, c, name.clone(), shown).clicked();
                    }
                });
            ui.show_label(tr("Theme"));
            // Chosen again too, so a theme file just edited shows.
            if chosen {
                changed = true;
                self.apply_theme(ui.ctx());
            }
        });
        ui.horizontal(|ui| self.theme_buttons(ui));
        ui.horizontal(|ui| {
            let mut chosen = false;
            egui::ComboBox::from_id_salt("language")
                .selected(language_name(&self.config.language))
                .show_ui(ui, |ui| {
                    for code in language_codes() {
                        let c = &mut self.config.language;
                        let name = language_name(code);
                        chosen |= crate::ui::menus::choice(ui, c, code.to_owned(), name).clicked();
                    }
                });
            ui.show_label(tr("Language"));
            if chosen {
                changed = true;
                lang::set_language(&self.config.language);
            }
        });
        let follow = tr("High Contrast when the desktop asks for high contrast");
        if checkbox(ui, &mut self.config.follow_contrast, follow).changed() {
            changed = true;
            self.apply_theme(ui.ctx());
        }
        ui.horizontal(|ui| {
            let size = egui::Slider::new(&mut self.config.ui_scale, 50..=300)
                .unit(ShownText::untranslated(" %"))
                .shown_text(tr("size of the menus, lists and text"));
            // Applied when let go: a size changing under the pointer would move it.
            let size = ui.add(size);
            changed |= size.changed();
            if size.drag_stopped() || (size.changed() && !size.dragged()) {
                self.apply_theme(ui.ctx());
            }
        });
        let follow = tr("Larger still when the desktop's text is (GNOME's Large Text)");
        if checkbox(ui, &mut self.config.follow_text_scale, follow).changed() {
            changed = true;
            self.apply_theme(ui.ctx());
        }
        changed |= self.background_setting(ui);
        changed |= self.bar_settings(ui, ctx);
        changed
    }

    /// Preferences: the slideshow's delay, order, subfolders, repeat and fade.
    pub(crate) fn slideshow_settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> bool {
        let mut changed = false;
        ui.show_weak(tr(
            "S starts and stops, R random order, Ctrl+= faster, Ctrl+- slower",
        ));
        let delay = egui::Slider::new(&mut self.config.slideshow_delay, 1..=MAX_SLIDESHOW_DELAY)
            .shown_text(tr("seconds per image"));
        if ui.add(delay).changed() {
            changed = true;
            self.update_window_title(ctx);
        }
        let mut random = self.config.slideshow_random;
        if checkbox(ui, &mut random, tr("Random order")).changed() {
            self.set_random_order(ctx, random);
        }
        changed |= checkbox(
            ui,
            &mut self.config.slideshow_subfolders,
            tr("Include the images in subfolders"),
        )
        .changed();
        changed |= checkbox(
            ui,
            &mut self.config.slideshow_repeat,
            tr("Repeat: start again after the last image"),
        )
        .changed();
        ui.horizontal(|ui| {
            ui.show_label(tr("Fade to the next image:"));
            for (k, (_, label, _)) in FADES.iter().enumerate() {
                changed |= radio_choice(ui, &mut self.config.slideshow_fade, k, tr(label))
                    .tip(tr("Not with CPU use Power saving"))
                    .changed();
            }
        });
        changed
    }

    /// Preferences: rotation by EXIF and saving it, the background, enlarging, zoom, the wheel and
    /// the pointer in full screen.
    pub(crate) fn image_settings(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        let mut rotate = self.config.auto_rotate;
        if checkbox(ui, &mut rotate, tr("Auto rotate images using EXIF (Alt+X)")).changed() {
            self.set_auto_rotate(rotate);
        }
        changed |= checkbox(ui,
                &mut self.config.save_orientation,
                tr("Save rotation to the file when changing image (JPEG; PNG and WebP are saved again)"),
            )
            .changed();
        let quality = egui::Slider::new(&mut self.config.webp_quality, 50..=100)
            .shown_text(tr("quality when a lossy WebP is saved again"));
        changed |= ui.add(quality).changed();
        let quality = egui::Slider::new(&mut self.config.jpeg_quality, 50..=100)
            .shown_text(tr("quality of a cropped JPEG (Edit → Crop)"));
        changed |= ui.add(quality).changed();
        let c = &mut self.config;
        changed |= checkbox(
            ui,
            &mut c.enlarge,
            tr("Enlarge small images to fit the window"),
        )
        .changed();
        changed |= checkbox(
            ui,
            &mut c.keep_zoom,
            tr("Keep zoom and position when changing image"),
        )
        .changed();
        changed |= checkbox(
            ui,
            &mut c.wheel_zoom,
            tr("Mouse wheel zooms (off: next/previous image, Ctrl+wheel zooms)"),
        )
        .changed();
        changed |= checkbox(
            ui,
            &mut c.hide_pointer,
            tr("Hide the pointer in full screen when the mouse is still"),
        )
        .changed();
        changed |= checkbox(
            ui,
            &mut c.image_buttons,
            tr("Show buttons over the image when the pointer moves"),
        )
        .tip(tr(
            "Previous and next at the sides, and the zoom in full screen.",
        ))
        .changed();
        changed
    }

    /// Preferences → Look: the colour behind the image.
    fn background_setting(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        ui.horizontal(|ui| {
            changed |= ui
                .color_edit_button_srgb(&mut self.config.background.0)
                .changed();
            ui.show_label(tr("Background behind the image"));
            if self.config.background.0 != [0, 0, 0]
                && crate::ui::menus::small_button(ui, tr("Black")).clicked()
            {
                self.config.background.0 = [0, 0, 0];
                changed = true;
            }
        });
        changed |= checkbox(
            ui,
            &mut self.config.checkerboard,
            tr("Checkerboard behind transparent images"),
        )
        .changed();
        changed |= checkbox(
            ui,
            &mut self.config.blurred_background,
            tr("Blurred copy of the image behind it"),
        )
        .tip(tr(
            "In place of the background colour, for one opaque image at a time.",
        ))
        .changed();
        changed
    }

    /// Preferences → Image: the histogram and animations.
    fn histogram_settings(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.show_label(tr("Histogram (K):"));
            for (n, name) in [
                (0, tr("Off")),
                (1, ShownText::untranslated("RGB")),
                (2, tr("Brightness")),
            ] {
                changed |= radio_choice(ui, &mut self.config.histogram, n, name).changed();
            }
            let log = self.config.histogram_log;
            self.toggle_box(ui, log, Action::HistogramLog, tr("Logarithmic (J)"));
        });
        let c = &mut self.config;
        changed |= checkbox(ui, &mut c.animate, tr("Play animated GIF and WebP (A)")).changed();
        changed
    }

    /// Preferences: fuzzy or regular expression search.
    pub(crate) fn search_settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> bool {
        let mut changed = false;
        ui.show_label(tr("Search field above the file list:"));
        let fuzzy = self.config.fuzzy_search;
        for (on, label) in [
            (true, tr("Fuzzy, best matches first (like fzf)")),
            (
                false,
                tr("Regular expression, in list order (like Geeqie's file filter)"),
            ),
        ] {
            if radio(ui, fuzzy == on, label).clicked() && fuzzy != on {
                self.config.fuzzy_search = on;
                changed = true;
                self.update_search(ctx);
            }
        }
        changed
    }

    /// Preferences: thumbnails, icons, the folder tree, subfolders, marks, the histogram and
    /// animations.
    pub(crate) fn list_settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> bool {
        let mut show = self.config.thumbnails;
        if checkbox(ui, &mut show, tr("Show thumbnails in the file list (T)")).changed() {
            self.set_thumbnails(show);
        }
        ui.horizontal(|ui| {
            ui.show_label(tr("Thumbnail size:"));
            self.thumbnail_size_setting(ui);
        });
        let icons = tr("Show the file list as icons (Ctrl+I)");
        self.toggle_box(ui, self.config.icon_grid, Action::IconGrid, icons);
        let mut names = self.config.grid_names;
        if checkbox(ui, &mut names, tr("Show File Names Under Thumbnails")).changed() {
            self.set_grid_names(names);
        }
        let tree = tr("Show folders as a tree (Ctrl+T)");
        self.toggle_box(ui, self.config.folder_tree, Action::FolderTree, tree);
        let mut sub = self.config.include_subfolders;
        if checkbox(ui, &mut sub, tr("Include subfolders when Glimt starts")).changed() {
            self.set_subfolders_at_start(ctx, sub);
        }
        // The settings above save themselves through their setters, so only the marks' are
        // left to the caller. A `cfg!` keeps `changed` changed in a build without marks.
        let mut changed = false;
        if cfg!(feature = "marks") {
            let c = &mut self.config;
            changed |= checkbox(
                ui,
                &mut c.show_marks,
                tr("Show marks and stars in the file list"),
            )
            .changed();
            changed |= checkbox(
                ui,
                &mut c.xmp_stars,
                tr("Also write stars to XMP sidecars (photo.jpg.xmp), for darktable and digiKam"),
            )
            .changed();
            #[cfg(feature = "marks")]
            {
                let mut on = self.config.read_xmp_stars;
                let text = tr("Also read stars from XMP sidecars and image files");
                if checkbox(ui, &mut on, text).changed() {
                    self.set_read_xmp_stars(ctx, on);
                }
            }
        }
        changed |= checkbox(
            ui,
            &mut self.config.new_sidecars,
            tr("Make missing XMP sidecars when a folder is opened"),
        )
        .tip(tr(
            "From the stars, keywords, comments and alt texts inside the images, for the file \
             types chosen in Edit → Check Sidecars. Not on memory cards, USB disks or network \
             folders.",
        ))
        .changed();
        changed
    }

    /// Draws a checkbox of a setting that a View action turns on and off, and changes it
    /// through that action's `toggle_setting`, so it does what the menu does besides.
    fn toggle_box(&mut self, ui: &mut egui::Ui, on: bool, action: Action, text: ShownText) {
        let mut on = on;
        if checkbox(ui, &mut on, text).changed() {
            self.toggle_setting(action);
        }
    }

    /// Preferences → Memory use: Low, Medium or High set the settings below it at once; other
    /// values are Custom.
    pub(crate) fn memory_settings(&mut self, ui: &mut egui::Ui) -> bool {
        let c = &self.config;
        let now = (
            c.preload,
            c.decode_threads,
            c.animation_mb,
            c.one_malloc_arena,
        );
        let level = (MEMORY_LEVELS.iter())
            .find(|l| (l.preload, l.decode_threads, l.animation_mb, l.one_arena) == now);
        let (mut chosen, mut custom) = (None, false);
        ui.horizontal(|ui| {
            ui.show_label(tr("Memory use:"));
            for l in &MEMORY_LEVELS {
                let on = level.is_some_and(|m| m.name == l.name);
                if radio(ui, on, tr(l.name)).tip(tr(l.tooltip)).clicked() {
                    chosen = Some(*l);
                }
            }
            // Chosen by changing the details, which it opens.
            custom = radio(ui, level.is_none(), tr("Custom")).clicked();
        });
        if let Some(l) = chosen {
            self.set_preload(l.preload);
            (self.config.decode_threads, self.config.animation_mb) =
                (l.decode_threads, l.animation_mb);
            self.config.one_malloc_arena = l.one_arena;
            crate::images::decode::set_animation_limit(l.animation_mb);
        }
        let mut changed = chosen.is_some();
        let restart = tr("Decoding threads and one malloc arena take effect after a restart.");
        crate::ui::menus::collapsing(tr("Details"))
            .open((level.is_none() || custom).then_some(true))
            .show(ui, |ui| {
                let mut n = self.config.preload;
                ui.show_label(tr("Preload next and previous images:"));
                let slider =
                    egui::Slider::new(&mut n, 0..=20).shown_text(tr("images on each side"));
                if ui.add(slider).changed() {
                    self.set_preload(n);
                    changed = true;
                }
                let [w, h] = self.decoding.view_box();
                let mb = (2 * n as u64 + 1) * w as u64 * h as u64 * 4 / 1_000_000;
                ui.show_weak(tf!("Up to ≈ {mb} MB, each image at most {w}×{h}", mb, w, h));
                let c = &mut self.config;
                changed |= ui
                    .add(
                        egui::Slider::new(&mut c.decode_threads, 1..=8)
                            .shown_text(tr("images decoded at once")),
                    )
                    .changed();
                let animation = egui::Slider::new(&mut c.animation_mb, 8..=1024)
                    .logarithmic(true)
                    .shown_text(tr("MB at most for an animation's frames"));
                if ui.add(animation).changed() {
                    crate::images::decode::set_animation_limit(c.animation_mb);
                    changed = true;
                }
                let low = tr("One malloc arena: much less memory, decoding up to ~8 % slower");
                changed |= checkbox(ui, &mut c.one_malloc_arena, low).changed();
                ui.show_weak(restart);
            });
        let c = &mut self.config;
        let program = egui::Slider::new(&mut c.added_format_memory_mb, 512..=65536)
            .logarithmic(true)
            .shown_text(tr("MB at most for an added format's program"));
        let explained = tr(
            "A program that reads an added format, such as Java for microscope \
                            files, gets at most this much memory. Raise it when such a program \
                            runs out of memory.",
        );
        if ui.add(program).tip(explained).changed() {
            crate::images::added_formats::set_memory_limit(c.added_format_memory_mb);
            changed = true;
        }
        changed
    }

    /// Preferences → CPU use: power saving, balanced or full.
    pub(crate) fn cpu_settings(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.show_label(tr("CPU use:"));
            for (k, (name, hover)) in CPU_LEVELS.iter().enumerate() {
                if radio(ui, self.config.cpu_use == k, tr(name))
                    .tip(tr(hover))
                    .clicked()
                {
                    self.config.cpu_use = k;
                    set_cpu_use(k);
                    self.config.save();
                }
            }
        });
    }

    /// Colour management, as in Geeqie's View → Color Management and in Preferences: on or off,
    /// the profile of images without one, whether an image's own counts, and the screen profile.
    pub(crate) fn colour_settings(&mut self, ui: &mut egui::Ui) {
        let mut cm = self.config.color_management;
        if checkbox(ui, &mut cm, tr("Colour management")).changed() {
            self.set_color_management(cm);
        }
        ui.add_enabled_ui(cm, |ui| {
            let mut own = self.config.use_image_profile;
            if checkbox(ui, &mut own, tr("Use the image's own profile")).changed() {
                self.set_own_profile(own);
            }
            ui.show_label(tr("Images without a profile:"));
            let current = self.config.input_profile.clone();
            for (value, label, _) in INPUT_PROFILES {
                if radio(ui, current == value, ShownText::untranslated(label)).clicked()
                    && current != value
                {
                    self.set_input_profile(ui.ctx(), value.to_owned());
                }
            }
            let own_file = !INPUT_PROFILES.iter().any(|p| p.0 == current);
            let file = Path::new(&current).file_name().filter(|_| own_file);
            let label = file.map_or(tr("Profile file…"), |n| {
                let mut name = escaped_name(n);
                name.push(&ShownText::untranslated("…"));
                name
            });
            if radio(ui, own_file, &label).clicked() {
                self.pick(&ui.ctx().clone(), Pick::InputProfile);
            }
            let mut desktop = self.config.desktop_profile;
            if checkbox(ui, &mut desktop, tr("Use the desktop's screen profile"))
                .tip(tr("From colord, which GNOME and KDE set"))
                .changed()
            {
                self.set_desktop_profile(desktop, ui.ctx());
            }
            let from_desktop = (self.desktop_settings.screen_profile().map(str::to_owned))
                .filter(|_| self.config.desktop_profile);
            ui.horizontal(|ui| {
                ui.show_label(tr("Screen profile:"));
                if let Some(path) = from_desktop {
                    let name = escaped_file_name(Path::new(&path));
                    let name = tf!("{name}, from the desktop", name);
                    ui.show_label(name).tip(escaped_name(path));
                    return;
                }
                let file = Path::new(&self.config.screen_profile).file_name();
                let name = file.map_or(tr("none, sRGB"), escaped_name);
                ui.show_label(name)
                    .tip(escaped_name(&self.config.screen_profile));
                if crate::ui::menus::button(ui, tr("Choose…")).clicked() {
                    self.pick(&ui.ctx().clone(), Pick::ScreenProfile);
                }
                if !self.config.screen_profile.is_empty()
                    && crate::ui::menus::button(ui, tr("None")).clicked()
                {
                    self.set_screen_profile(ui.ctx(), String::new());
                }
            });
            ui.show_label(tr("Rendering intent:"));
            let current = self.config.rendering_intent.clone();
            for (value, label, _) in INTENTS {
                if radio(ui, current == value, tr(label)).clicked() && current != value {
                    self.set_rendering_intent(value.to_owned());
                }
            }
        });
    }

    /// Preferences: file details, the activity line, the saved file lists, and saving and
    /// cleaning the shared thumbnail cache.
    pub(crate) fn cache_settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> bool {
        let mut changed = false;
        let c = &mut self.config;
        changed |= checkbox(
            ui,
            &mut c.file_details,
            tr("Show file size and date in the file list"),
        )
        .changed();
        changed |= checkbox(
            ui,
            &mut c.activity_line,
            tr("Show a line at the bottom of the file list while a folder is read"),
        )
        .changed();
        let mut remember = self.config.remember_file_lists;
        let lists_tip = tr(
            "Kept in ~/.cache/glimt/lists: a folder opened again shows its list from the last time at once while it is read again, and actions on its files wait until it is read",
        );
        if checkbox(
            ui,
            &mut remember,
            tr("Remember file lists for faster loading"),
        )
        .tip(lists_tip)
        .changed()
        {
            self.set_remember_file_lists(remember);
            changed = true;
        }
        if crate::ui::menus::button(ui, tr("Clear saved lists")).clicked() {
            crate::model::saved_list::clear_saved_lists();
        }
        let c = &mut self.config;
        let save = tr("Save new thumbnails to ~/.cache/thumbnails (shared with other programs)");
        let kept = tr(
            "Copies of the pictures in your home folder: those of an encrypted volume or a stick stay readable there",
        );
        if checkbox(ui, &mut c.save_thumbnails, save)
            .tip(kept)
            .changed()
        {
            self.thumbs.save_to_cache(c.save_thumbnails);
            changed = true;
        }
        // Geeqie's cache maintenance: thumbnails of files that are gone.
        if crate::ui::menus::button(ui, tr("Remove thumbnails of deleted files"))
            .tip(tr(
                "In ~/.cache/thumbnails; kept for disks that are not plugged in",
            ))
            .clicked()
        {
            let (tx, ctx) = (self.notice_sender.clone(), ctx.clone());
            let awaited = self.decoding.images_awaited().clone();
            // Its notice tells when it ends.
            // A look at a thumbnail's file on a share that stopped answering waits for ever, and
            // the user can go on meanwhile.
            threads::spawn(Busy::NoPointer(Unwaited::LookUp), move || {
                let _ = tx.send(remove_orphaned_thumbnails_told(&awaited));
                ctx.request_repaint();
            });
        }
        changed
    }

    /// Preferences: the toolbar, folder path, search field, info panel and full-screen info.
    pub(crate) fn bar_settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> bool {
        let mut changed = false;
        self.toggle_box(
            ui,
            self.config.toolbar,
            Action::Toolbar,
            tr("Show the toolbar"),
        );
        let path = tr("Show the folder path");
        self.toggle_box(ui, self.config.path_bar, Action::PathBar, path);
        let c = &mut self.config;
        if checkbox(ui, &mut c.search_bar, tr("Show the file name search")).changed() {
            changed = true;
            if !c.search_bar {
                self.search.clear_query();
                self.update_search(ctx);
            }
        }
        ui.horizontal(|ui| {
            ui.show_label(tr("Toolbar icons:"));
            for (n, label) in [tr("Small"), tr("Medium"), tr("Large")]
                .into_iter()
                .enumerate()
            {
                changed |= radio_choice(ui, &mut self.config.toolbar_icons, n, label).changed();
            }
        });
        changed
    }

    /// Draws the thumbnail sizes as radio buttons, and sets the size clicked. Preferences and
    /// View → Thumbnail Size both show these, so the two always offer the same sizes. Its name
    /// ends in _setting, so the search of Preferences finds the sizes.
    pub(crate) fn thumbnail_size_setting(&mut self, ui: &mut egui::Ui) {
        let mut size = self.config.thumbnail_size;
        for (n, name) in [(0, tr("Small")), (1, tr("Medium")), (2, tr("Large"))] {
            if radio_choice(ui, &mut size, n, name).changed() {
                self.set_thumbnail_size(size);
            }
        }
    }

    /// Preferences → File list: the info panel.
    fn info_panel_setting(&mut self, ui: &mut egui::Ui) {
        let exif = tr("Show the info panel (Ctrl+K; reads a little from each image shown)");
        self.toggle_box(ui, self.config.info_panel, Action::InfoPanel, exif);
    }

    /// Preferences → Image: the full screen info and its template.
    fn info_settings(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        let label = tr("Show image info in full screen (I)");
        self.toggle_box(
            ui,
            self.config.full_screen_info,
            Action::FullScreenInfo,
            label,
        );
        let c = &mut self.config;
        ui.show_label(tr("Image info template:"));
        // Kept on one line in the config file, with \n for each new line.
        let mut text = c.full_screen_info_template.replace("\\n", "\n");
        let field = egui::TextEdit::multiline(&mut text)
            .desired_rows(3)
            .desired_width(f32::INFINITY)
            .hint(ShownText::untranslated("%name%  %position%"));
        if ui.add_enabled(c.full_screen_info, field).changed() {
            c.full_screen_info_template = text.replace('\n', "\\n");
            changed = true;
        }
        ui.show_weak(tr(
            "Fields: %name%, %path%, %position%, %dimensions%, %marks%, %keywords%, %comment%, \
             %file_size%, and the EXIF fields %camera%, %lens%, %taken%, %exposure%, \
             %aperture%, %iso%, %focal_length%, %exposure_bias%, %flash% and %gps%. A | starts \
             a part, left out when its fields are empty.",
        ));
        if crate::ui::menus::button(ui, tr("Default")).clicked() {
            c.full_screen_info_template = FULL_SCREEN_INFO_TEMPLATE.to_owned();
            changed = true;
        }
        changed
    }

    /// Preferences: refreshing, the folder and window at start, remote control, the screen saver
    /// and the window title.
    pub(crate) fn window_settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> bool {
        let (mut changed, mut clear) = (false, false);
        let c = &mut self.config;
        changed |= checkbox(
            ui,
            &mut c.remember_folder,
            tr("Start in the last used folder"),
        )
        .changed();
        let recent = tr("Keep a list of recent folders (File → Open Recent)");
        if checkbox(ui, &mut c.keep_recent, recent).changed() {
            changed = true;
            // Off: the list kept so far goes too, below, once `c` is done with.
            clear = !c.keep_recent;
        }
        let window = tr("Remember the window size and position");
        changed |= checkbox(ui, &mut c.remember_window, window).changed();
        let remote = tr("Listen for glimt --remote commands (after restart)");
        changed |= checkbox(ui, &mut c.remote_control, remote).changed();
        let inhibit = tr("Keep the screen saver off in full screen");
        changed |= checkbox(ui, &mut c.inhibit_screensaver, inhibit).changed();
        let updates = tr(
            "Check for a new version of Glimt once a day (glimt.pario.no sees only your IP address)",
        );
        changed |= checkbox(ui, &mut c.check_for_updates, updates).changed();
        ui.show_label(tr("Custom window title (empty: \"image name - Glimt\"):"));
        let field = egui::TextEdit::singleline(&mut self.config.window_title)
            .desired_width(f32::INFINITY)
            .hint(ShownText::untranslated("%name% - %app%"));
        if ui.add(field).changed() {
            changed = true;
            self.update_window_title(ctx);
        }
        ui.show_weak(tr(
            "Fields: %name%, %path%, %folder%, %app% and %id%. A | starts a part, left out when \
             its fields are empty.",
        ));
        if clear {
            self.clear_recent();
        }
        changed
    }

    /// Preferences → File list: the folder read again when its files change.
    fn refresh_setting(&mut self, ui: &mut egui::Ui) -> bool {
        let refresh = tr("Refresh the folder when files change");
        checkbox(ui, &mut self.config.auto_refresh, refresh).changed()
    }

    /// Preferences → Keyboard shortcuts: every action with a key, which can be changed (the next
    /// key press) or reset to Geeqie's.
    pub(crate) fn key_settings(&mut self, ui: &mut egui::Ui, query: &str) {
        if let Some(action) = self.preferences.key_being_chosen_for {
            let pressed = ui.input(pressed_key);
            if let Some((key, mods)) = pressed {
                self.preferences.key_being_chosen_for = None;
                if key != egui::Key::Escape {
                    let mods = egui::Modifiers {
                        mac_cmd: false,
                        ..mods
                    };
                    // Said when another action has the key: the new one takes it, and the other
                    // no longer answers to it.
                    let taken: Vec<ShownText> = (shortcuts().iter())
                        .filter(|s| s.0 != action && actions::same_keys(s, &(action, mods, key)))
                        .map(|s| s.0.label())
                        .collect();
                    if !taken.is_empty() {
                        let keys =
                            ShownText::keys_of(ui.ctx(), &egui::KeyboardShortcut::new(mods, key));
                        self.notice.give(tf!(
                            "{keys} was the key of {others} too: now of {label} only",
                            keys,
                            others = ShownText::join(&taken, &ShownText::untranslated(", ")),
                            label = action.label()
                        ));
                    }
                    // The action's own key before, and another action's own key of this one.
                    self.config
                        .keys
                        .0
                        .retain(|k| k.0 != action && !actions::same_keys(k, &(action, mods, key)));
                    self.config.keys.0.push((action, mods, key));
                    self.config.save();
                    crate::ui::actions::use_user_keys(&self.config.keys);
                }
            }
        }
        let all = shortcuts();
        let mut actions = key_actions();
        // Those a search finds, or all when it finds none (it found the section's own words).
        let has = |a: &Action| {
            section_matches(query, &[], &[a.english().to_owned(), a.label().to_string()])
        };
        if actions.iter().any(has) {
            actions.retain(has);
        }
        egui::Grid::new("keys").striped(true).show(ui, |ui| {
            for action in actions {
                ui.show_label(action.label());
                let keys: Vec<ShownText> = (all.iter().filter(|s| s.0 == action))
                    .map(|s| ShownText::keys_of(ui.ctx(), &egui::KeyboardShortcut::new(s.1, s.2)))
                    .collect();
                if self.preferences.key_being_chosen_for == Some(action) {
                    ui.show_strong(tr("Press a key (Esc cancels)"));
                } else {
                    ui.show_label(ShownText::join(&keys, &ShownText::untranslated(", ")));
                }
                ui.horizontal(|ui| {
                    let change = crate::ui::menus::small_button(ui, tr("Change"));
                    if crate::support::test_hooks::noted(
                        &change,
                        &format!("Change {}", action.label()),
                    )
                    .clicked()
                    {
                        self.preferences.key_being_chosen_for = Some(action);
                    }
                    let own = self.config.keys.0.iter().any(|k| k.0 == action);
                    if own && crate::ui::menus::small_button(ui, tr("Reset")).clicked() {
                        self.config.keys.0.retain(|k| k.0 != action);
                        self.config.save();
                        crate::ui::actions::use_user_keys(&self.config.keys);
                    }
                });
                ui.end_row();
            }
        });
    }

    /// Preferences: confirmations, the Delete key and the trash.
    pub(crate) fn delete_settings(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        let c = &mut self.config;
        changed |= checkbox(
            ui,
            &mut c.confirm_delete,
            tr("Confirm permanent file delete"),
        )
        .changed();
        changed |= checkbox(ui, &mut c.confirm_trash, tr("Confirm move file to Trash")).changed();
        changed |= checkbox(ui, &mut c.delete_key, tr("Enable Delete key")).changed();
        let mut no_trash = !c.delete_to_trash;
        let none = tr("Use no trash at all (Delete deletes permanently)");
        if checkbox(ui, &mut no_trash, none).changed() {
            c.delete_to_trash = !no_trash;
            changed = true;
        }
        changed
    }

    /// Preferences: videos in the list and the player.
    #[cfg(feature = "video")]
    pub(crate) fn video_settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> bool {
        let mut changed = false;
        let c = &mut self.config;
        ui.show_weak(tr("Previews need ffmpeg"));
        if checkbox(ui, &mut c.list_videos, tr("Show videos in the file list")).changed() {
            changed = true;
            self.start_listing(ctx);
        }
        ui.horizontal(|ui| {
            ui.show_label(tr("Player (Enter):"));
            let player = egui::TextEdit::singleline(&mut self.config.video_player)
                .hint(tr("default application"));
            let hint =
                tr("A command line, such as mpv --fs; a path with spaces goes in \"quotes\"");
            changed |= ui.add(player).tip(hint).changed();
        });
        changed
    }
}

/// Returns the key pressed this frame with its modifiers, for a key being chosen, or `None`
/// while none is. A modifier on its own is not the key, so the one pressed with it is waited
/// for. Ctrl+C and Ctrl+X count as keys too, though egui-winit sends them as Copy and Cut
/// events. Those events mean Ctrl+C and Ctrl+X even from the Copy and Cut keys, with no
/// modifier held, as `App::shortcut` reads them.
fn pressed_key(i: &egui::InputState) -> Option<(egui::Key, egui::Modifiers)> {
    use egui::Key as K;
    i.events.iter().find_map(|e| match e {
        egui::Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } if !matches!(
            key,
            K::ShiftLeft
                | K::ShiftRight
                | K::ControlLeft
                | K::ControlRight
                | K::AltLeft
                | K::AltRight
                | K::SuperLeft
                | K::SuperRight
        ) =>
        {
            Some((*key, *modifiers))
        }
        e => actions::clipboard_key(e).map(|key| (key, actions::CTRL)),
    })
}

/// A section of Preferences: its icon in the accent colour and its title, over a line.
fn section(ui: &mut egui::Ui, icon: &'static str, title: ShownText) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let accent = ui.visuals().selection.bg_fill;
        ui.show_styled(ShownText::untranslated(icon), |t| {
            t.size(18.0).color(accent)
        });
        ui.show_strong(title);
    });
    ui.separator();
}

/// Whether a section with these texts (English, the title first) and `more` (as shown) has
/// every word of the lowercase `query`, in English or in the language shown; always without
/// a search. Only a few hundred short texts, and only while there is a search.
fn section_matches(query: &str, texts: &[&'static str], more: &[String]) -> bool {
    if query.trim().is_empty() {
        return true;
    }
    let mut all = String::new();
    for t in texts {
        all.push_str(t);
        all.push('\n');
        all.push_str(&tr(t));
        all.push('\n');
    }
    for t in more {
        all.push_str(t);
        all.push('\n');
    }
    let all = all.to_lowercase();
    query.split_whitespace().all(|w| all.contains(w))
}

/// Returns the actions the keyboard section lists: every action built in, once. Those with a
/// default key come first, in the order of `SHORTCUTS`, and the others follow, as each can be
/// given a key of its own. The section's rows and its search both read this list.
fn key_actions() -> Vec<Action> {
    let mut actions: Vec<Action> = Vec::new();
    for &action in (SHORTCUTS.iter().map(|s| &s.0)).chain(ALL) {
        if !actions.contains(&action) && action.is_in_build() {
            actions.push(action);
        }
    }
    actions
}

/// Returns whether the widget `id` is a text field, which keeps a state of its own in egui's
/// memory once it has been drawn.
fn is_text_field(ctx: &egui::Context, id: egui::Id) -> bool {
    egui::TextEdit::load_state(ctx, id).is_some()
}

/// The codes of the languages that Preferences offers: "" for the system's language, then
/// English and each translation.
fn language_codes() -> impl Iterator<Item = &'static str> {
    ["", lang::ENGLISH]
        .into_iter()
        .chain(lang::LANGUAGES.iter().map(|l| l.0))
}

/// Returns the name that Preferences shows for the language `code`. Each language is named in
/// itself, so one can find the way back from a language one does not read. Returns `code`
/// itself for a code that no language has.
fn language_name(code: &str) -> ShownText {
    match code {
        "" => tr(AUTOMATIC_LANGUAGE),
        lang::ENGLISH => ShownText::untranslated("English"),
        code => (lang::LANGUAGES.iter().find(|l| l.0 == code))
            .map_or_else(|| escaped_name(code), |l| ShownText::untranslated(l.1)),
    }
}

/// Returns the name of the language `code` in English and as Preferences shows it, the same
/// for a language named in itself. The search finds the choice by either.
fn language_names(code: &str) -> [String; 2] {
    let english = match code {
        "" => AUTOMATIC_LANGUAGE,
        lang::ENGLISH => "English",
        code => (lang::LANGUAGES.iter().find(|l| l.0 == code)).map_or(code, |l| l.1),
    };
    [english.to_owned(), language_name(code).to_string()]
}

/// Which sections of Preferences have a text the search `query` (lower case) finds, in the
/// order they show: the look, keys, image, slideshow, file list, deleting, colour, memory,
/// video and start. `theme_names` are the themes that the look offers.
fn sections_shown(query: &str, theme_names: &[String]) -> [bool; 10] {
    let shows = |texts: &[&'static str], more: &[String]| section_matches(query, texts, more);
    // The search finds a choice of a table by its English name and by the name shown.
    let both = |t: &'static str| [t.to_owned(), tr(t).to_string()];
    // The themes and the languages by the names their boxes show, a built-in theme also by its
    // English name.
    let look: Vec<String> = (theme_names.iter())
        .flat_map(|n| [n.clone(), theme::shown_name(n).to_string()])
        .chain(language_codes().flat_map(language_names))
        .collect();
    let slideshow: Vec<String> = FADES.iter().flat_map(|f| both(f.1)).collect();
    let colour: Vec<String> = (INPUT_PROFILES.iter().flat_map(|p| both(p.1)))
        .chain(INTENTS.iter().flat_map(|i| both(i.1)))
        .collect();
    let levels = |l: &config::MemoryLevel| [l.name, l.tooltip];
    let levels: Vec<String> = (MEMORY_LEVELS.iter().flat_map(levels))
        .chain(CPU_LEVELS.iter().flat_map(|l| [l.0, l.1]))
        .flat_map(both)
        .collect();
    // These are only the actions the section lists. A search for one that is not built in
    // would find none of its rows, and the section would then show every action.
    let actions: Vec<String> = (key_actions().iter())
        .flat_map(|a| [a.english().to_owned(), a.label().to_string()])
        .collect();
    [
        shows(LOOK, &look),
        shows(KEYBOARD, &actions),
        shows(IMAGE, &[]),
        shows(SLIDESHOW, &slideshow),
        shows(FILE_LIST, &[]),
        shows(DELETING, &[]),
        shows(COLOUR, &colour),
        shows(MEMORY, &levels),
        cfg!(feature = "video") && shows(VIDEO, &[]),
        shows(START, &[]),
    ]
}

/// Removes the thumbnails of deleted files, and returns the notice that tells how many. A
/// second click while one removal runs is told too, as nothing else would show it. The looks
/// on a share wait for the images `awaited` first.
fn remove_orphaned_thumbnails_told(awaited: &crate::model::listing::ImagesAwaited) -> ShownText {
    match thumbs::remove_orphaned_thumbnails(awaited) {
        Some((removed, seen)) => tf!(
            "Removed {removed} of {seen} thumbnails",
            removed = thousands(removed),
            seen = thousands(seen)
        ),
        None => tr("The thumbnails of deleted files are being removed already").to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use crate::support::test_support::app_on;

    use super::*;

    /// What a piece of code shows, for the search to find.
    #[derive(Default)]
    struct Drawn {
        /// The texts of its `tr("…")` and `tf!("…")` calls, and the literals of the arrays its
        /// `for` loops draw.
        texts: Vec<String>,
        /// The tables, or the functions that give them, that its other `for` loops draw.
        tables: Vec<String>,
        /// The arguments of `tr` and `tf!` that are no literal, no section's title and no item
        /// of a `for` loop, so that no table is known to hold their texts.
        unknown: Vec<String>,
    }

    /// Finds what `code` shows, and what the settings methods it calls show (theirs, not what
    /// those do: `self.list` is not a setting).
    fn texts(code: &str, out: &mut Drawn) {
        let sources = [include_str!("preferences.rs"), include_str!("menus.rs")];
        let literals = crate::support::source_rules::literals(code);
        let loops = for_loops(code);
        // tf!'s templates too: the search matches their words, not the values put in. Not the
        // notices a setting's button sends, which are not on the window.
        for call in ["tr(", "tf!("] {
            for (at, _) in code.match_indices(call) {
                // Part of a longer name (`str(`), not a call after `return`.
                let named = code[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_');
                let before = code[..at].trim_end();
                let notice_calls = ["send(", "send_error(", "notice.give(", "notice.give_error("];
                if named || notice_calls.iter().any(|call| before.ends_with(call)) {
                    continue;
                }
                let after = at + call.len();
                let quote = code.len() - code[after..].trim_start().len();
                if let Some((_, text)) = literals.iter().find(|l| l.0 == quote) {
                    out.texts.push(text.clone());
                    continue;
                }
                // A text that a loop's item gives is found through the loop's table.
                let argument = code[quote..].split([')', ',']).next().unwrap_or_default();
                let item = argument.split('.').next().unwrap_or_default();
                let is_item = loops
                    .iter()
                    .any(|(names, _)| names.iter().any(|n| n == item));
                if !argument.ends_with("[0]") && !is_item {
                    out.unknown.push(argument.to_owned());
                }
            }
        }
        for (_, source) in &loops {
            match source.strip_prefix('[') {
                // The array's own texts that are not given to tr, as "RGB".
                Some(array) => {
                    for (at, text) in crate::support::source_rules::literals(array) {
                        if !array[..at].trim_end().ends_with("tr(") {
                            out.texts.push(text);
                        }
                    }
                }
                None => out.tables.push(table_of(source, code)),
            }
        }
        for (at, _) in code.match_indices("self.") {
            let name: String = (code[at + 5..].chars())
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            let setting = name.ends_with("_settings") || name.ends_with("_setting");
            if !(setting || name == "theme_buttons")
                || !code[at + 5 + name.len()..].starts_with('(')
            {
                continue;
            }
            let head = format!("fn {name}(");
            for src in sources {
                if let Some(start) = src.find(&head) {
                    let body = &src[start..];
                    let end = body.find("\n    }\n").unwrap_or(body.len());
                    texts(&body[..end], out);
                }
            }
        }
    }

    /// The loops of `code`, each as the names its pattern binds and the code that it takes its
    /// items from, with a leading `&` left out: a `for` loop wherever it stands on its line, and
    /// a closure given to `for_each` (`TABLE.iter().for_each(|(a, b)| …)`). Before, only a `for`
    /// at the start of a line was found, so a table drawn through `for_each` was in no list
    /// (#165).
    fn for_loops(code: &str) -> Vec<(Vec<String>, String)> {
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let names_in = |pattern: &str| -> Vec<String> {
            (pattern.split(|c: char| !is_word(c)))
                .filter(|n| !n.is_empty() && *n != "mut" && *n != "ref")
                .map(str::to_owned)
                .collect()
        };
        let mut loops = Vec::new();
        for (at, call) in code.match_indices(".for_each(") {
            let rest = code[at + call.len()..].trim_start();
            let rest = rest.strip_prefix("move").unwrap_or(rest).trim_start();
            let Some(pattern) = rest.strip_prefix('|').and_then(|r| r.split_once('|')) else {
                continue;
            };
            // What it goes through starts after the last space, bracket or `=` before it.
            let receiver = &code[..at];
            let receiver = (receiver.strip_suffix(".iter()"))
                .or(receiver.strip_suffix(".into_iter()"))
                .unwrap_or(receiver);
            let start = receiver
                .rfind([' ', '(', '=', '\n', '{', ';'])
                .map_or(0, |s| s + 1);
            let source = receiver[start..].trim_start_matches('&');
            loops.push((names_in(pattern.0), source.to_owned()));
        }
        for (at, _) in code.match_indices("for ") {
            let before = code[..at].chars().next_back();
            let line_start = code[..at].rfind('\n').map_or(0, |n| n + 1);
            // `impl Trait for Type`, a longer name, a comment and a text are no loop.
            let line_before = &code[line_start..at];
            if before.is_some_and(is_word)
                || line_before.contains("impl")
                || line_before.contains("//")
                || line_before.matches('"').count() % 2 == 1
            {
                continue;
            }
            let rest = &code[at + 4..];
            let (Some(in_at), Some(body)) = (rest.find(" in "), rest.find(" {")) else {
                continue;
            };
            if in_at > body {
                continue;
            }
            let source = rest[in_at + 4..body].trim().trim_start_matches('&');
            loops.push((names_in(&rest[..in_at]), source.to_owned()));
        }
        loops
    }

    /// Returns the name of the table that `source`, the items of a loop in `code`, comes from:
    /// a constant (`FADES.iter()` is FADES), or the function that gives it (`key_actions()`),
    /// also through a name bound to one (`let names = self.theme_names(ctx);`).
    fn table_of(source: &str, code: &str) -> String {
        let path: String = (source.chars())
            .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == ':')
            .collect();
        let name = path.rsplit("::").next().unwrap_or_default();
        if name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        {
            return name.to_owned();
        }
        let bound = [format!("let {name} = "), format!("let mut {name} = ")];
        let source = (bound.iter().find_map(|b| code.split_once(b.as_str())))
            .map_or(source, |(_, value)| {
                value.split(';').next().unwrap_or_default()
            });
        let called = source.split('(').next().unwrap_or_default();
        called
            .rsplit(['.', ':'])
            .next()
            .unwrap_or_default()
            .to_owned()
    }

    /// The texts a piece of code shows: after `return` too, not a longer name's or a notice's.
    /// A loop's texts are found through its table, and a text given to tr that no table holds
    /// is told.
    #[test]
    fn texts_finds_the_calls_shown() {
        let code = r#"if a { return tr("A"); } ui.show_label(tr("B")); ui.show_weak(tf!("C {x}", x));
            let _ = tx.send(tf!("D")); self.notice.give(tf!("E")); attr("F");
        for (n, name) in [(0, tr("G")), (1, "H")] {
            ui.show_label(tr(name));
        }
        let mut found = self.desktop_settings.theme_names(ctx);
        for name in found {
            ui.show_label(name);
        }
        for (k, (_, label, _)) in config::FADES.iter().enumerate() {
            ui.show_label(tr(label));
        }
        ui.show_label(tr(text));
        THEMES.iter().for_each(|(theme, _)| choice(ui, tr(theme)));
        if a { for (k, size) in SIZES { ui.show_label(tr(size)); } }
        // A comment for each name in a table {
        "#;
        let mut out = Drawn::default();
        texts(code, &mut out);
        assert_eq!(out.texts, ["A", "B", "G", "C {x}", "H"]);
        assert_eq!(out.tables, ["THEMES", "theme_names", "FADES", "SIZES"]);
        assert_eq!(out.unknown, ["text"]);
    }

    /// Each section's list has every text the section shows, and no other, and each table
    /// that the section draws its choices from is among the words that `sections_shown` finds
    /// it by. Before, the choices drawn from tables (the fades, the rendering intents, the
    /// profiles, the themes and the languages) were in no list, and a search for one found
    /// nothing.
    #[test]
    fn the_search_knows_every_text() {
        let src = include_str!("preferences.rs");
        let function = |name: &str| {
            let start = src.find(&format!("fn {name}(")).unwrap();
            &src[start..start + src[start..].find("\n    }\n").unwrap()]
        };
        // The look's section is a function of its own, called where it shows.
        let body = (function("preferences_window"))
            .replace("self.look_settings(ui, ctx)", function("look_settings"));
        let sections = [
            LOOK, KEYBOARD, IMAGE, SLIDESHOW, FILE_LIST, DELETING, COLOUR, MEMORY, VIDEO, START,
        ];
        // The code of the words that `sections_shown` gives each section besides its list:
        // every statement that binds the name the section's `shows` is given.
        let start = src.find("fn sections_shown(").unwrap();
        let shown_fn = &src[start..start + src[start..].find("\n}\n").unwrap()];
        let arms: Vec<&str> = (shown_fn.lines())
            .filter(|l| l.contains("shows(") && l.trim_end().ends_with("),"))
            .collect();
        assert_eq!(arms.len(), sections.len(), "{arms:#?}");
        let words_of = |arm: &str| -> String {
            let name = arm.split_once(", &").unwrap().1.trim_end_matches("),");
            (shown_fn.split(&format!("let {name}")).skip(1))
                .map(|s| s.split(";\n").next().unwrap_or_default())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let mut parts = body.split("section(ui,").skip(1);
        let mut wrong = Vec::new();
        for (list, arm) in sections.into_iter().zip(arms) {
            let mut shown = Drawn::default();
            texts(parts.next().unwrap(), &mut shown);
            shown.texts.sort();
            shown.texts.dedup();
            let mut listed: Vec<String> = list[1..].iter().map(|t| t.to_string()).collect();
            listed.sort();
            if shown.texts != listed {
                wrong.push(format!("{}: {:#?}", list[0], shown.texts));
            }
            let words = words_of(arm);
            for table in &shown.tables {
                if !words.contains(table.as_str()) {
                    wrong.push(format!("{}: its words do not take {table}", list[0]));
                }
            }
            for argument in &shown.unknown {
                wrong.push(format!("{}: tr({argument}) is in no table", list[0]));
            }
            // The titles go through tr from the lists, which the translation test cannot see.
            if !include_str!("../../po/no_nb.po").contains(&format!("msgid \"{}\"\n", list[0])) {
                wrong.push(format!("{} is not translated", list[0]));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A search finds a choice drawn from a table, in English and as shown: a rendering
    /// intent, a profile, a fade, a theme and a language. Each once found nothing. The English
    /// words find them in every language the window is shown in. Before, a search for
    /// "automatic" found the language's choice only in an English window.
    #[test]
    fn the_search_finds_the_choices_of_tables() {
        let themes = ["Nord".to_owned()];
        for language in language_codes() {
            lang::set_language_of_this_test(language);
            for (query, section) in [
                ("perceptual", 6),
                ("colorimetric", 6),
                ("adobe", 6),
                ("p3", 6),
                ("long", 3),
                ("short", 3),
                ("nord", 0),
                ("automatic", 0),
                ("english", 0),
                ("deutsch", 0),
                ("rgb", 2),
            ] {
                let found = super::sections_shown(query, &themes)[section];
                assert!(found, "{query} in the language {language:?}");
            }
        }
        lang::set_language_of_this_test(lang::ENGLISH);
    }

    #[test]
    fn a_search_finds_every_word_in_either_language() {
        assert!(section_matches("", LOOK, &[]));
        assert!(section_matches("  ", LOOK, &[]));
        assert!(section_matches("theme", LOOK, &[]));
        assert!(section_matches("save theme", LOOK, &[]));
        assert!(!section_matches("theme slideshow", LOOK, &[]));
        assert!(section_matches(
            "rotate",
            KEYBOARD,
            &["Rotate Clockwise".to_owned()]
        ));
        // The preload estimate, made with tf!: its template's words.
        assert!(section_matches("each image at most", MEMORY, &[]));
    }

    /// Esc in Preferences clears a search first and closes the window the next time; with no
    /// search, or one of only spaces, it closes at once.
    #[test]
    fn escape_clears_the_preferences_search_then_closes() {
        use eframe::egui::{Event, Key, RawInput};
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = app_on(&dir);
        let escape = |app: &mut crate::App| {
            let input = RawInput {
                events: vec![Event::Key {
                    key: Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                }],
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| app.preferences_window(ui.ctx()));
        };
        app.preferences.show();
        app.preferences.query = "zoom".into();
        escape(&mut app);
        assert!(app.preferences.open && app.preferences.query.is_empty());
        escape(&mut app);
        assert!(!app.preferences.open);
        app.preferences.show();
        app.preferences.query = "  ".into();
        escape(&mut app);
        assert!(!app.preferences.open && app.preferences.query.is_empty());
        // A dialog on top of Preferences takes the Esc, and Preferences stays open.
        app.preferences.show();
        app.dialogs.ask_trash_folder(&dir);
        escape(&mut app);
        assert!(app.preferences.open);
    }

    /// A setting changed during a drag is saved when Esc closes Preferences before the
    /// pointer is let go. It was lost, as only the window's own closure saved it.
    #[test]
    fn a_change_during_a_drag_is_saved_when_preferences_closes() {
        use eframe::egui::{Event, Key, PointerButton, RawInput, pos2};
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = app_on(&dir);
        app.preferences.show();
        app.preferences.has_unsaved = true;
        let input = RawInput {
            events: vec![
                Event::PointerButton {
                    pos: pos2(1.0, 1.0),
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
                Event::Key {
                    key: Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| app.preferences_window(ui.ctx()));
        assert!(!app.preferences.open && !app.preferences.has_unsaved);
    }

    /// The keyboard section lists every action built in, also one without a default key, so
    /// that each can be given a key of its own. Before, it listed only those of `SHORTCUTS`.
    #[test]
    fn every_action_built_in_can_be_given_a_key() {
        let listed = super::key_actions();
        for action in crate::ui::actions::ALL.iter().filter(|a| a.is_in_build()) {
            assert!(listed.contains(action), "{action:?}");
        }
    }

    /// Esc in another field of Preferences, such as the custom window title, only leaves the
    /// field, and Esc in an open combo box only closes it. Both once closed Preferences too.
    /// Esc on a checkbox that Tab moved to closes Preferences at once, as a checkbox does not
    /// take the Esc. It once needed a second Esc.
    #[test]
    fn escape_in_a_field_or_popup_keeps_preferences_open() {
        use eframe::egui::{self, Event, Key, RawInput};
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = app_on(&dir);
        app.preferences.show();
        let field = egui::Id::unique("a field of Preferences");
        let (mut text, mut checked) = (String::new(), false);
        // Draws a frame with a text field and a checkbox, and gives the focus to the one named.
        let mut frame = |app: &mut crate::App, events: Vec<Event>, focus: &str, popup: bool| {
            let input = RawInput {
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                app.preferences_window(ui.ctx());
                let text_field = ui.add(egui::TextEdit::singleline(&mut text).id(field));
                let check = ui.checkbox(&mut checked, "a checkbox of Preferences");
                match focus {
                    "field" => text_field.request_focus(),
                    "checkbox" => check.request_focus(),
                    _ => {}
                }
                if popup {
                    egui::Popup::open_id(ui.ctx(), egui::Id::unique("a combo box"));
                }
                app.note_focus(ui.ctx());
            });
        };
        let esc = || {
            vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }]
        };
        frame(&mut app, Vec::new(), "field", false);
        frame(&mut app, esc(), "", false);
        assert!(
            app.preferences.open,
            "Esc that left a field closed Preferences"
        );
        frame(&mut app, Vec::new(), "", true);
        frame(&mut app, esc(), "", false);
        assert!(
            app.preferences.open,
            "Esc that closed a popup closed Preferences"
        );
        frame(&mut app, Vec::new(), "checkbox", false);
        frame(&mut app, esc(), "", false);
        std::fs::remove_dir_all(dir).unwrap();
        assert!(
            !app.preferences.open,
            "Esc on a checkbox did not close Preferences"
        );
    }

    /// A search for an action that is not built in, such as Play Video without video, does
    /// not open the keyboard section, which would then list every action.
    #[test]
    fn the_search_finds_only_listed_actions() {
        let listed = super::key_actions();
        for s in SHORTCUTS.iter().filter(|s| !listed.contains(&s.0)) {
            let query = s.0.english().to_lowercase();
            assert!(!super::sections_shown(&query, &[])[1], "{query}");
        }
    }

    /// Ctrl+C and Ctrl+X can be chosen as keys, though egui-winit sends them as Copy and Cut
    /// events instead of key presses. The Copy and Cut keys send the same events with no
    /// modifier held, and they are chosen as Ctrl+C and Ctrl+X, as `App::shortcut` reads them.
    #[test]
    fn ctrl_c_and_ctrl_x_can_be_chosen() {
        for (held, event, key) in [
            (actions::CTRL, egui::Event::Copy, egui::Key::C),
            (actions::CTRL, egui::Event::Cut, egui::Key::X),
            (egui::Modifiers::NONE, egui::Event::Copy, egui::Key::C),
        ] {
            let ctx = egui::Context::default();
            ctx.begin_pass(egui::RawInput {
                events: vec![egui::Event::ModifiersChanged(held), event],
                ..Default::default()
            });
            assert_eq!(ctx.input(super::pressed_key), Some((key, actions::CTRL)));
        }
    }

    /// Choosing a key ends when its row is no longer drawn: with the Keyboard shortcuts header
    /// closed, and with Preferences closed.
    #[test]
    fn choosing_a_key_ends_with_its_row() {
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = app_on(&dir);
        let mut time = 0.0;
        let mut frame = |app: &mut crate::App| {
            time += 0.1;
            let input = eframe::egui::RawInput {
                time: Some(time),
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| app.preferences_window(ui.ctx()));
        };
        // The header starts closed.
        app.preferences.open = true;
        app.preferences.key_being_chosen_for = Some(Action::Next);
        frame(&mut app);
        assert_eq!(app.preferences.key_being_chosen_for, None);
        // A search for the action opens the header, so its row is drawn and the choosing stays.
        app.preferences.query = "next image".into();
        app.preferences.key_being_chosen_for = Some(Action::Next);
        frame(&mut app);
        assert_eq!(app.preferences.key_being_chosen_for, Some(Action::Next));
        // A closed window fades out first, drawing its rows a few frames more.
        app.preferences.open = false;
        for _ in 0..30 {
            frame(&mut app);
        }
        assert_eq!(app.preferences.key_being_chosen_for, None);
    }
}
