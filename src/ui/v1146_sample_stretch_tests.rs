// Opt in through the real picker and edit through the shared numeric control.
fn v1146_stretch_point(app: &mut App, ctx: &egui::Context, text: &str) -> egui::Pos2 {
    v589_se_texts(app, ctx, egui::vec2(1440.0, 853.0)).into_iter().rev()
        .find(|(label, _)| label == text)
        .unwrap_or_else(|| panic!("missing painted stretch control / readout: {text:?}")).1.center()
}

fn v1146_stretch_click(app: &mut App, ctx: &egui::Context, text: &str) {
    let pos = v1146_stretch_point(app, ctx, text);
    frame(app, ctx, vec![moved(pos)]);
    click_pt(app, ctx, pos);
    frame(app, ctx, vec![]);
}

fn v1146_stretch_rig(tag: &str) -> (App, egui::Context, u32, String) {
    let (mut app, ctx, id, key) = v1105_selected_sample(tag);
    app.sample_rate = 48_000;
    app.assets[id as usize].data = vec![0.0; 48_000].into();
    // A trimmed clip: the duration captions describe the whole asset.
    app.arr.tracks[0].lanes[0].clips[0].cut = 12_000;
    assert!(galley_at(&mut app, &ctx, "edited 1.00 s").is_none(), "stretch is opt-in");
    let anchor = v1105_sample_anchor(&mut app, &ctx);
    v1105_secondary_click(&mut app, &ctx, anchor);
    v1146_stretch_click(&mut app, &ctx, "Stretch");
    v1146_stretch_click(&mut app, &ctx, "Keep pitch");
    let anchor = v1105_sample_anchor(&mut app, &ctx);
    click_pt(&mut app, &ctx, anchor);
    assert!(!app.sample_edits.contains_key(&key), "showing tools does not edit the asset");
    (app, ctx, id, key)
}

fn v1146_stretch_type(app: &mut App, ctx: &egui::Context, old: &str, new: &str) {
    v1146_stretch_click(app, ctx, old);
    frame(app, ctx, vec![egui::Event::Paste(new.into())]);
    frame(app, ctx, vec![key_ev(egui::Key::Enter, egui::Modifiers::NONE), key_up(egui::Key::Enter, egui::Modifiers::NONE)]);
    frame(app, ctx, vec![]);
}

#[test]
fn v1146_sample_stretch_round_trips_between_header_and_editor() {
    let (mut app, ctx, id, key) = v1146_stretch_rig("v1146-stretch-sync");
    v1146_stretch_point(&mut app, &ctx, "source 1.00 s");
    v1146_stretch_point(&mut app, &ctx, "edited 1.00 s = source · no stretch");
    v1146_stretch_click(&mut app, &ctx, "keep pitch");
    assert!(!app.sample_edits[&key].preserve_pitch);
    assert!(app.status.contains("keep pitch off"));
    v1146_stretch_type(&mut app, &ctx, "1.00", "0.50");
    assert_eq!(app.sample_edits[&key].stretch, 0.50);
    assert_eq!(app.assets[id as usize].data.len(), 24_000);
    assert!(app.status.contains("stretch ×0.50"));
    v1146_stretch_point(&mut app, &ctx, "edited 0.50 s · stretch ×0.50");

    v1146_stretch_click(&mut app, &ctx, "Edit sample");
    assert_eq!(app.sample_edit_win.as_deref(), Some(key.as_str()));
    let (texts, _) = v592_items(&mut app, &ctx, egui::vec2(1440.0, 853.0));
    for text in ["source 1.00 s", "edited 0.50 s · stretch ×0.50", "0.50", "keep pitch"] {
        assert!(texts.iter().any(|(s, r, clip)| s == text && clip.contains(r.center())), "editor: {text}");
    }
    // The editor click must start from the header's off value, not a local default.
    v1146_stretch_click(&mut app, &ctx, "keep pitch");
    assert!(app.sample_edits[&key].preserve_pitch);
    assert!(app.status.contains("keep pitch on"));
    v1146_stretch_type(&mut app, &ctx, "0.50", "1.50");
    assert_eq!(app.sample_edits[&key].stretch, 1.50);
    let rendered_len = app.assets[id as usize].data.len();
    assert!(rendered_len > 48_000, "the larger ratio lengthens the rendered asset");
    assert!(app.status.contains("stretch ×1.50"));

    // WSOLA's frame/hop granularity need not produce exactly 72,000 samples.
    // Both surfaces report the actual rendered length, not source × ratio.
    let edited = format!("edited {:.2} s · stretch ×1.50", rendered_len as f64 / 48_000.0);
    let texts = v589_se_texts(&mut app, &ctx, egui::vec2(1440.0, 853.0));
    for text in ["source 1.00 s", &edited] {
        assert_eq!(texts.iter().filter(|(s, _)| s == text).count(), 2, "header and editor paint {text}");
    }
    assert_eq!(texts.iter().filter(|(s, _)| s == "1.50").count(), 2, "the numeric ratio is shared too");
    app.sample_edit_win = None;
    frame(&mut app, &ctx, vec![]);
    v1146_stretch_click(&mut app, &ctx, "keep pitch");
    assert!(!app.sample_edits[&key].preserve_pitch, "header read the editor's on value");
}

#[test]
fn v1146_sample_stretch_picker_preserves_the_edit() {
    let (mut app, ctx, id, key) = v1146_stretch_rig("v1146-stretch-hide");
    v1146_stretch_type(&mut app, &ctx, "1.00", "0.75");
    v1146_stretch_click(&mut app, &ctx, "keep pitch");
    let edit = app.sample_edits[&key].clone();
    assert_eq!(edit.stretch, 0.75);
    assert!(!edit.preserve_pitch);
    let audio = app.assets[id as usize].data.clone();
    // Aim at the rail between its caption and numeric box, not the knob.
    // An unguarded secondary press here would jump to a different ratio.
    let caption = v1146_stretch_point(&mut app, &ctx, "stretch");
    let box_center = v1146_stretch_point(&mut app, &ctx, "0.75");
    let rail = egui::pos2(egui::lerp(caption.x..=box_center.x, 0.75), box_center.y);
    v1105_secondary_click(&mut app, &ctx, rail);
    v1146_stretch_point(&mut app, &ctx, "sample tools");
    assert_eq!(app.sample_edits[&key], edit, "right-clicking the rail is not a ratio edit");
    v1146_stretch_click(&mut app, &ctx, "Keep pitch");
    assert!(galley_at(&mut app, &ctx, "keep pitch").is_none());
    v1146_stretch_point(&mut app, &ctx, "edited 0.75 s · stretch ×0.75");
    v1146_stretch_click(&mut app, &ctx, "Stretch");
    assert!(galley_at(&mut app, &ctx, "edited 0.75 s").is_none());
    v1146_stretch_click(&mut app, &ctx, "Keep pitch");
    v1146_stretch_click(&mut app, &ctx, "Stretch");
    assert_eq!(app.sample_edits[&key], edit);
    assert!(std::sync::Arc::ptr_eq(&audio, &app.assets[id as usize].data));
    v1146_stretch_point(&mut app, &ctx, "0.75");
    v1146_stretch_point(&mut app, &ctx, "edited 0.75 s · stretch ×0.75");
    v1146_stretch_point(&mut app, &ctx, "keep pitch");
}

#[test]
fn v1146_sample_stretch_wraps_at_the_docked_minimum() {
    let (mut app, ctx, _, _) = v1146_stretch_rig("v1146-stretch-wrap");
    for i in 0..win_count(&app) {
        if i != 3 {
            set_visible(&mut app, i, false);
        }
    }
    let min = egui::vec2(780.0, 480.0);
    v589_se_texts(&mut app, &ctx, min);
    let texts = v589_se_texts(&mut app, &ctx, min);
    let ruler = app.ruler_rect.expect("ruler painted");
    let dock_x = app.dock_rects[3][0];
    assert!(dock_x > 0.0 && dock_x < min.x, "right dock reserves width");
    let find = |label| texts.iter().find(|(s, _)| s == label)
        .unwrap_or_else(|| panic!("missing {label:?} at minimum window size")).1;
    let clip_fade = find("fade out");
    let edit_sample = find("Edit sample");
    for label in ["stretch", "1.00", "×", "source 1.00 s", "edited 1.00 s = source · no stretch", "keep pitch"] {
        let rect = find(label);
        assert!(rect.min.x >= ruler.min.x - 0.5 && rect.max.x <= dock_x + 0.5 && rect.max.y <= ruler.min.y,
            "{label:?} clipped or overlaps the dock/ruler: {rect:?}, dock={dock_x}, ruler={ruler:?}");
        assert!(!rect.intersects(clip_fade) && !rect.intersects(edit_sample), "overlap: {label:?}");
    }
}
