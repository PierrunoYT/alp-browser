// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The sign of tabs whose page uses the camera or microphone. WebView2 does not tell which pages do. A script could
//! only ask the page, which could hide it, so there is no sign on Windows.

use serde::Serialize;

use crate::{App, TabId, platform, session::SpaceId, tab::Page};

/// What the web engine says about the camera or the microphone of a page.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Use {
    #[default]
    Off,
    On,
    /// The page gets no pictures or sound for now.
    Paused,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Recording {
    pub camera: Use,
    pub microphone: Use,
}

/// What a tab shows about it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Sign {
    camera: bool,
    microphone: bool,
    pub paused: bool,
}

impl Recording {
    /// `None` if the page uses neither. As long as it uses one, the sign does not name another that is paused.
    pub fn sign(self) -> Option<Sign> {
        let Self { camera, microphone } = self;
        let is_on = camera == Use::On || microphone == Use::On;
        let wanted = if is_on { Use::On } else { Use::Paused };
        let sign = Sign { camera: camera == wanted, microphone: microphone == wanted, paused: !is_on };
        (sign.camera || sign.microphone).then_some(sign)
    }
}

impl App {
    /// Notes what the page of a tab uses now.
    pub fn recording_changed(&mut self, id: TabId) -> wry::Result<()> {
        if let Some(index) = self.position(id)
            && let Some(Page { webview, .. }) = &self.tabs[index].page
        {
            self.tabs[index].look.recording = platform::recording(webview);
            self.render()?;
        }
        Ok(())
    }

    /// Pauses the camera and microphone of a tab, or of the active one without an ID. If they are paused, the page
    /// can use them again. The web engine then tells what has changed.
    pub fn toggle_recording(&self, id: Option<TabId>) {
        let index = id.map_or(Some(self.active), |id| self.position(id));
        if let Some(tab) = index.map(|index| &self.tabs[index])
            && let (Some(sign), Some(Page { webview, .. })) = (tab.look.recording.sign(), &tab.page)
        {
            platform::pause_recording(webview, tab.look.recording, !sign.paused);
        }
    }

    /// The other spaces with a tab that uses the camera or microphone, as their tabs are not on screen.
    pub fn recording_spaces(&self) -> Vec<SpaceId> {
        let records = |space: SpaceId| {
            let mut tabs = self.tabs.iter().filter(|tab| tab.space == space && !tab.favorite);
            tabs.any(|tab| tab.look.recording.sign().is_some_and(|sign| !sign.paused))
        };
        self.spaces.iter().map(|space| space.id).filter(|id| *id != self.space && records(*id)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_hides_what_is_on() {
        let sign = |camera, microphone| Recording { camera, microphone }.sign();
        assert_eq!(sign(Use::Off, Use::Off), None);
        assert_eq!(sign(Use::On, Use::On), Some(Sign { camera: true, microphone: true, paused: false }));
        assert_eq!(sign(Use::Paused, Use::On), Some(Sign { camera: false, microphone: true, paused: false }));
        assert_eq!(sign(Use::Paused, Use::Off), Some(Sign { camera: true, microphone: false, paused: true }));
    }
}
