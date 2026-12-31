use super::*;
use gpui::prelude::*;

impl Yapper {
    pub(in crate::app) fn create_poll_button(&self, cx: &mut Context<Self>) -> Button {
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
        } else if normalized_len(&field.read(cx).value()) > 0 {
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

    pub(in crate::app) fn poll_form_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // A dialog or popup menu opened above the form handles its own Escape.
        let closes = event.keystroke.key == "escape"
            && !self.channels_open
            && self.roles.is_none()
            && !window.has_active_dialog(cx)
            && !window.has_active_sheet(cx)
            && self
                .chat
                .as_ref()
                .and_then(|chat| chat.poll_form.as_ref())
                .is_some_and(|form| form.focus.contains_focused(window, cx));
        if closes {
            self.close_poll_form(window, cx);
        }
        closes
    }

    fn send_poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .admission
            .as_ref()
            .and_then(|admission| self.selected_text(admission))
            .is_none_or(|channel| channel.archived)
        {
            return;
        }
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
            if self.roles.is_none()
                && !self.channels_open
                && !window.has_active_dialog(cx)
                && !window.has_active_sheet(cx)
            {
                window.focus(&self.workspace_focus, cx);
            }
            self.install_history_scroll(cx);
            self.note_read(cx);
            if !(shown && self.events_connected) {
                self.chat_refresh.notify_one();
            }
        }
        cx.notify();
    }

    /// Covers the chat, so nothing outside the form can close it by accident.
    pub(in crate::app) fn poll_form_panel(
        &self,
        form: &PollForm,
        archived: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let copy = self.language.copy();
        let question = form.question.read(cx).value();
        let options: Vec<_> = form
            .options
            .iter()
            .map(|option| option.read(cx).value())
            .collect();
        let checked = check(&question, &options);
        let ready = !archived && !form.sending && checked.contents.is_some();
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
                            .children(excess(checked.question_len, MAX_QUESTION_LENGTH)),
                    )
                    .child(div().flex().flex_col().gap(px(8.)).children(
                        form.options.iter().enumerate().map(|(index, option)| {
                            self.poll_form_option(
                                form,
                                index,
                                option,
                                checked.option_lens[index],
                                window,
                                cx,
                            )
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
                    .when(archived, |panel| {
                        panel.child(status(copy.archived_chat).text_color(rgb(DANGER)))
                    })
                    .when(checked.duplicate, |panel| {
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
        length: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let copy = self.language.copy();
        let state = option.read(cx);
        let focused = state.focus_handle(cx).is_focused(window);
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
                    .children(excess(length, MAX_OPTION_LENGTH).map(|count| count.pr(px(12.)))),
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
fn excess(count: usize, limit: usize) -> Option<Div> {
    (count > limit).then(|| {
        div()
            .flex_none()
            .text_size(text_length(12.))
            .text_color(rgb(DANGER))
            .child(format!("{count}/{limit}"))
    })
}
