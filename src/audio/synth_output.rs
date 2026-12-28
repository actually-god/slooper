//! GUI-only view of one track's live mono instrument output. One window
//! owns the subscription, so all tracks share one bounded SPSC buffer.

use std::sync::atomic::{AtomicU32, AtomicUsize};
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};

use super::MAX_LOOPS;

// One complete spectrum window in reserve. No allocation after Engine::new.
const CAP: usize = crate::meter::FFT_WINDOW;
const TRACK_SLOTS: usize = (MAX_LOOPS + 1).next_power_of_two();

pub(super) struct SynthOutput {
    samples: Box<[AtomicU32]>,
    request: AtomicUsize,
    ack: AtomicUsize,
    start: AtomicUsize,
    head: AtomicUsize,
    tail: AtomicUsize,
}

impl SynthOutput {
    pub(super) fn new() -> Self {
        Self {
            samples: (0..CAP).map(|_| AtomicU32::new(0)).collect(),
            request: AtomicUsize::new(0),
            ack: AtomicUsize::new(0),
            start: AtomicUsize::new(0),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }

    fn track(request: usize) -> Option<usize> {
        (request & (TRACK_SLOTS - 1)).checked_sub(1)
    }

    /// GUI consumer only. Same track on repeated frames is a no-op.
    pub(super) fn select(&self, track: Option<usize>) {
        let track = track.filter(|&t| t < MAX_LOOPS);
        let prev = self.request.load(Relaxed);
        if Self::track(prev) != track {
            self.tail.store(self.head.load(Acquire), Release);
            let epoch = (prev & !(TRACK_SLOTS - 1)).wrapping_add(TRACK_SLOTS);
            self.request.store(epoch | track.map_or(0, |t| t + 1), Release);
        }
    }

    /// RT producer: when closed, the whole tap is this load and test.
    pub(super) fn target(&self) -> Option<(usize, usize)> {
        let request = self.request.load(Acquire);
        Self::track(request).map(|t| (request, t))
    }

    /// RT producer only. A non-rendering track contributes clocked silence.
    /// Drop excess frames on overflow rather than wait for the GUI.
    pub(super) fn publish(&self, request: usize, data: &[f32], frames: usize) {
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
            self.samples[head.wrapping_add(i) % CAP].store(bits, Relaxed);
        }
        self.head.store(head.wrapping_add(n), Release);
    }

    /// GUI consumer only, as with the master meter. Copies complete samples
    /// in time order, and never exposes data from an earlier subscription.
    pub(super) fn drain(&self, track: usize, out: &mut Vec<f32>, max_frames: usize) -> usize {
        out.clear();
        let request = self.request.load(Relaxed);
        if Self::track(request) != Some(track) || self.ack.load(Acquire) != request {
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
            f32::from_bits(self.samples[tail.wrapping_add(i) % CAP].load(Relaxed))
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
        tap.select(Some(127));
        let (old, t) = tap.target().expect("last track is selectable");
        assert_eq!(t, 127);
        tap.publish(old, &[1.0, 2.0], 2);
        tap.select(None);
        assert!(tap.target().is_none());
        tap.select(Some(t));
        let mut out = Vec::new();
        assert_eq!(tap.drain(t, &mut out, CAP), 0);
        tap.publish(old, &[3.0, 4.0], 2); // RT had already sampled the old request
        assert_eq!(tap.drain(t, &mut out, CAP), 0);
        let (new, _) = tap.target().unwrap();
        tap.publish(new, &[5.0, 6.0], 2);
        tap.select(Some(t)); // repeated UI frames must not flush the ring
        assert_eq!(tap.drain(t, &mut out, 1), 1);
        assert_eq!(out, [5.0]);
        assert_eq!(tap.drain(t, &mut out, CAP), 1);
        assert_eq!(out, [6.0]);
    }

    #[test]
    fn v1213_synth_output_full_ring_never_waits() {
        let tap = SynthOutput::new();
        // Exercise both storage-index and monotonic-counter wrap.
        tap.head.store(usize::MAX - 2, Relaxed);
        tap.tail.store(usize::MAX - 2, Relaxed);
        tap.select(Some(0));
        let (request, _) = tap.target().unwrap();
        let input: Vec<f32> = (0..CAP + 3).map(|i| i as f32).collect();
        let allocs = crate::testing_alloc::allocs_during(|| {
            tap.publish(request, &input, input.len());
            tap.publish(request, &[1.0], 1);
        });
        assert_eq!(allocs, 0);
        let mut out = Vec::new();
        assert_eq!(tap.drain(0, &mut out, usize::MAX), CAP);
        assert_eq!(out, input[..CAP]);
        assert_eq!(tap.drain(0, &mut out, CAP), 0);
    }
}
