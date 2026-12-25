    /// A probe script that publishes what its canvas saw through params:
    /// wheel total, this frame's wheel and Ctrl, and
    /// a switch that makes it claim the wheel. `entry` picks the full custom
    /// editor or the inline visualizer.
    fn v1430_probe_src(entry: &str, params: usize) -> String {
        let extra: String = (4..params)
            .map(|k| format!("p(c\"row {k}\", 0.0),\n"))
            .collect();
        format!(
            r#"include!("effect_api.rs");
const fn p(label: &core::ffi::CStr, default: f32) -> EffectParamV1 {{
    EffectParamV1 {{ label: label.as_ptr(), min: -100.0, max: 100.0, default }}
}}
static PARAMS: [EffectParamV1; {params}] = [
    p(c"total", 0.0), p(c"now", 0.0), p(c"ctrl", 0.0), p(c"claim", 0.0),
    {extra}
];
static DESC: EffectInfoV1 = EffectInfoV1 {{
    abi: SLOOPER_EFFECT_ABI, name: c"Wheel probe".as_ptr(), author: core::ptr::null(),
    description: core::ptr::null(), n_params: {params}, params: PARAMS.as_ptr(),
    create, destroy, set_param, process,
}};
extern "C" fn create(_sr: f64) -> *mut core::ffi::c_void {{ 8 as *mut core::ffi::c_void }}
extern "C" fn destroy(_s: *mut core::ffi::c_void) {{}}
extern "C" fn set_param(_s: *mut core::ffi::c_void, _k: u32, _v: f32) {{}}
extern "C" fn process(_s: *mut core::ffi::c_void, x: f32) -> f32 {{ x }}
#[no_mangle]
pub extern "C" fn slooper_effect() -> *const EffectInfoV1 {{ &DESC }}
extern "C" fn gcreate(_sr: f64) -> *mut core::ffi::c_void {{ 8 as *mut core::ffi::c_void }}
extern "C" fn gdraw(_g: *mut core::ffi::c_void, _s: *mut core::ffi::c_void,
    f: *const GuiFrameV1, a: *const GuiApiV1) {{
    unsafe {{
        let api = &*a;
        (api.text)(api.ctx, (*f).width * 0.5, 20.0, 12.0, 1, 1.0, 1.0, 1.0, 1.0,
            c"wheel-probe".as_ptr());
        let (wheel, ctrl) = gui_wheel(f, a);
        (api.set_param)(api.ctx, 1, wheel);
        (api.set_param)(api.ctx, 2, if ctrl {{ 1.0 }} else {{ 0.0 }});
        if wheel != 0.0 {{
            (api.set_param)(api.ctx, 0, (api.get_param)(api.ctx, 0) + wheel);
            if (api.get_param)(api.ctx, 3) > 0.5 {{
                gui_use_wheel(a);
            }}
        }}
    }}
}}
extern "C" fn gdestroy(_g: *mut core::ffi::c_void) {{}}
static GUI: EffectGuiV1 = EffectGuiV1 {{
    abi: SLOOPER_EFFECT_GUI_ABI, want_width: 420.0, want_height: 520.0,
    create: gcreate, draw: gdraw, destroy: gdestroy,
}};
#[no_mangle]
pub extern "C" fn {entry}() -> *const EffectGuiV1 {{ &GUI }}
"#
        )
    }

    fn v1430_open(tag: &str, entry: &str, params: usize) -> (App, egui::Context) {
        let mut app = headless_app(tag);
        let ctx = egui::Context::default();
        clear_canvas(&mut app);
        let dir = app.fx_registry.dir().to_path_buf();
        std::fs::write(dir.join("wheelprobe.rs"), v1430_probe_src(entry, params)).unwrap();
        app.rescan_fx();
        let errors: Vec<_> = app.fx_registry.items().iter()
            .filter(|i| i.stem == "wheelprobe").map(|i| i.error.clone()).collect();
        assert_eq!(errors, vec![None], "probe script loads");
        app.add_fx_script(0, "wheelprobe");
        frame(&mut app, &ctx, vec![]);
        app.open_fx_editor(0, 0);
        for _ in 0..6 {
            frame(&mut app, &ctx, vec![]);
        }
        (app, ctx)
    }

    fn v1430_seen(app: &App) -> (f32, f32, f32) {
        let i = &app.fx_editor.as_ref().expect("editor open").inst;
        (i.param(0), i.param(1), i.param(2))
    }

    fn v1430_canvas(app: &mut App, ctx: &egui::Context) -> egui::Pos2 {
        let r = galley_at(app, ctx, "wheel-probe").expect("probe canvas paints");
        r.center() + egui::vec2(0.0, 40.0)
    }

    /// `(wheel, ctrl)` the script sees while Ctrl is held with no wheel.
    fn v1430_held_ctrl(app: &mut App, ctx: &egui::Context, at: egui::Pos2) -> (f32, f32) {
        let held = egui::Event::ModifiersChanged(egui::Modifiers::COMMAND);
        frame(app, ctx, vec![held, moved(at)]);
        let seen = v1430_seen(app);
        frame(app, ctx, vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
        (seen.1, seen.2)
    }

    /// One wheel notch with the pointer resting at `at`.
    fn v1430_wheel(app: &mut App, ctx: &egui::Context, at: egui::Pos2, up: f32, ctrl: bool) {
        let modifiers = egui::Modifiers { ctrl, command: ctrl, ..Default::default() };
        frame(app, ctx, vec![moved(at)]);
        frame(app, ctx, vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, up),
            phase: egui::TouchPhase::Move,
            modifiers,
        }]);
    }

    #[test]
    fn v1430_wheel_and_ctrl_reach_the_canvas_only_under_the_pointer() {
        if !fx::rustc_available() {
            return;
        }
        for entry in ["slooper_effect_gui", "slooper_effect_viz"] {
            let (mut app, ctx) = v1430_open("v1430-deliver", entry, 4);
            let at = v1430_canvas(&mut app, &ctx);
            let off = egui::pos2(8.0, 845.0);
            assert_eq!(v1430_held_ctrl(&mut app, &ctx, at), (0.0, 1.0), "{entry}: Ctrl held");
            assert_eq!(v1430_held_ctrl(&mut app, &ctx, off), (0.0, 0.0), "{entry}: Ctrl off canvas");
            v1430_wheel(&mut app, &ctx, at, 1.0, false);
            assert_eq!(v1430_seen(&app), (1.0, 1.0, 0.0), "{entry}: one notch up");
            frame(&mut app, &ctx, vec![]);
            assert_eq!(v1430_seen(&app).1, 0.0, "{entry}: no wheel event, no delta");
            v1430_wheel(&mut app, &ctx, at, -1.0, true);
            assert_eq!(v1430_seen(&app), (0.0, -1.0, 1.0), "{entry}: Ctrl notch down");
            v1430_wheel(&mut app, &ctx, off, 1.0, false);
            assert_eq!(v1430_seen(&app).0, 0.0, "{entry}: off the canvas sees nothing");
        }
    }

    #[test]
    fn v1430_used_wheel_does_not_scroll_the_editor_body() {
        if !fx::rustc_available() {
            return;
        }
        // Visualizer plus 14 auto rows is taller than the screen: the body scrolls.
        let (mut app, ctx) = v1430_open("v1430-leak", "slooper_effect_viz", 14);
        let top = |app: &mut App, ctx: &egui::Context| {
            galley_at(app, ctx, "wheel-probe").map(|r| r.top())
        };
        let at = v1430_canvas(&mut app, &ctx);
        let start = top(&mut app, &ctx).unwrap();
        app.fx_editor.as_ref().unwrap().inst.set_param(3, 1.0);
        v1430_wheel(&mut app, &ctx, at, -1.0, false);
        for _ in 0..30 {
            frame(&mut app, &ctx, vec![]);
        }
        assert_eq!(v1430_seen(&app).0, -1.0, "the script saw the notch");
        assert_eq!(top(&mut app, &ctx), Some(start), "a used wheel never scrolls the body");
        // Control, and the unchanged path for every script that ignores the
        // wheel: an unused notch still scrolls the window.
        app.fx_editor.as_ref().unwrap().inst.set_param(3, 0.0);
        v1430_wheel(&mut app, &ctx, at, -1.0, false);
        for _ in 0..30 {
            frame(&mut app, &ctx, vec![]);
        }
        assert!(
            top(&mut app, &ctx).is_none_or(|y| y < start - 1.0),
            "an unused wheel scrolls the body"
        );
    }

    #[test]
    fn v1430_ctrl_wheel_over_the_canvas_leaves_the_timeline() {
        if !fx::rustc_available() {
            return;
        }
        for docked in [false, true] {
            let (mut app, ctx) = v1430_open("v1430-timeline", "slooper_effect_gui", 4);
            if docked {
                let idx = 4 + app
                    .dyn_wins
                    .iter()
                    .position(|w| w.kind == DynKind::Fx(0, 0))
                    .expect("fx window registered");
                dock_at(&mut app, idx, 1, egui::pos2(1380.0, 300.0));
                for _ in 0..8 {
                    frame(&mut app, &ctx, vec![]);
                }
                assert!(is_docked(&app, idx), "docked");
            }
            app.hscroll = 200.0;
            let before = (app.px_per_sec, app.hscroll);
            let at = v1430_canvas(&mut app, &ctx);
            v1430_wheel(&mut app, &ctx, at, 1.0, true);
            for _ in 0..10 {
                frame(&mut app, &ctx, vec![]);
            }
            assert_eq!(v1430_seen(&app).2, 1.0, "docked={docked}: the script saw Ctrl+wheel");
            assert_eq!((app.px_per_sec, app.hscroll), before, "docked={docked}: no leak");
        }
    }
