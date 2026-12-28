// v1072 (card t_b0d23e4c, UI sweep settings-style-c): the MIDI MONITOR window
// wears the SAME control chrome the main GUI, SETTINGS (v1064), MIDI BINDINGS
// (v1070) and the file dialogs already share - measured on the painted frames.
//
// DRIFT FOUND (before -> after; the reference is named per row):
//   * status line: hand-spelled `.weak().small()` (+ the state colour) while
//     kit::dialog_note (v1037) owns that look -> built on dialog_note; the
//     state colour override (warn token / COL_BIND_IDLE_TXT) is unchanged.
//   * "sources auto-linked..." caption: spelled `.weak().small()` ->
//     kit::dialog_note (same swap sibling v1070 made on BINDINGS).
//   * source rows: spelled `.weak().small().monospace()` -> kit::note_mono
//     (v1064 made it for exactly this monospace note).
//   All three swaps are paint-identical (the kit constructors ARE the recipe).
// Everything else already shared its reference and is ASSERTED below:
//   * window title bar + body scroll: the shared side-window chrome.
//   * "Clear": the small_button row-action idiom (13 px label, 2 px rounding,
//     frame shorter than the 18 px full button) - relearn / x / scan / save.
//   * log + last-message rows: the ONE midi_msg_row painter (v339, law 6).
// No sliders / combos / disabled controls exist on this window.

type V1072Paint = Vec<(String, f32, egui::Color32, egui::Rect)>;

/// (text, font px, colour, rect) of every painted galley after settling, plus
/// chrome rects as ("R", corner radius, fill, rect) - the v1070 paint idiom.
fn v1072_paint(app: &mut App, ctx: &egui::Context) -> V1072Paint {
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

/// The MONITOR window at a wide float size (>= 430 px body so the sources
/// list paints) - the v1028 recipe: sibling isolation, float-out, the v305
/// writer-side rect mechanism. `seeded` = traffic + two sources; else the
/// empty-monitor warn state.
fn v1072_open(seeded: bool) -> V1072Paint {
    let ctx = egui::Context::default();
    let mut app = headless_app("v1072-monitor");
    app.show_rack = false;
    app.show_binds = false;
    app.show_mixer = false;
    app.show_midi = true;
    frame(&mut app, &ctx, vec![]);
    float_out(&mut app, 2);
    let rect = [300.0f32, 60.0, 700.0, 460.0];
    app.side_wins.monitor = rect;
    app.request_float_rect(2, rect);
    if seeded {
        v598_seed_monitor(&mut app);
    }
    v1072_paint(&mut app, &ctx)
}

fn v1072_find<'a>(v: &'a V1072Paint, text: &str) -> &'a (String, f32, egui::Color32, egui::Rect) {
    v.iter()
        .find(|(s, ..)| s == text)
        .unwrap_or_else(|| panic!("galley {text:?} not painted"))
}

/// The MIDI MONITOR window: every widget kind renders with the same font
/// size, weight, padding, rounding and tone as its main-GUI / kit reference.
#[test]
fn v1072_monitor_controls_share_one_style() {
    let ctx = egui::Context::default();
    let mut probe = headless_app("v1072-style");
    frame(&mut probe, &ctx, vec![]);
    let st = ctx.global_style();
    let weak = st.visuals.weak_text_color();
    let strong = st.visuals.strong_text_color();
    let small_px = st.text_styles[&egui::TextStyle::Small].size;
    let mono_px = st.text_styles[&egui::TextStyle::Monospace].size;
    let body_px = st.text_styles[&egui::TextStyle::Body].size;
    drop(st);

    // ---- seeded window (traffic + sources) -------------------------------
    let v = v1072_open(true);

    // title: the shared side-window header paints it (one renderer for all
    // four primary windows).
    let ti = v1072_find(&v, "MIDI MONITOR");
    assert!(ti.1 >= body_px, "title is at least body size (measured {})", ti.1);

    // status line: the kit note size; idle tone = the frozen COL_BIND_IDLE_TXT.
    let status = v
        .iter()
        .find(|(s, ..)| s.starts_with("live \u{2014} "))
        .unwrap_or_else(|| panic!("status line not painted"));
    assert_eq!(status.1, small_px, "status line is the kit note (small) size");
    assert_eq!(
        status.2,
        COL_BIND_IDLE_TXT,
        "idle status keeps the frozen v540 tone"
    );

    // sources caption: kit::dialog_note = weak small.
    let cap = v1072_find(&v, "sources auto-linked to slooper:midi_in");
    assert_eq!(cap.1, small_px, "caption is the dialog_note size");
    assert_eq!(cap.2, weak, "caption wears the shared weak tone");

    // source rows: kit::note_mono = the weak tone in the monospace family.
    for src in ["Launchpad Pro MK3", "nanoKONTROL2"] {
        let r = v1072_find(&v, src);
        assert_eq!(r.1, mono_px, "{src}: note_mono resolves the Monospace size");
        assert_eq!(r.2, weak, "{src}: note_mono wears the shared weak tone");
    }

    // "Clear": the small_button row-action idiom - 13 px label, 2 px
    // rounding, a frame shorter than the 18 px full button.
    let cl = v1072_find(&v, "Clear");
    assert_eq!(cl.1, body_px, "Clear keeps the 13 px body label");
    let c = cl.3.center();
    let fr = v
        .iter()
        .filter(|(s, _, _, r)| {
            s == "R" && r.contains(c) && r.width() < 400.0 && r.height() < 30.0
        })
        .map(|(_, rad, _, r)| (*rad, *r))
        .min_by(|a, b| a.1.area().total_cmp(&b.1.area()))
        .unwrap_or_else(|| panic!("Clear: no button frame"));
    assert_eq!(fr.0, 2.0, "Clear: 2 px button rounding");
    assert!(fr.1.height() < 18.0, "Clear is the SMALL button variant: {}", fr.1.height());

    // log rows: ONE painter - the same size family for every row's event name
    // (midi_msg_row, law 6); the prominent last-message name is the strong one.
    let names: Vec<_> = v
        .iter()
        .filter(|(s, ..)| s == "Note On" || s == "Control Change")
        .collect();
    assert!(names.len() >= 3, "log rows + last row painted: {}", names.len());
    assert!(
        names.iter().all(|n| n.1 == mono_px),
        "every event name rides the one monospace row painter"
    );
    assert!(
        names.iter().any(|n| n.2 == strong),
        "the prominent last-message name is the strong tone"
    );

    // ---- empty window: the warn state wears the ONE warning token ---------
    let w = v1072_open(false);
    let warn = w
        .iter()
        .find(|(s, ..)| s.starts_with("no MIDI source linked"))
        .unwrap_or_else(|| panic!("warn status not painted"));
    assert_eq!(warn.1, small_px, "warn status is the kit note size");
    assert_eq!(
        warn.2,
        crate::kit::active_palette().warn,
        "warn state wears kit's warning-indicator token"
    );
}

/// Law 6/7 source pin: the MONITOR surface spells NO twin of the shared
/// chrome - captions ride kit::dialog_note / kit::note_mono, no raw colour
/// literal. Needles are concat-split so this file's own literals cannot
/// satisfy them.
#[test]
fn v1072_monitor_uses_the_kit_chrome() {
    let ui = include_str!("../ui.rs");
    let prod = &ui[..ui.find("\nmod tests").unwrap_or(ui.len())];
    let i = prod.find("fn monitor_inner(").expect("monitor_inner not found");
    let j = prod[i..]
        .find("\nfn settings_panel(")
        .map(|k| i + k)
        .expect("settings_panel not found after monitor_inner");
    let region = &prod[i..j];
    let flat: String = region.chars().filter(|c| !c.is_whitespace()).collect();

    assert_eq!(
        flat.matches(concat!(".weak()", ".small()")).count(),
        0,
        "notes ride kit::dialog_note / kit::note_mono - no spelled-out twin"
    );
    assert_eq!(
        region.matches(concat!("kit::dialog_", "note(")).count(),
        2,
        "status line + sources caption ride kit::dialog_note"
    );
    assert_eq!(
        region.matches(concat!("kit::note_", "mono(")).count(),
        1,
        "source rows ride kit::note_mono"
    );
    assert!(
        !region.contains("Color32"),
        "no one-off tone literal in the monitor surface (law 7/8)"
    );
}
