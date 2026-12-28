// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Keeping the tabs and the place of the window for the next start, and copying links to the tabs.

use std::borrow::Cow;

use crate::{
    App, UserEvent, handover, links,
    placement::{Moves, Place},
    platform,
    session::{SavedSplit, SavedTab, Session, SpaceId, place_near, saved_places},
    split::Split,
    tab::{Tab, TabId},
};
#[cfg(windows)]
use crate::{address, archive::ArchivedTab, reopen, unix_time};

impl App {
    /// Opens what other running copies of Alp hand over from now on.
    pub fn take_from_others(&mut self, profile: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
        let folder = handover::folder(profile);
        std::fs::create_dir_all(&folder)?;
        let proxy = &self.factory.proxy;
        let watch = platform::watch_folder(&folder, proxy, || UserEvent::HandedOver)?;
        // One may have waited since before.
        let _ = proxy.send_event(UserEvent::HandedOver);
        self._handover = Some(watch);
        Ok(())
    }

    /// Keeps the open tabs for the next start. Returns whether the file has them now.
    pub fn save_session(&mut self, closing: bool) -> bool {
        if self.session.is_none() {
            self.save_open_tabs();
            return false;
        }
        let tabs: Vec<Option<SavedTab>> = self.tabs.iter().map(Tab::save).collect();
        let places = saved_places(&tabs);
        let place = |id: TabId| places[self.position(id)?];
        let last = |(space, id): (&SpaceId, &TabId)| Some((*space, place(*id)?));
        let split = |Split { tabs, stacked, shares }: &Split| {
            let tabs = tabs.iter().zip(shares).filter_map(|(id, share)| Some((place(*id)?, *share)));
            let (tabs, shares) = tabs.unzip();
            SavedSplit { tabs, stacked: *stacked, shares }
        };
        let main = self.behind_peek().unwrap_or(self.active);
        let active = places.get(main).copied().flatten();
        let active = active.or_else(|| place_near(main, &self.shown_tabs(), &places));
        let tabs: Vec<SavedTab> = tabs.into_iter().flatten().collect();
        let session = Session {
            splits: self.splits.iter().map(split).collect(),
            active: active.unwrap_or(tabs.len()),
            tabs,
            next_space: self.next_space,
            deleted_spaces: self.deleted_spaces.clone(),
            last: self.last_tabs.iter().filter_map(last).collect(),
            spaces: self.spaces.clone(),
            space: self.space,
            folders: self.folders.clone(),
        };
        let Some(file) = &mut self.session else { return false };
        let saved = file.save(session, closing);
        if let Err(error) = &saved {
            eprintln!("alp: cannot save the open tabs: {error}");
        }
        saved.is_ok()
    }

    /// What the next start has to open besides the tabs in the file, which must not change anymore.
    #[cfg(windows)]
    pub fn tabs_to_reopen(&mut self) -> Vec<String> {
        // Another window may have changed this.
        self.settings.reload();
        let restores_all = self.settings.get().restore_tabs;
        // Saving may have failed, so only what the file really has comes back from there.
        let saved = self.session.iter().flat_map(|file| &file.saved().tabs);
        let restored = saved.filter(|tab| restores_all || tab.pinned);
        reopen::missing(restored, self.tabs.iter().filter_map(Tab::save), self.session.is_some())
    }

    /// The pages that crashed windows have left behind, with their spaces. Those of a space that is gone only get into
    /// the archive, as they would have the logins of another one here.
    #[cfg(windows)]
    pub fn pages_left(&self, left: &[reopen::Left]) -> std::io::Result<Vec<(Option<SpaceId>, String)>> {
        let engine = self.settings.get().search;
        let (mut pages, mut homeless) = (Vec::new(), Vec::new());
        for (space, url) in left.iter().flat_map(reopen::Left::tabs) {
            let Some(url) = address::resolve(url, engine) else { continue };
            match space {
                Some(space) if !self.spaces.iter().any(|other| other.id == space) => {
                    homeless.push(ArchivedTab { title: url.clone(), url, space, time: unix_time() });
                }
                _ => pages.push((space, url)),
            }
        }
        if !homeless.is_empty() {
            self.archive.add(homeless)?;
        }
        Ok(pages)
    }

    /// Opens what a window has left behind that crashed before this one took over its session.
    #[cfg(windows)]
    pub fn open_left(&mut self) -> wry::Result<()> {
        let Some(folder) = platform::profile_dir() else { return Ok(()) };
        let left = reopen::abandoned(&folder, self.session.is_some());
        if left.is_empty() {
            return Ok(());
        }
        self.factory.window.set_minimized(false);
        self.factory.window.set_focus();
        self.open_pages(&self.pages_left(&left)?)?;
        left.into_iter().for_each(reopen::Left::delete);
        Ok(())
    }

    /// Opens pages in their spaces, or in those that the rules of the user name.
    pub fn open_pages(&mut self, pages: &[(Option<SpaceId>, String)]) -> wry::Result<()> {
        for (space, url) in pages {
            match space {
                Some(space) => self.enter_space(*space),
                None => self.enter_space_for(url),
            }
            self.open_tab(Some(url))?;
        }
        Ok(())
    }

    /// Whether the window is minimized or in fullscreen, and will go back to what it was before.
    pub fn is_away(&self) -> bool {
        let window = &self.factory.window;
        window.is_minimized() || self.is_fullscreen() || window.fullscreen().is_some()
    }

    /// Where the window is, unless it only is there for now.
    pub fn place(&self) -> Option<Place> {
        let window = &self.factory.window;
        if self.is_away() || window.is_maximized() {
            return None;
        }
        let size = window.inner_size().to_logical(window.scale_factor());
        let position = window.outer_position().ok().map(|place| (place.x, place.y));
        Some(Place { position, size: (size.width, size.height) })
    }

    /// Keeps the size and place of the window for the next start.
    pub fn save_placement(&mut self) {
        self.placement_due = None;
        self.moves = Moves::default();
        if self.session.is_none() {
            return;
        }
        if !self.is_away() {
            self.placement.maximized = self.factory.window.is_maximized();
        }
        if let Some(place) = self.place() {
            self.placement.set_place(place);
        }
        if let Err(error) = self.placement_file.save(self.placement) {
            eprintln!("alp: cannot save the size of the window: {error}");
        }
    }

    /// Puts text into the clipboard, and tells the user what that was.
    pub fn copy(&self, text: &str, what: &str) -> wry::Result<()> {
        if let Err(error) = platform::copy_text(&self.factory.window, text) {
            eprintln!("alp: cannot copy: {error}");
            return self.notify("Could not copy");
        }
        self.notify(&format!("Copied {what}"))
    }

    /// Links to these tabs, in the order of the sidebar.
    pub fn links(&self, is_wanted: impl Fn(&Tab) -> bool) -> String {
        let mut tabs: Vec<&Tab> = self.tabs.iter().filter(|tab| is_wanted(tab)).collect();
        tabs.sort_by_key(|tab| self.group(tab));
        let saved = tabs.iter().filter_map(|tab| Some((tab.shown_name(), tab.save()?.url)));
        let saved: Vec<(&str, String)> = saved.filter(|(_, url)| !url.is_empty()).collect();
        let saved: Vec<(&str, Cow<'_, str>)> = saved.iter().map(|(title, url)| (*title, self.to_copy(url))).collect();
        links::list(saved.iter().map(|(title, url)| (*title, &**url)))
    }

    /// Links to all tabs, by space and folder.
    pub fn links_of_spaces(&self) -> String {
        let mut text = String::new();
        let mut add = |level, name: &str, links: String| {
            if !links.is_empty() {
                text += &(links::heading(level, name) + &links + "\n");
            }
        };
        add(1, "Favorites", self.links(|tab| tab.favorite));
        for space in &self.spaces {
            let is_here = |tab: &Tab| !tab.favorite && tab.space == space.id;
            add(1, &space.name, self.links(|tab| is_here(tab) && tab.folder.is_none()));
            for folder in self.folders.iter().filter(|folder| folder.space == space.id) {
                let name = format!("{} / {}", space.name, self.folder_path(folder));
                add(2, &name, self.links(|tab| is_here(tab) && tab.folder == Some(folder.id)));
            }
        }
        text
    }
}
