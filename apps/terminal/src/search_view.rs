use std::{
    collections::HashMap,
    io,
    pin::Pin,
    sync::{Arc, Weak},
};

use chrono::Local;
use crossterm::event::{Event, KeyCode};
use ratatui::{
    DefaultTerminal, Frame,
    layout::{Constraint, Layout},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{HighlightSpacing, List, ListItem, ListState, Paragraph, Wrap},
};
use unicode_width::UnicodeWidthChar;
use uuid::Uuid;

use crate::{
    Input, InputMode,
    api::{Error, Kind, Membership, SearchPage, SearchResult, Segment, Session},
    copy::{Label, Language},
    events::Link,
    field::{Field, safe_text},
    read_event,
    shortcut_view::{draw_footer, grid},
    shortcuts::{Shortcut, Shortcuts},
    workspace::Workspace,
};

/// The server accepts queries of 3 to 100 characters.
const QUERY_MIN: usize = 3;
const QUERY_LIMIT: usize = 100;
const ACCENT: Style = Style::new().fg(Color::Cyan);

pub(crate) enum Outcome {
    Closed,
    /// The user chose the message with this sequence.
    Open {
        channel: Uuid,
        sequence: i64,
    },
    Quit,
}

type Answer = Result<SearchPage, Error>;

/// One page to ask the server for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Request {
    query: String,
    channel: Option<Uuid>,
    /// Where the page starts, or 0 for the first one.
    before: i64,
}

/// The search of one session. It stays in memory only, so a closed search can continue.
#[derive(Default)]
pub(crate) struct Search {
    catalog: Weak<Membership>,
    channels: HashMap<Uuid, String>,
    field: Field,
    this_channel: bool,
    /// The search that the results belong to.
    asked: Request,
    /// Whether the first page of that search has arrived.
    answered: bool,
    results: Vec<SearchResult>,
    /// Where the next page starts, or 0 if there is none.
    before: i64,
    hint: bool,
    error: Option<Error>,
    /// The choice among the shown results. The row after them asks for more.
    list: ListState,
    /// Dropping it cancels the request, so an old answer can never replace a newer one.
    running: Option<Pin<Box<dyn Future<Output = Answer>>>>,
}

impl Search {
    fn scope(&self, open: Option<Uuid>) -> Option<Uuid> {
        open.filter(|_| self.this_channel)
    }

    fn invalidate(&mut self) {
        self.asked = Request::default();
        self.hint = false;
        self.running = None;
        self.results.clear();
        self.before = 0;
        self.answered = false;
        self.error = None;
        self.list.select(None);
    }

    /// Returns the first page to ask for, unless the text is too short.
    fn submit(&mut self, open: Option<Uuid>) -> Option<Request> {
        self.invalidate();
        let query = self.field.text.trim().to_owned();
        self.hint = query.chars().count() < QUERY_MIN;
        self.asked = Request {
            query,
            channel: self.scope(open),
            before: 0,
        };
        (!self.hint).then(|| self.asked.clone())
    }

    /// Returns the next page to ask for. It also repeats a page that failed.
    fn more(&mut self) -> Option<Request> {
        if self.running.is_some() || self.before == 0 {
            return None;
        }
        self.error = None;
        Some(Request {
            before: self.before,
            ..self.asked.clone()
        })
    }

    fn start(&mut self, session: &Session, request: Request) {
        let session = session.clone();
        self.running = Some(Box::pin(async move {
            session
                .search(&request.query, request.channel, request.before)
                .await
        }));
    }

    fn finish(&mut self, answer: Answer, open: Option<Uuid>) {
        self.running = None;
        if self.field.text.trim() != self.asked.query || self.scope(open) != self.asked.channel {
            self.invalidate();
            return;
        }
        match answer {
            Ok(page) => {
                self.before = page.before;
                self.results.extend(page.results);
                if !std::mem::replace(&mut self.answered, true) {
                    self.list.select(Some(0));
                }
            }
            Err(Error::Invalid) => self.hint = true,
            Err(error) => self.error = Some(error),
        }
    }

    /// Waits for the running request, and forever without one.
    async fn answer(&mut self) -> Answer {
        match &mut self.running {
            Some(request) => request.await,
            None => std::future::pending().await,
        }
    }

    fn index_channels(&mut self, membership: &Arc<Membership>) {
        if self.catalog.ptr_eq(&Arc::downgrade(membership)) {
            return;
        }
        self.catalog = Arc::downgrade(membership);
        self.channels = membership
            .channels
            .iter()
            .filter(|channel| channel.kind == Kind::Text)
            .map(|channel| (channel.id, channel.name.clone()))
            .collect();
    }

    fn shown(&self) -> Vec<(&str, &SearchResult)> {
        self.results
            .iter()
            .filter_map(|result| {
                self.channels
                    .get(&result.channel_id)
                    .map(|name| (name.as_str(), result))
            })
            .collect()
    }

    /// Keeps the choice within the shown rows.
    fn settle(&mut self, results: usize) {
        let rows = results + usize::from(self.before != 0);
        let last = rows.checked_sub(1);
        if let Some(index) = self.list.selected() {
            self.list.select(last.map(|last| index.min(last)));
        }
    }

    fn move_down(&mut self) {
        let next = self.list.selected().map_or(0, |index| index + 1);
        self.list.select(Some(next));
    }

    /// Leaves the list above its first row, so Enter searches again.
    fn move_up(&mut self) {
        let next = self.list.selected().and_then(|index| index.checked_sub(1));
        self.list.select(next);
    }

    fn draw(&mut self, frame: &mut Frame, open: Option<Uuid>, lang: Language) {
        let shown = self.shown();
        let count = shown.len();
        let selected = self.list.selected();
        let mut entries = vec![(
            "Enter".to_owned(),
            lang.label(match selected {
                None => Label::SearchMessages,
                Some(index) if index < count => Label::OpenResult,
                Some(_) => Label::SearchMore,
            }),
        )];
        if count > 0 || self.before != 0 {
            entries.push(("↑/↓".to_owned(), lang.label(Label::SelectShortcut)));
        }
        if open.is_some() {
            entries.push(("Tab".to_owned(), lang.label(Label::SearchScope)));
        }
        let back = ("Esc", lang.label(Label::Back));
        entries.push((back.0.to_owned(), back.1));
        let help_lines = grid(&entries, back, frame.area());
        let [heading, input, scope, body, note, help] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(2),
            Constraint::Min(1),
            Constraint::Length(1),
            Constraint::Length(help_lines.len() as u16 + 1),
        ])
        .areas(frame.area());

        let width = usize::from(body.width.saturating_sub(2)).max(1);
        let mut items: Vec<_> = shown
            .iter()
            .enumerate()
            .map(|(index, (channel, result))| {
                ListItem::new(result_lines(
                    channel,
                    result,
                    selected == Some(index),
                    width,
                    lang,
                ))
            })
            .collect();
        if self.before != 0 {
            let more = Line::raw(lang.label(Label::SearchMore));
            items.push(ListItem::new(if selected == Some(count) {
                more.style(ACCENT.bold())
            } else {
                more
            }));
        }
        let status = if self.running.is_some() {
            Line::raw(lang.label(Label::SearchLoading)).dim()
        } else if self.hint {
            Line::raw(lang.label(Label::SearchHint)).yellow()
        } else if let Some(error) = self.error {
            Line::raw(lang.error(error)).yellow()
        } else if self.answered && items.is_empty() {
            Line::raw(lang.label(Label::SearchEmpty))
        } else {
            Line::default()
        };

        frame.render_widget(
            Paragraph::new(lang.label(Label::SearchMessages)).style(ACCENT.bold()),
            heading,
        );
        let [mark, input] =
            Layout::horizontal([Constraint::Length(2), Constraint::Min(1)]).areas(input);
        frame.render_widget(Paragraph::new("› ").style(ACCENT), mark);
        let (text, column) = self.field.display(false);
        // A long query scrolls, so the place of the cursor stays visible.
        let hidden = (column + 1).saturating_sub(input.width);
        frame.render_widget(Paragraph::new(text).scroll((0, hidden)), input);
        if input.width > 0 && input.height > 0 {
            frame.set_cursor_position((input.x + column - hidden, input.y));
        }
        let only_this = self.scope(open).is_some();
        let choice = |chosen: bool, label| {
            let text = format!("{} {}", if chosen { "●" } else { "○" }, lang.label(label));
            if chosen {
                Span::raw(text)
            } else {
                Span::raw(text).dim()
            }
        };
        let mut choices = vec![choice(!only_this, Label::SearchAllChannels)];
        if open.is_some() {
            choices.push(Span::raw("   "));
            choices.push(choice(only_this, Label::SearchThisChannel));
        }
        frame.render_widget(Paragraph::new(Line::from(choices)), scope);
        frame.render_stateful_widget(
            List::new(items)
                .highlight_symbol("› ")
                .highlight_spacing(HighlightSpacing::Always),
            body,
            &mut self.list,
        );
        frame.render_widget(Paragraph::new(status).wrap(Wrap { trim: true }), note);
        draw_footer(frame, help, help_lines);
    }
}

/// Searches messages until the user opens a result or closes the view.
pub(crate) async fn browse(
    terminal: &mut DefaultTerminal,
    input: &mut Input,
    lang: Language,
    shortcuts: &Shortcuts,
    session: &Session,
    work: &mut Workspace,
    search: &mut Search,
) -> io::Result<Outcome> {
    let outcome = interact(terminal, input, lang, shortcuts, session, work, search).await;
    search.running = None;
    outcome
}

async fn interact(
    terminal: &mut DefaultTerminal,
    input: &mut Input,
    lang: Language,
    shortcuts: &Shortcuts,
    session: &Session,
    work: &mut Workspace,
    search: &mut Search,
) -> io::Result<Outcome> {
    let mut updates = true;
    loop {
        let snapshot = work.snapshot.borrow_and_update().clone();
        if matches!(snapshot.link, Link::Removed(_)) {
            return Ok(Outcome::Closed);
        }
        search.index_channels(&snapshot.membership);
        let open = work.selected.filter(|id| search.channels.contains_key(id));
        if search.this_channel
            && (open.is_none() || search.asked.channel.is_some() && search.asked.channel != open)
        {
            search.invalidate();
            search.this_channel = open.is_some();
        }
        let count = search
            .results
            .iter()
            .filter(|r| search.channels.contains_key(&r.channel_id))
            .count();
        search.settle(count);
        terminal.draw(|frame| search.draw(frame, open, lang))?;
        let event = tokio::select! {
            event = read_event(input, InputMode::Normal) => event?,
            changed = work.snapshot.changed(), if updates => {
                updates = changed.is_ok();
                continue;
            }
            answer = search.answer() => {
                search.finish(answer, open);
                continue;
            }
        };
        let key = match event {
            None => return Ok(Outcome::Quit),
            Some(Event::Key(key)) => key,
            Some(Event::Paste(text)) => {
                search.field.paste(&text, QUERY_LIMIT);
                search.invalidate();
                continue;
            }
            Some(Event::FocusGained) => {
                work.focused.send_replace(true);
                work.wake.notify_one();
                continue;
            }
            Some(Event::FocusLost) => {
                work.focused.send_replace(false);
                continue;
            }
            Some(_) => continue,
        };
        match key.code {
            KeyCode::Esc => return Ok(Outcome::Closed),
            KeyCode::Up => search.move_up(),
            KeyCode::Down => search.move_down(),
            KeyCode::Tab => {
                if open.is_some() {
                    search.this_channel = !search.this_channel;
                    search.invalidate();
                }
            }
            KeyCode::Enter => {
                let request = match search.list.selected() {
                    None => search.submit(open),
                    Some(index) => {
                        if let Some((_, result)) = search.shown().get(index) {
                            return Ok(Outcome::Open {
                                channel: result.channel_id,
                                sequence: result.sequence,
                            });
                        }
                        search.more()
                    }
                };
                if let Some(request) = request {
                    search.start(session, request);
                }
            }
            _ if shortcuts.action(key) == Some(Shortcut::Search) => return Ok(Outcome::Closed),
            _ if shortcuts.action(key) == Some(Shortcut::Quit) => return Ok(Outcome::Quit),
            _ => {
                let before = search.field.text.clone();
                search.field.edit(key, QUERY_LIMIT);
                if search.field.text != before {
                    search.invalidate();
                }
            }
        }
    }
}

fn result_lines(
    channel: &str,
    result: &SearchResult,
    selected: bool,
    width: usize,
    lang: Language,
) -> Vec<Line<'static>> {
    let mut heading = format!("# {}  {}", safe_text(channel), safe_text(&result.nickname));
    if let Some(time) = result.created_at {
        heading.push_str("  ");
        heading.push_str(&lang.date_time(time.with_timezone(&Local)));
    }
    let heading = Line::raw(heading);
    let mut lines = vec![if selected {
        heading.style(ACCENT.bold())
    } else {
        heading.dim()
    }];
    lines.extend(wrap(&result.excerpt, width));
    if let Some(name) = &result.file_name {
        let rows = wrap(name, width.saturating_sub(2).max(1));
        lines.extend(rows.into_iter().enumerate().map(|(index, mut row)| {
            let mark = if index == 0 { "↳ " } else { "  " };
            row.spans.insert(0, Span::styled(mark, ACCENT));
            row
        }));
    }
    lines
}

/// Splits a found text into rows. Matches are bold and underlined, so they need no color.
fn wrap(segments: &[Segment], width: usize) -> Vec<Line<'static>> {
    let mut text: Vec<(char, bool)> = Vec::new();
    for segment in segments {
        let spaced = segment.text.replace(['\n', '\r', '\t'], " ");
        text.extend(safe_text(&spaced).chars().map(|ch| (ch, segment.matched)));
    }
    let mut rows = Vec::new();
    let mut rest = text.as_slice();
    loop {
        let blank = rest.iter().take_while(|(ch, _)| *ch == ' ').count();
        rest = &rest[blank..];
        if rest.is_empty() {
            return rows;
        }
        let mut columns = 0;
        let fitting = rest
            .iter()
            .take_while(|(ch, _)| {
                columns += ch.width().unwrap_or(0);
                columns <= width
            })
            .count();
        let end = if fitting == rest.len() {
            fitting
        } else {
            // A word that is longer than the row breaks inside.
            rest[..=fitting]
                .iter()
                .rposition(|(ch, _)| *ch == ' ')
                .unwrap_or(fitting.max(1))
        };
        let (row, next) = rest.split_at(end);
        rows.push(Line::from_iter(row.chunk_by(|(_, a), (_, b)| a == b).map(
            |part| {
                let span = Span::raw(part.iter().map(|(ch, _)| ch).collect::<String>());
                if part[0].1 {
                    span.bold().underlined()
                } else {
                    span
                }
            },
        )));
        rest = next;
    }
}

#[cfg(test)]
mod tests {
    use crate::workspace::Snapshot;

    use ratatui::{Terminal, backend::TestBackend, style::Modifier};

    use super::*;
    use crate::{
        api::{Channel, Participant},
        workspace::History,
    };

    const ROOM: Uuid = Uuid::from_u128(1);
    const OTHER: Uuid = Uuid::from_u128(2);

    fn segment(text: &str, matched: bool) -> Segment {
        Segment {
            text: text.into(),
            matched,
        }
    }

    fn result(sequence: i64, channel_id: Uuid) -> SearchResult {
        SearchResult {
            sequence,
            channel_id,
            nickname: "Ada".into(),
            created_at: None,
            excerpt: vec![segment("a red ", false), segment("apple", true)],
            file_name: None,
        }
    }

    fn snapshot(channels: &[Uuid]) -> Snapshot {
        Snapshot {
            membership: Arc::new(Membership {
                participant: Participant {
                    id: Uuid::nil(),
                    nickname: "guest".into(),
                    role: "participant".into(),
                    mic_muted: false,
                    banned: false,
                },
                categories: Vec::new(),
                unread: None,
                channels: channels
                    .iter()
                    .map(|&id| Channel {
                        id,
                        name: "room".into(),
                        kind: Kind::Text,
                        archived: false,
                        category_id: String::new(),
                    })
                    .collect(),
            }),
            history: Arc::new(History::default()),
            outbox: Arc::default(),
            unread: Arc::default(),
            link: Link::Online,
            notice: None,
        }
    }

    fn page(results: Vec<SearchResult>, before: i64) -> Answer {
        Ok(SearchPage { results, before })
    }

    #[test]
    fn a_search_needs_three_characters_and_selects_its_first_result() {
        let mut search = Search {
            field: Field::with_text(" ap ".into()),
            ..Search::default()
        };
        assert_eq!(search.submit(Some(ROOM)), None);
        assert!(search.hint);

        search.field = Field::with_text(" apple ".into());
        search.this_channel = true;
        let request = search.submit(Some(ROOM)).unwrap();
        assert_eq!((request.query.as_str(), request.before), ("apple", 0));
        assert_eq!(request.channel, Some(ROOM));
        assert!(!search.hint);
        search.finish(page(vec![result(9, ROOM)], 0), Some(ROOM));
        assert_eq!(search.list.selected(), Some(0));
        search.move_up();
        assert_eq!(search.list.selected(), None, "Enter searches again");

        // The answer to an older text must not catch the Enter for the new one.
        search.submit(Some(ROOM));
        search.field = Field::with_text("apples".into());
        search.finish(page(vec![result(9, ROOM)], 0), Some(ROOM));
        assert_eq!(search.list.selected(), None);
        assert!(search.results.is_empty());

        search.submit(None);
        search.finish(Err(Error::Invalid), None);
        assert!(search.hint && search.error.is_none());
    }

    #[test]
    fn editing_cancels_the_page_and_discards_its_cursor() {
        let mut search = Search {
            field: Field::with_text("apple".into()),
            ..Search::default()
        };
        search.submit(None);
        search.finish(page(vec![result(9, ROOM)], 9), None);
        search.running = Some(Box::pin(std::future::pending()));
        search.invalidate();
        assert!(search.running.is_none() && search.list.selected().is_none());
        assert!(search.results.is_empty() && search.more().is_none());
        assert_eq!(search.field.text, "apple");
    }

    #[test]
    fn a_failed_next_page_keeps_the_results_and_can_be_repeated() {
        let mut search = Search {
            field: Field::with_text("apple".into()),
            ..Search::default()
        };
        search.submit(None);
        search.finish(page(vec![result(9, ROOM)], 9), None);
        search.move_down();
        assert_eq!(search.more().unwrap().before, 9);
        search.finish(Err(Error::Network), None);
        assert_eq!((search.results.len(), search.before), (1, 9));
        assert_eq!(search.error, Some(Error::Network));
        assert_eq!(search.more().unwrap().before, 9);
        assert_eq!(search.error, None);
        search.finish(page(vec![result(4, ROOM)], 0), None);
        assert_eq!(search.results.len(), 2);
        assert_eq!(search.list.selected(), Some(1), "the first new result");
        assert_eq!(search.more(), None);
    }

    #[test]
    fn results_of_removed_channels_disappear() {
        let mut search = Search {
            field: Field::with_text("apple".into()),
            ..Search::default()
        };
        search.submit(None);
        search.finish(page(vec![result(9, ROOM), result(8, OTHER)], 0), None);
        search.move_down();
        let left = snapshot(&[ROOM]);
        search.index_channels(&left.membership);
        assert_eq!(search.shown().len(), 1);
        search.settle(1);
        assert_eq!(search.list.selected(), Some(0));
        search.settle(0);
        assert_eq!(search.list.selected(), None);
    }

    #[test]
    fn rows_break_between_words_and_keep_the_matches() {
        let rows = wrap(
            &[
                segment("one\ntwo ", false),
                segment("three", true),
                segment(" fourfourfour\u{1b}", false),
            ],
            9,
        );
        let text: Vec<_> = rows.iter().map(ToString::to_string).collect();
        assert_eq!(text, ["one two", "three", "fourfourf", "our"]);
        let style = rows[1].spans[0].style.add_modifier;
        assert_eq!(style, Modifier::BOLD | Modifier::UNDERLINED);
        assert!(rows[0].spans[0].style.add_modifier.is_empty());
        assert_eq!(wrap(&[segment("日本", true)], 1).len(), 2);
        assert!(wrap(&[], 9).is_empty());
    }

    #[test]
    fn a_small_terminal_shows_the_results_and_the_way_back() {
        let mut search = Search {
            field: Field::with_text("apple".into()),
            ..Search::default()
        };
        search.submit(None);
        search.finish(page(vec![result(9, ROOM)], 9), None);
        let mut terminal = Terminal::new(TestBackend::new(40, 16)).unwrap();
        terminal
            .draw(|frame| {
                search.index_channels(&snapshot(&[ROOM]).membership);
                search.draw(frame, Some(ROOM), Language::Polish);
            })
            .unwrap();
        let screen = terminal.backend().to_string();
        for text in [
            "Szukaj wiadomości",
            "● Wszystkie kanały   ○ Ten kanał",
            "› # room  Ada",
            "a red apple",
            "Pokaż więcej wyników",
            "[Esc]",
        ] {
            assert!(screen.contains(text), "{text} in\n{screen}");
        }
    }
}
