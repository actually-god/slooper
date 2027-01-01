//! v3710 (card t_d082e255): Alt + drag on a clip edge stretches the clip: its
//! content fills the new length and the other edge stays put. Real grid
//! gestures on an audio, a MIDI and an automation clip, and the undo keys.
use super::tests::{moved, test_time, v377_combo};
use super::v2480_export_playhead_pins::{rig, Rig, SR};
use super::*;
use crate::arrange::Stretch;
use crate::automation::{Automation, TARGET_TRACK_VOL};
use egui::{CursorIcon, Event, Modifiers};

/// Every clip plays this much, from `AT` on the snap grid.
const LEN: u64 = 24_000;
const AT: u64 = 48_000;
const END: u64 = AT + LEN;
type Id = (usize, usize, usize);
const AUDIO: Id = (0, 0, 0);
const MIDI: Id = (1, 0, 0);
const AUTO: Id = (0, 1, 0);

struct Grid(Rig);

fn grid(tag: &str) -> Grid {
    let mut r = rig(tag, &[(0, TARGET_TRACK_VOL)], None);
    r.app.snap_on = true;
    for (t, l, c) in [AUDIO, MIDI, AUTO] {
        let clip = &mut r.app.arr.tracks[t].lanes[l].clips[c];
        clip.pos = AT;
        let asset = clip.asset;
        assert_eq!(r.app.asset_len(asset), LEN);
    }
    r.app.hist.reset();
    let mut g = Grid(r);
    g.idle();
    assert_eq!(LEN % (2 * g.0.app.snap_unit() as u64), 0, "half the clip is on the snap grid");
    g
}

impl Grid {
    fn pass(&mut self, events: Vec<Event>) -> (Vec<egui::epaint::ClippedShape>, CursorIcon) {
        let (app, ctx) = (&mut self.0.app, &self.0.ctx);
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
            time: Some(test_time()),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            app.handle_shortcuts(ui.ctx());
            app.ui_root(ui);
        });
        out.textures_delta.clear();
        (out.shapes, out.platform_output.cursor_icon)
    }

    fn idle(&mut self) {
        for _ in 0..3 {
            self.pass(vec![]);
        }
    }

    fn clip(&self, (t, l, c): Id) -> Clip {
        self.0.app.arr.tracks[t].lanes[l].clips[c]
    }

    fn set(&mut self, (t, l, c): Id, clip: Clip) {
        self.0.app.arr.tracks[t].lanes[l].clips[c] = clip;
        self.0.app.hist.reset();
        self.idle();
    }

    fn span(&self, id: Id) -> (u64, u64) {
        let c = self.clip(id);
        (c.pos, c.end(self.0.app.asset_len(c.asset)))
    }

    /// The part of `id`'s lane between two timeline samples.
    fn area(&self, id: Id, from: u64, to: u64) -> egui::Rect {
        let app = &self.0.app;
        let lane = app.lane_rects.iter().find(|l| l.0 == (id.0, id.1)).expect("the lane is painted").1;
        let x = |s| x_of(lane.min.x - app.hscroll, s, SR as f64, app.px_per_sec as f64);
        lane_clip_rect(lane, x(from), x(to))
    }

    /// Where to take the edge at `at`. On a curve that is its end node, which
    /// wins without Alt.
    fn edge(&self, id: Id, at: u64) -> egui::Pos2 {
        let (from, to) = self.span(id);
        let r = self.area(id, from, to);
        let c = self.clip(id);
        let y = match &self.0.app.assets[c.asset as usize].automation {
            Some(a) => auto_map_y(&self.0.app, &c, a.nodes[usize::from(at > from)].v, r),
            None => r.center().y,
        };
        egui::pos2(self.area(id, at, at).min.x, y)
    }

    fn button(&mut self, pos: egui::Pos2, pressed: bool, modifiers: Modifiers) {
        let button = egui::PointerButton::Primary;
        self.pass(vec![Event::ModifiersChanged(modifiers), moved(pos), Event::PointerButton { pos, button, pressed, modifiers }]);
    }

    /// Take the edge of `id` at `from`, held with `mods`, and pull it to `to`.
    /// Returns where the pointer is.
    fn pull(&mut self, id: Id, from: u64, to: u64, mods: Modifiers) -> egui::Pos2 {
        self.0.app.select_one(id);
        self.idle();
        let (a, b) = (self.edge(id, from), self.edge(id, to));
        self.pass(vec![Event::ModifiersChanged(mods), moved(a)]);
        self.button(a, true, mods);
        self.move_to(a + (b - a) * 0.5);
        self.move_to(b);
        b
    }

    fn move_to(&mut self, p: egui::Pos2) {
        self.pass(vec![moved(p)]);
        self.pass(vec![moved(p)]);
    }

    fn drag(&mut self, id: Id, from: u64, to: u64, mods: Modifiers) {
        let at = self.pull(id, from, to, mods);
        self.button(at, false, mods);
        self.pass(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        self.idle();
    }

    fn undo(&mut self, redo: bool) {
        v377_combo(&mut self.0.app, &self.0.ctx, egui::Key::Z, redo);
        self.idle();
    }

    fn curve(&self) -> Automation {
        let k = self.clip(AUTO).asset as usize;
        (**self.0.app.assets[k].automation.as_ref().unwrap()).clone()
    }
}

#[test]
fn v3710_alt_drag_stretches_either_edge_of_every_kind_and_undo_restores_it() {
    let mut g = grid("v3710-main");
    let (arr, curve, pattern) = (g.0.app.arr.clone(), g.curve(), g.0.app.assets[1].pattern.clone());
    // (the edge, where it goes, the clip's span then)
    let cases = [
        (END, END + LEN, (AT, END + LEN)),
        (END, AT + LEN / 2, (AT, AT + LEN / 2)),
        (AT, AT - LEN, (AT - LEN, END)),
        (AT, AT + LEN / 2, (AT + LEN / 2, END)),
    ];
    for id in [AUDIO, MIDI, AUTO] {
        for (from, to, want) in cases {
            let what = format!("{id:?} {from} to {to}");
            let at = g.pull(id, from, to, Modifiers::ALT);
            assert_eq!(g.span(id), want, "{what}: preview while held");
            assert_eq!(g.0.app.hist.undo_len(), 0, "{what}: not filed while held");
            assert!(g.0.app.status.starts_with("clip length "), "{what}: {}", g.0.app.status);
            g.button(at, false, Modifiers::ALT);
            g.pass(vec![Event::ModifiersChanged(Modifiers::NONE)]);
            g.idle();
            let c = g.clip(id);
            assert_eq!(g.span(id), want, "{what}");
            assert_eq!((c.stretch, c.cut, c.pre_pad), (Stretch::from((want.1 - want.0, LEN)), 0, 0), "{what}");
            assert_eq!(g.0.app.hist.undo_len(), 1, "{what}: one step");
            // Nothing but this clip changed.
            let mut rest = g.0.app.arr.clone();
            rest.tracks[id.0].lanes[id.1].clips[id.2] = arr.tracks[id.0].lanes[id.1].clips[id.2];
            assert_eq!(rest, arr, "{what}");
            assert_eq!((g.curve(), g.0.app.assets.len()), (curve.clone(), 3), "{what}");
            assert_eq!(g.0.app.assets[1].pattern, pattern, "{what}");
            g.undo(false);
            assert_eq!(g.0.app.arr, arr, "{what}: undone, {}", g.0.app.status);
            g.undo(true);
            assert_eq!(g.clip(id), c, "{what}: redone");
            g.undo(false);
            g.0.app.hist.reset();
            g.idle();
        }
    }
}

#[test]
fn v3710_a_stretched_sample_is_heard_to_its_new_end() {
    let mut g = grid("v3710-heard");
    let arr = &mut g.0.app.arr;
    arr.tracks[AUTO.0].lanes[AUTO.1].clips.clear();
    arr.tracks[MIDI.0].lanes[MIDI.1].clips.clear();
    arr.tracks[0].lanes[0].clips.push(Clip::new(0, 6 * LEN));
    g.0.app.backend.engine.set_track_fx(0, TrackFx::default());
    g.0.app.hist.reset();
    g.idle();
    g.drag(AUDIO, END, END + LEN, Modifiers::ALT);
    g.0.publish();
    let mix = g.0.app.backend.engine.render_project().expect("the project renders");
    let peak = |r: std::ops::Range<u64>| mix[r.start as usize..r.end as usize].iter().fold(0.0f32, |p, x| p.max(x.abs()));
    for s in (AT..END + LEN).step_by(2_000) {
        assert!(peak(s..s + 2_000) > 0.1, "silent at {s}");
    }
    assert_eq!((peak(0..AT), peak(END + LEN..6 * LEN)), (0.0, 0.0), "silent outside the clip");
}

#[test]
fn v3710_a_drag_without_alt_at_the_press_still_trims() {
    let mut g = grid("v3710-plain");
    for id in [AUDIO, MIDI] {
        let was = g.clip(id);
        g.drag(id, END, AT + LEN / 2, Modifiers::NONE);
        assert_eq!(g.clip(id), Clip { play_len: Some(LEN / 2), ..was }, "{id:?} right");
        g.set(id, was);
        g.drag(id, AT, AT + LEN / 2, Modifiers::NONE);
        assert_eq!(g.clip(id), Clip { pos: AT + LEN / 2, cut: LEN / 2, ..was }, "{id:?} left");
        g.set(id, was);
    }
    // Alt pressed during a trim does not turn it into a stretch, and letting
    // Alt go during a stretch does not turn that into a trim.
    let was = g.clip(AUDIO);
    for (at_press, later) in [(Modifiers::NONE, Modifiers::ALT), (Modifiers::ALT, Modifiers::NONE)] {
        let p = g.pull(AUDIO, END, END + LEN / 2, at_press);
        g.pass(vec![Event::ModifiersChanged(later)]);
        let to = g.edge(AUDIO, AT + LEN / 2);
        g.move_to(egui::pos2(to.x, p.y));
        g.button(egui::pos2(to.x, p.y), false, later);
        g.pass(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        g.idle();
        let c = g.clip(AUDIO);
        assert_eq!((g.span(AUDIO), c.stretch.is_identity()), ((AT, AT + LEN / 2), !at_press.alt), "{at_press:?}");
        g.set(AUDIO, was);
    }
    // Without Alt the point on a curve's edge moves, as before.
    let (clip, curve) = (g.clip(AUTO), g.curve());
    g.drag(AUTO, END, AT + LEN / 2, Modifiers::NONE);
    assert_eq!(g.clip(AUTO), clip);
    assert_ne!(g.curve(), curve, "the point moved");
}

#[test]
fn v3710_snap_off_follows_the_pointer_and_the_least_length_is_one_step() {
    let mut g = grid("v3710-snap");
    let unit = g.0.app.snap_unit() as u64;
    g.drag(AUDIO, END, AT - LEN, Modifiers::ALT);
    assert_eq!(g.span(AUDIO), (AT, AT + unit));
    g.undo(false);
    g.drag(AUDIO, AT, END + LEN, Modifiers::ALT);
    assert_eq!(g.span(AUDIO), (END - unit, END));
    g.undo(false);
    g.0.app.snap_on = false;
    let px = (SR as f32 / g.0.app.px_per_sec) as u64 + 1;
    for (from, to) in [(END, END + 7_001), (AT, AT + 7_001)] {
        g.drag(AUDIO, from, to, Modifiers::ALT);
        let (a, b) = g.span(AUDIO);
        let (moved, fixed, other) = if from == END { (b, a, AT) } else { (a, b, END) };
        assert!(moved.abs_diff(to) <= px && fixed == other, "{from} to {to}: {a}..{b}");
        g.undo(false);
        assert_eq!(g.span(AUDIO), (AT, END));
    }
}

#[test]
fn v3710_the_edge_shows_a_stretch_cursor_and_the_clip_all_of_its_content() {
    let mut g = grid("v3710-paint");
    let p = g.edge(AUDIO, END);
    for (mods, want) in [(Modifiers::NONE, CursorIcon::ResizeHorizontal), (Modifiers::ALT, CursorIcon::ResizeColumn)] {
        g.pass(vec![Event::ModifiersChanged(mods), moved(p)]);
        assert_eq!(g.pass(vec![]).1, want, "{mods:?}");
    }
    // Halved, and doubled.
    for to in [AT + LEN / 2, END + LEN] {
        for id in [MIDI, AUTO] {
            g.drag(id, END, to, Modifiers::ALT);
        }
        g.0.app.sel_clips.clear();
        g.pass(vec![moved(egui::pos2(700.0, 20.0))]);
        g.idle();
        let shapes = g.pass(vec![]).0;
        let body = g.area(MIDI, AT, to);
        let note = shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.fill == COL_CLIP_NOTES && body.contains(r.rect.center()) => Some(r.rect),
            _ => None,
        });
        // The note lasts 400 of the pattern's 480 ticks.
        let want = body.min.x + body.width() * 400.0 / 480.0;
        let note = note.expect("the note is painted");
        assert!((note.max.x - want).abs() < 1.0 && (note.min.x - body.min.x).abs() < 1.0, "{to}: {note:?}, not to {want}");
        // The curve falls from its first point to its last.
        let body = g.area(AUTO, AT, to);
        let last = shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::LineSegment { points, stroke } if stroke.color == COL_AUTO_CURVE => Some(points[1]),
            _ => None,
        });
        let last = last.max_by(|a, b| a.x.total_cmp(&b.x)).expect("the curve is painted");
        let corner = egui::pos2(body.max.x, body.max.y - 1.5);
        assert!(last.distance(corner) < 1.5, "{to}: the curve ends at {last:?}, not {corner:?}");
        for _ in 0..2 {
            g.undo(false);
        }
    }
}

#[test]
fn v3710_trimming_a_stretched_clip_counts_its_source_in_stretched_time() {
    let mut g = grid("v3710-trim");
    for id in [AUDIO, MIDI] {
        // Twice as long: 48 000..96 000.
        let whole = g.clip(id).stretch_right_to(AT + 2 * LEN, LEN);
        g.set(id, whole);
        g.drag(id, AT, END, Modifiers::NONE);
        let c = g.clip(id);
        assert_eq!((g.span(id), c.cut, c.stretch), ((END, AT + 2 * LEN), LEN / 2, whole.stretch), "{id:?} left");
        g.drag(id, END, AT + LEN / 2, Modifiers::NONE);
        assert_eq!((g.span(id), g.clip(id).cut), ((AT + LEN / 2, AT + 2 * LEN), LEN / 4), "{id:?} half revealed");
        g.drag(id, AT + LEN / 2, AT, Modifiers::NONE);
        assert_eq!(g.clip(id), whole, "{id:?} revealed again");
        g.drag(id, AT + 2 * LEN, END, Modifiers::NONE);
        assert_eq!(g.clip(id), Clip { play_len: Some(LEN), ..whole }, "{id:?} right");
    }
    // A ratio that does not divide the trim: the right edge stays, and the
    // curve is not taken for a repeating one when it is made longer.
    let end0 = AT + 2 * LEN - 5;
    let odd = g.clip(AUTO).stretch_right_to(end0, LEN);
    g.set(AUTO, odd);
    let r = ClipResize { t: 0, lane: 1, c: 0, edge: 0, pos0: AT, cut0: 0, end0, pre_pad0: 0, stretch0: None };
    for step in 1..200 {
        g.0.app.arr.tracks[0].lanes[1].clips[0] = odd;
        g.0.app.apply_clip_edge(r, AT + 101 * step, 1);
        let (pos, end) = g.span(AUTO);
        assert_eq!((pos, end), (AT + 101 * step, end0));
        let r = ClipResize { edge: 1, pos0: pos, cut0: g.clip(AUTO).cut, ..r };
        g.0.app.apply_clip_edge(r, end0 + LEN, 1);
        let (longer, _) = g.0.app.longer_curve(r).unwrap_or_else(|| panic!("step {step} counts as a repeat"));
        assert!(longer.len_samples > LEN as i64);
    }
}

#[test]
fn v3710_dragging_back_to_the_start_changes_nothing_and_the_grid_is_exact() {
    let mut g = grid("v3710-back");
    for id in [AUDIO, MIDI, AUTO] {
        // Trimmed and faded, so a rounded way back would show.
        let was = Clip { cut: 1_001, play_len: Some(LEN - 2_003), fade_in: 701, fade_out: 333, ..g.clip(id) };
        g.set(id, was);
        g.0.app.snap_on = false;
        let (start, end) = g.span(id);
        let p = g.pull(id, end, end + 7_001, Modifiers::ALT);
        assert_ne!(g.clip(id), was, "{id:?} moved");
        let r = g.0.app.clip_resize.expect("held");
        g.0.app.apply_clip_edge(r, start + 777, 1);
        g.0.app.apply_clip_edge(r, end, 1);
        g.button(egui::pos2(p.x, 2_000.0), false, Modifiers::ALT);
        g.idle();
        assert_eq!((g.clip(id), g.0.app.hist.undo_len()), (was, 0), "{id:?}");
        g.0.app.snap_on = true;
    }
    // 130 bpm: a sixteenth is 5538.46 samples, so whole-sample steps drift.
    g.set(AUDIO, Clip::new(0, AT));
    g.0.app.metro_bpm = "130".into();
    g.idle();
    let unit = g.0.app.snap_unit();
    assert!(unit.fract() > 0.1, "{unit}");
    // The line a moved clip lands on, 13 samples past the drifted one.
    let line = g.0.app.snap_to((30.0 * unit).round() as u64);
    assert!(line > 30 * unit as u64 + 10, "{line}");
    g.drag(AUDIO, END, line, Modifiers::ALT);
    assert_eq!(g.span(AUDIO), (AT, line));
}

#[test]
fn v3710_the_original_marker_sits_where_the_stretched_source_starts() {
    let mut g = grid("v3710-marker");
    // Twice as long, its first half trimmed off: the source starts at `AT`.
    let whole = g.clip(AUDIO).stretch_right_to(AT + 2 * LEN, LEN);
    for (clip, want) in [(Clip { pos: END, cut: LEN / 2, ..whole }, Some(AT)), (Clip { play_len: Some(2 * LEN), ..whole }, None)] {
        g.set(AUDIO, clip);
        g.0.app.select_one(AUDIO);
        g.idle();
        let shapes = g.pass(vec![]).0;
        let mut xs: Vec<f32> = shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::LineSegment { points, stroke } if stroke.color == COL_ORIG_LEN => Some(points[0].x),
            _ => None,
        }).collect();
        xs.sort_by(f32::total_cmp);
        let x = want.map(|at| g.area(AUDIO, at, at).min.x);
        assert_eq!(xs.first().map(|a| a.round()), x.map(|a| a.round()), "{clip:?}: {xs:?}");
    }
}

/// A curve that plays twice still plays twice, over the new length: the curve
/// itself gets no longer.
#[test]
fn v3710_stretching_a_repeating_curve_keeps_the_repeats() {
    let mut g = grid("v3710-repeat");
    let twice = Clip { play_len: Some(2 * LEN), ..g.clip(AUTO) };
    g.set(AUTO, twice);
    let curve = g.curve();
    g.drag(AUTO, AT + 2 * LEN, AT + 6 * LEN, Modifiers::ALT);
    let c = g.clip(AUTO);
    assert_eq!((c.play_len, c.stretch), (Some(6 * LEN), Stretch::from((3, 1))), "{}", g.0.app.status);
    assert_eq!(g.curve(), curve);
}

#[test]
fn v3710_merging_midi_clips_keeps_the_stretched_times() {
    use crate::midipat::{Cc, Note};
    let mut g = grid("v3710-merge");
    let mut pat = Pattern::new(120);
    pat.len_ticks = 960;
    for (start, len) in [(0, 240), (240, 240), (720, 120)] {
        pat.notes.push(Note { ch: 0, note: 60, vel: 100, press: 0, start, len, bend: None });
    }
    pat.ccs.push(Cc { ch: 0, num: 1, val: 9, at: 360 });
    g.0.app.assets[1].pattern = Some(Arc::new(pat));
    let alen = g.0.app.asset_len(1);
    assert_eq!(alen, 2 * LEN);
    // Twice as long, without its first 240 ticks; then the pattern as it is.
    let cut = Clip { cut: LEN / 2, ..Clip::new(1, 0) };
    let clips = &mut g.0.app.arr.tracks[1].lanes[0].clips;
    *clips = vec![cut.stretch_right_to(3 * LEN, alen), Clip::new(1, 4 * LEN)];
    g.0.app.sel_clips = vec![(1, 0, 0), (1, 0, 1)];
    g.0.app.merge_selection();
    let out = g.0.app.assets.last().unwrap().pattern.clone().expect("a MIDI merge");
    let notes: Vec<_> = out.notes.iter().map(|n| (n.start, n.len)).collect();
    assert_eq!(notes, [(0, 480), (960, 240), (1920, 240), (2160, 240), (2640, 120)], "{}", g.0.app.status);
    assert_eq!(out.ccs.iter().map(|e| e.at).collect::<Vec<_>>(), [240, 2280]);
}
