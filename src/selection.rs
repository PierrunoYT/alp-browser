// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Tabs that the user has selected, to do something with all of them at once.

use crate::{TabId, session::SpaceId};

#[derive(Default)]
pub struct Selection {
    tabs: Vec<TabId>,
    /// The tab where the next range starts.
    start: Option<TabId>,
    /// The space that shows them, if there are spaces. The selection ends when the user goes to another one.
    pub space: Option<SpaceId>,
}

impl Selection {
    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn contains(&self, id: TabId) -> bool {
        self.tabs.contains(&id)
    }

    pub fn end(&mut self) {
        *self = Self::default();
    }

    /// Adds a tab or takes it out. As in other browsers, the active one is the first of a new selection.
    pub fn toggle(&mut self, id: TabId, active: TabId) {
        if self.tabs.is_empty() {
            self.tabs.push(active);
        }
        match self.tabs.iter().position(|tab| *tab == id) {
            Some(place) => {
                self.tabs.remove(place);
            }
            None => self.tabs.push(id),
        }
        self.start = Some(id);
        // The active one alone is no selection.
        if self.tabs == [active] {
            self.tabs.clear();
        }
    }

    /// Selects everything from the tab that was clicked last, or the active one, up to this one. `shown` are the tabs
    /// that the user sees, in their order.
    pub fn extend(&mut self, id: TabId, active: TabId, shown: &[TabId]) {
        let place = |id: TabId| shown.iter().position(|tab| *tab == id);
        let start = self.start.filter(|id| place(*id).is_some()).unwrap_or(active);
        let (Some(from), Some(to)) = (place(start), place(id)) else { return };
        self.tabs = shown[from.min(to)..=from.max(to)].to_vec();
        self.start = Some(start);
        if self.tabs == [active] {
            self.tabs.clear();
        }
    }

    /// Forgets all tabs but these.
    pub fn keep(&mut self, tabs: Vec<TabId>) {
        self.tabs = tabs;
    }

    /// Notes that a tab has another ID now.
    pub fn rename(&mut self, old: TabId, id: TabId) {
        self.tabs.iter_mut().chain(&mut self.start).filter(|tab| **tab == old).for_each(|tab| *tab = id);
    }
}

/// The order of some tabs after a part of them has moved together. `grabbed` is one of that part, and gets this place
/// or the closest one that is possible.
pub fn gather(all: &[usize], moved: &[usize], grabbed: usize, to: usize) -> Vec<usize> {
    let (moved, mut rest): (Vec<usize>, Vec<usize>) =
        all.iter().copied().partition(|index| *index == grabbed || moved.contains(index));
    let before = moved.iter().position(|index| *index == grabbed).unwrap_or_default();
    let start = to.saturating_sub(before).min(rest.len());
    rest.splice(start..start, moved);
    rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_with_the_active_tab() {
        let mut selection = Selection::default();
        selection.toggle(3, 1);
        assert_eq!(selection.tabs, [1, 3]);
        selection.toggle(1, 1);
        assert_eq!(selection.tabs, [3]);
        selection.toggle(1, 1);
        selection.toggle(3, 1);
        assert!(selection.is_empty());
        selection.toggle(1, 1);
        assert!(selection.is_empty());
    }

    #[test]
    fn selects_up_to_a_tab_from_the_last_one() {
        let shown = [5, 4, 3, 2, 1];
        let mut selection = Selection::default();
        selection.extend(2, 4, &shown);
        assert_eq!(selection.tabs, [4, 3, 2]);
        // The start stays.
        selection.extend(5, 4, &shown);
        assert_eq!(selection.tabs, [5, 4]);
        selection.toggle(1, 4);
        selection.rename(1, 9);
        selection.extend(3, 4, &[5, 4, 3, 2, 9]);
        assert_eq!(selection.tabs, [3, 2, 9]);
        // The start has closed, and the last one is not on screen.
        selection.extend(5, 4, &[5, 4, 3]);
        assert_eq!(selection.tabs, [5, 4]);
        selection.extend(7, 4, &shown);
        assert_eq!(selection.tabs, [5, 4]);
    }

    #[test]
    fn moves_tabs_together() {
        let all = [0, 1, 2, 3, 4];
        assert_eq!(gather(&all, &[1], 1, 3), [0, 2, 3, 1, 4]);
        assert_eq!(gather(&all, &[3], 3, 0), [3, 0, 1, 2, 4]);
        // The grabbed one gets the place, and the others are around it. Those elsewhere do not matter.
        assert_eq!(gather(&all, &[0, 2, 9], 2, 3), [1, 3, 0, 2, 4]);
        assert_eq!(gather(&all, &[0, 2], 0, 4), [1, 3, 4, 0, 2]);
        assert_eq!(gather(&all, &[1, 4], 4, 0), [1, 4, 0, 2, 3]);
    }
}
