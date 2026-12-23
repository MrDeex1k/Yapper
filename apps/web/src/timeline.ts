import type { Message } from "@yapper/api";
import { api, APIError } from "./api";
import { retryDelay } from "./events";

export type HistoryState = { messages: Message[]; hasOlder: boolean; loadingOlder: boolean };
type TimelineObserver = {
  onHistory: (page: HistoryState) => void;
  onError: (error: unknown) => void;
};
export type Timeline = ReturnType<typeof createTimeline>;

/**
 * Holds one channel's messages. It reports to its observer only while the channel is open and
 * keeps what it loaded, so returning to a channel shows it at once and reads only the changes.
 */
// Page reads and change reads share a queue. A late page response cannot restore
// a message whose deletion was already applied by the same timeline.
export function createTimeline(channelId: string, observer: TimelineObserver) {
  const controller = new AbortController();
  const { signal } = controller;
  const messages = new Map<string, Message>();
  const cachedMessages = 500;
  let ordered: Message[] | undefined;
  let revision: number | null = null;
  let olderPageBeforeSequence = 0;
  let loadingOlder = false;
  let open = false;
  let dirty = false;
  let queued = false;
  let failures = 0;
  let retry: ReturnType<typeof setTimeout> | undefined;
  let operations = Promise.resolve();

  function snapshot() {
    ordered ??= [...messages.values()].sort((a, b) => a.sequence - b.sequence);
    return ordered;
  }
  function insert(message: Message) {
    const known = messages.get(message.id);
    if (known && known.revision >= message.revision) return;
    messages.set(message.id, message);
    // Keep published arrays immutable. Rebuild only for edits or out-of-order delivery.
    ordered =
      ordered && !known && (ordered.at(-1)?.sequence ?? 0) < message.sequence
        ? [...ordered, message]
        : undefined;
  }
  function trimCache() {
    if (open || loadingOlder || messages.size <= cachedMessages) return;
    ordered = snapshot().slice(-cachedMessages);
    const first = ordered[0];
    if (!first) return;
    olderPageBeforeSequence = first.sequence;
    messages.clear();
    for (const message of ordered) messages.set(message.id, message);
  }
  function publish() {
    trimCache();
    if (signal.aborted || !open || revision === null) return;
    observer.onHistory({
      messages: snapshot(),
      hasOlder: olderPageBeforeSequence !== 0,
      loadingOlder,
    });
  }
  function reportError(error: unknown) {
    if (!signal.aborted && open) observer.onError(error);
  }
  function enqueue(action: () => Promise<void>) {
    operations = operations
      .then(async () => {
        if (!signal.aborted) await action();
      })
      .catch(reportError);
  }
  async function readPage(beforeSequence: number) {
    const page = await api.timeline(channelId, beforeSequence, signal);
    ordered = undefined;
    for (const message of page.messages) messages.set(message.id, message);
    olderPageBeforeSequence = page.before;
    if (beforeSequence === 0) revision = page.revision;
  }
  async function readChanges(afterRevision: number) {
    while (!signal.aborted) {
      const { changes } = await api.messageChanges(channelId, afterRevision, signal);
      if (changes.length) ordered = undefined;
      for (const change of changes) {
        if (!change.message) messages.delete(change.id);
        else if (change.message.sequence >= olderPageBeforeSequence)
          messages.set(change.id, change.message);
        afterRevision = change.revision;
      }
      revision = afterRevision;
      if (changes.length > 0) publish();
      if (changes.length < 100) return;
    }
  }
  function sync() {
    if (!open || signal.aborted) return;
    dirty = true;
    clearTimeout(retry);
    if (queued) return;
    queued = true;
    enqueue(async () => {
      try {
        while (dirty && !signal.aborted) {
          dirty = false;
          if (revision === null) {
            await readPage(0);
            publish();
          }
          if (revision !== null) await readChanges(revision);
          failures = 0;
          reportError(null);
        }
      } catch (e) {
        if (open && !signal.aborted && !(e instanceof APIError && e.status === 403))
          retry = setTimeout(sync, retryDelay(failures++, 2000));
        throw e;
      } finally {
        queued = false;
      }
    });
  }
  return {
    sync,
    show() {
      open = true;
      publish();
      sync();
    },
    hide() {
      open = false;
      trimCache();
      clearTimeout(retry);
    },
    /** Stops its requests and retries for good. */
    dispose() {
      controller.abort();
      clearTimeout(retry);
    },
    /** Adds an announced message, and reads the changes only if some of them are missing here. */
    receive(message: Message, previousRevision: number) {
      if (queued || revision === null || revision !== previousRevision) {
        sync();
        return;
      }
      insert(message);
      revision = message.revision;
      publish();
    },
    /** Shows a sent message without waiting for the event that announces it. */
    add(message: Message) {
      // Changes up to the known revision are applied already, possibly with its deletion.
      if (revision === null || message.revision <= revision) return;
      insert(message);
      publish();
    },
    loadOlder() {
      if (signal.aborted || loadingOlder || olderPageBeforeSequence === 0) return;
      loadingOlder = true;
      publish();
      enqueue(async () => {
        try {
          await readPage(olderPageBeforeSequence);
        } finally {
          loadingOlder = false;
          publish();
        }
      });
    },
  };
}
