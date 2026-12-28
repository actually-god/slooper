use super::api::level_history::{History, PeakCapture, Peaks, PointCapture, SampleHistory, CAPACITY};
use crate::testing_alloc::allocs_during;

#[test]
fn v1229_point_history_samples_only_open_ticks_without_allocating() {
    let history = SampleHistory::<8>::new();
    let mut capture = PointCapture::new(100.0); // two frames per tick
    let never = || panic!("sampled before a completed open tick");
    for _ in 0..CAPACITY * 2 { capture.record(&history, never); }
    history.set_open(true);
    let count = allocs_during(|| {
        for t in 0..CAPACITY + 2 {
            capture.record(&history, never);
            capture.record(&history, || std::array::from_fn(|i| (t * 8 + i) as f32));
        }
    });
    assert_eq!(count, 0, "point capture allocated on the audio thread");
    let frames = history.snapshot_points();
    assert_eq!(frames.len(), CAPACITY);
    assert_eq!(frames[0], [16.0, 17.0, 18.0, 19.0, 20.0, 21.0, 22.0, 23.0]);
    assert!(frames.windows(2).all(|p| (0..8).all(|i| p[0][i] + 8.0 == p[1][i])));

    capture.record(&history, never);
    history.set_open(false);
    for _ in 0..CAPACITY * 2 { capture.record(&history, never); }
    history.set_open(true);
    capture.record(&history, never);
    assert!(history.snapshot_points().is_empty());
    capture.record(&history, || [-1.0; 8]);
    assert_eq!(history.snapshot_points(), [[-1.0; 8]]);
}

#[test]
fn v1215_history_preserves_bucket_peaks_and_resets_on_reopen() {
    let history = History::new();
    let mut capture = PeakCapture::new(48_000.0);
    let hit = Peaks { input: -0.9, output: 0.3, key: -0.4, gain_reduction_db: 9.0 };
    for _ in 0..960 {
        capture.record(&history, || panic!("closed capture must skip the meter callback"));
    }
    assert!(history.snapshot().is_empty(), "initially closed");

    history.set_open(true);
    capture.record(&history, || hit);
    for _ in 0..958 {
        capture.record(&history, Peaks::default);
    }
    history.set_open(true); // GUI may repeat the open flag every draw.
    assert!(history.snapshot().is_empty(), "not yet one 20 ms audio bucket");
    capture.record(&history, || Peaks { input: f32::INFINITY, output: -0.5, key: f32::NAN, gain_reduction_db: -4.0 });
    assert_eq!(history.snapshot(), [Peaks { input: 0.9, output: 0.5, key: 0.4, gain_reduction_db: 9.0 }]);

    // Start a bucket, then close and reopen between two audio frames.
    capture.record(&history, || hit);
    history.set_open(false);
    history.set_open(true);
    assert!(history.snapshot().is_empty(), "last session must not flash on reopen");
    for _ in 0..960 {
        capture.record(&history, Peaks::default);
    }
    assert_eq!(history.snapshot(), [Peaks::default()], "discard old partial bucket");
    history.set_open(false);
    assert!(history.snapshot().is_empty());
}

#[test]
fn v1215_history_wraps_in_order_without_audio_allocations() {
    let history = History::new();
    let mut capture = PeakCapture::new(44_100.0);
    history.set_open(true);
    let allocations = allocs_during(|| {
        for i in 0..CAPACITY + 7 {
            let p = Peaks { input: i as f32, output: 0.0, key: 0.0, gain_reduction_db: 0.0 };
            capture.record(&history, || p);
            for _ in 1..882 {
                capture.record(&history, Peaks::default);
            }
        }
    });
    assert_eq!(allocations, 0);
    let frames = history.snapshot();
    assert_eq!(frames.len(), CAPACITY);
    for (i, frame) in frames.iter().enumerate() {
        assert_eq!(frame.input, (i + 7) as f32);
    }
}

#[test]
fn v1215_history_reader_never_returns_torn_buckets() {
    let history = History::new();
    history.set_open(true);
    let mut capture = PeakCapture::new(50.0); // one sample per bucket
    let publish = |capture: &mut PeakCapture, i: u32| {
        let n = i as f32;
        capture.record_with_detector(&history, || (
            Peaks { input: n, output: n + 1.0, key: n + 2.0, gain_reduction_db: n + 3.0 }, n + 4.0,
        ));
    };
    publish(&mut capture, 0);
    std::thread::scope(|s| {
        let writer = s.spawn(move || {
            for i in 1..20_000 {
                publish(&mut capture, i);
            }
        });
        for _ in 0..250 {
            let (frames, detector) = history.snapshot_with_detector();
            assert_eq!(detector, frames.last().map(|p| p.input + 4.0));
            for p in &frames {
                assert_eq!(p.output, p.input + 1.0);
                assert_eq!(p.key, p.input + 2.0);
                assert_eq!(p.gain_reduction_db, p.input + 3.0);
            }
            assert!(frames.windows(2).all(|w| w[1].input == w[0].input + 1.0));
        }
        writer.join().unwrap();
    });
    assert_eq!(history.snapshot().last().unwrap().input, 19_999.0);
}
