// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Sums in the address bar and the command bar.

use std::net::Ipv4Addr;

/// Longer texts are no sums that somebody types.
const MAX_LENGTH: usize = 500;
/// How deep parentheses, signs and powers can be in each other.
const MAX_DEPTH: usize = 50;
/// How many digits a result shows. The last ones that the computer knows are not exact.
const DIGITS: usize = 15;

/// The result of a sum, or `None` if the text is none, or could also be an address, a date, a phone number or
/// another search. An equals sign at the end makes clear that it is one.
pub fn calculate(input: &str) -> Option<String> {
    let input = input.trim();
    if input.len() > MAX_LENGTH {
        return None;
    }
    let (sum, is_certain) = match input.strip_suffix('=') {
        Some(sum) => (sum.trim_end(), true),
        None => (input, false),
    };
    let tokens = tokens(sum)?;
    if !is_certain && is_ambiguous(sum) {
        return None;
    }
    let mut parser = Parser { tokens: &tokens, depth: 0, operations: 0 };
    let result = parser.sum()?.number;
    if !parser.tokens.is_empty() || parser.operations == 0 || !result.is_finite() {
        return None;
    }
    let result = show(result);
    // Somebody who types a comma before decimals also wants one. Several in a number separate thousands.
    let mut commas = sum.split(|part: char| !part.is_ascii_digit() && part != ',').map(|part| part.matches(',').count());
    let has_comma = !sum.contains('.') && commas.any(|count| count == 1);
    Some(if has_comma { result.replace('.', ",") } else { result })
}

/// Whether the text could also be something like `24/7`, `120/80`, `2026-12-27`, `555-1234` or `8.5x11`. These have no
/// spaces, and the same sign between all their numbers.
fn is_ambiguous(sum: &str) -> bool {
    let Some(sign) = sum.chars().find(|sign| "-−/xX×".contains(*sign)) else { return false };
    let parts: Vec<&str> = sum.split(sign).map(|part| part.strip_suffix('%').unwrap_or(part)).collect();
    let is_number = |part: &&str| {
        !part.is_empty() && part.chars().all(|character| character.is_ascii_digit() || ".,".contains(character))
    };
    if !parts.iter().all(is_number) {
        return false;
    }
    let is_whole = parts.iter().all(|part| part.bytes().all(|byte| byte.is_ascii_digit()));
    let number = |part: &str| part.replace(',', ".").parse::<f64>().unwrap_or_default();
    match (sign, &*parts) {
        ('-' | '−', [first, second]) => {
            // A range, a phone number, a score or a day.
            let is_short = first.len() <= 2 && second.len() <= 2;
            number(first) <= number(second) || is_whole && (is_short || first.len() > 3 || second.len() > 3)
        }
        ('/', [first, second]) => {
            let is_year = |part: &str| part.len() == 4 && (part.starts_with("19") || part.starts_with("20"));
            is_whole && (first.len() <= 3 && second.len() <= 3 || is_year(first) || is_year(second))
        }
        // A size.
        ('x' | 'X' | '×', _) => true,
        _ => is_whole,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Token {
    Number(f64),
    Plus,
    Minus,
    Times,
    Divide,
    Power,
    Percent,
    Open,
    Close,
}

fn tokens(sum: &str) -> Option<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut rest = sum;
    while let Some(character) = rest.chars().next() {
        if character.is_ascii_digit() || ".,".contains(character) {
            let is_part = |part: char| part.is_ascii_digit() || ".,'’".contains(part);
            let (text, after) = rest.split_at(rest.find(|part: char| !is_part(part)).unwrap_or(rest.len()));
            // This is how programmers write other numbers.
            if text == "0" && after.starts_with(['x', 'X']) {
                return None;
            }
            tokens.push(Token::Number(number(text)?));
            rest = after;
            continue;
        }
        if let Some(after) = rest.strip_prefix("of").filter(|_| tokens.last() == Some(&Token::Percent)) {
            tokens.push(Token::Times);
            rest = after;
            continue;
        }
        rest = &rest[character.len_utf8()..];
        tokens.push(match character {
            ' ' | '\t' | '\u{a0}' | '\u{202f}' => continue,
            '+' => Token::Plus,
            '-' | '−' => Token::Minus,
            '*' | '×' | 'x' | 'X' => Token::Times,
            '/' | '÷' => Token::Divide,
            '^' => Token::Power,
            '%' => Token::Percent,
            '(' => Token::Open,
            ')' => Token::Close,
            _ => return None,
        });
    }
    Some(tokens)
}

/// Reads a number with a point or a comma before its decimals. `'` can separate thousands, and the other one of the
/// two signs, too. It is unclear what `1,234` means, so that is none.
fn number(text: &str) -> Option<f64> {
    if text.parse::<Ipv4Addr>().is_ok() {
        return None;
    }
    let is_digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let last = text.rfind(['.', ',']);
    let is_thousands = |sign: char| text.matches(sign).count() > 1;
    let (whole, decimals) = match last {
        Some(place) if !is_thousands(text[place..].chars().next()?) => (&text[..place], Some(&text[place + 1..])),
        _ => (text, None),
    };
    if decimals.is_some_and(|decimals| !is_digits(decimals)) {
        return None;
    }
    let mut groups = whole.split(['.', ',', '\'', '’']);
    let first = groups.next()?;
    let mut digits = first.to_owned();
    let mut separators = whole.chars().filter(|character| !character.is_ascii_digit());
    if let Some(separator) = separators.next() {
        let is_same = separators.all(|other| other == separator);
        // A list of versions or an address has other parts.
        if !is_same || !(1..=3).contains(&first.len()) || text[whole.len()..].starts_with(separator) {
            return None;
        }
        for group in groups {
            if group.len() != 3 {
                return None;
            }
            digits += group;
        }
    } else if let Some(decimals) = decimals
        && text[whole.len()..].starts_with(',')
        && decimals.len() == 3
        && (1..=3).contains(&first.len())
        && first != "0"
    {
        return None;
    }
    // Phone numbers and dates start like this, and so do no others.
    let has_zero = digits.len() > 1 && digits.starts_with('0');
    if has_zero || !(is_digits(&digits) || digits.is_empty() && decimals.is_some()) {
        return None;
    }
    format!("{digits}.{}", decimals.unwrap_or("0")).parse().ok()
}

struct Parser<'a> {
    tokens: &'a [Token],
    depth: usize,
    operations: usize,
}

struct Value {
    number: f64,
    /// Whether this is a number of percent alone, which takes a part of what comes before it.
    percent: bool,
}

impl From<f64> for Value {
    fn from(number: f64) -> Self {
        Self { number, percent: false }
    }
}

impl Parser<'_> {
    /// Goes past the next token if it is this one.
    fn take(&mut self, token: Token) -> bool {
        let is_next = self.tokens.first() == Some(&token);
        if is_next {
            self.tokens = &self.tokens[1..];
        }
        is_next
    }

    fn sum(&mut self) -> Option<Value> {
        let mut left = self.product()?;
        loop {
            let sign = if self.take(Token::Plus) {
                1.0
            } else if self.take(Token::Minus) {
                -1.0
            } else {
                return Some(left);
            };
            self.operations += 1;
            let Value { number, percent } = self.product()?;
            // `50 + 10%` is 55, as on a calculator.
            let right = if percent && !left.percent { left.number * number } else { number };
            left = Value { number: add(left.number, sign * right), percent: left.percent && percent };
        }
    }

    fn product(&mut self) -> Option<Value> {
        let mut left = self.signed()?;
        loop {
            let right = if self.take(Token::Times) {
                left.number * self.signed()?.number
            } else if self.take(Token::Divide) {
                left.number / self.signed()?.number
            } else if self.take(Token::Percent) {
                left.number % self.signed()?.number
            } else {
                return Some(left);
            };
            self.operations += 1;
            left = right.into();
        }
    }

    fn signed(&mut self) -> Option<Value> {
        if !self.take(Token::Minus) {
            return self.power();
        }
        let Value { number, percent } = self.deeper(Self::signed)?;
        Some(Value { number: -number, percent })
    }

    /// Powers go before signs, and the last one goes first.
    fn power(&mut self) -> Option<Value> {
        let base = self.value()?;
        if !self.take(Token::Power) {
            return Some(base);
        }
        self.operations += 1;
        let exponent = self.deeper(Self::signed)?;
        Some(base.number.powf(exponent.number).into())
    }

    fn value(&mut self) -> Option<Value> {
        let value = if self.take(Token::Open) {
            let inside = self.deeper(Self::sum)?;
            self.take(Token::Close).then_some(inside)?
        } else {
            let [Token::Number(number), rest @ ..] = self.tokens else { return None };
            self.tokens = rest;
            (*number).into()
        };
        // Before another number, this sign asks for the rest of a division.
        let is_percent = self.tokens.first() == Some(&Token::Percent)
            && !matches!(self.tokens.get(1), Some(Token::Number(_) | Token::Open));
        if !is_percent {
            return Some(value);
        }
        self.tokens = &self.tokens[1..];
        Some(Value { number: value.number / 100.0, percent: true })
    }

    fn deeper(&mut self, read: fn(&mut Self) -> Option<Value>) -> Option<Value> {
        self.depth += 1;
        let value = if self.depth <= MAX_DEPTH { read(self) } else { None };
        self.depth -= 1;
        value
    }
}

/// `0.1 + 0.2 - 0.3` is not exactly zero for a computer.
fn add(a: f64, b: f64) -> f64 {
    let sum = a + b;
    let is_whole = a.fract() == 0.0 && b.fract() == 0.0;
    if !is_whole && sum.abs() < 4.0 * f64::EPSILON * a.abs().max(b.abs()) { 0.0 } else { sum }
}

/// Writes a number without what the computer adds by rounding.
fn show(number: f64) -> String {
    let rounded = format!("{number:.*e}", DIGITS - 1);
    let (digits, exponent) = rounded.split_once('e').expect("the format has an exponent");
    let power: i32 = exponent.parse().expect("the exponent is a number");
    let shorten = |text: &str| match text.contains('.') {
        true => text.trim_end_matches('0').trim_end_matches('.').to_owned(),
        false => text.to_owned(),
    };
    if number == 0.0 {
        "0".into()
    } else if (-7..DIGITS as i32).contains(&power) {
        shorten(&format!("{number:.*}", (DIGITS as i32 - 1 - power) as usize))
    } else {
        format!("{}e{exponent}", shorten(digits))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn check(sum: &str, result: &str) {
        assert_eq!(calculate(sum).as_deref(), Some(result), "{sum}");
    }

    #[test]
    fn follows_the_order_of_operations() {
        check("2+3*4", "14");
        check("(2+3)*4", "20");
        check("10 - 4 - 3", "3");
        check("100 / 5 / 2", "10");
        check("2^3^2", "512");
        check("-2^2 + 1", "-3");
        check("2^-1", "0.5");
        check("2*-3", "-6");
        check("5 - -3", "8");
        check("-(2+3)*2", "-10");
        check("17 % 5", "2");
        check("2 + 17%5*2", "6");
        check(" 7 x 6 ", "42");
        check("7×6÷2−1", "20");
        check("1+1=", "2");
    }

    #[test]
    fn reads_numbers_as_people_write_them() {
        check("1.5+1", "2.5");
        check("1,5+1", "2,5");
        check(".5*4", "2");
        check("1'000*3", "3000");
        check("1’234’567+1", "1234568");
        check("1,000,000/8", "125000");
        check("1,000,000/64", "15625");
        check("1,000,001/2", "500000.5");
        check("1,234.50*2", "2469");
        check("1.234,50*2", "2469");
        check("0,125*2", "0,25");
        for sum in ["1,234+1", "1'00+1", "1.2.3+1", "1,2,3+1", "1'000,000'1+1", "1.+1", ".+1", "01+1", "1 000+1"] {
            assert_eq!(calculate(sum), None, "{sum}");
        }
    }

    #[test]
    fn knows_percent() {
        check("20% of 50", "10");
        check("20%of 50", "10");
        check("50 * 20%", "10");
        check("50 + 10%", "55");
        check("50 - 10%", "45");
        check("10% + 5%", "0.15");
        check("10% + 5% + 5%", "0.2");
        check("(10% + 5%) - 5%", "0.1");
        check("50 + (10% + 10%)", "60");
        check("10% + 50 + 10%", "55.11");
        check("80 / 50%", "160");
        check("(50+10%)*2", "110");
        for sum in ["20%", "20 of 50", "of 50", "%5"] {
            assert_eq!(calculate(sum), None, "{sum}");
        }
    }

    #[test]
    fn rounds_like_people() {
        check("0.1+0.2", "0.3");
        check("0.1+0.2-0.3", "0");
        check("1-0.9", "0.1");
        check("1.1*3", "3.3");
        check("10 / 4", "2.5");
        check("100 / 3", "33.3333333333333");
        check("2/3+0", "0.666666666666667");
        check("1000000000000001 - 1000000000000000", "1");
        check("0*-1", "0");
        check("999999999999999+0", "999999999999999");
        check("0.0000001*1", "0.0000001");
    }

    #[test]
    fn survives_large_numbers_and_impossible_sums() {
        check("2^64", "1.84467440737096e19");
        check("1/10^20", "1e-20");
        check("10^15*1", "1e15");
        let long = format!("{}+1", "9".repeat(400));
        for sum in ["1/0", "0/0 + 1", "5%0", "10^400", "(-8)^0.5", &long] {
            assert_eq!(calculate(sum), None, "{sum}");
        }
    }

    #[test]
    fn does_not_go_too_deep() {
        let nested = |depth| format!("{}1+1{}", "(".repeat(depth), ")".repeat(depth));
        check(&nested(MAX_DEPTH), "2");
        let signs = |depth| format!("1{}1", "-".repeat(depth));
        for sum in [nested(MAX_DEPTH + 1), nested(200), signs(400), "2^".repeat(200) + "2", "(".repeat(100_000)] {
            assert_eq!(calculate(&sum), None);
        }
    }

    #[test]
    fn leaves_other_texts_alone() {
        for text in [
            "", "5", "-5", "(5)", "+5", "3.14", "1'000", "=", "5=", "1+", "*2", "2+3)", "(2+3", "2 3", "2(3)", "()", "1+()",
            // Addresses and versions.
            "192.168.1.1", "10.0.0.1/24", "192.168.100.100/24", "127.0.0.1:8080", "1.2.3", "1.2.3-4", "3.10-3.12", "localhost:3000/1", "a.test/1-1",
            // Dates, times and scores.
            "2026-12-27", "27.12.2026", "12/27/2026", "27/12", "2024/25", "2020-2024", "24/7", "9/11", "50/50", "3-1", "10-20",
            "2026-12", "10:30", "16:9", "50%-70%",
            // Phone numbers.
            "555-1234", "1-800-555-0199", "+49 30 123456", "+1-202-555-0123", "030-123456", "089/1234567", "089 / 1234567",
            "(202) 555-0123", "0171 2345678",
            // Sizes and others.
            "1920x1080", "4x4", "3x5x7", "8.5x11", "3,5X5", "2.5×3.5", ".5x3", "10.5x5x2.5", "0x10+1", "c++", "c++ & c#",
            "a+b", "x", "2x", "e^2", "1e5+1", "covid-19", "@bing 1+1", "what is 2+2",
            // A blood pressure, an eyesight and a tire.
            "120/80", "20/200", "205/55",
        ] {
            assert_eq!(calculate(text), None, "{text}");
        }
    }

    #[test]
    fn calculates_with_spaces_or_an_equals_sign_what_could_be_something_else() {
        check("24/7=", "3.42857142857143");
        check("24 / 7", "3.42857142857143");
        check("12 - 5", "7");
        check("4 x 4", "16");
        check("1920x1080 =", "2073600");
        check("8.5 x 11", "93.5");
        check("8.5x11=", "93.5");
        check("120 / 80", "1.5");
        check("120/80=", "1.5");
        // Nobody writes a date or a phone number like this.
        check("1000/8", "125");
        check("100/1.5", "66.6666666666667");
        check("100÷4", "25");
        check("12*3.5", "42");
        check("100-30", "70");
        check("5.5-2.1", "3.4");
        check("4*4", "16");
        check("4x4+1", "17");
    }
}
