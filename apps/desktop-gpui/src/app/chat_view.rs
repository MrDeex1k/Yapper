use super::appearance::text_length;
use super::{
    Yapper,
    appearance::{
        ACCENT, CONTROL_LINE, DANGER, DANGER_SURFACE, HOVER, LINE, MUTED, NAVIGATION, PANEL,
        SELECTED, icon, no_menu, outline_button, with_text_menu,
    },
    chat::{Chat, Confirmation, FinalAction, HISTORY_HEADER, MAX_MESSAGE_LENGTH},
};
use crate::copy::Language;
use crate::server::{Admission, Channel, Message, attachments::MAX_FILES};
use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, ExternalPaths, Focusable, FontWeight,
    HighlightStyle, InteractiveText, MouseButton, SharedString, StyledText, UnderlineStyle,
    WeakEntity, Window, div, list, px, rgb, rgba,
};
use gpui_component::{
    Disableable, WindowExt,
    button::{Button, ButtonCustomVariant, ButtonVariants},
    input::Textarea,
    menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem},
};
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};
use yapper_message_text::Day;

impl Yapper {
    pub(super) fn text_channel(
        &self,
        channel: &Channel,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = channel.id.clone();
        let selected = self.chat.as_ref().is_some_and(|chat| chat.channel_id == id);
        let unread = self.unread.contains(&id);
        let button = Button::new(SharedString::from(format!("text-channel-{id}")))
            .custom(
                ButtonCustomVariant::new(cx)
                    .hover(rgb(HOVER).into())
                    .active(rgb(SELECTED).into()),
            )
            .w_full()
            .h(px(height))
            .px(px(7.))
            .when(selected, |button| button.bg(rgb(SELECTED)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    // The button centers its content, so the row fills it.
                    .w_full()
                    .min_w(px(0.))
                    .child(icon("icons/hash.svg", 16., MUTED))
                    .child(
                        div()
                            .truncate()
                            .text_size(text_length(13.))
                            .when(unread, |name| name.font_weight(FontWeight::SEMIBOLD))
                            .child(channel.name.clone()),
                    )
                    .when(channel.archived, |row| {
                        row.child(div().flex_1())
                            .child(icon("icons/archive.svg", 14., MUTED).flex_none())
                    })
                    .when(unread, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .size(px(7.))
                                .rounded_full()
                                .bg(rgb(ACCENT)),
                        )
                    })
                    .into_any_element(),
            )
            .when_some(
                channel_tooltip(channel.archived, unread, self.language.copy()),
                |button, text| button.tooltip(text),
            )
            .on_click(
                cx.listener(move |app, _, window, cx| app.select_text(id.clone(), window, cx)),
            );
        div().relative().child(button).when(selected, |row| {
            row.child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(4.))
                    .w(px(2.))
                    .h(px(height - 8.))
                    .rounded_full()
                    .bg(rgb(ACCENT)),
            )
        })
    }

    pub(super) fn selected_text<'a>(&self, admission: &'a Admission) -> Option<&'a Channel> {
        let chat = self.chat.as_ref()?;
        admission
            .membership
            .channels
            .iter()
            .find(|channel| channel.id == chat.channel_id)
    }

    pub(super) fn chat_view(
        &self,
        admission: &Admission,
        chat: &Chat,
        channel: &Channel,
        gutter: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let copy = self.language.copy();
        let editing_in_history = chat.edit.as_ref().is_some_and(|edit| {
            !channel.archived
                && chat
                    .messages
                    .as_ref()
                    .is_some_and(|messages| messages.iter().any(|message| message.id == edit.id))
        });
        div()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .min_w(px(0.))
            .flex()
            .flex_col()
            .when(
                !channel.archived
                    && chat.edit.is_none()
                    && chat.poll_form.is_none()
                    && !self.search.open,
                |view| {
                    view.drag_over::<ExternalPaths>(|style, _, _, _| style.bg(rgb(HOVER)))
                        .on_drop(cx.listener(|app, paths: &ExternalPaths, _, cx| {
                            app.drop_files(paths, cx);
                        }))
                },
            )
            .child(
                div()
                    .id("message-history")
                    .flex_1()
                    .min_h(px(0.))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|app, _, window, cx| {
                            if app.chat.as_ref().is_none_or(|chat| chat.edit.is_none()) {
                                window.focus(&app.workspace_focus, cx);
                            }
                        }),
                    )
                    .child(
                        list(
                            chat.history.clone(),
                            cx.processor(move |app, index: usize, window, cx| {
                                if let Some(message) = index.checked_sub(HISTORY_HEADER) {
                                    app.prepare_previews(message, cx);
                                }
                                app.history_item(index, gutter, window, cx)
                            }),
                        )
                        .size_full(),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .px(px(gutter))
                    .pb(px(12.))
                    .when(chat.opened.is_some() || chat.target.is_some(), |area| {
                        area.child(
                            div()
                                .flex()
                                .gap(px(8.))
                                .child(
                                    outline_button("back-newest", cx)
                                        .label(copy.back_to_newest)
                                        .when(chat.newer_arrived, |button| {
                                            button.child(
                                                div().size(px(7.)).rounded_full().bg(rgb(ACCENT)),
                                            )
                                        })
                                        .on_click(
                                            cx.listener(|app, _, _, cx| app.back_to_newest(cx)),
                                        ),
                                )
                                .when(chat.after != 0, |row| {
                                    row.child(
                                        outline_button("load-newer", cx)
                                            .label(copy.load_newer)
                                            .disabled(chat.loading_newer)
                                            .on_click(
                                                cx.listener(|app, _, _, cx| app.load_newer(cx)),
                                            ),
                                    )
                                }),
                        )
                    })
                    .children(
                        chat.error
                            .map(|err| status(self.language.failure(err)).text_color(rgb(DANGER))),
                    )
                    .when_some(chat.action_error, |area, error| {
                        let generation = chat.generation;
                        area.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(8.))
                                .child(status(self.language.failure(error)).text_color(rgb(DANGER)))
                                .child(
                                    outline_button("dismiss-chat-action-error", cx)
                                        .label(copy.dismiss_chat_action_error)
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            if let Some(chat) = &mut app.chat
                                                && chat.generation == generation
                                            {
                                                chat.action_error = None;
                                                cx.notify();
                                            }
                                        })),
                                ),
                        )
                    })
                    .when(!admission.credential_saved, |area| {
                        area.child(status(copy.unsaved))
                    })
                    .when(channel.archived, |area| {
                        area.child(status(copy.archived_chat))
                    })
                    .when(!channel.archived && !editing_in_history, |area| {
                        let composer = self.composer(chat, window, cx);
                        area.child(if chat.edit.is_some() {
                            message_action_panel(ACCENT).child(composer)
                        } else {
                            composer
                        })
                    }),
            )
            .when_some(chat.poll_form.as_ref(), |view, form| {
                view.child(self.poll_form_panel(form, channel.archived, window, cx))
            })
            .when(self.search.open, |view| view.child(self.search_panel(cx)))
    }

    /// Draws the header or one message, as only the visible part of the history is laid out.
    fn history_item(
        &self,
        index: usize,
        gutter: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (Some(admission), Some(chat)) = (&self.admission, &self.chat) else {
            return div().into_any_element();
        };
        let item = div().w_full().px(px(gutter));
        let Some(index) = index.checked_sub(HISTORY_HEADER) else {
            return item
                .pt(px(16.))
                .children(
                    self.history_header(
                        chat,
                        self.selected_text(admission)
                            .is_some_and(|channel| channel.archived),
                        cx,
                    ),
                )
                .into_any_element();
        };
        let messages = chat.messages.as_deref().unwrap_or_default();
        let Some(message) = messages.get(index) else {
            return item.into_any_element();
        };
        let archived = self
            .selected_text(admission)
            .is_none_or(|channel| channel.archived);
        let sent = message.created_at.map(local_time);
        let older = index.checked_sub(1).map(|index| &messages[index]);
        let previous = older.and_then(|entry| entry.created_at).map(local_time);
        let new_day = sent
            .as_ref()
            .filter(|sent| previous.is_none_or(|previous| previous.date() != sent.date()));
        let grouped = new_day.is_none()
            && older.is_some_and(|entry| {
                entry.author_id == message.author_id
                    && entry
                        .created_at
                        .zip(message.created_at)
                        .is_some_and(|(a, b)| {
                            (0..=300_000_000_000).contains(&(b.as_nanosecond() - a.as_nanosecond()))
                        })
            });
        item.when(index + 1 == messages.len(), |item| item.pb(px(12.)))
            .when(chat.missing_index() == Some(index), |item| {
                item.child(
                    div()
                        .id("missing-message")
                        .role(gpui::Role::Status)
                        .aria_label(self.language.copy().message_missing)
                        .track_focus(&self.target_focus)
                        .child(status(self.language.copy().message_missing)),
                )
            })
            .children(new_day.map(|sent| day_heading(day(sent).heading(self.language.into()))))
            .child(self.message_row(
                message,
                sent.as_ref(),
                grouped,
                admission,
                chat,
                archived,
                window,
                cx,
            ))
            .when(
                chat.missing_index() == Some(messages.len()) && index + 1 == messages.len(),
                |item| {
                    item.child(
                        div()
                            .id("missing-message")
                            .role(gpui::Role::Status)
                            .aria_label(self.language.copy().message_missing)
                            .track_focus(&self.target_focus)
                            .child(status(self.language.copy().message_missing)),
                    )
                },
            )
            .into_any_element()
    }

    fn history_header(
        &self,
        chat: &Chat,
        archived: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let copy = self.language.copy();
        let Some(messages) = &chat.messages else {
            return chat
                .error
                .is_none()
                .then(|| status(copy.loading_chat).into_any_element());
        };
        if chat.before != 0 {
            return Some(
                outline_button("load-older", cx)
                    .label(copy.load_older)
                    .disabled(chat.loading_older)
                    .on_click(cx.listener(|app, _, _, cx| app.load_older(cx)))
                    .into_any_element(),
            );
        }
        if messages.is_empty() && chat.target.is_some() {
            return Some(
                div()
                    .id("missing-message")
                    .role(gpui::Role::Status)
                    .aria_label(copy.message_missing)
                    .track_focus(&self.target_focus)
                    .child(status(copy.message_missing))
                    .into_any_element(),
            );
        }
        messages.is_empty().then(|| {
            div()
                .pt(px(44.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(44.))
                        .rounded(px(10.))
                        .bg(rgb(HOVER))
                        .child(icon("icons/hash.svg", 28., MUTED)),
                )
                .child(
                    div()
                        .mt(px(12.))
                        .text_size(text_length(24.))
                        .child(copy.empty_chat),
                )
                .when(!archived, |empty| {
                    empty.child(status(copy.empty_chat_description).mt(px(6.)))
                })
                .into_any_element()
        })
    }

    fn composer(&self, chat: &Chat, window: &Window, cx: &mut Context<Self>) -> Div {
        let copy = self.language.copy();
        let input = self.message_input.read(cx);
        let focused = input.focus_handle(cx).is_focused(window);
        let value = input.value();
        let body = value.trim();
        let too_long = body.chars().count() > MAX_MESSAGE_LENGTH;
        let editing = chat.edit.is_some();
        let submit = outline_button("send-message", cx)
            .label(if editing { copy.save_edit } else { copy.send })
            .when(editing, |button| button.font_weight(FontWeight::SEMIBOLD))
            .disabled(!chat.can_submit(body))
            .on_click(cx.listener(|app, _, window, cx| app.send_chat(window, cx)));
        // A right click on a button must not open the text menu of the box around it.
        let buttons = || {
            div()
                .flex()
                .flex_none()
                .gap(px(8.))
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        };
        let app = cx.weak_entity();
        let field = div()
            .flex()
            .items_end()
            .gap(px(if editing { 14. } else { 8. }))
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(if focused { ACCENT } else { CONTROL_LINE }))
            .bg(rgb(if editing { NAVIGATION } else { PANEL }))
            .px(px(14.))
            .py(px(8.))
            .when(!editing, |field| {
                field.child(
                    buttons()
                        .child(
                            message_icon_button(
                                "add-files".to_owned(),
                                "icons/paperclip.svg",
                                copy.add_files,
                                ACCENT,
                                chat.files.len() >= MAX_FILES,
                                cx,
                            )
                            .on_click(cx.listener(|app, _, _, cx| app.pick_files(cx))),
                        )
                        .child(self.create_poll_button(cx)),
                )
            })
            .child(
                div().flex_1().min_w(px(0.)).child(
                    Textarea::new(&self.message_input)
                        .on_paste(move |item, _, cx| {
                            app.update(cx, |app, cx| app.paste_files(item, cx))
                                .unwrap_or(false)
                        })
                        .context_menu(no_menu)
                        .aria_label(copy.message_placeholder)
                        .appearance(false)
                        .disabled(editing && chat.sending),
                ),
            );
        let area = div()
            .flex()
            .flex_col()
            .gap(px(if editing { 10. } else { 6. }));
        let area = if editing {
            area.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(text_length(14.))
                    .child(icon("icons/pencil.svg", 15., ACCENT))
                    .child(copy.edit_message),
            )
            .child(with_text_menu(field, &self.message_input, copy))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        outline_button("cancel-edit", cx)
                            .label(copy.cancel)
                            .disabled(chat.sending)
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.cancel_edit(window, cx);
                            })),
                    )
                    .child(submit),
            )
        } else {
            area.when(!chat.files.is_empty(), |area| {
                area.child(self.draft_files(chat, cx))
            })
            .child(with_text_menu(
                field.child(buttons().child(submit)),
                &self.message_input,
                copy,
            ))
        };
        area.when(too_long, |area| {
            area.child(status(copy.message_too_long).text_color(rgb(DANGER)))
        })
        .children(
            chat.send_error
                .map(|err| status(self.language.failure(err)).text_color(rgb(DANGER))),
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one row needs the whole chat state"
    )]
    fn message_row(
        &self,
        message: &Message,
        sent: Option<&ZonedDateTime>,
        grouped: bool,
        admission: &Admission,
        chat: &Chat,
        archived: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let own = admission.membership.participant.id == message.author_id;
        let staff = matches!(
            admission.membership.participant.role.as_str(),
            "owner" | "moderator"
        );
        let copy = self.language.copy();
        let editing = !archived && chat.edit.as_ref().is_some_and(|edit| edit.id == message.id);
        let confirmation = chat
            .confirmation
            .as_ref()
            .filter(|asked| asked.message_id == message.id);
        let is_poll = message.poll.is_some();
        let is_open_poll = message
            .poll
            .as_ref()
            .is_some_and(|poll| poll.closed_at.is_none());
        let time = sent.map(|sent| clock(sent, self.language));
        // The button and a right click open the same menu.
        let actions = {
            let body = message.body.clone();
            let id = message.id.clone();
            let owner = cx.weak_entity();
            let sending = chat.sending;
            move |mut menu: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
                if !body.is_empty() {
                    let body = body.clone();
                    menu = menu.item(PopupMenuItem::new(copy.copy_message).on_click(
                        move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(body.clone()));
                        },
                    ));
                }
                if own && !archived && !sending && is_open_poll {
                    menu = menu.item(final_action_item(
                        copy.close_poll,
                        owner.clone(),
                        id.clone(),
                        FinalAction::ClosePoll,
                    ));
                }
                if own && !archived && !sending && !is_poll {
                    let id = id.clone();
                    let owner = owner.clone();
                    menu = menu.item(PopupMenuItem::new(copy.edit_message).on_click(
                        move |_, window, cx| {
                            let _ = owner.update(cx, |app, cx| app.edit_message(&id, window, cx));
                        },
                    ));
                }
                if (own || staff) && !sending {
                    menu = menu.item(final_action_item(
                        copy.delete_message,
                        owner.clone(),
                        id.clone(),
                        FinalAction::Delete,
                    ));
                }
                menu
            }
        };
        let controls = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(22.))
            .gap(px(2.))
            .when(staff && !own, |controls| {
                controls.child(self.moderation_button(message, cx))
            })
            .when(
                !message.body.is_empty() || ((own || staff) && !chat.sending),
                |controls| {
                    controls.child(
                        message_icon_button(
                            format!("message-actions-{}", message.id),
                            "icons/ellipsis.svg",
                            copy.message_actions,
                            ACCENT,
                            false,
                            cx,
                        )
                        .dropdown_menu(actions.clone()),
                    )
                },
            );
        let controls = match self.reaction_button(message, chat, archived, cx) {
            Some(button) => controls.child(button),
            // Keeps the other controls in the same column as in rows with the button.
            None => controls.child(div().flex_none().w(px(32.))),
        };
        let header = (!grouped).then(|| {
            div()
                .flex()
                .items_center()
                .min_w(px(0.))
                .min_h(px(24.))
                .child(
                    div()
                        .min_w(px(0.))
                        .text_size(text_length(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate()
                        .child(message.nickname.clone()),
                )
                .children(time.clone().map(|time| {
                    div()
                        .flex_none()
                        .mx(px(6.))
                        .text_size(text_length(12.))
                        .text_color(rgb(MUTED))
                        .child(time)
                }))
        });
        message_row(
            message,
            // The gutter keeps the time of a continued message, which has no header.
            // The day period after the space does not fit there.
            grouped.then(|| {
                time.as_deref()
                    .and_then(|time| time.split(' ').next())
                    .unwrap_or_default()
                    .to_owned()
            }),
            &self.preferences,
            div()
                .flex_1()
                .min_w(px(0.))
                .children(header)
                .when(!editing && !message.body.is_empty(), |content| {
                    content.child(
                        div()
                            .when(!grouped, |body| body.mt(px(2.)))
                            .max_w(px(720.))
                            .text_size(text_length(14.))
                            .line_height(text_length(22.))
                            .child(message_body(message)),
                    )
                })
                .when(editing, |content| {
                    content
                        .child(message_action_panel(ACCENT).child(self.composer(chat, window, cx)))
                })
                .when_some(message.poll.as_ref(), |content, poll| {
                    let own_id = &admission.membership.participant.id;
                    content.child(self.message_poll(message, poll, own_id, archived, cx))
                })
                .when(!message.attachments.is_empty(), |content| {
                    content.child(self.message_files(message, cx))
                })
                .when(!message.reactions.is_empty(), |content| {
                    let own_id = &admission.membership.participant.id;
                    content.child(self.reaction_row(message, own_id, archived, cx))
                })
                .when_some(confirmation, |content, asked| {
                    content.child(self.confirmation_panel(message, asked, cx))
                }),
            controls,
        )
        .id(SharedString::from(format!("message-{}", message.id)))
        .when(chat.target == Some(message.sequence), |row| {
            row.role(gpui::Role::ListItem)
                .aria_label(format!("{}: {}", message.nickname, message.body))
                .track_focus(&self.target_focus)
                .when(self.highlight_target, |row| {
                    row.bg(rgb(SELECTED)).border_l_2().border_color(rgb(ACCENT))
                })
        })
        // The text field opens its own menu while the message is edited.
        .map(|row| {
            if editing {
                row.into_any_element()
            } else {
                row.context_menu(actions).into_any_element()
            }
        })
    }

    fn confirmation_panel(
        &self,
        message: &Message,
        asked: &Confirmation,
        cx: &mut Context<Self>,
    ) -> Div {
        let copy = self.language.copy();
        let (question, label) = match asked.action {
            FinalAction::Delete if message.attachments.is_empty() => {
                (copy.confirm_message_delete, copy.delete_message)
            }
            FinalAction::Delete => (copy.confirm_message_delete_files, copy.delete_message),
            FinalAction::ClosePoll => (copy.confirm_close_poll, copy.close_poll),
        };
        let asked = asked.clone();
        message_action_panel(DANGER)
            .child(div().text_size(text_length(14.)).child(question))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        Button::new("confirm-action")
                            .custom(
                                ButtonCustomVariant::new(cx)
                                    .foreground(rgb(DANGER).into())
                                    .color(rgb(DANGER_SURFACE).into())
                                    .hover(rgb(HOVER).into()),
                            )
                            .label(label)
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.confirm_action(&asked, cx);
                            })),
                    )
                    .child(
                        Button::new("cancel-action")
                            .ghost()
                            .label(copy.cancel)
                            .on_click(cx.listener(|app, _, _, cx| {
                                if let Some(chat) = &mut app.chat {
                                    chat.confirmation = None;
                                    cx.notify();
                                }
                            })),
                    ),
            )
    }

    fn moderation_button(&self, message: &Message, cx: &mut Context<Self>) -> impl IntoElement {
        let copy = self.language.copy();
        let app = cx.weak_entity();
        let id = message.id.clone();
        let author = message.author_id.clone();
        message_icon_button(
            format!("message-moderate-{id}"),
            "icons/shield.svg",
            copy.moderate_participant,
            ACCENT,
            false,
            cx,
        )
        .dropdown_menu(move |mut menu, _, _| {
            for (action, label) in [
                ("kick", copy.kick),
                ("mute", copy.force_mute),
                ("unmute", copy.remove_mute),
                ("ban", copy.ban),
            ] {
                menu = menu.item(confirm_item(
                    label,
                    copy,
                    app.clone(),
                    author.clone(),
                    action,
                ));
            }
            menu
        })
    }
}

/// A button keeps only its last tooltip, so one text covers both states of a channel.
fn channel_tooltip(archived: bool, unread: bool, copy: &crate::copy::Copy) -> Option<SharedString> {
    match (archived, unread) {
        (true, true) => Some(format!("{} {}", copy.archived_chat, copy.unread).into()),
        (true, false) => Some(copy.archived_chat.into()),
        (false, true) => Some(copy.unread.into()),
        (false, false) => None,
    }
}

/// Asks below the message before the action, because it cannot be undone.
fn final_action_item(
    label: &'static str,
    app: WeakEntity<Yapper>,
    message_id: String,
    action: FinalAction,
) -> PopupMenuItem {
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        let _ = app.update(cx, |app, cx| {
            let Some(chat) = &app.chat else { return };
            if chat.sending
                || !chat
                    .messages
                    .as_ref()
                    .is_some_and(|items| items.iter().any(|item| item.id == message_id))
            {
                return;
            }
            app.cancel_edit(window, cx);
            if let Some(chat) = &mut app.chat {
                chat.confirmation = Some(Confirmation {
                    message_id: message_id.clone(),
                    action,
                });
                cx.notify();
            }
        });
    })
}

fn confirm_item(
    label: &'static str,
    copy: &'static crate::copy::Copy,
    app: gpui::WeakEntity<Yapper>,
    participant_id: String,
    action: &'static str,
) -> PopupMenuItem {
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        let participant_id = participant_id.clone();
        let app = app.clone();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let app = app.clone();
            let participant_id = participant_id.clone();
            dialog
                .title(label)
                .confirm()
                .button_props(
                    gpui_component::dialog::DialogButtonProps::default()
                        .ok_text(copy.confirm)
                        .cancel_text(copy.cancel),
                )
                .on_ok(move |_, _, cx| {
                    let _ = app.update(cx, |app, cx| {
                        app.moderate_participant(participant_id.clone(), action, cx)
                    });
                    true
                })
        });
    })
}

pub(super) fn status(text: &'static str) -> Div {
    div()
        .text_size(text_length(13.))
        .line_height(text_length(21.))
        .text_color(rgb(MUTED))
        .child(text)
}

pub(super) fn message_icon_button(
    id: String,
    glyph: &'static str,
    label: &'static str,
    accent: u32,
    disabled: bool,
    cx: &App,
) -> Button {
    let group = SharedString::from(id);
    Button::new(group.clone())
        .group(group.clone())
        .custom(
            ButtonCustomVariant::new(cx)
                .hover(rgba((accent << 8) | 0x38).into())
                .active(rgba((accent << 8) | 0x55).into()),
        )
        .flex_none()
        .size(px(32.))
        .p_0()
        .when(!disabled, |button| button.cursor_pointer())
        .disabled(disabled)
        .child(
            icon(glyph, 14., MUTED)
                .when(!disabled, |glyph| {
                    glyph.group_hover(group, |style| style.text_color(rgb(accent)))
                })
                .into_any_element(),
        )
        .tooltip(label)
}

fn message_action_panel(accent: u32) -> Div {
    div()
        .relative()
        .mt(px(10.))
        .w_full()
        .max_w(px(544.))
        .min_w(px(0.))
        .flex()
        .flex_col()
        .gap(px(12.))
        .px(px(14.))
        .py(px(12.))
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(LINE))
        .bg(rgb(PANEL))
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(5.))
                .bottom(px(5.))
                .w(px(3.))
                .rounded_full()
                .bg(rgb(accent)),
        )
}

/// The time of a message in the clock format of the chosen language.
fn clock(sent: &ZonedDateTime, language: Language) -> String {
    let format = match language {
        Language::English => "%-I:%M %p",
        Language::Polish => "%H:%M",
    };
    sent.strftime(format).to_string()
}

fn local_time(sent: Timestamp) -> ZonedDateTime {
    sent.to_zoned_datetime(TimeZone::system())
}

fn day(time: &ZonedDateTime) -> Day {
    Day {
        year: time.year().into(),
        month: time.month().unsigned_abs(),
        day: time.day().unsigned_abs(),
        weekday: time.weekday().to_monday_zero_offset().unsigned_abs(),
    }
}

fn day_heading(text: String) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .py(px(10.))
        .text_size(text_length(12.))
        .text_color(rgb(MUTED))
        .child(div().flex_1().h(px(1.)).bg(rgb(LINE)))
        .child(text)
        .child(div().flex_1().h(px(1.)).bg(rgb(LINE)))
}

/// Shows the text of a message with links that open in the browser.
fn message_body(message: &Message) -> InteractiveText {
    let links = yapper_message_text::links(&message.body);
    let style = HighlightStyle {
        color: Some(rgb(ACCENT).into()),
        underline: Some(UnderlineStyle {
            thickness: px(1.),
            ..UnderlineStyle::default()
        }),
        ..HighlightStyle::default()
    };
    let addresses: Vec<String> = links
        .iter()
        .map(|link| message.body[link.clone()].to_owned())
        .collect();
    InteractiveText::new(
        SharedString::from(format!("message-body-{}", message.id)),
        StyledText::new(message.body.clone())
            .with_highlights(links.iter().map(|link| (link.clone(), style))),
    )
    .on_click(links, move |index, _, cx| cx.open_url(&addresses[index]))
}

fn message_row(
    message: &Message,
    continued: Option<String>,
    preferences: &super::Preferences,
    content: Div,
    controls: Div,
) -> Div {
    let initial: String = message
        .nickname
        .chars()
        .take(1)
        .flat_map(char::to_uppercase)
        .collect();
    div()
        .flex()
        .gap(px(13.))
        .py(px(if preferences.dense_chat {
            2.
        } else if continued.is_some() {
            3.
        } else {
            10.
        }))
        .child(match continued {
            Some(time) => div()
                .flex_none()
                .w(px(34.))
                .text_center()
                .text_size(text_length(10.))
                .line_height(text_length(22.))
                .text_color(rgb(MUTED))
                .child(time),
            None => div()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .size(px(34.))
                .rounded_full()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(text_length(13.))
                .bg(rgb(if preferences.neutral_avatars {
                    SELECTED
                } else {
                    super::appearance::avatar_color(&message.author_id)
                }))
                .child(initial),
        })
        .child(content)
        .child(controls)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_follows_the_language() {
        let sent = "2026-12-26T13:05:00[UTC]".parse().unwrap();
        assert_eq!(clock(&sent, Language::English), "1:05 PM");
        assert_eq!(clock(&sent, Language::Polish), "13:05");
    }

    #[test]
    fn an_unread_archived_channel_tells_both() {
        let copy = Language::English.copy();
        assert_eq!(channel_tooltip(false, false, copy), None);
        assert_eq!(
            channel_tooltip(true, true, copy).as_deref(),
            Some("This channel is archived. New messages")
        );
    }
}
