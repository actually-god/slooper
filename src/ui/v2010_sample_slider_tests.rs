// v2010 (card t_9458ec46): every number in the sample editor has a slider next
// to its box, in the editor window and in the selected-clip strip. The pins
// find both from the painted frame and drive them with real pointer input.

const V2010_SCREEN: egui::Vec2 = egui::vec2(1440.0, 853.0);

struct V2010Frame {
    texts: Vec<(String, egui::Rect, egui::Rect)>,
    rects: Vec<(egui::Rect, egui::Rect)>,
}

/// A painted number: its rail, the number's text, and the box around it.
#[derive(Debug)]
struct V2010Number {
    rail: egui::Rect,
    knob_x: f32,
    value: f32,
    text: egui::Rect,
    /// The whole box, wider than the number: it also holds the unit.
    field: egui::Rect,
    clip: egui::Rect,
}

fn v2010_frame(app: &mut App, ctx: &egui::Context, size: egui::Vec2, events: Vec<egui::Event>) -> V2010Frame {
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let mut f = V2010Frame { texts: Vec::new(), rects: Vec::new() };
    for cs in &out.shapes {
        match &cs.shape {
            egui::Shape::Text(t) => {
                f.texts.push((t.galley.text().trim().to_owned(), t.galley.rect.translate(t.pos.to_vec2()), cs.clip_rect));
            }
            egui::Shape::Rect(r) => f.rects.push((r.rect, cs.clip_rect)),
            _ => {}
        }
    }
    drop(ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point));
    out.textures_delta.clear();
    f
}

/// Read the slider and box to the right of the last painted `label` (the
/// editor paints after the strip).
fn v2010_number(app: &mut App, ctx: &egui::Context, size: egui::Vec2, label: &str) -> V2010Number {
    let f = v2010_frame(app, ctx, size, vec![]);
    v2010_find(&f, ctx, egui::Rect::EVERYTHING, label).unwrap_or_else(|| panic!("missing caption {label:?} at {size:?}"))
}

/// The same from one painted frame, for a caption clipped to `within`. The
/// window's own clip keeps the strip's same-named captions out.
fn v2010_find(f: &V2010Frame, ctx: &egui::Context, within: egui::Rect, label: &str) -> Option<V2010Number> {
    let (_, cap, clip) = f.texts.iter().rev().find(|(s, r, c)| {
        s == label && r.height() <= 11.0 && c.expand(0.5).contains_rect(*r) && within.expand(4.0).contains_rect(*c)
    })?;
    let on_row = |r: egui::Rect, c: egui::Rect| {
        c == *clip && r.min.x >= cap.max.x - 0.5 && (r.center().y - cap.center().y).abs() <= 4.0
    };
    let rail_h = ctx.style_of(ctx.theme()).spacing.slider_rail_height;
    // egui paints the full rail, its fill, then the knob.
    let (i, (rail, _)) = f.rects.iter().enumerate()
        .filter(|(_, (r, c))| on_row(*r, *c) && (r.height() - rail_h).abs() < 0.1)
        .min_by(|a, b| a.1.0.min.x.total_cmp(&b.1.0.min.x).then(a.0.cmp(&b.0)))
        .unwrap_or_else(|| panic!("{label:?} has no slider"));
    let knob_x = f.rects[i + 2].0.center().x;
    let (value, text, _) = f.texts.iter()
        .filter(|(_, r, c)| on_row(*r, *c) && r.min.x > rail.max.x)
        .min_by(|a, b| a.1.min.x.total_cmp(&b.1.min.x))
        .unwrap_or_else(|| panic!("{label:?} has no box"));
    // The box is the smallest painted rect around its number.
    let (field, _) = f.rects.iter()
        .filter(|(r, c)| c == clip && r.contains_rect(*text))
        .min_by(|a, b| a.0.area().total_cmp(&b.0.area()))
        .unwrap_or_else(|| panic!("{label:?} box has no frame"));
    Some(V2010Number {
        rail: *rail,
        knob_x,
        value: value.parse().unwrap_or_else(|_| panic!("{label:?} box reads {value:?}")),
        text: *text,
        field: *field,
        clip: *clip,
    })
}

#[track_caller]
fn v2010_apart(a: &V2010Number, b: &V2010Number, label: &str) {
    assert!(!a.rail.union(a.field).intersects(b.rail.union(b.field)), "{label} overlaps another input: {a:?} {b:?}");
}

#[track_caller]
fn v2010_fits(n: &V2010Number, label: &str) {
    let clip = n.clip.expand(0.5);
    assert!(clip.contains_rect(n.rail) && clip.contains_rect(n.field), "{label} is cut off: {n:?}");
    assert!(n.rail.max.x < n.field.min.x, "{label}: slider and box overlap: {n:?}");
}

/// Wheel the window `win` until the row of `label` is above the fold.
fn v2010_scroll_to(app: &mut App, ctx: &egui::Context, win: egui::Rect, label: &str) -> (V2010Frame, V2010Number) {
    let over = win.left_bottom() + egui::vec2(20.0, -20.0);
    // All the way up first, then down a step at a time.
    for delta in std::iter::once(100.0).chain(std::iter::repeat_n(-1.0, 40)) {
        v2010_frame(app, ctx, V2010_SCREEN, vec![moved(over), egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, delta),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        }]);
        for _ in 0..30 {
            v2010_frame(app, ctx, V2010_SCREEN, vec![]);
        }
        let f = v2010_frame(app, ctx, V2010_SCREEN, vec![]);
        if let Some(n) = v2010_find(&f, ctx, win, label)
            .filter(|n| n.field.min.y >= n.clip.min.y && n.field.max.y <= n.clip.max.y)
        {
            return (f, n);
        }
    }
    panic!("{label:?} never scrolls into view in {win:?}");
}

fn v2010_drag_rail(app: &mut App, ctx: &egui::Context, n: &V2010Number, to: f32, button: egui::PointerButton) {
    let y = n.rail.center().y;
    let at = |t: f32| egui::pos2(egui::lerp(n.rail.x_range(), t), y);
    frame(app, ctx, vec![moved(at(0.5))]);
    frame(app, ctx, vec![btn(at(0.5), button, true)]);
    for t in [0.5 + (to - 0.5) * 0.5, to] {
        frame(app, ctx, vec![moved(at(t))]);
    }
    frame(app, ctx, vec![btn(at(to), button, false)]);
    frame(app, ctx, vec![moved(egui::pos2(1.0, 1.0))]);
}

fn v2010_type(app: &mut App, ctx: &egui::Context, n: &V2010Number, typed: &str) {
    click_pt(app, ctx, n.text.center());
    frame(app, ctx, vec![]);
    frame(app, ctx, vec![egui::Event::Text(typed.to_owned())]);
    let none = egui::Modifiers::NONE;
    frame(app, ctx, vec![key_ev(egui::Key::Enter, none), key_up(egui::Key::Enter, none)]);
    frame(app, ctx, vec![]);
}

type V2010Get = fn(&SampleEdit) -> Option<f32>;

/// v3050: a stored fade as its box reads on a one-second sample, in percent.
fn v2010_percent(ms: f32) -> Option<f32> {
    Some((ms * 1e3).round() / 1e4)
}

/// (editor caption, strip caption, value on a one-second sample, a value to type)
const V2010_NUMBERS: [(&str, Option<&str>, V2010Get, f32); 11] = [
    ("pitch", Some("pitch"), |e| Some(e.pitch_cents), -350.0),
    ("start", None, |e| Some(e.bend_start_cents), 700.0),
    ("end", None, |e| Some(e.bend_end_cents), -1200.0),
    ("fade in", Some("fade in"), |e| v2010_percent(e.fade_in_ms), 12.0),
    ("fade out", Some("fade out"), |e| v2010_percent(e.fade_out_ms), 5.0),
    ("attack skip", Some("attack skip"), |e| Some(e.attack_offset_ms), 7.0),
    ("tail cut", Some("tail cut"), |e| Some(e.tail_cut_ms), 9.0),
    ("attack", None, |e| e.env_attack_ms, 3.0),
    ("decay", None, |e| e.env_decay_ms, 40.0),
    ("sustain", None, |e| e.env_sustain, 0.25),
    ("release", None, |e| e.env_release_ms, 120.0),
];

fn v2010_rig(tag: &str, frames: usize) -> (App, egui::Context, String) {
    let (mut app, ctx, asset, key) = v1105_selected_sample(tag);
    app.sample_rate = 48_000;
    app.assets[asset as usize].data = vec![0.25; frames].into();
    app.sample_header_tools.extend(["pitch", "attack-skip", "tail-cut"].map(str::to_owned));
    (app, ctx, key)
}

fn v2010_open(app: &mut App, ctx: &egui::Context, key: &str, size: egui::Vec2) {
    app.sample_edit_win = Some(key.to_owned());
    for _ in 0..4 {
        v2010_frame(app, ctx, size, vec![]);
    }
}

#[test]
fn v2010_every_number_has_a_slider_and_a_box_that_agree() {
    let (mut app, ctx, key) = v2010_rig("v2010-agree", 48_000);
    let stored = |app: &App, get: V2010Get| get(&app.sample_edits.get(&key).cloned().unwrap_or_default());
    for editor in [false, true] {
        if editor {
            app.sample_edits.clear();
            v2010_open(&mut app, &ctx, &key, V2010_SCREEN);
        }
        for (caption, strip, get, typed) in V2010_NUMBERS {
            let Some(label) = (if editor { Some(caption) } else { strip }) else { continue };
            // An earlier pitch would change the length the fades are a share of.
            app.se_commit(&key, SampleEdit::default(), false);
            let n = v2010_number(&mut app, &ctx, V2010_SCREEN, label);
            let before = app.sample_edits.get(&key).cloned();
            v2010_drag_rail(&mut app, &ctx, &n, 0.9, egui::PointerButton::Secondary);
            assert_eq!(app.sample_edits.get(&key), before.as_ref(), "{label}: a right-drag is not an edit");

            v2010_drag_rail(&mut app, &ctx, &n, 0.8, egui::PointerButton::Primary);
            let dragged = stored(&app, get).unwrap_or_else(|| panic!("{label}: the slider sets the value"));
            assert!(dragged != n.value, "{label}: the slider moves the value: {dragged}");
            let n = v2010_number(&mut app, &ctx, V2010_SCREEN, label);
            assert_eq!(n.value, dragged, "{label}: the box shows exactly what the slider set");
            let knob = n.knob_x;

            v2010_type(&mut app, &ctx, &n, &typed.to_string());
            assert_eq!(stored(&app, get), Some(typed), "{label}: the box still takes typed values");
            let n = v2010_number(&mut app, &ctx, V2010_SCREEN, label);
            assert_eq!(n.value, typed);
            assert!((n.knob_x - knob).abs() > 2.0, "{label}: the slider follows the box: {knob} -> {}", n.knob_x);
        }
    }
}

#[test]
fn v2010_short_times_are_easy_on_short_and_long_samples() {
    for (secs, len_ms) in [(0.2f64, 200.0f32), (60.0, 60_000.0)] {
        let (mut app, ctx, key) = v2010_rig("v2010-times", (secs * 48_000.0) as usize);
        v2010_open(&mut app, &ctx, &key, V2010_SCREEN);
        let fades: [(&str, V2010Get); 2] = [("fade in", |e| Some(e.fade_in_ms)), ("fade out", |e| Some(e.fade_out_ms))];
        let trims = V2010_NUMBERS[5..7].iter().map(|n| (n.0, n.2));
        for (label, get) in fades.into_iter().chain(trims) {
            let n = v2010_number(&mut app, &ctx, V2010_SCREEN, label);
            let mut set = |t| {
                v2010_drag_rail(&mut app, &ctx, &n, t, egui::PointerButton::Primary);
                let ms = get(&app.sample_edits.get(&key).cloned().unwrap_or_default()).unwrap();
                let named = if label.starts_with("fade") {
                    let shown = v2010_number(&mut app, &ctx, V2010_SCREEN, label).value;
                    format!("{label} {shown} % ({} ms)", (ms * 10.0).round() / 10.0)
                } else {
                    format!("{label} {ms} ms")
                };
                assert!(app.status.contains(&named), "{label} {ms}: the status names it: {}", app.status);
                ms
            };
            let quarter = set(0.25);
            assert!((1.0..=20.0).contains(&quarter), "{label}, {secs} s: a quarter of the slider sets {quarter} ms");
            assert_eq!(set(1.0), len_ms, "{label}: the slider ends at the sample's length");
            assert_eq!(set(0.0), 0.0, "{label}: and starts at none");
        }
    }
}

#[test]
fn v2010_times_can_be_typed_past_the_end_of_a_short_sample() {
    // 0.2 s: the sliders end at 200 ms, the boxes still go up to 60000 ms.
    let (mut app, ctx, key) = v2010_rig("v2010-typed", 9_600);
    for editor in [false, true] {
        if editor {
            app.sample_edits.clear();
            v2010_open(&mut app, &ctx, &key, V2010_SCREEN);
        }
        for (caption, strip, get, _) in &V2010_NUMBERS[5..7] {
            let label = if editor { *caption } else { strip.unwrap() };
            for (typed, kept) in [("6000", 6000.0), ("60000", 60_000.0), ("70000", 60_000.0)] {
                let n = v2010_number(&mut app, &ctx, V2010_SCREEN, label);
                v2010_type(&mut app, &ctx, &n, typed);
                let stored = get(&app.sample_edits.get(&key).cloned().unwrap_or_default());
                assert_eq!(stored, Some(kept), "{label}: typing {typed} ms");
                let n = v2010_number(&mut app, &ctx, V2010_SCREEN, label);
                assert_eq!(n.value, kept, "{label}: the box keeps showing it");
                assert!((n.knob_x - n.rail.max.x).abs() < 12.0, "{label}: the slider rests at its end: {n:?}");
            }
        }
    }
}

#[test]
fn v2010_showing_the_controls_never_changes_a_value() {
    let (mut app, ctx, key) = v2010_rig("v2010-open", 4_800);
    app.sample_header_tools.extend(["stretch".to_owned(), "envelope_adsr".to_owned()]);
    // Past the 100 ms slider, past the boxes' own limits, and off the readout's grid.
    let edit = SampleEdit {
        pitch_cents: 3000.4,
        bend_start_cents: -2500.0,
        bend_end_cents: 0.25,
        stretch: 6.0,
        fade_in_ms: 5000.0,
        fade_out_ms: 1.234,
        attack_offset_ms: 90_000.0,
        tail_cut_ms: 0.04,
        env_decay_ms: Some(7000.0),
        ..Default::default()
    };
    app.sample_edits.insert(key.clone(), edit.clone());
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    assert_eq!(app.sample_edits[&key], edit, "the clip strip leaves the values alone");
    v2010_open(&mut app, &ctx, &key, V2010_SCREEN);
    assert_eq!(app.sample_edits[&key], edit, "so does the editor, with attack, sustain and release still on auto");
    let fade = v2010_number(&mut app, &ctx, V2010_SCREEN, "fade in");
    assert_eq!(fade.value, 100.0, "a fade longer than the sample covers all of it");
    v2010_type(&mut app, &ctx, &fade, "60");
    assert_eq!(app.sample_edits[&key], SampleEdit { fade_in_ms: 60.0, ..edit }, "typing changes that fade alone");
}

#[test]
fn v2010_rows_wrap_without_clipping() {
    let small = egui::vec2(780.0, 480.0);
    let (mut app, ctx, key) = v2010_rig("v2010-wrap", 48_000);
    app.sample_edits.insert(key.clone(), SampleEdit {
        fade_in_ms: 60_000.0, fade_out_ms: 60_000.0, attack_offset_ms: 60_000.0, tail_cut_ms: 60_000.0,
        ..Default::default()
    });
    for _ in 0..4 {
        v2010_frame(&mut app, &ctx, small, vec![]);
    }
    for label in V2010_NUMBERS.iter().filter_map(|n| n.1) {
        v2010_fits(&v2010_number(&mut app, &ctx, small, label), label);
    }

    // Drag the editor's right edge in until its rows no longer fit on one line.
    v2010_open(&mut app, &ctx, &key, V2010_SCREEN);
    let win = |ctx: &egui::Context| ctx.memory(|m| m.area_rect(egui::Id::new(("sewin", key.clone())))).expect("editor window");
    let wide = win(&ctx);
    let edge = egui::pos2(wide.max.x, wide.center().y);
    v63_drag(&mut app, &ctx, edge, edge - egui::vec2(300.0, 0.0));
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    let narrow = win(&ctx);
    assert!(narrow.width() < wide.width() - 200.0, "the editor got narrower: {wide:?} -> {narrow:?}");
    let start = v2010_number(&mut app, &ctx, V2010_SCREEN, "start");
    let end = v2010_number(&mut app, &ctx, V2010_SCREEN, "end");
    assert!(end.rail.min.y > start.rail.max.y, "the bend row wraps");
    for (label, ..) in &V2010_NUMBERS {
        let (f, n) = v2010_scroll_to(&mut app, &ctx, narrow, label);
        v2010_fits(&n, label);
        // Nor does it run into another input painted beside it.
        for (other, ..) in V2010_NUMBERS.iter().filter(|o| o.0 != *label) {
            if let Some(o) = v2010_find(&f, &ctx, narrow, other) {
                v2010_apart(&n, &o, label);
            }
        }
    }

    // The clip strip's ADSR pop-up holds the envelope sliders there.
    let (mut app, ctx, _) = v2010_rig("v2010-wrap-adsr", 48_000);
    app.sample_header_tools.insert("envelope_adsr".to_owned());
    for _ in 0..4 {
        v2010_frame(&mut app, &ctx, small, vec![]);
    }
    let f = v2010_frame(&mut app, &ctx, small, vec![]);
    let (_, button, _) = f.texts.iter()
        .find(|(s, r, c)| s == "ADSR" && c.expand(0.5).contains_rect(*r))
        .expect("the strip shows the ADSR button");
    let at = button.center();
    for events in [
        vec![moved(at)],
        vec![btn(at, egui::PointerButton::Primary, true)],
        vec![btn(at, egui::PointerButton::Primary, false)],
        vec![],
        vec![],
    ] {
        v2010_frame(&mut app, &ctx, small, events);
    }
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, small);
    let mut seen: Vec<V2010Number> = Vec::new();
    for (label, ..) in &V2010_NUMBERS[7..] {
        let mut n = v2010_number(&mut app, &ctx, small, label);
        n.clip = n.clip.intersect(screen);
        v2010_fits(&n, label);
        for o in &seen {
            v2010_apart(&n, o, label);
        }
        seen.push(n);
    }
}
