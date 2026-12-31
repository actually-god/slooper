// v2380 (card t_836a1f21): the keyboard hook over a stand-in plugin window: a
// child of our container that notes the keys it gets.

use super::super::{create_container_at, forget_window, pump_messages, utf16};
use super::*;
use crate::midi::MidiAction as A;
use std::cell::Cell;
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, SetFocus, SetKeyboardState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetForegroundWindow, RegisterClassExW, SetForegroundWindow,
    WINDOW_EX_STYLE, WM_KEYDOWN, WNDCLASSEXW, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

thread_local! {
    static PLUGIN_GOT: Cell<u16> = const { Cell::new(0) };
}

unsafe extern "system" fn plugin_proc(win: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_KEYDOWN && w.0 as u16 != VK_CONTROL.0 {
        PLUGIN_GOT.set(w.0 as u16);
    }
    DefWindowProcW(win, msg, w, l)
}

/// A window of the plugin's: a child of `parent`, or one of its own.
unsafe fn plugin_window(parent: Option<HWND>) -> HWND {
    let class = utf16("SlooperTestPluginChild");
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(plugin_proc),
        lpszClassName: PCWSTR(class.as_ptr()),
        ..Default::default()
    };
    // Fails when it is registered already.
    RegisterClassExW(&wc);
    let style = if parent.is_some() { WS_CHILD | WS_VISIBLE } else { WS_OVERLAPPEDWINDOW | WS_VISIBLE };
    let (class, title) = (PCWSTR(class.as_ptr()), PCWSTR::null());
    CreateWindowExW(WINDOW_EX_STYLE(0), class, title, style, 0, 0, 200, 100, parent, None, None, None).expect("window")
}

struct Rig {
    container: HWND,
    child: HWND,
    _hook: KeyHook,
}

impl Rig {
    fn new() -> Self {
        let mut table = [None; 10];
        for (slot, (key, shift, a)) in table.iter_mut().zip([
            (Key::Z, false, A::Undo),
            (Key::Z, true, A::Redo),
            (Key::C, false, A::CopyClips),
            (Key::X, false, A::CutClips),
            (Key::V, false, A::PasteClips),
            (Key::Y, false, A::Redo),
            (Key::F5, false, A::PasteClips),
        ]) {
            *slot = Some((Combo { key, ctrl: key != Key::F5, shift }, a));
        }
        edit_keys::publish(table);
        while edit_keys::next().is_some() {}
        unsafe {
            let container = create_container_at("v2380", (300, 200), None).expect("container");
            let child = plugin_window(Some(container));
            let _ = SetFocus(Some(child));
            assert_eq!(GetFocus(), child, "the plugin's window has the keyboard");
            Self { container, child, _hook: KeyHook::new() }
        }
    }

    fn got(&self) -> Vec<A> {
        std::thread::sleep(Duration::from_millis(55));
        edit_keys::deliver(self.container.0 as u64, |_| false);
        std::iter::from_fn(edit_keys::next).collect()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        unsafe {
            let _ = SetKeyboardState(&[0; 256]);
            let _ = DestroyWindow(self.container);
        }
        forget_window(self.container);
        pump_messages();
        edit_keys::publish([None; 10]);
    }
}

/// The hook as Windows calls it: `true` = the key was kept from the plugin.
fn hook(mods: &[VIRTUAL_KEY], vk: u16, scan: u32, flags: u32) -> bool {
    let mut keys = [0u8; 256];
    for m in mods {
        keys[m.0 as usize] = 0x80;
    }
    unsafe {
        SetKeyboardState(&keys).expect("key state");
        on_key(HC_ACTION as i32, WPARAM(vk as usize), LPARAM((1 | scan << 16 | flags) as isize)).0 == 1
    }
}

#[test]
fn v2380_win32_hook_takes_only_the_edit_keys() {
    let r = Rig::new();
    let (c, s, alt) = (VK_CONTROL, VK_SHIFT, VK_MENU);
    let (z, copy) = (b'Z' as u16, b'C' as u16);
    assert!(hook(&[c], z, 44, 0));
    assert!(hook(&[c, s], z, 44, 0));
    assert!(hook(&[c], copy, 46, 0));
    assert!(hook(&[c], VK_INSERT.0, 82, 0), "Ctrl+Insert copies in the main window too");
    assert!(hook(&[], VK_F1.0 + 4, 63, 0));
    assert_eq!(r.got(), [A::Undo, A::Redo, A::CopyClips, A::CopyClips, A::PasteClips]);
    // Held down: undo repeats, copy does not, and the plugin gets neither.
    assert!(hook(&[c], z, 44, 1 << 30) && hook(&[c], copy, 46, 1 << 30));
    assert_eq!(r.got(), [A::Undo]);
    // The plugin's: a release, plain keys, Alt, other combos.
    assert!(!hook(&[c], z, 44, 1 << 30 | 1 << 31));
    for (mods, vk, scan) in
        [(&[][..], z, 44), (&[s], z, 44), (&[c, alt], z, 44), (&[c], b'A' as u16, 30), (&[c, s], copy, 46)]
    {
        assert!(!hook(mods, vk, scan, 0), "{mods:?} {vk}");
    }
    // A window of the plugin's outside our container, such as a file dialog.
    unsafe {
        let other = plugin_window(None);
        let _ = SetFocus(Some(other));
        assert!(!hook(&[c], z, 44, 0));
        let _ = DestroyWindow(other);
        let _ = SetFocus(Some(r.container));
        assert!(hook(&[c], z, 44, 0), "the container itself");
    }
    assert_eq!(r.got(), [A::Undo]);
}

/// Keys through the system's own input queue. Needs the foreground, which a
/// desktop in use may refuse.
#[test]
fn v2380_win32_typed_keys_go_to_slooper_or_the_plugin() {
    let r = Rig::new();
    let send = |vk: u16, up: bool| unsafe {
        let flags = if up { KEYEVENTF_KEYUP } else { Default::default() };
        let ki = KEYBDINPUT { wVk: VIRTUAL_KEY(vk), dwFlags: flags, ..Default::default() };
        let input = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } };
        SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
        for _ in 0..5 {
            std::thread::sleep(Duration::from_millis(5));
            pump_messages();
        }
    };
    unsafe {
        let _ = SetForegroundWindow(r.container);
        pump_messages();
        let _ = SetFocus(Some(r.child));
        if GetForegroundWindow() != r.container || GetFocus() != r.child {
            eprintln!("skip: the foreground was refused");
            return;
        }
    }
    let tap = |vk: u8| {
        PLUGIN_GOT.set(0);
        send(VK_CONTROL.0, false);
        send(vk as u16, false);
        send(vk as u16, true);
        send(VK_CONTROL.0, true);
        (r.got(), PLUGIN_GOT.get())
    };
    assert_eq!(tap(b'A'), (vec![], b'A' as u16), "control: the plugin's window gets keys");
    assert_eq!(tap(b'Z'), (vec![A::Undo], 0));
    assert_eq!(tap(b'C'), (vec![A::CopyClips], 0));
    assert_eq!(tap(b'X'), (vec![A::CutClips], 0));
    assert_eq!(tap(b'V'), (vec![A::PasteClips], 0));
    assert_eq!(tap(b'Y'), (vec![A::Redo], 0));
    eprintln!("v2380: typed keys checked");
}
