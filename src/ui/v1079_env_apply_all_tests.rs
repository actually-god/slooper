// v1079 (card t_9a17215d, sampler envelope series, apply-all step): the Edit-
// sample window's envelope section gets ONE `apply to all` button that copies
// THIS recording's envelope (curve shape AND attack/decay/sustain/release)
// onto every other audio recording - behind the STANDARD confirmation
// (kit::confirm via pending_confirm, the v170 seam; no new modal).
//
// PINS (real clicks through frame(), never re-calling the implementer):
//   * cancel: popup names the count + values; Cancel changes nothing.
//   * apply: every other recording gets all five fields, the source keeps its
//     own, targets' non-envelope edits survive, the host table publishes,
//     the status echo names the count.
//   * single recording: the button is disabled - no popup.
//   * source: the section stays on the standard seam (no twin modal).

/// v1075_open's pair + a third recording `c.wav`; `b` carries an unrelated
/// edit (fade-in) AND stale explicit env fields so overwrite is observable.
fn v1079_open(tag: &str) -> (App, egui::Context, String, String, String) {
    let (mut app, ctx, ka, kb) = v1075_open(tag);
    let samples = std::path::PathBuf::from(&ka).parent().unwrap().to_path_buf();
    v28_wav(&samples, "c.wav");
    let wc = samples.join("c.wav");
    let _ = app.ensure_asset(&wc);
    let kc = wc.to_string_lossy().into_owned();
    app.sample_edits.remove(&kc);
    app.sample_edits.insert(
        kb.clone(),
        SampleEdit {
            fade_in_ms: 12.0,
            env_decay_ms: Some(99.0),
            env_curve: Some(2),
            ..Default::default()
        },
    );
    frame(&mut app, &ctx, vec![]);
    (app, ctx, ka, kb, kc)
}

fn v1079_set_source(app: &mut App, ctx: &egui::Context) {
    v1075_type(app, ctx, "attack ", "3");
    v1075_type(app, ctx, "decay ", "40");
    v1075_type(app, ctx, "sustain ", "0.5");
    v1075_type(app, ctx, "release ", "12");
    let cb = v1075_at(app, ctx, "curve: linear (auto)");
    click_pt(app, ctx, cb);
    let item = galley_at_last(app, ctx, "exp in").expect("env curve popup row").center();
    click_pt(app, ctx, item);
}

type Five = (Option<f32>, Option<f32>, Option<f32>, Option<f32>, Option<u8>);

fn v1079_five(e: &SampleEdit) -> Five {
    (e.env_attack_ms, e.env_decay_ms, e.env_sustain, e.env_release_ms, e.env_curve)
}

#[test]
fn v1079_apply_all_cancel_changes_nothing() {
    let (mut app, ctx, ka, kb, kc) = v1079_open("v1079cancel");
    v1079_set_source(&mut app, &ctx);
    let before_b = app.sample_edits[&kb].clone();
    let btn = v1075_at(&mut app, &ctx, "apply to all");
    click_pt(&mut app, &ctx, btn);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(
        app.pending_confirm.as_ref().map(|c| c.ask.kind),
        Some("env_apply_all"),
        "the button raises the STANDARD confirmation"
    );
    let body = app.pending_confirm.as_ref().unwrap().ask.body.clone();
    assert!(body.contains("2 other recordings"), "popup names the count: {body}");
    assert!(
        body.contains("attack 3.0 ms")
            && body.contains("decay 40.0 ms")
            && body.contains("sustain 0.50")
            && body.contains("release 12.0 ms")
            && body.contains("exp in"),
        "popup names the values that will be written: {body}"
    );
    assert!(body.contains("overwritten"), "popup says what is overwritten: {body}");
    for needle in ["Apply envelope to all recordings?", "Apply", "Cancel"] {
        assert!(v170_text_painted(&mut app, &ctx, needle), "popup paints {needle:?}");
    }
    // Nothing moved before the verdict.
    assert_eq!(app.sample_edits[&kb], before_b, "no write before the verdict");
    let cancel = v170_click_target(&mut app, &ctx, "Cancel");
    click_pt(&mut app, &ctx, cancel);
    frame(&mut app, &ctx, vec![]);
    assert!(app.pending_confirm.is_none(), "Cancel closes the popup");
    assert_eq!(app.sample_edits[&kb], before_b, "Cancel leaves the target byte-identical");
    assert!(!app.sample_edits.contains_key(&kc), "Cancel creates no record for the third recording");
    assert!(app.status.contains("nothing was applied"), "Cancel echoes: {:?}", app.status);
    assert_eq!(app.sample_edits[&ka].env_decay_ms, Some(40.0), "the source keeps its envelope");
    v1075_host_clear();
}

#[test]
fn v1079_apply_all_writes_every_recording_and_publishes() {
    let (mut app, ctx, ka, kb, kc) = v1079_open("v1079apply");
    v1079_set_source(&mut app, &ctx);
    let want = v1079_five(&app.sample_edits[&ka]);
    assert_eq!(
        want,
        (Some(3.0), Some(40.0), Some(0.5), Some(12.0), Some(3)),
        "non-vacuity: all five source fields are set"
    );
    let btn = v1075_at(&mut app, &ctx, "apply to all");
    click_pt(&mut app, &ctx, btn);
    frame(&mut app, &ctx, vec![]);
    let ok = v170_click_target(&mut app, &ctx, "Apply");
    click_pt(&mut app, &ctx, ok);
    frame(&mut app, &ctx, vec![]);
    assert!(app.pending_confirm.is_none(), "Apply closes the popup");
    assert_eq!(v1079_five(&app.sample_edits[&kb]), want, "existing target overwritten (stale decay/curve replaced)");
    assert_eq!(v1079_five(&app.sample_edits[&kc]), want, "recording with no edit gets the envelope");
    assert_eq!(app.sample_edits[&kb].fade_in_ms, 12.0, "the target's own fade survives");
    assert_eq!(v1079_five(&app.sample_edits[&ka]), want, "source keeps its envelope");
    for k in [&ka, &kb, &kc] {
        let i = app.assets.iter().position(|a| a.path.to_string_lossy() == k.as_str()).unwrap() as u32;
        let e = crate::synth::env_params(i).expect("recording published");
        assert_eq!(
            (e.mask, e.attack_ms, e.decay_ms, e.sustain, e.release_ms, e.curve),
            (31, 3.0, 40.0, 0.5, 12.0, 3),
            "host table carries the envelope for {k}"
        );
    }
    assert!(
        app.status.contains("envelope applied to 2 other recordings"),
        "Apply echoes the count: {:?}",
        app.status
    );
    // An all-auto source returns every target's explicit fields to auto, and a
    // target left with no other edit drops its record entirely.
    let env = EnvCopy { attack_ms: None, decay_ms: None, sustain: None, release_ms: None, curve: None };
    app.do_env_apply_all(std::path::Path::new(&ka), &env);
    assert_eq!(
        v1079_five(&app.sample_edits[&kb]),
        (None, None, None, None, None),
        "auto source clears the target's explicit fields"
    );
    assert_eq!(app.sample_edits[&kb].fade_in_ms, 12.0, "fade still survives the auto write");
    assert!(!app.sample_edits.contains_key(&kc), "a target left identity drops its record");
    v1075_host_clear();
}

#[test]
fn v1079_apply_all_disabled_with_a_single_recording() {
    let (mut app, ctx, ka, kb) = v1075_open("v1079solo");
    let ib = app.assets.iter().position(|a| a.path.to_string_lossy() == kb.as_str()).unwrap();
    app.remove_asset_at(ib);
    frame(&mut app, &ctx, vec![]);
    let others = app
        .assets
        .iter()
        .filter(|a| a.path.to_string_lossy() != ka.as_str() && a.pattern.is_none() && a.automation.is_none())
        .count();
    assert_eq!(others, 0, "non-vacuity: no other audio recording remains");
    let btn = v1075_at(&mut app, &ctx, "apply to all");
    click_pt(&mut app, &ctx, btn);
    frame(&mut app, &ctx, vec![]);
    assert!(app.pending_confirm.is_none(), "disabled button raises nothing");
    v1075_host_clear();
}

#[test]
fn v1079_apply_all_rides_the_standard_confirm_seam() {
    let prod = v178_prod();
    let a = prod.find(concat!("fn request_env_apply_", "all(")).expect("request fn");
    let b = a + prod[a..].find(concat!("fn do_env_apply_", "all(")).expect("do fn");
    let sec: String = prod[a..b]
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(sec.matches(concat!("kind: \"env_apply_", "all\"")).count(), 1, "standard ConfirmAsk");
    assert_eq!(sec.matches(concat!("Color", "32")).count(), 0, "kit tokens only");
    assert_eq!(sec.matches(concat!("egui::Win", "dow::new(")).count(), 0, "no hand-rolled modal");
    let d = prod.find(concat!("fn do_env_apply_", "all(")).expect("do fn");
    let body = &prod[d..d + prod[d..].find("\n    }\n").unwrap()];
    assert_eq!(body.matches(concat!("self.push_", "project();")).count(), 1, "publishes once");
    assert_eq!(
        prod.matches(concat!("ConfirmEffect::EnvApply", "All { src, env } =>")).count(),
        1,
        "one Yes dispatch"
    );
}
