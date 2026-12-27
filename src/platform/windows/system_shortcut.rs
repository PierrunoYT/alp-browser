// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! A keyboard shortcut that works in all programs.

use std::error::Error;

use tao::{event_loop::EventLoopProxy, platform::windows::WindowExtWindows, window::Window};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Input::KeyboardAndMouse::*,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::WM_HOTKEY,
    },
};

use crate::{
    UserEvent,
    shortcuts::{Combination, Key, Modifiers},
};

/// The number of the shortcut, and of what watches the window for it.
const ID: i32 = 2;

pub fn has_system_shortcuts() -> bool {
    true
}

/// Ends when it is dropped.
pub struct SystemShortcut {
    window: HWND,
    _proxy: Box<EventLoopProxy<UserEvent>>,
}

impl SystemShortcut {
    /// Fails if another program has these keys.
    pub fn new(
        window: &Window,
        proxy: &EventLoopProxy<UserEvent>,
        Combination { modifiers, key }: Combination,
    ) -> Result<Self, Box<dyn Error>> {
        let Modifiers { ctrl, shift, alt, cmd: _ } = modifiers;
        let held = [(ctrl, MOD_CONTROL), (shift, MOD_SHIFT), (alt, MOD_ALT)];
        let held = held.into_iter().filter(|(held, _)| *held).fold(MOD_NOREPEAT, |all, (_, one)| all | one);
        let code = match key {
            Key::Function(number @ 1..=12) => VK_F1.0 + u16::from(number) - 1,
            // Letters and digits have the code of their upper-case ASCII character.
            Key::Char(char) if char.is_ascii_alphanumeric() => char.to_ascii_uppercase() as u16,
            _ => return Err("this key cannot be a shortcut of the system".into()),
        };
        let window = HWND(window.hwnd() as _);
        let proxy = Box::new(proxy.clone());
        unsafe {
            RegisterHotKey(Some(window), ID, held, code.into())?;
            let shortcut = Self { window, _proxy: proxy };
            let data = &raw const *shortcut._proxy as usize;
            SetWindowSubclass(window, Some(watch), ID as usize, data).ok()?;
            Ok(shortcut)
        }
    }
}

impl Drop for SystemShortcut {
    fn drop(&mut self) {
        unsafe {
            let _ = RemoveWindowSubclass(self.window, Some(watch), ID as usize);
            let _ = UnregisterHotKey(Some(self.window), ID);
        }
    }
}

unsafe extern "system" fn watch(
    window: HWND,
    message: u32,
    wide: WPARAM,
    long: LPARAM,
    _id: usize,
    proxy: usize,
) -> LRESULT {
    if message == WM_HOTKEY && wide.0 == ID as usize {
        // It stays until `drop` has ended this.
        let proxy = unsafe { &*(proxy as *const EventLoopProxy<UserEvent>) };
        let _ = proxy.send_event(UserEvent::AnywherePressed);
        return LRESULT(0);
    }
    unsafe { DefSubclassProc(window, message, wide, long) }
}
