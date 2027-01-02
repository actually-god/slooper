//! v2520 (card t_2079089e): the open editor windows of built-in effects, any
//! number at once. Each belongs to one chain slot; the id of its window is
//! `DynKind::Fx(track, slot)`. v2620: a chain edit keeps the ones whose effect
//! is still there.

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

    /// Close every editor of one chain: other effects take the place of its own.
    pub(super) fn close_fx_editors_of(&mut self, t: usize) {
        self.fx_editors.retain(|e| e.loop_i != t);
    }

    /// Close the editors of tracks that are no longer there. Runs every frame.
    pub(super) fn prune_fx_editors(&mut self) {
        let mut open = std::mem::take(&mut self.fx_editors);
        open.retain(|e| self.shows_track(e.loop_i));
        self.fx_editors = open;
    }

    /// Bring window `idx` to the front: it was just opened, or asked for again.
    pub(super) fn reveal_window(&mut self, ctx: &egui::Context, idx: usize, id: egui::Id) {
        if self.native_panels.contains_key(&idx) {
            ctx.send_viewport_cmd_to(native_panel::viewport(idx), egui::ViewportCommand::Focus);
        } else if is_docked(self, idx) {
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
            .filter(|&i| i != idx && win_visible(self, i) && !is_docked(self, i) && !self.native_panels.contains_key(&i))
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

    /// The slots of chain `t` get new numbers: `map` takes an old one to the new
    /// one, `None` for a slot that left. Call it after the rows changed and
    /// before the chain is rebuilt. Every editor goes with its effect, and so
    /// does what is remembered about its window, open or not. The same holds for
    /// the place of a plugin's PARAMETERS window.
    pub(super) fn renumber_fx_editors(&mut self, t: usize, map: &dyn Fn(usize) -> Option<usize>) {
        self.fx_editors.retain_mut(|ed| {
            if ed.loop_i == t {
                match map(ed.slot) {
                    Some(n) => ed.slot = n,
                    None => return false,
                }
            }
            true
        });
        // A slot that left takes a number past the chain, and one that joins
        // takes over the window kept there: undo finds the old place again.
        let old = self.fx_live[t].len();
        let rows = if t == FX_MASTER { &self.master_fx_rows } else { &self.fx_rows[t] };
        let n = old.max(rows.len());
        let mut to: Vec<Option<usize>> = (0..n).map(|r| if r < old { map(r) } else { None }).collect();
        let mut free = (0..n).filter(|r| !to.contains(&Some(*r))).collect::<Vec<_>>().into_iter();
        for slot in &mut to {
            *slot = slot.or_else(|| free.next());
        }
        let place = |r: usize| to.get(r).copied().flatten().unwrap_or(r);
        let moved = |kind: DynKind| match kind {
            DynKind::Fx(t2, r) if t2 == t => DynKind::Fx(t, place(r)),
            DynKind::Params(Some(GuiTarget::Chain(t2, r))) if t2 == t => {
                DynKind::Params(Some(GuiTarget::Chain(t, place(r))))
            }
            other => other,
        };
        for w in &mut self.dyn_wins {
            w.kind = moved(w.kind);
        }
        for seed in &mut self.dyn_seed {
            seed.0 = moved(seed.0);
        }
        let rekey = |key: String| match DynKind::from_key(&key) {
            Some(d @ (DynKind::Fx(..) | DynKind::Params(Some(_)))) => moved(d).key(),
            _ => key,
        };
        let hist = std::mem::take(&mut self.dock_hist.0).into_iter();
        self.dock_hist.0 = hist.map(|(key, v)| (rekey(key), v)).collect();
        let wins = std::mem::take(&mut self.external_wins).into_iter();
        self.external_wins = wins.map(|(key, v)| (rekey(key), v)).collect();
    }

    /// Chain `t` was rebuilt: its open editors go on with the new instances.
    /// One whose effect has none (the script is gone) closes.
    pub(super) fn rebind_fx_editors(&mut self, t: usize) {
        let rows = if t == FX_MASTER { &self.master_fx_rows } else { &self.fx_rows[t] };
        let (live, dir) = (&self.fx_live[t], self.fx_registry.dir());
        let rate = self.sample_rate as f64;
        self.fx_editors.retain_mut(|ed| {
            if ed.loop_i != t {
                return true;
            }
            let same = matches!(rows.get(ed.slot), Some(ChainRow::Script { stem, .. }) if *stem == ed.stem);
            match live.get(ed.slot).cloned().flatten().filter(|_| same) {
                Some(inst) => {
                    ed.rebind(inst, rate, dir);
                    true
                }
                None => false,
            }
        });
    }

    /// Where each of `rows` goes when the ones without a script are dropped.
    pub(super) fn rows_with_script(&self, rows: &[ChainRow]) -> Vec<Option<usize>> {
        let mut next = 0;
        let place = |r: &ChainRow| {
            let alive = match r {
                ChainRow::Script { stem, .. } => self.fx_registry.desc(stem).is_some(),
                ChainRow::Vst { .. } => true,
            };
            next += usize::from(alive);
            alive.then(|| next - 1)
        };
        rows.iter().map(place).collect()
    }
}
