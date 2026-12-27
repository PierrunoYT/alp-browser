// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Text that others have written, such as websites.

/// Whether a character is invisible or changes the direction of the text around it. With those, a text can look like
/// another one.
pub fn is_hidden(character: char) -> bool {
    character.is_control()
        || matches!(
            character,
            '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}'
        )
}

/// The text as one line without such characters, cut after that many.
pub fn one_line(text: &str, max: usize) -> String {
    let words = text.split_whitespace().map(|word| word.chars().filter(|char| !is_hidden(*char)).collect());
    let words: Vec<String> = words.filter(|word: &String| !word.is_empty()).collect();
    let mut line = words.join(" ");
    if let Some((end, _)) = line.char_indices().nth(max) {
        line.truncate(end);
        line.push('…');
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_only_what_the_user_can_see() {
        assert_eq!(one_line(" Red\n\tferret\u{202e}fdp.exe\u{200b} \u{200b} ", 40), "Red ferretfdp.exe");
        assert_eq!(one_line("äöü", 2), "äö…");
        assert_eq!(one_line("äöü", 3), "äöü");
    }
}
