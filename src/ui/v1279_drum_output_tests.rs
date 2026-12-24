//! v1279: the drum machine window plots the hits it plays. Real clicks send
//! the real `PreviewPlay`, a real engine block renders it, the window paints it.
use std::sync::mpsc;

use super::tests::{frame, headless_app};
use super::v1093_native_synth_scroll_pins::{run, SCREEN};
use super::*;
use egui::epaint::{ClippedShape, Shape};

fn beds(shapes: &[ClippedShape]) -> [egui::Rect; 2] {
    let caption = shapes.iter().position(|s| matches!(&s.shape,
        Shape::Text(t) if t.galley.text() == "Output waveform / spectrum"))
        .expect("the drum machine must label its output visualizer");
    let bed = crate::kit::active_palette().spec_bed;
    let mut plots = shapes[caption + 1..].iter().filter_map(|s| match &s.shape {
        Shape::Rect(r) if r.fill == bed && s.clip_rect.contains_rect(r.rect) => Some(r.rect),
        _ => None,
    });
    [plots.next().expect("visible waveform bed"), plots.next().expect("visible spectrum bed")]
}

fn ink(shapes: &[ClippedShape]) -> (bool, bool) {
    let [wave, spec] = beds(shapes);
    let trace = crate::kit::active_palette().spec_trace;
    let wave_ink = shapes.iter().any(|s| matches!(&s.shape, Shape::LineSegment { points, stroke }
        if stroke.color == trace && points.iter().all(|p| wave.contains(*p))
        && points.iter().any(|p| (p.y - wave.center().y).abs() > 1.5)));
    let spec_ink = shapes.iter().any(|s| matches!(&s.shape, Shape::Mesh(m) if m.vertices.len() >= 4
        && m.vertices.iter().all(|v| spec.contains(v.pos))
        && m.vertices.iter().any(|v| v.pos.y < spec.bottom() - 3.0)));
    (wave_ink, spec_ink)
}

fn click(app: &mut App, ctx: &egui::Context, label: &str) {
    let at = run(app, ctx, vec![]).iter().find_map(|s| match &s.shape {
        Shape::Text(t) if t.galley.text() == label => Some(t.visual_bounding_rect().center()),
        _ => None,
    }).unwrap_or_else(|| panic!("button {label:?} is painted"));
    assert!(SCREEN.x > at.x && SCREEN.y > at.y, "{label:?} is on screen");
    for pressed in [true, false] {
        let button = egui::Event::PointerButton {
            pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
        };
        run(app, ctx, vec![egui::Event::PointerMoved(at), button]);
    }
}

#[test]
fn v1279_drum_window_plots_the_hits_it_plays() {
    let mut app = headless_app("v1279-drum-output");
    let ctx = egui::Context::default();
    app.show_rack = false;
    app.show_mixer = false;
    app.show_master = false;
    let engine = app.backend.engine.clone();
    engine.set_sample_rate(48_000);
    app.sample_rate = 48_000;
    let hit: Arc<[f32]> = (0..24_000).map(|i| (i as f32 * 0.13).sin() * 0.8).collect();
    let id = app.assets.len();
    let path = crate::paths::data_dir().join("v1279-hit.wav");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    crate::audio_io::export(&path, 48_000, &hit, crate::audio_io::ExportFormat::Wav).unwrap();
    app.assets.push(Asset::audio(id as u32, "v1279-hit".into(), path.clone(), hit, false));
    app.kit_mut(0)[0].asset_path = path.to_string_lossy().into_owned();
    // The headless manager thread is gone: take over its command queue and
    // hand previews to the engine exactly as the manager loop does.
    let (tx, rx) = mpsc::channel();
    app.backend.cmd_tx = tx;
    let deliver = || {
        let mut hits = 0;
        for cmd in rx.try_iter() {
            if let Cmd::PreviewPlay { id, samples } = cmd {
                engine.play_preview(id, samples);
                hits += 1;
            }
        }
        hits
    };
    let mut block = crate::audio::test_synth_pump(&engine, 512);

    app.show_drums = true;
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    app.drum.ensure_rows(app.kit(0).len());
    app.drum.grid[0][0] = 110;
    assert!(engine.preview_output_on(), "the open drum window listens");
    let idle = run(&mut app, &ctx, vec![]);
    let [wave, spec] = beds(&idle);
    assert!(wave.bottom() < spec.top(), "plots do not overlap");
    let last_pad = app.kit(0).len() - 1;
    let last_row = app.drum_probe.iter().find(|(p, s, _)| (*p, *s) == (last_pad, 0)).expect("pad grid").2;
    assert!(last_row.bottom() <= wave.top(), "the plots sit below the whole pad grid: {last_row:?} {wave:?}");
    assert_eq!(ink(&idle), (false, false), "a quiet window starts flat");

    // Pad audition button, then the step clock behind "play".
    for button in ["\u{266a}", "play"] {
        deliver();
        click(&mut app, &ctx, button);
        for _ in 0..2 {
            frame(&mut app, &ctx, vec![]);
        }
        assert!(deliver() >= 1, "{button}: the click fires a hit");
        let mut seen = (false, false);
        for _ in 0..10 {
            for _ in 0..4 {
                block(&mut Vec::new());
            }
            let now = ink(&run(&mut app, &ctx, vec![]));
            seen = (seen.0 || now.0, seen.1 || now.1);
            if seen == (true, true) {
                break;
            }
        }
        assert_eq!(seen, (true, true), "{button}: the hit paints both plots");
        engine.stop_preview();
        for _ in 0..(crate::meter::FFT_WINDOW / 512 + 2) {
            block(&mut Vec::new());
        }
        run(&mut app, &ctx, vec![]);
        assert_eq!(ink(&run(&mut app, &ctx, vec![])), (false, false), "{button}: silence clears the plots");
    }

    app.show_drums = false;
    frame(&mut app, &ctx, vec![]);
    assert!(!engine.preview_output_on(), "a closed drum window stops listening");
}
