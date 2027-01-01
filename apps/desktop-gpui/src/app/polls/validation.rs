use std::{borrow::Cow, collections::HashSet};

pub(super) const MIN_OPTIONS: usize = 2;
pub(super) const MAX_OPTIONS: usize = 10;
pub(super) const MAX_QUESTION_LENGTH: usize = 200;
pub(super) const MAX_OPTION_LENGTH: usize = 80;

/// What the server gets: trimmed, complete, and within the limits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Contents {
    pub(super) question: String,
    pub(super) options: Vec<String>,
}

/// Pasted tabs and line breaks become spaces, because the server accepts only plain lines.
fn line(text: &str) -> Cow<'_, str> {
    if !text
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return Cow::Borrowed(text.trim());
    }
    let mut normalized = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' && chars.peek() == Some(&'\n') {
            chars.next();
            normalized.push(' ');
        } else if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
            normalized.push(' ');
        } else {
            normalized.push(c);
        }
    }
    let trimmed = normalized.trim();
    if trimmed.len() == normalized.len() {
        Cow::Owned(normalized)
    } else {
        Cow::Owned(trimmed.to_owned())
    }
}

fn has_duplicate(filled: &[String]) -> bool {
    let mut seen = HashSet::with_capacity(filled.len());
    let nfc = icu_normalizer::ComposingNormalizer::new_nfc();
    filled.iter().any(|option| {
        let key = nfc
            .normalize(option)
            .replace('İ', "i")
            .to_lowercase()
            .replace('ς', "σ");
        !seen.insert(key)
    })
}

pub(super) fn normalized_len(text: &str) -> usize {
    line(text).chars().count()
}

pub(super) struct Check {
    pub(super) contents: Option<Contents>,
    pub(super) duplicate: bool,
    pub(super) question_len: usize,
    pub(super) option_lens: Vec<usize>,
}

/// Normalizes and validates the form in a single pass.
pub(super) fn check<S: AsRef<str>>(question: &str, options: &[S]) -> Check {
    let question = line(question);
    let question_len = question.chars().count();
    let mut option_lens = Vec::with_capacity(options.len());
    let mut filled = Vec::with_capacity(options.len());
    let mut option_too_long = false;
    for option in options {
        let normalized = line(option.as_ref());
        let len = normalized.chars().count();
        option_lens.push(len);
        if len > MAX_OPTION_LENGTH {
            option_too_long = true;
        }
        if len > 0 {
            filled.push(normalized.into_owned());
        }
    }
    let duplicate = has_duplicate(&filled);
    let complete = question_len > 0
        && question_len <= MAX_QUESTION_LENGTH
        && (MIN_OPTIONS..=MAX_OPTIONS).contains(&filled.len())
        && !option_too_long
        && !duplicate;
    Check {
        contents: complete.then(|| Contents {
            question: question.into_owned(),
            options: filled,
        }),
        duplicate,
        question_len,
        option_lens,
    }
}

/// Returns the poll of the form when it can be sent.
pub(super) fn contents<S: AsRef<str>>(question: &str, options: &[S]) -> Option<Contents> {
    check(question, options).contents
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_complete_poll_can_be_sent() {
        let options = |count: usize| (0..count).map(|n| n.to_string()).collect::<Vec<_>>();
        let accepts = |question: &str, options: &[String]| contents(question, options).is_some();
        for (count, valid) in [(1, false), (2, true), (10, true), (11, false)] {
            assert_eq!(accepts("Question?", &options(count)), valid, "{count}");
        }
        let with_length = |length| vec!["ż".repeat(length), "b".to_owned()];
        assert!(accepts("Question?", &with_length(80)));
        assert!(!accepts("Question?", &with_length(81)));
        assert!(accepts(&"ż".repeat(200), &options(2)));
        assert!(!accepts(&"ż".repeat(201), &options(2)));
        assert!(!accepts("  ", &options(2)));

        for pair in [
            ["İ", "i"],
            ["ΟΣ", "οσ"],
            ["ς", "σ"],
            ["Cafe\u{301}", "CAFÉ"],
        ] {
            assert!(check("?", &pair).duplicate);
        }
        let same = ["Łódź".to_owned(), " łódŹ ".to_owned()];
        assert!(check("Question?", &same).duplicate);
        assert!(!accepts("Question?", &same));
    }

    #[test]
    fn empty_options_are_skipped() {
        let options = [" a ", "", "  ", "b"].map(str::to_owned);
        assert!(!check("", &options).duplicate);
        assert_eq!(
            contents(" Question? ", &options),
            Some(Contents {
                question: "Question?".to_owned(),
                options: vec!["a".to_owned(), "b".to_owned()],
            })
        );
    }

    #[test]
    fn pasted_separators_become_spaces() {
        assert_eq!(line("a\u{2028}b\u{2029}c"), "a b c");
        assert_eq!(line("a\r\nb"), "a b");
        assert_eq!(normalized_len(&format!("\0{}", "a".repeat(80))), 80);
        let options = ["\ta\tb", "\t", "c"].map(str::to_owned);
        assert_eq!(
            contents("Two\nlines?", &options),
            Some(Contents {
                question: "Two lines?".to_owned(),
                options: vec!["a b".to_owned(), "c".to_owned()],
            })
        );
        assert!(check("", &["a\tb", "a b"].map(str::to_owned)).duplicate);
        assert!(check("", &["a\r\nb", "a\nb"].map(str::to_owned)).duplicate);
    }
}
