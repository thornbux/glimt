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
    /// Makes `now` the copy drawn, `None` for an image that has none. Another image's copy
    /// becomes the one before.
    fn show(&mut self, now: Option<Backdrop>) {
        let id = |b: &Option<Backdrop>| b.as_ref().map(|b| b.texture.id());
        if id(&self.now) != id(&now) {
            self.before = self.now.take();
        }
        self.now = now;
    }

    /// Draws the copy over `area`, `fade` of the way (0 to 1) from the one before.
    fn paint(&self, ui: &egui::Ui, area: egui::Rect, fade: Option<f32>) {
        if let (Some(t), Some(before)) = (fade, &self.before) {
            // With no copy to cover it, the one before goes as its image does (`paint_shown`).
            let opacity = if self.now.is_some() {
                1.0
            } else {
                1.0 - t.powi(4)
            };
            before.paint(ui, area, opacity);
        }
        if let Some(now) = &self.now {
            now.paint(ui, area, fade.unwrap_or(1.0));
        }
    }
}

impl crate::App {
    /// Draws the blurred copy of the shown image over `area`, before the image is drawn. The
    /// background colour stays with the setting off, with `several` images on screen, and for
    /// an image that is transparent, which the copy would shine through. While the shown image
    /// is decoded the copy before stays, as long as something stands in for the image, its
    /// thumbnail or the image before (`placeholder`).
    pub(super) fn paint_blurred_background(
        &mut self,
        ui: &mut egui::Ui,
        area: egui::Rect,
        several: bool,
    ) {
        let shown = self.list.shown();
        let loaded = self.list.loaded_images().get(&shown);
        let has_none = several
            || self.list.files().is_empty()
            || self.list.decode_errors().contains_key(&shown)
            || (loaded.is_none() && self.placeholder().is_none());
        if !self.config.blurred_background || has_none {
            *self.decoding.backdrops() = Backdrops::default();
            return;
        }
        let image = loaded.map(|l| l.texture.id());
        if let Some(l) = loaded {
            let copy = (!l.has_transparency()).then(|| Backdrop {
                texture: l.blurred.clone(),
                size: l.original_size,
                turn: self.viewing.turn(),
            });
            self.decoding.backdrops().show(copy);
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
    use eframe::egui::{self, Color32, ColorImage, RawInput, Rect, Shape, TextureId, pos2};

    const AREA: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(800.0, 600.0));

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

    /// The rectangle of texture `id` in what `add` draws in 800×600 points, and its opacity.
    fn drawn(
        ctx: &egui::Context,
        id: TextureId,
        mut add: impl FnMut(&mut egui::Ui),
    ) -> Option<(Rect, u8)> {
        let input = RawInput {
            screen_rect: Some(AREA),
            ..Default::default()
        };
        let out = ctx.run_ui(input, |ui| add(ui));
        out.shapes.iter().find_map(|s| match &s.shape {
            Shape::Rect(r) if s.shape.texture_id() == id => Some((r.rect, r.fill.a())),
            Shape::Mesh(m) if m.texture_id == id => {
                Some((m.calc_bounds(), m.vertices[0].color.a()))
            }
            _ => None,
        })
    }

    /// With the setting on, the copy covers the area behind the one image shown, and stays
    /// until another image is decoded. None is drawn with the setting off, with several panes,
    /// behind a transparent image, or behind a video that has no frame yet.
    #[test]
    fn the_copy_covers_the_area_of_one_opaque_image() {
        let dir = temp_dir();
        for name in ["a.png", "c.png", "d.png", "e.png", "f.png"] {
            image::RgbImage::new(20, 60).save(dir.join(name)).unwrap();
        }
        image::RgbaImage::new(20, 60)
            .save(dir.join("b.png"))
            .unwrap();
        std::fs::write(dir.join("g.mp4"), "").unwrap();
        let (mut app, ctx) = app_on(&dir);
        assert!(run_background_until(&mut app, &ctx, |a| !a.working()));
        let copy_of = |app: &crate::App, k: usize| app.list.loaded_images()[&k].blurred.id();
        let drawn = |app: &mut crate::App, id| {
            drawn(&ctx, id, |ui| app.image_area(&ctx, ui, false, true)).map(|d| d.0)
        };
        let first = copy_of(&app, 0);
        assert_eq!(drawn(&mut app, first), None, "off by default");
        app.config.blurred_background = true;
        // It is no larger than it takes to cover the area, also when it is turned.
        for (turns, shorter_side) in [(0, 800.0), (1, 600.0)] {
            let at = drawn(&mut app, first).unwrap();
            assert!(at.expand(0.1).contains_rect(AREA), "{turns} turns: {at}");
            let side = at.size().min_elem();
            assert!((side - shorter_side).abs() < 0.1, "{turns} turns: {at}");
            app.turn(crate::ui::actions::Action::RotateCw);
        }
        app.config.layout = "2x1".into();
        assert_eq!(drawn(&mut app, first), None, "several panes");
        app.config.layout = "1".into();
        assert!(drawn(&mut app, first).is_some());
        app.show_file(&ctx, 5);
        assert!(!app.list.loaded_images().contains_key(&5));
        assert!(drawn(&mut app, first).is_some(), "gone during a decode");
        #[cfg(feature = "video")]
        {
            app.show_file(&ctx, 6);
            assert_eq!(drawn(&mut app, first), None, "behind a video");
        }
        app.show_file(&ctx, 1);
        assert!(run_background_until(&mut app, &ctx, |a| !a.working()));
        let transparent = copy_of(&app, 1);
        assert_eq!(drawn(&mut app, transparent), None, "a transparent image");
    }

    /// In a fade the new copy comes over the one before, which goes by itself when the new
    /// image has none.
    #[test]
    fn a_fade_goes_from_the_copy_before() {
        let ctx = egui::Context::default();
        let copy = |name: &str| super::Backdrop {
            texture: ctx.load_texture(name, ColorImage::example(), Default::default()),
            size: [4, 3],
            turn: (0, false),
        };
        let (old, new) = (copy("old"), copy("new"));
        let (old_id, new_id) = (old.texture.id(), new.texture.id());
        for (now, fade, seen) in [
            (Some(new), Some(0.5), [Some(255), Some(128)]),
            (None, Some(0.5), [Some(239), None]),
            (None, None, [None, None]),
        ] {
            let mut b = super::Backdrops::default();
            b.show(Some(old.clone()));
            b.show(now);
            let opacity = |id| drawn(&ctx, id, |ui| b.paint(ui, AREA, fade)).map(|d| d.1);
            assert_eq!([opacity(old_id), opacity(new_id)], seen, "{fade:?}");
        }
    }
}
