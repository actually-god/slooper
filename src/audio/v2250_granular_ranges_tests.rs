// v2250 (card t_715720b3): the granular synth's wider ranges. Inside the old
// ranges it must sound as before, also under saved automation; at the new ends
// it must keep sounding at a sane level.

/// The bundled synths plus `granular_v8`, the script before the ranges grew.
fn v2250_registry() -> crate::synth::Registry {
    let dir = std::env::temp_dir().join(format!("sp-v2250-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("granular_v8.rs"), include_str!("fixtures_granular_v8.rs.txt")).unwrap();
    crate::synth::Registry::open(dir)
}

fn v2250_noise(frames: usize) -> crate::assets::AssetData {
    let mut s = 1u32;
    (0..frames)
        .map(|_| {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (s >> 8) as f32 / 8_388_608.0 - 1.0
        })
        .collect::<Vec<f32>>()
        .into()
}

/// Hold `keys` for `secs`, in 256-frame blocks.
fn v2250_hold(reg: &crate::synth::Registry, stem: &str, patch: &[f32], keys: &[u8], secs: usize) -> Vec<f32> {
    let inst = reg.create_instance(stem, 48_000.0, patch).expect(stem);
    let mut p = [0.0; crate::synth::MAX_PARAMS];
    inst.read_params(&mut p);
    for k in keys {
        inst.note_on(0, *k, 127);
    }
    let mut out = vec![0.0f32; secs * 48_000];
    for block in out.chunks_mut(256) {
        // SAFETY: this test owns the instance.
        unsafe { inst.process_into(block, &p) };
    }
    out
}

fn v2250_diff(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).fold(0.0f32, |m, (x, y)| m.max((x - y).abs()))
}

/// Peak of each 100 ms.
fn v2250_peaks(x: &[f32]) -> Vec<f32> {
    x.chunks(4_800).map(v2040_peak).collect()
}

const V2250_KEYS: [u8; 8] = [10, 24, 38, 52, 66, 80, 94, 108];

/// Also when the 32 grains run out, which decides which notes sound.
#[test]
fn v2250_old_settings_sound_the_same() {
    let reg = v2250_registry();
    crate::synth::set_host_assets(Arc::new(vec![v2250_noise(48_000)]), 48_000);
    for patch in [
        [0.0, 0.8, 40.0, 30.0, 5.0, 0.0, 1.0, 0.1, 1.0, 0.0],
        [0.0, 0.8, 200.0, 120.0, 100.0, 24.0, 12.0, 2.0, 1.0, 0.0],
        [0.0, 0.8, 200.0, 120.0, 0.0, -24.0, 0.0, 0.0, 0.0, 40.0],
        [0.0, 0.8, 2.0, 1.0, 0.0, 7.0, 3.0, 0.5, 0.4, -70.0],
    ] {
        let old = v2250_hold(&reg, "granular_v8", &patch, &V2250_KEYS, 2);
        let new = v2250_hold(&reg, "granular", &patch, &V2250_KEYS, 2);
        assert!(v2040_peak(&old) > 0.01, "premise: {patch:?} sounds");
        let d = v2250_diff(&old, &new);
        assert!(d < 1e-6, "{patch:?} changed by {d}");
    }
    crate::synth::set_host_assets(Arc::new(Vec::new()), 48_000);
}

/// A project's curves, played by the audio callback.
#[test]
fn v2250_old_automation_plays_the_same() {
    use crate::automation::{Automation, Node};
    let reg = v2250_registry();
    let play = |stem: &str, target: &str| {
        let mut r = v1630_rig(256);
        let live = reg.create_instance(stem, 48_000.0, &[]).expect(stem);
        r.e.set_track_synth(0, Some(Arc::new(SynthHandle::Script(live.clone()))));
        let mut pat = crate::midipat::Pattern::new(120);
        pat.notes.push(crate::midipat::Note {
            ch: 0, note: 60, vel: 100, press: 0, start: 0, len: 2 * u32::from(crate::midipat::PPQ), bend: None,
        });
        let curve = Automation {
            target: target.into(),
            len_samples: 48_000,
            nodes: vec![Node { t: 0, v: 0.1, c: 0.0 }, Node { t: 48_000, v: 0.9, c: 0.0 }],
        };
        let mut arr = Arrangement::new();
        arr.place_auto(0, Clip::new(1, 0), 96_000, &|_| 96_000);
        arr.place_auto(0, Clip::new(2, 0), 96_000, &|_| 96_000);
        r.e.set_midi_assets(Arc::new(vec![None, Some(Arc::new(pat)), None]));
        r.e.set_auto_assets(Arc::new(vec![None, None, Some(Arc::new(curve))]));
        r.e.set_project(Arc::new(vec![v2250_noise(96_000), Arc::from([]), Arc::from([])]), Arc::new(arr), 96_000);
        r.e.set_transport(true);
        (v2040_audio(&mut r, 180), live.values())
    };
    let flat = play("granular_v8", "synth:99").0;
    for k in 2..8 {
        let target = format!("synth:{k}");
        let (old, was) = play("granular_v8", &target);
        let (new, now) = play("granular", &target);
        assert!(v2250_diff(&old, &flat) > 0.001, "premise: the curve on {target} is heard");
        assert_eq!(was[k], now[k], "{target}: the setting moved to");
        let d = v2250_diff(&old, &new);
        assert!(d < 1e-6, "{target} changed by {d}");
        // A new curve reaches past the old range.
        let full = play("granular", &format!("{target}:full")).1;
        assert!((full[k] - now[k]).abs() > 0.5, "{target}:full: {} vs {}", full[k], now[k]);
    }
    crate::synth::set_host_assets(Arc::new(Vec::new()), 48_000);
}

/// Each setting at each end, and all of them at once.
#[test]
fn v2250_both_ends_sound_at_a_sane_level() {
    let reg = v2250_registry();
    let desc = reg.desc("granular").expect("granular").clone();
    let stock: Vec<f32> = desc.params.iter().map(|p| p.default).collect();
    let loudest_old = [0.0, 0.8, 200.0, 120.0, 100.0, 24.0, 12.0, 2.0, 1.0, 0.0];
    crate::synth::set_host_assets(Arc::new(vec![v2250_noise(96_000)]), 48_000);
    let limit = v2040_peak(&v2250_hold(&reg, "granular", &loudest_old, &V2250_KEYS, 4)) * 1.25;
    let mut patches = vec![];
    for k in 2..8 {
        for v in [desc.params[k].min, desc.params[k].max] {
            let mut p = stock.clone();
            p[k] = v;
            patches.push(p);
        }
    }
    for all in [|p: &crate::synth::SynthParamDesc| p.min, |p: &crate::synth::SynthParamDesc| p.max] {
        patches.push((0..10).map(|k| if (2..8).contains(&k) { all(&desc.params[k]) } else { stock[k] }).collect());
    }
    // Long and dense but still, the case that adds up the most.
    patches.push(vec![0.0, 0.8, 2000.0, 500.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    for p in patches {
        for keys in [&V2250_KEYS[4..5], &V2250_KEYS[..]] {
            let out = v2250_hold(&reg, "granular", &p, keys, 4);
            assert!(out.iter().all(|x| x.is_finite()));
            let peaks = v2250_peaks(&out);
            let peak = v2040_peak(&out);
            assert!(peak > 0.01 && peak < limit, "{p:?}, {} notes: peak {peak}, limit {limit}", keys.len());
            // Sparse or short grains leave gaps by design.
            if p[2] * p[3] >= 1_000.0 {
                // Past the fade-in of the first grain: half its length.
                let faded_in = 1 + (p[2] / 200.0) as usize;
                assert!(peaks[faded_in..].iter().all(|x| *x > peak * 0.02), "{p:?}: dropout, {peaks:?}");
            }
        }
    }
    crate::synth::set_host_assets(Arc::new(Vec::new()), 48_000);
}

/// Seven dense notes must not leave the eighth without grains.
#[test]
fn v2250_every_held_note_gets_grains() {
    let reg = v2250_registry();
    let loud = v2250_noise(48_000 * 40);
    let mut only_last = vec![0.0f32; loud.len()];
    let from = loud.len() * 105 / 127;
    only_last[from..].copy_from_slice(&loud[from..]);
    crate::synth::set_host_assets(Arc::new(vec![only_last.into()]), 48_000);
    let patch = [0.0, 0.8, 2000.0, 500.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let others = v2250_hold(&reg, "granular", &patch, &V2250_KEYS[..7], 4);
    assert_eq!(v2040_peak(&others), 0.0, "premise: only the last key reads sound");
    let peaks = v2250_peaks(&v2250_hold(&reg, "granular", &patch, &V2250_KEYS, 4));
    // From 1 s, past the fade-in of a 2 s grain.
    assert!(peaks[10..].iter().all(|x| *x > 0.05), "the eighth note is starved: {peaks:?}");
    crate::synth::set_host_assets(Arc::new(Vec::new()), 48_000);
}

/// Backwards scan passes the start of the sample and carries on from its end.
#[test]
fn v2250_scan_runs_backwards_and_wraps() {
    let reg = v2250_registry();
    let ramp: Vec<f32> = (0..96_000).map(|i| i as f32 / 96_000.0).collect();
    crate::synth::set_host_assets(Arc::new(vec![ramp.into()]), 48_000);
    // Single 20 ms grains, 100 ms apart; their level tells the position.
    let out = v2250_hold(&reg, "granular", &[0.0, 0.8, 20.0, 10.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0], &[60], 2);
    let at = |ms: usize| v2040_peak(&out[ms * 48..(ms + 40) * 48]);
    // Middle C starts 0.94 s in and is back at the start after as long.
    let (first, half, late, wrapped) = (at(0), at(400), at(800), at(1_100));
    // Grain level varies by up to 2.
    assert!(first > half * 0.9 && half > late * 1.5, "moves back: {first} {half} {late}");
    assert!(wrapped > late * 2.5, "wraps to the end: {late} -> {wrapped}");
    crate::synth::set_host_assets(Arc::new(Vec::new()), 48_000);
}

/// Turning long or sparse grains down takes effect soon.
#[test]
fn v2250_settings_take_effect_while_a_note_is_held() {
    let reg = v2250_registry();
    crate::synth::set_host_assets(Arc::new(vec![v2250_noise(96_000)]), 48_000);
    // (before, after, seconds until the new setting must be heard)
    for (before, after, wait) in [([10.0, 0.1], [40.0, 30.0], 1.1), ([2000.0, 500.0], [40.0, 30.0], 0.2)] {
        let patch = |g: [f32; 2]| [0.0, 0.8, g[0], g[1], 5.0, 0.0, 1.0, 0.1, 1.0, 0.0];
        let inst = reg.create_instance("granular", 48_000.0, &patch(before)).expect("granular");
        let mut p = [0.0; crate::synth::MAX_PARAMS];
        let mut run = |secs: f32| {
            inst.read_params(&mut p);
            let mut out = vec![0.0f32; (secs * 48_000.0) as usize];
            // SAFETY: this test owns the instance.
            unsafe { inst.process_into(&mut out, &p) };
            out
        };
        // The noise is replaced by silence for the old grains' whole life, so
        // what sounds afterwards was started with the new setting.
        inst.note_on(0, 60, 127);
        run(3.0);
        inst.set_param(2, after[0]);
        inst.set_param(3, after[1]);
        run(wait);
        crate::synth::set_host_assets(Arc::new(vec![vec![1.0f32; 96_000].into()]), 48_000);
        let level = |x: &[f32]| x.iter().sum::<f32>() / x.len() as f32;
        let soon = level(&run(0.5));
        run(3.0);
        let settled = level(&run(1.0));
        assert!(soon > settled * 0.6, "{before:?} -> {after:?}: {soon} after {wait} s, {settled} later");
        crate::synth::set_host_assets(Arc::new(vec![v2250_noise(96_000)]), 48_000);
    }
    crate::synth::set_host_assets(Arc::new(Vec::new()), 48_000);
}
