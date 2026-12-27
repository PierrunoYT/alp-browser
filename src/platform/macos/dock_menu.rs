// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What Alp adds to the menu of its icon in the Dock.

use std::{cell::RefCell, ffi::c_void, ptr};

use muda::{ContextMenu, Menu, MenuId, MenuItem};
use objc2::{
    MainThreadMarker, ffi, msg_send,
    runtime::{AnyClass, AnyObject, Imp, Sel},
    sel,
};
use objc2_app_kit::NSApplication;

use crate::Command;

thread_local! {
    static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
}

/// macOS asks the delegate of the app for the menu. The one of `tao` does not answer that, so this teaches it to.
/// Returns the commands of the entries.
pub fn offer_dock_menu(mtm: MainThreadMarker) -> muda::Result<Vec<(MenuId, Command)>> {
    let entries = [("New Window", Command::NewWindow), ("New Private Window", Command::NewPrivateWindow)];
    let menu = Menu::new();
    let mut commands = Vec::new();
    for (text, command) in entries {
        let item = MenuItem::new(text, true, None);
        menu.append(&item)?;
        commands.push((item.id().clone(), command));
    }
    MENU.set(Some(menu));

    let app = NSApplication::sharedApplication(mtm);
    let Some(delegate) = app.delegate() else { return Ok(commands) };
    unsafe {
        let class: *const AnyClass = msg_send![&*delegate, class];
        let answer: extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> *mut c_void = dock_menu;
        let answer = std::mem::transmute::<
            extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> *mut c_void,
            Imp,
        >(answer);
        ffi::class_addMethod(class.cast_mut(), sel!(applicationDockMenu:), answer, c"@@:@".as_ptr());
    }
    // macOS only looks which methods the delegate has when it gets it.
    app.setDelegate(None);
    app.setDelegate(Some(&delegate));
    Ok(commands)
}

extern "C-unwind" fn dock_menu(_delegate: &AnyObject, _name: Sel, _app: *mut AnyObject) -> *mut c_void {
    MENU.with_borrow(|menu| menu.as_ref().map_or(ptr::null_mut(), |menu| menu.ns_menu()))
}
