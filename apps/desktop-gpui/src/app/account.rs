//! Account actions: changing the password and ending sessions.

use super::{
    Yapper,
    appearance::{DANGER, MUTED, text_length},
    view::field,
};
use crate::{
    copy::Language,
    server::{Failure, Session},
};
use gpui::prelude::*;
use gpui::{Anchor, AppContext, Context, Entity, Window, div, px, rgb};
use gpui_component::{
    WindowExt,
    button::{Button, ButtonVariant, ButtonVariants},
    dialog::DialogButtonProps,
    input::InputState,
    menu::{DropdownMenu, PopupMenuItem},
};
use tokio::runtime::Handle;

/// Which sessions a sign-out ends.
#[derive(Clone, Copy)]
pub(super) enum SignOut {
    ThisDevice,
    Everywhere,
}

impl Yapper {
    pub(super) fn account_menu(
        &self,
        session: &Session,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let copy = self.language.copy();
        let app = cx.entity().downgrade();
        let session = session.clone();
        let sign_out_disabled = self.session_request_pending || self.call.is_some();
        Button::new("account")
            .ghost()
            .label(copy.account)
            .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
                let (password, device, everywhere) = (app.clone(), app.clone(), app.clone());
                let session = session.clone();
                menu.item(PopupMenuItem::new(copy.change_password).on_click(
                    move |_, window, cx| {
                        let _ = password.update(cx, |app, cx| {
                            app.open_password_form(session.clone(), window, cx);
                        });
                    },
                ))
                .item(
                    PopupMenuItem::new(copy.sign_out)
                        .disabled(sign_out_disabled)
                        .on_click(move |_, window, cx| {
                            let _ = device.update(cx, |app, cx| {
                                app.sign_out(SignOut::ThisDevice, window, cx);
                            });
                        }),
                )
                .item(
                    PopupMenuItem::new(copy.sign_out_everywhere)
                        .disabled(sign_out_disabled)
                        .on_click(move |_, window, cx| {
                            let app = everywhere.clone();
                            window.open_alert_dialog(cx, move |dialog, _, _| {
                                let app = app.clone();
                                dialog
                                    .title(copy.sign_out_everywhere)
                                    .description(copy.sign_out_everywhere_notice)
                                    .confirm()
                                    .button_props(
                                        DialogButtonProps::default()
                                            .ok_text(copy.sign_out_everywhere)
                                            .ok_variant(ButtonVariant::Danger)
                                            .cancel_text(copy.cancel),
                                    )
                                    .on_ok(move |_, window, cx| {
                                        let _ = app.update(cx, |app, cx| {
                                            app.sign_out(SignOut::Everywhere, window, cx);
                                        });
                                        true
                                    })
                            });
                        }),
                )
            })
    }

    fn open_password_form(
        &mut self,
        session: Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.release_push_to_talk(cx);
        let language = self.language;
        let copy = language.copy();
        let runtime = self.runtime.clone();
        let form = cx.new(|cx| PasswordForm::new(runtime, session, language, window, cx));
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let saved = form.read(cx).state == FormState::Saved;
            let (submitted, cancelled) = (form.clone(), form.clone());
            let dialog = dialog.title(copy.change_password).child(form.clone());
            let dialog = if saved { dialog } else { dialog.confirm() };
            dialog
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(if saved {
                            copy.close
                        } else {
                            copy.change_password
                        })
                        .cancel_text(copy.cancel),
                )
                .on_ok(move |_, window, cx| {
                    submitted.update(cx, |form, cx| {
                        if form.state == FormState::Saved {
                            return true;
                        }
                        form.submit(window, cx);
                        false
                    })
                })
                .on_cancel(move |_, _, cx| cancelled.read(cx).state != FormState::Saving)
        });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FormState {
    Editing(Option<Failure>),
    Saving,
    Saved,
}

struct PasswordForm {
    runtime: Handle,
    session: Session,
    language: Language,
    current: Entity<InputState>,
    replacement: Entity<InputState>,
    repeated: Entity<InputState>,
    state: FormState,
}

impl PasswordForm {
    fn new(
        runtime: Handle,
        session: Session,
        language: Language,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut masked = || cx.new(|cx| InputState::new(window, cx).masked(true));
        Self {
            runtime,
            session,
            language,
            current: masked(),
            replacement: masked(),
            repeated: masked(),
            state: FormState::Editing(None),
        }
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.state, FormState::Editing(_)) {
            return;
        }
        let [current, replacement, repeated] = [&self.current, &self.replacement, &self.repeated]
            .map(|input| input.read(cx).value().to_string());
        cx.notify();
        if let Err(failure) = check_replacement(&replacement, &repeated) {
            self.state = FormState::Editing(Some(failure));
            return;
        }
        self.state = FormState::Saving;
        let session = self.session.clone();
        let result = self
            .runtime
            .spawn(async move { session.change_password(&current, &replacement).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = result.await.unwrap_or(Err(Failure::Network));
            let _ = this.update(cx, |form, cx| {
                form.state = match result {
                    Ok(()) => FormState::Saved,
                    Err(failure) => FormState::Editing(Some(failure)),
                };
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for PasswordForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let copy = self.language.copy();
        let content = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .text_size(text_length(13.))
            .line_height(text_length(20.));
        if self.state == FormState::Saved {
            return content.child(copy.password_changed);
        }
        let saving = self.state == FormState::Saving;
        let failure = match self.state {
            FormState::Editing(failure) => failure,
            FormState::Saving | FormState::Saved => None,
        };
        let hint = |text: &'static str| div().text_color(rgb(MUTED)).child(text);
        content
            .child(hint(copy.change_password_notice))
            .child(field(
                copy.current_password,
                &self.current,
                saving,
                window,
                cx,
                copy,
            ))
            .child(field(
                copy.new_password,
                &self.replacement,
                saving,
                window,
                cx,
                copy,
            ))
            .child(hint(copy.password_hint))
            .child(field(
                copy.repeat_password,
                &self.repeated,
                saving,
                window,
                cx,
                copy,
            ))
            .children(failure.map(|failure| {
                div()
                    .text_color(rgb(DANGER))
                    .child(self.language.failure(failure))
            }))
    }
}

fn check_replacement(replacement: &str, repeated: &str) -> Result<(), Failure> {
    if replacement != repeated {
        return Err(Failure::PasswordMismatch);
    }
    if !(12..=128).contains(&replacement.chars().count()) {
        return Err(Failure::NewPassword);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_password_must_match_and_have_an_allowed_length() {
        let longest = "ż".repeat(128);
        let too_long = "a".repeat(129);
        for (replacement, repeated, expected) in [
            ("twelve chars", "twelve chars", Ok(())),
            (longest.as_str(), longest.as_str(), Ok(())),
            ("eleven char", "eleven char", Err(Failure::NewPassword)),
            (
                too_long.as_str(),
                too_long.as_str(),
                Err(Failure::NewPassword),
            ),
            (
                "twelve chars",
                "twelve charz",
                Err(Failure::PasswordMismatch),
            ),
        ] {
            assert_eq!(check_replacement(replacement, repeated), expected);
        }
    }
}
