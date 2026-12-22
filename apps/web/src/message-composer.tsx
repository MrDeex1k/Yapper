import { useRef, useState, type FormEvent } from "react";
import { Send } from "lucide-react";
import { Button } from "@yapper/ui";
import { messages, type Locale } from "@yapper/i18n";
import type { Message, SendInput } from "@yapper/api";
import { api } from "./api";
import { errorText } from "./errors";

/** A message being written, with the request that may already have delivered it. */
export type Draft = { body: string; pending: SendInput | null };
const emptyDraft: Draft = { body: "", pending: null };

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
  /** Drafts by channel. They outlive this composer, which is replaced with the channel. */
  drafts: Map<string, Draft>;
  onSent: (message: Message) => void;
  disabled: boolean;
}) {
  const t = messages[locale];
  const [{ body, pending }, setDraft] = useState(() => drafts.get(channelId) ?? emptyDraft);
  const [sending, setSending] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  function update(draft: Draft) {
    if (draft.body) drafts.set(channelId, draft);
    else drafts.delete(channelId);
    setDraft(draft);
  }
  async function send(event: FormEvent) {
    event.preventDefault();
    input.current?.focus();
    if (disabled || sending || !body.trim()) return;
    const request =
      pending && pending.body === body.trim()
        ? pending
        : { requestId: crypto.randomUUID(), body: body.trim() };
    update({ body, pending: request });
    setSending(true);
    setError(null);
    try {
      onSent(await api.send(channelId, request));
      // Another channel may have been open meanwhile, and a new draft started after returning.
      if (drafts.get(channelId)?.pending === request) update(emptyDraft);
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
          onChange={(event) => update({ body: event.target.value, pending })}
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
