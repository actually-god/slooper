//! Child GUI windows for per-track effects.
//!
//! Every enabled effect gets a button on its loop row; the button opens
//! this editor window. The default draws one control per [`EffectDesc`]
//! parameter. `slooper_effect_gui` replaces these controls with a script
//! canvas; `slooper_effect_viz` adds a canvas above the default controls.
//! Both use [`GuiFrameV1`] and [`GuiApiV1`] to draw through [`Bridge`].
//! No egui type crosses the C boundary.
//!
//! One editor window at a time (slooper's per-track effects window and
//! the loop rows both route through it). The editor holds an `Arc<Instance>`
//! clone for its whole lifetime, so the audio instance (and the dlopen'd
//! library) cannot die under a live GUI.

use std::ffi::{c_char, c_void, CStr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use egui::{
    Align2, Checkbox, Color32, ComboBox, FontId, Id, Painter, Pos2, Rect, RichText, Sense, Slider,
    Stroke, StrokeKind, Ui, Vec2,
};

use crate::fx::{self, EffectDesc, GuiApiV1, GuiFrameV1, ParamDesc};

// ---------------------------------------------------------------------------
// Editor state
// ---------------------------------------------------------------------------

/// An effect-drawn canvas (full custom or inline visualizer).
struct Custom {
    gui: fx::EffectGuiRef,
    /// The effect's per-window GUI state; freed when the editor drops.
    gs: *mut c_void,
}
// The pointer is raw but this module is the only holder; Drop calls destroy
// exactly once and the library stays mapped via the handle's Arc.
unsafe impl Send for Custom {}

/// One open effect editor window.
pub struct FxEditor {
    /// Loop and chain slot this editor is bound to (for persistence).
    pub loop_i: usize,
    pub slot: usize,
    pub stem: String,
    pub name: String,
    pub desc: EffectDesc,
    /// The script's optional canvas (None = auto sliders only). DROP ORDER
    /// IS LOAD-BEARING: this field's Drop calls the script's
    /// `gui_destroy(gs)`, which may legitimately touch the EFFECT INSTANCE
    /// state (the GUI ABI documents "the instance must still be alive" —
    /// see `fx::EffectGuiRef::destroy`). Rust drops fields in DECLARATION
    /// order, so `custom` must stay declared ABOVE `inst`: the old order
    /// (inst first) ran `fns.destroy(state)` 24 bytes before `gui_destroy`
    /// wrote into the freed block — the ROOT CAUSE of the v20_fx
    /// "corrupted size vs. prev_size" abort class (valgrind-proved
    /// 2026-11-13, see docs/WINDOWS-PORT.md session 28). Do not reorder.
    custom: Option<Custom>,
    /// Keeps the audio instance (and its library) alive while GUIs draw;
    /// released only AFTER `custom`'s destroy ran (field drop order).
    pub inst: Arc<fx::Instance>,
    t0: Instant,
    last: f64,
    frame_no: u64,
    /// Param rides requested by the GUI since the last flush (the UI layer
    /// mirrors them into the persisted chain rows).
    pub pending: Vec<(usize, f32)>,
    /// v0.15: an auto-slider row was right-clicked: (param, current value,
    /// screen pos). v20 R3: the UI layer answers a right-click DIRECTLY
    /// with an automation asset (the intermediate mini-menu is gone), and
    /// `dbl_set` carries the double-click twin (same param/value) into the
    /// Set value dialog.
    pub ctx_menu: Option<(usize, f32, egui::Pos2)>,
    /// v20 R3: double-click on a bound slider/knob — (param, current).
    pub dbl_set: Option<(usize, f32)>,
    /// v1430: the script used this frame's wheel. The UI layer takes it and
    /// drains egui's smoothed remainder over the following frames.
    pub wheel_claimed: bool,
    /// Named choice to echo in the status bar this frame.
    pub(crate) picker_echo: Option<String>,
    /// Bring the window to the front in its next frame.
    pub(crate) raise: bool,
    /// Not drawn yet.
    pub(crate) fresh: bool,
    /// The button that is down was pressed on this canvas.
    held: bool,
    /// Index of its window, which stays the same when `slot` changes. Widget
    /// ids use it, so the scroll position does not depend on the slot.
    pub(crate) win: usize,
    // --- user presets (files in `<fx_dir>/user presets/`, see fx.rs) ---
    fx_dir: PathBuf,
    /// Preset names owned by this stem, refreshed on open/save/delete.
    preset_list: Vec<String>,
    preset_sel: Option<usize>,
    /// Name buffer for the next save.
    preset_name: String,
    /// One-line feedback ("saved …", errors) under the strip.
    preset_msg: String,
}

impl FxEditor {
    /// `gui` = the effect's full custom or inline visualizer handle.
    /// No handle or a null `create` return leaves just the auto controls.
    // Eight distinct construction inputs — bundling them would only
    // obscure the single call site in ui.rs.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        loop_i: usize,
        slot: usize,
        stem: String,
        desc: EffectDesc,
        inst: Arc<fx::Instance>,
        gui: Option<fx::EffectGuiRef>,
        sample_rate: f64,
        fx_dir: PathBuf,
    ) -> Self {
        let name = desc.name.clone();
        let custom = Custom::create(gui, sample_rate);
        let preset_list = fx::list_user_presets(&fx_dir, &stem);
        Self {
            loop_i,
            slot,
            stem,
            name,
            desc,
            inst,
            custom,
            t0: Instant::now(),
            last: 0.0,
            frame_no: 0,
            pending: Vec::new(),
            ctx_menu: None,
            dbl_set: None,
            wheel_claimed: false,
            picker_echo: None,
            raise: true,
            fresh: true,
            held: false,
            win: 0,
            fx_dir,
            preset_list,
            preset_sel: None,
            preset_name: String::new(),
            preset_msg: String::new(),
        }
    }

    /// Go on editing the same effect after its chain was rebuilt: `inst` is its
    /// new instance, `fx_dir` the effects folder in use.
    pub(crate) fn rebind(&mut self, inst: Arc<fx::Instance>, sample_rate: f64, fx_dir: &std::path::Path) {
        // A script's canvas may touch the instance it drew for while it is
        // destroyed, so it goes first.
        self.custom = None;
        self.custom = Custom::create(inst.editor_gui(), sample_rate);
        // The new canvas did not see the press of a button that is still down.
        self.held = false;
        self.desc = inst.editor_desc().clone();
        self.name = self.desc.name.clone();
        self.inst = inst;
        if self.fx_dir != fx_dir {
            self.fx_dir = fx_dir.to_path_buf();
            self.preset_sel = None;
            self.refresh_presets();
        }
    }

    pub fn is_custom(&self) -> bool {
        self.custom.as_ref().is_some_and(|c| !c.gui.is_visualizer())
    }

    /// Opening size: fit the auto body plus any inline canvas. A full
    /// custom editor retains its own hints and sizing policy.
    pub fn size_hint(&self) -> (f32, f32) {
        // v1046: the opening size must cover both preset strip and rows.
        let auto_h = (28.0 * self.desc.params.len() as f32 + 112.0).clamp(80.0, 520.0);
        match &self.custom {
            Some(c) if c.gui.is_visualizer() => {
                let (w, _) = c.gui.size_hint();
                (w.max(360.0), auto_h + Self::visualizer_height(c))
            }
            Some(c) => c.gui.size_hint(),
            None => (360.0, auto_h),
        }
    }

    /// v1309: the smallest canvas a stock full-custom GUI can lay its
    /// controls out in without overlap. The float window stops shrinking
    /// there; a smaller dock scrolls to the rest.
    pub(crate) fn min_canvas(&self) -> Option<Vec2> {
        (self.stem == "parametric_eq").then(|| Vec2::new(660.0, 280.0))
    }

    fn visualizer_height(canvas: &Custom) -> f32 {
        canvas.gui.size_hint().1.min(520.0)
    }
}

impl Custom {
    fn create(gui: Option<fx::EffectGuiRef>, sample_rate: f64) -> Option<Self> {
        let gui = gui?;
        let gs = gui.create(sample_rate);
        (!gs.is_null()).then_some(Self { gui, gs })
    }
}

impl Drop for Custom {
    fn drop(&mut self) {
        // The FxEditor's Arc<Instance> is still alive HERE — because
        // `custom` is declared before `inst` in FxEditor (field drop =
        // declaration order). That ordering is the load-bearing guarantee
        // the GUI ABI documents for instance-state access; the pinned
        // doc comment on the struct fields says where to look.
        self.gui.destroy(self.gs);
    }
}

// ---------------------------------------------------------------------------
// Per-frame bridge (egui calls behind C function pointers)
// ---------------------------------------------------------------------------

/// Everything the trampolines need for one draw call. Built on the stack
/// per frame; `ctx` handed to the effect points at it for the call only.
struct Bridge<'a> {
    ui: &'a mut Ui,
    base: Pos2,
    inst: &'a fx::Instance,
    params: &'a [ParamDesc],
    pending: &'a mut Vec<(usize, f32)>,
    /// v20 R3: right-click / double-click requests from bridge widgets.
    /// The GUI ABI stays untouched — custom scripts draw exactly as
    /// before; the bridge simply notices the gestures egui already
    /// delivers. The param is found by LABEL in `params` (the label a
    /// script paints its slider with is the row's `ParamDesc.label`;
    /// unlabeled or unknown labels request nothing).
    ctx_out: &'a mut Option<(usize, f32, Pos2)>,
    dbl_out: &'a mut Option<(usize, f32)>,
    /// v1430: set by `use_wheel` during this draw call.
    wheel_used: bool,
    picker_echo: &'a mut Option<String>,
    /// Bit k: this draw call drew a picker for param k.
    picker_params: u32,
}

/// Label -> param index (see `Bridge::param_by_label`). v550: the decorated
/// fallback tests `label` against each param with `strip_prefix` instead of
/// `format!("{} ", p.label)`, which heap-allocated once per param per
/// lookup (two lookups per painted knob per frame).
fn label_param_index(params: &[ParamDesc], label: &str) -> Option<usize> {
    if label.is_empty() {
        return None;
    }
    params.iter().position(|p| p.label == label).or_else(|| {
        params.iter().position(|p| {
            !p.label.is_empty()
                && label
                    .strip_prefix(p.label.as_str())
                    .is_some_and(|rest| rest.starts_with(' '))
        })
    })
}

impl Bridge<'_> {
    #[inline]
    fn pos(&self, x: f32, y: f32) -> Pos2 {
        self.base + Vec2::new(x, y)
    }
    #[inline]
    fn painter(&self) -> &Painter {
        self.ui.painter()
    }
    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(self.pos(x, y), Vec2::new(w.max(4.0), h.max(4.0)))
    }
    /// Route a widget gesture to the owning param index by label. Exact
    /// label first (auto grid rows); then a value-decorated display string
    /// that BEGINS with the label plus a space ("time 240ms" → `time`),
    /// which is how stock scripts render live values into knob captions.
    /// Unknown or abbreviated captions request nothing.
    fn param_by_label(&self, label: &str) -> Option<usize> {
        label_param_index(self.params, label)
    }
    fn note_ctx(&mut self, label: &str, v: f32, at: Pos2) {
        if let Some(k) = self.param_by_label(label) {
            if self.ctx_out.is_none() {
                *self.ctx_out = Some((k, v, at));
            }
        }
    }
    fn note_dbl(&mut self, label: &str, v: f32) {
        if let Some(k) = self.param_by_label(label) {
            if self.dbl_out.is_none() {
                *self.dbl_out = Some((k, v));
            }
        }
    }
}

fn rgba(r: f32, g: f32, b: f32, a: f32) -> Color32 {
    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u8;
    Color32::from_rgba_unmultiplied(c(r), c(g), c(b), c(a))
}

/// A range is usable only if both bounds are finite and ordered.
fn valid_range(min: f32, max: f32) -> bool {
    max > min && min.is_finite() && max.is_finite()
}

// ---------------------------------------------------------------------------
// v53 kit design tokens + shared widget feedback
// ---------------------------------------------------------------------------
//
// The bridge widgets (slider/knob/button/checkbox) ARE the design system of
// every custom script GUI, so the polish lives here, not per script: one
// hover tooltip stating current value, full range (with unit) and the two
// click gestures (double-click = set value, right-click = automation); a
// pointing-hand cursor on click targets and a vertical-drag cursor on knobs;
// and a LIVE numeric readout under every knob caption — many script captions
// bake their own decoration, the kit value rides behind it in accent mono.
// Colors are the plugin-editor surface family (the auto grid borrows egui's
// theme, the custom canvas paints KIT_BG): add new kit chrome here, never as
// per-script magic numbers. Since v54 the values live in ONE module shared
// with the main window (`crate::kit`); `Kit::of(visuals)` additionally makes
// the knob/caption chrome follow the light theme, while KIT_BG stays dark by
// design (script canvas colors are dark-authored floats).

use crate::kit::{Kit, EDGE as KIT_EDGE, KIT_BG};

/// Hover text shared by every kit param widget (bridge + auto grid).
fn kit_tip(label: &str, v: f32, min: f32, max: f32, unit: u32) -> String {
    let u = unit_suffix(unit);
    format!(
        "{label}: {v:.2}{u}  ·  range {min:.2}…{max:.2}{u}\ndouble-click: set value · right-click: automation"
    )
}

/// Knob caption = the script's label plus the live kit value, so a knob
/// whose script caption lacks a number (or is only a unit-decorated one)
/// still reads out what the HOST thinks the value is.
fn kit_caption(ui: &Ui, label: &str, v: f32, unit: u32) -> egui::epaint::text::LayoutJob {
    let kit = Kit::of(ui.visuals());
    let f_small = egui::TextStyle::Small.resolve(ui.style());
    let mono = egui::FontId::monospace(f_small.size);
    let val = format!(" {v:.2}{}", unit_suffix(unit));
    let mut job = egui::epaint::text::LayoutJob::default();
    if label.is_empty() {
        job.append(
            val.trim_start(),
            0.0,
            egui::epaint::text::TextFormat::simple(mono, kit.accent),
        );
    } else {
        job.append(
            label,
            0.0,
            egui::epaint::text::TextFormat::simple(f_small, kit.text),
        );
        job.append(
            &val,
            0.0,
            egui::epaint::text::TextFormat::simple(mono, kit.accent),
        );
    }
    job
}

/// TEST SCAFFOLDING (`cfg(test)` only): every kit widget records its GLOBAL
/// rect here so pins can hover kit widgets without coordinate archaeology —
/// the `smap_probe` pattern from v51.
#[cfg(test)]
pub(crate) static KIT_PROBE: std::sync::Mutex<
    std::cell::RefCell<Vec<(String, egui::Rect)>>,
> = std::sync::Mutex::new(std::cell::RefCell::new(Vec::new()));

// ---------------------------------------------------------------------------
// v74: ONE shared param row (goal 2 of the params unification).
// ---------------------------------------------------------------------------
//
// The stock auto grid (scripts without a custom GUI) and the hosted-plugin
// PARAMETERS window (VST2/VST3/CLAP) used to fork this row: stock had a
// 3-column grid with kit tooltips, hosted had naked knobs. Both now render
// through `param_row` — one chrome, one hover voice, one formatter
// (`fx::fmt_param_value`), one probe registration, and the same
// enum-picker/stepped-slider branch for whatever the SCRIPT (v70 META) or
// the PLUGIN (v74 VstParamDesc metadata) declares.

/// Everything `param_row` needs about one parameter. `v_min`/`v_max` are
/// the space the CALLER's value lives in (stock: engineering units;
/// hosted: normalized 0..=1 cells). `disp_min`/`disp_max` map that space
/// for the READOUT only — hosted backends whose ABI guarantees the
/// linear norm↔plain default (CLAP) fill them with the plain range;
/// everyone else keeps them equal to `v_min`/`v_max` so the readout never
/// invents an engineering value the plugin did not hand us.
pub struct ParamRowSpec<'a> {
    pub label: &'a str,
    pub v_min: f32,
    pub v_max: f32,
    pub disp_min: f32,
    pub disp_max: f32,
    /// `SLOOPER_UNIT_*` code (0 = plain number).
    pub unit: u32,
    /// Raw unit text the plugin reported, shown in the hover tip when the
    /// kit has no code for it ("" = none).
    pub raw_unit: &'a str,
    pub log_scale: bool,
    /// Value-space snap step (0 = free). Ignored by enum pickers.
    pub step: f32,
    /// Plugin/script-declared choices: non-empty renders a picker.
    pub labels: &'a [String],
    /// Picker: a value between two choices shows the lower one (the script
    /// drops the fraction). See `fx::choice_index`.
    pub floor: bool,
    /// Stock editors: double-click = set value, right-click = automation.
    /// Hosted windows pass false (their menus live elsewhere).
    pub gestures: bool,
    /// Hosted hint line, e.g. "changes apply live". "" = none.
    pub echo_hint: &'a str,
    /// v82: an extra gesture line appended to the hosted row's hover tip,
    /// e.g. the automation gestures the OWNER wires through
    /// `ui::bind_value_controls`. "" = none. (Stock rows get the gestures
    /// from `gestures`/`kit_tip` instead — this field exists so the
    /// hosted tip keeps its plain-range wording AND tells the truth
    /// about the gestures that work there.)
    pub gesture_note: &'a str,
}

/// `param_row` verdict: the widget Response (drive change detection with
/// `crate::ui::p_changed` on it) plus the gesture hits and the readout
/// text currently on screen — status echoes reuse it verbatim.
pub struct ParamRowOut {
    pub r: egui::Response,
    pub secondary: bool,
    pub dbl: bool,
    pub readout: String,
    /// v711: the painted row kind for the overlay view-model's `params[]`
    /// (`crate::theme::overlay::PARAM_KIND_SLIDER` 0 / `PARAM_KIND_PICKER` 1).
    pub kind: u8,
    /// v711: the row's value AFTER this frame's edit, normalized 0..=1
    /// (picker: choice position; slider: [`slider_norm`], log-aware).
    pub norm: f32,
}

/// Hover text of a stock picker (auto grid, script canvas, synth window).
pub(crate) const PICKER_TIP: &str = "pick a choice \u{b7} right-click: automation for this param";

/// The dropdown for named choices: the auto grid, the hosted PARAMETERS
/// window, the script canvas and the synth window all draw this one.
/// v3140: the open list has a search box; `idx` is always the choice's own
/// index, never its place in the narrowed list.
fn picker(ui: &mut Ui, id: Id, width: f32, names: &[String], idx: &mut usize) -> egui::Response {
    let mut picked = false;
    let mut r = ComboBox::from_id_salt(id)
        .width(width)
        .selected_text(names[*idx].as_str())
        .show_ui(
            ui,
            crate::kit::searchable(|ui, find| {
                for (i, name) in names.iter().enumerate() {
                    if find.shows(name) && ui.selectable_label(i == *idx, name.as_str()).clicked() {
                        *idx = i;
                        picked = true;
                    }
                }
            }),
        )
        .response;
    if picked {
        r.mark_changed();
    }
    r
}

/// [`picker`] with the param's name after it, as on a slider. `ui` lays out
/// left to right. The response covers both, so the name answers a right-click.
pub(crate) fn captioned_picker(
    ui: &mut Ui,
    id: Id,
    width: f32,
    caption: egui::RichText,
    names: &[String],
    idx: &mut usize,
) -> egui::Response {
    let mut slot = ui.available_rect_before_wrap();
    slot.set_width(width);
    let r = ui
        .scope_builder(egui::UiBuilder::new().max_rect(slot), |ui| {
            // A long name is cut short instead of covering the caption.
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            picker(ui, id, width, names, idx)
        })
        .inner;
    if caption.is_empty() {
        return r;
    }
    r | ui.add(egui::Label::new(caption).extend().selectable(false).sense(Sense::click()))
}

/// The single param-row renderer. Callers own persistence: detect a
/// change with `p_changed(&out.r, before, &mut v)` (the revert guard is
/// part of the contract) and push `v` where it belongs.
pub fn param_row(ui: &mut Ui, row_id: egui::Id, spec: &ParamRowSpec, v: &mut f32) -> ParamRowOut {
    let span = (spec.v_max - spec.v_min).max(1e-9);
    let u = unit_suffix(spec.unit);
    let readout_of = |val: f32| -> String {
        let disp = spec.disp_min + (spec.disp_max - spec.disp_min) * ((val - spec.v_min) / span);
        crate::fx::fmt_param_value(disp, spec.unit)
    };
    let n = spec.labels.len();
    if n > 0 {
        let cur = crate::fx::choice_index(*v, spec.v_min, spec.v_max, n, spec.floor);
        let mut idx = cur;
        // As wide as a slider with its value box: the captions line up.
        let width = ui.spacing().slider_width + ui.spacing().item_spacing.x + crate::kit::FX_VALUE_BOX_W;
        let rc = ui
            .horizontal(|ui| captioned_picker(ui, row_id, width, spec.label.into(), spec.labels, &mut idx))
            .inner;
        probe_record(spec.label, rc.rect);
        // `secondary_clicked` FIRST — `on_hover_text` MOVES the Response
        // (egui 0.36: Response is not Copy; the v53 original kept this
        // order for exactly that reason).
        let secondary = rc.secondary_clicked();
        let tip = if spec.gestures {
            PICKER_TIP.to_string()
        } else {
            let mut tip = format!("{}: {}", spec.label, spec.labels[cur]);
            if !spec.gesture_note.is_empty() {
                tip.push_str(&format!("\n{}", spec.gesture_note));
            }
            tip
        };
        let r = rc.on_hover_text(tip);
        let mut shown = cur;
        if idx != cur && idx < n {
            *v = spec.v_min + span * idx as f32 / (n - 1) as f32;
            shown = idx;
        }
        let readout = spec.labels[shown].clone();
        ui.label(RichText::new(&readout).monospace().small());
        ParamRowOut {
            secondary,
            dbl: false,
            readout,
            r,
            kind: crate::theme::overlay::PARAM_KIND_PICKER,
            norm: slider_norm(*v, spec.v_min, spec.v_max, false),
        }
    } else {
        let mut sl = Slider::new(v, spec.v_min..=spec.v_max);
        if spec.log_scale {
            sl = sl.logarithmic(true);
        }
        if spec.step > 0.0 {
            sl = sl.step_by(spec.step as f64);
        }
        // v29/v53 contract: fixed-width slider, kit tooltip, raw click
        // gestures instead of the drag-killing same-id click union.
        // v1065: the clip-properties sliders (gain / fades) paint the
        // trailing fill; the FX rows did not. Set on the visuals BEFORE the
        // knob skin scope so a `replace` skin (which forces it off for its
        // own 3 px track) still wins.
        let old_fill = ui.visuals().slider_trailing_fill;
        ui.visuals_mut().slider_trailing_fill = true;
        // v1066: value box on ONE width so every row's caption shares a left edge.
        let old_box = ui.spacing().interact_size.x;
        ui.spacing_mut().interact_size.x = crate::kit::FX_VALUE_BOX_W;
        let r = crate::ui::App::skin_scope_readout(ui, "knob", |ui| {
            ui.add_sized(Vec2::new(150.0, crate::kit::CLIP_SLIDER_H), sl.text(spec.label))
        });
        ui.spacing_mut().interact_size.x = old_box;
        ui.visuals_mut().slider_trailing_fill = old_fill;
        probe_record(spec.label, r.rect);
        let tip = if spec.gestures {
            kit_tip(spec.label, *v, spec.v_min, spec.v_max, spec.unit)
        } else {
            let raw = if spec.unit == 0 && !spec.raw_unit.is_empty() {
                format!(" \u{b7} plugin unit: {}", spec.raw_unit)
            } else {
                String::new()
            };
            let hint = if spec.echo_hint.is_empty() {
                String::new()
            } else {
                format!("\n{}", spec.echo_hint)
            };
            let gestures = if spec.gesture_note.is_empty() {
                String::new()
            } else {
                format!("\n{}", spec.gesture_note)
            };
            format!(
                "{}: {} \u{b7} range {:.2}\u{2026}{:.2}{}{}\u{b7} value from the plugin{}{}",
                spec.label,
                readout_of(*v),
                spec.disp_min,
                spec.disp_max,
                u,
                raw,
                hint,
                gestures
            )
        };
        let r = r.on_hover_text(tip);
        let (rmb, dbl) = if r.hovered() {
            ui.input(|i| {
                (
                    i.pointer.button_clicked(egui::PointerButton::Secondary),
                    i.pointer
                        .button_double_clicked(egui::PointerButton::Primary),
                )
            })
        } else {
            (false, false)
        };
        let secondary = r.secondary_clicked() || rmb;
        let dbl = r.double_clicked() || dbl;
        let readout = readout_of(*v);
        // v396 (ANALOG-S5): the ONE knob seam (paint-only, after every
        // response/gesture above has been read).
        knob_seam(ui, r.rect, slider_norm(*v, spec.v_min, spec.v_max, spec.log_scale), &r);
        ui.label(RichText::new(readout.clone()).monospace().small());
        ParamRowOut {
            secondary,
            dbl,
            readout,
            r,
            kind: crate::theme::overlay::PARAM_KIND_SLIDER,
            norm: slider_norm(*v, spec.v_min, spec.v_max, spec.log_scale),
        }
    }
}

/// v396 (ANALOG-S5, law 6): THE knob seam — the one place a `knob` skin
/// is bound for every parameter row (hosted `params_body`, the stock auto
/// grid, `fxauto-row`: all render through [`param_row`]) AND the script
/// `tr_slider` widget. Paint-only: the base widget keeps its hit-test,
/// range, hover text, gestures and echo. `row` is the widget Response rect
/// (slider + value box + label); the slider's OWN rect is its start,
/// `slider_width x thickness` (exactly egui's `allocate_slider_space`). The
/// knob skin paints a SQUARE zone (`$rect.w/.h` = the zone, `thickness x
/// thickness`) at the left end of that rect — no layout change. When the
/// skin `replace`s, the slider handle is transparent (the
/// `skin_scope_readout` scope) and the 3 px value track runs from the zone
/// to the slider's right end in the theme's ring/accent tokens. The accent
/// fills the normalized fraction of that visible track; the hidden handle's
/// travel and drag mapping are unchanged. No skin = no extra paint.
fn knob_seam(ui: &Ui, row: Rect, norm: f32, resp: &egui::Response) -> bool {
    if crate::theme::active_skins().is_none() {
        return false;
    }
    let thick = ui
        .text_style_height(&egui::TextStyle::Body)
        .max(ui.spacing().interact_size.y);
    let sl = Rect::from_min_size(
        row.min,
        Vec2::new(ui.spacing().slider_width.min(row.width()), thick.min(row.height())),
    );
    let side = sl.height().min(sl.width());
    if side < 4.0 {
        return false;
    }
    let zone = Rect::from_min_size(sl.min, Vec2::splat(side));
    let norm = if norm.is_finite() { norm.clamp(0.0, 1.0) } else { 0.0 };
    let vars = crate::theme::overlay::SeamVars { norm, ..Default::default() }.with_response(resp);
    let painted = crate::ui::App::skin_seam_in(ui, "knob", zone, false, vars);
    if painted && crate::theme::active_skins().is_some_and(|d| d.replaces("knob")) {
        let pal = crate::kit::active_palette();
        let left = zone.max.x;
        if sl.max.x > left + 2.0 {
            let y = sl.center().y;
            let p = ui.painter();
            let track = Rect::from_min_max(Pos2::new(left, y - 1.5), Pos2::new(sl.max.x, y + 1.5));
            p.rect_filled(track, 1.5, pal.knob_ring);
            let x = egui::lerp(track.x_range(), norm);
            if x > track.min.x {
                p.rect_filled(Rect::from_min_max(track.min, Pos2::new(x, track.max.y)), 1.5, pal.accent);
            }
        }
    }
    painted
}

/// v396: normalized 0..=1 position of `v` on a slider (log or linear — the
/// SAME mapping the egui `Slider` uses for the handle).
fn slider_norm(v: f32, min: f32, max: f32, log: bool) -> f32 {
    if max.partial_cmp(&min) != Some(std::cmp::Ordering::Greater) {
        return 0.0;
    }
    let v = v.clamp(min, max);
    if log && min > 0.0 {
        ((v / min).ln() / (max / min).ln()).clamp(0.0, 1.0)
    } else {
        ((v - min) / (max - min)).clamp(0.0, 1.0)
    }
}

fn probe_record(label: &str, rect: egui::Rect) {
    #[cfg(test)]
    if let Ok(m) = KIT_PROBE.lock() {
        m.borrow_mut().push((label.to_string(), rect));
    }
    #[cfg(not(test))]
    let _ = (label, rect);
}

/// Stroke width safe for values coming from plugin scripts (NaN-proof).
fn stroke_w(w: f32) -> f32 {
    if w.is_finite() {
        w.clamp(0.5, 24.0)
    } else {
        1.0
    }
}

fn cstr(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(p) }
        .to_str()
        .unwrap_or("")
        .to_string()
}

fn norm(v: f32, min: f32, max: f32, curve: f32) -> f32 {
    if !valid_range(min, max) {
        return 0.0;
    }
    let v = v.clamp(min, max);
    if curve <= 0.0 && min > 0.0 {
        // log scale
        ((v / min).ln() / (max / min).ln()).clamp(0.0, 1.0)
    } else {
        ((v - min) / (max - min))
            .powf(if curve > 0.0 { curve } else { 1.0 })
            .clamp(0.0, 1.0)
    }
}

/// Map a normalized 0..1 position back to a value (inverse of `norm`).
fn denorm(n: f32, min: f32, max: f32, curve: f32) -> f32 {
    let n = n.clamp(0.0, 1.0);
    if !valid_range(min, max) {
        return min;
    }
    if curve <= 0.0 && min > 0.0 {
        min * (max / min).powf(n)
    } else {
        min + (max - min) * n.powf(if curve > 0.0 { curve } else { 1.0 })
    }
}

// ---- trampolines: one extern "C" fn per GuiApiV1 entry ---------------------

extern "C" fn tr_line(
    ctx: *mut c_void,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    width: f32,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
) {
    let br = unsafe { &mut *(ctx as *mut Bridge) };
    br.painter().line_segment(
        [br.pos(x0, y0), br.pos(x1, y1)],
        Stroke::new(stroke_w(width), rgba(r, g, b, a)),
    );
}

extern "C" fn tr_polyline(
    ctx: *mut c_void,
    xy: *const f32,
    n: u32,
    closed: u32,
    width: f32,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
) {
    if xy.is_null() || n < 2 {
        return;
    }
    let br = unsafe { &mut *(ctx as *mut Bridge) };
    let pts = unsafe { core::slice::from_raw_parts(xy, n as usize * 2) };
    let stroke = Stroke::new(stroke_w(width), rgba(r, g, b, a));
    // One stroked path, not n-1 segments: a single PathShape stays one cheap
    // item whether the caller sends 80 points or 3000, and the tessellator
    // joins it continuously instead of drawing 799 separate butt-capped
    // sticks (which is what made the response curve look faceted).
    let path = egui::epaint::PathShape {
        points: (0..n as usize)
            .map(|i| br.pos(pts[i * 2], pts[i * 2 + 1]))
            .collect(),
        closed: closed != 0,
        fill: Color32::TRANSPARENT,
        stroke: stroke.into(),
    };
    br.ui.painter().add(path);
}

extern "C" fn tr_rect_filled(
    ctx: *mut c_void,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
) {
    let br = unsafe { &mut *(ctx as *mut Bridge) };
    br.painter()
        .rect_filled(br.rect(x, y, w, h), 1.0, rgba(r, g, b, a));
}

extern "C" fn tr_rect_stroke(
    ctx: *mut c_void,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    width: f32,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
) {
    let br = unsafe { &mut *(ctx as *mut Bridge) };
    br.ui.painter().rect_stroke(
        br.rect(x, y, w, h),
        1.0,
        Stroke::new(stroke_w(width), rgba(r, g, b, a)),
        StrokeKind::Inside,
    );
}

extern "C" fn tr_text(
    ctx: *mut c_void,
    x: f32,
    y: f32,
    size: f32,
    align: u32,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
    s: *const c_char,
) {
    let br = unsafe { &mut *(ctx as *mut Bridge) };
    let s = cstr(s);
    if s.is_empty() {
        return;
    }
    let a2 = match align {
        1 => Align2::CENTER_CENTER,
        2 => Align2::RIGHT_CENTER,
        _ => Align2::LEFT_CENTER,
    };
    br.painter().text(
        br.pos(x, y),
        a2,
        s,
        FontId::proportional(size.clamp(6.0, 128.0)),
        rgba(r, g, b, a),
    );
}

extern "C" fn tr_text_width(ctx: *mut c_void, size: f32, s: *const c_char) -> f32 {
    let br = unsafe { &mut *(ctx as *mut Bridge) };
    let s = cstr(s);
    let font = FontId::proportional(size.clamp(6.0, 128.0));
    let g = br
        .ui
        .fonts_mut(|f| f.layout_no_wrap(s, font, Color32::WHITE));
    g.size().x
}

extern "C" fn tr_slider(
    ctx: *mut c_void,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    label: *const c_char,
    value: *mut f32,
    min: f32,
    max: f32,
    curve: f32,
) -> u32 {
    if value.is_null() || !valid_range(min, max) {
        return 0;
    }
    let br = unsafe { &mut *(ctx as *mut Bridge) };
    let rect = br.rect(x, y, w, if h < 14.0 { 18.0 } else { h });
    let mut v = unsafe { *value };
    let before = v;
    let mut sl = Slider::new(&mut v, min..=max).show_value(false);
    if curve <= 0.0 && min > 0.0 {
        sl = sl.logarithmic(true);
    }
    let label = cstr(label);
    if !label.is_empty() {
        sl = sl.text(label.clone());
    }
    // v29: NO `.interact(Sense::click())` union on a Slider — the extra
    // same-id registration covers the slider's own rect and it stops
    // mapping drag to value ("sliders fixed in place"). Click gestures
    // come from raw input under the hover guard instead; the slider
    // never senses clicks, so neither gesture can double-fire.
    // v1065: trailing fill like the clip sliders / param rows (see param_row).
    let old_fill = br.ui.visuals().slider_trailing_fill;
    br.ui.visuals_mut().slider_trailing_fill = true;
    let r = crate::ui::App::skin_scope_readout(br.ui, "knob", |ui| ui.put(rect, sl));
    br.ui.visuals_mut().slider_trailing_fill = old_fill;
    let (rmb, dbl) = if r.hovered() {
        br.ui.input(|i| {
            (
                i.pointer.button_clicked(egui::PointerButton::Secondary),
                i.pointer
                    .button_double_clicked(egui::PointerButton::Primary),
            )
        })
    } else {
        (false, false)
    };
    // v20 R3: right-click = create automation asset for this param,
    // double-click = Set value (both land via the editor's request
    // channels; the gestures add no state and cost nothing idle).
    if r.secondary_clicked() || rmb {
        if let Some(pp) = br.ui.input(|i| i.pointer.interact_pos()) {
            br.note_ctx(&label, v, pp);
        }
    }
    if r.double_clicked() || dbl {
        br.note_dbl(&label, v);
    }
    let changed = crate::ui::p_changed(&r, before, &mut v);
    if changed {
        unsafe { *value = v.clamp(min, max) };
    }
    // v53: shared kit feedback (design tokens above). `hovered` is captured
    // before on_hover_text moves the response.
    let hovered = r.hovered();
    let unit = br.param_by_label(&label).map_or(0, |k| br.params[k].unit);
    probe_record(&label, r.rect);
    // v396 (ANALOG-S5): the shared knob seam (one renderer for param rows
    // and script sliders) — paint-only, after the gestures.
    knob_seam(br.ui, r.rect, slider_norm(v, min, max, curve <= 0.0 && min > 0.0), &r);
    let _ = r.on_hover_text(kit_tip(&label, v, min, max, unit));
    if hovered {
        br.ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if changed {
        1
    } else {
        0
    }
}

extern "C" fn tr_knob(
    ctx: *mut c_void,
    x: f32,
    y: f32,
    size: f32,
    label: *const c_char,
    value: *mut f32,
    min: f32,
    max: f32,
    curve: f32,
) -> u32 {
    if value.is_null() || !valid_range(min, max) {
        return 0;
    }
    let br = unsafe { &mut *(ctx as *mut Bridge) };
    let d = size.clamp(20.0, 256.0);
    let rect = Rect::from_min_size(br.pos(x, y), Vec2::new(d, d));
    let id = br.ui.id().with(("fxknob", x as i32, y as i32));
    let resp = br.ui.interact(
        rect,
        id,
        Sense::drag()
            .union(Sense::hover())
            // v20 R3: click sense so right/double clicks reach the knob
            // (a plain drag response never sees them).
            .union(Sense::click()),
    );
    let mut v = unsafe { *value };
    {
        let label = cstr(label);
        if resp.secondary_clicked() {
            if let Some(pp) = br.ui.input(|i| i.pointer.interact_pos()) {
                br.note_ctx(&label, v, pp);
            }
        }
        if resp.double_clicked() {
            br.note_dbl(&label, v);
        }
    }
    if resp.dragged() {
        // Vertical drag; full range in ~180 px, log/curve-aware so a nudge
        // moves the same visual distance on log params (freq, Q).
        let n = (norm(v, min, max, curve) - resp.drag_delta().y / 180.0).clamp(0.0, 1.0);
        v = denorm(n, min, max, curve);
        unsafe { *value = v };
    }
    // Draw. v54: the knob chrome is the ONLY theme-blind surface the
    // bridge still painted by hand (sliders/buttons already use
    // ui.visuals()) — resolve it through the kit so a light-themed host
    // gets light knobs and readable captions. Dark values are frozen in
    // kit.rs and pinned byte-for-byte.
    let c = rect.center();
    let rad = d * 0.34;
    let hovered = resp.hovered() || resp.dragged();
    let p = br.ui.painter();
    let kit = Kit::of(br.ui.visuals());
    p.circle_filled(
        c,
        rad,
        if hovered {
            kit.knob_fill_hover
        } else {
            kit.knob_fill
        },
    );
    p.circle_stroke(
        c,
        rad,
        Stroke::new(
            1.2,
            if hovered {
                kit.ring_hover
            } else {
                kit.ring
            },
        ),
    );
    let ang = (std::f32::consts::FRAC_PI_4 * -3.0)
        + norm(v, min, max, curve) * (std::f32::consts::FRAC_PI_4 * 6.0);
    let dir = Vec2::angled(ang + std::f32::consts::FRAC_PI_2);
    p.line_segment(
        [c, c + dir * (rad * 0.92)],
        Stroke::new(1.6, kit.accent),
    );
    let label = cstr(label);
    // v53: caption = script label + the live kit value (accent mono); empty
    // label still paints the value — the knob is never a silent dial.
    // PAINTED via the painter, NOT `ui.put`: a Label put into a strip rect
    // gets justified WRAP layout and collapses to a one-char vertical
    // column (the documented put trap) — and the moved galley also broke
    // the v20 caption-offset pin. `Painter::layout_no_wrap` accepts a
    // LayoutJob directly (it carries its own per-section styles) and the
    // CENTER_TOP anchor at max.y+8 is kept so knobs keep their geometry.
    let unit = br.param_by_label(&label).map_or(0, |k| br.params[k].unit);
    {
        let job = kit_caption(br.ui, &label, v, unit);
        let gal = br.ui.ctx().fonts_mut(|f| f.layout_job(job));
        let top = Pos2::new(c.x - gal.size().x * 0.5, rect.max.y + 8.0);
        p.galley(top, gal, egui::Color32::WHITE);
    }
    if hovered {
        br.ui.ctx().request_repaint();
        br.ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeNorth);
    }
    probe_record(&label, rect);
    let done = resp.dragged() || resp.drag_stopped();
    let _ = resp.on_hover_text(kit_tip(&label, v, min, max, unit));
    if done {
        1
    } else {
        0
    }
}

/// `Ui::put` justifies its widget and switches text to WRAP mode; inside a
/// tight (or zero-sized) rect that stacks single-line widget labels one
/// character per line — a "spectrum" checkbox rendered as an 8-row vertical
/// column of letters. Widget labels are single-line: pin Extend while the
/// put runs, then restore.
fn with_no_wrap<T>(ui: &mut Ui, f: impl FnOnce(&mut Ui) -> T) -> T {
    let prev = ui.style().wrap_mode;
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
    let r = f(ui);
    ui.style_mut().wrap_mode = prev;
    r
}

extern "C" fn tr_button(ctx: *mut c_void, x: f32, y: f32, w: f32, label: *const c_char) -> u32 {
    let br = unsafe { &mut *(ctx as *mut Bridge) };
    let rect = Rect::from_min_size(br.pos(x, y), Vec2::new(w.max(24.0), crate::kit::TB_BTN_H));
    let label = cstr(label);
    let r = with_no_wrap(br.ui, |ui| {
        ui.put(rect, egui::Button::new(crate::kit::chip(label.clone())))
    });
    probe_record(&label, r.rect);
    if r.hovered() {
        br.ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if r.clicked() {
        1
    } else {
        0
    }
}

extern "C" fn tr_checkbox(
    ctx: *mut c_void,
    x: f32,
    y: f32,
    label: *const c_char,
    on: *mut f32,
) -> u32 {
    if on.is_null() {
        return 0;
    }
    let br = unsafe { &mut *(ctx as *mut Bridge) };
    let mut b = unsafe { *on != 0.0 };
    let label = cstr(label);
    // `Ui::put` CENTRES the widget in its rect (centered_and_justified
    // layout), so putting the checkbox in a ZERO-sized rect made the whole
    // widget straddle its anchor: half the label spilled onto the widget to
    // the left and the box floated ~7 px above the row centre — the
    // "checkboxes overlap and are misaligned" report. The strip contract is
    // a TOP-LEFT anchor, like `button`: lay the checkbox out left-to-right,
    // vertically centred, inside a 20 px band starting at (x, y).
    let row = Rect::from_min_size(br.pos(x, y), Vec2::new(320.0, crate::kit::TB_BTN_H));
    let r = with_no_wrap(br.ui, |ui| {
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(row)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
            |ui| ui.add(Checkbox::new(&mut b, label.clone())),
        )
        .inner
    });
    probe_record(&label, r.rect);
    if r.hovered() {
        br.ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if r.changed() {
        unsafe { *on = b as u32 as f32 };
        1
    } else {
        0
    }
}

extern "C" fn tr_get_param(ctx: *mut c_void, k: u32) -> f32 {
    let br = unsafe { &mut *(ctx as *mut Bridge) };
    br.inst.param(k as usize)
}

extern "C" fn tr_set_param(ctx: *mut c_void, k: u32, v: f32) {
    let br = unsafe { &mut *(ctx as *mut Bridge) };
    let k = k as usize;
    // Clamp by the declared range (the auto sliders do it via their bounds;
    // custom GUIs get it for free too), remember it for persistence.
    let v = match br.params.get(k) {
        Some(p) => v.clamp(p.min.min(p.max), p.max.max(p.min)),
        None => v,
    };
    br.inst.set_param(k, v);
    if k < br.params.len() {
        br.pending.push((k, v));
    }
}

extern "C" fn tr_use_wheel(ctx: *mut c_void) {
    // SAFETY: `ctx` is the Bridge `canvas_ui` built for this draw call.
    unsafe { (*ctx.cast::<Bridge>()).wheel_used = true };
}

extern "C" fn tr_picker(
    ctx: *mut c_void,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    label: *const c_char,
    names: *const *const c_char,
    n: u32,
    index: *mut u32,
) -> u32 {
    if names.is_null() || n == 0 || index.is_null() {
        return 0;
    }
    let br = unsafe { &mut *(ctx as *mut Bridge) };
    let names: Vec<String> =
        unsafe { core::slice::from_raw_parts(names, n as usize) }.iter().map(|&s| cstr(s)).collect();
    let label = cstr(label);
    let shown = (unsafe { *index } as usize).min(names.len() - 1);
    let mut idx = shown;
    let slot = br.rect(x, y, w, h);
    let id = Id::new(("fxpicker", x as i32, y as i32));
    // Laid out like the canvas slider: the control, then its caption.
    let r = br
        .ui
        .scope_builder(
            egui::UiBuilder::new()
                .max_rect(slot)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
            |ui| {
                // As wide as a slider; longer names get the room the caption leaves.
                // In a narrow slot the dropdown gives way to its caption, which
                // would otherwise run into the next column. It stays at least
                // as wide as a value box.
                let sp = ui.spacing();
                let (slider_w, gap) = (sp.slider_width, sp.item_spacing.x);
                let chrome = 2.0 * sp.button_padding.x + sp.icon_spacing + sp.icon_width;
                let text_w = |s: &str, style: egui::TextStyle| {
                    let font = style.resolve(ui.style());
                    ui.fonts_mut(|f| f.layout_no_wrap(s.to_owned(), font, Color32::WHITE)).size().x.ceil()
                };
                let widest = names.iter().map(|s| text_w(s, egui::TextStyle::Button)).fold(0.0, f32::max);
                let room = slot.width() - gap - text_w(&label, egui::TextStyle::Body);
                let width = (widest + chrome)
                    .max(slider_w)
                    .min(room.max(crate::kit::FX_VALUE_BOX_W))
                    .min(slot.width());
                // The canvas is dark in both themes, so the caption is light in both.
                let tone = if ui.visuals().dark_mode {
                    ui.visuals().text_color()
                } else {
                    egui::Visuals::dark().text_color()
                };
                let caption = egui::RichText::new(label.as_str()).color(tone);
                captioned_picker(ui, id, width, caption, &names, &mut idx)
            },
        )
        .inner;
    probe_record(&label, r.rect);
    let param = br.param_by_label(&label);
    br.picker_params |= param.and_then(|k| 1u32.checked_shl(k as u32)).unwrap_or(0);
    if r.secondary_clicked() {
        if let (Some(k), Some(at)) = (param, br.ui.input(|i| i.pointer.interact_pos())) {
            br.note_ctx(&label, br.inst.param(k), at);
        }
    }
    if r.hovered() {
        br.ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let _ = r.on_hover_text(format!("{label}: {}\n{PICKER_TIP}", names[shown]));
    if idx == shown {
        return 0;
    }
    *br.picker_echo = Some(format!("{label}: {}", names[idx]));
    unsafe { *index = idx as u32 };
    1
}

/// v1430: this frame's vertical wheel movement in notches, and Ctrl/Cmd.
fn wheel_input(ui: &Ui) -> (f32, bool) {
    let points_per_notch = ui.ctx().options(|o| o.input_options.line_scroll_speed);
    ui.input(|i| {
        let mut notches = 0.0;
        let mut ctrl = i.modifiers.ctrl || i.modifiers.command;
        for e in &i.events {
            if let egui::Event::MouseWheel { unit, delta, modifiers, .. } = e {
                ctrl |= modifiers.ctrl || modifiers.command;
                notches += match unit {
                    egui::MouseWheelUnit::Point => delta.y / points_per_notch,
                    _ => delta.y,
                };
            }
        }
        (notches, ctrl)
    })
}

/// The vtable every frame hands the effect (all trampolines are stateless;
/// `ctx` and `n_params` are filled per frame).
const API_FNS: GuiApiV1 = GuiApiV1 {
    abi: fx::SLOOPER_GUI_HOST_PICKER,
    use_wheel: tr_use_wheel,
    picker: tr_picker,
    ctx: core::ptr::null_mut(),
    line: tr_line,
    polyline: tr_polyline,
    rect_filled: tr_rect_filled,
    rect_stroke: tr_rect_stroke,
    text: tr_text,
    text_width: tr_text_width,
    slider: tr_slider,
    knob: tr_knob,
    button: tr_button,
    checkbox: tr_checkbox,
    get_param: tr_get_param,
    set_param: tr_set_param,
    n_params: 0,
};

// ---------------------------------------------------------------------------
// The window itself
// ---------------------------------------------------------------------------

/// Source text comes from the host, which owns mixer routing. The last
/// nonzero setting belongs to the slot, not to the editor window.
pub(crate) struct SidechainRow<'a> {
    /// `source` with track names spelled out, for the hover.
    pub full: &'a str,
    pub source: &'a str,
    pub last_amount: f32,
}

/// The native effects whose `ext sc` slider IS their sidechain on/off —
/// shared by the editor row and the mixer's per-effect scope (v1276).
pub(crate) fn takes_ext_sc(stem: &str) -> bool {
    matches!(stem, "compressor" | "limiter" | "multiband" | "vfilter" | "delay")
}

#[derive(Clone, Copy)]
enum SidechainAmount {
    Param(usize),
    Duck,
}

impl SidechainAmount {
    fn read(ed: &FxEditor) -> Option<(Self, f32, &'static str)> {
        let label = match ed.stem.as_str() {
            s if takes_ext_sc(s) => "ext sc",
            "vocoder" => "modulator level",
            _ => return ed.inst.sc_duck_amount().map(|v| (Self::Duck, v, "How far the key can push this effect toward dry")),
        };
        let k = ed.desc.params.iter().position(|p| p.label == label && p.min == 0.0 && p.max == 1.0)?;
        let tip = if label == "ext sc" {
            "How much the external key contributes to the detector"
        } else {
            "Level of the key feeding the vocoder's modulator"
        };
        Some((Self::Param(k), ed.inst.param(k), tip))
    }
}

/// A new active amount and the value to remember for the next enable.
pub(crate) struct SidechainEdit {
    pub active: f32,
    pub remember: f32,
    pub duck: bool,
}

fn sidechain_row(ui: &mut Ui, ed: &mut FxEditor, row: SidechainRow<'_>) -> Option<SidechainEdit> {
    let mut edit = None;
    ui.horizontal(|ui| {
        let Some((target, current, tip)) = SidechainAmount::read(ed) else {
            ui.label(crate::kit::chip("Sidechain"))
                .on_hover_text("This script owns its key behavior and does not expose a host amount");
            ui.label(crate::kit::chip(row.source)).on_hover_text(row.full);
            return;
        };
        let current = fx::normalize_sc_duck_amount(current);
        let on = current > 0.0;
        let restore = if on { current } else if row.last_amount > 0.0 { row.last_amount } else { 1.0 };
        let toggle = ui.add(egui::Button::selectable(on, crate::kit::chip(if on { "Sidechain on" } else { "Sidechain off" })))
            .on_hover_text(if on { "Turn off the key without clearing the mixer picks" } else { "Turn on the key at the remembered amount" });
        let mut amount = current * 100.0;
        let drag = ui.add(egui::DragValue::new(&mut amount).range(0.0..=100.0).speed(0.5)
            .prefix("Amount ").suffix(" %").max_decimals(1))
            .on_hover_text(format!("{tip}. Drag or click to enter a percentage; zero turns the key off."));
        // Controls first: even a long list of sources cannot push them out
        // of the default window. The existing horizontal scroll reaches
        // the full list; the label's hover also spells it out.
        ui.label(crate::kit::chip(row.source)).on_hover_text(format!("{} · choose sources in the mixer SC popup", row.full));
        let next = if toggle.clicked() {
            if on { 0.0 } else { restore }
        } else if crate::ui::p_changed(&drag, current * 100.0, &mut amount) {
            amount / 100.0
        } else {
            return;
        };
        if let SidechainAmount::Param(k) = target {
            ed.inst.set_param(k, next);
            ed.pending.push((k, next));
        }
        edit = Some(SidechainEdit {
            active: next,
            remember: if next > 0.0 { next } else { restore },
            duck: matches!(target, SidechainAmount::Duck),
        });
    });
    edit
}

/// Draw the editor BODY (preset strip + parameter surface). v36: the
/// window chrome — floating or docked — belongs to the dock pass / owner
/// in ui.rs. Param changes accumulate in `ed.pending` (and ride the live
/// instance immediately); the caller persists them and any host key edit.
pub(crate) fn body(ui: &mut Ui, ed: &mut FxEditor, sc: Option<SidechainRow<'_>>) -> Option<SidechainEdit> {
    // A scripted canvas can animate; cap it at the app's active paint tier.
    // Plain auto rows do not request repaints (v461).
    if ed.custom.is_some() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(
            crate::ui::PAINT_MS_ACTIVE,
        ));
    }
    // v1046 (card t_e3f1c6f5, UI sweep native-fx-scroll): the WHOLE body
    // (preset strip + auto rows / custom canvas) rides ONE shared
    // `kit::floating_scroll` (law 6, the v505/v512/v596 idiom): below the
    // content's natural size (the strip's ~412 px row, the 150 px slider +
    // label + readout row, the custom canvas' 220 px floor) every control
    // stays reachable through a visible bar; the bars paint ONLY while the
    // content overflows. This replaces the v36 vertical-only auto-grid
    // scroll (the strip + custom canvas had none, and the content floor
    // pinned the float window at ~412x152). The custom canvas height is
    // taken from the viewport BEFORE entering the area (inside it
    // `available_height` is unbounded), minus the strip rows above it and
    // a 2 px margin so an exactly-fitting body never trips the bar.
    let view_h = ui.available_height();
    let salt = ("fxbody-scroll", ed.win);
    // Reserve the floating bar's gutter (the v596 se_body idiom) so the custom
    // canvas (`available_width - 8`) never sizes itself UNDER a vertical bar.
    let body_w = (ui.available_width() - crate::kit::SCROLLBAR_W).max(40.0);
    let mut sidechain_edit = None;
    let out = crate::kit::floating_scroll(
        ui,
        |a| {
            a.id_salt(salt)
                .auto_shrink([false, false])
        },
        |ui| {
            ui.set_max_width(body_w);
            let y0 = ui.cursor().min.y;
            preset_strip(ui, ed);
            if let Some(sc) = sc {
                sidechain_edit = sidechain_row(ui, ed, sc);
            }
            ui.separator();
            if ed.is_custom() {
                // v36: the canvas FOLLOWS THE WINDOW (both axes). The script
                // receives the real size through GuiFrameV1.width/height, so a
                // resizable window is all a well-behaved custom GUI ever needed;
                // the hint height is only the opening floor.
                let hh = ed.size_hint().1;
                let floor = ed.min_canvas().unwrap_or(Vec2::new(220.0, 80.0));
                let h = if view_h.is_finite() {
                    (view_h - (ui.cursor().min.y - y0) - 2.0).clamp(floor.y, 4000.0)
                } else {
                    hh.clamp(floor.y, 4000.0)
                };
                let w = (ui.available_width() - 8.0).max(floor.x);
                canvas_ui(ui, ed, Vec2::new(w, h));
            } else {
                let mut drawn = 0;
                if let Some(canvas) = &ed.custom {
                    // Use the viewport budget, not the ScrollArea content
                    // width: a wide preset row must not stretch the graph.
                    let size = Vec2::new(body_w - 8.0, FxEditor::visualizer_height(canvas));
                    drawn = canvas_ui(ui, ed, size);
                }
                auto_ui(ui, ed, drawn);
            }
        },
    );
    // Published for the v1046 pin: (content size, viewport size).
    ui.ctx().data_mut(|d| {
        d.insert_temp(
            egui::Id::new(FX_SCROLL_EXTENT),
            (out.content_size, out.inner_rect.size()),
        )
    });
    sidechain_edit
}

/// v1046: the preset strip's natural row width (398.5 px measured) plus the
/// solid-bar band: the opening width floor so the default window shows NO bar.
pub(crate) const FX_BODY_MIN_W: f32 = 412.0;
/// v1046: the native FX editor body's published scroll extent key.
pub(crate) const FX_SCROLL_EXTENT: &str = "fx_scroll_extent";

// ---------------------------------------------------------------------------
// User preset strip
// ---------------------------------------------------------------------------
//
// One row on every effect editor (auto and custom alike): pick a saved
// preset, load it, save the current settings, or delete. Files live in
// `<fx_dir>/user presets/` as `{stem}-{name}.json` (format + folder in
// fx.rs); the strip only ever lists files owned by this plugin's stem.

fn preset_strip(ui: &mut Ui, ed: &mut FxEditor) {
    ui.horizontal(|ui| {
        // v307 (THEME-4): `fx.preset_label` folds the caption — the combo's
        // own text ("select…" / "— none saved —") and the Save/Delete
        // hovers still name what the row is.
        if crate::theme::surface_bool("fx.preset_label", true) {
            ui.label(crate::kit::dialog_note("user preset"));
        }
        let status = if ed.preset_list.is_empty() {
            "— none saved —".to_string()
        } else {
            ed.preset_sel
                .and_then(|i| ed.preset_list.get(i).cloned())
                .unwrap_or_else(|| String::from("select…"))
        };
        // With zero presets the picker is disabled and says why.
        let has_presets = !ed.preset_list.is_empty();
        let cb = ComboBox::from_id_salt("fx_user_preset")
            .selected_text(status)
            .width(150.0);
        ui.add_enabled_ui(has_presets, |ui| {
            // v3170: the open list has a search box; a row keeps its place in
            // `preset_list`, whatever the search leaves of the others.
            let rows = crate::kit::searchable(|ui, find| {
                // Snapshot the names: the closure must not hold a borrow of
                // `ed` while `load_user_preset` mutably borrows it.
                let names: Vec<String> = ed.preset_list.to_vec();
                for (i, name) in names.iter().enumerate() {
                    if find.shows(name)
                        && ui
                            .selectable_value(&mut ed.preset_sel, Some(i), name)
                            .clicked()
                    {
                        // Clicking even the selected row reapplies it after edits.
                        ed.load_user_preset(name);
                        ui.close();
                    }
                }
            });
            cb.show_ui(ui, rows);
        });
        // v1065 (card t_747a4ba4, UI sweep native-fx-style, law 6/7): the name
        // box is the shared `kit::dialog_field` (13 px like the hosted
        // PARAMETERS preset bar and every dialog box). It was a Small-font
        // twin: the typed text painted 9 px while its own hint painted 13 px.
        crate::kit::dialog_field(ui, &mut ed.preset_name, 110.0, false, Some("new preset name"));
        if ui
            .button(crate::kit::chip("Save"))
            .on_hover_text("save current settings as a new preset")
            .clicked()
        {
            let name = std::mem::take(&mut ed.preset_name);
            ed.save_user_preset(&name);
        }
        // Keep Delete hoverable; without a selection it explains what to do.
        let have_sel = ed.preset_sel.is_some();
        if ui
            // v1065: the destructive slot wears the kit DESTROY identity,
            // exactly like presetbar's in-picker delete (v181 TS-025 R6 —
            // twins must not drift). 4.31:1 on the 60-gray button fill.
            .button(crate::kit::chip("Delete").color(crate::kit::active_palette().destroy))
            .on_hover_text(if have_sel {
                "delete the selected preset file"
            } else {
                "pick a preset to delete first"
            })
            .clicked()
        {
            if have_sel {
                // index-safe: `have_sel` guarantees a valid `preset_sel`
                let n = ed.preset_list[ed.preset_sel.unwrap()].clone();
                ed.delete_user_preset(&n);
            } else {
                ed.preset_msg = "pick a preset to delete first".into();
            }
        }
    });
    // v0.13: built-in presets no longer live in a separate row — they are
    // seeded into the user-preset folder (fx::seed_builtin_presets) and
    // arrive in the very combo above, load/save/delete like any preset.
    if !ed.preset_msg.is_empty() {
        ui.label(crate::kit::dialog_note(&ed.preset_msg));
    }
}

impl FxEditor {
    fn refresh_presets(&mut self) {
        self.preset_list = fx::list_user_presets(&self.fx_dir, &self.stem);
        if let Some(i) = self.preset_sel {
            if i >= self.preset_list.len() {
                self.preset_sel = None;
            }
        }
    }

    /// Snapshot every param (label → live value) and write the JSON file.
    /// Overwriting an existing name is intentional (it's what "save" means
    /// to everyone else's muscle memory too).
    pub fn save_user_preset(&mut self, raw_name: &str) {
        let name = fx::sanitize_preset_name(raw_name);
        if raw_name.trim().is_empty() {
            self.preset_msg = "type a preset name first".into();
            return;
        }
        let params: Vec<(String, f32)> = self
            .desc
            .params
            .iter()
            .enumerate()
            .map(|(k, p)| (p.label.clone(), self.inst.param(k)))
            .collect();
        match fx::preset_to_json(&self.stem, &name, &params).and_then(|j| {
            std::fs::create_dir_all(fx::user_presets_dir(&self.fx_dir))
                .map_err(|e| format!("could not create preset folder: {e}"))?;
            std::fs::write(fx::user_preset_path(&self.fx_dir, &self.stem, &name), j)
                .map_err(|e| format!("could not write preset: {e}"))
        }) {
            Ok(()) => {
                self.refresh_presets();
                self.preset_sel = self.preset_list.iter().position(|n| *n == name);
                self.preset_msg = format!("saved '{name}' to user presets");
            }
            Err(e) => self.preset_msg = e,
        }
    }

    pub fn load_user_preset(&mut self, name: &str) {
        let path = fx::user_preset_path(&self.fx_dir, &self.stem, name);
        let pairs = match std::fs::read_to_string(&path)
            .map_err(|e| format!("could not read preset: {e}"))
            .and_then(|t| fx::preset_from_json(&t))
        {
            Ok(p) => p,
            Err(e) => {
                self.preset_msg = e;
                return;
            }
        };
        // v128: the apply loops moved to `fx::apply_preset_pairs` — the MCP
        // plugin.preset.load runs the SAME code through the ui.rs seam
        // (one loader, v59 doctrine). The `applied` count keeps its old
        // meaning: positional hits (label matches refine, never count).
        let applied_list = fx::apply_preset_pairs(&self.inst, &self.desc, &pairs);
        self.pending.extend(applied_list.iter().copied());
        let applied = pairs
            .iter()
            .enumerate()
            .filter(|(i, _)| self.desc.params.get(*i).is_some())
            .count();
        self.preset_msg = if applied == 0 {
            format!("preset '{name}' has no matching parameters")
        } else {
            format!("loaded preset '{name}' ({applied} params)")
        };
    }

    pub fn delete_user_preset(&mut self, name: &str) {
        match fx::delete_user_preset(&self.fx_dir, &self.stem, name) {
            Ok(()) => {
                self.refresh_presets();
                self.preset_sel = None;
                self.preset_msg = format!("deleted preset '{name}'");
            }
            Err(e) => self.preset_msg = e,
        }
    }
}

/// Draw either script canvas through the same frame and ABI bridge. Returns
/// the params it drew a picker for, one bit each.
fn canvas_ui(ui: &mut Ui, ed: &mut FxEditor, size: Vec2) -> u32 {
    let custom = ed.custom.as_ref().expect("canvas_ui requires a script canvas");
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, 3.0, KIT_BG);
    ui.painter().rect_stroke(
        rect,
        3.0,
        Stroke::new(1.0, KIT_EDGE),
        StrokeKind::Inside,
    );

    // Frame bookkeeping.
    let now = ed.t0.elapsed().as_secs_f64();
    let dt = (now - ed.last).clamp(0.0, 0.1);
    ed.last = now;
    ed.frame_no += 1;
    let ptr = ui.input(|i| {
        (
            i.pointer.interact_pos(),
            i.pointer.any_down(),
            i.pointer.button_down(egui::PointerButton::Primary),
            i.pointer.button_pressed(egui::PointerButton::Primary),
            i.pointer.button_released(egui::PointerButton::Primary),
        )
    });
    let inside = if custom.gui.is_visualizer() {
        // A scrolled-out or covered graph cannot see pointer gestures on
        // the host rows or window behind it.
        response.contains_pointer()
    } else {
        // A click in an open dropdown list or in a window stacked over this
        // one is not a click on the canvas below. A held button belongs to
        // whatever it went down on.
        let origin = ui.input(|i| i.pointer.press_origin());
        ptr.0.is_some_and(|p| {
            rect.contains(p) && ui.ctx().layer_id_at(origin.unwrap_or(p)) == Some(ui.layer_id())
        })
    };
    let (mx, my) = ptr
        .0
        .map(|p| (p.x - rect.min.x, p.y - rect.min.y))
        .unwrap_or((0.0, 0.0));
    // v1430: the wheel follows the layer under the pointer, so a window
    // stacked over the canvas keeps it (the v385 rule).
    let wheel_here = ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| {
        ui.clip_rect().intersect(rect).contains(p)
            && ui.ctx().layer_id_at(p) == Some(ui.layer_id())
    });
    let (wheel, ctrl) = if wheel_here { wheel_input(ui) } else { (0.0, false) };
    // The canvas hears the release of its own presses only, also when
    // another window is under the pointer by then.
    ed.held |= inside && ptr.3;
    let released = ed.held && ptr.4 && ptr.0.is_some_and(|p| rect.contains(p));
    ed.held &= ptr.2;
    let frame = GuiFrameV1 {
        width: rect.width(),
        height: rect.height(),
        mouse_x: mx,
        mouse_y: my,
        mouse_inside: inside as u32,
        mouse_down: (inside && ptr.2) as u32,
        mouse_pressed: (inside && ptr.3) as u32,
        mouse_released: released as u32,
        time: now,
        dt,
        frame: ed.frame_no,
        sample_rate: ed.inst.sample_rate(),
        wheel,
        ctrl: ctrl as u32,
    };

    // v1046: the script draws into a CHILD ui fenced to the canvas rect —
    // `ui.put` widgets whose label text outgrows their slot (autopan's
    // "host 0 free / 1 song") would otherwise stretch the enclosing scroll
    // body past the canvas and paint a bar with nothing to reach. Overflow
    // is clipped at the canvas edge (it already was, by the window).
    let mut canvas = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("fxcanvas", ed.win))
            .max_rect(rect)
            .layout(*ui.layout()),
    );
    canvas.set_clip_rect(rect.intersect(ui.clip_rect()));
    let mut bridge = Bridge {
        ui: &mut canvas,
        base: rect.min,
        inst: &ed.inst,
        params: &ed.desc.params,
        pending: &mut ed.pending,
        ctx_out: &mut ed.ctx_menu,
        dbl_out: &mut ed.dbl_set,
        wheel_used: false,
        picker_echo: &mut ed.picker_echo,
        picker_params: 0,
    };
    let mut api = API_FNS;
    api.n_params = ed.inst.n_params() as u32;
    api.ctx = &mut bridge as *mut Bridge as *mut c_void;
    unsafe {
        custom
            .gui
            .draw(custom.gs, ed.inst.state_ptr(), &frame, &api)
    };
    let drawn = bridge.picker_params;
    // A used wheel stops here: the enclosing scroll body reads it after this.
    if bridge.wheel_used && wheel != 0.0 {
        ui.input_mut(|i| {
            i.events.retain(|e| !matches!(e, egui::Event::MouseWheel { .. }));
            i.smooth_scroll_delta = Vec2::ZERO;
        });
        ed.wheel_claimed = true;
    }
    drawn
}

/// The default editor: label | slider | value, one row per param. `drawn`
/// has a bit for each param the canvas above already shows as a picker.
fn auto_ui(ui: &mut Ui, ed: &mut FxEditor, drawn: u32) {
    // v1034 (card t_11da752f, UI sweep native-fx-header): the header was
    // FOUR stacked bands above the first slider — preset strip, separator,
    // description caption, SECOND separator. The caption stays under the
    // strip's separator (inside the scroll body, so it never pins vertical
    // space at the 240x140 floor — merging it INTO the strip row was
    // measured +9 px: the 2-line caption wraps to 3 in the narrower row)
    // and the redundant second separator retires: the weak caption already
    // reads as a header line (v594/v1008/v1011 family: stacked separators
    // retire with the rows they bracketed).
    if let Some(d) = ed.desc.description.as_deref() {
        ui.label(crate::kit::dialog_note(d));
    }
    if ed.desc.params.is_empty() {
        ui.label(RichText::new("This effect has no parameters.").weak());
        return;
    }
    // v74: rows stack through the SHARED renderer — the very same
    // `param_row` the hosted PARAMETERS window drives, so stock and
    // hosted params are pixel- and format-identical (the retired
    // 3-column grid was forked chrome). Tier-6 ABI v4 semantics are
    // unchanged: enum params pick, step params snap, units ride the
    // readout; v1..v3 scripts declare neither and render as plain
    // sliders.
    // v3450: each parameter stacks a control and its small readout.
    // Recover the extra text height from those two gaps, not the window.
    let gap = &mut ui.spacing_mut().item_spacing.y;
    *gap = gap.min(0.5);
    for (k, p) in ed.desc.params.iter().enumerate() {
        if 1u32.checked_shl(k as u32).is_some_and(|bit| drawn & bit != 0) {
            continue;
        }
        let mut v = ed.inst.param(k);
        let before = v;
        let spec = ParamRowSpec {
            label: &p.label,
            v_min: p.min,
            v_max: p.max,
            disp_min: p.min,
            disp_max: p.max,
            unit: p.unit,
            raw_unit: "",
            // Same log rule the pre-v74 auto grid used.
            log_scale: p.min > 0.0 && p.max / p.min > 50.0,
            step: p.step,
            labels: &p.labels,
            floor: p.floor,
            gestures: true,
            echo_hint: "",
            gesture_note: "",
        };
        let out = param_row(ui, ui.id().with(("fxauto-row", k)), &spec, &mut v);
        // v0.15/v53: right-click hands the request to the UI layer (Set
        // value / Create automation asset), double-click opens the
        // inline value box — for ANY param kind.
        if out.secondary {
            if let Some(pp) = ui.input(|i| i.pointer.interact_pos()) {
                ed.ctx_menu = Some((k, v, pp));
            }
        }
        if out.dbl {
            ed.dbl_set = Some((k, v));
        }
        if crate::ui::p_changed(&out.r, before, &mut v) {
            ed.inst.set_param(k, v);
            ed.pending.push((k, v));
            if !p.labels.is_empty() {
                ed.picker_echo = Some(format!("{}: {}", p.label, out.readout));
            }
        }
    }
}

/// Tier-6: short readout suffix for `ParamMetaV1::unit` codes.
fn unit_suffix(unit: u32) -> &'static str {
    match unit {
        1 => " %",
        2 => " dB",
        3 => " Hz",
        4 => " ms",
        5 => " st",
        6 => " beats",
        7 => "x",
        8 => " smp",
        9 => " s",
        _ => "",
    }
}

#[cfg(test)]
mod drop_order_tests {
    /// ROOT-CAUSE PIN for the v20_fx "corrupted size vs. prev_size" abort
    /// class (valgrind 2026-11-13, ubuntu-24.04): Rust drops struct fields
    /// in DECLARATION order, and the script's `gui_destroy` legitimately
    /// touches the effect-instance state (ABI: "the instance must still
    /// be alive"). So the `custom` guard MUST stay declared above `inst`
    /// — the old order freed the instance state via `fns.destroy` just
    /// before `gui_destroy` wrote 4 bytes into it (heap-metadata-safe
    /// until the layout turns it into a SIGABRT: that is why this class
    /// surfaced only as CI-runner/layout-dependent aborts). This pin
    /// kills any field "cleanup reorder".
    #[test]
    fn v20_fx_editor_drop_order_is_pinned() {
        let src = include_str!("fxgui.rs");
        let s = src
            .find("pub struct FxEditor {")
            .expect("FxEditor struct gone");
        let body = &src[s..s + src[s..].find("\n}").unwrap()];
        let c = body
            .find(concat!("custom: Option<", "Custom>"))
            .expect("custom field missing/reordered out of the struct");
        let i = body
            .find(concat!("inst: Arc<fx::Ins", "tance>"))
            .expect("inst field missing/reordered out of the struct");
        assert!(
            c < i,
            "DECLARATION ORDER IS LOAD-BEARING: custom (gui.destroy) must \
             drop BEFORE inst (fns.destroy) — found custom@{c} vs inst@{i}"
        );
        assert!(
            body.contains("LOAD-BEARING"),
            "the warning comment must survive (it is the only in-code \
             explanation of WHY the order matters)"
        );
    }
}

#[cfg(test)]
mod v461_repaint_tests {
    use super::*;

    /// `body()` used to call a bare `request_repaint()` every frame (repaint
    /// delay 0 = uncapped redraw while any effect editor is open, measured
    /// for BOTH flavours). Now: the auto slider grid requests nothing
    /// (input wakes the loop itself), a custom GUI asks for the app's
    /// active paint tier. Sabotage: restore the bare call and both asserts
    /// go red (delay 0).
    #[test]
    fn v461_fx_editor_body_repaint_is_capped() {
        if !fx::rustc_available() {
            eprintln!("skipping: rustc not on PATH");
            return;
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("effects");
        for (stem, want_custom) in [("chorus", false), ("autopan", true)] {
            let dir = std::env::temp_dir().join(format!("v461rp-{}-{stem}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::copy(root.join(format!("{stem}.rs")), dir.join(format!("{stem}.rs"))).unwrap();
            let mut reg = fx::Registry::open(dir.clone());
            reg.rescan();
            let desc = reg.desc(stem).expect("desc").clone();
            let inst = reg.create_instance(stem, 48_000.0, &[]).expect("instance");
            let gui = reg.gui(stem);
            let mut ed = FxEditor::new(0, 0, stem.into(), desc, inst, gui, 48_000.0, dir.clone());
            assert_eq!(ed.is_custom(), want_custom, "{stem} flavour");
            let ctx = egui::Context::default();
            for k in 0..6 {
                let raw = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 700.0),
                    )),
                    time: Some(k as f64 * 0.5),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(raw, |ui| { body(ui, &mut ed, None); });
                out.textures_delta.clear();
                let delay = out
                    .viewport_output
                    .get(&egui::ViewportId::ROOT)
                    .map(|v| v.repaint_delay)
                    .expect("root viewport output");
                if k < 2 {
                    // frames 0-1 carry egui's own first-layout relayout requests
                    continue;
                }
                if want_custom {
                    // egui reports the REMAINING wait (<= the requested tier),
                    // so assert a bounded, non-zero delay, never equality.
                    assert!(
                        delay > std::time::Duration::ZERO
                            && delay <= std::time::Duration::from_millis(crate::ui::PAINT_MS_ACTIVE),
                        "{stem}: a custom GUI repaints within the active paint tier, not uncapped (delay {delay:?})"
                    );
                } else {
                    assert!(
                        delay >= std::time::Duration::from_secs(1),
                        "{stem}: the auto slider grid must not request repaints (delay {delay:?})"
                    );
                }
            }
            drop(ed);
            drop(reg);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

#[cfg(test)]
mod convolver_tests {
    use super::*;

    #[test]
    fn v998_convolver_generic_editor_preserves_params() {
        let stem = "convolver";
        let dir = std::env::temp_dir().join(format!("v998fx-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("convolver.rs"), include_str!("../effects/convolver.rs")).unwrap();
        let mut reg = fx::Registry::open(dir.clone());
        reg.rescan();
        let desc = reg.desc(stem).expect("bundled Convolver must load").clone();
        let saved = [3.0, 0.25, 1.5, 8000.0];
        let prior_dir = std::env::var_os("SLOOPER_IMPULSES_DIR");
        std::env::set_var("SLOOPER_IMPULSES_DIR", dir.join("impulses"));
        let inst = reg.create_instance(stem, 48_000.0, &saved);
        match prior_dir {
            Some(path) => std::env::set_var("SLOOPER_IMPULSES_DIR", path),
            None => std::env::remove_var("SLOOPER_IMPULSES_DIR"),
        }
        let inst = inst.expect("Convolver instance");
        let viz = inst.editor_gui().expect("Convolver must export its inline visualizer");
        assert!(viz.is_visualizer(), "Convolver must not replace its generic controls");
        let mut ed = FxEditor::new(0, 0, stem.into(), desc, inst, Some(viz), 48_000.0, dir.clone());
        let ctx = egui::Context::default();
        let mut time = 0.0;
        let mut frame = |ed: &mut FxEditor, events| {
            time += 1.0 / 60.0;
            KIT_PROBE.lock().unwrap().borrow_mut().clear();
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(600.0, 560.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| { body(ui, ed, None); });
            out.textures_delta.clear();
        };
        frame(&mut ed, vec![]);
        frame(&mut ed, vec![]);
        let rows = KIT_PROBE.lock().unwrap().borrow().clone();
        let labels: Vec<_> = rows.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(labels, ["impulse", "mix", "gain", "damp Hz"]);
        assert!(ed.pending.is_empty(), "opening the editor must not rewrite saved values");
        for (k, value) in saved.into_iter().enumerate() {
            assert_eq!(ed.inst.param(k), value);
        }

        let mix = rows[1].1;
        let pos = egui::pos2(mix.min.x + 80.0, mix.center().y);
        for pressed in [true, false] {
            frame(&mut ed, vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
                pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
            }]);
        }
        let mix = ed.inst.param(1);
        assert!(mix > saved[1], "pointer input must edit the generic mix slider");
        assert_eq!(ed.pending.last(), Some(&(1, mix)), "edited value must reach the persistence queue");
        for k in [0, 2, 3] {
            assert_eq!(ed.inst.param(k), saved[k]);
        }
        KIT_PROBE.lock().unwrap().borrow_mut().clear();
        drop(ed);
        drop(reg);
        let _ = std::fs::remove_dir_all(&dir); // mapped DLL may outlive the test
    }
}

#[cfg(test)]
mod preset_name_tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("v132fxgui-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// v132 (t_09676c12): saving a punctuation-only name must NEVER produce
    /// an orphaned `{stem}-.json`, and the two echoes must never announce a
    /// name that cannot be listed. The fx sanitizer folds an empty result to
    /// "preset" (fallback since d6ce3e0 — which is why the card's site is
    /// structurally dead), and `list_user_presets` filters empty tails; this
    /// pin locks the whole symptom contract on the REAL editor seam:
    /// blank → refused ("type a preset name first", no file), punctuation →
    /// saved under the fallback name, listed, echo names it. Already GREEN
    /// pre-fix (regression net for the already-fixed half); sabotage-prove =
    /// delete the fx empty-fallback and this pin goes red.
    #[test]
    fn v132_save_preset_punctuation_name_never_orphans() {
        if !fx::rustc_available() {
            eprintln!("skipping: rustc not on PATH");
            return;
        }
        let dir = temp_dir("fallback");
        std::fs::write(
            dir.join("space_echo.rs"),
            include_str!("../effects/space_echo.rs"),
        )
        .unwrap();
        let mut reg = fx::Registry::open(dir.clone());
        reg.rescan();
        let desc = reg.desc("space_echo").expect("space_echo desc").clone();
        let inst = reg
            .create_instance("space_echo", 48_000.0, &[])
            .expect("space_echo instance");
        let mut ed = FxEditor::new(
            0,
            0,
            "space_echo".into(),
            desc,
            inst,
            None,
            48_000.0,
            dir.clone(),
        );

        // Blank input: refused as a name; nothing on disk.
        ed.save_user_preset("   ");
        assert!(
            ed.preset_msg.contains("type a preset name first"),
            "{}",
            ed.preset_msg
        );
        assert!(
            !fx::user_presets_dir(&dir).join("space_echo-.json").exists(),
            "blank save must write nothing"
        );

        // Punctuation-only: saved under the fallback name, never the orphan.
        ed.save_user_preset("!!!");
        assert!(
            ed.preset_msg.contains("saved 'preset'"),
            "echo must announce a listable name, got {:?}",
            ed.preset_msg
        );
        let presets = fx::user_presets_dir(&dir);
        assert!(
            !presets.join("space_echo-.json").exists(),
            "orphaned preset file written: {:?}",
            std::fs::read_dir(&presets)
                .map(|rd| rd.flatten().map(|e| e.file_name()).collect::<Vec<_>>())
        );
        assert!(
            presets.join("space_echo-preset.json").exists(),
            "fallback-named file missing"
        );
        assert!(
            ed.preset_list.iter().any(|n| n == "preset"),
            "saved preset must be listable: {:?}",
            ed.preset_list
        );
        drop(ed);
        drop(reg);
        // Mapped libs outlive the process (never dlclosed); removal is
        // best-effort, same policy as the fx.rs compile tests.
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod v550_tests {
    use super::*;

    fn pd(label: &str) -> ParamDesc {
        ParamDesc {
            label: label.into(),
            min: 0.0,
            max: 1.0,
            default: 0.0,
            unit: 0,
            step: 0.0,
            labels: vec![],
            floor: false,
        }
    }

    /// The pre-v550 allocating form, kept here as the behavior oracle.
    fn old_form(params: &[ParamDesc], label: &str) -> Option<usize> {
        if label.is_empty() {
            return None;
        }
        params
            .iter()
            .position(|p| p.label == label)
            .or_else(|| {
                params.iter().position(|p| {
                    !p.label.is_empty() && label.starts_with(&format!("{} ", p.label))
                })
            })
    }

    /// v550: the alloc-free label router answers exactly like the
    /// `format!`-per-param form for exact / decorated / near-miss labels.
    #[test]
    fn v550_label_param_index_matches_alloc_form() {
        let params: Vec<ParamDesc> = ["time", "feedback", "", "tone", "time2", "B1 Q"]
            .iter()
            .map(|l| pd(l))
            .collect();
        for label in [
            "time", "time 240ms", "time  x", "timex", "tim", "", " ", "feedback 0.5", "feedbac",
            "tone ", "tone", "time2", "time2 9", "B1 Q 0.7", "B1", "B1 ", "zzz", "time\t1",
        ] {
            assert_eq!(
                label_param_index(&params, label),
                old_form(&params, label),
                "label {label:?}"
            );
        }
        assert_eq!(label_param_index(&params, "time 240ms"), Some(0));
        assert_eq!(label_param_index(&params, "time2 9"), Some(4));
        assert_eq!(label_param_index(&params, "timex"), None);
    }
}

#[cfg(test)]
mod v1215_level_history_canvas_tests {
    include!("fx/v1215_level_history_canvas_tests.inc");
}

#[cfg(test)]
mod v1430_old_host_tests {
    use super::*;

    extern "C" fn must_not_run(_ctx: *mut c_void) {
        panic!("an old host has no use_wheel entry");
    }

    /// A script built against the new header, run by a host that predates it,
    /// must not reach for the appended fields.
    #[test]
    fn v1430_wheel_helpers_stay_off_an_older_host() {
        let frame = GuiFrameV1 {
            width: 1.0,
            height: 1.0,
            mouse_x: 0.0,
            mouse_y: 0.0,
            mouse_inside: 0,
            mouse_down: 0,
            mouse_pressed: 0,
            mouse_released: 0,
            time: 0.0,
            dt: 0.0,
            frame: 1,
            sample_rate: 48_000.0,
            wheel: 1.0,
            ctrl: 1,
        };
        let mut api = API_FNS;
        assert_eq!(unsafe { fx::gui_wheel(&frame, &api) }, (1.0, true));
        api.abi = fx::GUI_ABI_VERSION;
        api.use_wheel = must_not_run;
        assert_eq!(unsafe { fx::gui_wheel(&frame, &api) }, (0.0, false));
        unsafe { fx::gui_use_wheel(&api) };
    }
}

#[cfg(test)]
mod v2020_old_host_tests {
    use super::*;

    extern "C" fn must_not_run(
        _: *mut c_void, _: f32, _: f32, _: f32, _: f32, _: *const c_char,
        _: *const *const c_char, _: u32, _: *mut u32,
    ) -> u32 {
        panic!("an old host has no picker entry");
    }

    /// Stands in for the old host's slider: the user drags it to 1.6.
    extern "C" fn drag_to_1_6(
        _: *mut c_void, _: f32, _: f32, _: f32, _: f32, _: *const c_char,
        value: *mut f32, min: f32, max: f32, _: f32,
    ) -> u32 {
        assert_eq!((min, max), (0.0, 2.0));
        unsafe { *value = 1.6 };
        1
    }

    /// A script built against the new header still works on an older host:
    /// the picker becomes a slider over the choices.
    #[test]
    fn v2020_picker_helper_falls_back_on_an_older_host() {
        let names = [c"a".as_ptr(), c"b".as_ptr(), c"c".as_ptr()];
        let mut api = API_FNS;
        api.abi = fx::SLOOPER_GUI_HOST_PICKER - 1;
        api.picker = must_not_run;
        api.slider = drag_to_1_6;
        let slot = [0.0, 0.0, 100.0, 24.0];
        let pick = |from| unsafe { fx::gui_picker(&api, slot, c"mode", &names, from) };
        assert_eq!(pick(0), Some(2));
        assert_eq!(pick(2), None, "the same choice is not a change");
        assert_eq!(unsafe { fx::gui_picker(&api, slot, c"mode", &[], 0) }, None);
    }
}
