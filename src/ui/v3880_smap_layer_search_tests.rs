//! v3880: picking a sample in the key map edits only the clicked velocity layer.
use super::v3190_preset_load_search_pins::Rig;
use super::*;
use crate::config::{SamplerMapSave, SamplerSlotSave};

#[test]
fn v3880_smap_search_replaces_only_the_clicked_layer() {
    if !fx::rustc_available() {
        return;
    }
    let mut rig = Rig::synth("v3880-layer", "sampler");
    rig.app.assets.clear();
    // The sandbox rack holds "kick.wav". Where file names ignore case, the map
    // would find it for "Kick.wav" and load it as one more sample.
    rig.app.rack.clear();
    rig.app.mcp05_test_add_audio_asset("Kick", "Kick.wav".into());
    rig.app.mcp05_test_add_audio_asset("Hat", "Hat.wav".into());
    // Leave a gap in the audio indices, so even the unfiltered row number is wrong.
    rig.app.mcp05_test_add_pattern_asset("Roll", "Roll.mid".into());
    rig.app.mcp05_test_add_audio_asset("Room", "Room.wav".into());
    let mut want = SamplerMapSave {
        slots: vec![
            SamplerSlotSave { asset: "Kick.wav".into(), root: 48, vel: 45 },
            SamplerSlotSave { asset: "Hat.wav".into(), root: 48, vel: 110 },
        ],
        ..Default::default()
    };
    rig.app.sampler_maps[0] = Some(want.clone());
    rig.plain = SMAP_HDR_W - 100.0;
    rig.settle();
    let closed = rig.button("#2 Hat");
    assert_eq!(closed.size(), rig.button("plain").size());
    let status = rig.app.status.clone();
    let all = ["search", "#0 Kick", "#1 Hat", "#3 Room"];
    rig.click("#2 Hat");
    assert_eq!(rig.listed(), all, "search above the available samples");
    assert!(rig.ctx.text_edit_focused());
    rig.type_text("rO");
    assert_eq!(rig.listed(), ["rO", "#3 Room"]);
    assert_eq!(rig.app.sampler_maps[0].as_ref(), Some(&want));
    rig.key(egui::Key::Escape, None);
    assert!(rig.list.is_empty());
    assert!(!rig.ctx.text_edit_focused());
    assert_eq!(rig.app.sampler_maps[0].as_ref(), Some(&want));
    assert_eq!(rig.app.status, status);
    assert_eq!(rig.button("#2 Hat"), closed);

    rig.click("#2 Hat");
    assert_eq!(rig.listed(), all, "reopening clears the search");
    rig.type_text("rO");
    rig.click("#3 Room");
    assert!(rig.list.is_empty());
    want.slots[1].asset = "Room.wav".into();
    assert_eq!(rig.app.sampler_maps[0].as_ref(), Some(&want));
    assert_eq!(rig.app.status, "sampler map: #2 > Room");
    assert_eq!(rig.button("#2 Room"), closed);
}
