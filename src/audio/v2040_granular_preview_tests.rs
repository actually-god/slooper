// v2040 (card t_759a9076): previewing the granular synth from the piano roll.
// Included at the end of `audio::tests`; the v1630 rig runs the real
// `process_block`.

// Compile the actual script into this test too. Its usual cdylib has its own
// allocator, invisible to the host test binary's allocation counter.
#[allow(dead_code, clippy::all)]
mod v2040_script {
    include!("../../synths/granular.rs");
}

/// The roll gives each key a fresh instance. Its very first block (including
/// the zero-length prime) must not allocate, even after live replacement.
#[test]
fn v2040_granular_preview_no_sample_allocation() {
    use v2040_script::{DESC, SynthHostV1};
    // Both repr(C) vtables come from the same synth_api.rs. Use the real
    // host callbacks and the same params as a default granular patch.
    let host = std::ptr::from_ref(&crate::synth::HOST).cast::<SynthHostV1>();
    let mut params = [0.0; crate::synth::MAX_PARAMS];
    for (k, value) in params.iter_mut().enumerate().take(DESC.n_params as usize) {
        *value = unsafe { (*DESC.params.add(k)).default };
    }
    let samples = |secs: usize| Arc::new(vec![Arc::<[f32]>::from(vec![0.5; 48_000 * secs])]);
    let short = samples(1);
    let long = samples(60);
    for first in [&short, &long] {
        let state = (DESC.create)(48_000.0, host);
        for rack in [first, &long, &short] {
            crate::synth::set_host_assets(rack.clone(), 48_000);
            let mut out = [0.0; 256];
            let count = crate::testing_alloc::allocs_during(|| {
                (DESC.process)(state, out.as_mut_ptr(), 0, params.as_ptr());
                (DESC.note_on)(state, 0, 60, 100);
                (DESC.process)(state, out.as_mut_ptr(), out.len(), params.as_ptr());
                (DESC.all_off)(state);
            });
            assert!(out.iter().any(|x| *x > 0.001), "first block silent");
            assert_eq!(count, 0, "{} frames: allocated in the audio callback", rack[0].len());
        }
        (DESC.destroy)(state);
    }
    crate::synth::set_host_assets(Arc::new(Vec::new()), 48_000);
}

fn v2040_tone(secs: usize) -> crate::assets::AssetData {
    (0..secs * 48_000)
        .map(|i| 0.5 * (std::f32::consts::TAU * 110.0 * i as f32 / 48_000.0).sin())
        .collect::<Vec<f32>>()
        .into()
}

fn v2040_rig(secs: usize, n: usize, patch: &[f32]) -> V1313Rig {
    let reg = crate::synth::Registry::open(
        std::env::temp_dir().join(format!("sp-v2040-{}", std::process::id())),
    );
    let r = v1630_rig(n);
    let live = reg.create_instance("granular", 48000.0, patch).expect("bundled granular");
    r.e.set_track_synth(0, Some(Arc::new(SynthHandle::Script(live))));
    r.e.set_project(Arc::new(vec![v2040_tone(secs)]), Arc::new(Arrangement::new()), 96_000);
    r
}

/// The calls the roll makes for a key: a private copy, then the audition pool.
fn v2040_preview(r: &V1313Rig, track: usize, events: Arc<[MidiEv]>) {
    let live = r.e.synths()[0].clone().unwrap();
    // The no-track route keeps one copy for every key.
    let copy = if track == AUD_PV { live } else { spawn_synth_copy(&live, 48_000).unwrap() };
    r.e.play_audition(track, events, Some(copy));
}

fn v2040_audio(r: &mut V1313Rig, blocks: usize) -> Vec<f32> {
    let mut out = Vec::new();
    for _ in 0..blocks {
        v1630_run(r);
        out.extend_from_slice(&r.io.l);
    }
    out
}

fn v2040_peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0f32, |m, x| m.max(x.abs()))
}

/// Largest sample-to-sample jump: a click is a large one.
fn v2040_step(samples: &[f32]) -> f32 {
    samples.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()))
}

/// The default patch, and one whose short grains leave silent gaps.
const V2040_PATCHES: [&[f32]; 2] = [&[], &[0.0, 0.8, 10.0, 7.0, 5.0, 0.0, 1.0, 0.1, 1.0]];

/// A previewed pattern is the clip's sound, sample for sample.
#[test]
fn v2040_granular_preview_matches_playback() {
    let mut bad = Vec::new();
    for (secs, n, patch) in [1usize, 60].into_iter().flat_map(|s| {
        [256usize, 1024].into_iter().flat_map(move |n| V2040_PATCHES.map(|p| (s, n, p)))
    }) {
        let blocks = 61_440 / n;
        let play = {
            let mut r = v2040_rig(secs, n, patch);
            let mut pat = crate::midipat::Pattern::new(120);
            for (note, beat) in [(60, 0), (62, 1)] {
                let len = u32::from(crate::midipat::PPQ);
                pat.notes.push(crate::midipat::Note {
                    ch: 0, note, vel: 100, press: 0, start: beat * len, len, bend: None,
                });
            }
            let mut arr = Arrangement::new();
            arr.place_auto(0, Clip::new(1, 0), 96_000, &|_| 96_000);
            r.e.set_midi_assets(Arc::new(vec![None, Some(Arc::new(pat))]));
            r.e.set_project(Arc::new(vec![r.e.assets()[0].clone(), Arc::from([])]), Arc::new(arr), 96_000);
            r.e.set_transport(true);
            v2040_audio(&mut r, blocks)
        };
        let mut r = v2040_rig(secs, n, patch);
        let events = vec![
            (0, 3, 0, 60, 100), (24_000, 0, 0, 60, 0),
            (24_000, 3, 0, 62, 100), (48_000, 0, 0, 62, 0),
        ];
        v2040_preview(&r, 0, events.into());
        let preview = v2040_audio(&mut r, blocks);
        let what = format!("{secs} s sample, {n} frames, {} set params", patch.len());
        assert!(v2040_peak(&play[..24_000]) > 0.01 && v2040_peak(&play[24_000..]) > 0.01, "{what}");
        let (at, diff) = play.iter().zip(&preview).map(|(x, y)| (x - y).abs()).enumerate()
            .fold((0, 0.0f32), |m, d| if d.1 > m.1 { d } else { m });
        if diff > 1e-6 {
            bad.push(format!("{what}: {diff} at sample {at}"));
        }
        assert_eq!(v2040_peak(&preview[55_000..]), 0.0, "{what}: pattern released");
    }
    assert!(bad.is_empty(), "preview differs from playback:\n{}", bad.join("\n"));
}

/// Clicks, holds and drags sound, hold one key at a time and end clean.
#[test]
fn v2040_granular_keys_end_clean() {
    for secs in [1, 60] {
        let mut r = v2040_rig(secs, 1024, &[]);
        v2040_preview(&r, 0, v1520_hold(60));
        r.e.release_audition(); // same-frame click
        let click = v2040_audio(&mut r, 15);
        assert!(v2040_peak(&click[..4800]) > 0.01);
        assert_eq!(v2040_peak(&click[10_000..]), 0.0, "click released");
        for key in [60, 62, 60] {
            r.e.stop_audition(); // drag to another row
            v2040_preview(&r, 0, v1520_hold(key));
            let held = v2040_audio(&mut r, 15);
            assert!(v2040_peak(&held[8000..]) > 0.01, "{secs}s: {key} held");
            assert_eq!(r.p.aud_copies[0].held, 1, "only the new key is held");
        }
        r.e.release_audition();
        let up = v2040_audio(&mut r, 10);
        assert_eq!(v2040_peak(&up[240..]), 0.0, "held key gone 5 ms after key-up");
    }
}

/// Key-up, Stop and a drag to another row cut the old copy mid-wave. That
/// must fade, not step: a step is a click, and playback has none.
#[test]
fn v2040_cut_preview_does_not_click() {
    let mut bad = Vec::new();
    for n in [256usize, 1024] {
        for track in [0, AUD_PV] {
            for cut in ["key-up", "stop", "drag", "drag after a click"] {
                let mut worst = 0.0f32;
                // Cut at different points of the wave; one can land on zero.
                for hold in 0..6 {
                    // Long grains, turned down, so a click's tail is still
                    // sounding at every cut.
                    let mut r = v2040_rig(1, n, &[0.0, 0.16, 200.0, 30.0, 5.0, 0.0, 1.0, 0.1, 1.0]);
                    v2040_preview(&r, track, v1520_hold(60));
                    if cut == "drag after a click" {
                        r.e.release_audition();
                    }
                    // A click sounds for 4800 samples: cut inside its tail.
                    let mut out = v2040_audio(&mut r, 5120 / n + hold);
                    assert!(v2040_peak(&out) > 0.01, "sounding");
                    if cut == "key-up" {
                        r.e.release_audition();
                    } else {
                        r.e.stop_audition();
                    }
                    if cut.starts_with("drag") {
                        v2040_preview(&r, track, v1520_hold(62));
                    }
                    out.extend(v2040_audio(&mut r, 2048 / n));
                    worst = worst.max(v2040_step(&out));
                }
                if worst > 0.003 {
                    bad.push(format!("{cut}, {n} frames, track {track}: {worst}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "jumps:\n{}", bad.join("\n"));
}

/// A key held on a track that is switched off sounds as on one that is on.
#[test]
fn v2040_held_preview_sounds_on_a_switched_off_track() {
    let held = |on: bool| {
        let mut r = v2040_rig(1, 1024, &[]);
        r.e.set_track_on(0, on);
        v2040_preview(&r, 0, v1520_hold(60));
        v2040_audio(&mut r, 20)
    };
    let (on, off) = (held(true), held(false));
    assert!(v2040_peak(&on[10_000..]) > 0.01);
    assert_eq!(v2040_peak(&off[10_000..]), v2040_peak(&on[10_000..]), "held key went silent");
}
