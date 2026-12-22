//! Recognizes typed and pasted text on Windows consoles, which report it as ordinary keys.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

/// Longer than the gap between the keys of a paste, and shorter than between typed keys.
pub(crate) const GAP: Duration = Duration::from_millis(10);

/// Keys that arrive this soon after a paste still belong to it, because long pastes can stall.
const TAIL: Duration = Duration::from_millis(50);

/// Two typed keys can almost overlap, so only a longer burst counts as a paste.
const SHORTEST: usize = 3;

/// Joins keys that arrive faster than anyone types into one paste event.
///
/// Windows consoles do not mark pasted text. Without this, its tabs and line breaks would act
/// as shortcuts.
#[derive(Default)]
pub(crate) struct Pastes {
    burst: Vec<KeyEvent>,
    ready: VecDeque<Event>,
    ended: Option<Instant>,
}

impl Pastes {
    /// Returns whether keys are held back until the burst ends.
    pub fn is_collecting(&self) -> bool {
        !self.burst.is_empty()
    }

    pub fn next(&mut self) -> Option<Event> {
        self.ready.pop_front()
    }

    /// Queues an event as it is.
    pub fn pass(&mut self, event: Event) {
        self.ready.push_back(event);
    }

    pub fn push(&mut self, event: Event, now: Instant) {
        match without_alt_gr(event) {
            Event::Key(key) if pasted_char(key).is_some() => self.burst.push(key),
            event => {
                self.end(now);
                self.pass(event);
            }
        }
    }

    /// Ends the burst, because no other key followed it in time.
    pub fn end(&mut self, now: Instant) {
        if self.burst.is_empty() {
            return;
        }
        let continues = self
            .ended
            .is_some_and(|ended| now.saturating_duration_since(ended) < TAIL);
        let keys = self.burst.drain(..);
        if continues || keys.len() >= SHORTEST {
            self.ended = Some(now);
            self.ready
                .push_back(Event::Paste(keys.filter_map(pasted_char).collect()));
        } else {
            self.ready.extend(keys.map(Event::Key));
        }
    }
}

/// Removes the modifiers that Windows reports for AltGr, which types letters such as "ą".
fn without_alt_gr(event: Event) -> Event {
    const ALT_GR: KeyModifiers = KeyModifiers::CONTROL.union(KeyModifiers::ALT);
    match event {
        // A shortcut with Ctrl and Alt reports the plain letter or digit of its key.
        Event::Key(mut key)
            if key.modifiers.contains(ALT_GR)
                && matches!(key.code, KeyCode::Char(ch) if !ch.is_ascii_alphanumeric()) =>
        {
            key.modifiers.remove(ALT_GR);
            Event::Key(key)
        }
        event => event,
    }
}

/// Returns the character that this key stands for in pasted text.
fn pasted_char(key: KeyEvent) -> Option<char> {
    // The second half of a CRLF line break arrives as this key.
    if key.code == KeyCode::Char('j') && key.modifiers == KeyModifiers::CONTROL {
        return Some('\n');
    }
    if !key.modifiers.difference(KeyModifiers::SHIFT).is_empty() {
        return None;
    }
    match key.code {
        KeyCode::Char(ch) => Some(ch),
        KeyCode::Enter => Some('\r'),
        KeyCode::Tab => Some('\t'),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> Event {
        Event::Key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn type_burst(pastes: &mut Pastes, text: &str, now: Instant) {
        for ch in text.chars() {
            let code = match ch {
                '\n' => KeyCode::Enter,
                '\t' => KeyCode::Tab,
                ch => KeyCode::Char(ch),
            };
            pastes.push(key(code), now);
        }
        pastes.end(now);
    }

    fn events(pastes: &mut Pastes) -> Vec<Event> {
        std::iter::from_fn(|| pastes.next()).collect()
    }

    #[test]
    fn a_burst_with_tabs_and_a_last_line_break_is_one_paste() {
        let mut pastes = Pastes::default();
        type_burst(&mut pastes, "a\tb\n\nc\n", Instant::now());
        assert_eq!(events(&mut pastes), [Event::Paste("a\tb\r\rc\r".into())]);
    }

    #[test]
    fn a_crlf_line_break_stays_one_line_break() {
        let mut pastes = Pastes::default();
        let line_feed = KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL);
        for event in [
            key(KeyCode::Char('a')),
            key(KeyCode::Enter),
            Event::Key(line_feed),
        ] {
            pastes.push(event, Instant::now());
        }
        pastes.end(Instant::now());
        assert_eq!(events(&mut pastes), [Event::Paste("a\r\n".into())]);
    }

    #[test]
    fn alt_gr_types_letters_but_shortcuts_keep_their_modifiers() {
        let modifiers = KeyModifiers::CONTROL | KeyModifiers::ALT;
        let mut pastes = Pastes::default();
        for ch in ['ą', 'a'] {
            pastes.push(
                Event::Key(KeyEvent::new(KeyCode::Char(ch), modifiers)),
                Instant::now(),
            );
        }
        assert_eq!(
            events(&mut pastes),
            [
                key(KeyCode::Char('ą')),
                Event::Key(KeyEvent::new(KeyCode::Char('a'), modifiers))
            ]
        );
    }

    #[test]
    fn typed_keys_stay_keys() {
        let mut pastes = Pastes::default();
        type_burst(&mut pastes, "k\n", Instant::now());
        assert_eq!(
            events(&mut pastes),
            [key(KeyCode::Char('k')), key(KeyCode::Enter)]
        );
    }

    #[test]
    fn a_stalled_paste_continues_but_a_later_enter_does_not() {
        let start = Instant::now();
        let mut pastes = Pastes::default();
        type_burst(&mut pastes, "abc", start);
        type_burst(&mut pastes, "\n", start + TAIL / 2);
        type_burst(&mut pastes, "\n", start + TAIL * 2);
        assert_eq!(
            events(&mut pastes),
            [
                Event::Paste("abc".into()),
                Event::Paste("\r".into()),
                key(KeyCode::Enter)
            ]
        );
    }

    #[test]
    fn other_events_end_the_burst_and_keep_their_order() {
        let mut pastes = Pastes::default();
        for ch in ['a', 'b', 'c'] {
            pastes.push(key(KeyCode::Char(ch)), Instant::now());
        }
        pastes.push(key(KeyCode::Esc), Instant::now());
        assert!(!pastes.is_collecting());
        assert_eq!(
            events(&mut pastes),
            [Event::Paste("abc".into()), key(KeyCode::Esc)]
        );
    }
}
