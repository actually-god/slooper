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
    disabled_reason: fn(&App) -> Option<&'static str>,
    run: fn(&mut App),
}

const PAINT_NOTES: &str = "paint_notes";

const ACTIONS: &[Action] = &[
    Action {
        id: "split",
        label: "Split",
        help: "Split the selected clip(s) at the playhead. The two halves keep playing seamlessly.",
        default_visible: true,
        paint: paint_split,
        shortcut: |app| app.short_keys[MidiAction::idx(MidiAction::SplitSelection)].map(key_display),
        disabled_reason: |_| None,
        run: App::split_selection,
    },
    Action {
        id: "select_all_clips",
        label: "Select all clips",
        help: "Replace the selection with every placed clip on every arranger track.",
        default_visible: false,
        paint: paint_select_all,
        shortcut: |app| Some(app.short_keys[MidiAction::idx(MidiAction::SelectAllClips)]
            .map_or_else(|| "Ctrl+A".into(), |key| format!("Ctrl+A / {}", key_display(key)))),
        disabled_reason: |app| app.arr.tracks.iter().take(app.n_tracks)
            .all(|t| t.lanes.iter().all(|l| l.clips.is_empty()))
            .then_some("No clips to select on the arranger. Use Tools to hide or show this icon."),
        run: App::select_all_clips,
    },
    Action {
        id: "duplicate",
        label: "Duplicate",
        help: "Duplicate the selected clips at the playhead on the target track.",
        default_visible: false,
        paint: paint_duplicate,
        shortcut: |_| Some("Ctrl+D".into()),
        disabled_reason: |app| app.sel_clips.is_empty().then_some("Select clips first."),
        run: App::duplicate_selection,
    },
    Action {
        id: PAINT_NOTES,
        label: "Paint notes",
        help: "Toggle Paint notes for the active piano roll. Drag along a row to paint. Shift+drag still works with the mode off.",
        default_visible: false,
        paint: paint_pencil,
        shortcut: |_| None,
        disabled_reason: |app| roll_paint_state(app).is_none().then_some("Open or expand the piano roll to paint notes."),
        run: toggle_paint_notes,
    },
];

fn paint_duplicate(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    let at = |x, y| pos2(c.x + x, c.y + y);
    // The rear sheet peeks out above and to the left of the front sheet.
    let rear = [at(-5.0, 2.0), at(-5.0, -5.0), at(2.0, -5.0), at(2.0, -2.0)];
    let front = [at(-2.0, -2.0), at(5.0, -2.0), at(5.0, 5.0), at(-2.0, 5.0), at(-2.0, -2.0)];
    for edge in rear.windows(2).chain(front.windows(2)) {
        p.line_segment([edge[0], edge[1]], stroke);
    }
    p.line_segment([rear[0], at(-2.0, 2.0)], stroke);
}

fn paint_pencil(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    let at = |x, y| pos2(c.x + x, c.y + y);
    let outline = [at(-5.0, 5.0), at(-4.0, 1.0), at(2.5, -5.5), at(5.5, -2.5), at(-1.0, 4.0), at(-5.0, 5.0)];
    for edge in outline.windows(2) {
        p.line_segment([edge[0], edge[1]], stroke);
    }
    p.line_segment([at(0.5, -3.5), at(3.5, -0.5)], stroke);
}

fn roll_paint_state(app: &App) -> Option<bool> {
    app.piano_roll.as_ref()?.toolbar_paint
}

fn toggle_paint_notes(app: &mut App) {
    if let Some(on) = app.piano_roll.as_mut().and_then(|roll| roll.toolbar_paint.as_mut()) {
        *on = !*on;
        app.status = if *on { "Paint notes on: drag in the piano roll" } else { "Paint notes off" }.into();
    }
}

/// Keep only overrides for registry IDs that differ from the action default:
/// unknown IDs (removed/future tools) are ignored, and the stored map stays sparse.
pub(super) fn sanitize(
    raw: &std::collections::BTreeMap<String, bool>,
) -> std::collections::BTreeMap<String, bool> {
    ACTIONS
        .iter()
        .filter_map(|a| raw.get(a.id).filter(|&&v| v != a.default_visible).map(|&v| (a.id.to_owned(), v)))
        .collect()
}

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

fn paint_select_all(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    // Marquee corners enclose both clip marks. All strokes use the kit tone.
    for x in [-1.0, 1.0] {
        for y in [-1.0, 1.0] {
            let corner = c + egui::vec2(x * 6.0, y * 5.0);
            p.line_segment([corner, c + egui::vec2(x * 2.5, y * 5.0)], stroke);
            p.line_segment([corner, c + egui::vec2(x * 6.0, y * 2.0)], stroke);
        }
    }
    p.line_segment([c + egui::vec2(-3.5, -1.5), c + egui::vec2(1.5, -1.5)], stroke);
    p.line_segment([c + egui::vec2(-1.5, 1.5), c + egui::vec2(3.5, 1.5)], stroke);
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
        let disabled_reason = (action.disabled_reason)(app);
        let hover = |ui: &mut Ui| {
            let shortcut = key.as_ref().map_or_else(String::new, |key| format!(" (key: {key})"));
            let help = disabled_reason.unwrap_or(action.help);
            ui.label(format!("{}{shortcut}\n{help}\nRight-click to choose visible tools.", action.label));
        };
        let selected = (action.id == PAINT_NOTES).then(|| roll_paint_state(app).unwrap_or(false));
        let response = ui.add_enabled_ui(disabled_reason.is_none(), |ui| {
            crate::kit::square_icon_button(ui, action.label, selected, hover, action.paint)
        }).inner;
        response.ctx.accesskit_node_builder(response.id, |node| {
            if let Some(key) = &key {
                node.set_keyboard_shortcut(key.as_str());
            }
            if let Some(reason) = disabled_reason {
                node.set_description(reason);
            }
        });
        // Disabled icons cannot run commands, but must still offer the picker.
        right_clicked |= response.secondary_clicked() || (!response.enabled()
            && response.contains_pointer()
            && ui.input(|i| i.pointer.button_clicked(egui::PointerButton::Secondary)));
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
                    let disarmed = !visible && action.id == PAINT_NOTES && roll_paint_state(app) == Some(true);
                    if disarmed {
                        toggle_paint_notes(app);
                    }
                    let visibility = if visible { "shown" } else if disarmed { "hidden (mode off)" } else { "hidden" };
                    app.status = format!("Toolbar: {} {visibility}", action.label);
                    app.save_config();
                }
            }
        });
}
