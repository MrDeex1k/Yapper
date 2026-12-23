import { useRef, useState, useSyncExternalStore, type FormEvent } from "react";
import { Send } from "lucide-react";
import { Button } from "@yapper/ui";
import { messages, type Locale } from "@yapper/i18n";
import type { Message, SendInput } from "@yapper/api";
import { api } from "./api";
import { errorText } from "./errors";

/** A message being written, with the request that may already have delivered it. */
type Draft = { body: string; pending: SendInput | null };
/** A new text for a sent message, written against one of its revisions. */
export type Edit = { body: string; revision: number };
const emptyDraft: Draft = { body: "", pending: null };
export type Drafts = ReturnType<typeof createDrafts>;

/** Drafts by channel. A composer that was left can still finish its message in the reopened one. */
export function createDrafts(participantId: string) {
  // This tab keeps the unsent text through a reload, for the person who wrote it only.
  const key = `yapper.drafts.${participantId}`;
  const { drafts, edits } = restore(key);
  const listeners = new Set<() => void>();
  let saved = true;

  function save() {
    try {
      if (drafts.size + edits.size === 0) window.sessionStorage.removeItem(key);
      else window.sessionStorage.setItem(key, JSON.stringify([[...drafts], [...edits]]));
      saved = true;
    } catch {
      saved = false;
    }
  }
  return {
    /** True when a reload would lose text, because this browser does not store it. */
    hasUnsaved: () => !saved && drafts.size + edits.size > 0,
    get: (channelId: string) => drafts.get(channelId) ?? emptyDraft,
    set(channelId: string, draft: Draft) {
      if (draft.body) drafts.set(channelId, draft);
      else drafts.delete(channelId);
      save();
      for (const listener of listeners) listener();
    },
    edit: (messageId: string) => edits.get(messageId),
    setEdit(messageId: string, edit: Edit | null) {
      if (edit) edits.set(messageId, edit);
      else if (!edits.delete(messageId)) return;
      save();
    },
    /** Signing out leaves no text behind for the next person at this device. */
    clear() {
      drafts.clear();
      edits.clear();
      save();
      for (const listener of listeners) listener();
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
      [string, Draft][],
      [string, Edit][],
    ];
    return { drafts: new Map(stored[0]), edits: new Map(stored[1]) };
  } catch {
    return { drafts: new Map<string, Draft>(), edits: new Map<string, Edit>() };
  }
}

export function MessageComposer({
  channelId,
  name,
  locale,
  drafts,
  onSent,
  disabled,
}: {
  channelId: string;
  name: string;
  locale: Locale;
  /** They outlive this composer, which is replaced with the channel. */
  drafts: Drafts;
  onSent: (message: Message) => void;
  disabled: boolean;
}) {
  const t = messages[locale];
  const { body, pending } = useSyncExternalStore(drafts.subscribe, () => drafts.get(channelId));
  const [sending, setSending] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const write = (next: string) => {
    if (next !== drafts.get(channelId).body) drafts.set(channelId, { body: next, pending });
  };
  async function send(event: FormEvent) {
    event.preventDefault();
    input.current?.focus();
    if (disabled || sending || !body.trim()) return;
    const request =
      pending && pending.body === body.trim()
        ? pending
        : { requestId: crypto.randomUUID(), body: body.trim() };
    drafts.set(channelId, { body, pending: request });
    setSending(true);
    setError(null);
    try {
      onSent(await api.send(channelId, request));
      // The channel may have been left and reopened meanwhile, and its draft edited.
      const draft = drafts.get(channelId);
      if (draft.pending === request)
        drafts.set(
          channelId,
          draft.body.trim() === request.body ? emptyDraft : { body: draft.body, pending: null },
        );
    } catch (e) {
      setError(e);
    } finally {
      setSending(false);
    }
  }
  return (
    <>
      {error !== null && (
        <p className="error-message" role="alert">
          {errorText(error, locale)}
        </p>
      )}
      <form className="composer" onSubmit={(event) => void send(event)}>
        <textarea
          ref={input}
          aria-label={t.messagePlaceholder}
          placeholder={`${t.messagePlaceholder} #${name}`}
          value={body}
          maxLength={2000}
          rows={2}
          disabled={disabled}
          // A disabled field would lose focus, and the on-screen keyboard with it.
          readOnly={sending}
          aria-busy={sending}
          // WebKit can run a pending render between the listeners of one event. It would put the
          // old draft back before `onChange`, so the text is stored in the first listener.
          onInputCapture={(event) => write(event.currentTarget.value)}
          onChange={(event) => write(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
              event.preventDefault();
              void send(event);
            }
          }}
        />
        <Button
          type="submit"
          size="icon"
          disabled={disabled || sending || !body.trim()}
          aria-label={sending ? t.sending : pending ? t.retrySend : t.send}
        >
          <Send size={19} />
        </Button>
      </form>
    </>
  );
}
