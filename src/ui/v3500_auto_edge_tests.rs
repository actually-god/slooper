//! v3500 (card t_86e0ba2c): dragging the right edge of an automation clip past
//! the end of its curve makes the curve longer, and the new time is editable.
//! Real grid gestures, undo keys, audio callback, save and load.
use super::tests::{click_pt, frame, frame_keys, headless_app, moved, rmb, v377_combo};
use super::v2480_export_playhead_pins::{rig, Rig, SR};
use super::*;
use crate::automation::{Automation, Node, TARGET_TRACK_VOL};

const BAR: u64 = 2 * SR as u64; // 120 bpm, 4/4
/// The curve's clip starts here, on the snap grid.
const AT: u64 = BAR / 4;
const DC: f32 = 0.25;

fn curve() -> Automation {
    let node = |t: u64, v: f32| Node { t: t as i64, v, c: 0.0 };
    Automation { target: TARGET_TRACK_VOL.into(), len_samples: BAR as i64, nodes: vec![node(0, 0.2), node(BAR / 2, 0.6), node(BAR, 1.0)] }
}

struct Grid {
    r: Rig,
    k: usize,
    lane: usize,
    file: PathBuf,
}

/// A steady signal on track 1 and a one-bar volume curve from a library folder
/// on its child lane. Snap is on, a quarter note.
fn grid(tag: &str) -> Grid {
    let mut r = rig(tag, &[], None);
    let app = &mut r.app;
    app.assets[0] = Asset::audio(0, "dc".into(), PathBuf::from("dc.wav"), vec![DC; 3 * BAR as usize].into(), false);
    app.backend.engine.set_track_fx(0, TrackFx::default());
    app.backend.engine.set_track_on(1, false);
    let lib = PathBuf::from(&app.rack[0].path);
    let projects = lib.parent().unwrap().join("projects");
    std::fs::create_dir_all(&projects).unwrap();
    app.project_dir = projects.to_string_lossy().into_owned();
    let file = lib.join("swell.slauto");
    std::fs::write(&file, curve().to_json().unwrap()).unwrap();
    let k = app.ensure_asset(&file).expect("the library curve loads");
    let lane = app.arr.add_lane(0);
    app.arr.insert(0, lane, Clip::new(k as u32, AT));
    app.snap_on = true;
    app.hist.reset();
    let mut g = Grid { r, k, lane, file };
    g.idle();
    g
}

impl Grid {
    fn keys(&mut self, events: Vec<egui::Event>) {
        frame_keys(&mut self.r.app, &self.r.ctx, events);
    }

    fn idle(&mut self) {
        for _ in 0..3 {
            self.keys(vec![]);
        }
    }

    fn curve(&self, k: usize) -> Automation {
        (**self.r.app.assets[k].automation.as_ref().expect("a curve")).clone()
    }

    fn clip(&self, c: usize) -> Clip {
        self.r.app.arr.tracks[0].lanes[self.lane].clips[c]
    }

    fn end(&self, c: usize) -> u64 {
        self.clip(c).end(self.r.app.asset_len(self.clip(c).asset))
    }

    fn steps(&self) -> usize {
        self.r.app.hist.undo_len()
    }

    /// The point of the curve's lane at timeline sample `at`, `up` of its height.
    fn at(&self, at: u64, up: f32) -> egui::Pos2 {
        let app = &self.r.app;
        let lane = app.lane_rects.iter().find(|l| l.0 == (0, self.lane)).expect("the lane is painted").1;
        let x = lane.min.x + (at as f64 / SR as f64 * app.px_per_sec as f64) as f32;
        egui::pos2(x, lane.max.y - lane.height() * up)
    }

    /// Where an edge at `at` is taken: clear of the nodes, since one on the edge
    /// wins.
    fn edge(&self, at: u64) -> egui::Pos2 {
        self.at(at, 0.85)
    }

    fn button(&mut self, p: egui::Pos2, pressed: bool) {
        let (button, modifiers) = (egui::PointerButton::Primary, egui::Modifiers::NONE);
        self.keys(vec![moved(p), egui::Event::PointerButton { pos: p, button, pressed, modifiers }]);
    }

    /// One held drag through `stops`.
    fn drag(&mut self, from: egui::Pos2, stops: &[egui::Pos2]) {
        self.keys(vec![moved(from)]);
        self.button(from, true);
        for p in stops {
            self.keys(vec![moved(*p - egui::vec2(8.0, 0.0))]);
            self.keys(vec![moved(*p)]);
            self.keys(vec![moved(*p)]);
        }
        self.button(stops[stops.len() - 1], false);
        self.idle();
    }

    /// Select clip `c`, take its right edge and let it go at sample `to`.
    fn drag_edge(&mut self, c: usize, to: u64) {
        self.r.app.select_one((0, self.lane, c));
        self.idle();
        let (from, to) = (self.edge(self.end(c)), self.edge(to));
        self.drag(from + egui::vec2(-2.0, 0.0), &[to]);
    }

    fn click(&mut self, p: egui::Pos2) {
        self.keys(vec![moved(p)]);
        self.button(p, true);
        self.button(p, false);
        self.idle();
    }

    fn undo(&mut self, redo: bool) {
        v377_combo(&mut self.r.app, &self.r.ctx, egui::Key::Z, redo);
        self.idle();
    }

    fn library_untouched(&self) {
        let now = Automation::from_json(&std::fs::read_to_string(&self.file).unwrap()).unwrap();
        assert_eq!(now, curve(), "the library file");
    }

    /// Play the third quarter of the clip's second bar and compare every block
    /// with the level `want` gives.
    fn hears(&mut self, what: &str, want: impl Fn(u64) -> f32) {
        self.r.publish();
        let e = self.r.app.backend.engine.clone();
        e.seek_to(AT + 2_048);
        e.set_transport(true);
        (self.r.block)();
        (self.r.block)();
        let mut n = 0;
        while e.pos() < AT + 2 * BAR + BAR / 2 {
            let pos = e.pos();
            let heard = (self.r.block)();
            assert!((heard - DC * want(pos - AT)).abs() < 4e-3, "{what}: block at {pos} is {heard}, expected {}", DC * want(pos - AT));
            n += 1;
        }
        assert!(n > 300, "{what}: {n} blocks");
        self.r.stop();
    }
}

#[test]
fn v3500_the_dragged_edge_adds_editable_time_that_is_heard_undone_and_kept() {
    let mut g = grid("v3500-main");
    let k = g.k;
    g.drag_edge(0, AT + 2 * BAR);
    let long = g.curve(k);
    assert_eq!((long.len_samples, &long.nodes), (2 * BAR as i64, &curve().nodes), "{}", g.r.app.status);
    assert_eq!((g.clip(0).play_len, g.end(0), g.steps()), (None, AT + 2 * BAR, 1));
    assert!(g.r.app.status.contains("extended"), "{}", g.r.app.status);
    assert!(g.r.app.assets[k].project, "the longer curve is the project's own");
    g.library_untouched();
    let one_bar = |t: u64| 0.2 + 0.8 * (t as f32 / BAR as f32).min(1.0);
    g.hears("extended", one_bar);

    // A node in the middle of the new bar.
    g.click(g.at(AT + BAR * 3 / 2, 0.25));
    let edited = g.curve(k);
    assert_eq!((edited.nodes.len(), edited.len_samples), (4, 2 * BAR as i64), "{}", g.r.app.status);
    let new = edited.nodes[3];
    assert!((new.t - BAR as i64 * 3 / 2).abs() < BAR as i64 / 50, "{new:?}");
    assert!(new.v < 0.9, "{new:?}");
    let with_node = move |t: u64| match t {
        t if t < BAR => one_bar(t),
        t => 1.0 + (new.v - 1.0) * ((t - BAR) as f32 / (new.t as u64 - BAR) as f32).min(1.0),
    };
    g.hears("node in the new bar", with_node);
    assert_eq!(g.steps(), 2);

    // Undo takes back the node, then the length. Redo brings both back.
    g.undo(false);
    assert_eq!((g.curve(k), g.end(0)), (long.clone(), AT + 2 * BAR), "{}", g.r.app.status);
    g.undo(false);
    assert_eq!((g.curve(k), g.end(0), g.steps()), (curve(), AT + BAR, 0), "{}", g.r.app.status);
    assert!(g.r.app.status.contains("extend"), "{}", g.r.app.status);
    g.library_untouched();
    g.undo(true);
    g.undo(true);
    assert_eq!((g.curve(k), g.end(0), g.steps()), (edited.clone(), AT + 2 * BAR, 2), "{}", g.r.app.status);

    g.r.app.do_save("song");
    assert!(g.r.app.status.starts_with("saved project"), "{}", g.r.app.status);
    g.library_untouched();
    let mut app = headless_app("v3500-reopened");
    app.sample_rate = SR;
    app.project_dir = g.r.app.project_dir.clone();
    app.test_load_all(&crate::project::project_path(&PathBuf::from(&app.project_dir), "song"));
    frame(&mut app, &egui::Context::default(), vec![]);
    let clip = app.arr.tracks[0].lanes[g.lane].clips[0];
    assert_eq!(clip, g.clip(0));
    assert_eq!(clip.end(app.asset_len(clip.asset)), AT + 2 * BAR);
    assert_eq!(**app.assets[clip.asset as usize].automation.as_ref().unwrap(), edited);
}

#[test]
fn v3500_a_drag_that_ends_inside_the_curve_only_trims() {
    let mut g = grid("v3500-back");
    let before = g.r.app.assets.len();
    g.r.app.select_one((0, g.lane, 0));
    g.idle();
    let from = g.edge(AT + BAR) + egui::vec2(-2.0, 0.0);
    g.drag(from, &[g.edge(AT + 2 * BAR), g.edge(AT + BAR / 2)]);
    assert_eq!((g.clip(0).play_len, g.steps()), (Some(BAR / 2), 1), "{}", g.r.app.status);
    assert_eq!((g.curve(g.k), g.r.app.assets[g.k].project, g.r.app.assets.len()), (curve(), false, before));

    // Undo while the button is still down: the extension is the step.
    g.r.app.hist.reset();
    g.idle();
    let from = g.edge(AT + BAR / 2) + egui::vec2(-2.0, 0.0);
    let to = g.edge(AT + 2 * BAR);
    g.keys(vec![moved(from)]);
    g.button(from, true);
    g.keys(vec![moved(from + egui::vec2(20.0, 0.0))]);
    g.keys(vec![moved(to)]);
    g.undo(false);
    g.button(to, false);
    g.idle();
    assert_eq!((g.curve(g.k), g.clip(0).play_len), (curve(), Some(BAR / 2)), "{}", g.r.app.status);
    g.undo(true);
    assert_eq!((g.curve(g.k).len_samples, g.clip(0).play_len), (2 * BAR as i64, None), "{}", g.r.app.status);
}

#[test]
fn v3500_other_clips_of_the_curve_keep_what_they_play() {
    // A plain clip and a trimmed one.
    let mut g = grid("v3500-shared");
    let (k, lane) = (g.k, g.lane);
    let trimmed = Clip { play_len: Some(BAR / 4), ..Clip::new(k as u32, AT + 5 * BAR) };
    g.r.app.arr.insert(0, lane, Clip::new(k as u32, AT + 3 * BAR));
    g.r.app.arr.insert(0, lane, trimmed);
    g.r.app.hist.reset();
    g.idle();
    let arr = g.r.app.arr.clone();
    g.drag_edge(0, AT + 2 * BAR);
    assert_eq!((g.curve(k).len_samples, g.end(0)), (2 * BAR as i64, AT + 2 * BAR), "{}", g.r.app.status);
    assert_eq!((g.end(1), g.clip(2)), (AT + 4 * BAR, trimmed));
    for pos in (0..2 * BAR).step_by(4_001) {
        let at = (AT + 3 * BAR + pos) as i64;
        let (old, new) = (curve().in_clip(&arr.tracks[0].lanes[lane].clips[1], at), g.curve(k).in_clip(&g.clip(1), at));
        assert!((old.unwrap() - new.unwrap()).abs() < 1e-5, "{pos}: {old:?} {new:?}");
    }
    g.undo(false);
    assert!(g.r.app.arr == arr && g.curve(k) == curve() && g.steps() == 0, "one step: {}", g.r.app.status);

    // One that repeats: a longer curve would change its rhythm, so the dragged
    // clip gets a curve of its own.
    let mut g = grid("v3500-repeat");
    let (k, lane, n) = (g.k, g.lane, g.r.app.assets.len());
    let repeats = Clip { play_len: Some(2 * BAR), ..Clip::new(k as u32, AT + 3 * BAR) };
    g.r.app.arr.insert(0, lane, repeats);
    g.r.app.hist.reset();
    g.idle();
    g.drag_edge(0, AT + 2 * BAR);
    let own = g.clip(0).asset as usize;
    assert_eq!((own, g.r.app.assets.len()), (n, n + 1), "{}", g.r.app.status);
    assert_eq!((g.curve(own).len_samples, g.end(0), g.curve(own).nodes), (2 * BAR as i64, AT + 2 * BAR, curve().nodes));
    assert_eq!((g.curve(k), g.clip(1), g.r.app.assets[k].project), (curve(), repeats, false));
    assert!(g.r.app.assets[own].project);
    assert_ne!(g.r.app.assets[own].name, g.r.app.assets[k].name);
    g.undo(false);
    assert_eq!((g.clip(0).asset as usize, g.end(0), g.steps()), (k, AT + BAR, 0));
    g.undo(true);
    assert_eq!((g.clip(0).asset as usize, g.end(0)), (own, AT + 2 * BAR));
    g.r.app.px_per_sec = 60.0; // six bars on screen
    g.idle();

    // The repeating one itself goes on repeating.
    g.drag_edge(1, AT + 6 * BAR);
    assert_eq!((g.clip(1).play_len, g.curve(k)), (Some(3 * BAR), curve()), "{}", g.r.app.status);
}

#[test]
fn v3500_grid_node_edits_are_undo_steps() {
    let mut g = grid("v3500-nodes");
    let k = g.k;
    let mut seen = vec![g.curve(k)];
    g.click(g.at(AT + BAR / 4, 0.8));
    seen.push(g.curve(k));
    assert_eq!(seen[1].nodes.len(), 4, "{}", g.r.app.status);
    // Past the end of the clip: a node stays inside its curve.
    let y = |v: f32, h: f32| (3.0 + v / crate::automation::target_range(TARGET_TRACK_VOL).1 * (h - 6.0)) / h;
    let h = g.r.app.lane_rects.iter().find(|l| l.0 == (0, g.lane)).unwrap().1.height();
    let dot = g.at(AT + BAR / 2, y(0.6, h));
    g.drag(dot, &[g.at(AT + BAR * 3 / 4, 0.5), g.at(AT + BAR * 3 / 2, 0.3)]);
    seen.push(g.curve(k));
    assert_eq!(seen[2].nodes.len(), 4, "{}", g.r.app.status);
    assert!(seen[2] != seen[1] && seen[2].nodes.iter().all(|n| n.t <= BAR as i64), "{:?}", seen[2]);
    let first = g.at(AT, y(0.2, h));
    rmb(&mut g.r.app, &g.r.ctx, first);
    g.idle();
    seen.push(g.curve(k));
    assert_eq!((seen[3].nodes.len(), g.steps()), (3, 3), "one step each: {}", g.r.app.status);
    for want in [2, 1, 0] {
        g.undo(false);
        assert_eq!(g.curve(k), seen[want], "{want}: {}", g.r.app.status);
    }
    for want in [1, 2, 3] {
        g.undo(true);
        assert_eq!(g.curve(k), seen[want], "{want}: {}", g.r.app.status);
    }
    // Undo with a node still held: the rest of the drag changes nothing.
    let now = g.curve(k);
    g.keys(vec![moved(g.at(AT + BAR / 2, 0.5))]);
    let dot = g.r.app.auto_node_pts.iter().find(|d| d.0 == k && d.1 == 0).expect("painted").2;
    g.keys(vec![moved(dot)]);
    g.button(dot, true);
    g.keys(vec![moved(dot + egui::vec2(20.0, 0.0))]);
    g.keys(vec![moved(dot + egui::vec2(30.0, 0.0))]);
    assert_ne!(g.curve(k), now, "the node is held");
    g.undo(false);
    g.keys(vec![moved(dot + egui::vec2(40.0, 0.0))]);
    g.button(dot + egui::vec2(40.0, 0.0), false);
    g.idle();
    assert_eq!(g.curve(k), now, "{}", g.r.app.status);
}

#[test]
fn v3500_a_left_trimmed_clip_extends_and_its_nodes_sit_on_the_curve() {
    let mut g = grid("v3500-cut");
    let (k, lane) = (g.k, g.lane);
    g.r.app.arr.tracks[0].lanes[lane].clips[0].cut = BAR / 4;
    g.r.app.hist.reset();
    g.idle();
    let end = AT + BAR * 3 / 4;
    g.drag_edge(0, end + BAR);
    assert_eq!((g.curve(k).len_samples, g.clip(0).cut, g.end(0)), (2 * BAR as i64, BAR / 4, end + BAR), "{}", g.r.app.status);
    // The middle node (half a bar into the curve) is a quarter bar into the clip.
    let p = g.at(AT + BAR / 4, 0.5);
    g.keys(vec![moved(p)]);
    let dots: Vec<_> = g.r.app.auto_node_pts.iter().filter(|d| d.0 == k).map(|d| (d.1, d.2)).collect();
    let mid = dots.iter().find(|d| d.0 == 1).expect("the middle node is painted").1;
    assert!((mid.x - p.x).abs() < 1.5, "{mid:?} {p:?}");
    assert!(dots.iter().all(|d| d.0 != 0), "a node in the trimmed part is not shown: {dots:?}");
    g.drag(mid, &[mid + egui::vec2(20.0, 0.0), mid]);
    let back = g.curve(k).nodes[1];
    assert!((back.t - BAR as i64 / 2).abs() < SR as i64 / 50, "picking it up does not move it: {back:?}");
}

#[test]
fn v3500_a_stretched_clip_extends_by_the_time_it_shows() {
    let mut g = grid("v3500-stretched");
    let (k, lane) = (g.k, g.lane);
    // Half speed: the one-bar curve fills two bars.
    let clip = g.clip(0).stretch_right_to(AT + 2 * BAR, BAR);
    g.r.app.arr.tracks[0].lanes[lane].clips[0] = clip;
    g.r.app.px_per_sec = 100.0; // three bars on screen
    g.r.app.hist.reset();
    g.idle();
    g.drag_edge(0, AT + 3 * BAR);
    assert_eq!((g.curve(k).len_samples, g.clip(0), g.end(0)), (BAR as i64 * 3 / 2, clip, AT + 3 * BAR), "{}", g.r.app.status);
    g.click(g.at(AT + BAR * 5 / 2, 0.2));
    let new = g.curve(k).nodes[3];
    assert!((new.t - BAR as i64 * 5 / 4).abs() < BAR as i64 / 50, "the click lands where it is shown: {new:?}");
    let p = g.r.app.auto_node_pts.iter().find(|d| d.0 == k && d.1 == 3).expect("painted").2;
    assert!((p.x - g.at(AT + BAR * 5 / 2, 0.2).x).abs() < 1.5, "{p:?}");
}

#[test]
fn v3500_the_open_editor_shows_the_longer_curve() {
    let mut g = grid("v3500-editor");
    let k = g.k;
    g.r.app.open_auto_editor(Some(k));
    g.r.app.hist.reset();
    g.idle();
    let clip = g.clip(0);
    let drag = ClipResize { t: 0, lane: g.lane, c: 0, edge: 1, pos0: clip.pos, cut0: 0, end0: AT + BAR, pre_pad0: 0, stretch0: None };
    g.r.app.clip_resize = Some(drag);
    g.r.app.apply_clip_edge(drag, AT + 2 * BAR, 1);
    // No button is down, so the next frame lets the edge go.
    g.idle();
    let ed = g.r.app.auto_edit.as_ref().expect("open");
    assert_eq!((ed.len_samples, ed.changed, g.steps()), (2 * BAR as i64, false, 1));
    g.undo(false);
    assert_eq!(g.r.app.auto_edit.as_ref().expect("open").len_samples, BAR as i64);
    assert_eq!(g.steps(), 0);
}

#[test]
fn v3500_an_extension_whose_file_is_out_of_reach_waits_for_the_project_save() {
    let mut g = grid("v3500-fail");
    let k = g.k;
    g.r.app.assets[k].project = true;
    g.r.app.assets[k].path = std::env::temp_dir().join("slooper-v3500-missing").join("x.slauto");
    g.drag_edge(0, AT + 2 * BAR);
    assert_eq!((g.curve(k).len_samples, g.end(0)), (2 * BAR as i64, AT + 2 * BAR));
    assert!(g.r.app.assets[k].dirty);
    g.r.app.do_save("song");
    let saved = Automation::from_json(&std::fs::read_to_string(&g.r.app.assets[k].path).unwrap()).unwrap();
    assert_eq!(saved, g.curve(k), "{}", g.r.app.status);
}

#[test]
fn v3500_mcp_trim_extends_like_the_mouse() {
    let mut g = grid("v3500-mcp");
    let (k, lane) = (g.k, g.lane);
    let args = serde_json::json!({"track": 0, "lane": lane, "index": 0, "start": AT + BAR / 4, "end": AT + 2 * BAR});
    let said = crate::mcp::testkit::structured(&mut g.r.app, "clips.trim", args);
    assert_eq!(said["clamped"], serde_json::json!({"start": false, "end": false}), "{said}");
    assert_eq!(said["clip"]["end"], serde_json::json!(AT + 2 * BAR), "{said}");
    g.idle();
    assert_eq!((g.curve(k).len_samples, g.clip(0).cut, g.end(0), g.steps()), (2 * BAR as i64, BAR / 4, AT + 2 * BAR, 1));
    g.library_untouched();
    g.undo(false);
    assert_eq!((g.curve(k), g.clip(0)), (curve(), Clip::new(k as u32, AT)), "{}", g.r.app.status);
    // `click_pt` runs frames without keys; the grid must still take the click.
    let p = g.at(AT + BAR / 4, 0.8);
    click_pt(&mut g.r.app, &g.r.ctx, p);
    assert_eq!(g.curve(k).nodes.len(), 4, "{}", g.r.app.status);
}
