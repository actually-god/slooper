// v1070 (card t_1eafaaad, UI sweep settings-style-b): the MIDI BINDINGS window
// wears the SAME control chrome the main GUI, SETTINGS (v1064) and the file
// dialogs already share - measured on the painted frames at the default
// 1440x853.
//
// DRIFT FOUND (before -> after; the reference is named per row):
//   * notes: the top caption and the "bound controls" caption hand-spelled the
//     `.weak().small()` recipe while kit::dialog_note (v1037) owns that look
//     -> ONE constructor (zero px/tone change - dialog_note IS the recipe;
//     sibling v1064 did the same swap on SETTINGS).
// Everything else already shared its reference and is ASSERTED below so it
// stays that way:
//   * window title bar + body scroll: the shared side-window chrome (v594 /
//     v1028) - one renderer for all four windows.
//   * search row: target_search_inline - the shared search box renderer
//     (v584/v597), so the two surfaces cannot drift.
//   * target combo: default ComboBox chrome (the v1064 SETTINGS contract).
//   * "bind knob…": STRONG primary-action label on the default 18 px /
//     2 px button chrome (kit::dialog_primary's weight family).
//   * row labels: body; "relearn" / "×": the small_button row
//     action idiom - label, trimmed padding (chain-row, plugin-folder and
//     search-clear × all wear it).

type V1070Paint = Vec<(String, f32, egui::Color32, egui::Rect)>;

/// (text, font px, colour, rect) of every painted galley after settling; plus
/// chrome rects as ("R", corner radius, fill, rect) - the v1037/v1064 paint
/// idiom.
fn v1070_paint(app: &mut App, ctx: &egui::Context) -> V1070Paint {
    let mut v = Vec::new();
    for _ in 0..4 {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1440.0, 853.0),
            )),
            time: Some(test_time()),
            ..Default::default()
        };
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
        v.clear();
        for cs in out.shapes.iter() {
            match &cs.shape {
                egui::epaint::Shape::Text(t) => {
                    let g = t.galley.rect;
                    let r = egui::Rect::from_min_max(
                        t.pos + g.min.to_vec2(),
                        t.pos + g.max.to_vec2(),
                    );
                    let f = &t.galley.job.sections[0].format;
                    v.push((t.galley.text().trim().to_string(), f.font_id.size, f.color, r));
                }
                egui::epaint::Shape::Rect(r)
                    if r.rect.width() > 6.0 && r.rect.width() < 450.0 =>
                {
                    v.push(("R".into(), r.corner_radius.nw as f32, r.fill, r.rect));
                }
                _ => {}
            }
        }
        let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        drop(prims);
        out.textures_delta.clear();
    }
    v
}

/// The BINDINGS window at its default float size - the v1028 recipe: sibling
/// isolation, float-out, the v305 writer-side rect mechanism, six seeded
/// bindings. Returns the paint plus the LIVE window rect (the pivot
/// re-apply class lets the position drift a little).
fn v1070_open() -> (V1070Paint, egui::Context, [f32; 4]) {
    let ctx = egui::Context::default();
    let mut app = headless_app("v1070-bindings");
    app.show_rack = false;
    app.show_midi = false;
    app.show_mixer = false;
    app.show_binds = true;
    frame(&mut app, &ctx, vec![]);
    float_out(&mut app, 1);
    let rect = [620.0f32, 60.0, 780.0, 460.0];
    app.side_wins.binds = rect;
    app.request_float_rect(1, rect);
    v598_seed_binds(&mut app);
    let v = v1070_paint(&mut app, &ctx);
    (v, ctx, app.side_wins.binds)
}

fn v1070_find<'a>(v: &'a V1070Paint, text: &str) -> &'a (String, f32, egui::Color32, egui::Rect) {
    v.iter()
        .find(|(s, ..)| s == text)
        .unwrap_or_else(|| panic!("galley {text:?} not painted"))
}

/// The MIDI BINDINGS window: every widget kind renders with the same font
/// size, weight, padding, rounding and tone as its main-GUI / kit reference.
#[test]
fn v1070_bindings_controls_share_one_style() {
    let (v, ctx, win) = v1070_open();
    let st = ctx.global_style().visuals.clone();
    let wr =
        egui::Rect::from_min_size(egui::pos2(win[0], win[1]), egui::vec2(win[2], win[3]))
            .expand(4.0);

    // ---- window title: the shared side-window header paints it (v594 chrome;
    // the reference is the other three windows' titles - one renderer).
    let ti = v1070_find(&v, "MIDI BINDINGS");
    assert!(
        ti.1 >= crate::kit::TEXT_BODY_PX,
        "title is at least body size (measured {})",
        ti.1
    );

    // ---- notes: weak small (kit::dialog_note, the v1037 recipe v1064 adopted
    // on SETTINGS) - never a spelled-out twin.
    for note in [
        "project value bindings \u{b7} always linked to the main GUI",
        "bound controls",
    ] {
        let n = v1070_find(&v, note);
        assert_eq!(n.1, crate::kit::TEXT_SMALL_PX, "{note:?}: note is the small style");
        assert_eq!(n.2, st.weak_text_color(), "{note:?}: note wears the weak tone");
    }

    // ---- the primary action: STRONG on the default button chrome
    // (2 px rounding, 18 px tall - the v1037/v1064 button contract; the strong
    // weight is kit::dialog_primary's primary-action convention).
    let b = v1070_find(&v, "bind knob\u{2026}");
    assert_eq!(b.1, crate::kit::TEXT_BODY_PX, "bind knob…: button label is body size");
    assert_eq!(
        b.2,
        st.strong_text_color(),
        "bind knob…: STRONG like the primary-action chrome"
    );
    let c = b.3.center();
    let fr = v
        .iter()
        .filter(|(s, _, _, r)| {
            s == "R" && r.contains(c) && r.width() < 400.0 && r.height() < 30.0
        })
        .map(|(_, rad, _, r)| (*rad, *r))
        .min_by(|a, b| a.1.area().total_cmp(&b.1.area()))
        .unwrap_or_else(|| panic!("bind knob…: no button frame"));
    assert_eq!(fr.0, 2.0, "bind knob…: frame rounding is the 2 px button chrome");
    assert_eq!(fr.1.height(), 18.0, "bind knob…: frame is 18 px tall");

    // ---- the target combo: default chrome, body size selected text.
    let cb = v
        .iter()
        .find(|(s, ..)| s.starts_with("bind to > "))
        .unwrap_or_else(|| panic!("combo selected text not painted"));
    assert_eq!(cb.1, crate::kit::TEXT_BODY_PX, "combo text is the body size");

    // ---- the search row: the shared target_search_inline renderer (the
    // automation manager rides the same fn) - hint on the ~19 px row.
    let sb = v1070_find(&v, "filter binding target");
    assert_eq!(sb.1, crate::kit::TEXT_BODY_PX, "search hint is the body size");
    let bx = st.extreme_bg_color;
    let sc = sb.3.center();
    let box_h = v
        .iter()
        .filter(|(s, _, fill, r)| s == "R" && *fill == bx && r.contains(sc))
        .map(|(.., r)| r.height())
        .next()
        .unwrap_or_else(|| panic!("no search-box fill rect"));
    assert!(
        (box_h - 19.0).abs() < 1.5,
        "search box is the {box_h} px singleline row (~19)"
    );

    // ---- row labels: body (the main-GUI row size).
    let row = v
        .iter()
        .find(|(s, ..)| s.contains("> T1 ") && !s.starts_with("bind to"))
        .unwrap_or_else(|| panic!("no bound-control row label painted"));
    assert_eq!(row.1, crate::kit::TEXT_BODY_PX, "row label is the body size");

    // ---- the row actions: the small_button idiom (chain-row, plugin-folder and
    // search-clear × all wear it). egui's `small_button` trims the frame's
    // vertical padding only - the label stays the body size (measured; a
    // first draft of this pin assumed 9 px and the painted frame corrected it).
    // Every relearn and every × inside the window: body size, 2 px rounding, and ONE
    // shared frame height (the small variant, shorter than the 18 px full button).
    let frame_of = |r: &egui::Rect| {
        v.iter()
            .filter(|(s, _, _, f)| {
                s == "R" && f.contains(r.center()) && f.width() < 400.0 && f.height() < 30.0
            })
            .map(|(_, rad, _, f)| (*rad, *f))
            .min_by(|a, b| a.1.area().total_cmp(&b.1.area()))
    };
    let mut learns = 0;
    let mut kills = 0;
    let mut heights: Vec<f32> = Vec::new();
    for (s, px, _, r) in v.iter() {
        if (s == "relearn" || s == "\u{00d7}") && wr.contains(r.center()) {
            assert_eq!(*px, crate::kit::TEXT_BODY_PX, "row action {s:?} keeps the body label");
            let fr = frame_of(r).unwrap_or_else(|| panic!("{s:?}: no button frame"));
            assert_eq!(fr.0, 2.0, "row action {s:?}: 2 px button rounding");
            heights.push(fr.1.height());
            if s == "relearn" {
                learns += 1;
            } else {
                kills += 1;
            }
        }
    }
    assert_eq!(learns, 6, "six seeded bindings each paint a relearn");
    assert_eq!(kills, 6, "six seeded bindings each paint a ×");
    let h0 = heights[0];
    assert!(
        heights.iter().all(|h| (h - h0).abs() < 0.5),
        "relearn and × share ONE frame height: {heights:?}"
    );
    assert!(
        h0 < 18.0,
        "the row actions are the SMALL button variant (< the 18 px full button), measured {h0}"
    );
}

/// Law 6/7 source pin: the MIDI BINDINGS surface spells NO twin of the shared
/// chrome - the notes ride kit::dialog_note, no one-off tone literal, no bare
/// text box. Needles are concat-split so this file's own literals cannot
/// satisfy them.
#[test]
fn v1070_bindings_use_the_kit_chrome() {
    let ui = crate::ui::ui_src();
    let prod = &ui[..ui.find("\nmod tests").unwrap_or(ui.len())];

    // the region: the body wrapper + the inner body (the window surface this
    // card scopes; the shared header/scroll live outside it by design).
    let i = prod
        .find("fn value_binds_body(")
        .expect("value_binds_body not found");
    let j = prod[i..]
        .find("\nimpl App {")
        .map(|k| i + k)
        .expect("impl App not found after value_binds_body");
    let region = &prod[i..j];
    let flat: String = region.chars().filter(|c| !c.is_whitespace()).collect();

    assert_eq!(
        flat.matches(concat!(".weak()", ".small()")).count(),
        0,
        "notes ride kit::dialog_note - no spelled-out twin"
    );
    assert_eq!(
        region.matches(concat!("kit::dialog_", "note(")).count(),
        2,
        "the top caption + 'bound controls' both ride kit::dialog_note"
    );
    assert!(
        !region.contains("Color32"),
        "no one-off tone literal in the bindings surface (law 7/8)"
    );
    assert_eq!(
        region.matches(concat!("TextEdit::", "singleline")).count(),
        0,
        "the window's only text box is the shared search renderer"
    );
}