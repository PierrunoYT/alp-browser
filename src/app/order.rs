// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The order of the tabs: moving and pinning them, and undoing that.

use crate::{
    App,
    selection::gather,
    session::{FolderId, SpaceId},
    tab::{Tab, TabId},
    undo::{Arrangement, Move, Step, TabPlace},
};

impl App {
    /// What decides about the order on screen before the order of `tabs`: favorites come first, then the pinned
    /// tabs in folders, the other pinned ones and the rest.
    pub fn group(&self, tab: &Tab) -> (u8, usize) {
        let folder = tab.folder.filter(|_| self.has_spaces());
        let folder = folder.and_then(|id| self.folders.iter().position(|folder| folder.id == id));
        let kind = if tab.favorite { 0 } else if tab.pinned { 1 } else { 2 };
        (kind, folder.unwrap_or(usize::MAX))
    }

    /// The tabs of the space on screen as indices of `tabs`, in the order that the user sees.
    pub fn shown_tabs(&self) -> Vec<usize> {
        let is_shown = |tab: &Tab| {
            tab.peek_of.is_none() && (!self.has_spaces() || tab.favorite || tab.space == self.space)
        };
        let mut shown: Vec<usize> =
            (0..self.tabs.len()).filter(|index| is_shown(&self.tabs[*index])).collect();
        shown.sort_by_key(|index| self.group(&self.tabs[*index]));
        shown
    }

    /// Moves a tab to another place on screen, or as close to it as its group allows. The others with these IDs come
    /// along if they are in the same group.
    pub fn move_tabs(&mut self, id: TabId, ids: &[TabId], to: usize) -> wry::Result<()> {
        let Some(grabbed) = self.position(id) else { return Ok(()) };
        let shown = self.shown_tabs();
        let is_same = |index: &usize| self.group(&self.tabs[*index]) == self.group(&self.tabs[grabbed]);
        let Some(first) = shown.iter().position(is_same) else { return Ok(()) };
        let all: Vec<usize> = shown[first..].iter().copied().take_while(is_same).collect();
        let moved: Vec<usize> = ids.iter().filter_map(|id| self.position(*id)).collect();
        let order = gather(&all, &moved, grabbed, to.saturating_sub(first));

        let active = self.tabs[self.active].id;
        // The rest of `tabs` stays where it is.
        let mut tabs: Vec<Option<Tab>> = std::mem::take(&mut self.tabs).into_iter().map(Some).collect();
        let ordered: Vec<Option<Tab>> = order.into_iter().map(|index| tabs[index].take()).collect();
        for (index, tab) in all.into_iter().zip(ordered) {
            tabs[index] = tab;
        }
        self.tabs = tabs.into_iter().flatten().collect();
        self.active = self.position(active).expect("the active tab is still there");
        self.render()
    }

    /// Changes a tab and gives it another index in `tabs`.
    pub fn reorder(&mut self, from: usize, to: usize, change: impl FnOnce(&mut Tab)) -> wry::Result<()> {
        let active = self.tabs[self.active].id;
        let mut tab = self.tabs.remove(from);
        change(&mut tab);
        self.tabs.insert(to, tab);
        self.active = self.position(active).expect("the active tab is still there");
        self.render()
    }

    /// Pins a tab behind the other pinned ones. One without a page to come back to stays as it is.
    pub fn pin(&mut self, index: usize, favorite: bool, folder: Option<FolderId>) -> wry::Result<()> {
        if self.tabs[index].save().is_none() {
            return Ok(());
        }
        self.reorder(index, self.tabs.len() - 1, |tab| {
            // The page may not have loaded since the start.
            tab.home = tab.home.take().or_else(|| Some(tab.save()?.url).filter(|url| !url.is_empty()));
            tab.pinned = true;
            tab.favorite = favorite;
            tab.folder = folder;
        })
    }

    pub fn toggle_pin(&mut self, index: usize) -> wry::Result<()> {
        let Tab { pinned, favorite, space, .. } = self.tabs[index];
        if pinned {
            // A favorite was in all spaces, and now is in the one where the user sees it.
            let space = if favorite && self.has_spaces() { self.space } else { space };
            self.bring_into(index, space)?;
            // In front of the others that are not pinned.
            self.reorder(index, 0, Tab::unpin)
        } else {
            self.pin(index, false, None)
        }
    }

    pub fn arrangement(&self) -> Arrangement {
        let tabs = self.tabs.iter().map(TabPlace::of).collect();
        Arrangement {
            tabs,
            spaces: self.spaces.clone(),
            folders: self.folders.clone(),
            splits: self.splits.clone(),
        }
    }

    /// Puts tabs and folders back to where they were. Those that are new since stay, and so do changes that have
    /// nothing to do with this.
    fn arrange(&mut self, mut step: Move) -> wry::Result<()> {
        let back = step.bring_back_spaces(&mut self.spaces);
        // Their logins are still there, as only the next start would delete them.
        self.deleted_spaces.retain(|id| !back.contains(id));
        let has_space = |id: SpaceId| self.spaces.iter().any(|space| space.id == id);
        step.before.folders.retain(|folder| has_space(folder.space));
        step.before.tabs.iter_mut().filter(|tab| !has_space(tab.space)).for_each(|tab| tab.space = self.space);
        self.folders = step.folders(std::mem::take(&mut self.folders));

        let active = self.tabs[self.active].id;
        let numbers = step.before.order(self.tabs.iter().map(|tab| tab.id));
        let mut tabs: Vec<(usize, Tab)> = numbers.into_iter().zip(std::mem::take(&mut self.tabs)).collect();
        tabs.sort_by_key(|(number, _)| *number);
        self.tabs = tabs.into_iter().map(|(_, tab)| tab).collect();
        self.active = self.position(active).expect("the active tab is still there");

        for index in 0..self.tabs.len() {
            let tab = &mut self.tabs[index];
            let mut has_other_space = false;
            let place = step.before.place(tab.id).filter(|place| step.moved.contains(&place.id));
            if let Some(place) = place {
                has_other_space = tab.space != place.space;
                (tab.pinned, tab.favorite, tab.space) = (place.pinned, place.favorite, place.space);
                (tab.home, tab.folder) = (step.home(place, tab.home.take()), place.folder);
            }
            let (space, folders) = (tab.space, &self.folders);
            tab.folder.take_if(|id| !folders.iter().any(|folder| (folder.id, folder.space) == (*id, space)));
            let (id, favorite) = (tab.id, tab.favorite);
            // A split only has tabs of one space, besides favorites.
            if has_other_space || !favorite && self.has_split_outside(id, space) {
                self.leave_split(id);
            }
        }
        let source = step.before.tabs.iter().find(|tab| step.moved.contains(&tab.id)).map(|tab| tab.space);
        for id in step.new_spaces {
            let is_used = self.tabs.iter().any(|tab| tab.space == id && !tab.favorite)
                || self.folders.iter().any(|folder| folder.space == id);
            // The user may have opened something there since, or removed all others.
            if is_used || self.spaces.len() == 1 {
                continue;
            }
            if self.space == id {
                let other = self.spaces.iter().map(|space| space.id).find(|other| *other != id);
                self.space = source.filter(|source| *source != id).or(other).expect("there is another space");
            }
            self.drop_space(id);
        }
        for split in step.before.splits {
            self.bring_back_split(split);
        }
        for index in 0..self.tabs.len() {
            self.use_logins_of_space(index)?;
        }
        // The user may have a look at another page in front of the tab.
        let main = self.behind_peek().unwrap_or(self.active);
        let tab = &self.tabs[main];
        if !tab.favorite && tab.space != self.space {
            return self.select(main);
        }
        for index in self.on_screen() {
            self.wake(index)?;
        }
        self.show_pages()?;
        self.layout()?;
        self.render()
    }

    /// Puts the tabs that the user drags back to where they were.
    pub fn undo_drag(&mut self) -> wry::Result<()> {
        self.steps.take_drag().map_or(Ok(()), |step| self.arrange(step))
    }

    pub fn undo(&mut self) -> wry::Result<()> {
        match self.steps.take() {
            Some(Step::Close(tabs)) => self.reopen(tabs),
            Some(Step::Move(step)) => self.arrange(step),
            None => Ok(()),
        }
    }
}
