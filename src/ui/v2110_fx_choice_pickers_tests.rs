// v2110 (card t_536280a3): the other effect settings with a few choices are
// dropdowns. Auto Pan and Stereo Spread draw their own canvas, the Chorus and
// the Flanger use the standard parameter window.
// The UI pin drives the real editor window through `ui_root`.

use super::tests::{click_pt, frame, headless_app, moved, test_time};
use super::*;

struct Case {
    stem: &'static str,
    k: usize,
    label: &'static str,
    names: &'static [&'static str],
    /// Saved values between two choices, and the choice each one plays.
    between: &'static [(f32, usize)],
}

const VOICES: &[&str] = &["1", "2", "3", "4"];
const CASES: [Case; 6] = [
    Case { stem: "autopan", k: 0, label: "pan shape", names: &["sine", "tri", "square", "saw"], between: &[(0.9, 0), (1.7, 1), (2.6, 2)] },
    Case { stem: "autopan", k: 5, label: "vol shape", names: &["sine", "tri", "square", "saw", "hold"], between: &[(0.6, 0), (2.9, 2), (3.9, 3)] },
    Case { stem: "autopan", k: 10, label: "host", names: &["free", "song"], between: &[(0.5, 0), (0.51, 1)] },
    Case { stem: "spread", k: 4, label: "flip R", names: &["off", "on"], between: &[(0.49, 0), (0.5, 1)] },
    Case { stem: "chorus", k: 7, label: "voices", names: VOICES, between: &[(1.9, 0), (2.7, 1), (3.99, 2)] },
    Case { stem: "flanger", k: 4, label: "voices", names: VOICES, between: &[(1.5, 0), (2.7, 1), (3.6, 2)] },
];

/// The declared minimum plus the choice: what the slider held for it.
fn value_of(c: &Case, i: usize) -> f32 {
    if c.label == "voices" { 1.0 + i as f32 } else { i as f32 }
}

/// Unclipped texts of one frame, in paint order.
fn texts(app: &mut App, ctx: &egui::Context) -> Vec<(String, egui::Rect)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    out.textures_delta.clear();
    out.shapes
        .iter()
        .filter_map(|s| {
            let egui::Shape::Text(t) = &s.shape else { return None };
            let r = t.galley.rect.translate(t.pos.to_vec2());
            s.clip_rect.contains_rect(r).then(|| (t.galley.text().to_string(), r))
        })
        .collect()
}

/// Kit widgets of the open editor, by label.
fn widgets(app: &mut App, ctx: &egui::Context) -> std::collections::BTreeMap<String, egui::Rect> {
    crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
    frame(app, ctx, vec![]);
    crate::fxgui::KIT_PROBE.lock().unwrap().borrow().iter().cloned().collect()
}

fn pump(app: &mut App, ctx: &egui::Context, n: usize) {
    for _ in 0..n {
        frame(app, ctx, vec![]);
    }
}

/// The dropdown's slot, after checking that it shows `want` and its caption.
fn shows(app: &mut App, ctx: &egui::Context, c: &Case, want: &str) -> egui::Rect {
    let slot = *widgets(app, ctx)
        .get(c.label)
        .unwrap_or_else(|| panic!("{}: no control named {}", c.stem, c.label));
    let inside: Vec<String> =
        texts(app, ctx).into_iter().filter(|(_, r)| slot.contains(r.center())).map(|(t, _)| t).collect();
    // Whatever the window covers is painted before it.
    assert!(inside.ends_with(&[want.into(), c.label.into()]), "{}: {want} not in {inside:?}", c.stem);
    slot
}

fn row_params(app: &App) -> Vec<f32> {
    match &app.fx_rows[0][0] {
        ChainRow::Script { params, .. } => params.clone(),
        _ => panic!("script row"),
    }
}

fn open_with(app: &mut App, ctx: &egui::Context, c: &Case, v: f32) {
    app.fx_rows[0].clear();
    app.add_fx_script(0, c.stem);
    if let ChainRow::Script { params, .. } = &mut app.fx_rows[0][0] {
        params[c.k] = v;
    }
    app.rebuild_fx(0);
    open_window(app, ctx, c);
}

/// Opens the editor; the standard window is scrolled down to `voices`.
fn open_window(app: &mut App, ctx: &egui::Context, c: &Case) {
    app.open_fx_editor(0, 0);
    pump(app, ctx, 5);
    if c.label != "voices" {
        return;
    }
    let at = widgets(app, ctx)["rate"].center();
    for _ in 0..12 {
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -60.0),
            phase: egui::TouchPhase::Move,
            modifiers: Default::default(),
        };
        frame(app, ctx, vec![moved(at), wheel]);
    }
    pump(app, ctx, 30);
}

#[test]
fn v2110_effect_choices_are_named_pickers() {
    if !fx::rustc_available() {
        return;
    }
    let mut app = headless_app("v2110-pick");
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);

    for c in &CASES {
        // A value between two choices shows the one that plays, and stays.
        for &(v, i) in c.between {
            open_with(&mut app, &ctx, c, v);
            shows(&mut app, &ctx, c, c.names[i]);
            assert_eq!(row_params(&app)[c.k], v, "opening the window changes nothing");
        }

        // Pick every choice in turn, ending on the first.
        open_with(&mut app, &ctx, c, value_of(c, 0));
        let before = row_params(&app);
        let mut slot = shows(&mut app, &ctx, c, c.names[0]);
        for i in (1..c.names.len()).chain([0]) {
            click_pt(&mut app, &ctx, egui::pos2(slot.left() + 20.0, slot.center().y));
            pump(&mut app, &ctx, 2);
            let painted = texts(&mut app, &ctx);
            let entry = |name: &str| {
                painted
                    .iter()
                    .rfind(|(t, r)| t == name && slot.x_range().contains(r.center().x) && !slot.y_range().contains(r.center().y))
                    .unwrap_or_else(|| panic!("{} {}: {name} is not listed", c.stem, c.label))
                    .1
            };
            c.names.iter().for_each(|n| _ = entry(n));
            let at = entry(c.names[i]).center();
            click_pt(&mut app, &ctx, at);
            pump(&mut app, &ctx, 2);
            let mut want = before.clone();
            want[c.k] = value_of(c, i);
            assert_eq!(row_params(&app), want, "{} {}: only this param changed", c.stem, c.label);
            assert_eq!(app.fx_editors.last().unwrap().inst.param(c.k), want[c.k]);
            assert!(app.status.ends_with(&format!(": {}: {}", c.label, c.names[i])), "{}", app.status);
            slot = shows(&mut app, &ctx, c, c.names[i]);
        }

        // Right-click opens the automation menu, on the control and its caption.
        for x in [slot.left() + 20.0, slot.right() - 4.0] {
            // The menu of the first click would cover the caption for a frame.
            app.value_menu = None;
            pump(&mut app, &ctx, 2);
            let at = egui::pos2(x, slot.center().y);
            for pressed in [true, false] {
                let button = egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Secondary,
                    pressed,
                    modifiers: Default::default(),
                };
                frame(&mut app, &ctx, vec![moved(at), button]);
            }
            let (t, target, v, _) = app.value_menu.clone().unwrap_or_else(|| panic!("{} {}: no menu at {at:?} of {slot:?}", c.stem, c.label));
            assert_eq!((t, target, v), (0, format!("fx:0:{}", c.k), 0.0), "{} at x {x}", c.label);
        }
        app.value_menu = None;

        // It takes the place of the slider: clear of every other control, and
        // in the standard window its caption starts where theirs do.
        let w = widgets(&mut app, &ctx);
        for (label, r) in w.iter().filter(|(l, _)| *l != c.label) {
            assert!(!r.intersects(slot), "{}: {label} {r:?} meets {slot:?}", c.stem);
        }
        if c.label == "voices" {
            let painted = texts(&mut app, &ctx);
            let left = |name: &str| painted.iter().rfind(|(t, _)| t == name).unwrap().1.left();
            assert!((left("voices") - left("mix")).abs() <= 1.0, "{} vs {}", left("voices"), left("mix"));
        }
    }

    // An in-between value survives a project save and load as it was.
    let c = &CASES[5];
    open_with(&mut app, &ctx, c, 2.7);
    app.do_save("v2110");
    app.fx_editors.clear();
    app.fx_rows[0].clear();
    app.test_load_all(&crate::project::project_path(&app.projects_dir(), "v2110"));
    assert_eq!(row_params(&app)[c.k], 2.7);
    open_window(&mut app, &ctx, c);
    shows(&mut app, &ctx, c, "2");
}

/// What the dropdown shows for a value is what that value plays: the output
/// equals the named choice's, bit for bit, and no two choices sound alike.
#[test]
fn v2110_every_choice_sounds_like_its_slider_value() {
    if !fx::rustc_available() {
        return;
    }
    let app = headless_app("v2110-sound");
    let render = |c: &Case, v: f32| -> Vec<(u32, u32)> {
        let mut p: Vec<f32> =
            app.fx_registry.desc(c.stem).unwrap().params.iter().map(|p| p.default).collect();
        if c.stem == "autopan" {
            p[7] = 0.7; // tremolo depth: at the default 0 no vol shape is audible
        }
        p[c.k] = v;
        let inst = app.fx_registry.create_instance(c.stem, 48_000.0, &p).unwrap();
        inst.push_sync(&fx::SyncInfoV1::block(9_000, true, 97.0, 4.0, 48_000.0));
        (0..48_000)
            .map(|i| {
                let t = i as f32 * std::f32::consts::TAU / 48_000.0;
                let (l, r) = inst.process_private_st((t * 220.0).sin() * 0.5, (t * 331.0).sin() * 0.4);
                (l.to_bits(), r.to_bits())
            })
            .collect()
    };
    for c in &CASES {
        let choices: Vec<_> = (0..c.names.len()).map(|i| render(c, value_of(c, i))).collect();
        for i in 1..choices.len() {
            assert!(!choices[..i].contains(&choices[i]), "{} {}: choice {i} is a duplicate", c.stem, c.label);
        }
        for &(v, i) in c.between {
            assert!(render(c, v) == choices[i], "{} {}: {v} plays {}", c.stem, c.label, c.names[i]);
        }
    }
}
