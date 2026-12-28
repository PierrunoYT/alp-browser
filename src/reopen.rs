// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The addresses to open again after WebView2 crashed, as far as they are not in the session file. Each window
//! has its own file, with one address per line. They can be too long for a command line, and in a file
//! they are not lost if Alp fails to start again: the next one that the user starts opens them.
//!
//! The window that keeps its tabs also writes the space of each. Only an Alp that has the session file may open these,
//! as a page would get the logins of another space elsewhere.
//!
//! Next to each file is another one, which is locked as long as somebody takes care of the addresses.

use std::{
    env,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    process::{self, Child},
    thread,
    time::{Duration, Instant},
};

use crate::session::{SavedTab, SpaceId};

/// The environment variable with the file of the window that crashed, for the Alp that replaces it.
pub const REOPEN: &str = "ALP_REOPEN";
/// How long the window that crashed waits for the one that replaces it.
const PATIENCE: Duration = Duration::from_secs(60);

/// The open tabs as lines, without empty ones and those that the next start restores anyway.
pub fn missing<'a>(
    restored: impl Iterator<Item = &'a SavedTab>,
    open: impl Iterator<Item = SavedTab>,
    knows_spaces: bool,
) -> Vec<String> {
    let mut restored: Vec<&SavedTab> = restored.collect();
    let is_missing = |tab: &SavedTab| {
        let is_same = |other: &&SavedTab| (other.space, other.pinned, &other.url) == (tab.space, tab.pinned, &tab.url);
        // Several tabs can have the same page.
        restored.iter().position(is_same).map(|index| restored.swap_remove(index)).is_none()
    };
    let open = open.filter(|tab| !tab.url.is_empty()).filter(is_missing);
    open.map(|tab| if knows_spaces { format!("{} {}", tab.space, tab.url) } else { tab.url }).collect()
}

/// Addresses that a window has left behind.
pub struct Left {
    file: PathBuf,
    addresses: String,
    /// Missing in the Alp that replaces the window, which holds the lock itself.
    lock: Option<File>,
}

impl Left {
    fn read(file: PathBuf, lock: Option<File>) -> Option<Self> {
        Some(Self { addresses: fs::read_to_string(&file).ok()?, file, lock })
    }

    /// The addresses with their spaces, if the window knew them.
    pub fn tabs(&self) -> impl Iterator<Item = (Option<SpaceId>, &str)> {
        self.addresses.lines().map(|line| {
            let parts = line.split_once(' ').and_then(|(space, address)| Some((space.parse().ok()?, address)));
            parts.map_or((None, line), |(space, address)| (Some(space), address))
        })
    }

    /// Whether an Alp may open these addresses.
    fn is_for(&self, knows_spaces: bool) -> bool {
        knows_spaces || self.tabs().all(|(space, _)| space.is_none())
    }

    /// Forgets the addresses, once they are open.
    pub fn delete(self) {
        let _ = fs::remove_file(&self.file);
        if self.lock.is_some() {
            let _ = fs::remove_file(lock_file(&self.file));
        }
    }
}

/// Whether this Alp replaces a window that has crashed.
pub fn is_replacement() -> bool {
    env::var_os(REOPEN).is_some()
}

/// What this Alp should open again. It knows the spaces if it has the session file.
pub fn left(folder: &Path, knows_spaces: bool) -> Vec<Left> {
    let Some(own) = env::var_os(REOPEN) else { return abandoned(folder, knows_spaces) };
    Left::read(own.into(), None).filter(|left| left.is_for(knows_spaces)).into_iter().collect()
}

/// The addresses that this Alp may open, and that nobody else is about to.
pub fn abandoned(folder: &Path, knows_spaces: bool) -> Vec<Left> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten().map(|file| file.path());
    let is_one = |file: &PathBuf| {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        name.starts_with("reopen") && name.ends_with(".txt")
    };
    let take = |file: PathBuf| {
        let lock = File::create(lock_file(&file)).ok()?;
        lock.try_lock().ok()?;
        // Another one may have opened and deleted them just now.
        Left::read(file, Some(lock)).filter(|left| left.is_for(knows_spaces))
    };
    files.filter(is_one).filter_map(take).collect()
}

fn lock_file(file: &Path) -> PathBuf {
    file.with_extension("lock")
}

/// The addresses of this window, from the crash until another Alp has opened them.
pub struct Pending {
    file: PathBuf,
    _lock: File,
}

impl Pending {
    pub fn save(folder: &Path, addresses: &[String]) -> io::Result<Self> {
        let file = folder.join(format!("reopen-{}.txt", process::id()));
        let lock = File::create(lock_file(&file))?;
        lock.lock()?;
        let pending = Self { file, _lock: lock };
        if !addresses.is_empty() {
            fs::write(&pending.file, addresses.join("\n"))?;
        }
        Ok(pending)
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    /// Keeps other copies away from the addresses until the new one has opened them, or has failed to.
    pub fn wait_for(self, new: &mut Child) {
        let end = Instant::now() + PATIENCE;
        while self.file.exists() && Instant::now() < end && matches!(new.try_wait(), Ok(None)) {
            thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        let _ = fs::remove_file(lock_file(&self.file));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_only_tabs_that_do_not_come_back_by_themselves() {
        let tab = |url: &str, space, pinned| SavedTab {
            url: url.into(),
            title: String::new(),
            pinned,
            favorite: false,
            home: None,
            space,
            folder: None,
            used: 0,
            name: String::new(),
            icon: String::new(),
        };
        let restored = [tab("a", 0, false), tab("b", 0, true), tab("gone", 0, false)];
        let open = [tab("b", 0, false), tab("a", 0, false), tab("", 0, false), tab("a", 0, false), tab("a", 1, false), tab("b", 0, true)];
        assert_eq!(missing(restored.iter(), open.into_iter(), true), ["0 b", "0 a", "1 a"]);
        assert_eq!(missing([].iter(), [tab("b", 0, false)].into_iter(), false), ["b"]);
    }

    #[test]
    fn only_one_opens_the_addresses_of_a_crashed_window() {
        let folder = env::temp_dir().join(format!("alp-reopen-{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        let addresses = ["0 https://a.test/".to_owned(), "7 https://b.test/".to_owned()];
        let pending = Pending::save(&folder, &addresses).unwrap();
        assert!(abandoned(&folder, true).is_empty(), "the window still asks the user");
        let own = Left::read(pending.file().to_owned(), None).unwrap();
        assert!(own.tabs().eq([(Some(0), "https://a.test/"), (Some(7), "https://b.test/")]));

        // The new Alp did not start.
        drop(pending);
        assert!(abandoned(&folder, false).is_empty(), "the pages would get the logins of another space");
        let mut first = abandoned(&folder, true);
        assert_eq!(first.len(), 1);
        assert!(abandoned(&folder, true).is_empty(), "another one is opening them");
        first.remove(0).delete();
        assert!(abandoned(&folder, true).is_empty());

        // A window without spaces has left these, so any other can open them.
        fs::write(folder.join("reopen-1.txt"), "https://c.test/").unwrap();
        let other = abandoned(&folder, false).remove(0);
        assert!(other.tabs().eq([(None, "https://c.test/")]));
        other.delete();
        drop(Pending::save(&folder, &[]).unwrap());
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        fs::remove_dir_all(folder).unwrap();
    }
}
