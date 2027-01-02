use super::*;
use gpui::prelude::*;

impl Yapper {
    /// Shows the answers below the question. In an archived channel they are only information.
    pub(in crate::app) fn message_poll(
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
        let share = (votes as f32 / people.max(1) as f32).min(1.0);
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
        let open = self
            .chat
            .as_ref()
            .is_some_and(|chat| chat.poll_votes.as_deref() == Some(message.id.as_str()));
        let app = cx.weak_entity();
        let message_id = message.id.clone();
        let toggled_id = message.id.clone();
        Popover::new(SharedString::from(format!("poll-votes-{}", message.id)))
            .anchor(Anchor::TopRight)
            .trigger(
                Button::new(SharedString::from(format!("show-votes-{}", message.id)))
                    .ghost()
                    .label(self.language.copy().show_votes),
            )
            .open(open)
            .on_open_change(cx.listener(move |app, open: &bool, _, cx| {
                let Some(chat) = &mut app.chat else { return };
                if *open {
                    chat.poll_votes = Some(toggled_id.clone());
                } else if chat.poll_votes.as_deref() == Some(toggled_id.as_str()) {
                    chat.poll_votes = None;
                }
                cx.notify();
            }))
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
}
