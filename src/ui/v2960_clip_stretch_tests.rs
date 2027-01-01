//! v2960 (card t_52ce4b11): a clip's time stretch belongs to that one
//! placement and survives save/load and copy/paste. Split and the edge
//! arithmetic are pinned in `arrange.rs`.
use super::*;
use crate::arrange::Stretch;

/// Two placements of one 4800-sample sample; the first is stretched to 7001.
fn rig(tag: &str) -> (App, u32) {
    let dir = std::env::temp_dir().join(format!("sp-uity-{tag}-wav"));
    std::fs::create_dir_all(&dir).unwrap();
    let wav = dir.join("tone.wav");
    let data: Vec<f32> = (0..4_800).map(|i| (i as f32 * 0.1).sin() * 0.4).collect();
    crate::audio_io::export(&wav, 48_000, &data, crate::audio_io::ExportFormat::Wav).unwrap();
    let mut app = headless_app(tag);
    app.sample_rate = 48_000;
    app.backend.engine.set_sample_rate(48_000);
    let a = app.ensure_asset(&wav).unwrap() as u32;
    let alen = app.asset_len(a);
    assert_eq!(alen, 4_800);
    app.arr.insert(0, 0, Clip::new(a, 1_000).stretch_right_to(8_001, alen));
    app.arr.insert(0, 0, Clip::new(a, 20_000));
    (app, a)
}

#[test]
fn v2960_stretch_reloads_exactly_and_leaves_the_sibling_and_source_alone() {
    let (app, a) = rig("v2960load");
    let source = app.assets[a as usize].data.to_vec();
    let pr = app.build_project("v2960".into());
    assert_eq!(pr.file_version(), project::VERSION, "0.26 would drop the stretch: it has to refuse");
    let dir = std::env::temp_dir().join(format!("sl-v2960-{}", std::process::id()));
    let path = project::project_path(&dir, "v2960");
    project::save(&path, &pr).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"version\": 5"));
    assert_eq!(text.matches("\"stretch\": [").count(), 1, "the sibling writes no stretch");

    let back = project::load(&path).unwrap();
    let mut other = headless_app("v2960load2");
    other.sample_rate = 48_000;
    other.apply_load(&dir, &back, &LoadSel::all());
    let clips = &other.arr.tracks[0].lanes[0].clips;
    assert_eq!(clips[..], app.arr.tracks[0].lanes[0].clips[..], "every field reloads exactly");
    assert_eq!((clips[0].pos, clips[0].end(4_800)), (1_000, 8_001));
    assert_eq!(clips[0].stretch, Stretch::from((7_001, 4_800)));
    assert_eq!(clips[1], Clip::new(a, 20_000));
    assert_eq!(app.assets[a as usize].data.to_vec(), source);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A project without a stretched clip keeps its format and its bytes.
#[test]
fn v2960_old_projects_load_unstretched_and_save_as_before() {
    let old: ProjClip = serde_json::from_str(r#"{"asset":1,"pos":5,"cut":7,"play_len":9}"#).unwrap();
    assert!(old.stretch.is_identity());
    assert!(!serde_json::to_string(&old).unwrap().contains("stretch"));
    let broken: ProjClip = serde_json::from_str(r#"{"asset":1,"pos":5,"stretch":[0,3]}"#).unwrap();
    assert!(broken.stretch.is_identity(), "a zero ratio repairs to unstretched");
    let (mut app, _) = rig("v2960old");
    app.arr.tracks[0].lanes[0].clips.remove(0);
    let pr = app.build_project("v2960".into());
    assert_eq!(pr.file_version(), project::BASE_VERSION);
}

#[test]
fn v2960_copies_keep_the_stretch() {
    let (mut app, a) = rig("v2960copy");
    let want = app.arr.tracks[0].lanes[0].clips[0];
    app.sel_clips = vec![(0, 0, 0)];
    app.clipboard_copy();
    app.clipboard_paste();
    let clips = app.arr.tracks[0].lanes.iter().flat_map(|l| &l.clips);
    let pasted: Vec<_> = clips.filter(|c| c.asset == a && c.pos == 0).collect();
    // v3060: the base lane was busy, so the copy carries the spill mark.
    assert_eq!(pasted, [&Clip { pos: 0, spill: true, ..want }]);
}

/// v3080: an engine fed straight from the arrangement plays the whole
/// stretched clip (it used to stop where the source ran out).
#[test]
fn v3080_a_stretched_clip_sounds_to_its_new_end() {
    let (app, _) = rig("v3080mix");
    let engine = &app.backend.engine;
    let assets = app.assets.iter().map(|a| a.data.clone()).collect::<Vec<_>>();
    engine.set_project(Arc::new(assets), Arc::new(app.arr.clone()), 30_000);
    let mix = engine.render_project().expect("project renders");
    let loud = |r: std::ops::Range<usize>| mix[r].iter().any(|x| x.abs() > 0.1);
    assert!(loud(1_000..1_100) && loud(5_800..6_000) && loud(7_900..8_001));
    assert!(!mix[..1_000].iter().chain(&mix[8_001..20_000]).any(|x| *x != 0.0), "silent outside the clip");
}

/// v3080: merging writes what playback and export sound like, stretch included.
#[test]
fn v3080_merge_keeps_the_stretched_sound() {
    let (mut app, _) = rig("v3080merge");
    app.backend.engine.set_loop_pan(0, 0.5);
    // A third clip starts inside the stretched one: merging adds them up.
    let a = app.arr.tracks[0].lanes[0].clips[0].asset;
    app.arr.insert(0, 1, Clip { gain: 0.5, ..Clip::new(a, 6_000) });
    let all = [(0, 0, 0), (0, 0, 1), (0, 1, 0)];
    let (from, heard) = app.capture_export_snapshot().prepare().render_selection(&all).expect("selection renders");
    app.sel_clips = all.to_vec();
    app.merge_selection();
    let merged = app.arr.tracks[0].lanes[0].clips[0];
    assert_eq!((merged.pos, from), (1_000, 1_000), "{}", app.status);
    let data = &app.assets[merged.asset as usize].data;
    assert_eq!(data.len(), heard.len());
    let worst = data.iter().zip(&heard).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(worst < 1e-6, "merge differs from export by {worst}");
}

/// v3720 (card t_d082e255): a MIDI merge writes what playback plays: each
/// clip's trim and stretch, for notes and controllers.
#[test]
fn v3720_midi_merge_keeps_trims_and_stretch() {
    use crate::midipat::{Cc, Note};
    let mut app = headless_app("v3720merge");
    app.sample_rate = 48_000;
    app.backend.engine.set_sample_rate(48_000);
    let mut pat = Pattern::new(120); // a tick is 50 samples
    pat.len_ticks = 960;
    for (start, len) in [(0, 240), (240, 240), (720, 120)] {
        pat.notes.push(Note { ch: 0, note: 60, vel: 100, press: 0, start, len, bend: None });
    }
    pat.ccs.push(Cc { ch: 0, num: 1, val: 9, at: 360 });
    let a = app.assets.len() as u32;
    app.assets.push(Asset::midi(a, "m".into(), PathBuf::new(), Arc::new(pat), false));
    let alen = app.asset_len(a);
    assert_eq!(alen, 48_000);
    // Without its first 240 ticks: as it is, twice as long, then only 240 long.
    let cut = Clip { cut: 12_000, ..Clip::new(a, 0) };
    let clips = [
        cut,
        Clip { pos: 48_000, ..cut }.stretch_right_to(48_000 + 72_000, alen),
        Clip { pos: 144_000, play_len: Some(12_000), ..cut },
    ];
    app.arr.tracks[0].lanes[0].clips = clips.to_vec();
    app.sel_clips = vec![(0, 0, 0), (0, 0, 1), (0, 0, 2)];
    app.merge_selection();
    let out = app.assets.last().unwrap().pattern.clone().expect("a MIDI merge");
    let notes: Vec<_> = out.notes.iter().map(|n| (n.start, n.len)).collect();
    assert_eq!(notes, [(0, 240), (480, 120), (960, 480), (1920, 240), (2880, 240)], "{}", app.status);
    assert_eq!(out.ccs.iter().map(|e| e.at).collect::<Vec<_>>(), [120, 1200, 3000]);
}
