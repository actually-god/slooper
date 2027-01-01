//! v3370: whether the top bar's time controls fit inline. The bar measures its
//! own row whenever it draws them inline and keeps the result for the frames
//! in which they sit in More…, so no list of control widths can go stale.

use std::sync::Arc;

/// The longest playhead readout the row leaves room for. Measuring this and
/// not the current one keeps playback from moving the fold.
const LONGEST_POS: &str = "999.16  99:59.9";

/// The last measurement, and the style and scale it was taken with.
#[derive(Clone)]
struct Fit {
    style: Arc<egui::Style>,
    ppp: f32,
    need: f32,
}

fn id() -> egui::Id {
    egui::Id::new("topbar_fit")
}

/// Whether the time controls belong in More… when `avail` points are left
/// after the title. With no measurement for the current style, answers "no"
/// for one pass so that the row can be measured; [`record`] discards that pass
/// if the row turns out too wide.
pub(super) fn folds(ui: &egui::Ui, avail: f32) -> bool {
    let ctx = ui.ctx();
    let fit = ctx.data(|d| d.get_temp::<Fit>(id()));
    let fresh = fit.as_ref().is_some_and(|f| f.ppp == ctx.pixels_per_point() && f.style == *ui.style());
    // A menu closes when its button is missing for a pass, so an open one
    // keeps the old answer. Only a frame's first pass can be discarded.
    if !fresh && ctx.current_pass_index() == 0 && !egui::Popup::is_any_open(ctx) {
        return false;
    }
    fit.is_none_or(|f| avail < f.need)
}

/// Stores the width the inline row needs: `used` points of controls, plus the
/// status text's floor, with the PLAY/STOP and playhead texts at their widest.
pub(super) fn record(ui: &egui::Ui, avail: f32, used: f32, play: &str, pos: &str) {
    let width = |text: egui::RichText| {
        egui::WidgetText::from(text)
            .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Button)
            .size()
            .x
    };
    let label = |text: &str| width(crate::kit::transport_label(text));
    let mono = |text: &str| width(egui::RichText::new(text).monospace());
    let need = used + super::TOPBAR_STATUS_MIN_W + label("PLAY").max(label("STOP")) - label(play)
        + mono(LONGEST_POS) - mono(pos);
    let ctx = ui.ctx();
    let fit = Fit { style: ui.style().clone(), ppp: ctx.pixels_per_point(), need };
    ctx.data_mut(|d| d.insert_temp(id(), fit));
    if avail < need {
        ctx.request_discard("the top bar's time controls do not fit");
    }
}
