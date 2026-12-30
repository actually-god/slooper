//! v2100 (card t_80b062f0): tri_osc's waveform and octave are dropdowns of
//! names. Pins drive the real synth window through `ui_root` and listen to the
//! real script.
use super::tests::{headless_app, moved, test_time, v377_combo};
use super::v1093_native_synth_scroll_pins::{extent, Kind, SCREEN};
use super::*;

/// Param index and choices.
const WAVE: (usize, [&str; 4]) = (1, ["sine", "triangle", "saw", "square"]);
const OCT: (usize, [&str; 4]) = (2, ["-2", "-1", "0", "+1"]);
const SR: f64 = 48_000.0;

fn btn(pos: egui::Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() }
}

/// One frame with the app's key handling, where undo steps are taken.
fn run(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> Vec<egui::epaint::ClippedShape> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let mut out = ctx.run_ui(raw, |ui| {
        app.handle_shortcuts(ui.ctx());
        app.ui_root(ui);
    });
    let shapes = std::mem::take(&mut out.shapes);
    let _ = ctx.tessellate(shapes.clone(), out.pixels_per_point);
    out.textures_delta.clear();
    shapes
}

fn settle(app: &mut App, ctx: &egui::Context) {
    for _ in 0..3 {
        run(app, ctx, vec![]);
    }
}

/// `stem` on track 0 in a floating window tall enough for every row.
fn open(tag: &str, stem: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    app.show_rack = false;
    app.show_mixer = false;
    app.show_master = false;
    show(&mut app, &ctx, stem);
    (app, ctx)
}

fn show(app: &mut App, ctx: &egui::Context, stem: &str) {
    app.set_track_synth_stem(0, stem);
    assert!(app.track_synth_inst[0].is_some(), "{stem} must bind: {}", app.status);
    app.synth_win = Some(0);
    settle(app, ctx);
    let pos = app.dyn_wins.iter().position(|w| w.kind == DynKind::Synth(0)).expect("synth window");
    app.dyn_wins[pos].dock = [0, 1, 0];
    extent(app, ctx, 4 + pos, Kind::Synth, [20.0, 20.0, 580.0, 780.0]);
}

fn inst(app: &App) -> std::sync::Arc<crate::synth::Instance> {
    match app.track_synth_inst[0].as_ref().map(|h| h.as_ref()) {
        Some(SynthHandle::Script(i)) => i.clone(),
        _ => panic!("script synth expected: {}", app.status),
    }
}

/// Visible texts, in paint order.
fn texts(app: &mut App, ctx: &egui::Context) -> Vec<(String, egui::Rect)> {
    run(app, ctx, vec![])
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if s.clip_rect.contains(t.pos) => {
                Some((t.galley.text().to_string(), t.galley.rect.translate(t.pos.to_vec2())))
            }
            _ => None,
        })
        .collect()
}

fn text(app: &mut App, ctx: &egui::Context, want: &str) -> egui::Rect {
    let all = texts(app, ctx);
    let hit = all.iter().rev().find(|(s, _)| s == want);
    hit.unwrap_or_else(|| panic!("{want:?} is not visible in {all:?}")).1
}

/// The text of the control left of the caption `label`.
fn shown(app: &mut App, ctx: &egui::Context, label: &str) -> (String, egui::Rect) {
    let cap = text(app, ctx, label);
    let row: Vec<_> = texts(app, ctx)
        .into_iter()
        .filter(|(s, r)| !s.is_empty() && (r.center().y - cap.center().y).abs() < 6.0 && r.right() < cap.left())
        .collect();
    assert_eq!(row.len(), 1, "{label}: {row:?}");
    row[0].clone()
}

fn click(app: &mut App, ctx: &egui::Context, at: egui::Pos2, button: egui::PointerButton) {
    run(app, ctx, vec![moved(at)]);
    run(app, ctx, vec![btn(at, button, true)]);
    run(app, ctx, vec![btn(at, button, false)]);
    run(app, ctx, vec![]);
}

/// Open the dropdown at `label`, check it lists `all`, choose `name`.
fn pick(app: &mut App, ctx: &egui::Context, label: &str, all: &[&str], name: &str) {
    let at = shown(app, ctx, label).1.center();
    click(app, ctx, at, egui::PointerButton::Primary);
    for n in all {
        text(app, ctx, n);
    }
    let at = text(app, ctx, name).center();
    click(app, ctx, at, egui::PointerButton::Primary);
    settle(app, ctx);
}

/// 0.2 s of A4 from a fresh voice with `values`: one plain oscillator, filter open.
fn render(app: &App, values: &[f32]) -> Vec<f32> {
    let mut v = values.to_vec();
    for (k, x) in [(0, 0.8), (3, 0.0), (4, 0.0), (5, 16_000.0), (6, 0.0), (7, 0.0), (8, 0.001), (10, 0.0)] {
        v[k] = x;
    }
    let voice = app.synth_registry.create_instance("tri_osc", SR, &v).expect("instance");
    let mut p = [0.0f32; crate::synth::MAX_PARAMS];
    voice.read_params(&mut p);
    voice.note_on(0, 69, 100);
    let mut out = vec![0.0f32; 9_600];
    // SAFETY: this test owns the instance.
    unsafe { voice.process_into(&mut out, &p) };
    out
}

/// Level at `f` Hz over the last 4800 samples.
fn level(x: &[f32], f: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (n, &s) in x.iter().enumerate().skip(4_800) {
        let ph = std::f64::consts::TAU * f * n as f64 / SR;
        re += f64::from(s) * ph.cos();
        im += f64::from(s) * ph.sin();
    }
    (re * re + im * im).sqrt() / 2_400.0
}

/// The octave a sine patch sounds at, from the loudest A.
fn heard(app: &App, octave: f32) -> i32 {
    let mut v = inst(app).values();
    (v[WAVE.0], v[OCT.0]) = (0.0, octave);
    let x = render(app, &v);
    let at = |o: &i32| level(&x, 440.0 * 2f64.powi(*o));
    (-3..=2).max_by(|a, b| at(a).total_cmp(&at(b))).unwrap()
}

/// What the script played before the dropdowns: `v + 0.5` cut toward zero.
fn old_octave(v: f32) -> i32 {
    (v.clamp(-2.0, 1.0) + 0.5) as i32
}

#[test]
fn v2100_tri_osc_choices_are_named_and_change_the_sound() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (mut app, ctx) = open("v2100-pick", "tri_osc");
    assert_eq!(shown(&mut app, &ctx, "waveform").0, "saw");
    assert_eq!(shown(&mut app, &ctx, "octave").0, "0");
    let start = inst(&app).values();

    // Second and third harmonic of each waveform, relative to the first.
    let waves = [
        ("sine", 0.0, 0.0),
        ("triangle", 0.0, 1.0 / 9.0),
        ("square", 0.0, 1.0 / 3.0),
        ("saw", 0.5, 1.0 / 3.0),
    ];
    for (name, second, third) in waves {
        pick(&mut app, &ctx, "waveform", &WAVE.1, name);
        assert_eq!(shown(&mut app, &ctx, "waveform").0, name);
        assert_eq!(app.status, format!("tri_osc: waveform: {name}"));
        let x = render(&app, &inst(&app).values());
        let f1 = level(&x, 440.0);
        for (h, want) in [(2.0, second), (3.0, third)] {
            let got = level(&x, 440.0 * h) / f1;
            assert!((got - want).abs() < 0.03, "{name}: harmonic {h} is {got}, not {want}");
        }
    }
    for (i, name) in OCT.1.into_iter().enumerate() {
        // Leave the choice first, so that every pick is a change.
        pick(&mut app, &ctx, "octave", &OCT.1, OCT.1[(i + 1) % 4]);
        pick(&mut app, &ctx, "octave", &OCT.1, name);
        assert_eq!(shown(&mut app, &ctx, "octave").0, name);
        assert_eq!(app.status, format!("tri_osc: octave: {name}"));
        let v = inst(&app).values();
        assert_eq!(heard(&app, v[OCT.0]), i as i32 - 2, "{name} plays that octave");
        assert_eq!(app.track_synth_params[0], v, "the project row follows");
        assert_eq!((v[0], &v[3..]), (start[0], &start[3..]), "nothing else moved");
    }

    // Two octaves down survives a named preset and a saved project.
    pick(&mut app, &ctx, "octave", &OCT.1, "-2");
    app.synth_preset_name = "low".into();
    app.synth_preset_save(0);
    app.do_save("v2100");
    let pick_other = |app: &mut App| {
        pick(app, &ctx, "octave", &OCT.1, "+1");
        assert_eq!(heard(app, inst(app).values()[OCT.0]), 1);
    };
    pick_other(&mut app);
    app.synth_preset_apply(0, "low");
    assert_eq!(shown(&mut app, &ctx, "octave").0, "-2");
    pick_other(&mut app);
    app.test_load_all(&crate::project::project_path(&app.projects_dir(), "v2100"));
    app.synth_win = Some(0);
    settle(&mut app, &ctx);
    assert_eq!(shown(&mut app, &ctx, "octave").0, "-2");
    assert_eq!(heard(&app, inst(&app).values()[OCT.0]), -2);
}

#[test]
fn v2100_saved_values_sound_the_same_and_show_what_plays() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (mut app, ctx) = open("v2100-old", "tri_osc");
    let d = app.synth_registry.desc("tri_osc").unwrap().clone();
    let (wave, oct) = (&d.params[WAVE.0], &d.params[OCT.0]);

    // Every 0.01 % of the range, as automation or an old slider can hold it.
    // 0.1 % is the new value for two octaves down.
    for i in (0..=10_000).filter(|i| *i != 10) {
        let v = inst(&app).set_param_norm(OCT.0, i as f32 / 10_000.0).unwrap();
        assert_eq!(oct.choices.as_ref().unwrap().index(v) as i32 - 2, old_octave(v), "octave {v}");
        let w = inst(&app).set_param_norm(WAVE.0, i as f32 / 10_000.0).unwrap();
        assert_eq!(wave.choices.as_ref().unwrap().index(w), (w + 0.5) as usize, "waveform {w}");
    }
    // The names agree with the ear, and looking changes nothing.
    for v in [-2.0, -1.6, -1.4, -1.0, -0.4, 0.4, 0.6, 1.0] {
        inst(&app).set_param(OCT.0, v);
        settle(&mut app, &ctx);
        let heard = heard(&app, v);
        assert_eq!(heard, old_octave(v), "octave {v}");
        assert_eq!(shown(&mut app, &ctx, "octave").0, OCT.1[(heard + 2) as usize], "octave {v}");
        assert_eq!(inst(&app).values()[OCT.0], v);
    }
    for (v, name) in [(0.4, "sine"), (0.6, "triangle"), (2.4, "saw"), (2.6, "square")] {
        inst(&app).set_param(WAVE.0, v);
        settle(&mut app, &ctx);
        assert_eq!(shown(&mut app, &ctx, "waveform").0, name, "waveform {v}");
        assert_eq!(inst(&app).values()[WAVE.0], v);
    }

    // Undo brings back the saved value itself, not the choice nearest to it.
    inst(&app).set_param(OCT.0, -1.6);
    settle(&mut app, &ctx);
    let steps = app.hist.undo_len();
    pick(&mut app, &ctx, "octave", &OCT.1, "+1");
    assert_eq!(app.hist.undo_len(), steps + 1, "one pick, one step");
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    settle(&mut app, &ctx);
    assert_eq!(inst(&app).values()[OCT.0], -1.6);
    assert_eq!(shown(&mut app, &ctx, "octave").0, "-1");
}

#[test]
fn v2100_choices_keep_right_click_and_automation() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (mut app, ctx) = open("v2100-auto", "tri_osc");
    let d = app.synth_registry.desc("tri_osc").unwrap().clone();
    let slider = text(&mut app, &ctx, "attack s");
    for (k, label, all) in [(WAVE.0, "waveform", WAVE.1), (OCT.0, "octave", OCT.1)] {
        let target = format!("synth:{k}");
        let pd = &d.params[k];
        let cap = text(&mut app, &ctx, label);
        assert!((cap.left() - slider.left()).abs() < 1.0, "{label} lines up: {cap:?} {slider:?}");
        for name in all {
            pick(&mut app, &ctx, label, &all, name);
            let v = inst(&app).values()[k];
            // The control and its caption open the same menu.
            for at in [shown(&mut app, &ctx, label).1.center(), cap.center()] {
                app.value_menu = None;
                click(&mut app, &ctx, at, egui::PointerButton::Secondary);
                let (t, id, n, _) = app.value_menu.take().expect("value menu");
                assert_eq!((t, id.as_str(), n), (0, target.as_str(), pd.norm(v)));
            }
            // An automation curve and the Set value box both reach the choice.
            let n = pd.norm(v);
            for typed in [None, Some(value_user_display(&target, n))] {
                inst(&app).set_param(k, if v > 0.5 { pd.min } else { pd.max });
                match typed {
                    None => assert!(inst(&app).set_param_norm(k, n).is_some()),
                    // 33.3 % is not exactly a third, but it plays the same choice.
                    Some(s) => assert!(app.apply_user_value(0, &target, &s)),
                }
                settle(&mut app, &ctx);
                assert_eq!(shown(&mut app, &ctx, label).0, name);
            }
        }
    }
    // Using a dropdown while automation records captures the pick.
    app.auto_rec[0].armed = true;
    pick(&mut app, &ctx, "octave", &OCT.1, "-2");
    let cap = app.auto_rec[0].caps.iter().find(|c| c.target == "synth:2").expect("captured");
    assert_eq!(cap.nodes.last().unwrap().v, d.params[OCT.0].norm(inst(&app).values()[OCT.0]));
}

/// Scripts without the table, or with a broken one, keep their sliders.
#[test]
fn v2100_other_synths_keep_their_sliders() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (mut app, ctx) = open("v2100-plain", "additive");
    for stem in app.synth_registry.stems() {
        let params = &app.synth_registry.desc(&stem).unwrap().params;
        let named = params.iter().filter(|p| p.choices.is_some()).count();
        assert_eq!(named, if stem == "tri_osc" { 2 } else { 0 }, "{stem}");
    }
    let src = include_str!("../../synths/tri_osc.rs");
    let edit = |from: &str, to: &str| {
        assert_eq!(src.matches(from).count(), 1, "{from}");
        src.replace(from, to)
    };
    let dir = app.synth_registry.dir().to_path_buf();
    for (stem, code) in [
        ("p_stamp", edit("abi: SLOOPER_SYNTH_META_ABI", "abi: 77")),
        ("p_index", edit("param: 2, n_choices: 4", "param: 99, n_choices: 4")),
        ("p_range", edit("value: TWO_DOWN", "value: -9.0")),
        ("p_name", edit("c\"-2\".as_ptr()", "core::ptr::null()")),
        ("p_near", edit("index_of: Some(octave_index)", "index_of: None")),
    ] {
        std::fs::write(dir.join(format!("{stem}.rs")), code).unwrap();
    }
    app.synth_registry.rescan();
    let has = |app: &App, stem: &str| {
        let d = app.synth_registry.desc(stem);
        let d = d.unwrap_or_else(|| panic!("{stem}: {:?}", app.synth_registry.errors()));
        [WAVE.0, OCT.0].map(|k| d.params[k].choices.is_some())
    };
    assert_eq!(has(&app, "p_stamp"), [false, false]);
    for stem in ["p_index", "p_range", "p_name"] {
        assert_eq!(has(&app, stem), [true, false], "{stem}");
    }
    let near = app.synth_registry.desc("p_near").unwrap().params[OCT.0].choices.clone().unwrap();
    assert_eq!([-2.0, -0.9, 0.4, 0.6].map(|v| near.index(v)), [1, 2, 2, 3], "no rule = the nearest value");

    // The slider still shows its number and still drags.
    show(&mut app, &ctx, "p_stamp");
    assert_eq!(shown(&mut app, &ctx, "octave").0, "0.00");
    let cap = text(&mut app, &ctx, "octave");
    let left = text(&mut app, &ctx, "Output waveform / spectrum").left();
    let from = egui::pos2(left + 50.0, cap.center().y);
    let to = from - egui::vec2(300.0, 0.0);
    run(&mut app, &ctx, vec![moved(from)]);
    run(&mut app, &ctx, vec![btn(from, egui::PointerButton::Primary, true)]);
    run(&mut app, &ctx, vec![moved(to)]);
    run(&mut app, &ctx, vec![btn(to, egui::PointerButton::Primary, false)]);
    assert_eq!(inst(&app).values()[OCT.0], -2.0);
}

#[test]
fn v2100_tools_list_the_choices() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (mut app, _ctx) = open("v2100-mcp", "tri_osc");
    let args = serde_json::json!({"kind": "synth"});
    let list = crate::mcp::testkit::structured(&mut app, "plugins.list", args);
    let tri = list["synths"].as_array().unwrap().iter().find(|s| s["stem"] == "tri_osc").unwrap();
    let two_down = &tri["params"][OCT.0]["choices"][0];
    assert_eq!(two_down["name"], "-2");
    assert_eq!(heard(&app, two_down["value"].as_f64().unwrap() as f32), -2);
    assert!(tri["params"][0].get("choices").is_none());
}
