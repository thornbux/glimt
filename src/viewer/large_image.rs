//! A JPEG too large for one texture or one decode, such as a scan of 44100×13201 (2.3 GB at full
//! resolution). Zoomed in past the image at the window's size, only the part on screen and a
//! margin around it is decoded, by djpeg at the zoom shown, and drawn over that image. The view
//! asks for a new part when it leaves the one it has. Without djpeg, or when djpeg fails on the
//! file, the image is decoded whole at the largest fraction that fits (`decode::scaled`).

use crate::images::decode::{ImagePart, fits_decode_limit};
use eframe::egui;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Whether the part a `ZoomedPart` asked for is still wanted. The `ZoomedPart` ends it when it
/// is dropped, which is how the view leaves a part: fitted again, another image or texture, or
/// a part that failed. djpeg asks it as it writes and is stopped when it is no longer wanted.
/// Before, the view dropped only the request, and the running djpeg went on to its end (#388).
#[derive(Clone, Debug)]
pub(crate) struct PartWanted(Arc<AtomicBool>);

impl PartWanted {
    /// Whether the part is still wanted.
    pub(crate) fn is_wanted(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Two are the same when they are of the same `ZoomedPart`.
impl PartialEq for PartWanted {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// The part of the shown image decoded at the zoom shown, for the texture of the image under it.
pub(crate) struct ZoomedPart {
    /// The file, and the texture of the image at the window's size that it is drawn over. A new
    /// texture (another image, or the file read again) makes a new `ZoomedPart`.
    pub(crate) path: PathBuf,
    pub(crate) under: egui::TextureId,
    /// The request on its way, by its number, and the part it asks for. Only one is on its way
    /// at a time, so panning never queues several runs of djpeg.
    pub(crate) asked: Option<(u64, ImagePart)>,
    /// The part decoded: its texture, what it covers in image pixels, and the part asked for,
    /// which `decode::jpeg_part` covers whole.
    pub(crate) decoded: Option<(egui::TextureHandle, egui::Rect, ImagePart)>,
    /// Whether its parts are still wanted, until it is dropped.
    wanted: PartWanted,
}

impl Drop for ZoomedPart {
    fn drop(&mut self) {
        self.wanted.0.store(false, Ordering::Relaxed);
    }
}

impl ZoomedPart {
    /// No part yet, of the file `path` drawn over the texture `under`.
    pub(crate) fn new(path: PathBuf, under: egui::TextureId) -> ZoomedPart {
        ZoomedPart {
            path,
            under,
            asked: None,
            decoded: None,
            wanted: PartWanted(Arc::new(AtomicBool::new(true))),
        }
    }

    /// What tells a part's decode whether this `ZoomedPart` still wants it.
    pub(crate) fn wanted(&self) -> PartWanted {
        self.wanted.clone()
    }

    /// The part to ask for now for a view that shows `seen` of an image of `size` at `eighths`
    /// (`next_part`), or `None`.
    pub(crate) fn to_ask(
        &self,
        seen: egui::Rect,
        size: [usize; 2],
        eighths: u32,
        max_side: u32,
    ) -> Option<ImagePart> {
        let decoded = self.decoded.as_ref().map(|(_, _, asked)| *asked);
        let asked = self.asked.map(|(_, asked)| asked);
        next_part(asked, decoded, seen, size, eighths, max_side)
    }
}

/// The part to ask for, for a view that shows `seen` of an image of `size` at `eighths`, when
/// the part `asked` is on its way and `decoded` is the part decoded, or `None` when nothing is to
/// be asked. A part is never asked again when it equals, or lies inside, the part decoded or
/// being decoded for this image; a part that failed stops every part of the file (`follow_part`).
/// So no view, zoom, pan, turn, eighth or texture side makes djpeg run back to back: where the
/// decoded part cannot hold the view, as when the view is wider than a texture allows, the view
/// shows that part and the image under it, and asks nothing more until it moves to another part.
/// Before, a part that did not hold the view was asked for again as soon as it came, for as long
/// as the view stayed.
pub(crate) fn next_part(
    asked: Option<ImagePart>,
    decoded: Option<ImagePart>,
    seen: egui::Rect,
    size: [usize; 2],
    eighths: u32,
    max_side: u32,
) -> Option<ImagePart> {
    if asked.is_some() || decoded.is_some_and(|d| holds(&d, seen, eighths)) {
        return None;
    }
    let ask = part_around(seen, size, eighths, max_side);
    let inside = |d: ImagePart| {
        let ([x, y, w, h], [dx, dy, dw, dh]) = (ask.rect, d.rect);
        d.eighths == ask.eighths && dx <= x && dy <= y && x + w <= dx + dw && y + h <= dy + dh
    };
    (!decoded.is_some_and(inside)).then_some(ask)
}

/// Returns whether the full resolution of an image of `size` does not fit a texture whose sides
/// are at most `max_side`, or one decode (`fits_decode_limit`, three bytes a pixel).
pub(crate) fn is_too_large_for_one_texture(size: [usize; 2], max_side: u32) -> bool {
    let [w, h] = size.map(|side| u32::try_from(side).unwrap_or(u32::MAX));
    w > max_side || h > max_side || !fits_decode_limit(w, h, 3)
}

/// The eighths of its size that an image shown at `scale` (screen pixels for each image pixel) is
/// decoded at: enough for the scale, and never more than the image's own pixels.
pub(crate) fn eighths_for(scale: f32) -> u32 {
    ((scale.min(1.0) * 8.0).ceil() as u32).clamp(1, 8)
}

/// The part of an image of `size` (before the view turns it) that `area` shows, in image pixels,
/// when the image is drawn at `scale` with its centre at `centre`, turned by quarter `turns`
/// and mirrored as the view is. Returns `None` when none of the image is in `area`.
pub(crate) fn visible_part(
    area: egui::Rect,
    centre: egui::Pos2,
    (ppp, scale): (f32, f32),
    size: [usize; 2],
    (turns, mirrored): (u8, bool),
) -> Option<egui::Rect> {
    let unturn = egui::emath::Rot2::from_angle(-f32::from(turns) * std::f32::consts::FRAC_PI_2);
    let in_image = |p: egui::Pos2| {
        let v = unturn * ((p - centre) * ppp / scale);
        let x = if mirrored { -v.x } else { v.x };
        egui::pos2(x + size[0] as f32 / 2.0, v.y + size[1] as f32 / 2.0)
    };
    let image =
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size[0] as f32, size[1] as f32));
    let seen = egui::Rect::from_two_pos(in_image(area.min), in_image(area.max)).intersect(image);
    seen.is_positive().then_some(seen)
}

/// The part to decode for a view that shows `seen` of an image of `size` at `eighths`: `seen`
/// with a quarter of its size more on each side, so that panning reaches its edge only after a
/// quarter of the view, within the image. Decoded, it is no larger than a texture of
/// `max_side`, with room for the block djpeg widens it by on the left.
pub(crate) fn part_around(
    seen: egui::Rect,
    size: [usize; 2],
    eighths: u32,
    max_side: u32,
) -> ImagePart {
    let most = max_side.saturating_sub(64) as f32 * 8.0 / eighths as f32;
    let side = |lo: f32, hi: f32, total: usize| {
        let (centre, half) = ((lo + hi) / 2.0, ((hi - lo) * 0.75).min(most / 2.0));
        let lo = (centre - half).floor().max(0.0) as u32;
        let hi = ((centre + half).ceil() as u32).min(total as u32);
        (lo, hi.saturating_sub(lo).max(1))
    };
    let (x, w) = side(seen.min.x, seen.max.x, size[0]);
    let (y, h) = side(seen.min.y, seen.max.y, size[1]);
    ImagePart {
        rect: [x, y, w, h],
        eighths,
    }
}

/// Returns whether the part `asked` serves a view that shows `seen` at `eighths`. It compares
/// whole pixels, which f32 holds exactly, so a view that reaches the image's far edge, where
/// `seen` ends at the image's side, is held by a part that ends there too. Before, what djpeg
/// covered was compared, rounded in f32 to just short of the side, and the part was asked for
/// again at every frame for as long as the view stayed at the edge.
pub(crate) fn holds(asked: &ImagePart, seen: egui::Rect, eighths: u32) -> bool {
    let [x, y, w, h] = asked.rect.map(|v| v as f32);
    let part = egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h));
    asked.eighths == eighths && part.contains_rect(seen)
}

/// Where the part `covers` (in image pixels) of an image of `size` drawn in `rect` (its place
/// before the view turns it) is drawn, before turning, mirrored as the view is.
pub(crate) fn part_rect(
    rect: egui::Rect,
    size: [usize; 2],
    covers: egui::Rect,
    mirrored: bool,
) -> egui::Rect {
    let k = rect.width() / size[0] as f32;
    let x = match mirrored {
        true => size[0] as f32 - covers.max.x,
        false => covers.min.x,
    };
    egui::Rect::from_min_size(
        rect.min + egui::vec2(x, covers.min.y) * k,
        covers.size() * k,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The part on screen is found in the image's pixels however the view turns, mirrors, zooms
    /// and pans it, so that what djpeg decodes is what the window shows (#369).
    #[test]
    fn the_part_on_screen_is_found_in_the_image() {
        let size = [44100, 13201];
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1000.0, 800.0));
        let centre = area.center();
        let at = |turn, ppp, scale| visible_part(area, centre, (ppp, scale), size, turn).unwrap();
        let middle = |w: f32, h: f32| {
            egui::Rect::from_center_size(egui::pos2(22050.0, 6600.5), egui::vec2(w, h))
        };
        // At 1:1 the view shows its own size of the image's middle, at 2:1 half of it, and on
        // a screen of 2 pixels a point, twice as much.
        assert_eq!(at((0, false), 1.0, 1.0), middle(1000.0, 800.0));
        assert_eq!(at((0, false), 1.0, 2.0), middle(500.0, 400.0));
        assert_eq!(at((0, false), 2.0, 1.0), middle(2000.0, 1600.0));
        // Turned a quarter, the view's width is the image's height.
        let turned = at((1, false), 1.0, 1.0);
        assert!((turned.width() - 800.0).abs() < 0.01 && (turned.height() - 1000.0).abs() < 0.01);
        // Panned 100 points to the left, the view shows 100 pixels further right, and mirrored
        // as far to the left.
        let panned = egui::pos2(centre.x - 100.0, centre.y);
        let shows = |turn| visible_part(area, panned, (1.0, 1.0), size, turn).unwrap();
        assert_eq!(shows((0, false)).center().x, 22150.0);
        assert_eq!(shows((0, true)).center().x, 21950.0);
        // At the image's edge only the image is shown, and off it nothing.
        let edge = egui::pos2(centre.x + 22050.0, centre.y);
        let left = visible_part(area, edge, (1.0, 1.0), size, (0, false)).unwrap();
        assert_eq!((left.min.x, left.max.x), (0.0, 500.0));
        let away = egui::pos2(centre.x + 30000.0, centre.y);
        assert!(visible_part(area, away, (1.0, 1.0), size, (0, false)).is_none());
    }

    /// The part decoded has a margin around the view and stays within the image and a texture,
    /// and only a JPEG too large for one texture or decode is decoded in parts.
    #[test]
    fn the_part_decoded_has_a_margin_and_fits_a_texture() {
        let size = [44100, 13201];
        let seen =
            egui::Rect::from_min_size(egui::pos2(20000.0, 6000.0), egui::vec2(1000.0, 800.0));
        let part = part_around(seen, size, 8, 16384);
        assert_eq!(part.rect, [19750, 5800, 1500, 1200]);
        // At the image's corner, it stops at the image.
        let corner = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1000.0, 800.0));
        assert_eq!(part_around(corner, size, 8, 16384).rect, [0, 0, 1250, 1000]);
        // A view larger than a texture gets a part no larger than a texture.
        let wide = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(40000.0, 800.0));
        assert!(part_around(wide, size, 8, 16384).rect[2] <= 16384 - 64);
        assert_eq!(part_around(wide, size, 2, 16384).rect[2], 44100);
        assert_eq!(
            (eighths_for(4.0), eighths_for(0.3), eighths_for(0.01)),
            (8, 3, 1)
        );
        assert!(is_too_large_for_one_texture(size, 32768));
        assert!(is_too_large_for_one_texture([20000, 5000], 16384));
        assert!(!is_too_large_for_one_texture([8000, 6000], 16384));
    }

    /// Risk: some view, at some texture side, window width, eighth, edge, turn or mirror, asks
    /// for a part at every frame, and djpeg runs back to back for as long as it stays (#369).
    #[test]
    fn every_view_asks_for_its_part_once() {
        let size = [44100, 13201];
        let c = egui::pos2(22050.0, 6600.5);
        let points = [
            c,
            egui::pos2(0.0, c.y),
            egui::pos2(44100.0, c.y),
            egui::pos2(c.x, 0.0),
            egui::pos2(c.x, 13201.0),
            egui::pos2(44100.0, 13201.0),
            egui::pos2(30000.0, 9000.0),
        ];
        for max_side in [4096, 8192, 16384] {
            for width in [1280.0_f32, 1920.0, 3840.0] {
                let area = egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, width * 9.0 / 16.0),
                );
                // The part on its way and the part decoded, carried from view to view.
                let (mut asked, mut decoded) = (None, None);
                let mut arrived = 0;
                for turn in [(0, false), (1, false), (2, true), (3, true)] {
                    let rot = egui::emath::Rot2::from_angle(
                        f32::from(turn.0) * std::f32::consts::FRAC_PI_2,
                    );
                    for eighths in 1..=8 {
                        let high = eighths as f32 / 8.0;
                        for scale in [(high - 0.12).max(0.05), high] {
                            for p in points {
                                // The view's centre that puts `p` in the middle of the window.
                                let v = p - c;
                                let v = egui::vec2(if turn.1 { -v.x } else { v.x }, v.y);
                                let centre = area.center() - rot * v * scale;
                                let seen =
                                    visible_part(area, centre, (1.0, scale), size, turn).unwrap();
                                let e = eighths_for(scale);
                                let mut asks = 0;
                                for _ in 0..4 {
                                    if let Some(ask) =
                                        next_part(asked, decoded, seen, size, e, max_side)
                                    {
                                        asks += 1;
                                        asked = Some(ask);
                                    }
                                    // What was asked arrives before the next frame.
                                    if asked.is_some() {
                                        (decoded, asked) = (asked.take(), None);
                                        arrived += 1;
                                    }
                                }
                                assert!(
                                    asks <= 1,
                                    "{asks} asks at {max_side} {width} {turn:?} {scale} {p:?}"
                                );
                            }
                        }
                    }
                }
                // Views that leave the part decoded still get a new one.
                assert!(arrived > 50, "{arrived} parts at {max_side} {width}");
            }
        }
    }

    /// Risk: the view leaves a part (fitted, another image) and its djpeg is told nothing, so it
    /// runs on (#388): dropping the `ZoomedPart` is what ends every part it asked for.
    #[test]
    fn a_dropped_zoomed_part_wants_its_part_no_longer() {
        let part = super::ZoomedPart::new("/a.jpg".into(), eframe::egui::TextureId::Managed(1));
        let wanted = part.wanted();
        assert!(wanted.is_wanted());
        drop(part);
        assert!(!wanted.is_wanted());
    }
}
