//! v3380: keeps previews (piano roll, rack) apart from the arrangement. Where
//! the playhead is, and where it jumps to, must not change what they sound like.
//! Everything here runs on the audio thread: no locks, no allocation.

use super::*;

fn tracks(m: u128) -> impl Iterator<Item = usize> {
    (0..MAX_LOOPS).filter(move |t| m >> t & 1 != 0)
}

impl AudLeft {
    /// Drop whatever `other` holds too.
    fn remove(&mut self, other: &AudLeft) {
        self.notes.iter_mut().zip(other.notes).for_each(|(n, o)| *n &= !o);
        self.bend &= !other.bend;
        self.pressure &= !other.pressure;
        self.sustain &= !other.sustain;
        self.sostenuto &= !other.sostenuto;
    }
}

impl Proc {
    /// Does a preview voice, or the tail of one, need this block?
    pub(super) fn aud_sounding(&self) -> bool {
        !self.aud.is_empty()
            || self.aud_held.iter().any(|h| *h > 0)
            || self.aud_copies.iter().any(|c| c.held > 0 || c.sus || c.dc.pending())
            || self.aud_pv_held > 0
            || self.aud_pv_sus
            || !self.aud_pblock.is_empty()
            || self.aud_pv_dc.pending()
            // v250: a voice retiring THIS block staged its final events
            // (typically the note-off) into the rows, then drained the
            // pool: every other signal above already reads FALSE. A
            // mask bit means rows were staged this very block: gating
            // the pass then would silently swallow the events the
            // staging loop just queued (the v100/v106 ghost-note-off).
            || self.aud_mask != 0
            || self.aud_tail != 0
    }

    /// The instrument track `t` plays: its own, else the default one.
    fn instrument(&self, t: usize) -> Option<&Arc<SynthHandle>> {
        self.synths_cache.get(t).and_then(|o| o.as_ref()).or(self.dflt_synth.as_ref())
    }

    fn same_instrument(&self, a: usize, b: usize) -> bool {
        match (self.instrument(a), self.instrument(b)) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// Tracks whose LIVE instrument a preview is playing. A released preview's
    /// tail counts while the transport is stopped; while it runs the clips may
    /// be what keeps that instrument sounding.
    fn preview_live_mask(&self) -> u128 {
        let voices = self.aud.iter().filter(|(r, _)| r.inst.is_none() && r.track < MAX_LOOPS);
        let mut m = voices.fold(0u128, |m, (r, _)| m | 1u128 << r.track);
        for (t, _) in self.aud_held.iter().enumerate().filter(|(_, h)| **h > 0) {
            m |= 1u128 << t;
        }
        if self.pat_ran { m } else { m | self.aud_tail }
    }

    /// The playhead jumped away from `prev_pos`. Silence what the timeline was
    /// playing, but not a preview: an instrument it sounds on gets note-offs
    /// for the clips' notes instead of an all-off.
    pub(super) fn silence_timeline(&mut self, prev_pos: u64) {
        let held = self.preview_live_mask();
        let mut spared = 0u128;
        for t in 0..MAX_LOOPS {
            if held != 0 && tracks(held).any(|x| self.same_instrument(t, x)) {
                spared |= 1u128 << t;
            }
        }
        for t in tracks(spared) {
            if self.pat_ran {
                let mut left = self.clip_leftovers(t, prev_pos);
                for (r, cur) in self.aud.iter().filter(|(r, _)| r.inst.is_none() && r.track < MAX_LOOPS) {
                    if self.same_instrument(t, r.track) {
                        left.remove(&aud_leftovers(r.ev.as_ref(), *cur));
                    }
                }
                aud_queue_release(&mut self.aud_release, t, &left);
            }
            self.midi_ring_to[t] = 0;
        }
        for t in tracks(!spared) {
            if let Some(h) = &self.synths_cache[t] {
                h.all_off();
            }
            // v416: its EDO voice table forgets the (now dead) notes. Sustain
            // bookkeeping dies with the old timeline position.
            self.edo_res[t].clear_voices();
            self.midi_sustain[t] = false;
            self.midi_quiet[t] = 0;
            self.midi_ring_to[t] = 0;
        }
        if let Some(d) = &self.dflt_synth {
            if !tracks(spared).any(|t| self.instrument(t).is_some_and(|h| Arc::ptr_eq(h, d))) {
                d.all_off();
            }
        }
        // v33: staged live messages belong to the abandoned position. An
        // instrument that was not silenced still needs its key-ups.
        if spared == 0 {
            self.live_ev.clear();
        }
        self.note_routes.release_all = true;
        // Plugin buffers/rings in every chain: drop stale audio, except where
        // a preview runs: its own tracks and the ones they are routed to.
        let copies = self.aud_copies.iter().filter(|c| !c.idle() && c.track < MAX_LOOPS);
        let mut keep = copies.fold(spared, |m, c| m | 1u128 << c.track);
        loop {
            let next = tracks(keep).fold(keep, |m, t| m | self.rt_mask[t]);
            if next == keep {
                break;
            }
            keep = next;
        }
        for t in tracks(!keep) {
            for s in self.fx_cache[t].slots() {
                if let FxKind::Vst(e) = &s.kind {
                    e.flush();
                }
            }
        }
    }

    /// What the clips of track `t` leave engaged on its instrument at `pos`.
    /// Playback that began inside a note never struck that note.
    fn clip_leftovers(&self, t: usize, pos: u64) -> AudLeft {
        let mut left = AudLeft::default();
        if !self.engine.track_on(t) {
            return left;
        }
        let Some(track) = self.arr.tracks.get(t) else {
            return left;
        };
        let sr = self.sr.max(1);
        let tc = crate::tempo::TickCtx::new(self.tempo_cache.as_deref(), sr);
        for cl in track.lanes.iter().flat_map(|l| l.clips.iter()).filter(|cl| cl.pos < pos) {
            let Some(Some(pat)) = self.midi_cache.get(cl.asset as usize) else {
                continue;
            };
            let span = cl.span(tc.alen(pat, cl, sr));
            let played = |at: u64| at >= self.pat_from && at < pos;
            let moved = |tick: u32| tc.place(pat, cl, tick, span, sr).is_some_and(played);
            for n in pat.notes.iter() {
                let Some((on, len)) = tc.place_note(pat, cl, n, span, sr).filter(|n| played(n.0)) else {
                    continue;
                };
                let c = (n.ch & 0x0F) as usize;
                if on + len > pos {
                    left.notes[c] |= 1u128 << (n.note & 0x7F);
                }
                if n.bend.is_some() {
                    left.bend |= 1 << c;
                }
            }
            for m in pat.ccs.iter().filter(|m| moved(m.at)) {
                match m.num {
                    64 => left.sustain |= 1 << (m.ch & 0x0F),
                    66 => left.sostenuto |= 1 << (m.ch & 0x0F),
                    _ => {}
                }
            }
            for m in pat.press.iter().filter(|m| moved(m.at)) {
                left.pressure |= 1 << (m.ch & 0x0F);
            }
            for m in pat.lane_bends().filter(|m| moved(m.at)) {
                left.bend |= 1 << (m.ch & 0x0F);
            }
        }
        left
    }

    /// Track `t`'s volume, gain and pan without what its curves made of them. A
    /// control whose curve is gone keeps the value it was left at (v2480).
    pub(super) fn mix_by_hand(&self, t: usize) -> [f32; 3] {
        use crate::automation::{TARGET_TRACK_GAIN, TARGET_TRACK_PAN, TARGET_TRACK_VOL};
        let mut mix = [&self.engine.vol, &self.engine.trk_gain, &self.engine.pan]
            .map(|v| f32::from_bits(v[t].load(Ordering::Relaxed)));
        let set = self.engine.mix_as_set(t);
        let clips = self.arr.tracks.get(t).into_iter().flat_map(|t| &t.lanes).flat_map(|l| &l.clips);
        for a in clips.filter_map(|cl| self.auto_cache.get(cl.asset as usize)?.as_deref()) {
            match a.target.as_str() {
                TARGET_TRACK_VOL => mix[0] = set[0],
                TARGET_TRACK_GAIN => mix[1] = set[1],
                TARGET_TRACK_PAN => mix[2] = set[2],
                _ => {}
            }
        }
        mix
    }

    /// Tracks heard only because of a preview. A curve sets a strip for the
    /// timeline's sake, and holds after it, so these use the values set by
    /// hand: where the bar is must not fade or mute a preview.
    pub(super) fn preview_only_mask(&self, entries: &[ClipEntry], transport: bool, p0: u64, clip_n: usize) -> u128 {
        let mut m = self.aud_mask | self.aud_tail | self.aud_imask;
        for t in 0..MAX_LOOPS {
            if self.aud_held[t] > 0 {
                m |= 1u128 << t;
            }
            if self.live_notes[t] > 0 || self.rt_has_in[t] {
                m &= !(1u128 << t);
            }
        }
        for e in entries {
            m &= !(1u128 << e.track);
        }
        if !transport || m == 0 {
            return m;
        }
        let sr = self.sr.max(1);
        let tc = crate::tempo::TickCtx::new(self.tempo_cache.as_deref(), sr);
        for (t, track) in self.arr.tracks.iter().enumerate() {
            if m >> t & 1 == 0 || !self.engine.track_on(t) {
                continue;
            }
            let plays = track.lanes.iter().flat_map(|l| l.clips.iter()).any(|cl| {
                self.midi_cache.get(cl.asset as usize).and_then(|p| p.as_ref()).is_some_and(|pat| {
                    cl.pos < p0 + clip_n as u64 && cl.ring_end(tc.alen(pat, cl, sr)) > p0
                })
            });
            if plays {
                m &= !(1u128 << t);
            }
        }
        m
    }
}
