// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Loads browser extensions into a profile of WebView2, which keeps them for the next start.

use std::{collections::HashMap, path::PathBuf, rc::Rc};

use webview2_com::{
    BrowserExtensionEnableCompletedHandler,
    Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_13, ICoreWebView2BrowserExtension, ICoreWebView2Profile7,
    },
    ProfileAddBrowserExtensionCompletedHandler, ProfileGetBrowserExtensionsCompletedHandler, take_pwstr,
};
use windows::{
    Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash},
    core::{BOOL, HSTRING, Interface, PWSTR, Result},
};
use wry::{WebView, WebViewExtWindows};

/// An extension that a profile should have.
pub struct Wanted {
    /// The name in the store.
    pub id: String,
    pub folder: PathBuf,
    /// The name that WebView2 has given it, if it has loaded it before.
    pub running: Option<String>,
    pub enabled: bool,
    /// Whether its files have changed.
    pub is_new: bool,
}

/// Hears about each extension that was loaded: its name in the store, and the one from WebView2 or an error.
type Loaded = Rc<dyn Fn(String, std::result::Result<String, String>)>;

/// The SHA-256 of some data in lowercase.
pub fn sha256(data: &[u8]) -> std::io::Result<String> {
    let mut sum = [0; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut sum) }.ok()?;
    Ok(sum.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn id_of(extension: &ICoreWebView2BrowserExtension) -> Result<String> {
    let mut id = PWSTR::null();
    unsafe { extension.Id(&mut id) }?;
    Ok(take_pwstr(id))
}

fn enable(extension: &ICoreWebView2BrowserExtension, enabled: bool) -> Result<()> {
    let mut is_enabled = BOOL::default();
    unsafe { extension.IsEnabled(&mut is_enabled) }?;
    if is_enabled.as_bool() == enabled {
        return Ok(());
    }
    let done = BrowserExtensionEnableCompletedHandler::create(Box::new(|result| {
        result.inspect_err(|error| eprintln!("alp: cannot turn an extension on or off: {error}"))
    }));
    unsafe { extension.Enable(enabled, &done) }
}

fn load(profile: &ICoreWebView2Profile7, extension: Wanted, loaded: &Loaded) {
    let Wanted { id, folder, enabled, .. } = extension;
    let (failed, reports) = (id.clone(), loaded.clone());
    let done = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |result, extension| {
        let added = result.and_then(|()| extension.ok_or_else(windows::core::Error::empty)).and_then(|extension| {
            enable(&extension, enabled)?;
            id_of(&extension)
        });
        reports(id.clone(), added.map_err(|error| error.message()));
        Ok(())
    }));
    if let Err(error) = unsafe { profile.AddBrowserExtension(&HSTRING::from(folder.as_path()), &done) } {
        loaded(failed, Err(error.message()));
    }
}

/// Gives the profile of this page the wanted extensions, and turns off those with the names in `gone`. WebView2
/// forgets them without their files. If it removed them, they could show a page in a window of their own.
pub fn apply_extensions(
    page: &WebView,
    wanted: Vec<Wanted>,
    gone: Vec<String>,
    loaded: impl Fn(String, std::result::Result<String, String>) + 'static,
) -> wry::Result<()> {
    let profile = unsafe { page.webview().cast::<ICoreWebView2_13>()?.Profile() }?.cast::<ICoreWebView2Profile7>()?;
    let loaded: Loaded = Rc::new(loaded);
    let found = {
        let profile = profile.clone();
        ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |result, list| {
            result?;
            let mut known = HashMap::new();
            if let Some(list) = list {
                let mut count = 0;
                unsafe { list.Count(&mut count) }?;
                for index in 0..count {
                    let extension = unsafe { list.GetValueAtIndex(index) }?;
                    known.insert(id_of(&extension)?, extension);
                }
            }
            for extension in gone.iter().filter_map(|id| known.get(id)) {
                enable(extension, false)?;
            }
            for extension in wanted {
                match extension.running.as_ref().and_then(|id| known.get(id)).filter(|_| !extension.is_new) {
                    Some(running) => enable(running, extension.enabled)?,
                    // One that is off does not have to be there.
                    None if extension.enabled => load(&profile, extension, &loaded),
                    None => {}
                }
            }
            Ok(())
        }))
    };
    Ok(unsafe { profile.GetBrowserExtensions(&found) }?)
}
