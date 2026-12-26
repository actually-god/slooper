// v1670 (card t_5f102ac3): notes a hosted plugin generates, played by another
// track's instrument.
//
// Each track names at most one destination. The audio thread renders a source
// before its destination and stages the notes in the same block, at the offset
// where the plugin's own audio for that moment is returned.
//
// Every note sent stays in a per-source ledger until its note-off. When the
// source stops feeding that instrument (stop, seek, mute, reroute, rebind, dead
// plugin, lost events) the ledger is released, so no note can hang.

use super::{SynthHandle, MAX_LOOPS};
use crate::vsthost::NoteEv;

/// "No destination" / "no track" in the u8 tables.
pub(super) const NONE: u8 = 0xFF;
/// Notes one block can carry between tracks, all routes together.
pub(super) const NOTES_PER_BLOCK: usize = 4096;

/// Would `src` -> `dst` close a loop? `next` gives each track's destination.
pub fn closes_loop(next: impl Fn(usize) -> Option<usize>, src: usize, dst: usize) -> bool {
    let mut at = Some(dst);
    for _ in 0..=MAX_LOOPS {
        match at {
            Some(t) if t == src => return true,
            Some(t) => at = next(t),
            None => return false,
        }
    }
    true // the table already loops
}

/// A track that may send this block.
#[derive(Clone, Copy)]
pub(super) struct Want {
    pub dst: u8,
    /// Identity of the sending instance.
    pub inst: usize,
}

/// Where a destination track's notes go this block.
#[derive(Clone, Copy)]
pub(super) struct Target {
    /// Identity of the receiving instance.
    pub inst: usize,
    /// Track whose main-pass render feeds it; `NONE` = the later poly pass.
    pub owner: u8,
}

/// What one ledger row refers to.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Link {
    dst: u8,
    from: usize,
    to: usize,
}

const OFF: Link = Link { dst: NONE, from: 0, to: 0 };

/// Audio-thread state. Everything is allocated in `new`.
pub(super) struct NoteRoutes {
    link: [Link; MAX_LOOPS],
    held: Box<[[u128; 16]; MAX_LOOPS]>,
    /// Main-pass render order: every source before its destination.
    pub order: [u8; MAX_LOOPS],
    /// Release every ledger at the next pass.
    pub release_all: bool,
    /// Sources whose notes did not fit: release them at the next pass.
    lost: u128,
    /// Destinations with a routed note down.
    pub down: u128,
    /// Destinations still sounding from routed notes; the stopped-transport
    /// sweep leaves them alone.
    pub tail: u128,
    inbox: Vec<(u8, NoteEv)>,
    taken: Vec<NoteEv>,
}

impl NoteRoutes {
    pub fn new() -> Self {
        Self {
            link: [OFF; MAX_LOOPS],
            held: Box::new([[0; 16]; MAX_LOOPS]),
            order: std::array::from_fn(|t| t as u8),
            release_all: false,
            lost: 0,
            down: 0,
            tail: 0,
            inbox: Vec::with_capacity(NOTES_PER_BLOCK),
            taken: Vec::with_capacity(NOTES_PER_BLOCK),
        }
    }

    fn holds(&self, s: usize) -> bool {
        self.held[s].iter().any(|k| *k != 0)
    }

    fn update_down(&mut self) {
        self.down = (0..MAX_LOOPS)
            .filter(|&s| self.link[s].dst != NONE && self.holds(s))
            .fold(0, |m, s| m | 1u128 << self.link[s].dst);
    }

    /// Settle this block's routes. `owner` = main-pass owner per track,
    /// `target` = receiving instance of a track that renders. `silence` stops
    /// an instance that note-offs can no longer reach.
    pub fn begin(
        &mut self,
        want: &[Option<Want>; MAX_LOOPS],
        owner: &[u8; MAX_LOOPS],
        target: impl Fn(usize) -> Option<Target>,
        mut silence: impl FnMut(usize, usize),
    ) {
        self.inbox.clear();
        // Main-pass owners (from, to) of every usable route. Tracks can share
        // one instance, so what the setter keeps loop-free can loop here.
        let mut edges = [(0u8, 0u8, OFF); MAX_LOOPS];
        let mut n = 0;
        for (s, w) in want.iter().enumerate() {
            let Some(w) = w else { continue };
            let Some(to) = target(w.dst as usize) else { continue };
            if owner[s] != NONE && owner[s] != to.owner {
                edges[n] = (s as u8, to.owner, Link { dst: w.dst, from: w.inst, to: to.inst });
                n += 1;
            }
        }
        let edges = &edges[..n];
        if edges.is_empty() && self.link.iter().all(|l| *l == OFF) {
            self.release_all = false;
            self.lost = 0;
            return;
        }
        let mut waits = [0u8; MAX_LOOPS];
        for (_, to, _) in edges.iter().filter(|e| e.1 != NONE) {
            waits[*to as usize] += 1;
        }
        let mut placed = 0u128;
        let mut k = 0;
        loop {
            let before = k;
            for t in 0..MAX_LOOPS {
                if (placed >> t) & 1 != 0 || waits[t] != 0 {
                    continue;
                }
                placed |= 1u128 << t;
                self.order[k] = t as u8;
                k += 1;
                for (s, to, _) in edges.iter().filter(|e| e.1 != NONE) {
                    if owner[*s as usize] as usize == t {
                        waits[*to as usize] -= 1;
                    }
                }
            }
            if k == before {
                break;
            }
        }
        // Loops through a shared instance: render them, forward nothing.
        for t in (0..MAX_LOOPS).filter(|t| (placed >> t) & 1 == 0) {
            self.order[k] = t as u8;
            k += 1;
        }
        let mut next = [OFF; MAX_LOOPS];
        for (s, to, link) in edges {
            let ok = |t: u8| t == NONE || (placed >> t) & 1 != 0;
            if ok(owner[*s as usize]) && ok(*to) {
                next[*s as usize] = *link;
            }
        }
        for (s, next) in next.into_iter().enumerate() {
            let old = self.link[s];
            let owed = self.release_all || (self.lost >> s) & 1 != 0;
            if (owed || next != old) && self.holds(s) {
                let there = target(old.dst as usize).is_some_and(|x| x.inst == old.to);
                if !(there && self.release(s, old.dst)) {
                    self.held[s] = [0; 16];
                    silence(old.dst as usize, old.to);
                }
            }
            self.link[s] = next;
        }
        self.release_all = false;
        self.lost = 0;
        self.update_down();
    }

    /// Queue the note-offs `s` owes `dst` at the block head.
    fn release(&mut self, s: usize, dst: u8) -> bool {
        let n: u32 = self.held[s].iter().map(|k| k.count_ones()).sum();
        if self.inbox.len() + n as usize > NOTES_PER_BLOCK {
            return false;
        }
        for (ch, keys) in self.held[s].iter_mut().enumerate() {
            while *keys != 0 {
                self.inbox.push((dst, (0, 0, ch as u8, keys.trailing_zeros() as u8, 0)));
                *keys &= *keys - 1;
            }
        }
        self.tail |= 1u128 << dst;
        true
    }

    /// The instance owned by track `t` has rendered: hand its notes on.
    pub fn forward(&mut self, t: usize, owner: &[u8; MAX_LOOPS], h: &SynthHandle, block_n: usize) {
        let SynthHandle::Vst(e) = h else { return };
        let sends = |r: &Self, s: usize| owner[s] == t as u8 && r.link[s].dst != NONE;
        if !e.emits_notes() || !(0..MAX_LOOPS).any(|s| sends(self, s)) {
            return;
        }
        let mut taken = std::mem::take(&mut self.taken);
        let gap = e.take_notes(block_n, &mut taken);
        for s in 0..MAX_LOOPS {
            if !sends(self, s) {
                continue;
            }
            let dst = self.link[s].dst;
            if gap && !self.release(s, dst) {
                self.lost |= 1u128 << s;
                continue;
            }
            for &(off, kind, ch, key, vel) in &taken {
                if self.inbox.len() == NOTES_PER_BLOCK {
                    self.lost |= 1u128 << s;
                    break;
                }
                self.inbox.push((dst, (off.min(block_n.saturating_sub(1)), kind, ch, key, vel)));
                let bit = 1u128 << (key & 127);
                let keys = &mut self.held[s][(ch & 15) as usize];
                if kind == 3 {
                    *keys |= bit;
                } else {
                    *keys &= !bit;
                }
                self.tail |= 1u128 << dst;
            }
        }
        taken.clear();
        self.taken = taken;
        self.update_down();
    }

    /// Append the notes waiting for track `t`.
    pub fn stage(&self, t: usize, ev: &mut Vec<NoteEv>) {
        ev.extend(self.inbox.iter().filter(|(d, _)| *d as usize == t).map(|(_, e)| *e));
    }
}
