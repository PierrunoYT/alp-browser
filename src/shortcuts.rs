// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Keyboard shortcuts that the user has chosen in place of those in `platform`.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    fmt, io,
    path::{Path, PathBuf},
};

use crate::{
    Command, Panel, Side,
    capture::Kind,
    platform,
    profile::{lock, read_json, replace_file},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    /// A letter in lower case, a digit or a symbol.
    Char(char),
    Tab,
    Left,
    Right,
    PageUp,
    PageDown,
    Function(u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// Only on macOS.
    pub cmd: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Combination {
    pub modifiers: Modifiers,
    pub key: Key,
}

impl fmt::Display for Combination {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Modifiers { ctrl, shift, alt, cmd } = self.modifiers;
        for (held, name) in [(ctrl, "Ctrl+"), (alt, "Alt+"), (shift, "Shift+"), (cmd, "Cmd+")] {
            if held {
                f.write_str(name)?;
            }
        }
        match self.key {
            Key::Char(char) => write!(f, "{}", char.to_ascii_uppercase()),
            Key::Tab => f.write_str("Tab"),
            Key::Left => f.write_str("Left"),
            Key::Right => f.write_str("Right"),
            Key::PageUp => f.write_str("PageUp"),
            Key::PageDown => f.write_str("PageDown"),
            Key::Function(number) => write!(f, "F{number}"),
        }
    }
}

impl Combination {
    /// Reads what `Display` writes.
    fn parse(text: &str) -> Option<Self> {
        let mut parts: Vec<&str> = text.split('+').collect();
        let key = match parts.pop()? {
            "Tab" => Key::Tab,
            "Left" => Key::Left,
            "Right" => Key::Right,
            "PageUp" => Key::PageUp,
            "PageDown" => Key::PageDown,
            key => match (key.chars().next()?, key.get(1..)) {
                (char, Some("")) => Key::Char(char.to_ascii_lowercase()),
                ('F', Some(number)) => Key::Function(number.parse().ok()?),
                _ => return None,
            },
        };
        let mut modifiers = Modifiers::default();
        for part in parts {
            *match part {
                "Ctrl" => &mut modifiers.ctrl,
                "Alt" => &mut modifiers.alt,
                "Shift" => &mut modifiers.shift,
                "Cmd" => &mut modifiers.cmd,
                _ => return None,
            } = true;
        }
        Some(Self { modifiers, key })
    }

    /// Whether this can be a shortcut without keeping the user from typing and editing text.
    fn is_possible(self) -> bool {
        let Modifiers { ctrl, shift, alt, cmd } = self.modifiers;
        if cmd && !cfg!(target_os = "macos") {
            return false;
        }
        // The key that text fields use for copying and others.
        let main = if cfg!(target_os = "macos") { cmd } else { ctrl };
        match self.key {
            Key::Function(number) => (1..=12).contains(&number),
            Key::Char('a' | 'c' | 'v' | 'x' | 'y' | 'z') if main && !shift && !alt => false,
            // Some keyboards type other characters with Shift.
            Key::Char('0'..='9') if shift => false,
            // AltGr is the same as Ctrl and Alt on Windows. On macOS, Alt alone types characters.
            Key::Char('a'..='z' | '0'..='9' | ',') => {
                cmd || if cfg!(target_os = "macos") { ctrl } else { ctrl != alt }
            }
            Key::Char(_) => false,
            Key::Left | Key::Right => (ctrl && alt) || (cmd && alt) || (alt && !cfg!(target_os = "macos")),
            Key::Tab => ctrl && !alt && !cmd,
            Key::PageUp | Key::PageDown => ctrl || alt || cmd,
        }
    }

    /// Whether this can be a shortcut in all programs. With only one other key, it would take too many from them.
    fn is_possible_anywhere(self) -> bool {
        let Modifiers { ctrl, shift, alt, cmd } = self.modifiers;
        if cmd && !cfg!(target_os = "macos") {
            return false;
        }
        let held = [ctrl, shift, alt, cmd].into_iter().filter(|held| *held).count();
        let is_key = matches!(self.key, Key::Function(1..=12) | Key::Char('a'..='z' | '0'..='9'));
        is_key && held > 1 && (ctrl || cmd)
    }
}

/// The ID of the shortcut that opens a small window from any program. It is not in `actions`, as the system tells
/// when somebody presses it.
pub const ANYWHERE: &str = "smallWindowAnywhere";
const USUAL_ANYWHERE: &str = if cfg!(target_os = "macos") { "Alt+Cmd+N" } else { "Ctrl+Alt+N" };

pub struct Action {
    pub id: &'static str,
    pub title: &'static str,
    pub command: Command,
}

/// What a shortcut can do.
pub fn actions() -> Vec<Action> {
    let panel = Command::TogglePanel;
    [
        ("newTab", "New tab", Command::NewTab),
        ("closeTab", "Close tab", Command::CloseActiveTab),
        ("reopenTab", "Reopen closed tab", Command::ReopenTab),
        ("undo", "Undo closing or moving tabs", Command::Undo),
        ("duplicateTab", "Duplicate tab", Command::DuplicateTab(None)),
        ("newWindow", "New window", Command::NewWindow),
        ("smallWindow", "New small window", Command::NewSmallWindow),
        ("privateWindow", "New private window", Command::NewPrivateWindow),
        ("moveToNewWindow", "Move tab to a new window", Command::MoveToNewWindow(None)),
        ("moveToMain", "Move tab to the main window", Command::MoveToMain(None)),
        ("address", "Address bar", Command::FocusAddress),
        ("copyAddress", "Copy address", Command::CopyAddress { markdown: false }),
        ("copyMarkdown", "Copy address as Markdown", Command::CopyAddress { markdown: true }),
        ("copyQuote", "Copy link to the selected text", Command::CopyQuote),
        ("back", "Back", Command::Back),
        ("forward", "Forward", Command::Forward),
        ("reload", "Reload", Command::Reload),
        ("reloadWithoutCache", "Reload without cache", Command::ReloadWithoutCache),
        ("developerTools", "Developer tools", Command::ShowDeveloperTools),
        ("captureArea", "Capture an area of the page", Command::Capture(Kind::Area)),
        ("captureVisible", "Capture what is visible of the page", Command::Capture(Kind::Visible)),
        ("captureWhole", "Capture the whole page", Command::Capture(Kind::Whole)),
        ("recentTab", "Tab used last", Command::NextRecentTab { backwards: false }),
        ("nextTab", "Next tab in the list", Command::NextTab),
        ("previousTab", "Previous tab in the list", Command::PreviousTab),
        ("mute", "Mute or unmute tab", Command::ToggleMute(None)),
        ("muteAll", "Mute all tabs", Command::MuteAll(true)),
        ("splitRight", "Split view, on the right", Command::AddToSplit(Side::Right)),
        ("splitBelow", "Split view, below", Command::AddToSplit(Side::Below)),
        ("sidebar", "Show or hide the sidebar", Command::ToggleSidebar),
        ("nextSpace", "Next space", Command::SelectNextSpace { backwards: false }),
        ("previousSpace", "Previous space", Command::SelectNextSpace { backwards: true }),
        ("newSpace", "New space", Command::AddSpace),
        ("renameTab", "Change name and icon of the tab", Command::AskForTabName(None)),
        ("clearTabs", "Close all tabs that are not pinned", Command::CloseUnpinned),
        ("bookmark", "Bookmark this page", Command::ToggleBookmark),
        ("bookmarksBar", "Show or hide the bookmarks bar", Command::ToggleBookmarksBar),
        ("bookmarks", "Bookmarks", panel(Panel::Bookmarks)),
        ("history", "History", panel(Panel::History)),
        ("downloads", "Downloads", panel(Panel::Downloads)),
        ("archive", "Archive", panel(Panel::Archive)),
        ("captures", "Captures", panel(Panel::Captures)),
        ("notes", "Notes", panel(Panel::Notes)),
        ("newNote", "New note", Command::AddNote),
        ("newNoteWithPage", "New note with this page", Command::AddNoteWithPage),
        ("allTabs", "Tabs of all spaces", panel(Panel::AllTabs)),
        ("settings", "Settings", panel(Panel::Settings)),
        ("boost", "Change the look of the site", panel(Panel::Boost)),
        ("pickElement", "Hide an element of the page", Command::PickElement),
        ("adBlocking", "Allow or block ads on the site", Command::ToggleBlocking),
    ]
    .map(|(id, title, command)| Action { id, title, command })
    .into()
}

/// What the systems ask for each key. They do so in callbacks, all on the main thread.
#[derive(Default)]
struct Current {
    /// Without a combination, the command has no shortcut at all.
    own: Vec<(Option<Combination>, Command)>,
    /// Whether the user presses keys for a new shortcut.
    paused: bool,
}

thread_local! {
    static CURRENT: RefCell<Current> = RefCell::default();
}

/// What this combination does, if it does `usual` unless the user has changed that.
pub fn resolve(pressed: Combination, usual: Option<Command>) -> Option<Command> {
    CURRENT.with_borrow(|current| {
        if current.paused {
            return None;
        }
        let own = current.own.iter().find(|(own, _)| *own == Some(pressed));
        own.map(|(_, command)| command.clone())
            .or_else(|| usual.filter(|usual| !current.own.iter().any(|(_, command)| command == usual)))
    })
}

/// The combinations that the user has chosen, with their commands.
#[cfg(target_os = "macos")]
pub fn own() -> Vec<(Combination, Command)> {
    let chosen = |(own, command): &(Option<Combination>, Command)| Some(((*own)?, command.clone()));
    CURRENT.with_borrow(|current| current.own.iter().filter_map(chosen).collect())
}

/// Leaves all keys to the page of the settings, or stops that. Returns whether this is new.
pub fn pause(paused: bool) -> bool {
    CURRENT.with_borrow_mut(|current| std::mem::replace(&mut current.paused, paused) != paused)
}

pub fn is_paused() -> bool {
    CURRENT.with_borrow(|current| current.paused)
}

/// By the ID of the action. An empty text stands for no shortcut.
type Own = BTreeMap<String, String>;

/// What the user has chosen for an action, or `None` for the usual shortcut. A damaged one leaves that, too.
fn chosen(own: &Own, id: &str) -> Option<Option<Combination>> {
    let keys = own.get(id)?;
    let combination = Combination::parse(keys).filter(|keys| keys.is_possible());
    (combination.is_some() || keys.is_empty()).then_some(combination)
}

fn anywhere(own: &Own) -> Combination {
    let keys = own.get(ANYWHERE).and_then(|keys| Combination::parse(keys)).filter(|keys| keys.is_possible_anywhere());
    keys.or_else(|| Combination::parse(USUAL_ANYWHERE)).expect("the usual one is a combination")
}

/// The keys that work in all programs and the title of the action that has them, too. The system would take them away
/// from it.
fn collision(own: &Own) -> Option<(Combination, &'static str)> {
    let (keys, actions) = (anywhere(own), actions());
    let has_chosen = |action: &&Action| chosen(own, action.id) == Some(Some(keys));
    let is_usual =
        |action: &&Action| chosen(own, action.id).is_none() && platform::usual_keys(&action.command) == Some(keys);
    let action = actions.iter().find(has_chosen).or_else(|| actions.iter().find(is_usual))?;
    Some((keys, action.title))
}

/// What has come of choosing a shortcut.
#[derive(Debug, PartialEq)]
pub enum Choice {
    Saved,
    /// The combination cannot be one.
    Impossible,
    /// This action would have the same keys as the shortcut that works in all programs.
    Taken(&'static str),
}

pub struct Shortcuts {
    path: PathBuf,
    own: Own,
}

impl Shortcuts {
    pub fn open(folder: &Path) -> Self {
        let path = folder.join("shortcuts.json");
        let own = read_json(&path).unwrap_or_else(|error| {
            eprintln!("alp: cannot read the shortcuts: {error}");
            None
        });
        let shortcuts = Self { own: own.unwrap_or_default(), path };
        shortcuts.apply();
        shortcuts
    }

    /// Takes over what another running Alp has changed. Returns whether there was anything.
    pub fn reload(&mut self) -> bool {
        // What cannot be read has not changed. Without own shortcuts, there is no file.
        let Ok(Some(new)) = read_json(&self.path) else { return false };
        let has_changed = std::mem::replace(&mut self.own, new) != self.own;
        if has_changed {
            self.apply();
        }
        has_changed
    }

    /// The combination that the user has chosen for an action. An empty text stands for none.
    pub fn of(&self, id: &str) -> Option<&str> {
        self.own.get(id).map(String::as_str)
    }

    /// The one that opens a small window from any program.
    pub fn anywhere(&self) -> Combination {
        anywhere(&self.own)
    }

    /// The action in Alp that has the same keys as that one.
    pub fn collision(&self) -> Option<&'static str> {
        collision(&self.own).map(|(_, title)| title)
    }

    /// Gives an action another shortcut, or none for an empty text. Another action loses it. `is_anywhere_on` tells
    /// whether the user has turned on the one that works in all programs.
    pub fn set(&mut self, id: &str, keys: &str, is_anywhere_on: bool) -> io::Result<Choice> {
        if id == ANYWHERE && keys.is_empty() {
            // A checkbox turns this one off.
            return self.reset(id, is_anywhere_on);
        }
        let is_possible = keys.is_empty()
            || Combination::parse(keys).is_some_and(|keys| {
                if id == ANYWHERE { keys.is_possible_anywhere() } else { keys.is_possible() }
            });
        if !is_possible || id != ANYWHERE && !actions().iter().any(|action| action.id == id) {
            return Ok(Choice::Impossible);
        }
        self.change(is_anywhere_on || id == ANYWHERE, |own| {
            // The one for all programs takes no keys away from Alp, as `collision` tells.
            own.retain(|_, other| other != keys || keys.is_empty() || id == ANYWHERE);
            own.insert(id.to_owned(), keys.to_owned());
        })
    }

    /// Goes back to the usual shortcut.
    pub fn reset(&mut self, id: &str, is_anywhere_on: bool) -> io::Result<Choice> {
        self.change(is_anywhere_on || id == ANYWHERE, |own| {
            own.remove(id);
        })
    }

    /// Saves a change, unless it leads to a new collision and `checks` is set. An action that loses its own shortcut goes
    /// back to the usual one, so that may be another action than the one that changes.
    fn change(&mut self, checks: bool, change: impl FnOnce(&mut Own)) -> io::Result<Choice> {
        let _lock = lock(&self.path)?;
        // Another running Alp may have changed them.
        let mut own: Own = read_json(&self.path)?.unwrap_or_default();
        let before = collision(&own);
        change(&mut own);
        if let Some(new) = collision(&own).filter(|new| checks && before != Some(*new)) {
            return Ok(Choice::Taken(new.1));
        }
        replace_file(&self.path, &serde_json::to_vec_pretty(&own)?)?;
        self.own = own;
        self.apply();
        Ok(Choice::Saved)
    }

    fn apply(&self) {
        let own = actions().into_iter().filter_map(|action| Some((chosen(&self.own, action.id)?, action.command)));
        let own = own.collect();
        CURRENT.with_borrow_mut(|current| current.own = own);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(text: &str) -> Combination {
        Combination::parse(text).unwrap()
    }

    #[test]
    fn reads_what_it_writes() {
        for text in ["Ctrl+E", "Ctrl+Alt+Left", "Ctrl+Shift+PageDown", "Alt+1", "F12", "Shift+Cmd+K", "Ctrl+,", "Ctrl+Tab"] {
            assert_eq!(keys(text).to_string(), text);
        }
        for text in ["", "+", "Ctrl+", "Hyper+E", "Ctrl+Enter", "Fx", "Ctrl+ß"] {
            let combination = Combination::parse(text);
            assert!(combination.is_none_or(|keys| !keys.is_possible()), "{text}");
        }
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn leaves_typing_and_editing_alone() {
        for text in ["E", "Shift+E", "Ctrl+C", "Ctrl+Z", "Ctrl+Alt+E", "Ctrl+Left", "Tab", "Ctrl+Shift+1", "Cmd+E", "F13", "Left"] {
            assert!(!keys(text).is_possible(), "{text}");
        }
        for text in ["Ctrl+E", "Alt+E", "Ctrl+Shift+C", "Ctrl+Alt+Right", "Alt+Left", "F8", "Shift+F8", "Ctrl+1"] {
            assert!(keys(text).is_possible(), "{text}");
        }
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn replaces_usual_shortcuts() {
        let folder = std::env::temp_dir().join(format!("alp-shortcuts-{}", std::process::id()));
        let mut shortcuts = Shortcuts::open(&folder);
        let usual = Some(Command::NewTab);
        assert_eq!(resolve(keys("Ctrl+T"), usual.clone()), usual);

        assert_eq!(shortcuts.set("newTab", "Ctrl+E", false).unwrap(), Choice::Saved);
        assert_eq!(shortcuts.set("history", "Ctrl+T", false).unwrap(), Choice::Saved);
        assert_eq!(shortcuts.set("downloads", "Ctrl+C", false).unwrap(), Choice::Impossible);
        assert_eq!(shortcuts.set("unknown", "Ctrl+U", false).unwrap(), Choice::Impossible);
        assert_eq!(resolve(keys("Ctrl+E"), None), usual);
        assert_eq!(resolve(keys("Ctrl+T"), usual.clone()), Some(Command::TogglePanel(Panel::History)));
        // The usual one of the history is free now.
        assert_eq!(resolve(keys("Ctrl+H"), Some(Command::TogglePanel(Panel::History))), None);

        // Only one action can have it.
        assert_eq!(shortcuts.set("downloads", "Ctrl+T", false).unwrap(), Choice::Saved);
        let mut shortcuts = Shortcuts::open(&folder);
        assert_eq!((shortcuts.of("history"), shortcuts.of("downloads")), (None, Some("Ctrl+T")));
        assert_eq!(resolve(keys("Ctrl+T"), usual.clone()), Some(Command::TogglePanel(Panel::Downloads)));

        // Another window has changed them.
        std::fs::write(folder.join("shortcuts.json"), r#"{"newTab":"Ctrl+G"}"#).unwrap();
        assert!(shortcuts.reload() && !shortcuts.reload());
        assert_eq!((resolve(keys("Ctrl+G"), None), resolve(keys("Ctrl+E"), None)), (usual.clone(), None));

        // None at all, and the usual one again.
        assert_eq!(shortcuts.set("newTab", "", false).unwrap(), Choice::Saved);
        assert_eq!((resolve(keys("Ctrl+E"), None), resolve(keys("Ctrl+N"), usual.clone())), (None, None));
        shortcuts.reset("newTab", false).unwrap();
        shortcuts.reset("downloads", false).unwrap();
        assert_eq!(resolve(keys("Ctrl+T"), usual.clone()), usual);

        pause(true);
        assert_eq!(resolve(keys("Ctrl+T"), usual.clone()), None);
        pause(false);
        assert_eq!(resolve(keys("Ctrl+T"), usual.clone()), usual);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn keeps_the_shortcut_for_all_programs_apart() {
        let folder = std::env::temp_dir().join(format!("alp-shortcut-anywhere-{}", std::process::id()));
        let mut shortcuts = Shortcuts::open(&folder);
        assert_eq!(shortcuts.anywhere().to_string(), USUAL_ANYWHERE);
        for text in ["E", "Ctrl+E", "Alt+Shift+E", "F8", "Ctrl+F8", "Ctrl+Alt+Left", "Ctrl+Shift+Tab", "Ctrl+Alt+,"] {
            assert_eq!(shortcuts.set(ANYWHERE, text, true).unwrap(), Choice::Impossible, "{text}");
        }
        for text in ["Ctrl+Alt+E", "Ctrl+Shift+1", "Ctrl+Shift+F8"] {
            assert_eq!(shortcuts.set(ANYWHERE, text, true).unwrap(), Choice::Saved, "{text}");
            assert_eq!(Shortcuts::open(&folder).anywhere().to_string(), text);
        }
        // Alp itself does not wait for these keys.
        assert_eq!(resolve(keys("Ctrl+Shift+F8"), None), None);
        assert_eq!(shortcuts.set(ANYWHERE, "", true).unwrap(), Choice::Saved);
        assert_eq!(shortcuts.anywhere().to_string(), USUAL_ANYWHERE);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn gives_no_keys_to_alp_and_to_all_programs() {
        let folder = std::env::temp_dir().join(format!("alp-shortcut-collision-{}", std::process::id()));
        let mut shortcuts = Shortcuts::open(&folder);
        let taken = || Choice::Taken("New private window");
        assert_eq!(shortcuts.set(ANYWHERE, "Ctrl+Shift+N", false).unwrap(), taken());
        assert_eq!(shortcuts.set("privateWindow", "Ctrl+Shift+E", true).unwrap(), Choice::Saved);
        assert_eq!(shortcuts.set(ANYWHERE, "Ctrl+Shift+E", true).unwrap(), taken());
        assert_eq!(shortcuts.set(ANYWHERE, "Ctrl+Shift+N", true).unwrap(), Choice::Saved);
        assert_eq!(shortcuts.reset("privateWindow", true).unwrap(), taken());
        // Another action would take its keys, which brings the usual ones back.
        assert_eq!(shortcuts.set("history", "Ctrl+Shift+E", true).unwrap(), taken());
        assert_eq!((shortcuts.of("privateWindow"), shortcuts.collision()), (Some("Ctrl+Shift+E"), None));
        // While the system does not have the keys, Alp can. Turning that on then has to wait.
        assert_eq!(shortcuts.reset("privateWindow", false).unwrap(), Choice::Saved);
        assert_eq!(shortcuts.collision(), Some("New private window"));
        // This has nothing to do with it.
        assert_eq!(shortcuts.set("history", "Ctrl+E", true).unwrap(), Choice::Saved);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn names_each_action_once() {
        let actions = actions();
        for (index, action) in actions.iter().enumerate() {
            let is_same = |other: &Action| other.id == action.id || other.command == action.command;
            assert!(!actions[index + 1..].iter().any(is_same), "{}", action.id);
        }
    }
}
