// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Opening tabs and going from one to another.

use std::time::{Duration, Instant};

use crate::{
    App, address, platform,
    session::{SavedTab, Space, SpaceId},
    start::START,
    tab::{Page, Tab, TabId, is_lasting},
    unix_time,
};

/// How long the user can take to go on through the recent tabs.
const CYCLE_REST: Duration = Duration::from_millis(1500);

/// What a tab becomes with other logins.
pub struct OtherLogins {
    id: TabId,
    /// The address to load, unless that is the start page.
    url: Option<String>,
    logins: Option<SpaceId>,
    /// `None` for a tab that is not on screen, which loads its page when it is selected.
    page: Option<Page>,
}

impl App {
    pub fn position(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    /// Opens a tab and switches to it.
    pub fn open_tab(&mut self, url: Option<&str>) -> wry::Result<()> {
        let tab = self.factory.build(url, None, self.logins_of(self.space))?;
        self.add(tab)
    }

    /// None is the default profile shared by spaces without an explicit choice.
    pub fn logins_of(&self, space: SpaceId) -> Option<SpaceId> {
        if !self.has_own_logins {
            return None;
        }
        self.spaces.iter().find(|other| other.id == space).and_then(Space::profile)
    }

    /// Loads the page of a tab again if its space has other logins.
    pub fn use_logins_of_space(&mut self, index: usize) -> wry::Result<()> {
        match self.prepare_logins(index)? {
            Some(new) => self.change_logins(index, new),
            None => Ok(()),
        }
    }

    /// Makes the new page if the space of a tab has other logins. The tab stays as it is.
    pub fn prepare_logins(&self, index: usize) -> wry::Result<Option<OtherLogins>> {
        let tab = &self.tabs[index];
        let logins = self.logins_of(tab.space);
        if tab.page.is_none() || tab.logins == logins {
            return Ok(None);
        }
        let url = match tab.save() {
            Some(SavedTab { url, .. }) => url,
            // The user only has a look at it.
            None if is_lasting(tab.address()) => address::without_password(tab.address()).into(),
            None => String::new(),
        };
        let url = Some(url).filter(|url| !url.is_empty());
        // What the old page still reports, such as that it is gone, is not about the new one.
        let id = self.factory.new_id();
        let page = if self.on_screen().contains(&index) {
            Some(self.factory.build_page(id, Some(url.as_deref().unwrap_or(START)), None, logins)?)
        } else {
            None
        };
        Ok(Some(OtherLogins { id, url, logins, page }))
    }

    pub fn change_logins(&mut self, index: usize, new: OtherLogins) -> wry::Result<()> {
        let OtherLogins { id, url, logins, page } = new;
        self.forget_media(self.tabs[index].id);
        let tab = &mut self.tabs[index];
        tab.url = if url.is_none() { START.to_owned() } else { String::new() };
        tab.pending = url;
        tab.loading = false;
        tab.playing = false;
        #[cfg(not(windows))]
        {
            tab.look.recording = Default::default();
        }
        tab.failed = None;
        tab.sleeping = false;
        // It stays until the new one is on screen.
        #[cfg_attr(not(windows), expect(unused_variables))]
        let old = tab.page.take();
        self.rename_tab(index, id);
        if let Some(page) = page {
            self.put_page(index, page, logins);
            self.layout()?;
            self.show_pages()?;
            if index == self.active && !self.shell_focused.get() {
                self.focus_page()?;
            }
        }
        #[cfg(windows)]
        if let Some(old) = old
            && platform::keep_for_downloads(&old.webview, &old.hooks, &self.factory.proxy)
        {
            self.closed_pages.push(old);
        }
        Ok(())
    }

    /// Gives a tab another ID.
    pub fn rename_tab(&mut self, index: usize, id: TabId) {
        let old = std::mem::replace(&mut self.tabs[index].id, id);
        let splits = self.splits.iter_mut().flat_map(|split| &mut split.tabs);
        let behind = self.tabs.iter_mut().filter_map(|tab| tab.peek_of.as_mut());
        let known = splits.chain(self.last_tabs.values_mut()).chain(behind).chain(&mut self.recent);
        known.filter(|tab| **tab == old).for_each(|tab| *tab = id);
        self.steps.rename_tab(old, id);
        self.selection.rename(old, id);
        self.cards.rename_tab(old, id);
        self.moving.iter_mut().filter(|moving| moving.tab == old).for_each(|moving| moving.tab = id);
        self.closed_now.iter_mut().for_each(|tab| tab.rename_in_split(old, id));
    }

    /// Opens addresses that come from other programs, and shows the window. Returns whether all of them are open.
    pub fn open_from_others(&mut self, addresses: &[String]) -> wry::Result<bool> {
        let engine = self.settings.get().search;
        let urls: Vec<String> = addresses.iter().filter_map(|address| address::resolve(address, engine)).collect();
        if urls.is_empty() {
            return Ok(true);
        }
        self.factory.window.set_minimized(false);
        self.factory.window.set_focus();
        // On macOS, a link that starts Alp arrives after the start page, which may not have loaded yet.
        let first = &self.tabs[0];
        let is_loading = first.url.is_empty() && first.pending.is_none();
        let is_unused = self.tabs.len() == 1 && (is_loading || self.is_new_tab()?);
        let mut are_open = true;
        for url in &urls {
            self.enter_space_for(url);
            if let Err(error) = self.open_tab(Some(url)) {
                eprintln!("alp: cannot open {url}: {error}");
                are_open = false;
            }
        }
        if is_unused && self.tabs.len() > 1 {
            self.close(0)?;
        }
        Ok(are_open)
    }

    /// Shows the space that the rules of the user name for an address, before a tab for it opens.
    pub fn enter_space_for(&mut self, url: &str) {
        if let Some(space) = self.routes.space_for(url).filter(|_| self.has_spaces()) {
            self.enter_space(space);
        }
    }

    /// Shows a space without going to one of its tabs, as a new one follows.
    pub fn enter_space(&mut self, space: SpaceId) {
        if self.spaces.iter().any(|other| other.id == space) {
            self.space = space;
        }
    }

    /// Whether the active tab shows the start page and nothing else before, and is not pinned.
    pub fn is_new_tab(&self) -> wry::Result<bool> {
        let tab = &self.tabs[self.active];
        let page = tab.webview();
        let is_start = tab.url == START && tab.pending.is_none() && !tab.pinned;
        Ok(is_start && !page.can_go_back()? && !page.can_go_forward()?)
    }

    /// Adds a tab to the space on screen and switches to it.
    pub fn add(&mut self, mut tab: Tab) -> wry::Result<()> {
        tab.space = self.space;
        if self.logins_of(self.space) != tab.logins {
            // It comes from a favorite of another space, and has the logins of that one.
            let has_same = |space: &&Space| self.logins_of(space.id) == tab.logins;
            tab.space = self.spaces.iter().find(has_same).map_or(self.space, |space| space.id);
        }
        self.tabs.push(tab);
        self.select(self.tabs.len() - 1)
    }

    /// Loads the page of a restored tab, unless that has happened. A page that sleeps goes on.
    pub fn wake(&mut self, index: usize) -> wry::Result<()> {
        #[cfg(windows)]
        if let Some(page) = &self.tabs[index].page {
            platform::resume(&page.webview);
        }
        let tab = &self.tabs[index];
        if tab.page.is_none() {
            let logins = self.logins_of(tab.space);
            #[cfg(not(windows))]
            if let Some((url, state)) = &tab.kept
                // The user may want another page now.
                && tab.pending.as_ref() == Some(url)
                // The pages before and after it belong to the logins that the tab had.
                && tab.logins == logins
            {
                let page = self.factory.build_page(tab.id, None, None, logins)?;
                platform::apply_filter(&page.webview, &page.hooks, &self.factory.blocker, url);
                if !platform::restore_page(&page.webview, state) {
                    self.factory.load(tab.id, &page.webview, url)?;
                }
                self.put_page(index, page, logins);
                return Ok(());
            }
            let page = self.factory.build_page(tab.id, Some(tab.address()), None, logins)?;
            self.put_page(index, page, logins);
        }
        self.tabs[index].sleeping = false;
        Ok(())
    }

    fn put_page(&mut self, index: usize, page: Page, logins: Option<SpaceId>) {
        let tab = &mut self.tabs[index];
        if tab.muted && platform::set_muted(&page.webview, true).is_err() {
            tab.muted = false;
        }
        tab.page = Some(page);
        if tab.logins != logins {
            tab.visited.clear();
            tab.visited_at = 0;
            tab.logins = logins;
        }
        tab.loading = true;
        tab.sleeping = false;
        #[cfg(not(windows))]
        {
            tab.kept = None;
        }
    }

    /// Notes that the user goes on in this tab.
    pub fn go_to(&mut self, index: usize) {
        self.active = index;
        self.cycle = None;
        self.tabs[index].used = unix_time();
        let Tab { id, peek_of, .. } = self.tabs[index];
        if !self.selection.contains(id) {
            self.selection.end();
        }
        if peek_of.is_none() {
            self.last_tabs.insert(self.space, id);
            self.recent.retain(|tab| *tab != id);
            self.recent.insert(0, id);
        }
    }

    pub fn select(&mut self, index: usize) -> wry::Result<()> {
        if index >= self.tabs.len() {
            return Ok(());
        }
        let before = if self.active < self.tabs.len() { self.on_screen() } else { Vec::new() };
        for index in &before {
            self.tabs[*index].used = unix_time();
        }
        let before: Vec<TabId> = before.into_iter().map(|index| self.tabs[index].id).collect();
        self.wake(index)?;
        let Tab { id, space, favorite, peek_of, .. } = self.tabs[index];
        // A page that the user only has a look at does not lead to its space.
        if !favorite && peek_of.is_none() {
            self.space = space;
        }
        self.go_to(index);
        self.close_player(id);
        // Before the page is out of sight.
        self.move_videos(&before)?;
        self.panel = None;
        self.close_command_bar()?;
        self.show_shell()?;
        for index in self.on_screen() {
            self.wake(index)?;
        }
        self.apply_fullscreen()?;
        self.show_pages()?;
        self.focus_page()?;
        // The user has gone on, or back.
        let is_left = |tab: &&Tab| tab.peek_of.is_some() && tab.id != id;
        let left: Vec<TabId> = self.tabs.iter().filter(is_left).map(|tab| tab.id).collect();
        for id in left {
            if let Some(index) = self.position(id) {
                self.close(index)?;
            }
        }
        self.ask_for_color(self.active)?;
        self.render()
    }

    /// Goes to the tab that was active before this one. If the user goes on right away, that continues with the ones
    /// before, rather than between the same two.
    pub fn select_recent(&mut self, backwards: bool) -> wry::Result<()> {
        let (tabs, place) = match self.cycle.take() {
            Some((tabs, place, since)) if since.elapsed() < CYCLE_REST => (tabs, place),
            _ => {
                let shown: Vec<TabId> = self.shown_tabs().into_iter().map(|index| self.tabs[index].id).collect();
                let recent = self.recent.iter().copied().filter(|id| shown.contains(id));
                let mut tabs: Vec<TabId> = recent.collect();
                // Those that nobody has looked at since the start come last.
                tabs.extend(shown.iter().filter(|id| !self.recent.contains(id)));
                let active = self.split_base();
                let place = tabs.iter().position(|id| *id == active).unwrap_or_default();
                (tabs, place)
            }
        };
        // Some may be gone since, which moves the others.
        let current = tabs.get(place).copied();
        let tabs: Vec<TabId> = tabs.into_iter().filter(|id| self.position(*id).is_some()).collect();
        if tabs.is_empty() {
            return Ok(());
        }
        let place_of = |wanted: Option<TabId>| tabs.iter().position(|id| Some(*id) == wanted);
        let place = place_of(current).or_else(|| place_of(Some(self.split_base()))).unwrap_or_default();
        let place = (if backwards { place + tabs.len() - 1 } else { place + 1 }) % tabs.len();
        let id = tabs[place];
        if let Some(index) = self.position(id) {
            self.select(index)?;
        }
        // The ones on the way do not count as used. Those of other spaces keep their order behind them.
        self.recent.retain(|tab| !tabs.contains(tab));
        let rest = tabs.iter().copied().filter(|tab| *tab != id);
        self.recent.splice(0..0, std::iter::once(id).chain(rest));
        self.cycle = Some((tabs, place, Instant::now()));
        Ok(())
    }

    /// Goes on with the active tab after the sidebar has come or gone, which decides about its space and split.
    pub fn show_right_tabs(&mut self) -> wry::Result<()> {
        let Tab { favorite, space, .. } = self.tabs[self.behind_peek().unwrap_or(self.active)];
        if !favorite {
            self.space = space;
        }
        for index in self.on_screen() {
            self.wake(index)?;
        }
        self.show_pages()
    }

    /// Shows a page in front of the active tab, so that the user can have a look at it.
    pub fn peek(&mut self, mut tab: Tab) -> wry::Result<()> {
        let Tab { id, peek_of, .. } = self.tabs[self.active];
        tab.peek_of = Some(peek_of.unwrap_or(id));
        self.add(tab)
    }

    /// Shows the pages that belong on screen, and hides the others.
    pub fn show_pages(&self) -> wry::Result<()> {
        let on_screen = self.on_screen();
        // Show the new pages before hiding the old ones so the window never flashes empty.
        for index in &on_screen {
            if let Some(Page { webview, .. }) = &self.tabs[*index].page {
                webview.set_visible(self.panel.is_none())?;
            }
        }
        for (index, tab) in self.tabs.iter().enumerate() {
            if let Some(Page { webview, .. }) = &tab.page
                && !on_screen.contains(&index)
            {
                // WebView2 refuses this for a page that has just closed itself, whose tab is about to go.
                let _ = webview.set_visible(false);
                #[cfg(not(windows))]
                platform::stop_find(webview);
            }
        }
        Ok(())
    }

    pub fn mute_tabs(&mut self, is_wanted: impl Fn(TabId) -> bool, muted: bool) -> wry::Result<()> {
        for tab in self.tabs.iter_mut().filter(|tab| is_wanted(tab.id)) {
            let page = tab.page.as_ref().map(|page| platform::set_muted(&page.webview, muted));
            if page.is_none_or(|result| result.is_ok()) {
                // Pages that are not loaded yet get this when they are.
                tab.muted = muted;
            }
        }
        self.render()
    }
}
