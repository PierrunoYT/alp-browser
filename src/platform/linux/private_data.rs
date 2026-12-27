// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Where the websites in private windows keep their data.

use std::{
    env,
    fs::{self, DirBuilder, File},
    io,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process, thread,
    time::Duration,
};

use gtk::{gio, prelude::*};

use crate::session::SpaceId;

/// How the names of the folders with private data start. The number of the process follows.
const PRIVATE_DATA: &str = "alp-private-";

/// Where the websites in a private window keep their data. It is deleted when this is dropped. In other windows,
/// WebKitGTK only has the icons of websites there.
///
/// WebKitGTK can also keep it to itself, but wry only offers that for each tab alone. Tabs would then not share
/// logins.
pub struct PrivateData {
    folder: PathBuf,
    /// Locked while the window is open.
    _lock: File,
}

impl PrivateData {
    /// Fails if there is no folder in memory, as deleted files can often be restored from a disk.
    pub fn new() -> io::Result<Self> {
        let missing = || io::Error::other("There is no folder in memory for private data.");
        folders_in_memory().find_map(|parent| Self::create(&parent).ok()).ok_or_else(missing)
    }

    fn create(parent: &Path) -> io::Result<Self> {
        let folder = parent.join(format!("{PRIVATE_DATA}{}", process::id()));
        loop {
            DirBuilder::new().mode(0o700).create(&folder)?;
            // Another Alp that starts right now may take the folder for a left one and delete it.
            let lock = match File::open(&folder) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                lock => lock?,
            };
            lock.lock()?;
            if folder.exists() {
                return Ok(Self { folder, _lock: lock });
            }
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Where WebKitGTK puts the icons it finds in the pages that have the logins of this space, or the usual ones.
    pub fn icons(&self, logins: Option<SpaceId>) -> PathBuf {
        self.folder.join(logins.map_or_else(|| "icons".to_owned(), |space| format!("icons-{space}")))
    }
}

impl Drop for PrivateData {
    fn drop(&mut self) {
        // The processes of WebKitGTK may still save something while they end.
        for _ in 0..20 {
            let _ = fs::remove_dir_all(&self.folder);
            thread::sleep(Duration::from_millis(20));
            if !self.folder.exists() {
                return;
            }
        }
        eprintln!("alp: cannot delete {}", self.folder.display());
    }
}

fn folders_in_memory() -> impl Iterator<Item = PathBuf> {
    let folders = [Some("/dev/shm".into()), env::var_os("XDG_RUNTIME_DIR")];
    folders.into_iter().flatten().map(PathBuf::from).filter(|folder| is_in_memory(folder))
}

/// Some systems, such as containers, have these folders on a disk.
fn is_in_memory(folder: &Path) -> bool {
    let kind = gio::FILE_ATTRIBUTE_FILESYSTEM_TYPE;
    gio::File::for_path(folder)
        .query_filesystem_info(kind, gio::Cancellable::NONE)
        .is_ok_and(|info| info.attribute_string(kind).is_some_and(|kind| kind == "tmpfs" || kind == "ramfs"))
}

/// Whether `PrivateData` gives folders such names.
fn is_private_data(name: &str) -> bool {
    name.strip_prefix(PRIVATE_DATA)
        .is_some_and(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Deletes what private windows left behind that did not close properly.
pub fn delete_left_private_data() {
    let entries = folders_in_memory().filter_map(|folder| fs::read_dir(folder).ok()).flatten();
    for entry in entries.flatten() {
        // Links are not folders here. The folders of other users cannot be deleted.
        if !is_private_data(&entry.file_name().to_string_lossy())
            || !entry.file_type().is_ok_and(|kind| kind.is_dir())
        {
            continue;
        }
        // Stays locked until the folder is gone.
        if let Ok(folder) = File::open(entry.path())
            && folder.try_lock().is_ok()
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deletes_only_its_own_folders() {
        assert!(is_private_data(&format!("{PRIVATE_DATA}{}", process::id())));
        for name in ["alp-private-", "alp-private-backup", "alp-private-1-old", "other-1"] {
            assert!(!is_private_data(name), "{name}");
        }
    }
}
