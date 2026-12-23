use std::io;

use crossterm::event::{Event, KeyCode};
use ratatui::{
    DefaultTerminal, Frame,
    layout::{Constraint, Layout},
    style::{Color, Style, Stylize},
    text::Line,
    widgets::{List, ListState, Paragraph, Wrap},
};

use crate::{
    Input, InputMode,
    copy::{Label, Language},
    field::safe_text,
    read_event,
    settings::Settings,
    shortcut_view::{draw_footer, grid},
    voice::{self, Device, Status},
    workspace::Workspace,
};

/// Something that the user can select on this screen.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Choice {
    /// `None` is the device that the system uses.
    Microphone(Option<Device>),
    Output(Option<Device>),
    /// A person, without the part of the identity that changes with every call.
    Person(String),
}

struct Row {
    text: String,
    /// Headings and hints have none.
    choice: Option<Choice>,
}

/// Shows the devices and the people in the call. Returns `false` when the program must end.
pub(crate) async fn edit(
    terminal: &mut DefaultTerminal,
    input: &mut Input,
    settings: &mut Settings,
    work: &mut Workspace,
) -> io::Result<bool> {
    let lang = settings.language;
    let mut selected = Choice::Microphone(settings.voice().microphone.clone());
    let mut list = ListState::default();
    let mut open = true;
    loop {
        let rows = rows(&work.voice.borrow_and_update(), settings.voice(), lang);
        let index = rows
            .iter()
            .position(|row| row.choice.as_ref() == Some(&selected))
            .or_else(|| rows.iter().position(|row| row.choice.is_some()));
        if let Some(choice) = index.and_then(|index| rows[index].choice.clone()) {
            selected = choice;
        }
        list.select(index);
        terminal.draw(|frame| draw(frame, &rows, &mut list, lang))?;
        let event = tokio::select! {
            event = read_event(input, InputMode::Normal) => event?,
            changed = work.voice.changed(), if open => {
                open = changed.is_ok();
                continue;
            }
        };
        let Some(event) = event else {
            return Ok(false);
        };
        let Event::Key(key) = event else { continue };
        let index = index.unwrap_or_default();
        let next = match key.code {
            KeyCode::Esc => return Ok(true),
            KeyCode::Up => rows[..index]
                .iter()
                .rev()
                .find_map(|row| row.choice.clone()),
            KeyCode::Down => rows
                .iter()
                .skip(index + 1)
                .find_map(|row| row.choice.clone()),
            KeyCode::Enter | KeyCode::Char(' ') => {
                let changed = apply(settings.voice().clone(), &selected);
                work.voice_settings.send_replace(changed.clone());
                settings.set_voice(changed);
                None
            }
            _ => None,
        };
        if let Some(next) = next {
            selected = next;
        }
    }
}

fn apply(mut settings: voice::Settings, choice: &Choice) -> voice::Settings {
    match choice {
        Choice::Microphone(device) => settings.microphone.clone_from(device),
        Choice::Output(device) => settings.output.clone_from(device),
        Choice::Person(id) => {
            if !settings.muted.remove(id) {
                settings.muted.insert(id.clone());
            }
        }
    }
    settings
}

fn rows(status: &Status, settings: &voice::Settings, lang: Language) -> Vec<Row> {
    let note = |text: &str| Row {
        text: text.to_owned(),
        choice: None,
    };
    let in_call = !status.microphones.is_empty() || !status.outputs.is_empty();
    let mut rows = vec![note(lang.label(Label::Microphone))];
    rows.extend(devices(
        &status.microphones,
        settings.microphone.as_ref(),
        in_call,
        Choice::Microphone,
        lang,
    ));
    rows.push(note(lang.label(Label::Output)));
    rows.extend(devices(
        &status.outputs,
        settings.output.as_ref(),
        in_call,
        Choice::Output,
        lang,
    ));
    if status.channel().is_none() {
        rows.push(note(""));
        rows.push(note(lang.label(Label::DevicesInCall)));
        return rows;
    }
    rows.push(note(lang.label(Label::People)));
    if status.peers.is_empty() {
        rows.push(note(&format!("  {}", lang.label(Label::NobodyElse))));
    }
    for peer in &status.peers {
        let id = voice::participant(&peer.identity);
        let states: Vec<_> = [
            (peer.speaking, Label::Speaking),
            (peer.microphone_muted, Label::MicrophoneOff),
            (settings.muted.contains(id), Label::MutedForYou),
        ]
        .into_iter()
        .filter(|(applies, _)| *applies)
        .map(|(_, label)| lang.label(label))
        .collect();
        let name = safe_text(&peer.name);
        rows.push(Row {
            text: if states.is_empty() {
                format!("  {name}")
            } else {
                format!("  {name} ({})", states.join(", "))
            },
            choice: Some(Choice::Person(id.to_owned())),
        });
    }
    rows
}

fn devices(
    present: &[Device],
    saved: Option<&Device>,
    in_call: bool,
    choice: fn(Option<Device>) -> Choice,
    lang: Language,
) -> Vec<Row> {
    let row = |device: Option<&Device>, chosen: bool, text: String| Row {
        text: format!("  {} {text}", if chosen { "(•)" } else { "( )" }),
        choice: Some(choice(device.cloned())),
    };
    let mut rows = vec![row(
        None,
        saved.is_none(),
        lang.label(Label::SystemDevice).to_owned(),
    )];
    let is_saved = |device: &Device| saved.is_some_and(|saved| saved.is(&device.id, &device.name));
    if let Some(saved) = saved
        && !present.iter().any(is_saved)
    {
        let name = safe_text(&saved.name);
        // Outside a call nobody knows which devices are connected.
        let text = if in_call {
            format!("{name} ({})", lang.label(Label::AbsentDevice))
        } else {
            name
        };
        rows.push(row(Some(saved), true, text));
    }
    rows.extend(
        present
            .iter()
            .map(|device| row(Some(device), is_saved(device), safe_text(&device.name))),
    );
    rows
}

fn draw(frame: &mut Frame, rows: &[Row], list: &mut ListState, lang: Language) {
    let back = ("Esc", lang.label(Label::Back));
    let entries = [
        ("↑/↓".to_owned(), lang.label(Label::SelectShortcut)),
        ("Enter".to_owned(), lang.label(Label::UseOrMute)),
        (back.0.to_owned(), back.1),
    ];
    let help_lines = grid(&entries, back, frame.area());
    let [heading, body, help] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(1),
        Constraint::Length(help_lines.len() as u16 + 1),
    ])
    .areas(frame.area());
    let accent = Style::new().fg(Color::Cyan).bold();
    frame.render_widget(
        Paragraph::new(lang.label(Label::VoiceSettings))
            .style(accent)
            .wrap(Wrap { trim: true }),
        heading,
    );
    let items = rows.iter().map(|row| {
        let line = Line::raw(row.text.as_str());
        if row.choice.is_some() {
            line
        } else {
            line.dim()
        }
    });
    frame.render_stateful_widget(
        List::new(items)
            .highlight_symbol("› ")
            .highlight_style(Style::default().bold()),
        body,
        list,
    );
    draw_footer(frame, help, help_lines);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_absent_saved_device_stays_selected() {
        let device = |name: &str| Device {
            id: name.to_owned(),
            name: name.to_owned(),
        };
        let mut status = Status::default();
        status.microphones.push(device("built-in"));
        let settings = apply(
            voice::Settings::default(),
            &Choice::Microphone(Some(device("usb"))),
        );
        let texts: Vec<_> = rows(&status, &settings, Language::English)
            .into_iter()
            .take(4)
            .map(|row| row.text)
            .collect();
        assert_eq!(
            texts,
            [
                "Microphone",
                "  ( ) System default",
                "  (•) usb (not connected)",
                "  ( ) built-in"
            ]
        );
    }

    #[test]
    fn muting_a_person_twice_restores_the_sound() {
        let person = Choice::Person("ada".into());
        let muted = apply(voice::Settings::default(), &person);
        assert!(muted.muted.contains("ada"));
        assert!(apply(muted, &person).muted.is_empty());
    }
}
