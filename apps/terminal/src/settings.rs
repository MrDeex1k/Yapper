use std::{fs, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    copy::Language,
    shortcuts::{config_path, save_file},
    voice,
};

/// The choices that the client remembers between runs.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    language: Option<Language>,
    server: Option<String>,
    voice: voice::Settings,
}

pub(crate) struct Settings {
    path: Option<PathBuf>,
    saved: Saved,
    pub language: Language,
}

impl Settings {
    /// Loads the saved choices. `language` replaces the saved language for this run.
    pub fn load(language: Option<Language>) -> Self {
        Self::at(config_path("settings.json"), language)
    }

    fn at(path: Option<PathBuf>, language: Option<Language>) -> Self {
        // Unreadable preferences only cost the user a few choices, so defaults are enough.
        let saved: Saved = path
            .as_deref()
            .and_then(|path| fs::read(path).ok())
            .and_then(|contents| serde_json::from_slice(&contents).ok())
            .unwrap_or_default();
        Self {
            path,
            language: language.or(saved.language).unwrap_or(Language::English),
            saved,
        }
    }

    /// Returns the origin of the server that the client opens at start.
    pub fn server(&self) -> Option<&str> {
        self.saved.server.as_deref()
    }

    pub fn switch_language(&mut self) {
        self.language.switch();
        self.saved.language = Some(self.language);
        self.save();
    }

    pub fn remember_server(&mut self, origin: String) {
        if self.saved.server.as_ref() != Some(&origin) {
            self.saved.server = Some(origin);
            self.save();
        }
    }

    pub fn forget_server(&mut self) {
        if self.saved.server.take().is_some() {
            self.save();
        }
    }

    pub fn voice(&self) -> &voice::Settings {
        &self.saved.voice
    }

    pub fn set_voice(&mut self, voice: voice::Settings) {
        if self.saved.voice != voice {
            self.saved.voice = voice;
            self.save();
        }
    }

    fn save(&self) {
        // The choices still apply to this run, so a failed write is not worth an interruption.
        if let Some(path) = &self.path {
            let _ = save_file(path, &self.saved);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_survive_a_restart() {
        let directory = tempfile::tempdir().unwrap();
        let path = Some(directory.path().join("profile").join("settings.json"));
        let mut settings = Settings::at(path.clone(), None);
        assert_eq!(settings.server(), None);
        assert_eq!(settings.language, Language::English);
        settings.switch_language();
        settings.remember_server("https://yapper.example".into());
        let voice = voice::Settings {
            microphone: Some(voice::Device {
                id: "usb".into(),
                name: "USB".into(),
            }),
            output: None,
            muted: ["ada".to_owned()].into(),
        };
        settings.set_voice(voice.clone());

        let mut restarted = Settings::at(path.clone(), None);
        assert_eq!(restarted.language, Language::Polish);
        assert_eq!(restarted.voice(), &voice);
        assert_eq!(restarted.server(), Some("https://yapper.example"));
        restarted.forget_server();
        assert_eq!(Settings::at(path, None).server(), None);
    }

    #[test]
    fn a_language_argument_applies_to_one_run() {
        let directory = tempfile::tempdir().unwrap();
        let path = Some(directory.path().join("settings.json"));
        let mut settings = Settings::at(path.clone(), Some(Language::Polish));
        settings.remember_server("https://yapper.example".into());
        assert_eq!(settings.language, Language::Polish);
        assert_eq!(Settings::at(path, None).language, Language::English);
    }

    #[test]
    fn corrupt_settings_use_defaults() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, "{").unwrap();
        let settings = Settings::at(Some(path), None);
        assert_eq!(settings.server(), None);
    }
}
