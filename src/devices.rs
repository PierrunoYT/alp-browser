// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What the devices of the user share: bookmarks, boosts, own searches, spaces and pinned tabs. `sync.rs` decides
//! which change wins.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs, io,
    path::{Path, PathBuf},
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    App,
    bookmarks::Bookmark,
    boosts::Boost,
    profile::{random_name, read_json, replace_file},
    searches,
    session::{self, Folder, FolderId, SavedTab, SessionFile, Space, SpaceId},
    sync::{self, Behind, Records},
    unix_time,
};

const CHECK: Duration = Duration::from_secs(20);
/// How often to look whether the worker has finished.
const WORKER_CHECK: Duration = Duration::from_millis(300);
/// A file that changed just now may change once more without looking different.
const SETTLED: Duration = Duration::from_secs(3);
/// How long a window that closes waits for the folder to take the last changes.
const PATIENCE: Duration = Duration::from_secs(3);
const MIN_PASSWORD: usize = 8;
const EXTENSION: &str = "alp-sync";
/// Stands for the space of favorites, which every space shows.
const ALL_SPACES: &str = "*";
/// The key of the space that every Alp starts with. It is the same one on all devices.
const FIRST_SPACE: &str = "main";

/// What the profile keeps. The password is no safer there than the bookmarks themselves, which are next to it.
#[derive(Clone, Serialize, Deserialize)]
struct Kept {
    folder: PathBuf,
    password: String,
    /// The name of the file of this device.
    device: String,
    records: Records,
    behind: Behind,
}

/// When a file had changed, its size, and when to read it again although it is the same. Something in it can be too far
/// in the future to count yet.
type Stamps = HashMap<PathBuf, (SystemTime, u64, Option<u64>)>;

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
    /// Whether the file in the profile is older than the records.
    dirty: bool,
    /// Whether the file in the folder is older than the records.
    unsaved: bool,
    /// Whether nothing got lost since the last time that Alp ran.
    checked: bool,
    /// The names of what this device still has to take over.
    due_names: BTreeSet<String>,
    stamps: Stamps,
    due: Instant,
    worker: Option<JoinHandle<io::Result<Answer>>>,
    /// The folder and password that the user has chosen, until a worker knows whether the folder is there.
    starting: Option<(PathBuf, String, JoinHandle<bool>)>,
    /// Deletes the file of this device, as the user has stopped to share.
    stopping: Option<JoinHandle<io::Result<()>>>,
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

impl Kept {
    /// The file of this device for the others.
    fn shared_file(&self) -> PathBuf {
        self.folder.join(format!("{}.{EXTENSION}", self.device))
    }

    fn publish(&self) -> io::Result<()> {
        replace_file(&self.shared_file(), &sync::seal(&self.records, &self.password)?)
    }
}

/// Writes the file of this device if it has changed, and reads the new ones of the others.
fn exchange(kept: &Kept, write: bool, known: &Stamps) -> io::Result<Answer> {
    let own = kept.shared_file();
    if write {
        kept.publish()?;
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
            let is_known = known.get(&path).is_some_and(|(changed, size, due)| {
                (*changed, *size) == stamp && due.is_none_or(|due| unix_time() < due)
            });
            if !file.is_file() || is_known {
                return Ok(None);
            }
            Ok::<_, io::Error>(Some((stamp, sync::open(&fs::read(&path)?, &kept.password)?)))
        };
        match read() {
            Ok(None) => {}
            Ok(Some((stamp, Some(records)))) => {
                if stamp.0.elapsed().is_ok_and(|age| age > SETTLED) {
                    answer.stamps.insert(path, (stamp.0, stamp.1, records.next_due(unix_time())));
                }
                answer.others.push(records);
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
            dirty: false,
            unsaved: kept.is_some(),
            checked: false,
            due_names: BTreeSet::new(),
            kept,
            stamps: Stamps::new(),
            due: Instant::now(),
            worker: None,
            starting: None,
            stopping: None,
            problem: None,
        }
    }

    /// Forgets what the devices share, and deletes the file of this one. The folder can be on another computer that
    /// does not answer.
    fn stop(&mut self) {
        let worker = self.worker.take();
        self.stopping = self.kept.take().map(|kept| {
            thread::spawn(move || {
                // It could write the file once more.
                worker.map(join);
                match fs::remove_file(kept.shared_file()) {
                    Err(error) if error.kind() != io::ErrorKind::NotFound => {
                        eprintln!("alp: cannot delete the shared file of this device: {error}");
                        Err(error)
                    }
                    _ => Ok(()),
                }
            })
        });
        (self.starting, self.problem, self.dirty) = (None, None, false);
        self.due_names.clear();
    }

    /// What the user should know, if something is wrong.
    fn problem(&self) -> Option<&'static str> {
        let is_stuck = self.dirty || !self.due_names.is_empty();
        self.problem.or(is_stuck.then_some("Alp cannot save what your devices share. It tries again."))
    }

    /// Gives the others the last changes before Alp closes. If that takes too long, the next start does it.
    fn finish(&mut self, patience: Duration) {
        let due = Instant::now() + patience;
        if let Some(worker) = self.worker.take() {
            // Both would write the same file.
            let Some(answer) = wait(worker, due) else { return };
            self.unsaved |= answer.is_err();
        }
        let Some(kept) = self.kept.take_if(|_| self.unsaved) else { return };
        if let Some(Err(error)) = wait(thread::spawn(move || kept.publish()), due) {
            eprintln!("alp: cannot share the last changes: {error}");
        }
    }
}

/// Waits for a worker, but not forever, as the folder can be on another computer.
fn wait<T>(worker: JoinHandle<io::Result<T>>, due: Instant) -> Option<io::Result<T>> {
    while !worker.is_finished() {
        if Instant::now() >= due {
            return None;
        }
        thread::sleep(Duration::from_millis(5));
    }
    Some(join(worker))
}

fn join<T>(worker: JoinHandle<io::Result<T>>) -> io::Result<T> {
    worker.join().unwrap_or_else(|_| Err(io::Error::other("the worker has crashed")))
}

/// Gives new spaces their keys. Their numbers are those of this device, and another one could have the same.
fn give_keys(spaces: &mut [Space]) -> io::Result<()> {
    for space in spaces.iter_mut().filter(|space| space.key.is_empty()) {
        space.key = if space.id == 0 { FIRST_SPACE.to_owned() } else { random_name()? };
    }
    Ok(())
}

/// Adds the pinned tabs that this device could not take over without their space, which is among the names now.
fn add_tabs_of_spaces(names: &mut BTreeSet<String>, behind: &Behind) {
    let keys = names.iter().filter_map(|name| name.strip_prefix("space "));
    let starts: Vec<String> = keys.map(|key| format!("tab {key} ")).collect();
    names.extend(behind.keys().filter(|name| starts.iter().any(|start| name.starts_with(start))).cloned());
}

/// Removes these folders, which other devices have taken tabs out of, and those around them, unless something is left
/// in them.
fn remove_left_folders(folders: &mut Vec<Folder>, left: Vec<FolderId>, has_tabs: impl Fn(FolderId) -> bool) {
    for id in left {
        let mut next = Some(id);
        while let Some(place) = next.and_then(|id| folders.iter().position(|folder| folder.id == id)) {
            let Folder { id, parent, ref github, .. } = folders[place];
            if github.is_some() || has_tabs(id) || folders.iter().any(|folder| folder.parent == Some(id)) {
                break;
            }
            folders.remove(place);
            next = parent;
        }
    }
}

/// A space without what is only true on this device.
fn shared_space(space: &Space) -> Value {
    json!(Space { id: 0, key: String::new(), ..space.clone().without_profile() })
}

impl App {
    /// Whether this window has what the devices share.
    fn has_devices(&self) -> bool {
        !self.private && !self.small && self.session.is_some()
    }

    pub fn show_devices(&self) -> wry::Result<()> {
        let folder = self.devices.kept.as_ref().map(|kept| &*kept.folder);
        self.call_shell("showDevices", &DevicesState { folder, problem: self.devices.problem() })
    }

    /// Starts to share through this folder.
    pub fn share_with_devices(&mut self, folder: &str, password: String) -> wry::Result<()> {
        if !self.has_devices() {
            return self.notify("This window has nothing that devices share");
        }
        let folder = PathBuf::from(folder.trim().trim_matches('"'));
        if !folder.is_absolute() {
            return self.notify("This folder does not exist");
        }
        if password.chars().count() < MIN_PASSWORD {
            return self.notify("The password needs at least 8 characters");
        }
        // It can be on another computer that does not answer.
        let chosen = folder.clone();
        self.devices.starting = Some((folder, password, thread::spawn(move || chosen.is_dir())));
        self.devices.problem = Some("Looking for the folder…");
        self.show_devices()
    }

    /// Starts to share if the chosen folder is there.
    fn use_folder(&mut self, folder: PathBuf, password: String, exists: bool) -> wry::Result<()> {
        self.devices.problem = None;
        self.show_devices()?;
        if !exists {
            return self.notify("This folder does not exist");
        }
        let device = match random_name() {
            Ok(device) => device,
            Err(error) => {
                eprintln!("alp: cannot make a name for this device: {error}");
                return self.notify("Could not start to share");
            }
        };
        let mut records = Records::default();
        // What this device has already is older than all that others have changed.
        records.note(&self.shared_state(), &mut Behind::new(), 1);
        self.devices.kept = Some(Kept { folder, password, device, records, behind: Behind::new() });
        if !self.save_devices() {
            (self.devices.kept, self.devices.dirty) = (None, false);
            return self.notify("Could not start to share");
        }
        (self.devices.unsaved, self.devices.checked) = (true, true);
        self.devices.stamps.clear();
        self.devices.due = Instant::now();
        self.show_devices()
    }

    /// Everything stays on this device. The others keep what it had.
    pub fn stop_sharing(&mut self) -> wry::Result<()> {
        if !self.has_devices() {
            // That one would go on.
            return self.notify("Do this in the window that keeps your tabs");
        }
        // As long as this file is there, the next start would go on.
        if let Err(error) = fs::remove_file(&self.devices.file)
            && error.kind() != io::ErrorKind::NotFound
        {
            eprintln!("alp: cannot stop to share: {error}");
            return self.notify("Could not stop sharing. Try again.");
        }
        self.devices.stop();
        self.show_devices()
    }

    /// Returns whether that worked.
    fn save_devices(&mut self) -> bool {
        self.devices.dirty = true;
        // The tabs go first. At the next start, those that only the records have would look deleted.
        if !self.save_session(false) {
            return false;
        }
        let Some(kept) = &self.devices.kept else { return false };
        let saved = serde_json::to_vec(kept).map_err(io::Error::from);
        let saved = saved.and_then(|content| replace_file(&self.devices.file, &content));
        if let Err(error) = &saved {
            eprintln!("alp: cannot save what the devices share: {error}");
        }
        self.devices.dirty = saved.is_err();
        saved.is_ok()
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

    /// The kinds of things whose files were damaged or missing at the start. An empty list then does not mean that the
    /// user has deleted everything.
    fn lost_kinds(&self) -> Vec<&'static str> {
        let has_lost_tabs = self.session.as_ref().is_some_and(SessionFile::is_lost);
        let kinds = [
            ("bookmark ", self.bookmarks.is_lost()),
            ("boost ", self.factory.blocker.boosts.is_lost()),
            ("search ", self.searches.is_lost()),
            ("space ", has_lost_tabs),
            ("tab ", has_lost_tabs),
        ];
        kinds.into_iter().filter(|(_, is_lost)| *is_lost).map(|(kind, _)| kind).collect()
    }

    /// What this device has of all that devices share, by the names of the records.
    fn shared_state(&mut self) -> BTreeMap<String, Value> {
        if let Err(error) = give_keys(&mut self.spaces) {
            eprintln!("alp: cannot share a new space yet: {error}");
        }
        let mut state = BTreeMap::new();
        for Bookmark { title, url } in self.bookmarks.list() {
            state.insert(format!("bookmark {url}"), json!(title));
        }
        for (site, boost) in self.factory.blocker.boosts.all() {
            state.insert(format!("boost {site}"), json!(boost));
        }
        for (name, address) in self.searches.list() {
            state.insert(format!("search {}", searches::key(name)), json!((name, address)));
        }
        for space in self.spaces.iter().filter(|space| !space.key.is_empty()) {
            state.insert(format!("space {}", space.key), shared_space(space));
        }
        for tab in self.tabs.iter().filter(|tab| tab.pinned) {
            let Some(home) = &tab.home else { continue };
            let space = self.spaces.iter().find(|space| space.id == tab.space).map(|space| &*space.key);
            let space = if tab.favorite { Some(ALL_SPACES) } else { space.filter(|key| !key.is_empty()) };
            let Some(space) = space else { continue };
            let (name, icon) = (tab.name.clone(), tab.icon.clone());
            let shared = SharedTab { name, icon, folder: self.folder_names(tab.folder) };
            // The user can pin a page twice. The first one stands for both, as `shared_tab` finds that.
            state.entry(format!("tab {space} {home}")).or_insert_with(|| json!(shared));
        }
        state
    }

    /// Notes what the user has changed on this device since the last time, for the other ones.
    fn note_changes(&mut self) {
        let state = self.shared_state();
        if let Some(Kept { records, behind, .. }) = &mut self.devices.kept
            && records.note(&state, behind, unix_time())
        {
            (self.devices.unsaved, self.devices.dirty) = (true, true);
        }
    }

    /// Shares the last changes when Alp closes.
    pub fn note_last_changes(&mut self) {
        if let Some(worker) = self.devices.stopping.take() {
            // The file would otherwise stay in the folder.
            wait(worker, Instant::now() + PATIENCE);
        }
        if !self.has_devices() || !self.devices.checked || self.devices.kept.is_none() {
            return;
        }
        self.note_changes();
        if self.devices.dirty {
            self.save_devices();
        }
        self.devices.finish(PATIENCE);
    }

    /// Shares changes from time to time. Returns when to call this again, unless the user does not share anything.
    pub fn update_devices(&mut self) -> wry::Result<Option<Instant>> {
        if let Some((folder, password, worker)) =
            self.devices.starting.take_if(|(.., worker)| worker.is_finished())
        {
            self.use_folder(folder, password, worker.join().unwrap_or_default())?;
        }
        if self.devices.starting.is_some() {
            return Ok(Some(Instant::now() + WORKER_CHECK));
        }
        if !self.has_devices() || self.devices.kept.is_none() {
            return Ok(None);
        }
        let before = self.devices.problem();
        let next = self.exchange_with_devices()?;
        if self.devices.problem() != before {
            self.show_devices()?;
        }
        Ok(next)
    }

    fn exchange_with_devices(&mut self) -> wry::Result<Option<Instant>> {
        let now = Instant::now();
        if let Some(worker) = self.devices.worker.take_if(|worker| worker.is_finished()) {
            self.take_answer(join(worker))?;
        }
        if self.devices.worker.is_some() {
            return Ok(Some(now + WORKER_CHECK));
        }
        if self.devices.due > now {
            return Ok(Some(self.devices.due));
        }
        self.devices.due = now + CHECK;
        if !std::mem::replace(&mut self.devices.checked, true) {
            // The other devices must not delete everything because of a damaged file.
            let (state, lost) = (self.shared_state(), self.lost_kinds());
            if let Some(Kept { records, behind, .. }) = &mut self.devices.kept {
                records.restore(&lost, &state, behind);
                self.devices.due_names = behind.keys().cloned().collect();
            }
        }
        if !self.devices.due_names.is_empty() {
            // What another window has changed is newer than what this device still has to take over.
            self.reload_settings()?;
        }
        self.note_changes();
        self.catch_up()?;
        let devices = &mut self.devices;
        let (Some(kept), known) = (devices.kept.clone(), devices.stamps.clone()) else { return Ok(None) };
        let write = std::mem::take(&mut devices.unsaved);
        devices.worker = Some(thread::spawn(move || exchange(&kept, write, &known)));
        Ok(Some(now + WORKER_CHECK))
    }

    fn take_answer(&mut self, answer: io::Result<Answer>) -> wry::Result<()> {
        match answer {
            Err(error) => {
                eprintln!("alp: cannot share with other devices: {error}");
                // Maybe it could not write.
                self.devices.unsaved = true;
                self.devices.problem = Some("Alp cannot use the folder. It tries again.");
                Ok(())
            }
            Ok(Answer { others, stamps, other_password, unreadable }) => {
                self.devices.problem = if other_password {
                    Some("A device in this folder uses another password.")
                } else {
                    unreadable.then_some("Alp cannot read the file of another device. It tries again.")
                };
                if !others.is_empty() {
                    // Another window may have changed a bookmark, which the others must not replace with an older one.
                    self.reload_settings()?;
                }
                // The user may have changed something since the worker started.
                self.note_changes();
                let devices = &mut self.devices;
                let Some(Kept { records, behind, .. }) = &mut devices.kept else { return Ok(()) };
                let now = unix_time();
                for other in others {
                    if records.merge(other, behind, &mut devices.due_names, now) {
                        // So that a device that never meets the other one hears about it, too.
                        (devices.unsaved, devices.dirty) = (true, true);
                    }
                }
                devices.stamps.extend(stamps);
                self.catch_up()
            }
        }
    }

    /// Makes this device like the records, as far as it is behind them.
    fn catch_up(&mut self) -> wry::Result<()> {
        // If Alp stops halfway, the next start has to know what the user has not changed.
        if self.devices.dirty && !self.save_devices() {
            return Ok(());
        }
        let mut names = std::mem::take(&mut self.devices.due_names);
        let Some(Kept { behind, .. }) = &self.devices.kept else { return Ok(()) };
        // The user may have changed some since.
        names.retain(|name| behind.contains_key(name));
        add_tabs_of_spaces(&mut names, behind);
        if names.is_empty() {
            return Ok(());
        }
        let failed = self.take_over(&names)?;
        let state = self.shared_state();
        if let Some(Kept { records, behind, .. }) = &mut self.devices.kept {
            records.settle(&names, &failed, &state, behind);
        }
        self.devices.due_names = failed;
        // From now on, the user could undo what this device has taken over, also in another window.
        self.save_devices();
        Ok(())
    }

    /// Makes this device like the records with these names. Returns those that it could not save.
    fn take_over(&mut self, names: &BTreeSet<String>) -> wry::Result<BTreeSet<String>> {
        let mut failed = BTreeSet::new();
        let mut check = |kind: &str, saved: io::Result<()>| {
            if let Err(error) = saved {
                eprintln!("alp: cannot save what other devices have changed: {error}");
                failed.extend(names.iter().filter(|name| name.starts_with(kind)).cloned());
            }
        };
        let Some(Kept { records, .. }) = &self.devices.kept else { return Ok(failed) };
        let named = |kind: &str| -> Vec<(String, Option<Value>)> {
            let entry = |name: &String| Some((name.strip_prefix(kind)?.to_owned(), records.get(name).cloned()));
            names.iter().filter_map(entry).collect()
        };
        let (bookmarks, boosts, searches) = (named("bookmark "), named("boost "), named("search "));
        let (spaces, tabs) = (named("space "), named("tab "));
        let is_in_settings = !searches.is_empty() || !spaces.is_empty();
        if !bookmarks.is_empty() {
            let title = |title: Option<Value>| title.as_ref().and_then(Value::as_str).map(str::to_owned);
            let changes = bookmarks.into_iter().map(|(url, new)| (url, title(new))).collect();
            check("bookmark ", self.bookmarks.take_over(changes));
            self.fill_start_pages()?;
            self.fill_bookmarks_bar()?;
        }
        if !boosts.is_empty() {
            // Without a boost, the site gets its own look back.
            let changes = boosts.into_iter().filter_map(|(site, boost)| {
                let boost = boost.map_or(Some(Boost::default()), |boost| serde_json::from_value(boost).ok());
                Some((site, boost?))
            });
            let changes = changes.collect();
            check("boost ", self.factory.blocker.boosts.take_over(changes));
            self.apply_filter();
        }
        if !searches.is_empty() {
            let changes = searches.into_iter().filter_map(|(key, search)| {
                Some((key, search.map(serde_json::from_value).transpose().ok()?))
            });
            let changes = changes.collect();
            check("search ", self.searches.take_over(changes));
        }
        for (key, space) in &spaces {
            if let Some(space) = space {
                self.take_over_space(key, space);
            }
        }
        let mut left = Vec::new();
        for (place, tab) in tabs {
            let Some((space, url)) = place.split_once(' ') else { continue };
            match tab {
                Some(tab) => self.take_over_tab(space, url, tab, &mut left),
                None => self.drop_shared_tab(space, url, &mut left)?,
            }
        }
        let tabs = &self.tabs;
        remove_left_folders(&mut self.folders, left, |id| tabs.iter().any(|tab| tab.folder == Some(id)));
        for (key, _) in spaces.iter().filter(|(_, space)| space.is_none()) {
            // One that this device still uses stays, and comes back on the others.
            if let Some(id) = self.space_with_key(key)
                && !self.tabs.iter().any(|tab| tab.space == id && !tab.favorite)
            {
                self.remove_space(id)?;
            }
        }
        session::arrange_folders(&mut self.folders);
        self.render()?;
        if is_in_settings {
            self.refresh_settings()?;
        }
        Ok(failed)
    }

    fn space_with_key(&self, key: &str) -> Option<SpaceId> {
        self.spaces.iter().find(|space| space.key == key).map(|space| space.id)
    }

    fn take_over_space(&mut self, key: &str, space: &Value) {
        let Ok(new) = Space::deserialize(space) else { return };
        let key = key.to_owned();
        match self.spaces.iter_mut().find(|space| space.key == key) {
            Some(space) => {
                let Space { id, own_logins, shared_profile, had_logins, .. } = *space;
                *space = Space { id, key, own_logins, shared_profile, had_logins, ..new };
            }
            None => {
                // The space may have been here before, and what websites have kept in it must not come back.
                let id = self.take_space_number();
                self.spaces.push(Space { id, key, ..new.without_profile() });
            }
        }
    }

    fn shared_tab(&self, space: &str, url: &str) -> Option<usize> {
        let id = self.space_with_key(space);
        self.tabs.iter().position(|tab| {
            let is_here = if tab.favorite { space == ALL_SPACES } else { Some(tab.space) == id };
            tab.pinned && is_here && tab.home.as_deref() == Some(url)
        })
    }

    /// Adds the folder that the tab leaves to `left`.
    fn take_over_tab(&mut self, space: &str, url: &str, tab: Value, left: &mut Vec<FolderId>) {
        let Ok(SharedTab { name, icon, folder }) = serde_json::from_value(tab) else { return };
        let Ok(address) = url::Url::parse(url) else { return };
        if !matches!(address.scheme(), "http" | "https") {
            return;
        }
        let known = self.shared_tab(space, url);
        let favorite = space == ALL_SPACES;
        let space = if favorite { Some(self.space) } else { self.space_with_key(space) };
        let Some(space) = space else { return };
        let folder = if favorite { None } else { self.folder_with_names(space, &folder) };
        if let Some(index) = known {
            let tab = &mut self.tabs[index];
            left.extend(tab.folder);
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
                let id = self.take_folder_number();
                self.folders.push(Folder::new(id, space, name.clone(), parent));
                id
            });
            parent = Some(id);
        }
        parent
    }

    /// Closes a tab that another device does not have anymore, also if the user has pinned the page here twice. One
    /// that the user has opened here only loses its pin. Adds the folders that they leave to `left`.
    fn drop_shared_tab(&mut self, space: &str, url: &str, left: &mut Vec<FolderId>) -> wry::Result<()> {
        while let Some(index) = self.shared_tab(space, url) {
            left.extend(self.tabs[index].folder);
            let tab = &self.tabs[index];
            if tab.page.is_some() || tab.sleeping || self.tabs.len() == 1 {
                // Also brings a favorite into the space on screen, which may have no other tab.
                self.toggle_pin(index)?;
            } else {
                self.close(index)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_never_take_different_spaces_for_the_same() {
        // Both devices have made a space in the same second.
        let mut one = [Space::new(0, "Main".into()), Space::new(100, "Work".into())];
        let mut two = [Space::new(0, "Main".into()), Space::new(100, "Trip".into())];
        give_keys(&mut one).unwrap();
        give_keys(&mut two).unwrap();
        assert_eq!(one[0].key, two[0].key);
        assert_ne!(one[1].key, two[1].key);
        let before = one.clone();
        give_keys(&mut one).unwrap();
        assert_eq!(one, before);
        // Neither the number nor the logins of this device are for the others.
        one[1].own_logins = true;
        let there = Space { id: 7, key: "other".into(), ..Space::new(0, "Work".into()) };
        assert_eq!(shared_space(&one[1]), shared_space(&there));
        one[1].own_logins = false;
        one[1].shared_profile = Some(0);
        assert_eq!(shared_space(&one[1]), shared_space(&there));
    }

    #[test]
    fn folders_go_with_their_last_tab_and_others_stay() {
        let folder = |id, parent| Folder::new(id, 0, id.to_string(), parent);
        let mut folders = vec![
            // Two inside of the same one.
            folder(1, None),
            folder(2, Some(1)),
            folder(3, Some(1)),
            // The user keeps an empty one in this.
            folder(4, None),
            folder(5, Some(4)),
            folder(6, Some(4)),
            // Still has a tab.
            folder(7, None),
            Folder { github: Some("ferret".into()), ..folder(8, None) },
            // Nobody has taken anything out of it.
            folder(9, None),
        ];
        remove_left_folders(&mut folders, vec![1, 2, 3, 3, 5, 7, 8], |id| id == 7);
        assert_eq!(folders.iter().map(|folder| folder.id).collect::<Vec<_>>(), [4, 6, 7, 8, 9]);
    }

    #[test]
    fn a_space_that_comes_back_brings_its_tabs() {
        let mut records = Records::default();
        let both = |tab: &str| BTreeMap::from([("space b".to_owned(), json!("Trip")), (tab.to_owned(), json!("1"))]);
        records.note(&both("tab b https://map.test/"), &mut Behind::new(), 200);
        // This device has no such space, and could take over only the space of the other one.
        let tabs = ["tab b https://map.test/", "tab bc https://map.test/", "bookmark tab b "];
        let mut behind: Behind = tabs.iter().map(|name| ((*name).to_owned(), None)).collect();
        behind.insert("space b".to_owned(), None);
        let mut names = BTreeSet::from(["space b".to_owned()]);
        add_tabs_of_spaces(&mut names, &behind);
        assert_eq!(names, BTreeSet::from(["space b".to_owned(), "tab b https://map.test/".to_owned()]));
        // Then, nothing of that is left to do.
        let current = both("tab b https://map.test/");
        records.settle(&names, &BTreeSet::new(), &current, &mut behind);
        assert_eq!(behind.len(), 2);
    }

    #[test]
    fn deletes_the_file_of_a_device_that_stops() {
        let folder = std::env::temp_dir().join(format!("alp-devices-stop-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let (password, device) = ("ferret 1".to_owned(), "one".to_owned());
        let kept = Kept { folder: folder.clone(), password, device, records: Records::default(), behind: Behind::new() };
        let mut devices = Devices { kept: Some(kept.clone()), ..Devices::open(&folder) };
        // One is still writing.
        let worker = kept.clone();
        devices.worker = Some(thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            exchange(&worker, true, &Stamps::new())
        }));
        devices.stop();
        assert!(devices.kept.is_none() && devices.worker.is_none());
        devices.stopping.take().unwrap().join().unwrap().unwrap();
        assert!(!kept.shared_file().exists());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn shares_the_last_changes_before_it_closes() {
        let profile = std::env::temp_dir().join(format!("alp-devices-last-{}", std::process::id()));
        fs::create_dir_all(&profile).unwrap();
        let mut records = Records::default();
        records.note(&BTreeMap::from([("bookmark a".to_owned(), json!("A"))]), &mut Behind::new(), 100);
        let (folder, password, device) = (profile.clone(), "ferret 1".to_owned(), "one".to_owned());
        let kept = Kept { folder, password, device, records, behind: Behind::new() };
        let file = kept.shared_file();
        let mut devices = Devices { kept: Some(kept.clone()), unsaved: false, ..Devices::open(&profile) };
        // Deriving the key takes long in a debug build.
        let patience = Duration::from_secs(120);
        devices.finish(patience);
        assert!(!file.exists());
        // One is still writing, and something has changed since.
        let worker = kept.clone();
        devices.worker = Some(thread::spawn(move || worker.publish().map(|()| Answer::default())));
        devices.kept.as_mut().unwrap().records = Records::default();
        devices.unsaved = true;
        devices.finish(patience);
        assert_eq!(sync::open(&fs::read(&file).unwrap(), "ferret 1").unwrap(), Some(Records::default()));
        // It does not wait forever.
        devices.worker = Some(thread::spawn(|| {
            thread::sleep(Duration::from_secs(60));
            Ok(Answer::default())
        }));
        let start = Instant::now();
        devices.finish(Duration::from_millis(50));
        assert!(start.elapsed() < Duration::from_secs(30));
        fs::remove_dir_all(&profile).unwrap();
    }

    #[test]
    fn devices_exchange_their_files() {
        let folder = std::env::temp_dir().join(format!("alp-devices-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let device = |name: &str, password: &str| {
            let mut records = Records::default();
            records.note(&BTreeMap::from([(name.to_owned(), json!(1))]), &mut Behind::new(), 100);
            let (password, device) = (password.to_owned(), name.to_owned());
            Kept { folder: folder.clone(), password, device, records, behind: Behind::new() }
        };
        let (one, two) = (device("one", "ferret 1"), device("two", "ferret 1"));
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
        // Unless something in them was too far in the future, and its time has come.
        let mut early = one.clone();
        early.records.note(&BTreeMap::new(), &mut Behind::new(), unix_time() + 48 * 60 * 60);
        early.publish().unwrap();
        let file = fs::File::options().write(true).open(folder.join("one.alp-sync")).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(60)).unwrap();
        drop(file);
        let mut answer = exchange(&two, false, &Stamps::new()).unwrap();
        assert!(answer.others == [early.records.clone()]);
        assert!(exchange(&two, false, &answer.stamps).unwrap().others.is_empty());
        for (.., due) in answer.stamps.values_mut() {
            assert!(due.is_some_and(|due| due > unix_time()));
            *due = Some(unix_time());
        }
        assert!(exchange(&two, false, &answer.stamps).unwrap().others == [early.records]);
        one.publish().unwrap();
        let stranger = exchange(&device("three", "ferret 2"), false, &Stamps::new()).unwrap();
        assert!(stranger.others.is_empty() && stranger.other_password);

        // One that is damaged does not keep the others away.
        let damaged = [sync::seal(&one.records, "ferret 1").unwrap(), b"x".to_vec()].concat();
        fs::write(folder.join("a.alp-sync"), damaged).unwrap();
        fs::create_dir(folder.join("b.alp-sync")).unwrap();
        assert_eq!(exchange(&two, false, &Stamps::new()).unwrap().others, [one.records]);

        fs::remove_dir_all(&folder).unwrap();
        assert!(exchange(&two, false, &Stamps::new()).is_err());
    }
}
