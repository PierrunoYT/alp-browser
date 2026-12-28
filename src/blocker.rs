// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Ad blocking with the lists that uBlock Origin uses by default. WebKit gets them and blocks by itself.
//! WebView2 cannot do that, so Alp checks each request there.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant, SystemTime},
};

use adblock::{
    FilterSet,
    filters::cosmetic,
    lists::{ParseOptions, RuleTypes},
    request::Request,
    resources::PermissionMask,
    url_parser::parse_url,
};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::{
    TabId,
    boosts::Boosts,
    directives::translate,
    platform,
    profile::{lock, read_json, replace_file},
};

#[derive(Clone, Copy)]
struct List<'a> {
    file: &'a str,
    url: &'a str,
    /// Whether its rules may run the scripts that can change anything on a page. As in uBlock Origin, only
    /// its own lists may.
    trusted: bool,
}

const LISTS: [List<'static>; 9] = [
    List {
        file: "ublock-filters.txt",
        url: "https://ublockorigin.github.io/uAssets/filters/filters.min.txt",
        trusted: true,
    },
    List {
        file: "ublock-badware.txt",
        url: "https://ublockorigin.github.io/uAssets/filters/badware.min.txt",
        trusted: true,
    },
    List {
        file: "ublock-privacy.txt",
        url: "https://ublockorigin.github.io/uAssets/filters/privacy.min.txt",
        trusted: true,
    },
    List {
        file: "ublock-quick-fixes.txt",
        url: "https://ublockorigin.github.io/uAssets/filters/quick-fixes.min.txt",
        trusted: true,
    },
    List {
        file: "ublock-unbreak.txt",
        url: "https://ublockorigin.github.io/uAssets/filters/unbreak.min.txt",
        trusted: true,
    },
    List {
        file: "easylist.txt",
        url: "https://ublockorigin.github.io/uAssets/thirdparties/easylist.txt",
        trusted: false,
    },
    List {
        file: "easyprivacy.txt",
        url: "https://ublockorigin.github.io/uAssets/thirdparties/easyprivacy.txt",
        trusted: false,
    },
    List {
        file: "urlhaus.txt",
        url: "https://malware-filter.gitlab.io/urlhaus-filter/urlhaus-filter-agh-online.txt",
        trusted: false,
    },
    List {
        file: "peter-lowe.txt",
        url: "https://pgl.yoyo.org/adservers/serverlist.php?hostformat=adblockplus&showintro=1&mimetype=plaintext",
        trusted: false,
    },
];
/// Sites change to get around the rules, and the lists follow within hours. Lists that are still the same
/// are not downloaded again.
const LIST_LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);
/// In bytes. The largest default list has a twentieth of this.
const MAX_LIST_SIZE: &str = "50000000";
const RETRY: Duration = Duration::from_secs(10 * 60);
const CHECK_AGAIN: Duration = Duration::from_secs(60 * 60);
/// How often to look whether the worker has finished.
const WORKER_CHECK: Duration = Duration::from_millis(50);
/// How long the first tab waits for the lists at most. Reading them takes a third of that.
#[cfg(windows)]
const MAX_WAIT: Duration = Duration::from_millis(500);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Settings {
    enabled: bool,
    /// Where the user allows ads, without `www.`.
    allowed_sites: Vec<String>,
    /// Written by the user or made with the element picker, one per line.
    #[serde(default)]
    rules: String,
    /// The addresses of the lists that the user added.
    #[serde(default)]
    lists: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { enabled: true, allowed_sites: Vec::new(), rules: String::new(), lists: Vec::new() }
    }
}

/// The lists that the user added.
#[derive(Clone)]
struct AddedList {
    file: String,
    url: String,
}

impl AddedList {
    fn new(url: &str) -> Self {
        let mut hasher = DefaultHasher::new();
        url.hash(&mut hasher);
        Self { file: format!("added-{:016x}.txt", hasher.finish()), url: url.to_owned() }
    }
}

fn all_lists(added: &[AddedList]) -> impl Iterator<Item = List<'_>> {
    let added = added.iter().map(|AddedList { file, url }| List { file, url, trusted: false });
    LISTS.into_iter().chain(added)
}

/// The rules of a list that apply to Alp, and whether it is trusted.
pub type ListText = (String, bool);

/// What the worker has done.
struct Update {
    /// Missing if the lists are the same as before.
    list: Option<platform::PreparedList>,
    /// When it started to read the lists, or found that they are the same. Missing if it has crashed.
    time: Option<SystemTime>,
    /// The other lists can still be used after this.
    error: Option<io::Error>,
}

pub struct Blocker {
    /// The user's own styles, which get into pages the same way, even where ads are allowed.
    pub boosts: Boosts,
    /// The pinned tabs that links to other sites must not leave, with the domain of their site.
    pub pinned: RefCell<HashMap<TabId, String>>,
    settings_file: PathBuf,
    lists_folder: PathBuf,
    settings: RefCell<Settings>,
    /// The page that `is_active_on` was asked about last, and the answer. Each request of a page asks again.
    last_page: RefCell<Option<(String, bool)>>,
    /// Missing until the lists have been loaded.
    pub filter: RefCell<Option<platform::Filter>>,
    /// Reads or downloads the lists, and prepares them.
    worker: RefCell<Option<Receiver<Update>>>,
    /// When the lists in use were read, or known to be the latest.
    loaded: Cell<Option<SystemTime>>,
    /// Whether the user changed the rules or lists after the worker read them.
    outdated: Cell<bool>,
    /// Whether WebKit is still compiling the last lists. It must not get the next ones before it has finished.
    pub installing: Cell<bool>,
    next_check: Cell<Instant>,
}

impl Blocker {
    /// Starts to read the lists, if there are any.
    pub fn open(folder: &Path) -> Self {
        let settings_file = folder.join("adblock.json");
        let settings = read_json(&settings_file).unwrap_or_else(|error| {
            eprintln!("alp: cannot read the settings of the ad blocker: {error}");
            None
        });
        let blocker = Self {
            boosts: Boosts::open(folder),
            pinned: RefCell::default(),
            settings: RefCell::new(settings.unwrap_or_default()),
            last_page: RefCell::default(),
            settings_file,
            lists_folder: folder.join("lists"),
            filter: RefCell::new(None),
            worker: RefCell::new(None),
            loaded: Cell::new(None),
            outdated: Cell::new(false),
            installing: Cell::new(false),
            next_check: Cell::new(Instant::now()),
        };
        if blocker.has_lists() {
            blocker.update();
        }
        blocker
    }

    /// Whether there is anything to block with before a download.
    fn has_lists(&self) -> bool {
        let Settings { rules, lists, .. } = &*self.settings.borrow();
        let added: Vec<AddedList> = lists.iter().map(|url| AddedList::new(url)).collect();
        !rules.trim().is_empty() || all_lists(&added).any(|list| self.lists_folder.join(list.file).exists())
    }

    /// Whether the lists are being read.
    #[cfg(not(windows))]
    pub fn is_reading(&self) -> bool {
        self.worker.borrow().is_some()
    }

    /// Waits for the lists that `open` reads, so that they also cover the first page.
    #[cfg(windows)]
    pub fn first_list(&self) -> Option<platform::PreparedList> {
        let update = self.worker.borrow().as_ref()?.recv_timeout(MAX_WAIT).ok()?;
        *self.worker.borrow_mut() = None;
        self.finish(update)
    }

    fn finish(&self, Update { list, time, error }: Update) -> Option<platform::PreparedList> {
        let now = Instant::now();
        if let Some(error) = &error {
            eprintln!("alp: cannot update the ad blocker: {error}");
        }
        if self.outdated.get() {
            // The user has changed something since, which must not wait for the next download.
            self.next_check.set(now);
            return None;
        }
        self.next_check.set(if error.is_some() { now + RETRY } else { now });
        if time.is_some() {
            self.loaded.set(time);
        }
        list
    }

    /// Whether `update` is about to look for new lists.
    pub fn is_due(&self) -> bool {
        !self.installing.get() && self.worker.borrow().is_none() && Instant::now() >= self.next_check.get()
    }

    /// Takes over what another running Alp has changed. Returns whether there was anything.
    pub fn reload(&self) -> bool {
        // What cannot be read has not changed.
        let Ok(Some(new)) = read_json::<Settings>(&self.settings_file) else { return false };
        if new == *self.settings.borrow() {
            return false;
        }
        self.take_over(new);
        true
    }

    /// Uses these settings from now on.
    fn take_over(&self, new: Settings) {
        let old = self.settings.replace(new);
        self.last_page.take();
        let new = self.settings.borrow();
        for url in old.lists.iter().filter(|url| !new.lists.contains(url)) {
            // This Alp may also have downloaded it after another one had deleted it.
            let _ = fs::remove_file(self.lists_folder.join(AddedList::new(url).file));
        }
        // On Linux, WebKit needs to know the allowed sites for popups, which share the rules of the page that opens them.
        let has_other_sites = cfg!(target_os = "linux") && old.allowed_sites != new.allowed_sites;
        if (&old.rules, &old.lists) != (&new.rules, &new.lists) || has_other_sites {
            self.reload_list();
        } else if new.enabled && !old.enabled {
            // This may need the list right away.
            self.next_check.set(Instant::now());
        }
    }

    /// Reads the lists again, because the user changed them or because WebKit lost what it had compiled.
    pub fn reload_list(&self) {
        self.outdated.set(true);
        self.loaded.set(None);
        self.next_check.set(Instant::now());
    }

    pub fn rules(&self) -> String {
        self.settings.borrow().rules.clone()
    }

    /// Replaces the `known` rules, which `rules` has returned at some time.
    pub fn set_rules(&self, known: &str, mut rules: String) -> io::Result<()> {
        self.change(|settings| {
            // Keeps those that were added since, also by another running Alp.
            for rule in settings.rules.lines().filter(|rule| !known.lines().any(|known| known == *rule)) {
                if !rules.lines().any(|line| line == rule) {
                    add_line(&mut rules, rule);
                }
            }
            settings.rules = rules;
        })
    }

    /// Hides what matches the selector on the site of the page. The selector comes from the page, so it may
    /// be anything. Returns whether it was accepted.
    pub fn hide_on(&self, page: &str, selector: &str) -> io::Result<bool> {
        let Some(site) = site(page).filter(|_| is_plain_selector(selector)) else { return Ok(false) };
        self.change(|settings| add_line(&mut settings.rules, &format!("{site}##{selector}")))?;
        Ok(true)
    }

    /// The addresses of the added lists, and whether each has been downloaded.
    pub fn added_lists(&self) -> Vec<(String, bool)> {
        let exists = |url: &String| self.lists_folder.join(AddedList::new(url).file).exists();
        self.settings.borrow().lists.iter().map(|url| (url.clone(), exists(url))).collect()
    }

    /// Returns `false` if this is not the address of a list.
    pub fn add_list(&self, address: &str) -> io::Result<bool> {
        let url = Url::parse(address.trim()).ok().filter(|url| url.scheme() == "https");
        let Some(url) = url.map(String::from) else { return Ok(false) };
        self.change(|settings| {
            if !settings.lists.contains(&url) {
                settings.lists.push(url);
            }
        })?;
        // Also for one that is there already, as the user may want to try its download again.
        self.reload_list();
        Ok(true)
    }

    pub fn remove_list(&self, url: &str) -> io::Result<()> {
        self.change(|settings| settings.lists.retain(|list| list != url))
    }

    pub fn is_enabled(&self) -> bool {
        self.settings.borrow().enabled
    }

    pub fn allowed_sites(&self) -> Vec<String> {
        self.settings.borrow().allowed_sites.clone()
    }

    /// Whether a link in this tab goes to another site, although the tab should stay on its own.
    pub fn leaves_pinned(&self, tab: TabId, url: &str) -> bool {
        let pinned = self.pinned.borrow();
        pinned.get(&tab).is_some_and(|own| domain(url).is_some_and(|domain| domain != *own))
    }

    /// Whether to block ads on the page at this address.
    pub fn is_active_on(&self, page: &str) -> bool {
        if let Some((_, active)) = self.last_page.borrow().as_ref().filter(|(last, _)| last == page) {
            return *active;
        }
        let settings = self.settings.borrow();
        let active = settings.enabled
            && site(page)
                .is_some_and(|host| !settings.allowed_sites.iter().any(|site| belongs_to(&host, site)));
        *self.last_page.borrow_mut() = Some((page.to_owned(), active));
        active
    }

    /// Whether there is anything to block with on any page.
    #[cfg(windows)]
    pub fn is_ready(&self) -> bool {
        self.settings.borrow().enabled && self.filter.borrow().is_some()
    }

    /// Whether to keep the page from opening a popup with this address.
    pub fn blocks_popup(&self, page: &str, url: &str) -> bool {
        self.is_active_on(page)
            && self.filter.borrow().as_ref().is_some_and(|filter| {
                Request::new(url, page, "popup", "get").is_ok_and(|request| {
                    platform::engine(filter).check_network_request(&request).should_block()
                })
            })
    }

    /// The address without the parameters that the lists leave out when the page loads, if it has any.
    pub fn clean(&self, url: &str) -> Option<String> {
        if !self.is_active_on(url) {
            return None;
        }
        let request = Request::new(url, url, "document", "get").ok()?;
        platform::engine(self.filter.borrow().as_ref()?).check_network_request(&request).rewritten_url
    }

    pub fn enable(&self, enabled: bool) -> io::Result<()> {
        self.change(|settings| settings.enabled = enabled)
    }

    pub fn allow(&self, page: &str) -> io::Result<()> {
        let Some(site) = site(page) else { return Ok(()) };
        self.change(|settings| {
            if !settings.allowed_sites.contains(&site) {
                settings.allowed_sites.push(site);
            }
        })
    }

    /// Blocks ads again on this page, and on every site that allowed them there.
    pub fn disallow(&self, page: &str) -> io::Result<()> {
        let Some(host) = site(page) else { return Ok(()) };
        self.change(|settings| settings.allowed_sites.retain(|site| !belongs_to(&host, site)))
    }

    /// Removes one of the allowed sites.
    pub fn remove_site(&self, name: &str) -> io::Result<()> {
        self.change(|settings| settings.allowed_sites.retain(|site| site != name))
    }

    fn change(&self, change: impl FnOnce(&mut Settings)) -> io::Result<()> {
        let _lock = lock(&self.settings_file)?;
        // Another running Alp may have changed them.
        let mut settings: Settings = read_json(&self.settings_file)?.unwrap_or_default();
        change(&mut settings);
        replace_file(&self.settings_file, &serde_json::to_vec_pretty(&settings)?)?;
        self.take_over(settings);
        Ok(())
    }

    /// Keeps the list up to date. Returns when to call this again, and the list when there is a new one.
    pub fn update(&self) -> (Instant, Option<platform::PreparedList>) {
        let now = Instant::now();
        if self.installing.get() {
            return (now + WORKER_CHECK, None);
        }
        let finished = match &*self.worker.borrow() {
            None => None,
            Some(worker) => match worker.try_recv() {
                Err(TryRecvError::Empty) => return (now + WORKER_CHECK, None),
                Err(TryRecvError::Disconnected) => {
                    let error = Some(io::Error::other("the worker failed"));
                    Some(Update { list: None, time: None, error })
                }
                Ok(update) => Some(update),
            },
        };
        if let Some(update) = finished {
            *self.worker.borrow_mut() = None;
            let list = self.finish(update);
            return (self.next_check.get(), list);
        }
        if now < self.next_check.get() {
            return (self.next_check.get(), None);
        }
        let folder = self.lists_folder.clone();
        let Settings { rules, lists, allowed_sites, .. } = self.settings.borrow().clone();
        let added: Vec<AddedList> = lists.iter().map(|url| AddedList::new(url)).collect();
        let read = match self.loaded.get() {
            // Another running Alp may have downloaded new ones.
            Some(time) => all_lists(&added).any(|list| has_changed(list, &folder, time)),
            // Old lists are better than none until the new ones have arrived. Without any, this gets rid of
            // rules that the user has deleted.
            None => self.has_lists() || self.filter.borrow().is_some(),
        };
        if !self.is_enabled() || (!read && !all_lists(&added).any(|list| is_outdated(list, &folder))) {
            self.next_check.set(now + CHECK_AGAIN);
            return (self.next_check.get(), None);
        }
        self.outdated.set(false);
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let (changed, error) = if read { (true, None) } else { download_lists(&folder, &added) };
            let time = SystemTime::now();
            let list = changed.then(|| {
                let mut lists = read_lists(&folder, &added);
                lists.push((translate(&rules), true));
                platform::prepare_list(lists, allowed_sites)
            });
            let _ = sender.send(Update { list, time: Some(time), error });
        });
        *self.worker.borrow_mut() = Some(receiver);
        (now + WORKER_CHECK, None)
    }
}

fn add_line(rules: &mut String, rule: &str) {
    if !rules.is_empty() && !rules.ends_with('\n') {
        rules.push('\n');
    }
    rules.push_str(rule);
    rules.push('\n');
}

/// Whether a rule with this selector can only hide elements, rather than run scripts or change styles.
fn is_plain_selector(selector: &str) -> bool {
    use cosmetic::{CosmeticFilter, CosmeticFilterMask};
    let rule = format!("example.com##{selector}");
    selector.len() < 1000
        && !selector.contains(char::is_control)
        && CosmeticFilter::parse(&rule, false, PermissionMask::default()).is_ok_and(|rule| {
            rule.action.is_none()
                && !rule.mask.contains(CosmeticFilterMask::SCRIPT_INJECT)
                && rule.plain_css_selector().is_some()
        })
}

/// What the sites of one owner share, such as `news.test` for `sport.news.test`. `None` for other pages.
pub fn domain(page: &str) -> Option<String> {
    let page = parse_url(page).filter(|url| matches!(url.schema(), "http" | "https"))?;
    Some(page.domain().to_owned())
}

/// The site of a web page, or `None` for other pages.
pub fn site(page: &str) -> Option<String> {
    let url = Url::parse(page).ok().filter(|url| matches!(url.scheme(), "http" | "https"))?;
    let host = url.host_str()?;
    // The rest of `www.com` or `www.co.uk` would stand for every site that ends with it.
    let is_part = |_: &&str| parse_url(url.as_str()).is_some_and(|url| url.domain() != host);
    let short = host.strip_prefix("www.").filter(is_part);
    Some(short.unwrap_or(host).to_owned())
}

/// Whether the host is that site or a part of it, such as `sport.news.test` of `news.test`.
pub fn belongs_to(host: &str, site: &str) -> bool {
    host.strip_suffix(site).is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
}

fn is_outdated(list: List, folder: &Path) -> bool {
    let modified = fs::metadata(folder.join(list.file)).and_then(|file| file.modified());
    // A date in the future counts as new.
    modified.map_or(true, |modified| modified.elapsed().unwrap_or_default() > LIST_LIFETIME)
}

/// Whether somebody has written this list since then.
fn has_changed(list: List, folder: &Path, time: SystemTime) -> bool {
    let modified = fs::metadata(folder.join(list.file)).and_then(|file| file.modified());
    // A date in the future would have it read again and again.
    modified.is_ok_and(|modified| modified > time && modified.elapsed().is_ok())
}

/// Downloads the outdated lists. Returns whether any has changed, and one of the errors.
fn download_lists(folder: &Path, added: &[AddedList]) -> (bool, Option<io::Error>) {
    let start = SystemTime::now();
    let (outdated, others): (Vec<List>, Vec<List>) =
        all_lists(added).partition(|list| is_outdated(*list, folder));
    let results: Vec<io::Result<bool>> = thread::scope(|scope| {
        let downloads: Vec<_> =
            outdated.into_iter().map(|list| scope.spawn(move || download_list(list, folder))).collect();
        let failed = |_| Err(io::Error::other("the download crashed"));
        downloads.into_iter().map(|download| download.join().unwrap_or_else(failed)).collect()
    });
    // Another running Alp may have been faster.
    let changed = results.iter().any(|result| matches!(result, Ok(true)))
        || others.into_iter().any(|list| has_changed(list, folder, start));
    (changed, results.into_iter().find_map(Result::err))
}

/// Uses the `curl` of the system, which keeps its encryption up to date. Returns whether the list is new.
fn download_list(list: List, folder: &Path) -> io::Result<bool> {
    fs::create_dir_all(folder)?;
    let file = folder.join(list.file);
    let _lock = lock(&file)?;
    if !is_outdated(list, folder) {
        // Another running Alp has just done this.
        return Ok(true);
    }
    let new = file.with_extension("download");
    let _ = fs::remove_file(&new);
    let mut curl = platform::curl();
    // Without `--globoff`, brackets and braces in an address stand for several addresses.
    curl.args(["--disable", "--silent", "--show-error", "--fail", "--location", "--globoff", "--proto", "=https"])
        .args(["--compressed", "--max-time", "120", "--output"])
        .arg(&new);
    if file.exists() {
        // The server only sends a list that has changed since.
        curl.arg("--time-cond").arg(&file);
    }
    let output = curl.args(["--max-filesize", MAX_LIST_SIZE]).arg(list.url).output()?;
    let fail = |reason: &str| Err(io::Error::other(format!("{}: {reason}", list.url)));
    if !output.status.success() {
        return fail(String::from_utf8_lossy(&output.stderr).trim());
    }
    // `curl` leaves an empty file or none if the list has not changed.
    if file.exists() && fs::metadata(&new).map_or(true, |new| new.len() == 0) {
        let _ = fs::remove_file(new);
        fs::File::options().write(true).open(file)?.set_modified(SystemTime::now())?;
        return Ok(false);
    }
    if !is_list(&fs::read_to_string(&new)?) {
        return fail("this is not a filter list");
    }
    fs::rename(new, file)?;
    Ok(true)
}

/// A network that wants a login first may answer a download with its own page.
fn is_list(text: &str) -> bool {
    let text = text.trim_start_matches(|c: char| c == '\u{feff}' || c.is_whitespace());
    !text.is_empty() && !text.starts_with(['<', '{'])
}

/// Removes damaged files, so that they are downloaded again.
fn read_lists(folder: &Path, added: &[AddedList]) -> Vec<ListText> {
    let read = |list: List| {
        let file = folder.join(list.file);
        let text = fs::read(&file).ok()?;
        match String::from_utf8(text) {
            Ok(text) if is_list(&text) => Some((translate(&text), list.trusted)),
            _ => {
                let _ = fs::remove_file(file);
                None
            }
        }
    };
    all_lists(added).filter_map(read).collect()
}

pub fn parse_lists(lists: &[ListText], rule_types: RuleTypes, for_webkit: bool) -> FilterSet {
    // Only the debug mode keeps what the conversion for WebKit needs.
    let mut filters = FilterSet::new(for_webkit);
    for (text, trusted) in lists {
        // The same bit as in `assets/ublock/convert.mjs`.
        let permissions = PermissionMask::from_bits((*trusted).into());
        let options = ParseOptions { permissions, rule_types, ..Default::default() };
        filters.add_filter_list(text.clone(), options);
    }
    filters
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_selectors_from_pages() {
        for selector in ["#ad", ".a.b", "div > p:nth-of-type(2)", "[title=\"x\"]", "#a\\:b"] {
            assert!(is_plain_selector(selector), "{selector}");
        }
        for selector in [
            "",
            "+js(set, a, 1)",
            "^script",
            ".a\nevil.test##+js(set, a, 1)",
            ".a:style(background: url(https://evil.test/))",
            ".a:remove()",
            ".a { } body",
        ] {
            assert!(!is_plain_selector(selector), "{selector}");
        }
    }

    #[test]
    fn keeps_rules_and_lists_of_the_user() {
        let folder = std::env::temp_dir().join(format!("alp-rules-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        // The settings of an earlier version.
        fs::write(folder.join("adblock.json"), r#"{"enabled":true,"allowed_sites":["a.test"]}"#).unwrap();
        let blocker = Blocker::open(&folder);
        blocker.set_rules("", "||ads.test^".into()).unwrap();
        assert!(blocker.hide_on("https://www.news.test/x", "#ad").unwrap());
        assert!(!blocker.hide_on("https://www.news.test/x", "+js(set, a, 1)").unwrap());
        assert!(!blocker.add_list("http://lists.test/a.txt").unwrap());
        assert!(blocker.add_list(" https://lists.test/a.txt ").unwrap());

        // Another running Alp, which has not seen the last rule.
        let other = Blocker::open(&folder);
        assert!(blocker.hide_on("https://news.test/", ".late").unwrap());
        let known = other.rules();
        // It may hear of that rule while the user is still typing.
        assert!(other.reload());
        other.set_rules(&known, "||ads.test^\nnews.test###ad".into()).unwrap();
        assert_eq!(other.rules(), "||ads.test^\nnews.test###ad\nnews.test##.late\n");
        other.set_rules(&other.rules(), "||ads.test^\nnews.test###ad\n".into()).unwrap();

        let blocker = Blocker::open(&folder);
        assert_eq!(blocker.rules(), "||ads.test^\nnews.test###ad\n");

        // What cannot be read must not be replaced.
        let file = folder.join("adblock.json");
        let saved = fs::read(&file).unwrap();
        fs::remove_file(&file).unwrap();
        fs::create_dir(&file).unwrap();
        assert!(blocker.allow("https://b.test/").is_err());
        fs::remove_dir(&file).unwrap();
        fs::write(&file, saved).unwrap();
        assert_eq!(blocker.allowed_sites(), ["a.test"]);
        assert_eq!(blocker.added_lists(), [("https://lists.test/a.txt".to_owned(), false)]);
        blocker.remove_list("https://lists.test/a.txt").unwrap();
        assert!(blocker.added_lists().is_empty());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn uses_rules_without_lists_and_never_an_outdated_filter() {
        let folder = std::env::temp_dir().join(format!("alp-offline-{}", std::process::id()));
        let blocker = Blocker::open(&folder);
        assert!(blocker.worker.borrow().is_none(), "there is nothing to read yet");
        blocker.set_rules("", "||ads.test^".into()).unwrap();
        blocker.update();
        blocker.set_rules("||ads.test^", "||other.test^".into()).unwrap();
        let first = blocker.worker.borrow_mut().take().unwrap().recv().unwrap();
        assert!(first.list.is_some() && blocker.finish(first).is_none());
        blocker.update();
        let second = blocker.worker.borrow_mut().take().unwrap().recv().unwrap();
        assert!(blocker.finish(second).is_some());

        #[cfg(windows)]
        {
            // Without any lists, the last rules must still go away.
            *blocker.filter.borrow_mut() = Some(platform::prepare_list(Vec::new(), Vec::new()));
            blocker.set_rules(&blocker.rules(), String::new()).unwrap();
            blocker.update();
            let third = blocker.worker.borrow_mut().take().unwrap().recv().unwrap();
            assert!(third.list.is_some() && third.error.is_none());
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn reads_lists_that_another_window_has_downloaded() {
        let folder = std::env::temp_dir().join(format!("alp-lists-{}", std::process::id()));
        fs::create_dir_all(folder.join("lists")).unwrap();
        for list in LISTS {
            fs::write(folder.join("lists").join(list.file), "! Title").unwrap();
        }
        let blocker = Blocker::open(&folder);
        let update = blocker.worker.borrow_mut().take().unwrap().recv().unwrap();
        assert!(blocker.finish(update).is_some());
        blocker.update();
        assert!(blocker.worker.borrow().is_none(), "the lists are the same");

        let file = fs::File::options().write(true).open(folder.join("lists/easylist.txt")).unwrap();
        // What a download does that finds nothing new.
        file.set_modified(SystemTime::now()).unwrap();
        assert!(blocker.finish(Update { list: None, time: Some(SystemTime::now()), error: None }).is_none());
        blocker.update();
        assert!(blocker.worker.borrow().is_none(), "the lists are still the same");
        file.set_modified(SystemTime::now() + Duration::from_secs(60)).unwrap();
        blocker.next_check.set(Instant::now());
        blocker.update();
        assert!(blocker.worker.borrow().is_none(), "a date in the future is no reason to read them");

        file.set_modified(SystemTime::now()).unwrap();
        blocker.loaded.set(Some(SystemTime::now() - Duration::from_secs(5)));
        blocker.next_check.set(Instant::now());
        blocker.update();
        assert!(blocker.worker.borrow().is_some());
        let _ = blocker.worker.borrow_mut().take().unwrap().recv();
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn follows_what_another_window_changes() {
        let folder = std::env::temp_dir().join(format!("alp-follow-{}", std::process::id()));
        fs::create_dir_all(folder.join("lists")).unwrap();
        for list in LISTS {
            fs::write(folder.join("lists").join(list.file), "! Title").unwrap();
        }
        let url = "https://lists.test/a.txt";
        let other = Blocker::open(&folder);
        other.add_list(url).unwrap();
        let file = folder.join("lists").join(AddedList::new(url).file);
        fs::write(&file, "||ads.test^").unwrap();
        let blocker = Blocker::open(&folder);
        let update = blocker.worker.borrow_mut().take().unwrap().recv().unwrap();
        assert!(blocker.finish(update).is_some() && !blocker.reload());

        other.remove_list(url).unwrap();
        other.allow("https://news.test/").unwrap();
        // The download had started before.
        fs::write(&file, "||ads.test^").unwrap();
        assert!(blocker.reload() && !blocker.reload());
        assert!(blocker.added_lists().is_empty() && !file.exists());
        assert_eq!(blocker.allowed_sites(), ["news.test"]);
        // Its rules have to go, too.
        assert!(blocker.is_due());
        blocker.update();
        let update = blocker.worker.borrow_mut().take().unwrap().recv().unwrap();
        assert!(update.error.is_none() && blocker.finish(update).is_some());

        // Its new rules also count if this one changes something before it hears of them.
        other.set_rules("", "||ads.test^".into()).unwrap();
        blocker.allow("https://other.test/").unwrap();
        assert!(!blocker.reload() && blocker.outdated.get());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn tells_lists_from_other_answers() {
        for list in ["[Adblock Plus 2.0]", "! Title", "\u{feff}! Title", "||ads.test^", "# hosts", "\n##.ad"] {
            assert!(is_list(list), "{list}");
        }
        for other in ["", " \n", "<!doctype html>", "{\"error\": 1}"] {
            assert!(!is_list(other), "{other}");
        }
    }

    #[test]
    fn allows_ads_on_chosen_sites_and_their_subdomains() {
        let folder = std::env::temp_dir().join(format!("alp-adblock-{}", std::process::id()));
        let blocker = Blocker::open(&folder);
        assert!(blocker.is_active_on("https://www.news.test/a"));
        assert!(!blocker.is_active_on("file:///C:/a.html"));

        blocker.allow("https://www.news.test/a").unwrap();
        for (page, active) in [
            ("http://news.test/", false),
            ("https://sport.news.test/", false),
            ("https://fakenews.test/", true),
            ("https://news.test.evil.test/", true),
        ] {
            assert_eq!(Blocker::open(&folder).is_active_on(page), active, "{page}");
        }

        blocker.disallow("https://sport.news.test/").unwrap();
        assert!(blocker.is_active_on("https://news.test/"));

        // Another running Alp.
        Blocker::open(&folder).allow("https://sport.news.test/").unwrap();
        blocker.allow("https://news.test/").unwrap();
        blocker.remove_site("sport.news.test").unwrap();
        assert_eq!(blocker.allowed_sites(), ["news.test"]);
        blocker.remove_site("news.test").unwrap();
        blocker.allow("https://www.com/").unwrap();
        assert!(blocker.is_active_on("https://news.com/") && !blocker.is_active_on("https://www.com/"));
        blocker.allow("https://www.co.uk/").unwrap();
        assert!(blocker.is_active_on("https://news.co.uk/") && !blocker.is_active_on("https://www.co.uk/"));
        blocker.allow("https://www.shop.co.uk/").unwrap();
        assert!(!blocker.is_active_on("https://shop.co.uk/"));
        blocker.enable(false).unwrap();
        assert!(!Blocker::open(&folder).is_active_on("https://news.test/"));
        fs::remove_dir_all(folder).unwrap();
    }
}
