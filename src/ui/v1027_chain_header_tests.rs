//! v1027 (card t_c6df811b): MIXER CHAIN window header consolidation. The two
//! section captions ("Effects folder (Rust scripts):", "Plugin folders:")
//! used to stack ABOVE their control rows; each now SHARES its control row
//! (zero caption-only rows; dyn_window title chrome untouched). Pins drive the
//! real window through frame()/ui_root and read painted galleys.
use super::tests::{frame, headless_app, test_time};
use super::*;

/// (text, rect) of every painted galley, one 1440x853 pass.
fn rects(app: &mut App, ctx: &egui::Context) -> Vec<(String, egui::Rect)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let v = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                Some((t.galley.text().to_string(), t.galley.rect.translate(t.pos.to_vec2())))
            }
            _ => None,
        })
        .collect();
    let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    drop(prims);
    out.textures_delta.clear();
    v
}

fn open_chain(bus: usize, tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    app.fx_window = Some(bus);
    app.vst_scanned = true; // no async scan kicked off by the open
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    (app, ctx)
}

fn find(all: &[(String, egui::Rect)], t: &str) -> egui::Rect {
    all.iter()
        .find(|(k, _)| k == t)
        .unwrap_or_else(|| panic!("'{t}' not painted: {:?}", all.iter().map(|(k, _)| k).collect::<Vec<_>>()))
        .1
}

/// Geometry pin: each caption shares its control row (same y band), the
/// controls sit RIGHT of the caption with no overlap. Track AND master chain.
#[test]
fn v1027_chain_captions_share_control_rows() {
    for (bus, tag) in [(0usize, "v1027t"), (FX_MASTER, "v1027m")] {
        let (mut app, ctx) = open_chain(bus, tag);
        let all = rects(&mut app, &ctx);
        let cap = find(&all, "Effects folder (Rust scripts):");
        let browse = find(&all, "Browse\u{2026}");
        let apply = find(&all, "Apply");
        let rescan = find(&all, "Rescan");
        for (n, r) in [("Browse", browse), ("Apply", apply), ("Rescan", rescan)] {
            assert!(
                (r.center().y - cap.center().y).abs() <= 6.0,
                "bus {bus}: {n} left the folder caption's row (caption y={:.1}, {n} y={:.1})",
                cap.center().y,
                r.center().y
            );
            assert!(r.min.x >= cap.max.x, "bus {bus}: {n} overlaps the folder caption");
        }
        assert!(
            browse.max.x <= apply.min.x + 1.0 && apply.max.x <= rescan.min.x + 1.0,
            "bus {bus}: folder buttons overlap each other"
        );

        let pcap = find(&all, "Plugin folders:");
        let add = find(&all, "Add folder\u{2026}");
        assert!(
            (add.center().y - pcap.center().y).abs() <= 6.0,
            "bus {bus}: Add folder left the Plugin folders caption row"
        );
        assert!(add.min.x >= pcap.max.x, "bus {bus}: Add folder overlaps its caption");
        let rp = find(&all, "Rescan Plugins");
        assert!(
            (rp.center().y - pcap.center().y).abs() <= 6.0,
            "bus {bus}: Rescan Plugins left the Plugin folders row"
        );
        assert!(rp.min.x >= add.max.x, "bus {bus}: Rescan Plugins overlaps Add folder");
        let hdr = find(&all, "Chain (top = first):");
        assert!(
            hdr.center().y < cap.center().y && cap.center().y < pcap.center().y,
            "bus {bus}: section order broke"
        );
        // Height bound: the consolidated stack cannot regrow.
        let d = pcap.center().y - cap.center().y;
        assert!(d <= 60.0, "bus {bus}: section stack regrew: {d:.1} px between the folder captions");
    }
}

/// Height pin (cannot regrow): the folder-row -> plugin-row distance holds
/// the consolidated stack, and neither caption may return to its own row.
#[test]
fn v1027_chain_header_stack_height_bounded() {
    let (mut app, ctx) = open_chain(0, "v1027h");
    let all = rects(&mut app, &ctx);
    let cap = find(&all, "Effects folder (Rust scripts):");
    let pcap = find(&all, "Plugin folders:");
    let d = pcap.center().y - cap.center().y;
    eprintln!("v1027 folder-row -> plugin-row distance = {d:.1} px");
    assert!(d <= 60.0, "section stack regrew: {d:.1} px between folder caption and plugin caption");
    // Source scan: each caption label is the FIRST thing inside a
    // horizontal row (never a bare `ui.label` on its own row).
    let src = include_str!("../ui.rs");
    let prod = &src[..src.find("\nmod tests").expect("tests anchor")];
    // v1066: the "Plugin folders:" caption now lives in the shared
    // plugin_folders_block (fn follows synth_pick_body); the effects-folder
    // caption stays in chain_win_body. Scan both regions.
    let s = prod.find("fn chain_win_body(").unwrap();
    let e = prod.find("fn arrow_button(").unwrap();
    let ps = prod.find("fn plugin_folders_block(").unwrap();
    let body = format!("{}\n{}", &prod[s..e], &prod[ps..ps + 2500]);
    for c in ["Effects folder (Rust scripts):", "Plugin folders:"] {
        let needle = format!("ui.label(\"{c}\");");
        let at = body.find(&needle).unwrap_or_else(|| panic!("{c} label call gone"));
        let last = body[..at]
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty() && !l.trim_start().starts_with("//"))
            .unwrap();
        assert!(
            last.contains("horizontal"),
            "{c} caption is back on its own row (preceded by `{}`)",
            last.trim()
        );
    }
}
