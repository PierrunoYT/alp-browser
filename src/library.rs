// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Lists of what the user has: captures of pages, and the tabs of all spaces.

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use base64::{Engine, prelude::BASE64_STANDARD};
use serde::Serialize;

use crate::{App, TabId, capture, notes::NewItem, profile::Search};

/// More pictures than this would only slow the list down.
const MAX_CAPTURES: usize = 200;
/// The toolbar gets the whole picture, and makes it smaller itself.
const MAX_PICTURE: u64 = 8 * 1024 * 1024;

/// An entry of a list, with what `PanelItem` has.
#[derive(Serialize)]
pub struct LibraryItem {
    title: String,
    /// The path of a file, or the address of a page.
    url: String,
    /// In seconds since 1970.
    time: Option<u64>,
    note: Option<String>,
    /// The tab to go to.
    tab: Option<TabId>,
}

/// A small picture for the list of captures.
#[derive(Serialize)]
struct Preview<'a> {
    path: &'a Path,
    /// Its address, or nothing if there is no picture to show.
    picture: Option<String>,
}

/// The files of the captures, the newest first.
fn captures(folder: &Path) -> io::Result<Vec<(PathBuf, u64)>> {
    let entries = match fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut files: Vec<(PathBuf, u64)> = entries
        .flatten()
        .filter(|entry| is_capture(&entry.path()))
        .filter_map(|entry| {
            let time = entry.metadata().ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
            Some((entry.path(), time.as_secs()))
        })
        .collect();
    files.sort_by(|(a, first), (b, second)| second.cmp(first).then_with(|| a.cmp(b)));
    Ok(files)
}

fn is_capture(file: &Path) -> bool {
    file.extension().is_some_and(|extension| extension == "png" || extension == "pdf")
}

impl App {
    pub fn list_captures(&self, search: &Search) -> Vec<LibraryItem> {
        let files = capture::folder().map_or(Ok(Vec::new()), |folder| captures(&folder));
        let files = files.unwrap_or_else(|error| {
            eprintln!("alp: cannot list the captures: {error}");
            Vec::new()
        });
        let items = files.into_iter().map(|(path, time)| LibraryItem {
            title: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
            url: path.to_string_lossy().into_owned(),
            time: Some(time),
            note: None,
            tab: None,
        });
        items.filter(|item| search.matches(&item.title, "")).take(MAX_CAPTURES).collect()
    }

    /// The tabs of all spaces, in the order of these.
    pub fn list_all_tabs(&self, search: &Search) -> Vec<LibraryItem> {
        let item = |space: Option<&str>, tab: &crate::Tab| {
            // Also for a tab whose page has not loaded since the start.
            let url = tab.save().map(|tab| tab.url).unwrap_or_default();
            let note = match (space, tab.pinned) {
                (None, _) => Some("Favorite".to_owned()),
                (Some(space), true) => Some(format!("{space}, pinned")),
                (Some(space), false) => Some(space.to_owned()),
            };
            LibraryItem { title: tab.shown_name().to_owned(), url, time: None, note, tab: Some(tab.id) }
        };
        let tabs = self.tabs.iter().filter(|tab| tab.peek_of.is_none());
        let favorites = tabs.clone().filter(|tab| tab.favorite).map(|tab| item(None, tab));
        let others = self.spaces.iter().flat_map(|space| {
            let tabs = tabs.clone().filter(|tab| !tab.favorite && tab.space == space.id);
            // Pinned ones are above the others in the sidebar.
            let (pinned, rest): (Vec<_>, Vec<_>) = tabs.partition(|tab| tab.pinned);
            pinned.into_iter().chain(rest).map(|tab| item(Some(&space.name), tab)).collect::<Vec<_>>()
        });
        let fits = |item: &LibraryItem| {
            let place = item.note.as_deref().unwrap_or_default();
            search.matches(&format!("{} {place}", item.title), &item.url)
        };
        favorites.chain(others).filter(fits).collect()
    }

    /// Whether this is a file that Alp has listed as a capture.
    fn is_own_capture(path: &Path) -> bool {
        is_capture(path) && capture::folder().is_some_and(|folder| path.parent() == Some(&folder)) && path.is_file()
    }

    /// The address of a picture that contains it, as the toolbar cannot read files itself.
    fn picture(path: &Path) -> Option<String> {
        let is_picture = path.extension().is_some_and(|extension| extension == "png");
        let is_small = || fs::metadata(path).is_ok_and(|file| file.len() <= MAX_PICTURE);
        let content = (is_picture && Self::is_own_capture(path) && is_small()).then(|| fs::read(path).ok()).flatten()?;
        Some(format!("data:image/png;base64,{}", BASE64_STANDARD.encode(content)))
    }

    /// Gives the toolbar a picture for the list.
    pub fn show_preview(&self, path: &Path) -> wry::Result<()> {
        self.call_shell("showPreview", &Preview { path, picture: Self::picture(path) })
    }

    pub fn add_note_with_capture(&mut self, path: &Path) -> wry::Result<()> {
        let Some(picture) = Self::picture(path) else {
            return self.notify("This capture cannot be in a note");
        };
        let title = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        self.add_note(title, Some((480.0, 320.0, NewItem::Picture(picture))))
    }

    pub fn open_capture(&mut self, path: &Path) -> wry::Result<()> {
        match url::Url::from_file_path(path) {
            Ok(url) if Self::is_own_capture(path) => self.open_tab(Some(url.as_str())),
            _ => self.notify("This file is not there anymore"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_newest_captures_first() {
        let folder = std::env::temp_dir().join(format!("alp-library-{}", std::process::id()));
        assert_eq!(captures(&folder).unwrap(), []);
        fs::create_dir_all(&folder).unwrap();
        for (name, seconds) in [("old.png", 100), ("new.pdf", 300), ("other.txt", 400), ("middle.png", 200)] {
            let file = fs::File::create(folder.join(name)).unwrap();
            file.set_modified(UNIX_EPOCH + std::time::Duration::from_secs(seconds)).unwrap();
        }
        let found = captures(&folder).unwrap();
        let names: Vec<_> = found.iter().map(|(path, time)| (path.file_name().unwrap().to_str().unwrap(), *time)).collect();
        assert_eq!(names, [("new.pdf", 300), ("middle.png", 200), ("old.png", 100)]);
        fs::remove_dir_all(folder).unwrap();
    }
}
