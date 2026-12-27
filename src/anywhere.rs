// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The shortcut that opens a small window from any program. The system gives it to one process, so the windows of Alp
//! take turns: the one that has the lock registers it, and the others wait until that one closes. All of them watch a
//! folder in the browser profile to learn of changes in the settings.

use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    thread::{self, JoinHandle},
};

use serde::{Deserialize, Serialize};
use tao::event_loop::EventLoopProxy;

use crate::{
    App, UserEvent,
    platform::{self, Sender},
    profile::{lock, random_name, read_json, replace_file},
    shell::ShellAnywhere,
    shortcuts,
};

/// Whether the system has given Alp these keys. The settings of every window show it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct State {
    keys: String,
    works: bool,
}

pub struct Anywhere {
    folder: PathBuf,
    /// Waits for the lock.
    waiting: Option<JoinHandle<io::Result<File>>>,
    /// Goes after the shortcut, which the next window registers right away.
    shortcut: Option<platform::SystemShortcut>,
    lock: Option<File>,
    /// What came of the last try.
    state: State,
    _watch: Option<platform::FolderWatch>,
}

impl Anywhere {
    pub fn new(profile: &Path, proxy: &EventLoopProxy<UserEvent>) -> Self {
        let folder = profile.join("shortcut");
        let watch = fs::create_dir_all(&folder)
            .map_err(Into::into)
            .and_then(|()| platform::watch_folder(&folder, proxy, || UserEvent::AnywhereChanged));
        let watch = watch.inspect_err(|error| eprintln!("alp: cannot watch the shortcut of the system: {error}")).ok();
        Self { folder, waiting: None, shortcut: None, lock: None, state: State::default(), _watch: watch }
    }

    fn state_file(&self) -> PathBuf {
        self.folder.join("state.json")
    }

    /// Lets the other windows know that the settings have changed.
    fn tell_others(&self) {
        let told = random_name().and_then(|name| replace_file(&self.folder.join("changed"), name.as_bytes()));
        if let Err(error) = told {
            eprintln!("alp: cannot tell other windows of the shortcut: {error}");
        }
    }

    /// Whether another program is known to have these keys.
    fn is_taken(&self, keys: &str) -> bool {
        let state: Option<State> = read_json(&self.state_file()).ok().flatten();
        state.is_some_and(|state| state.keys == keys && !state.works)
    }

    fn wait_for_lock(&mut self, proxy: &EventLoopProxy<UserEvent>) {
        if self.waiting.is_some() {
            return;
        }
        let (file, sender) = (self.folder.join("owner"), Sender(proxy.clone()));
        self.waiting = Some(thread::spawn(move || {
            let sender = sender;
            let taken = lock(&file);
            let _ = sender.0.send_event(UserEvent::AnywhereFree);
            taken
        }));
    }
}

impl App {
    /// Registers the shortcut, or stops that, as the settings say.
    pub fn update_anywhere(&mut self) {
        let anywhere = &mut self.anywhere;
        if !self.settings.get().small_window_anywhere || !platform::has_system_shortcuts() {
            (anywhere.shortcut, anywhere.lock, anywhere.state) = (None, None, State::default());
            return;
        }
        if anywhere.lock.is_none() {
            anywhere.wait_for_lock(&self.factory.proxy);
            return;
        }
        if shortcuts::is_paused() {
            // The user may press these keys to choose them once more.
            anywhere.shortcut = None;
            return;
        }
        let keys = self.shortcuts.anywhere();
        let name = keys.to_string();
        if anywhere.shortcut.is_some() && anywhere.state.keys == name {
            return;
        }
        // The system would refuse the same keys twice.
        anywhere.shortcut = None;
        let shortcut = platform::SystemShortcut::new(&self.factory.window, &self.factory.proxy, keys);
        let shortcut = shortcut.inspect_err(|error| eprintln!("alp: the system does not give Alp {name}: {error}"));
        anywhere.shortcut = shortcut.ok();
        let state = State { works: anywhere.shortcut.is_some(), keys: name };
        if state != anywhere.state {
            let content = serde_json::to_vec(&state).expect("it is serializable");
            if let Err(error) = replace_file(&anywhere.state_file(), &content) {
                eprintln!("alp: cannot save whether the shortcut of the system works: {error}");
            }
            anywhere.state = state;
        }
    }

    /// The window that had the shortcut has closed or does not need it anymore.
    pub fn take_anywhere(&mut self) -> wry::Result<()> {
        let Some(waiting) = self.anywhere.waiting.take() else { return Ok(()) };
        match waiting.join().unwrap_or_else(|_| Err(io::Error::other("the worker has crashed"))) {
            Ok(lock) => self.anywhere.lock = Some(lock),
            Err(error) => {
                // The next look at the settings tries again.
                eprintln!("alp: cannot take the shortcut of the system: {error}");
                return Ok(());
            }
        }
        // That may be because the user has turned it off there.
        self.reload_settings()
    }

    /// Takes over what the user has changed, and tells the other windows.
    pub fn change_anywhere(&mut self) {
        self.update_anywhere();
        self.anywhere.tell_others();
    }

    /// What the settings show.
    pub fn shown_anywhere(&self) -> ShellAnywhere {
        let keys = self.shortcuts.anywhere().to_string();
        let on = self.settings.get().small_window_anywhere;
        ShellAnywhere {
            possible: platform::has_system_shortcuts(),
            on,
            taken: on && self.anywhere.is_taken(&keys),
            keys,
        }
    }
}
