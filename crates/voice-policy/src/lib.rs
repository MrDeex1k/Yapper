//! Local microphone publication rules for a Yapper voice session.

#![forbid(unsafe_code)]

use std::time::{Duration, Instant};

/// The user's microphone intent and the conditions in which it can take effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MicrophoneState {
    pub requested: bool,
    pub connected: bool,
    pub can_publish: bool,
    pub deafened: bool,
}

impl MicrophoneState {
    /// Returns whether the client can publish microphone audio now.
    pub fn allows_publication(self) -> bool {
        self.requested && self.connected && self.can_publish && !self.deafened
    }
}

/// The longest connection gap after which an active microphone returns by itself.
const RETURN_LIMIT: Duration = Duration::from_secs(10);

/// Remembers that a connection gap, and not the user, silenced the microphone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MicrophoneReturn(Option<Instant>);

impl MicrophoneReturn {
    /// Records a gap that silenced an active microphone.
    pub fn interrupted(&mut self, now: Instant) {
        self.0 = Some(now + RETURN_LIMIT);
    }

    /// Cancels the return because the user, the server, or a new session decided otherwise.
    pub fn cancel(&mut self) {
        self.0 = None;
    }

    /// Returns whether the microphone may turn on again, and forgets the gap.
    #[must_use]
    pub fn resumed(&mut self, now: Instant) -> bool {
        self.0.take().is_some_and(|limit| now <= limit)
    }
}

#[cfg(test)]
mod tests {
    use super::{MicrophoneReturn, MicrophoneState, RETURN_LIMIT};
    use std::time::{Duration, Instant};

    #[test]
    fn microphone_returns_once_and_only_after_a_short_uncancelled_gap() {
        let start = Instant::now();
        let mut pending = MicrophoneReturn::default();
        assert!(!pending.resumed(start));

        pending.interrupted(start);
        assert!(pending.resumed(start + RETURN_LIMIT));
        assert!(!pending.resumed(start));

        pending.interrupted(start);
        assert!(!pending.resumed(start + RETURN_LIMIT + Duration::from_millis(1)));

        pending.interrupted(start);
        pending.cancel();
        assert!(!pending.resumed(start));
    }

    #[test]
    fn publication_requires_intent_connection_permission_and_listening() {
        let ready = MicrophoneState {
            requested: true,
            connected: true,
            can_publish: true,
            deafened: false,
        };
        assert!(ready.allows_publication());
        for state in [
            MicrophoneState {
                requested: false,
                ..ready
            },
            MicrophoneState {
                connected: false,
                ..ready
            },
            MicrophoneState {
                can_publish: false,
                ..ready
            },
            MicrophoneState {
                deafened: true,
                ..ready
            },
        ] {
            assert!(!state.allows_publication(), "{state:?}");
        }
    }
}

#[cfg(kani)]
mod verification {
    use super::MicrophoneState;

    #[kani::proof]
    fn publication_matches_all_four_conditions() {
        let state = MicrophoneState {
            requested: kani::any(),
            connected: kani::any(),
            can_publish: kani::any(),
            deafened: kani::any(),
        };
        let conditions = (
            state.requested,
            state.connected,
            state.can_publish,
            state.deafened,
        );
        assert_eq!(
            state.allows_publication(),
            matches!(conditions, (true, true, true, false))
        );
    }
}
