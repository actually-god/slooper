// v1520 (card t_d929e7b0): previewing a hosted-plugin track stages a voice
// for the live instance and never opens a second copy of the plugin.

/// A hosted instrument that cannot be reopened (no file behind it), so a
/// preview that still spawned a private copy would stage nothing.
struct V1520Entry(Arc<crate::vsthost::VstParams>, std::sync::Mutex<Vec<[u8; 3]>>);

impl crate::vsthost::StageEntry for V1520Entry {
    fn name(&self) -> &str {
        "v1520"
    }
    fn path(&self) -> &std::path::Path {
        std::path::Path::new("/nonexistent/v1520.so")
    }
    fn spec(&self) -> &(std::path::PathBuf, crate::vsthost::VstKind) {
        static S: std::sync::OnceLock<(std::path::PathBuf, crate::vsthost::VstKind)> =
            std::sync::OnceLock::new();
        S.get_or_init(|| ("/nonexistent/v1520.so".into(), crate::vsthost::VstKind::V2))
    }
    fn kind(&self) -> crate::vsthost::VstKind {
        crate::vsthost::VstKind::V2
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn descs(&self) -> &[crate::vsthost::VstParamDesc] {
        &[]
    }
    fn params(&self) -> &Arc<crate::vsthost::VstParams> {
        &self.0
    }
    fn has_editor(&self) -> bool {
        false
    }
    fn set_param(&self, _: usize, _: f32) {}
    fn set_param_rt(&self, _: usize, _: f32) {}
    fn process(&self, _: &[f32], _: &mut [f32]) {}
    fn process_with_midi(&self, _: &[f32], _: &mut [f32], events: &[(usize, [u8; 3])]) {
        self.1.lock().unwrap().extend(events.iter().map(|e| e.1));
    }
    fn all_notes_off(&self) {}
    fn flush(&self) {}
    fn midi_drops(&self) -> u64 {
        0
    }
}

#[test]
fn v1520_hosted_preview_stages_the_live_instance() {
    let mut app = headless_app("v1520-hosted");
    app.sample_rate = 48_000;
    for t in [0, 1] {
        let e = Arc::new(V1520Entry(crate::vsthost::VstParams::new(&[]), Default::default()));
        app.track_synth_inst[t] = Some(Arc::new(crate::audio::SynthHandle::Vst(e)));
    }
    app.roll_key_hold_on(60, vec![0, 1]);
    let voices = app.backend.engine.audition_snapshot();
    assert_eq!(
        voices.iter().map(|v| v.track).collect::<Vec<_>>(),
        [0, 1],
        "one voice per routed track: {}",
        app.status
    );
    assert!(voices.iter().all(|v| v.inst.is_none()), "live instance, no private copy");
    app.roll_key_release();
    assert!(!app.backend.engine.audition_active());
}

#[test]
fn v1520_script_preview_keeps_its_private_copy() {
    let mut app = headless_app("v1520-script");
    app.sample_rate = 48_000;
    app.roll_key_hold_on(60, vec![0]);
    let voices = app.backend.engine.audition_snapshot();
    assert_eq!(voices.len(), 1, "{}", app.status);
    assert!(
        matches!(voices[0].inst.as_deref(), Some(crate::audio::SynthHandle::Script(_))),
        "script synths render through a copy"
    );
}
