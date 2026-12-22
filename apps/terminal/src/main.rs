use std::io::{self, IsTerminal, stdout};
use std::process::ExitCode;
use std::{future::Future, pin::Pin, time::Duration};

use crossterm::{
    event::{
        DisableBracketedPaste, DisableFocusChange, EnableBracketedPaste, EnableFocusChange, Event,
        EventStream, KeyCode, KeyEventKind, KeyModifiers,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use futures_util::StreamExt;
use ratatui::{Terminal, backend::CrosstermBackend};

mod api;
mod app;
mod copy;
mod events;
mod field;
mod launcher;
mod settings;
mod shortcut_view;
mod shortcuts;
mod staff;
mod voice;
mod workspace;

use copy::{Label, Language};
use launcher::Opening;
use settings::Settings;

/// Longer than the gap between the keys of a paste, and shorter than between typed keys.
const PASTE_GAP: Duration = Duration::from_millis(10);

struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

fn restore_terminal() {
    let _ = disable_raw_mode();
    let _ = execute!(
        stdout(),
        DisableFocusChange,
        DisableBracketedPaste,
        LeaveAlternateScreen,
        crossterm::cursor::Show
    );
}

#[tokio::main]
async fn main() -> ExitCode {
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .expect("install the TLS provider before starting Yapper networking");
    let args = match Arguments::parse() {
        Ok(Some(args)) => args,
        Ok(None) => return ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    let settings = Settings::load(args.lang);
    if !io::stdin().is_terminal() || !stdout().is_terminal() {
        eprintln!("{}", settings.language.label(Label::InteractiveRequired));
        return ExitCode::FAILURE;
    }
    std::panic::set_hook(Box::new(|_| {
        restore_terminal();
        eprintln!("Yapper stopped unexpectedly. / Yapper niespodziewanie zakończył pracę.");
    }));
    if run(args, settings).await.is_err() {
        eprintln!("Terminal error. / Błąd terminala.");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

async fn run(args: Arguments, mut settings: Settings) -> io::Result<()> {
    let _guard = TerminalGuard;
    enable_raw_mode()?;
    let mut output = stdout();
    execute!(
        output,
        EnterAlternateScreen,
        EnableBracketedPaste,
        EnableFocusChange
    )?;
    let mut terminal = Terminal::new(CrosstermBackend::new(output))?;
    let mut input = Input {
        events: EventStream::new(),
        peeked: None,
        stop: Box::pin(shutdown_signal()),
    };
    let mut opening = args
        .address
        .or_else(|| settings.server().map(str::to_owned))
        .map_or_else(|| Opening::Edit(String::new()), Opening::Connect);
    let mut shortcuts = shortcuts::Shortcuts::load();
    while let Some(joined) = launcher::launch(
        &mut terminal,
        &mut input,
        &mut settings,
        &mut shortcuts,
        opening,
        args.staff,
    )
    .await?
    {
        let origin = joined.session.server.origin();
        settings.remember_server(origin.clone());
        if !app::run(
            &mut terminal,
            &mut input,
            &mut settings,
            &mut shortcuts,
            joined,
        )
        .await?
        {
            break;
        }
        settings.forget_server();
        opening = Opening::Edit(origin);
    }
    Ok(())
}

pub(crate) struct Input {
    events: EventStream,
    /// An event that was read ahead and not handled yet.
    peeked: Option<Event>,
    stop: Pin<Box<dyn Future<Output = ()> + Send>>,
}

#[derive(PartialEq, Eq)]
pub(crate) enum InputMode {
    Normal,
    CaptureQuit,
}

pub(crate) async fn read_event(input: &mut Input, mode: InputMode) -> io::Result<Option<Event>> {
    loop {
        let event = match input.peeked.take() {
            Some(event) => Some(event),
            None => tokio::select! {
                () = input.stop.as_mut() => return Ok(None),
                event = input.events.next() => event.transpose()?,
            },
        };
        match event {
            Some(Event::Key(key)) if key.kind == KeyEventKind::Release => continue,
            Some(Event::Key(key))
                if mode == InputMode::Normal
                    && key.code == KeyCode::Char('c')
                    && key.modifiers.contains(KeyModifiers::CONTROL) =>
            {
                return Ok(None);
            }
            event => return Ok(event),
        }
    }
}

/// Returns whether another key follows so quickly that both belong to a paste.
///
/// Windows consoles do not mark pasted text, so its line breaks arrive as the Enter key.
pub(crate) async fn is_pasting(input: &mut Input) -> bool {
    if !cfg!(windows) {
        return false;
    }
    let next = async {
        loop {
            match input.events.next().await {
                Some(Ok(Event::Key(key))) if key.kind == KeyEventKind::Release => {}
                event => return event.and_then(Result::ok),
            }
        }
    };
    if let Ok(event) = tokio::time::timeout(PASTE_GAP, next).await {
        input.peeked = event;
    }
    matches!(input.peeked, Some(Event::Key(_)))
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = terminate.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

struct Arguments {
    lang: Option<Language>,
    address: Option<String>,
    staff: bool,
}

impl Arguments {
    fn parse() -> Result<Option<Self>, &'static str> {
        let mut args = std::env::args().skip(1);
        let mut result = Self {
            lang: None,
            address: None,
            staff: false,
        };
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--help" | "-h" => {
                    println!(
                        "{}",
                        result.lang.unwrap_or(Language::English).label(Label::Usage)
                    );
                    return Ok(None);
                }
                "--version" => {
                    println!("yapper-terminal {}", env!("CARGO_PKG_VERSION"));
                    return Ok(None);
                }
                "--staff" => result.staff = true,
                "--lang" => {
                    result.lang = match args.next().as_deref() {
                        Some("en") => Some(Language::English),
                        Some("pl") => Some(Language::Polish),
                        _ => {
                            return Err(
                                "Expected --lang en or --lang pl. / Podaj --lang en albo --lang pl.",
                            );
                        }
                    };
                }
                _ if result.address.is_none() && !arg.starts_with('-') => {
                    result.address = Some(field::safe_text(&arg));
                }
                _ => {
                    return Err(
                        "Unknown argument. See --help. / Nieznany argument. Zobacz --help.",
                    );
                }
            }
        }
        Ok(Some(result))
    }
}
