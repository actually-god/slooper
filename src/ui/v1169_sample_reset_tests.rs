fn v1169_sample_reset_flow(tag: &str, edit: SampleEdit, asks: bool) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    let key = v63_open_editor(&mut app, &ctx, tag);
    let wav = PathBuf::from(&key);
    let source_bytes = std::fs::read(&wav).expect("source WAV");
    let pristine = app.assets[0].data.clone();
    app.sample_edits.insert(key.clone(), edit.clone());
    app.se_apply(&key);
    let edited = app.assets[0].data.clone();
    let click_reset = |app: &mut App| {
        let reset = v170_click_target(app, &ctx, "reset");
        click_pt(app, &ctx, reset);
        frame(app, &ctx, vec![]);
    };
    click_reset(&mut app);
    assert_eq!(app.pending_confirm.is_some(), asks, "Reset prompts only for sampler settings");
    if asks {
        assert!(v170_text_painted(&mut app, &ctx, "Reset sample?"));
        assert!(v170_text_painted(&mut app, &ctx, "sampler settings"));
        assert!(v170_text_painted(&mut app, &ctx, "source file stays unchanged"));
        assert_eq!(app.sample_edits.get(&key), Some(&edit), "asking does not discard edits");
        let cancel = v170_click_target(&mut app, &ctx, "Cancel");
        click_pt(&mut app, &ctx, cancel);
        assert!(app.pending_confirm.is_none(), "Cancel closes the dialog");
        assert_eq!(app.sample_edits.get(&key), Some(&edit), "Cancel keeps the settings");
        assert!(Arc::ptr_eq(&app.assets[0].data, &edited), "Cancel keeps the rendered buffer");
        assert_eq!(std::fs::read(&wav).unwrap(), source_bytes);
        assert!(app.status.contains("nothing was reset"), "cancel echo: {}", app.status);

        click_reset(&mut app);
        assert!(app.pending_confirm.is_some(), "Cancel does not suppress the next warning");
        let accept = v170_click_target(&mut app, &ctx, "Reset sample");
        click_pt(&mut app, &ctx, accept);
        assert!(app.pending_confirm.is_none(), "accept closes the dialog");
    }
    assert!(!app.sample_edits.contains_key(&key), "reset clears the edit record");
    assert!(Arc::ptr_eq(&app.assets[0].data, &pristine), "reset restores the source buffer");
    assert!(app.status.contains("reset to the source sound"), "reset echo: {}", app.status);
    assert_eq!(std::fs::read(&wav).unwrap(), source_bytes, "the source WAV stays unchanged");
}

#[test]
fn v1169_reset_confirms_an_explicit_sampler_envelope() {
    v1169_sample_reset_flow("v1169env", SampleEdit { env_attack_ms: Some(0.0), ..Default::default() }, true);
}

#[test]
fn v1169_reset_confirms_saved_sampler_bounds_even_with_loop_off() {
    v1169_sample_reset_flow("v1169region", SampleEdit { loop_end_ms: 50.0, ..Default::default() }, true);
}

#[test]
fn v1169_reset_keeps_audio_only_edits_prompt_free() {
    v1169_sample_reset_flow("v1169audio", SampleEdit { reverse: true, ..Default::default() }, false);
}
