// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The usual keyboard shortcuts on Windows and Linux. On macOS they belong to the menu bar.

pub use crate::shortcuts::{Key, Modifiers};
use crate::{
    Command, Panel, Side,
    shortcuts::{Combination, resolve},
};

/// What these keys do, with the shortcuts of the user.
pub fn shortcut(key: Key, modifiers: Modifiers) -> Option<Command> {
    resolve(Combination { modifiers, key }, usual(key, modifiers))
}

/// Whether the user has taken a usual shortcut away. WebView2 has some of them, too.
#[cfg(windows)]
pub fn is_removed(key: Key, modifiers: Modifiers) -> bool {
    !crate::shortcuts::is_paused() && usual(key, modifiers).is_some() && shortcut(key, modifiers).is_none()
}

/// The combination for a command, unless the user has changed that.
pub fn usual_keys(command: &Command) -> Option<Combination> {
    use Key::*;

    // Some commands have several. Those with Ctrl are known best.
    [true, false].into_iter().find_map(|ctrl| {
        let letters = ('a'..='z').chain('0'..='9').chain([',']).map(Char);
        let functions = (1..=12).map(Function);
        letters.chain([Tab, Left, Right, PageUp, PageDown]).chain(functions).find_map(|key| {
            [(false, false), (true, false), (false, true), (true, true)].into_iter().find_map(|(shift, alt)| {
                let modifiers = Modifiers { ctrl, shift, alt, cmd: false };
                (usual(key, modifiers).as_ref() == Some(command)).then_some(Combination { modifiers, key })
            })
        })
    })
}

fn usual(key: Key, modifiers: Modifiers) -> Option<Command> {
    use Key::*;

    let Modifiers { ctrl, shift, alt, .. } = modifiers;
    // Ctrl and Alt together is AltGr, which types characters.
    Some(match (ctrl, shift, alt, key) {
        (true, false, false, Char('t')) => Command::NewTab,
        (true, true, false, Char('t')) => Command::ReopenTab,
        (true, true, false, Char('k')) => Command::DuplicateTab(None),
        (true, true, false, Char('d')) => Command::AddToSplit(Side::Right),
        (true, false, false, Char('n')) => Command::NewWindow,
        (true, true, false, Char('n')) => Command::NewPrivateWindow,
        (true, false, false, Char('w') | Function(4)) => Command::CloseActiveTab,
        (true, false, false, Char('m')) => Command::ToggleMute(None),
        (true, false, false, Char('l')) | (false, false, true, Char('d')) => Command::FocusAddress,
        (true, true, false, Char('l')) => Command::ToggleSidebar,
        (false, false, false, Function(6)) => Command::FocusAddress,
        (true, false, false, Tab) => Command::NextRecentTab { backwards: false },
        (true, true, false, Tab) => Command::NextRecentTab { backwards: true },
        (true, false, false, PageDown) => Command::NextTab,
        (true, false, false, PageUp) => Command::PreviousTab,
        (true, true, false, PageUp) => Command::MoveActiveTab { backwards: true },
        (true, true, false, PageDown) => Command::MoveActiveTab { backwards: false },
        (true, false, false, Char(digit @ '1'..='8')) => {
            Command::SelectTabAt(digit as usize - '1' as usize)
        }
        (true, false, false, Char('9')) => Command::SelectLastTab,
        (false, false, true, Char(digit @ '1'..='8')) => {
            Command::SelectSpaceAt(digit as usize - '1' as usize)
        }
        // No keyboard types a character with these.
        (true, false, true, Left) => Command::SelectNextSpace { backwards: true },
        (true, false, true, Right) => Command::SelectNextSpace { backwards: false },
        (true, true, false, Char('c')) => Command::CopyAddress { markdown: false },
        (true, false, false, Char('r')) | (false, false, false, Function(5)) => Command::Reload,
        (true, true, false, Char('r')) | (true, false, false, Function(5)) => Command::ReloadWithoutCache,
        (false, false, true, Left) => Command::Back,
        (false, false, true, Right) => Command::Forward,
        (false, false, false, Function(11)) => Command::ToggleFullscreen,
        (false, false, false, Function(12)) | (true, true, false, Char('i')) => Command::ShowDeveloperTools,
        (true, false, false, Char('d')) => Command::ToggleBookmark,
        (true, true, false, Char('o')) => Command::TogglePanel(Panel::Bookmarks),
        (true, true, false, Char('b')) => Command::ToggleBookmarksBar,
        (true, false, false, Char('h')) => Command::TogglePanel(Panel::History),
        (true, false, false, Char('j')) => Command::TogglePanel(Panel::Downloads),
        (true, false, false, Char(',')) => Command::TogglePanel(Panel::Settings),
        #[cfg(not(windows))]
        (true, false, false, Char('f')) => Command::ShowFind,
        #[cfg(not(windows))]
        (true, false, false, Char('g')) | (false, false, false, Function(3)) => {
            Command::FindAgain { backwards: false }
        }
        #[cfg(not(windows))]
        (true, true, false, Char('g')) | (false, true, false, Function(3)) => {
            Command::FindAgain { backwards: true }
        }
        (true, _, false, Char('+' | '=')) => Command::ZoomIn,
        (true, false, false, Char('-')) => Command::ZoomOut,
        (true, false, false, Char('0')) => Command::ZoomReset,
        // WebView2 prints by itself.
        (true, false, false, Char('p')) if cfg!(target_os = "linux") => Command::Print,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTRL: Modifiers = Modifiers { ctrl: true, shift: false, alt: false, cmd: false };

    #[test]
    fn tells_the_usual_keys() {
        let keys = |command| usual_keys(&command).map(|keys| keys.to_string());
        assert_eq!(keys(Command::CloseActiveTab).as_deref(), Some("Ctrl+W"));
        assert_eq!(keys(Command::FocusAddress).as_deref(), Some("Ctrl+L"));
        assert_eq!(keys(Command::AddToSplit(Side::Right)).as_deref(), Some("Ctrl+Shift+D"));
        assert_eq!(keys(Command::SelectNextSpace { backwards: true }).as_deref(), Some("Ctrl+Alt+Left"));
        assert_eq!(keys(Command::Undo), None);
    }

    #[test]
    #[cfg(windows)]
    fn knows_which_shortcuts_the_user_has_removed() {
        let folder = std::env::temp_dir().join(format!("alp-shortcuts-removed-{}", std::process::id()));
        let mut shortcuts = crate::shortcuts::Shortcuts::open(&folder);
        let reload = [(Key::Char('r'), CTRL), (Key::Function(5), Modifiers::default())];
        let removed = || reload.map(|(key, modifiers)| is_removed(key, modifiers));
        assert_eq!(removed(), [false, false]);
        shortcuts.set("reload", "", false).unwrap();
        assert_eq!(removed(), [true, true]);
        // One of them does something else now.
        shortcuts.set("history", "F5", false).unwrap();
        assert_eq!(removed(), [true, false]);
        // WebView2 finds and prints by itself.
        assert!(!is_removed(Key::Char('f'), CTRL) && !is_removed(Key::Char('p'), CTRL));
        shortcuts.reset("reload", false).unwrap();
        shortcuts.reset("history", false).unwrap();
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn altgr_and_text_editing_keys_are_not_shortcuts() {
        assert_eq!(shortcut(Key::Char('l'), Modifiers { alt: true, ..CTRL }), None);
        assert_eq!(shortcut(Key::Left, CTRL), None);
        assert_eq!(shortcut(Key::Char('c'), CTRL), None);
        assert_eq!(shortcut(Key::Char('t'), Modifiers::default()), None);
    }

    #[test]
    fn shift_moves_the_tab_instead_of_switching() {
        let shift = Modifiers { shift: true, ..CTRL };
        assert_eq!(shortcut(Key::PageUp, CTRL), Some(Command::PreviousTab));
        assert_eq!(shortcut(Key::PageUp, shift), Some(Command::MoveActiveTab { backwards: true }));
        assert_eq!(shortcut(Key::PageDown, shift), Some(Command::MoveActiveTab { backwards: false }));
    }

    #[test]
    fn number_keys_select_tabs_from_zero() {
        assert_eq!(shortcut(Key::Char('1'), CTRL), Some(Command::SelectTabAt(0)));
        assert_eq!(shortcut(Key::Char('8'), CTRL), Some(Command::SelectTabAt(7)));
        assert_eq!(shortcut(Key::Char('9'), CTRL), Some(Command::SelectLastTab));
    }
}
