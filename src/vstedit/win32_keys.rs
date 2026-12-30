//! v2380: take slooper's edit keys from a plugin window (Win32).
//!
//! The plugin's child window has the keyboard focus, so its keys never reach
//! our container. A keyboard hook on the editor's own thread sees each key
//! before any window, and before the message hook JUCE plugins read keys with.

use std::cell::RefCell;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, GetKeyboardLayout, ToUnicodeEx, VIRTUAL_KEY, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END,
    VK_F1, VK_F24, VK_HOME, VK_INSERT, VK_LEFT, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB,
    VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetAncestor, GetClassNameW, SetWindowsHookExW, UnhookWindowsHookEx, GA_PARENT, HC_ACTION, HHOOK,
    WH_KEYBOARD,
};

use crate::vstedit::edit_keys::{self, Combo};
use egui::Key;

struct Hook(HHOOK);

impl Drop for Hook {
    fn drop(&mut self) {
        let _ = unsafe { UnhookWindowsHookEx(self.0) };
    }
}

thread_local! {
    /// How many editors this thread has, and its hook while it has any.
    static HOOK: RefCell<(usize, Option<Hook>)> = const { RefCell::new((0, None)) };
}

/// Held by every editor: its thread listens as long as one lives.
pub(super) struct KeyHook(());

impl KeyHook {
    pub(super) fn new() -> Self {
        HOOK.with_borrow_mut(|(users, hook)| {
            *users += 1;
            if hook.is_none() {
                match unsafe { SetWindowsHookExW(WH_KEYBOARD, Some(on_key), None, GetCurrentThreadId()) } {
                    Ok(h) => *hook = Some(Hook(h)),
                    Err(e) => eprintln!("[slooper] no keyboard hook for plugin windows: {e}"),
                }
            }
        });
        Self(())
    }
}

impl Drop for KeyHook {
    fn drop(&mut self) {
        let _ = HOOK.try_with(|h| {
            let (users, hook) = &mut *h.borrow_mut();
            *users -= 1;
            if *users == 0 {
                *hook = None;
            }
        });
    }
}

unsafe extern "system" fn on_key(code: i32, vk: WPARAM, info: LPARAM) -> LRESULT {
    // Other codes only look at a message that stays in the queue.
    if code == HC_ACTION as i32 && take(vk.0 as u16, info.0 as u32) {
        return LRESULT(1);
    }
    CallNextHookEx(None, code, vk, info)
}

/// `true` = the key was one of slooper's; the plugin must not get it.
/// `info`: scan code in bits 16-23, already down in 30, released in 31.
unsafe fn take(vk: u16, info: u32) -> bool {
    let down = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
    if info >> 31 != 0 || down(VK_MENU) {
        return false;
    }
    let (ctrl, shift) = (down(VK_CONTROL), down(VK_SHIFT));
    let Some(key) = key_of(vk, info >> 16 & 0xff, shift) else { return false };
    let Some(action) = edit_keys::action_for(Combo::of_press(key, ctrl, shift)) else { return false };
    // A file dialog or another window the plugin opened keeps its keys.
    let Some(win) = container_of(GetFocus()) else { return false };
    edit_keys::pressed(win.0 as u64, action, info >> 30 & 1 != 0);
    true
}

/// The editor container `win` is, or is inside of.
unsafe fn container_of(mut win: HWND) -> Option<HWND> {
    let ours = super::class_name().to_string().ok()?;
    while !win.is_invalid() {
        let mut name = [0u16; 64];
        let n = GetClassNameW(win, &mut name) as usize;
        if String::from_utf16_lossy(&name[..n]) == ours {
            return Some(win);
        }
        win = GetAncestor(win, GA_PARENT);
    }
    None
}

/// What the main window would call this key: its name, else the character the
/// layout puts on it, else its place on a US keyboard.
unsafe fn key_of(vk: u16, scan: u32, shift: bool) -> Option<Key> {
    Some(match VIRTUAL_KEY(vk) {
        VK_TAB => Key::Tab,
        VK_RETURN => Key::Enter,
        VK_HOME => Key::Home,
        VK_LEFT => Key::ArrowLeft,
        VK_UP => Key::ArrowUp,
        VK_RIGHT => Key::ArrowRight,
        VK_DOWN => Key::ArrowDown,
        VK_PRIOR => Key::PageUp,
        VK_NEXT => Key::PageDown,
        VK_END => Key::End,
        VK_INSERT => Key::Insert,
        VK_DELETE => Key::Delete,
        k if (VK_F1.0..=VK_F24.0).contains(&k.0) => return Key::from_name(&format!("F{}", k.0 - VK_F1.0 + 1)),
        _ => {
            let mut keys = [0u8; 256];
            keys[VK_SHIFT.0 as usize] = if shift { 0x80 } else { 0 };
            let mut text = [0u16; 8];
            // Bit 2: leave a dead key the user has typed alone.
            let n = ToUnicodeEx(vk as u32, scan, &keys, &mut text, 1 << 2, Some(GetKeyboardLayout(0)));
            let typed = (n == 1).then(|| String::from_utf16_lossy(&text[..1]));
            return typed.and_then(|t| Key::from_name(&t)).or_else(|| edit_keys::physical(scan));
        }
    })
}

#[cfg(test)]
#[path = "win32_keys_tests.rs"]
mod tests;
