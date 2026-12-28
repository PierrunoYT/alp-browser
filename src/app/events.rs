// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What pages, downloads and the window report.

use std::time::{Duration, Instant};

use tao::event::{ElementState, MouseButton, WindowEvent};

#[cfg(not(windows))]
use crate::{blocker::site, start, tab::Page};
#[cfg(windows)]
use crate::tab::Tab;
use crate::{
    App, UserEvent,
    command::{Command, Panel},
    downloads::Ended,
    factory::COMMAND_BAR_PAGE,
    handover, platform,
    shell::SHELL_PAGE,
};

/// How long new titles wait, so that a page that changes its title all the time cannot keep Alp busy.
const TITLE_REST: Duration = Duration::from_millis(100);
const MAX_TITLE: usize = 300;
/// Alp gives up when the toolbar crashes this many times, each time soon after the last one.
const MAX_SHELL_CRASHES: u32 = 4;
const SHELL_CRASH_REST: Duration = Duration::from_secs(10);
/// How long the window has to rest before its size and place are saved.
const PLACEMENT_REST: Duration = Duration::from_secs(1);

impl App {
    /// Handles an event. Returns `false` when the browser should exit.
    pub fn handle(&mut self, event: UserEvent) -> wry::Result<bool> {
        match event {
            UserEvent::Command(command) => return self.run(command),
            UserEvent::Changed(id) => {
                if let Some(index) = self.position(id) {
                    let tab = &mut self.tabs[index];
                    tab.update_url();
                    // Until the first page is there, only this knows its address.
                    tab.pending.take_if(|_| !tab.url.is_empty());
                    #[cfg(windows)]
                    if self.tabs[index].loading {
                        self.apply_zoom(&self.tabs[index])?;
                    }
                    if index == self.active {
                        self.render()?;
                    }
                }
            }
            UserEvent::Title(id, title) => {
                if let Some(index) = self.position(id) {
                    let tab = &mut self.tabs[index];
                    tab.title = title.chars().take(MAX_TITLE).collect();
                    tab.title_changed = true;
                    self.titles_due.get_or_insert_with(|| Instant::now() + TITLE_REST);
                }
            }
            UserEvent::Icon(id, page, png) => self.icon_changed(id, &page, png),
            UserEvent::ThemeColor(id, color) => self.color_changed(id, color)?,
            UserEvent::Loading(id, loading) => {
                if let Some(index) = self.position(id) {
                    if loading {
                        // What it played goes with the page.
                        self.close_player(id);
                        self.forget_mail(Some(id))?;
                    }
                    let tab = &mut self.tabs[index];
                    tab.loading = loading;
                    if !loading {
                        tab.pending = None;
                        // The first page may have become a download, which leaves the tab empty.
                        #[cfg(windows)]
                        if tab.url.is_empty() {
                            tab.update_url();
                        }
                        #[cfg(not(windows))]
                        {
                            tab.update_url();
                            if let Some(Page { webview, hooks }) = &tab.page {
                                platform::restore_filter(webview, hooks, &self.factory.blocker, &tab.url);
                                #[cfg(target_os = "macos")]
                                platform::ask_for_icon(webview, id, &tab.url, &self.factory.proxy)?;
                            }
                        }
                        // WebView2 may have gone back to the size of the page before.
                        #[cfg(windows)]
                        {
                            self.apply_zoom(&self.tabs[index])?;
                            self.watch_use(index)?;
                        }
                        self.record_visit(index, true);
                        self.fill_start_page(&self.tabs[index])?;
                        #[cfg(target_os = "macos")]
                        self.keep_selection(index)?;
                        self.ask_for_color(index)?;
                    }
                    self.render()?;
                }
            }
            UserEvent::Playing(id, playing) => {
                if let Some(index) = self.position(id) {
                    self.tabs[index].playing = playing;
                    self.media_changed(id, playing);
                    self.render()?;
                }
            }
            #[cfg(not(windows))]
            UserEvent::RecordingChanged(id) => self.recording_changed(id)?,
            UserEvent::Captured(id, picture) => self.captured(id, picture)?,
            UserEvent::MediaControlled { id, action, answer } => self.media_controlled(id, action, answer)?,
            #[cfg(windows)]
            UserEvent::Zoomed(id) => {
                if let Some(index) = self.position(id)
                    && let Tab { url, loading, page: Some(page), .. } = &self.tabs[index]
                {
                    // A fast mouse wheel may have gone on since this event.
                    let zoom = platform::zoom(&page.webview)?;
                    let is = |other: f64| (other - zoom).abs() < 0.001;
                    // For the next page, WebView2 goes back to the size that Alp has set.
                    let is_reset = *loading && is(page.zoom.get());
                    if !is_reset && !is(self.zoom_levels.get(url)) {
                        let url = url.clone();
                        self.follow_zoom(id, &url, zoom)?;
                    }
                }
            }
            #[cfg(windows)]
            UserEvent::Notice(id, message) => {
                if self.tabs[self.active].id == id {
                    self.notify(message)?;
                }
            }
            UserEvent::Failed(id, url) => {
                if let Some(index) = self.position(id) {
                    self.tabs[index].failed = Some(url);
                }
            }
            #[cfg(not(windows))]
            UserEvent::AddressReported(id) => {
                if let Some(index) = self.position(id) {
                    let tab = &mut self.tabs[index];
                    tab.update_url();
                    let reported = tab.webview().url().ok();
                    if let Some(url) = &reported {
                        self.stop_moving_from(id, url);
                    }
                    let tab = &mut self.tabs[index];
                    // A new tab has no page yet that could pose as the next one.
                    if !tab.url.is_empty() {
                        tab.pending.take_if(|pending| Some(&*pending) != reported.as_ref());
                    }
                    // The user has gone on from the start page, which itself may still be loading.
                    if reported.is_some_and(|url| site(&url).is_some()) {
                        self.factory.drop_held(id);
                    }
                    self.render()?;
                }
            }
            #[cfg(not(windows))]
            UserEvent::Committed(id, url) => {
                if let Some(index) = self.position(id) {
                    self.forget_mail(Some(id))?;
                    self.watch_use(index)?;
                    let tab = &mut self.tabs[index];
                    tab.url = start::recognize(url);
                    tab.pending = None;
                    // The error itself arrives as a page at the address that failed.
                    tab.failed.take_if(|failed| *failed != tab.url);
                    self.apply_zoom(&self.tabs[index])?;
                    self.render()?;
                }
            }
            #[cfg(not(windows))]
            UserEvent::Found(id, matches, text) => {
                if self.tabs[self.active].id == id {
                    self.call_shell("showMatches", &(matches, text))?;
                }
            }
            #[cfg(not(windows))]
            UserEvent::FilterChanged { failed } => {
                self.apply_filter();
                self.load_held_pages()?;
                if failed {
                    self.notify("WebKit cannot use the new filter rules")?;
                }
            }
            UserEvent::SiteDataDeleted(Ok(())) => {
                self.forget_mail(None)?;
                self.notify("Deleted the cookies and data of this site. Reload to see it without them.")?;
            }
            UserEvent::SiteDataDeleted(Err(error)) => {
                eprintln!("alp: cannot delete the data of a site: {error}");
                self.notify("Could not delete the data of this site")?;
            }
            #[cfg(not(target_os = "linux"))]
            UserEvent::Blocked(id) => {
                if self.tabs[self.active].id == id {
                    self.render()?;
                }
            }
            UserEvent::PageRead { id, url, text, question } => self.page_read(id, url, text, question)?,
            UserEvent::QuoteRead { id, url, answer } => self.quote_read(id, &url, &answer)?,
            UserEvent::LinkRested { id, answer } => self.link_rested(id, &answer)?,
            UserEvent::Rested { id, answer } => self.rested(id, &answer)?,
            UserEvent::Unneeded(id) => self.archive_old_tab(id)?,
            #[cfg(windows)]
            UserEvent::Suspended(id) => self.suspended(id)?,
            #[cfg(windows)]
            UserEvent::ExtensionLoaded(profile, id, result) => self.extension_loaded(profile, &id, result)?,
            #[cfg(windows)]
            UserEvent::ExtensionsApplied(profile, result) => self.extensions_applied(profile, result)?,
            #[cfg(windows)]
            UserEvent::Navigating(id, url) => {
                if let Some(index) = self.position(id) {
                    // What it played goes with the page.
                    self.close_player(id);
                    self.forget_mail(Some(id))?;
                    self.stop_moving_from(id, &url);
                    let tab = &mut self.tabs[index];
                    tab.loading = true;
                    tab.failed = None;
                    tab.pending.take_if(|pending| *pending != url);
                    self.render()?;
                }
            }
            #[cfg(not(target_os = "macos"))]
            UserEvent::Fullscreen(id, fullscreen) => {
                // The click on its button may have been in another page than the active one.
                self.settle_focus()?;
                if self.tabs[self.active].id == id {
                    self.page_fullscreen = fullscreen;
                    self.show_beside()?;
                    self.note_fullscreen(fullscreen.then_some(id))?;
                    self.apply_fullscreen()?;
                }
            }
            #[cfg(not(target_os = "macos"))]
            UserEvent::PageFocused(id) => self.page_focused(id)?,
            #[cfg(target_os = "macos")]
            UserEvent::FocusMoved => {
                // One next to the active tab may have failed to load.
                let has_focus = |index: &usize| {
                    self.tabs[*index].page.as_ref().is_some_and(|page| platform::has_focus(&page.webview))
                };
                if let Some(index) = self.on_screen().into_iter().find(has_focus) {
                    self.page_focused(self.tabs[index].id)?;
                }
            }
            UserEvent::Closed(id) => {
                if let Some(index) = self.position(id) {
                    return self.close(index);
                }
            }
            UserEvent::Moved => return self.close_moved(),
            UserEvent::ShellCrashed => {
                let (count, last) = self.shell_crashes;
                let count = if last.elapsed() < SHELL_CRASH_REST { count + 1 } else { 1 };
                self.shell_crashes = (count, Instant::now());
                if count == MAX_SHELL_CRASHES {
                    platform::show_error("The toolbar keeps crashing, so Alp has to close.");
                    return Ok(false);
                }
                self.close_command_bar()?;
                // It cannot tell anymore how dragging a tab ends.
                self.steps.end_drag();
                self.hide_landing()?;
                self.hide_card()?;
                self.factory.shell_load.set(true);
                self.factory.shell.load_html(&SHELL_PAGE)?;
                self.suggestions_height = 0.0;
                self.hide_panel()?;
                self.layout()?;
            }
            UserEvent::FrontCrashed => {
                self.close_command_bar()?;
                self.hide_landing()?;
                self.hide_card()?;
                if let Some(bar) = self.factory.command_bar.get() {
                    self.factory.command_bar_load.set(true);
                    bar.load_html(COMMAND_BAR_PAGE)?;
                }
                self.focus_page()?;
            }
            #[cfg(windows)]
            UserEvent::EngineCrashed => {
                self.crashed = true;
                return Ok(false);
            }
            UserEvent::DownloadStarted { url, path, tab } => {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                self.downloads.start(url, path, self.origin_of(tab));
                self.refresh_downloads()?;
                self.notify(&format!("Downloading {name}"))?;
            }
            UserEvent::Downloaded { url, path, success } => {
                let ended = self.downloads.finish(&url, path.as_deref(), success);
                #[cfg(windows)]
                {
                    self.keep_requests.retain(|request| Some(&request.path) != path.as_ref());
                    self.closed_pages.retain(|page| {
                        let mut running = page.hooks.downloads.borrow_mut();
                        running.retain(|download| Some(&download.path) != path.as_ref());
                        !running.is_empty()
                    });
                    // Both the page and its file may tell.
                    if ended == Ended::Unknown {
                        return Ok(true);
                    }
                }
                self.refresh_downloads()?;
                let message = match ended {
                    Ended::Removed => return Ok(true),
                    _ if !success => "Download failed".to_owned(),
                    Ended::Named(path) => {
                        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                        self.name_download(path);
                        format!("Downloaded {name}")
                    }
                    Ended::Unknown => "Downloaded file".to_owned(),
                };
                self.notify(&message)?;
            }
            #[cfg(windows)]
            UserEvent::AskToKeep(request) => {
                if !self.downloads.list().any(|download| download.path == request.path) {
                    // The user has removed it from the list, so the file goes.
                    return Ok(true);
                }
                self.downloads.ask_about(&request.path);
                self.keep_requests.push(request);
                if self.panel == Some(Panel::Downloads) {
                    self.refresh_downloads()?;
                } else if !self.is_fullscreen() {
                    self.show_panel(Panel::Downloads)?;
                }
            }
            UserEvent::HandedOver => {
                if let Some(folder) = platform::profile_dir() {
                    for handed in handover::receive(&folder) {
                        let opened = self.open_from_others(&handed.addresses);
                        handed.answer(*opened.as_ref().unwrap_or(&false));
                        if let Err(error) = opened {
                            eprintln!("alp: cannot open what another window has sent: {error}");
                        }
                    }
                }
                #[cfg(windows)]
                self.open_left()?;
            }
            UserEvent::AnywherePressed => return self.run(Command::NewSmallWindow),
            UserEvent::AnywhereFree => self.take_anywhere()?,
            UserEvent::AnywhereChanged => {
                self.reload_settings()?;
                self.refresh_settings()?;
            }
            #[cfg(windows)]
            UserEvent::NewWindow(request) => {
                let opener = self.position(request.opener);
                if let Some(index) = opener.filter(|index| request.peek && *index != self.active)
                    && self.on_screen().contains(&index)
                {
                    // The user has clicked the other page of a split.
                    self.select(index)?;
                }
                // WebView2 refuses a popup with other logins than its opener, which may have closed itself since.
                let mut tab = self.factory.build(None, None, request.logins)?;
                (tab.opener, tab.needs_opener) = (Some(request.opener), true);
                let page = tab.page.as_ref().expect("a built tab has its page");
                let (peek, id, events) = (request.peek, tab.id, self.factory.proxy.clone());
                platform::open_popup(request, &page.webview, &page.hooks, move || {
                    let _ = events.send_event(UserEvent::Closed(id));
                })?;
                if peek { self.peek(tab)? } else { self.add(tab)? }
            }
            #[cfg(not(windows))]
            UserEvent::Opened { tab, peek: true } => self.peek(*tab)?,
            #[cfg(not(windows))]
            UserEvent::Opened { tab, peek: false } => self.add(*tab)?,
            #[cfg(not(windows))]
            UserEvent::OpenFrom(id, url) => {
                if let Some(index) = self.position(id)
                    && !self.factory.blocker.blocks_popup(&self.tabs[index].url, &url)
                {
                    let tab = self.factory.build(Some(&url), None, self.tabs[index].logins)?;
                    self.add(tab)?;
                }
            }
            UserEvent::Expired => return Ok(!self.expires()),
            UserEvent::UpdateReady => return self.close_for_update(),
            UserEvent::PeekAt(id, url) => {
                let Some(index) = self.position(id).filter(|index| self.on_screen().contains(index)) else {
                    return Ok(true);
                };
                if self.factory.blocker.blocks_popup(&self.tabs[index].url, &url) {
                    return Ok(true);
                }
                if index != self.active {
                    // The user has clicked the other page of a split.
                    self.select(index)?;
                }
                let tab = self.factory.build(Some(&url), None, self.tabs[self.active].logins)?;
                self.peek(tab)?;
            }
        }
        Ok(true)
    }

    pub fn refresh_downloads(&self) -> wry::Result<()> {
        if self.panel == Some(Panel::Downloads) { self.call_shell("refreshPanel", &()) } else { Ok(()) }
    }

    pub fn window_event(&mut self, event: WindowEvent) -> wry::Result<()> {
        if matches!(event, WindowEvent::Focused(_)) {
            self.used_at = Instant::now();
        }
        if matches!(event, WindowEvent::Focused(true)) {
            self.reload_settings()?;
        }
        if matches!(event, WindowEvent::Resized(_) | WindowEvent::Moved(_)) {
            let now = Instant::now();
            // The user may maximize the window before its place is saved.
            if let Some(place) = self.moves.add(now, self.place()) {
                self.placement.set_place(place);
            }
            self.placement_due = Some(now + PLACEMENT_REST);
        }
        if matches!(event, WindowEvent::Resized(_) | WindowEvent::Focused(false)) {
            self.hide_card()?;
        }
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let position = position.to_logical::<f64>(self.factory.window.scale_factor());
                self.mouse = (position.x, position.y);
                #[cfg(target_os = "linux")]
                if let Some(place) = self.factory.host.mouse() {
                    self.mouse = place;
                }
                self.mouse_moved()
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => {
                if state == ElementState::Pressed {
                    self.dragged_gap = self.gap_at_mouse();
                } else if self.dragged_gap.take().is_some() {
                    self.save_session(false);
                }
                Ok(())
            }
            WindowEvent::Resized(_) => {
                self.layout()?;
                // The window may have become too narrow for the sidebar.
                if self.settings.get().sidebar { self.render() } else { Ok(()) }
            }
            // macOS and GTK return the keyboard to the right webview themselves.
            #[cfg(windows)]
            WindowEvent::Focused(true) if self.shell_focused.get() || self.panel.is_some() => {
                let bar = self.factory.command_bar.get().filter(|_| self.command_bar.is_some());
                self.focus_webview(bar.unwrap_or(&self.factory.shell))
            }
            #[cfg(windows)]
            WindowEvent::Focused(true) => self.focus_page(),
            #[cfg(windows)]
            WindowEvent::Moved(_) => {
                let on_screen = self.on_screen();
                let pages = on_screen.iter().filter_map(|index| self.tabs[*index].page.as_ref());
                platform::window_moved(pages.map(|page| &page.webview).chain([&self.factory.shell]))
            }
            _ => Ok(()),
        }
    }

    #[cfg(target_os = "macos")]
    pub fn run_menu_commands(&mut self) -> wry::Result<bool> {
        for command in self.factory.host.menu_commands() {
            if !self.run(command)? {
                return Ok(false);
            }
            self.save_session(false);
        }
        Ok(true)
    }
}
