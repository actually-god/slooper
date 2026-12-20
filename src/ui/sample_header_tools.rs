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
    /// Draw the control against the edit record; true = the user changed it.
    draw: fn(&mut Ui, &mut SampleEdit) -> Response,
}

pub(super) const TOOLS: &[Tool] = &[Tool {
    id: "reverse",
    label: "Reverse",
    help: "Play the sample backwards",
    draw: reverse_toggle,
}];

/// THE reverse control: the sample editor window and the header tool both
/// call this (shared renderer, law 6).
pub(super) fn reverse_toggle(ui: &mut Ui, ed: &mut SampleEdit) -> Response {
    ui.checkbox(&mut ed.reverse, "reverse")
        .on_hover_text("play the sample backwards")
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
pub(super) fn draw_enabled(ui: &mut Ui, app: &mut App, key: &str) -> bool {
    let ids: Vec<&'static str> = TOOLS
        .iter()
        .filter(|t| is_enabled(app, t.id))
        .map(|t| t.id)
        .collect();
    let mut right = false;
    for id in ids {
        let tool = TOOLS.iter().find(|t| t.id == id).expect("registered tool");
        let mut ed = app.sample_edits.get(key).cloned().unwrap_or_default();
        let r = (tool.draw)(ui, &mut ed);
        right |= r.secondary_clicked();
        if r.changed() {
            app.se_commit(key, ed, false);
        }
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
