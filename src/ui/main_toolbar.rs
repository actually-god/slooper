//! Optional action shortcuts in the arranger header. The checklist changes
//! visibility only; command behavior lives with the original App handlers.

use super::{key_display, App, MidiAction};
use egui::{pos2, Painter, Popup, PopupCloseBehavior, Rect, SetOpenCommand, Stroke, Ui};

struct Action {
    // Stable preference key, independent of label, order, and key binding.
    id: &'static str,
    label: &'static str,
    help: &'static str,
    default_visible: bool,
    paint: fn(&Painter, Rect, Stroke),
    shortcut: fn(&App) -> Option<String>,
    /// Eligibility, the same gate the original command has. A disabled icon
    /// stays visible (hidden and unavailable are distinct states).
    enabled: fn(&App) -> bool,
    disabled_help: &'static str,
    what: Kind,
}

enum Kind {
    /// One click runs the existing handler.
    Run(fn(&mut App)),
    /// One click opens the existing palette; its pick runs the handler.
    Palette(fn(&mut Ui) -> Option<Option<u8>>, fn(&mut App, Option<u8>)),
}

const ACTIONS: &[Action] = &[
    Action {
        id: "split",
        label: "Split",
        help: "Split the selected clip(s) at the playhead. The two halves keep playing seamlessly.",
        default_visible: true,
        paint: paint_split,
        shortcut: |app| app.short_keys[MidiAction::idx(MidiAction::SplitSelection)].map(key_display),
        enabled: |_| true,
        disabled_help: "",
        what: Kind::Run(App::split_selection),
    },
    Action {
        id: "clip_color",
        label: "Clip color",
        help: "Paint the selected clip(s) a palette color, or pick Track / default to clear it. Same palette as right-click > Color.",
        default_visible: true,
        paint: paint_clip_color,
        shortcut: |_| None,
        enabled: |app| !app.sel_clips.is_empty(),
        disabled_help: "Select one or more clips first.",
        what: Kind::Palette(super::clip_color_items, App::color_selection),
    },
];

impl Action {
    fn visible(&self, app: &App) -> bool {
        app.main_toolbar_visibility.get(self.id).copied().unwrap_or(self.default_visible)
    }
}

fn paint_split(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    for dx in [-1.0, 1.0] {
        let inner = c.x + dx * 2.5;
        let outer = c.x + dx * 6.5;
        for y in [c.y - 3.5, c.y + 3.5] {
            p.line_segment([pos2(inner, y), pos2(outer, y)], stroke);
        }
        p.line_segment([pos2(outer, c.y - 3.5), pos2(outer, c.y + 3.5)], stroke);
    }
    p.line_segment([pos2(c.x, c.y - 5.5), pos2(c.x, c.y + 5.5)], stroke);
}

// A 2x2 swatch grid: the palette's own shape, drawn as vector outlines.
fn paint_clip_color(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let m = pos2(c.x + dx * 3.0, c.y + dy * 3.0);
        p.rect_stroke(
            Rect::from_center_size(m, egui::vec2(4.0, 4.0)),
            0.0, stroke, egui::StrokeKind::Inside,
        );
    }
}

#[test]
fn v1101_toolbar_action_ids_are_unique() {
    let mut ids = std::collections::HashSet::new();
    for action in ACTIONS {
        assert!(!action.id.is_empty() && ids.insert(action.id), "invalid or duplicate toolbar ID: {}", action.id);
    }
}

/// Draw into a wrapping row, after the grid controls when there is room.
/// The one popup always anchors to Tools, even when its opener hides itself.
pub(super) fn action_strip(ui: &mut Ui, app: &mut App) {
    let tools = ui.add(egui::Button::new("Tools").wrap_mode(egui::TextWrapMode::Extend)).on_hover_text(
        "Choose which arranger action icons to show. You can also right-click a tool icon.",
    );
    let mut right_clicked = tools.secondary_clicked();
    for action in ACTIONS {
        if !action.visible(app) {
            continue;
        }
        let key = (action.shortcut)(app);
        let enabled = (action.enabled)(app);
        let hover = |ui: &mut Ui| {
            let shortcut = key.as_ref().map_or_else(String::new, |key| format!(" (key: {key})"));
            let why = if enabled { String::new() } else { format!("\n{}", action.disabled_help) };
            ui.label(format!("{}{shortcut}\n{}{why}\nRight-click to choose visible tools.", action.label, action.help));
        };
        let response = crate::kit::square_icon_button(ui, action.label, enabled, hover, action.paint);
        response.ctx.accesskit_node_builder(response.id, |node| {
            if let Some(key) = &key {
                node.set_keyboard_shortcut(key.as_str());
            }
        });
        right_clicked |= response.secondary_clicked();
        match &action.what {
            Kind::Run(run) => {
                if response.clicked() {
                    run(app);
                }
            }
            Kind::Palette(items, apply) => {
                let mut pick = None;
                Popup::menu(&response)
                    .id(egui::Id::new(("main_toolbar_palette", action.id)))
                    .show(|ui| pick = items(ui));
                if let Some(col) = pick {
                    apply(app, col);
                }
            }
        }
    }

    let open = if right_clicked {
        Some(SetOpenCommand::Bool(true))
    } else {
        tools.clicked().then_some(SetOpenCommand::Toggle)
    };
    Popup::menu(&tools)
        .id(egui::Id::new("main_toolbar_tool_picker"))
        .open_memory(open)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            for action in ACTIONS {
                let mut visible = action.visible(app);
                if ui.checkbox(&mut visible, action.label)
                    .on_hover_text("Show or hide this toolbar icon. Does not run the action.")
                    .changed()
                {
                    if visible == action.default_visible {
                        app.main_toolbar_visibility.remove(action.id);
                    } else {
                        app.main_toolbar_visibility.insert(action.id.to_owned(), visible);
                    }
                    app.status = format!("Toolbar: {} {}", action.label, if visible { "shown" } else { "hidden" });
                }
            }
        });
}
