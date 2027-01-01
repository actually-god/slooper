//! v3410 (card t_ce4a29a8): with plugin editors docked inside the main window,
//! the frame of an editor has the plugin's size. The window is a stand-in that
//! reports what the plugin's thread would; the app's own passes do the rest.
//! What the plugin makes of its slot is pinned by
//! `v3410_docked_plugin_keeps_its_size` (Windows).
use super::tests::{headless_app, test_time};
use super::*;
use crate::vstedit::EditorWindow;

const ID: u64 = 0x3410_0000;
const KEY: (usize, usize) = (0, 0);

struct Rig {
    app: App,
    ctx: egui::Context,
    screen: egui::Vec2,
    texts: Vec<String>,
}

impl Rig {
    fn new(tag: &str, ppp: f32) -> Self {
        let mut app = headless_app(tag);
        app.win_embed = true;
        app.embed_hwnd = Some(1);
        app.gui_scale = ppp;
        app.fx_rows[0].push(ChainRow::Vst {
            bypass: false,
            sc_srcs: 0,
            path: "plugin.dll".into(),
            kind: crate::vsthost::VstKind::V2,
            plugin_id: None,
            name: "plugin".into(),
            params: Vec::new(),
            entry: None,
            state: None,
            open_rx: None,
            program: None,
        });
        let (window, _) = EditorWindow::stand_in("plugin.dll", "plugin", 0);
        app.fx_vst_editors.insert(KEY, window);
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(ppp);
        Self { app, ctx, screen: egui::vec2(1440.0, 853.0), texts: Vec::new() }
    }

    /// The plugin's thread reports; then the app paints.
    fn plugin(&mut self, size: (i32, i32)) {
        self.app.fx_vst_editors[&KEY].stand_in_reports(ID, size);
        self.frames(vec![]);
    }

    fn frames(&mut self, mut events: Vec<egui::Event>) {
        for _ in 0..4 {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.screen)),
                time: Some(test_time()),
                events: std::mem::take(&mut events),
                ..Default::default()
            };
            let mut out = self.ctx.run_ui(raw, |ui| {
                use eframe::App as _;
                self.app.logic(ui.ctx(), &mut eframe::Frame::_new_kittest());
                self.app.ui_root(ui);
            });
            out.textures_delta.clear(); // epaint panics on a dropped one in debug
            self.texts.clear();
            for s in &out.shapes {
                if let egui::Shape::Text(t) = &s.shape {
                    self.texts.push(t.galley.text().to_string());
                }
            }
        }
    }

    fn idx(&self) -> usize {
        4 + self.app.dyn_wins.iter().position(|w| w.kind == DynKind::VstFx(0, 0)).expect("the editor's window")
    }

    /// Where the container was put, in pixels: `x, y, w, h`.
    fn container(&self) -> (i32, i32, i32, i32) {
        *self.app.embed_sync.get(&ID).expect("a slot")
    }

    /// The frame holds the container: below the title, and no wider than its
    /// borders need.
    fn wraps(&self, size: (i32, i32), what: &str) {
        let (x, y, w, h) = self.container();
        assert_eq!((w, h), size, "{what}");
        assert!(!self.app.embed_scroll.contains_key(&ID), "{what}: no scrolling");
        let ppp = self.ctx.pixels_per_point();
        let frame = self.app.dyn_rect(self.idx()).expect("its frame").map(|v| v * ppp);
        let gaps = [x as f32 - frame[0], frame[0] + frame[2] - (x + w) as f32, frame[1] + frame[3] - (y + h) as f32];
        let margin = egui::Frame::window(&self.ctx.global_style()).total_margin();
        for (gap, want) in gaps.into_iter().zip([margin.left, margin.right, margin.bottom]) {
            assert!((gap - want * ppp).abs() <= 1.5, "{what}: gaps {gaps:?}, margin {margin:?}, frame {frame:?}");
        }
        assert!(y as f32 > frame[1] + 15.0 * ppp, "{what}: under the title bar");
    }
}

#[test]
fn v3410_docked_editor_frame_follows_the_plugin_size() {
    for (ppp, margin) in [(1.0, None), (1.5, None), (1.25, Some(12)), (1.0, Some(0))] {
        let mut rig = Rig::new("v3410size", ppp);
        rig.frames(vec![]);
        if let Some(m) = margin {
            rig.ctx.global_style_mut(|s| s.spacing.window_margin = egui::Margin::same(m));
        }
        // Created, but a VST2 plugin has not told its size yet.
        rig.plugin((0, 0));
        assert!(rig.app.embed_slot.is_empty() && rig.app.embed_sync.is_empty(), "no slot before the size is known");
        assert!(rig.app.embed_vis.is_empty(), "left visible: the live-child check needs it");
        assert!(rig.texts.iter().any(|t| t.starts_with("waiting for the plugin")), "{:?}", rig.texts);

        assert_eq!(rig.ctx.pixels_per_point(), ppp);
        rig.plugin((920, 345));
        rig.wraps((920, 345), "first size");
        assert_eq!(rig.app.embed_vis.get(&ID), Some(&true));
        assert!(!rig.texts.iter().any(|t| t.starts_with("waiting for the plugin")));
        for size in [(1013, 487), (620, 330), (480, 257)] {
            rig.plugin(size);
            rig.wraps(size, &format!("the plugin changed its size, scale {ppp}"));
        }
    }
}

/// A rect saved by an older version, or at another scale, sets the place and
/// not the size.
#[test]
fn v3410_remembered_frame_keeps_its_place_not_its_size() {
    for saved in [[300.0, 90.0, 96.0, 48.0], [300.0, 90.0, 900.0, 700.0]] {
        let mut rig = Rig::new("v3410saved", 1.0);
        let idx = rig.app.dyn_reg(DynKind::VstFx(0, 0), "editor".into());
        rig.app.dyn_wins[idx - 4].rect = saved;
        rig.plugin((480, 256));
        rig.wraps((480, 256), "saved rect");
        assert_eq!(rig.app.dyn_rect(idx).unwrap()[..2], saved[..2]);
    }
}

/// Room for less than the plugin: the slot is what there is, the rest scrolls.
#[test]
fn v3410_a_slot_that_is_too_small_scrolls() {
    let size = (920, 1400);
    for ppp in [1.0, 1.5] {
        for docked in [false, true] {
            let what = format!("docked {docked}, scale {ppp}");
            let mut rig = Rig::new("v3410scroll", ppp);
            rig.plugin(size);
            let idx = rig.idx();
            if docked {
                dock_at(&mut rig.app, idx, 1, egui::pos2(1400.0, 400.0));
                rig.frames(vec![]);
                assert!(is_docked(&rig.app, idx));
            }
            let (x, y, w, h) = rig.container();
            assert!(w > 72 && h > 64 && h < size.1, "{what}: {w}x{h}");
            assert!(h as f32 <= rig.screen.y * ppp, "{what}: {h}");
            assert_eq!(rig.app.embed_scroll.get(&ID), Some(&(0, 0)), "{what}");
            let at = egui::pos2((x + w / 2) as f32 / ppp, (y + 60) as f32 / ppp);
            let wheel = egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -3000.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            };
            rig.frames(vec![egui::Event::PointerMoved(at), wheel]);
            for _ in 0..4 {
                rig.frames(vec![]);
            }
            let (_, _, _, h) = rig.container();
            let end = rig.app.embed_scroll[&ID].1;
            assert!((end + h - size.1).abs() <= 2, "{what}: the last row is in view, {end} + {h}");

            // The plugin gets smaller, or its window leaves the dock.
            if docked {
                undock_to(&mut rig.app, idx, [200.0, 60.0]);
            }
            rig.plugin((480, 256));
            rig.wraps((480, 256), &what);
        }
    }
}
