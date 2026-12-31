//! GUI-only views of live mono audio: one tap per track for the instrument
//! windows (v2710), and one for the preview voice. Each is a bounded SPSC ring.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize};
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};

use super::MAX_LOOPS;

// One complete spectrum window in reserve.
const CAP: usize = crate::meter::FFT_WINDOW;

/// One tap per track, so any number of windows can listen. A tap takes its
/// ring (128 KiB) when it first opens, on the GUI thread, and keeps it: the
/// RT thread may still be writing a block when the tap closes.
pub(super) struct TrackOutputs {
    taps: Box<[SynthOutput]>,
    /// Bit t = tap t is open. All the RT thread reads while none is.
    open: [AtomicU64; 2],
}

impl TrackOutputs {
    pub(super) fn new() -> Self {
        Self {
            taps: (0..MAX_LOOPS).map(|_| SynthOutput::new()).collect(),
            open: [AtomicU64::new(0), AtomicU64::new(0)],
        }
    }

    /// GUI consumer only: open the taps of these tracks (bit t = track t) and
    /// close all others. A tap that stays open keeps its data.
    pub(super) fn listen(&self, tracks: u128) {
        let mut changed = tracks ^ self.open();
        while changed != 0 {
            let t = changed.trailing_zeros() as usize;
            changed &= changed - 1;
            self.taps[t].set_open((tracks >> t) & 1 != 0);
        }
        self.open[0].store(tracks as u64, Release);
        self.open[1].store((tracks >> 64) as u64, Release);
    }

    /// GUI consumer only: drop what an open tap has heard so far.
    pub(super) fn restart(&self, track: usize) {
        if (self.open() >> track) & 1 != 0 {
            self.taps[track].set_open(false);
            self.taps[track].set_open(true);
        }
    }

    pub(super) fn open(&self) -> u128 {
        self.open[0].load(Acquire) as u128 | (self.open[1].load(Acquire) as u128) << 64
    }

    /// RT producer only.
    pub(super) fn publish(&self, track: usize, data: &[f32], frames: usize) {
        let tap = &self.taps[track];
        if let Some(request) = tap.target() {
            tap.publish(request, data, frames);
        }
    }

    /// GUI consumer only.
    pub(super) fn drain(&self, track: usize, out: &mut Vec<f32>, max_frames: usize) -> usize {
        self.taps[track].drain(out, max_frames)
    }
}

pub(super) struct SynthOutput {
    samples: OnceLock<Box<[AtomicU32]>>,
    /// Counts every opening and closing; odd = open.
    request: AtomicUsize,
    ack: AtomicUsize,
    start: AtomicUsize,
    head: AtomicUsize,
    tail: AtomicUsize,
}

impl SynthOutput {
    pub(super) fn new() -> Self {
        Self {
            samples: OnceLock::new(),
            request: AtomicUsize::new(0),
            ack: AtomicUsize::new(0),
            start: AtomicUsize::new(0),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }

    /// GUI consumer only. The same state on repeated frames is a no-op.
    pub(super) fn set_open(&self, on: bool) {
        let prev = self.request.load(Relaxed);
        if (prev & 1 != 0) != on {
            if on {
                self.samples.get_or_init(|| (0..CAP).map(|_| AtomicU32::new(0)).collect());
            }
            self.tail.store(self.head.load(Acquire), Release);
            self.request.store(prev.wrapping_add(1), Release);
        }
    }

    /// RT producer: when closed, the whole tap is this load and test.
    pub(super) fn target(&self) -> Option<usize> {
        let request = self.request.load(Acquire);
        (request & 1 != 0).then_some(request)
    }

    /// RT producer only. A non-rendering track contributes clocked silence.
    /// Drop excess frames on overflow rather than wait for the GUI.
    pub(super) fn publish(&self, request: usize, data: &[f32], frames: usize) {
        // Filled before the request that led here; a plain load on this side.
        let Some(ring) = self.samples.get() else { return };
        let head = self.head.load(Relaxed);
        if self.ack.load(Relaxed) != request {
            // The GUI discarded all data visible when it changed its request.
            // An old block may still have been in flight: start separates
            // its late writes from this subscription, even on same-track reopen.
            self.start.store(head, Relaxed);
            self.ack.store(request, Release);
        }
        let n = frames.min(CAP - head.wrapping_sub(self.tail.load(Acquire)));
        if n == 0 {
            return;
        }
        for i in 0..n {
            let bits = data.get(i).map_or(0, |x| x.to_bits());
            ring[head.wrapping_add(i) % CAP].store(bits, Relaxed);
        }
        self.head.store(head.wrapping_add(n), Release);
    }

    /// GUI consumer only, as with the master meter. Copies complete samples
    /// in time order, and never exposes data from an earlier subscription.
    pub(super) fn drain(&self, out: &mut Vec<f32>, max_frames: usize) -> usize {
        out.clear();
        let Some(ring) = self.samples.get() else { return 0 };
        let request = self.request.load(Relaxed);
        if request & 1 == 0 || self.ack.load(Acquire) != request {
            return 0;
        }
        let head = self.head.load(Acquire);
        let mut tail = self.tail.load(Relaxed);
        let start = self.start.load(Relaxed);
        if start.wrapping_sub(tail) <= head.wrapping_sub(tail) {
            tail = start;
        }
        let n = max_frames.min(head.wrapping_sub(tail));
        out.extend((0..n).map(|i| {
            f32::from_bits(ring[tail.wrapping_add(i) % CAP].load(Relaxed))
        }));
        self.tail.store(tail.wrapping_add(n), Release);
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v1213_synth_output_discards_previous_subscription() {
        let tap = SynthOutput::new();
        assert!(tap.target().is_none());
        tap.set_open(true);
        let old = tap.target().expect("open");
        tap.publish(old, &[1.0, 2.0], 2);
        tap.set_open(false);
        assert!(tap.target().is_none());
        tap.set_open(true);
        let mut out = Vec::new();
        assert_eq!(tap.drain(&mut out, CAP), 0);
        tap.publish(old, &[3.0, 4.0], 2); // RT had already sampled the old request
        assert_eq!(tap.drain(&mut out, CAP), 0);
        let new = tap.target().unwrap();
        tap.publish(new, &[5.0, 6.0], 2);
        tap.set_open(true); // repeated UI frames must not flush the ring
        assert_eq!(tap.drain(&mut out, 1), 1);
        assert_eq!(out, [5.0]);
        assert_eq!(tap.drain(&mut out, CAP), 1);
        assert_eq!(out, [6.0]);
    }

    #[test]
    fn v1213_synth_output_full_ring_never_waits() {
        let tap = SynthOutput::new();
        // Exercise both storage-index and monotonic-counter wrap.
        tap.head.store(usize::MAX - 2, Relaxed);
        tap.tail.store(usize::MAX - 2, Relaxed);
        tap.set_open(true);
        let request = tap.target().unwrap();
        let input: Vec<f32> = (0..CAP + 3).map(|i| i as f32).collect();
        let allocs = crate::testing_alloc::allocs_during(|| {
            tap.publish(request, &input, input.len());
            tap.publish(request, &[1.0], 1);
        });
        assert_eq!(allocs, 0);
        let mut out = Vec::new();
        assert_eq!(tap.drain(&mut out, usize::MAX), CAP);
        assert_eq!(out, input[..CAP]);
        assert_eq!(tap.drain(&mut out, CAP), 0);
    }

    #[test]
    fn v2710_a_track_takes_its_ring_when_it_is_first_listened_to() {
        let all = TrackOutputs::new();
        let rings = || all.taps.iter().filter(|t| t.samples.get().is_some()).count();
        let mut out = Vec::new();
        all.listen(0);
        all.restart(5);
        assert_eq!((rings(), all.open(), all.drain(5, &mut out, CAP)), (0, 0, 0));
        let two = 1u128 << 5 | 1u128 << (MAX_LOOPS - 1);
        all.listen(two);
        assert_eq!((rings(), all.open()), (2, two));

        all.publish(5, &[1.0], 1);
        all.publish(MAX_LOOPS - 1, &[2.0], 1);
        all.listen(1 << 5); // another window closes: this one keeps its data
        all.publish(MAX_LOOPS - 1, &[3.0], 1); // RT had already read the mask
        assert_eq!((all.drain(5, &mut out, CAP), out.as_slice()), (1, &[1.0][..]));
        all.listen(two);
        assert_eq!(all.drain(MAX_LOOPS - 1, &mut out, CAP), 0, "nothing from before it opened");
        assert_eq!(rings(), 2, "the ring is used again");

        all.publish(5, &[4.0], 1);
        all.restart(5);
        all.publish(5, &[5.0], 1);
        assert_eq!((all.drain(5, &mut out, CAP), out.as_slice()), (1, &[5.0][..]));
    }
}
