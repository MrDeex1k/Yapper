import type { MicrophoneError } from "./voice-microphone";

export type AudioDeviceKind = "audioinput" | "audiooutput";
type VoiceError =
  | MicrophoneError
  | "voiceError"
  | "voiceDisconnected"
  | "voiceAccessDenied"
  | "voiceDeviceError"
  | "voicePlaybackError"
  | "voiceOutputDenied";
type VoiceStatus = "disconnected" | "connecting" | "connected" | "reconnecting";
export type VoiceParticipant = {
  identity: string;
  name: string;
  speaking: boolean;
  muted: boolean;
  local: boolean;
  volume: number;
};
export type VoiceState = {
  status: VoiceStatus;
  channel: string | null;
  retryChannel: string | null;
  muted: boolean;
  canPublish: boolean;
  deafened: boolean;
  pushToTalk: boolean;
  microphoneOnJoin: boolean;
  voiceSounds: boolean;
  error: VoiceError | false;
  audioBlocked: boolean;
  participants: VoiceParticipant[];
  devices: MediaDeviceInfo[];
  input: string;
  output: string;
  supportsOutput: boolean;
  supportsOutputPicker: boolean;
};

export const defaultDevice = "default";

export const initialVoiceState: VoiceState = {
  status: "disconnected",
  channel: null,
  retryChannel: null,
  muted: true,
  canPublish: false,
  deafened: false,
  pushToTalk: false,
  microphoneOnJoin: false,
  voiceSounds: true,
  error: false,
  audioBlocked: false,
  participants: [],
  devices: [],
  input: defaultDevice,
  output: defaultDevice,
  supportsOutput: false,
  supportsOutputPicker: false,
};

/** Saves a non-secret preference of this browser. */
export function savePreference(key: string, value: string) {
  try {
    window.localStorage.setItem(key, value);
  } catch {
    // Keep the current session usable if storage is unavailable.
  }
}

export function storedPreference(key: string) {
  try {
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}
