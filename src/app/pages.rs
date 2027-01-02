// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What Alp keeps about pages: the history, bookmarks and which ads to block.

use std::borrow::Cow;

use crate::{
    App,
    bookmarks::{Bookmark, Bookmarks},
    history::History,
    platform, profile,
    settings::SearchEngine,
    start::{self, START},
    tab::{Page, Tab},
};

impl App {
    /// Adds the page on screen to the history of its logins, or corrects its title there. `loaded` tells whether the
    /// page has just been loaded.
    pub fn record_visit(&mut self, index: usize, loaded: bool) {
        let tab = &mut self.tabs[index];
        if self.private || tab.failed.as_ref() == Some(&tab.url) {
            return;
        }
        let Some(url) = tab.lasting_url().map(Cow::into_owned) else { return };
        let mut history = self.histories.of(tab.logins);
        // The user may have removed this visit from the history before loading the page again.
        let is_kept = || history.last_visit(&url).is_some_and(|time| time >= tab.visited_at);
        let saved = if tab.visited == url && (!loaded || is_kept()) {
            history.set_title(&url, &tab.title)
        } else {
            let saved = history.visit(&url, &tab.title);
            tab.visited_at = history.last_visit(&url).unwrap_or_default();
            tab.visited = url;
            saved
        };
        if let Err(error) = saved {
            eprintln!("alp: cannot save the history: {error}");
        }
    }

    /// Changes the history of the space on screen. Also brings the start pages up to date, which show the most used
    /// bookmarks.
    pub fn change_history(
        &mut self,
        change: impl FnOnce(&mut History) -> std::io::Result<()>,
    ) -> wry::Result<()> {
        // The start pages need the history again, so it must be free by then.
        let changed = change(&mut self.histories.of(self.logins_of(self.space)));
        match changed {
            Ok(()) => self.fill_start_pages(),
            Err(error) => {
                eprintln!("alp: cannot change the history: {error}");
                self.call_shell("refreshPanel", &())?;
                self.notify("Could not change the history")
            }
        }
    }

    pub fn show_titles(&mut self) -> wry::Result<()> {
        self.titles_due = None;
        // The page may have named another color together with its title.
        self.ask_for_color(self.active)?;
        for index in 0..self.tabs.len() {
            // Sites that change the page without loading a new one give it a new title. Those that only keep the
            // address up to date, such as maps, would flood the history.
            if std::mem::take(&mut self.tabs[index].title_changed) && !self.tabs[index].loading {
                self.record_visit(index, false);
            }
        }
        self.render()
    }

    /// Applies a changed setting of the ad blocker.
    pub fn change_blocking(&self, saved: std::io::Result<()>) -> wry::Result<()> {
        if let Err(error) = saved {
            eprintln!("alp: cannot save the settings of the ad blocker: {error}");
            self.call_shell("refreshPanel", &())?;
            return self.notify("Could not change the ad blocker");
        }
        self.apply_filter();
        self.render()
    }

    /// Brings the ad blocker of every tab up to date.
    pub fn apply_filter(&self) {
        for tab in &self.tabs {
            if let Some(Page { webview, hooks, .. }) = &tab.page {
                platform::apply_filter(webview, hooks, &self.factory.blocker, tab.address());
            }
        }
    }

    /// Also brings the start pages up to date.
    pub fn change_bookmarks(
        &mut self,
        change: impl FnOnce(&mut Bookmarks) -> std::io::Result<()>,
    ) -> wry::Result<()> {
        if let Err(error) = change(&mut self.bookmarks) {
            eprintln!("alp: cannot save the bookmarks: {error}");
            self.call_shell("refreshPanel", &())?;
            return self.notify("Could not save the bookmarks");
        }
        self.fill_start_pages()?;
        self.fill_bookmarks_bar()?;
        self.render()
    }

    /// Shows or hides the bookmarks bar, as the settings say.
    pub fn fill_bookmarks_bar(&self) -> wry::Result<()> {
        let shown = self.settings.get().bookmarks_bar.then(|| self.bookmarks.list());
        self.call_shell("showBookmarksBar", &shown)?;
        self.layout()
    }

    /// Also brings the start pages up to date.
    pub fn set_search_engine(&mut self, engine: SearchEngine) -> wry::Result<()> {
        self.change_settings(|settings| settings.search = engine)?;
        self.fill_start_pages()
    }

    pub fn import_bookmarks(&mut self, new: Vec<Bookmark>) -> wry::Result<()> {
        let mut imported = None;
        self.change_bookmarks(|bookmarks| {
            imported = Some(bookmarks.import(new)?);
            Ok(())
        })?;
        let Some((usable, added)) = imported else { return Ok(()) };
        self.call_shell("refreshPanel", &())?;
        self.notify(&match (usable, added) {
            (0, _) => "This file has no bookmarks that Alp can open".to_owned(),
            (_, 0) => "You already have these bookmarks".to_owned(),
            (_, 1) => "Added 1 bookmark".to_owned(),
            _ => format!("Added {added} bookmarks"),
        })
    }

    pub fn export_bookmarks(&mut self) -> wry::Result<()> {
        // Rather no file than one without the bookmarks from another window.
        let current = self.bookmarks.reload();
        let save = |folder: std::path::PathBuf| {
            std::fs::create_dir_all(&folder)?;
            let file = profile::write_new(&folder.join("Alp bookmarks.html"), self.bookmarks.to_html().as_bytes())?;
            Ok::<_, std::io::Error>(file.file_name().unwrap_or_default().to_string_lossy().into_owned())
        };
        let folder = platform::downloads_dir().ok_or_else(|| std::io::Error::other("there is no folder"));
        match current.and(folder).and_then(save) {
            Ok(name) => self.notify(&format!("Saved \"{name}\" in your downloads")),
            Err(error) => {
                eprintln!("alp: cannot export the bookmarks: {error}");
                self.notify("Could not save the bookmarks")
            }
        }
    }

    pub fn fill_start_pages(&self) -> wry::Result<()> {
        self.tabs.iter().try_for_each(|tab| self.fill_start_page(tab))
    }

    /// Lists the most used bookmarks and sets the search engine if the tab shows the start page.
    pub fn fill_start_page(&self, tab: &Tab) -> wry::Result<()> {
        match &tab.page {
            Some(Page { webview, .. }) if tab.url == START => {
                let engine = self.settings.get().search;
                let history = self.histories.of(tab.logins);
                webview.evaluate_script(&start::script(self.bookmarks.list(), &history, engine, self.private))
            }
            _ => Ok(()),
        }
    }
}
