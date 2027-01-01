// v1064 (card t_b407654f, UI sweep settings-style): the SETTINGS window wears
// the SAME control chrome the main GUI and the file dialogs already share -
// measured on the painted frames at the default 1440x853.
//
// DRIFT FOUND (before -> after; the reference is named per row):
//   * section headings: the INPUTS / OUTPUTS port lists and the MIDI DEVICES
//     list re-spelled `RichText::new(t).strong()` while `settings_sect` owned
//     the in-panel heading -> ONE `kit::section_title` (body size strong; zero
//     px/tone change - it IS the settings_sect recipe, now shared).
//   * notes: 24 hand-spelled `.weak().small()` recipes across the panel, the
//     io-health rows and both port lists -> `kit::dialog_note` (the v1037
//     weak-9 px note the file dialogs already share).
//   * mono captions: the disabled-device card ids and the remote port names
//     spelled `.weak().small().monospace()` -> `kit::note_mono` (same tone and
//     size as dialog_note, monospace family only - no new tone, law 8).
//   * text boxes: the search / latency / preview / folder / mcp-port boxes
//     were bare `TextEdit::singleline` cells -> `kit::dialog_field` (the v1037
//     19 px row; monospace only for the numeric boxes, as v1037 set).
//   * the interface-scale slider was a bare default Slider -> the kit clip-
//     properties cell (`add_sized` CLIP_SLIDER_W x CLIP_SLIDER_H +
//     `trailing_fill(true)`), the main GUI's slider idiom (ui.rs clip props).
//   * the SETTINGS heading rides `kit::dialog_title` (the v1037 18 px strong
//     chrome) instead of a bare `ui.heading(RichText::new(..).strong())`.
// Buttons / checkboxes / combos already shared the default egui chrome with
// the main GUI (label, 2 px rounding, 18 px tall) - asserted below so
// they stay that way.

type V1064Paint = Vec<(String, f32, egui::Color32, egui::Rect)>;

/// (text, font px, colour, rect) of every painted galley after settling; plus
/// chrome rects as ("R", corner radius, fill, rect) - the v1037 paint idiom.
fn v1064_paint(app: &mut App, ctx: &egui::Context) -> V1064Paint {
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
                    if r.rect.width() > 20.0 && r.rect.width() < 450.0 =>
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

fn v1064_open() -> (V1064Paint, egui::Context) {
    let ctx = egui::Context::default();
    let mut app = headless_app("v1064-settings");
    app.show_settings = true;
    (v1064_paint(&mut app, &ctx), ctx)
}

fn v1064_find<'a>(v: &'a V1064Paint, text: &str) -> &'a (String, f32, egui::Color32, egui::Rect) {
    v.iter()
        .find(|(s, ..)| s == text)
        .unwrap_or_else(|| panic!("galley {text:?} not painted"))
}

/// The SETTINGS window: every widget kind renders with the same font size,
/// weight, padding, rounding and tone as its main-GUI / file-dialog reference.
#[test]
fn v1064_settings_controls_share_one_style() {
    let (v, ctx) = v1064_open();
    let st = ctx.global_style().visuals.clone();

    // ---- title: the 18 px STRONG heading (kit::dialog_title = file-dialog chrome)
    let t = v1064_find(&v, "SETTINGS");
    assert_eq!(t.1, 18.0, "SETTINGS title is the 18 px heading");
    assert_eq!(
        t.2,
        st.strong_text_color(),
        "SETTINGS title is STRONG like the file dialogs"
    );

    // ---- section headings: STRONG (kit::section_title == the settings_sect idiom)
    for head in ["MONITORING", "ASSET PREVIEW", "PROJECTS"] {
        let h = v1064_find(&v, head);
        assert_eq!(h.1, crate::kit::TEXT_BODY_PX, "{head}: section heading is the body size");
        assert_eq!(
            h.2,
            st.strong_text_color(),
            "{head}: section heading is STRONG - one section_title, no twin"
        );
    }

    // ---- notes: weak small (kit::dialog_note), never a spelled-out twin
    for note in ["Scales the whole interface; applied live.", "visible panels:"] {
        let n = v1064_find(&v, note);
        assert_eq!(n.1, crate::kit::TEXT_SMALL_PX, "{note:?}: note is the small style");
        assert_eq!(n.2, st.weak_text_color(), "{note:?}: note wears the weak tone");
    }

    // ---- text boxes: the ONE 19 px dialog_field row (reference: SAVE PROJECT
    // name box, v1037) - the search box is proportional body size.
    let sb = v1064_find(&v, "search settings\u{2026}");
    assert_eq!(sb.1, crate::kit::TEXT_BODY_PX, "search box text is the body size");
    let bx = st.extreme_bg_color;
    let c = sb.3.center();
    let box_h = v
        .iter()
        .filter(|(s, _, fill, r)| s == "R" && *fill == bx && r.contains(c))
        .map(|(.., r)| r.height())
        .next()
        .unwrap_or_else(|| panic!("no search-box fill rect"));
    assert!(
        (box_h - 19.0).abs() < 1.0,
        "search box is the {box_h} px dialog_field row (~19)"
    );

    // ---- buttons: identical chrome to the main GUI (label, 2 px
    // rounding, 18 px tall frame - the v1037 button contract)
    for btn in ["Apply", "Browse\u{2026}"] {
        let b = v1064_find(&v, btn);
        assert_eq!(b.1, crate::kit::TEXT_BODY_PX, "{btn}: button label is body size");
        let c = b.3.center();
        let fr = v
            .iter()
            .filter(|(s, _, _, r)| s == "R" && r.contains(c) && r.width() < 400.0 && r.height() < 30.0)
            .map(|(_, rad, _, r)| (*rad, *r))
            .min_by(|a, b| a.1.area().total_cmp(&b.1.area()))
            .unwrap_or_else(|| panic!("{btn}: no button frame"));
        assert_eq!(fr.0, 2.0, "{btn}: frame rounding is the 2 px button chrome");
        assert_eq!(fr.1.height(), 18.0, "{btn}: frame is 18 px tall");
    }

    // ---- checkboxes: the body label (the main-GUI checkbox idiom)
    let cb = v1064_find(&v, "asset rack");
    assert_eq!(cb.1, crate::kit::TEXT_BODY_PX, "checkbox label is the body size");

    // ---- the interface-scale slider: the kit clip-properties cell - track
    // band + trailing fill in the selected-chip token (ui.rs clip props paint
    // the same pair; the bare default slider had no trailing fill).
    let val = v1064_find(&v, "1.00");
    assert_eq!(val.1, crate::kit::TEXT_BODY_PX, "scale slider value is the body size");
    let track = v
        .iter()
        .filter(|(s, _, _, r)| {
            s == "R" && (r.height() - 8.0).abs() < 0.5 && r.width() > 95.0 && r.width() < 105.0
        })
        .count();
    assert!(track >= 1, "scale slider paints the kit track band");
    // the selected chip's fill == the slider's trailing-fill token (one accent)
    let chip = v1064_find(&v, "all").3.center();
    let chip_fill = v
        .iter()
        .filter(|(s, _, _, r)| s == "R" && r.contains(chip) && r.height() > 10.0)
        .map(|(_, _, fill, _)| *fill)
        .next()
        .unwrap_or_else(|| panic!("no selected-chip fill"));
    let trail = v
        .iter()
        .filter(|(s, _, fill, r)| {
            s == "R"
                && *fill == chip_fill
                && (r.height() - 8.0).abs() < 0.5
                && r.width() > 20.0
                && r.width() < 60.0
        })
        .count();
    assert!(
        trail >= 1,
        "scale slider carries the trailing fill in the accent token, like the clip-properties slider"
    );
}

/// Law 6/7 source pin: the settings surface spells NO twin of the shared
/// chrome, and the kit constructors it rides add no new tone (law 8). Needles
/// are concat-split so this file's own literals cannot satisfy them.
#[test]
fn v1064_settings_use_the_kit_chrome() {
    let ui = crate::ui::ui_src();
    let kit = include_str!("../kit.rs");
    let prod = &ui[..ui.find("\nmod tests").unwrap_or(ui.len())];

    // the shared constructors: section_title = strong body text; note_mono =
    // the dialog_note recipe + the monospace family; neither forks a tone.
    let body = |src: &str, name: &str| {
        let i = src.find(name).unwrap_or_else(|| panic!("{name} missing"));
        let j = i + src[i..].find("\n}\n").unwrap();
        src[i..j].to_string()
    };
    let sect = body(kit, concat!("pub(crate) fn section_", "title("));
    assert!(
        sect.contains(".strong()") && !sect.contains("Color32") && !sect.contains(".size("),
        "section_title = strong body, no new tone/size: {sect}"
    );
    let mono = body(kit, concat!("pub(crate) fn note_", "mono("));
    assert!(
        mono.contains(".weak().small()") && mono.contains(".monospace()") && !mono.contains("Color32"),
        "note_mono = dialog_note recipe + monospace family, no new tone: {mono}"
    );

    // per settings-window function: no spelled-out weak+small note pair (the
    // multi-line `.weak()\n.small()` split counts after whitespace flattening),
    // no raw TextEdit cell.
    let seg = |a: &str, b: &str| {
        let i = prod.find(a).unwrap_or_else(|| panic!("{a} not found"));
        let j = prod[i..]
            .find(b)
            .map(|k| i + k)
            .unwrap_or_else(|| panic!("{b} not found"));
        prod[i..j].to_string()
    };
    let fns = [
        ("io_health_rows", seg("fn io_health_rows(", "fn port_list(")),
        ("port_list", seg("fn port_list(", "fn port_list_lr(")),
        ("port_list_lr", seg("fn port_list_lr(", "fn fit_mono(")),
        ("settings_panel", seg("fn settings_panel(", "fn settings_sect(")),
        ("settings_sect", seg("fn settings_sect(", "fn per_track_binding_home(")),
    ];
    for (name, s) in fns.iter() {
        let flat: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        assert_eq!(
            flat.matches(concat!(".weak()", ".small()")).count(),
            0,
            "{name}: notes ride kit::dialog_note / kit::note_mono"
        );
        assert_eq!(
            s.matches(concat!("TextEdit::", "singleline")).count(),
            0,
            "{name}: boxes ride kit::dialog_field"
        );
    }

    // the scale slider rides the kit clip-slider cell (main-GUI idiom).
    let sp = &fns[3].1;
    assert_eq!(
        sp.matches(concat!("kit::CLIP_SLIDER_", "W")).count(),
        1,
        "scale slider is the kit clip-slider cell"
    );
    assert_eq!(sp.matches("trailing_fill").count(), 1, "scale slider carries the trailing fill");

    // the shared constructors are adopted across the settings surface.
    assert_eq!(
        prod.matches(concat!("kit::section_", "title(")).count(),
        10,
        "INPUTS + OUTPUTS port lists, MIDI DEVICES, settings_sect, the MIXER CHAIN header (v1078), the SYNTHS picker's two headers (v1084), the sampler and drum-kit headings (v1098), the sample editor's Pitch bend group header (v1103)"
    );
    assert_eq!(
        prod.matches(concat!("kit::note_", "mono(")).count(),
        4,
        "disabled-device ids + the two port lists + the MIDI MONITOR source rows (v1072)"
    );
}