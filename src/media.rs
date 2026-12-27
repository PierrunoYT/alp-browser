// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Controls in the sidebar for tabs that play something while the user is in another one.

use serde::{Deserialize, Serialize};

use crate::{App, Page, TabId, UserEvent, platform};

/// Finds what the page plays and changes that. Tells what it does then, or `none` if there is nothing to control.
const SCRIPT: &str = include_str!("media.js");

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    /// Pauses, or goes on.
    Toggle,
    Back,
    Forward,
    /// Shows a video in a small window in front of all others.
    Float,
    /// Asks whether there is a video with sound that plays, as the user goes to another tab.
    Leave,
    /// Shows that video in a small window.
    Follow,
    /// Puts the video back into the page.
    Land,
}

/// What a page says that it does now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Answer {
    Playing,
    Paused,
    Floating,
    /// There is nothing to control.
    None,
}

impl Answer {
    /// The page may answer anything.
    fn read(json: &str) -> Self {
        match serde_json::from_str(json).unwrap_or_default() {
            "playing" => Self::Playing,
            "paused" => Self::Paused,
            "floating" => Self::Floating,
            _ => Self::None,
        }
    }
}

impl Action {
    fn script(self) -> String {
        let name = match self {
            Self::Toggle => "toggle",
            Self::Back => "back",
            Self::Forward => "forward",
            Self::Float => "float",
            Self::Leave => "leave",
            Self::Follow => "follow",
            Self::Land => "land",
        };
        format!("{}({name:?})", SCRIPT.trim_end().trim_end_matches(';'))
    }
}

/// A tab that the user has controlled from the sidebar. Its player stays while it is paused.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Controlled {
    tab: TabId,
    playing: bool,
}

/// A player in the sidebar.
#[derive(Serialize)]
pub struct Player<'a> {
    id: TabId,
    title: &'a str,
    playing: bool,
    muted: bool,
    /// WebKitGTK cannot show videos in a window of their own.
    can_float: bool,
}

impl App {
    /// The players for tabs that are not on screen.
    pub fn players(&self) -> Vec<Player<'_>> {
        if !self.has_spaces() {
            return Vec::new();
        }
        let on_screen = self.on_screen();
        let hidden = self.tabs.iter().enumerate().filter(|(index, _)| !on_screen.contains(index));
        let player = |(_, tab): (usize, &'_ crate::Tab)| {
            let controlled = self.controlled.iter().find(|controlled| controlled.tab == tab.id);
            let playing = controlled.map_or(tab.playing, |controlled| controlled.playing);
            (controlled.is_some() || tab.playing).then_some((tab.id, playing, tab.muted))
        };
        hidden
            .filter_map(player)
            .filter_map(|(id, playing, muted)| {
                let title = self.tabs[self.position(id)?].shown_name();
                Some(Player { id, title, playing, muted, can_float: cfg!(not(target_os = "linux")) })
            })
            .collect()
    }

    /// Whether the tab has a player, also while that is paused, or a video in a small window.
    pub fn has_player(&self, id: TabId) -> bool {
        self.floating.contains(&id) || self.controlled.iter().any(|controlled| controlled.tab == id)
    }

    pub fn control_media(&self, id: TabId, action: Action) -> wry::Result<()> {
        let Some(Page { webview, .. }) = self.position(id).and_then(|index| self.tabs[index].page.as_ref()) else {
            return Ok(());
        };
        let proxy = self.factory.proxy.clone();
        // Browsers only let a video float after a click, which that uses up.
        let as_click = matches!(action, Action::Float | Action::Follow);
        platform::run_script(webview, &action.script(), as_click, move |answer| {
            let _ = proxy.send_event(UserEvent::MediaControlled { id, action, answer: Answer::read(&answer) });
        })
    }

    /// Lets the videos float that were on screen until now, and puts those back that are on screen again.
    pub fn move_videos(&mut self, before: &[TabId]) -> wry::Result<()> {
        let now: Vec<TabId> = self.on_screen().into_iter().map(|index| self.tabs[index].id).collect();
        if cfg!(not(target_os = "linux")) && self.has_spaces() && self.settings.get().float_videos {
            for id in before.iter().filter(|id| !now.contains(id)) {
                // WebView2 refuses this for a page that has just closed itself, whose tab is about to go.
                if self.position(*id).is_some_and(|index| self.tabs[index].playing)
                    && let Err(error) = self.control_media(*id, Action::Leave)
                {
                    eprintln!("alp: cannot let a video float: {error}");
                }
            }
        }
        let back: Vec<TabId> = self.floating.iter().copied().filter(|id| now.contains(id)).collect();
        self.floating.retain(|id| !now.contains(id));
        back.into_iter().try_for_each(|id| self.control_media(id, Action::Land))
    }

    /// Notes what a page does after the user has controlled it, unless it has nothing to control.
    pub fn media_controlled(&mut self, id: TabId, action: Action, answer: Answer) -> wry::Result<()> {
        let Some(index) = self.position(id) else { return Ok(()) };
        // The user may be back already.
        let is_on_screen = self.on_screen().contains(&index);
        let playing = match (action, answer) {
            (Action::Leave, Answer::Floating) if !is_on_screen => return self.control_media(id, Action::Follow),
            (Action::Follow | Action::Float, Answer::Floating) => {
                if is_on_screen {
                    return self.control_media(id, Action::Land);
                }
                if !self.floating.contains(&id) {
                    self.floating.push(id);
                }
                return Ok(());
            }
            (Action::Leave | Action::Follow | Action::Land, _) => return Ok(()),
            (Action::Float, _) => return self.notify("This page has no video that can float"),
            (_, Answer::Playing) => true,
            (_, Answer::Paused) => false,
            _ => return self.notify("Alp cannot control what this page plays. Click its name to go there."),
        };
        self.controlled.retain(|controlled| controlled.tab != id);
        self.controlled.push(Controlled { tab: id, playing });
        self.render()
    }

    /// Notes whether a page plays sound. A player goes when its page is done, but not when the user has paused it.
    pub fn media_changed(&mut self, id: TabId, playing: bool) {
        self.controlled.retain_mut(|controlled| {
            if controlled.tab != id {
                return true;
            }
            let is_done = controlled.playing && !playing;
            controlled.playing = playing;
            !is_done
        });
    }

    /// Forgets what the page of a tab has played, as another one takes its place.
    pub fn forget_media(&mut self, id: TabId) {
        self.floating.retain(|floating| *floating != id);
        self.close_player(id);
    }

    /// Hides the player of a tab that is paused, on screen or on another page.
    pub fn close_player(&mut self, id: TabId) {
        self.controlled.retain(|controlled| controlled.tab != id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn does_not_trust_the_page() {
        assert_eq!(Answer::read("\"paused\""), Answer::Paused);
        for json in ["", "null", "1", "{}", "\"Paused\"", "\"none\"", "[\"paused\"]"] {
            assert_eq!(Answer::read(json), Answer::None, "{json}");
        }
    }

    #[test]
    fn calls_the_script_with_a_known_name() {
        let script = Action::Toggle.script();
        assert!(script.starts_with('(') && script.ends_with(")(\"toggle\")"), "{script}");
    }
}
