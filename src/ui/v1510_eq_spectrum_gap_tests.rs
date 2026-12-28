// v1510 (card t_acd20e9a): above 720 px the Parametric EQ graph has more
// 3 px bars than analyser bands. A bar with no band centre reads between its
// two neighbouring bands instead of staying empty. Pins drive the real editor
// window through `ui_root`.

/// (graph rect, [pre bars, post bars] as painted bounds and colour).
type V1510Frame = (egui::Rect, [Vec<(egui::Rect, egui::Color32)>; 2]);

fn v1510_probe(app: &mut App, ctx: &egui::Context) -> V1510Frame {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1920.0, 1000.0),
        )),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    out.textures_delta.clear();
    let canvas = out
        .shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) if t.galley.text() == "pre EQ" => Some(cs.clip_rect),
            _ => None,
        })
        .expect("EQ canvas");
    let shapes = || out.shapes.iter().filter(|cs| cs.clip_rect == canvas).map(|cs| &cs.shape);
    let graph = shapes()
        .find_map(|shape| match shape {
            // gx = 34 on the left, 10 px margin on the right
            egui::Shape::Rect(r) if (r.rect.width() - (canvas.width() - 44.0)).abs() < 1.5 => Some(r.rect),
            _ => None,
        })
        .expect("graph backdrop");
    let mut bars: [Vec<(egui::Rect, egui::Color32)>; 2] = Default::default();
    for shape in shapes() {
        // Measure the actual painted span, including any host minimum width.
        let (rect, color) = match shape {
            egui::Shape::Rect(r) => (r.rect, r.fill),
            egui::Shape::LineSegment { points: [a, b], stroke } if a.x == b.x => {
                (egui::Rect::from_two_pos(*a, *b).expand2(egui::vec2(stroke.width * 0.5, 0.0)), stroke.color)
            }
            _ => continue,
        };
        if !(100..=130).contains(&color.a()) || (rect.bottom() - graph.bottom()).abs() > 0.01 {
            continue;
        }
        bars[usize::from(color.r() > color.g())].push((rect, color));
    }
    (graph, bars)
}

/// Open the editor, size its window, play white noise through the live
/// instance and return the painted spectrum.
fn v1510_noise_spectrum(tag: &str, win_w: f32, trim: f32) -> V1510Frame {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    app.add_fx_script(0, "parametric_eq");
    for _ in 0..3 {
        v1510_probe_closed(&mut app, &ctx);
    }
    app.open_fx_editor(0, 0);
    for _ in 0..5 {
        v1510_probe_closed(&mut app, &ctx);
    }
    let idx = app
        .dyn_wins
        .iter()
        .position(|w| matches!(w.kind, DynKind::Fx(_, _)))
        .expect("fx window")
        + 4;
    let win = [20.0, 60.0, win_w, 640.0];
    *win_rect_mut(&mut app, idx) = win;
    app.request_float_rect(idx, win);
    for _ in 0..6 {
        v1510_probe(&mut app, &ctx);
    }
    let inst = app.fx_editor.as_ref().unwrap().inst.clone();
    let mut params = inst.frozen_params();
    params[25] = trim; // output gain; settle its slew before the first peak
    for _ in 0..4096 {
        unsafe { inst.call_sample(0.0, &params) };
    }
    let mut seed = 1u32;
    for _ in 0..24_000 {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7FFF_FFFF;
        let v = (seed >> 7) as f32 / (1u32 << 23) as f32 - 0.5;
        // the headless engine never runs, so this thread owns the state
        unsafe { inst.call_sample(v, &params) };
    }
    v1510_probe(&mut app, &ctx)
}

fn v1510_probe_closed(app: &mut App, ctx: &egui::Context) {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1920.0, 1000.0),
        )),
        time: Some(test_time()),
        ..Default::default()
    };
    ctx.run_ui(raw, |ui| app.ui_root(ui)).textures_delta.clear();
}

fn v1510_check(tag: &str, win_w: f32, want_gw: std::ops::Range<f32>) {
    let (graph, bars) = v1510_noise_spectrum(tag, win_w, 1.0);
    let gw = graph.width();
    assert!(want_gw.contains(&gw), "graph width {gw}");
    let n_bars = (gw / 3.0).floor() as usize;
    let pitch = gw / n_bars as f32;
    // the bar each of the 240 log-spaced bands falls in
    let home: Vec<usize> = (0..240)
        .map(|i| {
            let f = 20.0f32 * 1000.0f32.powf(i as f32 / 239.0);
            let x = (f / 20.0).ln() / 1000.0f32.ln() * gw;
            ((x / pitch).floor() as usize).min(n_bars - 1)
        })
        .collect();
    for (name, layer) in ["pre", "post"].iter().zip(&bars) {
        let mut h = vec![0.0f32; n_bars];
        for &(rect, _) in layer {
            let x = rect.left() - graph.left();
            h[((x - 0.5) / pitch).round() as usize] = rect.height();
        }
        let holes: Vec<usize> = (0..n_bars).filter(|&j| h[j] == 0.0).collect();
        assert!(holes.is_empty(), "{name} at {gw} px: {} of {n_bars} bars empty: {holes:?}", holes.len());
        let mut between = 0;
        for j in 0..n_bars {
            if home.contains(&j) {
                continue;
            }
            // position in bands, which are evenly spaced in log frequency
            let t = (j as f32 + 0.5) * pitch / gw * 239.0;
            let i = t as usize;
            let (a, b) = (h[home[i]], h[home[i + 1]]);
            let want = a + (b - a) * (t - i as f32);
            assert!((h[j] - want).abs() < 0.05, "{name} bar {j} at {gw} px: {} vs {want}", h[j]);
            between += 1;
        }
        assert_eq!(between, n_bars - 240, "{name}: every extra bar was checked");
    }
}

#[test]
fn v1510_eq_spectrum_has_no_empty_bars_at_878_px() {
    v1510_check("v1510mid", 942.0, 850.0..910.0);
}

#[test]
fn v1510_eq_spectrum_has_no_empty_bars_at_1600_px() {
    v1510_check("v1510wide", 1664.0, 1560.0..1640.0);
}

// The colour audit scans this include separately from the enclosing test module.
#[cfg(test)]
#[test]
fn v1562_eq_spectrum_leaves_one_clear_column_between_bars() {
    let (graph, layers) = v1510_noise_spectrum("v1562bars", 940.0, 0.5);
    let count = (graph.width() / 3.0).floor() as usize;
    assert!(count > 240);
    let pitch = graph.width() / count as f32;
    let colors = [
        egui::Color32::from_rgba_unmultiplied(76, 216, 140, 114),
        egui::Color32::from_rgba_unmultiplied(255, 168, 63, 114),
    ];
    for (layer, expected) in layers.iter().zip(colors) {
        assert_eq!(layer.len(), count);
        for (j, &(bar, color)) in layer.iter().enumerate() {
            assert_eq!(color, expected, "bar {j}");
            // Half a point of clear space on each side of every slot:
            // no column can receive the same translucent colour twice.
            let left = graph.left() + j as f32 * pitch;
            assert!((bar.left() - left - 0.5).abs() < 0.01);
            assert!((bar.right() - (left + pitch - 0.5)).abs() < 0.01,
                "bar {j}: width {} on pitch {pitch}", bar.width());
        }
    }
    // Flat EQ, half output: post peaks are 6.02 dB lower on the 90 dB axis.
    for ((pre, _), (post, _)) in layers[0].iter().zip(&layers[1]) {
        let drop_db = (pre.height() - post.height()) / graph.height() * 90.0;
        assert!((drop_db - 6.02).abs() < 0.01, "post drop {drop_db} dB");
    }
}
