//! v2270 (card t_557e2632): which parameter changes inside a plugin's own
//! window are the USER's, grouped into gestures for the undo history.
//!
//! A parameter of a hosted plugin also moves by automation, MIDI, a preset
//! load, or on its own (meters, LFO readouts). The three formats let a plugin
//! say "the user took hold of this knob": VST3 `beginEdit`/`performEdit`/
//! `endEdit`, VST2 `audioMasterBeginEdit`/`Automate`/`EndEdit`, CLAP gesture
//! events. Once a plugin has said so, nothing else it does is an edit. One that
//! never does is judged by the mouse: a parameter that moves while a button
//! pressed in its window is down was moved by the user.
//!
//! OS-neutral: the twins supply the mouse and the plugin's values.

use crate::vsthost::VstParams;
use crossbeam_queue::ArrayQueue;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Wheel notches on one knob this close together are one gesture (the rule
/// slooper's own sliders have).
pub(crate) const NOTCH_REST: Duration = Duration::from_millis(400);
/// After a host write the plugin may still answer with its older value.
const SETTLE: Duration = Duration::from_millis(250);
/// A host write the audio thread has not fetched by now: it is not running.
const UNFETCHED: Duration = Duration::from_millis(250);
/// How long a parameter counts as self-moving after it did.
const RESTLESS: Duration = Duration::from_secs(3);
/// A `begin` without its `end`, with the mouse up and nothing moving.
const FORGOTTEN: Duration = Duration::from_secs(2);
const LOOK: Duration = Duration::from_millis(20);
const PULL: Duration = Duration::from_millis(500);
const PULL_BUSY: Duration = Duration::from_millis(50);
/// More unannounced parameters than this in one go is a preset, not a knob.
const MAX_LOOSE: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Report {
    Begin(u32),
    Value(u32, f64),
    End(u32),
}

/// What a plugin tells its host about edits. Filled from any thread, the audio
/// thread included (no lock, no allocation); emptied by the editor pump.
pub(crate) struct Reports {
    /// Only an open window makes edits.
    listening: AtomicBool,
    /// The plugin has announced an edit with `Begin` before.
    announces: AtomicBool,
    queue: ArrayQueue<Report>,
}

impl Default for Reports {
    fn default() -> Self {
        Self { listening: AtomicBool::new(false), announces: AtomicBool::new(false), queue: ArrayQueue::new(1024) }
    }
}

impl Reports {
    pub(crate) fn push(&self, r: Report) {
        if self.listening.load(Ordering::Relaxed) {
            let _ = self.queue.push(r);
        }
    }

    pub(crate) fn pop(&self) -> Option<Report> {
        self.queue.pop()
    }

    /// [`Self::pop`] for VST2 with `n` parameters. The value sent along cannot
    /// be trusted: DPF plugins (Dragonfly) send 70 for 0.7. `read` asks the
    /// plugin instead.
    pub(crate) fn pop_vst2(&self, n: usize, read: impl Fn(usize) -> f32) -> Option<Report> {
        loop {
            return Some(match self.pop()? {
                Report::Value(k, _) if k as usize >= n => continue,
                Report::Value(k, _) => Report::Value(k, read(k as usize) as f64),
                other => other,
            });
        }
    }
}

/// One finished edit: `(cell, value before, value after)` per parameter.
#[derive(Clone, Debug)]
pub(crate) struct Gesture {
    pub(crate) changes: Vec<(usize, f32, f32)>,
    pub(crate) preset: Option<(crate::vsthost::presets::Revision, crate::vsthost::presets::Revision)>,
    /// Made without a mouse button (wheel, key): the next one may join it.
    notch: bool,
    pub(crate) at: Instant,
}

impl Gesture {
    pub(crate) fn new(changes: Vec<(usize, f32, f32)>, notch: bool, at: Instant) -> Self {
        Self { changes, notch, at, preset: None }
    }

    /// Can no later notch join it any more?
    pub(crate) fn settled(&self, now: Instant) -> bool {
        !self.notch || now.saturating_duration_since(self.at) >= NOTCH_REST
    }

    /// Take `next` in if it continues this run of the wheel.
    pub(crate) fn join(&mut self, next: &Gesture) -> bool {
        let same = self.changes.iter().map(|c| c.0).eq(next.changes.iter().map(|c| c.0));
        if !next.notch || !same || self.settled(next.at) {
            return false;
        }
        for (mine, theirs) in self.changes.iter_mut().zip(&next.changes) {
            mine.2 = theirs.2;
        }
        self.at = next.at;
        true
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Mouse {
    /// Left, middle or right button.
    pub(crate) down: bool,
    /// The pointer is over the plugin's window.
    pub(crate) over: bool,
}

struct Knob {
    cell: usize,
    old: f32,
    /// `None`: announced, but no value arrived yet.
    new: Option<f32>,
    /// Between `Begin` and `End`.
    open: bool,
    /// Never announced.
    loose: bool,
    /// `new` is the plugin's own report, or the pump has read them all.
    told: bool,
}

/// One per open plugin window, on its pump thread.
pub(crate) struct KnobWatch {
    cells: Arc<VstParams>,
    /// Write reported values into the cells (VST3 has its own route).
    adopts: bool,
    generation: u64,
    /// The cells as this pump left them: a difference is a host write.
    seen: Vec<f32>,
    /// The plugin's last answer per cell (NaN: not asked yet).
    answer: Vec<f32>,
    host_at: Vec<Option<Instant>>,
    /// When a cell last moved without the user, and its value before that.
    self_at: Vec<Option<Instant>>,
    before: Vec<f32>,
    /// Cells that keep moving by themselves (meters, LFOs).
    restless_at: Vec<Option<Instant>>,
    /// Host writes the plugin may not have received.
    waiting: BTreeSet<usize>,
    knobs: Vec<Knob>,
    /// The gesture began with a button down and lasts until it is up.
    pressed: bool,
    mouse: Mouse,
    /// The button now down was pressed inside this window.
    here: bool,
    /// Cells still to be read after that button came up.
    sweep: usize,
    // Cell values before the plugin gets a chance to overwrite them.
    press_values: Option<Vec<f32>>,
    moved_at: Instant,
    looked_at: Option<Instant>,
    pulled_at: Instant,
}

impl KnobWatch {
    pub(crate) fn new(cells: Arc<VstParams>, adopts: bool) -> Self {
        let r = cells.reports();
        while r.pop().is_some() {}
        r.listening.store(true, Ordering::Relaxed);
        cells.presets.editor_open();
        let n = cells.len();
        let now = Instant::now();
        Self {
            generation: cells.generation(),
            seen: cells.values(),
            answer: vec![f32::NAN; n],
            host_at: vec![None; n],
            self_at: vec![None; n],
            before: cells.values(),
            restless_at: vec![None; n],
            waiting: (0..n).filter(|&k| cells.pending(k).is_some()).collect(),
            knobs: Vec::new(),
            pressed: false,
            mouse: Mouse::default(),
            here: false,
            sweep: 0,
            press_values: None,
            moved_at: now,
            looked_at: None,
            pulled_at: now,
            cells,
            adopts,
        }
    }

    fn announces(&self) -> bool {
        self.cells.reports().announces.load(Ordering::Relaxed)
    }

    fn since(at: Option<Instant>, now: Instant, within: Duration) -> bool {
        at.is_some_and(|t| now.saturating_duration_since(t) < within)
    }

    /// One pump step. `next` yields the plugin's reports with CELL numbers and
    /// normalized values, `read` its current value of a cell.
    pub(crate) fn step(
        &mut self,
        now: Instant,
        mut next: impl FnMut() -> Option<Report>,
        mouse: impl Fn() -> Mouse,
        mut read: impl FnMut(usize) -> Option<f32>,
    ) {
        self.find_host_writes(now);
        while let Some(r) = next() {
            self.report(now, r, &mouse);
        }
        if !Self::since(self.looked_at, now, LOOK) {
            self.look(now, &mouse);
        }
        if self.knobs.is_empty() && self.press_values.is_none()
            || self.mouse.down && (self.pressed || self.here) || self.sweep > 0 {
            return;
        }
        if self.knobs.iter().any(|k| k.open) && Self::since(Some(self.moved_at), now, FORGOTTEN) {
            return;
        }
        for i in 0..self.knobs.len() {
            let k = self.knobs[i].cell;
            if self.knobs[i].told {
                continue;
            }
            let Some(v) = read(k).filter(|v| v.is_finite()) else { continue };
            // v2380: the cell follows now, not at the next pull. An undo
            // before that would find the old value there and send nothing.
            if self.adopts {
                self.saw(now, k, v);
            }
            self.knobs[i].new = Some(v);
        }
        self.finish(now);
    }

    /// v2380: send on the edit keys pressed in `window`, once the user's edits
    /// from before them are in the history.
    pub(crate) fn send_keys(&self, window: u64) {
        let held = !self.announces() && self.mouse.down && self.here;
        let busy = held || !self.knobs.is_empty() || self.sweep > 0;
        super::edit_keys::deliver(window, |age| busy && age < FORGOTTEN * 2);
    }

    fn find_host_writes(&mut self, now: Instant) {
        let generation = self.cells.generation();
        if generation == self.generation {
            return;
        }
        self.generation = generation;
        for k in 0..self.seen.len() {
            let v = self.cells.get(k);
            if v.to_bits() != self.seen[k].to_bits() {
                self.seen[k] = v;
                self.host_at[k] = Some(now);
                self.waiting.insert(k);
            }
        }
    }

    fn look(&mut self, now: Instant, mouse: &impl Fn() -> Mouse) {
        let was = std::mem::replace(&mut self.mouse, mouse());
        self.looked_at = Some(now);
        if self.mouse.down && !was.down {
            self.here = self.mouse.over;
            if self.here { self.press_values = Some(self.seen.clone()); }
        } else if !self.mouse.down && was.down && std::mem::take(&mut self.here) && !self.announces() {
            self.sweep = self.seen.len();
        }
    }

    fn report(&mut self, now: Instant, r: Report, mouse: &impl Fn() -> Mouse) {
        let (Report::Begin(id) | Report::Value(id, _) | Report::End(id)) = r;
        let k = id as usize;
        if k >= self.seen.len() {
            return;
        }
        match r {
            Report::Begin(_) => {
                self.cells.reports().announces.store(true, Ordering::Relaxed);
                self.sweep = 0;
                // Whatever moved before the plugin spoke belongs to this knob.
                self.knobs.retain(|o| !o.loose || o.cell == k);
                if !self.cells.is_knob(k) {
                    return;
                }
                let first = self.knobs.is_empty();
                self.look(now, mouse);
                self.pressed = self.mouse.down || self.pressed && !first;
                self.moved_at = now;
                // A CLAP report waits for the next audio block; the value may
                // have been read before it arrived.
                let old = if Self::since(self.self_at[k], now, SETTLE) { self.before[k] } else { self.seen[k] };
                match self.knobs.iter_mut().find(|o| o.cell == k) {
                    Some(o) => (o.open, o.loose) = (true, false),
                    None => self.knobs.push(Knob { cell: k, old, new: None, open: true, loose: false, told: false }),
                }
            }
            Report::Value(_, v) if v.is_finite() => {
                let v = v.clamp(0.0, 1.0) as f32;
                // It may answer a host write made since this step began.
                self.find_host_writes(now);
                if !self.knobs.iter().any(|o| o.cell == k) {
                    if self.announces() || !self.cells.is_knob(k) || Self::since(self.host_at[k], now, SETTLE) {
                        return;
                    }
                    // A value reported with the pointer elsewhere is the
                    // plugin's own (LFO, meter), and so are the next ones.
                    self.look(now, mouse);
                    let own = !self.mouse.over && !self.here;
                    if own || Self::since(self.restless_at[k], now, RESTLESS) {
                        self.restless_at[k] = Some(now);
                        return;
                    }
                    self.loosen(k, self.seen[k]);
                }
                if let Some(o) = self.knobs.iter_mut().find(|o| o.cell == k) {
                    (o.new, o.told) = (Some(v), true);
                }
                self.moved_at = now;
                if self.adopts {
                    self.adopt(k, v);
                }
            }
            Report::Value(..) => {}
            Report::End(_) => {
                for o in self.knobs.iter_mut().filter(|o| o.cell == k) {
                    o.open = false;
                }
            }
        }
    }

    fn loosen(&mut self, cell: usize, old: f32) {
        if self.knobs.is_empty() {
            self.pressed = self.mouse.down;
        }
        self.knobs.push(Knob { cell, old, new: None, open: false, loose: true, told: true });
    }

    fn adopt(&mut self, k: usize, v: f32) {
        self.cells.adopt(k, v);
        self.wrote(k);
    }

    /// The pump itself wrote cell `k`.
    pub(crate) fn wrote(&mut self, k: usize) {
        self.seen[k] = self.cells.get(k);
        self.waiting.remove(&k);
    }

    /// The plugin's value of cell `k`, read by the pump.
    pub(crate) fn saw(&mut self, now: Instant, k: usize, v: f32) {
        if k >= self.seen.len() || !v.is_finite() {
            return;
        }
        self.find_host_writes(now);
        let v = v.clamp(0.0, 1.0);
        let was = std::mem::replace(&mut self.answer[k], v);
        // A host write is newer than the answer, unless the plugin moved since.
        if Self::since(self.host_at[k], now, SETTLE) || self.cells.pending(k).is_some() && (was.is_nan() || was == v) {
            return;
        }
        let old = self.seen[k];
        if v != old {
            self.adopt(k, v);
            // The same answer as last time is only a host value it rounded.
            if v != was {
                self.moved(now, k, old);
            }
        }
    }

    /// Cell `k` was `old` and now holds what the plugin changed it to without
    /// a report.
    pub(crate) fn moved(&mut self, now: Instant, k: usize, old: f32) {
        let v = self.seen[k];
        if let Some(o) = self.knobs.iter_mut().find(|o| o.cell == k) {
            o.new = Some(v);
            self.moved_at = now;
        } else if self.announces() || !self.cells.is_knob(k) || !self.here && self.sweep == 0 {
            if Self::since(self.self_at[k], now, RESTLESS) {
                self.restless_at[k] = Some(now);
            }
            self.self_at[k] = Some(now);
            self.before[k] = old;
        } else if Self::since(self.restless_at[k], now, RESTLESS) {
            self.restless_at[k] = Some(now);
        } else if (v - old).abs() > 1.0 / 8192.0 && !Self::since(self.host_at[k], now, SETTLE) {
            self.loosen(k, old);
            self.knobs.last_mut().unwrap().new = Some(v);
            self.moved_at = now;
        }
    }

    /// Is it time to read the plugin's values again?
    pub(crate) fn pull_due(&mut self, now: Instant) -> bool {
        let busy = !self.announces() && (self.here || self.sweep > 0);
        let due = now.saturating_duration_since(self.pulled_at) >= if busy { PULL_BUSY } else { PULL };
        if due {
            self.pulled_at = now;
        }
        due
    }

    /// `n` more cells have been read.
    pub(crate) fn pulled(&mut self, n: usize) {
        self.sweep = self.sweep.saturating_sub(n);
    }

    /// Hand over host writes the audio thread is not fetching (muted slot, no
    /// audio), so the window shows them.
    /// `send` answers false when it could not.
    pub(crate) fn deliver(&mut self, now: Instant, mut send: impl FnMut(usize, f32) -> bool) {
        let Self { waiting, cells, host_at, .. } = self;
        waiting.retain(|&k| match cells.pending(k) {
            None => false,
            Some(_) if Self::since(host_at[k], now, UNFETCHED) => true,
            Some(v) => {
                let sent = send(k, v);
                if sent {
                    cells.mark_sent(k, v);
                }
                !sent
            }
        });
    }

    fn finish(&mut self, now: Instant) {
        let knobs = std::mem::take(&mut self.knobs);
        if let Some(before) = self.press_values.take() {
            let announced = matches!(knobs.as_slice(), [one] if !one.loose);
            if let Some(pair) = self.cells.presets.editor_change(&before, knobs.len(), announced) {
                let mut g = Gesture::new(Vec::new(), false, now);
                g.preset = Some(pair);
                self.cells.file_gesture(g);
                crate::wake::ping();
                return;
            }
        }
        if knobs.iter().filter(|k| k.loose).count() > MAX_LOOSE {
            return;
        }
        let changes: Vec<_> = knobs
            .iter()
            .filter_map(|k| Some((k.cell, k.old, k.new?)))
            .filter(|(_, old, new)| (new - old).abs() > 1e-6)
            .collect();
        if !changes.is_empty() {
            self.cells.file_gesture(Gesture::new(changes, !self.pressed, now));
            crate::wake::ping();
        }
    }
}

impl Drop for KnobWatch {
    /// The window closed: what the user had in hand still counts.
    fn drop(&mut self) {
        self.finish(Instant::now());
        self.cells.reports().listening.store(false, Ordering::Relaxed);
    }
}

#[cfg(test)]
#[path = "v2270_knob_tests.rs"]
mod tests;
