//! Channels with unread messages, shared between the devices of one participant.

use std::{
    collections::{HashMap, HashSet},
    hash::Hash,
    mem,
    time::Duration,
};

/// How long a client collects read messages before it reports them to the server.
pub const REPORT_DELAY: Duration = Duration::from_secs(1);

/// How long a client collects changes of marked channels before it asks the server about them.
///
/// A busy channel would otherwise cause a community read with every deletion or remote read.
pub const VERIFY_DELAY: Duration = Duration::from_millis(250);

/// The unread marks of one participant, and the read positions the server does not know yet.
///
/// The client calls it for every event, community read and shown message. Methods that can
/// change the marks return whether they did.
#[derive(Debug, Clone)]
pub struct Unread<C> {
    /// The newest announced sequence of each marked channel, if this client heard of it.
    marks: HashMap<C, Option<i64>>,
    open: Option<C>,
    reported: HashMap<C, i64>,
    pending: HashMap<C, i64>,
    /// Channels that changed after the last community read started. Its answer may be older.
    changed: HashSet<C>,
    /// The last community read has not been applied. Its answer may still mark a channel.
    reading: bool,
}

impl<C> Default for Unread<C> {
    fn default() -> Self {
        Self {
            marks: HashMap::new(),
            open: None,
            reported: HashMap::new(),
            pending: HashMap::new(),
            changed: HashSet::new(),
            reading: false,
        }
    }
}

impl<C: Clone + Eq + Hash> Unread<C> {
    /// Returns whether the channel has a mark.
    #[must_use]
    pub fn contains(&self, channel: &C) -> bool {
        self.marks.contains_key(channel)
    }

    /// Lists the marked channels in no particular order.
    pub fn channels(&self) -> impl Iterator<Item = &C> {
        self.marks.keys()
    }

    /// Marks a channel after a message from someone else, unless it is open.
    pub fn announce(&mut self, channel: C, sequence: Option<i64>) -> bool {
        if self.open.as_ref() == Some(&channel) {
            return false;
        }
        self.changed.insert(channel.clone());
        let known = self.marks.get(&channel).copied();
        self.marks.insert(channel, known.flatten().max(sequence));
        known.is_none()
    }

    /// Records which channel is on screen and removes its mark.
    pub fn show(&mut self, channel: Option<C>) -> bool {
        self.open = channel;
        match self.open.clone() {
            Some(channel) => self.clear(channel),
            None => false,
        }
    }

    /// Queues a report that this message, and all before it, were on screen.
    ///
    /// `sequence` belongs to the newest message of someone else. Returns whether it is new.
    pub fn seen(&mut self, channel: &C, sequence: i64) -> bool {
        let known = self.reported.get(channel).max(self.pending.get(channel));
        if known.is_some_and(|&known| known >= sequence) {
            return false;
        }
        self.pending.insert(channel.clone(), sequence);
        true
    }

    /// Returns whether read positions wait for a report.
    #[must_use]
    pub fn has_reports(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Takes the read positions to report. The caller returns each failure to [`Self::failed`].
    pub fn take_reports(&mut self) -> Vec<(C, i64)> {
        let reports: Vec<_> = mem::take(&mut self.pending).into_iter().collect();
        self.reported.extend(reports.iter().cloned());
        reports
    }

    /// Queues a failed report again, unless a newer one has replaced it.
    pub fn failed(&mut self, channel: C, sequence: i64) {
        if self.reported.get(&channel) == Some(&sequence) {
            self.reported.remove(&channel);
            self.pending.entry(channel).or_insert(sequence);
        }
    }

    /// Returns whether only a new community read can tell if a remote read removes the mark.
    ///
    /// A community read lists channel IDs without positions, and one in progress may have been
    /// answered before the remote read.
    #[must_use]
    pub fn needs_confirmation(&self, channel: &C) -> bool {
        match self.marks.get(channel) {
            Some(sequence) => sequence.is_none(),
            None => self.reading && self.open.as_ref() != Some(channel),
        }
    }

    /// Removes the mark of a channel that another device of the participant read.
    pub fn read_elsewhere(&mut self, channel: C, sequence: i64) -> bool {
        if self.needs_confirmation(&channel) {
            return false;
        }
        let newer = self
            .marks
            .get(&channel)
            .is_some_and(|&known| known > Some(sequence));
        !newer && self.clear(channel)
    }

    /// Records the start of a community read.
    pub fn refreshing(&mut self) {
        self.changed.clear();
        self.reading = true;
    }

    /// Takes the unread channels from a community read.
    ///
    /// What this client learned during the read is newer and stays.
    pub fn refreshed(&mut self, channels: impl IntoIterator<Item = C>) -> bool {
        self.reading = false;
        let listed: HashSet<C> = channels.into_iter().collect();
        let mut updated =
            self.retain(|channel, changed| listed.contains(channel) || changed.contains(channel));
        for channel in listed {
            if self.open.as_ref() != Some(&channel) && !self.changed.contains(&channel) {
                updated |= self.marks.insert(channel, None).is_none();
            }
        }
        updated
    }

    /// Removes the marks of channels that no longer exist.
    pub fn keep_existing(&mut self, exists: impl Fn(&C) -> bool) -> bool {
        self.retain(|channel, _| exists(channel))
    }

    fn retain(&mut self, keep: impl Fn(&C, &HashSet<C>) -> bool) -> bool {
        let before = self.marks.len();
        let changed = &self.changed;
        self.marks.retain(|channel, _| keep(channel, changed));
        self.marks.len() != before
    }

    fn clear(&mut self, channel: C) -> bool {
        let marked = self.marks.remove(&channel).is_some();
        self.changed.insert(channel);
        marked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks(unread: &Unread<&'static str>) -> Vec<&'static str> {
        let mut channels: Vec<_> = unread.channels().copied().collect();
        channels.sort_unstable();
        channels
    }

    #[test]
    fn only_channels_that_are_not_open_get_a_mark() {
        let mut unread = Unread::default();
        unread.show(Some("open"));
        assert!(!unread.announce("open", Some(1)));
        assert!(unread.announce("other", Some(2)));
        assert!(!unread.announce("other", Some(3)), "it is already marked");
        assert_eq!(marks(&unread), ["other"]);
        assert!(unread.show(Some("other")));
        assert_eq!(marks(&unread), [""; 0]);
    }

    #[test]
    fn another_device_removes_only_marks_up_to_its_position() {
        let mut unread = Unread::default();
        unread.announce("a", Some(5));
        assert!(!unread.read_elsewhere("a", 4));
        assert!(unread.read_elsewhere("a", 5));
        unread.refreshed(["b"]);
        assert!(unread.needs_confirmation(&"b"));
        assert!(!unread.read_elsewhere("b", 1));
        assert!(unread.contains(&"b"));
    }

    #[test]
    fn a_remote_read_during_a_community_read_needs_confirmation() {
        let mut unread = Unread::default();
        unread.show(Some("open"));
        unread.refreshing();
        assert!(unread.needs_confirmation(&"a"));
        assert!(!unread.needs_confirmation(&"open"));
        assert!(!unread.read_elsewhere("a", 7));
        assert!(unread.refreshed(["a"]), "the answer is older than the read");
        unread.refreshing();
        assert!(unread.refreshed([]));
        assert!(!unread.needs_confirmation(&"a"));
    }

    #[test]
    fn a_community_read_replaces_marks_except_newer_ones() {
        let mut unread = Unread::default();
        unread.show(Some("open"));
        unread.announce("read", Some(1));
        unread.refreshing();
        unread.announce("new", Some(2));
        unread.announce("seen", Some(3));
        unread.show(Some("seen"));
        unread.show(Some("open"));
        assert!(unread.refreshed(["open", "seen", "listed"]));
        assert_eq!(marks(&unread), ["listed", "new"]);
        unread.refreshing();
        assert!(!unread.refreshed(["listed", "new"]));
        assert!(unread.keep_existing(|channel| *channel == "new"));
        assert_eq!(marks(&unread), ["new"]);
    }

    #[test]
    fn each_position_is_reported_once_and_again_after_a_failure() {
        let mut unread = Unread::default();
        assert!(unread.seen(&"a", 4));
        assert!(!unread.seen(&"a", 4));
        assert_eq!(unread.take_reports(), [("a", 4)]);
        assert!(!unread.has_reports());
        assert!(!unread.seen(&"a", 4), "it was reported");

        unread.failed("a", 4);
        assert_eq!(unread.take_reports(), [("a", 4)]);
        assert!(unread.seen(&"a", 6));
        assert_eq!(unread.take_reports(), [("a", 6)]);
        unread.failed("a", 4);
        assert!(!unread.has_reports(), "a newer report replaced it");
    }
}
