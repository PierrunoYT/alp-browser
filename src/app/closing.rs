// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Closing tabs, and opening them again.

#[cfg(windows)]
use crate::platform;
use crate::{
    App,
    start::START,
    tab::{ClosedTab, TabId},
    undo::TabPlace,
};

impl App {
    /// Selects the next tab of the space in place of the active one, or a new one if there is no other. Returns
    /// `false` if the window has no other tab and shows no other space.
    pub fn leave(&mut self, index: usize) -> wry::Result<bool> {
        if let Some(behind) = self.behind_peek() {
            self.select(behind)?;
            return Ok(true);
        }
        let shown = self.shown_tabs();
        let place = shown.iter().position(|other| *other == index).unwrap_or_default();
        // The rest of a split stays on screen.
        let beside = self.on_screen().into_iter().find(|other| *other != index);
        self.leave_split(self.tabs[index].id);
        let next = beside.as_ref().or_else(|| shown.get(place + 1)).or_else(|| shown.get(place.checked_sub(1)?));
        match next {
            Some(next) => self.select(*next)?,
            None if self.tabs.len() == 1 && (self.spaces.len() == 1 || !self.has_spaces()) => return Ok(false),
            None => self.open_tab(Some(START))?,
        }
        Ok(true)
    }

    /// Closes the tabs of the space that are not pinned, and goes on with a new one.
    pub fn close_unpinned(&mut self) -> wry::Result<()> {
        let shown = self.shown_tabs();
        let tabs: Vec<TabId> =
            shown.into_iter().map(|index| &self.tabs[index]).filter(|tab| !tab.pinned).map(|tab| tab.id).collect();
        if !self.archive(&tabs) {
            return self.notify("Could not archive the tabs");
        }
        // This also closes a page in front of it, which would become a tab.
        if tabs.contains(&self.split_base()) {
            self.open_tab(Some(START))?;
        }
        for id in tabs.into_iter().rev() {
            if let Some(index) = self.position(id) {
                self.close_for_user(index)?;
            }
        }
        Ok(())
    }

    /// Closes a tab for the user, who may want it back. Returns `false` once none are left.
    pub fn close_for_user(&mut self, index: usize) -> wry::Result<bool> {
        if let Some(tab) = self.tabs[index].save() {
            let id = self.tabs[index].id;
            self.closed_now.push(ClosedTab { id, index, tab, split: self.split_of(id).cloned() });
        }
        self.close(index)
    }

    /// Opens closed tabs again, starting with the last one, and shows one of them.
    pub fn reopen(&mut self, mut closed: Vec<ClosedTab>) -> wry::Result<()> {
        let mut last = None;
        while let Some(ClosedTab { id, index, tab, split }) = closed.pop() {
            let index = index.min(self.tabs.len());
            let mut tab = self.factory.restore(&tab);
            // Its space or folder may be gone since.
            if !self.spaces.iter().any(|space| space.id == tab.space) {
                tab.space = self.space;
            }
            let holds = |id| self.folders.iter().any(|folder| (folder.id, folder.space) == (id, tab.space));
            if tab.folder.is_some_and(|id| !holds(id)) {
                self.steps.miss_folder(index, TabPlace::of(&tab));
                tab.folder = None;
            }
            let new_id = tab.id;
            self.steps.rename_tab(id, new_id);
            closed.iter_mut().for_each(|tab| tab.rename_in_split(id, new_id));
            last = Some(new_id);
            self.tabs.insert(index, tab);
            if index <= self.active {
                self.active += 1;
            }
            if let Some(mut split) = split {
                split.rename(id, new_id);
                self.bring_back_split(split);
            }
        }
        match last.and_then(|id| self.position(id)) {
            Some(index) => self.select(index),
            None => Ok(()),
        }
    }

    /// Closes the other tabs, or only those to the right. The active tab stays if it can.
    pub fn close_others(&mut self, id: TabId, only_right: bool) -> wry::Result<()> {
        // The tab may have closed itself while its menu was open. Then it is unclear what the others are.
        let Some(index) = self.position(id) else { return Ok(()) };
        let others = self.others(index, only_right);
        if self.can_archive() && !self.archive(&others) {
            return self.notify("Could not archive the tabs");
        }
        if others.contains(&self.split_base()) {
            self.select(index)?;
        }
        // Backwards, so that reopening them puts each in its place.
        for id in others.into_iter().rev() {
            if let Some(index) = self.position(id) {
                self.close_for_user(index)?;
            }
        }
        Ok(())
    }

    /// The other tabs that are not pinned, or only those to the right.
    pub fn others(&self, index: usize, only_right: bool) -> Vec<TabId> {
        let shown = self.shown_tabs();
        let place = shown.iter().position(|other| *other == index).unwrap_or_default();
        let others = shown.into_iter().enumerate().filter(|(other, index)| {
            !self.tabs[*index].pinned && if only_right { *other > place } else { *other != place }
        });
        others.map(|(_, index)| self.tabs[index].id).collect()
    }

    /// Removes the last tab if closing it has closed the window, so that it does not come back at the next start.
    pub fn forget_closing_tab(&mut self) {
        if let Some(index) = self.closing_tab.and_then(|id| self.position(id)) {
            self.tabs.remove(index);
            if index < self.active {
                self.active -= 1;
            }
        }
    }

    /// Closes a tab. Returns `false` once none are left.
    pub fn close(&mut self, index: usize) -> wry::Result<bool> {
        let id = self.tabs[index].id;
        // The active tab must have a page, so go to another one before this one is gone.
        if index == self.active && !self.leave(index)? {
            // It stays until the toolbar has sent the end of a note.
            self.closing_tab = Some(id);
            return Ok(self.waits_for_note());
        }
        // Leaving closes a page that the user only had a look at.
        let Some(index) = self.position(id) else { return Ok(true) };
        // A page in front of this one becomes a tab.
        let is_behind = self.behind_peek() == Some(index);
        if is_behind {
            self.tabs[self.active].peek_of = None;
        }
        let was_in_split = self.split_of(id).is_some();
        self.leave_split(id);
        let page = self.tabs.remove(index).page;
        self.forget_media(id);
        self.recent.retain(|other| *other != id);
        #[cfg(not(windows))]
        drop(page);
        #[cfg(windows)]
        if let Some(page) = page
            && platform::keep_for_downloads(&page.webview, &page.hooks, &self.factory.proxy)
        {
            self.closed_pages.push(page);
        }
        if index < self.active {
            self.active -= 1;
        }
        if is_behind {
            self.select(self.active)?;
            return Ok(true);
        }
        if was_in_split {
            // If only favorites are left there, every space shows them next to each other.
            self.show_beside()?;
            self.layout()?;
        }
        self.render()?;
        Ok(true)
    }
}
