//! v3460 (card t_aac5c39a): an edited automation curve is saved in the project.
//! A curve from a library folder becomes the project's own asset at the first
//! edit; the library file keeps its bytes. Real manager, grid, save and load.
use super::tests::{clear_canvas, click_pt, frame, frame_keys, galley_at_last, galley_centers, headless_app, moved, rmb};
use super::v2480_export_playhead_pins::SR;
use super::*;
use crate::automation::{Automation, Node, TARGET_TRACK_PAN};

const BAR: u64 = 2 * SR as u64; // 120 bpm, 4/4

struct Rig {
    app: App,
    ctx: egui::Context,
    /// The curve's file in the library folder, and its bytes.
    file: PathBuf,
    bytes: Vec<u8>,
    k: usize,
}

/// A three-node pan curve loaded from the library folder, its clip on track 1.
fn rig(tag: &str) -> Rig {
    let mut app = headless_app(tag);
    app.sample_rate = SR;
    clear_canvas(&mut app);
    let lib = PathBuf::from(&app.rack[0].path);
    let projects = lib.parent().unwrap().join("projects");
    std::fs::create_dir_all(&projects).unwrap();
    app.project_dir = projects.to_string_lossy().into_owned();
    let curve = Automation {
        target: TARGET_TRACK_PAN.into(),
        len_samples: BAR as i64,
        nodes: vec![Node { t: 0, v: 0.2, c: 0.0 }, Node { t: BAR as i64 / 2, v: 0.5, c: 0.0 }, Node { t: BAR as i64, v: 0.1, c: 0.0 }],
    };
    let file = lib.join("swell.slauto");
    let bytes = curve.to_json().unwrap().into_bytes();
    std::fs::write(&file, &bytes).unwrap();
    app.rack_rescan(0);
    let k = app.ensure_asset(&file).expect("the library curve loads");
    app.arr.insert(0, 0, Clip::new(k as u32, 0));
    let ctx = egui::Context::default();
    for _ in 0..3 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    assert!(!app.assets[k].project, "a library curve is not a project asset yet");
    Rig { app, ctx, file, bytes, k }
}

impl Rig {
    fn curve(&self) -> Automation {
        (**self.app.assets[self.k].automation.as_ref().expect("a curve")).clone()
    }

    fn library_untouched(&self, what: &str) {
        assert_eq!(std::fs::read(&self.file).unwrap(), self.bytes, "{what}: the library file changed");
    }

    fn save(&mut self) {
        self.app.do_save("song");
        assert!(self.app.pending_confirm.is_none());
        assert!(self.app.status.starts_with("saved project"), "{}", self.app.status);
    }

    fn undo(&mut self) {
        self.app.undo_project();
        frame_keys(&mut self.app, &self.ctx, vec![]);
    }

    /// The curve files in the project's own folder.
    fn project_files(&self) -> Vec<PathBuf> {
        let dir = PathBuf::from(&self.app.project_dir).join("song audio");
        let files = std::fs::read_dir(dir).into_iter().flatten().map(|e| e.unwrap().path());
        files.filter(|p| crate::assets::is_auto_file(p)).collect()
    }

    /// Where the grid paints node `i`.
    fn dot(&mut self, i: usize) -> egui::Pos2 {
        let r = self.app.lane_rects[0].1;
        for y in (r.min.y as i32 + 2..r.max.y as i32).step_by(4) {
            for x in (r.min.x as i32..r.max.x as i32).step_by(6) {
                frame_keys(&mut self.app, &self.ctx, vec![moved(egui::pos2(x as f32, y as f32))]);
                if let Some(d) = self.app.auto_node_pts.iter().find(|d| d.0 == self.k && d.1 == i) {
                    return d.2;
                }
            }
        }
        panic!("node {i} is not painted in the grid");
    }

    /// Load the saved project in a new app that has the same library folder.
    fn reopen(&self, tag: &str) -> (App, egui::Context) {
        let mut app = headless_app(tag);
        app.sample_rate = SR;
        app.rack[0].path = self.file.parent().unwrap().to_string_lossy().into_owned();
        app.rack_rescan(0);
        app.project_dir = self.app.project_dir.clone();
        let path = crate::project::project_path(&PathBuf::from(&app.project_dir), "song");
        app.test_load_all(&path);
        let ctx = egui::Context::default();
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
        }
        (app, ctx)
    }

    /// Save, reopen, and compare the one curve with what was on screen.
    fn survives(&mut self, what: &str) {
        let (want, n) = (self.curve(), self.app.assets.len());
        self.save();
        self.library_untouched(what);
        assert_eq!(self.project_files().len(), 1, "{what}: one file in the project folder");
        let (mut app, ctx) = self.reopen("v3460-reopened");
        let a = &app.assets[self.k];
        assert_eq!((app.assets.len(), a.name.as_str(), a.project), (n, "swell", true), "{what}");
        assert_eq!(**a.automation.as_ref().expect("a curve"), want, "{what}");
        assert!(!a.dirty && a.path == self.project_files()[0], "{what}: {:?}", a.path);
        assert_eq!(galley_centers(&mut app, &ctx, "project assets (1)", true).len(), 1, "{what}: listed once");
    }
}

fn click_canvas(app: &mut App, ctx: &egui::Context, x: f32, y: f32) {
    for _ in 0..3 {
        frame(app, ctx, vec![]);
    }
    let c = app.auto_canvas_rect.expect("canvas");
    click_pt(app, ctx, egui::pos2(c.min.x + c.width() * x, c.max.y - c.height() * y));
}

fn click_overwrite(app: &mut App, ctx: &egui::Context) {
    let b = galley_at_last(app, ctx, "Save (overwrite asset)").expect("save button").center();
    click_pt(app, ctx, b);
}

#[test]
fn v3460_an_extended_library_curve_is_saved_in_the_project() {
    let mut r = rig("v3460-extend");
    let (k, n) = (r.k, r.app.assets.len());
    let clip = r.app.arr.tracks[0].lanes[0].clips[0];
    let (longer, wide) = r.curve().extended(&clip, 2 * BAR).expect("extends");
    let json = longer.to_json().unwrap();
    r.app.write_auto_asset_over(k, &longer, &json).expect("stored");
    r.app.arr.tracks[0].lanes[0].clips[0] = wide;
    // A node in the new bar, with the real manager.
    r.app.open_auto_editor(Some(k));
    click_canvas(&mut r.app, &r.ctx, 0.75, 0.75);
    click_overwrite(&mut r.app, &r.ctx);
    let got = r.curve();
    assert_eq!((got.len_samples, got.nodes.len(), got.target.as_str()), (2 * BAR as i64, 4, TARGET_TRACK_PAN), "{}", r.app.status);
    assert!(got.nodes.iter().any(|nd| nd.t > BAR as i64), "{got:?}");
    assert!(r.app.status.contains("saved"), "{}", r.app.status);
    assert_eq!(r.app.assets.len(), n, "no second asset");
    r.library_untouched("manager");
    r.survives("manager");

    // After reopening, a saved edit goes to the project's own file.
    let (mut app, ctx) = r.reopen("v3460-again");
    assert_eq!(app.arr.tracks[0].lanes[0].clips, vec![wide], "the clip kept its length and asset");
    app.open_auto_editor(Some(k));
    click_canvas(&mut app, &ctx, 0.6, 0.3);
    click_overwrite(&mut app, &ctx);
    let own = Automation::from_json(&std::fs::read_to_string(&app.assets[k].path).unwrap()).unwrap();
    assert_eq!((own.nodes.len(), app.assets.len()), (5, n), "{}", app.status);
    assert_eq!(own, **app.assets[k].automation.as_ref().unwrap());
    r.library_untouched("second edit");
    assert_eq!(r.project_files().len(), 1);
}

/// One edit in the arranger grid, on a library curve or on the project's own.
fn grid_edit(op: &str, own: bool) {
    let what = format!("{op}, own {own}");
    let mut r = rig(&format!("v3460-grid-{op}-{own}"));
    if own {
        let (curve, k) = (r.curve(), r.k);
        r.app.write_auto_asset_over(k, &curve, &curve.to_json().unwrap()).expect("stored");
        r.save();
        frame_keys(&mut r.app, &r.ctx, vec![]);
    }
    let before = r.curve();
    let p = r.dot(1);
    let (app, ctx) = (&mut r.app, &r.ctx);
    let primary = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    match op {
        "wheel" => {
            let notch = egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: egui::vec2(0.0, 1.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
            };
            frame_keys(app, ctx, vec![moved(p)]);
            frame_keys(app, ctx, vec![notch]);
        }
        "drag" => {
            let to = p + egui::vec2(30.0, 0.0);
            frame_keys(app, ctx, vec![moved(p)]);
            frame_keys(app, ctx, vec![primary(p, true)]);
            frame_keys(app, ctx, vec![moved(p + egui::vec2(10.0, 0.0))]);
            frame_keys(app, ctx, vec![moved(to)]);
            frame_keys(app, ctx, vec![primary(to, false)]);
        }
        "add" => click_pt(app, ctx, p + egui::vec2(40.0, 0.0)),
        "delete" => rmb(app, ctx, p),
        _ => unreachable!(),
    }
    frame_keys(app, ctx, vec![]);
    assert_ne!(r.curve(), before, "{what}: {}", r.app.status);
    r.library_untouched(&what);
    r.survives(&what);
}

#[test]
fn v3460_grid_edits_are_saved_with_the_project() {
    for op in ["wheel", "drag", "add", "delete"] {
        for own in [false, true] {
            grid_edit(op, own);
        }
    }
}

#[test]
fn v3460_undo_mcp_and_slot_moves_leave_the_library_file_alone() {
    let mut r = rig("v3460-writers");
    let flat = r.curve();
    let nodes = serde_json::json!([{"t": 0, "v": 0.0}, {"t": BAR, "v": 0.5}]);
    let args = serde_json::json!({"asset": r.k, "nodes": nodes});
    let said = crate::mcp::testkit::structured(&mut r.app, "automation.write", args);
    assert_eq!((&said["overwrote"], &said["file"]), (&true.into(), &serde_json::Value::Null), "{said}");
    frame_keys(&mut r.app, &r.ctx, vec![]);
    assert_eq!(r.curve().nodes.len(), 2);
    r.library_untouched("MCP");
    r.undo();
    assert_eq!(r.curve(), flat, "{}", r.app.status);
    r.library_untouched("undo");
    r.survives("undo");

    // An effect slot that moves takes its curves along.
    let mut r = rig("v3460-slots");
    r.app.add_fx_script(0, "chorus");
    r.app.add_fx_script(0, "space_echo");
    let fx = Automation { target: "fx:1:0".into(), ..r.curve() };
    r.bytes = fx.to_json().unwrap().into_bytes();
    std::fs::write(&r.file, &r.bytes).unwrap();
    r.app.assets[r.k].automation = Some(Arc::new(fx));
    r.app.remove_fx_row(0, 0);
    assert_eq!(r.curve().target, "fx:0:0", "{}", r.app.status);
    r.library_untouched("slot move");
    r.survives("slot move");
}

#[test]
fn v3460_a_curve_that_cannot_be_written_is_reported() {
    let mut r = rig("v3460-fail");
    let (k, n) = (r.k, r.app.assets.len());
    let mut curve = r.curve();
    curve.nodes[1].v = -0.5;
    r.app.write_auto_asset_over(k, &curve, &curve.to_json().unwrap()).expect("stored");
    // A file where the project's folder should be.
    let blocked = PathBuf::from(&r.app.project_dir).join("song audio");
    std::fs::create_dir_all(blocked.join(format!("{k:03}-swell.slauto"))).unwrap();
    r.app.do_save("song");
    assert!(r.app.status.starts_with("save: "), "{}", r.app.status);
    assert!(!crate::project::project_path(&PathBuf::from(&r.app.project_dir), "song").exists());
    std::fs::remove_dir_all(&blocked).unwrap();
    r.survives("the next save");

    // Overwriting a file that is out of reach: no second asset, still unsaved.
    r.app.assets[k].path = blocked.join("gone").join("x.slauto");
    r.app.open_auto_editor(Some(k));
    click_canvas(&mut r.app, &r.ctx, 0.3, 0.3);
    click_overwrite(&mut r.app, &r.ctx);
    assert!(r.app.status.contains("could not be written"), "{}", r.app.status);
    assert_eq!((r.app.assets.len(), r.curve()), (n, curve));
    assert!(r.app.auto_edit.as_ref().unwrap().changed);
}

/// Saved files are numbered by asset, and a removal frees a number that an older
/// file still has: a new asset must not take over that file.
#[test]
fn v3460_a_new_file_never_replaces_another_assets_file() {
    let make = |kind: &str, id: u32, first: bool| {
        let (name, none) = ("x".to_string(), PathBuf::new());
        let asset = match kind {
            "wav" => Asset::audio(id, name, none, vec![if first { 0.1 } else { 0.5 }; 64].into(), true),
            "mid" => {
                let mut p = Pattern::new(120);
                p.len_ticks = 480;
                let note = if first { 60 } else { 72 };
                p.notes.push(crate::midipat::Note { ch: 0, note, vel: 100, press: 0, start: 0, len: 400, bend: None });
                Asset::midi(id, name, none, Arc::new(p), true)
            }
            _ => {
                let curve = Automation::flat(TARGET_TRACK_PAN, if first { 0.1 } else { 0.5 }, BAR as i64);
                Asset::automation_asset(id, name, none, Arc::new(curve), true)
            }
        };
        asset.mark_project()
    };
    for kind in ["wav", "mid", "slauto"] {
        let mut app = headless_app("v3460-names");
        app.sample_rate = SR;
        clear_canvas(&mut app);
        let dir = PathBuf::from(&app.rack[0].path).parent().unwrap().join("projects");
        app.project_dir = dir.to_string_lossy().into_owned();
        app.assets = vec![make("wav", 0, true), make(kind, 1, true)];
        app.do_save("song");
        let file = app.assets[1].path.clone();
        let bytes = std::fs::read(&file).unwrap();
        app.remove_asset_at(0);
        app.assets.push(make(kind, 1, false));
        app.do_save("song");
        assert!(app.status.starts_with("saved project"), "{}", app.status);
        assert_eq!(std::fs::read(&file).unwrap(), bytes, "{kind}: the older asset's file");
        assert_eq!(app.assets[0].path, file);
        assert_ne!(app.assets[1].path, file, "{kind}");
        assert_ne!(std::fs::read(&app.assets[1].path).unwrap(), bytes, "{kind}: the new one has its own");
    }
}
