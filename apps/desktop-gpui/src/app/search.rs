//! Search text and results live only in this session's memory.
use super::{
    Yapper,
    appearance::{
        ACCENT, DANGER, LINE, MUTED, PANEL, SELECTED, no_menu, outline_button, text_length,
        with_text_menu,
    },
    chat_view::message_icon_button,
};
use crate::server::{Failure, SearchPage, SearchResult, Segment};
use gpui::prelude::*;
use gpui::{
    Context, FocusHandle, Focusable, FontWeight, HighlightStyle, KeyDownEvent, SharedString,
    StyledText, UnderlineStyle, Window, div, px, rgb,
};
use gpui_component::{
    Disableable, FocusTrapElement, WindowExt,
    button::{Button, ButtonVariants},
    input::Input,
};
use uuid::Uuid;

#[derive(Default)]
pub(super) struct Search {
    pub(super) open: bool,
    channels: std::collections::HashMap<String, String>,
    transfer: Option<super::attachments::Transfer>,
    query: String,
    channel: Option<String>,
    this_channel: bool,
    results: Vec<SearchResult>,
    before: i64,
    loading: bool,
    submitted: bool,
    error: Option<Failure>,
    request: Option<Uuid>,
    selected: Option<usize>,
    return_focus: Option<FocusHandle>,
    scroll: gpui::ScrollHandle,
}

impl Search {
    fn open_panel(&mut self, has_channel: bool, blocked: bool) -> bool {
        if self.open || !has_channel || blocked {
            return false;
        }
        self.open = true;
        true
    }

    pub(super) fn invalidate(&mut self) {
        self.transfer = None;
        self.request = None;
        self.query.clear();
        self.channel = None;
        self.results.clear();
        self.before = 0;
        self.loading = false;
        self.submitted = false;
        self.error = None;
        self.selected = None;
    }

    pub(super) fn channel_changed(&mut self, id: &str) {
        if self.this_channel && self.channel.as_deref() != Some(id) {
            self.invalidate();
        }
    }

    pub(super) fn index_channels(&mut self, channels: &[crate::server::Channel]) {
        self.channels = channels
            .iter()
            .filter(|c| c.kind == "text")
            .map(|c| (c.id.clone(), c.name.clone()))
            .collect();
    }

    fn begin(&mut self, query: String, channel: Option<String>, more: bool) -> Uuid {
        let token = Uuid::new_v4();
        if !more {
            self.invalidate();
        }
        self.query = query;
        self.channel = channel;
        self.error = None;
        self.submitted = true;
        self.loading = true;
        self.request = Some(token);
        token
    }

    fn finish(&mut self, token: Uuid, answer: Result<SearchPage, Failure>) {
        if self.request != Some(token) {
            return;
        }
        self.transfer = None;
        self.loading = false;
        match answer {
            Ok(page) => {
                self.results.extend(page.results);
                self.before = page.before;
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn visible_results(&self) -> Vec<&SearchResult> {
        self.results
            .iter()
            .filter(|result| self.channels.contains_key(&result.channel_id))
            .collect()
    }

    fn retryable(&self) -> bool {
        matches!(self.error, Some(Failure::Network | Failure::RateLimited))
    }
}

impl Yapper {
    pub(super) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let has_channel = self.admission.is_some() && self.chat.is_some();
        let blocked = self.channels_open
            || self.roles.is_some()
            || self.chat.as_ref().is_some_and(|chat| {
                chat.reaction_picker.is_some()
                    || chat.poll_votes.is_some()
                    || chat.confirmation.is_some()
                    || chat.poll_form.is_some()
            })
            || window.has_active_dialog(cx)
            || window.has_active_sheet(cx);
        if self.search.open_panel(has_channel, blocked) {
            if let Some(admission) = &self.admission {
                self.search.index_channels(&admission.membership.channels);
            }
            self.search.return_focus = window.focused(cx);
            self.release_push_to_talk(cx);
            window.focus(&self.search_input.focus_handle(cx), cx);
            cx.notify();
            true
        } else if self.search.open && !blocked {
            window.focus(&self.search_input.focus_handle(cx), cx);
            true
        } else {
            false
        }
    }

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.open = false;
        window.focus(
            self.search
                .return_focus
                .as_ref()
                .unwrap_or(&self.workspace_focus),
            cx,
        );
        cx.notify();
    }

    pub(super) fn submit_search(&mut self, more: bool, cx: &mut Context<Self>) {
        if !self.search.open || (more && (self.search.loading || self.search.before == 0)) {
            return;
        }
        let Some(admission) = &self.admission else {
            return;
        };
        let query = if more {
            self.search.query.clone()
        } else {
            self.search_input.read(cx).value().trim().to_owned()
        };
        let channel = if more {
            self.search.channel.clone()
        } else if self.search.this_channel {
            self.chat.as_ref().map(|chat| chat.channel_id.clone())
        } else {
            None
        };
        let before = if more { self.search.before } else { 0 };
        let token = self.search.begin(query.clone(), channel.clone(), more);
        let len = query.chars().count();
        if !(3..=100).contains(&len) {
            self.search.finish(token, Err(Failure::Refused));
            cx.notify();
            return;
        }
        let session = admission.session.clone();
        let request = self.runtime.spawn(async move {
            session
                .search_messages(&query, channel.as_deref(), before)
                .await
        });
        self.search.transfer = Some(super::attachments::Transfer::new(&request));
        cx.spawn(async move |this, cx| {
            let answer = request.await.unwrap_or(Err(Failure::Network));
            let _ = this.update(cx, |app, cx| {
                app.search.finish(token, answer);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn choose_result(
        &mut self,
        channel: String,
        sequence: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.admission.as_ref().is_some_and(|a| {
            a.membership
                .channels
                .iter()
                .any(|c| c.id == channel && c.kind == "text")
        }) {
            return;
        }
        self.select_search_target(channel, sequence, window, cx);
        self.search.open = false;
        self.target_pending = true;
        self.highlight_target = true;
        cx.notify();
    }

    pub(super) fn search_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = &event.keystroke;
        if key.key == "k"
            && key.modifiers.control
            && !key.modifiers.alt
            && !key.modifiers.platform
            && !key.modifiers.shift
        {
            return self.open_search(window, cx);
        }
        // A dialog opened above the panel handles its own keys.
        if !self.search.open || window.has_active_dialog(cx) || window.has_active_sheet(cx) {
            return false;
        }
        match key.key.as_str() {
            "escape" => self.close_search(window, cx),
            "down" | "up" => {
                let len = self.search.visible_results().len();
                if len > 0 {
                    self.search.selected = Some(match (self.search.selected, key.key.as_str()) {
                        (Some(i), "up") => i.min(len - 1).saturating_sub(1),
                        (Some(i), _) => (i + 1).min(len - 1),
                        (None, "up") => len - 1,
                        _ => 0,
                    });
                    if let Some(index) = self.search.selected {
                        self.search.scroll.scroll_to_item(index);
                    }
                    cx.notify();
                }
            }
            // On a button of the panel, Enter presses that button.
            "enter"
                if self.search.selected.is_some()
                    && (self.search_input.focus_handle(cx).is_focused(window)
                        || self.search_focus.is_focused(window)) =>
            {
                if let Some(result) = self
                    .search
                    .visible_results()
                    .get(self.search.selected.unwrap())
                {
                    let (channel, sequence) = (result.channel_id.clone(), result.sequence);
                    self.choose_result(channel, sequence, window, cx);
                }
            }
            "pagedown" => self.submit_search(true, cx),
            _ => return false,
        }
        true
    }

    pub(super) fn search_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let copy = self.language.copy();
        let results = self.search.visible_results();
        let tz = jiff::tz::TimeZone::system();
        div()
            .id("message-search-panel")
            .role(gpui::Role::Dialog)
            .aria_label(copy.search_messages)
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgb(PANEL))
            .flex()
            .flex_col()
            .p(px(18.))
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(copy.search_messages)
                    .child(
                        message_icon_button(
                            "close-search".into(),
                            "icons/x.svg",
                            copy.close,
                            ACCENT,
                            false,
                            cx,
                        )
                        .on_click(cx.listener(|app, _, window, cx| app.close_search(window, cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(with_text_menu(
                        div().flex_1().min_w(px(0.)).child(
                            Input::new(&self.search_input)
                                .h(px(32.))
                                .context_menu(no_menu)
                                .aria_label(copy.search_messages),
                        ),
                        &self.search_input,
                        copy,
                    ))
                    .child(
                        outline_button("submit-search", cx)
                            .h(px(32.))
                            .label(copy.search_messages)
                            .on_click(cx.listener(|app, _, _, cx| app.submit_search(false, cx))),
                    ),
            )
            .child(
                div().flex().gap(px(8.)).children(
                    [
                        (false, copy.search_all_channels),
                        (true, copy.search_this_channel),
                    ]
                    .into_iter()
                    .map(|(scope, label)| {
                        Button::new(if scope { "search-this" } else { "search-all" })
                            .ghost()
                            .h(px(32.))
                            .label(label)
                            .when(self.search.this_channel == scope, |b| b.bg(rgb(SELECTED)))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                if app.search.this_channel != scope {
                                    app.search.this_channel = scope;
                                    app.search.invalidate();
                                }
                                cx.notify();
                            }))
                    }),
                ),
            )
            .when(
                !self.search.submitted || self.search.error == Some(Failure::Refused),
                |panel| panel.child(copy.search_hint),
            )
            .when(self.search.loading && results.is_empty(), |panel| {
                panel.child(copy.search_loading)
            })
            .when(
                self.search.submitted
                    && !self.search.loading
                    && self.search.error.is_none()
                    && self.search.before == 0
                    && results.is_empty(),
                |panel| panel.child(copy.search_empty),
            )
            .child(
                div()
                    .id("search-results")
                    .track_scroll(&self.search.scroll)
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .children(results.iter().enumerate().map(|(i, result)| {
                        let (channel, sequence) = (result.channel_id.clone(), result.sequence);
                        let name = &self.search.channels[&channel];
                        div()
                            .id(SharedString::from(format!("search-result-{sequence}")))
                            .py(px(10.))
                            .px(px(8.))
                            .border_b_1()
                            .border_color(rgb(LINE))
                            .cursor_pointer()
                            .role(gpui::Role::Button)
                            .aria_label(format!(
                                "# {name} · {} · {}",
                                result.nickname,
                                result
                                    .excerpt
                                    .iter()
                                    .map(|s| s.text.as_str())
                                    .collect::<String>()
                            ))
                            .when(self.search.selected == Some(i), |row| {
                                row.bg(rgb(SELECTED)).aria_active_descendant()
                            })
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.))
                                    .text_size(text_length(12.))
                                    .text_color(rgb(MUTED))
                                    .child(format!(
                                        "# {name} · {} · {}",
                                        result.nickname,
                                        result_time(result.created_at, &tz, self.language)
                                    )),
                            )
                            .child(segments(&result.excerpt))
                            .when_some(result.file_name.as_ref(), |row, name| {
                                row.child(segments(name))
                            })
                            .on_click(cx.listener(move |app, _, window, cx| {
                                app.choose_result(channel.clone(), sequence, window, cx)
                            }))
                    })),
            )
            .when_some(
                self.search.error.filter(|error| *error != Failure::Refused),
                |panel, error| {
                    panel.child(
                        div()
                            .text_color(rgb(DANGER))
                            .child(self.language.failure(error)),
                    )
                },
            )
            .when(self.search.retryable(), |panel| {
                panel.child(
                    outline_button("retry-search", cx)
                        .label(copy.retry_search)
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.submit_search(app.search.before != 0, cx)
                        })),
                )
            })
            .when(self.search.loading && !results.is_empty(), |panel| {
                panel.child(copy.search_loading)
            })
            .when(self.search.before != 0, |panel| {
                panel.child(
                    outline_button("more-search", cx)
                        .label(copy.search_more)
                        .disabled(self.search.loading)
                        .on_click(cx.listener(|app, _, _, cx| app.submit_search(true, cx))),
                )
            })
            // The window handles Tab before `search_key` sees it.
            .focus_trap("message-search-panel", &self.search_focus)
    }
}

fn result_time(
    value: Option<jiff::Timestamp>,
    tz: &jiff::tz::TimeZone,
    language: crate::copy::Language,
) -> String {
    value
        .map(|timestamp| {
            timestamp
                .to_zoned_datetime(tz.clone())
                .strftime(match language {
                    crate::copy::Language::English => "%b %-d, %Y, %-I:%M %p",
                    crate::copy::Language::Polish => "%d.%m.%Y, %H:%M",
                })
                .to_string()
        })
        .unwrap_or_default()
}

fn segments(parts: &[Segment]) -> StyledText {
    let mut text = String::new();
    let mut ranges = Vec::new();
    for part in parts {
        let start = text.len();
        text.push_str(&part.text);
        if part.r#match {
            ranges.push(start..text.len());
        }
    }
    StyledText::new(text).with_highlights(ranges.into_iter().map(|range| {
        (
            range,
            HighlightStyle {
                font_weight: Some(FontWeight::BOLD),
                underline: Some(UnderlineStyle {
                    thickness: px(1.),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn result(sequence: i64) -> SearchResult {
        SearchResult {
            sequence,
            channel_id: "channel".into(),
            nickname: "Ada".into(),
            created_at: None,
            excerpt: vec![],
            file_name: None,
        }
    }
    #[test]
    fn an_open_overlay_blocks_search_and_keeps_its_previous_results() {
        let mut search = Search::default();
        let token = search.begin("retained".into(), None, false);
        assert!(search.loading);
        search.finish(
            token,
            Ok(SearchPage {
                results: vec![result(10)],
                before: 0,
            }),
        );
        for (has_channel, blocked) in [(false, false), (true, true), (false, true)] {
            assert!(!search.open_panel(has_channel, blocked));
            assert!(!search.open);
            assert_eq!(search.results[0].sequence, 10);
            assert_eq!(search.request, Some(token));
        }
        assert!(search.open_panel(true, false));
        assert!(
            !search.open_panel(true, false),
            "opening an open panel does not replace its focus return"
        );
    }

    #[test]
    fn closing_keeps_results_but_edits_and_channel_switches_cancel_them() {
        let mut search = Search::default();
        assert!(!search.this_channel);
        assert!(!search.submitted);
        assert!(search.request.is_none());
        let token = search.begin("submitted".into(), None, false);
        search.finish(
            token,
            Ok(SearchPage {
                results: vec![result(10)],
                before: 10,
            }),
        );
        search.selected = Some(0);
        search.open = false;
        search.open = true;
        assert_eq!(search.results.len(), 1);
        let pending = search.begin("submitted".into(), None, true);
        search.invalidate();
        search.finish(
            pending,
            Ok(SearchPage {
                results: vec![result(9)],
                before: 9,
            }),
        );
        assert!(search.results.is_empty());
        assert_eq!(search.before, 0);
        assert!(search.selected.is_none() && search.request.is_none());
        assert!(!search.submitted && !search.loading);
        search.this_channel = true;
        search.begin("word".into(), Some("old".into()), false);
        search.channel_changed("new");
        assert!(!search.submitted);
    }

    #[test]
    fn removed_channels_are_hidden_without_destroying_other_results() {
        let mut search = Search {
            results: vec![result(10)],
            ..Default::default()
        };
        assert!(search.visible_results().is_empty());
        let channel = serde_json::from_value(
            serde_json::json!({"id":"channel", "name":"General", "kind":"text", "archived":false}),
        )
        .unwrap();
        search.index_channels(&[channel]);
        assert_eq!(search.visible_results().len(), 1);
        assert_eq!(search.results.len(), 1);
    }

    #[test]
    fn stale_answers_and_failed_pagination_keep_newer_results() {
        let mut search = Search::default();
        let first = search.begin("first".into(), None, false);
        let second = search.begin("second".into(), None, false);
        search.finish(
            second,
            Ok(SearchPage {
                results: vec![result(10)],
                before: 10,
            }),
        );
        search.finish(
            first,
            Ok(SearchPage {
                results: vec![result(20)],
                before: 20,
            }),
        );
        assert_eq!(search.results[0].sequence, 10);
        let more = search.begin("second".into(), None, true);
        search.finish(more, Err(Failure::Network));
        assert_eq!(search.results.len(), 1);
        assert!(search.retryable());
        search.finish(more, Err(Failure::Refused));
        assert!(!search.retryable());
    }
}
