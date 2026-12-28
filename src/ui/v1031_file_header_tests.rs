//! v1031 (card t_c2a4e250, UI sweep dialogs-file-header): the file dialogs'
//! stacked header rows are consolidated — the family idiom of v584/v589/
//! v594/v1008 (merge stacked rows into one row, NEVER touch the x chip or a
//! control's reachability). Doctrine laws 3, 6, 10.
//!
//! Measured BEFORE (default 1440x853; header = title-bar top -> first
//! interactive control top):
//!   SAVE PROJECT:    title + [Project name:] + [name box]  -> 2 body rows
//!   EXPORT:          title + [What to export:] + radios, then
//!                    [Destination:] / [path|Browse] / [Format:] / [combo]
//!   TRACK TEMPLATES: title + [description] + [preset bar]  -> 2 body rows
//!   LOAD PROJECT:    title + [folder path] + project rows  -> 2 body rows
//!   Load project (slices): title + [question] + [note] + sep -> 75.5px to the first checkbox
//! AFTER: caption+control pairs share ONE row; the restating caption, the
//! description and the folder path move out of the header band (weak
//! footnotes below the controls). Pins measure PAINTED galley geometry.
use super::tests::{frame, headless_app, test_time};
use super::*;

fn v1031_texts(
    app: &mut App,
    ctx: &egui::Context,
    screen: egui::Vec2,
) -> Vec<(String, egui::Rect)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
        time: Some(test_time()),
        ..Default::default()
    };
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let v: Vec<(String, egui::Rect)> = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                let g = t.galley.rect;
                Some((
                    t.galley.text().trim().to_string(),
                    egui::Rect::from_min_max(t.pos + g.min.to_vec2(), t.pos + g.max.to_vec2()),
                ))
            }
            _ => None,
        })
        .collect();
    let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    drop(prims);
    out.textures_delta.clear();
    v
}

/// Settled painted galleys at `screen` (several frames so anchored /
/// auto-sized windows reach their steady rect).
fn v1031_settle(
    app: &mut App,
    ctx: &egui::Context,
    screen: egui::Vec2,
) -> Vec<(String, egui::Rect)> {
    frame(app, ctx, vec![]);
    let mut t = Vec::new();
    for _ in 0..5 {
        t = v1031_texts(app, ctx, screen);
    }
    t
}

fn v1031_last(t: &[(String, egui::Rect)], needle: &str) -> Option<egui::Rect> {
    t.iter().rev().find(|(s, _)| s == needle).map(|(_, r)| *r)
}

fn v1031_same_band(a: &egui::Rect, b: &egui::Rect) -> bool {
    (a.center().y - b.center().y).abs() < 6.0
}

const V1031_SIZES: [(&str, f32, f32); 3] = [
    ("default", 1440.0, 853.0),
    ("fold853", 853.0, 600.0),
    ("min", 560.0, 380.0),
];

#[test]
fn v1031_save_project_header_one_row() {
    for (label, w, h) in V1031_SIZES {
        let mut app = headless_app("v1031save");
        let ctx = egui::Context::default();
        app.save_draft = "v1031-name".into();
        app.show_save_prompt = true;
        let t = v1031_settle(&mut app, &ctx, egui::vec2(w, h));
        let cap = v1031_last(&t, "Project name:").unwrap_or_else(|| panic!("{label}: caption"));
        let bx = v1031_last(&t, "v1031-name").unwrap_or_else(|| panic!("{label}: name box"));
        assert!(v1031_same_band(&cap, &bx), "{label}: caption {cap:?} + box {bx:?} share ONE row");
        let save = v1031_last(&t, "Save").expect("Save stays reachable");
        assert!(save.min.y > bx.max.y - 1.0, "{label}: Save below the row, no overlap");
        let title = v1031_last(&t, "SAVE PROJECT").expect("title");
        let hh = bx.min.y - title.min.y;
        eprintln!("v1031 {label}/save: title->name row {hh:.1}px");
        assert!(hh <= 40.0, "{label}: header regrew a caption row: {hh}");
    }
}

#[test]
fn v1031_export_header_rows_merged() {
    for (label, w, h) in V1031_SIZES {
        let mut app = headless_app("v1031exp");
        let ctx = egui::Context::default();
        app.export_path = "/tmp/v1031-out.wav".into();
        app.show_export = true;
        let t = v1031_settle(&mut app, &ctx, egui::vec2(w, h));
        assert!(
            v1031_last(&t, "What to export:").is_none(),
            "{label}: the caption restating the title is gone"
        );
        let dest = v1031_last(&t, "Destination:").unwrap_or_else(|| panic!("{label}: dest"));
        let browse =
            v1031_last(&t, "Browse\u{2026}").unwrap_or_else(|| panic!("{label}: Browse reachable"));
        let path =
            v1031_last(&t, "/tmp/v1031-out.wav").unwrap_or_else(|| panic!("{label}: path box"));
        assert!(
            v1031_same_band(&dest, &browse) && v1031_same_band(&dest, &path),
            "{label}: Destination + box + Browse share ONE row"
        );
        let fmt_cap = v1031_last(&t, "Format:").unwrap_or_else(|| panic!("{label}: fmt caption"));
        let fmt_val = v1031_last(&t, crate::audio_io::ExportFormat::ALL[app.export_fmt].label())
            .unwrap_or_else(|| panic!("{label}: fmt picker"));
        assert!(v1031_same_band(&fmt_cap, &fmt_val), "{label}: Format + picker share ONE row");
        assert!(v1031_last(&t, "Export").is_some(), "{label}: Export reachable");
        assert!(fmt_cap.min.y > dest.max.y - 1.0, "{label}: rows do not overlap");
        let tr = v1031_last(&t, "EXPORT").expect("title");
        let first = v1031_last(&t, "Whole project").expect("radio");
        let hh = first.min.y - tr.min.y;
        eprintln!("v1031 {label}/export: title->last radio {hh:.1}px");
    }
}

#[test]
fn v1031_track_templates_header_is_the_bar() {
    for (label, w, h) in V1031_SIZES {
        let mut app = headless_app("v1031tpl");
        let ctx = egui::Context::default();
        app.show_tpl = true;
        app.tpl_track = 0;
        app.tpl_name = "v1031-tpl".into();
        let t = v1031_settle(&mut app, &ctx, egui::vec2(w, h));
        let title = v1031_last(&t, "TRACK TEMPLATES").unwrap_or_else(|| panic!("{label}: title"));
        let bx = v1031_last(&t, "v1031-tpl").unwrap_or_else(|| panic!("{label}: name box"));
        let save = v1031_last(&t, "save").unwrap_or_else(|| panic!("{label}: save"));
        let pick = v1031_last(&t, "templates").unwrap_or_else(|| panic!("{label}: picker"));
        let desc = v1031_last(
            &t,
            "Track 1 - a template keeps the instrument, effects chain, mixer and clip color",
        )
        .unwrap_or_else(|| panic!("{label}: description stays painted"));
        assert!(
            v1031_same_band(&bx, &save) && v1031_same_band(&bx, &pick),
            "{label}: bar is one row"
        );
        assert!(desc.min.y >= bx.max.y - 1.0, "{label}: description below the bar, no overlap");
        let hh = bx.min.y - title.min.y;
        eprintln!("v1031 {label}/templates: title->bar {hh:.1}px");
        assert!(hh <= 40.0, "{label}: a description row regrew above the bar: {hh}");
    }
}

#[test]
fn v1031_load_project_header_is_the_list() {
    for (label, w, h) in V1031_SIZES {
        let mut app = headless_app("v1031load");
        let ctx = egui::Context::default();
        let dir = crate::paths::data_dir().join("v1031-projects");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        app.project_dir = dir.to_string_lossy().into_owned();
        app.do_save("v1031proj");
        app.show_load = true;
        let t = v1031_settle(&mut app, &ctx, egui::vec2(w, h));
        let title = v1031_last(&t, "LOAD PROJECT").unwrap_or_else(|| panic!("{label}: title"));
        let row = v1031_last(&t, "v1031proj").unwrap_or_else(|| panic!("{label}: row reachable"));
        let path = v1031_last(&t, &dir.display().to_string())
            .unwrap_or_else(|| panic!("{label}: folder path stays painted"));
        assert!(path.min.y >= row.max.y - 1.0, "{label}: folder footnote sits below the list");
        let hh = row.min.y - title.min.y;
        eprintln!("v1031 {label}/load: title->first row {hh:.1}px");
        assert!(hh <= 44.0, "{label}: a path row regrew above the list: {hh}");
    }
}

#[test]
fn v1031_load_slices_note_is_a_footnote() {
    for (label, w, h) in V1031_SIZES {
        let mut app = headless_app("v1031opts");
        let ctx = egui::Context::default();
        let dir = crate::paths::data_dir().join("v1031-projects2");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        app.project_dir = dir.to_string_lossy().into_owned();
        app.do_save("v1031opt");
        let p = crate::project::project_path(&dir, "v1031opt");
        app.start_project_load(&p);
        assert!(app.show_load_opts);
        let t = v1031_settle(&mut app, &ctx, egui::vec2(w, h));
        let q = v1031_last(&t, "\u{201c}v1031opt\u{201d} \u{2014} what should be imported?")
            .unwrap_or_else(|| panic!("{label}: question"));
        let note = v1031_last(
            &t,
            "Tracks, clips and assets always load \u{2014} these are the setup slices.",
        )
        .unwrap_or_else(|| panic!("{label}: note stays painted"));
        let cb = v1031_last(&t, "Main instruments (track synths)").expect("checkbox reachable");
        let last_cb = v1031_last(&t, "Tempo, meter and grid").expect("last checkbox reachable");
        assert!(cb.min.y >= q.max.y - 1.0, "{label}: no overlap");
        assert!(note.min.y >= last_cb.max.y - 1.0, "{label}: note footnote sits below the slices");
        let title = v1031_last(&t, "Load project").expect("title");
        let hh = cb.min.y - title.min.y;
        eprintln!("v1031 {label}/slices: title->first checkbox {hh:.1}px");
        assert!(hh <= 64.0, "{label}: question + note regrew as two header rows: {hh}");
    }
}
