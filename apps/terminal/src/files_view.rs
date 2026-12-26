use std::{io, path::PathBuf, pin::Pin};

use crossterm::event::{Event, KeyCode};
use ratatui::{
    DefaultTerminal, Frame,
    layout::{Constraint, Layout},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{List, ListState, Paragraph, Wrap},
};
use tokio::sync::watch;
use uuid::Uuid;

use crate::{
    Input, InputMode,
    api::{Attachment, Error, Session},
    copy::{Label, Language},
    field::{Field, safe_text},
    files, read_event,
    shortcut_view::{draw_footer, grid},
    shortcuts::{Shortcut, Shortcuts},
    workspace::{Action, History, Workspace},
};

/// Longer than any path that the supported systems accept in practice.
const FOLDER_LIMIT: usize = 1024;

struct Running {
    /// Dropping it cancels the download.
    transfer: Pin<Box<dyn Future<Output = Result<PathBuf, Error>>>>,
    received: watch::Receiver<u64>,
    name: String,
    size: u64,
}

impl Running {
    fn start(session: &Session, attachment: &Attachment, folder: &str) -> Self {
        let (progress, received) = watch::channel(0);
        let transfer = Box::pin({
            let session = session.clone();
            let attachment = attachment.clone();
            let folder = files::folder(folder);
            async move { files::save(&session, &attachment, folder, progress).await }
        });
        Self {
            transfer,
            received,
            name: attachment.name.clone(),
            size: attachment.size,
        }
    }

    fn percent(&self) -> u64 {
        percent(*self.received.borrow(), self.size)
    }

    /// Waits for the end of the download or for the next percent.
    async fn advance(&mut self) -> Option<Result<PathBuf, Error>> {
        let size = self.size;
        let shown = self.percent();
        tokio::select! {
            result = &mut self.transfer => Some(result),
            Ok(_) = self.received.wait_for(|&bytes| percent(bytes, size) != shown) => None,
        }
    }
}

fn percent(done: u64, size: u64) -> u64 {
    (done * 100).checked_div(size).unwrap_or(0).min(100)
}

enum Download {
    Idle,
    Running(Running),
    Ended(Result<PathBuf, Error>),
}

/// Lists the files of the open channel and saves them.
/// Returns `false` when the program must end.
pub(crate) async fn browse(
    terminal: &mut DefaultTerminal,
    input: &mut Input,
    lang: Language,
    shortcuts: &Shortcuts,
    session: &Session,
    work: &mut Workspace,
    folder: &mut Field,
) -> io::Result<bool> {
    let mut selected = None;
    let mut list = ListState::default();
    let mut download = Download::Idle;
    let mut open = true;
    loop {
        let history = work.snapshot.borrow_and_update().history.clone();
        let channel = history
            .channel
            .filter(|&id| *work.selected.borrow() == Some(id));
        let files = if channel.is_some() {
            files_of(&history)
        } else {
            Vec::new()
        };
        let index = position(&files, selected);
        selected = index.map(|index| files[index].1.id);
        list.select(index);
        terminal
            .draw(|frame| draw(frame, &files, &mut list, folder, &download, shortcuts, lang))?;
        let event = tokio::select! {
            event = read_event(input, InputMode::Normal) => event?,
            changed = work.snapshot.changed(), if open => {
                open = changed.is_ok();
                continue;
            }
            result = advance(&mut download) => {
                if let Some(result) = result {
                    download = Download::Ended(result);
                }
                continue;
            }
        };
        let key = match event {
            None => return Ok(false),
            Some(Event::Key(key)) => key,
            Some(Event::Paste(text)) => {
                folder.paste(&text, FOLDER_LIMIT);
                continue;
            }
            Some(_) => continue,
        };
        let index = index.unwrap_or_default();
        match key.code {
            KeyCode::Esc if matches!(download, Download::Running(_)) => download = Download::Idle,
            KeyCode::Esc => return Ok(true),
            KeyCode::Up => {
                selected = files.get(index.saturating_sub(1)).map(|file| file.1.id);
            }
            KeyCode::Down => {
                selected = files.get(index + 1).map(|file| file.1.id).or(selected);
            }
            KeyCode::Enter => {
                if !matches!(download, Download::Running(_))
                    && let Some((_, file)) = files.get(index)
                {
                    download = Download::Running(Running::start(session, file, &folder.text));
                }
            }
            _ if shortcuts.action(key) == Some(Shortcut::Older) => {
                if let Some(channel) = channel {
                    let _ = work.actions.send(Action::Older(channel));
                }
            }
            _ => folder.edit(key, FOLDER_LIMIT),
        }
    }
}

/// Waits for news about a running download, and forever without one.
async fn advance(download: &mut Download) -> Option<Result<PathBuf, Error>> {
    match download {
        Download::Running(running) => running.advance().await,
        Download::Idle | Download::Ended(_) => std::future::pending().await,
    }
}

/// Returns the files with the names of their authors, the newest message first.
fn files_of(history: &History) -> Vec<(&str, &Attachment)> {
    history
        .messages
        .iter()
        .rev()
        .flat_map(|message| {
            message
                .attachments
                .iter()
                .map(|file| (message.nickname.as_str(), file))
        })
        .collect()
}

/// Finds the selected file, or the first one when it is gone.
fn position(files: &[(&str, &Attachment)], selected: Option<Uuid>) -> Option<usize> {
    files
        .iter()
        .position(|(_, file)| Some(file.id) == selected)
        .or_else(|| (!files.is_empty()).then_some(0))
}

fn draw(
    frame: &mut Frame,
    files: &[(&str, &Attachment)],
    list: &mut ListState,
    folder: &Field,
    download: &Download,
    shortcuts: &Shortcuts,
    lang: Language,
) {
    let running = matches!(download, Download::Running(_));
    let back = (
        "Esc",
        lang.label(if running {
            Label::CancelDownload
        } else {
            Label::Back
        }),
    );
    let mut entries = vec![("↑/↓".to_owned(), lang.label(Label::SelectShortcut))];
    if !running {
        entries.push(("Enter".to_owned(), lang.label(Label::Download)));
    }
    entries.push((
        shortcuts.key(Shortcut::Older).to_string(),
        lang.shortcut(Shortcut::Older),
    ));
    entries.push((back.0.to_owned(), back.1));
    let help_lines = grid(&entries, back, frame.area());
    let [heading, body, label, path, feedback, help] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(2),
        Constraint::Length(help_lines.len() as u16 + 1),
    ])
    .areas(frame.area());
    let accent = Style::new().fg(Color::Cyan);
    frame.render_widget(
        Paragraph::new(lang.label(Label::Files)).style(accent.bold()),
        heading,
    );
    if files.is_empty() {
        frame.render_widget(
            Paragraph::new(lang.label(Label::NoFiles)).wrap(Wrap { trim: true }),
            body,
        );
    }
    let items = files.iter().map(|(author, file)| {
        Line::from(vec![
            Span::raw(safe_text(&file.name)),
            Span::raw(format!(
                "  {}  {}",
                lang.file_size(file.size),
                safe_text(author)
            ))
            .dim(),
        ])
    });
    frame.render_stateful_widget(
        List::new(items)
            .highlight_symbol("› ")
            .highlight_style(Style::default().bold()),
        body,
        list,
    );
    frame.render_widget(
        Paragraph::new(lang.label(Label::Folder)).style(accent),
        label,
    );
    let (text, column) = folder.display(false);
    // A long path scrolls, so the place of the cursor stays visible.
    let hidden = (column + 1).saturating_sub(path.width);
    frame.render_widget(Paragraph::new(text).scroll((0, hidden)), path);
    if path.width > 0 && path.height > 0 {
        frame.set_cursor_position((path.x + column - hidden, path.y));
    }
    let note = match download {
        Download::Idle => Line::default(),
        Download::Running(running) => Line::raw(format!(
            "{}  {}% ({})",
            safe_text(&running.name),
            running.percent(),
            lang.file_size(running.size)
        )),
        Download::Ended(Ok(path)) => Line::raw(format!(
            "{} {}",
            lang.label(Label::SavedAs),
            safe_text(&path.display().to_string())
        ))
        .green(),
        Download::Ended(Err(error)) => Line::raw(lang.error(*error)).yellow(),
    };
    frame.render_widget(Paragraph::new(note).wrap(Wrap { trim: true }), feedback);
    draw_footer(frame, help, help_lines);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Message;

    fn message(sequence: i64, names: &[&str]) -> Message {
        Message {
            id: Uuid::new_v4(),
            sequence,
            revision: sequence,
            author_id: Uuid::nil(),
            nickname: "Ada".into(),
            body: String::new(),
            created_at: None,
            attachments: names
                .iter()
                .map(|name| Attachment {
                    id: Uuid::new_v4(),
                    name: (*name).into(),
                    size: 1,
                })
                .collect(),
            reactions: Vec::new(),
        }
    }

    #[test]
    fn the_newest_files_come_first_and_the_selection_survives_new_ones() {
        let mut history = History::default();
        history.messages = vec![message(1, &["a", "b"]), message(2, &[]), message(3, &["c"])];
        let names = |history: &History| -> Vec<String> {
            files_of(history)
                .iter()
                .map(|(_, file)| file.name.clone())
                .collect()
        };
        assert_eq!(names(&history), ["c", "a", "b"]);
        let selected = Some(history.messages[0].attachments[0].id);
        history.messages.push(message(4, &["d"]));
        assert_eq!(position(&files_of(&history), selected), Some(2));
        history.messages.remove(0);
        assert_eq!(position(&files_of(&history), selected), Some(0));
        assert_eq!(position(&[], selected), None);
    }
}
