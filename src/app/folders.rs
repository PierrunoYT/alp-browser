// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Folders for pinned tabs.

use crate::{
    App,
    session::{self, Folder, FolderId},
    tab::TabId,
};

impl App {
    /// A folder that is gone does not give its number to another one, as closed tabs may still name it.
    pub fn take_folder_number(&mut self) -> FolderId {
        let id = self.next_folder;
        self.next_folder += 1;
        id
    }

    /// Pins tabs in a new folder and lets the user name that.
    pub fn add_folder(&mut self, tabs: &[TabId]) -> wry::Result<()> {
        let can_pin = |id: &TabId| self.position(*id).is_some_and(|index| self.tabs[index].save().is_some());
        let tabs: Vec<TabId> = tabs.iter().copied().filter(can_pin).collect();
        let Some(first) = tabs.first().and_then(|id| self.position(*id)) else { return Ok(()) };
        let space = if self.tabs[first].favorite { self.space } else { self.tabs[first].space };
        let id = self.take_folder_number();
        self.folders.push(Folder::new(id, space, "New folder".into(), None));
        for tab in tabs {
            if let Some(index) = self.position(tab) {
                self.bring_into(index, space)?;
                self.pin(index, false, Some(id))?;
            }
        }
        // Without the sidebar, no folder is there to name.
        if self.has_spaces() { self.ask_for_folder_name(id) } else { Ok(()) }
    }

    pub fn ask_for_folder_name(&mut self, id: FolderId) -> wry::Result<()> {
        self.focus_shell()?;
        self.call_shell("renameFolder", &id)
    }

    pub fn change_folder(&mut self, id: FolderId, change: impl FnOnce(&mut Folder)) -> wry::Result<()> {
        if let Some(folder) = self.folders.iter_mut().find(|folder| folder.id == id) {
            change(folder);
        }
        session::arrange_folders(&mut self.folders);
        self.render()
    }

    /// Whether a folder is that one, or somewhere inside of it.
    pub fn is_folder_inside(&self, id: FolderId, outer: FolderId) -> bool {
        let parent = |id: &FolderId| self.folders.iter().find(|folder| folder.id == *id)?.parent;
        std::iter::successors(Some(id), parent).any(|id| id == outer)
    }

    /// The names of a folder and of those around it.
    pub fn folder_path(&self, folder: &Folder) -> String {
        let parent = folder.parent.and_then(|id| self.folders.iter().find(|folder| folder.id == id));
        match parent {
            Some(parent) => format!("{} / {}", self.folder_path(parent), folder.name),
            None => folder.name.clone(),
        }
    }

    pub fn add_folder_inside(&mut self, parent: FolderId) -> wry::Result<()> {
        let Some(outer) = self.folders.iter_mut().find(|folder| folder.id == parent) else { return Ok(()) };
        outer.open = true;
        let space = outer.space;
        let id = self.take_folder_number();
        self.folders.push(Folder::new(id, space, "New folder".into(), Some(parent)));
        session::arrange_folders(&mut self.folders);
        self.render()?;
        self.ask_for_folder_name(id)
    }

    pub fn move_folder(&mut self, id: FolderId, parent: Option<FolderId>) -> wry::Result<()> {
        if parent.is_some_and(|parent| self.is_folder_inside(parent, id)) {
            return Ok(());
        }
        self.change_folder(id, |folder| folder.parent = parent)
    }
}
