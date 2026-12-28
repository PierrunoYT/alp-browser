// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The tabs that Alp has closed because the user did not need them, kept in the browser profile.

use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    profile::{lock, random_name, read_json, replace_file, replace_file_often, with_suffix},
    session::SpaceId,
};

const MAX_TABS: usize = 1000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArchivedTab {
    pub url: String,
    pub title: String,
    pub space: SpaceId,
    /// When the user had it on screen last, in seconds since 1970.
    pub time: u64,
}

pub struct Archive(PathBuf);

impl Archive {
    pub fn new(folder: &Path) -> Self {
        Self(folder.join("archive.json"))
    }

    /// The last one was archived last.
    pub fn tabs(&self) -> io::Result<Vec<ArchivedTab>> {
        Ok(read_json(&self.0)?.unwrap_or_default())
    }

    fn change(&self, change: impl FnOnce(&mut Vec<ArchivedTab>)) -> io::Result<()> {
        let _lock = lock(&self.0)?;
        let mut tabs = self.tabs()?;
        change(&mut tabs);
        replace_file(&self.0, &serde_json::to_vec(&tabs)?)
    }

    /// Adds tabs. Each address is there once.
    pub fn add(&self, new: Vec<ArchivedTab>) -> io::Result<()> {
        self.change(|tabs| {
            for new in new {
                tabs.retain(|tab| tab.url != new.url);
                tabs.push(new);
            }
            tabs.drain(..tabs.len().saturating_sub(MAX_TABS));
        })
    }

    pub fn remove(&self, url: &str) -> io::Result<()> {
        self.change(|tabs| tabs.retain(|tab| tab.url != url))
    }

    /// Forgets the tabs that were on screen since this time, also those that the next start would add.
    pub fn clear_since(&self, time: u64) -> io::Result<()> {
        let added = self.add_left();
        self.change(|tabs| tabs.retain(|tab| tab.time < time))?;
        added
    }

    /// Adds the tabs of windows that could not close properly.
    pub fn add_left(&self) -> io::Result<()> {
        let folder = self.0.with_file_name(OPEN_TABS);
        let files = fs::read_dir(folder).into_iter().flatten().flatten().map(|file| file.path());
        for file in files.filter(|file| file.extension().is_some_and(|extension| extension == "json")) {
            let lock_file = with_suffix(&file, ".lock");
            let lock = File::create(&lock_file)?;
            // The window is still open.
            if lock.try_lock().is_err() {
                continue;
            }
            if let Some(tabs) = read_json(&file)? {
                self.add(tabs)?;
            }
            for file in [file, lock_file] {
                // Another window may have done all this just now.
                fs::remove_file(file).or_else(|error| match error.kind() {
                    io::ErrorKind::NotFound => Ok(()),
                    _ => Err(error),
                })?;
            }
        }
        Ok(())
    }
}

/// The folder for the files of `OpenTabs`.
const OPEN_TABS: &str = "windows";

/// The tabs of a window that does not keep them for the next start, but puts them into the archive when it closes. If it
/// cannot do that, such as after a crash, the next start finds them here.
pub struct OpenTabs {
    file: PathBuf,
    saved: Vec<ArchivedTab>,
    /// Locked as long as the window is open.
    _lock: File,
}

impl OpenTabs {
    pub fn new(profile: &Path) -> io::Result<Self> {
        let file = profile.join(OPEN_TABS).join(format!("{}.json", random_name()?));
        Ok(Self { _lock: lock(&file)?, file, saved: Vec::new() })
    }

    /// Titles and times alone are not worth a write.
    pub fn save(&mut self, tabs: Vec<ArchivedTab>) -> io::Result<()> {
        if !tabs.iter().map(|tab| &tab.url).eq(self.saved.iter().map(|tab| &tab.url)) {
            replace_file_often(&self.file, &serde_json::to_vec(&tabs)?)?;
            self.saved = tabs;
        }
        Ok(())
    }

    /// Forgets the tabs, which are in the archive now.
    pub fn delete(self) {
        for file in [&self.file, &with_suffix(&self.file, ".lock")] {
            if let Err(error) = fs::remove_file(file)
                && error.kind() != io::ErrorKind::NotFound
            {
                eprintln!("alp: cannot delete {}: {error}", file.display());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_each_address_once_and_forgets_recent_ones() {
        let folder = std::env::temp_dir().join(format!("alp-archive-{}", std::process::id()));
        let archive = Archive::new(&folder);
        assert!(archive.tabs().unwrap().is_empty());
        let tab = |url: &str, time| ArchivedTab { url: url.into(), title: String::new(), space: 0, time };
        archive.add(vec![tab("a", 10), tab("b", 20)]).unwrap();
        archive.add(vec![tab("a", 25), tab("a", 30)]).unwrap();
        assert_eq!(archive.tabs().unwrap(), [tab("b", 20), tab("a", 30)]);
        archive.clear_since(30).unwrap();
        assert_eq!(archive.tabs().unwrap(), [tab("b", 20)]);
        archive.remove("b").unwrap();
        assert!(archive.tabs().unwrap().is_empty());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn finds_the_tabs_of_windows_that_did_not_close() {
        let folder = std::env::temp_dir().join(format!("alp-archive-left-{}", std::process::id()));
        let archive = Archive::new(&folder);
        archive.add_left().unwrap();
        let tab = |url: &str| ArchivedTab { url: url.into(), title: String::new(), space: 0, time: 10 };
        let (mut crashed, mut closed) = (OpenTabs::new(&folder).unwrap(), OpenTabs::new(&folder).unwrap());
        crashed.save(vec![tab("a")]).unwrap();
        crashed.save(vec![tab("a"), tab("b")]).unwrap();
        closed.save(vec![tab("c")]).unwrap();
        archive.add_left().unwrap();
        assert!(archive.tabs().unwrap().is_empty(), "the windows are still open");
        drop(crashed);
        closed.delete();
        archive.add_left().unwrap();
        assert_eq!(archive.tabs().unwrap(), [tab("a"), tab("b")]);

        let mut crashed = OpenTabs::new(&folder).unwrap();
        crashed.save(vec![tab("c"), ArchivedTab { time: 5, ..tab("old") }]).unwrap();
        drop(crashed);
        archive.clear_since(10).unwrap();
        archive.add_left().unwrap();
        assert_eq!(archive.tabs().unwrap(), [ArchivedTab { time: 5, ..tab("old") }], "a cleared tab came back");
        assert_eq!(fs::read_dir(folder.join(OPEN_TABS)).unwrap().count(), 0);
        fs::remove_dir_all(folder).unwrap();
    }
}
