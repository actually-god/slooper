//! v2420: one preset edit, two immutable revisions. Plugin calls, byte
//! copies and comparisons run on the instance's control thread. History
//! retains only handles, never the instance or a slot number here.
use super::*;
use crate::claphost::ClapStageEntry;
use std::sync::{OnceLock, Weak};

#[derive(Clone, Debug)]
struct Patch {
    spec: (PathBuf, VstKind),
    id: Option<String>,
    program: Option<i32>,
    bytes: Option<Arc<Vec<u8>>>,
    values: Vec<f32>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Revision(Arc<OnceLock<Patch>>);

impl PartialEq for Revision {
    fn eq(&self, other: &Self) -> bool { Arc::ptr_eq(&self.0, &other.0) }
}

impl Revision {
    // An undone chain removal reopens the same plugin on a new instance.
    // A different plugin in that slot must never see these bytes.
    pub(crate) fn matches(&self, e: &dyn StageEntry) -> bool {
        self.0.get().is_some_and(|p| &p.spec == e.spec() && p.id.as_deref() == e.plugin_id())
    }
}

#[derive(Default)]
pub(crate) struct Journal {
    entry: OnceLock<Weak<dyn StageEntry>>,
    // Only the owner takes this lock. No lock spans a plugin call.
    baseline: Mutex<Option<Patch>>,
    busy: AtomicBool,
    ready: AtomicBool,
    reply: Mutex<Option<Reply>>,
}

pub(crate) struct Reply {
    pub(crate) pick: Option<Revision>,
    pub(crate) result: Result<(), String>,
}

pub(crate) enum Pick {
    Program(usize),
    Location(PresetLocation),
    File(PathBuf),
    Report,
}

impl Journal {
    pub(crate) fn bind(&self, entry: Arc<dyn StageEntry>) {
        let _ = self.entry.set(Arc::downgrade(&entry));
    }

    pub(crate) fn seed(&self, e: &dyn StageEntry, bytes: Option<Vec<u8>>) {
        self.remember(Patch {
            spec: e.spec().clone(), id: e.plugin_id().map(str::to_owned), program: None,
            values: e.params().values(), bytes: bytes.map(Arc::new),
        });
    }

    fn remember(&self, patch: Patch) {
        *self.baseline.lock().unwrap() = Some(patch);
    }

    fn owner(&self) -> Option<Arc<dyn StageEntry>> {
        self.entry.get()?.upgrade().filter(|e| !e.is_dead())
    }

    /// On the control thread at editor open, before any pointer input.
    pub(crate) fn editor_open(&self) {
        if let Some(e) = self.owner() {
            if let Ok(p) = crate::ffiguard::guarded(|| capture(&*e, true)) {
                self.remember(p);
            }
        }
    }

    /// Only on a completed native editor gesture, not on idle pump ticks.
    /// An announced knob stays on the parameter path. A changed program,
    /// wholesale write or otherwise invisible chunk edit gets one revision.
    pub(crate) fn editor_change(&self, before: &[f32], knobs: usize, announced: bool) -> Option<(Revision, Revision)> {
        let e = self.owner()?;
        if self.busy() { return None; }
        let mut old = self.baseline.lock().unwrap().clone()?;
        let new = crate::ffiguard::guarded(|| capture(&*e, true)).ok()?;
        old.values.clone_from_slice(before);
        self.remember(new.clone());
        let program = old.program != new.program;
        if !program && announced { return None; }
        let changed = old.bytes != new.bytes;
        if !program && !changed && (knobs < 2 || old.values == new.values) { return None; }
        if let Some(clap) = e.as_any().downcast_ref::<ClapStageEntry>() {
            clap.preset_reported();
        }
        publish(&*e, &new);
        let ready = |p| Revision(Arc::new(OnceLock::from(p)));
        Some((ready(old), ready(new)))
    }

    pub(crate) fn busy(&self) -> bool { self.busy.load(Ordering::Acquire) }
    pub(crate) fn ready(&self) -> bool { self.ready.load(Ordering::Acquire) }

    pub(crate) fn take_reply(&self) -> Option<Reply> {
        if !self.ready.swap(false, Ordering::AcqRel) { return None; }
        self.reply.lock().unwrap().take()
    }

    fn run(&self, pick: Option<Revision>, job: impl FnOnce(&dyn StageEntry) -> Result<(), String> + Send + 'static) -> bool {
        let Some(e) = self.owner() else { return false };
        if self.busy.swap(true, Ordering::AcqRel) { return false; }
        let kind = e.kind();
        let work = move || {
            let journal = &e.params().presets;
            let result = crate::ffiguard::guarded(|| {
                if e.is_dead() { return Err("the plugin has crashed".into()); }
                job(&*e)
            }).and_then(|r| r);
            *journal.reply.lock().unwrap() = Some(Reply { pick, result });
            journal.ready.store(true, Ordering::Release);
            journal.busy.store(false, Ordering::Release);
            crate::wake::ping();
        };
        if kind == VstKind::Clap { crate::claphost::clap_post(work); } else { post(work); }
        true
    }

    pub(crate) fn pick(&self, pick: Pick) -> Option<(Revision, Revision)> {
        let pair = (Revision::default(), Revision::default());
        let (before, after) = pair.clone();
        self.run(Some(before.clone()), move |e| {
            let journal = &e.params().presets;
            let old = if matches!(pick, Pick::Report) {
                let mut old = journal.baseline.lock().unwrap().clone().ok_or("no earlier plugin state")?;
                old.values = e.params().values();
                old
            } else {
                capture(e, true)
            };
            match pick {
                Pick::Program(i) => {
                    let rt = e.as_any().downcast_ref::<RtStageEntry>().ok_or("no program selector")?;
                    rt.choose(i)?;
                }
                Pick::Location(l) => e.load_preset_location(l.kind, l.location.as_deref(), l.load_key.as_deref())?,
                Pick::File(p) => e.load_preset_file(&p)?,
                Pick::Report => {}
            }
            let new = capture(e, false);
            publish(e, &new);
            journal.remember(new.clone());
            let _ = before.0.set(old);
            let _ = after.0.set(new);
            Ok(())
        }).then_some(pair)
    }

    pub(crate) fn restore(&self, revision: &Revision) -> bool {
        let rev = revision.clone();
        self.run(None, move |e| {
            let p = rev.0.get().ok_or("preset unavailable")?;
            if let Some(rt) = e.as_any().downcast_ref::<RtStageEntry>() {
                rt.restore_patch(p)?;
            } else if let Some(clap) = e.as_any().downcast_ref::<ClapStageEntry>() {
                if p.bytes.as_ref().is_some_and(|b| !clap.restore_preset(b)) {
                    return Err("the plugin refused its state".into());
                }
                clap.preset_reported(); // ignore a synchronous echo
            }
            // A chunk can omit knobs and an unsent tweak may never have
            // reached it. Never rewrite an unchanged selector (v1890).
            let live = capture(e, false);
            publish(e, &live);
            for (k, (&want, &got)) in p.values.iter().zip(&live.values).enumerate() {
                if e.descs()[k].writable && (want - got).abs() > f32::EPSILON {
                    e.set_param(k, want);
                }
            }
            e.params().presets.remember(p.clone());
            Ok(())
        })
    }
}

fn capture(e: &dyn StageEntry, pending: bool) -> Patch {
    let cells = e.params();
    let edits = pending.then(|| cells.unsent());
    let (program, bytes, mut values) = if let Some(h) = e.vst2_handle() {
        let program = (h.program_count() > 0).then(|| h.dispatch(3, 0, 0, std::ptr::null_mut(), 0.) as i32);
        (program, h.chunk(), (0..cells.len()).map(|k| h.get_param(k as i32)).collect())
    } else if let Some(clap) = e.as_any().downcast_ref::<ClapStageEntry>() {
        let (values, bytes) = clap.preset_state();
        (None, bytes, values)
    } else {
        let rt = e.as_any().downcast_ref::<RtStageEntry>();
        let ctl = rt.and_then(|rt| rt.preset_ctl.as_ref());
        let bytes = ctl.and_then(|c| c.save_state().ok());
        let values = cells.values();
        let program = rt.and_then(|rt| {
            let k = rt.program_param?;
            Some(norm_to_program(values[k] as f64, rt.programs.len()))
        });
        (program, bytes, values)
    };
    for (k, v) in values.iter_mut().enumerate() {
        if let Some(edit) = edits.as_ref().and_then(|edits| edits[k]) { *v = edit; }
        if !v.is_finite() { *v = cells.get(k); }
    }
    Patch { spec: e.spec().clone(), id: e.plugin_id().map(str::to_owned), program, bytes: bytes.map(Arc::new), values }
}

fn publish(e: &dyn StageEntry, p: &Patch) {
    if let Some(rt) = e.as_any().downcast_ref::<RtStageEntry>() {
        if let Some(i) = p.program { rt.program.store(i, Ordering::Relaxed); }
        if rt.kind() == VstKind::V3 {
            rt.set_chunk(p.bytes.as_deref().cloned());
            return; // program cell must still travel to the processor
        }
    }
    for (k, &v) in p.values.iter().enumerate() {
        e.params().adopt(k, v);
        e.params().keep(k);
    }
}

impl RtStageEntry {
    // Already on vst2-gui; never call the blocking VST2 select_program here.
    fn choose(&self, i: usize) -> Result<(), String> {
        if let Some(h) = self.vst2 {
            if i < h.program_count() && h.dispatch(2, 0, i as isize, std::ptr::null_mut(), 0.) >= 0 {
                return Ok(());
            }
        } else if let Some(k) = self.program_param {
            if self.select_program(i) {
                // The mirror delivers to the next process block. The live
                // controller must also see the pick BEFORE getState, even
                // on a muted slot with no audio callback.
                if let Some(ctl) = &self.preset_ctl {
                    ctl.show_program(self.descs[k].id, self.params.get(k) as f64);
                }
                return Ok(());
            }
        }
        Err("program refused by the plugin".into())
    }

    fn restore_patch(&self, p: &Patch) -> Result<(), String> {
        if let Some(i) = p.program.and_then(|i| usize::try_from(i).ok()) {
            self.choose(i)?;
        }
        if let Some(bytes) = p.bytes.as_ref() {
            if let Some(h) = self.vst2 {
                // The dispatcher takes mutable storage. Don't lend it history's bytes.
                let mut data = bytes.as_ref().clone();
                h.dispatch(24, 0, data.len() as isize, data.as_mut_ptr().cast(), 0.);
            } else if let Some(ctl) = &self.preset_ctl {
                ctl.restore_snapshot(bytes).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }
}
