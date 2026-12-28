// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Loads browser extensions into a profile of WebView2, which keeps them for the next start.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
};

use webview2_com::{
    BrowserExtensionEnableCompletedHandler,
    Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_13, ICoreWebView2BrowserExtension, ICoreWebView2BrowserExtensionList, ICoreWebView2Profile7,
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

/// Collects how the changes to a profile go, and reports that when WebView2 has answered all of them or has let go
/// of the handlers.
pub(super) struct Changes<F: Fn(std::result::Result<(), String>) + 'static> {
    applied: F,
    /// How many answers are missing.
    waiting: Cell<usize>,
    error: RefCell<Option<String>>,
}

impl<F: Fn(std::result::Result<(), String>)> Changes<F> {
    pub(super) fn new(applied: F) -> Rc<Self> {
        Rc::new(Self { applied, waiting: Cell::default(), error: RefCell::default() })
    }

    /// Makes a change, which gets a function that must hear how it went.
    pub(super) fn make(self: &Rc<Self>, change: impl FnOnce(Box<dyn FnOnce(Result<()>)>) -> Result<()>) {
        self.waiting.update(|waiting| waiting + 1);
        let changes = self.clone();
        let done = Box::new(move |result: Result<()>| {
            changes.waiting.update(|waiting| waiting - 1);
            changes.note(result);
        });
        self.note(change(done));
    }

    fn note(&self, result: Result<()>) {
        if let Err(error) = result {
            self.error.borrow_mut().get_or_insert_with(|| error.message());
        }
    }
}

impl<F: Fn(std::result::Result<(), String>)> Drop for Changes<F> {
    fn drop(&mut self) {
        let missing = (self.waiting.get() > 0).then(|| "WebView2 has not answered".to_owned());
        (self.applied)(self.error.take().or(missing).map_or(Ok(()), Err));
    }
}

/// Turns an extension on or off, and tells `done` how it went, unless this fails right away.
fn enable(
    extension: &ICoreWebView2BrowserExtension,
    enabled: bool,
    done: Box<dyn FnOnce(Result<()>)>,
) -> Result<()> {
    let mut is_enabled = BOOL::default();
    unsafe { extension.IsEnabled(&mut is_enabled) }?;
    if is_enabled.as_bool() == enabled {
        done(Ok(()));
        return Ok(());
    }
    let done = BrowserExtensionEnableCompletedHandler::create(Box::new(move |result| {
        done(result);
        Ok(())
    }));
    unsafe { extension.Enable(enabled, &done) }
}

/// Loads an extension, which is on afterwards.
fn load(profile: &ICoreWebView2Profile7, extension: Wanted, loaded: &Loaded) {
    let Wanted { id, folder, .. } = extension;
    let (failed, reports) = (id.clone(), loaded.clone());
    let done = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |result, extension| {
        let added = result.and_then(|()| extension.ok_or_else(windows::core::Error::empty)).and_then(|extension| {
            Ok((id_of(&extension)?, extension))
        });
        match added {
            // The user may have turned it off before.
            Ok((running, extension)) => {
                let (name, reported) = (id.clone(), reports.clone());
                let done = Box::new(move |result: Result<()>| {
                    reported(name, result.map(|()| running).map_err(|error| error.message()));
                });
                if let Err(error) = enable(&extension, true, done) {
                    reports(id.clone(), Err(error.message()));
                }
            }
            Err(error) => reports(id.clone(), Err(error.message())),
        }
        Ok(())
    }));
    if let Err(error) = unsafe { profile.AddBrowserExtension(&HSTRING::from(folder.as_path()), &done) } {
        loaded(failed, Err(error.message()));
    }
}

/// Gives the profile of this page the wanted extensions, and turns off those with the names in `gone`. WebView2
/// forgets them without their files. If it removed them, they could show a page in a window of their own. `applied`
/// hears once whether that has worked, except for what `loaded` hears.
pub fn apply_extensions(
    page: &WebView,
    wanted: Vec<Wanted>,
    gone: Vec<String>,
    loaded: impl Fn(String, std::result::Result<String, String>) + 'static,
    applied: impl Fn(std::result::Result<(), String>) + 'static,
) {
    let loaded: Loaded = Rc::new(loaded);
    let changes = Changes::new(applied);
    let next = changes.clone();
    changes.make(|done| {
        let profile = unsafe { page.webview().cast::<ICoreWebView2_13>()?.Profile() }?;
        let profile = profile.cast::<ICoreWebView2Profile7>()?;
        let target = profile.clone();
        let found = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |result, list| {
            done(result.and_then(|()| known_extensions(list)).map(|known| {
                for extension in gone.iter().filter_map(|id| known.get(id)) {
                    next.make(|done| enable(extension, false, done));
                }
                for extension in wanted {
                    let running = extension.running.as_ref().and_then(|id| known.get(id));
                    // One that is off does not need its new files yet.
                    match running.filter(|_| !extension.is_new || !extension.enabled) {
                        Some(running) => next.make(|done| enable(running, extension.enabled, done)),
                        // It does not have to be there either.
                        None if extension.enabled => load(&target, extension, &loaded),
                        None => {}
                    }
                }
            }));
            Ok(())
        }));
        unsafe { profile.GetBrowserExtensions(&found) }
    });
}

/// The extensions that a profile has, by the names that WebView2 has given them.
fn known_extensions(
    list: Option<ICoreWebView2BrowserExtensionList>,
) -> Result<HashMap<String, ICoreWebView2BrowserExtension>> {
    let mut known = HashMap::new();
    if let Some(list) = list {
        let mut count = 0;
        unsafe { list.Count(&mut count) }?;
        for index in 0..count {
            let extension = unsafe { list.GetValueAtIndex(index) }?;
            known.insert(id_of(&extension)?, extension);
        }
    }
    Ok(known)
}

#[cfg(test)]
mod tests {
    use windows::{Win32::Foundation::E_FAIL, core::Error};

    use super::*;

    #[test]
    fn tells_once_how_all_changes_went() {
        let told = Rc::new(RefCell::new(Vec::new()));
        let start = || {
            let told = told.clone();
            let applied = move |result: std::result::Result<(), String>| told.borrow_mut().push(result.is_ok());
            Changes::new(applied)
        };
        // The answers come later, and one of them starts another change.
        for (last, is_ok) in [(Ok(()), true), (Err(Error::from(E_FAIL)), false)] {
            let mut later = None;
            let changes = start();
            changes.make(|done| {
                later = Some(done);
                Ok(())
            });
            changes.make(|done| {
                done(Ok(()));
                Ok(())
            });
            drop(changes);
            assert!(told.borrow().is_empty());
            later.take().unwrap()(last);
            assert_eq!(told.take(), [is_ok]);
        }
        // WebView2 refuses a change, or never answers, as when the page has closed.
        start().make(|_| Err(E_FAIL.into()));
        start().make(|_| Ok(()));
        assert_eq!(told.take(), [false, false]);
    }
}
