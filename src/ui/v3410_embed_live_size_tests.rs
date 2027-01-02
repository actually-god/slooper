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
    #[cfg(windows)]
    back: Option<egui::Pos2>,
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
        Self {
            app, ctx, screen: egui::vec2(1440.0, 853.0), texts: Vec::new(),
            #[cfg(windows)]
            back: None,
        }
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
                    #[cfg(windows)]
                    if t.galley.text() == "dock back into slooper" {
                        self.back = Some(t.pos + t.galley.rect.center().to_vec2());
                    }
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

/// Carry the real chrome across the root boundary, not just to its dock strip.
/// The original slot must stay usable for the return trip, even if the HWND
/// handoff hasn't run yet (on Linux the platform seam is inert).
#[test]
fn v3910_editor_drag_out_keeps_the_return_slot() {
    use egui::{Event, PointerButton, pos2};
    for scale in [1.0, 1.5] {
        let mut rig = Rig::new("v3910drag", scale);
        let idx = rig.app.dyn_reg(DynKind::VstFx(0, 0), "editor".into());
        rig.app.dyn_wins[idx - 4].rect = [420.0, 200.0, 480.0, 256.0];
        rig.plugin((480, 256));
        let home = rig.container();
        let [x, y, ..] = win_rect(&rig.app, idx);
        let from = pos2(x + 100.0, y + 12.0);
        let button = |pos, pressed| Event::PointerButton {
            pos, button: PointerButton::Primary, pressed, modifiers: Default::default(),
        };
        rig.frames(vec![Event::PointerMoved(from), button(from, true)]);
        let to = pos2(rig.screen.x + 350.0, 280.0);
        rig.frames(vec![Event::PointerGone, Event::PointerMoved(to)]);
        assert_eq!(rig.app.free_drag.map(|g| g.0), Some(idx), "carried the editor");
        assert!(!rig.app.embed_vis[&ID], "hidden during the carry");
        rig.frames(vec![button(to, false)]);
        assert!(rig.app.free_drag.is_none());
        assert_eq!(rig.container(), home, "return slot must not follow the drop off screen");
        assert_eq!(rig.app.fx_vst_editors[&KEY].xid(), ID);
        assert!(!rig.app.fx_vst_editors[&KEY].is_closed());
    }
}

/// Complete gesture -> posted job -> real HWND -> placeholder -> same HWND.
/// The host is off-screen. Only the plugin itself is a stand-in.
#[cfg(windows)]
#[test]
fn v3910_title_drop_reparents_and_placeholder_returns_the_same_window() {
    use egui::{pos2, Event, PointerButton};
    use crate::vsthost::on_gui_thread;
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsChild};
    let button = |pos, pressed| Event::PointerButton {
        pos, button: PointerButton::Primary, pressed, modifiers: Default::default(),
    };
    for docked in [true, false] {
        let (parent, id, _guard) = crate::vstedit::embedded_pair();
        let mut rig = Rig::new("v3910native", 1.5);
        rig.app.embed_hwnd = Some(parent);
        rig.app.show_master = false;
        rig.app.show_mixer = false;
        rig.app.show_rack = false;
        rig.app.show_midi = false;
        rig.app.show_binds = false;
        let idx = rig.app.dyn_reg(DynKind::VstFx(0, 0), "editor".into());
        rig.app.dyn_wins[idx - 4].dock = [i16::from(docked), 1, 0];
        rig.app.dyn_wins[idx - 4].rect = [420.0, 200.0, 480.0, 256.0];
        rig.app.fx_vst_editors[&KEY].stand_in_reports(id, (480, 256));
        let snapshot = move || on_gui_thread(move || unsafe {
            let (p, c) = (HWND(parent as *mut _), HWND(id as *mut _));
            let mut r = RECT::default();
            let mut o = POINT::default();
            GetWindowRect(c, &mut r).unwrap();
            assert!(ClientToScreen(p, &mut o).as_bool());
            (IsChild(p, c).as_bool(), (r.left - o.x, r.top - o.y), (r.right - r.left, r.bottom - r.top))
        }).unwrap();
        rig.frames(vec![]);
        let home = snapshot();
        assert!(home.0);
        let [x, y, ..] = if docked { rig.app.dock_rects[idx] } else { win_rect(&rig.app, idx) };
        let from = pos2(x + 80.0, y + 12.0);
        let to = pos2(1850.0, 180.0);
        assert!(rig.app.embed_sync.contains_key(&id), "no slot: {:?}", rig.app.dock_rects);
        eprintln!("v3910 docked={docked} home={home:?} grip={from:?} rects={:?}", rig.app.dock_rects);
        rig.frames(vec![Event::PointerMoved(from), button(from, true)]);
        rig.frames(vec![Event::PointerMoved(to)]);
        assert_eq!(rig.app.free_drag.map(|g| g.0), Some(idx));
        rig.frames(vec![button(to, false)]);
        let native = snapshot();
        assert!(!native.0, "the native frame must leave its parent");
        assert_eq!(native.1, (2655, 252), "drop minus grip, at 150%");
        rig.frames(vec![]);
        assert!(!rig.app.embed_sync.contains_key(&id));
        let back = rig.back.expect("return button");
        rig.frames(vec![Event::PointerMoved(back), button(back, true)]);
        rig.frames(vec![button(back, false)]);
        assert!(snapshot().0, "returned to the original parent");
        rig.frames(vec![]);
        assert_eq!(snapshot(), home);
        assert_eq!(rig.app.fx_vst_editors[&KEY].xid(), id);
    }
}
