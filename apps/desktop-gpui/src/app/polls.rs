//! A poll is a message whose text is the question. The form for a new one stays with its channel.
use super::{
    Yapper,
    appearance::{
        ACCENT, CONTROL_LINE, DANGER, HOVER, LINE, MUTED, NAVIGATION, PANEL, icon, outline_button,
        text_length, text_menu,
    },
    chat_view::{message_icon_button, status},
    reactions::names,
    view::field,
};
use crate::server::{Failure, Message, Person, Poll, PollOption, VoteChange};
use gpui::prelude::*;
use gpui::{
    Anchor, AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, FontWeight,
    KeyDownEvent, SharedString, Window, div, px, relative, rgb,
};
use gpui_component::{
    Disableable, FocusTrapElement, WindowExt,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputEvent, InputState},
    popover::Popover,
};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};
use uuid::Uuid;

const MIN_OPTIONS: usize = 2;
const MAX_OPTIONS: usize = 10;
const MAX_QUESTION_LENGTH: usize = 200;
const MAX_OPTION_LENGTH: usize = 80;

/// An option stays short; the panel with the votes names everyone.
const SHOWN_NAMES: usize = 3;

const POLL_WIDTH: f32 = 480.;

/// The second click of a pair is not a change of mind, even if the first vote is already saved.
const DOUBLE_CLICK_TIME: Duration = Duration::from_millis(500);

/// A message with the position of an option.
type Choice = (String, usize);

/// The votes on their way to the server, and the last one started.
#[derive(Default)]
pub(super) struct Votes {
    pending: HashSet<Choice>,
    last: Option<(Choice, Instant)>,
}

impl Votes {
    /// Returns false for a click that only repeats the previous one.
    pub(super) fn begin(&mut self, choice: Choice, now: Instant) -> bool {
        let repeated = self.last.as_ref().is_some_and(|(last, start)| {
            *last == choice && now.duration_since(*start) < DOUBLE_CLICK_TIME
        });
        if repeated || !self.pending.insert(choice.clone()) {
            return false;
        }
        self.last = Some((choice, now));
        true
    }

    pub(super) fn finish(&mut self, choice: &Choice) {
        self.pending.remove(choice);
    }
}

/// The form for a new poll. Closing it discards the contents.
pub(super) struct PollForm {
    question: Entity<InputState>,
    options: Vec<Entity<InputState>>,
    focus: FocusHandle,
    sending: bool,
    error: Option<Failure>,
    retry: Option<Retry>,
}

impl PollForm {
    pub(super) fn first_field(&self, cx: &App) -> FocusHandle {
        self.question.focus_handle(cx)
    }

    fn option_texts(&self, cx: &App) -> Vec<String> {
        self.options
            .iter()
            .map(|option| option.read(cx).value().to_string())
            .collect()
    }
}

/// What the server gets: trimmed, complete, and within the limits.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Contents {
    question: String,
    options: Vec<String>,
}

/// The last poll sent without a confirmation. The same contents reuse its identity.
struct Retry {
    contents: Contents,
    request_id: Uuid,
}

/// Pasted tabs and line breaks become spaces, because the server accepts only plain lines.
fn line(text: &str) -> String {
    text.replace(char::is_control, " ").trim().to_owned()
}

fn filled(options: &[String]) -> impl Iterator<Item = String> {
    options
        .iter()
        .map(|option| line(option))
        .filter(|option| !option.is_empty())
}

fn has_duplicate(options: &[String]) -> bool {
    let mut seen = HashSet::new();
    !filled(options).all(|option| seen.insert(option.to_lowercase()))
}

fn too_long(text: &str, limit: usize) -> bool {
    text.trim().chars().count() > limit
}

/// Returns the poll of the form when it can be sent.
fn contents(question: &str, options: &[String]) -> Option<Contents> {
    let question = line(question);
    let filled: Vec<String> = filled(options).collect();
    let complete = !question.is_empty()
        && !too_long(&question, MAX_QUESTION_LENGTH)
        && (MIN_OPTIONS..=MAX_OPTIONS).contains(&filled.len())
        && !filled
            .iter()
            .any(|option| too_long(option, MAX_OPTION_LENGTH))
        && !has_duplicate(options);
    complete.then_some(Contents {
        question,
        options: filled,
    })
}

fn request_id(retry: &mut Option<Retry>, contents: &Contents) -> Uuid {
    if let Some(retry) = retry.as_ref().filter(|retry| retry.contents == *contents) {
        return retry.request_id;
    }
    let request_id = Uuid::new_v4();
    *retry = Some(Retry {
        contents: contents.clone(),
        request_id,
    });
    request_id
}

#[derive(Debug, PartialEq, Eq)]
struct Totals {
    votes: usize,
    people: usize,
}

impl Totals {
    fn of(poll: &Poll) -> Self {
        let voters = || poll.options.iter().flat_map(|option| &option.voters);
        Self {
            votes: voters().count(),
            people: voters()
                .map(|person| person.id.as_str())
                .collect::<HashSet<_>>()
                .len(),
        }
    }
}

fn chose(voters: &[Person], participant_id: &str) -> bool {
    voters.iter().any(|person| person.id == participant_id)
}

/// Decides what a click on an option does for the participant. A closed poll takes no votes.
pub(super) fn next_vote(poll: &Poll, option: usize, participant_id: &str) -> Option<VoteChange> {
    if poll.closed_at.is_some() {
        return None;
    }
    Some(
        if chose(&poll.options.get(option)?.voters, participant_id) {
            VoteChange::Withdraw
        } else {
            VoteChange::Cast
        },
    )
}

impl Yapper {
    /// Shows the answers below the question. In an archived channel they are only information.
    pub(super) fn message_poll(
        &self,
        message: &Message,
        poll: &Poll,
        own_id: &str,
        archived: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let copy = self.language.copy();
        let totals = Totals::of(poll);
        let closed = poll.closed_at.is_some();
        let note = if closed {
            Some(copy.poll_closed)
        } else {
            (!archived).then_some(copy.poll_hint)
        };
        div()
            .mt(px(4.))
            .w_full()
            .max_w(px(POLL_WIDTH))
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(note.map(|note| status(note).text_size(text_length(12.))))
            .child(div().flex().flex_col().gap(px(4.)).children(
                poll.options.iter().enumerate().map(|(index, option)| {
                    self.poll_option(
                        &message.id,
                        index,
                        option,
                        totals.people,
                        own_id,
                        closed || archived,
                        cx,
                    )
                }),
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .min_h(px(32.))
                    .text_size(text_length(12.))
                    .text_color(rgb(MUTED))
                    .child(format!(
                        "{}: {} · {}: {}",
                        copy.poll_votes, totals.votes, copy.poll_voters, totals.people
                    ))
                    .when(totals.votes > 0, |row| {
                        row.child(self.poll_votes(message, cx))
                    }),
            )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one option needs the state of its poll"
    )]
    fn poll_option(
        &self,
        message_id: &str,
        index: usize,
        option: &PollOption,
        people: usize,
        own_id: &str,
        read_only: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let own = chose(&option.voters, own_id);
        let votes = option.voters.len();
        let id = SharedString::from(format!("poll-{message_id}-{index}"));
        let label = format!(
            "{}, {}: {votes}",
            option.text,
            self.language.copy().poll_votes
        );
        #[expect(
            clippy::cast_precision_loss,
            reason = "a community has far fewer people than f32 can count"
        )]
        let share = votes as f32 / people.max(1) as f32;
        let result = div()
            .flex_1()
            .min_w(px(0.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .text_size(text_length(14.))
                    .line_height(text_length(20.))
                    .child(div().flex_1().min_w(px(0.)).child(option.text.clone()))
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(MUTED))
                            .child(votes.to_string()),
                    ),
            )
            .child(
                div().w_full().h(px(4.)).rounded_full().bg(rgb(LINE)).child(
                    div()
                        .h_full()
                        .w(relative(share))
                        .rounded_full()
                        .bg(rgb(ACCENT)),
                ),
            )
            .when(votes > 0, |result| {
                result.child(
                    div()
                        .text_size(text_length(12.))
                        .line_height(text_length(17.))
                        .text_color(rgb(MUTED))
                        .child(names(&option.voters, SHOWN_NAMES)),
                )
            });
        let frame = div()
            .w_full()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(if own { ACCENT } else { LINE }))
            .bg(rgb(PANEL));
        if read_only {
            return frame
                .id(id)
                .role(gpui::Role::ListItem)
                .aria_label(label)
                .aria_selected(own)
                .flex()
                .gap(px(8.))
                .px(px(12.))
                .py(px(10.))
                .child(
                    div()
                        .flex_none()
                        .w(px(16.))
                        .pt(px(2.))
                        .when(own, |mark| mark.child(icon("icons/check.svg", 16., ACCENT))),
                )
                .child(result)
                .into_any_element();
        }
        let message_id = message_id.to_owned();
        frame
            .hover(|frame| frame.bg(rgb(HOVER)))
            .child(
                Checkbox::new(id)
                    .checked(own)
                    .accessibility_label(label)
                    .w_full()
                    .px(px(12.))
                    .py(px(10.))
                    .cursor_pointer()
                    .child(result)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.toggle_vote(&message_id, index, cx);
                    })),
            )
            .into_any_element()
    }

    /// Opens the panel that names everyone who voted.
    fn poll_votes(&self, message: &Message, cx: &mut Context<Self>) -> Popover {
        let app = cx.weak_entity();
        let message_id = message.id.clone();
        Popover::new(SharedString::from(format!("poll-votes-{}", message.id)))
            .anchor(Anchor::TopRight)
            .trigger(
                Button::new(SharedString::from(format!("show-votes-{}", message.id)))
                    .ghost()
                    .label(self.language.copy().show_votes),
            )
            .content(move |_, _, cx| {
                app.update(cx, |app, _| app.poll_votes_panel(&message_id))
                    .unwrap_or_else(|_| div().into_any_element())
            })
    }

    fn poll_votes_panel(&self, message_id: &str) -> AnyElement {
        let poll = self
            .chat
            .iter()
            .flat_map(|chat| chat.messages.iter().flatten())
            .find(|message| message.id == message_id)
            .and_then(|message| message.poll.as_ref());
        div()
            .id("poll-voters")
            .aria_label(self.language.copy().poll_votes)
            .w(px(280.))
            .max_h(px(320.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(12.))
            .text_size(text_length(13.))
            .line_height(text_length(20.))
            .children(
                poll.iter()
                    .flat_map(|poll| &poll.options)
                    .filter(|option| !option.voters.is_empty())
                    .map(|option| {
                        div()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(option.text.clone()),
                            )
                            .child(names(&option.voters, usize::MAX))
                    }),
            )
            .into_any_element()
    }

    pub(super) fn create_poll_button(&self, cx: &mut Context<Self>) -> Button {
        message_icon_button(
            "create-poll".to_owned(),
            "icons/chart-bar.svg",
            self.language.copy().create_poll,
            ACCENT,
            false,
            cx,
        )
        .on_click(cx.listener(|app, _, window, cx| app.open_poll_form(window, cx)))
    }

    fn open_poll_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .chat
            .as_ref()
            .is_none_or(|chat| chat.poll_form.is_some())
        {
            return;
        }
        self.release_push_to_talk(cx);
        let question = Self::poll_field(window, cx);
        let options = (0..MIN_OPTIONS)
            .map(|_| Self::poll_field(window, cx))
            .collect();
        window.focus(&question.focus_handle(cx), cx);
        if let Some(chat) = &mut self.chat {
            chat.poll_form = Some(PollForm {
                question,
                options,
                focus: cx.focus_handle(),
                sending: false,
                error: None,
                retry: None,
            });
        }
        cx.notify();
    }

    fn poll_field(window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let field = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(
            &field,
            window,
            |app, field, event, window, cx| match event {
                InputEvent::PressEnter { .. } => app.leave_poll_field(field, window, cx),
                InputEvent::Focus => app.release_push_to_talk(cx),
                InputEvent::Change => cx.notify(),
                InputEvent::Blur => {}
            },
        )
        .detach();
        field
    }

    /// Enter moves on, because a poll that was sent too early cannot be edited.
    fn leave_poll_field(
        &mut self,
        field: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = self.chat.as_ref().and_then(|chat| chat.poll_form.as_ref()) else {
            return;
        };
        // The question precedes the first option.
        let next = form
            .options
            .iter()
            .position(|option| option == field)
            .map_or(0, |index| index + 1);
        if let Some(option) = form.options.get(next) {
            window.focus(&option.focus_handle(cx), cx);
        } else if !field.read(cx).value().trim().is_empty() {
            self.add_poll_option(window, cx);
        }
    }

    fn add_poll_option(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.chat.as_mut().and_then(|chat| chat.poll_form.as_mut()) else {
            return;
        };
        if form.sending || form.options.len() >= MAX_OPTIONS {
            return;
        }
        let option = Self::poll_field(window, cx);
        window.focus(&option.focus_handle(cx), cx);
        form.options.push(option);
        cx.notify();
    }

    fn remove_poll_option(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.chat.as_mut().and_then(|chat| chat.poll_form.as_mut()) else {
            return;
        };
        if form.sending || form.options.len() <= MIN_OPTIONS || index >= form.options.len() {
            return;
        }
        form.options.remove(index);
        window.focus(&form.options[index.saturating_sub(1)].focus_handle(cx), cx);
        cx.notify();
    }

    fn close_poll_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The answer to a poll on its way decides whether the form is still needed.
        if let Some(chat) = &mut self.chat
            && chat.poll_form.take_if(|form| !form.sending).is_some()
        {
            window.focus(&self.workspace_focus, cx);
            cx.notify();
        }
    }

    pub(super) fn poll_form_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // A dialog opened above the form handles its own keys.
        let closes = event.keystroke.key == "escape"
            && !self.channels_open
            && self.roles.is_none()
            && !window.has_active_dialog(cx)
            && !window.has_active_sheet(cx)
            && self
                .chat
                .as_ref()
                .is_some_and(|chat| chat.poll_form.is_some());
        if closes {
            self.close_poll_form(window, cx);
        }
        closes
    }

    fn send_poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(chat), Some(admission)) = (&mut self.chat, &self.admission) else {
            return;
        };
        let Some(form) = chat.poll_form.as_mut().filter(|form| !form.sending) else {
            return;
        };
        let Some(poll) = contents(&form.question.read(cx).value(), &form.option_texts(cx)) else {
            return;
        };
        let request_id = request_id(&mut form.retry, &poll);
        form.sending = true;
        form.error = None;
        let session = admission.session.clone();
        let channel = chat.channel_id.clone();
        let generation = chat.generation;
        let request = self.runtime.spawn(async move {
            session
                .send_poll(&channel, &poll.question, &poll.options, request_id)
                .await
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = request.await.unwrap_or(Err(Failure::Network));
            let _ = this.update_in(cx, |app, window, cx| {
                app.finish_poll(generation, result, window, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_poll(
        &mut self,
        generation: Uuid,
        result: Result<Message, Failure>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_current = self
            .chat
            .as_ref()
            .is_some_and(|chat| chat.generation == generation);
        let Some(chat) = self.chat_mut(generation) else {
            return;
        };
        let message = match result {
            Ok(message) => message,
            Err(error) => {
                if let Some(form) = &mut chat.poll_form {
                    form.sending = false;
                    form.error = Some(error);
                }
                cx.notify();
                return;
            }
        };
        chat.poll_form = None;
        let shown = chat.show_sent_message(message);
        if is_current {
            self.target_pending = false;
            self.highlight_target = false;
            window.focus(&self.workspace_focus, cx);
            self.install_history_scroll(cx);
            self.note_read(cx);
            if !(shown && self.events_connected) {
                self.chat_refresh.notify_one();
            }
        }
        cx.notify();
    }

    /// Covers the chat, so nothing outside the form can close it by accident.
    pub(super) fn poll_form_panel(
        &self,
        form: &PollForm,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let copy = self.language.copy();
        let question = form.question.read(cx).value();
        let options = form.option_texts(cx);
        let ready = !form.sending && contents(&question, &options).is_some();
        div()
            .id("poll-form")
            .role(gpui::Role::Dialog)
            .aria_label(copy.create_poll)
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgb(PANEL))
            .overflow_y_scroll()
            .p(px(18.))
            .child(
                div()
                    .w_full()
                    .max_w(px(POLL_WIDTH))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(text_length(18.))
                            .child(copy.create_poll),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(field(
                                copy.poll_question,
                                &form.question,
                                form.sending,
                                window,
                                cx,
                                copy,
                            ))
                            .children(excess(&question, MAX_QUESTION_LENGTH)),
                    )
                    .child(div().flex().flex_col().gap(px(8.)).children(
                        form.options.iter().enumerate().map(|(index, option)| {
                            self.poll_form_option(form, index, option, window, cx)
                        }),
                    ))
                    .when(form.options.len() < MAX_OPTIONS, |panel| {
                        panel.child(
                            div().flex().child(
                                outline_button("add-poll-option", cx)
                                    .label(copy.add_poll_option)
                                    .disabled(form.sending)
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.add_poll_option(window, cx);
                                    })),
                            ),
                        )
                    })
                    .when(has_duplicate(&options), |panel| {
                        panel.child(status(copy.poll_duplicate).text_color(rgb(DANGER)))
                    })
                    .children(
                        form.error.map(|error| {
                            status(self.language.failure(error)).text_color(rgb(DANGER))
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                Button::new("cancel-poll")
                                    .ghost()
                                    .label(copy.cancel)
                                    .disabled(form.sending)
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.close_poll_form(window, cx);
                                    })),
                            )
                            .child(
                                outline_button("send-poll", cx)
                                    .label(copy.send_poll)
                                    .disabled(!ready)
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.send_poll(window, cx);
                                    })),
                            ),
                    ),
            )
            .focus_trap("poll-form", &form.focus)
    }

    fn poll_form_option(
        &self,
        form: &PollForm,
        index: usize,
        option: &Entity<InputState>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let copy = self.language.copy();
        let state = option.read(cx);
        let focused = state.focus_handle(cx).is_focused(window);
        let text = state.value();
        let menu_state = option.clone();
        let number = index + 1;
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .h(px(44.))
                    .pl(px(14.))
                    .flex()
                    .items_center()
                    .rounded(px(7.))
                    .border_1()
                    .border_color(rgb(if focused { ACCENT } else { CONTROL_LINE }))
                    .bg(rgb(NAVIGATION))
                    .child(
                        div()
                            .flex_none()
                            .text_size(text_length(14.))
                            .text_color(rgb(MUTED))
                            .child(format!("{} {number}", copy.poll_option)),
                    )
                    .child(
                        Input::new(option)
                            .appearance(false)
                            .aria_label(format!("{} {number}", copy.poll_option))
                            .context_menu(move |menu, _, cx| {
                                let able = menu_state.read(cx).context_menu_capabilities();
                                text_menu(menu, able.is_editable(), able.is_copyable(), copy)
                            })
                            .disabled(form.sending),
                    )
                    .children(excess(&text, MAX_OPTION_LENGTH).map(|count| count.pr(px(12.)))),
            )
            .when(form.options.len() > MIN_OPTIONS, |row| {
                row.child(
                    message_icon_button(
                        format!("remove-poll-option-{index}"),
                        "icons/x.svg",
                        copy.remove_poll_option,
                        DANGER,
                        form.sending,
                        cx,
                    )
                    .accessibility_label(format!("{} {number}", copy.remove_poll_option))
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.remove_poll_option(index, window, cx);
                    })),
                )
            })
    }
}

/// Shows by how much a text is over its limit, which keeps the poll from being sent.
fn excess(text: &str, limit: usize) -> Option<Div> {
    too_long(text, limit).then(|| {
        div()
            .flex_none()
            .text_size(text_length(12.))
            .text_color(rgb(DANGER))
            .child(format!("{}/{limit}", text.trim().chars().count()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poll(options: &[&[&str]]) -> Poll {
        Poll {
            closed_at: None,
            options: options
                .iter()
                .map(|voters| PollOption {
                    text: "text".to_owned(),
                    voters: voters
                        .iter()
                        .map(|name| Person {
                            id: format!("id-{name}"),
                            nickname: (*name).to_owned(),
                        })
                        .collect(),
                })
                .collect(),
        }
    }

    #[test]
    fn a_person_with_two_votes_counts_once() {
        let poll = poll(&[&["Ada", "Jan"], &["Ada"], &[]]);
        assert_eq!(
            Totals::of(&poll),
            Totals {
                votes: 3,
                people: 2
            }
        );
    }

    #[test]
    fn a_click_withdraws_only_the_own_vote() {
        let mut poll = poll(&[&["Ada", "Jan"], &["Jan"]]);
        assert_eq!(next_vote(&poll, 0, "id-Ada"), Some(VoteChange::Withdraw));
        assert_eq!(next_vote(&poll, 1, "id-Ada"), Some(VoteChange::Cast));
        assert_eq!(next_vote(&poll, 2, "id-Ada"), None);
        poll.closed_at = Some("2026-12-30T12:00:00Z".to_owned());
        assert_eq!(next_vote(&poll, 0, "id-Ada"), None);
    }

    #[test]
    fn a_double_click_casts_one_vote() {
        let start = Instant::now();
        let after = |milliseconds| start + Duration::from_millis(milliseconds);
        let key = |option| ("message".to_owned(), option);
        let mut votes = Votes::default();
        assert!(votes.begin(key(0), start));
        assert!(!votes.begin(key(0), after(600)), "the answer is missing");
        votes.finish(&key(0));
        assert!(votes.begin(key(0), after(600)));
        // The answer of a fast server arrives between the two clicks.
        votes.finish(&key(0));
        assert!(!votes.begin(key(0), after(700)));
        assert!(votes.begin(key(1), after(700)), "another option");
        votes.finish(&key(1));
        assert!(votes.begin(key(1), after(1200)));
    }

    #[test]
    fn an_option_names_three_people() {
        let poll = poll(&[&["Ada", "Jan", "Ola", "Ewa", "Iga"]]);
        assert_eq!(
            names(&poll.options[0].voters, SHOWN_NAMES),
            "Ada, Jan, Ola, +2"
        );
    }

    #[test]
    fn only_a_complete_poll_can_be_sent() {
        let options = |count: usize| (0..count).map(|n| n.to_string()).collect::<Vec<_>>();
        let accepts = |question: &str, options: &[String]| contents(question, options).is_some();
        for (count, valid) in [(1, false), (2, true), (10, true), (11, false)] {
            assert_eq!(accepts("Question?", &options(count)), valid, "{count}");
        }
        let with_length = |length| vec!["ż".repeat(length), "b".to_owned()];
        assert!(accepts("Question?", &with_length(80)));
        assert!(!accepts("Question?", &with_length(81)));
        assert!(accepts(&"ż".repeat(200), &options(2)));
        assert!(!accepts(&"ż".repeat(201), &options(2)));
        assert!(!accepts("  ", &options(2)));

        let same = ["Łódź".to_owned(), " łódŹ ".to_owned()];
        assert!(has_duplicate(&same));
        assert!(!accepts("Question?", &same));
    }

    #[test]
    fn empty_options_are_skipped() {
        let options = [" a ", "", "  ", "b"].map(str::to_owned);
        assert!(!has_duplicate(&options));
        assert_eq!(
            contents(" Question? ", &options),
            Some(Contents {
                question: "Question?".to_owned(),
                options: vec!["a".to_owned(), "b".to_owned()],
            })
        );
    }

    #[test]
    fn a_pasted_tab_becomes_a_space() {
        let options = ["\ta\tb", "\t", "c"].map(str::to_owned);
        assert_eq!(
            contents("Two\nlines?", &options),
            Some(Contents {
                question: "Two lines?".to_owned(),
                options: vec!["a b".to_owned(), "c".to_owned()],
            })
        );
        assert!(has_duplicate(&["a\tb", "a b"].map(str::to_owned)));
    }

    #[test]
    fn the_same_poll_repeats_its_request() {
        let contents = |option: &str| Contents {
            question: "Question?".to_owned(),
            options: vec!["a".to_owned(), option.to_owned()],
        };
        let mut retry = None;
        let first = request_id(&mut retry, &contents("b"));
        assert_eq!(request_id(&mut retry, &contents("b")), first);
        let changed = request_id(&mut retry, &contents("c"));
        assert_ne!(changed, first);
        assert_ne!(request_id(&mut retry, &contents("b")), first);
    }
}
