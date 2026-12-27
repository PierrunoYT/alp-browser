// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Trying again when WebView2 does not make a webview, or does not load the first page of a tab.

use std::{
    cell::{Cell, RefCell},
    error::Error,
    rc::Rc,
    thread,
    time::{Duration, Instant},
};

use windows::{Win32::Foundation::E_INVALIDARG, core::HSTRING};
use wry::{WebView, WebViewExtWindows};

use super::{Hooks, PopupRequest, requests::FirstPage};

/// How long the first page of a tab may take to start.
const FIRST_PAGE_REST: Duration = Duration::from_secs(10);

/// Loads the first page of a tab. If that fails, `check_first` tries again.
pub fn load_first(tab: &WebView, hooks: &Hooks, url: &str) -> wry::Result<()> {
    let webview = tab.webview();
    hooks.requests.watch(&webview)?;
    let (target, address) = (webview.clone(), HSTRING::from(url));
    let start = expect_first(hooks, move || {
        if let Err(error) = unsafe { target.Navigate(&address) } {
            eprintln!("alp: cannot load the first page of a tab: {error}");
        }
    });
    Ok(hooks.prepare(&webview, url, move || {
        start();
        Ok(())
    })?)
}

/// Gives a popup its tab, which must not have loaded anything yet. If that does not work, `failed` runs, and the
/// page that wants the popup goes on without it.
pub fn open_popup(
    request: PopupRequest,
    tab: &WebView,
    hooks: &Hooks,
    failed: impl Fn() + 'static,
) -> wry::Result<()> {
    let webview = tab.webview();
    let url = request.url.clone();
    let (target, requests, first) = (webview.clone(), hooks.requests.clone(), Rc::downgrade(&hooks.first));
    let request = Cell::new(Some(request));
    let start = expect_first(hooks, move || {
        let Some(request) = request.take() else { return };
        let opened = unsafe { request.args.SetNewWindow(&target) }.and_then(|()| requests.watch(&target));
        if let Err(error) = opened {
            eprintln!("alp: cannot open a popup: {error}");
            failed();
        }
        // Not every popup starts to load something.
        if let Some(first) = first.upgrade() {
            first.take();
        }
    });
    Ok(hooks.prepare_popup(&webview, &url, start)?)
}

/// Expects the first page of a tab, which `start` loads. Returns what to call when its scripts are in place.
fn expect_first(hooks: &Hooks, start: impl Fn() + 'static) -> impl Fn() + 'static {
    let due = Instant::now() + FIRST_PAGE_REST;
    *hooks.first.borrow_mut() = Some(FirstPage { start: Rc::new(start), retried: false, due });
    // Only the tab holds what `start` needs, so that this goes with it.
    let first = Rc::downgrade(&hooks.first);
    move || {
        // The scripts may come so late that another page or the second attempt was faster.
        let ready = |first: Rc<RefCell<Option<FirstPage>>>| {
            first.borrow().as_ref().filter(|page| !page.retried).map(|page| page.start.clone())
        };
        if let Some(start) = first.upgrade().and_then(ready) {
            start();
        }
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
pub fn check_first(hooks: &Hooks) -> FirstLoad {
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
    let (start, due) = (page.start.clone(), page.due);
    // Starting may take the page out of there.
    drop(first);
    start();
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
