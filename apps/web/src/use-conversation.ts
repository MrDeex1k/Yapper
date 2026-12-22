import { useCallback, useLayoutEffect, useRef, useState } from "react";
import type { Message } from "@yapper/api";
import { APIError } from "./api";
import { retryDelay, subscribeEvents, type ConnectionState } from "./events";
import { createTimeline, type HistoryState, type Timeline } from "./timeline";

const emptyHistory: HistoryState = { messages: [], hasOlder: false, loadingOlder: false };
const keptTimelines = 20;

export function useConversation(
  channelId: string,
  participantId: string,
  refreshCommunity: (signal: AbortSignal) => Promise<void>,
) {
  const session = useRef<ReturnType<typeof openSession> | null>(null);
  const [history, setHistory] = useState<HistoryState | null>(null);
  const [status, setStatus] = useState<ConnectionState>("connecting");
  const [error, setError] = useState<unknown>(null);
  const [communityError, setCommunityError] = useState<unknown>(null);
  const [timelineError, setTimelineError] = useState<unknown>(null);
  const [memberRevision, setMemberRevision] = useState(0);
  const [unread, setUnread] = useState<ReadonlySet<string>>(new Set());
  const paused = status === "kicked";
  const [previousChannelId, setPreviousChannelId] = useState(channelId);
  if (previousChannelId !== channelId) {
    setPreviousChannelId(channelId);
    setHistory(null);
    setTimelineError(null);
    setUnread((marks) => new Set([...marks].filter((id) => id !== channelId)));
  }
  // Layout effects show a channel from the cache before the browser paints an empty one.
  useLayoutEffect(() => {
    if (paused) return;
    const next = openSession(participantId, refreshCommunity, {
      setHistory,
      setStatus,
      setError,
      setCommunityError,
      setTimelineError,
      setUnread: (id) => setUnread((marks) => (marks.has(id) ? marks : new Set(marks).add(id))),
      membersChanged: () => setMemberRevision((revision) => revision + 1),
    });
    session.current = next;
    return () => {
      session.current = null;
      next.close();
    };
  }, [paused, participantId, refreshCommunity]);
  useLayoutEffect(() => {
    if (!paused) session.current?.show(channelId);
  }, [channelId, paused, participantId, refreshCommunity]);

  const refresh = useCallback(
    (changedChannelId: string) => session.current?.refresh(changedChannelId),
    [],
  );
  const loadOlder = useCallback(() => session.current?.loadOlder(), []);
  const historyReady = history !== null || channelId === "";
  return {
    ...(history ?? emptyHistory),
    historyReady,
    loadingHistory: !historyReady && timelineError === null && !paused,
    status,
    error: error ?? communityError ?? timelineError,
    memberRevision,
    /** Channels with messages from other people since they were last open in this session. */
    unread,
    reconnect: () => setStatus("connecting"),
    refresh,
    sent: (message: Message) => session.current?.sent(message),
    loadOlder,
  };
}

type ConversationObserver = {
  setHistory: (page: HistoryState) => void;
  setStatus: (status: ConnectionState) => void;
  setError: (error: unknown) => void;
  setCommunityError: (error: unknown) => void;
  setTimelineError: (error: unknown) => void;
  setUnread: (channelId: string) => void;
  membersChanged: () => void;
};

function openSession(
  participantId: string,
  refreshCommunity: (signal: AbortSignal) => Promise<void>,
  observer: ConversationObserver,
) {
  const controller = new AbortController();
  const { signal } = controller;
  // Ordered from the least to the most recently opened channel.
  const timelines = new Map<string, Timeline>();
  let current: { channelId: string; timeline: Timeline } | undefined;
  let connected = false;
  let communityUpdate = 0;
  let communityFailures = 0;
  let communityRetry: ReturnType<typeof setTimeout> | undefined;

  // The event that asked for this does not repeat, so a failed read is tried again.
  async function updateCommunity() {
    const update = ++communityUpdate;
    const superseded = () => signal.aborted || update !== communityUpdate;
    clearTimeout(communityRetry);
    try {
      await refreshCommunity(signal);
      if (superseded()) return;
      communityFailures = 0;
      observer.setCommunityError(null);
    } catch (e) {
      if (superseded()) return;
      observer.setCommunityError(e);
      if (e instanceof APIError && (e.status === 401 || e.status === 403)) return;
      communityRetry = setTimeout(
        () => void updateCommunity(),
        retryDelay(communityFailures++, 2000),
      );
    }
  }

  const events = subscribeEvents({
    onStatus(status) {
      connected = status === "connected";
      observer.setStatus(status);
    },
    onError: observer.setError,
    onEvent(event) {
      switch (event.type) {
        case "ready":
          observer.membersChanged();
          void updateCommunity();
          current?.timeline.sync();
          break;
        case "members.changed":
          observer.membersChanged();
          void updateCommunity();
          break;
        case "catalog.changed":
          void updateCommunity();
          break;
        case "messages.changed":
          if (event.payload.channelId === current?.channelId) current.timeline.sync();
          break;
        case "message.created": {
          const { previousRevision, ...message } = event.payload;
          if (message.channelId === current?.channelId)
            current.timeline.receive(message, previousRevision);
          else if (message.authorId !== participantId) observer.setUnread(message.channelId);
        }
      }
    },
  });
  return {
    show(channelId: string) {
      if (current?.channelId === channelId) return;
      current?.timeline.hide();
      current = undefined;
      events.retryAccess();
      if (!channelId) return;
      const timeline =
        timelines.get(channelId) ??
        createTimeline(channelId, {
          onHistory: observer.setHistory,
          onError: observer.setTimelineError,
        });
      timelines.delete(channelId);
      timelines.set(channelId, timeline);
      const [oldest] = timelines;
      if (timelines.size > keptTimelines && oldest) {
        timelines.delete(oldest[0]);
        oldest[1].dispose();
      }
      current = { channelId, timeline };
      timeline.show();
    },
    refresh(channelId: string) {
      if (current?.channelId === channelId) current.timeline.sync();
    },
    sent(message: Message) {
      timelines.get(message.channelId)?.add(message);
      // The event connection announces the message too and reads the changes before it.
      if (!connected && current?.channelId === message.channelId) current.timeline.sync();
    },
    loadOlder: () => current?.timeline.loadOlder(),
    close() {
      controller.abort();
      clearTimeout(communityRetry);
      for (const timeline of timelines.values()) timeline.dispose();
      events.close();
    },
  };
}
