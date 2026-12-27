// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The bookmarks, kept in the browser profile.

use std::{
    collections::{HashMap, HashSet},
    io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::{
    address::without_password,
    profile::{lock, read_json, replace_file},
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
}

pub struct Bookmarks {
    path: PathBuf,
    /// In the order in which they were added.
    list: Vec<Bookmark>,
    lost: bool,
}

impl Bookmarks {
    pub fn open(folder: &Path) -> Self {
        let path = folder.join("bookmarks.json");
        let list = read_json(&path).unwrap_or_else(|error| {
            eprintln!("alp: cannot read the bookmarks: {error}");
            None
        });
        Self { path, lost: list.is_none(), list: list.unwrap_or_default() }
    }

    /// Whether the file was damaged or missing at the start, so that it did not tell what the user has deleted.
    pub fn is_lost(&self) -> bool {
        self.lost
    }

    pub fn list(&self) -> &[Bookmark] {
        &self.list
    }

    pub fn contains(&self, url: &str) -> bool {
        self.list.iter().any(|bookmark| bookmark.url == url)
    }

    pub fn add(&mut self, bookmark: Bookmark) -> io::Result<()> {
        self.change(|list| {
            if list.iter().all(|other| other.url != bookmark.url) {
                list.push(bookmark);
            }
        })
    }

    /// Takes over what another running Alp has changed. Returns whether it has.
    pub fn reload(&mut self) -> io::Result<bool> {
        // Without bookmarks, there is no file. A damaged one tells nothing.
        let Some(list) = read_json(&self.path)? else { return Ok(false) };
        let changed = list != self.list;
        self.list = list;
        Ok(changed)
    }

    /// Adds bookmarks from a file of another browser. Returns how many Alp can open, and how many of these
    /// were new.
    pub fn import(&mut self, bookmarks: Vec<Bookmark>) -> io::Result<(usize, usize)> {
        let (mut usable, mut added) = (0, 0);
        self.change(|list| {
            let before = list.len();
            usable = add_usable(list, bookmarks);
            added = list.len() - before;
        })?;
        Ok((usable, added))
    }

    /// Takes over titles by address from another device. Those without one are deleted.
    pub fn take_over(&mut self, mut changes: HashMap<String, Option<String>>) -> io::Result<()> {
        self.change(|list| {
            list.retain_mut(|bookmark| match changes.remove(&bookmark.url) {
                Some(Some(title)) => {
                    bookmark.title = title_or_address(&title, &bookmark.url);
                    true
                }
                Some(None) => false,
                None => true,
            });
            let new = changes.into_iter().filter_map(|(url, title)| Some(Bookmark { title: title?, url }));
            let mut new: Vec<_> = new.collect();
            new.sort_by(|a, b| a.url.cmp(&b.url));
            add_usable(list, new);
        })
    }

    /// The file with bookmarks that all browsers can import.
    pub fn to_html(&self) -> String {
        let mut html = "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n\
                        <META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n\
                        <TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n"
            .to_owned();
        for Bookmark { title, url } in &self.list {
            html += &format!("    <DT><A HREF=\"{}\">{}</A>\n", escape(url), escape(title));
        }
        html + "</DL><p>\n"
    }

    /// Gives a bookmark another title, or its address if there is none.
    pub fn rename(&mut self, url: &str, title: &str) -> io::Result<()> {
        self.change(|list| {
            if let Some(bookmark) = list.iter_mut().find(|bookmark| bookmark.url == url) {
                bookmark.title = title_or_address(title, url);
            }
        })
    }

    pub fn remove(&mut self, url: &str) -> io::Result<()> {
        self.change(|list| list.retain(|bookmark| bookmark.url != url))
    }

    /// Starts from the file, which another running Alp may have changed.
    fn change(&mut self, change: impl FnOnce(&mut Vec<Bookmark>)) -> io::Result<()> {
        let _lock = lock(&self.path)?;
        let mut list = read_json(&self.path)?.unwrap_or_else(|| self.list.clone());
        change(&mut list);
        replace_file(&self.path, &serde_json::to_vec_pretty(&list)?)?;
        self.list = list;
        Ok(())
    }
}

/// Adds those that Alp can open and that are new. Returns how many it can open.
fn add_usable(list: &mut Vec<Bookmark>, bookmarks: Vec<Bookmark>) -> usize {
    let mut usable = 0;
    let mut known: HashSet<String> = list.iter().map(|bookmark| bookmark.url.clone()).collect();
    for Bookmark { title, url } in bookmarks {
        // Other browsers also keep scripts and pages of their own as bookmarks. Windows would log in to the server
        // of a file.
        let is_usable = |url: &Url| match url.scheme() {
            "http" | "https" => true,
            "file" => url.host().is_none(),
            _ => false,
        };
        let url = Url::parse(&url).ok().filter(is_usable);
        let Some(url) = url.map(|url| without_password(url.as_str()).into_owned()) else { continue };
        usable += 1;
        if known.insert(url.clone()) {
            list.push(Bookmark { title: title_or_address(&title, &url), url });
        }
    }
    usable
}

/// The title in one line.
fn title_or_address(title: &str, url: &str) -> String {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() { url.to_owned() } else { title }
}

/// Makes text safe to use in HTML.
pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn takes_over_what_another_device_has_changed() {
        let folder = std::env::temp_dir().join(format!("alp-bookmarks-taken-{}", std::process::id()));
        let mut bookmarks = Bookmarks::open(&folder);
        for (title, url) in [("A", "https://a.test/"), ("B", "https://b.test/"), ("C", "https://c.test/")] {
            bookmarks.add(Bookmark { title: title.into(), url: url.into() }).unwrap();
        }
        let changes = [
            ("https://a.test/", Some(" New\nname ")),
            ("https://b.test/", None),
            ("https://d.test/", Some("")),
            ("javascript:alert()", Some("Script")),
            ("https://gone.test/", None),
        ];
        let changes = changes.map(|(url, title)| (url.to_owned(), title.map(str::to_owned)));
        bookmarks.take_over(HashMap::from(changes)).unwrap();
        let titles: Vec<_> = bookmarks.list().iter().map(|bookmark| &*bookmark.title).collect();
        assert_eq!(titles, ["New name", "C", "https://d.test/"]);
        fs::remove_dir_all(folder).unwrap();
    }

    fn bookmark(name: &str) -> Bookmark {
        Bookmark { title: name.into(), url: format!("https://{name}.test/") }
    }

    #[test]
    fn imports_each_page_once_and_exports_safe_html() {
        let folder = std::env::temp_dir().join(format!("alp-import-{}", std::process::id()));
        let mut bookmarks = Bookmarks::open(&folder);
        bookmarks.add(bookmark("a")).unwrap();
        let new = |title: &str, url: &str| Bookmark { title: title.into(), url: url.into() };
        let file = vec![
            new("Again", "https://a.test"),
            new(" B <b>\n &  c ", "https://b.test/?x=\"1\"&y=2"),
            new("", "http://c.test/"),
            new("C", "http://c.test/"),
            new("Login", "https://user:secret@a.test/"),
            new("Script", "javascript:alert(1)"),
            new("Settings", "chrome://settings"),
            new("Server", "file://server/share/page.html"),
            new("Broken", "no address"),
        ];
        assert_eq!(bookmarks.import(file).unwrap(), (5, 2));
        assert_eq!(bookmarks.import(vec![new("Settings", "chrome://settings")]).unwrap(), (0, 0));
        let titles: Vec<&str> = bookmarks.list().iter().map(|bookmark| &*bookmark.title).collect();
        assert_eq!(titles, ["a", "B <b> & c", "http://c.test/"]);
        let html = bookmarks.to_html();
        assert!(html.contains("<A HREF=\"https://b.test/?x=%221%22&amp;y=2\">B &lt;b&gt; &amp; c</A>"), "{html}");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn keeps_changes_of_another_window_and_a_copy_of_a_damaged_file() {
        let folder = std::env::temp_dir().join(format!("alp-bookmarks-{}", std::process::id()));
        let mut one = Bookmarks::open(&folder);
        let mut two = Bookmarks::open(&folder);
        one.add(bookmark("a")).unwrap();
        two.add(bookmark("b")).unwrap();
        one.add(bookmark("b")).unwrap();
        assert_eq!(one.list(), [bookmark("a"), bookmark("b")]);
        one.remove("https://a.test/").unwrap();
        assert_eq!(Bookmarks::open(&folder).list(), [bookmark("b")]);
        assert!(two.reload().unwrap());
        assert_eq!(two.list(), [bookmark("b")]);
        assert!(!two.reload().unwrap());

        two.rename("https://b.test/", " My\n page ").unwrap();
        // The other window has removed this one.
        two.rename("https://a.test/", "Gone").unwrap();
        let renamed = Bookmark { title: "My page".into(), ..bookmark("b") };
        assert_eq!(Bookmarks::open(&folder).list(), [renamed]);
        two.rename("https://b.test/", " ").unwrap();
        assert_eq!(two.list()[0].title, "https://b.test/");

        let file = folder.join("bookmarks.json");
        fs::write(&file, "[{").unwrap();
        assert!(Bookmarks::open(&folder).is_lost());
        assert!(!one.reload().unwrap());
        one.add(bookmark("c")).unwrap();
        assert_eq!(fs::read_to_string(folder.join("bookmarks.json.damaged")).unwrap(), "[{");
        assert_eq!(Bookmarks::open(&folder).list(), [bookmark("b"), bookmark("c")]);
        // The user may have deleted all of them.
        fs::write(&file, "[]").unwrap();
        assert!(!Bookmarks::open(&folder).is_lost());
        fs::remove_dir_all(folder).unwrap();
    }
}
