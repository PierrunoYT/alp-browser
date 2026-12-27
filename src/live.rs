// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Folders that fill themselves with the open pull requests of somebody on GitHub.

use std::{
    collections::HashMap,
    io,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde::Serialize;
use serde_json::Value;

use crate::{
    App, platform,
    session::{Folder, FolderId, arrange_folders},
    version,
};

/// GitHub answers few searches of those who are not logged in.
const LIFETIME: Duration = Duration::from_secs(10 * 60);
/// How often to look whether the answer is there.
const WORKER_CHECK: Duration = Duration::from_millis(500);
const MAX_PULLS: usize = 30;
const WEBSITE: &str = "https://github.com/";

/// A pull request in a folder.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Pull {
    title: String,
    url: String,
    /// The repository, and what the user has to do with it.
    note: String,
}

/// What Alp knows about somebody.
#[derive(Default, Serialize)]
pub struct Found {
    pulls: Vec<Pull>,
    /// Why the list may be old or empty.
    problem: Option<&'static str>,
    #[serde(skip)]
    due: Option<Instant>,
}

#[derive(Default)]
pub struct Live {
    /// By the name on GitHub.
    found: HashMap<String, Found>,
    worker: Option<(String, JoinHandle<io::Result<Vec<Pull>>>)>,
}

/// Whether this can be a name on GitHub.
fn is_name(name: &str) -> bool {
    (1..=39).contains(&name.len()) && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

/// Asks GitHub for the open pull requests of somebody, and those that wait for a review by them.
fn ask(name: &str) -> io::Result<Vec<Pull>> {
    let mut pulls = search(&format!("author:{name}"), None)?;
    for pull in search(&format!("review-requested:{name}"), Some("review requested"))? {
        if !pulls.iter().any(|known| known.url == pull.url) {
            pulls.push(pull);
        }
    }
    pulls.truncate(MAX_PULLS);
    Ok(pulls)
}

fn search(who: &str, note: Option<&str>) -> io::Result<Vec<Pull>> {
    let address =
        format!("https://api.github.com/search/issues?per_page={MAX_PULLS}&sort=updated&q=is:pr+is:open+{who}");
    // The settings of the user for `curl` could add something to the request.
    let output = platform::curl()
        .args(["--disable", "--silent", "--show-error", "--fail", "--proto", "=https", "--max-time", "30"])
        .args(["--max-filesize", "10000000", "--header", "Accept: application/vnd.github+json"])
        .args(["--user-agent", &format!("Alp/{}", version::CURRENT), &address])
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(String::from_utf8_lossy(&output.stderr).trim().to_owned()));
    }
    Ok(read(&serde_json::from_slice(&output.stdout)?, note))
}

fn read(answer: &Value, note: Option<&str>) -> Vec<Pull> {
    let pulls = answer["items"].as_array().into_iter().flatten().filter_map(|item| {
        let (title, url) = (item["title"].as_str()?, item["html_url"].as_str()?);
        // `owner/name/pull/1` behind the website.
        let place = url.strip_prefix(WEBSITE)?;
        let repository = place.split("/pull/").next().filter(|repository| *repository != place)?;
        let draft = item["draft"].as_bool().unwrap_or_default().then_some("draft");
        let notes: Vec<&str> = [Some(repository), draft, note].into_iter().flatten().collect();
        Some(Pull { title: title.to_owned(), url: url.to_owned(), note: notes.join(" · ") })
    });
    pulls.take(MAX_PULLS).collect()
}

impl App {
    /// Adds a folder with the pull requests of somebody to the space.
    pub fn add_live_folder(&mut self, name: &str) -> wry::Result<()> {
        let name = name.trim().trim_start_matches('@');
        if !is_name(name) {
            return self.notify("This is not a name on GitHub");
        }
        let id = self.folders.iter().map(|folder| folder.id + 1).max().unwrap_or_default();
        let mut folder = Folder::new(id, self.space, format!("Pull requests of {name}"), None);
        folder.github = Some(name.to_owned());
        self.folders.push(folder);
        arrange_folders(&mut self.folders);
        self.hide_panel()?;
        self.render()
    }

    /// What the live folders of the space contain.
    pub fn live_folders(&self) -> HashMap<FolderId, &Found> {
        let folders = self.folders.iter().filter(|folder| folder.space == self.space);
        folders.filter_map(|folder| Some((folder.id, self.live.found.get(folder.github.as_ref()?)?))).collect()
    }

    /// Asks again for what is old. Returns when to call this again, unless there are no live folders.
    pub fn update_live(&mut self) -> wry::Result<Option<Instant>> {
        let now = Instant::now();
        let mut has_changed = false;
        if let Some((name, worker)) = self.live.worker.take_if(|(_, worker)| worker.is_finished()) {
            let found = self.live.found.entry(name).or_default();
            match worker.join().unwrap_or_else(|_| Err(io::Error::other("the worker has crashed"))) {
                Ok(pulls) => (found.pulls, found.problem) = (pulls, None),
                Err(error) => {
                    eprintln!("alp: cannot ask GitHub: {error}");
                    found.problem = Some("GitHub does not answer. Alp asks again later.");
                }
            }
            has_changed = true;
        }
        let is_shown = self.has_spaces();
        let names: Vec<&String> = self.folders.iter().filter_map(|folder| folder.github.as_ref()).collect();
        self.live.found.retain(|name, _| names.contains(&name));
        let mut next = None;
        for name in names.into_iter().filter(|_| is_shown) {
            let found = self.live.found.entry(name.clone()).or_default();
            let due = found.due.is_none_or(|due| due <= now);
            // One after the other.
            if due && self.live.worker.is_none() {
                found.due = Some(now + LIFETIME);
                let asked = name.clone();
                self.live.worker = Some((name.clone(), thread::spawn(move || ask(&asked))));
            }
            let check = found.due.filter(|due| *due > now).unwrap_or(now + WORKER_CHECK);
            next = Some(next.map_or(check, |next: Instant| next.min(check)));
        }
        if self.live.worker.is_some() {
            next = Some(now + WORKER_CHECK);
        }
        if has_changed {
            self.render()?;
        }
        Ok(next)
    }

    /// Goes to the tab with this pull request, or opens one.
    pub fn open_live(&mut self, url: &str) -> wry::Result<()> {
        if !url.starts_with(WEBSITE) {
            return Ok(());
        }
        let is_there = |tab: &crate::Tab| tab.space == self.space && tab.lasting_url().is_some_and(|open| open == url);
        match self.tabs.iter().position(is_there) {
            Some(index) => self.select(index),
            None => self.open_tab(Some(url)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_answer_of_github() {
        let answer = serde_json::json!({ "items": [
            { "title": "Add ferrets", "html_url": "https://github.com/a/zoo/pull/7", "draft": true },
            { "title": "Not a pull request", "html_url": "https://github.com/a/zoo/issues/8" },
            { "title": "Elsewhere", "html_url": "https://evil.test/a/zoo/pull/9" },
            { "title": null, "html_url": "https://github.com/a/zoo/pull/10" },
        ] });
        let pull = |note: &str| Pull {
            title: "Add ferrets".into(),
            url: "https://github.com/a/zoo/pull/7".into(),
            note: note.into(),
        };
        assert_eq!(read(&answer, None), [pull("a/zoo · draft")]);
        assert_eq!(read(&answer, Some("review requested")), [pull("a/zoo · draft · review requested")]);
        assert_eq!(read(&serde_json::json!({ "message": "limit" }), None), []);
    }

    #[test]
    fn accepts_only_names() {
        assert!(is_name("PierrunoYT") && is_name("a-b-1"));
        for name in ["", "a b", "a+is:issue", "a/b", "ä", &"a".repeat(40)] {
            assert!(!is_name(name), "{name}");
        }
    }
}
