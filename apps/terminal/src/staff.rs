use std::{future::Future, io, pin::pin, time::Duration};

use crossterm::event::{Event, KeyCode};
use ratatui::{
    DefaultTerminal,
    layout::{Constraint, Layout},
    style::{Color, Style},
    widgets::Paragraph,
};
use reqwest::Method;
use serde_json::{Value, json};
use tokio::time::sleep;
use uuid::Uuid;

use crate::{
    Input, InputMode,
    api::{Channel, Error, Kind, Membership, Session},
    copy::Language,
    field::{Field, safe_text},
    launcher::draw_value,
    read_event,
    voice::Status,
};

/// Quick answers do not need a progress text, which would only flash.
const PROGRESS_DELAY: Duration = Duration::from_millis(200);

struct Choice {
    label: String,
    action: Action,
}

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
    Changed,
    SignedOut,
    Quit,
}

pub(crate) async fn manage(
    terminal: &mut DefaultTerminal,
    input: &mut Input,
    lang: Language,
    session: &Session,
    member: &Membership,
    voice: &tokio::sync::watch::Receiver<Status>,
    selected: Option<Uuid>,
) -> io::Result<Outcome> {
    let mut choices = root(member, &voice.borrow(), selected, session, lang);
    let mut notice = None;
    loop {
        let Some(event) = choose(terminal, input, lang, &choices, notice.take()).await? else {
            return Ok(Outcome::Quit);
        };
        let choice = match event {
            Pick::Close => return Ok(Outcome::Closed),
            Pick::Select(index) => choices.remove(index),
        };
        match choice.action {
            Action::Channel(id) => {
                let Some(channel) = member.channels.iter().find(|channel| channel.id == id) else {
                    continue;
                };
                choices = channel_actions(member, channel, lang);
            }
            Action::Category(id) => {
                choices = category_actions(member, id, lang);
            }
            Action::Voice { channel, identity } => {
                let request = voice_actions(session, member, channel, &identity, lang);
                let Some(result) = wait(terminal, input, lang, request).await? else {
                    return Ok(Outcome::Quit);
                };
                match result {
                    Ok(rows) => choices = rows,
                    Err(problem) => {
                        notice = Some(lang.error(problem));
                        choices = root(member, &voice.borrow(), selected, session, lang);
                    }
                }
            }
            Action::Search => {
                let label = lang.text(
                    "Search nickname or account ID",
                    "Szukaj po pseudonimie lub identyfikatorze konta",
                );
                match read_field(terminal, input, label, Edit::Name).await? {
                    Entry::Text(search) => {
                        choices = role_filters(search, lang);
                    }
                    Entry::Cancel => {
                        choices = root(member, &voice.borrow(), selected, session, lang)
                    }
                    Entry::Quit => return Ok(Outcome::Quit),
                }
            }
            Action::Roles {
                search,
                filter,
                after,
            } => {
                let request = roles(session, &search, filter, &after, lang);
                let Some(result) = wait(terminal, input, lang, request).await? else {
                    return Ok(Outcome::Quit);
                };
                match result {
                    Ok(rows) => choices = rows,
                    Err(problem) => {
                        notice = Some(lang.error(problem));
                        choices = root(member, &voice.borrow(), selected, session, lang);
                    }
                }
            }
            Action::Password => {
                notice = match read_passwords(terminal, input, lang).await? {
                    Passwords::Quit => return Ok(Outcome::Quit),
                    Passwords::Cancel => None,
                    Passwords::Rejected(problem) => Some(lang.error(problem)),
                    Passwords::Ready {
                        current,
                        replacement,
                    } => {
                        let request = session.change_password(&current, &replacement);
                        match wait(terminal, input, lang, request).await? {
                            None => return Ok(Outcome::Quit),
                            Some(Err(problem)) => Some(lang.error(problem)),
                            Some(Ok(())) => Some(lang.text(
                                "Password changed. Your other sessions were ended.",
                                "Hasło zmienione. Pozostałe sesje zostały zakończone.",
                            )),
                        }
                    }
                };
                choices = root(member, &voice.borrow(), selected, session, lang);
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
                    Entry::Cancel => {
                        choices = root(member, &voice.borrow(), selected, session, lang);
                        continue;
                    }
                    Entry::Quit => return Ok(Outcome::Quit),
                }
                let Some(result) =
                    wait(terminal, input, lang, session.sign_out_everywhere()).await?
                else {
                    return Ok(Outcome::Quit);
                };
                match result {
                    Ok(()) => return Ok(Outcome::SignedOut),
                    Err(problem) => {
                        notice = Some(lang.error(problem));
                        choices = root(member, &voice.borrow(), selected, session, lang);
                    }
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
                        Entry::Cancel => {
                            choices = root(member, &voice.borrow(), selected, session, lang);
                            continue;
                        }
                        Entry::Quit => return Ok(Outcome::Quit),
                    }
                }
                let body_identity = body["mediaIdentity"].as_str().map(str::to_owned);
                let request = session.staff_mutation(method, &path, body);
                let Some(result) = wait(terminal, input, lang, request).await? else {
                    return Ok(Outcome::Quit);
                };
                match result {
                    Ok(()) => return Ok(Outcome::Changed),
                    Err(problem) => {
                        notice = Some(lang.error(problem));
                        choices = root(member, &voice.borrow(), selected, session, lang);
                        if problem == Error::VoiceTargetGone
                            && let Some(identity) = body_identity
                        {
                            choices.retain(|choice| !matches!(&choice.action, Action::Voice { identity: peer, .. } if peer == &identity));
                        }
                    }
                }
            }
        }
    }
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

/// Waits for a request and shows that it is running, unless the user quits first.
async fn wait<T>(
    terminal: &mut DefaultTerminal,
    input: &mut Input,
    lang: Language,
    request: impl Future<Output = T>,
) -> io::Result<Option<T>> {
    let mut request = pin!(request);
    let mut delay = pin!(sleep(PROGRESS_DELAY));
    let mut shown = false;
    loop {
        tokio::select! {
            result = &mut request => return Ok(Some(result)),
            event = read_event(input, InputMode::Normal) => {
                if event?.is_none() {
                    return Ok(None);
                }
            }
            () = &mut delay, if !shown => {
                shown = true;
                terminal.draw(|frame| {
                    let text = lang.text("Waiting for the server…", "Oczekiwanie na serwer…");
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
            lang.text("Archived", "Zarchiwizowany")
        } else if matches!(channel.kind, Kind::Voice) {
            lang.text("Voice", "Głosowy")
        } else {
            lang.text("Text", "Tekstowy")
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
            lang.text("Move up", "Przenieś w górę"),
            format!("{path}/move"),
            Method::POST,
            json!({"direction":-1}),
            Edit::None,
        ));
    }
    if index + 1 < count {
        options.push(change(
            lang.text("Move down", "Przenieś w dół"),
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
    Select(usize),
    Close,
}

async fn choose(
    terminal: &mut DefaultTerminal,
    input: &mut Input,
    lang: Language,
    choices: &[Choice],
    notice: Option<&str>,
) -> io::Result<Option<Pick>> {
    let mut cursor = 0usize;
    loop {
        terminal.draw(|frame| {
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
            let first = cursor.saturating_sub(usize::from(main.height.saturating_sub(1)));
            let mut lines: Vec<_> = choices
                .iter()
                .enumerate()
                .skip(first)
                .take(usize::from(main.height))
                .map(|(index, row)| {
                    format!("{} {}", if index == cursor { "›" } else { " " }, row.label)
                })
                .collect();
            if choices.is_empty() {
                lines.push(
                    lang.text("No available actions", "Brak dostępnych akcji")
                        .into(),
                );
            }
            frame.render_widget(Paragraph::new(lines.join("\n")), main);
            frame.render_widget(
                Paragraph::new(notice.unwrap_or(lang.text(
                    "↑ ↓ Select · Enter Open · Esc Close",
                    "↑ ↓ Wybierz · Enter Otwórz · Esc Zamknij",
                ))),
                footer,
            );
        })?;
        match read_event(input, InputMode::Normal).await? {
            None => return Ok(None),
            Some(Event::Key(key)) => match key.code {
                KeyCode::Esc => return Ok(Some(Pick::Close)),
                KeyCode::Enter if !choices.is_empty() => return Ok(Some(Pick::Select(cursor))),
                KeyCode::Up => cursor = cursor.saturating_sub(1),
                KeyCode::Down => cursor = (cursor + 1).min(choices.len().saturating_sub(1)),
                _ => {}
            },
            _ => {}
        }
    }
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
