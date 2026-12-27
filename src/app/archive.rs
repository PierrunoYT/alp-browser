// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Putting tabs into the archive, and taking them out again.

use std::time::{Duration, Instant};

use crate::{
    App, UserEvent,
    archive::{ArchivedTab, OpenTabs},
    launch::Kind,
    platform,
    session::SavedTab,
    tab::{Tab, TabId},
    unix_time,
};

/// How often to look for tabs that the user does not need anymore.
const ARCHIVE_CHECK: Duration = Duration::from_secs(60);

/// What the archive keeps of these tabs. It leaves out empty ones.
fn archived<'a>(tabs: impl Iterator<Item = &'a Tab>) -> Vec<ArchivedTab> {
    tabs.filter_map(Tab::save)
        .filter(|tab| !tab.url.is_empty())
        .map(|SavedTab { url, title, space, used, .. }| ArchivedTab { url, title, space, time: used })
        .collect()
}

impl App {
    /// Whether the user can archive tabs by hand. With the sidebar, there is an archive at hand, but nothing from a
    /// private window may get there.
    pub fn can_archive(&self) -> bool {
        self.has_spaces() && !self.private
    }

    /// Puts tabs into the archive. Returns whether they are there, so that they can be closed.
    pub fn archive(&self, tabs: &[TabId]) -> bool {
        if self.private {
            return true;
        }
        let tabs = archived(tabs.iter().filter_map(|id| self.position(*id)).map(|index| &self.tabs[index]));
        let saved = if tabs.is_empty() { Ok(()) } else { self.archive.add(tabs) };
        saved.inspect_err(|error| eprintln!("alp: cannot archive tabs: {error}")).is_ok()
    }

    /// Whether the tabs of this window go to the archive when it closes, as nothing else keeps them.
    fn archives_when_closing(&self) -> bool {
        matches!(self.kind(), Kind::Another | Kind::Small)
    }

    /// Notes the tabs of a window that archives them when it closes, in case it cannot do that.
    pub fn save_open_tabs(&mut self) {
        if !self.archives_when_closing() {
            return;
        }
        let tabs = archived(self.tabs.iter());
        if self.open_tabs.is_none() && !tabs.is_empty() {
            let new = platform::profile_dir().map(|profile| OpenTabs::new(&profile)).transpose();
            self.open_tabs = new.unwrap_or_else(|error| {
                eprintln!("alp: cannot save the open tabs: {error}");
                None
            });
        }
        if let Some(Err(error)) = self.open_tabs.as_mut().map(|open| open.save(tabs)) {
            eprintln!("alp: cannot save the open tabs: {error}");
        }
    }

    /// Puts the tabs into the archive if this window does not keep them.
    pub fn archive_when_closing(&mut self) {
        #[cfg(windows)]
        if self.crashed {
            // The next window opens them again.
            return;
        }
        let tabs: Vec<TabId> = self.tabs.iter().map(|tab| tab.id).collect();
        if self.archives_when_closing()
            && self.archive(&tabs)
            && let Some(open) = self.open_tabs.take()
        {
            open.delete();
        }
    }

    /// Archives the tabs that the user has not looked at for long, if the settings say so.
    pub fn archive_old_tabs(&mut self) -> wry::Result<()> {
        self.next_archive_check = Instant::now() + ARCHIVE_CHECK;
        if self.private {
            // Nothing may remember these tabs, so they stay.
            return Ok(());
        }
        let now = unix_time();
        let on_screen = self.on_screen();
        for index in &on_screen {
            self.tabs[*index].used = now;
        }
        let Some(hours) = self.settings.get().archive_after else { return Ok(()) };
        let is_old = |(index, tab): &(usize, &Tab)| {
            let rest = now.saturating_sub(tab.used);
            let is_busy = tab.playing || tab.loading || tab.is_recording();
            let is_needed = tab.pinned || is_busy || on_screen.contains(index) || tab.save().is_none();
            !is_needed && rest >= u64::from(hours) * 60 * 60
        };
        let old: Vec<TabId> =
            self.tabs.iter().enumerate().filter(is_old).map(|(_, tab)| tab.id).collect();
        if !old.is_empty() && self.archive(&old) {
            for id in old {
                if let Some(index) = self.position(id) {
                    self.close(index)?;
                }
            }
            self.save_session(false);
        }
        Ok(())
    }

    /// Closes a small window that nobody has used for long, with its pages in the archive. Returns when to look
    /// again.
    pub fn close_unused_window(&mut self) -> Option<Instant> {
        let hours = self.settings.get().small_windows_after.filter(|_| self.small)?;
        let due = self.used_at + Duration::from_secs(u64::from(hours) * 60 * 60);
        if Instant::now() < due {
            return Some(due);
        }
        let is_busy = |tab: &Tab| tab.playing || tab.loading || tab.is_recording();
        let is_needed =
            self.factory.window.is_focused() || self.tabs.iter().any(is_busy) || self.notes.has_unsaved();
        let tabs: Vec<TabId> = self.tabs.iter().map(|tab| tab.id).collect();
        if !is_needed && self.archive(&tabs) {
            // The main window takes the archive from the file.
            let _ = self.factory.proxy.send_event(UserEvent::Expired);
            self.small = false;
            return None;
        }
        Some(Instant::now() + ARCHIVE_CHECK)
    }

    pub fn open_archived(&mut self, url: &str) -> wry::Result<()> {
        let tabs = self.archive.tabs().unwrap_or_default();
        let space = tabs.iter().find(|tab| tab.url == url).map(|tab| tab.space);
        if let Some(space) = space.filter(|id| self.spaces.iter().any(|space| space.id == *id)) {
            self.space = space;
        }
        self.open_tab(Some(url))?;
        // A private window forgets the tab, so the archive keeps it.
        if !self.private
            && let Err(error) = self.archive.remove(url)
        {
            eprintln!("alp: cannot change the archive: {error}");
        }
        Ok(())
    }
}
