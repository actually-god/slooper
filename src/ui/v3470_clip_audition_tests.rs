//! v3470 (card t_6aa33f89): the selected audio clip plays alone from the
//! playhead, and nothing but the preview voice changes.
use super::tests::{clear_canvas, click_pt, frame_keys, headless_app, hover_until_tip, label_center};
use super::*;
use std::sync::mpsc::Receiver;

const SR: u32 = 48_000;
const FRAMES: u64 = 48_000;

/// Every frame has its own value, so a frame tells its source offset.
fn ramp() -> Arc<[f32]> {
    (1..=FRAMES).map(|i| i as f32 / (4 * FRAMES) as f32).collect()
}

struct Rig {
    app: App,
    ctx: egui::Context,
    rx: Receiver<Cmd>,
}

/// `clip` selected on track 1 with a click. A louder clip overlaps it on track 2.
fn rig(tag: &str, clip: Clip) -> Rig {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    clear_canvas(&mut app);
    app.sample_rate = SR;
    app.backend.engine.set_sample_rate(SR);
    app.snap_on = false;
    app.assets.clear();
    for (name, data) in [("ramp", ramp()), ("loud", vec![0.9; 4 * FRAMES as usize].into())] {
        let id = app.assets.len() as u32;
        app.assets.push(Asset::audio(id, name.into(), format!("{name}.wav").into(), data, false));
    }
    app.arr = crate::arrange::Arrangement::new();
    app.arr.insert(0, 0, clip);
    app.arr.insert(1, 0, Clip::new(1, 0));
    app.push_project();
    // The engine gets what its manager thread would have applied.
    app.backend.engine.set_project(
        Arc::new(app.assets.iter().map(|a| a.data.clone()).collect()),
        Arc::new(app.arr.clone()),
        app.total_len(),
    );
    app.short_keys[MidiAction::idx(MidiAction::AuditionClip)] = Some(KeyBind::bare(egui::Key::J));
    frame_keys(&mut app, &ctx, vec![]);
    let at = label_center(&mut app, &ctx, "ramp").expect("the clip's name on the grid");
    click_pt(&mut app, &ctx, at);
    assert_eq!(app.sel_clips, [(0, 0, 0)], "the click selects the clip");
    // History starts on the first tick.
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]);
    let (tx, rx) = std::sync::mpsc::channel();
    app.backend.cmd_tx = tx;
    Rig { app, ctx, rx }
}

impl Rig {
    fn press(&mut self) {
        let ev = |pressed| egui::Event::Key {
            key: egui::Key::J, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE,
        };
        frame_keys(&mut self.app, &self.ctx, vec![ev(true)]);
        frame_keys(&mut self.app, &self.ctx, vec![ev(false)]);
    }

    /// Hand the sent commands to the engine. Only preview commands may appear.
    fn deliver(&mut self) {
        let e = &self.app.backend.engine;
        for c in self.rx.try_iter() {
            match c {
                Cmd::PreviewPlay { id, samples } => e.play_preview(id, samples),
                Cmd::PreviewStop { id: None } => e.stop_preview(),
                Cmd::PreviewStop { id: Some(id) } => e.stop_preview_id(id),
                Cmd::Seek { .. } | Cmd::PlayAll | Cmd::StopAll | Cmd::SetProject { .. } => {
                    panic!("an audition moves no transport and changes no project")
                }
                _ => {}
            }
        }
    }

    /// Press the key with the playhead at `at`: what the callback then plays,
    /// and the peak of the whole mix. Empty when nothing was started.
    fn hear(&mut self, at: u64) -> (Vec<f32>, f32) {
        let engine = self.app.backend.engine.clone();
        engine.seek_to(at);
        let mut block = crate::audio::test_output_pump(&engine, 500);
        // The callback has taken the seek before the key is pressed.
        block();
        let (arr, steps) = (self.app.arr.clone(), self.app.hist.undo_len());
        self.press();
        self.deliver();
        // Painting a frame closes this tap while the drum window is shut.
        engine.set_preview_output(true);
        let (mut out, mut part, mut peak) = (Vec::new(), Vec::new(), 0.0f32);
        while engine.preview_active() && (out.len() as u64) < 8 * FRAMES {
            peak = peak.max(block());
            engine.drain_preview_output(&mut part, 500);
            out.append(&mut part);
        }
        assert_eq!((engine.pos(), engine.transport_on()), (at, false), "the playhead stays");
        assert_eq!((&self.app.arr, self.app.hist.undo_len()), (&arr, steps), "the project stays");
        // What the app's tick does when a preview has run out.
        engine.take_preview_drained();
        engine.stop_preview();
        self.app.preview_playing = None;
        (out, peak)
    }
}

/// 1000 samples of silence, then source frames 6000 to 26000, from 10000 on.
fn trimmed() -> Clip {
    Clip { cut: 6_000, pre_pad: 1_000, play_len: Some(20_000), ..Clip::new(0, 9_000) }
}

#[test]
fn v3470_plays_the_trimmed_clip_from_the_playhead_and_nothing_else() {
    let mut r = rig("v3470-trim", trimmed());
    let src = ramp();
    for at in [10_000u64, 17_321, 29_999] {
        let (out, peak) = r.hear(at);
        assert!(r.app.status.starts_with("auditioning ramp from the playhead"), "{}", r.app.status);
        let want = &src[(at - 10_000 + 6_000) as usize..26_000];
        assert_eq!(out.first(), want.first(), "playhead {at}: the first frame is that source frame");
        assert_eq!(&out[..want.len()], want, "playhead {at}: to the clip's trimmed end");
        assert!(out[want.len()..].iter().all(|x| *x == 0.0), "playhead {at}: silent after it");
        assert!(peak < 0.3, "playhead {at}: the loud clip is not heard, peak {peak}");
    }
}

#[test]
fn v3470_gain_and_fades_are_heard() {
    let clip = Clip { gain: 0.5, fade_in: 4_000, fade_out: 2_000, ..trimmed() };
    let mut r = rig("v3470-gain", clip);
    let (out, _) = r.hear(11_000);
    for (i, k) in [(0u64, 0.25), (10_000, 1.0), (18_000, 0.5)] {
        let want = ramp()[(7_000 + i) as usize] * 0.5 * k;
        assert!((out[i as usize] - want).abs() < 1e-5, "frame {i}: {} != {want}", out[i as usize]);
    }
}

/// A stretched clip, and one that follows a tempo change, sound as they do in
/// the project.
#[test]
fn v3470_stretched_and_warped_clips_match_playback() {
    use crate::tempo::{Follow, TempoMap, TempoSection};
    let stretched = trimmed().stretch_right_to(60_000, FRAMES);
    // 120 bpm, then 60 bpm from bar 2 (sample 96000), inside the clip.
    let rhythm = Clip { follow: Follow::Rhythm, ..Clip::new(0, 70_000) };
    for (tag, clip, at) in [("v3470-stretch", stretched, 23_456u64), ("v3470-rhythm", rhythm, 110_000)] {
        let mut r = rig(tag, clip);
        let e = r.app.backend.engine.clone();
        if !clip.follow.is_time() {
            let one = TempoSection { start_bar: 0, bpm: 120, num: 4, den: 4, sub: 1 };
            let map = TempoMap::from_sections(vec![one, TempoSection { start_bar: 1, bpm: 60, ..one }], one);
            e.set_tempo_map(Some(Arc::new(map.compile(SR))));
        }
        // The project's own render of this one clip.
        let (_, whole) = e.render_selection(&[(0, 0, 0)]).expect("the clip renders");
        let (out, _) = r.hear(at);
        let want = &whole[(at - clip.pos) as usize..];
        let n = want.len().min(out.len());
        assert!(n > 20_000, "{tag}: {n} frames");
        for i in 0..n {
            assert!((out[i] - want[i]).abs() < 1e-5, "{tag}: frame {i}: {} != {}", out[i], want[i]);
        }
        // At 1:1 another source frame would be heard here.
        let plain = ramp()[(at - clip.data_start() + clip.cut) as usize];
        assert!((out[0] - plain).abs() > 1e-3, "{tag}: {} is the 1:1 frame", out[0]);
    }
}

#[test]
fn v3470_outside_the_sound_it_says_so_and_stays_silent() {
    // 1000 samples of silence on the left, and a silent tail after the source.
    let clip = Clip { cut: 40_000, pre_pad: 1_000, play_len: Some(20_000), ..Clip::new(0, 9_000) };
    let mut r = rig("v3470-outside", clip);
    for at in [0, 8_999, 9_500, 9_999, 18_000, 29_000, 200_000] {
        let (out, _) = r.hear(at);
        assert!(out.is_empty() && r.app.preview_playing.is_none(), "playhead {at}: no sound");
        assert_eq!(r.app.status, "audition: move the playhead onto the clip's sound first", "playhead {at}");
    }
    assert!(!r.hear(17_999).0.is_empty(), "its last frame is still in range");
    r.app.sel_clips = vec![(0, 0, 0), (1, 0, 0)];
    assert!(r.hear(12_000).0.is_empty());
    assert_eq!(r.app.status, "audition: select one audio clip first");
    r.app.sel_clips = vec![(0, 0, 0)];
    // A playing project plays on.
    let e = r.app.backend.engine.clone();
    e.seek_to(29_000);
    e.set_transport(true);
    r.press();
    r.deliver();
    assert_eq!(r.app.status, "audition: move the playhead onto the clip's sound first");
    assert!(!e.preview_active() && e.transport_on());
    e.set_transport(false);
}

/// Pressed while the project plays, or records: from the very next block the
/// output is the clip alone. Every sample of it is checked, so is the take.
#[test]
fn v3470_a_running_project_and_its_recording_go_on_unheard() {
    const N: usize = 500;
    // No take, a take of the input, and a take of track 2's own output.
    for take in [None, Some(0), Some(1)] {
        let recording = take.is_some();
        let mut r = rig("v3470-running", trimmed());
        let e = r.app.backend.engine.clone();
        let mut pump = crate::audio::test_io_pump(&e);
        // The input counts its frames. The monitor makes it heard, too.
        let mut fed = 0usize;
        let mut block = || {
            let input = (fed..fed + N).map(|i| (i + 1) as f32 / (1 << 20) as f32).collect();
            fed += N;
            (fed, pump(input))
        };
        let at = 12_000u64;
        e.seek_to(at - 1_000);
        e.set_recording(recording);
        e.ensure_dev_bufs();
        e.set_rec_preview(1, true);
        if let Some(t) = take {
            e.start_rec(t);
        }
        e.set_transport(true);
        block();
        assert!(block().1.iter().all(|x| *x > 0.5), "the loud clip is heard");
        assert_eq!(e.pos(), at);
        let (arr, steps) = (r.app.arr.clone(), r.app.hist.undo_len());
        r.press();
        r.deliver();
        assert!(r.app.status.starts_with("auditioning ramp from the playhead"), "{}", r.app.status);

        let want = &ramp()[8_000..26_000];
        let mut heard = Vec::new();
        while e.preview_active() {
            heard.extend(block().1);
            assert!(heard.len() <= want.len() + N, "it ends with the clip");
        }
        for (i, got) in heard.iter().enumerate() {
            let want = want.get(i).copied().unwrap_or(0.0);
            assert!((got - want).abs() < 1e-6, "take {take:?}: frame {i} is {got}, not {want}");
        }
        assert!(heard.len() >= want.len());
        assert!(e.transport_on() && e.recording() == recording, "both go on");
        assert_eq!(e.pos(), at + heard.len() as u64, "the playhead moved as it always does");
        assert_eq!((&r.app.arr, r.app.hist.undo_len()), (&arr, steps), "the project stays");

        // The project comes back without a jump.
        let back = block().1;
        assert!(back[0].abs() < 1e-6 && back[N - 1] > 0.5, "{} .. {}", back[0], back[N - 1]);
        let (fed, full) = block();
        assert!(full.iter().all(|x| *x > 0.5), "and is heard in full");
        if let Some(t) = take {
            let (from, mixed, _) = e.copy_take(t);
            let input = e.copy_dev_take(t, 0);
            let data = if t == 0 { &input } else { &mixed };
            assert_eq!((from, data.len()), (at - 1_000, fed), "take {t} is unbroken");
            for (i, x) in data.iter().enumerate().skip(N) {
                let whole = if t == 0 { *x == (i + 1) as f32 / (1 << 20) as f32 } else { *x > 0.5 };
                assert!(whole, "take {t}: frame {i} is {x}");
            }
            e.set_recording(false);
        }
        e.set_transport(false);
    }
}

/// Once it is over, the project and the metronome sound as if it never was.
#[test]
fn v3470_afterwards_the_running_project_is_sample_identical() {
    let run = |audition: bool| {
        let mut r = rig("v3470-after", trimmed());
        let e = r.app.backend.engine.clone();
        crate::audio::drain_project_cmd(&e, Cmd::SetMetro { on: true, bpm: 120, sub: 4, num: 4 });
        let mut pump = crate::audio::test_io_pump(&e);
        e.seek_to(20_000);
        e.set_transport(true);
        let mut out = pump(vec![0.0; 500]);
        if audition {
            r.press();
            r.deliver();
            assert!(e.preview_active());
        }
        for _ in 0..120 {
            out.extend(pump(vec![0.0; 500]));
        }
        assert!(!e.preview_active());
        e.set_transport(false);
        out
    };
    let (with, without) = (run(true), run(false));
    // The audition takes 9500 frames, rounded up to a block, then the fade.
    for i in 11_000..without.len() {
        assert!((with[i] - without[i]).abs() < 1e-6, "frame {i}: {} != {}", with[i], without[i]);
    }
}

/// Stopped early while the project plays, the project is heard again.
#[test]
fn v3470_stopping_it_brings_the_running_project_back() {
    let mut r = rig("v3470-back", trimmed());
    let e = r.app.backend.engine.clone();
    let mut block = crate::audio::test_output_pump(&e, 500);
    e.seek_to(12_000);
    e.set_transport(true);
    block();
    r.press();
    r.deliver();
    assert!(block() < 0.3, "only the clip");
    r.press();
    r.deliver();
    assert_eq!(r.app.status, ECHO_PREVIEW_STOPPED);
    block();
    assert!(block() > 0.5 && e.transport_on(), "the project again");
    // A rack preview still plays on top of a running project.
    r.app.preview_asset(0);
    r.deliver();
    assert!(block() > 0.5, "the project stays audible under a rack preview");
    e.set_transport(false);
}

#[test]
fn v3470_the_same_key_stops_it_and_the_rack_preview_is_its_own() {
    let mut r = rig("v3470-stop", trimmed());
    let e = r.app.backend.engine.clone();
    e.seek_to(12_000);
    for deselect in [false, true] {
        r.press();
        r.deliver();
        assert!(e.preview_active() && r.app.preview_playing.is_some());
        if deselect {
            r.app.sel_clips.clear();
        }
        r.press();
        r.deliver();
        assert!(!e.preview_active() && r.app.preview_playing.is_none(), "stopped, deselected: {deselect}");
        assert_eq!(r.app.status, ECHO_PREVIEW_STOPPED);
    }
    // The rack row plays the whole file from its start, also over an audition.
    r.app.sel_clips = vec![(0, 0, 0)];
    r.press();
    r.app.preview_asset(0);
    r.deliver();
    assert_eq!(e.preview_snapshot()[0].2[..], ramp()[..], "the rack preview is unchanged");
    assert_eq!(r.app.preview_playing.as_deref(), Some("ramp.wav"));
    // And the key then starts the clip, it does not stop the rack preview.
    r.press();
    r.deliver();
    assert_eq!(e.preview_snapshot()[0].2[0], ramp()[8_000]);
}

/// v3480: the strip targets the selected placement, not the rack file or transport.
#[test]
fn v3480_play_from_playhead_toggles_only_this_clip() {
    let mut r = rig("v3480-tool", trimmed());
    let e = r.app.backend.engine.clone();
    e.seek_to(17_321);
    let play = "Play from playhead";
    let stop = "Stop audition";
    let at = |r: &mut Rig, label: &str| {
        label_center(&mut r.app, &r.ctx, label).unwrap_or_else(|| panic!("missing clip tool: {label}"))
    };
    // The optional sample play button uses the rack action, not this tool.
    r.app.sample_header_tools.insert("audition".into());
    let p = at(&mut r, "play");
    click_pt(&mut r.app, &r.ctx, p);
    r.deliver();
    assert_eq!(e.preview_snapshot()[0].2[..], ramp()[..]);
    assert_eq!(r.app.preview_playing.as_deref(), Some("ramp.wav"));
    let p = at(&mut r, play);
    let tip = "Play only this clip from the playhead to its end. Playback and recording continue underneath.";
    assert!(hover_until_tip(&mut r.app, &r.ctx, p, &[tip]).iter().any(|s| s == tip));
    click_pt(&mut r.app, &r.ctx, p);
    r.deliver();
    let voices = e.preview_snapshot();
    assert_eq!(voices.len(), 1);
    assert_eq!(voices[0].1, crate::audio::PREVIEW_ALONE);
    assert_eq!(voices[0].2[..], ramp()[13_321..26_000]);
    assert!(r.app.status.starts_with("auditioning ramp from the playhead"), "{}", r.app.status);
    // Switching selection does not give the other clip a spurious Stop button.
    r.app.select_one((1, 0, 0));
    at(&mut r, play);
    r.app.select_one((0, 0, 0));
    let p = at(&mut r, stop);
    let tip = "Stop auditioning this clip";
    assert!(hover_until_tip(&mut r.app, &r.ctx, p, &[tip]).iter().any(|s| s == tip));
    click_pt(&mut r.app, &r.ctx, p);
    r.deliver();
    assert!(!e.preview_active() && r.app.preview_playing.is_none());
    assert_eq!(r.app.status, ECHO_PREVIEW_STOPPED);
    assert_eq!((e.pos(), e.transport_on()), (17_321, false));
    at(&mut r, play);
}

/// The table of the last release keeps every key, and the new slot is empty.
#[test]
fn v3470_saved_keys_survive_the_new_action() {
    let mut old: Vec<Option<String>> = vec![None; 116];
    (old[0], old[115]) = (Some("Ctrl+J".into()), Some("Ctrl+P".into()));
    let keys = load_short_keys(&old);
    assert_eq!(keys[0].map(KeyBind::label).as_deref(), Some("Ctrl+J"));
    assert_eq!(keys[115].map(KeyBind::label).as_deref(), Some("Ctrl+P"));
    assert_eq!(keys[MidiAction::idx(MidiAction::AuditionClip)], None);
}
