import type { Message } from "@yapper/api";

const REPORT_DELAY = 1000;

type UnreadObserver = {
  onChange: (channelIds: ReadonlySet<string>) => void;
  /** Tells the server how far the participant read, so other devices drop their marks. */
  report: (channelId: string, sequence: number) => Promise<unknown>;
  /** Messages behind another tab or window have not been seen. */
  visible: () => boolean;
};

/** Channels with messages from other people that this participant has not read on any device. */
export function createUnread(participantId: string, observer: UnreadObserver) {
  // The newest announced sequence of each marked channel, or 0 when only the server knows it.
  const marks = new Map<string, number>();
  const reported = new Map<string, number>();
  const pending = new Map<string, number>();
  // Channels that changed after the last community read started. Its answer may be older.
  const changed = new Set<string>();
  // The last community read has not been applied. Its answer may still mark a channel.
  let reading = false;
  let open = "";
  let timer: ReturnType<typeof setTimeout> | undefined;
  let closed = false;
  let suspended = false;

  function mark(channelId: string, sequence: number) {
    changed.add(channelId);
    const known = marks.get(channelId);
    if (known !== undefined && known >= sequence) return;
    marks.set(channelId, sequence);
    if (known === undefined) publish();
  }
  function clear(channelId: string) {
    changed.add(channelId);
    if (marks.delete(channelId)) publish();
  }
  function publish() {
    observer.onChange(new Set(marks.keys()));
  }
  function flush() {
    clearTimeout(timer);
    timer = undefined;
    if (closed || suspended || !observer.visible()) return;
    for (const [channelId, sequence] of pending) {
      pending.delete(channelId);
      reported.set(channelId, sequence);
      observer.report(channelId, sequence).catch(() => {
        // The next message, reconnection or return to this window reports it again.
        if (reported.get(channelId) !== sequence) return;
        reported.delete(channelId);
        if (!pending.has(channelId)) pending.set(channelId, sequence);
      });
    }
  }
  return {
    announce({ channelId, authorId, sequence }: Message) {
      if (channelId !== open && authorId !== participantId) mark(channelId, sequence);
    },
    /** Reports nothing until a channel shows its newest messages again. */
    suspend() {
      // These messages were seen before the older ones replaced them on screen.
      flush();
      suspended = true;
      open = "";
    },
    show(channelId: string) {
      suspended = false;
      if (pending.size) timer ??= setTimeout(flush, REPORT_DELAY);
      open = channelId;
      clear(channelId);
    },
    /** Takes the messages on screen in ascending order. */
    seen(channelId: string, messages: readonly Message[]) {
      const sequence = messages.findLast((item) => item.authorId !== participantId)?.sequence ?? 0;
      const known = Math.max(reported.get(channelId) ?? 0, pending.get(channelId) ?? 0);
      if (sequence <= known) return;
      pending.set(channelId, sequence);
      timer ??= setTimeout(flush, REPORT_DELAY);
    },
    marked: (channelId: string) => marks.has(channelId),
    /** Another device read the channel. False when only a new community read can confirm it. */
    readElsewhere(channelId: string, sequence: number) {
      const known = marks.get(channelId);
      if (known === 0 || (known === undefined && reading && channelId !== open)) return false;
      if (known === undefined || known <= sequence) clear(channelId);
      return true;
    },
    refreshing() {
      reading = true;
      changed.clear();
    },
    refreshed(channelIds: readonly string[]) {
      reading = false;
      const listed = new Set(channelIds);
      for (const channelId of marks.keys())
        if (!listed.has(channelId) && !changed.has(channelId)) marks.delete(channelId);
      for (const channelId of listed)
        if (channelId !== open && !changed.has(channelId)) marks.set(channelId, 0);
      publish();
    },
    flush,
    close() {
      closed = true;
      clearTimeout(timer);
    },
  };
}
