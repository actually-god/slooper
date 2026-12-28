// v1930 (card t_410c0abd): one bent note, rendered offline without the plugin's
// pitch wheel (docs/PITCH-BEND-DESIGN.md, step 3). A private copy of the plugin
// plays the note alone and unbent, then the result is read back at a varying
// speed that follows the note's curve, like tape.
//
// Not connected to export, playback or preview yet (steps 5 to 7).

use std::sync::LazyLock;

use super::{midi3_raw, stage_midi_events, MidiEv};
use crate::arrange::Clip;
use crate::midipat::{bake_seg, bend_to_st, Note, Pattern};
use crate::tempo::TickCtx;
use crate::vsthost::{HostTransport, StageEntry, VST_BLOCK};

/// A release tail longer than this is faded out.
const TAIL_S: usize = 10;
/// Peak level that counts as silence (-100 dBFS).
const SILENCE: f32 = 1e-5;
/// Controller messages sent in one block ahead of the note, far below what the
/// plugin hosts can queue.
const BEFORE_PER_BLOCK: usize = 256;

/// One note of a pattern clip, worked out for rendering: when it plays, its
/// effective pitch curve, and the controller messages it needs.
///
/// Only the clip's own messages count: a pedal or glide that an earlier clip
/// left in force is not seen.
pub struct BentNote {
    /// Timeline sample of the note-on, where the rendered audio starts.
    pub on: u64,
    sr: u32,
    /// Pitch offset in semitones for every sample from note-on to note-off.
    /// The last one holds through the release.
    bend: Vec<f32>,
    /// Controller messages from before the note, in order.
    before: Vec<[u8; 3]>,
    /// The note and everything after its start: (samples after note-on, message).
    events: Vec<(usize, [u8; 3])>,
}

impl BentNote {
    /// Work out note `note` of `pat` as placed by `cl`. `None` when the clip
    /// does not play it. Reads the current tuning.
    pub fn new(pat: &Pattern, cl: &Clip, note: usize, sr: u32, tc: TickCtx) -> Option<Self> {
        let n = *pat.notes.get(note)?;
        // Stage the note through the export's own rules, in a pattern that has
        // neither the curves nor the glides: they can never become messages.
        let solo = Pattern {
            len_ticks: pat.len_ticks,
            notes: vec![Note { bend: None, ..n }],
            ccs: pat.ccs.clone(),
            press: pat.press.clone(),
            bends: pat.bends.clone(),
            polys: pat.polys.iter().copied().filter(|p| (p.ch, p.note) == (n.ch, n.note)).collect(),
            ..Pattern::new(pat.bpm)
        };
        let mut staged: Vec<MidiEv> = Vec::new();
        stage_midi_events(&solo, cl, sr, tc, &mut staged);
        let on = staged.iter().find(|e| e.1 == 3)?.0;
        let len = (staged.iter().find(|e| e.1 == 0)?.0 - on) as usize;

        let (edo, root) = crate::tune::get();
        let (key, residual) = crate::tune::residual(edo, root, n.note);
        let tuning = residual + crate::tune::ref_offset_st() as f32;
        let drawn = n.bend.and_then(|i| pat.note_bends.get(i as usize)).filter(|nb| nb.active());
        let bend = match drawn {
            Some(nb) => (0..=len)
                .map(|i| tuning + nb.cents_at((i as f64 / len as f64) as f32) * 0.01)
                .collect(),
            None => {
                let line = glide_line(pat, cl, n.ch, sr, tc);
                (0..=len).map(|i| tuning + line_at(&line, on + i as u64)).collect()
            }
        };

        // A stable sort: messages on one sample keep their order, which a
        // recorded RPN sequence depends on.
        staged.sort_by_key(|e| (e.0, e.1));
        let (mut before, mut events) = (Vec::new(), Vec::new());
        for (at, kind, ch, d1, d2) in staged {
            let d1 = if matches!(kind, 0 | 3 | 4) { key } else { d1 };
            let msg = midi3_raw(kind, ch, d1, d2);
            match at.checked_sub(on) {
                Some(at) => events.push((at as usize, msg)),
                None => before.push(msg),
            }
        }
        Some(BentNote { on, sr, bend, before, events })
    }

    /// Render the note on `copy`, a private copy of the instrument at this
    /// note's sample rate ([`super::spawn_synth_copy`]). The audio starts at
    /// [`BentNote::on`] with the plugin's latency removed, and ends when the
    /// release is silent. `tp` is the transport at `on`. `None` when the plugin
    /// has crashed.
    ///
    /// Takes milliseconds to seconds: never call it on the UI or audio thread.
    /// A copy can be used again, but it keeps controller values this note set
    /// (pedals and the wheel are reset).
    pub fn render(&self, copy: &dyn StageEntry, tp: &HostTransport) -> Option<Vec<f32>> {
        let sr = self.sr as usize;
        let len = self.bend.len() - 1;
        let end = len + TAIL_S * sr;
        // Where the tape is at each sample of output.
        let speed = |i: usize| (self.bend[i.min(len)] as f64 / 12.0).exp2();
        let mut pos = Vec::with_capacity(end + 1);
        let mut at = 0.0;
        for i in 0..=end {
            pos.push(at);
            at += speed(i);
        }

        // Release what still rings from the note before, set the controllers,
        // then wait for silence. That also gives them a second to settle.
        copy.all_notes_off();
        for msgs in self.before.chunks(BEFORE_PER_BLOCK) {
            let msgs: Vec<_> = msgs.iter().map(|m| (0, *m)).collect();
            copy.process_with_midi(&[0.0; VST_BLOCK], &mut [0.0; VST_BLOCK], &msgs);
        }
        play(copy, &[], 0, TAIL_S * sr, sr, &HostTransport { playing: false, ..*tp });

        // On the tape every message moves to where it will be read at its time.
        let events: Vec<_> = self
            .events
            .iter()
            .filter(|e| e.0 < end)
            .map(|&(i, msg)| (pos[i].round() as usize, msg))
            .collect();
        let tape = play(copy, &events, pos[len].ceil() as usize, pos[end].ceil() as usize, sr, tp);
        if copy.is_dead() {
            return None;
        }

        let mut out: Vec<f32> = pos[..end]
            .iter()
            .take_while(|p| **p < tape.len() as f64)
            .enumerate()
            .map(|(i, p)| read(&tape, *p, (1.0 / speed(i)).min(1.0)))
            .collect();
        if out.len() == end {
            let fade = sr / 200;
            for (i, x) in out.iter_mut().rev().take(fade).enumerate() {
                *x *= i as f32 / fade as f32;
            }
        }
        Some(out)
    }
}

/// The clip's glides as one line of (timeline sample, semitones) for notes on
/// channel `ch`. A glide's last value holds until the next one starts.
fn glide_line(pat: &Pattern, cl: &Clip, ch: u8, sr: u32, tc: TickCtx) -> Vec<(u64, f32)> {
    let mut line = Vec::new();
    if ch != pat.glide_ch {
        return line;
    }
    let span = cl.span(tc.alen(pat, cl, sr));
    let mut segs = pat.bend_segs.clone();
    segs.sort_by_key(|g| g.t0);
    for seg in &segs {
        let mut baked = Vec::new();
        bake_seg(seg, 8, &mut baked);
        let mut started = false;
        for b in baked {
            // The same trim as staging: outside the clip nothing is played.
            let s = tc.at(pat, cl, b.at, sr);
            if s < cl.cut || s - cl.cut >= span {
                continue;
            }
            let s = cl.pos.saturating_sub(cl.cut) + s;
            if !started {
                let held = line_at(&line, s);
                line.truncate(line.partition_point(|k| k.0 < s));
                line.push((s, held));
                started = true;
            }
            line.push((s, bend_to_st(b.val)));
        }
    }
    line
}

/// Value of a [`glide_line`] at sample `s`: 0 before it starts, held after.
fn line_at(line: &[(u64, f32)], s: u64) -> f32 {
    let i = line.partition_point(|k| k.0 <= s);
    match (i.checked_sub(1).map(|j| line[j]), line.get(i)) {
        (None, _) => 0.0,
        (Some(a), None) => a.1,
        (Some(a), Some(b)) => a.1 + (b.1 - a.1) * ((s - a.0) as f64 / (b.0 - a.0) as f64) as f32,
    }
}

/// Run `copy` over `events` (ascending) for at most `max` samples, latency
/// removed. Ends early once it has been silent for a second after `off`, and
/// then drops the silence.
fn play(
    copy: &dyn StageEntry,
    events: &[(usize, [u8; 3])],
    off: usize,
    max: usize,
    sr: usize,
    tp: &HostTransport,
) -> Vec<f32> {
    let lat = copy.latency_samples() as usize;
    let mut out: Vec<f32> = Vec::new();
    let (mut next, mut loud) = (0, lat);
    let mut due = Vec::new();
    while out.len() < max + lat {
        let at = out.len();
        let end = at + VST_BLOCK;
        out.resize(end, 0.0);
        due.clear();
        while let Some(&(s, msg)) = events.get(next).filter(|e| e.0 < end) {
            due.push((s - at, msg));
            next += 1;
        }
        copy.set_transport(&tp.at_rel(at as i64));
        copy.process_with_midi(&[0.0; VST_BLOCK], &mut out[at..], &due);
        if let Some(i) = out[at..].iter().rposition(|x| x.abs() >= SILENCE) {
            loud = loud.max(at + i + 1);
        }
        if end >= loud.max(off + lat) + sr {
            out.truncate(loud);
            break;
        }
    }
    out.truncate(max + lat);
    out.drain(..lat);
    out
}

/// Half width of the read filter, in samples at normal speed.
const TAPS: usize = 16;
/// Filter table steps per sample; reads interpolate between them.
const STEPS: usize = 512;

/// Hann-windowed sinc from its centre outwards.
static KERNEL: LazyLock<Vec<f32>> = LazyLock::new(|| {
    (0..=TAPS * STEPS + 1)
        .map(|i| {
            let x = std::f64::consts::PI * i as f64 / STEPS as f64;
            let sinc = if i == 0 { 1.0 } else { x.sin() / x };
            let window = 0.5 + 0.5 * (x / TAPS as f64).cos();
            if i < TAPS * STEPS { (sinc * window) as f32 } else { 0.0 }
        })
        .collect()
});

/// Read `x` between samples. `cut` below 1 lowers the filter's cutoff, which a
/// read faster than normal speed needs to avoid aliasing.
fn read(x: &[f32], pos: f64, cut: f64) -> f32 {
    let half = TAPS as f64 / cut;
    let from = (pos - half).ceil().max(0.0) as usize;
    let to = ((pos + half).floor() as usize).min(x.len() - 1);
    let kernel = &KERNEL[..];
    let scale = cut * STEPS as f64;
    let sum: f32 = x[from..=to]
        .iter()
        .zip(from..)
        .map(|(v, i)| {
            let t = (pos - i as f64).abs() * scale;
            let j = t as usize;
            v * (kernel[j] + (kernel[j + 1] - kernel[j]) * (t - j as f64) as f32)
        })
        .sum();
    sum * cut as f32
}
