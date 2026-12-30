// v2480 (card t_5201689c): what an export's private plugin copy starts from
// after a curve has moved the live plugin.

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
