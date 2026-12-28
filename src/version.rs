// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Finds out whether there is a new version of Alp. `update.rs` installs it if the user wants that.

use std::{
    fs, io,
    path::{Path, PathBuf},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::{
    platform,
    profile::{lock, replace_file},
};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// Leads to the page of the latest version, whose address ends with its number.
pub const DOWNLOAD_PAGE: &str = "https://github.com/PierrunoYT/alp-browser/releases/latest";

const LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);
/// How long to wait after a failed check, or to look again whether another running Alp has checked.
const CHECK_AGAIN: Duration = Duration::from_secs(60 * 60);
/// How often to look whether the answer is there.
const WORKER_CHECK: Duration = Duration::from_millis(500);

pub struct LatestVersion {
    /// Contains the number of the latest version. All running copies share it, and its date.
    file: PathBuf,
    number: Option<String>,
    next_check: Instant,
    /// Tells whether it has got an answer.
    worker: Option<JoinHandle<bool>>,
    /// Whether the user has asked for a check since the start.
    asked: bool,
    /// Whether the user waits for the answer.
    waits: bool,
}

impl LatestVersion {
    pub fn open(folder: &Path) -> Self {
        let file = folder.join("latest-version.txt");
        let mut latest =
            Self { file, number: None, next_check: Instant::now(), worker: None, asked: false, waits: false };
        latest.read();
        latest
    }

    /// The number of the latest version, if this one is older.
    pub fn newer(&self) -> Option<&str> {
        self.number.as_deref().filter(|number| is_newer(number))
    }

    /// Checks right away, however long ago the last time was.
    pub fn check_now(&mut self) {
        (self.asked, self.waits) = (true, true);
        if self.worker.is_none() {
            self.start();
        }
    }

    pub fn was_asked(&self) -> bool {
        self.asked
    }

    /// Reads what the last check has found.
    fn read(&mut self) {
        let number = fs::read_to_string(&self.file).ok();
        self.number = number.filter(|number| parse(number).is_some());
    }

    /// Checks if the last time was long ago. Returns when to call this again, and whether the number may have
    /// changed.
    pub fn update(&mut self) -> (Instant, Checked) {
        let now = Instant::now();
        if let Some(worker) = self.worker.take_if(|worker| worker.is_finished()) {
            let has_answer = worker.join().unwrap_or(false);
            self.read();
            let waited = std::mem::take(&mut self.waits);
            return (self.next_check, if waited { Checked::ForUser { has_answer } } else { Checked::Alone });
        }
        if self.worker.is_some() {
            return (now + WORKER_CHECK, Checked::Nothing);
        }
        if now < self.next_check {
            return (self.next_check, Checked::Nothing);
        }
        let modified = fs::metadata(&self.file).and_then(|file| file.modified());
        // A date in the future counts as new.
        if modified.is_ok_and(|time| time.elapsed().unwrap_or_default() < LIFETIME) {
            self.next_check = now + CHECK_AGAIN;
            self.read();
            return (self.next_check, Checked::Alone);
        }
        self.start();
        (now + WORKER_CHECK, Checked::Nothing)
    }

    fn start(&mut self) {
        self.next_check = Instant::now() + CHECK_AGAIN;
        let file = self.file.clone();
        self.worker = Some(thread::spawn(move || {
            let save = |number: String| {
                let _lock = lock(&file)?;
                replace_file(&file, number.as_bytes())
            };
            check()
                .and_then(save)
                .inspect_err(|error| eprintln!("alp: cannot check for a new version: {error}"))
                .is_ok()
        }));
    }
}

/// What has come of a check.
#[derive(Debug, PartialEq)]
pub enum Checked {
    /// The number is still the same.
    Nothing,
    Alone,
    /// The user has asked for it, and wants to know how it went.
    ForUser { has_answer: bool },
}

/// Asks GitHub, which answers with the address of the latest version. Sends nothing about the user.
fn check() -> io::Result<String> {
    // The settings of the user for `curl` could add something to the request.
    let output = platform::curl()
        .args(["--disable", "--silent", "--show-error", "--fail", "--head", "--proto", "=https", "--max-time", "30"])
        .args(["--write-out", "\n%{redirect_url}", DOWNLOAD_PAGE])
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(String::from_utf8_lossy(&output.stderr).trim().to_owned()));
    }
    let output = String::from_utf8_lossy(&output.stdout);
    let number = output.rsplit('/').next().and_then(|tag| tag.trim().strip_prefix('v'));
    let number = number.filter(|number| parse(number).is_some());
    number.map(str::to_owned).ok_or_else(|| io::Error::other("the answer has no version"))
}

/// Whether this is the number of a newer version than this one.
pub fn is_newer(number: &str) -> bool {
    parse(number) > parse(CURRENT)
}

fn parse(number: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = number.split('.').map(|part| part.parse().ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_numbers_instead_of_text() {
        assert!(parse("0.10.0") > parse("0.9.1"));
        assert!(parse(CURRENT).is_some());
        for text in ["", "1.2", "1.2.3.4", "1.2.x", "1.2.3-beta", "<html>"] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn offers_only_newer_versions() {
        let folder = std::env::temp_dir().join(format!("alp-version-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let newer = |number: &str| {
            fs::write(folder.join("latest-version.txt"), number).unwrap();
            LatestVersion::open(&folder).newer().map(str::to_owned)
        };
        assert_eq!(newer("999.0.0").as_deref(), Some("999.0.0"));
        assert_eq!(newer(CURRENT), None);
        assert_eq!(newer("0.0.1"), None);
        assert_eq!(newer("damaged"), None);
        fs::remove_dir_all(folder).unwrap();
    }
}
