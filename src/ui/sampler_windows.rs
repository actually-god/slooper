//! v2660 (card t_eec0ebf4): what belongs to one sampler window. The selected
//! slot and the name boxes live in its `SynthWin`; the notes its keys hold are
//! listed here, so another sampler can neither cut nor time them.

use super::*;

/// How long a previewed key rings after the button is up, in seconds. A key
/// click can be shorter than one audio block, so it must not end with it.
const TAIL: f64 = 0.35;

/// The key map's editing state in one window.
#[derive(Clone, Default)]
pub(super) struct SmapEdit {
    /// Selected slot row.
    pub(super) sel: Option<usize>,
    pub(super) preset_name: String,
    /// Name box of the crossfade-curve row: for a new curve and for a rename.
    pub(super) xf_name: String,
    /// Test hook: key-strip x and y, first lane x and y, roll width.
    pub(super) probe: Option<(f32, f32, f32, f32, f32)>,
    /// Test hook: the painted black key of note 37.
    pub(super) black_probe: Option<egui::Rect>,
}

/// A note previewed from the key map of `track`.
pub(super) struct SmapHold {
    track: usize,
    note: u8,
    /// (preview voice, track it sounds on)
    voices: Vec<(u64, usize)>,
    /// Its key is the one under the held mouse button.
    pressed: bool,
    /// When the tail ends; set once the button is up.
    until: Option<f64>,
}

impl App {
    pub(super) fn smap_sel(&self, t: usize) -> Option<usize> {
        self.synth_window(t).and_then(|w| w.map.sel)
    }

    pub(super) fn set_smap_sel(&mut self, t: usize, sel: Option<usize>) {
        if let Some(w) = self.synth_wins.iter_mut().find(|w| w.track == t) {
            w.map.sel = sel;
        }
    }

    /// Preview `note` from the key map of track `t`, on a private copy of its
    /// synth. It replaces what this window plays, and what other windows play
    /// on the same tracks: a track has one preview copy at a time.
    pub(super) fn smap_audition(&mut self, t: usize, note: u8) {
        if self.sample_rate == 0 {
            return;
        }
        for h in &mut self.smap_holds {
            h.pressed = h.track == t;
        }
        if let Some(h) = self.smap_holds.iter_mut().find(|h| h.track == t && h.note == note) {
            h.until = None;
            return;
        }
        // The roll's own held key ends here, as ours do when it starts one.
        if self.roll_hold.take().is_some() {
            self.backend.engine.stop_audition();
        }
        // The key always sounds its own sampler, joined by the preview route
        // when several tracks are selected (v1307).
        let mut route = if self.track_sel.len() >= 2 { self.preview_route() } else { Vec::new() };
        if !route.contains(&t) {
            route.push(t);
            route.sort_unstable();
        }
        let mut cut = Vec::new();
        for h in &mut self.smap_holds {
            h.voices.retain(|&(vid, on)| {
                let keep = h.track != t && !route.contains(&on);
                if !keep {
                    cut.push(vid);
                }
                keep
            });
        }
        self.smap_holds.retain(|h| !h.voices.is_empty());
        self.backend.engine.stop_voices(&cut);
        let voices = self.audition_tracks(&route, vec![(0, 3, 0, note, 100)]);
        if voices.is_empty() {
            self.status = "audition: no synth available".into();
            return;
        }
        self.status = format!("\u{266a} {} \u{b7} {}", note_name(note), self.preview_set_label(&route));
        self.smap_holds.push(SmapHold { track: t, note, voices, pressed: true, until: None });
    }

    /// Once per frame, after the windows: end every previewed note whose tail
    /// is over or whose window is gone. A folded window or a background tab
    /// paints no key map, so its body cannot do this.
    pub(super) fn smap_release_due(&mut self, ctx: &egui::Context) {
        if self.smap_holds.is_empty() {
            return;
        }
        let (down, now) = ctx.input(|i| (i.pointer.any_down(), i.time));
        let mut next = f64::INFINITY;
        for mut h in std::mem::take(&mut self.smap_holds) {
            if h.until.is_none() && !(h.pressed && down) {
                h.until = Some(now + TAIL);
            }
            if h.until.is_some_and(|at| now >= at) || !self.is_sampler_window(h.track) {
                self.stop_smap_hold(&h);
            } else {
                next = next.min(h.until.unwrap_or(f64::INFINITY));
                self.smap_holds.push(h);
            }
        }
        if next.is_finite() {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64((next - now).max(0.0)));
        }
    }

    fn stop_smap_hold(&self, h: &SmapHold) {
        let vids: Vec<u64> = h.voices.iter().map(|v| v.0).collect();
        self.backend.engine.stop_voices(&vids);
    }

    /// Another kind of preview starts: the key maps go quiet.
    pub(super) fn stop_smap_holds(&mut self) {
        for h in std::mem::take(&mut self.smap_holds) {
            self.stop_smap_hold(&h);
        }
    }

    /// A single key is held on the piano roll or a key map, as opposed to a
    /// pattern preview running.
    pub(super) fn key_held(&self) -> bool {
        self.roll_hold.is_some() || !self.smap_holds.is_empty()
    }
}

#[cfg(test)]
impl App {
    /// The key map of the window opened last (the default state if none).
    pub(super) fn smap(&self) -> SmapEdit {
        self.synth_wins.last().map(|w| w.map.clone()).unwrap_or_default()
    }

    pub(super) fn smap_mut(&mut self) -> &mut SmapEdit {
        &mut self.synth_wins.last_mut().expect("a synth window").map
    }

    /// The note the key map of track `t` is previewing.
    pub(super) fn smap_note(&self, t: usize) -> Option<u8> {
        self.smap_holds.iter().find(|h| h.track == t).map(|h| h.note)
    }
}
