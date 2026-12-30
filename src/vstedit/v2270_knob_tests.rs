// v2270 (card t_557e2632): which changes in a plugin window become undo
// steps. A simulated plugin and mouse on a simulated clock, stepped the way
// both editor twins step a VST2/CLAP window.

use super::*;
use crate::vsthost::VstParamDesc;

const HERE: Mouse = Mouse { down: true, over: true };
const HOVER: Mouse = Mouse { down: false, over: true };
const AWAY: Mouse = Mouse { down: false, over: false };

struct Rig {
    cells: Arc<VstParams>,
    watch: KnobWatch,
    /// The plugin's own values.
    plug: Vec<f32>,
    now: Instant,
    mouse: Mouse,
    /// The audio thread runs and hands host writes to the plugin.
    audio: bool,
}

impl Rig {
    fn new(n: usize) -> Self {
        let descs: Vec<_> = (0..n)
            .map(|k| VstParamDesc { id: k as u32, default: 0.5, writable: true, ..Default::default() })
            .collect();
        Self::with(&descs)
    }

    fn with(descs: &[VstParamDesc]) -> Self {
        let cells = VstParams::new(descs);
        let mut r = Self {
            watch: KnobWatch::new(cells.clone(), true),
            plug: cells.values(),
            cells,
            now: Instant::now(),
            mouse: AWAY,
            audio: true,
        };
        r.run(1000);
        r
    }

    fn tell(&self, r: Report) {
        self.cells.reports().push(r);
    }

    /// `ms` of pump steps, 10 ms each.
    fn run(&mut self, ms: u64) {
        for _ in 0..ms.div_ceil(10) {
            self.now += Duration::from_millis(10);
            if self.audio {
                for k in 0..self.plug.len() {
                    if let Some(v) = self.cells.pending(k) {
                        self.cells.mark_sent(k, v);
                        self.plug[k] = v;
                    }
                }
            }
            let (now, mouse, plug) = (self.now, self.mouse, &mut self.plug);
            self.watch.step(now, || self.cells.reports().pop(), || mouse, |k| Some(plug[k]));
            self.watch.deliver(now, |k, v| {
                plug[k] = v;
                true
            });
            if self.watch.pull_due(now) {
                for (k, v) in plug.iter().enumerate() {
                    self.watch.saw(now, k, *v);
                }
                self.watch.pulled(plug.len());
            }
        }
    }

    fn steps(&self) -> Vec<Vec<(usize, f32, f32)>> {
        self.cells.take_gestures(true).into_iter().map(|g| g.changes).collect()
    }

    /// The user turns knob `k` through `path` with the button held.
    fn turn(&mut self, k: usize, path: &[f32], announced: bool) {
        self.mouse = HERE;
        self.run(30);
        if announced {
            self.tell(Report::Begin(k as u32));
        }
        for &v in path {
            self.plug[k] = v;
            if announced {
                self.tell(Report::Value(k as u32, v as f64));
            }
            self.run(80);
        }
        assert!(!self.cells.has_gestures(), "no step while the button is held");
        if announced {
            self.tell(Report::End(k as u32));
        }
        self.mouse = HOVER;
        self.run(100);
    }
}

#[test]
fn v2270_hosted_a_reported_drag_is_one_step() {
    let mut r = Rig::new(3);
    r.turn(1, &[0.6, 0.7, 0.9], true);
    assert_eq!(r.steps(), [[(1, 0.5, 0.9)]]);
    assert_eq!(r.cells.get(1), 0.9, "slooper's own slider follows");
    r.run(5000);
    assert!(r.steps().is_empty());
}

#[test]
fn v2270_hosted_a_silent_plugin_is_judged_by_the_mouse() {
    let mut r = Rig::new(3);
    r.turn(1, &[0.6, 0.7, 0.9], false);
    assert_eq!(r.steps(), [[(1, 0.5, 0.9)]]);
}

/// A click that is over before the next read of the values.
#[test]
fn v2270_hosted_a_quick_click_in_a_silent_plugin_counts() {
    let mut r = Rig::new(3);
    r.mouse = HERE;
    r.run(20);
    r.plug[2] = 1.0;
    r.mouse = HOVER;
    r.run(200);
    assert_eq!(r.steps(), [[(2, 0.5, 1.0)]]);
}

#[test]
fn v2270_hosted_automation_makes_no_step() {
    for announced in [false, true] {
        let mut r = Rig::new(2);
        if announced {
            r.turn(0, &[0.7], true);
            r.steps();
        }
        for i in 0..100 {
            r.cells.set(1, i as f32 / 100.0);
            r.mouse = if (30..60).contains(&i) { HERE } else { HOVER };
            r.run(20);
        }
        r.mouse = HOVER;
        r.run(1000);
        assert!(r.steps().is_empty(), "announced {announced}");
        assert_eq!(r.plug[1], 0.99);
    }
}

#[test]
fn v2270_hosted_a_meter_makes_no_step_even_during_a_drag() {
    let mut r = Rig::new(3);
    let wobble = |r: &mut Rig, n: u32| {
        for i in 0..n {
            r.plug[2] = (i % 7) as f32 / 7.0;
            r.run(50);
        }
    };
    wobble(&mut r, 60);
    assert!(r.steps().is_empty(), "meter alone");
    r.mouse = HERE;
    wobble(&mut r, 5);
    r.plug[0] = 0.8;
    wobble(&mut r, 5);
    r.mouse = HOVER;
    wobble(&mut r, 20);
    assert_eq!(r.steps(), [[(0, 0.5, 0.8)]]);
}

/// Linked parameters of a plugin that announces its edits.
#[test]
fn v2270_hosted_only_the_announced_knob_counts() {
    let mut r = Rig::new(3);
    r.mouse = HERE;
    r.tell(Report::Begin(0));
    r.plug[0] = 0.2;
    r.plug[1] = 0.1;
    r.tell(Report::Value(0, 0.2));
    r.tell(Report::Value(1, 0.1));
    r.run(700);
    r.tell(Report::End(0));
    r.mouse = HOVER;
    r.run(100);
    assert_eq!(r.steps(), [[(0, 0.5, 0.2)]]);
}

#[test]
fn v2270_hosted_readouts_and_program_selectors_are_not_knobs() {
    let d = |writable, program_change| VstParamDesc { default: 0.5, writable, program_change, ..Default::default() };
    let mut r = Rig::with(&[d(false, false), d(true, true)]);
    for announced in [false, true] {
        r.turn(0, &[0.9, 0.3], announced);
        r.turn(1, &[0.9, 0.3], announced);
    }
    assert!(r.steps().is_empty());
}

#[test]
fn v2270_hosted_a_preset_click_is_not_a_knob() {
    let mut r = Rig::new(40);
    r.mouse = HERE;
    r.run(30);
    r.plug.fill(0.25);
    r.run(100);
    r.mouse = HOVER;
    r.run(500);
    assert!(r.steps().is_empty());
    assert_eq!(r.cells.get(39), 0.25);
}

#[test]
fn v2270_hosted_wheel_notches_join_until_they_rest() {
    let mut r = Rig::new(2);
    r.mouse = HOVER;
    let notch = |r: &mut Rig, k: u32, v: f32| {
        r.tell(Report::Begin(k));
        r.plug[k as usize] = v;
        r.tell(Report::Value(k, v as f64));
        r.tell(Report::End(k));
        r.run(100);
    };
    for v in [0.55, 0.6, 0.65] {
        notch(&mut r, 0, v);
    }
    r.run(600);
    notch(&mut r, 0, 0.7);
    notch(&mut r, 1, 0.9);
    let near = |a: &[(usize, f32, f32)], k, old: f32, new: f32| {
        assert!(a.len() == 1 && a[0].0 == k && (a[0].1 - old).abs() < 1e-5 && (a[0].2 - new).abs() < 1e-5, "{a:?}");
    };
    let s = r.steps();
    assert_eq!(s.len(), 3, "{s:?}");
    near(&s[0], 0, 0.5, 0.65);
    near(&s[1], 0, 0.65, 0.7);
    near(&s[2], 1, 0.5, 0.9);
}

/// Undo writes the old value into the cell. The plugin may answer with the
/// newer one until its next audio block.
#[test]
fn v2270_hosted_an_undone_knob_stays_undone() {
    for audio in [true, false] {
        for announced in [true, false] {
            let mut r = Rig::new(2);
            r.audio = audio;
            r.turn(0, &[0.9], announced);
            assert_eq!(r.steps(), [[(0, 0.5, 0.9)]]);
            r.cells.set(0, 0.5);
            r.run(3000);
            assert_eq!((r.cells.get(0), r.plug[0]), (0.5, 0.5), "audio {audio}, announced {announced}");
            assert!(r.steps().is_empty(), "an undo is not an edit");
        }
    }
}

#[test]
fn v2270_hosted_a_begin_without_end_still_finishes() {
    let mut r = Rig::new(2);
    r.mouse = HERE;
    r.tell(Report::Begin(0));
    r.plug[0] = 0.75;
    r.tell(Report::Value(0, 0.75));
    r.run(100);
    r.mouse = HOVER;
    r.run(3000);
    assert_eq!(r.steps(), [[(0, 0.5, 0.75)]]);
}

#[test]
fn v2270_hosted_closing_the_window_keeps_the_edit() {
    let mut r = Rig::new(2);
    r.mouse = HERE;
    r.tell(Report::Begin(0));
    r.tell(Report::Value(0, 0.75));
    r.run(50);
    let cells = r.cells.clone();
    drop(r);
    assert_eq!(cells.take_gestures(true).len(), 1);
    cells.reports().push(Report::Begin(0));
    assert!(cells.reports().pop().is_none(), "nobody listens without a window");
}

/// Dragonfly's VST2 reports 84.5 for 0.845; the knob's own value counts.
#[test]
fn v2270_hosted_vst2_report_values_are_read_from_the_plugin() {
    let r = Reports::default();
    r.listening.store(true, Ordering::Relaxed);
    for x in [Report::Begin(1), Report::Value(1, 84.5), Report::Value(7, 1.0), Report::Value(u32::MAX, 1.0), Report::End(1)] {
        r.push(x);
    }
    let plug = [0.25, 0.845];
    let got: Vec<_> = std::iter::from_fn(|| r.pop_vst2(2, |k| plug[k])).collect();
    assert_eq!(got, [Report::Begin(1), Report::Value(1, 0.845f32 as f64), Report::End(1)]);
}

/// Some plugins report the values the host sets. The write can land between
/// the pump's look at the cells and its read of the report.
#[test]
fn v2270_hosted_an_echoed_host_write_is_not_an_edit() {
    let mut r = Rig::new(2);
    r.mouse = HOVER;
    r.run(100);
    let cells = r.cells.clone();
    let mut echo = Some(Report::Value(1, 0.8));
    let next = || {
        cells.set(1, 0.8);
        echo.take()
    };
    r.watch.step(r.now, next, || HOVER, |_| Some(0.8));
    r.plug[1] = 0.8;
    r.run(1000);
    assert!(r.steps().is_empty());
}

#[test]
fn v2270_hosted_a_reported_lfo_makes_no_step_when_hovered() {
    let mut r = Rig::new(1);
    for i in 0..120 {
        r.mouse = if i < 60 { AWAY } else { HOVER };
        r.plug[0] = (i % 7) as f32 / 7.0;
        r.tell(Report::Value(0, r.plug[0] as f64));
        r.run(50);
    }
    r.run(1000);
    assert!(r.steps().is_empty());
}

/// v2380: CHOWTapeModel (CLAP) names the knob but not its value. An undo that
/// comes before the next pull still has to reach the plugin, and the last
/// stretch of the drag counts even when a pull saw the middle of it.
#[test]
fn v2380_an_unreported_value_is_in_the_cell_when_the_edit_is_filed() {
    for (middle, ms) in [(0.8, 10), (0.7, 600)] {
        let mut r = Rig::new(1);
        r.mouse = HERE;
        r.tell(Report::Begin(0));
        r.plug[0] = middle;
        r.run(ms);
        r.plug[0] = 0.8;
        r.run(10);
        r.tell(Report::End(0));
        r.mouse = HOVER;
        r.run(30);
        assert_eq!(r.steps(), [vec![(0, 0.5, 0.8)]], "pull at {middle}");
        assert_eq!(r.cells.get(0), 0.8);
        r.cells.set(0, 0.5); // undo
        r.run(1000);
        assert_eq!((r.plug[0], r.cells.get(0)), (0.5, 0.5), "pull at {middle}");
        assert!(r.steps().is_empty());
    }
}
