//! The values that settings choose among, as plain data: paper, layouts, themes and a default.

/// (the print_paper setting's value, the label the dialog shows, the size in points of 1/72 inch,
/// portrait). A photo paper's value has no space and no "×", so that it can be typed in the
/// settings file.
pub const PAPERS: [(&str, &str, [f32; 2]); 7] = [
    ("A4", "A4", [595.28, 841.89]),
    ("Letter", "Letter", [612.0, 792.0]),
    ("A3", "A3", [841.89, 1190.55]),
    ("A5", "A5", [419.53, 595.28]),
    ("Legal", "Legal", [612.0, 1008.0]),
    ("10x15cm", "10 × 15 cm", [283.46, 425.2]),
    ("13x18cm", "13 × 18 cm", [368.5, 510.24]),
];

/// The values of print_orientation. Another value turns the paper by the image, as "auto" does.
pub const ORIENTATIONS: [(&str, Orientation); 3] = [
    ("auto", Orientation::Auto),
    ("portrait", Orientation::Portrait),
    ("landscape", Orientation::Landscape),
];

/// Images per page, and their grid on a portrait page as [columns, rows].
pub const PER_PAGE: [(usize, [usize; 2]); 7] = [
    (1, [1, 1]),
    (2, [1, 2]),
    (4, [2, 2]),
    (6, [2, 3]),
    (9, [3, 3]),
    (12, [3, 4]),
    (20, [4, 5]),
];

/// View → Layout, as (the config value, the menu label, the panes as [columns, rows]).
pub(crate) const LAYOUTS: [(&str, &str, [usize; 2]); 4] = [
    ("1", "One Image", [1, 1]),
    ("2x1", "Two Side by Side", [2, 1]),
    ("1x2", "Two Above Each Other", [1, 2]),
    ("2x2", "Four (2 × 2)", [2, 2]),
];

/// "Desktop" sets nothing.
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

/// For the setting `added_format_memory_mb`, 4 GiB. The image a program writes is at most
/// `MAX_DECODE_BYTES`, and the rest is room for an interpreter and its libraries, such as Python
/// with NumPy, or Java.
pub const DEFAULT_MEMORY_MB: usize = 4096;

/// By the image, one wide image on a page goes landscape, and a sheet stays portrait.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Orientation {
    Auto,
    Portrait,
    Landscape,
}

impl Orientation {
    /// An unknown value gives `Auto`.
    pub(crate) fn from(setting: &str) -> Self {
        (ORIENTATIONS.iter().find(|o| o.0 == setting)).map_or(Self::Auto, |o| o.1)
    }
}
