// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Browser extensions from the stores of Chrome and Edge. Only WebView2 can run them.

use std::{
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    env, fs,
    io,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command as Process, Stdio},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    App, Panel, UserEvent, platform,
    profile::{read_json, replace_file},
    session::SpaceId,
    unix_time,
};

/// How often to look for new versions, in seconds.
const CHECK_AFTER: u64 = 24 * 60 * 60;
/// How often to look whether the worker has finished.
const WORKER_CHECK: Duration = Duration::from_millis(500);
/// How long to wait after WebView2 has failed to change the extensions of a profile.
const RETRY_AFTER: Duration = Duration::from_secs(60);
const MAX_SIZE: &str = "200000000";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Store {
    Chrome,
    Edge,
}

/// An extension as the profile keeps it. Its files are in a folder with the name `id`.
#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    id: String,
    store: Store,
    /// Whether the user has seen what it can do, and wants it.
    accepted: bool,
    enabled: bool,
    /// The name that WebView2 has given it.
    running: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    extensions: Vec<Saved>,
    /// What WebView2 calls those that the user has removed. A space with its own logins may still have them.
    gone: BTreeSet<String>,
    /// When Alp looked for new versions last.
    checked: u64,
}

/// What an extension tells about itself.
#[derive(Debug, Default, PartialEq)]
struct Manifest {
    name: String,
    version: String,
    /// The permissions that matter to the user, and the patterns of the sites that all of it can reach.
    grants: BTreeSet<String>,
    /// The patterns of the sites that only its scripts inside the pages can reach.
    scripts: BTreeSet<String>,
    popup: Option<String>,
    options: Option<String>,
}

/// What the settings show after WebView2 has failed to change the extensions of a profile.
const NOT_APPLIED: &str =
    "WebView2 could not change the extensions, so some may still be as before. Alp tries again in a minute.";

/// Whether there are new files, by extension.
type Downloaded = Vec<(String, io::Result<bool>)>;

pub struct Extensions {
    /// Contains a folder for each extension. That of a new version has `.new` at its end.
    folder: PathBuf,
    kept: Kept,
    /// The profiles that have got the current extensions, and when to try again if that has failed.
    applied: HashMap<Option<SpaceId>, Option<Instant>>,
    /// Whether the user has changed them since the profile without own logins got them. It must not wait for a page
    /// here, as other windows use it.
    shared_is_old: bool,
    /// Those whose files have changed since the start.
    changed: HashSet<String>,
    /// The profiles that have loaded them again since.
    renewed: HashSet<(Option<SpaceId>, String)>,
    queue: VecDeque<(String, Store)>,
    worker: Option<JoinHandle<Downloaded>>,
    problem: Option<String>,
}

/// An extension in the settings.
#[derive(Serialize)]
struct Shown {
    id: String,
    name: String,
    version: String,
    asks: BTreeSet<String>,
    /// The version that the user can accept.
    offered: String,
    accepted: bool,
    enabled: bool,
    has_popup: bool,
    has_options: bool,
    /// What a new version wants to do in addition.
    wants: BTreeSet<String>,
}

#[derive(Serialize)]
struct ShownList<'a> {
    extensions: Vec<Shown>,
    downloading: bool,
    problem: &'a Option<String>,
}

/// The extension of a page in one of the stores.
pub fn in_store(address: &str) -> Option<(String, Store)> {
    let url = url::Url::parse(address.trim()).ok()?;
    let store = match url.host_str()? {
        "chromewebstore.google.com" => Store::Chrome,
        "chrome.google.com" if url.path().starts_with("/webstore/") => Store::Chrome,
        "microsoftedge.microsoft.com" if url.path().starts_with("/addons/") => Store::Edge,
        _ => return None,
    };
    let id = url.path_segments()?.find(|part| is_id(part))?;
    Some((id.to_owned(), store))
}

/// Whether this is the name of an extension in a store. It is also that of a folder, so nothing else may pass.
fn is_id(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|byte| (b'a'..=b'p').contains(&byte))
}

/// The archive in a file of a store, behind its signatures.
fn archive_in(file: &[u8]) -> Option<&[u8]> {
    let number = |at: usize| Some(u32::from_le_bytes(file.get(at..at + 4)?.try_into().ok()?) as usize);
    if !file.starts_with(b"Cr24") || number(4)? != 3 {
        return None;
    }
    file.get(12usize.checked_add(number(8)?)?..)
}

/// The newest version of an extension.
#[derive(Debug, PartialEq)]
struct Offer {
    address: String,
    version: String,
    /// The SHA-256 of the file in lowercase.
    hash: String,
}

/// Reads the answer of a store, which is XML.
fn read_offer(answer: &str) -> Option<Offer> {
    let (_, offer) = answer.split_once("<updatecheck ")?;
    let (offer, _) = offer.split_once('>')?;
    let value = |name: &str| {
        let (_, rest) = offer.split_once(&format!("{name}=\""))?;
        Some(rest.split_once('"')?.0.replace("&amp;", "&"))
    };
    let hash = value("hash_sha256")?.to_ascii_lowercase();
    let is_hash = hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit());
    is_hash.then_some(Offer { address: value("codebase")?, version: value("version")?, hash })
}

fn fetch(address: &str, protocols: &str) -> io::Result<Vec<u8>> {
    let output = platform::curl()
        .args(["--disable", "--silent", "--show-error", "--fail", "--location", "--max-time", "300"])
        .args(["--proto", protocols, "--max-filesize", MAX_SIZE, "--url", address])
        .output()?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    Err(io::Error::other(String::from_utf8_lossy(&output.stderr).trim().to_owned()))
}

/// Puts an extension into an empty folder, unless this is the version that the user has. Returns whether it did.
fn download(id: &str, store: Store, folder: &Path, current: Option<&str>) -> io::Result<bool> {
    let service = match store {
        Store::Chrome => "https://clients2.google.com/service/update2/crx",
        Store::Edge => "https://edge.microsoft.com/extensionwebstorebase/v1/crx",
    };
    let engine = wry::webview_version().unwrap_or_default();
    let question = format!(
        "{service}?response=updatecheck&acceptformat=crx3&prodversion={engine}&x=id%3D{id}%26v%3D0%26uc"
    );
    let answer = fetch(&question, "=https")?;
    let offer = read_offer(&String::from_utf8_lossy(&answer));
    let offer = offer.ok_or_else(|| io::Error::other("the store does not have it for this version of WebView2"))?;
    // Edge Add-ons fills versions up to four numbers.
    if current.map(|version| version.trim_end_matches(".0")) == Some(offer.version.trim_end_matches(".0")) {
        return Ok(false);
    }
    // Edge Add-ons has its files at an address without HTTPS. The answer from above proves that they are genuine.
    let file = fetch(&offer.address, "=https,http")?;
    if platform::sha256(&file)? != offer.hash {
        return Err(io::Error::other("the file is damaged"));
    }
    let archive = archive_in(&file).ok_or_else(|| io::Error::other("the store has sent no extension"))?;
    install(archive, folder).map(|()| true)
}

/// Puts the extension in an archive into a folder, which only appears once it is complete.
fn install(archive: &[u8], folder: &Path) -> io::Result<()> {
    let part = folder.with_extension("part");
    // Alp may have closed while it unpacked the last one.
    remove_folder(&part)?;
    fs::create_dir_all(&part)?;
    let installed = unpack(archive, &part)
        // WebView2 refuses folders with this one, which belongs to the store.
        .and_then(|()| remove_folder(&part.join("_metadata")))
        .and_then(|()| read_manifest(&part))
        .and_then(|_| remove_folder(folder))
        .and_then(|()| fs::rename(&part, folder));
    if installed.is_err() && let Err(error) = remove_folder(&part) {
        eprintln!("alp: cannot delete {}: {error}", part.display());
    }
    installed
}

/// Deletes a folder if it is there.
fn remove_folder(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Unpacks a zip archive with the `tar` of Windows, which refuses paths that lead out of the folder.
fn unpack(archive: &[u8], folder: &Path) -> io::Result<()> {
    let windows = env::var_os("SystemRoot").map_or_else(|| r"C:\Windows".into(), PathBuf::from);
    let file = folder.with_extension("zip");
    fs::write(&file, archive)?;
    let output = Process::new(windows.join(r"System32\tar.exe"))
        .arg("-xf")
        .arg(&file)
        .arg("-C")
        .arg(folder)
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    fs::remove_file(&file)?;
    let output = output?;
    if output.status.success() {
        return Ok(());
    }
    Err(io::Error::other(String::from_utf8_lossy(&output.stderr).trim().to_owned()))
}

fn read_value(path: &Path) -> io::Result<Value> {
    let text = fs::read_to_string(path)?;
    Ok(serde_json::from_str(text.trim_start_matches('\u{feff}'))?)
}

/// What a permission means, or `None` if nobody has to know.
fn meaning(permission: &str) -> Option<&str> {
    Some(match permission {
        "bookmarks" | "contentSettings" | "privacy" => "Change settings of the browser",
        "browsingData" => "Delete browsing data",
        "clipboardRead" => "Read what you copy",
        "cookies" => "Read and change cookies, which contain logins",
        "debugger" => "Control pages like a debugger",
        "downloads" => "See and manage downloads",
        "geolocation" => "See where you are",
        "history" | "tabs" | "topSites" | "webNavigation" => "See which pages you visit",
        "management" => "Manage other extensions",
        "nativeMessaging" => "Talk to other programs on this PC",
        "proxy" => "Send your traffic through other servers",
        "webRequest" | "webRequestBlocking" => "See what pages load",
        "activeTab" | "alarms" | "clipboardWrite" | "contextMenus" | "declarativeNetRequest"
        | "declarativeNetRequestWithHostAccess" | "declarativeNetRequestFeedback" | "favicon" | "fontSettings"
        | "gcm" | "identity" | "idle" | "notifications" | "offscreen" | "power" | "scripting" | "search"
        | "sidePanel" | "storage" | "unlimitedStorage" => return None,
        other => other,
    })
}

/// The parts of a pattern for websites: scheme, host and path.
fn parts(pattern: &str) -> Option<(&str, &str, &str)> {
    if pattern == "<all_urls>" {
        return Some(("*", "*", "/*"));
    }
    let (scheme, rest) = pattern.split_once("://")?;
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    Some((scheme, host, path))
}

/// Whether a permission or pattern allows everything that another one does.
fn covers(old: &str, new: &str) -> bool {
    if old == new || old == "<all_urls>" && parts(new).is_some() {
        return true;
    }
    let (Some((old_scheme, old_host, old_path)), Some((scheme, host, path))) = (parts(old), parts(new)) else {
        return false;
    };
    let has_scheme = old_scheme == scheme || old_scheme == "*" && matches!(scheme, "http" | "https");
    let has_host = old_host == host
        || old_host == "*"
        || old_host.strip_prefix("*.").is_some_and(|site| {
            let host = host.strip_prefix("*.").unwrap_or(host);
            host.strip_suffix(site).is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
        });
    // Only `<all_urls>` includes the files on the PC.
    has_scheme && has_host && new != "<all_urls>" && (old_path == "/*" || old_path == path)
}

/// Whether this is a pattern for all websites.
fn is_everywhere(grant: &str) -> bool {
    parts(grant).is_some_and(|(_, host, _)| matches!(host, "*" | ""))
}

/// Tells the user what these permissions and patterns mean.
fn describe<'a>(grants: impl Iterator<Item = &'a str> + Clone) -> BTreeSet<String> {
    let everywhere = grants.clone().any(is_everywhere);
    let describe = |grant: &str| match parts(grant) {
        Some(_) if everywhere => Some("Read and change everything on all websites".into()),
        Some((_, host, _)) => Some(format!("Read and change everything on {}", host.trim_start_matches("*."))),
        None => meaning(grant).map(str::to_owned),
    };
    grants.filter_map(describe).collect()
}

impl Manifest {
    /// What it can do, for the user.
    fn asks(&self) -> BTreeSet<String> {
        describe(self.grants.iter().chain(&self.scripts).map(String::as_str))
    }

    /// What it can do in addition to an older version, for the user.
    fn asks_beyond(&self, old: &Self) -> BTreeSet<String> {
        let is_new = |grant: &&str| !old.grants.iter().any(|old| covers(old, grant));
        // A site that only the scripts could reach may be new for the rest, but not the other way around.
        let is_new_script =
            |script: &&str| is_new(script) && !old.scripts.iter().any(|old| covers(old, script));
        let scripts = self.scripts.iter().map(String::as_str).filter(is_new_script);
        let new = self.grants.iter().map(String::as_str).filter(is_new).chain(scripts);
        let known = old.asks();
        // The words for it can be the same as before, and would tell nothing.
        let name = |grant: &str| describe([grant].into_iter()).is_subset(&known).then(|| format!("Use \"{grant}\""));
        let mut asks: BTreeSet<String> = describe(new.clone()).difference(&known).cloned().collect();
        asks.extend(new.filter_map(name));
        asks
    }
}

fn read_manifest(folder: &Path) -> io::Result<Manifest> {
    let manifest = read_value(&folder.join("manifest.json"))?;
    let text = |value: &Value| value.as_str().filter(|text| !text.is_empty()).map(str::to_owned);
    let texts = |value: &Value| -> Vec<String> {
        value.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
    };
    let mut name = text(&manifest["name"]).ok_or_else(|| io::Error::other("the extension has no name"))?;
    // Its name can be in a file for each language.
    if let Some(key) = name.strip_prefix("__MSG_").and_then(|name| name.strip_suffix("__")) {
        // It is also the name of a folder, and must not lead to another place.
        let is_language = |name: &&str| name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte));
        let language = manifest["default_locale"].as_str().filter(is_language);
        let messages = read_value(&folder.join("_locales").join(language.unwrap_or("en")).join("messages.json"));
        let messages = messages.unwrap_or_default();
        let found = messages.as_object().into_iter().flatten().find(|(name, _)| name.eq_ignore_ascii_case(key));
        name = found.and_then(|(_, message)| text(&message["message"])).unwrap_or_else(|| "Extension".into());
    }
    let mut permissions = texts(&manifest["permissions"]);
    permissions.extend(texts(&manifest["host_permissions"]));
    let scripts = manifest["content_scripts"].as_array().into_iter().flatten();
    let matters = |permission: &String| parts(permission).is_some() || meaning(permission).is_some();
    let action = if manifest["action"].is_object() { &manifest["action"] } else { &manifest["browser_action"] };
    Ok(Manifest {
        name,
        version: text(&manifest["version"]).unwrap_or_default(),
        grants: permissions.into_iter().filter(matters).collect(),
        scripts: scripts.flat_map(|script| texts(&script["matches"])).filter(matters).collect(),
        popup: text(&action["default_popup"]),
        options: text(&manifest["options_ui"]["page"]).or_else(|| text(&manifest["options_page"])),
    })
}

impl Extensions {
    /// `can_change` tells whether this is the window that can change them.
    pub fn open(profile: &Path, can_change: bool) -> Self {
        let folder = profile.join("extensions");
        let kept = read_json(&folder.join("list.json")).unwrap_or_else(|error| {
            eprintln!("alp: cannot read the list of extensions: {error}");
            None
        });
        let mut kept: Kept = kept.unwrap_or_default();
        // One that the user has not accepted is only here to be asked about.
        let has_files = |extension: &Saved| extension.accepted || folder.join(format!("{}.new", extension.id)).exists();
        kept.extensions.retain(|extension| is_id(&extension.id) && has_files(extension));
        for Saved { id, .. } in kept.extensions.iter().filter(|extension| extension.accepted) {
            let (files, old) = (folder.join(id), folder.join(format!("{id}.old")));
            // Alp may have ended while `replace_folder` ran.
            if can_change && !files.exists() && old.exists() && let Err(error) = fs::rename(&old, &files) {
                eprintln!("alp: cannot bring back {}: {error}", files.display());
            }
        }
        Self {
            folder,
            kept,
            applied: HashMap::new(),
            shared_is_old: false,
            changed: HashSet::new(),
            renewed: HashSet::new(),
            queue: VecDeque::new(),
            worker: None,
            problem: None,
        }
    }

    fn files(&self, id: &str) -> PathBuf {
        self.folder.join(id)
    }

    fn new_files(&self, id: &str) -> PathBuf {
        self.folder.join(format!("{id}.new"))
    }

    fn save(&self) {
        let list = serde_json::to_vec_pretty(&self.kept).expect("extensions are serializable");
        let saved = fs::create_dir_all(&self.folder).and_then(|()| replace_file(&self.folder.join("list.json"), &list));
        if let Err(error) = saved {
            eprintln!("alp: cannot save the list of extensions: {error}");
        }
    }

    /// Uses the files of a new version from now on.
    fn take_new(&mut self, id: &str) -> io::Result<()> {
        replace_folder(&self.new_files(id), &self.files(id), &self.folder.join(format!("{id}.old")))?;
        self.changed.insert(id.to_owned());
        self.renewed.retain(|(_, other)| other != id);
        self.applied.clear();
        Ok(())
    }

    /// Has all profiles get the extensions again after the user has changed them.
    fn apply_again(&mut self) {
        self.applied.clear();
        self.shared_is_old = true;
    }

    /// Whether it is time for a profile to get the extensions.
    fn is_due(&self, profile: Option<SpaceId>) -> bool {
        self.applied.get(&profile).is_none_or(|retry| retry.is_some_and(|due| due <= Instant::now()))
    }

    fn shown(&self) -> Vec<Shown> {
        let show = |saved: &Saved| {
            let new = read_manifest(&self.new_files(&saved.id)).ok();
            let current = read_manifest(&self.files(&saved.id)).ok();
            let wants = match (&current, &new) {
                (Some(current), Some(new)) => new.asks_beyond(current),
                _ => BTreeSet::new(),
            };
            let offered = new.as_ref().map(|new| new.version.clone()).unwrap_or_default();
            let manifest = current.or(new)?;
            let asks = manifest.asks();
            let Manifest { name, version, popup, options, .. } = manifest;
            Some(Shown {
                id: saved.id.clone(),
                name,
                version,
                asks,
                offered,
                accepted: saved.accepted,
                enabled: saved.enabled,
                has_popup: popup.is_some() && saved.running.is_some() && saved.enabled,
                has_options: options.is_some() && saved.running.is_some() && saved.enabled,
                wants,
            })
        };
        self.kept.extensions.iter().filter_map(show).collect()
    }
}

impl App {
    /// Whether this window can change the extensions. All others use them as they are.
    fn has_extensions(&self) -> bool {
        !self.private && self.session.is_some()
    }

    pub fn show_extensions(&self) -> wry::Result<()> {
        if !self.has_extensions() {
            return Ok(());
        }
        let list = ShownList {
            extensions: self.extensions.shown(),
            downloading: self.extensions.worker.is_some() || !self.extensions.queue.is_empty(),
            problem: &self.extensions.problem,
        };
        self.call_shell("showExtensions", &list)
    }

    /// Downloads an extension, so that the user can see what it does before it runs.
    pub fn add_extension(&mut self, address: &str) -> wry::Result<()> {
        if !self.has_extensions() {
            return self.notify("Extensions are not available in this window");
        }
        let Some((id, store)) = in_store(address) else {
            return self.notify("This is not an extension in the Chrome Web Store or in Edge Add-ons");
        };
        self.extensions.problem = None;
        self.extensions.queue.push_back((id, store));
        self.show_extensions()
    }

    /// The user agrees to what this version of an extension can do.
    pub fn accept_extension(&mut self, id: &str, version: &str) -> wry::Result<()> {
        let extensions = &mut self.extensions;
        let Some(index) = extensions.kept.extensions.iter().position(|saved| saved.id == id) else { return Ok(()) };
        if read_manifest(&extensions.new_files(id)).is_ok_and(|new| new.version != version) {
            // Alp has downloaded another one since, which may want more.
            return self.show_extensions();
        }
        if let Err(error) = extensions.take_new(id) {
            eprintln!("alp: cannot add an extension: {error}");
            return self.notify("Could not add the extension");
        }
        let saved = &mut extensions.kept.extensions[index];
        (saved.accepted, saved.enabled) = (true, true);
        extensions.apply_again();
        extensions.save();
        self.show_extensions()
    }

    pub fn enable_extension(&mut self, id: &str, enabled: bool) -> wry::Result<()> {
        let extensions = &mut self.extensions;
        if let Some(saved) = extensions.kept.extensions.iter_mut().find(|saved| saved.id == id) {
            saved.enabled = enabled;
            extensions.apply_again();
            extensions.save();
        }
        self.show_extensions()
    }

    pub fn remove_extension(&mut self, id: &str) -> wry::Result<()> {
        let extensions = &mut self.extensions;
        if let Some(index) = extensions.kept.extensions.iter().position(|saved| saved.id == id) {
            let saved = extensions.kept.extensions.remove(index);
            extensions.kept.gone.extend(saved.running);
            extensions.apply_again();
            extensions.save();
            for files in [extensions.files(id), extensions.new_files(id)] {
                if files.exists() && let Err(error) = fs::remove_dir_all(files) {
                    eprintln!("alp: cannot delete the files of an extension: {error}");
                }
            }
        }
        self.show_extensions()
    }

    /// Opens the window of an extension in a tab, or its options.
    pub fn open_extension(&mut self, id: &str, options: bool) -> wry::Result<()> {
        let Some(saved) = self.extensions.kept.extensions.iter().find(|saved| saved.id == id && saved.enabled) else {
            return Ok(());
        };
        let page = read_manifest(&self.extensions.files(id)).ok();
        let page = page.and_then(|manifest| if options { manifest.options } else { manifest.popup });
        let (Some(running), Some(page)) = (&saved.running, page) else { return Ok(()) };
        let address = format!("chrome-extension://{running}/{}", page.trim_start_matches('/'));
        self.hide_panel()?;
        self.open_tab(Some(&address))
    }

    /// The extensions with a window, by name, for the command bar.
    pub fn extension_windows(&self) -> Vec<(String, String)> {
        if !self.has_extensions() {
            return Vec::new();
        }
        self.extensions.shown().into_iter().filter(|shown| shown.has_popup).map(|shown| (shown.name, shown.id)).collect()
    }

    /// Hears that WebView2 has loaded an extension into a profile, or why it has not.
    pub fn extension_loaded(
        &mut self,
        profile: Option<SpaceId>,
        id: &str,
        result: Result<String, String>,
    ) -> wry::Result<()> {
        let extensions = &mut self.extensions;
        let saved = extensions.kept.extensions.iter_mut().find(|saved| saved.id == id && saved.accepted);
        match (result, saved) {
            (Ok(running), Some(saved)) => {
                // The same folder always gets the same name.
                extensions.kept.gone.remove(&running);
                saved.running = Some(running);
                if !saved.enabled {
                    // The user has turned it off while it was loading, which has turned it on.
                    extensions.applied.remove(&profile);
                    extensions.shared_is_old |= profile.is_none();
                }
                extensions.renewed.insert((profile, id.to_owned()));
                extensions.save();
            }
            (Ok(running), None) => {
                // The user has removed it in the meantime.
                extensions.kept.gone.insert(running);
                extensions.applied.remove(&profile);
                extensions.shared_is_old |= profile.is_none();
                extensions.save();
            }
            (Err(_), None) => return Ok(()),
            (Err(error), Some(saved)) => {
                eprintln!("alp: cannot load an extension: {error}");
                saved.enabled = false;
                extensions.problem = Some(format!("WebView2 cannot run this extension: {error}"));
                // The profiles may still have an older version, or have it already.
                extensions.apply_again();
                extensions.save();
            }
        }
        self.show_extensions()
    }

    /// Hears whether WebView2 has made all other changes to the extensions of a profile.
    pub fn extensions_applied(&mut self, profile: Option<SpaceId>, result: Result<(), String>) -> wry::Result<()> {
        let extensions = &mut self.extensions;
        match result {
            Ok(()) if extensions.problem.as_deref() == Some(NOT_APPLIED) => {
                // It may have failed for another profile.
                if extensions.applied.values().all(Option::is_none) {
                    extensions.problem = None;
                }
            }
            Ok(()) => return Ok(()),
            Err(error) => {
                eprintln!("alp: cannot change the extensions of a profile: {error}");
                extensions.applied.insert(profile, Some(Instant::now() + RETRY_AFTER));
                extensions.shared_is_old |= profile.is_none();
                extensions.problem = Some(NOT_APPLIED.into());
            }
        }
        self.show_extensions()
    }

    /// Finishes downloads, looks for new versions, and gives new profiles their extensions. Returns when to call
    /// this again, unless there is nothing to wait for.
    pub fn update_extensions(&mut self) -> wry::Result<Option<Instant>> {
        if !self.has_extensions() {
            return Ok(None);
        }
        if let Some(worker) = self.extensions.worker.take_if(|worker| worker.is_finished()) {
            self.finish_downloads(worker.join().unwrap_or_default())?;
        }
        let now = unix_time();
        let extensions = &mut self.extensions;
        let used = || extensions.kept.extensions.iter().filter(|saved| saved.accepted && saved.enabled);
        if used().next().is_some() && now.saturating_sub(extensions.kept.checked) > CHECK_AFTER {
            extensions.queue.extend(used().map(|saved| (saved.id.clone(), saved.store)));
            extensions.kept.checked = now;
            extensions.save();
        }
        if extensions.worker.is_none() && !extensions.queue.is_empty() {
            let queue: Vec<_> = std::mem::take(&mut extensions.queue)
                .into_iter()
                .map(|(id, store)| {
                    let current = read_manifest(&extensions.files(&id)).ok().map(|manifest| manifest.version);
                    let files = extensions.new_files(&id);
                    (id, store, files, current)
                })
                .collect();
            // An extension that is not accepted yet has to be in the list for its answer.
            for (id, store, ..) in &queue {
                if !extensions.kept.extensions.iter().any(|saved| saved.id == *id) {
                    let saved = Saved { id: id.clone(), store: *store, accepted: false, enabled: false, running: None };
                    extensions.kept.extensions.push(saved);
                }
            }
            extensions.worker = Some(thread::spawn(move || {
                let mut done = Vec::new();
                for (id, store, files, current) in queue {
                    let result = download(&id, store, &files, current.as_deref());
                    done.push((id, result));
                }
                done
            }));
        }
        let start = Instant::now();
        self.apply_extensions()?;
        // What was due before belongs to a profile without a page, which has to wait for one.
        let retries = self.extensions.applied.values().flatten().copied().filter(|due| *due > start);
        let check = self.extensions.worker.is_some().then(|| start + WORKER_CHECK);
        Ok(retries.chain(check).min())
    }

    fn finish_downloads(&mut self, downloaded: Downloaded) -> wry::Result<()> {
        let mut added = false;
        for (id, result) in downloaded {
            let extensions = &mut self.extensions;
            let Some(index) = extensions.kept.extensions.iter().position(|saved| saved.id == id) else { continue };
            let accepted = extensions.kept.extensions[index].accepted;
            match result {
                Ok(true) => {}
                Ok(false) => continue,
                Err(error) => {
                    eprintln!("alp: cannot download an extension: {error}");
                    // A failed look for a new version is no news.
                    if !accepted {
                        extensions.problem = Some(format!("Alp cannot download this extension: {error}"));
                        extensions.kept.extensions.remove(index);
                    }
                    continue;
                }
            }
            if !accepted {
                added = true;
                continue;
            }
            let (Ok(old), Ok(new)) = (read_manifest(&extensions.files(&id)), read_manifest(&extensions.new_files(&id)))
            else {
                continue;
            };
            let done = if old.version == new.version {
                fs::remove_dir_all(extensions.new_files(&id))
            } else if new.asks_beyond(&old).is_empty() {
                extensions.take_new(&id)
            } else {
                // The settings ask the user.
                Ok(())
            };
            if let Err(error) = done {
                eprintln!("alp: cannot update an extension: {error}");
            }
        }
        self.extensions.save();
        // Only there, the user can accept it.
        if added && self.panel != Some(Panel::Settings) {
            return self.show_panel(Panel::Settings);
        }
        self.show_extensions()
    }

    fn apply_extensions(&mut self) -> wry::Result<()> {
        let kept = &self.extensions.kept;
        // Without any, nothing has to change.
        if kept.gone.is_empty() && !kept.extensions.iter().any(|saved| saved.accepted) {
            return Ok(());
        }
        let has_shared = self.tabs.iter().any(|tab| tab.page.is_some() && tab.logins.is_none())
            || self.clearing.iter().any(|(_, space, _)| space.is_none());
        if self.extensions.shared_is_old
            && !has_shared
            && self.extensions.is_due(None)
            && let Err(error) = self.open_hidden_page(None)
        {
            return self.extensions_applied(None, Err(error.to_string()));
        }
        let open = self.tabs.iter().filter_map(|tab| Some((tab.logins, tab.page.as_ref()?)));
        let hidden = self.clearing.iter().filter(|(_, space, _)| space.is_none()).map(|(.., page)| (None, page));
        for (profile, page) in open.chain(hidden) {
            if !self.extensions.is_due(profile) {
                continue;
            }
            let wanted = |saved: &Saved| platform::Wanted {
                id: saved.id.clone(),
                folder: self.extensions.files(&saved.id),
                running: saved.running.clone(),
                enabled: saved.enabled,
                is_new: self.extensions.changed.contains(&saved.id)
                    && !self.extensions.renewed.contains(&(profile, saved.id.clone())),
            };
            let kept = &self.extensions.kept;
            let wanted: Vec<_> = kept.extensions.iter().filter(|saved| saved.accepted).map(wanted).collect();
            let (events, changes) = (self.factory.proxy.clone(), self.factory.proxy.clone());
            let gone = kept.gone.iter().cloned().collect();
            // If it fails, the answer sets when to try again.
            self.extensions.applied.insert(profile, None);
            self.extensions.shared_is_old &= profile.is_some();
            let loaded = move |id, result| {
                let _ = events.send_event(UserEvent::ExtensionLoaded(profile, id, result));
            };
            platform::apply_extensions(&page.webview, wanted, gone, loaded, move |result| {
                let _ = changes.send_event(UserEvent::ExtensionsApplied(profile, result));
            });
        }
        Ok(())
    }
}

/// Puts a new folder in the place of another one, which stays if that fails.
fn replace_folder(new: &Path, folder: &Path, old: &Path) -> io::Result<()> {
    if old.exists() {
        fs::remove_dir_all(old)?;
    }
    let had_one = folder.exists();
    if had_one {
        fs::rename(folder, old)?;
    }
    if let Err(error) = fs::rename(new, folder) {
        if had_one {
            fs::rename(old, folder)?;
        }
        return Err(error);
    }
    if had_one && let Err(error) = fs::remove_dir_all(old) {
        eprintln!("alp: cannot delete {}: {error}", old.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "eimadpbcbfnmbkopoojfekhnkhdbieeh";

    #[test]
    fn keeps_the_old_version_if_the_new_one_does_not_arrive() {
        let folder = std::env::temp_dir().join(format!("alp-replaced-{}", std::process::id()));
        let [new, used, old] = ["a.new", "a", "a.old"].map(|name| folder.join(name));
        let version = || fs::read_to_string(used.join("version")).unwrap();
        for number in ["1", "2"] {
            fs::create_dir_all(&new).unwrap();
            fs::write(new.join("version"), number).unwrap();
            replace_folder(&new, &used, &old).unwrap();
            assert_eq!((version().as_str(), new.exists(), old.exists()), (number, false, false));
        }
        assert!(replace_folder(&new, &used, &old).is_err());
        assert_eq!(version(), "2");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn brings_back_an_extension_after_an_interrupted_update() {
        let profile = env::temp_dir().join(format!("alp-interrupted-{}", std::process::id()));
        let folder = profile.join("extensions");
        let old = folder.join(format!("{ID}.old"));
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("manifest.json"), r#"{ "name": "Ferret", "version": "1" }"#).unwrap();
        let saved = Saved { id: ID.into(), store: Store::Chrome, accepted: true, enabled: true, running: None };
        let kept = Kept { extensions: vec![saved], ..Kept::default() };
        fs::write(folder.join("list.json"), serde_json::to_vec(&kept).unwrap()).unwrap();
        // It may be the main window that replaces the files right now.
        Extensions::open(&profile, false);
        assert!(old.exists());
        let extensions = Extensions::open(&profile, true);
        assert_eq!(read_manifest(&extensions.files(ID)).unwrap().version, "1");
        fs::remove_dir_all(profile).unwrap();
    }

    #[test]
    fn finds_extensions_in_the_stores() {
        let chrome = format!("https://chromewebstore.google.com/detail/dark-reader/{ID}?hl=en");
        assert_eq!(in_store(&chrome), Some((ID.into(), Store::Chrome)));
        let edge = format!("https://microsoftedge.microsoft.com/addons/detail/dark-reader/{ID}");
        assert_eq!(in_store(&edge), Some((ID.into(), Store::Edge)));
        for other in [
            format!("https://chromewebstore.google.com.evil.test/detail/x/{ID}"),
            "https://chromewebstore.google.com/detail/dark-reader/..".into(),
            format!("https://microsoftedge.microsoft.com/other/{ID}"),
            ID.into(),
        ] {
            assert_eq!(in_store(&other), None, "{other}");
        }
    }

    #[test]
    fn reads_the_answers_of_the_stores() {
        let hash = "B2EF02B4C8A64AED44A6A2667713DD7C482602B04F74092A23A273CBA3CE1D3D";
        let answer = format!(
            r#"<app status="ok"><updatecheck codebase="http://files.test/a?b=1&amp;c=2" version="1.2" hash_sha256="{hash}" /></app>"#
        );
        let offer = read_offer(&answer).unwrap();
        assert_eq!((&*offer.address, &*offer.version), ("http://files.test/a?b=1&c=2", "1.2"));
        assert_eq!(offer.hash, hash.to_lowercase());
        // Without a hash, nothing proves that the file is genuine.
        assert_eq!(read_offer(&answer.replace("hash_sha256", "hash")), None);
        assert_eq!(read_offer(&answer.replace(hash, "00")), None);
        assert_eq!(read_offer(r#"<updatecheck status="noupdate"/>"#), None);
    }

    #[test]
    fn knows_the_sum_of_a_file() {
        let sum = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(platform::sha256(b"abc").unwrap(), sum);
    }

    #[test]
    fn finds_the_archive_behind_the_signatures() {
        let mut file = b"Cr24\x03\0\0\0\x02\0\0\0..PK".to_vec();
        assert_eq!(archive_in(&file), Some(&b"PK"[..]));
        file[8] = 200;
        assert_eq!(archive_in(&file), None);
        assert_eq!(archive_in(b"<html>"), None);
        assert_eq!(archive_in(b"Cr24\x03\0"), None);
    }

    #[test]
    fn tells_what_an_extension_can_do() {
        let folder = env::temp_dir().join(format!("alp-extension-{}", std::process::id()));
        fs::create_dir_all(folder.join("_locales/en")).unwrap();
        let manifest = serde_json::json!({
            "name": "__MSG_appName__", "version": "1.2", "default_locale": "en",
            "permissions": ["storage", "cookies", "newThing", "https://*.news.test/*"],
            "content_scripts": [{ "matches": ["https://mail.test/a/*"] }],
            "action": { "default_popup": "popup.html" }, "options_ui": { "page": "/options.html" },
        });
        fs::write(folder.join("manifest.json"), format!("\u{feff}{manifest}")).unwrap();
        fs::write(folder.join("_locales/en/messages.json"), r#"{ "APPNAME": { "message": "Ferret" } }"#).unwrap();
        let found = read_manifest(&folder).unwrap();
        assert_eq!((&*found.name, &*found.version), ("Ferret", "1.2"));
        assert_eq!((found.popup.as_deref(), found.options.as_deref()), (Some("popup.html"), Some("/options.html")));
        assert_eq!(Vec::from_iter(found.asks()), [
            "Read and change cookies, which contain logins",
            "Read and change everything on mail.test",
            "Read and change everything on news.test",
            "newThing",
        ]);

        fs::write(folder.join("manifest.json"), r#"{ "name": "All", "host_permissions": ["*://*/*"] }"#).unwrap();
        let asks = read_manifest(&folder).unwrap().asks();
        assert_eq!(Vec::from_iter(asks), ["Read and change everything on all websites"]);

        // This would be a folder next to the one of the extension.
        fs::create_dir_all(folder.join("other")).unwrap();
        fs::write(folder.join("other/messages.json"), r#"{ "a": { "message": "Secret" } }"#).unwrap();
        let there = folder.join("other");
        for language in ["../other", "..\\other", "C:other", there.to_str().unwrap()] {
            let manifest = serde_json::json!({ "name": "__MSG_a__", "default_locale": language });
            fs::write(folder.join("manifest.json"), manifest.to_string()).unwrap();
            assert_eq!(read_manifest(&folder).unwrap().name, "Extension", "{language}");
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn asks_again_when_an_extension_can_do_more() {
        let with = |grants: &[&str]| Manifest {
            grants: grants.iter().map(|grant| (*grant).to_owned()).collect(),
            ..Manifest::default()
        };
        let beyond = |old: &[&str], new: &[&str]| Vec::from_iter(with(new).asks_beyond(&with(old)));
        for (old, new) in [
            ("*://*.a.test/*", "https://a.test/*"),
            ("*://*.a.test/*", "https://*.b.a.test/x/*"),
            ("https://*/*", "https://a.test/*"),
            ("<all_urls>", "*://*/*"),
            ("<all_urls>", "file:///*"),
        ] {
            assert!(beyond(&[old], &[new]).is_empty(), "{old} {new}");
        }
        for (old, new) in [
            ("https://a.test/*", "https://*.a.test/*"),
            ("https://a.test/*", "*://a.test/*"),
            ("https://a.test/x/*", "https://a.test/*"),
            ("*://*/*", "<all_urls>"),
            ("bookmarks", "privacy"),
        ] {
            assert_eq!(beyond(&[old], &[new]), [format!("Use \"{new}\"")], "{old} {new}");
        }
        let new = ["https://a.test/*", "https://not-a.test/*", "cookies"];
        assert_eq!(beyond(&["*://*.a.test/*"], &new), [
            "Read and change cookies, which contain logins",
            "Read and change everything on not-a.test",
        ]);
        assert_eq!(beyond(&["https://a.test/*"], &["*://*/*"]), ["Read and change everything on all websites"]);

        // Outside of the pages, an extension can do more with a site than its scripts there.
        let site = "https://a.test/*";
        let in_pages = Manifest { scripts: BTreeSet::from([site.to_owned()]), ..Manifest::default() };
        assert_eq!(Vec::from_iter(with(&[site]).asks_beyond(&in_pages)), [format!("Use \"{site}\"")]);
        assert!(in_pages.asks_beyond(&in_pages).is_empty());
        assert!(in_pages.asks_beyond(&with(&["*://*/*"])).is_empty());
    }

    #[test]
    fn keeps_no_half_unpacked_extension() {
        let folder = env::temp_dir().join(format!("alp-unpacked-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let [new, part] = ["a.new", "a.part"].map(|name| folder.join(name));
        fs::create_dir_all(&new).unwrap();
        fs::write(new.join("manifest.json"), r#"{ "name": "Before" }"#).unwrap();
        // One that Alp had no time to finish.
        fs::create_dir_all(&part).unwrap();
        assert!(install(b"PK\x03\x04 and no more", &new).is_err());
        assert_eq!((read_manifest(&new).unwrap().name.as_str(), part.exists()), ("Before", false));
        fs::remove_dir_all(folder).unwrap();
    }
}
