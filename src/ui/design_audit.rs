#![cfg(test)]
//! v176 (ts-028): the design-language tripwire. Acceptance criterion 5 of
//! TS-028: adding a NEW local `Color32::from_<literal>` site, a NEW
//! numeric geometry const, or (by the v77/v170/v176 roster pins) a forked
//! row painter must FAIL CI until the site is migrated to its token home
//! or explicitly frozen in the baseline below with a stated reason.
//!
//! Scope: `CARGO_MANIFEST_DIR/src/**/*.rs` minus `kit.rs` (the palette
//! home itself), minus whole-file test modules (`#![cfg(test)]` files such
//! as this one and coverage_audit.rs), minus `#[cfg(test)]` / `mod tests`
//! regions (brace-counted, mirroring the v173 comment doctrine). Colors
//! count ONLY when the argument list is purely numeric — computed colors
//! (`from_rgba_unmultiplied(c(r), ..)`) are conversions, not literals.
//!
//! The baseline was generated from the post-v176 tree and has been edited
//! per card since (each row's reason names its card). Regenerating it is
//! ONLY legitimate together with a card comment justifying every added
//! row (the audit exists so drift needs a decision, never silence).
//! Frozen-site reasons live as comments on each row. The `frozen drift`
//! rows (literals whose surface pass closed without tokenizing them) were
//! retired by card t_a2141b1d / v540: every remaining row is a named home,
//! a data palette, or a deliberate single-site exemption with its reason.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().and_then(|x| x.to_str()) == Some("rs") {
                out.push(p);
            }
        }
    }
}

fn norm(l: &str) -> String {
    l.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strip_line(l: &str) -> String {
    if l.trim_start().starts_with("//") {
        return String::new();
    }
    let mut out = String::new();
    let mut instr = false;
    let mut esc = false;
    for (i, c) in l.char_indices() {
        if instr {
            out.push(c);
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                instr = false;
            }
            continue;
        }
        match c {
            '"' => {
                instr = true;
                out.push(c);
            }
            '/' => {
                let rest = &l[i + 1..];
                if rest.starts_with('/') {
                    break;
                }
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

/// Exclusion regions mirroring the audit generator byte-for-bit:
/// `#[cfg(test)]`/`#[cfg(all(test...` attrs and `mod tests` (indent <= 4,
/// optional `pub(crate) `) open a region running through the balanced
/// close of the block their next `{` opens.
fn exclusions(lines: &[&str]) -> Vec<bool> {
    let n = lines.len();
    let mut ex = vec![false; n];
    for i in 0..n {
        let s = lines[i].trim_start();
        let is_modt = {
            let indent = lines[i].len() - s.len();
            let head = s
                .strip_prefix("pub(crate) ")
                .or_else(|| s.strip_prefix("pub "))
                .unwrap_or(s);
            indent <= 4 && (head.starts_with("mod tests") && {
                let r = &head["mod tests".len()..];
                !r.starts_with(|c: char| c.is_alphanumeric() || c == '_')
            })
        };
        let is_attr = s.starts_with("#[cfg(test)]") || s.starts_with("#[cfg(all(test");
        if !is_attr && !is_modt {
            continue;
        }
        let mut k = i;
        let mut depth = 0i32;
        let mut started = false;
        while k < n {
            ex[k] = true;
            depth += lines[k].matches('{').count() as i32 - lines[k].matches('}').count() as i32;
            if lines[k].contains('{') {
                started = true;
            }
            if started && depth <= 0 {
                break;
            }
            k += 1;
        }
    }
    ex
}

fn numeric_args(s: &str, from_at: usize) -> Option<usize> {
    // from_at: index of "Color32::from_"; validate the FIRST call's arg list
    let rest = &s[from_at..];
    let open = rest.find('(')?;
    let after = &rest[open + 1..];
    let close = after.find(')')?;
    let args = &after[..close];
    if !args.is_empty()
        && args.chars().all(|c| c.is_ascii_digit() || c.is_whitespace() || c == ',' || c == '.' || c == '-')
    {
        Some(from_at)
    } else {
        None
    }
}

fn is_geom_decl(s: &str) -> bool {
    if s.contains("Color32") {
        return false;
    }
    let mut search_from = 0usize;
    while let Some(rel) = s[search_from..].find("const ") {
        let at = search_from + rel;
        search_from = at + 6;
        let ok0 = at == 0 || {
            let prev = s[..at].chars().last().unwrap();
            !(prev.is_alphanumeric() || prev == '_')
        };
        if !ok0 {
            continue;
        }
        let mut j = at + 6;
        while j < s.len() && s[j..].starts_with(char::is_whitespace) {
            j += 1;
        }
        let ns = j;
        while j < s.len()
            && s[j..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        {
            j += 1;
        }
        let name = &s[ns..j];
        if name.len() < 3 || !name.as_bytes()[0].is_ascii_uppercase() {
            continue;
        }
        let mut k = j;
        while k < s.len() && s[k..].starts_with(char::is_whitespace) {
            k += 1;
        }
        if !s[k..].starts_with(':') {
            continue;
        }
        k += 1;
        while k < s.len() && s[k..].starts_with(char::is_whitespace) {
            k += 1;
        }
        let ty = ["f32", "usize", "u32", "i32", "i64", "f64"]
            .iter()
            .find(|t| s[k..].starts_with(**t));
        let Some(t) = ty else { continue };
        k += t.len();
        while k < s.len() && s[k..].starts_with(char::is_whitespace) {
            k += 1;
        }
        if !s[k..].starts_with('=') {
            continue;
        }
        k += 1;
        while k < s.len() && s[k..].starts_with(char::is_whitespace) {
            k += 1;
        }
        if s[k..].starts_with('-') {
            k += 1;
        }
        if s[k..].chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return true;
        }
    }
    false
}

fn collect(is_color: bool) -> BTreeMap<(String, String), usize> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    walk(&root, &mut files);
    let mut counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    for path in files {
        let rel = path.strip_prefix(&root).unwrap().display().to_string().replace('\\', "/");
        if rel == "kit.rs" {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else { continue };
        let head: Vec<&str> = text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .take(3)
            .collect();
        if head.iter().any(|l| l.trim() == "#![cfg(test)]") {
            continue;
        }
        let lines: Vec<&str> = text.lines().collect();
        let ex = exclusions(&lines);
        for (i, l) in lines.iter().enumerate() {
            if ex[i] {
                continue;
            }
            let s = strip_line(l);
            let hit = if is_color {
                s.find("Color32::from_").and_then(|at| numeric_args(&s, at)).is_some()
            } else {
                is_geom_decl(&s)
            };
            if hit {
                // Key on the STRIPPED line (mirrors the generator, which
                // normalizes comment-free text): a trailing-comment row
                // must not create a phantom NEW+STALE pair.
                *counts.entry((rel.clone(), norm(&s))).or_insert(0) += 1;
            }
        }
    }
    counts
}

fn diff(base: &[(&str, &str, usize)], is_color: bool) -> (Vec<String>, Vec<String>) {
    let live = collect(is_color);
    let want: BTreeMap<(String, String), usize> = base
        .iter()
        .map(|(f, n, c)| ((f.to_string(), n.to_string()), *c))
        .collect();
    let mut new_sites = Vec::new();
    for (k, c) in &live {
        let b = want.get(k).copied().unwrap_or(0);
        if *c > b {
            new_sites.push(format!("{}:{}x  {}", k.0, c - b, k.1));
        }
    }
    let mut stale = Vec::new();
    for (k, c) in &want {
        let l = live.get(k).copied().unwrap_or(0);
        if *c > l {
            stale.push(format!("{}:{}x expected, {} found: {}", k.0, c, l, k.1));
        }
    }
    (new_sites, stale)
}


const COLOR_BASE: &[(&str, &str, usize)] = &[
    ("ui.rs", "const COL_AUTO_CANVAS: Color32 = Color32::from_rgb(16, 18, 24);", 1), // v179 TS-024 automation palette home (values frozen; tripwired by v179_auto_curve_palette_home)
    ("ui.rs", "const COL_AUTO_EDGE: Color32 = Color32::from_gray(60);", 1), // v179 TS-024 automation palette home (values frozen; tripwired by v179_auto_curve_palette_home)
    ("ui.rs", "const COL_AUTO_GRID: Color32 = Color32::from_gray(35);", 1), // v179 TS-024 automation palette home (values frozen; tripwired by v179_auto_curve_palette_home)
    ("ui.rs", "const COL_AUTO_BAR_LINE: Color32 = Color32::from_gray(52);", 1), // v179 TS-024 automation palette home (values frozen; tripwired by v179_auto_curve_palette_home)
    ("ui.rs", "const COL_AUTO_BEAT_LINE: Color32 = Color32::from_gray(32);", 1), // v179 TS-024 automation palette home (values frozen; tripwired by v179_auto_curve_palette_home)
    ("ui.rs", "const COL_AUTO_BAR_TXT: Color32 = Color32::from_gray(130);", 1), // v179 TS-024 automation palette home (values frozen; tripwired by v179_auto_curve_palette_home)
    ("ui.rs", "const COL_AUTO_LINE: Color32 = Color32::from_rgb(255, 120, 120);", 1), // v179 TS-024 automation palette home (values frozen; tripwired by v179_auto_curve_palette_home)
    ("ui.rs", "const COL_AUTO_FILL: Color32 = Color32::from_rgba_premultiplied(255, 120, 120, 36);", 1), // v179 TS-024 automation palette home (values frozen; tripwired by v179_auto_curve_palette_home)
    ("ui.rs", "const COL_AUTO_SEL: Color32 = Color32::from_rgb(255, 210, 120);", 1), // v179 TS-024 automation palette home (values frozen; tripwired by v179_auto_curve_palette_home)
    ("ui.rs", "const COL_AUTO_NODE_TXT: Color32 = Color32::from_rgb(255, 220, 150);", 1), // v179 TS-024 automation palette home (values frozen; tripwired by v179_auto_curve_palette_home)
    ("ui.rs", "const COL_PICK_STRIP: Color32 = Color32::from_rgb(28, 30, 38);", 1), // v179 TS-024 automation palette home (values frozen; tripwired by v179_auto_curve_palette_home)
    ("ui.rs", "const COL_PICK_STRIP_SEL: Color32 = Color32::from_rgb(40, 42, 54);", 1), // v179 TS-024 automation palette home (values frozen; tripwired by v179_auto_curve_palette_home)
    ("ui.rs", "const COL_PICK_MASTER: Color32 = Color32::from_rgb(44, 38, 30);", 1), // v179 TS-024 automation palette home (values frozen; tripwired by v179_auto_curve_palette_home)
    ("ui.rs", "const COL_PICK_PANEL: Color32 = Color32::from_rgb(210, 175, 120);", 1), // v179 TS-024 automation palette home (values frozen; tripwired by v179_auto_curve_palette_home)
    ("ui.rs", "const COL_AMBER_SEL: Color32 = Color32::from_rgb(255, 210, 120);", 1), // v179 TS-024 automation palette home (values frozen; tripwired by v179_auto_curve_palette_home)
    ("ui/drum_grid.rs", "const COL_PAD_DOWN: egui::Color32 = egui::Color32::from_gray(74);", 1), // v178 TS-023 instrument palette home (values frozen by v178_stock_tints_single_home)
    ("ui/drum_grid.rs", "const COL_PAD_STEP: egui::Color32 = egui::Color32::from_gray(56);", 1), // v178 TS-023 instrument palette home (values frozen by v178_stock_tints_single_home)
    ("ui.rs", "const COL_SE_CANVAS: egui::Color32 = egui::Color32::from_rgb(14, 16, 22);", 1), // v178 TS-023 instrument palette home (values frozen by v178_stock_tints_single_home)
    ("ui.rs", "const COL_SE_CANVAS_EDGE: egui::Color32 = egui::Color32::from_gray(55);", 1), // v178 TS-023 instrument palette home (values frozen by v178_stock_tints_single_home)
    ("ui.rs", "const COL_SE_GRID_LINE: egui::Color32 = egui::Color32::from_gray(30);", 1), // v178 TS-023 instrument palette home (values frozen by v178_stock_tints_single_home)
    ("ui.rs", "const COL_SE_READOUT: egui::Color32 = egui::Color32::from_gray(150);", 1), // v178 TS-023 instrument palette home (values frozen by v178_stock_tints_single_home)
    ("ui.rs", "const COL_SE_SRC_TICK: egui::Color32 = egui::Color32::from_gray(120);", 1), // v178 TS-023 instrument palette home (values frozen by v178_stock_tints_single_home)
    ("ui.rs", "const COL_SE_SRC_TXT: egui::Color32 = egui::Color32::from_gray(130);", 1), // v178 TS-023 instrument palette home (values frozen by v178_stock_tints_single_home)
    ("ui.rs", "const COL_SE_STRIP_BG: egui::Color32 = egui::Color32::from_rgb(22, 25, 32);", 1), // v178 TS-023 instrument palette home (values frozen by v178_stock_tints_single_home)
    ("ui.rs", "const COL_SMAP_KEY_BLACK: egui::Color32 = egui::Color32::from_gray(28);", 1), // v178 TS-023 instrument palette home (values frozen by v178_stock_tints_single_home)
    ("ui.rs", "const COL_SMAP_KEY_EDGE: egui::Color32 = egui::Color32::from_gray(90);", 1), // v178 TS-023 instrument palette home (values frozen by v178_stock_tints_single_home)
    ("ui.rs", "const COL_SMAP_KEY_LBL: egui::Color32 = egui::Color32::from_gray(60);", 1), // v178 TS-023 instrument palette home (values frozen by v178_stock_tints_single_home)
    ("ui.rs", "const COL_SMAP_KEY_WHITE: egui::Color32 = egui::Color32::from_gray(210);", 1), // v178 TS-023 instrument palette home (values frozen by v178_stock_tints_single_home)
    ("ui.rs", "const COL_SMAP_LANE: egui::Color32 = egui::Color32::from_rgb(24, 26, 32);", 1), // v178 TS-023 instrument palette home (values frozen by v178_stock_tints_single_home)
    ("ui.rs", "const COL_SMAP_LANE_XF: egui::Color32 = egui::Color32::from_rgb(28, 30, 38);", 1), // v178 TS-023 instrument palette home (values frozen by v178_stock_tints_single_home)
    ("ui.rs", "const COL_SMAP_MISSING: egui::Color32 = egui::Color32::from_gray(90);", 1), // v178 TS-023 instrument palette home (values frozen by v178_stock_tints_single_home)
    ("ui.rs", "const COL_SMAP_ROOT: egui::Color32 = egui::Color32::from_rgb(255, 190, 60);", 1), // v178 TS-023 instrument palette home (values frozen by v178_stock_tints_single_home)
    ("ui.rs", "const COL_SMAP_SEL: egui::Color32 = egui::Color32::from_rgb(46, 52, 72);", 1), // v178 TS-023 instrument palette home (values frozen by v178_stock_tints_single_home)
    ("ui.rs", "const COL_SMAP_SEL_TXT: egui::Color32 = egui::Color32::from_gray(150);", 1), // v178 TS-023 instrument palette home (values frozen by v178_stock_tints_single_home)
    ("ui.rs", "const COL_SMAP_ZONE: egui::Color32 = egui::Color32::from_gray(70);", 1), // v178 TS-023 instrument palette home (values frozen by v178_stock_tints_single_home)
    ("ui.rs", ".fill(Color32::from_rgba_premultiplied(255, 120, 120, 24))", 1), // destructive-red alpha wash (one site, bind_overlay); DESTROY-with-alpha token adoption deferred — t_a2141b1d
    ("ui.rs", "2 => Color32::from_rgb(255, 120, 120),", 1), // rack kind data palette single home (v176)
    ("ui.rs", "3 => Color32::from_rgb(190, 150, 255),", 1), // rack kind data palette single home (v176)
    ("ui.rs", "Color32::from_rgb(112, 122, 238),", 1), // track-hue data palette (kit.rs module doc)
    ("ui.rs", "Color32::from_rgb(136, 202, 96),", 1), // track-hue data palette (kit.rs module doc)
    ("ui.rs", "Color32::from_rgb(152, 162, 178),", 1), // track-hue data palette (kit.rs module doc)
    ("ui.rs", "Color32::from_rgb(170, 70, 74)", 1), // clip kind data color (clip_paint_color)
    ("ui.rs", "Color32::from_rgb(176, 112, 234),", 1), // track-hue data palette (kit.rs module doc)
    ("ui.rs", "Color32::from_rgb(226, 96, 122),", 1), // track-hue data palette (kit.rs module doc)
    ("ui.rs", "Color32::from_rgb(228, 206, 84),", 1), // track-hue data palette (kit.rs module doc)
    ("ui.rs", "Color32::from_rgb(230, 104, 198),", 1), // track-hue data palette (kit.rs module doc)
    ("ui.rs", "Color32::from_rgb(240, 156, 64),", 1), // track-hue data palette (kit.rs module doc)
    ("ui.rs", "const COL_DOCK_BTN: egui::Color32 = egui::Color32::from_rgb(48, 52, 60);", 1), // v182 ts-026: dock-chrome home block (chrome, not data — ts-028 audit)
    ("ui.rs", "Color32::from_rgb(64, 196, 176),", 1), // track-hue data palette (kit.rs module doc)
    ("ui.rs", "const COL_DOCK_BTN_HOT: egui::Color32 = egui::Color32::from_rgb(70, 96, 128);", 1), // v182 ts-026: dock-chrome home block
    ("ui.rs", "Color32::from_rgb(86, 178, 234),", 1), // track-hue data palette (kit.rs module doc)
    ("ui.rs", "Color32::from_rgba_unmultiplied(196, 64, 64, 80),", 1), // v540 deliberate single-site exemption: the live-take wash is the ONLY unmultiplied-alpha literal and `from_rgba_unmultiplied` is not a `const fn`, so it cannot live in a const home (a fn/static home would be a new idiom for one site); value frozen
    ("ui.rs", "_ => Color32::from_rgb(210, 175, 120),", 1), // rack kind data palette single home (v176)
    ("ui.rs", "const COL_AUTO_CURVE: Color32 = Color32::from_rgb(255, 130, 130);", 1), // arrangement data-palette single home (v175 ts-021; values pinned by v175_arrangement_tints_single_home)
    ("ui.rs", "const COL_AUTO_CURVE_SEL: Color32 = Color32::from_rgb(255, 190, 190);", 1), // arrangement data-palette single home (v175 ts-021; values pinned by v175_arrangement_tints_single_home)
    ("ui.rs", "const COL_BAR_LINE: Color32 = Color32::from_gray(135);", 1), // named palette home const (kit.rs module doc)
    ("ui.rs", "const COL_BEAT_LINE: Color32 = Color32::from_gray(78);", 1), // named palette home const (kit.rs module doc)
    ("ui.rs", "const COL_CLIP: Color32 = Color32::from_rgb(72, 118, 196);", 1), // named palette home const (kit.rs module doc)
    ("ui.rs", "const COL_CLIP_NOTES: Color32 = Color32::from_rgb(120, 205, 255);", 1), // arrangement data-palette single home (v175 ts-021; values pinned by v175_arrangement_tints_single_home)
    ("ui.rs", "const COL_CLIP_NOTES_SEL: Color32 = Color32::from_rgb(180, 235, 255);", 1), // arrangement data-palette single home (v175 ts-021; values pinned by v175_arrangement_tints_single_home)
    ("ui.rs", "const COL_CLIP_SEL: Color32 = Color32::from_rgb(128, 200, 255);", 1), // named palette home const (kit.rs module doc)
    ("ui.rs", "const COL_DEL_HINT: Color32 = Color32::from_rgb(235, 120, 120);", 1), // arrangement data-palette single home (v175 ts-021; values pinned by v175_arrangement_tints_single_home)
    ("ui.rs", "const COL_GHOST: Color32 = Color32::from_rgb(120, 160, 120);", 1), // named palette home const (kit.rs module doc)
    ("ui.rs", "const COL_ORIG_LEN: Color32 = Color32::from_rgb(250, 200, 90);", 1), // arrangement data-palette single home (v175 ts-021; values pinned by v175_arrangement_tints_single_home)
    ("ui.rs", "const COL_PLAYHEAD: Color32 = Color32::from_rgb(255, 95, 86);", 1), // named palette home const (kit.rs module doc)
    ("ui.rs", "const COL_RESIZE_CAP: Color32 = Color32::from_rgb(250, 200, 50);", 1), // arrangement data-palette single home (v175 ts-021; values pinned by v175_arrangement_tints_single_home)
    ("ui.rs", "const COL_NOTE: Color32 = Color32::from_rgb(80, 150, 245);", 1), // roll/bind data-palette single home (v177 ts-022; values pinned by v177_roll_note_tints_single_home)
    ("ui.rs", "const COL_NOTE_SEL: Color32 = Color32::from_rgb(120, 185, 255);", 1), // roll/bind data-palette single home (v177 ts-022)
    ("ui.rs", "const COL_NOTE_CURVE: Color32 = Color32::from_rgb(90, 220, 170);", 1), // roll/bind data-palette single home (v177 ts-022)
    ("ui.rs", "const COL_VEL_BAR: Color32 = Color32::from_rgb(90, 160, 230);", 1), // roll/bind data-palette single home (v177 ts-022)
    ("ui.rs", "const COL_VEL_LANE: Color32 = Color32::from_rgb(12, 14, 21);", 1), // v232 velocity-lane palette home (card t_7f07b51a; values pinned by v232_vel_lane_furniture_paints)
    ("ui.rs", "const COL_VEL_SEAM: Color32 = Color32::from_gray(55);", 1), // v232 velocity-lane palette home (card t_7f07b51a)
    ("ui.rs", "const COL_VEL_TICK_STEP: Color32 = Color32::from_gray(25);", 1), // v232 velocity-lane palette home (card t_7f07b51a)
    ("ui.rs", "const COL_VEL_TICK_BEAT: Color32 = Color32::from_gray(36);", 1), // v232 velocity-lane palette home (card t_7f07b51a)
    ("ui.rs", "const COL_VEL_TICK_BAR: Color32 = Color32::from_gray(52);", 1), // v232 velocity-lane palette home (card t_7f07b51a)
    ("ui.rs", "const COL_VEL_REF_LINE: Color32 = Color32::from_rgba_premultiplied(28, 34, 42, 90);", 1), // v232 velocity-lane palette home (card t_7f07b51a; ppp/mf/fff lines y-pinned by v232_vel_lane_furniture_paints)
    ("ui.rs", "const COL_VEL_REF_TXT: Color32 = Color32::from_rgba_premultiplied(94, 104, 119, 160);", 1), // v232 velocity-lane palette home (card t_7f07b51a)
    ("ui.rs", "const COL_VEL_EDGE: Color32 = Color32::from_rgb(165, 210, 255);", 1), // v232 velocity-lane palette home (card t_7f07b51a; law-pixel cap pinned by v232_vel_bars_alpha_and_top_edge_scale_with_velocity)
    ("ui.rs", "const COL_VEL_EDGE_SEL: Color32 = Color32::from_rgb(255, 236, 140);", 1), // v232 velocity-lane palette home (card t_7f07b51a)
    ("ui.rs", "const COL_VEL_BASELINE: Color32 = Color32::from_gray(85);", 1), // v232 velocity-lane palette home (card t_7f07b51a; rail y-pinned by v232_vel_lane_furniture_paints)
    ("ui.rs", "const COL_VEL_GUIDE: Color32 = Color32::from_rgba_premultiplied(101, 92, 52, 110);", 1), // v232 velocity-lane palette home (card t_7f07b51a; hover guide pinned by v232_vel_hover_readout_and_guide)
    ("ui.rs", "const COL_VEL_HOVER_TXT: Color32 = Color32::from_rgb(230, 230, 170);", 1), // v232 velocity-lane palette home (card t_7f07b51a; echoes the v38 readout hue)
    ("ui.rs", "const COL_GLIDE_MID: Color32 = Color32::from_rgb(240, 150, 80);", 1), // roll/bind data-palette single home (v177 ts-022)
    ("ui.rs", "const COL_BIND_TRACK: Color32 = Color32::from_rgb(24, 26, 32);", 1), // bind-bar single renderer (v177 ts-022; pinned by v177_binds_bar_single_renderer)
    ("ui.rs", "const COL_BIND_FILL: Color32 = Color32::from_rgb(96, 104, 132);", 1), // bind-bar single renderer (v177 ts-022)
    ("ui.rs", "const COL_BIND_NEEDLE: Color32 = Color32::from_gray(215);", 1), // bind-bar single renderer (v177 ts-022)
    ("ui.rs", "const COL_RESIZE_CAP_HELD: Color32 = Color32::from_rgb(255, 235, 120);", 1), // arrangement data-palette single home (v175 ts-021; values pinned by v175_arrangement_tints_single_home)
    ("ui.rs", "const COL_RULER_BG: Color32 = Color32::from_rgb(34, 34, 40);", 1), // arrangement data-palette single home (v175 ts-021; values pinned by v175_arrangement_tints_single_home)
    ("ui.rs", "const COL_SEP_BAR: Color32 = Color32::from_rgb(56, 56, 64);", 1), // arrangement data-palette single home (v175 ts-021; v280 card t_804a3ae8 restored from the v275 retarget — the v275 thickening targeted the wrong element; values pinned by v175_arrangement_tints_single_home)
    ("ui.rs", "const COL_SEP_BAR_HOT: Color32 = Color32::from_rgb(96, 96, 116);", 1), // arrangement data-palette single home (v175 ts-021; v280 card t_804a3ae8 restored from the v275 retarget; values pinned by v175_arrangement_tints_single_home)
    ("ui.rs", "const COL_LANE_DIVIDER: Color32 = Color32::from_rgb(106, 106, 124);", 1), // v280 (card t_804a3ae8): the CHILD-lane divider tone — the v275-measured >=3:1 value (vs kit::SPEC_BG lane bg AND panel fill) moved from the reverted COL_SEP_BAR retarget to the element the original complaint named; single home, painted only in track_block's child-boundary loop; pinned by v280_child_lane_dividers_paint_visible + the v175 roster; card comment on t_2076e182
    ("ui.rs", "const COL_SE_FI: egui::Color32 = egui::Color32::from_rgb(140, 230, 160);", 1), // named palette home const (kit.rs module doc)
    ("ui.rs", "const COL_SE_FO: egui::Color32 = egui::Color32::from_rgb(255, 150, 120);", 1), // named palette home const (kit.rs module doc)
    ("ui.rs", "const COL_SE_WAVE: egui::Color32 = egui::Color32::from_rgb(120, 205, 255);", 1), // named palette home const (kit.rs module doc)
    ("ui.rs", "const COL_SKIP_FG: Color32 = Color32::from_rgb(205, 210, 226);", 1), // arrangement data-palette single home (v175 ts-021; values pinned by v175_arrangement_tints_single_home)
    ("ui.rs", "const COL_SKIP_FG_HOVER: Color32 = Color32::from_rgb(240, 244, 255);", 1), // arrangement data-palette single home (v175 ts-021; values pinned by v175_arrangement_tints_single_home)
    ("ui.rs", "const COL_SKIP_WASH_HOVER: Color32 = Color32::from_rgba_premultiplied(16, 16, 16, 16);", 1), // v378 t_9cd01ec2: skip-button hover wash, was an inline computed literal (values unchanged)
    ("ui.rs", "const COL_SKIP_WASH_PRESS: Color32 = Color32::from_rgba_premultiplied(40, 40, 40, 40);", 1), // v378 t_9cd01ec2: skip-button press wash
    ("ui.rs", "const COL_SNAP_LINE: Color32 = Color32::from_gray(44);", 1), // named palette home const (kit.rs module doc)
    // v540 (card t_a2141b1d): the ts-021/022/026 follow-up rows drained to named homes (values byte-frozen at the historical literals; pinned by v540_audit_drift_rows_drained).
    ("ui.rs", "const COL_ASSET_WAVE: Color32 = Color32::from_rgb(210, 225, 250);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_AUTO_NODE: Color32 = Color32::from_rgb(255, 200, 110);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_AUTO_NODE_BIG: Color32 = Color32::from_rgb(255, 225, 130);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_BIND_HANDLE: Color32 = Color32::from_gray(175);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_BIND_IDLE_TXT: Color32 = Color32::from_gray(160);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_BIND_LAMP_EDGE: Color32 = Color32::from_gray(90);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_BIND_LAMP_ON: Color32 = Color32::from_rgb(230, 70, 70);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_BIND_LAMP_TXT: Color32 = Color32::from_gray(160);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_BIND_NAME: Color32 = Color32::from_gray(195);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_BIND_PARAM_TXT: Color32 = Color32::from_rgb(226, 226, 232);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_CLIP_AUTO_HOT: Color32 = Color32::from_rgb(255, 165, 160);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_CLIP_AUTO_LINE: Color32 = Color32::from_rgb(225, 120, 120);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_CLIP_EDGE_HOT: Color32 = Color32::from_rgb(255, 214, 120);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_CLIP_NAME_TXT: Color32 = Color32::from_gray(220);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_DOCK_ICON: Color32 = Color32::from_gray(220);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_DOCK_MSG_EDGE: Color32 = Color32::from_gray(90);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_DOCK_MSG_TXT: Color32 = Color32::from_gray(210);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_DROP_IDLE: Color32 = Color32::from_gray(75);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_FADE_WEDGE: Color32 = Color32::from_black_alpha(120);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_LEARN_FILL: Color32 = Color32::from_rgb(60, 90, 120);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_LIVE_TAKE_PEAK: Color32 = Color32::from_rgb(255, 150, 150);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_LIVE_TAKE_TXT: Color32 = Color32::from_rgb(255, 210, 210);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_LOOP_BAND: Color32 = Color32::from_rgba_premultiplied(90, 150, 230, 55);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_PAD_HATCH: Color32 = Color32::from_rgba_premultiplied(10, 10, 14, 160);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_ROLL_BAR_LINE: Color32 = Color32::from_gray(120);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_ROLL_BEAT_LINE: Color32 = Color32::from_gray(75);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_ROLL_BEND_LANE: Color32 = Color32::from_gray(16);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_ROLL_BEND_MID: Color32 = Color32::from_gray(70);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_ROLL_CANVAS: Color32 = Color32::from_rgb(22, 22, 26);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_ROLL_END: Color32 = Color32::from_rgb(230, 180, 90);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_ROLL_KEY_BLACK: Color32 = Color32::from_gray(28);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_ROLL_KEY_HAIR: Color32 = Color32::from_gray(10);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_ROLL_KEY_LBL: Color32 = Color32::from_gray(225);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_ROLL_ROW_LINE: Color32 = Color32::from_gray(66);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_ROLL_ROW_OCT: Color32 = Color32::from_gray(95);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_ROLL_STEP_LINE: Color32 = Color32::from_gray(45);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_SYNTH_PICK: Color32 = Color32::from_rgb(120, 190, 255);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "const COL_VALUE_DIM: Color32 = Color32::from_gray(140);", 1), // v540 named palette home (card t_a2141b1d; value frozen)
    ("ui.rs", "egui::Color32::from_rgb(110, 190, 120),", 1), // v540 SMAP_TINTS: the six-entry layer-tint cycle table IS the home (one const array, indexed by slot; values frozen by v178_stock_tints_single_home) — per-entry tokens would fork the cycle
    ("ui.rs", "egui::Color32::from_rgb(160, 110, 200),", 1), // v540 SMAP_TINTS: the six-entry layer-tint cycle table IS the home (one const array, indexed by slot; values frozen by v178_stock_tints_single_home) — per-entry tokens would fork the cycle
    ("ui.rs", "egui::Color32::from_rgb(200, 160, 90),", 1), // v540 SMAP_TINTS: the six-entry layer-tint cycle table IS the home (one const array, indexed by slot; values frozen by v178_stock_tints_single_home) — per-entry tokens would fork the cycle
    ("ui.rs", "egui::Color32::from_rgb(220, 120, 90),", 1), // v540 SMAP_TINTS: the six-entry layer-tint cycle table IS the home (one const array, indexed by slot; values frozen by v178_stock_tints_single_home) — per-entry tokens would fork the cycle
    ("ui.rs", "egui::Color32::from_rgb(90, 140, 220),", 1), // v540 SMAP_TINTS: the six-entry layer-tint cycle table IS the home (one const array, indexed by slot; values frozen by v178_stock_tints_single_home) — per-entry tokens would fork the cycle
    ("ui.rs", "egui::Color32::from_rgb(90, 180, 190),", 1), // v540 SMAP_TINTS: the six-entry layer-tint cycle table IS the home (one const array, indexed by slot; values frozen by v178_stock_tints_single_home) — per-entry tokens would fork the cycle
    // v296 (t_4b38360f): the roll's inline playhead green hoisted to a named home (same value; the stroke site now reads the const — one literal, not a new colour).
    ("ui.rs", "const COL_ROLL_BAR: Color32 = Color32::from_rgb(90, 220, 120);", 1),
    ("ui.rs", "const COL_DOCK_TAB_BG: egui::Color32 = egui::Color32::from_rgb(24, 26, 30);", 1), // v182 ts-026: dock-chrome home block
    // v232 (t_7f07b51a): removed ("ui.rs", "painter.rect_filled(vel_lane, 0.0, Color32::from_gray(18));", 1)
    // — the pre-v232 inline lane fill migrated to the COL_VEL_LANE palette home above.
];

const GEOM_BASE: &[(&str, &str, usize)] = &[
    ("fxgui.rs", "pub(crate) const FX_BODY_MIN_W: f32 = 412.0;", 1), // v1046 (t_e3f1c6f5, UI sweep native-fx-scroll): the preset strip's natural row width (398.5 measured) + margin — the native FX window's opening-width floor so the shared solid bars stay dormant until the user shrinks the window; pinned by v1046_native_fx_default_window_shows_no_bar
    ("ui.rs", "const SETTINGS_W: f32 = 620.0;", 1), // v3490 (card t_f7a1ffcf): the SETTINGS window's opening width, so the longest key-binding row fits; pinned by v2030_longest_combo_fits_the_settings_row
    ("ui.rs", "const AUTO_WIN_W: f32 = 685.0;", 1), // v179 TS-024 automation geometry home (values frozen; tripwired by v179_auto_geometry_home)
    ("ui.rs", "const AUTO_WIN_H: f32 = 460.0;", 1), // v179 TS-024 automation geometry home (values frozen; tripwired by v179_auto_geometry_home)
    ("ui.rs", "const AUTO_CANVAS_W: f32 = 596.0;", 1), // v179 TS-024 automation geometry home (values frozen; tripwired by v179_auto_geometry_home)
    ("ui.rs", "const AUTO_CANVAS_H: f32 = 240.0;", 1), // v179 TS-024 automation geometry home (values frozen; tripwired by v179_auto_geometry_home)
    ("ui.rs", "const AUTO_TARGET_ROW_REST_W: f32 = 500.0;", 1), // v585 (t_b954d1be): width the bars-mode snap+length group needs after the target picker; geometry-pinned by v585_header_rows_wrap_instead_of_clipping
    ("ui.rs", "const AUTO_SAVE_GROUP_W: f32 = 150.0;", 1), // v585 (t_b954d1be): min remaining row width for the preset row's save: label + name box before it folds to its own row; pinned by v585_header_rows_wrap_instead_of_clipping
    ("ui.rs", "const PICK_WIN_W: f32 = 760.0;", 1), // v179 TS-024 automation geometry home (values frozen; tripwired by v179_auto_geometry_home)
    ("ui.rs", "const PICK_SCROLL_H: f32 = 440.0;", 1), // v179 TS-024 automation geometry home (values frozen; tripwired by v179_auto_geometry_home)
    ("ui.rs", "const PICK_STRIP_W: f32 = 56.0;", 1), // v179 TS-024 automation geometry home (values frozen; tripwired by v179_auto_geometry_home)
    ("ui.rs", "const PICK_MASTER_W: f32 = 64.0;", 1), // v179 TS-024 automation geometry home (values frozen; tripwired by v179_auto_geometry_home)
    ("ui.rs", "const PICK_CELL_W: f32 = 54.0;", 1), // v179 TS-024 automation geometry home (values frozen; tripwired by v179_auto_geometry_home)
    ("ui.rs", "const PICK_FADER_H: f32 = 72.0;", 1), // v179 TS-024 automation geometry home (values frozen; tripwired by v179_auto_geometry_home)
    ("ui.rs", "const PICK_BAR_H: f32 = 28.0;", 1), // v179 TS-024 automation geometry home (values frozen; tripwired by v179_auto_geometry_home)
    ("ui.rs", "const PICK_LAMP_H: f32 = 18.0;", 1), // v179 TS-024 automation geometry home (values frozen; tripwired by v179_auto_geometry_home)
    ("ui.rs", "const PICK_PARAM_W: f32 = 122.0;", 1), // v179 TS-024 automation geometry home (values frozen; tripwired by v179_auto_geometry_home)
    ("ui.rs", "const PICK_PARAM_H: f32 = 30.0;", 1), // v179 TS-024 automation geometry home (values frozen; tripwired by v179_auto_geometry_home)
    ("ui.rs", "const INSTR_KILL_W: f32 = 16.0;", 1), // v178 TS-023 instrument geometry home (values frozen by v178_instr_grid_single_home)
    ("ui.rs", "const INSTR_NAME_W: f32 = 52.0;", 1), // v178 TS-023 instrument geometry home (values frozen by v178_instr_grid_single_home)
    ("ui.rs", "const INSTR_PLAY_W: f32 = 18.0;", 1), // v178 TS-023 instrument geometry home (values frozen by v178_instr_grid_single_home)
    ("ui.rs", "const INSTR_ROW_H: f32 = 18.0;", 1), // v178 TS-023 instrument geometry home (values frozen by v178_instr_grid_single_home)
    ("ui.rs", "const INSTR_STEP_W: f32 = 14.0;", 1), // v178 TS-023 instrument geometry home (values frozen by v178_instr_grid_single_home)
    ("ui.rs", "const SMAP_HDR_W: f32 = 190.0;", 1), // v178 TS-023 instrument geometry home (values frozen by v178_instr_grid_single_home)
    ("ui.rs", "const SMAP_KEY_H: f32 = 22.0;", 1), // v178 TS-023 instrument geometry home (values frozen by v178_instr_grid_single_home)
    ("ui.rs", "const SMAP_LANE_H: f32 = 24.0;", 1), // v178 TS-023 instrument geometry home (values frozen by v178_instr_grid_single_home)
    ("ui.rs", "const NATIVE_SCROLL_MIN: f32 = 16.0;", 1), // v1093 t_4c63c928: replaces egui's 64-point viewport floor so thumbs can travel
    ("ui.rs", "const NATIVE_SCROLL_WIN_MIN_H: f32 = 88.0;", 1), // v1093 t_4c63c928: one control row plus a fully visible horizontal bar below window chrome
    ("ui.rs", "const SYNTH_WIN_DEF_W: f32 = 500.0;", 1), // v180 card t_bd658af5 synth-window default size home (values frozen by v180_synth_win_default_home); v1093 t_4c63c928: 490 + the 10 pt body-scroll bar lane
    ("ui.rs", "const SYNTH_WIN_DEF_H: f32 = 430.0 + crate::kit::OUTPUT_PLOTS_H;", 1), // v1219: keep the v180 control viewport after the plots are added
    ("ui.rs", "const SAMPLER_WIN_DEF_W: f32 = 1150.0;", 1), // v180 card t_bd658af5 synth-window default size home (values frozen by v180_synth_win_default_home)
    ("ui.rs", "const SAMPLER_WIN_DEF_H: f32 = 520.0 + crate::kit::OUTPUT_PLOTS_H;", 1), // v1219: keep the v180 control viewport after the plots are added
    ("ui.rs", "const MIX_STRIP_CONTENT_W: f32 = 296.0;", 1), // v218 card t_53082dbc MIX-DENSE: probe-proof natural width at the 296pt floor (was v184's 375 = 444 with fold retired); clamp floor for the dock horizontal scroller. Row-law homes: MIX_STRIP_ROW_MIN_H/MAX/GAP + MIX_STRIP_SYNTH_W in the same const block.
    ("ui.rs", "const MIX_STRIP_COL_GAP: f32 = 3.0;", 1), // v218 card t_53082dbc MIX-DENSE: strip-row single home (probe budget: widest row fits the 296pt floor; v32 no-reflow reserved slots)
    ("ui.rs", "const MIX_STRIP_FX_W: f32 = 20.0;", 1), // v3450: the 10 pt FX chip fits its slot without wrapping; strip floor unchanged (v555/v218)
    ("ui.rs", "const MIX_STRIP_GAP_MAX: f32 = 10.0;", 1), // v218 card t_53082dbc MIX-DENSE: strip-row single home (probe budget: widest row fits the 296pt floor; v32 no-reflow reserved slots)
    ("ui.rs", "const MIX_STRIP_GAP_MIN: f32 = 4.0;", 1), // v218 card t_53082dbc MIX-DENSE: strip-row single home (probe budget: widest row fits the 296pt floor; v32 no-reflow reserved slots)
    ("ui.rs", "const MIX_STRIP_GUI_W: f32 = 26.0;", 1), // v218 card t_53082dbc MIX-DENSE: strip-row single home (probe budget: widest row fits the 296pt floor; v32 no-reflow reserved slots)
    ("ui.rs", "const MIX_STRIP_LANE_W: f32 = 16.0;", 1), // v218 card t_53082dbc MIX-DENSE: strip-row single home (probe budget: widest row fits the 296pt floor; v32 no-reflow reserved slots)
    ("ui.rs", "const MIX_STRIP_MUTE_W: f32 = 38.0;", 1), // v218 card t_53082dbc MIX-DENSE: strip-row single home (probe budget: widest row fits the 296pt floor; v32 no-reflow reserved slots)
    ("ui.rs", "const MIX_STRIP_NAME_W: f32 = 56.0;", 1), // v218 card t_53082dbc MIX-DENSE: strip-row single home (probe budget: widest row fits the 296pt floor; v32 no-reflow reserved slots)
    ("ui.rs", "const MIX_STRIP_CHIP_W: f32 = 3.0;", 1), // v475 card t_3e12c3ce: strip head colour-chip EDGE TAB width (was a 7 px square overlapping the centred 'Track N' label by 2.5-6 px); right edge 0.5+3 < the 3.85 px text start of a 2-digit label; paint-only, no row budget change
    ("ui.rs", "const MIX_STRIP_REC_W: f32 = 40.0;", 1), // v218 card t_53082dbc MIX-DENSE: strip-row single home (probe budget: widest row fits the 296pt floor; v32 no-reflow reserved slots)
    ("ui.rs", "const MIX_STRIP_RESET_W: f32 = 15.0;", 1), // v218 card t_53082dbc MIX-DENSE: strip-row single home (probe budget: widest row fits the 296pt floor; v32 no-reflow reserved slots)
    ("ui.rs", "const MIX_STRIP_ROUTE_W: f32 = 38.0;", 1), // v218 card t_53082dbc MIX-DENSE: strip-row single home (probe budget: widest row fits the 296pt floor; v32 no-reflow reserved slots)
    ("ui.rs", "const MIX_STRIP_ROW_MAX_H: f32 = 26.0;", 1), // v218 card t_53082dbc MIX-DENSE: strip-row single home (probe budget: widest row fits the 296pt floor; v32 no-reflow reserved slots)
    ("ui.rs", "const MIX_STRIP_ROW_MIN_H: f32 = 15.0;", 1), // v218 card t_53082dbc MIX-DENSE: strip-row single home (probe budget: widest row fits the 296pt floor; v32 no-reflow reserved slots). v327 card t_ef7c20a4: reused as the FIXED row height of the fixed-interactables law (the height every control already paints at on the 96pt floor)
    ("ui.rs", "const MIX_STRIP_ROWS: f32 = 6.0;", 1), // v3540 (card t_9cadd673): row count of the strip stack; TRACK_AUTO_H is computed from it, the row height and the gap
    ("ui.rs", "const MIX_STRIP_SC_W: f32 = 24.0;", 1), // v218 card t_53082dbc MIX-DENSE: strip-row single home (probe budget: widest row fits the 296pt floor; v32 no-reflow reserved slots)
    ("ui.rs", "const MIX_STRIP_SRC_W: f32 = 12.0;", 1), // v218 card t_53082dbc MIX-DENSE: strip-row single home (probe budget: widest row fits the 296pt floor; v32 no-reflow reserved slots)
    ("ui.rs", "const MIX_STRIP_SYNTH_W: f32 = 56.0;", 1), // v218 card t_53082dbc MIX-DENSE: strip-row single home (probe budget: widest row fits the 296pt floor; v32 no-reflow reserved slots)
    ("ui.rs", "const MIX_COL_FH_TOP: f32 = 82.0;", 1), // v184 top home; v215 (t_0a148554) 60->82: one SOLO cell row joins the mix-page row stack (uniform with the dock strips' v109 stack — the v184 probe law keeps the fader height viewport-invariant)
    ("ui.rs", "const MIX_COL_FH_RESERVE: f32 = 180.0;", 1), // v204 card t_fa57df56: +22 SC row (sidechain popup joins the parity row family); v197 card t_ccd5ffbe: v184 reserve 140 + 18px Route row under the column fader (mix page parity row); v184 card t_ef31d00d
    ("ui.rs", "const MIX_COL_FADER_H: f32 = 100.0;", 1), // v327 card t_ef7c20a4 FIXED-INTERACTABLES: the mix-column fader's FIXED flow reserve = the length egui paints a vertical slider at (Spacing::slider_width; never overridden by app or themes — the add_sized box never controlled the drawn fader). The pre-v327 56.0 reserve floor left the 100pt fader overlapping the rows below on pages shorter than ~362px; freezing at the drawn length keeps the rows below at constant position and makes MIX_COL_MIN_H (82+100+180=362) the honest content minimum. Proportional path survives behind layout.scale_interactables
    ("ui/roll_body.rs", "const BEND_LANE_H: f32 = 46.0;", 1), // v540 final home: single const declaration, ui.rs-local lane/zoom/roll geometry (confirmed, no further migration owed)
    ("ui.rs", "const BOT_DB: f32 = -60.0;", 1), // v540 final home: single const declaration, ui.rs-local lane/zoom/roll geometry (confirmed, no further migration owed)
    ("ui.rs", "const BEZIER_SUBDIV: usize = 8;", 1), // v329 card t_b8e71eeb: LINE-curve batching — Bézier samples per curve segment (the tessellation density of the batched spectrum trace; NOT layout geometry — the v176 scan is mechanical over EVERY local ui.rs const). Fixed by design: the batched mesh layout the v329_* law pins extract against is a compile-time constant; 8 keeps the sampled polyline sub-pixel even at the sharpest spectrum spike.
    ("theme/overlay.rs", "pub const SKIN_PRIM_CAP: usize = 12;", 1), // v392 ANALOG-S3 (card t_f733530f): the per-kind cap on `skins.<kind>.paint` primitives - an overlay budget/validation constant (design 11.5 family, sibling of MAX_PRIMS_PER_ELEMENT), NOT layout geometry; a skin paints once per control so the worst frame is 64 strips x 6 controls x 12 prims; over the cap that skin is dropped with a stated warning; pinned by v392_skin_prim_cap_and_budget (cap + < FRAME_BUDGET_MS DIAG).
    ("theme/overlay.rs", "pub const CABLE_DENSE_CAP: usize = 32;", 1), // v358 ANALOG-2 (card t_4fd7b076): the cable density cap — an overlay budget/validation constant (design § 11.5 family), NOT layout geometry: above 32 cables the engine sets $dense and the analog theme falls back to hot-only cables (32 = patch-bay legibility limit; the v358 budget pin measures the full-density frame).
    ("theme/overlay.rs", "pub const CURVE_SUBDIV: usize = 8;", 1), // v331 THEME-7 (card t_943c0c14): T4 overlay budget/validation constant (design § 11.5) — NOT layout geometry; the v176 scan is mechanical over EVERY local const, theme files included.
    ("theme/overlay.rs", "pub const CURVE_SUBDIV_MAX: usize = 160;", 1), // v383 (card t_def61be0): the adaptive bezier tessellation CEILING (steps/curve) — an overlay frame-budget constant (design § 11.5 family, sibling of CURVE_SUBDIV), NOT layout geometry; the worst real cable (20+ rows, ~2900 px) measures 150 steps; pinned by v383_long_cable_has_no_facets + v358_cables_density_fallback_and_budget.
    ("theme/overlay.rs", "pub const CURVE_FLAT_TOL_PX: f32 = 0.1;", 1), // v383 (card t_def61be0): the adaptive bezier chord-error tolerance (px, sub-pixel at 1x) — an overlay tessellation constant (design § 11.5 family), NOT layout geometry; pinned by v383_long_cable_has_no_facets (max turn < 7 deg).
    ("theme/overlay.rs", "const POPUP_YIELD_PAD: f32 = 4.0;", 1), // v383 (card t_def61be0): slack (px) the geometric popup yield grows an open popup rect by so a cable merely grazing a menu border is held back too — overlay paint-order rule, NOT layout geometry; pinned by v383_cable_appears_while_the_settings_window_is_still_open (no painted segment within 4 px of an open menu).
    ("theme/overlay.rs", "const LABEL_PAD_X: f32 = 4.0;", 1), // v383 (card t_def61be0): cable-label plate horizontal padding (pt) — overlay text-plate paint constant (the plate the law-8 text/plate ratio is measured on), NOT layout geometry; pinned by v383_cables_carry_kind_and_endpoint_labels (labels wholly inside the viewport, no overlap).
    ("theme/overlay.rs", "const LABEL_PAD_Y: f32 = 1.0;", 1), // v383 (card t_def61be0): cable-label plate vertical padding (pt) — see LABEL_PAD_X.
    ("theme/overlay.rs", "const LABEL_GAP: f32 = 2.0;", 1), // v383 (card t_def61be0): minimum gap (pt) the label declutter keeps between two placed label plates — overlay declutter rule, NOT layout geometry; pinned by v383_labels_name_every_cable_declutter_hot_first_and_never_overprint.
    ("theme/overlay.rs", "pub const ANCHOR_KC_CAP: f32 = 1.5;", 1), // v383 (card t_def61be0): the cap of the precomputed `$a[i].kc` cross-size factor (plug radius / halo ring / plate thickness grow with the jack plate but never past 1.5x) — an overlay binding constant (design § 11.5 family), NOT layout geometry; precomputed so the theme carries no `min()` nodes (v358_cables_density_fallback_and_budget priced them at +37% on the Windows runner); pinned by v383_cables_scale_with_track_height (plug radius = 4.5 x kc).
    ("theme/overlay.rs", "const LABEL_ATTEMPT_CAP: usize = 24;", 1), // v383 (card t_def61be0): the per-frame cap on cable labels LAID OUT (text layout is the one per-label cost; hot-first, the rest drop like overlaps) — an overlay frame-budget constant (design § 11.5 family), NOT layout geometry; keeps the 64-track dense frame inside FRAME_BUDGET_MS on the slow Windows runner; pinned by v358_cables_density_fallback_and_budget.
    ("theme/overlay.rs", "const DENSE_LABEL_MAX_HOT: usize = 12;", 1), // v383 (card t_def61be0): in a DENSE frame (hot-only cables) cable labels draw only while the hot set is <= 12 cables — past it the labels would rebuild the hairball the density fallback removes; an overlay declutter/budget constant (design § 11.5 family), NOT layout geometry; pinned by v383_dense_frames_label_only_a_small_hot_set + v358_cables_density_fallback_and_budget.
    ("theme/overlay.rs", "pub const FRAME_BUDGET_MS: f32 = 2.0;", 1), // v331 THEME-7 (card t_943c0c14): T4 overlay budget/validation constant (design § 11.5) — NOT layout geometry; the v176 scan is mechanical over EVERY local const, theme files included.
    ("theme/overlay.rs", "pub const MAX_BIND_NODES: usize = 256;", 1), // v331 THEME-7 (card t_943c0c14): T4 overlay budget/validation constant (design § 11.5) — NOT layout geometry; the v176 scan is mechanical over EVERY local const, theme files included.
    ("theme/overlay.rs", "pub const MAX_EDGES: usize = 512;", 1), // v331 THEME-7 (card t_943c0c14): T4 overlay budget/validation constant (design § 11.5) — NOT layout geometry; the v176 scan is mechanical over EVERY local const, theme files included.
    ("theme/overlay.rs", "pub const MAX_ELEMENTS: usize = 256;", 1), // v331 THEME-7 (card t_943c0c14): T4 overlay budget/validation constant (design § 11.5) — NOT layout geometry; the v176 scan is mechanical over EVERY local const, theme files included.
    ("theme/overlay.rs", "pub const MAX_IMAGE_PX: u32 = 2048;", 1), // v331 THEME-7 (card t_943c0c14): T4 overlay budget/validation constant (design § 11.5) — NOT layout geometry; the v176 scan is mechanical over EVERY local const, theme files included.
    ("theme/overlay.rs", "pub const MAX_PRIMS_PER_ELEMENT: usize = 64;", 1), // v331 THEME-7 (card t_943c0c14): T4 overlay budget/validation constant (design § 11.5) — NOT layout geometry; the v176 scan is mechanical over EVERY local const, theme files included.
    ("theme/overlay.rs", "pub const MAX_PRIMS_TOTAL: usize = 1024;", 1), // v331 THEME-7 (card t_943c0c14): T4 overlay budget/validation constant (design § 11.5) — NOT layout geometry; the v176 scan is mechanical over EVERY local const, theme files included.
    ("history.rs", "pub const HISTORY_CAP: usize = 100;", 1), // v377 (card t_ab112cd0): undo-stack entry bound (docs/UNDO-DESIGN.md) — NOT layout geometry; the v176 scan is mechanical over EVERY local const.
    ("midiin.rs", "const CAP: usize = 1024;", 1), // non-UI file midiin.rs: ABI/plumbing const
    ("vstedit/win32.rs", "const CLR_INVALID: u32 = 0xFFFF_FFFF;", 1), // non-UI file vstedit/win32.rs: ABI/plumbing const
    ("vstedit/win32.rs", "const CONTAINER_BG: u32 = 0x00B4_162A;", 1), // non-UI file vstedit/win32.rs: ABI/plumbing const
    ("vsthost.rs", "const CREATE_NO_WINDOW: u32 = 0x0800_0000;", 1), // non-UI file vsthost.rs: ABI/plumbing const
    ("vstedit/win32.rs", "const DEAD_TICKS_PATIENCE: u32 = 8;", 1), // non-UI file vstedit/win32.rs: ABI/plumbing const
    ("vstedit/x11.rs", "const DEAD_TICKS_PATIENCE: u32 = 8;", 1), // non-UI file vstedit/x11.rs: ABI/plumbing const
    ("claphost.rs", "const DISCOVERY_MAX_FILES: usize = 512;", 1), // non-UI file claphost.rs: ABI/plumbing const
    ("claphost.rs", "pub const CLAP_AUDIO_PORT_IS_MAIN: u32 = 1 << 0;", 1), // non-UI file claphost.rs: CLAP ABI flag (v261 SC bus detection)
    ("claphost.rs", "pub const CLAP_NOTE_DIALECT_CLAP: u32 = 1 << 0;", 1), // non-UI file claphost.rs: CLAP ABI flag (v400 note-ports dialect probe; card t_fa75827a)
    ("claphost.rs", "pub const CLAP_NOTE_EXPRESSION_TUNING: i32 = 2;", 1), // non-UI file claphost.rs: CLAP ABI id (v400 per-note tuning expression; card t_fa75827a)
    ("claphost.rs", "pub const CLAP_TRANSPORT_HAS_TEMPO: u32 = 1 << 0;", 1), // non-UI file claphost.rs: CLAP ABI flag (v520 clap_event_transport flags, byte-exact vs events.h; card t_d2de8ad2)
    ("claphost.rs", "pub const CLAP_TRANSPORT_HAS_BEATS_TIMELINE: u32 = 1 << 1;", 1), // non-UI file claphost.rs: CLAP ABI flag (v520 clap_event_transport flags; card t_d2de8ad2)
    ("claphost.rs", "pub const CLAP_TRANSPORT_HAS_SECONDS_TIMELINE: u32 = 1 << 2;", 1), // non-UI file claphost.rs: CLAP ABI flag (v520 clap_event_transport flags; card t_d2de8ad2)
    ("claphost.rs", "pub const CLAP_TRANSPORT_HAS_TIME_SIGNATURE: u32 = 1 << 3;", 1), // non-UI file claphost.rs: CLAP ABI flag (v520 clap_event_transport flags; card t_d2de8ad2)
    ("claphost.rs", "pub const CLAP_TRANSPORT_IS_PLAYING: u32 = 1 << 4;", 1), // non-UI file claphost.rs: CLAP ABI flag (v520 clap_event_transport flags; card t_d2de8ad2)
    ("claphost.rs", "const DISCOVERY_MAX_PRESETS: usize = 1024;", 1), // non-UI file claphost.rs: ABI/plumbing const
    ("claphost.rs", "const DISCOVERY_MAX_PROVIDERS: u32 = 8;", 1), // non-UI file claphost.rs: ABI/plumbing const
    ("ui.rs", "const DRUM_MAX_PADS: usize = 16;", 1), // geometry single-home declaration
    ("ui.rs", "const PAINT_STROKE_MAX: usize = 1024;", 1), // v1252 (card t_29103735): per-drag clip-count backstop for the arranger Paint tool, NOT layout geometry
    ("vstedit/win32.rs", "const EFF_EDIT_CAN_SIZE: i32 = 79;", 1), // non-UI file vstedit/win32.rs: ABI/plumbing const
    ("vstedit/x11.rs", "const EFF_EDIT_CAN_SIZE: i32 = 79;", 1), // non-UI file vstedit/x11.rs: ABI/plumbing const
    ("vstedit/win32.rs", "const EFF_EDIT_CLOSE: i32 = 15;", 1), // non-UI file vstedit/win32.rs: ABI/plumbing const
    ("vstedit/x11.rs", "const EFF_EDIT_CLOSE: i32 = 15;", 1), // non-UI file vstedit/x11.rs: ABI/plumbing const
    ("vstedit/mod.rs", "const EFF_EDIT_GET_RECT: i32 = 13;", 1), // non-UI file vstedit/mod.rs: ABI/plumbing const (v750: single home of the VST2 effEditGetRect opcode, was one copy per twin)
    ("vstedit/win32.rs", "const EFF_EDIT_IDLE: i32 = 19;", 1), // non-UI file vstedit/win32.rs: ABI/plumbing const
    ("vstedit/x11.rs", "const EFF_EDIT_IDLE: i32 = 19;", 1), // non-UI file vstedit/x11.rs: ABI/plumbing const
    ("vstedit/win32.rs", "const EFF_EDIT_OPEN: i32 = 14;", 1), // non-UI file vstedit/win32.rs: ABI/plumbing const
    ("vstedit/x11.rs", "const EFF_EDIT_OPEN: i32 = 14;", 1), // non-UI file vstedit/x11.rs: ABI/plumbing const
    ("vstedit/x11.rs", "const EFF_EDIT_SIZE: i32 = 78;", 1), // non-UI file vstedit/x11.rs: ABI/plumbing const
    ("vstedit/win32.rs", "const EFF_EDIT_SIZE: i32 = 80;", 1), // non-UI file vstedit/win32.rs: ABI/plumbing const
    ("vstedit/x11.rs", "const EVENT_CLIENT_MESSAGE: i32 = 33;", 1), // non-UI file vstedit/x11.rs: ABI/plumbing const
    ("vstedit/x11.rs", "const EVENT_CONFIGURE_NOTIFY: i32 = 22;", 1), // non-UI file vstedit/x11.rs: ABI/plumbing const
    ("vstedit/x11.rs", "const EVENT_DESTROY_NOTIFY: i32 = 17;", 1), // non-UI file vstedit/x11.rs: ABI/plumbing const
    ("vstedit/x11.rs", "const EVENT_EXPOSE: i32 = 12;", 1), // non-UI file vstedit/x11.rs: ABI/plumbing const
    ("vstedit/x11.rs", "const EVENT_FOCUS_IN: i32 = 9;", 1), // non-UI file vstedit/x11.rs: ABI/plumbing const
    ("vstedit/x11.rs", "const EVENT_FOCUS_OUT: i32 = 10;", 1), // non-UI file vstedit/x11.rs: ABI/plumbing const
    ("vstedit/x11.rs", "const EVENT_KEY_PRESS: i32 = 2;", 1), // non-UI file vstedit/x11.rs: ABI/plumbing const
    ("vstedit/x11.rs", "const EVENT_KEY_RELEASE: i32 = 3;", 1), // non-UI file vstedit/x11.rs: ABI/plumbing const
    ("vstedit/x11.rs", "const EVENT_REPARENT_NOTIFY: i32 = 21;", 1), // non-UI file vstedit/x11.rs: ABI/plumbing const
    ("claphost.rs", "const EV_POOL_CAP: usize = 2 * 1024 + MIDI_RESET_CAP;", 1), // v1650: open-time event staging capacity, not geometry
    ("claphost.rs", "const MAX_IN_PORTS: u32 = 64;", 1), // v1570 (card t_122b9557): NOT geometry - most input ports a CLAP may declare; pinned by v1570_oversized_input_layouts_are_refused
    ("claphost.rs", "const MAX_IN_CHANNELS: u32 = 256;", 1), // v1570 (card t_122b9557): NOT geometry - most channels per CLAP input port; pinned by v1570_oversized_input_layouts_are_refused
    ("audio/mod.rs", "const GAIN_MAX_LIN: f32 = 1.584_893_2;", 1), // non-UI file audio/mod.rs: ABI/plumbing const
    ("ui.rs", "const GRAB_EDGE_LANE: f32 = 7.0;", 1), // grab-edge tolerance single home (v175 ts-021; lane-vs-note divergence deliberate, documented at the declaration)
    ("ui.rs", "const GRAB_EDGE_NOTE: f32 = 6.0;", 1), // grab-edge tolerance single home (v175 ts-021; aliased as EDGE_PX at roll_inner)
    ("vstedit/win32.rs", "const IDM_CLOSE: usize = 0x5102;", 1), // non-UI file vstedit/win32.rs: ABI/plumbing const
    ("vstedit/win32.rs", "const IDM_REDOCK: usize = 0x5101;", 1), // non-UI file vstedit/win32.rs: ABI/plumbing const
    ("vstedit/x11.rs", "const IS_VIEWABLE: i32 = 2;", 1), // non-UI file vstedit/x11.rs: ABI/plumbing const
    ("ui/roll_body.rs", "const KEYS_W: f32 = 58.0;", 1), // v540 final home: single const declaration, ui.rs-local lane/zoom/roll geometry (confirmed, no further migration owed)
    ("ui.rs", "const LANE_H: f32 = 48.0;", 1), // v540 final home: single const declaration, ui.rs-local lane/zoom/roll geometry (confirmed, no further migration owed)
    ("ui.rs", "const LANE_DETAIL_MIN_H: f32 = 22.0;", 1), // v3430 (card t_f7f5abda): room an automation point or the "original" mark needs; replaces the retired 36 px lane floor
    ("meter.rs", "const LUFS_OFFSET: f64 = -0.691;", 1), // non-UI file meter.rs: ABI/plumbing const
    ("assets.rs", "const MAX_DEPTH: usize = 4;", 1), // non-UI file assets.rs: ABI/plumbing const
    ("audio/mod.rs", "const MIDI_QUIET_BLOCKS: u32 = 6;", 1), // non-UI file audio/mod.rs: ABI/plumbing const
    ("audio/mod.rs", "const MIDI_SILENCE_FLOOR: f32 = 1e-4;", 1), // non-UI file audio/mod.rs: ABI/plumbing const
    ("ui/mcp_windows.rs", "const MIN_H: f32 = 80.0;", 1), // non-UI file ui/mcp_windows.rs: ABI/plumbing const
    // v321 (card t_0e25f705): the ONE header-carry arming predicate — travel/hold thresholds shared by the ghost and the release decision (no second constant allowed).
    ("ui.rs", "const DOCK_CARRY_ARM_PX: f32 = 6.0;", 1),
    ("ui.rs", "const DOCK_CARRY_ARM_S: f64 = 0.25;", 1),
    ("ui.rs", "const MIN_SHARE: f32 = 56.0;", 1), // v182 ts-026: hoisted to one home (was declared twice)
    ("ui/mcp_windows.rs", "const MIN_VIS: f32 = 60.0;", 1), // non-UI file ui/mcp_windows.rs: ABI/plumbing const
    ("ui/mcp_windows.rs", "const MIN_W: f32 = 120.0;", 1), // non-UI file ui/mcp_windows.rs: ABI/plumbing const
    ("ui.rs", "const MIX_COL_GAP: f32 = 8.0;", 1), // geometry single-home declaration
    ("ui.rs", "const MIX_COL_W: f32 = 130.0;", 1), // geometry single-home declaration
    ("ui.rs", "const MIX_JACK_PLATE_W: f32 = 14.0;", 1), // v358 ANALOG-2 (card t_4fd7b076) patch-cable jack plate geometry — PAINT-ONLY anchors the analog theme's cables ride (no widget lives there, law 1): the plate's short side (vertical strip plate 14 x 30 / column plate turned 90 deg); single home read by mix_page + mixer_body (the strip and column jack paints).
    ("ui.rs", "const MIX_JACK_PLATE_H: f32 = 30.0;", 1), // v358 ANALOG-2 (card t_4fd7b076) patch-cable jack plate geometry — PAINT-ONLY anchors the analog theme's cables ride (no widget lives there, law 1): the plate's long side; two 3.5 pt jack sockets + 8 pt spacing fit it.
    ("ui.rs", "const MIX_STRIP_JACK_X: f32 = 278.0;", 1), // v358 ANALOG-2 (card t_4fd7b076) patch-cable jack plate geometry — PAINT-ONLY anchors the analog theme's cables ride (no widget lives there, law 1): strip plate x from the strip's LEFT edge: right of the controls' measured 272 pt worst-case extent (probe: header row ends 272) and inside MIX_STRIP_CONTENT_W (296), so it never sits on a control and a narrow dock still reaches it by the v184 scroll.
    ("ui.rs", "const MIX_COL_JACK_Y: f32 = 328.0;", 1), // v358 ANALOG-2 (card t_4fd7b076) patch-cable jack plate geometry — PAINT-ONLY anchors the analog theme's cables ride (no widget lives there, law 1): column plate y from the column TOP: below the control stack (Route/SC row ends ~305 pt) and inside the MIX_COL_MIN_H (362) content floor.
    ("ui.rs", "const MIX_JACK_GROW_MAX: f32 = 2.0;", 1), // v383 (card t_def61be0) patch-cable jack-plate GROWTH cap — PAINT-ONLY anchors (law 1): strip plate long side = 30 pt x clamp(track_h / TRACK_MIN_H, 1, 2), column plate = 30 pt x clamp(page_h / MIX_COL_MIN_H, 1, 2); 1.0 = the v358 plate exactly (min-height track byte-unchanged); the theme reads it back as $a[i].k. Pinned by v383_cables_scale_with_track_height.
    ("ui.rs", "const STATUS_FADE_FLOOR: f32 = 0.15;", 1), // v182 ts-026: echo-strip lifetime home (v182_echo_lifetime)
    ("ui.rs", "const STATUS_FADE_START_S: f64 = 6.0;", 1), // v182 ts-026: echo-strip lifetime home
    ("ui.rs", "const STATUS_TTL_S: f64 = 12.0;", 1), // v182 ts-026: echo-strip lifetime home
    ("ui.rs", "const TOPBAR_COMPACT_AVAIL: f32 = 700.0;", 1), // v182 ts-026: topbar fold-tier single home (v182_topbar_narrow_floor)
    ("ui.rs", "const TOPBAR_STATUS_MAX_W: f32 = 300.0;", 1), // v182 ts-026: status-strip width home
    ("ui.rs", "const TOPBAR_STATUS_MIN_W: f32 = 96.0;", 1), // v182 ts-026: status-strip width home
    ("ui.rs", "const TOOLBAR_NATURAL_W: f32 = 1256.0;", 1), // v512 t_ffd1fbaf: grid-toolbar single home - natural row width (pinned >= measured content by v512), below it the row scrolls on kit::floating_scroll
    ("ui.rs", "const TOOLBAR_ROW_H: f32 = 19.0;", 1), // v512 t_ffd1fbaf: grid-toolbar single home - one row height (pinned by v512), the scroll slot's constant height
    ("ui.rs", "const SE_WIN_W: f32 = 680.0;", 1), // v596 t_cc74bcbb: Edit-sample window single home - natural outer width (the historical default; a filling ScrollArea replaces the auto-sized window's content-min expand, same recipe as v512 TOOLBAR_NATURAL_W)
    ("ui.rs", "const SE_WIN_H: f32 = 700.0;", 1), // v2010 t_9458ec46: two more rows (bend curve, envelope) now that each number has a slider and a box; was 652 (v1103 t_7f7172cb). Preserves v596's no-scroll default and scrolling on smaller screens.
    ("ui.rs", "const PALETTE_BOTTOM_PAD: f32 = 16.0;", 1), // v1036 t_433f7af3: command-palette list single home - room kept under the scroll list for the window frame (the list clips to the viewport minus this; below the 320 px cap it scrolls on kit::floating_scroll)
    ("ui.rs", "const PALETTE_LIST_H: f32 = 320.0;", 1), // v4020 t_327450dd: the palette list's existing 320 px cap, named because the window outside reuses it
    ("ui.rs", "const PALETTE_MIN_LIST_H: f32 = 60.0;", 1), // v1036 t_433f7af3: command-palette list floor (also the window-menu max-height floor) - never collapses below ~3 rows
    ("ui.rs", "const WIN_MENU_CHROME_H: f32 = 48.0;", 1), // v1036 t_433f7af3: window-menu single home - title bar + frame subtracted from the viewport for the scroll max-height
    // v1233: diagnostics now use the measured gap between the fixed
    // controls; the three estimated TOPBAR_TAIL_* budgets are retired.
    // v3370 (t_059fc76a): TOPBAR_FOLD_AVAIL is retired too; `topbar_fit`
    // measures the row.
    ("ui.rs", "const TOPBAR_TITLE_H: f32 = 25.75;", 1), // v182 ts-026: topbar title block home (probe-measured)
    ("ui.rs", "const TOPBAR_TITLE_W: f32 = 140.0;", 1), // v182 ts-026: topbar title block home
    ("ui.rs", "const PAN_WHEEL_LINE: f32 = 80.0;", 1), // v540 final home: single const declaration, ui.rs-local lane/zoom/roll geometry (confirmed, no further migration owed)
    ("audio/note_route.rs", "pub(super) const NOTES_PER_BLOCK: usize = 4096;", 1), // v1670 (t_5f102ac3): preallocated audio-thread note buffer, not geometry
    ("audio/bent_note.rs", "const TAIL_S: usize = 10;", 1), // v1930 (t_410c0abd): longest rendered release in seconds, not geometry
    ("audio/bent_note.rs", "const SILENCE: f32 = 1e-5;", 1), // v1930 (t_410c0abd): peak level that ends a render, not geometry
    ("audio/bent_note.rs", "const BEFORE_PER_BLOCK: usize = 256;", 1), // v1930 (t_410c0abd): MIDI messages per plugin block, not geometry
    ("audio/bent_note.rs", "const TAPS: usize = 16;", 1), // v1930 (t_410c0abd): read filter half width in samples, not geometry
    ("audio/bent_note.rs", "const STEPS: usize = 512;", 1), // v1930 (t_410c0abd): read filter table resolution, not geometry
    ("audio/bus_waveform.rs", "pub const BUS_WAVE_FRAMES: usize = 256;", 1), // v2950 (t_9362743d): audio frames per waveform column, not geometry
    ("audio/bus_waveform.rs", "const RING: usize = 2048;", 1), // v2950 (t_9362743d): columns kept per track, not geometry
    ("audio/bus_waveform.rs", "const ROW: usize = 8192;", 1), // v2950 (t_9362743d): longest audio block in frames, not geometry
    ("audio/voice_shift.rs", "pub(super) const UNCLEAR: f32 = 0.4;", 1), // v1950 (t_492f8f04): pitch detection threshold, not geometry
    ("audio/voice_shift.rs", "const QUIET: f32 = 1e-4;", 1), // v1950 (t_492f8f04): peak level without a pitch, not geometry
    ("audio/voice_shift.rs", "const FRAMES: usize = 375;", 1), // v1950 (t_492f8f04): level measurements per second, not geometry
    ("audio/voice_shift.rs", "const BLUR: f64 = 0.046;", 1), // v2051 (t_492f8f04): extra smoothing limit in seconds, not geometry
    ("audio/voice_shift.rs", "const FLOOR: f32 = 1e-8;", 1), // v1950 (t_492f8f04): lowest harmonic power, not geometry
    ("vsthost.rs", "const NOTE_OUT_CAP: usize = 4096;", 1), // v1670 (t_5f102ac3): preallocated audio-thread note queue, not geometry
    ("vsthost.rs", "const RING_CAP: usize = 1 << 16;", 1), // non-UI file vsthost.rs: ABI/plumbing const
    ("vsthost.rs", "const MAX_PINS: i32 = 256;", 1), // v1561 (t_550a3711): VST2 AEffect channel allocation bound, not geometry
    ("vsthost.rs", "pub(crate) const MIDI_RESET_CAP: usize = 16 * (128 + 5) + 1;", 1), // v1650: maximum transport release burst, not geometry
    ("claphost.rs", "const RING_CAP: usize = 64 * 1024;", 1), // non-UI file claphost.rs: ABI/plumbing const
    ("ui.rs", "const RULER_HANDLE_HIT: f32 = 8.0;", 1), // v540 final home: single const declaration, ui.rs-local lane/zoom/roll geometry (confirmed, no further migration owed)
    ("lib.rs", "const SIGTRAP: i32 = 5;", 1), // non-UI file lib.rs: ABI/plumbing const
    ("ui.rs", "const SMAP_BW: f32 = 14.0;", 1), // geometry single-home declaration
    ("ui.rs", "const SMAP_NW: usize = 128;", 1), // geometry single-home declaration
    ("ui.rs", "const SMAP_ROLL_W: f32 = 75.0 * SMAP_WW;", 1), // v540 final home: single const declaration, ui.rs-local lane/zoom/roll geometry (confirmed, no further migration owed)
    ("ui.rs", "const SMAP_WW: f32 = 24.0;", 1), // geometry single-home declaration
    ("ui.rs", "const SNAP_BOTTOM: f32 = 110.0;", 1), // geometry single-home declaration
    ("ui.rs", "const SNAP_EDGE: f32 = 150.0;", 1), // geometry single-home declaration
    ("ui.rs", "const TOPBAR_H: f32 = 44.0;", 1), // geometry single-home declaration
    ("ui.rs", "const TOP_DB: f32 = 6.0;", 1), // v540 final home: single const declaration, ui.rs-local lane/zoom/roll geometry (confirmed, no further migration owed)
    // v296 (t_4b38360f): height of the roll's ruler band (the bar-number strip) — the seek/start-marker grab area; ~ one 9 px bar numeral + padding, same family as the v271 grab bands.
    ("ui.rs", "const ROLL_RULER_H: f32 = 16.0;", 1),
    ("ui.rs", "const TRACK_FLOOR_H: f32 = 1.0;", 1), // v3430 (card t_f7f5abda): shortest height a track can be dragged to (owner: "essentially 1 pixel")
    ("ui.rs", "const TRACK_MIN_H: f32 = 96.0;", 1), // v540 final home: single const declaration, ui.rs-local lane/zoom/roll geometry (confirmed, no further migration owed)
    ("ui.rs", "const TRACK_SEP: f32 = 3.0;", 1), // v540 final home: single const declaration, ui.rs-local lane/zoom/roll geometry (confirmed, no further migration owed) — v280 card t_804a3ae8 restored 5->3 px — the v275 thickening targeted the wrong element; the child dividers ride this family thickness in the COL_LANE_DIVIDER tone
    ("ui.rs", "const TRACK_SEP_HIT: f32 = 7.0;", 1), // v540 final home: single const declaration, ui.rs-local lane/zoom/roll geometry (confirmed, no further migration owed)
    // v330 (card t_61687f01): the track-tint alpha home — the built-in
    // per-(base, surface) constants, the single source for the whole-track
    // color wash (track_tint); a theme's explicit `tint.track_alpha` token
    // replaces them wholesale when supplied (the bundled minimal theme does —
    // the v307 law: no theme-id branch in painter code). Values are the
    // MEASURED law-8 caps (the matrix pin v330_track_tint_matrix_contrast_and_delta
    // prints the full table and the worst ratio per row lives in the const's
    // own comment); changing one is a design decision, never a drive-by.
    ("ui.rs", "const TRACK_TINT_HEAD_DARK: f32 = 0.06;", 1), // v330 tint alpha home (built-in dark head plate)
    ("ui.rs", "const TRACK_TINT_HEAD_LIGHT: f32 = 0.09;", 1), // v330 tint alpha home (built-in light head plate)
    ("ui.rs", "const TRACK_TINT_LANE_DARK: f32 = 0.055;", 1), // v330 tint alpha home (built-in dark lane; capped by the muted tag)
    ("ui.rs", "const TRACK_TINT_LANE_LIGHT: f32 = 0.055;", 1), // v330 tint alpha home (IDENTICAL to dark by design — the lane canvas is dark SPEC_BG in both variants)
    ("ui.rs", "const TRACK_TINT_STRIP_DARK: f32 = 0.09;", 1), // v330 tint alpha home (built-in dark strip)
    ("ui.rs", "const TRACK_TINT_STRIP_LIGHT: f32 = 0.04;", 1), // v330 tint alpha home (built-in light strip — capped by the fixed gray(140) level caption at 3.17:1)
    ("ui.rs", "const LANE_X_HINT_SLOT: f32 = 12.0;", 1), // v492 card t_5c721033: lane clip-name elision reserves the selection x slot (13 px glyph ~7 + 3 inset + 2 air); single home, no color
    ("ui.rs", "const VEL_LANE_H: f32 = 30.0;", 1), // v540 final home: single const declaration, ui.rs-local lane/zoom/roll geometry (confirmed, no further migration owed)
    // v271 (t_e1e33b3c): the lane-resize clamp bounds — set_vel_lane_h and
    // the frame read share these homes; mcp_settings/meta mirrors the domain.
    ("ui.rs", "const VEL_LANE_MIN_H: f32 = 12.0;", 1),
    // v463 (t_bc486faa, roll overlap sweep): the label-collision floors - min y-gap between velocity-lane ppp/mf/fff labels, and the min row height that carries 19-EDO intermediate key labels (8 px font, 9 px galley box). Both only SUPPRESS a label that would overprint a neighbour; the lane/row geometry is untouched.
    ("ui.rs", "const VEL_REF_LABEL_MIN_GAP: f32 = 6.0;", 1),
    ("ui.rs", "const EDO_INTERMEDIATE_MIN_ROW_H: f32 = 9.0;", 1),
    ("ui.rs", "const VEL_LANE_MAX_H: f32 = 240.0;", 1),
    ("ui/roll_body.rs", "const VEL_PAD: f32 = 2.0;", 1), // v540 final home: single const declaration, ui.rs-local lane/zoom/roll geometry (confirmed, no further migration owed)
    ("ui.rs", "const WAVE_CACHE_MAX: usize = 8;", 1), // v245: cache cap (bytes bound ≤256 KB), not layout geometry
    ("ui.rs", "const WIN_BTN_STRIP: f32 = 64.0;", 1), // geometry single-home declaration
    ("ui.rs", "const WIN_DOCK_BTN_W: f32 = 22.0;", 1), // geometry single-home declaration
    ("ui.rs", "const WIN_HEAD_H: f32 = 27.0;", 1), // geometry single-home declaration
    ("ui.rs", "const ZOOM_DEFAULT: f32 = 160.0;", 1), // v540 final home: single const declaration, ui.rs-local lane/zoom/roll geometry (confirmed, no further migration owed)
    ("ui.rs", "const ZOOM_MAX: f32 = 2400.0;", 1), // v540 final home: single const declaration, ui.rs-local lane/zoom/roll geometry (confirmed, no further migration owed)
    ("ui.rs", "const ZOOM_MIN: f32 = 3.0;", 1), // v540 final home: single const declaration, ui.rs-local lane/zoom/roll geometry (confirmed, no further migration owed)
    ("ui.rs", "const ZOOM_WHEEL_LINE: f32 = 0.12;", 1), // v540 final home: single const declaration, ui.rs-local lane/zoom/roll geometry (confirmed, no further migration owed)
    ("ui.rs", "const ZOOM_WHEEL_PX: f32 = 0.01;", 1), // v540 final home: single const declaration, ui.rs-local lane/zoom/roll geometry (confirmed, no further migration owed)
    ("midipat.rs", "pub const BEND_FULL_ST: f32 = 12.0;", 1), // non-UI file midipat.rs: ABI/plumbing const
    ("claphost.rs", "pub const CLAP_LOG_DEBUG: u32 = 0;", 1), // non-UI file claphost.rs: ABI/plumbing const
    ("claphost.rs", "pub const CLAP_LOG_ERROR: u32 = 3;", 1), // non-UI file claphost.rs: ABI/plumbing const
    ("claphost.rs", "pub const CLAP_LOG_FATAL: u32 = 4;", 1), // non-UI file claphost.rs: ABI/plumbing const
    ("claphost.rs", "pub const CLAP_LOG_HOST_MISBEHAVING: u32 = 5;", 1), // non-UI file claphost.rs: ABI/plumbing const
    ("claphost.rs", "pub const CLAP_LOG_INFO: u32 = 1;", 1), // non-UI file claphost.rs: ABI/plumbing const
    ("claphost.rs", "pub const CLAP_LOG_PLUGIN_MISBEHAVING: u32 = 6;", 1), // non-UI file claphost.rs: ABI/plumbing const
    ("claphost.rs", "pub const CLAP_LOG_WARNING: u32 = 2;", 1), // non-UI file claphost.rs: ABI/plumbing const
    ("claphost.rs", "pub const CLAP_NAME_SIZE: usize = 256;", 1), // non-UI file claphost.rs: ABI/plumbing const
    ("claphost.rs", "pub const CLAP_PARAM_IS_ENUM: u32 = 1 << 4;", 1), // non-UI file claphost.rs: ABI/plumbing const
    ("claphost.rs", "pub const CLAP_PARAM_IS_HIDDEN: u32 = 1 << 2;", 1), // non-UI file claphost.rs: ABI/plumbing const
    ("claphost.rs", "pub const CLAP_PARAM_IS_READONLY: u32 = 1 << 3;", 1), // non-UI file claphost.rs: ABI/plumbing const
    ("claphost.rs", "pub const CLAP_PATH_SIZE: usize = 1024;", 1), // non-UI file claphost.rs: ABI/plumbing const
    ("claphost.rs", "pub const CLAP_PRESET_DISCOVERY_IS_FACTORY_CONTENT: u32 = 1 << 0;", 1), // non-UI file claphost.rs: ABI/plumbing const
    ("claphost.rs", "pub const CLAP_PROCESS_ERROR: i32 = 0;", 1), // non-UI file claphost.rs: ABI/plumbing const
    ("crash.rs", "pub const CRASH_KEEP: usize = 10;", 1), // non-UI file crash.rs: ABI/plumbing const
    ("meter.rs", "pub const DISPLAY_POINTS: usize = 1024;", 1), // non-UI file meter.rs: ABI/plumbing const
    ("tune.rs", "pub const A4_DEFAULT_HZ: f64 = 440.0;", 1), // v1055 (card t_fbce4948): NOT geometry — the A4 reference default (the Config/Project serde default's single home); caught by the mechanical const scan; pinned by v1055_ref_model_law
    ("tune.rs", "pub const A4_MIN_HZ: f64 = 16.0;", 1), // v1055 (card t_fbce4948): NOT geometry — the A4 reference low clamp (sanitize_ref single home)
    ("tune.rs", "pub const A4_MAX_HZ: f64 = 4096.0;", 1), // v1055 (card t_fbce4948): NOT geometry — the A4 reference high clamp (sanitize_ref single home)
    ("tune.rs", "pub const EDO_DEFAULT_N: u32 = 12;", 1), // non-UI file tune.rs: ABI/plumbing const
    ("tune.rs", "pub const EDO_MAX: u32 = 128;", 1), // non-UI file tune.rs: ABI/plumbing const
    ("tune.rs", "pub const EDO_MIN: u32 = 1;", 1), // non-UI file tune.rs: ABI/plumbing const
    ("tune.rs", "const LABEL_MEMO_ROWS: usize = 128;", 1), // non-UI file tune.rs: plumbing const (v222 label-memo depth = keyboard size)
    ("claphost.rs", "pub const EVENT_SLOT: usize = 64;", 1), // non-UI file claphost.rs: ABI/plumbing const
    ("audio/rt_recovery.rs", "pub const FAULT_DEVICE: u32 = 2;", 1), // non-UI file audio/rt_recovery.rs: ABI/plumbing const
    ("audio/rt_recovery.rs", "pub const FAULT_NONE: u32 = 0;", 1), // non-UI file audio/rt_recovery.rs: ABI/plumbing const
    ("audio/rt_recovery.rs", "pub const FAULT_STREAM: u32 = 1;", 1), // non-UI file audio/rt_recovery.rs: ABI/plumbing const
    ("meter.rs", "pub const SPEC_WINDOW_CAP: usize = 32768;", 1), // non-UI file meter.rs: DSP plumbing const — v326 (card t_3538b47b): deepest capture window (32768 = 0.68 s @48 kHz; v278's 65536 halved by the measured deep-band temporal-response fix), zero geometry; single home feeding FFT_WINDOW (alias of this cap) + the deep band's npo2 clamp; the measured cap that keeps the band bank at 1082 us/frame (citest, v326 interleave bench — 6.5 % of the 16.6 ms budget)
    ("meter.rs", "pub const SPEC_JITTER_TAU_S: f32 = 0.08;", 1), // non-UI file meter.rs: DSP plumbing const — v326 (card t_3538b47b): the jitter-cancellation EMA for over-target windows (deep band), zero geometry; single home = SpecBand::new's tau law; K chosen from measured {0.08, 0.12, 0.16} (jitter mx 0.41/0.32/0.25 dB, spread 2.8/2.2/1.7x, rise 29/31/33 frames)
    ("audio/mod.rs", "pub const GAIN_MAX_DB: f32 = 12.0;", 1), // non-UI file audio/mod.rs: ABI/plumbing const
    ("audio/rt_recovery.rs", "pub const JACK_REBUILD_BUDGET: u32 = 3;", 1), // non-UI file audio/rt_recovery.rs: ABI/plumbing const
    ("presetbar.rs", "pub const LABEL_COL: f32 = 72.0;", 1), // non-UI file presetbar.rs: ABI/plumbing const
    ("audio/mod.rs", "pub const LOOP_CAP: u32 = 2_880_000;", 1), // non-UI file audio/mod.rs: ABI/plumbing const
    ("synth.rs", "pub const MAP_EXISTS: u32 = 0x8000_0000;", 1), // non-UI file synth.rs: ABI/plumbing const
    ("synth.rs", "pub const MIN_LOOP_FRAMES: f64 = 32.0;", 1), // non-UI file synth.rs: v187 SAMP-LP-1 loop region floor (DSP plumbing const, single home clamps host_load_loop; pinned by v187_host_loop_ms_to_frames_and_clamps)
    ("mcp/http.rs", "pub const MAX_BODY: usize = 1_000_000;", 1), // non-UI file mcp/http.rs: ABI/plumbing const
    ("xfcurve.rs", "pub const XF_MAX_NODES: usize = 32;", 1), // non-UI file xfcurve.rs: v193 SAMP-XF-3 custom-curve node cap (docs/SAMPLER-XFADE.md § 5 law, single home enforced by normalize; pinned by v193_normalize_endpoint_dedup_and_cap)
    ("audio/mod.rs", "pub const MAX_LOOPS: usize = 128;", 1), // non-UI file audio/mod.rs: ABI/plumbing const
    ("synth.rs", "pub const MAX_MAP_SLOTS: usize = 64;", 1), // non-UI file synth.rs: ABI/plumbing const
    ("audio/mod.rs", "pub const MAX_SLOTS: usize = 16;", 1), // non-UI file audio/mod.rs: ABI/plumbing const
    ("midipat.rs", "const NB_MIN_DT: f32 = 1.2e-6;", 1), // v1810 (t_4a9e8844): time step the file stores for a note curve point, not geometry
    ("midipat.rs", "pub const NB_MAX_C: f32 = 2.0;", 1), // non-UI file midipat.rs: curvature range of a note curve (v1681), not a layout size
    ("midipat.rs", "pub const NB_MAX_CENTS: f32 = 2400.0;", 1), // non-UI file midipat.rs: ABI/plumbing const
    ("midipat.rs", "pub const MAX_NOTE_TICKS: u32 = 1024 * 4 * PPQ as u32;", 1), // v2000 (t_421b9efa): cap in ticks on the note length saved in the config, not geometry
    ("midipat.rs", "pub const NB_MAX_PTS: usize = 1001;", 1), // non-UI file midipat.rs: ABI/plumbing const; v3010 (card t_a97f1f6f) raised it from 16 to one point per file step
    ("midipat.rs", "const NB_JOIN_DT: f32 = 1e-3;", 1), // non-UI file midipat.rs: v3010 (card t_a97f1f6f) time of the jump at a pitch stroke's edge, as a fraction of the note; not a layout size
    ("midipat.rs", "const NB_KEEP_EPS: f32 = 1.0;", 1), // non-UI file midipat.rs: v3010 (card t_a97f1f6f) cents a redraw may move the curve outside the stroke; not a layout size
    ("midipat.rs", "pub const NB_FIT_PTS: usize = 16;", 1), // non-UI file midipat.rs: v3010 (card t_a97f1f6f) point budget of one fitted stroke, the value NB_MAX_PTS had
    ("vsthost.rs", "pub const PRESET_KIND_FILE: u32 = 0;", 1), // non-UI file vsthost.rs: ABI/plumbing const
    ("vsthost.rs", "pub const PRESET_KIND_PLUGIN: u32 = 1;", 1), // non-UI file vsthost.rs: ABI/plumbing const
    ("audio/rt_recovery.rs", "pub const RETRY_BUDGET: u32 = 2;", 1), // non-UI file audio/rt_recovery.rs: ABI/plumbing const
    ("meter.rs", "pub const SPEC_F_MAX: f32 = 20_000.0;", 1), // non-UI file meter.rs: ABI/plumbing const
    ("meter.rs", "pub const SMOOTH_OCTAVES: f32 = 1.0 / 12.0;", 1), // non-UI file meter.rs: v185 LINE smoothing width (single kernel home, pinned by v185_smooth_kernel_constant_field_and_symmetry)
    ("meter.rs", "pub const SPEC_INTEGRATION_S: f32 = 0.25;", 1), // non-UI file meter.rs: v294 (card t_6975b887) DSP plumbing const — common spectrum integration time in SECONDS, zero geometry; single home read by SpecBand::new (tau law, pinned by v294_band_tau_tops_short_windows_up_to_the_common_target)
    ("meter.rs", "pub const SPEC_F_MIN: f32 = 30.0;", 1), // non-UI file meter.rs: ABI/plumbing const
    ("audio/mod.rs", "const SILENT_TAKE_FLOOR: f32 = 1e-5;", 1), // non-UI file audio/mod.rs: v199 take-capture silence floor (DSP plumbing const, single home read by take_captured in ship_take; pinned by v199_silent_floor_law)
    ("audio/export_curves.rs", "pub(super) const CURVE_STEP: usize = 256;", 1), // v2510 (card t_b3ffa7af): samples between two readings of an automation curve in an export (audio plumbing, zero geometry), single home read by Level::ride and, v2540, by the script instrument and effect passes; card comment on t_2076e182
    ("ui/v2540_export_plugin_curves_tests.rs", "const HAND: f32 = 0.4;", 1), // v2540 (card t_9ad74c84): test-only parameter value set by hand before the first curve (zero geometry); card comment on t_2076e182
    ("ui/v2550_export_tempo_curve_tests.rs", "const RATE: f64 = 4.0;", 1), // v2550 (card t_2a9d072e): test-only gate cycles per beat of the bundled gater (zero geometry); card comment on t_2076e182
    ("midiin.rs", "pub const STALL_SKIP: u32 = 256;", 1), // non-UI file midiin.rs: ABI/plumbing const
    ("quantize.rs", "pub const TRIM_FLOOR_DB: f32 = -60.0;", 1), // non-UI file quantize.rs: ABI/plumbing const
    ("quantize.rs", "pub const BEATS_PER_WHOLE: u32 = 4;", 1), // v389 (t_fff2e221): non-UI grid math const, 1/N whole-note denominators
    ("quantize.rs", "pub const MAX_DENOMINATOR: u32 = 1024;", 1), // v389 (t_fff2e221): non-UI parse bound for custom 1/N
    ("project.rs", "pub const VERSION: u32 = 5;", 1), // non-UI file project.rs: ABI/plumbing const
    ("project.rs", "pub const TEMPO_VERSION: u32 = 4;", 1), // v2960 (t_52ce4b11): format stamp of a multi-section tempo project, split from VERSION (zero geometry)
    ("project.rs", "pub const BASE_VERSION: u32 = 3;", 1), // v407 (card t_f9fc30c5): the version a single-section project still WRITES — format constant (zero geometry), single home read by Project::file_version and every single-section writer (Project::save, ui.rs build_project)
    ("vsthost.rs", "pub const VST_BLOCK: usize = 512;", 1), // non-UI file vsthost.rs: ABI/plumbing const
    ("vsthost.rs", "pub const VST_MAX_PARAMS: usize = 8192;", 1), // non-UI file vsthost.rs: ABI/plumbing const
    ("vsthost.rs", "pub(crate) const MIDI_QUEUE_CAP: usize = 8192;", 1), // non-UI file vsthost.rs: ABI/plumbing const
    ("vsthost.rs", "pub(crate) const MIDI_RETRY_MAX: u32 = 4;", 1), // non-UI file vsthost.rs: v227 RT MIDI contention retry budget (timing const, zero geometry; single home read only by deliver_contention; pinned by v227_contention_seam_law; card comment on t_2076e182)
    ("vsthost.rs", "pub(crate) const VST3_K_IS_PROGRAM_CHANGE: u32 = 1 << 15;", 1), // non-UI file vsthost.rs: ABI/plumbing const
    ("ui.rs", "const RACK_POLL_SECS: f64 = 2.0;", 1), // v211 (card t_e2a4aebd): rack live-refresh poll period — timing const (zero geometry), single home inside rack_live_tick (throttle pinned by v211_rack_poll_throttled)
    ("meter.rs", "const WINDOW_RING: usize = 64;", 1), // v231 (card t_8a204a76): LufsMeter 100 ms window-ring capacity — memory-plumbing const (zero geometry), single home read only by the ring math (boundedness pinned by v231_silence_grows_no_accumulators; card comment on t_2076e182)
    ("meter.rs", "const LRA_HISTORY_HOURS: usize = 6;", 1), // v231 (card t_8a204a76): EBU 3342 LRA sliding-history span — timing const (zero geometry), single home feeding LRA_MAX_SAMPLES (eviction pinned by v231_lra_eviction_keeps_exact_capped_tail; card comment on t_2076e182)
    ("vstedit/mod.rs", "pub(crate) const BUDGET: usize = 64;", 1), // v238 (card t_4015f382): housekeeping param-pull dispatch cap per beat — timing/plumbing const (zero geometry), single home read only by PullBudget::beat (cap law pinned by v238_budget_caps_big_plugin_window_per_beat; card comment on t_2076e182)
    ("scriptbuild.rs", "pub const COMPILE_POOL_CAP: usize = 8;", 1), // v248 (card t_f50a4572): rustc compile-pool worker cap — build-plumbing const (zero geometry), single home read only by pool_cap (contention battery P8 0.48s vs P16 0.41s justifies 8; pinned by v248_run_bounded_caps_concurrency)
    ("ui.rs", "const MIX_LINK_CHIP_W: f32 = 110.0;", 1), // v277 (card t_e780ec9c): the mixer link toggle's reserved slot width — ONE home read by the docked header widget's add_sized, the floating title-bar chip rect (win_link_chip_rect) and both header-strip carry exclusions; the no-reflow law is pinned by v277_link_header_no_reflow; card comment on t_2076e182
    ("ui.rs", "const MIX_SCROLL_CHIP_W: f32 = 118.0;", 1), // v455 (card t_aeba5266): the mixer scroll-mode toggle's reserved slot width — the pre-existing 118.0 literal inside mix_scroll_mode_toggle promoted to ONE home (value byte-frozen) read by the toggle add_sized, mix_scroll_in_head and titlebar_band_w, so the docked-header placement and the body-row fallback can never disagree; pinned by v455_mixer_header_completeness_audit; card comment on t_aeba5266
    ("ui.rs", "const MIX_HEAD_CHIPS_MIN_W: f32 = 400.0;", 1), // v455 (card t_aeba5266): minimum docked-mixer header width before the column view's scroll toggle rides the header (x/float/- + link chip 110 + scroll chip 118 + title sliver) — below it the toggle keeps its body row (v30 horizontal trap: a chip clipped out of a header is unreachable); single home read only by mix_scroll_in_head; pinned by v455_narrow_and_float_keep_toggle_reachable; card comment on t_aeba5266
    ("ui.rs", "const AUTO_FIT_SCALE: f32 = 100.0;", 1), // v406 (card t_cc79bf38): automation freehand stroke -> fit_pitch_stroke unit lift (canvas y fraction x100 = percent of range) — fit-law const (zero geometry), read only by auto_commit_stroke; mirrors the NB_FIT_EPS row
    ("ui.rs", "const AUTO_FIT_EPS: f32 = 1.0;", 1), // v406 (card t_cc79bf38): automation freehand fit tolerance = 1 % of the target range — fit-law const (zero geometry), single home in auto_commit_stroke; pinned by v406_z_drag_draws_a_simplified_curve_and_undo_removes_it_in_one_step
    ("ui/pitch_stroke.rs", "pub(super) const NB_GRAB_PX: f32 = 4.0;", 1), // v3010 (card t_a97f1f6f): how near a pitch stroke counts as on the note's end or its curve — input tolerance (paints nothing), single home read by the stroke's press, drag and release
    ("ui/pitch_stroke.rs", "const NB_SAMPLE_DT: f32 = 2.1e-3;", 1), // v3010 (card t_a97f1f6f): smallest gap between fitted stroke samples in note lengths — file-resolution const (zero geometry), single home in redraw
    ("ui.rs", "const NB_FIT_EPS: f32 = 4.0;", 1), // v268 (card t_91a42416): pitch-curve SMART FIT tolerance in cents — fit-law const (zero geometry), single home read only by the CONTINUOUS commit branch of roll_inner (its fit_pitch_stroke call; the SIMPLE branch uses fit_best_segment and never reads eps); tolerance contract pinned by v268_fit_dome_fewer_nodes_than_rdp_within_band + docs/SAMPLER-PITCH.md § 4 (v268_fit_contract_doc_is_the_spec); card comment on t_2076e182
    ("meter.rs", "pub const SPEC_BAR_PITCH_PX: f32 = 3.0;", 1), // v274 (card t_eeed80df): THE bar-width law home — fixed pixel pitch (2 px bar + 1 px gap) of the master spectrum's equal-width bars; single home, mirrored by the parametric EQ analyser const (pinned equal by v274_eq_bars_mirror_width_law), tiling law pinned by v274_bar_geometry_equal_width; card comment on t_2076e182
    ("assets.rs", "pub const RACK_SCAN_BATCH: usize = 256;", 1), // v286 (card t_8fc836c2): files per streamed rack-index batch — throughput const (zero geometry), single home read only by scan_into's flush; progressive-count contract pinned by v286_rack_folder_import_never_blocks_the_frame_loop (the cfg(test) permit gate is one-permit-per-batch); card comment on t_2076e182
    ("theme/mod.rs", "pub const ABI_MAJOR: i64 = 1;", 1), // THEME-2 (card t_f90cff4d): the theme-file ABI major this build implements — loader contract const (zero geometry), single home read only by the resolver's ABI check; non-UI file theme/mod.rs: loader budget const
    ("theme/mod.rs", "pub const MAX_BYTES: usize = 262_144;", 1), // THEME-2 (card t_f90cff4d): per-theme-file size cap — loader budget const (zero geometry), single home read only by read_capped; non-UI file theme/mod.rs: loader budget const
    ("theme/mod.rs", "pub const MAX_FILES: usize = 64;", 1), // THEME-2 (card t_f90cff4d): themes-folder scan cap — loader budget const (zero geometry), single home read only by scan; non-UI file theme/mod.rs: loader budget const
    ("theme/mod.rs", "pub const MAX_VARS: usize = 512;", 1), // THEME-2 (card t_f90cff4d): per-theme var count cap — loader budget const (zero geometry), single home read only by the resolver; non-UI file theme/mod.rs: loader budget const
    ("theme/jsonc.rs", "pub const MAX_OBJECT_MEMBERS: usize = 512;", 1), // v1017 (card t_6c7d0332): per-object JSONC member cap — parser budget const (zero geometry), single home read only by the object() parser; bounds key-heavy parse time the MAX_BYTES file cap cannot (the old O(n^2) dup-key scan); mirrors theme::MAX_VARS
    ("theme/mod.rs", "pub const MAX_NODES: usize = 4096;", 1), // THEME-2 (card t_f90cff4d): per-theme expression-node budget — loader budget const (zero geometry), single home read only by the resolver; non-UI file theme/mod.rs: loader budget const
    ("theme/mod.rs", "pub const FLOOR_RATIO: f32 = 3.0;", 1), // THEME-2 (card t_f90cff4d): law 8 contrast floor — policy const (zero geometry), single home read only by the resolver's floor check; non-UI file theme/mod.rs: loader budget const
    ("theme/mod.rs", "pub const ID_MAX: usize = 32;", 1), // THEME-2 (card t_f90cff4d): theme-id length cap — loader budget const (zero geometry), single home read only by valid_id; non-UI file theme/mod.rs: loader budget const
    ("ui.rs", "const MSG_BUDGET: usize = 16;", 1), // v286 (card t_8fc836c2): index messages drained per job per frame by poll_rack_index — frame-budget const (zero geometry), single home inside the landing fn (bounded-drain law pinned by v286_rack_folder_import_never_blocks_the_frame_loop); card comment on t_2076e182
    ("ui/igraph_view.rs", "const COL_GAP: f32 = 72.0;", 1), // v301 (card t_96fc12ea): routing-graph window canvas geometry — ONE home in ui/igraph_view.rs read only by layout() (column/row/gutter pitch of the pure layout; pinned by v301_igraph_columns_model + v301_igraph_layout_geometry_and_edges_anchor_on_rows); card comment on t_2076e182
    ("ui/igraph_view.rs", "const COL_W: f32 = 168.0;", 1), // v301 (card t_96fc12ea): routing-graph window canvas geometry — ONE home in ui/igraph_view.rs read only by layout() (column/row/gutter pitch of the pure layout; pinned by v301_igraph_columns_model + v301_igraph_layout_geometry_and_edges_anchor_on_rows); card comment on t_2076e182
    ("ui/igraph_view.rs", "const DEV_W: f32 = 200.0;", 1), // v437 (card t_01ef5755): routing-graph DEVICE column width — ONE home in ui/igraph_view.rs read only by layout() (wider than COL_W for hardware port names); pinned by v437_route_all_ui_no_overlap_at_60_plus_ports; card comment on t_01ef5755
    ("ui/igraph_view.rs", "const EXT_W: f32 = 150.0;", 1), // v301 (card t_96fc12ea): routing-graph window canvas geometry — ONE home in ui/igraph_view.rs read only by layout() (column/row/gutter pitch of the pure layout; pinned by v301_igraph_columns_model + v301_igraph_layout_geometry_and_edges_anchor_on_rows); card comment on t_2076e182
    ("ui/igraph_view.rs", "const HEAD_H: f32 = 38.0;", 1), // v301 (card t_96fc12ea): routing-graph window canvas geometry — ONE home in ui/igraph_view.rs read by layout() / canvas() / anchor() (column/row/gutter pitch of the pure layout; pinned by v301_igraph_columns_model + v301_igraph_layout_geometry_and_edges_anchor_on_rows); card comment on t_2076e182
    ("ui/igraph_view.rs", "const PAD: f32 = 12.0;", 1), // v301 (card t_96fc12ea): routing-graph window canvas geometry — ONE home in ui/igraph_view.rs read only by layout() (column/row/gutter pitch of the pure layout; pinned by v301_igraph_columns_model + v301_igraph_layout_geometry_and_edges_anchor_on_rows); card comment on t_2076e182
    ("ui/igraph_view.rs", "const ROW_H: f32 = 20.0;", 1), // v301 (card t_96fc12ea): routing-graph window canvas geometry — ONE home in ui/igraph_view.rs read by layout() / canvas() / anchor() (column/row/gutter pitch of the pure layout; pinned by v301_igraph_columns_model + v301_igraph_layout_geometry_and_edges_anchor_on_rows); card comment on t_2076e182
    ("ui/igraph_view.rs", "const STUB_LEN: f32 = 24.0;", 1), // v301 (card t_96fc12ea): routing-graph window canvas geometry — ONE home in ui/igraph_view.rs read only by layout() (column/row/gutter pitch of the pure layout; pinned by v301_igraph_columns_model + v301_igraph_layout_geometry_and_edges_anchor_on_rows); card comment on t_2076e182
    ("tune.rs", "pub const BUNDLED_PACK_EDO: u32 = 24;", 1), // v336 (card t_76bb6854): NOT geometry — the bundled 24-EDO pack's default-binding EDO number, caught by the mechanical const scan; ONE home for the default binding (tune::ensure_bundled_default); pinned by v336_default_binding_law; card comment on t_2076e182
    ("mcp/script.rs", "const MAX_STEPS: usize = 10_000;", 1), // v405 (card t_187e5ab5): .slscript whole-script step cap — a DoS bound on parsed script text (zero geometry), single home read only by script::parse; card comment on t_187e5ab5
    ("mcp/script_cli.rs", "const BUSY_RETRIES: usize = 5;", 1), // v410 (card t_68f91f62): -32001 retry cap, a transport pacing bound (zero geometry), single home read only by send_with_retry; design §4
    ("mcp/script.rs", "const MAX_LOOP_ITERS: usize = 4096;", 1), // v417 (card t_3f1c49a6): .slscript loop/poll DoS bound — iterations per for; zero geometry, single home read only by script::parse
    ("mcp/script.rs", "const MAX_LOOP_DEPTH: usize = 4;", 1), // v417 (card t_3f1c49a6): .slscript loop/poll DoS bound — loop nesting depth; zero geometry, single home read only by script::parse
    ("config.rs", "pub const DOCK_HIST_PER_WINDOW: usize = 32;", 1), // v337 (card t_5c1e5f9c): dock-geometry-history LRU cap — persistence bound (zero geometry), single home read only by DockHist::trim; card comment on t_5c1e5f9c
    ("config.rs", "pub const DOCK_HIST_PER_EDGE: usize = 6;", 1), // v337 (card t_5c1e5f9c): per-(window,edge) history cap — persistence bound (zero geometry), single home read only by DockHist::trim; card comment on t_5c1e5f9c
    ("config.rs", "pub const DOCK_HIST_GLOBAL_CAP: usize = 512;", 1), // v337 (card t_5c1e5f9c): hard global record cap so a config cannot grow unbounded — persistence bound (zero geometry), single home read only by DockHist::trim; card comment on t_5c1e5f9c
    ("config.rs", "pub const DOCK_HIST_MAX_PX: f32 = 16384.0;", 1), // v337 (card t_5c1e5f9c): hostile-input clamp ceiling for a hand-edited history rect — persistence bound (not layout geometry), single home read by DockGeomRec::new + the restore lookup; card comment on t_5c1e5f9c
    ("ui/native_panel/place.rs", "const SETTLE_S: f64 = 0.5;", 1), // v3950 (card t_84fb76f5): a time, not geometry - how long the OS may take to place a window; card comment on t_84fb76f5
    ("ui/native_panel/place.rs", "const TITLE: f32 = 32.0;", 1), // v3950 (card t_84fb76f5): room for the OS title bar on a display; nothing is painted with it
    ("config.rs", "pub const SNAP_CUSTOM_CAP: usize = 32;", 1), // v391 (card t_d0a73f9f): cap on the shared custom snap-preset list — persistence bound (zero geometry), single home read by normalize_snap_presets + pinned in v391_normalize_dedupe_sort_cap; card comment on t_d0a73f9f
    ("arrange.rs", "const TRACK_NAME_MAX: usize = 64;", 1), // v1282 (card t_85e7efc6): stored track-name length cap in characters — persistence bound (zero geometry), single home read by Arrangement::set_track_name; card comment on t_85e7efc6
    ("arrange.rs", "const TRACK_TAG_MAX: usize = 8;", 1), // v1282 (card t_85e7efc6): compact track-label length in characters (text, not points), single home read by Arrangement::track_label; card comment on t_85e7efc6
    ("arrange.rs", "const TRACK_PHRASE_MAX: usize = 24;", 1), // v1294 (card t_1c71cfa5): track-name length inside a status/hover sentence, in characters (text, not points), single home read by Arrangement::track_label; card comment on t_1c71cfa5
    ("sample_edit.rs", "const BEND_SHAPE_STEPS: usize = 512;", 1), // v1095 (card t_e234e528): pitch-bend rate-table resolution — DSP bound (zero geometry), single home read only by render_shaped_bend + pinned in v1095_bend_shape_*; card comment on t_e234e528
    ("vstedit/knobs.rs", "const MAX_LOOSE: usize = 8;", 1), // v2270 (card t_557e2632): more unannounced parameters changing in one mouse press than this is a preset load, not a knob; zero geometry, single home read only by KnobWatch::finish; pinned by v2270_hosted_a_preset_click_is_not_a_knob
    ("tempo.rs", "pub const MAX_SECTIONS: usize = 64;", 1), // v407 (card t_f9fc30c5): cap on tempo-map sections — persistence/lookup bound (zero geometry), single home read by TempoMap edit fns + from_sections; pinned in v407_tempo_edit_ops_and_repair
    ("ui.rs", "const RACK_BADGE_RESERVE: f32 = 52.0;", 1), // v3450: leading names no longer need the centered double reserve; v1032/v1470 pin badge clearance and name fit
    ("ui.rs", "const SNAP_SAVED_BAND_H: f32 = 150.0;", 1), // v393 (card t_d91d2384): max height of the saved-fractions list inside a snap selector POPUP (scroll band keeps the entry row on screen at SNAP_CUSTOM_CAP entries) — popup-internal, single home read by snap_selector_body + snap_popup_h; card comment on t_d91d2384
    ("audio/mod.rs", "pub(crate) const EDO_VOICES: usize = 24;", 1), // v416 (card t_12453b40): NOT geometry - capacity of the per-track EDO voice table (hosted-note rotation bookkeeping), caught by the mechanical const scan; single home read only by EdoRes; pinned by v416_exhaustion_degrades_to_shared_channel_never_drops_a_note
    ("audio/mod.rs", "const EDO_RES_EPS: f32 = 1e-4;", 1), // v416 (card t_12453b40): NOT geometry - two EDO residuals closer than 0.01 cent are one pitch (may share a channel wheel); single home read only by EdoRes::pick_wire; pinned by v416_mono_and_in_tune_chords_stay_on_the_source_channel
    ("synth.rs", "pub const ENV_MAX_MS: f32 = 5000.0;", 1), // v442 (card t_64880107): NOT geometry - upper clamp (ms) of the per-recording sampler envelope times, caught by the mechanical const scan; single home read only by synth::env_params
    ("ui/tri_view.rs", "const FULL: f64 = 3.2;", 1), // v1304 (card t_23daf7c3): NOT geometry - oscillator-mix level mapped to the top of the tri_osc trace bed (peak of any slider setting is below it); read only by tri_view::show, pinned by v1304_mix_trace_matches_the_rendered_oscillators
    ("ui/instrument_output.rs", "const SPECTRA_PER_FRAME: usize = 4;", 1), // v2710 (card t_acf67ba9): NOT geometry - how many synth windows may run their spectrum analysis in one frame; read only by InstrumentOutput::take_turns, pinned by v2710_many_windows_take_turns_to_analyze
    ("intro.rs", "const INTRO_END: f32 = 3.1;", 1), // v1450 (card t_bd76de3b): NOT geometry - art timing: last line arrival (s), frozen from the user's Manim intro (slooper-intro/script.py END)
    ("intro.rs", "const INTRO_HOLD: f32 = 0.6;", 1), // v1450: NOT geometry - art timing: hold on the final frame (script.py HOLD)
    ("intro.rs", "const INTRO_FADE_IN: f32 = 0.4;", 1), // v1450: NOT geometry - art timing: per-line fade-in while moving (script.py FADE_IN)
    ("intro.rs", "const INTRO_STUB: f32 = 2.6;", 1), // v1450: art geometry - spawn stub length in manim scene units (script.py STUB), read only by intro::window_points
    ("intro.rs", "const INTRO_FRAME_UNITS: f32 = 8.0;", 1), // v1450: art geometry - the manim scene frame edge the artwork is authored in (script.py FRAME)
    ("intro.rs", "const INTRO_STROKE: f32 = 0.01;", 1), // v1450: art geometry - Manim Cairo stroke multiplier in scene units
    ("intro.rs", "const INTRO_SAMPLES: usize = 140;", 1), // v1450: render density - samples per flight window (script.py Flight.window)
];

// kit.rs is deliberately outside COLOR_BASE. Freeze the source-art line
// colour explicitly: themes must not recolour the maintainer's animation.
// (v1480: the background follows the theme, pinned by v1480_.)
#[test]
fn v1450_intro_palette_matches_the_supplied_art() {
    assert_eq!(crate::kit::INTRO_LINE.to_array(), [79, 209, 197, 255]);
}


#[test]
fn v176_color_literal_tripwire() {
    // TS-028 criterion 5: a NEW local Color32 literal outside the token
    // homes fails here; frozen sites live in COLOR_BASE with reasons.
    // (v177 ts-022 lowered the floor 150→120: the ts-022/ts-026 filed rows
    // it drains are legitimate — the guard guards roster DESTRUCTION, not
    // a count floor; current roster 148.)
    assert!(COLOR_BASE.len() > 120, "baseline roster was emptied");
    let (new_sites, stale) = diff(COLOR_BASE, true);
    assert!(
        new_sites.is_empty() && stale.is_empty(),
        "design-language drift (v176/ts-028): migrate to kit:: tokens / rack_kind_color / the owning palette home, or add the exact line to COLOR_BASE in src/ui/design_audit.rs WITH a justification comment (card comment on t_2076e182 required).\\nNEW SITES:\\n{}\\nSTALE BASELINE ROWS (delete them):\\n{}",
        new_sites.join("\n"),
        stale.join("\n")
    );
}

#[test]
fn v176_geometry_const_tripwire() {
    // TS-028 criterion 5 (geometry half): a NEW numeric layout const
    // outside the single homes fails here.
    assert!(GEOM_BASE.len() > 100, "baseline roster was emptied");
    let (new_sites, stale) = diff(GEOM_BASE, false);
    assert!(
        new_sites.is_empty() && stale.is_empty(),
        "geometry drift (v176/ts-028): a new local const — reuse a single home (LABEL_COL / lane_note_x / smap_note_rect / NOTE_* / strip/track families) or add the exact line to GEOM_BASE with a justification comment (card comment on t_2076e182 required).\\nNEW SITES:\\n{}\\nSTALE BASELINE ROWS (delete them):\\n{}",
        new_sites.join("\n"),
        stale.join("\n")
    );
}
#[test]
fn v378_computed_alpha_wash_blind_spot_closed() {
    // v378 (card t_9cd01ec2): numeric_args() only sees purely-numeric
    // Color32::from_* sites, so chrome written as
    // `from_white_alpha(if hot { 40 } else { 16 })` bypassed the v176
    // tripwire. Product code may no longer build a white/black alpha wash
    // from a COMPUTED argument: wash tones are named consts (kit / palette
    // home) so v176 rosters them. Data conversions use other constructors.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    walk(&root, &mut files);
    let mut hits = Vec::new();
    for path in files {
        let rel = path.strip_prefix(&root).unwrap().display().to_string().replace('\\', "/");
        if rel == "kit.rs" {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else { continue };
        if text.lines().filter(|l| !l.trim().is_empty()).take(3).any(|l| l.trim() == "#![cfg(test)]") {
            continue;
        }
        let lines: Vec<&str> = text.lines().collect();
        let ex = exclusions(&lines);
        for (i, l) in lines.iter().enumerate() {
            if ex[i] {
                continue;
            }
            let s = strip_line(l);
            for ctor in ["Color32::from_white_alpha(", "Color32::from_black_alpha("] {
                if let Some(at) = s.find(ctor) {
                    let from = s[..at].len();
                    if numeric_args(&s, from).is_none() {
                        hits.push(format!("{rel}:{}: {}", i + 1, s.trim()));
                    }
                }
            }
        }
    }
    assert!(hits.is_empty(), "computed from_white/black_alpha chrome wash outside a named const:\n{}", hits.join("\n"));
    // the skip wash reads its tokens
    let ui = fs::read_to_string(root.join("ui.rs")).unwrap();
    let r = ui.find("fn skip_button(").unwrap();
    let body = &ui[r..r + 700];
    assert!(body.contains("COL_SKIP_WASH_PRESS") && body.contains("COL_SKIP_WASH_HOVER"));
    assert!(!body.contains("from_white_alpha"));
}

/// v432 (card t_84e5c38e): the sidechain RULING (docs/SIDECHAIN.md
/// `## Ruling 2026-12-14`) is law. The mixer is the ONE source-selection
/// surface; the chain-row picker goes; the plugin side keeps amount-only
/// controls and the SC bus feed. This pin keeps the doc honest (reading
/// check, removal list, migration) and proves the data the ruling promises
/// not to touch still exists, so a removal card can never silently drop a
/// saved routing.
#[test]
fn v432_sc_ruling_doc_and_persistence_contract() {
    let doc = include_str!("../../docs/SIDECHAIN.md");
    let at = doc.find("\n## Ruling 2026-12-14").expect("ruling section present") + 1;
    let ruling = &doc[at..];
    let end = ruling[3..].find("\n## ").map_or(ruling.len(), |e| e + 3);
    let ruling = &ruling[..end];
    for needle in [
        "READING CHECK",
        "### Decision",
        "### Removal list",
        "### Migration / back-compat",
        "ONE source-selection system = the MIXER",
        "no silent loss",
        "REMOVE chain-row per-effect `SC` button",
        "KEEP hosted plugin SC bus feed",
    ] {
        assert!(ruling.contains(needle), "ruling lost its `{needle}` line");
    }
    let lines = ruling.lines().filter(|l| l.starts_with("* ")).collect::<Vec<_>>();
    for kind in ["REMOVE", "KEEP", "ADD", "RETARGET"] {
        assert!(lines.iter().any(|l| l[2..].starts_with(kind)), "no {kind} line in the removal list");
    }
    for l in lines.iter().filter(|l| l[2..].starts_with("REMOVE") || l[2..].starts_with("KEEP")) {
        assert!(l.contains('`') || l.contains("src/"), "removal-list line without a file anchor: {l}");
    }
    // The data model the migration promise rests on: nothing is dropped.
    let cfg = include_str!("../config.rs");
    for (needle, why) in [
        ("pub sc_send: Vec<u128>", "track-level listen rows persist"),
        ("pub sc_recv_gain: Vec<ScRecvGain>", "per-pair receive levels persist"),
        ("sc_srcs: Vec<u8>", "per-effect picks persist (ChainSave)"),
    ] {
        assert!(cfg.contains(needle), "persisted field gone ({why}): {needle}");
    }
    // The ONE surviving selection surface still exists in code.
    let ui = crate::ui::ui_src();
    let cd = include_str!("cable_drag.rs");
    for (hay, needle) in [
        (ui, concat!("fn sc_row_", "in(")),
        (ui, concat!("fn sc_slot_", "row(")),
        (ui, concat!("fn sc_track_", "row(")),
        (cd, concat!("fn chooser_", "items(")),
    ] {
        assert!(hay.contains(needle), "surviving SC surface missing: {needle}");
    }
}

#[test]
fn v540_audit_drift_rows_drained() {
    // Card t_a2141b1d: the follow-up rows frozen by the ts-021/022/023/026
    // passes were never taken. They are drained: every colour row either reads a
    // named home (values byte-frozen) or carries a stated exemption reason,
    // and every geometry row says it is the confirmed final home.
    let me = include_str!("design_audit.rs");
    // Needles built by concat! so this pin never matches its own literals.
    for needle in [concat!("drift ", "filed"), concat!("(filed ", "to ts-"), concat!("(filed ", "to v174")] {
        assert_eq!(me.matches(needle).count(), 0, "stale follow-up wording `{needle}` is back in the baseline");
    }
    let src = crate::ui::ui_src();
    let prod = &src[..src.find("\nmod tests").expect("mod tests anchor at col 0")];
    // (a) each drained home keeps its historical literal verbatim ...
    let homes: &[(&str, &str)] = &[
        ("COL_ASSET_WAVE", "Color32::from_rgb(210, 225, 250)"),
        ("COL_AUTO_NODE", "Color32::from_rgb(255, 200, 110)"),
        ("COL_AUTO_NODE_BIG", "Color32::from_rgb(255, 225, 130)"),
        ("COL_BIND_HANDLE", "Color32::from_gray(175)"),
        ("COL_BIND_IDLE_TXT", "Color32::from_gray(160)"),
        ("COL_BIND_LAMP_EDGE", "Color32::from_gray(90)"),
        ("COL_BIND_LAMP_ON", "Color32::from_rgb(230, 70, 70)"),
        ("COL_BIND_LAMP_TXT", "Color32::from_gray(160)"),
        ("COL_BIND_NAME", "Color32::from_gray(195)"),
        ("COL_BIND_PARAM_TXT", "Color32::from_rgb(226, 226, 232)"),
        ("COL_CLIP_AUTO_HOT", "Color32::from_rgb(255, 165, 160)"),
        ("COL_CLIP_AUTO_LINE", "Color32::from_rgb(225, 120, 120)"),
        ("COL_CLIP_EDGE_HOT", "Color32::from_rgb(255, 214, 120)"),
        ("COL_CLIP_NAME_TXT", "Color32::from_gray(220)"),
        ("COL_DOCK_ICON", "Color32::from_gray(220)"),
        ("COL_DOCK_MSG_EDGE", "Color32::from_gray(90)"),
        ("COL_DOCK_MSG_TXT", "Color32::from_gray(210)"),
        ("COL_DROP_IDLE", "Color32::from_gray(75)"),
        ("COL_FADE_WEDGE", "Color32::from_black_alpha(120)"),
        ("COL_LEARN_FILL", "Color32::from_rgb(60, 90, 120)"),
        ("COL_LIVE_TAKE_PEAK", "Color32::from_rgb(255, 150, 150)"),
        ("COL_LIVE_TAKE_TXT", "Color32::from_rgb(255, 210, 210)"),
        ("COL_LOOP_BAND", "Color32::from_rgba_premultiplied(90, 150, 230, 55)"),
        ("COL_PAD_HATCH", "Color32::from_rgba_premultiplied(10, 10, 14, 160)"),
        ("COL_ROLL_BAR_LINE", "Color32::from_gray(120)"),
        ("COL_ROLL_BEAT_LINE", "Color32::from_gray(75)"),
        ("COL_ROLL_BEND_LANE", "Color32::from_gray(16)"),
        ("COL_ROLL_BEND_MID", "Color32::from_gray(70)"),
        ("COL_ROLL_CANVAS", "Color32::from_rgb(22, 22, 26)"),
        ("COL_ROLL_END", "Color32::from_rgb(230, 180, 90)"),
        ("COL_ROLL_KEY_BLACK", "Color32::from_gray(28)"),
        ("COL_ROLL_KEY_HAIR", "Color32::from_gray(10)"),
        ("COL_ROLL_KEY_LBL", "Color32::from_gray(225)"),
        ("COL_ROLL_ROW_LINE", "Color32::from_gray(66)"),
        ("COL_ROLL_ROW_OCT", "Color32::from_gray(95)"),
        ("COL_ROLL_STEP_LINE", "Color32::from_gray(45)"),
        ("COL_SYNTH_PICK", "Color32::from_rgb(120, 190, 255)"),
        ("COL_VALUE_DIM", "Color32::from_gray(140)"),
    ];
    for (name, lit) in homes {
        assert!(
            prod.contains(&format!("const {name}: Color32 = {lit};")),
            "palette home {name} must stay exactly {lit} (values byte-frozen)"
        );
        // ... and is actually READ (a home nobody reads is dead drift).
        let reads = prod.matches(name).count();
        assert!(reads >= 2, "palette home {name} is declared but never read");
        // ... and is rostered, so adding a fork of it needs a decision.
        assert!(
            me.contains(&format!("const {name}: Color32 = {lit};")),
            "palette home {name} missing from COLOR_BASE"
        );
    }
    // (b) the migrated literals no longer appear inline in the roll painter.
    let roll = &prod[prod.find("fn roll_inner(").expect("roll_inner")..];
    let roll = &roll[..roll.find("\nfn ").unwrap_or(roll.len())];
    for forked in ["from_gray(120)", "from_gray(75)", "from_gray(45)", "from_rgb(22, 22, 26)", "from_gray(140)"] {
        assert!(!roll.contains(forked), "roll_inner re-forked literal {forked}");
    }
}
