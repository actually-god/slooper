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
    unavailable: fn(&App) -> Option<&'static str>,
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
        unavailable: |_| None,
        run: App::split_selection,
    },
    Action {
        id: "paste",
        label: "Paste",
        help: "Paste the copied clips at the playhead on the target track, keeping their relative offsets.",
        default_visible: false,
        paint: paint_paste,
        shortcut: |app| Some(app.short_keys[MidiAction::idx(MidiAction::PasteClips)]
            .map_or_else(|| "Ctrl+V".into(), |key| format!("Ctrl+V / {}", key_display(key)))),
        unavailable: |app| app.clipboard.as_ref().is_none_or(|cb| cb.items.is_empty())
            .then_some("Paste: clipboard is empty. Select and copy clips first."),
        run: App::clipboard_paste,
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

fn paint_paste(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    let at = |x, y| c + egui::vec2(x, y);
    // Clipboard outline with a top clip and two lines on the page.
    p.line(vec![at(-2.5, -4.5), at(-5.0, -4.5), at(-5.0, 6.0),
        at(5.0, 6.0), at(5.0, -4.5), at(2.5, -4.5)], stroke);
    p.line(vec![at(-2.5, -3.0), at(-2.5, -6.0), at(2.5, -6.0),
        at(2.5, -3.0), at(-2.5, -3.0)], stroke);
    for y in [0.0, 2.5] {
        p.line_segment([at(-2.5, y), at(2.5, y)], stroke);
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
        let hover = |ui: &mut Ui| {
            let shortcut = key.as_ref().map_or_else(String::new, |key| format!(" (key: {key})"));
            ui.label(format!("{}{shortcut}\n{}\nRight-click to choose visible tools.", action.label, action.help));
        };
        let unavailable = (action.unavailable)(app);
        let response = crate::kit::square_icon_button(ui, action.label, unavailable.is_none(), hover, action.paint);
        let response = if let Some(reason) = unavailable {
            response.on_disabled_hover_text(reason)
        } else {
            response
        };
        response.ctx.accesskit_node_builder(response.id, |node| {
            if let Some(key) = &key {
                node.set_keyboard_shortcut(key.as_str());
            }
            if let Some(reason) = unavailable {
                node.set_description(reason);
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
