import { useLayoutEffect, useRef, useState } from "react";
import type { Message } from "@yapper/api";
import { subscribeEvents, type ConnectionState } from "./events";
import { createTimeline, type HistoryState, type Timeline } from "./timeline";

const emptyHistory: HistoryState = { messages: [], hasOlder: false, loadingOlder: false };
const keptTimelines = 20;

export function useConversation(
  channelId: string,
  refreshCommunity: (signal: AbortSignal) => Promise<void>,
) {
  const session = useRef<ReturnType<typeof openSession> | null>(null);
  const [history, setHistory] = useState<HistoryState | null>(null);
  const [status, setStatus] = useState<ConnectionState>("connecting");
  const [error, setError] = useState<unknown>(null);
  const [timelineError, setTimelineError] = useState<unknown>(null);
  const [memberRevision, setMemberRevision] = useState(0);
  const paused = status === "kicked";
  const [previousChannelId, setPreviousChannelId] = useState(channelId);
  if (previousChannelId !== channelId) {
    setPreviousChannelId(channelId);
    setHistory(null);
    setTimelineError(null);
  }
  // Layout effects show a channel from the cache before the browser paints an empty one.
  useLayoutEffect(() => {
    if (paused) return;
    const next = openSession(refreshCommunity, {
      setHistory,
      setStatus,
      setError,
      setTimelineError,
      membersChanged: () => setMemberRevision((revision) => revision + 1),
    });
    session.current = next;
    return () => {
      session.current = null;
      next.close();
    };
  }, [paused, refreshCommunity]);
  useLayoutEffect(() => {
    if (!paused) session.current?.show(channelId);
  }, [channelId, paused, refreshCommunity]);

  const historyReady = history !== null || channelId === "";
  return {
    ...(history ?? emptyHistory),
    historyReady,
    loadingHistory: !historyReady && timelineError === null && !paused,
    status,
    error: error ?? timelineError,
    memberRevision,
    reconnect: () => setStatus("connecting"),
    refresh: (changedChannelId: string) => session.current?.refresh(changedChannelId),
    sent: (message: Message) => session.current?.sent(message),
    loadOlder: () => session.current?.loadOlder(),
  };
}

type ConversationObserver = {
  setHistory: (page: HistoryState) => void;
  setStatus: (status: ConnectionState) => void;
  setError: (error: unknown) => void;
  setTimelineError: (error: unknown) => void;
  membersChanged: () => void;
};

function openSession(
  refreshCommunity: (signal: AbortSignal) => Promise<void>,
  observer: ConversationObserver,
) {
  const controller = new AbortController();
  const { signal } = controller;
  // Ordered from the least to the most recently opened channel.
  const timelines = new Map<string, Timeline>();
  let current: { channelId: string; timeline: Timeline } | undefined;
  let connected = false;

  const events = subscribeEvents({
    onStatus(status) {
      connected = status === "connected";
      observer.setStatus(status);
    },
    onError: observer.setError,
    onEvent(type, channelId) {
      if (type === "ready" || type === "members.changed") observer.membersChanged();
      if (type === "ready" || type === "members.changed" || type === "catalog.changed") {
        void refreshCommunity(signal).catch((e) => {
          if (!signal.aborted) observer.setError(e);
        });
      }
      if (
        type === "ready" ||
        ((type === "message.created" || type === "messages.changed") &&
          channelId === current?.channelId)
      )
        current?.timeline.sync();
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
        createTimeline(channelId, signal, {
          onHistory: observer.setHistory,
          onError: observer.setTimelineError,
        });
      timelines.delete(channelId);
      timelines.set(channelId, timeline);
      const [oldest] = timelines.keys();
      if (timelines.size > keptTimelines && oldest !== undefined) timelines.delete(oldest);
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
      events.close();
    },
  };
}
