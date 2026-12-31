use std::{collections::HashMap, io, time::Duration};

use chrono::{Datelike, Local, NaiveDate};
use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    DefaultTerminal, Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap},
};
use tokio::{
    sync::mpsc,
    time::{Instant, sleep_until},
};
use uuid::Uuid;
use yapper_message_text::Day;

use crate::{
    Input, InputMode,
    api::{Attachment, Channel, Kind, Person, Reaction, Storage},
    copy::{Label, Language},
    events::Link,
    field::{Direction, Field, safe_message, safe_text},
    files, files_view,
    launcher::Joined,
    polls_view, read_event, search_view,
    settings::Settings,
    shortcut_view,
    shortcuts::{Binding, Shortcut, Shortcuts},
    staff::{self, Outcome},
    voice, voice_view,
    workspace::{Action, Delivery, Snapshot, Workspace},
};

const COMPOSE_LIMIT: usize = 2000;
/// The most rows of a draft that the composer shows at once.
const COMPOSE_ROWS: u16 = 5;
/// How many people an emoji or an option of a poll names before it only counts the others.
const NAMED_PEOPLE: usize = 3;
/// How long an opened search result stands out.
const HIGHLIGHT: Duration = Duration::from_secs(3);
const WIDE_TERMINAL: u16 = 76;
pub(crate) const ACCENT: Color = Color::Cyan;

pub(crate) async fn run(
    terminal: &mut DefaultTerminal,
    input: &mut Input,
    settings: &mut Settings,
    shortcuts: &mut Shortcuts,
    joined: Joined,
) -> io::Result<bool> {
    let session = joined.session;
    let mut work = Workspace::start(session.clone(), joined.membership, settings.voice().clone());
    let mut model = App {
        name: joined.name,
        storage: joined.storage,
        cursor: work.selected,
        folder: Field::with_text(files::download_folder().display().to_string()),
        ..App::default()
    };
    let result = interact(
        terminal, input, settings, shortcuts, &mut model, &mut work, &session,
    )
    .await;
    // A queued message and the call may need a few seconds to end.
    let closing = settings.language.label(Label::Closing);
    let _ = terminal.draw(|frame| frame.render_widget(Paragraph::new(closing), frame.area()));
    work.close().await;
    session.sign_out().await;
    result
}

async fn interact(
    terminal: &mut DefaultTerminal,
    input: &mut Input,
    settings: &mut Settings,
    shortcuts: &mut Shortcuts,
    model: &mut App,
    work: &mut Workspace,
    session: &crate::api::Session,
) -> io::Result<bool> {
    let mut snapshot_open = true;
    let mut voice_open = true;
    loop {
        let snapshot = work.snapshot.borrow_and_update().clone();
        let voice = work.voice.borrow_and_update().clone();
        if work.selected.is_some_and(|id| {
            !channel_entries(&snapshot)
                .any(|entry| entry.id == id && matches!(entry.kind, Kind::Text))
        }) {
            work.select(None);
        }
        let selected = work.selected;
        model.update(&snapshot, &work.actions);
        let language = settings.language;
        terminal
            .draw(|frame| model.draw(frame, &snapshot, &voice, language, shortcuts, selected))?;
        model.load_pages(&snapshot, &work.actions);
        let highlighted = model.highlighted_until;
        tokio::select! {
            event = read_event(input, InputMode::Normal) => match event? {
                None => return Ok(false),
                Some(Event::Key(key)) if key.code == shortcut_view::SETTINGS_KEY => {
                    if !shortcut_view::edit(terminal, input, shortcuts, language).await? {
                        return Ok(false);
                    }
                }
                Some(Event::Key(key)) => match shortcuts.action(key) {
                    Some(Shortcut::Language) => settings.switch_language(),
                    Some(Shortcut::Server) => return Ok(true),
                    Some(Shortcut::Quit) => return Ok(false),
                    Some(Shortcut::Microphone) => voice.microphone(),
                    Some(Shortcut::Leave) => voice.leave(),
                    Some(Shortcut::Voice) => {
                        if !voice_view::edit(terminal, input, settings, work).await? {
                            return Ok(false);
                        }
                    }
                    Some(Shortcut::Files) => {
                        if !files_view::browse(
                            terminal,
                            input,
                            language,
                            shortcuts,
                            session,
                            work,
                            &mut model.folder,
                        )
                        .await?
                        {
                            return Ok(false);
                        }
                    }
                    Some(Shortcut::Polls) if !matches!(snapshot.link, Link::Removed(_)) => {
                        if !polls_view::browse(terminal, input, language, shortcuts, session, work)
                            .await?
                        {
                            return Ok(false);
                        }
                    }
                    Some(Shortcut::Search) if !matches!(snapshot.link, Link::Removed(_)) => {
                        let search = &mut model.search;
                        match search_view::browse(
                            terminal, input, language, shortcuts, session, work, search,
                        )
                        .await?
                        {
                            search_view::Outcome::Closed => {}
                            search_view::Outcome::Open { channel, sequence } => {
                                model.open_result(channel, sequence, work);
                            }
                            search_view::Outcome::Quit => return Ok(false),
                        }
                    }
                    Some(Shortcut::Staff) if snapshot.membership.participant.staff() => {
                        match staff::manage(terminal, input, language, session, work, model.cursor).await? {
                            Outcome::Closed => {}
                            Outcome::SignedOut => return Ok(true),
                            Outcome::Quit => return Ok(false),
                        }
                    }
                    action => model.key(key, action, &snapshot, work),
                },
                Some(Event::Paste(text)) => model.paste(&text, &snapshot, work),
                Some(Event::FocusGained) => {
                    work.focused.send_replace(true);
                    work.wake.notify_one();
                }
                Some(Event::FocusLost) => {
                    work.focused.send_replace(false);
                }
                _ => {},
            },
            updated = work.snapshot.changed(), if snapshot_open => snapshot_open = updated.is_ok(),
            updated = work.voice.changed(), if voice_open => voice_open = updated.is_ok(),
            () = sleep_until(highlighted.unwrap_or_else(Instant::now)), if highlighted.is_some() => {
                model.highlighted_until = None;
            }
        }
    }
}

#[derive(Default)]
struct App {
    name: String,
    storage: Storage,
    cursor: Option<Uuid>,
    focus: Focus,
    drafts: HashMap<Uuid, Field>,
    /// Where downloaded files go.
    folder: Field,
    list: ListState,
    scroll_back: usize,
    shown: Option<Shown>,
    /// Whether the oldest loaded message is on screen.
    at_top: bool,
    /// The page of older messages that was requested last.
    requested: Option<(Uuid, i64)>,
    /// Whether the end of the loaded messages is on screen.
    at_bottom: bool,
    /// The page of newer messages that was requested last, with its window.
    requested_newer: Option<(u64, i64)>,
    search: search_view::Search,
    /// The last opened search result that the view has moved to.
    placed: u64,
    highlighted_until: Option<Instant>,
}

/// The end of the history as it was last drawn.
struct Shown {
    channel: Uuid,
    /// The part of the history, which differs for a search result among old messages.
    window: u64,
    /// The newest received message.
    sequence: i64,
    /// Rows below that message.
    below: usize,
    /// Messages that arrive below must not move the view, even at the end.
    hold: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Focus {
    #[default]
    Channels,
    Compose,
}

impl App {
    fn update(&mut self, snapshot: &Snapshot, actions: &mpsc::UnboundedSender<Action>) {
        if !self
            .cursor
            .is_some_and(|id| channel_entries(snapshot).any(|entry| entry.id == id))
        {
            self.cursor = channel_entries(snapshot).next().map(|entry| entry.id);
        }
        for message in snapshot.outbox.iter() {
            // The server rejected this text, so the user can correct it in the composer.
            if let Delivery::Failed(error) = message.delivery
                && !error.is_temporary()
            {
                let field = self.drafts.entry(message.channel).or_default();
                if field.text.is_empty() {
                    *field = Field::with_text(message.body.clone());
                    let _ = actions.send(Action::Discard(message.request));
                }
            }
        }
    }

    /// Requests more messages when the user reaches either end of the loaded ones.
    fn load_pages(&mut self, snapshot: &Snapshot, actions: &mpsc::UnboundedSender<Action>) {
        let history = &snapshot.history;
        if let Some(channel) = history.channel
            && self.at_top
            && history.loaded
            && history.before > 0
            && self.requested != Some((channel, history.before))
        {
            self.requested = Some((channel, history.before));
            let _ = actions.send(Action::Older(channel));
        }
        if let Some(channel) = history.channel
            && self.at_bottom
            && history.loaded
            && history.after > 0
            && self.requested_newer != Some((history.window, history.after))
        {
            self.requested_newer = Some((history.window, history.after));
            let _ = actions.send(Action::Newer(channel));
        }
    }

    fn open_result(&mut self, channel: Uuid, sequence: i64, work: &mut Workspace) {
        work.open_message(channel, sequence);
        self.cursor = Some(channel);
        self.focus = Focus::Compose;
        // Opening the same place again repeats requests that failed.
        self.requested = None;
        self.requested_newer = None;
    }

    /// Returns whether an opened search result keeps the newest messages out of sight.
    fn is_away(&self, snapshot: &Snapshot) -> bool {
        let history = &snapshot.history;
        history.target.is_some() && (!history.loaded || history.after > 0 || self.scroll_back > 0)
    }

    fn return_to_newest(&mut self, work: &Workspace) {
        let _ = work.actions.send(Action::Newest);
        self.show_end();
    }

    /// Moves the view to the end, where it follows new messages.
    fn show_end(&mut self) {
        self.scroll_back = 0;
        self.highlighted_until = None;
        self.shown = None;
    }

    fn paste(&mut self, text: &str, snapshot: &Snapshot, work: &Workspace) {
        if self.focus == Focus::Compose
            && !matches!(snapshot.link, Link::Removed(_))
            && let Some(channel) = composer_channel(snapshot, work.selected)
        {
            let field = self.drafts.entry(channel).or_default();
            field.paste_lines(text, COMPOSE_LIMIT);
        }
    }

    fn key(
        &mut self,
        key: KeyEvent,
        action: Option<Shortcut>,
        snapshot: &Snapshot,
        work: &mut Workspace,
    ) {
        if matches!(snapshot.link, Link::Removed(_)) {
            return;
        }
        match action {
            Some(Shortcut::Focus) => {
                self.focus = if self.focus == Focus::Channels {
                    Focus::Compose
                } else {
                    Focus::Channels
                };
            }
            Some(Shortcut::Older) => {
                if let Some(channel) = work.selected {
                    let _ = work.actions.send(Action::Older(channel));
                }
            }
            Some(Shortcut::Refresh) => {
                self.requested = None;
                self.requested_newer = None;
                let _ = work.actions.send(Action::Refresh);
                work.wake.notify_one();
            }
            Some(Shortcut::ScrollUp) => {
                self.scroll_back = self.scroll_back.saturating_add(8);
                // Scrolling again repeats a request that failed.
                self.requested = None;
            }
            Some(Shortcut::ScrollDown) => {
                self.scroll_back = self.scroll_back.saturating_sub(8);
                self.highlighted_until = None;
                self.requested_newer = None;
            }
            Some(Shortcut::Open) if self.focus == Focus::Channels => self.open(snapshot, work),
            Some(Shortcut::Open) => self.send(snapshot, work),
            None => self.edit_key(key, snapshot, work),
            _ => {}
        }
    }

    fn edit_key(&mut self, key: KeyEvent, snapshot: &Snapshot, work: &Workspace) {
        match key.code {
            KeyCode::Esc if self.is_away(snapshot) => self.return_to_newest(work),
            KeyCode::Esc => self.focus = Focus::Channels,
            KeyCode::Up | KeyCode::Down if self.focus == Focus::Channels => {
                let choices: Vec<_> = channel_entries(snapshot).map(|entry| entry.id).collect();
                if let Some(index) = self
                    .cursor
                    .and_then(|current| choices.iter().position(|&id| id == current))
                {
                    let next = if key.code == KeyCode::Up {
                        index.saturating_sub(1)
                    } else {
                        index + 1
                    };
                    self.cursor = choices.get(next).copied().or(self.cursor);
                }
            }
            _ if self.focus == Focus::Compose => self.write(key, snapshot, work),
            _ => {}
        }
    }

    fn open(&mut self, snapshot: &Snapshot, work: &mut Workspace) {
        let Some(channel) = channel_entries(snapshot).find(|entry| Some(entry.id) == self.cursor)
        else {
            return;
        };
        match channel.kind {
            Kind::Text => {
                if work.selected != Some(channel.id) {
                    work.select(Some(channel.id));
                    self.show_end();
                } else if self.is_away(snapshot) {
                    self.return_to_newest(work);
                }
                self.focus = Focus::Compose;
            }
            Kind::Voice if !channel.archived => {
                let _ = work.actions.send(Action::Join(channel.id));
            }
            _ => {}
        }
    }

    /// Queues the written message, and first repeats one that could not be delivered.
    fn send(&mut self, snapshot: &Snapshot, work: &Workspace) {
        let Some(channel) = composer_channel(snapshot, work.selected) else {
            return;
        };
        if let Some((_, error)) = snapshot.failed(channel)
            && error.is_temporary()
        {
            let _ = work.actions.send(Action::Retry(channel));
            self.show_end();
        }
        let field = self.drafts.entry(channel).or_default();
        let body = field.text.trim();
        if !body.is_empty() {
            let _ = work.actions.send(Action::Send {
                channel,
                body: body.to_owned(),
            });
            *field = Field::default();
            self.show_end();
        }
    }

    fn write(&mut self, key: KeyEvent, snapshot: &Snapshot, work: &Workspace) {
        let Some(channel) = composer_channel(snapshot, work.selected) else {
            return;
        };
        let field = self.drafts.entry(channel).or_default();
        let clear = key.code == KeyCode::Char('u') && key.modifiers == KeyModifiers::CONTROL;
        if clear
            && field.text.is_empty()
            && let Some((message, _)) = snapshot.failed(channel)
        {
            let _ = work.actions.send(Action::Discard(message.request));
            return;
        }
        match (key.code, key.modifiers) {
            (KeyCode::Up, KeyModifiers::NONE) => field.move_line(Direction::Up),
            (KeyCode::Down, KeyModifiers::NONE) => field.move_line(Direction::Down),
            // Terminals report Shift+Enter as Enter, so a new line needs another key.
            (KeyCode::Enter, KeyModifiers::ALT) | (KeyCode::Char('j'), KeyModifiers::CONTROL) => {
                field.paste_lines("\n", COMPOSE_LIMIT);
            }
            _ => {
                field.edit(key, COMPOSE_LIMIT);
            }
        }
    }

    fn draw(
        &mut self,
        frame: &mut Frame,
        snapshot: &Snapshot,
        voice: &voice::Status,
        lang: Language,
        shortcuts: &Shortcuts,
        selected: Option<Uuid>,
    ) {
        let wide = frame.area().width >= WIDE_TERMINAL;
        let lines = shortcut_view::footer(
            shortcuts,
            lang,
            frame.area(),
            snapshot.membership.participant.staff(),
            !matches!(voice.state, voice::State::Idle | voice::State::Failed(_)),
        );
        let notice = snapshot
            .notice
            .map(|notice| lang.error(notice))
            .or_else(|| {
                shortcuts
                    .startup_notice
                    .map(|notice| lang.shortcut_notice(notice))
            })
            .or_else(|| (self.storage == Storage::Temporary).then(|| lang.storage(self.storage)));
        let [heading, content, feedback, footer] = Layout::vertical([
            Constraint::Length(if wide { 2 } else { 3 }),
            Constraint::Min(1),
            Constraint::Length(u16::from(notice.is_some())),
            Constraint::Length(lines.len() as u16 + 1),
        ])
        .areas(frame.area());
        let open = shortcuts.key(Shortcut::Open);
        let brand = Line::from(vec![
            Span::styled(" Yapper  ", Style::default().fg(ACCENT).bold()),
            Span::raw(safe_text(&self.name)),
        ]);
        let nickname = safe_text(&snapshot.membership.participant.nickname);
        let room = voice
            .channel()
            .and_then(|id| channel_entries(snapshot).find(|entry| entry.id == id));
        let voice_label = match room {
            Some(room) if !matches!(voice.state, voice::State::Idle | voice::State::Failed(_)) => {
                format!("{} · {}", lang.voice(voice.state), safe_text(&room.name))
            }
            _ => lang.voice(voice.state).to_owned(),
        };
        let link = lang.link(snapshot.link);
        let link_color = match snapshot.link {
            Link::Online => Color::Green,
            Link::Connecting | Link::Offline => Color::Yellow,
            Link::Removed(_) => Color::Red,
        };
        let voice_color = match voice.state {
            voice::State::MicrophoneOn => Color::Green,
            voice::State::Muted | voice::State::Listening | voice::State::Failed(_) => Color::Red,
            voice::State::Joining | voice::State::Reconnecting | voice::State::Leaving => {
                Color::Yellow
            }
            voice::State::Idle => Color::Gray,
        };
        let mut presence = vec![
            Span::raw(format!(" {nickname}  ")),
            Span::styled("● ", Style::default().fg(link_color)),
            Span::raw(link),
        ];
        let call = vec![
            Span::styled("● ", Style::default().fg(voice_color)),
            Span::raw(voice_label),
        ];
        let heading_lines = if wide {
            presence.push(Span::raw("  |  "));
            presence.extend(call);
            vec![brand, Line::from(presence)]
        } else {
            vec![
                brand,
                Line::from(presence),
                Line::from([vec![Span::raw(" ")], call].concat()),
            ]
        };
        frame.render_widget(Paragraph::new(heading_lines), heading);
        if wide {
            let [navigation, chat] =
                Layout::horizontal([Constraint::Length(26), Constraint::Min(1)]).areas(content);
            self.draw_channels(frame, navigation, snapshot, lang);
            self.draw_chat(frame, chat, snapshot, lang, open, selected);
        } else if self.focus == Focus::Channels {
            self.draw_channels(frame, content, snapshot, lang);
        } else {
            self.draw_chat(frame, content, snapshot, lang, open, selected);
        }

        if let Some(notice) = notice {
            frame.render_widget(
                Paragraph::new(notice).style(Style::default().fg(Color::Yellow)),
                feedback,
            );
        }
        shortcut_view::draw_footer(frame, footer, lines);
    }

    fn draw_channels(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        snapshot: &Snapshot,
        lang: Language,
    ) {
        let active = self.focus == Focus::Channels;
        let title = lang.label(Label::Channels);
        let items = channel_entries(snapshot).map(|entry| {
            let prefix = match entry.kind {
                Kind::Voice => "~",
                _ => "#",
            };
            let archive = if entry.archived {
                lang.label(Label::Archive)
            } else {
                ""
            };
            let name = format!("{prefix} {}{archive}", safe_text(&entry.name));
            ListItem::new(if snapshot.unread.contains(&entry.id) {
                Line::from(format!("●{name}")).fg(ACCENT).bold()
            } else {
                Line::from(format!(" {name}"))
            })
        });
        let index = channel_entries(snapshot).position(|entry| Some(entry.id) == self.cursor);
        self.list.select(index);
        let list = List::new(items)
            .block(
                Block::new()
                    .borders(Borders::RIGHT)
                    .title(title)
                    .title_style(focus_style(active)),
            )
            .highlight_symbol("› ")
            .highlight_style(focus_style(active).add_modifier(Modifier::BOLD));
        frame.render_stateful_widget(list, area, &mut self.list);
    }

    fn draw_chat(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        snapshot: &Snapshot,
        lang: Language,
        open: Binding,
        selected: Option<Uuid>,
    ) {
        self.at_top = false;
        self.at_bottom = false;
        let empty = Field::default();
        let draft = selected
            .and_then(|id| self.drafts.get(&id))
            .unwrap_or(&empty)
            .wrapped(area.width);
        let rows = u16::try_from(draft.rows.len())
            .unwrap_or(u16::MAX)
            .min(COMPOSE_ROWS)
            .min(area.height / 3)
            .max(1);
        let [title, history, compose] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(rows + 1),
        ])
        .areas(area);
        let history_data = &snapshot.history;
        if selected.is_some()
            && selected != history_data.channel
            && !matches!(snapshot.link, Link::Removed(_))
        {
            frame.render_widget(Paragraph::new(lang.label(Label::LoadingHistory)), title);
            return;
        }
        let channel = channel_entries(snapshot)
            .find(|entry| Some(entry.id) == selected && selected == history_data.channel);
        let Some(channel) = channel else {
            frame.render_widget(Paragraph::new(lang.label(Label::SelectChannel)), title);
            return;
        };
        let mut lines = Vec::new();
        let anchor = self
            .shown
            .as_ref()
            .filter(|shown| shown.channel == channel.id && shown.window == history_data.window)
            .map(|shown| shown.sequence);
        // Where the lines below the last drawn message start.
        let mut newer = 0;
        let mut day = None;
        let target = history_data.target.filter(|_| history_data.loaded);
        // The lines of the opened search result.
        let mut result = None;
        let missing = target.filter(|target| !history_data.has(target.sequence));
        let me = &snapshot.membership.participant;
        for (index, entry) in history_data.messages.iter().enumerate() {
            if missing.is_some_and(|target| result.is_none() && target.sequence < entry.sequence) {
                result = Some(lines.len()..lines.len() + 1);
                lines.push(missing_line(lang));
            }
            let time = entry.created_at.map(|time| time.with_timezone(&Local));
            // Keep the name visible when the start of a group scrolls out of view.
            let grouped = index.checked_sub(1).is_some_and(|i| {
                let older = &history_data.messages[i];
                older.author_id == entry.author_id
                    && time.is_some_and(|sent| day == Some(sent.date_naive()))
                    && older
                        .created_at
                        .zip(entry.created_at)
                        .is_some_and(|(a, b)| b >= a && b - a <= chrono::Duration::seconds(300))
            });
            let style = if grouped {
                Style::default()
            } else {
                Style::default().bold()
            };
            let mut heading = vec![Span::styled(safe_text(&entry.nickname), style)];
            if let Some(time) = time {
                let date = time.date_naive();
                if day.replace(date) != Some(date) {
                    lines.push(Line::raw(day_heading(date, lang)).dim());
                }
                heading.push(Span::raw(format!("  {}", time.format("%H:%M"))).dim());
            }
            let start = lines.len();
            lines.extend(message_lines(heading, &entry.body));
            lines.extend(entry.attachments.iter().map(|file| file_line(file, lang)));
            if let Some(poll) = &entry.poll {
                lines.extend(polls_view::poll_lines(poll, me.id, lang));
            }
            lines.extend(reaction_line(&entry.reactions, me.id));
            if target.is_some_and(|target| target.sequence == entry.sequence) {
                result = Some(start..lines.len());
            }
            if anchor.is_some_and(|sequence| entry.sequence <= sequence) {
                newer = lines.len();
            }
        }
        let received = lines.len();
        if missing.is_some() && result.is_none() {
            result = Some(received..received + 1);
            lines.push(missing_line(lang));
        }
        // A failed message holds back the later ones, so none of them is on its way.
        let held = snapshot.failed(channel.id).is_some();
        let unsent = snapshot
            .outbox
            .iter()
            .filter(|entry| entry.channel == channel.id)
            // Unsent messages follow the newest one, which an old result does not show.
            .filter(|_| {
                history_data.after == 0 && (history_data.loaded || !history_data.is_window())
            });
        for entry in unsent {
            let state = match entry.delivery {
                Delivery::Waiting | Delivery::Sending if !held => {
                    Span::raw(lang.label(Label::Sending)).dim()
                }
                _ => Span::raw(lang.label(Label::NotSent)).yellow(),
            };
            let heading = vec![
                Span::styled(safe_text(&me.nickname), Style::default().bold()),
                Span::raw("  "),
                state,
            ];
            lines.extend(message_lines(heading, &entry.body).map(Stylize::dim));
        }
        if lines.is_empty() {
            let empty = if history_data.loaded {
                lang.label(Label::EmptyHistory)
            } else {
                lang.label(Label::LoadingHistory)
            };
            lines.push(Line::raw(empty));
        }
        if let Some(shown) = self
            .shown
            .as_ref()
            .filter(|shown| shown.channel == channel.id && shown.window == history_data.window)
            && (self.scroll_back > 0 || shown.hold)
            && newer > 0
        {
            // The text that the user reads stays in place when messages arrive below it.
            let minimum = usize::from(self.scroll_back > 0);
            self.scroll_back = (self.scroll_back + rows_of(&lines[newer..], history.width))
                .saturating_sub(shown.below)
                .max(minimum);
        }
        if let (Some(target), Some(result)) = (target, &result)
            && target.opening != self.placed
        {
            self.placed = target.opening;
            self.highlighted_until = Some(Instant::now() + HIGHLIGHT);
            self.scroll_back = scroll_to(&lines, result.start, history);
        }
        if let Some(result) = result.filter(|_| self.highlighted_until.is_some()) {
            for line in &mut lines[result] {
                *line = std::mem::take(line).reversed();
            }
        }
        self.shown = history_data.messages.last().map(|newest| Shown {
            channel: channel.id,
            window: history_data.window,
            sequence: newest.sequence,
            below: rows_of(&lines[received..], history.width),
            hold: history_data.after > 0 || self.highlighted_until.is_some(),
        });
        let (first, offset) = history_window(&lines, history, &mut self.scroll_back);
        self.at_top = (first, offset) == (0, 0);
        self.at_bottom = self.scroll_back == 0;
        let mut title = title;
        if self.is_away(snapshot) {
            let mut back = vec![
                Span::raw("[Esc]").style(Style::default().fg(ACCENT).bold()),
                Span::raw(format!(" {}", lang.label(Label::BackToNewest))),
            ];
            if snapshot.unread.contains(&channel.id) {
                back.insert(0, Span::raw("● ").style(Style::default().fg(ACCENT).bold()));
            }
            let back = Line::from(back);
            let width = u16::try_from(back.width()).unwrap_or(u16::MAX);
            let [name, action] =
                Layout::horizontal([Constraint::Min(0), Constraint::Length(width)])
                    .spacing(1)
                    .areas(title);
            title = name;
            frame.render_widget(Paragraph::new(back), action);
        }
        frame.render_widget(
            Paragraph::new(format!("# {}", safe_text(&channel.name)))
                .style(Style::default().bold()),
            title,
        );
        frame.render_widget(
            Paragraph::new(lines.split_off(first))
                .wrap(Wrap { trim: false })
                .scroll((offset, 0)),
            history,
        );

        let label = if channel.archived {
            Line::raw(lang.label(Label::ReadOnly))
        } else if held {
            Line::raw(format!(
                "{open}  {}    Ctrl+U  {}",
                lang.label(Label::RetryAction),
                lang.label(Label::ClearDraft)
            ))
        } else {
            Line::from(vec![
                Span::raw(lang.label(Label::Message)),
                Span::raw(format!("    Alt+Enter  {}", lang.label(Label::NewLine))).dim(),
            ])
        };
        let [label_area, input_area] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(compose);
        let focused = self.focus == Focus::Compose && !channel.archived;
        frame.render_widget(
            Paragraph::new(label).style(focus_style(focused)),
            label_area,
        );
        if !channel.archived {
            let height = usize::from(input_area.height);
            let first = (draft.row + 1).saturating_sub(height);
            let text: Vec<_> = draft
                .rows
                .into_iter()
                .skip(first)
                .take(height)
                .map(Line::raw)
                .collect();
            frame.render_widget(Paragraph::new(text), input_area);
            if focused && height > 0 && input_area.width > 0 {
                let row = u16::try_from(draft.row - first).unwrap_or_default();
                frame.set_cursor_position((input_area.x + draft.column, input_area.y + row));
            }
        }
    }
}

/// Puts the first line of a message next to its heading and the others below.
fn message_lines(
    mut heading: Vec<Span<'static>>,
    body: &str,
) -> impl Iterator<Item = Line<'static>> {
    let body = safe_message(body);
    let links = yapper_message_text::links(&body);
    heading.push(Span::raw("  "));
    let mut lines = Vec::new();
    let mut start = 0;
    for line in body.split('\n') {
        let end = start + line.len();
        let mut spans = std::mem::take(&mut heading);
        let mut from = start;
        // A link has no white space, so it always fits in one line.
        for link in links
            .iter()
            .filter(|link| start <= link.start && link.end <= end)
        {
            spans.push(Span::raw(body[from..link.start].to_owned()));
            spans.push(
                Span::raw(body[link.clone()].to_owned())
                    .fg(ACCENT)
                    .underlined(),
            );
            from = link.end;
        }
        spans.push(Span::raw(body[from..end].to_owned()));
        lines.push(Line::from(spans));
        start = end + 1;
    }
    lines.into_iter()
}

/// Stands where a found message was before someone deleted it.
fn missing_line(lang: Language) -> Line<'static> {
    Line::raw(lang.label(Label::MessageMissing)).yellow()
}

fn file_line(file: &Attachment, lang: Language) -> Line<'static> {
    Line::from(vec![
        Span::raw("↳ ").fg(ACCENT),
        Span::raw(safe_text(&file.name)),
        Span::raw(format!("  {}", lang.file_size(file.size))).dim(),
    ])
}

/// Names the first few people and counts the others.
pub(crate) fn names(people: &[Person]) -> String {
    let names: Vec<_> = people
        .iter()
        .take(NAMED_PEOPLE)
        .map(|person| safe_text(&person.nickname))
        .collect();
    let mut text = names.join(", ");
    if people.len() > NAMED_PEOPLE {
        text.push_str(&format!(" +{}", people.len() - NAMED_PEOPLE));
    }
    text
}

/// Shows each emoji with the people who chose it, and the user's own ones in the accent color.
fn reaction_line(reactions: &[Reaction], me: Uuid) -> Option<Line<'static>> {
    let mut spans = Vec::new();
    for reaction in reactions {
        let people = &reaction.participants;
        let text = format!("{} {}", safe_text(&reaction.emoji), names(people));
        if !spans.is_empty() {
            spans.push(Span::raw("   "));
        }
        spans.push(if people.iter().any(|person| person.id == me) {
            Span::raw(text).fg(ACCENT)
        } else {
            Span::raw(text).dim()
        });
    }
    (!spans.is_empty()).then(|| Line::from(spans))
}

fn day_heading(date: NaiveDate, lang: Language) -> String {
    // Chrono keeps these values within the calendar, so they always fit.
    let small = |value: u32| u8::try_from(value).unwrap_or_default();
    Day {
        year: date.year(),
        month: small(date.month()),
        day: small(date.day()),
        weekday: small(date.weekday().num_days_from_monday()),
    }
    .heading(lang.into())
}

pub(crate) fn rows_of(lines: &[Line<'_>], width: u16) -> usize {
    lines
        .iter()
        .map(|line| {
            Paragraph::new(line.clone())
                .wrap(Wrap { trim: false })
                .line_count(width)
        })
        .sum()
}

fn composer_channel(snapshot: &Snapshot, selected: Option<Uuid>) -> Option<Uuid> {
    let id = selected.filter(|&id| snapshot.history.channel == Some(id))?;
    channel_entries(snapshot)
        .any(|channel| channel.id == id && matches!(channel.kind, Kind::Text) && !channel.archived)
        .then_some(id)
}

/// Returns how many rows to hide at the end, so that this line is in the upper part of the view.
fn scroll_to(lines: &[Line<'_>], line: usize, area: Rect) -> usize {
    let height = usize::from(area.height);
    let above = rows_of(&lines[..line], area.width);
    let below = rows_of(&lines[line..], area.width);
    (below + above.min(height / 3)).saturating_sub(height)
}

fn history_window(lines: &[Line<'_>], area: Rect, scroll_back: &mut usize) -> (usize, u16) {
    let height = usize::from(area.height);
    let target = scroll_back.saturating_add(height);
    let mut rows = 0;
    for (index, line) in lines.iter().enumerate().rev() {
        rows += rows_of(std::slice::from_ref(line), area.width);
        if rows >= target {
            // Only the offset inside the first logical line goes to Ratatui.
            // Server message limits keep it within the widget's u16 range.
            return (index, u16::try_from(rows - target).unwrap_or_default());
        }
    }
    *scroll_back = rows.saturating_sub(height);
    (0, 0)
}

fn channel_entries(snapshot: &Snapshot) -> impl Iterator<Item = &Channel> {
    snapshot
        .membership
        .channels
        .iter()
        .filter(|entry| matches!(entry.kind, Kind::Text | Kind::Voice))
}

fn focus_style(active: bool) -> Style {
    if active {
        Style::default().fg(ACCENT)
    } else {
        Style::default()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ratatui::{Terminal, backend::TestBackend, layout::Rect, text::Line};
    use uuid::Uuid;

    use tokio::sync::mpsc;

    use super::{
        ACCENT, App, composer_channel, file_line, history_window, message_lines, reaction_line,
    };
    use crate::{
        api::{
            Attachment, Channel, Error, Kind, Membership, Message, Participant, Person, Reaction,
        },
        copy::Language,
        events::Link,
        shortcuts::Binding,
        workspace::{Action, Delivery, History, Outgoing, Snapshot, Target},
    };

    #[test]
    fn a_rejected_message_returns_to_an_empty_composer() {
        let channel = Uuid::new_v4();
        let request = Uuid::new_v4();
        let rejected = Outgoing {
            channel,
            request,
            body: "too long".into(),
            delivery: Delivery::Failed(Error::MessageText),
        };
        let mut snapshot = Snapshot {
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
                channels: Vec::new(),
            }),
            history: Arc::new(History::default()),
            outbox: Arc::new(vec![rejected]),
            unread: Arc::default(),
            link: Link::Online,
            notice: None,
        };
        let (actions, mut sent) = mpsc::unbounded_channel();
        let mut app = App::default();
        app.drafts.entry(channel).or_default().text = "next".into();
        app.update(&snapshot, &actions);
        assert_eq!(app.drafts[&channel].text, "next");
        assert!(sent.try_recv().is_err());

        app.drafts.clear();
        app.update(&snapshot, &actions);
        assert_eq!(app.drafts[&channel].text, "too long");
        assert!(matches!(sent.try_recv(), Ok(Action::Discard(id)) if id == request));

        // A temporary failure stays in the queue, where the user can repeat it.
        Arc::make_mut(&mut snapshot.outbox)[0].delivery = Delivery::Failed(Error::Network);
        app.drafts.clear();
        app.update(&snapshot, &actions);
        assert!(app.drafts.is_empty());
        assert!(sent.try_recv().is_err());
    }

    #[test]
    fn composer_uses_only_the_writable_channel_on_screen() {
        let shown = Uuid::new_v4();
        let other = Uuid::new_v4();
        let archived = Uuid::new_v4();
        let mut history = History::default();
        history.channel = Some(shown);
        let mut snapshot = Snapshot {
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
                channels: vec![
                    Channel {
                        id: shown,
                        name: "first".into(),
                        kind: Kind::Text,
                        archived: false,
                        category_id: String::new(),
                    },
                    Channel {
                        id: other,
                        name: "other".into(),
                        kind: Kind::Text,
                        archived: false,
                        category_id: String::new(),
                    },
                    Channel {
                        id: archived,
                        name: "archive".into(),
                        kind: Kind::Text,
                        archived: true,
                        category_id: String::new(),
                    },
                ],
            }),
            history: Arc::new(history),
            link: Link::Online,
            notice: None,
            outbox: Arc::new(Vec::new()),
            unread: Arc::default(),
        };
        assert_eq!(composer_channel(&snapshot, Some(shown)), Some(shown));
        assert_eq!(composer_channel(&snapshot, Some(other)), None);
        Arc::make_mut(&mut snapshot.history).channel = Some(other);
        assert_eq!(composer_channel(&snapshot, Some(other)), Some(other));
        Arc::make_mut(&mut snapshot.history).channel = Some(archived);
        assert_eq!(composer_channel(&snapshot, Some(archived)), None);
    }

    #[test]
    fn links_stand_out_on_their_own_line() {
        let lines: Vec<_> =
            message_lines(vec!["Ada".into()], "see\nhttps://a.example, ok").collect();
        assert_eq!(lines[0].to_string(), "Ada  see");
        assert_eq!(lines[1].to_string(), "https://a.example, ok");
        let link = lines[1]
            .spans
            .iter()
            .find(|span| span.style.fg == Some(ACCENT))
            .unwrap();
        assert_eq!(link.content, "https://a.example");
    }

    #[test]
    fn files_show_a_safe_name_and_their_size() {
        let file = Attachment {
            id: Uuid::nil(),
            name: "raport\u{1b}[2J\u{202e}.pdf".into(),
            size: 1_572_864,
        };
        assert_eq!(
            file_line(&file, Language::Polish).to_string(),
            "↳ raport[2J.pdf  1,5 MB"
        );
    }

    #[test]
    fn reactions_name_a_few_people_and_mark_the_own_ones() {
        let me = Uuid::from_u128(1);
        let reaction = |emoji: &str, people: &[(u128, &str)]| Reaction {
            emoji: emoji.into(),
            participants: people
                .iter()
                .map(|&(id, nickname)| Person {
                    id: Uuid::from_u128(id),
                    nickname: nickname.into(),
                })
                .collect(),
        };
        let crowd = [
            (2, "Ada\u{1b}"),
            (3, "Jan"),
            (4, "Ola"),
            (5, "Ewa"),
            (1, "Me"),
        ];
        let line = reaction_line(&[reaction("❤️", &crowd), reaction("🎉", &[(3, "Jan")])], me)
            .expect("the message has reactions");
        assert_eq!(line.to_string(), "❤️ Ada, Jan, Ola +2   🎉 Jan");
        assert_eq!(line.spans[0].style.fg, Some(ACCENT));
        assert_eq!(line.spans[2].style.fg, None);
        assert_eq!(reaction_line(&[], me), None);
    }

    #[test]
    fn wrapped_history_can_reach_both_ends_past_the_widget_scroll_limit() {
        let mut lines = vec![Line::raw("ab"); 40_000];
        lines.push(Line::raw("xyz"));
        let area = Rect::new(0, 0, 1, 2);
        let mut scroll = 0;
        assert_eq!(history_window(&lines, area, &mut scroll), (40_000, 1));
        scroll = 2;
        assert_eq!(history_window(&lines, area, &mut scroll), (39_999, 1));
        scroll = usize::MAX;
        assert_eq!(history_window(&lines, area, &mut scroll), (0, 0));
        assert_eq!(scroll, 80_001);
    }

    fn found(messages: std::ops::RangeInclusive<i64>, after: i64, target: Target) -> Snapshot {
        let channel = Uuid::from_u128(1);
        let mut history = History::default();
        history.channel = Some(channel);
        history.window = 1;
        history.loaded = true;
        history.after = after;
        history.target = Some(target);
        history.messages = messages
            .filter(|&sequence| sequence != 13)
            .map(|sequence| Message {
                id: Uuid::from_u128(sequence as u128),
                sequence,
                revision: sequence,
                author_id: Uuid::nil(),
                nickname: "Ada".into(),
                body: format!("text {sequence}"),
                created_at: None,
                attachments: Vec::new(),
                reactions: Vec::new(),
                poll: None,
            })
            .collect();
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
                channels: vec![Channel {
                    id: channel,
                    name: "room".into(),
                    kind: Kind::Text,
                    archived: false,
                    category_id: String::new(),
                }],
            }),
            history: Arc::new(history),
            outbox: Arc::default(),
            unread: Arc::new([channel].into()),
            link: Link::Online,
            notice: None,
        }
    }

    fn draw(app: &mut App, snapshot: &Snapshot) -> String {
        let mut terminal = Terminal::new(TestBackend::new(60, 14)).unwrap();
        let open = Binding::Enter;
        terminal
            .draw(|frame| {
                let selected = snapshot.history.channel;
                app.draw_chat(
                    frame,
                    frame.area(),
                    snapshot,
                    Language::English,
                    open,
                    selected,
                );
            })
            .unwrap();
        terminal.backend().to_string()
    }

    #[test]
    fn an_opened_result_stays_in_view_while_newer_messages_load() {
        let target = Target {
            sequence: 14,
            opening: 1,
        };
        let mut app = App::default();
        let screen = draw(&mut app, &found(1..=30, 30, target));
        assert!(screen.contains("text 14"), "{screen}");
        assert!(screen.contains("● [Esc] Back to newest"), "{screen}");
        assert!(app.highlighted_until.is_some());
        assert!(!app.at_bottom && !app.at_top);

        // At the end of the window, the next page arrives below the text on screen.
        app.highlighted_until = None;
        app.scroll_back = 0;
        let screen = draw(&mut app, &found(1..=30, 30, target));
        assert!(app.at_bottom && screen.contains("text 30"), "{screen}");
        let screen = draw(&mut app, &found(1..=60, 0, target));
        assert!(screen.contains("text 30"), "{screen}");
        assert!(!screen.contains("text 31"), "{screen}");

        // The same message can be opened again.
        let again = Target {
            opening: 2,
            ..target
        };
        let screen = draw(&mut app, &found(1..=60, 0, again));
        assert!(screen.contains("text 14"), "{screen}");
    }

    #[test]
    fn a_missing_result_shows_a_notice_between_its_neighbors() {
        let target = Target {
            sequence: 13,
            opening: 1,
        };
        let screen = draw(&mut App::default(), &found(1..=30, 30, target));
        let at = |text: &str| {
            screen
                .find(text)
                .unwrap_or_else(|| panic!("{text}\n{screen}"))
        };
        let notice = at("This message is no longer available");
        assert!(at("text 12") < notice && notice < at("text 14"));
        // At the end, the notice does not move the view with every frame.
        let mut app = App::default();
        let end = found(1..=13, 13, target);
        let first = draw(&mut app, &end);
        assert!(first.contains("This message is no longer available"));
        assert_eq!(draw(&mut app, &end), draw(&mut app, &end));
        assert!(app.at_bottom);
    }
}
