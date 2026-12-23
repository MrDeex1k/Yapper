import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { bindVoiceRequest } from "./api";
import { reloadIfUpdated } from "./update";
import { createVoiceSounds } from "./voice-sounds";
import {
  initialVoiceState,
  savePreference,
  storedPreference,
  type AudioDeviceKind,
  type VoiceState,
} from "./voice-state";

const desktopPointer = "(pointer: fine) and (hover: hover)";
const editableTarget = "input,textarea,select,[contenteditable]:not([contenteditable=false])";

function subscribeToPointer(change: () => void) {
  const query = window.matchMedia(desktopPointer);
  query.addEventListener("change", change);
  return () => query.removeEventListener("change", change);
}

function hasDesktopPointer() {
  return Boolean(window.yapperDesktop) || window.matchMedia(desktopPointer).matches;
}

function useKeyboardAvailability() {
  const desktop = useSyncExternalStore(subscribeToPointer, hasDesktopPointer);
  const [usedKeyboard, setUsedKeyboard] = useState(false);
  useEffect(() => {
    if (usedKeyboard) return;
    function detectKeyboard(event: KeyboardEvent) {
      if (
        event.isTrusted &&
        event.key === "Tab" &&
        !event.isComposing &&
        !event.altKey &&
        !event.ctrlKey &&
        !event.metaKey &&
        !(event.target instanceof Element && event.target.closest(editableTarget))
      ) {
        setUsedKeyboard(true);
      }
    }
    window.addEventListener("keydown", detectKeyboard, true);
    return () => window.removeEventListener("keydown", detectKeyboard, true);
  }, [usedKeyboard]);
  return desktop || usedKeyboard;
}

const importController = () => import("./voice-controller");

function preload() {
  void importController().catch(() => {
    // Joining reports a voice module that still cannot be loaded.
  });
}

type VoiceController = ReturnType<
  Awaited<ReturnType<typeof importController>>["createVoiceController"]
>;

/** Loads the voice module, most of the application's code, only when a call needs it. */
function createLazyVoice(onState: (next: VoiceState) => void) {
  // Bound now, because the workspace may switch accounts before the module arrives.
  const request = bindVoiceRequest();
  const sounds = createVoiceSounds();
  let controller: VoiceController | null = null;
  let loading: Promise<VoiceController> | null = null;
  let forcedMuted = false;
  let disposed = false;
  let attempt = 0;

  function load() {
    loading ??= importController()
      .then(({ createVoiceController }) => {
        controller = createVoiceController(onState, sounds, request);
        controller.setForcedMuted(forcedMuted);
        if (disposed) controller.dispose();
        return controller;
      })
      .catch((error: unknown) => {
        loading = null;
        throw error;
      });
    return loading;
  }
  return {
    get: () => controller,
    async join(channel: string, allowReload: () => boolean) {
      if (controller) return controller.join(channel);
      const version = ++attempt;
      // Browsers allow sound only from the click itself, not after the module has loaded.
      if (storedPreference("yapper.voice-sounds") !== "false") sounds.prepare();
      onState({ ...initialVoiceState, channel, status: "connecting" });
      try {
        const loaded = await load();
        if (version === attempt && !disposed) await loaded.join(channel);
      } catch {
        const current = () => version === attempt && !disposed;
        if (!current()) return;
        const reloaded = await reloadIfUpdated(() => current() && allowReload());
        if (reloaded || !current()) return;
        onState({ ...initialVoiceState, error: "voiceError", retryChannel: channel });
      }
    },
    async leave() {
      if (controller) return controller.leave();
      ++attempt;
      onState(initialVoiceState);
    },
    setForcedMuted(value: boolean) {
      forcedMuted = value;
      controller?.setForcedMuted(value);
    },
    dispose() {
      disposed = true;
      if (controller) controller.dispose();
      else sounds.dispose();
    },
  };
}

export function useVoice(forcedMuted = false, kicked = false, allowReload = () => true) {
  const controller = useRef<ReturnType<typeof createLazyVoice> | null>(null);
  const [state, setState] = useState(initialVoiceState);
  const canUsePushToTalk = useKeyboardAvailability();
  const pushToTalk = canUsePushToTalk && state.pushToTalk;
  useEffect(() => {
    const voice = createLazyVoice(setState);
    controller.current = voice;
    return () => {
      controller.current = null;
      voice.dispose();
    };
  }, []);
  useEffect(() => {
    controller.current?.setForcedMuted(forcedMuted);
  }, [forcedMuted]);
  useEffect(() => {
    if (kicked) void controller.current?.leave();
  }, [kicked]);
  useEffect(() => {
    if (!canUsePushToTalk && state.pushToTalk) controller.current?.get()?.setPushToTalk(false);
  }, [canUsePushToTalk, state.pushToTalk]);
  useEffect(() => {
    if (!pushToTalk || state.status !== "connected") return;
    const events = new AbortController();
    const { signal } = events;
    const release = () => controller.current?.get()?.setPushToTalkHeld(false);
    window.addEventListener("blur", release, { signal });
    window.addEventListener("pagehide", release, { signal });
    document.addEventListener("visibilitychange", release, { signal });
    window.addEventListener(
      "keydown",
      (event) => {
        if (
          event.code !== "Space" ||
          event.repeat ||
          event.isComposing ||
          event.defaultPrevented ||
          event.altKey ||
          event.ctrlKey ||
          event.metaKey ||
          event.shiftKey ||
          document.hidden
        )
          return;
        const target = event.target;
        if (
          target instanceof Element &&
          target.closest(`${editableTarget},button,a,summary,[role=button],[role=slider]`)
        )
          return;
        event.preventDefault();
        controller.current?.get()?.setPushToTalkHeld(true);
      },
      { signal },
    );
    window.addEventListener(
      "keyup",
      (event) => {
        if (event.code === "Space") release();
      },
      { signal },
    );
    return () => {
      events.abort();
      release();
    };
  }, [pushToTalk, state.status]);

  return {
    ...state,
    canUsePushToTalk,
    pushToTalk,
    preload,
    join: async (channel: string) => {
      if (!kicked) await controller.current?.join(channel, allowReload);
    },
    leave: async () => controller.current?.leave(),
    toggleMute: () => controller.current?.get()?.toggleMute(),
    toggleDeafen: () => controller.current?.get()?.toggleDeafen(),
    setPushToTalk: (enabled: boolean) => {
      if (enabled && !canUsePushToTalk) return;
      savePreference("yapper.push-to-talk", String(enabled));
      controller.current?.get()?.setPushToTalk(enabled);
    },
    setMicrophoneOnJoin: (enabled: boolean) =>
      controller.current?.get()?.setMicrophoneOnJoin(enabled),
    setVoiceSounds: (enabled: boolean) => controller.current?.get()?.setVoiceSounds(enabled),
    setVolume: (identity: string, volume: number) =>
      controller.current?.get()?.setVolume(identity, volume),
    setDevice: (kind: AudioDeviceKind, id: string) =>
      controller.current?.get()?.setDevice(kind, id),
    refreshDevices: () => controller.current?.get()?.refreshDevices(),
    pickOutput: () => controller.current?.get()?.pickOutput(),
    startAudio: () => controller.current?.get()?.startAudio(),
  };
}
