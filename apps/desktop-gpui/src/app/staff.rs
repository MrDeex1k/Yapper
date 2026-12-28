use super::{
    Yapper,
    appearance::{DANGER, text_length, text_menu},
};
use crate::server::{Channel, Failure, MemberPage};
use gpui::prelude::*;
use gpui::{Anchor, AppContext, Context, Div, Entity, Task, WeakEntity, Window, div, px, rgb};
use gpui_component::{
    WindowExt,
    button::{Button, ButtonVariants},
    dialog::{DialogButtonProps, DialogId},
    input::{Input, InputState},
    menu::{DropdownMenu, PopupMenuItem},
};
use reqwest::Method;
use serde_json::{Value, json};

type App = WeakEntity<Yapper>;

pub(super) fn staff(role: &str) -> bool {
    matches!(role, "owner" | "moderator")
}

#[derive(Default)]
pub(super) struct Roles {
    page: Option<MemberPage>,
    pending: bool,
    filter: &'static str,
    search: String,
    request: u64,
}

impl Yapper {
    pub(super) fn catalog_menu(&self, role: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let copy = self.language.copy();
        let app = cx.entity().downgrade();
        let owner = role == "owner";
        Button::new("staff-catalog")
            .ghost()
            .label(copy.manage_channels)
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, _, _| {
                for (label, path, kind) in [
                    (copy.new_text_channel, "/api/v1/channels", Some("text")),
                    (copy.new_voice_channel, "/api/v1/channels", Some("voice")),
                    (copy.new_category, "/api/v1/categories", None),
                ] {
                    menu = menu.item(name_item(
                        label,
                        "",
                        path.into(),
                        Method::POST,
                        kind,
                        copy,
                        app.clone(),
                    ));
                }
                if owner {
                    let (app, storage) = (app.clone(), app.clone());
                    menu = menu.item(PopupMenuItem::new(copy.file_storage).on_click(
                        move |_, window, cx| {
                            let _ = storage.update(cx, |app, cx| app.open_file_storage(window, cx));
                        },
                    ));
                    menu = menu.item(PopupMenuItem::new(copy.members_and_roles).on_click(
                        move |_, _, cx| {
                            let _ = app.update(cx, |app, cx| {
                                if app.roles.is_none() {
                                    app.search.open = false;
                                    app.roles = Some(Roles::default());
                                    app.load_roles("", cx);
                                }
                            });
                        },
                    ));
                }
                menu
            })
    }

    pub(super) fn category_actions(
        &self,
        id: &str,
        name: &str,
        index: usize,
        count: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let copy = self.language.copy();
        let app = cx.entity().downgrade();
        let path = format!("/api/v1/categories/{id}");
        let title = name.to_owned();
        Button::new(gpui::SharedString::from(format!("category-actions-{id}")))
            .ghost()
            .compact()
            .label("⋯")
            .tooltip(copy.manage_channels)
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, _, _| {
                menu = menu.item(name_item(
                    copy.rename,
                    &title,
                    path.clone(),
                    Method::POST,
                    None,
                    copy,
                    app.clone(),
                ));
                for (direction, label, enabled) in [
                    (-1, copy.move_up, index > 0),
                    (1, copy.move_down, index + 1 < count),
                ] {
                    if enabled {
                        menu = menu.item(mutation_item(
                            label,
                            format!("{path}/move"),
                            Method::POST,
                            json!({"direction":direction}),
                            app.clone(),
                        ));
                    }
                }
                menu
            })
    }

    pub(super) fn channel_actions(
        &self,
        channel: &Channel,
        role: &str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let copy = self.language.copy();
        let app = cx.entity().downgrade();
        let membership = &self
            .admission
            .as_ref()
            .expect("workspace requires membership")
            .membership;
        let siblings: Vec<_> = membership
            .channels
            .iter()
            .filter(|item| item.kind == channel.kind && item.category_id == channel.category_id)
            .collect();
        let index = siblings
            .iter()
            .position(|item| item.id == channel.id)
            .unwrap_or(0);
        let count = siblings.len();
        let categories: Vec<_> = std::iter::once((String::new(), copy.uncategorized.to_owned()))
            .chain(
                membership
                    .categories
                    .iter()
                    .map(|category| (category.id.clone(), category.name.clone())),
            )
            .filter(|(id, _)| id != &channel.category_id)
            .collect();
        let path = format!("/api/v1/channels/{}", channel.id);
        let title = channel.name.clone();
        let archived = channel.archived;
        let owner = role == "owner";
        Button::new(gpui::SharedString::from(format!(
            "channel-actions-{}",
            channel.id
        )))
        .ghost()
        .compact()
        .label("⋯")
        .tooltip(copy.manage_channels)
        .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, _, _| {
            menu = menu.item(name_item(
                copy.rename,
                &title,
                path.clone(),
                Method::PATCH,
                None,
                copy,
                app.clone(),
            ));
            for (category, name) in &categories {
                menu = menu.item(mutation_item(
                    format!("{} · {name}", copy.move_to_category),
                    path.clone(),
                    Method::PATCH,
                    json!({"categoryId":category}),
                    app.clone(),
                ));
            }
            for (direction, label, enabled) in [
                (-1, copy.move_up, index > 0),
                (1, copy.move_down, index + 1 < count),
            ] {
                if enabled {
                    menu = menu.item(mutation_item(
                        label,
                        format!("{path}/move"),
                        Method::POST,
                        json!({"direction":direction}),
                        app.clone(),
                    ));
                }
            }
            if !archived {
                menu = menu.item(confirm_item(
                    copy.archive_channel,
                    &title,
                    format!("{path}/archive"),
                    copy,
                    app.clone(),
                ));
            }
            if owner {
                menu = menu.item(confirm_item(
                    copy.delete_channel,
                    &title,
                    format!("{path}/delete"),
                    copy,
                    app.clone(),
                ));
            }
            menu
        })
    }

    pub(super) fn voice_peer_actions(
        &self,
        identity: &str,
        channel: &str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let copy = self.language.copy();
        let identity = identity.to_owned();
        let channel = channel.to_owned();
        Button::new(gpui::SharedString::from(format!(
            "voice-actions-{identity}"
        )))
        .ghost()
        .compact()
        .label("⋯")
        .tooltip(copy.participant_actions)
        .on_click(cx.listener(move |app, _, window, cx| {
            app.load_voice_actions(identity.clone(), channel.clone(), window, cx);
        }))
    }

    fn load_voice_actions(
        &mut self,
        identity: String,
        channel: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((target, _)) = identity.split_once(':') else {
            return;
        };
        let Ok(target) = uuid::Uuid::parse_str(target) else {
            return;
        };
        let Some(admission) = self.admission.as_ref() else {
            return;
        };
        let session = admission.session.clone();
        let origin = session.origin();
        let actor = admission.membership.participant.id.clone();
        self.voice_actions_request = self.voice_actions_request.wrapping_add(1);
        let request = self.voice_actions_request;
        let job = self.runtime.spawn(async move {
            session
                .staff_members(&format!("/api/v1/participants?target={target}"))
                .await
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await.unwrap_or(Err(Failure::Network));
            let _ = this.update_in(cx, |app, window, cx| {
                if app.voice_actions_request != request {
                    return;
                }
                let Some(admission) = app.admission.as_ref().filter(|admission| {
                    admission.session.origin() == origin
                        && admission.membership.participant.id == actor
                }) else {
                    return;
                };
                let role = admission.membership.participant.role.as_str();
                if !staff(role)
                    || !app.call.as_ref().is_some_and(|call| {
                        call.channel_id == channel
                            && call.peers.iter().any(|peer| peer.identity == identity)
                    })
                {
                    return;
                }
                let member = match result {
                    Ok(page) => page.members.into_iter().find(|member| {
                        !member.banned
                            && member.id != actor
                            && member.role != "owner"
                            && (role == "owner" || member.role == "participant")
                    }),
                    Err(error) => {
                        app.error = Some(error);
                        cx.notify();
                        return;
                    }
                };
                let copy = app.language.copy();
                let app = cx.entity().downgrade();
                window.open_dialog(cx, move |dialog, _, _| {
                    let Some(member) = &member else {
                        return dialog
                            .title(copy.participant_actions)
                            .child(copy.no_voice_actions);
                    };
                    let (label, action) = if member.mic_muted {
                        (copy.remove_mute, "unmute")
                    } else {
                        (copy.force_mute, "mute")
                    };
                    let target = format!("/api/v1/participants/{}", member.id);
                    dialog.title(member.nickname.clone()).child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(voice_action_button(
                                "voice-mute-action",
                                label,
                                format!("{target}/moderate"),
                                json!({"action":action}),
                                app.clone(),
                            ))
                            .child(voice_action_button(
                                "voice-remove-action",
                                copy.remove_from_voice,
                                format!("{target}/remove-from-voice"),
                                json!({"channelId":channel,"mediaIdentity":identity}),
                                app.clone(),
                            )),
                    )
                });
            });
        })
        .detach();
    }

    pub(super) fn roles_view(&self, cx: &mut Context<Self>) -> Div {
        let copy = self.language.copy();
        let mut body = div()
            .id("staff-role-directory")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(16.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(copy.members_and_roles)
                    .child(
                        Button::new("close-roles")
                            .ghost()
                            .label(copy.cancel)
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.roles = None;
                                cx.notify();
                            })),
                    ),
            )
            .child({
                let state = self.staff_search.clone();
                Input::new(&self.staff_search).context_menu(move |menu, _, cx| {
                    let able = state.read(cx).context_menu_capabilities();
                    text_menu(menu, able.is_editable(), able.is_copyable(), copy)
                })
            });
        if let Some(roles) = &self.roles {
            body = body.child(
                div().flex().gap(px(6.)).children(
                    [
                        ("", copy.search_roles),
                        ("participant", copy.participant),
                        ("moderator", copy.moderator),
                    ]
                    .into_iter()
                    .map(|(filter, label)| {
                        Button::new(gpui::SharedString::from(format!("roles-filter-{filter}")))
                            .ghost()
                            .label(label)
                            .on_click(cx.listener(move |app, _, _, cx| {
                                if let Some(roles) = &mut app.roles {
                                    roles.filter = filter;
                                    roles.search =
                                        app.staff_search.read(cx).value().trim().to_owned();
                                    roles.page = None;
                                }
                                app.load_roles("", cx);
                            }))
                    }),
                ),
            );
            if !roles.pending
                && let Some(page) = &roles.page
            {
                body = body.children(page.members.iter().map(|member| {
                    let app = cx.entity().downgrade();
                    let path = format!("/api/v1/participants/{}/moderate", member.id);
                    let moderator = member.role == "moderator";
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(member.nickname.clone())
                                .child(format!(
                                    "{} · {}",
                                    if moderator {
                                        copy.moderator
                                    } else {
                                        copy.participant
                                    },
                                    member.id
                                )),
                        )
                        .child(
                            Button::new(gpui::SharedString::from(format!(
                                "role-action-{}",
                                member.id
                            )))
                            .ghost()
                            .label(if moderator {
                                copy.revoke_moderator
                            } else {
                                copy.grant_moderator
                            })
                            .on_click(move |_, _, cx| {
                                let action = if moderator {
                                    "revoke_moderator"
                                } else {
                                    "grant_moderator"
                                };
                                let _ = app.update(cx, |app, cx| {
                                    app.staff_mutation(
                                        path.clone(),
                                        Method::POST,
                                        json!({"action":action}),
                                        cx,
                                    )
                                });
                            }),
                        )
                }));
                if !page.next.is_empty() {
                    let next = page.next.clone();
                    body = body.child(
                        Button::new("more-roles")
                            .ghost()
                            .label(copy.more_roles)
                            .on_click(cx.listener(move |app, _, _, cx| app.load_roles(&next, cx))),
                    );
                }
            }
        }
        div().flex().flex_col().flex_1().min_h(px(0.)).child(body)
    }

    fn load_roles(&mut self, cursor: &str, cx: &mut Context<Self>) {
        let (Some(admission), Some(roles)) = (&self.admission, &mut self.roles) else {
            return;
        };
        if admission.membership.participant.role != "owner" {
            self.roles = None;
            cx.notify();
            return;
        }
        self.staff_revision += 1;
        let request = self.staff_revision;
        roles.request = request;
        roles.pending = true;
        let session = admission.session.clone();
        let mut params = url::form_urlencoded::Serializer::new(String::new());
        params
            .append_pair("view", "roles")
            .append_pair("after", cursor)
            .append_pair("q", &roles.search)
            .append_pair("role", roles.filter);
        let path = format!("/api/v1/participants?{}", params.finish());
        let job = self
            .runtime
            .spawn(async move { session.staff_members(&path).await });
        cx.spawn(async move |this, cx| {
            let result = job.await.unwrap_or(Err(Failure::Network));
            let _ = this.update(cx, |app, cx| {
                let Some(roles) = &mut app.roles else { return };
                if roles.request != request {
                    return;
                }
                roles.pending = false;
                match result {
                    Ok(page) => roles.page = Some(page),
                    Err(error) => app.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Sends a staff change and reports its failure in the main window.
    fn staff_mutation(
        &mut self,
        path: String,
        method: Method,
        body: Value,
        cx: &mut Context<Self>,
    ) {
        let request = self.staff_request(path, method, body, cx);
        cx.spawn(async move |this, cx| {
            if let Some(error) = request.await {
                let _ = this.update(cx, |app, cx| {
                    app.error = Some(error);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Sends a staff change and returns its failure.
    ///
    /// A result that arrives after the user left the server is dropped.
    fn staff_request(
        &mut self,
        path: String,
        method: Method,
        body: Value,
        cx: &mut Context<Self>,
    ) -> Task<Option<Failure>> {
        let Some(admission) = &self.admission else {
            return Task::ready(None);
        };
        let session = admission.session.clone();
        let origin = session.origin();
        let id = admission.membership.participant.id.clone();
        let voice_target = body["channelId"]
            .as_str()
            .zip(body["mediaIdentity"].as_str())
            .map(|(channel, identity)| (channel.to_owned(), identity.to_owned()));
        let job = self
            .runtime
            .spawn(async move { session.staff_mutation(method, &path, body).await });
        cx.spawn(async move |this, cx| {
            let result = job.await.unwrap_or(Err(Failure::Network));
            this.update(cx, |app, cx| {
                if !app.admission.as_ref().is_some_and(|admission| {
                    admission.session.origin() == origin
                        && admission.membership.participant.id == id
                }) {
                    return None;
                }
                cx.notify();
                match result {
                    Ok(()) => {
                        app.catalog_refresh.notify_one();
                        if app.roles.is_some() {
                            app.load_roles("", cx);
                        }
                        None
                    }
                    Err(error) => {
                        if error == Failure::VoiceTargetGone
                            && let Some((channel, identity)) = voice_target
                            && let Some(call) =
                                app.call.as_mut().filter(|call| call.channel_id == channel)
                        {
                            call.peers.retain(|peer| peer.identity != identity);
                        }
                        Some(error)
                    }
                }
            })
            .ok()
            .flatten()
        })
    }
}

/// A name dialog that stays open until the server accepts the name.
struct NameForm {
    input: Entity<InputState>,
    dialog: Option<DialogId>,
    sending: bool,
    error: Option<Failure>,
}

fn voice_action_button(
    id: &'static str,
    label: &'static str,
    path: String,
    body: Value,
    app: App,
) -> Button {
    Button::new(id)
        .ghost()
        .label(label)
        .on_click(move |_, window, cx| {
            window.close_dialog(cx);
            let _ = app.update(cx, |app, cx| {
                app.staff_mutation(path.clone(), Method::POST, body.clone(), cx);
            });
        })
}

fn mutation_item(
    label: impl Into<gpui::SharedString>,
    path: String,
    method: Method,
    body: Value,
    app: App,
) -> PopupMenuItem {
    PopupMenuItem::new(label).on_click(move |_, _, cx| {
        let _ = app.update(cx, |app, cx| {
            app.staff_mutation(path.clone(), method.clone(), body.clone(), cx)
        });
    })
}

fn confirm_item(
    label: &'static str,
    name: &str,
    path: String,
    copy: &'static crate::copy::Copy,
    app: App,
) -> PopupMenuItem {
    let name = name.to_owned();
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        let (app, path, name) = (app.clone(), path.clone(), name.clone());
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (app, path) = (app.clone(), path.clone());
            dialog
                .title(format!("{label} · {name}"))
                .confirm()
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(copy.confirm)
                        .cancel_text(copy.cancel),
                )
                .on_ok(move |_, _, cx| {
                    let _ = app.update(cx, |app, cx| {
                        app.staff_mutation(path.clone(), Method::POST, json!({}), cx)
                    });
                    true
                })
        });
    })
}

fn name_item(
    label: &'static str,
    name: &str,
    path: String,
    method: Method,
    kind: Option<&'static str>,
    copy: &'static crate::copy::Copy,
    app: App,
) -> PopupMenuItem {
    let name = name.to_owned();
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(name.clone(), window, cx);
            state
        });
        let form = cx.new(|_| NameForm {
            input,
            dialog: None,
            sending: false,
            error: None,
        });
        let (app, path, method) = (app.clone(), path.clone(), method.clone());
        let shown = form.clone();
        let dialog = window.open_alert_dialog(cx, move |dialog, _, cx| {
            let (app, path, method, form) =
                (app.clone(), path.clone(), method.clone(), shown.clone());
            let state = shown.read(cx);
            let error = state.error.zip(app.upgrade()).map(|(error, app)| {
                div()
                    .text_size(text_length(13.))
                    .text_color(rgb(DANGER))
                    .child(app.read(cx).language.failure(error))
            });
            dialog
                .title(label)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child({
                            let input = state.input.clone();
                            Input::new(&state.input)
                                .context_menu(move |menu, _, cx| {
                                    let able = input.read(cx).context_menu_capabilities();
                                    text_menu(menu, able.is_editable(), able.is_copyable(), copy)
                                })
                                .disabled(state.sending)
                        })
                        .children(error),
                )
                .confirm()
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(copy.confirm)
                        .cancel_text(copy.cancel),
                )
                .on_ok(move |_, window, cx| {
                    let state = form.read(cx);
                    let name = state.input.read(cx).value().trim().to_owned();
                    if state.sending || name.is_empty() || name.chars().count() > 64 {
                        return false;
                    }
                    let body = match kind {
                        Some(kind) => json!({"name":name,"kind":kind}),
                        None => json!({"name":name}),
                    };
                    let Ok(request) = app.update(cx, |app, cx| {
                        app.staff_request(path.clone(), method.clone(), body, cx)
                    }) else {
                        return true;
                    };
                    form.update(cx, |form, _| {
                        form.sending = true;
                        form.error = None;
                    });
                    window.refresh();
                    let form = form.clone();
                    window
                        .spawn(cx, async move |cx| {
                            let error = request.await;
                            let _ = cx.update(|window, cx| {
                                let dialog = form.update(cx, |form, _| {
                                    form.sending = false;
                                    form.error = error;
                                    form.dialog
                                });
                                if let Some(dialog) = dialog.filter(|_| error.is_none()) {
                                    window.close_dialog_by_id(dialog, cx);
                                }
                                window.refresh();
                            });
                        })
                        .detach();
                    false
                })
        });
        form.update(cx, |form, _| form.dialog = Some(dialog));
    })
}
