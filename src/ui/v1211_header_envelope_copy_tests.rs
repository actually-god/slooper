use super::tests::{frame, galley_at, v1105_selected_sample, v1142_click, v1142_hit};
use super::*;

fn open_picker(app: &mut App, ctx: &egui::Context, label: &str) {
    let (_, pos) = v1142_hit(app, ctx, label, true);
    frame(app, ctx, vec![egui::Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        frame(app, ctx, vec![egui::Event::PointerButton {
            pos, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE,
        }]);
    }
    frame(app, ctx, vec![]);
}

fn prompt(app: &App) -> (&'static str, String, Option<String>) {
    let ask = &app.pending_confirm.as_ref().expect("shared envelope confirmation").ask;
    assert_eq!(ask.kind, "env_apply_all");
    assert_eq!(ask.confirm_label, "Apply");
    assert_eq!(ask.title, "Apply envelope to all recordings?");
    (ask.title, ask.body.clone(), ask.note.clone())
}

#[test]
fn v1211_header_envelope_copy_uses_the_editor_verdict() {
    let (mut app, ctx, _, key) = v1105_selected_sample("v1211-envelope-copy");
    let dir = app.record_dir();
    let midi = dir.join("bystander.mid");
    let auto = dir.join("bystander.slauto");
    let empty = dir.join("empty.wav");
    let next = app.assets.len() as u32;
    app.assets.extend([
        Asset::midi(next, "MIDI bystander".into(), midi, Arc::new(crate::midipat::Pattern::new(120)), false),
        Asset::automation_asset(next + 1, "Automation bystander".into(), auto,
            Arc::new(crate::automation::Automation::flat("track.vol", 1.0, 480)), false),
        Asset::audio(next + 2, "Empty recording".into(), empty, Arc::from([]), false),
    ]);
    assert!(galley_at(&mut app, &ctx, "apply to all").is_none(), "bulk copy must be opt-in");
    open_picker(&mut app, &ctx, "sample");
    v1142_click(&mut app, &ctx, "Apply to all");
    assert_eq!(crate::config::Config::load().sample_header_tools, ["envelope_apply_all"]);
    assert!(app.status.contains("Apply to all shown"));
    super::tests::v2740_escape(&mut app, &ctx);
    v1142_click(&mut app, &ctx, "apply to all");
    assert!(app.pending_confirm.is_none(), "no eligible peer: button is disabled");

    // Even the disabled tool can open the checklist. Hiding and restoring
    // it must not bring in ADSR, Curve, or Auto as prerequisites.
    open_picker(&mut app, &ctx, "apply to all");
    v1142_click(&mut app, &ctx, "Apply to all");
    assert!(app.status.contains("Apply to all hidden"));
    assert!(galley_at(&mut app, &ctx, "apply to all").is_none());
    v1142_click(&mut app, &ctx, "Apply to all");
    super::tests::v2740_escape(&mut app, &ctx);

    let first = dir.join("target-with-edit.wav");
    let second = dir.join("target-without-edit.wav");
    let first_key = first.to_string_lossy().into_owned();
    let second_key = second.to_string_lossy().into_owned();
    app.assets.extend([
        Asset::audio(next + 3, "Target with edit".into(), first, Arc::from([0.5; 480]), false),
        Asset::audio(next + 4, "Target without edit".into(), second, Arc::from([0.5; 480]), false),
    ]);
    // Mixed explicit/auto fields: an inherited attack must clear a target's
    // explicit attack, not materialize the source's own auto ramp value.
    let envelope = SampleEdit {
        env_decay_ms: Some(40.0), env_sustain: Some(0.5), env_release_ms: Some(12.0),
        env_curve: Some(3), ..SampleEdit::default()
    };
    app.sample_edits.insert(key.clone(), SampleEdit { reverse: true, ..envelope.clone() });
    app.sample_edits.insert(first_key.clone(), SampleEdit {
        fade_in_ms: 7.0, env_attack_ms: Some(99.0), env_curve: Some(2), ..SampleEdit::default()
    });
    let before = app.sample_edits.clone();

    v1142_click(&mut app, &ctx, "Edit sample");
    assert_eq!(app.sample_edit_win.as_deref(), Some(key.as_str()));
    v1142_click(&mut app, &ctx, "apply to all");
    let editor_prompt = prompt(&app);
    assert!(editor_prompt.1.contains("2 other recordings"), "{}", editor_prompt.1);
    assert!(editor_prompt.1.contains("attack auto, decay 40.0 ms, sustain 0.50, release 12.0 ms, curve exp in"));
    v1142_click(&mut app, &ctx, "Cancel");
    app.sample_edit_win = None;

    v1142_click(&mut app, &ctx, "apply to all");
    assert_eq!(prompt(&app), editor_prompt, "header wording and eligibility match the editor");
    assert_eq!(app.sample_edits, before, "nothing is written before confirmation");
    v1142_click(&mut app, &ctx, "Cancel");
    assert!(app.pending_confirm.is_none());
    assert!(app.status.contains("nothing was applied"));
    assert_eq!(app.sample_edits, before, "Cancel leaves all assets unchanged");

    v1142_click(&mut app, &ctx, "apply to all");
    v1142_click(&mut app, &ctx, "Apply");
    assert!(app.pending_confirm.is_none());
    let mut expected = before;
    expected.insert(first_key, SampleEdit { fade_in_ms: 7.0, ..envelope.clone() });
    expected.insert(second_key, envelope);
    assert_eq!(app.sample_edits, expected, "only eligible peers receive the five envelope fields");
    assert!(app.status.contains("envelope applied to 2 other recordings"));
    crate::synth::set_host_envs(Arc::new(vec![]));
}
