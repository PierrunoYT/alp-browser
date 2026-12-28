// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Which tabs are on screen together, and where.

use std::time::{Duration, Instant};

use tao::window::CursorIcon;

use crate::{
    App,
    platform::{self, Area},
    session::SpaceId,
    split::{self, Side, Split},
    tab::TabId,
};

/// Where dragged tabs would go if the user let go of them now.
struct Landing {
    next_to: TabId,
    side: Side,
    area: Area,
}

/// A part of the area for all pages, which starts here and has this size.
fn part(area: Area, stacked: bool, (start, size): (f64, f64)) -> Area {
    if stacked {
        Area { y: area.y + start, height: size, ..area }
    } else {
        Area { x: area.x + start, width: size, ..area }
    }
}

/// How long pages may tell late that they have had the keyboard, after Alp has given it to another one. Until then,
/// only the system knows which one really has it.
const FOCUS_REST: Duration = Duration::from_millis(300);

impl App {
    pub fn split_of(&self, id: TabId) -> Option<&Split> {
        self.splits.iter().find(|split| split.tabs.contains(&id))
    }

    /// The split of a tab if it is on screen. One with a favorite may belong to another space.
    pub fn shown_split(&self, id: TabId) -> Option<&Split> {
        let is_here = |id: &TabId| {
            let tab = self.position(*id).map(|index| &self.tabs[index]);
            tab.is_some_and(|tab| tab.favorite || tab.space == self.space)
        };
        self.split_of(id).filter(|split| !self.has_spaces() || split.tabs.iter().all(is_here))
    }

    /// The tab behind the page that the user has a look at.
    pub fn behind_peek(&self) -> Option<usize> {
        self.position(self.tabs.get(self.active)?.peek_of?)
    }

    /// The tab that another one can go next to: the active one, or the one behind the page that the user has a
    /// look at.
    pub fn split_base(&self) -> TabId {
        self.tabs[self.behind_peek().unwrap_or(self.active)].id
    }

    /// The tabs on screen as indices of `tabs`: the active one and those of its split. A page that the user has a
    /// look at comes last, after those behind it. One in fullscreen is alone.
    pub fn on_screen(&self) -> Vec<usize> {
        if self.page_fullscreen {
            return vec![self.active];
        }
        let behind = self.behind_peek();
        let main = behind.unwrap_or(self.active);
        let mut tabs = match self.shown_split(self.tabs[main].id) {
            Some(split) => split.tabs.iter().filter_map(|id| self.position(*id)).collect(),
            None => vec![main],
        };
        tabs.extend(behind.map(|_| self.active));
        tabs
    }

    /// Shows the pages next to the active one after that was alone, as in fullscreen. They may sleep, or may not have
    /// loaded since the start.
    pub fn show_beside(&mut self) -> wry::Result<()> {
        let on_screen = self.on_screen();
        let is_new = on_screen.iter().any(|index| self.tabs[*index].page.is_none());
        let has_keyboard = !self.shell_focused.get();
        for index in on_screen {
            self.wake(index)?;
        }
        self.show_pages()?;
        // A new page takes the keyboard.
        if !is_new {
            Ok(())
        } else if has_keyboard {
            self.focus_page()
        } else {
            // What it tells of that comes late, and must not count as a click of the user.
            self.focused_at.set(Instant::now());
            self.focus_webview(&self.factory.shell)
        }
    }

    /// Goes on in another tab that is on screen, as the user has clicked it.
    pub fn page_focused(&mut self, id: TabId) -> wry::Result<()> {
        // If the active page tells after another one, that one was only late.
        self.late_focus.set(None);
        if self.position(id) == Some(self.active) {
            return Ok(());
        }
        let due = self.focused_at.get() + FOCUS_REST;
        if Instant::now() < due {
            // The user may also have clicked it right away, so `follow_late_focus` looks again.
            self.late_focus.set(Some((id, due)));
            return Ok(());
        }
        self.go_on_in(id)
    }

    fn go_on_in(&mut self, id: TabId) -> wry::Result<()> {
        let Some(index) = self.position(id) else { return Ok(()) };
        if index == self.active || self.panel.is_some() || !self.on_screen().contains(&index) {
            return Ok(());
        }
        if self.behind_peek().is_some() {
            // This also closes the page in front.
            return self.select(index);
        }
        self.go_to(index);
        self.render()
    }

    /// Goes to the page that has told of the keyboard too early to be sure. Returns when to call this again.
    pub fn follow_late_focus(&mut self) -> wry::Result<Option<Instant>> {
        match self.late_focus.get() {
            Some((_, due)) if Instant::now() < due => Ok(Some(due)),
            _ => self.settle_focus().map(|()| None),
        }
    }

    /// Does the same at once, as what the user does next is for the page that has the keyboard.
    pub fn settle_focus(&mut self) -> wry::Result<()> {
        let Some((id, _)) = self.late_focus.take() else { return Ok(()) };
        let has_focus = self.position(id).is_some_and(|index| platform::has_focus(self.tabs[index].webview()));
        if has_focus { self.go_on_in(id) } else { Ok(()) }
    }

    /// Whether another tab fits next to the active one. Tells the user if not.
    pub fn has_room_to_split(&self) -> wry::Result<bool> {
        let split = self.shown_split(self.split_base());
        let is_full = split.is_some_and(|split| split.tabs.len() == split::MAX_TABS);
        if is_full {
            self.notify("There is no room for another tab in this split view")?;
        }
        Ok(!is_full)
    }

    /// Shows a tab next to another one, and goes there.
    pub fn split(&mut self, first: TabId, id: TabId, side: Side) -> wry::Result<()> {
        match self.position(id) {
            Some(index) if self.shown_split(first).is_some_and(|split| split.tabs.contains(&id)) => self.select(index),
            _ => self.split_all(first, &[id], side),
        }
    }

    /// Shows tabs next to another one, and goes to the first of them.
    fn split_all(&mut self, first: TabId, ids: &[TabId], side: Side) -> wry::Result<()> {
        // The user may have closed some meanwhile.
        let ids: Vec<TabId> = ids.iter().copied().filter(|id| *id != first && self.position(*id).is_some()).collect();
        match self.split_around(first).with(&ids, first, side) {
            Some(split) => self.show_split(split, first, &ids),
            None => Ok(()),
        }
    }

    /// Shows a split, and goes to the first of the tabs that are new next to this one. Undoing this is one step if some
    /// of them come from another space.
    pub fn show_split(&mut self, split: Split, first: TabId, added: &[TabId]) -> wry::Result<()> {
        let Some(space) = self.space_beside(first) else { return Ok(()) };
        let is_elsewhere = |index: usize| !self.tabs[index].favorite && self.tabs[index].space != space;
        let moves = added.iter().filter_map(|id| self.position(*id)).any(is_elsewhere);
        if moves {
            // Already now, as a tab gets another ID when it moves to other logins.
            self.steps.start_move(self.arrangement());
        }
        let shown = self.put_into_split(split, space, added);
        if moves {
            self.steps.finish_move(&self.arrangement(), self.next_folder);
        }
        shown
    }

    /// The space of the tabs next to this one.
    fn space_beside(&self, id: TabId) -> Option<SpaceId> {
        let tab = &self.tabs[self.position(id)?];
        Some(if tab.favorite { self.space } else { tab.space })
    }

    /// Warns if some of these tabs move to other logins when they go next to that one.
    pub fn split_warning(&self, first: TabId, ids: &[TabId]) -> &'static str {
        let Some(space) = self.space_beside(first) else { return "" };
        let tabs = ids.iter().filter_map(|id| self.position(*id)).map(|index| &self.tabs[index]);
        let mut warnings = tabs.filter(|tab| !tab.favorite).map(|tab| self.logins_warning(tab.space, Some(space)));
        warnings.find(|warning| !warning.is_empty()).unwrap_or_default()
    }

    fn put_into_split(&mut self, split: Split, space: SpaceId, added: &[TabId]) -> wry::Result<()> {
        // A favorite leaves the split that it has in another space.
        split.tabs.iter().for_each(|id| self.leave_split(*id));
        self.splits.push(split);
        let places: Vec<usize> = added.iter().filter_map(|id| self.position(*id)).collect();
        for index in &places {
            let tab = &mut self.tabs[*index];
            if !tab.favorite && tab.space != space {
                tab.space = space;
                tab.folder = None;
            }
            self.use_logins_of_space(*index)?;
        }
        self.select(places[0])
    }

    /// The split of a tab if it is on screen, or one with nothing else.
    fn split_around(&self, id: TabId) -> Split {
        self.shown_split(id).cloned().unwrap_or_else(|| Split::new(vec![id], false, Vec::new()))
    }

    /// Turns a place in the window into one in the area for pages, if it is there.
    fn place_on_page(&self, (x, y): (f64, f64)) -> Option<(f64, f64)> {
        let area = self.page_area();
        let (x, y) = (x - area.x, y - area.y);
        ((0.0..area.width).contains(&x) && (0.0..area.height).contains(&y)).then_some((x, y))
    }

    /// Where these tabs go if the user lets go of them at this place of the window.
    fn landing(&self, ids: &[TabId], at: (f64, f64)) -> Option<Landing> {
        let place = self.place_on_page(at).filter(|_| self.panel.is_none() && self.command_bar.is_none())?;
        let area = self.page_area();
        let split = self.split_around(self.split_base());
        let (next_to, side) = split.side_at(place, (area.width, area.height));
        let split = split.with(ids, next_to, side)?;
        let added: Vec<TabId> = ids.iter().copied().filter(|id| *id != next_to).collect();
        let whole = if split.stacked { area.height } else { area.width };
        Some(Landing { next_to, side, area: part(area, split.stacked, split.part_of(&added, whole)) })
    }

    /// Shows where dragged tabs would go, which the page of the command bar does in front of the others. Without a
    /// place, the mouse is back at the tabs.
    pub fn drag_over(&mut self, ids: &[TabId], at: Option<(f64, f64)>) -> wry::Result<()> {
        // On its way to the page, the mouse may have moved them.
        self.undo_drag()?;
        let Some(Landing { next_to, area, .. }) = at.and_then(|at| self.landing(ids, at)) else {
            return self.hide_landing();
        };
        let landing = Some((area, self.split_warning(next_to, ids)));
        if self.landing == landing {
            return Ok(());
        }
        self.landing = landing;
        let factory = self.factory.clone();
        let (bar, is_new) = factory.command_bar()?;
        if is_new {
            // WebView2 has given the new page the keyboard, but Escape has to arrive at the tabs.
            self.focus_webview(&factory.shell)?;
        }
        self.layout()?;
        // A new page asks for this itself, through `Command::BarReady`.
        self.fill_landing()?;
        bar.set_visible(true)
    }

    /// Says what happens where the dragged tabs would go.
    pub fn fill_landing(&self) -> wry::Result<()> {
        match (self.landing, self.factory.command_bar.get()) {
            (Some((_, warning)), Some(bar)) => {
                bar.evaluate_script(&format!("window.showLanding?.('Split view{warning}')"))
            }
            _ => Ok(()),
        }
    }

    pub fn hide_landing(&mut self) -> wry::Result<()> {
        match self.factory.command_bar.get() {
            Some(bar) if self.landing.take().is_some() => bar.set_visible(false),
            _ => Ok(()),
        }
    }

    /// Ends dragging tabs, over the page if there is a place.
    pub fn drop_tabs(&mut self, ids: &[TabId], at: Option<(f64, f64)>) -> wry::Result<()> {
        self.steps.end_drag();
        self.hide_landing()?;
        let landing = at.and_then(|at| self.landing(ids, at));
        if let Some(Landing { next_to, side, .. }) = landing {
            return self.split_all(next_to, ids, side);
        }
        if at.and_then(|at| self.place_on_page(at)).is_some() {
            // Nothing happens to a tab above its own page.
            let split = self.split_around(self.split_base());
            if ids.iter().any(|id| !split.tabs.contains(id)) {
                self.notify("There is no room for more tabs in this split view")?;
            }
            return self.focus_page();
        }
        match ids {
            [id] => self.position(*id).map_or(Ok(()), |index| self.select(index)),
            _ => Ok(()),
        }
    }

    pub fn cancel_drag(&mut self) -> wry::Result<()> {
        self.undo_drag()?;
        self.hide_landing()?;
        self.focus_page()
    }

    /// Takes a tab out of its split. One tab alone is none anymore.
    pub fn leave_split(&mut self, id: TabId) {
        split::leave(&mut self.splits, id);
    }

    /// Whether a tab shares the window with one of another space than this.
    pub fn has_split_outside(&self, id: TabId, space: SpaceId) -> bool {
        let is_outside = |other: &TabId| {
            let other = self.position(*other).map(|index| &self.tabs[index]);
            other.is_some_and(|other| !other.favorite && other.space != space)
        };
        self.split_of(id).is_some_and(|split| split.tabs.iter().any(is_outside))
    }

    /// Brings a split back with those of its tabs that can still be together.
    pub fn bring_back_split(&mut self, mut split: Split) {
        let tab = |id: &TabId| self.position(*id).map(|index| &self.tabs[index]);
        let space = split.tabs.iter().filter_map(tab).find(|tab| !tab.favorite).map(|tab| tab.space);
        let fits = |id: &TabId| tab(id).is_some_and(|tab| tab.favorite || Some(tab.space) == space);
        let others: Vec<TabId> = split.tabs.iter().copied().filter(|id| !fits(id)).collect();
        others.into_iter().for_each(|id| split.remove(id));
        split::bring_back(&mut self.splits, split);
    }

    /// Changes the split on screen, if there is one. Gets the place of the active tab there, too.
    pub fn change_split(&mut self, change: impl FnOnce(&mut Split, usize)) -> wry::Result<()> {
        let id = self.split_base();
        if self.shown_split(id).is_none() {
            return Ok(());
        }
        let split = self.splits.iter_mut().find_map(|split| {
            let place = split.tabs.iter().position(|tab| *tab == id)?;
            Some((split, place))
        });
        if let Some((split, place)) = split {
            change(split, place);
        }
        self.layout()
    }

    /// The gap of the split on screen that is under the mouse, as the place of the tab before it.
    pub fn gap_at_mouse(&self) -> Option<usize> {
        let split = self.shown_split(self.split_base()).filter(|_| self.panel.is_none() && !self.page_fullscreen)?;
        let area = self.page_area();
        let (x, y) = (self.mouse.0 - area.x, self.mouse.1 - area.y);
        let (at, across, whole, other) =
            if split.stacked { (y, x, area.height, area.width) } else { (x, y, area.width, area.height) };
        split.gap_at(at, whole).filter(|_| (0.0..=other).contains(&across))
    }

    pub fn mouse_moved(&mut self) -> wry::Result<()> {
        if let Some(gap) = self.dragged_gap {
            let (area, mouse) = (self.page_area(), self.mouse);
            return self.change_split(|split, _| {
                let (to, whole) =
                    if split.stacked { (mouse.1 - area.y, area.height) } else { (mouse.0 - area.x, area.width) };
                split.move_gap(gap, to, whole);
            });
        }
        let stacked = self.shown_split(self.split_base()).is_some_and(|split| split.stacked);
        self.factory.window.set_cursor_icon(match self.gap_at_mouse() {
            Some(_) if stacked => CursorIcon::RowResize,
            Some(_) => CursorIcon::ColResize,
            None => CursorIcon::Default,
        });
        Ok(())
    }

    /// Where the tabs on screen go in this part of the window.
    pub fn divide(&self, area: Area) -> Vec<(usize, Area)> {
        let mut tabs = self.on_screen();
        let behind = self.behind_peek().filter(|_| tabs.len() > 1);
        let front = behind.and_then(|_| tabs.pop()).map(|index| {
            let (x, y) = ((area.width * 0.07).max(24.0).round(), (area.height * 0.05).max(16.0).round());
            let (width, height) = ((area.width - 2.0 * x).max(0.0), (area.height - 2.0 * y).max(0.0));
            (index, Area { x: area.x + x, y: area.y + y, width, height })
        });
        let main = behind.unwrap_or(self.active);
        // A page in fullscreen is alone.
        let split = self.shown_split(self.tabs[main].id).filter(|split| split.tabs.len() == tabs.len());
        let Some(split) = split else {
            return tabs.into_iter().map(|index| (index, area)).chain(front).collect();
        };
        let parts = split.parts(if split.stacked { area.height } else { area.width });
        let parts = parts.into_iter().map(|place| part(area, split.stacked, place));
        tabs.into_iter().zip(parts).chain(front).collect()
    }
}
