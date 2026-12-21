// Exercise both real Reset buttons from identical edits. Include offline
// transforms and sampler-only fields so a partial reset cannot pass.
#[test]
fn v1148_header_reset_matches_editor_without_resetting_clip_props() {
    let edit = SampleEdit {
        reverse: true,
        pingpong: true,
        pitch_cents: 200.0,
        bend_end_cents: -300.0,
        bend_shape: SeCurve::Sq,
        stretch: 1.5,
        preserve_pitch: false,
        fade_in_ms: 10.0,
        fade_out_ms: 20.0,
        loop_on: true,
        loop_end_ms: 40.0,
        attack_offset_ms: 5.0,
        tail_cut_ms: 6.0,
        env_sustain: Some(0.4),
        ..Default::default()
    };
    let mut echoes = Vec::new();
    for (from_header, tag) in [(true, "v1148-header"), (false, "v1148-editor")] {
        let (mut app, ctx, selected, key) = v1105_selected_sample(tag);
        let selected = selected as usize;
        let dir = std::env::temp_dir().join(format!("sp-uity-{tag}")).join("samples");
        v28_wav(&dir, "other.wav");
        let other = app.ensure_asset(&dir.join("other.wav")).expect("unrelated audio asset");
        assert_ne!(selected, other);
        let other_key = app.assets[other].path.to_string_lossy().into_owned();
        let pristine = app.assets[selected].data.clone();
        app.restore_sample_edits(&[(key.clone(), edit.clone()), (other_key.clone(), edit.clone())].into());
        assert_ne!(app.assets[selected].data.len(), pristine.len(), "fixture must render an altered buffer");
        let rendered = app.assets[selected].data.clone();
        let other_audio = app.assets[other].data.clone();
        let cl = &mut app.arr.tracks[0].lanes[0].clips[0];
        (cl.gain, cl.fade_in, cl.fade_out) = (0.5, 480, 960);
        // The clip sliders quantize on paint. Compare against the values
        // shown by the real strip, not the unquantized fixture input.
        frame(&mut app, &ctx, vec![]);
        let cl = app.arr.tracks[0].lanes[0].clips[0];
        let clip_values = (cl.gain, cl.fade_in, cl.fade_out);
        assert!(cl.gain != 1.0 && cl.fade_in > 0 && cl.fade_out > 0);

        let button = if from_header {
            assert!(label_center(&mut app, &ctx, "Reset sample").is_none(), "Reset sample is opt-in");
            assert!(label_center(&mut app, &ctx, "reset").is_some(), "clip-only Reset is already present");
            let anchor = v1105_sample_anchor(&mut app, &ctx);
            v1105_secondary_click(&mut app, &ctx, anchor);
            let item = label_center(&mut app, &ctx, "Reset sample").expect("Reset sample checklist entry");
            click_pt(&mut app, &ctx, item);
            assert_eq!(app.status, "Sample tools: Reset sample shown");
            click_pt(&mut app, &ctx, anchor);
            let button = label_center(&mut app, &ctx, "Reset sample").expect("Reset sample header button");
            v1105_secondary_click(&mut app, &ctx, button);
            assert!(label_center(&mut app, &ctx, "sample tools").is_some(), "RMB on Reset sample opens the picker");
            click_pt(&mut app, &ctx, anchor);
            label_center(&mut app, &ctx, "Reset sample").expect("Reset sample remains after closing the picker")
        } else {
            let open = label_center(&mut app, &ctx, "Edit sample").expect("Edit sample button");
            click_pt(&mut app, &ctx, open);
            for _ in 0..3 {
                frame(&mut app, &ctx, vec![]);
            }
            assert_eq!(app.sample_edit_win.as_deref(), Some(key.as_str()));
            // The editor paints after the header's separate, lowercase reset.
            galley_at_last(&mut app, &ctx, "reset").expect("editor reset button").center()
        };

        assert_eq!(app.sample_edits.get(&key), Some(&edit), "picker/open/RMB must not edit the sample");
        assert!(std::sync::Arc::ptr_eq(&rendered, &app.assets[selected].data));
        click_pt(&mut app, &ctx, button);
        frame(&mut app, &ctx, vec![]);
        assert!(app.pending_confirm.is_some(), "Reset asks before clearing sampler settings ({tag})");
        assert_eq!(app.sample_edits.get(&key), Some(&edit), "the prompt keeps edits until confirmation ({tag})");
        assert!(std::sync::Arc::ptr_eq(&rendered, &app.assets[selected].data), "the prompt keeps the rendered audio ({tag})");
        let confirm = v170_click_target(&mut app, &ctx, "Reset sample");
        click_pt(&mut app, &ctx, confirm);
        assert!(app.pending_confirm.is_none(), "confirmation was accepted ({tag})");
        assert!(!app.sample_edits.contains_key(&key), "all selected asset edits must return to defaults ({tag})");
        assert!(std::sync::Arc::ptr_eq(&pristine, &app.assets[selected].data), "restore the original audio ({tag})");
        let cl = app.arr.tracks[0].lanes[0].clips[0];
        assert_eq!((cl.gain, cl.fade_in, cl.fade_out), clip_values, "clip-local controls are untouched ({tag})");
        assert_eq!(app.sample_edits.get(&other_key), Some(&edit), "unrelated edits are untouched ({tag})");
        assert!(std::sync::Arc::ptr_eq(&other_audio, &app.assets[other].data), "unrelated audio is untouched ({tag})");
        assert!(app.status.contains("reset to the source sound"), "reset echo ({tag}): {}", app.status);
        echoes.push(app.status.clone());
    }
    assert_eq!(echoes[0], echoes[1], "both entry points give the same feedback");
}
