// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Takes over what the user has in other browsers on this computer. They encrypt passwords and cookies for
//! themselves, so those cannot move.

use std::{
    collections::HashMap,
    env, fs, io,
    path::{Path, PathBuf},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde::Serialize;
use serde_json::Value;

use crate::{
    App,
    bookmarks::Bookmark,
    command::Panel,
    history::OldVisit,
    platform,
    profile::{lock, with_suffix},
    session::{Space, SpaceId},
    share::{Item, Link},
    sqlite::Database,
};

/// How often to look whether the worker has finished.
const WORKER_CHECK: Duration = Duration::from_millis(300);
/// The history of Alp does not keep more.
const MAX_VISITS: usize = 10_000;
/// Seconds between the year 1601, from which Chrome counts, and 1970.
const CHROME_EPOCH: i64 = 11_644_473_600;
/// How deep folders of Arc can be in each other. Only a damaged file has more.
const MAX_DEPTH: usize = 20;

/// Something to take over from.
#[derive(Clone, Debug, PartialEq)]
struct Source {
    /// What the user calls it.
    name: String,
    kind: Kind,
    path: PathBuf,
}

impl Source {
    /// What nothing else has, unlike the name.
    fn id(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }
}

/// What the toolbar knows of a source.
#[derive(Serialize)]
pub struct OldBrowser {
    id: String,
    name: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// The folder of a profile of Chrome, or of a browser that comes from it.
    Chrome,
    /// The folder of a profile of Firefox.
    Firefox,
    /// The file with the sidebar of Arc.
    Arc,
}

#[derive(Debug, Default, PartialEq)]
struct OldSpace {
    name: String,
    icon: String,
    items: Vec<Item>,
}

/// What the worker has read.
#[derive(Debug, Default)]
pub struct Found {
    bookmarks: Vec<Bookmark>,
    visits: Vec<OldVisit>,
    favorites: Vec<Item>,
    spaces: Vec<OldSpace>,
}

/// The profile in use when the user asked for the import, and the worker.
pub type Import = (Option<SpaceId>, JoinHandle<io::Result<Found>>);

/// The folders in which browsers keep their profiles, by the name of the browser.
fn browser_folders() -> Vec<(&'static str, Kind, PathBuf)> {
    let mut folders = Vec::new();
    let mut add = |base: Option<PathBuf>, list: &[(&'static str, Kind, &str)]| {
        if let Some(base) = base {
            folders.extend(list.iter().map(|(name, kind, path)| (*name, *kind, base.join(path))));
        }
    };
    if cfg!(windows) {
        let local = env::var_os("LOCALAPPDATA").map(PathBuf::from);
        let packages = local.as_ref().and_then(|local| fs::read_dir(local.join("Packages")).ok());
        for package in packages.into_iter().flatten().flatten() {
            let name = package.file_name().to_string_lossy().into_owned();
            if name.starts_with("TheBrowserCompany.Arc_") {
                add(Some(package.path()), &[
                    ("Arc", Kind::Arc, r"LocalCache\Local\Arc\StorableSidebar.json"),
                    ("Arc", Kind::Chrome, r"LocalCache\Local\Arc\User Data"),
                ]);
            } else if name.starts_with("TheBrowserCompany.Dia_") {
                add(Some(package.path()), &[("Dia", Kind::Chrome, r"LocalCache\Local\Dia\User Data")]);
            }
        }
        add(local, &[
            ("Chrome", Kind::Chrome, r"Google\Chrome\User Data"),
            ("Edge", Kind::Chrome, r"Microsoft\Edge\User Data"),
            ("Brave", Kind::Chrome, r"BraveSoftware\Brave-Browser\User Data"),
            ("Vivaldi", Kind::Chrome, r"Vivaldi\User Data"),
            ("Chromium", Kind::Chrome, r"Chromium\User Data"),
            ("Comet", Kind::Chrome, r"Perplexity\Comet\User Data"),
            ("Dia", Kind::Chrome, r"Dia\User Data"),
            ("Helium", Kind::Chrome, r"imput\Helium\User Data"),
            ("Thorium", Kind::Chrome, r"Thorium\User Data"),
            ("Yandex", Kind::Chrome, r"Yandex\YandexBrowser\User Data"),
        ]);
        add(env::var_os("APPDATA").map(PathBuf::from), &[
            ("Opera", Kind::Chrome, r"Opera Software\Opera Stable"),
            ("Opera GX", Kind::Chrome, r"Opera Software\Opera GX Stable"),
            ("Firefox", Kind::Firefox, r"Mozilla\Firefox\Profiles"),
            ("Floorp", Kind::Firefox, r"Floorp\Profiles"),
            ("LibreWolf", Kind::Firefox, r"LibreWolf\Profiles"),
            ("Waterfox", Kind::Firefox, r"Waterfox\Profiles"),
            ("Waterfox", Kind::Firefox, r"Waterfox\Waterfox\Profiles"),
            ("Zen", Kind::Firefox, r"zen\Profiles"),
        ]);
    } else if cfg!(target_os = "macos") {
        add(env::home_dir().map(|home| home.join("Library/Application Support")), &[
            ("Arc", Kind::Arc, "Arc/StorableSidebar.json"),
            ("Arc", Kind::Chrome, "Arc/User Data"),
            ("Chrome", Kind::Chrome, "Google/Chrome"),
            ("Edge", Kind::Chrome, "Microsoft Edge"),
            ("Brave", Kind::Chrome, "BraveSoftware/Brave-Browser"),
            ("Vivaldi", Kind::Chrome, "Vivaldi"),
            ("Chromium", Kind::Chrome, "Chromium"),
            ("Comet", Kind::Chrome, "Comet"),
            ("Dia", Kind::Chrome, "Dia/User Data"),
            ("Helium", Kind::Chrome, "net.imput.helium"),
            ("Thorium", Kind::Chrome, "Thorium"),
            ("Yandex", Kind::Chrome, "Yandex/YandexBrowser"),
            ("Opera", Kind::Chrome, "com.operasoftware.Opera"),
            ("Opera GX", Kind::Chrome, "com.operasoftware.OperaGX"),
            ("Firefox", Kind::Firefox, "Firefox/Profiles"),
            ("Floorp", Kind::Firefox, "Floorp/Profiles"),
            ("LibreWolf", Kind::Firefox, "LibreWolf/Profiles"),
            ("Waterfox", Kind::Firefox, "Waterfox/Profiles"),
            ("Zen", Kind::Firefox, "zen/Profiles"),
        ]);
    } else {
        let config = env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|path| path.is_absolute());
        add(config.or_else(|| Some(env::home_dir()?.join(".config"))), &[
            ("Chrome", Kind::Chrome, "google-chrome"),
            ("Edge", Kind::Chrome, "microsoft-edge"),
            ("Brave", Kind::Chrome, "BraveSoftware/Brave-Browser"),
            ("Vivaldi", Kind::Chrome, "vivaldi"),
            ("Chromium", Kind::Chrome, "chromium"),
            ("Helium", Kind::Chrome, "net.imput.helium"),
            ("Thorium", Kind::Chrome, "thorium"),
            ("Yandex", Kind::Chrome, "yandex-browser"),
            ("Opera", Kind::Chrome, "opera"),
            ("Opera GX", Kind::Chrome, "opera-gx"),
            // New profiles are here, and older ones stay in the home folder.
            ("Firefox", Kind::Firefox, "mozilla/firefox"),
            ("Floorp", Kind::Firefox, "floorp"),
            ("LibreWolf", Kind::Firefox, "librewolf/librewolf"),
            ("Zen", Kind::Firefox, "zen"),
        ]);
        add(env::home_dir(), &[
            ("Firefox", Kind::Firefox, ".mozilla/firefox"),
            ("Firefox (Snap)", Kind::Firefox, "snap/firefox/common/.mozilla/firefox"),
            ("Firefox (Flatpak)", Kind::Firefox, ".var/app/org.mozilla.firefox/.mozilla/firefox"),
            ("Floorp", Kind::Firefox, ".floorp"),
            ("LibreWolf", Kind::Firefox, ".librewolf"),
            ("LibreWolf (Flatpak)", Kind::Firefox, ".var/app/io.gitlab.librewolf-community/.librewolf"),
            ("Waterfox", Kind::Firefox, ".waterfox"),
            ("Zen", Kind::Firefox, ".zen"),
            ("Zen (Flatpak)", Kind::Firefox, ".var/app/app.zen_browser.zen/.zen"),
            ("Zen (Flatpak)", Kind::Firefox, ".var/app/app.zen_browser.zen/zen"),
        ]);
    }
    folders
}

fn find_sources(folders: Vec<(&'static str, Kind, PathBuf)>) -> Vec<Source> {
    let mut sources = Vec::new();
    // Some browsers have moved their folder, so that the profiles of one can be in two.
    let mut browsers: Vec<(&str, Kind, Vec<PathBuf>)> = Vec::new();
    for (name, kind, folder) in folders {
        if kind == Kind::Arc {
            if folder.is_file() {
                sources.push(Source { name: "Spaces and pinned tabs of Arc".into(), kind, path: folder });
            }
            continue;
        }
        let file = if kind == Kind::Firefox { "places.sqlite" } else { "History" };
        let mut profiles: Vec<PathBuf> =
            fs::read_dir(&folder).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
        // Opera has only one profile, without a folder of its own.
        profiles.push(folder);
        profiles.retain(|profile| profile.join(file).is_file());
        // Chrome keeps these for itself.
        profiles.retain(|profile| !profile.ends_with("System Profile") && !profile.ends_with("Guest Profile"));
        match browsers.iter_mut().find(|(known, ..)| *known == name) {
            Some((.., known)) => known.extend(profiles),
            None => browsers.push((name, kind, profiles)),
        }
    }
    for (name, kind, mut profiles) in browsers {
        profiles.sort();
        let several = profiles.len() > 1;
        sources.extend(profiles.into_iter().map(|path| {
            let profile = path.file_name().unwrap_or_default().to_string_lossy();
            let name = if several { format!("{name} ({profile})") } else { name.to_owned() };
            Source { name, kind, path }
        }));
    }
    tell_apart(&mut sources);
    sources
}

/// Adds the folder to names that several have, such as those of equal profiles in the old and the new folder.
fn tell_apart(sources: &mut [Source]) {
    let names: Vec<String> = sources.iter().map(|source| source.name.clone()).collect();
    let home = env::home_dir().unwrap_or_default();
    for Source { name, path, .. } in sources {
        if names.iter().filter(|other| *other == name).count() > 1
            && let Some(folder) = path.parent()
        {
            *name += &format!(" in {}", folder.strip_prefix(&home).unwrap_or(folder).display());
        }
    }
}

/// Where the copies go. Not into the shared folder for temporary files, as they contain the history of the user. The
/// file next to it is locked as long as a window needs them.
fn copies(profile: &Path) -> PathBuf {
    profile.join("import")
}

/// Deletes copies that are left because Alp stopped while it read another browser.
pub fn delete_left_copies(profile: &Path) {
    let folder = copies(profile);
    if folder.exists()
        && let Ok(lock) = fs::File::create(with_suffix(&folder, ".lock"))
        && lock.try_lock().is_ok()
        && let Err(error) = fs::remove_dir_all(&folder)
    {
        eprintln!("alp: cannot delete {}: {error}", folder.display());
    }
}

/// Opens a copy of the database, as the other browser may be using it, and calls `read` with it.
fn with_copy<T>(file: &Path, folder: &Path, read: impl FnOnce(&Database) -> io::Result<T>) -> io::Result<T> {
    // One with another log could be left.
    if folder.exists() {
        fs::remove_dir_all(folder)?;
    }
    fs::create_dir_all(folder)?;
    let copy = folder.join("copy.sqlite");
    let result = (|| {
        fs::copy(file, &copy)?;
        // The last changes may only be there.
        let log = with_suffix(file, "-wal");
        if log.is_file() {
            fs::copy(log, folder.join("copy.sqlite-wal"))?;
        }
        read(&Database::open(&copy)?)
    })();
    // It contains the history of the user.
    if let Err(error) = fs::remove_dir_all(folder) {
        eprintln!("alp: cannot delete {}: {error}", folder.display());
    }
    result
}

/// Collects the bookmarks in a folder of Chrome, and in those inside of it.
fn add_bookmarks(node: &Value, depth: usize, bookmarks: &mut Vec<Bookmark>) {
    if let (Some("url"), Some(url)) = (node["type"].as_str(), node["url"].as_str()) {
        bookmarks.push(Bookmark { title: node["name"].as_str().unwrap_or_default().to_owned(), url: url.to_owned() });
    }
    if depth < 100 {
        for child in node["children"].as_array().into_iter().flatten() {
            add_bookmarks(child, depth + 1, bookmarks);
        }
    }
}

fn read_chrome(profile: &Path, folder: &Path) -> io::Result<Found> {
    let mut found = Found::default();
    let bookmarks = match fs::read(profile.join("Bookmarks")) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Value::Null,
        bookmarks => serde_json::from_slice(&bookmarks?)?,
    };
    for root in ["bookmark_bar", "other", "synced"] {
        add_bookmarks(&bookmarks["roots"][root], 0, &mut found.bookmarks);
    }
    let query = format!(
        "SELECT url, title, visit_count, last_visit_time FROM urls WHERE hidden = 0 AND last_visit_time > 0 \
         ORDER BY last_visit_time DESC LIMIT {MAX_VISITS}"
    );
    with_copy(&profile.join("History"), folder, |database| {
        database.query(&query, |row| {
            let time = row.number(3) / 1_000_000 - CHROME_EPOCH;
            found.visits.push(OldVisit::new(row.text(0), row.text(1), time, row.number(2)));
        })
    })?;
    Ok(found)
}

fn read_firefox(profile: &Path, folder: &Path) -> io::Result<Found> {
    let mut found = Found::default();
    let visits = format!(
        "SELECT url, title, visit_count, last_visit_date FROM moz_places WHERE hidden = 0 AND last_visit_date > 0 \
         ORDER BY last_visit_date DESC LIMIT {MAX_VISITS}"
    );
    with_copy(&profile.join("places.sqlite"), folder, |database| {
        database.query(
            "SELECT place.url, mark.title FROM moz_bookmarks mark JOIN moz_places place ON mark.fk = place.id \
             WHERE mark.type = 1 ORDER BY mark.parent, mark.position",
            |row| found.bookmarks.push(Bookmark { title: row.text(1), url: row.text(0) }),
        )?;
        database.query(&visits, |row| {
            found.visits.push(OldVisit::new(row.text(0), row.text(1), row.number(3) / 1_000_000, row.number(2)));
        })
    })?;
    Ok(found)
}

/// Reads the spaces of Arc. Its file has all things in one list, and they name each other.
fn read_arc(file: &Value) -> Option<Found> {
    let containers = file["sidebar"]["containers"].as_array()?;
    // Some files also have an old one with a single empty space, which can be the first.
    let sidebar = containers
        .iter()
        .filter(|container| container["spaces"].is_array())
        .max_by_key(|container| container["items"].as_array().map_or(0, Vec::len))?;
    // The lists alternate between names and objects.
    let objects = |list: &'_ str| sidebar[list].as_array().into_iter().flatten().filter(|entry| entry.is_object());
    let items: HashMap<&str, &Value> = objects("items").filter_map(|item| Some((item["id"].as_str()?, item))).collect();
    let mut found = Found::default();
    for id in sidebar["topAppsContainerIDs"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        found.favorites.extend(items_in(id, &items, 0));
    }
    for space in objects("spaces") {
        let containers = space["containerIDs"].as_array().map(Vec::as_slice).unwrap_or_default();
        let pinned = containers.windows(2).find(|pair| pair[0] == "pinned").and_then(|pair| pair[1].as_str());
        found.spaces.push(OldSpace {
            name: space["title"].as_str().filter(|name| !name.trim().is_empty()).unwrap_or("Arc").trim().to_owned(),
            icon: space["customInfo"]["iconType"]["emoji_v2"].as_str().unwrap_or_default().to_owned(),
            items: pinned.map(|id| items_in(id, &items, 0)).unwrap_or_default(),
        });
    }
    Some(found)
}

fn items_in(id: &str, items: &HashMap<&str, &Value>, depth: usize) -> Vec<Item> {
    let Some(container) = items.get(id).filter(|_| depth < MAX_DEPTH) else { return Vec::new() };
    let children = container["childrenIds"].as_array().into_iter().flatten().filter_map(Value::as_str);
    let mut found = Vec::new();
    for child in children {
        let Some(item) = items.get(child) else { continue };
        let name = item["title"].as_str().unwrap_or_default().trim().to_owned();
        let (tab, data) = (&item["data"]["tab"], &item["data"]);
        if let Some(url) = tab["savedURL"].as_str() {
            let title = tab["savedTitle"].as_str().unwrap_or_default().to_owned();
            found.push(Item::Tab(Link { name, title, url: url.to_owned(), pinned: true, ..Link::default() }));
        } else if data["list"].is_object() || data["tabGroup"].is_object() {
            let name = if name.is_empty() { "Folder".to_owned() } else { name };
            found.push(Item::Folder { name, items: items_in(child, items, depth + 1) });
        } else if data["splitView"].is_object() {
            found.extend(items_in(child, items, depth + 1));
        }
    }
    found
}

fn read_source(source: &Source, folder: &Path) -> io::Result<Found> {
    match source.kind {
        Kind::Chrome => read_chrome(&source.path, folder),
        Kind::Firefox => read_firefox(&source.path, folder),
        Kind::Arc => {
            let file = serde_json::from_slice(&fs::read(&source.path)?)?;
            read_arc(&file).ok_or_else(|| io::Error::other("the file of Arc has another structure"))
        }
    }
}

impl App {
    /// Shows in the settings what there is to take over from.
    pub fn show_browsers(&self) -> wry::Result<()> {
        self.call_shell("showBrowsers", &self.old_browsers())
    }

    /// What there is to take over from.
    pub fn old_browsers(&self) -> Vec<OldBrowser> {
        // A private window leaves nothing behind.
        let folders = if self.private { Vec::new() } else { browser_folders() };
        find_sources(folders).into_iter().map(|source| OldBrowser { id: source.id(), name: source.name }).collect()
    }

    pub fn import_from(&mut self, id: &str) -> wry::Result<()> {
        let source = find_sources(browser_folders()).into_iter().find(|source| source.id() == id);
        let can_import = self.import.is_none() && !self.private;
        let (Some(source), Some(profile)) = (source.filter(|_| can_import), platform::profile_dir()) else {
            return self.call_shell("imported", &false);
        };
        if source.kind == Kind::Arc && (self.session.is_none() || self.small) {
            self.call_shell("imported", &false)?;
            return self.notify("Only the window that keeps its tabs can take them over");
        }
        let folder = copies(&profile);
        let worker = thread::spawn(move || {
            // Another window may be importing, too.
            let _lock = lock(&folder)?;
            read_source(&source, &folder)
        });
        self.import = Some((self.logins_of(self.space), worker));
        self.notify("Reading the other browser…")
    }

    /// Takes over what the worker has read. Returns when to call this again.
    pub fn update_import(&mut self) -> wry::Result<Option<Instant>> {
        let Some((profile, worker)) = self.import.take_if(|(_, worker)| worker.is_finished()) else {
            return Ok(self.import.is_some().then(|| Instant::now() + WORKER_CHECK));
        };
        let found = worker.join().unwrap_or_else(|_| Err(io::Error::other("the worker has crashed")));
        let is_saved = match found {
            Ok(found) if !found.spaces.is_empty() || !found.favorites.is_empty() => self.add_old_spaces(found)?,
            Ok(found) => self.add_old_pages(found, profile)?,
            Err(error) => {
                eprintln!("alp: cannot read another browser: {error}");
                self.notify("Could not read the other browser. Close it and try again.")?;
                false
            }
        };
        self.call_shell("imported", &is_saved)?;
        Ok(None)
    }

    /// Returns whether everything is saved. The user can otherwise try again, which adds nothing twice.
    fn add_old_pages(&mut self, Found { bookmarks, visits, .. }: Found, profile: Option<SpaceId>) -> wry::Result<bool> {
        if profile.is_some_and(|id| !Space::keeps_profile(&self.spaces, id)) {
            self.notify("The profile for this import is gone")?;
            return Ok(false);
        }
        let mut added = None;
        self.change_bookmarks(|own| {
            added = Some(own.import(bookmarks)?.1);
            Ok(())
        })?;
        let Some(added) = added else { return Ok(false) };
        let imported = self.histories.of(profile).import(visits);
        let pages = match imported {
            Ok(pages) => pages,
            Err(error) => {
                eprintln!("alp: cannot save the history: {error}");
                self.notify("Could not save the history")?;
                return Ok(false);
            }
        };
        // The bookmarks came first, and the visits tell which of them are the most used.
        self.fill_start_pages()?;
        self.call_shell("refreshPanel", &())?;
        self.notify(&match (added, pages) {
            (0, 0) => "You already have everything of it".to_owned(),
            _ => format!("Added to Alp: {added} of the bookmarks, {pages} of the visited pages"),
        })?;
        Ok(true)
    }

    /// Returns whether everything is saved. Otherwise, nothing is added, so that the user can try again.
    fn add_old_spaces(&mut self, found: Found) -> wry::Result<bool> {
        let (space, spaces) = (self.space, found.spaces.len());
        let before = (self.tabs.len(), self.spaces.len(), self.next_folder);
        let mut count = self.add_items(found.favorites, space, None, true, 0);
        for OldSpace { name, icon, items } in found.spaces {
            let id = self.take_space_number();
            self.spaces.push(Space { icon, ..Space::new(id, name) });
            count += self.add_items(items, id, None, false, 0);
        }
        if !self.save_session(false) {
            let (tabs, spaces, next_folder) = before;
            self.tabs.truncate(tabs);
            self.spaces.truncate(spaces);
            self.folders.retain(|folder| folder.id < next_folder);
            self.notify("Could not save the spaces and tabs")?;
            return Ok(false);
        }
        if self.panel != Some(Panel::Welcome) {
            self.hide_panel()?;
        }
        if !self.settings.get().sidebar {
            self.show_sidebar()?;
        }
        self.render()?;
        self.refresh_settings()?;
        self.notify(&format!("Added from Arc: spaces: {spaces}, tabs: {count}"))?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = env::temp_dir().join(format!("alp-import-{name}-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn make_database(file: &Path, queries: &[&str]) {
        fs::write(file, "").unwrap();
        let database = Database::open(file).unwrap();
        for query in queries {
            database.query(query, |_| {}).unwrap();
        }
    }

    #[test]
    fn reads_a_profile_of_chrome() {
        let folder = folder("chrome");
        let profile = folder.join("User Data/Default");
        fs::create_dir_all(&profile).unwrap();
        make_database(&profile.join("History"), &[
            "CREATE TABLE urls (url TEXT, title TEXT, visit_count INTEGER, last_visit_time INTEGER, hidden INTEGER)",
            "INSERT INTO urls VALUES ('https://a.test/', 'Fröschе', 3, 13300000000000000, 0)",
            "INSERT INTO urls VALUES ('https://hidden.test/', NULL, 1, 13300000000000000, 1)",
        ]);
        let bookmark = json!({ "type": "url", "name": "B", "url": "https://b.test/" });
        let bookmarks = json!({ "roots": { "bookmark_bar": { "type": "folder", "children": [
            { "type": "folder", "name": "In", "children": [bookmark] }
        ] } } });
        fs::write(profile.join("Bookmarks"), bookmarks.to_string()).unwrap();

        let sources = find_sources(vec![("Chrome", Kind::Chrome, folder.join("User Data"))]);
        assert_eq!(sources, [Source { name: "Chrome".into(), kind: Kind::Chrome, path: profile }]);
        let found = read_source(&sources[0], &folder.join("copy")).unwrap();
        assert_eq!(found.visits, [OldVisit::new("https://a.test/".into(), "Fröschе".into(), 1_655_526_400, 3)]);
        assert_eq!(found.bookmarks, [Bookmark { title: "B".into(), url: "https://b.test/".into() }]);
        assert!(!folder.join("copy").exists());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn tells_profiles_of_a_browser_that_moved_apart() {
        let folder = folder("moved");
        for profile in ["new/a.default", "old/b.default", "other/c.default"] {
            fs::create_dir_all(folder.join(profile)).unwrap();
            fs::write(folder.join(profile).join("places.sqlite"), "").unwrap();
        }
        let sources = find_sources(vec![
            ("Zen", Kind::Firefox, folder.join("new")),
            ("Waterfox", Kind::Firefox, folder.join("other")),
            ("Zen", Kind::Firefox, folder.join("old")),
            ("Floorp", Kind::Firefox, folder.join("missing")),
        ]);
        let names: Vec<_> = sources.iter().map(|source| &*source.name).collect();
        assert_eq!(names, ["Zen (a.default)", "Zen (b.default)", "Waterfox"]);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn tells_equal_profiles_in_two_folders_apart() {
        let folder = folder("equal");
        for profile in ["new/work.default", "old/work.default", "old/b.default"] {
            fs::create_dir_all(folder.join(profile)).unwrap();
            fs::write(folder.join(profile).join("places.sqlite"), "").unwrap();
        }
        let sources = find_sources(["old", "new"].map(|name| ("Zen", Kind::Firefox, folder.join(name))).into());
        let named = |name: &str| sources.iter().filter(|source| source.name == name).count();
        assert_eq!((sources.len(), named("Zen (b.default)")), (3, 1));
        for place in ["new", "old"] {
            let path = folder.join(place).join("work.default");
            let source = sources.iter().find(|source| source.id() == path.to_string_lossy()).unwrap();
            assert_eq!(source.path, path);
            assert!(source.name.starts_with("Zen (work.default) in ") && source.name.ends_with(place), "{}", source.name);
            assert_eq!(named(&source.name), 1);
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn deletes_left_copies_that_nobody_needs() {
        let profile = folder("left");
        fs::create_dir_all(copies(&profile)).unwrap();
        fs::write(copies(&profile).join("copy.sqlite"), "history").unwrap();
        let other_window = lock(&copies(&profile)).unwrap();
        delete_left_copies(&profile);
        assert!(copies(&profile).exists());
        drop(other_window);
        delete_left_copies(&profile);
        assert!(!copies(&profile).exists());
        fs::remove_dir_all(profile).unwrap();
    }

    #[test]
    fn reads_what_is_only_in_the_log() {
        let folder = folder("log");
        let file = folder.join("places.sqlite");
        fs::write(&file, "").unwrap();
        let database = Database::open(&file).unwrap();
        for query in ["PRAGMA journal_mode = WAL", "CREATE TABLE a (b TEXT)", "INSERT INTO a VALUES ('new')"] {
            database.query(query, |_| {}).unwrap();
        }
        // From an import that was interrupted.
        let copy = folder.join("copy");
        fs::create_dir_all(&copy).unwrap();
        fs::write(copy.join("copy.sqlite-wal"), "old").unwrap();
        let mut found = Vec::new();
        with_copy(&file, &copy, |database| database.query("SELECT b FROM a", |row| found.push(row.text(0)))).unwrap();
        assert_eq!(found, ["new"]);
        drop(database);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn reads_a_profile_of_firefox() {
        let folder = folder("firefox");
        make_database(&folder.join("places.sqlite"), &[
            "CREATE TABLE moz_places (id INTEGER, url TEXT, title TEXT, visit_count INTEGER, last_visit_date INTEGER, hidden INTEGER)",
            "CREATE TABLE moz_bookmarks (type INTEGER, fk INTEGER, parent INTEGER, position INTEGER, title TEXT)",
            "INSERT INTO moz_places VALUES (1, 'https://a.test/', 'A', 2, 1700000000000000, 0)",
            "INSERT INTO moz_places VALUES (2, 'https://b.test/', NULL, 0, NULL, 0)",
            "INSERT INTO moz_bookmarks VALUES (1, 2, 1, 0, 'B'), (2, NULL, 1, 1, 'Folder')",
        ]);
        let found = read_firefox(&folder, &folder.join("copy")).unwrap();
        assert_eq!(found.visits, [OldVisit::new("https://a.test/".into(), "A".into(), 1_700_000_000, 2)]);
        assert_eq!(found.bookmarks, [Bookmark { title: "B".into(), url: "https://b.test/".into() }]);
        fs::write(folder.join("places.sqlite"), "this is no database, but long enough to look at").unwrap();
        assert!(read_firefox(&folder, &folder.join("copy")).is_err());
        assert!(!folder.join("copy").exists());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn reads_the_sidebar_of_arc() {
        let item = |id: &str, title: Value, children: &[&str], data: Value| {
            json!({ "id": id, "title": title, "childrenIds": children, "data": data })
        };
        let tab = |title: &str| json!({ "tab": { "savedTitle": title, "savedURL": format!("https://{title}.test/") } });
        let items = [
            item("top", Value::Null, &["mail"], json!({ "itemContainer": {} })),
            item("mail", json!("My mail"), &[], tab("mail")),
            item("pins", Value::Null, &["work", "gone", "group"], json!({ "itemContainer": {} })),
            // It is in itself.
            item("work", json!("Work"), &["docs", "work"], json!({ "list": {} })),
            item("docs", Value::Null, &[], tab("docs")),
            item("group", json!("Trip"), &["hut"], json!({ "tabGroup": {} })),
            item("hut", Value::Null, &[], tab("hut")),
        ];
        let items: Vec<Value> = items.into_iter().flat_map(|item| [item["id"].clone(), item]).collect();
        let space = json!({
            "title": "Home", "containerIDs": ["unpinned", "x", "pinned", "pins"],
            "customInfo": { "iconType": { "emoji_v2": "🏠" } },
        });
        let file = json!({ "sidebar": { "containers": [{ "global": {} }, {
            "items": items, "spaces": ["s", space], "topAppsContainerIDs": [{ "default": true }, "top"],
        }] } });
        let found = read_arc(&file).unwrap();
        // As in the file of somebody who has used Arc for years.
        let mut with_stub = file.clone();
        let stub = json!({ "items": ["y", { "id": "y", "childrenIds": [], "data": { "itemContainer": {} } }],
                           "spaces": ["z", { "id": "z", "containerIDs": ["unpinned", "y"] }] });
        with_stub["sidebar"]["containers"].as_array_mut().unwrap().insert(0, stub);
        assert_eq!(read_arc(&with_stub).unwrap().spaces, found.spaces);
        let link = |name: &str, title: &str| {
            let (name, title, url) = (name.into(), title.into(), format!("https://{title}.test/"));
            Item::Tab(Link { name, title, url, pinned: true, ..Link::default() })
        };
        assert_eq!(found.favorites, [link("My mail", "mail")]);
        assert_eq!((&*found.spaces[0].name, &*found.spaces[0].icon), ("Home", "🏠"));
        let Item::Folder { name, items } = &found.spaces[0].items[0] else { panic!("this is a folder") };
        assert_eq!(name, "Work");
        assert_eq!(items[0], link("", "docs"));
        assert_eq!(found.spaces[0].items[1], Item::Folder { name: "Trip".into(), items: vec![link("", "hut")] });
        assert!(read_arc(&json!({ "sidebar": 5 })).is_none());
    }
}
