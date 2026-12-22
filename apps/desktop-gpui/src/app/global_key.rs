//! Push-to-talk with a key that works while another app is active.

use super::{Yapper, push_to_talk::MicrophoneMode};
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{Code, HotKey, Modifiers},
};
use gpui::{App, Context};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum GlobalKey {
    ControlShiftSpace,
    ControlAltSpace,
    F13,
}

impl GlobalKey {
    /// The keys to choose from.
    ///
    /// Windows reports the right Alt key of many layouts, the Polish one too, as Ctrl+Alt. That
    /// combination would take the no-break space from other apps there.
    pub(super) const ALL: &[Self] = if cfg!(target_os = "windows") {
        &[Self::ControlShiftSpace, Self::F13]
    } else {
        &[Self::ControlShiftSpace, Self::ControlAltSpace, Self::F13]
    };

    pub(super) fn label(self, space: &str) -> String {
        match self {
            Self::ControlShiftSpace => format!("Ctrl+Shift+{space}"),
            Self::ControlAltSpace => format!("Ctrl+Alt+{space}"),
            Self::F13 => "F13".to_owned(),
        }
    }

    fn hot_key(self) -> HotKey {
        match self {
            Self::ControlShiftSpace => {
                HotKey::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::Space)
            }
            Self::ControlAltSpace => {
                HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::Space)
            }
            Self::F13 => HotKey::new(None, Code::F13),
        }
    }
}

/// Wayland has no way to take a key from other apps, so the choice stays hidden there.
pub(super) fn is_supported(cx: &App) -> bool {
    cfg!(target_os = "windows") || cx.compositor_name() == "X11"
}

/// Takes the key from other apps until it is dropped.
pub(super) struct Listener {
    key: GlobalKey,
    /// `None` when the system or another app keeps the key.
    registration: Option<Registration>,
}

struct Registration {
    manager: GlobalHotKeyManager,
    hot_key: HotKey,
}

impl Listener {
    /// Call it on the main thread. Windows delivers the key to the thread that asked for it.
    fn new(key: GlobalKey) -> Self {
        let hot_key = key.hot_key();
        let registration = GlobalHotKeyManager::new().ok().and_then(|manager| {
            manager.register(hot_key).ok()?;
            Some(Registration { manager, hot_key })
        });
        Self { key, registration }
    }

    fn hears(&self, id: u32) -> bool {
        self.registration
            .as_ref()
            .is_some_and(|registration| registration.hot_key.id() == id)
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        let _ = self.manager.unregister(self.hot_key);
    }
}

impl Yapper {
    pub(super) fn watch_global_key(cx: &mut Context<Self>) {
        if !is_supported(cx) {
            return;
        }
        let (sender, mut events) = mpsc::unbounded_channel();
        GlobalHotKeyEvent::set_event_handler(Some(move |event| {
            let _ = sender.send(event);
        }));
        cx.spawn(async move |app, cx| {
            while let Some(event) = events.recv().await {
                if app
                    .update(cx, |app, cx| app.on_global_key(event, cx))
                    .is_err()
                {
                    return;
                }
            }
        })
        .detach();

        cx.observe(&cx.entity(), |app, _, _| {
            let wanted = app.wanted_global_key();
            if app.global_key.as_ref().map(|listener| listener.key) != wanted {
                // Release the earlier key before asking for the next one.
                app.global_key = None;
                app.global_key = wanted.map(Listener::new);
            }
        })
        .detach();
    }

    /// The key to listen for now. Outside a call the key belongs to other apps.
    fn wanted_global_key(&self) -> Option<GlobalKey> {
        let can_speak = self.call.as_ref().is_some_and(|call| call.can_speak());
        self.preferences.global_key.filter(|key| {
            can_speak && self.microphone_mode.is_push_to_talk() && GlobalKey::ALL.contains(key)
        })
    }

    /// Another app or the system keeps the chosen key.
    pub(super) fn global_key_is_taken(&self) -> bool {
        self.global_key
            .as_ref()
            .is_some_and(|listener| listener.registration.is_none())
    }

    /// Choosing the current key again turns it off.
    pub(super) fn toggle_global_key(&mut self, key: GlobalKey, cx: &mut Context<Self>) {
        self.preferences.global_key = (self.preferences.global_key != Some(key)).then_some(key);
        self.preferences.save();
        self.release_global_key(cx);
        cx.notify();
    }

    fn on_global_key(&mut self, event: GlobalHotKeyEvent, cx: &mut Context<Self>) {
        if !self
            .global_key
            .as_ref()
            .is_some_and(|listener| listener.hears(event.id))
        {
            return;
        }
        match event.state {
            HotKeyState::Pressed => {
                if self.microphone_mode.is_push_to_talk()
                    && let Some(call) = self.call.as_mut().filter(|call| call.can_speak())
                {
                    self.microphone_mode = MicrophoneMode::PushToTalkGlobalKeyHeld;
                    call.set_microphone_intent(true);
                    cx.notify();
                }
            }
            HotKeyState::Released => self.release_global_key(cx),
        }
    }

    fn release_global_key(&mut self, cx: &mut Context<Self>) {
        if self.microphone_mode == MicrophoneMode::PushToTalkGlobalKeyHeld {
            self.release_held_key(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_has_its_own_name_and_registration() {
        for (index, key) in GlobalKey::ALL.iter().enumerate() {
            for other in &GlobalKey::ALL[index + 1..] {
                assert_ne!(key.label("Space"), other.label("Space"));
                assert_ne!(key.hot_key().id(), other.hot_key().id());
            }
        }
    }
}
