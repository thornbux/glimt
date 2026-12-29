//! The buttons over the image: Previous and Next at its sides, and the zoom at the bottom in full
//! screen, shown while the pointer moves and for a moment after a tap (`image_buttons`).

use crate::support::test_hooks::noted;
use crate::ui::actions::Action;
use crate::ui::menus::{PaintShown, ShownTip, tip_of};
use eframe::egui;

/// In seconds, as long as the pointer stays in full screen.
const SHOWN_FOR: f32 = 2.0;
/// Of a button.
pub(crate) const SIZE: f32 = 48.0;
const MARGIN: f32 = 16.0;

/// Between the middles of two of the zoom's buttons.
const STEP: f32 = SIZE + 8.0;

impl crate::App {
    /// Draws the buttons while the pointer moves in `area` or is on one of them, and returns the
    /// action of the one clicked. The zoom's lie `zoom_above_bottom`, above a film strip that is
    /// shown. An end of the list has no button that way, but its place still takes the click:
    /// the second of two quick clicks can come after the first reached the end, and would turn full
    /// screen on as a double click. A tap has no pointer once the finger is off, so it shows them
    /// for as long as a movement does, and the next tap presses one. The zoom's lie over
    /// the card of a `notice`, and are left out when it reaches higher than a film
    /// strip would.
    pub(super) fn image_buttons(
        &self,
        ui: &egui::Ui,
        area: egui::Rect,
        zoom_above_bottom: Option<f32>,
        notice: Option<egui::Rect>,
    ) -> Option<Action> {
        let is_shown = self.config.image_buttons
            && !self.window.is_kiosk()
            && !self.viewing.is_cropping()
            && !self.dialog_open()
            && !self.list.files().is_empty()
            && area.width() >= 6.0 * SIZE
            && area.height() >= 4.0 * SIZE;
        let pointer = ui.ctx().pointer_hover_pos();
        let since_tap = since_tap(ui, area);
        // False where a window or a menu lies over the image.
        let is_over = pointer.is_some() && ui.rect_contains_pointer(area);
        if !is_shown || !(is_over || pointer.is_none() && since_tap < SHOWN_FOR) {
            return None;
        }
        let mut buttons = Vec::new();
        for (action, delta, x) in [
            (Action::Previous, -1, area.left() + MARGIN + SIZE / 2.0),
            (Action::Next, 1, area.right() - MARGIN - SIZE / 2.0),
        ] {
            let leads_on = self
                .step(delta, false)
                .is_some_and(|to| to != self.list.shown());
            let is_drawn = leads_on || self.slideshow.is_running();
            buttons.push((action, egui::pos2(x, area.center().y), is_drawn));
        }
        if let Some(above) = zoom_above_bottom {
            let zooms = [
                Action::ZoomOut,
                Action::Zoom1To1,
                Action::ZoomFit,
                Action::ZoomIn,
            ];
            let above = match notice {
                Some(card) if card.intersects(zoom_row(area, above)) => area.bottom() - card.top(),
                _ => above,
            };
            let row = zoom_row(area, above);
            let first = row.left() + SIZE / 2.0;
            if above <= self.filmstrip_height() {
                for (n, action) in zooms.into_iter().enumerate() {
                    buttons.push((
                        action,
                        egui::pos2(first + n as f32 * STEP, row.center().y),
                        true,
                    ));
                }
            }
        }
        let place = |at| egui::Rect::from_center_size(at, egui::Vec2::splat(SIZE));
        let pointed_at = pointer
            .and_then(|pointer| (buttons.iter()).find(|&&(_, at, _)| place(at).contains(pointer)));
        let is_on_drawn = pointed_at.is_some_and(|&(_, _, is_drawn)| is_drawn);
        let since_moved = match pointer {
            Some(_) => ui.input(|i| i.pointer.time_since_last_movement()),
            None => since_tap,
        };
        let left = SHOWN_FOR - since_moved;
        // A click is no movement, so a place without a button takes it also at rest (#442).
        let are_shown = left > 0.0 || is_on_drawn;
        if !are_shown && pointed_at.is_none() {
            return None;
        }
        if left > 0.0 && !is_on_drawn {
            let left = std::time::Duration::from_secs_f32(left);
            ui.ctx().request_repaint_after(left);
        }
        let mut clicked = None;
        for (action, at, is_drawn) in buttons {
            let is_drawn = is_drawn && are_shown;
            let focus = match is_drawn {
                true => egui::Sense::FOCUSABLE,
                false => egui::Sense::empty(),
            };
            let id = ui
                .scope_id()
                .with(("image button", action.label().as_str()));
            let button = ui.interact(place(at), id, egui::Sense::CLICK | focus);
            let label = action.label();
            button.widget_info(|| crate::ui::menus::spoken(egui::Role::Button, is_drawn, &label));
            if !is_drawn {
                continue;
            }
            let shade = if button.hovered() { 210 } else { 150 };
            let p = ui.painter();
            p.circle_filled(at, SIZE / 2.0, egui::Color32::from_black_alpha(shade));
            // A thin edge shows the button on black too.
            let edge = egui::Stroke::new(1.0, egui::Color32::from_white_alpha(70));
            p.circle_stroke(at, SIZE / 2.0, edge);
            let icon = crate::support::format::ShownText::untranslated(match action {
                Action::Zoom1To1 => "1:1",
                _ => action.icon(),
            });
            let font = egui::FontId::proportional(match action {
                Action::Zoom1To1 => 17.0,
                _ => 24.0,
            });
            p.show_text(
                at,
                egui::Align2::CENTER_CENTER,
                icon,
                font,
                egui::Color32::WHITE,
            );
            let button = button.tip(tip_of(ui.ctx(), action));
            if noted(&button, &label).clicked() {
                clicked = Some(action);
            }
        }
        clicked
    }
}

/// Of the zoom's four buttons in `area`, `above` its bottom.
pub(crate) fn zoom_row(area: egui::Rect, above: f32) -> egui::Rect {
    let middle = egui::pos2(area.center().x, area.bottom() - above - MARGIN - SIZE / 2.0);
    egui::Rect::from_center_size(middle, egui::vec2(3.0 * STEP + SIZE, SIZE))
}

/// The seconds since a finger was on the image in `area`, not on a window or a menu over it.
fn since_tap(ui: &egui::Ui, area: egui::Rect) -> f32 {
    let id = egui::Id::unique("last tap on the image");
    let (now, taps) = ui.input(|i| {
        let taps = i.events.iter().filter_map(|e| match e {
            egui::Event::Touch { pos, .. } => Some(*pos),
            _ => None,
        });
        (i.time, taps.collect::<Vec<_>>())
    });
    let is_on_image =
        |&at: &egui::Pos2| area.contains(at) && ui.ctx().layer_id_at(at) == Some(ui.layer_id());
    if taps.iter().any(is_on_image) {
        ui.data_mut(|d| d.insert_temp(id, now));
    }
    ui.data(|d| d.get_temp::<f64>(id))
        .map_or(f32::INFINITY, |last| (now - last) as f32)
}

#[cfg(test)]
mod tests {
    use crate::support::format::ShownText;
    use crate::support::test_support::{app_on, click_at, temp_dir, wait_until};
    use crate::ui::actions::Action;
    use eframe::egui::{
        Event, Pos2, RawInput, Rect, Shape, TouchDeviceId, TouchId, TouchPhase, Vec2,
        ViewportCommand, ViewportId, pos2, vec2,
    };

    /// The buttons show while the pointer moves and stay under one that is on them, and two quick
    /// clicks do not turn full screen on.
    #[test]
    fn buttons_show_while_the_pointer_moves() {
        let dir = temp_dir();
        for name in ["a.png", "b.png", "c.png"] {
            image::RgbImage::new(40, 30).save(dir.join(name)).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        wait_until(&mut app, &ctx, |a| !a.working());
        // Returns the buttons drawn at `time`, and whether the frame toggled full screen.
        let draw = |app: &mut crate::App, time: f64, fullscreen: bool, events: Vec<Event>| {
            let input = RawInput {
                events,
                time: Some(time),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                ..Default::default()
            };
            let out = ctx.run_ui(input, |ui| app.image_area(&ctx, ui, fullscreen, true));
            let is_drawn = |action: &Action| {
                (out.shapes.iter())
                    .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == action.icon()))
            };
            let all = [Action::Previous, Action::Next, Action::ZoomIn];
            let commands = &out.viewport_output[&ViewportId::ROOT].commands;
            let toggled = (commands.iter()).any(|c| matches!(c, ViewportCommand::Fullscreen(_)));
            (all.map(|action| is_drawn(&action)), toggled)
        };
        let moved = |x, y| vec![Event::PointerMoved(pos2(x, y))];
        let next = pos2(800.0 - 40.0, 300.0);
        assert_eq!(draw(&mut app, 1.0, false, vec![]).0, [false; 3]);
        let _ = draw(&mut app, 2.0, false, moved(300.0, 200.0));
        assert_eq!(draw(&mut app, 2.1, false, vec![]).0, [false, true, false]);
        assert_eq!(draw(&mut app, 4.1, false, vec![]).0, [false; 3]);
        // On a button they stay.
        let _ = draw(&mut app, 5.0, false, moved(next.x, next.y));
        assert_eq!(draw(&mut app, 60.0, false, vec![]).0, [false, true, false]);
        app.zoom_by(4.0);
        let mut toggled = false;
        for k in 0..2 {
            toggled |= draw(&mut app, 61.0 + 0.1 * f64::from(k), false, click_at(next)).1;
        }
        assert_eq!(app.list.shown(), 2);
        assert!(!toggled, "full screen by two clicks on a button");
        assert_eq!(draw(&mut app, 61.3, false, vec![]).0, [true, false, false]);

        // The first click reaches the last image, which has no button there for the second.
        app.show_file(&ctx, 1);
        let _ = draw(&mut app, 65.0, false, vec![]);
        let clicks = [click_at(next), vec![], click_at(next), vec![]];
        for (k, events) in clicks.into_iter().enumerate() {
            toggled |= draw(&mut app, 65.1 + 0.05 * k as f64, false, events).1;
        }
        assert_eq!(app.list.shown(), 2);
        assert!(
            !toggled,
            "full screen by a click that reached the end and one more"
        );

        // Left at rest there, Previous goes too.
        assert_eq!(draw(&mut app, 65.3, false, vec![]).0, [true, false, false]);
        assert_eq!(draw(&mut app, 69.0, false, vec![]).0, [false; 3]);

        let _ = draw(&mut app, 70.0, true, moved(300.0, 200.0));
        assert_eq!(draw(&mut app, 70.1, true, vec![]).0, [true, false, true]);
        // A notice of one line leaves the zoom its place, and one that would cover it does not.
        app.notice.give_error("one line");
        assert_eq!(draw(&mut app, 70.2, true, vec![]).0, [true, false, true]);
        app.notice.give_error(ShownText::from(
            "many\nlines\nin\nan\nerror\nthat\nis\ntold\nto\nthe\nuser",
        ));
        assert_eq!(draw(&mut app, 70.3, true, vec![]).0, [true, false, false]);
        app.notice.clear();
        app.config.image_buttons = false;
        assert_eq!(draw(&mut app, 70.4, true, vec![]).0, [false; 3]);
    }

    /// On a phone held sideways the row lay in the middle of the image, above the place of a film
    /// strip that was not shown. The strip must not come on the way to a button, nor go on the way
    /// from it up to one, as the button would move away from the pointer.
    #[test]
    fn the_zoom_lies_at_the_bottom_until_the_film_strip_shows() {
        let dir = temp_dir();
        for name in ["a.png", "b.png", "c.png"] {
            image::RgbImage::new(40, 30).save(dir.join(name)).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        app.config.thumbnail_size = 2;
        wait_until(&mut app, &ctx, |a| !a.working());
        let mut time = 1.0;
        // Moves the pointer and returns the height of Zoom In, and whether the strip is drawn.
        let mut point_at = |app: &mut crate::App, screen: Vec2, at: Pos2| {
            let mut shapes = Vec::new();
            // A pointer is over what the frame before drew.
            for _ in 0..3 {
                time += 0.1;
                let input = RawInput {
                    events: vec![Event::PointerMoved(at)],
                    time: Some(time),
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, screen)),
                    ..Default::default()
                };
                shapes = ctx
                    .run_ui(input, |ui| app.image_area(&ctx, ui, true, true))
                    .shapes;
            }
            let icon = Action::ZoomIn.icon();
            let zoom = shapes.iter().find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == icon => Some(t.visual_bounding_rect()),
                _ => None,
            });
            let height = zoom.unwrap().center().y;
            (height.round(), app.filmstrip_shown_height() > 0.0)
        };
        let (low, high) = (378.0 - 40.0, 378.0 - 168.0 - 40.0);
        let is_at =
            |(y, strip): (f32, bool), want: f32| (y - want).abs() < 4.0 && strip == (want == high);
        let screen = vec2(819.0, 378.0);
        let middle = screen.x / 2.0;
        // Straight down to the buttons.
        for y in [100.0, 250.0, 300.0, low, 377.0 - 14.0] {
            let got = point_at(&mut app, screen, pos2(middle, y));
            assert!(is_at(got, low), "{got:?} with the pointer at {y}");
        }
        // On a slanted way from Next to Zoom In.
        let got = point_at(&mut app, screen, pos2(middle + 130.0, 318.0));
        assert!(is_at(got, low), "{got:?} on a slanted way");
        // Beside them, then along the strip and up to the buttons over it, and away.
        for (x, y, want) in [
            (100.0, 360.0, high),
            (middle, 340.0, high),
            (middle, 220.0, high),
            (middle, high, high),
            (middle, 100.0, low),
        ] {
            let got = point_at(&mut app, screen, pos2(x, y));
            assert!(is_at(got, want), "{got:?} with the pointer at {x}, {y}");
        }
        // On an upright phone there is room beside the buttons to bring the strip.
        let upright = vec2(378.0, 819.0);
        assert!(!point_at(&mut app, upright, pos2(189.0, 400.0)).1);
        assert!(point_at(&mut app, upright, pos2(50.0, 819.0 - 40.0)).1);
    }

    /// Risk: on a touch screen the buttons go with the finger, and no tap can press one (#441).
    #[test]
    fn a_tap_shows_the_buttons_and_the_next_one_presses() {
        let dir = temp_dir();
        for name in ["a.png", "b.png"] {
            image::RgbImage::new(40, 30).save(dir.join(name)).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        wait_until(&mut app, &ctx, |a| !a.working());
        // Returns whether Next is drawn.
        let draw = |app: &mut crate::App, time: f64, events: Vec<Event>| {
            let input = RawInput {
                events,
                time: Some(time),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                ..Default::default()
            };
            let out = ctx.run_ui(input, |ui| app.image_area(&ctx, ui, false, true));
            let icon = Action::Next.icon();
            (out.shapes.iter())
                .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == icon))
        };
        // As egui-winit gives a finger put down, and then lifted.
        let finger = |phase, pos| Event::Touch {
            device_id: TouchDeviceId(1),
            id: TouchId(1),
            phase,
            pos,
            force: None,
        };
        let tap = |app: &mut crate::App, time: f64, at: Pos2| {
            let [moved, pressed, released] = click_at(at).try_into().unwrap();
            let down = vec![finger(TouchPhase::Start, at), moved, pressed];
            let up = vec![finger(TouchPhase::End, at), released, Event::PointerGone];
            let _ = draw(app, time, down);
            let _ = draw(app, time + 0.05, up);
        };
        let next = pos2(800.0 - 40.0, 300.0);
        assert!(!draw(&mut app, 1.0, vec![]));
        tap(&mut app, 2.0, next);
        assert_eq!(
            app.list.shown(),
            0,
            "the first tap pressed a button not seen"
        );
        assert!(draw(&mut app, 3.0, vec![]));
        tap(&mut app, 3.5, next);
        assert_eq!(app.list.shown(), 1);
        assert!(!draw(&mut app, 6.0, vec![]));
    }
}
