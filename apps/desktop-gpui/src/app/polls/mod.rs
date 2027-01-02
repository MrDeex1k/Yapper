//! A poll is a message whose text is the question. The form for a new one stays with its channel.
use super::{
    Yapper,
    appearance::{
        ACCENT, CONTROL_LINE, DANGER, HOVER, LINE, MUTED, NAVIGATION, PANEL, icon, no_menu,
        outline_button, text_length, with_text_menu,
    },
    chat_view::{message_icon_button, status},
    reactions::names,
    view::field,
};
use crate::server::{Failure, Message, Person, Poll, PollOption, VoteChange};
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
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};
use uuid::Uuid;

mod form;
#[cfg(test)]
mod tests;
mod validation;
mod view;

use validation::*;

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
    /// Votes accepted by the server whose message revision has not been refreshed yet.
    synced: HashMap<Choice, (VoteChange, i64)>,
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

    pub(super) fn synced_change(&self, choice: &Choice, revision: i64) -> Option<VoteChange> {
        self.synced
            .get(choice)
            .and_then(|&(change, rev)| (rev > revision).then_some(change))
    }

    pub(super) fn prune(&mut self, messages: &[Message]) {
        self.synced.retain(|(id, _), (_, revision)| {
            messages.iter().any(|m| {
                m.id == *id
                    && m.revision < *revision
                    && m.poll.as_ref().is_some_and(|poll| poll.closed_at.is_none())
            })
        });
    }

    pub(super) fn finish(&mut self, choice: &Choice, change: VoteChange, saved: Option<i64>) {
        self.pending.remove(choice);
        if let Some(revision) = saved {
            self.synced.insert(choice.clone(), (change, revision));
        } else if self.last.as_ref().is_some_and(|(last, _)| last == choice) {
            self.last = None;
        }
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

/// The last poll sent without a confirmation. The same contents reuse its identity.
struct Retry {
    contents: Contents,
    request_id: Uuid,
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

/// Returns whether the poll offers the panel that names the voters.
pub(super) fn has_votes(poll: &Poll) -> bool {
    Totals::of(poll).votes > 0
}

#[derive(Debug, PartialEq, Eq)]
struct Totals {
    votes: usize,
    people: usize,
}

impl Totals {
    fn of(poll: &Poll) -> Self {
        let votes: usize = poll.options.iter().map(|option| option.voters.len()).sum();
        if votes == 0 {
            return Self {
                votes: 0,
                people: 0,
            };
        }
        let mut people = HashSet::with_capacity(votes);
        for option in &poll.options {
            for person in &option.voters {
                people.insert(person.id.as_str());
            }
        }
        Self {
            votes,
            people: people.len(),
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
