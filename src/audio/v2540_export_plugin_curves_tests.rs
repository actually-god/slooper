// v2540 (card t_9ad74c84): curves on the parameters of hosted plugins, of a shared
// instrument and of bent notes, in an export.

/// Add a straight curve over `len` samples on track `t`.
fn v2540_curve(e: &Engine, t: usize, target: &str, at: u64, (from, to): (f32, f32), len: i64) {
    use crate::automation::{Automation, Node};
    let (mut assets, mut arr) = ((*e.assets()).clone(), (*e.arrangement()).clone());
    let mut autos = (*e.auto_assets()).clone();
    autos.resize(assets.len(), None);
    let nodes = vec![Node { t: 0, v: from, c: 0.0 }, Node { t: len, v: to, c: 0.0 }];
    autos.push(Some(Arc::new(Automation { target: target.into(), len_samples: len, nodes })));
    assets.push(Arc::from([]));
    let lane = arr.add_lane(t);
    arr.insert(t, lane, Clip::new(assets.len() as u32 - 1, at));
    e.set_project(Arc::new(assets), Arc::new(arr), e.proj_len());
    e.set_auto_assets(Arc::new(autos));
}

/// Play `live` through the audio callback, then compare every kind of render of
/// track 1 of `file` with it. All of its clips are selected.
fn v2540_same_as_live(live: &Arc<Engine>, file: &Engine, len: usize, what: &str) -> Vec<f32> {
    const N: usize = crate::vsthost::VST_BLOCK;
    let mut p = v117_proc(live);
    live.set_transport(true);
    let heard = v117_run_blocks(&mut p, len, N);
    let lanes = &file.arrangement().tracks[0].lanes;
    let all: Vec<_> = lanes.iter().enumerate().flat_map(|(k, l)| (0..l.clips.len()).map(move |c| (0, k, c))).collect();
    let (from, part) = file.render_selection(&all).expect("content");
    let from = from as usize;
    for (scope, at, file) in
        [("mix", 0, file.render_project()), ("stem", 0, file.render_track(0)), ("selection", from, Some(part))]
    {
        // The first block is skipped: live playback fades a starting track in over it.
        let off = v1890_off(&file.expect("content")[from - at + N..len - at], &heard[from + N..len]);
        assert!(off < 1e-3, "{what}, {scope}: off by {off}");
    }
    heard
}

fn v2540_level(x: &[f32], at: usize) -> f32 {
    v1890_peak(&x[at..at + 1_000])
}

#[test]
fn v2540_hosted_instrument_curve_matches_playback() {
    for f in [V1890::Program, V1890::Clap] {
        let live = v1890_open(f);
        // The level: 0.5 by hand, then 0.1 to 0.9 over half a second, then held.
        let song = |start| {
            let song = v2380_song(live.clone(), v2380_pattern(&[(69, 0, 1900, &[])]), 5_120);
            v2540_curve(&song, 0, "synth:0", start, (0.1, 0.9), 24_000);
            song
        };
        // Playback runs an instrument before it reads the block's curves: one block late.
        let late = crate::vsthost::VST_BLOCK as u64;
        let heard = v2540_same_as_live(&song(24_064 - late), &song(24_064), 90_112, &format!("{f:?}"));
        for (at, want) in [(10_000, 0.5), (36_000, 0.5), (60_000, 0.9)] {
            let got = v2540_level(&heard, at);
            assert!((got - want).abs() < 0.03, "{f:?}: level {got} at {at}");
        }
        let got = v2540_level(&heard, 25_000);
        assert!(got < 0.2, "{f:?}: the curve starts low: {got}");
        assert!((live.params().get(0) - 0.9).abs() < 1e-3, "{f:?}: the live knob stays where playback left it");
    }
}

#[test]
fn v2540_hosted_effect_curve_matches_playback() {
    let file = if cfg!(windows) { "v2540-gain-vst3.dll" } else { "v2540-gain-vst3.so" };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("v2540").join(file);
    let open = || crate::vsthost::open_pid(&path, crate::vsthost::VstKind::V3, None, 48_000, None, None).expect("opens").entry;
    let (first, second) = (open(), open());
    let e = Engine::new();
    e.set_sample_rate(48_000);
    let mut arr = Arrangement::new();
    arr.insert(0, 0, Clip::new(0, 0));
    e.set_project(Arc::new(vec![vec![0.8f32; 96_000].into()]), Arc::new(arr), 96_000);
    e.set_track_fx(0, TrackFx { slots: Arc::new(vec![FxSlot::vst(first.clone()), FxSlot::vst(second.clone())]) });
    second.set_param(0, 1.0);
    v2540_curve(&e, 0, "fx:1:0", 24_064, (0.2, 0.8), 24_000);
    let heard = v2540_same_as_live(&e, &e, 90_112, "VST3 effect");
    let (hand, start, end) = (heard[10_000], heard[24_100], heard[80_000]);
    assert!((start / hand - 0.2).abs() < 0.01 && (end / hand - 0.8).abs() < 0.01, "{hand} {start} {end}");
    assert_eq!(first.params().get(0), 0.5, "the other slot is not driven");
    assert!((second.params().get(0) - 0.8).abs() < 1e-3, "the live knob stays where playback left it");
}

/// One instrument on two tracks follows a curve on either, unless that track is off.
#[test]
fn v2540_shared_instrument_follows_the_curves_of_all_its_tracks() {
    let live = v1890_open(V1890::Program);
    let song = v2380_song(live.clone(), v2380_pattern(&[(69, 0, 1900, &[])]), 0);
    song.set_track_synth(1, Some(Arc::new(SynthHandle::Vst(live))));
    v2540_curve(&song, 1, "synth:0", 24_064, (0.125, 0.125), 24_000);
    let level = |x: Option<Vec<f32>>| v2540_level(&x.expect("content"), 60_000);
    assert!((level(song.render_project()) - 0.125).abs() < 0.01);
    assert!((level(song.render_track(0)) - 0.125).abs() < 0.01);
    song.set_track_on(1, false);
    assert!((level(song.render_project()) - 0.5).abs() < 0.01, "its track is off");
    song.set_track_on(1, true);
    song.set_track_synth(1, Some(Arc::new(SynthHandle::Vst(v1890_open(V1890::Program)))));
    assert!((level(song.render_project()) - 0.5).abs() < 0.01, "another instance");
}

/// Bent notes play on copies of their own. The second note starts before the curve
/// does, while the first one's copy has already heard it.
#[test]
#[allow(clippy::type_complexity)]
fn v2540_bent_notes_follow_the_curve() {
    let bend: &[(f32, f32)] = &[(0.0, 0.0), (1.0, 100.0)];
    let render = |notes: &[(u8, u32, u32, &[(f32, f32)])]| {
        let song = v2380_song(v1890_open(V1890::Program), v2380_pattern(notes), 0);
        v2540_curve(&song, 0, "synth:0", 60_000, (0.125, 0.125), 1_000);
        song.render_project().expect("content")
    };
    let first = (57, 0, 1920, bend);
    let second = (69, 480, 1440, bend);
    let (a, b, both) = (render(&[first]), render(&[second]), render(&[first, second]));
    for (what, x) in [("first", &a), ("second", &b)] {
        let (before, after) = (v2540_level(x, 40_000), v2540_level(x, 70_000));
        assert!((before - 0.5).abs() < 0.02, "{what}: by hand {before}");
        assert!((after - 0.125).abs() < 0.02, "{what}: on the curve {after}");
    }
    let sum: Vec<f32> = a.iter().zip(&b).map(|(a, b)| a + b).collect();
    let off = v1890_off(&both, &sum);
    assert!(off < 1e-3, "together they sound as alone: off by {off}");
}

/// A sequencer that plays another track's instrument follows its own curves too.
#[test]
fn v2540_note_source_follows_its_curve() {
    let (e, _) = v1670_rig();
    v2540_curve(&e, 1, "synth:0", 0, (0.25, 0.25), 1_000);
    let copies = Arc::new(std::sync::Mutex::new(Vec::new()));
    let kept = copies.clone();
    V2380_COPY.set(Some(Box::new(move || {
        let SynthHandle::Vst(copy) = &*v1670_seq(60) else { unreachable!() };
        kept.lock().unwrap().push(copy.clone());
        copy.clone()
    })));
    e.render_project();
    V2380_COPY.set(None);
    let levels: Vec<f32> = copies.lock().unwrap().iter().map(|c| c.params().get(0)).collect();
    assert!(levels.len() == 2 && levels[0] == 0.25 && levels[1] != 0.25, "source, then instrument: {levels:?}");
}

/// The first note's copy is free when the second starts, but while the first rang
/// out the copy heard the curve, which starts later than the second note.
#[test]
fn v2540_a_bent_note_before_the_curve_plays_the_value_set_by_hand() {
    let bend: &[(f32, f32)] = &[(0.0, 0.0), (1.0, 100.0)];
    let notes = v2380_pattern(&[(57, 0, 480, bend), (69, 480, 1440, bend)]);
    let song = v2380_song(v1890_open(V1890::Program), notes, 0);
    v2540_curve(&song, 0, "synth:0", 48_000, (0.125, 0.125), 1_000);
    let x = song.render_project().expect("content");
    let (before, after) = (v2540_level(&x, 40_000), v2540_level(&x, 60_000));
    assert!((before - 0.5).abs() < 0.02, "by hand {before}");
    assert!((after - 0.125).abs() < 0.02, "on the curve {after}");
}

/// `synth:<k>:full` covers the whole range of a setting whose range grew.
#[test]
fn v2540_full_range_curve_reaches_the_export_copy() {
    let reg = crate::synth::Registry::open(crate::synth::default_dir());
    let make = || reg.create_instance("granular", 48_000.0, &[]).expect("bundled granular");
    let probe = make();
    let wide = (0..crate::synth::MAX_PARAMS).filter(|&k| probe.set_param_norm(k, 1.0) != probe.set_param_full(k, 1.0));
    let mut n = 0;
    for k in wide {
        for full in [false, true] {
            let target = if full { format!("synth:{k}:full") } else { format!("synth:{k}") };
            let autos = [Some(Arc::new(crate::automation::Automation::flat(&target, 1.0, 1_000)))];
            let curves = ExportCurves::new(&autos, [(0, Clip::new(0, 0))].into_iter());
            let (copy, want) = (make(), make());
            render_script_events(&copy, &mut [], 0, 256, &mut [0.0; 256], &curves.instrument(|t| t == 0));
            let _ = if full { want.set_param_full(k, 1.0) } else { want.set_param_norm(k, 1.0) };
            assert_eq!(copy.values(), want.values(), "{target}");
            n += 1;
        }
    }
    assert!(n >= 4, "granular has widened settings");
}
