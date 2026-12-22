use super::Yapper;
use crate::server::events::Hint;
use gpui::{Context, Window};
use tokio::sync::mpsc;

impl Yapper {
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
                            cx.notify();
                        }
                        Hint::Catalog => app.catalog_refresh.notify_one(),
                        Hint::Chat(channel) => {
                            if app
                                .chat
                                .as_ref()
                                .is_some_and(|chat| chat.channel_id == channel)
                            {
                                app.chat_refresh.notify_one();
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
