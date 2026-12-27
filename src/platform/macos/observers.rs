// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Watching what a page reports, and what has the keyboard.

use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    ptr,
    rc::Rc,
};

use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
    rc::Retained,
    runtime::{AnyObject, NSObject, NSObjectProtocol},
};
use objc2_app_kit::{NSApplication, NSEventType, NSWindow, NSWorkspace};
use objc2_foundation::{
    NSDictionary, NSKeyValueObservingOptions, NSObjectNSKeyValueObserverRegistration, NSString, ns_string,
};
use objc2_web_kit::WKWebView;
use tao::event_loop::EventLoopProxy;
use wry::{WebView, WebViewExtMacOS};

use crate::{TabId, UserEvent};

const CAMERA: &str = "cameraCaptureState";
const MICROPHONE: &str = "microphoneCaptureState";
const OBSERVED: [&str; 7] = ["URL", "loading", "canGoBack", "canGoForward", "themeColor", CAMERA, MICROPHONE];
/// WebKit has no public way to tell this. If a new version drops it, tabs do not show that they play sound.
const PLAYING: &str = "_isPlayingAudio";

/// What the observer of a tab watches.
fn observed(webview: &WKWebView) -> impl Iterator<Item = &'static str> + use<> {
    let playing = webview.respondsToSelector(sel!(_isPlayingAudio)).then_some(PLAYING);
    OBSERVED.into_iter().chain(playing)
}

pub struct ObserverIvars {
    webview: Retained<WKWebView>,
    id: TabId,
    proxy: EventLoopProxy<UserEvent>,
}

define_class!(
    /// Reports changes of the address, history and loading state.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ObserverIvars]
    pub struct Observer;

    unsafe impl NSObjectProtocol for Observer {}

    impl Observer {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe(
            &self,
            key: Option<&NSString>,
            _object: Option<&AnyObject>,
            _change: Option<&NSDictionary<NSString, AnyObject>>,
            _context: *mut c_void,
        ) {
            let ObserverIvars { webview, id, proxy } = self.ivars();
            let is = |name: &NSString| key.is_some_and(|key| key.isEqualToString(name));
            let event = if is(ns_string!("loading")) {
                UserEvent::Loading(*id, unsafe { webview.isLoading() })
            } else if is(ns_string!("URL")) {
                UserEvent::AddressReported(*id)
            } else if is(ns_string!("themeColor")) {
                UserEvent::ThemeColor(*id, super::theme_color(webview))
            } else if is(&NSString::from_str(PLAYING)) {
                UserEvent::Playing(*id, unsafe { msg_send![&**webview, _isPlayingAudio] })
            } else if is(&NSString::from_str(CAMERA)) || is(&NSString::from_str(MICROPHONE)) {
                UserEvent::RecordingChanged(*id)
            } else {
                UserEvent::Changed(*id)
            };
            let _ = proxy.send_event(event);
        }
    }
);

impl Observer {
    pub fn new(
        mtm: MainThreadMarker,
        webview: Retained<WKWebView>,
        id: TabId,
        proxy: EventLoopProxy<UserEvent>,
    ) -> Retained<Self> {
        let observer = Self::alloc(mtm).set_ivars(ObserverIvars { webview, id, proxy });
        let observer: Retained<Self> = unsafe { msg_send![super(observer), init] };
        for key in observed(&observer.ivars().webview) {
            unsafe {
                observer.ivars().webview.addObserver_forKeyPath_options_context(
                    &observer,
                    &NSString::from_str(key),
                    NSKeyValueObservingOptions::New,
                    ptr::null_mut(),
                );
            }
        }
        observer
    }
}

impl Drop for Observer {
    fn drop(&mut self) {
        for key in observed(&self.ivars().webview) {
            unsafe {
                self.ivars().webview.removeObserver_forKeyPath(self, &NSString::from_str(key));
            }
        }
    }
}

pub struct FocusObserverIvars {
    window: Retained<NSWindow>,
    shell: Retained<WKWebView>,
    /// The other page of Alp itself.
    pub front: RefCell<Option<Retained<WKWebView>>>,
    shell_focused: Rc<Cell<bool>>,
    proxy: EventLoopProxy<UserEvent>,
}

define_class!(
    /// Records whether the toolbar has the keyboard, and keeps pages from taking it: WebKit gives
    /// it to a new tab whose page focuses a field, even if the user is typing an address.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = FocusObserverIvars]
    pub struct FocusObserver;

    unsafe impl NSObjectProtocol for FocusObserver {}

    impl FocusObserver {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe(
            &self,
            _key: Option<&NSString>,
            _object: Option<&AnyObject>,
            _change: Option<&NSDictionary<NSString, AnyObject>>,
            _context: *mut c_void,
        ) {
            let FocusObserverIvars { window, shell, front, shell_focused, proxy } = self.ivars();
            let focused = window.firstResponder().and_then(|view| view.downcast::<WKWebView>().ok());
            let Some(focused) = focused else { return };
            // Otherwise keys that the page ignores go to tao's view, which has macOS interpret them
            // again. That types a control character for Home and End.
            unsafe { focused.setNextResponder(Some(window)) };
            if focused == *shell || front.borrow().as_ref() == Some(&focused) {
                shell_focused.set(true);
            } else if shell_focused.get() && !user_moves_focus(self.mtm()) {
                let front = front.borrow();
                let own = front.as_ref().filter(|front| !front.isHidden()).unwrap_or(shell);
                window.makeFirstResponder(Some(own));
            } else {
                shell_focused.set(false);
                let _ = proxy.send_event(UserEvent::FocusMoved);
            }
        }
    }
);

/// Whether this page has the keyboard.
pub fn has_focus(tab: &WebView) -> bool {
    let webview: Retained<WKWebView> = Retained::into_super(tab.webview());
    let responder = webview.window().and_then(|window| window.firstResponder());
    responder.and_then(|view| view.downcast::<WKWebView>().ok()).is_some_and(|focused| focused == webview)
}

impl FocusObserver {
    pub fn new(
        mtm: MainThreadMarker,
        shell: Retained<WKWebView>,
        shell_focused: Rc<Cell<bool>>,
        proxy: EventLoopProxy<UserEvent>,
    ) -> Retained<Self> {
        let window = shell.window().expect("the toolbar is in the window");
        let ivars = FocusObserverIvars { window, shell, front: RefCell::default(), shell_focused, proxy };
        let observer = Self::alloc(mtm).set_ivars(ivars);
        let observer: Retained<Self> = unsafe { msg_send![super(observer), init] };
        unsafe {
            observer.ivars().window.addObserver_forKeyPath_options_context(
                &observer,
                ns_string!("firstResponder"),
                NSKeyValueObservingOptions::New,
                ptr::null_mut(),
            );
        }
        observer
    }
}

impl Drop for FocusObserver {
    fn drop(&mut self) {
        unsafe {
            self.ivars().window.removeObserver_forKeyPath(self, ns_string!("firstResponder"));
        }
    }
}

/// Whether the event being handled is a click. VoiceOver moves the focus without one.
fn user_moves_focus(mtm: MainThreadMarker) -> bool {
    let event = NSApplication::sharedApplication(mtm).currentEvent();
    let clicked = event.is_some_and(|event| {
        matches!(
            event.r#type(),
            NSEventType::LeftMouseDown | NSEventType::RightMouseDown | NSEventType::OtherMouseDown
        )
    });
    clicked || NSWorkspace::sharedWorkspace().isVoiceOverEnabled()
}
