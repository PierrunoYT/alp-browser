// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The menu bar, which has the keyboard shortcuts on macOS.

use std::cell::RefCell;

use muda::{
    Menu, MenuId, MenuItem, PredefinedMenuItem, Submenu,
    accelerator::{Accelerator, Code, Key, KeyAccelerator, Modifiers},
};
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;
use objc2_foundation::ns_string;

use crate::{
    Command, Panel, Side,
    shortcuts::{self, Combination},
};

/// Leaves only the shortcut of the second "Zoom In".
pub fn hide_second_zoom_in(mtm: MainThreadMarker) {
    let Some(menu) = NSApplication::sharedApplication(mtm).mainMenu() else { return };
    for item in menu.itemArray().iter().filter_map(|item| item.submenu()).flat_map(|menu| menu.itemArray()) {
        if item.keyEquivalent().isEqualToString(ns_string!("=")) {
            item.setHidden(true);
            item.setAllowsKeyEquivalentWhenHidden(true);
        }
    }
}

/// The combination for a command, unless the user has changed that.
pub fn usual_keys(command: &Command) -> Option<Combination> {
    USUAL_KEYS.with_borrow(|usual| usual.iter().find(|(_, other)| other == command).map(|(keys, _)| *keys))
}

fn combination(modifiers: Modifiers, code: Code) -> Option<Combination> {
    let name = code.to_string();
    let key = match code {
        Code::Tab => shortcuts::Key::Tab,
        Code::ArrowLeft => shortcuts::Key::Left,
        Code::ArrowRight => shortcuts::Key::Right,
        Code::PageUp => shortcuts::Key::PageUp,
        Code::PageDown => shortcuts::Key::PageDown,
        Code::Comma => shortcuts::Key::Char(','),
        Code::BracketLeft => shortcuts::Key::Char('['),
        Code::BracketRight => shortcuts::Key::Char(']'),
        _ => {
            let char = name.strip_prefix("Key").or_else(|| name.strip_prefix("Digit"))?.chars().next()?;
            shortcuts::Key::Char(char.to_ascii_lowercase())
        }
    };
    let modifiers = shortcuts::Modifiers {
        ctrl: modifiers.contains(Modifiers::CONTROL),
        shift: modifiers.contains(Modifiers::SHIFT),
        alt: modifiers.contains(Modifiers::ALT),
        cmd: modifiers.contains(Modifiers::META),
    };
    Some(Combination { modifiers, key })
}

fn accelerator(keys: Combination) -> Option<Accelerator> {
    let code = match keys.key {
        shortcuts::Key::Tab => Code::Tab,
        shortcuts::Key::Left => Code::ArrowLeft,
        shortcuts::Key::Right => Code::ArrowRight,
        shortcuts::Key::PageUp => Code::PageUp,
        shortcuts::Key::PageDown => Code::PageDown,
        shortcuts::Key::Char(',') => Code::Comma,
        shortcuts::Key::Char(char @ '0'..='9') => format!("Digit{char}").parse().ok()?,
        shortcuts::Key::Char(char) => format!("Key{}", char.to_ascii_uppercase()).parse().ok()?,
        shortcuts::Key::Function(number) => format!("F{number}").parse().ok()?,
    };
    let shortcuts::Modifiers { ctrl, shift, alt, cmd } = keys.modifiers;
    let held = [(ctrl, Modifiers::CONTROL), (shift, Modifiers::SHIFT), (alt, Modifiers::ALT), (cmd, Modifiers::META)];
    let modifiers = held.into_iter().filter(|(held, _)| *held).fold(Modifiers::empty(), |all, (_, one)| all | one);
    Some(Accelerator::new(modifiers, code))
}

thread_local! {
    /// The combinations of the menu bar without the shortcuts of the user.
    static USUAL_KEYS: RefCell<Vec<(Combination, Command)>> = const { RefCell::new(Vec::new()) };
}

/// Also needed for copy and paste, which macOS only offers through an Edit menu.
pub fn menu(commands: &mut Vec<(MenuId, Command)>) -> muda::Result<Menu> {
    USUAL_KEYS.take();
    // Those that have no entry of their own get one at the end.
    let own = RefCell::new(shortcuts::own());
    let mut item = |text: &str, modifiers: Modifiers, code: Code, command: Command| {
        let usual = combination(modifiers, code);
        let mut keys = Some(Accelerator::new(modifiers, code));
        if let Some(usual) = usual {
            USUAL_KEYS.with_borrow_mut(|all| all.push((usual, command.clone())));
            if shortcuts::resolve(usual, Some(command.clone())).as_ref() != Some(&command) {
                keys = None;
            }
        }
        own.borrow_mut().retain(|(chosen, other)| {
            let is_this = *other == command;
            if is_this {
                keys = accelerator(*chosen);
            }
            !is_this
        });
        let item = MenuItem::new(text, true, keys);
        commands.push((item.id().clone(), command));
        item
    };
    let separator = PredefinedMenuItem::separator;
    let cmd = Modifiers::META;

    let app = Submenu::with_items(
        "Alp",
        true,
        &[
            &PredefinedMenuItem::about(None, None),
            &separator(),
            &item("Settings…", cmd, Code::Comma, Command::TogglePanel(Panel::Settings)),
            &separator(),
            &PredefinedMenuItem::hide(None),
            &PredefinedMenuItem::hide_others(None),
            &PredefinedMenuItem::show_all(None),
            &separator(),
            &item("Quit Alp", cmd, Code::KeyQ, Command::Quit),
        ],
    )?;
    let file = Submenu::with_items(
        "File",
        true,
        &[
            &item("New Tab", cmd, Code::KeyT, Command::NewTab),
            &item("New Window", cmd, Code::KeyN, Command::NewWindow),
            &item("New Private Window", cmd | Modifiers::SHIFT, Code::KeyN, Command::NewPrivateWindow),
            &item("Open Location…", cmd, Code::KeyL, Command::FocusAddress),
            &item(
                "Reopen Closed Tab",
                cmd | Modifiers::SHIFT,
                Code::KeyT,
                Command::ReopenTab,
            ),
            &item("Duplicate Tab", cmd | Modifiers::SHIFT, Code::KeyK, Command::DuplicateTab(None)),
            &item("Split View…", cmd | Modifiers::SHIFT, Code::KeyD, Command::AddToSplit(Side::Right)),
            &separator(),
            &item("Close Tab", cmd, Code::KeyW, Command::CloseActiveTab),
            &separator(),
            &item("Print…", cmd, Code::KeyP, Command::Print),
        ],
    )?;
    let edit = Submenu::with_items(
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(None),
            &PredefinedMenuItem::redo(None),
            &separator(),
            &PredefinedMenuItem::cut(None),
            &PredefinedMenuItem::copy(None),
            &PredefinedMenuItem::paste(None),
            &PredefinedMenuItem::select_all(None),
            &separator(),
            &item(
                "Copy Address",
                cmd | Modifiers::SHIFT,
                Code::KeyC,
                Command::CopyAddress { markdown: false },
            ),
            &item(
                "Copy Address as Markdown",
                cmd | Modifiers::SHIFT | Modifiers::ALT,
                Code::KeyC,
                Command::CopyAddress { markdown: true },
            ),
            &separator(),
            &item("Find…", cmd, Code::KeyF, Command::ShowFind),
            &item("Find Next", cmd, Code::KeyG, Command::FindAgain { backwards: false }),
            &item(
                "Find Previous",
                cmd | Modifiers::SHIFT,
                Code::KeyG,
                Command::FindAgain { backwards: true },
            ),
        ],
    )?;
    // The plus key is somewhere else on every keyboard.
    let zoom_in = item("Zoom In", cmd, Code::Equal, Command::ZoomIn);
    zoom_in.set_key_accelerator(Some(KeyAccelerator::new(cmd, Key::Character("+".into()))))?;
    // On keyboards with both on one key, users do not press Shift. `hide_second_zoom_in` hides this.
    let second_zoom_in = item("Zoom In", cmd, Code::Equal, Command::ZoomIn);
    second_zoom_in.set_key_accelerator(Some(KeyAccelerator::new(cmd, Key::Character("=".into()))))?;
    let view = Submenu::with_items(
        "View",
        true,
        &[
            &item("Reload Page", cmd, Code::KeyR, Command::Reload),
            &item(
                "Reload Without Cache",
                cmd | Modifiers::SHIFT,
                Code::KeyR,
                Command::ReloadWithoutCache,
            ),
            &item("Developer Tools", cmd | Modifiers::ALT, Code::KeyI, Command::ShowDeveloperTools),
            &separator(),
            &item("Show or Hide Sidebar", cmd | Modifiers::SHIFT, Code::KeyL, Command::ToggleSidebar),
            &separator(),
            &item("Actual Size", cmd, Code::Digit0, Command::ZoomReset),
            &zoom_in,
            &second_zoom_in,
            &item("Zoom Out", cmd, Code::Minus, Command::ZoomOut),
            &separator(),
            &PredefinedMenuItem::fullscreen(None),
        ],
    )?;
    let history = Submenu::with_items(
        "History",
        true,
        &[
            &item("Back", cmd, Code::BracketLeft, Command::Back),
            &item("Forward", cmd, Code::BracketRight, Command::Forward),
            &separator(),
            &item("Show History", cmd, Code::KeyY, Command::TogglePanel(Panel::History)),
            &item(
                "Show Downloads",
                cmd | Modifiers::ALT,
                Code::KeyL,
                Command::TogglePanel(Panel::Downloads),
            ),
        ],
    )?;
    let bookmarks = Submenu::with_items(
        "Bookmarks",
        true,
        &[
            &item("Bookmark This Page", cmd, Code::KeyD, Command::ToggleBookmark),
            &item(
                "Show Bookmarks",
                cmd | Modifiers::ALT,
                Code::KeyB,
                Command::TogglePanel(Panel::Bookmarks),
            ),
            &item(
                "Show or Hide Bookmarks Bar",
                cmd | Modifiers::SHIFT,
                Code::KeyB,
                Command::ToggleBookmarksBar,
            ),
        ],
    )?;
    let window = Submenu::with_items(
        "Window",
        true,
        &[
            &PredefinedMenuItem::minimize(None),
            &separator(),
            &item("Next Tab", Modifiers::CONTROL, Code::Tab, Command::NextRecentTab { backwards: false }),
            &item(
                "Previous Tab",
                Modifiers::CONTROL | Modifiers::SHIFT,
                Code::Tab,
                Command::NextRecentTab { backwards: true },
            ),
            &item("Mute or Unmute Tab", Modifiers::CONTROL, Code::KeyM, Command::ToggleMute(None)),
            &item(
                "Move Tab Right",
                Modifiers::CONTROL | Modifiers::SHIFT,
                Code::PageDown,
                Command::MoveActiveTab { backwards: false },
            ),
            &item(
                "Move Tab Left",
                Modifiers::CONTROL | Modifiers::SHIFT,
                Code::PageUp,
                Command::MoveActiveTab { backwards: true },
            ),
            &separator(),
            &item(
                "Next Space",
                cmd | Modifiers::ALT,
                Code::ArrowRight,
                Command::SelectNextSpace { backwards: false },
            ),
            &item(
                "Previous Space",
                cmd | Modifiers::ALT,
                Code::ArrowLeft,
                Command::SelectNextSpace { backwards: true },
            ),
            &separator(),
        ],
    )?;
    let digits = [
        Code::Digit1,
        Code::Digit2,
        Code::Digit3,
        Code::Digit4,
        Code::Digit5,
        Code::Digit6,
        Code::Digit7,
        Code::Digit8,
    ];
    for (index, code) in digits.into_iter().enumerate() {
        let text = format!("Go to Tab {}", index + 1);
        window.append(&item(&text, cmd, code, Command::SelectTabAt(index)))?;
    }
    window.append(&item("Go to Last Tab", cmd, Code::Digit9, Command::SelectLastTab))?;
    window.append(&separator())?;
    for (index, code) in digits.into_iter().enumerate() {
        let text = format!("Go to Space {}", index + 1);
        window.append(&item(&text, Modifiers::CONTROL, code, Command::SelectSpaceAt(index)))?;
    }

    let rest = own.take();
    if !rest.is_empty() {
        window.append(&separator())?;
    }
    for (keys, command) in rest {
        let action = shortcuts::actions().into_iter().find(|action| action.command == command);
        let item = MenuItem::new(action.map_or("", |action| action.title), true, accelerator(keys));
        commands.push((item.id().clone(), command));
        window.append(&item)?;
    }

    Menu::with_items(&[&app, &file, &edit, &view, &history, &bookmarks, &window])
}
