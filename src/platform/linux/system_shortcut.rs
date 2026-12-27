// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! A keyboard shortcut that works in all programs, which only X11 has. On Wayland, the desktop decides about such
//! shortcuts, so the settings tell the user how to make one there.

use std::{
    cell::Cell,
    env,
    error::Error,
    ffi::{c_int, c_uint},
    ptr,
};

use gtk::{
    gdk::{self, ffi, prelude::*},
    glib::ffi::gpointer,
};
use tao::{event_loop::EventLoopProxy, window::Window};
use x11_dl::{
    keysym::{XK_F1, XK_0, XK_a},
    xlib::{
        ControlMask, Display, GrabModeAsync, KeyPress, KeyRelease, LockMask, Mod1Mask, Mod2Mask, ShiftMask, Time, XEvent,
        Xlib,
    },
};

use crate::{
    UserEvent,
    shortcuts::{Combination, Key, Modifiers},
};

/// Caps Lock and Num Lock count as held keys, too, so each of these needs its own grab.
const LOCKS: [c_uint; 4] = [0, LockMask, Mod2Mask, LockMask | Mod2Mask];

pub fn has_system_shortcuts() -> bool {
    // With this variable, X11 only knows of the keys that go to its own windows.
    env::var_os("WAYLAND_DISPLAY").is_none() && gdk::Display::default().is_some_and(|display| display.backend().is_x11())
}

/// What `watch` needs.
struct Watched {
    code: c_int,
    modifiers: c_uint,
    proxy: EventLoopProxy<UserEvent>,
    /// Whether the user still holds the key, and when it was up last. X11 presses a held key again and again.
    held: Cell<bool>,
    released: Cell<Option<Time>>,
}

/// Ends when it is dropped.
pub struct SystemShortcut {
    xlib: Xlib,
    display: *mut Display,
    watched: Box<Watched>,
}

impl SystemShortcut {
    /// Fails if another program has these keys.
    pub fn new(
        _window: &Window,
        proxy: &EventLoopProxy<UserEvent>,
        Combination { modifiers, key }: Combination,
    ) -> Result<Self, Box<dyn Error>> {
        let symbol = match key {
            Key::Function(number @ 1..=12) => XK_F1 + c_uint::from(number) - 1,
            Key::Char(char @ 'a'..='z') => XK_a + (char as c_uint - 'a' as c_uint),
            Key::Char(char @ '0'..='9') => XK_0 + (char as c_uint - '0' as c_uint),
            _ => return Err("this key cannot be a shortcut of the system".into()),
        };
        let Modifiers { ctrl, shift, alt, cmd: _ } = modifiers;
        let held = [(ctrl, ControlMask), (shift, ShiftMask), (alt, Mod1Mask)];
        let modifiers = held.into_iter().filter(|(held, _)| *held).fold(0, |all, (_, one)| all | one);
        let xlib = Xlib::open()?;
        let display = unsafe { gdkx11::ffi::gdk_x11_get_default_xdisplay() }.cast::<Display>();
        let code = unsafe { (xlib.XKeysymToKeycode)(display, symbol.into()) };
        if code == 0 {
            return Err("the keyboard has no such key".into());
        }
        let (held, released) = (Cell::new(false), Cell::new(None));
        let watched = Box::new(Watched { code: code.into(), modifiers, proxy: proxy.clone(), held, released });
        let data = (&raw const *watched).cast_mut().cast();
        // From now on, dropping it takes back what follows.
        unsafe { ffi::gdk_window_add_filter(ptr::null_mut(), Some(watch), data) };
        let shortcut = Self { xlib, display, watched };
        let failed = shortcut.change(|xlib, root, locks| unsafe {
            let held = modifiers | locks;
            (xlib.XGrabKey)(display, code.into(), held, root, 0, GrabModeAsync, GrabModeAsync);
        });
        if failed { Err("another program has these keys".into()) } else { Ok(shortcut) }
    }

    /// Does this for each state of the locks. Returns whether X11 has refused something, which would otherwise end Alp.
    fn change(&self, change: impl Fn(&Xlib, u64, c_uint)) -> bool {
        unsafe {
            ffi::gdk_error_trap_push();
            let root = (self.xlib.XDefaultRootWindow)(self.display);
            LOCKS.into_iter().for_each(|locks| change(&self.xlib, root, locks));
            (self.xlib.XSync)(self.display, 0);
            ffi::gdk_error_trap_pop() != 0
        }
    }
}

impl Drop for SystemShortcut {
    fn drop(&mut self) {
        let Watched { code, modifiers, .. } = *self.watched;
        self.change(|xlib, root, locks| unsafe {
            (xlib.XUngrabKey)(self.display, code, modifiers | locks, root);
        });
        let data = (&raw const *self.watched).cast_mut().cast();
        unsafe { ffi::gdk_window_remove_filter(ptr::null_mut(), Some(watch), data) };
    }
}

unsafe extern "C" fn watch(
    event: *mut ffi::GdkXEvent,
    _translated: *mut ffi::GdkEvent,
    watched: gpointer,
) -> ffi::GdkFilterReturn {
    // It stays until `drop` has removed this.
    let watched = unsafe { &*watched.cast::<Watched>() };
    let event = unsafe { &*event.cast::<XEvent>() };
    let kind = event.get_type();
    if kind != KeyPress && kind != KeyRelease {
        return ffi::GDK_FILTER_CONTINUE;
    }
    let key = unsafe { event.key };
    if key.keycode as c_int != watched.code {
        return ffi::GDK_FILTER_CONTINUE;
    }
    if kind == KeyRelease {
        watched.held.set(false);
        watched.released.set(Some(key.time));
        return ffi::GDK_FILTER_CONTINUE;
    }
    if key.state & (ControlMask | ShiftMask | Mod1Mask) != watched.modifiers {
        return ffi::GDK_FILTER_CONTINUE;
    }
    // Some servers also release a held key each time, at the moment when they press it again.
    let is_repeated = watched.held.replace(true) || watched.released.get() == Some(key.time);
    if !is_repeated {
        let _ = watched.proxy.send_event(UserEvent::AnywherePressed);
    }
    ffi::GDK_FILTER_REMOVE
}
