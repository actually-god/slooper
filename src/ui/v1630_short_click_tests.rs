// v1630 (card t_d1e38ba1): a real piano-key click reaches the instrument even
// when press and release land in one UI frame.

type V1630Pump = Box<dyn FnMut(&mut Vec<(u32, Vec<u8>)>)>;

/// An open roll previewing a recording plugin on track 1, and an audio thread
/// that runs only when pumped.
fn v1630_app(tag: &str) -> (App, egui::Context, Arc<V1520Entry>, egui::Pos2, V1630Pump) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    clear_canvas(&mut app);
    open_roll_headless(&mut app, &ctx);
    app.sample_rate = 48_000;
    app.backend.engine.set_sample_rate(48_000);
    let entry = Arc::new(V1520Entry(crate::vsthost::VstParams::new(&[]), Default::default()));
    let h = Arc::new(crate::audio::SynthHandle::Vst(entry.clone()));
    app.track_synth_inst[0] = Some(h.clone());
    app.backend.engine.set_track_synth(0, Some(h));
    app.preview_tracks = vec![0];
    app.preview_picked = true;
    frame(&mut app, &ctx, vec![]);
    let c = painted_rect(&mut app, &ctx, (22, 22, 26)).expect("canvas");
    let key = egui::pos2(c.min.x + 20.0, c.center().y);
    frame(&mut app, &ctx, vec![moved(key)]);
    let pump = Box::new(crate::audio::test_synth_pump(&app.backend.engine, 1024));
    (app, ctx, entry, key, pump)
}

/// Press and release delivered by one frame.
fn v1630_click(app: &mut App, ctx: &egui::Context, p: egui::Pos2) {
    let b = egui::PointerButton::Primary;
    frame(app, ctx, vec![btn(p, b, true), btn(p, b, false)]);
}

/// The note-on / note-off status bytes the instrument received over 200 ms.
fn v1630_heard(pump: &mut V1630Pump, entry: &V1520Entry) -> Vec<u8> {
    for _ in 0..10 {
        pump(&mut Vec::new());
    }
    let got = std::mem::take(&mut *entry.1.lock().unwrap());
    got.iter()
        .map(|m| m[0])
        .filter(|s| matches!(s & 0xF0, 0x80 | 0x90))
        .collect()
}

#[test]
fn v1630_one_frame_key_click_sends_one_note_on_and_off() {
    let (mut app, ctx, entry, key, mut pump) = v1630_app("v1630-oneframe");
    v1630_click(&mut app, &ctx, key);
    assert_eq!(app.roll_hold, None, "{}", app.status);
    assert_eq!(v1630_heard(&mut pump, &entry), [0x90, 0x80], "{}", app.status);
}

#[test]
fn v1630_roll_closed_during_the_minimum_leaves_no_stuck_note() {
    let (mut app, ctx, entry, key, mut pump) = v1630_app("v1630-close");
    v1630_click(&mut app, &ctx, key);
    app.piano_roll = None;
    frame(&mut app, &ctx, vec![]);
    assert_eq!(v1630_heard(&mut pump, &entry), [0x90, 0x80], "{}", app.status);
}

/// The same coalesced click placing a note in the grid.
#[test]
fn v1630_one_frame_grid_click_sends_one_note_on_and_off() {
    let (mut app, ctx, entry, key, mut pump) = v1630_app("v1630-grid");
    let p = key + egui::vec2(200.0, 0.0);
    frame(&mut app, &ctx, vec![moved(p)]);
    v1630_click(&mut app, &ctx, p);
    assert_eq!(app.piano_roll.as_ref().unwrap().pat.notes.len(), 1, "{}", app.status);
    assert_eq!(app.roll_hold, None, "{}", app.status);
    assert_eq!(v1630_heard(&mut pump, &entry), [0x90, 0x80], "{}", app.status);
}

/// Script-synth route (a ticked track) and default-piano route (none ticked):
/// the same click, and a roll closed inside the 100 ms, give one note-on, one
/// note-off and no all-off.
#[test]
fn v1630_script_and_piano_clicks_send_one_note_on_and_off() {
    for (tracks, close) in [(vec![0], false), (vec![0], true), (vec![], false), (vec![], true)] {
        let what = format!("tracks {tracks:?}, close {close}");
        let (mut app, ctx, _plugin, key, mut pump) =
            v1630_app(&format!("v1630-s{}{close}", tracks.len()));
        app.track_synth_inst[0] = None;
        app.preview_tracks = tracks;
        pump(&mut Vec::new());
        crate::synth::test_calls::take();
        v1630_click(&mut app, &ctx, key);
        if close {
            app.piano_roll = None;
            frame(&mut app, &ctx, vec![]);
        }
        assert_eq!(app.roll_hold, None, "{what}: {}", app.status);
        for _ in 0..30 {
            pump(&mut Vec::new());
        }
        assert_eq!(crate::synth::test_calls::take(), ["on", "off"], "{what}: {}", app.status);
    }
}
