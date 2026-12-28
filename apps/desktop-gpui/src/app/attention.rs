//! Tells the user about new messages while they look at something else.

use super::Yapper;
use gpui::{App, Context, FutureExt, SystemNotification, Task, Window};
use std::{cell::RefCell, collections::HashSet, mem, rc::Rc, time::Duration};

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

/// The channels with a notification from this run, shared with the code that quits the app.
#[derive(Clone, Default)]
pub(super) struct Announced(Rc<RefCell<HashSet<String>>>);

impl Announced {
    fn show(&self, channel: &str, title: String, body: &'static str, cx: &App) {
        self.0.borrow_mut().insert(channel.to_owned());
        cx.show_system_notification(SystemNotification {
            tag: channel.to_owned().into(),
            title: title.into(),
            body: body.into(),
            actions: Vec::new(),
        });
    }

    pub(super) fn withdraw(&self, channel: &str, cx: &App) {
        if self.0.borrow_mut().remove(channel) {
            cx.dismiss_system_notification(channel).detach();
        }
    }

    pub(super) fn withdraw_all(&self, cx: &App) -> Task<()> {
        let withdrawals: Vec<Task<()>> = mem::take(&mut *self.0.borrow_mut())
            .iter()
            .map(|channel| cx.dismiss_system_notification(channel))
            .collect();
        cx.foreground_executor().spawn(async move {
            for withdrawal in withdrawals {
                withdrawal.await;
            }
        })
    }
}

/// How long a closed app may stay to withdraw its notifications.
const EXIT_LIMIT: Duration = Duration::from_secs(1);

/// Quits after the last window closes and its notifications are gone.
///
/// Windows withdraws them on the main thread, which does no such work once the app is quitting.
pub(super) fn quit_after_last_window(announced: Announced, cx: &App) {
    cx.on_window_closed(move |cx, _| {
        if !cx.windows().is_empty() {
            return;
        }
        let withdrawal = announced
            .withdraw_all(cx)
            .with_timeout(EXIT_LIMIT, cx.background_executor());
        cx.spawn(async move |cx| {
            let _ = withdrawal.await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    })
    .detach();
}

/// How often Windows is asked which app is in front.
#[cfg(target_os = "windows")]
const FOREGROUND_CHECK: Duration = Duration::from_secs(1);

/// Returns whether the user can see and use the window now.
pub(super) fn is_in_use(window: &Window) -> bool {
    window.is_window_active() && is_foreground_app()
}

/// A window that opens on a locked Windows desktop is active, but the lock screen is in front.
#[cfg(target_os = "windows")]
fn is_foreground_app() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };

    let mut process = 0;
    // SAFETY: Both calls accept any window handle, also null or a closed one, and the pointer is
    // valid for the call.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &raw mut process) };
    process == std::process::id()
}

#[cfg(not(target_os = "windows"))]
fn is_foreground_app() -> bool {
    true
}

impl Yapper {
    pub(super) fn watch_activity(window: &mut Window, cx: &mut Context<Self>) {
        cx.observe_window_activation(window, Self::update_activity)
            .detach();

        // Locking and unlocking the screen does not always change the active window.
        #[cfg(target_os = "windows")]
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(FOREGROUND_CHECK).await;
                if this.update_in(cx, Self::update_activity).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn update_activity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = is_in_use(window);
        if !active {
            // Also without a change: Windows can report the app in front late, after a key press.
            self.release_push_to_talk(cx);
        }
        if self.window_active == active {
            return;
        }
        self.window_active = active;
        if active {
            self.events_wake.notify_one();
            self.schedule_report(cx);
            self.note_seen(cx);
        }
    }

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
            let waiting = app.unread.channels().count() + usize::from(app.missed.is_some());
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
    pub(super) fn note_unseen(
        &mut self,
        channel: &str,
        sequence: Option<i64>,
        cx: &mut Context<Self>,
    ) {
        if self.window_active {
            return;
        }
        if self.shows_channel(channel) && self.chat.as_ref().is_some_and(Chat::can_report_read) {
            // Any later read covers a message without a known position.
            self.missed = self.missed.max(Some(sequence.unwrap_or_default()));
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
        self.announced
            .show(channel, name, self.language.copy().new_message, cx);
    }

    /// Withdraws what the user has already read on another device.
    pub(super) fn note_read_elsewhere(
        &mut self,
        channel: String,
        sequence: i64,
        cx: &mut Context<Self>,
    ) {
        let read =
            if self.shows_channel(&channel) && self.chat.as_ref().is_some_and(Chat::can_report_read)
            {
                self.missed.take_if(|missed| *missed <= sequence).is_some()
            } else {
                self.unread.read_elsewhere(channel.clone(), sequence)
            };
        if read {
            self.announced.withdraw(&channel, cx);
            cx.notify();
        }
    }

    /// Withdraws what the user no longer needs after they return to the open channel.
    pub(super) fn note_seen(&mut self, cx: &mut Context<Self>) {
        if self
            .chat
            .as_ref()
            .is_some_and(|chat| !chat.can_report_read())
        {
            return;
        }
        self.missed = None;
        if let Some(chat) = &self.chat {
            self.announced.withdraw(&chat.channel_id, cx);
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
