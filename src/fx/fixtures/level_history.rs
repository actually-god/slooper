//! Standalone effect fixture: loaded through the same API copy and GUI bridge as stock scripts.
include!("effect_api.rs");
use core::ffi::c_void;
use level_history::{DbPlot, History, PeakCapture, Peaks};

struct State {
    history: History,
    capture: PeakCapture,
    lp: f32,
}

extern "C" fn create(sr: f64) -> *mut c_void {
    Box::into_raw(Box::new(State { history: History::new(), capture: PeakCapture::new(sr), lp: 0.0 })).cast()
}

extern "C" fn destroy(s: *mut c_void) {
    drop(unsafe { Box::from_raw(s.cast::<State>()) });
}

extern "C" fn process(s: *mut c_void, input: f32, _p: *const f32) -> f32 {
    let s = s.cast::<State>();
    let lp = unsafe { &mut (*s).lp };
    *lp += 0.125 * (input - *lp);
    let output = *lp * 0.5;
    unsafe {
        (*s).capture.record(&(*s).history, Peaks { input, output, key: 0.0, gain_reduction_db: 6.020_6 });
    }
    output
}

extern "C" fn gui_create(_sr: f64) -> *mut c_void {
    Box::into_raw(Box::new(core::ptr::null_mut::<State>())).cast()
}

extern "C" fn gui_destroy(gs: *mut c_void) {
    let s = *unsafe { Box::from_raw(gs.cast::<*mut State>()) };
    if !s.is_null() {
        unsafe { (*s).history.set_open(false) };
    }
}

extern "C" fn draw(gs: *mut c_void, state: *mut c_void, frame: *const GuiFrameV1, api: *const GuiApiV1) {
    let s = state.cast::<State>();
    unsafe { *gs.cast::<*mut State>() = s };
    let (history, frame, api) = unsafe { (&(*s).history, &*frame, &*api) };
    history.set_open(true);
    if frame.width < 268.0 || frame.height < 80.0 { return }

    let plot = DbPlot::new([8.0, 10.0, 120.0, 60.0], [-60.0, 0.0]).unwrap();
    plot.draw_grid(api, [3, 4], [0.5, 0.5, 0.5, 1.0]);
    plot.draw_history(api, &history.snapshot(), [
        Some([1.0, 0.0, 0.0, 1.0]), None, None, Some([0.0, 1.0, 0.0, 1.0]),
    ]);

    let curve = DbPlot::new([140.0, 10.0, 120.0, 60.0], [-60.0, 0.0]).unwrap();
    curve.draw_transfer(api, [0.0, 0.0, 1.0, 1.0], |x| {
        if x == -30.0 { return f32::NAN }
        if x < -20.0 { x } else { -20.0 + (x + 20.0) * 0.25 }
    });
}

static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI, name: c"Level history fixture".as_ptr(),
    author: core::ptr::null(), description: core::ptr::null(),
    n_params: 0, params: core::ptr::null(), create, destroy, process,
};

static GUI: EffectGuiV1 = EffectGuiV1 {
    abi: SLOOPER_EFFECT_GUI_ABI, want_width: 320.0, want_height: 100.0,
    create: gui_create, draw, destroy: gui_destroy,
};

#[no_mangle]
pub extern "C" fn slooper_effect_info() -> *const EffectInfoV1 { &DESC }

#[no_mangle]
pub extern "C" fn slooper_effect_gui() -> *const EffectGuiV1 { &GUI }
