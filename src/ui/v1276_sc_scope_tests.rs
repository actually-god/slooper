//! v1276: the mixer's per-effect SC scope (strip popup + cable chooser)
//! lists every native effect that currently hears a key.
use super::tests::{click_pt, frame, galley_at_last, headless_app, mixer_galley_centers, v197_mix};
use super::*;

const STEMS: [&str; 4] = ["compressor", "overdrive", "delay", "vocoder"];

fn settle(app: &mut App, ctx: &egui::Context) {
    for _ in 0..4 {
        frame(app, ctx, vec![]);
    }
}

fn click(app: &mut App, ctx: &egui::Context, label: &str) {
    let r = galley_at_last(app, ctx, label).unwrap_or_else(|| panic!("missing control: {label}"));
    click_pt(app, ctx, r.center());
    settle(app, ctx);
}

/// The editor's own toggle, then the editor closes again.
fn toggle_in_editor(app: &mut App, ctx: &egui::Context, slot: usize, label: &str) {
    app.open_fx_editor(0, slot);
    settle(app, ctx);
    click(app, ctx, label);
    app.fx_editors.clear();
    settle(app, ctx);
}

/// Press the column's `SC` button on a fresh popup memory.
fn open_popup(app: &mut App, ctx: &egui::Context) {
    egui::Popup::close_all(ctx);
    settle(app, ctx);
    let sc = mixer_galley_centers(app, ctx, "SC")[0];
    click_pt(app, ctx, sc);
    settle(app, ctx);
}

/// Which slots of track 1 have a scope group painted right now.
fn listed(app: &mut App, ctx: &egui::Context) -> Vec<usize> {
    (0..app.fx_rows[0].len())
        .filter(|&k| {
            let head = format!("effect {} \u{b7} {} \u{b7}", k + 1, app.fx_slot_name(0, k));
            galley_at_last(app, ctx, &head).is_some()
        })
        .collect()
}

fn pick(app: &App, k: usize) -> u128 {
    chain_row_sc_pick(&app.fx_rows[0][k]).unwrap()
}

#[test]
fn v1276_sc_popup_lists_effects_as_their_key_turns_on() {
    let (mut app, ctx) = v197_mix("v1276-popup");
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    app.n_tracks = 2;
    for stem in STEMS {
        app.add_fx_script(0, stem);
    }
    settle(&mut app, &ctx);

    open_popup(&mut app, &ctx);
    assert_eq!(listed(&mut app, &ctx), [3], "only the vocoder hears a key by default");

    egui::Popup::close_all(&ctx);
    for k in 0..3 {
        toggle_in_editor(&mut app, &ctx, k, "Sidechain off");
    }
    open_popup(&mut app, &ctx);
    assert_eq!(listed(&mut app, &ctx), [0, 1, 2, 3], "ext sc, host duck and delay all list");

    // The last `Track 2` row belongs to the vocoder's group: it gets its own source.
    click(&mut app, &ctx, "Track 2");
    assert_eq!(pick(&app, 3), 1 << 1);
    assert_eq!(app.sc_send[0], 0, "the track row is untouched");

    // Off unlists the slot and keeps its pick.
    for k in 0..3 {
        app.set_slot_sc_src(0, k, 1 << 1);
    }
    egui::Popup::close_all(&ctx);
    for k in 0..3 {
        toggle_in_editor(&mut app, &ctx, k, "Sidechain on");
    }
    open_popup(&mut app, &ctx);
    assert_eq!(listed(&mut app, &ctx), [3]);
    for k in 0..3 {
        assert_eq!(pick(&app, k), 1 << 1, "slot {k} lost its stored pick");
        let ChainSave::Fx { sc_srcs, .. } = chain_row_to_save(&app.fx_rows[0][k]) else {
            panic!("script row");
        };
        assert_eq!(sc_srcs, [1], "slot {k} must still save its pick");
    }
    egui::Popup::close_all(&ctx);
    toggle_in_editor(&mut app, &ctx, 2, "Sidechain off");
    open_popup(&mut app, &ctx);
    assert_eq!(listed(&mut app, &ctx), [2, 3]);
    assert_eq!(pick(&app, 2), 1 << 1);
}

#[test]
fn v1276_cable_chooser_scope_matches_the_popup() {
    let (mut app, ctx) = v197_mix("v1276-chooser");
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    app.n_tracks = 2;
    for stem in STEMS {
        app.add_fx_script(1, stem);
    }
    assert!(app.set_slot_sc_duck_amount(1, 1, 0.5));
    app.ui_theme = "analog".to_string();
    settle(&mut app, &ctx);
    // The real gesture: T1's OUT jack to T2's IN jack.
    let jack = |t: usize| cable_drag::plate_halves_for_pins(app.mix_geom.column_jack[t], true);
    let (from, to) = (jack(0).0.center(), jack(1).1.center());
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    for events in [
        vec![egui::Event::PointerMoved(from)],
        vec![button(from, true)],
        vec![egui::Event::PointerMoved(from + (to - from) * 0.5)],
        vec![egui::Event::PointerMoved(to)],
        vec![egui::Event::PointerMoved(to)],
        vec![button(to, false)],
    ] {
        frame(&mut app, &ctx, events);
    }
    settle(&mut app, &ctx);
    assert!(app.cable_choose.is_some_and(|c| (c.snd, c.rcv) == (0, 1)), "chooser open: {}", app.status);

    let got: Vec<bool> = (0..4)
        .map(|k| {
            let row = format!("effect {} \u{b7} {}", k + 1, app.fx_slot_name(1, k));
            galley_at_last(&mut app, &ctx, &row).is_some()
        })
        .collect();
    assert_eq!(got, [false, true, false, true], "ducked overdrive and vocoder only");
    crate::kit::set_active_palette(None);
    crate::theme::set_active_theme(None);
}

/// Completeness: every bundled effect is listed when its key is on, and only
/// the two that cannot switch it off are listed while it is off.
#[test]
fn v1276_every_bundled_effect_has_one_listing_law() {
    let mut app = headless_app("v1276-inventory");
    let stems: Vec<&str> = fx::EXAMPLES
        .iter()
        .map(|(file, _)| file.trim_end_matches(".rs"))
        .filter(|s| *s != "template" && *s != "effect_api")
        .collect();
    assert!(stems.len() > 20, "{stems:?}");
    for stem in stems {
        app.fx_rows[0].clear();
        app.add_fx_script(0, stem);
        assert_eq!(app.fx_rows[0].len(), 1, "{stem} did not load");
        let listed = |app: &App| fx_row_sc_capable(app, 0, 0, &app.fx_rows[0][0]);
        let always = matches!(stem, "vocoder" | "sidechain_comp");
        assert_eq!(listed(&app), always, "{stem} with its key off");

        let inst = app.fx_live[0][0].clone().unwrap();
        let ext = inst.editor_desc().params.iter().position(|p| p.label == "ext sc");
        if let Some(i) = ext {
            // The live value alone (an automation ride) is enough.
            inst.set_param(i, 0.25);
        } else if !app.fx_registry.has_native_key(stem) {
            assert!(app.set_slot_sc_duck_amount(0, 0, 0.25), "{stem}");
        } else {
            assert!(always, "{stem} reads a key the scope cannot see");
        }
        assert!(listed(&app), "{stem} with its key on");
    }
}
