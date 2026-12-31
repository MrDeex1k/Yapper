use std::{
    collections::{BTreeMap, HashSet},
    env, fmt, fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Shortcut {
    Focus,
    Open,
    ScrollUp,
    ScrollDown,
    Microphone,
    Older,
    Leave,
    Voice,
    Files,
    Search,
    Polls,
    Refresh,
    Staff,
    Language,
    Server,
    Quit,
}

impl Shortcut {
    pub const ALL: [Self; 16] = [
        Self::Focus,
        Self::Open,
        Self::ScrollUp,
        Self::ScrollDown,
        Self::Microphone,
        Self::Older,
        Self::Leave,
        Self::Voice,
        Self::Files,
        Self::Search,
        Self::Polls,
        Self::Refresh,
        Self::Staff,
        Self::Language,
        Self::Server,
        Self::Quit,
    ];

    fn default_key(self) -> Binding {
        match self {
            Self::Focus => Binding::Tab,
            Self::Open => Binding::Enter,
            Self::ScrollUp => Binding::PageUp,
            Self::ScrollDown => Binding::PageDown,
            Self::Microphone => Binding::Function(5),
            Self::Older => Binding::Function(6),
            Self::Leave => Binding::Function(7),
            Self::Voice => Binding::Function(9),
            Self::Files => Binding::Function(10),
            Self::Search => Binding::Function(3),
            Self::Polls => Binding::Function(12),
            Self::Refresh => Binding::Function(8),
            Self::Staff => Binding::ShiftF9,
            Self::Language => Binding::Function(1),
            Self::Server => Binding::Function(4),
            Self::Quit => Binding::Ctrl('c'),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Binding {
    Tab,
    Enter,
    PageUp,
    PageDown,
    Function(u8),
    ShiftF9,
    Ctrl(char),
    Alt(char),
}

impl Binding {
    pub fn from_event(key: KeyEvent) -> Option<Self> {
        match (key.code, key.modifiers) {
            (KeyCode::Tab | KeyCode::BackTab, KeyModifiers::NONE)
            | (KeyCode::BackTab, KeyModifiers::SHIFT) => Some(Self::Tab),
            (KeyCode::Enter, KeyModifiers::NONE) => Some(Self::Enter),
            (KeyCode::PageUp, KeyModifiers::NONE) => Some(Self::PageUp),
            (KeyCode::PageDown, KeyModifiers::NONE) => Some(Self::PageDown),
            (KeyCode::F(9), KeyModifiers::SHIFT) => Some(Self::ShiftF9),
            (KeyCode::F(number), KeyModifiers::NONE) => Some(Self::Function(number)),
            (KeyCode::Char(ch), KeyModifiers::CONTROL) => Some(Self::Ctrl(ch.to_ascii_lowercase())),
            (KeyCode::Char(ch), KeyModifiers::ALT) => Some(Self::Alt(ch.to_ascii_lowercase())),
            _ => None,
        }
    }

    fn allowed_for(self, action: Shortcut) -> bool {
        match self {
            Self::Function(number) => (1..=12).contains(&number) && number != 2,
            Self::ShiftF9 => action == Shortcut::Staff,
            Self::Ctrl('c') => action == Shortcut::Quit,
            // Many terminals emit the same byte for these combinations and editing keys.
            Self::Ctrl(ch) => ch.is_ascii_lowercase() && !matches!(ch, 'h' | 'i' | 'j' | 'm' | 'u'),
            Self::Alt(ch) => ch.is_ascii_lowercase(),
            _ => true,
        }
    }
}

impl fmt::Display for Binding {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tab => formatter.write_str("Tab"),
            Self::Enter => formatter.write_str("Enter"),
            Self::PageUp => formatter.write_str("PgUp"),
            Self::PageDown => formatter.write_str("PgDn"),
            Self::Function(number) => write!(formatter, "F{number}"),
            Self::ShiftF9 => formatter.write_str("Shift+F9"),
            Self::Ctrl(ch) => write!(formatter, "Ctrl+{}", ch.to_ascii_uppercase()),
            Self::Alt(ch) => write!(formatter, "Alt+{}", ch.to_ascii_uppercase()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Problem {
    Load,
    Save,
    Unsupported,
    Conflict(Shortcut),
    Saved,
}

pub(crate) struct Shortcuts {
    path: Option<PathBuf>,
    overrides: BTreeMap<Shortcut, Binding>,
    resolved: [Binding; Shortcut::ALL.len()],
    pub startup_notice: Option<Problem>,
}

impl Shortcuts {
    pub fn load() -> Self {
        Self::at(config_path("shortcuts.json"))
    }

    fn at(path: Option<PathBuf>) -> Self {
        let loaded = path.as_deref().map_or_else(
            || Err(io::Error::other("no user configuration directory")),
            load_file,
        );
        let (overrides, startup_notice) = match loaded {
            Ok(overrides) => (overrides, None),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (BTreeMap::new(), None),
            Err(_) => (BTreeMap::new(), Some(Problem::Load)),
        };
        let resolved = resolve_all(&overrides);
        Self {
            path,
            overrides,
            resolved,
            startup_notice,
        }
    }

    pub fn key(&self, action: Shortcut) -> Binding {
        self.resolved[action as usize]
    }

    pub fn action(&self, event: KeyEvent) -> Option<Shortcut> {
        let binding = Binding::from_event(event)?;
        self.resolved
            .iter()
            .position(|&resolved| resolved == binding)
            .map(|index| Shortcut::ALL[index])
    }

    pub fn assign(&mut self, action: Shortcut, key: Binding) -> Result<(), Problem> {
        if !key.allowed_for(action) {
            return Err(Problem::Unsupported);
        }
        if let Some(other) = Shortcut::ALL
            .into_iter()
            .find(|&other| other != action && self.key(other) == key)
        {
            return Err(Problem::Conflict(other));
        }
        let mut next = self.overrides.clone();
        if key == action.default_key() {
            next.remove(&action);
        } else {
            next.insert(action, key);
        }
        self.save(next)
    }

    pub fn reset(&mut self) -> Result<(), Problem> {
        self.save(BTreeMap::new())
    }

    fn save(&mut self, next: BTreeMap<Shortcut, Binding>) -> Result<(), Problem> {
        let path = self.path.as_deref().ok_or(Problem::Save)?;
        save_file(path, &next).map_err(|_| Problem::Save)?;
        self.resolved = resolve_all(&next);
        self.overrides = next;
        self.startup_notice = None;
        Ok(())
    }
}

fn resolve_all(overrides: &BTreeMap<Shortcut, Binding>) -> [Binding; Shortcut::ALL.len()] {
    Shortcut::ALL.map(|action| key(overrides, action))
}

fn key(overrides: &BTreeMap<Shortcut, Binding>, action: Shortcut) -> Binding {
    overrides
        .get(&action)
        .copied()
        .unwrap_or_else(|| match action {
            Shortcut::Voice => free_key(overrides, action, &[]),
            Shortcut::Files => {
                let voice = key(overrides, Shortcut::Voice);
                free_key(overrides, action, &[voice])
            }
            // A newer action gives way to all older ones, so their keys stay as they were.
            Shortcut::Search | Shortcut::Polls => {
                let others: Vec<_> = Shortcut::ALL
                    .into_iter()
                    .filter(|&other| other != action && other != Shortcut::Polls)
                    .map(|other| key(overrides, other))
                    .collect();
                free_key(overrides, action, &others)
            }
            _ => action.default_key(),
        })
}

/// Returns the default key of an action, or the next free one.
///
/// Saved preferences may already use the key of an action that is newer than they are.
/// `taken` holds the keys of other actions that the preferences may not list.
fn free_key(
    overrides: &BTreeMap<Shortcut, Binding>,
    action: Shortcut,
    taken: &[Binding],
) -> Binding {
    let default = action.default_key();
    std::iter::once(default)
        .chain((9..=12).map(Binding::Function))
        .chain(('a'..='z').map(Binding::Alt))
        .find(|key| !taken.contains(key) && !overrides.values().any(|used| used == key))
        .unwrap_or(default)
}

fn load_file(path: &Path) -> io::Result<BTreeMap<Shortcut, Binding>> {
    const MAX_BYTES: u64 = 16_384;
    let mut contents = Vec::new();
    fs::File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut contents)?;
    if contents.len() as u64 > MAX_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "shortcut preferences exceed size limit",
        ));
    }
    let overrides = serde_json::from_slice(&contents)?;
    let mut seen = HashSet::new();
    for action in Shortcut::ALL {
        let binding = key(&overrides, action);
        if !binding.allowed_for(action) || !seen.insert(binding) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid shortcut preferences",
            ));
        }
    }
    Ok(overrides)
}

pub(crate) fn save_file(path: &Path, contents: &impl Serialize) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("missing settings directory"))?;
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(&mut file, contents)?;
    file.write_all(b"\n")?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

pub(crate) fn config_path(file: &str) -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("yapper-terminal").join(file))
}

fn config_dir() -> Option<PathBuf> {
    let absolute = |name| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    #[cfg(target_os = "windows")]
    return absolute("APPDATA");

    #[cfg(target_os = "macos")]
    return absolute("HOME").map(|home| home.join("Library").join("Application Support"));

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    absolute("XDG_CONFIG_HOME").or_else(|| absolute("HOME").map(|home| home.join(".config")))
}

#[cfg(test)]
mod tests {
    use super::{Binding, Problem, Shortcut, Shortcuts};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    #[test]
    fn actions_are_listed_in_the_order_of_their_indexes() {
        for (index, action) in Shortcut::ALL.into_iter().enumerate() {
            assert_eq!(action as usize, index, "{action:?}");
        }
    }

    #[test]
    fn rebound_key_survives_reload_and_reset() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("profile").join("shortcuts.json");
        let mut shortcuts = Shortcuts::at(Some(path.clone()));
        assert_eq!(
            shortcuts.assign(Shortcut::Microphone, Binding::Function(11)),
            Ok(())
        );
        let mut reloaded = Shortcuts::at(Some(path.clone()));
        let event = |number| KeyEvent::new(KeyCode::F(number), KeyModifiers::NONE);
        assert_eq!(reloaded.action(event(11)), Some(Shortcut::Microphone));
        assert_eq!(reloaded.action(event(5)), None);
        reloaded.reset().unwrap();
        assert_eq!(
            Shortcuts::at(Some(path)).action(event(5)),
            Some(Shortcut::Microphone)
        );
    }

    #[test]
    fn invalid_assignments_and_failed_saves_preserve_bindings() {
        let mut shortcuts = Shortcuts::at(None);
        assert_eq!(
            shortcuts.assign(Shortcut::Microphone, Binding::Function(6)),
            Err(Problem::Conflict(Shortcut::Older))
        );
        assert_eq!(
            shortcuts.assign(Shortcut::Microphone, Binding::Function(2)),
            Err(Problem::Unsupported)
        );
        assert_eq!(
            shortcuts.assign(Shortcut::Microphone, Binding::Function(11)),
            Err(Problem::Save)
        );
        assert_eq!(shortcuts.key(Shortcut::Microphone), Binding::Function(5));
    }

    #[test]
    fn older_preferences_keep_a_key_that_voice_settings_now_use() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("shortcuts.json");
        std::fs::write(&path, br#"{"microphone":{"function":9}}"#).unwrap();
        let shortcuts = Shortcuts::at(Some(path));
        assert_eq!(shortcuts.startup_notice, None);
        assert_eq!(shortcuts.key(Shortcut::Microphone), Binding::Function(9));
        assert_eq!(shortcuts.key(Shortcut::Voice), Binding::Function(10));
        assert_eq!(shortcuts.key(Shortcut::Files), Binding::Function(11));
    }

    #[test]
    fn older_preferences_get_a_free_key_for_the_search() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("shortcuts.json");
        for (contents, voice, files, search) in [
            (r#"{"microphone":{"function":12}}"#, 9, 10, 3),
            (r#"{"microphone":{"function":3}}"#, 9, 10, 11),
            // Voice and files move first, and the search takes what they leave.
            (
                r#"{"microphone":{"function":3},"refresh":{"function":9}}"#,
                10,
                11,
                12,
            ),
        ] {
            std::fs::write(&path, contents).unwrap();
            let shortcuts = Shortcuts::at(Some(path.clone()));
            assert_eq!(shortcuts.startup_notice, None, "{contents}");
            for (action, number) in [
                (Shortcut::Voice, voice),
                (Shortcut::Files, files),
                (Shortcut::Search, search),
            ] {
                let key = shortcuts.key(action);
                assert_eq!(key, Binding::Function(number), "{contents} {action:?}");
            }
        }
    }

    #[test]
    fn older_preferences_get_a_free_key_for_polls() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("shortcuts.json");
        for (contents, key) in [
            ("{}", Binding::Function(12)),
            (r#"{"older":{"function":11}}"#, Binding::Function(12)),
            (r#"{"microphone":{"function":12}}"#, Binding::Function(11)),
            // The search already moved to F12, and it keeps that key.
            (
                r#"{"microphone":{"function":3},"refresh":{"function":9}}"#,
                Binding::Alt('a'),
            ),
        ] {
            std::fs::write(&path, contents).unwrap();
            let shortcuts = Shortcuts::at(Some(path.clone()));
            assert_eq!(shortcuts.startup_notice, None, "{contents}");
            assert_eq!(shortcuts.key(Shortcut::Polls), key, "{contents}");
        }
    }

    #[test]
    fn corrupt_or_conflicting_preferences_use_defaults() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("shortcuts.json");
        for contents in [b"{".as_slice(), br#"{"microphone":{"function":6}}"#] {
            std::fs::write(&path, contents).unwrap();
            let shortcuts = Shortcuts::at(Some(path.clone()));
            assert_eq!(shortcuts.startup_notice, Some(Problem::Load));
            assert_eq!(shortcuts.key(Shortcut::Microphone), Binding::Function(5));
            assert_eq!(std::fs::read(&path).unwrap(), contents);
        }
    }
}
