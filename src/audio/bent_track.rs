// v2380 (card t_7669e487): the MIDI clips one hosted instrument plays, split into
// what the plugin itself is sent and the notes that are bent as audio
// (docs/PITCH-BEND-DESIGN.md, step 5). Exports use it; playback and preview still
// send a curve as a wheel (steps 6 and 7).

use std::collections::HashSet;
use std::sync::Arc;

use super::bent_note::{BentNote, Shifter};
use super::export_curves::{drive_plugin, ParamCurve};
use super::{midi3_raw, stage_midi_events, MidiEv};
use crate::arrange::Clip;
use crate::midipat::{bake_seg, bend_to_st, Note, NoteBend, Pattern};
use crate::tempo::TickCtx;
use crate::vsthost::{HostTransport, StageEntry};

/// A note as (clip, note) index.
pub(super) type NoteAt = (usize, usize);

/// One track's clips. Controllers and glides carry over from clip to clip, as
/// they do on the plugin.
pub(super) struct BentTrack<'a> {
    clips: &'a [(&'a Pattern, Clip)],
    sr: u32,
    tc: TickCtx<'a>,
    /// Every controller message of every clip, by time.
    controls: Vec<MidiEv>,
    /// Per channel, see [`glide_line`].
    glides: [Vec<(u64, f32)>; 16],
    /// v2540: the automation of the instrument's parameters.
    pub curves: &'a [ParamCurve<'a>],
}

impl<'a> BentTrack<'a> {
    pub fn new(clips: &'a [(&'a Pattern, Clip)], sr: u32, tc: TickCtx<'a>) -> Self {
        let mut controls = Vec::new();
        for (pat, cl) in clips {
            stage_midi_events(&unbent(pat, |_| false), cl, sr, tc, &mut controls);
        }
        // A stable sort: messages on one sample keep their order, which a
        // recorded RPN sequence depends on.
        controls.sort_by_key(|e| (e.0, e.1));
        let glides = std::array::from_fn(|ch| glide_line(clips, &controls, ch as u8, sr, tc));
        BentTrack { clips, sr, tc, controls, glides, curves: &[] }
    }

    /// Note-on and note-off. `None` when the clip does not play the note.
    fn ends(&self, (c, n): NoteAt) -> Option<(MidiEv, MidiEv)> {
        let (pat, cl) = &self.clips[c];
        let solo = Pattern {
            len_ticks: pat.len_ticks,
            notes: vec![Note { bend: None, ..*pat.notes.get(n)? }],
            ..Pattern::new(pat.bpm)
        };
        let mut ev = Vec::new();
        stage_midi_events(&solo, cl, self.sr, self.tc, &mut ev);
        Some((*ev.iter().find(|e| e.1 == 3)?, *ev.iter().find(|e| e.1 == 0)?))
    }

    fn drawn(&self, (c, n): NoteAt) -> Option<&NoteBend> {
        let pat = self.clips[c].0;
        pat.note_bends.get(pat.notes[n].bend? as usize).filter(|nb| nb.active())
    }

    /// The notes whose pitch a curve or a glide changes, by start time.
    pub fn bent(&self) -> Vec<NoteAt> {
        let mut found = Vec::new();
        for (c, (pat, _)) in self.clips.iter().enumerate() {
            for (n, note) in pat.notes.iter().enumerate() {
                let line = &self.glides[note.ch as usize & 15];
                let drawn = self.drawn((c, n)).map(|nb| nb.max_cents_abs() > 0.0);
                if !drawn.unwrap_or(!line.is_empty()) {
                    continue;
                }
                let Some((on, off)) = self.ends((c, n)) else { continue };
                let last = off.0 - 1;
                let glides = || {
                    let from = line.partition_point(|k| k.0 < on.0);
                    line_at(line, on.0) != 0.0
                        || line_at(line, last) != 0.0
                        || line[from..].iter().take_while(|k| k.0 <= last).any(|k| k.1 != 0.0)
                };
                if drawn.is_some() || glides() {
                    found.push((on.0, (c, n)));
                }
            }
        }
        found.sort_unstable();
        found.into_iter().map(|f| f.1).collect()
    }

    /// What the plugin itself is sent: every controller, and the notes that are
    /// not in `bent`. No curve and no glide.
    pub fn plain(&self, bent: &[NoteAt]) -> Vec<MidiEv> {
        let bent: HashSet<&NoteAt> = bent.iter().collect();
        let mut ev = Vec::new();
        for (c, (pat, cl)) in self.clips.iter().enumerate() {
            stage_midi_events(&unbent(pat, |n| !bent.contains(&(c, n))), cl, self.sr, self.tc, &mut ev);
        }
        ev
    }

    /// Work out one note for rendering. `None` when its clip does not play it.
    /// Reads the current tuning.
    pub fn note(&self, at: NoteAt) -> Option<BentNote> {
        let (on, off) = self.ends(at)?;
        let len = (off.0 - on.0) as usize;
        let (edo, root) = crate::tune::get();
        let (key, residual) = crate::tune::residual(edo, root, on.3);
        let tuning = residual + crate::tune::ref_offset_st() as f32;
        let bend = match self.drawn(at) {
            Some(nb) => (0..=len)
                .map(|i| tuning + nb.cents_at((i as f64 / len as f64) as f32) * 0.01)
                .collect(),
            // The release holds the value just before the note-off: a glide that
            // starts there belongs to the next note.
            None => {
                let line = &self.glides[on.2 as usize & 15];
                (0..=len).map(|i| tuning + line_at(line, on.0 + i.min(len - 1) as u64)).collect()
            }
        };

        // Aftertouch of other keys is not this note's.
        let own = |e: &&MidiEv| e.1 != 4 || (e.2, e.3) == (on.2, on.3);
        let mut staged: Vec<MidiEv> = self.controls.iter().filter(own).copied().collect();
        staged.extend([on, off]);
        staged.sort_by_key(|e| (e.0, e.1));
        let (mut before, mut events) = (Vec::new(), Vec::new());
        for (at, kind, ch, d1, d2) in staged {
            let d1 = if matches!(kind, 0 | 3 | 4) { key } else { d1 };
            let msg = midi3_raw(kind, ch, d1, d2);
            match at.checked_sub(on.0) {
                Some(at) => events.push((at as usize, msg)),
                None => before.push(msg),
            }
        }
        Some(BentNote { on: on.0, sr: self.sr, key, bend, before, events })
    }

    /// Render the notes in `bent` and add them to `out`, which starts at timeline
    /// sample `from`. `open` opens a private copy of the instrument, `pick` keeps
    /// the shifter chosen for its patch, `tp` is the transport at a timeline
    /// sample. Returns the notes it could not render.
    ///
    /// Takes seconds: never call it on the UI or audio thread.
    pub fn render(
        &self,
        bent: &[NoteAt],
        open: &dyn Fn() -> Option<Arc<dyn StageEntry>>,
        pick: &mut Option<Shifter>,
        tp: &dyn Fn(u64) -> HostTransport,
        from: u64,
        out: &mut [f32],
    ) -> Vec<NoteAt> {
        // Each copy, with the time of the last controller message or first curve
        // value it has heard. A note first sends every message from before its
        // start again, so an earlier one cannot leak into it. A later one can:
        // that needs another copy.
        let mut copies: Vec<(Arc<dyn StageEntry>, u64)> = Vec::new();
        for (i, at) in bent.iter().enumerate() {
            let Some(note) = self.note(*at) else { continue };
            let Some(start) = note.on.checked_sub(from).filter(|s| *s < out.len() as u64) else { continue };
            let mut play = || {
                let k = match copies.iter().position(|c| c.1 <= note.on) {
                    Some(k) => k,
                    None => {
                        // Plugins can be large: give up the copy that would be
                        // of use last.
                        if copies.len() == 8 {
                            let last = (0..8).max_by_key(|k| copies[*k].1)?;
                            copies.swap_remove(last);
                        }
                        copies.push((open()?, 0));
                        copies.len() - 1
                    }
                };
                let (copy, heard) = &mut copies[k];
                let tp = tp(note.on);
                drive_plugin(self.curves, note.on, &**copy);
                if pick.is_none() {
                    *pick = Some(Shifter::pick(&**copy, self.sr, &tp)?);
                }
                let (audio, until) = note.render_until(&**copy, &tp, (*pick)?, self.curves)?;
                *heard = until.max(*heard);
                Some(audio)
            };
            let Some(audio) = play() else {
                return bent[i..].to_vec();
            };
            out[start as usize..].iter_mut().zip(audio).for_each(|(o, x)| *o += x);
        }
        Vec::new()
    }
}

/// `pat` with the notes that `keep` picks and without anything slooper bends. A
/// recorded wheel stays.
fn unbent(pat: &Pattern, keep: impl Fn(usize) -> bool) -> Pattern {
    let kept = pat.notes.iter().enumerate().filter(|n| keep(n.0));
    Pattern {
        len_ticks: pat.len_ticks,
        notes: kept.map(|(_, n)| Note { bend: None, ..*n }).collect(),
        ccs: pat.ccs.clone(),
        press: pat.press.clone(),
        bends: pat.bends.clone(),
        polys: pat.polys.clone(),
        ..Pattern::new(pat.bpm)
    }
}

/// The glides on channel `ch` as one line of (timeline sample, semitones). A
/// glide's last value holds until the next one starts, or until a recorded wheel
/// message takes over.
fn glide_line(clips: &[(&Pattern, Clip)], controls: &[MidiEv], ch: u8, sr: u32, tc: TickCtx) -> Vec<(u64, f32)> {
    let mut glides = Vec::new();
    for (pat, cl) in clips.iter().filter(|c| c.0.glide_ch == ch) {
        let span = cl.span(tc.alen(pat, cl, sr));
        for seg in &pat.bend_segs {
            let mut baked = Vec::new();
            bake_seg(seg, 8, &mut baked);
            // The same trim and place as staging: outside the clip nothing plays.
            let points: Vec<(u64, f32)> = baked
                .iter()
                .map(|b| (tc.at(pat, cl, b.at, sr), bend_to_st(b.val)))
                .filter(|p| p.0 >= cl.cut && p.0 - cl.cut < span)
                .map(|(s, st)| (cl.pos.saturating_sub(cl.cut) + s, st))
                .collect();
            if let Some(first) = points.first() {
                glides.push((first.0, seg.t0, points));
            }
        }
    }
    glides.sort_by_key(|g| (g.0, g.1));
    let mut wheel = controls.iter().filter(|e| (e.1, e.2) == (5, ch)).map(|e| e.0).peekable();
    let mut take_over = |line: &mut Vec<(u64, f32)>, until: u64| {
        while let Some(s) = wheel.next_if(|s| *s < until) {
            if let Some(&(_, st)) = line.last().filter(|k| k.0 < s && k.1 != 0.0) {
                line.extend([(s, st), (s, 0.0)]);
            }
        }
    };
    let mut line = Vec::new();
    for (s, _, points) in glides {
        take_over(&mut line, s);
        let held = line_at(&line, s);
        line.truncate(line.partition_point(|k| k.0 < s));
        line.push((s, held));
        line.extend(points);
    }
    take_over(&mut line, u64::MAX);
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
