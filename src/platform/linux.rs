// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! WebKitGTK, and the parts of it that wry does not expose.

mod filter;
mod private_data;
mod system_shortcut;

use std::{
    cell::{Cell, RefCell},
    env,
    error::Error,
    fs,
    io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    sync::mpsc::Sender,
    thread,
    time::{Duration, Instant},
};

use gtk::{
    gdk,
    gdk_pixbuf::InterpType,
    gio,
    glib::{self, Propagation, UserDirectory, thread_guard::ThreadGuard},
    prelude::*,
};
use tao::{
    event_loop::{EventLoop, EventLoopProxy},
    platform::unix::WindowExtUnix,
    window::{Icon, Window, WindowBuilder},
};
use webkit2gtk::{
    AuthenticationRequestExt,
    BackForwardListExt, Download, DownloadExt, FindControllerExt, FindOptions, GeolocationPermissionRequest, LoadEvent,
    MediaCaptureState, NavigationPolicyDecision, NetworkError, PluginError, PolicyError,
    NavigationPolicyDecisionExt, NavigationType, NotificationPermissionRequest, PermissionRequest,
    PermissionRequestExt, PolicyDecision, PolicyDecisionExt, PolicyDecisionType, ResponsePolicyDecision, ResponsePolicyDecisionExt,
    URIRequestExt, URIResponseExt, UserContentInjectedFrames, UserContentManager, UserContentManagerExt,
    UserMediaPermissionRequest, UserMediaPermissionRequestExt, UserScript, UserScriptInjectionTime,
    WebContextExt, WebViewExt, WebViewSessionState, WebsiteData, WebsiteDataManagerExt, WebsiteDataManagerExtManual, WebsiteDataTypes,
};
use wry::{
    NewWindowOpener, NewWindowResponse, WebView, WebViewBuilder, WebViewBuilderExtUnix,
    WebViewExtUnix,
};

use super::{
    Area, ask_page_for_color, error_page,
    rules::{TabScripts, Verdict, direction, judge_page, open_from_page},
    shortcuts::{Key, Modifiers, shortcut},
};
pub use super::shortcuts::usual_keys;
use filter::{add_scripts, set_filter, set_rules};
pub use filter::{RuleSet, apply_filter, install_list, remove_rules, restore_filter};
pub use private_data::{PrivateData, delete_left_private_data};
pub use system_shortcut::{SystemShortcut, has_system_shortcuts};
use crate::{
    FindQuery, MenuEntry, TabId, UserEvent,
    blocker::{Blocker, belongs_to, domain},
    cards, engine,
    profile::free_name,
    recording::{Recording, Use},
    session::SpaceId,
    shortcuts::{Combination, resolve},
    tint::Color,
};

pub const START_HINT: &str = "It needs WebKitGTK 4.1 and user namespaces. See the README.";
const ICON: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/icon.rgba"));
const ICON_SIZE: u32 = 128;
/// The longest side of the icon of a website, which is enough for screens with a high resolution.
const SITE_ICON_SIZE: i32 = 32;
/// Pages with more matches only say so.
const MAX_MATCHES: u32 = 1000;

pub type Opener = NewWindowOpener;

/// The key of the `Content` that a webview uses.
const CONTENT: &str = "alp-content";

/// The key of the ID of the tab that a webview belongs to.
const TAB: &str = "alp-tab";

/// Where scripts run that the page must not change.
const WORLD: &str = "alp";

const MIDDLE_BUTTON: u32 = 2;

/// WebKitGTK has this property since version 2.50. The bindings would not start with older ones.
const THEME_COLOR: &str = "theme-color";

thread_local! {
    /// The downloads that have not ended.
    static DOWNLOADS: RefCell<Vec<Download>> = const { RefCell::new(Vec::new()) };
}

/// What the ad blocker adds to the pages of a tab.
pub struct Hooks {
    id: TabId,
    content: Content,
    blocker: Rc<Blocker>,
    from_form: Rc<Cell<bool>>,
}

impl Drop for Hooks {
    fn drop(&mut self) {
        let left = self.content.scripts.borrow_mut().close(self.id);
        if !left.is_empty() {
            set_rules(&self.content, &self.blocker, &left);
        }
    }
}

/// WebKitGTK gives a tab that a page opens the content manager of that page, and ignores its own.
#[derive(Clone)]
struct Content {
    manager: UserContentManager,
    scripts: TabScripts,
    /// Whether a page has opened the tab.
    is_popup: bool,
}

impl Content {
    fn of(webview: &webkit2gtk::WebView) -> Option<Self> {
        // Nothing else uses this key.
        unsafe { webview.data::<Self>(CONTENT).map(|content| content.as_ref().clone()) }
    }
}

pub fn show_error(message: &str) {
    eprintln!("{message}");
    if gtk::is_initialized() {
        let dialog = gtk::MessageDialog::new(
            None::<&gtk::Window>,
            gtk::DialogFlags::MODAL,
            gtk::MessageType::Error,
            gtk::ButtonsType::Close,
            message,
        );
        dialog.run();
        unsafe { dialog.destroy() };
    }
}

pub fn data_dir() -> Option<PathBuf> {
    let base = env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|path| path.is_absolute());
    let base = base.or_else(|| Some(env::home_dir()?.join(".local/share")))?;
    Some(base.join("alp"))
}

/// Makes the folder if it is missing, and lets no other user of the computer look into it.
pub fn keep_from_others(folder: &Path) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    fs::set_permissions(folder, fs::Permissions::from_mode(0o700))
}

/// Wakes the event loop at this time. tao forgets to do so on Linux while nothing else happens.
pub fn wake_at(time: Instant) {
    thread_local!(static NEXT: Cell<Option<Instant>> = const { Cell::new(None) });
    let now = Instant::now();
    if NEXT.get().is_some_and(|next| next <= time) {
        return;
    }
    NEXT.set(Some(time));
    // GTK counts in whole milliseconds, and too early would be of no use.
    let wait = time.saturating_duration_since(now) + Duration::from_millis(1);
    glib::timeout_add_local_once(wait, move || {
        if NEXT.get() == Some(time) {
            NEXT.set(None);
        }
    });
}

pub fn with_icon(
    builder: WindowBuilder,
    _event_loop: &EventLoop<UserEvent>,
) -> Result<WindowBuilder, Box<dyn Error>> {
    Ok(builder.with_window_icon(Some(Icon::from_rgba(ICON.to_vec(), ICON_SIZE, ICON_SIZE)?)))
}

/// Runs pages in a sandbox, which WebKitGTK leaves off by default. That is only possible before the
/// first page loads. wry only gives access to its context through a webview, so this makes an empty one.
/// The first webview of a context also decides where all its downloads go, so that must be set in `builder`.
///
/// Passwords that sites ask for with HTTP go to the keyring of the desktop, which all contexts share, unless
/// `keeps_passwords` is `false`.
///
/// WebKitGTK only finds the icons of websites with a folder for them. It writes the addresses of all pages into that,
/// so this one is in memory. Alp keeps the icons itself.
pub fn prepare_context(
    builder: WebViewBuilder,
    keeps_passwords: bool,
    icons: Option<&Path>,
) -> Result<(), Box<dyn Error>> {
    // WebKitGTK ends the process when it cannot set up the sandbox, so try that first.
    let test = Command::new("bwrap")
        .args(["--ro-bind", "/", "/", "--proc", "/proc", "--dev", "/dev"])
        .args(["--unshare-user", "--unshare-pid", "--unshare-net", "true"])
        .output();
    // WebKitGTK may know another place for a missing `bwrap`.
    if let Ok(output) = test
        && !output.status.success()
    {
        let reason = String::from_utf8_lossy(&output.stderr);
        return Err(format!("The sandbox for websites does not work.\n{}", reason.trim()).into());
    }
    let webview = builder.build_gtk(&gtk::Box::new(gtk::Orientation::Vertical, 0))?;
    let context = webview.webview().context().ok_or("the webview has no context")?;
    context.set_sandbox_enabled(true);
    // An environment variable makes WebKitGTK ignore this.
    if !context.is_sandbox_enabled() {
        return Err("The sandbox for websites is off.\nAlp does not start with the environment variable \
                    WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS."
            .into());
    }
    if let Some(icons) = icons.and_then(Path::to_str) {
        context.set_favicon_database_directory(Some(icons));
    }
    if !keeps_passwords {
        let data = context.website_data_manager().ok_or("the context has no data")?;
        data.set_persistent_credential_storage_enabled(false);
    }
    context.connect_download_started(|_, download| {
        DOWNLOADS.with_borrow_mut(|downloads| downloads.push(download.clone()));
        // Also follows a failure.
        download.connect_finished(|ended| {
            DOWNLOADS.with_borrow_mut(|downloads| downloads.retain(|download| download != ended));
        });
    });
    Ok(())
}

/// The tab with the page that a download from this address comes from. The download is about to get its file.
pub fn tab_of_download(url: &str) -> Option<TabId> {
    let is_it = |download: &&Download| {
        download.destination().is_none()
            && download.request().and_then(|request| request.uri()).is_some_and(|address| address == url)
    };
    let webview = DOWNLOADS.with_borrow(|downloads| downloads.iter().rev().find(is_it)?.web_view())?;
    // Nothing else uses this key.
    unsafe { webview.data::<TabId>(TAB).map(|id| *id.as_ref()) }
}

/// Ends the download to this file, if there is one. WebKitGTK deletes what is there already, and tells of the end.
pub fn cancel_download(file: &Path, _proxy: &EventLoopProxy<UserEvent>) {
    let is_for_it = |download: &&Download| download.destination().is_some_and(|path| Path::new(&*path) == file);
    let found = DOWNLOADS.with_borrow(|downloads| downloads.iter().find(is_for_it).cloned());
    // Its end changes the list.
    if let Some(download) = found {
        download.cancel();
    }
}

/// The container for the toolbar, and what it shares with those of the pages. The toolbar is in front, as its
/// suggestions cover the page.
pub struct Host {
    shell: gtk::Box,
    /// For what is in front of everything else. Hidden most of the time.
    front: gtk::Box,
    overlay: gtk::Overlay,
    proxy: EventLoopProxy<UserEvent>,
    shell_focused: Rc<Cell<bool>>,
    /// The last menu, which must live as long as it is open.
    menu: RefCell<Option<gtk::Menu>>,
}

impl Host {
    pub fn new(
        window: &Window,
        proxy: &EventLoopProxy<UserEvent>,
        shell_focused: &Rc<Cell<bool>>,
        // `PrivateData` is all that a private window needs.
        _private: bool,
    ) -> Result<Self, Box<dyn Error>> {
        let content = window.default_vbox().ok_or("the window has no container")?;
        let shell = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let overlay = gtk::Overlay::new();
        // Only this one decides how small the window can be.
        overlay.add(&gtk::Box::new(gtk::Orientation::Vertical, 0));
        overlay.add_overlay(&shell);
        content.pack_start(&overlay, true, true, 0);
        overlay.show_all();
        let front = gtk::Box::new(gtk::Orientation::Vertical, 0);
        overlay.add_overlay(&front);

        let shell_focused = shell_focused.clone();
        let host = Self { shell, front, overlay, proxy: proxy.clone(), shell_focused, menu: RefCell::default() };
        // The window sees keys before the webview that has the keyboard.
        let proxy = proxy.clone();
        window.gtk_window().connect_key_press_event(move |_, event| {
            if cards::is_open() {
                let _ = proxy.send_event(UserEvent::Command(crate::Command::HideCard));
            }
            let state = event.state();
            // The desktop and other programs have shortcuts with this key, but Alp has none.
            if state.intersects(gdk::ModifierType::SUPER_MASK | gdk::ModifierType::MOD4_MASK) {
                return Propagation::Proceed;
            }
            let modifiers = Modifiers {
                ctrl: state.contains(gdk::ModifierType::CONTROL_MASK),
                shift: state.contains(gdk::ModifierType::SHIFT_MASK),
                alt: state.contains(gdk::ModifierType::MOD1_MASK),
                cmd: false,
            };
            let typed = key(event.keyval());
            let placed = placed_key(event, typed);
            // What the user has chosen by the place of a key goes before the usual shortcut for its sign.
            let own = placed.and_then(|key| resolve(Combination { modifiers, key }, None));
            let usual = || [typed, placed].into_iter().flatten().find_map(|key| shortcut(key, modifiers));
            match own.or_else(usual) {
                Some(command) => {
                    let _ = proxy.send_event(UserEvent::Command(command));
                    Propagation::Stop
                }
                None => Propagation::Proceed,
            }
        });
        Ok(host)
    }

    /// Notes when this webview gets the keyboard.
    fn watch_focus(&self, webview: &WebView, is_shell: bool) {
        let shell_focused = self.shell_focused.clone();
        webview.webview().connect_focus_in_event(move |_, _| {
            shell_focused.set(is_shell);
            Propagation::Proceed
        });
    }

    pub fn build_shell(&self, _window: &Window, builder: WebViewBuilder) -> wry::Result<WebView> {
        let shell = builder.build_gtk(&self.shell)?;
        self.watch_focus(&shell, true);
        let proxy = self.proxy.clone();
        shell.webview().connect_web_process_terminated(move |_, _| {
            let _ = proxy.send_event(UserEvent::ShellCrashed);
        });
        Ok(shell)
    }

    /// Makes a page of Alp itself that is in front of everything else, and hidden at first.
    pub fn build_front(
        &self,
        _window: &Window,
        _shell: &WebView,
        builder: WebViewBuilder,
    ) -> wry::Result<WebView> {
        let front = builder.with_visible(false).build_gtk(&self.front)?;
        self.watch_focus(&front, true);
        let webview = front.webview();
        let container = self.front.clone();
        webview.connect_visible_notify(move |webview| container.set_visible(webview.get_visible()));
        let proxy = self.proxy.clone();
        webview.connect_web_process_terminated(move |_, _| {
            let _ = proxy.send_event(UserEvent::FrontCrashed);
        });
        Ok(front)
    }

    /// The place of the mouse in the window. tao measures it from the edge of the page below the mouse.
    pub fn mouse(&self) -> Option<(f64, f64)> {
        let window = self.overlay.window()?;
        let mouse = window.display().default_seat()?.pointer()?;
        let (_, x, y, _) = window.device_position(&mouse);
        let place = self.overlay.allocation();
        Some((f64::from(x - place.x()), f64::from(y - place.y())))
    }

    /// Shows a menu at the mouse. `None` stands for a line between entries.
    pub fn show_menu(&self, window: &Window, entries: Vec<Option<MenuEntry>>) {
        let Some(window) = window.gtk_window().window() else { return };
        let Some(mouse) = window.display().default_seat().and_then(|seat| seat.pointer()) else { return };
        if let Some(old) = self.menu.take() {
            old.popdown();
        }
        let menu = gtk::Menu::new();
        for entry in entries {
            let Some(MenuEntry { text, enabled, command }) = entry else {
                menu.append(&gtk::SeparatorMenuItem::new());
                continue;
            };
            let item = gtk::MenuItem::with_label(&text);
            item.set_sensitive(enabled);
            let proxy = self.proxy.clone();
            item.connect_activate(move |_| {
                let _ = proxy.send_event(UserEvent::Command(command.clone()));
            });
            menu.append(&item);
        }
        menu.show_all();
        // The click went to the process of the toolbar, so GTK does not know what the menu is for.
        let mut click = gdk::Event::new(gdk::EventType::ButtonPress);
        click.set_device(Some(&mouse));
        let (_, x, y, _) = window.device_position(&mouse);
        let place = gdk::Rectangle::new(x, y, 1, 1);
        menu.popup_at_rect(&window, &place, gdk::Gravity::SouthEast, gdk::Gravity::NorthWest, Some(&click));
        self.menu.replace(Some(menu));
    }

    pub fn build_tab(
        &self,
        _window: &Window,
        _shell: &WebView,
        mut builder: WebViewBuilder,
        opener: Option<Opener>,
        // The context in `builder` has them.
        _logins: Option<SpaceId>,
    ) -> wry::Result<WebView> {
        let shared = opener.as_ref().and_then(|opener| Content::of(&opener.webview));
        let shared = shared.map(|content| Content { is_popup: true, ..content });
        if let Some(opener) = opener {
            builder = builder.with_related_view(opener.webview);
        }
        let container = gtk::Box::new(gtk::Orientation::Vertical, 0);
        container.show();
        self.overlay.add_overlay(&container);
        self.overlay.reorder_overlay(&self.shell, -1);
        self.overlay.reorder_overlay(&self.front, -1);
        let tab = builder.build_gtk(&container)?;
        self.watch_focus(&tab, false);
        let webview = tab.webview();
        // The container of a hidden page would keep clicks from the page behind it.
        let own = container.clone();
        webview.connect_visible_notify(move |webview| own.set_visible(webview.get_visible()));
        webview.connect_destroy(move |_| {
            let container = container.clone();
            // It still handles that its page goes.
            glib::idle_add_local_once(move || unsafe { container.destroy() });
        });
        let own = || {
            let manager = webview.user_content_manager().expect("wry gives each webview its manager");
            Content { manager, scripts: TabScripts::default(), is_popup: false }
        };
        unsafe { webview.set_data(CONTENT, shared.unwrap_or_else(own)) };
        Ok(tab)
    }
}

/// Puts text into the clipboard.
pub fn copy_text(_window: &Window, text: &str) -> Result<(), Box<dyn Error>> {
    let display = gdk::Display::default().ok_or("there is no display")?;
    let clipboard = gtk::Clipboard::default(&display).ok_or("there is no clipboard")?;
    clipboard.set_text(text);
    // Otherwise, the text would go with Alp.
    clipboard.store();
    Ok(())
}

/// Deletes the cookies and other data of the site of this page. WebKitGTK sorts them by domain. `done` gets to
/// know whether that has worked.
pub fn clear_data_of_site(
    tab: &WebView,
    url: &url::Url,
    done: impl FnOnce(Result<(), String>) + 'static,
) -> wry::Result<()> {
    let Some(domain) = domain(url.as_str()) else { return Err(io::Error::other("this is no website").into()) };
    let manager = tab.webview().website_data_manager().ok_or_else(|| io::Error::other("there is no data"))?;
    let types = WebsiteDataTypes::all();
    manager.clone().fetch(types, gio::Cancellable::NONE, move |found| {
        let found = match found {
            Ok(found) => found,
            Err(error) => return done(Err(error.to_string())),
        };
        let is_wanted = |data: &&WebsiteData| data.name().is_some_and(|name| belongs_to(&name, &domain));
        let wanted: Vec<&WebsiteData> = found.iter().filter(is_wanted).collect();
        // WebKitGTK does not accept an empty list.
        if wanted.is_empty() {
            return done(Ok(()));
        }
        // The bindings want this to be able to change its thread, but it runs on this one.
        let done = ThreadGuard::new(done);
        manager.remove(types, &wanted, gio::Cancellable::NONE, |result| {
            done.into_inner()(result.map_err(|error| error.to_string()));
        });
    });
    Ok(())
}

/// Whether spaces can have their own logins.
pub fn has_own_logins(_shell: &WebView) -> bool {
    true
}

/// Where the websites in a space with its own logins keep their data.
pub fn logins_dir(space: SpaceId) -> Option<PathBuf> {
    Some(data_dir()?.join("spaces").join(space.to_string()))
}

/// Deletes the data of the websites in a space with its own logins, whose context must be gone. Tells whether that
/// has worked.
pub fn delete_logins(space: SpaceId, done: Sender<(SpaceId, bool)>) {
    let folder = logins_dir(space);
    thread::spawn(move || {
        let is_gone = folder.is_some_and(|folder| {
            let _ = fs::remove_dir_all(&folder);
            // The processes of WebKitGTK may still save something while they end.
            thread::sleep(Duration::from_millis(500));
            matches!(folder.try_exists(), Ok(false))
        });
        let _ = done.send((space, is_gone));
    });
}

/// Whether this page has the keyboard.
pub fn has_focus(tab: &WebView) -> bool {
    tab.webview().is_focus()
}

/// Without a Downloads folder in the user's settings, wry picks the folder Alp was started from.
pub fn choose_download_path(path: &mut PathBuf) {
    if glib::user_special_dir(UserDirectory::Downloads).is_some() {
        return;
    }
    let Some(folder) = downloads_dir() else { return };
    let Some(name) = path.file_name() else { return };
    if fs::create_dir_all(&folder).is_ok() {
        *path = free_name(&folder.join(name));
    }
}

pub fn show_in_folder(file: &Path) -> Result<(), Box<dyn Error>> {
    let folder = gio::File::for_path(file.parent().ok_or("the file has no folder")?);
    Ok(gio::AppInfo::launch_default_for_uri(&folder.uri(), None::<&gio::AppLaunchContext>)?)
}

pub fn become_default_browser() -> Result<&'static str, Box<dyn Error>> {
    let arguments = ["set", "default-web-browser", "alp.desktop"];
    if Command::new("xdg-settings").args(arguments).status()?.success() {
        Ok("Alp is your default browser now")
    } else {
        Err("xdg-settings failed".into())
    }
}

/// Ends when it is dropped.
pub struct FolderWatch(#[expect(dead_code)] gio::FileMonitor);

/// Sends the event whenever something changes in the folder.
pub fn watch_folder(
    folder: &Path,
    proxy: &EventLoopProxy<UserEvent>,
    event: fn() -> UserEvent,
) -> Result<FolderWatch, Box<dyn Error>> {
    let folder = gio::File::for_path(folder);
    let monitor = folder.monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)?;
    let proxy = proxy.clone();
    monitor.connect_changed(move |_, _, _, _| {
        let _ = proxy.send_event(event());
    });
    Ok(FolderWatch(monitor))
}

pub fn downloads_dir() -> Option<PathBuf> {
    glib::user_special_dir(UserDirectory::Downloads)
        .or_else(|| env::home_dir().map(|home| home.join("Downloads")))
}

/// The address of the page that opens a popup.
pub fn opening_page(opener: &Opener) -> Option<String> {
    opener.webview.uri().map(Into::into)
}

/// Whether the user holds Shift, and not Ctrl, which opens a new tab.
pub fn wants_peek() -> bool {
    let keymap = gdk::Display::default().and_then(|display| gdk::Keymap::for_display(&display));
    let held = keymap.map(|keymap| gdk::ModifierType::from_bits_truncate(keymap.modifier_state()));
    held.is_some_and(|held| {
        held.contains(gdk::ModifierType::SHIFT_MASK) && !held.contains(gdk::ModifierType::CONTROL_MASK)
    })
}

pub fn popup_response(tab: &WebView) -> NewWindowResponse {
    NewWindowResponse::Create { webview: tab.webview() }
}

/// Places the toolbar, unless it is hidden, and the pages on screen. GTK sizes the webviews itself, given what they
/// leave free on each side.
pub fn layout(
    window: &Window,
    shell: &WebView,
    shell_area: Option<Area>,
    pages: &[(&WebView, Area)],
) -> wry::Result<()> {
    let window = Area::of_window(window);
    let place = |webview: &WebView, area: Area| {
        let Some(container) = webview.webview().parent() else { return };
        let margin = |free: f64| free.max(0.0).round() as i32;
        // Otherwise, the start is on the right for languages that are written from there.
        container.set_direction(gtk::TextDirection::Ltr);
        container.set_margin_start(margin(area.x));
        container.set_margin_top(margin(area.y));
        container.set_margin_end(margin(window.width - area.x - area.width));
        container.set_margin_bottom(margin(window.height - area.y - area.height));
    };
    if let Some(container) = shell.webview().parent() {
        container.set_visible(shell_area.is_some());
    }
    if let Some(area) = shell_area {
        place(shell, area);
    }
    pages.iter().for_each(|(page, area)| place(page, *area));
    Ok(())
}

fn key(key: gdk::keys::Key) -> Option<Key> {
    use gdk::keys::constants as keys;

    Some(match key {
        // Shift+Tab arrives as its own key.
        keys::Tab | keys::KP_Tab | keys::ISO_Left_Tab => Key::Tab,
        keys::Left => Key::Left,
        keys::Right => Key::Right,
        keys::Page_Up | keys::KP_Page_Up => Key::PageUp,
        keys::Page_Down | keys::KP_Page_Down => Key::PageDown,
        keys::F1 => Key::Function(1),
        keys::F2 => Key::Function(2),
        keys::F3 => Key::Function(3),
        keys::F4 => Key::Function(4),
        keys::F5 => Key::Function(5),
        keys::F6 => Key::Function(6),
        keys::F7 => Key::Function(7),
        keys::F8 => Key::Function(8),
        keys::F9 => Key::Function(9),
        keys::F10 => Key::Function(10),
        keys::F11 => Key::Function(11),
        keys::F12 => Key::Function(12),
        key => Key::Char(key.to_unicode()?.to_ascii_lowercase()),
    })
}

/// The key by its place, if the keyboard types something there that is in no shortcut, such as a sign in place of a
/// digit, or a letter that is not Latin. The settings name these keys in the same way.
fn placed_key(event: &gdk::EventKey, typed: Option<Key>) -> Option<Key> {
    // AltGr types characters.
    if event.state().intersects(gdk::ModifierType::MOD3_MASK | gdk::ModifierType::MOD5_MASK) {
        return None;
    }
    key_at(typed, event.hardware_keycode(), |letter| {
        let keymap = gdk::Display::default().and_then(|display| gdk::Keymap::for_display(&display));
        // The user may have several keyboard layouts, each of which is a group.
        let is_active = |key: &gdk::KeymapKey| key.group() == i32::from(event.group());
        keymap.is_some_and(|keymap| keymap.entries_for_keyval(letter.into()).iter().any(is_active))
    })
}

/// `has_letter` tells whether the keyboard has this letter anywhere. Its own key is then the one for the shortcut.
fn key_at(typed: Option<Key>, code: u16, has_letter: impl Fn(char) -> bool) -> Option<Key> {
    /// The code of the first key in each row, and what a US keyboard types there.
    const ROWS: [(u16, &str); 4] = [(10, "1234567890"), (24, "qwertyuiop"), (38, "asdfghjkl"), (52, "zxcvbnm")];
    match typed {
        Some(Key::Char('a'..='z' | '0'..='9' | ',')) => return None,
        Some(Key::Char(_)) | None => {}
        Some(_) => return None,
    }
    let char = ROWS.into_iter().find_map(|(first, keys)| keys.chars().nth(code.checked_sub(first)?.into()))?;
    (char.is_ascii_digit() || !has_letter(char)).then_some(Key::Char(char))
}

pub fn attach_tab(
    tab: &WebView,
    id: TabId,
    _logins: Option<SpaceId>,
    proxy: &EventLoopProxy<UserEvent>,
    blocker: &Rc<Blocker>,
) -> wry::Result<Hooks> {
    let webview = tab.webview();
    unsafe { webview.set_data(TAB, id) };
    let sender = |event: fn(TabId) -> UserEvent| {
        let proxy = proxy.clone();
        move || {
            let _ = proxy.send_event(event(id));
        }
    };

    let events = proxy.clone();
    webview.connect_is_loading_notify(move |webview| {
        let _ = events.send_event(UserEvent::Loading(id, webview.is_loading()));
    });
    let events = proxy.clone();
    webview.connect_is_playing_audio_notify(move |webview| {
        let _ = events.send_event(UserEvent::Playing(id, webview.is_playing_audio()));
    });
    let recording = sender(UserEvent::RecordingChanged);
    webview.connect_camera_capture_state_notify(move |_| recording());
    let recording = sender(UserEvent::RecordingChanged);
    webview.connect_microphone_capture_state_notify(move |_| recording());
    if webview.has_property(THEME_COLOR) {
        let events = proxy.clone();
        webview.connect_notify_local(Some(THEME_COLOR), move |webview, _| {
            let _ = events.send_event(UserEvent::ThemeColor(id, theme_color(webview)));
        });
    }
    let events = proxy.clone();
    webview.connect_favicon_notify(move |webview| {
        if let (Some(url), Some(icon)) = (webview.uri(), webview.favicon())
            && let Some(png) = to_png(icon)
        {
            let _ = events.send_event(UserEvent::Icon(id, url.into(), png));
        }
    });
    // Also covers in-page navigation, which never fires a page load.
    let reported = sender(UserEvent::AddressReported);
    webview.connect_uri_notify(move |_| reported());
    // The host of the page on screen. While loading, `uri` already gives the address of the next page.
    let host = Rc::new(RefCell::new(None));
    let committed = host.clone();
    let events = proxy.clone();
    let content = Content::of(&webview).expect("`build_tab` sets it");
    let (frame_content, frame_blocker) = (content.clone(), blocker.clone());
    let hooks_blocker = blocker.clone();
    let (page_content, blocker) = (content.clone(), blocker.clone());
    // The address of a blocked page whose notice is about to load, so that this is not blocked, too.
    let notice = Rc::new(RefCell::new(None::<String>));
    let shown = notice.clone();
    // Whether the first address of the tab comes from the page that has opened it.
    let is_opening = Rc::new(Cell::new(content.is_popup));
    let opened = is_opening.clone();
    // The entry of the page on screen in the history.
    let on_screen = Rc::new(RefCell::new(None));
    let shown_item = on_screen.clone();
    webview.connect_load_changed(move |webview, event| {
        if event == LoadEvent::Committed {
            *shown.borrow_mut() = None;
            opened.set(false);
            *shown_item.borrow_mut() = webview.back_forward_list().and_then(|history| history.current_item());
        }
        if matches!(event, LoadEvent::Started | LoadEvent::Redirected)
            && let Some(url) = webview.uri()
        {
            set_filter(id, &page_content, &blocker, &url);
        }
        if event == LoadEvent::Committed
            && let Some(url) = webview.uri()
        {
            *committed.borrow_mut() =
                url::Url::parse(&url).ok().and_then(|url| url.host_str().map(str::to_owned));
            let _ = events.send_event(UserEvent::Committed(id, url.into()));
        }
    });
    let events = proxy.clone();
    webview.connect_load_failed(move |webview, _, url, error| {
        let _ = events.send_event(UserEvent::Failed(id, url.to_owned()));
        // Pages also "fail" when the user stops them or when they turn into a download.
        if error.matches(NetworkError::Cancelled) || !is_failure(error) {
            return false;
        }
        show_page_error(webview, url, error.message());
        true
    });
    let events = proxy.clone();
    webview.connect_web_process_terminated(move |webview, _| {
        // Keeps the address, so that reloading tries it again.
        let Some(url) = webview.uri() else { return };
        let _ = events.send_event(UserEvent::Failed(id, url.to_string()));
        show_page_error(webview, &url, "The page crashed.");
    });
    if let Some(history) = webview.back_forward_list() {
        let changed = sender(UserEvent::Changed);
        // The bindings have no method for this signal.
        history.connect_local("changed", false, move |_| {
            changed();
            None
        });
    }
    if let Some(finder) = webview.find_controller() {
        let events = proxy.clone();
        finder.connect_found_text(move |_, matches| {
            let _ = events.send_event(UserEvent::Found(id, Some(matches), None));
        });
        let failed = sender(|id| UserEvent::Found(id, Some(0), None));
        finder.connect_failed_to_find_text(move |_| failed());
    }
    webview.connect_authenticate(|_, request| {
        let is_unwanted = !request.is_for_proxy() && request.host().is_some_and(|host| host == cards::MAIL_HOST);
        if is_unwanted {
            request.cancel();
        }
        is_unwanted
    });
    let focused = sender(UserEvent::PageFocused);
    webview.connect_focus_in_event(move |_, _| {
        focused();
        Propagation::Proceed
    });
    // On `window.close()`, wry destroys the page before any other handler of `close` runs.
    let closed = sender(UserEvent::Closed);
    webview.connect_destroy(move |_| closed());

    // Returning `false` lets WebKitGTK go on and make the window fullscreen.
    let entered = sender(|id| UserEvent::Fullscreen(id, true));
    webview.connect_enter_fullscreen(move |_| {
        entered();
        false
    });
    let left = sender(|id| UserEvent::Fullscreen(id, false));
    webview.connect_leave_fullscreen(move |_| {
        left();
        false
    });

    let events = proxy.clone();
    let from_form = Rc::<Cell<bool>>::default();
    let sent_form = from_form.clone();
    webview.connect_decide_policy(move |webview, decision, kind| {
        let block = |url: &str| {
            decision.ignore();
            *notice.borrow_mut() = Some(url.to_owned());
            let _ = events.send_event(UserEvent::Failed(id, url.to_owned()));
            webview.load_alternate_html(engine::BLOCKED_PAGE, url, Some(url));
            true
        };
        if kind == PolicyDecisionType::NavigationAction {
            let navigation = decision.downcast_ref::<NavigationPolicyDecision>();
            let Some(action) = navigation.and_then(|navigation| navigation.navigation_action()) else {
                return false;
            };
            let Some(request) = action.request() else { return false };
            let Some(url) = request.uri() else { return false };
            // A popup has no address before its first page.
            let page = webview.uri().or_else(|| is_opening.get().then(|| url.clone()));
            let Some(page) = page else { return false };
            let held = gdk::ModifierType::from_bits_truncate(action.modifiers());
            let has_ctrl = held.contains(gdk::ModifierType::CONTROL_MASK);
            // WebKit decides about other addresses, such as those of files, which websites must not open.
            let is_link = action.navigation_type() == NavigationType::LinkClicked
                && (url.starts_with("https://") || url.starts_with("http://"));
            if is_link && !has_ctrl && held.contains(gdk::ModifierType::SHIFT_MASK) {
                decision.ignore();
                let _ = events.send_event(UserEvent::PeekAt(id, url.into()));
                return true;
            }
            if is_link && (has_ctrl || action.mouse_button() == MIDDLE_BUTTON) {
                // WebKit tells no keys and buttons of clicks that a page only pretends.
                decision.ignore();
                let _ = events.send_event(UserEvent::OpenFrom(id, url.into()));
                return true;
            }
            // Also called for the page itself, which starts over with its own script.
            add_scripts(&frame_content, &frame_blocker, &page, &url);
            if is_link && frame_blocker.leaves_pinned(id, &url) {
                let events = events.clone();
                peek_unless_in_frame(webview, decision, move || {
                    let _ = events.send_event(UserEvent::PeekAt(id, url.into()));
                });
                return true;
            }

            // WebKitGTK does not tell whether this is for the page or for a frame. It gives the tab the
            // address beforehand if Alp asked for it.
            let method = request.http_method();
            let verdict = judge_page(&frame_blocker, &url, method.as_deref().unwrap_or("GET"));
            // WebKit hides elements by the rules it has when it asks for the page, before `Started`.
            if page == url && verdict == Verdict::Show && !frame_content.scripts.borrow().is_for(id, &url) {
                set_filter(id, &frame_content, &frame_blocker, &url);
            }
            let is_get = method.is_none_or(|method| method == "GET");
            return match verdict {
                Verdict::Block if page == url => {
                    let history = webview.back_forward_list();
                    let history = history.filter(|_| action.navigation_type() == NavigationType::BackForward);
                    let next = history.and_then(|history| {
                        let is_shown = |index| Some(history.nth_item(index)? == *on_screen.borrow().as_ref()?);
                        history.nth_item(direction(is_shown)?)
                    });
                    let Some(next) = next else { return block(&url) };
                    decision.ignore();
                    webview.go_to_back_forward_list_item(&next);
                    true
                }
                Verdict::Clean(clean) if page == url && is_get => {
                    decision.ignore();
                    if is_opening.get() {
                        let script = open_from_page(&clean);
                        let cancellable = gio::Cancellable::NONE;
                        webview.evaluate_javascript(&script, Some(WORLD), None, cancellable, |_| {});
                    } else {
                        webview.load_uri(&clean);
                    }
                    true
                }
                Verdict::Clean(clean)
                    if is_get && action.navigation_type() == NavigationType::LinkClicked =>
                {
                    follow_clean_link(webview, decision, &url, &clean);
                    true
                }
                _ => false,
            };
        }
        if kind != PolicyDecisionType::Response {
            return false;
        }
        let Some(response) = decision.downcast_ref::<ResponsePolicyDecision>() else {
            return false;
        };
        // WebKitGTK ignores files it cannot show unless told to download them.
        let download = !response.is_mime_type_supported()
            || response.response().is_some_and(|response| is_attachment(&response));
        // Only now is it certain which page follows a link.
        if response.is_main_frame_main_resource()
            && let Some(request) = response.request()
            && let Some(url) = request.uri()
        {
            let method = request.http_method();
            let method = method.as_deref().unwrap_or("GET");
            if !download {
                sent_form.set(method != "GET");
            }
            let is_notice = notice.borrow().as_deref() == Some(&*url);
            if !is_notice && judge_page(&frame_blocker, &url, method) == Verdict::Block {
                return block(&url);
            }
            if !download && !frame_content.scripts.borrow().is_for(id, &url) {
                set_filter(id, &frame_content, &frame_blocker, &url);
            }
        }
        if download {
            decision.download();
        }
        download
    });
    // WebKitGTK denies every request unless told otherwise.
    webview.connect_permission_request(move |webview, request| {
        ask_permission(webview, request, host.borrow().as_deref())
    });
    Ok(Hooks { id, content, blocker: hooks_blocker, from_form })
}

/// Makes a small PNG file of an icon.
fn to_png(icon: gtk::cairo::Surface) -> Option<Vec<u8>> {
    let icon = gtk::cairo::ImageSurface::try_from(icon).ok()?;
    let (width, height) = (icon.width(), icon.height());
    let mut picture = gdk::pixbuf_get_from_surface(&icon, 0, 0, width, height)?;
    let longest = width.max(height);
    if longest > SITE_ICON_SIZE {
        let fit = |side: i32| (i64::from(side) * i64::from(SITE_ICON_SIZE) / i64::from(longest)).max(1) as i32;
        picture = picture.scale_simple(fit(width), fit(height), InterpType::Bilinear)?;
    }
    picture.save_to_bufferv("png", &[]).ok()
}

/// Whether the page is broken, rather than something that WebKitGTK does not show as a page.
fn is_failure(error: &glib::Error) -> bool {
    error.kind::<PolicyError>().is_none() && error.kind::<PluginError>().is_none()
}

/// Keeps the address, so that reloading tries it again.
fn show_page_error(webview: &webkit2gtk::WebView, url: &str, reason: &str) {
    let page = url::Url::parse(url).ok();
    let host = page.as_ref().and_then(|page| page.host_str()).unwrap_or(url);
    webview.load_alternate_html(&error_page(host, reason), url, Some(url));
}

/// Leaves links in a frame to that frame, and calls `peek` instead of following others. WebKitGTK does not tell
/// where a link is.
fn peek_unless_in_frame(webview: &webkit2gtk::WebView, decision: &PolicyDecision, peek: impl FnOnce() + 'static) {
    // A click gives the link the focus. For the page, its frame has that then.
    let script = "{
        let focused = document.activeElement;
        while (focused?.shadowRoot?.activeElement) focused = focused.shadowRoot.activeElement;
        if (focused instanceof HTMLIFrameElement || focused instanceof HTMLFrameElement) throw 0;
    }";
    let decision = decision.clone();
    webview.evaluate_javascript(script, Some(WORLD), None, gio::Cancellable::NONE, move |on_page| {
        if on_page.is_ok() {
            decision.ignore();
            peek();
        } else {
            decision.use_();
        }
    });
}

/// Follows a link without the parameters that only serve tracking. If the link may be in a frame, it stays as
/// it is, as this would open it in place of the whole page.
fn follow_clean_link(webview: &webkit2gtk::WebView, decision: &PolicyDecision, url: &str, clean: &str) {
    // A click gives the link the focus.
    let script = format!(
        "(() => {{
          const link = document.activeElement;
          if (!(link instanceof HTMLAnchorElement) || link.href !== {} || link.referrerPolicy
            || !['', '_self'].includes(link.target) || link.relList.contains('noreferrer')) throw 0;
          {};
        }})()",
        engine::quote(url),
        open_from_page(clean),
    );
    let decision = decision.clone();
    webview.evaluate_javascript(&script, Some(WORLD), None, gio::Cancellable::NONE, move |followed| {
        if followed.is_ok() { decision.ignore() } else { decision.use_() }
    });
}

/// Runs a script of Alp in the page, which can neither see nor change what it does. `done` gets the result as JSON,
/// or nothing useful if there is none. For WebKit, the user has always clicked before.
pub fn run_script(
    tab: &WebView,
    script: &str,
    _as_click: bool,
    done: impl Fn(String) + 'static,
) -> wry::Result<()> {
    thread_local! {
        /// WebKit forgets a world, and what scripts have left there, once nothing needs it.
        static KEEPER: UserContentManager = {
            let (frames, time) = (UserContentInjectedFrames::TopFrame, UserScriptInjectionTime::Start);
            let keeper = UserContentManager::new();
            keeper.add_script(&UserScript::for_world("", frames, time, WORLD, &[], &[]));
            keeper
        };
    }
    KEEPER.with(|_| {});
    let script = format!("JSON.stringify({script})");
    tab.webview().evaluate_javascript(&script, Some(WORLD), None, gio::Cancellable::NONE, move |result| {
        done(result.map(|json| json.to_string()).unwrap_or_default());
    });
    Ok(())
}

/// WebKitGTK does not tell how much it blocks.
pub fn blocked_requests(_hooks: &Hooks) -> Option<u32> {
    None
}

/// The answer arrives as `UserEvent::Found`.
pub fn find(tab: &WebView, _id: TabId, _proxy: &EventLoopProxy<UserEvent>, query: &FindQuery) {
    let Some(finder) = tab.webview().find_controller() else { return };
    if query.text.is_empty() {
        finder.search_finish();
    } else if query.again && finder.search_text().is_some_and(|text| text == query.text) {
        if query.backwards { finder.search_previous() } else { finder.search_next() }
    } else {
        let mut options = FindOptions::CASE_INSENSITIVE | FindOptions::WRAP_AROUND;
        options.set(FindOptions::BACKWARDS, query.backwards);
        finder.search(&query.text, options.bits(), MAX_MATCHES);
    }
}

pub fn stop_find(tab: &WebView) {
    if let Some(finder) = tab.webview().find_controller() {
        finder.search_finish();
    }
}

fn is_attachment(response: &webkit2gtk::URIResponse) -> bool {
    response
        .http_headers()
        .and_then(|headers| headers.one("Content-Disposition"))
        .is_some_and(|value| value.trim_start().to_ascii_lowercase().starts_with("attachment"))
}

/// Names the site in the tab, also when a frame asks: frames of other sites only get to ask if that site
/// lets them.
fn ask_permission(
    webview: &webkit2gtk::WebView,
    request: &PermissionRequest,
    host: Option<&str>,
) -> bool {
    let wanted = if let Some(media) = request.downcast_ref::<UserMediaPermissionRequest>() {
        match (media.is_for_audio_device(), media.is_for_video_device()) {
            (true, true) => "use your camera and microphone",
            (true, false) => "use your microphone",
            (false, true) => "use your camera",
            (false, false) => "see your screen",
        }
    } else if request.is::<GeolocationPermissionRequest>() {
        "know your location"
    } else if request.is::<NotificationPermissionRequest>() {
        "show notifications"
    } else {
        return false;
    };

    let site = host.unwrap_or("This page");
    let parent = webview.toplevel().and_then(|window| window.downcast::<gtk::Window>().ok());
    let dialog = gtk::MessageDialog::new(
        parent.as_ref(),
        gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
        gtk::MessageType::Question,
        gtk::ButtonsType::None,
        &format!("{site} wants to {wanted}."),
    );
    dialog.add_button("Block", gtk::ResponseType::Reject);
    dialog.add_button("Allow", gtk::ResponseType::Accept);
    dialog.set_default_response(gtk::ResponseType::Reject);
    let request = request.clone();
    dialog.connect_response(move |dialog, response| {
        if response == gtk::ResponseType::Accept {
            request.allow();
        } else {
            request.deny();
        }
        // `close` would answer once more.
        unsafe { dialog.destroy() };
    });
    dialog.show();
    true
}

pub fn is_loading(tab: &WebView) -> bool {
    tab.webview().is_loading()
}

/// The history of a tab, with where the user has scrolled to on each page.
pub type PageState = WebViewSessionState;

pub fn page_state(tab: &WebView) -> Option<PageState> {
    tab.webview().session_state()
}

/// Loads the page that a tab has shown, with its history. Returns whether there is one.
pub fn restore_page(tab: &WebView, state: &PageState) -> bool {
    let webview = tab.webview();
    webview.restore_session_state(state);
    let Some(page) = webview.back_forward_list().and_then(|history| history.current_item()) else { return false };
    webview.go_to_back_forward_list_item(&page);
    true
}

/// Whether the page uses the camera or the microphone, also if that is muted.
pub fn is_capturing(tab: &WebView) -> bool {
    let webview = tab.webview();
    [webview.camera_capture_state(), webview.microphone_capture_state()].iter().any(|state| *state != MediaCaptureState::None)
}

/// Whether the page is the answer to what a form has sent.
pub fn is_from_form(hooks: &Hooks) -> bool {
    hooks.from_form.get()
}

pub fn reload_without_cache(tab: &WebView, _hooks: &Hooks, _page: &str) -> wry::Result<()> {
    tab.webview().reload_bypass_cache();
    Ok(())
}

pub fn set_muted(tab: &WebView, muted: bool) -> wry::Result<()> {
    tab.webview().set_is_muted(muted);
    Ok(())
}

/// The color that the page names for the toolbar.
fn theme_color(webview: &webkit2gtk::WebView) -> Option<Color> {
    let color: gdk::RGBA = webview.property::<Option<gdk::RGBA>>(THEME_COLOR)?;
    Color::of_parts([color.red(), color.green(), color.blue(), color.alpha()])
}

/// Tells that color as `UserEvent::ThemeColor`.
pub fn ask_for_color(tab: &WebView, id: TabId, proxy: &EventLoopProxy<UserEvent>) -> wry::Result<()> {
    let webview = tab.webview();
    if !webview.has_property(THEME_COLOR) {
        return ask_page_for_color(tab, id, proxy);
    }
    let _ = proxy.send_event(UserEvent::ThemeColor(id, theme_color(&webview)));
    Ok(())
}

/// Whether the page uses the camera and microphone.
pub fn recording(tab: &WebView) -> Recording {
    let webview = tab.webview();
    let read = |state| match state {
        MediaCaptureState::Active => Use::On,
        MediaCaptureState::Muted => Use::Paused,
        _ => Use::Off,
    };
    Recording { camera: read(webview.camera_capture_state()), microphone: read(webview.microphone_capture_state()) }
}

/// Pauses what the page uses of these, or lets it go on.
pub fn pause_recording(tab: &WebView, used: Recording, pause: bool) {
    let webview = tab.webview();
    let state = if pause { MediaCaptureState::Muted } else { MediaCaptureState::Active };
    if used.camera != Use::Off {
        webview.set_camera_capture_state(state);
    }
    if used.microphone != Use::Off {
        webview.set_microphone_capture_state(state);
    }
}

pub fn stop(tab: &WebView) -> wry::Result<()> {
    tab.webview().stop_loading();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_shortcuts_on_other_keyboards() {
        let char = |char| Some(Key::Char(char));
        let (latin, other) = (|_| true, |_| false);
        // French: a digit needs Shift.
        assert_eq!(key_at(char('&'), 10, latin), char('1'));
        assert_eq!(key_at(char('à'), 19, latin), char('0'));
        // Russian, Greek and Hebrew.
        assert_eq!(key_at(char('е'), 28, other), char('t'));
        assert_eq!(key_at(char(';'), 24, other), char('q'));
        assert_eq!(key_at(char('\''), 25, other), char('w'));
        // Bépo has its W somewhere else.
        assert_eq!(key_at(char('é'), 25, latin), None);
    }

    #[test]
    fn letters_and_digits_count_as_what_they_type() {
        let none = |_| false;
        // German: Z is where a US keyboard has Y.
        assert_eq!(key_at(Some(Key::Char('z')), 29, none), None);
        assert_eq!(key_at(Some(Key::Char('1')), 10, none), None);
        assert_eq!(key_at(Some(Key::Char('ü')), 34, none), None);
        // French: a comma where a US keyboard has M.
        assert_eq!(key_at(Some(Key::Char(',')), 58, none), None);
        assert_eq!(key_at(Some(Key::Left), 43, none), None);
    }
}
