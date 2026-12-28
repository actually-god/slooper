//! v1570 (card t_122b9557): every declared CLAP input port is presented at
//! its declared channel count, with silent readable memory where the host has
//! nothing to feed. Before, the unfed ports were zero-channel null entries and
//! the full Cardinal (four stereo inputs) segfaulted in its first block.

use super::{open, ClapStageEntry};
use crate::vsthost::{StageEntry, VST_BLOCK};
use std::path::PathBuf;
use std::sync::Arc;

fn fixture() -> PathBuf {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/v1570")
        .join(if cfg!(windows) { "v1570-inputs-win.clap" } else { "v1570-inputs.clap" });
    assert!(p.is_file(), "missing {} (run scripts/porting/v1570_build_fixtures.sh)", p.display());
    p
}

fn open_layout(layout: &str) -> Result<Arc<ClapStageEntry>, String> {
    open(&fixture(), Some(&format!("com.slooper.fixture-in-{layout}")), 48_000, None, None)
}

fn sine() -> Vec<f32> {
    (0..VST_BLOCK).map(|i| 0.1 + (i as f32 * 0.05).sin()).collect()
}

/// Four blocks: the fixture overwrites every unfed channel after measuring,
/// so silence has to be restored for the next block, not just set at open.
fn run(e: &ClapStageEntry, sc: &[f32]) {
    let inp = sine();
    let mut out = vec![0.0f32; VST_BLOCK];
    for block in 0..4 {
        out.fill(-999.0);
        e.process_with_sc(&inp, sc, &mut out);
        assert_eq!(out, inp, "block {block}: main port fed sample-exactly");
    }
    assert_eq!(e.plug_value(13), Some(4.0), "fixture processed every block");
}

#[test]
fn v1570_every_input_port_has_its_declared_channels_and_silence() {
    let e = open_layout("multi").expect("opens");
    assert!(!e.has_sc_bus(), "five inputs are not the side-chain layout");
    run(&e, &[]);
    assert_eq!(e.plug_value(10), Some(5.0), "one buffer per declared port");
    assert_eq!(e.plug_value(11), Some(5.0), "each at its declared channel count, readable");
    assert_eq!(e.plug_value(12), Some(0.0), "unfed ports are silent in every block");
    assert_eq!(e.plug_value(15), Some(0.0), "main left == main right");
}

#[test]
fn v1570_mono_main_port_gets_one_channel() {
    let e = open_layout("mono").expect("opens");
    run(&e, &[]);
    assert_eq!(e.plug_value(11), Some(1.0), "one channel, not a stereo pair");
}

#[test]
fn v1570_wide_main_and_side_chain_ports_stay_fed() {
    let e = open_layout("wide").expect("opens");
    assert!(e.has_sc_bus());
    run(&e, &[0.25; VST_BLOCK]);
    assert_eq!(e.plug_value(11), Some(2.0), "both ports at four channels");
    assert_eq!(e.plug_value(12), Some(0.0), "main channels 3 and 4 are silent");
    assert_eq!(e.plug_value(15), Some(0.0), "main left == main right");
    let want = 4.0 * 4.0 * 0.25 * VST_BLOCK as f64;
    assert_eq!(e.plug_value(14), Some(want), "the key reaches all four side-chain channels");
}

#[test]
fn v1570_oversized_input_layouts_are_refused() {
    let ports = open_layout("ports").expect_err("65 ports refused");
    assert!(ports.contains("65 audio input ports"), "{ports}");
    let chans = open_layout("chans").expect_err("257 channels refused");
    assert!(chans.contains("257 channels"), "{chans}");
}

#[test]
fn v1570_extra_input_ports_do_not_allocate_per_block() {
    let e = open_layout("multi").expect("opens");
    let inp = sine();
    let mut out = vec![0.0f32; VST_BLOCK];
    for block in 0..3 {
        let n = crate::testing_alloc::allocs_during(|| e.process(&inp, &mut out));
        assert_eq!(n, 0, "block {block} allocated on the audio path");
    }
}

/// The reported plugin itself, in a child process so a crash is a failure
/// here and not the end of the suite. Skipped where Cardinal is not installed.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "slow-tier: dlopens the installed Cardinal in a child process"]
fn v1570_full_cardinal_survives_processing() {
    let path = PathBuf::from("/usr/lib/clap/Cardinal.clap/Cardinal.clap");
    if !path.is_file() {
        eprintln!("skipped: {} is not installed", path.display());
        return;
    }
    const CHILD: &str = "SLOOPER_V1570_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let out = std::process::Command::new(std::env::current_exe().expect("harness exe"))
            .args(["--exact", "claphost::v1570_input_tests::v1570_full_cardinal_survives_processing"])
            .args(["--ignored", "--nocapture", "--test-threads=1"])
            .env(CHILD, "1")
            .output()
            .expect("spawn child");
        let text = String::from_utf8_lossy(&out.stdout);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(text.contains("V1570-SURVIVED"), "child died: {:?}\n{err}", out.status);
        assert!(!err.contains("channel_count != 0"), "Cardinal still rejects an input:\n{err}");
        return;
    }
    let e = open(&path, Some("studio.kx.distrho.cardinal"), 48_000, None, None).expect("opens");
    let inp = sine();
    let mut out = vec![0.0f32; VST_BLOCK];
    e.process_with_midi(&inp, &mut out, &[(0, [0x90, 60, 110])]);
    for _ in 0..120 {
        e.process(&inp, &mut out);
    }
    assert!(!e.is_dead(), "parked instead of processed");
    assert!(out.iter().all(|v| v.is_finite()));
    std::mem::forget(e);
    println!("V1570-SURVIVED");
}
