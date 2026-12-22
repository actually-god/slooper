use super::tests::{headless_app, v56_texts};
use egui::{Context, Rect, pos2};

#[test]
fn v1205_idle_text_capture_reports_one_frame() {
    let mut app = headless_app("v1205-idle-frame");
    let ctx = Context::default();
    v56_texts(&mut app, &ctx);
    let before = ctx.cumulative_frame_nr();
    let texts = v56_texts(&mut app, &ctx);

    assert_eq!(ctx.cumulative_frame_nr(), before + 1, "capture must paint exactly one frame");
    let viewport = Rect::from_min_max(pos2(0.0, 0.0), pos2(1440.0, 853.0));
    assert_eq!(ctx.viewport_rect(), viewport, "use the click harness viewport");
    let (_, center) = texts.iter().find(|(text, _)| text == "+ time")
        .expect("capture must return the painted tempo control");
    assert!(viewport.contains(*center), "tempo control center is on-screen: {center:?}");
}
