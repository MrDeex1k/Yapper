//! Recognizes typed and pasted text on Windows consoles, which report it as ordinary keys.

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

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
    /// Lowercase characters of the keys that are down.
    held: HashSet<char>,
    /// Releases whose character matched none of the held keys.
    unmatched: usize,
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
        let event = match event {
            Event::Key(key) => match self.press(key) {
                Some(key) => Event::Key(without_alt_gr(key)),
                None => return,
            },
            Event::FocusGained | Event::FocusLost => {
                // Keys released in another window never report it here.
                self.held.clear();
                self.unmatched = 0;
                event
            }
            event => event,
        };
        match event {
            Event::Key(key) if pasted_char(key).is_some() => self.burst.push(key),
            event => {
                self.end(now);
                self.pass(event);
            }
        }
    }

    /// Returns the key that this event types, or `None` for an ordinary key release.
    ///
    /// A character that the keyboard layout cannot type, such as "→", arrives as a release
    /// without a press.
    fn press(&mut self, mut key: KeyEvent) -> Option<KeyEvent> {
        let ch = match key.code {
            KeyCode::Char(ch) => ch.to_lowercase().next().unwrap_or(ch),
            _ => return (key.kind != KeyEventKind::Release).then_some(key),
        };
        if key.kind != KeyEventKind::Release {
            // Characters outside the basic plane arrive without a release.
            if ch.len_utf16() == 1 {
                self.held.insert(ch);
            }
            return Some(key);
        }
        if self.held.is_empty() {
            key.kind = KeyEventKind::Press;
            return (!ch.is_ascii() && key.modifiers.is_empty()).then_some(key);
        }
        if !self.held.remove(&ch) {
            // Letting go of Shift or AltGr first changes the character of the released key.
            self.unmatched += 1;
        }
        if self.unmatched >= self.held.len() {
            self.held.clear();
            self.unmatched = 0;
        }
        None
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
fn without_alt_gr(mut key: KeyEvent) -> KeyEvent {
    const ALT_GR: KeyModifiers = KeyModifiers::CONTROL.union(KeyModifiers::ALT);
    // A shortcut with Ctrl and Alt reports the plain letter or digit of its key.
    if key.modifiers.contains(ALT_GR)
        && matches!(key.code, KeyCode::Char(ch) if !ch.is_ascii_alphanumeric())
    {
        key.modifiers.remove(ALT_GR);
    }
    key
}

/// Returns the character that this key stands for in pasted text.
fn pasted_char(key: KeyEvent) -> Option<char> {
    // A line feed, such as the second half of a CRLF line break, arrives as this key.
    if key.code == KeyCode::Enter && key.modifiers == KeyModifiers::CONTROL {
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
        let line_feed = KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL);
        for event in [
            key(KeyCode::Char('a')),
            key(KeyCode::Enter),
            Event::Key(line_feed),
            key(KeyCode::Char('b')),
        ] {
            pastes.push(event, Instant::now());
        }
        pastes.end(Instant::now());
        assert_eq!(events(&mut pastes), [Event::Paste("a\r\nb".into())]);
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

    fn release(ch: char) -> Event {
        Event::Key(KeyEvent::new_with_kind(
            KeyCode::Char(ch),
            KeyModifiers::NONE,
            KeyEventKind::Release,
        ))
    }

    #[test]
    fn a_character_that_arrives_only_as_a_release_is_kept() {
        let mut pastes = Pastes::default();
        for event in [
            key(KeyCode::Char('ß')),
            release('ß'),
            release('→'),
            key(KeyCode::Char('🙂')),
            release('→'),
        ] {
            pastes.push(event, Instant::now());
        }
        pastes.end(Instant::now());
        assert_eq!(events(&mut pastes), [Event::Paste("ß→🙂→".into())]);
    }

    #[test]
    fn releasing_a_modifier_first_types_nothing() {
        // On a French keyboard, one key types "2" with Shift and "é" without it.
        let mut pastes = Pastes::default();
        for (pressed, released) in [('2', 'é'), ('Ö', 'ö'), ('ą', 'a')] {
            pastes.push(key(KeyCode::Char(pressed)), Instant::now());
            pastes.push(release(released), Instant::now());
            pastes.end(Instant::now());
            assert_eq!(events(&mut pastes), [key(KeyCode::Char(pressed))]);
        }
    }

    #[test]
    fn overlapping_keys_type_each_character_once() {
        for (first, released, second) in [('(', '8', 'ä'), ('2', 'é', 'ù'), ('ł', 'l', 'ą')] {
            for order in [[released, second], [second, released]] {
                let mut pastes = Pastes::default();
                pastes.push(key(KeyCode::Char(first)), Instant::now());
                pastes.push(key(KeyCode::Char(second)), Instant::now());
                for ch in order {
                    pastes.push(release(ch), Instant::now());
                }
                // All keys are up again, so a release alone is text.
                pastes.push(release('→'), Instant::now());
                pastes.end(Instant::now());
                assert_eq!(
                    events(&mut pastes),
                    [Event::Paste(format!("{first}{second}→"))],
                    "released {order:?}"
                );
            }
        }
    }

    #[test]
    fn a_release_lost_with_the_focus_hides_no_character() {
        let mut pastes = Pastes::default();
        pastes.push(key(KeyCode::Char('k')), Instant::now());
        for event in [Event::FocusLost, Event::FocusGained, release('→')] {
            pastes.push(event, Instant::now());
        }
        pastes.end(Instant::now());
        assert_eq!(events(&mut pastes).last(), Some(&key(KeyCode::Char('→'))));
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
