//! The bar at the top: the menus in a row, or behind one button with the toolbar beside it, and the
//! title and the window's buttons when Glimt draws those itself.

use crate::support::lang::tr;
use crate::ui::actions::Action;
use crate::ui::menus::{PaintShown, scroll_menu, spoken, tool_button, with_icon};
use crate::ui::theme;
use eframe::egui;

/// How near the window's edge a press resizes the window, in points.
const EDGE: f32 = 5.0;
/// Of the title, which is also what the window is dragged by.
const LEAST_TITLE: f32 = 40.0;

/// Glimt's own title bar, from one frame to the next.
#[derive(Default)]
pub(crate) struct OwnTitle {
    /// Whether Glimt draws the title, as the desktop was last told. Also true in full screen,
    /// where neither draws one. `None` before the first frame.
    was_drawn: Option<bool>,
    /// The whole row, where the title bar lies.
    bar: Option<egui::Rect>,
    /// A point in the title, from when the desktop took the pointer to move the window until the
    /// next frame lets the title go: the real release never comes.
    given_away: Option<egui::Pos2>,
}

impl crate::App {
    /// As Geeqie's, and the toolbar under it, unless both are in one row.
    pub(crate) fn menu_bar(&mut self, ui: &mut egui::Ui, chosen: &mut Option<Action>) {
        let compact = self.config.compact_menu;
        let bar = egui::Panel::top("menu").show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                if compact && self.config.toolbar {
                    // From the start, so that what comes before the icons is in the row's middle.
                    ui.set_min_height(self.tool_size());
                }
                if !self.config.own_title_bar {
                    self.menus_in_bar(ui, chosen);
                    return;
                }
                // The window's buttons first, so that a narrow window cuts off the others.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    window_buttons(ui, chosen);
                    let whole = ui.available_rect_before_wrap();
                    let mut room = whole;
                    room.max.x -= LEAST_TITLE;
                    let menus = egui::UiBuilder::new()
                        .max_rect(room)
                        .layout(egui::Layout::left_to_right(egui::Align::Center));
                    let menus = ui.scope_builder(menus, |ui| {
                        ui.set_clip_rect(ui.clip_rect().intersect(room));
                        self.menus_in_bar(ui, chosen);
                    });
                    let mut title = whole;
                    title.min.x = menus.response.rect.right().min(room.right());
                    self.title(ui, title);
                });
            });
        });
        self.window.own_title().bar = Some(bar.response.rect);
        self.window.close_menus(ui.ctx(), bar.response.rect);
        if self.config.toolbar && !compact {
            self.toolbar(ui, chosen);
        }
    }

    fn menus_in_bar(&mut self, ui: &mut egui::Ui, chosen: &mut Option<Action>) {
        if !self.config.compact_menu {
            self.menus(ui, chosen);
            return;
        }
        let title = with_icon(ui, theme::icon::MENU, tr("Menu"));
        scroll_menu(ui, title, |ui| self.menus(ui, chosen));
        if self.config.toolbar {
            ui.scope(|ui| {
                self.set_tool_size(ui);
                self.tool_buttons(ui, chosen);
            });
        }
    }

    /// The window is dragged by it, and a double click makes the window as large as the screen or
    /// back.
    fn title(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        // Not focusable, as a key does nothing on it.
        let response = ui.allocate_rect(rect, egui::Sense::CLICK | egui::Sense::DRAG);
        let title = self.title_text();
        response.widget_info(|| spoken(egui::Role::TitleBar, true, &title));
        if response.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
            self.window.own_title().given_away = Some(rect.center());
            ui.ctx().request_repaint();
        }
        if response.double_clicked() {
            toggle_maximized(ui.ctx());
        }
        let font = egui::TextStyle::Button.resolve(ui.style());
        let colour = ui.visuals().text_color();
        let painter = ui.painter_at(rect);
        let text = painter.layout_shown(&title, font, colour);
        // In the middle, or from its start when it is too wide.
        let x = (rect.center().x - text.size().x / 2.0).max(rect.left() + 8.0);
        let y = rect.center().y - text.size().y / 2.0;
        painter.galley(egui::pos2(x, y), text, colour);
    }

    /// Takes the desktop's title bar away while Glimt draws its own. Where the bar is hidden the
    /// desktop's come back, as the window could else not be moved or closed.
    pub(crate) fn draws_own_title(&mut self, ctx: &egui::Context, bare: bool, fullscreen: bool) {
        let own = self.config.own_title_bar && (fullscreen || !bare);
        // The window was opened as the setting says.
        let was_drawn = self.window.own_title().was_drawn.replace(own);
        if was_drawn.unwrap_or(self.config.own_title_bar) != own {
            ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(!own));
            if is_maximized(ctx) {
                // GNOME on Wayland gives the window its size anew only when it is asked to.
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            }
        }
        if own
            && !fullscreen
            && let Some(pointer) = ctx.pointer_hover_pos()
            && let Some((_, cursor)) = resized_at(ctx, pointer)
        {
            ctx.set_cursor_icon(cursor);
        }
    }

    /// Before a frame: what the desktop takes over goes to no widget. A press it takes is never
    /// released as far as egui knows, so a widget that had it would be dragged on.
    pub(crate) fn give_presses_to_desktop(
        &mut self,
        ctx: &egui::Context,
        input: &mut egui::RawInput,
    ) {
        if input.viewport_id != egui::ViewportId::ROOT {
            return;
        }
        if let Some(pos) = self.window.own_title().given_away.take() {
            let released = egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            };
            input.events.insert(0, released);
            input.events.insert(1, egui::Event::PointerGone);
        }
        let is_fullscreen = ctx.input(|i| i.viewport().fullscreen).unwrap_or(false);
        if self.window.own_title().was_drawn != Some(true) || is_fullscreen {
            return;
        }
        // A dialog's backdrop covers the title too, and a click there would close the dialog.
        let bar = (self.window.own_title().bar).filter(|_| self.modal_open());
        input.events.retain(|event| {
            let egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                ..
            } = event
            else {
                return true;
            };
            let command = match resized_at(ctx, *pos) {
                Some((direction, _)) => egui::ViewportCommand::BeginResize(direction),
                None if bar.is_some_and(|bar| bar.contains(*pos)) => {
                    egui::ViewportCommand::StartDrag
                }
                None => return true,
            };
            ctx.send_viewport_cmd(command);
            false
        });
    }
}

fn window_buttons(ui: &mut egui::Ui, chosen: &mut Option<Action>) {
    use theme::icon::{CLOSE, MINIMIZE, RESTORE, SQUARE};
    let close = Action::CloseWindow;
    if tool_button(ui, CLOSE, &close.label(), &close.label(), false) {
        *chosen = Some(close);
    }
    let (icon, name) = match is_maximized(ui.ctx()) {
        true => (RESTORE, tr("Restore")),
        false => (SQUARE, tr("Maximize")),
    };
    if tool_button(ui, icon, &name, &name, false) {
        toggle_maximized(ui.ctx());
    }
    let name = tr("Minimize");
    if tool_button(ui, MINIMIZE, &name, &name, false) {
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
    }
}

fn is_maximized(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().maximized).unwrap_or(false)
}

fn toggle_maximized(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!is_maximized(ctx)));
}

/// A window without the desktop's frame has no edge of its own to drag.
fn resized_at(
    ctx: &egui::Context,
    at: egui::Pos2,
) -> Option<(egui::ResizeDirection, egui::CursorIcon)> {
    (!is_maximized(ctx)).then(|| edge_at(ctx.viewport_rect(), at))?
}

fn edge_at(
    window: egui::Rect,
    at: egui::Pos2,
) -> Option<(egui::ResizeDirection, egui::CursorIcon)> {
    use egui::{CursorIcon as C, ResizeDirection as D};
    let (west, east) = (at.x < window.left() + EDGE, at.x > window.right() - EDGE);
    let (north, south) = (at.y < window.top() + EDGE, at.y > window.bottom() - EDGE);
    Some(match (north, south, west, east) {
        (true, _, true, _) => (D::NorthWest, C::ResizeNorthWest),
        (true, _, _, true) => (D::NorthEast, C::ResizeNorthEast),
        (_, true, true, _) => (D::SouthWest, C::ResizeSouthWest),
        (_, true, _, true) => (D::SouthEast, C::ResizeSouthEast),
        (true, ..) => (D::North, C::ResizeNorth),
        (_, true, ..) => (D::South, C::ResizeSouth),
        (_, _, true, _) => (D::West, C::ResizeWest),
        (_, _, _, true) => (D::East, C::ResizeEast),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{EDGE, edge_at};
    use crate::support::test_support::{
        app_on, click_at, middle_of, save_images, temp_dir, texts_drawn,
    };
    use crate::ui::actions::Action;
    use crate::ui::theme::icon::{CLOSE, MENU, MINIMIZE, SQUARE};
    use eframe::egui::{self, ResizeDirection, ViewportCommand, pos2, vec2};

    #[test]
    fn one_button_holds_all_menus_in_the_toolbars_row() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png"]);
        let (mut app, ctx) = app_on(&dir);
        app.config.compact_menu = true;
        for icons in [0, 2] {
            app.config.toolbar_icons = icons;
            let mut draw = |events| {
                texts_drawn(&ctx, events, |ui| {
                    app.menu_bar(ui, &mut None);
                })
            };
            draw(vec![]);
            let bar = draw(vec![]);
            assert!(!bar.iter().any(|(t, _)| t == "File"), "{bar:?}");
            let button = middle_of(&bar, MENU);
            let tool = middle_of(&bar, "1:1");
            assert!((button.y - tool.y).abs() < 4.0, "{button} {tool}");
            draw(click_at(button));
            let open = draw(vec![]);
            for menu in ["File", "Go", "Select", "Edit", "View", "Window", "Help"] {
                middle_of(&open, menu);
            }
            draw(click_at(button));
        }
    }

    /// As wide as a phone, where the menus and tools take more than there is.
    #[test]
    fn a_narrow_window_keeps_its_own_buttons() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png"]);
        let (mut app, ctx) = app_on(&dir);
        app.config.own_title_bar = true;
        for compact in [false, true] {
            app.config.compact_menu = compact;
            let mut narrow = |events| {
                let mut chosen = None;
                let texts = texts_drawn(&ctx, events, |ui| {
                    let window = egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(360.0, 600.0));
                    let inside = egui::UiBuilder::new().max_rect(window);
                    ui.scope_builder(inside, |ui| app.menu_bar(ui, &mut chosen));
                });
                (texts, chosen)
            };
            narrow(vec![]);
            let (texts, _) = narrow(vec![]);
            for icon in [CLOSE, SQUARE, MINIMIZE] {
                let at = middle_of(&texts, icon);
                assert!(at.x < 360.0, "{icon:?} at {at}, compact {compact}");
            }
            // And a part of the title, to move the window by.
            let title = middle_of(&texts, MINIMIZE) - vec2(30.0, 0.0);
            assert!(
                texts
                    .iter()
                    .any(|(t, r)| t.ends_with("Glimt") && r.left() < title.x)
            );
            let (_, chosen) = narrow(click_at(middle_of(&texts, CLOSE)));
            assert_eq!(chosen, Some(Action::CloseWindow));
        }
    }

    #[test]
    fn the_desktops_title_bar_is_back_where_the_bar_is_hidden() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png"]);
        let (mut app, ctx) = app_on(&dir);
        let mut told = |own, bare, fullscreen| {
            app.config.own_title_bar = own;
            let out = ctx.run_ui(Default::default(), |ui| {
                app.draws_own_title(ui.ctx(), bare, fullscreen)
            });
            let commands = &out.viewport_output[&egui::ViewportId::ROOT].commands;
            let decorations = commands.iter().filter_map(|c| match c {
                ViewportCommand::Decorations(on) => Some(*on),
                _ => None,
            });
            decorations.collect::<Vec<_>>()
        };
        assert_eq!(told(false, false, false), []);
        assert_eq!(told(true, false, false), [false]);
        assert_eq!(told(true, false, false), [], "told once");
        assert_eq!(told(true, true, true), [], "full screen");
        assert_eq!(told(true, true, false), [true], "the file list hidden");
        assert_eq!(told(true, false, false), [false]);
        assert_eq!(told(false, false, false), [true]);
    }

    /// Returns what the desktop was asked, after a frame as eframe draws it.
    fn frame(
        app: &mut crate::App,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        mut content: impl FnMut(&mut egui::Ui),
    ) -> Vec<ViewportCommand> {
        let mut input = egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(
                pos2(0.0, 0.0),
                vec2(900.0, 600.0),
            )),
            ..Default::default()
        };
        app.give_presses_to_desktop(ctx, &mut input);
        let out = ctx.run_ui(input, |ui| {
            app.draws_own_title(ui.ctx(), false, false);
            app.menu_bar(ui, &mut None);
            content(ui);
        });
        let commands = &out.viewport_output[&egui::ViewportId::ROOT].commands;
        let asked = |c: &&ViewportCommand| {
            matches!(
                c,
                ViewportCommand::StartDrag | ViewportCommand::BeginResize(_)
            )
        };
        commands.iter().filter(asked).cloned().collect()
    }

    #[test]
    fn the_window_is_moved_each_time_its_title_is_dragged() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png"]);
        let (mut app, ctx) = app_on(&dir);
        app.config.own_title_bar = true;
        let title = pos2(650.0, 12.0);
        frame(&mut app, &ctx, vec![], |_| {});
        for _ in 0..2 {
            let mut asked = Vec::new();
            let [moved, pressed, _] = <[_; 3]>::try_from(click_at(title)).unwrap();
            let further = egui::Event::PointerMoved(title + vec2(20.0, 9.0));
            for event in [moved, pressed, further, egui::Event::PointerGone] {
                asked.extend(frame(&mut app, &ctx, vec![event], |_| {}));
            }
            assert_eq!(asked, [ViewportCommand::StartDrag]);
            frame(&mut app, &ctx, vec![], |_| {});
            assert!(!ctx.input(|i| i.pointer.any_down()), "still held");
        }
    }

    #[test]
    fn a_press_at_the_edge_reaches_no_widget() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png"]);
        let (mut app, ctx) = app_on(&dir);
        app.config.own_title_bar = true;
        let mut was_pressed = false;
        let mut draw = |app: &mut crate::App, events| {
            frame(app, &ctx, events, |ui| {
                let whole = ui.max_rect();
                let row = ui.interact(
                    whole,
                    ui.scope_id().with("row"),
                    egui::Sense::click_and_drag(),
                );
                was_pressed |= row.is_pointer_button_down_on() || row.dragged() || row.clicked();
            })
        };
        draw(&mut app, vec![]);
        draw(&mut app, vec![]);
        let [moved, pressed, _] = <[_; 3]>::try_from(click_at(pos2(898.0, 300.0))).unwrap();
        draw(&mut app, vec![moved]);
        let asked = draw(&mut app, vec![pressed]);
        let east = ViewportCommand::BeginResize(ResizeDirection::East);
        assert_eq!(asked, [east]);
        let back = egui::Event::PointerMoved(pos2(400.0, 300.0));
        draw(&mut app, vec![egui::Event::PointerGone]);
        draw(&mut app, vec![back]);
        assert!(!was_pressed);
    }

    #[test]
    fn a_window_opened_with_its_bar_hidden_has_the_desktops() {
        let dir = temp_dir();
        save_images(&dir, 4, &["a.png"]);
        let (mut app, ctx) = app_on(&dir);
        app.config.own_title_bar = true;
        let out = ctx.run_ui(Default::default(), |ui| {
            app.draws_own_title(ui.ctx(), true, false)
        });
        let commands = &out.viewport_output[&egui::ViewportId::ROOT].commands;
        assert!(commands.contains(&ViewportCommand::Decorations(true)));
    }

    #[test]
    fn each_edge_resizes_its_own_way() {
        let window = egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0));
        let at = |x, y| edge_at(window, pos2(x, y)).map(|(direction, _)| direction);
        assert_eq!(at(1.0, 1.0), Some(ResizeDirection::NorthWest));
        assert_eq!(at(200.0, 1.0), Some(ResizeDirection::North));
        assert_eq!(at(399.0, 150.0), Some(ResizeDirection::East));
        assert_eq!(at(1.0, 299.0), Some(ResizeDirection::SouthWest));
        assert_eq!(at(EDGE, EDGE), None);
    }
}
