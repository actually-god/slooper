//! v291/MCP-08 pins — `clips.*` (card t_2775f909).
//!
//! Pins drive the REAL dispatcher (`rpc::dispatch`, the v107 contract) and
//! read back through `clips.list` (observed-then-ack proof). Requirement ->
//! pin map: ~/.hermes/cache/scratch/slooper-v291/REQUIREMENTS.md.

use serde_json::json;

use crate::arrange::Clip;
use crate::mcp::testkit::{call, is_error, structured};
use crate::ui::{App, headless_app};

/// An audio asset of `len` samples; returns its id.
fn add_audio(app: &mut App, name: &str, len: usize) -> u32 {
    let id = app.assets.len() as u32;
    let data: std::sync::Arc<[f32]> = vec![0.25f32; len].into();
    app.assets.push(crate::assets::Asset::audio(
        id,
        name.into(),
        std::path::PathBuf::from("/tmp").join(format!("v291-{name}.wav")),
        data,
        false,
    ));
    id
}

/// A bounded clip of `len` samples at `pos` (back-to-back neighbours must
/// be BOUNDED or they run the whole source and overlap).
fn clip(asset: u32, pos: u64, len: u64) -> Clip {
    let mut c = Clip::new(asset, pos);
    c.play_len = Some(len);
    c
}

fn lane_positions(app: &App, t: usize, k: usize) -> Vec<u64> {
    app.arr.tracks[t].lanes[k].clips.iter().map(|c| c.pos).collect()
}

/// `clips.list` rows of one lane as (index, position).
fn listed(app: &mut App, t: usize, k: usize) -> Vec<(u64, u64)> {
    let s = structured(app, "clips.list", json!({"track": t, "lane": k}));
    s["tracks"][0]["lanes"][0]["clips"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["index"].as_u64().unwrap(), r["position"].as_u64().unwrap()))
        .collect()
}

// ── registration + declared flags ─────────────────────────────────────────

#[test]
fn v291_clips_table_registered() {
    let rows: Vec<(&str, bool, bool, bool)> = crate::mcp::tools::table()
        .iter()
        .map(|t| (t.name, t.read, t.destructive, t.idempotent))
        .collect();
    for (name, read, destr) in [
        ("clips.list", true, false),
        ("clips.move", false, false),
        ("clips.split", false, false),
        ("clips.delete", false, true),
        ("clips.trim", false, false),
    ] {
        let hit = rows.iter().find(|(n, ..)| *n == name);
        assert!(hit.is_some(), "{name} must be registered (v291)");
        let (_, r, d, _) = hit.unwrap();
        assert_eq!(*r, read, "{name}: readOnlyHint flag");
        assert_eq!(*d, destr, "{name}: destructiveHint flag");
    }
}

#[test]
fn v291_clips_read_only_latch_refuses_every_writer_not_the_reader() {
    let mut app = headless_app("v291latch");
    let a = add_audio(&mut app, "latch", 48_000);
    app.arr.insert(0, 0, clip(a, 0, 1_000));
    app.mcp_read_only = true;
    for (name, args) in [
        ("clips.move", json!({"track": 0, "lane": 0, "index": 0, "position": 5})),
        ("clips.split", json!({"track": 0, "lane": 0, "index": 0, "position": 500})),
        ("clips.delete", json!({"track": 0, "lane": 0, "index": 0})),
        ("clips.trim", json!({"track": 0, "lane": 0, "index": 0, "end": 800})),
    ] {
        let r = call(&mut app, name, args);
        assert_eq!(r["error"]["code"], -32003, "{name} refused while latched: {r}");
    }
    assert_eq!(app.arr.tracks[0].lanes[0].clips.len(), 1, "nothing was touched");
    assert_eq!(lane_positions(&app, 0, 0), vec![0]);
    let s = structured(&mut app, "clips.list", json!({}));
    assert_eq!(s["clip_count"], json!(1), "reads survive the latch");
    app.mcp_read_only = false;
    structured(&mut app, "clips.move", json!({"track": 0, "lane": 0, "index": 0, "position": 5}));
    assert_eq!(lane_positions(&app, 0, 0), vec![5], "hot unlatch");
}

// ── clips.list ────────────────────────────────────────────────────────────

#[test]
fn v291_clips_list_shape_and_filters() {
    let mut app = headless_app("v291list");
    let a = add_audio(&mut app, "kick", 48_000);
    let mut c = clip(a, 1_000, 2_000);
    c.cut = 100;
    c.gain = 0.5;
    c.fade_in = 10;
    c.color = Some(3);
    app.arr.insert(0, 0, c);
    app.arr.insert(0, 1, clip(a, 9_000, 500));
    app.arr.insert(2, 0, clip(a, 0, 100));
    app.select_one((0, 0, 0));

    let s = structured(&mut app, "clips.list", json!({}));
    assert_eq!(s["clip_count"], json!(3));
    assert_eq!(s["selected"], json!(1));
    assert_eq!(s["n_tracks"], json!(app.n_tracks));
    let t0 = &s["tracks"][0];
    assert_eq!(t0["track"], json!(0));
    assert_eq!(t0["lane_count"], json!(2), "a child lane exists");
    let r = &t0["lanes"][0]["clips"][0];
    for k in [
        "track", "lane", "index", "asset", "asset_name", "kind", "position", "length", "end", "cut",
        "pre_pad", "play_len", "source_len", "gain", "fade_in", "fade_out", "color", "color_name",
        "selected",
    ] {
        assert!(r.get(k).is_some(), "row carries {k}: {r}");
    }
    assert_eq!(r["asset"], json!(a));
    assert_eq!(r["asset_name"], json!("kick"));
    assert_eq!(r["kind"], json!("audio"));
    assert_eq!(r["position"], json!(1_000));
    assert_eq!(r["length"], json!(2_000));
    assert_eq!(r["end"], json!(3_000));
    assert_eq!(r["cut"], json!(100));
    assert_eq!(r["play_len"], json!(2_000));
    assert_eq!(r["gain"], json!(0.5));
    assert_eq!(r["fade_in"], json!(10));
    assert_eq!(r["color"], json!(3));
    assert_eq!(r["color_name"], json!("lime"));
    assert_eq!(r["selected"], json!(true));
    assert_eq!(t0["lanes"][1]["clips"][0]["selected"], json!(false));

    // filters
    let f = structured(&mut app, "clips.list", json!({"track": 2}));
    assert_eq!(f["tracks"].as_array().unwrap().len(), 1);
    assert_eq!(f["clip_count"], json!(1));
    let f = structured(&mut app, "clips.list", json!({"track": 0, "lane": 1}));
    assert_eq!(f["clip_count"], json!(1));
    assert_eq!(f["tracks"][0]["lanes"][0]["lane"], json!(1));
    // refusals
    let e = is_error(&mut app, "clips.list", json!({"lane": 0}));
    assert_eq!(e["error"], json!("invalid_params"));
    let e = is_error(&mut app, "clips.list", json!({"track": 99}));
    assert_eq!(e["error"], json!("out_of_range"));
    let e = is_error(&mut app, "clips.list", json!({"track": 0, "lane": 7}));
    assert_eq!(e["error"], json!("out_of_range"));
}

#[test]
fn v291_clips_list_kinds_midi_and_audio() {
    let mut app = headless_app("v291kinds");
    let audio = add_audio(&mut app, "a", 1_000);
    let id = app.assets.len() as u32;
    let pat = std::sync::Arc::new(crate::midipat::Pattern::new(120));
    app.assets.push(crate::assets::Asset::midi(
        id,
        "m".into(),
        std::path::PathBuf::from("/tmp/v291-m.mid"),
        pat,
        false,
    ));
    app.arr.insert(0, 0, clip(audio, 0, 100));
    app.arr.insert(0, 0, Clip::new(id, 5_000));
    let s = structured(&mut app, "clips.list", json!({"track": 0, "lane": 0}));
    let rows = s["tracks"][0]["lanes"][0]["clips"].as_array().unwrap().clone();
    assert_eq!(rows[0]["kind"], json!("audio"));
    assert_eq!(rows[1]["kind"], json!("midi"));
}

// ── addressing laws ───────────────────────────────────────────────────────

#[test]
fn v291_clips_address_revalidated_per_write() {
    let mut app = headless_app("v291addr");
    let a = add_audio(&mut app, "x", 48_000);
    app.arr.insert(0, 0, clip(a, 0, 1_000));
    for (args, needle) in [
        (json!({"track": 99, "lane": 0, "index": 0, "position": 1}), "no track 99"),
        (json!({"track": 0, "lane": 5, "index": 0, "position": 1}), "no lane 5"),
        (json!({"track": 0, "lane": 0, "index": 3, "position": 1}), "no index 3"),
    ] {
        let e = is_error(&mut app, "clips.move", args);
        assert_eq!(e["error"], json!("not_found"), "{e}");
        assert!(e["message"].as_str().unwrap().contains(needle), "{e}");
    }
    // Missing / non-integer address parts are invalid_params, not a panic.
    let e = is_error(&mut app, "clips.move", json!({"track": 0, "lane": 0, "position": 1}));
    assert_eq!(e["error"], json!("invalid_params"));
    let e = is_error(&mut app, "clips.move", json!({"track": -1, "lane": 0, "index": 0, "position": 1}));
    assert_eq!(e["error"], json!("invalid_params"));
    assert_eq!(lane_positions(&app, 0, 0), vec![0], "refusals never write");
}

#[test]
fn v291_clips_stale_guard_refuses_a_shifted_address() {
    let mut app = headless_app("v291stale");
    let a = add_audio(&mut app, "a", 48_000);
    let b = add_audio(&mut app, "b", 48_000);
    app.arr.insert(0, 0, clip(a, 0, 1_000));
    app.arr.insert(0, 0, clip(b, 2_000, 1_000));
    // The agent listed index 1 = (asset b @ 2000); another writer then
    // deleted index 0, so b now sits at index 0.
    structured(&mut app, "clips.delete", json!({"track": 0, "lane": 0, "index": 0}));
    let e = is_error(
        &mut app,
        "clips.move",
        json!({"track": 0, "lane": 0, "index": 0, "expect_asset": a, "position": 77}),
    );
    assert_eq!(e["error"], json!("not_found"));
    assert!(e["message"].as_str().unwrap().contains("stale address"), "{e}");
    let e = is_error(
        &mut app,
        "clips.move",
        json!({"track": 0, "lane": 0, "index": 0, "expect_pos": 0, "position": 77}),
    );
    assert!(e["message"].as_str().unwrap().contains("expect_pos"), "{e}");
    assert_eq!(lane_positions(&app, 0, 0), vec![2_000]);
    // The matching guard passes.
    structured(
        &mut app,
        "clips.move",
        json!({"track": 0, "lane": 0, "index": 0, "expect_asset": b, "expect_pos": 2_000, "position": 77}),
    );
    assert_eq!(lane_positions(&app, 0, 0), vec![77]);
}

// ── clips.move ────────────────────────────────────────────────────────────

#[test]
fn v291_clips_move_position_trio_and_ack_is_observed() {
    let mut app = headless_app("v291mv");
    let a = add_audio(&mut app, "m", 48_000);
    app.arr.insert(0, 0, clip(a, 0, 1_000));
    let s = structured(&mut app, "clips.move", json!({"track": 0, "lane": 0, "index": 0, "position": 4_321}));
    assert_eq!(s["clip"]["position"], json!(4_321), "ack = observed row: {s}");
    assert_eq!(app.arr.tracks[0].lanes[0].clips[0].pos, 4_321, "the arrangement really moved");
    assert!(s["status"].as_str().unwrap().contains("MCP"));
    assert_eq!(listed(&mut app, 0, 0), vec![(0, 4_321)]);
    let sr = app.sample_rate as f64;
    structured(&mut app, "clips.move", json!({"track": 0, "lane": 0, "index": 0, "seconds": 2.0}));
    assert_eq!(app.arr.tracks[0].lanes[0].clips[0].pos, (2.0 * sr) as u64);
    structured(&mut app, "clips.move", json!({"track": 0, "lane": 0, "index": 0, "bar": 3}));
    assert_eq!(app.arr.tracks[0].lanes[0].clips[0].pos, 2 * app.bar_samples());
    let p = app.arr.tracks[0].lanes[0].clips[0].pos;
    structured(&mut app, "clips.move", json!({"track": 0, "lane": 0, "index": 0, "position": p}));
    assert_eq!(app.arr.tracks[0].lanes[0].clips[0].pos, p, "idempotent");
    let e = is_error(&mut app, "clips.move", json!({"track": 0, "lane": 0, "index": 0, "position": 1, "bar": 2}));
    assert_eq!(e["error"], json!("invalid_params"));
    let e = is_error(&mut app, "clips.move", json!({"track": 0, "lane": 0, "index": 0}));
    assert!(e["message"].as_str().unwrap().contains("at least one"), "{e}");
    let e = is_error(&mut app, "clips.move", json!({"track": 0, "lane": 0, "index": 0, "bar": 0}));
    assert_eq!(e["error"], json!("invalid_params"));
    let e = is_error(&mut app, "clips.move", json!({"track": 0, "lane": 0, "index": 0, "position": 9_000_000_000_000_000u64}));
    assert_eq!(e["error"], json!("out_of_range"));
    assert_eq!(app.arr.tracks[0].lanes[0].clips[0].pos, p, "refusals never write");
}

#[test]
fn v291_clips_move_lane_and_track_name_the_new_address() {
    let mut app = headless_app("v291lane");
    let a = add_audio(&mut app, "l", 48_000);
    for p in [0u64, 2_000, 4_000] {
        app.arr.insert(0, 0, clip(a, p, 1_000));
    }
    // Middle clip -> a NEW child lane (to_lane == lane count = 1).
    let s = structured(&mut app, "clips.move", json!({"track": 0, "lane": 0, "index": 1, "to_lane": 1}));
    assert_eq!(app.arr.tracks[0].lanes.len(), 2, "a new child lane was appended");
    assert_eq!(s["clip"]["lane"], json!(1));
    assert_eq!(s["clip"]["index"], json!(0));
    assert_eq!(s["clip"]["position"], json!(2_000));
    assert_eq!(s["from"], json!({"track": 0, "lane": 0, "index": 1}));
    assert_eq!(lane_positions(&app, 0, 0), vec![0, 4_000], "the source lane's later clip shifted down");
    // Cross-track with an explicit lane.
    let s = structured(
        &mut app,
        "clips.move",
        json!({"track": 0, "lane": 0, "index": 1, "to_track": 3, "to_lane": 0}),
    );
    assert_eq!(s["clip"]["track"], json!(3));
    assert_eq!(s["clip"]["lane"], json!(0));
    assert_eq!(lane_positions(&app, 3, 0), vec![4_000]);
    assert_eq!(lane_positions(&app, 0, 0), vec![0]);
    // Lane + position together (the drag's order: position then hop).
    let s = structured(
        &mut app,
        "clips.move",
        json!({"track": 3, "lane": 0, "index": 0, "to_track": 1, "position": 100}),
    );
    assert_eq!(s["clip"]["track"], json!(1));
    assert_eq!(s["clip"]["position"], json!(100));
    // Out-of-range destinations refuse WITHOUT applying the position half.
    let before = lane_positions(&app, 1, 0);
    let e = is_error(&mut app, "clips.move", json!({"track": 1, "lane": 0, "index": 0, "to_lane": 9, "position": 999}));
    assert_eq!(e["error"], json!("out_of_range"), "{e}");
    let e = is_error(&mut app, "clips.move", json!({"track": 1, "lane": 0, "index": 0, "to_track": 99, "position": 999}));
    assert_eq!(e["error"], json!("out_of_range"), "{e}");
    assert_eq!(lane_positions(&app, 1, 0), before, "atomic validation: no half-applied move");
}

#[test]
fn v291_clips_move_lane_move_clears_selection_pure_move_keeps_it() {
    let mut app = headless_app("v291sel");
    let a = add_audio(&mut app, "s", 48_000);
    app.arr.insert(0, 0, clip(a, 0, 1_000));
    app.arr.insert(0, 0, clip(a, 2_000, 1_000));
    app.select_one((0, 0, 1));
    structured(&mut app, "clips.move", json!({"track": 0, "lane": 0, "index": 1, "position": 3_000}));
    assert_eq!(app.sel_clips, vec![(0, 0, 1)], "a pure position move keeps the selection");
    structured(&mut app, "clips.move", json!({"track": 0, "lane": 0, "index": 0, "to_lane": 1}));
    assert!(app.sel_clips.is_empty(), "an index-shifting move drops the id-based selection");
    assert!(app.sel_anchor.is_none());
}

#[test]
fn v291_clips_move_overlap_is_allowed_and_reports_crossfade() {
    let mut app = headless_app("v291xf");
    let a = add_audio(&mut app, "xf", 48_000);
    app.arr.insert(0, 0, clip(a, 0, 4_000));
    app.arr.insert(0, 0, clip(a, 10_000, 4_000));
    let s = structured(&mut app, "clips.move", json!({"track": 0, "lane": 0, "index": 1, "position": 3_000}));
    let xf = s["crossfades"].as_array().unwrap();
    assert_eq!(xf.len(), 1, "the new same-lane overlap is a CLIP-XF pair: {s}");
    assert_eq!(xf[0]["with_index"], json!(0));
    assert_eq!(xf[0]["start"], json!(3_000));
    assert_eq!(xf[0]["end"], json!(4_000));
    assert_eq!(xf[0]["fades"], json!("in"), "the later row fades IN");
    let s = structured(&mut app, "clips.move", json!({"track": 0, "lane": 0, "index": 1, "position": 8_000}));
    assert!(s["crossfades"].as_array().unwrap().is_empty());
}

// ── clips.split ───────────────────────────────────────────────────────────

#[test]
fn v291_clips_split_names_both_halves_and_shifts_later_clips() {
    let mut app = headless_app("v291split");
    let a = add_audio(&mut app, "sp", 120_000);
    for p in [0u64, 30_000, 60_000] {
        app.arr.insert(0, 0, clip(a, p, 30_000));
    }
    let s = structured(&mut app, "clips.split", json!({"track": 0, "lane": 0, "index": 1, "position": 45_000}));
    assert_eq!(s["at"], json!(45_000));
    assert_eq!(s["left"]["index"], json!(1));
    assert_eq!(s["right"]["index"], json!(2));
    assert_eq!(s["left"]["position"], json!(30_000));
    assert_eq!(s["left"]["length"], json!(15_000));
    assert_eq!(s["right"]["position"], json!(45_000));
    assert_eq!(s["right"]["length"], json!(15_000));
    assert_eq!(s["lane_clip_count"], json!(4));
    assert_eq!(lane_positions(&app, 0, 0), vec![0, 30_000, 45_000, 60_000], "the later clip shifted to index 3");
    assert_eq!(listed(&mut app, 0, 0).len(), 4);
}

#[test]
fn v291_clips_split_default_is_the_playhead_like_the_s_key() {
    let mut app = headless_app("v291playhead");
    let a = add_audio(&mut app, "ph", 60_000);
    app.arr.insert(0, 0, clip(a, 0, 40_000));
    app.backend.engine.seek_to(10_000);
    let at = app.backend.engine.pos();
    assert!(at > 0, "the headless engine honours seek_to");
    let s = structured(&mut app, "clips.split", json!({"track": 0, "lane": 0, "index": 0}));
    assert_eq!(s["at"], json!(at));
    assert_eq!(lane_positions(&app, 0, 0), vec![0, at]);
}

#[test]
fn v291_clips_split_refuses_outside_and_on_the_edges() {
    let mut app = headless_app("v291splitbad");
    let a = add_audio(&mut app, "sb", 60_000);
    app.arr.insert(0, 0, clip(a, 1_000, 4_000));
    for at in [0u64, 1_000, 5_000, 9_999] {
        let e = is_error(&mut app, "clips.split", json!({"track": 0, "lane": 0, "index": 0, "position": at}));
        assert_eq!(e["error"], json!("out_of_range"), "at {at}: {e}");
        assert!(e["message"].as_str().unwrap().contains("strictly inside"), "{e}");
    }
    assert_eq!(app.arr.tracks[0].lanes[0].clips.len(), 1, "no refused split wrote");
}

#[test]
fn v291_clips_split_matches_the_s_key_body_exactly() {
    // The agent path and the S key share split_clips_at: same halves.
    let mut a1 = headless_app("v291eq1");
    let mut a2 = headless_app("v291eq2");
    for app in [&mut a1, &mut a2] {
        let a = add_audio(app, "eq", 90_000);
        let mut c = clip(a, 500, 60_000);
        c.cut = 7_000;
        c.fade_in = 100;
        c.fade_out = 200;
        app.arr.insert(0, 0, c);
    }
    a1.backend.engine.seek_to(20_000);
    let ph = a1.backend.engine.pos();
    a1.select_one((0, 0, 0));
    a1.split_selection(); // the S key's body
    structured(&mut a2, "clips.split", json!({"track": 0, "lane": 0, "index": 0, "position": ph}));
    let row = |app: &App, i: usize| {
        let c = app.arr.tracks[0].lanes[0].clips[i];
        (c.pos, c.cut, c.pre_pad, c.play_len, c.fade_in, c.fade_out)
    };
    assert_eq!(a1.arr.tracks[0].lanes[0].clips.len(), 2);
    assert_eq!(row(&a1, 0), row(&a2, 0), "left halves identical");
    assert_eq!(row(&a1, 1), row(&a2, 1), "right halves identical");
}

// ── clips.delete ──────────────────────────────────────────────────────────

#[test]
fn v291_clips_delete_single_shifts_and_leaves_assets() {
    let mut app = headless_app("v291del");
    let a = add_audio(&mut app, "d", 48_000);
    for p in [0u64, 2_000, 4_000] {
        app.arr.insert(0, 0, clip(a, p, 1_000));
    }
    let n_assets = app.assets.len();
    app.select_one((0, 0, 2));
    let s = structured(&mut app, "clips.delete", json!({"track": 0, "lane": 0, "index": 1}));
    assert_eq!(s["deleted"], json!(1));
    assert_eq!(s["removed"][0]["position"], json!(2_000), "names what it removed");
    assert_eq!(s["lanes_after"][0]["clips"].as_array().unwrap().len(), 2);
    assert_eq!(s["lanes_after"][0]["clips"][1]["index"], json!(1));
    assert_eq!(s["lanes_after"][0]["clips"][1]["position"], json!(4_000), "later clip shifted down");
    assert_eq!(lane_positions(&app, 0, 0), vec![0, 4_000]);
    assert_eq!(app.assets.len(), n_assets, "assets stay in the rack");
    assert!(app.sel_clips.is_empty(), "the Delete key's rule: selection cleared");
}

#[test]
fn v291_clips_delete_batch_is_one_consistent_listing() {
    let mut app = headless_app("v291batch");
    let a = add_audio(&mut app, "b", 48_000);
    for p in [0u64, 1_000, 2_000, 3_000, 4_000] {
        app.arr.insert(0, 0, clip(a, p, 500));
    }
    app.arr.insert(1, 0, clip(a, 77, 500));
    let s = structured(
        &mut app,
        "clips.delete",
        json!({"clips": [
            {"track": 0, "lane": 0, "index": 4},
            {"track": 0, "lane": 0, "index": 0},
            {"track": 1, "lane": 0, "index": 0},
            {"track": 0, "lane": 0, "index": 2, "expect_pos": 2_000},
        ]}),
    );
    assert_eq!(s["deleted"], json!(4));
    assert_eq!(lane_positions(&app, 0, 0), vec![1_000, 3_000], "all addresses meant the ORIGINAL listing");
    assert!(app.arr.tracks[1].lanes[0].clips.is_empty());
    let lanes = s["lanes_after"].as_array().unwrap();
    assert_eq!(lanes.len(), 2, "one fresh row set per touched lane");
}

#[test]
fn v291_clips_delete_bad_address_in_a_batch_removes_nothing() {
    let mut app = headless_app("v291atomic");
    let a = add_audio(&mut app, "at", 48_000);
    for p in [0u64, 1_000] {
        app.arr.insert(0, 0, clip(a, p, 500));
    }
    let e = is_error(
        &mut app,
        "clips.delete",
        json!({"clips": [{"track": 0, "lane": 0, "index": 0}, {"track": 0, "lane": 0, "index": 9}]}),
    );
    assert_eq!(e["error"], json!("not_found"));
    let e = is_error(
        &mut app,
        "clips.delete",
        json!({"clips": [{"track": 0, "lane": 0, "index": 0, "expect_pos": 5}]}),
    );
    assert!(e["message"].as_str().unwrap().contains("stale"), "{e}");
    let e = is_error(
        &mut app,
        "clips.delete",
        json!({"clips": [{"track": 0, "lane": 0, "index": 0}, {"track": 0, "lane": 0, "index": 0}]}),
    );
    assert_eq!(e["error"], json!("invalid_params"), "duplicate address: {e}");
    let e = is_error(&mut app, "clips.delete", json!({"clips": []}));
    assert_eq!(e["error"], json!("invalid_params"));
    let e = is_error(
        &mut app,
        "clips.delete",
        json!({"track": 0, "lane": 0, "index": 0, "clips": [{"track": 0, "lane": 0, "index": 1}]}),
    );
    assert_eq!(e["error"], json!("invalid_params"), "flat + batch together is ambiguous");
    assert_eq!(lane_positions(&app, 0, 0), vec![0, 1_000], "a refused batch removed NOTHING");
}

#[test]
fn v291_clips_delete_disarms_grid_gestures() {
    let mut app = headless_app("v291gest");
    let a = add_audio(&mut app, "g", 48_000);
    app.arr.insert(0, 0, clip(a, 0, 1_000));
    app.auto_node = Some((0, 0, 0, 0));
    structured(&mut app, "clips.delete", json!({"track": 0, "lane": 0, "index": 0}));
    assert!(app.auto_node.is_none(), "index-holding gestures cancelled");
}

// ── clips.trim ────────────────────────────────────────────────────────────

#[test]
fn v291_clips_trim_right_edge_sets_play_len() {
    let mut app = headless_app("v291trimr");
    let a = add_audio(&mut app, "tr", 48_000);
    app.arr.insert(0, 0, Clip::new(a, 1_000)); // open: spans the whole 48k source
    let s = structured(&mut app, "clips.trim", json!({"track": 0, "lane": 0, "index": 0, "end": 11_000}));
    assert_eq!(s["clip"]["play_len"], json!(10_000), "{s}");
    assert_eq!(s["clip"]["end"], json!(11_000));
    assert_eq!(s["clip"]["position"], json!(1_000), "the left edge did not move");
    assert_eq!(s["clamped"], json!({"start": false, "end": false}));
    assert_eq!(app.arr.tracks[0].lanes[0].clips[0].play_len, Some(10_000), "the arrangement really changed");
    structured(&mut app, "clips.trim", json!({"track": 0, "lane": 0, "index": 0, "end": 49_000}));
    assert_eq!(app.arr.tracks[0].lanes[0].clips[0].play_len, None, "back at the source end = open again");
}

#[test]
fn v291_clips_trim_left_edge_eats_source_and_reveals_it_back() {
    let mut app = headless_app("v291triml");
    let a = add_audio(&mut app, "tl", 48_000);
    app.arr.insert(0, 0, Clip::new(a, 10_000));
    let s = structured(&mut app, "clips.trim", json!({"track": 0, "lane": 0, "index": 0, "start": 14_000}));
    assert_eq!(s["clip"]["position"], json!(14_000));
    assert_eq!(s["clip"]["cut"], json!(4_000));
    assert_eq!(s["clip"]["end"], json!(58_000), "the RIGHT edge stays where it was");
    let s = structured(&mut app, "clips.trim", json!({"track": 0, "lane": 0, "index": 0, "start": 12_000}));
    assert_eq!(s["clip"]["cut"], json!(2_000));
    assert_eq!(s["clip"]["pre_pad"], json!(0));
    let s = structured(&mut app, "clips.trim", json!({"track": 0, "lane": 0, "index": 0, "start": 0}));
    assert_eq!(s["clip"]["position"], json!(0));
    assert_eq!(s["clip"]["cut"], json!(0));
    assert_eq!(s["clip"]["pre_pad"], json!(10_000), "silence prepended: the audio still starts at 10_000");
}

#[test]
fn v291_clips_trim_both_edges_and_matches_the_drag_math() {
    // The agent path and the mouse drag share apply_clip_edge.
    let mut a1 = headless_app("v291tm1");
    let mut a2 = headless_app("v291tm2");
    for app in [&mut a1, &mut a2] {
        let a = add_audio(app, "tm", 48_000);
        let mut c = Clip::new(a, 5_000);
        c.cut = 3_000;
        app.arr.insert(0, 0, c);
    }
    structured(&mut a1, "clips.trim", json!({"track": 0, "lane": 0, "index": 0, "start": 8_000, "end": 30_000}));
    let c0 = a2.arr.tracks[0].lanes[0].clips[0];
    let alen = a2.asset_len(c0.asset);
    let r = |edge, c: &Clip| crate::ui::ClipResize {
        t: 0,
        lane: 0,
        c: 0,
        edge,
        pos0: c.pos,
        cut0: c.cut,
        end0: c.end(alen),
        pre_pad0: c.pre_pad,
    };
    a2.apply_clip_edge(r(1, &c0), 30_000, 1);
    let c1 = a2.arr.tracks[0].lanes[0].clips[0];
    a2.apply_clip_edge(r(0, &c1), 8_000, 1);
    let g = |app: &App| {
        let c = app.arr.tracks[0].lanes[0].clips[0];
        (c.pos, c.cut, c.pre_pad, c.play_len)
    };
    assert_eq!(g(&a1), g(&a2));
    let c = a1.arr.tracks[0].lanes[0].clips[0];
    assert_eq!((c.pos, c.end(48_000)), (8_000, 30_000), "both requested edges landed");
}

#[test]
fn v291_clips_trim_midi_left_edge_clamps_and_says_so() {
    let mut app = headless_app("v291trimmidi");
    let id = app.assets.len() as u32;
    let pat = crate::midipat::Pattern::new(120);
    app.assets.push(crate::assets::Asset::midi(
        id,
        "mm".into(),
        std::path::PathBuf::from("/tmp/v291-mm.mid"),
        std::sync::Arc::new(pat),
        false,
    ));
    app.arr.insert(0, 0, Clip::new(id, 20_000));
    let before = app.arr.tracks[0].lanes[0].clips[0];
    let s = structured(&mut app, "clips.trim", json!({"track": 0, "lane": 0, "index": 0, "start": 5_000}));
    assert_eq!(s["clip"]["pre_pad"], json!(0), "MIDI never pads silence on the left: {s}");
    assert_eq!(s["clip"]["position"], json!(before.pos), "clamped at the source origin");
    assert_eq!(s["clamped"]["start"], json!(true), "the ack says the edge was clamped");
}

#[test]
fn v291_clips_trim_refusals() {
    let mut app = headless_app("v291trimbad");
    let a = add_audio(&mut app, "tb", 48_000);
    app.arr.insert(0, 0, clip(a, 10_000, 5_000));
    let e = is_error(&mut app, "clips.trim", json!({"track": 0, "lane": 0, "index": 0}));
    assert!(e["message"].as_str().unwrap().contains("start | end"), "{e}");
    let e = is_error(&mut app, "clips.trim", json!({"track": 0, "lane": 0, "index": 0, "end": 10_000}));
    assert_eq!(e["error"], json!("out_of_range"), "empty clip: {e}");
    let e = is_error(&mut app, "clips.trim", json!({"track": 0, "lane": 0, "index": 0, "start": 15_000}));
    assert_eq!(e["error"], json!("out_of_range"), "start at/after the end: {e}");
    let e = is_error(&mut app, "clips.trim", json!({"track": 0, "lane": 0, "index": 0, "start": 16_000, "end": 12_000}));
    assert_eq!(e["error"], json!("out_of_range"), "inverted: {e}");
    let c = app.arr.tracks[0].lanes[0].clips[0];
    assert_eq!((c.pos, c.cut, c.play_len), (10_000, 0, Some(5_000)), "refusals never write");
}

// ── seam discipline (source pins, concat-split needles) ───────────────────

fn active_lines(src: &str) -> Vec<&str> {
    src.lines().filter(|l| !l.trim_start().starts_with("//")).collect()
}

#[test]
fn v291_clips_module_never_pokes_clip_fields_directly() {
    let src = include_str!("../mcp_clips.rs");
    let prod = src.split("#[cfg(test)]").next().unwrap();
    let active = active_lines(prod).join("\n");
    // Needles are concat-built so this file's own literals never match.
    for bad in [
        concat!(".pos", " = "),
        concat!(".cut", " = "),
        concat!(".play_len", " = "),
        concat!(".pre_pad", " = "),
        concat!("lane.clips", ".remove("),
        concat!("clips", ".insert("),
        concat!("clips", ".push("),
        concat!("arr.remove", "_clip("),
    ] {
        assert!(
            !active.contains(bad),
            "mcp_clips must reach the arrangement through the grid seams only, found `{bad}`"
        );
    }
    for need in [
        concat!("app.delete", "_clips("),
        concat!("app.split_clips", "_at("),
        concat!("app.apply_clip", "_edge("),
        concat!("app.arr.move", "_clip("),
        concat!("app.arr.move_clip", "_to("),
    ] {
        assert!(active.contains(need), "mcp_clips must call the seam `{need}`");
    }
}

#[test]
fn v291_clips_gui_paths_share_the_extracted_seams() {
    // The S key + Delete route through the extracted fns, and the
    // edge-resize drag calls apply_clip_edge instead of carrying its own math.
    let ui = include_str!("../../ui.rs");
    let prod = ui.split("\nmod tests").next().expect("tests module boundary");
    let active = active_lines(prod).join("\n");
    for need in [
        concat!("self.delete", "_clips(&ids)"),
        concat!("self.split_clips", "_at(&ids, ph)"),
        concat!("app.apply_clip", "_edge(r, cand, unit)"),
    ] {
        assert!(active.contains(need), "GUI path must call `{need}`");
    }
    let n = active.matches(concat!("let (new_pad", ", new_cut)")).count();
    assert_eq!(n, 1, "the left-edge math lives in apply_clip_edge ONLY (found {n})");
}
