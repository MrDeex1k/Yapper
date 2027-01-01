use std::{collections::HashSet, sync::Arc, time::Duration};

use tokio::{
    sync::{Notify, mpsc, watch},
    task::{AbortHandle, Id, JoinError, JoinHandle, JoinSet},
    time::{Instant, sleep_until, timeout},
};
use uuid::Uuid;
use yapper_event_policy::{
    CONTROL_INTERVAL, FALLBACK_INTERVAL, REPORT_DELAY, Unread, VERIFY_DELAY,
};

use crate::{
    api::{Change, CreatedMessage, Error, Kind, Membership, Message, Page, Session, Timeline},
    events::{self, Hint, Link},
    voice::{self, Call},
};

/// The largest number of changes that the server returns at once.
const CHANGE_PAGE: usize = 100;
/// How many recently opened channels keep their messages in memory.
const KEPT_HISTORIES: usize = 20;
/// How long an exit waits for the last messages and for leaving voice.
const CLOSE_LIMIT: Duration = Duration::from_secs(2);

pub(crate) enum Action {
    /// Opens the newest messages of a channel.
    Select(Option<Uuid>),
    /// Opens a channel at the message with this sequence.
    Open {
        channel: Uuid,
        sequence: i64,
    },
    /// Leaves a search result for the newest messages of its channel.
    Newest,
    Older(Uuid),
    Newer(Uuid),
    Refresh,
    RefreshChat,
    Send {
        channel: Uuid,
        body: String,
    },
    /// Sends the first failed message of a channel again.
    Retry(Uuid),
    /// Drops the unsent message with this request ID.
    Discard(Uuid),
    Join(Uuid),
}

/// A message that the server has not confirmed yet.
#[derive(Debug, Clone)]
pub(crate) struct Outgoing {
    pub channel: Uuid,
    /// Stays the same for every attempt, so a retry cannot create a second message.
    pub request: Uuid,
    pub body: String,
    pub delivery: Delivery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delivery {
    Waiting,
    Sending,
    Failed(Error),
}

/// The message that the user opened from the search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Target {
    pub sequence: i64,
    /// Differs each time, so the same message can be opened again.
    pub opening: u64,
}

/// Loaded messages of a channel, without gaps between the oldest and the newest one.
#[derive(Debug, Clone, Default)]
pub(crate) struct History {
    pub channel: Option<Uuid>,
    /// Tells a window around an old message from the newest history of the same channel.
    pub window: u64,
    pub target: Option<Target>,
    pub messages: Vec<Message>,
    /// Older messages start before this sequence. 0 means that there are none.
    pub before: i64,
    /// Newer messages start after this sequence. 0 means that there are none.
    pub after: i64,
    revision: i64,
    pub loaded: bool,
    /// The newest page has arrived, but changes made around its request are still missing.
    catching_up: bool,
}

impl History {
    fn load_first(&mut self, timeline: Timeline) {
        self.revision = timeline.revision;
        self.loaded = true;
        self.before = timeline.before;
        self.after = timeline.after;
        self.add(timeline.messages);
    }

    fn load_older(&mut self, timeline: Timeline) {
        self.before = timeline.before;
        self.add(timeline.messages);
    }

    /// Adds the page after the window. The changes since the lower revision must be read then.
    fn load_newer(&mut self, timeline: Timeline) {
        self.after = timeline.after;
        self.catching_up = self.after == 0;
        self.revision = self.revision.min(timeline.revision);
        self.add(timeline.messages);
    }

    fn add(&mut self, messages: Vec<Message>) {
        for message in messages {
            self.upsert(message);
        }
    }

    /// Returns whether nothing newer is missing, so the shown messages count as read.
    fn reaches_newest(&self) -> bool {
        self.loaded && self.after == 0 && !self.catching_up
    }

    fn covers(&self, sequence: i64) -> bool {
        (self.before == 0 || sequence >= self.before) && (self.after == 0 || sequence <= self.after)
    }

    /// Returns whether this history began around a search result.
    pub fn is_window(&self) -> bool {
        self.window != 0
    }

    pub fn has(&self, sequence: i64) -> bool {
        self.messages
            .binary_search_by_key(&sequence, |message| message.sequence)
            .is_ok()
    }

    fn apply(&mut self, change: Change) {
        self.revision = self.revision.max(change.revision);
        if let Some(message) = change.message {
            // Changes of messages that are not loaded will arrive with their history page.
            if self.covers(message.sequence) {
                self.upsert(message);
            }
        } else {
            self.messages
                .retain(|message| message.id != change.id || message.revision > change.revision);
        }
    }

    /// Returns whether no change is missing between the known revision and the new message.
    fn is_followed_by(&self, created: &CreatedMessage) -> bool {
        self.loaded && created.previous_revision == self.revision
    }

    /// Adds a new message that directly follows the known revision.
    fn receive(&mut self, message: Message) {
        self.revision = message.revision;
        if self.covers(message.sequence) {
            self.upsert(message);
        }
    }

    fn upsert(&mut self, message: Message) {
        match self
            .messages
            .binary_search_by_key(&message.sequence, |entry| entry.sequence)
        {
            Ok(index) if self.messages[index].revision <= message.revision => {
                self.messages[index] = message;
            }
            Ok(_) => {}
            Err(index) => self.messages.insert(index, message),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Snapshot {
    pub membership: Arc<Membership>,
    pub history: Arc<History>,
    /// Unsent messages of all channels, in the order they were written.
    pub outbox: Arc<Vec<Outgoing>>,
    /// Channels with messages from others that the user has not read on any device.
    pub unread: Arc<HashSet<Uuid>>,
    pub link: Link,
    pub notice: Option<Error>,
}

impl Snapshot {
    /// Returns whether both show the same data. Changed data always gets a new allocation.
    fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.membership, &other.membership)
            && Arc::ptr_eq(&self.history, &other.history)
            && Arc::ptr_eq(&self.outbox, &other.outbox)
            && Arc::ptr_eq(&self.unread, &other.unread)
            && self.link == other.link
            && self.notice == other.notice
    }

    /// Returns the message that holds back the later ones of its channel, if its sending failed.
    pub fn failed(&self, channel: Uuid) -> Option<(&Outgoing, Error)> {
        let first = self.outbox.iter().find(|entry| entry.channel == channel)?;
        match first.delivery {
            Delivery::Failed(error) => Some((first, error)),
            Delivery::Waiting | Delivery::Sending => None,
        }
    }
}

pub(crate) struct Workspace {
    /// The text channel that the user chose. The worker may still be loading it.
    pub selected: Option<Uuid>,
    pub actions: mpsc::UnboundedSender<Action>,
    pub snapshot: watch::Receiver<Snapshot>,
    pub voice: watch::Receiver<voice::Status>,
    /// The voice choices, which also apply to a running call.
    pub voice_settings: watch::Sender<voice::Settings>,
    /// Checks the live connection at once, for example when the user returns to the terminal.
    pub wake: Arc<Notify>,
    /// Whether the terminal has the focus. Messages shown without it are not reported as read.
    pub focused: watch::Sender<bool>,
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Workspace {
    pub fn start(session: Session, mut membership: Membership, settings: voice::Settings) -> Self {
        let mut unread = Unread::default();
        unread.refreshed(membership.unread.take().unwrap_or_default());
        let first = membership
            .channels
            .iter()
            .find(|channel| matches!(channel.kind, Kind::Text) && !channel.archived)
            .or_else(|| {
                membership
                    .channels
                    .iter()
                    .find(|channel| matches!(channel.kind, Kind::Text))
            })
            .map(|channel| channel.id);
        let snapshot = Snapshot {
            membership: Arc::new(membership),
            history: Arc::new(History::default()),
            outbox: Arc::new(Vec::new()),
            unread: Arc::new(unread.channels().copied().collect()),
            link: Link::Connecting,
            notice: None,
        };
        let (actions, commands) = mpsc::unbounded_channel();
        let (output, read) = watch::channel(snapshot.clone());
        let (voice, voice_state) = watch::channel(voice::Status::default());
        let (voice_settings, chosen) = watch::channel(settings);
        let (stop, stopped) = watch::channel(false);
        let wake = Arc::new(Notify::new());
        // Terminals without focus events never report a change, so the first value counts.
        let (focused, focus) = watch::channel(true);
        let worker = Worker {
            session,
            snapshot,
            unread,
            focused: focus,
            report_at: None,
            verify_at: None,
            output,
            voice,
            voice_settings: chosen,
            call: None,
            kept: Vec::new(),
            loads: JoinSet::new(),
            sends: JoinSet::new(),
            catalog: Load::Idle,
            latest: Load::Idle,
            older: Load::Idle,
            newer: Load::Idle,
            live: None,
            openings: 0,
            older_repeated: false,
            catalog_failed: false,
            latest_failed: false,
        };
        let task = tokio::spawn(worker.run(first, commands, stopped, wake.clone()));
        Self {
            selected: first,
            actions,
            snapshot: read,
            voice: voice_state,
            voice_settings,
            wake,
            focused,
            stop,
            task,
        }
    }

    pub fn select(&mut self, channel: Option<Uuid>) {
        self.selected = channel;
        let _ = self.actions.send(Action::Select(channel));
    }

    /// Opens a channel at a found message.
    pub fn open_message(&mut self, channel: Uuid, sequence: i64) {
        self.selected = Some(channel);
        let _ = self.actions.send(Action::Open { channel, sequence });
    }

    pub async fn close(self) {
        self.stop.send_replace(true);
        self.voice.borrow().leave();
        let _ = self.task.await;
    }
}

/// One kind of background request, which runs at most once at a time.
#[derive(Default)]
enum Load {
    #[default]
    Idle,
    Running(AbortHandle),
    /// Something changed during the request, so it must run once more.
    Outdated(AbortHandle),
}

impl Load {
    /// Returns whether a new request may start. Otherwise the running one is repeated later.
    fn claim(&mut self) -> bool {
        match std::mem::take(self) {
            Self::Idle => true,
            Self::Running(task) | Self::Outdated(task) => {
                *self = Self::Outdated(task);
                false
            }
        }
    }

    fn is_idle(&self) -> bool {
        matches!(self, Self::Idle)
    }

    /// Ends the request `id` and returns whether it must run once more.
    ///
    /// Returns `None` for a request that a later one has replaced.
    fn finish(&mut self, id: Id) -> Option<bool> {
        let (task, outdated) = match self {
            Self::Idle => return None,
            Self::Running(task) => (task, false),
            Self::Outdated(task) => (task, true),
        };
        if task.id() != id {
            return None;
        }
        *self = Self::Idle;
        Some(outdated)
    }

    fn cancel(&mut self) {
        if let Self::Running(task) | Self::Outdated(task) = std::mem::take(self) {
            task.abort();
        }
    }
}

/// The result of a background request. Timelines and changes belong to the open channel.
enum Loaded {
    Catalog(Result<Membership, Error>),
    Latest(Result<Timeline, Error>),
    Changes(Result<Vec<Change>, Error>),
    Older(Result<Timeline, Error>),
    Newer(Result<Timeline, Error>),
    /// The server did not store this read position.
    Unreported {
        channel: Uuid,
        sequence: i64,
    },
    Reported,
}

struct Sent {
    request: Uuid,
    result: Result<Message, Error>,
}

struct Worker {
    session: Session,
    snapshot: Snapshot,
    unread: Unread<Uuid>,
    focused: watch::Receiver<bool>,
    /// When the collected read positions go to the server.
    report_at: Option<Instant>,
    /// When the server is asked whether marked channels still have unread messages.
    verify_at: Option<Instant>,
    output: watch::Sender<Snapshot>,
    voice: watch::Sender<voice::Status>,
    voice_settings: watch::Receiver<voice::Settings>,
    call: Option<Call>,
    /// Loaded histories of channels that are not open, with the last opened one at the end.
    kept: Vec<Arc<History>>,
    loads: JoinSet<Loaded>,
    sends: JoinSet<Sent>,
    catalog: Load,
    latest: Load,
    older: Load,
    newer: Load,
    /// The newest history of the open channel while a window around an old message is shown.
    live: Option<Arc<History>>,
    /// Counts the opened search results.
    openings: u64,
    /// Stops a server whose data went back to an older backup from causing endless requests.
    older_repeated: bool,
    /// Failed updates are repeated soon, even while live events work.
    catalog_failed: bool,
    latest_failed: bool,
}

impl Worker {
    async fn run(
        mut self,
        initial: Option<Uuid>,
        mut commands: mpsc::UnboundedReceiver<Action>,
        mut stopped: watch::Receiver<bool>,
        wake: Arc<Notify>,
    ) {
        let (sender, mut hints) = mpsc::unbounded_channel();
        tokio::spawn(events::watch(self.session.clone(), sender, wake));
        let mut checked = Instant::now();
        self.select(initial);
        self.publish();
        loop {
            if *stopped.borrow() {
                break;
            }
            let next_check = checked + self.check_interval();
            let report_at = self.report_at;
            let verify_at = self.verify_at;
            tokio::select! {
                _ = stopped.changed() => break,
                hint = hints.recv() => {
                    let hint = hint.unwrap_or(Hint::Removed(Error::Network));
                    if matches!(hint, Hint::Ready { .. } | Hint::Reconnecting) {
                        checked = Instant::now();
                    }
                    self.hint(hint);
                    if matches!(self.snapshot.link, Link::Removed(_)) {
                        self.publish();
                        break;
                    }
                }
                command = commands.recv() => match command {
                    Some(command) => self.action(command),
                    None => break,
                },
                Some(sent) = self.sends.join_next() => self.sent(sent),
                Some(loaded) = self.loads.join_next_with_id() => self.loaded(loaded),
                Ok(()) = self.focused.changed() => self.schedule_report(),
                () = sleep_until(report_at.unwrap_or(next_check)), if report_at.is_some() => {
                    self.report_read();
                }
                () = sleep_until(verify_at.unwrap_or(next_check)), if verify_at.is_some() => {
                    self.load_catalog();
                }
                () = sleep_until(next_check) => {
                    checked = Instant::now();
                    if self.catalog.is_idle() {
                        self.load_catalog();
                    }
                    if self.latest.is_idle() {
                        self.load_latest();
                    }
                }
            }
            self.note_read();
            self.publish();
        }
        // A message sent just before the exit may still be in the channel.
        while let Ok(command) = commands.try_recv() {
            if matches!(command, Action::Send { .. }) {
                self.action(command);
            }
        }
        self.finish().await;
    }

    /// Delivers the messages that are still waiting and leaves voice, within a limit.
    async fn finish(mut self) {
        self.loads.abort_all();
        let call = self.call.take();
        let leave = async {
            if let Some(call) = call {
                call.close().await;
            }
        };
        let deliver = async {
            while let Some(sent) = self.sends.join_next().await {
                self.sent(sent);
            }
        };
        let _ = timeout(CLOSE_LIMIT, async { tokio::join!(leave, deliver) }).await;
    }

    fn publish(&self) {
        self.output.send_if_modified(|shown| {
            let changed = !shown.is_same(&self.snapshot);
            if changed {
                *shown = self.snapshot.clone();
            }
            changed
        });
    }

    /// Remembers that the open channel is on screen up to its newest message.
    ///
    /// A window that has grown up to the newest message replaces the earlier newest history.
    fn note_read(&mut self) {
        let history = &self.snapshot.history;
        if !history.reaches_newest() {
            return;
        }
        self.live = None;
        if self.unread.show(history.channel) {
            self.show_unread();
        }
        let history = &self.snapshot.history;
        let user = self.snapshot.membership.participant.id;
        let newest = history
            .messages
            .iter()
            .rfind(|message| message.author_id != user);
        if let (Some(channel), Some(message)) = (history.channel, newest)
            && self.unread.seen(&channel, message.sequence)
        {
            self.schedule_report();
        }
    }

    fn schedule_report(&mut self) {
        if self.report_at.is_none() && self.unread.has_reports() && *self.focused.borrow() {
            self.report_at = Some(Instant::now() + REPORT_DELAY);
        }
    }

    fn report_read(&mut self) {
        self.report_at = None;
        // Without the focus, the positions wait until the user returns.
        if !*self.focused.borrow() {
            return;
        }
        for (channel, sequence) in self.unread.take_reports() {
            let session = self.session.clone();
            self.loads.spawn(async move {
                match session.mark_read(channel, sequence).await {
                    Ok(()) => Loaded::Reported,
                    Err(_) => Loaded::Unreported { channel, sequence },
                }
            });
        }
    }

    fn show_unread(&mut self) {
        self.snapshot.unread = Arc::new(self.unread.channels().copied().collect());
    }

    /// Live events announce changes, so a working connection needs only a rare control.
    fn check_interval(&self) -> Duration {
        if self.snapshot.link == Link::Online && !self.catalog_failed && !self.latest_failed {
            CONTROL_INTERVAL
        } else {
            FALLBACK_INTERVAL
        }
    }

    fn hint(&mut self, hint: Hint) {
        match hint {
            Hint::Ready { .. } => {
                self.snapshot.link = Link::Online;
                self.load_catalog();
                self.load_latest();
                self.schedule_report();
            }
            Hint::Catalog => self.load_catalog(),
            Hint::Chat(channel) if self.snapshot.history.channel == Some(channel) => {
                self.load_latest();
            }
            Hint::Message {
                channel,
                author,
                sequence,
                created,
            } if self.snapshot.history.channel == Some(channel) => {
                // Behind an old search result, the message stays out of sight for now.
                self.announce(channel, author, sequence);
                if let Some(created) =
                    created.filter(|created| self.snapshot.history.is_followed_by(created))
                {
                    Arc::make_mut(&mut self.snapshot.history).receive(created.message);
                } else {
                    self.load_latest();
                }
            }
            Hint::Chat(channel) => {
                if self.unread.contains(&channel) {
                    self.verify_unread();
                }
            }
            Hint::Message {
                channel,
                author,
                sequence,
                ..
            } => self.announce(channel, author, sequence),
            Hint::Read { channel, sequence } => {
                if self.unread.needs_confirmation(&channel) {
                    self.verify_unread();
                } else if self.unread.read_elsewhere(channel, sequence) {
                    self.show_unread();
                }
            }
            Hint::Reconnecting => self.snapshot.link = Link::Offline,
            Hint::Removed(error) => {
                self.snapshot.link = Link::Removed(error);
                self.snapshot.notice = Some(error);
                self.snapshot.history = Arc::new(History::default());
                self.live = None;
            }
        }
    }

    /// Marks a channel after a message from someone else, unless its newest messages are shown.
    fn announce(&mut self, channel: Uuid, author: Option<Uuid>, sequence: Option<i64>) {
        if author != Some(self.snapshot.membership.participant.id)
            && self.unread.announce(channel, sequence)
        {
            self.show_unread();
        }
    }

    fn action(&mut self, command: Action) {
        match command {
            Action::Older(channel) if self.snapshot.history.channel == Some(channel) => {
                if self.older.is_idle() {
                    self.older_repeated = false;
                    self.load_older();
                }
            }
            Action::Newer(channel) if self.snapshot.history.channel == Some(channel) => {
                self.load_newer();
            }
            Action::Older(_) | Action::Newer(_) => {}
            Action::Select(channel) => self.select(channel),
            Action::Open { channel, sequence } => self.open(channel, sequence),
            Action::Newest => self.newest(),
            Action::Refresh => {
                self.load_catalog();
                self.load_latest();
            }
            Action::RefreshChat => {
                self.load_latest();
            }
            Action::Send { channel, body } => {
                Arc::make_mut(&mut self.snapshot.outbox).push(Outgoing {
                    channel,
                    request: Uuid::new_v4(),
                    body,
                    delivery: Delivery::Waiting,
                });
                if self.snapshot.history.channel == Some(channel) {
                    self.newest();
                }
                self.deliver();
            }
            Action::Retry(channel) => {
                let outbox = Arc::make_mut(&mut self.snapshot.outbox);
                if let Some(first) = outbox.iter_mut().find(|entry| entry.channel == channel)
                    && let Delivery::Failed(error) = first.delivery
                {
                    first.delivery = Delivery::Waiting;
                    self.settle(error);
                }
                if self.snapshot.history.channel == Some(channel) {
                    self.newest();
                }
                self.deliver();
            }
            Action::Discard(request) => {
                if let Some(Delivery::Failed(error)) = self.take_unsent(request) {
                    self.settle(error);
                }
                self.deliver();
            }
            Action::Join(channel) => self.join(channel),
        }
    }

    /// Clears the notice about a problem that no longer applies.
    fn settle(&mut self, error: Error) {
        if self.snapshot.notice == Some(error) {
            self.snapshot.notice = None;
        }
    }

    /// Clears a temporary problem after the updates work again.
    fn recover(&mut self) {
        if !self.catalog_failed
            && !self.latest_failed
            && self.snapshot.notice.is_some_and(Error::is_temporary)
        {
            self.snapshot.notice = None;
        }
    }

    /// Sends the first waiting message of each channel. The later ones follow in order.
    fn deliver(&mut self) {
        let mut busy = HashSet::new();
        for entry in Arc::make_mut(&mut self.snapshot.outbox) {
            if !busy.insert(entry.channel) || entry.delivery != Delivery::Waiting {
                continue;
            }
            entry.delivery = Delivery::Sending;
            let session = self.session.clone();
            let (channel, request, body) = (entry.channel, entry.request, entry.body.clone());
            self.sends.spawn(async move {
                let result = session.send_message(channel, &body, request).await;
                Sent { request, result }
            });
        }
    }

    fn take_unsent(&mut self, request: Uuid) -> Option<Delivery> {
        let outbox = Arc::make_mut(&mut self.snapshot.outbox);
        let index = outbox.iter().position(|entry| entry.request == request)?;
        Some(outbox.remove(index).delivery)
    }

    fn sent(&mut self, sent: Result<Sent, JoinError>) {
        let Ok(Sent { request, result }) = sent else {
            return;
        };
        match result {
            Ok(message) => {
                let channel = self
                    .snapshot
                    .outbox
                    .iter()
                    .find(|entry| entry.request == request)
                    .map(|entry| entry.channel);
                self.take_unsent(request);
                let history = &self.snapshot.history;
                // A lower revision is already loaded, or was removed in the meantime.
                if history.loaded
                    && history.channel == channel
                    && message.revision > history.revision
                    && history.covers(message.sequence)
                {
                    Arc::make_mut(&mut self.snapshot.history).upsert(message);
                }
                if self.snapshot.link != Link::Online {
                    self.load_latest();
                }
            }
            // An earlier attempt was delivered, and the message is gone since then.
            Err(Error::Gone) => {
                self.take_unsent(request);
            }
            Err(error) => {
                let outbox = Arc::make_mut(&mut self.snapshot.outbox);
                if let Some(entry) = outbox.iter_mut().find(|entry| entry.request == request) {
                    entry.delivery = Delivery::Failed(error);
                    self.snapshot.notice = Some(error);
                }
            }
        }
        self.deliver();
    }

    fn select(&mut self, channel: Option<Uuid>) {
        if self.snapshot.history.channel == channel {
            return;
        }
        self.switch(channel);
        if self.unread.show(channel) {
            self.show_unread();
        }
        self.refresh();
    }

    /// Shows the kept history of another channel and keeps the newest one of the last channel.
    fn switch(&mut self, channel: Option<Uuid>) {
        self.cancel_pages();
        let kept = self
            .kept
            .iter()
            .position(|history| history.channel == channel)
            .map(|index| self.kept.remove(index));
        let next = kept.unwrap_or_else(|| {
            Arc::new(History {
                channel,
                ..History::default()
            })
        });
        let shown = std::mem::replace(&mut self.snapshot.history, next);
        let mut previous = self.live.take().unwrap_or(shown);
        if previous.loaded {
            if previous.target.is_some() {
                Arc::make_mut(&mut previous).target = None;
            }
            if self.kept.len() == KEPT_HISTORIES {
                self.kept.remove(0);
            }
            self.kept.push(previous);
        }
    }

    /// Shows the message with this sequence, in a window of its own if it is not loaded.
    fn open(&mut self, channel: Uuid, sequence: i64) {
        if self.snapshot.history.channel != Some(channel) {
            self.switch(Some(channel));
        }
        self.openings += 1;
        if !self.snapshot.history.has(sequence) {
            self.cancel_pages();
            if let Some(live) = self.live.take_if(|live| live.has(sequence)) {
                self.snapshot.history = live;
            } else {
                let window = Arc::new(History {
                    channel: Some(channel),
                    window: self.openings,
                    ..History::default()
                });
                let shown = std::mem::replace(&mut self.snapshot.history, window);
                self.live.get_or_insert(shown);
                // New messages stay out of sight, so they mark the channel again.
                self.unread.show(None);
            }
        }
        Arc::make_mut(&mut self.snapshot.history).target = Some(Target {
            sequence,
            opening: self.openings,
        });
        self.refresh();
    }

    /// Leaves a search result. Without one, everything stays as it is.
    fn newest(&mut self) {
        if let Some(live) = self.live.take() {
            self.cancel_pages();
            self.snapshot.history = live;
            if self.unread.show(self.snapshot.history.channel) {
                self.show_unread();
            }
            self.refresh();
        }
        if self.snapshot.history.target.is_some() {
            Arc::make_mut(&mut self.snapshot.history).target = None;
        }
    }

    fn cancel_pages(&mut self) {
        self.latest.cancel();
        self.older.cancel();
        self.newer.cancel();
    }

    /// Updates the history that has just been opened.
    fn refresh(&mut self) {
        self.snapshot.notice = None;
        self.latest_failed = false;
        self.load_latest();
    }

    /// Loads the community soon, once for all changes that arrive until then.
    fn verify_unread(&mut self) {
        self.verify_at
            .get_or_insert_with(|| Instant::now() + VERIFY_DELAY);
    }

    fn load_catalog(&mut self) {
        self.verify_at = None;
        if self.catalog.claim() {
            self.unread.refreshing();
            let session = self.session.clone();
            self.catalog = Load::Running(
                self.loads
                    .spawn(async move { Loaded::Catalog(session.membership().await) }),
            );
        }
    }

    /// Loads the first page of the open history, or its changes since the last update.
    fn load_latest(&mut self) {
        let history = &self.snapshot.history;
        let (Some(channel), loaded, revision) = (history.channel, history.loaded, history.revision)
        else {
            return;
        };
        let page = match history.target {
            Some(target) if self.live.is_some() => Page::Around(target.sequence),
            _ => Page::Newest,
        };
        if self.latest.claim() {
            let session = self.session.clone();
            self.latest = Load::Running(self.loads.spawn(async move {
                if loaded {
                    Loaded::Changes(session.changes(channel, revision).await)
                } else {
                    Loaded::Latest(session.timeline(channel, page).await)
                }
            }));
        }
    }

    fn load_older(&mut self) {
        let history = &self.snapshot.history;
        let (Some(channel), before) = (history.channel, history.before) else {
            return;
        };
        if before > 0 && self.older.claim() {
            let session = self.session.clone();
            self.older = Load::Running(self.loads.spawn(async move {
                Loaded::Older(session.timeline(channel, Page::Before(before)).await)
            }));
        }
    }

    fn load_newer(&mut self) {
        let history = &self.snapshot.history;
        let (Some(channel), after) = (history.channel, history.after) else {
            return;
        };
        if after > 0 && self.newer.is_idle() {
            let session = self.session.clone();
            self.newer = Load::Running(self.loads.spawn(async move {
                Loaded::Newer(session.timeline(channel, Page::After(after)).await)
            }));
        }
    }

    fn loaded(&mut self, loaded: Result<(Id, Loaded), JoinError>) {
        // Only cancelled requests end without a result.
        let Ok((id, loaded)) = loaded else {
            return;
        };
        match loaded {
            Loaded::Catalog(result) => {
                let Some(outdated) = self.catalog.finish(id) else {
                    return;
                };
                match result {
                    Ok(membership) => {
                        self.catalog_failed = false;
                        self.recover();
                        self.apply_catalog(membership);
                    }
                    Err(error) => {
                        self.catalog_failed = true;
                        self.snapshot.notice = Some(error);
                    }
                }
                if outdated {
                    self.load_catalog();
                }
            }
            Loaded::Latest(result) => {
                let Some(outdated) = self.latest.finish(id) else {
                    return;
                };
                match result {
                    Ok(timeline) => {
                        Arc::make_mut(&mut self.snapshot.history).load_first(timeline);
                        self.latest_failed = false;
                        self.recover();
                    }
                    Err(error) => {
                        self.latest_failed = true;
                        self.snapshot.notice = Some(error);
                    }
                }
                if outdated {
                    self.load_latest();
                }
            }
            Loaded::Changes(result) => {
                let Some(outdated) = self.latest.finish(id) else {
                    return;
                };
                let more = match result {
                    Ok(changes) => {
                        self.latest_failed = false;
                        self.recover();
                        self.apply_changes(changes)
                    }
                    Err(error) => {
                        self.latest_failed = true;
                        self.snapshot.notice = Some(error);
                        false
                    }
                };
                if more || outdated {
                    self.load_latest();
                } else if !self.latest_failed && self.snapshot.history.catching_up {
                    Arc::make_mut(&mut self.snapshot.history).catching_up = false;
                }
            }
            Loaded::Newer(result) => {
                if self.newer.finish(id).is_none() {
                    return;
                }
                match result {
                    Ok(timeline) => {
                        Arc::make_mut(&mut self.snapshot.history).load_newer(timeline);
                        // A running read starts at a revision that may be too high by now.
                        self.latest.cancel();
                        self.load_latest();
                    }
                    Err(error) => self.snapshot.notice = Some(error),
                }
            }
            Loaded::Older(result) => {
                if self.older.finish(id).is_none() {
                    return;
                }
                match result {
                    // The page misses changes that are already applied, such as removals.
                    Ok(timeline) if timeline.revision < self.snapshot.history.revision => {
                        if !std::mem::replace(&mut self.older_repeated, true) {
                            self.load_older();
                        }
                    }
                    Ok(timeline) => {
                        let newer = timeline.revision > self.snapshot.history.revision;
                        Arc::make_mut(&mut self.snapshot.history).load_older(timeline);
                        if newer {
                            self.load_latest();
                        }
                    }
                    Err(error) => self.snapshot.notice = Some(error),
                }
            }
            // The next message, reconnection or return to the terminal reports it again.
            Loaded::Unreported { channel, sequence } => self.unread.failed(channel, sequence),
            Loaded::Reported => {}
        }
    }

    /// Applies one page of changes and returns whether the server has more of them.
    fn apply_changes(&mut self, changes: Vec<Change>) -> bool {
        let known = self.snapshot.history.revision;
        let full = changes.len() == CHANGE_PAGE;
        if changes.iter().any(|change| change.revision > known) {
            let history = Arc::make_mut(&mut self.snapshot.history);
            for change in changes {
                if change.revision > history.revision {
                    history.apply(change);
                }
            }
        }
        full && self.snapshot.history.revision > known
    }

    fn apply_catalog(&mut self, mut membership: Membership) {
        let texts: HashSet<Uuid> = membership
            .channels
            .iter()
            .filter(|entry| matches!(entry.kind, Kind::Text))
            .map(|entry| entry.id)
            .collect();
        let exists = |channel: Option<Uuid>| channel.is_some_and(|id| texts.contains(&id));
        self.kept.retain(|history| exists(history.channel));
        if self
            .snapshot
            .outbox
            .iter()
            .any(|entry| !exists(Some(entry.channel)))
        {
            Arc::make_mut(&mut self.snapshot.outbox).retain(|entry| exists(Some(entry.channel)));
        }
        if self.snapshot.history.channel.is_some() && !exists(self.snapshot.history.channel) {
            self.cancel_pages();
            self.live = None;
            self.snapshot.history = Arc::new(History::default());
            self.unread.show(None);
        }
        let listed = membership.unread.take();
        let refreshed = listed.is_some_and(|channels| self.unread.refreshed(channels));
        if self.unread.keep_existing(|&id| exists(Some(id))) || refreshed {
            self.show_unread();
        }
        if *self.snapshot.membership != membership {
            self.snapshot.membership = Arc::new(membership);
        }
        if let Some(call) = &self.call
            && !self.has_voice_channel(call.channel)
        {
            call.leave();
        }
    }

    fn has_voice_channel(&self, channel: Uuid) -> bool {
        self.snapshot.membership.channels.iter().any(|entry| {
            entry.id == channel && !entry.archived && matches!(entry.kind, Kind::Voice)
        })
    }

    fn join(&mut self, channel: Uuid) {
        if !self.has_voice_channel(channel) {
            self.snapshot.notice = Some(Error::Denied);
            return;
        }
        // A call that is already ending does not count, so the user can join it again at once.
        if self
            .call
            .as_ref()
            .is_some_and(|call| call.channel == channel && call.active() && !call.leaving())
        {
            return;
        }
        self.call = Some(Call::start(
            self.session.clone(),
            channel,
            self.voice.clone(),
            self.voice_settings.clone(),
            self.call.take(),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{
        Channel, CreatedMessage, Participant,
        tests::{account_session, serve},
    };

    #[test]
    fn a_new_message_follows_only_the_known_revision() {
        let mut history = History {
            revision: 9,
            ..History::default()
        };
        let created = CreatedMessage {
            message: Message {
                id: Uuid::new_v4(),
                sequence: 1,
                revision: 10,
                author_id: Uuid::nil(),
                nickname: "Ada".into(),
                body: "Hi".into(),
                created_at: None,
                attachments: Vec::new(),
                reactions: Vec::new(),
                poll: None,
            },
            previous_revision: 9,
        };
        assert!(!history.is_followed_by(&created), "nothing is loaded yet");
        history.loaded = true;
        assert!(history.is_followed_by(&created));
        history.receive(created.message.clone());
        assert_eq!((history.messages.len(), history.revision), (1, 10));
        assert!(!history.is_followed_by(&created));
    }

    #[test]
    fn history_merges_sends_edits_and_tombstones_without_duplicates() {
        let id = Uuid::new_v4();
        let message = Message {
            id,
            sequence: 1,
            revision: 1,
            author_id: Uuid::nil(),
            nickname: "Ada".into(),
            body: "start".into(),
            created_at: None,
            attachments: Vec::new(),
            reactions: Vec::new(),
            poll: None,
        };
        let mut timeline = History::default();
        timeline.load_first(Timeline {
            messages: vec![message.clone()],
            before: 0,
            after: 0,
            revision: 1,
        });
        let edited = Message {
            revision: 2,
            body: "edited".into(),
            ..message.clone()
        };
        timeline.apply(Change {
            id,
            revision: 2,
            message: Some(edited),
        });
        timeline.upsert(message);
        assert_eq!(timeline.messages.len(), 1);
        assert_eq!(timeline.messages[0].body, "edited");
        timeline.apply(Change {
            id,
            revision: 3,
            message: None,
        });
        assert!(timeline.messages.is_empty());
        assert_eq!(timeline.revision, 3);
    }

    const CHANNEL: Uuid = Uuid::from_u128(1);
    const OTHER: Uuid = Uuid::from_u128(2);

    fn text_channel(id: Uuid) -> Channel {
        Channel {
            id,
            name: "room".into(),
            kind: Kind::Text,
            archived: false,
            category_id: String::new(),
        }
    }

    /// Starts a worker with an open channel, without its event loop.
    async fn worker(replies: Vec<&'static str>) -> (Worker, std::thread::JoinHandle<Vec<String>>) {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let (origin, requests) = serve(replies);
        let snapshot = Snapshot {
            membership: Arc::new(Membership {
                participant: Participant {
                    id: Uuid::from_u128(9),
                    nickname: "guest".into(),
                    role: "participant".into(),
                    mic_muted: false,
                    banned: false,
                },
                categories: Vec::new(),
                unread: None,
                channels: vec![text_channel(CHANNEL), text_channel(OTHER)],
            }),
            history: Arc::default(),
            outbox: Arc::default(),
            unread: Arc::default(),
            link: Link::Online,
            notice: None,
        };
        let worker = Worker {
            session: account_session(&origin).await,
            output: watch::channel(snapshot.clone()).0,
            snapshot,
            unread: Unread::default(),
            focused: watch::channel(true).1,
            report_at: None,
            verify_at: None,
            voice: watch::channel(voice::Status::default()).0,
            voice_settings: watch::channel(voice::Settings::default()).1,
            call: None,
            kept: Vec::new(),
            loads: JoinSet::new(),
            sends: JoinSet::new(),
            catalog: Load::Idle,
            latest: Load::Idle,
            older: Load::Idle,
            newer: Load::Idle,
            live: None,
            openings: 0,
            older_repeated: false,
            catalog_failed: false,
            latest_failed: false,
        };
        (worker, requests)
    }

    impl Worker {
        /// Finishes all requests, like the event loop does.
        async fn settle_loads(&mut self) {
            while let Some(loaded) = self.loads.join_next_with_id().await {
                self.loaded(loaded);
                self.note_read();
            }
        }

        fn sequences(&self) -> Vec<i64> {
            let messages = &self.snapshot.history.messages;
            messages.iter().map(|message| message.sequence).collect()
        }

        fn is_marked(&self) -> bool {
            self.snapshot.unread.contains(&CHANNEL)
        }
    }

    fn message_json(sequence: i64, revision: i64) -> String {
        let id = Uuid::from_u128(sequence as u128);
        let author = Uuid::from_u128(7);
        format!(
            r#"{{"id":"{id}","sequence":{sequence},"revision":{revision},"authorId":"{author}","nickname":"Ada","body":"text {revision}","createdAt":"2026-12-28T10:00:00Z","attachments":[],"reactions":[]}}"#
        )
    }

    fn page(sequences: &[i64], before: i64, after: i64, revision: i64) -> &'static str {
        let messages: Vec<_> = sequences.iter().map(|&at| message_json(at, at)).collect();
        format!(
            "200 OK\n{{\"messages\":[{}],\"before\":{before},\"after\":{after},\"revision\":{revision}}}",
            messages.join(",")
        )
        .leak()
    }

    /// Lists changes as pairs of a sequence and a revision.
    fn changes(changed: &[(i64, i64)]) -> &'static str {
        let changes: Vec<_> = changed
            .iter()
            .map(|&(sequence, revision)| {
                format!(
                    r#"{{"id":"{}","revision":{revision},"message":{}}}"#,
                    Uuid::from_u128(sequence as u128),
                    message_json(sequence, revision)
                )
            })
            .collect();
        format!("200 OK\n{{\"changes\":[{}]}}", changes.join(",")).leak()
    }

    fn timeline(cursor: &str) -> String {
        format!("/api/v1/channels/{CHANNEL}/timeline?{cursor}")
    }

    fn changes_after(revision: i64) -> String {
        format!("/api/v1/channels/{CHANNEL}/messages/changes?after={revision}")
    }

    fn arrives(sequence: i64) -> Hint {
        Hint::Message {
            channel: CHANNEL,
            author: Some(Uuid::from_u128(7)),
            sequence: Some(sequence),
            created: None,
        }
    }

    #[tokio::test]
    async fn an_old_result_opens_a_window_that_grows_into_the_newest_history() {
        let (mut worker, requests) = worker(vec![
            page(&[90, 91], 90, 0, 91),
            page(&[20, 21, 22], 20, 22, 91),
            // Only changes inside the window belong to it.
            changes(&[(21, 92), (91, 93), (94, 94)]),
            page(&[90, 91, 94], 0, 0, 90),
            changes(&[(91, 93)]),
        ])
        .await;
        worker.select(Some(CHANNEL));
        worker.settle_loads().await;
        worker.open(CHANNEL, 21);
        assert!(!worker.snapshot.history.loaded);
        worker.settle_loads().await;
        assert_eq!(worker.sequences(), [20, 21, 22]);
        assert!(!worker.is_marked());

        // A new message stays out of the window, but marks the channel.
        worker.hint(arrives(94));
        worker.settle_loads().await;
        assert_eq!(worker.sequences(), [20, 21, 22]);
        assert_eq!(worker.snapshot.history.messages[1].revision, 92);
        assert!(worker.is_marked() && worker.live.is_some());

        worker.action(Action::Newer(CHANNEL));
        let page = worker.loads.join_next_with_id().await.unwrap();
        worker.loaded(page);
        worker.note_read();
        assert_eq!(worker.snapshot.history.revision, 90, "the lower one counts");
        assert!(worker.is_marked(), "changes are still missing");
        worker.settle_loads().await;
        assert_eq!(worker.sequences(), [20, 21, 22, 90, 91, 94]);
        assert_eq!(worker.snapshot.history.messages[4].revision, 93);
        assert!(!worker.is_marked() && worker.live.is_none());
        assert_eq!(
            requests.join().unwrap(),
            [
                timeline("before=0"),
                timeline("around=21"),
                changes_after(91),
                timeline("after=22"),
                changes_after(90),
            ]
        );
    }

    #[tokio::test]
    async fn a_second_result_and_the_way_back_reuse_loaded_messages() {
        let (mut worker, requests) = worker(vec![
            page(&[90, 91], 90, 0, 91),
            page(&[20, 21], 20, 21, 91),
            page(&[40, 41], 40, 41, 91),
            changes(&[]),
            changes(&[]),
        ])
        .await;
        worker.select(Some(CHANNEL));
        worker.settle_loads().await;
        worker.open(CHANNEL, 20);
        worker.settle_loads().await;
        let first = worker.snapshot.history.target;
        worker.open(CHANNEL, 40);
        worker.settle_loads().await;
        assert_eq!(worker.sequences(), [40, 41]);
        assert_ne!(worker.snapshot.history.target, first);
        // This one is in the kept newest history.
        worker.open(CHANNEL, 90);
        assert_eq!(worker.sequences(), [90, 91]);
        assert!(worker.live.is_none());
        worker.settle_loads().await;
        worker.newest();
        assert_eq!(worker.snapshot.history.target, None);
        // Opening a loaded message again reads only the changes.
        worker.open(CHANNEL, 91);
        worker.settle_loads().await;
        let requests = requests.join().unwrap();
        assert_eq!(
            requests[1..3],
            [timeline("around=20"), timeline("around=40")]
        );
        assert_eq!(requests[3..], [changes_after(91), changes_after(91)]);
    }

    #[tokio::test]
    async fn sending_returns_to_the_newest_messages() {
        let (mut worker, _requests) =
            worker(vec![page(&[90], 90, 0, 90), page(&[20], 20, 20, 90)]).await;
        worker.select(Some(CHANNEL));
        worker.settle_loads().await;
        worker.open(CHANNEL, 20);
        worker.settle_loads().await;
        worker.announce(CHANNEL, None, Some(95));
        assert!(worker.is_marked());
        worker.action(Action::Send {
            channel: CHANNEL,
            body: "Hi".into(),
        });
        assert_eq!(worker.sequences(), [90]);
        assert_eq!(worker.snapshot.history.target, None);
        assert!(!worker.is_marked());
    }

    #[tokio::test]
    async fn a_result_in_another_channel_leaves_newest_histories_in_memory() {
        let (mut worker, requests) = worker(vec![
            page(&[90], 90, 0, 90),
            page(&[20], 20, 20, 95),
            changes(&[]),
        ])
        .await;
        worker.select(Some(OTHER));
        worker.settle_loads().await;
        worker.announce(CHANNEL, None, Some(95));
        worker.open(CHANNEL, 20);
        worker.settle_loads().await;
        assert_eq!(worker.sequences(), [20]);
        assert!(worker.is_marked(), "the new message is not on screen");
        // Leaving drops the window, and the other channel needs only its changes.
        worker.select(Some(OTHER));
        assert_eq!(worker.sequences(), [90]);
        assert!(worker.live.is_none() && worker.kept.is_empty());
        worker.settle_loads().await;
        assert_eq!(requests.join().unwrap().len(), 3);
    }
}
