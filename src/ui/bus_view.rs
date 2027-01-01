//! v3590 (card t_905a85f2): what a read-only track shows instead of its clips,
//! the live waveform of everything that leaves it. The newest sound is at the
//! right edge. Heights are linear and not normalized, so gain and effects show.

use super::*;

/// Record every read-only track, also one scrolled out of view: it then has
/// its history when it comes back. Call once a frame.
pub(super) fn listen(app: &App) {
    let shown = (0..app.n_tracks).filter(|&t| app.track_read_only(t));
    app.backend.engine.set_bus_waveform_tracks(shown.fold(0, |mask, t| mask | 1 << t));
}

/// What the waveform lies on: the plot background in the track's color.
pub(super) fn bed(app: &App, t: usize) -> Color32 {
    let bed = crate::kit::active_palette().spec_bed;
    track_tint(app, t, TintSurface::Lane, bed).unwrap_or(bed)
}

/// Fill `rect`, the area of all lanes of track `t`.
pub(super) fn paint(ui: &egui::Ui, app: &App, t: usize, rect: egui::Rect) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let p = &ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    p.rect_filled(rect, 0.0, bed(app, t));
    p.hline(rect.x_range(), rect.center().y, egui::Stroke::new(1.0, crate::kit::active_palette().spec_grid));
    // A docked panel may cover the right end.
    let mut seen = egui::Rect::from_x_y_ranges(rect.x_range().intersection(p.clip_rect().x_range()), rect.y_range());
    // One point a column, so the picture moves by whole points.
    let mut cols = Vec::new();
    app.backend.engine.bus_waveform(t, &mut cols, seen.width() as usize);
    seen.min.x = seen.max.x - cols.len() as f32;
    instrument_output::paint_columns(p, seen, 1.0, cols);
}
