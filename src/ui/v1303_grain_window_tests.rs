//! v1303: the granular instrument window draws the source sample with one
//! grain's window. The drawing is checked against audio rendered by the real
//! `granular.rs`, so it cannot drift from the DSP.
use super::tests::headless_app;
use super::v1093_native_synth_scroll_pins::{extent, run, Kind};
use super::*;
use egui::epaint::{ClippedShape, Shape};
use std::sync::Arc;

const TITLE: &str = "Grain window";
const OUTPUT: &str = "Output waveform / spectrum";
const SR: u32 = 48_000;
const LEN: usize = SR as usize * 2;

fn texts(shapes: &[ClippedShape]) -> Vec<(String, egui::Rect)> {
    shapes.iter().filter_map(|s| match &s.shape {
        Shape::Text(t) if s.clip_rect.contains(t.pos) => {
            Some((t.galley.text().to_string(), t.galley.rect.translate(t.pos.to_vec2())))
        }
        _ => None,
    }).collect()
}

fn find(shapes: &[ClippedShape], want: &str) -> egui::Rect {
    let all = texts(shapes);
    all.iter().find(|(s, _)| s.starts_with(want))
        .unwrap_or_else(|| panic!("{want:?} must be visible; got {:?}", all.iter().map(|t| &t.0).collect::<Vec<_>>()))
        .1
}

/// The painted view, with its marks converted to frames of the sample.
struct Drawn {
    /// Envelope outline: (frame, height 0..1) of every segment end.
    outline: Vec<(f64, f64)>,
    spray: Option<(f64, f64)>,
    scan_frames: f64,
    wave_columns: usize,
}

fn drawn(shapes: &[ClippedShape]) -> Drawn {
    let top = find(shapes, TITLE).bottom();
    let bottom = find(shapes, OUTPUT).top();
    let pal = crate::kit::active_palette();
    let bed = shapes.iter().find_map(|s| match &s.shape {
        Shape::Rect(r) if r.fill == pal.spec_bed && r.rect.top() >= top && r.rect.bottom() <= bottom => Some(r.rect),
        _ => None,
    }).expect("grain view bed sits above the output plots");
    assert!((bed.height() - crate::kit::GRAIN_VIEW_H).abs() < 0.5);
    let frame = |x: f32| f64::from((x - bed.left()) / bed.width()) * LEN as f64;
    let mut out = Drawn { outline: vec![], spray: None, scan_frames: 0.0, wave_columns: 0 };
    for s in shapes {
        match &s.shape {
            Shape::Rect(r) if r.fill == pal.accent.gamma_multiply(0.25) && bed.contains_rect(r.rect) => {
                out.spray = Some((frame(r.rect.left()), frame(r.rect.right())));
            }
            Shape::LineSegment { points: [a, b], stroke } if bed.contains(*a) && bed.contains(*b) => {
                if stroke.color == pal.accent && stroke.width == 1.5 {
                    for p in [a, b] {
                        let height = (bed.bottom() - 3.0 - p.y) / (bed.height() - 6.0);
                        out.outline.push((frame(p.x), f64::from(height)));
                    }
                } else if stroke.color == pal.warn {
                    out.scan_frames += frame(b.x) - frame(a.x);
                } else if stroke.color == pal.spec_txt {
                    out.wave_columns += 1;
                }
            }
            _ => {}
        }
    }
    out
}

impl Drawn {
    fn start(&self) -> f64 {
        self.outline.iter().map(|p| p.0).fold(f64::MAX, f64::min)
    }
    fn span(&self) -> f64 {
        self.outline.iter().map(|p| p.0).fold(f64::MIN, f64::max) - self.start()
    }
    /// Outline height a fraction `t` of the way through the grain.
    fn height_at(&self, t: f64) -> f64 {
        let want = self.start() + t * self.span();
        self.outline.iter().min_by(|a, b| (a.0 - want).abs().total_cmp(&(b.0 - want).abs())).unwrap().1
    }
}

/// A window on the bundled `stem` with a 2 s ramp (value = position) as asset 0.
fn open(tag: &str, stem: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    app.show_rack = false;
    app.show_mixer = false;
    app.show_master = false;
    let engine = app.backend.engine.clone();
    engine.set_sample_rate(SR);
    let ramp: Arc<[f32]> = (0..LEN).map(|i| i as f32 / LEN as f32).collect();
    app.assets.push(Asset::audio(0, "ramp".into(), "ramp.wav".into(), ramp.clone(), false));
    engine.set_project(Arc::new(vec![ramp]), Arc::new(Arrangement::new()), 0);
    app.set_track_synth_stem(0, stem);
    assert!(app.track_synth_inst[0].is_some(), "{stem} must bind: {}", app.status);
    app.synth_win = Some(0);
    for _ in 0..4 {
        run(&mut app, &ctx, vec![]);
    }
    (app, ctx)
}

fn inst(app: &App) -> Arc<crate::synth::Instance> {
    match app.track_synth_inst[0].as_ref().map(|h| h.as_ref()) {
        Some(SynthHandle::Script(i)) => i.clone(),
        _ => panic!("granular is a script synth"),
    }
}

/// Set the sliders, then draw.
fn set(app: &mut App, ctx: &egui::Context, patch: &[(usize, f32)]) -> Drawn {
    for &(k, v) in patch {
        inst(app).set_param(k, v);
    }
    run(app, ctx, vec![]);
    drawn(&run(app, ctx, vec![]))
}

/// Grains of a held C4 rendered by a fresh instance with the window's
/// sliders (square window, no scatter): (first frame read, frames read).
fn rendered(app: &App, pitch: f32) -> Vec<(f64, f64)> {
    let mut values = inst(app).values();
    values[3] = 2.0; // density: grains 500 ms apart never overlap
    values[6] = 0.0; // scatter
    values[8] = 0.0; // square: flat between its 1 ms ramps
    let voice = app.synth_registry.create_instance("granular", f64::from(SR), &values).expect("instance");
    let mut params = [0.0f32; crate::synth::MAX_PARAMS];
    voice.read_params(&mut params);
    voice.note_on(0, 60, 127);
    let mut out = vec![0.0f32; SR as usize * 3];
    // SAFETY: this test owns the instance.
    unsafe { voice.process_into(&mut out, &params) };
    let step = f64::from(pitch / 12.0).exp2();
    let mut grains = Vec::new();
    let mut at = 0;
    while at < out.len() {
        if out[at] == 0.0 {
            at += 1;
            continue;
        }
        let n = out[at..].iter().take_while(|&&x| x != 0.0).count();
        // Sample 0 of a grain is silent (the ramp), so it began at `at - 1`.
        // Two points of the flat top, on a rising ramp, give its position.
        let (i, j) = (100, n - 100);
        let q = f64::from(out[at - 1 + j]) / f64::from(out[at - 1 + i]);
        let start = step * (j as f64 - q * i as f64) / (q - 1.0);
        grains.push((start, step * (n + 1) as f64));
        at += n;
    }
    grains.truncate(5);
    assert_eq!(grains.len(), 5, "the held note must keep spawning");
    grains
}

#[test]
fn v1303_grain_window_matches_the_rendered_grains() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (mut app, ctx) = open("v1303-dsp", "granular");
    let c4 = 60.0 / 127.0 * LEN as f64 * 0.999;
    // grain ms, spray ms, pitch st, scan
    for [size, spray, pitch, scan] in [[100.0, 0.0, 0.0, 0.0], [60.0, 50.0, 12.0, 0.0], [150.0, 0.0, -12.0, 0.4]] {
        let d = set(&mut app, &ctx, &[(2, size), (4, spray), (5, pitch), (7, scan), (8, 0.0)]);
        assert!(d.wave_columns > 300, "the source waveform is drawn: {}", d.wave_columns);
        assert!((d.start() - c4).abs() < 100.0, "window starts at the C4 playhead: {}", d.start());
        assert!((d.scan_frames - f64::from(scan * SR as f32)).abs() < 100.0, "1 s of scan: {}", d.scan_frames);
        let band = d.spray.unwrap_or((d.start(), d.start()));
        assert!((band.1 - band.0 - f64::from(spray) * 96.0).abs() < 100.0, "spray range: {band:?}");
        let grains = rendered(&app, pitch);
        for (n, &(start, span)) in grains.iter().enumerate() {
            let walked = f64::from(scan) * f64::from(SR) * 0.5 * n as f64;
            assert!(start > band.0 + walked - 150.0 && start < band.1 + walked + 150.0,
                "grain {n} starts at {start}, drawn {band:?} + {walked}");
            assert!(span > 0.69 * d.span() && span < 1.31 * d.span(),
                "grain {n} reads {span} frames, drawn {}", d.span());
        }
        if spray > 0.0 {
            assert!(grains.iter().any(|g| (g.0 - grains[0].0).abs() > 200.0), "premise: spray moved grains");
        }
    }
    // Window shape: square is full height a quarter of the way in, Hann half.
    assert!(set(&mut app, &ctx, &[(8, 0.0)]).height_at(0.25) > 0.95);
    assert!((set(&mut app, &ctx, &[(8, 1.0)]).height_at(0.25) - 0.5).abs() < 0.05);
    assert_eq!(set(&mut app, &ctx, &[(0, 7.0)]).outline.len(), 0, "no window without a sample");
}

#[test]
fn v1303_grain_window_follows_a_slider_drag() {
    let (mut app, ctx) = open("v1303-drag", "granular");
    let pos = app.dyn_wins.iter().position(|w| w.kind == DynKind::Synth(0)).expect("synth window");
    // Float it so the forced rect is honoured (the v89 idiom).
    app.dyn_wins[pos].dock = [0, 1, 0];
    extent(&mut app, &ctx, 4 + pos, Kind::Synth, [20.0, 20.0, 900.0, 800.0]);
    let shapes = run(&mut app, &ctx, vec![]);
    let before = drawn(&shapes).span();
    let y = find(&shapes, "grain ms").center().y;
    let from = egui::pos2(find(&shapes, TITLE).left() + 30.0, y);
    let to = egui::pos2(from.x + 400.0, y);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
    };
    run(&mut app, &ctx, vec![egui::Event::PointerMoved(from)]);
    run(&mut app, &ctx, vec![button(from, true)]);
    run(&mut app, &ctx, vec![egui::Event::PointerMoved(to)]);
    run(&mut app, &ctx, vec![button(to, false)]);
    run(&mut app, &ctx, vec![egui::Event::PointerGone]);
    let shapes = run(&mut app, &ctx, vec![]);
    assert_eq!(inst(&app).values()[2], 200.0, "premise: the drag reached the grain size slider");
    let after = drawn(&shapes).span();
    assert!(after > before * 4.0, "the window follows it: {before} -> {after}");
}

#[test]
fn v1303_only_the_granular_instrument_has_a_grain_window() {
    for (file, _) in crate::synth::BUNDLED {
        let Some(stem) = file.strip_suffix(".rs").filter(|&s| s != "drums") else { continue };
        let (mut app, ctx) = open(&format!("v1303-{stem}"), stem);
        let shapes = run(&mut app, &ctx, vec![]);
        find(&shapes, OUTPUT); // premise: the editor painted
        let drawn = texts(&shapes).iter().any(|t| t.0.starts_with(TITLE));
        assert_eq!(drawn, stem == "granular", "{stem}: the grain window belongs to granular alone");
    }
}
