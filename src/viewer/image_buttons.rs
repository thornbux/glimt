//! The buttons over the image: Previous and Next at its sides, and the zoom at the bottom in full
//! screen, shown while the pointer moves (the setting `image_buttons`).

use crate::support::test_hooks::noted;
use crate::ui::actions::Action;
use crate::ui::menus::{PaintShown, ShownTip, tip_of};
use eframe::egui;

/// How long the buttons stay once the pointer is still, as long as the pointer does in full screen.
const SHOWN_FOR: f32 = 2.0;
/// The width and height of a button.
const SIZE: f32 = 48.0;
/// The room between a button and the edge of the image area.
const MARGIN: f32 = 16.0;

impl crate::App {
    /// Draws the buttons over the image area `area` while the pointer moves in it or is on one of
    /// them, and returns the action of the one clicked. The zoom's lie `above_bottom` over the
    /// bottom, which leaves the film strip its place, and only in full screen, as the toolbar has
    /// them in the window. An end of the list has no button that way, but its place still takes the
    /// click: the second of two quick clicks can come after the first reached the end, and would
    /// then turn full screen on, as a double click on the image does.
    pub(super) fn image_buttons(
        &self,
        ui: &egui::Ui,
        area: egui::Rect,
        zoom_above_bottom: Option<f32>,
    ) -> Option<Action> {
        let is_shown = self.config.image_buttons
            && !self.window.is_kiosk()
            && !self.viewing.is_cropping()
            && !self.dialog_open()
            && !self.list.files().is_empty()
            && area.width() >= 6.0 * SIZE
            && area.height() >= 4.0 * SIZE;
        let pointer = ui.ctx().pointer_hover_pos()?;
        // False where a window or a menu lies over the image.
        if !is_shown || !ui.rect_contains_pointer(area) {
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
            let y = area.bottom() - above - MARGIN - SIZE / 2.0;
            let step = SIZE + 8.0;
            let first = area.center().x - 1.5 * step;
            for (n, action) in zooms.into_iter().enumerate() {
                buttons.push((action, egui::pos2(first + n as f32 * step, y), true));
            }
        }
        let place = |at| egui::Rect::from_center_size(at, egui::Vec2::splat(SIZE));
        let pointed_at = (buttons.iter()).find(|&&(_, at, _)| place(at).contains(pointer));
        let is_on_drawn = pointed_at.is_some_and(|&(_, _, is_drawn)| is_drawn);
        let left = SHOWN_FOR - ui.input(|i| i.pointer.time_since_last_movement());
        // A pointer at rest on a place without a button lets the others go, but the place still
        // takes the click, as a click is no movement (#442).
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
            // Tab goes only to what is drawn.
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

#[cfg(test)]
mod tests {
    use crate::support::test_support::{app_on, click_at, run_background_until, temp_dir};
    use crate::ui::actions::Action;
    use eframe::egui::{
        Event, Pos2, RawInput, Rect, Shape, ViewportCommand, ViewportId, pos2, vec2,
    };

    /// The buttons show while the pointer moves over the image and stay under a pointer that is on
    /// one, the zoom's in full screen alone. The ends of the list lack one, a click changes the
    /// image, also a zoomed one, and two quick clicks do not turn full screen on.
    #[test]
    fn buttons_show_while_the_pointer_moves() {
        let dir = temp_dir();
        for name in ["a.png", "b.png", "c.png"] {
            image::RgbImage::new(40, 30).save(dir.join(name)).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        assert!(run_background_until(&mut app, &ctx, |a| !a.working()));
        // Draws a frame at `time`. Returns the buttons in it, and whether it toggled full screen.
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
        // At the first image there is none before it.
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
        app.config.image_buttons = false;
        assert_eq!(draw(&mut app, 70.2, true, vec![]).0, [false; 3]);
    }
}
