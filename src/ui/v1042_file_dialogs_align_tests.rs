// v1042 (card t_0b6e014d, UI sweep dialogs-file-ALIGN): labels and their
// controls share one aligned column / baseline per row group on the five file
// dialogs (EXPORT, SAVE PROJECT, TRACK TEMPLATES, LOAD PROJECT, Load project),
// measured on painted frames at the default 1440x853.
//
// Measurement law: LABEL left edge = galley rect (layout origin; glyph-mesh
// bounds carry per-letter bearings, 'E' vs 'M' = 1 px, that no layout can
// fix); CONTROL rect = the painted widget frame; baseline = rect/galley
// vertical centre. Tolerance 1 px (the card's bar).
//
// ROW GROUPS (x = left edge, cy = vertical centre; before -> after):
//   EXPORT  captions   `Destination:` x 24.0 / `Format:` x 24.0 (already one edge)
//   EXPORT  controls   path box x 101.2 (tracks mode 139.5) vs format picker
//                      x 76.2 -> BOTH at 24 + the widest caption + spacing
//                      (the two rows each laid their caption at natural width:
//                      a 25 / 63 px stagger) via kit::dialog_label_col/_label.
//   EXPORT  baseline   caption cy vs control cy: 0.0 / 0.5 px, unchanged.
//   SAVE PROJECT       `Project name:` cy 414.0 vs box 413.5; unchanged.
//   TRACK TEMPLATES    name box / save / templates cy all 66.5; unchanged.
//   LOAD PROJECT       project rows x 23 / w 390 / pitch 27, unchanged.
//   Load project       checkbox boxes x 557, labels x 575 (<=1 px bearing),
//                      pitch 21, Import / Cancel y 533..551; unchanged.

type V1042 = (Vec<(String, egui::Rect)>, Vec<(egui::Color32, egui::Rect)>);

/// One settled frame -> (galley text + LAYOUT rect, filled-rect fill + rect).
fn v1042_frame(app: &mut App, ctx: &egui::Context, sz: egui::Vec2) -> V1042 {
    let mut out_v: V1042 = (Vec::new(), Vec::new());
    for _ in 0..4 {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, sz)),
            time: Some(test_time()),
            ..Default::default()
        };
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
        out_v = (Vec::new(), Vec::new());
        for cs in out.shapes.iter() {
            match &cs.shape {
                egui::epaint::Shape::Text(t) => {
                    let g = t.galley.rect;
                    let r = egui::Rect::from_min_max(t.pos + g.min.to_vec2(), t.pos + g.max.to_vec2());
                    out_v.0.push((t.galley.text().trim().to_string(), r));
                }
                egui::epaint::Shape::Rect(r) if r.rect.width() > 4.0 && r.rect.height() > 4.0 => {
                    out_v.1.push((r.fill, r.rect));
                }
                _ => {}
            }
        }
        let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        drop(prims);
        out.textures_delta.clear();
    }
    out_v
}

/// The LAST galley of `text` (windows paint last; the main GUI has its own).
fn v1042_label<'a>(v: &'a V1042, text: &str) -> &'a egui::Rect {
    &v.0.iter().rev().find(|(s, _)| s == text).unwrap_or_else(|| panic!("label {text:?} not painted")).1
}

/// The LEFTMOST control frame to the right of `label` on the same row: a
/// filled rect (text box / button / combo frame) whose vertical span holds the
/// label's centre and whose left edge sits at or past the label's right edge.
fn v1042_control(v: &V1042, label: &egui::Rect) -> egui::Rect {
    let cy = label.center().y;
    v.1.iter()
        .map(|(_, r)| *r)
        .filter(|r| r.min.y <= cy && r.max.y >= cy && r.min.x >= label.max.x - 0.5 && r.width() < 300.0 && r.height() < 30.0)
        .min_by(|a, b| a.min.x.total_cmp(&b.min.x))
        .unwrap_or_else(|| panic!("no control right of {label:?}"))
}

fn v1042_open(tag: &str, seed: &dyn Fn(&mut App)) -> V1042 {
    let ctx = egui::Context::default();
    let mut app = headless_app(&format!("v1042-{tag}"));
    // isolate: the asset rack / mixer panels sit behind the dialog's rows.
    app.show_rack = false;
    app.show_binds = false;
    app.show_midi = false;
    app.show_mixer = false;
    seed(&mut app);
    v1042_frame(&mut app, &ctx, egui::vec2(1440.0, 853.0))
}

#[test]
fn v1042_export_rows_share_one_label_and_control_column() {
    for (tag, tracks, dest) in [("whole", false, "Destination:"), ("tracks", true, "Destination folder:")] {
        let v = v1042_open(&format!("exp{tag}"), &|a: &mut App| {
            v1040_seed_export(a);
            a.export_whole = !tracks;
            a.export_tracks = tracks;
        });
        let (d, f) = (*v1042_label(&v, dest), *v1042_label(&v, "Format:"));
        let (dc, fc) = (v1042_control(&v, &d), v1042_control(&v, &f));
        eprintln!("v1042 EXPORT[{tag}] label x {:.1}/{:.1}  control x {:.1}/{:.1}  cy label/ctl {:.1}/{:.1} {:.1}/{:.1}", d.min.x, f.min.x, dc.min.x, fc.min.x, d.center().y, dc.center().y, f.center().y, fc.center().y);
        assert!((d.min.x - f.min.x).abs() <= 1.0, "{tag}: captions share one left edge ({} vs {})", d.min.x, f.min.x);
        assert!((dc.min.x - fc.min.x).abs() <= 1.0, "{tag}: path box and format picker start on one x ({} vs {})", dc.min.x, fc.min.x);
        assert!((d.center().y - dc.center().y).abs() <= 1.0, "{tag}: Destination caption on the box baseline");
        assert!((f.center().y - fc.center().y).abs() <= 1.0, "{tag}: Format caption on the picker baseline");
    }
}

#[test]
fn v1042_other_file_dialog_rows_stay_aligned() {
    // SAVE PROJECT: caption on the name box's baseline.
    let v = v1042_open("save", &v1040_seed_save);
    let l = *v1042_label(&v, "Project name:");
    let c = v1042_control(&v, &l);
    assert!((l.center().y - c.center().y).abs() <= 1.0, "SAVE caption {} vs box {}", l.center().y, c.center().y);
    // TRACK TEMPLATES: the preset bar's box / save / templates share one row centre.
    let v = v1042_open("tpl", &v1040_seed_tpl);
    let row: Vec<egui::Rect> = v.1.iter().map(|(_, r)| *r).filter(|r| r.height() > 15.0 && r.height() < 22.0 && r.width() < 250.0 && r.min.x >= 22.0 && r.min.y >= 56.0 && r.max.y <= 77.0 && r.max.x < 420.0 && r.min.y < 80.0).collect();
    assert!(row.len() >= 3, "name box + save + templates frames: {row:?}");
    let c0 = row[0].center().y;
    for r in &row {
        assert!((r.center().y - c0).abs() <= 1.0, "TEMPLATES bar frames share one centre: {row:?}");
    }
    // Load project: checkbox labels on one left edge, rows on one pitch, buttons on one row.
    let v = v1042_open("opts", &v1040_seed_opts);
    let labs: Vec<egui::Rect> = [
        "Main instruments (track synths)",
        "Synth setup (patches + slider values)",
        "MIDI bindings",
        "Mixer levels (volume / gain / pan / on)",
        "Effects setup (track chains)",
        "Drum machine + kits",
        "Tempo, meter and grid",
    ]
    .iter()
    .map(|t| *v1042_label(&v, t))
    .collect();
    for w in labs.windows(2) {
        assert!((w[0].min.x - w[1].min.x).abs() <= 1.0, "slice labels share one left edge");
        assert!(((w[1].center().y - w[0].center().y) - (labs[1].center().y - labs[0].center().y)).abs() <= 1.0, "slice rows share one pitch");
    }
    let imp = *v1042_label(&v, "Import");
    let can = *v1042_label(&v, "Cancel");
    assert!((imp.center().y - can.center().y).abs() <= 1.0, "Import / Cancel on one baseline");
    // LOAD PROJECT: every project row shares x and width, one pitch.
    let v = v1042_open("load", &|a: &mut App| {
        let dir = crate::paths::data_dir().join("v1042-load");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut a0 = headless_app("v1042loadseed");
        a0.project_dir = dir.to_string_lossy().into_owned();
        a0.do_save("alpha");
        a0.do_save("beta");
        a0.do_save("gamma");
        a.project_dir = dir.to_string_lossy().into_owned();
        a.show_load = true;
    });
    let rows: Vec<egui::Rect> = v.1.iter().map(|(_, r)| *r).filter(|r| r.width() > 380.0 && r.width() < 400.0 && r.height() > 20.0 && r.height() < 28.0).collect();
    assert!(rows.len() >= 3, "three project rows: {rows:?}");
    for w in rows.windows(2) {
        assert!((w[0].min.x - w[1].min.x).abs() <= 1.0 && (w[0].width() - w[1].width()).abs() <= 1.0, "LOAD rows share x + width");
        assert!(((w[1].min.y - w[0].max.y) - (rows[1].min.y - rows[0].max.y)).abs() <= 1.0, "LOAD rows share one gap");
    }
}

/// Source pin: the EXPORT caption rows ride the kit label column (law 6/7) and
/// spell no natural-width twin. Needles concat-split (own literals cannot match).
#[test]
fn v1042_export_captions_ride_the_kit_label_column() {
    let ui = include_str!("../ui.rs");
    let prod = &ui[..ui.find("\nmod tests").unwrap_or(ui.len())];
    let i = prod.find(concat!("fn export_", "window(")).unwrap();
    let seg = &prod[i..i + prod[i..].find("/// The unified per-track mixer chain window").unwrap()];
    assert_eq!(seg.matches(concat!("kit::dialog_", "label(")).count(), 2, "Destination + Format captions");
    assert_eq!(seg.matches(concat!("kit::dialog_label_", "col(")).count(), 1, "ONE shared column width");
    assert_eq!(seg.matches(concat!("ui.label(\"Format", ":\")")).count(), 0, "no natural-width Format twin");
}
