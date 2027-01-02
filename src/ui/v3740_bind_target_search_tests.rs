//! v3740 (card t_b29bde1f): the target dropdown of the MIDI bindings window has
//! the shared search box, and the filter box beside it is gone. The pins drive
//! the window through `ui_root`, with the app's own key handling.
use super::tests::{v74_host_entry, V74Host};
use super::v3190_preset_load_search_pins::Rig;
use super::*;
use crate::vsthost::{VstParamDesc, VstParams};

const VOLUME: &str = "bind to > track volume (linear)";

/// The window on track 1, which has these plugins.
fn bind_rig(tag: &str, plugins: &[(&str, Arc<V74Host>)]) -> Rig {
    let mut rig = Rig::new(tag);
    for (name, entry) in plugins {
        rig.app.fx_rows[0].push(ChainRow::Vst {
            bypass: false,
            sc_srcs: 0,
            path: format!("/{name}"),
            kind: crate::vsthost::VstKind::V2,
            plugin_id: None,
            name: name.to_string(),
            params: vec![],
            entry: Some(entry.clone()),
            state: None,
            open_rx: None,
            program: None,
        });
    }
    rig.app.show_binds = true;
    rig.settle();
    float_out(&mut rig.app, 1);
    let r = [560.0, 60.0, 760.0, 460.0];
    rig.app.side_wins.binds = r;
    rig.app.request_float_rect(1, r);
    // The width the dropdown has had since v29.
    rig.plain = 210.0;
    rig.settle();
    rig
}

/// Everything a pick or a bind changes.
fn state(rig: &Rig) -> (Option<String>, usize, bool, bool, String) {
    let app = &rig.app;
    let learning = app.value_learning.is_some();
    (app.vb_target.clone(), app.value_binds.len(), app.knob_learn.is_some(), learning, app.status.clone())
}

#[test]
fn v3740_bind_target_search_picks_the_original_target() {
    // Two plugins whose parameters have the same names.
    let mut rig = bind_rig("v3740", &[("Echo", v74_host_entry()), ("Wah", v74_host_entry())]);
    let all = [
        "search",
        "track volume (linear)",
        "track gain (linear)",
        "track pan (0=L, 0.5=C, 1=R)",
        "track mute (\u{2265}0.5 = muted)",
        "Echo \u{b7} V74hz",
        "Echo \u{b7} V74mode",
        "Wah \u{b7} V74hz",
        "Wah \u{b7} V74mode",
        "tempo (BPM)",
    ];
    let start = state(&rig);
    assert_eq!(start.0, None);
    let closed = rig.button(VOLUME);

    rig.click(VOLUME);
    // Solo is a scroll away.
    assert_eq!(rig.listed(), all, "a click opens the search box above the targets");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");
    let old: Vec<_> = rig.texts.iter().filter(|(t, _)| t == "filter binding target").collect();
    assert!(old.is_empty(), "the list has one search, inside it: {old:?}");

    // Typing narrows; neither that nor Enter picks anything. Escape cancels.
    rig.type_text("HZ");
    assert_eq!(rig.listed(), ["HZ", all[5], all[7]]);
    rig.key(egui::Key::Enter, None);
    assert_eq!(rig.listed(), ["HZ", all[5], all[7]], "Enter picks nothing");
    rig.type_text("X");
    assert_eq!(rig.listed(), ["HZX", "no matches"]);
    rig.key(egui::Key::Escape, None);
    assert!(rig.list.is_empty(), "Escape closes the list: {:?}", rig.listed());
    assert!(!rig.ctx.text_edit_focused(), "and gives the keyboard back");
    assert_eq!(state(&rig), start, "nothing was picked");
    assert_eq!(rig.button(VOLUME), closed, "the window stays, the dropdown keeps its place and size");

    // The next opening starts clean. The second match is the second plugin,
    // and that is what the knob is then bound to.
    rig.click(VOLUME);
    assert_eq!(rig.listed(), all, "no search left from the last time");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");
    rig.type_text("HZ");
    rig.click(all[7]);
    assert!(rig.list.is_empty(), "a pick closes the list");
    assert_eq!(state(&rig), (Some("fx:1:0".into()), start.1, start.2, start.3, start.4), "a pick binds nothing yet");
    // The box fits the volume's longer name, and is else a plain dropdown.
    let picked = rig.button("bind to > Wah \u{b7} V74hz");
    assert_eq!((picked.min, picked.size()), (closed.min, rig.button("plain").size()), "closed: {closed}");
    rig.click("bind knob\u{2026}");
    let learn = rig.app.knob_learn.take().expect("the wizard opens");
    assert_eq!(learn.vslot, Some((usize::MAX, 0, "fx:1:0".into())));
    rig.settle();

    // Solo, the last target and offered only here, asks for a switch.
    rig.click("bind to > Wah \u{b7} V74hz");
    rig.type_text("SOLO");
    let solo = "track solo (\u{2265}0.5 = soloed)";
    assert_eq!(rig.listed(), ["SOLO", solo]);
    rig.click(solo);
    assert_eq!(rig.app.vb_target.as_deref(), Some(crate::automation::TARGET_TRACK_SOLO));
}

/// The list draws 400 rows at most; the search looks through all of them.
#[test]
fn v3740_search_reaches_a_target_past_the_row_limit() {
    let desc = |i| VstParamDesc { id: i, name: format!("knob {i}"), writable: true, ..Default::default() };
    let descs: Vec<VstParamDesc> = (0..500).map(desc).collect();
    let params = VstParams::new(&descs);
    let mut rig = bind_rig("v3740-big", &[("Big", Arc::new(V74Host { descs, params }))]);
    rig.click(VOLUME);
    rig.type_text("499");
    assert_eq!(rig.listed(), ["499", "Big \u{b7} knob 499"]);
    rig.click("Big \u{b7} knob 499");
    assert_eq!(rig.app.vb_target.as_deref(), Some("fx:0:499"));
}
