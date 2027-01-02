//! v3850: search the sample picker in the second track's sampler window.
use super::v3190_preset_load_search_pins::Rig;
use super::*;

#[test]
fn v3850_sampler_asset_search_picks_the_original_asset_on_the_open_track() {
    let mut rig = Rig::new("v3850-asset");
    rig.plain = 240.0;
    let app = &mut rig.app;
    let dir = std::env::temp_dir().join("sp-uity-v3850-asset");
    app.mcp05_test_add_audio_asset("Kick", dir.join("v3850-kick.wav"));
    app.mcp05_test_add_pattern_asset("Bell pattern", dir.join("bell.mid"));
    app.mcp05_test_add_audio_asset("Bell", dir.join("v3850-bell.wav"));
    app.mcp05_test_add_audio_asset("Cowbell", dir.join("v3850-cowbell.wav"));
    for t in 0..2 {
        app.set_track_synth_stem(t, "sampler");
    }
    app.open_synth_window(1);
    rig.settle();
    let picks = |app: &App| [0, 1].map(|t| {
        let Some(SynthHandle::Script(inst)) = app.track_synth_inst[t].as_deref() else {
            panic!("sampler missing: {}", app.status);
        };
        inst.values()[0] as usize
    });
    let status = rig.app.status.clone();
    let closed = rig.button("#0  Kick");
    assert_eq!(closed.size(), rig.button("plain").size());
    let all = ["search", "#0 Kick", "#2 Bell", "#3 Cowbell"];
    rig.click("#0  Kick");
    assert_eq!(rig.listed(), all, "search above the audio assets only");
    assert!(rig.ctx.text_edit_focused());
    rig.type_text("BELL");
    assert_eq!(rig.listed(), ["BELL", "#2 Bell", "#3 Cowbell"]);
    assert_eq!(picks(&rig.app), [0, 0], "typing must not pick a sample");
    rig.key(egui::Key::Escape, None);
    assert!(rig.list.is_empty() && !rig.ctx.text_edit_focused());
    assert_eq!(picks(&rig.app), [0, 0]);
    assert_eq!(rig.app.status, status);
    assert_eq!(rig.button("#0  Kick"), closed);

    rig.click("#0  Kick");
    assert_eq!(rig.listed(), all, "reopen with a fresh search");
    rig.type_text("cow");
    assert_eq!(rig.listed(), ["cow", "#3 Cowbell"]);
    rig.click("#3 Cowbell");
    assert!(rig.list.is_empty());
    assert_eq!(picks(&rig.app), [0, 3], "the sole match is rack asset 3");
    assert_eq!(rig.app.track_synth_params[1][0], 3.0);
    assert!(rig.app.status.contains("sampler: Cowbell"), "{}", rig.app.status);
    assert_eq!(rig.button("#3  Cowbell"), closed);
}