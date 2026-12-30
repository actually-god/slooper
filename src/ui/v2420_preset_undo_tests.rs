// v2420: real plugin changes through Parameters and the global shortcut pipeline.
use super::*;
use super::tests::{frame_keys, galley_at_last, moved, v377_combo, v377_rig};
use crate::vsthost::{self, StageEntry, VstKind, VST_BLOCK};

type Plugin = Arc<dyn StageEntry>;

fn rig(tag: &str, entry: &Plugin, synth: bool) -> (App, egui::Context) {
    let (mut a, c, _) = v377_rig(tag);
    a.show_master = false;
    let target = if synth {
        a.track_synth_inst[0] = Some(Arc::new(SynthHandle::Vst(entry.clone())));
        GuiTarget::Synth(0)
    } else {
        a.fx_rows[0].push(ChainRow::Vst {
            bypass: false, sc_srcs: 0, path: entry.path().display().to_string(), kind: entry.kind(),
            plugin_id: None, name: entry.name().into(), params: vec![], entry: Some(entry.clone()),
            state: None, open_rx: None, program: None,
        });
        GuiTarget::Chain(0, 0)
    };
    a.open_params_window(target);
    for _ in 0..3 { frame_keys(&mut a, &c, vec![]); }
    (a, c)
}

fn click(a: &mut App, c: &egui::Context, label: &str) {
    let pos = galley_at_last(a, c, label).unwrap_or_else(|| panic!("missing {label}: {}", a.status)).center();
    let button = |pressed| egui::Event::PointerButton {
        pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
    };
    for ev in [vec![moved(pos)], vec![moved(pos), button(true)], vec![button(false)], vec![]] {
        frame_keys(a, c, ev);
    }
}

fn drain(a: &mut App, c: &egui::Context) {
    // Test barrier only. Production frames never wait for the plugin thread.
    vsthost::on_gui_thread(|| ()).unwrap();
    frame_keys(a, c, vec![]);
}

fn step(a: &mut App, c: &egui::Context, redo: bool) {
    v377_combo(a, c, egui::Key::Z, redo);
    drain(a, c);
}

fn plugin(dir: &str, stem: &str, kind: VstKind) -> Plugin {
    let file = format!("{stem}.{}", if cfg!(windows) { "dll" } else { "so" });
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join(dir).join(file);
    vsthost::open(&path, kind, 48_000, None).unwrap().entry
}

fn note(e: &Plugin) -> Vec<f32> {
    let mut out = vec![0.; 4 * VST_BLOCK];
    e.process_with_midi(&[0.; 4 * VST_BLOCK], &mut out, &[(0, [0x90, 69, 100])]);
    e.process_with_midi(&[0.; VST_BLOCK], &mut [0.; VST_BLOCK], &[(0, [0x80, 69, 0])]);
    out[VST_BLOCK..].to_vec()
}

#[test]
fn v2420_program_undo_restores_the_hidden_bank_and_unsaved_level() {
    let e = plugin("v1890", "v1890-chunk", VstKind::V2);
    let (mut a, c) = rig("v2420bank", &e, true);
    // A different harmonic, stored only in the chunk. Program is still A.
    let copy = e.clone();
    vsthost::on_gui_thread(move || copy.as_any().downcast_ref::<vsthost::RtStageEntry>().unwrap().v2_probe(9002)).unwrap();
    e.set_param(0, 0.125);
    let before = note(&e);
    assert!(before.iter().any(|v| v.abs() > 0.12));
    click(&mut a, &c, "Program A");
    click(&mut a, &c, "Program B");
    drain(&mut a, &c);
    let after = note(&e);
    assert!(after.iter().any(|v| v.abs() > 0.24));
    assert_eq!(a.hist.undo_len(), 1, "{}", a.status);
    assert_eq!(a.track_synth_program[0], 1);
    step(&mut a, &c, false);
    assert_eq!(before, note(&e));
    assert_eq!(a.track_synth_program[0], 0);
    assert_eq!(e.params().get(0), 0.125);
    step(&mut a, &c, true);
    assert_eq!(after, note(&e));
    assert_eq!(a.hist.undo_len(), 1);
}
fn gain() -> Plugin {
    let path = crate::claphost::tests::fixture_clap().unwrap();
    crate::claphost::open(&path, Some("com.slooper.fixture-gain"), 48_000, None, None).unwrap()
}

#[test]
fn v2420_clap_factory_and_reported_preset_restore_the_live_state() {
    let e = gain();
    let (mut a, c) = rig("v2420clap", &e, false);
    let old = e.chunk().unwrap();
    click(&mut a, &c, "factory presets");
    click(&mut a, &c, "Fix Factory B");
    drain(&mut a, &c);
    let new = e.chunk().unwrap();
    assert_ne!(old, new);
    step(&mut a, &c, false);
    assert_eq!(e.chunk().unwrap(), old);
    step(&mut a, &c, true);
    assert_eq!(e.chunk().unwrap(), new);
    a.params_wins.clear();
    // The plugin loads from its own browser and notifies clap.preset-load.
    e.params().set(2, 1.0);
    e.process(&[0.; 1536], &mut [0.; 1536]);
    let own = e.chunk().unwrap();
    assert_ne!(own, new);
    drain(&mut a, &c);
    assert_eq!(a.hist.undo_len(), 2);
    step(&mut a, &c, false);
    assert_eq!(e.chunk().unwrap(), new);
    step(&mut a, &c, true);
    assert_eq!(e.chunk().unwrap(), own);
}

#[test]
fn v2420_vst3_program_reaches_the_processor_both_ways() {
    let e = plugin("v66", "v66-vst3", VstKind::V3);
    let (mut a, c) = rig("v2420v3", &e, false);
    let sound = || {
        e.process(&[0.; VST_BLOCK], &mut [0.; VST_BLOCK]);
        e.as_any().downcast_ref::<vsthost::RtStageEntry>().unwrap().save_state().unwrap()
    };
    let old = sound();
    click(&mut a, &c, "init");
    click(&mut a, &c, "pluck");
    drain(&mut a, &c);
    let new = sound();
    assert_ne!(old, new);
    step(&mut a, &c, false);
    assert_eq!(e.current_program(), Some(0));
    assert_eq!(sound(), old);
    step(&mut a, &c, true);
    assert_eq!(sound(), new);
}

#[test]
fn v2420_user_preset_is_one_step() {
    let e: Plugin = tests::v74_host_entry();
    let (mut a, c) = rig("v2420user", &e, false);
    a.params_wins[0].preset_name = "User2420".into();
    let saved = e.params().values();
    click(&mut a, &c, "Save");
    e.set_param(0, 0.875);
    e.set_param(1, 1.);
    let before = e.params().values();
    click(&mut a, &c, "Load");
    click(&mut a, &c, "User2420");
    assert_eq!(e.params().values(), saved);
    step(&mut a, &c, false);
    assert_eq!(e.params().values(), before);
    assert_eq!(a.hist.undo_len(), 0);
    step(&mut a, &c, true);
    assert_eq!(e.params().values(), saved);
}

// This fixture exposes a second set of sounds by opcode in place of a
// graphical browser. Drive the same press/release and readback pump as both
// OS editors, on the control thread; no host selector and no host command.
fn editor_click(keep_level: bool) {
    use crate::vstedit::knobs::{KnobWatch, Mouse};
    use std::time::{Duration, Instant};
    let e = plugin("v1890", "v1890-chunk", VstKind::V2);
    let (mut a, c) = rig("v2420own", &e, false);
    a.params_wins.clear();
    let before = note(&e);
    let copy = e.clone();
    vsthost::on_gui_thread(move || {
        let mut watch = KnobWatch::new(copy.params().clone(), true);
        let h = copy.vst2_handle().unwrap();
        let start = Instant::now();
        for ms in [0, 50, 100, 150, 200, 300, 400, 600] {
            let now = start + Duration::from_millis(ms);
            if ms == 50 {
                h.dispatch(9002, 0, 0, std::ptr::null_mut(), 0.);
                if keep_level { h.set_param(0, 0.5); } // no visible knob or program changed
            }
            watch.step(now, || None, || Mouse { down: ms < 100, over: true }, |k| Some(h.get_param(k as i32)));
            if watch.pull_due(now) {
                for k in 0..2 { watch.saw(now, k, h.get_param(k as i32)); }
                watch.pulled(2);
            }
        }
    }).unwrap();
    let after = note(&e);
    assert_ne!(before, after);
    step(&mut a, &c, false);
    assert!(note(&e) == before, "hidden harmonic not restored: {}", a.status);
    step(&mut a, &c, true);
    assert!(note(&e) == after);
    assert_eq!(a.hist.undo_len(), 1);
}

#[test]
fn v2420_busy_owner_does_not_block_the_frame_or_audio() {
    use std::sync::mpsc::channel;
    let e = plugin("v1890", "v1890-chunk", VstKind::V2);
    let (mut a, c) = rig("v2420slow", &e, false);
    let before = note(&e);
    click(&mut a, &c, "Program A");
    let (release, wait) = channel();
    let (done, result) = channel();
    vsthost::post(move || {
        let _ = done.send(wait.recv_timeout(std::time::Duration::from_secs(5)).is_ok());
    });
    click(&mut a, &c, "Program B");
    assert_eq!(a.hist.undo_len(), 1, "order reserved before the owner replies");
    v377_combo(&mut a, &c, egui::Key::Z, false);
    assert_eq!(a.hist.undo_len(), 1, "busy keeps the edit");
    assert!(note(&e) == before, "still playing");
    release.send(()).unwrap();
    assert!(result.recv().unwrap());
    drain(&mut a, &c);
    assert_ne!(note(&e), before);
    step(&mut a, &c, false);
    assert!(note(&e) == before);
}

#[test]
fn v2420_redo_has_the_selected_vst3_state_before_an_audio_block() {
    let e = plugin("v66", "v66-vst3", VstKind::V3);
    let (mut a, c) = rig("v2420v3early", &e, false);
    let snapshot = || e.as_any().downcast_ref::<vsthost::RtStageEntry>().unwrap().save_state().unwrap();
    // Prime the one-time RPN announcement: the fixture serializes its
    // MIDI observer too, but does not restore those readouts.
    e.process(&[0.; VST_BLOCK], &mut [0.; VST_BLOCK]);
    let old = snapshot();
    click(&mut a, &c, "init");
    click(&mut a, &c, "bass");
    drain(&mut a, &c);
    e.process(&[0.; VST_BLOCK], &mut [0.; VST_BLOCK]);
    let new = snapshot();
    assert_ne!(old, new);
    step(&mut a, &c, false);
    assert_eq!(snapshot(), old);
    step(&mut a, &c, true);
    assert_eq!(snapshot(), new, "the saved chunk must not predate the program change");
}

#[test]
fn v2420_refused_file_does_not_create_an_undo_step() {
    let e = gain();
    let (mut a, c) = rig("v2420refusal", &e, false);
    let old = e.chunk();
    let path = std::env::temp_dir().join("not-a-preset-2420.fxp");
    a.clap_preset_file_action(GuiTarget::Chain(0, 0), &e, &path);
    drain(&mut a, &c);
    assert!(a.status.contains("FAILED"));
    assert_eq!(e.chunk(), old);
    assert_eq!(a.hist.undo_len(), 0);
}

#[test]
fn v2420_unreported_editor_click_restores_a_non_parameter_change() {
    editor_click(true);
}

#[test]
fn v2420_internal_preset_with_one_visible_control_restores_hidden_settings() {
    editor_click(false);
}

#[test]
fn v2420_replacement_does_not_receive_another_plugins_state() {
    let e = plugin("v1890", "v1890-chunk", VstKind::V2);
    let (mut a, c) = rig("v2420swap", &e, true);
    click(&mut a, &c, "Program A");
    click(&mut a, &c, "Program B");
    drain(&mut a, &c);
    let replacement = gain();
    let before = replacement.params().values();
    a.track_synth_inst[0] = Some(Arc::new(SynthHandle::Vst(replacement.clone())));
    step(&mut a, &c, false);
    assert_eq!(replacement.params().values(), before);
    assert_eq!(a.hist.redo_len(), 0, "foreign state was queued");
}
