// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Links that go to a quote on a page. Browsers look for the text behind `#:~:text=`, scroll there and mark it. They
//! take the first place that fits, so the link gets the words around the quote if it is not the first such text.

use std::ops::Range;

use serde::Deserialize;

use crate::{App, TabId, UserEvent, platform};

/// A function that reads the selected text and what is around it.
const SCRIPT: &str = include_str!("quote.js");
/// Remembers the selected text while the user is in the toolbar.
#[cfg(target_os = "macos")]
const KEEPER: &str = include_str!("selection.js");
/// How many letters to read of the selection, and of the page before it.
const MAX_TEXT: usize = 300_000;
/// Browsers do not find longer texts at once, so the link names their start and end.
const MAX_WHOLE: usize = 300;
/// How many words of the start and the end, which are more if there are several such places.
const WORDS: [usize; 5] = [3, 4, 6, 8, 12];
/// How many words around the quote are part of the link at most.
const MAX_CONTEXT: usize = 12;

/// What the page says, with each of its blocks on a line of its own. It may say anything.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Selection {
    before: String,
    text: String,
    after: String,
}

/// The places in the text of the page that the link names.
#[derive(Clone, Debug, PartialEq)]
struct Quote {
    prefix: Option<Range<usize>>,
    start: Range<usize>,
    end: Option<Range<usize>>,
    suffix: Option<Range<usize>>,
}

/// Whether the letter is a word or a part of one that spaces do not separate from the next.
fn is_alone(letter: char) -> bool {
    matches!(letter, '\u{e00}'..='\u{eff}' | '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}'
        | '\u{20000}'..='\u{3ffff}')
}

fn is_letter(letter: char) -> bool {
    (letter.is_alphanumeric() || letter == '_') && !is_alone(letter)
}

/// Whether a word starts, ends or is over here. Browsers only find whole words.
fn is_edge(page: &str, at: usize) -> bool {
    let (mut before, mut after) = (page[..at].chars().rev(), page[at..].chars());
    let (Some(left), Some(right)) = (before.next(), after.next()) else { return true };
    // Such as in `don't` and `3.14`.
    let is_inside = |sign: char, one: Option<char>, other: char| match sign {
        '\'' | '’' | '.' => one.is_some_and(is_letter) && is_letter(other),
        ',' => one.is_some_and(|letter| letter.is_ascii_digit()) && other.is_ascii_digit(),
        _ => false,
    };
    !(is_letter(left) && is_letter(right) || is_inside(left, before.next(), right) || is_inside(right, after.next(), left))
}

/// Browsers ignore the case. All letters keep their place.
fn fold(text: &str) -> String {
    let small = |letter: char| {
        let mut small = letter.to_lowercase();
        let first = small.next().filter(|small| small.len_utf8() == letter.len_utf8());
        first.filter(|_| small.next().is_none()).unwrap_or(letter)
    };
    text.chars().map(small).collect()
}

/// The next place with these whole words.
fn find(page: &str, words: &str, from: usize) -> Option<usize> {
    let mut from = from;
    loop {
        let at = from + page[from..].find(words)?;
        if is_edge(page, at) && is_edge(page, at + words.len()) {
            return Some(at);
        }
        from = after_letter(page, at);
    }
}

fn after_letter(page: &str, at: usize) -> usize {
    at + page[at..].chars().next().map_or(0, char::len_utf8)
}

/// The place that a browser goes to.
fn target(page: &str, quote: &Quote) -> Option<Range<usize>> {
    let text = |place: &Range<usize>| &page[place.clone()];
    let next_word = |at: usize| page.len() - page[at..].trim_start().len();
    let is_at = |at: usize, words: &str| page[at..].starts_with(words) && is_edge(page, at + words.len());
    let fits = |end: usize| quote.suffix.as_ref().is_none_or(|suffix| is_at(next_word(end), text(suffix)));
    let mut from = 0;
    loop {
        let start = match &quote.prefix {
            Some(prefix) => {
                let at = find(page, text(prefix), from)?;
                from = after_letter(page, at);
                let start = next_word(at + prefix.len());
                if !is_at(start, text(&quote.start)) {
                    continue;
                }
                start
            }
            None => {
                let at = find(page, text(&quote.start), from)?;
                from = after_letter(page, at);
                at
            }
        };
        let mut end = start + quote.start.len();
        let Some(last) = &quote.end else {
            if fits(end) {
                return Some(start..end);
            }
            continue;
        };
        loop {
            let at = find(page, text(last), end)?;
            if fits(at + last.len()) {
                return Some(start..at + last.len());
            }
            end = after_letter(page, at);
        }
    }
}

/// Where words end in a line, counted from its start.
fn word_ends(line: &str) -> impl DoubleEndedIterator<Item = usize> {
    let ends = move |(at, letter): (usize, char)| {
        let end = at + letter.len_utf8();
        let is_end = letter != ' ' && (is_alone(letter) || line[end..].chars().next().is_none_or(|next| next == ' '));
        is_end.then_some(end)
    };
    line.char_indices().filter_map(ends)
}

/// The first words of the first line in this part of the page.
fn first_words(page: &str, part: Range<usize>, count: usize) -> Option<Range<usize>> {
    let text = &page[part.clone()];
    let line = text.trim_start();
    let start = part.end - line.len();
    let line = line.lines().next()?;
    let end = word_ends(line).take(count).last()?;
    Some(start..start + end)
}

/// The last words of the last line in this part of the page.
fn last_words(page: &str, part: Range<usize>, count: usize) -> Option<Range<usize>> {
    let text = page[part.clone()].trim_end();
    let line = text.lines().next_back()?;
    let end = part.start + text.len();
    // The words start where the one before them ends.
    let before = word_ends(line).rev().nth(count).unwrap_or(0);
    let words = line[before..].trim_start();
    (!words.is_empty()).then(|| end - words.len()..end)
}

/// Finds a quote that leads to this part of the page and nowhere else, with as few words as possible.
fn quote(page: &str, part: Range<usize>) -> Option<Quote> {
    let is_right = |quote: &Quote| target(page, quote).as_ref() == Some(&part);
    let text = &page[part.clone()];
    let whole = Quote { prefix: None, start: part.clone(), end: None, suffix: None };
    let shortened = |count| {
        let (start, end) = (first_words(page, part.clone(), count)?, last_words(page, part.clone(), count)?);
        (start.end <= end.start).then(|| Quote { start, end: Some(end), ..whole.clone() })
    };
    let is_short = !text.contains('\n') && text.chars().count() <= MAX_WHOLE;
    let quotes: Vec<Quote> = if is_short { vec![whole.clone()] } else { WORDS.into_iter().filter_map(shortened).collect() };
    if let Some(quote) = quotes.iter().find(|quote| is_right(quote)) {
        return Some(quote.clone());
    }
    let mut quote = quotes.into_iter().nth(1).unwrap_or(whole);
    for count in 1..=MAX_CONTEXT {
        let (prefix, suffix) = (last_words(page, 0..part.start, count), first_words(page, part.end..page.len(), count));
        for (prefix, suffix) in [(prefix.clone(), None), (None, suffix.clone()), (prefix, suffix)] {
            quote = Quote { prefix, suffix, ..quote };
            if is_right(&quote) {
                return Some(quote);
            }
        }
    }
    // The same text is around several of them, so the link goes to the first.
    Some(quote)
}

/// `-`, `&` and `,` have a meaning in such a link, and programs that find links in a text leave out signs at the end.
fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() { escaped.push(byte.into()) } else { escaped += &format!("%{byte:02X}") }
    }
    escaped
}

/// Makes the link, or nothing if no text is selected.
fn link(url: &str, Selection { before, text, after }: Selection) -> Option<String> {
    let mut start = before.len() + text.len() - text.trim_start().len();
    let mut end = before.len() + text.trim_end().len();
    if text.trim().is_empty() {
        return None;
    }
    let page = before + &text + &after;
    // The user may have started in the middle of a word.
    while !is_edge(&page, start) {
        start -= page[..start].chars().next_back()?.len_utf8();
    }
    while !is_edge(&page, end) {
        end = after_letter(&page, end);
    }
    let Quote { prefix, start, end, suffix } = quote(&fold(&page), start..end)?;
    let part = |place: Range<usize>| escape(&page[place]);
    let parts = [
        prefix.map(|prefix| part(prefix) + "-"),
        Some(part(start)),
        end.map(part),
        suffix.map(|suffix| format!("-{}", part(suffix))),
    ];
    let parts: Vec<String> = parts.into_iter().flatten().collect();
    let (page, fragment) = url.split_once('#').unwrap_or((url, ""));
    // The page may have come from such a link itself.
    let fragment = fragment.split(":~:").next().unwrap_or_default();
    Some(format!("{page}#{fragment}:~:text={}", parts.join(",")))
}

impl App {
    /// Makes sure that a page that has loaded still knows its selected text when the user goes to the toolbar.
    #[cfg(target_os = "macos")]
    pub fn keep_selection(&self, index: usize) -> wry::Result<()> {
        let Some(page) = &self.tabs[index].page else { return Ok(()) };
        platform::run_script(&page.webview, KEEPER.trim_end(), false, |_| ())
    }

    /// Asks the page on screen for the selected text, which `quote_read` gets.
    pub fn copy_quote(&self) -> wry::Result<()> {
        let tab = &self.tabs[self.active];
        let Some(url) = tab.lasting_url().filter(|url| url.starts_with("http")) else {
            return self.notify("There is no website on screen");
        };
        let (id, url, events) = (tab.id, url.into_owned(), self.factory.proxy.clone());
        platform::run_script(tab.webview(), &format!("({})({MAX_TEXT})", SCRIPT.trim_end()), false, move |answer| {
            let _ = events.send_event(UserEvent::QuoteRead { id, url: url.clone(), answer });
        })
    }

    pub fn quote_read(&self, id: TabId, url: &str, answer: &str) -> wry::Result<()> {
        let tab = &self.tabs[self.active];
        if tab.id != id || tab.lasting_url().as_deref() != Some(url) {
            return self.notify("The page has changed. Copy the link again.");
        }
        let selection: Option<Selection> = serde_json::from_str(answer).unwrap_or_default();
        match selection.and_then(|selection| link(&self.to_copy(url), selection)) {
            Some(link) => self.copy(&link, "a link to the selected text"),
            None => self.notify("Select some text on the page first"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Selects what is between the brackets.
    fn select(page: &str) -> Selection {
        let (before, rest) = page.split_once('[').unwrap();
        let (text, after) = rest.split_once(']').unwrap();
        Selection { before: before.into(), text: text.into(), after: after.into() }
    }

    #[track_caller]
    fn check(page: &str, expected: &str) {
        let link = link("https://a.test/", select(page)).unwrap();
        assert_eq!(link.strip_prefix("https://a.test/#:~:text="), Some(expected), "{page}");
    }

    #[test]
    fn names_the_whole_quote_if_it_is_the_first() {
        check("The [red ferret] sleeps. The red ferret eats.", "red%20ferret");
        check("Title\nA [ferret ]\nand more", "ferret");
        check("[Größe, a-b & c]", "Gr%C3%B6%C3%9Fe%2C%20a%2Db%20%26%20c");
        check("It [does. ]Then", "does%2E");
    }

    #[test]
    fn completes_words() {
        check("The red f[erret sle]eps.", "ferret%20sleeps");
        check("I do[n]’t know", "don%E2%80%99t");
        check("Pi is 3.[1]4.", "3%2E14");
        check("a-[b]-c", "b");
        check("東京[都]に", "%E9%83%BD");
    }

    #[test]
    fn adds_only_the_words_around_that_it_needs() {
        check("A red ferret, a blue [ferret] and a green ferret", "blue-,ferret");
        check("one ferret eats, one [ferret] sleeps", "ferret,-sleeps");
        check("one ferret eats, one ferret sleeps, one [Ferret] eats", "sleeps%2C%20one-,Ferret");
        // The words around it can be in other blocks.
        check("ferret\nBlue\n[ferret]\nRed", "Blue-,ferret");
        // This is only a part of another word.
        check("ferrets are not a [ferret].", "ferret");
        // The same word can be next to it.
        check("ferret\n[ferret]", "ferret-,ferret");
    }

    #[test]
    fn names_the_start_and_end_of_a_long_quote() {
        check("[One two three four.\nMiddle\nFive six seven eight]", "One%20two%20three,six%20seven%20eight");
        check("[Title\nText of it]", "Title,Text%20of%20it");
        check("one two three four. [One two three five\nand the end of this] it", "One%20two%20three%20five,the%20end%20of%20this");
        // The same end comes before that one.
        check("[a b c\nthe end of it\nis not the end of it]", "a%20b%20c,is%20not%20the%20end%20of%20it");
        check("[a\nend\nend]\nb", "a,end,-b");
        let long = format!("[{}]", "ferret and ".repeat(60).trim_end());
        let found = link("https://a.test/", select(&long)).unwrap();
        assert!(found.len() < 400, "{found}");
        check(&format!("[{}]", "a".repeat(400)), &"a".repeat(400));
    }

    #[test]
    fn keeps_the_address() {
        let link = |url| link(url, select("[a]")).unwrap();
        assert_eq!(link("https://a.test/b?c=d"), "https://a.test/b?c=d#:~:text=a");
        assert_eq!(link("https://a.test/#part"), "https://a.test/#part:~:text=a");
        assert_eq!(link("https://a.test/#part:~:text=b"), "https://a.test/#part:~:text=a");
        assert_eq!(link("https://a.test/#:~:text=b"), "https://a.test/#:~:text=a");
        assert_eq!(link("https://a.test/b:~:c?d=:~:e"), "https://a.test/b:~:c?d=:~:e#:~:text=a");
        // Alp opens it as it is.
        let link = link("https://a.test/b");
        assert_eq!(crate::address::resolve(&link, Default::default()), Some(link));
    }

    #[test]
    fn needs_a_text_and_survives_any() {
        for page in ["a[]b", "a[ \n ]b", "[]"] {
            assert_eq!(link("https://a.test/", select(page)), None, "{page}");
        }
        for page in ["[…]", "\u{301}[\u{301}]\u{301}", "'[']'", ".[.a.].", "[İ]i\u{307} ß[ẞ]", "a\n[\n\nb\n]\n"] {
            assert!(link("https://a.test/", select(page)).is_some(), "{page}");
        }
        let same = format!("{}[a]{}", "a ".repeat(50_000), " a".repeat(500));
        assert!(link("https://a.test/", select(&same)).is_some());
    }
}
