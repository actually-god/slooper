// v2510 (card t_b3ffa7af): curves on tracks that feed a sidechain or another track.

/// Add one constant curve clip on track `t` from the start of the project.
fn v2510_add_curve(e: &Arc<Engine>, t: usize, target: &str, v: f32) {
    let (mut assets, mut arr) = ((*e.assets()).clone(), (*e.arrangement()).clone());
    let mut autos = (*e.auto_assets()).clone();
    autos.resize(assets.len(), None);
    autos.push(Some(Arc::new(crate::automation::Automation::flat(target, v, 1500))));
    assets.push(Arc::from([]));
    let lane = arr.add_lane(t);
    arr.insert(t, lane, Clip::new(assets.len() as u32 - 1, 0));
    e.set_project(Arc::new(assets), Arc::new(arr), e.proj_len());
    e.set_auto_assets(Arc::new(autos));
}

#[test]
fn v2510_export_key_follows_gain_and_pan_curves_only() {
    use crate::automation::{TARGET_TRACK_GAIN, TARGET_TRACK_MUTE, TARGET_TRACK_PAN, TARGET_TRACK_VOL};
    if !crate::fx::rustc_available() {
        return;
    }
    // (curve on the sender, its level in the mix, its key level)
    let f = std::f32::consts::FRAC_1_SQRT_2;
    for (target, v, mix, key) in [
        (TARGET_TRACK_GAIN, 2.0, 0.5, 0.5),
        (TARGET_TRACK_PAN, 0.0, 0.25 * f, 0.25 * f),
        (TARGET_TRACK_VOL, 0.5, 0.125, 0.25),
        (TARGET_TRACK_MUTE, 1.0, 0.0, 0.25),
    ] {
        let (e, dir) = v95_sc_rig("v2510sc");
        v2510_add_curve(&e, 0, target, v);
        let out = e.render_project().expect("render");
        assert!((out[0] - mix).abs() < 1e-4, "{target}: {} in the mix, expected {mix}", out[0]);
        v48_tap(&out, 500, mix + 1.0 - 0.9 * key);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn v2510_export_curves_on_routed_tracks() {
    use crate::automation::{TARGET_MASTER_VOL, TARGET_TRACK_PAN, TARGET_TRACK_VOL};
    let peak = |set: &dyn Fn(&Arc<Engine>)| {
        let (e, _) = v186_engine();
        e.set_track_route(0, 1 << 1, false);
        set(&e);
        e.render_project().expect("render").iter().fold(0.0f32, |m, x| m.max(x.abs()))
    };
    let plain = peak(&|_| ());
    assert!(plain > 0.05);
    let near = |got: f32, want: f32, what: &str| assert!((got - want).abs() < 1e-4, "{what}: {got}, expected {want}");
    near(peak(&|e| v2510_add_curve(e, 0, TARGET_TRACK_VOL, 1.0)), plain * 2.0, "sender volume, set to 0.5 by hand");
    near(peak(&|e| v2510_add_curve(e, 0, TARGET_TRACK_PAN, 0.0)), plain, "sender pan stays off the route");
    near(peak(&|e| v2510_add_curve(e, 1, TARGET_TRACK_PAN, 0.0)), plain * F1S2, "destination pan");
    near(peak(&|e| v2510_add_curve(e, 1, TARGET_MASTER_VOL, 0.5)), plain * 0.5, "master");
}
