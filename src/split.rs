// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Tabs that are on screen together, and how they share the room.

use serde::Deserialize;

use crate::TabId;

/// How many tabs can be on screen together.
pub const MAX_TABS: usize = 4;
/// The logical pixels between them.
pub const GAP: f64 = 6.0;
/// The least width or height that a tab can get with the mouse.
const MIN_PART: f64 = 120.0;

/// Where a tab goes next to another one.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Side {
    Left,
    Right,
    Above,
    Below,
}

impl Side {
    fn is_stacked(self) -> bool {
        matches!(self, Self::Above | Self::Below)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Split {
    pub tabs: Vec<TabId>,
    /// Whether they are above each other rather than side by side.
    pub stacked: bool,
    /// How much of the room each tab has, compared to the others.
    pub shares: Vec<f64>,
}

impl Split {
    /// Uses the shares only if they fit the tabs.
    pub fn new(tabs: Vec<TabId>, stacked: bool, shares: Vec<f64>) -> Self {
        let is_valid = shares.len() == tabs.len() && shares.iter().all(|share| share.is_finite() && *share > 0.0);
        let shares = if is_valid { shares } else { vec![1.0; tabs.len()] };
        Self { tabs, stacked, shares }
    }

    /// Puts a tab next to another one. It gets as much room as the others have on average.
    pub fn insert(&mut self, id: TabId, next_to: TabId, side: Side) {
        let place = self.tabs.iter().position(|tab| *tab == next_to).unwrap_or_default();
        let place = if matches!(side, Side::Left | Side::Above) { place } else { place + 1 };
        let share = self.shares.iter().sum::<f64>() / self.shares.len() as f64;
        self.tabs.insert(place, id);
        self.shares.insert(place, share);
        self.stacked = side.is_stacked();
    }

    /// This split with these tabs next to one of its own, in this order. Those that are in it already only move.
    /// Returns `None` if there is no room, or nothing to add.
    pub fn with(&self, ids: &[TabId], mut next_to: TabId, mut side: Side) -> Option<Self> {
        let ids: Vec<TabId> = ids.iter().copied().filter(|id| *id != next_to).collect();
        let mut split = self.clone();
        ids.iter().for_each(|id| split.remove(*id));
        if ids.is_empty() || split.tabs.len() + ids.len() > MAX_TABS {
            return None;
        }
        for id in ids {
            split.insert(id, next_to, side);
            // The others follow this one.
            (next_to, side) = (id, if side.is_stacked() { Side::Below } else { Side::Right });
        }
        // Tabs that have not moved keep their room.
        let is_same = (&split.tabs, split.stacked) == (&self.tabs, self.stacked);
        Some(if is_same { self.clone() } else { split })
    }

    /// The tab at this place, and which of its sides is the nearest. If there are several tabs, the user has to go
    /// closer to a side that turns all of them.
    pub fn side_at(&self, (x, y): (f64, f64), (width, height): (f64, f64)) -> (TabId, Side) {
        let (at, whole) = if self.stacked { (y, height) } else { (x, width) };
        let parts = self.parts(whole);
        let place = parts.iter().rposition(|(start, _)| *start <= at).unwrap_or_default();
        let (start, size) = parts[place];
        let along = ((at - start) / size.max(1.0)).min(1.0);
        let (x, y) = if self.stacked { (x / width.max(1.0), along) } else { (along, y / height.max(1.0)) };
        let distance = |side: Side, distance: f64| {
            let turns = self.tabs.len() > 1 && side.is_stacked() != self.stacked;
            (side, if turns { 2.0 * distance } else { distance })
        };
        let sides = [
            distance(Side::Left, x),
            distance(Side::Right, 1.0 - x),
            distance(Side::Above, y),
            distance(Side::Below, 1.0 - y),
        ];
        let (side, _) = sides.into_iter().min_by(|(_, one), (_, two)| one.total_cmp(two)).expect("there are four");
        (self.tabs[place], side)
    }

    /// Where the first of these tabs starts, and how much room it has together with the others.
    pub fn part_of(&self, ids: &[TabId], whole: f64) -> (f64, f64) {
        let parts = self.tabs.iter().zip(self.parts(whole)).filter(|(id, _)| ids.contains(id));
        let edges = parts.map(|(_, (start, size))| (start, start + size));
        let (start, end) = edges.reduce(|(start, _), (_, end)| (start, end)).unwrap_or_default();
        (start, end - start)
    }

    pub fn remove(&mut self, id: TabId) {
        if let Some(place) = self.tabs.iter().position(|tab| *tab == id) {
            self.tabs.remove(place);
            self.shares.remove(place);
        }
    }

    /// Notes that a tab has another ID now.
    pub fn rename(&mut self, old: TabId, id: TabId) {
        self.tabs.iter_mut().filter(|tab| **tab == old).for_each(|tab| *tab = id);
    }

    /// Lets the tab at this place change with the one before or behind it.
    pub fn move_tab(&mut self, place: usize, backwards: bool) {
        let other = if backwards { place.checked_sub(1) } else { Some(place + 1) };
        if let Some(other) = other.filter(|other| *other < self.tabs.len()) {
            self.tabs.swap(place, other);
            self.shares.swap(place, other);
        }
    }

    /// Gives the tab at this place more or less room, from a tenth to four fifths of it.
    pub fn resize(&mut self, place: usize, larger: bool) {
        let others = self.shares.iter().sum::<f64>() - self.shares[place];
        let share = self.shares[place] * if larger { 1.25 } else { 0.8 };
        self.shares[place] = share.clamp(others / 9.0, others * 4.0);
    }

    /// Where each tab starts and how long it is, if they have this much room together.
    pub fn parts(&self, whole: f64) -> Vec<(f64, f64)> {
        let room = (whole - GAP * (self.tabs.len() - 1) as f64).max(0.0);
        let sum: f64 = self.shares.iter().sum();
        let mut start = 0.0;
        self.shares
            .iter()
            .map(|share| {
                let part = (start, room * share / sum);
                start += part.1 + GAP;
                part
            })
            .collect()
    }

    /// The gap here, as the place of the tab before it. A pixel next to it counts, too.
    pub fn gap_at(&self, at: f64, whole: f64) -> Option<usize> {
        let parts = self.parts(whole);
        let is_here = |(start, size): &(f64, f64)| {
            let end = start + size;
            (end - 1.0..=end + GAP + 1.0).contains(&at)
        };
        parts[..parts.len() - 1].iter().position(is_here)
    }

    /// Moves the middle of the gap behind the tab at this place. Both sides keep enough room.
    pub fn move_gap(&mut self, place: usize, to: f64, whole: f64) {
        let parts = self.parts(whole);
        let (Some((start, first)), Some((_, second))) = (parts.get(place), parts.get(place + 1)) else { return };
        let both = first + second;
        if both <= 2.0 * MIN_PART {
            return;
        }
        let part = ((to - GAP / 2.0 - start) / both).clamp(MIN_PART / both, 1.0 - MIN_PART / both);
        let shares = self.shares[place] + self.shares[place + 1];
        self.shares[place] = shares * part;
        self.shares[place + 1] = shares * (1.0 - part);
    }
}

/// Takes a tab out of its split. One tab alone is none anymore.
pub fn leave(splits: &mut Vec<Split>, id: TabId) {
    splits.iter_mut().for_each(|split| split.remove(id));
    splits.retain(|split| split.tabs.len() > 1);
}

/// Brings a split back in place of what is left of it. Tabs that share the window with others since then stay there.
pub fn bring_back(splits: &mut Vec<Split>, mut split: Split) {
    let is_elsewhere = |id: &TabId| {
        let now = splits.iter().find(|now| now.tabs.contains(id));
        now.is_some_and(|now| now.tabs.iter().any(|tab| !split.tabs.contains(tab)))
    };
    let elsewhere: Vec<TabId> = split.tabs.iter().copied().filter(is_elsewhere).collect();
    elsewhere.into_iter().for_each(|id| split.remove(id));
    if split.tabs.len() > 1 {
        split.tabs.iter().for_each(|id| leave(splits, *id));
        splits.push(split);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sizes(split: &Split, whole: f64) -> Vec<i64> {
        split.parts(whole).iter().map(|(_, size)| size.round() as i64).collect()
    }

    #[test]
    fn puts_tabs_on_the_side_that_the_user_chose() {
        let mut split = Split::new(vec![1], false, Vec::new());
        split.insert(2, 1, Side::Right);
        split.insert(3, 1, Side::Left);
        split.insert(4, 1, Side::Right);
        assert_eq!((&*split.tabs, split.stacked), (&[3, 1, 4, 2][..], false));
        assert_eq!(sizes(&split, 418.0), [100; 4]);
        split.remove(1);
        split.insert(5, 2, Side::Below);
        assert_eq!((&*split.tabs, split.stacked), (&[3, 4, 2, 5][..], true));
        split.move_tab(3, false);
        split.move_tab(0, true);
        split.move_tab(1, true);
        assert_eq!(split.tabs, [4, 3, 2, 5]);
    }

    #[test]
    fn finds_the_side_where_a_tab_lands() {
        let size = (906.0, 600.0);
        let alone = Split::new(vec![1], false, Vec::new());
        for (place, side) in [
            ((100.0, 300.0), Side::Left),
            ((800.0, 300.0), Side::Right),
            ((450.0, 50.0), Side::Above),
            ((450.0, 550.0), Side::Below),
        ] {
            assert_eq!(alone.side_at(place, size), (1, side));
        }
        let two = Split::new(vec![1, 2], false, Vec::new());
        assert_eq!(two.side_at((10.0, 300.0), size), (1, Side::Left));
        assert_eq!(two.side_at((400.0, 300.0), size), (1, Side::Right));
        // In the gap, and close to the top.
        assert_eq!(two.side_at((453.0, 300.0), size), (1, Side::Right));
        assert_eq!(two.side_at((700.0, 180.0), size), (2, Side::Right));
        assert_eq!(two.side_at((680.0, 20.0), size), (2, Side::Above));
        let stacked = Split::new(vec![1, 2], true, Vec::new());
        assert_eq!(stacked.side_at((450.0, 590.0), size), (2, Side::Below));
        assert_eq!(stacked.side_at((10.0, 450.0), size), (2, Side::Left));
    }

    #[test]
    fn adds_several_tabs_in_their_order() {
        let split = Split::new(vec![1, 2], false, vec![1.0, 3.0]);
        let tabs = |ids: &[TabId], next_to, side| split.with(ids, next_to, side).map(|split| split.tabs);
        assert_eq!(tabs(&[3, 4], 2, Side::Left), Some(vec![1, 3, 4, 2]));
        assert_eq!(tabs(&[3, 4], 1, Side::Right), Some(vec![1, 3, 4, 2]));
        assert_eq!(tabs(&[3, 4, 5], 1, Side::Right), None);
        // Those in the split move, and the one next to them stays.
        assert_eq!(tabs(&[1, 2, 3], 1, Side::Left), Some(vec![2, 3, 1]));
        assert_eq!(tabs(&[1], 1, Side::Left), None);
        assert_eq!(split.with(&[2], 1, Side::Right), Some(split.clone()));
        let turned = split.with(&[2], 1, Side::Above).unwrap();
        assert_eq!((&*turned.tabs, turned.stacked), (&[2, 1][..], true));
        let three = split.with(&[3, 4], 1, Side::Right).unwrap();
        assert_eq!(three.part_of(&[3, 4], 818.0), (106.0, 406.0));
    }

    #[test]
    fn moves_a_gap_without_changing_the_other_tabs() {
        let mut split = Split::new(vec![1, 2, 3], false, Vec::new());
        let whole = 912.0;
        assert_eq!((split.gap_at(303.0, whole), split.gap_at(609.0, whole)), (Some(0), Some(1)));
        assert_eq!((split.gap_at(290.0, whole), split.gap_at(911.0, whole)), (None, None));
        split.move_gap(0, 203.0, whole);
        assert_eq!(sizes(&split, whole), [200, 400, 300]);
        assert_eq!(split.gap_at(203.0, whole), Some(0));
        // Nobody disappears.
        split.move_gap(0, -50.0, whole);
        assert_eq!(sizes(&split, whole), [120, 480, 300]);
        split.move_gap(2, 500.0, whole);
        assert_eq!(sizes(&split, whole), [120, 480, 300]);
        // Not even with little room.
        split.move_gap(0, 10.0, 300.0);
        assert_eq!(sizes(&split, whole), [120, 480, 300]);
    }

    #[test]
    fn brings_a_split_back() {
        let split = |ids: &[TabId], stacked| Split::new(ids.to_vec(), stacked, (1..=ids.len()).map(|share| share as f64).collect());
        // Two of three were left, or none.
        for left in [vec![Split::new(vec![1, 2], false, Vec::new())], Vec::new()] {
            let mut splits = left;
            splits.push(split(&[8, 9], false));
            bring_back(&mut splits, split(&[1, 2, 3], true));
            assert_eq!(splits, [split(&[8, 9], false), split(&[1, 2, 3], true)]);
        }
        // The first one has gone to another tab since.
        let mut splits = vec![split(&[1, 8], false)];
        bring_back(&mut splits, split(&[1, 2], false));
        assert_eq!(splits, [split(&[1, 8], false)]);
        bring_back(&mut splits, split(&[1, 2, 3], true));
        assert_eq!((splits.len(), &*splits[1].tabs, &*splits[1].shares), (2, &[2, 3][..], &[2.0, 3.0][..]));
    }

    #[test]
    fn keeps_some_room_for_everybody() {
        let mut split = Split::new(vec![1, 2], false, vec![1.0, f64::NAN]);
        assert_eq!(split.shares, [1.0, 1.0]);
        (0..20).for_each(|_| split.resize(0, true));
        assert_eq!(sizes(&split, 1006.0), [800, 200]);
        (0..40).for_each(|_| split.resize(0, false));
        assert_eq!(sizes(&split, 1006.0), [100, 900]);
    }
}
