// v1082 (card t_11dd20ed, UI sweep panels-style-c): the ASSET RACK wears the
// SAME control chrome the main GUI, SETTINGS (v1064), MIDI BINDINGS (v1070),
// MIDI MONITOR (v1072), the MIXER CHAIN (v1078) and the file dialogs (v1037)
// already share - measured on the painted frame at the default 1440x853.
//
// DRIFT FOUND (widget | before | reference | fix):
//   * empty-rack hint, "no project assets yet" empty note, the "select an
//     asset to quantize, trim or remove" note, the "N s" length readout, the
//     folder error row (danger tone) and the kind/"projects" section captions
//     (data-palette tone) hand-spelled `.weak().small()` (danger: `.small()`
//     + colour) while kit::dialog_note (v1037) owns that look -> ALL seven
//     ride ONE constructor; the tone overrides (danger / rack_kind_color) are
//     unchanged. Zero px / tone change - dialog_note IS the recipe (same swap
//     as v1070 on BINDINGS, v1072 on MONITOR, v1078 on CHAIN).
// Everything else already shared its reference and is ASSERTED below:
//   * "+ folder": the plain 13 px window-action button (18 px frame, 2 px
//     rounding) - the side-window chrome buttons' idiom (v35 R5).
//   * "collapse all"/"expand all"/"group: ..", "scan"/"..."/"+ sub"/"x",
//     "Quantize"/"Trim"/"Remove": the small_button row-action idiom (13 px
//     label, 2 px rounding, a frame shorter than the 18 px full button) -
//     the v1070/v1078 family.
//   * row names / section headers: the 9 px `.small()` rack tier on the
//     frameless selectable/strong buttons (v76/v200 - the dense list tier;
//     body 13 px is the toolbar's, not the list's), kept.
//   * kind captions + badges: rack_kind_color, the ONE data-palette home
//     (v176), legible-resolved (v317).
//   * "project assets (N)": strong 9 px caption in the project violet, kept.
//   * the "asset: <name>" readout: a VALUE label (non-weak 9 px), kept.
// No sliders / combos exist on this window.

type V1082Paint = Vec<(String, f32, egui::Color32, egui::Rect)>;

/// (text, font px, colour, rect) of every painted galley inside the rack
/// panel after settling, plus chrome rects as ("R", corner radius, fill,
/// rect) - the v1078 paint idiom.
fn v1082_paint(app: &mut App, ctx: &egui::Context, outer: egui::Rect) -> V1082Paint {
    let mut v = Vec::new();
    for _ in 0..5 {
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

/// Open the docked rack at the default window with one folder (a file at the
/// root + a sub-folder), one project asset, optionally a SELECTED asset and an
/// error folder.
fn v1082_open(tag: &str, select: bool, empty_rack: bool) -> V1082Paint {
    let dir = std::env::temp_dir().join(format!("slooper-v1082-{tag}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("drums").join("kicks")).unwrap();
    std::fs::write(dir.join("drums").join("snare.wav"), b"x").unwrap();
    std::fs::write(dir.join("drums").join("kicks").join("k1.wav"), b"x").unwrap();
    std::fs::write(dir.join("kick.wav"), b"x").unwrap();
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    app.rack.clear();
    if !empty_rack {
        let mut f = RackFolder::new(dir.to_string_lossy().into_owned());
        f.rescan();
        app.rack.push(f);
        // Style probes need the completed scan state before the first frame;
        // live fingerprint + scan jobs may not land during the paint probe.
        let mut bad = RackFolder::new(dir.join("gone").to_string_lossy().into_owned());
        bad.rescan();
        assert!(bad.err.is_some(), "missing-folder fixture must start with a scan error");
        app.rack.push(bad);
    }
    app.rack_files_gen = app.rack_files_gen.wrapping_add(1);
    let pa = crate::assets::Asset::audio(
        app.assets.len() as u32,
        "project-take".into(),
        std::path::PathBuf::from("/nonexistent/proj-take.wav"),
        Arc::from(vec![0.0f32; 16]),
        true,
    );
    app.assets.push(pa.mark_project());
    if select {
        app.sel_asset = Some(app.assets.len() - 1);
    }
    app.show_rack = true;
    frame(&mut app, &ctx, vec![]);
    let r = app.dock_rects[0];
    let r = if r[2] > 8.0 { r } else { app.side_wins.rack };
    let outer = egui::Rect::from_min_size(egui::pos2(r[0], r[1]), egui::vec2(r[2], r[3]));
    let v = v1082_paint(&mut app, &ctx, outer);
    let _ = std::fs::remove_dir_all(&dir);
    v
}

fn v1082_find<'a>(v: &'a V1082Paint, text: &str) -> &'a (String, f32, egui::Color32, egui::Rect) {
    v.iter()
        .find(|(s, ..)| s == text)
        .unwrap_or_else(|| {
            panic!(
                "galley {text:?} not painted: {:?}",
                v.iter().filter(|(s, ..)| s != "R").map(|(s, ..)| s.as_str()).collect::<Vec<_>>()
            )
        })
}

/// The button frame under a galley: the smallest chrome rect containing its
/// centre (the v1070/v1078 idiom).
fn v1082_frame_of(v: &V1082Paint, g: &(String, f32, egui::Color32, egui::Rect)) -> (f32, egui::Rect) {
    let c = g.3.center();
    v.iter()
        .filter(|(s, _, _, r)| s == "R" && r.contains(c) && r.width() < 400.0 && r.height() < 30.0)
        .map(|(_, rad, _, r)| (*rad, *r))
        .min_by(|a, b| a.1.area().total_cmp(&b.1.area()))
        .unwrap_or_else(|| panic!("{:?}: no button frame", g.0))
}

/// The ASSET RACK: every widget kind renders with the same font size, weight,
/// padding, rounding and tone as its main-GUI / kit reference.
#[test]
fn v1082_rack_controls_share_one_style() {
    let ctx = egui::Context::default();
    let mut probe = headless_app("v1082-style");
    frame(&mut probe, &ctx, vec![]);
    let st = ctx.global_style();
    let weak = st.visuals.weak_text_color();
    let small_px = st.text_styles[&egui::TextStyle::Small].size;
    let body_px = st.text_styles[&egui::TextStyle::Body].size;
    drop(st);

    let v = v1082_open("v1082-sel", true, false);
    if std::env::var("V1082_DUMP").is_ok() {
        for (t, px, c, r) in &v {
            eprintln!("V1082DUMP {t:?} px={px} c={c:?} r={r:?}");
        }
    }

    // toolbar: the plain window-action button chrome.
    let b = v1082_find(&v, "+ folder");
    assert_eq!(b.1, body_px, "+ folder: the 13 px body label");
    let fr = v1082_frame_of(&v, b);
    assert_eq!(fr.0, 2.0, "+ folder: 2 px rounding");
    assert_eq!(fr.1.height(), 18.0, "+ folder: the full 18 px chrome");

    // row actions: the small_button idiom.
    for label in ["collapse all", "expand all", "group: type", "scan", "...", "+ sub", "x", "Quantize", "Trim", "Remove"] {
        let b = v1082_find(&v, label);
        assert_eq!(b.1, body_px, "{label}: the row action keeps the 13 px label");
        let fr = v1082_frame_of(&v, b);
        assert_eq!(fr.0, 2.0, "{label}: 2 px button rounding");
        assert!(fr.1.height() < 18.0, "{label} is the SMALL button variant: {}", fr.1.height());
    }

    // notes: kit::dialog_note = weak 9 px; section captions keep the data tone.
    let len = v.iter().find(|(s, ..)| s.ends_with(" s") && s.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .expect("length readout painted");
    assert_eq!(len.1, small_px, "length readout: the kit note size");
    assert_eq!(len.2, weak, "length readout: the shared weak tone");
    // The missing-folder fixture starts with a synchronous scan (above),
    // so its error note is paintable even with indexing parked; no
    // localized I/O text, just the marker and the shared note chrome.
    let err = v.iter().find(|(s, ..)| s.starts_with("\u{d7} ")).expect("folder error row painted");
    assert_eq!(err.1, small_px, "folder error: the kit note size");
    assert_eq!(err.2, crate::kit::active_palette().danger, "folder error: the palette danger token");
    let au = v1082_find(&v, "audio");
    assert_eq!(au.1, small_px, "kind caption: the kit note size");
    assert_eq!(au.2, rack_kind_color(&egui::Ui::new(
        ctx.clone(),
        egui::Id::new("v1082"),
        egui::UiBuilder::new(),
    ), 0), "kind caption: the rack data palette home");
    let pa = v.iter().find(|(s, ..)| s.starts_with("project assets")).expect("project caption");
    assert_eq!(pa.1, small_px, "project caption: 9 px");

    // empty states: the same kit note.
    let e = v1082_open("v1082-none", false, true);
    let hint = e.iter().find(|(s, ..)| s.starts_with("Add a folder")).expect("empty hint");
    assert_eq!(hint.1, small_px, "empty-rack hint: the kit note size");
    assert_eq!(hint.2, weak, "empty-rack hint: the shared weak tone");
    let sel = v1082_find(&e, "select an asset to quantize, trim or remove");
    assert_eq!(sel.1, small_px, "no-selection note: the kit note size");
    assert_eq!(sel.2, weak, "no-selection note: the shared weak tone");
}

/// This is a paint pin, not a test of the live index's scheduling. The
/// missing-folder note must already be available while the worker is parked.
#[test]
fn v1090_rack_folder_error_style_without_index_worker() {
    use crate::assets::RACK_WORKER_GATE;
    use std::sync::atomic::Ordering::Relaxed;

    struct RestoreWorkerGate(bool);
    impl Drop for RestoreWorkerGate {
        fn drop(&mut self) {
            RACK_WORKER_GATE.store(self.0, Relaxed);
        }
    }
    let _restore = RestoreWorkerGate(RACK_WORKER_GATE.swap(true, Relaxed));
    let painted = v1082_open("v1090-no-index", true, false);
    let err = painted.iter().find(|(s, ..)| s.starts_with("\u{d7} ")).expect("folder error row painted");
    assert_eq!(err.2, crate::kit::active_palette().danger, "folder error keeps the shared danger tone");
}

/// Law 6/7 source pin: the RACK surface spells NO twin of the shared note
/// chrome - every note rides kit::dialog_note; no raw colour literal beyond
/// the v176 kind-palette home.
#[test]
fn v1082_rack_uses_the_kit_chrome() {
    let ui = include_str!("../ui.rs");
    let prod = &ui[..ui.find("\nmod tests").unwrap_or(ui.len())];
    let i = prod.find(concat!("fn rack_", "body(")).expect("rack_body");
    let j = i + prod[i..].find(concat!("fn db_", "of(")).expect("rack tail");
    let rack = &prod[i..j];
    let flat: String = rack.chars().filter(|c| !c.is_whitespace()).collect();
    assert_eq!(
        flat.matches(concat!(".weak()", ".small()")).count(),
        0,
        "rack notes ride kit::dialog_note - no spelled-out twin"
    );
    assert_eq!(
        flat.matches(concat!(".small()", ".weak()")).count(),
        0,
        "no reversed-order twin either"
    );
    assert_eq!(
        flat.matches(concat!("kit::dialog_", "note(")).count(),
        7,
        "every rack note rides the ONE constructor"
    );
    assert!(
        !rack.contains("Color32::from_rgb") && !rack.contains("Color32::YELLOW"),
        "no one-off tone literal in the rack surface (law 7/8)"
    );
}
