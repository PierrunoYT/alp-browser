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
    text::one_line,
    version,
};

/// GitHub answers few searches of those who are not logged in.
const LIFETIME: Duration = Duration::from_secs(10 * 60);
/// How long to leave GitHub alone after it did not answer. It allows 60 questions an hour, and most cards need three.
const REST: Duration = Duration::from_secs(10 * 60);
/// How many people a card names.
const MAX_NAMES: usize = 3;
const MAX_NAME: usize = 40;
/// How many checks or reviews GitHub tells at once, and how often to ask for more of them.
const PAGE: usize = 100;
const MAX_PAGES: usize = 3;
/// How often to look whether the answer is there.
const WORKER_CHECK: Duration = Duration::from_millis(500);
const MAX_PULLS: usize = 30;
const WEBSITE: &str = "https://github.com/";

/// A pull request in a folder.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Pull {
    pub title: String,
    url: String,
    /// The repository, and what the user has to do with it.
    pub note: String,
    #[serde(skip)]
    pub author: Option<String>,
    /// When somebody opened it, such as `2026-12-24T18:00:00Z`.
    #[serde(skip)]
    pub opened: Option<String>,
}

/// What GitHub has told about the checks and reviews of a pull request.
pub enum Known<'a> {
    Yes(&'a [String]),
    NotYet,
    No,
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
    /// What cards tell about pull requests, by address, and when GitHub has said so.
    details: HashMap<String, (Instant, Vec<String>)>,
    details_worker: Option<(String, JoinHandle<io::Result<Vec<String>>>)>,
    /// Until when not to ask for more of them.
    rests: Option<Instant>,
}

impl Live {
    pub fn pull(&self, url: &str) -> Option<&Pull> {
        self.found.values().flat_map(|found| &found.pulls).find(|pull| pull.url == url)
    }

    pub fn details(&self, url: &str) -> Known<'_> {
        match self.details.get(url) {
            Some((_, lines)) => Known::Yes(lines),
            None if self.is_resting() => Known::No,
            None => Known::NotYet,
        }
    }

    fn is_resting(&self) -> bool {
        self.rests.is_some_and(|until| Instant::now() < until)
    }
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
    let query = format!("search/issues?per_page={MAX_PULLS}&sort=updated&q=is:pr+is:open+{who}");
    Ok(read(&get(&query)?, note))
}

/// Asks the public interface of GitHub.
fn get(query: &str) -> io::Result<Value> {
    // The settings of the user for `curl` could add something to the request.
    let output = platform::curl()
        .args(["--disable", "--silent", "--show-error", "--fail", "--proto", "=https", "--max-time", "30"])
        .args(["--max-filesize", "10000000", "--header", "Accept: application/vnd.github+json"])
        .args(["--user-agent", &format!("Alp/{}", version::CURRENT), &format!("https://api.github.com/{query}")])
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(String::from_utf8_lossy(&output.stderr).trim().to_owned()));
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

/// The repository and number in the address of a pull request.
fn place_of(url: &str) -> Option<(&str, &str)> {
    let (repository, number) = url.strip_prefix(WEBSITE)?.split_once("/pull/")?;
    let (owner, name) = repository.split_once('/')?;
    let is_part = |part: &str| {
        let is_safe = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
        !part.is_empty() && part != "." && part != ".." && part.bytes().all(is_safe)
    };
    let is_number = !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit());
    (is_part(owner) && is_part(name) && is_number).then_some((repository, number))
}

/// Reads the list at this place in the answers of GitHub, page by page. Also tells whether that is all of it.
fn read_pages(place: &str, ask: impl Fn(usize) -> io::Result<Value>) -> io::Result<(Vec<Value>, bool)> {
    let mut all = Vec::new();
    for page in 1..=MAX_PAGES {
        let mut answer = ask(page)?;
        let Some(Value::Array(list)) = answer.pointer_mut(place).map(Value::take) else {
            return Err(io::Error::other("there is no list in the answer"));
        };
        let is_last = list.len() < PAGE;
        all.extend(list);
        if is_last {
            return Ok((all, true));
        }
    }
    Ok((all, false))
}

/// Asks GitHub for the checks and reviews of a pull request.
fn ask_for_details(url: &str) -> io::Result<Vec<String>> {
    let (repository, number) = place_of(url).ok_or_else(|| io::Error::other("this is no pull request"))?;
    let commit = format!("repos/{repository}/commits/refs/pull/{number}/head");
    let get_pages = |place, list: String| read_pages(place, |page| get(&format!("{list}?per_page={PAGE}&page={page}")));
    let (runs, is_all) = get_pages("/check_runs", format!("{commit}/check-runs"))?;
    let checks = read_checks(&runs, is_all);
    // Some services only set a status, which is not among the others.
    let status = read_status(&get(&format!("{commit}/status?per_page=1"))?, checks.is_some());
    let (reviews, is_all) = get_pages("", format!("repos/{repository}/pulls/{number}/reviews"))?;
    // The last ones count, and those are missing.
    let reviews =
        if is_all { read_reviews(&reviews) } else { vec![format!("At least {} reviews", reviews.len())] };
    let mut lines: Vec<String> = checks.into_iter().chain(status).collect();
    if lines.is_empty() {
        lines.push("No checks".into());
    }
    lines.extend(reviews);
    Ok(lines)
}

fn count(number: usize, end: &str) -> String {
    format!("{number} check{} {end}", if number == 1 { "" } else { "s" })
}

/// What has become of the checks, if there are any. Without all of them, there may be more.
fn read_checks(runs: &[Value], is_all: bool) -> Option<String> {
    if runs.is_empty() {
        return None;
    }
    let is_passed = |run: &&Value| matches!(run["conclusion"].as_str(), Some("success" | "neutral" | "skipped"));
    let (done, running): (Vec<&Value>, Vec<&Value>) = runs.iter().partition(|run| run["status"] == "completed");
    let passed = done.iter().copied().filter(is_passed).count();
    let failed = done.len() - passed;
    let text = if failed > 0 {
        count(failed, "failed")
    } else if !running.is_empty() {
        count(running.len(), "running")
    } else {
        count(passed, "passed")
    };
    Some(if is_all { text } else { format!("At least {text}") })
}

/// What the services say that only set a status, if there are any. `has_others` tells whether the card also names other
/// checks.
fn read_status(answer: &Value, has_others: bool) -> Option<String> {
    answer["total_count"].as_u64().filter(|count| *count > 0)?;
    let end = match answer["state"].as_str()? {
        "success" => "passed",
        "pending" => "running",
        _ => "failed",
    };
    Some(format!("{} {end}", if has_others { "Other checks" } else { "Checks" }))
}

/// Who has approved the pull request or wants changes. Only the last word of each counts.
fn read_reviews(reviews: &[Value]) -> Vec<String> {
    let mut last: Vec<(&str, &str)> = Vec::new();
    for review in reviews {
        let (Some(name), Some(state)) = (review["user"]["login"].as_str(), review["state"].as_str()) else { continue };
        // A comment leaves the decision as it was.
        if matches!(state, "APPROVED" | "CHANGES_REQUESTED" | "DISMISSED") {
            last.retain(|(other, _)| *other != name);
            last.push((name, state));
        }
    }
    let line = |state: &str, text: &str| {
        let names: Vec<String> =
            last.iter().filter(|(_, other)| *other == state).map(|(name, _)| one_line(name, MAX_NAME)).collect();
        let more = names.len().saturating_sub(MAX_NAMES);
        let end = if more > 0 { format!(" and {more} more") } else { String::new() };
        (!names.is_empty()).then(|| format!("{text} {}{end}", names[..names.len() - more].join(", ")))
    };
    let lines = [line("CHANGES_REQUESTED", "Changes requested by"), line("APPROVED", "Approved by")];
    let lines: Vec<String> = lines.into_iter().flatten().collect();
    if lines.is_empty() { vec!["Not reviewed yet".to_owned()] } else { lines }
}

fn read(answer: &Value, note: Option<&str>) -> Vec<Pull> {
    let pulls = answer["items"].as_array().into_iter().flatten().filter_map(|item| {
        let (title, url) = (item["title"].as_str()?, item["html_url"].as_str()?);
        // `owner/name/pull/1` behind the website.
        let place = url.strip_prefix(WEBSITE)?;
        let repository = place.split("/pull/").next().filter(|repository| *repository != place)?;
        let draft = item["draft"].as_bool().unwrap_or_default().then_some("draft");
        let notes: Vec<&str> = [Some(repository), draft, note].into_iter().flatten().collect();
        Some(Pull {
            title: title.to_owned(),
            url: url.to_owned(),
            note: notes.join(" · "),
            author: item["user"]["login"].as_str().map(|name| one_line(name, MAX_NAME)),
            opened: item["created_at"].as_str().map(str::to_owned),
        })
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
        if !self.require_sidebar()? {
            return Ok(());
        }
        let id = self.take_folder_number();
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

    /// Asks for the checks and reviews of the pull request that has a card. Returns when to call this again, unless
    /// there is nothing to wait for.
    pub fn update_details(&mut self) -> wry::Result<Option<Instant>> {
        let now = Instant::now();
        if let Some((url, worker)) = self.live.details_worker.take_if(|(_, worker)| worker.is_finished()) {
            match worker.join().unwrap_or_else(|_| Err(io::Error::other("the worker has crashed"))) {
                Ok(lines) => {
                    self.live.details.insert(url, (now, lines));
                }
                Err(error) => {
                    eprintln!("alp: cannot ask GitHub about a pull request: {error}");
                    self.live.rests = Some(now + REST);
                }
            }
            self.fill_card()?;
        }
        if let Some(url) = self.carded_pull().filter(|_| !self.private && !self.live.is_resting()).map(str::to_owned)
            && self.live.details_worker.is_none()
        {
            self.live.details.retain(|_, (since, _)| since.elapsed() < LIFETIME);
            if !self.live.details.contains_key(&url) && self.live.pull(&url).is_some() {
                let asked = url.clone();
                self.live.details_worker = Some((url, thread::spawn(move || ask_for_details(&asked))));
            }
        }
        Ok(self.live.details_worker.is_some().then(|| now + WORKER_CHECK))
    }

    /// Goes to the tab with this pull request, or opens one.
    pub fn open_live(&mut self, url: &str) -> wry::Result<()> {
        if !url.starts_with(WEBSITE) {
            return Ok(());
        }
        let is_there = |tab: &crate::Tab| tab.space == self.space && tab.address() == url;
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
            { "title": "Add ferrets", "html_url": "https://github.com/a/zoo/pull/7", "draft": true,
              "user": { "login": "ann" }, "created_at": "2026-12-24T18:00:00Z" },
            { "title": "Not a pull request", "html_url": "https://github.com/a/zoo/issues/8" },
            { "title": "Elsewhere", "html_url": "https://evil.test/a/zoo/pull/9" },
            { "title": null, "html_url": "https://github.com/a/zoo/pull/10" },
        ] });
        let pull = |note: &str| Pull {
            title: "Add ferrets".into(),
            url: "https://github.com/a/zoo/pull/7".into(),
            note: note.into(),
            author: Some("ann".into()),
            opened: Some("2026-12-24T18:00:00Z".into()),
        };
        assert_eq!(read(&answer, None), [pull("a/zoo · draft")]);
        assert_eq!(read(&answer, Some("review requested")), [pull("a/zoo · draft · review requested")]);
        assert_eq!(read(&serde_json::json!({ "message": "limit" }), None), []);
    }

    #[test]
    fn sums_up_checks_and_reviews() {
        let checks = |runs: &[(&str, Option<&str>)]| {
            let runs: Vec<Value> = runs
                .iter()
                .map(|(status, conclusion)| serde_json::json!({ "status": status, "conclusion": conclusion }))
                .collect();
            read_checks(&runs, true)
        };
        let (passed, failed, running) =
            (("completed", Some("success")), ("completed", Some("timed_out")), ("in_progress", None));
        assert_eq!(checks(&[]), None);
        assert_eq!(checks(&[passed, ("completed", Some("skipped"))]).as_deref(), Some("2 checks passed"));
        assert_eq!(checks(&[passed, running]).as_deref(), Some("1 check running"));
        assert_eq!(checks(&[passed, running, failed]).as_deref(), Some("1 check failed"));
        let status = |count: u32, state: &str, has_others| {
            read_status(&serde_json::json!({ "state": state, "total_count": count }), has_others)
        };
        assert_eq!(status(0, "pending", true), None);
        assert_eq!(status(2, "error", false).as_deref(), Some("Checks failed"));
        assert_eq!(status(1, "failure", true).as_deref(), Some("Other checks failed"));

        let reviews = |reviews: &[(&str, &str)]| {
            let review = |(name, state): &(&str, &str)| serde_json::json!({ "user": { "login": name }, "state": state });
            read_reviews(&reviews.iter().map(review).collect::<Vec<_>>())
        };
        assert_eq!(reviews(&[("ann", "COMMENTED")]), ["Not reviewed yet"]);
        assert_eq!(
            reviews(&[("ann", "CHANGES_REQUESTED"), ("bob", "CHANGES_REQUESTED"), ("ann", "APPROVED"), ("ann", "COMMENTED")]),
            ["Changes requested by bob", "Approved by ann"]
        );
        let many = ["a", "b", "c", "d", "e"].map(|name| (name, "APPROVED"));
        assert_eq!(reviews(&many), ["Approved by a, b, c and 2 more"]);
    }

    #[test]
    fn reads_long_lists_to_their_end() {
        let runs = |total: usize| {
            let run = serde_json::json!({ "status": "completed", "conclusion": "success" });
            read_pages("/check_runs", |page| {
                let left = total.saturating_sub((page - 1) * PAGE).min(PAGE);
                Ok(serde_json::json!({ "check_runs": vec![run.clone(); left] }))
            })
            .unwrap()
        };
        for (total, text) in [(3, "3 checks passed"), (100, "100 checks passed"), (250, "250 checks passed"),
            (1000, "At least 300 checks passed")] {
            let (runs, is_all) = runs(total);
            assert_eq!(read_checks(&runs, is_all).as_deref(), Some(text));
        }
        let (reviews, is_all) = read_pages("", |_| Ok(serde_json::json!([{ "state": "APPROVED" }]))).unwrap();
        assert_eq!((reviews.len(), is_all), (1, true));
    }

    #[test]
    fn asks_only_about_pull_requests() {
        assert_eq!(place_of("https://github.com/a-b/zoo.js/pull/7"), Some(("a-b/zoo.js", "7")));
        for url in ["https://github.com/a/zoo/pull/7?x", "https://github.com/a/../pull/7", "https://evil.test/a/b/pull/7",
            "https://github.com/a/zoo/pull/", "https://github.com/a b/zoo/pull/7", "https://github.com/a/b/c/pull/7"] {
            assert_eq!(place_of(url), None, "{url}");
        }
    }

    #[test]
    fn accepts_only_names() {
        assert!(is_name("PierrunoYT") && is_name("a-b-1"));
        for name in ["", "a b", "a+is:issue", "a/b", "ä", &"a".repeat(40)] {
            assert!(!is_name(name), "{name}");
        }
    }
}
