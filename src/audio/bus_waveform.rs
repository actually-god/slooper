//! v2950: what leaves each track, as a short scrolling waveform for the GUI.
//! The audio thread folds a track's finished stereo signal (after effects,
//! gain, pan and mute, before the master) into min/max columns and keeps the
//! newest ones in a fixed ring. Readers copy the ring and never hold it up.

use std::sync::OnceLock;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};

use super::MAX_LOOPS;

/// Audio frames in one waveform column.
pub const BUS_WAVE_FRAMES: usize = 256;
/// Columns a track remembers: about 11 s at 48 kHz.
pub const BUS_WAVE_COLS: usize = RING - 1;

// One more than readers get: the audio thread may be replacing the oldest.
const RING: usize = 2048;

/// The longest block JACK hands out. What a longer one has past this is drawn
/// as silence.
const ROW: usize = 8192;

/// Two samples in one slot.
fn pack([a, b]: [f32; 2]) -> u64 {
    a.to_bits() as u64 | (b.to_bits() as u64) << 32
}

fn unpack(x: u64) -> [f32; 2] {
    [f32::from_bits(x as u32), f32::from_bits((x >> 32) as u32)]
}

/// The newest columns of one track. One writer, any number of readers.
struct History {
    /// 80 KiB, taken and filled on the GUI thread when the track is first
    /// drawn, so the audio thread never waits for memory. Kept from then on:
    /// that thread may still be in a block when the track is taken out.
    buffers: OnceLock<Buffers>,
    /// Columns written so far.
    head: AtomicU64,
    /// First column of the current opening.
    start: AtomicU64,
}

struct Buffers {
    /// Column k, lowest and highest sample, is in slot k % RING.
    slots: Box<[AtomicU64]>,
    /// Left and right of each frame of the current block, silent between
    /// blocks. Audio thread only.
    row: Box<[AtomicU64]>,
}

impl Buffers {
    fn new() -> Self {
        let silence = |n| (0..n).map(|_| AtomicU64::new(0)).collect();
        Self { slots: silence(RING), row: silence(ROW) }
    }
}

pub(super) struct BusWaveforms {
    tracks: Box<[History]>,
    /// Bit t = track t is drawn. All the audio thread reads while none is.
    open: [AtomicU64; 2],
}

impl BusWaveforms {
    pub(super) fn new() -> Self {
        let history = || History {
            buffers: OnceLock::new(),
            head: AtomicU64::new(0),
            start: AtomicU64::new(0),
        };
        Self {
            tracks: (0..MAX_LOOPS).map(|_| history()).collect(),
            open: [AtomicU64::new(0), AtomicU64::new(0)],
        }
    }

    /// GUI thread only.
    pub(super) fn listen(&self, tracks: u128) {
        let mut opened = tracks & !self.open();
        while opened != 0 {
            let h = &self.tracks[opened.trailing_zeros() as usize];
            opened &= opened - 1;
            h.buffers.get_or_init(Buffers::new);
            h.start.store(h.head.load(Acquire), Relaxed);
        }
        self.open[0].store(tracks as u64, Release);
        self.open[1].store((tracks >> 64) as u64, Release);
    }

    pub(super) fn open(&self) -> u128 {
        self.open[0].load(Acquire) as u128 | (self.open[1].load(Acquire) as u128) << 64
    }

    /// Audio thread only.
    fn push(&self, track: usize, lo: f32, hi: f32) {
        let h = &self.tracks[track];
        // Filled before the open bit that led here; a plain load on this side.
        let Some(Buffers { slots, .. }) = h.buffers.get() else { return };
        let head = h.head.load(Relaxed);
        slots[head as usize % RING].store(pack([lo, hi]), Release);
        h.head.store(head + 1, Release);
    }

    /// See `Engine::bus_waveform`.
    pub(super) fn read(&self, track: usize, out: &mut Vec<[f32; 2]>, max_cols: usize) -> u64 {
        out.clear();
        if track >= MAX_LOOPS || (self.open() >> track) & 1 == 0 {
            return 0;
        }
        let h = &self.tracks[track];
        let Some(Buffers { slots, .. }) = h.buffers.get() else { return 0 };
        let start = h.start.load(Relaxed);
        let head = h.head.load(Acquire);
        let n = (head - start).min(max_cols.min(BUS_WAVE_COLS) as u64);
        out.extend((head - n..head).map(|k| unpack(slots[k as usize % RING].load(Acquire))));
        // A slot seen with a newer column also shows the head that came before
        // it, so this finds every column that was replaced while copying.
        let oldest = (h.head.load(Relaxed) + 1).saturating_sub(RING as u64);
        out.drain(..oldest.saturating_sub(head - n).min(n) as usize);
        head - start
    }
}

/// The column each drawn track is filling. Owned by the audio thread.
pub(super) struct BusFold {
    cols: [Column; MAX_LOOPS],
    open: u128,
}

#[derive(Clone, Copy)]
struct Column {
    lo: f32,
    hi: f32,
    frames: usize,
}

const EMPTY: Column = Column { lo: f32::INFINITY, hi: f32::NEG_INFINITY, frames: 0 };

impl BusFold {
    pub(super) fn new() -> Self {
        Self { cols: [EMPTY; MAX_LOOPS], open: 0 }
    }

    /// Start a block: pick up which tracks are drawn.
    pub(super) fn begin(&mut self, to: &BusWaveforms) {
        let open = to.open();
        let mut opened = open & !self.open;
        while opened != 0 {
            self.cols[opened.trailing_zeros() as usize] = EMPTY;
            opened &= opened - 1;
        }
        self.open = open;
    }

    /// Frame `i` of this block: one more signal that leaves `track`.
    #[inline]
    pub(super) fn add(&self, to: &BusWaveforms, track: usize, i: usize, l: f32, r: f32) {
        if (self.open >> track) & 1 == 0 {
            return;
        }
        if let Some(f) = to.tracks[track].buffers.get().and_then(|b| b.row.get(i)) {
            let [l0, r0] = unpack(f.load(Relaxed));
            f.store(pack([l0 + l, r0 + r]), Relaxed);
        }
    }

    /// End a block of `n` frames. A column spans both channels, so a signal
    /// that cancels in mono still shows.
    pub(super) fn finish(&mut self, to: &BusWaveforms, n: usize) {
        let mut open = self.open;
        while open != 0 {
            let t = open.trailing_zeros() as usize;
            open &= open - 1;
            let Some(Buffers { row, .. }) = to.tracks[t].buffers.get() else { continue };
            let c = &mut self.cols[t];
            for i in 0..n {
                let [l, r] = row.get(i).map_or([0.0; 2], |f| {
                    let frame = unpack(f.load(Relaxed));
                    f.store(0, Relaxed);
                    frame
                });
                // `min` and `max` skip a NaN from a broken effect.
                c.lo = c.lo.min(l).min(r);
                c.hi = c.hi.max(l).max(r);
                c.frames += 1;
                if c.frames == BUS_WAVE_FRAMES {
                    let finite = |x: f32| if x.is_finite() { x } else { 0.0 };
                    to.push(t, finite(c.lo), finite(c.hi));
                    *c = EMPTY;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(fold: &mut BusFold, to: &BusWaveforms, t: usize, frames: usize, l: f32, r: f32) {
        for i in 0..frames {
            fold.add(to, t, i, l, r);
        }
        fold.finish(to, frames);
    }

    #[test]
    fn v2950_history_keeps_the_newest_columns() {
        let all = BusWaveforms::new();
        let mut fold = BusFold::new();
        let mut out = Vec::new();
        let last = MAX_LOOPS - 1;
        fold.begin(&all);
        block(&mut fold, &all, last, BUS_WAVE_FRAMES, 1.0, 1.0);
        assert_eq!(all.read(last, &mut out, RING), 0, "not drawn");
        all.listen(1 << last);
        fold.begin(&all);
        let n = 2 * RING + 7;
        let allocs = crate::testing_alloc::allocs_during(|| {
            for k in 0..n {
                block(&mut fold, &all, last, BUS_WAVE_FRAMES, k as f32, -(k as f32));
            }
        });
        assert_eq!(allocs, 0);
        assert_eq!(all.read(last, &mut out, usize::MAX), n as u64);
        assert_eq!(out.len(), BUS_WAVE_COLS);
        for (k, c) in (n - BUS_WAVE_COLS..n).zip(&out) {
            assert_eq!(*c, [-(k as f32), k as f32], "column {k}, oldest first");
        }
        assert_eq!(all.read(last, &mut out, 2), n as u64, "a reader takes nothing away");
        assert_eq!(out, [[-(n as f32 - 2.0), n as f32 - 2.0], [-(n as f32 - 1.0), n as f32 - 1.0]]);
        assert_eq!(all.tracks.iter().filter(|h| h.buffers.get().is_some()).count(), 1);
    }

    /// Columns do not depend on the block size, and two signals that leave one
    /// track are summed before the peaks are taken.
    #[test]
    fn v2950_columns_cross_blocks_and_sum_signals() {
        let all = BusWaveforms::new();
        let mut fold = BusFold::new();
        let mut out = Vec::new();
        all.listen(1);
        for _ in 0..3 {
            fold.begin(&all);
            for i in 0..100 {
                fold.add(&all, 0, i, 1.0, 0.5);
                fold.add(&all, 0, i, -0.75, 0.0);
            }
            fold.finish(&all, 100);
        }
        assert_eq!((all.read(0, &mut out, 8), out.as_slice()), (1, &[[0.25, 0.5]][..]));
        // Longer than a row: the rest is silent, and nothing goes wrong.
        let long = ROW + 2 * BUS_WAVE_FRAMES;
        block(&mut fold, &all, 0, long, 1.0, 1.0);
        assert_eq!(all.read(0, &mut out, 1), ((300 + long) / BUS_WAVE_FRAMES) as u64);
        assert_eq!(out, [[0.0, 0.0]]);
    }

    #[test]
    fn v2950_reopening_starts_empty() {
        let all = BusWaveforms::new();
        let mut fold = BusFold::new();
        let mut out = Vec::new();
        all.listen(0b11);
        fold.begin(&all);
        for i in 0..BUS_WAVE_FRAMES {
            fold.add(&all, 0, i, 1.0, 1.0);
            fold.add(&all, 1, i, 2.0, 2.0);
        }
        fold.finish(&all, BUS_WAVE_FRAMES);
        for i in 0..10 {
            fold.add(&all, 0, i, 9.0, 9.0);
            fold.add(&all, 1, i, 2.0, 2.0);
        }
        fold.finish(&all, 10); // columns left unfinished
        all.listen(0b10);
        assert_eq!(all.read(0, &mut out, 8), 0, "closed");
        fold.begin(&all);
        all.listen(0b11);
        assert_eq!((all.read(0, &mut out, 8), out.len()), (0, 0), "nothing from before");
        fold.begin(&all);
        block(&mut fold, &all, 0, BUS_WAVE_FRAMES, 3.0, f32::NAN);
        assert_eq!((all.read(0, &mut out, 8), out.as_slice()), (1, &[[3.0, 3.0]][..]));
        assert_eq!((all.read(1, &mut out, 1), out.as_slice()), (2, &[[0.0, 2.0]][..]), "left open");
    }

    /// A reader that is overtaken returns fewer columns, never mixed-up ones.
    #[test]
    fn v2950_reading_while_the_audio_thread_writes_stays_in_order() {
        let all = BusWaveforms::new();
        all.listen(1);
        let done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                for k in 0..400_000 {
                    all.push(0, -(k as f32), k as f32);
                }
                done.store(true, Release);
            });
            let mut out = Vec::new();
            loop {
                let last = done.load(Acquire);
                let head = all.read(0, &mut out, usize::MAX);
                let first = head - out.len() as u64;
                for (k, c) in (first..head).zip(&out) {
                    assert_eq!(*c, [-(k as f32), k as f32], "column {k} of {head}");
                }
                if last {
                    assert_eq!((head, out.len()), (400_000, BUS_WAVE_COLS));
                    break;
                }
            }
        });
    }
}
