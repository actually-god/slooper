use super::tests::{frame_keys, headless_app};
use super::*;

const NAMES: [&str; 4] = ["audio", "MIDI", "automation", "project"];
/// One row per kind in a sub-folder, one per kind loose in the root.
const SUB: [&str; 3] = ["kit-a/thud.wav", "kit-a/riff.mid", "kit-a/sweep.slauto"];
const ROOT: [&str; 3] = ["rootling.wav", "rootriff.mid", "rootsweep.slauto"];

fn shot(app: &mut App, ctx: &egui::Context) -> Vec<(String, egui::Rect)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1440.0, 853.0),
        )),
        time: Some(super::tests::test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let v = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => Some((
                t.galley.text().to_string(),
                t.galley.rect.translate(t.pos.to_vec2()),
            )),
            _ => None,
        })
        .collect();
    out.textures_delta.clear();
    v
}

fn shows(v: &[(String, egui::Rect)], want: &str) -> bool {
    v.iter().any(|(t, _)| t == want)
}

/// Centres of the four tick labels: the one line that carries all of them.
fn ticks(v: &[(String, egui::Rect)]) -> [egui::Pos2; 4] {
    let at = |name: &str, y: f32| {
        v.iter()
            .find(|(t, r)| t == name && (r.center().y - y).abs() < 4.0)
            .map(|(_, r)| r.center())
    };
    v.iter()
        .filter(|(t, _)| t == "project")
        .find_map(|(_, r)| {
            let y = r.center().y;
            Some([
                at(NAMES[0], y)?,
                at(NAMES[1], y)?,
                at(NAMES[2], y)?,
                r.center(),
            ])
        })
        .unwrap_or_else(|| panic!("the four ticks are not on one rack row: {v:?}"))
}

fn click(app: &mut App, ctx: &egui::Context, kind: usize) {
    let p = ticks(&shot(app, ctx))[kind];
    let button = |pressed| egui::Event::PointerButton {
        pos: p,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame_keys(app, ctx, vec![egui::Event::PointerMoved(p), button(true)]);
    frame_keys(app, ctx, vec![button(false)]);
    frame_keys(app, ctx, vec![]);
}

fn file(path: &std::path::Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    match path.extension().and_then(|e| e.to_str()) {
        Some("mid") => crate::midipat::Pattern::new(120).save_mid(path).unwrap(),
        Some("slauto") => std::fs::write(path, "{}").unwrap(),
        _ => crate::audio_io::export(path, 48000, &[0.1; 480], crate::audio_io::ExportFormat::Wav)
            .unwrap(),
    }
}

/// Every kind in a sub-folder and in the root, one project asset outside the
/// rack and one saved project.
fn rig(tag: &str, by_dir: bool, extra: &[String]) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let base = std::env::temp_dir().join(format!("sp-uity-{tag}"));
    let samples = base.join("samples");
    let _ = std::fs::remove_dir_all(&samples);
    // Everything is on disk before the first scan: a later write would race
    // the rack's background re-index.
    for rel in SUB.iter().chain(ROOT.iter()).copied() {
        file(&samples.join(rel));
    }
    for rel in extra {
        file(&samples.join(rel));
    }
    app.rack[0].path = samples.display().to_string();
    app.rack_rescan(0);
    let outside = base.join("elsewhere").join("vocalise.wav");
    file(&outside);
    app.ensure_asset(&outside).expect("project asset loads");
    let projects = base.join("projects");
    std::fs::create_dir_all(&projects).unwrap();
    std::fs::write(projects.join("oldsong.slooper"), "{}").unwrap();
    app.project_dir = projects.display().to_string();
    app.rack_group_by_dir = by_dir;
    let ctx = egui::Context::default();
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]);
    (app, ctx)
}

fn stem(rel: &str) -> &str {
    std::path::Path::new(rel).file_stem().unwrap().to_str().unwrap()
}

/// Untick `kind` in both group modes: only its rows go, and they come back.
fn hides_only(tag: &str, kind: usize) {
    for by_dir in [false, true] {
        let (mut app, ctx) = rig(&format!("{tag}{}", u8::from(by_dir)), by_dir, &[]);
        let gone = [stem(SUB[kind]), stem(ROOT[kind])];
        let all: Vec<&str> = SUB.iter().chain(ROOT.iter()).map(|r| stem(r)).collect();
        let before = shot(&mut app, &ctx);
        assert!(all.iter().all(|n| shows(&before, n)), "rig: {before:?}");

        click(&mut app, &ctx, kind);
        assert!(!app.rack_show[kind]);
        assert_eq!(
            app.status,
            format!("rack filter \u{b7} {} hidden", NAMES[kind])
        );
        let v = shot(&mut app, &ctx);
        for n in &all {
            assert_eq!(shows(&v, n), !gone.contains(n), "{n}, by_dir {by_dir}");
        }
        // The project asset is audio; the saved project is not a type row.
        assert_eq!(shows(&v, "vocalise"), kind != 0);
        assert!(shows(&v, "oldsong"));
        // The sub-folder header counts what is left ('*' = recordings):
        // both kinds in folder view, one per section in type view (v3360).
        let heads: Vec<&str> =
            v.iter().map(|(t, _)| t.as_str()).filter(|t| t.contains("kit-a (")).collect();
        let want: &[&str] = if by_dir { &["- kit-a (2) *"] } else { &["- kit-a (1) *"; 2] };
        assert_eq!(heads, want, "by_dir {by_dir}");

        click(&mut app, &ctx, kind);
        assert!(app.rack_show[kind]);
        let v = shot(&mut app, &ctx);
        assert!(all.iter().all(|n| shows(&v, n)), "ticked again: {v:?}");
    }
}

#[test]
fn v1390_audio_checkbox_hides_audio_rows() {
    hides_only("v1390au", 0);
}

#[test]
fn v1390_midi_checkbox_hides_midi_rows() {
    hides_only("v1390mi", 1);
}

#[test]
fn v1390_automation_checkbox_hides_automation_rows() {
    hides_only("v1390at", 2);
}

#[test]
fn v1390_project_checkbox_hides_the_project_sections() {
    let (mut app, ctx) = rig("v1390pr", false, &[]);
    let v = shot(&mut app, &ctx);
    assert!(shows(&v, "project assets (1)") && shows(&v, "vocalise"));
    assert!(shows(&v, "projects") && shows(&v, "oldsong"));
    click(&mut app, &ctx, 3);
    let v = shot(&mut app, &ctx);
    for gone in ["project assets (1)", "vocalise", "projects", "oldsong"] {
        assert!(!shows(&v, gone), "{gone}: {v:?}");
    }
    for n in SUB.iter().chain(ROOT.iter()) {
        assert!(shows(&v, stem(n)), "folder rows stay: {n}");
    }
    click(&mut app, &ctx, 3);
    let v = shot(&mut app, &ctx);
    assert!(shows(&v, "vocalise") && shows(&v, "oldsong"));
}

#[test]
fn v1390_ticks_start_on_and_stay_above_a_scrolled_rack() {
    let many: Vec<String> = (0..80).map(|i| format!("hit{i:02}.wav")).collect();
    let (mut app, ctx) = rig("v1390top", false, &many);
    assert_eq!(app.rack_show, [true; 4]);
    let before = ticks(&shot(&mut app, &ctx));
    let over = egui::pos2(before[0].x, before[0].y + 300.0);
    frame_keys(&mut app, &ctx, vec![egui::Event::PointerMoved(over)]);
    for _ in 0..30 {
        frame_keys(
            &mut app,
            &ctx,
            vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -200.0),
                modifiers: Default::default(),
                phase: egui::TouchPhase::Move,
            }],
        );
    }
    let v = shot(&mut app, &ctx);
    assert!(!shows(&v, "project assets (1)"), "the rack scrolled: {v:?}");
    assert_eq!(ticks(&v), before, "the ticks did not move");
}

#[test]
fn v1390_ticks_combine_with_search() {
    let (mut app, ctx) = rig("v1390q", false, &[]);
    let saved = app.rack_collapsed.clone();
    app.rack_search = Some(RackSearch {
        query: "root".into(),
        ..Default::default()
    });
    click(&mut app, &ctx, 1);
    let v = shot(&mut app, &ctx);
    assert!(shows(&v, "rootling") && shows(&v, "rootsweep"));
    for gone in ["rootriff", "thud", "riff", "vocalise", "oldsong"] {
        assert!(!shows(&v, gone), "{gone}: {v:?}");
    }
    app.rack_search.as_mut().unwrap().query = "iff".into();
    let v = shot(&mut app, &ctx);
    assert!(!shows(&v, "riff") && !shows(&v, "rootriff"));
    click(&mut app, &ctx, 1);
    let v = shot(&mut app, &ctx);
    assert!(shows(&v, "riff") && shows(&v, "rootriff") && !shows(&v, "thud"));
    assert_eq!(app.rack_collapsed, saved);
}

/// A parent whose only sub-folder is filtered out keeps its collapsed state.
#[test]
fn v1390_filtered_parent_stays_collapsed() {
    let deep = ["kit-a/deep/ghost.mid".to_string()];
    let (mut app, ctx) = rig("v1390col", true, &deep);
    let key = format!("{}\u{1}#kit-a", app.rack[0].path);
    app.rack_collapsed.insert(key);
    click(&mut app, &ctx, 1);
    let v = shot(&mut app, &ctx);
    assert!(shows(&v, "+ kit-a (2) *"), "{v:?}");
    assert!(!shows(&v, "thud"));
}
