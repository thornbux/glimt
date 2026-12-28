//! A blurred, dark copy of the image behind it, in place of the background colour (the setting
//! `blurred_background`). The copy is some 64 pixels wide, made beside the histogram in the
//! decode worker, and the graphics card stretches it.

use crate::viewer::view::paint_turned;
use eframe::egui;

/// The longest side of the copy, in pixels.
const LONGEST: usize = 64;
/// How bright the copy is drawn, of 255: a quarter, so that the image stands out from it.
const BRIGHTNESS: u8 = 64;

/// The copy of an image drawn behind it, the image's size and how the view turns it.
#[derive(Clone)]
struct Backdrop {
    texture: egui::TextureHandle,
    size: [usize; 2],
    turn: (u8, bool),
}

impl Backdrop {
    /// Draws it over the whole of `area`, cut at the sides, as opaque as `opacity`.
    fn paint(&self, ui: &egui::Ui, area: egui::Rect, opacity: f32) {
        let size = egui::vec2(self.size[0] as f32, self.size[1] as f32);
        let turned = if self.turn.0 % 2 == 1 {
            size.yx()
        } else {
            size
        };
        let scale = (area.width() / turned.x).max(area.height() / turned.y);
        let rect = egui::Rect::from_center_size(area.center(), size * scale);
        let tint = egui::Color32::from_gray(BRIGHTNESS).gamma_multiply(opacity);
        paint_turned(ui, &self.texture, rect, self.turn, tint);
    }
}

/// The copy drawn now, and the one before it, which a slideshow fades from.
#[derive(Default)]
pub(crate) struct Backdrops {
    now: Option<Backdrop>,
    before: Option<Backdrop>,
}

impl Backdrops {
    /// Makes `now` the copy drawn. Another image's copy becomes the one before.
    fn show(&mut self, now: Backdrop) {
        let is_another = |b: &Backdrop| b.texture.id() != now.texture.id();
        if self.now.as_ref().is_none_or(is_another) {
            self.before = self.now.take();
        }
        self.now = Some(now);
    }

    /// Draws the copy over `area`, `fade` of the way (0 to 1) from the one before.
    fn paint(&self, ui: &egui::Ui, area: egui::Rect, fade: Option<f32>) {
        if let (Some(_), Some(before)) = (fade, &self.before) {
            before.paint(ui, area, 1.0);
        }
        if let Some(now) = &self.now {
            now.paint(ui, area, fade.unwrap_or(1.0));
        }
    }
}

impl crate::App {
    /// Draws the blurred copy of the shown image over `area`, before the image is drawn, or
    /// leaves the background colour with the setting off, and for an image that is transparent,
    /// which the copy would shine through. While the shown image is decoded the copy before
    /// stays, as the image does.
    pub(super) fn paint_blurred_background(&mut self, ui: &mut egui::Ui, area: egui::Rect) {
        let shown = self.list.shown();
        let loaded = self.list.loaded_images().get(&shown);
        let has_none = self.list.files().is_empty()
            || self.list.decode_errors().contains_key(&shown)
            || loaded.is_some_and(|l| l.has_transparency());
        if !self.config.blurred_background || has_none {
            *self.decoding.backdrops() = Backdrops::default();
            return;
        }
        let image = loaded.map(|l| l.texture.id());
        if let Some(l) = loaded {
            self.decoding.backdrops().show(Backdrop {
                texture: l.blurred.clone(),
                size: l.original_size,
                turn: self.viewing.turn(),
            });
        }
        let fade = image.and_then(|id| self.fading(ui.ctx(), 0, id));
        let clip = ui.clip_rect();
        ui.set_clip_rect(area.intersect(clip));
        let backdrops = self.decoding.backdrops();
        backdrops.paint(ui, area, fade.map(|f| f.0));
        ui.set_clip_rect(clip);
    }
}

/// Returns a small, blurred copy of `img`. It looks at no more than 8×8 pixels for each of its
/// own, so a large image takes no longer than a small one.
pub(crate) fn small_blurred(img: &egui::ColorImage) -> egui::ColorImage {
    let [w, h] = img.resolution();
    let longest = w.max(h).max(1);
    let small = [w, h].map(|side| (side * LONGEST / longest).clamp(1, side.max(1)));
    let mean = |pixels: &mut dyn Iterator<Item = egui::Color32>| {
        let (mut sum, mut n) = ([0u32; 4], 0);
        for p in pixels {
            for (s, v) in sum.iter_mut().zip(p.to_array()) {
                *s += u32::from(v);
            }
            n += 1;
        }
        let [r, g, b, a] = sum.map(|s| (s / n.max(1)) as u8);
        egui::Color32::from_rgba_premultiplied(r, g, b, a)
    };
    // The pixels of `side` looked at for the copy's pixel `k` of `of`.
    let looked_at = |k: usize, of: usize, side: usize| {
        let (from, to) = (k * side / of, (k + 1) * side / of);
        (from..to).step_by((to - from).div_ceil(8).max(1))
    };
    let [sw, sh] = small;
    let at = |x: usize, y: usize| {
        let row = looked_at(y, sh, h);
        mean(&mut row.flat_map(|y| looked_at(x, sw, w).map(move |x| img.pixels()[y * w + x])))
    };
    let mut pixels: Vec<_> = (0..sh)
        .flat_map(|y| (0..sw).map(move |x| (x, y)))
        .map(|(x, y)| {
            if w * h == 0 {
                egui::Color32::BLACK
            } else {
                at(x, y)
            }
        })
        .collect();
    // Three means over five pixels each way are near a Gaussian blur.
    for _ in 0..3 {
        let near = |k: usize, side: usize| k.saturating_sub(2)..(k + 3).min(side);
        let before = pixels.clone();
        for (k, p) in pixels.iter_mut().enumerate() {
            *p = mean(&mut near(k % sw, sw).map(|x| before[k / sw * sw + x]));
        }
        let before = pixels.clone();
        for (k, p) in pixels.iter_mut().enumerate() {
            *p = mean(&mut near(k / sw, sh).map(|y| before[y * sw + k % sw]));
        }
    }
    egui::ColorImage::new(small, pixels)
}

#[cfg(test)]
mod tests {
    use crate::support::test_support::{app_on, run_background_until, temp_dir};
    use eframe::egui::{Color32, ColorImage, RawInput, Rect, Shape, TextureId, pos2, vec2};

    /// The copy is small, keeps the image's shape and its colours in their places, and an image
    /// of one pixel, or a line, has one too.
    #[test]
    fn the_copy_is_small_and_keeps_the_colours_in_place() {
        let half = |x: usize| if x < 600 { Color32::RED } else { Color32::BLUE };
        let img = ColorImage::new(
            [1200, 600],
            (0..1200 * 600).map(|k| half(k % 1200)).collect(),
        );
        let copy = super::small_blurred(&img);
        assert_eq!(copy.resolution(), [64, 32]);
        assert_eq!(
            (copy[(0, 0)], copy[(63, 31)]),
            (Color32::RED, Color32::BLUE)
        );
        let [r, _, b, a] = copy[(32, 16)].to_array();
        assert!(r > 60 && b > 60 && a == 255, "no blur: {r} {b} {a}");
        for size in [[1, 1], [5000, 1], [1, 5000], [3, 2]] {
            let line = ColorImage::new(size, vec![Color32::RED; size[0] * size[1]]);
            let copy = super::small_blurred(&line);
            assert!(copy.pixels().iter().all(|p| *p == Color32::RED), "{size:?}");
        }
    }

    /// With the setting on, the copy covers the area behind the one image shown, and none is
    /// drawn with it off, behind a transparent image, or with several panes.
    #[test]
    fn the_copy_covers_the_area_of_one_opaque_image() {
        let dir = temp_dir();
        image::RgbImage::new(20, 60)
            .save(dir.join("a.png"))
            .unwrap();
        image::RgbaImage::new(20, 60)
            .save(dir.join("b.png"))
            .unwrap();
        let (mut app, ctx) = app_on(&dir);
        assert!(run_background_until(&mut app, &ctx, |a| !a.working()));
        let area = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
        // Where the copy of the shown image is drawn.
        let drawn = |app: &mut crate::App| {
            let input = RawInput {
                screen_rect: Some(area),
                ..Default::default()
            };
            let copy: TextureId = app.list.loaded_images()[&app.list.shown()].blurred.id();
            let out = ctx.run_ui(input, |ui| app.image_area(&ctx, ui, false, true));
            (out.shapes.iter()).find_map(|s| match &s.shape {
                Shape::Rect(r) if s.shape.texture_id() == copy => Some(r.rect),
                Shape::Mesh(m) if m.texture_id == copy => Some(m.calc_bounds()),
                _ => None,
            })
        };
        assert_eq!(drawn(&mut app), None, "off by default");
        app.config.blurred_background = true;
        // It is no larger than it takes to cover the area, also when it is turned.
        for (turns, shorter_side) in [(0, 800.0), (1, 600.0)] {
            let at = drawn(&mut app).unwrap();
            assert!(at.expand(0.1).contains_rect(area), "{turns} turns: {at}");
            let side = at.size().min_elem();
            assert!((side - shorter_side).abs() < 0.1, "{turns} turns: {at}");
            app.turn(crate::ui::actions::Action::RotateCw);
        }
        app.config.layout = "2x1".into();
        assert_eq!(drawn(&mut app), None, "several panes");
        app.config.layout = "1".into();
        app.show_file(&ctx, 1);
        assert!(run_background_until(&mut app, &ctx, |a| !a.working()));
        assert_eq!(drawn(&mut app), None, "a transparent image");
    }
}
