//! v507 (card t_982a0aa1): script-SYNTH automation + value-bind speak the
//! NORMALIZED 0..=1 domain (`automation::target_range`) and denormalise to
//! the declared native range at the write seam (twin of v500 for FX); MCP
//! `plugin.param.set` keeps native units.
use super::*;

/// additive param 7 = 'formant Hz', declared 0..5000.
fn formant() -> usize {
    7
}

fn synth_app(tag: &str) -> App {
    let mut app = headless_app(tag);
    app.set_track_synth_stem(0, "additive");
    app
}

fn inst(app: &App) -> std::sync::Arc<crate::synth::Instance> {
    match app.track_synth_inst[0].as_ref().map(|h| h.as_ref()) {
        Some(SynthHandle::Script(i)) => i.clone(),
        _ => panic!("additive script instance not bound: {}", app.status),
    }
}

fn live(app: &App) -> f32 {
    inst(app).values()[formant()]
}

fn pd(app: &App) -> crate::synth::SynthParamDesc {
    let d = app.synth_registry.desc("additive").expect("additive desc").params[formant()].clone();
    assert_eq!((d.min, d.max), (0.0, 5000.0), "fixture drifted: formant Hz range");
    d
}

/// AC1: a value-bind knob lands at the declared range ends and mid, and
/// the persisted table mirrors the live native value.
#[test]
fn v507_value_bind_knob_lands_in_declared_native_range() {
    let mut app = synth_app("v507vb");
    let d = pd(&app);
    let vb = crate::config::ValueBind {
        target: format!("synth:{}", formant()),
        track: 0,
        bind: crate::midi::MidiBind { ty: 1, ch: 0, d1: 21 },
        kind: 0,
        lo: 0,
        hi: 127,
    };
    app.value_binds.push(vb.clone());
    app.apply_value_binds(&vb.bind, Some(127));
    assert_eq!(live(&app), d.max, "knob top = declared max");
    app.apply_value_binds(&vb.bind, Some(0));
    assert_eq!(live(&app), d.min, "knob bottom = declared min");
    app.apply_value_binds(&vb.bind, Some(64));
    let want = d.max * (64.0 / 127.0);
    assert!((live(&app) - want).abs() < 1.0, "mid knob {} != {want}", live(&app));
    assert!(live(&app) > 1000.0, "must not be the raw 0..1 value: {}", live(&app));
    assert_eq!(app.track_synth_params[0][formant()], live(&app), "persist table mirrors live");
}

/// AC1b: the Set-value dialog parses percent -> normalized -> native.
#[test]
fn v507_set_value_dialog_percent_lands_at_declared_mid() {
    let mut app = synth_app("v507dlg");
    assert!(app.apply_user_value(0, &format!("synth:{}", formant()), "50"));
    assert!((live(&app) - 2500.0).abs() < 0.01, "{}", live(&app));
}

/// AC2: the automation-domain write shared with the RT route reaches the
/// declared max at node 1.0 / min at 0.0; the RT route calls it (UNIQUE-CALL
/// source pin, needles split via concat!, comment lines skipped).
#[test]
fn v507_rt_route_denormalises_curve_value() {
    let app = synth_app("v507rt");
    let d = pd(&app);
    let i = inst(&app);
    assert_eq!(i.set_param_norm(formant(), 1.0), Some(d.max));
    assert_eq!(i.values()[formant()], d.max, "curve node 1.0 reaches declared max");
    assert_eq!(i.set_param_norm(formant(), 0.0), Some(d.min));
    assert_eq!(i.values()[formant()], d.min);
    assert_eq!(i.set_param_norm(999, 0.5), None, "undeclared idx writes nothing");
    // spawn_fresh (offline bounce copy) keeps the declared range.
    let f = i.spawn_fresh().expect("fresh");
    assert_eq!(f.set_param_norm(formant(), 1.0), Some(d.max), "fresh copy keeps range");
    let src = include_str!("../audio/mod.rs");
    let at = src.find(concat!("fn route_plugin", "_param(")).expect("route fn");
    let body = &src[at..at + 2600];
    let active: String = body
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        active.matches(concat!("i.set_param_", "norm(idx, v)")).count(),
        1,
        "the RT synth route must denormalise through the shared seam"
    );
    assert_eq!(
        active.matches(concat!("i.set_param", "(idx, v)")).count(),
        0,
        "no raw script write left on the synth route"
    );
}

/// AC3: MCP plugin.param.set stays in NATIVE units (own seam).
#[test]
fn v507_mcp_setter_stays_native() {
    let mut app = synth_app("v507mcp");
    assert!(app.mcp05_synth_set_param(0, formant(), 1234.0));
    assert_eq!(live(&app), 1234.0, "native Hz, no rescale");
    assert_eq!(app.track_synth_params[0][formant()], 1234.0);
    assert!(!app.mcp05_synth_set_param(0, 999, 1.0), "undeclared idx refused");
}

/// AC4: read seam - the faux-strip / menu 'current' is the normalized position.
#[test]
fn v507_read_seam_is_normalized() {
    let mut app = synth_app("v507rd");
    assert!(app.mcp05_synth_set_param(0, formant(), 2500.0));
    let f = target_preview_frac(&app, 0, &format!("synth:{}", formant()));
    assert!((f - 0.5).abs() < 1e-4, "preview frac {f}");
    let i = inst(&app);
    assert_eq!(i.norm_of(formant(), 5000.0), Some(1.0));
    assert_eq!(i.norm_of(999, 1.0), None);
}
