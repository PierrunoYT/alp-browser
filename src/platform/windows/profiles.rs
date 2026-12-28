// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What websites keep, and the profiles of private windows.

use std::{
    fs::{self, File, TryLockError},
    io::{self, Write},
    path::Path,
    rc::Rc,
    time::{Duration, SystemTime},
};

use webview2_com::{
    ClearBrowsingDataCompletedHandler, GetNonDefaultPermissionSettingsCompletedHandler,
    Microsoft::Web::WebView2::Win32::*, SetPermissionStateCompletedHandler, take_pwstr,
};
use windows::core::{HSTRING, Interface, PWSTR, w};
use wry::{WebView, WebViewExtWindows};

use super::super::{extensions::Changes, requests::ask};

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

/// Makes the site of this page ask again for all that the user has allowed or blocked. `done` gets to know whether
/// that has worked.
pub fn forget_permissions(tab: &WebView, url: &url::Url, done: impl Fn(Result<(), String>) + 'static) {
    let changes = Changes::new(done);
    let (next, origin) = (changes.clone(), url.origin());
    changes.make(|found| {
        let profile = unsafe { tab.webview().cast::<ICoreWebView2_13>()?.Profile() }?;
        let profile = profile.cast::<ICoreWebView2Profile4>()?;
        let target = profile.clone();
        let handler = GetNonDefaultPermissionSettingsCompletedHandler::create(Box::new(move |result, settings| {
            found(result.and_then(|()| settings.map_or(Ok(()), |settings| reset(&target, &settings, &origin, &next))));
            Ok(())
        }));
        unsafe { profile.GetNonDefaultPermissionSettings(&handler) }
    });
}

/// Resets those of these permissions that belong to this site.
fn reset(
    profile: &ICoreWebView2Profile4,
    settings: &ICoreWebView2PermissionSettingCollectionView,
    origin: &url::Origin,
    changes: &Rc<Changes<impl Fn(Result<(), String>)>>,
) -> windows::core::Result<()> {
    let mut count = 0;
    unsafe { settings.Count(&mut count) }?;
    for index in 0..count {
        let (mut site, mut kind) = (PWSTR::null(), COREWEBVIEW2_PERMISSION_KIND::default());
        unsafe {
            let setting = settings.GetValueAtIndex(index)?;
            setting.PermissionKind(&mut kind)?;
            setting.PermissionOrigin(&mut site)?;
        }
        let site = take_pwstr(site);
        if !url::Url::parse(&site).is_ok_and(|url| url.origin() == *origin) {
            continue;
        }
        changes.make(|done| {
            let done = SetPermissionStateCompletedHandler::create(Box::new(move |result| {
                done(result);
                Ok(())
            }));
            let site = HSTRING::from(site);
            unsafe { profile.SetPermissionState(kind, &site, COREWEBVIEW2_PERMISSION_STATE_DEFAULT, &done) }
        });
    }
    Ok(())
}

/// Whether spaces can have their own logins. `build_shell` refuses versions of WebView2 that are too old for that.
pub fn has_own_logins(_shell: &WebView) -> bool {
    true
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
            let used = fs::metadata(&path).and_then(|file| file.modified()).ok();
            if used.is_some_and(|used| used.elapsed().is_ok_and(|time| time < PROFILE_REST)) {
                continue;
            }
            let mut lock = File::options().write(true).create(true).truncate(false).open(path)?;
            match lock.try_lock() {
                Ok(()) => {}
                Err(TryLockError::WouldBlock) => continue,
                Err(TryLockError::Error(error)) => return Err(error),
            }
            let file = lock.metadata()?;
            if file.len() > 0 {
                // The window crashed, maybe just now.
                Self::release(&lock)?;
                continue;
            }
            if used.is_some() && used != file.modified().ok() {
                // Its window has closed since the first look.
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
