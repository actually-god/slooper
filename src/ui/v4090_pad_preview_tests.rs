//! v4090 (card t_1c596059): a pad's play button, in the drum grid and in the kit
//! of the synth window. Real clicks; a real engine block plays what they send.
use super::tests::click_pt;
use super::v1093_native_synth_scroll_pins::{rig, run, Kind};
use super::*;
use egui::epaint::Shape;
use std::sync::mpsc::Receiver;

/// What the file holds.
static HIT: [f32; 4_800] = [0.5; 4_800];

/// Pads 1 and 2 share a sound, pad 3 has none, the file of pad 4 is gone.
fn setup(tag: &str, kind: Kind) -> (App, egui::Context, Receiver<Cmd>, PathBuf) {
    let (mut app, ctx, slot) = rig(tag, kind);
    app.backend.engine.set_sample_rate(48_000);
    app.sample_rate = 48_000;
    let dir = std::env::temp_dir().join(format!("sl-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Thud.wav");
    crate::audio_io::export(&path, 48_000, &HIT, crate::audio_io::ExportFormat::Wav).unwrap();
    for (p, vel) in [(0, 127), (1, 64)] {
        let pad = &mut app.kit_mut(0)[p];
        (pad.asset_path, pad.vel) = (path.to_string_lossy().into_owned(), vel);
    }
    app.kit_mut(0)[3].asset_path = dir.join("Lost.wav").to_string_lossy().into_owned();
    app.drum.grid[0][2] = 90;
    let rect = [5.0, 40.0, 1100.0, 780.0];
    *win_rect_mut(&mut app, slot) = rect;
    app.request_float_rect(slot, rect);
    for _ in 0..5 {
        run(&mut app, &ctx, vec![]);
    }
    let (tx, rx) = std::sync::mpsc::channel();
    app.backend.cmd_tx = tx;
    (app, ctx, rx, dir)
}

/// The play buttons from top to bottom: where each is, and whether it is lit.
fn buttons(app: &mut App, ctx: &egui::Context) -> Vec<(egui::Pos2, bool)> {
    let shapes = run(app, ctx, vec![]);
    let lit = ctx.global_style().visuals.selection.bg_fill;
    let mut found: Vec<_> = shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == "\u{266a}" => Some(t.visual_bounding_rect().center()),
            _ => None,
        })
        .map(|at| {
            let on = |s: &egui::epaint::ClippedShape| {
                matches!(&s.shape, Shape::Rect(r) if r.fill == lit && r.rect.width() < 40.0 && r.rect.contains(at))
            };
            (at, shapes.iter().any(on))
        })
        .collect();
    found.sort_by(|a, b| a.0.y.total_cmp(&b.0.y));
    found
}

fn lit(app: &mut App, ctx: &egui::Context) -> Vec<usize> {
    let all = buttons(app, ctx);
    (0..all.len()).filter(|p| all[*p].1).collect()
}

fn play(app: &mut App, ctx: &egui::Context, pad: usize) {
    let at = buttons(app, ctx)[pad].0;
    click_pt(app, ctx, at);
}

/// Hand the engine what the window sent, as the manager thread would.
fn deliver(app: &App, rx: &Receiver<Cmd>) -> Vec<Arc<[f32]>> {
    let mut hits = vec![];
    for cmd in rx.try_iter() {
        match cmd {
            Cmd::PreviewPlay { id, samples } => {
                app.backend.engine.play_preview(id, samples.clone());
                hits.push(samples);
            }
            Cmd::Seek { .. } | Cmd::PlayAll | Cmd::StopAll => panic!("a pad preview must not touch playback"),
            // The synth window's first preview loads the file into the asset list.
            Cmd::SetProject { arr, .. } => assert_eq!(arr.tracks, app.arr.tracks),
            _ => {}
        }
    }
    hits
}

fn previews(tag: &str, kind: Kind) {
    let (mut app, ctx, rx, dir) = setup(tag, kind);
    let e = app.backend.engine.clone();
    e.seek_to(12_345);
    let mut block = crate::audio::test_output_pump(&e, 512);
    block();
    let (arr, grid) = (app.arr.clone(), app.drum.grid.clone());
    assert_eq!(buttons(&mut app, &ctx).len(), app.kit(0).len());
    assert!(lit(&mut app, &ctx).is_empty());

    for (pad, vel) in [(0, 127u8), (1, 64)] {
        play(&mut app, &ctx, pad);
        let hits = deliver(&app, &rx);
        assert_eq!(hits.len(), 1, "{kind:?} pad {pad}: {}", app.status);
        let want = HIT[0] * (f32::from(vel) / 127.0).powi(2);
        assert_eq!(hits[0].len(), HIT.len());
        assert!(hits[0].iter().all(|s| (s - want).abs() < 1e-3), "{} != {want}", hits[0][0]);
        assert_eq!(app.status, format!("drum kit: pad {} \u{b7} playing \u{201c}Thud\u{201d} \u{b7} velocity {vel}", pad + 1));
        assert!(block() > 0.0, "{kind:?} pad {pad} reaches the output");
        assert_eq!(lit(&mut app, &ctx), [pad], "{kind:?}: only the pad that sounds is lit");
    }
    // Once more while it rings: it starts over.
    play(&mut app, &ctx, 1);
    assert_eq!(deliver(&app, &rx).len(), 1);
    assert_eq!(lit(&mut app, &ctx), [1]);
    for _ in 0..HIT.len() / 512 + 2 {
        block();
    }
    assert!(lit(&mut app, &ctx).is_empty(), "{kind:?}: dark when the sound ends");
    // Another preview of the same sound is not this pad's.
    e.play_preview(app.kit(0)[0].asset.unwrap() as u32, Arc::from(HIT));
    assert!(lit(&mut app, &ctx).is_empty());
    e.stop_preview();

    for (pad, said) in [(2, "Hat has no sound"), (3, "cannot load \u{201c}Lost\u{201d}")] {
        play(&mut app, &ctx, pad);
        assert!(deliver(&app, &rx).is_empty());
        assert_eq!(app.status, format!("drum kit: pad {} \u{b7} {said}", pad + 1));
        assert!(lit(&mut app, &ctx).is_empty());
    }
    app.sample_rate = 0;
    play(&mut app, &ctx, 0);
    assert!(deliver(&app, &rx).is_empty());
    assert_eq!(app.status, "drum kit: pad 1 \u{b7} wait for the audio engine");

    assert_eq!((e.pos(), e.transport_on(), app.drum.playing), (12_345, false, false), "{kind:?}");
    assert_eq!(app.drum.grid, grid, "{kind:?}: no step added");
    assert_eq!(app.arr, arr, "{kind:?}: no clip added");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn v4090_a_grid_row_plays_its_pad_and_lights_up() {
    previews("v4090-grid", Kind::Drums);
}

#[test]
fn v4090_a_kit_row_in_the_synth_window_does_the_same() {
    previews("v4090-kit", Kind::Synth);
}
