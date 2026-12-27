// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! A keyboard shortcut that works in all programs. Only the old Carbon framework has this without asking the user to
//! let Alp see all keys.

use std::{
    error::Error,
    ffi::{c_ulong, c_void},
    ptr,
};

use tao::{event_loop::EventLoopProxy, window::Window};

use crate::{
    UserEvent,
    shortcuts::{Combination, Key, Modifiers},
};

type Ref = *mut c_void;

#[repr(C)]
struct EventTypeSpec {
    class: u32,
    kind: u32,
}

#[repr(C)]
struct EventHotKeyId {
    signature: u32,
    id: u32,
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: Ref;

    fn GetApplicationEventTarget() -> Ref;
    fn InstallEventHandler(
        target: Ref,
        handler: extern "C" fn(Ref, Ref, Ref) -> i32,
        type_count: c_ulong,
        types: *const EventTypeSpec,
        data: Ref,
        handler_ref: *mut Ref,
    ) -> i32;
    fn RemoveEventHandler(handler: Ref) -> i32;
    fn RegisterEventHotKey(
        code: u32,
        modifiers: u32,
        id: EventHotKeyId,
        target: Ref,
        options: u32,
        hot_key: *mut Ref,
    ) -> i32;
    fn UnregisterEventHotKey(hot_key: Ref) -> i32;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> Ref;
    fn TISGetInputSourceProperty(source: Ref, key: Ref) -> Ref;
    fn CFDataGetBytePtr(data: Ref) -> *const u8;
    fn CFRelease(object: Ref);
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(
        layout: *const u8,
        code: u16,
        action: u16,
        modifiers: u32,
        keyboard: u32,
        options: u32,
        dead_keys: *mut u32,
        max_length: c_ulong,
        length: *mut c_ulong,
        text: *mut u16,
    ) -> i32;
}

const KEYBOARD_EVENT: u32 = u32::from_be_bytes(*b"keyb");
const HOT_KEY_PRESSED: u32 = 5;
/// Fails if another program has the keys, instead of sharing them.
const EXCLUSIVE: u32 = 1;
const ACTION_DISPLAY: u16 = 3;
const NO_DEAD_KEYS: u32 = 1;

/// The keys of a keyboard from the USA, by their codes. The digits are at the same place on all others.
const CODES: [(char, u16); 36] = [
    ('a', 0), ('s', 1), ('d', 2), ('f', 3), ('h', 4), ('g', 5), ('z', 6), ('x', 7), ('c', 8), ('v', 9), ('b', 11),
    ('q', 12), ('w', 13), ('e', 14), ('r', 15), ('y', 16), ('t', 17), ('1', 18), ('2', 19), ('3', 20), ('4', 21),
    ('6', 22), ('5', 23), ('9', 25), ('7', 26), ('8', 28), ('0', 29), ('o', 31), ('u', 32), ('i', 34), ('p', 35),
    ('l', 37), ('j', 38), ('k', 40), ('n', 45), ('m', 46),
];
/// Those of F1 to F12.
const FUNCTION_CODES: [u16; 12] = [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111];

/// What a key types with the keyboard layout of the user.
fn typed(layout: *const u8, code: u16) -> Option<char> {
    let (mut dead_keys, mut length, mut text) = (0, 0, [0; 4]);
    let result = unsafe {
        UCKeyTranslate(
            layout,
            code,
            ACTION_DISPLAY,
            0,
            LMGetKbdType().into(),
            NO_DEAD_KEYS,
            &mut dead_keys,
            text.len() as c_ulong,
            &mut length,
            text.as_mut_ptr(),
        )
    };
    let text = text.get(..length as usize).filter(|text| result == 0 && !text.is_empty())?;
    char::decode_utf16(text.iter().copied()).next()?.ok()
}

/// The key that types this letter for the user.
fn code_of(wanted: char) -> Option<u16> {
    let by_place = || CODES.iter().find(|(char, _)| *char == wanted).map(|(_, code)| *code);
    if wanted.is_ascii_digit() {
        return by_place();
    }
    unsafe {
        let source = TISCopyCurrentKeyboardLayoutInputSource();
        if source.is_null() {
            return by_place();
        }
        let data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
        let layout = if data.is_null() { ptr::null() } else { CFDataGetBytePtr(data) };
        let found = if layout.is_null() { None } else { (0..=50).find(|code| typed(layout, *code) == Some(wanted)) };
        CFRelease(source);
        // Others, such as the Russian one, have no such letter.
        found.or_else(by_place)
    }
}

pub fn has_system_shortcuts() -> bool {
    true
}

/// Ends when it is dropped.
pub struct SystemShortcut {
    hot_key: Ref,
    handler: Ref,
    _proxy: Box<EventLoopProxy<UserEvent>>,
}

impl SystemShortcut {
    /// Fails if another program has these keys.
    pub fn new(
        _window: &Window,
        proxy: &EventLoopProxy<UserEvent>,
        Combination { modifiers, key }: Combination,
    ) -> Result<Self, Box<dyn Error>> {
        let code = match key {
            Key::Function(number) => FUNCTION_CODES.get(usize::from(number).wrapping_sub(1)).copied(),
            Key::Char(char) => code_of(char),
            _ => None,
        };
        let code = code.ok_or("this key cannot be a shortcut of the system")?;
        let Modifiers { ctrl, shift, alt, cmd } = modifiers;
        let held = [(cmd, 0x100), (shift, 0x200), (alt, 0x800), (ctrl, 0x1000)];
        let held = held.into_iter().filter(|(held, _)| *held).map(|(_, one)| one).sum();
        let done = |result: i32| if result == 0 { Ok(()) } else { Err(format!("macOS says {result}")) };
        let mut shortcut = Self { hot_key: ptr::null_mut(), handler: ptr::null_mut(), _proxy: Box::new(proxy.clone()) };
        unsafe {
            let target = GetApplicationEventTarget();
            let id = EventHotKeyId { signature: u32::from_be_bytes(*b"Alp "), id: 1 };
            done(RegisterEventHotKey(code.into(), held, id, target, EXCLUSIVE, &mut shortcut.hot_key))?;
            let pressed = EventTypeSpec { class: KEYBOARD_EVENT, kind: HOT_KEY_PRESSED };
            let data = (&raw const *shortcut._proxy).cast_mut().cast();
            done(InstallEventHandler(target, tell, 1, &pressed, data, &mut shortcut.handler))?;
        }
        Ok(shortcut)
    }
}

impl Drop for SystemShortcut {
    fn drop(&mut self) {
        unsafe {
            if !self.handler.is_null() {
                RemoveEventHandler(self.handler);
            }
            if !self.hot_key.is_null() {
                UnregisterEventHotKey(self.hot_key);
            }
        }
    }
}

extern "C" fn tell(_next: Ref, _event: Ref, proxy: Ref) -> i32 {
    // It stays until `drop` has removed this. Alp has no other shortcut of this kind.
    let proxy = unsafe { &*proxy.cast::<EventLoopProxy<UserEvent>>() };
    let _ = proxy.send_event(UserEvent::AnywherePressed);
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_a_key_for_all_letters_and_digits() {
        for char in ('a'..='z').chain('0'..='9') {
            assert!(CODES.iter().any(|(known, _)| *known == char), "{char}");
        }
    }
}
