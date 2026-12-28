// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What WebKit asks and tells about the pages of a tab.

use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    ptr,
    rc::Rc,
};

use block2::{Block, RcBlock};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, ffi, msg_send, sel,
    rc::Retained,
    runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject, Sel},
};
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSEventModifierFlags, NSTextField};
use objc2_foundation::{
    NSData, NSDictionary, NSError, NSKeyValueObservingOptions, NSObjectNSKeyValueObserverRegistration, NSPoint,
    NSProgress, NSProgressReporting, NSRect, NSSize, NSString, NSURL, NSURLErrorCancelled, NSURLErrorDomain,
    NSURLErrorFailingURLErrorKey, NSURLRequest, NSURLResponse, ns_string,
};
use objc2_web_kit::{
    WKBackForwardListItem, WKContentWorld, WKDownload, WKDownloadDelegate, WKFrameInfo, WKNavigation,
    WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate, WKNavigationResponse, WKNavigationType,
    WKUIDelegate, WKWebView,
};
use tao::event_loop::EventLoopProxy;

use super::{
    super::{
        error_page,
        rules::{TabScripts, Verdict, direction, judge_page, open_from_page},
    },
    Counter,
    filter::{add_scripts, address, set_filter, set_filter_for_next_page},
};
use crate::{TabId, UserEvent, blocker::Blocker, engine};

/// What WebKit calls the middle button.
const MIDDLE_BUTTON: isize = 4;

/// A download that has not ended.
struct Running {
    path: PathBuf,
    download: Retained<WKDownload>,
    /// The file that WebKit writes, once there is something in it. The user can put another one in its place.
    file: Option<FileId>,
}

/// The disk and the number of a file there, which it keeps when it moves.
type FileId = (u64, u64);

fn file_id(path: &Path) -> Option<FileId> {
    fs::symlink_metadata(path).ok().map(|file| (file.dev(), file.ino()))
}

thread_local! {
    static DOWNLOADS: RefCell<Vec<Running>> = const { RefCell::new(Vec::new()) };
}

pub struct NavigationDelegateIvars {
    pub inner: Retained<ProtocolObject<dyn WKNavigationDelegate>>,
    pub id: TabId,
    pub proxy: EventLoopProxy<UserEvent>,
    pub blocker: Rc<Blocker>,
    pub scripts: TabScripts,
    pub counter: Rc<Counter>,
    /// The address of a blocked page whose notice is about to load, so that this is not blocked, too.
    pub notice: RefCell<Option<String>>,
    /// The entry of the page on screen in the history.
    pub on_screen: RefCell<Option<Retained<WKBackForwardListItem>>>,
    /// Whether the page on screen is the answer to what a form has sent, and whether the next one is.
    pub from_form: Cell<(bool, bool)>,
}

define_class!(
    /// Reports which page is on screen, blocks its ads, and shows an error when one fails, which WebKit
    /// leaves blank. The rest goes to wry's delegate.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = NavigationDelegateIvars]
    pub struct NavigationDelegate;

    unsafe impl NSObjectProtocol for NavigationDelegate {}

    impl NavigationDelegate {
        #[unsafe(method(respondsToSelector:))]
        fn responds_to_selector(&self, selector: Sel) -> bool {
            let own: bool = unsafe { msg_send![super(self), respondsToSelector: selector] };
            own || self.ivars().inner.respondsToSelector(selector)
        }

        #[unsafe(method(forwardingTargetForSelector:))]
        fn forwarding_target(&self, _selector: Sel) -> *const AnyObject {
            Retained::as_ptr(&self.ivars().inner).cast()
        }
    }

    impl NavigationDelegate {
        // WebKit has no public method for this. If a new version drops it, the toolbar shows no number.
        #[unsafe(method(_webView:contentRuleListWithIdentifier:performedAction:forURL:))]
        fn rules_applied(&self, _webview: &WKWebView, rules: &NSString, action: &NSObject, url: &NSURL) {
            if !action.respondsToSelector(sel!(blockedLoad)) || !unsafe { msg_send![action, blockedLoad] } {
                return;
            }
            let NavigationDelegateIvars { id, proxy, counter, .. } = self.ivars();
            let url = url.absoluteString().map(|url| url.to_string()).unwrap_or_default();
            let blocked = (url, rules.to_string());
            // Several sets of rules can block the same request.
            let last = counter.last.replace(blocked.clone());
            if last.0 == blocked.0 && last.1 != blocked.1 {
                return;
            }
            counter.count.set(counter.count.get() + 1);
            if !counter.reported.replace(true) {
                let _ = proxy.send_event(UserEvent::Blocked(*id));
            }
        }
    }

    unsafe impl WKNavigationDelegate for NavigationDelegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(
            &self,
            webview: &WKWebView,
            action: &WKNavigationAction,
            decide: &Block<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let NavigationDelegateIvars { inner, id, blocker, scripts, proxy, .. } = self.ivars();
            // The page itself starts over with its own scripts, and a new window has none of these.
            let is_page = unsafe { action.targetFrame() }.map(|frame| unsafe { frame.isMainFrame() });
            let request = unsafe { action.request() };
            let url = request.URL().and_then(|url| url.absoluteString());
            if is_page == Some(true) {
                let sends = request.HTTPMethod().is_some_and(|method| !method.isEqualToString(ns_string!("GET")));
                let from_form = &self.ivars().from_form;
                from_form.set((from_form.get().0, sends));
            }
            let is_link = unsafe { action.navigationType() } == WKNavigationType::LinkActivated;
            let held = unsafe { action.modifierFlags() };
            let has_command = held.contains(NSEventModifierFlags::Command);
            let has_shift = held.contains(NSEventModifierFlags::Shift) && !has_command;
            let opens_tab = has_command || unsafe { action.buttonNumber() } == MIDDLE_BUTTON;
            if is_link
                && let Some(url) = url.as_ref().map(|url| url.to_string())
                && (has_shift || opens_tab || is_page == Some(true) && blocker.leaves_pinned(*id, &url))
                // WebKit decides about other addresses, such as those of files, which websites must not open.
                && (url.starts_with("https://") || url.starts_with("http://"))
            {
                decide.call((WKNavigationActionPolicy::Cancel,));
                // WebKit tells no keys and buttons of clicks that a page only pretends.
                let event = if opens_tab && !has_shift { UserEvent::OpenFrom } else { UserEvent::PeekAt };
                let _ = proxy.send_event(event(*id, url));
                return;
            }
            match (is_page, url.map(|url| url.to_string())) {
                (Some(false), Some(url)) => {
                    if let Some(page) = address(webview) {
                        add_scripts(webview, scripts, blocker, &page, &url);
                    }
                }
                (Some(true), Some(url)) if self.replace_page(webview, action, &url) => {
                    decide.call((WKNavigationActionPolicy::Cancel,));
                    return;
                }
                // WebKit hides elements by the rules it has when it asks for the page, before it starts.
                (Some(true), Some(url))
                    if !unsafe { action.shouldPerformDownload() } && !scripts.borrow().is_for(*id, &url) =>
                {
                    set_filter(webview, *id, scripts, blocker, &url);
                }
                _ => {}
            }
            unsafe {
                inner.webView_decidePolicyForNavigationAction_decisionHandler(webview, action, decide);
            }
        }

        #[unsafe(method(webView:didStartProvisionalNavigation:))]
        fn started(&self, webview: &WKWebView, navigation: Option<&WKNavigation>) {
            let NavigationDelegateIvars { inner, .. } = self.ivars();
            if inner.respondsToSelector(sel!(webView:didStartProvisionalNavigation:)) {
                unsafe { inner.webView_didStartProvisionalNavigation(webview, navigation) };
            }
            set_filter_for_next_page(webview, self.ivars());
        }

        #[unsafe(method(webView:didReceiveServerRedirectForProvisionalNavigation:))]
        fn redirected(&self, webview: &WKWebView, _navigation: Option<&WKNavigation>) {
            set_filter_for_next_page(webview, self.ivars());
        }

        #[unsafe(method(webView:didCommitNavigation:))]
        fn committed(&self, webview: &WKWebView, navigation: Option<&WKNavigation>) {
            let NavigationDelegateIvars { inner, id, proxy, counter, notice, on_screen, .. } = self.ivars();
            *on_screen.borrow_mut() = unsafe { webview.backForwardList().currentItem() };
            let from_form = &self.ivars().from_form;
            from_form.set((from_form.get().1, from_form.get().1));
            // The notice stands for one blocked request.
            counter.count.set(notice.take().is_some().into());
            // WebKit has none for some pages that it had kept in memory, and wry cannot take that.
            if navigation.is_some() {
                unsafe { inner.webView_didCommitNavigation(webview, navigation) };
            }
            if let Some(url) = unsafe { webview.URL() }.and_then(|url| url.absoluteString()) {
                let _ = proxy.send_event(UserEvent::Committed(*id, url.to_string()));
            }
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn finished(&self, webview: &WKWebView, navigation: Option<&WKNavigation>) {
            if navigation.is_some() {
                unsafe { self.ivars().inner.webView_didFinishNavigation(webview, navigation) };
            }
        }

        #[unsafe(method(webView:navigationAction:didBecomeDownload:))]
        fn action_became_download(&self, webview: &WKWebView, action: &WKNavigationAction, download: &WKDownload) {
            unsafe { self.ivars().inner.webView_navigationAction_didBecomeDownload(webview, action, download) };
            DownloadDelegate::attach(self.mtm(), download);
        }

        #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
        fn response_became_download(
            &self,
            webview: &WKWebView,
            response: &WKNavigationResponse,
            download: &WKDownload,
        ) {
            unsafe { self.ivars().inner.webView_navigationResponse_didBecomeDownload(webview, response, download) };
            DownloadDelegate::attach(self.mtm(), download);
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn failed(&self, webview: &WKWebView, _navigation: Option<&WKNavigation>, error: &NSError) {
            // Pages also "fail" when the user stops them or when they turn into a download.
            let network = error.domain().isEqualToString(unsafe { NSURLErrorDomain });
            if !network || error.code() == NSURLErrorCancelled {
                return;
            }
            let address = error
                .userInfo()
                .objectForKey(unsafe { NSURLErrorFailingURLErrorKey })
                .and_then(|url| url.downcast::<NSURL>().ok());
            if let Some(address) = address {
                if let Some(url) = address.absoluteString() {
                    let NavigationDelegateIvars { id, proxy, .. } = self.ivars();
                    let _ = proxy.send_event(UserEvent::Failed(*id, url.to_string()));
                }
                show_page_error(webview, &address, &error.localizedDescription().to_string());
            }
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn crashed(&self, webview: &WKWebView) {
            if let Some(address) = unsafe { webview.URL() } {
                if let Some(url) = address.absoluteString() {
                    let NavigationDelegateIvars { id, proxy, .. } = self.ivars();
                    let _ = proxy.send_event(UserEvent::Failed(*id, url.to_string()));
                }
                show_page_error(webview, &address, "The page crashed.");
            }
        }
    }
);

impl NavigationDelegate {
    pub fn new(mtm: MainThreadMarker, ivars: NavigationDelegateIvars) -> Retained<Self> {
        let delegate = Self::alloc(mtm).set_ivars(ivars);
        unsafe { msg_send![super(delegate), init] }
    }

    /// Loads a notice or a cleaner address in place of a page, if the ad blocker wants that. Returns whether
    /// it does.
    fn replace_page(&self, webview: &WKWebView, action: &WKNavigationAction, url: &str) -> bool {
        let NavigationDelegateIvars { id, proxy, blocker, notice, on_screen, .. } = self.ivars();
        if notice.borrow().as_deref() == Some(url) {
            return false;
        }
        let request = unsafe { action.request() };
        let method = request.HTTPMethod().map_or("GET".to_owned(), |method| method.to_string());
        match judge_page(blocker, url, &method) {
            Verdict::Show => false,
            Verdict::Block => {
                if unsafe { action.navigationType() } == WKNavigationType::BackForward {
                    let history = unsafe { webview.backForwardList() };
                    let item_at = |index: i32| unsafe { history.itemAtIndex(index as isize) };
                    let is_shown = |index| Some(item_at(index)? == *on_screen.borrow().as_ref()?);
                    if let Some(next) = direction(is_shown).and_then(item_at) {
                        unsafe { webview.goToBackForwardListItem(&next) };
                        return true;
                    }
                }
                *notice.borrow_mut() = Some(url.to_owned());
                let _ = proxy.send_event(UserEvent::Failed(*id, url.to_owned()));
                let html = NSString::from_str(engine::BLOCKED_PAGE);
                unsafe { webview.loadSimulatedRequest_responseHTMLString(&request, &html) };
                true
            }
            Verdict::Clean(clean) => {
                if method != "GET" {
                    return false;
                }
                let source = unsafe { action.sourceFrame() };
                let opener = source.as_ref().and_then(|frame| unsafe { frame.webView() });
                let is_popup = opener.is_some_and(|opener| *opener != *webview);
                // The tab has the address beforehand if Alp asked for it.
                if !is_popup && address(webview).as_deref() == Some(url) {
                    let Some(clean) = NSURL::URLWithString(&NSString::from_str(&clean)) else { return false };
                    unsafe { webview.loadRequest(&NSURLRequest::requestWithURL(&clean)) };
                    return true;
                }
                // Links that hide where the visit comes from stay as they are.
                let is_link = unsafe { action.navigationType() } == WKNavigationType::LinkActivated
                    && source.is_some_and(|frame| unsafe { frame.isMainFrame() })
                    && request.valueForHTTPHeaderField(ns_string!("Referer")).is_some();
                let replaces = is_popup || is_link;
                if replaces {
                    unsafe {
                        webview.evaluateJavaScript_inFrame_inContentWorld_completionHandler(
                            &NSString::from_str(&open_from_page(&clean)),
                            None,
                            &WKContentWorld::defaultClientWorld(self.mtm()),
                            None,
                        );
                    }
                }
                replaces
            }
        }
    }
}

/// Ends the download to this file, if there is one. WebKit neither tells its delegate of the end nor deletes what is
/// there already.
pub fn cancel_download(file: &Path, proxy: &EventLoopProxy<UserEvent>) {
    let found = DOWNLOADS.with_borrow_mut(|downloads| {
        let place = downloads.iter().position(|running| running.path == file)?;
        Some(downloads.swap_remove(place))
    });
    let Some(Running { path, download, file }) = found else { return };
    let url = unsafe { download.originalRequest() }.and_then(|request| request.URL()?.absoluteString());
    let url = url.map(|url| url.to_string()).unwrap_or_default();
    let proxy = proxy.clone();
    let done = RcBlock::new(move |_: *mut NSData| {
        if file.is_some()
            && file_id(&path) == file
            && let Err(error) = fs::remove_file(&path)
        {
            eprintln!("alp: cannot delete an unfinished download: {error}");
        }
        let (url, path) = (url.clone(), Some(path.clone()));
        let _ = proxy.send_event(UserEvent::Downloaded { url, path, success: false });
    });
    unsafe { download.cancel(Some(&done)) };
}

fn forget_download(ended: &WKDownload) {
    DOWNLOADS.with_borrow_mut(|downloads| downloads.retain(|running| !ptr::eq(&*running.download, ended)));
}

pub struct DownloadDelegateIvars {
    inner: Retained<ProtocolObject<dyn WKDownloadDelegate>>,
    progress: Retained<NSProgress>,
}

define_class!(
    /// Tells wry's delegate about failed downloads in the way that it needs, and notes which file each one writes. The
    /// rest goes there as it is.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = DownloadDelegateIvars]
    pub struct DownloadDelegate;

    unsafe impl NSObjectProtocol for DownloadDelegate {}

    impl DownloadDelegate {
        #[unsafe(method(respondsToSelector:))]
        fn responds_to_selector(&self, selector: Sel) -> bool {
            let own: bool = unsafe { msg_send![super(self), respondsToSelector: selector] };
            own || self.ivars().inner.respondsToSelector(selector)
        }

        #[unsafe(method(forwardingTargetForSelector:))]
        fn forwarding_target(&self, _selector: Sel) -> *const AnyObject {
            Retained::as_ptr(&self.ivars().inner).cast()
        }
    }

    impl DownloadDelegate {
        /// Called when more of the download has arrived. The file is not there before.
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe(
            &self,
            _key: Option<&NSString>,
            _object: Option<&AnyObject>,
            _change: Option<&NSDictionary<NSString, AnyObject>>,
            _context: *mut c_void,
        ) {
            let progress = &self.ivars().progress;
            DOWNLOADS.with_borrow_mut(|downloads| {
                let own = downloads.iter_mut().find(|running| running.download.progress() == *progress);
                if let Some(running) = own.filter(|running| running.file.is_none()) {
                    running.file = file_id(&running.path);
                }
            });
        }
    }

    unsafe impl WKDownloadDelegate for DownloadDelegate {
        #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
        fn decide_destination(
            &self,
            download: &WKDownload,
            response: &NSURLResponse,
            name: &NSString,
            decide: &Block<dyn Fn(*mut NSURL)>,
        ) {
            let (known, decide) = (download.retain(), decide.copy());
            let decide = RcBlock::new(move |file: *mut NSURL| {
                if let Some(path) = unsafe { file.as_ref() }.and_then(|file| file.path()) {
                    let running = Running { path: path.to_string().into(), download: known.clone(), file: None };
                    DOWNLOADS.with_borrow_mut(|downloads| downloads.push(running));
                }
                decide.call((file,));
            });
            unsafe {
                self.ivars().inner.download_decideDestinationUsingResponse_suggestedFilename_completionHandler(
                    download, response, name, &decide,
                );
            }
        }

        #[unsafe(method(downloadDidFinish:))]
        fn finished(&self, download: &WKDownload) {
            forget_download(download);
            unsafe { self.ivars().inner.downloadDidFinish(download) };
        }

        #[unsafe(method(download:didFailWithError:resumeData:))]
        fn failed(&self, download: &WKDownload, error: &NSError, resume_data: Option<&NSData>) {
            forget_download(download);
            // Most failed downloads cannot go on later, and wry cannot take that.
            let none = NSData::new();
            let resume_data = Some(resume_data.unwrap_or(&none));
            unsafe { self.ivars().inner.download_didFailWithError_resumeData(download, error, resume_data) };
        }
    }
);

impl DownloadDelegate {
    /// Takes the place of wry's delegate. WebKit only refers to it weakly, so the download itself keeps it. It then
    /// also tells of the end after its tab has closed.
    fn attach(mtm: MainThreadMarker, download: &WKDownload) {
        static KEY: u8 = 0;
        let Some(inner) = (unsafe { download.delegate() }) else { return };
        let delegate = Self::alloc(mtm).set_ivars(DownloadDelegateIvars { inner, progress: download.progress() });
        let delegate: Retained<Self> = unsafe { msg_send![super(delegate), init] };
        unsafe {
            delegate.ivars().progress.addObserver_forKeyPath_options_context(
                &delegate,
                ns_string!("completedUnitCount"),
                NSKeyValueObservingOptions::New,
                ptr::null_mut(),
            );
            download.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            ffi::objc_setAssociatedObject(
                ptr::from_ref(download).cast_mut().cast(),
                ptr::from_ref(&KEY).cast(),
                Retained::as_ptr(&delegate).cast_mut().cast(),
                ffi::OBJC_ASSOCIATION_RETAIN_NONATOMIC,
            );
        }
    }
}

impl Drop for DownloadDelegate {
    fn drop(&mut self) {
        unsafe {
            self.ivars().progress.removeObserver_forKeyPath(self, ns_string!("completedUnitCount"));
        }
    }
}

/// Keeps the address, so that reloading tries it again.
fn show_page_error(webview: &WKWebView, address: &NSURL, reason: &str) {
    let host = address.host().map(|host| host.to_string()).unwrap_or_default();
    let html = error_page(&host, reason);
    let request = NSURLRequest::requestWithURL(address);
    unsafe {
        webview.loadSimulatedRequest_responseHTMLString(&request, &NSString::from_str(&html))
    };
}

pub struct UiDelegateIvars {
    inner: Retained<ProtocolObject<dyn WKUIDelegate>>,
    id: TabId,
    proxy: EventLoopProxy<UserEvent>,
}

define_class!(
    /// Shows JavaScript dialogs, which wry leaves out. The rest goes to wry's delegate.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = UiDelegateIvars]
    pub struct UiDelegate;

    unsafe impl NSObjectProtocol for UiDelegate {}

    impl UiDelegate {
        #[unsafe(method(respondsToSelector:))]
        fn responds_to_selector(&self, selector: Sel) -> bool {
            let own: bool = unsafe { msg_send![super(self), respondsToSelector: selector] };
            own || self.ivars().inner.respondsToSelector(selector)
        }

        #[unsafe(method(forwardingTargetForSelector:))]
        fn forwarding_target(&self, _selector: Sel) -> *const AnyObject {
            Retained::as_ptr(&self.ivars().inner).cast()
        }
    }

    unsafe impl WKUIDelegate for UiDelegate {
        #[unsafe(method(webViewDidClose:))]
        fn closed(&self, _webview: &WKWebView) {
            let _ = self.ivars().proxy.send_event(UserEvent::Closed(self.ivars().id));
        }

        #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn alert(
            &self,
            _webview: &WKWebView,
            message: &NSString,
            frame: &WKFrameInfo,
            done: &Block<dyn Fn()>,
        ) {
            dialog(self.mtm(), frame, message, false).runModal();
            done.call(());
        }

        #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn confirm(
            &self,
            _webview: &WKWebView,
            message: &NSString,
            frame: &WKFrameInfo,
            done: &Block<dyn Fn(Bool)>,
        ) {
            let answer = dialog(self.mtm(), frame, message, true).runModal();
            done.call((Bool::new(answer == NSAlertFirstButtonReturn),));
        }

        #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
        fn prompt(
            &self,
            _webview: &WKWebView,
            message: &NSString,
            default: Option<&NSString>,
            frame: &WKFrameInfo,
            done: &Block<dyn Fn(*mut NSString)>,
        ) {
            let mtm = self.mtm();
            let dialog = dialog(mtm, frame, message, true);
            let field = NSTextField::initWithFrame(
                NSTextField::alloc(mtm),
                NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(280.0, 24.0)),
            );
            field.setStringValue(default.unwrap_or(ns_string!("")));
            dialog.setAccessoryView(Some(&field));
            dialog.window().setInitialFirstResponder(Some(&field));
            if dialog.runModal() == NSAlertFirstButtonReturn {
                done.call((Retained::as_ptr(&field.stringValue()).cast_mut(),));
            } else {
                done.call((ptr::null_mut(),));
            }
        }
    }
);

impl UiDelegate {
    pub fn new(
        mtm: MainThreadMarker,
        inner: Retained<ProtocolObject<dyn WKUIDelegate>>,
        id: TabId,
        proxy: EventLoopProxy<UserEvent>,
    ) -> Retained<Self> {
        let delegate = Self::alloc(mtm).set_ivars(UiDelegateIvars { inner, id, proxy });
        unsafe { msg_send![super(delegate), init] }
    }
}

/// Names the site, so that a page cannot pass its dialog off as one of Alp's.
fn dialog(
    mtm: MainThreadMarker,
    frame: &WKFrameInfo,
    message: &NSString,
    can_cancel: bool,
) -> Retained<NSAlert> {
    let host = unsafe { frame.securityOrigin().host() }.to_string();
    let site = if host.is_empty() { "This page" } else { &host };
    let dialog = NSAlert::new(mtm);
    dialog.setMessageText(&NSString::from_str(&format!("{site} says")));
    dialog.setInformativeText(message);
    dialog.addButtonWithTitle(ns_string!("OK"));
    if can_cancel {
        dialog.addButtonWithTitle(ns_string!("Cancel"));
    }
    dialog
}
