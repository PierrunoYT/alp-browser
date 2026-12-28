// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The calendar of the user, which the sidebar shows the next event of. `calendar.js` reads it.

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Stdio,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde::Serialize;

use crate::{
    App, address,
    ai::quote_for_curl,
    platform,
    profile::{lock, replace_file},
};

const LIFETIME: Duration = Duration::from_secs(10 * 60);
/// How often to look whether the answer is there.
const WORKER_CHECK: Duration = Duration::from_millis(500);
const MAX_SIZE: usize = 20_000_000;

pub struct Calendar {
    /// Contains the address of the calendar. Whoever knows it can read the calendar.
    file: PathBuf,
    address: Option<String>,
    due: Instant,
    /// The address that it asks, as the user may have changed that since.
    worker: Option<(String, JoinHandle<io::Result<String>>)>,
    problem: Option<&'static str>,
    /// Whether a card needs it, although this window does not show the next event.
    wanted: bool,
}

/// What the settings show.
#[derive(Serialize)]
struct CalendarState {
    has_calendar: bool,
    problem: Option<&'static str>,
}

impl Calendar {
    pub fn open(folder: &Path) -> Self {
        let file = folder.join("calendar.txt");
        let address = read(&file).unwrap_or_else(|error| {
            eprintln!("alp: cannot read the address of the calendar: {error}");
            None
        });
        Self { file, address, due: Instant::now(), worker: None, problem: None, wanted: false }
    }

    /// Whether the user has chosen one.
    pub fn is_chosen(&self) -> bool {
        self.address.is_some()
    }

    pub fn problem(&self) -> Option<&'static str> {
        self.problem
    }

    /// Makes Alp download it for a card, if it is old.
    pub fn want(&mut self) {
        self.wanted = true;
    }
}

/// Reads the address that the user has chosen.
fn read(file: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        text => Ok(read_address(&text?)),
    }
}

/// The address of a calendar, if this is one. Calendars often have the scheme `webcal`, which means HTTPS.
fn read_address(text: &str) -> Option<String> {
    let text = text.trim();
    let text = text.strip_prefix("webcal://").map_or_else(|| text.to_owned(), |rest| format!("https://{rest}"));
    let url = url::Url::parse(&text).ok()?;
    (url.scheme() == "https" || address::is_local(url.as_str())).then(|| url.into())
}

/// Whether this page is a calendar on the web.
pub fn is_calendar(url: &str) -> bool {
    let Ok(url) = url::Url::parse(url) else { return false };
    match url.host_str().unwrap_or_default() {
        "calendar.google.com" | "calendar.proton.me" | "calendar.yahoo.com" => true,
        "outlook.live.com" | "outlook.office.com" | "outlook.office365.com" | "outlook.cloud.microsoft"
        | "www.icloud.com" => url.path().starts_with("/calendar"),
        _ => false,
    }
}

fn download(address: &str) -> io::Result<String> {
    // The settings of the user for `curl` could add something to the request.
    let mut curl = platform::curl()
        // Without `--globoff`, brackets in the address would stand for several addresses.
        .args(["--disable", "--silent", "--show-error", "--fail", "--location", "--globoff", "--max-time", "60"])
        .args(["--proto", "=https,http", "--proto-redir", "=https", "--max-filesize", &MAX_SIZE.to_string()])
        // Other programs can see the arguments, but not this.
        .args(["--config", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let config = format!("url = {}\n", quote_for_curl(address));
    curl.stdin.take().expect("it is piped").write_all(config.as_bytes())?;
    let output = curl.wait_with_output()?;
    if !output.status.success() {
        return Err(io::Error::other(String::from_utf8_lossy(&output.stderr).trim().to_owned()));
    }
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    if text.contains("BEGIN:VCALENDAR") { Ok(text) } else { Err(io::Error::other("this is no calendar")) }
}

impl App {
    /// Shows another calendar in the sidebar, or none anymore.
    pub fn set_calendar(&mut self, text: Option<&str>) -> wry::Result<()> {
        let address = text.and_then(read_address);
        if address.is_none() && text.is_some() {
            return self.notify("This is not the address of a calendar");
        }
        let calendar = &mut self.calendar;
        let saved = lock(&calendar.file).and_then(|_lock| match &address {
            Some(address) => replace_file(&calendar.file, address.as_bytes()),
            None => fs::remove_file(&calendar.file)
                .or_else(|error| if error.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(error) }),
        });
        if let Err(error) = saved {
            eprintln!("alp: cannot save the address of the calendar: {error}");
            return self.notify("Could not save the calendar");
        }
        self.use_calendar(address)
    }

    fn use_calendar(&mut self, address: Option<String>) -> wry::Result<()> {
        let calendar = &mut self.calendar;
        let is_other = calendar.address != address;
        (calendar.address, calendar.due, calendar.problem) = (address, Instant::now(), None);
        if is_other {
            // The events on screen are those of the calendar before.
            self.call_shell("showCalendar", &"")?;
        }
        self.show_calendar_state()
    }

    /// Takes over the calendar that another window has chosen.
    pub fn reload_calendar(&mut self) -> wry::Result<()> {
        match read(&self.calendar.file) {
            Ok(address) if address != self.calendar.address => self.use_calendar(address),
            // What cannot be read has not changed.
            _ => Ok(()),
        }
    }

    pub fn show_calendar_state(&self) -> wry::Result<()> {
        let Calendar { address, problem, .. } = &self.calendar;
        self.call_shell("calendarChanged", &CalendarState { has_calendar: address.is_some(), problem: *problem })
    }

    /// Makes Alp download the calendar soon, as the toolbar has forgotten it.
    pub fn renew_calendar(&mut self) {
        self.calendar.due = Instant::now();
    }

    /// Downloads the calendar again if it is old. Returns when to call this again, unless there is none.
    pub fn update_calendar(&mut self) -> wry::Result<Option<Instant>> {
        let is_shown = self.has_spaces() && !self.private && !self.small;
        let now = Instant::now();
        if let Some((asked, worker)) = self.calendar.worker.take_if(|(_, worker)| worker.is_finished()) {
            let result = worker.join().unwrap_or_else(|_| Err(io::Error::other("the worker has crashed")));
            if self.calendar.address.as_ref() == Some(&asked) {
                self.calendar.problem = None;
                match result {
                    Ok(text) => self.call_shell("showCalendar", &text)?,
                    Err(error) => {
                        eprintln!("alp: cannot download the calendar: {error}");
                        self.calendar.problem = Some("Alp cannot read this calendar. It tries again later.");
                        self.fill_card()?;
                    }
                }
                self.show_calendar_state()?;
            }
        }
        if self.calendar.worker.is_some() {
            return Ok(Some(now + WORKER_CHECK));
        }
        // Only once. The next card asks again.
        let is_wanted = std::mem::take(&mut self.calendar.wanted);
        if !(is_shown || is_wanted) || self.calendar.address.is_none() {
            return Ok(None);
        }
        if self.calendar.due > now {
            return Ok(Some(self.calendar.due));
        }
        // Another window may have removed it.
        self.reload_calendar()?;
        let calendar = &mut self.calendar;
        let Some(address) = calendar.address.clone() else { return Ok(None) };
        calendar.due = now + LIFETIME;
        let asked = address.clone();
        calendar.worker = Some((address, thread::spawn(move || download(&asked))));
        Ok(Some(now + WORKER_CHECK))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_calendars() {
        assert!(is_calendar("https://calendar.google.com/calendar/u/0/r"));
        assert!(is_calendar("https://outlook.live.com/calendar/0/view/week"));
        assert!(!is_calendar("https://outlook.live.com/mail/0/"));
        assert!(!is_calendar(""));
    }

    #[test]
    fn accepts_only_safe_addresses() {
        let read = |text| read_address(text).unwrap_or_default();
        assert_eq!(read(" webcal://cal.test/a.ics "), "https://cal.test/a.ics");
        assert_eq!(read("https://cal.test/a\"b"), "https://cal.test/a%22b");
        assert_eq!(read("http://localhost:8000/a.ics"), "http://localhost:8000/a.ics");
        for text in ["", "cal.test", "http://cal.test/a.ics", "file:///etc/passwd", "webcal://"] {
            assert_eq!(read(text), "", "{text}");
        }
    }
}
