use super::Yapper;
use crate::server::events::Hint;
use gpui::{Context, Window};
use tokio::sync::mpsc;

impl Yapper {
    pub(super) fn shows_channel(&self, channel: &str) -> bool {
        self.chat
            .as_ref()
            .is_some_and(|chat| chat.channel_id == channel)
    }

    /// Returns whether the participant is someone else than the user of this window.
    fn is_other(&self, participant: &str) -> bool {
        self.admission
            .as_ref()
            .is_some_and(|admission| admission.membership.participant.id != participant)
    }

    pub(super) fn watch_events(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self
            .admission
            .as_ref()
            .map(|admission| admission.session.clone())
        else {
            return;
        };
        let (send, mut receive) = mpsc::unbounded_channel();
        let wake = self.events_wake.clone();
        self.runtime
            .spawn(async move { session.watch_events(send, wake).await });
        self.events_connected = false;
        self.event_task = Some(cx.spawn_in(window, async move |this, cx| {
            while let Some(hint) = receive.recv().await {
                let removed = matches!(hint, Hint::Removed(_));
                if this
                    .update_in(cx, |app, window, cx| match hint {
                        Hint::Ready { .. } => {
                            app.events_connected = true;
                            app.chat_refresh.notify_one();
                            app.catalog_refresh.notify_one();
                            app.schedule_report(cx);
                            cx.notify();
                        }
                        Hint::Catalog => app.catalog_refresh.notify_one(),
                        Hint::Chat(channel) => {
                            if app.shows_channel(&channel) {
                                app.chat_refresh.notify_one();
                            } else if app.unread.contains(&channel) {
                                app.verify_unread(cx);
                            }
                        }
                        Hint::Message {
                            channel,
                            author,
                            sequence,
                            created,
                        } => {
                            let from_other = author.is_some_and(|author| app.is_other(&author));
                            if from_other {
                                if let Some(chat) = app.chat.as_mut().filter(|chat| {
                                    chat.channel_id == channel
                                        && chat.opened.is_some()
                                        && !chat.can_report_read()
                                }) {
                                    chat.newer_arrived = true;
                                    app.unread.announce(channel.clone(), sequence);
                                    cx.notify();
                                }
                                app.note_unseen(&channel, sequence, cx);
                            }
                            if app.shows_channel(&channel) {
                                if created.is_some_and(|created| app.show_created(*created)) {
                                    app.note_read(cx);
                                    cx.notify();
                                } else {
                                    app.chat_refresh.notify_one();
                                }
                            } else if from_other && app.unread.announce(channel, sequence) {
                                cx.notify();
                            }
                        }
                        Hint::Read { channel, sequence } => {
                            if app.unread.needs_confirmation(&channel) {
                                app.verify_unread(cx);
                            } else {
                                app.note_read_elsewhere(channel, sequence, cx);
                            }
                        }
                        Hint::Reconnecting => {
                            if app.events_connected {
                                app.events_connected = false;
                                // Start the shorter refresh interval now.
                                app.chat_refresh.notify_one();
                                app.catalog_refresh.notify_one();
                                cx.notify();
                            }
                        }
                        Hint::Removed(error) => {
                            if let Some(call) = &mut app.call {
                                call.leave();
                            }
                            app.switching_channel = None;
                            app.clear_session(window, cx);
                            app.error = Some(error);
                            cx.notify();
                        }
                    })
                    .is_err()
                    || removed
                {
                    return;
                }
            }
        }));
    }
}
