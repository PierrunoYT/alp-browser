// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What the devices of the user share: bookmarks, boosts, own searches, spaces and pinned tabs. `sync.rs` decides
//! which change wins.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    App,
    bookmarks::Bookmark,
    boosts::Boost,
    profile::{read_json, replace_file},
    session::{self, Folder, FolderId, SavedTab, Space, SpaceId},
    sync::{self, Records},
    unix_time,
};

const CHECK: Duration = Duration::from_secs(20);
/// How often to look whether the worker has finished.
const WORKER_CHECK: Duration = Duration::from_millis(300);
/// A file that changed just now may change once more without looking different.
const SETTLED: Duration = Duration::from_secs(3);
const MIN_PASSWORD: usize = 8;
const EXTENSION: &str = "alp-sync";
/// Stands for the space of favorites, which every space shows.
const ALL_SPACES: &str = "*";

/// What the profile keeps. The password is no safer there than the bookmarks themselves, which are next to it.
#[derive(Clone, Serialize, Deserialize)]
struct Kept {
    folder: PathBuf,
    password: String,
    /// The name of the file of this device.
    device: String,
    records: Records,
    /// What another device has, but this one could not take over. The user has not deleted it.
    left_out: BTreeSet<String>,
}

type Stamps = HashMap<PathBuf, (SystemTime, u64)>;

#[derive(Default)]
struct Answer {
    others: Vec<Records>,
    /// The files that were read, and when they had changed.
    stamps: Stamps,
    other_password: bool,
    unreadable: bool,
}

pub struct Devices {
    file: PathBuf,
    kept: Option<Kept>,
    /// Whether the file in the folder is older than the records.
    unsaved: bool,
    /// Whether nothing got lost since the last time that Alp ran.
    checked: bool,
    stamps: Stamps,
    due: Instant,
    worker: Option<JoinHandle<io::Result<Answer>>>,
    /// Tells the worker that the user has stopped to share.
    stopped: Arc<AtomicBool>,
    problem: Option<&'static str>,
}

/// A pinned tab as other devices know it. They tell it by its space and address.
#[derive(Serialize, Deserialize)]
struct SharedTab {
    name: String,
    icon: String,
    /// The names of the folders that it is in, starting with the outer one.
    folder: Vec<String>,
}

#[derive(Serialize)]
struct DevicesState<'a> {
    folder: Option<&'a Path>,
    problem: Option<&'static str>,
}

/// Writes the file of this device if it has changed, and reads the new ones of the others.
fn exchange(kept: &Kept, write: bool, known: &Stamps, stopped: &AtomicBool) -> io::Result<Answer> {
    let own = kept.folder.join(format!("{}.{EXTENSION}", kept.device));
    if write {
        replace_file(&own, &sync::seal(&kept.records, &kept.password)?)?;
        // Then nobody else deletes it.
        if stopped.load(Ordering::SeqCst) {
            fs::remove_file(&own)?;
            return Ok(Answer::default());
        }
    }
    let mut answer = Answer::default();
    for entry in fs::read_dir(&kept.folder)? {
        let path = entry?.path();
        if path == own || path.extension().is_none_or(|extension| extension != EXTENSION) {
            continue;
        }
        let read = || {
            let file = fs::metadata(&path)?;
            let stamp = (file.modified()?, file.len());
            if !file.is_file() || known.get(&path) == Some(&stamp) {
                return Ok(None);
            }
            Ok::<_, io::Error>(Some((stamp, sync::open(&fs::read(&path)?, &kept.password)?)))
        };
        match read() {
            Ok(None) => {}
            Ok(Some((stamp, Some(records)))) => {
                answer.others.push(records);
                if stamp.0.elapsed().is_ok_and(|age| age > SETTLED) {
                    answer.stamps.insert(path, stamp);
                }
            }
            // It is read again the next time, as the service of the folder may not have finished with it.
            Ok(Some((_, None))) => answer.other_password = true,
            // The other devices have files of their own.
            Err(error) => {
                eprintln!("alp: cannot read {}: {error}", path.display());
                answer.unreadable = true;
            }
        }
    }
    Ok(answer)
}

impl Devices {
    pub fn open(profile: &Path) -> Self {
        let file = profile.join("sync.json");
        let kept: Option<Kept> = read_json(&file).unwrap_or_else(|error| {
            eprintln!("alp: cannot read what the devices share: {error}");
            None
        });
        Self {
            file,
            unsaved: kept.is_some(),
            checked: false,
            kept,
            stamps: Stamps::new(),
            due: Instant::now(),
            worker: None,
            stopped: Arc::default(),
            problem: None,
        }
    }

    fn save(&self) -> io::Result<()> {
        match &self.kept {
            Some(kept) => replace_file(&self.file, &serde_json::to_vec(kept)?),
            None => match fs::remove_file(&self.file) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            },
        }
    }
}

/// What the records have of the kinds of which nothing is here at all, such as all bookmarks.
fn lost(records: &Records, state: &BTreeMap<String, Value>) -> BTreeSet<String> {
    let kind = |name: &str| name.split(' ').next().unwrap_or_default().to_owned();
    let here: BTreeSet<String> = state.keys().map(|name| kind(name)).collect();
    records.names().filter(|name| !here.contains(&kind(name))).cloned().collect()
}

/// A space without what is only true on this device.
fn shared_space(space: &Space) -> Value {
    json!(Space { own_logins: false, had_logins: false, logins: None, ..space.clone() })
}

impl App {
    /// Whether this window has what the devices share.
    fn has_devices(&self) -> bool {
        !self.private && !self.small && self.session.is_some()
    }

    pub fn show_devices(&self) -> wry::Result<()> {
        let folder = self.devices.kept.as_ref().map(|kept| &*kept.folder);
        self.call_shell("showDevices", &DevicesState { folder, problem: self.devices.problem })
    }

    /// Starts to share through this folder.
    pub fn share_with_devices(&mut self, folder: &str, password: String) -> wry::Result<()> {
        if !self.has_devices() {
            return self.notify("This window has nothing that devices share");
        }
        let folder = PathBuf::from(folder.trim().trim_matches('"'));
        if !folder.is_absolute() || !folder.is_dir() {
            return self.notify("This folder does not exist");
        }
        if password.chars().count() < MIN_PASSWORD {
            return self.notify("The password needs at least 8 characters");
        }
        let mut random = [0; 8];
        if let Err(error) = getrandom::fill(&mut random) {
            eprintln!("alp: cannot make a name for this device: {error}");
            return self.notify("Could not start to share");
        }
        let device = random.iter().map(|byte| format!("{byte:02x}")).collect();
        let mut records = Records::default();
        // What this device has already is older than all that others have changed.
        records.note(&self.shared_state(), &BTreeSet::new(), 1);
        self.devices.kept = Some(Kept { folder, password, device, records, left_out: BTreeSet::new() });
        (self.devices.unsaved, self.devices.checked, self.devices.problem) = (true, true, None);
        self.devices.stamps.clear();
        self.devices.stopped = Arc::default();
        self.devices.due = Instant::now();
        self.save_devices()?;
        self.show_devices()
    }

    /// Everything stays on this device. The others keep what it had.
    pub fn stop_sharing(&mut self) -> wry::Result<()> {
        if !self.has_devices() {
            // That one would go on.
            return self.notify("Do this in the window that keeps your tabs");
        }
        self.devices.stopped.store(true, Ordering::SeqCst);
        if let Some(kept) = self.devices.kept.take() {
            let file = kept.folder.join(format!("{}.{EXTENSION}", kept.device));
            if let Err(error) = fs::remove_file(file)
                && error.kind() != io::ErrorKind::NotFound
            {
                eprintln!("alp: cannot delete the shared file of this device: {error}");
            }
        }
        (self.devices.worker, self.devices.problem) = (None, None);
        self.save_devices()?;
        self.show_devices()
    }

    fn save_devices(&self) -> wry::Result<()> {
        if let Err(error) = self.devices.save() {
            eprintln!("alp: cannot save what the devices share: {error}");
            return self.notify("Could not save what your devices share");
        }
        Ok(())
    }

    /// The names of the folders around a tab, starting with the outer one.
    fn folder_names(&self, mut folder: Option<FolderId>) -> Vec<String> {
        let mut names = Vec::new();
        while let Some(found) = folder.and_then(|id| self.folders.iter().find(|folder| folder.id == id)) {
            names.insert(0, found.name.clone());
            // `arrange_folders` makes sure that none is inside of itself.
            folder = found.parent;
        }
        names
    }

    fn shared_state(&self) -> BTreeMap<String, Value> {
        let mut state = BTreeMap::new();
        for Bookmark { title, url } in self.bookmarks.list() {
            state.insert(format!("bookmark {url}"), json!(title));
        }
        for (site, boost) in self.factory.blocker.boosts.all() {
            state.insert(format!("boost {site}"), json!(boost));
        }
        for (name, address) in self.searches.list() {
            state.insert(format!("search {name}"), json!(address));
        }
        for space in &self.spaces {
            state.insert(format!("space {}", space.id), shared_space(space));
        }
        for tab in self.tabs.iter().filter(|tab| tab.pinned) {
            let Some(home) = &tab.home else { continue };
            let space = if tab.favorite { ALL_SPACES.to_owned() } else { tab.space.to_string() };
            let (name, icon) = (tab.name.clone(), tab.icon.clone());
            let shared = SharedTab { name, icon, folder: self.folder_names(tab.folder) };
            state.insert(format!("tab {space} {home}"), json!(shared));
        }
        state
    }

    /// Keeps what the user has changed on this device since the last time, for the other ones.
    fn note_changes(&mut self) -> wry::Result<()> {
        let state = self.shared_state();
        let Some(kept) = &mut self.devices.kept else { return Ok(()) };
        let before = kept.records.clone();
        kept.left_out.retain(|name| !state.contains_key(name));
        kept.records.note(&state, &kept.left_out, unix_time());
        if kept.records != before {
            self.devices.unsaved = true;
            self.save_devices()?;
        }
        Ok(())
    }

    /// Notes the last changes when Alp closes. At the next start, a list that the user has emptied would look
    /// like one that got lost.
    pub fn note_last_changes(&mut self) {
        if self.has_devices()
            && self.devices.checked
            && let Err(error) = self.note_changes()
        {
            eprintln!("alp: {error}");
        }
    }

    /// Shares changes from time to time. Returns when to call this again, unless the user does not share anything.
    pub fn update_devices(&mut self) -> wry::Result<Option<Instant>> {
        if !self.has_devices() || self.devices.kept.is_none() {
            return Ok(None);
        }
        let now = Instant::now();
        if let Some(worker) = self.devices.worker.take_if(|worker| worker.is_finished()) {
            let answer = worker.join().unwrap_or_else(|_| Err(io::Error::other("the worker has crashed")));
            self.take_answer(answer)?;
        }
        if self.devices.worker.is_some() {
            return Ok(Some(now + WORKER_CHECK));
        }
        if self.devices.due > now {
            return Ok(Some(self.devices.due));
        }
        self.devices.due = now + CHECK;
        if !std::mem::replace(&mut self.devices.checked, true) {
            // A damaged file looks like an empty one. The other devices must not delete everything because of it.
            let state = self.shared_state();
            let lost = self.devices.kept.as_ref().map(|kept| lost(&kept.records, &state)).unwrap_or_default();
            if !lost.is_empty() {
                self.take_over(&lost)?;
            }
        }
        self.note_changes()?;
        let devices = &mut self.devices;
        let (Some(kept), known) = (devices.kept.clone(), devices.stamps.clone()) else { return Ok(None) };
        let write = std::mem::take(&mut devices.unsaved);
        let stopped = devices.stopped.clone();
        devices.worker = Some(thread::spawn(move || exchange(&kept, write, &known, &stopped)));
        Ok(Some(now + WORKER_CHECK))
    }

    fn take_answer(&mut self, answer: io::Result<Answer>) -> wry::Result<()> {
        let before = self.devices.problem;
        match answer {
            Err(error) => {
                eprintln!("alp: cannot share with other devices: {error}");
                // Maybe it could not write.
                self.devices.unsaved = true;
                self.devices.problem = Some("Alp cannot use the folder. It tries again.");
            }
            Ok(Answer { others, stamps, other_password, unreadable }) => {
                self.devices.problem = if other_password {
                    Some("A device in this folder uses another password.")
                } else {
                    unreadable.then_some("Alp cannot read the file of another device. It tries again.")
                };
                // The user may have changed something since the worker started.
                self.note_changes()?;
                let Some(kept) = &mut self.devices.kept else { return Ok(()) };
                let now = unix_time();
                let mut changed = BTreeSet::new();
                for records in others {
                    changed.extend(kept.records.merge(records, now));
                }
                self.devices.stamps.extend(stamps);
                if !changed.is_empty() {
                    self.take_over(&changed)?;
                    // Without this, new tabs would look deleted if Alp crashed now.
                    self.save_session(false);
                    // So that a device that never meets the other one hears about it, too.
                    self.devices.unsaved = true;
                    self.save_devices()?;
                }
            }
        }
        if self.devices.problem != before { self.show_devices() } else { Ok(()) }
    }

    /// Makes this device like the records with these names.
    fn take_over(&mut self, changed: &BTreeSet<String>) -> wry::Result<()> {
        let Some(kept) = &self.devices.kept else { return Ok(()) };
        let records = kept.records.clone();
        let named = |kind: &str| -> Vec<(String, Option<Value>)> {
            let entry = |name: &String| Some((name.strip_prefix(kind)?.to_owned(), records.get(name).cloned()));
            changed.iter().filter_map(entry).collect()
        };
        let bookmarks = named("bookmark ");
        if !bookmarks.is_empty() {
            let title = |title: Option<Value>| title.as_ref().and_then(Value::as_str).map(str::to_owned);
            let changes = bookmarks.into_iter().map(|(url, new)| (url, title(new))).collect();
            self.change_bookmarks(|own| own.take_over(changes))?;
        }
        let boosts = named("boost ");
        let has_boosts = !boosts.is_empty();
        for (site, boost) in boosts {
            // Without one, the site gets its own look back.
            let boost = boost.map_or(Ok(Boost::default()), serde_json::from_value);
            let set = boost.map_err(io::Error::from).and_then(|boost| self.factory.blocker.boosts.set(site, boost));
            if let Err(error) = set {
                eprintln!("alp: cannot take over a boost: {error}");
            }
        }
        if has_boosts {
            self.apply_filter();
        }
        for (name, address) in named("search ") {
            let done = match address.as_ref().and_then(Value::as_str) {
                Some(address) => self.searches.add(&name, address).map(|_| ()),
                None => self.searches.remove(&name),
            };
            if let Err(error) = done {
                eprintln!("alp: cannot take over a search: {error}");
            }
        }
        let spaces = named("space ");
        for space in spaces.iter().filter_map(|(_, space)| space.clone()) {
            self.take_over_space(space);
        }
        for (place, tab) in named("tab ") {
            let Some((space, url)) = place.split_once(' ') else { continue };
            match tab {
                Some(tab) => self.take_over_tab(space, url, tab),
                None => self.drop_shared_tab(space, url)?,
            }
        }
        for (id, _) in spaces.iter().filter(|(_, space)| space.is_none()) {
            // One that this device still uses stays, and comes back on the others.
            if let Ok(id) = id.parse()
                && !self.tabs.iter().any(|tab| tab.space == id && !tab.favorite)
            {
                self.remove_space(id)?;
            }
        }
        session::arrange_folders(&mut self.folders);
        self.render()?;
        let state = self.shared_state();
        if let Some(kept) = &mut self.devices.kept {
            let is_missing = |name: &&String| records.get(name).is_some() && !state.contains_key(*name);
            kept.left_out.extend(changed.iter().filter(is_missing).cloned());
        }
        Ok(())
    }

    fn take_over_space(&mut self, space: Value) {
        let Ok(new) = serde_json::from_value::<Space>(space) else { return };
        match self.spaces.iter_mut().find(|space| space.id == new.id) {
            Some(space) => {
                let Space { own_logins, had_logins, logins, .. } = *space;
                *space = Space { own_logins, had_logins, logins, ..new };
            }
            None => {
                self.next_space = self.next_space.max(new.id.saturating_add(1));
                // The space may have been here before, and what websites have kept in it must not come back.
                let logins = Some(self.take_space_number());
                self.spaces.push(Space { own_logins: false, had_logins: false, logins, ..new });
            }
        }
    }

    fn shared_tab(&self, space: &str, url: &str) -> Option<usize> {
        self.tabs.iter().position(|tab| {
            let is_here = if tab.favorite { space == ALL_SPACES } else { tab.space.to_string() == space };
            tab.pinned && is_here && tab.home.as_deref() == Some(url)
        })
    }

    fn take_over_tab(&mut self, space: &str, url: &str, tab: Value) {
        let Ok(SharedTab { name, icon, folder }) = serde_json::from_value(tab) else { return };
        let Ok(address) = url::Url::parse(url) else { return };
        if !matches!(address.scheme(), "http" | "https") {
            return;
        }
        let favorite = space == ALL_SPACES;
        let space = if favorite { Some(self.space) } else { space.parse().ok() };
        let Some(space) = space.filter(|id| self.spaces.iter().any(|space| space.id == *id)) else { return };
        let known = self.shared_tab(&if favorite { ALL_SPACES.to_owned() } else { space.to_string() }, url);
        let folder = if favorite { None } else { self.folder_with_names(space, &folder) };
        if let Some(index) = known {
            let tab = &mut self.tabs[index];
            (tab.name, tab.icon, tab.folder) = (name, icon, folder);
            return;
        }
        let tab = self.factory.restore(&SavedTab {
            url: url.to_owned(),
            title: address.host_str().unwrap_or_default().to_owned(),
            pinned: true,
            favorite,
            home: Some(url.to_owned()),
            space,
            folder,
            used: unix_time(),
            name,
            icon,
        });
        self.tabs.push(tab);
    }

    /// Finds the folder in others with these names, and makes those that are missing.
    fn folder_with_names(&mut self, space: SpaceId, names: &[String]) -> Option<FolderId> {
        let mut parent = None;
        for name in names {
            let is_it = |folder: &&Folder| (folder.space, folder.parent, &folder.name) == (space, parent, name);
            let id = self.folders.iter().find(is_it).map(|folder| folder.id).unwrap_or_else(|| {
                let id = self.folders.iter().map(|folder| folder.id + 1).max().unwrap_or_default();
                self.folders.push(Folder::new(id, space, name.clone(), parent));
                id
            });
            parent = Some(id);
        }
        parent
    }

    /// Closes a tab that another device does not have anymore. One that the user has opened here only loses its pin.
    fn drop_shared_tab(&mut self, space: &str, url: &str) -> wry::Result<()> {
        let Some(index) = self.shared_tab(space, url) else { return Ok(()) };
        if self.tabs[index].page.is_some() || self.tabs.len() == 1 {
            // Also brings a favorite into the space on screen, which may have no other tab.
            return self.toggle_pin(index);
        }
        self.close(index).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_when_everything_of_a_kind_is_gone() {
        let state = |names: &[&str]| names.iter().map(|name| ((*name).to_owned(), json!(1))).collect();
        let mut records = Records::default();
        let all = state(&["bookmark a", "bookmark b", "search c"]);
        records.note(&all, &BTreeSet::new(), 100);
        assert!(lost(&records, &all).is_empty());
        // The user may have deleted some.
        assert!(lost(&records, &state(&["bookmark a", "search c"])).is_empty());
        assert_eq!(Vec::from_iter(lost(&records, &state(&["search c"]))), ["bookmark a", "bookmark b"]);
    }

    #[test]
    fn devices_exchange_their_files() {
        let folder = std::env::temp_dir().join(format!("alp-devices-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let device = |name: &str, password: &str| {
            let mut records = Records::default();
            records.note(&BTreeMap::from([(name.to_owned(), json!(1))]), &BTreeSet::new(), 100);
            let (password, device) = (password.to_owned(), name.to_owned());
            Kept { folder: folder.clone(), password, device, records, left_out: BTreeSet::new() }
        };
        let (one, two) = (device("one", "ferret 1"), device("two", "ferret 1"));
        let sharing = AtomicBool::new(false);
        let exchange = |kept: &Kept, write, known: &Stamps| exchange(kept, write, known, &sharing);
        assert!(exchange(&one, true, &Stamps::new()).unwrap().others.is_empty());
        let answer = exchange(&two, true, &Stamps::new()).unwrap();
        assert_eq!(answer.others, std::slice::from_ref(&one.records));
        // Another change could give the file the same time.
        assert!(answer.stamps.is_empty());
        let file = fs::File::options().write(true).open(folder.join("one.alp-sync")).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(60)).unwrap();
        drop(file);
        let answer = exchange(&two, true, &Stamps::new()).unwrap();
        // Files that have not changed are not read again.
        assert!(exchange(&two, false, &answer.stamps).unwrap().others.is_empty());
        let stranger = exchange(&device("three", "ferret 2"), false, &Stamps::new()).unwrap();
        assert!(stranger.others.is_empty() && stranger.other_password);

        // One that is damaged does not keep the others away.
        let damaged = [sync::seal(&one.records, "ferret 1").unwrap(), b"x".to_vec()].concat();
        fs::write(folder.join("a.alp-sync"), damaged).unwrap();
        fs::create_dir(folder.join("b.alp-sync")).unwrap();
        assert_eq!(exchange(&two, false, &Stamps::new()).unwrap().others, [one.records]);

        // The user has stopped to share while it was writing.
        sharing.store(true, Ordering::SeqCst);
        exchange(&two, true, &Stamps::new()).unwrap();
        assert!(!folder.join("two.alp-sync").exists());
        fs::remove_dir_all(&folder).unwrap();
        assert!(exchange(&two, false, &Stamps::new()).is_err());
    }
}
