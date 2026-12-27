// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The downloads of this window. WebView2 has its own list, but some versions leave it empty.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Running,
    Done,
    Failed,
    /// It has ended, but nobody can tell how.
    Unclear,
}

/// Which download has ended.
#[derive(Debug, PartialEq)]
pub enum Ended {
    /// The one to the file with this name.
    Named(String),
    /// One that the user has removed from the list.
    Removed,
    /// One that is not in the list, or one of several from the same address.
    Unknown,
}

#[derive(Debug)]
pub struct Download {
    url: String,
    pub path: PathBuf,
    pub state: State,
    /// Whether the user has removed it from the list while it was running. Its end must not count as that of
    /// another one.
    removed: bool,
}

impl Download {
    pub fn name(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }
}

#[derive(Default)]
pub struct Downloads {
    /// The last one started last.
    list: Vec<Download>,
    /// The addresses of downloads that have ended while others from there were running, and whether they
    /// succeeded.
    ended: Vec<(String, bool)>,
}

impl Downloads {
    /// Starts with the last one.
    pub fn list(&self) -> impl Iterator<Item = &Download> {
        self.list.iter().rev().filter(|download| !download.removed)
    }

    pub fn start(&mut self, url: String, path: PathBuf) {
        // The new one replaces the file, as after the user has deleted the first one.
        self.remove(&path);
        self.list.push(Download { url, path, state: State::Running, removed: false });
    }

    /// Records the end of a download. WebKit often only names it by its address.
    pub fn finish(&mut self, url: &str, path: Option<&Path>, success: bool) -> Ended {
        let is_running = |download: &Download| {
            let is_same = path.map_or(download.url == url, |path| download.path == path);
            download.state == State::Running && is_same
        };
        // Alp stops the ones that the user removes, so these are the first to fail.
        let stopped = self.list.iter().position(|download| !success && download.removed && is_running(download));
        let mut running = (0..self.list.len()).filter(|index| is_running(&self.list[*index]));
        let Some(first) = stopped.or_else(|| running.next()) else { return Ended::Unknown };
        let is_known = path.is_some()
            || stopped.is_some()
            || running.next().is_none() && !self.ended.iter().any(|(ended, _)| ended == url);
        let ended = if is_known {
            let download = &mut self.list[first];
            download.state = if success { State::Done } else { State::Failed };
            if download.removed { Ended::Removed } else { Ended::Named(download.name()) }
        } else {
            self.ended.push((url.to_owned(), success));
            Ended::Unknown
        };
        self.settle(url);
        self.list.retain(|download| !download.removed || download.state == State::Running);
        ended
    }

    /// Records how the downloads from this address have ended once none of them is running anymore.
    fn settle(&mut self, url: &str) {
        let results: Vec<bool> =
            self.ended.iter().filter(|(ended, _)| ended == url).map(|(_, success)| *success).collect();
        let is_running = |download: &&mut Download| download.state == State::Running && download.url == url;
        let running: Vec<&mut Download> = self.list.iter_mut().filter(is_running).collect();
        if results.is_empty() || results.len() < running.len() {
            return;
        }
        let state = match (results.contains(&true), results.contains(&false)) {
            (true, false) => State::Done,
            (false, true) => State::Failed,
            _ => State::Unclear,
        };
        for download in running {
            download.state = state;
        }
        self.ended.retain(|(ended, _)| ended != url);
    }

    /// Takes a download off the list. The file stays.
    pub fn remove(&mut self, path: &Path) {
        self.list.retain_mut(|download| {
            download.removed |= download.path == path;
            !download.removed || download.state == State::Running
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_only_downloads_it_can_tell_apart() {
        let mut downloads = Downloads::default();
        for (url, path) in [("a", "/d/1.pdf"), ("b", "/d/2.pdf"), ("a", "/d/3.pdf")] {
            downloads.start(url.into(), path.into());
        }
        assert_eq!(downloads.finish("b", None, false), named("2.pdf"));
        assert_eq!(downloads.finish("a", None, true), Ended::Unknown);
        assert_eq!(states(&downloads), [State::Running, State::Failed, State::Running]);
        assert_eq!(downloads.finish("a", None, true), Ended::Unknown);
        assert_eq!(downloads.finish("a", None, true), Ended::Unknown);
        assert_eq!(states(&downloads), [State::Done, State::Failed, State::Done]);

        downloads.start("c".into(), "/d/1.pdf".into());
        assert_eq!(downloads.list().count(), 3);
        downloads.start("c".into(), "/d/4.pdf".into());
        assert_eq!(downloads.finish("c", Some(Path::new("/d/4.pdf")), true), named("4.pdf"));
        downloads.remove(Path::new("/d/4.pdf"));
        downloads.remove(Path::new("/d/1.pdf"));
        assert_eq!(downloads.list().count(), 2);
    }

    #[test]
    fn does_not_guess_which_download_failed() {
        let mut downloads = Downloads::default();
        downloads.start("a".into(), "/d/1.pdf".into());
        downloads.start("a".into(), "/d/2.pdf".into());
        assert_eq!(downloads.finish("a", None, true), Ended::Unknown);
        assert_eq!(downloads.finish("a", None, false), Ended::Unknown);
        assert_eq!(states(&downloads), [State::Unclear, State::Unclear]);

        // The next ones have nothing to do with those.
        downloads.start("a".into(), "/d/3.pdf".into());
        assert_eq!(downloads.finish("a", None, true), named("3.pdf"));
    }

    #[test]
    fn stops_the_download_that_the_user_has_removed() {
        for ends in [[true, false], [false, true]] {
            let mut downloads = Downloads::default();
            downloads.start("a".into(), "/d/1.pdf".into());
            downloads.start("a".into(), "/d/2.pdf".into());
            downloads.remove(Path::new("/d/2.pdf"));
            let ended = ends.map(|success| downloads.finish("a", None, success));
            assert_eq!(ended[usize::from(ends[0])], Ended::Removed);
            assert_eq!(states(&downloads), [State::Done]);
        }
    }

    #[test]
    fn counts_the_ends_of_named_and_unnamed_downloads() {
        let mut downloads = Downloads::default();
        downloads.start("a".into(), "/d/1.pdf".into());
        downloads.start("a".into(), "/d/2.pdf".into());
        // WebKitGTK only names those that succeed.
        assert_eq!(downloads.finish("a", None, false), Ended::Unknown);
        assert_eq!(downloads.finish("a", Some(Path::new("/d/1.pdf")), true), named("1.pdf"));
        assert_eq!(states(&downloads), [State::Failed, State::Done]);

        // A removed one is gone for good once it has ended.
        downloads.start("b".into(), "/d/3.pdf".into());
        downloads.remove(Path::new("/d/3.pdf"));
        assert_eq!(downloads.finish("b", Some(Path::new("/d/3.pdf")), true), Ended::Removed);
        assert_eq!(downloads.finish("b", None, true), Ended::Unknown);
        assert_eq!(downloads.list().count(), 2);
    }

    fn named(name: &str) -> Ended {
        Ended::Named(name.to_owned())
    }

    fn states(downloads: &Downloads) -> Vec<State> {
        downloads.list().map(|download| download.state).collect()
    }
}
