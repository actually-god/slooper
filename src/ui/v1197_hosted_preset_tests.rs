use super::*;
use crate::vsthost::{PresetLocation, StageEntry, VstKind, VstParamDesc, VstParams};
use std::sync::atomic::{AtomicUsize, Ordering};

struct LookalikeEntry {
    spec: (PathBuf, VstKind),
    params: Arc<VstParams>,
    label: &'static str,
    list_reads: AtomicUsize,
}

impl LookalikeEntry {
    fn new(path: &str, kind: VstKind, label: &'static str) -> Arc<Self> {
        Arc::new(Self {
            spec: (path.into(), kind),
            params: VstParams::new(&[]),
            label,
            list_reads: AtomicUsize::new(0),
        })
    }

    fn row(self: &Arc<Self>) -> ChainRow {
        ChainRow::Vst {
            bypass: false,
            sc_srcs: 0,
            path: self.path().display().to_string(),
            kind: self.kind(),
            plugin_id: None,
            name: self.name().into(),
            params: vec![],
            entry: Some(self.clone()),
            state: None,
            open_rx: None,
            program: None,
        }
    }
}

impl StageEntry for LookalikeEntry {
    fn name(&self) -> &str { "Shared display name" }
    fn path(&self) -> &std::path::Path { &self.spec.0 }
    fn spec(&self) -> &(PathBuf, VstKind) { &self.spec }
    fn kind(&self) -> VstKind { self.spec.1 }
    fn as_any(&self) -> &dyn std::any::Any { self }
    fn descs(&self) -> &[VstParamDesc] { &[] }
    fn params(&self) -> &Arc<VstParams> { &self.params }
    fn has_editor(&self) -> bool { false }
    fn set_param(&self, _: usize, _: f32) {}
    fn set_param_rt(&self, _: usize, _: f32) {}
    fn process(&self, _: &[f32], _: &mut [f32]) {}
    fn process_with_midi(&self, _: &[f32], _: &mut [f32], _: &[(usize, [u8; 3])]) {}
    fn all_notes_off(&self) {}
    fn flush(&self) {}
    fn midi_drops(&self) -> u64 { 0 }

    fn programs(&self) -> Vec<String> {
        if self.kind() == VstKind::Clap {
            return Vec::new();
        }
        self.list_reads.fetch_add(1, Ordering::Relaxed);
        vec!["Init".into(), self.label.into()]
    }

    fn supports_preset_load(&self) -> bool { self.kind() == VstKind::Clap }

    fn preset_locations(&self) -> Vec<PresetLocation> {
        self.list_reads.fetch_add(1, Ordering::Relaxed);
        vec![PresetLocation {
            name: self.label.into(),
            load_key: Some(self.label.into()),
            kind: crate::vsthost::PRESET_KIND_PLUGIN,
            location: None,
            factory: true,
        }]
    }
}

#[test]
fn v1197_clap_presets_follow_the_live_entry() {
    let mut app = tests::headless_app("v1197-clap-presets");
    let ctx = egui::Context::default();
    let first = LookalikeEntry::new("one.clap", VstKind::Clap, "First");
    let second = LookalikeEntry::new("two.clap", VstKind::Clap, "Second");
    let replacement = LookalikeEntry::new("two.clap", VstKind::Clap, "Replacement");
    app.fx_rows[0].extend([first.row(), second.row()]);

    for (slot, entry) in [(0, &first), (1, &second), (1, &replacement)] {
        if Arc::ptr_eq(entry, &replacement) {
            app.fx_rows[0][slot] = entry.row();
        }
        app.open_params_window(GuiTarget::Chain(0, slot));
        for _ in 0..2 {
            tests::frame(&mut app, &ctx, vec![]);
            let [preset] = app.params_wins.last().unwrap().preset_locs.as_slice() else {
                panic!("expected one discovered preset for {}", entry.path().display());
            };
            assert_eq!(preset.name, entry.label, "preset for slot {slot}");
            assert_eq!(preset.load_key.as_deref(), Some(entry.label));
            assert_eq!(entry.list_reads.load(Ordering::Relaxed), 1, "repaint fetched presets again");
        }
    }
}

#[test]
fn v1197_factory_programs_follow_the_live_entry() {
    let mut app = tests::headless_app("v1197-factory-programs");
    let ctx = egui::Context::default();
    let first = LookalikeEntry::new("one.vst3", VstKind::V3, "First Program");
    let second = LookalikeEntry::new("two.vst3", VstKind::V3, "Second Program");
    app.fx_rows[0].extend([first.row(), second.row()]);

    for (slot, entry) in [first, second].iter().enumerate() {
        app.open_params_window(GuiTarget::Chain(0, slot));
        for _ in 0..2 {
            tests::frame(&mut app, &ctx, vec![]);
            assert_eq!(app.params_wins.last().unwrap().programs, ["Init", entry.label], "programs for slot {slot}");
            assert_eq!(entry.list_reads.load(Ordering::Relaxed), 1, "repaint fetched programs again");
        }
    }
}
