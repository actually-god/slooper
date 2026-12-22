//! v920 (card t_b8b367c1): a `*_sub` write must beat a stale custom 1/N
//! pick (MCP settings.set + project load), and the custom quantize/snap
//! grid rides the project file.
use super::*;
use crate::mcp::testkit::structured;
use serde_json::json;

fn write_sub(app: &mut App, name: &str, steps: u32) {
    let reply = structured(app, "settings.set", json!({"name": name, "value": steps}));
    assert_eq!(reply["applied"], "live");
    assert_eq!(reply["value"], steps);
}

#[test]
fn v920_mcp_sub_write_clears_custom_pick() {
    let mut app = headless_app("v920mcp");
    app.snap_custom_presets = vec![7, 13];
    app.q_custom = Some(7);
    app.snap_custom = Some(13);
    app.auto_snap_custom = Some(7);
    app.open_auto_editor(None);
    assert_eq!(app.q_denom(), 7);
    assert_eq!(app.auto_edit.as_ref().unwrap().snap_denom(), 7);
    for name in ["q_sub", "snap_sub", "auto_snap_sub"] {
        write_sub(&mut app, name, 2);
    }
    assert_eq!((app.q_custom, app.snap_custom, app.auto_snap_custom), (None, None, None));
    assert_eq!(app.auto_edit.as_ref().unwrap().snap_denom(), quantize::denom_of_steps(2),
        "the open automation editor uses the written grid immediately");
    assert_eq!(app.q_denom(), quantize::denom_of_steps(2), "the written row is the EFFECTIVE grid");
    assert_eq!(app.snap_denom(), quantize::denom_of_steps(2));
    assert_eq!(app.snap_custom_presets, vec![7, 13], "the shared list is untouched");
}

#[test]
fn v920_mcp_sub_write_leaves_other_selectors_alone() {
    let mut app = headless_app("v920mcp2");
    app.snap_custom_presets = vec![7, 13];
    app.q_custom = Some(7);
    app.snap_custom = Some(13);
    write_sub(&mut app, "q_sub", 2);
    assert_eq!(app.q_custom, None);
    assert_eq!(app.snap_custom, Some(13), "only the matching selector drops its pick");
}

#[test]
fn v920_project_load_replaces_custom_grid() {
    let mut app = headless_app("v920load");
    app.snap_custom_presets = vec![7, 13];
    app.q_custom = Some(7);
    app.snap_custom = Some(13);
    // Project A recorded at a built-in grid: load drops the session pick.
    let mut pr = app.build_project("a".into());
    assert_eq!((pr.quantize.q_custom, pr.quantize.snap_custom), (Some(7), Some(13)), "save carries the pick");
    pr.quantize.q_custom = None;
    pr.quantize.snap_custom = None;
    pr.quantize.q_sub = 2;
    pr.quantize.snap_sub = 2;
    app.apply_load(Path::new("."), &pr, &LoadSel::all());
    assert_eq!((app.q_custom, app.snap_custom), (None, None));
    assert_eq!(app.q_denom(), quantize::denom_of_steps(2));
    assert_eq!(app.snap_denom(), quantize::denom_of_steps(2));
}

#[test]
fn v920_project_custom_grid_roundtrips_and_adopts() {
    let mut a = headless_app("v920rt_a");
    a.snap_custom_presets = vec![7, 13];
    a.q_custom = Some(7);
    a.snap_custom = Some(13);
    let pr = a.build_project("rt".into());
    let json = serde_json::to_string(&pr).unwrap();
    let back: Project = serde_json::from_str(&json).unwrap();
    // A fresh session WITHOUT the presets (another machine).
    let mut b = headless_app("v920rt_b");
    assert!(b.snap_custom_presets.is_empty());
    b.apply_load(Path::new("."), &back, &LoadSel::all());
    assert_eq!((b.q_custom, b.snap_custom), (Some(7), Some(13)));
    assert_eq!(b.q_denom(), 7);
    assert_eq!(b.snap_denom(), 13);
    assert!(b.snap_custom_presets.contains(&7) && b.snap_custom_presets.contains(&13), "adopted into the list");
    // Built-in projects never write the keys (old files stay byte-clean).
    let mut c = headless_app("v920rt_c");
    c.q_custom = None;
    c.snap_custom = None;
    let j = serde_json::to_string(&c.build_project("c".into())).unwrap();
    assert!(!j.contains("q_custom") && !j.contains("snap_custom"), "{j}");
}
