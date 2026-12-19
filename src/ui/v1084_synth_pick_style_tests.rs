// v1084 (card t_98630301, UI sweep panels-style-b): the SYNTHS picker window
// wears the SAME control chrome the main GUI, SETTINGS (v1064), MIDI BINDINGS
// (v1070), MIDI MONITOR (v1072) and the MIXER CHAIN (v1078) windows already
// share - measured on the painted frames at the default 1440x853.
//
// DRIFT FOUND (before -> after; the reference is named per row):
//   * headers: "Synthesizers (click binds...)" and "Synth script folder (native
//     Rust):" re-spelled RichText::new(..).strong() while kit::section_title
//     (v1064) owns that look (the chain window's "Chain (top = first):" did the
//     same swap in v1078) -> one constructor (zero px change).
//   * notes: the in-flight scan note, the empty-list note, the failed-plugin
//     count and the [rust]/[vst] legend hand-spelled `.weak().small()` (the
//     count row `.color(danger).small()`) while kit::dialog_note (v1037) owns
//     that look -> ALL notes ride ONE constructor; the danger override is
//     unchanged (v1078 did the same swap on the chain window).
//   * system-folders list: `.monospace().small().weak()` spelled out. egui's
//     last-style-wins makes that a 9 px PROPORTIONAL weak note (small() came
//     after monospace()), so it rides kit::dialog_note - paint-identical.
//     kit::note_mono (`.small().monospace()` = 13 px mono) would have CHANGED
//     the pixels, so it is deliberately NOT used here (measured, run 6).
//   * warning: the "rustc is not on PATH" label wore a bare Color32::YELLOW
//     one-off literal (law 7) while the chain window's twin (v1078) and the
//     main GUI's warning labels wear kit::legible(visuals, active_palette().
//     warn) (v513).
//   * "Rescan scripts": the small_button row-action variant while its row's
//     sibling "Add folder…" and the chain window's "Rescan Plugins" are plain
//     window-action buttons -> the plain chrome (18 px frame).
// Everything else already shared its reference and is ASSERTED below:
//   * window title bar + body scroll: the shared side-window chrome (v594/
//     v1028; the v1071/v1074 shared scroll).
//   * row buttons: frameless Button, 13 px, STRONG when bound / regular when
//     not, 24 px rows (the v25/v80 honesty pair; the chain window's row
//     names) - the active border is the picker's own COL_SYNTH_PICK marker.
//   * script-folder path: 9 px monospace regular tone (`.monospace().small()`,
//     the shared folder-block user-path rows) - a row identity, not a note
//     (the note family is the WEAK tone).
//   * "Add folder…" / "×": the shared plugin_folders_block (v1066) as the
//     chain window paints it.
// No sliders or combos exist on this window.

type V1084Paint = Vec<(String, f32, egui::Color32, egui::Rect)>;

/// (text, font px, colour, rect) of every painted galley inside the synth
/// picker window after settling, plus chrome rects as ("R", radius, fill,
/// rect) - the v1078 paint idiom, window-clipped.
fn v1084_paint(app: &mut App, ctx: &egui::Context, outer: egui::Rect) -> V1084Paint {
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

/// Open the SYNTHS picker (track 0) at a wide float rect with the scan done;
/// `extra` injects the fake scan rows / flags the tests need.
fn v1084_open(tag: &str, extra: impl FnOnce(&mut App)) -> V1084Paint {
    let ctx = egui::Context::default();
    let mut app = headless_app(tag);
    app.vst_scanned = true;
    app.synth_pick = Some(0);
    extra(&mut app);
    frame(&mut app, &ctx, vec![]);
    let kind = DynKind::Synths(0);
    let at = app
        .dyn_wins
        .iter()
        .position(|d| d.kind == kind)
        .expect("synths registered");
    let rect = [30.0f32, 40.0, 950.0, 790.0];
    // v305: the STORE is the source of truth - write both, as a writer does.
    app.dyn_wins[at].rect = rect;
    app.request_float_rect(4 + at, rect);
    let w = app.dyn_wins[at].rect;
    assert!(
        (w[2] - rect[2]).abs() <= 2.0 && (w[3] - rect[3]).abs() <= 2.0,
        "the forced rect landed: live {w:?} vs requested {rect:?}"
    );
    let outer = egui::Rect::from_min_size(egui::pos2(w[0], w[1]), egui::vec2(w[2], w[3]));
    v1084_paint(&mut app, &ctx, outer)
}

fn v1084_find<'a>(v: &'a V1084Paint, text: &str) -> &'a (String, f32, egui::Color32, egui::Rect) {
    v.iter()
        .find(|(s, ..)| s == text)
        .unwrap_or_else(|| panic!("galley {text:?} not painted; have {v:?}"))
}

/// The button frame under a galley: the smallest chrome rect containing its
/// centre (the v1070/v1072/v1078 idiom).
fn v1084_frame_of(v: &V1084Paint, g: &(String, f32, egui::Color32, egui::Rect)) -> (f32, egui::Rect) {
    let c = g.3.center();
    v.iter()
        .filter(|(s, _, _, r)| {
            s == "R" && r.contains(c) && r.width() < 400.0 && r.height() < 30.0
        })
        .map(|(_, rad, _, r)| (*rad, *r))
        .min_by(|a, b| a.1.area().total_cmp(&b.1.area()))
        .unwrap_or_else(|| panic!("{:?}: no button frame", g.0))
}

fn v1084_weak(ctx: &egui::Context) -> (egui::Color32, egui::Color32, f32, f32) {
    let st = ctx.global_style();
    let weak = st.visuals.weak_text_color();
    let strong = st.visuals.strong_text_color();
    let small_px = st.text_styles[&egui::TextStyle::Small].size;
    let body_px = st.text_styles[&egui::TextStyle::Body].size;
    drop(st);
    (weak, strong, small_px, body_px)
}

/// The SYNTHS picker window: every widget kind renders with the same font
/// size, weight, padding, rounding and tone as its main-GUI / kit reference.
#[test]
fn v1084_synth_pick_controls_share_one_style() {
    let mut probe = headless_app("v1084-style");
    let ctx = egui::Context::default();
    frame(&mut probe, &ctx, vec![]);
    let (weak, strong, small_px, body_px) = v1084_weak(&ctx);

    let mut script_path = String::new();
    let v = v1084_open("v1084-pick", |app| {
        script_path = app.synth_registry.dir().display().to_string();
        app.vst_dirs = vec!["v1084 user plugin folder".into()];
    });
    if std::env::var("V1084_DUMP").is_ok() {
        for (t, px, c, r) in &v {
            eprintln!("V1084DUMP {t:?} px={px} c={c:?} r={r:?}");
        }
    }

    // headers: kit::section_title = 13 px STRONG (the SETTINGS / chain contract).
    for hd in ["Synthesizers (click binds to this track):", "Synth script folder (native Rust):"] {
        let h = v1084_find(&v, hd);
        assert_eq!(h.1, body_px, "{hd}: section header is the body size");
        assert_eq!(h.2, strong, "{hd}: section header wears the strong tone");
    }

    // rows: the default + every script synth; the BOUND one is strong, the
    // rest regular (the v25/v80 honesty pair - the chain window's row names).
    let rows: Vec<&(String, f32, egui::Color32, egui::Rect)> = v
        .iter()
        .filter(|(s, ..)| s.starts_with(concat!("[rust]", "  ")))
        .collect();
    assert!(rows.len() >= 2, "at least the piano row + one script: {rows:?}");
    assert!(rows.iter().all(|r| r.1 == body_px), "every row is 13 px body");
    assert_eq!(
        rows.iter().filter(|r| r.2 == strong).count(),
        1,
        "exactly the bound row is strong: {:?}",
        rows.iter().map(|r| (&r.0, r.2 == strong)).collect::<Vec<_>>()
    );
    let piano = rows.iter().find(|r| r.0.contains("piano")).expect("piano row");
    assert_eq!(piano.2, strong, "track 0 is bound to piano by default");

    // notes: kit::dialog_note = weak 9 px (the legend; the "(only script
    // synths found…)" twin paints only at <=2 rows and the sandbox has more).
    let note = "[rust] native synth script (compiled Rust, in the script folder) — [vst2] / [vst3] / [clap] plugin instrument (a plugin file in one of the plugin folders). A border marks the synth this track is playing.";
    let n = v1084_find(&v, note);
    assert_eq!(n.1, small_px, "{note:?}: the kit note size");
    assert_eq!(n.2, weak, "{note:?}: the shared weak tone");

    // window-action buttons: the plain chrome - 13 px label, 18 px frame,
    // 2 px rounding (the side-window chrome buttons' own idiom; "Add folder…"
    // is the shared folder block's, "Rescan scripts" this window's).
    for label in ["Add folder…", "Rescan scripts"] {
        let b = v1084_find(&v, label);
        assert_eq!(b.1, body_px, "{label}: the 13 px body label");
        let fr = v1084_frame_of(&v, b);
        assert_eq!(fr.0, 2.0, "{label}: 2 px button rounding");
        assert_eq!(fr.1.height(), 18.0, "{label}: the full 18 px chrome");
    }
    // system-folders list: the dialog_note recipe (weak 9 px) - the old
    // spelled-out `.monospace().small().weak()` resolved to exactly that.
    let sys = crate::vsthost::default_vst_dirs();
    if let Some(d) = sys.first() {
        let want = d.display().to_string();
        let g = v1084_find(&v, &want);
        assert_eq!(g.1, small_px, "the system folder row is the note size: {g:?}");
        assert_eq!(g.2, weak, "the system folder row wears the weak tone");
    }

    let remove = v1084_find(&v, "×");
    assert_eq!(remove.1, body_px, "remove uses the standard body font");
    let (rounding, rect) = v1084_frame_of(&v, remove);
    assert_eq!(rounding, 2.0, "remove uses standard button rounding");
    assert!(rect.height() < 18.0, "remove is the compact row action");

    // Editable paths are regular small labels, not weak help notes. Match
    // the exact script registry path, including native Windows separators.
    for path in [&script_path, "v1084 user plugin folder"] {
        let p = v1084_find(&v, path);
        assert_eq!(p.1, small_px, "{path}: small path-row size");
        assert_ne!(p.2, weak, "{path}: regular tone, not the weak note tone");
    }

    // ---- the in-flight scan note: the same kit constructor ----
    let s = v1084_open("v1084-scan", |a| {
        a.vst_scan_rx = Some(std::sync::mpsc::channel().1);
    });
    let sc = v1084_find(&s, "scanning plugin folders… instruments appear as they are found");
    assert_eq!(sc.1, small_px, "the scan note is the kit note size");
    assert_eq!(sc.2, weak, "the scan note wears the shared weak tone");

    // ---- the failed-plugin count: kit note + the palette danger token ----
    let f = v1084_open("v1084-fail", |a| {
        a.vst_scan = vec![v76_entry("V1084Bad", Some("v1084: probe failed"))];
    });
    let fail = f
        .iter()
        .find(|(t, ..)| t.contains("failed to open"))
        .unwrap_or_else(|| panic!("failed count not painted: {f:?}"));
    assert_eq!(fail.1, small_px, "the failure note is the kit note size");
    assert_eq!(
        fail.2,
        crate::kit::active_palette().danger,
        "the failure note wears the palette danger token"
    );
}

/// Law 6/7 source pin: the SYNTHS picker surface (including the shared
/// folder block it paints) spells NO twin of the shared chrome - notes ride
/// kit::dialog_note, the headers kit::section_title, the mono note
/// kit::note_mono, the warning the kit warn tone, no raw colour literal.
/// Needles are concat-split so this file's own literals cannot satisfy them.
#[test]
fn v1084_synth_pick_uses_the_kit_chrome() {
    let ui = include_str!("../ui.rs");
    let prod = &ui[..ui.find("\nmod tests").unwrap_or(ui.len())];
    let region = |a: &str, b: &str| {
        let i = prod.find(a).unwrap_or_else(|| panic!("{a} not found"));
        let j = prod[i..]
            .find(b)
            .map(|k| i + k)
            .unwrap_or_else(|| panic!("{b} not found after {a}"));
        &prod[i..j]
    };
    let pick = region("fn synth_pick_body(", "fn plugin_folders_block(");
    let flat: String = pick.chars().filter(|c| !c.is_whitespace()).collect();

    assert_eq!(
        flat.matches(concat!(".weak()", ".small()")).count(),
        0,
        "picker notes ride kit::dialog_note - no spelled-out twin"
    );
    assert_eq!(
        flat.matches(concat!(".small()", ".weak()")).count(),
        0,
        "no reversed-order spelled-out twin either"
    );
    assert_eq!(
        flat.matches(concat!("RichText::new(", ").strong()")).count(),
        0,
        "headers ride kit::section_title"
    );
    assert_eq!(
        flat.matches(concat!("kit::section_", "title(")).count(),
        2,
        "both headers ride kit::section_title"
    );
    assert_eq!(
        flat.matches(concat!("kit::dialog_", "note(")).count(),
        4,
        "every picker note rides the ONE constructor"
    );
    assert_eq!(
        flat.matches(concat!("small_", "button(\"Rescanscripts\")")).count(),
        0,
        "the window action is the plain button chrome"
    );
    assert!(
        !pick.contains("Color32::YELLOW") && !pick.contains("Color32::from_rgb"),
        "no one-off tone literal in the picker surface (law 7/8)"
    );
    assert_eq!(
        flat.matches(concat!("active_palette()", ".warn")).count(),
        1,
        "the rustc warning wears the kit warn tone (v513 idiom)"
    );

    // the shared folder block: the system-folders list rides kit::dialog_note.
    let folders = region("fn plugin_folders_block(", "/// The toolbar row above the timeline");
    let fflat: String = folders.chars().filter(|c| !c.is_whitespace()).collect();
    assert_eq!(
        fflat.matches(concat!(".monospace()", ".small()", ".weak()")).count(),
        0,
        "no spelled-out mono-note twin in the folder block"
    );
    assert_eq!(
        fflat.matches(concat!("kit::dialog_", "note(")).count(),
        3,
        "system-folders list (v1084) + the system-folders note + the vst scan note"
    );
}
