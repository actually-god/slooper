//! Native instrument controls use the main GUI's chrome without moving rows.

use super::tests::{frame as settle_frame, headless_app, test_time};
use super::*;
use egui::epaint::{ClippedShape, RectShape, Shape, TextShape};

fn frame(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> Vec<ClippedShape> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        events,
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let shapes = std::mem::take(&mut out.shapes);
    drop(ctx.tessellate(shapes.clone(), out.pixels_per_point));
    out.textures_delta.clear();
    shapes
}

fn rig(tag: &str, synth: Option<&str>) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    app.show_master = false;
    app.show_mixer = false;
    app.show_rack = false;
    if let Some(stem) = synth {
        app.set_track_synth_stem(0, stem);
        assert!(app.track_synth_inst[0].is_some(), "fixture {stem} failed to bind");
        app.open_synth_window(0);
    } else {
        app.show_drums = true;
    }
    (app, ctx)
}

fn texts(shapes: &[ClippedShape], accept: impl Fn(&str) -> bool) -> (&TextShape, egui::Rect) {
    shapes.iter().rev().find_map(|s| {
        let Shape::Text(t) = &s.shape else { return None };
        (accept(t.galley.text()) && s.clip_rect.contains(center(t))).then_some((t, s.clip_rect))
    }).expect("visible galley missing")
}

fn center(t: &TextShape) -> egui::Pos2 {
    t.pos + t.galley.rect.center().to_vec2()
}

fn chrome<'a>(shapes: &'a [ClippedShape], (t, clip): (&TextShape, egui::Rect)) -> &'a RectShape {
    shapes.iter().filter_map(|s| match &s.shape {
        Shape::Rect(r) if s.clip_rect == clip && r.rect.contains_rect(t.galley.rect.translate(t.pos.to_vec2())) => Some(r),
        _ => None,
    }).min_by(|a, b| a.rect.area().total_cmp(&b.rect.area())).expect("button chrome missing")
}

fn font(t: &TextShape) -> &egui::FontId {
    &t.galley.job.sections[0].format.font_id
}

fn color(t: &TextShape) -> Color32 {
    t.override_text_color.unwrap_or_else(|| {
        let c = t.galley.job.sections[0].format.color;
        if c == Color32::PLACEHOLDER { t.fallback_color } else { c }
    })
}

fn click(app: &mut App, ctx: &egui::Context, p: egui::Pos2) {
    settle_frame(app, ctx, vec![egui::Event::PointerMoved(p)]);
    for pressed in [true, false] {
        settle_frame(app, ctx, vec![egui::Event::PointerButton {
            pos: p, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
        }]);
    }
}

#[test]
fn v1098_drum_transport_paints_like_main_transport() {
    let (mut app, ctx) = rig("v1098-drums", None);
    for _ in 0..4 { settle_frame(&mut app, &ctx, vec![]); }
    let idle = frame(&mut app, &ctx, vec![]);
    let main = texts(&idle, |s| s == "PLAY");
    let drum = texts(&idle, |s| s == "play");
    assert_eq!(font(drum.0), font(main.0));
    assert_eq!(color(drum.0), color(main.0), "both use the strong transport tone");
    let (global, local) = (chrome(&idle, main), chrome(&idle, drum));
    assert_eq!(local.corner_radius, global.corner_radius);
    assert_eq!(local.rect.height(), global.rect.height());
    assert_eq!(local.fill, global.fill);
    let point = center(drum.0);
    let hovered = frame(&mut app, &ctx, vec![egui::Event::PointerMoved(point)]);
    let hover_frame = chrome(&hovered, texts(&hovered, |s| s == "play"));
    assert_ne!(hover_frame.fill, local.fill, "transport must keep themed hover feedback");
    click(&mut app, &ctx, point);
    assert!(app.drum.playing && app.status.starts_with("drums: playing"));
    let on = frame(&mut app, &ctx, vec![egui::Event::PointerGone]);
    let stop = texts(&on, |s| s == "\u{25a0} stop");
    assert_eq!(color(stop.0), color(main.0));
    assert_eq!(chrome(&on, stop).rect.width(), local.rect.width(), "play/stop slot stays stable");
}

#[test]
fn v1098_synth_sliders_and_kit_pad_controls_paint_shared_chrome() {
    let (mut app, ctx) = rig("v1098-kit", Some("fm"));
    app.kit_mut(0).truncate(1);
    app.kit_mut(0)[0].vel = 64;
    for _ in 0..4 { settle_frame(&mut app, &ctx, vec![]); }
    let idle = frame(&mut app, &ctx, vec![]);
    let style = ctx.style_of(ctx.theme());
    let accent_fill = style.visuals.selection.bg_fill;
    let rail_fill = style.visuals.widgets.inactive.bg_fill;
    let remove = texts(&idle, |s| s == "\u{d7}");
    let y_pad = center(remove.0).y;
    let y_param = center(texts(&idle, |s| s == "ratio x").0).y;
    let check_slider = |y: f32| {
        let mut rails = idle.iter().filter_map(|s| match &s.shape {
            Shape::Rect(r) if (r.rect.center().y - y).abs() < 3.0
                && r.rect.width() >= 10.0 && r.rect.height() <= 8.0 => Some(r),
            _ => None,
        });
        assert!(rails.any(|r| r.fill == rail_fill), "missing widget rail at y={y}");
        assert!(rails.any(|r| r.fill == accent_fill), "missing shared trailing fill at y={y}");
    };
    check_slider(y_param);
    check_slider(y_pad);
    assert_eq!(*font(remove.0), egui::TextStyle::Small.resolve(&style));
    let disabled = chrome(&idle, remove).fill;
    let target = center(remove.0);
    click(&mut app, &ctx, target);
    assert_eq!(app.kit(0).len(), 1, "final pad cannot be removed");
    let add = texts(&idle, |s| s == "+ add pad");
    let stock = texts(&idle, |s| s == "stock kit");
    assert_eq!(font(add.0), font(stock.0));
    assert_eq!(chrome(&idle, add).corner_radius, chrome(&idle, stock).corner_radius);
    click(&mut app, &ctx, center(add.0));
    assert_eq!(app.kit(0).len(), 2);
    let enabled = frame(&mut app, &ctx, vec![egui::Event::PointerGone]);
    assert_ne!(chrome(&enabled, texts(&enabled, |s| s == "\u{d7}")).fill, disabled,
        "last-pad protection must visibly use the disabled theme state");
}

#[test]
fn v1098_sampler_toolbar_and_compact_layer_use_kit_fonts() {
    let (mut app, ctx) = rig("v1098-sampler", Some("sampler"));
    app.sampler_maps[0] = Some(crate::config::SamplerMapSave {
        slots: vec![crate::config::SamplerSlotSave { asset: "fixture.wav".into(), root: 60, vel: 64 }],
        ..Default::default()
    });
    for _ in 0..4 { settle_frame(&mut app, &ctx, vec![]); }
    let shapes = frame(&mut app, &ctx, vec![]);
    let style = ctx.style_of(ctx.theme());
    let (sample, _) = texts(&shapes, |s| s == "sample:");
    assert_eq!(*font(sample), egui::TextStyle::Body.resolve(&style));
    assert_eq!(color(sample), style.visuals.strong_text_color());
    let (asset, _) = texts(&shapes, |s| s.starts_with("#0  "));
    assert_eq!(*font(asset), egui::TextStyle::Button.resolve(&style));
    for s in ["mode \u{b7}", "hard cutoff", "crossfade", "+ add sample", "\u{d7}"] {
        let (g, _) = texts(&shapes, |t| t == s);
        assert_eq!(*font(g), egui::TextStyle::Small.resolve(&style), "{s}");
    }
    let layer = texts(&shapes, |s| s.starts_with("#1 fixture")).0;
    assert_eq!(*font(layer), egui::TextStyle::Small.resolve(&style));
    ctx.fonts_mut(|f| {
        for c in ['\u{b7}', '\u{d7}', '\u{266a}'] {
            assert!(f.has_glyph(font(layer), c), "compact instrument glyph {c}");
        }
    });
}

#[test]
fn v1098_native_controls_style_inventory() {
    let src = crate::ui::ui_src().split("\nmod tests").next().unwrap();
    let body = |start: &str, end: &str| {
        let (_, rest) = src.split_once(start).expect(start);
        rest.split_once(end).expect(end).0
    };
    let drums = body("fn drum_win_body(", "fn drum_step_off(");
    let sampler = body("fn smap_body(", "fn synth_sliders_window(");
    let synth = body("fn synth_sliders_body(", "fn auto_open_synth_gui(");
    let (synth, pads) = synth.split_once("// --- v30-batch-2: drum kit").unwrap();
    for (name, region, notes, chips, sliders, bars) in [
        ("drums", drums, 1, 4, 1, 0), // v3940: the pad controls it shares with the kit
        ("key map", sampler, 5, 5, 0, 1),
        ("synth/asset picker", synth, 3, 0, 1, 1),
        ("kit pads", pads, 2, 1, 0, 1),
    ] {
        for (needle, count) in [("kit::dialog_note(", notes), ("kit::chip(", chips),
            ("kit::filled_slider(", sliders), ("presetbar::render(", bars)] {
            assert_eq!(region.matches(needle).count(), count, "{name}: {needle}");
        }
        assert!(!region.contains(".small()"), "{name}: local text style drift");
        assert!(!region.contains("Slider::new("), "{name}: local slider chrome");
    }
    assert!(drums.contains("kit::transport_label("));
    assert!(synth.contains("kit::section_title(\"sample:\")"));
    assert!(drums.contains("kit::KIT_VELOCITY_W, crate::kit::CLIP_SLIDER_H"));
    for shared in ["pad_name_box(", "pad_sound_rows(", "pad_velocity(", "pad_mute(", "pad_preview("] {
        assert_eq!(pads.matches(shared).count(), 1, "kit pads: {shared}");
    }
    let clip = body("// gain, in dB (the house convention:", "{name}: {label} {}\", sample_header_tools::fade_length(");
    assert_eq!(clip.matches("kit::filled_slider(").count(), 2, "main gain/fade reference");
}
