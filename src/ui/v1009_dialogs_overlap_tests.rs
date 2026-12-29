// v1009 (card t_cb8526e8, UI sweep dialogs-misc-overlap): pairwise overlap
// sweep over the nine small dialogs / popups at the three card sizes —
// default 1440x853, 853 px fold, minimum 560x380.
//
// RESULT (2026-12-16 sweep, evidence in the card comment): ZERO overlapping
// painted-glyph pairs among any float's OWN content at any size, and ZERO
// own-content glyphs clipped outside their own clip. This is the card's
// "none found" branch: this pin IS the checked-pair coverage, and it asserts
// the disjointness contract so a future layout regrowth on these surfaces
// turns it red.
//
// OWNERSHIP (diff method — the clip/rect ownership of an earlier draft proved
// unsound: a float's title and body do not share a clip equal to its window
// rect, and main-GUI galleys beneath a float are correct z-order, not defects):
// a galley is the float's OWN content iff it paints when the float is open and
// does NOT paint in the same isolated app with the float's trigger removed
// (matched by text + rect within 0.5 px). Host windows a seed must open (the
// rack for the window menu, the drum machine for the drums notice) are open in
// BOTH frames, so they drop out of the diff by construction.
//
// Measurement law (v598): painted GLYPH MESHES (mesh_bounds), never galley.rect.
//
// Scope note (evidence only, not asserted here): the palette's background
// "settings · ports · settings" label is a SETTINGS-panel galley that sits
// under the palette scroll clip at 853 and the fold; it belongs to the SETTINGS
// surface (card t_0fcaecd0 / v598, zero overlaps there) and is not a
// small-dialog defect.

type V1009Galley = (String, egui::Rect, egui::Rect);

fn v1009_meshes(app: &mut App, ctx: &egui::Context, screen: egui::Vec2) -> Vec<V1009Galley> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
        time: Some(test_time()),
        ..Default::default()
    };
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    // v1033-class freeze (card t_c3b4c283, mirrors v1033_shapes / 278e40bd): the
    // topbar status strip is WALL-CLOCK dependent (STATUS_TTL_S = 12 s: fresh text
    // -> idle summary) and its status_seen reset seam re-freshens status_at on the
    // first frame after a status change. On a slow runner the baseline and open
    // frames of the own-content diff straddle that state and the strip text leaks
    // in (CI: "starting…"/"null audio…" <> the newsub dialog title). Freeze it
    // aged-out for every frame so the diff can never see a status straddle.
    app.status_seen = app.status.clone();
    app.status_at = std::time::Instant::now() - std::time::Duration::from_secs(1200);
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let v: Vec<V1009Galley> = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                let mb = t.galley.mesh_bounds;
                if mb.is_negative() || (mb.max.x - mb.min.x) < 0.5 {
                    return None;
                }
                let r = egui::Rect::from_min_max(t.pos + mb.min.to_vec2(), t.pos + mb.max.to_vec2());
                Some((t.galley.text().trim().to_string(), r, cs.clip_rect))
            }
            _ => None,
        })
        .collect();
    let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    drop(prims);
    out.textures_delta.clear();
    v
}

fn v1009_settle(app: &mut App, ctx: &egui::Context, sz: egui::Vec2) -> Vec<V1009Galley> {
    let mut t = v1009_meshes(app, ctx, sz);
    for _ in 0..3 {
        t = v1009_meshes(app, ctx, sz);
    }
    t
}

/// Isolate the float: close every sibling so only the surface under test
/// paints (cross-window show-through is the shipped family t_04f29349).
/// Also closes whatever dialog an earlier case left open.
fn v1009_isolate(app: &mut App) {
    v1009_close_dialogs(app);
    app.show_rack = false;
    app.show_binds = false;
    app.show_midi = false;
    app.show_mixer = false;
    app.show_settings = false;
    app.show_drums = false;
}

/// Close every dialog / popup the seeds of the v1009, v1036, v1037, v1038 and
/// v1040 tests open.
fn v1009_close_dialogs(app: &mut App) {
    app.rack_rename = None;
    app.rack_newsub = None;
    app.value_dialog = None;
    app.value_dialog_focus = false;
    app.value_menu = None;
    app.value_menu_armed = false;
    app.knob_learn = None;
    app.palette = None;
    app.palette_armed = false;
    app.win_menu = None;
    app.win_menu_armed = false;
    app.set_igraph_open(false);
    app.drum_commit_note = None;
    app.show_export = false;
    app.show_save_prompt = false;
    app.show_load = false;
    app.show_tpl = false;
    app.show_load_opts = false;
}

/// Settle the ASYNCHRONOUS boot notice before diffing (v251/v1006 flake
/// class, card t_872a6396): under `SLOOPER_NULL_AUDIO` the audio manager
/// thread sends ONE `Evt::Unavailable("null audio ...")` and exits; the
/// construction drain can miss it under CI load, so it lands in `status`
/// during a later frame of ONE side of the diff and its status-bar
/// glyph then counts as the float's "own" content (PR #776 CI: it overlapped
/// "New sub-folder" at 1440x853). Drain until observed (bounded 10 s) so both
/// sides paint the same, final status line.
fn v1009_settle_boot_notice(app: &mut App) {
    let t0 = std::time::Instant::now();
    loop {
        app.drain_events();
        if app.status.contains("null audio") {
            return;
        }
        assert!(
            t0.elapsed() < std::time::Duration::from_secs(10),
            "boot `Unavailable` event never arrived: {:?}",
            app.status
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// One app for a whole sweep, boot notice settled. Dialogs paint the app's
/// folder, so `tag` is long enough to wrap that line where paths are long.
fn v1009_app(tag: &str) -> App {
    let mut app = headless_app(tag);
    v1009_settle_boot_notice(&mut app);
    app
}

/// The float's own galleys: open frame minus baseline frame. Each side starts
/// with every window closed, in a new context.
fn v1009_own(
    app: &mut App,
    sz: egui::Vec2,
    seed: &dyn Fn(&mut App),
    base: &dyn Fn(&mut App),
) -> Vec<V1009Galley> {
    let mut paint = |setup: &dyn Fn(&mut App)| {
        v1009_isolate(app);
        let ctx = fresh_ctx(app);
        setup(app);
        v1009_settle(app, &ctx, sz)
    };
    let base_t = paint(base);
    let t = paint(seed);
    t.into_iter()
        .filter(|(s, r, _)| {
            !base_t
                .iter()
                .any(|(bs, br, _)| bs == s && (br.min - r.min).length() < 0.5 && (br.max - r.max).length() < 0.5)
        })
        .collect()
}

/// Count intersecting painted-glyph pairs among `own` (shrunk 0.5 px, the
/// v598 tolerance). Factored out so the detector itself is sabotage-proven.
fn v1009_pairs(own: &[V1009Galley]) -> usize {
    let mut pairs = 0;
    for i in 0..own.len() {
        for j in (i + 1)..own.len() {
            if own[i].1.shrink(0.5).intersects(own[j].1.shrink(0.5)) {
                pairs += 1;
            }
        }
    }
    pairs
}

/// Detector sabotage proof: the pair counter must see an injected overlap and
/// must NOT see a disjoint pair. Without this the zero-pair pin could pass
/// vacuously (a detector that never fires is green on everything).
#[test]
fn v1009_pair_detector_fires_on_real_overlap() {
    let a = (
        "A".to_string(),
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(50.0, 10.0)),
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(100.0, 100.0)),
    );
    let b_overlap = (
        "B".to_string(),
        egui::Rect::from_min_max(egui::pos2(40.0, 2.0), egui::pos2(90.0, 12.0)),
        a.2,
    );
    let c_disjoint = (
        "C".to_string(),
        egui::Rect::from_min_max(egui::pos2(0.0, 40.0), egui::pos2(50.0, 50.0)),
        a.2,
    );
    assert_eq!(v1009_pairs(&[a.clone(), b_overlap.clone()]), 1, "overlap must be seen");
    assert_eq!(v1009_pairs(&[a.clone(), c_disjoint.clone()]), 0, "disjoint must not be flagged");
    assert_eq!(v1009_pairs(&[a, b_overlap, c_disjoint]), 1, "exactly the one real pair");
}

/// Survey one float: (own galleys, overlap pairs, own glyphs clipped outside
/// their own clip). Findings are printed as evidence and returned for asserts.
fn v1009_survey(
    app: &mut App,
    label: &str,
    sz: egui::Vec2,
    seed: &dyn Fn(&mut App),
    base: &dyn Fn(&mut App),
) -> (usize, usize, usize) {
    let own = v1009_own(app, sz, seed, base);
    let pairs = v1009_pairs(&own);
    for i in 0..own.len() {
        for j in (i + 1)..own.len() {
            let (sa, ra, _) = &own[i];
            let (sb, rb, _) = &own[j];
            if ra.shrink(0.5).intersects(rb.shrink(0.5)) {
                eprintln!("v1009 OVERLAP {label} {sz:?}: {sa:?} {ra:?} <> {sb:?} {rb:?}");
            }
        }
    }
    // Clipping is judged on the float's OWN clip only: the largest-area clip
    // among its galleys (floats clip their body to their own rect). A galley
    // whose clip is a background panel's scroll area is not the float's
    // content — it is reported as evidence, not asserted.
    let own_clip = own
        .iter()
        .map(|(_, _, c)| *c)
        .max_by(|a, b| (a.width() * a.height()).partial_cmp(&(b.width() * b.height())).unwrap());
    let mut clipped = 0;
    for (s, r, c) in &own {
        if Some(*c) != own_clip {
            if !c.contains_rect(*r) {
                eprintln!("v1009 BG-CLIP (evidence) {label} {sz:?}: {s:?} glyph {r:?} clip {c:?}");
            }
            continue;
        }
        if !c.contains_rect(*r) {
            clipped += 1;
            eprintln!("v1009 CLIPPED {label} {sz:?}: {s:?} glyph {r:?} outside clip {c:?}");
        }
    }
    (own.len(), pairs, clipped)
}

fn v1009_screens() -> [(&'static str, egui::Vec2); 3] {
    [
        ("default", egui::vec2(1440.0, 853.0)),
        ("fold853", egui::vec2(853.0, 600.0)),
        ("min", egui::vec2(560.0, 380.0)),
    ]
}

fn v1009_rack_seed(label: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir()
        .join(format!("sp-uity-v1009-{label}"))
        .join("samples");
    std::fs::create_dir_all(&dir).unwrap();
    v28_wav(&dir, "kick.wav");
    dir
}

/// v1009 ACCEPTANCE PIN (card t_cb8526e8, "none found" branch): the pairwise
/// overlap sweep over the nine small dialogs / popups at the three card sizes.
/// Asserts (a) ownership is alive — every surface owns a floor of galleys, so
/// a silently empty diff can never pass vacuously — and (b) ZERO own-content
/// painted-glyph pairs overlap and ZERO own-content glyphs clip.
#[test]
fn v1009_dialogs_overlap_sweep_clean() {
    let none = |_: &mut App| {};
    let mut app = v1009_app("v1009-dialogs");
    for (sl, sz) in v1009_screens() {
        let dir = v1009_rack_seed("rename");
        let path = dir.join("kick.wav").to_string_lossy().into_owned();
        // (label, owned floor, seed, baseline)
        type Seed<'a> = &'a dyn Fn(&mut App);
        let rename_seed = move |app: &mut App| {
            app.rack_rename = Some((path.clone(), "kick2".to_string(), false));
        };
        let newsub_seed = |app: &mut App| {
            app.rack_newsub = Some((0, "new-folder".to_string()));
        };
        let setvalue_seed = |app: &mut App| {
            app.value_dialog = Some((0, "track.vol".to_string(), "50".to_string()));
            app.value_dialog_focus = true;
        };
        let valuemenu_seed = |app: &mut App| {
            app.value_menu = Some((0, "track.vol".to_string(), 100.0, egui::pos2(300.0, 120.0)));
            app.value_menu_armed = true;
        };
        let learn_seed = |app: &mut App| {
            app.arm_knob_learn(0);
        };
        let palette_seed = |app: &mut App| {
            app.palette = Some((String::new(), 0));
            app.palette_armed = true;
        };
        let winmenu_seed = |app: &mut App| {
            app.show_rack = true;
            app.win_menu = Some((0, [300.0, 120.0]));
            app.win_menu_armed = true;
        };
        let winmenu_base = |app: &mut App| {
            app.show_rack = true;
        };
        let igraph_seed = |app: &mut App| {
            app.set_igraph_open(true);
        };
        let drums_seed = |app: &mut App| {
            app.show_drums = true;
            app.drum_commit_note = Some("kick · step 3".to_string());
        };
        let drums_base = |app: &mut App| {
            app.show_drums = true;
        };
        let cases: [(&str, usize, Seed, Seed); 9] = [
            ("rename", 3, &rename_seed, &none),
            ("newsub", 3, &newsub_seed, &none),
            ("setvalue", 3, &setvalue_seed, &none),
            ("valuemenu", 3, &valuemenu_seed, &none),
            ("learn", 5, &learn_seed, &none),
            ("palette", 12, &palette_seed, &none), // v1036: list clips to the room under it at 380 px, fewer rows paint; 12 is far above a vacuous diff
            ("winmenu", 7, &winmenu_seed, &winmenu_base),
            // igraph floor 4 (card t_3b5f5961): platform-split content. Linux
            // renders GraphMode::Live (5 own galleys: title, Refresh, MIDI
            // wires, all slots, "reading the audio server…"); the Windows CI
            // runner renders the WASAPI degraded view (igraph_os_windows =
            // cfg!(windows) + resolve_backend -> Wasapi): 4 own galleys (title,
            // NO_GRAPH_COPY, empty-state label + note; app.igraph is None under
            // headless NULL audio so the devices section never paints).
            // Pre-b4177b63 the TTL-straddling status strip leaked +1 galley
            // into every own set and masked the split; the freeze removed it.
            // The floor stays a vacuous-diff guard (a dead seed paints 0-2).
            ("igraph", 4, &igraph_seed, &none),
            ("drums", 3, &drums_seed, &drums_base),
        ];
        for (label, floor, seed, base) in cases {
            let (n, pairs, clipped) = v1009_survey(&mut app, label, sz, seed, base);
            assert!(
                n >= floor,
                "{label} @{sl}: ownership floor {floor}, got {n} (vacuous diff?)"
            );
            assert_eq!(pairs, 0, "{label} @{sl}: overlapping own-content glyphs");
            assert_eq!(clipped, 0, "{label} @{sl}: own-content glyph clipped outside its clip");
        }
    }
}
