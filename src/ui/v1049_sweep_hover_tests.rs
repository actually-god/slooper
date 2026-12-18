//! v1049 (card t_f94e8b7f, copy-audit follow-up from t_758d69ae): the roll
//! hint's HOVER must name the legacy-glide case the sweep ALSO removes.
//!
//! The sweep commit path (`sweep_step`'s bend-lane branch -> `roll_delete_glide`
//! -> `pat.bend_segs.remove`) deletes legacy glide segments whenever the
//! stroke crosses the legacy glide lane, and the status echo has always
//! reported them ("deleted N note(s) + G glide(s)"). USAGE.md documents the
//! real behavior ("In the legacy glide strip the same sweep deletes glides"),
//! so the DOC stands; the hover — "sweeps every note the pointer crosses
//! away" alone — understated the effect and could cost a user their strip
//! glides without expecting it. This pin locks the corrected clause.
//!
//! Method = source pin in the `v105_dead_lane_state_gone` shape: read the
//! owning file, keep ONLY the production region (split at the tests module),
//! scan ACTIVE (non-comment) lines. The pin lives in a SPLIT file, so its
//! own literals are not in the scanned file — the self-match vacuity trap
//! cannot fire; the active-line filter still rejects a comment echo.

#[test]
fn v1049_sweep_hover_names_the_legacy_glide_case() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/ui.rs"))
        .expect("own source");
    let prod = src
        .split("\nmod tests {")
        .next()
        .expect("tests module boundary");
    let hits = prod
        .lines()
        .filter(|l| {
            let t = l.trim_start();
            !t.starts_with("//")
                && t.contains("Shift+right-DRAG sweeps every note the pointer crosses away")
                && t.contains("(plus any glides it crosses in the legacy glide lane)")
        })
        .count();
    assert_eq!(
        hits, 1,
        "the roll hint hover must state the sweep's legacy-glide case exactly once \
         (found {hits} active line(s) in the production region)"
    );
}