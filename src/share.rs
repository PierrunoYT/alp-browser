// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Spaces, folders and split views as a link for somebody else. The page there lists the tabs, and Alp can add them. The
//! tabs themselves are in the part of the address that browsers send to no server, so that nobody else gets them.

use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};

use crate::{
    App, address,
    session::{self, Folder, FolderId, SavedTab, Space, SpaceId},
    split::{self, Split},
    unix_time,
};

/// The page that reads the rest of the link. Its script knows the names in `Shared`, `Item` and `Link`.
const START: &str = "https://alpbrowser.com/share/#";
/// More could make Alp slow. The text comes from somebody else.
const MAX_TABS: usize = 500;
/// How deep folders can be in each other.
const MAX_DEPTH: usize = 20;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Link {
    pub url: String,
    pub title: String,
    /// What the user calls it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub icon: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Item {
    Tab(Link),
    Folder { name: String, items: Vec<Item> },
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Shared {
    Space { look: Space, items: Vec<Item> },
    Folder { name: String, items: Vec<Item> },
    Split { tabs: Vec<Link>, stacked: bool, shares: Vec<f64> },
}

/// Whether the text is a link to something shared, so that Alp adds that in place of opening the page.
pub fn is_shared(input: &str) -> bool {
    input.trim_start().starts_with(START)
}

fn write(shared: &Shared) -> String {
    let json = serde_json::to_vec(shared).expect("it is serializable");
    format!("{START}{}", BASE64_URL_SAFE_NO_PAD.encode(json))
}

fn read(input: &str) -> Option<Shared> {
    // Other programs may have put it into several lines.
    let text: String = input.trim().strip_prefix(START)?.split_whitespace().collect();
    let shared = serde_json::from_slice(&BASE64_URL_SAFE_NO_PAD.decode(text).ok()?).ok()?;
    has_right_size(&shared).then_some(shared)
}

fn has_right_size(shared: &Shared) -> bool {
    match shared {
        Shared::Space { items, .. } | Shared::Folder { items, .. } => count(items) <= MAX_TABS,
        Shared::Split { tabs, .. } => (2..=split::MAX_TABS).contains(&tabs.len()),
    }
}

/// The address of a website as Alp keeps it, or `None` for others. These could be files on this computer, or pages of
/// another browser.
fn website(text: &str) -> Option<String> {
    let url = url::Url::parse(text).ok().filter(|url| matches!(url.scheme(), "http" | "https"))?;
    Some(address::without_password(url.as_str()).into_owned())
}

/// The number of tabs and folders.
fn count(items: &[Item]) -> usize {
    let of = |item: &Item| if let Item::Folder { items, .. } = item { 1 + count(items) } else { 1 };
    items.iter().map(of).sum()
}

/// What others get to know of a tab. Returns `None` if it shows no website.
fn link(tab: SavedTab) -> Option<Link> {
    let SavedTab { url, title, name, icon, pinned, home, .. } = tab;
    // What the user has pinned, and not where they went from there, which the title would tell.
    let is_away = home.as_ref().is_some_and(|home| *home != url);
    let url = website(&home.unwrap_or(url))?;
    let title = if is_away { url::Url::parse(&url).ok()?.host_str()?.to_owned() } else { title };
    Some(Link { url, title, name, icon, pinned })
}

impl App {
    fn link(&self, index: usize) -> Option<Link> {
        let link = link(self.tabs[index].save()?)?;
        Some(Link { url: self.to_copy(&link.url).into_owned(), ..link })
    }

    /// The folders and tabs in a folder, or in the space itself.
    fn items_of(&self, space: SpaceId, folder: Option<FolderId>) -> Vec<Item> {
        let mut items = Vec::new();
        for inside in self.folders.iter().filter(|inside| (inside.space, inside.parent) == (space, folder)) {
            items.push(Item::Folder { name: inside.name.clone(), items: self.items_of(space, Some(inside.id)) });
        }
        let is_here = |index: &usize| {
            let tab = &self.tabs[*index];
            !tab.favorite && tab.peek_of.is_none() && (tab.space, tab.folder) == (space, folder)
        };
        items.extend((0..self.tabs.len()).filter(is_here).filter_map(|index| self.link(index)).map(Item::Tab));
        items
    }

    fn copy_shared(&self, shared: &Shared, empty: bool) -> wry::Result<()> {
        if empty {
            return self.notify("There are no pages to share");
        }
        if !has_right_size(shared) {
            return self.notify(&format!("This is too much to share. The most are {MAX_TABS} tabs and folders."));
        }
        self.copy(&write(shared), "a link to share. It contains the addresses and titles of the tabs")
    }

    pub fn share_space(&self) -> wry::Result<()> {
        let Some(space) = self.spaces.iter().find(|space| space.id == self.space) else { return Ok(()) };
        let items = self.items_of(space.id, None);
        let look = Space { id: 0, key: String::new(), own_logins: false, had_logins: false, ..space.clone() };
        let empty = items.is_empty();
        self.copy_shared(&Shared::Space { look, items }, empty)
    }

    pub fn share_folder(&self, id: FolderId) -> wry::Result<()> {
        let Some(folder) = self.folders.iter().find(|folder| folder.id == id) else { return Ok(()) };
        let items = self.items_of(folder.space, Some(id));
        let empty = items.is_empty();
        self.copy_shared(&Shared::Folder { name: folder.name.clone(), items }, empty)
    }

    pub fn share_split(&self) -> wry::Result<()> {
        let Some(split) = self.shown_split(self.split_base()) else { return Ok(()) };
        let pages = split.tabs.iter().zip(&split.shares).filter_map(|(id, share)| {
            Some((self.link(self.position(*id)?)?, *share))
        });
        let (tabs, shares): (Vec<Link>, Vec<f64>) = pages.unzip();
        let empty = tabs.len() < 2;
        self.copy_shared(&Shared::Split { tabs, stacked: split.stacked, shares }, empty)
    }

    /// Adds what somebody has shared. Its pages only load when the user looks at them.
    pub fn open_shared(&mut self, input: &str) -> wry::Result<()> {
        if self.small {
            return self.notify("Paste this into a large window");
        }
        let Some(shared) = read(input) else {
            return self.notify("This link is damaged. Copy all of it once more.");
        };
        if !matches!(shared, Shared::Split { .. }) && !self.require_sidebar()? {
            return Ok(());
        }
        match shared {
            Shared::Space { look, items } => {
                let id = self.take_space_number();
                let name = if look.name.trim().is_empty() { "Shared".into() } else { look.name.clone() };
                self.spaces.push(Space { id, key: String::new(), name, own_logins: false, had_logins: false, ..look });
                let count = self.add_items(items, id, None, false, 0);
                self.select_space(id)?;
                self.notify(&format!("Added a space. Tabs: {count}"))
            }
            Shared::Folder { name, items } => {
                let folder = vec![Item::Folder { name, items }];
                let count = self.add_items(folder, self.space, None, false, 0);
                self.render()?;
                self.notify(&format!("Added a folder. Tabs: {count}"))
            }
            Shared::Split { tabs, stacked, shares } => {
                let before = self.tabs.len();
                let items = tabs.into_iter().map(|link| Item::Tab(Link { pinned: false, ..link })).collect();
                self.add_items(items, self.space, None, false, 0);
                let ids: Vec<_> = self.tabs[before..].iter().map(|tab| tab.id).collect();
                if ids.is_empty() {
                    return self.notify("There are no pages that Alp can open");
                }
                if ids.len() > 1 {
                    self.splits.push(Split::new(ids, stacked, shares));
                }
                self.select(before)
            }
        }
    }

    /// Adds folders and tabs behind all others. Returns how many tabs these are.
    pub fn add_items(
        &mut self,
        items: Vec<Item>,
        space: SpaceId,
        folder: Option<FolderId>,
        favorite: bool,
        depth: usize,
    ) -> usize {
        let mut count = 0;
        for item in items {
            match item {
                Item::Tab(Link { url, title, name, icon, pinned }) => {
                    let Some(url) = website(&url) else { continue };
                    let tab = self.factory.restore(&SavedTab {
                        url,
                        title,
                        // Folders and favorites only hold pinned tabs.
                        pinned: pinned || favorite || folder.is_some(),
                        favorite,
                        home: None,
                        space,
                        folder,
                        used: unix_time(),
                        name,
                        icon,
                    });
                    self.tabs.push(tab);
                    count += 1;
                }
                Item::Folder { items, .. } if favorite || depth >= MAX_DEPTH => {
                    count += self.add_items(items, space, folder, favorite, depth + 1);
                }
                Item::Folder { name, items } => {
                    let id = self.take_folder_number();
                    // One among others would fill the sidebar.
                    self.folders.push(Folder { open: depth == 0, ..Folder::new(id, space, name, folder) });
                    count += self.add_items(items, space, Some(id), false, depth + 1);
                }
            }
        }
        if depth == 0 {
            session::arrange_folders(&mut self.folders);
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(url: &str) -> Item {
        Item::Tab(Link { url: url.into(), title: "Größe 🦊".into(), pinned: true, ..Link::default() })
    }

    #[test]
    fn reads_what_it_has_written() {
        let inner = Item::Folder { name: "In".into(), items: vec![tab("https://a.test/?a=1&b=2")] };
        let shared = Shared::Space { look: Space::new(0, "Work".into()), items: vec![inner, tab("https://b.test/")] };
        let text = write(&shared);
        assert!(is_shared(&text));
        assert_eq!(url::Url::parse(&text).unwrap().as_str(), text);
        assert!(!is_shared("https://alpbrowser.com/share/"));
        assert_eq!(read(&text), Some(shared));
        // A mail program may break lines.
        let (start, end) = text.split_at(40);
        assert!(read(&format!("  {start}\r\n {end}\n")).is_some());
        assert_eq!(read(&text[..text.len() - 3]), None);
    }

    #[test]
    fn tells_nothing_of_where_the_user_went_from_a_pinned_page() {
        let mut tab = SavedTab {
            url: "https://mail.test/letter".into(),
            title: "Secret letter".into(),
            pinned: true,
            favorite: false,
            home: Some("https://mail.test/".into()),
            space: 0,
            folder: None,
            used: 0,
            name: "Mail".into(),
            icon: String::new(),
        };
        let shared = link(tab.clone()).unwrap();
        assert_eq!((&*shared.url, &*shared.title, &*shared.name), ("https://mail.test/", "mail.test", "Mail"));
        tab.home = Some(tab.url.clone());
        assert_eq!(link(tab.clone()).unwrap().title, "Secret letter");
        (tab.url, tab.home) = (String::new(), None);
        assert_eq!(link(tab), None);
    }

    #[test]
    fn opens_only_websites_and_forgets_passwords() {
        assert_eq!(website("https://me:secret@a.test/b?c#d").as_deref(), Some("https://a.test/b?c#d"));
        assert_eq!(website("HTTP://a.test").as_deref(), Some("http://a.test/"));
        for text in ["https://not a url", "https://", "file:///a", "chrome://settings", "javascript:alert()", ""] {
            assert_eq!(website(text), None, "{text}");
        }
    }

    #[test]
    fn refuses_what_is_too_much_or_damaged() {
        let folder = |count| Shared::Folder { name: "F".into(), items: vec![tab("https://a.test/"); count] };
        assert!(read(&write(&folder(MAX_TABS))).is_some());
        assert_eq!(read(&write(&folder(MAX_TABS + 1))), None);
        let split = |count| Shared::Split { tabs: vec![Link::default(); count], stacked: true, shares: Vec::new() };
        assert!(read(&write(&split(2))).is_some());
        assert_eq!(read(&write(&split(1))), None);
        assert_eq!(read(&write(&split(split::MAX_TABS + 1))), None);
        for text in ["alp-share:", "alp-share:%%%", "alp-share:e30", "https://a.test/"] {
            assert_eq!(read(text), None, "{text}");
        }
    }
}
