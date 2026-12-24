//! v1280: pads that fire on the same drum step sound together.
use super::tests::{frame, headless_app};
use super::*;

/// Play back every command the GUI sent into a real engine, then mix what
/// the RT preview loop would read: every voice left in the pool.
fn sounding(app: &App, rx: &std::sync::mpsc::Receiver<Cmd>) -> Vec<f32> {
    let e = &app.backend.engine;
    for c in rx.try_iter() {
        match c {
            Cmd::PreviewPlay { id, samples } => e.play_preview(id, samples),
            Cmd::PreviewStop { id: None } => e.stop_preview(),
            Cmd::PreviewStop { id: Some(id) } => e.stop_preview_id(id),
            _ => {}
        }
    }
    let voices = e.preview_snapshot();
    let len = voices.iter().map(|v| v.2.len()).max().unwrap_or(0);
    let mut mix = vec![0.0f32; len];
    for (_, _, data) in voices.iter() {
        for (m, s) in mix.iter_mut().zip(data.iter()) {
            *m += *s;
        }
    }
    mix
}

#[test]
fn v1280_two_pads_on_one_step_both_sound() {
    let mut app = headless_app("v1280drumhits");
    let ctx = egui::Context::default();
    let dir = std::env::temp_dir().join(format!("sl-v1280-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Different lengths: the mix must keep the longer pad's tail.
    let mut pad = |name: &str, len: usize, level: f32| {
        let path = dir.join(name);
        crate::audio_io::export(
            &path,
            48_000,
            &vec![level; len],
            crate::audio_io::ExportFormat::Wav,
        )
        .unwrap();
        app.ensure_asset(&path).unwrap()
    };
    let low = pad("low.wav", 4_800, 0.25);
    let high = pad("high.wav", 2_400, 0.125);
    for (p, k) in [(0, low), (1, high)] {
        let path = app.assets[k].path.to_string_lossy().into_owned();
        app.kit_mut(0)[p].asset_path = path;
    }
    app.drum_resolve();
    let (tx, rx) = std::sync::mpsc::channel();
    app.backend.cmd_tx = tx;
    app.show_drums = true;
    app.drum.grid[0][0] = 127;
    app.drum.grid[1][0] = 64;
    app.drum.playing = true;
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.drum.last_step, 0, "the step clock fired step 1");

    let g = (64.0f32 / 127.0).powi(2);
    let (a, b) = (app.assets[low].data.clone(), app.assets[high].data.clone());
    let want: Vec<f32> = (0..a.len())
        .map(|i| a[i] + b.get(i).map_or(0.0, |s| s * g))
        .collect();
    let got = sounding(&app, &rx);
    assert_eq!(got.len(), want.len(), "the longer pad rings out");
    for (i, (g, w)) in got.iter().zip(&want).enumerate() {
        assert!((g - w).abs() < 1e-6, "sample {i}: {g} != {w}");
    }

    // A rack audition still replaces whatever is playing, and so does the next.
    app.drum.playing = false;
    for k in [low, high] {
        app.preview_asset(k);
        let got = sounding(&app, &rx);
        assert_eq!(got, app.assets[k].data.to_vec(), "one audition at a time");
        assert_eq!(app.backend.engine.preview_snapshot().len(), 1);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
