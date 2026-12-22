import { api, APIError } from "./api";

export type ConnectionState =
  | "connecting"
  | "connected"
  | "reconnecting"
  | "disconnected"
  | "kicked";
type EventPayload = { channelId?: string; authorId?: string; heartbeat?: number };
type EventsObserver = {
  onEvent: (type: string, payload: EventPayload) => void;
  onStatus: (status: ConnectionState) => void;
  onError: (error: unknown) => void;
};

const serverRestart = 1012;
const kicked = 4001;
/** A connection has this long to deliver its first event. */
const openingMs = 15_000;
/** Connections that end sooner keep the growing delay, so a flapping server is not hammered. */
const stableMs = 10_000;

/** Waits between half and all of a delay that doubles with every attempt. */
export function retryDelay(attempt: number, base = 1000, max = 30_000) {
  const ceiling = Math.min(max, base * 2 ** attempt);
  return ceiling / 2 + (Math.random() * ceiling) / 2;
}

/** Keeps one event connection open for the whole session, independent of the open channel. */
export function subscribeEvents(observer: EventsObserver) {
  const controller = new AbortController();
  const { signal } = controller;
  let socket: WebSocket | undefined;
  let retry: ReturnType<typeof setTimeout> | undefined;
  let watchdog: ReturnType<typeof setTimeout> | undefined;
  let status: ConnectionState = "connecting";
  let requesting = false;
  let attempt = 0;
  let readyAt: number | undefined;
  let lastDataAt = 0;
  let silenceMs = 0;

  function setStatus(next: ConnectionState) {
    status = next;
    observer.onStatus(next);
  }
  function drop() {
    clearTimeout(watchdog);
    if (readyAt !== undefined && performance.now() - readyAt >= stableMs) attempt = 0;
    readyAt = undefined;
    if (!socket) return;
    socket.onclose = null;
    socket.onmessage = null;
    socket.close();
    socket = undefined;
  }
  function reconnect(delay = retryDelay(attempt)) {
    drop();
    clearTimeout(retry);
    attempt += 1;
    setStatus("reconnecting");
    retry = setTimeout(() => void connect(), delay);
  }
  function expectData(ms: number) {
    clearTimeout(watchdog);
    watchdog = setTimeout(() => reconnect(), ms);
  }
  function receive(event: MessageEvent) {
    lastDataAt = performance.now();
    let envelope: { type: string; payload?: EventPayload };
    try {
      envelope = JSON.parse(String(event.data)) as typeof envelope;
    } catch {
      return;
    }
    if (envelope.type === "ready") {
      readyAt = lastDataAt;
      // Older servers do not announce heartbeats, so their silence proves nothing.
      silenceMs = (envelope.payload?.heartbeat ?? 0) * 2500;
      setStatus("connected");
      observer.onError(null);
    }
    if (silenceMs > 0) expectData(silenceMs);
    else clearTimeout(watchdog);
    observer.onEvent(envelope.type, envelope.payload ?? {});
  }
  async function connect() {
    if (requesting || socket || signal.aborted) return;
    clearTimeout(retry);
    requesting = true;
    try {
      const { ticket } = await api.ticket(signal);
      if (signal.aborted) return;
      const address = new URL("/api/v1/events", location.href);
      address.protocol = location.protocol === "https:" ? "wss:" : "ws:";
      socket = new WebSocket(address, ["yapper.v1", `yapper.ticket.${ticket}`]);
      silenceMs = 0;
      expectData(openingMs);
      socket.onmessage = receive;
      socket.onclose = ({ code }) => {
        if (code === kicked) {
          drop();
          setStatus("kicked");
          return;
        }
        // Everyone loses the connection at once during a restart, so spread the returns.
        if (code === serverRestart) attempt = Math.max(attempt, 1);
        reconnect();
      };
    } catch (e) {
      if (signal.aborted) return;
      observer.onError(e);
      if (e instanceof APIError && e.status === 403) setStatus("disconnected");
      else reconnect();
    } finally {
      requesting = false;
    }
  }
  function connectNow() {
    if (signal.aborted || requesting || status === "kicked" || status === "disconnected") return;
    drop();
    void connect();
  }

  window.addEventListener(
    "online",
    () => {
      // A connection from before the outage cannot be trusted, even if it has not failed yet.
      if (status === "connected") setStatus("reconnecting");
      connectNow();
    },
    { signal },
  );
  document.addEventListener(
    "visibilitychange",
    () => {
      if (document.visibilityState !== "visible") return;
      if (status === "connected") {
        // Timers stop while a device sleeps, so the watchdog may not have noticed the silence.
        if (silenceMs === 0 || performance.now() - lastDataAt <= silenceMs / 2) return;
        setStatus("reconnecting");
      } else if (socket) return;
      connectNow();
    },
    { signal },
  );
  void connect();
  return {
    /** Tries again after access was refused, for example when the user opens another channel. */
    retryAccess() {
      if (status !== "disconnected") return;
      setStatus("connecting");
      void connect();
    },
    close() {
      controller.abort();
      clearTimeout(retry);
      drop();
    },
  };
}
