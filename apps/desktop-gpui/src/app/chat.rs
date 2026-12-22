use super::Yapper;
use crate::server::{Failure, Message, MessageChange, Timeline};
use gpui::{Context, ScrollHandle, Window, px};
use std::collections::HashMap;
use std::time::Duration;
use tokio::task::JoinHandle;
use uuid::Uuid;
use yapper_event_policy::{CONTROL_INTERVAL, FALLBACK_INTERVAL};

pub(super) const MAX_MESSAGE_LENGTH: usize = 2000;

pub(super) struct Chat {
    pub(super) channel_id: String,
    pub(super) generation: Uuid,
    pub(super) messages: Option<Vec<Message>>,
    pub(super) error: Option<Failure>,
    pub(super) send_error: Option<Failure>,
    pub(super) action_error: Option<Failure>,
    pub(super) sending: bool,
    pub(super) scroll: ScrollHandle,
    pub(super) before: i64,
    pub(super) loading_older: bool,
    pub(super) edit: Option<Edit>,
    pub(super) delete_confirmation: Option<String>,
    revision: Option<i64>,
    retry: Option<(String, Uuid)>,
    draft: String,
}

pub(super) struct Edit {
    pub(super) id: String,
    revision: i64,
    draft: String,
}

enum Submission {
    Send(Uuid),
    Edit { message_id: String, revision: i64 },
}

enum HistoryRead {
    Page(i64, Timeline),
    Changes(Vec<MessageChange>),
}

impl Chat {
    fn new(channel_id: String) -> Self {
        Self {
            channel_id,
            generation: Uuid::new_v4(),
            messages: None,
            error: None,
            send_error: None,
            action_error: None,
            sending: false,
            scroll: ScrollHandle::new(),
            before: 0,
            loading_older: false,
            edit: None,
            delete_confirmation: None,
            revision: None,
            retry: None,
            draft: String::new(),
        }
    }

    fn begin_submission(&mut self, body: &str) -> Submission {
        self.sending = true;
        self.send_error = None;
        if let Some(edit) = &self.edit {
            return Submission::Edit {
                message_id: edit.id.clone(),
                revision: edit.revision,
            };
        }

        let request_id = self
            .retry
            .as_ref()
            .filter(|(previous, _)| previous == body)
            .map_or_else(Uuid::new_v4, |(_, id)| *id);
        self.retry = Some((body.to_owned(), request_id));
        Submission::Send(request_id)
    }

    fn finish_submission(
        &mut self,
        result: Result<(), Failure>,
        input_matches_submission: bool,
    ) -> Option<String> {
        self.sending = false;
        if let Err(error) = result {
            self.send_error = Some(error);
            return None;
        }

        if let Some(edit) = self.edit.take() {
            return Some(edit.draft);
        }

        self.retry = None;
        input_matches_submission.then(String::new)
    }

    /// Shows a sent message before the live update delivers it.
    ///
    /// The known revision stays, because earlier changes by others may still be on their way.
    /// Returns whether the loaded history now reflects the message.
    fn show_sent(&mut self, message: Message) -> bool {
        let (Some(messages), Some(revision)) = (&mut self.messages, self.revision) else {
            return false;
        };
        if message.revision > revision && message.sequence >= self.before {
            upsert(messages, message);
            messages.sort_unstable_by_key(|message| message.sequence);
            self.scroll.scroll_to_bottom();
        }
        true
    }

    fn apply(&mut self, update: HistoryRead) -> bool {
        if self.messages.is_none() {
            self.scroll.scroll_to_bottom();
        }
        let messages = self.messages.get_or_insert_with(Vec::new);
        let mut read_more = false;
        match update {
            HistoryRead::Page(cursor, page) => {
                if cursor == 0 {
                    self.revision = Some(page.revision);
                } else {
                    self.loading_older = false;
                }
                self.before = page.before;
                for message in page.messages {
                    upsert(messages, message);
                }
            }
            HistoryRead::Changes(changes) => {
                read_more = changes.len() == 100;
                if self.scroll.max_offset().y + self.scroll.offset().y < px(32.)
                    && !changes.is_empty()
                {
                    self.scroll.scroll_to_bottom();
                }
                for change in changes {
                    self.revision = Some(change.revision);
                    match change.message {
                        None => messages.retain(|message| message.id != change.id),
                        Some(message) if message.sequence >= self.before => {
                            upsert(messages, message)
                        }
                        Some(_) => {}
                    }
                }
            }
        }
        messages.sort_unstable_by_key(|message| message.sequence);
        read_more
    }
}

fn record_chat_action_result(
    active_chat: Option<&mut Chat>,
    inactive_chats: &mut HashMap<String, Chat>,
    channel_id: &str,
    generation: Uuid,
    result: Result<(), Failure>,
) -> bool {
    if let Some(chat) = active_chat.filter(|chat| chat.generation == generation) {
        if let Err(error) = result {
            chat.action_error = Some(error);
        }
        return true;
    }
    if let Err(error) = result
        && let Some(chat) = inactive_chats
            .get_mut(channel_id)
            .filter(|chat| chat.generation == generation)
    {
        chat.action_error = Some(error);
    }
    false
}

fn upsert(messages: &mut Vec<Message>, next: Message) {
    if let Some(current) = messages.iter_mut().find(|message| message.id == next.id) {
        if current.revision < next.revision {
            *current = next;
        }
    } else {
        messages.push(next);
    }
}

impl Yapper {
    pub(super) fn open_default_text(&mut self, cx: &mut Context<Self>) {
        if self.chat.is_some() {
            return;
        }
        if let Some(id) = self
            .admission
            .as_ref()
            .and_then(|admission| {
                admission
                    .membership
                    .channels
                    .iter()
                    .find(|channel| channel.kind == "text" && !channel.archived)
                    .or_else(|| {
                        admission
                            .membership
                            .channels
                            .iter()
                            .find(|channel| channel.kind == "text")
                    })
            })
            .map(|channel| channel.id.clone())
        {
            self.open_text(id, cx);
        }
    }

    pub(super) fn select_text(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.channels_open = false;
        window.focus(&self.workspace_focus, cx);
        if self.chat.as_ref().is_some_and(|chat| chat.channel_id == id) {
            cx.notify();
            return;
        }
        if let Some(mut chat) = self.chat.take() {
            chat.draft = self.message_input.read(cx).value().to_string();
            chat.delete_confirmation = None;
            self.inactive_chats.insert(chat.channel_id.clone(), chat);
        }
        self.open_text(id, cx);
        if let Some(chat) = &self.chat {
            self.message_input.update(cx, |input, cx| {
                input.set_value(chat.draft.clone(), window, cx);
            });
        }
    }

    fn open_text(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(admission) = &self.admission else {
            return;
        };
        let session = admission.session.clone();
        let chat = self
            .inactive_chats
            .remove(&id)
            .unwrap_or_else(|| Chat::new(id.clone()));
        let generation = chat.generation;
        self.chat = Some(chat);

        let refresh = self.chat_refresh.clone();
        let runtime = self.runtime.clone();
        // One authoritative fetch at a time avoids a stale response overwriting fresher history.
        self.chat_task = Some(cx.spawn(async move |this, cx| {
            while let Some((older, revision)) = this.update(cx, |app, _| {
                    app.chat.as_ref().filter(|chat| chat.generation == generation).map(|chat| (
                        if chat.loading_older { chat.before } else { 0 },
                        chat.revision
                    ))
                }).ok().flatten() {
                let session = session.clone();
                let channel_id = id.clone();
                let result = runtime
                    .spawn(async move {
                        if older != 0 || revision.is_none() {
                            session.timeline(&channel_id, older).await.map(|page| HistoryRead::Page(older, page))
                        } else if let Some(revision) = revision {
                            session.changes(&channel_id, revision).await.map(HistoryRead::Changes)
                        } else {
                            unreachable!("a timeline without a revision requests the first page")
                        }
                    })
                    .await
                    .unwrap_or(Err(Failure::Network));
                let next = this
                    .update(cx, |app, cx| {
                        let chat = app
                            .chat
                            .as_mut()
                            .filter(|chat| chat.generation == generation)?;
                        match result {
                            Ok(update) => {
                                let changed = !matches!(&update, HistoryRead::Changes(changes) if changes.is_empty());
                                let more = chat.apply(update);
                                if chat.error.take().is_some() || changed { cx.notify(); }
                                Some((more, app.refresh_interval()))
                            }
                            Err(error) => {
                                chat.error = Some(error);
                                if older != 0 { chat.loading_older = false; }
                                cx.notify();
                                Some((false, FALLBACK_INTERVAL))
                            }
                        }
                    })
                    .ok().flatten();
                let Some((read_more, interval)) = next else { break; };
                if read_more { continue; }
                let refreshed = refresh.notified();
                let timer = cx.background_executor().timer(interval);
                tokio::select! {
                    () = refreshed => {}
                    () = timer => {}
                }
            }
        }));
        cx.notify();
    }

    pub(super) fn load_older(&mut self, cx: &mut Context<Self>) {
        if let Some(chat) = self
            .chat
            .as_mut()
            .filter(|chat| chat.before != 0 && !chat.loading_older)
        {
            chat.loading_older = true;
            self.chat_refresh.notify_one();
            cx.notify();
        }
    }

    pub(super) fn edit_message(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = &mut self.chat else {
            return;
        };
        if chat.sending {
            return;
        }
        let Some(message) = chat
            .messages
            .as_ref()
            .and_then(|messages| messages.iter().find(|message| message.id == id))
        else {
            return;
        };
        let draft = chat.edit.take().map_or_else(
            || self.message_input.read(cx).value().to_string(),
            |edit| edit.draft,
        );
        chat.delete_confirmation = None;
        chat.send_error = None;
        chat.edit = Some(Edit {
            id: id.to_owned(),
            revision: message.revision,
            draft,
        });
        self.message_input.update(cx, |input, cx| {
            input.set_value(message.body.clone(), window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(edit) = self
            .chat
            .as_mut()
            .filter(|chat| !chat.sending)
            .and_then(|chat| chat.edit.take())
        {
            self.message_input
                .update(cx, |input, cx| input.set_value(edit.draft, window, cx));
            window.focus(&self.workspace_focus, cx);
            cx.notify();
        }
    }

    pub(super) fn confirm_message_delete(&mut self, message_id: &str, cx: &mut Context<Self>) {
        let Some(chat) = &mut self.chat else { return };
        if chat.delete_confirmation.as_deref() == Some(message_id) {
            chat.delete_confirmation = None;
            self.delete_message(message_id.to_owned(), cx);
            cx.notify();
        }
    }

    fn delete_message(&self, message_id: String, cx: &mut Context<Self>) {
        let (Some(chat), Some(admission)) = (&self.chat, &self.admission) else {
            return;
        };
        let session = admission.session.clone();
        let channel_id = chat.channel_id.clone();
        let request = self
            .runtime
            .spawn(async move { session.delete_message(&channel_id, &message_id).await });
        Self::track_chat_action(chat, request, cx);
    }

    pub(super) fn moderate_participant(
        &self,
        participant_id: String,
        action: &'static str,
        cx: &mut Context<Self>,
    ) {
        let (Some(chat), Some(admission)) = (&self.chat, &self.admission) else {
            return;
        };
        let session = admission.session.clone();
        let request = self
            .runtime
            .spawn(async move { session.moderate_participant(&participant_id, action).await });
        Self::track_chat_action(chat, request, cx);
    }

    fn track_chat_action(
        chat: &Chat,
        request: JoinHandle<Result<(), Failure>>,
        cx: &mut Context<Self>,
    ) {
        let channel_id = chat.channel_id.clone();
        let generation = chat.generation;
        cx.spawn(async move |this, cx| {
            let result = request.await.unwrap_or(Err(Failure::Network));
            let _ = this.update(cx, |app, cx| {
                if record_chat_action_result(
                    app.chat.as_mut(),
                    &mut app.inactive_chats,
                    &channel_id,
                    generation,
                    result,
                ) {
                    app.chat_refresh.notify_one();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn refresh_catalog(&mut self, cx: &mut Context<Self>) {
        let Some(admission) = &self.admission else {
            return;
        };
        let session = admission.session.clone();
        let runtime = self.runtime.clone();
        let refresh = self.catalog_refresh.clone();
        self.catalog_task = Some(cx.spawn(async move |this, cx| {
            let mut interval = FALLBACK_INTERVAL;
            loop {
                let timer = cx.background_executor().timer(interval);
                tokio::select! {
                    () = timer => {}
                    () = refresh.notified() => {}
                }
                let session = session.clone();
                let Ok(Ok(membership)) = runtime
                    .spawn(async move { session.membership().await })
                    .await
                else {
                    interval = FALLBACK_INTERVAL;
                    continue;
                };
                let updated = this.update(cx, |app, cx| {
                    if let Some(admission) = &mut app.admission
                        && admission.membership != membership
                    {
                        admission.membership = membership;
                        app.open_default_text(cx);
                        cx.notify();
                    }
                    app.refresh_interval()
                });
                let Ok(next) = updated else { break };
                interval = next;
            }
        }));
    }

    /// Live updates make regular refreshes a mere control.
    fn refresh_interval(&self) -> Duration {
        if self.events_connected {
            CONTROL_INTERVAL
        } else {
            FALLBACK_INTERVAL
        }
    }

    pub(super) fn send_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(chat), Some(admission)) = (&mut self.chat, &self.admission) else {
            return;
        };
        let writable = admission
            .membership
            .channels
            .iter()
            .any(|channel| channel.id == chat.channel_id && !channel.archived);
        let body = self.message_input.read(cx).value().trim().to_string();
        if chat.sending || !writable || body.is_empty() || body.chars().count() > MAX_MESSAGE_LENGTH
        {
            return;
        }
        let submission = chat.begin_submission(&body);
        let session = admission.session.clone();
        let channel = chat.channel_id.clone();
        let generation = chat.generation;
        let origin = channel.clone();
        let submitted = body.clone();
        let request = self.runtime.spawn(async move {
            match submission {
                Submission::Send(request_id) => session
                    .send_message(&channel, &body, request_id)
                    .await
                    .map(Some),
                Submission::Edit {
                    message_id,
                    revision,
                } => session
                    .edit_message(&channel, &message_id, &body, revision)
                    .await
                    .map(|()| None),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = request.await.unwrap_or(Err(Failure::Network));
            let _ = this.update_in(cx, |app, window, cx| {
                let is_current = app
                    .chat
                    .as_ref()
                    .is_some_and(|chat| chat.generation == generation);
                let chat = if is_current {
                    app.chat.as_mut()
                } else {
                    app.inactive_chats
                        .get_mut(&origin)
                        .filter(|chat| chat.generation == generation)
                };
                let Some(chat) = chat else { return };
                let input_matches_submission = if is_current {
                    app.message_input.read(cx).value().trim() == submitted
                } else {
                    chat.draft.trim() == submitted
                };
                let (result, sent) = match result {
                    Ok(sent) => (Ok(()), sent),
                    Err(error) => (Err(error), None),
                };
                let draft = chat.finish_submission(result, input_matches_submission);
                let shown = sent.is_some_and(|message| chat.show_sent(message));
                if let Some(draft) = draft {
                    if is_current {
                        app.message_input
                            .update(cx, |input, cx| input.set_value(draft, window, cx));
                    } else {
                        chat.draft = draft;
                    }
                }
                if is_current && result.is_ok() && !(shown && app.events_connected) {
                    app.chat_refresh.notify_one();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_does_not_replace_an_uncertain_send_retry() {
        let mut chat = Chat::new("general".to_owned());
        let Submission::Send(original_request_id) = chat.begin_submission("unsent draft") else {
            panic!("expected an ordinary send");
        };
        assert_eq!(chat.finish_submission(Err(Failure::Network), true), None);

        chat.edit = Some(Edit {
            id: "message-to-edit".to_owned(),
            revision: 5,
            draft: "unsent draft".to_owned(),
        });
        assert!(matches!(
            chat.begin_submission("edited body"),
            Submission::Edit { message_id, revision: 5 } if message_id == "message-to-edit"
        ));
        assert_eq!(chat.finish_submission(Err(Failure::Network), true), None);
        assert!(chat.edit.is_some());
        assert_eq!(chat.send_error, Some(Failure::Network));

        assert!(matches!(
            chat.begin_submission("edited body"),
            Submission::Edit { .. }
        ));
        assert_eq!(
            chat.finish_submission(Ok(()), false).as_deref(),
            Some("unsent draft"),
            "restore the draft even if the edit finished while its channel was inactive"
        );
        assert!(chat.edit.is_none());
        assert!(matches!(
            chat.begin_submission("unsent draft"),
            Submission::Send(request_id) if request_id == original_request_id
        ));
    }

    #[test]
    fn a_sent_message_appears_without_hiding_earlier_changes() {
        let message = |sequence: i64, revision| Message {
            id: sequence.to_string(),
            author_id: "author".to_owned(),
            sequence,
            revision,
            nickname: "Ada".to_owned(),
            body: "text".to_owned(),
        };
        let mut chat = Chat::new("general".to_owned());
        assert!(!chat.show_sent(message(2, 2)), "the history is not loaded");

        chat.messages = Some(vec![message(3, 3)]);
        chat.revision = Some(3);
        assert!(chat.show_sent(message(5, 5)));
        assert_eq!(
            chat.revision,
            Some(3),
            "a change with revision 4 may follow"
        );
        assert!(chat.show_sent(message(2, 2)), "it was deleted meanwhile");
        let sequences: Vec<_> = chat
            .messages
            .iter()
            .flatten()
            .map(|message| message.sequence)
            .collect();
        assert_eq!(sequences, [3, 5]);
    }

    #[test]
    fn an_ordinary_send_keeps_text_entered_while_waiting() {
        let mut chat = Chat::new("general".to_owned());
        let Submission::Send(original_request_id) = chat.begin_submission("first message") else {
            panic!("expected an ordinary send");
        };
        assert_eq!(chat.finish_submission(Ok(()), false), None);
        assert!(matches!(
            chat.begin_submission("first message"),
            Submission::Send(request_id) if request_id != original_request_id
        ));
        assert_eq!(chat.finish_submission(Ok(()), true), Some(String::new()));
    }

    #[test]
    fn chat_action_error_stays_with_its_original_channel() {
        let original = Chat::new("general".to_owned());
        let generation = original.generation;
        let mut inactive_chats = HashMap::from([(original.channel_id.clone(), original)]);
        let mut active_chat = Chat::new("other".to_owned());

        assert!(!record_chat_action_result(
            Some(&mut active_chat),
            &mut inactive_chats,
            "general",
            generation,
            Err(Failure::Denied),
        ));
        assert!(!record_chat_action_result(
            Some(&mut active_chat),
            &mut inactive_chats,
            "general",
            generation,
            Ok(()),
        ));
        assert_eq!(active_chat.action_error, None);
        let restored_chat = inactive_chats.remove("general").expect("cached chat");
        assert_eq!(restored_chat.action_error, Some(Failure::Denied));

        let mut replacement = Chat::new("general".to_owned());
        assert!(!record_chat_action_result(
            Some(&mut replacement),
            &mut inactive_chats,
            "general",
            generation,
            Err(Failure::Denied),
        ));
        assert_eq!(replacement.action_error, None);
    }

    #[test]
    fn active_chat_keeps_action_error_after_success_and_message_submission() {
        let mut chat = Chat::new("general".to_owned());
        let generation = chat.generation;
        let mut inactive_chats = HashMap::new();

        assert!(record_chat_action_result(
            Some(&mut chat),
            &mut inactive_chats,
            "general",
            generation,
            Err(Failure::Denied),
        ));
        assert!(record_chat_action_result(
            Some(&mut chat),
            &mut inactive_chats,
            "general",
            generation,
            Ok(()),
        ));
        assert_eq!(chat.action_error, Some(Failure::Denied));
        assert_eq!(chat.send_error, None);

        let _ = chat.begin_submission("new message");
        assert_eq!(chat.finish_submission(Err(Failure::Network), true), None);
        assert_eq!(chat.send_error, Some(Failure::Network));
        let _ = chat.begin_submission("new message");
        assert_eq!(chat.finish_submission(Ok(()), true), Some(String::new()));
        assert_eq!(chat.send_error, None);
        assert_eq!(chat.action_error, Some(Failure::Denied));
    }
}
