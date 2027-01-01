use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

use crate::{
    api::{Error, Storage},
    events::Link,
    shortcuts::{Problem, Shortcut},
    voice::State,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Language {
    #[serde(rename = "en")]
    English,
    #[serde(rename = "pl")]
    Polish,
}

impl From<Language> for yapper_message_text::Language {
    fn from(language: Language) -> Self {
        match language {
            Language::English => Self::English,
            Language::Polish => Self::Polish,
        }
    }
}

impl Language {
    pub(crate) fn text(self, english: &'static str, polish: &'static str) -> &'static str {
        match self {
            Self::English => english,
            Self::Polish => polish,
        }
    }

    pub fn switch(&mut self) {
        *self = match self {
            Self::English => Self::Polish,
            Self::Polish => Self::English,
        };
    }

    pub fn error(self, error: Error) -> &'static str {
        match error {
            Error::Address => self.text(
                "Enter a valid HTTPS server address.",
                "Wpisz prawidłowy adres HTTPS serwera.",
            ),
            Error::Network => self.text(
                "Server unavailable. Try again.",
                "Serwer jest niedostępny. Spróbuj ponownie.",
            ),
            Error::Setup => self.text(
                "Set up this server in the browser first.",
                "Najpierw skonfiguruj serwer w przeglądarce.",
            ),
            Error::Credentials => self.text(
                "Sign-in failed. Check your credentials.",
                "Logowanie nie powiodło się. Sprawdź dane.",
            ),
            Error::TooManyAttempts => self.text(
                "Too many attempts. Wait up to 15 minutes and try again.",
                "Zbyt wiele prób. Odczekaj do 15 minut i spróbuj ponownie.",
            ),
            Error::WrongPassword => self.text(
                "The current password is incorrect.",
                "Obecne hasło jest nieprawidłowe.",
            ),
            Error::NewPassword => self.text(
                "Enter a password with 12–128 characters.",
                "Wpisz hasło zawierające 12–128 znaków.",
            ),
            Error::PasswordMismatch => self.text(
                "The new passwords do not match.",
                "Nowe hasła nie są takie same.",
            ),
            Error::Banned => self.text(
                "This identity is banned from the server.",
                "Ta tożsamość jest zbanowana na serwerze.",
            ),
            Error::AddressBlocked => self.text(
                "Guest access from this address is blocked.",
                "Dostęp gości z tego adresu jest zablokowany.",
            ),
            Error::Denied => self.text("The server denied access.", "Serwer odmówił dostępu."),
            Error::Invitation => self.text(
                "This invitation code is invalid, expired, or already used.",
                "Ten kod zaproszenia jest nieprawidłowy, wygasł lub został już użyty.",
            ),
            Error::Nickname => self.text(
                "Enter a nickname with 1–32 characters.",
                "Wpisz nick o długości od 1 do 32 znaków.",
            ),
            Error::MessageText => self.text(
                "Enter a message of up to 2,000 characters.",
                "Wpisz wiadomość do 2000 znaków.",
            ),
            Error::Archived => self.text(
                "This channel is archived. You can only read it.",
                "Ten kanał jest zarchiwizowany. Możesz go tylko czytać.",
            ),
            Error::PollClosed => self.text("This poll is closed.", "Ta ankieta jest zamknięta."),
            Error::Gone => self.text(
                "This message has expired or been removed.",
                "Ta wiadomość wygasła lub została usunięta.",
            ),
            Error::Conflict => self.text(
                "This changed in the meantime. Refresh and try again.",
                "Dane zmieniły się w międzyczasie. Odśwież i spróbuj ponownie.",
            ),
            Error::RateLimit => self.text(
                "Too many requests. Wait a moment and try again.",
                "Za dużo żądań. Odczekaj chwilę i spróbuj ponownie.",
            ),
            Error::Invalid => self.text(
                "The server rejected this request.",
                "Serwer odrzucił to żądanie.",
            ),
            Error::Data => self.text(
                "Unexpected server response.",
                "Nieoczekiwana odpowiedź serwera.",
            ),
            Error::Vault => self.text(
                "Credential store unavailable. F3 switches to a temporary session.",
                "Magazyn poświadczeń jest niedostępny. F3 przełącza na sesję tymczasową.",
            ),
            Error::VoiceTargetGone => self.text(
                "This participant has already left this voice session.",
                "Uczestnik opuścił już tę sesję głosową.",
            ),
            Error::Voice => self.text(
                "Voice connection ended. Join again to reconnect.",
                "Połączenie głosowe zakończone. Dołącz ponownie, aby je wznowić.",
            ),
            Error::VoiceUnavailable => self.text(
                "The voice service is unavailable. Chat still works.",
                "Usługa głosowa jest niedostępna. Czat nadal działa.",
            ),
            Error::Microphone => self.text(
                "Microphone unavailable. Check your device and permissions.",
                "Mikrofon jest niedostępny. Sprawdź urządzenie i uprawnienia.",
            ),
            Error::FileStorage => self.text(
                "File storage is unavailable. Chat still works.",
                "Magazyn plików jest niedostępny. Czat nadal działa.",
            ),
            Error::FileNotSaved => self.text(
                "Could not save the file. Check the free space or choose another folder.",
                "Nie udało się zapisać pliku. Sprawdź wolne miejsce lub wybierz inny folder.",
            ),
            Error::Kicked => self.text(
                "You were disconnected by the server. Return to the server prompt to reconnect.",
                "Serwer Cię rozłączył. Wróć do wyboru serwera, aby połączyć się ponownie.",
            ),
        }
    }

    /// Formats a size like every other client: steps of 1024 and one decimal digit.
    pub fn file_size(self, bytes: u64) -> String {
        const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
        let mut value = bytes as f64;
        let mut unit = 0;
        while value >= 1024. && unit + 1 < UNITS.len() {
            value /= 1024.;
            unit += 1;
        }
        let number = ((value * 10.).round() / 10.).to_string();
        let number = match self {
            Self::English => number,
            Self::Polish => number.replace('.', ","),
        };
        format!("{number} {}", UNITS[unit])
    }

    pub fn link(self, link: Link) -> &'static str {
        match link {
            Link::Connecting => self.text("Connecting", "Łączenie"),
            Link::Online => self.text("Online", "Połączono"),
            Link::Offline => self.text("Reconnecting", "Ponowne łączenie"),
            Link::Removed(_) => self.text("Disconnected", "Rozłączono"),
        }
    }

    pub fn voice(self, state: State) -> &'static str {
        match state {
            State::Idle => self.text("Voice off", "Poza rozmową"),
            State::Joining => self.text("Joining voice", "Dołączanie do rozmowy"),
            State::Listening => self.text("Listen only", "Tylko odsłuch"),
            State::Muted => self.text("Mic muted", "Mikrofon wyciszony"),
            State::MicrophoneOn => self.text("Mic on", "Mikrofon włączony"),
            State::Reconnecting => self.text("Reconnecting voice", "Wznawianie rozmowy"),
            State::Leaving => self.text("Leaving voice", "Opuszczanie rozmowy"),
            State::Failed(error) => self.error(error),
        }
    }

    /// Formats when a found message was sent. Results can be older than a year.
    pub fn date_time(self, time: DateTime<Local>) -> String {
        time.format(self.text("%b %-d, %Y, %H:%M", "%d.%m.%Y, %H:%M"))
            .to_string()
    }

    pub fn storage(self, storage: Storage) -> &'static str {
        match storage {
            Storage::Remember => self.text("Remember this guest", "Zapamiętaj gościa"),
            Storage::Temporary => self.text("Temporary session", "Sesja tymczasowa"),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Label {
    InteractiveRequired,
    Usage,
    StaffSignIn,
    Username,
    Password,
    RetryConnection,
    Nickname,
    Invitation,
    ServerAddress,
    Working,
    Connect,
    Join,
    NextField,
    SessionMode,
    Back,
    SwitchLanguage,
    ConfigureShortcuts,
    Shortcuts,
    ShortcutConflict,
    PressShortcut,
    CancelShortcut,
    SelectShortcut,
    ChangeShortcut,
    ResetShortcuts,
    RetryAction,
    ClearDraft,
    Channels,
    Archive,
    SelectChannel,
    EmptyHistory,
    LoadingHistory,
    ReadOnly,
    Sending,
    NotSent,
    Message,
    NewLine,
    Closing,
    VoiceSettings,
    Microphone,
    Output,
    People,
    SystemDevice,
    AbsentDevice,
    DevicesInCall,
    NobodyElse,
    Speaking,
    MicrophoneOff,
    MutedForYou,
    UseOrMute,
    Files,
    NoFiles,
    Folder,
    Download,
    CancelDownload,
    SavedAs,
    SearchMessages,
    SearchAllChannels,
    SearchThisChannel,
    SearchScope,
    SearchHint,
    SearchEmpty,
    SearchLoading,
    SearchMore,
    OpenResult,
    BackToNewest,
    MessageMissing,
    Polls,
    NoPolls,
    PollVotes,
    PollVoters,
    PollClosed,
    Vote,
}

impl Language {
    pub fn label(self, label: Label) -> &'static str {
        match label {
            Label::InteractiveRequired => self.text(
                "Yapper requires an interactive terminal.",
                "Yapper wymaga interaktywnego terminala.",
            ),
            Label::StaffSignIn => self.text("Staff sign in", "Logowanie obsługi serwera"),
            Label::Username => self.text("Username", "Nazwa użytkownika"),
            Label::Password => self.text("Password", "Hasło"),
            Label::Usage => self.text(
                "Usage: yapper-terminal [--staff] [--lang en|pl] [SERVER]",
                "Użycie: yapper-terminal [--staff] [--lang en|pl] [SERWER]",
            ),
            Label::RetryConnection => self.text("Retry connection", "Ponów połączenie"),
            Label::Nickname => self.text("Nickname", "Pseudonim"),
            Label::Invitation => self.text("Invitation code", "Kod zaproszenia"),
            Label::ServerAddress => self.text("Server address", "Adres serwera"),
            Label::Working => self.text("Connecting…", "Łączenie…"),
            Label::Connect => self.text("Connect", "Połącz"),
            Label::Join => self.text("Join", "Dołącz"),
            Label::NextField => self.text("Next field", "Następne pole"),
            Label::SessionMode => self.text("Session mode", "Tryb sesji"),
            Label::Back => self.text("Back", "Wstecz"),
            Label::SwitchLanguage => self.text("Switch to Polish", "Przełącz na angielski"),
            Label::ConfigureShortcuts => self.text("Set shortcuts", "Ustaw skróty"),
            Label::Shortcuts => self.text("Shortcuts", "Skróty"),
            Label::ShortcutConflict => self.text("Already assigned to", "Przypisano już do"),
            Label::PressShortcut => {
                self.text("Press the new shortcut key.", "Naciśnij nowy skrót.")
            }
            Label::CancelShortcut => self.text("Cancel", "Anuluj"),
            Label::SelectShortcut => self.text("Select", "Wybierz"),
            Label::ChangeShortcut => self.text("Change", "Zmień"),
            Label::ResetShortcuts => self.text("Restore defaults", "Przywróć domyślne"),
            Label::RetryAction => self.text("Retry", "Ponów"),
            Label::ClearDraft => self.text("Clear", "Wyczyść"),
            Label::Channels => self.text("Channels", "Kanały"),
            Label::Archive => self.text(" (archive)", " (archiwum)"),
            Label::SelectChannel => self.text("Select a text channel.", "Wybierz kanał tekstowy."),
            Label::EmptyHistory => self.text("No messages yet.", "Brak wiadomości."),
            Label::LoadingHistory => self.text("Loading history…", "Wczytywanie historii…"),
            Label::ReadOnly => self.text("Read-only channel", "Kanał tylko do odczytu"),
            Label::Sending => self.text("Sending…", "Wysyłanie…"),
            Label::NotSent => self.text("Not sent", "Nie wysłano"),
            Label::Message => self.text("Message", "Wiadomość"),
            Label::NewLine => self.text("New line", "Nowy wiersz"),
            Label::Closing => self.text("Closing…", "Zamykanie…"),
            Label::VoiceSettings => self.text("Voice settings", "Ustawienia głosu"),
            Label::Microphone => self.text("Microphone", "Mikrofon"),
            Label::Output => self.text("Speakers", "Głośniki"),
            Label::People => self.text("People in this call", "Osoby w rozmowie"),
            Label::SystemDevice => self.text("System default", "Domyślne urządzenie systemowe"),
            Label::AbsentDevice => self.text("not connected", "niepodłączone"),
            Label::DevicesInCall => self.text(
                "Join a voice channel to see your devices and mute people.",
                "Dołącz do kanału głosowego, aby zobaczyć urządzenia i wyciszać osoby.",
            ),
            Label::NobodyElse => self.text("Nobody else is here.", "Nie ma tu nikogo więcej."),
            Label::Speaking => self.text("speaking", "mówi"),
            Label::MicrophoneOff => self.text("mic off", "mikrofon wyłączony"),
            Label::MutedForYou => self.text("muted for you", "wyciszone u Ciebie"),
            Label::Files => self.text("Files", "Pliki"),
            Label::NoFiles => self.text(
                "No files in the loaded messages.",
                "Brak plików we wczytanych wiadomościach.",
            ),
            Label::Folder => self.text("Save to folder", "Zapisz w folderze"),
            Label::Download => self.text("Download", "Pobierz"),
            Label::CancelDownload => self.text("Cancel download", "Anuluj pobieranie"),
            Label::SavedAs => self.text("Saved as", "Zapisano jako"),
            Label::SearchMessages => self.text("Search messages", "Szukaj wiadomości"),
            Label::SearchAllChannels => self.text("All channels", "Wszystkie kanały"),
            Label::SearchThisChannel => self.text("This channel", "Ten kanał"),
            Label::SearchScope => self.text("Where to search", "Gdzie szukać"),
            Label::SearchHint => self.text(
                "Enter at least 3 letters or digits in a row.",
                "Wpisz co najmniej 3 litery lub cyfry z rzędu.",
            ),
            Label::SearchEmpty => self.text("No messages found", "Nie znaleziono wiadomości"),
            Label::SearchLoading => self.text("Searching…", "Szukanie…"),
            Label::SearchMore => self.text("Show more results", "Pokaż więcej wyników"),
            Label::OpenResult => self.text("Open", "Otwórz"),
            Label::BackToNewest => self.text("Back to newest", "Wróć do najnowszych"),
            Label::MessageMissing => self.text(
                "This message is no longer available",
                "Ta wiadomość nie jest już dostępna",
            ),
            Label::Polls => self.text("Polls", "Ankiety"),
            Label::NoPolls => self.text(
                "No polls in the loaded messages",
                "Brak ankiet we wczytanych wiadomościach",
            ),
            Label::PollVotes => self.text("Votes", "Głosy"),
            Label::PollVoters => self.text("People", "Osoby"),
            Label::PollClosed => self.text("Poll closed", "Ankieta zamknięta"),
            Label::Vote => self.text("Vote / withdraw", "Głosuj / wycofaj"),
            Label::UseOrMute => self.text("Use device / mute", "Użyj urządzenia / wycisz"),
        }
    }
}

impl Language {
    pub fn shortcut(self, action: Shortcut) -> &'static str {
        match action {
            Shortcut::Focus => self.text("Channels / chat", "Kanały / czat"),
            Shortcut::Open => self.text("Open / send", "Otwórz / wyślij"),
            Shortcut::ScrollUp => self.text("Scroll up", "Przewiń w górę"),
            Shortcut::ScrollDown => self.text("Scroll down", "Przewiń w dół"),
            Shortcut::Microphone => self.text("Microphone", "Mikrofon"),
            Shortcut::Older => self.text("Older messages", "Starsze wiadomości"),
            Shortcut::Voice => self.label(Label::VoiceSettings),
            Shortcut::Files => self.label(Label::Files),
            Shortcut::Search => self.label(Label::SearchMessages),
            Shortcut::Polls => self.label(Label::Polls),
            Shortcut::Leave => self.text("Leave voice", "Opuść rozmowę"),
            Shortcut::Refresh => self.text("Refresh", "Odśwież"),
            Shortcut::Language => self.text("Change language", "Zmień język"),
            Shortcut::Server => self.text("Change server", "Zmień serwer"),
            Shortcut::Staff => self.text("Server administration", "Zarządzanie serwerem"),
            Shortcut::Quit => self.text("Quit", "Wyjdź"),
        }
    }

    pub fn shortcut_notice(self, problem: Problem) -> &'static str {
        match problem {
            Problem::Load => self.text(
                "Could not read shortcuts. Defaults are active.",
                "Nie udało się odczytać skrótów. Działają ustawienia domyślne.",
            ),
            Problem::Save => self.text(
                "Could not save shortcuts.",
                "Nie udało się zapisać skrótów.",
            ),
            Problem::Unsupported => self.text(
                "Key unavailable. Try F1–F12 or Ctrl/Alt + a letter.",
                "Klawisz niedostępny. Spróbuj F1–F12 lub Ctrl/Alt + litera.",
            ),
            Problem::Saved => self.text("Saved.", "Zapisano."),
            Problem::Conflict(_) => self.label(Label::ShortcutConflict),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Language;

    #[test]
    fn file_sizes_use_the_decimal_separator_of_the_language() {
        for (bytes, english, polish) in [
            (0, "0 B", "0 B"),
            (1023, "1023 B", "1023 B"),
            (1536, "1.5 KB", "1,5 KB"),
            (100 * 1024 * 1024, "100 MB", "100 MB"),
        ] {
            assert_eq!(Language::English.file_size(bytes), english);
            assert_eq!(Language::Polish.file_size(bytes), polish);
        }
    }
}
