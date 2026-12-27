// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Trying again when WebView2 does not make a webview, or does not load the first page of a tab.

use std::{
    error::Error,
    thread,
    time::{Duration, Instant},
};

use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;
use windows::{Win32::Foundation::E_INVALIDARG, core::HSTRING};
use wry::{WebView, WebViewExtWindows};

use super::{Hooks, requests::FirstPage};

/// How long the first page of a tab may take to start.
const FIRST_PAGE_REST: Duration = Duration::from_secs(10);

/// Loads the first page of a tab. If that fails, `check_first` tries again.
pub fn load_first(tab: &WebView, hooks: &Hooks, url: &str) -> wry::Result<()> {
    let webview = tab.webview();
    let due = Instant::now() + FIRST_PAGE_REST;
    *hooks.first.borrow_mut() = Some(FirstPage { url: url.into(), retried: false, due });
    let (target, first, address) = (webview.clone(), hooks.first.clone(), HSTRING::from(url));
    Ok(hooks.prepare(&webview, url, move || {
        // The scripts may come so late that another page or the second attempt was faster.
        if first.borrow().as_ref().is_some_and(|page| !page.retried) {
            navigate_first(&target, &address);
        }
        Ok(())
    })?)
}

fn navigate_first(webview: &ICoreWebView2, url: &HSTRING) {
    if let Err(error) = unsafe { webview.Navigate(url) } {
        eprintln!("alp: cannot load the first page of a tab: {error}");
    }
}

/// What has become of the first page of a tab.
pub enum FirstLoad {
    Started,
    /// It may take until then.
    Waiting(Instant),
    Failed,
}

/// Loads the first page of a tab again if WebView2 has not started that in time. It must not wait forever for the
/// scripts of the ad blocker.
pub fn check_first(tab: &WebView, hooks: &Hooks) -> FirstLoad {
    let mut first = hooks.first.borrow_mut();
    let Some(page) = &mut *first else { return FirstLoad::Started };
    let now = Instant::now();
    if now < page.due {
        return FirstLoad::Waiting(page.due);
    }
    if page.retried {
        eprintln!("alp: the first page of a tab did not start");
        *first = None;
        return FirstLoad::Failed;
    }
    eprintln!("alp: the first page of a tab did not start, trying again");
    page.retried = true;
    page.due = now + FIRST_PAGE_REST;
    let (url, due) = (page.url.clone(), page.due);
    // Starting may take the page out of there.
    drop(first);
    navigate_first(&tab.webview(), &url);
    FirstLoad::Waiting(due)
}

/// Tries again while WebView2 refuses to make a webview. It does that for a moment when several windows start
/// or close at once, as after a crash. `cause` finds the error itself.
pub fn retry<T, E>(
    mut attempt: impl FnMut() -> Result<T, E>,
    cause: fn(&E) -> &(dyn Error + 'static),
) -> Result<T, E> {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        match attempt() {
            Err(error) if is_refused(cause(&error)) && Instant::now() < end => {
                eprintln!("alp: trying again: {}", cause(&error));
                thread::sleep(Duration::from_millis(100));
            }
            result => return result,
        }
    }
}

fn is_refused(error: &(dyn Error + 'static)) -> bool {
    use webview2_com::Error::WindowsError;
    matches!(
        error.downcast_ref(),
        Some(wry::Error::WebView2Error(WindowsError(error))) if error.code() == E_INVALIDARG
    )
}
