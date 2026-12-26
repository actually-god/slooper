//! Replay the maintainer's Manim intro (`slooper-intro/script.py`, seed 11).
//! `assets/intro-flight.bin` holds the landing Béziers from geometry.py and
//! the 38 arc-length paths from Flight, simplified at 0.003 scene units.
//! The little-endian layout is documented by the exporter in scripts/.

use egui::{Pos2, Stroke, Ui};

/// Last arrival, s (script.py `END`).
const INTRO_END: f32 = 3.1;
/// Final still after the last arrival, s (script.py `HOLD`).
const INTRO_HOLD: f32 = 0.6;
/// Total intro length, s — the splash plays this long before it reveals.
pub(crate) const TOTAL: f32 = INTRO_END + INTRO_HOLD;
/// Per-line fade-in while already moving, s (script.py `FADE_IN`).
const INTRO_FADE_IN: f32 = 0.4;
/// Spawn stub length, scene units (script.py `STUB`).
const INTRO_STUB: f32 = 2.6;
/// Scene frame edge, units (script.py `FRAME`; the drawing is FILL=0.86 of it).
const INTRO_FRAME_UNITS: f32 = 8.0;
/// Manim Cairo camera scales the nominal stroke by 0.01 scene units.
const INTRO_STROKE: f32 = 0.01;
/// Flight.window samples per path in the source animation.
const INTRO_SAMPLES: usize = 140;

/// One exported flight: the landing curve plus the path its window slides
/// along. Coordinates are manim SCENE units (8-unit frame, y up, centred).
struct IntroLine {
    /// Manim nominal stroke width (17 bold / 6 mesh), scaled at paint time.
    /// The bold/mesh distinction IS the width — no separate flag is read.
    width: f32,
    /// Arc length at which the visible head starts (script.py `head0`).
    head0: f32,
    /// Total flight-path arc length.
    total: f32,
    /// Landing curve arc length (script.py `self.length`).
    length: f32,
    /// Launch time offset, s (already start-shifted so the first moves at 0).
    start: f32,
    /// Flight duration, s.
    dur: f32,
    /// Landing cubic Bezier control points (deck orientation).
    final_pts: [[f32; 2]; 4],
    /// Simplified flight polyline (flight direction).
    path: Vec<[f32; 2]>,
    /// Dense arc length at each polyline point.
    path_s: Vec<f32>,
}

/// v1480: the fill the main window's panels paint, so the sloop reads as
/// drawn on no background of its own. From the context, not `ui`: the theme
/// is applied during this frame, after `ui` copied its style. v1490: alone,
/// this is the whole loading screen when the intro is switched off.
pub fn paint_background(ui: &Ui) {
    let fill = ui.ctx().global_style().visuals.panel_fill;
    ui.painter().rect_filled(ui.max_rect(), 0.0, fill);
}

/// Paint one splash frame at `t` seconds over the whole `ui` rect: the active
/// theme's main-window background, then every line at its flown position /
/// weight / opacity.
pub fn paint(ui: &Ui, t: f32) {
    paint_background(ui);
    let rect = ui.max_rect();
    let painter = ui.painter();

    // The scene frame maps to a centred square of side min(w, h) — at 1080x1080
    // that is exactly the mp4's mapping (135 px/unit), so the comparison pins
    // and the real window agree; other window sizes scale the drawing (and the
    // stroke widths) proportionally instead of cropping it.
    let side = rect.width().min(rect.height());
    let ppu = side / INTRO_FRAME_UNITS;
    let c = rect.center();
    let painter = painter.with_clip_rect(egui::Rect::from_center_size(c, egui::Vec2::splat(side)));
    let to_screen = |p: [f32; 2]| Pos2::new(c.x + p[0] * ppu, c.y - p[1] * ppu);

    // fly(): the animation clock saturates at END; the hold shows the landed
    // drawing at full weight (script.py `fly(lines, 1)` + `wait(HOLD)`).
    let t_anim = t.min(INTRO_END);
    for line in flight() {
        let p = ((t_anim - line.start) / line.dur).clamp(0.0, 1.0);
        let o = ((t_anim - line.start) / INTRO_FADE_IN).clamp(0.0, 1.0);
        let alpha = o * (0.55 + 0.45 * p);
        if alpha <= 0.0 {
            continue; // not faded in yet
        }
        // Thin in flight, full weight on arrival (script.py set_stroke).
        let w_nom = line.width * (0.45 + 0.55 * p * p);
        let path = if p >= 1.0 {
            bezier_points(&line.final_pts, INTRO_SAMPLES)
        } else {
            window_points(line, p)
        };
        let pts: Vec<_> = path.into_iter().map(to_screen).collect();
        let color = crate::kit::INTRO_LINE.gamma_multiply(alpha);
        let width = w_nom * INTRO_STROKE * ppu;
        // Shape::line has flat ends; script.py selects CapStyleType.ROUND.
        for end in [pts[0], pts[pts.len() - 1]] {
            painter.circle_filled(end, width * 0.5, color);
        }
        painter.add(egui::Shape::line(pts, Stroke::new(width, color)));
    }
}

/// script.py `Flight.window(p)`: the visible segment of the flight path —
/// `INTRO_SAMPLES` points spaced along arc length `[head - length, head]`.
fn window_points(line: &IntroLine, p: f32) -> Vec<[f32; 2]> {
    let e = 1.0 - (1.0 - p).powf(2.2); // moving at once, soft landing
    let head = line.head0 + (line.total - line.head0) * e;
    let len = INTRO_STUB + (line.length - INTRO_STUB) * e * e;
    let s0 = head - len;
    let s1 = head;
    let n = INTRO_SAMPLES;
    let mut out = Vec::with_capacity(n);
    // s increases monotonically across the samples, so one cursor walks the
    // polyline instead of a binary search per sample.
    let mut i = 1usize;
    for k in 0..n {
        let s = s0 + (s1 - s0) * (k as f32 / (n - 1) as f32);
        while i + 1 < line.path_s.len() && line.path_s[i] < s {
            i += 1;
        }
        out.push(path_at(line, s, i));
    }
    out
}

/// Interpolate at arc length `s` in the segment ending at the window cursor.
fn path_at(line: &IntroLine, s: f32, i: usize) -> [f32; 2] {
    let ps = &line.path_s;
    if s <= ps[0] {
        return line.path[0];
    }
    if s >= ps[ps.len() - 1] {
        return line.path[ps.len() - 1];
    }
    let (x0, y0) = (line.path[i - 1][0], line.path[i - 1][1]);
    let (x1, y1) = (line.path[i][0], line.path[i][1]);
    let span = ps[i] - ps[i - 1];
    let t = if span > 0.0 { (s - ps[i - 1]) / span } else { 0.0 };
    [x0 + (x1 - x0) * t, y0 + (y1 - y0) * t]
}

/// The landing curve: `n` samples of the cubic Bezier (geometry.py `at`).
fn bezier_points(ctrl: &[[f32; 2]; 4], n: usize) -> Vec<[f32; 2]> {
    (0..n)
        .map(|k| {
            let t = k as f32 / (n - 1) as f32;
            let u = 1.0 - t;
            let b0 = u * u * u;
            let b1 = 3.0 * u * u * t;
            let b2 = 3.0 * u * t * t;
            let b3 = t * t * t;
            [
                b0 * ctrl[0][0] + b1 * ctrl[1][0] + b2 * ctrl[2][0] + b3 * ctrl[3][0],
                b0 * ctrl[0][1] + b1 * ctrl[1][1] + b2 * ctrl[2][1] + b3 * ctrl[3][1],
            ]
        })
        .collect()
}

static FLIGHT: std::sync::OnceLock<Vec<IntroLine>> = std::sync::OnceLock::new();

fn flight() -> &'static [IntroLine] {
    FLIGHT.get_or_init(parse_blob)
}

/// Parse `assets/intro-flight.bin` (format in scripts/export_intro.py). A malformed
/// blob yields no lines (the splash then paints just the background) rather
/// than panicking a GUI launch.
fn parse_blob() -> Vec<IntroLine> {
    const RAW: &[u8] = include_bytes!("../assets/intro-flight.bin");
    let mut r = Reader::new(RAW);
    if r.take(4) != b"SLIF" {
        return Vec::new();
    }
    let version = r.u16();
    let n = r.u16() as usize;
    if version != 1 {
        return Vec::new();
    }
    let mut lines = Vec::with_capacity(n);
    for _ in 0..n {
        let name_len = r.u8() as usize;
        r.take(name_len); // source label
        let _flags = r.u8(); // bit0 = bold stroke; the width carries the weight
        let width = r.f32();
        let head0 = r.f32();
        let total = r.f32();
        let length = r.f32();
        let start = r.f32();
        let dur = r.f32();
        let mut final_pts = [[0.0f32; 2]; 4];
        for pt in final_pts.iter_mut() {
            pt[0] = r.f32();
            pt[1] = r.f32();
        }
        let n_pts = r.u16() as usize;
        if n_pts < 2 || dur <= 0.0 { return Vec::new(); }
        let mut path = Vec::with_capacity(n_pts);
        let mut path_s = Vec::with_capacity(n_pts);
        for _ in 0..n_pts {
            path.push([r.f32(), r.f32()]);
            path_s.push(r.f32());
        }
        lines.push(IntroLine {
            width,
            head0,
            total,
            length,
            start,
            dur,
            final_pts,
            path,
            path_s,
        });
    }
    lines
}

/// Little-endian cursor over the blob.
struct Reader<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Reader<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self { b, i: 0 }
    }
    fn take(&mut self, n: usize) -> &'a [u8] {
        let end = (self.i + n).min(self.b.len());
        let s = &self.b[self.i..end];
        self.i = end;
        s
    }
    fn u8(&mut self) -> u8 {
        self.take(1).first().copied().unwrap_or(0)
    }
    fn u16(&mut self) -> u16 {
        let s = self.take(2);
        u16::from_le_bytes([s.first().copied().unwrap_or(0), s.get(1).copied().unwrap_or(0)])
    }
    fn f32(&mut self) -> f32 {
        let s = self.take(4);
        let mut a = [0u8; 4];
        for (d, b) in a.iter_mut().zip(s.iter()) {
            *d = *b;
        }
        f32::from_le_bytes(a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v1450_intro_blob_covers_both_weights_and_all_38_flights() {
        let lines = flight();
        assert_eq!(lines.len(), 38);
        assert!(lines.iter().any(|l| l.width == 17.0));
        assert!(lines.iter().any(|l| l.width == 6.0));
        for l in lines {
            assert!(l.start >= 0.0 && l.start + l.dur <= INTRO_END);
            assert!(l.total > l.head0 && l.length > 0.0);
            assert!(l.path_s.windows(2).all(|w| w[0] <= w[1]));
            assert_eq!(l.path_s.last(), Some(&l.total));
        }
    }
}
