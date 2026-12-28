// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What differs between Windows (WebView2), macOS (WKWebView) and Linux (WebKitGTK). Each system has
//! a module with the same items: `Host`, `attach_tab` and `show_error`.

#[cfg_attr(windows, path = "capture_windows.rs")]
#[cfg_attr(target_os = "macos", path = "capture_macos.rs")]
#[cfg_attr(target_os = "linux", path = "capture_linux.rs")]
mod capture;
#[cfg(windows)]
#[path = "extensions_windows.rs"]
mod extensions;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod requests;
#[cfg(not(windows))]
mod rules;
#[cfg(not(target_os = "macos"))]
mod shortcuts;
#[cfg_attr(windows, path = "update_windows.rs")]
#[cfg_attr(target_os = "macos", path = "update_macos.rs")]
#[cfg_attr(target_os = "linux", path = "update_linux.rs")]
mod update;
#[cfg(windows)]
mod windows;

pub use capture::capture;
pub use update::{can_update, finish_update, prepare_update, sha256_of_file};
#[cfg(target_os = "macos")]
pub use update::delete_left_update;
#[cfg(windows)]
pub use extensions::{Wanted, apply_extensions, sha256};
#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(windows)]
pub use requests::{
    Filter, PreparedList, apply_filter, blocked_requests, curl, engine, install_list, prepare_list,
    reload, reload_without_cache, run_script,
};
#[cfg(not(windows))]
pub use rules::{Filter, PreparedList, curl, engine, prepare_list};
#[cfg(windows)]
pub use windows::*;

#[cfg(not(target_os = "linux"))]
pub use bounds::layout;
#[cfg(windows)]
pub use ask_page_for_color as ask_for_color;

#[cfg(not(target_os = "macos"))]
use tao::event_loop::EventLoopProxy;

#[cfg(not(target_os = "macos"))]
use crate::{TabId, UserEvent, tint::Color};

/// Sends events from other threads.
pub struct Sender(pub tao::event_loop::EventLoopProxy<crate::UserEvent>);
// The channel itself can be used by several threads. Only some of the events cannot go to another one, and those
// threads neither make nor receive them.
unsafe impl Send for Sender {}

/// A part of the window, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Area {
    pub fn of_window(window: &tao::window::Window) -> Self {
        let size = window.inner_size().to_logical(window.scale_factor());
        Self { x: 0.0, y: 0.0, width: size.width, height: size.height }
    }
}

/// Where Alp keeps its own files, such as the open tabs.
#[cfg(not(target_os = "macos"))]
pub use data_dir as profile_dir;

/// What a tab shows in place of a page that failed. WebView2 has its own.
#[cfg(not(windows))]
fn error_page(host: &str, reason: &str) -> String {
    let escape = |text: &str| text.replace('&', "&amp;").replace('<', "&lt;");
    include_str!("error.html").replace("{host}", &escape(host)).replace("{reason}", &escape(reason))
}

/// Loads the page again. Its scripts are up to date already.
#[cfg(not(windows))]
pub fn reload(tab: &wry::WebView, _hooks: &Hooks, _page: &str) -> wry::Result<()> {
    tab.reload()
}

/// Deletes the cookies, other data and cache of all websites.
#[cfg(not(windows))]
pub fn clear_site_data(tab: &wry::WebView) -> wry::Result<()> {
    tab.clear_all_browsing_data()
}

/// Asks the page itself for the color that it names for the toolbar, which arrives as `UserEvent::ThemeColor`.
#[cfg(not(target_os = "macos"))]
pub fn ask_page_for_color(tab: &wry::WebView, id: TabId, proxy: &EventLoopProxy<UserEvent>) -> wry::Result<()> {
    let proxy = proxy.clone();
    run_script(tab, include_str!("color.js"), false, move |answer| {
        // The page may answer anything.
        let color = serde_json::from_str::<String>(&answer).ok();
        let _ = proxy.send_event(UserEvent::ThemeColor(id, color.as_deref().and_then(Color::read)));
    })
}

/// Places the webviews by coordinates. On Linux, GTK containers do this.
#[cfg(not(target_os = "linux"))]
mod bounds {
    use tao::{
        dpi::{PhysicalPosition, PhysicalSize},
        window::Window,
    };
    use wry::{Rect, WebView};

    use super::Area;
    use crate::SHELL_HEIGHT;

    /// Places the toolbar, unless it is hidden, and the pages on screen.
    pub fn layout(
        window: &Window,
        shell: &WebView,
        shell_area: Option<Area>,
        pages: &[(&WebView, Area)],
    ) -> wry::Result<()> {
        if let Some(area) = shell_area {
            shell.set_bounds(rect(window, area))?;
        }
        pages.iter().try_for_each(|(page, area)| page.set_bounds(rect(window, *area)))
    }

    /// Where the toolbar starts, until `layout` places it.
    pub fn shell_bounds(window: &Window) -> Rect {
        rect(window, Area { height: SHELL_HEIGHT, ..Area::of_window(window) })
    }

    /// Where a page starts, until `layout` places it.
    pub fn page_bounds(window: &Window) -> Rect {
        let Area { height, .. } = Area::of_window(window);
        let height = (height - SHELL_HEIGHT).max(0.0);
        rect(window, Area { y: SHELL_HEIGHT, height, ..Area::of_window(window) })
    }

    /// Rounds the edges rather than the sizes, so that neighbors leave no gap.
    fn rect(window: &Window, Area { x, y, width, height }: Area) -> Rect {
        let edge = |place: f64| (place * window.scale_factor()).round() as u32;
        let (left, top) = (edge(x), edge(y));
        Rect {
            position: PhysicalPosition::new(left, top).into(),
            size: PhysicalSize::new(edge(x + width) - left, edge(y + height) - top).into(),
        }
    }
}
