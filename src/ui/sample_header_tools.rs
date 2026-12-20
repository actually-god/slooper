//! v1105 (card t_f5effa73): the configurable "sample" tool group in the
//! selected-clip header strip (`clip_props_strip`). A registry of sample-editor
//! controls with STABLE ids; the user right-clicks the group to show/hide
//! each one. Membership is pure visibility (the checklist never edits a
//! value); every tool draws through the SAME renderer the editor window
//! uses and commits through `App::se_commit`, so header and editor are one
//! state (`App.sample_edits`, keyed by the asset path).

use super::App;
use crate::sample_edit::SampleEdit;
use egui::{Popup, PopupCloseBehavior, Response, SetOpenCommand, Ui};

pub(super) struct Tool {
    /// Stable preference key, independent of label and order.
    pub id: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    /// Width to reserve before drawing a composite control. A single widget
    /// can report its own width to the wrapping row (`None`).
    width: Option<f32>,
    draw: ToolDraw,
}

// Reset is an action, not a changed widget value. It needs the same
// explicit reset commit (and status echo) as the editor button.
enum ToolDraw {
    Edit(fn(&mut Ui, &mut SampleEdit) -> Response),
    Reset,
}

const RESET_LABEL: &str = "Reset sample";
const RESET_HELP: &str = "Discard this sample's edits and restore its original sound \u{b7} the source file and clip gain/fades stay unchanged";

pub(super) const TOOLS: &[Tool] = &[
    Tool {
        id: "reverse",
        label: "Reverse",
        help: "Play the sample backwards",
        width: None,
        draw: ToolDraw::Edit(reverse_toggle),
    },
    Tool {
        id: "reset",
        label: RESET_LABEL,
        help: RESET_HELP,
        width: None,
        draw: ToolDraw::Reset,
    },
];

#[cfg(test)]
pub(super) fn wrap_test_tools(ctx: &egui::Context) -> &'static [Tool] {
    use egui::Id;
    fn fixture(ui: &mut Ui, label: &str, value: &str) -> Response {
        ui.horizontal(|ui| {
            ui.add(egui::Button::new(label).wrap_mode(egui::TextWrapMode::Extend))
                | ui.add(egui::Button::new(value).wrap_mode(egui::TextWrapMode::Extend))
        }).inner
    }
    // Composite controls model the upcoming value/picker pairs. Tool ids
    // are intentionally not in lexical order.
    const FIXTURE_W: f32 = 2.25 * crate::kit::CLIP_SLIDER_W;
    let tools: &'static [Tool] = &[
        Tool { id: "wrap-z", label: "Fixture sample control one", help: "Fixture value one", width: Some(FIXTURE_W), draw: ToolDraw::Edit(|ui, _| fixture(ui, "Fixture sample control one", "Fixture value one")) },
        Tool { id: "wrap-y", label: "Fixture sample control two", help: "Fixture value two", width: Some(FIXTURE_W), draw: ToolDraw::Edit(|ui, _| fixture(ui, "Fixture sample control two", "Fixture value two")) },
        Tool { id: "wrap-x", label: "Fixture sample control three", help: "Fixture value three", width: Some(FIXTURE_W), draw: ToolDraw::Edit(|ui, _| fixture(ui, "Fixture sample control three", "Fixture value three")) },
        Tool { id: "wrap-w", label: "Fixture sample control four", help: "Fixture value four", width: Some(FIXTURE_W), draw: ToolDraw::Edit(|ui, _| fixture(ui, "Fixture sample control four", "Fixture value four")) },
    ];
    ctx.data_mut(|d| d.insert_temp(Id::new("sample-header-wrap-fixture"), tools));
    tools
}

fn tools(ui: &Ui) -> impl Iterator<Item = &'static Tool> {
    #[cfg(test)]
    if let Some(extra) = ui.ctx().data(|d| d.get_temp::<&'static [Tool]>(egui::Id::new("sample-header-wrap-fixture"))) {
        return TOOLS.iter().chain(extra);
    }
    let _ = ui;
    TOOLS.iter().chain(&[])
}

/// THE reverse control: the sample editor window and the header tool both
/// call this (shared renderer, law 6).
pub(super) fn reverse_toggle(ui: &mut Ui, ed: &mut SampleEdit) -> Response {
    ui.checkbox(&mut ed.reverse, "reverse")
        .on_hover_text("play the sample backwards")
}

/// The same reset affordance in the editor and the header. The header gets
/// a distinct label because it also has a clip-properties reset button.
pub(super) fn reset_button(ui: &mut Ui, label: &str) -> Response {
    ui.button(label).on_hover_text(RESET_HELP)
}

/// Config ids -> the live set: unknown/duplicate ids drop (an id from a
/// newer build or a hand edit never errors); `[]` stays empty.
pub(super) fn load_ids(ids: &[String]) -> std::collections::BTreeSet<String> {
    ids.iter()
        .filter(|i| TOOLS.iter().any(|t| t.id == i.as_str()))
        .cloned()
        .collect()
}

pub(super) fn is_enabled(app: &App, id: &str) -> bool {
    app.sample_header_tools.contains(id)
}

/// The enabled tools, drawn against the asset's committed edit record; a
/// change commits through `se_commit` (the editor's own path). Returns
/// true when any tool was right-clicked (opens the checklist).
pub(super) fn draw_enabled(ui: &mut Ui, app: &mut App, key: &str, fence: egui::Rect) -> bool {
    let mut right = false;
    for tool in tools(ui) {
        if !is_enabled(app, tool.id) {
            continue;
        }
        let r = match tool.draw {
            ToolDraw::Edit(draw) => {
                let mut ed = app.sample_edits.get(key).cloned().unwrap_or_default();
                // A composite renderer may open its own horizontal UI. Reserve its
                // cell before calling it, so its children move to the next row as
                // a unit rather than growing the strip past the dock edge.
                let r = if let Some(width) = tool.width {
                    let size = egui::vec2(width.min(fence.width()), crate::kit::CLIP_ROW_H);
                    ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        draw(ui, &mut ed)
                    }).inner
                } else {
                    draw(ui, &mut ed)
                };
                if r.changed() {
                    app.se_commit(key, ed, false);
                }
                r
            }
            ToolDraw::Reset => {
                let r = reset_button(ui, tool.label);
                if r.clicked() {
                    app.se_commit(key, SampleEdit::default(), true);
                }
                r
            }
        };
        right |= r.secondary_clicked();
    }
    right
}

/// The right-click checklist. Anchored on the group's caption (always
/// present, so it opens with zero tools enabled); `right_clicked` is any
/// group member's secondary click this frame.
pub(super) fn picker(app: &mut App, anchor: &Response, right_clicked: bool) {
    let open = right_clicked.then_some(SetOpenCommand::Bool(true));
    Popup::menu(anchor)
        .id(egui::Id::new("sample_header_tool_picker"))
        .open_memory(open)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            crate::kit::caption(ui, "sample tools", false);
            for tool in TOOLS {
                let mut on = is_enabled(app, tool.id);
                if ui
                    .checkbox(&mut on, tool.label)
                    .on_hover_text(format!(
                        "Show or hide this tool in the header. Does not change the sample \
                         \u{b7} {}",
                        tool.help
                    ))
                    .changed()
                {
                    if on {
                        app.sample_header_tools.insert(tool.id.to_owned());
                    } else {
                        app.sample_header_tools.remove(tool.id);
                    }
                    app.save_config();
                    app.status = format!(
                        "Sample tools: {} {}",
                        tool.label,
                        if on { "shown" } else { "hidden" }
                    );
                }
            }
        });
}

#[test]
fn v1105_sample_tool_ids_are_unique() {
    let mut ids = std::collections::HashSet::new();
    for t in TOOLS {
        assert!(!t.id.is_empty() && ids.insert(t.id), "bad/duplicate tool id {}", t.id);
    }
}
