use super::{
    Yapper,
    appearance::{
        ACCENT, HOVER, LINE, MUTED, NAVIGATION, PANEL, SELECTED, TEXT, icon, text_length,
    },
    chat::Chat,
    chat_view::message_icon_button,
};
use crate::{
    copy::Language,
    server::{Message, Person, Reaction, ReactionChange},
};
use gpui::prelude::*;
use gpui::{Anchor, AnyElement, Context, Div, SharedString, div, px, rgb, rgba};
use gpui_component::{
    button::{Button, ButtonCustomVariant, ButtonVariants},
    popover::Popover,
    tooltip::Tooltip,
};
use serde::Deserialize;
use std::sync::LazyLock;

/// The first choices of the shared list are offered without opening the rest.
const QUICK_CHOICES: usize = 6;

/// A tooltip stays readable; the reaction panel lists everyone.
const TOOLTIP_NAMES: usize = 12;

/// The panel fits eight choices in a row.
const PANEL_WIDTH: f32 = 8. * CHOICE_SIZE;
const CHOICE_SIZE: f32 = 36.;

#[derive(Deserialize)]
struct Choice {
    emoji: String,
    en: String,
    pl: String,
}

/// The emoji that the server accepts, in the order that every client shows.
static CHOICES: LazyLock<Vec<Choice>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../../packages/api/reactions.json"))
        .expect("the bundled list of reactions is valid")
});

/// The open panel with the emoji for one message.
pub(super) struct ReactionPicker {
    pub(super) message_id: String,
    choices: Choices,
}

impl ReactionPicker {
    pub(super) fn new(message_id: String) -> Self {
        Self {
            message_id,
            choices: Choices::Quick,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choices {
    Quick,
    All,
}

impl Choices {
    fn list(self) -> &'static [Choice] {
        match self {
            Self::Quick => &CHOICES[..QUICK_CHOICES],
            Self::All => &CHOICES,
        }
    }
}

/// Returns the spoken name of an emoji.
fn name(emoji: &str, language: Language) -> &str {
    CHOICES
        .iter()
        .find(|choice| choice.emoji == emoji)
        .map_or(emoji, |choice| match language {
            Language::English => &choice.en,
            Language::Polish => &choice.pl,
        })
}

/// Lists people up to the limit, and then only their number.
pub(super) fn names(people: &[Person], limit: usize) -> String {
    let mut names: Vec<_> = people
        .iter()
        .take(limit)
        .map(|person| person.nickname.as_str())
        .collect();
    let rest = format!("+{}", people.len() - names.len());
    if names.len() < people.len() {
        names.push(&rest);
    }
    names.join(", ")
}

fn includes(reaction: &Reaction, participant_id: &str) -> bool {
    reaction
        .participants
        .iter()
        .any(|person| person.id == participant_id)
}

fn reacted(message: &Message, emoji: &str, participant_id: &str) -> bool {
    message
        .reactions
        .iter()
        .any(|reaction| reaction.emoji == emoji && includes(reaction, participant_id))
}

/// Decides what a click on the emoji does for the participant.
pub(super) fn next_change(message: &Message, emoji: &str, participant_id: &str) -> ReactionChange {
    if reacted(message, emoji, participant_id) {
        ReactionChange::Withdraw
    } else {
        ReactionChange::Add
    }
}

impl Yapper {
    /// Shows the reactions below a message. In an archived channel they are only information.
    pub(super) fn reaction_row(
        &self,
        message: &Message,
        own_id: &str,
        archived: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .mt(px(8.))
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .children(message.reactions.iter().map(|reaction| {
                self.reaction_chip(message, reaction, includes(reaction, own_id), archived, cx)
            }))
    }

    fn reaction_chip(
        &self,
        message: &Message,
        reaction: &Reaction,
        own: bool,
        archived: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = SharedString::from(format!("reaction-{}-{}", message.id, reaction.emoji));
        let people = SharedString::from(names(&reaction.participants, TOOLTIP_NAMES));
        let label = format!("{}: {people}", name(&reaction.emoji, self.language));
        let content = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .text_size(text_length(15.))
                    .child(reaction.emoji.clone()),
            )
            .child(
                div()
                    .text_size(text_length(12.))
                    .text_color(rgb(if own { TEXT } else { MUTED }))
                    .child(reaction.participants.len().to_string()),
            );
        let (line, fill) = if own {
            (rgb(ACCENT), rgba((ACCENT << 8) | 0x2e))
        } else {
            (rgb(LINE), rgb(PANEL))
        };
        if archived {
            return div()
                .id(id)
                .h(text_length(28.))
                .px(px(9.))
                .flex()
                .items_center()
                .rounded_full()
                .border_1()
                .border_color(line)
                .bg(fill)
                .aria_label(label)
                .tooltip(move |window, cx| Tooltip::new(people.clone()).build(window, cx))
                .child(content)
                .into_any_element();
        }
        let message_id = message.id.clone();
        let emoji = reaction.emoji.clone();
        let button = Button::new(id)
            .custom(
                ButtonCustomVariant::new(cx)
                    .hover(rgb(if own { SELECTED } else { HOVER }).into())
                    .active(rgb(SELECTED).into()),
            )
            .h(text_length(26.))
            .px(px(9.))
            .rounded_full()
            .cursor_pointer()
            .accessibility_label(label)
            .toggled(own)
            .tooltip(people)
            .child(content.into_any_element())
            .on_click(cx.listener(move |app, _, _, cx| {
                app.toggle_reaction(&message_id, &emoji, cx);
            }));
        // The button's own hover style would replace the color of its border.
        div()
            .bg(fill)
            .rounded_full()
            .border_1()
            .border_color(line)
            .child(button)
            .into_any_element()
    }

    /// Opens the panel with the emoji and with everyone who reacted.
    pub(super) fn reaction_button(
        &self,
        message: &Message,
        chat: &Chat,
        archived: bool,
        cx: &mut Context<Self>,
    ) -> Option<Popover> {
        if archived && message.reactions.is_empty() {
            return None;
        }
        let copy = self.language.copy();
        let label = if archived {
            copy.who_reacted
        } else {
            copy.add_reaction
        };
        let open = chat
            .reaction_picker
            .as_ref()
            .is_some_and(|picker| picker.message_id == message.id);
        let trigger = message_icon_button(
            format!("message-react-{}", message.id),
            "icons/smile-plus.svg",
            label,
            ACCENT,
            false,
            cx,
        );
        let app = cx.weak_entity();
        let message_id = message.id.clone();
        Some(
            Popover::new(SharedString::from(format!("reactions-{}", message.id)))
                .anchor(Anchor::TopLeft)
                .trigger(trigger)
                .open(open)
                .on_open_change(cx.listener(move |app, open: &bool, _, cx| {
                    let Some(chat) = &mut app.chat else { return };
                    chat.reaction_picker = open.then(|| ReactionPicker::new(message_id.clone()));
                    cx.notify();
                }))
                .p(px(6.))
                .content(move |_, _, cx| {
                    app.update(cx, |app, cx| app.reaction_panel(archived, cx))
                        .unwrap_or_else(|_| div())
                }),
        )
    }

    fn reaction_panel(&self, archived: bool, cx: &mut Context<Self>) -> Div {
        let quick = !archived
            && self
                .chat
                .as_ref()
                .and_then(|chat| chat.reaction_picker.as_ref())
                .is_some_and(|picker| picker.choices == Choices::Quick);
        // The first choices and the button for the rest fill one shorter row.
        let width = if quick {
            (QUICK_CHOICES + 1) as f32 * CHOICE_SIZE
        } else {
            PANEL_WIDTH
        };
        let panel = div().w(px(width)).flex().flex_col().gap(px(6.));
        let (Some(chat), Some(admission)) = (&self.chat, &self.admission) else {
            return panel;
        };
        let Some(picker) = &chat.reaction_picker else {
            return panel;
        };
        let Some(message) = chat
            .messages
            .iter()
            .flatten()
            .find(|message| message.id == picker.message_id)
        else {
            return panel;
        };
        let own_id = &admission.membership.participant.id;
        panel
            .when(!archived, |panel| {
                panel.child(self.reaction_choices(message, own_id, picker.choices, cx))
            })
            .when(!message.reactions.is_empty(), |panel| {
                panel.child(self.reaction_people(message, archived))
            })
    }

    fn reaction_choices(
        &self,
        message: &Message,
        own_id: &str,
        choices: Choices,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_wrap()
            .children(choices.list().iter().map(|choice| {
                let own = reacted(message, &choice.emoji, own_id);
                let message_id = message.id.clone();
                choice_button(&choice.emoji, name(&choice.emoji, self.language), cx)
                    .toggled(own)
                    .when(own, |button| button.bg(rgba((ACCENT << 8) | 0x2e)))
                    .child(
                        div()
                            .text_size(text_length(19.))
                            .child(choice.emoji.as_str())
                            .into_any_element(),
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        if let Some(chat) = &mut app.chat {
                            chat.reaction_picker = None;
                        }
                        app.toggle_reaction(&message_id, &choice.emoji, cx);
                        cx.notify();
                    }))
            }))
            .when(choices == Choices::Quick, |row| {
                row.child(
                    choice_button("more-reactions", self.language.copy().more_reactions, cx)
                        .child(icon("icons/ellipsis.svg", 17., MUTED).into_any_element())
                        .on_click(cx.listener(|app, _, _, cx| {
                            if let Some(picker) = app
                                .chat
                                .as_mut()
                                .and_then(|chat| chat.reaction_picker.as_mut())
                            {
                                picker.choices = Choices::All;
                                cx.notify();
                            }
                        })),
                )
            })
    }

    fn reaction_people(&self, message: &Message, archived: bool) -> impl IntoElement {
        div()
            .id("reaction-people")
            .aria_label(self.language.copy().who_reacted)
            .max_h(px(180.))
            .overflow_y_scroll()
            .px(px(8.))
            .py(px(6.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .when(!archived, |list| list.border_t_1().border_color(rgb(LINE)))
            .children(message.reactions.iter().map(|reaction| {
                div()
                    .flex()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_none()
                            .w(text_length(22.))
                            .text_size(text_length(15.))
                            .child(reaction.emoji.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(text_length(13.))
                            .line_height(text_length(20.))
                            .child(names(&reaction.participants, usize::MAX)),
                    )
            }))
    }
}

fn choice_button(id: &'static str, label: &'static str, cx: &Context<Yapper>) -> Button {
    Button::new(id)
        .custom(
            ButtonCustomVariant::new(cx)
                .hover(rgb(HOVER).into())
                .active(rgb(NAVIGATION).into()),
        )
        .size(px(CHOICE_SIZE))
        .p_0()
        .cursor_pointer()
        .tooltip(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reaction(emoji: &str, people: &[&str]) -> Reaction {
        Reaction {
            emoji: emoji.to_owned(),
            participants: people
                .iter()
                .map(|name| Person {
                    id: format!("id-{name}"),
                    nickname: (*name).to_owned(),
                })
                .collect(),
        }
    }

    #[test]
    fn the_quick_choices_start_the_shared_list() {
        let quick: Vec<_> = Choices::Quick
            .list()
            .iter()
            .map(|choice| choice.emoji.as_str())
            .collect();
        assert_eq!(quick, ["👍", "❤️", "😂", "😮", "😢", "🎉"]);
        assert_eq!(Choices::All.list().len(), 40);
        assert_eq!(name("❤️", Language::Polish), "Serce");
        assert_eq!(name("❤️", Language::English), "Heart");
        assert_eq!(name("🦄", Language::English), "🦄");
    }

    #[test]
    fn a_long_list_of_people_is_cut() {
        let people = reaction("👍", &["Ada", "Jan", "Ola"]).participants;
        assert_eq!(names(&people, 2), "Ada, Jan, +1");
        assert_eq!(names(&people, 3), "Ada, Jan, Ola");
        assert_eq!(names(&people, usize::MAX), "Ada, Jan, Ola");
    }

    #[test]
    fn a_click_withdraws_only_the_own_reaction() {
        let message = Message {
            id: "1".to_owned(),
            author_id: "id-Ada".to_owned(),
            sequence: 1,
            revision: 1,
            body_revision: 0,
            nickname: "Ada".to_owned(),
            body: "text".to_owned(),
            attachments: Vec::new(),
            reactions: vec![reaction("👍", &["Ada", "Jan"])],
            poll: None,
            created_at: None,
        };
        assert_eq!(
            next_change(&message, "👍", "id-Ada"),
            ReactionChange::Withdraw
        );
        assert_eq!(next_change(&message, "👍", "id-Ola"), ReactionChange::Add);
        assert_eq!(next_change(&message, "🎉", "id-Ada"), ReactionChange::Add);
    }
}
