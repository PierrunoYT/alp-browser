// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The lists and settings that the toolbar shows in place of the page.

use serde::Serialize;

use crate::{
    App,
    archive::ArchivedTab,
    bookmarks::Bookmark,
    command::Panel,
    downloads, platform,
    profile::Search,
    settings::{SearchEngine, Settings},
    shell::{BlockerSettings, PanelItem, ShellSettings, ShellShortcut},
    shortcuts, version,
};

/// How many visited pages the history shows. Searching finds the others.
const MAX_SHOWN_PAGES: usize = 500;

/// A download as the list shows it.
struct ShownDownload {
    name: String,
    path: String,
    note: Option<&'static str>,
    first_name: Option<String>,
    waiting: bool,
}

impl App {
    pub fn show_panel(&mut self, panel: Panel) -> wry::Result<()> {
        self.close_command_bar()?;
        self.show_shell()?;
        #[cfg(not(windows))]
        platform::stop_find(self.tabs[self.active].webview());
        self.panel = Some(panel);
        // Also shows the toolbar again if the sidebar is hidden.
        self.apply_fullscreen()?;
        self.show_pages()?;
        self.shell_focused.set(true);
        self.focus_webview(&self.factory.shell)?;
        self.render()?;
        if panel == Panel::AdBlocking {
            self.show_blocker_settings()?;
        } else if panel == Panel::Settings {
            self.show_settings()?;
        } else if panel == Panel::Boost {
            self.show_boost()?;
        } else if panel == Panel::Ask {
            self.show_talk()?;
        } else if panel == Panel::Welcome {
            self.show_welcome()?;
        }
        self.fill_panel("")
    }

    pub fn show_settings(&mut self) -> wry::Result<()> {
        // The list of shortcuts starts anew, and does not wait for keys anymore.
        self.record_shortcut(false);
        let engines = SearchEngine::ALL.map(|engine| (engine, engine.name()));
        let Settings { search, check_version, restore_tabs, bookmarks_bar, sidebar, archive_after, .. } =
            self.settings.get();
        let settings = ShellSettings {
            version: version::CURRENT,
            check_version,
            restore_tabs,
            bookmarks_bar,
            sidebar,
            color_toolbar: self.settings.get().color_toolbar,
            archive_after,
            sleep_after: self.settings.get().sleep_after,
            sleep_reloads: cfg!(not(windows)),
            small_windows: self.settings.get().small_windows,
            small_windows_after: self.settings.get().small_windows_after,
            anywhere: self.shown_anywhere(),
            tab_previews: self.settings.get().tab_previews,
            peek_from_pinned: self.settings.get().peek_from_pinned,
            copy_without_trackers: self.settings.get().copy_without_trackers,
            recent_tabs: self.settings.get().recent_tabs,
            float_videos: cfg!(not(target_os = "linux")).then(|| self.settings.get().float_videos),
            developer_mode: self.settings.get().developer_mode,
            searches: self.searches.list().collect(),
            shortcuts: self.list_shortcuts(),
            routes: self
                .routes
                .list()
                .filter_map(|(site, id)| Some((site, &*self.spaces.iter().find(|space| space.id == id)?.name)))
                .collect(),
            search,
            engines,
        };
        self.call_shell("showSettings", &settings)?;
        #[cfg(windows)]
        self.show_extensions()?;
        self.show_browsers()?;
        self.show_devices()?;
        self.show_model()?;
        self.show_calendar_state()
    }

    /// Shows the settings as they are now, if they are on screen.
    pub fn refresh_settings(&mut self) -> wry::Result<()> {
        match self.panel {
            Some(Panel::Settings) => self.show_settings(),
            Some(Panel::Welcome) => self.show_welcome(),
            _ => Ok(()),
        }
    }

    /// Shows the look of the site in the active tab.
    pub fn show_boost(&self) -> wry::Result<()> {
        let page = self.tabs[self.active].lasting_url().filter(|url| url.starts_with("http"));
        self.call_shell("showBoost", &page.and_then(|page| self.factory.blocker.boosts.of(&page)))
    }

    pub fn show_blocker_settings(&self) -> wry::Result<()> {
        let blocker = &self.factory.blocker;
        let settings = BlockerSettings { rules: blocker.rules(), lists: blocker.added_lists() };
        self.call_shell("showBlockerSettings", &settings)
    }

    pub fn hide_panel(&mut self) -> wry::Result<()> {
        let Some(panel) = self.panel.take() else { return Ok(()) };
        if panel == Panel::Welcome {
            self.note_welcome(false);
        }
        self.record_shortcut(false);
        self.show_pages()?;
        self.apply_fullscreen()?;
        self.focus_page()?;
        self.render()
    }

    /// Lists what matches the query.
    pub fn fill_panel(&self, query: &str) -> wry::Result<()> {
        let search = Search::new(query);
        match self.panel {
            Some(Panel::Captures) => return self.call_shell("showItems", &self.list_captures(&search)),
            Some(Panel::AllTabs) => return self.call_shell("showItems", &self.list_all_tabs(&search)),
            Some(Panel::Notes) => return self.list_notes(&search),
            _ => {}
        }
        let allowed_sites;
        let archived;
        let downloads: Vec<ShownDownload>;
        let items: Vec<PanelItem> = match self.panel {
            Some(Panel::Bookmarks) => self
                .bookmarks
                .list()
                .iter()
                .filter(|bookmark| search.matches(&bookmark.title, &bookmark.url))
                .map(|Bookmark { title, url }| {
                    PanelItem { title, url, time: None, note: None, first_name: None, waiting: false }
                })
                .collect(),
            Some(Panel::History) => self
                .history
                .search(&search)
                .take(MAX_SHOWN_PAGES)
                .map(|page| {
                    let time = Some(page.time);
                    PanelItem { title: &page.title, url: &page.url, time, note: None, first_name: None, waiting: false }
                })
                .collect(),
            Some(Panel::Archive) => {
                archived = self.archive.tabs().unwrap_or_else(|error| {
                    eprintln!("alp: cannot read the archive: {error}");
                    Vec::new()
                });
                let tabs = archived.iter().rev().filter(|tab| search.matches(&tab.title, &tab.url));
                tabs.map(|ArchivedTab { url, title, time, .. }| {
                    PanelItem { title, url, time: Some(*time), note: None, first_name: None, waiting: false }
                })
                .collect()
            }
            Some(Panel::Downloads) => {
                downloads = self
                    .downloads
                    .list()
                    .map(|download| {
                        #[cfg(windows)]
                        let waiting = self.keep_requests.iter().any(|request| request.path == download.path);
                        #[cfg(not(windows))]
                        let waiting = false;
                        let note = match download.state {
                            _ if waiting => Some("This type of file can harm your computer. Keep it?"),
                            downloads::State::Running => Some("Downloading"),
                            downloads::State::Done => None,
                            downloads::State::Failed => Some("Failed"),
                            downloads::State::Unclear => Some("May have failed"),
                        };
                        let path = download.path.to_string_lossy().into_owned();
                        ShownDownload { name: download.name(), path, note, first_name: download.first_name(), waiting }
                    })
                    .collect();
                let items = downloads.iter().filter(|download| search.matches(&download.name, &download.path));
                items
                    .map(|ShownDownload { name, path, note, first_name, waiting }| PanelItem {
                        title: name,
                        url: path,
                        time: None,
                        note: *note,
                        first_name: first_name.as_deref(),
                        waiting: *waiting,
                    })
                    .collect()
            }
            Some(Panel::AdBlocking) => {
                allowed_sites = self.factory.blocker.allowed_sites();
                let sites = allowed_sites.iter().filter(|site| search.matches(site, ""));
                sites
                    .map(|site| {
                        PanelItem { title: site, url: site, time: None, note: None, first_name: None, waiting: false }
                    })
                    .collect()
            }
            Some(Panel::Boost | Panel::Ask | Panel::Settings | Panel::Captures | Panel::AllTabs | Panel::Notes)
            | Some(Panel::Welcome)
            | None => return Ok(()),
        };
        self.call_shell("showItems", &items)
    }

    /// Moves the tabs into the sidebar.
    pub fn show_sidebar(&mut self) -> wry::Result<()> {
        self.change_settings(|settings| settings.sidebar = true)?;
        self.sidebar_hidden = false;
        self.show_right_tabs()?;
        self.apply_fullscreen()
    }

    /// Shows the sidebar for something that is only there. Returns whether that is possible in this window.
    pub fn require_sidebar(&mut self) -> wry::Result<bool> {
        if self.small {
            self.notify("Do this in a large window")?;
            return Ok(false);
        }
        if self.is_another() {
            // Spaces and folders would go with this one.
            self.notify("Do this in the window that keeps your tabs")?;
            return Ok(false);
        }
        if self.private && !self.has_spaces() {
            // This would also change all other windows, and stay after this one is gone.
            self.notify("Turn on the sidebar first to add this")?;
        } else if !self.has_spaces() {
            self.show_sidebar()?;
        }
        Ok(self.has_spaces())
    }

    /// Shows the settings as they were if the change cannot be saved.
    pub fn change_settings(&mut self, change: impl FnOnce(&mut Settings)) -> wry::Result<()> {
        if let Err(error) = self.settings.change(change) {
            eprintln!("alp: cannot save the settings: {error}");
            self.show_settings()?;
            self.notify("Could not save the settings")?;
        }
        Ok(())
    }

    /// The shortcuts of all actions, as the settings show them.
    fn list_shortcuts(&self) -> Vec<ShellShortcut> {
        let shortcut = |shortcuts::Action { id, title, command }| {
            let own = self.shortcuts.of(id);
            let usual = || {
                let keys = platform::usual_keys(&command)?;
                // Another action may have it now.
                let is_free = shortcuts::resolve(keys, Some(command.clone())).as_ref() == Some(&command);
                is_free.then(|| keys.to_string())
            };
            let keys = own.map(str::to_owned).or_else(usual).unwrap_or_default();
            ShellShortcut { id, title, keys, own: own.is_some() }
        };
        shortcuts::actions().into_iter().map(shortcut).collect()
    }

    /// What these keys do in Alp.
    pub fn action_with(&self, keys: &str) -> Option<&'static str> {
        let shortcuts = self.list_shortcuts().into_iter();
        shortcuts.filter(|_| !keys.is_empty()).find(|shortcut| shortcut.keys == keys).map(|shortcut| shortcut.title)
    }

    /// Lets the keys for a new shortcut through, or stops that.
    pub fn record_shortcut(&mut self, records: bool) {
        if shortcuts::pause(records) {
            self.update_menu_bar();
            self.update_anywhere();
        }
    }

    /// The other systems ask for the shortcuts with each key.
    pub fn update_menu_bar(&self) {
        #[cfg(target_os = "macos")]
        if let Err(error) = self.factory.host.update_shortcuts() {
            eprintln!("alp: cannot change the menu bar: {error}");
        }
    }

    pub fn notify(&self, message: &str) -> wry::Result<()> {
        self.call_shell("notify", message)
    }

    /// Calls a function of the shell page, once that has loaded.
    pub fn call_shell(&self, function: &str, value: &(impl Serialize + ?Sized)) -> wry::Result<()> {
        let value = serde_json::to_string(value).expect("values for the shell are serializable");
        self.factory.shell.evaluate_script(&format!("window.{function}?.({value})"))
    }
}
