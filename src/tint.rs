// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The colors of a toolbar that looks like the website. The text on it stays readable, whatever the website chooses.

use serde::Serialize;

/// The contrast that the guidelines for accessible websites ask for.
const MIN_CONTRAST: f64 = 4.5;
const BLACK: Color = Color([0; 3]);
const WHITE: Color = Color([255; 3]);

/// Red, green and blue.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color(pub [u8; 3]);

/// The colors of the toolbar, for its styles.
#[derive(Debug, PartialEq, Serialize)]
pub struct Tint {
    strip: String,
    bar: String,
    field: String,
    hover: String,
    text: String,
    muted: String,
    /// Whether the text is light.
    dark: bool,
}

impl Color {
    /// Reads a color such as `#1f4fe0`. The website may have sent anything.
    #[cfg(any(not(target_os = "macos"), test))]
    pub fn read(text: &str) -> Option<Self> {
        let digits = text.strip_prefix('#')?;
        if digits.len() != 6 || !digits.bytes().all(|digit| digit.is_ascii_hexdigit()) {
            return None;
        }
        let [_, red, green, blue] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
        Some(Self([red, green, blue]))
    }

    /// Makes a color of parts from 0 to 1. `None` if one can see through it.
    #[cfg(not(windows))]
    pub fn of_parts([red, green, blue, opacity]: [f64; 4]) -> Option<Self> {
        let part = |part: f64| (part.clamp(0.0, 1.0) * 255.0).round() as u8;
        (opacity > 0.99).then(|| Self([red, green, blue].map(part)))
    }

    /// Mixes this with a share of another color.
    fn mix(self, other: Self, share: f64) -> Self {
        let mix = |index: usize| {
            let (own, other) = (f64::from(self.0[index]), f64::from(other.0[index]));
            (own + (other - own) * share).round() as u8
        };
        Self([mix(0), mix(1), mix(2)])
    }

    /// How bright it looks, from 0 to 1.
    fn luminance(self) -> f64 {
        let [red, green, blue] = self.0.map(|part| {
            let part = f64::from(part) / 255.0;
            if part <= 0.04045 { part / 12.92 } else { ((part + 0.055) / 1.055).powf(2.4) }
        });
        0.2126 * red + 0.7152 * green + 0.0722 * blue
    }

    fn contrast(self, other: Self) -> f64 {
        let (one, two) = (self.luminance() + 0.05, other.luminance() + 0.05);
        one.max(two) / one.min(two)
    }

    fn css(self) -> String {
        let [red, green, blue] = self.0;
        format!("#{red:02x}{green:02x}{blue:02x}")
    }
}

impl Tint {
    /// The colors for a website with this one, or `None` if text would be hard to read.
    pub fn of(bar: Color) -> Option<Self> {
        const HOVER: f64 = 0.12;
        let dark = bar.contrast(WHITE) >= bar.contrast(BLACK);
        let text = if dark { WHITE } else { BLACK };
        // The parts of the toolbar differ a little. Away from the color of the text, that is easier to read, but
        // almost black or white has no room there.
        let luminance = bar.luminance();
        let shift = match dark {
            true if luminance > 0.03 => BLACK,
            false if luminance > 0.6 => BLACK,
            _ => WHITE,
        };
        let (strip, field) = (bar.mix(shift, 0.16), bar.mix(shift, 0.09));
        let below = [bar, strip, field].into_iter().flat_map(|color| [color, color.mix(shift, HOVER)]);
        let below: Vec<Color> = below.collect();
        let is_readable = |text: Color| below.iter().all(|below| text.contrast(*below) >= MIN_CONTRAST);
        if !is_readable(text) {
            return None;
        }
        let muted = [0.35, 0.25, 0.15, 0.05].into_iter().map(|share| text.mix(bar, share)).find(|text| is_readable(*text));
        let [part, ..] = shift.0;
        Some(Self {
            strip: strip.css(),
            bar: bar.css(),
            field: field.css(),
            hover: format!("rgb({part} {part} {part} / {HOVER})"),
            text: text.css(),
            muted: muted.unwrap_or(text).css(),
            dark,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_plain_colors() {
        assert_eq!(Color::read("#1f4FE0"), Some(Color([0x1f, 0x4f, 0xe0])));
        for text in ["", "#fff", "red", "#+12345", "#1f4fe0;", "rgba(0, 0, 0, 0)", "url(https://evil.test/)", "#ääö"] {
            assert_eq!(Color::read(text), None, "{text}");
        }
    }

    #[test]
    fn text_is_readable_on_every_color() {
        let steps = || (0..=255).step_by(15);
        for color in steps().flat_map(|r| steps().flat_map(move |g| steps().map(move |b| Color([r, g, b])))) {
            let Some(tint) = Tint::of(color) else { panic!("{color:?} has no readable text") };
            let read = |text: &str| Color::read(text).unwrap();
            for below in [&tint.strip, &tint.bar, &tint.field] {
                for text in [&tint.text, &tint.muted] {
                    assert!(read(text).contrast(read(below)) >= MIN_CONTRAST, "{text} on {below}");
                }
            }
            assert_ne!(tint.strip, tint.bar, "nobody can see which tab is active");
        }
    }

    #[test]
    fn chooses_light_text_for_dark_colors() {
        let is_dark = |color| Tint::of(Color(color)).unwrap().dark;
        assert!(is_dark([0, 0, 0]) && is_dark([0x1f, 0x4f, 0xe0]) && is_dark([0x24, 0x29, 0x2f]));
        assert!(!is_dark([255, 255, 255]) && !is_dark([0xff, 0xd9, 0x00]));
    }
}
