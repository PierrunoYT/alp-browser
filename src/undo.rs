// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What the user has done to the tabs, to undo it.

use crate::{
    TabId,
    session::{Folder, FolderId, SpaceId},
};

const MAX_STEPS: usize = 50;

#[derive(Debug, PartialEq)]
pub enum Step {
    /// Closed this many tabs at once.
    Close(usize),
    /// Moved tabs or folders, which were like this before.
    Move(Arrangement),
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

/// The steps, the last one at the end.
#[derive(Default)]
pub struct Steps(Vec<Step>);

impl Steps {
    pub fn add(&mut self, step: Step) {
        if self.0.len() == MAX_STEPS {
            self.0.remove(0);
        }
        self.0.push(step);
    }

    pub fn last(&self) -> Option<&Step> {
        self.0.last()
    }

    pub fn take(&mut self) -> Option<Step> {
        self.0.pop()
    }

    /// Notes that the tab closed last is back without this list.
    pub fn reopened(&mut self) {
        let last = self.0.iter_mut().enumerate().rev().find_map(|(index, step)| match step {
            Step::Close(count) => Some((index, count)),
            Step::Move(_) => None,
        });
        if let Some((index, count)) = last {
            *count -= 1;
            if *count == 0 {
                self.0.remove(index);
            }
        }
    }

    /// Notes that a tab has another ID now.
    pub fn rename_tab(&mut self, old: TabId, id: TabId) {
        for step in &mut self.0 {
            if let Step::Move(before) = step {
                before.tabs.iter_mut().filter(|tab| tab.id == old).for_each(|tab| tab.id = id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arrangement(ids: &[TabId]) -> Arrangement {
        let place = |id: &TabId| TabPlace {
            id: *id,
            pinned: false,
            favorite: false,
            home: None,
            space: 0,
            folder: None,
        };
        Arrangement { tabs: ids.iter().map(place).collect(), folders: Vec::new() }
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
    fn counts_tabs_that_are_back_already() {
        let mut steps = Steps::default();
        steps.add(Step::Close(2));
        steps.add(Step::Move(arrangement(&[1])));
        steps.reopened();
        steps.rename_tab(1, 7);
        assert_eq!(steps.take(), Some(Step::Move(arrangement(&[7]))));
        assert_eq!(steps.last(), Some(&Step::Close(1)));
        steps.reopened();
        steps.reopened();
        assert_eq!(steps.take(), None);
    }

    #[test]
    fn forgets_the_oldest_steps() {
        let mut steps = Steps::default();
        (1..=MAX_STEPS + 1).for_each(|count| steps.add(Step::Close(count)));
        assert_eq!((steps.0.len(), &steps.0[0]), (MAX_STEPS, &Step::Close(2)));
    }
}
