use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[derive(Default)]
pub(crate) struct Field {
    pub text: String,
    cursor: usize,
}

#[derive(Clone, Copy)]
pub(crate) enum Direction {
    Up,
    Down,
}

/// Text split into rows, with the place of the cursor.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Wrapped {
    pub rows: Vec<String>,
    pub row: usize,
    pub column: u16,
}

impl Field {
    pub fn with_text(text: String) -> Self {
        Self {
            cursor: text.len(),
            text,
        }
    }

    pub fn edit(&mut self, key: KeyEvent, limit: usize) {
        let word = key.modifiers == KeyModifiers::CONTROL || key.modifiers == KeyModifiers::ALT;
        let alt = key.modifiers == KeyModifiers::ALT;
        match key.code {
            KeyCode::Left if word => self.cursor = self.word_start(),
            KeyCode::Right if word => self.cursor = self.word_end(),
            // macOS terminals send these letters for Option with an arrow or Delete.
            KeyCode::Char('b') if alt => self.cursor = self.word_start(),
            KeyCode::Char('f') if alt => self.cursor = self.word_end(),
            KeyCode::Backspace if word => self.delete_word(),
            KeyCode::Char('w') if key.modifiers == KeyModifiers::CONTROL => self.delete_word(),
            KeyCode::Delete if word => self.delete_next_word(),
            KeyCode::Char('d') if alt => self.delete_next_word(),
            KeyCode::Char('a') if key.modifiers == KeyModifiers::CONTROL => {
                self.cursor = self.line_start();
            }
            KeyCode::Char('e') if key.modifiers == KeyModifiers::CONTROL => {
                self.cursor = self.line_end();
            }
            KeyCode::Left => self.cursor = self.previous(),
            KeyCode::Right => self.cursor = self.next(),
            KeyCode::Home => self.cursor = self.line_start(),
            KeyCode::End => self.cursor = self.line_end(),
            KeyCode::Backspace => {
                let start = self.previous();
                self.text.replace_range(start..self.cursor, "");
                self.cursor = start;
            }
            KeyCode::Delete => {
                self.text.replace_range(self.cursor..self.next(), "");
            }
            KeyCode::Char('u') if key.modifiers == KeyModifiers::CONTROL => *self = Self::default(),
            KeyCode::Char(ch)
                if !key.modifiers.intersects(
                    KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER,
                ) =>
            {
                let mut bytes = [0; 4];
                self.paste(ch.encode_utf8(&mut bytes), limit);
            }
            _ => {}
        }
    }

    pub fn paste(&mut self, text: &str, limit: usize) {
        let available = limit.saturating_sub(self.text.chars().count());
        let clean: String = text
            .chars()
            .filter(|&ch| visible(ch))
            .take(available)
            .collect();
        self.text.insert_str(self.cursor, &clean);
        self.cursor += clean.len();
    }

    /// Pastes text and keeps its line breaks.
    pub fn paste_lines(&mut self, text: &str, limit: usize) {
        let available = limit.saturating_sub(self.text.chars().count());
        let lines = text.replace("\r\n", "\n").replace('\r', "\n");
        let clean: String = safe_message(&lines).chars().take(available).collect();
        self.text.insert_str(self.cursor, &clean);
        self.cursor += clean.len();
    }

    /// Returns the text on one line, with visible line breaks, and the cursor column.
    pub fn display(&self, masked: bool) -> (String, u16) {
        let width = if masked {
            self.text[..self.cursor].chars().count()
        } else {
            one_line(&self.text[..self.cursor]).width()
        };
        let text = if masked {
            "•".repeat(self.text.chars().count())
        } else {
            one_line(&self.text)
        };
        (text, u16::try_from(width).unwrap_or(u16::MAX))
    }

    /// Moves the cursor to the same place in the line above or below.
    pub fn move_line(&mut self, direction: Direction) {
        let start = self.line_start();
        let column = self.text[start..self.cursor].chars().count();
        let target = match direction {
            Direction::Up if start > 0 => self.text[..start - 1]
                .rfind('\n')
                .map_or(0, |index| index + 1),
            Direction::Down if self.line_end() < self.text.len() => self.line_end() + 1,
            Direction::Up | Direction::Down => return,
        };
        let line = self.text[target..].split('\n').next().unwrap_or_default();
        self.cursor = target
            + line
                .char_indices()
                .nth(column)
                .map_or(line.len(), |(index, _)| index);
    }

    /// Splits the text into rows of at most `width` columns.
    pub fn wrapped(&self, width: u16) -> Wrapped {
        let width = usize::from(width.max(1));
        let mut rows = vec![String::new()];
        let mut column = 0;
        let mut cursor = (0, 0);
        for (index, ch) in self.text.char_indices() {
            let size = ch.width().unwrap_or(0);
            if ch != '\n' && column + size > width {
                rows.push(String::new());
                column = 0;
            }
            if index == self.cursor {
                cursor = (rows.len() - 1, column);
            }
            if ch == '\n' {
                rows.push(String::new());
                column = 0;
            } else if let Some(row) = rows.last_mut() {
                row.push(ch);
                column += size;
            }
        }
        if self.cursor == self.text.len() {
            if column == width {
                rows.push(String::new());
                column = 0;
            }
            cursor = (rows.len() - 1, column);
        }
        Wrapped {
            rows,
            row: cursor.0,
            // A line break after a full row keeps the cursor in the last column.
            column: u16::try_from(cursor.1.min(width - 1)).unwrap_or(u16::MAX),
        }
    }

    fn line_start(&self) -> usize {
        self.text[..self.cursor]
            .rfind('\n')
            .map_or(0, |index| index + 1)
    }

    fn line_end(&self) -> usize {
        self.text[self.cursor..]
            .find('\n')
            .map_or(self.text.len(), |index| self.cursor + index)
    }

    fn word_start(&self) -> usize {
        let before = self.text[..self.cursor].trim_end_matches(|ch: char| !ch.is_alphanumeric());
        before.trim_end_matches(char::is_alphanumeric).len()
    }

    fn word_end(&self) -> usize {
        let after = self.text[self.cursor..].trim_start_matches(|ch: char| !ch.is_alphanumeric());
        self.text.len() - after.trim_start_matches(char::is_alphanumeric).len()
    }

    fn delete_word(&mut self) {
        let start = self.word_start();
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    fn delete_next_word(&mut self) {
        self.text.replace_range(self.cursor..self.word_end(), "");
    }

    fn previous(&self) -> usize {
        self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    fn next(&self) -> usize {
        self.text[self.cursor..]
            .chars()
            .next()
            .map_or(self.cursor, |ch| self.cursor + ch.len_utf8())
    }
}

fn one_line(text: &str) -> String {
    text.replace('\n', "⏎")
}

pub(crate) fn safe_text(text: &str) -> String {
    text.chars().filter(|&ch| visible(ch)).collect()
}

pub(crate) fn safe_message(text: &str) -> String {
    text.chars()
        .filter_map(|ch| match ch {
            '\t' => Some(' '),
            ch if ch == '\n' || visible(ch) => Some(ch),
            _ => None,
        })
        .collect()
}

fn visible(ch: char) -> bool {
    !ch.is_control()
        && !matches!(ch, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

#[cfg(test)]
mod tests {
    use super::{Direction, Field, Wrapped, safe_message, safe_text};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    #[test]
    fn remote_text_cannot_inject_terminal_controls() {
        assert_eq!(safe_text("Ada\u{1b}[1A\n\u{202e}"), "Ada[1A");
        assert_eq!(safe_message("a\t☺\n\r"), "a ☺\n");
    }

    #[test]
    fn editing_preserves_utf8_and_masks_secrets() {
        let mut field = Field::with_text("aąb".into());
        field.edit(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE), 3);
        field.edit(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE), 3);
        field.paste("🙂\n\u{1b}c", 3);
        assert_eq!(field.text, "a🙂b");
        assert_eq!(field.display(true), ("•••".into(), 2));
    }

    #[test]
    fn pasted_lines_stay_separate_and_visible() {
        let mut field = Field::default();
        field.paste_lines("a\r\n\tb\rc\u{1b}d", 6);
        assert_eq!(field.text, "a\n b\nc");
        assert_eq!(field.display(false), ("a⏎ b⏎c".into(), 6));
    }

    #[test]
    fn words_can_be_skipped_and_deleted() {
        let mut field = Field::with_text("zażółć gęślą, jaźń".into());
        let press = |field: &mut Field, code, modifiers| {
            field.edit(KeyEvent::new(code, modifiers), 40);
        };
        press(&mut field, KeyCode::Left, KeyModifiers::CONTROL);
        press(&mut field, KeyCode::Char('w'), KeyModifiers::CONTROL);
        assert_eq!(field.text, "zażółć jaźń");
        press(&mut field, KeyCode::Char('b'), KeyModifiers::ALT);
        press(&mut field, KeyCode::Delete, KeyModifiers::CONTROL);
        assert_eq!(field.text, " jaźń");
        press(&mut field, KeyCode::Right, KeyModifiers::ALT);
        press(&mut field, KeyCode::Backspace, KeyModifiers::ALT);
        assert_eq!(field.text, " ");
        press(&mut field, KeyCode::Backspace, KeyModifiers::ALT);
        press(&mut field, KeyCode::Backspace, KeyModifiers::ALT);
        assert_eq!(field.text, "");
    }

    #[test]
    fn long_text_wraps_and_the_cursor_moves_between_lines() {
        let mut field = Field::with_text("abcd\nżółw\nx".into());
        let wrapped = |rows: &[&str], row, column| Wrapped {
            rows: rows.iter().map(ToString::to_string).collect(),
            row,
            column,
        };
        assert_eq!(
            field.wrapped(3),
            wrapped(&["abc", "d", "żół", "w", "x"], 4, 1)
        );
        field.move_line(Direction::Up);
        assert_eq!(field.wrapped(9), wrapped(&["abcd", "żółw", "x"], 1, 1));
        field.move_line(Direction::Up);
        field.move_line(Direction::Up);
        assert_eq!(field.wrapped(9), wrapped(&["abcd", "żółw", "x"], 0, 1));
        assert_eq!(
            Field::with_text("abc".into()).wrapped(3),
            wrapped(&["abc", ""], 1, 0)
        );
    }
}
