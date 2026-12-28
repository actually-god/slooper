use super::*;

#[test]
fn v1182_output_ports_restore_order_masks_and_fallback() {
    let empty = tests::headless_app("v1182_output_ports");
    assert!(empty.sel_out.is_empty());
    assert!(empty.applied_ports.is_none());
    drop(empty);

    let names = vec!["right".to_string(), "left".into(), "right".into(), "both".into()];
    Config {
        ports_in: vec!["capture".into()],
        ports_out: names.clone(),
        ports_out_lr: vec![2, 1, 1],
        ..Config::load()
    }
    .save()
    .expect("write sandboxed saved port selection");

    let app = App::new(Backend::start());
    assert_eq!(app.sel_out, HashMap::from([("right".into(), 1), ("left".into(), 1), ("both".into(), 3)]));

    // The settings map may collapse a duplicate, but the ordered reconnect
    // list must still round-trip every name/mask pair at its original index.
    let snapshot = app.config_snapshot();
    assert_eq!(snapshot.ports_in, ["capture"]);
    assert_eq!(snapshot.ports_out, names);
    assert_eq!(snapshot.ports_out_lr, [2, 1, 1, 3]);
}
