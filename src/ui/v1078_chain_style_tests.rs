// v1078 (card t_23749165, UI sweep panels-style-a): the MIXER CHAIN window
// wears the SAME control chrome the main GUI, SETTINGS (v1064), MIDI BINDINGS
// (v1070), MIDI MONITOR (v1072) and the file dialogs (v1037) already share -
// measured on the painted frames at the default 1440x853.
//
// DRIFT FOUND (before -> after; the reference is named per row):
//   * notes: the latency readout, the row-status labels, the combo popup
//     notes, the folder notes and the footer hand-spelled the `.weak().small()`
//     recipe (the danger rows `.color(danger).small()`) while kit::dialog_note
//     (v1037) owns that look -> ALL notes ride ONE constructor; the danger
//     colour override is unchanged (v1072 did the same swap on MONITOR, v1070
//     on BINDINGS). Zero px/tone change - dialog_note IS the recipe.
//   * warning: the "rustc is not on PATH" label wore a bare Color32::YELLOW
//     one-off literal (law 7) while the main GUI's warning labels wear
//     kit::legible(visuals, active_palette().warn) (v513 - the xruns label);
//     v513_status_label_tone_clears_3to1 pins the tone's 3:1 floor on both
//     panels. The synth-picker twin of the warning (42485) is a sibling
//     surface - out of this card's scope.
//   * header: "Chain (top = first):" re-spelled RichText::new(..).strong()
//     while kit::section_title (v1064) owns that look -> one constructor
//     (zero px change; v1064's global count retargeted 4->5 in this commit).
//   * folder path box: raw TextEdit::singleline + desired_width -> kit::
//     dialog_field (v1037), the same widget it builds (zero px change).
// Everything else already shared its reference and is ASSERTED below:
//   * window title bar + body scroll: the shared side-window chrome (v594/
//     v1028; the v1071 shared scroll).
//   * slot tag "[fx]": the stock ui.monospace idiom - the ONE site in ui.rs;
//     no kit monospace body token exists, kept (asserted 13 px).
//   * row name button: frameless Button, strong when loaded / weak when
//     inert (the v25/v80 honesty idiom), 13 px.
//   * "on"/"mute": the small_button row-action idiom + the reserved 38 px
//     slot (v32/v80 - the v80 contract pin owns the word pair).
//   * "x" remove: the small_button row-action idiom (the v1070 family).
//   * "Add template"/"Browse..."/"Apply"/"Rescan"/"Rescan Plugins": the
//     plain window-action button chrome (13 px label, 18 px frame, 2 px
//     rounding) - the side-window chrome buttons' own idiom (v35 R5).
//   * "+ effect"/"+ VST plugin": default ComboBox chrome (the v1070 contract).
//   * arrows: the drawn-arrow helper (glyph law - vector-painted, v80).
//   * the failed-script stem: weak 13 px monospace - a row identity, not a
//     note (note_mono is the 9 px note family); kept.
// No sliders exist on this window.

type V1078Paint = Vec<(String, f32, egui::Color32, egui::Rect)>;

/// (text, font px, colour, rect) of every painted galley inside the chain
/// window after settling, plus chrome rects as ("R", corner radius, fill,
/// rect) - the v1070/v1072 paint idiom, window-clipped (v1071's outer rect).
fn v1078_paint(app: &mut App, ctx: &egui::Context, outer: egui::Rect) -> V1078Paint {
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
                    if !outer.expand(2.0).contains_rect(r) {
                        continue;
                    }
                    let f = &t.galley.job.sections[0].format;
                    v.push((t.galley.text().trim().to_string(), f.font_id.size, f.color, r));
                }
                egui::epaint::Shape::Rect(r)
                    if r.rect.width() > 6.0
                        && r.rect.width() < 450.0
                        && outer.expand(2.0).contains_rect(r.rect) =>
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

fn v1078_rows() -> Vec<ChainRow> {
    [
        ("compressor", false),
        ("compressor", true),
        ("v1078_missing_fx", false),
    ]
    .iter()
    .map(|(stem, bypass)| ChainRow::Script {
        stem: (*stem).into(),
        params: Vec::new(),
        bypass: *bypass,
        sc_srcs: 0,
        sc_duck_amount: 0.0,
        sc_last_amount: 0.0,
    })
    .collect()
}

/// Open the chain window (track 0) at a wide float rect (everything paints,
/// no scroll needed) with the given slot rows. The loaded-script seed is the
/// v74 fixture recipe: the stock seed may not have placed the script in the
/// sandbox, so write it and rescan.
fn v1078_open(tag: &str, rows: Vec<ChainRow>) -> V1078Paint {
    let ctx = egui::Context::default();
    let mut app = headless_app(tag);
    app.vst_scanned = true;
    // The real default sits beside the test binary; a long checkout path
    // pushed the path box's text out of the window and out of this paint.
    app.fx_dir_edit = "/v1078/effects".into();
    if app.fx_registry.desc("compressor").is_none() {
        let dir = app.fx_registry.dir().to_path_buf();
        std::fs::write(dir.join("compressor.rs"), include_str!("../../effects/compressor.rs"))
            .unwrap();
        app.rescan_fx();
    }
    app.fx_rows[0] = rows;
    app.open_chain_window(0);
    frame(&mut app, &ctx, vec![]);
    let kind = DynKind::Chain(0);
    let at = app
        .dyn_wins
        .iter()
        .position(|d| d.kind == kind)
        .expect("chain registered");
    let rect = [30.0f32, 40.0, 950.0, 780.0];
    // v305: the STORE is the source of truth - write both, as a writer does.
    app.dyn_wins[at].rect = rect;
    app.request_float_rect(4 + at, rect);
    let w = app.dyn_wins[at].rect;
    assert!(
        (w[2] - rect[2]).abs() <= 2.0 && (w[3] - rect[3]).abs() <= 2.0,
        "the forced rect landed: live {w:?} vs requested {rect:?}"
    );
    let outer =
        egui::Rect::from_min_size(egui::pos2(w[0], w[1]), egui::vec2(w[2], w[3]));
    v1078_paint(&mut app, &ctx, outer)
}

fn v1078_find<'a>(v: &'a V1078Paint, text: &str) -> &'a (String, f32, egui::Color32, egui::Rect) {
    v.iter()
        .find(|(s, ..)| s == text)
        .unwrap_or_else(|| panic!("galley {text:?} not painted"))
}

/// The button frame under a galley: the smallest chrome rect containing its
/// centre (the v1070/v1072 idiom).
fn v1078_frame_of(v: &V1078Paint, g: &(String, f32, egui::Color32, egui::Rect)) -> (f32, egui::Rect) {
    let c = g.3.center();
    v.iter()
        .filter(|(s, _, _, r)| {
            s == "R" && r.contains(c) && r.width() < 400.0 && r.height() < 30.0
        })
        .map(|(_, rad, _, r)| (*rad, *r))
        .min_by(|a, b| a.1.area().total_cmp(&b.1.area()))
        .unwrap_or_else(|| panic!("{:?}: no button frame", g.0))
}

/// The MIXER CHAIN window: every widget kind renders with the same font
/// size, weight, padding, rounding and tone as its main-GUI / kit reference.
#[test]
fn v1078_chain_controls_share_one_style() {
    let ctx = egui::Context::default();
    let mut probe = headless_app("v1078-style");
    frame(&mut probe, &ctx, vec![]);
    let st = ctx.global_style();
    let weak = st.visuals.weak_text_color();
    let strong = st.visuals.strong_text_color();
    let small_px = st.text_styles[&egui::TextStyle::Small].size;
    let body_px = st.text_styles[&egui::TextStyle::Body].size;
    let mono_px = st.text_styles[&egui::TextStyle::Monospace].size;
    drop(st);

    let v = v1078_open("v1078-chain", v1078_rows());
    if std::env::var("V1078_DUMP").is_ok() {
        for (t, px, c, r) in &v {
            eprintln!("V1078DUMP {t:?} px={px} c={c:?} r={r:?}");
        }
    }

    // header: kit::section_title = 13 px STRONG (the SETTINGS contract).
    let hd = v1078_find(&v, "Chain (top = first):");
    assert_eq!(hd.1, body_px, "section header is the body size");
    assert_eq!(hd.2, strong, "section header wears the strong tone");

    // slot tags: the stock monospace idiom, 13 px (one per row).
    let tags: Vec<_> = v.iter().filter(|(s, ..)| s.starts_with("[fx")).collect();
    assert_eq!(tags.len(), 3, "every row paints its tag");
    assert!(tags.iter().all(|t| t.1 == mono_px), "the tag is monospace text");

    // row names: loaded+live = strong, bypassed or inert = weak (the v25/v80
    // honesty pair). Both Compressor rows paint the display name; the y
    // order is the chain order (row 0 active, row 1 bypassed).
    let names: Vec<_> = v.iter().filter(|(s, ..)| s == "Compressor").collect();
    assert_eq!(names.len(), 2, "both loaded rows paint their name");
    let mut names = names;
    names.sort_by(|a, b| a.3.min.y.total_cmp(&b.3.min.y));
    assert_eq!(names[0].1, body_px, "row name is the 13 px body size");
    assert_eq!(names[0].2, strong, "a live loaded row name is strong");
    assert_eq!(names[1].2, weak, "a BYPASSED row name dims to weak (v80)");
    let miss = v1078_find(&v, "v1078_missing_fx");
    assert_eq!(miss.1, body_px, "the inert row name keeps the body size");
    assert_eq!(miss.2, weak, "an inert row name is weak (v25/v80)");

    // status notes: kit::dialog_note = weak 9 px.
    for note in ["click to open controls", "muted — audio passes through"] {
        let n = v1078_find(&v, note);
        assert_eq!(n.1, small_px, "{note:?}: the kit note size");
        assert_eq!(n.2, weak, "{note:?}: the shared weak tone");
    }
    // the danger failure note: same kit note, the palette danger override.
    let dang = v1078_find(&v, "× script missing (Rescan effects below)");
    assert_eq!(dang.1, small_px, "the failure note is the kit note size");
    assert_eq!(
        dang.2,
        crate::kit::active_palette().danger,
        "the failure note wears the palette danger token"
    );

    // "on"/"mute" + the remove "×": the small_button row-action idiom -
    // 13 px label, 2 px rounding, a frame shorter than the 18 px full button.
    let mut smalls: Vec<&(String, f32, egui::Color32, egui::Rect)> =
        v.iter().filter(|(s, ..)| s == "on" || s == "mute" || s == "×").collect();
    smalls.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        smalls.iter().map(|s| s.0.as_str()).collect::<Vec<_>>(),
        vec!["mute", "on", "on", "×", "×", "×"],
        "row actions painted: bypass label + two live labels + three removes"
    );
    for b in &smalls {
        assert_eq!(b.1, body_px, "{:?}: the row action keeps the 13 px label", b.0);
        let fr = v1078_frame_of(&v, b);
        assert_eq!(fr.0, 2.0, "{:?}: 2 px button rounding", b.0);
        assert!(
            fr.1.height() < 18.0,
            "{:?} is the SMALL button variant: {}",
            b.0,
            fr.1.height()
        );
    }

    // window-action buttons: the plain chrome - 13 px label, 18 px frame,
    // 2 px rounding (the side-window chrome buttons' own idiom).
    for label in ["Add template", "Browse…", "Apply", "Rescan", "Rescan Plugins"] {
        let b = v1078_find(&v, label);
        assert_eq!(b.1, body_px, "{label}: the 13 px body label");
        let fr = v1078_frame_of(&v, b);
        assert_eq!(fr.0, 2.0, "{label}: 2 px button rounding");
        assert_eq!(fr.1.height(), 18.0, "{label}: the full 18 px chrome");
    }

    // combos: default chrome, 13 px body text (the v1070 contract).
    for label in ["+ effect", "+ VST plugin"] {
        let c = v1078_find(&v, label);
        assert_eq!(c.1, body_px, "{label}: default ComboBox chrome = body size");
    }

    // row captions: 13 px body regular (the v1070 row-label contract); a
    // plain label paints with the fallback-colour sentinel (resolved at
    // paint time), so only the size is asserted.
    for label in ["Effects folder (Rust scripts):", "Plugin folders:"] {
        let c = v1078_find(&v, label);
        assert_eq!(c.1, body_px, "{label}: the 13 px body size");
    }

    // folder path box: kit::dialog_field = the default 13 px TextEdit cell.
    let pb = v
        .iter()
        .find(|(s, ..)| s.ends_with("effects"))
        .unwrap_or_else(|| panic!("effects-folder path box not painted"));
    assert_eq!(pb.1, body_px, "the path box is the 13 px body size");

    // ---- the empty chain: the note rides the same kit constructor ----
    let e = v1078_open("v1078-empty", vec![]);
    let emp = v1078_find(&e, "(chain empty — add an effect or a plugin below)");
    assert_eq!(emp.1, small_px, "the empty note is the kit note size");
    assert_eq!(emp.2, weak, "the empty note wears the shared weak tone");
}

/// Law 6/7 source pin: the CHAIN surface spells NO twin of the shared
/// chrome - notes ride kit::dialog_note, the header kit::section_title, the
/// path box kit::dialog_field, the warning the kit warn tone, no raw colour
/// literal. Needles are concat-split so this file's own literals cannot
/// satisfy them.
#[test]
fn v1078_chain_uses_the_kit_chrome() {
    let ui = crate::ui::ui_src();
    let prod = &ui[..ui.find("\nmod tests").unwrap_or(ui.len())];
    let region = |a: &str, b: &str| {
        let i = prod.find(a).unwrap_or_else(|| panic!("{a} not found"));
        let j = prod[i..]
            .find(b)
            .map(|k| i + k)
            .unwrap_or_else(|| panic!("{b} not found after {a}"));
        &prod[i..j]
    };
    // v3690: the add dropdowns draw their rows in chain_windows.rs.
    let chain = [region("fn chain_win_body(", "fn arrow_button("), include_str!("chain_windows.rs")].concat();
    let flat: String = chain.chars().filter(|c| !c.is_whitespace()).collect();

    assert_eq!(
        flat.matches(concat!(".weak()", ".small()")).count(),
        0,
        "chain notes ride kit::dialog_note - no spelled-out twin"
    );
    assert_eq!(
        flat.matches(concat!(".small()", ".weak()")).count(),
        0,
        "no reversed-order spelled-out twin either"
    );
    assert_eq!(
        flat.matches(concat!("kit::dialog_", "note(")).count(),
        15,
        "every chain note rides the ONE constructor"
    );
    assert_eq!(
        flat.matches(concat!("kit::section_", "title(")).count(),
        1,
        "the slot-list header rides kit::section_title"
    );
    assert_eq!(
        flat.matches(concat!("kit::dialog_", "field(")).count(),
        1,
        "the folder path box rides kit::dialog_field"
    );
    assert_eq!(
        flat.matches(concat!("TextEdit::", "singleline")).count(),
        0,
        "the chain surface carries no raw text-box twin"
    );
    assert_eq!(
        flat.matches(concat!("active_palette()", ".warn")).count(),
        1,
        "the rustc warning wears the kit warn tone (v513 idiom)"
    );
    assert!(
        !chain.contains("Color32"),
        "no one-off tone literal in the chain surface (law 7/8)"
    );
    assert_eq!(
        flat.matches("ui.monospace(").count(),
        1,
        "the slot tag keeps the stock monospace idiom (the ONE site)"
    );

    // the shared plugin-folders block (paints inside this window): its notes
    // ride the same constructor (the monospace path rows keep their family).
    let folders = region("fn plugin_folders_block(", "\n/// The toolbar row above the timeline");
    let fflat: String = folders.chars().filter(|c| !c.is_whitespace()).collect();
    assert_eq!(
        fflat.matches(concat!(".weak()", ".small()")).count(),
        0,
        "the shared folder block's notes ride kit::dialog_note"
    );
    assert_eq!(
        fflat.matches(concat!("kit::dialog_", "note(")).count(),
        3,
        "system folder paths (v1084) + the system-folders note + the vst scan note"
    );
}
