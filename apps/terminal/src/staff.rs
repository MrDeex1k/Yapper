use std::{future::Future, io, pin::pin, sync::Arc, time::Duration};

use crossterm::event::{Event, KeyCode};
use ratatui::{
    DefaultTerminal, Frame,
    layout::{Constraint, Layout},
    style::{Color, Style},
    widgets::Paragraph,
};
use reqwest::Method;
use serde_json::{Value, json};
use tokio::{sync::watch, time::sleep};
use uuid::Uuid;

use crate::{
    Input, InputMode,
    api::{Channel, Error, Kind, Membership, Session},
    copy::Language,
    events::Link,
    field::{Field, safe_text},
    launcher::draw_value,
    read_event,
    voice::Status,
    workspace::{Action as WorkspaceAction, Snapshot, Workspace},
};

/// Quick answers do not need a progress text, which would only flash.
const PROGRESS_DELAY: Duration = Duration::from_millis(200);

#[derive(Clone)]
struct Choice {
    label: String,
    action: Action,
}

#[derive(Clone)]
enum Action {
    Channel(Uuid),
    Category(Uuid),
    Voice {
        channel: Uuid,
        identity: String,
    },
    Roles {
        search: String,
        filter: &'static str,
        after: String,
    },
    Search,
    Password,
    SignOutEverywhere,
    Change {
        path: String,
        method: Method,
        body: Value,
        input: Edit,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Edit {
    None,
    Name,
    Password,
    Confirm,
}

impl Edit {
    /// The longest text that this entry accepts, or `None` when it takes no text.
    fn limit(self) -> Option<usize> {
        match self {
            Self::Name => Some(64),
            // One more than the server allows, so a longer password is refused and not cut.
            Self::Password => Some(129),
            Self::None | Self::Confirm => None,
        }
    }
}

fn item(label: impl Into<String>, action: Action) -> Choice {
    Choice {
        label: label.into(),
        action,
    }
}

fn change(
    label: impl Into<String>,
    path: String,
    method: Method,
    body: Value,
    input: Edit,
) -> Choice {
    item(
        label,
        Action::Change {
            path,
            method,
            body,
            input,
        },
    )
}

/// How the administration screen ended.
pub(crate) enum Outcome {
    Closed,
    SignedOut,
    Quit,
}

/// A list of actions. The server's answers do not change, and the others follow the workspace.
enum Page {
    Root,
    Channel(Uuid),
    Category(Uuid),
    Answer(Vec<Choice>),
}

struct Screen<'work> {
    session: &'work Session,
    snapshot: watch::Receiver<Snapshot>,
    voice: watch::Receiver<Status>,
    lang: Language,
    /// The channel that was highlighted in the workspace.
    selected: Option<Uuid>,
    page: Page,
    cursor: usize,
    notice: Option<&'static str>,
}

impl Screen<'_> {
    fn open(&mut self, page: Page) {
        self.page = page;
        self.cursor = 0;
    }

    fn fail(&mut self, problem: Error) {
        self.notice = Some(self.lang.error(problem));
    }

    /// Returns whether the user may still administer the server.
    fn allowed(&self) -> bool {
        let snapshot = self.snapshot.borrow();
        snapshot.membership.participant.staff() && !matches!(snapshot.link, Link::Removed(_))
    }

    /// Lists the actions of the page, or of the main one when the item no longer exists.
    fn choices(&mut self) -> Vec<Choice> {
        let member = Arc::clone(&self.snapshot.borrow_and_update().membership);
        let choices = match &self.page {
            Page::Channel(id) => member
                .channels
                .iter()
                .find(|channel| channel.id == *id)
                .map(|channel| channel_actions(&member, channel, self.lang)),
            Page::Category(id) => member
                .categories
                .iter()
                .any(|category| category.id == *id)
                .then(|| category_actions(&member, *id, self.lang)),
            Page::Answer(choices) => Some(choices.clone()),
            Page::Root => None,
        };
        choices.unwrap_or_else(|| {
            if !matches!(self.page, Page::Root) {
                self.open(Page::Root);
            }
            let voice = self.voice.borrow_and_update();
            root(&member, &voice, self.selected, self.session, self.lang)
        })
    }
}

pub(crate) async fn manage(
    terminal: &mut DefaultTerminal,
    input: &mut Input,
    lang: Language,
    session: &Session,
    work: &Workspace,
    selected: Option<Uuid>,
) -> io::Result<Outcome> {
    let mut screen = Screen {
        session,
        snapshot: work.snapshot.clone(),
        voice: work.voice.clone(),
        lang,
        selected,
        page: Page::Root,
        cursor: 0,
        notice: None,
    };
    loop {
        let choice = match choose(terminal, input, &mut screen).await? {
            Pick::Quit => return Ok(Outcome::Quit),
            Pick::Close => return Ok(Outcome::Closed),
            Pick::Select(choice) => choice,
        };
        match choice.action {
            Action::Channel(id) => screen.open(Page::Channel(id)),
            Action::Category(id) => screen.open(Page::Category(id)),
            Action::Voice { channel, identity } => {
                let member = Arc::clone(&screen.snapshot.borrow().membership);
                let request = voice_actions(session, &member, channel, &identity, lang);
                match wait(terminal, input, lang, request).await? {
                    Wait::Quit => return Ok(Outcome::Quit),
                    Wait::Cancelled => {}
                    Wait::Done(Ok(rows)) => screen.open(Page::Answer(rows)),
                    Wait::Done(Err(problem)) => screen.fail(problem),
                }
            }
            Action::Search => {
                let label = lang.text(
                    "Search nickname or account ID",
                    "Szukaj po nicku lub identyfikatorze konta",
                );
                match read_field(terminal, input, label, Edit::Name).await? {
                    Entry::Text(search) => {
                        screen.open(Page::Answer(role_filters(search, lang)));
                    }
                    Entry::Cancel => {}
                    Entry::Quit => return Ok(Outcome::Quit),
                }
            }
            Action::Roles {
                search,
                filter,
                after,
            } => {
                let request = roles(session, &search, filter, &after, lang);
                match wait(terminal, input, lang, request).await? {
                    Wait::Quit => return Ok(Outcome::Quit),
                    Wait::Cancelled => {}
                    Wait::Done(Ok(rows)) => screen.open(Page::Answer(rows)),
                    Wait::Done(Err(problem)) => screen.fail(problem),
                }
            }
            Action::Password => {
                screen.notice = match read_passwords(terminal, input, lang).await? {
                    Passwords::Quit => return Ok(Outcome::Quit),
                    Passwords::Cancel => None,
                    Passwords::Rejected(problem) => Some(lang.error(problem)),
                    Passwords::Ready {
                        current,
                        replacement,
                    } => {
                        let request = session.change_password(&current, &replacement);
                        match wait(terminal, input, lang, request).await? {
                            Wait::Quit => return Ok(Outcome::Quit),
                            Wait::Cancelled => Some(unconfirmed(lang)),
                            Wait::Done(Err(problem)) => Some(lang.error(problem)),
                            Wait::Done(Ok(())) => Some(lang.text(
                                "Password changed. Your other sessions were ended.",
                                "Hasło zmienione. Pozostałe sesje zostały zakończone.",
                            )),
                        }
                    }
                };
            }
            Action::SignOutEverywhere => {
                let label = format!(
                    "{}\n{}",
                    choice.label,
                    lang.text(
                        "This ends every session of your account, including this one.",
                        "To zakończy wszystkie sesje Twojego konta, łącznie z tą.",
                    )
                );
                match read_field(terminal, input, &label, Edit::Confirm).await? {
                    Entry::Text(_) => {}
                    Entry::Cancel => continue,
                    Entry::Quit => return Ok(Outcome::Quit),
                }
                match wait(terminal, input, lang, session.sign_out_everywhere()).await? {
                    Wait::Quit => return Ok(Outcome::Quit),
                    Wait::Cancelled => screen.notice = Some(unconfirmed(lang)),
                    Wait::Done(Ok(())) => return Ok(Outcome::SignedOut),
                    Wait::Done(Err(problem)) => screen.fail(problem),
                }
            }
            Action::Change {
                path,
                method,
                mut body,
                input: edit,
            } => {
                if edit != Edit::None {
                    match read_field(terminal, input, &choice.label, edit).await? {
                        Entry::Text(text) => {
                            if !text.is_empty() {
                                body["name"] = json!(text.trim());
                            }
                        }
                        Entry::Cancel => continue,
                        Entry::Quit => return Ok(Outcome::Quit),
                    }
                }
                let request = session.staff_mutation(method, &path, body);
                match wait(terminal, input, lang, request).await? {
                    Wait::Quit => return Ok(Outcome::Quit),
                    Wait::Cancelled => screen.notice = Some(unconfirmed(lang)),
                    Wait::Done(Ok(())) => screen.notice = Some(lang.text("Saved.", "Zapisano.")),
                    Wait::Done(Err(problem)) => screen.fail(problem),
                }
                // Actions that the server listed for a person may no longer apply.
                if matches!(screen.page, Page::Answer(_)) {
                    screen.open(Page::Root);
                }
                let _ = work.actions.send(WorkspaceAction::Refresh);
            }
        }
    }
}

fn unconfirmed(lang: Language) -> &'static str {
    lang.text(
        "Stopped waiting. The server may still make this change.",
        "Przerwano oczekiwanie. Serwer mógł mimo to wprowadzić zmianę.",
    )
}

enum Passwords {
    Ready {
        current: String,
        replacement: String,
    },
    Rejected(Error),
    Cancel,
    Quit,
}

async fn read_passwords(
    terminal: &mut DefaultTerminal,
    input: &mut Input,
    lang: Language,
) -> io::Result<Passwords> {
    let labels = [
        format!(
            "{}\n{}",
            lang.text("Current password", "Obecne hasło"),
            lang.text(
                "This device stays signed in. Your other sessions end.",
                "To urządzenie pozostanie zalogowane. Pozostałe sesje zostaną zakończone.",
            )
        ),
        format!(
            "{}\n{}",
            lang.text("New password", "Nowe hasło"),
            lang.text("Use 12–128 characters.", "Użyj 12–128 znaków.")
        ),
        lang.text("Repeat new password", "Powtórz nowe hasło")
            .to_owned(),
    ];
    let mut entries = [const { String::new() }; 3];
    for (label, entry) in labels.iter().zip(&mut entries) {
        match read_field(terminal, input, label, Edit::Password).await? {
            Entry::Text(text) => *entry = text,
            Entry::Cancel => return Ok(Passwords::Cancel),
            Entry::Quit => return Ok(Passwords::Quit),
        }
    }
    let [current, replacement, repeated] = entries;
    Ok(match check_replacement(&replacement, &repeated) {
        Ok(()) => Passwords::Ready {
            current,
            replacement,
        },
        Err(problem) => Passwords::Rejected(problem),
    })
}

fn check_replacement(replacement: &str, repeated: &str) -> Result<(), Error> {
    if replacement != repeated {
        return Err(Error::PasswordMismatch);
    }
    if !(12..=128).contains(&replacement.chars().count()) {
        return Err(Error::NewPassword);
    }
    Ok(())
}

/// How waiting for a request ended.
enum Wait<T> {
    Done(T),
    Cancelled,
    Quit,
}

/// Waits for a request and shows that it is running, unless the user stops first.
async fn wait<T>(
    terminal: &mut DefaultTerminal,
    input: &mut Input,
    lang: Language,
    request: impl Future<Output = T>,
) -> io::Result<Wait<T>> {
    let mut request = pin!(request);
    let mut delay = pin!(sleep(PROGRESS_DELAY));
    let mut shown = false;
    loop {
        tokio::select! {
            result = &mut request => return Ok(Wait::Done(result)),
            event = read_event(input, InputMode::Normal) => match event? {
                None => return Ok(Wait::Quit),
                Some(Event::Key(key)) if key.code == KeyCode::Esc => return Ok(Wait::Cancelled),
                Some(_) => {}
            },
            () = &mut delay, if !shown => {
                shown = true;
                terminal.draw(|frame| {
                    let text = lang.text(
                        "Waiting for the server… Esc Cancel",
                        "Oczekiwanie na serwer… Esc Anuluj",
                    );
                    frame.render_widget(Paragraph::new(text), frame.area());
                })?;
            }
        }
    }
}

fn root(
    member: &Membership,
    voice: &Status,
    selected: Option<Uuid>,
    session: &Session,
    lang: Language,
) -> Vec<Choice> {
    let mut choices = Vec::new();
    for channel in member
        .channels
        .iter()
        .filter(|channel| Some(channel.id) == selected)
    {
        choices.push(item(
            format!(
                "{} · {}",
                lang.text("Channel actions", "Akcje kanału"),
                safe_text(&channel.name)
            ),
            Action::Channel(channel.id),
        ));
    }
    if let Some(channel) = voice.channel() {
        for peer in &voice.peers {
            choices.push(item(
                format!(
                    "{} · {}",
                    lang.text("Participant actions", "Akcje uczestnika"),
                    safe_text(&peer.name)
                ),
                Action::Voice {
                    channel,
                    identity: peer.identity.clone(),
                },
            ));
        }
    }
    for (label, kind) in [
        (lang.text("New text channel", "Nowy kanał tekstowy"), "text"),
        (
            lang.text("New voice channel", "Nowy kanał głosowy"),
            "voice",
        ),
    ] {
        choices.push(change(
            label,
            "/api/v1/channels".into(),
            Method::POST,
            json!({"kind":kind}),
            Edit::Name,
        ));
    }
    choices.push(change(
        lang.text("New category", "Nowa kategoria"),
        "/api/v1/categories".into(),
        Method::POST,
        json!({}),
        Edit::Name,
    ));
    if member.participant.role == "owner" {
        choices.push(item(
            lang.text("Members and roles", "Uczestnicy i role"),
            Action::Search,
        ));
    }
    for category in &member.categories {
        choices.push(item(
            format!(
                "{} · {}",
                lang.text("Category", "Kategoria"),
                safe_text(&category.name)
            ),
            Action::Category(category.id),
        ));
    }
    for channel in member
        .channels
        .iter()
        .filter(|channel| Some(channel.id) != selected)
    {
        let kind = if channel.archived {
            lang.text("Archived", "Archiwalny")
        } else if matches!(channel.kind, Kind::Voice) {
            lang.text("Voice channel", "Kanał głosowy")
        } else {
            lang.text("Text channel", "Kanał tekstowy")
        };
        choices.push(item(
            format!("{kind} · {}", safe_text(&channel.name)),
            Action::Channel(channel.id),
        ));
    }
    if session.is_account() {
        choices.push(item(
            lang.text("Change password", "Zmień hasło"),
            Action::Password,
        ));
        choices.push(item(
            lang.text("Sign out everywhere", "Wyloguj się wszędzie"),
            Action::SignOutEverywhere,
        ));
    }
    choices
}

fn category_actions(member: &Membership, id: Uuid, lang: Language) -> Vec<Choice> {
    let Some(index) = member.categories.iter().position(|item| item.id == id) else {
        return Vec::new();
    };
    let path = format!("/api/v1/categories/{id}");
    let name = safe_text(&member.categories[index].name);
    let mut options = vec![change(
        format!("{} · {name}", lang.text("Rename", "Zmień nazwę")),
        path.clone(),
        Method::POST,
        json!({}),
        Edit::Name,
    )];
    ordering(&mut options, &path, index, member.categories.len(), lang);
    options
}

fn channel_actions(member: &Membership, channel: &Channel, lang: Language) -> Vec<Choice> {
    let name = safe_text(&channel.name);
    let path = format!("/api/v1/channels/{}", channel.id);
    let mut options = vec![change(
        format!("{} · {name}", lang.text("Rename", "Zmień nazwę")),
        path.clone(),
        Method::PATCH,
        json!({}),
        Edit::Name,
    )];
    let siblings: Vec<_> = member
        .channels
        .iter()
        .filter(|item| item.kind == channel.kind && item.category_id == channel.category_id)
        .collect();
    if let Some(index) = siblings.iter().position(|item| item.id == channel.id) {
        ordering(&mut options, &path, index, siblings.len(), lang);
    }
    let categories = std::iter::once((
        String::new(),
        lang.text("Uncategorized", "Bez kategorii").to_owned(),
    ))
    .chain(
        member
            .categories
            .iter()
            .map(|category| (category.id.to_string(), safe_text(&category.name))),
    );
    for (id, name) in categories.filter(|(id, _)| id != &channel.category_id) {
        options.push(change(
            format!(
                "{} · {name}",
                lang.text("Move to category", "Przenieś do kategorii")
            ),
            path.clone(),
            Method::PATCH,
            json!({"categoryId":id}),
            Edit::None,
        ));
    }
    if !channel.archived {
        options.push(change(
            format!(
                "{} · {name}",
                lang.text("Archive channel", "Archiwizuj kanał")
            ),
            format!("{path}/archive"),
            Method::POST,
            json!({}),
            Edit::Confirm,
        ));
    }
    if member.participant.role == "owner" {
        options.push(change(
            format!(
                "{} · {name}",
                lang.text("Delete permanently", "Usuń trwale")
            ),
            format!("{path}/delete"),
            Method::POST,
            json!({}),
            Edit::Confirm,
        ));
    }
    options
}

fn ordering(options: &mut Vec<Choice>, path: &str, index: usize, count: usize, lang: Language) {
    if index > 0 {
        options.push(change(
            lang.text("Move up", "Przesuń w górę"),
            format!("{path}/move"),
            Method::POST,
            json!({"direction":-1}),
            Edit::None,
        ));
    }
    if index + 1 < count {
        options.push(change(
            lang.text("Move down", "Przesuń w dół"),
            format!("{path}/move"),
            Method::POST,
            json!({"direction":1}),
            Edit::None,
        ));
    }
}

async fn voice_actions(
    session: &Session,
    member: &Membership,
    channel: Uuid,
    identity: &str,
    lang: Language,
) -> Result<Vec<Choice>, Error> {
    let (id, _) = identity.split_once(':').ok_or(Error::Data)?;
    let mut page = session.staff_members(&[("target", id)]).await?;
    let Some(target) = page.members.pop() else {
        return Ok(Vec::new());
    };
    if target.banned
        || target.id == member.participant.id
        || target.role == "owner"
        || member.participant.role == "moderator" && target.role != "participant"
    {
        return Ok(Vec::new());
    }
    let (label, command) = if target.mic_muted {
        (
            lang.text(
                "Lift microphone mute across the server",
                "Cofnij wyciszenie mikrofonu na serwerze",
            ),
            "unmute",
        )
    } else {
        (
            lang.text(
                "Force microphone mute across the server",
                "Wymuś wyciszenie mikrofonu na serwerze",
            ),
            "mute",
        )
    };
    let id = target.id;
    let name = safe_text(&target.nickname);
    Ok(vec![
        change(
            format!("{label} · {name}"),
            format!("/api/v1/participants/{id}/moderate"),
            Method::POST,
            json!({"action":command}),
            Edit::None,
        ),
        change(
            format!(
                "{} · {name}",
                lang.text("Remove from voice channel", "Usuń z kanału głosowego")
            ),
            format!("/api/v1/participants/{id}/remove-from-voice"),
            Method::POST,
            json!({"mediaIdentity":identity,"channelId":channel}),
            Edit::Confirm,
        ),
    ])
}

fn role_filters(search: String, lang: Language) -> Vec<Choice> {
    [
        ("", lang.text("All roles", "Wszystkie role")),
        ("participant", lang.text("Participants", "Uczestnicy")),
        ("moderator", lang.text("Moderators", "Moderatorzy")),
    ]
    .into_iter()
    .map(|(filter, label)| {
        item(
            label,
            Action::Roles {
                search: search.clone(),
                filter,
                after: String::new(),
            },
        )
    })
    .collect()
}

async fn roles(
    session: &Session,
    search: &str,
    filter: &'static str,
    after: &str,
    lang: Language,
) -> Result<Vec<Choice>, Error> {
    let page = session
        .staff_members(&[
            ("view", "roles"),
            ("q", search),
            ("role", filter),
            ("after", after),
        ])
        .await?;
    let mut options = Vec::new();
    for member in page.members {
        let (label, action) = if member.role == "moderator" {
            (
                lang.text("Revoke moderator", "Odbierz rolę moderatora"),
                "revoke_moderator",
            )
        } else {
            (
                lang.text("Grant moderator", "Nadaj rolę moderatora"),
                "grant_moderator",
            )
        };
        options.push(change(
            format!("{label} · {} · {}", safe_text(&member.nickname), member.id),
            format!("/api/v1/participants/{}/moderate", member.id),
            Method::POST,
            json!({"action":action}),
            Edit::Confirm,
        ));
    }
    if !page.next.is_empty() {
        options.push(item(
            lang.text("More accounts", "Więcej kont"),
            Action::Roles {
                search: search.into(),
                filter,
                after: page.next,
            },
        ));
    }
    Ok(options)
}

enum Pick {
    Select(Choice),
    Close,
    Quit,
}

/// Lets the user pick an action while the list follows the changes on the server.
async fn choose(
    terminal: &mut DefaultTerminal,
    input: &mut Input,
    screen: &mut Screen<'_>,
) -> io::Result<Pick> {
    let mut choices = screen.choices();
    screen.cursor = screen.cursor.min(choices.len().saturating_sub(1));
    loop {
        if !screen.allowed() {
            return Ok(Pick::Close);
        }
        terminal.draw(|frame| draw(frame, screen, &choices))?;
        tokio::select! {
            event = read_event(input, InputMode::Normal) => match event? {
                None => return Ok(Pick::Quit),
                Some(Event::Key(key)) => match key.code {
                    KeyCode::Esc if matches!(screen.page, Page::Root) => return Ok(Pick::Close),
                    KeyCode::Esc => {
                        screen.open(Page::Root);
                        screen.notice = None;
                        choices = screen.choices();
                    }
                    KeyCode::Enter if !choices.is_empty() => {
                        screen.notice = None;
                        return Ok(Pick::Select(choices.swap_remove(screen.cursor)));
                    }
                    KeyCode::Up => screen.cursor = screen.cursor.saturating_sub(1),
                    KeyCode::Down => {
                        screen.cursor = (screen.cursor + 1).min(choices.len().saturating_sub(1));
                    }
                    _ => {}
                },
                _ => {}
            },
            Ok(()) = screen.snapshot.changed() => choices = follow(screen, &choices),
            Ok(()) = screen.voice.changed() => {
                screen.voice.borrow_and_update();
                choices = follow(screen, &choices);
            }
        }
    }
}

/// Lists the actions again and keeps the cursor on the same one.
fn follow(screen: &mut Screen<'_>, before: &[Choice]) -> Vec<Choice> {
    let choices = screen.choices();
    screen.cursor = kept_cursor(before, &choices, screen.cursor);
    choices
}

fn kept_cursor(before: &[Choice], after: &[Choice], cursor: usize) -> usize {
    let label = before.get(cursor).map(|choice| &choice.label);
    if after.get(cursor).map(|choice| &choice.label) == label {
        return cursor;
    }
    after
        .iter()
        .position(|choice| Some(&choice.label) == label)
        .unwrap_or_else(|| cursor.min(after.len().saturating_sub(1)))
}

fn draw(frame: &mut Frame, screen: &Screen<'_>, choices: &[Choice]) {
    let lang = screen.lang;
    let [header, main, footer] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    frame.render_widget(
        Paragraph::new(lang.text("Server administration", "Zarządzanie serwerem"))
            .style(Style::default().fg(Color::Cyan).bold()),
        header,
    );
    let first = screen
        .cursor
        .saturating_sub(usize::from(main.height.saturating_sub(1)));
    let mut lines: Vec<_> = choices
        .iter()
        .enumerate()
        .skip(first)
        .take(usize::from(main.height))
        .map(|(index, row)| {
            let mark = if index == screen.cursor { "›" } else { " " };
            format!("{mark} {}", row.label)
        })
        .collect();
    if choices.is_empty() {
        lines.push(
            lang.text("No available actions", "Brak dostępnych akcji")
                .into(),
        );
    }
    frame.render_widget(Paragraph::new(lines.join("\n")), main);
    let help = if matches!(screen.page, Page::Root) {
        lang.text(
            "↑ ↓ Select · Enter Open · Esc Close",
            "↑ ↓ Wybierz · Enter Otwórz · Esc Zamknij",
        )
    } else {
        lang.text(
            "↑ ↓ Select · Enter Open · Esc Back",
            "↑ ↓ Wybierz · Enter Otwórz · Esc Wstecz",
        )
    };
    frame.render_widget(Paragraph::new(screen.notice.unwrap_or(help)), footer);
}

enum Entry {
    Text(String),
    Cancel,
    Quit,
}

async fn read_field(
    terminal: &mut DefaultTerminal,
    input: &mut Input,
    label: &str,
    edit: Edit,
) -> io::Result<Entry> {
    let mut field = Field::default();
    loop {
        terminal.draw(|frame| {
            let [heading, value] = Layout::vertical([Constraint::Length(2), Constraint::Length(1)])
                .areas(frame.area());
            frame.render_widget(
                Paragraph::new(label).style(Style::default().fg(Color::Cyan).bold()),
                heading,
            );
            if edit.limit().is_some() {
                draw_value(frame, value, &field, true, edit == Edit::Password);
            } else {
                frame.render_widget(Paragraph::new("Enter / Esc"), value);
            }
        })?;
        match read_event(input, InputMode::Normal).await? {
            None => return Ok(Entry::Quit),
            Some(Event::Key(key)) => match (key.code, edit.limit()) {
                (KeyCode::Esc, _) => return Ok(Entry::Cancel),
                (KeyCode::Enter, _) => return Ok(Entry::Text(field.text)),
                (_, Some(limit)) => field.edit(key, limit),
                _ => {}
            },
            Some(Event::Paste(text)) => {
                if let Some(limit) = edit.limit() {
                    field.paste(&text, limit);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cursor_follows_its_action_when_the_list_changes() {
        let list = |labels: &[&str]| -> Vec<_> {
            labels
                .iter()
                .map(|label| item(*label, Action::Search))
                .collect()
        };
        let before = list(&["a", "b", "b", "c"]);
        assert_eq!(kept_cursor(&before, &list(&["b", "b", "c"]), 3), 2);
        assert_eq!(kept_cursor(&before, &before, 2), 2);
        assert_eq!(kept_cursor(&before, &list(&["a"]), 3), 0);
        assert_eq!(kept_cursor(&before, &[], 3), 0);
    }

    #[test]
    fn a_new_password_must_match_and_have_an_allowed_length() {
        let longest = "ż".repeat(128);
        for (replacement, repeated, expected) in [
            ("twelve chars", "twelve chars", Ok(())),
            (longest.as_str(), longest.as_str(), Ok(())),
            ("eleven char", "eleven char", Err(Error::NewPassword)),
            ("twelve chars", "twelve charz", Err(Error::PasswordMismatch)),
        ] {
            assert_eq!(check_replacement(replacement, repeated), expected);
        }
        let too_long = "a".repeat(129);
        assert_eq!(
            check_replacement(&too_long, &too_long),
            Err(Error::NewPassword)
        );
    }
}
