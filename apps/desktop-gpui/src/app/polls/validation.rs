use std::collections::HashSet;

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
fn line(text: &str) -> String {
    text.replace(
        |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'),
        " ",
    )
    .trim()
    .to_owned()
}

fn filled(options: &[String]) -> impl Iterator<Item = String> {
    options
        .iter()
        .map(|option| line(option))
        .filter(|option| !option.is_empty())
}

pub(super) fn has_duplicate(options: &[String]) -> bool {
    let mut seen = HashSet::new();
    !filled(options).all(|option| seen.insert(option.to_lowercase()))
}

pub(super) fn too_long(text: &str, limit: usize) -> bool {
    text.trim().chars().count() > limit
}

/// Returns the poll of the form when it can be sent.
pub(super) fn contents(question: &str, options: &[String]) -> Option<Contents> {
    let question = line(question);
    let filled: Vec<String> = filled(options).collect();
    let complete = !question.is_empty()
        && !too_long(&question, MAX_QUESTION_LENGTH)
        && (MIN_OPTIONS..=MAX_OPTIONS).contains(&filled.len())
        && !filled
            .iter()
            .any(|option| too_long(option, MAX_OPTION_LENGTH))
        && !has_duplicate(options);
    complete.then_some(Contents {
        question,
        options: filled,
    })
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

        let same = ["Łódź".to_owned(), " łódŹ ".to_owned()];
        assert!(has_duplicate(&same));
        assert!(!accepts("Question?", &same));
    }

    #[test]
    fn empty_options_are_skipped() {
        let options = [" a ", "", "  ", "b"].map(str::to_owned);
        assert!(!has_duplicate(&options));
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
        let options = ["\ta\tb", "\t", "c"].map(str::to_owned);
        assert_eq!(
            contents("Two\nlines?", &options),
            Some(Contents {
                question: "Two lines?".to_owned(),
                options: vec!["a b".to_owned(), "c".to_owned()],
            })
        );
        assert!(has_duplicate(&["a\tb", "a b"].map(str::to_owned)));
    }
}
