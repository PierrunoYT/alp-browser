// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Pictures of pages.

use std::{
    error::Error,
    fs, io,
    path::{Path, PathBuf},
};

use serde::Deserialize;

use crate::{App, TabId, UserEvent, app::Purpose, platform, profile::write_new};

/// Lets the user choose an area in the page.
const CHOOSE_AREA: &str = include_str!("capture.js");
/// In the downloads of the user.
const FOLDER: &str = "Alp captures";
const MAX_NAME: usize = 60;
/// Linux allows 255 bytes for a whole name, which may also get a number.
const MAX_BYTES: usize = 180;

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Visible,
    Area,
    Whole,
}

/// What of a page to capture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Visible,
    /// In pixels of the page, from the corner of what is visible.
    Area { x: f64, y: f64, width: f64, height: f64 },
    Whole,
}

pub struct Picture {
    pub content: Vec<u8>,
    pub extension: &'static str,
}

/// Where the captures are.
pub fn folder() -> Option<PathBuf> {
    Some(platform::downloads_dir()?.join(FOLDER))
}

impl App {
    pub fn capture(&mut self, kind: Kind) -> wry::Result<()> {
        match kind {
            Kind::Visible => self.take_picture(self.tabs[self.active].id, Part::Visible),
            Kind::Whole => self.take_picture(self.tabs[self.active].id, Part::Whole),
            Kind::Area => self.open_picker(CHOOSE_AREA, Purpose::Capture),
        }
    }

    /// Captures the area that the user has chosen in a page.
    pub fn capture_area(&self, tab: TabId, [x, y, width, height]: [f64; 4]) -> wry::Result<()> {
        // The page may answer anything.
        let is_area = [x, y, width, height].iter().all(|number| number.is_finite() && *number >= 0.0);
        if !is_area || width < 1.0 || height < 1.0 {
            return Ok(());
        }
        self.take_picture(tab, Part::Area { x, y, width, height })
    }

    fn take_picture(&self, tab: TabId, part: Part) -> wry::Result<()> {
        let Some(index) = self.position(tab) else { return Ok(()) };
        let Some(page) = &self.tabs[index].page else { return Ok(()) };
        let proxy = self.factory.proxy.clone();
        let done = move |picture| {
            let _ = proxy.send_event(UserEvent::Captured(tab, picture));
        };
        let zoom = self.zoom_levels.get(&self.tabs[index].url);
        if let Err(error) = platform::capture(&page.webview, part, zoom, done) {
            eprintln!("alp: cannot capture a page: {error}");
            return self.notify("Could not capture the page");
        }
        Ok(())
    }

    /// Saves a picture of a page.
    pub fn captured(&self, tab: TabId, picture: Result<Picture, String>) -> wry::Result<()> {
        let title = self.position(tab).map_or("", |index| &self.tabs[index].title);
        let saved = picture.map_err(Into::into).and_then(|picture| save(title, &picture));
        match saved {
            Ok(_) => self.notify(&format!("Saved in \"{FOLDER}\" in your downloads")),
            Err(error) => {
                eprintln!("alp: cannot save a capture: {error}");
                self.notify("Could not capture the page")
            }
        }
    }
}

fn save(title: &str, picture: &Picture) -> Result<PathBuf, Box<dyn Error>> {
    let folder = folder().ok_or_else(|| io::Error::other("there is no folder"))?;
    fs::create_dir_all(&folder)?;
    Ok(write_new(&file(&folder, title, picture.extension), &picture.content)?)
}

fn file(folder: &Path, title: &str, extension: &str) -> PathBuf {
    // Not all systems allow these in names.
    let is_allowed = |char: char| !char.is_control() && !r#"\/:*?"<>|"#.contains(char);
    let name: String = title.chars().map(|char| if is_allowed(char) { char } else { ' ' }).take(MAX_NAME).collect();
    let mut name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    while name.len() > MAX_BYTES {
        name.pop();
    }
    // Windows ignores dots at the end, and a name that starts with one is hidden elsewhere.
    let name = name.trim_matches(['.', ' ']);
    let name = if name.is_empty() { "Page" } else { name };
    folder.join(format!("Capture of {name}.{extension}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_files_after_the_page() {
        let name = |title: &str| file(Path::new(""), title, "png").to_string_lossy().into_owned();
        assert_eq!(name("Ferrets: a guide"), "Capture of Ferrets a guide.png");
        assert_eq!(name("..\\..\\CON"), "Capture of CON.png");
        assert_eq!(name("a/b\n<c>?"), "Capture of a b c.png");
        assert_eq!(name(" ... "), "Capture of Page.png");
        assert_eq!(name(&"ä".repeat(200)), format!("Capture of {}.png", "ä".repeat(MAX_NAME)));
        assert_eq!(name(&"🦦".repeat(200)), format!("Capture of {}.png", "🦦".repeat(MAX_BYTES / 4)));
    }
}
