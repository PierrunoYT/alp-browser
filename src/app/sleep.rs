// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Letting tabs sleep that nobody looks at, so that they give back their memory. WebView2 stops their pages, which go
//! on as they were. WebKit cannot do that, so the page goes there, and loads again with the history of its tab.

use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::{
    App, UserEvent, downloads, platform,
    shell::unread,
    tab::{Page, TabId},
    unix_time,
};

/// A function that tells what speaks against letting a page sleep, or closing it.
const SCRIPT: &str = include_str!("../sleep.js");
/// Remembers what the user has used in a page, for `SCRIPT`.
const WATCHER: &str = include_str!("../used.js");
/// How often to look for tabs that can sleep.
const SLEEP_CHECK: Duration = Duration::from_secs(60);

/// What a page says about itself. Without an answer that makes sense, it stays awake.
#[derive(Deserialize)]
pub struct Answer {
    /// Whether it could still use the page that has opened it, as sign-in popups do.
    pub opener: bool,
    /// Whether it has input of the user, or a call.
    pub busy: bool,
}

/// The question for a page. A strict one also counts what the user has not heard to its end.
fn question(strict: bool) -> String {
    format!("({})({strict})", SCRIPT.trim_end())
}

/// Asks a page what speaks against closing it. Without an answer that makes sense, nothing happens, so it stays.
pub fn ask_what_it_needs(page: &Page, done: impl Fn(Answer) + 'static) -> wry::Result<()> {
    platform::run_script(&page.webview, &question(false), false, move |answer| {
        if let Ok(answer) = serde_json::from_str(&answer) {
            done(answer);
        }
    })
}

/// What Alp itself knows about a tab.
#[derive(Clone, Copy, Debug)]
struct Use {
    /// How long it was out of sight, in seconds.
    unused: u64,
    on_screen: bool,
    is_website: bool,
    loading: bool,
    /// Whether it plays something, has a player in the sidebar, or uses the camera or microphone.
    plays: bool,
    /// Whether it may tell of new messages.
    tells: bool,
}

impl Use {
    /// Whether the user has not needed the tab for that many minutes.
    fn is_over(self, minutes: u32) -> bool {
        !self.on_screen && self.unused >= u64::from(minutes) * 60
    }

    fn can_sleep(self, minutes: u32) -> bool {
        self.is_over(minutes) && self.is_website && !self.loading && !self.plays && !self.tells
    }
}

impl App {
    fn use_of(&self, index: usize, on_screen: &[usize]) -> Use {
        let tab = &self.tabs[index];
        Use {
            unused: unix_time().saturating_sub(tab.used),
            on_screen: on_screen.contains(&index),
            is_website: tab.lasting_url().is_some_and(|url| url.starts_with("http")),
            loading: tab.loading || tab.pending.is_some(),
            plays: tab.playing || tab.is_recording() || self.has_player(tab.id),
            // Favorites are for mail and chats, which could not tell of the first new message either.
            tells: tab.favorite || tab.pinned && unread(&tab.title).is_some(),
        }
    }

    /// Makes a new page remember what the user uses in it.
    pub fn watch_use(&self, index: usize) -> wry::Result<()> {
        let Some(page) = &self.tabs[index].page else { return Ok(()) };
        platform::run_script(&page.webview, WATCHER.trim_end(), false, |_| ())
    }

    /// Asks the pages of unused tabs whether they can sleep. Returns when to call this again.
    pub fn let_tabs_sleep(&mut self) -> wry::Result<Option<Instant>> {
        let Some(minutes) = self.settings.get().sleep_after else { return Ok(None) };
        let now = Instant::now();
        let on_screen = self.on_screen();
        let is_awake = |index: &usize| {
            !on_screen.contains(index) && self.tabs[*index].page.is_some() && !self.tabs[*index].sleeping
        };
        let awake: Vec<usize> = (0..self.tabs.len()).filter(is_awake).collect();
        if awake.is_empty() {
            return Ok(None);
        }
        if now < self.next_sleep_check {
            return Ok(Some(self.next_sleep_check));
        }
        self.next_sleep_check = now + SLEEP_CHECK;
        for index in &on_screen {
            self.tabs[*index].used = unix_time();
        }
        // Some systems do not tell which page a download needs.
        if self.downloads.list().any(|download| download.state == downloads::State::Running) {
            return Ok(Some(self.next_sleep_check));
        }
        let mut asked = Vec::new();
        for index in &awake {
            let used = self.use_of(*index, &on_screen);
            #[cfg(windows)]
            if used.is_over(minutes)
                && used.tells
                && let Some(page) = &self.tabs[*index].page
            {
                platform::save_memory(&page.webview);
            }
            if used.can_sleep(minutes) {
                asked.push(*index);
            }
        }
        // Those that such a page has opened may still need it.
        let is_child = |index: &usize| {
            self.tabs[*index].opener.is_some_and(|opener| asked.iter().any(|index| self.tabs[*index].id == opener))
        };
        let children: Vec<usize> = awake.into_iter().filter(|index| is_child(index) && !asked.contains(index)).collect();
        for index in children.into_iter().chain(asked) {
            let tab = &self.tabs[index];
            let Some(page) = &tab.page else { continue };
            let (id, events) = (tab.id, self.factory.proxy.clone());
            platform::run_script(&page.webview, &question(cfg!(not(windows))), false, move |answer| {
                let _ = events.send_event(UserEvent::Rested { id, answer });
            })?;
        }
        Ok(Some(self.next_sleep_check))
    }

    /// Lets the tab sleep if nothing speaks against it, neither its page nor what has happened since the question.
    pub fn rested(&mut self, id: TabId, answer: &str) -> wry::Result<()> {
        let Some(index) = self.position(id) else { return Ok(()) };
        let Ok(Answer { opener, busy }) = serde_json::from_str(answer) else { return Ok(()) };
        self.tabs[index].needs_opener = opener;
        let Some(minutes) = self.settings.get().sleep_after else { return Ok(()) };
        // Until a page has told, it may need the one that has opened it.
        let is_needed = self.tabs.iter().any(|tab| tab.opener == Some(id) && tab.page.is_some() && tab.needs_opener);
        if busy || opener || is_needed || !self.use_of(index, &self.on_screen()).can_sleep(minutes) {
            return Ok(());
        }
        self.put_to_sleep(index)
    }

    /// Stops the page. `UserEvent::Suspended` tells when that has worked.
    #[cfg(windows)]
    fn put_to_sleep(&mut self, index: usize) -> wry::Result<()> {
        let tab = &self.tabs[index];
        let Some(page) = &tab.page else { return Ok(()) };
        let (id, events) = (tab.id, self.factory.proxy.clone());
        platform::suspend(&page.webview, move || {
            let _ = events.send_event(UserEvent::Suspended(id));
        })
    }

    #[cfg(windows)]
    pub fn suspended(&mut self, id: TabId) -> wry::Result<()> {
        let Some(index) = self.position(id) else { return Ok(()) };
        if self.on_screen().contains(&index) {
            // The user has selected it in the meantime.
            self.wake(index)?;
        } else {
            let page = self.tabs[index].page.as_ref();
            self.tabs[index].sleeping = page.is_some_and(|page| platform::is_suspended(&page.webview));
        }
        self.render()
    }

    /// Closes the page, and keeps what its tab needs to show it again.
    #[cfg(not(windows))]
    fn put_to_sleep(&mut self, index: usize) -> wry::Result<()> {
        let tab = &mut self.tabs[index];
        // Loading what a form has sent would send it once more.
        let is_needed =
            tab.page.as_ref().is_none_or(|page| platform::is_capturing(&page.webview) || platform::is_from_form(&page.hooks));
        if is_needed {
            return Ok(());
        }
        let Some(page) = tab.page.take() else { return Ok(()) };
        let url = std::mem::take(&mut tab.url);
        tab.kept = platform::page_state(&page.webview).map(|state| (url.clone(), state));
        tab.pending = Some(url);
        tab.failed = None;
        tab.sleeping = true;
        // What the page still reports, such as that it is gone, is not about the tab anymore.
        let id = self.factory.new_id();
        self.rename_tab(index, id);
        drop(page);
        self.render()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNUSED: Use = Use { unused: 3600, on_screen: false, is_website: true, loading: false, plays: false, tells: false };

    #[test]
    fn lets_only_tabs_sleep_that_nobody_needs() {
        assert!(UNUSED.can_sleep(60) && UNUSED.can_sleep(0) && !UNUSED.can_sleep(61));
        for used in [
            Use { on_screen: true, ..UNUSED },
            Use { is_website: false, ..UNUSED },
            Use { loading: true, ..UNUSED },
            Use { plays: true, ..UNUSED },
            Use { tells: true, ..UNUSED },
        ] {
            assert!(!used.can_sleep(0), "{used:?}");
        }
    }
}
