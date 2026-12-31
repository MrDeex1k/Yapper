use std::{
    collections::{HashMap, HashSet},
    io,
    time::{Duration, Instant},
};

use crossterm::event::{Event, KeyCode};
use ratatui::{
    DefaultTerminal, Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Paragraph, Wrap},
};
use tokio::task::JoinSet;
use uuid::Uuid;

use crate::{
    Input, InputMode,
    api::{Error, Message, Person, Poll, Session},
    app::{ACCENT, names, rows_of},
    copy::{Label, Language},
    events::Link,
    field::safe_text,
    read_event,
    shortcut_view::{draw_footer, grid},
    shortcuts::{Shortcut, Shortcuts},
    workspace::{Action, History, Workspace},
};

/// A second press within this time is a double press or a held key, not a change of mind.
const REPEAT_TIME: Duration = Duration::from_millis(500);

/// The same step as in the message history.
const SCROLL_ROWS: u16 = 8;

/// An option of a poll: the message and the index of the option.
type Place = (Uuid, usize);

/// Decides which presses become votes.
#[derive(Default)]
struct Votes {
    running: HashSet<Place>,
    last: Option<(Place, Instant)>,
    /// Votes accepted by the server whose message revision has not been refreshed yet.
    synced: HashMap<Place, (bool, i64)>,
}

/// The option that the next vote goes to.
#[derive(Default)]
struct Selection {
    place: Option<Place>,
    /// The selected poll was deleted. An arrow key has to choose the next option, so that a
    /// press meant for the old poll does not vote in another one.
    lost: bool,
}

impl Selection {
    /// Follows the selected option, and starts with the first one.
    fn update(&mut self, places: &[Place]) {
        if self.place.is_some_and(|place| !places.contains(&place)) {
            self.place = None;
            self.lost = true;
        }
        if !self.lost {
            self.place = self.place.or_else(|| places.first().copied());
        }
    }

    fn step(&mut self, places: &[Place], down: bool) {
        let index = places.iter().position(|&place| Some(place) == self.place);
        let next = index.map_or(0, |index| {
            if down {
                (index + 1).min(places.len() - 1)
            } else {
                index.saturating_sub(1)
            }
        });
        self.place = places.get(next).copied();
        self.lost = false;
    }
}

impl Votes {
    /// Returns whether to cast or withdraw the vote and the message revision, or `None` when
    /// the press sends nothing.
    fn press(
        &mut self,
        history: &History,
        place: Place,
        me: Uuid,
        archived: bool,
        now: Instant,
    ) -> Option<(bool, i64)> {
        let (id, option) = place;
        let (message, poll) = polls_of(history).find(|(message, _)| message.id == id)?;
        let option = poll.options.get(option)?;
        let repeated = self.last.is_some_and(|(last, at)| {
            last == place && now.saturating_duration_since(at) < REPEAT_TIME
        });
        self.last = Some((place, now));
        if archived || poll.closed_at.is_some() || repeated || !self.running.insert(place) {
            return None;
        }
        let own = match self.synced.get(&place) {
            Some(&(active, revision)) if revision == message.revision => active,
            _ => is_own(&option.voters, me),
        };
        Some((!own, message.revision))
    }

    fn answered(&mut self, place: Place, revision: i64, active: bool, ok: bool) {
        self.running.remove(&place);
        if ok {
            self.synced.insert(place, (active, revision));
        } else if self.last.is_some_and(|(last, _)| last == place) {
            self.last = None;
        }
    }
}

/// Lists the polls of the open channel, where the user can vote.
/// Returns `false` when the program must end.
pub(crate) async fn browse(
    terminal: &mut DefaultTerminal,
    input: &mut Input,
    lang: Language,
    shortcuts: &Shortcuts,
    session: &Session,
    work: &mut Workspace,
) -> io::Result<bool> {
    let mut selection = Selection::default();
    let mut scroll = Scroll::default();
    let mut votes = Votes::default();
    let mut requests: JoinSet<(Place, i64, bool, Result<(), Error>)> = JoinSet::new();
    let mut problem = None;
    let mut open = true;
    let result = loop {
        let snapshot = work.snapshot.borrow_and_update().clone();
        if matches!(snapshot.link, Link::Removed(_)) {
            break Ok(true);
        }
        let me = snapshot.membership.participant.id;
        let channel = snapshot.membership.channels.iter().find(|channel| {
            work.selected == Some(channel.id) && snapshot.history.channel == Some(channel.id)
        });
        let nothing = History::default();
        let history = channel.map_or(&nothing, |_| &*snapshot.history);
        let archived = channel.is_none_or(|channel| channel.archived);
        let places = places_of(history);
        let previous = selection.place;
        selection.update(&places);
        let selected = selection.place;
        if selected != previous {
            scroll.offset = 0;
        }
        terminal.draw(|frame| {
            let body = draw(frame, archived, problem, shortcuts, lang);
            draw_list(frame, body, history, selected, me, &mut scroll, lang);
        })?;
        let event = tokio::select! {
            event = read_event(input, InputMode::Normal) => match event {
                Ok(event) => event,
                Err(error) => break Err(error),
            },
            changed = work.snapshot.changed(), if open => {
                open = changed.is_ok();
                continue;
            }
            Some(answer) = requests.join_next() => {
                if let Ok((place, revision, active, result)) = answer {
                    votes.answered(place, revision, active, result.is_ok());
                    match result {
                        Ok(()) if snapshot.link != Link::Online => {
                            let _ = work.actions.send(Action::RefreshChat);
                        }
                        Ok(()) => {}
                        Err(err) => {
                            problem = Some(err);
                            let action = if matches!(err, Error::Archived) {
                                Action::Refresh
                            } else {
                                Action::RefreshChat
                            };
                            let _ = work.actions.send(action);
                        }
                    }
                }
                continue;
            }
        };
        let key = match event {
            None => break Ok(false),
            Some(Event::Key(key)) => key,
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
            KeyCode::Esc => break Ok(true),
            KeyCode::Up | KeyCode::Down => {
                selection.step(&places, key.code == KeyCode::Down);
                scroll.offset = 0;
                problem = None;
            }
            KeyCode::Enter => {
                if let Some(channel) = channel
                    && let Some(place) = selected
                    && let Some((active, revision)) =
                        votes.press(history, place, me, archived, Instant::now())
                {
                    problem = None;
                    let session = session.clone();
                    let channel = channel.id;
                    requests.spawn(async move {
                        let (message, option) = place;
                        (
                            place,
                            revision,
                            active,
                            session.vote(channel, message, option, active).await,
                        )
                    });
                }
            }
            _ => match shortcuts.action(key) {
                Some(Shortcut::Quit) => break Ok(false),
                Some(Shortcut::Polls) => break Ok(true),
                Some(Shortcut::ScrollUp) => {
                    scroll.offset = scroll.offset.saturating_sub(SCROLL_ROWS)
                }
                Some(Shortcut::ScrollDown) => {
                    scroll.offset = scroll.offset.saturating_add(SCROLL_ROWS);
                }
                Some(Shortcut::Older) => {
                    if let Some(channel) = channel {
                        let _ = work.actions.send(Action::Older(channel.id));
                    }
                }
                _ => {}
            },
        }
    };
    // A vote on its way still counts after the list closes.
    requests.detach_all();
    result
}

/// Shows each option with its voters, and the totals below them.
pub(crate) fn poll_lines(poll: &Poll, me: Uuid, lang: Language) -> Vec<Line<'static>> {
    results(poll, me, lang, false)
}

fn results(poll: &Poll, me: Uuid, lang: Language, full: bool) -> Vec<Line<'static>> {
    let mut lines: Vec<_> = poll
        .options
        .iter()
        .map(|option| {
            let own = is_own(&option.voters, me);
            let mark = Span::raw(if own { "[x] " } else { "[ ] " });
            let mut spans = vec![
                if own { mark.fg(ACCENT) } else { mark },
                Span::raw(safe_text(&option.text)),
                Span::raw(format!("  {}", option.voters.len())).bold(),
            ];
            if !option.voters.is_empty() {
                let list = if full {
                    option
                        .voters
                        .iter()
                        .map(|person| safe_text(&person.nickname))
                        .collect::<Vec<_>>()
                        .join(", ")
                } else {
                    names(&option.voters)
                };
                spans.push(Span::raw(format!("  {list}")).dim());
            }
            Line::from(spans)
        })
        .collect();
    let mut summary = {
        let votes: usize = poll.options.iter().map(|option| option.voters.len()).sum();
        let active_options = poll
            .options
            .iter()
            .filter(|option| !option.voters.is_empty())
            .count();
        let people = if active_options <= 1 {
            votes
        } else {
            let mut ids = HashSet::with_capacity(votes);
            for option in &poll.options {
                for person in &option.voters {
                    ids.insert(person.id);
                }
            }
            ids.len()
        };
        format!(
            "{}: {} · {}: {}",
            lang.label(Label::PollVotes),
            votes,
            lang.label(Label::PollVoters),
            people
        )
    };
    if poll.closed_at.is_some() {
        summary.push_str(" · ");
        summary.push_str(lang.label(Label::PollClosed));
    }
    lines.push(Line::raw(summary).dim());
    lines
}

fn is_own(voters: &[Person], me: Uuid) -> bool {
    voters.iter().any(|person| person.id == me)
}

/// Returns the loaded polls, the newest first.
fn polls_of(history: &History) -> impl Iterator<Item = (&Message, &Poll)> {
    history
        .messages
        .iter()
        .rev()
        .filter_map(|message| Some((message, message.poll.as_ref()?)))
}

fn places_of(history: &History) -> Vec<Place> {
    polls_of(history)
        .flat_map(|(message, poll)| (0..poll.options.len()).map(|option| (message.id, option)))
        .collect()
}

/// Draws everything around the list and returns the place for it.
fn draw(
    frame: &mut Frame,
    archived: bool,
    problem: Option<Error>,
    shortcuts: &Shortcuts,
    lang: Language,
) -> Rect {
    let back = ("Esc", lang.label(Label::Back));
    let mut entries = vec![("↑/↓".to_owned(), lang.label(Label::SelectShortcut))];
    if !archived {
        entries.push(("Enter".to_owned(), lang.label(Label::Vote)));
    }
    entries.push((
        shortcuts.key(Shortcut::Older).to_string(),
        lang.shortcut(Shortcut::Older),
    ));
    entries.push((
        format!(
            "{}/{}",
            shortcuts.key(Shortcut::ScrollUp),
            shortcuts.key(Shortcut::ScrollDown)
        ),
        lang.label(Label::PollVoters),
    ));
    entries.push((back.0.to_owned(), back.1));
    let help_lines = grid(&entries, back, frame.area());
    let [heading, body, feedback, help] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(1),
        Constraint::Length(2),
        Constraint::Length(help_lines.len() as u16 + 1),
    ])
    .areas(frame.area());
    frame.render_widget(
        Paragraph::new(lang.label(Label::Polls)).style(Style::new().fg(Color::Cyan).bold()),
        heading,
    );
    if let Some(error) = problem {
        frame.render_widget(
            Paragraph::new(lang.error(error))
                .wrap(Wrap { trim: true })
                .yellow(),
            feedback,
        );
    }
    draw_footer(frame, help, help_lines);
    body
}

#[derive(Default)]
struct Scroll {
    top: usize,
    // Wrapped rows within an option too tall for the viewport.
    offset: u16,
}

/// Keep the selected option visible even when the names span several screens.
fn draw_list(
    frame: &mut Frame,
    area: Rect,
    history: &History,
    selected: Option<Place>,
    me: Uuid,
    scroll: &mut Scroll,
    lang: Language,
) {
    let mut lines = Vec::new();
    // The question stays with the first option.
    let mut wanted = 0..0;
    let mut show_totals = false;
    for (message, poll) in polls_of(history) {
        if !lines.is_empty() {
            lines.push(Line::default());
        }
        let question = lines.len();
        lines.push(Line::from(vec![
            Span::raw(safe_text(&message.body)).bold(),
            Span::raw(format!("  {}", safe_text(&message.nickname))).dim(),
        ]));
        for (option, mut line) in results(poll, me, lang, true).into_iter().enumerate() {
            let chosen = selected == Some((message.id, option));
            line.spans
                .insert(0, Span::raw(if chosen { "› " } else { "  " }));
            if chosen {
                wanted = if option == 0 { question } else { lines.len() }..lines.len() + 1;
                show_totals = option + 1 == poll.options.len();
                line = line.bold();
            }
            lines.push(line);
        }
    }
    if lines.is_empty() {
        lines.push(Line::raw(lang.label(Label::NoPolls)));
    }
    let height = usize::from(area.height);
    let block_start = wanted.start;
    // Keep the totals reachable below the last option of a poll.
    let end = wanted.end + usize::from(show_totals);
    // Measure each wrapped line once, starting at the selection (and its question) and working upward.
    let earliest = scroll.top.min(block_start);
    scroll.top = block_start;
    let mut rows = rows_of(&lines[block_start..end], area.width);
    let overflow = rows.saturating_sub(height);
    while scroll.top > earliest && rows < height {
        rows += rows_of(&lines[scroll.top - 1..scroll.top], area.width);
        if rows > height {
            break;
        }
        scroll.top -= 1;
    }
    scroll.offset = scroll
        .offset
        .min(u16::try_from(overflow).unwrap_or(u16::MAX));
    frame.render_widget(
        Paragraph::new(lines.split_off(scroll.top))
            .wrap(Wrap { trim: false })
            .scroll((scroll.offset, 0)),
        area,
    );
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use ratatui::{Terminal, backend::TestBackend};

    use super::*;
    use crate::api::PollOption;

    const ME: Uuid = Uuid::from_u128(1);

    fn poll(options: &[(&str, &[(u128, &str)])]) -> Poll {
        Poll {
            closed_at: None,
            options: options
                .iter()
                .map(|(text, voters)| PollOption {
                    text: (*text).into(),
                    voters: voters
                        .iter()
                        .map(|&(id, nickname)| Person {
                            id: Uuid::from_u128(id),
                            nickname: nickname.into(),
                        })
                        .collect(),
                })
                .collect(),
        }
    }

    fn message(sequence: i64, poll: Option<Poll>) -> Message {
        Message {
            id: Uuid::from_u128(sequence as u128),
            sequence,
            revision: sequence,
            author_id: Uuid::nil(),
            nickname: "Ada".into(),
            body: format!("Question {sequence}?"),
            created_at: None,
            attachments: Vec::new(),
            reactions: Vec::new(),
            poll,
        }
    }

    fn history(messages: Vec<Message>) -> History {
        let mut history = History::default();
        history.messages = messages;
        history
    }

    fn text(poll: &Poll) -> Vec<String> {
        poll_lines(poll, ME, Language::Polish)
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn a_poll_shows_its_votes_and_who_cast_them() {
        let crowd = [(1, "Kuba"), (2, "Ola"), (3, "Jan"), (4, "Ewa")];
        let mut shown = poll(&[
            ("Da Grasso", &crowd),
            ("W domu", &[(2, "Ola")]),
            ("Bar", &[]),
        ]);
        assert_eq!(
            text(&shown),
            [
                "[x] Da Grasso  4  Kuba, Ola, Jan +1",
                "[ ] W domu  1  Ola",
                "[ ] Bar  0",
                "Głosy: 5 · Osoby: 4",
            ]
        );
        shown.closed_at = Some("2026-12-30T10:00:00Z".into());
        assert_eq!(text(&shown)[3], "Głosy: 5 · Osoby: 4 · Ankieta zamknięta");
        let history = history(vec![message(1, Some(shown))]);
        let rendered = screen(&history, Some((ME, 0)), 80, 24);
        assert!(rendered.contains("Kuba, Ola, Jan, Ewa"), "{rendered}");
        assert_eq!(
            text(&poll(&[("A", &[]), ("B", &[])])),
            ["[ ] A  0", "[ ] B  0", "Głosy: 0 · Osoby: 0"]
        );
    }

    #[test]
    fn control_characters_of_other_people_do_not_reach_the_terminal() {
        let shown = poll(&[("Bar\u{1b}[2J", &[(2, "O\u{202e}la\u{7}")])]);
        assert_eq!(text(&shown)[0], "[ ] Bar[2J  1  Ola");
    }

    #[test]
    fn enter_casts_a_vote_and_withdraws_an_own_one() {
        let history = history(vec![message(
            1,
            Some(poll(&[("A", &[(1, "Me"), (2, "Ola")]), ("B", &[])])),
        )]);
        let mut votes = Votes::default();
        let first = (Uuid::from_u128(1), 0);
        let second = (Uuid::from_u128(1), 1);
        let now = Instant::now();
        assert_eq!(
            votes.press(&history, first, ME, false, now),
            Some((false, 1))
        );
        assert_eq!(
            votes.press(&history, second, ME, false, now),
            Some((true, 1))
        );
    }

    #[test]
    fn a_second_enter_waits_for_the_first() {
        let voted = |voters| history(vec![message(1, Some(poll(&[("A", voters), ("B", &[])])))]);
        let place = (Uuid::from_u128(1), 0);
        let start = Instant::now();
        let after = |millis| start + Duration::from_millis(millis);
        let mut votes = Votes::default();
        assert_eq!(
            votes.press(&voted(&[]), place, ME, false, start),
            Some((true, 1))
        );
        // A slow server has not answered yet.
        assert_eq!(votes.press(&voted(&[]), place, ME, false, after(900)), None);
        votes.answered(place, 1, true, true);
        // A fast server answers between two presses, and a held key repeats them.
        let own = voted(&[(1, "Me")]);
        for millis in [1300, 1700, 2100] {
            assert_eq!(votes.press(&own, place, ME, false, after(millis)), None);
        }
        assert_eq!(
            votes.press(&own, place, ME, false, after(2700)),
            Some((false, 1))
        );
    }

    #[test]
    fn a_failed_vote_can_be_retried_at_once_and_stale_history_still_toggles() {
        let stale = history(vec![message(1, Some(poll(&[("A", &[]), ("B", &[])])))]);
        let place = (Uuid::from_u128(1), 0);
        let start = Instant::now();
        let mut votes = Votes::default();
        assert_eq!(
            votes.press(&stale, place, ME, false, start),
            Some((true, 1))
        );
        votes.answered(place, 1, true, false);
        assert_eq!(
            votes.press(&stale, place, ME, false, start + Duration::from_millis(100)),
            Some((true, 1))
        );
        votes.answered(place, 1, true, true);
        // Even before history refreshes, pressing after REPEAT_TIME withdraws instead of repeating.
        assert_eq!(
            votes.press(&stale, place, ME, false, start + Duration::from_millis(700)),
            Some((false, 1))
        );
    }

    #[test]
    fn closed_archived_and_missing_polls_send_nothing() {
        let mut closed = poll(&[("A", &[]), ("B", &[])]);
        closed.closed_at = Some("2026-12-30T10:00:00Z".into());
        let history = history(vec![
            message(1, Some(closed)),
            message(2, Some(poll(&[("A", &[]), ("B", &[])]))),
            message(3, None),
        ]);
        let mut votes = Votes::default();
        for (sequence, option, archived) in [
            (1, 0, false),
            (2, 0, true),
            (2, 2, false),
            (3, 0, false),
            (4, 0, false),
        ] {
            let place = (Uuid::from_u128(sequence), option);
            let sent = votes.press(&history, place, ME, archived, Instant::now());
            assert_eq!(sent, None, "{sequence} {option}");
        }
    }

    #[test]
    fn the_selection_passes_through_all_polls_and_survives_new_ones() {
        let mut history = history(vec![
            message(1, Some(poll(&[("A", &[]), ("B", &[])]))),
            message(2, None),
            message(3, Some(poll(&[("C", &[]), ("D", &[])]))),
        ]);
        let place = |sequence: u128, option| (Uuid::from_u128(sequence), option);
        let places = places_of(&history);
        assert_eq!(places, [place(3, 0), place(3, 1), place(1, 0), place(1, 1)]);
        let mut selection = Selection::default();
        selection.update(&places);
        assert_eq!(selection.place, Some(place(3, 0)));
        for _ in 0..5 {
            selection.step(&places, true);
        }
        assert_eq!(selection.place, Some(place(1, 1)));
        selection.step(&places, false);
        history
            .messages
            .push(message(4, Some(poll(&[("E", &[]), ("F", &[])]))));
        selection.update(&places_of(&history));
        assert_eq!(selection.place, Some(place(1, 0)));
    }

    #[test]
    fn a_deleted_poll_passes_its_selection_on_only_after_an_arrow_key() {
        let old = [(Uuid::from_u128(1), 1)];
        let new = [(Uuid::from_u128(2), 0), (Uuid::from_u128(2), 1)];
        let mut selection = Selection::default();
        selection.update(&old);
        for _ in 0..2 {
            selection.update(&new);
            assert_eq!(selection.place, None, "Enter has no option to vote for");
        }
        selection.step(&new, true);
        assert_eq!(selection.place, Some(new[0]));
        selection.update(&new);
        assert_eq!(selection.place, Some(new[0]));
        selection.step(&[], true);
        assert_eq!(selection.place, None);
    }

    fn screen(history: &History, selected: Option<Place>, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| {
                draw_list(
                    frame,
                    frame.area(),
                    history,
                    selected,
                    ME,
                    &mut Scroll::default(),
                    Language::English,
                )
            })
            .unwrap();
        terminal.backend().to_string()
    }

    #[test]
    fn a_long_option_keeps_its_count_visible() {
        let long = "ż".repeat(80);
        let history = history(vec![message(
            1,
            Some(poll(&[(&long, &[(2, "Ola")]), ("B", &[])])),
        )]);
        let screen = screen(&history, Some((Uuid::from_u128(1), 0)), 80, 24);
        assert_eq!(screen.matches('ż').count(), 80, "{screen}");
        assert!(screen.contains("1  Ola"), "{screen}");
        assert!(screen.contains("› [ ] "), "{screen}");
    }

    #[test]
    fn the_last_voter_is_reachable_on_a_small_screen() {
        let voters = (1..=60)
            .map(|id| (id, "Someone"))
            .chain([(61, "Last")])
            .collect::<Vec<_>>();
        let history = history(vec![message(1, Some(poll(&[("A", &voters), ("B", &[])])))]);
        let mut terminal = Terminal::new(TestBackend::new(32, 5)).unwrap();
        let mut scroll = Scroll {
            top: 0,
            offset: u16::MAX,
        };
        terminal
            .draw(|frame| {
                draw_list(
                    frame,
                    frame.area(),
                    &history,
                    Some((ME, 0)),
                    ME,
                    &mut scroll,
                    Language::English,
                )
            })
            .unwrap();
        assert!(scroll.offset > 0);
        assert!(terminal.backend().to_string().contains("Last"));
        // Scrolling back up reaches the question of the first option.
        scroll.offset = 0;
        terminal
            .draw(|frame| {
                draw_list(
                    frame,
                    frame.area(),
                    &history,
                    Some((ME, 0)),
                    ME,
                    &mut scroll,
                    Language::English,
                )
            })
            .unwrap();
        assert!(terminal.backend().to_string().contains("Question 1?"));
    }

    #[test]
    fn the_selected_option_stays_on_a_small_screen() {
        let options: Vec<_> = (0..10).map(|index| format!("option {index}")).collect();
        let options: Vec<(&str, &[(u128, &str)])> = options
            .iter()
            .map(|text| (text.as_str(), [].as_slice()))
            .collect();
        let history = history(
            (1..=5)
                .map(|sequence| message(sequence, Some(poll(&options))))
                .collect(),
        );
        let mut scroll = Scroll::default();
        let mut terminal = Terminal::new(TestBackend::new(40, 6)).unwrap();
        for place in places_of(&history)
            .into_iter()
            .chain([(Uuid::from_u128(5), 0)])
        {
            terminal
                .draw(|frame| {
                    draw_list(
                        frame,
                        frame.area(),
                        &history,
                        Some(place),
                        ME,
                        &mut scroll,
                        Language::English,
                    )
                })
                .unwrap();
            let screen = terminal.backend().to_string();
            assert!(
                screen.contains(&format!("› [ ] option {}", place.1)),
                "{place:?}\n{screen}"
            );
        }
        // The way back to the first option shows its question too.
        assert!(terminal.backend().to_string().contains("Question 5?"));
    }
}
