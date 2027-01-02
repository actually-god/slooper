//! Drag the export window's real title bar out of the main window and give
//! the window it becomes its own pointer and keyboard input.
use super::tests::{headless_app, moved, test_time};
use super::*;
use crate::audio_io::ExportFormat;
use egui::{Event, Key, Modifiers, Pos2, Rect, ViewportId, pos2, vec2};
use std::{cell::RefCell, rc::Rc};

const TITLE: &str = "EXPORT";
const WHOLE: &str = "Whole project";
const EACH: &str = "Every track (one file per track)";
const WAV: &str = "WAV (PCM 16-bit)";
const FLAC: &str = "FLAC (lossless)";
const OGG: &str = "OGG Vorbis (via ffmpeg)";
const SIZE: egui::Vec2 = vec2(1440.0, 853.0);

type Labels = Vec<(String, Pos2)>;

#[derive(Default)]
struct Child {
    events: Vec<Event>,
    close: bool,
    id: Option<ViewportId>,
    position: Option<Pos2>,
    focused: usize,
    /// eframe still has the window: it was in the last frame's output.
    alive: bool,
    labels: Labels,
}

struct Rig {
    app: App,
    ctx: egui::Context,
    child: Rc<RefCell<Child>>,
}

fn visible(mut out: egui::FullOutput) -> Labels {
    out.textures_delta.clear();
    out.shapes.iter().filter_map(|s| {
        let egui::Shape::Text(t) = &s.shape else { return None };
        let p = t.pos + t.galley.rect.center().to_vec2();
        s.clip_rect.contains(p).then(|| (t.galley.text().into(), p))
    }).collect()
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }
}

fn key(key: Key, repeat: bool) -> Vec<Event> {
    vec![Event::Key { key, physical_key: None, pressed: true, repeat, modifiers: Modifiers::NONE }]
}

fn count(v: &Labels, label: &str) -> usize {
    v.iter().filter(|(t, _)| t == label).count()
}

/// The one place `label` is painted.
fn only(v: &Labels, label: &str) -> Pos2 {
    assert_eq!(count(v, label), 1, "one {label:?} in {v:?}");
    v.iter().find(|(t, _)| t == label).unwrap().1
}

impl Rig {
    fn new(tag: &str) -> Self {
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let child = Rc::new(RefCell::new(Child::default()));
        let display = child.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut vp| {
            let mut c = display.borrow_mut();
            assert_eq!(vp.ids.parent, ViewportId::ROOT);
            assert_ne!(vp.ids.this, ViewportId::ROOT);
            assert_eq!(*c.id.get_or_insert(vp.ids.this), vp.ids.this, "always the same window");
            assert_eq!(vp.builder.title.as_deref(), Some(TITLE));
            c.position = vp.builder.position;
            let mut input = egui::RawInput {
                viewport_id: vp.ids.this,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vp.builder.inner_size.unwrap())),
                events: std::mem::take(&mut c.events),
                time: Some(test_time()),
                ..Default::default()
            };
            let info = input.viewports.entry(vp.ids.this).or_default();
            info.parent = Some(vp.ids.parent);
            if std::mem::take(&mut c.close) { info.events.push(egui::ViewportEvent::Close); }
            assert!(c.labels.is_empty(), "painted once per frame");
            c.labels = visible(ctx.run_ui(input, |ui| (vp.viewport_ui_cb)(ui)));
        });
        let mut rig = Rig { app: headless_app(tag), ctx, child };
        rig.idle();
        rig
    }

    /// Run one frame. Returns the main window's labels and whether it was
    /// asked to take the focus.
    fn frame(&mut self, events: Vec<Event>, child: Vec<Event>) -> (Labels, bool) {
        {
            let mut c = self.child.borrow_mut();
            c.labels.clear();
            c.events = child;
        }
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SIZE)),
            events, time: Some(test_time()), ..Default::default()
        };
        input.viewports.entry(ViewportId::ROOT).or_default().inner_rect =
            Some(Rect::from_min_size(pos2(180.0, 60.0), SIZE));
        let alive = self.child.borrow().alive;
        if let Some(id) = self.child.borrow().id.filter(|_| alive) {
            input.viewports.entry(id).or_default();
        }
        let app = &mut self.app;
        let out = self.ctx.run_ui(input, |ui| { app.handle_shortcuts(ui.ctx()); app.ui_root(ui); });
        let asked = |id: ViewportId| {
            out.viewport_output.get(&id).is_some_and(|v| v.commands.contains(&egui::ViewportCommand::Focus))
        };
        let focus = asked(ViewportId::ROOT);
        // KWin can drop the focus with a window that is still there.
        assert!(!focus || !alive, "asked for only once the export window is gone");
        let raised = self.child.borrow().id.is_some_and(asked);
        let mut c = self.child.borrow_mut();
        c.focused += raised as usize;
        c.alive = c.id.is_some_and(|id| out.viewport_output.contains_key(&id));
        drop(c);
        (visible(out), focus)
    }

    fn idle(&mut self) -> (Labels, bool) {
        for _ in 0..3 { self.frame(vec![], vec![]); }
        self.frame(vec![], vec![])
    }

    fn outside(&self) -> Labels {
        self.child.borrow().labels.clone()
    }

    fn corner(&self) -> Pos2 {
        self.ctx.memory(|m| m.area_rect(egui::Id::new(TITLE))).unwrap().min
    }

    /// The bar's Export button.
    fn press_export(&mut self) -> Labels {
        let root = self.idle().0;
        let p = root.iter().find(|(t, _)| t == "Export").expect("the bar's button").1;
        self.frame(vec![moved(p), button(p, true)], vec![]);
        self.frame(vec![button(p, false)], vec![]);
        self.idle().0
    }

    /// One export window, in the main window.
    fn open(&mut self) {
        let root = self.press_export();
        assert_eq!((count(&root, TITLE), count(&root, WHOLE)), (1, 1), "one window in the main window");
        assert!(self.outside().is_empty(), "no second copy outside");
    }

    fn drag_title(&mut self, to: Pos2) {
        let from = only(&self.idle().0, TITLE);
        self.frame(vec![moved(from), button(from, true)], vec![]);
        self.frame(vec![moved(to)], vec![]);
        self.frame(vec![button(to, false)], vec![]);
    }

    fn drag_out(&mut self) {
        self.drag_title(pos2(2060.0, 250.0));
        assert_eq!(self.app.status, "export: moved to a separate window");
        assert_eq!(count(&self.idle().0, WHOLE), 0, "the in-app copy is gone");
        assert_eq!(count(&self.outside(), WHOLE), 1, "one window outside");
        let x = self.child.borrow().position.unwrap().x;
        assert!(x > 180.0 + SIZE.x, "past the main window's right edge: {x}");
    }

    fn click_at(&mut self, p: Pos2) -> bool {
        self.frame(vec![], vec![moved(p), button(p, true)]);
        self.frame(vec![], vec![button(p, false)]).1
    }

    /// Click `label` outside. Returns whether the main window was asked to
    /// take the focus in that frame.
    fn click(&mut self, label: &str) -> bool {
        let p = only(&self.outside(), label);
        let focus = self.click_at(p);
        if self.app.show_export { self.idle(); }
        focus
    }

    fn format(&self) -> &'static str {
        ExportFormat::ALL[self.app.export_fmt].extension()
    }

    /// The window is gone and the main window took the focus once. `focus`
    /// is from the frame that closed it.
    fn assert_closed(&mut self, focus: bool, how: &str) {
        let asked = (0..3).filter(|_| self.frame(vec![], vec![]).1).count() + focus as usize;
        assert_eq!(asked, 1, "{how}: focus returns to the main window");
        assert!(!self.app.show_export, "{how}: closed");
        let (root, again) = self.idle();
        assert!(self.outside().is_empty(), "{how}: window gone");
        assert_eq!(count(&root, WHOLE), 0, "{how}: not back in the main window");
        assert!(!again, "{how}: focus is asked for once");
    }
}

#[test]
fn v4030_export_window_dragged_outside_keeps_scope_path_and_format() {
    let mut rig = Rig::new("v4030choices");
    let dir = std::env::temp_dir().join(format!("v4030-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Something to export.
    rig.app.sample_rate = 48_000;
    rig.app.assets = vec![Asset::audio(0, "tone".into(), dir.join("tone.wav"), vec![0.5f32; 4800].into(), false)];
    rig.app.arr.tracks[0].lanes[0].clips.push(Clip::new(0, 0));
    rig.open();
    let first = rig.corner();
    // Dropped inside, it stays an in-app window.
    rig.drag_title(pos2(500.0, 430.0));
    assert!(only(&rig.idle().0, TITLE).distance(pos2(500.0, 430.0)) < 2.0);
    assert!(rig.outside().is_empty());
    let put = rig.corner();
    assert!(put.distance(first) > 20.0);
    // One choice made here, the others in the separate window.
    let whole = only(&rig.idle().0, WHOLE);
    rig.frame(vec![moved(whole), button(whole, true)], vec![]);
    rig.frame(vec![button(whole, false)], vec![]);
    assert!(rig.app.export_whole);
    rig.drag_out();
    assert!(rig.app.export_whole, "the choice came along");
    rig.click(EACH);
    assert!(rig.app.export_tracks && !rig.app.export_whole);
    only(&rig.outside(), "Destination folder:");
    rig.click(WHOLE);
    // Type a path into the box, which is beside its caption.
    rig.app.export_path.clear();
    rig.idle();
    let at = only(&rig.outside(), "Destination:");
    rig.click_at(pos2(at.x + 120.0, at.y));
    let path = dir.join("mix").to_string_lossy().into_owned();
    rig.frame(vec![], vec![Event::Text(path.clone())]);
    assert_eq!(rig.app.export_path, path);
    rig.idle();
    // Find a format by name. Escape closes only the list, also held down.
    rig.click(WAV);
    rig.frame(vec![], vec![Event::Text("lossless".into())]);
    rig.idle();
    assert_eq!((count(&rig.outside(), FLAC), count(&rig.outside(), OGG)), (1, 0));
    rig.frame(vec![], key(Key::Escape, false));
    rig.frame(vec![], key(Key::Escape, true));
    rig.idle();
    assert_eq!((count(&rig.outside(), FLAC), count(&rig.outside(), WHOLE)), (0, 1), "only the list closed");
    rig.click(WAV);
    rig.click(FLAC);
    assert_eq!(rig.format(), "flac");
    // The bar's button brings this one forward.
    let raised = rig.child.borrow().focused;
    let root = rig.press_export();
    assert_eq!((count(&root, WHOLE), count(&rig.outside(), WHOLE)), (0, 1), "still one");
    assert_eq!(rig.child.borrow().focused, raised + 1);
    let focus = rig.click("Export");
    assert!(rig.app.status.contains("mix.flac"), "{}", rig.app.status);
    rig.assert_closed(focus, "export");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !matches!(rig.app.export_job, ExportJob::Done { .. }) && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(20));
        rig.app.drain_events();
    }
    assert!(rig.app.status.starts_with("exported mix"), "{}", rig.app.status);
    assert!(std::fs::read(dir.join("mix.flac")).unwrap().starts_with(b"fLaC"), "the chosen format, at the chosen path");
    // It opens again where it was picked up, with the same choices.
    rig.open();
    assert!(rig.corner().distance(put) < 2.0, "{:?} {put:?}", rig.corner());
    assert_eq!((rig.app.export_path.as_str(), rig.format(), rig.app.export_whole), (path.as_str(), "flac", true));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn v4030_every_way_to_close_the_outside_export_window_leaves_one_copy() {
    let mut rig = Rig::new("v4030close");
    for how in ["window close", "window close during a click on Export", "Escape outside", "Escape in the main window"] {
        rig.open();
        rig.drag_out();
        let focus = match how {
            "window close" => { rig.child.borrow_mut().close = true; rig.frame(vec![], vec![]).1 }
            "Escape outside" => rig.frame(vec![], key(Key::Escape, false)).1,
            "Escape in the main window" => rig.frame(key(Key::Escape, false), vec![]).1,
            _ => {
                let p = only(&rig.outside(), "Export");
                rig.frame(vec![], vec![moved(p), button(p, true)]);
                rig.child.borrow_mut().close = true;
                rig.frame(vec![], vec![button(p, false)]).1
            }
        };
        assert_eq!(rig.app.status, "export window closed \u{2014} nothing rendered", "{how}");
        assert!(matches!(rig.app.export_job, ExportJob::Idle), "{how}: nothing rendered");
        rig.assert_closed(focus, how);
    }
    rig.open();
}

/// In the main window it grows with its notes. Outside it cannot.
#[test]
fn v4030_every_note_fits_outside() {
    let mut rig = Rig::new("v4030notes");
    rig.open();
    rig.drag_out();
    for scope in ["Current selection (0 clip(s))", EACH, WHOLE] {
        for fmt in [WAV, OGG] {
            rig.app.export_fmt = ExportFormat::ALL.iter().position(|f| f.label() == fmt).unwrap();
            rig.idle();
            rig.click(scope);
            let (content, view) = rig.ctx
                .data(|d| d.get_temp::<(egui::Vec2, egui::Vec2)>(egui::Id::new(EXPORT_SCROLL_EXTENT)))
                .unwrap();
            assert!(content.x <= view.x + 0.5 && content.y <= view.y + 0.5, "{scope} {fmt}: {content:?} in {view:?}");
            only(&rig.outside(), "Export");
        }
    }
}
