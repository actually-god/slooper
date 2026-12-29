// Drive both surfaces through frames; give the clip its own nonzero fades so
// an accidental write to the clip cannot look like a shared asset edit.
#[test]
fn v1140_sample_fades_share_time_and_curve_without_touching_clip_fades() {
    let (mut app, ctx, _, key) = v1105_selected_sample("v1140-fades");
    // The clip sliders quantize to 5 ms; seed exactly representable values
    // at a real sample rate so idle rendering cannot round the fixture.
    app.sample_rate = 48_000;
    let clip = &mut app.arr.tracks[0].lanes[0].clips[0];
    (clip.fade_in, clip.fade_out) = (480, 720);

    assert!(galley_at(&mut app, &ctx, "sample fade in").is_none());
    assert!(galley_at(&mut app, &ctx, "sample fade out").is_none());
    let anchor = v1105_sample_anchor(&mut app, &ctx);
    v1105_secondary_click(&mut app, &ctx, anchor);
    let item = v1140_text(&mut app, &ctx, "Sample fade in").center();
    click_pt(&mut app, &ctx, item);
    assert!(galley_at(&mut app, &ctx, "sample fade in").is_some());
    assert!(galley_at(&mut app, &ctx, "sample fade out").is_none(), "separate picker entries");
    let item = v1140_text(&mut app, &ctx, "Sample fade out").center();
    click_pt(&mut app, &ctx, item);
    assert!(app.status.contains("Sample fade out shown"));
    click_pt(&mut app, &ctx, anchor);
    frame(&mut app, &ctx, vec![]);
    assert!(!app.sample_edits.contains_key(&key), "visibility never edits the sample");
    let clip = app.arr.tracks[0].lanes[0].clips[0];
    assert_eq!((clip.fade_in, clip.fade_out), (480, 720));

    let assert_edit = |app: &App, want: &SampleEdit, echo: &str| {
        assert_eq!(app.sample_edits.get(&key), Some(want), "both fades have independent asset values");
        let clip = app.arr.tracks[0].lanes[0].clips[0];
        assert_eq!((clip.fade_in, clip.fade_out), (480, 720), "clip-local fades stay independent");
        assert!(app.status.starts_with("sample edit: ") && app.status.contains(echo), "{}", app.status);
    };
    let mut want = SampleEdit::default();
    v1140_type_ms(&mut app, &ctx, "sample fade in", "0 ms", "18");
    want.fade_in_ms = 18.0;
    assert_edit(&app, &want, "fade in 18 ms");
    v1140_pick_curve(&mut app, &ctx, "sample fade in", "sine", "log");
    want.fade_in = SeCurve::Log;
    assert_edit(&app, &want, "fade in 18 ms \u{b7} log");
    v1140_type_ms(&mut app, &ctx, "sample fade out", "0 ms", "26");
    want.fade_out_ms = 26.0;
    assert_edit(&app, &want, "fade out 26 ms");
    v1140_pick_curve(&mut app, &ctx, "sample fade out", "sine", "flat");
    want.fade_out = SeCurve::Flat;
    assert_edit(&app, &want, "fade out 26 ms \u{b7} flat");

    let edit = v1140_text(&mut app, &ctx, "Edit sample").center();
    click_pt(&mut app, &ctx, edit);
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    assert_eq!(app.sample_edit_win.as_deref(), Some(key.as_str()));
    // Probe then change the time and curve read from the editor's actual row.
    v1140_type_ms(&mut app, &ctx, "fade in", "18 ms", "22");
    want.fade_in_ms = 22.0;
    assert_edit(&app, &want, "fade in 22 ms \u{b7} log");
    v1140_pick_curve(&mut app, &ctx, "fade in", "log", "linear");
    want.fade_in = SeCurve::Linear;
    assert_edit(&app, &want, "fade in 22 ms \u{b7} linear");
    v1140_type_ms(&mut app, &ctx, "fade out", "26 ms", "31");
    want.fade_out_ms = 31.0;
    assert_edit(&app, &want, "fade out 31 ms \u{b7} flat");
    v1140_pick_curve(&mut app, &ctx, "fade out", "flat", "exp");
    want.fade_out = SeCurve::Exp;
    assert_edit(&app, &want, "fade out 31 ms \u{b7} exp");

    app.sample_edit_win = None;
    v1140_fade_field(&mut app, &ctx, "sample fade in", "22 ms");
    v1140_fade_field(&mut app, &ctx, "sample fade in", "curve: linear");
    let ms = v1140_fade_field(&mut app, &ctx, "sample fade out", "31 ms");
    v1140_fade_field(&mut app, &ctx, "sample fade out", "curve: exp");
    v1105_secondary_click(&mut app, &ctx, ms);
    let item = v1140_text(&mut app, &ctx, "Sample fade out").center();
    click_pt(&mut app, &ctx, item);
    assert!(app.status.contains("Sample fade out hidden"));
    assert!(galley_at(&mut app, &ctx, "sample fade out").is_none());
    assert!(galley_at(&mut app, &ctx, "sample fade in").is_some());
    assert_eq!(app.sample_edits.get(&key), Some(&want), "right-click and hide do not edit the sample");
    let clip = app.arr.tracks[0].lanes[0].clips[0];
    assert_eq!((clip.fade_in, clip.fade_out), (480, 720));
}

#[test]
fn v1167_closed_fade_curve_labels_fit_both_surfaces_at_minimum_width() {
    let (mut app, ctx, _, key) = v1105_selected_sample("v1167-fade-curve-label");
    app.sample_rate = 48_000;
    app.sample_header_tools.extend(["fade-in".into(), "fade-out".into()]);
    let view = egui::vec2(780.0, 480.0); // Main window's minimum inner size.
    let check = |app: &mut App, captions: [&str; 2]| {
        assert!(!ctx.any_popup_open(), "the curve labels must be visible at rest");
        let text = v1140_fade_galleys_at(app, &ctx, view, vec![]);
        for label in captions {
            // The editor paints after the underlying clip controls; use its
            // last matching caption. The header captions say "sample fade".
            let caption = text.iter().rev().find(|(s, _)| s == label)
                .unwrap_or_else(|| panic!("missing visible fade caption {label:?}")).1;
            let on_row = |r: egui::Rect| {
                r.min.x >= caption.max.x && (r.center().y - caption.center().y).abs() <= 4.0
            };
            let ms = text.iter().find(|(s, r)| on_row(*r) && (s.ends_with(" ms") || s.trim() == "ms"))
                .unwrap_or_else(|| panic!("{label}: missing visible ms field on the fade row")).1;
            // The narrowest header has no room for both: the picker then
            // takes the next line, still in full.
            let below = |r: egui::Rect| r.min.x >= caption.min.x - 1.0
                && (0.0..=crate::kit::CLIP_ROW_H).contains(&(r.min.y - caption.max.y));
            assert!(text.iter().any(|(s, r)| s == "curve: linear" && (on_row(*r) && r.min.x > ms.max.x || below(*r))),
                "{label}: missing fully visible closed curve label with ms; texts: {text:?}");
        }
    };
    // The longest shape name and widest allowed time exercise the existing
    // composite width. No pointer input is sent on either surface.
    app.sample_edits.insert(key.clone(), SampleEdit {
        fade_in: SeCurve::Linear, fade_out: SeCurve::Linear,
        fade_in_ms: 60_000.0, fade_out_ms: 60_000.0,
        ..SampleEdit::default()
    });
    for _ in 0..5 {
        v1140_fade_galleys_at(&mut app, &ctx, view, vec![]);
    }
    check(&mut app, ["sample fade in", "sample fade out"]);
    app.sample_edit_win = Some(key);
    // At the height floor the editor already scrolls vertically (v596).
    // Scroll its own body, then inspect the fades with the pointer gone.
    let mut anchor = None;
    for _ in 0..5 {
        let text = v1140_fade_galleys_at(&mut app, &ctx, view, vec![]);
        anchor = text.iter().find(|(s, _)| s.starts_with("Edits apply live")).map(|(_, r)| r.center());
    }
    let anchor = anchor.expect("visible sample editor intro");
    for _ in 0..5 {
        v1140_fade_galleys_at(&mut app, &ctx, view, vec![moved(anchor), egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -2000.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        }]);
    }
    v1140_fade_galleys_at(&mut app, &ctx, view, vec![egui::Event::PointerGone]);
    check(&mut app, ["fade in", "fade out"]);
}

fn v1140_fade_galleys(app: &mut App, ctx: &egui::Context) -> Vec<(String, egui::Rect)> {
    v1140_fade_galleys_at(app, ctx, egui::vec2(1440.0, 853.0), vec![])
}

fn v1140_fade_galleys_at(app: &mut App, ctx: &egui::Context, size: egui::Vec2, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
    let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    let raw = egui::RawInput {
        screen_rect: Some(viewport),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let text = out.shapes.iter().filter_map(|shape| {
        let egui::epaint::Shape::Text(t) = &shape.shape else { return None };
        let rect = t.galley.rect.translate(t.pos.to_vec2());
        (!t.galley.elided && shape.clip_rect.intersect(viewport).expand(0.5).contains_rect(rect))
            .then(|| (t.galley.text().to_owned(), rect))
    }).collect();
    drop(ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point));
    out.textures_delta.clear();
    text
}

fn v1140_text(app: &mut App, ctx: &egui::Context, needle: &str) -> egui::Rect {
    v1140_fade_galleys(app, ctx).into_iter().rev().find(|(t, _)| t == needle)
        .unwrap_or_else(|| panic!("missing visible galley {needle:?}")).1
}

fn v1140_fade_field(app: &mut App, ctx: &egui::Context, label: &str, value: &str) -> egui::Pos2 {
    let text = v1140_fade_galleys(app, ctx);
    let caption = text.iter().rev().find(|(s, _)| s == label).expect(label).1;
    // Paint order selects the editor caption over the homonymous clip label;
    // row geometry distinguishes fade in/out even when both values are equal.
    // DragValue uses separate galleys for its numeric value and suffix.
    let numeric = value.strip_suffix(" ms");
    let on_row = |r: egui::Rect| r.min.x >= caption.max.x && (r.center().y - caption.center().y).abs() <= 4.0;
    let field = text.iter().filter(|(s, r)| on_row(*r) && (s == value || numeric == Some(s.as_str())))
        .min_by(|(_, a), (_, b)| a.min.x.total_cmp(&b.min.x))
        .unwrap_or_else(|| panic!("{label}: missing {value:?} to the right of {caption:?}; row: {:?}",
            text.iter().filter(|(_, r)| on_row(*r)).collect::<Vec<_>>()));
    if numeric.is_some() && field.0 != value {
        assert!(text.iter().any(|(s, r)| s.trim() == "ms" && on_row(*r)
            && (r.min.x - field.1.max.x).abs() <= 2.0), "{label} has millisecond units");
    }
    field.1.center()
}

fn v1140_type_ms(app: &mut App, ctx: &egui::Context, label: &str, before: &str, typed: &str) {
    let target = v1140_fade_field(app, ctx, label, before);
    click_pt(app, ctx, target);
    frame(app, ctx, vec![]);
    frame(app, ctx, vec![egui::Event::Text(typed.to_owned())]);
    let mods = egui::Modifiers::NONE;
    frame(app, ctx, vec![key_ev(egui::Key::Enter, mods), key_up(egui::Key::Enter, mods)]);
    frame(app, ctx, vec![]);
}

fn v1140_pick_curve(app: &mut App, ctx: &egui::Context, label: &str, before: &str, pick: &str) {
    let target = v1140_fade_field(app, ctx, label, &format!("curve: {before}"));
    click_pt(app, ctx, target);
    frame(app, ctx, vec![]);
    let option = v1140_text(app, ctx, pick).center();
    click_pt(app, ctx, option);
    frame(app, ctx, vec![]);
}
