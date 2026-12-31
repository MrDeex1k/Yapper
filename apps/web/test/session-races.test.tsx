import { test, expect, jest, mock, spyOn } from "bun:test";
import type { CurrentUser, MemberPage, Message } from "@yapper/api";
import { Window } from "happy-dom";
import { act, createElement, useLayoutEffect } from "react";
import { createRoot } from "react-dom/client";
const browser = new Window({ url: "http://localhost:5173" });
Object.assign(globalThis, {
  window: browser,
  document: browser.document,
  navigator: browser.navigator,
  Node: browser.Node,
  Element: browser.Element,
  HTMLElement: browser.HTMLElement,
  HTMLMediaElement: browser.HTMLMediaElement,
  ResizeObserver: browser.ResizeObserver,
  requestAnimationFrame: browser.requestAnimationFrame.bind(browser),
  cancelAnimationFrame: browser.cancelAnimationFrame.bind(browser),
  getComputedStyle: browser.getComputedStyle.bind(browser),
  MutationObserver: browser.MutationObserver,
  Document: browser.Document,
  ShadowRoot: browser.ShadowRoot,
  location: browser.location,
  IS_REACT_ACT_ENVIRONMENT: true,
});
let waitForConnect: (() => Promise<void>) | undefined;
let voiceRequests: string[] = [];
let grantNumber = 0;
let activeRooms = new Set<TestRoom>();
let peakRooms = 0;
let canPublish = true;
let audioStarts = 0;
let failNextResume = false;
const publications: boolean[] = [];
class RawMicrophone extends EventTarget {
  enabled = true;
  readyState = "live";
  stop() {
    this.enabled = false;
    this.readyState = "ended";
  }
}
class TestAudioTrack {
  constructor(readonly mediaStreamTrack: RawMicrophone) {}
  stop() {
    this.mediaStreamTrack.stop();
  }
  async mute() {
    this.mediaStreamTrack.enabled = false;
  }
  async unmute() {
    this.mediaStreamTrack.enabled = true;
  }
}
let capture = async (_options: MediaStreamConstraints) => mockStream(new RawMicrophone());
function mockStream(raw: RawMicrophone) {
  return { getAudioTracks: () => [raw], getTracks: () => [raw] };
}
const deviceEvents = new EventTarget();
Object.defineProperty(browser.navigator, "mediaDevices", {
  get: () => deviceEvents,
});
Object.assign(deviceEvents, {
  getUserMedia: (options: MediaStreamConstraints) => capture(options),
});
class TestRoom {
  static latest: TestRoom;
  localParticipant = {
    identity: "guest",
    name: "guest",
    isSpeaking: false,
    publishTrack: async (track: TestAudioTrack) => {
      publications.push(track.mediaStreamTrack.enabled);
    },
    unpublishTrack: async () => {},
  };
  remoteParticipants = new Map<
    string,
    { identity: string; name: string; isSpeaking: boolean; setVolume: (value: number) => void }
  >();
  canPlaybackAudio = true;
  listeners = new Map<string, (...args: unknown[]) => void>();
  cancel = Promise.withResolvers<void>();
  constructor() {
    TestRoom.latest = this;
  }
  static async getLocalDevices() {
    return [];
  }
  on(event: string, cb: (...args: unknown[]) => void) {
    this.listeners.set(event, cb);
    return this;
  }
  emit(event: string, ...args: unknown[]) {
    this.listeners.get(event)?.(...args);
  }
  async connect() {
    activeRooms.add(this);
    peakRooms = Math.max(peakRooms, activeRooms.size);
    if (waitForConnect) await Promise.race([waitForConnect(), this.cancel.promise]);
  }
  async disconnect() {
    activeRooms.delete(this);
    this.cancel.resolve();
    this.emit("Disconnected", 1);
  }
  async startAudio() {
    audioStarts++;
  }
  async switchActiveDevice(kind: string, id: string) {
    voiceRequests.push(`device:${kind}:${id}`);
    return true;
  }
}
const roomEvents = Object.fromEntries(
  [
    "ParticipantConnected",
    "ParticipantDisconnected",
    "ActiveSpeakersChanged",
    "TrackMuted",
    "TrackUnmuted",
    "TrackPublished",
    "TrackUnpublished",
    "TrackSubscribed",
    "TrackUnsubscribed",
    "AudioPlaybackStatusChanged",
    "ConnectionStateChanged",
    "Disconnected",
  ].map((name) => [name, name]),
);
mock.module("livekit-client", () => ({
  Room: TestRoom,
  RoomEvent: roomEvents,
  LocalAudioTrack: TestAudioTrack,
  Track: { Kind: { Audio: "audio" }, Source: { Microphone: "microphone" } },
  ConnectionState: {
    Connected: "connected",
    Reconnecting: "reconnecting",
    SignalReconnecting: "signal",
  },
  DisconnectReason: {
    UNKNOWN_REASON: 0,
    SERVER_SHUTDOWN: 3,
    PARTICIPANT_REMOVED: 4,
    STATE_MISMATCH: 6,
    SIGNAL_CLOSE: 9,
    CONNECTION_TIMEOUT: 14,
    MEDIA_FAILURE: 15,
  },
}));
class TestSocket {
  static last: TestSocket;
  static opened = 0;
  closed = false;
  onmessage?: (event: { data: string }) => void;
  onclose?: (event: { code: number }) => void;
  constructor() {
    TestSocket.last = this;
    TestSocket.opened++;
  }
  emit(
    type: string,
    payload?: Partial<Message> & { heartbeat?: number; previousRevision?: number },
  ) {
    this.onmessage?.({ data: JSON.stringify({ type, payload }) });
  }
  close() {
    this.closed = true;
  }
}
Object.assign(globalThis, { WebSocket: TestSocket });
const sample = {
  id: "first",
  authorId: "guest",
  nickname: "guest",
  channelId: "a",
  requestId: "request",
  sequence: 1,
  body: "before",
  createdAt: new Date().toISOString(),
  revision: 1,
  bodyRevision: 0,
  attachments: [],
  reactions: [],
};
const calls: string[] = [];
let readChangesOverride:
  | ((channel: string, revision: number) => Promise<{ changes: typeof changes }>)
  | undefined;
let changes: { id: string; revision: number; message: typeof sample | null }[] = [];
const {
  restoreAccount,
  login,
  logout,
  APIError,
  bindVoiceRequest,
  request: requestFromServer,
} = await import("../src/api");
const readMembers = mock(async (): Promise<MemberPage> => ({ members: [], next: "" }));
const readAudit = mock(async () => ({ events: [] }));
const readTimeline = mock(async (channel: string) => ({
  messages: [{ ...sample, channelId: channel }],
  before: 0,
  revision: 1,
}));
const readReport = mock(async () => ({}));
const sendMessage = mock(async (channelId: string, input: { requestId: string; body: string }) => ({
  ...sample,
  ...input,
  id: input.requestId,
  channelId,
  sequence: 2,
  revision: 2,
}));
let useRealVoiceRequests = false;
let beforeGrant: ((channelId?: string) => Promise<void>) | undefined;
mock.module("../src/api", () => ({
  api: {
    ticket: async () => ({ ticket: "ticket" }),
    members: readMembers,
    audit: readAudit,
    timeline: readTimeline,
    markRead: readReport,
    send: sendMessage,
    messageChanges: async (channel: string, revision: number) => {
      calls.push(channel);
      if (readChangesOverride) return readChangesOverride(channel, revision);
      return { changes: changes.filter((change) => change.revision > revision) };
    },
  },
  APIError,
  bindVoiceRequest: () => (useRealVoiceRequests ? bindVoiceRequest() : fakeVoiceRequest),
}));
async function fakeVoiceRequest(
  path: string,
  input: { channelId?: string; identity?: string; resumeIdentity?: string },
) {
  if (path.endsWith("grant")) {
    const identity = `guest:${input.channelId}:${++grantNumber}`;
    voiceRequests.push(
      `grant:${identity}${input.resumeIdentity ? `/resume:${input.resumeIdentity}` : ""}`,
    );
    await beforeGrant?.(input.channelId);
    if (input.resumeIdentity && failNextResume) {
      failNextResume = false;
      throw new APIError("test_failure", 503);
    }
    return {
      identity,
      channelId: input.channelId,
      token: "test",
      url: "ws://localhost",
      canPublish,
    };
  }
  voiceRequests.push(`leave:${input.identity}`);
  return { left: true };
}
const refreshCommunity = async (): Promise<CurrentUser | undefined> => undefined;
const { useConversation } = await import("../src/use-conversation");
const { useVoice } = await import("../src/use-voice");
const { createVoiceController } = await import("../src/voice-controller");
const { initialVoiceState } = await import("../src/voice-state");

const { ModerationPanel } = await import("../src/moderation-panel");
const { MessageHistory, continuesGroup } = await import("../src/message-history");

test("group adjacent messages by participant, channel, local day and elapsed time", () => {
  const first = { authorId: "a", channelId: "chat", createdAt: "2026-03-16T12:00:00" };
  const at = (time: string) => ({ ...first, createdAt: time });
  expect(continuesGroup(undefined, first)).toBe(false);
  expect(continuesGroup(first, first)).toBe(true);
  expect(continuesGroup(first, at("2026-03-16T12:05:00"))).toBe(true);
  expect(continuesGroup(first, at("2026-03-16T12:05:00.001"))).toBe(false);
  expect(continuesGroup(first, at("2026-03-16T11:59:59"))).toBe(false);
  expect(continuesGroup(first, { ...first, authorId: "b" })).toBe(false);
  expect(continuesGroup(first, { ...first, channelId: "other" })).toBe(false);
  expect(continuesGroup(at("2026-03-16T23:59:59"), at("2026-03-17T00:00:00"))).toBe(false);
  expect(continuesGroup(first, at("invalid"))).toBe(false);
});
const { createDrafts } = await import("../src/drafts");
const { MessageComposer } = await import("../src/message-composer");

function mountConversation(
  refresh: (signal: AbortSignal) => Promise<CurrentUser | undefined> = refreshCommunity,
) {
  const root = createRoot(document.createElement("div"));
  const view = { current: null as unknown as ReturnType<typeof useConversation> };
  let renders = 0;
  function Harness({ channel }: { channel: string }) {
    const value = useConversation(channel, "guest", refresh);
    renders++;
    useLayoutEffect(() => {
      view.current = value;
    });
    return null;
  }
  return {
    view,
    renders: () => renders,
    open: (channel: string) => act(async () => root.render(<Harness channel={channel} />)),
    close: () => act(async () => root.unmount()),
  };
}

for (const { path, run } of [
  { path: "/api/auth/get-session", run: restoreAccount },
  { path: "/api/auth/token", run: () => login("moderator", "password") },
]) {
  test(`the account deadline covers the JSON body at ${path}`, async () => {
    const immediate = setImmediate;
    const nextTurn = () => new Promise<void>((resolve) => immediate(resolve));
    jest.useFakeTimers();
    const headersReceived = Promise.withResolvers<void>();
    const fetchMock = spyOn(globalThis, "fetch").mockImplementation(async (url, init) => {
      if (url !== path) return new Response("{}");
      const signal = init?.signal;
      return new Response(
        new ReadableStream({
          start(controller) {
            controller.enqueue(new TextEncoder().encode("{"));
            signal?.addEventListener("abort", () => controller.error(signal.reason), {
              once: true,
            });
            headersReceived.resolve();
          },
        }),
        { headers: { "Content-Type": "application/json" } },
      );
    });
    try {
      let outcome = "pending";
      void run().then(
        () => {
          outcome = "completed";
        },
        (error: DOMException) => {
          outcome = error.name;
        },
      );
      await headersReceived.promise;
      await nextTurn();
      jest.advanceTimersByTime(7999);
      await nextTurn();
      expect(outcome).toBe("pending");
      jest.advanceTimersByTime(1);
      await nextTurn();
      expect(outcome).toBe("AbortError");
    } finally {
      fetchMock.mockRestore();
      jest.useRealTimers();
    }
  });
}

test("a rejected token is refreshed once for all requests and an AUTH outage keeps the sign-in", async () => {
  let issued = 0;
  let accepted = "token-1";
  let tokenStatus = 200;
  const denied = (code: string) => Response.json({ code }, { status: 403 });
  const fetchMock = spyOn(globalThis, "fetch").mockImplementation(async (path, init) => {
    if (path === "/api/auth/token")
      return tokenStatus === 200
        ? Response.json({ token: `token-${++issued}` })
        : Response.json({}, { status: tokenStatus });
    if (path === "/api/v1/banned") return denied("participant_banned");
    if (!String(path).startsWith("/api/v1/")) return Response.json({});
    const bearer = new Headers(init?.headers).get("Authorization");
    return bearer === `Bearer ${accepted}` ? Response.json({ bearer }) : denied("access_denied");
  });
  const read = () => requestFromServer<{ bearer: string }>("/api/v1/me");
  try {
    await login("moderator", "password");
    accepted = "token-2";
    const replies = await Promise.all([read(), read(), read()]);
    expect(replies.map(({ bearer }) => bearer)).toEqual(Array(3).fill("Bearer token-2"));
    expect(issued).toBe(2);

    await expect(requestFromServer("/api/v1/banned")).rejects.toMatchObject({
      code: "participant_banned",
    });
    expect(issued).toBe(2);

    accepted = "token-3";
    for (tokenStatus of [503, 429]) {
      await expect(read()).rejects.toMatchObject({ status: tokenStatus });
    }
    tokenStatus = 200;
    expect(await read()).toEqual({ bearer: "Bearer token-3" });

    accepted = "never";
    await expect(read()).rejects.toMatchObject({ status: 403 });
    expect(issued).toBe(4);

    tokenStatus = 401;
    await expect(read()).rejects.toMatchObject({ status: 401 });
    const calls = fetchMock.mock.calls.length;
    await expect(read()).rejects.toMatchObject({ status: 401 });
    await expect(requestFromServer("/api/v1/messages", {})).rejects.toMatchObject({ status: 401 });
    expect(fetchMock.mock.calls).toHaveLength(calls);
  } finally {
    fetchMock.mockImplementation(async () => Response.json({}));
    await logout();
    fetchMock.mockRestore();
  }
});

test("an edit in progress returns with its channel without taking the focus", async () => {
  browser.sessionStorage.clear();
  const container = document.createElement("div");
  document.body.append(container);
  const own = { ...sample, authorId: "viewer" };
  const history = () => (
    <MessageHistory
      items={[own]}
      historyReady
      loadingHistory={false}
      hasOlder={false}
      loadingOlder={false}
      onLoadOlder={() => {}}
      onChanged={() => {}}
      onModerate={() => {}}
      onModerationError={() => {}}
      onModerationNotice={() => {}}
      archived={false}
      locked={false}
      user={{
        participant: { id: "viewer", nickname: "Viewer", role: "participant", micMuted: false },
        channels: [],
        categories: [],
        account: false,
        unread: [],
      }}
      drafts={createDrafts("viewer")}
      locale="en"
    />
  );
  const field = () => container.querySelector("textarea");
  let root = createRoot(container);
  try {
    await act(async () => root.render(history()));
    await act(async () =>
      container.querySelector<HTMLElement>('[aria-label="Message actions"]')?.click(),
    );
    const edit = Array.from(document.querySelectorAll<HTMLElement>('[role="menuitem"]')).find(
      (item) => item.textContent === "Edit message",
    );
    expect(edit).toBeDefined();
    await act(async () => edit?.click());
    expect(document.activeElement).toBe(field());
    // Happy DOM does not support the input events React listens for, so call the handler.
    await act(async () => {
      const [, props] =
        Object.entries(field() ?? {}).find(([key]) => key.startsWith("__reactProps$")) ?? [];
      (props as { onChange: (event: unknown) => void }).onChange({ target: { value: "Better" } });
    });
    await act(async () => root.unmount());

    root = createRoot(container);
    await act(async () => root.render(history()));
    expect(field()?.value).toBe("Better");
    expect(document.activeElement).not.toBe(field());
  } finally {
    await act(async () => root.unmount());
    container.remove();
    browser.sessionStorage.clear();
  }
});

test("a failed staff sign-in keeps guest requests on the guest session", async () => {
  const membershipStarted = Promise.withResolvers<void>();
  const membership = Promise.withResolvers<Response>();
  const guest = { participant: { id: "guest" }, account: false };
  const fetchMock = spyOn(globalThis, "fetch").mockImplementation(async (path, init) => {
    if (path === "/api/auth/token") return Response.json({ token: "staff-token" });
    if (path === "/api/v1/me") {
      if (new Headers(init?.headers).get("Authorization") === "Bearer staff-token") {
        membershipStarted.resolve();
        return membership.promise;
      }
      return Response.json(guest);
    }
    return Response.json({});
  });
  const signIn = login("moderator", "password");
  try {
    await membershipStarted.promise;
    expect(await requestFromServer("/api/v1/me")).toEqual(guest);
    membership.resolve(Response.json({ code: "service_unavailable" }, { status: 503 }));
    await expect(signIn).rejects.toBeInstanceOf(Error);
    expect(fetchMock).toHaveBeenCalledWith("/api/auth/sign-out", expect.anything());
    expect(await requestFromServer("/api/v1/me")).toEqual(guest);
  } finally {
    membership.resolve(Response.json({}, { status: 503 }));
    await signIn.catch(() => undefined);
    fetchMock.mockRestore();
  }
});

test("a guest voice grant arriving during staff sign-in is released as the guest", async () => {
  const grantRequested = Promise.withResolvers<void>();
  const grant = Promise.withResolvers<Response>();
  const leaves: { identity: string; authorization: string | null }[] = [];
  const fetchMock = spyOn(globalThis, "fetch").mockImplementation(async (path, init) => {
    if (path === "/api/auth/token") return Response.json({ token: "staff-token" });
    if (path === "/api/v1/me")
      return Response.json({ participant: { id: "staff" }, account: true });
    if (path === "/api/v1/voice/grant") {
      grantRequested.resolve();
      return grant.promise;
    }
    if (path === "/api/v1/voice/leave") {
      leaves.push({
        identity: JSON.parse(String(init?.body)).identity,
        authorization: new Headers(init?.headers).get("Authorization"),
      });
    }
    return Response.json({});
  });
  const lateGrant = {
    identity: "guest:late",
    channelId: "voice",
    token: "voice-token",
    url: "ws://localhost",
    canPublish: true,
  };
  useRealVoiceRequests = true;
  const controller = createVoiceController(() => {});
  const joining = controller.join("voice");
  try {
    await grantRequested.promise;
    await login("moderator", "password");
    controller.dispose();
    grant.resolve(Response.json(lateGrant));
    await joining;
    expect(leaves).toEqual([{ identity: lateGrant.identity, authorization: null }]);
    await requestFromServer("/api/v1/me");
    expect(fetchMock.mock.calls.at(-1)?.[1]?.headers).toMatchObject({
      Authorization: "Bearer staff-token",
    });
  } finally {
    controller.dispose();
    grant.resolve(Response.json(lateGrant));
    await joining;
    await logout();
    useRealVoiceRequests = false;
    fetchMock.mockRestore();
  }
});

test("moderation retries a failed participant directory independently of the audit", async () => {
  const container = document.createElement("div");
  const root = createRoot(container);
  const member = {
    id: "guest",
    nickname: "Guest",
    role: "participant",
    micMuted: false,
    banned: false,
    registered: false,
    canBlockIp: false,
    ipBlocked: false,
  } as const;
  readMembers.mockClear();
  readAudit.mockClear();
  readMembers.mockRejectedValueOnce(new Error("directory unavailable"));
  readMembers.mockResolvedValueOnce({ members: [member], next: "" });
  readAudit.mockRejectedValueOnce(new Error("audit unavailable"));
  const button = (label: string) => {
    const found = Array.from(container.querySelectorAll("button")).find(
      (element) => element.textContent === label,
    );
    if (!found) throw new Error(`missing button: ${label}`);
    return found;
  };
  try {
    await act(async () =>
      root.render(
        <ModerationPanel
          actor={{ id: "staff", nickname: "Staff", role: "moderator", micMuted: false }}
          locale="en"
          target={{ id: "", request: 0 }}
          revision={0}
          onClose={() => {}}
        />,
      ),
    );
    const selector = container.querySelector("select");
    expect(selector?.disabled).toBe(true);
    await act(async () => button("Reload").click());
    expect(readMembers).toHaveBeenCalledTimes(1);
    expect(readAudit).toHaveBeenCalledTimes(2);
    expect(selector?.disabled).toBe(true);
    await act(async () => button("Reload participants").click());
    expect(selector?.disabled).toBe(false);
    expect(selector?.options[1]?.value).toBe("guest");
    expect(readMembers).toHaveBeenCalledTimes(2);
    expect(readAudit).toHaveBeenCalledTimes(2);
    expect(container.textContent).not.toContain("Could not load participants.");
  } finally {
    await act(async () => root.unmount());
  }
});

test("chat shows the empty state only after the new channel's history resolves empty", async () => {
  const container = document.createElement("div");
  const root = createRoot(container);
  const emptyText = "Tutaj zaczyna się rozmowa.";
  const user: CurrentUser = {
    participant: { id: "viewer", nickname: "Viewer", role: "participant", micMuted: false },
    channels: [],
    categories: [],
    account: false,
    unread: [],
  };
  function Harness({ channel }: { channel: string }) {
    const conversation = useConversation(channel, "guest", refreshCommunity);
    return (
      <MessageHistory
        key={channel}
        items={conversation.messages}
        historyReady={conversation.historyReady}
        loadingHistory={conversation.loadingHistory}
        hasOlder={conversation.hasOlder}
        loadingOlder={conversation.loadingOlder}
        onLoadOlder={conversation.loadOlder}
        onChanged={conversation.refresh}
        onModerate={() => {}}
        onModerationError={() => {}}
        onModerationNotice={() => {}}
        archived={false}
        locked={false}
        user={user}
        drafts={drafts}
        locale="pl"
      />
    );
  }
  const drafts = createDrafts("viewer");
  type Page = Awaited<ReturnType<typeof readTimeline>>;
  const secondPage = Promise.withResolvers<Page>();
  const emptyPage = Promise.withResolvers<Page>();
  const busy = () => container.querySelector("section")?.getAttribute("aria-busy");
  try {
    await act(async () => root.render(<Harness channel="a" />));
    await act(async () => TestSocket.last.emit("ready"));
    expect(container.textContent).toContain("before");

    readTimeline.mockImplementationOnce(() => secondPage.promise);
    await act(async () => root.render(<Harness channel="b" />));
    await act(async () => TestSocket.last.emit("ready"));
    expect(busy()).toBe("true");
    expect(container.textContent).not.toContain("before");
    expect(container.textContent).not.toContain(emptyText);
    await act(async () =>
      secondPage.resolve({
        messages: [{ ...sample, channelId: "b", body: "Second channel" }],
        before: 0,
        revision: 1,
      }),
    );
    expect(container.textContent).toContain("Second channel");
    expect(busy()).toBe("false");

    readTimeline.mockImplementationOnce(() => emptyPage.promise);
    await act(async () => root.render(<Harness channel="c" />));
    await act(async () => TestSocket.last.emit("ready"));
    expect(container.textContent).not.toContain(emptyText);
    await act(async () => emptyPage.resolve({ messages: [], before: 0, revision: 0 }));
    expect(container.textContent).toContain(emptyText);
    expect(busy()).toBe("false");
  } finally {
    await act(async () => root.unmount());
  }
});

test("chat applies durable edits and reconnect deletions, ignoring a stale channel refresh", async () => {
  const container = document.createElement("div");
  const root = createRoot(container);
  let conversation!: ReturnType<typeof useConversation>;
  function Harness({ channel }: { channel: string }) {
    const value = useConversation(channel, "guest", refreshCommunity);
    useLayoutEffect(() => {
      conversation = value;
    });
    return null;
  }
  try {
    await act(async () => root.render(createElement(Harness, { channel: "a" })));
    await act(async () => TestSocket.last.emit("ready"));
    expect(conversation.messages.map((message) => message.body)).toEqual(["before"]);
    changes = [{ id: sample.id, revision: 2, message: { ...sample, body: "after", revision: 2 } }];
    await act(async () => TestSocket.last.emit("messages.changed", { channelId: "a" }));
    expect(conversation.messages.map((message) => message.body)).toEqual(["after"]);
    changes = [{ id: sample.id, revision: 3, message: null }];
    await act(async () => TestSocket.last.emit("ready"));
    expect(conversation.messages).toHaveLength(0);
    const refresh = conversation.refresh;
    changes = [];
    await act(async () => root.render(createElement(Harness, { channel: "b" })));
    await act(async () => TestSocket.last.emit("ready"));
    calls.length = 0;
    await act(async () => refresh("a"));
    expect(calls).toEqual([]);
    expect(conversation.messages.map((message) => message.channelId)).toEqual(["b"]);
  } finally {
    await act(async () => root.unmount());
  }
});

test("chat publishes a deletion before the next change batch and clears its recovered error", async () => {
  const root = createRoot(document.createElement("div"));
  let conversation!: ReturnType<typeof useConversation>;
  function Harness() {
    const value = useConversation("a", "guest", refreshCommunity);
    useLayoutEffect(() => {
      conversation = value;
    });
    return null;
  }
  const secondBatch = Promise.withResolvers<{ changes: typeof changes }>();
  const requestedSecondBatch = Promise.withResolvers<void>();
  const fault = new APIError("test_failure", 503);
  changes = [];
  try {
    await act(async () => root.render(createElement(Harness)));
    await act(async () => TestSocket.last.emit("ready"));
    expect(conversation.messages).toHaveLength(1);
    const batch = Array.from({ length: 100 }, (_, index) => ({
      id: index === 0 ? sample.id : String(index),
      revision: index + 2,
      message: null,
    }));
    readChangesOverride = async (_channel, after) => {
      if (after === 1) return { changes: batch };
      requestedSecondBatch.resolve();
      return secondBatch.promise;
    };
    await act(async () => {
      TestSocket.last.emit("messages.changed", { channelId: "a" });
      await requestedSecondBatch.promise;
    });
    expect(conversation.messages).toHaveLength(0);
    await act(async () => secondBatch.reject(fault));
    expect(conversation.error).toBe(fault);
    readChangesOverride = undefined;
    await act(async () => conversation.refresh("a"));
    expect(conversation.error).toBeNull();
    expect(conversation.messages).toHaveLength(0);
  } finally {
    readChangesOverride = undefined;
    await act(async () => root.unmount());
  }
});

test("channels share one event connection and a visited channel returns without a new page", async () => {
  changes = [];
  const { view, open, close } = mountConversation();
  const opened = TestSocket.opened;
  readTimeline.mockClear();
  try {
    await open("a");
    // History does not wait for the event connection.
    expect(view.current.messages).toHaveLength(1);
    await act(async () => TestSocket.last.emit("ready"));
    await open("b");
    expect(view.current.status).toBe("connected");
    changes = [{ id: sample.id, revision: 2, message: { ...sample, body: "after", revision: 2 } }];
    const blocked = Promise.withResolvers<{ changes: typeof changes }>();
    readChangesOverride = () => blocked.promise;
    await open("a");
    expect(view.current.messages.map((message) => message.body)).toEqual(["before"]);
    await act(async () => blocked.resolve({ changes }));
    expect(view.current.messages.map((message) => message.body)).toEqual(["after"]);
    expect(readTimeline).toHaveBeenCalledTimes(2);
    expect(TestSocket.opened).toBe(opened + 1);
  } finally {
    readChangesOverride = undefined;
    changes = [];
    await close();
  }
});

test("a sent message appears from its response unless its deletion is already known", async () => {
  changes = [];
  const { view, open, close } = mountConversation();
  const sent = { ...sample, id: "sent", sequence: 2, revision: 2 };
  try {
    await open("a");
    await act(async () => TestSocket.last.emit("ready"));
    calls.length = 0;
    await act(async () => view.current.sent(sent));
    expect(view.current.messages.map(({ id }) => id)).toEqual(["first", "sent"]);
    expect(calls).toEqual([]);
    changes = [{ id: "sent", revision: 3, message: null }];
    await act(async () => TestSocket.last.emit("messages.changed", { channelId: "a" }));
    await act(async () => view.current.sent(sent));
    expect(view.current.messages.map(({ id }) => id)).toEqual(["first"]);
  } finally {
    changes = [];
    await close();
  }
});

test("a silent event connection is replaced, sooner when the network returns", async () => {
  jest.useFakeTimers();
  const { view, open, close } = mountConversation();
  const advance = (ms: number) => act(async () => void jest.advanceTimersByTime(ms));
  try {
    await open("a");
    const first = TestSocket.last;
    await act(async () => first.emit("ready", { heartbeat: 20 }));
    await advance(40_000);
    await act(async () => first.emit("heartbeat"));
    await advance(49_000);
    expect(view.current.status).toBe("connected");
    await advance(1_000);
    expect(view.current.status).toBe("reconnecting");
    expect(first.closed).toBe(true);
    await advance(1_000);
    const second = TestSocket.last;
    expect(second).not.toBe(first);

    // A server without heartbeats may stay silent.
    await act(async () => second.emit("ready"));
    await advance(600_000);
    expect(view.current.status).toBe("connected");

    await act(async () => second.onclose?.({ code: 1012 }));
    expect(TestSocket.last).toBe(second);
    await act(async () => void browser.dispatchEvent(new browser.Event("online")));
    expect(TestSocket.last).not.toBe(second);
    await act(async () => TestSocket.last.emit("ready"));
    expect(view.current.status).toBe("connected");

    await act(async () => TestSocket.last.onclose?.({ code: 4001 }));
    const kicked = TestSocket.last;
    await act(async () => void browser.dispatchEvent(new browser.Event("online")));
    await advance(60_000);
    expect(view.current.status).toBe("kicked");
    expect(TestSocket.last).toBe(kicked);
  } finally {
    await close();
    jest.useRealTimers();
  }
});

test("a failed community refresh is retried and clears only its own error", async () => {
  jest.useFakeTimers();
  changes = [];
  const fault = new APIError("service_unavailable", 503);
  const refresh = mock(async (_signal: AbortSignal) => {});
  const { view, open, close } = mountConversation(refresh);
  const advance = (ms: number) => act(async () => void jest.advanceTimersByTime(ms));
  try {
    await open("a");
    await act(async () => TestSocket.last.emit("ready"));
    refresh.mockRejectedValueOnce(fault);
    await act(async () => TestSocket.last.emit("catalog.changed"));
    expect(view.current.error).toBe(fault);
    // Reading messages does not hide a problem that is still there.
    await act(async () => TestSocket.last.emit("messages.changed", { channelId: "a" }));
    expect(view.current.error).toBe(fault);
    await advance(2_000);
    expect(refresh).toHaveBeenCalledTimes(3);
    expect(view.current.error).toBeNull();

    // A later event replaces the waiting retry.
    refresh.mockRejectedValueOnce(fault);
    await act(async () => TestSocket.last.emit("catalog.changed"));
    await act(async () => TestSocket.last.emit("members.changed"));
    expect(view.current.error).toBeNull();
    await advance(60_000);
    expect(refresh).toHaveBeenCalledTimes(5);

    // A refusal does not change by asking again.
    refresh.mockRejectedValueOnce(new APIError("access_denied", 403));
    await act(async () => TestSocket.last.emit("catalog.changed"));
    await advance(60_000);
    expect(refresh).toHaveBeenCalledTimes(6);

    refresh.mockRejectedValueOnce(fault);
    await act(async () => TestSocket.last.emit("catalog.changed"));
    await close();
    await advance(60_000);
    expect(refresh).toHaveBeenCalledTimes(7);
  } finally {
    await close();
    jest.useRealTimers();
  }
});

test("a change read without changes does not render the messages again", async () => {
  changes = [];
  const { view, renders, open, close } = mountConversation();
  try {
    await open("a");
    await act(async () => TestSocket.last.emit("ready"));
    const { messages, refresh, loadOlder } = view.current;
    const before = renders();
    calls.length = 0;
    await act(async () => TestSocket.last.emit("messages.changed", { channelId: "a" }));
    expect(calls).toEqual(["a"]);
    expect(renders()).toBe(before);
    expect(view.current.messages).toBe(messages);
    // The memoized history is drawn again only if what it receives changes.
    await open("b");
    expect(view.current.refresh).toBe(refresh);
    expect(view.current.loadOlder).toBe(loadOlder);
  } finally {
    await close();
  }
});

test("a channel dropped from the cache stops its request", async () => {
  changes = [];
  const { view, open, close } = mountConversation();
  readTimeline.mockClear();
  readTimeline.mockImplementationOnce(() => new Promise(() => {}));
  try {
    for (let index = 0; index <= 20; index++) await open(`kept-${index}`);
    const signals = readTimeline.mock.calls.map((call) => (call as unknown[])[2] as AbortSignal);
    expect(signals.map((signal) => signal.aborted)).toEqual([true, ...Array(20).fill(false)]);
    await open("kept-0");
    expect(view.current.messages).toHaveLength(1);
  } finally {
    await close();
  }
});

function mountComposer() {
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  browser.sessionStorage.clear();
  const drafts = createDrafts("me");
  const field = () => container.querySelector("textarea") as HTMLTextAreaElement;
  const show = (channel: string) =>
    act(async () =>
      root.render(
        <MessageComposer
          key={channel}
          channelId={channel}
          name={channel}
          locale="en"
          drafts={drafts}
          onSent={() => {}}
          disabled={false}
        />,
      ),
    );
  // Happy DOM does not support the input events React listens for, so call the handler.
  const type = (value: string) =>
    act(async () => {
      const [, props] =
        Object.entries(field()).find(([key]) => key.startsWith("__reactProps$")) ?? [];
      (props as { onChange: (event: unknown) => void }).onChange({ target: { value } });
    });
  const submit = () =>
    act(async () => container.querySelector<HTMLElement>("button[type=submit]")?.click());
  const close = async () => {
    await act(async () => root.unmount());
    container.remove();
  };
  return { field, show, type, submit, close };
}

test("each channel keeps its draft, and a failed message is retried with the same request", async () => {
  const { field, show, type, submit, close } = mountComposer();
  sendMessage.mockClear();
  try {
    await show("a");
    await type("unfinished");
    await show("b");
    expect(field().value).toBe("");
    await show("a");
    expect(field().value).toBe("unfinished");

    sendMessage.mockRejectedValueOnce(new APIError("service_unavailable", 503));
    await submit();
    expect(field().value).toBe("unfinished");
    await show("b");
    await show("a");
    await submit();
    expect(field().value).toBe("");
    expect(document.activeElement).toBe(field());
    const [failed, retried] = sendMessage.mock.calls;
    expect(retried).toEqual(failed);
  } finally {
    await close();
  }
});

for (const cleared of ["", "  "]) {
  test(`the same text written again after ${JSON.stringify(cleared)} replaced a failed message is a new message`, async () => {
    const { show, type, submit, close } = mountComposer();
    sendMessage.mockClear();
    sendMessage.mockRejectedValueOnce(new APIError("service_unavailable", 503));
    try {
      await show("a");
      await type("ok");
      await submit();
      await type(cleared);
      await type("ok");
      await submit();
      const [failed, second] = sendMessage.mock.calls.map(([, input]) => input);
      expect(second?.body).toBe("ok");
      expect(second?.requestId).not.toBe(failed?.requestId);
    } finally {
      await close();
    }
  });
}

for (const { edit, kept } of [
  { edit: null, kept: "" },
  { edit: "sent  ", kept: "" },
  { edit: "sent and more", kept: "sent and more" },
]) {
  test(`a message sent before leaving its channel leaves ${JSON.stringify(kept)} after returning${edit === null ? "" : ` and typing ${JSON.stringify(edit)}`}`, async () => {
    const { field, show, type, submit, close } = mountComposer();
    const delivered = Promise.withResolvers<Message>();
    sendMessage.mockClear();
    sendMessage.mockImplementationOnce(() => delivered.promise);
    try {
      await show("a");
      await type("sent");
      await submit();
      await show("b");
      await show("a");
      expect(field().value).toBe("sent");
      if (edit !== null) await type(edit);
      await act(async () => delivered.resolve({} as Message));
      expect(field().value).toBe(kept);
      if (!kept) return;
      await submit();
      expect(field().value).toBe("");
      const [first, second] = sendMessage.mock.calls.map(([, input]) => input);
      expect(second?.body).toBe(kept);
      expect(second?.requestId).not.toBe(first?.requestId);
    } finally {
      await close();
    }
  });
}

test("the microphone returns only after a short interruption and never against a mute", async () => {
  let now = 0;
  const clock = spyOn(performance, "now").mockImplementation(() => now);
  let muted = true;
  const controller = createVoiceController((state) => {
    muted = state.muted;
  });
  const settle = () => new Promise<void>((resolve) => setTimeout(resolve));
  const interrupt = async (ms: number, during = () => {}) => {
    TestRoom.latest.emit("ConnectionStateChanged", "signal");
    TestRoom.latest.emit("ConnectionStateChanged", "reconnecting");
    expect(muted).toBe(true);
    during();
    now += ms;
    TestRoom.latest.emit("ConnectionStateChanged", "connected");
    await settle();
  };
  const unmute = async () => {
    controller.toggleMute();
    await settle();
    expect(muted).toBe(false);
  };
  try {
    await controller.join("voice");
    await interrupt(1);
    expect(muted).toBe(true);
    await unmute();
    await interrupt(10_000);
    expect(muted).toBe(false);
    await interrupt(10_001);
    expect(muted).toBe(true);
    await unmute();
    await interrupt(1, () => {
      controller.setForcedMuted(true);
      controller.setForcedMuted(false);
    });
    expect(muted).toBe(true);
    await unmute();
    await interrupt(1, () => {
      controller.toggleDeafen();
      controller.toggleDeafen();
    });
    expect(muted).toBe(true);
    await controller.leave();
  } finally {
    clock.mockRestore();
    controller.dispose();
  }
});

test("leaving during voice connection does not display a connection error", async () => {
  const container = document.createElement("div");
  const root = createRoot(container);
  let voice!: ReturnType<typeof useVoice>;
  function Harness() {
    const value = useVoice();
    useLayoutEffect(() => {
      voice = value;
    });
    return null;
  }
  try {
    await act(async () => root.render(createElement(Harness)));
    const entered = Promise.withResolvers<void>();
    waitForConnect = () => {
      entered.resolve();
      return new Promise<void>(() => {});
    };
    let joining!: Promise<void>;
    await act(async () => {
      joining = voice.join("voice");
      await entered.promise;
    });
    await act(async () => {
      await voice.leave();
      await joining;
    });
    expect(voice.status).toBe("disconnected");
    expect(voice.error).toBe(false);
    expect(voice.channel).toBeNull();
  } finally {
    waitForConnect = undefined;
    await act(async () => root.unmount());
  }
});

test("a rapid switch closes the old room and leaves its identity to the new grant", async () => {
  voiceRequests = [];
  activeRooms = new Set();
  peakRooms = 0;
  const entered = Promise.withResolvers<void>();
  waitForConnect = () => {
    waitForConnect = undefined;
    entered.resolve();
    return new Promise<void>(() => {});
  };
  const controller = createVoiceController(() => {});
  try {
    const first = controller.join("first");
    await entered.promise;
    const another = controller.join("second");
    await Promise.all([first, another]);
    expect(voiceRequests.map((entry) => entry.split(":").slice(0, 3).join(":"))).toEqual([
      "grant:guest:first",
      "grant:guest:second",
    ]);
    expect(peakRooms).toBe(1);
    expect(activeRooms.size).toBe(1);
    await controller.leave();
    expect(activeRooms.size).toBe(0);
  } finally {
    controller.dispose();
  }
});

test("a switch without a new grant releases the earlier identity", async () => {
  voiceRequests = [];
  activeRooms = new Set();
  const controller = createVoiceController(() => {});
  try {
    await controller.join("first");
    const earlier = voiceRequests[0]?.slice("grant:".length);
    beforeGrant = async () => {
      throw new APIError("test_failure", 503);
    };
    await controller.join("second");
    expect(voiceRequests).toHaveLength(3);
    expect(voiceRequests[2]).toBe(`leave:${earlier}`);
    expect(activeRooms.size).toBe(0);
  } finally {
    beforeGrant = undefined;
    controller.dispose();
  }
});

test("leaving during a switch keeps no room or identity", async () => {
  voiceRequests = [];
  activeRooms = new Set();
  const requested = Promise.withResolvers<void>();
  const answer = Promise.withResolvers<void>();
  const controller = createVoiceController(() => {});
  try {
    await controller.join("first");
    beforeGrant = () => {
      requested.resolve();
      return answer.promise;
    };
    const change = controller.join("second");
    await requested.promise;
    const leave = controller.leave();
    answer.resolve();
    await Promise.all([change, leave]);
    const latest = voiceRequests[1]?.slice("grant:".length);
    expect(voiceRequests.slice(2)).toEqual([`leave:${latest}`]);
    expect(activeRooms.size).toBe(0);
  } finally {
    beforeGrant = undefined;
    controller.dispose();
  }
});

test("a terminal network failure requests one new grant and moderation never auto-joins", async () => {
  voiceRequests = [];
  const reconnected = Promise.withResolvers<void>();
  const controller = createVoiceController((state) => {
    if (
      voiceRequests.filter((entry) => entry.startsWith("grant:")).length === 2 &&
      state.status === "connected"
    )
      reconnected.resolve();
  });
  try {
    await controller.join("voice");
    TestRoom.latest.emit("Disconnected", 9);
    await reconnected.promise;
    expect(voiceRequests.map((entry) => entry.split(":")[0])).toEqual(["grant", "grant"]);
    expect(voiceRequests[1]).toContain(`/resume:${voiceRequests[0]?.slice("grant:".length)}`);
    TestRoom.latest.emit("Disconnected", 4);
    await controller.leave();
    expect(voiceRequests.filter((entry) => entry.startsWith("grant:"))).toHaveLength(2);
    expect(activeRooms.size).toBe(0);
  } finally {
    controller.dispose();
  }
});

test("a recovered call recovers again only after it was stable", async () => {
  voiceRequests = [];
  let now = 0;
  const clock = spyOn(performance, "now").mockImplementation(() => now);
  const connections: (() => void)[] = [];
  let status = "";
  const controller = createVoiceController((state) => {
    if (state.status === "connected" && status !== "connected") connections.shift()?.();
    status = state.status;
  });
  const drop = () => {
    const reconnected = new Promise<void>((resolve) => connections.push(resolve));
    TestRoom.latest.emit("Disconnected", 9);
    return reconnected;
  };
  const grants = () => voiceRequests.filter((entry) => entry.startsWith("grant:"));
  try {
    await controller.join("voice");
    controller.toggleDeafen();
    await drop();
    now += 10_000;
    await drop();
    expect(grants()).toHaveLength(3);
    now += 9_999;
    // Time spent reconnecting does not count.
    TestRoom.latest.emit("ConnectionStateChanged", "reconnecting");
    now += 60_000;
    TestRoom.latest.emit("Disconnected", 9);
    await controller.leave();
    expect(grants()).toHaveLength(3);
  } finally {
    clock.mockRestore();
    controller.dispose();
  }
});

test("a transient grant failure retries the same predecessor without releasing it", async () => {
  voiceRequests = [];
  const reconnected = Promise.withResolvers<void>();
  const controller = createVoiceController((state) => {
    if (voiceRequests.length === 3 && state.status === "connected") reconnected.resolve();
  });
  try {
    await controller.join("voice");
    const predecessor = voiceRequests[0]?.slice("grant:".length);
    failNextResume = true;
    TestRoom.latest.emit("Disconnected", 9);
    await reconnected.promise;
    expect(voiceRequests.map((entry) => entry.split("/resume:")[1])).toEqual([
      undefined,
      predecessor,
      predecessor,
    ]);
    expect(voiceRequests.every((entry) => entry.startsWith("grant:"))).toBe(true);
    await controller.leave();
  } finally {
    failNextResume = false;
    controller.dispose();
  }
});

test("deafen blocks playback starts, including while a room is joining", async () => {
  audioStarts = 0;
  const controller = createVoiceController(() => {});
  try {
    controller.toggleDeafen();
    await controller.join("voice");
    await controller.startAudio();
    expect(audioStarts).toBe(0);
    controller.toggleDeafen();
    expect(audioStarts).toBe(1);
    await controller.leave();
  } finally {
    controller.dispose();
  }
});

test("SDK playback without a status event cannot restore deafened remote audio", async () => {
  const controller = createVoiceController(() => {});
  const attached = new Set<HTMLMediaElement>();
  const peer = { identity: "peer", setVolume: mock((_volume: number) => {}) };
  function track() {
    return {
      kind: "audio",
      attach: mock((element: HTMLMediaElement) => {
        attached.add(element);
        return element;
      }),
      detach: mock((element: HTMLMediaElement) => attached.delete(element)),
    };
  }
  const before = track();
  const during = track();
  const unsubscribed = track();
  try {
    await controller.join("voice");
    const room = TestRoom.latest;
    room.emit("TrackSubscribed", before, null, peer);
    expect(attached.size).toBe(1);
    const [previous] = attached;

    controller.toggleDeafen();
    room.emit("TrackSubscribed", during, null, peer);
    room.emit("TrackSubscribed", unsubscribed, null, peer);
    room.emit("TrackUnsubscribed", unsubscribed);
    // LiveKit only touches attached elements and emits no event if playback is already enabled.
    for (const element of attached) element.muted = false;
    expect(attached.size).toBe(0);
    expect(previous?.muted).toBe(true);
    expect(previous?.isConnected).toBe(false);
    expect(during.attach).not.toHaveBeenCalled();

    controller.toggleDeafen();
    expect(attached.size).toBe(2);
    expect(unsubscribed.attach).not.toHaveBeenCalled();
    await controller.leave();
    expect(attached.size).toBe(0);
  } finally {
    controller.dispose();
  }
});

test("an announced message appears without a request unless an earlier change is missing", async () => {
  const { view, open, close } = mountConversation();
  const second = { ...sample, id: "second", sequence: 2, revision: 2, body: "second" };
  const third = { ...sample, id: "third", sequence: 3, revision: 4, body: "third" };
  const announce = (message: typeof sample, previousRevision: number) =>
    act(async () =>
      TestSocket.last.emit("message.created", { ...message, channelId: "a", previousRevision }),
    );
  changes = [];
  try {
    await open("a");
    await act(async () => TestSocket.last.emit("ready"));
    calls.length = 0;
    await announce(second, 1);
    expect(view.current.messages.map(({ body }) => body)).toEqual([sample.body, "second"]);
    expect(calls).toEqual([]);

    changes = [
      { id: sample.id, revision: 3, message: null },
      { id: third.id, revision: 4, message: third },
    ];
    await announce(third, 3);
    expect(view.current.messages.map(({ body }) => body)).toEqual(["second", "third"]);
    expect(calls).toHaveLength(1);
  } finally {
    changes = [];
    await close();
  }
});

test("leaving a long history keeps a reloadable window of recent messages", async () => {
  const { view, open, close } = mountConversation();
  const messages = Array.from({ length: 501 }, (_, i) => ({
    ...sample,
    id: String(i + 1),
    sequence: i + 1,
    revision: i + 1,
  }));
  readTimeline.mockImplementationOnce(async () => ({ messages, before: 0, revision: 501 }));
  try {
    await open("a");
    expect(view.current.messages).toHaveLength(501);
    await open("b");
    await open("a");
    expect(view.current.messages).toHaveLength(500);
    expect(view.current.hasOlder).toBe(true);
    readTimeline.mockImplementationOnce(async () => ({
      messages: messages.slice(0, 1),
      before: 0,
      revision: 501,
    }));
    await act(async () => view.current.loadOlder());
    expect(view.current.messages).toEqual(messages);
    expect(view.current.hasOlder).toBe(false);
  } finally {
    await close();
  }
});

test("partial reads and deletion of the last unread message reconcile with the server", async () => {
  jest.useFakeTimers();
  let unread = ["b"];
  const refresh = mock(async (): Promise<CurrentUser> => ({
    participant: { id: "guest", nickname: "Guest", role: "participant", micMuted: false },
    channels: [],
    categories: [],
    account: false,
    unread,
  }));
  const { view, open, close } = mountConversation(refresh);
  try {
    await open("a");
    await act(async () => TestSocket.last.emit("ready"));
    await act(async () => TestSocket.last.emit("channel.read", { channelId: "b", sequence: 5 }));
    await act(async () => void jest.advanceTimersByTime(250));
    expect([...view.current.unread]).toEqual(["b"]);
    unread = [];
    for (let i = 0; i < 3; i++)
      await act(async () => TestSocket.last.emit("messages.changed", { channelId: "b" }));
    await act(async () => void jest.advanceTimersByTime(250));
    expect(refresh).toHaveBeenCalledTimes(3);
    expect([...view.current.unread]).toEqual([]);
  } finally {
    await close();
    jest.useRealTimers();
  }
});

test("another channel is marked unread until it opens, except for this person's own messages", async () => {
  const { view, open, close } = mountConversation();
  const announce = (channelId: string, authorId: string) =>
    act(async () => TestSocket.last.emit("message.created", { channelId, authorId, sequence: 4 }));
  try {
    await open("a");
    await act(async () => TestSocket.last.emit("ready"));
    await announce("a", "other");
    await announce("b", "guest");
    await act(async () => TestSocket.last.emit("messages.changed", { channelId: "b" }));
    expect([...view.current.unread]).toEqual([]);
    await announce("b", "other");
    await announce("c", "other");
    expect([...view.current.unread]).toEqual(["b", "c"]);
    await open("b");
    expect([...view.current.unread]).toEqual(["c"]);
    await act(async () => TestSocket.last.emit("channel.read", { channelId: "c", sequence: 4 }));
    expect([...view.current.unread]).toEqual([]);
  } finally {
    await close();
  }
});

test("push-to-talk releases pending capture, applies the selected microphone and respects moderation", async () => {
  publications.length = 0;
  const pending = Promise.withResolvers<ReturnType<typeof mockStream>>();
  const requested = Promise.withResolvers<MediaStreamConstraints>();
  const speaking = Promise.withResolvers<void>();
  const raw = new RawMicrophone();
  capture = (options) => {
    requested.resolve(options);
    return pending.promise;
  };
  const controller = createVoiceController((state) => {
    if (!state.muted) speaking.resolve();
  });
  try {
    await controller.join("voice");
    await controller.setDevice("audioinput", "selection");
    controller.setPushToTalk(true);
    controller.setPushToTalkHeld(true);
    expect((await requested.promise).audio).toMatchObject({ deviceId: { exact: "selection" } });
    controller.setPushToTalkHeld(false);
    pending.resolve(mockStream(raw));
    await new Promise<void>((resolve) => queueMicrotask(resolve));
    expect(raw.readyState).toBe("ended");
    expect(publications).toEqual([]);

    const selected = new RawMicrophone();
    capture = async () => mockStream(selected);
    controller.setPushToTalkHeld(true);
    await speaking.promise;
    expect(publications).toEqual([false]);
    expect(selected.enabled).toBe(true);
    controller.toggleDeafen();
    expect(selected.enabled).toBe(false);
    controller.toggleDeafen();
    controller.setForcedMuted(true);
    controller.setPushToTalkHeld(true);
    expect(selected.enabled).toBe(false);
    await controller.leave();
    expect(selected.readyState).toBe("ended");
  } finally {
    capture = async () => mockStream(new RawMicrophone());
    controller.dispose();
  }
});

test("the saved microphone preference applies only to an explicit voice join", async () => {
  const key = "yapper.microphone-on-join";
  const connected = Promise.withResolvers<void>();
  const preference = createVoiceController(() => {});
  preference.setMicrophoneOnJoin(true);
  preference.dispose();
  const controller = createVoiceController((state) => {
    if (state.status === "connected" && !state.muted) connected.resolve();
  });
  try {
    await controller.join("voice");
    await connected.promise;
    const room = TestRoom.latest;
    const publishCount = publications.length;
    room.emit("ConnectionStateChanged", "reconnecting");
    room.emit("ConnectionStateChanged", "connected");
    await new Promise<void>((resolve) => queueMicrotask(resolve));
    expect(publications).toHaveLength(publishCount);
    await controller.leave();
  } finally {
    controller.dispose();
    browser.localStorage.removeItem(key);
  }
});

test("participant volume survives a changed LiveKit session identity", async () => {
  const controller = createVoiceController(() => {});
  const firstVolume = mock((_volume: number) => {});
  const nextVolume = mock((_volume: number) => {});
  const add = (identity: string, setVolume: (volume: number) => void) => {
    const peer = { identity, name: "voice peer", isSpeaking: true, setVolume };
    TestRoom.latest.remoteParticipants.set(identity, peer);
    return peer;
  };
  try {
    await controller.join("one");
    add("peer:first", firstVolume);
    controller.setVolume("peer:first", 0.25);
    expect(firstVolume).toHaveBeenCalledWith(0.25);
    await controller.join("two");
    const peer = add("peer:second", nextVolume);
    const audio = {
      kind: "audio",
      attach: () => document.createElement("audio"),
      detach: () => [],
    };
    TestRoom.latest.emit("TrackSubscribed", audio, null, peer);
    expect(nextVolume).toHaveBeenCalledWith(0.25);
    await controller.leave();
  } finally {
    controller.dispose();
  }
});

test("voice settings return in the next session, without devices that are gone", async () => {
  const storage = browser.localStorage;
  storage.clear();
  const media = browser.HTMLMediaElement.prototype;
  const original = Object.getOwnPropertyDescriptor(media, "setSinkId");
  Object.defineProperty(media, "setSinkId", { configurable: true, value: async () => {} });
  const localDevices = spyOn(TestRoom, "getLocalDevices");
  const listed = (...ids: string[]) =>
    ids.map((deviceId) => ({ kind: "audioinput", deviceId, label: deviceId })) as never[];
  const first = createVoiceController(() => {});
  let state = initialVoiceState;
  try {
    await first.join("one");
    TestRoom.latest.remoteParticipants.set("peer:first", {
      identity: "peer:first",
      name: "peer",
      isSpeaking: false,
      setVolume: () => {},
    });
    first.setVolume("peer:first", 0.25);
    await first.setDevice("audioinput", "desk");
    await first.setDevice("audiooutput", "headset");
    await first.leave();
    first.dispose();

    localDevices.mockImplementation(async () => listed("desk"));
    const second = createVoiceController((next) => {
      state = next;
    });
    expect(state).toMatchObject({ input: "desk", output: "headset" });
    await second.join("one");
    expect(state).toMatchObject({ input: "desk", output: "default" });
    second.dispose();

    localDevices.mockImplementation(async () => listed("other"));
    const third = createVoiceController((next) => {
      state = next;
    });
    await third.join("one");
    expect(state.input).toBe("default");
    third.dispose();
    expect(storage.getItem("yapper.voice-input")).toBe("desk");
    expect(storage.getItem("yapper.voice-volumes")).toBe('[["peer",0.25]]');

    storage.setItem("yapper.voice-volumes", '{"broken":');
    createVoiceController(() => {}).dispose();
  } finally {
    localDevices.mockRestore();
    storage.clear();
    if (original) Object.defineProperty(media, "setSinkId", original);
    else Reflect.deleteProperty(media, "setSinkId");
  }
});

test("microphone permission denial leaves the room connected and muted", async () => {
  const denied = Promise.withResolvers<void>();
  capture = async () => {
    throw new DOMException("permission denied", "NotAllowedError");
  };
  const controller = createVoiceController((state) => {
    if (state.error === "microphoneDenied" && state.status === "connected" && state.muted)
      denied.resolve();
  });
  try {
    await controller.join("voice");
    controller.toggleMute();
    await denied.promise;
    await controller.leave();
  } finally {
    capture = async () => mockStream(new RawMicrophone());
    controller.dispose();
  }
});

test("audio output selection uses the active room and supports the system default", async () => {
  voiceRequests = [];
  const media = browser.HTMLMediaElement.prototype;
  const original = Object.getOwnPropertyDescriptor(media, "setSinkId");
  Object.defineProperty(media, "setSinkId", { configurable: true, value: async () => {} });
  let supportsOutput = false;
  const controller = createVoiceController((state) => {
    supportsOutput = state.supportsOutput;
  });
  try {
    expect(supportsOutput).toBe(true);
    await controller.join("voice");
    await controller.setDevice("audiooutput", "headset");
    await controller.setDevice("audiooutput", "default");
    expect(voiceRequests.filter((entry) => entry.startsWith("device:"))).toEqual([
      "device:audiooutput:headset",
      "device:audiooutput:",
    ]);
    await controller.leave();
  } finally {
    if (original) Object.defineProperty(media, "setSinkId", original);
    else Reflect.deleteProperty(media, "setSinkId");
    controller.dispose();
  }
});

test("search windows suppress all read paths, preserve live history, and sending returns to live", async () => {
  const app = mountConversation();
  changes = [];
  jest.useFakeTimers();
  try {
    await app.open("a");
    readReport.mockClear();
    readTimeline.mockImplementationOnce(async () => ({
      messages: [{ ...sample, id: "old", sequence: 50, revision: 50 }],
      before: 50,
      after: 60,
      revision: 100,
    }));
    await act(async () => app.view.current.openMessage("a", 50));
    expect(app.view.current.hasNewer).toBe(true);
    await act(async () => {
      document.dispatchEvent(new browser.Event("visibilitychange") as unknown as Event);
      window.dispatchEvent(new browser.Event("focus") as unknown as Event);
      TestSocket.last.emit("ready");
      TestSocket.last.emit("message.created", {
        ...sample,
        id: "new",
        sequence: 101,
        revision: 101,
        previousRevision: 100,
        authorId: "other",
      });
      jest.advanceTimersByTime(2000);
    });
    expect(readReport).not.toHaveBeenCalled();
    expect(app.view.current.messages.map((item) => item.id)).toEqual(["old"]);
    expect(app.view.current.newerArrived).toBe(true);
    const pageReads = readTimeline.mock.calls.length;
    await act(async () => app.view.current.backToNewest());
    expect(app.view.current.messages.map((item) => item.id)).toEqual(["first"]);
    expect(readTimeline.mock.calls.length).toBe(pageReads);
    readTimeline.mockImplementationOnce(async () => ({
      messages: [{ ...sample, id: "old", sequence: 50 }],
      before: 50,
      after: 60,
      revision: 100,
    }));
    await act(async () => app.view.current.openMessage("a", 50));
    await act(async () =>
      app.view.current.sent({ ...sample, id: "sent", sequence: 102, revision: 102 }),
    );
    expect(app.view.current.hasNewer).toBe(false);
    expect(app.view.current.messages.map((item) => item.id)).toEqual(["first", "sent"]);
  } finally {
    await app.close();
    jest.useRealTimers();
  }
});

test("a second result wins across channels and leaving discards an unfinished window", async () => {
  const app = mountConversation();
  changes = [];
  const slow = Promise.withResolvers<{
    messages: Message[];
    before: number;
    after: number;
    revision: number;
  }>();
  try {
    await app.open("a");
    readTimeline.mockImplementationOnce(() => slow.promise);
    await act(async () => app.view.current.openMessage("a", 50));
    readTimeline.mockImplementationOnce(async () => ({
      messages: [{ ...sample, channelId: "b", id: "second", sequence: 80 }],
      before: 80,
      after: 90,
      revision: 100,
    }));
    await act(async () => app.view.current.openMessage("b", 80));
    await app.open("b");
    expect(app.view.current.messages[0]?.id).toBe("second");
    await act(async () =>
      slow.resolve({
        messages: [{ ...sample, id: "late", sequence: 50 }],
        before: 50,
        after: 60,
        revision: 100,
      }),
    );
    expect(app.view.current.messages[0]?.id).toBe("second");
    await app.open("a");
    expect(app.view.current.messages[0]?.id).toBe("first");
    await app.open("b");
    expect(app.view.current.messages[0]?.id).toBe("first");
    expect(app.view.current.target).toBeNull();
  } finally {
    await app.close();
  }
});

test("reaching the end promotes the window, while choosing a loaded target only moves focus", async () => {
  const app = mountConversation();
  changes = [];
  try {
    await app.open("a");
    readTimeline.mockImplementationOnce(async () => ({
      messages: [{ ...sample, id: "old", sequence: 50 }],
      before: 50,
      after: 60,
      revision: 100,
    }));
    await act(async () => app.view.current.openMessage("a", 50));
    const reads = readTimeline.mock.calls.length;
    await act(async () => app.view.current.openMessage("a", 50));
    expect(readTimeline.mock.calls.length).toBe(reads);
    readTimeline.mockImplementationOnce(async () => ({
      messages: [{ ...sample, id: "end", sequence: 70 }],
      before: 70,
      after: 0,
      revision: 100,
    }));
    await act(async () => app.view.current.loadNewer());
    expect(app.view.current.hasNewer).toBe(false);
    await app.open("b");
    const afterLeaving = readTimeline.mock.calls.length;
    await app.open("a");
    expect(readTimeline.mock.calls.length).toBe(afterLeaving);
    expect(app.view.current.messages.map((item) => item.id)).toEqual(["old", "end"]);
  } finally {
    await app.close();
  }
});

test("search targets receive focus and a brief highlight; a removed target exposes its neighbours and notice", async () => {
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  const user: CurrentUser = {
    participant: { id: "viewer", nickname: "Viewer", role: "participant", micMuted: false },
    channels: [],
    categories: [],
    account: false,
    unread: [],
  };
  const drafts = createDrafts("viewer");
  const items = [sample];
  const props = {
    items,
    user,
    locale: "en" as const,
    drafts,
    archived: false,
    locked: false,
    live: false,
    historyReady: true,
    loadingHistory: false,
    hasOlder: false,
    loadingOlder: false,
    hasNewer: true,
    onLoadOlder: () => {},
    onChanged: () => {},
    onModerate: () => {},
    onModerationError: () => {},
    onModerationNotice: () => {},
  };
  jest.useFakeTimers();
  try {
    await act(async () =>
      root.render(<MessageHistory {...props} target={{ sequence: 1, request: 1 }} />),
    );
    const row = container.querySelector("article")!;
    expect(document.activeElement).toBe(row);
    expect(row.getAttribute("data-search-target")).toBe("true");
    await act(async () => {
      jest.advanceTimersByTime(1800);
    });
    expect(row.hasAttribute("data-search-target")).toBe(false);
    await act(async () =>
      root.render(
        <MessageHistory
          {...props}
          items={[sample, { ...sample, id: "after", sequence: 3 }]}
          target={{ sequence: 2, request: 2 }}
        />,
      ),
    );
    const notice = container.querySelector("[data-message-missing]")!;
    expect(notice.previousElementSibling?.getAttribute("data-sequence")).toBe("1");
    expect(notice.nextElementSibling?.getAttribute("data-sequence")).toBe("3");
    expect(container.textContent).toContain("before");
    expect(container.textContent).toContain("This message is no longer available");
    expect(document.activeElement).toBe(container.querySelector("[data-message-missing]"));
  } finally {
    await act(async () => root.unmount());
    container.remove();
    jest.useRealTimers();
  }
});
