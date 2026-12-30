//! The image area: decoding the shown image and its neighbours, zoom and fit, panes and Compare,
//! painting, and the wheel.

use crate::files::config::Config;
use crate::files::external::is_video;
use crate::files::file_io::Identity;
use crate::images::decode::jpeg_part;
use crate::images::decode::{Decoded, ImagePart, catch_panic_as_error, decode, histogram};
use crate::model::list::LoadedImage;
use crate::support::format::{ShownText, escaped_name, fill_template};
use crate::support::lang::tr;
use crate::support::test_hooks::noted;
use crate::support::threads::{STUCK_AFTER, lock_even_if_poisoned};
use crate::ui::actions::{Action, KIOSK_ACTIONS};
use crate::ui::menus::{DrawShown, PaintShown, ShownLayout, ShownTip};
use crate::ui::menus::{checkbox, menu_item, scroll_menu, with_icon};
use crate::viewer::blurred_background::small_blurred;
use crate::viewer::crop::Crop;
use crate::viewer::large_image::{ZoomedPart, eighths_for, is_too_large_for_one_texture};
use crate::viewer::large_image::{part_rect, visible_part};
use crate::{app_id, ui::theme};
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;

/// View → Layout, as (the config value, the menu label, the panes as [columns, rows]).
pub(crate) const LAYOUTS: [(&str, &str, [usize; 2]); 4] = [
    ("1", "One Image", [1, 1]),
    ("2x1", "Two Side by Side", [2, 1]),
    ("1x2", "Two Above Each Other", [1, 2]),
    ("2x2", "Four (2 × 2)", [2, 2]),
];

/// Of one pane in `pane_map`.
const MAP_CELL: egui::Vec2 = egui::vec2(9.0, 7.0);

/// How long a warning stays under later notices once drawn, so that it can be read and read out.
const READ_TIME: std::time::Duration = std::time::Duration::from_secs(5);

/// Opaque and dark, so that a notice's text reads over any image and in every theme.
const NOTICE_CARD: egui::Color32 = egui::Color32::from_rgb(30, 30, 34);
const NOTICE_HEADING: egui::Color32 = egui::Color32::from_gray(242);
const NOTICE_DETAIL: egui::Color32 = egui::Color32::from_gray(200);
/// egui's light red, which the release tests look for.
const NOTICE_ERROR: egui::Color32 = egui::Color32::from_rgb(255, 128, 128);
const NOTICE_INFO: egui::Color32 = egui::Color32::from_rgb(120, 170, 255);
/// In points, as the two below.
const NOTICE_STRIPE: f32 = 5.0;
const NOTICE_PADDING: f32 = 16.0;
/// With the gap after it.
const NOTICE_SIGN: f32 = 30.0;

/// A texture shown and its image's size, which a fade goes from.
type ShownTexture = (egui::TextureHandle, [usize; 2]);

/// The name in the list and the identity of the file an image was drawn from.
type LastDrawnFile = (std::ffi::OsString, Identity);

/// The image area of the last frame, which the projector follows. `area` is in points, `scale` in
/// screen pixels per image pixel, and `pointer` is measured from the image's centre.
#[derive(Clone, Copy)]
pub(crate) struct ImageArea {
    area: egui::Rect,
    ppp: f32,
    scale: f32,
    pan: egui::Vec2,
    zoomed: bool,
    pointer: Option<egui::Vec2>,
}

#[derive(Clone, Debug, PartialEq)]
enum DecodeSize {
    Shown,
    Full,
    /// The part on screen of a JPEG too large to decode whole (`large_image`), while the
    /// `ZoomedPart` that asked for it still wants it.
    Part(ImagePart, crate::viewer::large_image::PartWanted),
}

struct DecodeJob {
    size: DecodeSize,
    path: PathBuf,
    page: crate::images::decode::PageNumber,
    /// As `pending` knows it.
    request_number: u64,
    /// The box to shrink into as it was when the decode was asked for, whatever the view did since.
    max_box: [u32; 2],
}

/// The decoding of the shown image and its neighbours.
pub(crate) struct Decoding {
    /// The files to keep decoded, the shown one first. The workers skip jobs outside it. It holds
    /// paths, not places, because a list read again moves the shown image while its job waits.
    kept_images: Arc<Mutex<Vec<PathBuf>>>,
    /// How many of the first `kept_images` may be decoded at full resolution: the shown one and the
    /// compared one.
    full_resolution_count: Arc<AtomicUsize>,
    /// The images the window waits for, which the walk of a tree on a share lets go first
    /// (`App::publish_awaited_images`).
    images_awaited: crate::model::listing::ImagesAwaited,
    preload: Arc<AtomicUsize>,
    /// Whether the workers apply the EXIF orientation.
    auto_rotate: Arc<AtomicBool>,
    /// The box the shown image is shrunk into, unturned, and the view's size. The box depends on
    /// the fit mode, and in Fill on the image's own shape.
    view_box: [u32; 2],
    view_area: [u32; 2],
    max_side: u32,
    decode_requests: mpsc::Sender<DecodeJob>,
    decoded: mpsc::Receiver<Decoded>,
    last_request_number: u64,
    /// The last image drawn, which stays on screen until the next one is decoded.
    last_drawn: Option<(egui::TextureHandle, [usize; 2], LastDrawnFile)>,
    /// When a slideshow's fade began, and what each pane showed before.
    fade: Option<(Instant, Vec<Option<ShownTexture>>)>,
    /// When the shown image was opened: the clock of an animation.
    opened: Instant,
    /// Taken when the first image is shown, for the "first image:" line that the release tests
    /// read.
    started: Option<Instant>,
    /// How many frames took each number of milliseconds of the window thread's time, the last entry
    /// that many or more, for the "frames:" line that the release tests read. The slowest frame
    /// alone varies with one-off work such as Select All.
    frame_ms: [u32; 256],
    profile_changes: crate::images::colour::ProfileChanges,
    zoomed_part: Option<ZoomedPart>,
    /// The file whose part djpeg could not decode, and why. It is decoded whole at a fraction of
    /// its size instead.
    part_failed: Option<(PathBuf, ShownText)>,
    /// Those that a decode found at the name of a file in the list.
    other_files_found: std::collections::HashSet<(PathBuf, crate::files::file_io::Identity)>,
    backdrops: crate::viewer::blurred_background::Backdrops,
}

impl Decoding {
    /// Starts `workers` decoder workers.
    pub(crate) fn new(ctx: &egui::Context, config: &Config, workers: usize) -> Self {
        let kept_images = Arc::new(Mutex::new(Vec::new()));
        let full_resolution_count = Arc::new(AtomicUsize::new(1));
        let preload = Arc::new(AtomicUsize::new(config.preload));
        let auto_rotate = Arc::new(AtomicBool::new(config.auto_rotate));
        let images_awaited = crate::model::listing::ImagesAwaited::default();
        let (decode_requests, decoded) = spawn_decoders(
            ctx,
            workers,
            (&kept_images, &images_awaited),
            &full_resolution_count,
            &auto_rotate,
        );
        Decoding {
            kept_images,
            full_resolution_count,
            images_awaited,
            preload,
            auto_rotate,
            view_box: [1920, 1080],
            view_area: [1920, 1080],
            max_side: 8192,
            decode_requests,
            decoded,
            last_request_number: 0,
            last_drawn: None,
            fade: None,
            opened: Instant::now(),
            started: Some(Instant::now()),
            frame_ms: [0; 256],
            profile_changes: Default::default(),
            zoomed_part: None,
            part_failed: None,
            other_files_found: Default::default(),
            backdrops: Default::default(),
        }
    }

    pub(crate) fn preload_count(&self) -> usize {
        self.preload.load(Ordering::Relaxed)
    }

    pub(crate) fn images_awaited(&self) -> &crate::model::listing::ImagesAwaited {
        &self.images_awaited
    }

    pub(crate) fn profile_changes(&mut self) -> &mut crate::images::colour::ProfileChanges {
        &mut self.profile_changes
    }

    /// Shared with the thumbnail workers.
    pub(crate) fn auto_rotate(&self) -> &Arc<AtomicBool> {
        &self.auto_rotate
    }

    pub(crate) fn set_auto_rotate(&self, on: bool) {
        self.auto_rotate.store(on, Ordering::Relaxed);
    }

    pub(crate) fn set_preload(&self, n: usize) {
        self.preload.store(n, Ordering::Relaxed);
    }

    pub(crate) fn set_max_side(&mut self, side: u32) {
        self.max_side = side;
    }

    pub(crate) fn view_box(&self) -> [u32; 2] {
        self.view_box
    }

    /// Starts the clock of an animation again.
    pub(crate) fn image_opened(&mut self) {
        self.opened = Instant::now();
    }

    /// Forgets the zoomed part of the image that is left. A djpeg still at work on it is stopped
    /// (#406), and one that failed is tried again when the image is shown again (#391).
    pub(crate) fn forget_zoomed_part(&mut self) {
        self.zoomed_part = None;
        self.part_failed = None;
    }

    pub(super) fn backdrops(&mut self) -> &mut crate::viewer::blurred_background::Backdrops {
        &mut self.backdrops
    }

    pub(crate) fn stop_fade(&mut self) {
        self.fade = None;
    }

    /// Fades in from what the panes showed `before`.
    pub(crate) fn fade_from(&mut self, before: Option<Vec<Option<ShownTexture>>>) {
        self.fade = before.map(|b| (Instant::now(), b));
    }

    /// Frames count from the first image on.
    pub(crate) fn counts_frames(&self) -> bool {
        self.started.is_none()
    }

    pub(crate) fn count_frame(&mut self, ms: u64) {
        self.frame_ms[(ms as usize).min(255)] += 1;
    }

    pub(crate) fn frame_times(&self) -> &[u32; 256] {
        &self.frame_ms
    }
}

pub(crate) struct Zoom {
    /// Screen pixels per image pixel. `None` fits the window.
    level: Option<f32>,
    offset: egui::Vec2,
    /// How far the image can be panned each way, in points.
    max_pan: egui::Vec2,
    /// The scale painted last, for the status bar.
    last_scale: f32,
    /// Notches not yet turned into an image step (wheel_zoom off).
    wheel_notches: f32,
}

impl Default for Zoom {
    fn default() -> Self {
        Zoom {
            level: None,
            offset: egui::Vec2::ZERO,
            max_pan: egui::Vec2::ZERO,
            last_scale: 1.0,
            wheel_notches: 0.0,
        }
    }
}

impl Zoom {
    pub(crate) fn fit(&mut self) {
        self.level = None;
        self.offset = egui::Vec2::ZERO;
    }

    pub(crate) fn one_to_one(&mut self) {
        self.level = Some(1.0);
    }

    pub(crate) fn is_fitted(&self) -> bool {
        self.level.is_none()
    }

    /// How far the image can be moved each way, in points.
    pub(crate) fn pan_room(&self) -> egui::Vec2 {
        self.max_pan
    }

    /// Moves the image by `d` points, no further than it can go.
    pub(crate) fn pan_by(&mut self, d: egui::Vec2) {
        self.offset = (self.offset + d).clamp(-self.max_pan, self.max_pan);
    }

    pub(crate) fn scale_shown(&self) -> f32 {
        self.last_scale
    }

    #[cfg(test)]
    pub(crate) fn set_pan_room(&mut self, room: egui::Vec2) {
        self.max_pan = room;
    }
}

/// What belongs to the image shown. It is made anew as a whole when the image is left
/// (`leave_image`), so nothing of one image stays for the next, also not a field added later. The
/// zoom is not here, because Keep Zoom carries it over.
#[derive(Default)]
pub(crate) struct Viewing {
    /// From 0.
    page: usize,
    /// The frame stepped to. `None` while the animation plays.
    frame: Option<usize>,
    /// Quarter turns clockwise, after mirroring when the flag is set. For viewing only, and reset
    /// for each image.
    turn: (u8, bool),
    /// The file `turn` is saved into, also when the list changed meanwhile and another file is at
    /// `shown`.
    turned_file: PathBuf,
    crop: Option<Crop>,
}

impl Viewing {
    /// Quarter turns clockwise, after mirroring when the flag is set.
    pub(crate) fn turn(&self) -> (u8, bool) {
        self.turn
    }

    pub(crate) fn is_turned(&self) -> bool {
        self.turn != (0, false)
    }

    /// Whether its width and height swap.
    pub(crate) fn is_sideways(&self) -> bool {
        self.turn.0 % 2 == 1
    }

    /// Drops the turn, because the file was written as shown, or changed elsewhere.
    pub(crate) fn drop_turn(&mut self) {
        self.turn = (0, false);
    }

    pub(crate) fn turned_file(&self) -> &Path {
        &self.turned_file
    }

    pub(crate) fn turned_file_moved(&mut self, to: PathBuf) {
        self.turned_file = to;
    }

    pub(crate) fn page(&self) -> usize {
        self.page
    }

    /// `None` while the animation plays.
    pub(crate) fn frame(&self) -> Option<usize> {
        self.frame
    }

    /// Lets the animation play on from the frame stepped to. Returns false when it was playing
    /// already.
    pub(crate) fn play_on(&mut self) -> bool {
        self.frame.take().is_some()
    }

    pub(crate) fn is_cropping(&self) -> bool {
        self.crop.is_some()
    }

    pub(crate) fn start_crop(&mut self, crop: Crop) {
        self.crop = Some(crop);
    }

    pub(crate) fn stop_crop(&mut self) {
        self.crop = None;
    }

    pub(crate) fn crop_mut(&mut self) -> Option<&mut Crop> {
        self.crop.as_mut()
    }

    pub(crate) fn crop(&self) -> Option<&Crop> {
        self.crop.as_ref()
    }

    pub(crate) fn take_crop(&mut self) -> Option<Crop> {
        self.crop.take()
    }
}

#[cfg(test)]
impl Viewing {
    pub(crate) fn set_turn(&mut self, turn: (u8, bool), file: PathBuf) {
        self.turn = turn;
        self.turned_file = file;
    }
}

/// The text of something that went wrong or was refused. A type of its own, so that only the
/// setters of errors take it and it cannot be given as an ordinary notice. Nothing outside this
/// module turns it back into a text.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Failure {
    heading: ShownText,
    cause: ShownText,
}

impl Failure {
    /// `cause` is drawn smaller under `heading`.
    pub(crate) fn because(heading: ShownText, cause: ShownText) -> Self {
        Failure { heading, cause }
    }

    /// Prints it on stderr, for where no window shows it.
    pub(crate) fn print(&self) {
        eprintln!("{}", self.message().text());
    }

    fn message(&self) -> NoticeMessage {
        NoticeMessage {
            heading: self.heading.clone(),
            detail: self.cause.clone(),
            kind: MessageKind::Error,
        }
    }

    /// Returns the failure with its heading put into other words.
    pub(crate) fn reworded(self, reword: impl FnOnce(ShownText) -> ShownText) -> Self {
        Failure {
            heading: reword(self.heading),
            ..self
        }
    }

    /// The text, its cause on a line of its own, for the answer to a `--remote … --wait`. It is a
    /// `String`, which no notice takes, so it cannot be given again as an ordinary one.
    pub(crate) fn answer_text(&self) -> String {
        self.message().text().to_string()
    }

    #[cfg(test)]
    pub(crate) fn text(&self) -> String {
        self.message().text().to_string()
    }
}

#[cfg(test)]
impl From<&'static str> for Failure {
    fn from(heading: &'static str) -> Self {
        Failure::from(ShownText::from(heading))
    }
}

impl From<ShownText> for Failure {
    fn from(heading: ShownText) -> Self {
        Failure::because(heading, ShownText::default())
    }
}

/// The heading and the detail are given apart, because one text cut at its first ": " could be cut
/// inside a file name such as "Trip: Paris.jpg".
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NoticeMessage {
    heading: ShownText,
    detail: ShownText,
    kind: MessageKind,
}

impl NoticeMessage {
    fn new(heading: ShownText, kind: MessageKind) -> Self {
        NoticeMessage {
            heading,
            detail: ShownText::default(),
            kind,
        }
    }

    fn is_error(&self) -> bool {
        self.kind == MessageKind::Error
    }

    /// The text as a screen reader reads it.
    fn text(&self) -> ShownText {
        match self.detail.is_empty() {
            true => self.heading.clone(),
            false => ShownText::join(
                [&self.heading, &self.detail],
                &ShownText::untranslated("\n"),
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum MessageKind {
    Ordinary,
    /// That the window closes when the file operations are done. A failed write that keeps the
    /// window open makes it untrue, so it is known by this kind also in a later notice that
    /// `keep_until_drawn` made of it.
    CloseWaiting,
    Error,
}

/// The message shown over the image until the next image. Its number tells a screen reader that a
/// notice with the same text is new.
#[derive(Default)]
pub(crate) struct Notice {
    /// The messages, and their number.
    shown: Option<(Vec<NoticeMessage>, u64)>,
    /// The messages' texts, one to a line.
    text: ShownText,
    given: u64,
    /// The warnings that must reach the user, each with when a frame first drew it. Every notice
    /// shows them under its own text until they have been on screen for `READ_TIME`.
    kept_until_drawn: Vec<(Failure, Option<Instant>)>,
    /// The value of `given` when a frame last took the failed writes: a notice with a higher number
    /// came since.
    given_when_failures_taken: u64,
}

impl Notice {
    /// The notice the window starts with: the problems met, then the old marks file left, then the
    /// desktop files no longer read. They are told at each start, because remembering that they
    /// were told would need a new file or setting.
    pub(crate) fn told_at_start(
        errors: [Option<Failure>; 3],
        old_marks_file_left: Option<ShownText>,
        old_files: &[ShownText],
    ) -> Self {
        let old_files = old_files.first().map(|first| {
            let mut first = first.clone();
            if old_files.len() > 1 {
                let n = old_files.len() - 1;
                first.push(&crate::tf!("; and {n} more (glimt --check-config)", n));
            }
            first
        });
        let errors = errors.into_iter().flatten();
        let errors = errors.map(|e| e.message());
        let notes = old_marks_file_left.into_iter().chain(old_files);
        let notes = notes.map(|n| NoticeMessage::new(n, MessageKind::Ordinary));
        let messages: Vec<NoticeMessage> = errors.chain(notes).collect();
        let mut notice = Notice::default();
        if !messages.is_empty() {
            notice.show(messages);
        }
        notice
    }

    /// Shows `text` as a new notice, also when the same text is shown already, with the warnings
    /// not yet drawn under it.
    pub(crate) fn give(&mut self, text: ShownText) {
        self.show(vec![NoticeMessage::new(text, MessageKind::Ordinary)]);
    }

    /// As `give`, for the text that `clear_if_it_tells_of_a_close` takes away again.
    pub(crate) fn give_close_waiting(&mut self, text: ShownText) {
        self.show(vec![NoticeMessage::new(text, MessageKind::CloseWaiting)]);
    }

    /// Shows them all as one notice, as each given alone would take the place of the one before.
    pub(crate) fn give_all(&mut self, texts: Vec<ShownText>, failures: Vec<Failure>) {
        let texts = texts
            .into_iter()
            .map(|t| NoticeMessage::new(t, MessageKind::Ordinary));
        self.show(texts.chain(failures.iter().map(Failure::message)).collect());
    }

    pub(crate) fn give_error(&mut self, failure: impl Into<Failure>) {
        self.show(vec![failure.into().message()]);
    }

    /// Shows `firsts`, with the warnings not yet drawn under them.
    fn show(&mut self, firsts: Vec<NoticeMessage>) {
        let kept = (self.kept_until_drawn.iter()).map(|(warning, _)| warning.message());
        let messages = firsts.into_iter().chain(kept);
        let messages = messages.filter(|m| !m.heading.is_empty()).collect();
        self.given += 1;
        self.set_shown(Some((messages, self.given)));
    }

    fn set_shown(&mut self, shown: Option<(Vec<NoticeMessage>, u64)>) {
        let messages = shown.iter().flat_map(|(messages, _)| messages);
        let texts: Vec<ShownText> = messages.map(NoticeMessage::text).collect();
        self.text = ShownText::join(&texts, &ShownText::untranslated("\n"));
        self.shown = shown;
    }

    /// Shows `warning` as an error under this notice and every later one, until it has been drawn
    /// for `READ_TIME`. A single frame is not enough, as a notice milliseconds later would hide it.
    pub(crate) fn keep_until_drawn(&mut self, warning: Failure) {
        let mut messages = self.set_aside().map(|(m, _)| m).unwrap_or_default();
        messages.push(warning.message());
        messages.retain(|m| !m.heading.is_empty());
        self.given += 1;
        self.set_shown(Some((messages, self.given)));
        self.kept_until_drawn.push((warning, None));
    }

    /// Shows the failed writes that a frame takes, each kept until drawn. A notice that an earlier
    /// frame has shown is taken away first, so that a failure is not read as part of it. One of
    /// this frame stays, such as Add to Collection's "added" (#301).
    pub(crate) fn show_failed_writes(&mut self, failures: Vec<Failure>) {
        let since = self.given_when_failures_taken;
        let is_new = (self.shown.as_ref()).is_some_and(|(_, number)| *number > since);
        if !failures.is_empty() && !is_new {
            self.clear();
        }
        for failure in failures {
            self.keep_until_drawn(failure);
        }
        self.given_when_failures_taken = self.given;
    }

    /// Lets the warnings go that have been drawn for `READ_TIME`. They stay shown until the next
    /// notice.
    pub(crate) fn frame_drawn(&mut self, now: Instant) {
        self.kept_until_drawn.retain_mut(|(_, drawn)| {
            now.saturating_duration_since(*drawn.get_or_insert(now)) < READ_TIME
        });
    }

    /// Takes the notice away when it still tells that the window closes (`give_close_waiting`). A
    /// later notice stays.
    pub(crate) fn clear_if_it_tells_of_a_close(&mut self) {
        let kinds = self.messages().iter().map(|m| m.kind);
        if kinds
            .into_iter()
            .any(|kind| kind == MessageKind::CloseWaiting)
        {
            self.clear();
        }
    }

    /// Takes the notice away. The warnings not yet drawn stay.
    pub(crate) fn clear(&mut self) {
        self.set_shown(None);
        if !self.kept_until_drawn.is_empty() {
            self.give(ShownText::default());
        }
    }

    pub(crate) fn text(&self) -> Option<&str> {
        self.shown.as_ref().map(|_| self.text.as_str())
    }

    #[cfg(feature = "accessibility")]
    pub(crate) fn shown_text(&self) -> Option<&ShownText> {
        self.shown.as_ref().map(|_| &self.text)
    }

    #[cfg(test)]
    pub(crate) fn error_texts(&self) -> Vec<String> {
        let errors = self.messages().iter().filter(|m| m.is_error());
        errors.map(|m| m.text().to_string()).collect()
    }

    pub(crate) fn messages(&self) -> &[NoticeMessage] {
        self.shown.as_ref().map_or(&[], |(messages, _)| messages)
    }

    #[cfg(feature = "accessibility")]
    pub(crate) fn number(&self) -> Option<u64> {
        self.shown.as_ref().map(|&(_, number)| number)
    }

    /// Takes the notice away and returns it, for `put_back`.
    pub(crate) fn set_aside(&mut self) -> Option<(Vec<NoticeMessage>, u64)> {
        let shown = self.shown.take();
        self.text = ShownText::default();
        shown
    }

    /// Shows again what `set_aside` returned, as the same notice, so that a screen reader does not
    /// read it again. A number that this notice never gave was not set aside, and is shown as a new
    /// notice.
    pub(crate) fn put_back(&mut self, kept: Option<(Vec<NoticeMessage>, u64)>) {
        match kept {
            Some((messages, number)) if number == 0 || number > self.given => {
                self.given += 1;
                self.set_shown(Some((messages, self.given)));
            }
            None => self.clear(),
            kept => self.set_shown(kept),
        }
    }
}

impl crate::App {
    // ---- Decoding and painting the image ----

    /// Asks for file `idx`, unless it is there, failed or asked for already. A failure at full
    /// resolution does not stop the size shown, which is decoded another way (scaled JPEG decoding)
    /// and smaller.
    pub(crate) fn request_decode(&mut self, idx: usize, full: bool) {
        let have = self
            .list
            .loaded_images()
            .get(&idx)
            .is_some_and(|s| s.is_full_resolution || !full);
        if !have
            && !self.list.decode_errors().contains_key(&idx)
            && !(full && self.list.has_full_resolution_failed(idx))
            && !self.list.decodes_pending().contains_key(&(idx, full))
        {
            self.decoding.last_request_number += 1;
            let path = self.path(idx);
            let max = match full {
                // Also for an SVG, so that a zoom past 100 % draws it sharp.
                true => [self.decoding.max_side; 2],
                false => self.decode_box(idx),
            };
            self.list.ask_decode(
                (idx, full),
                (self.decoding.last_request_number, path.clone(), max),
            );
            let page = if idx == self.list.shown() {
                self.viewing.page
            } else {
                0
            };
            let _ = (self.decoding.decode_requests).send(DecodeJob {
                size: match full {
                    true => DecodeSize::Full,
                    false => DecodeSize::Shown,
                },
                path,
                page: crate::images::decode::PageNumber(page),
                request_number: self.decoding.last_request_number,
                max_box: max,
            });
        }
    }

    /// Tells that the shown image is not at full resolution, and `cause`: the size it is shown at,
    /// or why the decode failed.
    fn tell_not_full_resolution(&mut self, cause: ShownText) {
        let path = self.path(self.list.shown());
        let cause = match &self.decoding.part_failed {
            Some((failed, why)) if *failed == path => why.clone(),
            _ => cause,
        };
        self.notice
            .give(crate::tf!("Not shown at full resolution: {cause}", cause));
    }

    /// Takes the decoded part of a large JPEG (`ZoomedPart`) when `d` is the one asked for. Returns
    /// any other result.
    fn receive_part(&mut self, d: Decoded, ctx: &egui::Context) -> Option<Decoded> {
        let Some(part) = (self.decoding.zoomed_part.as_mut())
            .filter(|p| p.asked.is_some_and(|(n, _)| n == d.request_number))
        else {
            return Some(d);
        };
        let (_, asked) = part.asked.take()?;
        match (d.result, d.part) {
            (Some(Ok((frames, ..))), Some(covers)) => {
                let image = frames.into_iter().next()?.0;
                let texture = ctx.load_texture("zoomed part", image, egui::TextureOptions::LINEAR);
                part.decoded = Some((texture, covers, asked));
            }
            (Some(Err(why)), _) => {
                self.decoding.part_failed = Some((part.path.clone(), why));
                self.decoding.zoomed_part = None;
            }
            // Skipped, as the image was left. It is asked for again when it is shown again.
            _ => {}
        }
        None
    }

    /// Keeps the part on screen of a large JPEG decoded while it is zoomed in past the texture.
    /// Only one part is asked for at a time, and never one inside the part decoded (`next_part`).
    /// Returns false when the full resolution must be decoded instead: the image is no such JPEG,
    /// or djpeg failed on it.
    fn follow_part(&mut self, area: egui::Rect, ppp: f32, scale: f32) -> bool {
        let shown = self.list.shown();
        let path = self.path(shown);
        if (self.decoding.part_failed.as_ref()).is_some_and(|(failed, _)| *failed != path) {
            self.decoding.part_failed = None;
        }
        let Some(s) = self.list.loaded_images().get(&shown) else {
            return false;
        };
        let large = !s.is_full_resolution
            && crate::model::listing::is_jpeg(&path)
            && is_too_large_for_one_texture(s.original_size, self.decoding.max_side)
            && self.decoding.part_failed.is_none();
        if !large {
            return false;
        }
        let (under, size) = (s.texture.id(), s.original_size);
        let centre = area.center() + self.zoom.offset;
        let Some(seen) = visible_part(area, centre, (ppp, scale), size, self.viewing.turn) else {
            return true;
        };
        let eighths = eighths_for(scale);
        let part =
            (self.decoding.zoomed_part).get_or_insert_with(|| ZoomedPart::new(path.clone(), under));
        let Some(ask) = part.to_ask(seen, size, eighths, self.decoding.max_side) else {
            return true;
        };
        self.decoding.last_request_number += 1;
        part.asked = Some((self.decoding.last_request_number, ask));
        let _ = (self.decoding.decode_requests).send(DecodeJob {
            size: DecodeSize::Part(ask, part.wanted()),
            path,
            page: crate::images::decode::PageNumber(0),
            request_number: self.decoding.last_request_number,
            max_box: [self.decoding.max_side; 2],
        });
        true
    }

    /// Drops the textures no longer needed, and asks for the missing ones.
    pub(crate) fn refill_preload(&mut self) {
        if self.list.files().is_empty() {
            return;
        }
        self.fill_panes();
        // The plan of a slideshow is what it reads ahead.
        self.follow_list_in_slideshow();
        let (window, full) = self.kept_places();
        self.decoding
            .full_resolution_count
            .store(full, Ordering::Relaxed);
        self.list.keep_loaded_images(|i, s| {
            window.contains(i) && (!s.is_full_resolution || window[..full].contains(i))
        });
        *lock_even_if_poisoned(&self.decoding.kept_images) =
            window.iter().map(|&i| self.path(i)).collect();
        for i in window {
            self.request_decode(i, false);
        }
        self.publish_awaited_images();
    }

    /// Returns the places of the images kept decoded, those of `awaited_places` first, and how many
    /// at the start may be at full resolution.
    pub(crate) fn kept_places(&self) -> (Vec<usize>, usize) {
        let ahead = self.decoding.preload.load(Ordering::Relaxed) as isize;
        let (mut window, full) = self.awaited_places();
        let read_ahead: Vec<usize> = match self.slideshow.is_running() {
            true => (self.slideshow.next_places())
                .chain(self.slideshow.previous_place())
                .collect(),
            false => (1..=ahead)
                .flat_map(|d| [d, -d])
                .filter_map(|d| self.step(d, false))
                .collect(),
        };
        for i in read_ahead {
            if !window.contains(&i) {
                window.push(i);
            }
        }
        (window, full)
    }

    /// Returns the places of the images that the window shows, then those a slideshow shows next,
    /// and how many at the start may be at full resolution: the shown one and those that zoom with
    /// it.
    fn awaited_places(&self) -> (Vec<usize>, usize) {
        let mut awaited = vec![self.list.shown()];
        for i in self.images_in_other_panes() {
            if !awaited.contains(&i) {
                awaited.push(i);
            }
        }
        let full = awaited.len();
        let n = self.list.panes().len() + 1;
        let upcoming: Vec<usize> = match self.slideshow.is_running() {
            true => self.slideshow.next_places().take(n).collect(),
            false => (1..=n as isize)
                .filter_map(|d| self.step_from(self.list.last_slide(), d, true))
                .collect(),
        };
        for i in self.list.panes().iter().copied().chain(upcoming) {
            if !awaited.contains(&i) {
                awaited.push(i);
            }
        }
        (awaited, full)
    }

    /// Tells the walk of a tree on a share which images the window waits for: those of
    /// `awaited_places`, and the next and previous one that an arrow key shows. Called whenever
    /// they or their decodes change, so that an image read ahead counts as soon as it is the next
    /// one.
    fn publish_awaited_images(&self) {
        let pending = self.list.decodes_pending();
        let arrows = [1, -1].into_iter().filter_map(|d| self.step(d, false));
        let awaited = (self.awaited_places().0.into_iter().chain(arrows))
            .filter(|&i| pending.contains_key(&(i, false)) || pending.contains_key(&(i, true)))
            .filter(|&i| i < self.list.files().len())
            .map(|i| self.path(i))
            .collect();
        self.decoding.images_awaited.set(awaited);
    }

    /// Whether `d` was decoded from the file that the list shows at `idx`. Another file may have
    /// taken its name since the list was read, so the list is read again, also a collection's or
    /// one that is not followed, and asks for it. Once for each such file, as a file mounted over a
    /// name never has the identity its folder gives.
    fn is_of_the_listed_file(&mut self, idx: usize, d: &Decoded, ctx: &egui::Context) -> bool {
        if !self.is_file(idx, &d.path) {
            return false;
        }
        let identity = d.read.and_then(|f| std::num::NonZeroU64::new(f.0?.1));
        let is_another = crate::files::file_io::is_another_file(identity, self.list.identity(idx));
        if is_another && (self.decoding.other_files_found).insert((d.path.clone(), identity)) {
            self.folder.list_is_old().raise();
            ctx.request_repaint();
        }
        if !is_another {
            // A later file may get the inode of one found before.
            (self.decoding.other_files_found).retain(|(path, _)| *path != d.path);
        }
        !is_another
    }

    pub(crate) fn receive_decoded(&mut self, ctx: &egui::Context) {
        while let Ok(d) = self.decoding.decoded.try_recv() {
            let Some(d) = self.receive_part(d, ctx) else {
                continue;
            };
            // A result no longer pending was asked for again, or its file left the list. The place
            // is the job's now, because the list may have been read again since.
            let Some(&(idx, full)) = (self.list.decodes_pending().iter())
                .find(|(_, j)| j.0 == d.request_number)
                .map(|(k, _)| k)
            else {
                continue;
            };
            let decoded_for = (self.list.take_decode((idx, full))).map_or([0; 2], |j| j.2);
            let wanted = self.is_of_the_listed_file(idx, &d, ctx)
                && d.rotated == self.config.auto_rotate
                && d.page.0 == if idx == self.list.shown() { self.viewing.page } else { 0 }
                && lock_even_if_poisoned(&self.decoding.kept_images).contains(&d.path)
                // The panes and the compared image zoom together.
                && (!full
                    || idx == self.list.shown()
                    || self.images_in_other_panes().contains(&idx));
            if let (true, Some(read)) = (wanted, d.read) {
                self.note_if_written_since_sorted(idx, &d.path, read);
            }
            match d.result {
                Some(Ok((frames, orig, hist, pages, blurred))) if wanted => {
                    if !full
                        && self
                            .list
                            .loaded_images()
                            .get(&idx)
                            .is_some_and(|s| s.is_full_resolution)
                    {
                        continue;
                    }
                    let blurred =
                        ctx.load_texture("blurred", blurred, egui::TextureOptions::LINEAR);
                    let mut anim: Vec<_> = (frames.into_iter().enumerate())
                        .map(|(n, (img, ms))| {
                            let name = format!("img{} {n}", idx);
                            (
                                ctx.load_texture(name, img, egui::TextureOptions::LINEAR),
                                ms,
                            )
                        })
                        .collect();
                    let tex = anim[0].0.clone();
                    if anim.len() == 1 {
                        anim.clear();
                    }
                    let [w, h] = tex.resolution();
                    if full && idx == self.list.shown() && (w < orig[0] || h < orig[1]) {
                        self.tell_not_full_resolution(crate::untranslated!("{w}×{h}", w, h));
                    }
                    self.list.keep_loaded_image(
                        idx,
                        LoadedImage {
                            texture: tex,
                            path: d.path,
                            is_full_resolution: full,
                            original_size: orig,
                            frames: anim,
                            histogram: hist,
                            blurred,
                            pages,
                            decoded_for,
                            read: d.read,
                        },
                    );
                    // A full-resolution decode keeps fewer frames of a large animation, because of
                    // its memory budget.
                    let frames = self
                        .list
                        .loaded_images()
                        .get(&idx)
                        .map_or(0, |s| s.frames.len());
                    if idx == self.list.shown()
                        && frames > 0
                        && self.viewing.frame.is_some_and(|k| k >= frames)
                    {
                        self.viewing.frame = Some(frames - 1);
                    }
                    if idx == self.list.shown()
                        && let Some(t) = self.decoding.started.take()
                    {
                        eprintln!("first image: {} ms", t.elapsed().as_millis());
                    }
                }
                Some(Err(e)) if wanted && full => {
                    if idx == self.list.shown() {
                        self.tell_not_full_resolution(e.clone());
                    }
                    self.list.full_resolution_failed(idx, e);
                }
                Some(Err(e)) if wanted => self.list.decode_failed(idx, e),
                // A worker skipped the image, because the user had left it, and the user has since
                // come back. Nothing else asks for it while this job is pending, so it is asked for
                // again here.
                None if !full
                    && self.is_file(idx, &d.path)
                    && !self.list.loaded_images().contains_key(&idx)
                    && lock_even_if_poisoned(&self.decoding.kept_images).contains(&d.path) =>
                {
                    self.request_decode(idx, false);
                }
                _ => {}
            }
        }
        self.publish_awaited_images();
    }

    /// Has the folder read again when the image was written since the list was sorted by size or
    /// date. `read` is what it was decoded from.
    fn note_if_written_since_sorted(
        &self,
        idx: usize,
        path: &std::path::Path,
        read: crate::files::file_io::FileFingerprint,
    ) {
        let rows = self.list.rows();
        let (Some((by, ..)), Some(key)) = (rows.order(), rows.key(idx)) else {
            return;
        };
        // A link was listed with its own size and time, not its file's.
        let may_be_a_link = path
            .parent()
            .is_some_and(crate::model::listing::holds_links);
        if key.is_older_than(by, read) && !may_be_a_link {
            self.folder.note_written_in_place(path);
        }
    }

    /// Decodes the images and thumbnails again, to be shown in other colours.
    pub(crate) fn redecode(&mut self) {
        self.list.forget_loaded_images();
        self.thumbs_changed();
        self.decoding.last_drawn = None;
        self.refill_preload();
    }

    /// What each pane shows now, for a fade to start from. `None` with fading off.
    pub(crate) fn shown_textures(&self) -> Option<Vec<Option<ShownTexture>>> {
        (self.fade_ms() > 0).then(|| {
            (std::iter::once(self.list.shown()).chain(self.list.panes().iter().copied()))
                .map(|i| {
                    self.list
                        .loaded_images()
                        .get(&i)
                        .map(|s| (s.texture.clone(), s.original_size))
                })
                .collect()
        })
    }

    /// Returns how far pane `k`'s fade to `now` is (0 to 1, eased) and the image it fades from.
    /// Ends the fade when it is done, and asks for the next frame while it runs.
    pub(crate) fn fading(
        &mut self,
        ctx: &egui::Context,
        k: usize,
        now: egui::TextureId,
    ) -> Option<(f32, egui::TextureHandle, [usize; 2])> {
        let (start, from) = self.decoding.fade.as_ref()?;
        let t = start.elapsed().as_millis() as f32 / self.fade_ms().max(1) as f32;
        if t >= 1.0 {
            self.decoding.fade = None;
            return None;
        }
        ctx.request_repaint();
        let (tex, orig) = from.get(k)?.as_ref().filter(|f| f.0.id() != now)?;
        Some((t * t * (3.0 - 2.0 * t), tex.clone(), *orig))
    }

    /// What to show while the shown image is decoded, and whether it is its thumbnail. The same
    /// file drawn last, at another size or page, is sharper than the thumbnail. The image before
    /// keeps browsing from flashing black, but not for a video, whose frame takes ffmpeg a while:
    /// another photo would stand under its play button.
    pub(crate) fn placeholder(&self) -> Option<(egui::TextureHandle, [usize; 2], bool)> {
        let name = self.list.files().get(self.list.shown())?;
        let identity = self.list.identity(self.list.shown());
        if let Some((t, orig, _)) = (self.decoding.last_drawn.as_ref())
            .filter(|(_, _, (n, i))| n.as_os_str() == name && *i == identity)
        {
            return Some((t.clone(), *orig, false));
        }
        if let Some(t) = (self.thumbs).thumbnail_of(name, identity) {
            return Some((t.clone(), t.resolution(), true));
        }
        if is_video(Path::new(name)) {
            return None;
        }
        self.decoding
            .last_drawn
            .as_ref()
            .map(|(t, orig, _)| (t.clone(), *orig, false))
    }

    /// The image compared with the shown one: the other of two selected files, or the next image.
    pub(crate) fn compared_image(&self) -> Option<usize> {
        if !self.is_comparing {
            return None;
        }
        // Not collected first, because Select All in a large folder would copy the whole selection
        // every frame.
        let mut two = self.list.selected().iter().copied();
        match (self.list.selected().len(), two.next(), two.next()) {
            (2, Some(a), Some(b)) => Some(if a == self.list.shown() { b } else { a }),
            _ => self.step(1, false).filter(|&i| i != self.list.shown()),
        }
    }

    /// The images in the panes after the first, or the compared one. Painting, clicks, Alt+arrow
    /// and decoding all ask here, so that each names the image the pane shows.
    pub(crate) fn images_in_other_panes(&self) -> Vec<usize> {
        if self.is_comparing {
            self.compared_image().into_iter().collect()
        } else {
            self.list.panes().to_vec()
        }
    }

    /// The columns and rows on screen. Comparing is two side by side.
    fn pane_grid(&self) -> [usize; 2] {
        if self.is_comparing {
            [2, 1]
        } else {
            layout_grid(&self.config.layout)
        }
    }

    pub(crate) fn changes_one_pane_at_a_time(&self) -> bool {
        let layout = &self.config.layout;
        self.config
            .slideshow_one_image_at_a_time
            .split(',')
            .any(|l| l == layout)
    }

    /// Fills the panes after the first with the images that follow the shown one. A slideshow picks
    /// the images of every pane itself.
    fn fill_panes(&mut self) {
        let [c, r] = layout_grid(&self.config.layout);
        let n = c * r;
        let kept = self.slideshow.is_running()
            && self.list.panes().len() + 1 == n
            && self
                .list
                .panes()
                .iter()
                .all(|&i| i < self.list.files().len());
        if kept {
            return;
        }
        let panes = (1..n as isize).filter_map(|k| self.step(k, true)).collect();
        self.list.set_panes(panes);
        self.list.set_last_slide(
            self.list
                .panes()
                .last()
                .copied()
                .unwrap_or(self.list.shown()),
        );
        self.slideshow.first_pane_next();
    }

    pub(crate) fn set_layout(&mut self, layout: &str) {
        self.config.layout = layout.to_owned();
        self.config.save();
        self.is_comparing = false;
        self.refill_preload();
    }

    pub(crate) fn layout_menu(&mut self, ui: &mut egui::Ui, chosen: &mut Option<Action>) {
        scroll_menu(ui, with_icon(ui, theme::icon::LAYOUT, tr("Layout")), |ui| {
            menu_item(ui, chosen, Action::NextLayout);
            ui.separator();
            for (key, label, grid) in LAYOUTS {
                let icon = match grid {
                    [1, 1] => theme::icon::SQUARE,
                    [2, 1] => theme::icon::COLUMNS,
                    [1, 2] => theme::icon::ROWS,
                    _ => theme::icon::GRID_FOUR,
                };
                let text = with_icon(ui, icon, tr(label));
                #[allow(clippy::disallowed_methods)] // The icon before the text is noted below.
                let radio = ui.radio(self.config.layout == key, text);
                if noted(&radio, &tr(label)).clicked() {
                    self.set_layout(key);
                }
            }
            if self.config.layout == "1" {
                return;
            }
            ui.separator();
            if checkbox(ui, &mut self.config.pane_names, tr("Show File Names")).changed() {
                self.config.save();
            }
            ui.show_weak(tr("Slideshow in this layout:"));
            let turns = self.changes_one_pane_at_a_time();
            let mut chosen = turns;
            for (value, icon, label) in [
                (
                    false,
                    theme::icon::TOGETHER,
                    tr("All Images Change Together"),
                ),
                (true, theme::icon::CURSOR, tr("One Image at a Time")),
            ] {
                let text = with_icon(ui, icon, &label);
                #[allow(clippy::disallowed_methods)] // The icon before the text is noted here.
                noted(&ui.radio_value(&mut chosen, value, text), &label);
            }
            if chosen != turns {
                let layout = self.config.layout.clone();
                let mut list: Vec<&str> = (self.config.slideshow_one_image_at_a_time.split(','))
                    .filter(|l| !l.is_empty() && *l != layout)
                    .collect();
                if chosen {
                    list.push(&layout);
                }
                self.config.slideshow_one_image_at_a_time = list.join(",");
                self.config.save();
                self.refill_preload();
            }
        });
    }

    pub(crate) fn zoom_by(&mut self, factor: f32) {
        self.zoom.level =
            Some((self.zoom.level.unwrap_or(self.zoom.last_scale) * factor).clamp(0.02, 32.0));
    }

    /// Paints image `i` in `rect`, as pane `k` or as the compared image, zoomed as the shown one
    /// is. Returns the scale it is drawn at, `None` while it is decoded or for the compared image.
    fn paint_pane(
        &mut self,
        ui: &egui::Ui,
        rect: egui::Rect,
        i: usize,
        zoom: Option<f32>,
        k: Option<usize>,
    ) -> Option<f32> {
        let sharper = self.list.loaded_images().get(&i).is_some_and(|s| {
            !s.is_full_resolution
                && zoom.is_some_and(|z| {
                    s.texture.resolution()[0] as f32 + 1.0 < s.original_size[0] as f32 * z.min(1.0)
                })
        });
        if sharper {
            self.request_decode(i, true);
        }
        let now = self.list.loaded_images().get(&i)?.texture.id();
        let fade = k.and_then(|k| self.fading(ui.ctx(), k, now));
        let loaded = self.list.loaded_images().get(&i)?;
        let ppp = ui.ctx().pixels_per_point();
        let look = (self.config.enlarge_small_images, self.config.fit_mode);
        let zoom = zoom.map(|z| (z, self.zoom.offset));
        let (at, scale) = placed(rect, loaded.original_size, ppp, look, zoom);
        let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
        let p = ui.painter().with_clip_rect(rect);
        let shown = match &fade {
            Some((t, old, orig)) => {
                let from = placed(rect, *orig, ppp, look, zoom).0;
                p.image(old.id(), from, uv, alpha(1.0 - t.powi(4)));
                *t
            }
            None => 1.0,
        };
        if self.config.checkerboard && loaded.has_transparency() {
            paint_checker(&p, at, 0, alpha(shown));
        }
        p.image(loaded.texture.id(), at, uv, alpha(shown));
        Some(scale)
    }

    fn paint_name(&self, ui: &egui::Ui, rect: egui::Rect, i: usize) {
        let p = ui.painter();
        let font = egui::TextStyle::Body.resolve(ui.style());
        let galley = p.layout_shown(self.name(i), font, egui::Color32::WHITE);
        let text = egui::Rect::from_min_size(rect.left_top() + egui::vec2(8.0, 8.0), galley.size());
        p.rect_filled(text.expand(4.0), 3.0, egui::Color32::from_black_alpha(160));
        p.galley(text.min, galley, egui::Color32::WHITE);
    }

    fn paint_histogram(&self, ui: &egui::Ui, area: egui::Rect) {
        let Some(loaded) = self.list.loaded_images().get(&self.list.shown()) else {
            return;
        };
        let size = egui::vec2(256.0, 100.0);
        let rect =
            egui::Rect::from_min_size(area.right_bottom() - size - egui::vec2(16.0, 16.0), size);
        let p = ui.painter();
        p.rect_filled(rect.expand(6.0), 4.0, egui::Color32::from_black_alpha(170));
        use egui::Color32 as C;
        let channels: &[(usize, C)] = if self.config.histogram == 1 {
            &[
                (0, C::from_rgb(255, 80, 80)),
                (1, C::from_rgb(80, 220, 80)),
                (2, C::from_rgb(90, 140, 255)),
            ]
        } else {
            &[(3, C::from_gray(230))]
        };
        let log = self.config.histogram_log;
        let height = |v: u32| if log { (v as f32).ln_1p() } else { v as f32 };
        let max = channels
            .iter()
            .flat_map(|c| loaded.histogram[c.0].iter())
            .map(|&v| height(v))
            .fold(1.0, f32::max);
        for &(c, color) in channels {
            let points = (0..256)
                .map(|i| {
                    let x = rect.left() + i as f32 * rect.width() / 255.0;
                    egui::pos2(
                        x,
                        rect.bottom() - height(loaded.histogram[c][i]) / max * rect.height(),
                    )
                })
                .collect();
            p.add(egui::Shape::line(points, egui::Stroke::new(1.5, color)));
        }
    }

    fn paint_full_screen_info(&mut self, ui: &mut egui::Ui, area: egui::Rect) {
        let text = self.full_screen_info_text(ui.ctx());
        if text.is_empty() {
            return;
        }
        let p = ui.painter();
        let galley = p.layout_shown(
            &text,
            egui::FontId::proportional(15.0),
            egui::Color32::WHITE,
        );
        let at = egui::Rect::from_min_size(
            area.min + egui::vec2(12.0, 12.0),
            galley.size() + egui::vec2(20.0, 12.0),
        );
        p.rect_filled(at, 6.0, egui::Color32::from_black_alpha(150));
        p.galley(at.min + egui::vec2(10.0, 6.0), galley, egui::Color32::WHITE);
    }

    /// The template in Preferences filled in for the shown image. Its EXIF is asked for here, and
    /// fills in once it is read.
    pub(crate) fn full_screen_info_text(&mut self, ctx: &egui::Context) -> ShownText {
        self.request_and_take_exif(ctx);
        let path = self.path(self.list.shown());
        let marks = self.mark_text(self.list.shown());
        let meta = self.info_panel.saved_drawn_for(&path);
        // Line breaks in what the file says are shown as escapes, so only the template makes lines.
        let said = ShownText::from_file_text_on_one_line;
        fill_template(
            &self.config.full_screen_info_template,
            |field| match field {
                "name" => self.name(self.list.shown()),
                "path" => escaped_name(&path),
                "position" => self.position_text(),
                "dimensions" => (self.list.loaded_images().get(&self.list.shown()))
                    .map(|s| {
                        let [w, h] = s.original_size;
                        crate::tf!("{w} × {h}", w, h)
                    })
                    .unwrap_or_default(),
                "marks" => marks.clone(),
                "keywords" => meta
                    .map(|m| said(&m.keywords.join(", ")))
                    .unwrap_or_default(),
                "comment" => meta.map(|m| said(&m.comment)).unwrap_or_default(),
                "file_size" => said(
                    self.info_panel
                        .exif_row(&path, crate::ui::info_panel::FILE_SIZE)
                        .unwrap_or_default(),
                ),
                field => (crate::metadata::exif::label_of_field(field))
                    .and_then(|label| Some((label, self.info_panel.exif_row(&path, label)?)))
                    .map(|(label, value)| said(&crate::metadata::exif::shown_value(label, value)))
                    .unwrap_or_default(),
            },
        )
    }

    /// Window → Projector: a second window with only the shown image, for another screen. It is of
    /// the same process, so textures are shared and nothing is decoded twice. Wayland lets no
    /// program choose the screen of a window, so the user drags it there. Its keys browse the main
    /// window.
    pub(crate) fn projector_window(&mut self, ctx: &egui::Context) {
        let id = egui::ViewportId::from_hash_of("glimt projector");
        let title = tr("Glimt Projector");
        let builder = crate::ui::menus::titled(egui::ViewportBuilder::default(), &title)
            .with_app_id(app_id())
            .with_inner_size([960.0, 600.0]);
        let mut chosen = None;
        let closed = ctx.show_viewport_immediate(id, builder, |ui, _| {
            let pctx = ui.ctx().clone();
            let full = pctx.input(|i| i.viewport().fullscreen).unwrap_or(false);
            self.window.set_projector_full_screen(full);
            let (f, esc) = pctx.input(|i| {
                let f = i.key_pressed(egui::Key::F) || i.key_pressed(egui::Key::F11);
                (f && i.modifiers.is_none(), i.key_pressed(egui::Key::Escape))
            });
            let key =
                (self.shortcut_unless_dialog_open(&pctx)).filter(|a| KIOSK_ACTIONS.contains(a));
            chosen = key;
            let [r, g, b] = self.config.background.0;
            let frame = egui::Frame::NONE.fill(egui::Color32::from_rgb(r, g, b));
            egui::CentralPanel::default().frame(frame).show(ui, |ui| {
                let area = ui.max_rect();
                // A projector larger than the main view needs the images decoded again to its size.
                let ppp = pctx.pixels_per_point();
                let size = [(area.width() * ppp) as u32, (area.height() * ppp) as u32];
                if let Some(old) = self.window.projector_resized(size) {
                    let had = [
                        self.decoding.view_box[0].max(old[0]),
                        self.decoding.view_box[1].max(old[1]),
                    ];
                    let grown = size[0] > had[0] || size[1] > had[1];
                    // Dragging the edge of a projector smaller than the view decodes nothing again.
                    if grown {
                        self.list.keep_full_resolution_only();
                        self.refill_preload();
                    }
                }
                let response = ui.allocate_rect(area, egui::Sense::click());
                let name = self.name(self.list.shown());
                response.widget_info(|| crate::ui::menus::spoken(egui::Role::Image, true, &name));
                if f || response.double_clicked() || (esc && full) {
                    pctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
                }
                self.paint_projector(ui, area);
            });
            pctx.input(|i| i.viewport().close_requested())
        });
        if closed {
            self.window.close_projector();
        }
        if let Some(action) = chosen {
            self.run(ctx, action);
        }
    }

    fn paint_projector(&self, ui: &egui::Ui, area: egui::Rect) {
        let Some(loaded) = self.list.loaded_images().get(&self.list.shown()) else {
            return;
        };
        let ppp = ui.ctx().pixels_per_point();
        let turns = self.viewing.turn.0;
        let [w, h] = loaded.original_size.map(|n| n as f32);
        let (uw, uh) = if turns % 2 == 1 { (h, w) } else { (w, h) };
        let fit = fit_scale(area.size() * ppp, [uw, uh], self.config.fit_mode);
        let fit = if self.config.enlarge_small_images {
            fit
        } else {
            fit.min(1.0)
        };
        // When zoomed, the same part of the image, as large as this window allows.
        let (scale, pan) = match self.last_image_area {
            Some(v) if v.zoomed => {
                let k = (area.width() * ppp / (v.area.width() * v.ppp))
                    .min(area.height() * ppp / (v.area.height() * v.ppp));
                let scale = v.scale * k;
                (scale, v.pan * (scale / ppp) / (v.scale / v.ppp))
            }
            _ => (fit, egui::Vec2::ZERO),
        };
        let rect =
            egui::Rect::from_center_size(area.center() + pan, egui::vec2(w, h) * scale / ppp);
        if self.config.checkerboard && loaded.has_transparency() {
            paint_checker(ui.painter(), rect, turns, egui::Color32::WHITE);
        }
        let tex = self.texture(loaded, ui.ctx());
        paint_turned(ui, tex, rect, self.viewing.turn, egui::Color32::WHITE);
        // To point things out.
        if self.config.projector_pointer
            && let Some(v) = self.last_image_area
            && let Some(at) = v.pointer
        {
            let at = area.center() + pan + at * (scale / ppp) / (v.scale / v.ppp);
            let p = ui.painter();
            p.circle_stroke(
                at,
                22.0,
                egui::Stroke::new(5.0, egui::Color32::from_black_alpha(160)),
            );
            p.circle_stroke(
                at,
                22.0,
                egui::Stroke::new(3.0, egui::Color32::from_rgb(255, 210, 0)),
            );
        }
    }

    fn playing_frame(&self) -> usize {
        let loaded = self.list.loaded_images().get(&self.list.shown());
        match self.config.animate {
            true => loaded.map_or(0, |s| s.frame_at(self.decoding.opened.elapsed()).0),
            false => 0,
        }
    }

    /// What `loaded` shows now, in the main window and on the projector alike.
    fn texture<'a>(&self, loaded: &'a LoadedImage, ctx: &egui::Context) -> &'a egui::TextureHandle {
        match self.viewing.frame {
            Some(k) => loaded.frames.get(k).map_or(&loaded.texture, |f| &f.0),
            None if self.config.animate => loaded.frame(self.decoding.opened.elapsed(), ctx),
            None => &loaded.texture,
        }
    }

    /// The frame stepped to, or the page.
    pub(crate) fn shown_frame(&self) -> usize {
        let animated = self
            .list
            .loaded_images()
            .get(&self.list.shown())
            .is_some_and(|s| s.frames.len() > 1);
        match self.viewing.frame {
            Some(k) => k,
            None if animated => self.playing_frame(),
            None => self.viewing.page,
        }
    }

    pub(crate) fn is_animated(&self) -> bool {
        (self.list.loaded_images().get(&self.list.shown())).is_some_and(|s| s.frames.len() > 1)
    }

    /// Frames or pages.
    pub(crate) fn frame_count(&self) -> usize {
        (self.list.loaded_images().get(&self.list.shown()))
            .map_or(1, |s| s.frames.len().max(s.pages))
    }

    /// The image area: the panes, the overlays and the film strip. Returns what a click there asked
    /// for.
    pub(crate) fn image_area(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        fullscreen: bool,
        bare: bool,
    ) {
        let ppp = ctx.pixels_per_point();
        let mut later = None;
        let mut clicked_pane = None;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill({
                let [r, g, b] = self.config.background.0;
                egui::Color32::from_rgb(r, g, b)
            }))
            .show(ui, |ui| {
                let [cols, rows] = layout_grid(&self.config.layout);
                let (panes, area, right) =
                    pane_rects(ui.max_rect(), [cols, rows], self.is_comparing);
                let several = panes.len() > 1 || right.is_some();
                let input = if several { ui.max_rect() } else { area };
                let response = ui.allocate_rect(input, egui::Sense::click_and_drag());
                #[cfg(feature = "accessibility")]
                self.speak_image(ui, &response);
                let max_fit = if self.config.enlarge_small_images {
                    f32::INFINITY
                } else {
                    1.0
                };
                let mode = self.config.fit_mode;
                let fit = self
                    .list
                    .loaded_images()
                    .get(&self.list.shown())
                    .map_or(1.0, |s| {
                        let [w, h] = self.turned_size(s.original_size);
                        fit_scale(area.size() * ppp, [w as f32, h as f32], mode).min(max_fit)
                    });
                let long = self.decode_size(area, ppp, max_fit);
                if response.hovered()
                    && !self.dialog_open()
                    && let Some(step) = self.wheel_input(ctx, &response, fit, area, &panes, right)
                {
                    later = Some(step);
                }
                if response.double_clicked() && !self.window.is_kiosk() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fullscreen));
                }
                let scale = self.zoom.level.unwrap_or(fit);
                self.zoom.last_scale = scale;
                self.pan_within(&response, area, scale, ppp);
                self.decode_again_if_needed(area, ppp, scale, long);
                self.paint_blurred_background(ui, area, several);
                self.paint_shown(ctx, ui, area, scale, max_fit);
                if self.viewing.crop.is_some() {
                    self.crop_over(ctx, ui, &response, area, scale, ppp);
                }
                #[cfg(feature = "video")]
                if (self.list.files().get(self.list.shown()))
                    .is_some_and(|f| is_video(Path::new(f)))
                    && play_button(ui, area)
                {
                    later = Some(Action::PlayVideo);
                }
                // With several panes, each has its name or none does.
                if panes.len() == 1
                    && bare
                    && self.config.full_screen_info
                    && !self.list.files().is_empty()
                {
                    self.paint_full_screen_info(ui, area);
                }
                if self.config.histogram > 0 {
                    self.paint_histogram(ui, area);
                }
                clicked_pane = self.paint_panes(ui, &panes, area, right, [cols, rows], bare);
                if fullscreen && !self.window.is_kiosk() && !self.list.files().is_empty() {
                    clicked_pane = self.filmstrip(ui, ui.max_rect()).or(clicked_pane);
                }
                let zoom_above_bottom = fullscreen.then(|| self.filmstrip_shown_height());
                let notice = self.notice_card(ui, area).map(|(card, _)| card);
                later =
                    (self.image_buttons(ui, ui.max_rect(), zoom_above_bottom, notice)).or(later);
                self.paint_notice(ui, area);
                self.paint_window_id(ui, ui.max_rect());
            });
        if let Some(action) = later {
            self.run(ctx, action);
        }
        if let Some(i) = clicked_pane {
            self.show_file(ctx, i);
        }
    }

    /// A size `[w, h]` of the shown image after its quarter turns.
    fn turned_size(&self, [w, h]: [usize; 2]) -> [usize; 2] {
        if self.viewing.turn.0 % 2 == 1 {
            [h, w]
        } else {
            [w, h]
        }
    }

    /// A drag pans the image, only along a side where it is larger than `area` and only up to its
    /// edge.
    fn pan_within(&mut self, response: &egui::Response, area: egui::Rect, scale: f32, ppp: f32) {
        let orig = (self
            .list
            .loaded_images()
            .get(&self.list.shown())
            .map(|s| s.original_size))
        .or(self.decoding.last_drawn.as_ref().map(|d| d.1));
        if let Some([w, h]) = orig.map(|o| self.turned_size(o)) {
            if response.dragged() && self.viewing.crop.is_none() {
                self.zoom.offset += response.drag_delta();
            }
            let size = egui::vec2(w as f32, h as f32) * scale / ppp;
            let max = ((size - area.size()) / 2.0).max(egui::Vec2::ZERO);
            self.zoom.offset = self.zoom.offset.clamp(-max, max);
            self.zoom.max_pan = max;
        }
    }

    /// Decodes the image again when the view has outgrown the box its texture was made for, or,
    /// when it is zoomed, at full resolution. The box decides, not the texture's size, because the
    /// decoders round, and a comparison of sizes would decode again and again. A JPEG too large for
    /// one texture or decode (`long`) gets the part on screen (`follow_part`).
    fn decode_again_if_needed(&mut self, area: egui::Rect, ppp: f32, scale: f32, long: u32) {
        let loaded = self.list.loaded_images().get(&self.list.shown());
        let decode_box = self.decode_box(self.list.shown());
        let grown = loaded.is_some_and(|s| {
            !s.is_full_resolution
                && grown(
                    decode_box,
                    s.decoded_for,
                    s.texture.resolution(),
                    s.original_size,
                )
        });
        let view = area.size() * ppp;
        let view = if self.viewing.turn.0 % 2 == 1 {
            [view.y, view.x]
        } else {
            [view.x, view.y]
        };
        let too_small = loaded.is_some_and(|s| {
            !s.is_full_resolution && too_small(s.texture.resolution(), s.original_size, scale, view)
        });
        // Not zoomed, it needs full resolution only where the size shown is larger than a texture
        // may be.
        let fits = loaded.is_some_and(|s| fits_texture(s.original_size, scale, long));
        let fitted = self.zoom.level.is_none() && fits;
        // A part of a large JPEG goes with the texture under it.
        let under = loaded.map(|s| s.texture.id());
        if fitted || (self.decoding.zoomed_part.as_ref()).is_some_and(|p| Some(p.under) != under) {
            self.decoding.zoomed_part = None;
        }
        if fitted && grown {
            self.list.forget_loaded_image(self.list.shown());
            self.request_decode(self.list.shown(), false);
        } else if !fitted && too_small && !self.follow_part(area, ppp, scale) {
            self.request_decode(self.list.shown(), true);
        }
    }

    fn crop_over(
        &mut self,
        ctx: &egui::Context,
        ui: &egui::Ui,
        response: &egui::Response,
        area: egui::Rect,
        scale: f32,
        ppp: f32,
    ) {
        let shown = self
            .list
            .loaded_images()
            .get(&self.list.shown())
            .map(|s| self.turned_size(s.original_size));
        match shown {
            Some([w, h]) => {
                let size = egui::vec2(w as f32, h as f32) * scale / ppp;
                let at = area.center() + self.zoom.offset;
                let bounds = egui::Rect::from_center_size(at, size);
                self.crop_input(ctx, ui, response, bounds, [w, h]);
            }
            None => self.viewing.crop = None,
        }
    }

    /// Paints the panes after the first, or the compared half `right`, and the names. Returns the
    /// pane clicked, whose image becomes the shown one.
    fn paint_panes(
        &mut self,
        ui: &mut egui::Ui,
        panes: &[egui::Rect],
        area: egui::Rect,
        right: Option<egui::Rect>,
        [cols, rows]: [usize; 2],
        bare: bool,
    ) -> Option<usize> {
        let mut clicked_pane = None;
        // For the status bar, which tells the one under the pointer.
        let mut shown = vec![(self.list.shown(), Some(self.zoom.last_scale))];
        // The compared half always has its name, and a slideshow does not fade it.
        let others = match right {
            Some(right) => {
                ui.painter().vline(
                    right.left() - 1.0,
                    right.y_range(),
                    egui::Stroke::new(2.0, egui::Color32::from_gray(60)),
                );
                vec![right]
            }
            None => panes[1..].to_vec(),
        };
        for (k, (rect, i)) in others.iter().zip(self.images_in_other_panes()).enumerate() {
            let fading = right.is_none().then_some(k + 1);
            shown.push((i, self.paint_pane(ui, *rect, i, self.zoom.level, fading)));
            if right.is_some() {
                self.paint_name(ui, *rect, i);
            }
            let pane = ui.interact(*rect, ui.scope_id().with(("pane", k)), egui::Sense::click());
            let name = self.name(i);
            pane.widget_info(|| crate::ui::menus::spoken(egui::Role::Image, true, &name));
            if pane.clicked() {
                clicked_pane = Some(i);
            }
        }
        let rects: Vec<egui::Rect> = match right {
            Some(r) => vec![area, r],
            None => panes.to_vec(),
        };
        let pointer = ui.ctx().pointer_hover_pos();
        let hovered = pointer.and_then(|p| rects.iter().position(|r| r.contains(p)));
        // The pane the status bar tells about.
        if let Some(k) = hovered.filter(|_| rects.len() > 1 && !bare)
            && k < shown.len()
        {
            let stroke = egui::Stroke::new(1.5, ui.visuals().selection.bg_fill);
            ui.painter()
                .rect_stroke(rects[k], 0.0, stroke, egui::StrokeKind::Inside);
        }
        let pane = hovered.filter(|&k| k < shown.len()).unwrap_or(0);
        let grid = if right.is_some() {
            [2, 1]
        } else {
            [cols, rows]
        };
        self.status_bar.panes_shown(pane, grid, shown, &self.list);
        if panes.len() > 1 && self.config.pane_names && !self.list.files().is_empty() {
            let shown = std::iter::once(self.list.shown()).chain(self.images_in_other_panes());
            for (rect, i) in panes.iter().zip(shown) {
                self.paint_name(ui, *rect, i);
            }
        }
        clicked_pane
    }

    /// Sets the box the shown image is decoded into (`view_box`). Returns the longest side a
    /// texture may have.
    fn decode_size(&mut self, area: egui::Rect, ppp: f32, max_fit: f32) -> u32 {
        // The image area, not the screen: an image for a whole 4K screen is 33 MB.
        let [w, h] = [(area.width() * ppp) as u32, (area.height() * ppp) as u32];
        let quarter = self.viewing.turn.0 % 2 == 1;
        let turned = |[w, h]: [usize; 2]| if quarter { [h, w] } else { [w, h] };
        let mode = self.config.fit_mode;
        // Fit Width and Fit Height may need up to the screen on the other side, whatever the image,
        // so the neighbours read ahead are sharp too. Fill depends on the image's shape, and uses
        // the longer side until its size is known.
        let long = self.decoding.max_side;
        let orig = (self
            .list
            .loaded_images()
            .get(&self.list.shown())
            .map(|s| s.original_size))
        .or(self.decoding.last_drawn.as_ref().map(|d| d.1));
        let view = match (mode, orig) {
            (0, _) => [w, h],
            (3, Some([ow, oh])) => {
                let [tw, th] = turned([ow, oh]);
                let s = fit_scale(area.size() * ppp, [tw as f32, th as f32], mode);
                let size = |side: usize| (side as f32 * s.min(max_fit)).ceil() as u32;
                [size(ow).clamp(1, long), size(oh).clamp(1, long)]
            }
            (1, _) => [w, long],
            (2, _) => [long, h],
            _ => [w.max(h); 2],
        };
        (self.decoding.view_box, self.decoding.view_area) = (view, [w, h]);
        long
    }

    /// The box file `idx` is shrunk into, for the view and the projector.
    fn decode_box(&self, idx: usize) -> [u32; 2] {
        decode_box(
            self.decoding.view_box,
            self.decoding.view_area,
            self.config.fit_mode == 3,
            idx == self.list.shown(),
            self.viewing.turn.0 % 2 == 1,
            self.window.projector_size(),
        )
    }

    /// Paints the shown image in `area`, fading from the one before in a slideshow. While it is
    /// decoded, it paints `placeholder`, and otherwise why there is no image.
    fn paint_shown(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        area: egui::Rect,
        scale: f32,
        max_fit: f32,
    ) {
        let ppp = ctx.pixels_per_point();
        let mode = self.config.fit_mode;
        let now = self
            .list
            .loaded_images()
            .get(&self.list.shown())
            .map(|s| s.texture.id());
        let fade = now.and_then(|id| self.fading(ctx, 0, id));
        if let Some(loaded) = self.list.loaded_images().get(&self.list.shown()) {
            let size = egui::vec2(
                loaded.original_size[0] as f32,
                loaded.original_size[1] as f32,
            ) * scale
                / ppp;
            let rect = egui::Rect::from_center_size(area.center() + self.zoom.offset, size);
            let tex = self.texture(loaded, ctx);
            // Zoom makes it overflow its pane.
            let clip = ui.clip_rect();
            ui.set_clip_rect(area.intersect(clip));
            let shown = match &fade {
                Some((t, old, orig)) => {
                    let look = (self.config.enlarge_small_images, mode);
                    let zoom = self.zoom.level.map(|z| (z, self.zoom.offset));
                    let at = placed(area, *orig, ppp, look, zoom).0;
                    let uv1 = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                    ui.painter()
                        .image(old.id(), at, uv1, alpha(1.0 - t.powi(4)));
                    *t
                }
                None => 1.0,
            };
            if self.config.checkerboard && loaded.has_transparency() {
                paint_checker(ui.painter(), rect, self.viewing.turn.0, alpha(shown));
            }
            paint_turned(ui, tex, rect, self.viewing.turn, alpha(shown));
            if let Some((part, covers, _)) = (self.decoding.zoomed_part.as_ref())
                .filter(|p| p.under == loaded.texture.id())
                .and_then(|p| p.decoded.as_ref())
            {
                let at = part_rect(rect, loaded.original_size, *covers, self.viewing.turn.1);
                paint_turned_about(ui, part, at, self.viewing.turn, alpha(shown), rect.center());
            }
            ui.set_clip_rect(clip);
            let file = (
                self.list.files()[self.list.shown()].clone(),
                self.list.identity(self.list.shown()),
            );
            self.decoding.last_drawn = Some((loaded.texture.clone(), loaded.original_size, file));
            // The projector follows this view.
            let centre = area.center() + self.zoom.offset;
            let pointer = (ctx.pointer_hover_pos())
                .filter(|p| area.contains(*p))
                .map(|p| p - centre);
            self.last_image_area = Some(ImageArea {
                area,
                ppp,
                scale,
                pan: self.zoom.offset,
                zoomed: self.zoom.level.is_some(),
                pointer,
            });
        } else if let Some((tex, orig, thumb)) = self.placeholder()
            && !self.list.decode_errors().contains_key(&self.list.shown())
        {
            // A thumbnail fills the area, as the image will, while the image before keeps its size.
            let size = egui::vec2(orig[0] as f32, orig[1] as f32);
            let fit = (area.width() * ppp / size.x).min(area.height() * ppp / size.y);
            let fit = if thumb { fit } else { fit.min(max_fit) };
            let rect = egui::Rect::from_center_size(area.center(), size * fit / ppp);
            egui::Image::new(&tex).paint_at(ui, rect);
        } else {
            let text = if self.list.files().is_empty() {
                if self.folder.is_listing() {
                    tr("Reading folder…")
                } else {
                    tr("No images in folder")
                }
            } else if let Some(e) = self.list.decode_errors().get(&self.list.shown()) {
                crate::tf!(
                    "Could not open {name}:\n{e}",
                    name = escaped_name(self.path(self.list.shown())),
                    e
                )
            } else {
                ShownText::default()
            };
            // An error, such as a decoder's message, can be long.
            let (font, grey) = (egui::FontId::proportional(16.0), egui::Color32::GRAY);
            let width = (area.width() - 32.0).max(80.0);
            let galley = ui.painter().layout_shown_wrapped(&text, font, grey, width);
            let at = area.center() - galley.size() / 2.0;
            ui.painter().galley(at, galley, grey);
        }
    }

    /// Paints the notice on a dark card at the foot of `area`. This is the one place a notice is
    /// shown, so a screen reader hears every notice from here.
    pub(crate) fn paint_notice(&self, ui: &egui::Ui, area: egui::Rect) {
        #[cfg(feature = "accessibility")]
        crate::ui::accessibility::speak_notice(ui, area, &self.notice);
        let Some((card, galley)) = self.notice_card(ui, area) else {
            return;
        };
        let is_error = self.notice.messages().iter().any(NoticeMessage::is_error);
        let sign = if is_error { NOTICE_SIGN } else { 0.0 };
        let at = card.min;
        let painter = ui.painter();
        painter.rect_filled(card, 8.0, NOTICE_CARD);
        let stripe = egui::Rect::from_min_size(at, egui::vec2(NOTICE_STRIPE, card.height()));
        let left_corners = egui::CornerRadius {
            nw: 8,
            sw: 8,
            ..Default::default()
        };
        let colour = if is_error { NOTICE_ERROR } else { NOTICE_INFO };
        painter.rect_filled(stripe, left_corners, colour);
        let text_at = at + egui::vec2(NOTICE_STRIPE + NOTICE_PADDING, NOTICE_PADDING);
        if is_error {
            let font = egui::FontId::proportional(20.0);
            let warning = ShownText::untranslated("\u{26a0}");
            painter.show_text(text_at, egui::Align2::LEFT_TOP, warning, font, colour);
        }
        painter.galley(text_at + egui::vec2(sign, 0.0), galley, NOTICE_HEADING);
    }

    /// Where the notice's card lies in `area`, and its text. `None` without a notice.
    fn notice_card(
        &self,
        ui: &egui::Ui,
        area: egui::Rect,
    ) -> Option<(egui::Rect, std::sync::Arc<egui::Galley>)> {
        let messages = self.notice.messages();
        if messages.is_empty() {
            return None;
        }
        let is_error = messages.iter().any(NoticeMessage::is_error);
        let width = notice_text_width(area.width(), is_error);
        let galley = ui.painter().layout_job(notice_layout(messages, width));
        let sign = if is_error { NOTICE_SIGN } else { 0.0 };
        let chrome = egui::vec2(
            NOTICE_STRIPE + 2.0 * NOTICE_PADDING + sign,
            2.0 * NOTICE_PADDING,
        );
        let size = galley.size() + chrome;
        let at = area.center_bottom() - egui::vec2(size.x / 2.0, 16.0 + size.y);
        Some((egui::Rect::from_min_size(at, size), galley))
    }

    /// Paints the window's ID large while `--remote identify` asks for it. A frame is asked for at
    /// the end of that time, so that the ID goes away without other input.
    pub(crate) fn paint_window_id(&self, ui: &egui::Ui, area: egui::Rect) {
        let Some(left) = self.remote.identify_time_left() else {
            return;
        };
        ui.ctx().request_repaint_after(left);
        let id = ShownText::from_file_text_on_one_line(&crate::features::remote::window_id());
        let size = (area.height() / 6.0).clamp(32.0, 160.0);
        let (font, white) = (egui::FontId::proportional(size), egui::Color32::WHITE);
        let galley = (ui.painter()).layout_shown_wrapped(id, font, white, area.width() - 32.0);
        let at = area.center() - galley.size() / 2.0;
        let band = egui::Rect::from_min_size(at, galley.size()).expand(size / 4.0);
        ui.painter()
            .rect_filled(band, size / 6.0, egui::Color32::from_black_alpha(200));
        ui.painter().galley(at, galley, white);
    }

    /// The wheel over the image: zooms about the point under the pointer (Ctrl+wheel, or every
    /// wheel with wheel_zoom), or returns the step to the next or previous image. `fit` is the zoom
    /// that fits, and `right` the compared half.
    fn wheel_input(
        &mut self,
        ctx: &egui::Context,
        response: &egui::Response,
        fit: f32,
        area: egui::Rect,
        panes: &[egui::Rect],
        right: Option<egui::Rect>,
    ) -> Option<Action> {
        let mut step = None;
        // egui turns Ctrl+wheel into zoom_delta, so it zooms in both modes.
        let (mut factor, scroll, notches) = ctx.input(|i| {
            let notches: f32 = i
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::MouseWheel {
                        unit,
                        delta,
                        modifiers,
                        ..
                    } if !modifiers.command => Some(match unit {
                        egui::MouseWheelUnit::Point => delta.y / 50.0,
                        _ => delta.y,
                    }),
                    _ => None,
                })
                .sum();
            (i.zoom_delta(), i.smooth_scroll_delta.y, notches)
        });
        if self.config.wheel_zoom {
            factor *= 1.0 + scroll / 400.0;
        } else {
            // A touchpad's deltas add up to a notch.
            self.zoom.wheel_notches += notches;
            if self.zoom.wheel_notches.abs() >= 1.0 {
                let up = self.zoom.wheel_notches > 0.0;
                step = Some(if up { Action::Previous } else { Action::Next });
                self.zoom.wheel_notches = 0.0;
            }
        }
        if factor != 1.0 {
            let old = self.zoom.level.unwrap_or(fit);
            let new = (old * factor).clamp(0.02, 32.0);
            self.zoom.level = Some(new);
            if let Some(p) = response.hover_pos() {
                // The panes share the offset, so the zoom is about the centre of the one under the
                // pointer.
                let under = (right.iter().chain(panes))
                    .find(|r| r.contains(p))
                    .map_or(area, |r| if *r == panes[0] { area } else { *r });
                let from_centre = p - under.center();
                self.zoom.offset = from_centre - (from_centre - self.zoom.offset) * (new / old);
            }
        }
        step
    }

    #[cfg_attr(not(feature = "video"), allow(unused_variables))] // ctx plays a video only
    pub(crate) fn play_video(&mut self, ctx: &egui::Context) {
        #[cfg(feature = "video")]
        if is_video(&self.location()) {
            self.open_in(&self.config.video_player, vec![self.location()]);
            // Until P resumes it.
            if self.slideshow.is_running() {
                self.slideshow.pause();
                self.update_window_title(ctx);
            }
        }
    }

    /// Ctrl+Page Up/Down on an animation. It stops there, and A plays on.
    pub(crate) fn step_frame(&mut self, action: Action) {
        let n = self
            .list
            .loaded_images()
            .get(&self.list.shown())
            .map_or(1, |s| s.frames.len());
        let at = self.viewing.frame.unwrap_or_else(|| self.playing_frame());
        self.viewing.frame = Some(match action {
            Action::NextPage => (at + 1) % n,
            _ => (at + n - 1) % n,
        });
    }

    /// Ctrl+Page Up/Down in a multi-page image.
    pub(crate) fn step_page(&mut self, action: Action) {
        let pages = self
            .list
            .loaded_images()
            .get(&self.list.shown())
            .map_or(1, |s| s.pages);
        let page = match action {
            Action::NextPage => (self.viewing.page + 1).min(pages - 1),
            _ => self.viewing.page.saturating_sub(1),
        };
        if page != self.viewing.page {
            self.viewing.page = page;
            self.list.forget_loaded_image(self.list.shown());
            self.list.forget_decodes_of(self.list.shown());
            // A page that failed says nothing about the next one.
            self.list.forget_decode_error(self.list.shown());
            self.refill_preload();
        }
    }

    /// Alt+arrow: the pane's image becomes the shown one, as with a click on it.
    pub(crate) fn go_to_pane(&mut self, ctx: &egui::Context, action: Action) {
        let [cols, rows] = self.pane_grid();
        // In one column there is no pane to the side, and in one row none above or below.
        let across = matches!(action, Action::PaneLeft | Action::PaneRight);
        if cols * rows > 1 && if across { cols == 1 } else { rows == 1 } {
            return;
        }
        let cols = cols as isize;
        let step = match action {
            Action::PaneLeft => -1,
            Action::PaneRight => 1,
            Action::PaneUp => -cols,
            _ => cols,
        };
        // Forward, the panes say which image is there, because a slideshow may change them one at a
        // time.
        let pane = (step > 0)
            .then(|| self.images_in_other_panes().get(step as usize - 1).copied())
            .flatten();
        if let Some(i) = pane.or_else(|| self.step(step, false)) {
            self.show_file(ctx, i);
        }
    }

    pub(crate) fn toggle_compare(&mut self) {
        self.is_comparing = !self.is_comparing;
        if self.is_comparing && self.config.layout != "1" {
            self.config.layout = "1".into();
            self.config.save();
        }
        self.refill_preload();
    }

    /// Turns or mirrors the shown image for viewing, until it is saved. After a turn, mirroring
    /// what is on screen mirrors the image first and turns the other way.
    pub(crate) fn turn(&mut self, action: Action) {
        // Until the image is saved, the old picture shows. Turned again, it would be saved twice,
        // into the same temporary file.
        if self
            .file_operations
            .is_saving(&self.path(self.list.shown()))
        {
            self.notice
                .give_error(tr("Still saving the last rotation of this file"));
            return;
        }
        let (q, m) = self.viewing.turn;
        self.viewing.turned_file = self.path(self.list.shown());
        self.viewing.turn = match action {
            Action::RotateCw => ((q + 1) % 4, m),
            Action::RotateCcw => ((q + 3) % 4, m),
            Action::Rotate180 => ((q + 2) % 4, m),
            Action::Mirror => ((4 - q) % 4, !m),
            _ => ((6 - q) % 4, !m),
        };
    }

    /// These modes stay for the next images, until X.
    pub(crate) fn set_fit_mode(&mut self, action: Action) {
        self.zoom.fit();
        self.config.fit_mode = match action {
            Action::FitWidth => 1,
            Action::FitHeight => 2,
            Action::FitFill => 3,
            _ => 0,
        };
        self.config.save();
    }
}

/// Where an image of `orig` is drawn in `rect`, and its scale: at the `zoom` and pan given, or
/// fitted in `mode`, larger than its size only with `enlarge`.
fn placed(
    rect: egui::Rect,
    orig: [usize; 2],
    ppp: f32,
    (enlarge, mode): (bool, u8),
    zoom: Option<(f32, egui::Vec2)>,
) -> (egui::Rect, f32) {
    let size = egui::vec2(orig[0] as f32, orig[1] as f32);
    let (scale, pan) = zoom.unwrap_or_else(|| {
        let fit = fit_scale(rect.size() * ppp, size.into(), mode);
        (if enlarge { fit } else { fit.min(1.0) }, egui::Vec2::ZERO)
    });
    let at = egui::Rect::from_center_size(rect.center() + pan, size * scale / ppp);
    (at, scale)
}

/// Draws `tex` in `rect` (its size before turning), turned by quarter `turns` and mirrored.
pub(crate) fn paint_turned(
    ui: &egui::Ui,
    tex: &egui::TextureHandle,
    rect: egui::Rect,
    turn: (u8, bool),
    tint: egui::Color32,
) {
    paint_turned_about(ui, tex, rect, turn, tint, rect.center());
}

/// As `paint_turned`, about `pivot`, for a part turned about the image's centre.
fn paint_turned_about(
    ui: &egui::Ui,
    tex: &egui::TextureHandle,
    rect: egui::Rect,
    (turns, mirrored): (u8, bool),
    tint: egui::Color32,
    pivot: egui::Pos2,
) {
    let uv = match mirrored {
        true => egui::Rect::from_min_max(egui::pos2(1.0, 0.0), egui::pos2(0.0, 1.0)),
        false => egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
    };
    let angle = turns as f32 * std::f32::consts::FRAC_PI_2;
    egui::Image::new(tex)
        .uv(uv)
        .rotate(angle, (pivot - rect.min) / rect.size())
        .tint(tint)
        .paint_at(ui, rect);
}

/// Paints a checkerboard under a transparent image, with 8-point squares at any size, as one quad
/// of a repeating 2×2 texture.
fn paint_checker(p: &egui::Painter, rect: egui::Rect, turns: u8, tint: egui::Color32) {
    let ctx = p.ctx();
    let id = egui::Id::unique("checkerboard");
    let tex = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id));
    let tex = tex.unwrap_or_else(|| {
        let (a, b) = (egui::Color32::from_gray(102), egui::Color32::from_gray(153));
        let img = egui::ColorImage::new([2, 2], vec![a, b, b, a]);
        let tex = ctx.load_texture("checkerboard", img, egui::TextureOptions::NEAREST_REPEAT);
        ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
        tex
    });
    let size = match turns % 2 {
        1 => rect.size().yx(),
        _ => rect.size(),
    };
    let rect = egui::Rect::from_center_size(rect.center(), size);
    let uv = egui::Rect::from_min_size(egui::Pos2::ZERO, size / 16.0);
    p.image(tex.id(), rect, uv, tint);
}

/// The tint of a fade. The image before is drawn at 1 - t⁴ under the new one at t, which keeps the
/// sum near full brightness, where 1 - t would darken the middle.
fn alpha(a: f32) -> egui::Color32 {
    egui::Color32::from_white_alpha((a.clamp(0.0, 1.0) * 255.0) as u8)
}

/// The scale (screen pixels per image pixel) at which an image of `size` fits `view`, both in
/// pixels. Mode 0 fits the whole image, 1 its width, 2 its height, and 3 fills the view.
fn fit_scale(view: egui::Vec2, size: [f32; 2], mode: u8) -> f32 {
    let (x, y) = (view.x / size[0], view.y / size[1]);
    match mode {
        1 => x,
        2 => y,
        3 => x.max(y),
        _ => x.min(y),
    }
}

/// Whether a texture of `tex` is too small to show an image of `orig` zoomed to `scale` in `view`
/// pixels (all unturned), so that full resolution is loaded.
///
/// The decoders fit an image into a box of whole pixels, and the side worked out from the other can
/// be short by one of its pixels, which is `orig` side to side here. (4000×2657 into a box 1328
/// high is 1998 wide, where 1328.9 high shows it 2000.6 wide.) Only a texture short by more than
/// that is decoded again, so it is not decoded again and again.
fn too_small(tex: [usize; 2], orig: [usize; 2], scale: f32, view: [f32; 2]) -> bool {
    (0..2).any(|i| {
        let j = 1 - i;
        let [o, other] = [orig[i] as f32, orig[j] as f32];
        let fills = other * scale >= view[j] - 1.0;
        let slack = 1.5 + if fills { o / other.max(1.0) } else { 0.0 };
        tex[i] as f32 + slack < (o * scale).min(o)
    })
}

/// Whether an image decoded into the box `was`, to a texture of `tex`, is decoded again for the box
/// `now`: a larger one, unless the texture is the whole image already.
fn grown(now: [u32; 2], was: [u32; 2], tex: [usize; 2], orig: [usize; 2]) -> bool {
    let larger = (0..2).any(|i| now[i] > was[i]);
    larger && (0..2).any(|i| tex[i] < orig[i])
}

/// Whether an image of `orig` at `scale` fits in a texture with sides of at most `long`, and so
/// needs no full resolution. `long` is not the decoders' limit, whose free side is `long` itself in
/// Fit Width and Fit Height.
fn fits_texture(orig: [usize; 2], scale: f32, long: u32) -> bool {
    orig.iter().all(|&side| side as f32 * scale < long as f32)
}

/// The box an image is decoded into. The shown image's turns with it (`quarter`), except in Fill,
/// whose view has the turn in it already. A neighbour in Fill gets the longer side's square,
/// because its shape is not known yet. The box is at least the projector's size.
fn decode_box(
    view: [u32; 2],
    area: [u32; 2],
    fill: bool,
    shown: bool,
    quarter: bool,
    projector: [u32; 2],
) -> [u32; 2] {
    let [w, h] = match (fill, shown) {
        (true, false) => [area[0].max(area[1]); 2],
        _ => view,
    };
    let turned = quarter && shown;
    let [w, h] = if turned && !fill { [h, w] } else { [w, h] };
    let [pw, ph] = if turned {
        [projector[1], projector[0]]
    } else {
        projector
    };
    [w.max(pw), h.max(ph)]
}

pub(crate) fn pane_map_size([cols, rows]: [usize; 2]) -> egui::Vec2 {
    egui::vec2(cols as f32, rows as f32) * (MAP_CELL + egui::vec2(2.0, 2.0))
}

/// A small map of the panes in the status bar, with pane `on` filled in.
pub(crate) fn pane_map(ui: &mut egui::Ui, [cols, rows]: [usize; 2], on: usize) {
    let cell = MAP_CELL;
    let size = pane_map_size([cols, rows]);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    let v = ui.visuals();
    for k in 0..cols * rows {
        let at = egui::vec2((k % cols) as f32, (k / cols) as f32) * (cell + egui::vec2(2.0, 2.0));
        let r = egui::Rect::from_min_size(rect.min + at + egui::vec2(1.0, 1.0), cell);
        if k == on {
            ui.painter().rect_filled(r, 1.0, v.selection.bg_fill);
        } else {
            let stroke = egui::Stroke::new(1.0, v.weak_text_color());
            ui.painter()
                .rect_stroke(r, 1.0, stroke, egui::StrokeKind::Inside);
        }
    }
    response.tip(tr(
        "The pane these details are of: the one under the pointer",
    ));
}

fn layout_grid(layout: &str) -> [usize; 2] {
    LAYOUTS
        .iter()
        .find(|l| l.0 == layout)
        .map_or([1, 1], |l| l.2)
}

/// Starts the decode workers, in a pool that replaces one stuck on a share that stopped answering.
/// They skip images the list has moved past. On a share an image read ahead waits first for the
/// images `awaited`.
fn spawn_decoders(
    ctx: &egui::Context,
    workers: usize,
    (kept_images, awaited): (
        &Arc<Mutex<Vec<PathBuf>>>,
        &crate::model::listing::ImagesAwaited,
    ),
    full_resolution_count: &Arc<AtomicUsize>,
    auto_rotate: &Arc<AtomicBool>,
) -> (mpsc::Sender<DecodeJob>, mpsc::Receiver<Decoded>) {
    let (jobs, job_rx) = mpsc::channel::<DecodeJob>();
    let (done_tx, done) = mpsc::channel();
    let (kept_images, full_resolution_count, auto_rotate, ctx, awaited) = (
        kept_images.clone(),
        full_resolution_count.clone(),
        auto_rotate.clone(),
        ctx.clone(),
        awaited.clone(),
    );
    let at_the_gate = Arc::new(AtomicUsize::new(0));
    crate::support::threads::spawn_worker_pool(
        workers,
        STUCK_AFTER,
        job_rx,
        |_| {},
        // Never set aside, also when a link in their folder leads to a share that stopped
        // answering.
        |_| None,
        move |job: DecodeJob| {
            let DecodeJob {
                size,
                path,
                page,
                request_number,
                max_box,
            } = job;
            // Whether the job is still wanted: not for an image moved past, nor a part the view has
            // left (#388).
            let judge = || {
                let kept = lock_even_if_poisoned(&kept_images);
                let n = full_resolution_count.load(Ordering::Relaxed);
                let (wanted, is_shown) = is_wanted(&kept, n, &path, size != DecodeSize::Shown);
                let part_left = matches!(&size, DecodeSize::Part(_, w) if !w.is_wanted());
                (wanted && !part_left, is_shown)
            };
            // An image read ahead lets the images awaited go first, and is judged again after the
            // wait. The last decoder does not wait while every other one is at the gate, because
            // the image awaited may be behind it in the queue.
            let others_at_the_gate = at_the_gate.fetch_add(1, Ordering::SeqCst);
            let turn = (others_at_the_gate + 1 < workers).then(|| {
                crate::model::listing::ReadsFirst::for_files_anywhere(&awaited)
                    .before_work_nobody_waits_for(&path, || judge().0)
            });
            at_the_gate.fetch_sub(1, Ordering::SeqCst);
            let (wanted, is_shown) = judge();
            // The shown image takes its share of the decodes' memory budget first.
            crate::images::decode::let_this_thread_go_first(is_shown);
            if turn.as_ref().is_some_and(Option::is_none) || !wanted {
                let _ = done_tx.send(Decoded {
                    rotated: false,
                    path,
                    page,
                    request_number,
                    result: None,
                    part: None,
                    read: None,
                });
                return;
            }
            let rotated = auto_rotate.load(Ordering::Relaxed);
            let read = crate::files::file_io::fingerprint(&path);
            let (result, part) = decode_sized(&path, size, max_box, rotated, page);
            let _ = done_tx.send(Decoded {
                rotated,
                path,
                page,
                request_number,
                result: Some(result),
                part,
                read,
            });
            #[allow(unsafe_code)]
            // glibc does not return freed memory from the threads' malloc arenas on its own,
            // and decoding leaves several image-sized buffers in each thread.
            // SAFETY: malloc_trim has no preconditions beyond a working glibc malloc.
            unsafe {
                libc::malloc_trim(0)
            };
            ctx.request_repaint();
        },
    );
    (jobs, done)
}

/// Decodes the image at `path`. Returns it, and for a part of it what its pixels cover. The
/// histogram and the blurred copy are made here so that the UI thread never walks the pixels.
fn decode_sized(
    path: &Path,
    size: DecodeSize,
    max_box: [u32; 2],
    rotated: bool,
    page: crate::images::decode::PageNumber,
) -> (
    Result<crate::images::decode::DecodedImage, ShownText>,
    Option<egui::Rect>,
) {
    if let DecodeSize::Part(part, wanted) = size {
        let still = move || wanted.is_wanted();
        let decoded = catch_panic_as_error(|| Ok(jpeg_part(path, part, rotated, still)?));
        let covers = decoded.as_ref().ok().map(|d| d.2);
        let decoded = decoded.map(|(img, orig, _)| {
            let hist = histogram(&img);
            (vec![(img, 0)], orig, hist, 1, egui::ColorImage::default())
        });
        return (decoded, covers);
    }
    let decoded = catch_panic_as_error(|| Ok(decode(path, max_box, rotated, page.0)?));
    let decoded = decoded.map(|(frames, orig, pages)| {
        let hist = histogram(&frames[0].0);
        let blurred = small_blurred(&frames[0].0);
        (frames, orig, hist, pages, blurred)
    });
    (decoded, None)
}

/// Whether a decoder wants the job for the file `path` (at full resolution when `full`), and
/// whether it is of the shown image, the first of `kept`. A job goes by its file, as a listing may
/// have changed its place while it waited.
fn is_wanted(kept: &[PathBuf], full_count: usize, path: &Path, full: bool) -> (bool, bool) {
    let wanted = kept.iter().any(|k| k == path)
        && (!full || kept.iter().take(full_count).any(|k| k == path));
    (wanted, kept.first().is_some_and(|k| k == path))
}

/// Draws a play button over a video's preview frame. Returns whether it was clicked.
#[cfg(feature = "video")]
fn play_button(ui: &egui::Ui, area: egui::Rect) -> bool {
    let shade = egui::Color32::from_black_alpha(150);
    let button = egui::Rect::from_center_size(area.center(), egui::vec2(96.0, 96.0));
    let play = ui.interact(button, ui.scope_id().with("play"), egui::Sense::click());
    let text = tr("Video: Enter or click to play");
    play.widget_info(|| crate::ui::menus::spoken(egui::Role::Button, true, &text));
    let p = ui.painter();
    p.circle_filled(button.center(), 48.0, shade);
    let c = button.center();
    let triangle = vec![
        c + egui::vec2(-14.0, -22.0),
        c + egui::vec2(24.0, 0.0),
        c + egui::vec2(-14.0, 22.0),
    ];
    p.add(egui::Shape::convex_polygon(
        triangle,
        egui::Color32::WHITE,
        egui::Stroke::NONE,
    ));
    let label = p.layout_shown(
        &text,
        egui::FontId::proportional(16.0),
        egui::Color32::WHITE,
    );
    let at = egui::Rect::from_center_size(
        button.center_bottom() + egui::vec2(0.0, 28.0),
        label.size() + egui::vec2(20.0, 10.0),
    );
    p.rect_filled(at, 6.0, shade);
    p.galley(at.min + egui::vec2(10.0, 5.0), label, egui::Color32::WHITE);
    play.clicked()
}

/// The sign of a file Check Images found broken.
pub(crate) fn broken_mark(p: &egui::Painter, centre: egui::Pos2, text_size: f32) {
    p.circle_filled(centre, 7.0, egui::Color32::from_rgb(240, 140, 0));
    let bold = egui::FontId::proportional(text_size * 0.85);
    p.show_text(
        centre,
        egui::Align2::CENTER_CENTER,
        ShownText::untranslated("!"),
        bold,
        egui::Color32::BLACK,
    );
}

/// The most milliseconds that `share` of the counted frames took, 0 when none was counted.
pub(crate) fn frame_at(frame_ms: &[u32], share: f64) -> usize {
    let total: u32 = frame_ms.iter().sum();
    let mut seen = 0;
    (frame_ms.iter().position(|&n| {
        seen += n;
        total > 0 && seen as f64 >= share * total as f64
    }))
    .unwrap_or(0)
}

/// The panes of a layout `[cols, rows]` in `max`, and the area of the shown image: the first, or
/// the left half when comparing.
fn pane_rects(
    max: egui::Rect,
    [cols, rows]: [usize; 2],
    compare: bool,
) -> (Vec<egui::Rect>, egui::Rect, Option<egui::Rect>) {
    let cell = max.size() / egui::vec2(cols as f32, rows as f32);
    let panes: Vec<egui::Rect> = (0..rows * cols)
        .map(|k| {
            let at = egui::vec2((k % cols) as f32, (k / cols) as f32) * cell;
            let rect = egui::Rect::from_min_size(max.min + at, cell);
            if cols * rows > 1 {
                rect.shrink(1.0)
            } else {
                rect
            }
        })
        .collect();
    let full = panes[0];
    let (area, right) = if compare && panes.len() == 1 {
        let (l, r) = full.split_left_right_at_fraction(0.5);
        (
            l.shrink2(egui::vec2(1.0, 0.0)),
            Some(r.shrink2(egui::vec2(1.0, 0.0))),
        )
    } else {
        (full, None)
    };
    (panes, area, right)
}

/// How wide a notice's text may be. The card is at most 70 % of the area and 900 points, but takes
/// nearly all of a narrow area, so that a few words still fit on a line. `is_error` makes room for
/// the warning sign.
fn notice_text_width(area_width: f32, is_error: bool) -> f32 {
    let card = (area_width * 0.7)
        .min(900.0)
        .max((area_width - 16.0).min(320.0));
    let sign = if is_error { NOTICE_SIGN } else { 0.0 };
    (card - NOTICE_STRIPE - 2.0 * NOTICE_PADDING - sign).max(40.0)
}

fn notice_layout(messages: &[NoticeMessage], width: f32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = width;
    let heading = egui::TextFormat::simple(egui::FontId::proportional(17.0), NOTICE_HEADING);
    let detail = egui::TextFormat::simple(egui::FontId::proportional(14.0), NOTICE_DETAIL);
    let line_break = ShownText::untranslated("\n");
    for (i, message) in messages.iter().enumerate() {
        let first = match i > 0 {
            true => ShownText::concat([&line_break, &message.heading]),
            false => message.heading.clone(),
        };
        job.append_shown(&first, 0.0, heading.clone());
        if !message.detail.is_empty() {
            let detail_text = ShownText::concat([&line_break, &message.detail]);
            job.append_shown(&detail_text, 0.0, detail.clone());
        }
    }
    job
}

#[cfg(test)]
mod tests {
    use crate::files::new_names;
    use crate::images::decode;
    use crate::model::listing;
    use crate::support::test_support::{app_on, save_images, temp_dir, wait_until};
    use crate::support::threads;
    use crate::ui::actions;
    use eframe::egui;
    use std::fs;
    use std::thread;

    /// A pair that was never set aside gets a new number, so a screen reader is not told an old
    /// number for a new text.
    #[test]
    fn a_notice_put_back_keeps_only_its_own_number() {
        let mut notice = super::Notice::told_at_start([Some("a".into()), None, None], None, &[]);
        let kept = notice.set_aside();
        notice.put_back(kept.clone());
        assert_eq!(notice.set_aside(), kept);
        let b = vec![super::NoticeMessage::new(
            "b".into(),
            super::MessageKind::Ordinary,
        )];
        notice.put_back(Some((b.clone(), 99)));
        assert_eq!(notice.set_aside(), Some((b, 2)));
    }

    /// One message at the start does not hide the others.
    #[test]
    fn a_start_notice_shows_every_message() {
        let errors = [
            Some("Settings file: bad line".into()),
            None,
            Some("t.desktop".into()),
        ];
        let left = Some("The old marks file is left".into());
        let old = ["plugins/ is no longer read".into(), "decoders/ too".into()];
        let notice = super::Notice::told_at_start(errors, left, &old);
        let kinds: Vec<bool> = notice.messages().iter().map(|m| m.is_error()).collect();
        assert_eq!(kinds, [true, true, false, false]);
        let text = notice.text().unwrap_or_default();
        assert!(text.ends_with("plugins/ is no longer read; and 1 more (glimt --check-config)"));
        assert_eq!(
            super::Notice::told_at_start([None, None, None], None, &[]).text(),
            None
        );
    }

    /// Errors are shown as errors, also under a later ordinary notice, and a file name holding ": "
    /// does not split a heading.
    #[test]
    fn errors_are_told_from_ordinary_notices() {
        let is_error = |notice: &super::Notice| notice.messages().iter().any(|m| m.is_error());
        let headings = |notice: &super::Notice| {
            (notice.messages().iter())
                .map(|m| (m.heading.clone(), m.detail.clone()))
                .collect::<Vec<_>>()
        };
        let mut notice = super::Notice::default();
        notice.give("Saved a.jpg: done".into());
        assert!(!is_error(&notice));
        assert_eq!(headings(&notice), [("Saved a.jpg: done".into(), "".into())]);
        let refused = "\"Trip: Paris.jpg\": a vfat file system allows none of : ? *";
        notice.give_error(refused);
        assert!(is_error(&notice));
        assert_eq!(headings(&notice), [(refused.into(), "".into())]);
        notice.give_error(super::Failure::because(
            "Could not open Trip: Paris".into(),
            "No such file".into(),
        ));
        let open = ("Could not open Trip: Paris".into(), "No such file".into());
        assert_eq!(headings(&notice), [open]);
        assert_eq!(
            notice.text(),
            Some("Could not open Trip: Paris\nNo such file")
        );
        notice.clear();
        notice.keep_until_drawn("Could not save b.jpg: Permission denied".into());
        notice.keep_until_drawn("Could not save marks: Read-only file system".into());
        notice.give("Copied 3 files".into());
        assert!(is_error(&notice));
        let text = notice.text().unwrap_or_default();
        assert_eq!(
            text,
            "Copied 3 files\nCould not save b.jpg: Permission denied\nCould not save marks: \
             Read-only file system"
        );
        assert_eq!(notice.messages().len(), 3);
        assert!(notice.messages()[1..].iter().all(|m| m.is_error()));
    }

    /// A notice's card fits its area and leaves room for a few words.
    #[test]
    fn a_notice_card_fits_its_area() {
        for area in [120.0, 240.0, 400.0, 800.0, 1280.0, 1920.0, 3840.0] {
            for is_error in [false, true] {
                let text = super::notice_text_width(area, is_error);
                let sign = if is_error { super::NOTICE_SIGN } else { 0.0 };
                let card = text + super::NOTICE_STRIPE + 2.0 * super::NOTICE_PADDING + sign;
                assert!(text >= 40.0, "{area}: {text}");
                assert!(card <= 900.0, "{area}: {card}");
                if area >= 460.0 {
                    assert!(card <= area * 0.7 + 0.5, "{area}: {card}");
                }
                if area >= 160.0 {
                    assert!(card <= area - 16.0, "{area}: {card}");
                }
            }
        }
    }

    /// The text on a notice's card meets WCAG AA (4.5), and the stripes stand out from it (3).
    #[test]
    fn a_notice_card_reads_well() {
        let contrast = crate::ui::file_list::contrast;
        for colour in [
            super::NOTICE_HEADING,
            super::NOTICE_DETAIL,
            super::NOTICE_ERROR,
        ] {
            let ratio = contrast(colour, super::NOTICE_CARD);
            assert!(ratio >= 4.5, "{colour:?}: {ratio}");
        }
        for stripe in [super::NOTICE_ERROR, super::NOTICE_INFO] {
            let ratio = contrast(stripe, super::NOTICE_CARD);
            assert!(ratio >= 3.0, "{stripe:?}: {ratio}");
        }
    }

    /// Going to another image leaves nothing of the one before.
    #[test]
    fn another_image_starts_afresh() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png", "b.png"]);
        let (mut app, ctx) = app_on(&dir);
        app.config.save_orientation = false;
        app.viewing.turn = (1, true);
        app.viewing.page = 2;
        app.viewing.frame = Some(3);
        app.viewing.turned_file = dir.join("a.png");
        app.show_file(&ctx, 1);
        let v = &app.viewing;
        assert_eq!((v.turn, v.page, v.frame), ((0, false), 0, None));
        assert!(v.turned_file.as_os_str().is_empty() && v.crop.is_none());
    }

    /// The sharp image stays while the same file is decoded again, not its thumbnail stretched over
    /// the view. Another file's image gives way to the thumbnail.
    #[test]
    fn a_decode_again_keeps_the_sharp_image_of_the_same_file() {
        use eframe::egui::{Color32, ColorImage};
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png", "b.png"]);
        let (mut app, ctx) = app_on(&dir);
        let texture = |name| {
            ctx.load_texture(
                name,
                ColorImage::new([1, 1], vec![Color32::RED; 1]),
                Default::default(),
            )
        };
        let (shown, other) = (app.list.shown(), 1 - app.list.shown());
        let name = |i: usize| app.list.files()[i].clone();
        let (thumbnail, sharp) = (texture("thumbnail"), texture("sharp"));
        let file = (name(shown), app.list.identity(shown));
        app.thumbs
            .keep_thumbnail(&file.0, file.1, thumbnail.clone());
        app.decoding.last_drawn = Some((sharp.clone(), [4, 4], file));
        let placeholder = app.placeholder().unwrap();
        assert_eq!((placeholder.0.id(), placeholder.2), (sharp.id(), false));
        let file = (name(other), app.list.identity(other));
        app.decoding.last_drawn = Some((sharp, [4, 4], file));
        let placeholder = app.placeholder().unwrap();
        assert_eq!((placeholder.0.id(), placeholder.2), (thumbnail.id(), true));
    }

    /// An image left lets go of its zoomed part with no frame drawn, so its djpeg is stopped (#406)
    /// or, when it failed, tried again (#391).
    #[test]
    fn an_image_left_lets_go_of_its_zoomed_part() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png", "b.png"]);
        let (mut app, ctx) = app_on(&dir);
        let shown = app.list.shown();
        let path = app.path(shown);
        let part = super::ZoomedPart::new(path.clone(), egui::TextureId::Managed(1));
        let wanted = part.wanted();
        app.decoding.zoomed_part = Some(part);
        app.decoding.part_failed =
            Some((path, crate::support::format::ShownText::untranslated("x")));
        app.show_file(&ctx, shown);
        assert!(wanted.is_wanted() && app.decoding.part_failed.is_some());
        app.show_file(&ctx, 1 - shown);
        assert!(!wanted.is_wanted() && app.decoding.part_failed.is_none());
    }

    /// An image read ahead holds the walk of a tree on a share from when it becomes the next image
    /// until its decode is in (#256).
    #[test]
    fn an_image_read_ahead_is_awaited_once_it_is_the_next_one() {
        let dir = temp_dir();
        save_images(
            &dir,
            2,
            &["a.png", "b.png", "c.png", "d.png", "e.png", "f.png"],
        );
        let (mut app, ctx) = app_on(&dir);
        assert_eq!(app.decoding.preload.load(super::Ordering::Relaxed), 2);
        app.show_file(&ctx, 2);
        let awaited = |app: &crate::App| app.decoding.images_awaited.paths();
        let read_ahead = |app: &crate::App| app.list.decodes_pending().get(&(4, false)).cloned();
        let asked = read_ahead(&app).expect("e.png is read ahead");
        assert!(
            !awaited(&app).contains(&dir.join("e.png")),
            "read ahead only"
        );
        assert!(awaited(&app).contains(&dir.join("d.png")), "the next image");
        // The decodes are not taken here, so e.png's is still on its way when it is the next image.
        app.show_file(&ctx, 3);
        assert_eq!(read_ahead(&app), Some(asked));
        assert!(
            awaited(&app).contains(&dir.join("e.png")),
            "the next image now"
        );
        let tree = dir.join("tree");
        fs::create_dir_all(tree.join("sub")).unwrap();
        fs::write(tree.join("sub").join("1.jpg"), "x").unwrap();
        new_names::test_mount(&tree, Some("cifs"));
        let walk = {
            let (tree, awaited) = (tree.clone(), app.decoding.images_awaited().clone());
            threads::spawn_in_a_test(move || {
                let types = listing::Types::IMAGES;
                let stop = std::sync::atomic::AtomicBool::new(false);
                listing::list_tree(&tree, types, &stop, &awaited, |_| {}, |_| {}).is_ok()
            })
        };
        thread::sleep(std::time::Duration::from_millis(300));
        let waited = !walk.is_finished();
        let start = std::time::Instant::now();
        while !awaited(&app).is_empty() && start.elapsed() < std::time::Duration::from_secs(5) {
            app.receive_decoded(&ctx);
        }
        let walked = walk.join().unwrap();
        new_names::test_mount(&tree, None);
        assert!(waited, "the walk waits for the next image");
        assert!(walked);
        assert!(app.list.loaded_images().contains_key(&4), "decoded");
    }

    /// A job waiting while the list was read again is still wanted, though its image has another
    /// place.
    #[test]
    fn a_job_is_wanted_by_its_file_not_its_place() {
        use std::path::{Path, PathBuf};
        let kept: Vec<PathBuf> = ["/p/b.jpg", "/p/c.jpg", "/p/a.jpg"]
            .map(PathBuf::from)
            .into();
        let wanted = |path: &str, full| super::is_wanted(&kept, 1, Path::new(path), full);
        assert_eq!(wanted("/p/b.jpg", false), (true, true));
        assert_eq!(wanted("/p/b.jpg", true), (true, true));
        assert_eq!(wanted("/p/c.jpg", false), (true, false));
        assert_eq!(wanted("/p/c.jpg", true), (false, false));
        assert_eq!(wanted("/p/d.jpg", false), (false, false));
    }

    /// An SVG at full resolution is asked for in the largest texture, so that a zoom past 100 % is
    /// sharp.
    #[cfg(feature = "svg")]
    #[test]
    fn an_svg_at_full_resolution_fills_the_largest_texture() {
        let dir = temp_dir();
        let icon = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"50\"/>";
        fs::write(dir.join("a.svg"), icon).unwrap();
        let (mut app, ctx) = app_on(&dir);
        app.refill_preload();
        let shown = |app: &crate::App| app.list.loaded_images().contains_key(&0);
        wait_until(&mut app, &ctx, shown);
        app.request_decode(0, true);
        let largest = app.decoding.max_side;
        let asked = app.list.decodes_pending().get(&(0, true)).map(|job| job.2);
        assert_eq!(asked, Some([largest; 2]));
    }

    /// A full-resolution decode that fails leaves the screen-size decode of the file free, and is
    /// not asked for again.
    #[test]
    fn a_failed_full_resolution_decode_leaves_the_size_shown() {
        let dir = temp_dir();
        save_images(&dir, 8, &["a.png", "b.png"]);
        let (mut app, ctx) = app_on(&dir);
        let loaded = |a: &crate::App| a.list.loaded_images().contains_key(&0);
        wait_until(&mut app, &ctx, loaded);
        fs::rename(dir.join("a.png"), dir.join("a.away")).unwrap();
        app.request_decode(0, true);
        let answered = |a: &crate::App| !a.list.decodes_pending().contains_key(&(0, true));
        wait_until(&mut app, &ctx, answered);
        fs::rename(dir.join("a.away"), dir.join("a.png")).unwrap();
        app.request_decode(0, true);
        assert!(!app.list.decodes_pending().contains_key(&(0, true)));
        app.list.forget_loaded_image(0);
        app.request_decode(0, false);
        wait_until(&mut app, &ctx, loaded);
        assert!(!app.list.decode_errors().contains_key(&0));
    }

    /// Alt+arrow does nothing where the layout has no pane that way.
    #[test]
    fn a_pane_key_follows_the_grid() {
        use actions::Action;
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png", "b.png", "c.png"]);
        let (mut app, ctx) = app_on(&dir);
        app.config.save_orientation = false;
        for (layout, dead, live) in [
            ("1x2", Action::PaneRight, Action::PaneDown),
            ("2x1", Action::PaneDown, Action::PaneRight),
        ] {
            app.config.layout = layout.into();
            app.show_file(&ctx, 0);
            app.list.set_panes(vec![1]);
            app.go_to_pane(&ctx, dead);
            assert_eq!(app.list.shown(), 0, "{layout}");
            app.go_to_pane(&ctx, live);
            assert_eq!(app.list.shown(), 1, "{layout}");
        }
    }

    /// In Compare with two files selected, Alt+Right shows the other selected file, not the next in
    /// the list.
    #[test]
    fn a_pane_key_in_compare_shows_the_compared_image() {
        use actions::Action;
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png", "b.png", "c.png", "d.png", "e.png"]);
        let (mut app, ctx) = app_on(&dir);
        app.config.save_orientation = false;
        app.show_file(&ctx, 0);
        app.list.select([0, 4].into());
        app.toggle_compare();
        assert_eq!(app.images_in_other_panes(), [4]);
        app.go_to_pane(&ctx, Action::PaneDown);
        assert_eq!(app.list.shown(), 0);
        app.go_to_pane(&ctx, Action::PaneRight);
        assert_eq!((app.list.shown(), app.compared_image()), (4, Some(0)));
    }

    #[test]
    fn frame_shares() {
        let mut ms = [0; 256];
        assert_eq!(super::frame_at(&ms, 0.5), 0);
        ms[2] = 5;
        ms[3] = 4;
        ms[90] = 1;
        let at = |share| super::frame_at(&ms, share);
        assert_eq!((at(0.5), at(0.9), at(1.0)), (2, 3, 90));
    }

    /// A 4:3 image in a 2:1 view.
    #[test]
    fn fits_in_each_mode() {
        let view = egui::vec2(200.0, 100.0);
        let fits = [0, 1, 2, 3].map(|m| super::fit_scale(view, [400.0, 300.0], m));
        assert_eq!(fits, [1.0 / 3.0, 0.5, 1.0 / 3.0, 0.5]);
    }

    /// Only a photo shown larger than a texture may be needs full resolution after the window grew.
    #[test]
    fn decodes_again_at_the_size_shown() {
        // Shown as 3000×2000.
        assert!(super::fits_texture([6000, 4000], 0.5, 16384));
        // A panorama shown 20,000 pixels wide.
        assert!(!super::fits_texture([40000, 2000], 0.5, 16384));
    }

    /// A fitted image is decoded again only for a larger box, whatever the decoders round. (A JPEG
    /// of 13484×2499 in Fit Height came out 6014 wide where 6021 were shown, again and again.)
    #[test]
    fn decodes_again_only_for_a_larger_box() {
        assert!(!super::grown(
            [16384, 1115],
            [16384, 1115],
            [6014, 1115],
            [13484, 2499]
        ));
        assert!(super::grown(
            [16384, 1116],
            [16384, 1115],
            [6014, 1115],
            [13484, 2499]
        ));
        // A strip of 10000×5 fitted 1920 wide, the window then 3840 wide.
        assert!(super::grown(
            [3840, 1000],
            [1920, 1000],
            [1920, 1],
            [10000, 5]
        ));
        assert!(!super::grown(
            [1000, 600],
            [1920, 1080],
            [960, 540],
            [4000, 2250]
        ));
        assert!(!super::grown(
            [3840, 2160],
            [1920, 1080],
            [640, 480],
            [640, 480]
        ));
    }

    /// A photo in a window whose height is not whole pixels is not decoded again and again, though
    /// its width comes out two pixels short.
    #[test]
    fn a_texture_short_on_one_side_is_the_size_shown() {
        let view = [2614.0, 1328.9];
        let fit = 1328.9 / 2657.0;
        assert!(!super::too_small([1998, 1328], [4000, 2657], fit, view));
        assert!(super::too_small(
            [1998, 1328],
            [4000, 2657],
            0.75,
            [4000.0, 2000.0]
        ));
        assert!(super::too_small([1998, 1328], [4000, 2657], 1.0, view));
        assert!(!super::too_small([4000, 2657], [4000, 2657], 1.0, view));
        // In Fit Width the height is worked out from the width.
        assert!(!super::too_small(
            [2000, 1328],
            [4000, 2657],
            2000.6 / 4000.0,
            [2000.6, 8192.0]
        ));
        // A strip of 10000×5 fitted 1920 wide, the window then 3840 wide.
        assert!(!super::too_small(
            [1920, 1],
            [10000, 5],
            0.192,
            [1920.0, 1000.0]
        ));
        assert!(super::too_small(
            [1920, 1],
            [10000, 5],
            0.384,
            [3840.0, 1000.0]
        ));
    }

    /// The box turns with the shown image only, and is at least the projector's.
    #[test]
    fn decode_box_turns_with_the_shown_image_only() {
        let b = |shown, quarter, fill| {
            super::decode_box([1920, 1080], [1920, 1080], fill, shown, quarter, [0, 0])
        };
        assert_eq!(b(true, false, false), [1920, 1080]);
        assert_eq!(b(true, true, false), [1080, 1920]);
        assert_eq!(b(false, true, false), [1920, 1080]);
        assert_eq!(b(false, false, true), [1920, 1920]);
        assert_eq!(b(true, true, true), [1920, 1080]);
        let with_projector =
            super::decode_box([800, 600], [800, 600], false, true, true, [1920, 1080]);
        assert_eq!(with_projector, [1080, 1920]);
        let neighbour = super::decode_box([800, 600], [800, 600], false, false, true, [1920, 1080]);
        assert_eq!(neighbour, [1920, 1080]);
    }

    /// On a share, an image read ahead that the user has moved past leaves the decoders at once,
    /// also while it waits at the gate for the image awaited.
    #[test]
    fn an_image_read_ahead_that_was_passed_leaves_the_decoders_at_once() {
        use new_names::test_mount;
        use std::sync::atomic::{AtomicBool, AtomicUsize};
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant};
        let dir = temp_dir();
        test_mount(&dir, Some("cifs"));
        let (kept, awaited) = (
            Arc::new(Mutex::new(Vec::new())),
            listing::ImagesAwaited::default(),
        );
        awaited.set(vec![dir.join("shown.jpg")]);
        // Two decoders, as the last one does not wait at the gate.
        let (jobs, done) = super::spawn_decoders(
            &egui::Context::default(),
            2,
            (&kept, &awaited),
            &Arc::new(AtomicUsize::new(1)),
            &Arc::new(AtomicBool::new(true)),
        );
        let job = |name: &str| super::DecodeJob {
            size: super::DecodeSize::Shown,
            path: dir.join(name),
            page: decode::PageNumber(0),
            request_number: 1,
            max_box: [100, 100],
        };
        let began = Instant::now();
        jobs.send(job("passed.jpg")).unwrap();
        let answer = done.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(answer.result.is_none());
        assert!(
            began.elapsed() < Duration::from_secs(1),
            "{:?}",
            began.elapsed()
        );
        *threads::lock_even_if_poisoned(&kept) = vec![dir.join("shown.jpg"), dir.join("next.jpg")];
        jobs.send(job("next.jpg")).unwrap();
        thread::sleep(Duration::from_millis(300));
        assert!(done.try_recv().is_err(), "it waits for the image awaited");
        let passed = Instant::now();
        *threads::lock_even_if_poisoned(&kept) = vec![dir.join("shown.jpg")];
        let answer = done.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(answer.result.is_none());
        assert!(
            passed.elapsed() < Duration::from_secs(1),
            "{:?}",
            passed.elapsed()
        );
        test_mount(&dir, None);
    }

    /// With more images read ahead than decoders, one is still left for the image awaited (#295).
    #[test]
    fn a_decoder_is_left_for_the_image_awaited() {
        use new_names::test_mount;
        use std::sync::atomic::{AtomicBool, AtomicUsize};
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant};
        let dir = temp_dir();
        test_mount(&dir, Some("cifs"));
        let kept = ["shown.jpg", "next.jpg", "after.jpg"].map(|name| dir.join(name));
        let (kept, awaited) = (
            Arc::new(Mutex::new(kept.to_vec())),
            listing::ImagesAwaited::default(),
        );
        awaited.set(vec![dir.join("shown.jpg")]);
        let (jobs, done) = super::spawn_decoders(
            &egui::Context::default(),
            2,
            (&kept, &awaited),
            &Arc::new(AtomicUsize::new(1)),
            &Arc::new(AtomicBool::new(true)),
        );
        let job = |name: &str| super::DecodeJob {
            size: super::DecodeSize::Shown,
            path: dir.join(name),
            page: decode::PageNumber(0),
            request_number: 1,
            max_box: [100, 100],
        };
        jobs.send(job("next.jpg")).unwrap();
        thread::sleep(Duration::from_millis(300));
        assert!(done.try_recv().is_err(), "it waits for the image awaited");
        let began = Instant::now();
        jobs.send(job("after.jpg")).unwrap();
        jobs.send(job("shown.jpg")).unwrap();
        for _ in 0..2 {
            let answer = done.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(answer.result.is_some(), "{:?}", answer.path);
        }
        assert!(
            began.elapsed() < Duration::from_secs(2),
            "{:?}",
            began.elapsed()
        );
        test_mount(&dir, None);
    }
}
