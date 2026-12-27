// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! In which space links of other programs open, by their site.

use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

use crate::{
    blocker::{belongs_to, site},
    profile::{lock, read_json, replace_file},
    session::SpaceId,
};

pub struct Routes {
    path: PathBuf,
    /// By site, without `www.`.
    sites: BTreeMap<String, SpaceId>,
}

impl Routes {
    pub fn open(folder: &Path) -> Self {
        let path = folder.join("routes.json");
        let sites = read_json(&path).unwrap_or_else(|error| {
            eprintln!("alp: cannot read the rules for links: {error}");
            None
        });
        Self { path, sites: sites.unwrap_or_default() }
    }

    /// The space for the page at this address. A rule for `mail.news.test` goes before one for `news.test`.
    pub fn space_for(&self, url: &str) -> Option<SpaceId> {
        let host = site(url)?;
        let rules = self.sites.iter().filter(|(site, _)| belongs_to(&host, site));
        rules.max_by_key(|(site, _)| site.len()).map(|(_, space)| *space)
    }

    pub fn list(&self) -> impl Iterator<Item = (&str, SpaceId)> {
        self.sites.iter().map(|(site, space)| (&**site, *space))
    }

    /// Adds a rule for a site or for the site of an address. Returns `false` if it is neither.
    pub fn add(&mut self, address: &str, space: SpaceId) -> io::Result<bool> {
        let address = address.trim();
        let name = if address.contains("://") { site(address) } else { site(&format!("https://{address}")) };
        // A search would otherwise become a site.
        let Some(name) = name.filter(|name| name.contains('.') || name == "localhost") else { return Ok(false) };
        self.change(|sites| {
            sites.insert(name, space);
        })?;
        Ok(true)
    }

    pub fn remove(&mut self, site: &str) -> io::Result<()> {
        self.change(|sites| {
            sites.remove(site);
        })
    }

    /// Forgets the rules for all other spaces, which are gone.
    pub fn keep(&mut self, exists: impl Fn(SpaceId) -> bool) -> io::Result<()> {
        if self.sites.values().all(|space| exists(*space)) {
            return Ok(());
        }
        self.change(|sites| sites.retain(|_, space| exists(*space)))
    }

    fn change(&mut self, change: impl FnOnce(&mut BTreeMap<String, SpaceId>)) -> io::Result<()> {
        let _lock = lock(&self.path)?;
        let mut sites = read_json(&self.path)?.unwrap_or_default();
        change(&mut sites);
        replace_file(&self.path, &serde_json::to_vec_pretty(&sites)?)?;
        self.sites = sites;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_space_for_a_site_and_its_parts() {
        let folder = std::env::temp_dir().join(format!("alp-routes-{}", std::process::id()));
        let mut routes = Routes::open(&folder);
        assert!(routes.add(" https://www.news.test/today?a=1 ", 1).unwrap());
        assert!(routes.add("mail.news.test", 2).unwrap());
        for wrong in ["", "news", "two words", "file:///C:/a.b"] {
            assert!(!routes.add(wrong, 1).unwrap(), "{wrong}");
        }
        let routes = Routes::open(&folder);
        assert_eq!(routes.list().collect::<Vec<_>>(), [("mail.news.test", 2), ("news.test", 1)]);
        assert_eq!(routes.space_for("https://news.test/"), Some(1));
        assert_eq!(routes.space_for("https://sport.news.test/x"), Some(1));
        assert_eq!(routes.space_for("https://new.mail.news.test/"), Some(2));
        assert_eq!(routes.space_for("https://fakenews.test/"), None);
        assert_eq!(routes.space_for("file:///C:/news.test"), None);

        let mut routes = routes;
        routes.keep(|space| space != 1).unwrap();
        routes.remove("mail.news.test").unwrap();
        assert_eq!(Routes::open(&folder).list().count(), 0);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
