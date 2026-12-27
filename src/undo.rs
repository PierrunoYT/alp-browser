// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What the user has done to the tabs, to undo it.

use crate::{
    TabId,
    session::{Folder, FolderId, SpaceId, arrange_folders},
    split::Split,
    tab::ClosedTab,
};

const MAX_MOVES: usize = 50;
/// How often the user can close tabs before the first of them are gone for good.
const MAX_CLOSES: usize = 25;

#[derive(Debug, PartialEq)]
pub enum Step {
    /// Closed these tabs at once. The last one was closed last.
    Close(Vec<ClosedTab>),
    /// Moved tabs or folders.
    Move(Move),
}

/// What it takes to move tabs or folders back. Everything else may have changed since.
#[derive(Debug, PartialEq)]
pub struct Move {
    pub before: Arrangement,
    /// The tabs that have changed more than their order.
    pub moved: Vec<TabId>,
    /// Folders with this number or a higher one are new since.
    pub next_folder: FolderId,
}

/// Where a tab was.
#[derive(Clone, Debug, PartialEq)]
pub struct TabPlace {
    pub id: TabId,
    pub pinned: bool,
    pub favorite: bool,
    pub home: Option<String>,
    pub space: SpaceId,
    pub folder: Option<FolderId>,
}

/// Where all tabs and folders were.
#[derive(Clone, Debug, PartialEq)]
pub struct Arrangement {
    pub tabs: Vec<TabPlace>,
    pub folders: Vec<Folder>,
    pub splits: Vec<Split>,
}

impl Arrangement {
    pub fn place(&self, id: TabId) -> Option<&TabPlace> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    /// Numbers for these tabs that sort them as they were. One that is new since stays behind the tab before it.
    pub fn order(&self, tabs: impl Iterator<Item = TabId>) -> Vec<usize> {
        let mut last = 0;
        let number = |id| {
            if let Some(place) = self.tabs.iter().position(|tab| tab.id == id) {
                last = place + 1;
            }
            last
        };
        tabs.map(number).collect()
    }
}

impl Move {
    /// The folders as they were, and those that are new since. They keep their names, and whether they are open.
    pub fn folders(&mut self, now: Vec<Folder>) -> Vec<Folder> {
        let mut folders = std::mem::take(&mut self.before.folders);
        for folder in now {
            match folders.iter_mut().find(|before| before.id == folder.id) {
                Some(before) => (before.name, before.open) = (folder.name, folder.open),
                None if folder.id >= self.next_folder => folders.push(folder),
                None => {}
            }
        }
        arrange_folders(&mut folders);
        folders
    }
}

/// The steps, the last one at the end.
#[derive(Default)]
pub struct Steps(Vec<Step>);

impl Steps {
    pub fn add(&mut self, step: Step) {
        let is_close = matches!(step, Step::Close(_));
        let is_same = |other: &Step| matches!(other, Step::Close(_)) == is_close;
        let most = if is_close { MAX_CLOSES } else { MAX_MOVES };
        if self.0.iter().filter(|other| is_same(other)).count() == most
            && let Some(oldest) = self.0.iter().position(is_same)
        {
            self.0.remove(oldest);
        }
        self.0.push(step);
    }

    /// Starts to move something, which is like this before.
    pub fn start_move(&mut self, before: Arrangement) {
        self.add(Step::Move(Move { before, moved: Vec::new(), next_folder: 0 }));
    }

    /// Notes what that has moved. Without anything, there is no step.
    pub fn finish_move(&mut self, now: &Arrangement, next_folder: FolderId) {
        let Some(Step::Move(step)) = self.0.last_mut() else { return };
        if step.before == *now {
            self.0.pop();
            return;
        }
        let has_moved = |tab: &&TabPlace| now.place(tab.id).is_some_and(|now| now != *tab);
        step.moved = step.before.tabs.iter().filter(has_moved).map(|tab| tab.id).collect();
        step.before.splits.retain(|split| !now.splits.contains(split));
        step.next_folder = next_folder;
    }

    pub fn last(&self) -> Option<&Step> {
        self.0.last()
    }

    pub fn take(&mut self) -> Option<Step> {
        self.0.pop()
    }

    pub fn has_closed(&self) -> bool {
        self.0.iter().any(|step| matches!(step, Step::Close(_)))
    }

    /// Takes the tab that was closed last, whatever has moved since.
    pub fn take_closed(&mut self) -> Option<ClosedTab> {
        let (index, tabs) = self.0.iter_mut().enumerate().rev().find_map(|(index, step)| match step {
            Step::Close(tabs) => Some((index, tabs)),
            Step::Move(_) => None,
        })?;
        let tab = tabs.pop();
        if tabs.is_empty() {
            self.0.remove(index);
        }
        tab
    }

    /// Notes that a tab has another ID now.
    pub fn rename_tab(&mut self, old: TabId, id: TabId) {
        for step in &mut self.0 {
            match step {
                Step::Close(tabs) => tabs.iter_mut().for_each(|tab| tab.rename_in_split(old, id)),
                Step::Move(Move { before, moved, .. }) => {
                    let places = before.tabs.iter_mut().map(|tab| &mut tab.id);
                    places.chain(moved).filter(|tab| **tab == old).for_each(|tab| *tab = id);
                    before.splits.iter_mut().for_each(|split| split.rename(old, id));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::session::SavedTab;

    fn arrangement(ids: &[TabId]) -> Arrangement {
        let place = |id: &TabId| TabPlace {
            id: *id,
            pinned: false,
            favorite: false,
            home: None,
            space: 0,
            folder: None,
        };
        Arrangement { tabs: ids.iter().map(place).collect(), folders: Vec::new(), splits: Vec::new() }
    }

    fn closed(id: TabId, split: Option<Split>) -> ClosedTab {
        let tab = SavedTab {
            url: String::new(),
            title: String::new(),
            pinned: false,
            favorite: false,
            home: None,
            space: 0,
            folder: None,
            used: 0,
            name: String::new(),
            icon: String::new(),
        };
        ClosedTab { id, index: 0, tab, split }
    }

    fn split(ids: &[TabId]) -> Split {
        Split::new(ids.to_vec(), false, Vec::new())
    }

    fn folder(id: FolderId, name: &str, parent: Option<FolderId>) -> Folder {
        Folder::new(id, 0, name.into(), parent)
    }

    #[test]
    fn sorts_tabs_as_they_were() {
        let before = arrangement(&[1, 2, 3, 4]);
        // The user has closed the fourth since, and opened the ninth from the first.
        let now = [3, 1, 9, 2];
        let mut tabs: Vec<_> = before.order(now.into_iter()).into_iter().zip(now).collect();
        tabs.sort_by_key(|(number, _)| *number);
        assert_eq!(tabs.into_iter().map(|(_, id)| id).collect::<Vec<_>>(), [1, 9, 2, 3]);
    }

    #[test]
    fn takes_closed_tabs_out_of_their_step() {
        let mut steps = Steps::default();
        steps.add(Step::Close(vec![closed(1, Some(split(&[1, 2]))), closed(2, None)]));
        steps.start_move(arrangement(&[3]));
        steps.finish_move(&arrangement(&[3, 4]), 0);
        assert_eq!(steps.take_closed(), Some(closed(2, None)));
        // It is back with another ID.
        steps.rename_tab(2, 7);
        assert!(matches!(steps.last(), Some(Step::Move(_))) && steps.has_closed());
        assert_eq!(steps.take_closed(), Some(closed(1, Some(split(&[1, 7])))));
        assert!(!steps.has_closed() && steps.take_closed().is_none());
        assert!(matches!(steps.take(), Some(Step::Move(_))));
        assert_eq!(steps.take(), None);
    }

    #[test]
    fn forgets_the_oldest_steps_but_no_part_of_one() {
        let mut steps = Steps::default();
        steps.add(Step::Close((0..100).map(|id| closed(id, None)).collect()));
        // Moving a tab with the mouse adds many.
        for id in 0..2 * MAX_MOVES as TabId {
            steps.start_move(arrangement(&[id]));
        }
        assert!(matches!(&steps.0[0], Step::Close(tabs) if tabs.len() == 100));
        assert_eq!(steps.0.len(), 1 + MAX_MOVES);
        (0..MAX_CLOSES as TabId).for_each(|id| steps.add(Step::Close(vec![closed(id, None)])));
        assert_eq!(steps.0.len(), MAX_CLOSES + MAX_MOVES);
        assert!(matches!(&steps.0[0], Step::Move(_)));
    }

    #[test]
    fn keeps_only_what_has_moved() {
        let mut steps = Steps::default();
        steps.start_move(arrangement(&[1, 2]));
        steps.finish_move(&arrangement(&[1, 2]), 0);
        assert_eq!(steps.take(), None);

        let mut before = arrangement(&[1, 2, 3, 4]);
        before.splits = vec![split(&[1, 2]), split(&[3, 4])];
        let mut now = arrangement(&[1, 2, 3, 4]);
        now.tabs[1].space = 5;
        now.splits = vec![split(&[3, 4])];
        steps.start_move(before);
        steps.finish_move(&now, 0);
        steps.rename_tab(2, 9);
        let Some(Step::Move(step)) = steps.take() else { panic!("there is no step") };
        assert_eq!((step.moved, step.before.splits), (vec![9], vec![split(&[1, 9])]));
        assert!(step.before.tabs.iter().map(|tab| tab.id).eq([1, 9, 3, 4]));
    }

    #[test]
    fn leaves_folders_alone_that_are_new_since() {
        let mut before = arrangement(&[1]);
        before.folders = vec![folder(0, "Gone", None), folder(1, "Old", None)];
        // The user has removed the first and made the third. The others came without a step.
        let now = vec![folder(1, "New name", None), folder(2, "Made", None), folder(3, "In", Some(2)), folder(4, "In", Some(1))];
        let mut step = Move { before, moved: Vec::new(), next_folder: 3 };
        let expected = [folder(0, "Gone", None), folder(1, "New name", None), folder(4, "In", Some(1)), folder(3, "In", None)];
        assert_eq!(step.folders(now), expected);
    }
}
