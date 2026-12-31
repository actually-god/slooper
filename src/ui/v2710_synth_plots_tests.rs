//! v2710 (card t_acf67ba9): every open window of a built-in synth plots the
//! output of its own track. Real engine blocks feed the painted windows.

use super::tests::{clear_canvas, headless_app, moved};
use super::v1093_native_synth_scroll_pins::run;
use super::*;
use egui::epaint::{ClippedShape, Shape};

type Pump = Box<dyn FnMut(&mut Vec<(u32, Vec<u8>)>)>;

struct Rig {
    app: App,
    ctx: egui::Context,
    pump: Pump,
}

impl Rig {
    /// These synths on tracks 0, 1, ..., each with its window open.
    fn new(tag: &str, stems: &[&str]) -> Self {
        let mut app = headless_app(tag);
        clear_canvas(&mut app);
        app.show_rack = false;
        app.show_mixer = false;
        app.show_master = false;
        let engine = app.backend.engine.clone();
        engine.set_sample_rate(48_000);
        let pump = Box::new(crate::audio::test_synth_pump(&engine, 512));
        let mut rig = Self { app, ctx: egui::Context::default(), pump };
        for (t, stem) in stems.iter().enumerate() {
            rig.bind(t, stem);
            rig.app.open_synth_window(t);
            rig.frames(3);
        }
        rig
    }

    fn bind(&mut self, t: usize, stem: &str) {
        self.app.set_track_synth_stem(t, stem);
        let handle = self.app.track_synth_inst[t].clone();
        assert!(handle.is_some(), "{stem} must bind: {}", self.app.status);
        self.app.backend.engine.set_track_synth(t, handle);
    }

    fn frames(&mut self, n: usize) -> Vec<ClippedShape> {
        let mut shapes = Vec::new();
        for _ in 0..n {
            shapes = run(&mut self.app, &self.ctx, vec![]);
        }
        shapes
    }

    fn blocks(&mut self, n: usize) {
        for _ in 0..n {
            (self.pump)(&mut Vec::new());
        }
    }

    /// Hold a note on track `t` until `silence`.
    fn hold(&self, t: usize, note: u8) {
        self.app.backend.engine.play_audition(t, Arc::from(vec![(0, 3, 0, note, 110)]), None);
    }

    /// Stop every note, and wait until the plots have run dry.
    fn silence(&mut self) {
        self.app.backend.engine.stop_audition();
        for _ in 0..40 {
            self.blocks(40);
            self.frames(1);
        }
    }

    /// Long enough for every band of the analyzer.
    fn listen(&mut self) -> Vec<ClippedShape> {
        for _ in 0..12 {
            self.blocks(8);
            self.frames(1);
        }
        self.frames(1)
    }

    fn index(&self, t: usize) -> usize {
        win_slot(&self.app, &DynKind::Synth(t).key()).unwrap_or_else(|| panic!("no window for track {t}"))
    }

    fn rect(&self, t: usize) -> egui::Rect {
        let i = self.index(t);
        let [x, y, w, h] = if is_docked(&self.app, i) { self.app.dock_rects[i] } else { win_rect(&self.app, i) };
        egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
    }

    fn place(&mut self, t: usize, r: [f32; 4]) {
        let i = self.index(t);
        *win_rect_mut(&mut self.app, i) = r;
        self.app.request_float_rect(i, r);
        self.frames(3);
    }

    fn dock(&mut self, t: usize) {
        let i = self.index(t);
        dock_last(&mut self.app, i);
        self.frames(4);
    }

    fn click(&mut self, at: egui::Pos2) {
        for pressed in [true, false] {
            let button = egui::Event::PointerButton {
                pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
            };
            run(&mut self.app, &self.ctx, vec![moved(at), button]);
        }
        self.frames(3);
    }

    /// Click a button in the title row of the docked window of `t`.
    fn click_title(&mut self, t: usize, label: &str) {
        let row = self.rect(t);
        let row = egui::Rect::from_min_size(row.min, egui::vec2(row.width(), 40.0));
        let at = self.frames(1).iter().find_map(|s| match &s.shape {
            Shape::Text(x) if x.galley.text() == label => {
                Some(x.visual_bounding_rect().center()).filter(|p| row.contains(*p))
            }
            _ => None,
        });
        self.click(at.unwrap_or_else(|| panic!("track {t}: no {label:?} in its title row")));
    }

    fn taps(&self) -> Vec<usize> {
        self.app.backend.engine.synth_output_tracks()
    }

    /// The painted plots of the window of `t`.
    fn plots(&self, shapes: &[ClippedShape], t: usize) -> Plots {
        let window = self.rect(t).expand(1.0);
        let pal = crate::kit::active_palette();
        let caption = shapes.iter().position(|s| matches!(&s.shape, Shape::Text(x)
            if x.galley.text() == "Output waveform / spectrum" && window.contains(x.pos)))
            .unwrap_or_else(|| panic!("track {t}: no plots in {window:?}"));
        let mut beds = shapes[caption..].iter().filter_map(|s| match &s.shape {
            Shape::Rect(r) if r.fill == pal.spec_bed && window.contains_rect(r.rect) => Some(r.rect),
            _ => None,
        });
        let (wave, spec) = (beds.next().expect("waveform bed"), beds.next().expect("spectrum bed"));
        assert!(wave.bottom() < spec.top());
        let mut plots = Plots { wave: Vec::new(), peak: None };
        let mut top = spec.bottom() - 3.0;
        for s in shapes {
            match &s.shape {
                Shape::LineSegment { points, stroke }
                    if stroke.color == pal.spec_trace && points.iter().all(|p| wave.contains(*p)) =>
                {
                    let up = points.iter().map(|p| wave.center().y - p.y).fold(f32::MIN, f32::max);
                    plots.wave.push(up);
                }
                Shape::Mesh(m) if !m.vertices.is_empty() && m.vertices.iter().all(|v| spec.contains(v.pos)) => {
                    for v in &m.vertices {
                        if v.pos.y < top {
                            top = v.pos.y;
                            plots.peak = Some((v.pos.x - spec.left()) / spec.width());
                        }
                    }
                }
                _ => {}
            }
        }
        plots
    }
}

#[derive(Debug)]
struct Plots {
    /// Height of each waveform column above the centre line.
    wave: Vec<f32>,
    /// Where the highest spectrum bar is, 0..1 from the left.
    peak: Option<f32>,
}

impl Plots {
    /// (waveform drawn, spectrum drawn)
    fn ink(&self) -> (bool, bool) {
        (self.wave.iter().any(|y| y.abs() > 1.5), self.peak.is_some())
    }
}

const LIVE: (bool, bool) = (true, true);
const FLAT: (bool, bool) = (false, false);

#[test]
fn v2710_two_windows_each_plot_their_own_track() {
    // Two of a kind, so nothing but the track tells them apart.
    let mut rig = Rig::new("v2710two", &["tri_osc", "tri_osc"]);
    rig.place(0, [5.0, 60.0, 600.0, 760.0]);
    rig.place(1, [620.0, 60.0, 600.0, 760.0]);
    assert_eq!(rig.taps(), [0, 1]);
    let quiet = rig.listen();
    assert_eq!([0, 1].map(|t| rig.plots(&quiet, t).ink()), [FLAT, FLAT], "nothing plays");

    // The window opened first is as live as the one opened last.
    for (t, ink) in [(0, [LIVE, FLAT]), (1, [FLAT, LIVE])] {
        rig.hold(t, 60);
        let shapes = rig.listen();
        assert_eq!([0, 1].map(|w| rig.plots(&shapes, w).ink()), ink, "only track {t} plays");
        rig.silence();
        let shapes = rig.frames(1);
        assert_eq!([0, 1].map(|w| rig.plots(&shapes, w).ink()), [FLAT, FLAT], "track {t} fell silent");
    }

    // Both at once: a low note in one, a high note in the other.
    rig.hold(0, 40);
    rig.hold(1, 88);
    let shapes = rig.listen();
    let [low, high] = [0, 1].map(|t| rig.plots(&shapes, t));
    assert_eq!([low.ink(), high.ink()], [LIVE, LIVE]);
    assert_ne!(low.wave, high.wave);
    let (l, h) = (low.peak.unwrap(), high.peak.unwrap());
    assert!(h - l > 0.2, "four octaves apart, seen at {l} and {h}");
}

#[test]
fn v2710_a_closed_or_hidden_window_stops_its_tap() {
    let mut rig = Rig::new("v2710hide", &["tri_osc", "tri_osc", "tri_osc"]);
    for t in 0..3 {
        rig.place(t, [5.0 + t as f32 * 478.0, 60.0, 470.0, 760.0]);
        rig.hold(t, 60);
    }
    rig.listen();
    assert_eq!(rig.taps(), [0, 1, 2]);

    // Folded with the triangle in its title bar, and unfolded again.
    let style = rig.ctx.global_style();
    let margin = egui::Frame::window(&style).total_margin();
    let row = rig.ctx.fonts_mut(|f| f.row_height(&egui::TextStyle::Heading.resolve(&style)));
    let fold = rig.rect(0).min
        + egui::vec2(margin.left + style.spacing.icon_width * 0.5, (row + margin.sum().y) * 0.5);
    rig.click(fold);
    assert_eq!(rig.taps(), [1, 2], "a folded window");
    let shapes = rig.listen();
    assert_eq!([1, 2].map(|t| rig.plots(&shapes, t).ink()), [LIVE, LIVE], "the others go on");
    rig.app.backend.engine.stop_audition();
    rig.blocks(80); // the held note ends while nobody looks at track 0
    rig.click(fold);
    assert_eq!(rig.taps(), [0, 1, 2]);
    let shapes = rig.frames(1);
    assert_eq!(rig.plots(&shapes, 0).ink(), FLAT, "no old picture");

    // A folded dock panel, and a tab in the background.
    rig.place(2, [5.0, 60.0, 470.0, 760.0]);
    rig.dock(0);
    rig.dock(1);
    assert_eq!(rig.taps(), [0, 1, 2], "docking changes nothing");
    rig.click_title(0, "\u{2013}");
    assert_eq!(rig.taps(), [1, 2], "a folded panel");
    rig.click_title(0, "+");
    assert_eq!(rig.taps(), [0, 1, 2]);
    let (a, b) = (rig.index(0), rig.index(1));
    dock_tab_into(&mut rig.app, b, a);
    rig.frames(3);
    assert_eq!(rig.taps(), [1, 2], "a tab behind another");
    rig.app.open_synth_window(0);
    rig.frames(3);
    assert_eq!(rig.taps(), [0, 2]);

    // Closed, docked and floating, and with its instrument removed.
    rig.click_title(0, "x");
    assert!(rig.app.synth_window(0).is_none(), "the x closed it");
    assert_eq!(rig.taps(), [1, 2]);
    rig.app.close_synth_window(2);
    rig.frames(1);
    assert_eq!(rig.taps(), [1]);
    rig.app.set_track_synth_stem(1, "");
    rig.frames(2);
    assert!(rig.taps().is_empty());
}

/// Another synth on one track empties that window's plots and no other's.
#[test]
fn v2710_a_new_synth_starts_with_empty_plots() {
    let mut rig = Rig::new("v2710swap", &["tri_osc", "tri_osc"]);
    rig.place(0, [5.0, 60.0, 600.0, 760.0]);
    rig.place(1, [620.0, 60.0, 600.0, 760.0]);
    rig.hold(0, 60);
    rig.hold(1, 60);
    let shapes = rig.listen();
    assert_eq!([0, 1].map(|t| rig.plots(&shapes, t).ink()), [LIVE, LIVE]);
    rig.blocks(4); // the old synth's last blocks, not drawn yet
    rig.bind(1, "piano");
    let shapes = rig.frames(1);
    assert_eq!([0, 1].map(|t| rig.plots(&shapes, t).ink()), [LIVE, FLAT]);
    assert_eq!(rig.taps(), [0, 1]);
    rig.hold(1, 72);
    let shapes = rig.listen();
    assert_eq!([0, 1].map(|t| rig.plots(&shapes, t).ink()), [LIVE, LIVE], "the new synth is heard");
}

/// Ten windows are all live, and no frame analyzes all of them.
#[test]
fn v2710_many_windows_take_turns_to_analyze() {
    const N: usize = 10;
    let mut rig = Rig::new("v2710many", &["tri_osc"; N]);
    for t in 0..N {
        rig.place(t, [5.0 + (t % 5) as f32 * 286.0, 50.0 + (t / 5) as f32 * 400.0, 280.0, 390.0]);
    }
    assert_eq!(rig.taps(), (0..N).collect::<Vec<_>>());
    let counts = |rig: &Rig| -> Vec<u64> {
        (0..N).map(|t| rig.app.synth_window(t).unwrap().output.spectrum_refreshes()).collect()
    };
    // Silent windows take no turn from the ones that play.
    for t in 0..4 {
        rig.hold(t, 48 + 3 * t as u8);
    }
    rig.listen();
    let start = counts(&rig);
    for _ in 0..20 {
        rig.blocks(2);
        rig.frames(1);
    }
    let turns: Vec<u64> = counts(&rig).iter().zip(&start).map(|(a, b)| a - b).collect();
    assert_eq!(turns, [20, 20, 20, 20, 0, 0, 0, 0, 0, 0], "four play");

    for t in 4..N {
        rig.hold(t, 48 + 3 * t as u8);
    }
    rig.listen();
    let start = counts(&rig);
    let mut before = start.clone();
    for _ in 0..20 {
        rig.blocks(2); // 21 ms, one display frame
        rig.frames(1);
        let now = counts(&rig);
        let ran = now.iter().zip(&before).filter(|(a, b)| a != b).count();
        assert_eq!(ran, 4, "{before:?} {now:?}");
        before = now;
    }
    let turns: Vec<u64> = before.iter().zip(&start).map(|(a, b)| a - b).collect();
    assert!(turns.iter().all(|&n| n == 8), "20 frames, 4 each, 10 windows: {turns:?}");
}
