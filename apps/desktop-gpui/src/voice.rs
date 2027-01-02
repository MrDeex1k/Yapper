use crate::server::{Failure, Grant, Session};
use livekit::{options::TrackPublishOptions, prelude::*};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    ops::ControlFlow,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, mpsc::error::TryRecvError, watch};
use yapper_voice_policy::MicrophoneState;

pub enum Command {
    Leave,
    /// Leaves for another channel, whose grant revokes the identity of this call.
    Switch,
    RefreshDevices,
    SelectMicrophone(RecordingDeviceId),
    Output(PlayoutDeviceId),
    Deafen(bool),
    /// Turns the sound of a participant off or on.
    MutePeer(String, bool),
}

/// Voice choices that stay on this computer between calls.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    pub microphone: Option<Device>,
    pub output: Option<Device>,
    /// Participants the user does not want to hear.
    pub muted: BTreeSet<String>,
}

/// An audio device as the system reported it when the user chose it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Device {
    pub id: String,
    pub name: String,
}

impl Device {
    pub fn new(id: &str, name: String) -> Self {
        Self {
            id: id.to_owned(),
            name,
        }
    }

    /// Returns whether a present device is the chosen one.
    ///
    /// Some Linux systems only number their devices, so the name decides there.
    pub fn is(&self, id: &str, name: &str) -> bool {
        if id.is_empty() || id.starts_with("index:") {
            self.name == name
        } else {
            self.id == id
        }
    }

    /// Finds the chosen device in a fresh list, given as identifiers and names.
    ///
    /// Numbered devices may share a name, so the one that also kept its number goes first.
    fn position<'a>(
        &self,
        devices: impl Iterator<Item = (&'a str, &'a str)> + Clone,
    ) -> Option<usize> {
        devices
            .clone()
            .position(|(id, name)| self.id == id && self.is(id, name))
            .or_else(|| devices.clone().position(|(id, name)| self.is(id, name)))
    }
}

/// The devices that the call switched to. Without one, the call uses the system default.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CurrentDevices {
    pub microphone: Option<Device>,
    pub output: Option<Device>,
}

/// WebRTC lists the system default as the first device on Linux. On Windows it opens the
/// default device without telling which of the listed ones it is.
pub const LISTS_SYSTEM_DEFAULT: bool = cfg!(target_os = "linux");

/// Returns whether the call uses the listed device. Both come from the same published list, so
/// the identifier tells apart devices that share a name.
pub fn is_current(current: Option<&Device>, index: usize, id: &str) -> bool {
    match current {
        Some(current) => current.id == id,
        None => LISTS_SYSTEM_DEFAULT && index == 0,
    }
}

/// Resolves the active device against a fresh snapshot of OS devices so the reported selection
/// stays in sync with the published list when a device is switched, renumbered, or unplugged.
fn resolve_current<'a>(
    selected_id: Option<&str>,
    current: Option<&Device>,
    devices: impl IntoIterator<Item = (&'a str, &'a str), IntoIter: Clone>,
) -> Option<Device> {
    let mut devices = devices.into_iter();
    let position = if let Some(current) = current {
        current.position(devices.clone())
    } else {
        let id = selected_id?;
        devices.clone().position(|(device_id, _)| device_id == id)
    };
    devices
        .nth(position?)
        .map(|(id, name)| Device::new(id, name.to_owned()))
}

/// Returns the participant of a voice identity, which also names the voice session.
pub fn participant(identity: &str) -> &str {
    identity
        .split_once(':')
        .map_or(identity, |(participant, _)| participant)
}

pub struct Peer {
    pub identity: String,
    pub name: String,
    pub speaking: bool,
    pub microphone_muted: bool,
    pub local: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct ConnectionGeneration(u64);

impl ConnectionGeneration {
    fn advance(&mut self) {
        self.0 += 1;
    }

    fn requests_capture(self, intent: Option<Self>) -> bool {
        intent == Some(self)
    }
}

pub enum Event {
    Connected {
        connection: ConnectionGeneration,
        can_publish: bool,
        peers: Vec<Peer>,
    },
    Peers(Vec<Peer>),
    Devices {
        microphones: Vec<RecordingDeviceInfo>,
        outputs: Vec<PlayoutDeviceInfo>,
        current: CurrentDevices,
    },
    CanPublish(bool),
    MicrophoneActiveChanged(bool),
    /// The current voice session lost its connection and may resume.
    Reconnecting,
    /// The voice session ended, so a new one replaces it.
    Replacing,
    Ended(Option<Failure>),
    Failed(Failure),
}

const MAX_RECOVERIES: u8 = 2;
const STABLE_CALL: Duration = Duration::from_secs(10);

/// Limits replacements of a call that keeps dropping. A call that stayed connected for
/// `STABLE_CALL` gets the full number of attempts again.
#[derive(Default)]
struct Recovery {
    attempts: u8,
    connected_at: Option<Instant>,
}

impl Recovery {
    fn connected(&mut self, now: Instant) {
        self.connected_at = Some(now);
    }

    /// Ends the connected period. Time spent reconnecting does not count towards a stable call.
    fn interrupted(&mut self, now: Instant) {
        if self
            .connected_at
            .take()
            .is_some_and(|connected| now.duration_since(connected) >= STABLE_CALL)
        {
            self.attempts = 0;
        }
    }

    fn next_attempt(&mut self) -> bool {
        if self.attempts >= MAX_RECOVERIES {
            return false;
        }
        self.attempts += 1;
        true
    }
}

#[derive(Default)]
struct Playback {
    deafened: bool,
    muted_peers: BTreeSet<String>,
}

impl Playback {
    fn mute_peer(&mut self, participant: String, mute: bool) {
        if mute {
            self.muted_peers.insert(participant);
        } else {
            self.muted_peers.remove(&participant);
        }
    }

    fn muted(&self, identity: &ParticipantIdentity) -> bool {
        self.deafened || self.muted_peers.contains(participant(identity.as_str()))
    }

    fn apply(&self, room: &Room) {
        for peer in room.remote_participants().values() {
            let muted = self.muted(&peer.identity());
            for publication in peer.track_publications().values() {
                if let Some(RemoteTrack::Audio(track)) = publication.track() {
                    if muted {
                        track.disable();
                    } else {
                        track.enable();
                    }
                }
            }
        }
    }
}

struct VoiceCommands {
    receiver: mpsc::UnboundedReceiver<Command>,
    playback: Playback,
    saved_microphone: Option<Device>,
    saved_output: Option<Device>,
    recording_device: Option<RecordingDeviceId>,
    playout_device: Option<PlayoutDeviceId>,
    current: CurrentDevices,
    switching: bool,
}

impl VoiceCommands {
    fn new(receiver: mpsc::UnboundedReceiver<Command>, settings: Settings) -> Self {
        Self {
            receiver,
            playback: Playback {
                deafened: false,
                muted_peers: settings.muted,
            },
            saved_microphone: settings.microphone,
            saved_output: settings.output,
            recording_device: None,
            playout_device: None,
            current: CurrentDevices::default(),
            switching: false,
        }
    }

    fn remember(&mut self, command: Option<Command>) -> ControlFlow<()> {
        match command {
            None | Some(Command::Leave) => return ControlFlow::Break(()),
            Some(Command::Switch) => {
                self.switching = true;
                return ControlFlow::Break(());
            }
            // Each new connection publishes a fresh device list.
            Some(Command::RefreshDevices) => {}
            Some(Command::SelectMicrophone(id)) => self.recording_device = Some(id),
            Some(Command::Output(id)) => self.playout_device = Some(id),
            Some(Command::Deafen(value)) => self.playback.deafened = value,
            Some(Command::MutePeer(id, muted)) => self.playback.mute_peer(id, muted),
        }
        ControlFlow::Continue(())
    }

    fn drain(&mut self) -> ControlFlow<()> {
        loop {
            match self.receiver.try_recv() {
                Ok(command) => self.remember(Some(command))?,
                Err(TryRecvError::Empty) => return ControlFlow::Continue(()),
                Err(TryRecvError::Disconnected) => return ControlFlow::Break(()),
            }
        }
    }

    async fn wait_for<T>(&mut self, completion: impl Future<Output = T>) -> ControlFlow<(), T> {
        let mut completion = std::pin::pin!(completion);
        loop {
            tokio::select! {
                biased;
                // Keep the original timer or SDK connection future when a control arrives.
                result = &mut completion => return ControlFlow::Continue(result),
                command = self.receiver.recv() => self.remember(command)?,
            }
        }
    }

    fn select_recording_device(
        &mut self,
        id: RecordingDeviceId,
        audio: &PlatformAudio,
        events: &mpsc::UnboundedSender<Event>,
    ) {
        if audio.switch_recording_device(&id).is_ok() {
            self.recording_device = Some(id);
            self.current.microphone = None;
        } else {
            let _ = events.send(Event::Failed(Failure::Microphone));
        }
    }

    fn select_playout_device(
        &mut self,
        id: PlayoutDeviceId,
        audio: &PlatformAudio,
        events: &mpsc::UnboundedSender<Event>,
    ) {
        if audio.switch_playout_device(&id).is_ok() {
            self.playout_device = Some(id);
            self.current.output = None;
        } else {
            let _ = events.send(Event::Failed(Failure::Voice));
        }
    }

    fn publish_devices(&mut self, audio: &PlatformAudio, events: &mpsc::UnboundedSender<Event>) {
        let microphones: Vec<_> = audio.recording_devices().collect();
        let outputs: Vec<_> = audio.playout_devices().collect();
        self.publish_device_snapshot(microphones, outputs, events);
    }

    fn publish_device_snapshot(
        &mut self,
        microphones: Vec<RecordingDeviceInfo>,
        outputs: Vec<PlayoutDeviceInfo>,
        events: &mpsc::UnboundedSender<Event>,
    ) {
        let microphone = resolve_current(
            self.recording_device.as_ref().map(|id| id.as_str()),
            self.current.microphone.as_ref(),
            microphones
                .iter()
                .map(|device| (device.id.as_str(), device.name.as_str())),
        );
        self.recording_device = if self.recording_device.is_some() {
            microphone.as_ref().and_then(|current| {
                microphones
                    .iter()
                    .find(|device| current.id == device.id.as_str())
                    .map(|device| device.id.clone())
            })
        } else {
            None
        };
        self.current.microphone = microphone;

        let output = resolve_current(
            self.playout_device.as_ref().map(|id| id.as_str()),
            self.current.output.as_ref(),
            outputs
                .iter()
                .map(|device| (device.id.as_str(), device.name.as_str())),
        );
        self.playout_device = if self.playout_device.is_some() {
            output.as_ref().and_then(|current| {
                outputs
                    .iter()
                    .find(|device| current.id == device.id.as_str())
                    .map(|device| device.id.clone())
            })
        } else {
            None
        };
        self.current.output = output;

        let _ = events.send(Event::Devices {
            microphones,
            outputs,
            current: self.current.clone(),
        });
    }

    fn apply_and_publish_devices(
        &mut self,
        audio: &PlatformAudio,
        events: &mpsc::UnboundedSender<Event>,
    ) {
        // Each connection starts with a fresh PlatformAudio on the system default devices.
        self.current = CurrentDevices::default();
        let microphones: Vec<_> = audio.recording_devices().collect();
        let outputs: Vec<_> = audio.playout_devices().collect();
        if let Some(id) = self.recording_device.take() {
            self.select_recording_device(id, audio, events);
        } else if let Some(saved) = &self.saved_microphone
            && let Some(index) = saved.position(
                microphones
                    .iter()
                    .map(|device| (device.id.as_str(), device.name.as_str())),
            )
            && let Some(device) = microphones.get(index)
        {
            // The system device stays in use when the saved one is absent or refuses.
            self.current.microphone = audio
                .switch_recording_device(&device.id)
                .is_ok()
                .then(|| Device::new(device.id.as_str(), device.name.clone()));
        }
        if let Some(id) = self.playout_device.take() {
            self.select_playout_device(id, audio, events);
        } else if let Some(saved) = &self.saved_output
            && let Some(index) = saved.position(
                outputs
                    .iter()
                    .map(|device| (device.id.as_str(), device.name.as_str())),
            )
            && let Some(device) = outputs.get(index)
        {
            self.current.output = audio
                .switch_playout_device(&device.id)
                .is_ok()
                .then(|| Device::new(device.id.as_str(), device.name.clone()));
        }
        self.publish_device_snapshot(microphones, outputs, events);
    }
}

pub async fn run(
    session: Session,
    channel: String,
    settings: Settings,
    commands: mpsc::UnboundedReceiver<Command>,
    mut desired_microphone: watch::Receiver<Option<ConnectionGeneration>>,
    events: mpsc::UnboundedSender<Event>,
) {
    let mut controls = VoiceCommands::new(commands, settings);
    if controls.drain().is_break() {
        let _ = events.send(Event::Ended(None));
        return;
    }
    let grant = session.grant(&channel).await;
    // Keep the grant request alive so a leave can revoke the identity it creates.
    let leaving = controls.drain().is_break();
    let mut grant = match grant {
        Ok(grant) => grant,
        Err(error) => {
            let _ = events.send(Event::Ended((!leaving).then_some(error)));
            return;
        }
    };
    let result = if leaving {
        Ok(())
    } else {
        let mut recovery = Recovery::default();
        let mut connection = ConnectionGeneration::default();
        loop {
            if session.validate_grant(&grant, &channel).is_err() {
                break Err(Failure::Data);
            }
            let result = Box::pin(call(
                &grant,
                &mut controls,
                &mut desired_microphone,
                &mut connection,
                &mut recovery,
                &events,
            ))
            .await;
            if !matches!(result, Err(Failure::Voice)) || !recovery.next_attempt() {
                break result;
            }
            if controls.drain().is_break() {
                break Ok(());
            }
            let _ = events.send(Event::Replacing);
            if controls
                .wait_for(tokio::time::sleep(Duration::from_secs(1)))
                .await
                .is_break()
                || controls.drain().is_break()
            {
                break Ok(());
            }

            // A successful resume can issue a replacement identity. Learn it before leaving.
            let resumed = session.resume_voice(&channel, &grant.identity).await;
            let leaving = controls.drain().is_break();
            match resumed {
                Ok(next) => grant = next,
                Err(_) if leaving => break Ok(()),
                Err(error) => break Err(error),
            }
            if leaving {
                break Ok(());
            }
        }
    };
    if controls.switching {
        // The next call need not wait for this leave. It affects only its own identity, and it
        // still matters when the other channel gives no grant.
        let _ = events.send(Event::Ended(None));
    }
    let mut leave = session.leave(&grant.identity).await;
    if matches!(leave, Err(Failure::Network | Failure::VoiceUnavailable)) {
        leave = session.leave(&grant.identity).await;
    }
    let _ = events.send(Event::Ended(result.and(leave).err()));
}

async fn call(
    grant: &Grant,
    controls: &mut VoiceCommands,
    desired_microphone: &mut watch::Receiver<Option<ConnectionGeneration>>,
    connection: &mut ConnectionGeneration,
    recovery: &mut Recovery,
    events: &mpsc::UnboundedSender<Event>,
) -> Result<(), Failure> {
    if controls.drain().is_break() {
        return Ok(());
    }
    let audio = PlatformAudio::new().map_err(|_| Failure::Voice)?;
    // Dropping the SDK connect future on leave runs its cancellation cleanup.
    let joined = controls
        .wait_for(tokio::time::timeout(
            Duration::from_secs(20),
            Room::connect(&grant.url, &grant.token, RoomOptions::default()),
        ))
        .await;
    let ControlFlow::Continue(joined) = joined else {
        return Ok(());
    };
    let (room, mut room_events) = joined
        .map_err(|_| Failure::Voice)?
        .map_err(|_| Failure::Voice)?;
    if controls.drain().is_break() {
        let _ = room.close().await;
        return Ok(());
    }
    let mut microphone: Option<LocalAudioTrack> = None;
    let mut enabled = false;
    let mut connected = true;
    let mut can_publish = grant.can_publish;
    recovery.connected(Instant::now());
    connection.advance();
    desired_microphone.borrow_and_update();
    controls.playback.apply(&room);
    controls.apply_and_publish_devices(&audio, events);
    let _ = events.send(Event::Connected {
        connection: *connection,
        can_publish,
        peers: peers(&room),
    });

    let result = loop {
        tokio::select! {
            // Invalidate stale intent before applying it when a room event is already queued.
            biased;
            command = controls.receiver.recv() => match command {
                Some(Command::Leave) | None => break Ok(()),
                Some(Command::Switch) => {
                    controls.switching = true;
                    break Ok(());
                }
                Some(Command::RefreshDevices) => controls.publish_devices(&audio, events),
                Some(Command::SelectMicrophone(id)) => {
                    controls.select_recording_device(id, &audio, events);
                    controls.publish_devices(&audio, events);
                }
                Some(Command::Output(id)) => {
                    controls.select_playout_device(id, &audio, events);
                    controls.publish_devices(&audio, events);
                }
                Some(Command::Deafen(value)) => {
                    controls.playback.deafened = value;
                    if value {
                        if let Some(track) = &microphone {
                            track.mute();
                        }
                        enabled = false;
                        let _ = events.send(Event::MicrophoneActiveChanged(false));
                    }
                    controls.playback.apply(&room);
                }
                Some(Command::MutePeer(id, mute)) => {
                    controls.playback.mute_peer(id, mute);
                    controls.playback.apply(&room);
                }
            },
            event = room_events.recv() => match event {
                Some(RoomEvent::ParticipantConnected(_) | RoomEvent::ParticipantDisconnected(_) | RoomEvent::ActiveSpeakersChanged { .. }
                    | RoomEvent::TrackMuted { .. } | RoomEvent::TrackUnmuted { .. }
                    | RoomEvent::TrackPublished { .. } | RoomEvent::TrackUnpublished { .. }) => {
                    let _ = events.send(Event::Peers(peers(&room)));
                }
                Some(RoomEvent::TrackSubscribed { track: RemoteTrack::Audio(track), participant, .. }) => {
                    if controls.playback.muted(&participant.identity()) {
                        track.disable();
                    }
                }
                Some(RoomEvent::ParticipantPermissionChanged { participant, permission })
                    if participant.identity() == room.local_participant().identity() => {
                    can_publish = permission.is_some_and(|permission| permission.can_publish);
                    if !can_publish {
                        if let Some(track) = &microphone {
                            track.mute();
                        }
                        enabled = false;
                        let _ = events.send(Event::MicrophoneActiveChanged(false));
                    }
                    let _ = events.send(Event::CanPublish(can_publish));
                }
                Some(RoomEvent::Reconnecting) => {
                    recovery.interrupted(Instant::now());
                    connection.advance();
                    connected = false;
                    enabled = false;
                    if let Some(track) = &microphone {
                        track.mute();
                    }
                    let _ = events.send(Event::Reconnecting);
                }
                Some(RoomEvent::Reconnected) => {
                    recovery.connected(Instant::now());
                    connected = true;
                    controls.playback.apply(&room);
                    let _ = events.send(Event::Connected {
                        connection: *connection,
                        can_publish,
                        peers: peers(&room),
                    });
                }
                Some(RoomEvent::Disconnected { .. }) | None => break Err(Failure::Voice),
                _ => {}
            },
            changed = desired_microphone.changed() => {
                if changed.is_err() {
                    break Ok(());
                }
                let wanted = MicrophoneState {
                    requested: connection.requests_capture(*desired_microphone.borrow_and_update()),
                    connected: connected && room.connection_state() == ConnectionState::Connected,
                    can_publish,
                    deafened: controls.playback.deafened,
                }
                .allows_publication();
                if wanted && microphone.is_none() {
                    let track = LocalAudioTrack::create_audio_track("microphone", audio.rtc_source());
                    track.mute();
                    let options = TrackPublishOptions { source: TrackSource::Microphone, ..Default::default() };
                    if room.local_participant().publish_track(LocalTrack::Audio(track.clone()), options).await.is_err() {
                        let _ = events.send(Event::Failed(Failure::Microphone));
                        continue;
                    }
                    microphone = Some(track);
                    // Recheck intent and process room events queued while publishing the muted track.
                    desired_microphone.mark_changed();
                    continue;
                }
                let next = wanted
                    && connection.requests_capture(*desired_microphone.borrow())
                    && desired_microphone.has_changed().is_ok();
                if let Some(track) = &microphone {
                    if next { track.unmute(); } else { track.mute(); }
                }
                if next != enabled {
                    enabled = next;
                    let _ = events.send(Event::MicrophoneActiveChanged(enabled));
                }
            },
        }
    };
    recovery.interrupted(Instant::now());
    if let Some(track) = microphone {
        track.mute();
    }
    // The call is over either way. An error here would turn a requested leave into a rejoin.
    let _ = room.close().await;
    result
}

fn peers(room: &Room) -> Vec<Peer> {
    let local = room.local_participant();
    let mut names = vec![Peer {
        identity: local.identity().to_string(),
        name: local.name(),
        speaking: local.is_speaking(),
        microphone_muted: !local
            .track_publications()
            .values()
            .any(|track| track.source() == TrackSource::Microphone && !track.is_muted()),
        local: true,
    }];
    names.extend(room.remote_participants().values().map(|peer| {
        Peer {
            identity: peer.identity().to_string(),
            name: peer.name(),
            speaking: peer.is_speaking(),
            microphone_muted: !peer
                .track_publications()
                .values()
                .any(|track| track.source() == TrackSource::Microphone && !track.is_muted()),
            local: false,
        }
    }));
    names[1..].sort_by(|left, right| left.name.cmp(&right.name));
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{server::Server, signaling};

    #[test]
    fn a_stable_call_regains_its_recovery_attempts() {
        let start = Instant::now();
        let mut recovery = Recovery::default();
        recovery.connected(start);
        // Reconnecting for longer than STABLE_CALL does not make a short call stable.
        recovery.interrupted(start + Duration::from_secs(1));
        recovery.interrupted(start + Duration::from_secs(60));
        assert!(recovery.next_attempt());
        assert!(recovery.next_attempt());
        assert!(!recovery.next_attempt());

        recovery.connected(start);
        recovery.interrupted(start + Duration::from_secs(9));
        assert!(!recovery.next_attempt());
        recovery.connected(start);
        recovery.interrupted(start + STABLE_CALL);
        assert!(recovery.next_attempt());
        assert!(recovery.next_attempt());
        assert!(!recovery.next_attempt());
    }

    #[test]
    fn a_saved_device_is_found_by_name_only_without_a_stable_id() {
        let saved = |id: &str| Device {
            id: id.to_owned(),
            name: "Headset".to_owned(),
        };
        assert!(saved("{a}").is("{a}", "Headset (2)"));
        assert!(!saved("{a}").is("{b}", "Headset"));
        assert!(saved("index:0").is("index:3", "Headset"));
        assert!(!saved("index:0").is("index:0", "Speakers"));
    }

    #[test]
    fn the_current_device_is_marked_without_a_choice_only_where_it_is_known() {
        let headset = Device {
            id: "{b}".to_owned(),
            name: "Headset".to_owned(),
        };
        assert!(is_current(Some(&headset), 1, "{b}"));
        assert!(!is_current(Some(&headset), 0, "{a}"));
        assert_eq!(is_current(None, 0, "{a}"), LISTS_SYSTEM_DEFAULT);
        assert!(!is_current(None, 1, "{b}"));
    }

    #[test]
    fn resolve_current_drops_unplugged_devices_and_tracks_switched_ones() {
        let devices = [("{a}", "Speakers"), ("{b}", "Headset")];
        let headset = Device::new("{b}", "Headset".to_owned());

        assert_eq!(
            resolve_current(Some("{b}"), None, devices),
            Some(headset.clone())
        );
        assert_eq!(resolve_current(Some("{gone}"), None, devices), None);
        assert_eq!(
            resolve_current(None, Some(&headset), devices),
            Some(headset)
        );
        assert_eq!(
            resolve_current(
                None,
                Some(&Device::new("{gone}", "USB".to_owned())),
                devices
            ),
            None
        );

        let indexed = Device::new("index:2", "Headset".to_owned());
        assert_eq!(
            resolve_current(
                Some("index:2"),
                Some(&indexed),
                [
                    ("index:0", "Default"),
                    ("index:1", "Headset"),
                    ("index:2", "Webcam"),
                ],
            ),
            Some(Device::new("index:1", "Headset".to_owned()))
        );
        assert_eq!(
            resolve_current(
                Some("index:2"),
                Some(&indexed),
                [("index:0", "Default"), ("index:2", "Webcam")],
            ),
            None
        );
    }

    #[test]
    fn a_choice_between_devices_with_one_name_survives_a_refresh() {
        let (_sender, receive) = mpsc::unbounded_channel();
        let (events, _events) = mpsc::unbounded_channel();
        let mut controls = VoiceCommands::new(receive, Settings::default());
        // A successful switch leaves only the identifier until the next list.
        controls.recording_device = Some(RecordingDeviceId::from_index(2));
        controls.playout_device = Some(PlayoutDeviceId::from_index(2));
        let mut publish = |names: &[&str]| {
            let microphones = names.iter().enumerate();
            let outputs = microphones.clone();
            controls.publish_device_snapshot(
                microphones
                    .map(|(index, name)| RecordingDeviceInfo {
                        id: RecordingDeviceId::from_index(index),
                        name: (*name).to_owned(),
                        index,
                    })
                    .collect(),
                outputs
                    .map(|(index, name)| PlayoutDeviceInfo {
                        id: PlayoutDeviceId::from_index(index),
                        name: (*name).to_owned(),
                        index,
                    })
                    .collect(),
                &events,
            );
            (
                controls.recording_device.clone(),
                controls.playout_device.clone(),
                controls.current.clone(),
            )
        };
        for (names, index) in [
            (["Default", "Headset", "Headset"].as_slice(), 2),
            // The second refresh starts from the device that the first one found.
            (["Default", "Headset", "Headset"].as_slice(), 2),
            (["Default", "Headset"].as_slice(), 1),
        ] {
            let (recording, playout, current) = publish(names);
            assert_eq!(recording, Some(RecordingDeviceId::from_index(index)));
            assert_eq!(playout, Some(PlayoutDeviceId::from_index(index)));
            for current in [current.microphone, current.output] {
                let marked: Vec<_> = (0..names.len())
                    .filter(|index| is_current(current.as_ref(), *index, &format!("index:{index}")))
                    .collect();
                assert_eq!(marked, [index], "only the device in use is marked");
            }
        }
    }

    #[test]
    fn a_saved_choice_between_devices_with_one_name_keeps_its_number() {
        let saved = Device::new("index:2", "Headset".to_owned());
        let list = |names: &[&'static str]| {
            let devices: Vec<_> = names
                .iter()
                .enumerate()
                .map(|(index, name)| (format!("index:{index}"), *name))
                .collect();
            saved.position(devices.iter().map(|(id, name)| (id.as_str(), *name)))
        };
        assert_eq!(list(&["Default", "Headset", "Headset"]), Some(2));
        assert_eq!(list(&["Default", "Headset", "Webcam"]), Some(1));
        assert_eq!(list(&["Default", "Speakers", "Webcam"]), None);
    }

    #[test]
    fn a_saved_mute_covers_every_voice_session_of_a_participant() {
        let playback = VoiceCommands::new(
            mpsc::unbounded_channel().1,
            Settings {
                muted: BTreeSet::from(["ada".to_owned()]),
                ..Settings::default()
            },
        )
        .playback;
        assert!(playback.muted(&"ada:1".to_owned().into()));
        assert!(playback.muted(&"ada:2".to_owned().into()));
        assert!(!playback.muted(&"ben:1".to_owned().into()));
    }

    #[tokio::test]
    async fn delayed_microphone_intent_is_rejected_after_reconnection() {
        let (intent, mut desired) = watch::channel(None);
        let mut connection = ConnectionGeneration::default();
        connection.advance();
        let initial_connection = connection;

        // The room reconnects before the UI handles the initial Connected event.
        connection.advance();
        intent.send_replace(Some(initial_connection));
        desired.changed().await.unwrap();
        assert!(!connection.requests_capture(*desired.borrow_and_update()));

        intent.send_replace(Some(connection));
        desired.changed().await.unwrap();
        assert!(connection.requests_capture(*desired.borrow_and_update()));

        connection.advance();
        assert!(!connection.requests_capture(*desired.borrow()));
    }

    #[tokio::test]
    async fn reconnection_keeps_playback_and_device_commands_while_waiting() {
        let (send, receive) = mpsc::unbounded_channel();
        let mut controls = VoiceCommands::new(receive, Settings::default());
        let (finish, completion) = tokio::sync::oneshot::channel();
        let recording = RecordingDeviceId::from_index(1);
        let playout = PlayoutDeviceId::from_index(2);
        {
            let mut waiting = std::pin::pin!(controls.wait_for(completion));
            assert!(futures_util::poll!(&mut waiting).is_pending());
            send.send(Command::RefreshDevices).unwrap();
            send.send(Command::Deafen(true)).unwrap();
            send.send(Command::MutePeer("peer".to_owned(), true))
                .unwrap();
            send.send(Command::SelectMicrophone(recording.clone()))
                .unwrap();
            send.send(Command::Output(playout.clone())).unwrap();
            assert!(futures_util::poll!(&mut waiting).is_pending());
            finish.send(()).unwrap();
            assert_eq!(waiting.await, ControlFlow::Continue(Ok(())));
        }
        assert!(controls.playback.deafened);
        assert!(controls.playback.muted_peers.contains("peer"));
        assert_eq!(controls.recording_device, Some(recording));
        assert_eq!(controls.playout_device, Some(playout));
    }

    #[test]
    fn commands_queued_before_reconnection_apply_the_latest_mute_state() {
        let (send, receive) = mpsc::unbounded_channel();
        let mut controls = VoiceCommands::new(receive, Settings::default());
        for command in [
            Command::Deafen(true),
            Command::MutePeer("unmuted-again".to_owned(), true),
            Command::MutePeer("still-muted".to_owned(), true),
            Command::Deafen(false),
            Command::MutePeer("unmuted-again".to_owned(), false),
        ] {
            send.send(command).unwrap();
        }
        assert_eq!(controls.drain(), ControlFlow::Continue(()));
        assert!(!controls.playback.deafened);
        assert_eq!(
            controls.playback.muted_peers,
            BTreeSet::from(["still-muted".to_owned()])
        );
    }

    #[tokio::test]
    async fn leave_switch_and_sender_drop_end_a_pending_connection() {
        for (command, switching) in [
            (Some(Command::Leave), false),
            (Some(Command::Switch), true),
            (None, false),
        ] {
            let (send, receive) = mpsc::unbounded_channel();
            let mut controls = VoiceCommands::new(receive, Settings::default());
            {
                let mut waiting = std::pin::pin!(controls.wait_for(std::future::pending::<()>()));
                assert!(futures_util::poll!(&mut waiting).is_pending());
                send.send(Command::RefreshDevices).unwrap();
                match command {
                    Some(command) => send.send(command).unwrap(),
                    None => drop(send),
                }
                assert_eq!(waiting.await, ControlFlow::Break(()));
            }
            assert_eq!(controls.switching, switching);
        }
    }

    #[tokio::test]
    #[ignore = "requires an invitation to a disposable Stage 2 installation"]
    async fn joins_through_yapper_signaling_gate() {
        crate::ensure_tls_provider_for_tests();
        signaling::install();
        let address =
            std::env::var("YAPPER_GPUI_TEST_SERVER").expect("set YAPPER_GPUI_TEST_SERVER");
        let invitation =
            std::env::var("YAPPER_GPUI_TEST_INVITATION").expect("set YAPPER_GPUI_TEST_INVITATION");
        let (server, _) = Server::connect(&address)
            .await
            .expect("connect to the server");
        let guest = server
            .begin_admission("GPUI smoke".into(), invitation)
            .await
            .expect("admit the guest")
            .finish()
            .await
            .expect("read guest membership");
        assert_eq!(guest.membership.participant.nickname, "GPUI smoke");
        if guest.credential_saved {
            let restored = server
                .restore()
                .await
                .expect("restore session")
                .expect("saved guest");
            assert_eq!(
                restored.membership.participant.nickname,
                guest.membership.participant.nickname
            );
        }
        let channel = guest
            .membership
            .channels
            .iter()
            .find(|channel| channel.kind == "voice" && !channel.archived)
            .expect("voice channel");
        let grant = guest
            .session
            .grant(&channel.id)
            .await
            .expect("get the media grant");
        guest
            .session
            .validate_grant(&grant, &channel.id)
            .expect("same-origin signaling");
        let connected = tokio::time::timeout(
            Duration::from_secs(20),
            Room::connect(&grant.url, &grant.token, RoomOptions::default()),
        )
        .await;
        if let Ok(Ok((room, _events))) = connected {
            let participants = peers(&room);
            let closed = room.close().await;
            guest
                .session
                .leave(&grant.identity)
                .await
                .expect("release media admission");
            assert!(closed.is_ok(), "close the LiveKit connection");
            assert_eq!(
                participants
                    .first()
                    .map(|participant| participant.name.as_str()),
                Some(guest.membership.participant.nickname.as_str()),
                "the voice roster starts with the local participant even when alone",
            );
        } else {
            let _ = guest.session.leave(&grant.identity).await;
            panic!("LiveKit connection through the Go signaling gate failed");
        }
    }
}
