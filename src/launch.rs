// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What Alp is started with, and starting it once more.

use std::env;

#[cfg(windows)]
use crate::reopen;
#[cfg(any(windows, target_os = "linux"))]
use crate::{handover, platform, routes::Routes, session::SessionFile, settings::SettingsFile};

/// The argument that opens a private window.
const PRIVATE: &str = "--private";

/// Opens an address in the main window, or in a new one if that is gone.
#[cfg(not(target_os = "macos"))]
pub fn open_in_main(url: &str) -> bool {
    let Some(folder) = platform::profile_dir() else { return false };
    #[cfg(windows)]
    platform::allow_others_to_focus();
    let taken = SessionFile::is_in_use(&folder) && handover::send(&folder, &[url.to_owned()]).unwrap_or(false);
    let start = || std::process::Command::new(env::current_exe()?).arg(url).spawn();
    taken || start().inspect_err(|error| eprintln!("alp: cannot open the main window: {error}")).is_ok()
}

/// What to do with the addresses that Alp is started with.
#[cfg(not(target_os = "macos"))]
pub enum Handover {
    /// Another window has taken them.
    Done,
    /// They go into a small window next to the other one.
    Small,
    /// There is no other window for them.
    None,
}

/// Whether the window is private, and the addresses to open.
pub fn arguments() -> (bool, Vec<String>) {
    // Unlike `args`, this accepts file names that are not valid Unicode.
    let arguments = env::args_os().skip(1).map(|arg| arg.to_string_lossy().into_owned());
    let (options, addresses): (Vec<_>, Vec<_>) = arguments.partition(|argument| argument == PRIVATE);
    (!options.is_empty(), addresses)
}

/// Lets the Alp that runs already open the addresses, unless they get a window of their own.
#[cfg(not(target_os = "macos"))]
pub fn hand_over() -> Handover {
    let (private, mut addresses) = arguments();
    addresses.retain(|address| !address.trim().is_empty());
    let Some(folder) = platform::profile_dir() else { return Handover::None };
    if private || addresses.is_empty() || !SessionFile::is_in_use(&folder) {
        return Handover::None;
    }
    let settings = SettingsFile::open(&folder).get();
    // Links with a space of their own go there.
    let routes = Routes::open(&folder);
    let has_space = |address: &String| settings.sidebar && routes.space_for(address).is_some();
    if settings.small_windows && !addresses.iter().any(has_space) {
        return Handover::Small;
    }
    #[cfg(windows)]
    platform::allow_others_to_focus();
    match handover::send(&folder, &addresses) {
        Ok(true) => Handover::Done,
        Ok(false) => Handover::None,
        Err(error) => {
            eprintln!("alp: cannot hand the addresses over: {error}");
            Handover::None
        }
    }
}

/// Starts Alp once more, as all tabs of a process share their data.
pub fn open_private_window() -> std::io::Result<()> {
    let mut window = std::process::Command::new(env::current_exe()?).arg(PRIVATE).spawn()?;
    // macOS and Linux keep a process that has ended until someone asks for its result.
    std::thread::spawn(move || window.wait());
    Ok(())
}

/// Asks before it starts Alp again, so that repeated crashes cannot go on forever.
#[cfg(windows)]
pub fn restart(addresses: &[String]) {
    let saved = reopen::Pending::save(&platform::data_dir().unwrap_or_default(), addresses);
    platform::show_error(
        "Microsoft Edge WebView2, which displays the pages, stopped working.\n\n\
         Alp will start again and reopen your tabs.",
    );
    let started = saved.and_then(|pending| {
        let mut program = std::process::Command::new(env::current_exe()?);
        let mut new = program.env(reopen::REOPEN, pending.file()).spawn()?;
        pending.wait_for(&mut new);
        Ok(())
    });
    if let Err(error) = started {
        platform::show_error(&format!("Alp could not start again.\n\n{error}"));
    }
}
