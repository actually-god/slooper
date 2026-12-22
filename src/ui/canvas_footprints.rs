//! Frame-local base paint footprints for the theme canvas. Capture only
//! the protected renderer's own paint, not its container or hit zones.

use egui::{Rect, Shape, Ui};

#[derive(Clone, Default)]
pub(super) struct CanvasFootprints {
    pub(super) enabled: bool,
    pub(super) rects: Vec<Rect>,
}

impl CanvasFootprints {
    pub(super) fn begin(&self, ui: &Ui) -> Option<usize> {
        (self.enabled && ui.is_visible()).then(|| {
            ui.ctx().graphics(|g| g.get(ui.layer_id()).map_or(0, |l| l.next_idx().0))
        })
    }

    pub(super) fn record(&mut self, ui: &Ui, start: Option<usize>) {
        let Some(start) = start else { return };
        // One physical pixel includes ink antialiasing and scissor rounding
        // without changing any layout, styling or pointer geometry.
        let pixel = 1.0 / ui.ctx().pixels_per_point();
        ui.ctx().graphics(|g| {
            if let Some(list) = g.get(ui.layer_id()) {
                for cs in list.all_entries().skip(start) {
                    footprint(&cs.shape, cs.clip_rect, pixel, &mut self.rects);
                }
            }
        });
    }
}

fn footprint(shape: &Shape, clip: Rect, pixel: f32, rects: &mut Vec<Rect>) {
    match shape {
        Shape::Vec(shapes) => {
            for s in shapes {
                footprint(s, clip, pixel, rects);
            }
        }
        Shape::Rect(r) if r.fill == egui::Color32::TRANSPARENT && r.stroke.is_empty() => {}
        _ => {
            let rect = clip.intersect(shape.visual_bounding_rect().expand(pixel));
            if rect.is_finite() && rect.is_positive() {
                rects.push(rect.expand(pixel));
            }
        }
    }
}
