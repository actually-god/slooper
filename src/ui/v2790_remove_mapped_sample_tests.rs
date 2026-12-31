//! v2790 (card t_597938a4): sampler key maps and drum pads store file paths.
//! Removing a sample from the project drops what plays it, so that nothing
//! loads the file again.
use super::v1093_native_synth_scroll_pins::run;
use super::v1303_grain_window_pins::{open, texts};
use super::*;

fn wav(tag: &str, name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sp-uity-{tag}")).join("samples");
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(format!("{name}.wav"));
    let data: Vec<f32> = (0..4_800).map(|i| (i as f32 * 0.1).sin() * 0.4).collect();
    crate::audio_io::export(&p, 48_000, &data, crate::audio_io::ExportFormat::Wav).unwrap();
    p
}

fn slot(path: &Path, root: u8) -> crate::config::SamplerSlotSave {
    crate::config::SamplerSlotSave { asset: path.to_string_lossy().into_owned(), root, vel: 127 }
}

fn map(slots: Vec<crate::config::SamplerSlotSave>) -> Option<crate::config::SamplerMapSave> {
    Some(crate::config::SamplerMapSave { slots, mode: 1, ..Default::default() })
}

/// "keep" and "gone" in the project. Track 0 is a sampler with its window
/// open, track 1 one without, track 2 has another synth over an old map.
fn rig(tag: &str) -> (App, egui::Context, PathBuf, PathBuf) {
    let (mut app, ctx) = open(tag, "sampler");
    let (gone, keep) = (wav(tag, "gone"), wav(tag, "keep"));
    for p in [&gone, &keep] {
        app.ensure_asset(p).unwrap_or_else(|| panic!("{}", app.status));
    }
    app.set_track_synth_stem(1, "sampler");
    app.set_track_synth_stem(2, "fm");
    app.sampler_maps[0] = map(vec![slot(&gone, 36), slot(&keep, 48), slot(&gone, 60)]);
    app.sampler_maps[1] = map(vec![slot(&keep, 50)]);
    app.sampler_maps[2] = map(vec![slot(&gone, 40)]);
    app.refresh_sampler_maps();
    app.set_smap_sel(0, Some(1));
    run(&mut app, &ctx, vec![]);
    (app, ctx, gone, keep)
}

fn at(app: &App, path: &Path) -> Option<usize> {
    app.assets.iter().position(|a| a.path == path)
}

fn slots(app: &App, t: usize) -> &[crate::config::SamplerSlotSave] {
    &app.sampler_maps[t].as_ref().expect("the map itself stays").slots
}

/// What the live sampler of track `t` plays.
fn live(app: &App, t: usize) -> Vec<(u32, u8, u8)> {
    match app.track_synth_inst[t].as_deref() {
        Some(SynthHandle::Script(i)) => i.map_snapshot().0,
        _ => panic!("track {t} plays a script synth: {}", app.status),
    }
}

/// The removed file is nowhere, also after everything that loads mapped files.
fn assert_gone(app: &mut App, ctx: &egui::Context, gone: &Path, keep: &Path) {
    app.refresh_sampler_maps();
    for _ in 0..3 {
        run(app, ctx, vec![]);
    }
    assert_eq!(at(app, gone), None, "it came back into the project");
    let k = at(app, keep).expect("the other sample stays") as u32;
    assert_eq!(slots(app, 0), [slot(keep, 48)]);
    assert_eq!(slots(app, 1), [slot(keep, 50)]);
    assert!(slots(app, 2).is_empty(), "a map behind another synth counts too");
    assert_eq!((live(app, 0), live(app, 1)), (vec![(k, 48, 127)], vec![(k, 50, 127)]));
    let saved = crate::config::Config::load().sampler_maps;
    assert_eq!(saved[..3], app.sampler_maps[..3], "a restart must not bring it back");
}

#[test]
fn v2790_removing_a_mapped_sample_drops_its_slots() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (mut app, ctx, gone, keep) = rig("v2790-map");
    // Delete key and Remove button. No clip uses the sample, so nothing asks.
    app.request_asset_removal(at(&app, &gone).unwrap());
    assert!(app.status.contains("removed"), "{}", app.status);
    assert!(app.status.ends_with("3 key-map slots dropped"), "{}", app.status);
    assert_gone(&mut app, &ctx, &gone, &keep);
    assert!(gone.exists(), "the file on disk stays");
    assert_eq!(app.sampler_maps[0].as_ref().unwrap().mode, 1, "the map keeps its settings");
    assert_eq!(app.smap_sel(0), Some(0), "the selection stays on its slot");
    let shown: Vec<String> = texts(&run(&mut app, &ctx, vec![])).into_iter().map(|(t, _)| t).collect();
    assert!(shown.iter().any(|t| t == "1 mapped"), "{shown:?}");
    assert!(shown.iter().any(|t| t.contains("keep")), "{shown:?}");
    assert!(!shown.iter().any(|t| t.contains("gone") && !t.contains("dropped")), "{shown:?}");

    // The last one leaves an empty map, which is silent.
    app.request_asset_removal(at(&app, &keep).unwrap());
    assert!(app.status.ends_with("2 key-map slots dropped"), "{}", app.status);
    run(&mut app, &ctx, vec![]);
    assert_eq!(at(&app, &keep), None);
    assert!(slots(&app, 0).is_empty() && live(&app, 0).is_empty());
    assert_eq!(app.smap_sel(0), None);
}

#[test]
fn v2790_every_way_to_remove_it_says_so() {
    if !crate::fx::rustc_available() {
        return;
    }
    let dropped = "3 key-map slots dropped";
    // The question about its clips, answered with yes.
    {
        let (mut app, ctx, gone, keep) = rig("v2790-ask");
        let k = at(&app, &gone).unwrap();
        app.arr.insert(0, 0, Clip::new(k as u32, 4_800));
        app.request_asset_removal(k);
        assert!(app.pending_confirm.is_some(), "clips would go, so it asks");
        run(&mut app, &ctx, vec![]);
        let shown = texts(&run(&mut app, &ctx, vec![]));
        assert_eq!(slots(&app, 0).len(), 3, "nothing goes before the answer");
        // Windows paint last, so the last "Remove" is the dialog's.
        let pos = shown.iter().rev().find(|(t, _)| t == "Remove").expect("the dialog").1.center();
        for pressed in [true, false] {
            let button = egui::PointerButton::Primary;
            let click = egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
            run(&mut app, &ctx, vec![egui::Event::PointerMoved(pos), click]);
        }
        assert!(app.pending_confirm.is_none(), "answered");
        assert!(app.status.ends_with(dropped), "{}", app.status);
        assert_gone(&mut app, &ctx, &gone, &keep);
    }
    // Deleting the file.
    {
        let (mut app, ctx, gone, keep) = rig("v2790-del");
        app.rack_del(&gone.to_string_lossy());
        assert!(app.status.ends_with(dropped), "{}", app.status);
        assert!(!gone.exists());
        assert_gone(&mut app, &ctx, &gone, &keep);
    }
    // MCP.
    {
        let (mut app, ctx, gone, keep) = rig("v2790-mcp");
        let k = at(&app, &gone).unwrap();
        let args = serde_json::json!({ "asset": k });
        let out = crate::mcp::testkit::structured(&mut app, "assets.remove", args);
        assert!(out["status"].as_str().unwrap().ends_with(dropped), "{out}");
        assert_gone(&mut app, &ctx, &gone, &keep);
    }
}

#[test]
fn v2790_an_unmapped_sample_leaves_the_maps_alone() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (mut app, ctx, gone, keep) = rig("v2790-other");
    let extra = wav("v2790-other", "extra");
    let k = app.ensure_asset(&extra).expect("decodes");
    let before = app.sampler_maps.clone();
    app.request_asset_removal(k);
    assert!(app.status.ends_with("the file stays on disk"), "{}", app.status);
    run(&mut app, &ctx, vec![]);
    assert!(app.sampler_maps == before);
    assert_eq!(app.smap_sel(0), Some(1));
    assert!(at(&app, &gone).is_some() && at(&app, &keep).is_some());
}

/// A slot still naming the place its file was moved from plays the moved file.
#[test]
fn v2790_a_moved_file_does_not_come_back_through_its_old_path() {
    if !crate::fx::rustc_available() {
        return;
    }
    let tag = "v2790-moved";
    let (mut app, _ctx, gone, keep) = rig(tag);
    let dir = gone.parent().unwrap().to_path_buf();
    app.rack.push(RackFolder::new(dir.to_string_lossy()));
    let old = dir.join("before").join("gone.wav");
    app.sampler_maps[1] = map(vec![slot(&old, 36), slot(&keep, 50)]);
    app.remove_asset_at(at(&app, &gone).unwrap());
    app.refresh_sampler_maps();
    assert_eq!(at(&app, &gone), None, "it came back into the project");
    assert_eq!(slots(&app, 1), [slot(&keep, 50)]);
}

/// Trim and Quantize leave an unsaved edit on the file's path. The map plays
/// that one, so the file must not be loaded again next to it.
#[test]
fn v2790_an_edited_sample_is_not_loaded_again() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (mut app, ctx, gone, keep) = rig("v2790-edited");
    let n = app.assets.len();
    let k = at(&app, &gone).unwrap();
    app.assets[k].dirty = true;
    app.refresh_sampler_maps();
    run(&mut app, &ctx, vec![]);
    assert_eq!(app.assets.len(), n, "a second copy");
    // A click in the rack does load it again. Until both are gone, the map
    // plays the one that is left.
    let twin = app.ensure_asset(&gone).expect("decodes");
    assert_eq!(twin, n);
    app.request_asset_removal(twin);
    run(&mut app, &ctx, vec![]);
    assert_eq!((app.assets.len(), slots(&app, 0).len()), (n, 3), "{}", app.status);
    app.request_asset_removal(k);
    assert!(app.status.ends_with("3 key-map slots dropped"), "{}", app.status);
    assert_gone(&mut app, &ctx, &gone, &keep);
}

#[test]
fn v2790_a_removed_sample_does_not_come_back_through_a_drum_pad() {
    let tag = "v2790-pads";
    let mut app = headless_app(tag);
    app.sample_rate = 48_000;
    let ctx = egui::Context::default();
    let (gone, keep) = (wav(tag, "gone"), wav(tag, "keep"));
    for p in [&gone, &keep] {
        app.ensure_asset(p).unwrap_or_else(|| panic!("{}", app.status));
    }
    app.kit_mut(0)[0].asset_path = gone.to_string_lossy().into_owned();
    app.kit_mut(0)[1].asset_path = keep.to_string_lossy().into_owned();
    app.kit_mut(3)[2].asset_path = gone.to_string_lossy().into_owned();
    app.request_asset_removal(at(&app, &gone).unwrap());
    assert!(app.status.ends_with("2 drum pads silenced"), "{}", app.status);
    app.show_drums = true; // the open window loads the samples of all pads
    for _ in 0..3 {
        run(&mut app, &ctx, vec![]);
    }
    assert_eq!(at(&app, &gone), None, "it came back into the project");
    assert!(app.kit(0)[0].asset_path.is_empty() && app.kit(3)[2].asset_path.is_empty());
    assert_eq!(app.kit(0)[1].asset, at(&app, &keep), "the other pad still plays");
    assert_eq!(app.kit(0)[0].name, default_drum_kit()[0].name, "the pad itself stays");
}
