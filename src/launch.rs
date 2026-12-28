// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What Alp is started with, and starting it once more. Each window has its own process.

use std::{
    env,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::LazyLock,
    thread,
};

#[cfg(windows)]
use crate::reopen;
use crate::{handover, placement::Place, platform, routes::Routes, session::SessionFile, settings::SettingsFile};

const ANOTHER: &str = "--window";
const PRIVATE: &str = "--private";
const SMALL: &str = "--small";
/// The new Alp gets its addresses from the one that starts it, and tells when they are open.
const TAKE: &str = "--take";
/// The place of the window next to which the new one opens.
const BESIDE: &str = "--beside=";
/// What the new Alp says then.
const OPEN: &str = "open";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Kind {
    /// The window that keeps its tabs for the next start, unless there is one already.
    #[default]
    Main,
    /// A window next to that. Without addresses, it takes the place of the main one if the user has closed that.
    Another,
    /// A small one, such as for a link of another program.
    Small,
    /// One that forgets everything when it is closed.
    Private,
}

impl Kind {
    fn argument(self) -> Option<&'static str> {
        match self {
            Self::Main => None,
            Self::Another => Some(ANOTHER),
            Self::Small => Some(SMALL),
            Self::Private => Some(PRIVATE),
        }
    }
}

/// What Alp is started with.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Start {
    pub kind: Kind,
    /// Whether the Alp that has started this one waits until the addresses are open.
    pub takes: bool,
    pub beside: Option<Place>,
    pub addresses: Vec<String>,
}

impl Start {
    fn read(arguments: impl Iterator<Item = String>) -> Self {
        let mut start = Self::default();
        for argument in arguments {
            match &*argument {
                ANOTHER => start.kind = Kind::Another,
                PRIVATE => start.kind = Kind::Private,
                SMALL => start.kind = Kind::Small,
                TAKE => start.takes = true,
                other => match other.strip_prefix(BESIDE) {
                    Some(place) => start.beside = read_place(place),
                    None => start.addresses.push(argument),
                },
            }
        }
        start
    }

    /// Whether the window shows the tabs of the last time and keeps its own, if no other one does.
    pub fn may_keep_tabs(&self) -> bool {
        match self.kind {
            Kind::Main => true,
            #[cfg(windows)]
            Kind::Another if reopen::is_replacement() => false,
            Kind::Another => self.addresses.is_empty(),
            Kind::Small | Kind::Private => false,
        }
    }

    /// Tells the Alp that waits for it that the addresses are open.
    pub fn tell_open(&self) {
        if self.takes {
            let mut output = io::stdout();
            if let Err(error) = writeln!(output, "{OPEN}").and_then(|()| output.flush()) {
                eprintln!("alp: cannot tell the other window that the page is open: {error}");
            }
        }
    }
}

fn write_place(Place { position, size: (width, height) }: Place) -> Option<String> {
    let (x, y) = position?;
    Some(format!("{BESIDE}{x},{y},{width},{height}"))
}

fn read_place(text: &str) -> Option<Place> {
    let mut parts = text.split(',');
    let (x, y) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    let mut length = || parts.next()?.parse().ok().filter(|length: &f64| length.is_finite());
    let size = (length()?, length()?);
    Some(Place { position: Some((x, y)), size })
}

/// Whether links of other programs open in a small window while the main one is open.
pub fn opens_small(profile: &Path, links: &[String]) -> bool {
    let settings = SettingsFile::open(profile).get();
    // Links with a space of their own go there.
    let routes = Routes::open(profile);
    let has_space = |link: &String| settings.sidebar && routes.space_for(link).is_some();
    settings.small_windows && !links.iter().any(has_space)
}

/// Where the program of this Alp is. Linux names another path once an update has replaced it, so `start` asks for it.
static PROGRAM: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
    env::current_exe().inspect_err(|error| eprintln!("alp: cannot find its own program: {error}")).ok()
});

pub fn program() -> io::Result<&'static Path> {
    PROGRAM.as_deref().ok_or_else(|| io::Error::other("the path of Alp is unknown"))
}

/// What Alp is started with. An Alp that runs already may take the addresses, and then there is nothing left to do.
pub fn start() -> Option<Start> {
    LazyLock::force(&PROGRAM);
    // Unlike `args`, this accepts file names that are not valid Unicode.
    let mut start = Start::read(env::args_os().skip(1).map(|arg| arg.to_string_lossy().into_owned()));
    if start.takes {
        let mut text = String::new();
        if let Err(error) = io::stdin().read_to_string(&mut text) {
            eprintln!("alp: cannot read the addresses to open: {error}");
        }
        start.addresses.extend(text.lines().map(str::to_owned));
        return Some(start);
    }
    start.addresses.retain(|address| !address.trim().is_empty());
    let Some(folder) = platform::profile_dir() else { return Some(start) };
    if start.kind != Kind::Main || start.addresses.is_empty() || !SessionFile::is_in_use(&folder) {
        return Some(start);
    }
    if opens_small(&folder, &start.addresses) {
        start.kind = Kind::Small;
        return Some(start);
    }
    #[cfg(windows)]
    platform::allow_others_to_focus();
    match handover::send(&folder, &start.addresses) {
        Ok(true) => return None,
        Ok(false) => {}
        Err(error) => eprintln!("alp: cannot hand the addresses over: {error}"),
    }
    Some(start)
}

/// Alp itself, as all tabs of a process share their data.
fn another_alp(kind: Kind) -> io::Result<Command> {
    let mut alp = Command::new(program()?);
    // Only `restart` sets this, for the one that replaces a window.
    #[cfg(windows)]
    alp.env_remove(reopen::REOPEN);
    alp.args(kind.argument());
    Ok(alp)
}

/// macOS and Linux keep a process that has ended until someone asks for its result.
fn forget(mut alp: Child) {
    thread::spawn(move || alp.wait());
}

pub fn open_window(kind: Kind, beside: Option<Place>) -> io::Result<()> {
    another_alp(kind)?.args(beside.and_then(write_place)).spawn().map(forget)
}

/// Lets a new Alp decide what to do with links of other programs.
#[cfg(target_os = "macos")]
pub fn open_links(addresses: &[String]) -> io::Result<()> {
    another_alp(Kind::Main)?.args(addresses).spawn().map(forget)
}

/// Opens an address in a new window, and waits until it is there. The address goes through a pipe, so that that of a
/// private window does not get into a file.
pub fn move_to_window(kind: Kind, beside: Option<Place>, address: &str) -> io::Result<()> {
    let mut alp = another_alp(kind)?
        .args(beside.and_then(write_place))
        .arg(TAKE)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let (input, output) = (alp.stdin.take(), alp.stdout.take());
    forget(alp);
    input.expect("it is piped").write_all(address.as_bytes())?;
    let mut said = BufReader::new(output.expect("it is piped")).lines().map_while(Result::ok);
    if said.any(|line| line == OPEN) { Ok(()) } else { Err(io::Error::other("the new window did not open")) }
}

/// Opens an address in the main window, or in a new one if that is gone. Waits until it is there.
pub fn move_to_main(address: &str) -> io::Result<()> {
    let folder = platform::profile_dir().ok_or_else(|| io::Error::other("there is no profile"))?;
    if SessionFile::is_in_use(&folder) && handover::send(&folder, &[address.to_owned()])? {
        return Ok(());
    }
    move_to_window(Kind::Main, None, address)
}

/// Asks before it starts Alp again, so that repeated crashes cannot go on forever.
#[cfg(windows)]
pub fn restart(kind: Kind, addresses: &[String]) {
    let folder = platform::profile_dir().unwrap_or_default();
    let saved = reopen::Pending::save(&folder, addresses);
    platform::show_error(
        "Microsoft Edge WebView2, which displays the pages, stopped working.\n\n\
         Alp will start again and reopen your tabs.",
    );
    let started = saved.and_then(|pending| {
        // The user has started Alp meanwhile. That one keeps the tabs now, and only it knows the spaces.
        if kind == Kind::Main && SessionFile::is_in_use(&folder) {
            drop(pending);
            platform::allow_others_to_focus();
            // It then looks for what is left. If it is too busy, the next start does.
            return handover::send(&folder, &[]).map(drop);
        }
        let mut new = another_alp(kind)?.env(reopen::REOPEN, pending.file()).spawn()?;
        pending.wait_for(&mut new);
        Ok(())
    });
    if let Err(error) = started {
        platform::show_error(&format!("Alp could not start again.\n\n{error}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(arguments: &[&str]) -> Start {
        Start::read(arguments.iter().map(|argument| (*argument).to_owned()))
    }

    #[test]
    fn tells_addresses_from_options() {
        assert_eq!(read(&[]), Start::default());
        let start = read(&["https://a.test/", "--private", "file name"]);
        assert_eq!((start.kind, start.takes), (Kind::Private, false));
        assert_eq!(start.addresses, ["https://a.test/", "file name"]);
        for kind in [Kind::Another, Kind::Small, Kind::Private] {
            assert_eq!(read(&[kind.argument().unwrap()]).kind, kind);
        }
    }

    #[test]
    fn passes_the_place_of_a_window_on() {
        let place = Place { position: Some((-1500, 20)), size: (900.5, 700.0) };
        assert_eq!(read(&[&write_place(place).unwrap()]).beside, Some(place));
        assert_eq!(write_place(Place { position: None, ..place }), None);
        for wrong in ["", "1,2,3", "1,2,x,4", "1,2,NaN,4", "1.5,2,3,4"] {
            assert_eq!(read(&[&format!("{BESIDE}{wrong}")]), Start::default(), "{wrong}");
        }
    }

    #[test]
    fn only_a_new_window_without_a_page_can_become_the_main_one() {
        assert!(read(&["https://a.test/"]).may_keep_tabs());
        assert!(read(&[ANOTHER]).may_keep_tabs());
        // The tabs of the last time would come with the one that the user has moved.
        assert!(!read(&[ANOTHER, "https://a.test/"]).may_keep_tabs());
        assert!(!read(&[SMALL]).may_keep_tabs() && !read(&[PRIVATE]).may_keep_tabs());
    }
}
