// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The rules and scripts of the ad blocker in WKWebView.

use std::rc::Rc;

use block2::RcBlock;
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained};
use objc2_foundation::{NSError, NSString};
use objc2_web_kit::{
    WKContentRuleList, WKContentRuleListStore, WKUserScript, WKUserScriptInjectionTime, WKWebView,
};
use tao::event_loop::EventLoopProxy;
use wry::{WebView, WebViewExtMacOS};

use super::{
    super::rules::{Installation, NamedRules, PreparedList, TabScripts, new_scripts},
    Hooks,
    delegates::NavigationDelegateIvars,
    is_loading,
};
use crate::{TabId, UserEvent, blocker::Blocker};

/// Compiled rules.
pub type RuleSet = Retained<WKContentRuleList>;

/// Sends `UserEvent::FilterChanged` when it is done.
pub fn install_list(blocker: &Rc<Blocker>, list: PreparedList, proxy: &EventLoopProxy<UserEvent>) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let Some(store) = (unsafe { WKContentRuleListStore::defaultStore(mtm) }) else { return };
    let (installation, rules) = Installation::new(blocker, list, proxy);
    for NamedRules { name, json } in rules {
        let ns_name = NSString::from_str(&name);
        let installation = installation.clone();
        let installed = RcBlock::new(move |rules: *mut WKContentRuleList, error: *mut NSError| {
            let rules = unsafe { Retained::retain(rules) }.ok_or_else(|| {
                let error = unsafe { error.as_ref() };
                error.map(|error| error.localizedDescription().to_string()).unwrap_or_default()
            });
            installation.borrow_mut().add(&name, rules);
        });
        let name = ns_name;
        unsafe {
            if let Some(json) = json {
                store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
                    Some(&name),
                    Some(&NSString::from_str(&json)),
                    Some(&installed),
                );
            } else {
                store.lookUpContentRuleListForIdentifier_completionHandler(Some(&name), Some(&installed));
            }
        }
    }
}

/// Deletes compiled rules. Tabs that still use them keep them.
pub fn remove_rules(names: &[String]) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let Some(store) = (unsafe { WKContentRuleListStore::defaultStore(mtm) }) else { return };
    let removed = RcBlock::new(|_: *mut NSError| {});
    for name in names {
        let name = NSString::from_str(name);
        unsafe { store.removeContentRuleListForIdentifier_completionHandler(Some(&name), Some(&removed)) };
    }
}

/// Blocks ads from now on, if that is wanted on this page. If the tab is about to show another one, that has got its
/// rules and scripts already, and keeps them.
pub fn apply_filter(tab: &WebView, hooks: &Hooks, blocker: &Blocker, page: &str) {
    let webview = tab.webview();
    let next_page = is_loading(tab).then(|| address(&webview)).flatten();
    set_filter(&webview, hooks.id, &hooks.scripts, blocker, next_page.as_deref().unwrap_or(page));
}

/// The next page may have failed or become a download, so that this one stays.
pub fn restore_filter(tab: &WebView, hooks: &Hooks, blocker: &Blocker, page: &str) {
    if !hooks.scripts.borrow().is_for(hooks.id, page) {
        apply_filter(tab, hooks, blocker, page);
    }
}

pub fn address(webview: &WKWebView) -> Option<String> {
    Some(unsafe { webview.URL() }?.absoluteString()?.to_string())
}

pub fn set_filter_for_next_page(webview: &WKWebView, ivars: &NavigationDelegateIvars) {
    let NavigationDelegateIvars { id, scripts, blocker, .. } = ivars;
    if let Some(url) = address(webview) {
        set_filter(webview, *id, scripts, blocker, &url);
    }
}

pub fn set_filter(webview: &WKWebView, id: TabId, scripts: &TabScripts, blocker: &Blocker, page: &str) {
    let pages = scripts.borrow_mut().start(id, page);
    unsafe {
        let content = webview.configuration().userContentController();
        content.removeAllContentRuleLists();
        if let Some(filter) = &*blocker.filter.borrow() {
            filter.rules_for(blocker, &pages).for_each(|rules| content.addContentRuleList(rules));
        }
        // The scripts that wry adds only serve its IPC, which pages must not have.
        content.removeAllUserScripts();
    }
    add_scripts(webview, scripts, blocker, page, page);
}

pub fn add_scripts(webview: &WKWebView, scripts: &TabScripts, blocker: &Blocker, page: &str, url: &str) {
    for script in new_scripts(blocker, scripts, page, url) {
        unsafe {
            let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                WKUserScript::alloc(webview.mtm()),
                &NSString::from_str(&script.source),
                WKUserScriptInjectionTime::AtDocumentStart,
                false,
            );
            webview.configuration().userContentController().addUserScript(&script);
        }
    }
}
