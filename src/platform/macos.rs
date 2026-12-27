// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! WKWebView, and the parts of it that wry does not expose.

mod delegates;
mod dock_menu;
mod filter;
mod menu_bar;
mod observers;
mod system_shortcut;
mod watch;

use std::{
    cell::{Cell, OnceCell, RefCell},
    env,
    error::Error,
    path::{Path, PathBuf},
    ptr::NonNull,
    rc::Rc,
    sync::mpsc::Sender,
};

use base64::{Engine, prelude::BASE64_STANDARD};
use block2::RcBlock;
use muda::{ContextMenu, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, msg_send, sel,
    rc::Retained,
    runtime::{AnyObject, NSObjectProtocol, ProtocolObject},
};
use objc2_app_kit::{
    NSAlert, NSAlertStyle, NSColorSpace, NSEvent, NSEventMask, NSEventModifierFlags, NSPasteboard,
    NSPasteboardTypeString, NSWindow, NSWindowOrderingMode, NSWorkspace,
};
use objc2_foundation::{NSArray, NSAutoreleasePool, NSBundle, NSError, NSProcessInfo, NSString, ns_string};
use objc2_web_kit::{
    WKContentWorld, WKFindConfiguration, WKFindResult, WKMediaCaptureState, WKUserContentController, WKWebView,
    WKWebViewConfiguration,
    WKWebsiteDataRecord, WKWebsiteDataStore,
};
use tao::{
    event_loop::{EventLoop, EventLoopProxy},
    platform::macos::WindowExtMacOS,
    window::{Window, WindowBuilder},
};
use wry::{
    NewWindowOpener, NewWindowResponse, PermissionResponse, WebView, WebViewBuilder,
    WebViewBuilderExtDarwin, WebViewBuilderExtMacos, WebViewExtDarwin, WebViewExtMacOS,
};

use super::{
    bounds::{page_bounds, shell_bounds},
    rules::TabScripts,
};
use crate::{
    Command, FindQuery, MenuEntry, TabId, UserEvent,
    blocker::{Blocker, belongs_to, domain},
    cards, icons,
    recording::{Recording, Use},
    session::SpaceId,
    shortcuts,
    tint::Color,
};
pub use delegates::cancel_download;
use delegates::{NavigationDelegate, NavigationDelegateIvars, UiDelegate};
use filter::address;
pub use filter::{RuleSet, apply_filter, install_list, remove_rules, restore_filter};
pub use menu_bar::usual_keys;
use menu_bar::{hide_second_zoom_in, menu};
pub use observers::has_focus;
use observers::{FocusObserver, Observer};
pub use system_shortcut::{SystemShortcut, has_system_shortcuts};
pub use watch::{FolderWatch, watch_folder};

pub const START_HINT: &str = "It needs macOS 12 or later.";
/// Without the Safari part, many sites call the browser unsupported.
const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 \
                          (KHTML, like Gecko) Version/26.0 Safari/605.1.15";

pub type Opener = NewWindowOpener;

pub fn show_error(message: &str) {
    if let Some(mtm) = MainThreadMarker::new() {
        let alert = NSAlert::new(mtm);
        alert.setAlertStyle(NSAlertStyle::Critical);
        alert.setMessageText(ns_string!("Alp"));
        alert.setInformativeText(&NSString::from_str(message));
        alert.runModal();
    }
}

/// Lets go of what macOS only needs for a moment, when this is dropped. Otherwise, a closed page goes on until the user
/// moves the mouse or presses a key, and the first ones after the start for as long as Alp runs.
pub fn event_pool() -> Retained<NSAutoreleasePool> {
    unsafe { NSAutoreleasePool::new() }
}

/// WebKit chooses the folder itself.
pub fn data_dir() -> Option<PathBuf> {
    None
}

/// Like WebKit, keeps the installed app apart from `cargo run`, which has no bundle.
pub fn profile_dir() -> Option<PathBuf> {
    let bundle = NSBundle::mainBundle().bundleIdentifier();
    let name = bundle.map_or_else(|| "alp".to_owned(), |identifier| identifier.to_string());
    Some(env::home_dir()?.join("Library/Application Support").join(name))
}

/// wry picks the Downloads folder.
pub fn choose_download_path(_path: &mut PathBuf) {}

pub fn show_in_folder(file: &Path) -> Result<(), Box<dyn Error>> {
    let shown = std::process::Command::new("/usr/bin/open").arg("-R").arg(file).status()?.success();
    if shown { Ok(()) } else { Err("the Finder did not show it".into()) }
}

/// macOS asks the user whether to change it, for `https` along with `http`.
pub fn become_default_browser() -> Result<&'static str, Box<dyn Error>> {
    let app = NSBundle::mainBundle().bundleURL();
    let scheme = ns_string!("http");
    NSWorkspace::sharedWorkspace()
        .setDefaultApplicationAtURL_toOpenURLsWithScheme_completionHandler(&app, scheme, None);
    Ok("Choose Alp when macOS asks")
}

pub fn downloads_dir() -> Option<PathBuf> {
    Some(env::home_dir()?.join("Downloads"))
}

/// Windows have no icon on macOS.
pub fn with_icon(
    builder: WindowBuilder,
    _event_loop: &EventLoop<UserEvent>,
) -> Result<WindowBuilder, Box<dyn Error>> {
    Ok(builder)
}

pub struct Host {
    menu: RefCell<Menu>,
    commands: RefCell<Vec<(MenuId, Command)>>,
    /// Those of the icon in the Dock.
    dock_commands: Vec<(MenuId, Command)>,
    /// Those of the last menu that was shown at the mouse.
    popup_commands: RefCell<Vec<(MenuId, Command)>>,
    proxy: EventLoopProxy<UserEvent>,
    shell_focused: Rc<Cell<bool>>,
    focus: OnceCell<Retained<FocusObserver>>,
    /// Where the websites in a private window keep their data, in memory. wry would give each tab its own, so
    /// that they would not share logins.
    private_data: Option<Retained<WKWebsiteDataStore>>,
    /// Sees keys before the webview that has the keyboard.
    _keys: Option<Retained<AnyObject>>,
}

impl Host {
    pub fn new(
        _window: &Window,
        proxy: &EventLoopProxy<UserEvent>,
        shell_focused: &Rc<Cell<bool>>,
        private: bool,
    ) -> Result<Self, Box<dyn Error>> {
        // Without this, macOS adds its own tab bar for windows to the View menu.
        let mtm = MainThreadMarker::new().ok_or(wry::Error::NotMainThread)?;
        NSWindow::setAllowsAutomaticWindowTabbing(false, mtm);

        let mut commands = Vec::new();
        let menu = menu(&mut commands)?;
        menu.init_for_nsapp();
        hide_second_zoom_in(mtm);
        let events = proxy.clone();
        let key_pressed = RcBlock::new(move |event: NonNull<NSEvent>| {
            if cards::is_open() {
                let _ = events.send_event(UserEvent::Command(Command::HideCard));
            }
            event.as_ptr()
        });
        let keys =
            unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &key_pressed) };
        Ok(Self {
            _keys: keys,
            menu: menu.into(),
            commands: commands.into(),
            dock_commands: dock_menu::offer_dock_menu(mtm)?,
            popup_commands: RefCell::default(),
            proxy: proxy.clone(),
            shell_focused: shell_focused.clone(),
            focus: OnceCell::new(),
            private_data: private.then(|| unsafe { WKWebsiteDataStore::nonPersistentDataStore(mtm) }),
        })
    }

    /// Brings the menu bar up to date with the shortcuts of the user. Its shortcuts go before the page, so there is
    /// no menu bar while the user presses keys for a new one.
    pub fn update_shortcuts(&self) -> Result<(), Box<dyn Error>> {
        let mtm = MainThreadMarker::new().ok_or(wry::Error::NotMainThread)?;
        if shortcuts::is_paused() {
            self.menu.borrow().remove_for_nsapp();
            return Ok(());
        }
        let mut commands = Vec::new();
        let menu = menu(&mut commands)?;
        menu.init_for_nsapp();
        hide_second_zoom_in(mtm);
        self.menu.replace(menu);
        self.commands.replace(commands);
        Ok(())
    }

    pub fn build_shell(&self, window: &Window, builder: WebViewBuilder) -> wry::Result<WebView> {
        let proxy = self.proxy.clone();
        let shell = builder
            .with_on_web_content_process_terminate_handler(move || {
                let _ = proxy.send_event(UserEvent::ShellCrashed);
            })
            .with_bounds(shell_bounds(window))
            .build_as_child(window)?;
        let mtm = MainThreadMarker::new().ok_or(wry::Error::NotMainThread)?;
        let webview: Retained<WKWebView> = Retained::into_super(shell.webview());
        self.focus.get_or_init(|| {
            FocusObserver::new(mtm, webview, self.shell_focused.clone(), self.proxy.clone())
        });
        Ok(shell)
    }

    /// Makes a page of Alp itself that is in front of everything else, and hidden at first.
    pub fn build_front(
        &self,
        window: &Window,
        _shell: &WebView,
        builder: WebViewBuilder,
    ) -> wry::Result<WebView> {
        let proxy = self.proxy.clone();
        let front = builder
            .with_on_web_content_process_terminate_handler(move || {
                let _ = proxy.send_event(UserEvent::FrontCrashed);
            })
            .with_visible(false)
            .build_as_child(window)?;
        if let Some(focus) = self.focus.get() {
            focus.ivars().front.replace(Some(Retained::into_super(front.webview())));
        }
        Ok(front)
    }

    pub fn build_tab(
        &self,
        window: &Window,
        shell: &WebView,
        mut builder: WebViewBuilder,
        opener: Option<Opener>,
        logins: Option<SpaceId>,
    ) -> wry::Result<WebView> {
        if let Some(opener) = opener {
            // Otherwise the popup shares the one of the page that opens it, whose rules and scripts would go
            // when the popup gets its own.
            let mtm = MainThreadMarker::new().ok_or(wry::Error::NotMainThread)?;
            unsafe {
                let own = WKUserContentController::new(mtm);
                opener.target_configuration.setUserContentController(&own);
            }
            // It also has the data store of that page, so popups of private pages are private.
            builder = builder.with_webview_configuration(opener.target_configuration);
        } else if let Some(private_data) = &self.private_data {
            let configuration = unsafe { WKWebViewConfiguration::new(private_data.mtm()) };
            unsafe { configuration.setWebsiteDataStore(private_data) };
            builder = builder.with_webview_configuration(configuration);
        } else if let Some(space) = logins {
            builder = builder.with_data_store_identifier(logins_store(space));
        }
        let tab = builder
            .with_user_agent(USER_AGENT)
            // By default, wry gives every site the camera and microphone without asking.
            .with_permission_handler(|_| PermissionResponse::Default)
            .with_bounds(page_bounds(window))
            .build_as_child(window)?;
        // Suggestions of the address bar cover the page, so the shell has to be in front.
        let (front, back) = (shell.webview(), tab.webview());
        if let Some(parent) = unsafe { back.superview() } {
            parent.addSubview_positioned_relativeTo(&back, NSWindowOrderingMode::Below, Some(&front));
        }
        Ok(tab)
    }

    /// Shows a menu at the mouse. `None` stands for a line between entries.
    pub fn show_menu(&self, window: &Window, entries: Vec<Option<MenuEntry>>) {
        let menu = Menu::new();
        let mut commands = Vec::new();
        for entry in entries {
            let added = match entry {
                Some(MenuEntry { text, enabled, command }) => {
                    // muda drops single signs, as they mark a letter on Windows.
                    let item = MenuItem::new(text.replace('&', "&&"), enabled, None);
                    commands.push((item.id().clone(), command));
                    menu.append(&item)
                }
                None => menu.append(&PredefinedMenuItem::separator()),
            };
            if let Err(error) = added {
                eprintln!("alp: cannot show the menu: {error}");
                return;
            }
        }
        self.popup_commands.replace(commands);
        // Waits until the user has chosen something, which `menu_commands` then returns.
        unsafe { menu.show_context_menu_for_nsview(window.ns_view(), None) };
    }

    /// The commands chosen in a menu, or with the shortcuts of the menu bar, since the last call.
    pub fn menu_commands(&self) -> Vec<Command> {
        let (bar_commands, popup_commands) = (self.commands.borrow(), self.popup_commands.borrow());
        MenuEvent::receiver()
            .try_iter()
            .filter_map(|event| {
                let mut commands = bar_commands.iter().chain(&self.dock_commands).chain(&*popup_commands);
                commands.find(|(id, _)| *id == event.id).map(|(_, command)| command.clone())
            })
            .collect()
    }
}

/// Puts text into the clipboard.
pub fn copy_text(_window: &Window, text: &str) -> Result<(), Box<dyn Error>> {
    let clipboard = NSPasteboard::generalPasteboard();
    clipboard.clearContents();
    let copied = clipboard.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
    if copied { Ok(()) } else { Err("macOS did not take the text".into()) }
}

/// Deletes the cookies and other data of the site of this page. WebKit sorts them by domain, and tells no errors.
/// `done` gets to know when they are gone.
pub fn clear_data_of_site(
    tab: &WebView,
    url: &url::Url,
    done: impl Fn(Result<(), String>) + 'static,
) -> wry::Result<()> {
    let Some(domain) = domain(url.as_str()) else {
        return Err(std::io::Error::other("this is no website").into());
    };
    let mtm = MainThreadMarker::new().ok_or(wry::Error::NotMainThread)?;
    let store = unsafe { tab.webview().configuration().websiteDataStore() };
    let types = unsafe { WKWebsiteDataStore::allWebsiteDataTypes(mtm) };
    let (target, kinds) = (store.clone(), types.clone());
    let done = RcBlock::new(move || done(Ok(())));
    let found = RcBlock::new(move |records: NonNull<NSArray<WKWebsiteDataRecord>>| {
        let records = unsafe { records.as_ref() };
        let is_wanted = |record: &Retained<WKWebsiteDataRecord>| {
            belongs_to(&unsafe { record.displayName() }.to_string(), &domain)
        };
        let wanted: Vec<Retained<WKWebsiteDataRecord>> = records.iter().filter(is_wanted).collect();
        unsafe {
            target.removeDataOfTypes_forDataRecords_completionHandler(
                &kinds,
                &NSArray::from_retained_slice(&wanted),
                &done,
            );
        }
    });
    unsafe { store.fetchDataRecordsOfTypes_completionHandler(&types, &found) };
    Ok(())
}

/// The name of the store for the data of the websites in a space with its own logins.
fn logins_store(space: SpaceId) -> [u8; 16] {
    let mut name = *b"alp-space-id\0\0\0\0";
    name[12..].copy_from_slice(&space.to_be_bytes());
    name
}

/// Whether spaces can have their own logins, which needs macOS 14.
pub fn has_own_logins(_shell: &WebView) -> bool {
    NSProcessInfo::processInfo().operatingSystemVersion().majorVersion >= 14
}

/// Deletes the data of the websites in a space with its own logins. Tells whether that has worked, which it only
/// does if no page has used the data since the start.
pub fn delete_logins(space: SpaceId, done: Sender<(SpaceId, bool)>) {
    WebView::remove_data_store(&logins_store(space), move |result| {
        let _ = done.send((space, result.is_ok()));
    });
}

/// The address of the page that opens a popup.
pub fn opening_page(opener: &Opener) -> Option<String> {
    address(&opener.webview)
}

/// Whether the user holds Shift, and not Command, which opens a new tab.
pub fn wants_peek() -> bool {
    let held = NSEvent::modifierFlags_class();
    held.contains(NSEventModifierFlags::Shift) && !held.contains(NSEventModifierFlags::Command)
}

pub fn popup_response(tab: &WebView) -> NewWindowResponse {
    NewWindowResponse::Create { webview: Retained::into_super(tab.webview()) }
}

/// Objects that WebKit only refers to weakly. They must live as long as the tab.
pub struct Hooks {
    id: TabId,
    scripts: TabScripts,
    counter: Rc<Counter>,
    _observer: Retained<Observer>,
    navigation: Retained<NavigationDelegate>,
    _ui: Retained<UiDelegate>,
}

pub fn attach_tab(
    tab: &WebView,
    id: TabId,
    _logins: Option<SpaceId>,
    proxy: &EventLoopProxy<UserEvent>,
    blocker: &Rc<Blocker>,
) -> wry::Result<Hooks> {
    let mtm = MainThreadMarker::new().ok_or(wry::Error::NotMainThread)?;
    let webview: Retained<WKWebView> = Retained::into_super(tab.webview());
    unsafe {
        // Blocks popups the user did not click for.
        webview.configuration().preferences().setJavaScriptCanOpenWindowsAutomatically(false);

        let navigation = webview.navigationDelegate().expect("wry sets a navigation delegate");
        let scripts = TabScripts::default();
        let counter = Rc::<Counter>::default();
        let navigation = NavigationDelegate::new(
            mtm,
            NavigationDelegateIvars {
                inner: navigation,
                id,
                proxy: proxy.clone(),
                blocker: blocker.clone(),
                scripts: scripts.clone(),
                counter: counter.clone(),
                notice: RefCell::default(),
                on_screen: RefCell::default(),
                from_form: Cell::default(),
            },
        );
        webview.setNavigationDelegate(Some(ProtocolObject::from_ref(&*navigation)));
        let ui = webview.UIDelegate().expect("wry sets a UI delegate");
        let ui = UiDelegate::new(mtm, ui, id, proxy.clone());
        webview.setUIDelegate(Some(ProtocolObject::from_ref(&*ui)));
        let observer = Observer::new(mtm, webview, id, proxy.clone());
        Ok(Hooks { id, scripts, counter, _observer: observer, navigation, _ui: ui })
    }
}

/// How many requests of the page were blocked.
#[derive(Default)]
struct Counter {
    count: Cell<u32>,
    /// Whether the toolbar shows an older number and knows about it.
    reported: Cell<bool>,
    /// The last blocked address, and the name of the rules that blocked it.
    last: RefCell<(String, String)>,
}

/// The number of blocked requests, for the toolbar to show.
pub fn blocked_requests(hooks: &Hooks) -> Option<u32> {
    hooks.counter.reported.set(false);
    Some(hooks.counter.count.get())
}

pub fn is_loading(tab: &WebView) -> bool {
    unsafe { tab.webview().isLoading() }
}

/// The history of a tab, with where the user has scrolled to on each page.
pub type PageState = Retained<AnyObject>;

pub fn page_state(tab: &WebView) -> Option<PageState> {
    unsafe { tab.webview().interactionState() }
}

/// Loads the page that a tab has shown, with its history. Returns whether there is one.
pub fn restore_page(tab: &WebView, state: &PageState) -> bool {
    let webview = tab.webview();
    unsafe {
        webview.setInteractionState(Some(state));
        webview.backForwardList().currentItem().is_some()
    }
}

/// Whether the page uses the camera or the microphone, also if that is muted.
pub fn is_capturing(tab: &WebView) -> bool {
    let webview = tab.webview();
    let states = unsafe { [webview.cameraCaptureState(), webview.microphoneCaptureState()] };
    states.iter().any(|state| *state != WKMediaCaptureState::None)
}

/// Whether the page is the answer to what a form has sent.
pub fn is_from_form(hooks: &Hooks) -> bool {
    hooks.navigation.ivars().from_form.get().0
}

pub fn reload_without_cache(tab: &WebView, _hooks: &Hooks, _page: &str) -> wry::Result<()> {
    unsafe { tab.webview().reloadFromOrigin() };
    Ok(())
}

pub fn set_muted(tab: &WebView, muted: bool) -> wry::Result<()> {
    let webview = tab.webview();
    // WebKit has no public methods for this either.
    if !webview.respondsToSelector(sel!(_setPageMuted:))
        || !webview.respondsToSelector(sel!(_mediaMutedState))
    {
        return Err(std::io::Error::from(std::io::ErrorKind::Unsupported).into());
    }
    // The first bit stands for sound. The others are for the camera, microphone and screen, which must stay as
    // they are: WebKit replaces all of them.
    const SOUND: usize = 1;
    let state: usize = unsafe { msg_send![&*webview, _mediaMutedState] };
    let state = if muted { state | SOUND } else { state & !SOUND };
    let _: () = unsafe { msg_send![&*webview, _setPageMuted: state] };
    Ok(())
}

/// The color that the page names for the toolbar.
fn theme_color(webview: &WKWebView) -> Option<Color> {
    let color = unsafe { webview.themeColor() }?.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
    let parts = [color.redComponent(), color.greenComponent(), color.blueComponent(), color.alphaComponent()];
    Color::of_parts(parts)
}

/// Tells that color as `UserEvent::ThemeColor`.
pub fn ask_for_color(tab: &WebView, id: TabId, proxy: &EventLoopProxy<UserEvent>) -> wry::Result<()> {
    let _ = proxy.send_event(UserEvent::ThemeColor(id, theme_color(&tab.webview())));
    Ok(())
}

/// Whether the page uses the camera and microphone.
pub fn recording(tab: &WebView) -> Recording {
    let webview = tab.webview();
    let read = |state| match state {
        WKMediaCaptureState::Active => Use::On,
        WKMediaCaptureState::Muted => Use::Paused,
        _ => Use::Off,
    };
    unsafe {
        Recording { camera: read(webview.cameraCaptureState()), microphone: read(webview.microphoneCaptureState()) }
    }
}

/// Pauses what the page uses of these, or lets it go on.
pub fn pause_recording(tab: &WebView, used: Recording, pause: bool) {
    let webview = tab.webview();
    let state = if pause { WKMediaCaptureState::Muted } else { WKMediaCaptureState::Active };
    unsafe {
        if used.camera != Use::Off {
            webview.setCameraCaptureState_completionHandler(state, None);
        }
        if used.microphone != Use::Off {
            webview.setMicrophoneCaptureState_completionHandler(state, None);
        }
    }
}

pub fn stop(tab: &WebView) -> wry::Result<()> {
    unsafe { tab.webview().stopLoading() };
    Ok(())
}

/// Runs a script of Alp in the page, which can neither see nor change what it does. `done` gets the result as JSON,
/// or nothing useful if there is none. For WebKit, the user has always clicked before.
pub fn run_script(
    tab: &WebView,
    script: &str,
    _as_click: bool,
    done: impl Fn(String) + 'static,
) -> wry::Result<()> {
    let mtm = MainThreadMarker::new().ok_or(wry::Error::NotMainThread)?;
    let finished = RcBlock::new(move |result: *mut AnyObject, _: *mut NSError| {
        let json = unsafe { result.as_ref() }.and_then(|result| result.downcast_ref::<NSString>());
        done(json.map(NSString::to_string).unwrap_or_default());
    });
    unsafe {
        tab.webview().evaluateJavaScript_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(&format!("JSON.stringify({script})")),
            None,
            &WKContentWorld::defaultClientWorld(mtm),
            Some(&finished),
        );
    }
    Ok(())
}

/// Has the page at this address load its icon, as WebKit does not do so. It arrives as `UserEvent::Icon`.
///
/// The page does this itself, so the ad blocker, the proxy and a private window apply as usual, and only the process
/// of the page reads the file. The website cannot see or change the script, only the addresses and the picture.
pub fn ask_for_icon(tab: &WebView, id: TabId, url: &str, proxy: &EventLoopProxy<UserEvent>) -> wry::Result<()> {
    if icons::site(url).is_none() {
        return Ok(());
    }
    let mtm = MainThreadMarker::new().ok_or(wry::Error::NotMainThread)?;
    let (url, proxy) = (url.to_owned(), proxy.clone());
    let done = RcBlock::new(move |result: *mut AnyObject, _: *mut NSError| {
        let address = unsafe { result.as_ref() }.and_then(|result| result.downcast_ref::<NSString>());
        // Longer answers are no icons. Base64 needs four letters for three bytes.
        let address = address.filter(|address| address.length() < 2 * icons::MAX_BYTES).map(NSString::to_string);
        let png = address.as_deref().and_then(|address| address.strip_prefix("data:image/png;base64,"));
        if let Some(png) = png.and_then(|png| BASE64_STANDARD.decode(png).ok()) {
            let _ = proxy.send_event(UserEvent::Icon(id, url.clone(), png));
        }
    });
    unsafe {
        tab.webview().callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(include_str!("macos/icon.js")),
            None,
            None,
            &WKContentWorld::defaultClientWorld(mtm),
            Some(&done),
        );
    }
    Ok(())
}

/// The answer arrives as `UserEvent::Found`. WebKit selects the match.
pub fn find(tab: &WebView, id: TabId, proxy: &EventLoopProxy<UserEvent>, query: &FindQuery) {
    let Some(mtm) = MainThreadMarker::new().filter(|_| !query.text.is_empty()) else { return };
    let webview = tab.webview();
    let (proxy, text) = (proxy.clone(), query.text.clone());
    let found = RcBlock::new(move |result: NonNull<WKFindResult>| {
        let found = unsafe { result.as_ref().matchFound() };
        let _ = proxy.send_event(UserEvent::Found(id, (!found).then_some(0), Some(text.clone())));
    });
    unsafe {
        if !query.again {
            // WebKit searches after the selection, which would skip the match while the user types on.
            let script = ns_string!("getSelection().rangeCount && getSelection().collapseToStart()");
            webview.evaluateJavaScript_completionHandler(script, None);
        }
        let configuration = WKFindConfiguration::new(mtm);
        configuration.setBackwards(query.backwards);
        webview.findString_withConfiguration_completionHandler(
            &NSString::from_str(&query.text),
            Some(&configuration),
            &found,
        );
    }
}

/// The match stays selected, as in Safari.
pub fn stop_find(_tab: &WebView) {}
