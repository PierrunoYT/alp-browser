// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The icons of websites. The last ones are kept in the browser profile, for tabs whose page is not loaded yet.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    rc::Rc,
    thread,
    time::{Duration, SystemTime},
};

use base64::{Engine, prelude::BASE64_STANDARD};
use serde::Serialize;

use crate::profile::replace_file_often;

/// Larger pictures are no icons, or would fill the memory of the toolbar.
pub const MAX_BYTES: usize = 64_000;
const MAX_SIDE: u32 = 128;
/// How many icons the profile keeps, and their size together.
const MAX_FILES: usize = 400;
const MAX_FOLDER: u64 = 4_000_000;
/// How often to look for too many, counted in new icons.
const TIDY_AFTER: u32 = 50;
/// How many sites to remember, also those without an icon.
const MAX_KNOWN: usize = 2000;
/// How many icons the toolbar and the command bar each keep.
const MAX_SENT: usize = 500;
/// After how long the date of an icon says again that it is in use.
const DATE_REST: Duration = Duration::from_secs(24 * 60 * 60);

pub struct Icon {
    /// The toolbar knows it by this number.
    pub id: u32,
    pub png: Vec<u8>,
}

/// Who gets icons to show.
#[derive(Clone, Copy)]
pub enum Receiver {
    Toolbar,
    CommandBar,
}

#[derive(Serialize)]
pub struct NewIcons {
    /// Their numbers and content, in Base64.
    icons: Vec<(u32, String)>,
    /// Whether to forget all others.
    anew: bool,
}

pub struct Icons {
    folder: PathBuf,
    /// The icons of a private window stay in memory.
    private: bool,
    /// By site. `None` for those that have no icon in the profile.
    known: RefCell<HashMap<String, Option<Rc<Icon>>>>,
    next_id: Cell<u32>,
    saved: Cell<u32>,
    /// What each `Receiver` has.
    sent: [RefCell<HashSet<u32>>; 2],
}

/// What shares an icon with this page, unless it is no website.
pub fn site(page: &str) -> Option<String> {
    let url = url::Url::parse(page).ok().filter(|url| matches!(url.scheme(), "http" | "https"))?;
    let host = url.host_str()?;
    Some(url.port().map_or_else(|| host.to_owned(), |port| format!("{host}:{port}")))
}

/// Whether this is a PNG file with the size of an icon. The website may have made it.
fn is_icon(png: &[u8]) -> bool {
    let number = |at: usize| png.get(at..at + 4).and_then(|bytes| Some(u32::from_be_bytes(bytes.try_into().ok()?)));
    let is_side = |side: Option<u32>| side.is_some_and(|side| (1..=MAX_SIDE).contains(&side));
    png.len() <= MAX_BYTES
        && png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
        && is_side(number(16))
        && is_side(number(20))
}

impl Icons {
    pub fn open(folder: &Path, private: bool) -> Self {
        let icons = Self {
            folder: folder.join("icons"),
            private,
            known: RefCell::default(),
            next_id: Cell::new(0),
            saved: Cell::new(0),
            sent: Default::default(),
        };
        icons.tidy();
        icons
    }

    /// Removes the icons in the background that nobody has needed for the longest time.
    fn tidy(&self) {
        if !self.private {
            let folder = self.folder.clone();
            thread::spawn(move || remove_old(&folder, MAX_FILES, MAX_FOLDER));
        }
    }

    fn file(&self, site: &str) -> Option<PathBuf> {
        let is_safe = |letter: char| letter.is_ascii_alphanumeric() || matches!(letter, '.' | '-');
        let name: String = site.chars().map(|letter| if is_safe(letter) { letter } else { '_' }).collect();
        // Windows does not allow some names alone, such as `con`.
        (!self.private).then(|| self.folder.join(format!("site-{name}.png")))
    }

    fn make(&self, png: Vec<u8>) -> Rc<Icon> {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        Rc::new(Icon { id, png })
    }

    /// The icon that this site had last.
    pub fn of(&self, site: &str) -> Option<Rc<Icon>> {
        if let Some(icon) = self.known.borrow().get(site) {
            return icon.clone();
        }
        let icon = self.read(site);
        self.remember(site, icon.clone());
        icon
    }

    fn read(&self, site: &str) -> Option<Rc<Icon>> {
        let file = self.file(site)?;
        let png = fs::read(&file).ok().filter(|png| is_icon(png))?;
        let modified = fs::metadata(&file).and_then(|file| file.modified());
        if modified.is_ok_and(|time| time.elapsed().is_ok_and(|age| age > DATE_REST)) {
            // It is still in use. Without this, it only goes earlier.
            let _ = fs::File::options().write(true).open(&file).and_then(|file| file.set_modified(SystemTime::now()));
        }
        Some(self.make(png))
    }

    fn remember(&self, site: &str, icon: Option<Rc<Icon>>) {
        let mut known = self.known.borrow_mut();
        if known.len() >= MAX_KNOWN {
            known.clear();
        }
        known.insert(site.to_owned(), icon);
    }

    /// Takes a picture that a page of this site has as its icon, unless it is none. With `keep`, the site has it from
    /// now on, also after the next start.
    pub fn add(&self, site: &str, png: Vec<u8>, keep: bool) -> Option<Rc<Icon>> {
        if !is_icon(&png) {
            return None;
        }
        if let Some(icon) = self.of(site).filter(|icon| icon.png == png) {
            return Some(icon);
        }
        let icon = self.make(png);
        if keep {
            self.keep(site, &icon);
        }
        Some(icon)
    }

    pub fn keep(&self, site: &str, icon: &Rc<Icon>) {
        self.remember(site, Some(icon.clone()));
        let Some(file) = self.file(site) else { return };
        if let Err(error) = replace_file_often(&file, &icon.png) {
            eprintln!("alp: cannot save the icon of a site: {error}");
        }
        self.saved.set(self.saved.get() + 1);
        if self.saved.get().is_multiple_of(TIDY_AFTER) {
            self.tidy();
        }
    }

    /// Forgets the icon of a site, whose name tells where the user has been.
    pub fn forget(&self, site: &str) -> io::Result<()> {
        self.known.borrow_mut().remove(site);
        self.file(site).map_or(Ok(()), |file| remove(&file))
    }

    /// Forgets the icons that were in use since this time. A private window deletes them, too, as it does with the
    /// history.
    pub fn clear_since(&self, since: SystemTime) -> io::Result<()> {
        self.known.borrow_mut().clear();
        for (modified, _, file) in files(&self.folder)? {
            if modified >= since {
                remove(&file)?;
            }
        }
        Ok(())
    }

    /// Those of the icons that the toolbar or the command bar does not have yet, or `None` if it has all.
    pub fn new_for(&self, receiver: Receiver, wanted: &[Rc<Icon>]) -> Option<NewIcons> {
        let mut sent = self.sent[receiver as usize].borrow_mut();
        let new = wanted.iter().filter(|icon| !sent.contains(&icon.id)).count();
        if new == 0 {
            return None;
        }
        let anew = sent.len() + new > MAX_SENT;
        if anew {
            sent.clear();
        }
        let icons = wanted.iter().filter(|icon| sent.insert(icon.id));
        let icons = icons.map(|icon| (icon.id, BASE64_STANDARD.encode(&icon.png))).collect();
        Some(NewIcons { icons, anew })
    }

    /// Notes that its page starts anew and has no icons.
    pub fn restarted(&self, receiver: Receiver) {
        self.sent[receiver as usize].borrow_mut().clear();
    }
}

fn remove(file: &Path) -> io::Result<()> {
    match fs::remove_file(file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// The files in this folder, with the time of the last change and the size.
fn files(folder: &Path) -> io::Result<Vec<(SystemTime, u64, PathBuf)>> {
    let entries = match fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    // Another running Alp may have removed one.
    let about = |entry: fs::DirEntry| {
        let file = entry.metadata().ok()?;
        Some((file.modified().ok()?, file.len(), entry.path()))
    };
    Ok(entries.flatten().filter_map(about).collect())
}

fn remove_old(folder: &Path, max_files: usize, max_size: u64) {
    let mut files = files(folder).unwrap_or_default();
    files.sort_by_key(|(modified, ..)| std::cmp::Reverse(*modified));
    let mut size = 0;
    for (index, (_, length, file)) in files.iter().enumerate() {
        size += length;
        if index >= max_files || size > max_size {
            let _ = remove(file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32, rest: &[u8]) -> Vec<u8> {
        [b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR", &width.to_be_bytes()[..], &height.to_be_bytes(), rest].concat()
    }

    #[test]
    fn accepts_only_small_png_files() {
        assert!(is_icon(&png(32, 32, b"")));
        assert!(!is_icon(&png(40_000, 40_000, b"")) && !is_icon(&png(32, 0, b"")));
        assert!(!is_icon(&png(32, 32, &[0; MAX_BYTES])));
        for other in [&b""[..], b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>", b"GIF89a", b"\x89PNG\r\n\x1a\n"] {
            assert!(!is_icon(other));
        }
    }

    #[test]
    fn tells_sites_apart() {
        assert_eq!(site("https://news.test/a?b#c").as_deref(), Some("news.test"));
        assert_eq!(site("http://localhost:3000/").as_deref(), Some("localhost:3000"));
        for page in [crate::START, "", "file:///a.html", "about:blank", "data:text/html,a"] {
            assert_eq!(site(page), None, "{page}");
        }
    }

    #[test]
    fn keeps_icons_for_the_next_start_except_private_ones() {
        let folder = std::env::temp_dir().join(format!("alp-icons-{}", std::process::id()));
        let icons = Icons::open(&folder, false);
        let (red, blue) = (png(16, 16, b"red"), png(16, 16, b"blue"));
        let first = icons.add("[::1]:8000", red.clone(), true).unwrap();
        assert_eq!(icons.add("[::1]:8000", red.clone(), true).unwrap().id, first.id);
        // One for a while, such as with the number of new messages.
        icons.add("[::1]:8000", blue.clone(), false).unwrap();
        assert!(icons.add("evil.test", b"<svg/>".to_vec(), true).is_none());
        let kept = |site: &str| Icons::open(&folder, false).of(site).map(|icon| icon.png.clone());
        assert_eq!((kept("[::1]:8000"), kept("evil.test")), (Some(red), None));

        let private = Icons::open(&folder, true);
        private.add("secret.test", blue.clone(), true).unwrap();
        assert!(private.of("secret.test").is_some() && private.of("[::1]:8000").is_none());
        assert_eq!(kept("secret.test"), None);

        icons.add("news.test", blue, true).unwrap();
        icons.forget("news.test").unwrap();
        assert!(kept("news.test").is_none() && icons.of("news.test").is_none());
        icons.clear_since(SystemTime::now() + Duration::from_secs(60)).unwrap();
        assert!(kept("[::1]:8000").is_some());
        private.clear_since(SystemTime::UNIX_EPOCH).unwrap();
        assert!(kept("[::1]:8000").is_none());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn removes_the_oldest_files_first() {
        let folder = std::env::temp_dir().join(format!("alp-old-icons-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        for age in 0..5 {
            fs::write(folder.join(age.to_string()), [0; 10]).unwrap();
            let file = fs::File::options().write(true).open(folder.join(age.to_string())).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(age * 60)).unwrap();
        }
        let left = || {
            let mut names: Vec<_> = fs::read_dir(&folder).unwrap().map(|file| file.unwrap().file_name()).collect();
            names.sort();
            names
        };
        remove_old(&folder, 4, 1000);
        assert_eq!(left(), ["0", "1", "2", "3"]);
        remove_old(&folder, 4, 25);
        assert_eq!(left(), ["0", "1"]);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn sends_each_icon_once() {
        let icons = Icons::open(Path::new(""), true);
        let make = |number: usize| icons.make(png(16, 16, &number.to_be_bytes()));
        let numbers = |new: Option<NewIcons>| {
            new.map(|new| (new.icons.iter().map(|(id, _)| *id).collect::<Vec<_>>(), new.anew))
        };
        let two = [make(0), make(1)];
        assert_eq!(numbers(icons.new_for(Receiver::Toolbar, &[two[0].clone(), two[0].clone()])), Some((vec![0], false)));
        assert_eq!(numbers(icons.new_for(Receiver::Toolbar, &two)), Some((vec![1], false)));
        assert_eq!(numbers(icons.new_for(Receiver::Toolbar, &two)), None);
        assert_eq!(numbers(icons.new_for(Receiver::CommandBar, &two)), Some((vec![0, 1], false)));
        let many: Vec<_> = (0..MAX_SENT - 1).map(make).collect();
        assert!(icons.new_for(Receiver::Toolbar, &many).is_some_and(|new| new.anew));
        // Those from before are gone there.
        assert!(icons.new_for(Receiver::Toolbar, &two[..1]).is_some());
        icons.restarted(Receiver::CommandBar);
        assert!(icons.new_for(Receiver::CommandBar, &two).is_some());
    }
}
