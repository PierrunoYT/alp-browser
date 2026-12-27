// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Searching on a site right away, such as with `@wikipedia ferrets`.

use std::{
    borrow::Cow,
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

use url::{Url, form_urlencoded};

use crate::{
    profile::{lock, read_json, replace_file},
    settings::SearchEngine,
};

/// Stands for the text to search in an address.
const TEXT: &str = "%s";
const MAX_NAME: usize = 30;
/// Shorter texts are too often the start of something else.
const MIN_START: usize = 2;

const KNOWN: [(&str, &str); 7] = [
    ("Amazon", "https://www.amazon.com/s?k=%s"),
    ("GitHub", "https://github.com/search?q=%s"),
    ("OpenStreetMap", "https://www.openstreetmap.org/search?query=%s"),
    ("Reddit", "https://www.reddit.com/search/?q=%s"),
    ("StackOverflow", "https://stackoverflow.com/search?q=%s"),
    ("Wikipedia", "https://en.wikipedia.org/w/index.php?search=%s"),
    ("YouTube", "https://www.youtube.com/results?search_query=%s"),
];

pub struct Searches {
    path: PathBuf,
    /// Those of the user: the address by the name.
    own: BTreeMap<String, String>,
}

impl Searches {
    pub fn open(folder: &Path) -> Self {
        let path = folder.join("searches.json");
        let own = read_json(&path).unwrap_or_else(|error| {
            eprintln!("alp: cannot read the own searches: {error}");
            None
        });
        Self { own: own.unwrap_or_default(), path }
    }

    pub fn list(&self) -> impl Iterator<Item = (&str, &str)> {
        self.own.iter().map(|(name, address)| (&**name, &**address))
    }

    /// All searches of sites. Those of the user come first, and can replace others.
    fn all(&self) -> impl Iterator<Item = (&str, &str)> {
        self.list().chain(KNOWN)
    }

    /// The name of the search that the input asks for, the text to search and the address of the results.
    pub fn find<'a>(&'a self, input: &'a str) -> Option<(&'a str, &'a str, String)> {
        let (name, text) = input.trim().strip_prefix('@')?.split_once(char::is_whitespace)?;
        let (name, address) = self.all().find(|(known, _)| is_same(known, name))?;
        let text = text.trim_start();
        // A plus only stands for a space behind the question mark.
        let escaped: String = form_urlencoded::byte_serialize(text.as_bytes()).collect();
        Some((name, text, address.replace(TEXT, &escaped.replace('+', "%20"))))
    }

    /// The name of a search, also with a search engine, that starts like this.
    pub fn named_like(&self, input: &str) -> Option<&str> {
        let start = input.strip_prefix('@').unwrap_or(input);
        if start.chars().count() < MIN_START {
            return None;
        }
        let engines = SearchEngine::ALL.iter().filter_map(|engine| engine.name().split(' ').next());
        let start = start.to_lowercase();
        self.all().map(|(name, _)| name).chain(engines).find(|name| name.to_lowercase().starts_with(&start))
    }

    /// Adds a search, or changes the one with this name. Returns `false` if the name or the address cannot be one.
    pub fn add(&mut self, name: &str, address: &str) -> io::Result<bool> {
        let name = name.trim().trim_start_matches('@');
        let is_name = (1..=MAX_NAME).contains(&name.chars().count()) && !name.contains(char::is_whitespace);
        let address = address.trim();
        let address = if address.contains("://") { Cow::from(address) } else { format!("https://{address}").into() };
        if !is_name || !is_search(&address) {
            return Ok(false);
        }
        self.change(|own| {
            own.retain(|known, _| !is_same(known, name));
            own.insert(name.to_owned(), address.into_owned());
        })?;
        Ok(true)
    }

    pub fn remove(&mut self, name: &str) -> io::Result<()> {
        self.change(|own| {
            own.remove(name);
        })
    }

    fn change(&mut self, change: impl FnOnce(&mut BTreeMap<String, String>)) -> io::Result<()> {
        let _lock = lock(&self.path)?;
        // Another running Alp may have changed them.
        let mut own = read_json(&self.path)?.unwrap_or_default();
        change(&mut own);
        replace_file(&self.path, &serde_json::to_vec_pretty(&own)?)?;
        self.own = own;
        Ok(())
    }
}

fn is_same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Whether this is the address of a website with a place for the text, which must not decide about the site.
fn is_search(address: &str) -> bool {
    let with = |text| Url::parse(&address.replace(TEXT, text)).ok();
    let (Some(a), Some(b)) = (with("a"), with("b")) else { return false };
    matches!(a.scheme(), "http" | "https") && a.origin() == b.origin() && a != b
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder in the temporary files that goes after the test.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            Self(std::env::temp_dir().join(format!("alp-{name}-{}", std::process::id())))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn searches_on_a_site() {
        let folder = Folder::new("searches");
        let searches = Searches::open(&folder.0);
        let address = |input| searches.find(input).map(|(name, text, url)| (name.to_owned(), text.to_owned(), url));
        let expected = "https://en.wikipedia.org/w/index.php?search=a%20%26%20%C3%A4%2B";
        assert_eq!(address(" @wikipedia  a & ä+ "), Some(("Wikipedia".into(), "a & ä+".into(), expected.into())));
        for input in ["wikipedia a", "@wikipedia", "@wiki a", "@bing a", ""] {
            assert_eq!(address(input), None, "{input}");
        }
    }

    #[test]
    fn completes_names() {
        let folder = Folder::new("search-names");
        let mut searches = Searches::open(&folder.0);
        assert!(searches.add("Wine", "wine.test/?q=%s").unwrap());
        for (start, name) in [
            ("wi", Some("Wine")),
            ("WIKI", Some("Wikipedia")),
            ("@you", Some("YouTube")),
            ("bra", Some("Brave")),
            ("w", None),
            ("wiki a", None),
            ("", None),
        ] {
            assert_eq!(searches.named_like(start), name, "{start}");
        }
    }

    #[test]
    fn keeps_own_searches() {
        let folder = Folder::new("own-searches");
        let mut searches = Searches::open(&folder.0);
        assert!(searches.add(" @Docs ", " docs.test/find/%s?all ").unwrap());
        assert!(searches.add("github", "http://localhost:3000/%s").unwrap());
        let searches = Searches::open(&folder.0);
        let address = |input| searches.find(input).unwrap().2;
        assert_eq!(address("@docs a/b c"), "https://docs.test/find/a%2Fb%20c?all");
        // Takes the place of the known one.
        assert_eq!(address("@GitHub x"), "http://localhost:3000/x");
        let mut searches = searches;
        assert!(searches.add("DOCS", "https://other.test/?q=%s").unwrap());
        assert_eq!(searches.list().count(), 2);
        searches.remove("DOCS").unwrap();
        assert!(Searches::open(&folder.0).find("@docs x").is_none());
    }

    #[test]
    fn refuses_what_is_no_search() {
        let folder = Folder::new("no-searches");
        let mut searches = Searches::open(&folder.0);
        for (name, address) in [
            ("", "a.test/%s"),
            ("two words", "a.test/%s"),
            ("a", "a.test/"),
            ("a", "https://%s.test/"),
            ("a", "https://a.test:%s/"),
            ("a", "javascript://a.test/%s"),
            ("a", "file:///%s"),
            ("a", ""),
        ] {
            assert!(!searches.add(name, address).unwrap(), "{name} {address}");
        }
        assert_eq!(searches.list().count(), 0);
    }
}
