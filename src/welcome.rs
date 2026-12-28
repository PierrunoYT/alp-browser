// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What Alp shows at its very first start, to set it up. `welcome.html` is the page, a part of the toolbar.

use serde::Serialize;

use crate::{App, command::Panel, import::OldBrowser, settings::SearchEngine};

#[derive(Serialize)]
struct Welcome {
    /// Those on this computer from which Alp can take over something.
    browsers: Vec<OldBrowser>,
    sidebar: bool,
    search: SearchEngine,
    engines: [(SearchEngine, &'static str); SearchEngine::ALL.len()],
}

impl App {
    /// Shows the welcome if nobody has used this profile yet, or if Alp has closed during it. An address to open goes
    /// first, and the welcome waits for the next start. Only the window that keeps its tabs does this. A new profile
    /// starts with the sidebar, while older ones keep what they have.
    pub fn welcome(&mut self, has_address: bool) -> wry::Result<()> {
        let Some(session) = &self.session else { return Ok(()) };
        if self.settings.is_new() && session.saved().tabs.is_empty() {
            self.note_welcome(true);
            self.show_sidebar()?;
        }
        if self.settings.get().welcome && !has_address { self.show_panel(Panel::Welcome) } else { Ok(()) }
    }

    pub fn show_welcome(&self) -> wry::Result<()> {
        let settings = self.settings.get();
        self.call_shell(
            "showWelcome",
            &Welcome {
                browsers: self.old_browsers(),
                sidebar: settings.sidebar,
                search: settings.search,
                engines: SearchEngine::ALL.map(|engine| (engine, engine.name())),
            },
        )
    }

    /// Remembers whether to show the welcome at the next start.
    pub fn note_welcome(&mut self, is_due: bool) {
        if self.settings.get().welcome != is_due
            && let Err(error) = self.settings.change(|settings| settings.welcome = is_due)
        {
            eprintln!("alp: cannot save the settings: {error}");
        }
    }
}
