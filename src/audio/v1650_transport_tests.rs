// These observers read the events received by the real plugin, not the host queue.
fn v1650_open(kind: crate::vsthost::VstKind) -> Arc<dyn crate::vsthost::StageEntry> {
    use crate::vsthost::VstKind::*;
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures");
    let ext = if cfg!(windows) { "dll" } else { "so" };
    let path = match kind {
        V2 => p.join("w6").join(format!("w6-vst2.{ext}")),
        V3 => p.join("v401").join(format!("v401-vst3.{ext}")),
        Clap => p.join("v520").join(if cfg!(windows) { "v520-tp-win.clap" } else { "v520-tp.clap" }),
    };
    crate::vsthost::open_pid(&path, kind, None, 48_000, None, None).expect("transport fixture").entry
}

fn v1650_observe(e: &dyn crate::vsthost::StageEntry) -> [u32; 8] {
    use crate::vsthost::{RtStageEntry, VstKind::*};
    match e.kind() {
        V2 => {
            let rt = e.as_any().downcast_ref::<RtStageEntry>().unwrap();
            std::array::from_fn(|i| rt.v2_probe(9016 + i as i32) as u32)
        }
        V3 => {
            let rt = e.as_any().downcast_ref::<RtStageEntry>().unwrap();
            let bytes = rt.save_state().unwrap();
            std::array::from_fn(|i| {
                let at = 28 + 412 + 4 * i;
                u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
            })
        }
        Clap => {
            let rt = e.as_any().downcast_ref::<crate::claphost::ClapStageEntry>().unwrap();
            std::array::from_fn(|i| rt.plug_value(28 + i as u32).unwrap() as u32)
        }
    }
}

fn v1650_song(entry: Arc<dyn crate::vsthost::StageEntry>, notes: &[(u32, u8)], controls: bool) -> Arc<Engine> {
    let e = Engine::new();
    e.set_sample_rate(48_000);
    let mut pat = crate::midipat::Pattern::new(120);
    pat.len_ticks = 4800;
    for &(start, note) in notes {
        pat.notes.push(crate::midipat::Note { ch: 2, note, vel: 100, press: 0, start, len: 960, bend: None });
    }
    if controls {
        pat.ccs.push(crate::midipat::Cc { at: 0, ch: 2, num: 64, val: 127 });
        pat.bends.push(crate::midipat::Bend { at: 0, ch: 2, val: 10_240 });
    }
    let len = pat.len_samples(48_000);
    let mut arr = crate::arrange::Arrangement::new();
    arr.insert(0, 0, crate::arrange::Clip::new(0, 0));
    e.set_project(Arc::new(vec![]), Arc::new(arr), len);
    e.set_midi_assets(Arc::new(vec![Some(Arc::new(pat))]));
    e.set_track_synth(0, Some(Arc::new(SynthHandle::Vst(entry))));
    e
}

// Use the plugin block size without a new geometry-like constant.
fn v1650_check_transport(kind: crate::vsthost::VstKind, poly: bool) {
    let n = crate::vsthost::VST_BLOCK / 2; // two backend callbacks per plugin block
    let entry = v1650_open(kind);
    // At 48k/120 BPM one tick is 50 samples. The destination note lands at
    // sample 350 of the plugin block, 94 samples into the SECOND callback.
    let e = v1650_song(entry.clone(), &[(0, 60), (1447, 65)], true);
    if poly {
        e.set_track_synth(0, None);
        e.set_track_poly(0, true, vec![Some(Arc::new(SynthHandle::Vst(entry.clone())))]);
    }
    let mut p = v117_proc(&e);
    let io = V117Io { out: vec![0.0; n] };
    let mut input = Vec::new();
    let mut run = || p.process_block(n, &mut input, &io);
    run();
    run();
    let initial = v1650_observe(&*entry);
    e.set_transport(true);
    run();
    run();
    let held = v1650_observe(&*entry);
    assert_eq!(held[0], initial[0] + 1, "{kind:?}: first note reached instrument");
    e.seek_to(72_000);
    let allocs = crate::testing_alloc::allocs_during(|| { run(); run(); });
    let jump = v1650_observe(&*entry);
    // Assert after Stop too, so a red run reports both faults in one row.
    e.set_transport(false);
    run();
    run();
    let stop = v1650_observe(&*entry);
    assert_eq!(
        [jump[0] - held[0], jump[1] - held[1], jump[2] - held[2], jump[3] - held[3],
         jump[4], jump[5], jump[6] - held[6], jump[7] - held[7], stop[1] - jump[1],
         stop[5], stop[3] - jump[3], allocs as u32],
        [1, 1, 0, 0, 350, (2 << 8) | 60, 1, 1, 1, (2 << 8) | 65, 32, 0],
        "{kind:?}: seek delivers on/off/no collision/no panic/offset 350/old key/pedal up/wheel center; Stop releases new key with fallback; zero seek allocations"
    );
    assert_eq!(entry.midi_drops(), 0);
}

#[test]
#[ignore = "slow-tier: loads the cross-platform VST2 fixture"]
fn v1650_vst2_transport_releases_notes() {
    v1650_check_transport(crate::vsthost::VstKind::V2, false);
}

#[test]
#[ignore = "slow-tier: loads the cross-platform VST3 fixture"]
fn v1650_vst3_transport_releases_notes() {
    v1650_check_transport(crate::vsthost::VstKind::V3, false);
}

#[test]
#[ignore = "slow-tier: loads the cross-platform CLAP fixture"]
fn v1650_clap_transport_releases_notes() {
    v1650_check_transport(crate::vsthost::VstKind::Clap, false);
}

#[test]
#[ignore = "slow-tier: loads the cross-platform VST3 fixture"]
fn v1650_poly_copy_transport_releases_notes() {
    v1650_check_transport(crate::vsthost::VstKind::V3, true);
}

#[test]
#[ignore = "slow-tier: loads the cross-platform VST2 fixture"]
fn v1650_vst2_dense_release_is_allocation_free() {
    let entry = v1650_open(crate::vsthost::VstKind::V2);
    let sil = [0.0; crate::vsthost::VST_BLOCK];
    let mut out = sil;
    // More than the former 256-slot watermark, enough to exercise the
    // due sort and VST2's single flexible-array processEvents call.
    let events: Vec<_> = (0..2048usize).map(|i| {
        (127 - i % 128, [0x90 | (i / 128) as u8, (i % 128) as u8, 100])
    }).collect();
    entry.process_with_midi(&sil, &mut out, &events);
    assert_eq!(v1650_observe(&*entry)[0], 2048);
    let h = SynthHandle::Vst(entry.clone());
    let n = crate::testing_alloc::allocs_during(|| {
        h.all_off();
        entry.process_with_midi(&sil, &mut out, &[(0, [0x90, 60, 100])]);
    });
    let observed = v1650_observe(&*entry);
    assert_eq!([observed[0], observed[1], observed[2], n as u32], [2049, 2048, 0, 0]);
    assert_eq!(entry.midi_drops(), 0);
}

#[test]
#[ignore = "slow-tier: loads the cross-platform CLAP fixture"]
fn v1650_flush_discards_undelivered_note_without_releasing_it() {
    let entry = v1650_open(crate::vsthost::VstKind::Clap);
    let sil = [0.0; crate::vsthost::VST_BLOCK];
    let mut out = sil;
    entry.process_with_midi(&sil[..64], &mut out[..64], &[(0, [0x90, 60, 100])]);
    let h = SynthHandle::Vst(entry.clone());
    h.all_off();
    entry.process_with_midi(&sil, &mut out, &[(0, [0x90, 65, 100])]);
    let observed = v1650_observe(&*entry);
    assert_eq!([observed[0], observed[1], observed[2], observed[3], observed[4]], [1, 0, 0, 0, 0]);
}
