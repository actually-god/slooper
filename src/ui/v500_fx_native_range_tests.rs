//! v500 (card t_25773839): script-FX automation + value-bind speak the
//! NORMALIZED 0..=1 domain (`automation::target_range`) and denormalise to
//! the declared native range (Hz / dB / ms) at the write seam; MCP
//! `plugin.param.set` keeps native units.
use super::*;

/// space_echo param 2 = 'tone', declared 200..16000 Hz.
fn tone() -> usize {
    2
}

fn echo_app(tag: &str) -> App {
    let mut app = headless_app(tag);
    if app.fx_registry.desc("space_echo").is_none() {
        let dir = app.fx_registry.dir().to_path_buf();
        std::fs::write(dir.join("space_echo.rs"), include_str!("../../effects/space_echo.rs"))
            .unwrap();
        app.rescan_fx();
    }
    app.add_fx_script(0, "space_echo");
    app
}

fn tone_desc(app: &App) -> crate::fx::ParamDesc {
    let d = app.fx_registry.desc("space_echo").expect("space_echo desc").params[tone()].clone();
    assert_eq!((d.min, d.max), (200.0, 16000.0), "fixture drifted: tone range");
    d
}

fn live(app: &App) -> f32 {
    app.fx_live[0][0].as_ref().expect("live space_echo").param(tone())
}

/// AC1: a value-bind knob at mid travel lands at the declared MID (not 0.5 Hz),
/// the ends reach declared min / max, and the row table mirrors it.
#[test]
fn v500_value_bind_knob_lands_in_declared_native_range() {
    let mut app = echo_app("v500vb");
    let d = tone_desc(&app);
    let vb = crate::config::ValueBind {
        target: format!("fx:0:{}", tone()),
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
    let want = d.min + (d.max - d.min) * (64.0 / 127.0);
    assert!((live(&app) - want).abs() < 1.0, "mid knob {} != {want}", live(&app));
    assert!(live(&app) > 1000.0, "must not be the raw 0..1 value: {}", live(&app));
    let ChainRow::Script { params, .. } = &app.fx_rows[0][0] else { panic!("script row") };
    assert_eq!(params[tone()], live(&app), "row table mirrors the live native value");
}

/// AC1b: the Set-value dialog parses percent -> normalized -> native.
#[test]
fn v500_set_value_dialog_percent_lands_at_declared_mid() {
    let mut app = echo_app("v500dlg");
    let d = tone_desc(&app);
    assert!(app.apply_user_value(0, &format!("fx:0:{}", tone()), "50"));
    assert!((live(&app) - (d.min + (d.max - d.min) * 0.5)).abs() < 0.01, "{}", live(&app));
}

/// AC2: the automation-domain write shared with the RT route reaches the
/// declared max at node 1.0 and the min at 0.0; the RT route calls it
/// (UNIQUE-CALL-SITE source pin, needles split via concat!).
#[test]
fn v500_rt_route_denormalises_curve_value() {
    let app = echo_app("v500rt");
    let d = tone_desc(&app);
    let inst = app.fx_live[0][0].clone().unwrap();
    let desc = app.fx_registry.desc("space_echo").unwrap().clone();
    assert_eq!(inst.set_param_norm(&desc, tone(), 1.0), Some(d.max));
    assert_eq!(inst.param(tone()), d.max, "curve node 1.0 reaches declared max");
    assert_eq!(inst.set_param_norm(&desc, tone(), 0.0), Some(d.min));
    assert_eq!(inst.param(tone()), d.min);
    assert_eq!(inst.set_param_norm(&desc, 999, 0.5), None, "undeclared idx writes nothing");
    let src = include_str!("../audio/mod.rs");
    let at = src.find(concat!("fn route_plugin", "_param(")).expect("route fn");
    let body = &src[at..at + 2600];
    let active: String = body
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        active.matches(concat!("inst.set_param_", "norm(desc, idx, v)")).count(),
        1,
        "the RT route must denormalise through the shared seam"
    );
    assert_eq!(
        active.matches(concat!("inst.set_param", "(idx, v)")).count(),
        0,
        "no raw script write left on the route"
    );
}

/// AC3: MCP plugin.param.set stays in NATIVE units (own seam).
#[test]
fn v500_mcp_setter_stays_native() {
    let mut app = echo_app("v500mcp");
    assert!(app.mcp05_fx_set_param(0, 0, tone(), 5000.0));
    assert_eq!(live(&app), 5000.0, "native Hz, no rescale");
}

/// AC4: norm/denorm round-trip + degenerate-range safety.
#[test]
fn v500_param_desc_norm_roundtrip() {
    let mk = |min, max| crate::fx::ParamDesc {
        label: "p".into(),
        min,
        max,
        default: min,
        unit: 0,
        step: 0.0,
        labels: vec![],
        floor: false,
    };
    let d = mk(-24.0, 24.0);
    assert_eq!(d.denorm(0.5), 0.0);
    assert!((d.norm(d.denorm(0.25)) - 0.25).abs() < 1e-6);
    assert_eq!(d.denorm(2.0), 24.0, "clamped");
    assert_eq!(d.denorm(f32::NAN), -24.0);
    let z = mk(3.0, 3.0);
    assert_eq!((z.denorm(0.7), z.norm(3.0)), (3.0, 0.0), "degenerate range collapses");
}
