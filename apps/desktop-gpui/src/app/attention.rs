//! Tells the user about new messages while they look at something else.

use super::Yapper;
use gpui::{Context, SystemNotification, Window};

/// Identifies the app to Windows, which keeps the notification settings of each app.
pub(super) const APP_ID: &str = "pl.yapper.gpui";
const NAME: &str = "Yapper";

/// The window title, which the taskbar shows too, counts the channels with new messages.
fn title(waiting: usize) -> String {
    if waiting == 0 {
        NAME.to_owned()
    } else {
        format!("({waiting}) {NAME}")
    }
}

impl Yapper {
    pub(super) fn watch_attention(window: &mut Window, cx: &mut Context<Self>) {
        cx.set_app_identity(APP_ID, NAME);
        window.set_window_title(NAME);

        let app = cx.weak_entity();
        let handle = window.window_handle();
        cx.on_system_notification_response(move |response, cx| {
            // The window can be closed by now, and then there is nothing to open.
            let _ = handle.update(cx, |_, window, cx| {
                window.activate_window();
                let _ = app.update(cx, |app, cx| {
                    app.open_announced(response.tag.as_ref(), window, cx);
                });
            });
        });

        cx.observe_in(&cx.entity(), window, |app, _, window, _| {
            let waiting = app.unread.channels().count() + usize::from(app.missed);
            if app.titled != waiting {
                app.titled = waiting;
                window.set_window_title(&title(waiting));
            }
        })
        .detach();
    }

    fn open_announced(&mut self, channel: &str, window: &mut Window, cx: &mut Context<Self>) {
        let exists = self.admission.as_ref().is_some_and(|admission| {
            let mut channels = admission.membership.channels.iter();
            channels.any(|known| known.id == channel)
        });
        if exists {
            self.select_text(channel.to_owned(), window, cx);
        }
    }

    /// Handles a message from someone else that arrived while the window was in the background.
    ///
    /// Each channel has one notification, and a newer one replaces it. The text stays in the app.
    /// Linux is the exception: GPUI cannot replace or withdraw a notification there, so it expires.
    pub(super) fn note_unseen(&mut self, channel: &str, cx: &mut Context<Self>) {
        if self.window_active {
            return;
        }
        if self.shows_channel(channel) {
            self.missed = true;
            cx.notify();
        }
        if !self.preferences.message_notifications {
            return;
        }
        let name = self.admission.as_ref().and_then(|admission| {
            let mut channels = admission.membership.channels.iter();
            channels.find(|known| known.id == channel)
        });
        let Some(name) = name.map(|channel| format!("# {}", channel.name)) else {
            return;
        };
        cx.show_system_notification(SystemNotification {
            tag: channel.to_owned().into(),
            title: name.into(),
            body: self.language.copy().new_message.into(),
            actions: Vec::new(),
        });
    }

    /// Withdraws what the user no longer needs after they return to the open channel.
    pub(super) fn note_seen(&mut self, cx: &mut Context<Self>) {
        self.missed = false;
        if let Some(chat) = &self.chat {
            cx.dismiss_system_notification(&chat.channel_id).detach();
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_counts_only_waiting_channels() {
        assert_eq!(title(0), "Yapper");
        assert_eq!(title(3), "(3) Yapper");
    }
}
