use super::*;
use egui::epaint::ColorMode;

fn level_fixture() -> (fx::Registry, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("slooper-v1215-level-history-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("level_fixture.rs"), include_str!("fixtures/level_history.rs.txt")).unwrap();
    let mut reg = fx::Registry::open(dir.clone());
    reg.rescan();
    assert!(reg.gui("level_fixture").is_some(), "fixture rejected: {:?}",
        reg.items().iter().find(|item| item.stem == "level_fixture").and_then(|item| item.error.as_deref()));
    (reg, dir)
}

fn open_editor(reg: &fx::Registry, inst: Arc<fx::Instance>) -> FxEditor {
    let stem = "level_fixture";
    FxEditor::new(0, 0, stem.into(), reg.desc(stem).unwrap().clone(), inst, reg.gui(stem), 48_000.0, reg.dir().into())
}

fn paint(ctx: &egui::Context, editor: &mut FxEditor) -> Vec<egui::epaint::ClippedShape> {
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 260.0))),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| { body(ui, editor, None); });
    out.textures_delta.clear();
    out.shapes
}

fn paths(shapes: &[egui::epaint::ClippedShape], color: Color32) -> Vec<&[Pos2]> {
    shapes.iter().filter_map(|s| match &s.shape {
        egui::Shape::Path(p) if p.stroke.color == ColorMode::Solid(color) => Some(p.points.as_slice()),
        _ => None,
    }).collect()
}

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 0.05, "{a} not near {b}");
}

#[test]
fn v1215_level_history_paints_through_the_script_bridge_without_changing_audio() {
    let (reg, dir) = level_fixture();
    let visual = reg.create_instance("level_fixture", 48_000.0, &[]).unwrap();
    let control = reg.create_instance("level_fixture", 48_000.0, &[]).unwrap();
    let ctx = egui::Context::default();
    let params = [0.0; fx::MAX_PARAMS];
    let process = |input: f32| {
        let a = unsafe { visual.call_sample(input, &params) };
        let b = unsafe { control.call_sample(input, &params) };
        assert_eq!(a.to_bits(), b.to_bits(), "editor activity changed audio at input {input}");
        a
    };
    for _ in 0..960 { assert_eq!(process(0.0).to_bits(), 0.0f32.to_bits()); }
    let mut editor = open_editor(&reg, visual.clone());
    paint(&ctx, &mut editor);
    assert!(paths(&paint(&ctx, &mut editor), Color32::RED).is_empty(), "no history before open");
    for _ in 0..960 { process(0.001); }
    for _ in 0..960 { process(-1.0); }
    assert!(process(-1.0) < -0.49, "fixture must produce nonzero processed audio");
    let shapes = paint(&ctx, &mut editor);
    let history = paths(&shapes, Color32::RED);
    let reduction = paths(&shapes, Color32::GREEN);
    let transfer = paths(&shapes, Color32::BLUE);
    assert_eq!(history.len(), 1);
    assert_eq!(reduction.len(), 1);
    assert_eq!(transfer.len(), 2, "a nonfinite curve point breaks the stroke");

    let grid: Vec<_> = shapes.iter().filter_map(|s| match s.shape {
        egui::Shape::LineSegment { points, stroke } if stroke.color == Color32::from_gray(127) => Some(points),
        _ => None,
    }).collect();
    assert_eq!(grid.len(), 9, "3x4 subdivisions, including plot edges");
    let left = grid.iter().flatten().map(|p| p.x).fold(f32::INFINITY, f32::min);
    let top = grid.iter().flatten().map(|p| p.y).fold(f32::INFINITY, f32::min);
    let h = history[0];
    assert_eq!(h.len(), 2, "one point per completed audio bucket, not per paint");
    near(h[0].x, left + 120.0 - 120.0 / 149.0);
    near(h[0].y, top + 60.0);
    near(h[1].x, left + 120.0);
    near(h[1].y, top);
    for p in reduction[0] { near(p.y, top + 6.020_6); }

    let first = transfer[0].first().unwrap();
    let last = transfer[1].last().unwrap();
    near(first.x, left + 132.0);
    near(first.y, top + 60.0);
    near(last.x, left + 252.0);
    near(last.y, top + 15.0);
    assert!(transfer.iter().flat_map(|points| points.iter()).all(|p| p.x.is_finite() && p.y.is_finite()));

    drop(editor);
    for _ in 0..960 { process(0.5); }
    let mut editor = open_editor(&reg, visual);
    let reopened = paint(&ctx, &mut editor);
    assert!(paths(&reopened, Color32::RED).is_empty(), "reopened GUI must not paint old peaks");
    drop(editor);
    drop(control);
    drop(reg);
    let _ = std::fs::remove_dir_all(dir); // Windows may keep mapped script artifacts.
}
