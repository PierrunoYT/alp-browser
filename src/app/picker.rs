// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Letting the user choose a part of the page, to hide or to capture it.

use std::{
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::Deserialize;

use crate::{App, command::Panel, platform, tab::TabId};

/// A function that lets the user choose an element of the page.
const PICKER: &str = include_str!("../picker.js");
/// How often to ask the element picker for its result.
const PICKER_CHECK: Duration = Duration::from_millis(200);
/// How long a page may take to tell the result after its picker had to close. It may have crashed.
const PICKER_REST: Duration = Duration::from_secs(2);

/// What the element picker in the page has to say when it is done.
#[derive(Deserialize)]
struct Picked {
    /// Missing if the user cancelled.
    selector: Option<String>,
    /// The part of the page to capture, if the picker was open for that.
    area: Option<[f64; 4]>,
}

/// What the user chooses a part of the page for.
#[derive(Clone, Copy, PartialEq)]
pub enum Purpose {
    Hide,
    Capture,
}

/// The element picker that is open in a page.
pub struct Picker {
    tab: TabId,
    purpose: Purpose,
    /// The address of the page. It may have gone on to another one when the result arrives.
    url: String,
    /// The name of the variable in the page that holds the result.
    name: String,
    /// Pages cannot call Alp, so it asks them again and again.
    next: Instant,
    sender: Sender<String>,
    answers: Receiver<String>,
    /// When to forget it, once it had to close. The user may have chosen an element just before that.
    closes: Option<Instant>,
}

impl App {
    pub fn toggle_picker(&mut self) -> wry::Result<()> {
        if self.picker.as_ref().is_some_and(|picker| picker.closes.is_none()) {
            return self.close_picker();
        }
        let tab = &self.tabs[self.active];
        if !self.factory.blocker.is_active_on(&tab.url) {
            return Ok(());
        }
        self.open_picker(PICKER, Purpose::Hide)
    }

    /// Lets the user choose something in the page, unless they already do.
    pub fn open_picker(&mut self, script: &str, purpose: Purpose) -> wry::Result<()> {
        if self.picker.as_ref().is_some_and(|picker| picker.closes.is_none()) {
            return self.close_picker();
        }
        let tab = &self.tabs[self.active];
        let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let name = format!("alp{:x}", time.as_nanos());
        platform::run_script(tab.webview(), &format!("({script})({name:?})"), false, |_| ())?;
        let (sender, answers) = mpsc::channel();
        let (id, url) = (tab.id, tab.url.clone());
        let next = Instant::now();
        self.picker = Some(Picker { tab: id, purpose, url, name, next, sender, answers, closes: None });
        self.focus_page()
    }

    /// Closes the element picker, which `update_picker` still asks for its result.
    pub fn close_picker(&mut self) -> wry::Result<()> {
        let Some(picker) = &mut self.picker else { return Ok(()) };
        picker.closes = Some(Instant::now() + PICKER_REST);
        let tab = self.tabs.iter().find(|tab| tab.id == picker.tab);
        match tab.and_then(|tab| tab.page.as_ref()) {
            Some(page) => {
                let script = format!("window.{}?.close()", picker.name);
                platform::run_script(&page.webview, &script, false, |_| ())
            }
            None => Ok(()),
        }
    }

    /// Asks the element picker for its result. Returns when to call this again.
    pub fn update_picker(&mut self) -> wry::Result<Option<Instant>> {
        let left = |picker: &Picker| self.tabs[self.active].id != picker.tab || self.panel.is_some();
        if self.picker.as_ref().is_some_and(|picker| picker.closes.is_none() && left(picker)) {
            self.close_picker()?;
        }
        let Some(picker) = &mut self.picker else { return Ok(None) };
        let tab = self.tabs.iter().find(|tab| tab.id == picker.tab);
        let Some(page) = tab.and_then(|tab| tab.page.as_ref()) else {
            self.picker = None;
            return Ok(None);
        };
        let answer = picker.answers.try_iter().find_map(|answer| {
            serde_json::from_str::<Option<Picked>>(&answer).ok().flatten()
        });
        if let Some(Picked { selector, area }) = answer {
            let (tab, purpose) = (picker.tab, picker.purpose);
            let url = self.picker.take().map(|picker| picker.url).unwrap_or_default();
            if purpose == Purpose::Capture {
                if let Some(area) = area {
                    self.capture_area(tab, area)?;
                }
                return Ok(None);
            }
            let Some(selector) = selector else { return Ok(None) };
            let message = match self.factory.blocker.hide_on(&url, &selector) {
                Ok(true) => {
                    // This may also have taken over what another window has changed.
                    self.apply_filter();
                    self.render()?;
                    "Hidden from now on. \"Ad blocking\" lists the rule."
                }
                Ok(false) => "This element cannot be hidden",
                Err(error) => {
                    eprintln!("alp: cannot save the rule: {error}");
                    "Could not save the rule"
                }
            };
            if self.panel == Some(Panel::AdBlocking) {
                self.show_blocker_settings()?;
            }
            self.notify(message)?;
            return Ok(None);
        }
        let now = Instant::now();
        if picker.closes.is_some_and(|due| due <= now) {
            self.picker = None;
            return Ok(None);
        }
        if picker.next <= now {
            picker.next = now + PICKER_CHECK;
            let name = &picker.name;
            let sender = picker.sender.clone();
            // The variable is gone after the page has loaded another one.
            let script = format!("window.{name} ? window.{name}.result : {{ selector: null }}");
            platform::run_script(&page.webview, &script, false, move |answer| {
                let _ = sender.send(answer);
            })?;
        }
        Ok(Some(picker.next))
    }
}
