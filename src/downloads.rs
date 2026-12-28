// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The downloads of this window. WebView2 has its own list, but some versions leave it empty.

use std::path::{Path, PathBuf};

use crate::naming::{Origin, Stamp};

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
    /// The one to this file.
    Named(PathBuf),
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
    /// The page that it comes from.
    origin: Origin,
    /// Whether the user had to decide if Alp keeps it.
    decided: bool,
    /// The path that it had before Alp gave it a better name, and its file right after that.
    first: Option<(PathBuf, Stamp)>,
    /// Whether the user has removed it from the list while it was running. Its end must not count as that of
    /// another one.
    removed: bool,
}

impl Download {
    pub fn name(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    /// The name that it had before Alp gave it a better one.
    pub fn first_name(&self) -> Option<String> {
        Some(self.first.as_ref()?.0.file_name()?.to_string_lossy().into_owned())
    }

    /// Whether its file is still the one that Alp has given a better name, and nobody has changed it.
    pub fn is_same_file(&self) -> bool {
        self.first.as_ref().is_some_and(|(_, stamp)| Stamp::of(&self.path).is_ok_and(|now| now == *stamp))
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

    pub fn start(&mut self, url: String, path: PathBuf, origin: Origin) {
        // The new one replaces the file, as after the user has deleted the first one.
        self.remove(&path);
        let state = State::Running;
        self.list.push(Download { url, path, state, origin, decided: false, first: None, removed: false });
    }

    /// Notes that the user has to decide whether to keep the file.
    #[cfg(windows)]
    pub fn ask_about(&mut self, path: &Path) {
        for download in self.list.iter_mut().filter(|download| download.path == path) {
            download.decided = true;
        }
    }

    /// The page of a download that may get a better name: a complete one that nobody had to decide about, and that has
    /// none yet.
    pub fn origin_to_name(&self, path: &Path) -> Option<&Origin> {
        let is_free = |download: &&Download| {
            download.path == path
                && download.state == State::Done
                && !download.decided
                && download.first.is_none()
        };
        self.list().find(is_free).map(|download| &download.origin)
    }

    /// Notes that a file has another name. With `stamp`, Alp has chosen it, rather than going back.
    pub fn rename(&mut self, path: &Path, new: PathBuf, stamp: Option<Stamp>) {
        // Another download may have had this name until somebody deleted its file.
        self.remove(&new);
        if let Some(download) = self.list.iter_mut().find(|download| download.path == path && !download.removed) {
            let old = std::mem::replace(&mut download.path, new);
            download.first = stamp.map(|stamp| (old, stamp));
        }
    }

    /// Where the file is that the list has shown with this path, which may have another name since.
    pub fn current(&self, path: &Path) -> PathBuf {
        let is_here = self.list().any(|download| download.path == path);
        let was_here = |download: &&Download| download.first.as_ref().is_some_and(|(first, _)| first == path);
        let renamed = self.list().find(|download| !is_here && was_here(download));
        renamed.map_or(path, |download| &download.path).to_owned()
    }

    /// The last download with a better name.
    pub fn last_renamed(&self) -> Option<&Download> {
        self.list().find(|download| download.first.is_some())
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
            if download.removed { Ended::Removed } else { Ended::Named(download.path.clone()) }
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
            start(&mut downloads, url, path);
        }
        assert_eq!(downloads.finish("b", None, false), named("2.pdf"));
        assert_eq!(downloads.finish("a", None, true), Ended::Unknown);
        assert_eq!(states(&downloads), [State::Running, State::Failed, State::Running]);
        assert_eq!(downloads.finish("a", None, true), Ended::Unknown);
        assert_eq!(downloads.finish("a", None, true), Ended::Unknown);
        assert_eq!(states(&downloads), [State::Done, State::Failed, State::Done]);

        start(&mut downloads, "c", "/d/1.pdf");
        assert_eq!(downloads.list().count(), 3);
        start(&mut downloads, "c", "/d/4.pdf");
        assert_eq!(downloads.finish("c", Some(Path::new("/d/4.pdf")), true), named("4.pdf"));
        downloads.remove(Path::new("/d/4.pdf"));
        downloads.remove(Path::new("/d/1.pdf"));
        assert_eq!(downloads.list().count(), 2);
    }

    #[test]
    fn does_not_guess_which_download_failed() {
        let mut downloads = Downloads::default();
        start(&mut downloads, "a", "/d/1.pdf");
        start(&mut downloads, "a", "/d/2.pdf");
        assert_eq!(downloads.finish("a", None, true), Ended::Unknown);
        assert_eq!(downloads.finish("a", None, false), Ended::Unknown);
        assert_eq!(states(&downloads), [State::Unclear, State::Unclear]);

        // The next ones have nothing to do with those.
        start(&mut downloads, "a", "/d/3.pdf");
        assert_eq!(downloads.finish("a", None, true), named("3.pdf"));
    }

    #[test]
    fn stops_the_download_that_the_user_has_removed() {
        for ends in [[true, false], [false, true]] {
            let mut downloads = Downloads::default();
            start(&mut downloads, "a", "/d/1.pdf");
            start(&mut downloads, "a", "/d/2.pdf");
            downloads.remove(Path::new("/d/2.pdf"));
            let ended = ends.map(|success| downloads.finish("a", None, success));
            assert_eq!(ended[usize::from(ends[0])], Ended::Removed);
            assert_eq!(states(&downloads), [State::Done]);
        }
    }

    #[test]
    fn counts_the_ends_of_named_and_unnamed_downloads() {
        let mut downloads = Downloads::default();
        start(&mut downloads, "a", "/d/1.pdf");
        start(&mut downloads, "a", "/d/2.pdf");
        // WebKitGTK only names those that succeed.
        assert_eq!(downloads.finish("a", None, false), Ended::Unknown);
        assert_eq!(downloads.finish("a", Some(Path::new("/d/1.pdf")), true), named("1.pdf"));
        assert_eq!(states(&downloads), [State::Failed, State::Done]);

        // A removed one is gone for good once it has ended.
        start(&mut downloads, "b", "/d/3.pdf");
        downloads.remove(Path::new("/d/3.pdf"));
        assert_eq!(downloads.finish("b", Some(Path::new("/d/3.pdf")), true), Ended::Removed);
        assert_eq!(downloads.finish("b", None, true), Ended::Unknown);
        assert_eq!(downloads.list().count(), 2);
    }

    #[test]
    fn follows_a_file_to_its_new_name() {
        let [old, new, other] = ["/d/1.pdf", "/d/Ferrets.pdf", "/d/2.pdf"].map(Path::new);
        let mut downloads = Downloads::default();
        start(&mut downloads, "a", "/d/1.pdf");
        assert!(downloads.origin_to_name(old).is_none(), "it is not complete");
        downloads.finish("a", None, true);
        assert!(downloads.origin_to_name(old).is_some());
        let stamp = Stamp::of(&std::env::current_exe().unwrap()).unwrap();
        downloads.rename(old, new.into(), Some(stamp));
        assert!(downloads.origin_to_name(new).is_none(), "it has a new name already");
        assert_eq!((downloads.current(old), downloads.current(new)), (new.into(), new.into()));
        assert_eq!(downloads.last_renamed().and_then(Download::first_name).as_deref(), Some("1.pdf"));
        // Another file has the old name now.
        start(&mut downloads, "b", "/d/1.pdf");
        assert_eq!(downloads.current(old), old);
        assert!(!downloads.last_renamed().unwrap().is_same_file(), "it is gone");
        downloads.rename(new, other.into(), None);
        assert!(downloads.last_renamed().is_none());
        assert_eq!(downloads.current(new), new);
    }

    #[test]
    fn a_name_that_is_used_again_belongs_to_the_last_file() {
        let [a, b, report] = ["/d/a.txt", "/d/b.txt", "/d/Report.txt"].map(Path::new);
        let mut downloads = Downloads::default();
        for (url, path) in [("a", a), ("b", b)] {
            start(&mut downloads, url, path.to_str().unwrap());
            downloads.finish(url, None, true);
            let stamp = Stamp::of(&std::env::current_exe().unwrap()).unwrap();
            downloads.rename(path, report.into(), Some(stamp));
        }
        let first_names: Vec<_> = downloads.list().map(Download::first_name).collect();
        assert_eq!(first_names, [Some("b.txt".to_owned())]);
        downloads.rename(report, b.into(), None);
        assert_eq!(downloads.list().map(|download| &*download.path).collect::<Vec<_>>(), [b]);
    }

    fn start(downloads: &mut Downloads, url: &str, path: &str) {
        downloads.start(url.into(), path.into(), Origin::default());
    }

    fn named(name: &str) -> Ended {
        Ended::Named(Path::new("/d").join(name))
    }

    fn states(downloads: &Downloads) -> Vec<State> {
        downloads.list().map(|download| download.state).collect()
    }
}
