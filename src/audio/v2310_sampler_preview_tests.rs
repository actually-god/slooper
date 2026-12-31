// v2310 (card t_88689d36): a previewed sampler key must not copy the sample.
// Included at the end of `audio::tests`.

// The script compiled into this binary, so the test allocator sees it (its
// usual cdylib brings its own).
#[allow(dead_code, clippy::all)]
mod v2310_script {
    include!("../../synths/sampler.rs");
}

/// `n` slots over assets 0..=2, two velocity layers per root.
fn v2310_slots(n: u32) -> impl Iterator<Item = u64> {
    (0..n).map(|i| {
        let vel = if i % 2 == 0 { 60 } else { 127 };
        (u64::from(i % 3) << 16) | (vel << 8) | u64::from(36 + i / 2)
    })
}

extern "C" fn v2310_map<const N: u32, const MODE: u32>(out: *mut u64, max: u32, mode: *mut u32) -> u32 {
    assert!(N <= max);
    for (i, slot) in v2310_slots(N).enumerate() {
        unsafe { *out.add(i) = slot };
    }
    unsafe { *mode = MODE | crate::synth::MAP_EXISTS };
    N
}

extern "C" fn v2310_curve(out: *mut crate::synth::XfNodeV1, _max: u32) -> u32 {
    for (i, t) in [0.0, 0.5, 1.0].into_iter().enumerate() {
        unsafe { *out.add(i) = crate::synth::XfNodeV1 { t, v: t, c: 0.0 } };
    }
    3
}

type V2310MapFn = extern "C" fn(*mut u64, u32, *mut u32) -> u32;

/// The real host callbacks, with a key map of our own.
fn v2310_host(load_map: V2310MapFn) -> crate::synth::SynthHostV1 {
    crate::synth::SynthHostV1 { load_map, load_xf: v2310_curve, ..crate::synth::HOST }
}

fn v2310_host_ptr(host: &crate::synth::SynthHostV1) -> *const v2310_script::SynthHostV1 {
    std::ptr::from_ref(host).cast()
}

/// Each key is a fresh instance. Its first block must allocate nothing, with
/// one sample and with a key map, and neither may a sample edited under it.
#[test]
fn v2310_sampler_preview_no_sample_allocation() {
    use v2310_script::DESC;
    let rack = |secs: usize| {
        Arc::new((0..3).map(|_| Arc::<[f32]>::from(vec![0.5; 48_000 * secs])).collect::<Vec<_>>())
    };
    let (short, long) = (rack(1), rack(60));
    // Mode 1 is crossfade; 255 << 8 selects the custom curve.
    let maps: [(&str, V2310MapFn); 4] = [
        ("one sample", crate::synth::HOST.load_map),
        ("map of 3, hard cutoff", v2310_map::<3, 0>),
        ("map of 6, crossfade", v2310_map::<6, 1>),
        ("full map, custom crossfade", v2310_map::<64, { 1 | (255 << 8) }>),
    ];
    let mut bad = Vec::new();
    for (what, load_map) in maps {
        let host = v2310_host(load_map);
        let state = (DESC.create)(48_000.0, v2310_host_ptr(&host));
        for rack in [&long, &short, &long] {
            crate::synth::set_host_assets(rack.clone(), 48_000);
            let params = [0.0, 60.0, 0.8];
            let mut out = [0.0; 256];
            let count = crate::testing_alloc::allocs_during(|| {
                (DESC.process)(state, out.as_mut_ptr(), 0, params.as_ptr());
                for note in [37, 60] {
                    (DESC.note_on)(state, 0, note, 100);
                }
                (DESC.process)(state, out.as_mut_ptr(), out.len(), params.as_ptr());
            });
            assert!(out.iter().any(|x| *x > 0.001), "{what}: first block silent");
            if count != 0 {
                bad.push(format!("{what}, {} frames: {count}", rack[0].len()));
            }
        }
        (DESC.destroy)(state);
    }
    crate::synth::set_host_assets(Arc::new(Vec::new()), 48_000);
    assert!(bad.is_empty(), "allocations in the audio callback:\n{}", bad.join("\n"));
}

/// A held note keeps the audio it started with when its sample is replaced or
/// deleted, the audio thread never frees that sample, and nothing leaks.
#[test]
fn v2310_sounding_voice_outlives_its_sample() {
    use v2310_script::DESC;
    let next: [Vec<crate::assets::AssetData>; 2] = [vec![vec![-0.25; 4_800].into()], Vec::new()];
    for next in next {
        let what = format!("{} samples left in the rack", next.len());
        let old: crate::assets::AssetData = vec![0.5; 48_000].into();
        let gone = Arc::downgrade(&old);
        crate::synth::set_host_assets(Arc::new(vec![old]), 48_000);
        let state = (DESC.create)(48_000.0, v2310_host_ptr(&crate::synth::HOST));
        let params = [0.0, 60.0, 1.0];
        let block = || {
            let mut out = [0.0f32; 512];
            (DESC.process)(state, out.as_mut_ptr(), out.len(), params.as_ptr());
            out
        };
        block();
        (DESC.note_on)(state, 0, 60, 127);
        block();
        let before = block();
        assert!(before.iter().all(|x| *x > 0.4), "{what}: sounding");

        // The host's own reference moves on with the next table it serves.
        crate::synth::set_host_assets(Arc::new(next), 48_000);
        let keep: crate::assets::AssetData = vec![0.0; 64].into();
        crate::synth::with_offline_rack(
            Arc::new(vec![keep]), 48_000,
            crate::synth::SamplerAssetEdits { loops: Default::default(), trims: Default::default(), envs: Default::default() },
            || (crate::synth::HOST.load_asset)(0, &mut Default::default()),
        );
        // The silent key makes the sampler look at the new rack. (With no
        // sample left it plays nothing, held notes included, as before.)
        (DESC.note_on)(state, 1, 60, 0);
        assert_eq!(gone.strong_count(), 2, "{what}: the note's hold, and one off the audio thread");
        if what.starts_with('1') {
            assert_eq!(block(), before, "{what}: the note changed");
        }
        (DESC.destroy)(state);
        crate::synth::free_retired();
        assert_eq!(gone.strong_count(), 0, "{what}: leaked");
    }
    crate::synth::set_host_assets(Arc::new(Vec::new()), 48_000);
}
