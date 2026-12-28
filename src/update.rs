// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Installing a new version, once the user has asked for it. `version.rs` finds out whether there is one.

use std::{
    fs, io, mem,
    path::{Path, PathBuf},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde_json::Value;

use crate::{App, UserEvent, platform, version};

/// Tells about the files of the latest version.
const LATEST: &str = "https://api.github.com/repos/PierrunoYT/alp-browser/releases/latest";
/// Where all of them are.
const FILES: &str = "https://github.com/PierrunoYT/alp-browser/releases/download/";
/// The one for this system.
const PACKAGE: &str =
    if cfg!(windows) { "Alp-Setup.exe" } else if cfg!(target_os = "macos") { "Alp.dmg" } else { "alp.deb" };
const MAX_SIZE: &str = "200000000";
/// How often to look whether the worker has finished.
const WORKER_CHECK: Duration = Duration::from_millis(300);

enum State {
    Idle,
    /// The worker downloads the package, and does what is possible while Alp runs.
    Working(JoinHandle<io::Result<PathBuf>>),
    /// Alp only has to close and start again.
    Ready(PathBuf),
}

pub struct Updater {
    folder: PathBuf,
    state: State,
}

impl Updater {
    pub fn new(profile: &Path) -> Self {
        Self { folder: profile.join("update"), state: State::Idle }
    }

    /// Whether the user has to wait. Once the update is ready, they can try again to close Alp for it.
    pub fn is_working(&self) -> bool {
        matches!(self.state, State::Working(_))
    }

    /// Deletes the package of the last update, and what one has left that was interrupted.
    pub fn delete_left(&self) {
        #[cfg(target_os = "macos")]
        platform::delete_left_update();
        if let Err(error) = fs::remove_dir_all(&self.folder)
            && error.kind() != io::ErrorKind::NotFound
        {
            // The installer on Windows may still be closing. The next start tries again.
            eprintln!("alp: cannot delete {}: {error}", self.folder.display());
        }
    }

    /// The package to go on with after Alp has closed, if there is one.
    pub fn take_ready(&mut self) -> Option<PathBuf> {
        match mem::replace(&mut self.state, State::Idle) {
            State::Ready(package) => Some(package),
            _ => None,
        }
    }
}

/// A file on GitHub.
#[derive(Debug, PartialEq)]
struct Package {
    address: String,
    /// The SHA-256 of the file in lowercase.
    hash: String,
}

/// Finds the package in the answer of GitHub, if its version is newer than this one.
fn find_package(answer: &[u8], name: &str) -> Option<Package> {
    let answer: Value = serde_json::from_slice(answer).ok()?;
    let number = answer["tag_name"].as_str()?.strip_prefix('v')?;
    if !version::is_newer(number) {
        return None;
    }
    let file = answer["assets"].as_array()?.iter().find(|file| file["name"] == name)?;
    let address = file["browser_download_url"].as_str().filter(|address| address.starts_with(FILES))?;
    let hash = file["digest"].as_str()?.strip_prefix("sha256:")?.to_ascii_lowercase();
    let is_hash = hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit());
    is_hash.then(|| Package { address: address.to_owned(), hash })
}

/// Asks `curl` for an address, without the settings of the user, which could add something to the request.
fn fetch(address: &str, options: &[&str], file: Option<&Path>) -> io::Result<Vec<u8>> {
    let mut curl = platform::curl();
    curl.args(["--disable", "--silent", "--show-error", "--fail", "--location", "--globoff", "--proto", "=https"]);
    curl.args(["--max-filesize", MAX_SIZE]).args(options);
    if let Some(file) = file {
        curl.arg("--output").arg(file);
    }
    let output = curl.args(["--url", address]).output()?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    Err(io::Error::other(String::from_utf8_lossy(&output.stderr).trim().to_owned()))
}

/// Downloads the package for this system into an empty folder.
fn download(folder: &Path) -> io::Result<PathBuf> {
    let answer = fetch(LATEST, &["--max-time", "30", "--header", "Accept: application/vnd.github+json"], None)?;
    let package = find_package(&answer, PACKAGE);
    let package = package.ok_or_else(|| io::Error::other("GitHub has no newer version for this system"))?;
    if folder.exists() {
        fs::remove_dir_all(folder)?;
    }
    fs::create_dir_all(folder)?;
    let file = folder.join(PACKAGE);
    fetch(&package.address, &["--max-time", "900"], Some(&file))?;
    if platform::sha256_of_file(&file)? != package.hash {
        fs::remove_file(&file)?;
        return Err(io::Error::other("the download is damaged"));
    }
    Ok(file)
}

impl App {
    /// The number of a newer version, for the window that can install it. Others would lose their tabs.
    pub fn offered_version(&self) -> Option<&str> {
        let looks = self.checks_version() || self.latest.was_asked();
        self.latest.newer().filter(|_| looks && self.session.is_some() && !self.small)
    }

    /// Installs the latest version, or shows its page if that is not possible here. Returns `false` to close Alp.
    pub fn install_new_version(&mut self) -> wry::Result<bool> {
        match self.updater.state {
            State::Working(_) => {}
            // The last try has stopped at something that could not be saved.
            State::Ready(_) => return self.close_for_update(),
            State::Idle if !platform::can_update() => self.open_tab(Some(version::DOWNLOAD_PAGE))?,
            State::Idle => {
                let folder = self.updater.folder.clone();
                self.updater.state = State::Working(thread::spawn(move || {
                    let package = download(&folder)?;
                    platform::prepare_update(&package)?;
                    Ok(package)
                }));
                self.render()?;
            }
        }
        Ok(true)
    }

    /// Closes Alp for the new version, which opens the saved tabs. Returns `false` to close it right away.
    pub fn close_for_update(&mut self) -> wry::Result<bool> {
        if self.save_session(false) {
            return Ok(self.waits_for_note());
        }
        self.render()?;
        self.notify("Alp stays open, as it could not save your tabs. Try the update again.")?;
        Ok(true)
    }

    /// Closes Alp once the worker is done. Returns when to call this again.
    pub fn update_installation(&mut self) -> wry::Result<Option<Instant>> {
        let is_finished = match &self.updater.state {
            State::Working(worker) => worker.is_finished(),
            _ => return Ok(None),
        };
        if !is_finished {
            return Ok(Some(Instant::now() + WORKER_CHECK));
        }
        let State::Working(worker) = mem::replace(&mut self.updater.state, State::Idle) else { return Ok(None) };
        match worker.join().unwrap_or_else(|_| Err(io::Error::other("the worker has crashed"))) {
            Ok(package) => {
                self.updater.state = State::Ready(package);
                let _ = self.factory.proxy.send_event(UserEvent::UpdateReady);
            }
            Err(error) => {
                eprintln!("alp: cannot install the new version: {error}");
                self.open_tab(Some(version::DOWNLOAD_PAGE))?;
                self.render()?;
                self.notify("Could not install the new version. You can download it here.")?;
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn answer(tag: &str, address: &str, digest: Value) -> Vec<u8> {
        let other = json!({ "name": "other.zip", "browser_download_url": "https://b.test/", "digest": null });
        let file = json!({ "name": "Alp.dmg", "browser_download_url": address, "digest": digest });
        json!({ "tag_name": tag, "assets": [other, file] }).to_string().into_bytes()
    }

    #[test]
    fn finds_only_genuine_packages_of_newer_versions() {
        let (address, hash) = (format!("{FILES}v999.0.0/Alp.dmg"), "0a".repeat(32));
        let digest = json!(format!("sha256:{}", hash.to_uppercase()));
        let found = |tag: &str, address: &str, digest: &Value| {
            find_package(&answer(tag, address, digest.clone()), "Alp.dmg")
        };
        assert_eq!(found("v999.0.0", &address, &digest), Some(Package { address: address.clone(), hash }));
        for tag in ["v0.0.1", &format!("v{}", version::CURRENT), "999.0.0", "vnext"] {
            assert_eq!(found(tag, &address, &digest), None, "{tag}");
        }
        for other in ["http://github.com/PierrunoYT/alp-browser/releases/download/a", "https://evil.test/Alp.dmg"] {
            assert_eq!(found("v999.0.0", other, &digest), None, "{other}");
        }
        for other in [Value::Null, json!("md5:0a"), json!("sha256:0a"), json!(format!("sha256:{}", "x".repeat(64)))] {
            assert_eq!(found("v999.0.0", &address, &other), None, "{other}");
        }
        assert_eq!(find_package(&answer("v999.0.0", &address, digest), "alp.deb"), None);
        assert_eq!(find_package(b"<html>", "Alp.dmg"), None);
    }

    #[test]
    fn reads_the_hash_of_a_file() {
        let file = std::env::temp_dir().join(format!("alp-hash-{}", std::process::id()));
        fs::write(&file, "abc").unwrap();
        let hash = platform::sha256_of_file(&file).unwrap();
        fs::remove_file(&file).unwrap();
        assert_eq!(hash, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
