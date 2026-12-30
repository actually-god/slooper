// v2480 (card t_5201689c): what an export's private plugin copy starts from
// after a curve has moved the live plugin.

#[test]
fn v2480_published_project_ignores_live_tempo_too() {
    let e = Engine::new();
    e.set_sample_rate(48_000);
    let mut arr = Arrangement::new();
    arr.insert(0, 0, Clip::new(0, 0));
    e.set_project(Arc::new(vec![Arc::from([])]), Arc::new(arr), 48_000);
    let curve = crate::automation::Automation {
        target: crate::automation::TARGET_MASTER_TEMPO.into(),
        len_samples: 48_000,
        nodes: vec![crate::automation::Node { t: 0, v: 96.0, c: 0.0 }],
    };
    e.set_auto_assets(Arc::new(vec![Some(Arc::new(curve))]));
    let bpm = || e.offline_render(e.published_offline_project()).host_transport(0).bpm;
    let before = bpm();
    e.set_transport(true);
    test_synth_pump(&e, 512)(&mut Vec::new());
    assert_eq!(e.metro_bpm_now(), 96);
    assert_eq!(bpm(), before, "offline sync copied the live tempo");
}

fn v2480_copy(e: &dyn crate::vsthost::StageEntry) -> f32 {
    super::spawn_entry_as_set(e, 48_000).expect("private copy").params().get(0)
}

#[test]
fn v2480_plugin_copy_starts_from_the_value_set_by_hand() {
    use crate::vsthost::VstKind::*;
    const N: usize = crate::vsthost::VST_BLOCK;
    for kind in [V2, V3, Clap] {
        let e = match kind {
            V2 => v1890_open(V1890::Program),
            Clap => v1890_open(V1890::Clap),
            V3 => v1650_open(V3),
        };
        let block = || e.process(&[0.0; N], &mut [0.0; N]);
        e.set_param(0, 0.75);
        block();
        assert_eq!(v2480_copy(&*e), 0.75, "{kind:?}: nothing but the hand");

        e.set_param_rt(0, 0.25);
        block();
        assert_eq!(e.params().get(0), 0.25, "{kind:?}: the curve moves the live knob");
        assert_eq!(v2480_copy(&*e), 0.75, "{kind:?}: the copy does not follow it");

        // The plugin's window shows the curve's value: not an edit.
        e.params().adopt(0, 0.25);
        assert_eq!(v2480_copy(&*e), 0.75, "{kind:?}: the window's echo");

        e.set_param(0, 0.5);
        e.set_param_rt(0, 0.25);
        assert_eq!(v2480_copy(&*e), 0.5, "{kind:?}: a later move by hand");

        // The curve is deleted: the value on screen is the one to export.
        e.params().keep_params(|_| false);
        assert_eq!(v2480_copy(&*e), 0.25, "{kind:?}: no curve any more");
    }
}
