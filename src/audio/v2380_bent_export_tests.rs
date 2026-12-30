// v2380 (card t_7669e487): an export bends notes as audio, on private copies of
// the instrument, and never sends a hosted plugin the curve or a glide.

/// A pattern of (key, start, length, curve in (part of the note, cents)) notes.
/// 120 BPM at 48 kHz: 50 samples a tick.
#[allow(clippy::type_complexity)]
fn v2380_pattern(notes: &[(u8, u32, u32, &[(f32, f32)])]) -> Pattern {
    let mut p = Pattern::new(120);
    p.len_ticks = 480 * 10;
    for &(note, start, len, curve) in notes {
        let bend = (!curve.is_empty()).then_some(p.note_bends.len() as u32);
        p.note_bends.extend(bend.map(|_| NoteBend::new(curve.iter().copied())));
        p.notes.push(Note { ch: 0, note, vel: 100, press: 0, start, len, bend });
    }
    p
}

/// `p` at sample `pos` of track 1, played by `e`.
fn v2380_song(e: Arc<dyn crate::vsthost::StageEntry>, p: Pattern, pos: u64) -> Arc<Engine> {
    let engine = Engine::new();
    engine.set_sample_rate(48_000);
    let mut arr = crate::arrange::Arrangement::new();
    arr.insert(0, 0, Clip::new(0, pos));
    // A pattern has an empty audio slot beside it, as in the app.
    engine.set_project(Arc::new(vec![Arc::from([])]), Arc::new(arr), pos + p.len_samples(48_000));
    engine.set_midi_assets(Arc::new(vec![Some(Arc::new(p))]));
    engine.set_track_synth(0, Some(Arc::new(SynthHandle::Vst(e))));
    engine
}

/// Sine of `key` from its first sample.
fn v2380_sine(key: u8, level: f64, len: usize) -> Vec<f32> {
    let hz = 440.0 * ((key as f64 - 69.0) / 12.0).exp2();
    (0..len).map(|i| (level * (std::f64::consts::TAU * hz * i as f64 / 48_000.0).sin()) as f32).collect()
}

/// The fixtures play one plain sine per key: a VST3 with several voices, and
/// three plugins with one, where a new note cuts off the last.
#[test]
fn v2380_export_bends_one_note_over_a_held_one() {
    const HELD: u8 = 50;
    const BENT: u8 = 69;
    let curve = [(0.0, 0.0), (0.1, 0.0), (0.3, 1200.0), (0.4, 1200.0), (0.7, -2400.0), (0.8, -2400.0), (1.0, 0.0)];
    // Whole plugin blocks: the VST3 fixture starts a note with its block.
    let (pos, on, len) = (24_064, 51_200, 89_600);
    let mut plugins = vec![("VST3".into(), 0.15, v1650_open(crate::vsthost::VstKind::V3))];
    plugins.extend(V1890_FORMATS.map(|f| (format!("{f:?}"), 0.5, v1890_open(f))));
    for (name, level, plugin) in plugins {
        let p = v2380_pattern(&[(HELD, 0, 3840, &[]), (BENT, 1024, 1792, &curve)]);
        let nb = p.note_bends[0].clone();
        let e = v2380_song(plugin, p, pos as u64);
        let mix = e.render_project().expect("content");
        let stem = e.render_track(0).expect("content");
        let (from, part) = e.render_selection(&[(0, 0, 0)]).expect("content");
        assert_eq!(from, pos as u64);
        for (what, y) in [("mix", &mix[pos..]), ("stem", &stem[pos..]), ("selection", &part[..])] {
            // Take the held note away, as it would sound alone: what is left
            // is the bent note.
            let held = v2380_sine(HELD, level, 192_000);
            let rest: Vec<f32> = y.iter().zip(&held).map(|(y, h)| y - h).collect();
            let alone = v1890_peak(&rest[..on]).max(v1890_peak(&rest[on + len + 600..191_000]));
            assert!(alone < 1e-3, "{name} {what}: the held note plays on, in tune and in time: off by {alone}");
            let bent = &rest[on..on + len - 600];
            let peak = v1890_peak(bent) as f64;
            assert!((peak / level - 1.0).abs() < 0.02, "{name} {what}: the bent note at its own level: {peak}");
            let first = v1890_off(&bent[..4_000], &v2380_sine(BENT, level, 4_000));
            assert!(first < 2e-3, "{name} {what}: it starts on its sample: off by {first}");
            let (mut worst, mut low, mut high, mut n) = (0.0f64, 0.0f64, 0.0f64, 0);
            for w in v1930_crossings(bent).windows(2) {
                let got = 1200.0 * (48_000.0 / (w[1] - w[0]) / 440.0).log2();
                let want = nb.cents_at(((w[0] + w[1]) / 2.0 / len as f64) as f32) as f64;
                worst = worst.max((got - want).abs());
                (low, high, n) = (low.min(got), high.max(got), n + 1);
            }
            eprintln!("v2380 {name} {what}: {n} cycles, worst {worst:.2} cents, {low:.0}..{high:.0}");
            assert!(worst < 5.0 && n > 500, "{name} {what}: follows its curve: {worst:.1} cents off, {n} cycles");
            assert!(low < -2395.0 && high > 1195.0, "{name} {what}: reached {low:.0} and {high:.0}");
        }
    }
}

/// The w6 fixture under a name of its own, and what its newest copy was sent.
/// After an export that is the copy that plays the track.
fn v2380_counter(name: &str) -> (Arc<dyn crate::vsthost::StageEntry>, impl Fn(i32) -> isize) {
    let file = if cfg!(windows) { "w6-vst2.dll" } else { "w6-vst2.so" };
    let dir = std::env::temp_dir().join(format!("sp-v2380-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(file);
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("w6").join(file);
    std::fs::copy(fixture, &path).unwrap();
    let e = crate::vsthost::open(&path, crate::vsthost::VstKind::V2, 48_000, None).expect("w6 fixture").entry;
    let ask = e.clone();
    (e, move |op| ask.as_any().downcast_ref::<crate::vsthost::RtStageEntry>().unwrap().v2_probe(op))
}

#[test]
fn v2380_export_sends_no_wheel_for_a_curve_or_a_glide() {
    let curve = [(0.0, -2400.0), (1.0, 2400.0)];
    let drawn = v2380_pattern(&[(60, 480, 960, &curve), (55, 0, 1920, &[])]);
    let mut glide = v2380_pattern(&[(60, 480, 960, &[]), (55, 0, 240, &[])]);
    glide.bend_segs = vec![BendSeg { t0: 480, v0: 0.0, t1: 900, v1: 12.0, curve: 0.0 }];
    glide.bake_bends();
    // Drawing a curve in the roll also raises the track's range to its depth.
    for (what, p, range) in [("curve", drawn.clone(), 2), ("raised", drawn, 24), ("glide", glide, 2)] {
        let (plugin, sent) = v2380_counter(what);
        plugin.set_bend_range(range);
        v2380_song(plugin, p, 0).render_project().expect("content");
        eprintln!(
            "v2380 {what}: last wheel message + 1 = {}, RPN 0 sent {} times, last range {}",
            sent(9003), sent(9000), sent(9001)
        );
        assert_eq!(sent(9003), 0, "{what}: no wheel message");
        assert_eq!((sent(9000), sent(9001)), (1, 2), "{what}: RPN 0 only when it opens, and not for the curve");
        assert_eq!(sent(9007), 1, "{what}: it plays the plain note");
    }
}

#[test]
fn v2380_export_keeps_recorded_expression() {
    let mut p = v2380_pattern(&[(60, 480, 960, &[(0.0, 0.0), (1.0, 700.0)]), (55, 0, 1920, &[])]);
    // Inside the bent note, where the curve used to push the wheel aside.
    p.bends = vec![Bend { ch: 0, val: st_to_bend(1.0), at: 700 }];
    p.ccs = vec![Cc { ch: 0, num: 64, val: 127, at: 100 }, Cc { ch: 0, num: 64, val: 0, at: 800 }];
    p.polys = vec![Poly { ch: 0, note: 60, val: 50, at: 750 }];
    let (plugin, sent) = v2380_counter("recorded");
    v2380_song(plugin, p, 0).render_project().expect("content");
    let wheel = crate::vsthost::bend_rescale(st_to_bend(1.0), 2) as isize;
    assert_eq!(sent(9003), wheel + 1, "the recorded wheel, at the track's range");
    assert_eq!(sent(9001), 2, "which the curve does not widen");
    assert_eq!((sent(9004), sent(9006)), (1, 50), "aftertouch");
    assert_eq!(sent(9016 + 6), 1, "pedal up");
}

/// A recorded wheel moves the pitch as far as it does without the curve, however
/// the curve has raised the live plugin's range (RPN 0).
#[test]
fn v2380_a_deep_curve_leaves_the_recorded_wheel_alone() {
    let song = |curve: &[(f32, f32)], st: f32| {
        let mut p = v2380_pattern(&[(60, 480, 960, curve), (55, 0, 1920, &[])]);
        p.bends = vec![Bend { ch: 0, val: st_to_bend(st), at: 700 }];
        p
    };
    let export = |name: &str, p: Pattern, raise: &dyn Fn(&dyn crate::vsthost::StageEntry)| {
        let (plugin, sent) = v2380_counter(name);
        raise(&*plugin);
        v2380_song(plugin, p, 0).render_project().expect("content");
        let (wheel, range) = (sent(9003) - 1, sent(9001));
        let st = (wheel - 8192) as f64 / 8191.0 * range as f64;
        eprintln!("v2380 {name}: wheel {wheel}, range {range}: {st:.3} st");
        (wheel, range, st)
    };
    let deep: &[(f32, f32)] = &[(0.0, 0.0), (1.0, 2400.0)];
    for (range, st) in [(2, 1.0), (12, 1.0), (12, 5.0), (12, -11.5)] {
        let name = |what: &str| format!("wheel-{what}-{range}-{st}");
        let plain = export(&name("plain"), song(&[], st), &|e| e.set_bend_range(range));
        assert!(plain.1 == range as isize && (plain.2 - st as f64).abs() < 0.003, "{plain:?}");
        let drawn = export(&name("drawn"), song(deep, st), &|e| {
            e.set_bend_range(range);
            e.set_bend_range(24);
        });
        let played = export(&name("played"), song(deep, st), &|e| {
            e.set_bend_range(range);
            e.process_with_midi(&[0.0; 512], &mut [0.0; 512], &[(0, curve_wire(0, 24.0))]);
            assert_eq!(e.bend_range(), 24, "live playback widens the range");
        });
        for (what, got) in [("drawing", drawn), ("playing", played)] {
            assert!((got.2 - plain.2).abs() < 0.003, "after {what} the curve: {got:?}, not {plain:?}");
            assert!(got.1 <= range as isize, "after {what} the curve: its range is not announced: {got:?}");
        }
    }
    // A range the curve did not set is the user's.
    let picked = export("wheel-picked", song(deep, 1.0), &|e| e.set_bend_range(5));
    assert!(picked.1 == 5 && (picked.2 - 1.0).abs() < 0.001);
}

/// Scripts keep their own exact bend.
#[test]
fn v2380_script_export_is_unchanged() {
    let piano = || {
        let r = crate::synth::Registry::open(crate::synth::default_dir());
        r.create_instance("piano", 48_000.0, &[]).expect("bundled piano")
    };
    let p = v2380_pattern(&[(60, 0, 960, &[(0.0, 0.0), (1.0, 700.0)]), (55, 0, 960, &[])]);
    let mut ev = Vec::new();
    stage_midi_events(&p, &Clip::new(0, 0), 48_000, crate::tempo::TickCtx::legacy(), &mut ev);
    assert!(ev.iter().any(|e| e.1 == KIND_CURVE));
    let len = p.len_samples(48_000) as usize;
    let mut want = vec![0.0; len];
    render_midi_events(&piano(), &mut ev, 0, len, &mut want);
    let e = v2380_song(v1890_open(V1890::Program), p, 0);
    e.set_track_synth(0, Some(Arc::new(SynthHandle::Script(piano()))));
    let got = e.render_project().expect("content");
    assert!(v1890_peak(&want) > 0.01 && v1890_off(&got, &want) < 1e-6);
}

// ---- the parts below need v2380's own module ----

use super::bent_note::BentNote as V2380Note;
use super::bent_track::BentTrack;

/// Render the bent notes of `clips` on [`V1930Synth`]s, `lat` samples late.
/// Returns the audio and the copies.
fn v2380_render(clips: &[(&Pattern, Clip)], lat: usize, len: usize) -> (Vec<f32>, Vec<Arc<V1930Synth>>) {
    let copies = std::cell::RefCell::new(Vec::new());
    let open = || {
        let copy = Arc::new(V1930Synth::new(lat, 4_800));
        copies.borrow_mut().push(copy.clone());
        Some(copy as Arc<dyn crate::vsthost::StageEntry>)
    };
    let track = BentTrack::new(clips, 48_000, crate::tempo::TickCtx::legacy());
    let mut out = vec![0.0; len];
    let tp = |_| crate::vsthost::HostTransport::idle();
    let failed = track.render(&track.bent(), &open, &mut Some(Shifter::Tape), &tp, 0, &mut out);
    assert_eq!(failed, []);
    (out, copies.into_inner())
}

/// The same two checks for the copy that plays the bent note.
#[test]
fn v2380_the_bent_notes_copy_hears_the_recording_and_no_curve() {
    for recorded in [false, true] {
        let mut p = v2380_pattern(&[(60, 480, 960, &[(0.0, -2400.0), (1.0, 2400.0)]), (55, 0, 1920, &[])]);
        if recorded {
            p.bends = vec![Bend { ch: 0, val: st_to_bend(1.0), at: 700 }];
            p.ccs = vec![v2380_cc(100, 64, 127), v2380_cc(800, 64, 0)];
            p.polys = vec![Poly { ch: 0, note: 60, val: 50, at: 750 }, Poly { ch: 0, note: 55, val: 9, at: 760 }];
        }
        let (plugin, sent) = v2380_counter(if recorded { "copy-recorded" } else { "copy" });
        let clips = [(&p, Clip::new(0, 0))];
        let track = BentTrack::new(&clips, 48_000, crate::tempo::TickCtx::legacy());
        plugin.set_bend_range(24); // as drawing the curve does
        let controls = track.plain(&track.bent());
        let open = || super::spawn_entry_export(&*plugin, 48_000, &controls, 24);
        let tp = |_| crate::vsthost::HostTransport::idle();
        let mut out = vec![0.0; 240_000];
        assert_eq!(track.render(&track.bent(), &open, &mut Some(Shifter::Voiced), &tp, 0, &mut out), []);
        assert_eq!((sent(9000), sent(9001)), (1, 2), "RPN 0 only when it opens, with the track's own range");
        if recorded {
            // The first take has no pitch, so tape plays the note again.
            assert_eq!(sent(9007), 2);
            let wheel = crate::vsthost::bend_rescale(st_to_bend(1.0), 2) as isize;
            assert_eq!(sent(9003), wheel + 1);
            assert_eq!((sent(9004), sent(9005), sent(9006)), (2, 60, 50), "its own aftertouch only");
        } else {
            assert_eq!((sent(9003), sent(9007)), (0, 2), "no wheel message");
        }
    }
}

fn v2380_cc(at: u32, num: u8, val: u8) -> Cc {
    Cc { ch: 0, num, val, at }
}

#[test]
fn v2380_pedal_and_glide_carry_over_from_an_earlier_clip() {
    // The first clip has no note: it leaves a glide at +5 st, a pedal and a
    // level behind.
    let mut first = v2380_pattern(&[]);
    first.bend_segs = vec![BendSeg { t0: 0, v0: 0.0, t1: 480, v1: 5.0, curve: 0.0 }];
    first.ccs = vec![v2380_cc(100, 64, 127), v2380_cc(200, 7, 64)];
    first.bake_bends();
    let second = v2380_pattern(&[(72, 480, 960, &[])]);
    let pos = first.len_samples(48_000);
    // In any order: lanes are not sorted by time.
    let clips = [(&second, Clip::new(1, pos)), (&first, Clip::new(0, 0))];
    let track = BentTrack::new(&clips, 48_000, crate::tempo::TickCtx::legacy());
    assert_eq!(track.bent(), [(0, 0)]);
    let plain: Vec<u8> = track.plain(&track.bent()).iter().map(|e| e.1).collect();
    assert_eq!(plain, [1, 1], "the plugin itself gets the controllers and nothing else");

    let (y, copies) = v2380_render(&clips, 700, pos as usize + 240_000);
    let on = pos as usize + 24_000;
    assert_eq!(v1890_peak(&y[..on]), 0.0);
    for at in [1_000, 24_000, 47_000] {
        let got = v1930_st(&y, on + at, 72);
        assert!((got - 5.0).abs() < 0.05, "{got:.3} st at {at}");
    }
    let level = v1890_peak(&y[on..]);
    assert!((level - 64.0 / 127.0).abs() < 0.01, "level {level}");
    let heard: Vec<_> = copies[0].heard().into_iter().filter(|m| m.0 < 0).map(|m| m.1).collect();
    eprintln!("v2380 carried over: {:.3} st held, before the note {heard:?}", v1930_st(&y, on + 24_000, 72));
    assert_eq!(heard, [[0xB0, 64, 127], [0xB0, 7, 64]], "before the note, and no wheel");
}

type V2380Open = Box<dyn Fn() -> Arc<dyn crate::vsthost::StageEntry>>;
thread_local! {
    /// Opens the copies of an export on this thread, so a pin can see what each
    /// one is sent.
    pub(super) static V2380_COPY: std::cell::RefCell<Option<V2380Open>> = const { std::cell::RefCell::new(None) };
}

/// Run `export` on [`V1930Synth`]s. Returns what each copy was sent, in the
/// order they were opened; the last one plays the track.
fn v2380_heard<R>(export: impl FnOnce() -> R) -> (R, Vec<Vec<[u8; 3]>>) {
    let copies = Arc::new(std::sync::Mutex::new(Vec::new()));
    let kept = copies.clone();
    V2380_COPY.set(Some(Box::new(move || {
        let copy = Arc::new(V1930Synth::new(0, 4_800));
        kept.lock().unwrap().push(copy.clone());
        copy
    })));
    let got = export();
    V2380_COPY.set(None);
    let copies = copies.lock().unwrap();
    let heard = copies.iter().map(|c| c.state.lock().unwrap().msgs.iter().map(|m| m.1).collect());
    (got, heard.collect())
}

/// A real selection export. The first clip leaves a glide at +5 st, a pedal and
/// a level on, the second has the note, the third changes the controllers again.
/// What is selected counts, and nothing else: a selection never plays clips that
/// are not in it.
#[test]
fn v2380_a_selection_carries_glide_and_pedal_between_its_clips() {
    const KEY: u8 = 70; // not one that `Shifter::pick` plays
    let mut first = v2380_pattern(&[]);
    first.bend_segs = vec![BendSeg { t0: 0, v0: 0.0, t1: 480, v1: 5.0, curve: 0.0 }];
    first.ccs = vec![v2380_cc(0, 64, 127), v2380_cc(0, 7, 64)];
    first.bake_bends();
    let second = v2380_pattern(&[(KEY, 480, 960, &[])]);
    let mut third = v2380_pattern(&[]);
    third.ccs = vec![v2380_cc(0, 64, 0), v2380_cc(0, 7, 32)];
    let bar = first.len_samples(48_000);

    let engine = v2380_song(Arc::new(V1930Synth::new(0, 4_800)), first.clone(), 0);
    let mut arr = crate::arrange::Arrangement::new();
    (0..3).for_each(|i| arr.insert(0, 0, Clip::new(i, i as u64 * bar)));
    engine.set_project(Arc::new(vec![Arc::from([]); 3]), Arc::new(arr), 3 * bar);
    engine.set_midi_assets(Arc::new([first, second, third].map(|p| Some(Arc::new(p))).to_vec()));

    let on = [0x90, KEY, 100];
    let controls = |msgs: &[[u8; 3]]| -> Vec<[u8; 3]> {
        msgs.iter().filter(|m| !matches!(m[0] & 0xF0, 0x80 | 0x90)).copied().collect()
    };
    let (pedal, level) = ([0xB0, 64, 127], [0xB0, 7, 64]);
    for picked in [&[0, 1, 2][..], &[0, 1], &[1, 2], &[1]] {
        let items: Vec<_> = picked.iter().map(|c| (0, 0, *c)).collect();
        let ((from, y), heard) = v2380_heard(|| engine.render_selection(&items).expect("content"));
        assert_eq!(from, picked[0] as u64 * bar);
        let at = (bar - from) as usize + 24_000;
        let (st, peak) = (v1930_st(&y, at + 24_000, KEY), v1890_peak(&y[at + 10_000..at + 40_000]));
        let track = heard.last().unwrap();
        eprintln!("v2380 clips {picked:?}: {st:.3} st, level {peak:.3}, {} copies, track hears {track:?}", heard.len());
        assert!(v1890_peak(&y[..at]) == 0.0 && v1890_peak(&y[at..at + 200]) > 0.1, "it starts on its sample");
        assert!(heard.iter().flatten().all(|m| m[0] & 0xF0 != 0xE0), "no wheel, and so no glide as MIDI");

        let mut all = Vec::new();
        if picked.contains(&0) {
            all.extend([level, pedal]);
        }
        if picked.contains(&2) {
            all.extend([[0xB0, 7, 32], [0xB0, 64, 0]]);
        }
        assert_eq!(controls(track), all, "the track's copy hears each selected controller once");
        if picked.contains(&0) {
            assert!((st - 5.0).abs() < 0.05, "the glide is held: {st:.3} st");
            assert!((peak - 64.0 / 127.0).abs() < 0.01, "and so is the level: {peak}");
            assert_eq!(heard.len(), 2, "one copy for the bent note, one for the track");
            assert!(!track.contains(&on), "the track's copy does not play it as well");
            // One take, or a second one if the note goes to tape.
            for take in heard[0].split_inclusive(|m| *m == on).filter(|t| t.contains(&on)) {
                let mut before = controls(take);
                before.sort_unstable();
                assert_eq!(before, [level, pedal], "before the note, and nothing from the third clip");
            }
            let probes = heard.iter().flatten().filter(|m| **m == [0x90, 36, 100]).count();
            assert_eq!(probes, 1, "the shifter is picked once");
        } else {
            assert!(st.abs() < 0.05 && (peak - 1.0).abs() < 0.01, "nothing from outside: {st:.3} st, {peak}");
            assert_eq!(heard.len(), 1, "no note is bent");
        }
    }
}

/// One job asks each instrument once, whatever it exports and however many
/// tracks play it.
#[test]
fn v2380_a_job_picks_the_shifter_once_per_instrument() {
    let p = v2380_pattern(&[(70, 480, 960, &[(0.0, 0.0), (1.0, 700.0)]), (71, 1920, 960, &[(0.0, 0.0), (1.0, -700.0)])]);
    let shared: Arc<SynthHandle> = Arc::new(SynthHandle::Vst(Arc::new(V1930Synth::new(0, 4_800))));
    let engine = v2380_song(Arc::new(V1930Synth::new(0, 4_800)), p.clone(), 0);
    let mut arr = crate::arrange::Arrangement::new();
    (0..3).for_each(|t| arr.insert(t, 0, Clip::new(0, 0)));
    engine.set_project(Arc::new(vec![Arc::from([])]), Arc::new(arr), p.len_samples(48_000));
    engine.set_track_synth(1, Some(shared.clone()));
    engine.set_track_synth(2, Some(shared));
    let (_, heard) = v2380_heard(|| {
        let job = engine.offline_render(engine.published_offline_project()).prepare();
        job.render_project().expect("content");
        (0..3).for_each(|t| assert!(job.render_track(t).is_some()));
        job.render_selection(&[(0, 0, 0), (1, 0, 0), (2, 0, 0)]).expect("content");
    });
    let count = |key| heard.iter().flatten().filter(|m| **m == [0x90, key, 100]).count();
    eprintln!("v2380 job: {} copies, {} picks, {} takes of one note", heard.len(), count(36), count(70));
    assert_eq!(count(36), 2, "two instruments on three tracks");
    assert!(count(70) >= 9, "three tracks, three exports");
}

#[test]
fn v2380_a_later_controller_never_reaches_an_earlier_note() {
    let up: &[(f32, f32)] = &[(0.0, 200.0), (1.0, 200.0)];
    // The first note hears the level drop at tick 1000. The second starts
    // before that. The third starts after everything.
    let mut p = v2380_pattern(&[(60, 0, 1440, up), (67, 480, 960, up), (72, 2400, 480, up)]);
    p.ccs = vec![v2380_cc(1000, 7, 32), v2380_cc(1000, 64, 127)];
    let (y, copies) = v2380_render(&[(&p, Clip::new(0, 0))], 0, 240_000);
    assert_eq!(copies.len(), 2, "one more copy for the overlap, none for the third note");
    // The second note, alone on its copy: no level and no pedal before it starts.
    let heard = copies[1].heard();
    eprintln!("v2380 second note's copy: {heard:?}");
    assert_eq!(heard[0], (0, [0x90, 67, 100]), "nothing from later in the song comes first");
    assert_eq!(heard.iter().filter(|m| m.1 == [0xB0, 64, 127]).count(), 1, "the pedal comes at its time");
    let both = v1890_peak(&y[26_000..49_000]);
    assert!(both > 1.9, "both at full level until the drop: {both}");
    let after = v1890_peak(&y[51_000..71_000]);
    assert!((after - 2.0 * 32.0 / 127.0).abs() < 0.03, "both drop: {after}");
    let third = v1890_peak(&y[120_000..143_000]);
    assert!((third - 32.0 / 127.0).abs() < 0.01, "the third keeps it: {third}");
}

#[test]
fn v2380_which_notes_are_bent() {
    // Glide to +5 st, held. A flat curve stands in for it on one note, and a
    // recorded wheel ends it.
    let flat: &[(f32, f32)] = &[(0.0, 0.0), (1.0, 0.0)];
    let mut p = v2380_pattern(&[
        (60, 0, 240, &[]),
        (60, 300, 240, &[]),
        (60, 600, 240, flat),
        (60, 900, 240, &[]),
        (60, 1300, 240, &[]),
    ]);
    p.bend_segs = vec![BendSeg { t0: 240, v0: 0.0, t1: 480, v1: 5.0, curve: 0.0 }];
    p.bends = vec![Bend { ch: 0, val: 8192, at: 1200 }];
    p.notes.push(Note { ch: 3, ..p.notes[1] });
    p.bake_bends();
    let clips = [(&p, Clip::new(0, 0))];
    let track = BentTrack::new(&clips, 48_000, crate::tempo::TickCtx::legacy());
    assert_eq!(track.bent(), [(0, 1), (0, 3)], "the glide and what it holds, on its channel");
    let plain = track.plain(&track.bent());
    let keys = |kind| plain.iter().filter(|e| e.1 == kind).count();
    assert_eq!((keys(3), keys(0), keys(5), keys(KIND_CURVE)), (4, 4, 1, 0), "the other notes and the recorded wheel");
}

/// D5: without a copy a note plays unbent. It is never lost.
#[test]
fn v2380_without_a_copy_notes_play_unbent() {
    let p = v2380_pattern(&[(60, 0, 480, &[(0.0, 0.0), (1.0, 700.0)])]);
    let clips = [(&p, Clip::new(0, 0))];
    let track = BentTrack::new(&clips, 48_000, crate::tempo::TickCtx::legacy());
    let bent = track.bent();
    let tp = |_| crate::vsthost::HostTransport::idle();
    let failed = track.render(&bent, &|| None, &mut None, &tp, 0, &mut [0.0; 512]);
    assert_eq!(failed, bent);
    assert_eq!(track.plain(&[]), [(0, 3, 0, 60, 100), (24_000, 0, 0, 60, 0)]);
    assert!(V2380Note::new(&p, &Clip::new(0, 0), 1, 48_000, crate::tempo::TickCtx::legacy()).is_none());
}
