// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What the user has done to the tabs, to undo it.

use crate::{
    TabId,
    session::{Folder, FolderId, Space, SpaceId, arrange_folders},
    split::{self, Split},
    tab::{ClosedTab, Tab},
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
#[derive(Debug, Default, PartialEq)]
pub struct Move {
    pub before: Arrangement,
    /// The tabs that have changed more than their order.
    pub moved: Vec<TabId>,
    /// Those of them that have pinned another page by that, or none anymore.
    pub homes: Vec<TabId>,
    /// Folders with this number or a higher one are new since.
    pub next_folder: FolderId,
    /// The spaces that this has removed, and their places.
    gone_spaces: Vec<(usize, Space)>,
    /// The spaces that this has made.
    pub new_spaces: Vec<SpaceId>,
    /// The splits that this has made or changed.
    new_splits: Vec<Split>,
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

impl TabPlace {
    pub fn of(tab: &Tab) -> Self {
        Self {
            id: tab.id,
            pinned: tab.pinned,
            favorite: tab.favorite,
            home: tab.home.clone(),
            space: tab.space,
            folder: tab.folder,
        }
    }
}

/// Where all tabs and folders were.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Arrangement {
    pub tabs: Vec<TabPlace>,
    pub spaces: Vec<Space>,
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
    /// The page that a tab has pinned once it is back at its place. One that the user has chosen since stays, unless
    /// the move has changed that itself.
    pub fn home(&self, place: &TabPlace, now: Option<String>) -> Option<String> {
        let stays = place.pinned && now.is_some() && !self.homes.contains(&place.id);
        if stays { now } else { place.home.clone() }
    }

    /// Brings back the spaces that this has removed. Returns their numbers.
    pub fn bring_back_spaces(&mut self, spaces: &mut Vec<Space>) -> Vec<SpaceId> {
        let mut back = Vec::new();
        for (place, space) in std::mem::take(&mut self.gone_spaces) {
            let is_same = |other: &&Space| !space.key.is_empty() && other.key == space.key;
            if let Some(Space { id, .. }) = spaces.iter().find(is_same) {
                // Another device still uses it, so it has come back from there with another number.
                let tabs = self.before.tabs.iter_mut().map(|tab| &mut tab.space);
                let folders = self.before.folders.iter_mut().map(|folder| &mut folder.space);
                tabs.chain(folders).filter(|other| **other == space.id).for_each(|other| *other = *id);
            } else {
                back.push(space.id);
                spaces.insert(place.min(spaces.len()), space);
            }
        }
        back
    }

    /// Takes the splits apart that this has made or changed, once the tabs are back at their places. Others stay as long
    /// as their tabs are in one space, which `space` tells. It returns `None` for a tab that every space shows.
    pub fn leave_splits(&self, splits: &mut Vec<Split>, space: impl Fn(TabId) -> Option<SpaceId>) {
        splits.retain(|split| !self.new_splits.iter().any(|new| new.tabs == split.tabs));
        for id in &self.moved {
            let Some(own) = space(*id) else { continue };
            let is_outside = |other: &TabId| space(*other).is_some_and(|other| other != own);
            if splits.iter().any(|split| split.tabs.contains(id) && split.tabs.iter().any(is_outside)) {
                split::leave(splits, *id);
            }
        }
    }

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
pub struct Steps {
    steps: Vec<Step>,
    /// How everything was before the user began to drag tabs, and whether the last step is about that.
    dragged: Option<(Arrangement, bool)>,
}

impl Steps {
    pub fn add(&mut self, step: Step) {
        self.dragged = None;
        let is_close = matches!(step, Step::Close(_));
        let is_same = |other: &Step| matches!(other, Step::Close(_)) == is_close;
        let most = if is_close { MAX_CLOSES } else { MAX_MOVES };
        if self.steps.iter().filter(|other| is_same(other)).count() == most
            && let Some(oldest) = self.steps.iter().position(is_same)
        {
            self.steps.remove(oldest);
        }
        self.steps.push(step);
    }

    /// Starts to move something, which is like this before.
    pub fn start_move(&mut self, before: Arrangement) {
        self.add(Step::Move(Move { before, ..Move::default() }));
    }

    /// Starts to move tabs that the user drags. Until `end_drag`, all that is one step.
    pub fn start_drag(&mut self, now: Arrangement) {
        let before = match self.dragged.take() {
            Some((before, has_step)) => {
                if has_step {
                    self.steps.pop();
                }
                before
            }
            None => now,
        };
        self.start_move(before.clone());
        self.dragged = Some((before, true));
    }

    pub fn end_drag(&mut self) {
        self.dragged = None;
    }

    /// Takes what the user has moved by dragging tabs, which goes on.
    pub fn take_drag(&mut self) -> Option<Move> {
        match self.dragged.take() {
            Some((_, true)) => match self.steps.pop() {
                Some(Step::Move(step)) => Some(step),
                _ => None,
            },
            _ => None,
        }
    }

    /// Notes what that has moved. Without anything, there is no step.
    pub fn finish_move(&mut self, now: &Arrangement, next_folder: FolderId) {
        let Some(Step::Move(step)) = self.steps.last_mut() else { return };
        if step.before == *now {
            self.steps.pop();
            if let Some((_, has_step)) = &mut self.dragged {
                *has_step = false;
            }
            return;
        }
        let has_moved = |tab: &&TabPlace| now.place(tab.id).is_some_and(|now| now != *tab);
        step.moved = step.before.tabs.iter().filter(has_moved).map(|tab| tab.id).collect();
        let has_other_home = |tab: &&TabPlace| now.place(tab.id).is_some_and(|now| now.home != tab.home);
        step.homes = step.before.tabs.iter().filter(has_other_home).map(|tab| tab.id).collect();
        step.new_splits = now.splits.iter().filter(|split| !step.before.splits.contains(split)).cloned().collect();
        step.before.splits.retain(|split| !now.splits.contains(split));
        let is_known = |spaces: &[Space], id: SpaceId| spaces.iter().any(|space| space.id == id);
        let before = step.before.spaces.iter().cloned().enumerate();
        step.gone_spaces = before.filter(|(_, space)| !is_known(&now.spaces, space.id)).collect();
        let after = now.spaces.iter().map(|space| space.id);
        step.new_spaces = after.filter(|id| !is_known(&step.before.spaces, *id)).collect();
        step.next_folder = next_folder;
    }

    pub fn last(&self) -> Option<&Step> {
        self.steps.last()
    }

    pub fn take(&mut self) -> Option<Step> {
        self.dragged = None;
        self.steps.pop()
    }

    /// Whether undoing a conversion to a folder could bring back a user of this profile.
    pub fn can_restore_profile(&self, id: SpaceId) -> bool {
        self.steps.iter().any(|step| match step {
            Step::Move(step) => step.gone_spaces.iter().any(|(_, space)| space.profiles().any(|other| other == id)),
            Step::Close(_) => false,
        })
    }

    pub fn has_closed(&self) -> bool {
        self.steps.iter().any(|step| matches!(step, Step::Close(_)))
    }

    /// Takes the tab that was closed last, whatever has moved since.
    pub fn take_closed(&mut self) -> Option<ClosedTab> {
        self.dragged = None;
        let (index, tabs) = self.steps.iter_mut().enumerate().rev().find_map(|(index, step)| match step {
            Step::Close(tabs) => Some((index, tabs)),
            Step::Move(_) => None,
        })?;
        let tab = tabs.pop();
        if tabs.is_empty() {
            self.steps.remove(index);
        }
        tab
    }

    /// Notes a closed tab that is back at this index, but whose folder is gone. Undoing the removal of that puts the
    /// tab into it again.
    pub fn miss_folder(&mut self, index: usize, place: TabPlace) {
        let is_missing = |folder: &Folder| (Some(folder.id), folder.space) == (place.folder, place.space);
        let removal = self.steps.iter_mut().rev().find_map(|step| match step {
            Step::Move(step) if step.before.folders.iter().any(is_missing) => Some(step),
            _ => None,
        });
        if let Some(Move { before, moved, .. }) = removal {
            moved.push(place.id);
            before.tabs.insert(index.min(before.tabs.len()), place);
        }
    }

    /// Notes that a tab has another ID now.
    pub fn rename_tab(&mut self, old: TabId, id: TabId) {
        self.dragged = None;
        for step in &mut self.steps {
            match step {
                Step::Close(tabs) => tabs.iter_mut().for_each(|tab| tab.rename_in_split(old, id)),
                Step::Move(Move { before, moved, homes, new_splits, .. }) => {
                    let places = before.tabs.iter_mut().map(|tab| &mut tab.id);
                    places.chain(moved).chain(homes).filter(|tab| **tab == old).for_each(|tab| *tab = id);
                    before.splits.iter_mut().chain(new_splits).for_each(|split| split.rename(old, id));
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
        Arrangement { tabs: ids.iter().map(place).collect(), ..Arrangement::default() }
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
        for id in 0..2 * MAX_MOVES as TabId {
            steps.start_move(arrangement(&[id]));
        }
        assert!(matches!(&steps.steps[0], Step::Close(tabs) if tabs.len() == 100));
        assert_eq!(steps.steps.len(), 1 + MAX_MOVES);
        (0..MAX_CLOSES as TabId).for_each(|id| steps.add(Step::Close(vec![closed(id, None)])));
        assert_eq!(steps.steps.len(), MAX_CLOSES + MAX_MOVES);
        assert!(matches!(&steps.steps[0], Step::Move(_)));
    }

    #[test]
    fn dragging_is_one_step() {
        let mut steps = Steps::default();
        let drag = |steps: &mut Steps, from: &[TabId], to: &[TabId]| {
            steps.start_drag(arrangement(from));
            steps.finish_move(&arrangement(to), 0);
        };
        drag(&mut steps, &[1, 2, 3], &[2, 1, 3]);
        drag(&mut steps, &[2, 1, 3], &[2, 3, 1]);
        steps.end_drag();
        // The next one goes back to where it was, and then elsewhere.
        drag(&mut steps, &[2, 3, 1], &[3, 2, 1]);
        drag(&mut steps, &[3, 2, 1], &[2, 3, 1]);
        assert_eq!(steps.steps.len(), 1);
        drag(&mut steps, &[2, 3, 1], &[2, 1, 3]);
        assert_eq!(steps.take_drag().map(|step| step.before), Some(arrangement(&[2, 3, 1])));
        assert_eq!(steps.take_drag(), None);
        assert!(matches!(steps.take(), Some(Step::Move(step)) if step.before == arrangement(&[1, 2, 3])));
        assert_eq!(steps.take(), None);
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
    fn takes_only_the_right_splits_apart() {
        // The first tab stays in its space, and the others move from another one.
        let step = |splits_before: &[Split], splits_now: &[Split]| {
            let mut before = arrangement(&[1, 2, 3, 4]);
            before.tabs[1..].iter_mut().for_each(|tab| tab.space = 5);
            before.splits = splits_before.to_vec();
            let mut now = arrangement(&[1, 2, 3, 4]);
            now.splits = splits_now.to_vec();
            let mut steps = Steps::default();
            steps.start_move(before);
            steps.finish_move(&now, 0);
            let Some(Step::Move(step)) = steps.take() else { panic!("there is no step") };
            step
        };
        let left = |step: &Move, splits: &[Split]| {
            let mut splits = splits.to_vec();
            step.leave_splits(&mut splits, |id| step.before.place(id).map(|place| place.space));
            splits
        };
        // The space of the split has become a folder.
        let kept = step(&[split(&[2, 3])], &[split(&[2, 3])]);
        assert!(kept.before.splits.is_empty());
        assert_eq!(left(&kept, &[split(&[2, 3])]), [split(&[2, 3])]);
        // The user has put the fourth next to the first one since.
        assert_eq!(left(&kept, &[split(&[2, 3]), split(&[1, 4])]), [split(&[2, 3])]);
        // The user has dragged two tabs next to the first one.
        let made = step(&[split(&[2, 4])], &[split(&[1, 2, 3])]);
        assert_eq!(made.before.splits, [split(&[2, 4])]);
        assert!(left(&made, &[split(&[1, 2, 3])]).is_empty());
    }

    #[test]
    fn leaves_folders_alone_that_are_new_since() {
        let mut before = arrangement(&[1]);
        before.folders = vec![folder(0, "Gone", None), folder(1, "Old", None)];
        // The user has removed the first and made the third. The others came without a step.
        let now = vec![folder(1, "New name", None), folder(2, "Made", None), folder(3, "In", Some(2)), folder(4, "In", Some(1))];
        let mut step = Move { before, next_folder: 3, ..Move::default() };
        let expected = [folder(0, "Gone", None), folder(1, "New name", None), folder(4, "In", Some(1)), folder(3, "In", None)];
        assert_eq!(step.folders(now), expected);
    }

    #[test]
    fn brings_back_spaces_that_it_has_removed() {
        let space = |id: SpaceId, key: &str| Space { key: key.into(), ..Space::new(id, format!("Space {id}")) };
        let mut before = arrangement(&[1, 2]);
        before.spaces = vec![space(0, "main"), space(5, "five"), space(6, "")];
        before.spaces[1].had_logins = true;
        before.spaces[1].shared_profile = Some(8);
        before.tabs[1].space = 5;
        before.folders = vec![Folder::new(1, 5, "In".into(), None)];
        let mut now = arrangement(&[1, 2]);
        now.spaces = vec![space(0, "main"), space(6, ""), space(7, "")];
        let step = || {
            let mut steps = Steps::default();
            steps.start_move(before.clone());
            steps.finish_move(&now, 2);
            assert!(steps.can_restore_profile(5) && steps.can_restore_profile(8));
            assert!(!steps.can_restore_profile(6));
            let Some(Step::Move(step)) = steps.take() else { panic!("there is no step") };
            step
        };
        let ids = |spaces: &[Space]| spaces.iter().map(|space| space.id).collect::<Vec<_>>();

        let (mut first, mut spaces) = (step(), now.spaces.clone());
        assert_eq!(first.new_spaces, [7]);
        assert_eq!(first.bring_back_spaces(&mut spaces), [5]);
        assert_eq!(ids(&spaces), [0, 5, 6, 7]);
        // Another device has given it back.
        let (mut second, mut spaces) = (step(), now.spaces.clone());
        spaces.push(space(9, "five"));
        assert!(second.bring_back_spaces(&mut spaces).is_empty());
        assert_eq!(ids(&spaces), [0, 6, 7, 9]);
        assert_eq!((second.before.tabs[1].space, second.before.folders[0].space), (9, 9));
    }

    #[test]
    fn keeps_a_page_that_was_pinned_since() {
        let home = |text: &str| Some(text.to_owned());
        let mut before = arrangement(&[1, 2, 3]);
        for tab in &mut before.tabs[..2] {
            (tab.pinned, tab.home) = (true, home("old"));
        }
        // The first one goes into a folder, the second one loses its pin, and the third one gets one.
        let mut now = before.clone();
        now.tabs[0].folder = Some(1);
        (now.tabs[1].pinned, now.tabs[1].home) = (false, None);
        (now.tabs[2].pinned, now.tabs[2].home) = (true, home("first"));
        let mut steps = Steps::default();
        steps.start_move(before);
        steps.finish_move(&now, 0);
        steps.rename_tab(2, 9);
        let Some(Step::Move(step)) = steps.take() else { panic!("there is no step") };
        let after = |id, now| step.home(step.before.place(id).unwrap(), now);
        assert_eq!(after(1, home("new")), home("new"));
        // Another device has removed the pin since.
        assert_eq!(after(1, None), home("old"));
        assert_eq!(after(9, home("new")), home("old"));
        assert_eq!(after(3, home("new")), None);
    }

    #[test]
    fn brings_a_tab_back_into_a_folder_that_was_gone() {
        let mut steps = Steps::default();
        // The second tab was in the folder, and is closed. Then the folder goes, and another tab moves.
        steps.add(Step::Close(vec![closed(2, None)]));
        let mut before = arrangement(&[1, 3]);
        before.folders = vec![folder(1, "Gone", None)];
        steps.start_move(before);
        steps.finish_move(&arrangement(&[1, 3]), 2);
        steps.start_move(arrangement(&[1, 3]));
        steps.finish_move(&arrangement(&[3, 1]), 2);

        assert_eq!(steps.take_closed(), Some(closed(2, None)));
        let place = TabPlace { id: 7, pinned: true, folder: Some(1), ..arrangement(&[7]).tabs.remove(0) };
        steps.miss_folder(1, place.clone());
        // One from a folder of another space does not belong there.
        steps.miss_folder(1, TabPlace { id: 8, space: 5, ..place.clone() });
        let Some(Step::Move(last)) = steps.take() else { panic!("there is no step") };
        assert_eq!(last.before, arrangement(&[1, 3]));
        let Some(Step::Move(removal)) = steps.take() else { panic!("there is no step") };
        assert_eq!((removal.before.place(7), removal.moved), (Some(&place), vec![7]));
        assert!(removal.before.tabs.iter().map(|tab| tab.id).eq([1, 7, 3]));
    }
}
