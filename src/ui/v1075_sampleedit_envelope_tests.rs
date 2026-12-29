// v1075 (card t_11f2375d, sampler per-recording envelope series, UI step):
// the Edit-sample window exposes the five `env_*` runtime fields (v442) in the
// fade-row language - attack / decay / sustain / release DragValues, an
// envelope-curve combo and ONE `auto` button, all writing `ed` so the window's
// single commit home (`ed != cur`) persists + echoes + push_project's
// (HostEnv table). An UNSET field paints the AUTO value the engine will use
// (se_auto_env = the v445 rule) with an "(auto)" suffix.
//
// PINS (real clicks/typing through frame(), never re-calling the implementer):
//   * wiring: each control commits the record, echoes, and publishes to the
//     host table; a SECOND recording is never touched.
//   * auto: unset paints "(auto)"; touching a field drops ITS "(auto)";
//     `auto` restores unset (echo says so) and is a no-op when nothing is set.
//   * persistence: panel close/reopen + the record's JSON round trip.
//   * source: the section rides kit tokens (no colour literals) and the
//     shared control families.

/// Two recordings in the rack: `a.wav` starts/ends OFF zero (DC offset, so the
/// auto declick is non-zero), `b.wav` is the untouched bystander. Returns
/// (app, ctx, key_a, key_b), editor open on `a`.
fn v1075_open(tag: &str) -> (App, egui::Context, String, String) {
    let mut app = headless_app(tag);
    let samples = std::env::temp_dir().join(format!("sp-uity-{tag}")).join("samples");
    let _ = std::fs::remove_dir_all(&samples);
    std::fs::create_dir_all(&samples).unwrap();
    let off: Vec<f32> = (0..4800).map(|i| 0.5 + (i as f32 * 0.1).sin() * 0.01).collect();
    crate::audio_io::export(&samples.join("a.wav"), 48000, &off, crate::audio_io::ExportFormat::Wav).unwrap();
    v28_wav(&samples, "b.wav");
    app.rack[0].path = samples.display().to_string();
    app.rack_rescan(0);
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    let (wa, wb) = (samples.join("a.wav"), samples.join("b.wav"));
    let _ = app.ensure_asset(&wa);
    let _ = app.ensure_asset(&wb);
    let (ka, kb) = (wa.to_string_lossy().into_owned(), wb.to_string_lossy().into_owned());
    app.sample_edits.remove(&ka);
    app.sample_edits.remove(&kb);
    app.sample_edit_win = Some(ka.clone());
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    (app, ctx, ka, kb)
}

/// y of the "envelope" caption (the editor's own; echoes never equal it).
fn v1075_env_y(app: &mut App, ctx: &egui::Context) -> f32 {
    galley_centers(app, ctx, "envelope", true)
        .into_iter()
        .min_by(|a, b| a.y.total_cmp(&b.y))
        .expect("envelope caption")
        .y
}

/// Centre of the left-most galley containing `needle` on the three envelope
/// rows - anchored to the caption's y so status echoes ("env attack ...") and
/// the attack-skip row never hijack the probe.
fn v1075_at(app: &mut App, ctx: &egui::Context, needle: &str) -> egui::Pos2 {
    let env_y = v1075_env_y(app, ctx);
    galley_centers(app, ctx, needle, false)
        .into_iter()
        .filter(|p| p.y > env_y - 4.0 && p.y < env_y + 66.0)
        .min_by(|a, b| a.x.total_cmp(&b.x))
        .unwrap_or_else(|| panic!("{needle:?} galley on the envelope rows"))
}

fn v1075_type(app: &mut App, ctx: &egui::Context, needle: &str, val: &str) {
    let (_, p) = v1142_box(app, ctx, needle);
    click_pt(app, ctx, p);
    type_into_focused(app, ctx, val);
}

fn v1075_n_auto(app: &mut App, ctx: &egui::Context) -> usize {
    let env_y = v1075_env_y(app, ctx);
    galley_centers(app, ctx, "(auto)", false)
        .into_iter()
        .filter(|p| p.y > env_y - 4.0 && p.y < env_y + 66.0)
        .count()
}

fn v1075_host_clear() {
    crate::synth::set_host_envs(Arc::new(vec![]));
}

#[test]
fn v1075_env_controls_commit_echo_publish_and_stay_isolated() {
    let (mut app, ctx, ka, kb) = v1075_open("v1075wire");
    v1075_type(&mut app, &ctx, "attack", "3");
    assert_eq!(app.sample_edits[&ka].env_attack_ms, Some(3.0), "attack commits");
    assert!(app.status.contains("env attack 3.0 ms"), "attack echoes: {:?}", app.status);
    v1075_type(&mut app, &ctx, "decay", "40");
    assert_eq!(app.sample_edits[&ka].env_decay_ms, Some(40.0), "decay commits");
    assert!(app.status.contains("env decay 40.0 ms"), "decay echoes: {:?}", app.status);
    v1075_type(&mut app, &ctx, "sustain", "0.5");
    assert_eq!(app.sample_edits[&ka].env_sustain, Some(0.5), "sustain commits");
    assert!(app.status.contains("env sustain 0.50"), "sustain echoes: {:?}", app.status);
    v1075_type(&mut app, &ctx, "release", "12");
    assert_eq!(app.sample_edits[&ka].env_release_ms, Some(12.0), "release commits");
    assert!(app.status.contains("env release 12.0 ms"), "release echoes: {:?}", app.status);
    // Curve through the REAL combo (the closed button says the automatic shape is inherited).
    let cb = v1075_at(&mut app, &ctx, "curve: linear (auto)");
    click_pt(&mut app, &ctx, cb);
    let item = galley_at_last(&mut app, &ctx, "exp in").expect("env curve popup row").center();
    click_pt(&mut app, &ctx, item);
    assert_eq!(app.sample_edits[&ka].env_curve, Some(3), "curve pick lands (exp in = id 3)");
    assert!(app.status.contains("env curve \u{b7} exp in"), "curve echoes: {:?}", app.status);
    // Publish: the host table answers for THIS asset only, clamped values.
    let ia = app.assets.iter().position(|a| a.path.to_string_lossy() == ka).unwrap() as u32;
    let ib = app.assets.iter().position(|a| a.path.to_string_lossy() == kb).unwrap() as u32;
    let e = crate::synth::env_params(ia).expect("edited recording publishes");
    assert_eq!(
        (e.mask, e.attack_ms, e.decay_ms, e.sustain, e.release_ms, e.curve),
        (31, 3.0, 40.0, 0.5, 12.0, 3),
        "all five fields ride the push"
    );
    assert_eq!(crate::synth::env_params(ib), None, "the other recording stays all-auto");
    assert!(!app.sample_edits.contains_key(&kb), "no record was created for the bystander");
    v1075_host_clear();
}

#[test]
fn v1075_env_auto_values_painted_and_reset_to_auto() {
    let (mut app, ctx, ka, _kb) = v1075_open("v1075auto");
    assert_eq!(v1075_n_auto(&mut app, &ctx), 5, "all five envelope controls paint (auto)");
    // The DC-offset recording needs a real declick: the v445 rule is > 0 and
    // inside the documented caps (the editor paints exactly this value).
    let ia = app.assets.iter().position(|a| a.path.to_string_lossy() == ka).unwrap();
    let (aa, ar) = se_auto_env(&app.assets[ia].data, 48_000.0, &SampleEdit::default());
    assert!(aa > 0.0 && aa <= 5.0 && ar > 0.0 && ar <= 10.0, "offset recording needs a declick: {aa} {ar}");
    // The `auto` button is DISABLED while nothing is set: a click is a no-op.
    // RIGHT-most on the button's row: the release value's "(auto)" suffix is
    // an exact "auto" galley too and sits LEFT of the button - the first pass
    // of this pin hit the suffix and the button reset went unproven (S2).
    // RIGHT-most on the button's row: the release value's "(auto)" suffix is
    // an exact "auto" galley too and sits LEFT of the button.
    let auto_btn = |app: &mut App, ctx: &egui::Context| {
        let env_y = v1075_env_y(app, ctx);
        galley_centers(app, ctx, "auto", true)
            .into_iter()
            .filter(|p| p.y > env_y + 4.0 && p.y < env_y + 66.0)
            .max_by(|a, b| a.x.total_cmp(&b.x))
            .expect("auto button on the last envelope row")
    };
    let ab = auto_btn(&mut app, &ctx);
    click_pt(&mut app, &ctx, ab);
    assert!(!app.sample_edits.contains_key(&ka), "disabled auto does not create a record");
    // Touching fields drops THEIR (auto); the others keep theirs.
    v1075_type(&mut app, &ctx, "attack", "2");
    assert_eq!(v1075_n_auto(&mut app, &ctx), 4, "attack now explicit; four still auto");
    v1075_type(&mut app, &ctx, "sustain", "0.8");
    assert_eq!(v1075_n_auto(&mut app, &ctx), 3);
    v1075_type(&mut app, &ctx, "decay", "5");
    v1075_type(&mut app, &ctx, "release", "9");
    let cb = v1075_at(&mut app, &ctx, "curve: linear (auto)");
    click_pt(&mut app, &ctx, cb);
    let item = galley_at_last(&mut app, &ctx, "exp in").expect("curve popup row").center();
    click_pt(&mut app, &ctx, item);
    // NON-VACUITY: all five must be SET before the reset - the first pass of
    // this pin only set two, its release typing silently did not commit, and
    // the S2 sabotage (auto never clears release) stayed GREEN.
    let pre = app.sample_edits[&ka].clone();
    assert_eq!(
        (pre.env_attack_ms, pre.env_decay_ms, pre.env_sustain, pre.env_release_ms, pre.env_curve),
        (Some(2.0), Some(5.0), Some(0.8), Some(9.0), Some(3)),
        "all five env controls are set before the reset"
    );
    assert_eq!(v1075_n_auto(&mut app, &ctx), 0, "nothing paints (auto) any more");
    // `auto` (enabled now) returns ALL five fields to unset and says so.
    let ab = auto_btn(&mut app, &ctx);
    click_pt(&mut app, &ctx, ab);
    let ed = app.sample_edits.get(&ka).cloned().unwrap_or_default();
    assert_eq!(
        (ed.env_attack_ms, ed.env_decay_ms, ed.env_sustain, ed.env_release_ms, ed.env_curve),
        (None, None, None, None, None),
        "reset to auto clears every env field"
    );
    let echo = [
        app.status.contains("env attack auto"),
        app.status.contains("env decay auto"),
        app.status.contains("env sustain auto"),
        app.status.contains("env release auto"),
        app.status.contains("env curve \u{b7} auto"),
    ];
    assert_eq!(echo, [true; 5], "every field echoes as auto: {:?}", app.status);
    assert_eq!(v1075_n_auto(&mut app, &ctx), 5, "all five paint (auto) again");
    v1075_host_clear();
}

#[test]
fn v1075_env_persists_close_reopen_and_json_round_trip() {
    let (mut app, ctx, ka, _kb) = v1075_open("v1075pers");
    v1075_type(&mut app, &ctx, "release", "7");
    v1075_type(&mut app, &ctx, "decay", "25");
    app.sample_edit_win = None;
    frame(&mut app, &ctx, vec![]);
    app.sample_edit_win = Some(ka.clone());
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    let ed = app.sample_edits[&ka].clone();
    assert_eq!((ed.env_release_ms, ed.env_decay_ms), (Some(7.0), Some(25.0)), "survived the panel cycle");
    assert_eq!(
        v1075_n_auto(&mut app, &ctx),
        3,
        "reopened panel: attack, sustain and curve still auto; decay and release explicit"
    );
    // Project save/reload = the record's JSON round trip (field names are the
    // v442 contract; unset fields stay out of the file).
    let j = serde_json::to_string(&ed).unwrap();
    let back: SampleEdit = serde_json::from_str(&j).unwrap();
    assert_eq!(back, ed, "record round-trips");
    assert!(j.contains("\"env_release_ms\":7.0") && !j.contains("env_attack_ms"), "{j}");
    v1075_host_clear();
}

#[test]
fn v1075_env_section_rides_kit_chrome() {
    // Active-source audit of the v1075 section only (concat-split needles so
    // this file's own literals never satisfy the scan).
    let prod = v178_prod();
    let e0 = prod
        .find(concat!("v1075 (card t_11f2375d, sampler envelope ", "series)"))
        .expect("section marker");
    let e1 = e0
        + prod[e0..]
            // Bound the audit by the section, not the footer's wording.
            .find(concat!("// ---- End ", "sample envelope."))
            .expect("section end");
    let sec = &prod[e0..e1];
    let active: String = sec
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(active.matches(concat!("Color", "32")).count(), 0, "no colour literals: kit tokens only");
    assert_eq!(
        active.matches(concat!("kit::caption_", "cell(")).count(),
        3,
        "leading caption + its two blank alignment cells"
    );
    for call in ["attack_decay", "sustain_release", "curve", "auto"] {
        assert_eq!(active.matches(&format!("sample_envelope_controls::{call}(")).count(), 1,
            "editor delegates each envelope control to the shared renderer: {call}");
    }
    // Both surfaces delegate to one button, with enabled and disabled help.
    let call = concat!("env_apply_all_", "button(");
    assert_eq!(active.matches(call).count(), 1);
    let header = include_str!("sample_header_tools.rs");
    assert_eq!(header.lines().filter(|l| !l.trim_start().starts_with("//")
        && l.contains(call)).count(), 1);
    let renderer = prod.split_once(concat!("fn env_apply_all_", "button(")).unwrap().1;
    let renderer = renderer.split_once("\n}\n").unwrap().0;
    let renderer: String = renderer.lines().filter(|l| !l.trim_start().starts_with("//")).collect();
    assert_eq!(renderer.matches(concat!("on_hover_", "text(")).count(), 1);
    assert_eq!(renderer.matches(concat!("on_disabled_hover_", "text(")).count(), 1);
    assert!(active.contains(concat!("se_auto_", "env(&data")), "auto values come from the shared v445 rule");
}
