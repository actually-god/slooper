// v1076 (card t_fd8120ba, UI sweep settings-align): labels and their
// controls share ONE aligned column per row group on the SETTINGS window,
// measured on painted frames (v1042 helpers: label = galley layout rect,
// control = painted widget frame, tolerance 1 px) at the default 1440,
// 853-fold and 560 minimum widths (tall viewport: the scroll body is fully
// painted so every group is measurable).
//
// ROW GROUPS (x = left edge; before -> after, default width):
//   GUI       `tracks:` DragValue x 53.7 vs `theme:` combo x 57.1 (3.4 px
//             stagger; each caption at natural width) -> both at 8 + widest
//             caption + spacing (kit::dialog_label_col / dialog_label).
//   TUNING    EDO DragValue 147.1 / root combo 74.3 / A4 DragValue 94.3 /
//             font-pack combo 126.3 (72.8 px ragged) -> ONE x.
//   BINDINGS  42 rows (18 global + Track combo + 5 per-track + 18 editing):
//             MIDI cell x ranged 46.7 .. 224.8 (178 px ragged) -> ONE x.
//   unchanged single-row groups (caption cy vs control cy <= 0.6 px):
//             latency / preview length / folder / port.

type V1076Run = (egui::Vec2, V1042);

fn v1076_frame(sz: egui::Vec2) -> V1076Run {
    let ctx = egui::Context::default();
    let mut app = headless_app("v1076-settings");
    app.show_rack = false;
    app.show_binds = false;
    app.show_midi = false;
    app.show_mixer = false;
    super::tests::dock_settings(&mut app);
    (sz, v1042_frame(&mut app, &ctx, sz))
}

/// Asserts one left edge, one control column and a shared baseline (<= 1 px)
/// over the captions; returns (label x, control x).
fn v1076_group(run: &V1076Run, name: &str, caps: &[String]) -> (f32, f32) {
    let v = &run.1;
    let mut lx = Vec::new();
    let mut cx = Vec::new();
    for c in caps {
        let l = *v1042_label(v, c);
        let ctl = v1042_control(v, &l);
        eprintln!(
            "v1076 {name} {c:?} label x {:.1} cy {:.1}  control x {:.1} cy {:.1}",
            l.min.x,
            l.center().y,
            ctl.min.x,
            ctl.center().y
        );
        assert!(
            (l.center().y - ctl.center().y).abs() <= 1.0,
            "{name}/{c}: caption and control share a baseline"
        );
        lx.push(l.min.x);
        cx.push(ctl.min.x);
    }
    let spread = |v: &[f32]| {
        v.iter().cloned().fold(f32::MIN, f32::max) - v.iter().cloned().fold(f32::MAX, f32::min)
    };
    assert!(spread(&lx) <= 1.0, "{name}: captions share one left edge (spread {})", spread(&lx));
    assert!(spread(&cx) <= 1.0, "{name}: controls share one column (spread {})", spread(&cx));
    (lx[0], cx[0])
}

#[test]
fn v1076_settings_row_groups_share_label_and_control_columns() {
    for (tag, sz) in [
        ("default", egui::vec2(1440.0, 3400.0)),
        ("fold853", egui::vec2(853.0, 3400.0)),
        ("min", egui::vec2(560.0, 3400.0)),
    ] {
        let run = v1076_frame(sz);
        let s = |a: &[&str]| a.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        v1076_group(&run, &format!("{tag}/GUI"), &s(&["tracks:", "theme:"]));
        v1076_group(
            &run,
            &format!("{tag}/TUNING"),
            &s(&["octave divisions (EDO):", "root note:", "A4 reference:", "notation font pack:"]),
        );
        let mut caps: Vec<String> = SETTINGS_GLOBAL_ROWS.iter().map(|a| a.label()).collect();
        caps.extend(SETTINGS_EDITING_ROWS.iter().map(|a| a.label()));
        for a in [
            MidiAction::RecLoop(0),
            MidiAction::ClearLoop(0),
            MidiAction::PlayLoop(0),
            MidiAction::Select(0),
            MidiAction::MidiRec(0),
        ] {
            caps.push(a.label());
        }
        caps.push("Track".to_string());
        assert_eq!(caps.len(), 18 + 19 + 5 + 1, "the whole bindings group is measured");
        v1076_group(&run, &format!("{tag}/BINDINGS"), &caps);
        // no new growth: the root-note hint rode the combo's row and made it
        // the widest row (panel 515.06 px; 588 px once the combo moved to the
        // shared column) - it now sits on its own line at the left edge, and
        // the panel measures 482.1 px (v594 chip-reachability pin stays green).
        let hint = run
            .1
             .0
            .iter()
            .find(|(s, _)| s.starts_with("the key the ladder starts on"))
            .map(|(_, r)| *r)
            .expect("root-note hint painted");
        let root = *v1042_label(&run.1, "root note:");
        assert!((hint.min.x - root.min.x).abs() <= 1.0, "{tag}: hint on the caption's left edge");
        assert!(hint.min.y > root.max.y - 1.0, "{tag}: hint below the combo row, not beside it");
        // single-row groups stay on their baseline (unchanged, <= 1 px).
        for c in ["latency (ms):", "preview length (s):", "folder:", "port"] {
            v1076_group(&run, &format!("{tag}/single"), &[c.to_string()]);
        }
    }
}

/// Source polarity (split needles): the groups ride the ONE kit label-column
/// pair, and the retired natural-width captions are gone.
#[test]
fn v1076_settings_groups_ride_the_shared_label_column() {
    let prod = v178_prod();
    let sp0 = prod.find("fn settings_panel(").expect("settings_panel");
    let sp = &prod[sp0..prod.find("fn settings_sect(").expect("settings_sect")];
    let br0 = prod.find("fn bind_row(").expect("bind_row");
    let br = &prod[br0..br0 + 700];
    assert!(br.contains(concat!("kit::dialog_", "label(")), "bind_row rides the kit label column");
    assert!(!br.contains(concat!("set_min_", "width(150.0)")), "the ragged min-width twin is retired");
    for cap in [
        "tracks:",
        "theme:",
        "Track",
        "octave divisions (EDO):",
        "root note:",
        "A4 reference:",
        "notation font pack:",
    ] {
        let needle = format!("{}\"{cap}\"", concat!("kit::dialog_", "label(ui, "));
        assert!(sp.contains(&needle), "{cap}: caption rides kit::dialog_label");
        let twin = format!("{}\"{cap}\")", concat!("ui.", "label("));
        assert!(!sp.contains(&twin), "{cap}: natural-width twin retired");
    }
}
