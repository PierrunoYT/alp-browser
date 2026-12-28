// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Other windows, which are processes of their own, and moving tabs to them.

use std::{
    io,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[cfg(not(target_os = "linux"))]
use crate::platform;
use crate::{
    App, UserEvent,
    launch::{self, Kind},
    placement::Place,
    tab::TabId,
};

/// How often to look whether the other window has opened a page.
const WORKER_CHECK: Duration = Duration::from_millis(100);

/// How long after the window has opened a link can be the one that has started Alp.
#[cfg(target_os = "macos")]
const FIRST_LINK: Duration = Duration::from_secs(2);

/// A tab that stays here until another window has opened its page.
pub struct Moving {
    pub tab: TabId,
    url: String,
    worker: JoinHandle<io::Result<()>>,
}

impl App {
    /// Whether this is a further window next to the main one, but not a small one.
    pub fn is_another(&self) -> bool {
        self.kind() == Kind::Another
    }

    pub fn kind(&self) -> Kind {
        if self.private {
            Kind::Private
        } else if self.small {
            Kind::Small
        } else if self.session.is_some() {
            Kind::Main
        } else {
            Kind::Another
        }
    }

    /// Where this window is, or where it goes back to, so that the next one opens there.
    fn place_for_next(&self) -> Option<Place> {
        self.place().or(Some(Place { position: self.placement.position, size: self.placement.size }))
    }

    pub fn open_window(&self, kind: Kind) -> wry::Result<()> {
        #[cfg(windows)]
        platform::allow_others_to_focus();
        if let Err(error) = launch::open_window(kind, self.place_for_next()) {
            eprintln!("alp: cannot open a window: {error}");
            self.notify("Could not open a new window")?;
        }
        Ok(())
    }

    /// Whether a tab can go to another window. It moves by its address, so a pinned one would lose its pin.
    pub fn can_move(&self, index: usize) -> bool {
        let tab = &self.tabs[index];
        !tab.pinned && tab.save().is_some_and(|tab| !tab.url.is_empty())
    }

    /// Whether a tab can go to a new window. The only one would just leave an empty window behind.
    pub fn can_move_to_new(&self, index: usize) -> bool {
        self.can_move(index) && self.tabs.iter().filter(|tab| tab.peek_of.is_none()).count() > 1
    }

    /// Whether this window has tabs that can go to the main one. Those of a private window must not.
    pub fn can_move_to_main(&self) -> bool {
        matches!(self.kind(), Kind::Another | Kind::Small)
    }

    pub fn move_to_new_window(&mut self, index: usize) -> wry::Result<()> {
        if !self.can_move_to_new(index) {
            return Ok(());
        }
        if self.logins_of(self.tabs[index].space).is_some() {
            return self.notify("This space has its own logins, which only this window can use");
        }
        let (kind, beside) = (if self.private { Kind::Private } else { Kind::Another }, self.place_for_next());
        self.start_moving(index, move |url| launch::move_to_window(kind, beside, url));
        Ok(())
    }

    pub fn move_to_main(&mut self, index: usize) {
        if self.can_move_to_main() && self.can_move(index) {
            self.start_moving(index, launch::move_to_main);
        }
    }

    fn start_moving(&mut self, index: usize, open: impl FnOnce(&str) -> io::Result<()> + Send + 'static) {
        let id = self.tabs[index].id;
        let Some(url) = self.tabs[index].save().map(|tab| tab.url) else { return };
        if self.moving.iter().any(|moving| moving.tab == id) {
            return;
        }
        #[cfg(windows)]
        platform::allow_others_to_focus();
        let address = url.clone();
        self.moving.push(Moving { tab: id, url, worker: thread::spawn(move || open(&address)) });
    }

    /// Closes the tabs that other windows have opened by now. Returns when to call this again.
    pub fn update_moving(&mut self) -> wry::Result<Option<Instant>> {
        let (done, moving) = std::mem::take(&mut self.moving).into_iter().partition(|one| one.worker.is_finished());
        self.moving = moving;
        for Moving { tab, url, worker } in done {
            if let Err(error) = worker.join().unwrap_or_else(|_| Err(io::Error::other("the worker has crashed"))) {
                eprintln!("alp: cannot move a tab: {error}");
                self.notify("Could not open the page in another window, so the tab stays here")?;
                continue;
            }
            // The user may have gone on to another page meanwhile, or have pinned the tab.
            let is_same = |index| self.can_move(index) && self.tabs[index].save().is_some_and(|tab| tab.url == url);
            if self.position(tab).is_some_and(is_same) {
                // The last one closes the window.
                let _ = self.factory.proxy.send_event(UserEvent::Closed(tab));
            }
        }
        Ok((!self.moving.is_empty()).then(|| Instant::now() + WORKER_CHECK))
    }

    /// Opens links of other programs. macOS gives them to any window of Alp.
    #[cfg(target_os = "macos")]
    pub fn open_links(&mut self, links: Vec<String>) -> wry::Result<()> {
        // A link that starts Alp arrives right after the window has opened, and belongs there.
        let is_first = self.opened_at.elapsed() < FIRST_LINK;
        let opens_small =
            || platform::profile_dir().is_some_and(|profile| launch::opens_small(&profile, &links));
        if self.session.is_none() || !is_first && opens_small() {
            // The new Alp becomes the small window. Otherwise, it finds the main window, or becomes that.
            match launch::open_links(&links) {
                Ok(()) => return Ok(()),
                Err(error) => eprintln!("alp: cannot open links in another window: {error}"),
            }
        }
        self.open_from_others(&links).map(|_| ())
    }
}
