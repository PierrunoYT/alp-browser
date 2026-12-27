// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Blocks ads in WebView2, which has to ask about each request. Scripts that a site needs to work are
//! replaced with harmless ones.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    env,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::Command,
    rc::Rc,
    time::Instant,
};

use adblock::{Engine, request::Request};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use serde_json::{Value, json};
use tao::event_loop::EventLoopProxy;
use webview2_com::{
    AddScriptToExecuteOnDocumentCreatedCompletedHandler, CallDevToolsProtocolMethodCompletedHandler,
    ContentLoadingEventHandler, DOMContentLoadedEventHandler, DevToolsProtocolEventReceivedEventHandler,
    Microsoft::Web::WebView2::Win32::*,
    NavigationCompletedEventHandler, NavigationStartingEventHandler, WebResourceRequestedEventHandler,
    take_pwstr,
};
use windows::{
    Win32::{System::Threading::CREATE_NO_WINDOW, UI::Shell::SHCreateMemStream},
    core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR, w},
};
use wry::{WebView, WebViewExtWindows};

use super::RunningDownload;
use crate::{
    UserEvent,
    blocker::{Blocker, ListText},
    boosts,
    engine::{self, PageScript},
};

pub type Filter = Engine;
pub type PreparedList = Engine;

/// Makes an object whose `next` hides what matches the given selectors, and then waits for new classes and
/// ids in the page. The website may have made them up, so only use them to look up what to hide. There are never too
/// many at once.
const WATCHER: &str = include_str!("../watcher.js");

/// Where scripts run that the page must not see or change.
const WORLD: &str = "alp";

pub fn prepare_list(lists: Vec<ListText>, _allowed_sites: Vec<String>) -> PreparedList {
    engine::build(&lists)
}

pub fn install_list(blocker: &Rc<Blocker>, list: PreparedList, _proxy: &EventLoopProxy<UserEvent>) {
    *blocker.filter.borrow_mut() = Some(list);
}

pub fn engine(filter: &Filter) -> &Engine {
    filter
}

/// Windows has had `curl` since version 1803. The full path keeps other programs of that name out.
pub fn curl() -> Command {
    let windows = env::var_os("SystemRoot").map_or_else(|| r"C:\Windows".into(), PathBuf::from);
    let mut command = Command::new(windows.join(r"System32\curl.exe"));
    command.creation_flags(CREATE_NO_WINDOW.0);
    command
}

/// The ad blocker of a tab.
pub struct TabBlocker {
    /// The running downloads of the tab, which the ad blocker does not need.
    pub downloads: Rc<RefCell<Vec<RunningDownload>>>,
    /// Whether the next page is the first one of a popup.
    pub opening: Rc<Cell<bool>>,
    /// The first page of the tab, until WebView2 starts to load it.
    pub first: Rc<RefCell<Option<FirstPage>>>,
    /// Whether the process of the page has crashed. WebView2 does not answer some calls then.
    pub crashed: Rc<Cell<bool>>,
    /// Tells the user something about the page.
    notify: Rc<dyn Fn(&'static str)>,
    pub requests: Requests,
    scripts: Rc<RefCell<Scripts>>,
}

impl Drop for TabBlocker {
    fn drop(&mut self) {
        // The page that wants a popup waits for it, also if the user has closed that already.
        self.first.take();
    }
}

/// A page that WebView2 should have started to load. Usually, it does so within a moment.
pub struct FirstPage {
    /// Loads it.
    pub start: Rc<dyn Fn()>,
    /// Whether Alp has stopped waiting for its scripts.
    pub retried: bool,
    /// When to do something about it.
    pub due: Instant,
}

/// How many requests of the page were blocked.
#[derive(Default)]
struct Counter {
    count: Cell<u32>,
    /// Whether the toolbar shows an older number and knows about it.
    reported: Cell<bool>,
    /// Whether the next page is the notice in place of a blocked one.
    notice: Cell<bool>,
}

/// The number of blocked requests, for the toolbar to show.
pub fn blocked_requests(hooks: &TabBlocker) -> Option<u32> {
    let counter = &hooks.requests.counter;
    counter.reported.set(false);
    Some(counter.count.get())
}

impl TabBlocker {
    /// Like `prepare`, for the first page of a popup. WebView2 loads that without asking about the request, but
    /// its DevTools do ask.
    pub fn prepare_popup(
        &self,
        webview: &ICoreWebView2,
        url: &str,
        load: impl FnOnce() + 'static,
    ) -> windows::core::Result<()> {
        let target = webview.clone();
        let (Requests { blocker, counter, next_page, .. }, opening) = (self.requests.clone(), self.opening.clone());
        *next_page.borrow_mut() = Some((0, without_fragment(url.to_owned())));
        self.prepare(webview, url, move || {
            opening.set(true);
            let paused = DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |webview, args| {
                let (Some(webview), Some(args)) = (webview, args) else { return Ok(()) };
                let mut event = PWSTR::null();
                let event = unsafe { args.ParameterObjectAsJson(&mut event) }.map(|()| take_pwstr(event));
                answer_popup(&webview, &blocker, &counter, opening.get(), &event.unwrap_or_default());
                Ok(())
            }));
            let listening = unsafe {
                target
                    .GetDevToolsProtocolEventReceiver(w!("Fetch.requestPaused"))
                    .and_then(|receiver| receiver.add_DevToolsProtocolEventReceived(&paused, &mut 0))
            };
            // Without this, the popup must still open.
            let report = |error| eprintln!("alp: cannot check the first page of a popup: {error}");
            if let Err(error) = listening {
                report(error);
                load();
                return Ok(());
            }
            let parameters = json!({ "patterns": [{ "resourceType": "Document" }] });
            ask(&target, w!("Fetch.enable"), parameters, move |enabled| {
                if let Err(error) = enabled {
                    report(error);
                }
                load();
            });
            Ok(())
        })
    }

    /// Calls `load` when the scripts for the page at this address are in place. Without this, the first page
    /// of a tab misses them: WebView2 only adds scripts in time if the page gets a new process.
    pub fn prepare(
        &self,
        webview: &ICoreWebView2,
        url: &str,
        load: impl FnOnce() -> windows::core::Result<()> + 'static,
    ) -> windows::core::Result<()> {
        add_scripts(webview, &self.requests.blocker, &self.scripts, url, url, load)
    }

    /// Replaces the scripts after the filter or the settings have changed, and then calls `next`. Waiting for
    /// the next page would be too late if that has the same address.
    fn refresh(
        &self,
        webview: &ICoreWebView2,
        url: &str,
        next: impl FnOnce() -> windows::core::Result<()> + 'static,
    ) -> windows::core::Result<()> {
        remove_scripts(webview, &self.scripts, |_| true);
        self.prepare(webview, url, next)
    }
}

/// Uses the current filter and settings from the next page on.
pub fn apply_filter(tab: &WebView, hooks: &TabBlocker, _blocker: &Blocker, page: &str) {
    let webview = tab.webview();
    let next_page = hooks.requests.next_page.borrow().as_ref().map(|(_, url)| url.clone());
    let refreshed = hooks.refresh(&webview, page, || Ok(()));
    // The one that is loading would come too soon for them.
    let refreshed = refreshed.and_then(|()| next_page.map_or(Ok(()), |url| hooks.prepare(&webview, &url, || Ok(()))));
    if let Err(error) = refreshed {
        eprintln!("alp: cannot update the ad blocker of a tab: {error}");
    }
}

/// Loads the page at this address again when its scripts are up to date.
pub fn reload(tab: &WebView, hooks: &TabBlocker, page: &str) -> wry::Result<()> {
    let webview = tab.webview();
    let target = webview.clone();
    let reload = move || unsafe { target.Reload() };
    Ok(if hooks.crashed.get() { reload() } else { hooks.refresh(&webview, page, reload) }?)
}

/// Loads the page at this address again with the current filter and settings.
pub fn reload_without_cache(tab: &WebView, hooks: &TabBlocker, page: &str) -> wry::Result<()> {
    let webview = tab.webview();
    let (target, fallback, notify) = (webview.clone(), webview.clone(), hooks.notify.clone());
    let reload = move || {
        notify("Reloaded, but maybe with older content from the cache");
        unsafe { fallback.Reload() }
    };
    if hooks.crashed.get() {
        return Ok(reload()?);
    }
    Ok(hooks.refresh(&webview, page, move || {
        let reload = move |error: windows::core::Error| {
            eprintln!("alp: cannot reload without the cache: {error}");
            reload()
        };
        let failed = reload.clone();
        let completed = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, _| {
            result.or_else(failed)
        }));
        let parameters = HSTRING::from(json!({ "ignoreCache": true }).to_string());
        unsafe { target.CallDevToolsProtocolMethod(w!("Page.reload"), &parameters, &completed) }.or_else(reload)
    })?)
}

/// Calls `blocked` when the number of blocked requests has changed since the toolbar last asked for it.
pub fn attach(
    webview: &ICoreWebView2,
    blocker: &Rc<Blocker>,
    blocked: impl Fn() + 'static,
    notify: impl Fn(&'static str) + 'static,
) -> windows::core::Result<TabBlocker> {
    let mut token = 0;
    unsafe {
        let requests = Requests {
            blocker: blocker.clone(),
            counter: Rc::default(),
            next_page: Rc::default(),
            blocked: Rc::new(blocked),
        };
        let (next_page, starting) = (requests.next_page.clone(), requests.next_page.clone());
        let tab = TabBlocker {
            downloads: Rc::default(),
            opening: Rc::default(),
            first: Rc::default(),
            crashed: Rc::default(),
            notify: Rc::new(notify),
            requests,
            scripts: Rc::default(),
        };
        let (scripts, scripting, first) = (tab.scripts.clone(), blocker.clone(), tab.first.clone());
        // Whether the first page of a popup is over, without anything to show.
        let is_over = Rc::new(Cell::new(false));
        let (over, opening) = (is_over.clone(), tab.opening.clone());
        webview.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |webview, args| {
                *first.borrow_mut() = None;
                let (Some(webview), Some(args)) = (webview, args) else { return Ok(()) };
                let mut is_cancelled = BOOL::default();
                args.Cancel(&mut is_cancelled)?;
                if is_cancelled.as_bool() {
                    return Ok(());
                }
                let mut url = PWSTR::null();
                args.Uri(&mut url)?;
                let url = without_fragment(take_pwstr(url));
                let mut navigation = 0;
                args.NavigationId(&mut navigation)?;
                *starting.borrow_mut() = Some((navigation, url.clone()));
                if over.take() {
                    opening.set(false);
                }
                if !scripting.is_active_on(&url) {
                    let boost = boosts::key(&url);
                    remove_scripts(&webview, &scripts, |key| Some(key) != boost.as_deref());
                }
                add_scripts(&webview, &scripting, &scripts, &url, &url, || Ok(()))
            })),
            &mut token,
        )?;
        let (loaded, counter, scripts) = (next_page.clone(), tab.requests.counter.clone(), tab.scripts.clone());
        let (opened, crashed) = (tab.opening.clone(), tab.crashed.clone());
        webview.add_ContentLoading(
            &ContentLoadingEventHandler::create(Box::new(move |webview, _| {
                crashed.set(false);
                let Some(webview) = webview else { return Ok(()) };
                *loaded.borrow_mut() = None;
                if opened.take() {
                    stop_pausing(&webview);
                }
                counter.count.set(counter.notice.take().into());
                let url = source(&webview)?;
                let own = Some(engine::policy_key(&url, &url));
                let keep = [own, engine::site_policy_key(&url), engine::site_key(&url), boosts::key(&url)];
                remove_scripts(&webview, &scripts, |key| !keep.iter().flatten().any(|keep| keep == key));
                Ok(())
            })),
            &mut token,
        )?;
        let (ended, counter) = (next_page, tab.requests.counter.clone());
        let (opening, scripts, scripting) = (tab.opening.clone(), tab.scripts.clone(), blocker.clone());
        webview.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |webview, args| {
                let (Some(webview), Some(args)) = (webview, args) else { return Ok(()) };
                let mut navigation = 0;
                args.NavigationId(&mut navigation)?;
                // Another one may have started in the meantime.
                if ended.borrow_mut().take_if(|(next, _)| *next == navigation).is_some() {
                    counter.notice.set(false);
                    if opening.get() {
                        // It may still become a download, which WebView2 reports after this.
                        is_over.set(true);
                        stop_pausing(&webview);
                    }
                    // The page before stays, but its scripts may be gone.
                    let page = source(&webview)?;
                    add_scripts(&webview, &scripting, &scripts, &page, &page, || Ok(()))?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        let scripting = blocker.clone();
        let scripts = tab.scripts.clone();
        webview.add_FrameNavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |webview, args| {
                let (Some(webview), Some(args)) = (webview, args) else { return Ok(()) };
                let mut url = PWSTR::null();
                args.Uri(&mut url)?;
                let page = source(&webview)?;
                add_scripts(&webview, &scripting, &scripts, &page, &take_pwstr(url), || Ok(()))
            })),
            &mut token,
        )?;

        // Once the page has elements, hides those that the lists name for every site.
        let hiding = blocker.clone();
        webview.cast::<ICoreWebView2_2>()?.add_DOMContentLoaded(
            &DOMContentLoadedEventHandler::create(Box::new(move |webview, _| {
                webview.map_or(Ok(()), |webview| watch_names(webview, hiding.clone()))
            })),
            &mut token,
        )?;
        Ok(tab)
    }
}

/// What the check of each request needs.
#[derive(Clone)]
pub struct Requests {
    blocker: Rc<Blocker>,
    counter: Rc<Counter>,
    /// The address that the tab is about to show, and the ID of the navigation. Until it answers, the previous
    /// page stays, and it does so for good if the user stops this or the answer is a download. The ID is 0 as long
    /// as WebView2 has not started that of a popup.
    next_page: Rc<RefCell<Option<(u64, String)>>>,
    /// Hears when the number of blocked requests has changed since the toolbar last asked for it.
    blocked: Rc<dyn Fn()>,
}

impl Requests {
    /// Checks the requests of the page from now on. WebView2 forgets this when a popup gets its page, but needs the
    /// scripts before that.
    pub fn watch(&self, webview: &ICoreWebView2) -> windows::core::Result<()> {
        let Self { blocker, counter, next_page, blocked } = self.clone();
        unsafe {
            let environment = webview.cast::<ICoreWebView2_2>()?.Environment()?;
            let all = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL;
            // The lists are only about these.
            for addresses in [w!("http://*"), w!("https://*"), w!("ws://*"), w!("wss://*")] {
                match webview.cast::<ICoreWebView2_22>() {
                    // Includes frames from other sites and workers.
                    Ok(webview) => webview.AddWebResourceRequestedFilterWithRequestSourceKinds(
                        addresses,
                        all,
                        COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                    )?,
                    Err(_) => webview.AddWebResourceRequestedFilter(addresses, all)?,
                }
            }
            webview.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |webview, args| {
                    let (Some(webview), Some(args)) = (webview, args) else { return Ok(()) };
                    if !blocker.is_ready() {
                        return Ok(());
                    }
                    let request = args.Request()?;
                    let mut url = PWSTR::null();
                    request.Uri(&mut url)?;
                    let url = take_pwstr(url);
                    let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
                    args.ResourceContext(&mut context)?;
                    let mut method = PWSTR::null();
                    request.Method(&mut method)?;
                    let method = take_pwstr(method);
                    let is_page = context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT
                        && next_page.borrow().as_ref().is_some_and(|(_, next)| *next == url);
                    let verdict = if is_page {
                        judge(&blocker, &url, &url, "document", &method)
                    } else {
                        judge(&blocker, &source(&webview)?, &url, kind(context), &method)
                    };
                    if matches!(verdict, Verdict::Block | Verdict::Replace { .. }) {
                        counter.count.set(counter.count.get() + 1);
                        if !counter.reported.replace(true) {
                            blocked();
                        }
                    }
                    let response = match verdict {
                        Verdict::Allow => return Ok(()),
                        Verdict::Block if is_page => {
                            counter.notice.set(true);
                            let stream = SHCreateMemStream(Some(engine::BLOCKED_PAGE.as_bytes()));
                            let headers = w!("Content-Type: text/html; charset=utf-8\r\nCache-Control: no-store");
                            environment.CreateWebResourceResponse(stream.as_ref(), 403, w!("Blocked"), headers)?
                        }
                        Verdict::Redirect(url) => {
                            // Others may carry data, which the server expects at the original address.
                            if method != "GET" {
                                return Ok(());
                            }
                            let headers = format!(
                                "Location: {url}\r\nCache-Control: no-store\r\n{}",
                                access_headers(&request)?
                            );
                            let headers = HSTRING::from(headers);
                            environment.CreateWebResourceResponse(None, 307, w!("Redirect"), &headers)?
                        }
                        Verdict::Block => {
                            environment.CreateWebResourceResponse(None, 403, w!("Blocked"), w!(""))?
                        }
                        Verdict::Replace { kind, content } => {
                            let headers = HSTRING::from(format!(
                                "Content-Type: {kind}\r\nCache-Control: no-store\r\n{}",
                                access_headers(&request)?
                            ));
                            let stream = SHCreateMemStream(Some(&content));
                            environment.CreateWebResourceResponse(stream.as_ref(), 200, w!("OK"), &headers)?
                        }
                    };
                    args.SetResponse(&response)
                })),
                &mut 0,
            )
        }
    }
}

/// The scripts that WebView2 runs in the page and its frames, before their own ones.
#[derive(Default)]
struct Scripts {
    by_key: HashMap<String, Script>,
    last_number: u32,
}

struct Script {
    /// Tells it apart from an earlier one with the same key, which WebView2 may confirm later.
    number: u32,
    /// Missing until WebView2 has added it.
    id: Option<String>,
}

/// Removes the scripts with these keys.
fn remove_scripts(webview: &ICoreWebView2, scripts: &RefCell<Scripts>, is_old: impl Fn(&str) -> bool) {
    let removed: Vec<Script> = {
        let mut scripts = scripts.borrow_mut();
        scripts.by_key.extract_if(|key, _| is_old(key)).map(|(_, script)| script).collect()
    };
    removed.into_iter().filter_map(|script| script.id).for_each(|id| remove_script(webview, id));
}

fn remove_script(webview: &ICoreWebView2, id: String) {
    if let Err(error) = unsafe { webview.RemoveScriptToExecuteOnDocumentCreated(&HSTRING::from(id)) } {
        eprintln!("alp: cannot remove a script of the ad blocker: {error}");
    }
}

/// Adds the scripts for the page or frame at this address that the tab does not have. Then calls `next`,
/// right away if there is nothing to add.
fn add_scripts(
    webview: &ICoreWebView2,
    blocker: &Blocker,
    scripts: &Rc<RefCell<Scripts>>,
    page: &str,
    url: &str,
    next: impl FnOnce() -> windows::core::Result<()> + 'static,
) -> windows::core::Result<()> {
    let is_new = |key: &String| !scripts.borrow().by_key.contains_key(key);
    let mut new = Vec::new();
    if let Some(engine) = blocker.filter.borrow().as_ref().filter(|_| blocker.is_active_on(page)) {
        new = engine::policy_scripts(engine, page, url);
        if let Some(policies) = engine::site_policy_key(url).filter(|_| page == url)
            && !new.iter().any(|script| script.key == policies)
        {
            // The lists make an exception for this page.
            remove_scripts(webview, scripts, |key| key == policies);
        }
        new.retain(|script| is_new(&script.key));
        new.extend(engine::site_key(url).filter(is_new).and_then(|_| engine::site_script(engine, url)));
    }
    if page == url {
        new.extend(boosts::key(url).filter(is_new).and_then(|_| blocker.boosts.script(url)));
    }
    let Some(last) = new.pop() else { return next() };
    for script in new {
        add_script(webview, scripts, script, || Ok(()))?;
    }
    // WebView2 confirms them in this order.
    add_script(webview, scripts, last, next)
}

fn add_script(
    webview: &ICoreWebView2,
    scripts: &Rc<RefCell<Scripts>>,
    PageScript { key, source }: PageScript,
    next: impl FnOnce() -> windows::core::Result<()> + 'static,
) -> windows::core::Result<()> {
    let number = {
        let mut scripts = scripts.borrow_mut();
        scripts.last_number += 1;
        let number = scripts.last_number;
        scripts.by_key.insert(key.clone(), Script { number, id: None });
        number
    };
    // Even without its scripts, the page must load.
    let next = Rc::new(Cell::new(Some(next)));
    let (confirmed, target, then) = (scripts.clone(), webview.clone(), next.clone());
    let handler = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |result, id| {
        if !confirmed.borrow_mut().confirm(&key, number, result.is_ok().then(|| id.clone())) && result.is_ok() {
            // The tab has gone on to another site.
            remove_script(&target, id);
        }
        then.take().map_or(Ok(()), |next| next())
    }));
    let added = unsafe { webview.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(source), &handler) };
    if let Err(error) = added {
        eprintln!("alp: cannot add a script of the ad blocker: {error}");
        scripts.borrow_mut().by_key.retain(|_, script| script.number != number);
        return next.take().map_or(Ok(()), |next| next());
    }
    Ok(())
}

impl Scripts {
    /// Records the ID of a script, or forgets one that could not be added. Returns whether it is still wanted.
    fn confirm(&mut self, key: &str, number: u32, id: Option<String>) -> bool {
        let Some(script) = self.by_key.get_mut(key).filter(|script| script.number == number) else {
            return false;
        };
        if id.is_none() {
            self.by_key.remove(key);
            return true;
        }
        script.id = id;
        true
    }
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Allow,
    Block,
    /// Answers with this instead of asking the server.
    Replace { kind: String, content: Vec<u8> },
    /// Loads this address, which lacks the parameters that only serve tracking.
    Redirect(String),
}

/// Lets scripts read the answer to a request to another site.
fn access_headers(request: &ICoreWebView2WebResourceRequest) -> windows::core::Result<String> {
    let mut origin = PWSTR::null();
    Ok(match unsafe { request.Headers()?.GetHeader(w!("Origin"), &mut origin) } {
        Ok(()) => format!(
            "Access-Control-Allow-Origin: {}\r\nAccess-Control-Allow-Credentials: true",
            take_pwstr(origin)
        ),
        Err(_) => "Access-Control-Allow-Origin: *".to_owned(),
    })
}

/// What the filter lists call a kind of request.
fn kind(context: COREWEBVIEW2_WEB_RESOURCE_CONTEXT) -> &'static str {
    match context {
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => "subdocument",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => "stylesheet",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => "image",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA => "media",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => "font",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => "script",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST
        | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH => "xmlhttprequest",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING => "ping",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET => "websocket",
        _ => "other",
    }
}

fn judge(blocker: &Blocker, page: &str, url: &str, kind: &str, method: &str) -> Verdict {
    let filter = blocker.filter.borrow();
    let Some(engine) = &*filter else { return Verdict::Allow };
    if !blocker.is_active_on(page) {
        return Verdict::Allow;
    }
    let method = method.to_ascii_lowercase();
    let Ok(request) = Request::new(url, page, kind, &method) else { return Verdict::Allow };
    let result = engine.check_network_request(&request);
    if !result.should_block() {
        return result.rewritten_url.map_or(Verdict::Allow, Verdict::Redirect);
    }
    result.redirect.and_then(|address| read_data(&address)).unwrap_or(Verdict::Block)
}

/// Reads the `data:` address of a resource.
fn read_data(address: &str) -> Option<Verdict> {
    let (kind, content) = address.strip_prefix("data:")?.split_once(";base64,")?;
    Some(Verdict::Replace { kind: kind.to_owned(), content: BASE64_STANDARD.decode(content).ok()? })
}

/// Answers the request for the first page of a popup, which waits until then. If it is not `opening` anymore, this
/// is about a frame.
fn answer_popup(webview: &ICoreWebView2, blocker: &Blocker, counter: &Counter, opening: bool, event: &str) {
    let event: Value = serde_json::from_str(event).unwrap_or_default();
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let (id, method) = (&event["requestId"], text(&event["request"]["method"]));
    let url = text(&event["request"]["url"]);
    let fulfill = |code: u16, header: &str, value: &str, body: &[u8]| {
        let headers = json!([
            { "name": header, "value": value },
            { "name": "Cache-Control", "value": "no-store" },
        ]);
        let body = BASE64_STANDARD.encode(body);
        let answer = json!({ "requestId": id, "responseCode": code, "responseHeaders": headers, "body": body });
        (w!("Fetch.fulfillRequest"), answer)
    };
    let verdict = if opening { judge(blocker, &url, &url, "document", &method) } else { Verdict::Allow };
    let (action, parameters) = match verdict {
        Verdict::Block => {
            counter.notice.set(true);
            fulfill(403, "Content-Type", "text/html; charset=utf-8", engine::BLOCKED_PAGE.as_bytes())
        }
        Verdict::Replace { kind, content } => fulfill(200, "Content-Type", &kind, &content),
        // Others may carry data, which the server expects at the original address.
        Verdict::Redirect(clean) if method == "GET" => fulfill(307, "Location", &clean, &[]),
        Verdict::Redirect(_) | Verdict::Allow => {
            (w!("Fetch.continueRequest"), json!({ "requestId": id }))
        }
    };
    let target = webview.clone();
    ask(webview, action, parameters, move |answered| {
        if let Err(error) = answered {
            eprintln!("alp: cannot answer the request for a popup: {error}");
            stop_pausing(&target);
        }
    });
}

/// Lets all requests go on that wait for `answer_popup`, and those that follow.
fn stop_pausing(webview: &ICoreWebView2) {
    ask(webview, w!("Fetch.disable"), json!({}), |stopped| {
        if let Err(error) = stopped {
            eprintln!("alp: cannot stop to check the first page of a popup: {error}");
        }
    });
}

/// Hides elements by their class or id for as long as the page is open.
fn watch_names(webview: ICoreWebView2, blocker: Rc<Blocker>) -> windows::core::Result<()> {
    let page = source(&webview)?;
    let exceptions = {
        let filter = blocker.filter.borrow();
        let Some(engine) = filter.as_ref().filter(|_| blocker.is_active_on(&page)) else { return Ok(()) };
        let site = engine.url_cosmetic_resources(&page);
        if site.generichide {
            return Ok(());
        }
        site.exceptions
    };
    let target = webview.clone();
    evaluate(&webview, json!({ "expression": WATCHER }), move |answer| {
        let Some(watcher) = answer["result"]["objectId"].as_str() else { return Ok(()) };
        next_names(target, blocker, watcher.to_owned(), exceptions, Vec::new())
    })
}

/// Hides what matches the selectors, and then what else turns up. The page cannot call Alp: this asks
/// it, and the answer arrives when there is something new. After the page is gone, the call fails.
fn next_names(
    webview: ICoreWebView2,
    blocker: Rc<Blocker>,
    watcher: String,
    exceptions: HashSet<String>,
    selectors: Vec<String>,
) -> windows::core::Result<()> {
    let parameters = json!({
        "objectId": watcher,
        "functionDeclaration": "function(selectors) { return this.next(selectors); }",
        "arguments": [{ "value": selectors }],
        "awaitPromise": true,
        "returnByValue": true,
    });
    let target = webview.clone();
    call_devtools(&webview, w!("Runtime.callFunctionOn"), parameters, move |mut answer| {
        let names = serde_json::from_value(answer["result"]["value"].take());
        let Ok((classes, ids)): Result<(Vec<String>, Vec<String>), _> = names else { return Ok(()) };
        let page = source(&target)?;
        let selectors = {
            let filter = blocker.filter.borrow();
            let Some(engine) = filter.as_ref().filter(|_| blocker.is_active_on(&page)) else { return Ok(()) };
            engine.hidden_class_id_selectors(classes, ids, &exceptions)
        };
        next_names(target, blocker, watcher, exceptions, selectors)
    })
}

/// Runs a script of Alp in the page, which can neither see nor change what it does. `done` gets the result as JSON.
/// With `as_click`, the page may do for a while what needs a click of the user, such as opening a popup.
pub fn run_script(
    tab: &WebView,
    script: &str,
    as_click: bool,
    done: impl Fn(String) + 'static,
) -> wry::Result<()> {
    let parameters = json!({ "expression": script, "userGesture": as_click, "returnByValue": true });
    Ok(evaluate(&tab.webview(), parameters, move |answer| {
        done(answer["result"]["value"].to_string());
        Ok(())
    })?)
}

/// Calls `Runtime.evaluate` for the page on screen in `WORLD`, which is the same until another page comes.
fn evaluate(
    webview: &ICoreWebView2,
    mut parameters: Value,
    done: impl FnOnce(Value) -> windows::core::Result<()> + 'static,
) -> windows::core::Result<()> {
    let target = webview.clone();
    call_devtools(webview, w!("Page.getFrameTree"), json!({}), move |answer| {
        let world = json!({ "frameId": answer["frameTree"]["frame"]["id"], "worldName": WORLD });
        let page = target.clone();
        call_devtools(&target, w!("Page.createIsolatedWorld"), world, move |answer| {
            parameters["contextId"] = answer["executionContextId"].clone();
            call_devtools(&page, w!("Runtime.evaluate"), parameters, done)
        })
    })
}

/// Calls a method of the DevTools protocol. `done` runs once, also if that fails.
pub fn ask(
    webview: &ICoreWebView2,
    method: PCWSTR,
    parameters: Value,
    done: impl FnOnce(windows::core::Result<Value>) + 'static,
) {
    let done = Rc::new(Cell::new(Some(done)));
    let answered = done.clone();
    let completed = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, answer| {
        if let Some(done) = answered.take() {
            done(result.map(|()| serde_json::from_str(&answer).unwrap_or_default()));
        }
        Ok(())
    }));
    let parameters = HSTRING::from(parameters.to_string());
    let called = unsafe { webview.CallDevToolsProtocolMethod(method, &parameters, &completed) };
    if let Err(error) = called
        && let Some(done) = done.take()
    {
        done(Err(error));
    }
}

/// Calls a method of the DevTools protocol. `done` does not run if that fails.
pub fn call_devtools(
    webview: &ICoreWebView2,
    method: PCWSTR,
    parameters: Value,
    done: impl FnOnce(Value) -> windows::core::Result<()> + 'static,
) -> windows::core::Result<()> {
    let completed = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, answer| {
        match (result, serde_json::from_str(&answer)) {
            (Ok(()), Ok(answer)) => done(answer),
            _ => Ok(()),
        }
    }));
    let parameters = HSTRING::from(parameters.to_string());
    unsafe { webview.CallDevToolsProtocolMethod(method, &parameters, &completed) }
}

fn source(webview: &ICoreWebView2) -> windows::core::Result<String> {
    let mut url = PWSTR::null();
    unsafe { webview.Source(&mut url) }?;
    Ok(take_pwstr(url))
}

fn without_fragment(mut url: String) -> String {
    if let Some(index) = url.find('#') {
        url.truncate(index);
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_what_the_list_names_unless_the_site_is_allowed() {
        let folder = env::temp_dir().join(format!("alp-requests-{}", std::process::id()));
        let blocker = Blocker::open(&folder);
        let page = "https://news.test/";
        let judge = |page, url| judge(&blocker, page, url, "script", "GET");
        assert_eq!(judge(page, "https://ads.test/a.js"), Verdict::Allow);

        let list = "||ads.test^$third-party\n@@||ads.test/fine.js\n||ads.test/lib.js$script,redirect=noop.js\n\
                    ||bad.test^$document\n*$popup,domain=news.test,to=popads.test\n\
                    ||shop.test^$removeparam=utm\n||log.test^$xhr,method=post";
        *blocker.filter.borrow_mut() = Some(prepare_list(vec![(list.into(), false)], Vec::new()));
        assert_eq!(judge(page, "https://ads.test/a.js"), Verdict::Block);
        assert_eq!(judge(page, "https://ads.test/fine.js"), Verdict::Allow);
        assert_eq!(judge(page, "https://news.test/a.js"), Verdict::Allow);
        assert_eq!(judge("https://ads.test/", "https://ads.test/a.js"), Verdict::Allow);
        let replaced = judge(page, "https://ads.test/lib.js");
        assert!(
            matches!(&replaced, Verdict::Replace { kind, content }
                if kind == "application/javascript" && !content.is_empty()),
            "{replaced:?}"
        );

        let send = |method| super::judge(&blocker, page, "https://log.test/", "xmlhttprequest", method);
        assert_eq!((send("POST"), send("GET")), (Verdict::Block, Verdict::Allow));
        let open = |url| super::judge(&blocker, url, url, "document", "GET");
        assert_eq!(open("https://bad.test/"), Verdict::Block);
        assert_eq!(open("https://ads.test/"), Verdict::Allow);
        assert_eq!(open("https://shop.test/?a=1&utm=2"), Verdict::Redirect("https://shop.test/?a=1".into()));
        assert!(blocker.blocks_popup(page, "https://popads.test/x"));
        assert!(!blocker.blocks_popup(page, "https://login.test/x"));

        blocker.allow(page).unwrap();
        assert_eq!(judge(page, "https://ads.test/a.js"), Verdict::Allow);
        assert!(!blocker.blocks_popup(page, "https://popads.test/x"));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
