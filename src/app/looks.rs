// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What websites say about their looks, which their tabs show.

use std::{
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

use serde::Serialize;

#[cfg(not(windows))]
use crate::recording::Recording;
use crate::{
    App, address,
    command::Command,
    icons::{self, Icon, Receiver},
    platform,
    profile::Search,
    shell::Offer,
    tab::{Page, Tab, TabId},
    tint::{Color, Tint},
};

/// How long a new icon waits, as some pages change theirs all the time.
const ICON_REST: Duration = Duration::from_millis(300);

/// What the page of a tab says about its looks.
#[derive(Default)]
pub struct Look {
    /// The site of the page, and its icon.
    icon: Option<(String, Rc<Icon>)>,
    /// The next one, which the page may replace right away.
    new_icon: Option<(String, Vec<u8>)>,
    /// The site of the page, and the color that it names for the toolbar.
    color: Option<(String, Color)>,
    #[cfg(not(windows))]
    pub recording: Recording,
}

/// What the command bar shows next to its offers.
#[derive(Serialize)]
pub struct OfferIcons(Vec<Option<u32>>);

impl App {
    /// Notes the icon of a page. It may be from the page before.
    pub fn icon_changed(&mut self, id: TabId, page: &str, png: Vec<u8>) {
        if let Some(index) = self.position(id)
            && let Some(site) = icons::site(page)
        {
            self.tabs[index].look.new_icon = Some((site, png));
            self.icons_due.get_or_insert_with(|| Instant::now() + ICON_REST);
        }
    }

    pub fn show_new_icons(&mut self) -> wry::Result<()> {
        self.icons_due = None;
        for Tab { look, .. } in &mut self.tabs {
            let Some((site, png)) = look.new_icon.take() else { continue };
            let shown = look.icon.as_ref().filter(|(other, _)| *other == site);
            if shown.is_some_and(|(_, icon)| icon.png == png) {
                continue;
            }
            // Later ones often stand for something, such as new messages.
            let is_first = shown.is_none();
            if let Some(icon) = self.icons.add(&site, png, is_first) {
                look.icon = Some((site, icon));
            }
        }
        self.render()
    }

    /// Asks the page of a tab for its color, if the toolbar shows it. Not every web engine tells when it changes.
    pub fn ask_for_color(&self, index: usize) -> wry::Result<()> {
        let Tab { id, page, .. } = &self.tabs[index];
        match page {
            Some(Page { webview, .. }) if self.settings.get().color_toolbar => {
                platform::ask_for_color(webview, *id, &self.factory.proxy)
            }
            _ => Ok(()),
        }
    }

    pub fn color_changed(&mut self, id: TabId, color: Option<Color>) -> wry::Result<()> {
        let Some(index) = self.position(id) else { return Ok(()) };
        let tab = &mut self.tabs[index];
        let color = icons::site(&tab.url).zip(color);
        // While a page loads, it may name the same color as the one before in a moment.
        if color == tab.look.color || color.is_none() && tab.loading {
            return Ok(());
        }
        tab.look.color = color;
        if index == self.active && self.settings.get().color_toolbar { self.render() } else { Ok(()) }
    }

    /// The colors of the toolbar if it looks like the website. Private windows stay recognizable, and the user has
    /// chosen the color of a space.
    pub fn tint(&self) -> Option<Tint> {
        let is_colored = self.has_spaces()
            && self.spaces.iter().any(|space| space.id == self.space && space.color.is_some());
        if self.private || is_colored || !self.settings.get().color_toolbar {
            return None;
        }
        let tab = &self.tabs[self.active];
        let (site, color) = tab.look.color.as_ref()?;
        if icons::site(&tab.url).as_ref() == Some(site) { Tint::of(*color) } else { None }
    }

    /// The icon of the website in a tab. If its page has not loaded yet, that is the last one of the site.
    pub fn site_icon(&self, tab: &Tab) -> Option<Rc<Icon>> {
        let site = icons::site(tab.address())?;
        let own = tab.look.icon.as_ref().filter(|(other, _)| *other == site);
        own.map(|(_, icon)| icon.clone()).or_else(|| self.icons.of(&site))
    }

    /// Gives these icons to the toolbar, unless it has them. Returns their numbers.
    pub fn send_icons(&self, icons: &[Option<Rc<Icon>>]) -> wry::Result<Vec<Option<u32>>> {
        let wanted: Vec<Rc<Icon>> = icons.iter().flatten().cloned().collect();
        if let Some(new) = self.icons.new_for(Receiver::Toolbar, &wanted) {
            self.call_shell("addIcons", &new)?;
        }
        Ok(numbers(icons))
    }

    /// The numbers of the icons for what the command bar offers, and the script that gives it those it lacks.
    pub fn offer_icons(&self, offers: &[Offer]) -> (OfferIcons, Option<String>) {
        let icon = |offer: &Offer| match &offer.command {
            Command::SwitchToTab(id) => self.site_icon(&self.tabs[self.position(*id)?]),
            Command::OpenInNewTab(url) if address::is_address(url) => self.icons.of(&icons::site(url)?),
            _ => None,
        };
        let icons: Vec<_> = offers.iter().map(icon).collect();
        let wanted: Vec<Rc<Icon>> = icons.iter().flatten().cloned().collect();
        let new = self.icons.new_for(Receiver::CommandBar, &wanted);
        let script = new.map(|new| {
            format!("window.addIcons?.({})", serde_json::to_string(&new).expect("icons are serializable"))
        });
        (OfferIcons(numbers(&icons)), script)
    }

    /// Forgets the icons of the sites that the user has visited since this time, except for those of open tabs.
    pub fn clear_icons(&self, since: SystemTime) -> wry::Result<()> {
        let icon = |tab: &Tab| Some((icons::site(tab.address())?, self.site_icon(tab)?));
        let open: Vec<_> = self.tabs.iter().filter_map(icon).collect();
        if let Err(error) = self.icons.clear_since(since) {
            eprintln!("alp: cannot delete the icons of sites: {error}");
            self.notify("Could not delete the icons of sites")?;
        }
        open.iter().for_each(|(site, icon)| self.icons.keep(site, icon));
        Ok(())
    }

    /// Forgets the icon of a page that the user has removed from the history, unless something else needs it.
    pub fn forget_icon(&self, page: &str) {
        let Some(site) = icons::site(page) else { return };
        let is_here = |url: &str| icons::site(url).as_ref() == Some(&site);
        // All spaces share the icons.
        let in_history = |profile| self.histories.of(profile).search(&Search::new("")).any(|page| is_here(&page.url));
        let is_needed = self.tabs.iter().any(|tab| is_here(tab.address()))
            || self.bookmarks.list().iter().any(|bookmark| is_here(&bookmark.url))
            || in_history(None)
            || crate::session::logins_in(&self.spaces).into_iter().any(|id| in_history(Some(id)));
        if !is_needed && let Err(error) = self.icons.forget(&site) {
            eprintln!("alp: cannot delete the icon of a site: {error}");
        }
    }
}

fn numbers(icons: &[Option<Rc<Icon>>]) -> Vec<Option<u32>> {
    icons.iter().map(|icon| icon.as_ref().map(|icon| icon.id)).collect()
}
