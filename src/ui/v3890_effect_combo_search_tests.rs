//! v3890 (card t_8e83789e): the "+ effect" dropdown of an FX chain window has
//! the shared search box. The pins drive that window through `ui_root`, with
//! the app's own key handling.
use super::v3190_preset_load_search_pins::Rig;
use super::*;

const ADD: &str = "+ effect";

/// The chain window of `t`.
fn chain_rig(tag: &str, t: usize) -> Rig {
    let mut rig = Rig::new(tag);
    rig.app.vst_scanned = true; // no live plugin scan
    rig.app.open_chain_window(t);
    rig.settle();
    rig
}

/// Row texts of every offered script, in the order of the list.
fn offered(rig: &Rig) -> Vec<String> {
    let reg = &rig.app.fx_registry;
    let stems = reg.pickable_stems();
    stems.iter().map(|s| format!("{}  ({s})", reg.desc(s).expect("bundled effect").name)).collect()
}

/// The script stems in the chain of `t`.
fn chain(rig: &Rig, t: usize) -> Vec<String> {
    let rows = if t == FX_MASTER { &rig.app.master_fx_rows } else { &rig.app.fx_rows[t] };
    let stem = |r: &ChainRow| match r {
        ChainRow::Script { stem, .. } => stem.clone(),
        ChainRow::Vst { path, .. } => path.clone(),
    };
    rows.iter().map(stem).collect()
}

/// The open list shows the empty search box and the first rows of `all`. The
/// rest is below the edge.
fn assert_whole_list(rig: &Rig, all: &[String], when: &str) {
    let listed = rig.listed();
    assert_eq!(listed.first(), Some(&"search"), "{when}: an empty search box on top of {listed:?}");
    assert!(listed.len() > 4, "{when}: {listed:?}");
    assert!(listed[1..].iter().zip(all).all(|(a, b)| a == b), "{when}: {listed:?}");
    assert!(rig.ctx.text_edit_focused(), "{when}: the search box has the keyboard");
}

#[test]
fn v3890_effect_search_adds_the_original_script() {
    for (tag, t, other) in [("v3890-track", 0, FX_MASTER), ("v3890-master", FX_MASTER, 0)] {
        let mut rig = chain_rig(tag, t);
        let all = offered(&rig);
        // Several rows contain "ha", and the one picked is not the first of them.
        let found: Vec<String> = all.iter().filter(|l| l.to_lowercase().contains("ha")).cloned().collect();
        let pick = all.iter().find(|l| l.ends_with("(phaser)")).expect("phaser is offered").clone();
        assert!(found.len() > 1 && found[0] != pick && found.contains(&pick), "{tag}: {found:?}");
        let narrowed: Vec<&str> = std::iter::once("HA").chain(found.iter().map(String::as_str)).collect();

        let closed = rig.button(ADD);
        assert_eq!(closed.size(), rig.button("plain").size(), "{tag}: the size of a plain dropdown");
        let status = rig.app.status.clone();
        rig.click(ADD);
        assert_whole_list(&rig, &all, tag);

        // Typing narrows; neither that nor Enter adds an effect. Escape cancels.
        rig.type_text("HA");
        assert_eq!(rig.listed(), narrowed, "{tag}");
        rig.key(egui::Key::Enter, None);
        assert_eq!(rig.listed(), narrowed, "{tag}: Enter picks nothing");
        rig.key(egui::Key::Escape, None);
        assert!(rig.list.is_empty(), "{tag}: Escape closes the list: {:?}", rig.listed());
        assert!(rig.app.chain_open(t), "{tag}: and not the chain window");
        assert!(!rig.ctx.text_edit_focused(), "{tag}: and gives the keyboard back");
        assert!(chain(&rig, t).is_empty(), "{tag}: nothing was added");
        assert_eq!(rig.app.status, status, "{tag}");
        assert_eq!(rig.button(ADD), closed, "{tag}: closed, it keeps its place and size");

        // The next opening starts clean. A later match adds its own script.
        rig.click(ADD);
        assert_whole_list(&rig, &all, tag);
        rig.type_text("HA");
        rig.click(&pick);
        assert!(rig.list.is_empty(), "{tag}: a pick closes the list");
        assert_eq!(chain(&rig, t), ["phaser"], "{tag}");
        assert!(chain(&rig, other).is_empty(), "{tag}: only this chain");
        assert!(rig.app.status.starts_with("added \u{201c}"), "{tag}: {}", rig.app.status);
        assert_eq!(rig.button(ADD).size(), closed.size(), "{tag}: the closed size is the same again");
    }
}

/// A search without a match says so. The dropdown's search and the window's
/// own one (Ctrl+F) do not share their text.
#[test]
fn v3890_effect_search_says_when_nothing_matches() {
    let mut rig = chain_rig("v3890-none", 0);
    let all = offered(&rig);
    rig.click(ADD);
    rig.type_text("QQ");
    assert_eq!(rig.listed(), ["QQ", "no matches"]);
    assert!(!rig.texts.iter().any(|(t, _)| t == "name or type"), "the window's own search stays closed");
    rig.key(egui::Key::Escape, None);
    assert!(chain(&rig, 0).is_empty());
    rig.click(ADD);
    assert_whole_list(&rig, &all, "reopened");
}
