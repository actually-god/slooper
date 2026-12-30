//! Real native instrument frames driven by the same RT tap as the app.
use super::v1093_native_synth_scroll_pins::{extent, run, Kind, SCREEN};
use super::tests::{frame, headless_app, test_time};
use super::*;
use egui::epaint::{ClippedShape, Shape};

fn output_bounds(shapes: &[ClippedShape]) -> [egui::Rect; 2] {
    let caption = shapes.iter().position(|s| matches!(&s.shape,
        Shape::Text(t) if t.galley.text() == "Output waveform / spectrum"))
        .expect("instrument window must label its output visualizer");
    let bed = crate::kit::active_palette().spec_bed;
    let mut plots = shapes[caption + 1..].iter().filter_map(|s| match &s.shape {
        Shape::Rect(r) if r.fill == bed && s.clip_rect.contains_rect(r.rect) => Some(r.rect),
        _ => None,
    });
    [plots.next().expect("visible waveform bed"), plots.next().expect("visible spectrum bed")]
}

fn has_wave_ink(shapes: &[ClippedShape], wave: egui::Rect) -> bool {
    shapes.iter().any(|s| matches!(&s.shape, Shape::LineSegment { points, stroke }
        if stroke.color == crate::kit::active_palette().spec_trace
        && points.iter().all(|p| wave.contains(*p))
        && points.iter().any(|p| (p.y - wave.center().y).abs() > 1.5)))
}

fn has_spectrum_ink(shapes: &[ClippedShape], spec: egui::Rect) -> bool {
    shapes.iter().any(|s| matches!(&s.shape, Shape::Mesh(m) if m.vertices.len() >= 4
        && m.vertices.iter().all(|v| spec.contains(v.pos))
        && m.vertices.iter().any(|v| v.pos.y < spec.bottom() - 3.0)))
}

#[test]
fn v1219_bundled_instrument_windows_show_their_live_output() {
    let mut app = headless_app("v1219-synth-output");
    let ctx = egui::Context::default();
    app.show_rack = false;
    app.show_mixer = false;
    app.show_master = false;
    let engine = app.backend.engine.clone();
    engine.set_sample_rate(48_000);
    engine.set_midi_live(true);
    // The sampler and granular instruments need an asset to play; the
    // 0.5-scale tone is long enough for all analyzer bands to warm up.
    let sample: Arc<[f32]> = (0..96_000).map(|i| (i as f32 * 0.13).sin() * 0.5).collect();
    let path = crate::paths::data_dir().join("visualizer-tone.wav");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    crate::audio_io::export(&path, 48_000, &sample, crate::audio_io::ExportFormat::Wav).unwrap();
    app.assets.push(Asset::audio(0, "visualizer-tone".into(), path, sample.clone(), false));
    engine.set_project(Arc::new(vec![sample]), Arc::new(Arrangement::new()), 0);

    let stems: Vec<_> = synth::BUNDLED.iter().filter_map(|(file, _)| file.strip_suffix(".rs"))
        .filter(|&stem| stem != "drums") // dedicated drum machine is not in this card's roster
        .collect();
    assert_eq!(stems.len(), 8, "cover all eight bundled instrument editors");
    for stem in stems {
        // Each case still uses the same track and the real renderer. Closing
        // between cases isolates the tap subscription, even on same-track reopen.
        app.set_track_synth_stem(0, stem);
        let handle = app.track_synth_inst[0].clone().unwrap_or_else(|| panic!("{stem} must bind"));
        engine.set_track_synth(0, Some(handle));
        let mut block = crate::audio::test_synth_pump(&engine, 512);
        app.open_synth_window(0);
        for _ in 0..4 { frame(&mut app, &ctx, vec![]); }
        let idx = 4 + app.dyn_wins.iter().position(|w| w.kind == DynKind::Synth(0)).unwrap();
        app.dyn_wins[idx - 4].dock = [0, 1, 0];
        extent(&mut app, &ctx, idx, if stem == "sampler" { Kind::Sampler } else { Kind::Synth },
            [20.0, 20.0, if stem == "sampler" { 1150.0 } else { 580.0 }, 700.0]);
        // The sampler exercises the shared docked body as well as float.
        if stem == "sampler" {
            dock_at(&mut app, idx, 1, egui::pos2(1380.0, 300.0));
            for _ in 0..4 { frame(&mut app, &ctx, vec![]); }
        }
        assert_eq!(engine.synth_output_track(), Some(0), "{stem}: editor arms the tap");
        let idle = run(&mut app, &ctx, vec![]);
        let [wave, spec] = output_bounds(&idle);
        assert!(wave.bottom() < spec.top(), "{stem}: plots do not overlap");
        let first_control = match stem {
            "sampler" => "\u{266a} KEY MAP \u{b7} drag a lane block to its root key",
            "granular" => "grain ms",
            _ => &app.synth_registry.desc(stem).unwrap().params[0].label,
        };
        assert!(idle.iter().any(|s| matches!(&s.shape, Shape::Text(t)
            if t.galley.text() == first_control && t.pos.y >= spec.bottom()
            && s.clip_rect.contains(t.pos) && t.pos.x >= spec.left() && t.pos.x < spec.right())),
            "{stem}: {first_control} remains visible below both plots");
        assert!(!has_wave_ink(&idle, wave) && !has_spectrum_ink(&idle, spec), "{stem}: reopen must start quiet");
        let mut events = vec![];
        block(&mut events); // give sample-based scripts a sync block first
        events.push((0, vec![0x90, 60, 110]));
        let mut waveform = false;
        let mut spectrum = false;
        for _ in 0..10 {
            for _ in 0..8 { block(&mut events); }
            let shapes = run(&mut app, &ctx, vec![]);
            let [wave, spec] = output_bounds(&shapes);
            waveform |= has_wave_ink(&shapes, wave);
            spectrum |= has_spectrum_ink(&shapes, spec);
            if waveform && spectrum { break; }
        }
        assert!(waveform && spectrum, "{stem}: a note must paint both plots (wave={waveform}, bars={spectrum})");
        // In one case, also verify that silence clears the still-open plots.
        if stem == "tri_osc" {
            engine.set_midi_live(false);
            for _ in 0..(crate::meter::FFT_WINDOW / 512) { block(&mut events); }
            let shapes = run(&mut app, &ctx, vec![]);
            let [wave, spec] = output_bounds(&shapes);
            assert!(!has_wave_ink(&shapes, wave) && !has_spectrum_ink(&shapes, spec), "silence clears both plots");
            engine.set_midi_live(true);
        }
        app.synth_wins.clear();
        frame(&mut app, &ctx, vec![]);
        assert_eq!(engine.synth_output_track(), None);
    }
}

#[test]
fn v1219_idle_instrument_output_keeps_the_idle_repaint_budget() {
    use eframe::App as _;
    let (mut app, ctx, _) = super::v1093_native_synth_scroll_pins::rig("v1219-idle", Kind::Synth);
    app.backend.engine.set_sample_rate(48_000);
    let mut block = crate::audio::test_synth_pump(&app.backend.engine, 512);
    let mut f = eframe::Frame::_new_kittest();
    let mut delay = std::time::Duration::ZERO;
    for _ in 0..8 {
        block(&mut Vec::new()); // open but clocked silence
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            time: Some(test_time()), focused: false, ..Default::default()
        };
        raw.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().focused = Some(false);
        let mut out = ctx.run_ui(raw, |ui| {
            app.logic(ui.ctx(), &mut f);
            app.ui_root(ui);
        });
        delay = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        out.textures_delta.clear();
    }
    assert_eq!(app.paint_tick_ms, PAINT_MS_IDLE);
    // egui subtracts the predicted frame time from request_repaint_after.
    assert!(delay >= std::time::Duration::from_millis(PAINT_MS_IDLE - 50),
        "nothing in the idle editor requests a faster cadence: {delay:?}");
}
