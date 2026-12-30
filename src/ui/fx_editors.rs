//! v2520 (card t_2079089e): the open editor windows of built-in effects, any
//! number at once. Each belongs to one chain slot; the id of its window is
//! `DynKind::Fx(track, slot)`.

use super::*;
use crate::fxgui::FxEditor;

impl App {
    /// The open editor of slot `r` on track `t` (or [`FX_MASTER`]).
    pub(super) fn fx_editor(&self, t: usize, r: usize) -> Option<&FxEditor> {
        self.fx_editors.iter().find(|e| (e.loop_i, e.slot) == (t, r))
    }

    pub(super) fn fx_editor_mut(&mut self, t: usize, r: usize) -> Option<&mut FxEditor> {
        self.fx_editors.iter_mut().find(|e| (e.loop_i, e.slot) == (t, r))
    }

    pub(super) fn close_fx_editor(&mut self, t: usize, r: usize) {
        self.fx_editors.retain(|e| (e.loop_i, e.slot) != (t, r));
    }

    /// Close every editor of one chain: its instances are being replaced.
    pub(super) fn close_fx_editors_of(&mut self, t: usize) {
        self.fx_editors.retain(|e| e.loop_i != t);
    }

    /// Bring window `idx` to the front: it was just opened, or asked for again.
    pub(super) fn reveal_window(&mut self, ctx: &egui::Context, idx: usize, id: egui::Id) {
        if is_docked(self, idx) {
            self.dock_collapsed[idx] = false;
            if is_tabbed(self, idx) {
                set_group_active(self, idx);
            }
        } else {
            ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, id));
            let folded = egui::collapsing_header::CollapsingState::load(ctx, id.with("collapsing"));
            if let Some(mut state) = folded {
                state.set_open(true);
                state.store(ctx);
            }
        }
        ctx.request_repaint();
    }

    /// A floating window that would open on top of another one's title bar
    /// moves down and right by title bars until its own corner is free.
    pub(super) fn place_clear(&mut self, idx: usize) {
        let r = win_rect(self, idx);
        if is_docked(self, idx) || r[2] <= 8.0 || r[3] <= 8.0 {
            return;
        }
        let taken: Vec<[f32; 4]> = (0..win_count(self))
            .filter(|&i| i != idx && win_visible(self, i) && !is_docked(self, i))
            .map(|i| win_rect(self, i))
            .filter(|o| o[2] > 8.0)
            .collect();
        let vp = self.vp_rect;
        // egui keeps the whole window on screen, so look where it will land.
        let spot = |n: usize, k: usize| {
            let room = (vp[k + 2] - r[k + 2]).max(0.0);
            let x = (r[k] - vp[k]).clamp(0.0, room) + n as f32 * WIN_HEAD_H;
            vp[k] + if x > room { x % room.max(1.0) } else { x }.min(room)
        };
        let free = |&n: &usize| {
            !taken.iter().any(|o| (0..2).all(|k| (o[k] - spot(n, k)).abs() < WIN_HEAD_H * 0.5))
        };
        if let Some(n) = (0..256).find(free).filter(|&n| n > 0) {
            let to = [spot(n, 0), spot(n, 1), r[2], r[3]];
            *win_rect_mut(self, idx) = to;
            self.request_float_rect(idx, to);
        }
    }

    /// Slot `k` left the chain and `kept` are the editors of the slots that
    /// stay. Each goes on with the new instance of its effect, in the same
    /// window: what is remembered per window moves with the slot numbers.
    pub(super) fn fx_editors_after_removal(&mut self, t: usize, k: usize, kept: Vec<FxEditor>) {
        // The removed slot's window takes the number that became free.
        let last = self.fx_live[t].len();
        let moved = |kind: DynKind| match kind {
            DynKind::Fx(t2, r) if t2 == t && r == k => DynKind::Fx(t, last),
            DynKind::Fx(t2, r) if t2 == t && r > k && r <= last => DynKind::Fx(t, r - 1),
            other => other,
        };
        for w in &mut self.dyn_wins {
            w.kind = moved(w.kind);
        }
        for seed in &mut self.dyn_seed {
            seed.0 = moved(seed.0);
        }
        let hist = std::mem::take(&mut self.dock_hist.0).into_iter();
        self.dock_hist.0 = hist
            .map(|(key, v)| match DynKind::from_key(&key) {
                Some(d @ DynKind::Fx(..)) => (moved(d).key(), v),
                _ => (key, v),
            })
            .collect();
        for mut ed in kept {
            let slot = if ed.slot > k { ed.slot - 1 } else { ed.slot };
            // No instance: the script is gone, and its editor with it.
            if let Some(inst) = self.fx_live[t].get(slot).cloned().flatten() {
                ed.rebind(slot, inst, self.sample_rate as f64);
                self.fx_editors.push(ed);
            }
        }
    }
}
