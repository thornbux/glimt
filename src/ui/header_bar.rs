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

impl crate::App {
    /// As Geeqie's, and the toolbar under it, unless both are in one row.
    pub(crate) fn menu_bar(&mut self, ui: &mut egui::Ui, chosen: &mut Option<Action>) {
        let compact = self.config.compact_menu;
        let bar = egui::Panel::top("menu").show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                if !self.config.own_title_bar {
                    self.menus_in_bar(ui, chosen);
                    return;
                }
                // The window's buttons first, so that a narrow window cuts off the others.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    window_buttons(ui, chosen);
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let whole = ui.max_rect();
                        ui.set_clip_rect(ui.clip_rect().intersect(whole));
                        self.menus_in_bar(ui, chosen);
                        self.title(ui);
                    });
                });
            });
        });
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
            self.tool_buttons(ui, chosen);
        }
    }

    /// In what is left of the bar. The window is dragged by it, and a double click makes the window
    /// as large as the screen or back.
    fn title(&self, ui: &mut egui::Ui) {
        let left = ui.available_size();
        if left.x < LEAST_TITLE {
            return;
        }
        let (rect, response) = ui.allocate_exact_size(left, egui::Sense::click_and_drag());
        let title = self.title_text();
        response.widget_info(|| spoken(egui::Role::TitleBar, true, &title));
        if response.drag_started() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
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
        if self.window.set_own_title(own) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(!own));
        }
        if own && !fullscreen {
            resize_at_edges(ctx);
        }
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
fn resize_at_edges(ctx: &egui::Context) {
    if is_maximized(ctx) {
        return;
    }
    let Some(pointer) = ctx.pointer_hover_pos() else {
        return;
    };
    let Some((direction, cursor)) = edge_at(ctx.viewport_rect(), pointer) else {
        return;
    };
    ctx.set_cursor_icon(cursor);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(direction));
    }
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
