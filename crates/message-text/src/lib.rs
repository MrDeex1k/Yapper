//! Reading rules for chat messages shared by the Rust clients.
//!
//! The Web, Kotlin and Swift clients follow the same rules in their own languages.

use std::ops::Range;

const SCHEMES: [&str; 2] = ["https://", "http://"];
/// Punctuation that usually ends a sentence instead of an address.
const TRAILING: &str = ".,;:!?'”’»…]}*";

/// Finds the web addresses in a message as byte ranges, in order.
///
/// Only `http` and `https` addresses count, so nothing else in a message can be opened.
///
/// # Examples
///
/// ```
/// let text = "See https://example.com.";
/// let links = yapper_message_text::links(text);
/// assert_eq!(&text[links[0].clone()], "https://example.com");
/// ```
#[must_use]
pub fn links(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some((start, scheme)) = next_scheme(text, from) {
        let body = start + scheme;
        let length = text[body..]
            .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"'))
            .unwrap_or(text.len() - body);
        let end = start + trimmed(&text[start..body + length]).len();
        if end > body {
            found.push(start..end);
        }
        from = body + length;
    }
    found
}

/// Returns the start of the next address and the length of its scheme.
fn next_scheme(text: &str, from: usize) -> Option<(usize, usize)> {
    text[from..].char_indices().find_map(|(offset, _)| {
        let rest = &text.as_bytes()[from + offset..];
        SCHEMES
            .iter()
            .find(|scheme| {
                rest.get(..scheme.len())
                    .is_some_and(|head| head.eq_ignore_ascii_case(scheme.as_bytes()))
            })
            .map(|scheme| (from + offset, scheme.len()))
    })
}

/// Drops the punctuation around an address, but keeps parentheses that belong to it.
fn trimmed(mut address: &str) -> &str {
    while let Some(last) = address.chars().next_back() {
        let unbalanced = last == ')' && address.matches(')').count() > address.matches('(').count();
        if !unbalanced && !TRAILING.contains(last) {
            break;
        }
        address = &address[..address.len() - last.len_utf8()];
    }
    address
}

/// Language of a day heading.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Language {
    English,
    Polish,
}

/// Calendar day in the reader's time zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Day {
    pub year: i32,
    /// Month from 1 to 12.
    pub month: u8,
    /// Day of the month from 1.
    pub day: u8,
    /// Day of the week from 0, where 0 is Monday.
    pub weekday: u8,
}

impl Day {
    /// Writes the full date the way it reads in the language.
    ///
    /// A month or weekday outside its range is left out.
    #[must_use]
    pub fn heading(self, language: Language) -> String {
        let (weekdays, months) = match language {
            Language::English => (&WEEKDAYS_EN, &MONTHS_EN),
            Language::Polish => (&WEEKDAYS_PL, &MONTHS_PL),
        };
        let weekday = weekdays
            .get(usize::from(self.weekday))
            .copied()
            .unwrap_or_default();
        let month = usize::from(self.month)
            .checked_sub(1)
            .and_then(|month| months.get(month))
            .copied()
            .unwrap_or_default();
        let Self { year, day, .. } = self;
        format!("{weekday}, {day} {month} {year}")
    }
}

const WEEKDAYS_EN: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
const WEEKDAYS_PL: [&str; 7] = [
    "poniedziałek",
    "wtorek",
    "środa",
    "czwartek",
    "piątek",
    "sobota",
    "niedziela",
];
const MONTHS_EN: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
/// Polish dates use the genitive form of the month.
const MONTHS_PL: [&str; 12] = [
    "stycznia",
    "lutego",
    "marca",
    "kwietnia",
    "maja",
    "czerwca",
    "lipca",
    "sierpnia",
    "września",
    "października",
    "listopada",
    "grudnia",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_only_web_addresses() {
        for (text, expected) in [
            ("no address", &[][..]),
            ("https://", &[]),
            ("ftp://example.com javascript:alert(1)", &[]),
            (
                "See https://example.com/a?b=c#d.",
                &["https://example.com/a?b=c#d"],
            ),
            ("(HTTP://EXAMPLE.COM)", &["HTTP://EXAMPLE.COM"]),
            (
                "https://en.wikipedia.org/wiki/Yap_(disambiguation)",
                &["https://en.wikipedia.org/wiki/Yap_(disambiguation)"],
            ),
            ("„https://przykład.pl/żółw”…", &["https://przykład.pl/żółw"]),
            (
                "https://a.test\nhttp://b.test, <https://c.test>",
                &["https://a.test", "http://b.test", "https://c.test"],
            ),
        ] {
            let found: Vec<&str> = links(text).into_iter().map(|range| &text[range]).collect();
            assert_eq!(found, expected, "text {text:?}");
        }
    }

    #[test]
    fn writes_the_day_in_both_languages() {
        let day = Day {
            year: 2026,
            month: 12,
            day: 22,
            weekday: 1,
        };
        assert_eq!(day.heading(Language::English), "Tuesday, 22 December 2026");
        assert_eq!(day.heading(Language::Polish), "wtorek, 22 grudnia 2026");
    }
}
