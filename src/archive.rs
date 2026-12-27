// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The tabs that Alp has closed because the user did not need them, kept in the browser profile.

use std::{
    io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    profile::{lock, read_json, replace_file},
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

    /// Forgets the tabs that were on screen since this time.
    pub fn clear_since(&self, time: u64) -> io::Result<()> {
        self.change(|tabs| tabs.retain(|tab| tab.time < time))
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
}
