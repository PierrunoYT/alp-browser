// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What the user has changed about the look of websites, kept in the browser profile.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    blocker::site,
    engine::{PAGE_SCRIPT, PageScript, quote},
    profile::{lock, read_json, replace_file},
};

/// The look of a site. The default one changes nothing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Boost {
    /// Whether light colors become dark ones, and the other way around.
    pub invert: bool,
    /// How far to turn all colors, in degrees.
    pub hue: u16,
    /// How strong the colors are, in percent.
    pub saturation: u16,
    pub font: Font,
    /// Written by the user.
    pub css: String,
    /// A script by the user. The form for boosts only saves one without mistakes in its grammar.
    pub js: String,
}

impl Default for Boost {
    fn default() -> Self {
        Self { invert: false, hue: 0, saturation: 100, font: Font::Own, css: String::new(), js: String::new() }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Font {
    /// The one of the site.
    #[default]
    Own,
    Sans,
    /// Wide letters that are easy to tell apart.
    Clear,
    Friendly,
    Narrow,
    Serif,
    Book,
    Mono,
    Typewriter,
    Handwriting,
}

impl Boost {
    fn to_css(&self) -> String {
        let mut css = String::new();
        let mut filters = Vec::new();
        if self.invert {
            // Turning the colors back afterwards keeps red from becoming cyan.
            filters.push("invert(1) hue-rotate(180deg)".to_owned());
        }
        if self.hue != 0 {
            filters.push(format!("hue-rotate({}deg)", self.hue % 360));
        }
        if self.saturation != 100 {
            filters.push(format!("saturate({}%)", self.saturation.min(300)));
        }
        if !filters.is_empty() {
            css.push_str(&format!(":root {{ filter: {} !important; }}\n", filters.join(" ")));
        }
        if self.invert {
            css.push_str(
                ":root { background: #fff !important; }\n\
                 img, picture > img, video, canvas, iframe, embed, object, svg image \
                 { filter: invert(1) hue-rotate(180deg) !important; }\n",
            );
        }
        let font = match self.font {
            Font::Own => None,
            // Those that come with Windows and macOS, and then what Linux often has.
            Font::Sans => Some("system-ui, sans-serif"),
            Font::Clear => Some("Verdana, \"DejaVu Sans\", sans-serif"),
            Font::Friendly => Some("\"Trebuchet MS\", Ubuntu, \"Noto Sans\", sans-serif"),
            Font::Narrow => Some("\"Arial Narrow\", \"Liberation Sans Narrow\", \"DejaVu Sans Condensed\", sans-serif"),
            Font::Serif => Some("Georgia, \"Times New Roman\", serif"),
            Font::Book => Some("\"Palatino Linotype\", Palatino, \"URW Palladio L\", P052, serif"),
            Font::Mono => Some("Consolas, ui-monospace, monospace"),
            Font::Typewriter => Some("\"Courier New\", Courier, \"Liberation Mono\", monospace"),
            Font::Handwriting => Some("\"Segoe Print\", \"Bradley Hand\", \"Comic Neue\", \"Comic Sans MS\", cursive"),
        };
        if let Some(font) = font {
            // Many sites have a font whose letters are icons.
            css.push_str(&format!(
                ":not(i, [class*=\"icon\" i], [class*=\"symbol\" i], [aria-hidden=\"true\"]) \
                 {{ font-family: {font} !important; }}\n",
            ));
        }
        css.push_str(&self.css);
        css
    }
}

/// A boost as a text that somebody else can paste into the form for boosts.
pub fn to_share(site: &str, boost: &Boost) -> String {
    serde_json::json!({ "alpBoost": boost, "site": site }).to_string()
}

/// The key of the script for the site of this address.
pub fn key(url: &str) -> Option<String> {
    Some(format!("boost {}", site(url)?))
}

pub struct Boosts {
    path: PathBuf,
    /// By site, without `www.`.
    sites: RefCell<BTreeMap<String, Boost>>,
    lost: bool,
}

impl Boosts {
    pub fn open(folder: &Path) -> Self {
        let path = folder.join("boosts.json");
        let sites: Option<_> = read_json(&path).unwrap_or_else(|error| {
            eprintln!("alp: cannot read the boosts: {error}");
            None
        });
        Self { path, lost: sites.is_none(), sites: RefCell::new(sites.unwrap_or_default()) }
    }

    /// Whether the file was damaged or missing at the start, so that it did not tell what the user has deleted.
    pub fn is_lost(&self) -> bool {
        self.lost
    }

    /// Takes over what another running Alp has changed. Returns whether there was anything.
    pub fn reload(&self) -> bool {
        // What cannot be read has not changed. Without boosts, there is no file.
        let Ok(Some(new)) = read_json(&self.path) else { return false };
        self.sites.replace_with(|_| new) != *self.sites.borrow()
    }

    /// The site of the page, and what it looks like.
    pub fn of(&self, page: &str) -> Option<(String, Boost)> {
        let site = site(page)?;
        let boost = self.sites.borrow().get(&site).cloned().unwrap_or_default();
        Some((site, boost))
    }

    /// The boosts by site.
    pub fn all(&self) -> BTreeMap<String, Boost> {
        self.sites.borrow().clone()
    }

    /// Changes the look of a site. The default one removes its boost.
    pub fn set(&self, site: String, boost: Boost) -> io::Result<()> {
        self.take_over(vec![(site, boost)])
    }

    /// Changes the looks of several sites.
    pub fn take_over(&self, changes: Vec<(String, Boost)>) -> io::Result<()> {
        let _lock = lock(&self.path)?;
        let mut sites: BTreeMap<String, Boost> = read_json(&self.path)?.unwrap_or_else(|| self.all());
        for (site, boost) in changes {
            if boost == Boost::default() {
                sites.remove(&site);
            } else {
                sites.insert(site, boost);
            }
        }
        replace_file(&self.path, &serde_json::to_vec_pretty(&sites)?)?;
        *self.sites.borrow_mut() = sites;
        Ok(())
    }

    /// What gives the page at this address its look, before it appears. Frames of other sites stay as they are.
    pub fn script(&self, url: &str) -> Option<PageScript> {
        let site = site(url)?;
        let sites = self.sites.borrow();
        let boost = sites.get(&site)?;
        // The script may still be there on the next site, or shared with a popup. The policies of a page cannot
        // forbid a style sheet of this kind. The script of the user gets a page that it can change, and may end
        // with a comment.
        let source = format!(
            "const site = {}; if (window === top && /^https?:$/.test(location.protocol) \
             && [site, \"www.\" + site].includes(location.hostname)) {{ \
             ({PAGE_SCRIPT})({}, []); \
             document.addEventListener(\"DOMContentLoaded\", () => {{\n{}\n}}, {{ once: true }}); }}",
            quote(&site),
            quote(&boost.to_css()),
            boost.js,
        );
        Some(PageScript { key: key(url)?, source: format!("(() => {{ {source} }})();") })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_look_of_each_site() {
        let folder = std::env::temp_dir().join(format!("alp-boosts-{}", std::process::id()));
        let boosts = Boosts::open(&folder);
        let (site, look) = boosts.of("https://www.news.test/today").unwrap();
        assert_eq!((&*site, &look), ("news.test", &Boost::default()));
        assert!(boosts.script("https://news.test/").is_none());

        boosts.set(site.clone(), Boost { css: "p { color: \"</script>\" }".into(), ..look }).unwrap();
        let other = Boosts::open(&folder);
        assert_eq!(other.of("https://news.test/"), boosts.of("https://www.news.test/"));
        assert!(other.script("https://news.test/").unwrap().source.contains(r#"color: \""#));
        assert!(other.script("https://else.test/").is_none());
        assert!(!other.reload());

        boosts.set(site, Boost::default()).unwrap();
        assert!(other.reload());
        assert!(other.script("https://news.test/").is_none());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn shares_all_of_a_boost() {
        let boost = Boost { hue: 90, js: "alert(\"hi\") // done".into(), ..Boost::default() };
        let shared: serde_json::Value = serde_json::from_str(&to_share("news.test", &boost)).unwrap();
        assert_eq!(shared["site"], "news.test");
        assert_eq!(serde_json::from_value::<Boost>(shared["alpBoost"].clone()).unwrap(), boost);
    }

    #[test]
    fn changes_nothing_without_a_reason() {
        assert_eq!(Boost::default().to_css(), "");
        let css = Boost { invert: true, hue: 400, ..Boost::default() }.to_css();
        assert!(css.starts_with(":root { filter: invert(1) hue-rotate(180deg) hue-rotate(40deg) !important; }"));
    }
}
