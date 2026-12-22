use super::*;
use crate::testing_alloc::allocs_during;

#[test]
fn v1184_preview_metronome_reuses_pcm_buffer_at_marker() {
    let mut app = tests::headless_app("v1184-preview-pcm");
    app.sample_rate = 48_000;
    let mut pat = Pattern::new(120);
    pat.len_ticks = 7 * PPQ as u32;
    let marker = 1;
    let lead = pat.ticks_to_samples(marker, app.sample_rate) as usize;

    // Warm the default synth and retain the zero-marker click as a phase
    // reference. No notes, so the preview contains only the metronome.
    app.metro_on = true;
    let zero = app.render_pattern_preview_from(&pat, 0).expect("warm preview");
    assert!(lead > 0 && zero[lead].abs() > 0.01, "marker must land inside a click");

    let mut dry = None;
    app.metro_on = false;
    let dry_allocs = allocs_during(|| dry = app.render_pattern_preview_from(&pat, marker));
    let dry = dry.expect("dry preview");
    let mut wet = None;
    app.metro_on = true;
    let wet_allocs = allocs_during(|| wet = app.render_pattern_preview_from(&pat, marker));
    let wet = wet.expect("preview with click");

    assert_eq!(wet.len(), dry.len());
    assert!(dry.iter().all(|&sample| sample == 0.0), "no click with metro off");
    assert_eq!(&wet[..32], &zero[lead..lead + 32], "click starts at the marker's phase");
    eprintln!("v1184: {dry_allocs} dry / {wet_allocs} wet allocations ({} PCM samples)", wet.len());
    assert_eq!(wet_allocs, dry_allocs, "layering the click adds no PCM allocations");
}
