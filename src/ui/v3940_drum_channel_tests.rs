//! v3940 (card t_5fe83deb): each row of the drum grid controls its own pad.
//! The pins click the real window, with the app's own key handling.
use super::tests::{click_pt, frame, moved};
use super::v3190_preset_load_search_pins::Rig;
use super::*;
use egui::{pos2, vec2, Rect};

const SOUNDS: [(&str, &str); 3] = [
    ("Clap-Dry", "/kits/a/Clap-Dry.wav"),
    ("Snare-Room", "/kits/a/Snare-Room.wav"),
    ("Snare-Room", "/kits/b/Snare-Room.wav"),
];

/// The drum machine on track 2, docked at `dock` points or floating.
fn drums(tag: &str, dock: Option<f32>) -> Rig {
    let mut rig = Rig::new(tag);
    rig.app.assets.clear();
    for (name, path) in SOUNDS {
        rig.app.mcp05_test_add_audio_asset(name, path.into());
    }
    rig.app.kit_mut(1)[2].asset_path = SOUNDS[0].1.into();
    rig.app.drum.track = 1;
    rig.app.drum.grid[2][3] = 90;
    rig.app.show_drums = true;
    rig.settle();
    let slot = win_slot(&rig.app, &DynKind::Drums.key()).expect("drum window");
    rig.app.dyn_wins[slot - 4].dock = if dock.is_some() { [1, 0, 0] } else { [0, 1, 0] };
    let rect = [5.0, 60.0, dock.unwrap_or(760.0), 500.0];
    *win_rect_mut(&mut rig.app, slot) = rect;
    if dock.is_none() {
        rig.app.request_float_rect(slot, rect);
    }
    rig.settle();
    assert_eq!(is_docked(&rig.app, slot), dock.is_some());
    rig
}

fn cell(rig: &Rig, pad: usize, step: usize) -> Rect {
    rig.app.drum_probe.iter().find(|(p, s, _)| (*p, *s) == (pad, step)).expect("step cell").2
}

/// `label` left of the steps, on the row of `pad`.
fn on_row(rig: &Rig, pad: usize, label: &str) -> Rect {
    let c = cell(rig, pad, 0);
    let hits: Vec<_> = rig
        .texts
        .iter()
        .filter(|(t, r)| t == label && r.right() < c.left() && c.y_range().contains(r.center().y))
        .map(|(_, r)| *r)
        .collect();
    assert_eq!(hits.len(), 1, "{label:?} on row {pad}: {hits:?}");
    hits[0]
}

fn click(rig: &mut Rig, at: egui::Pos2) {
    click_pt(&mut rig.app, &rig.ctx, at);
    rig.settle();
}

fn pads(rig: &Rig, track: usize) -> Vec<crate::config::DrumPadSave> {
    rig.app.kit(track).iter().map(pad_to_save).collect()
}

/// The saved kits; an empty one is the stock kit.
fn saved() -> serde_json::Value {
    let path = std::path::Path::new(&std::env::var("XDG_CONFIG_HOME").unwrap()).join("slooper").join("config.json");
    let cfg: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    cfg["drum_kits"].clone()
}

#[test]
fn v3940_each_row_mutes_its_own_pad_beside_the_steps() {
    for (tag, dock) in [("float", None), ("dock", Some(420.0)), ("narrow", Some(260.0))] {
        let mut rig = drums(&format!("v3940-mute-{tag}"), dock);
        let (steps, grid) = (rig.app.drum_probe.clone(), rig.app.drum.grid.clone());
        let (stock, mut want) = (pads(&rig, 0), pads(&rig, 1));
        for p in 0..want.len() {
            on_row(&rig, p, &want[p].name);
            for (muted, now, echo) in [(true, "\u{b7}", "muted"), (false, "m", "unmuted")] {
                let at = on_row(&rig, p, now).center();
                click(&mut rig, at);
                want[p].muted = muted;
                assert_eq!(pads(&rig, 1), want, "{tag}: only pad {p}");
                assert_eq!(rig.app.status, format!("drum kit: pad {} {echo} \u{b7} {}", p + 1, want[p].name));
                assert_eq!(saved()[1][p]["muted"], muted, "{tag}: saved");
            }
        }
        assert_eq!(pads(&rig, 0), stock, "{tag}: track 1 keeps its kit");
        assert_eq!(rig.app.drum_probe, steps, "{tag}: no step moved");
        assert_eq!(rig.app.drum.grid, grid, "{tag}: no step changed");
    }
}

#[test]
fn v3940_a_pad_name_opens_its_sound_velocity_and_name() {
    let mut rig = drums("v3940-pad", Some(420.0));
    let steps = rig.app.drum_probe.clone();
    let (stock, mut want) = (pads(&rig, 0), pads(&rig, 1));
    let open = |rig: &mut Rig, name: &str| {
        let at = on_row(rig, 2, name).center();
        click(rig, at);
    };

    open(&mut rig, "Hat");
    assert_eq!(rig.listed(), ["pad 3", "Hat", "100", "search", "(silent)", "Clap-Dry", "Snare-Room", "Snare-Room"]);
    assert_eq!(rig.app.drum_probe, steps, "the open pad moves no step");
    rig.type_text("ROOM");
    assert_eq!(rig.listed(), ["pad 3", "Hat", "100", "ROOM", "Snare-Room", "Snare-Room"]);
    assert_eq!(pads(&rig, 1), want, "typing assigns nothing");
    rig.click("Snare-Room"); // the lower one
    want[2].asset = SOUNDS[2].1.into();
    assert_eq!(pads(&rig, 1), want, "{}", rig.app.status);
    assert_eq!(rig.app.status, "drum kit: pad 3 \u{b7} sample \u{201c}Snare-Room\u{201d}");
    assert!(rig.list.is_empty(), "a pick closes the pad");

    // Velocity: drag its value. The pad stays open.
    open(&mut rig, "Hat");
    let from = rig.list.iter().find(|(t, _)| t == "100").expect("velocity").1.center();
    let to = from - vec2(30.0, 0.0);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    for events in [vec![moved(from)], vec![button(from, true)], vec![moved(to)], vec![button(to, false)]] {
        frame(&mut rig.app, &rig.ctx, events);
    }
    rig.settle();
    let vel = rig.app.kit(1)[2].vel;
    assert!((1..100).contains(&vel), "{vel}");
    want[2].vel = vel;
    assert_eq!(pads(&rig, 1), want);

    // Name: the row follows.
    let name = rig.list.iter().find(|(t, _)| t == "Hat").expect("name box").1;
    click(&mut rig, pos2(name.right() - 1.0, name.center().y));
    rig.key(egui::Key::End, None);
    rig.type_text("XY");
    want[2].name = "HatXY".into();
    assert_eq!(pads(&rig, 1), want);
    rig.key(egui::Key::Escape, None);
    assert!(rig.list.is_empty() && rig.app.show_drums, "Escape closes the pad alone: {:?}", rig.listed());
    on_row(&rig, 2, "HatXY");

    // Silent, and the next painted step has the pad's velocity.
    open(&mut rig, "HatXY");
    rig.click("(silent)");
    want[2].asset.clear();
    assert_eq!(pads(&rig, 1), want);
    assert_eq!(rig.app.status, "drum kit: pad 3 \u{b7} silent (sample unassigned)");
    let at = cell(&rig, 2, 5).center();
    click(&mut rig, at);
    assert_eq!(rig.app.drum.grid[2][5], vel);
    assert_eq!(rig.app.drum.grid[2][3], 90, "a step already on keeps its own");

    assert_eq!(rig.app.drum_probe, steps, "no step moved");
    assert_eq!(pads(&rig, 0), stock, "track 1 keeps its kit");
    assert_eq!(saved()[1][2], serde_json::to_value(&want[2]).unwrap(), "saved");
}
