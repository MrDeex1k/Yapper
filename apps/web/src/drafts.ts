import type { SendInput } from "@yapper/api";
import { api, APIError } from "./api";
import { limiter, maxFileBytes, maxFiles } from "./attachments";

/** A file being added to a message. Only a ready one has an `id` that a message can carry. */
export type DraftFile = {
  key: string;
  name: string;
  size: number;
  id?: string;
  expired?: boolean;
  sentBytes: number;
  error?: unknown;
};
/** A message being written, with the request that may already have delivered it. */
export type Draft = { body: string; files: DraftFile[]; pending: SendInput | null };
/** A new text for a sent message, written against one of its revisions. */
export type Edit = { body: string; bodyRevision: number };
export const emptyDraft: Draft = { body: "", files: [], pending: null };
export type Drafts = ReturnType<typeof createDrafts>;

/** A retry cannot help a file that the server refuses for what it is. */
export function canRetryUpload(error: unknown) {
  return !(
    error instanceof APIError && ["attachment_too_large", "invalid_image"].includes(error.code)
  );
}

/** Drafts by channel. A composer that was left can still finish its message in the reopened one. */
export function createDrafts(participantId: string) {
  // This tab keeps the unsent message through a reload, for the person who wrote it only.
  const key = `yapper.drafts.${participantId}`;
  const { drafts, edits } = restore(key);
  const listeners = new Set<() => void>();
  // The server allows three uploads at once. One stays free for another tab or device.
  const limitUploads = limiter(2);
  const uploads = new Map<string, { file: File; controller: AbortController }>();
  let saved = true;

  function save() {
    // The content of a file that is not on the server yet does not survive a reload.
    const kept = [...drafts]
      .map(
        ([id, draft]) =>
          [id, { ...draft, files: draft.files.filter((f) => f.id || f.expired) }] as const,
      )
      .filter(([, draft]) => draft.body || draft.files.length > 0);
    try {
      if (kept.length + edits.size === 0) window.sessionStorage.removeItem(key);
      else window.sessionStorage.setItem(key, JSON.stringify([kept, [...edits]]));
      saved = true;
    } catch {
      saved = false;
    }
  }
  function notify() {
    for (const listener of listeners) listener();
  }
  const get = (channelId: string) => drafts.get(channelId) ?? emptyDraft;
  function set(channelId: string, draft: Draft) {
    if (draft.body || draft.files.length > 0) drafts.set(channelId, draft);
    else drafts.delete(channelId);
    save();
    notify();
  }
  /** Leaves out a file that was removed meanwhile. */
  function updateFile(channelId: string, fileKey: string, change: Partial<DraftFile>) {
    const draft = drafts.get(channelId);
    if (!draft?.files.some((file) => file.key === fileKey)) return false;
    const files = draft.files.map((file) => (file.key === fileKey ? { ...file, ...change } : file));
    drafts.set(channelId, { ...draft, files });
    if (change.id) save();
    notify();
    return true;
  }
  async function upload(channelId: string, fileKey: string, file: File) {
    const controller = new AbortController();
    const { signal } = controller;
    uploads.set(fileKey, { file, controller });
    let id = "";
    try {
      if (file.size > maxFileBytes) throw new APIError("attachment_too_large", 413);
      await limitUploads(signal, async () => {
        ({ id } = await api.reserveAttachment(file.name, file.size, signal));
        let shown = 0;
        await api.uploadContent(
          id,
          file,
          (sentBytes) => {
            // A fast connection reports more often than anyone can see.
            if (sentBytes < file.size && sentBytes - shown < file.size / 100) return;
            shown = sentBytes;
            updateFile(channelId, fileKey, { sentBytes });
          },
          signal,
        );
      });
      uploads.delete(fileKey);
      if (updateFile(channelId, fileKey, { id, sentBytes: file.size })) return;
    } catch (error) {
      if (!signal.aborted) updateFile(channelId, fileKey, { error, sentBytes: 0 });
    }
    if (id) discard(id);
  }
  /** The server removes the file after a day even if this fails. */
  function discard(id: string) {
    void api.discardAttachment(id).catch(() => undefined);
  }
  return {
    /** True when a reload would lose something, because this browser does not store it. */
    hasUnsaved: () =>
      (!saved && drafts.size + edits.size > 0) ||
      [...drafts.values()].some((draft) => draft.files.some((file) => !file.id && !file.expired)),
    get,
    set,
    /** Adds the files that fit into the message. Returns false if it left some out. */
    addFiles(channelId: string, chosen: Iterable<File>) {
      const all = [...chosen];
      const draft = get(channelId);
      const added = all
        .slice(0, Math.max(0, maxFiles - draft.files.length))
        .map((file) => ({ key: crypto.randomUUID(), file }));
      if (added.length > 0) {
        const files = added.map(({ key: fileKey, file }) => ({
          key: fileKey,
          name: file.name,
          size: file.size,
          sentBytes: 0,
        }));
        set(channelId, { ...draft, files: [...draft.files, ...files] });
        for (const { key: fileKey, file } of added) void upload(channelId, fileKey, file);
      }
      return added.length === all.length;
    },
    async markExpired(channelId: string, ids: string[]) {
      // Only a definitive 410 invalidates a file. Keep its siblings and the text.
      const gone = new Set(
        (
          await Promise.all(
            ids.map(async (id) =>
              (await api.attachmentGone(id).catch(() => false)) ? id : undefined,
            ),
          )
        ).filter(Boolean),
      );
      const draft = get(channelId);
      if (!draft.files.some((file) => file.id && gone.has(file.id))) return false;
      const files = draft.files.map((file) =>
        file.id && gone.has(file.id) ? { ...file, id: undefined, expired: true } : file,
      );
      set(channelId, { ...draft, files, pending: null });
      return true;
    },
    replaceFile(channelId: string, key: string, file: File) {
      const draft = get(channelId);
      if (!draft.files.some((item) => item.key === key && item.expired)) return;
      const files = draft.files.map((item) =>
        item.key === key ? { key, name: file.name, size: file.size, sentBytes: 0 } : item,
      );
      set(channelId, { ...draft, files });
      void upload(channelId, key, file);
    },
    retryFile(channelId: string, fileKey: string) {
      const known = uploads.get(fileKey);
      if (known && updateFile(channelId, fileKey, { error: undefined }))
        void upload(channelId, fileKey, known.file);
    },
    removeFile(channelId: string, fileKey: string) {
      const draft = get(channelId);
      const removed = draft.files.find((file) => file.key === fileKey);
      if (!removed) return;
      set(channelId, { ...draft, files: draft.files.filter((file) => file !== removed) });
      uploads.get(fileKey)?.controller.abort();
      uploads.delete(fileKey);
      if (removed.id) discard(removed.id);
    },
    edit: (messageId: string) => edits.get(messageId),
    setEdit(messageId: string, edit: Edit | null) {
      if (edit) edits.set(messageId, edit);
      else if (!edits.delete(messageId)) return;
      save();
    },
    /** Signing out leaves nothing behind for the next person at this device. */
    clear() {
      for (const { controller } of uploads.values()) controller.abort();
      uploads.clear();
      drafts.clear();
      edits.clear();
      save();
      notify();
    },
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => void listeners.delete(listener);
    },
  };
}
function restore(key: string) {
  try {
    const stored = JSON.parse(window.sessionStorage.getItem(key) ?? "[[],[]]") as [
      [string, Partial<Draft>][],
      [string, Edit][],
    ];
    return {
      // A tab can hold drafts from before messages had files.
      drafts: new Map(stored[0].map(([id, draft]) => [id, { ...emptyDraft, ...draft }])),
      edits: new Map(stored[1]),
    };
  } catch {
    return { drafts: new Map<string, Draft>(), edits: new Map<string, Edit>() };
  }
}
