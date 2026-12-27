// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What websites keep, and the profiles of private windows.

use std::{
    fs::{self, File, TryLockError},
    io::{self, Write},
    path::Path,
    time::{Duration, SystemTime},
};

use webview2_com::{
    ClearBrowsingDataCompletedHandler, Microsoft::Web::WebView2::Win32::*, SetPermissionStateCompletedHandler,
};
use windows::core::{HSTRING, Interface, w};
use wry::{WebView, WebViewExtWindows};

use super::super::requests::ask;

/// Deletes the cookies, other data and cache of all websites. Unlike what wry does, this keeps the list of
/// downloads and the permissions of websites.
pub fn clear_site_data(tab: &WebView) -> wry::Result<()> {
    let kinds = COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_SITE | COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE;
    let handler = ClearBrowsingDataCompletedHandler::create(Box::new(|result| {
        if let Err(error) = result {
            eprintln!("alp: cannot delete the data of websites: {error}");
        }
        Ok(())
    }));
    let profile = unsafe { tab.webview().cast::<ICoreWebView2_13>()?.Profile() }?;
    Ok(unsafe { profile.cast::<ICoreWebView2Profile2>()?.ClearBrowsingData(kinds, &handler) }?)
}

/// Deletes the cookies and other data of the site of this page. `done` gets to know whether that has worked.
pub fn clear_data_of_site(
    tab: &WebView,
    url: &url::Url,
    done: impl FnOnce(Result<(), String>) + 'static,
) -> wry::Result<()> {
    let parameters = serde_json::json!({ "origin": url.origin().ascii_serialization(), "storageTypes": "all" });
    ask(&tab.webview(), w!("Storage.clearDataForOrigin"), parameters, |answer| {
        done(answer.map(|_| ()).map_err(|error| error.to_string()));
    });
    Ok(())
}

/// Makes the site of this page ask again for what the user has allowed or blocked.
pub fn forget_permissions(tab: &WebView, url: &url::Url) -> wry::Result<()> {
    const KINDS: [COREWEBVIEW2_PERMISSION_KIND; 11] = [
        COREWEBVIEW2_PERMISSION_KIND_AUTOPLAY,
        COREWEBVIEW2_PERMISSION_KIND_CAMERA,
        COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ,
        COREWEBVIEW2_PERMISSION_KIND_FILE_READ_WRITE,
        COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION,
        COREWEBVIEW2_PERMISSION_KIND_LOCAL_FONTS,
        COREWEBVIEW2_PERMISSION_KIND_MICROPHONE,
        COREWEBVIEW2_PERMISSION_KIND_MIDI_SYSTEM_EXCLUSIVE_MESSAGES,
        COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS,
        COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS,
        COREWEBVIEW2_PERMISSION_KIND_OTHER_SENSORS,
    ];
    let origin = HSTRING::from(url.origin().ascii_serialization());
    let profile = unsafe { tab.webview().cast::<ICoreWebView2_13>()?.Profile() }?.cast::<ICoreWebView2Profile4>()?;
    for kind in KINDS {
        let done = SetPermissionStateCompletedHandler::create(Box::new(|_| Ok(())));
        unsafe { profile.SetPermissionState(kind, &origin, COREWEBVIEW2_PERMISSION_STATE_DEFAULT, &done) }?;
    }
    Ok(())
}

/// Whether spaces can have their own logins. In older versions of WebView2, all pages would silently share theirs.
pub fn has_own_logins(shell: &WebView) -> bool {
    shell.environment().cast::<ICoreWebView2Environment10>().is_ok()
}

/// Deletes the data of the websites in a space with its own logins. `page` is the last one with them.
pub fn delete_logins(page: &WebView) -> wry::Result<()> {
    let profile = unsafe { page.webview().cast::<ICoreWebView2_13>()?.Profile() }?;
    Ok(unsafe { profile.cast::<ICoreWebView2Profile8>()?.Delete() }?)
}

/// How long a private window leaves the profile of a closed one alone. WebView2 needs a moment to forget its
/// data, and refuses to make tabs until then.
const PROFILE_REST: Duration = Duration::from_secs(30);

/// The WebView2 profile of a private window. WebView2 forgets its data after the last tab that uses it, so two
/// windows must not share one.
pub struct PrivateProfile {
    pub name: String,
    /// Locked while the window is open, and not empty. Its time tells when that was.
    lock: File,
}

impl PrivateProfile {
    /// Takes the first profile that no other window uses. WebView2 keeps an empty folder for each, so a new name
    /// every time would fill the disk.
    pub fn new(folder: &Path) -> io::Result<Self> {
        fs::create_dir_all(folder)?;
        let mut number = 0;
        loop {
            number += 1;
            let name = format!("private-{number}");
            let path = folder.join(format!("{name}.lock"));
            let used = fs::metadata(&path).and_then(|file| file.modified());
            if used.is_ok_and(|used| used.elapsed().is_ok_and(|time| time < PROFILE_REST)) {
                continue;
            }
            let mut lock = File::options().write(true).create(true).truncate(false).open(path)?;
            match lock.try_lock() {
                Ok(()) => {}
                Err(TryLockError::WouldBlock) => continue,
                Err(TryLockError::Error(error)) => return Err(error),
            }
            if lock.metadata()?.len() > 0 {
                // The window crashed, maybe just now.
                Self::release(&lock)?;
                continue;
            }
            lock.write_all(b"open")?;
            return Ok(Self { name, lock });
        }
    }

    fn release(lock: &File) -> io::Result<()> {
        lock.set_len(0)?;
        lock.set_modified(SystemTime::now())
    }
}

impl Drop for PrivateProfile {
    fn drop(&mut self) {
        if let Err(error) = Self::release(&self.lock) {
            eprintln!("alp: cannot save when the private window was closed: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::env;

    use super::*;

    #[test]
    fn private_windows_share_no_profile_and_let_it_rest() {
        let folder = env::temp_dir().join(format!("alp-private-{}", std::process::id()));
        let open = || PrivateProfile::new(&folder).unwrap();
        let rested = |name: &str| {
            let file = File::options().write(true).open(folder.join(format!("{name}.lock"))).unwrap();
            file.set_modified(SystemTime::now() - 2 * PROFILE_REST).unwrap();
        };
        let (first, second) = (open(), open());
        assert_eq!((&*first.name, &*second.name), ("private-1", "private-2"));
        // Still open, however long ago that was.
        rested("private-1");
        assert_eq!(open().name, "private-3");
        drop(first);
        assert_eq!(open().name, "private-4");
        rested("private-1");
        assert_eq!(open().name, "private-1");
        // What a crash leaves behind.
        fs::write(folder.join("private-1.lock"), "open").unwrap();
        rested("private-1");
        assert_eq!(open().name, "private-5");
        rested("private-1");
        assert_eq!(open().name, "private-1");
        drop(second);
        fs::remove_dir_all(folder).unwrap();
    }
}
