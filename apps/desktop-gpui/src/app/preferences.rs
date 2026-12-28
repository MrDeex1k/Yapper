use super::{global_key::GlobalKey, placement::Placement};
use crate::voice;
use serde::{Deserialize, Serialize};
use std::{env, fs, path::PathBuf};
use uuid::Uuid;

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct SavedServer {
    pub(super) address: String,
    pub(super) name: String,
}

#[derive(Default, Deserialize, Serialize)]
pub(super) struct Preferences {
    #[serde(default)]
    pub(super) language: Option<String>,
    #[serde(default)]
    pub(super) message_size: Option<u8>,
    #[serde(default)]
    pub(super) dense_chat: bool,
    #[serde(default)]
    pub(super) neutral_avatars: bool,
    #[serde(default)]
    pub(super) microphone_on_join: bool,
    /// Off until the user asks for it.
    #[serde(default)]
    pub(super) message_notifications: bool,
    #[serde(default)]
    pub(super) window: Option<Placement>,
    #[serde(default)]
    pub(super) push_to_talk: bool,
    /// Also works while another app is active. Off until the user chooses a key.
    #[serde(default)]
    pub(super) global_key: Option<GlobalKey>,
    #[serde(default)]
    pub(super) voice: voice::Settings,
    #[serde(default)]
    pub(super) servers: Vec<SavedServer>,
    /// The server to open at start. It is empty after the user chose to change the server.
    #[serde(default)]
    last_server: Option<String>,
}

impl Preferences {
    pub(super) const MESSAGE_SIZES: [u8; 5] = [12, 14, 16, 18, 20];

    pub(super) fn message_size(&self) -> u8 {
        self.message_size
            .filter(|size| Self::MESSAGE_SIZES.contains(size))
            .unwrap_or(14)
    }

    pub(super) fn load() -> Self {
        path()
            .and_then(|path| fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub(super) fn remember(&mut self, address: String, name: String) {
        self.servers.retain(|server| server.address != address);
        self.last_server = Some(address.clone());
        self.servers.insert(0, SavedServer { address, name });
        self.save();
    }

    pub(super) fn forget_last_server(&mut self) {
        self.last_server = Some(String::new());
        self.save();
    }

    /// Returns the server to open at start. Older preferences only listed the saved servers.
    pub(super) fn last_server(&self) -> Option<&str> {
        self.last_server
            .as_deref()
            .or_else(|| self.servers.first().map(|server| server.address.as_str()))
            .filter(|address| !address.is_empty())
    }

    pub(super) fn save(&self) {
        let Some(path) = path() else { return };
        let Some(directory) = path.parent() else {
            return;
        };
        let Ok(contents) = serde_json::to_vec(self) else {
            return;
        };
        if fs::create_dir_all(directory).is_err() {
            return;
        }
        let temporary = directory.join(format!("preferences-{}.tmp", Uuid::new_v4()));
        if fs::write(&temporary, contents).is_ok() && fs::rename(&temporary, path).is_err() {
            let _ = fs::remove_file(temporary);
        }
    }
}

fn path() -> Option<PathBuf> {
    let base = if cfg!(target_os = "windows") {
        env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
    }?;
    Some(base.join("Yapper").join("preferences.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_server_opens_until_the_user_changes_it() {
        let saved = |last: &str| -> Preferences {
            serde_json::from_str(&format!(
                r#"{{"servers":[{{"address":"https://a.example","name":"A"}}]{last}}}"#
            ))
            .expect("valid preferences")
        };
        assert_eq!(saved("").last_server(), Some("https://a.example"));
        assert_eq!(
            saved(r#","last_server":"https://b.example""#).last_server(),
            Some("https://b.example")
        );
        assert_eq!(saved(r#","last_server":"""#).last_server(), None);
        assert_eq!(Preferences::default().last_server(), None);
    }

    #[test]
    fn older_files_load_and_voice_choices_survive_a_restart() {
        let mut preferences: Preferences =
            serde_json::from_str(r#"{"servers":[]}"#).expect("a file from an older version");
        assert!(!preferences.push_to_talk);
        assert_eq!(preferences.global_key, None);
        assert!(!preferences.message_notifications);
        assert_eq!(preferences.window, None);
        assert_eq!(preferences.voice, voice::Settings::default());

        preferences.push_to_talk = true;
        preferences.global_key = Some(GlobalKey::F13);
        preferences.voice.muted.insert("ada".to_owned());
        preferences.voice.output = Some(voice::Device {
            id: "{speakers}".to_owned(),
            name: "Speakers".to_owned(),
        });
        let text = serde_json::to_string(&preferences).expect("preferences serialize");
        let restored: Preferences = serde_json::from_str(&text).expect("the saved file");
        assert!(restored.push_to_talk);
        assert_eq!(restored.global_key, Some(GlobalKey::F13));
        assert_eq!(restored.voice, preferences.voice);
    }
}
