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
    // Visibility is a user preference; availability is the live command state.
    available: fn(&App) -> bool,
    unavailable: &'static str,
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
        available: |_| true,
        unavailable: "",
        paint: paint_split,
        shortcut: |app| app.short_keys[MidiAction::idx(MidiAction::SplitSelection)].map(key_display),
        run: App::split_selection,
    },
    Action {
        id: "cut",
        label: "Cut",
        help: "Copy the selected clip(s) to the clip clipboard, then remove them from the arrangement. Rack audio files stay; Ctrl+Z restores them.",
        default_visible: false,
        available: |app| !app.sel_clips.is_empty(),
        unavailable: "Select clips to cut first.",
        paint: paint_cut,
        shortcut: |_| Some("Ctrl+X".into()),
        run: App::clipboard_cut,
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

fn paint_cut(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    p.line_segment([pos2(c.x - 4.5, c.y - 6.0), pos2(c.x + 2.0, c.y + 2.0)], stroke);
    p.line_segment([pos2(c.x + 4.5, c.y - 6.0), pos2(c.x - 2.0, c.y + 2.0)], stroke);
    for dx in [-3.0, 3.0] {
        p.circle_stroke(pos2(c.x + dx, c.y + 5.0), 2.0, stroke);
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
        let available = (action.available)(app);
        let hover = |ui: &mut Ui| {
            let shortcut = key.as_ref().map_or_else(String::new, |key| format!(" (key: {key})"));
            let why = if available { String::new() } else { format!("\n{}", action.unavailable) };
            ui.label(format!("{}{shortcut}\n{}{why}\nRight-click to choose visible tools.", action.label, action.help));
        };
        let response = crate::kit::square_icon_button_enabled(ui, action.label, available, hover, action.paint);
        response.ctx.accesskit_node_builder(response.id, |node| {
            if let Some(key) = &key {
                node.set_keyboard_shortcut(key.as_str());
            }
        });
        right_clicked |= response.secondary_clicked();
        if available && response.clicked() {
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
