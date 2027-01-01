// v3380 (card t_d6ce309e): starting a preview in the piano roll does not depend
// on where the arrangement's bar or the roll's own start marker is.
use super::tests::{frame, headless_app};
use super::*;

/// The roll on a pattern: C4 at beat 1, E4 at beat 3, four beats long.
fn fixture(tag: &str, piano: bool) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    app.sample_rate = 48_000;
    let mut pattern = Pattern::new(120);
    for (note, start) in [(60, 0), (64, 960)] {
        pattern.notes.push(crate::midipat::Note { ch: 0, note, vel: 100, press: 0, start, len: 480, bend: None });
    }
    pattern.len_ticks = 1920;
    let id = app.assets.len() as u32;
    let path = app.record_dir().join("v3380.mid");
    app.assets.push(Asset::midi(id, "v3380".into(), path, pattern.into(), false));
    app.arr.insert(0, 0, Clip::new(id, 0));
    app.roll_open_or_retarget(Some(id));
    (app.preview_picked, app.preview_piano) = (true, piano);
    app.preview_tracks = if piano { vec![] } else { vec![0] };
    if !piano {
        // A plugin, so these pins need no script compiler.
        let file = if cfg!(windows) { "v1890-patch-win.clap" } else { "v1890-patch.clap" };
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests").join("fixtures").join("v1890").join(file);
        let plugin = crate::vsthost::open_pid(&path, crate::vsthost::VstKind::Clap, None, 48_000, None, None);
        let plugin = plugin.expect("v1890 fixture").entry;
        app.track_synth_inst[0] = Some(Arc::new(crate::audio::SynthHandle::Vst(plugin)));
    }
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    (app, ctx)
}

fn space(app: &mut App, ctx: &egui::Context) {
    app.piano_roll.as_mut().unwrap().focused = true;
    frame(app, ctx, vec![egui::Event::Key {
        key: egui::Key::Space, physical_key: None, pressed: true, repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]);
}

/// Note-ons of the staged pattern preview.
fn staged(app: &App) -> Vec<(u64, u8)> {
    let voices = app.backend.engine.audition_snapshot();
    voices.iter().flat_map(|v| v.ev.iter()).filter(|e| e.1 == 3).map(|e| (e.0, e.3)).collect()
}

#[test]
fn v3380_marker_past_the_notes_still_plays_the_pattern() {
    for (bar, running) in [(0, false), (9_600_000, false), (9_600_000, true)] {
        let (mut app, ctx) = fixture("v3380-marker", false);
        app.backend.engine.seek_to(bar);
        app.backend.engine.set_transport(running);
        let mut heard = Vec::new();
        for marker in [0, 1_920] {
            app.piano_roll.as_mut().unwrap().start_tick = marker;
            space(&mut app, &ctx);
            assert!(app.status.starts_with("preview playing"), "marker {marker}: {}", app.status);
            heard.push(staged(&app));
            space(&mut app, &ctx);
            assert_eq!(app.status, ECHO_PREVIEW_STOPPED);
        }
        assert_eq!(heard[0], [(0, 60), (48_000, 64)], "bar {bar}, running {running}");
        assert_eq!(heard[0], heard[1], "bar {bar}, running {running}: marker past the notes");
        assert_eq!(app.piano_roll.as_ref().unwrap().start_tick, 1_920, "the marker stays");
        let e = &app.backend.engine;
        assert_eq!((e.pos(), e.transport_on()), (bar, running), "the arrangement is left alone");
        // A marker with a note after it still starts there.
        app.piano_roll.as_mut().unwrap().start_tick = 960;
        space(&mut app, &ctx);
        assert_eq!(staged(&app), [(0, 64)]);
        assert!(app.status.contains("from bar 1 beat 3"), "{}", app.status);
        app.backend.engine.set_transport(false);
    }
}

/// The default piano is rendered ahead instead of staged.
#[test]
fn v3380_marker_past_the_notes_is_heard_on_the_default_piano() {
    let (mut app, ctx) = fixture("v3380-piano", true);
    app.piano_roll.as_mut().unwrap().start_tick = 1_920;
    space(&mut app, &ctx);
    assert!(app.status.ends_with("from the start, no notes after the marker"), "{}", app.status);
    let pat = app.piano_roll.as_ref().unwrap().pat.clone();
    let from = roll_preview_from(&pat, 1_920);
    let heard = app.render_pattern_preview_from(&pat, from).expect("piano");
    let whole = app.render_pattern_preview(&pat).expect("piano");
    assert_eq!(heard.len(), whole.len());
    assert!(heard.iter().any(|x| x.abs() > 0.01), "silent");
}

/// A tempo curve sets the project tempo where the bar is. The roll keeps the
/// tempo the user set.
#[test]
fn v3380_roll_tempo_ignores_a_tempo_curve_under_the_bar() {
    let (mut app, ctx) = fixture("v3380-tempo", false);
    app.set_bpm_box("120".into());
    let id = app.assets.len() as u32;
    let curve = crate::automation::Automation::flat(crate::automation::TARGET_MASTER_TEMPO, 60.0, 48_000);
    let path = app.record_dir().join("v3380.auto");
    app.assets.push(Asset::automation_asset(id, "v3380 tempo".into(), path, curve.into(), false));
    app.arr.insert(0, 1, Clip::new(id, 0));
    // What the audio thread writes while the bar is inside that curve.
    app.bpm_curve = Some(120);
    app.metro_bpm = "60".into();
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.bpm(), 60, "the box shows the curve's tempo");
    space(&mut app, &ctx);
    assert_eq!(staged(&app), [(0, 60), (48_000, 64)], "at the user's 120 bpm");
}

/// The label tells what is playing; a running transport used to clear it.
#[test]
fn v3380_running_transport_keeps_the_preview_label() {
    use eframe::App as _;
    let (mut app, ctx) = fixture("v3380-label", false);
    app.backend.engine.set_transport(true);
    space(&mut app, &ctx);
    let mut f = eframe::Frame::_new_kittest();
    app.logic(&ctx, &mut f);
    assert_eq!(app.preview_playing.as_deref(), Some("piano roll"));
    app.backend.engine.stop_audition();
    app.logic(&ctx, &mut f);
    assert_eq!(app.preview_playing, None, "nothing plays any more");
    app.backend.engine.set_transport(false);
}
