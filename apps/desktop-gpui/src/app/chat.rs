use super::{
    Yapper,
    drafts::DraftFile,
    polls::{self, PollForm, Votes},
    reactions::{self, ReactionPicker},
};
use crate::server::{CreatedMessage, Failure, Message, MessageChange, Timeline, VoteChange};
use gpui::{
    Context, FollowMode, ListAlignment, ListOffset, ListScrollEvent, ListState,
    Window as AppWindow, px,
};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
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
    pub(super) live: Window,
    pub(super) opened: Option<Window>,
    pub(super) target: Option<i64>,
    pub(super) newer_arrived: bool,
    pub(super) send_error: Option<Failure>,
    pub(super) action_error: Option<Failure>,
    pub(super) sending: bool,
    pub(super) edit: Option<Edit>,
    pub(super) confirmation: Option<Confirmation>,
    pub(super) reaction_picker: Option<ReactionPicker>,
    pub(super) poll_votes: Option<String>,
    /// The message and the emoji of each reaction change without an answer yet.
    changing_reactions: HashSet<(String, String)>,
    votes: Votes,
    /// The unsent poll stays with its channel, like the draft of a message.
    pub(super) poll_form: Option<PollForm>,
    /// Files for the next message, in the order of their addition.
    pub(super) files: Vec<DraftFile>,
    retry: Option<Retry>,
    draft: String,
}

/// A question below a message before an action that cannot be undone.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Confirmation {
    pub(super) message_id: String,
    pub(super) action: FinalAction,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FinalAction {
    Delete,
    ClosePoll,
}

/// What Escape takes back in the history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Escapes {
    PollVotes,
    Confirmation,
    Edit,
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
    Newer(Timeline),
    Changes(Vec<MessageChange>),
}

/// A history independent of the composer and of the cached newest history.
#[derive(Clone)]
pub(super) struct Window {
    pub(super) id: Uuid,
    pub(super) messages: Option<Vec<Message>>,
    pub(super) error: Option<Failure>,
    pub(super) history: ListState,
    pub(super) before: i64,
    pub(super) after: i64,
    pub(super) loading_older: bool,
    pub(super) loading_newer: bool,
    revision: Option<i64>,
    pub(super) catching_up: bool,
}

/// Tells whether the oldest and the newest loaded messages are near the visible ones.
///
/// Uses only the event: the list is borrowed while it calls its scroll handler, so reading
/// its state there panics.
fn near_edges(event: &ListScrollEvent) -> (bool, bool) {
    (
        event.visible_range.start <= OLDER_THRESHOLD,
        event.visible_range.end + OLDER_THRESHOLD >= event.count,
    )
}

impl std::ops::Deref for Chat {
    type Target = Window;
    fn deref(&self) -> &Window {
        self.opened.as_ref().unwrap_or(&self.live)
    }
}
impl std::ops::DerefMut for Chat {
    fn deref_mut(&mut self) -> &mut Window {
        self.opened.as_mut().unwrap_or(&mut self.live)
    }
}

impl Window {
    fn new() -> Self {
        let history = ListState::new(HISTORY_HEADER, ListAlignment::Top, px(400.));
        history.set_follow_mode(FollowMode::Tail);
        Self {
            id: Uuid::new_v4(),
            messages: None,
            error: None,
            history,
            before: 0,
            after: 0,
            loading_older: false,
            loading_newer: false,
            revision: None,
            catching_up: false,
        }
    }
}

impl Chat {
    fn new(channel_id: String) -> Self {
        Self {
            channel_id,
            generation: Uuid::new_v4(),
            live: Window::new(),
            opened: None,
            target: None,
            newer_arrived: false,
            send_error: None,
            action_error: None,
            sending: false,
            edit: None,
            confirmation: None,
            reaction_picker: None,
            poll_votes: None,
            changing_reactions: HashSet::new(),
            votes: Votes::default(),
            poll_form: None,
            files: Vec::new(),
            retry: None,
            draft: String::new(),
        }
    }

    pub(super) fn can_report_read(&self) -> bool {
        self.reaches_newest()
    }

    fn read_sequence(&self, user: &str) -> Option<i64> {
        if !self.can_report_read() {
            return None;
        }
        self.messages
            .iter()
            .flatten()
            .rfind(|message| message.author_id != user)
            .map(|message| message.sequence)
    }

    pub(super) fn open_target(&mut self, sequence: i64) -> Uuid {
        self.close_popovers();
        self.target = Some(sequence);
        if self
            .live
            .messages
            .iter()
            .flatten()
            .any(|m| m.sequence == sequence)
        {
            self.opened = None;
            self.newer_arrived = false;
            self.live.id = Uuid::new_v4();
        } else if !self
            .opened
            .as_ref()
            .is_some_and(|w| w.messages.iter().flatten().any(|m| m.sequence == sequence))
        {
            let next = Window::new();
            next.history.set_follow_mode(FollowMode::Normal);
            self.opened = Some(next);
        } else {
            self.id = Uuid::new_v4();
        }
        self.history.set_follow_mode(FollowMode::Normal);
        self.reveal_target();
        self.id
    }

    pub(super) fn reveal_target(&self) {
        if let (Some(target), Some(messages)) = (self.target, &self.messages) {
            let index = messages.partition_point(|m| m.sequence < target);
            // Scrolling to the target pauses following until the list is at its end again.
            self.history.set_follow_mode(if self.reaches_newest() {
                FollowMode::Tail
            } else {
                FollowMode::Normal
            });
            self.history.scroll_to(ListOffset {
                item_ix: HISTORY_HEADER + index.min(messages.len().saturating_sub(1)),
                offset_in_item: px(0.),
            });
        }
    }

    pub(super) fn missing_index(&self) -> Option<usize> {
        let target = self.target?;
        let messages = self.messages.as_ref()?;
        (!messages.iter().any(|m| m.sequence == target))
            .then(|| messages.partition_point(|m| m.sequence < target))
    }

    /// Returns to the live history. Without an opened result, the reading position stays.
    pub(super) fn close_window(&mut self) {
        self.close_popovers();
        if self.opened.is_none() && self.target.is_none() {
            return;
        }
        self.opened = None;
        self.target = None;
        self.newer_arrived = false;
        // Invalidate a request issued before returning to the live cache.
        self.live.id = Uuid::new_v4();
        self.live.history.set_follow_mode(FollowMode::Tail);
    }

    fn apply_for(&mut self, id: Uuid, update: HistoryRead) -> Option<bool> {
        if self.id != id {
            return None;
        }
        let more = self.apply(update);
        self.prune_votes();
        self.prune_popovers();
        Some(more)
    }

    fn close_popovers(&mut self) {
        self.reaction_picker = None;
        self.poll_votes = None;
    }

    /// Closes a popover whose message, or whose button, is gone. Nothing else would report it
    /// closed, and an open popover holds back the search.
    fn prune_popovers(&mut self) {
        let find = |id: &str| self.messages.iter().flatten().find(|m| m.id == id);
        let picker_gone = self
            .reaction_picker
            .as_ref()
            .is_some_and(|picker| find(&picker.message_id).is_none());
        let votes_gone = self.poll_votes.as_deref().is_some_and(|id| {
            !find(id)
                .and_then(|message| message.poll.as_ref())
                .is_some_and(polls::has_votes)
        });
        if picker_gone {
            self.reaction_picker = None;
        }
        if votes_gone {
            self.poll_votes = None;
        }
    }

    /// Closes the popovers of messages that the user scrolled out of view.
    fn close_hidden_popovers(&mut self, visible: &std::ops::Range<usize>) {
        let hidden = |id: &str| {
            !self
                .messages
                .iter()
                .flatten()
                .position(|message| message.id == id)
                .is_some_and(|index| visible.contains(&(HISTORY_HEADER + index)))
        };
        let picker_hidden = self
            .reaction_picker
            .as_ref()
            .is_some_and(|picker| hidden(&picker.message_id));
        let votes_hidden = self.poll_votes.as_deref().is_some_and(hidden);
        if picker_hidden {
            self.reaction_picker = None;
        }
        if votes_hidden {
            self.poll_votes = None;
        }
    }

    fn prune_votes(&mut self) {
        let window = self.opened.as_ref().unwrap_or(&self.live);
        self.votes
            .prune(window.messages.as_deref().unwrap_or_default());
    }

    fn promote(&mut self) {
        if self.opened.is_some() && self.can_report_read() {
            self.newer_arrived = false;
            self.live = Window {
                history: ListState::new(
                    HISTORY_HEADER + self.messages.as_ref().map_or(0, Vec::len),
                    ListAlignment::Top,
                    px(400.),
                ),
                ..(**self).clone()
            };
            self.live.history.set_follow_mode(FollowMode::Tail);
        }
    }

    pub(super) fn show_sent_message(&mut self, message: Message) -> bool {
        self.close_window();
        self.live.show_sent(message)
    }

    /// The picker of reactions and the poll form close themselves, and an edit on its way can no
    /// longer be taken back.
    fn escapes(&self) -> Option<Escapes> {
        if self.reaction_picker.is_some() || self.poll_form.is_some() {
            None
        } else if self.poll_votes.is_some() {
            Some(Escapes::PollVotes)
        } else if self.confirmation.is_some() {
            Some(Escapes::Confirmation)
        } else {
            (self.edit.is_some() && !self.sending).then_some(Escapes::Edit)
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

    /// Clearing the text gives up a failed message, so the same text written again is a new one.
    pub(super) fn text_changed(&mut self, body: &str) {
        // During an edit the text is not the draft, and with files left the message still waits.
        if self.edit.is_none() && self.files.is_empty() && body.trim().is_empty() {
            self.retry = None;
        }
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
}

impl Window {
    /// Tells whether nothing newer than the loaded messages waits on the server.
    fn reaches_newest(&self) -> bool {
        self.after == 0 && !self.catching_up && self.messages.is_some()
    }

    /// Keeps the reading position, but follows new messages once the list is at its end.
    fn follow_from_end(&self) {
        let position = self.history.logical_scroll_top();
        self.history.set_follow_mode(FollowMode::Tail);
        self.history.scroll_to(position);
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
        if self.catching_up || created.previous_revision != revision {
            return false;
        }
        self.revision = Some(created.message.revision);
        let shown = versions(messages);
        if created.message.sequence >= self.before
            && (self.after == 0 || created.message.sequence <= self.after)
        {
            upsert(messages, created.message);
        }
        self.update_history(&shown);
        true
    }

    fn apply(&mut self, update: HistoryRead) -> bool {
        let reached_newest = self.reaches_newest();
        let messages = self.messages.get_or_insert_default();
        let shown = versions(messages);
        let mut read_more = false;
        match update {
            HistoryRead::Page(cursor, page) => {
                if cursor == 0 {
                    self.revision = Some(page.revision);
                    self.after = page.after;
                } else {
                    self.loading_older = false;
                }
                self.before = page.before;
                for message in page.messages {
                    upsert(messages, message);
                }
            }
            HistoryRead::Newer(page) => {
                self.loading_newer = false;
                self.after = page.after;
                for message in page.messages {
                    upsert(messages, message);
                }
                let stale = self.revision.is_some_and(|rev| page.revision < rev);
                if self.after == 0 || stale {
                    self.revision = Some(self.revision.unwrap_or(page.revision).min(page.revision));
                    if self.after == 0 {
                        self.catching_up = true;
                    }
                    read_more = true;
                }
            }
            HistoryRead::Changes(changes) => {
                read_more = changes.len() == 100;
                if !read_more {
                    self.catching_up = false;
                }
                for change in changes {
                    // An announced message may have moved the revision past this response.
                    self.revision = self.revision.max(Some(change.revision));
                    match change.message {
                        None => messages.retain(|message| message.id != change.id),
                        Some(message)
                            if message.sequence >= self.before
                                && (self.after == 0 || message.sequence <= self.after) =>
                        {
                            upsert(messages, message)
                        }
                        Some(_) => {}
                    }
                }
            }
        }
        self.update_history(&shown);
        if !reached_newest && self.reaches_newest() && !self.history.is_following_tail() {
            self.follow_from_end();
        }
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

    pub(super) fn select_text(
        &mut self,
        id: String,
        window: &mut AppWindow,
        cx: &mut Context<Self>,
    ) {
        self.channels_open = false;
        self.search.open = false;
        self.target_pending = false;
        self.highlight_target = false;
        window.focus(&self.workspace_focus, cx);
        if self.chat.as_ref().is_some_and(|chat| chat.channel_id == id) {
            if let Some(form) = self.chat.as_ref().and_then(|chat| chat.poll_form.as_ref()) {
                window.focus(&form.first_field(cx), cx);
            }
            self.back_to_newest(cx);
            return;
        }
        if let Some(mut chat) = self.chat.take() {
            chat.close_window();
            chat.draft = self.message_input.read(cx).value().to_string();
            chat.confirmation = None;
            self.inactive_chats.insert(chat.channel_id.clone(), chat);
        }
        self.open_text(id, cx);
        self.note_seen(cx);
        if let Some(chat) = &self.chat {
            self.message_input.update(cx, |input, cx| {
                input.set_value(chat.draft.clone(), window, cx);
            });
            if let Some(form) = &chat.poll_form {
                window.focus(&form.first_field(cx), cx);
            }
        }
    }

    pub(super) fn open_text(&mut self, id: String, cx: &mut Context<Self>) {
        self.open_text_at(id, None, cx);
    }

    pub(super) fn select_search_target(
        &mut self,
        id: String,
        sequence: i64,
        window: &mut AppWindow,
        cx: &mut Context<Self>,
    ) {
        self.note_read(cx);
        if self.window_active {
            self.report_read(cx);
        }
        if self.chat.as_ref().is_some_and(|chat| chat.channel_id == id) {
            if let Some(chat) = &mut self.chat {
                chat.open_target(sequence);
            }
        } else {
            if let Some(mut chat) = self.chat.take() {
                chat.draft = self.message_input.read(cx).value().to_string();
                chat.close_window();
                chat.confirmation = None;
                self.inactive_chats.insert(chat.channel_id.clone(), chat);
            }
            self.open_text_at(id, Some(sequence), cx);
            if let Some(chat) = &self.chat {
                self.message_input.update(cx, |input, cx| {
                    input.set_value(chat.draft.clone(), window, cx)
                });
            }
        }
        self.unread.show(
            self.chat
                .as_ref()
                .filter(|chat| chat.can_report_read())
                .map(|chat| chat.channel_id.clone()),
        );
        self.install_history_scroll(cx);
        self.chat_refresh.notify_one();
    }

    fn open_text_at(&mut self, id: String, target: Option<i64>, cx: &mut Context<Self>) {
        let Some(admission) = &self.admission else {
            return;
        };
        let session = admission.session.clone();
        let mut chat = self
            .inactive_chats
            .remove(&id)
            .unwrap_or_else(|| Chat::new(id.clone()));
        if let Some(sequence) = target {
            chat.open_target(sequence);
        }
        let generation = chat.generation;
        if target.is_none() {
            self.unread.show(Some(id.clone()));
        }
        self.search.channel_changed(&id);
        self.chat = Some(chat);
        self.install_history_scroll(cx);
        if self.previews.forget_failures() {
            self.remeasure_history();
        }
        if target.is_none() {
            self.note_read(cx);
        }

        let refresh = self.chat_refresh.clone();
        let runtime = self.runtime.clone();
        // One authoritative fetch at a time avoids a stale response overwriting fresher history.
        self.chat_task = Some(cx.spawn(async move |this, cx| {
            while let Some((older, newer, revision, window_id, target)) = this.update(cx, |app, _| {
                    app.chat.as_ref().filter(|chat| chat.generation == generation).map(|chat| (
                        if chat.loading_older { chat.before } else { 0 },
                        if chat.loading_newer { chat.after } else { 0 },
                        chat.revision, chat.id, chat.target
                    ))
                }).ok().flatten() {
                let session = session.clone();
                let channel_id = id.clone();
                let result = runtime
                    .spawn(async move {
                        if older != 0 || revision.is_none() {
                            session.timeline_cursor(&channel_id, if older != 0 { "before" } else if target.is_some() { "around" } else { "before" }, if older != 0 { older } else { target.unwrap_or(0) }).await.map(|page| HistoryRead::Page(older, page))
                        } else if newer != 0 {
                            session.timeline_cursor(&channel_id, "after", newer).await.map(HistoryRead::Newer)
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
                                // The read that ends catching up often has no changes.
                                let changed = chat.catching_up
                                    || !matches!(&update, HistoryRead::Changes(changes) if changes.is_empty());
                                let initial = matches!(&update, HistoryRead::Page(0, _));
                                let Some(more) = chat.apply_for(window_id, update) else { return Some((true, app.refresh_interval())); };
                                if initial { chat.reveal_target(); }
                                if changed { chat.promote(); }
                                if chat.error.take().is_some() || changed { cx.notify(); }
                                let pending_page = chat.loading_older || chat.loading_newer;
                                app.note_read(cx);
                                Some((more || initial || pending_page, app.refresh_interval()))
                            }
                            Err(error) => {
                                if chat.id != window_id { return Some((true, app.refresh_interval())); }
                                chat.error = Some(error);
                                if older != 0 { chat.loading_older = false; }
                                if newer != 0 { chat.loading_newer = false; }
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
        if !chat.can_report_read() {
            return;
        }
        self.unread.show(Some(chat.channel_id.clone()));
        let user = &admission.membership.participant.id;
        if let Some(sequence) = chat.read_sequence(user)
            && self.unread.seen(&chat.channel_id, sequence)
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

    pub(super) fn report_read(&mut self, cx: &mut Context<Self>) {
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
            chat.live.history.remeasure();
            if let Some(opened) = &chat.opened {
                opened.history.remeasure();
            }
        }
    }

    /// Shows an announced message of the open channel, or returns `false` if a read is needed.
    pub(super) fn show_created(&mut self, created: CreatedMessage) -> bool {
        self.chat.as_mut().is_some_and(|chat| {
            let shown = chat.receive(created);
            if shown {
                chat.promote();
            }
            shown
        })
    }

    pub(super) fn install_history_scroll(&self, cx: &mut Context<Self>) {
        let Some(chat) = &self.chat else {
            return;
        };
        let app = cx.weak_entity();
        chat.history.set_scroll_handler(move |event, _, cx| {
            if !event.is_scrolled {
                return;
            }
            let _ = app.update(cx, |app, cx| {
                if let Some(chat) = &mut app.chat {
                    chat.close_hidden_popovers(&event.visible_range);
                }
                if app.chat.as_ref().is_some_and(|chat| chat.error.is_none()) {
                    let (oldest, newest) = near_edges(event);
                    if oldest {
                        app.load_older(cx);
                    }
                    if newest {
                        app.load_newer(cx);
                    }
                }
            });
        });
    }

    pub(super) fn back_to_newest(&mut self, cx: &mut Context<Self>) {
        self.target_pending = false;
        self.highlight_target = false;
        if let Some(chat) = &mut self.chat {
            chat.close_window();
        }
        self.install_history_scroll(cx);
        self.note_read(cx);
        self.note_seen(cx);
        self.chat_refresh.notify_one();
        cx.notify();
    }

    pub(super) fn load_newer(&mut self, cx: &mut Context<Self>) {
        if let Some(chat) = self
            .chat
            .as_mut()
            .filter(|chat| chat.after != 0 && !chat.loading_newer)
        {
            chat.loading_newer = true;
            self.chat_refresh.notify_one();
            cx.notify();
        }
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

    pub(super) fn edit_message(
        &mut self,
        id: &str,
        window: &mut AppWindow,
        cx: &mut Context<Self>,
    ) {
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
            .cloned()
        else {
            return;
        };
        if message.poll.is_some() {
            return;
        }
        let draft = chat.edit.take().map_or_else(
            || self.message_input.read(cx).value().to_string(),
            |edit| edit.draft,
        );
        chat.confirmation = None;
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

    pub(super) fn cancel_edit(&mut self, window: &mut AppWindow, cx: &mut Context<Self>) {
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

    /// Escape takes back a question below a message, or an edit, as their Cancel buttons do.
    pub(super) fn message_action_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut AppWindow,
        cx: &mut Context<Self>,
    ) -> bool {
        use gpui_component::WindowExt as _;
        // A dialog or popup opened above the history handles its own Escape.
        if event.keystroke.key != "escape"
            || event.keystroke.modifiers != gpui::Modifiers::default()
            || self.channels_open
            || self.roles.is_some()
            || window.has_active_dialog(cx)
            || window.has_active_sheet(cx)
        {
            return false;
        }
        let Some(chat) = &mut self.chat else {
            return false;
        };
        match chat.escapes() {
            // The popover gives the focus back itself.
            Some(Escapes::PollVotes) => {
                chat.poll_votes = None;
                cx.notify();
            }
            Some(Escapes::Confirmation) => {
                chat.confirmation = None;
                window.focus(&self.workspace_focus, cx);
                cx.notify();
            }
            Some(Escapes::Edit) => self.cancel_edit(window, cx),
            None => return false,
        }
        true
    }

    /// Performs the action that the user has just confirmed.
    pub(super) fn confirm_action(&mut self, asked: &Confirmation, cx: &mut Context<Self>) {
        let Some(chat) = &mut self.chat else { return };
        if chat.confirmation.as_ref() == Some(asked) {
            chat.confirmation = None;
            let message_id = asked.message_id.clone();
            match asked.action {
                FinalAction::Delete => self.delete_message(message_id, cx),
                FinalAction::ClosePoll => self.close_poll(message_id, cx),
            }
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

    fn close_poll(&self, message_id: String, cx: &mut Context<Self>) {
        let (Some(chat), Some(admission)) = (&self.chat, &self.admission) else {
            return;
        };
        let session = admission.session.clone();
        let channel_id = chat.channel_id.clone();
        let request = self
            .runtime
            .spawn(async move { session.close_poll(&channel_id, &message_id).await });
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
        let (message_id, emoji) = key.clone();
        let request = self.runtime.spawn(async move {
            session
                .change_reaction(&channel_id, &message_id, &emoji, change)
                .await
        });
        Self::track_chat_change(
            chat,
            request,
            move |chat, _| {
                chat.changing_reactions.remove(&key);
            },
            cx,
        );
    }

    /// Votes for an option of a poll, or takes the vote back.
    pub(super) fn toggle_vote(&mut self, message_id: &str, option: usize, cx: &mut Context<Self>) {
        let (Some(chat), Some(admission)) = (&mut self.chat, &self.admission) else {
            return;
        };
        let own_id = &admission.membership.participant.id;
        let key = (message_id.to_owned(), option);
        let Some(change) = chat
            .messages
            .iter()
            .flatten()
            .find(|message| message.id == message_id)
            .and_then(|message| {
                let poll = message.poll.as_ref()?;
                let base = polls::next_vote(poll, option, own_id)?;
                let change = match chat.votes.synced_change(&key, message.revision) {
                    Some(VoteChange::Cast) => VoteChange::Withdraw,
                    Some(VoteChange::Withdraw) => VoteChange::Cast,
                    None => base,
                };
                Some(change)
            })
        else {
            return;
        };
        if !chat.votes.begin(key.clone(), Instant::now()) {
            return;
        }
        let session = admission.session.clone();
        let channel_id = chat.channel_id.clone();
        let message_id = message_id.to_owned();
        let request = self.runtime.spawn(async move {
            session
                .change_vote(&channel_id, &message_id, option, change)
                .await
        });
        Self::track_chat_change(
            chat,
            request,
            move |chat, saved| {
                chat.votes.finish(&key, change, saved);
                chat.prune_votes();
            },
            cx,
        );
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
        Self::track_chat_change(chat, request, |_, _| {}, cx);
    }

    /// Reports the result of a request in its channel, after `finish` has ended the waiting there.
    fn track_chat_change<T: Send + 'static>(
        chat: &Chat,
        request: JoinHandle<Result<T, Failure>>,
        finish: impl FnOnce(&mut Chat, Option<T>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let channel_id = chat.channel_id.clone();
        let generation = chat.generation;
        cx.spawn(async move |this, cx| {
            let result = request.await.unwrap_or(Err(Failure::Network));
            let _ = this.update(cx, |app, cx| {
                let status = result.as_ref().map(|_| ()).map_err(|err| *err);
                if let Some(chat) = app.chat_mut(generation) {
                    finish(chat, result.ok());
                }
                if record_chat_action_result(
                    app.chat.as_mut(),
                    &mut app.inactive_chats,
                    &channel_id,
                    generation,
                    status,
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
                        if app.search.open {
                            app.search.index_channels(&membership.channels);
                        }
                        admission.membership = membership;
                        if app
                            .admission
                            .as_ref()
                            .is_none_or(|admission| app.selected_text(admission).is_none())
                        {
                            app.search.open = false;
                        }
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

    pub(super) fn send_chat(&mut self, window: &mut AppWindow, cx: &mut Context<Self>) {
        let Some(admission) = &self.admission else {
            return;
        };
        let Some(chat) = &self.chat else {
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
        let is_new_message = chat.edit.is_none();
        if is_new_message && (chat.opened.is_some() || chat.target.is_some()) {
            self.back_to_newest(cx);
        }
        let (Some(chat), Some(admission)) = (&mut self.chat, &self.admission) else {
            return;
        };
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
                let shown = sent.is_some_and(|message| chat.show_sent_message(message));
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
                if is_current && result.is_ok() {
                    app.target_pending = false;
                    app.highlight_target = false;
                    app.install_history_scroll(cx);
                    app.note_read(cx);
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
    use crate::server::{Person, Poll, PollOption};

    #[test]
    fn scrolling_near_an_edge_asks_for_more_messages() {
        let edges = |visible_range| {
            near_edges(&ListScrollEvent {
                visible_range,
                count: 50,
                is_scrolled: true,
                is_following_tail: false,
            })
        };
        assert_eq!(edges(5..15), (true, false));
        assert_eq!(edges(6..44), (false, false));
        assert_eq!(edges(35..45), (false, true));
    }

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
            poll: None,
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
            after: 0,
        }
    }

    #[test]
    fn read_positions_flush_seen_live_messages_and_stay_suspended_in_old_windows() {
        let mut chat = Chat::new("general".into());
        chat.apply(HistoryRead::Page(0, page(80..=100, 80)));
        let mut unread = yapper_event_policy::Unread::default();
        unread.show(Some(chat.channel_id.clone()));
        unread.seen(&chat.channel_id, chat.read_sequence("self").unwrap());
        // The controller flushes this queue before replacing the visible history.
        assert_eq!(unread.take_reports(), vec![("general".to_owned(), 100)]);
        chat.open_target(40);
        unread.show(None);
        let mut around = page(15..=65, 15);
        around.after = 65;
        chat.apply(HistoryRead::Page(0, around));
        assert_eq!(chat.read_sequence("self"), None);
        assert!(unread.take_reports().is_empty());
        assert!(unread.announce(chat.channel_id.clone(), Some(101)));
        chat.close_window();
        assert_eq!(chat.read_sequence("self"), Some(100));
    }

    #[test]
    fn target_near_newest_stays_visible_and_return_without_cache_follows_newest() {
        let mut chat = Chat::new("general".into());
        chat.open_target(99);
        chat.apply(HistoryRead::Page(0, page(75..=100, 75)));
        chat.reveal_target();
        assert_eq!(
            chat.history.logical_scroll_top().item_ix,
            HISTORY_HEADER + 24
        );
        assert!(!chat.history.is_following_tail());
        chat.close_window();
        assert!(chat.messages.is_none());
        chat.apply(HistoryRead::Page(0, page(76..=101, 76)));
        assert!(chat.history.is_following_tail());
        assert_eq!(
            chat.history.logical_scroll_top().item_ix,
            HISTORY_HEADER + 26
        );
    }

    #[test]
    fn opened_windows_bound_changes_and_do_not_follow_the_tail() {
        let mut chat = Chat::new("general".into());
        let token = chat.open_target(50);
        let mut around = page(26..=75, 26);
        around.after = 75;
        assert!(
            chat.apply_for(token, HistoryRead::Page(0, around))
                .is_some()
        );
        assert!(!chat.history.is_following_tail());
        assert!(!chat.can_report_read());
        chat.apply(HistoryRead::Changes(vec![MessageChange {
            id: "90".into(),
            revision: 100,
            message: Some(message(90, 100)),
        }]));
        assert!(
            !chat
                .messages
                .as_ref()
                .unwrap()
                .iter()
                .any(|m| m.sequence == 90)
        );
        assert!(chat.receive(CreatedMessage {
            message: message(101, 101),
            previous_revision: 100
        }));
        assert!(
            !chat
                .messages
                .as_ref()
                .unwrap()
                .iter()
                .any(|m| m.sequence == 101)
        );
    }

    #[test]
    fn a_creation_during_the_final_page_is_recovered_without_moving_the_reader() {
        let mut chat = Chat::new("general".into());
        chat.open_target(50);
        let mut around = page(26..=75, 26);
        around.after = 75;
        chat.apply(HistoryRead::Page(0, around));
        chat.reveal_target();
        let position = chat.history.logical_scroll_top();
        assert!(chat.receive(CreatedMessage {
            message: message(101, 10),
            previous_revision: 9
        }));
        assert!(
            !chat
                .messages
                .as_ref()
                .unwrap()
                .iter()
                .any(|message| message.sequence == 101)
        );
        assert!(chat.apply(HistoryRead::Newer(page(76..=100, 26))));
        assert_eq!(chat.revision, Some(9));
        chat.error = Some(Failure::Network);
        assert!(
            chat.catching_up,
            "a failed change read leaves the retry pending"
        );
        chat.apply(HistoryRead::Changes(vec![MessageChange {
            id: "101".into(),
            revision: 10,
            message: Some(message(101, 10)),
        }]));
        chat.promote();
        assert!(
            chat.live
                .messages
                .as_ref()
                .unwrap()
                .iter()
                .any(|message| message.sequence == 101)
        );
        assert_eq!(chat.history.logical_scroll_top().item_ix, position.item_ix);
        assert!(!chat.history.is_following_tail());
    }

    #[test]
    fn final_forward_page_rewinds_revision_until_changes_succeed() {
        for (window_revision, page_revision) in [(150, 100), (100, 150)] {
            let mut chat = Chat::new("general".into());
            chat.open_target(50);
            let mut around = page(26..=75, 26);
            around.after = 75;
            around.revision = window_revision;
            chat.apply(HistoryRead::Page(0, around));
            let mut newer = page(76..=99, 26);
            newer.revision = page_revision;
            assert!(chat.apply(HistoryRead::Newer(newer)));
            assert_eq!(chat.revision, Some(100));
            assert!(chat.catching_up);
            // A failed request never mutates the revision or promotes the cache.
            assert!(chat.live.messages.is_none());
            chat.apply(HistoryRead::Changes(vec![MessageChange {
                id: "100".into(),
                revision: 151,
                message: Some(message(100, 151)),
            }]));
            chat.promote();
            assert!(
                chat.live
                    .messages
                    .as_ref()
                    .unwrap()
                    .iter()
                    .any(|m| m.sequence == 100)
            );
        }
    }

    #[test]
    fn second_target_wins_and_composer_survives_windows() {
        let mut chat = Chat::new("general".into());
        chat.draft = "unsent".into();
        chat.files.push(DraftFile::ready("file"));
        chat.edit = Some(Edit {
            id: "1".into(),
            body_revision: 1,
            draft: "original".into(),
            has_files: true,
        });
        let first = chat.open_target(40);
        let second = chat.open_target(70);
        assert!(
            chat.apply_for(first, HistoryRead::Page(0, page(20..=60, 20)))
                .is_none()
        );
        assert!(
            chat.apply_for(second, HistoryRead::Page(0, page(60..=80, 60)))
                .is_some()
        );
        chat.close_window();
        assert_eq!(chat.draft, "unsent");
        assert_eq!(chat.files[0].uploaded(), Some("file"));
        assert_eq!(chat.edit.as_ref().unwrap().draft, "original");
        assert!(chat.history.is_following_tail());
        assert_ne!(chat.id, second);
    }

    #[test]
    fn leaving_a_channel_without_an_opened_result_keeps_the_reading_position() {
        let mut chat = Chat::new("general".into());
        chat.apply(HistoryRead::Page(0, page(50..=100, 50)));
        chat.history.set_follow_mode(FollowMode::Normal);
        chat.history.scroll_to(ListOffset {
            item_ix: 10,
            offset_in_item: px(0.),
        });
        chat.close_window();
        assert_eq!(chat.history.logical_scroll_top().item_ix, 10);
        chat.open_target(70);
        chat.close_window();
        assert!(chat.history.is_following_tail());
    }

    #[test]
    fn reaching_the_newest_end_clears_the_new_message_dot() {
        let mut chat = Chat::new("general".into());
        chat.open_target(50);
        let mut around = page(26..=75, 26);
        around.after = 75;
        chat.apply(HistoryRead::Page(0, around));
        chat.newer_arrived = true;
        chat.apply(HistoryRead::Newer(page(76..=100, 26)));
        chat.promote();
        assert!(chat.newer_arrived, "changes are still pending");
        chat.apply(HistoryRead::Changes(Vec::new()));
        chat.promote();
        assert!(!chat.newer_arrived);
    }

    #[test]
    fn missing_target_notice_belongs_between_neighbours() {
        let mut chat = Chat::new("general".into());
        chat.open_target(50);
        chat.apply(HistoryRead::Page(0, page([48, 49, 51, 52], 48)));
        assert_eq!(chat.missing_index(), Some(2));
    }

    #[test]
    fn a_send_that_finishes_after_opening_history_returns_to_the_live_cache() {
        let mut chat = Chat::new("general".into());
        chat.apply(HistoryRead::Page(0, page(80..=100, 80)));
        chat.open_target(40);
        let mut around = page(15..=65, 15);
        around.after = 65;
        chat.apply(HistoryRead::Page(0, around));
        assert!(chat.show_sent_message(message(101, 101)));
        assert!(chat.opened.is_none());
        assert_eq!(
            chat.messages.as_ref().unwrap().last().unwrap().sequence,
            101
        );
        assert!(chat.history.is_following_tail());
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
    fn escape_takes_back_a_question_or_an_unsent_edit() {
        let mut chat = Chat::new("general".to_owned());
        assert_eq!(chat.escapes(), None);

        chat.edit = Some(Edit {
            id: "message".to_owned(),
            body_revision: 1,
            draft: String::new(),
            has_files: false,
        });
        assert_eq!(chat.escapes(), Some(Escapes::Edit));
        chat.sending = true;
        assert_eq!(chat.escapes(), None, "the edit is on its way");

        chat.confirmation = Some(Confirmation {
            message_id: "message".to_owned(),
            action: FinalAction::Delete,
        });
        assert_eq!(chat.escapes(), Some(Escapes::Confirmation));

        chat.poll_votes = Some("poll".to_owned());
        assert_eq!(chat.escapes(), Some(Escapes::PollVotes));
    }

    #[test]
    fn a_popover_closes_when_its_message_or_its_votes_disappear() {
        let poll = |revision, votes: usize| {
            let mut message = message(3, revision);
            let voter = Person {
                id: "author".to_owned(),
                nickname: "Ada".to_owned(),
            };
            message.poll = Some(Poll {
                closed_at: None,
                options: vec![PollOption {
                    text: "text".to_owned(),
                    voters: vec![voter; votes],
                }],
            });
            message
        };
        let open = || {
            let mut chat = Chat::new("general".to_owned());
            chat.apply(HistoryRead::Page(0, page(1..=5, 0)));
            chat.apply(HistoryRead::Changes(vec![MessageChange {
                id: "3".to_owned(),
                revision: 10,
                message: Some(poll(10, 1)),
            }]));
            chat.poll_votes = Some("3".to_owned());
            chat.reaction_picker = Some(ReactionPicker::new("3".to_owned()));
            chat
        };
        let change = |id: &str, message| {
            HistoryRead::Changes(vec![MessageChange {
                id: id.to_owned(),
                revision: 11,
                message,
            }])
        };
        let shown = |chat: &Chat| (chat.poll_votes.is_some(), chat.reaction_picker.is_some());

        let mut chat = open();
        chat.apply_for(chat.id, change("2", None));
        assert_eq!(shown(&chat), (true, true), "another message was deleted");
        chat.apply_for(chat.id, change("3", Some(poll(11, 0))));
        assert_eq!(shown(&chat), (false, true), "the last vote was taken back");

        let mut chat = open();
        chat.apply_for(chat.id, change("3", None));
        assert_eq!(shown(&chat), (false, false), "the message was deleted");

        let mut chat = open();
        chat.close_hidden_popovers(&(2..4));
        assert_eq!(shown(&chat), (true, true), "the message is on screen");
        chat.close_hidden_popovers(&(4..6));
        assert_eq!(shown(&chat), (false, false), "it was scrolled away");

        let mut chat = open();
        chat.close_window();
        assert_eq!(shown(&chat), (false, false), "the channel was left");

        let mut chat = open();
        chat.open_target(5);
        assert_eq!(shown(&chat), (false, false), "a search result was opened");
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
    fn clearing_the_text_gives_up_a_failed_message() {
        fn send(chat: &mut Chat) -> Uuid {
            let Submission::Send { request_id, .. } = chat.begin_submission("ok") else {
                panic!("expected an ordinary send");
            };
            chat.finish_submission(Err(Failure::Network), true);
            request_id
        }
        let mut chat = Chat::new("general".to_owned());
        let first = send(&mut chat);
        chat.text_changed("ok, then");
        assert_eq!(send(&mut chat), first, "the text was only changed");

        chat.edit = Some(Edit {
            id: "message-to-edit".to_owned(),
            body_revision: 5,
            draft: "ok".to_owned(),
            has_files: false,
        });
        chat.text_changed("");
        chat.edit = None;
        assert_eq!(send(&mut chat), first, "the text belonged to an edit");

        chat.files = vec![DraftFile::ready("a")];
        chat.text_changed("");
        chat.files.clear();
        assert_eq!(send(&mut chat), first, "a file was still waiting");

        chat.text_changed(" ");
        assert_ne!(send(&mut chat), first);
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
