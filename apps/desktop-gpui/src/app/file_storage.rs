//! The owner's limit on the space that files in messages may use.

use super::{
    Yapper,
    appearance::{DANGER, MUTED, text_length},
    view::field,
};
use crate::{
    copy::Language,
    server::{Failure, Session, attachments::AttachmentStorage},
};
use gpui::prelude::*;
use gpui::{Context, Entity, Window, div, px, rgb};
use gpui_component::{WindowExt, dialog::DialogButtonProps, input::InputState};
use tokio::runtime::Handle;

const GIGABYTE: f64 = (1024 * 1024 * 1024) as f64;

/// The largest limit that the server accepts, in GB.
const MAX_GIGABYTES: f64 = 1024. * 1024.;

/// Reads a limit in GB as bytes. Both decimal separators are accepted.
fn parse_limit(text: &str) -> Result<u64, Failure> {
    let limit: f64 = text
        .trim()
        .replace(',', ".")
        .parse()
        .map_err(|_| Failure::StorageLimit)?;
    if !(0. ..=MAX_GIGABYTES).contains(&limit) {
        return Err(Failure::StorageLimit);
    }
    Ok((limit * GIGABYTE).round() as u64)
}

fn format_limit(bytes: u64, language: Language) -> String {
    let limit = (bytes as f64 / GIGABYTE).to_string();
    match language {
        Language::English => limit,
        Language::Polish => limit.replace('.', ","),
    }
}

impl Yapper {
    /// Reads the present limit, then shows the form with it.
    pub(super) fn open_file_storage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self
            .admission
            .as_ref()
            .map(|admission| admission.session.clone())
        else {
            return;
        };
        self.error = None;
        let reader = session.clone();
        let storage = self
            .runtime
            .spawn(async move { reader.attachment_storage().await });
        cx.spawn_in(window, async move |this, cx| {
            let storage = storage.await.unwrap_or(Err(Failure::Network));
            let _ = this.update_in(cx, |app, window, cx| {
                if app.admission.is_none() {
                    return;
                }
                match storage {
                    Ok(storage) => app.show_file_storage(session, storage, window, cx),
                    Err(failure) => app.error = Some(failure),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn show_file_storage(
        &mut self,
        session: Session,
        storage: AttachmentStorage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.release_push_to_talk(cx);
        let language = self.language;
        let copy = language.copy();
        let runtime = self.runtime.clone();
        let form = cx.new(|cx| {
            let limit = cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(format_limit(storage.limit_bytes, language))
            });
            FileStorageForm {
                runtime,
                session,
                language,
                used: storage.used_bytes,
                limit,
                state: FormState::Editing(None),
            }
        });
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let saved = form.read(cx).state == FormState::Saved;
            let (submitted, cancelled) = (form.clone(), form.clone());
            let dialog = dialog.title(copy.file_storage).child(form.clone());
            let dialog = if saved { dialog } else { dialog.confirm() };
            dialog
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(if saved { copy.close } else { copy.save_edit })
                        .cancel_text(copy.cancel),
                )
                .on_ok(move |_, _, cx| {
                    submitted.update(cx, |form, cx| {
                        if form.state == FormState::Saved {
                            return true;
                        }
                        form.submit(cx);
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

struct FileStorageForm {
    runtime: Handle,
    session: Session,
    language: Language,
    used: u64,
    limit: Entity<InputState>,
    state: FormState,
}

impl FileStorageForm {
    fn submit(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.state, FormState::Editing(_)) {
            return;
        }
        cx.notify();
        let limit = match parse_limit(&self.limit.read(cx).value()) {
            Ok(limit) => limit,
            Err(failure) => {
                self.state = FormState::Editing(Some(failure));
                return;
            }
        };
        self.state = FormState::Saving;
        let session = self.session.clone();
        let result = self
            .runtime
            .spawn(async move { session.set_attachment_storage(limit).await });
        cx.spawn(async move |this, cx| {
            let result = result.await.unwrap_or(Err(Failure::Network));
            let _ = this.update(cx, |form, cx| {
                form.state = match result {
                    Ok(_) => FormState::Saved,
                    Err(failure) => FormState::Editing(Some(failure)),
                };
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for FileStorageForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let copy = self.language.copy();
        let content = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .text_size(text_length(13.))
            .line_height(text_length(20.));
        let failure = match self.state {
            FormState::Saved => return content.child(copy.file_storage_saved),
            FormState::Editing(failure) => failure,
            FormState::Saving => None,
        };
        content
            .child(div().text_color(rgb(MUTED)).child(copy.file_storage_hint))
            .child(format!(
                "{}: {}",
                copy.file_storage_used,
                self.language.file_size(self.used)
            ))
            .child(field(
                copy.file_storage_limit,
                &self.limit,
                self.state == FormState::Saving,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limit_accepts_both_separators_and_rejects_the_rest() {
        for (text, expected) in [
            ("5", Ok(5 << 30)),
            (" 0,5 ", Ok(1 << 29)),
            ("0.5", Ok(1 << 29)),
            ("0", Ok(0)),
            ("1048576", Ok(1 << 50)),
            ("1048577", Err(Failure::StorageLimit)),
            ("-1", Err(Failure::StorageLimit)),
            ("NaN", Err(Failure::StorageLimit)),
            ("", Err(Failure::StorageLimit)),
        ] {
            assert_eq!(parse_limit(text), expected, "limit {text:?}");
        }
        assert_eq!(format_limit(1 << 29, Language::Polish), "0,5");
        assert_eq!(format_limit(5 << 30, Language::English), "5");
    }
}
