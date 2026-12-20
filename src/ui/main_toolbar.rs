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
    run: fn(&mut App),
}

const ACTIONS: &[Action] = &[
    Action {
        id: "split",
        label: "Split",
        help: "Split the selected clip(s) at the playhead. The two halves keep playing seamlessly.",
        default_visible: true,
        paint: paint_split,
        shortcut: |app| app.short_keys[MidiAction::idx(MidiAction::SplitSelection)].map(key_display),
        run: App::split_selection,
    },
    Action {
        id: "copy",
        label: "Copy",
        help: "Copy the selected clip(s) as a group; with no clip selected, copies the selected rack asset. Paste puts it at the playhead.",
        default_visible: true,
        paint: paint_copy,
        // Ctrl+C is the always-live route; an extra bound key is appended.
        shortcut: |app| {
            Some(match app.short_keys[MidiAction::idx(MidiAction::CopyClips)] {
                Some(k) => format!("Ctrl+C / {}", key_display(k)),
                None => "Ctrl+C".to_owned(),
            })
        },
        run: App::clipboard_copy,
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

/// Two overlapping outlined squares (the front one offset down-right).
fn paint_copy(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    let back = Rect::from_min_max(pos2(c.x - 6.0, c.y - 6.0), pos2(c.x + 2.0, c.y + 2.0));
    let front = Rect::from_min_max(pos2(c.x - 2.0, c.y - 2.0), pos2(c.x + 6.0, c.y + 6.0));
    p.rect_stroke(back, 0.0, stroke, egui::StrokeKind::Inside);
    p.rect_stroke(front, 0.0, stroke, egui::StrokeKind::Inside);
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
        let hover = |ui: &mut Ui| {
            let shortcut = key.as_ref().map_or_else(String::new, |key| format!(" (key: {key})"));
            ui.label(format!("{}{shortcut}\n{}\nRight-click to choose visible tools.", action.label, action.help));
        };
        let response = crate::kit::square_icon_button(ui, action.label, hover, action.paint);
        response.ctx.accesskit_node_builder(response.id, |node| {
            if let Some(key) = &key {
                node.set_keyboard_shortcut(key.as_str());
            }
        });
        right_clicked |= response.secondary_clicked();
        if response.clicked() {
            (action.run)(app);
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
