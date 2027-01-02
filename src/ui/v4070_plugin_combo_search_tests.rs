//! v4070 (card t_b1c3eda1): the "+ VST plugin" dropdown of an FX chain window
//! has the shared search box. The pins drive that window through `ui_root`,
//! with the app's own key handling.
use super::v3190_preset_load_search_pins::Rig;
use super::*;
use crate::vsthost::{VstEntry, VstKind};

const ADD: &str = "+ VST plugin";
/// Two classes of one file have this same row text.
const TWIN: &str = "[CLAP] Twin Hall \u{2014} Acme";
const BROKEN: &str = "\u{d7} Hall Broken \u{b7} failed to open";

/// The plugin dropdown's rows for [`rig`], in the order of the scan.
const ALL: [&str; 6] =
    ["[VST3] Alpha \u{2014} Acme", TWIN, "[VST2] Shallow \u{2014} Other", TWIN, BROKEN, "[VST3] Zeta \u{2014} Acme"];

/// The chain window of track 1 after a scan that found one instrument and the
/// plugins of [`ALL`].
fn rig(tag: &str) -> Rig {
    let plugin = |file: &str, kind, id: Option<&str>, name: &str, vendor: &str| VstEntry {
        path: format!("/nonexistent/{file}").into(),
        kind,
        plugin_id: id.map(Into::into),
        name: name.into(),
        vendor: vendor.into(),
        instrument: name == "Hall Synth",
        error: (name == "Hall Broken").then(|| "no entry point".into()),
    };
    let mut rig = Rig::new(tag);
    rig.app.vst_scanned = true; // no live plugin scan
    rig.app.vst_scan = vec![
        plugin("alpha.vst3", VstKind::V3, None, "Alpha", "Acme"),
        plugin("synth.vst3", VstKind::V3, None, "Hall Synth", "Acme"),
        plugin("suite.clap", VstKind::Clap, Some("acme.twin.mono"), "Twin Hall", "Acme"),
        plugin("shallow.so", VstKind::V2, None, "Shallow", "Other"),
        plugin("suite.clap", VstKind::Clap, Some("acme.twin.stereo"), "Twin Hall", "Acme"),
        plugin("broken.vst3", VstKind::V3, None, "Hall Broken", "Acme"),
        plugin("zeta.vst3", VstKind::V3, None, "Zeta", "Acme"),
    ];
    rig.app.open_chain_window(0);
    rig.settle();
    rig
}

/// File, format and class of every plugin in the chain of track 1.
fn chain(rig: &Rig) -> Vec<(&str, VstKind, Option<&str>)> {
    let id = |r| match r {
        &ChainRow::Vst { ref path, kind, ref plugin_id, .. } => (path.as_str(), kind, plugin_id.as_deref()),
        ChainRow::Script { stem, .. } => panic!("script {stem}"),
    };
    rig.app.fx_rows[0].iter().map(id).collect()
}

/// The open list shows an empty search box with the keyboard above every row.
fn assert_whole_list(rig: &Rig, when: &str) {
    let want: Vec<&str> = std::iter::once("search").chain(ALL).collect();
    assert_eq!(rig.listed(), want, "{when}");
    assert!(rig.ctx.text_edit_focused(), "{when}: the search box has the keyboard");
}

#[test]
fn v4070_plugin_search_adds_the_original_class() {
    let mut rig = rig("v4070");
    rig.plain = 320.0;
    let closed = rig.button(ADD);
    assert_eq!(closed.size(), rig.button("plain").size(), "the size of a plain dropdown");
    let status = rig.app.status.clone();
    rig.click(ADD);
    assert_whole_list(&rig, "opened");

    // Typing narrows, in any letter case. Neither that nor Enter adds a plugin,
    // and an instrument is no choice. Escape closes the list only.
    let narrowed = ["HALL", TWIN, "[VST2] Shallow \u{2014} Other", TWIN, BROKEN];
    rig.type_text("HALL");
    assert_eq!(rig.listed(), narrowed);
    rig.key(egui::Key::Enter, None);
    assert_eq!(rig.listed(), narrowed, "Enter picks nothing");
    rig.key(egui::Key::Escape, None);
    assert!(rig.list.is_empty(), "Escape closes the list: {:?}", rig.listed());
    assert!(rig.app.chain_open(0), "and not the chain window");
    assert!(!rig.ctx.text_edit_focused(), "and gives the keyboard back");
    assert!(chain(&rig).is_empty(), "nothing was added");
    assert_eq!(rig.app.status, status);
    assert_eq!(rig.button(ADD), closed, "closed, it keeps its place and size");

    // The next opening starts clean. `click` takes the lower one of two equal
    // rows: the second class of that file.
    rig.click(ADD);
    assert_whole_list(&rig, "reopened");
    rig.type_text("HALL");
    rig.click(TWIN);
    assert!(rig.list.is_empty(), "a pick closes the list");
    let twin = ("/nonexistent/suite.clap", VstKind::Clap, Some("acme.twin.stereo"));
    assert_eq!(chain(&rig), [twin]);
    assert!(rig.app.status.starts_with("Twin Hall: loading"), "{}", rig.app.status);

    rig.click(ADD);
    assert_whole_list(&rig, "after a pick");
    rig.type_text("SHALLOW");
    rig.click("[VST2] Shallow \u{2014} Other");
    assert_eq!(chain(&rig), [twin, ("/nonexistent/shallow.so", VstKind::V2, None)]);
    assert!(rig.app.fx_rows[1].is_empty() && rig.app.master_fx_rows.is_empty(), "this chain only");
    assert_eq!(rig.button(ADD).size(), closed.size(), "the closed size is the same again");
}

/// A search without a match says so, and the notes about the scan stay in
/// view while you type.
#[test]
fn v4070_plugin_search_keeps_the_notes() {
    let mut rig = rig("v4070-notes");
    rig.click(ADD);
    rig.type_text("SYNTH");
    assert_eq!(rig.listed(), ["SYNTH", "no matches"], "an instrument is no effect");
    assert!(!rig.texts.iter().any(|(t, _)| t == "name or type"), "the window's own search stays closed");

    let (_tx, rx) = std::sync::mpsc::channel();
    rig.app.vst_scan_rx = Some(rx);
    rig.settle();
    let listed = rig.listed();
    assert!(listed.len() == 3 && listed[1].starts_with("scanning plugin folders"), "{listed:?}");

    rig.app.vst_scan_rx = None;
    rig.app.vst_scan.clear();
    rig.settle();
    let listed = rig.listed();
    assert!(listed.len() == 3 && listed[1].starts_with("no plugins found"), "{listed:?}");
}

/// More plugins than fit: the search box stays above the scrolled rows, and a
/// plugin far below the edge is found and added.
#[test]
fn v4070_plugin_search_reaches_the_end_of_a_long_list() {
    let mut rig = rig("v4070-long");
    let base = rig.app.vst_scan[0].clone();
    let entry = |i: usize| VstEntry { name: format!("Plug {i:03}"), path: format!("/nonexistent/{i}.vst3").into(), ..base.clone() };
    rig.app.vst_scan = (0..80).map(entry).collect();
    rig.app.vst_scan[70].name = "Needle".into();
    rig.settle();
    rig.click(ADD);
    let (rows, first) = (rig.listed().len(), rig.list[0].clone());
    assert!(first.0 == "search" && rows > 5 && rows < 30, "{:?}", rig.listed());
    let over = rig.list[3].1.center();
    rig.wheel(over, -900.0);
    assert!(!rig.listed().contains(&"[VST3] Plug 000 \u{2014} Acme"), "scrolled: {:?}", rig.listed());
    assert_eq!(rig.list[0], first, "the search box did not scroll away");

    rig.type_text("NEEDLE");
    assert_eq!(rig.listed(), ["NEEDLE", "[VST3] Needle \u{2014} Acme"]);
    rig.click("[VST3] Needle \u{2014} Acme");
    assert_eq!(chain(&rig), [("/nonexistent/70.vst3", VstKind::V3, None)]);
}
