// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Notes: surfaces on which the user puts texts, pictures and links. Each has its own file.

use std::{
    collections::HashMap,
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::{
    App, Panel,
    profile::{Search, lock, random_name, read_json, replace_file},
};

/// How long a window that closes waits for what the user has just written.
const PATIENCE: Duration = Duration::from_secs(1);
/// The same if a picture is on its way. Large ones take longer.
const PICTURE_PATIENCE: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    /// Also the name of its file.
    id: String,
    title: String,
    /// When the user changed it last, in seconds since 1970.
    changed: u64,
    items: Vec<Item>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Item {
    /// The place on the surface, in pixels.
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    #[serde(flatten)]
    content: Content,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Content {
    Text { text: String },
    /// As a `data:` address.
    Picture { picture: String },
    Link { title: String, url: String },
}

impl Note {
    fn new(title: String) -> io::Result<Self> {
        Ok(Self { id: random_name()?, title, changed: crate::unix_time(), items: Vec::new() })
    }

    /// What the list shows below the title.
    fn summary(&self) -> String {
        let texts = self.items.iter().map(|item| match &item.content {
            Content::Text { text } => text.as_str(),
            Content::Picture { .. } => "Picture",
            Content::Link { title, url } => if title.is_empty() { url } else { title },
        });
        let text = texts.flat_map(str::split_whitespace).collect::<Vec<_>>().join(" ");
        text.chars().take(200).collect()
    }
}

pub struct Notes {
    folder: PathBuf,
    /// The notes that this window has shown, by their IDs in the toolbar. What the user has written in one can still be
    /// on its way when the next one is on screen.
    shown: HashMap<String, Shown>,
    /// Whether the toolbar still prepares pictures.
    adds_pictures: bool,
}

struct Shown {
    /// Where the note is saved, which is somewhere else if another window has changed it, too.
    id: String,
    /// The hash of what this window has read or written last.
    content: u64,
}

fn hash(content: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    content.hash(&mut hasher);
    hasher.finish()
}

/// The file of a note, unless this cannot be its ID.
fn file(folder: &Path, id: &str) -> io::Result<PathBuf> {
    let is_id = (1..=32).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_hexdigit());
    if is_id { Ok(folder.join(format!("{id}.json"))) } else { Err(io::ErrorKind::InvalidInput.into()) }
}

impl Notes {
    pub fn new(folder: &Path) -> Self {
        Self { folder: folder.join("notes"), shown: HashMap::new(), adds_pictures: false }
    }

    fn lock(&self) -> io::Result<File> {
        lock(&self.folder.with_extension("notes"))
    }

    /// All notes, the one changed last first.
    pub fn list(&self) -> io::Result<Vec<Note>> {
        let entries = match fs::read_dir(&self.folder) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            entries => entries?,
        };
        let files = entries.flatten().map(|entry| entry.path());
        let files = files.filter(|path| path.extension().is_some_and(|extension| extension == "json"));
        let mut notes: Vec<Note> = files.filter_map(|path| read_json(&path).ok().flatten()).collect();
        notes.sort_by(|a, b| b.changed.cmp(&a.changed).then_with(|| b.id.cmp(&a.id)));
        Ok(notes)
    }

    /// Reads a note that the user is going to see and may change.
    pub fn show(&mut self, id: &str) -> io::Result<Option<Note>> {
        let file = file(&self.folder, id)?;
        let _lock = self.lock()?;
        let note = read_json(&file)?;
        if note.is_some() {
            self.shown.insert(id.into(), Shown { id: id.into(), content: hash(&fs::read(file)?) });
        }
        Ok(note)
    }

    /// Saves a note. Returns `false` if another window has changed it since this one has shown it, so that there are
    /// two notes now.
    pub fn save(&mut self, mut note: Note) -> io::Result<bool> {
        let _lock = self.lock()?;
        let shown = self.shown.get_mut(&note.id);
        let mut is_same = true;
        if let Some(shown) = &shown {
            note.id.clone_from(&shown.id);
            // If the other one has deleted it, the user still wants what they write here.
            is_same = match fs::read(file(&self.folder, &note.id)?) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => true,
                content => hash(&content?) == shown.content,
            };
        }
        if !is_same {
            note.id = random_name()?;
        }
        let content = serde_json::to_vec(&note)?;
        replace_file(&file(&self.folder, &note.id)?, &content)?;
        if let Some(shown) = shown {
            (shown.id, shown.content) = (note.id, hash(&content));
        }
        Ok(is_same)
    }

    /// Adds a picture below everything else in a note that is not on screen anymore. Returns `false` if the note is
    /// gone.
    pub fn add_picture(&self, id: &str, picture: String, width: f64, height: f64) -> io::Result<bool> {
        let id = self.shown.get(id).map_or(id, |shown| &shown.id);
        let file = file(&self.folder, id)?;
        let _lock = self.lock()?;
        // Another window may have changed it since.
        let Some(mut note) = read_json::<Note>(&file)? else { return Ok(false) };
        let end = note.items.iter().map(|item| item.y + item.height).fold(0.0, f64::max);
        note.items.push(Item { x: 24.0, y: end + 24.0, width, height, content: Content::Picture { picture } });
        note.changed = crate::unix_time();
        replace_file(&file, &serde_json::to_vec(&note)?)?;
        Ok(true)
    }

    pub fn delete(&self, id: &str) -> io::Result<()> {
        let file = file(&self.folder, id)?;
        let _lock = self.lock()?;
        fs::remove_file(file)
    }
}

/// An entry of the list, with what `PanelItem` has.
#[derive(Serialize)]
struct ListedNote {
    title: String,
    url: String,
    time: Option<u64>,
    note: Option<String>,
}

impl App {
    pub fn list_notes(&self, search: &Search) -> wry::Result<()> {
        let notes = self.notes.list().unwrap_or_else(|error| {
            eprintln!("alp: cannot list the notes: {error}");
            Vec::new()
        });
        let listed = notes.into_iter().filter_map(|note| {
            let summary = note.summary();
            let title = if note.title.is_empty() { "Note".to_owned() } else { note.title };
            let fits = search.matches(&title, &summary);
            fits.then_some(ListedNote { title, url: note.id, time: Some(note.changed), note: Some(summary) })
        });
        self.call_shell("showItems", &listed.collect::<Vec<_>>())
    }

    pub fn show_note(&mut self, id: &str) -> wry::Result<()> {
        match self.notes.show(id) {
            Ok(Some(note)) => self.call_shell("showNote", &note),
            Ok(None) => self.notify("This note is not there anymore"),
            Err(error) => {
                eprintln!("alp: cannot open a note: {error}");
                self.notify("Could not open the note")
            }
        }
    }

    /// Shows a new note, which has the page or a picture already if the user wants that.
    pub fn add_note(&mut self, title: String, item: Option<(f64, f64, NewItem)>) -> wry::Result<()> {
        let items = item.map(|(width, height, item)| {
            let content = match item {
                NewItem::Picture(picture) => Content::Picture { picture },
                NewItem::Link { title, url } => Content::Link { title, url },
            };
            Item { x: 24.0, y: 24.0, width, height, content }
        });
        let saved = Note::new(title).and_then(|note| {
            let id = note.id.clone();
            self.notes.save(Note { items: items.into_iter().collect(), ..note })?;
            Ok(id)
        });
        let id = match saved {
            Ok(id) => id,
            Err(error) => {
                eprintln!("alp: cannot save a note: {error}");
                return self.notify("Could not save the note");
            }
        };
        if self.panel != Some(Panel::Notes) {
            self.show_panel(Panel::Notes)?;
        }
        self.show_note(&id)
    }

    /// Asks for what the user has just written before the window closes. Returns whether that takes a moment.
    pub fn waits_for_note(&mut self) -> bool {
        if self.closing.is_some() {
            // The user is in a hurry, but the text is still on its way.
            return true;
        }
        if self.panel != Some(Panel::Notes) && !self.notes.adds_pictures {
            return false;
        }
        let patience = if self.notes.adds_pictures { PICTURE_PATIENCE } else { PATIENCE };
        self.closing = Some(Instant::now() + patience);
        self.call_shell("finishNote", &()).is_ok()
    }

    /// Notes whether the toolbar prepares pictures, which the window has to wait for when it closes.
    pub fn prepare_pictures(&mut self, prepares: bool) {
        self.notes.adds_pictures = prepares;
    }

    pub fn add_picture_to_note(&self, id: &str, picture: String, width: f64, height: f64) -> wry::Result<()> {
        if !picture.starts_with("data:image/") {
            return Ok(());
        }
        match self.notes.add_picture(id, picture, width, height) {
            Ok(true) => Ok(()),
            Ok(false) => self.notify("The note for this picture is not there anymore"),
            Err(error) => {
                eprintln!("alp: cannot add a picture to a note: {error}");
                self.notify("Could not add the picture to the note")
            }
        }
    }

    pub fn save_note(&mut self, mut note: Note) -> wry::Result<()> {
        note.changed = crate::unix_time();
        note.items.retain(|item| match &item.content {
            Content::Text { .. } => true,
            Content::Picture { picture } => picture.starts_with("data:image/"),
            Content::Link { url, .. } => url.starts_with("http"),
        });
        match self.notes.save(note) {
            Ok(true) => Ok(()),
            Ok(false) => self.notify("Another window has changed this note, so yours is a new one now"),
            Err(error) => {
                eprintln!("alp: cannot save a note: {error}");
                self.notify("Could not save the note")
            }
        }
    }

    pub fn delete_note(&self, id: &str) -> wry::Result<()> {
        if let Err(error) = self.notes.delete(id) {
            eprintln!("alp: cannot delete a note: {error}");
            self.notify("Could not delete the note")?;
        }
        self.call_shell("refreshPanel", &())
    }
}

/// What a new note begins with.
pub enum NewItem {
    Picture(String),
    Link { title: String, url: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_notes_in_their_own_files() {
        let folder = std::env::temp_dir().join(format!("alp-notes-{}", std::process::id()));
        let mut notes = Notes::new(&folder);
        assert_eq!(notes.list().unwrap(), []);
        let mut first = Note { changed: 10, id: "a1".into(), title: "First".into(), items: Vec::new() };
        let second = Note { changed: 20, id: "b2".into(), title: "Second".into(), items: Vec::new() };
        notes.save(first.clone()).unwrap();
        notes.save(second.clone()).unwrap();
        assert_eq!(notes.list().unwrap(), [second.clone(), first.clone()]);

        let text = Content::Text { text: "a\n b  c".into() };
        first.items.push(Item { x: 1.0, y: 2.0, width: 3.0, height: 4.0, content: text });
        let link = Content::Link { title: String::new(), url: "https://a.test/".into() };
        first.items.push(Item { x: 0.0, y: 0.0, width: 1.0, height: 1.0, content: link });
        first.changed = 30;
        notes.save(first.clone()).unwrap();
        assert_eq!(notes.show("a1").unwrap().as_ref(), Some(&first));
        assert_eq!((notes.list().unwrap()[0].id.as_str(), first.summary().as_str()), ("a1", "a b c https://a.test/"));

        notes.delete("a1").unwrap();
        assert_eq!((notes.show("a1").unwrap(), notes.list().unwrap()), (None, vec![second]));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn keeps_what_both_windows_have_written() {
        let folder = std::env::temp_dir().join(format!("alp-notes-two-{}", std::process::id()));
        let (mut one, mut two) = (Notes::new(&folder), Notes::new(&folder));
        let note = |title: &str| Note { id: "a1".into(), title: title.into(), ..Note::default() };
        let titles = |notes: &Notes| {
            let mut titles: Vec<_> = notes.list().unwrap().into_iter().map(|note| note.title).collect();
            titles.sort();
            titles
        };
        one.save(note("Old")).unwrap();
        one.show("a1").unwrap();
        two.show("a1").unwrap();
        assert!(one.save(note("One")).unwrap());
        assert!(one.save(note("One, later")).unwrap());
        assert!(!two.save(note("Two")).unwrap());
        // From now on, each has its own. The toolbar still knows both by the same ID.
        assert!(two.save(note("Two, later")).unwrap());
        assert!(one.save(note("One, last")).unwrap());
        assert_eq!(titles(&one), ["One, last", "Two, later"]);
        // What the user still writes does not get lost.
        two.delete("a1").unwrap();
        assert!(one.save(note("One again")).unwrap());
        assert_eq!(titles(&one), ["One again", "Two, later"]);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn keeps_what_arrives_after_another_note_is_on_screen() {
        let folder = std::env::temp_dir().join(format!("alp-notes-late-{}", std::process::id()));
        let (mut one, mut two) = (Notes::new(&folder), Notes::new(&folder));
        let note = |id: &str, title: &str| Note { id: id.into(), title: title.into(), ..Note::default() };
        one.save(note("a1", "Old")).unwrap();
        one.save(note("b2", "Next")).unwrap();
        one.show("a1").unwrap();
        two.show("a1").unwrap();
        two.save(note("a1", "Other window")).unwrap();
        one.show("b2").unwrap();
        // The user has written this before.
        assert!(!one.save(note("a1", "Mine")).unwrap());
        let picture = |notes: &Notes| notes.add_picture("a1", "data:image/png,".into(), 60.0, 48.0).unwrap();
        assert!(picture(&one) && picture(&one) && picture(&two));
        let mut kept: Vec<_> = one.list().unwrap().into_iter().map(|note| (note.title, note.items.len())).collect();
        kept.sort();
        assert_eq!(kept, [("Mine".into(), 2), ("Next".into(), 0), ("Other window".into(), 1)]);
        // A deleted note does not come back.
        two.delete("a1").unwrap();
        assert!(!picture(&two));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn stays_in_its_folder() {
        let mut notes = Notes::new(Path::new("nowhere"));
        for id in ["", "../settings", "a/b", "a.b", "g", &"a".repeat(33)] {
            assert!(notes.show(id).is_err() && notes.delete(id).is_err(), "{id}");
        }
    }
}
