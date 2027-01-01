// v1037 (card t_7132832b, UI sweep dialogs-misc-style): the small dialogs /
// popups wear ONE control chrome - measured on the painted frames at the
// default 1440x853.
//
// DRIFT FOUND (before -> after; reference = the file dialogs SAVE PROJECT /
// EXPORT and the window menu, plus the main GUI's text boxes):
//   * window titles: Rename asset / New sub-folder / Set value / value menu /
//     Learn knob / palette / drums notice / Instance routing painted 18 px
//     REGULAR, the file dialogs + window menu 18 px STRONG -> `kit::dialog_title`.
//   * text boxes: Rename / New sub-folder / Set value were `add_sized` 22 px
//     monospace cells, the SAVE PROJECT name box is a 19 px proportional box
//     -> `kit::dialog_field` (19 px; monospace only for the numeric Set value).
//   * notes: Learn knob's first hint was italic, its siblings plain; Instance
//     routing's 'none reported' / empty-state / legend hints -> `kit::dialog_note`
//     (weak small, the Rename / Set value / SAVE PROJECT recipe). The routing
//     window's two explanatory PARAGRAPHS (NO_GRAPH_COPY / DEVICES_COPY) stay
//     small at full tone on purpose: the weak tone is 2.70:1 (law 8) and must
//     not be applied to MORE copy.
//   * buttons already identical (body size default Button chrome, 18 px tall,
//     2 px rounding) - asserted so they stay that way.

type V1037Paint = Vec<(String, f32, egui::Color32, egui::Rect)>;

/// (text, font px, colour, rect) of every painted galley after settling; plus
/// button-chrome rects (corner radius 2, fill (60,60,60)) as ("R", radius, fill, rect).
fn v1037_paint(app: &mut App, ctx: &egui::Context) -> V1037Paint {
    let mut v = Vec::new();
    for _ in 0..4 {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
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
                    let r = egui::Rect::from_min_max(t.pos + g.min.to_vec2(), t.pos + g.max.to_vec2());
                    let f = &t.galley.job.sections[0].format;
                    v.push((t.galley.text().trim().to_string(), f.font_id.size, f.color, r));
                }
                egui::epaint::Shape::Rect(r) if r.rect.width() > 20.0 && r.rect.width() < 450.0 => {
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

/// Close every dialog, then open `seed`'s over the default panels, in a new context.
fn v1037_open(app: &mut App, seed: &dyn Fn(&mut App)) -> (V1037Paint, egui::Context) {
    v1009_close_dialogs(app);
    app.show_drums = false;
    let ctx = fresh_ctx(app);
    seed(app);
    (v1037_paint(app, &ctx), ctx)
}

fn v1037_find<'a>(v: &'a V1037Paint, text: &str) -> &'a (String, f32, egui::Color32, egui::Rect) {
    v.iter()
        .find(|(s, ..)| s == text)
        .unwrap_or_else(|| panic!("galley {text:?} not painted"))
}

/// Text-box fill rect (the theme's extreme_bg_color) whose box contains the galley centre.
fn v1037_box(v: &V1037Paint, fill_of_box: egui::Color32, around: &str) -> egui::Rect {
    let c = v1037_find(v, around).3.center();
    v.iter()
        .filter(|(s, _, fill, r)| s == "R" && *fill == fill_of_box && r.contains(c))
        .map(|(.., r)| *r)
        .next()
        .unwrap_or_else(|| panic!("no text-box fill around {around:?}"))
}

#[test]
fn v1037_dialog_controls_share_one_style() {
    let rename = |a: &mut App| a.rack_rename = Some(("/x/kick.wav".into(), "kick2".into(), false));
    let newsub = |a: &mut App| a.rack_newsub = Some((0, "kit".into()));
    let setvalue = |a: &mut App| {
        a.value_dialog = Some((0, "track.vol".into(), "50".into()));
        a.value_dialog_focus = true;
    };
    let valuemenu = |a: &mut App| {
        a.value_menu = Some((0, "track.vol".into(), 100.0, egui::pos2(300.0, 120.0)));
        a.value_menu_armed = true;
    };
    let learn = |a: &mut App| a.arm_knob_learn(0);
    let palette = |a: &mut App| {
        a.palette = Some((String::new(), 0));
        a.palette_armed = true;
    };
    let winmenu = |a: &mut App| {
        a.show_rack = true;
        a.win_menu = Some((0, [300.0, 120.0]));
        a.win_menu_armed = true;
    };
    let igraph = |a: &mut App| {
        // pin the LIVE graph view (it owns the Refresh button): the host default is the
        // WASAPI degraded view on Windows (igraph_os_windows = cfg!(windows)), which has none.
        a.igraph_os_windows = false;
        a.win_backend = "jack".into();
        a.set_igraph_open(true);
    };
    let drums = |a: &mut App| {
        a.show_drums = true;
        a.drum_commit_note = Some("kick - step 3".into());
    };
    let save = |a: &mut App| {
        a.show_save_prompt = true;
        a.save_draft = "proj".into();
    };
    // (label, seed, painted title text)
    type Seed<'a> = &'a dyn Fn(&mut App);
    let cases: [(&str, Seed, &str); 10] = [
        ("rename", &rename, "Rename asset"),
        ("newsub", &newsub, "New sub-folder"),
        ("setvalue", &setvalue, "Set value \u{b7} track volume"),
        ("valuemenu", &valuemenu, "track volume"),
        ("learn", &learn, "Learn knob"),
        ("palette", &palette, "commands \u{b7} Enter run \u{b7} Esc close"),
        ("winmenu", &winmenu, "window menu"),
        ("igraph", &igraph, "Instance routing"),
        ("drums", &drums, "drums: commit to track"),
        ("save", &save, "SAVE PROJECT"), // the reference (file dialogs)
    ];
    let mut app = headless_app("v1037-dialog");
    let mut strong = None;
    for (label, seed, title) in cases {
        let (v, ctx) = v1037_open(&mut app, seed);
        let st = ctx.global_style().visuals.strong_text_color();
        strong = Some(st);
        let t = v1037_find(&v, title);
        assert_eq!(t.1, 18.0, "{label}: dialog title is the 18 px heading");
        assert_eq!(t.2, st, "{label}: dialog title is STRONG like the file dialogs / window menu");
    }
    let _ = strong;

    // ---- text boxes: ONE 19 px row height (the SAVE PROJECT name box) ----
    let (sv, sctx) = v1037_open(&mut app, &save);
    let bx = sctx.global_style().visuals.extreme_bg_color;
    let ref_h = v1037_box(&sv, bx, "proj").height();
    for (label, seed, around) in [("rename", &rename as Seed, "kick2"), ("newsub", &newsub, "kit"), ("setvalue", &setvalue, "50")] {
        let (v, _) = v1037_open(&mut app, seed);
        let b = v1037_box(&v, bx, around);
        // 0.5 px: the monospace Set value box rounds its font metrics 0.125 px taller.
        assert!((b.height() - ref_h).abs() < 0.5, "{label}: text box is {ref_h} px tall like SAVE PROJECT's name box, got {b:?}");
        // The numeric box is monospace text, which has a size of its own.
        let px = if label == "setvalue" { 13.0 } else { crate::kit::TEXT_BODY_PX };
        assert_eq!(v1037_find(&v, around).1, px, "{label}: box text size");
    }
    // the name boxes are proportional (same family as SAVE PROJECT's), only the
    // numeric Set value box is monospace: widths of the same glyph differ.
    let (rv, _) = v1037_open(&mut app, &rename);
    let (sv2, _) = v1037_open(&mut app, &setvalue);
    let w_name = v1037_find(&rv, "kick2").3.width() / 5.0;
    let w_num = v1037_find(&sv2, "50").3.width() / 2.0;
    assert!(w_num > w_name, "numeric Set value box is monospace ({w_num} vs {w_name} px/char)");

    // ---- notes: weak small, never italic/full-tone ----
    for (label, seed, note) in [
        ("rename", &rename as Seed, "/x/kick.wav"),
        ("setvalue", &setvalue, "Value in dB \u{b7} Enter applies, Esc cancels"),
        ("learn", &learn, "The axis is the message TYPE + CHANNEL; its data byte (0-127) is the value that gets learned. Waiting for the control's first message\u{2026}"),
    ] {
        let (v, ctx) = v1037_open(&mut app, seed);
        let n = v
            .iter()
            .find(|(s, ..)| s.replace('\n', " ").trim() == note.trim())
            .unwrap_or_else(|| panic!("{label}: note {note:?} not painted"));
        assert_eq!(n.1, crate::kit::TEXT_SMALL_PX, "{label}: note is the small style");
        assert_eq!(n.2, ctx.global_style().visuals.weak_text_color(), "{label}: note wears the weak tone");
    }

    // ---- buttons: identical chrome in every dialog (label, 18 px tall, 2 px corner) ----
    for (label, seed, btn) in [
        ("rename", &rename as Seed, "Apply"),
        ("newsub", &newsub, "Create"),
        ("setvalue", &setvalue, "Apply"),
        ("learn", &learn, "Cancel"),
        ("drums", &drums, "OK"),
        ("valuemenu", &valuemenu, "Create automation clip"),
        ("winmenu", &winmenu, "close this window"),
        ("igraph", &igraph, "Refresh"),
        ("save", &save, "Save"),
    ] {
        let (v, _) = v1037_open(&mut app, seed);
        let t = v1037_find(&v, btn);
        assert_eq!(t.1, crate::kit::TEXT_BODY_PX, "{label}: {btn} label is body size");
        let c = t.3.center();
        let fr = v
            .iter()
            .filter(|(s, _, _, r)| s == "R" && r.contains(c) && r.width() < 400.0 && r.height() < 30.0)
            .map(|(_, rad, _, r)| (*rad, *r))
            .min_by(|a, b| a.1.area().total_cmp(&b.1.area()))
            .unwrap_or_else(|| panic!("{label}: no button frame around {btn:?}"));
        assert_eq!(fr.0, 2.0, "{label}: {btn} frame rounding is the 2 px button chrome");
        assert_eq!(fr.1.height(), 18.0, "{label}: {btn} frame is 18 px tall");
    }
}

/// Law 8 honesty pin: `kit::dialog_note` adds NO new tone - it is the app-wide
/// `.weak()` caption tone the reference dialogs (SAVE PROJECT, Rename, Set
/// value) already wore. Measured 2026-12-16 BEFORE t_6daab3c7: weak (84,84,84)@0.6 composited on
/// the dark dialog fill (27,27,27) = 2.70:1 (fixed by kit::dark_visuals, now 4.07:1), i.e. was BELOW the 3:1 floor for the
/// whole `.weak()` family on the dark theme (rack hints, strip counters too).
/// That shortfall is app-wide, not dialog drift: this card unifies the dialogs
/// on the reference tone and does not retune it (law 1/7 - a global tone move
/// is its own card, filed). The pin freezes the measured ratio so a retune
/// (either direction) must come through that card and update this number.
#[test]
fn v1037_dialog_note_tone_is_the_shared_weak_tone() {
    let (_, ctx) = v1037_open(&mut headless_app("v1037-wcag"), &|a: &mut App| {
        a.value_dialog = Some((0, "track.vol".into(), "50".into()));
    });
    let v = ctx.global_style().visuals.clone();
    let ratio = crate::kit::composited_contrast_ratio(v.weak_text_color(), v.window_fill);
    eprintln!("v1037 dialog_note weak-on-window ratio = {ratio:.2}");
    assert!(ratio >= 3.0 && (ratio - 4.07).abs() < 0.1, "weak tone moved: {ratio:.2}:1 (t_6daab3c7 baseline 4.07:1, floor 3.0)");
}

/// Law 6/7 source pin: the dialogs spell NO twin of the shared chrome. Needles
/// are concat-split so this file's own literals cannot satisfy them.
#[test]
fn v1037_dialogs_use_the_kit_chrome() {
    let ui = crate::ui::ui_src();
    let prod = &ui[..ui.find("\nmod tests").unwrap_or(ui.len())];
    let a = prod.find(concat!("fn value_", "popups(")).expect("value_popups");
    let b = prod[a..].find("v331 (THEME-7)").map(|i| a + i).expect("value_popups end");
    let seg = &prod[a..b];
    assert_eq!(seg.matches(concat!("add_", "sized(")).count(), 0, "value dialogs: no 22 px add_sized box twin");
    assert_eq!(seg.matches(concat!("kit::dialog_", "field(")).count(), 3, "rename / new sub-folder / set value boxes");
    assert_eq!(seg.matches(concat!("kit::dialog_", "title(")).count(), 4, "value menu + three dialogs");
    assert_eq!(seg.matches(concat!(".weak()", ".small()")).count(), 0, "value dialogs: notes ride kit::dialog_note");
    let k0 = prod.find(concat!("fn knob_learn_", "window(")).expect("knob learn");
    let k1 = prod[k0..].find("/// One row of the bindings table").map(|i| k0 + i).unwrap();
    let kl = &prod[k0..k1];
    assert_eq!(kl.matches(".italics()").count(), 0, "Learn knob: no italic twin of the hint style");
    assert_eq!(kl.matches(concat!(".weak()", "\n")).count() + kl.matches(".weak().small()").count(), 0, "Learn knob: notes ride kit::dialog_note");
    assert_eq!(kl.matches(concat!("kit::dialog_", "title(")).count(), 1);
    assert_eq!(prod.matches(concat!("kit::dialog_", "title(")).count(), 14, "value menu, rename, new sub-folder, set value, palette, window menu, drums, learn + v1040: EXPORT, SAVE PROJECT, TRACK TEMPLATES, LOAD PROJECT, Load project + v1064: the SETTINGS heading");
    // the shared constructors themselves: title strong, note weak+small and NEVER italic.
    let kit = include_str!("../kit.rs");
    let body = |name: &str| {
        let i = kit.find(name).unwrap_or_else(|| panic!("{name} missing"));
        let j = i + kit[i..].find("\n}\n").unwrap();
        kit[i..j].to_string()
    };
    let note = body(concat!("pub(crate) fn dialog_", "note("));
    assert!(note.contains(".weak().small()") && !note.contains("italics"), "dialog_note = weak small, never italic: {note}");
    assert!(body(concat!("pub(crate) fn dialog_", "title(")).contains(".strong()"), "dialog_title is strong");
    let iv = include_str!("igraph_view.rs");
    let ivp = &iv[..iv.find(concat!("pub(crate) mod ", "tests {")).expect("tests marker")];
    assert_eq!(ivp.matches(concat!("kit::dialog_", "title(")).count(), 1, "Instance routing title");
    assert!(ivp.matches(concat!("kit::dialog_", "note(")).count() == 3, "Instance routing hints (none reported / empty state / legend) ride dialog_note");
}
