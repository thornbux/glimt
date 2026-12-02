//! Glimt's look: Inter for text, Phosphor icons, rounder widgets with more room, and the
//! desktop's light or dark style and accent colour, from the XDG desktop portal (GNOME, KDE).

use crate::support::format::ShownText;
use crate::support::threads::{self, Busy};
use crate::support::threads::{Receiving, Took};
use eframe::egui;
use std::sync::Arc;
use std::sync::mpsc;

/// Phosphor icons (regular), by code point.
pub mod icon {
    pub const UP: &str = "\u{e08e}";
    pub const PLAY: &str = "\u{e3d0}";
    pub const STOP: &str = "\u{e46c}";
    pub const FOLDER: &str = "\u{e24a}";
    pub const CLOSE: &str = "\u{e4f6}";
    // The menus: submenu titles and rows that are no Action (those have Action::icon).
    pub const STACK: &str = "\u{e466}"; // stack
    pub const TOOL: &str = "\u{e596}"; // puzzle-piece
    pub const APP: &str = "\u{e5da}"; // app-window
    #[cfg(feature = "marks")]
    pub const STAR: &str = "\u{e46a}"; // star
    pub const ORIENTATION: &str = "\u{e094}"; // arrows-clockwise
    pub const LAYOUT: &str = "\u{e464}"; // squares-four
    pub const PALETTE: &str = "\u{e6c8}"; // palette
    pub const COLOUR: &str = "\u{e566}"; // drop-half
    pub const FILTER: &str = "\u{e434}"; // sliders-horizontal
    pub const SIZE: &str = "\u{e0a2}"; // arrows-out
    pub const ZOOM: &str = "\u{e310}"; // magnifying-glass-plus
    pub const MOON: &str = "\u{e330}"; // moon
    pub const SUN: &str = "\u{e472}"; // sun
    pub const MONITOR: &str = "\u{e32e}"; // monitor
    pub const SNOWFLAKE: &str = "\u{e5aa}"; // snowflake
    pub const HALF: &str = "\u{e18c}"; // circle-half
    pub const HALF_TILT: &str = "\u{e18e}"; // circle-half-tilt
    pub const SUN_DIM: &str = "\u{e474}"; // sun-dim
    pub const BRUSH: &str = "\u{e6f0}"; // paint-brush
    pub const CIRCLE: &str = "\u{e18a}"; // circle
    pub const SQUARE: &str = "\u{e45e}"; // square
    pub const COLUMNS: &str = "\u{e546}"; // columns
    pub const ROWS: &str = "\u{e5a2}"; // rows
    pub const GRID_FOUR: &str = "\u{e296}"; // grid-four
    pub const TOGETHER: &str = "\u{e0a6}"; // arrows-out-simple
    pub const CURSOR: &str = "\u{e1dc}"; // cursor
    pub const FOLDER_OPEN: &str = "\u{e256}"; // folder-open
    pub const RECENT: &str = "\u{e1a0}"; // clock-counter-clockwise
    pub const MOVE_IN: &str = "\u{e098}"; // arrows-down-up
    // Preferences' sections.
    pub const KEYBOARD: &str = "\u{e2d8}"; // keyboard
    pub const IMAGE: &str = "\u{e2ca}"; // image
    pub const LIST: &str = "\u{e2f2}"; // list-bullets
    pub const TRASH: &str = "\u{e4a6}"; // trash
    pub const CPU: &str = "\u{e610}"; // cpu
    #[cfg(feature = "video")]
    pub const FILM: &str = "\u{e792}"; // film-strip
    pub const DESKTOP: &str = "\u{e560}"; // desktop
    pub const STACK_PLUS: &str = "\u{edf6}"; // stack-plus
    pub const CARET_DOWN: &str = "\u{e136}"; // caret-down
    pub const CARET_RIGHT: &str = "\u{e13a}"; // caret-right
}

/// The themes that come with Glimt; "Desktop" sets nothing.
pub(crate) const BUILT_IN: [(&str, &str); 6] = [
    ("Desktop", ""),
    ("Light", include_str!("../../themes/Light.theme")),
    ("Dark", include_str!("../../themes/Dark.theme")),
    ("Nord", include_str!("../../themes/Nord.theme")),
    // For low vision: white on black, and black on white.
    (
        "High Contrast",
        include_str!("../../themes/High Contrast.theme"),
    ),
    (
        "High Contrast Light",
        include_str!("../../themes/High Contrast Light.theme"),
    ),
];

/// The theme for those who ask the desktop for high contrast.
pub const HIGH_CONTRAST: &str = "High Contrast";

/// The light theme for low vision, black on white.
pub const HIGH_CONTRAST_LIGHT: &str = "High Contrast Light";

/// The contrast ratio by which a striped grid's stripe stands out from the panel and from the
/// window. egui's own stripe, the theme's faint colour, stood out by 1.04 in Dark and was hardly
/// seen.
const STRIPE_CONTRAST: f32 = 1.1;

/// A theme: what a `.theme` file sets, as `key=value` lines; what it leaves out follows the
/// desktop (light or dark, accent) or Glimt's defaults.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Theme {
    pub dark: Option<bool>,
    pub accent: Option<egui::Color32>,
    pub panel: Option<egui::Color32>,
    pub window: Option<egui::Color32>,
    pub field: Option<egui::Color32>,
    pub faint: Option<egui::Color32>,
    pub hover: Option<egui::Color32>,
    pub active: Option<egui::Color32>,
    pub border: Option<egui::Color32>,
    pub text: Option<egui::Color32>,
    pub radius: Option<u8>,
    pub text_size: Option<f32>,
}

impl Theme {
    /// Lines `key=value`; `#` starts a comment; colours as `#rrggbb`. Unknown keys and bad
    /// values are left out, so an older Glimt reads a newer theme.
    pub fn parse(text: &str) -> Theme {
        let mut t = Theme::default();
        for line in text.lines().map(str::trim) {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            let color = || {
                let hex = value.strip_prefix('#').filter(|h| h.len() == 6)?;
                let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
                Some(egui::Color32::from_rgb(r, g, b))
            };
            match key {
                "dark" => t.dark = value.parse().ok(),
                "accent" => t.accent = color(),
                "panel" => t.panel = color(),
                "window" => t.window = color(),
                "field" => t.field = color(),
                "faint" => t.faint = color(),
                "hover" => t.hover = color(),
                "active" => t.active = color(),
                "border" => t.border = color(),
                "text" => t.text = color(),
                "radius" => t.radius = value.parse::<u8>().ok().map(|r| r.min(20)),
                // "NaN" and "inf" parse as numbers; clamp keeps NaN as it is.
                "text_size" => {
                    t.text_size = (value.parse::<f32>().ok())
                        .filter(|s| s.is_finite())
                        .map(|s| s.clamp(10.0, 24.0))
                }
                _ => {}
            }
        }
        t
    }

    /// The theme as a file, every value filled in from what `ctx` shows now, to start a new one.
    /// Its accent is `accent`, the one the look was made from (`accent_of`), as the selection's
    /// fill and the links' colour are worked out from it.
    pub fn file_from(ctx: &egui::Context, accent: egui::Color32) -> String {
        let (s, dark) = (ctx.style_of(ctx.theme()), ctx.theme() == egui::Theme::Dark);
        let v = &s.visuals;
        let hex = |c: egui::Color32| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
        let size = s
            .text_styles
            .get(&egui::TextStyle::Body)
            .map_or(14.0, |f| f.size);
        format!(
            "# Glimt theme: every value may be left out, to follow the desktop or the defaults.\n\
             dark={dark}\naccent={}\npanel={}\nwindow={}\nfield={}\nfaint={}\nhover={}\n\
             active={}\nborder={}\ntext={}\nradius={}\ntext_size={size:.1}\n",
            hex(accent),
            hex(v.panel_fill),
            hex(v.window_fill),
            hex(v.extreme_bg_color),
            hex(v.faint_bg_color),
            hex(v.widgets.hovered.bg_fill),
            hex(v.widgets.active.bg_fill),
            hex(v.window_stroke.color),
            hex(v.text_color()),
            v.widgets.inactive.corner_radius.nw,
        )
    }
}

/// What the desktop asks of the look, from the XDG desktop portal.
#[derive(Clone, Copy, Default)]
pub struct DesktopLook {
    /// Dark or light; `None` for no preference.
    pub dark: Option<bool>,
    pub accent: Option<egui::Color32>,
    /// High contrast, as GNOME's and KDE's accessibility settings set it.
    pub high_contrast: bool,
    /// The size of text, as GNOME's Large Text and text scaling set it.
    pub text_scale: Option<f32>,
    /// How much motion the desktop asks for, as GNOME's Reduce Animation and the portal's
    /// reduced-motion key set it.
    pub motion: Motion,
}

/// How much motion the desktop asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Motion {
    /// The desktop has not answered yet. What would only pulse is left out until it has, so a
    /// user who asked for less motion never sees it, also while a slow portal is asked.
    #[default]
    Unknown,
    /// Motion as usual, also when the desktop answered that it knows neither key.
    Full,
    /// Less motion: what would only pulse, such as the activity line, is left out.
    Reduced,
}

/// The themes to choose from, and the user's own theme files, as `read_theme_files` read them.
#[derive(PartialEq)]
pub(crate) struct ThemeFiles {
    /// The names of the themes: the built-in ones first, then the user's own.
    names: Vec<String>,
    /// The user's own themes by their names, also one that hides a built-in theme's file.
    own: Vec<(String, Theme)>,
}

impl Default for ThemeFiles {
    /// The built-in themes only, as before the user's own are read.
    fn default() -> Self {
        ThemeFiles {
            names: BUILT_IN.iter().map(|b| b.0.to_owned()).collect(),
            own: Vec::new(),
        }
    }
}

/// What the desktop says: its dark style and accent, and its screen profile. It also holds the
/// user's own theme files, read in the background, because they are in the home folder.
pub(crate) struct DesktopSettings {
    /// The desktop's dark style and accent colour, once read from the portal.
    look: DesktopLook,
    look_answer: Receiving<DesktopLook>,
    /// The desktop's screen profile file, once read from colord.
    screen_profile: Option<String>,
    screen_profile_answer: Receiving<Option<String>>,
    /// The themes as last read, the read that runs, and when the last one started.
    theme_files: ThemeFiles,
    theme_files_answer: Receiving<ThemeFiles>,
    theme_files_read_at: Option<std::time::Instant>,
}

impl DesktopSettings {
    /// The desktop asked in the background: gdbus takes a moment, and the window shows
    /// meanwhile and takes the desktop's look after. Its screen profile only if `profile`.
    pub(crate) fn new(ctx: &egui::Context, profile: bool) -> Self {
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        threads::spawn(
            Busy::NoPointer("the desktop's look, a look-up nobody waits for, shown when it comes"),
            move || {
                let _ = tx.send(read_desktop_look());
                repaint.request_repaint();
            },
        );
        let mut settings = DesktopSettings {
            look: Default::default(),
            look_answer: Receiving::of(rx),
            screen_profile: None,
            screen_profile_answer: profile
                .then(|| {
                    crate::images::colour::start_screen_wait();
                    crate::images::colour::read_desktop_screen(ctx)
                })
                .map_or_else(Receiving::none, Receiving::of),
            theme_files: ThemeFiles::default(),
            theme_files_answer: Receiving::none(),
            theme_files_read_at: None,
        };
        settings.read_theme_files_again(ctx);
        settings
    }

    /// Returns the names of the themes to choose from, as last read. They are read again in
    /// the background when they were read more than a second ago, so a menu kept open shows a
    /// theme file made or edited meanwhile.
    pub(crate) fn theme_names(&mut self, ctx: &egui::Context) -> Vec<String> {
        let is_old = (self.theme_files_read_at).is_none_or(|at| at.elapsed().as_secs() >= 1);
        if is_old {
            self.read_theme_files_again(ctx);
        }
        self.theme_files.names.clone()
    }

    /// Reads the theme files again in the background, unless a read runs already.
    pub(crate) fn read_theme_files_again(&mut self, ctx: &egui::Context) {
        if self.theme_files_answer.is_some() {
            return;
        }
        self.theme_files_read_at = Some(std::time::Instant::now());
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        threads::spawn(
            Busy::NoPointer(
                "the theme files' names, a look-up nobody waits for, shown when it comes",
            ),
            move || {
                let _ = tx.send(read_theme_files());
                ctx.request_repaint();
            },
        );
        self.theme_files_answer = Receiving::of(rx);
    }

    /// Returns the theme of that name: the user's file if there is one, else the built-in one,
    /// else "Desktop". The user's files are as last read.
    pub(crate) fn theme(&self, name: &str) -> Theme {
        match self.theme_files.own.iter().find(|own| own.0 == name) {
            Some((_, theme)) => theme.clone(),
            None => built_in_theme(name),
        }
    }

    /// The desktop's dark style, accent colour, contrast and text size.
    pub(crate) fn look(&self) -> DesktopLook {
        self.look
    }

    /// The desktop's screen profile file. Returns `None` until colord has told it, or when it
    /// has none.
    pub(crate) fn screen_profile(&self) -> Option<&str> {
        self.screen_profile.as_deref()
    }

    /// Asks colord for the desktop's screen profile in the background, unless it is known.
    pub(crate) fn ask_screen_profile(&mut self, ctx: &egui::Context) {
        if self.screen_profile.is_none() {
            self.screen_profile_answer =
                Receiving::of(crate::images::colour::read_desktop_screen(ctx));
        }
    }

    /// Takes what the desktop answered, and the theme files read. Returns whether its look
    /// came or a theme file changed, and whether a screen profile came.
    pub(crate) fn receive(&mut self) -> (bool, bool) {
        let look = match self.look_answer.take() {
            Took::Answer(look) => Some(look),
            _ => None,
        };
        if let Some(look) = look {
            self.look = look;
        }
        let mut screen = false;
        if let Took::Answer(path) = self.screen_profile_answer.take() {
            self.screen_profile = path;
            screen = self.screen_profile.is_some();
        }
        let mut themes_changed = false;
        if let Took::Answer(files) = self.theme_files_answer.take() {
            themes_changed = files != self.theme_files;
            self.theme_files = files;
        }
        (look.is_some() || themes_changed, screen)
    }

    /// Returns whether every thread that these settings started has answered and its answer
    /// was taken: the desktop's look, its screen profile and the theme files. A test that counts
    /// the frames that threads ask for waits for this first, as each answer wakes the window.
    #[cfg(test)]
    pub(crate) fn is_answered(&self) -> bool {
        self.look_answer.is_none()
            && self.screen_profile_answer.is_none()
            && self.theme_files_answer.is_none()
    }

    /// Sets the motion the desktop asked for, as its answer would, for a test that must not
    /// depend on the desktop it runs on.
    #[cfg(test)]
    pub(crate) fn answer_motion(&mut self, motion: Motion) {
        self.look.motion = motion;
    }
}

/// The Phosphor icons first (Inter has glyphs of its own at some of their code points), then
/// Inter, and egui's own fonts after them for the scripts and emoji Inter lacks. The Phosphor
/// file is cut to its icons, as the full one also has letters:
/// `pyftsubset Phosphor.ttf --unicodes=U+E000-F8FF --layout-features='' --output-file=...`
pub fn fonts(ctx: &egui::Context) {
    ctx.set_fonts(font_definitions());
}

/// The fonts that `fonts` gives the window, in the order of each family.
pub fn font_definitions() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    let mut add = |name: &str, bytes: &'static [u8]| {
        let data = egui::FontData::from_static(bytes);
        fonts.font_data.insert(name.to_owned(), Arc::new(data));
    };
    add(
        "Inter",
        include_bytes!("../../assets/fonts/Inter-Regular.ttf"),
    );
    add(
        "Phosphor",
        include_bytes!("../../assets/fonts/Phosphor.ttf"),
    );
    let families = &mut fonts.families;
    let proportional = families.entry(egui::FontFamily::Proportional).or_default();
    proportional.insert(0, "Phosphor".to_owned());
    proportional.insert(1, "Inter".to_owned());
    let monospace = families.entry(egui::FontFamily::Monospace).or_default();
    monospace.push("Phosphor".to_owned());
    fonts
}

/// Where more themes go: `$XDG_CONFIG_HOME/glimt/themes`, one `name.theme` file each.
pub fn own_themes_dir() -> Option<std::path::PathBuf> {
    crate::files::config::xdg_dir("XDG_CONFIG_HOME", ".config", "glimt").map(|d| d.join("themes"))
}

/// Whether `name` is one of the themes built in. Save as Theme refuses it, because a file of
/// that name would hide the built-in theme for good.
pub fn is_built_in(name: &str) -> bool {
    BUILT_IN.iter().any(|b| b.0 == name)
}

/// Returns a theme's name as menus show it. A built-in theme's name is in the language in use.
pub fn shown_name(name: &str) -> ShownText {
    // A theme of the user's is named by its file, which is shown escaped (#320).
    (BUILT_IN.iter().find(|b| b.0 == name)).map_or_else(
        || crate::support::format::escaped_name(name),
        |b| crate::support::lang::tr(b.0),
    )
}

/// Returns the themes to choose from and the user's own theme files, read from the user's
/// themes folder. It waits for the disk, so it is called in a thread of its own.
fn read_theme_files() -> ThemeFiles {
    let files: Vec<std::path::PathBuf> = (own_themes_dir().and_then(|d| std::fs::read_dir(d).ok()))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "theme"))
        .collect();
    let mut own: Vec<(String, Theme)> = (files.iter())
        .filter_map(|p| {
            let name = p.file_stem()?.to_string_lossy().into_owned();
            let text = crate::images::decode::read_text(p).ok()?;
            Some((name, Theme::parse(&text)))
        })
        .collect();
    own.sort_by_key(|(n, _)| n.to_lowercase());
    let names_built_in = BUILT_IN.iter().map(|b| b.0.to_owned());
    let own_names = (own.iter())
        .map(|(n, _)| n.clone())
        .filter(|n| !BUILT_IN.iter().any(|b| b.0 == n));
    ThemeFiles {
        names: names_built_in.chain(own_names).collect(),
        own,
    }
}

/// Returns the built-in theme of that name, or "Desktop" when there is none.
pub fn built_in_theme(name: &str) -> Theme {
    BUILT_IN
        .iter()
        .find(|b| b.0 == name)
        .map_or_else(Theme::default, |b| Theme::parse(b.1))
}

/// Returns the accent of a look: the theme's own, else the desktop's, else GNOME's blue.
pub(crate) fn accent_of(theme: &Theme, desktop_accent: Option<egui::Color32>) -> egui::Color32 {
    (theme.accent.or(desktop_accent)).unwrap_or(egui::Color32::from_rgb(0x35, 0x84, 0xe4))
}

/// Show `theme`, with the desktop's light or dark style and accent where it sets none.
pub fn apply(
    ctx: &egui::Context,
    theme: &Theme,
    desktop_dark: Option<bool>,
    desktop_accent: Option<egui::Color32>,
) {
    let dark = theme.dark.or(desktop_dark).unwrap_or(true);
    ctx.set_theme(if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    let accent = accent_of(theme, desktop_accent);
    for t in [egui::Theme::Dark, egui::Theme::Light] {
        ctx.style_mut_of(t, |s| apply_style(s, t == egui::Theme::Dark, accent, theme));
    }
}

fn apply_style(style: &mut egui::Style, dark: bool, accent: egui::Color32, theme: &Theme) {
    let gray = |v: u8| egui::Color32::from_gray(v);
    // The theme's own colour, or a gray for the dark style and one for the light style.
    let pick = |own: Option<egui::Color32>, on_dark: u8, on_light: u8| {
        own.unwrap_or(gray(if dark { on_dark } else { on_light }))
    };
    // The release tests' and the screenshots' build shows the text cursor without blinking,
    // so a shot at rest is the same in every run.
    #[cfg(feature = "test-hooks")]
    {
        style.visuals.text_cursor.blink = false;
    }
    let spacing = &mut style.spacing;
    spacing.item_spacing = egui::vec2(8.0, 6.0);
    spacing.button_padding = egui::vec2(8.0, 4.0);
    spacing.menu_margin = egui::Margin::same(6);
    spacing.window_margin = egui::Margin::same(12);
    if let Some(size) = theme.text_size {
        // The body text at that size, and every other text style in proportion to it.
        let defaults = egui::Style::default().text_styles;
        let body = defaults
            .get(&egui::TextStyle::Body)
            .map_or(size, |f| f.size);
        for (text_style, font) in style.text_styles.iter_mut() {
            font.size = defaults.get(text_style).map_or(font.size, |f| f.size) * size / body;
        }
    }
    let radius = theme.radius.unwrap_or(7);
    let (hover, active) = (pick(theme.hover, 58, 225), pick(theme.active, 70, 210));
    let visuals = &mut style.visuals;
    visuals.panel_fill = pick(theme.panel, 30, 246);
    visuals.window_fill = pick(theme.window, 36, 252);
    visuals.extreme_bg_color = pick(theme.field, 22, 255);
    visuals.faint_bg_color = pick(theme.faint, 34, 240);
    let border = pick(theme.border, 50, 215);
    visuals.window_stroke = egui::Stroke::new(1.0, border);
    visuals.window_corner_radius = egui::CornerRadius::same(radius.saturating_add(5));
    visuals.menu_corner_radius = egui::CornerRadius::same(radius.saturating_add(3));
    let shadow = egui::Shadow {
        offset: [0, 6],
        blur: 24,
        spread: 0,
        color: egui::Color32::from_black_alpha(if dark { 110 } else { 40 }),
    };
    visuals.window_shadow = shadow;
    visuals.popup_shadow = shadow;
    // Black on a light accent (yellow), white on a dark one.
    let light = 0.299 * accent.r() as f32 + 0.587 * accent.g() as f32 + 0.114 * accent.b() as f32;
    visuals.selection.stroke.color = gray(if light > 160.0 { 0 } else { 255 });
    visuals.selection.bg_fill = selection_fill(accent, visuals.selection.stroke.color);
    let widgets = &mut visuals.widgets;
    for state in [
        &mut widgets.noninteractive,
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        state.corner_radius = egui::CornerRadius::same(radius);
    }
    // A theme's text colour is each widget's own. egui's override of it would win over the text
    // colour of a selected widget, and put the theme's text on the accent. A pressed widget keeps
    // egui's strong colour, in which strong text is drawn too.
    if let Some(text) = theme.text {
        for state in [
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.open,
        ] {
            state.fg_stroke.color = text;
        }
    }
    // Flat buttons that light up under the pointer, as in GNOME and KDE. A theme that names a
    // border colour gets edges on fields and buttons too, which the contrast themes need.
    widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
    widgets.inactive.bg_stroke = theme
        .border
        .map_or(egui::Stroke::NONE, |c| egui::Stroke::new(1.0, c));
    widgets.hovered.weak_bg_fill = hover;
    widgets.hovered.bg_fill = hover;
    widgets.hovered.bg_stroke = egui::Stroke::NONE;
    widgets.active.weak_bg_fill = active;
    widgets.active.bg_fill = active;
    widgets.active.bg_stroke = egui::Stroke::NONE;
    widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, border);
    // The text of a label. egui's own grey on a dark look is so faint that no dim text could be
    // dimmer than it and still be read.
    widgets.noninteractive.fg_stroke.color = pick(theme.text, 190, 80);
    // Every striped grid takes this, so a theme file of the user's gets stripes that show too.
    visuals.grid.stripe_fill = Some(stripe_fill(visuals));
    visuals.weak_text_color = Some(weak_text_colour(visuals));
    visuals.hyperlink_color = link_colour(accent, visuals);
}

/// Works out the colour of a striped grid's stripes from the look's own colours. A grid is drawn
/// on the panel (the info panel) or on a window (the dialogs), so the stripe stands out from both
/// by `STRIPE_CONTRAST`. It is the background nearer the text, mixed toward the text, as long as
/// the text on it keeps WCAG AA (4.5). Where the text is too faint for that, as egui's grey text
/// is on the desktop's dark look, the stripe is the other background mixed away from the text:
/// toward black when that background is darker than the text, else toward white. That raises
/// the text's contrast instead, or keeps it where the background is black or white already.
fn stripe_fill(visuals: &egui::Visuals) -> egui::Color32 {
    use crate::ui::file_list::contrast;
    use egui::Color32;
    let text = visuals.text_color();
    let (panel, window) = (visuals.panel_fill, visuals.window_fill);
    let (nearer, further) = match contrast(text, panel) < contrast(text, window) {
        true => (panel, window),
        false => (window, panel),
    };
    // Away from the text is the side of the background, not the side the text contrasts more
    // with: grey text on white contrasts a little more with black, yet a darker stripe lowers it.
    let away = match contrast(further, Color32::BLACK) < contrast(text, Color32::BLACK) {
        true => Color32::BLACK,
        false => Color32::WHITE,
    };
    let stands_out = |stripe: &Color32| {
        contrast(panel, *stripe) >= STRIPE_CONTRAST && contrast(window, *stripe) >= STRIPE_CONTRAST
    };
    let shares = || (1..=100).map(|percent| percent as f32 / 100.0);
    let toward_the_text = shares()
        .map(|share| nearer.lerp_to_gamma(text, share))
        .take_while(|&stripe| contrast(text, stripe) >= 4.5)
        .find(stands_out);
    toward_the_text.unwrap_or_else(|| {
        // A look with no room either way, such as a user's theme whose text is faint on black,
        // gets black or white on the background's side, which never lowers the text's contrast.
        (shares().map(|share| further.lerp_to_gamma(away, share)))
            .find(stands_out)
            .unwrap_or(away)
    })
}

/// Works out the colour of dim text from the look's own colours: a weak label, the hint of a
/// text field, and the keys and icon of a menu's row. It is the text mixed toward the window,
/// at most as far as egui's own dim text is, and no further than keeps WCAG AA (4.5) on every
/// background dim text is drawn on. Those are the panel, a window, a grid's stripe, a text
/// field, a menu's row under the pointer and the calendar's days. Where the text itself is
/// fainter than that on one of them, which only a user's theme can be, dim text is the text.
fn weak_text_colour(visuals: &egui::Visuals) -> egui::Color32 {
    use crate::ui::file_list::contrast;
    let text = visuals.text_color();
    let backgrounds = [
        visuals.panel_fill,
        visuals.window_fill,
        visuals.grid_stripe_fill(),
        visuals.text_edit_bg_color(),
        visuals.widgets.hovered.weak_bg_fill,
        visuals.faint_bg_color,
    ];
    let most = ((1.0 - visuals.weak_text_alpha) * 100.0).round() as u32;
    (1..=most)
        .map(|percent| text.lerp_to_gamma(visuals.window_fill, percent as f32 / 100.0))
        .take_while(|&dim| (backgrounds.iter()).all(|&background| contrast(dim, background) >= 4.5))
        .last()
        .unwrap_or(text)
}

/// Works out the colour of a link from the accent. Links are drawn on the panel (the info
/// panel's), a window and a grid's stripe, so it is the accent mixed toward black or white,
/// whichever stands out more from the window, only as far as it needs to keep WCAG AA (4.5) on
/// each of them.
fn link_colour(accent: egui::Color32, visuals: &egui::Visuals) -> egui::Color32 {
    use crate::ui::file_list::contrast;
    use egui::Color32;
    let window = visuals.window_fill;
    let toward = match contrast(Color32::WHITE, window) > contrast(Color32::BLACK, window) {
        true => Color32::WHITE,
        false => Color32::BLACK,
    };
    let backgrounds = [visuals.panel_fill, window, visuals.grid_stripe_fill()];
    (0..=100)
        .map(|percent| accent.lerp_to_gamma(toward, percent as f32 / 100.0))
        .find(|&link| (backgrounds.iter()).all(|&background| contrast(link, background) >= 4.5))
        .unwrap_or(toward)
}

/// Works out the fill of a selected item, a menu's row that is on and selected text from the
/// accent and the `text` drawn on it, black or white. It is the accent mixed away from the text,
/// toward black under white text and toward white under black text, only as far as the text
/// needs to keep WCAG AA (4.5), so that the accent stays the desktop's or the theme's own.
fn selection_fill(accent: egui::Color32, text: egui::Color32) -> egui::Color32 {
    use crate::ui::file_list::contrast;
    use egui::Color32;
    let away = match contrast(text, Color32::BLACK) > contrast(text, Color32::WHITE) {
        true => Color32::BLACK,
        false => Color32::WHITE,
    };
    (0..=100)
        .map(|percent| accent.lerp_to_gamma(away, percent as f32 / 100.0))
        .find(|&fill| contrast(text, fill) >= 4.5)
        .unwrap_or(away)
}

/// The desktop's dark style, accent colour and contrast, from the XDG desktop portal; `None`
/// and false where it says nothing. Runs `gdbus`, so it belongs in a background thread.
pub fn read_desktop_look() -> DesktopLook {
    let read = |namespace: &str, key: &str| {
        let args = [
            "call",
            "--session",
            "--dest",
            "org.freedesktop.portal.Desktop",
            "--object-path",
            "/org/freedesktop/portal/desktop",
            "--method",
            "org.freedesktop.portal.Settings.ReadOne",
            namespace,
            key,
        ];
        crate::files::external::short_output_of("gdbus", &args, 1 << 16).unwrap_or_default()
    };
    DesktopLook {
        dark: parse_scheme(&read("org.freedesktop.appearance", "color-scheme")),
        accent: parse_accent(&read("org.freedesktop.appearance", "accent-color")),
        high_contrast: parse_contrast(&read("org.freedesktop.appearance", "contrast")),
        // GNOME's text scaling factor, from the portal too: gsettings in a Flatpak reads the
        // sandbox's settings, not the desktop's.
        text_scale: parse_scale(&read("org.gnome.desktop.interface", "text-scaling-factor")),
        motion: parse_motion(
            &read("org.freedesktop.appearance", "reduced-motion"),
            &read("org.gnome.desktop.interface", "enable-animations"),
        ),
    }
}

/// Parses the portal's "reduced-motion", "(<uint32 1>,)" when the desktop asks for less motion,
/// and GNOME's "enable-animations", "(<false>,)" when animations are off. Returns, when either
/// asks for less motion, `Motion::Reduced`. A desktop that knows neither key answers nothing,
/// which is `Motion::Full`.
fn parse_motion(reduced_motion: &str, enable_animations: &str) -> Motion {
    if parse_uint32_is_one(reduced_motion) || enable_animations.contains("<false>") {
        Motion::Reduced
    } else {
        Motion::Full
    }
}

/// "(<1.25>,)": GNOME's text scaling factor (1.25 for Large Text). Returns `None` elsewhere, or
/// outside 0.5–3.
fn parse_scale(text: &str) -> Option<f32> {
    let n = text.trim().trim_start_matches("(<").split('>').next()?;
    (n.parse::<f32>().ok()).filter(|s| (0.5..=3.0).contains(s))
}

/// "(<uint32 1>,)": 1 is high contrast, 0 none.
fn parse_contrast(text: &str) -> bool {
    parse_uint32_is_one(text)
}

/// Returns whether a portal's answer "(<uint32 N>,)" holds 1, as the contrast and the
/// reduced-motion keys answer when they are on.
fn parse_uint32_is_one(text: &str) -> bool {
    text.split("uint32 ")
        .nth(1)
        .is_some_and(|n| n.starts_with('1'))
}

/// "(<uint32 1>,)": 1 is dark, 2 light, 0 no preference.
fn parse_scheme(text: &str) -> Option<bool> {
    let n = text.split("uint32 ").nth(1)?.split('>').next()?.trim();
    match n {
        "1" => Some(true),
        "2" => Some(false),
        _ => None,
    }
}

/// "(<(0.93, 0.36, 0.0)>,)": red, green and blue from 0 to 1; outside that range means none.
fn parse_accent(text: &str) -> Option<egui::Color32> {
    let inner = text.split("<(").nth(1)?.split(")>").next()?;
    let c: Vec<f32> = inner
        .split(',')
        .filter_map(|v| v.trim().parse().ok())
        .collect();
    let [r, g, b] = c[..] else { return None };
    let ok = |v: f32| (0.0..=1.0).contains(&v);
    (ok(r) && ok(g) && ok(b))
        .then(|| egui::Color32::from_rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8))
}

#[cfg(test)]
mod tests {
    /// A theme of the user's is named by its file, which is shown escaped, and a built-in one
    /// by its translated name (#320).
    /// Risk: a theme file's name adds a line of its own to the menu or the notice.
    #[test]
    fn an_own_themes_name_is_shown_escaped() {
        assert_eq!(
            super::shown_name("Mine\nOnly the cached copy"),
            "Mine\\nOnly the cached copy"
        );
        assert_eq!(
            super::shown_name(super::BUILT_IN[0].0),
            crate::support::lang::tr(super::BUILT_IN[0].0)
        );
    }

    /// The portal's reduced-motion and GNOME's animations switch each ask for less motion, and
    /// no answer asks for none.
    /// Risk: the activity line pulses for a user whose desktop asked for less motion.
    #[test]
    fn less_motion_is_read_from_either_key() {
        use super::{Motion, parse_motion};
        assert_eq!(parse_motion("(<uint32 1>,)", ""), Motion::Reduced);
        assert_eq!(parse_motion("", "(<false>,)"), Motion::Reduced);
        assert_eq!(parse_motion("(<uint32 0>,)", "(<true>,)"), Motion::Full);
        assert_eq!(parse_motion("", ""), Motion::Full);
    }

    /// Save as Theme takes no built-in theme's name, and any other.
    #[test]
    fn a_built_in_name_is_told_from_an_own_one() {
        assert!(super::is_built_in("High Contrast Light"));
        assert!(!super::is_built_in("Mine"));
    }

    /// The desktop settings tell when the threads they started have answered and the answers
    /// were taken, so that a test that counts the frames threads ask for can wait for them
    /// first (#309).
    /// Risk: a test counts frames that a desktop settings thread asks for, and fails now and then.
    #[test]
    fn desktop_settings_tell_when_their_threads_answered() {
        let ctx = eframe::egui::Context::default();
        let mut settings = super::DesktopSettings::new(&ctx, false);
        assert!(!settings.is_answered());
        let took = std::time::Instant::now();
        while !settings.is_answered() {
            assert!(took.elapsed().as_secs() < 30, "no answer");
            settings.receive();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// The user's own theme files are read in the background, and a theme is taken from what
    /// was read: the user's file of that name, else the built-in theme, else Desktop's. A
    /// theme file of the user's is listed after the built-in themes.
    #[test]
    fn a_theme_is_taken_from_the_files_read() {
        let dir = super::own_themes_dir().unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let name = format!("glimt-test-theme-{}", std::process::id());
        let file = dir.join(format!("{name}.theme"));
        std::fs::write(&file, "dark=false\nradius=3\n").unwrap();
        let ctx = eframe::egui::Context::default();
        let mut settings = super::DesktopSettings::new(&ctx, false);
        let took = std::time::Instant::now();
        while !settings.theme_names(&ctx).contains(&name) && took.elapsed().as_secs() < 5 {
            settings.receive();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        std::fs::remove_file(&file).unwrap();
        let names = settings.theme_names(&ctx);
        let built_in_count = super::BUILT_IN.len();
        assert_eq!(
            names[..built_in_count],
            super::BUILT_IN.map(|b| b.0.to_owned())
        );
        assert!(names[built_in_count..].contains(&name), "{names:?}");
        assert_eq!(
            settings.theme(&name),
            super::Theme::parse("dark=false\nradius=3")
        );
        assert_eq!(settings.theme("Nord"), super::built_in_theme("Nord"));
        assert_eq!(settings.theme("none such"), super::Theme::default());
    }

    /// Every character of the UI text (and the comments, which cost nothing) is in Inter or
    /// Phosphor, or a Latin letter: egui 0.37 stopped bundling the emoji fonts, and a glyph no
    /// font has is drawn as nothing, as the U+23F7 triangle after "Sort by name" was.
    #[test]
    fn every_glyph_of_the_ui_text_is_in_a_font_glimt_ships() {
        // What Inter has, of the signs the texts use; the Phosphor icons are U+E000–F8FF.
        const IN_INTER: &str = "©«°±·»¿×–“”„…⁴←↑→↓≈★✓⬆";
        // Every source file and translation, read from src/ and po/: one added is checked unlisted.
        for (name, text) in crate::support::source_rules::sources() {
            for c in text.chars() {
                let fine = c.is_ascii()
                    || c.is_alphabetic()
                    || ('\u{e000}'..='\u{f8ff}').contains(&c)
                    || IN_INTER.contains(c);
                assert!(
                    fine,
                    "{name}: U+{:04X} {c:?} is in no font Glimt ships",
                    c as u32
                );
            }
        }
    }

    /// The portal's answers broken in thousands of ways: no panic.
    #[test]
    fn survives_broken_desktop_answers() {
        for seed in ["(<uint32 1>,)", "(<(0.93, 0.36, 0.0)>,)", "(<1.25>,)"] {
            for bytes in crate::support::test_support::broken(seed.as_bytes()) {
                let text = String::from_utf8_lossy(&bytes);
                super::parse_scheme(&text);
                super::parse_contrast(&text);
                super::parse_accent(&text);
                super::parse_scale(&text);
            }
        }
    }

    #[test]
    fn reads_the_portal() {
        assert_eq!(super::parse_scheme("(<uint32 1>,)\n"), Some(true));
        assert_eq!(super::parse_scheme("(<uint32 0>,)\n"), None);
        assert_eq!(super::parse_scheme(""), None);
        assert!(super::parse_contrast("(<uint32 1>,)\n"));
        assert!(!super::parse_contrast("(<uint32 0>,)\n") && !super::parse_contrast(""));
        assert_eq!(super::parse_scale("(<1.25>,)\n"), Some(1.25));
        assert_eq!(super::parse_scale("(<9.0>,)"), None);
        assert_eq!(super::parse_scale(""), None);
        let orange = super::parse_accent("(<(0.92941176891326904, 0.35686275362968445, 0.0)>,)\n");
        assert_eq!(orange, Some(eframe::egui::Color32::from_rgb(237, 91, 0)));
        // KDE and GNOME without an accent give a colour out of range.
        assert_eq!(super::parse_accent("(<(-1.0, -1.0, -1.0)>,)"), None);
    }

    #[test]
    fn reads_themes() {
        let t = super::Theme::parse(
            "# x\ndark = true\naccent=#88c0d0\nradius=99\ntext=#fff\nnew_key=1\n",
        );
        assert_eq!(t.dark, Some(true));
        assert_eq!(
            t.accent,
            Some(eframe::egui::Color32::from_rgb(0x88, 0xc0, 0xd0))
        );
        assert_eq!(t.radius, Some(20));
        assert_eq!(t.text, None);
        assert_eq!(super::Theme::parse("text_size=NaN").text_size, None);
        // Every built-in theme reads, and sets what it says.
        for (name, text) in super::BUILT_IN {
            let t = super::Theme::parse(text);
            assert_eq!(t == super::Theme::default(), name == "Desktop", "{name}");
        }
        // A saved theme reads back as it was shown, also where the selection's fill is darker
        // than the accent (Dark), as Save as Theme writes the accent the look was made from.
        for name in ["Nord", "Dark"] {
            let (shown, again) = (
                eframe::egui::Context::default(),
                eframe::egui::Context::default(),
            );
            let theme = super::built_in_theme(name);
            super::apply(&shown, &theme, None, None);
            let file = super::Theme::file_from(&shown, super::accent_of(&theme, None));
            let saved = super::Theme::parse(&file);
            super::apply(&again, &saved, None, None);
            let look = |ctx: &eframe::egui::Context| {
                let v = ctx.global_style().visuals.clone();
                (v.selection, v.hyperlink_color, v.panel_fill, v.text_color())
            };
            assert_eq!(look(&again), look(&shown), "{name}");
        }
        let nord = super::built_in_theme("Nord");
        let ctx = eframe::egui::Context::default();
        super::apply(&ctx, &nord, None, None);
        let saved = super::Theme::parse(&super::Theme::file_from(
            &ctx,
            super::accent_of(&nord, None),
        ));
        assert_eq!(
            (saved.accent, saved.panel, saved.text),
            (nord.accent, nord.panel, nord.text)
        );
    }

    /// A link keeps WCAG AA (4.5) on the panel, a window and a grid's stripe in every built-in
    /// theme on a dark and on a light desktop, and with a desktop's orange or yellow accent. An
    /// accent that needs it is changed only as far as the link needs (under 5 where it changed).
    /// Risk: a link in GNOME's blue on a light window (3.7) or on a stripe (3.1).
    #[test]
    fn links_are_readable_in_every_look() {
        use crate::ui::file_list::contrast;
        use eframe::egui::Color32;
        let orange = Color32::from_rgb(0xed, 0x5b, 0x00);
        let yellow = Color32::from_rgb(0xf6, 0xd3, 0x2d);
        for (name, _) in super::BUILT_IN {
            for desktop_dark in [true, false] {
                for desktop_accent in [None, Some(orange), Some(yellow)] {
                    let ctx = eframe::egui::Context::default();
                    let theme = super::built_in_theme(name);
                    super::apply(&ctx, &theme, Some(desktop_dark), desktop_accent);
                    let visuals = ctx.global_style().visuals.clone();
                    let (link, accent) = (
                        visuals.hyperlink_color,
                        super::accent_of(&theme, desktop_accent),
                    );
                    let look = format!("{name}, dark desktop {desktop_dark}, {desktop_accent:?}");
                    let backgrounds = [
                        visuals.panel_fill,
                        visuals.window_fill,
                        visuals.grid_stripe_fill(),
                    ];
                    let lowest = (backgrounds.iter())
                        .map(|&background| contrast(link, background))
                        .fold(f32::MAX, f32::min);
                    assert!(lowest >= 4.5, "{look}: the link {link:?} at {lowest}");
                    assert!(
                        link == accent || lowest < 5.0,
                        "{look}: {accent:?} became {link:?}"
                    );
                }
            }
        }
    }

    /// The text drawn on the selection's fill (a selected item, a menu's row that is on, selected
    /// text) keeps WCAG AA (4.5) in every built-in theme on a dark and on a light desktop, and
    /// with a desktop's orange or yellow accent. egui draws it in the theme's override of the
    /// text colour where there is one, else in the selection's own. An accent that needs it is
    /// darkened or lightened only as far as the text needs (under 5).
    /// Risk: white text on Dark's or GNOME's blue (3.3, 3.8), or a theme's own text colour on
    /// its accent (white on High Contrast's gold, 1.4), which could hardly be read.
    #[test]
    fn text_on_the_selection_is_readable_in_every_look() {
        use crate::ui::file_list::contrast;
        use eframe::egui::Color32;
        let orange = Color32::from_rgb(0xed, 0x5b, 0x00);
        let yellow = Color32::from_rgb(0xf6, 0xd3, 0x2d);
        for (name, _) in super::BUILT_IN {
            for desktop_dark in [true, false] {
                for desktop_accent in [None, Some(orange), Some(yellow)] {
                    let ctx = eframe::egui::Context::default();
                    let theme = super::built_in_theme(name);
                    super::apply(&ctx, &theme, Some(desktop_dark), desktop_accent);
                    let visuals = ctx.global_style().visuals.clone();
                    let (fill, accent) = (
                        visuals.selection.bg_fill,
                        super::accent_of(&theme, desktop_accent),
                    );
                    let text =
                        (visuals.override_text_color).unwrap_or(visuals.selection.stroke.color);
                    let ratio = contrast(text, fill);
                    let look = format!("{name}, dark desktop {desktop_dark}, {desktop_accent:?}");
                    assert!(ratio >= 4.5, "{look}: {text:?} on {fill:?}: {ratio}");
                    assert!(
                        fill == accent || ratio < 5.0,
                        "{look}: {accent:?} became {fill:?}"
                    );
                }
            }
        }
    }

    /// A striped grid's stripe stands out from the panel and from the window by
    /// `STRIPE_CONTRAST`, and the text, the strong text and a button's text on it keep WCAG AA
    /// (4.5), in every built-in theme on a dark and on a light desktop.
    /// Risk: the stripes vanish in a theme, as egui's faint colour did in Dark (1.04), or make
    /// the text on them hard to read.
    #[test]
    fn stripes_show_in_every_theme_and_keep_the_text_readable() {
        use crate::ui::file_list::contrast;
        for (name, _) in super::BUILT_IN {
            for desktop_dark in [true, false] {
                let ctx = eframe::egui::Context::default();
                super::apply(&ctx, &super::built_in_theme(name), Some(desktop_dark), None);
                let visuals = ctx.global_style().visuals.clone();
                let stripe = visuals.grid_stripe_fill();
                let look = format!("{name}, dark desktop {desktop_dark}");
                for background in [visuals.panel_fill, visuals.window_fill] {
                    let ratio = contrast(stripe, background);
                    assert!(
                        ratio >= super::STRIPE_CONTRAST,
                        "{look}: the stripe {stripe:?} stands out from {background:?} by {ratio}"
                    );
                }
                let texts = [
                    visuals.text_color(),
                    visuals.strong_text_color(),
                    visuals.widgets.inactive.text_color(),
                ];
                for text in texts {
                    let ratio = contrast(text, stripe);
                    assert!(ratio >= 4.5, "{look}: {text:?} on the stripe: {ratio}");
                }
            }
        }
    }

    /// In a user's theme whose text only just keeps WCAG AA (4.5) on its background, light or
    /// dark, the stripe never lowers the text's contrast.
    /// Risk: the stripe taken toward the side the text is on, so #767676 on white falls to 4.06.
    #[test]
    fn stripes_keep_a_users_faint_text_readable() {
        use crate::ui::file_list::contrast;
        for (dark, background, text) in [
            ("false", "#ffffff", "#767676"),
            ("true", "#000000", "#757575"),
        ] {
            let theme = super::Theme::parse(&format!(
                "dark={dark}\npanel={background}\nwindow={background}\ntext={text}\n"
            ));
            let ctx = eframe::egui::Context::default();
            super::apply(&ctx, &theme, None, None);
            let visuals = ctx.global_style().visuals.clone();
            let (text, stripe) = (visuals.text_color(), visuals.grid_stripe_fill());
            let (on_stripe, on_panel) =
                (contrast(text, stripe), contrast(text, visuals.panel_fill));
            assert!(
                on_stripe >= 4.5 && on_stripe >= on_panel,
                "{text:?} on the stripe {stripe:?}: {on_stripe}, on the panel {on_panel}"
            );
        }
    }

    /// Dim text keeps WCAG AA (4.5) on every background it is drawn on, and reads as dimmer than
    /// the text: the text stands out from the window by at least 1.25 times as much. This holds
    /// in every built-in theme on a dark and on a light desktop.
    /// Risk: a weak label, a hint or a menu's keys that cannot be read, as egui's own dim text
    /// (2.5 to 2.9 in most themes) could not, or dim text that looks like the text.
    #[test]
    fn dim_text_is_readable_and_dimmer_in_every_theme() {
        use crate::ui::file_list::contrast;
        for (name, _) in super::BUILT_IN {
            for desktop_dark in [true, false] {
                let ctx = eframe::egui::Context::default();
                super::apply(&ctx, &super::built_in_theme(name), Some(desktop_dark), None);
                let visuals = ctx.global_style().visuals.clone();
                let (text, dim) = (visuals.text_color(), visuals.weak_text_color());
                let look = format!("{name}, dark desktop {desktop_dark}");
                let backgrounds = [
                    ("panel", visuals.panel_fill),
                    ("window", visuals.window_fill),
                    ("stripe", visuals.grid_stripe_fill()),
                    ("text field", visuals.text_edit_bg_color()),
                    (
                        "row under the pointer",
                        visuals.widgets.hovered.weak_bg_fill,
                    ),
                    ("calendar day", visuals.faint_bg_color),
                ];
                for (what, background) in backgrounds {
                    let ratio = contrast(dim, background);
                    assert!(
                        ratio >= 4.5,
                        "{look}: dim text {dim:?} on the {what}: {ratio}"
                    );
                }
                let dimmer =
                    contrast(text, visuals.window_fill) / contrast(dim, visuals.window_fill);
                assert!(
                    dimmer >= 1.25,
                    "{look}: dim text is dimmer by only {dimmer}"
                );
            }
        }
    }

    /// Theme files broken in thousands of ways: read without a panic.
    #[test]
    fn survives_broken_themes() {
        let seed = "dark = true\naccent=#88c0d0\nradius=9\ntext=#fff\ntext_size=15\n";
        for bytes in crate::support::test_support::broken(seed.as_bytes()) {
            super::Theme::parse(&String::from_utf8_lossy(&bytes));
        }
    }
}
