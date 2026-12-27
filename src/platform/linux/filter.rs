// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The rules and scripts of the ad blocker in WebKitGTK.

use std::{
    cell::RefCell,
    ffi::CString,
    ptr::{self, NonNull},
    rc::Rc,
};

use gtk::{
    gio,
    glib::{self, translate::ToGlibPtr},
};
use tao::event_loop::EventLoopProxy;
use webkit2gtk::{UserContentInjectedFrames, UserContentManagerExt, UserScript, UserScriptInjectionTime, ffi};
use wry::WebView;

use super::{
    super::rules::{Installation, NamedRules, PreparedList, new_scripts},
    Content, Hooks, data_dir,
};
use crate::{TabId, UserEvent, blocker::Blocker};

/// Compiled rules. The bindings leave them out.
pub struct RuleSet(NonNull<ffi::WebKitUserContentFilter>);

impl Drop for RuleSet {
    fn drop(&mut self) {
        unsafe { ffi::webkit_user_content_filter_unref(self.0.as_ptr()) };
    }
}

/// Where the rules go when WebKitGTK has loaded or compiled them.
struct Target {
    installation: Rc<RefCell<Installation>>,
    name: String,
    compiled: bool,
}

/// Sends `UserEvent::FilterChanged` when it is done.
pub fn install_list(blocker: &Rc<Blocker>, list: PreparedList, proxy: &EventLoopProxy<UserEvent>) {
    let Some(folder) = data_dir().map(|folder| folder.join("filters")) else { return };
    let (installation, rules) = Installation::new(blocker, list, proxy);
    let cancel = ptr::null_mut();
    unsafe {
        let store = ffi::webkit_user_content_filter_store_new(folder.to_glib_none().0);
        for NamedRules { name, json } in rules {
            let c_name = CString::new(&*name).expect("the name has no zero byte");
            let target = Target { installation: installation.clone(), name, compiled: json.is_none() };
            let data = Box::into_raw(Box::new(target)).cast();
            let (name, done) = (c_name.as_ptr(), Some(installed as _));
            if let Some(json) = json.map(glib::Bytes::from_owned) {
                let json = json.to_glib_none().0;
                ffi::webkit_user_content_filter_store_save(store, name, json, cancel, done, data);
            } else {
                ffi::webkit_user_content_filter_store_load(store, name, cancel, done, data);
            }
        }
        // Loading and compiling hold the store themselves.
        glib::gobject_ffi::g_object_unref(store.cast());
    }
}

/// Deletes compiled rules. Tabs that still use them keep them.
pub fn remove_rules(names: &[String]) {
    let Some(folder) = data_dir().map(|folder| folder.join("filters")) else { return };
    unsafe {
        let store = ffi::webkit_user_content_filter_store_new(folder.to_glib_none().0);
        for name in names {
            let name = name.to_glib_none();
            let (cancel, data) = (ptr::null_mut(), ptr::null_mut());
            // Without a callback, WebKitGTK does nothing.
            ffi::webkit_user_content_filter_store_remove(store, name.0, cancel, Some(removed), data);
        }
        // Removing holds the store itself.
        glib::gobject_ffi::g_object_unref(store.cast());
    }
}

unsafe extern "C" fn removed(
    store: *mut glib::gobject_ffi::GObject,
    result: *mut gio::ffi::GAsyncResult,
    _data: glib::ffi::gpointer,
) {
    let mut error = ptr::null_mut();
    unsafe {
        ffi::webkit_user_content_filter_store_remove_finish(store.cast(), result, &mut error);
        if !error.is_null() {
            let error: glib::Error = glib::translate::from_glib_full(error);
            eprintln!("alp: cannot delete old rules of the ad blocker: {error}");
        }
    }
}

unsafe extern "C" fn installed(
    store: *mut glib::gobject_ffi::GObject,
    result: *mut gio::ffi::GAsyncResult,
    data: glib::ffi::gpointer,
) {
    let mut error = ptr::null_mut();
    let (Target { installation, name, .. }, rules) = unsafe {
        let target = *Box::from_raw(data.cast::<Target>());
        let finish = if target.compiled {
            ffi::webkit_user_content_filter_store_load_finish
        } else {
            ffi::webkit_user_content_filter_store_save_finish
        };
        (target, finish(store.cast(), result, &mut error))
    };
    let rules = NonNull::new(rules).map(RuleSet).ok_or_else(|| {
        let error: glib::Error = unsafe { glib::translate::from_glib_full(error) };
        error.to_string()
    });
    installation.borrow_mut().add(&name, rules);
}

/// Blocks ads from now on, if that is wanted on this page.
pub fn apply_filter(_tab: &WebView, hooks: &Hooks, blocker: &Blocker, page: &str) {
    set_filter(hooks.id, &hooks.content, blocker, page);
}

/// The next page may have failed or become a download, so that this one stays.
pub fn restore_filter(tab: &WebView, hooks: &Hooks, blocker: &Blocker, page: &str) {
    if !hooks.content.scripts.borrow().is_for(hooks.id, page) {
        apply_filter(tab, hooks, blocker, page);
    }
}

pub fn set_filter(id: TabId, content: &Content, blocker: &Blocker, page: &str) {
    let pages = content.scripts.borrow_mut().start(id, page);
    set_rules(content, blocker, &pages);
    // The scripts that wry adds only serve its IPC, which pages must not have.
    content.manager.remove_all_scripts();
    for page in pages {
        add_scripts(content, blocker, &page, &page);
    }
}

/// Blocks ads on these pages, which are all that share the content manager.
pub fn set_rules(content: &Content, blocker: &Blocker, pages: &[String]) {
    content.manager.remove_all_filters();
    if let Some(filter) = &*blocker.filter.borrow() {
        for RuleSet(rules) in filter.rules_for(blocker, pages) {
            unsafe {
                let manager = content.manager.to_glib_none().0;
                ffi::webkit_user_content_manager_add_filter(manager, rules.as_ptr());
            }
        }
    }
}

pub fn add_scripts(content: &Content, blocker: &Blocker, page: &str, url: &str) {
    for script in new_scripts(blocker, &content.scripts, page, url) {
        let (frames, time) = (UserContentInjectedFrames::AllFrames, UserScriptInjectionTime::Start);
        content.manager.add_script(&UserScript::new(&script.source, frames, time, &[], &[]));
    }
}
