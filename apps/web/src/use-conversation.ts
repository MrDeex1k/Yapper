import { useCallback, useLayoutEffect, useRef, useState } from "react";
import type { CurrentUser, Message } from "@yapper/api";
import { api, APIError } from "./api";
import { retryDelay, subscribeEvents, type ConnectionState } from "./events";
import { createTimeline, type HistoryState, type Timeline } from "./timeline";
import { createUnread } from "./unread";

const emptyHistory: HistoryState = {
  messages: [],
  hasOlder: false,
  loadingOlder: false,
  hasNewer: false,
  loadingNewer: false,
};
const keptTimelines = 20;
type RefreshCommunity = (signal: AbortSignal) => Promise<CurrentUser | undefined>;

export function useConversation(
  channelId: string,
  participantId: string,
  refreshCommunity: RefreshCommunity,
) {
  const session = useRef<ReturnType<typeof openSession> | null>(null);
  const [history, setHistory] = useState<HistoryState | null>(null);
  const [status, setStatus] = useState<ConnectionState>("connecting");
  const [error, setError] = useState<unknown>(null);
  const [communityError, setCommunityError] = useState<unknown>(null);
  const [timelineError, setTimelineError] = useState<unknown>(null);
  const [memberRevision, setMemberRevision] = useState(0);
  const [target, setTarget] = useState<{ sequence: number; request: number } | null>(null);
  const [newerArrived, setNewerArrived] = useState(false);
  const [unread, setUnread] = useState<ReadonlySet<string>>(new Set());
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
    const next = openSession(participantId, refreshCommunity, {
      setHistory,
      setStatus,
      setError,
      setCommunityError,
      setTimelineError,
      setUnread,
      setTarget,
      setNewerArrived,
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
  const sent = useCallback((message: Message) => session.current?.sent(message), []);
  const loadOlder = useCallback(() => session.current?.loadOlder(), []);
  const loadNewer = useCallback(() => session.current?.loadNewer(), []);
  const openMessage = useCallback(
    (channel: string, sequence: number) => session.current?.openMessage(channel, sequence),
    [],
  );
  const backToNewest = useCallback(() => session.current?.backToNewest(), []);
  const historyReady = history !== null || channelId === "";
  return {
    ...(history ?? emptyHistory),
    historyReady,
    loadingHistory: !historyReady && timelineError === null && !paused,
    status,
    error: error ?? communityError ?? timelineError,
    memberRevision,
    /** Channels with messages from other people that this person has not read on any device. */
    unread,
    reconnect: () => setStatus("connecting"),
    refresh,
    sent,
    loadOlder,
    loadNewer,
    openMessage,
    backToNewest,
    target,
    newerArrived,
  };
}

type ConversationObserver = {
  setHistory: (page: HistoryState | null) => void;
  setStatus: (status: ConnectionState) => void;
  setError: (error: unknown) => void;
  setCommunityError: (error: unknown) => void;
  setTimelineError: (error: unknown) => void;
  setTarget: (target: { sequence: number; request: number } | null) => void;
  setNewerArrived: (arrived: boolean) => void;
  setUnread: (channelIds: ReadonlySet<string>) => void;
  membersChanged: () => void;
};

function openSession(
  participantId: string,
  refreshCommunity: RefreshCommunity,
  observer: ConversationObserver,
) {
  const controller = new AbortController();
  const { signal } = controller;
  // Ordered from the least to the most recently opened channel.
  const timelines = new Map<string, Timeline>();
  let current: { channelId: string; timeline: Timeline } | undefined;
  let window: Timeline | undefined;
  let targetRequest = 0;
  let connected = false;
  let communityUpdate = 0;
  let communityFailures = 0;
  let communityRetry: ReturnType<typeof setTimeout> | undefined;
  const unread = createUnread(participantId, {
    onChange: observer.setUnread,
    report: api.markRead,
    visible: () => document.visibilityState === "visible",
  });
  document.addEventListener("visibilitychange", unread.flush, { signal });

  // The event that asked for this does not repeat, so a failed read is tried again.
  async function updateCommunity() {
    const update = ++communityUpdate;
    const superseded = () => signal.aborted || update !== communityUpdate;
    clearTimeout(communityRetry);
    try {
      unread.refreshing();
      const community = await refreshCommunity(signal);
      if (superseded()) return;
      if (community) unread.refreshed(community.unread);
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

  let verification: ReturnType<typeof setTimeout> | undefined;
  function verifyUnread() {
    verification ??= setTimeout(() => {
      verification = undefined;
      void updateCommunity();
    }, 250);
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
          unread.flush();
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
          else if (unread.marked(event.payload.channelId)) verifyUnread();
          break;
        case "message.created": {
          const { previousRevision, ...message } = event.payload;
          if (message.channelId === current?.channelId) {
            if (window) {
              timelines.get(message.channelId)?.receive(message, previousRevision);
              unread.announce(message);
              if (message.authorId !== participantId) observer.setNewerArrived(true);
            }
            current.timeline.receive(message, previousRevision);
          } else unread.announce(message);
          break;
        }
        case "channel.read":
          if (!unread.readElsewhere(event.payload.channelId, event.payload.sequence))
            verifyUnread();
      }
    },
  });
  function cache(channelId: string, timeline: Timeline) {
    timelines.delete(channelId);
    timelines.set(channelId, timeline);
    const [oldest] = timelines;
    if (timelines.size > keptTimelines && oldest) {
      timelines.delete(oldest[0]);
      oldest[1].dispose();
    }
  }
  function discardWindow() {
    window?.dispose();
    window = undefined;
    observer.setTarget(null);
    observer.setNewerArrived(false);
  }
  function show(channelId: string) {
    if (current?.channelId === channelId) {
      current.timeline.show();
      return;
    }
    current?.timeline.hide();
    discardWindow();
    current = undefined;
    unread.show(channelId);
    events.retryAccess();
    if (!channelId) return;
    const timeline =
      timelines.get(channelId) ??
      createTimeline(channelId, {
        onHistory(page) {
          observer.setHistory(page);
          unread.seen(channelId, page.messages);
        },
        onError: observer.setTimelineError,
      });
    cache(channelId, timeline);
    current = { channelId, timeline };
    timeline.show();
  }
  function backToNewest() {
    if (!window || !current) {
      observer.setTarget(null);
      return;
    }
    const channelId = current.channelId;
    discardWindow();
    current = undefined;
    // Without a cached live history the window would stay on screen and keep its scroll position.
    observer.setHistory(null);
    show(channelId);
  }
  return {
    show,
    backToNewest,
    openMessage(channelId: string, sequence: number) {
      if (current?.channelId === channelId && current.timeline.contains(sequence)) {
        observer.setTarget({ sequence, request: ++targetRequest });
        return;
      }
      const live = timelines.get(channelId);
      current?.timeline.hide();
      discardWindow();
      observer.setTimelineError(null);
      observer.setTarget({ sequence, request: ++targetRequest });
      if (live?.contains(sequence)) {
        current = undefined;
        show(channelId);
        observer.setTarget({ sequence, request: targetRequest });
        return;
      }
      unread.suspend();
      let sawNewer = false;
      const opened = createTimeline(
        channelId,
        {
          onHistory(page) {
            if (current?.timeline !== opened) return;
            observer.setHistory(page);
            if (page.hasNewer) {
              sawNewer = true;
            } else {
              if (window === opened) {
                timelines.get(channelId)?.dispose();
                cache(channelId, opened);
                window = undefined;
                observer.setNewerArrived(false);
                if (sawNewer) observer.setTarget(null);
              }
              unread.show(channelId);
              unread.seen(channelId, page.messages);
            }
          },
          onError: observer.setTimelineError,
        },
        sequence,
      );
      window = opened;
      current = { channelId, timeline: opened };
      observer.setHistory(null);
      opened.show();
    },
    refresh(channelId: string) {
      if (current?.channelId === channelId) current.timeline.sync();
    },
    sent(message: Message) {
      if (message.channelId === current?.channelId) backToNewest();
      timelines.get(message.channelId)?.add(message);
      // The event connection announces the message too and reads the changes before it.
      if (!connected && current?.channelId === message.channelId) current.timeline.sync();
    },
    loadOlder: () => current?.timeline.loadOlder(),
    loadNewer: () => current?.timeline.loadNewer(),
    close() {
      controller.abort();
      window?.dispose();
      clearTimeout(verification);
      clearTimeout(communityRetry);
      unread.close();
      for (const timeline of timelines.values()) timeline.dispose();
      events.close();
    },
  };
}
