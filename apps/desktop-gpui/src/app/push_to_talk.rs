use super::{Call, CallState, Yapper, preferences::Preferences};
use gpui::{Context, Focusable, KeyDownEvent, KeyUpEvent, Modifiers, Window};
use gpui_component::WindowExt;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MicrophoneMode {
    Manual,
    PushToTalk,
    PushToTalkKeyHeld,
    /// The key that works in other apps. Losing the focus does not release it.
    PushToTalkGlobalKeyHeld,
}

impl MicrophoneMode {
    pub(super) fn saved(preferences: &Preferences) -> Self {
        if preferences.push_to_talk {
            Self::PushToTalk
        } else {
            Self::Manual
        }
    }

    pub(super) fn is_push_to_talk(self) -> bool {
        self != Self::Manual
    }

    pub(super) fn release_key(&mut self) -> bool {
        if !matches!(
            self,
            Self::PushToTalkKeyHeld | Self::PushToTalkGlobalKeyHeld
        ) {
            return false;
        }
        *self = Self::PushToTalk;
        true
    }
}

impl Call {
    pub(super) fn can_speak(&self) -> bool {
        self.state == CallState::Connected && self.can_publish && !self.deafened
    }
}

impl Yapper {
    pub(super) fn toggle_push_to_talk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.microphone_mode = if self.microphone_mode.is_push_to_talk() {
            MicrophoneMode::Manual
        } else {
            MicrophoneMode::PushToTalk
        };
        self.preferences.push_to_talk = self.microphone_mode.is_push_to_talk();
        self.preferences.save();
        if let Some(call) = &mut self.call {
            call.set_microphone_intent(false);
        }
        window.focus(&self.workspace_focus, cx);
        cx.notify();
    }

    pub(super) fn toggle_microphone(&mut self, cx: &mut Context<Self>) {
        if self.microphone_mode == MicrophoneMode::Manual
            && let Some(call) = self.call.as_ref().filter(|call| call.can_speak())
        {
            call.microphone_intent.send_modify(|wanted| {
                *wanted = (*wanted != Some(call.connection)).then_some(call.connection);
            });
            cx.notify();
        }
    }

    pub(super) fn key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.search_key(event, window, cx)
            || self.poll_form_key(event, window, cx)
            || self.message_action_key(event, window, cx)
        {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        let key = &event.keystroke;
        if key.key != "space" || !self.microphone_mode.is_push_to_talk() {
            return;
        }
        if self.microphone_mode == MicrophoneMode::PushToTalkKeyHeld {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if self.microphone_mode == MicrophoneMode::PushToTalkGlobalKeyHeld
            || event.is_held
            || key.modifiers != Modifiers::default()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || self.message_input.focus_handle(cx).is_focused(window)
            || self.search.open
            || self
                .chat
                .as_ref()
                .is_some_and(|chat| chat.poll_form.is_some())
            || self.staff_search.focus_handle(cx).is_focused(window)
        {
            return;
        }
        if let Some(call) = self.call.as_mut().filter(|call| call.can_speak()) {
            self.microphone_mode = MicrophoneMode::PushToTalkKeyHeld;
            call.set_microphone_intent(true);
            cx.stop_propagation();
            window.prevent_default();
        }
    }

    pub(super) fn key_up(
        &mut self,
        event: &KeyUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "space"
            && self.microphone_mode == MicrophoneMode::PushToTalkKeyHeld
        {
            self.release_push_to_talk(cx);
            cx.stop_propagation();
            window.prevent_default();
        }
    }

    /// Releases Space when it would type or the window loses the focus.
    pub(super) fn release_push_to_talk(&mut self, cx: &mut Context<Self>) {
        if self.microphone_mode == MicrophoneMode::PushToTalkKeyHeld {
            self.release_held_key(cx);
        }
    }

    pub(super) fn release_held_key(&mut self, cx: &mut Context<Self>) {
        if self.microphone_mode.release_key() {
            if let Some(call) = &mut self.call {
                call.set_microphone_intent(false);
            }
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::MicrophoneMode;

    #[test]
    fn either_held_key_returns_to_silence_once() {
        for mut mode in [
            MicrophoneMode::PushToTalkKeyHeld,
            MicrophoneMode::PushToTalkGlobalKeyHeld,
        ] {
            assert!(mode.release_key());
            assert!(mode == MicrophoneMode::PushToTalk);
            assert!(!mode.release_key());
        }
    }
}
