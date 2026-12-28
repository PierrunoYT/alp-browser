// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! WebView2, and the events of it that wry does not expose.

mod downloads;
mod first_page;
mod profiles;
mod system_shortcut;

use std::{
    cell::Cell,
    env,
    error::Error,
    path::{Path, PathBuf},
    rc::Rc,
    thread,
};

use tao::{
    dpi::LogicalSize,
    event_loop::{EventLoop, EventLoopProxy},
    platform::windows::{IconExtWindows, WindowBuilderExtWindows, WindowExtWindows},
    window::{Icon, Window, WindowBuilder},
};
use webview2_com::{
    AcceleratorKeyPressedEventHandler, BasicAuthenticationRequestedEventHandler,
    ContainsFullScreenElementChangedEventHandler,
    DownloadStartingEventHandler, FaviconChangedEventHandler, FocusChangedEventHandler, GetFaviconCompletedHandler,
    HistoryChangedEventHandler, IsDefaultDownloadDialogOpenChangedEventHandler,
    IsDocumentPlayingAudioChangedEventHandler, Microsoft::Web::WebView2::Win32::*,
    NavigationCompletedEventHandler, NavigationStartingEventHandler,
    NewWindowRequestedEventHandler, ProcessFailedEventHandler, SaveFileSecurityCheckStartingEventHandler,
    SourceChangedEventHandler, StateChangedEventHandler, TrySuspendCompletedHandler, WindowCloseRequestedEventHandler,
    ZoomFactorChangedEventHandler, take_pwstr,
};
use windows::{
    Win32::Foundation::{E_NOINTERFACE, GlobalFree, HANDLE, HWND, LPARAM, LRESULT, POINT, WAIT_OBJECT_0, WPARAM},
    Win32::Storage::FileSystem::{
        FILE_NOTIFY_CHANGE_FILE_NAME, FindFirstChangeNotificationW, FindNextChangeNotification,
    },
    Win32::System::{
        Com::IStream,
        DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
        Threading::{INFINITE, WaitForSingleObject},
    },
    Win32::UI::{
        Input::KeyboardAndMouse::*,
        Shell::{DefSubclassProc, SetWindowSubclass, ShellExecuteW},
        WindowsAndMessaging::{
            ASFW_ANY, AllowSetForegroundWindow, AppendMenuW, CreatePopupMenu, DestroyMenu, DestroyWindow,
            GUITHREADINFO, GW_CHILD, GetCursorPos, GetGUIThreadInfo, GetTopWindow, GetWindow, IsChild,
            MB_ICONERROR, MB_OK, MF_GRAYED, MF_SEPARATOR,
            MF_STRING, MessageBoxW, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
            SC_KEYMENU, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_SYSCOMMAND,
        },
    },
    core::{BOOL, HSTRING, Interface, PWSTR, w},
};
use wry::{
    WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows,
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
};

use super::{
    Sender,
    bounds::{page_bounds, shell_bounds},
    requests,
    shortcuts::{Key, Modifiers, is_removed, shortcut},
};
pub use super::shortcuts::usual_keys;
pub use downloads::{
    KeepRequest, Running as RunningDownload, cancel_download, downloads_dir, file_id, is_dangerous,
    keep_for_downloads, show_in_folder,
};
pub use first_page::{FirstLoad, check_first, load_first, open_popup, retry};
use profiles::PrivateProfile;
pub use profiles::{clear_data_of_site, clear_site_data, delete_logins, forget_permissions, has_own_logins};
pub use system_shortcut::{SystemShortcut, has_system_shortcuts};
use crate::{Command, MenuEntry, TabId, UserEvent, blocker::Blocker, cards, icons, session::SpaceId};

pub const START_HINT: &str =
    "It needs the Microsoft Edge WebView2 Runtime, which is included in Windows 11.";
/// Replaces wry's defaults, which turn off SmartScreen and let every page autoplay sound.
const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI";
/// The first version of WebView2 with everything that Alp needs. `installer/alp.iss` has the same one.
const OLDEST_WEBVIEW2: &str = "120.0.2210.55";
/// Resource number that `winresource` gives the icon embedded by `build.rs`.
const ICON_RESOURCE: u16 = 1;

/// Popups arrive as `UserEvent::NewWindow`, so tabs are never built for an opener here.
#[derive(Clone, Copy)]
pub enum Opener {}

pub type Hooks = requests::TabBlocker;

/// A request for a popup. The opening page is blocked until this is dropped, without a popup unless `open_popup`
/// has given it a tab.
pub struct PopupRequest {
    args: ICoreWebView2NewWindowRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
    url: String,
    /// Whether the user only wants to have a look at the page.
    pub peek: bool,
    /// The tab with the page that asks.
    pub opener: TabId,
    /// The logins of that page.
    pub logins: Option<SpaceId>,
}

impl Drop for PopupRequest {
    fn drop(&mut self) {
        if let Err(error) = unsafe { self.deferral.Complete() } {
            eprintln!("alp: cannot complete a popup: {error}");
        }
    }
}

/// Removes the empty window that wry leaves in front of the page when WebView2 refuses to make a webview.
fn remove_empty_container(window: &Window) {
    let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|handle| handle.as_raw()) else {
        return;
    };
    unsafe {
        // Those of the toolbar and the other tabs contain a window of WebView2.
        if let Ok(front) = GetTopWindow(Some(HWND(handle.hwnd.get() as _)))
            && GetWindow(front, GW_CHILD).is_err()
        {
            let _ = DestroyWindow(front);
        }
    }
}

pub fn show_error(message: &str) {
    unsafe { MessageBoxW(None, &HSTRING::from(message), w!("Alp"), MB_OK | MB_ICONERROR) };
}

pub fn data_dir() -> Option<PathBuf> {
    Some(PathBuf::from(env::var_os("LOCALAPPDATA")?).join("Alp"))
}

/// Puts text into the clipboard.
pub fn copy_text(window: &Window, text: &str) -> Result<(), Box<dyn Error>> {
    const CF_UNICODETEXT: u32 = 13;
    let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        OpenClipboard(Some(HWND(window.hwnd() as _)))?;
        let copied = (|| {
            EmptyClipboard()?;
            let memory = GlobalAlloc(GMEM_MOVEABLE, size_of_val(&*text))?;
            let target = GlobalLock(memory).cast::<u16>();
            let given = if target.is_null() {
                Err(windows::core::Error::from_thread())
            } else {
                target.copy_from_nonoverlapping(text.as_ptr(), text.len());
                // This also reports that nobody holds the lock anymore, which is right.
                let _ = GlobalUnlock(memory);
                SetClipboardData(CF_UNICODETEXT, Some(HANDLE(memory.0)))
            };
            // The memory only belongs to Windows if that has worked.
            given.inspect_err(|_| {
                let _ = GlobalFree(Some(memory));
            })
        })();
        CloseClipboard()?;
        copied?;
    }
    Ok(())
}

/// Only the user can choose the default browser, in the settings of Windows. The installer lists Alp there.
pub fn become_default_browser() -> Result<&'static str, Box<dyn Error>> {
    let page = w!("ms-settings:defaultapps?registeredAppUser=Alp");
    let result = unsafe { ShellExecuteW(None, w!("open"), page, None, None, SW_SHOWNORMAL) };
    // Smaller values are errors.
    if result.0 as usize > 32 {
        Ok("Choose Alp in the settings of Windows")
    } else {
        Err(windows::core::Error::from_thread().into())
    }
}

/// Whether this page has the keyboard. Its window belongs to WebView2, and is inside one of its own.
pub fn has_focus(tab: &WebView) -> bool {
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    let mut parent = HWND::default();
    unsafe {
        GetGUIThreadInfo(0, &mut info).is_ok()
            && tab.controller().ParentWindow(&mut parent).is_ok()
            && IsChild(parent, info.hwndFocus).as_bool()
    }
}

/// Lets the Alp that opens the addresses of this one come to the front.
pub fn allow_others_to_focus() {
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

/// The thread that watches ends with Alp.
pub struct FolderWatch;

/// Sends the event whenever a file appears in the folder.
pub fn watch_folder(
    folder: &Path,
    proxy: &EventLoopProxy<UserEvent>,
    event: fn() -> UserEvent,
) -> Result<FolderWatch, Box<dyn Error>> {
    let changes = unsafe {
        FindFirstChangeNotificationW(&HSTRING::from(folder), false, FILE_NOTIFY_CHANGE_FILE_NAME)
    }?;
    let (changes, sender) = (changes.0 as usize, Sender(proxy.clone()));
    thread::spawn(move || {
        let (changes, sender) = (HANDLE(changes as _), sender);
        while unsafe { WaitForSingleObject(changes, INFINITE) } == WAIT_OBJECT_0 {
            let _ = sender.0.send_event(event());
            if unsafe { FindNextChangeNotification(changes) }.is_err() {
                break;
            }
        }
    });
    Ok(FolderWatch)
}

pub fn with_icon(
    builder: WindowBuilder,
    event_loop: &EventLoop<UserEvent>,
) -> Result<WindowBuilder, Box<dyn Error>> {
    let scale = event_loop.primary_monitor().map_or(1.0, |monitor| monitor.scale_factor());
    let icon = |size: f64| {
        Icon::from_resource(ICON_RESOURCE, Some(LogicalSize::new(size, size).to_physical(scale)))
    };
    Ok(builder.with_window_icon(Some(icon(16.0)?)).with_taskbar_icon(Some(icon(32.0)?)))
}

pub struct Host {
    proxy: EventLoopProxy<UserEvent>,
    shell_focused: Rc<Cell<bool>>,
    private: Option<PrivateProfile>,
}

/// The profile of the toolbar and the command bar. Extensions run in the profiles of the pages, and must not reach
/// what controls the browser.
const OWN_PROFILE: &str = "alp-own";

impl Host {
    pub fn new(
        window: &Window,
        proxy: &EventLoopProxy<UserEvent>,
        shell_focused: &Rc<Cell<bool>>,
        private: bool,
    ) -> Result<Self, Box<dyn Error>> {
        unsafe { SetWindowSubclass(HWND(window.hwnd() as _), Some(ignore_alt), 1, 0) }.ok()?;
        let private = if private {
            let folder = data_dir().ok_or("the folder for the browser profile is unknown")?;
            Some(PrivateProfile::new(&folder)?)
        } else {
            None
        };
        Ok(Self { proxy: proxy.clone(), shell_focused: shell_focused.clone(), private })
    }

    pub fn build_shell(&self, window: &Window, builder: WebViewBuilder) -> wry::Result<WebView> {
        let shell = builder
            .with_additional_browser_args(BROWSER_ARGS)
            .with_browser_extensions_enabled(true)
            .with_profile_name(OWN_PROFILE)
            .with_browser_accelerator_keys(false)
            .with_bounds(shell_bounds(window))
            .build_as_child(window)?;
        refuse_old_version(&shell)?;
        self.attach_input(&shell.controller(), true)?;
        let proxy = self.proxy.clone();
        on_process_failed(&shell.webview(), move |kind| {
            let event = match kind {
                COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => UserEvent::EngineCrashed,
                COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => UserEvent::ShellCrashed,
                _ => return,
            };
            let _ = proxy.send_event(event);
        })?;
        Ok(shell)
    }

    /// Makes a page of Alp itself that is in front of everything else, and hidden at first.
    pub fn build_front(
        &self,
        window: &Window,
        shell: &WebView,
        builder: WebViewBuilder,
    ) -> wry::Result<WebView> {
        let front = builder
            .with_environment(shell.environment())
            .with_profile_name(OWN_PROFILE)
            .with_browser_accelerator_keys(false)
            .with_visible(false)
            .build_as_child(window)
            .inspect_err(|_| remove_empty_container(window))?;
        self.attach_input(&front.controller(), true)?;
        let proxy = self.proxy.clone();
        on_process_failed(&front.webview(), move |kind| {
            if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
                let _ = proxy.send_event(UserEvent::FrontCrashed);
            }
        })?;
        Ok(front)
    }

    pub fn build_tab(
        &self,
        window: &Window,
        shell: &WebView,
        builder: WebViewBuilder,
        _opener: Option<Opener>,
        logins: Option<SpaceId>,
    ) -> wry::Result<WebView> {
        let mut builder = builder
            // Sharing the environment shares the cookies and lets popups reach their opener.
            .with_environment(shell.environment())
            .with_bounds(page_bounds(window));
        if let Some(profile) = &self.private {
            builder = builder.with_incognito(true).with_profile_name(&profile.name);
        } else if let Some(space) = logins {
            builder = builder.with_profile_name(format!("space-{space}"));
        }
        let tab = builder.build_as_child(window).inspect_err(|_| remove_empty_container(window))?;
        // With an older runtime, wry makes a normal tab without saying so.
        if self.private.is_some() && !is_private(&tab.webview()).unwrap_or(false) {
            let message = "Private windows need a newer version of the WebView2 Runtime.";
            return Err(std::io::Error::other(message).into());
        }
        self.attach_input(&tab.controller(), false)?;
        // Suggestions of the address bar cover the page, so the shell has to be in front.
        unsafe {
            let (mut front, mut back) = (HWND::default(), HWND::default());
            shell.controller().ParentWindow(&mut front)?;
            tab.controller().ParentWindow(&mut back)?;
            SetWindowPos(back, Some(front), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)?;
        }
        Ok(tab)
    }

    /// Shows a menu at the mouse. `None` stands for a line between entries.
    pub fn show_menu(&self, window: &Window, entries: Vec<Option<MenuEntry>>) {
        match unsafe { choose(HWND(window.hwnd() as _), &entries) } {
            Ok(Some(index)) => {
                if let Some(entry) = entries.into_iter().nth(index).flatten() {
                    let _ = self.proxy.send_event(UserEvent::Command(entry.command));
                }
            }
            Ok(None) => {}
            Err(error) => eprintln!("alp: cannot show the menu: {error}"),
        }
    }

    /// Handles shortcuts whichever webview has the keyboard, and records whether it is the shell.
    fn attach_input(
        &self,
        controller: &ICoreWebView2Controller,
        is_shell: bool,
    ) -> windows::core::Result<()> {
        let proxy = self.proxy.clone();
        let shell_focused = self.shell_focused.clone();
        let mut token = 0;
        unsafe {
            controller.add_AcceleratorKeyPressed(
                &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                    args.KeyEventKind(&mut kind)?;
                    if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                        && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
                    {
                        return Ok(());
                    }
                    let mut code = 0;
                    args.VirtualKey(&mut code)?;
                    // Windows repeats a key that the user holds, and Shift has opened the card of a link.
                    if cards::is_open() && code != u32::from(VK_SHIFT.0) {
                        let _ = proxy.send_event(UserEvent::Command(Command::HideCard));
                    }
                    let held = |key: VIRTUAL_KEY| GetKeyState(key.0.into()) < 0;
                    let modifiers = Modifiers {
                        ctrl: held(VK_CONTROL),
                        shift: held(VK_SHIFT),
                        alt: held(VK_MENU),
                        cmd: false,
                    };
                    let Some(key) = key(VIRTUAL_KEY(code as u16)) else { return Ok(()) };
                    if let Some(command) = shortcut(key, modifiers) {
                        args.SetHandled(true)?;
                        let _ = proxy.send_event(UserEvent::Command(command));
                    } else if is_removed(key, modifiers) {
                        // WebView2 would do the same by itself. The page still gets the key.
                        args.cast::<ICoreWebView2AcceleratorKeyPressedEventArgs2>()?
                            .SetIsBrowserAcceleratorKeyEnabled(false)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            controller.add_GotFocus(
                &FocusChangedEventHandler::create(Box::new(move |_, _| {
                    shell_focused.set(is_shell);
                    Ok(())
                })),
                &mut token,
            )
        }
    }
}

/// Keeps Alt alone from opening the menu bar, which the window does not have. Windows would wait for the next key,
/// and WebView2 with it, so that all pages stop. Alt and Space still opens the menu of the window.
unsafe extern "system" fn ignore_alt(
    window: HWND,
    message: u32,
    wide: WPARAM,
    long: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    // Windows uses the last four bits itself.
    if message == WM_SYSCOMMAND && wide.0 as u32 & 0xFFF0 == SC_KEYMENU && long.0 == 0 {
        return LRESULT(0);
    }
    unsafe { DefSubclassProc(window, message, wide, long) }
}

/// Shows a menu and waits. Returns the index of what the user has chosen.
unsafe fn choose(window: HWND, entries: &[Option<MenuEntry>]) -> windows::core::Result<Option<usize>> {
    unsafe {
        let menu = CreatePopupMenu()?;
        let choose = || {
            // Zero means that the user has chosen nothing.
            for (id, entry) in (1..).zip(entries) {
                match entry {
                    Some(MenuEntry { text, enabled, .. }) => {
                        let state = if *enabled { MF_STRING } else { MF_STRING | MF_GRAYED };
                        // Windows would underline the letter after this sign.
                        AppendMenuW(menu, state, id, &HSTRING::from(text.replace('&', "&&")))?;
                    }
                    None => AppendMenuW(menu, MF_SEPARATOR, 0, None)?,
                }
            }
            let mut mouse = POINT::default();
            GetCursorPos(&mut mouse)?;
            let flags = TPM_RETURNCMD | TPM_RIGHTBUTTON;
            let chosen = TrackPopupMenu(menu, flags, mouse.x, mouse.y, None, window, None);
            Ok(usize::try_from(chosen.0).ok().and_then(|id| id.checked_sub(1)))
        };
        let chosen = choose();
        DestroyMenu(menu)?;
        chosen
    }
}

/// Fails if WebView2 is too old. Some of it would only fail later, and profiles not at all: wry leaves them out, so
/// that spaces would share their logins, and extensions could reach the toolbar.
fn refuse_old_version(shell: &WebView) -> wry::Result<()> {
    let profile = shell.webview().cast::<ICoreWebView2_13>().and_then(|webview| unsafe { webview.Profile() });
    // The newest part that Alp cannot do without.
    let newest = profile.and_then(|profile| profile.cast::<ICoreWebView2Profile8>());
    if newest.is_err_and(|error| error.code() == E_NOINTERFACE) {
        let version = wry::webview_version().unwrap_or_else(|_| "unknown".into());
        let message = format!(
            "The WebView2 Runtime on this PC is too old. Its version is {version}, and Alp needs {OLDEST_WEBVIEW2} or \
             newer. Install Alp again to get the latest one."
        );
        return Err(std::io::Error::other(message).into());
    }
    Ok(())
}

/// Whether WebView2 forgets what this tab does.
fn is_private(webview: &ICoreWebView2) -> windows::core::Result<bool> {
    let mut private = BOOL::default();
    unsafe { webview.cast::<ICoreWebView2_13>()?.Profile()?.IsInPrivateModeEnabled(&mut private) }?;
    Ok(private.as_bool())
}

fn on_process_failed(
    webview: &ICoreWebView2,
    failed: impl Fn(COREWEBVIEW2_PROCESS_FAILED_KIND) + 'static,
) -> windows::core::Result<()> {
    let handler = ProcessFailedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
        unsafe { args.ProcessFailedKind(&mut kind) }?;
        eprintln!("alp: a process of WebView2 failed, kind {}", kind.0);
        failed(kind);
        Ok(())
    }));
    unsafe { webview.add_ProcessFailed(&handler, &mut 0) }
}

fn key(key: VIRTUAL_KEY) -> Option<Key> {
    Some(match key {
        VK_TAB => Key::Tab,
        VK_LEFT => Key::Left,
        VK_RIGHT => Key::Right,
        VK_PRIOR => Key::PageUp,
        VK_NEXT => Key::PageDown,
        VK_OEM_COMMA => Key::Char(','),
        VK_OEM_PLUS | VK_ADD => Key::Char('+'),
        VK_OEM_MINUS | VK_SUBTRACT => Key::Char('-'),
        VK_NUMPAD0 => Key::Char('0'),
        // Letters and digits have the code of their upper-case ASCII character.
        VIRTUAL_KEY(code @ (0x30..=0x39 | 0x41..=0x5A)) => {
            Key::Char(char::from(code as u8).to_ascii_lowercase())
        }
        VIRTUAL_KEY(code @ 0x70..=0x7B) => Key::Function((code - 0x6F) as u8),
        _ => return None,
    })
}

pub fn attach_tab(
    tab: &WebView,
    id: TabId,
    logins: Option<SpaceId>,
    proxy: &EventLoopProxy<UserEvent>,
    blocker: &Rc<Blocker>,
) -> wry::Result<Hooks> {
    let webview = tab.webview();
    let mut token = 0;
    let (events, pinned) = (proxy.clone(), blocker.clone());
    // Before the ad blocker, which must not prepare for a page that does not come.
    unsafe {
        webview.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut url = PWSTR::null();
                args.Uri(&mut url)?;
                let url = take_pwstr(url);
                if pinned.leaves_pinned(id, &url) && is_click(&args)? {
                    args.SetCancel(true)?;
                    let _ = events.send_event(UserEvent::PeekAt(id, url));
                }
                Ok(())
            })),
            &mut token,
        )?;
    }
    let (events, notices) = (proxy.clone(), proxy.clone());
    let blocked = move || {
        let _ = events.send_event(UserEvent::Blocked(id));
    };
    let hooks = requests::attach(&webview, blocker, blocked, move |message| {
        let _ = notices.send_event(UserEvent::Notice(id, message));
    })?;
    let sender = |event: fn(TabId) -> UserEvent| {
        let proxy = proxy.clone();
        move || {
            let _ = proxy.send_event(event(id));
            Ok(())
        }
    };
    unsafe {
        let settings = webview.Settings()?;
        settings.SetIsStatusBarEnabled(true)?;
        let private = is_private(&webview).unwrap_or(false);
        settings.cast::<ICoreWebView2Settings4>()?.SetIsPasswordAutosaveEnabled(!private)?;

        // A navigation that replaces another one starts before the other one completes.
        let latest = Rc::new(Cell::new(None));
        let started = latest.clone();
        let events = proxy.clone();
        webview.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut is_cancelled = BOOL::default();
                args.Cancel(&mut is_cancelled)?;
                if is_cancelled.as_bool() {
                    // The page opens in front of this one, which stays as it is.
                    return Ok(());
                }
                let mut navigation = 0;
                args.NavigationId(&mut navigation)?;
                // Redirects start again with the same ID.
                if started.replace(Some(navigation)) != Some(navigation) {
                    let mut url = PWSTR::null();
                    args.Uri(&mut url)?;
                    let _ = events.send_event(UserEvent::Navigating(id, take_pwstr(url)));
                }
                Ok(())
            })),
            &mut token,
        )?;
        let events = proxy.clone();
        webview.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |webview, args| {
                let (Some(webview), Some(args)) = (webview, args) else { return Ok(()) };
                let mut navigation = 0;
                args.NavigationId(&mut navigation)?;
                if latest.get() != Some(navigation) {
                    return Ok(());
                }
                let mut success = BOOL::default();
                args.IsSuccess(&mut success)?;
                if !success.as_bool() {
                    let mut url = PWSTR::null();
                    webview.Source(&mut url)?;
                    let _ = events.send_event(UserEvent::Failed(id, take_pwstr(url)));
                }
                let _ = events.send_event(UserEvent::Loading(id, false));
                Ok(())
            })),
            &mut token,
        )?;
        // WebView2 shows an error in place of a crashed page, but may never complete its navigation.
        let (events, crashed) = (proxy.clone(), hooks.crashed.clone());
        on_process_failed(&webview, move |kind| {
            if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
                crashed.set(true);
                let _ = events.send_event(UserEvent::Loading(id, false));
            }
        })?;
        // Also covers in-page navigation, which never fires a page load.
        let changed = sender(UserEvent::Changed);
        webview.add_SourceChanged(
            &SourceChangedEventHandler::create(Box::new(move |_, _| changed())),
            &mut token,
        )?;
        let changed = sender(UserEvent::Changed);
        webview.add_HistoryChanged(
            &HistoryChangedEventHandler::create(Box::new(move |_, _| changed())),
            &mut token,
        )?;
        let closed = sender(UserEvent::Closed);
        webview.add_WindowCloseRequested(
            &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| closed())),
            &mut token,
        )?;

        if let Ok(webview) = webview.cast::<ICoreWebView2_10>() {
            let handler = BasicAuthenticationRequestedEventHandler::create(Box::new(|_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut url = PWSTR::null();
                args.Uri(&mut url)?;
                let url = url::Url::parse(&take_pwstr(url)).ok();
                if url.is_some_and(|url| url.host_str() == Some(cards::MAIL_HOST)) {
                    args.SetCancel(true)?;
                }
                Ok(())
            }));
            webview.add_BasicAuthenticationRequested(&handler, &mut token)?;
        }

        let focused = sender(UserEvent::PageFocused);
        tab.controller()
            .add_GotFocus(&FocusChangedEventHandler::create(Box::new(move |_, _| focused())), &mut token)?;

        let events = proxy.clone();
        tab.controller().add_ZoomFactorChanged(
            &ZoomFactorChangedEventHandler::create(Box::new(move |_, _| {
                let _ = events.send_event(UserEvent::Zoomed(id));
                Ok(())
            })),
            &mut token,
        )?;

        // Older versions of the runtime can only ask in their own window.
        let asks = webview.cast::<ICoreWebView2_26>().is_ok_and(|webview| {
            let (events, running) = (proxy.clone(), hooks.downloads.clone());
            let handler = SaveFileSecurityCheckStartingEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut path = PWSTR::null();
                args.FilePath(&mut path)?;
                let path = PathBuf::from(take_pwstr(path));
                let is_for_it = |download: &RunningDownload| download.is_for(&path).then(|| download.path.clone());
                let started = running.borrow().iter().find_map(is_for_it);
                // WebView2 has a rule for each of these types, which may be to keep the file. If no download has
                // told of it, the user has just chosen to save the file.
                match started.filter(|path| is_dangerous(path)) {
                    Some(path) => {
                        let _ = events.send_event(UserEvent::AskToKeep(KeepRequest::new(args, path)?));
                        Ok(())
                    }
                    None => args.SetSuppressDefaultPolicy(true),
                }
            }));
            webview.add_SaveFileSecurityCheckStarting(&handler, &mut 0).is_ok()
        });
        // WebView2 sometimes opens its window by itself when the tab of a download closes, and that takes the keyboard.
        if asks && let Ok(webview) = webview.cast::<ICoreWebView2_9>() {
            let handler = IsDefaultDownloadDialogOpenChangedEventHandler::create(Box::new(|webview, _| {
                let Some(webview) = webview else { return Ok(()) };
                let webview = webview.cast::<ICoreWebView2_9>()?;
                let mut is_open = BOOL::default();
                webview.IsDefaultDownloadDialogOpen(&mut is_open)?;
                if is_open.as_bool() { webview.CloseDefaultDownloadDialog() } else { Ok(()) }
            }));
            webview.add_IsDefaultDownloadDialogOpenChanged(&handler, &mut token)?;
        }
        let (events, running, opening) = (proxy.clone(), hooks.downloads.clone(), hooks.opening.clone());
        webview.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
            &DownloadStartingEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let download = args.DownloadOperation()?;
                let (mut url, mut path) = (PWSTR::null(), PWSTR::null());
                download.Uri(&mut url)?;
                args.ResultFilePath(&mut path)?;
                let (url, path) = (take_pwstr(url), PathBuf::from(take_pwstr(path)));
                // The window of WebView2 would cover the page, and stays empty in some versions.
                args.SetHandled(asks)?;
                let started = UserEvent::DownloadStarted { url: url.clone(), path: path.clone(), tab: Some(id) };
                let _ = events.send_event(started);
                running.borrow_mut().push(RunningDownload {
                    url: url.clone(),
                    path: path.clone(),
                    operation: download.clone(),
                });
                if opening.get() {
                    // The tab has no page and will not get one.
                    let _ = events.send_event(UserEvent::Closed(id));
                }
                let (ended, running) = (events.clone(), running.clone());
                download.add_StateChanged(
                    &StateChangedEventHandler::create(Box::new(move |download, _| {
                        let Some(download) = download else { return Ok(()) };
                        let mut state = COREWEBVIEW2_DOWNLOAD_STATE::default();
                        download.State(&mut state)?;
                        if state != COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS {
                            running.borrow_mut().retain(|download| download.path != path);
                            let success = state == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED;
                            let (url, path) = (url.clone(), Some(path.clone()));
                            let _ = ended.send_event(UserEvent::Downloaded { url, path, success });
                        }
                        Ok(())
                    })),
                    &mut 0,
                )
            })),
            &mut token,
        )?;

        // Older versions of the runtime cannot mute tabs, so they do not show which ones play sound either.
        if let Ok(webview) = webview.cast::<ICoreWebView2_8>() {
            let events = proxy.clone();
            webview.add_IsDocumentPlayingAudioChanged(
                &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |webview, _| {
                    let Some(webview) = webview else { return Ok(()) };
                    let mut playing = BOOL::default();
                    webview.cast::<ICoreWebView2_8>()?.IsDocumentPlayingAudio(&mut playing)?;
                    let _ = events.send_event(UserEvent::Playing(id, playing.as_bool()));
                    Ok(())
                })),
                &mut token,
            )?;
        }

        // Without it, tabs show no icons.
        if let Ok(webview) = webview.cast::<ICoreWebView2_15>() {
            let events = proxy.clone();
            webview.add_FaviconChanged(
                &FaviconChangedEventHandler::create(Box::new(move |webview, _| {
                    let Some(webview) = webview else { return Ok(()) };
                    let webview = webview.cast::<ICoreWebView2_15>()?;
                    let (mut url, mut icon) = (PWSTR::null(), PWSTR::null());
                    webview.Source(&mut url)?;
                    webview.FaviconUri(&mut icon)?;
                    let (url, events) = (take_pwstr(url), events.clone());
                    // Without an icon, WebView2 would give a picture of its own.
                    if take_pwstr(icon).is_empty() {
                        return Ok(());
                    }
                    let page = webview.clone();
                    let done = GetFaviconCompletedHandler::create(Box::new(move |result, icon| {
                        result?;
                        let mut now = PWSTR::null();
                        page.Source(&mut now)?;
                        // The tab may show another page by now.
                        if let Some(icon) = icon.filter(|_| take_pwstr(now) == url) {
                            let _ = events.send_event(UserEvent::Icon(id, url, read_stream(&icon)?));
                        }
                        Ok(())
                    }));
                    webview.GetFavicon(COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, &done)
                })),
                &mut token,
            )?;
        }

        let events = proxy.clone();
        webview.add_ContainsFullScreenElementChanged(
            &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |webview, _| {
                let Some(webview) = webview else { return Ok(()) };
                let mut fullscreen = BOOL::default();
                webview.ContainsFullScreenElement(&mut fullscreen)?;
                let _ = events.send_event(UserEvent::Fullscreen(id, fullscreen.as_bool()));
                Ok(())
            })),
            &mut token,
        )?;

        // wry's own handler runs first and blocks every popup. Popups the user asked for become
        // tabs; the deferral keeps `window.opener` working, which sign-in popups rely on.
        let events = proxy.clone();
        let blocker = blocker.clone();
        webview.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(move |webview, args| {
                let (Some(webview), Some(args)) = (webview, args) else { return Ok(()) };
                let mut user_initiated = BOOL::default();
                args.IsUserInitiated(&mut user_initiated)?;
                let (mut page, mut url) = (PWSTR::null(), PWSTR::null());
                webview.Source(&mut page)?;
                let page = take_pwstr(page);
                args.Uri(&mut url)?;
                let url = take_pwstr(url);
                if user_initiated.as_bool() && !blocker.blocks_popup(&page, &url) {
                    let deferral = args.GetDeferral()?;
                    let request = PopupRequest { args, deferral, url, peek: wants_peek(), opener: id, logins };
                    let _ = events.send_event(UserEvent::NewWindow(request));
                }
                Ok(())
            })),
            &mut token,
        )?;
    }
    Ok(hooks)
}

/// The content of a stream, or a little more than an icon can have of a longer one.
fn read_stream(stream: &IStream) -> windows::core::Result<Vec<u8>> {
    let mut content = Vec::new();
    let mut part = [0u8; 8192];
    while content.len() <= icons::MAX_BYTES {
        let mut count = 0;
        unsafe { stream.Read(part.as_mut_ptr().cast(), part.len() as u32, Some(&mut count)) }.ok()?;
        if count == 0 {
            break;
        }
        content.extend_from_slice(&part[..count as usize]);
    }
    Ok(content)
}

/// Whether a click on a link starts this, and not a form, whose content would get lost, a redirect, or going back.
fn is_click(args: &ICoreWebView2NavigationStartingEventArgs) -> windows::core::Result<bool> {
    let (mut by_user, mut redirected, mut has_content) = (BOOL::default(), BOOL::default(), BOOL::default());
    let mut kind = COREWEBVIEW2_NAVIGATION_KIND_NEW_DOCUMENT;
    unsafe {
        args.IsUserInitiated(&mut by_user)?;
        args.IsRedirected(&mut redirected)?;
        args.RequestHeaders()?.Contains(w!("Content-Type"), &mut has_content)?;
        args.cast::<ICoreWebView2NavigationStartingEventArgs3>()?.NavigationKind(&mut kind)?;
    }
    let is_new = kind == COREWEBVIEW2_NAVIGATION_KIND_NEW_DOCUMENT;
    Ok(is_new && by_user.as_bool() && !redirected.as_bool() && !has_content.as_bool())
}

/// Whether the user holds Shift, and not Ctrl, which opens a new tab.
pub fn wants_peek() -> bool {
    let held = |key: VIRTUAL_KEY| unsafe { GetAsyncKeyState(key.0.into()) } < 0;
    held(VK_SHIFT) && !held(VK_CONTROL)
}

pub fn set_muted(tab: &WebView, muted: bool) -> wry::Result<()> {
    Ok(unsafe { tab.webview().cast::<ICoreWebView2_8>()?.SetIsMuted(muted) }?)
}

/// Stops everything in a hidden page, and calls `done` when that has worked. WebView2 refuses it for pages that need
/// to go on.
pub fn suspend(tab: &WebView, done: impl FnOnce() + 'static) -> wry::Result<()> {
    let handler = TrySuspendCompletedHandler::create(Box::new(move |result, is_suspended| {
        if result.is_ok() && is_suspended {
            done();
        }
        Ok(())
    }));
    save_memory(tab);
    Ok(unsafe { tab.webview().cast::<ICoreWebView2_3>()?.TrySuspend(&handler) }?)
}

pub fn is_suspended(tab: &WebView) -> bool {
    let mut suspended = BOOL::default();
    let webview = tab.webview().cast::<ICoreWebView2_3>();
    webview.is_ok_and(|webview| unsafe { webview.IsSuspended(&mut suspended) }.is_ok()) && suspended.as_bool()
}

/// Lets a page go on that `suspend` or `save_memory` has slowed down.
pub fn resume(tab: &WebView) {
    if is_suspended(tab)
        && let Err(error) = tab.webview().cast::<ICoreWebView2_3>().and_then(|webview| unsafe { webview.Resume() })
    {
        eprintln!("alp: cannot wake a tab: {error}");
    }
    set_memory(tab, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL);
}

/// Lets a page go on with less memory, if the runtime is new enough for that.
pub fn save_memory(tab: &WebView) {
    set_memory(tab, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW);
}

fn set_memory(tab: &WebView, level: COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL) {
    let mut present = COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL::default();
    let Ok(webview) = tab.webview().cast::<ICoreWebView2_19>() else { return };
    let is_same = unsafe { webview.MemoryUsageTargetLevel(&mut present) }.is_ok() && present == level;
    if !is_same && let Err(error) = unsafe { webview.SetMemoryUsageTargetLevel(level) } {
        eprintln!("alp: cannot change the memory of a tab: {error}");
    }
}

/// How large the page is now, which the user may have changed with the mouse wheel.
pub fn zoom(tab: &WebView) -> wry::Result<f64> {
    let mut zoom = 1.0;
    unsafe { tab.controller().ZoomFactor(&mut zoom) }?;
    Ok(zoom)
}

pub fn stop(tab: &WebView) -> wry::Result<()> {
    Ok(unsafe { tab.webview().Stop() }?)
}

/// Keeps menus and autofill popups next to the page.
pub fn window_moved<'a>(webviews: impl IntoIterator<Item = &'a WebView>) -> wry::Result<()> {
    for webview in webviews {
        unsafe { webview.controller().NotifyParentWindowPositionChanged() }?;
    }
    Ok(())
}
