use super::{
    Yapper,
    drafts::DraftFile,
    reactions::{self, ReactionPicker},
};
use crate::server::{CreatedMessage, Failure, Message, MessageChange, Timeline};
use gpui::{Context, FollowMode, ListAlignment, ListOffset, ListState, Window, px};
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use tokio::task::JoinHandle;
use uuid::Uuid;
use yapper_event_policy::{CONTROL_INTERVAL, FALLBACK_INTERVAL, REPORT_DELAY, VERIFY_DELAY};

pub(super) const MAX_MESSAGE_LENGTH: usize = 2000;

/// The history list starts with one item for the button or note above the messages.
pub(super) const HISTORY_HEADER: usize = 1;

/// Older messages load once this many items or fewer remain above the visible ones.
const OLDER_THRESHOLD: usize = 5;

pub(super) struct Chat {
    pub(super) channel_id: String,
    pub(super) generation: Uuid,
    pub(super) messages: Option<Vec<Message>>,
    pub(super) error: Option<Failure>,
    pub(super) send_error: Option<Failure>,
    pub(super) action_error: Option<Failure>,
    pub(super) sending: bool,
    pub(super) history: ListState,
    pub(super) before: i64,
    pub(super) loading_older: bool,
    pub(super) edit: Option<Edit>,
    pub(super) delete_confirmation: Option<String>,
    pub(super) reaction_picker: Option<ReactionPicker>,
    /// The message and the emoji of each reaction change without an answer yet.
    changing_reactions: HashSet<(String, String)>,
    /// Files for the next message, in the order of their addition.
    pub(super) files: Vec<DraftFile>,
    revision: Option<i64>,
    retry: Option<Retry>,
    draft: String,
}

pub(super) struct Edit {
    pub(super) id: String,
    body_revision: i64,
    draft: String,
    /// The files stay with the message, so its text may become empty.
    has_files: bool,
}

/// The last message sent without a confirmation. The same content reuses its identity.
struct Retry {
    body: String,
    files: Vec<String>,
    request_id: Uuid,
}

enum Submission {
    Send {
        request_id: Uuid,
        files: Vec<String>,
    },
    Edit {
        message_id: String,
        body_revision: i64,
    },
}

enum HistoryRead {
    Page(i64, Timeline),
    Changes(Vec<MessageChange>),
}

impl Chat {
    fn new(channel_id: String) -> Self {
        let history = ListState::new(HISTORY_HEADER, ListAlignment::Top, px(400.));
        history.set_follow_mode(FollowMode::Tail);
        Self {
            channel_id,
            generation: Uuid::new_v4(),
            messages: None,
            error: None,
            send_error: None,
            action_error: None,
            sending: false,
            history,
            before: 0,
            loading_older: false,
            edit: None,
            delete_confirmation: None,
            reaction_picker: None,
            changing_reactions: HashSet::new(),
            files: Vec::new(),
            revision: None,
            retry: None,
            draft: String::new(),
        }
    }

    /// Returns whether the message or the edit may be sent with this text.
    pub(super) fn can_submit(&self, body: &str) -> bool {
        if self.sending || body.chars().count() > MAX_MESSAGE_LENGTH {
            return false;
        }
        match &self.edit {
            Some(edit) => !body.is_empty() || edit.has_files,
            None => {
                (!body.is_empty() || !self.files.is_empty())
                    && self.files.iter().all(|file| file.uploaded().is_some())
            }
        }
    }

    fn begin_submission(&mut self, body: &str) -> Submission {
        self.sending = true;
        self.send_error = None;
        if let Some(edit) = &self.edit {
            return Submission::Edit {
                message_id: edit.id.clone(),
                body_revision: edit.body_revision,
            };
        }

        let files: Vec<String> = self
            .files
            .iter()
            .filter_map(|file| file.uploaded().map(str::to_owned))
            .collect();
        let request_id = self
            .retry
            .as_ref()
            .filter(|retry| retry.body == body && retry.files == files)
            .map_or_else(Uuid::new_v4, |retry| retry.request_id);
        self.retry = Some(Retry {
            body: body.to_owned(),
            files: files.clone(),
            request_id,
        });
        Submission::Send { request_id, files }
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

        if let Some(sent) = self.retry.take() {
            // Files added since then belong to the next message.
            self.files.retain(|file| {
                file.uploaded()
                    .is_none_or(|id| !sent.files.iter().any(|sent| sent == id))
            });
        }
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
            let shown = versions(messages);
            upsert(messages, message);
            self.update_history(&shown);
            self.history.set_follow_mode(FollowMode::Tail);
        }
        true
    }

    /// Adds an announced message that directly follows the known revision.
    ///
    /// Returns `false` when an earlier change is missing, so the changes must be read.
    fn receive(&mut self, created: CreatedMessage) -> bool {
        let (Some(messages), Some(revision)) = (&mut self.messages, self.revision) else {
            return false;
        };
        if created.previous_revision != revision {
            return false;
        }
        self.revision = Some(created.message.revision);
        let shown = versions(messages);
        upsert(messages, created.message);
        self.update_history(&shown);
        true
    }

    fn apply(&mut self, update: HistoryRead) -> bool {
        let messages = self.messages.get_or_insert_default();
        let shown = versions(messages);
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
                for change in changes {
                    // An announced message may have moved the revision past this response.
                    self.revision = self.revision.max(Some(change.revision));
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
        self.update_history(&shown);
        read_more
    }

    /// Sorts the messages and tells the list which of its items changed.
    ///
    /// The messages on screen keep their place when others appear or disappear above them.
    fn update_history(&mut self, shown: &[(String, i64)]) {
        let Some(messages) = &mut self.messages else {
            return;
        };
        messages.sort_unstable_by_key(|message| message.sequence);
        let start = shown
            .iter()
            .zip(messages.iter())
            .take_while(|((id, _), message)| *id == message.id)
            .count();
        let end = shown[start..]
            .iter()
            .rev()
            .zip(messages[start..].iter().rev())
            .take_while(|((id, _), message)| *id == message.id)
            .count();
        let removed = shown.len() - start - end;
        let added = messages.len() - start - end;
        let at_top = self.history.logical_scroll_top().item_ix < HISTORY_HEADER;
        if removed + added > 0 {
            let first = HISTORY_HEADER + start;
            self.history.splice(first..first + removed, added);
            if at_top && start == 0 && end > 0 && !self.history.is_following_tail() {
                // Without this, the list would jump to the oldest of the added messages.
                self.history.scroll_to(ListOffset {
                    item_ix: first + added,
                    offset_in_item: px(0.),
                });
            }
        }
        for (index, message) in messages.iter().enumerate() {
            let previous = if index < start {
                shown.get(index)
            } else if index >= start + added {
                shown.get(index + removed - added)
            } else {
                None
            };
            if previous.is_some_and(|(_, revision)| *revision != message.revision) {
                let item = HISTORY_HEADER + index;
                self.history.remeasure_items(item..item + 1);
            }
        }
    }
}

/// Lists what is on screen, to compare with the messages after a change.
fn versions(messages: &[Message]) -> Vec<(String, i64)> {
    messages
        .iter()
        .map(|message| (message.id.clone(), message.revision))
        .collect()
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
        self.note_seen(cx);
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
        let app = cx.weak_entity();
        chat.history.set_scroll_handler(move |event, _, cx| {
            if event.is_scrolled && event.visible_range.start <= OLDER_THRESHOLD {
                let _ = app.update(cx, |app, cx| {
                    // After a failure, the button is the way to try again.
                    if app.chat.as_ref().is_some_and(|chat| chat.error.is_none()) {
                        app.load_older(cx);
                    }
                });
            }
        });
        self.unread.show(Some(id.clone()));
        self.chat = Some(chat);
        if self.previews.forget_failures() {
            self.remeasure_history();
        }
        self.note_read(cx);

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
                                app.note_read(cx);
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

    /// Remembers that the open channel is on screen up to its newest message.
    pub(super) fn note_read(&mut self, cx: &mut Context<Self>) {
        let (Some(chat), Some(admission)) = (&self.chat, &self.admission) else {
            return;
        };
        let user = &admission.membership.participant.id;
        let newest = chat
            .messages
            .iter()
            .flatten()
            .rfind(|message| message.author_id != *user);
        if let Some(message) = newest
            && self.unread.seen(&chat.channel_id, message.sequence)
        {
            self.schedule_report(cx);
        }
    }

    /// Sends the collected read positions soon. Without the focus, they wait for its return.
    pub(super) fn schedule_report(&mut self, cx: &mut Context<Self>) {
        if self.report_task.is_some() || !self.window_active || !self.unread.has_reports() {
            return;
        }
        self.report_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REPORT_DELAY).await;
            let _ = this.update(cx, |app, cx| {
                app.report_task = None;
                if app.window_active {
                    app.report_read(cx);
                }
            });
        }));
    }

    /// Asks the server soon about marked channels, once for all changes that arrive until then.
    pub(super) fn verify_unread(&mut self, cx: &mut Context<Self>) {
        if self.verify_task.is_some() {
            return;
        }
        self.verify_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(VERIFY_DELAY).await;
            let _ = this.update(cx, |app, _| {
                app.verify_task = None;
                app.catalog_refresh.notify_one();
            });
        }));
    }

    fn report_read(&mut self, cx: &mut Context<Self>) {
        let Some(admission) = &self.admission else {
            return;
        };
        for (channel, sequence) in self.unread.take_reports() {
            let session = admission.session.clone();
            let request = self.runtime.spawn(async move {
                let result = session.mark_read(&channel, sequence).await;
                (channel, sequence, result)
            });
            cx.spawn(async move |this, cx| {
                if let Ok((channel, sequence, Err(_))) = request.await {
                    // The next message, reconnection or return to the window reports it again.
                    let _ = this.update(cx, |app, _| app.unread.failed(channel, sequence));
                }
            })
            .detach();
        }
    }

    /// Forgets message heights after a change of the text size.
    pub(super) fn remeasure_history(&self) {
        for chat in self.chat.iter().chain(self.inactive_chats.values()) {
            chat.history.remeasure();
        }
    }

    /// Shows an announced message of the open channel, or returns `false` if a read is needed.
    pub(super) fn show_created(&mut self, created: CreatedMessage) -> bool {
        self.chat.as_mut().is_some_and(|chat| chat.receive(created))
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
            body_revision: message.body_revision,
            draft,
            has_files: !message.attachments.is_empty(),
        });
        self.message_input.update(cx, |input, cx| {
            input.set_value(message.body.clone(), window, cx);
            use gpui_component::RopeExt as _;
            let end = input.text().offset_to_position(input.text().len());
            input.set_cursor_position(end, window, cx);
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

    /// Adds the reaction of this participant to a message, or withdraws it.
    pub(super) fn toggle_reaction(
        &mut self,
        message_id: &str,
        emoji: &str,
        cx: &mut Context<Self>,
    ) {
        let (Some(chat), Some(admission)) = (&mut self.chat, &self.admission) else {
            return;
        };
        let Some(message) = chat
            .messages
            .iter()
            .flatten()
            .find(|message| message.id == message_id)
        else {
            return;
        };
        let change = reactions::next_change(message, emoji, &admission.membership.participant.id);
        let key = (message_id.to_owned(), emoji.to_owned());
        // The second click would repeat the first one, because the message is still the old one.
        if !chat.changing_reactions.insert(key.clone()) {
            return;
        }
        let session = admission.session.clone();
        let channel_id = chat.channel_id.clone();
        let generation = chat.generation;
        let origin = channel_id.clone();
        let (message_id, emoji) = key.clone();
        let request = self.runtime.spawn(async move {
            session
                .change_reaction(&channel_id, &message_id, &emoji, change)
                .await
        });
        cx.spawn(async move |this, cx| {
            let result = request.await.unwrap_or(Err(Failure::Network));
            let _ = this.update(cx, |app, cx| {
                if let Some(chat) = app
                    .chat
                    .iter_mut()
                    .chain(app.inactive_chats.values_mut())
                    .find(|chat| chat.generation == generation)
                {
                    chat.changing_reactions.remove(&key);
                }
                if record_chat_action_result(
                    app.chat.as_mut(),
                    &mut app.inactive_chats,
                    &origin,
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
        let Some(admission) = &mut self.admission else {
            return;
        };
        if let Some(channels) = admission.membership.unread.take() {
            self.unread.refreshed(channels);
        }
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
                if this.update(cx, |app, _| app.unread.refreshing()).is_err() {
                    break;
                }
                let session = session.clone();
                let Ok(Ok(mut membership)) = runtime
                    .spawn(async move { session.membership().await })
                    .await
                else {
                    interval = FALLBACK_INTERVAL;
                    continue;
                };
                let updated = this.update(cx, |app, cx| {
                    if let Some(channels) = membership.unread.take() {
                        let previous: Vec<_> = app.unread.channels().cloned().collect();
                        if app.unread.refreshed(channels) {
                            for channel in previous {
                                if !app.unread.contains(&channel) {
                                    app.announced.withdraw(&channel, cx);
                                }
                            }
                            cx.notify();
                        }
                    }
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
        if !writable || !chat.can_submit(&body) {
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
                Submission::Send { request_id, files } => session
                    .send_message(&channel, &body, &files, request_id)
                    .await
                    .map(Some),
                Submission::Edit {
                    message_id,
                    body_revision,
                } => session
                    .edit_message(&channel, &message_id, &body, body_revision)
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
                        app.message_input.update(cx, |input, cx| {
                            input.set_value(draft, window, cx);
                            let end = input.text().len();
                            input.set_selected_range(end..end, cx);
                        });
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

    fn message(sequence: i64, revision: i64) -> Message {
        Message {
            id: sequence.to_string(),
            author_id: "author".to_owned(),
            sequence,
            revision,
            body_revision: 0,
            nickname: "Ada".to_owned(),
            body: "text".to_owned(),
            attachments: Vec::new(),
            reactions: Vec::new(),
            created_at: None,
        }
    }

    fn page(messages: impl IntoIterator<Item = i64>, before: i64) -> Timeline {
        Timeline {
            messages: messages
                .into_iter()
                .map(|sequence| message(sequence, sequence))
                .collect(),
            before,
            revision: 9,
        }
    }

    #[test]
    fn older_messages_leave_the_visible_ones_in_place() {
        let mut chat = Chat::new("general".to_owned());
        chat.apply(HistoryRead::Page(0, page(7..=9, 7)));
        assert_eq!(chat.history.item_count(), HISTORY_HEADER + 3);
        assert!(chat.history.is_following_tail());

        chat.history.set_follow_mode(FollowMode::Normal);
        chat.history.scroll_to(ListOffset::default());
        chat.apply(HistoryRead::Page(7, page(4..=6, 4)));
        assert_eq!(chat.history.item_count(), HISTORY_HEADER + 6);
        assert_eq!(
            chat.history.logical_scroll_top().item_ix,
            HISTORY_HEADER + 3,
            "the message with sequence 7 stays at the top"
        );
    }

    #[test]
    fn an_announced_message_needs_no_read_unless_a_change_is_missing() {
        let mut chat = Chat::new("general".to_owned());
        let created = |sequence, previous_revision| CreatedMessage {
            message: message(sequence, sequence),
            previous_revision,
        };
        assert!(!chat.receive(created(10, 9)), "nothing is loaded yet");
        chat.apply(HistoryRead::Page(0, page(7..=9, 7)));
        assert!(chat.receive(created(10, 9)));
        assert!(!chat.receive(created(12, 11)));
        assert_eq!(chat.history.item_count(), HISTORY_HEADER + 4);
        assert_eq!(chat.revision, Some(10));

        // A response from before the announcement must not move the revision back.
        chat.apply(HistoryRead::Changes(vec![MessageChange {
            id: "9".to_owned(),
            revision: 9,
            message: None,
        }]));
        assert_eq!(chat.revision, Some(10));
    }

    #[test]
    fn the_history_list_follows_changes() {
        let mut chat = Chat::new("general".to_owned());
        chat.apply(HistoryRead::Page(0, page(1..=5, 0)));
        chat.apply(HistoryRead::Changes(vec![
            MessageChange {
                id: "2".to_owned(),
                revision: 10,
                message: None,
            },
            MessageChange {
                id: "4".to_owned(),
                revision: 11,
                message: Some(message(4, 11)),
            },
            MessageChange {
                id: "6".to_owned(),
                revision: 12,
                message: Some(message(6, 12)),
            },
        ]));
        let versions = versions(chat.messages.as_deref().unwrap_or_default());
        assert_eq!(
            versions,
            [(1, 1), (3, 3), (4, 11), (5, 5), (6, 12)]
                .map(|(id, revision): (i32, i64)| (id.to_string(), revision))
        );
        assert_eq!(chat.history.item_count(), HISTORY_HEADER + versions.len());
    }

    #[test]
    fn editing_does_not_replace_an_uncertain_send_retry() {
        let mut chat = Chat::new("general".to_owned());
        let Submission::Send {
            request_id: original_request_id,
            ..
        } = chat.begin_submission("unsent draft")
        else {
            panic!("expected an ordinary send");
        };
        assert_eq!(chat.finish_submission(Err(Failure::Network), true), None);

        chat.edit = Some(Edit {
            id: "message-to-edit".to_owned(),
            body_revision: 5,
            draft: "unsent draft".to_owned(),
            has_files: false,
        });
        assert!(matches!(
            chat.begin_submission("edited body"),
            Submission::Edit { message_id, body_revision: 5 } if message_id == "message-to-edit"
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
            Submission::Send { request_id, .. } if request_id == original_request_id
        ));
    }

    #[test]
    fn a_sent_message_appears_without_hiding_earlier_changes() {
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
        let Submission::Send {
            request_id: original_request_id,
            ..
        } = chat.begin_submission("first message")
        else {
            panic!("expected an ordinary send");
        };
        assert_eq!(chat.finish_submission(Ok(()), false), None);
        assert!(matches!(
            chat.begin_submission("first message"),
            Submission::Send { request_id, .. } if request_id != original_request_id
        ));
        assert_eq!(chat.finish_submission(Ok(()), true), Some(String::new()));
    }

    #[test]
    fn files_are_part_of_the_retried_message() {
        let mut chat = Chat::new("general".to_owned());
        chat.files = vec![DraftFile::ready("a"), DraftFile::failed()];
        assert!(!chat.can_submit("text"), "a file is not uploaded");
        chat.files.pop();
        assert!(chat.can_submit(""), "a file needs no text");

        let Submission::Send { request_id, files } = chat.begin_submission("") else {
            panic!("expected an ordinary send");
        };
        assert_eq!(files, ["a"]);
        chat.finish_submission(Err(Failure::Network), true);
        assert!(matches!(
            chat.begin_submission(""),
            Submission::Send { request_id: repeated, .. } if repeated == request_id
        ));
        chat.finish_submission(Err(Failure::Network), true);
        chat.files.push(DraftFile::ready("b"));
        assert!(matches!(
            chat.begin_submission(""),
            Submission::Send { request_id: changed, .. } if changed != request_id
        ));

        chat.files.push(DraftFile::ready("c"));
        chat.finish_submission(Ok(()), true);
        let left: Vec<_> = chat.files.iter().filter_map(DraftFile::uploaded).collect();
        assert_eq!(left, ["c"], "a file added while waiting stays");
    }

    #[test]
    fn an_edit_may_clear_the_text_next_to_files() {
        let mut chat = Chat::new("general".to_owned());
        for has_files in [false, true] {
            chat.edit = Some(Edit {
                id: "message-to-edit".to_owned(),
                body_revision: 5,
                draft: String::new(),
                has_files,
            });
            assert_eq!(chat.can_submit(""), has_files);
        }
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
