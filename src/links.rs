// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Links as Markdown, to paste them into other programs.

/// A link with this text, or with its address if there is none.
pub fn markdown(title: &str, url: &str) -> String {
    let title = if title.trim().is_empty() { url } else { title.trim() };
    let mut text = String::with_capacity(title.len());
    for character in title.chars() {
        match character {
            '\\' | '[' | ']' | '`' | '*' | '_' | '<' => text.extend(['\\', character]),
            character if character.is_control() => text.push(' '),
            character => text.push(character),
        }
    }
    // Otherwise, a parenthesis in the address would end the link.
    let url = url.replace('(', "%28").replace(')', "%29").replace(' ', "%20");
    format!("[{text}]({url})")
}

/// A list of links, one per line.
pub fn list<'a>(links: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    links.map(|(title, url)| format!("- {}\n", markdown(title, url))).collect()
}

/// Text for the title of a section.
pub fn heading(level: usize, text: &str) -> String {
    format!("{} {}\n\n", "#".repeat(level), text.replace(['\n', '\r'], " ").trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_brackets_from_breaking_links() {
        assert_eq!(markdown("News", "https://news.test/"), "[News](https://news.test/)");
        assert_eq!(
            markdown("[1] a_b\nc", "https://wiki.test/Rust_(language)"),
            r"[\[1\] a\_b c](https://wiki.test/Rust_%28language%29)",
        );
        assert_eq!(markdown(" ", "https://news.test/"), "[https://news.test/](https://news.test/)");
        assert_eq!(list([("A", "https://a.test/")].into_iter()), "- [A](https://a.test/)\n");
    }
}
