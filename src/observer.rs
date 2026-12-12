use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
    VK_LEFT, VK_MENU, VK_NEXT, VK_PACKET, VK_PRIOR, VK_PROCESSKEY, VK_RETURN, VK_RIGHT, VK_SPACE,
    VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, EVENT_OBJECT_FOCUS, EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND,
    GetForegroundWindow, HHOOK, KBDLLHOOKSTRUCT, PostMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_KEYDOWN,
    WM_SYSKEYDOWN,
};

use crate::error::{Result, WandletError};
use crate::state::KeyActivityKind;

pub const WANDLET_SYNTHETIC_KEY_TAG: usize = 0x5741_4E44;
pub const WM_APP_FOREGROUND_OR_FOCUS: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 10;
pub const WM_APP_LOCATION_CHANGED: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 11;
pub const WM_APP_KEY_ACTIVITY: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 12;

static CONTROLLER_HWND: AtomicIsize = AtomicIsize::new(0);
static TRACKED_HWND: AtomicIsize = AtomicIsize::new(0);
static WATCH_LOCATION: AtomicBool = AtomicBool::new(false);

/// Installs system-wide WinEvent and low-level keyboard hooks on the UI message-pump thread.
pub struct ObserverHooks {
    fg_hook: HWINEVENTHOOK,
    focus_hook: HWINEVENTHOOK,
    loc_hook: HWINEVENTHOOK,
    kb_hook: HHOOK,
}

impl ObserverHooks {
    pub fn install(controller_hwnd: HWND) -> Result<Self> {
        CONTROLLER_HWND.store(controller_hwnd.0 as isize, Ordering::Release);
        TRACKED_HWND.store(0, Ordering::Release);
        WATCH_LOCATION.store(false, Ordering::Release);

        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        // SAFETY: `win_event_proc` is a valid `WINEVENTPROC` matching Win32 ABI.
        let fg_hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(win_event_proc),
                0,
                0,
                flags,
            )
        };
        let focus_hook = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_FOCUS,
                EVENT_OBJECT_FOCUS,
                None,
                Some(win_event_proc),
                0,
                0,
                flags,
            )
        };
        let loc_hook = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_LOCATIONCHANGE,
                EVENT_OBJECT_LOCATIONCHANGE,
                None,
                Some(win_event_proc),
                0,
                0,
                flags,
            )
        };

        // SAFETY: `WH_KEYBOARD_LL` with `None` module handle is valid for out-of-proc global hook on Windows.
        let kb_hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook_proc), None, 0) }
            .map_err(|e| WandletError::Win32 {
                context: "SetWindowsHookExW(WH_KEYBOARD_LL)",
                source: e,
            })?;

        Ok(Self {
            fg_hook,
            focus_hook,
            loc_hook,
            kb_hook,
        })
    }

    pub fn set_tracked_window(&self, hwnd: isize, watch_location: bool) {
        TRACKED_HWND.store(hwnd, Ordering::Release);
        WATCH_LOCATION.store(watch_location, Ordering::Release);
    }
}

impl Drop for ObserverHooks {
    fn drop(&mut self) {
        CONTROLLER_HWND.store(0, Ordering::Release);
        TRACKED_HWND.store(0, Ordering::Release);
        WATCH_LOCATION.store(false, Ordering::Release);

        // SAFETY: Hooks were created in `install` on the same UI thread.
        unsafe {
            if !self.fg_hook.is_invalid() {
                let _ = UnhookWinEvent(self.fg_hook);
            }
            if !self.focus_hook.is_invalid() {
                let _ = UnhookWinEvent(self.focus_hook);
            }
            if !self.loc_hook.is_invalid() {
                let _ = UnhookWinEvent(self.loc_hook);
            }
            if !self.kb_hook.is_invalid() {
                let _ = UnhookWindowsHookEx(self.kb_hook);
            }
        }
    }
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    let ctrl_raw = CONTROLLER_HWND.load(Ordering::Acquire);
    if ctrl_raw == 0 || hwnd.is_invalid() {
        return;
    }
    let ctrl_hwnd = HWND(ctrl_raw as *mut _);
    let target_raw = hwnd.0 as isize;

    if event == EVENT_OBJECT_LOCATIONCHANGE {
        if id_object == 0
            && WATCH_LOCATION.load(Ordering::Acquire)
            && target_raw == TRACKED_HWND.load(Ordering::Acquire)
        {
            // SAFETY: Non-blocking `PostMessageW` to controller window.
            unsafe {
                let _ = PostMessageW(
                    Some(ctrl_hwnd),
                    WM_APP_LOCATION_CHANGED,
                    WPARAM(target_raw as usize),
                    LPARAM(0),
                );
            }
        }
        return;
    }

    if event == EVENT_SYSTEM_FOREGROUND || event == EVENT_OBJECT_FOCUS {
        // SAFETY: Non-blocking `PostMessageW` to controller window.
        unsafe {
            let _ = PostMessageW(
                Some(ctrl_hwnd),
                WM_APP_FOREGROUND_OR_FOCUS,
                WPARAM(event as usize),
                LPARAM(target_raw),
            );
        }
    }
}

unsafe extern "system" fn keyboard_hook_proc(ncode: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if ncode >= 0 {
        let msg = wparam.0 as u32;
        if (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) && lparam.0 != 0 {
            // SAFETY: When `ncode >= 0`, `lparam` points to a valid `KBDLLHOOKSTRUCT`.
            let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };

            // Ignore Wandlet's own `SendInput` events, while allowing external
            // keyboard/IME/emoji/accessibility input (including Windows touch keyboard, Win+., etc.).
            let is_own_injected = kb.dwExtraInfo == WANDLET_SYNTHETIC_KEY_TAG;
            if !is_own_injected {
                let ctrl_raw = CONTROLLER_HWND.load(Ordering::Acquire);
                if ctrl_raw != 0
                    && let Some(kind) = classify_virtual_key(kb.vkCode)
                {
                    let fg = unsafe { GetForegroundWindow() };
                    let fg_raw = fg.0 as isize;
                    if fg_raw != 0 && fg_raw != ctrl_raw {
                        // SAFETY: Non-blocking `PostMessageW`; never logs plaintext keystrokes.
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(ctrl_raw as *mut _)),
                                WM_APP_KEY_ACTIVITY,
                                WPARAM(kind as usize),
                                LPARAM(fg_raw),
                            );
                        }
                    }
                }
            }
        }
    }

    // SAFETY: Standard Win32 hook chain continuation.
    unsafe { CallNextHookEx(None, ncode, wparam, lparam) }
}

fn classify_virtual_key(vk: u32) -> Option<KeyActivityKind> {
    let ctrl_down = unsafe { GetAsyncKeyState(i32::from(VK_CONTROL.0)) < 0 };
    let alt_down = unsafe { GetAsyncKeyState(i32::from(VK_MENU.0)) < 0 };
    classify_virtual_key_with_mods(vk, ctrl_down, alt_down)
}

pub fn classify_virtual_key_with_mods(
    vk: u32,
    ctrl_down: bool,
    alt_down: bool,
) -> Option<KeyActivityKind> {
    if vk == u32::from(VK_PROCESSKEY.0) {
        return Some(KeyActivityKind::ImeProcessKey);
    }

    if vk == u32::from(VK_PACKET.0) {
        return Some(KeyActivityKind::TypingChar);
    }

    // Ignore Ctrl shortcuts (unless AltGr = Ctrl+Alt on international keyboards).
    if ctrl_down && !alt_down {
        if vk == u32::from(b'V') {
            return Some(KeyActivityKind::Paste);
        }
        if vk == u32::from(b'X') || vk == u32::from(b'Z') || vk == u32::from(b'Y') {
            return Some(KeyActivityKind::BackspaceOrDelete);
        }
        return None;
    }

    if alt_down && !ctrl_down {
        return None;
    }

    if vk == u32::from(VK_BACK.0) || vk == u32::from(VK_DELETE.0) {
        return Some(KeyActivityKind::BackspaceOrDelete);
    }

    if vk == u32::from(VK_ESCAPE.0)
        || vk == u32::from(VK_TAB.0)
        || vk == u32::from(VK_UP.0)
        || vk == u32::from(VK_DOWN.0)
        || vk == u32::from(VK_LEFT.0)
        || vk == u32::from(VK_RIGHT.0)
        || vk == u32::from(VK_HOME.0)
        || vk == u32::from(VK_END.0)
        || vk == u32::from(VK_PRIOR.0)
        || vk == u32::from(VK_NEXT.0)
    {
        return Some(KeyActivityKind::NavigationOrCancel);
    }

    if vk == u32::from(VK_SPACE.0) || vk == u32::from(VK_RETURN.0) {
        return Some(KeyActivityKind::WhitespaceDelimiter);
    }

    // OEM punctuation / symbol / international keys across keyboard layouts
    if (0xBA..=0xC0).contains(&vk)
        || (0xDB..=0xDF).contains(&vk)
        || (0xE1..=0xE6).contains(&vk)
        || (0xE9..=0xF5).contains(&vk)
    {
        return Some(KeyActivityKind::CommitOrDelimiter);
    }

    // Standard alphanumeric or numpad input keys
    if (0x30..=0x5A).contains(&vk) || (0x60..=0x6F).contains(&vk) {
        return Some(KeyActivityKind::TypingChar);
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_classifier_covers_all_languages_punctuation_emoji_and_shortcuts() {
        assert_eq!(
            classify_virtual_key_with_mods(u32::from(b'A'), false, false),
            Some(KeyActivityKind::TypingChar)
        );
        assert_eq!(
            classify_virtual_key_with_mods(u32::from(b'1'), false, false),
            Some(KeyActivityKind::TypingChar)
        );
        assert_eq!(
            classify_virtual_key_with_mods(0xBA, false, false),
            Some(KeyActivityKind::CommitOrDelimiter)
        );
        assert_eq!(
            classify_virtual_key_with_mods(u32::from(VK_PACKET.0), false, false),
            Some(KeyActivityKind::TypingChar)
        );
        assert_eq!(
            classify_virtual_key_with_mods(u32::from(VK_PROCESSKEY.0), false, false),
            Some(KeyActivityKind::ImeProcessKey)
        );
        assert_eq!(
            classify_virtual_key_with_mods(u32::from(VK_SPACE.0), false, false),
            Some(KeyActivityKind::WhitespaceDelimiter)
        );
        assert_eq!(
            classify_virtual_key_with_mods(u32::from(b'A'), true, true),
            Some(KeyActivityKind::TypingChar)
        );
        assert_eq!(
            classify_virtual_key_with_mods(u32::from(b'V'), true, false),
            Some(KeyActivityKind::Paste)
        );
        assert_eq!(
            classify_virtual_key_with_mods(u32::from(b'C'), true, false),
            None
        );
    }
}
