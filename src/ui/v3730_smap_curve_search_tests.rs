//! v3730 (card t_2f542fe5): the curve dropdown of the sampler key map has the
//! shared search box. The pins drive the sampler window through `ui_root`, with
//! the app's own key handling.
use super::v3190_preset_load_search_pins::Rig;
use super::*;
use crate::xfcurve::{XfCurve, XF_CUSTOM_ID};

const ALL: [&str; 7] = ["search", "linear", "sine", "cosine", "exp in", "exp out", "custom"];

/// A sampler on track 1 with the curve "exp out" and one saved custom curve.
fn smap_rig(tag: &str) -> Rig {
    let mut rig = Rig::synth(tag, "sampler");
    let mut map = crate::config::SamplerMapSave::default();
    let name = map.add_xf_curve("Soft-Hold", vec![]);
    assert!(map.select_xf_curve(&name));
    map.xf_curve = XfCurve::ExpOut.id();
    rig.app.sampler_maps[0] = Some(map);
    rig.settle();
    rig
}

fn curve(rig: &Rig) -> (u8, &str) {
    let map = rig.app.sampler_maps[0].as_ref().expect("key map");
    (map.xf_curve, &map.xf_custom_name)
}

#[test]
fn v3730_smap_curve_search_picks_the_original_curve() {
    if !fx::rustc_available() {
        return;
    }
    let mut rig = smap_rig("v3730-pick");
    let (old, status) = ((XfCurve::ExpOut.id(), "Soft-Hold"), rig.app.status.clone());
    let closed = rig.button("exp out");
    assert_eq!(closed.size(), rig.button("plain").size(), "the size of a plain dropdown");

    rig.click("exp out");
    assert_eq!(rig.listed(), ALL, "a click opens the search box above every curve");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");

    // Typing narrows; neither that nor Enter applies a curve. Escape cancels.
    rig.type_text("SINE");
    assert_eq!(rig.listed(), ["SINE", "sine", "cosine"]);
    rig.key(egui::Key::Enter, None);
    assert_eq!(rig.listed(), ["SINE", "sine", "cosine"], "Enter picks nothing");
    rig.key(egui::Key::Escape, None);
    assert!(rig.list.is_empty(), "Escape closes the list: {:?}", rig.listed());
    assert!(!rig.ctx.text_edit_focused(), "and gives the keyboard back");
    assert_eq!((curve(&rig), &rig.app.status), (old, &status), "nothing was applied");
    assert_eq!(rig.button("exp out"), closed, "the window stays, the dropdown keeps its place and size");

    // The next opening starts clean. The second row found is the third curve.
    rig.click("exp out");
    assert_eq!(rig.listed(), ALL, "no search left from the last time");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");
    rig.type_text("SINE");
    rig.click("cosine");
    assert!(rig.list.is_empty(), "a pick closes the list");
    assert_eq!(curve(&rig), (XfCurve::Cosine.id(), "Soft-Hold"));
    assert_eq!(rig.app.status, "sampler map: xf curve \u{b7} cosine");
    assert_eq!(rig.button("cosine"), closed, "closed, it keeps its place and size");
}

#[test]
fn v3730_smap_curve_search_finds_custom_and_says_when_nothing_matches() {
    if !fx::rustc_available() {
        return;
    }
    let mut rig = smap_rig("v3730-custom");
    rig.click("exp out");
    rig.type_text("QQ");
    assert_eq!(rig.listed(), ["QQ", "no matches"]);
    rig.key(egui::Key::Escape, None);
    assert_eq!(curve(&rig), (XfCurve::ExpOut.id(), "Soft-Hold"));

    // The custom choice still selects the saved curve.
    rig.click("exp out");
    rig.type_text("CUS");
    assert_eq!(rig.listed(), ["CUS", "custom"]);
    rig.click("custom");
    assert_eq!(curve(&rig), (XF_CUSTOM_ID, "Soft-Hold"), "{}", rig.app.status);
    assert_eq!(rig.app.status, "sampler map: xf curve \u{b7} custom");
}
