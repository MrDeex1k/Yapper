import {
  ConnectionState,
  DisconnectReason,
  Room,
  RoomEvent,
  Track,
  type Participant,
  type RemoteAudioTrack,
} from "livekit-client";
import type { VoiceGrant } from "@yapper/api";
import { APIError, bindVoiceRequest } from "./api";
import { createVoiceSounds } from "./voice-sounds";
import { createMicrophone } from "./voice-microphone";
import {
  defaultDevice,
  initialVoiceState,
  savePreference,
  storedPreference,
  type AudioDeviceKind,
  type VoiceParticipant,
  type VoiceState,
} from "./voice-state";

type LiveSession = {
  room: Room;
  grant: VoiceGrant;
  microphone: ReturnType<typeof createMicrophone>;
  audio: Map<RemoteAudioTrack, HTMLMediaElement | null>;
  joined: boolean;
  connectedAt: number | undefined;
  stable: boolean;
  stopPromise?: Promise<void>;
};
function attachAudio(track: RemoteAudioTrack) {
  const element = document.createElement("audio");
  element.className = "remote-audio";
  track.attach(element);
  document.body.append(element);
  return element;
}

function detachAudio(track: RemoteAudioTrack, element: HTMLMediaElement) {
  element.muted = true;
  track.detach(element);
  element.remove();
}

type OutputPicker = MediaDevices & { selectAudioOutput?: () => Promise<MediaDeviceInfo> };

const stableCallMs = 10_000;
/** The microphone returns by itself only after an interruption this short. */
const microphoneGapMs = 10_000;
/** Time spent reconnecting does not count towards a stable call. */
const endConnectedPeriod = (session: LiveSession) => {
  if (session.connectedAt === undefined) return;
  if (performance.now() - session.connectedAt >= stableCallMs) session.stable = true;
  session.connectedAt = undefined;
};
const recoverable = new Set([
  DisconnectReason.SIGNAL_CLOSE,
  DisconnectReason.STATE_MISMATCH,
  DisconnectReason.CONNECTION_TIMEOUT,
  DisconnectReason.MEDIA_FAILURE,
  DisconnectReason.SERVER_SHUTDOWN,
  DisconnectReason.UNKNOWN_REASON,
]);
function participantIdFromMediaIdentity(mediaIdentity: string) {
  return mediaIdentity.split(":", 1)[0] ?? mediaIdentity;
}

const deviceKeys = { audioinput: "yapper.voice-input", audiooutput: "yapper.voice-output" };
const volumesKey = "yapper.voice-volumes";
/** Guests come and go, so only the most recently adjusted people are remembered. */
const keptVolumes = 200;

function storedVolumes() {
  try {
    const entries: unknown = JSON.parse(storedPreference(volumesKey) ?? "[]");
    if (!Array.isArray(entries)) return new Map<string, number>();
    return new Map(
      entries.filter(
        (entry): entry is [string, number] =>
          Array.isArray(entry) &&
          typeof entry[0] === "string" &&
          typeof entry[1] === "number" &&
          entry[1] >= 0 &&
          entry[1] <= 1,
      ),
    );
  } catch {
    return new Map<string, number>();
  }
}

export function createVoiceController(
  onState: (next: VoiceState) => void,
  sounds = createVoiceSounds(),
  request = bindVoiceRequest(),
) {
  let state = {
    ...initialVoiceState,
    microphoneOnJoin: storedPreference("yapper.microphone-on-join") === "true",
    voiceSounds: storedPreference("yapper.voice-sounds") !== "false",
    pushToTalk: storedPreference("yapper.push-to-talk") === "true",
    input: storedPreference(deviceKeys.audioinput) ?? defaultDevice,
    output: storedPreference(deviceKeys.audiooutput) ?? defaultDevice,
  };
  let active: LiveSession | null = null;
  let generation = 0;
  let operations = Promise.resolve();
  let deviceOperations = Promise.resolve();
  let devicesRevision = 0;
  let disposed = false;
  let forcedMuted = false;
  let continuous = false;
  let pushToTalkHeld = false;
  let resumeMicrophoneBy: number | undefined;
  const volumes = storedVolumes();

  function publish(patch: Partial<VoiceState>) {
    state = { ...state, ...patch };
    if (!disposed) onState(state);
  }

  function isCurrentSession(session: LiveSession) {
    return active === session && !session.stopPromise && !disposed;
  }

  function silenceMicrophone() {
    continuous = false;
    pushToTalkHeld = false;
    resumeMicrophoneBy = undefined;
  }

  function syncMic() {
    if (!active || !isCurrentSession(active)) return;
    const wanted =
      state.status === "connected" &&
      state.canPublish &&
      !forcedMuted &&
      !state.deafened &&
      (state.pushToTalk ? pushToTalkHeld : continuous);
    void active.microphone.setEnabled(wanted, state.input);
  }

  function setPushToTalkHeld(held: boolean) {
    if (pushToTalkHeld === held) return;
    pushToTalkHeld = held;
    if (held) publish({ error: false });
    syncMic();
  }

  async function release(identity: string) {
    try {
      await request("/api/v1/voice/leave", { identity });
    } catch {
      // A replacement grant invalidates the prior identity even if its leave was lost.
    }
  }

  function stop(session: LiveSession) {
    if (!session.stopPromise) {
      // Schedule only once and fence off room events before it begins.
      session.stopPromise = Promise.resolve()
        .then(async () => {
          session.microphone.stop();
          for (const [track, element] of session.audio) {
            if (element) detachAudio(track, element);
          }
          session.audio.clear();
          await session.room.disconnect();
        })
        .catch(() => {});
    }
    return session.stopPromise;
  }

  async function open(version: number, channel: string | null, resumeIdentity?: string) {
    const previous = active;
    active = null;
    const stopped = previous && stop(previous);
    // A new grant revokes the earlier identity, so only a missing grant needs a separate leave.
    const releaseEarlier = async () => {
      await stopped;
      const earlier = new Set([previous?.grant.identity, resumeIdentity]);
      for (const identity of earlier) if (identity) await release(identity);
    };
    if (!channel || generation !== version || disposed) {
      await releaseEarlier();
      return;
    }
    let grant: VoiceGrant;
    try {
      const body = { channelId: channel, ...(resumeIdentity ? { resumeIdentity } : {}) };
      const requestGrant = () => request<VoiceGrant>("/api/v1/voice/grant", body);
      try {
        grant = await requestGrant();
      } catch (error) {
        if (
          !resumeIdentity ||
          generation !== version ||
          disposed ||
          !(error instanceof APIError && error.status >= 500)
        )
          throw error;
        grant = await requestGrant();
      }
    } catch (e) {
      await releaseEarlier();
      throw e;
    }
    await stopped;
    if (generation !== version || disposed) {
      await release(grant.identity);
      return;
    }
    if (state.input !== defaultDevice || state.output !== defaultDevice) {
      await forgetMissingDevices();
      if (generation !== version || disposed) {
        await release(grant.identity);
        return;
      }
    }
    const room = new Room({
      adaptiveStream: false,
      dynacast: false,
      ...(state.supportsOutput && state.output !== defaultDevice
        ? { audioOutput: { deviceId: state.output } }
        : {}),
    });
    const microphone = createMicrophone(
      room,
      (muted) => {
        if (!isCurrentSession(session)) return;
        if (state.muted !== muted && state.voiceSounds && !state.pushToTalk)
          sounds.play(muted ? "mute" : "unmute");
        publish({ muted });
        updateParticipants(session);
        if (!muted && state.devices.every((device) => !device.label)) void refreshDevices();
      },
      (error) => {
        if (!isCurrentSession(session)) return;
        silenceMicrophone();
        // A remembered microphone may be unplugged, so the next attempt uses the default one.
        const input = error === "microphoneMissing" ? defaultDevice : state.input;
        publish({ error, input, muted: true });
        void refreshDevices();
      },
    );
    const session: LiveSession = {
      room,
      grant,
      microphone,
      audio: new Map(),
      joined: false,
      connectedAt: undefined,
      stable: false,
    };
    active = session;
    attachRoomEvents(session, Boolean(resumeIdentity));
    // A grant can be subscribe-only after an owner or moderator forced mute.
    publish({ canPublish: grant.canPublish });
    try {
      await room.connect(grant.url, grant.token);
      if (!isCurrentSession(session)) return;
      session.joined = true;
      session.connectedAt = performance.now();
      publish({ status: "connected" });
      updateParticipants(session);
      if (!resumeIdentity) {
        if (state.voiceSounds) sounds.play("join");
        continuous =
          state.microphoneOnJoin &&
          !state.pushToTalk &&
          !state.deafened &&
          grant.canPublish &&
          !forcedMuted;
        syncMic();
      }
      void refreshDevices();
      void startAudio();
    } catch (e) {
      if (!isCurrentSession(session)) return;
      active = null;
      await stop(session);
      await release(grant.identity);
      throw e;
    }
  }

  function select(channel: string | null, resumeIdentity?: string) {
    const version = ++generation;
    silenceMicrophone();
    if (active) void stop(active);
    publish({
      channel,
      status: channel ? (resumeIdentity ? "reconnecting" : "connecting") : "disconnected",
      retryChannel: null,
      error: false,
      muted: true,
      canPublish: false,
      audioBlocked: false,
      participants: [],
    });
    operations = operations
      .then(() => open(version, channel, resumeIdentity))
      .catch((e) => {
        if (generation !== version) return;
        publish({
          channel: null,
          status: "disconnected",
          muted: true,
          canPublish: false,
          error: e instanceof APIError && e.status === 403 ? "voiceAccessDenied" : "voiceError",
          retryChannel: channel,
        });
      });
    return operations;
  }

  function updateParticipants(session: LiveSession) {
    if (!isCurrentSession(session)) return;
    const { room } = session;
    function view(participant: Participant, local: boolean): VoiceParticipant {
      return {
        identity: participant.identity,
        name: participant.name || participant.identity,
        speaking: participant.isSpeaking,
        muted: local ? state.muted : !participant.isMicrophoneEnabled,
        local,
        volume: volumes.get(participantIdFromMediaIdentity(participant.identity)) ?? 1,
      };
    }
    publish({
      participants: [
        view(room.localParticipant, true),
        ...[...room.remoteParticipants.values()].map((participant) => view(participant, false)),
      ],
    });
  }

  function attachRoomEvents(session: LiveSession, recovery: boolean) {
    const { room } = session;
    function update() {
      updateParticipants(session);
    }
    room
      .on(RoomEvent.ParticipantConnected, update)
      .on(RoomEvent.ParticipantDisconnected, update)
      .on(RoomEvent.ActiveSpeakersChanged, update)
      .on(RoomEvent.TrackMuted, update)
      .on(RoomEvent.TrackUnmuted, update)
      .on(RoomEvent.TrackPublished, update)
      .on(RoomEvent.TrackUnpublished, update)
      .on(RoomEvent.TrackSubscribed, (track, _publication, participant) => {
        if (!isCurrentSession(session) || track.kind !== Track.Kind.Audio) return;
        const audio = track as RemoteAudioTrack;
        if (session.audio.has(audio)) return;
        participant.setVolume(
          volumes.get(participantIdFromMediaIdentity(participant.identity)) ?? 1,
        );
        session.audio.set(audio, state.deafened ? null : attachAudio(audio));
      })
      .on(RoomEvent.TrackUnsubscribed, (track) => {
        if (track.kind !== Track.Kind.Audio) return;
        const audio = track as RemoteAudioTrack;
        const element = session.audio.get(audio);
        if (element) detachAudio(audio, element);
        session.audio.delete(audio);
      })
      .on(RoomEvent.AudioPlaybackStatusChanged, () => {
        if (isCurrentSession(session)) publish({ audioBlocked: !room.canPlaybackAudio });
      })
      .on(RoomEvent.ConnectionStateChanged, (status) => {
        if (!isCurrentSession(session) || !session.joined) return;
        if (
          status === ConnectionState.Reconnecting ||
          status === ConnectionState.SignalReconnecting
        ) {
          if (continuous) resumeMicrophoneBy = performance.now() + microphoneGapMs;
          pushToTalkHeld = false;
          continuous = false;
          endConnectedPeriod(session);
          publish({ status: "reconnecting" });
          syncMic();
        } else if (status === ConnectionState.Connected) {
          session.connectedAt = performance.now();
          if (resumeMicrophoneBy !== undefined) {
            continuous = session.connectedAt <= resumeMicrophoneBy;
            resumeMicrophoneBy = undefined;
          }
          publish({ status: "connected" });
          update();
          syncMic();
        }
      })
      .on(RoomEvent.Disconnected, (reason) => {
        if (!isCurrentSession(session) || !session.joined) return;
        const { channelId } = session.grant;
        // A room that drops again right after its recovery is not worth another attempt.
        endConnectedPeriod(session);
        const mayRecover = !recovery || session.stable;
        if (mayRecover && reason !== undefined && recoverable.has(reason)) {
          void select(channelId, session.grant.identity);
        } else {
          void select(null);
          publish({ error: "voiceDisconnected", retryChannel: channelId });
        }
      });
  }

  async function refreshDevices() {
    if (!navigator.mediaDevices) return;
    const version = ++devicesRevision;
    try {
      const devices = (await Room.getLocalDevices(undefined, false)).filter(
        (device) =>
          device.kind !== "videoinput" && device.deviceId && device.deviceId !== defaultDevice,
      );
      if (version !== devicesRevision || disposed) return;
      publish({ devices });
    } catch {
      // Unavailable device lists leave the system defaults usable.
    }
  }

  /** Uses the defaults in place of remembered devices that are not connected now. */
  async function forgetMissingDevices() {
    await refreshDevices();
    const missing = (kind: AudioDeviceKind, id: string) =>
      !state.devices.some((device) => device.kind === kind && device.deviceId === id);
    // Browsers hide microphones until one is allowed, so an empty list proves nothing.
    const listed = state.devices.some((device) => device.kind === "audioinput");
    publish({
      input: listed && missing("audioinput", state.input) ? defaultDevice : state.input,
      output: missing("audiooutput", state.output) ? defaultDevice : state.output,
    });
  }

  function setDevice(kind: AudioDeviceKind, id: string) {
    const session = active;
    if (!session || !isCurrentSession(session)) return Promise.resolve();
    deviceOperations = deviceOperations
      .then(async () => {
        if (!isCurrentSession(session)) return;
        publish({ error: false });
        if (kind === "audioinput") {
          silenceMicrophone();
          publish({ input: id });
          await session.microphone.reset();
        } else {
          const success = await session.room.switchActiveDevice(
            kind,
            id === defaultDevice ? "" : id,
          );
          if (!success) throw new Error("audio output unavailable");
          if (isCurrentSession(session)) publish({ output: id });
        }
        savePreference(deviceKeys[kind], id);
      })
      .catch(() => {
        if (isCurrentSession(session)) publish({ error: "voiceDeviceError" });
      });
    return deviceOperations;
  }

  async function startAudio() {
    const session = active;
    if (!session || !isCurrentSession(session) || state.deafened) return;
    try {
      await session.room.startAudio();
      if (isCurrentSession(session)) {
        publish({ audioBlocked: !session.room.canPlaybackAudio });
      }
    } catch {
      if (isCurrentSession(session)) publish({ audioBlocked: true, error: "voicePlaybackError" });
    }
  }

  const devices = navigator.mediaDevices as OutputPicker | undefined;
  const supportsOutput =
    typeof HTMLMediaElement !== "undefined" &&
    typeof HTMLMediaElement.prototype.setSinkId === "function";
  publish({
    supportsOutput,
    supportsOutputPicker: supportsOutput && typeof devices?.selectAudioOutput === "function",
  });
  devices?.addEventListener("devicechange", refreshDevices);

  return {
    join(channel: string) {
      if (state.channel === channel) return operations;
      if (state.voiceSounds) sounds.prepare();
      return select(channel);
    },
    leave() {
      if (state.status === "connected" && state.voiceSounds) sounds.play("leave");
      return select(null);
    },
    setMicrophoneOnJoin(enabled: boolean) {
      savePreference("yapper.microphone-on-join", String(enabled));
      publish({ microphoneOnJoin: enabled });
    },
    setVoiceSounds(enabled: boolean) {
      savePreference("yapper.voice-sounds", String(enabled));
      if (enabled) sounds.prepare();
      publish({ voiceSounds: enabled });
    },
    dispose() {
      disposed = true;
      devices?.removeEventListener("devicechange", refreshDevices);
      sounds.dispose();
      void select(null);
    },
    setForcedMuted(value: boolean) {
      if (forcedMuted === value) return;
      forcedMuted = value;
      if (value) {
        silenceMicrophone();
      }
      syncMic();
    },
    toggleMute() {
      if (
        state.pushToTalk ||
        state.deafened ||
        forcedMuted ||
        !state.canPublish ||
        state.status !== "connected"
      )
        return;
      continuous = !continuous;
      publish({ error: false });
      syncMic();
      if (continuous) void refreshDevices();
    },
    toggleDeafen() {
      const deafened = !state.deafened;
      if (deafened) {
        silenceMicrophone();
      }
      publish({ deafened });
      syncMic();
      if (active) {
        // LiveKit can restart attached audio on iOS without emitting a playback status change.
        for (const [track, element] of active.audio) {
          if (deafened && element) {
            detachAudio(track, element);
            active.audio.set(track, null);
          } else if (!deafened && !element) {
            active.audio.set(track, attachAudio(track));
          }
        }
      }
      if (!deafened) void startAudio();
    },
    setPushToTalk(enabled: boolean) {
      silenceMicrophone();
      publish({ pushToTalk: enabled });
      syncMic();
    },
    setPushToTalkHeld,
    setVolume(identity: string, volume: number) {
      const session = active;
      const participant = session?.room.remoteParticipants.get(identity);
      if (!session || !participant || !isCurrentSession(session)) return;
      const id = participantIdFromMediaIdentity(identity);
      volumes.delete(id);
      volumes.set(id, volume);
      const saved = [...volumes].filter(([, value]) => value !== 1).slice(-keptVolumes);
      savePreference(volumesKey, JSON.stringify(saved));
      participant.setVolume(volume);
      updateParticipants(session);
    },
    setDevice,
    refreshDevices,
    async pickOutput() {
      try {
        const device = await devices?.selectAudioOutput?.();
        if (!device) return;
        await refreshDevices();
        await setDevice("audiooutput", device.deviceId);
      } catch (e) {
        if (e instanceof Error && e.name === "NotAllowedError")
          publish({ error: "voiceOutputDenied" });
        else publish({ error: "voiceDeviceError" });
      }
    },
    startAudio,
  };
}
