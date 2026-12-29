//! v2340 (card t_14beca2b): the clip row keeps its height while a press that
//! began on the grid is held.
//!
//! Selecting a clip shows the row above the grid, and deselecting removes it.
//! Every grid gesture compares the pointer's absolute position with the
//! lanes, so lanes that move mid-press turn a sideways drag into a track
//! change. The row catches up on the frame after the release.

use super::{clip_props_strip, App};
use eframe::egui;

/// Last painted row height, and whether a grid press holds it.
#[derive(Clone, Copy, Default)]
struct Row {
    h: f32,
    held: bool,
}

/// Paint the clip row at the top of `rect`, reserving its height in `ui`.
pub(super) fn clip_row(ui: &mut egui::Ui, app: &mut App, rect: egui::Rect) {
    let id = egui::Id::new("clip_row_hold");
    let last: Row = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    // The release frame still places a click by the pointer, and egui has
    // dropped the press origin by then: the hold carries over.
    let held = ui.input(|i| {
        (i.pointer.any_down() || i.pointer.any_released())
            && (last.held || i.pointer.press_origin().is_some_and(|p| app.grid_vis.contains(p)))
    });
    let row = ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        if !held {
            clip_props_strip(ui, app);
        } else if last.h > 0.0 {
            let slot = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), last.h));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            child.shrink_clip_rect(slot);
            clip_props_strip(&mut child, app);
            ui.expand_to_include_rect(slot);
        }
    });
    let h = if held { last.h } else { row.response.rect.height() };
    ui.data_mut(|d| d.insert_temp(id, Row { h, held }));
}
