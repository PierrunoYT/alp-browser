// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Cards about the tab or pull request that the mouse or the keyboard rests on. The webview of the command bar shows
//! them, as it is in front of the pages and only as large as it needs to be. Alp keeps nothing of them.

use std::{
    cell::Cell,
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::{
    App, calendar,
    command::Command,
    live::Known,
    platform::{self, Area},
    start::START,
    summaries::Summary,
    tab::{Tab, TabId},
    text::one_line,
};

/// How wide a card is in logical pixels if there is room, and how far it is from what it is about.
const WIDTH: f64 = 320.0;
const GAP: f64 = 4.0;
/// How far a card is from the edges of the window.
const MARGIN: f64 = 8.0;
/// How long the mouse can take from the tab to its card.
const LEAVE_TIME: Duration = Duration::from_millis(300);
/// How often to ask the page whether Gmail has answered, how long to wait for that, and how long an answer counts.
const MAIL_CHECK: Duration = Duration::from_millis(200);
const MAIL_PATIENCE: Duration = Duration::from_secs(12);
const MAIL_LIFETIME: Duration = Duration::from_secs(60);
const MAX_FEED: usize = 200_000;
const MAX_MESSAGES: usize = 5;
const MAX_TEXT: usize = 200;

/// When the login has ended, the address for unread messages asks for a name and password in an old way. WebView2 and
/// WebKitGTK would show a window for that, so `platform` refuses it. WebKit shows none on macOS.
pub const MAIL_HOST: &str = "mail.google.com";

thread_local! {
    static OPEN: Cell<bool> = const { Cell::new(false) };
}

/// Whether there is a card, which any key closes.
pub fn is_open() -> bool {
    OPEN.get()
}

/// What a card is about.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Target {
    Tab(TabId),
    /// The address of a pull request in a live folder.
    Pull(String),
    /// The address of a link in the page.
    Link(String),
}

/// Something in the toolbar on which the mouse or the keyboard rests.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Rest {
    /// Tells the cards apart.
    number: u32,
    target: Target,
    /// Its place in logical pixels.
    left: f64,
    top: f64,
    bottom: f64,
    keyboard: bool,
    /// The next events, if this is a calendar that the toolbar has read already.
    events: Option<Vec<Event>>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Event {
    title: String,
    /// In milliseconds since 1970.
    start: f64,
}

struct Card {
    rest: Rest,
    /// `None` until its page tells.
    height: Option<f64>,
    /// Whether the mouse is on what the card is about, and whether it is on the card. Each is a page of its own, so
    /// either can tell first.
    on_target: bool,
    on_card: bool,
    /// When it goes, after the mouse has left both.
    leaves: Option<Instant>,
}

/// The unread messages of the account that a page of Gmail shows.
struct Mail {
    tab: TabId,
    feed: String,
    since: Instant,
    /// When to ask the page again.
    next: Instant,
    sender: Sender<String>,
    answers: Receiver<String>,
    state: MailState,
}

enum MailState {
    Waiting,
    Known(Vec<Line>),
    Failed,
}

#[derive(Default)]
pub struct Cards {
    open: Option<Card>,
    mail: Option<Mail>,
}

impl Cards {
    /// What the card on screen is about.
    pub fn target(&self) -> Option<&Target> {
        self.open.as_ref().map(|card| &card.rest.target)
    }

    /// Follows a tab that has another ID now. Its page is gone, and so is what that has told.
    pub fn rename_tab(&mut self, old: TabId, id: TabId) {
        if let Some(Card { rest: Rest { target: Target::Tab(tab), .. }, .. }) = &mut self.open
            && *tab == old
        {
            *tab = id;
        }
        self.mail.take_if(|mail| mail.tab == old);
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Time {
    /// Such as `2026-12-24T18:00:00Z`.
    Text(String),
    /// In milliseconds since 1970.
    Number(f64),
}

impl Time {
    pub fn read(text: &str) -> Option<Self> {
        let pattern = b"0000-00-00T00:00:00Z";
        let fits = |(byte, wanted): (u8, &u8)| if *wanted == b'0' { byte.is_ascii_digit() } else { byte == *wanted };
        let is_time = text.len() == pattern.len() && text.bytes().zip(pattern).all(fits);
        is_time.then(|| Self::Text(text.to_owned()))
    }
}

/// A message or an event.
#[derive(Clone, Debug, PartialEq, Serialize)]
struct Line {
    title: String,
    detail: String,
    time: Option<Time>,
}

/// Something about the tab, and how long ago that was.
#[derive(Serialize)]
struct Fact {
    text: String,
    time: Option<Time>,
}

#[derive(Serialize)]
struct Content<'a> {
    number: u32,
    target: &'a Target,
    width: f64,
    /// Whether the space has dark or light colors, unless it follows the system.
    dark: Option<bool>,
    title: &'a str,
    site: String,
    facts: Vec<Fact>,
    /// What the lines are.
    heading: Option<&'static str>,
    lines: Vec<Line>,
    /// Something longer to read.
    text: Option<&'a str>,
    note: Option<&'static str>,
}

/// Where Gmail tells about the unread messages of the account that this page shows. That is an old and stable part of
/// it, and only needs the login of the page.
fn mail_feed(page: &str) -> Option<String> {
    let url = Url::parse(page).ok()?;
    if url.scheme() != "https" || url.host_str() != Some(MAIL_HOST) || url.port().is_some() {
        return None;
    }
    let parts: Vec<&str> = url.path_segments()?.collect();
    match *parts {
        // Somebody else's mail, which has no such address.
        ["mail", "u", _, "d", ..] => None,
        ["mail", "u", account, ..] if (1..=2).contains(&account.len()) && account.parse::<u8>().is_ok() => {
            Some(format!("/mail/u/{account}/feed/atom"))
        }
        ["mail", ..] => Some("/mail/u/0/feed/atom".to_owned()),
        _ => None,
    }
}

/// Loads the feed in the page.
fn mail_script(feed: &str) -> String {
    format!(
        "(() => {{
          const mail = window.alpMail = {{ text: null }};
          fetch({feed:?}, {{ credentials: 'same-origin', redirect: 'error', cache: 'no-store' }})
            .then(answer => answer.ok ? answer.text() : '')
            .then(text => {{ mail.text = text.slice(0, {MAX_FEED}); }}, () => {{ mail.text = ''; }});
          return null;
        }})()"
    )
}

/// The first messages in the feed, or nothing if this is none. It comes from a page, so it can contain anything.
fn read_feed(feed: &str) -> Option<Vec<Line>> {
    if !feed.trim_start().starts_with("<?xml") || !feed.contains("<feed") {
        return None;
    }
    let entries = feed.split("<entry>").skip(1).filter_map(|entry| Some(entry.split_once("</entry>")?.0));
    let lines = entries.filter_map(|entry| {
        let author = element(entry, "author")?;
        let sender = [element(author, "name"), element(author, "email")].into_iter().flatten();
        let sender = sender.filter_map(read_text).find(|name| !name.is_empty())?;
        let subject = read_text(element(entry, "title")?)?;
        let subject = if subject.is_empty() { "(no subject)".to_owned() } else { subject };
        Some(Line { title: sender, detail: subject, time: Time::read(element(entry, "issued")?) })
    });
    Some(lines.take(MAX_MESSAGES).collect())
}

/// What is in the first element with this name.
fn element<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let (_, rest) = text.split_once(&format!("<{name}>"))?;
    Some(rest.split_once(&format!("</{name}>"))?.0)
}

/// Reads text without elements in it.
fn read_text(text: &str) -> Option<String> {
    if text.contains('<') {
        return None;
    }
    let mut parts = text.split('&');
    let mut read = parts.next()?.to_owned();
    for part in parts {
        let (name, rest) = part.split_once(';')?;
        read.push(match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let number = name.strip_prefix('#')?;
                let code = match number.strip_prefix('x') {
                    Some(number) => u32::from_str_radix(number, 16),
                    None => number.parse(),
                };
                char::from_u32(code.ok()?)?
            }
        });
        read.push_str(rest);
    }
    Some(one_line(&read, MAX_TEXT))
}

/// Where a card of this height goes: next to the sidebar, or below a tab at the top. That of a link is below it, or above
/// if there is more room.
fn place(rest: &Rest, window: Area, sidebar: Option<f64>, height: f64) -> Area {
    if let Target::Link(_) = rest.target {
        let width = WIDTH.min(window.width - 2.0 * MARGIN).max(0.0);
        let x = rest.left.min(window.width - width - MARGIN).max(MARGIN);
        let (above, below) = (rest.top - GAP - MARGIN, window.height - MARGIN - rest.bottom - GAP);
        let is_below = below >= height || below >= above;
        let height = height.min(if is_below { below } else { above }).max(0.0);
        let y = if is_below { rest.bottom + GAP } else { rest.top - GAP - height };
        return Area { x: x.round(), y: y.round(), width: width.round(), height: height.round() };
    }
    let (x, y) = match sidebar {
        Some(sidebar) => (sidebar + GAP, rest.top),
        None => (rest.left, rest.bottom + GAP),
    };
    let width = WIDTH.min(window.width - 2.0 * MARGIN);
    let (x, width) = match sidebar {
        Some(_) => (x, width.min(window.width - x - MARGIN).max(0.0)),
        None => (x.min(window.width - width - MARGIN).max(MARGIN), width),
    };
    let height = match sidebar {
        Some(_) => height.min(window.height - 2.0 * MARGIN),
        // It must not cover its tab.
        None => height.min(window.height - y - MARGIN),
    };
    let y = y.min(window.height - height - MARGIN).max(0.0);
    Area { x: x.round(), y: y.round(), width: width.round(), height: height.max(0.0).round() }
}

impl App {
    /// Shows a card about what the mouse or the keyboard rests on.
    pub fn show_card(&mut self, rest: Rest) -> wry::Result<()> {
        // The command bar and the place for dragged tabs use the same page.
        if !self.settings.get().tab_previews || self.command_bar.is_some() || self.landing.is_some() {
            // The toolbar would otherwise think that there is one.
            return self.call_shell("cardClosed", &rest.number);
        }
        if let (Target::Tab(id), false) = (&rest.target, self.private)
            && let Some(index) = self.position(*id)
        {
            if calendar::is_calendar(self.tabs[index].address()) {
                self.calendar.want();
            }
            self.ask_for_mail(index);
        }
        self.open_card(rest)
    }

    /// Shows a card about a link in the page. The place is that of the link in the window.
    pub fn show_link_card(&mut self, url: String, left: f64, top: f64, bottom: f64) -> wry::Result<()> {
        // The toolbar counts its cards from one, and must not take this for one of them.
        let rest = Rest { number: 0, target: Target::Link(url), left, top, bottom, keyboard: false, events: None };
        self.open_card(rest)
    }

    /// Tells the card about a link whether the mouse is still there.
    pub fn mouse_on_link(&mut self, is_there: bool) {
        // Otherwise, the card would wait anew each time.
        if self.cards.open.as_ref().is_some_and(|card| card.on_target != is_there) {
            self.follow_mouse(Some(is_there), None);
        }
    }

    fn open_card(&mut self, rest: Rest) -> wry::Result<()> {
        match &mut self.cards.open {
            // The calendar has arrived for the same card.
            Some(card) if card.rest.target == rest.target => card.rest = rest,
            open => {
                // One that is on screen already moves.
                let height = open.take().and_then(|card| card.height);
                *open = Some(Card { rest, height, on_target: true, on_card: false, leaves: None });
            }
        }
        OPEN.set(true);
        self.layout()?;
        let factory = self.factory.clone();
        let (_, is_new) = factory.command_bar()?;
        // A new page asks for this itself, through `Command::BarReady`.
        if is_new { Ok(()) } else { self.fill_card() }
    }

    /// Where the card is, if there is one and its page has told how high it is.
    pub fn card_area(&self, window: Area, page_area: Area) -> Option<Area> {
        let Card { rest, height, .. } = self.cards.open.as_ref()?;
        Some(place(rest, window, self.has_spaces().then_some(page_area.x), (*height)?))
    }

    /// Gives the card its content, or a new one. Does nothing without a card.
    pub fn fill_card(&mut self) -> wry::Result<()> {
        let Some(card) = &self.cards.open else { return Ok(()) };
        let window = Area::of_window(&self.factory.window);
        let sidebar = self.has_spaces().then(|| self.page_area().x);
        let width = place(&card.rest, window, sidebar, 0.0).width;
        let Some(content) = self.card_content(&card.rest, width) else { return self.hide_card() };
        let content = serde_json::to_string(&content).expect("cards are serializable");
        match self.factory.command_bar.get() {
            Some(front) => front.evaluate_script(&format!("window.showCard?.({content})")),
            None => Ok(()),
        }
    }

    /// Shows the card, now that its page has told how high it is. The toolbar gets the text for screen readers, which
    /// only look at the page with the keyboard.
    pub fn resize_card(&mut self, number: u32, height: f64, text: &str) -> wry::Result<()> {
        let Some(card) = self.cards.open.as_mut().filter(|card| card.rest.number == number) else { return Ok(()) };
        let is_new = card.height.replace(height).is_none();
        let keyboard = card.rest.keyboard;
        self.layout()?;
        if is_new && let Some(front) = self.factory.command_bar.get() {
            front.set_visible(true)?;
        }
        if keyboard { self.call_shell("tellCard", text) } else { Ok(()) }
    }

    /// Follows the mouse to the card and back. The card of the keyboard stays as long as that.
    pub fn follow_mouse(&mut self, on_target: Option<bool>, on_card: Option<bool>) {
        if let Some(card) = self.cards.open.as_mut().filter(|card| !card.rest.keyboard) {
            card.on_target = on_target.unwrap_or(card.on_target);
            card.on_card = on_card.unwrap_or(card.on_card);
            // It stays for a moment, as the mouse may be on its way.
            card.leaves = (!card.on_target && !card.on_card).then(|| Instant::now() + LEAVE_TIME);
        }
    }

    pub fn hide_card(&mut self) -> wry::Result<()> {
        let Some(card) = self.cards.open.take() else { return Ok(()) };
        OPEN.set(false);
        if let Some(front) = self.factory.command_bar.get().filter(|_| self.command_bar.is_none()) {
            front.set_visible(false)?;
        }
        self.call_shell("cardClosed", &card.rest.number)
    }

    /// Goes to what the card is about.
    pub fn take_card(&mut self, target: Target) -> wry::Result<bool> {
        self.hide_card()?;
        self.run(match target {
            Target::Tab(id) => Command::SelectTab(id),
            Target::Pull(url) => Command::OpenLive(url),
            Target::Link(url) => Command::OpenInNewTab(url),
        })
    }

    /// The pull request that the card is about.
    pub fn carded_pull(&self) -> Option<&str> {
        match &self.cards.open.as_ref()?.rest.target {
            Target::Pull(url) => Some(url),
            Target::Tab(_) | Target::Link(_) => None,
        }
    }

    fn card_content<'a>(&'a self, rest: &'a Rest, width: f64) -> Option<Content<'a>> {
        let space = self.spaces.iter().find(|space| space.id == self.space).filter(|_| self.has_spaces());
        let mut content = Content {
            number: rest.number,
            target: &rest.target,
            width,
            dark: space.and_then(|space| space.dark),
            title: "",
            site: String::new(),
            facts: Vec::new(),
            heading: None,
            lines: Vec::new(),
            text: None,
            note: None,
        };
        match &rest.target {
            Target::Link(url) => {
                content.title = "What is behind this link";
                content.site = Url::parse(url).ok().and_then(|url| Some(url.host_str()?.to_owned())).unwrap_or_default();
                match self.summaries.of(url)? {
                    Summary::Waiting => content.note = Some("Reading the page…"),
                    Summary::Known(text) => content.text = Some(text),
                    Summary::Failed => content.note = Some("This page does not tell enough without opening it."),
                }
            }
            Target::Pull(url) => {
                let pull = self.live.pull(url)?;
                content.title = &pull.title;
                content.site = pull.note.clone();
                if let Some(author) = &pull.author {
                    let text = format!("Opened by {author}");
                    content.facts.push(Fact { text, time: pull.opened.as_deref().and_then(Time::read) });
                }
                if !self.private {
                    match self.live.details(url) {
                        Known::Yes(lines) => {
                            let facts = lines.iter().map(|text| Fact { text: text.clone(), time: None });
                            content.facts.extend(facts);
                        }
                        Known::NotYet => content.note = Some("Asking GitHub…"),
                        Known::No => content.note = Some("GitHub does not tell more right now."),
                    }
                }
            }
            Target::Tab(id) => {
                let index = self.position(*id)?;
                let tab = &self.tabs[index];
                content.title = if tab.title.is_empty() { "New tab" } else { &tab.title };
                let address = Url::parse(tab.address()).ok().filter(|_| tab.address() != START);
                content.site = address.and_then(|url| Some(url.host_str()?.to_owned())).unwrap_or_default();
                content.facts.push(if self.on_screen().contains(&index) {
                    Fact { text: "On screen now".into(), time: None }
                } else {
                    Fact { text: "Last used".into(), time: Some(Time::Number(tab.used as f64 * 1000.0)) }
                });
                if tab.sleeping {
                    content.facts.push(Fact { text: "Sleeps to save memory".into(), time: None });
                }
                if !self.private {
                    self.add_events(&mut content, tab, rest);
                    self.add_mail(&mut content, tab);
                }
            }
        }
        Some(content)
    }

    fn add_events(&self, content: &mut Content, tab: &Tab, rest: &Rest) {
        if !calendar::is_calendar(tab.address()) || !self.calendar.is_chosen() {
            return;
        }
        content.heading = Some("Next 24 hours");
        match &rest.events {
            Some(events) if events.is_empty() => content.note = Some("Nothing in the next 24 hours"),
            Some(events) => {
                let line = |Event { title, start }: &Event| Line {
                    title: one_line(title, MAX_TEXT),
                    detail: String::new(),
                    time: Some(Time::Number(*start)),
                };
                content.lines = events.iter().map(line).collect();
            }
            None => content.note = Some(self.calendar.problem().unwrap_or("Reading your calendar…")),
        }
    }

    fn add_mail(&self, content: &mut Content, tab: &Tab) {
        let Some(feed) = feed_of(tab) else { return };
        let Some(mail) = self.cards.mail.as_ref().filter(|mail| mail.tab == tab.id && mail.feed == feed) else { return };
        content.heading = Some("Unread mail");
        match &mail.state {
            MailState::Waiting => content.note = Some("Asking Gmail…"),
            MailState::Known(lines) if lines.is_empty() => content.note = Some("No unread messages"),
            MailState::Known(lines) => content.lines = lines.clone(),
            MailState::Failed => content.note = Some("Gmail does not tell right now."),
        }
    }

    /// Asks Gmail for the unread messages if this is its tab, unless that has just happened.
    fn ask_for_mail(&mut self, index: usize) {
        let tab = &self.tabs[index];
        // The page of a sleeping tab cannot answer.
        let (Some(feed), Some(page), false) = (feed_of(tab), &tab.page, tab.sleeping) else { return };
        let is_recent = |mail: &Mail| mail.tab == tab.id && mail.feed == feed && mail.since.elapsed() < MAIL_LIFETIME;
        if self.cards.mail.as_ref().is_some_and(is_recent) {
            return;
        }
        let state = match platform::run_script(&page.webview, &mail_script(&feed), false, |_| ()) {
            Ok(()) => MailState::Waiting,
            Err(error) => {
                eprintln!("alp: cannot ask Gmail: {error}");
                MailState::Failed
            }
        };
        let (sender, answers) = mpsc::channel();
        let now = Instant::now();
        self.cards.mail = Some(Mail { tab: tab.id, feed, since: now, next: now + MAIL_CHECK, sender, answers, state });
    }

    /// Forgets the messages in a tab that goes to another page, or those in any. The next ones may be of another
    /// account.
    pub fn forget_mail(&mut self, id: Option<TabId>) -> wry::Result<()> {
        let mail = self.cards.mail.take_if(|mail| id.is_none_or(|id| mail.tab == id));
        if mail.is_some() { self.fill_card() } else { Ok(()) }
    }

    /// Closes a card that the mouse has left, and gets what is missing in one. Returns when to call this again, unless
    /// there is nothing to wait for.
    pub fn update_cards(&mut self) -> wry::Result<Option<Instant>> {
        let now = Instant::now();
        let mut next = self.cards.open.as_ref().and_then(|card| card.leaves);
        if next.is_some_and(|due| due <= now) {
            self.hide_card()?;
            next = None;
        }
        let Some(mail) = self.cards.mail.as_mut().filter(|mail| matches!(mail.state, MailState::Waiting)) else {
            return Ok(next);
        };
        let answer = mail.answers.try_iter().find_map(|answer| serde_json::from_str::<Option<String>>(&answer).ok()?);
        let tab = self.tabs.iter().find(|tab| tab.id == mail.tab);
        let page = tab.and_then(|tab| tab.page.as_ref()).filter(|_| mail.since.elapsed() < MAIL_PATIENCE);
        if answer.is_some() || page.is_none() {
            let lines = answer.and_then(|feed| read_feed(&feed));
            mail.state = lines.map_or(MailState::Failed, MailState::Known);
            self.fill_card()?;
            return Ok(next);
        }
        if let Some(page) = page.filter(|_| mail.next <= now) {
            mail.next = now + MAIL_CHECK;
            let sender = mail.sender.clone();
            platform::run_script(&page.webview, "window.alpMail?.text ?? null", false, move |answer| {
                let _ = sender.send(answer);
            })?;
        }
        Ok(Some(next.map_or(mail.next, |next| next.min(mail.next))))
    }
}

/// The address for the unread messages of a pinned tab, once its page is there.
fn feed_of(tab: &Tab) -> Option<String> {
    let is_ready = tab.pinned && tab.page.is_some() && !tab.loading;
    if is_ready { mail_feed(&tab.url) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_only_gmail() {
        let feed = |page| mail_feed(page).unwrap_or_default();
        assert_eq!(feed("https://mail.google.com/mail/u/1/#inbox"), "/mail/u/1/feed/atom");
        assert_eq!(feed("https://mail.google.com/mail/"), "/mail/u/0/feed/atom");
        for page in [
            "",
            "http://mail.google.com/mail/u/0/",
            "https://mail.google.com:8443/mail/u/0/",
            "https://mail.google.com.evil.test/mail/u/0/",
            "https://mail.google.com/chat/u/0/",
            "https://mail.google.com/mail/u/0/d/AEoRXR/",
        ] {
            assert_eq!(feed(page), "", "{page}");
        }
        assert_eq!(feed("https://mail.google.com/mail/u/x%22/"), "/mail/u/0/feed/atom");
    }

    #[test]
    fn reads_only_messages() {
        let entry = |title: &str, name: &str, time: &str| {
            format!(
                "<entry><title>{title}</title><summary>Hi</summary><link href=\"x\"/><issued>{time}</issued>\
                 <author><name>{name}</name><email>a@b.test</email></author></entry>"
            )
        };
        let feed = |entries: &str| {
            let start = "<?xml version=\"1.0\"?><feed version=\"0.3\"><title>Inbox</title><fullcount>9</fullcount>";
            read_feed(&format!("{start}{entries}</feed>"))
        };
        let line = |title: &str, detail: &str, time: Option<&str>| Line {
            title: title.into(),
            detail: detail.into(),
            time: time.map(|time| Time::Text(time.into())),
        };
        let time = "2026-12-24T18:00:00Z";
        assert_eq!(
            feed(&[
                entry("Tea &amp; cake &#x202e;&#128512;", "Ann &lt;3", time),
                entry("", "", "yesterday"),
                entry("<b>x</b>", "Bob", time),
                entry("&bad;", "Bob", time),
                "<entry><title>cut".to_owned(),
            ]
            .concat()),
            Some(vec![line("Ann <3", "Tea & cake 😀", Some(time)), line("a@b.test", "(no subject)", None)])
        );
        assert_eq!(feed(&entry("a", "b", time).repeat(30)).unwrap().len(), MAX_MESSAGES);
        assert_eq!(feed(&entry(&"ä".repeat(9000), "b", time)).unwrap()[0].detail.chars().count(), MAX_TEXT + 1);
        assert_eq!(feed(""), Some(Vec::new()));
        for other in ["", "<html><body><entry>", "<?xml version=\"1.0\"?><rss/>"] {
            assert_eq!(read_feed(other), None, "{other}");
        }
    }

    #[test]
    fn keeps_cards_in_the_window() {
        let window = Area { x: 0.0, y: 0.0, width: 900.0, height: 600.0 };
        let rest = |left, top, bottom| Rest {
            number: 1,
            target: Target::Tab(1),
            left,
            top,
            bottom,
            keyboard: false,
            events: None,
        };
        let area = |x, y, width, height| Area { x, y, width, height };
        assert_eq!(place(&rest(8.0, 200.0, 236.0), window, Some(250.0), 100.0), area(254.0, 200.0, 320.0, 100.0));
        assert_eq!(place(&rest(8.0, 560.0, 596.0), window, Some(250.0), 100.0), area(254.0, 492.0, 320.0, 100.0));
        assert_eq!(place(&rest(6.0, 6.0, 38.0), window, None, 100.0), area(8.0, 42.0, 320.0, 100.0));
        assert_eq!(place(&rest(800.0, 6.0, 38.0), window, None, 900.0), area(572.0, 42.0, 320.0, 550.0));
        let small = Area { width: 480.0, height: 320.0, ..window };
        assert_eq!(place(&rest(8.0, 100.0, 136.0), small, Some(288.0), 900.0), area(292.0, 8.0, 180.0, 304.0));
    }
}
