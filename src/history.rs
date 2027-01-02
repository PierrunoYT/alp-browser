// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The visited pages, kept in the browser profile. Spaces with their own logins also have their own history.

use std::{
    cell::{RefCell, RefMut},
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{
    address::without_password,
    bookmarks::Bookmark,
    profile::{Search, lock, replace_file, with_suffix},
    session::SpaceId,
};

const MAX_PAGES: usize = 10_000;
const MAX_SUGGESTIONS: usize = 8;
/// How long after a visit a new title still belongs to it. Some pages keep changing theirs.
const TITLE_SECONDS: u64 = 10;
const WEEK: f64 = 7.0 * 24.0 * 60.0 * 60.0;
/// The longest period that `clear_last` is used for.
const LONGEST_PERIOD: u64 = 24 * 60 * 60;
/// Of earlier visits that are closer together than this, only the first one is remembered.
const VISIT_GAP: u64 = 10 * 60;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VisitedPage {
    pub url: String,
    pub title: String,
    /// The last visit, in seconds since 1970.
    pub time: u64,
    visits: u32,
    /// Earlier visits. Clearing the last hours goes back to one of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    past: Vec<PastVisit>,
}

/// The time of a visit, how many there had been by then, and the title of the page.
type PastVisit = (u64, u32, String);

impl VisitedPage {
    /// A visit at this time, after those that `before` stands for.
    fn after(before: Option<Self>, url: &str, title: &str, time: u64) -> Self {
        let visits = before.as_ref().map_or(0, |page| page.visits).saturating_add(1);
        let past = before.map(|page| page.remember(time)).unwrap_or_default();
        Self { url: url.to_owned(), title: title.to_owned(), time, visits, past }
    }

    /// How much the user goes there. Old visits count less.
    fn weight(&self, now: u64) -> f64 {
        let weeks = now.saturating_sub(self.time) as f64 / WEEK;
        f64::from(self.visits) / (1.0 + weeks)
    }

    /// The visits to remember after another one at this time.
    fn remember(self, now: u64) -> Vec<PastVisit> {
        let mut past = self.past;
        // The clock may have been wrong.
        past.retain(|(time, ..)| *time <= now);
        let is_apart = past.last().is_none_or(|(time, ..)| self.time.saturating_sub(*time) >= VISIT_GAP);
        if is_apart && self.time <= now {
            past.push((self.time, self.visits, self.title));
        }
        // Only the last one of those that no period reaches matters.
        let start = now.saturating_sub(LONGEST_PERIOD);
        let old = past.iter().take_while(|(time, ..)| *time < start).count();
        past.drain(..old.saturating_sub(1));
        past
    }

    /// Goes back to the last visit before this time. Returns `None` if none is known.
    fn before(mut self, time: u64) -> Option<Self> {
        let last = self.past.iter().rposition(|(past, ..)| *past < time)?;
        self.past.truncate(last + 1);
        (self.time, self.visits, self.title) = self.past.pop()?;
        Some(self)
    }
}

/// A page that the user has visited with another browser.
#[derive(Debug, PartialEq)]
pub struct OldVisit(VisitedPage);

impl OldVisit {
    /// `time` is the last visit, in seconds since 1970.
    pub fn new(url: String, title: String, time: i64, visits: i64) -> Self {
        let time = u64::try_from(time).unwrap_or_default();
        let visits = u32::try_from(visits.max(1)).unwrap_or(u32::MAX);
        Self(VisitedPage { url, title, time, visits, past: Vec::new() })
    }
}

/// The history of each of the logins, which are named by the space that they belong to, or `None` for those that
/// spaces share by default.
pub struct Histories {
    folder: PathBuf,
    /// Those that were needed so far.
    open: RefCell<HashMap<Option<SpaceId>, History>>,
}

impl Histories {
    pub fn new(folder: &Path) -> Self {
        Self { folder: folder.to_owned(), open: RefCell::default() }
    }

    /// Reads the file the first time. Drop the result before asking for another one.
    pub fn of(&self, logins: Option<SpaceId>) -> RefMut<'_, History> {
        RefMut::map(self.open.borrow_mut(), |open| {
            open.entry(logins).or_insert_with(|| History::open(&self.folder, logins))
        })
    }

    /// Takes over what another running Alp has changed. Returns whether it has.
    pub fn reload(&mut self) -> bool {
        let mut changed = false;
        for history in self.open.get_mut().values_mut() {
            changed |= history.reload().unwrap_or_else(|error| {
                eprintln!("alp: cannot read the history: {error}");
                false
            });
        }
        changed
    }

    /// Deletes the history of a space whose logins are deleted, too.
    pub fn remove_profile(&mut self, id: SpaceId) -> io::Result<()> {
        self.open.get_mut().remove(&Some(id));
        let path = file_of(&self.folder, Some(id));
        // If Alp was stopped while it wrote, the new file is still there.
        for file in [with_suffix(&path, ".new"), with_suffix(&path, ".lock"), path] {
            fs::remove_file(file).or_else(|error| match error.kind() {
                io::ErrorKind::NotFound => Ok(()),
                _ => Err(error),
            })?;
        }
        Ok(())
    }
}

fn file_of(folder: &Path, logins: Option<SpaceId>) -> PathBuf {
    match logins {
        Some(id) => folder.join(format!("history-{id}.jsonl")),
        None => folder.join("history.jsonl"),
    }
}

/// The file has one page per line. A visit adds a line, which replaces the earlier ones of that page.
pub struct History {
    path: PathBuf,
    /// What tells whether the file has changed since `reload` read it.
    stamp: Option<(SystemTime, u64)>,
    /// The last one was visited last.
    pages: Vec<VisitedPage>,
}

impl History {
    fn open(folder: &Path, logins: Option<SpaceId>) -> Self {
        let path = file_of(folder, logins);
        let stamp = stamp(&path);
        let tidy = || {
            let _lock = lock(&path)?;
            let (pages, untidy) = read(&path)?;
            if untidy {
                write(&path, &pages)?;
            }
            Ok(pages)
        };
        let pages = tidy().unwrap_or_else(|error: io::Error| {
            eprintln!("alp: cannot read the history: {error}");
            Vec::new()
        });
        Self { path, stamp, pages }
    }

    /// Takes over what another running Alp has changed. Returns whether it has.
    pub fn reload(&mut self) -> io::Result<bool> {
        // Taken first, so that a change while reading counts as a new one.
        let stamp = stamp(&self.path);
        if stamp == self.stamp {
            return Ok(false);
        }
        let (pages, _) = read(&self.path)?;
        self.stamp = stamp;
        let changed = pages != self.pages;
        self.pages = pages;
        Ok(changed)
    }

    /// When the page was visited last, in seconds since 1970.
    pub fn last_visit(&self, url: &str) -> Option<u64> {
        let url = without_password(url);
        self.pages.iter().rfind(|page| page.url == *url).map(|page| page.time)
    }

    /// Locks the file, and takes over what another running Alp has changed. Without that, nothing is read, as this
    /// takes long for a full history.
    fn lock(&mut self) -> io::Result<File> {
        let lock = lock(&self.path)?;
        self.reload()?;
        Ok(lock)
    }

    /// Adds a visit to the file, which must be locked, and to the pages.
    fn add(&mut self, page: VisitedPage) -> io::Result<()> {
        let saved = append(&self.path, &page);
        self.pages.push(page);
        self.stamp = stamp(&self.path);
        saved
    }

    pub fn visit(&mut self, url: &str, title: &str) -> io::Result<()> {
        let url = without_password(url);
        // If the file cannot be used, this window still knows the visit.
        let lock = self.lock();
        let index = self.pages.iter().rposition(|page| page.url == *url);
        let before = index.map(|index| self.pages.remove(index));
        let page = VisitedPage::after(before, &url, title, now());
        match lock {
            Ok(_lock) => self.add(page),
            Err(error) => {
                self.pages.push(page);
                Err(error)
            }
        }
    }

    /// Corrects the title of a page that was visited just now.
    pub fn set_title(&mut self, url: &str, title: &str) -> io::Result<()> {
        let url = without_password(url);
        let recent = now().saturating_sub(TITLE_SECONDS);
        let index = self.pages.iter().rposition(|page| page.url == *url).filter(|index| {
            let page = &self.pages[*index];
            page.time >= recent && page.title != title
        });
        let Some(index) = index else { return Ok(()) };
        let visit = (self.pages[index].time, self.pages[index].visits);
        let _lock = self.lock()?;
        // Another running Alp may have removed the page, which must not come back, or visited it since. The
        // count tells visits in the same second apart.
        let is_same = |page: &VisitedPage| page.url == *url && (page.time, page.visits) == visit;
        let Some(index) = self.pages.iter().rposition(is_same) else { return Ok(()) };
        let mut page = self.pages.remove(index);
        page.title = title.to_owned();
        self.add(page)
    }

    pub fn remove(&mut self, url: &str) -> io::Result<()> {
        let _lock = lock(&self.path)?;
        // Another running Alp may have added pages.
        let (mut pages, _) = read(&self.path)?;
        pages.retain(|page| page.url != url);
        write(&self.path, &pages)?;
        self.pages = pages;
        Ok(())
    }

    /// Forgets the visits of these last hours. Pages stay if they are known to have been visited before.
    pub fn clear_last(&mut self, hours: u32) -> io::Result<()> {
        let now = now();
        let since = now.saturating_sub(u64::from(hours) * 60 * 60);
        let _lock = lock(&self.path)?;
        // Another running Alp may have added pages.
        let (pages, _) = read(&self.path)?;
        let mut kept = Vec::new();
        let mut next = now;
        for page in pages.into_iter().rev() {
            // The clock was fast during a visit in the future. All that is known is that it came before the next one.
            next = if page.time > now { next } else { page.time };
            if next < since {
                kept.push((next, page));
            } else if let Some(page) = page.before(since) {
                kept.push((page.time, page));
            }
        }
        kept.reverse();
        kept.sort_by_key(|(time, _)| *time);
        let pages: Vec<_> = kept.into_iter().map(|(_, page)| page).collect();
        write(&self.path, &pages)?;
        self.pages = pages;
        Ok(())
    }

    /// Adds the pages of another browser that are not in the history yet. Returns how many of these it keeps.
    pub fn import(&mut self, visits: Vec<OldVisit>) -> io::Result<usize> {
        let _lock = lock(&self.path)?;
        // Another running Alp may have added pages.
        let (mut pages, _) = read(&self.path)?;
        let known: HashSet<String> = pages.iter().map(|page| page.url.clone()).collect();
        let mut new = HashSet::new();
        let now = now();
        for OldVisit(mut page) in visits {
            page.url = without_password(&page.url).into_owned();
            page.time = page.time.min(now);
            let is_page = page.url.starts_with("http://") || page.url.starts_with("https://");
            if is_page && !known.contains(&page.url) && new.insert(page.url.clone()) {
                pages.push(page);
            }
        }
        pages.sort_by_key(|page| page.time);
        pages.drain(..pages.len().saturating_sub(MAX_PAGES));
        let added = pages.iter().filter(|page| new.contains(&page.url)).count();
        write(&self.path, &pages)?;
        self.pages = pages;
        Ok(added)
    }

    pub fn clear(&mut self) -> io::Result<()> {
        let _lock = lock(&self.path)?;
        write(&self.path, &[])?;
        self.pages.clear();
        Ok(())
    }

    /// The matching pages, starting with the last visit.
    pub fn search(&self, search: &Search) -> impl Iterator<Item = &VisitedPage> {
        self.pages.iter().rev().filter(|page| search.matches(&page.title, &page.url))
    }

    /// The best pages for what the user has typed in the address bar so far. `others` are the bookmarks and
    /// the open tabs, which count more than a few visits.
    pub fn suggest<'a>(
        &'a self,
        input: &str,
        others: impl IntoIterator<Item = &'a Bookmark>,
    ) -> Vec<Bookmark> {
        let input = input.trim().to_lowercase();
        if input.is_empty() {
            return Vec::new();
        }
        let input = short(&input);
        let (search, now) = (Search::new(input), now());
        let starts = |url: &str| short(url).starts_with(input);
        let mut found: HashMap<&str, (&str, bool, f64)> = HashMap::new();
        for page in self.search(&search) {
            found.insert(&page.url, (&page.title, starts(&page.url), page.weight(now)));
        }
        for Bookmark { title, url } in others {
            if search.matches(title, url) {
                found.entry(url).or_insert((title, starts(url), 0.0)).2 += 5.0;
            }
        }
        let mut found: Vec<_> = found.into_iter().collect();
        found.sort_by(|(a_url, (_, a_starts, a)), (b_url, (_, b_starts, b))| {
            b_starts.cmp(a_starts).then(b.total_cmp(a)).then(a_url.cmp(b_url))
        });
        let best = found.into_iter().take(MAX_SUGGESTIONS);
        best.map(|(url, (title, ..))| Bookmark { title: title.into(), url: url.into() }).collect()
    }

    /// Leaves only the bookmarks that the user visits most, in the order that they had.
    pub fn keep_most_used(&self, bookmarks: &mut Vec<&Bookmark>, count: usize) {
        if bookmarks.len() <= count {
            return;
        }
        // Bookmarks often have an address that leads to a slightly different one.
        let same = |url: &'_ str| short(url).trim_end_matches('/').to_owned();
        let mut weights: HashMap<String, f64> = bookmarks.iter().map(|bookmark| (same(&bookmark.url), 0.0)).collect();
        let now = now();
        for page in &self.pages {
            if let Some(weight) = weights.get_mut(short(&page.url).trim_end_matches('/')) {
                *weight += page.weight(now);
            }
        }
        let mut best: Vec<_> = bookmarks.iter().map(|bookmark| weights[&same(&bookmark.url)]).enumerate().collect();
        best.sort_by(|(_, a), (_, b)| b.total_cmp(a));
        best.truncate(count);
        best.sort_by_key(|(index, _)| *index);
        *bookmarks = best.into_iter().map(|(index, _)| bookmarks[index]).collect();
    }
}

fn append(path: &Path, page: &VisitedPage) -> io::Result<()> {
    let mut line = serde_json::to_vec(page)?;
    line.push(b'\n');
    let mut file = OpenOptions::new().create(true).truncate(false).read(true).write(true).open(path)?;
    let end = file.seek(SeekFrom::End(0))?;
    if end > 0 {
        // Another running Alp may have stopped while it wrote.
        let mut last = [0];
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
        if last != *b"\n" {
            line.insert(0, b'\n');
        }
    }
    file.write_all(&line).inspect_err(|_| {
        // The next visit must not continue an incomplete line, as on a full disk.
        let _ = file.set_len(end);
    })
}

/// Which of the open tabs to offer for a suggested address. Several can show it with different titles, so the
/// one that fits what the user has typed goes first.
pub fn find_tab(input: &str, url: &str, open: &[Bookmark]) -> Option<usize> {
    let input = input.trim().to_lowercase();
    let search = Search::new(short(&input));
    let same = |tab: &&Bookmark| tab.url == url;
    let fits = |tab: &Bookmark| same(&tab) && search.matches(&tab.title, &tab.url);
    open.iter().position(fits).or_else(|| open.iter().position(|tab| same(&tab)))
}

/// What people type of an address.
fn short(url: &str) -> &str {
    let url = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).unwrap_or(url);
    url.strip_prefix("www.").unwrap_or(url)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs())
}

/// The date and size of the file, or `None` if there is none.
fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let file = fs::metadata(path).ok()?;
    Some((file.modified().ok()?, file.len()))
}

/// Returns the pages from the first to the last visit, and whether the file should be written anew.
fn read(path: &Path) -> io::Result<(Vec<VisitedPage>, bool)> {
    // Not as text, because an incomplete line may end within a character.
    let bytes = match fs::read(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        bytes => bytes?,
    };
    let mut pages = HashMap::new();
    let mut lines = 0;
    // The last line is incomplete if Alp was stopped while writing it. The next visit must not go there.
    let incomplete = !bytes.is_empty() && !bytes.ends_with(b"\n");
    let parsed = bytes.split(|byte| *byte == b'\n');
    for page in parsed.filter_map(|line| serde_json::from_slice::<VisitedPage>(line).ok()) {
        lines += 1;
        pages.insert(page.url.clone(), (lines, page));
    }
    let mut pages: Vec<_> = pages.into_values().collect();
    pages.sort_by_key(|(line, _)| *line);
    let excess = pages.len().saturating_sub(MAX_PAGES);
    let untidy = incomplete || lines > 2 * pages.len() || excess > 0;
    pages.drain(..excess);
    Ok((pages.into_iter().map(|(_, page)| page).collect(), untidy))
}

fn write(path: &Path, pages: &[VisitedPage]) -> io::Result<()> {
    let mut lines = Vec::new();
    for page in pages {
        serde_json::to_writer(&mut lines, page)?;
        lines.push(b'\n');
    }
    replace_file(path, &lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_most_used_bookmarks_in_their_order() {
        let folder = Folder::new("history-most-used");
        let mut history = History::open(&folder.0, None);
        for url in ["https://www.c.test/", "https://a.test/", "https://www.c.test/", "https://other.test/"] {
            history.visit(url, "Page").unwrap();
        }
        let bookmark = |url: &str| Bookmark { title: "Page".into(), url: url.into() };
        let all = ["https://z.test/", "https://a.test/", "https://b.test/", "http://c.test"].map(bookmark);
        let kept = |count| {
            let mut kept: Vec<_> = all.iter().collect();
            history.keep_most_used(&mut kept, count);
            kept.into_iter().map(|bookmark| bookmark.url.as_str()).collect::<Vec<_>>()
        };
        assert_eq!(kept(1), ["http://c.test"]);
        assert_eq!(kept(2), ["https://a.test/", "http://c.test"]);
        // Those that were never visited fill the rest.
        assert_eq!(kept(3), ["https://z.test/", "https://a.test/", "http://c.test"]);
        assert_eq!(kept(4).len(), 4);
    }

    #[test]
    fn imports_only_new_pages() {
        let folder = Folder::new("history-import");
        let mut history = History::open(&folder.0, None);
        history.visit("https://mail.test/", "Mail").unwrap();
        let old = |url: &str, time| OldVisit::new(url.into(), "Old".into(), time, 0);
        let visits = vec![old("https://mail.test/", 5), old("https://me:secret@b.test/", 9), old("https://a.test/", 7)];
        assert_eq!(history.import(visits).unwrap(), 2);
        assert_eq!(history.import(vec![old("chrome://settings", 5), old("https://a.test/", 5)]).unwrap(), 0);
        let urls: Vec<_> = History::open(&folder.0, None).pages.into_iter().map(|page| page.url).collect();
        assert_eq!(urls, ["https://a.test/", "https://b.test/", "https://mail.test/"]);
    }

    #[test]
    fn counts_only_imported_pages_that_stay() {
        let folder = Folder::new("history-full");
        let mut history = History::open(&folder.0, None);
        let old = |number: usize| OldVisit::new(format!("https://a.test/{number}"), "A".into(), number as i64, 1);
        assert_eq!(history.import((10..MAX_PAGES + 8).map(old).collect()).unwrap(), MAX_PAGES - 2);
        // There is only room for the last two.
        assert_eq!(history.import((0..10).map(old).collect()).unwrap(), 2);
    }

    #[test]
    fn a_cleared_visit_takes_its_title_along() {
        const HOUR: u64 = 60 * 60;
        let folder = Folder::new("history-title");
        let mut history = History::open(&folder.0, None);
        let start = now();
        let visit = |page, title, age| VisitedPage::after(page, "https://mail.test/", title, start - age);
        let page = visit(Some(visit(None, "Inbox", 3 * HOUR)), "Secret news", 60);
        write(&history.path, &[page]).unwrap();
        history.clear_last(1).unwrap();
        assert_eq!(found(&history, ""), ["Inbox"]);
        assert!(!fs::read_to_string(&history.path).unwrap().contains("Secret"));
    }

    #[test]
    fn new_titles_do_not_bring_removed_pages_back() {
        let folder = Folder::new("history-removed");
        let mut history = History::open(&folder.0, None);
        history.visit("https://mail.test/", "Mail").unwrap();
        history.set_title("https://mail.test/", "Mail (1)").unwrap();
        assert_eq!(History::open(&folder.0, None).pages[0].title, "Mail (1)");
        // Another running Alp.
        History::open(&folder.0, None).clear().unwrap();
        history.set_title("https://mail.test/", "Mail (2)").unwrap();
        assert!(History::open(&folder.0, None).pages.is_empty());
    }

    #[test]
    fn learns_what_other_windows_have_cleared() {
        let folder = Folder::new("history-reload");
        let mut one = History::open(&folder.0, None);
        one.visit("https://a.test/", "One").unwrap();
        one.visit("https://b.test/", "Two").unwrap();
        // Its own visits are no news.
        assert!(!one.reload().unwrap());
        let mut two = History::open(&folder.0, None);
        two.remove("https://a.test/").unwrap();
        assert!(one.reload().unwrap());
        assert_eq!(found(&one, ""), ["Two"]);
        two.clear().unwrap();
        assert!(one.reload().unwrap());
        assert!(found(&one, "").is_empty());
        assert!(!one.reload().unwrap());
    }

    #[test]
    fn clears_only_the_last_hours() {
        let folder = Folder::new("history-hours");
        let page = |name: &str, age: u64| VisitedPage {
            url: format!("https://{name}.test/"),
            title: name.into(),
            time: now() - age,
            visits: 1,
            past: Vec::new(),
        };
        let mut history = History::open(&folder.0, None);
        write(&history.path, &[page("old", 25 * 3600), page("today", 2 * 3600)]).unwrap();
        // Another running Alp.
        History::open(&folder.0, None).visit("https://new.test/", "new").unwrap();
        history.clear_last(1).unwrap();
        assert_eq!(found(&history, ""), ["today", "old"]);
        history.clear_last(24).unwrap();
        assert_eq!(found(&History::open(&folder.0, None), ""), ["old"]);
    }

    #[test]
    fn keeps_what_was_visited_before_the_last_hours() {
        const HOUR: u64 = 60 * 60;
        let folder = Folder::new("history-earlier");
        let mut history = History::open(&folder.0, None);
        let start = now();
        let visit = |page, age| Some(VisitedPage::after(page, "https://a.test/", "A", start - age));
        // The third one is too close to the second one to be remembered.
        let ages = [50 * HOUR, 30 * HOUR, 30 * HOUR - 60, 3 * HOUR, 60];
        let page = ages.into_iter().fold(None, visit).unwrap();
        assert_eq!(page.visits, 5);
        assert_eq!(page.past, [(start - 30 * HOUR, 2, "A".into()), (start - 3 * HOUR, 4, "A".into())]);
        let new = VisitedPage::after(None, "https://b.test/", "B", start - 2 * HOUR);
        write(&history.path, &[new, page]).unwrap();

        history.clear_last(1).unwrap();
        // The other page was visited after what is left of this one.
        assert_eq!(found(&history, ""), ["B", "A"]);
        assert_eq!((history.pages[0].time, history.pages[0].visits), (start - 3 * HOUR, 4));
        history.clear_last(24).unwrap();
        let saved = History::open(&folder.0, None).pages;
        assert_eq!(saved.len(), 1);
        assert_eq!((saved[0].time, saved[0].visits), (start - 30 * HOUR, 2));
    }

    #[test]
    fn clears_visits_with_a_wrong_clock_by_their_order() {
        let folder = Folder::new("history-clock");
        let mut history = History::open(&folder.0, None);
        let page = |name: &str, time| VisitedPage::after(None, &format!("https://{name}.test/"), name, time);
        let (future, old) = (now() + 48 * 3600, now() - 2 * 3600);
        write(&history.path, &[page("before", future), page("old", old), page("last", future)]).unwrap();
        history.clear_last(1).unwrap();
        assert_eq!(found(&history, ""), ["old", "before"]);
    }

    #[test]
    fn counts_the_visits_of_all_windows() {
        let folder = Folder::new("history-windows");
        let mut one = History::open(&folder.0, None);
        let mut two = History::open(&folder.0, None);
        one.visit("https://a.test/", "One").unwrap();
        two.visit("https://a.test/", "Two").unwrap();
        // Belongs to the first visit, even within the same second.
        one.set_title("https://a.test/", "Late").unwrap();
        let saved = &History::open(&folder.0, None).pages[0];
        assert_eq!((&*saved.title, saved.visits), ("Two", 2));
        // The page is still there.
        assert_eq!(found(&one, ""), ["Two"]);
        one.visit("https://a.test/", "One").unwrap();
        assert_eq!(History::open(&folder.0, None).pages[0].visits, 3);
    }

    #[test]
    fn finds_the_tab_with_the_title_that_was_typed() {
        let tab = |title: &str, url: &str| Bookmark { title: title.into(), url: url.into() };
        let mail = "https://mail.test/";
        let open = [tab("Rust", "https://rust.test/"), tab("Inbox", mail), tab("Drafts", mail)];
        assert_eq!(find_tab("Drafts", mail, &open), Some(2));
        assert_eq!(find_tab("inbox", mail, &open), Some(1));
        assert_eq!(find_tab("https://mail", mail, &open), Some(1));
        // Only the history knows this title.
        assert_eq!(find_tab("Sent", mail, &open), Some(1));
        assert_eq!(find_tab("Rust", "https://other.test/", &open), None);
    }

    fn titles(histories: &Histories, logins: Option<SpaceId>) -> Vec<String> {
        found(&histories.of(logins), "")
    }

    #[test]
    fn profiles_do_not_know_the_pages_of_others() {
        let folder = Folder::new("history-profiles");
        // As an earlier version has left it.
        History::open(&folder.0, None).visit("https://shared.test/", "Shared").unwrap();
        let histories = Histories::new(&folder.0);
        histories.of(Some(0)).visit("https://main.test/", "Main").unwrap();
        histories.of(Some(7)).visit("https://work.test/", "Work").unwrap();
        let old = OldVisit::new("https://old.test/".into(), "Old".into(), 5, 1);
        assert_eq!(histories.of(Some(7)).import(vec![old]).unwrap(), 1);

        // Also after a restart.
        for histories in [histories, Histories::new(&folder.0)] {
            assert_eq!(titles(&histories, None), ["Shared"]);
            assert_eq!(titles(&histories, Some(0)), ["Main"]);
            assert_eq!(titles(&histories, Some(7)), ["Work", "Old"]);
            assert!(titles(&histories, Some(8)).is_empty());
            assert!(histories.of(Some(0)).suggest("work", []).is_empty());
            assert_eq!(histories.of(Some(7)).suggest("work", []).len(), 1);
            assert_eq!(histories.of(Some(0)).last_visit("https://work.test/"), None);
        }
    }

    #[test]
    fn clears_only_the_history_of_one_profile() {
        let folder = Folder::new("history-profiles-clear");
        let histories = Histories::new(&folder.0);
        for (logins, title) in [(None, "Shared"), (Some(0), "Main"), (Some(7), "Work")] {
            histories.of(logins).visit("https://same.test/", title).unwrap();
        }
        histories.of(Some(0)).clear_last(1).unwrap();
        histories.of(None).clear().unwrap();
        for histories in [histories, Histories::new(&folder.0)] {
            assert!(titles(&histories, None).is_empty());
            assert!(titles(&histories, Some(0)).is_empty());
            assert_eq!(titles(&histories, Some(7)), ["Work"]);
        }
    }

    #[test]
    fn a_removed_profile_leaves_no_history() {
        let folder = Folder::new("history-profiles-remove");
        let mut histories = Histories::new(&folder.0);
        for (logins, title) in [(None, "Shared"), (Some(0), "Main"), (Some(7), "Work")] {
            histories.of(logins).visit("https://same.test/", title).unwrap();
        }
        fs::write(folder.0.join("history-0.jsonl.new"), "left").unwrap();
        histories.remove_profile(0).unwrap();
        let mut files = fs::read_dir(&folder.0).unwrap().map(|file| file.unwrap().file_name());
        assert!(!files.any(|name| name.to_string_lossy().starts_with("history-0.")));
        // There is nothing left to delete.
        histories.remove_profile(0).unwrap();
        assert!(titles(&histories, Some(0)).is_empty());
        assert_eq!(titles(&histories, None), ["Shared"]);
        assert_eq!(titles(&histories, Some(7)), ["Work"]);
    }

    #[test]
    fn learns_what_other_windows_have_changed_in_any_profile() {
        let folder = Folder::new("history-profiles-reload");
        let mut one = Histories::new(&folder.0);
        one.of(None).visit("https://a.test/", "Shared").unwrap();
        one.of(Some(7)).visit("https://a.test/", "Work").unwrap();
        assert!(!one.reload());
        Histories::new(&folder.0).of(Some(7)).clear().unwrap();
        assert!(one.reload());
        assert!(titles(&one, Some(7)).is_empty());
        assert_eq!(titles(&one, None), ["Shared"]);
        assert!(!one.reload());
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("alp-{name}-{}", std::process::id()));
            fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn found(history: &History, query: &str) -> Vec<String> {
        history.search(&Search::new(query)).map(|page| page.title.clone()).collect()
    }

    #[test]
    fn keeps_each_page_once_across_restarts() {
        let folder = Folder::new("history");
        let mut history = History::open(&folder.0, None);
        history.visit("https://a.test/", "").unwrap();
        history.set_title("https://a.test/", "First").unwrap();
        history.visit("https://me:secret@b.test/", "Second").unwrap();
        history.visit("https://a.test/", "First").unwrap();
        // As if Alp stopped while it wrote.
        let file = folder.0.join("history.jsonl");
        OpenOptions::new().append(true).open(&file).unwrap().write_all(b"{\"url\":\"ht").unwrap();

        let mut history = History::open(&folder.0, None);
        assert_eq!(found(&history, ""), ["First", "Second"]);
        assert_eq!(found(&history, "SECOND b.test"), ["Second"]);
        assert_eq!(history.pages[1].visits, 2);
        assert!(!fs::read_to_string(&file).unwrap().contains("secret"));

        history.remove("https://a.test/").unwrap();
        assert_eq!(found(&History::open(&folder.0, None), ""), ["Second"]);
        history.clear().unwrap();
        assert!(found(&History::open(&folder.0, None), "").is_empty());
    }

    #[test]
    fn a_visit_after_an_incomplete_line_is_not_lost() {
        let folder = Folder::new("history-line");
        // Stops within the two bytes of an "ä".
        fs::write(folder.0.join("history.jsonl"), b"{\"url\":\"ht\",\"title\":\"\xc3").unwrap();
        History::open(&folder.0, None).visit("https://a.test/", "First").unwrap();
        History::open(&folder.0, None).visit("https://b.test/", "Second").unwrap();
        assert_eq!(found(&History::open(&folder.0, None), ""), ["Second", "First"]);

        // Another window stops while this one is open.
        let mut open = History::open(&folder.0, None);
        let mut file = OpenOptions::new().append(true).open(folder.0.join("history.jsonl")).unwrap();
        file.write_all(b"{\"url\":\"ht").unwrap();
        open.visit("https://c.test/", "Third").unwrap();
        assert_eq!(found(&History::open(&folder.0, None), ""), ["Third", "Second", "First"]);
    }

    #[test]
    fn suggests_addresses_that_start_like_the_input_first() {
        let folder = Folder::new("suggestions");
        let mut history = History::open(&folder.0, None);
        for _ in 0..9 {
            history.visit("https://news.test/rust", "News about Rust").unwrap();
        }
        history.visit("https://www.rust.test/", "The language").unwrap();
        history.visit("https://rust.test/book", "The book").unwrap();
        history.visit("https://rust.test/book", "The book").unwrap();
        let bookmark = Bookmark { title: "Rust game".into(), url: "https://game.test/".into() };
        let suggest = |input: &str| -> Vec<String> {
            let found = history.suggest(input, [&bookmark]);
            found.into_iter().map(|page| page.title).collect()
        };
        assert_eq!(suggest("Rust"), ["The book", "The language", "News about Rust", "Rust game"]);
        assert_eq!(suggest("https://www.rust.test/b"), ["The book"]);
        assert!(suggest(" ").is_empty());
    }
}
