//! v2570 (card t_70ce8167): a synth's picked sample is a place in the asset
//! table. Removing a rack asset must leave every synth on the sample it had,
//! and a synth whose own sample is removed plays nothing.
use super::v1093_native_synth_scroll_pins::run;
use super::v1303_grain_window_pins::{open, texts};
use super::*;

const NAMES: [&str; 4] = ["one", "two", "three", "four"];

fn wav(tag: &str, name: &str, step: f32) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sp-uity-{tag}")).join("samples");
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(format!("{name}.wav"));
    let data: Vec<f32> = (0..24_000).map(|i| (i as f32 * step).sin() * 0.4).collect();
    crate::audio_io::export(&p, 48_000, &data, crate::audio_io::ExportFormat::Wav).unwrap();
    p
}

/// Four rack samples, and `stem` on tracks 1, 2 and 3 playing "one", "two"
/// and "three". No synth window was ever opened, so a sampler has no key map.
fn rig(tag: &str, stem: &str) -> App {
    let mut app = headless_app(tag);
    for (k, name) in NAMES.iter().enumerate() {
        let p = wav(tag, name, 0.05 + 0.06 * k as f32);
        assert_eq!(app.ensure_asset(&p), Some(k), "{}", app.status);
    }
    for t in 0..3 {
        app.set_track_synth_stem(t, stem);
        app.sampler_set_asset(t, t);
        assert!(app.sampler_maps[t].is_none(), "no window was opened");
    }
    app
}

fn inst(app: &App, t: usize) -> Arc<crate::synth::Instance> {
    match app.track_synth_inst[t].as_deref() {
        Some(SynthHandle::Script(i)) => i.clone(),
        _ => panic!("track {t} plays a script synth: {}", app.status),
    }
}

/// The sample track `t`'s live synth is on; the saved settings must agree.
fn picked(app: &App, t: usize) -> Option<&str> {
    let live = inst(app, t).values();
    assert_eq!(app.track_synth_params[t], live, "track {t}: saved and live settings");
    app.assets.get(live[0] as usize).map(|a| a.name.as_str())
}

/// Half a second of C4 from `voice`, which plays the app's own assets.
fn render(app: &App, voice: &crate::synth::Instance) -> Vec<f32> {
    crate::synth::set_host_assets(Arc::new(app.assets.iter().map(|a| a.data.clone()).collect()), 48_000);
    let mut params = [0.0f32; crate::synth::MAX_PARAMS];
    voice.read_params(&mut params);
    let mut out = vec![0.0f32; 24_000];
    // SAFETY: this test owns the instance.
    unsafe { voice.process_into(&mut [], &params) };
    voice.note_on(0, 60, 127);
    unsafe { voice.process_into(&mut out, &params) };
    out
}

/// What the track plays, and what an export of it plays.
fn sounds(app: &App, t: usize) -> [Vec<f32>; 2] {
    let live = inst(app, t);
    [live.spawn_fresh(), live.spawn_as_set()].map(|v| render(app, &v.expect("fresh copy")))
}

fn loud(audio: &[f32]) -> bool {
    audio.iter().any(|x| x.abs() > 0.01)
}

#[test]
fn v2570_removing_an_earlier_asset_keeps_every_picked_sample() {
    if !crate::fx::rustc_available() {
        return;
    }
    for stem in ["granular", "sampler"] {
        let mut app = rig(&format!("v2570-keep-{stem}"), stem);
        let before = [sounds(&app, 1), sounds(&app, 2)];
        assert!(before.iter().flatten().all(|a| loud(a)), "{stem}: audible before");

        app.remove_asset_at(0);
        assert_eq!(picked(&app, 1), Some("two"), "{stem}");
        assert_eq!(picked(&app, 2), Some("three"), "{stem}");
        assert!([sounds(&app, 1), sounds(&app, 2)] == before, "{stem}: the sound did not change");

        // An asset after the picked one moves nothing.
        app.remove_asset_at(2);
        assert_eq!(app.assets.len(), 2);
        assert_eq!((picked(&app, 1), picked(&app, 2)), (Some("two"), Some("three")), "{stem}");
        assert!([sounds(&app, 1), sounds(&app, 2)] == before, "{stem}: still the same sound");
    }
}

#[test]
fn v2570_removing_the_picked_asset_leaves_no_sample() {
    if !crate::fx::rustc_available() {
        return;
    }
    for stem in ["granular", "sampler"] {
        let tag = format!("v2570-gone-{stem}");
        let mut app = rig(&tag, stem);
        app.remove_asset_at(1);
        assert_eq!(picked(&app, 1), None, "{stem}: not a neighbour's");
        assert!(sounds(&app, 1).iter().all(|a| !loud(a)), "{stem}: silent");
        assert_eq!((picked(&app, 0), picked(&app, 2)), (Some("one"), Some("three")), "{stem}");

        // It stays that way through later removals, additions and a rebuild.
        let none = inst(&app, 1).values()[0];
        app.remove_asset_at(0);
        assert_eq!(inst(&app, 1).values()[0], none, "{stem}: an empty pick does not move");
        assert_eq!(picked(&app, 0), None, "{stem}");
        for n in 0..4 {
            let p = wav(&tag, &format!("new{n}"), 0.3);
            app.ensure_asset(&p).expect("decodes");
        }
        assert!(app.rebuild_track_synth(1));
        assert_eq!((picked(&app, 0), picked(&app, 1)), (None, None), "{stem}: nothing slides in");
        assert_eq!(picked(&app, 2), Some("three"), "{stem}");
        // Picking a sample again works as before.
        app.sampler_set_asset(1, 0);
        assert_eq!(picked(&app, 1), Some("three"), "{stem}");
    }
}

#[test]
fn v2570_a_mapped_sampler_follows_in_its_map_and_its_picker() {
    if !crate::fx::rustc_available() {
        return;
    }
    let mut app = rig("v2570-map", "sampler");
    app.sampler_maps[1] = Some(crate::config::SamplerMapSave {
        slots: vec![crate::config::SamplerSlotSave {
            asset: app.assets[1].path.to_string_lossy().into_owned(),
            root: 48,
            vel: 127,
        }],
        ..Default::default()
    });
    app.push_sampler_map(1);
    let before = sounds(&app, 1);
    assert!(before.iter().all(|a| loud(a)));
    app.remove_asset_at(0);
    assert_eq!(picked(&app, 1), Some("two"));
    assert_eq!(inst(&app, 1).map_snapshot().0, vec![(0, 48, 127)]);
    assert!(sounds(&app, 1) == before, "the sound did not change");
}

#[test]
fn v2570_the_window_and_the_saved_settings_follow_the_toolbar_remove() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (mut app, ctx) = open("v2570-win", "granular");
    for (k, name) in [(1, "lead"), (2, "picked")] {
        assert_eq!(app.ensure_asset(&wav("v2570-win", name, 0.2)), Some(k), "{}", app.status);
    }
    app.sampler_set_asset(0, 2);
    let shown = |app: &mut App| {
        let all = texts(&run(app, &ctx, vec![]));
        all.into_iter().map(|(t, _)| t).find(|t| t.starts_with('#')).expect("sample picker")
    };
    let saved = || {
        let cfg = crate::config::Config::load();
        (cfg.track_synth_params[0][0], cfg.track_synth_samples[0].clone())
    };
    assert_eq!(shown(&mut app), "#2  picked");

    // The Remove button's handler; no clips use these, so nothing asks first.
    app.request_asset_removal(0);
    assert_eq!(shown(&mut app), "#1  picked", "{}", app.status);
    let path = app.assets[1].path.to_string_lossy().into_owned();
    assert_eq!(saved(), (1.0, Some(path)));

    // A file a restart could not find is still noted on the track.
    app.track_synth_sample[0] = Some("/gone/old.wav".into());
    app.request_asset_removal(1);
    assert_eq!(shown(&mut app), "#999  \u{2014} no sample \u{2014}", "{}", app.status);
    assert_eq!(saved(), (999.0, None), "a restart cannot bring either back");
}
