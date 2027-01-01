import {
  useEffect,
  useEffectEvent,
  useRef,
  useState,
  useSyncExternalStore,
  type FormEvent,
} from "react";
import { ArrowRight, File, Paperclip, RotateCw, X } from "lucide-react";
import { Button } from "@yapper/ui";
import { messages, type Locale } from "@yapper/i18n";
import type { Message } from "@yapper/api";
import { api, APIError } from "./api";
import { fileSize } from "./attachments";
import { canRetryUpload, type DraftFile, type Drafts } from "./drafts";
import { errorText } from "./errors";
import { PollForm } from "./poll-form";

function sameFiles(a: string[] = [], b: string[] = []) {
  return a.length === b.length && a.every((id, index) => id === b[index]);
}

export function MessageComposer({
  channelId,
  name,
  locale,
  drafts,
  onSent,
  disabled: locked,
  archived = false,
}: {
  channelId: string;
  name: string;
  locale: Locale;
  /** They outlive this composer, which is replaced with the channel. */
  drafts: Drafts;
  onSent: (message: Message) => void;
  disabled: boolean;
  archived?: boolean;
}) {
  const disabled = locked || archived;
  const t = messages[locale];
  const { body, files, pending } = useSyncExternalStore(drafts.subscribe, () =>
    drafts.get(channelId),
  );
  const [sending, setSending] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const [tooMany, setTooMany] = useState(false);
  const [dragging, setDragging] = useState(false);
  const input = useRef<HTMLTextAreaElement>(null);
  const pollOpen = useRef(false);
  const picker = useRef<HTMLInputElement>(null);
  const filesReady = files.every((file) => file.id);
  const canSend = !disabled && !sending && filesReady && (body.trim() !== "" || files.length > 0);
  const write = (next: string) => {
    const draft = drafts.get(channelId);
    if (next === draft.body) return;
    // Clearing the text gives up a failed message, so the same text written again is a new one.
    const kept = next.trim() !== "" || draft.files.length > 0;
    drafts.set(channelId, { ...draft, body: next, pending: kept ? draft.pending : null });
  };
  function add(chosen: Iterable<File>) {
    if (disabled || sending) return;
    setTooMany(!drafts.addFiles(channelId, chosen));
    input.current?.focus();
  }
  const drop = useEffectEvent((event: DragEvent) => {
    if (!event.dataTransfer?.types.includes("Files")) return;
    // Without this the browser would leave the page and open the file.
    event.preventDefault();
    if (pollOpen.current) return;
    if (event.type === "drop") add(event.dataTransfer.files);
    setDragging(event.type === "dragover" && !disabled && !sending);
  });
  useEffect(() => {
    if (archived) return;
    const listen = (event: DragEvent) => drop(event);
    const leave = (event: DragEvent) => {
      if (!event.relatedTarget) setDragging(false);
    };
    window.addEventListener("dragover", listen);
    window.addEventListener("drop", listen);
    window.addEventListener("dragleave", leave);
    return () => {
      window.removeEventListener("dragover", listen);
      window.removeEventListener("drop", listen);
      window.removeEventListener("dragleave", leave);
    };
  }, [archived]);
  async function send(event: FormEvent) {
    event.preventDefault();
    input.current?.focus();
    if (!canSend) return;
    const attachments = files.flatMap((file) => file.id ?? []);
    const request =
      pending && pending.body === body.trim() && sameFiles(pending.attachments, attachments)
        ? pending
        : {
            requestId: crypto.randomUUID(),
            body: body.trim(),
            ...(attachments.length > 0 && { attachments }),
          };
    drafts.set(channelId, { body, files, pending: request });
    setSending(true);
    setError(null);
    setTooMany(false);
    try {
      onSent(await api.send(channelId, request));
      // The channel may have been left and reopened meanwhile, and its draft edited.
      const draft = drafts.get(channelId);
      if (draft.pending === request)
        drafts.set(channelId, {
          body: draft.body.trim() === request.body ? "" : draft.body,
          files: draft.files.filter((file) => !file.id || !attachments.includes(file.id)),
          pending: null,
        });
    } catch (e) {
      if (
        e instanceof APIError &&
        e.code === "attachment_unavailable" &&
        (await drafts.markExpired(channelId, attachments))
      )
        return;
      setError(e);
    } finally {
      setSending(false);
    }
  }
  return (
    <>
      {!archived && error !== null && (
        <p className="error-message" role="alert">
          {errorText(error, locale)}
        </p>
      )}
      {!archived && tooMany && (
        <p className="error-message" role="alert">
          {t.tooManyFiles}
        </p>
      )}
      {/* The poll dialog lives in a portal and keeps its fields if the channel is archived. */}
      <form
        hidden={archived}
        className="composer"
        data-dragging={dragging}
        onSubmit={(event) => void send(event)}
      >
        {files.length > 0 && (
          <ul className="composer-files" aria-label={t.addedFiles}>
            {files.map((file) => (
              <ComposerFile
                key={file.key}
                file={file}
                locale={locale}
                disabled={sending}
                onRetry={() => drafts.retryFile(channelId, file.key)}
                onReplace={(chosen) => drafts.replaceFile(channelId, file.key, chosen)}
                onRemove={() => {
                  setTooMany(false);
                  drafts.removeFile(channelId, file.key);
                  input.current?.focus();
                }}
              />
            ))}
          </ul>
        )}
        <input
          ref={picker}
          type="file"
          multiple
          hidden
          aria-label={t.addFiles}
          onChange={(event) => {
            add(event.target.files ?? []);
            // Choosing the same file again has to be a change.
            event.target.value = "";
          }}
        />
        <Button
          type="button"
          size="icon"
          variant="ghost"
          disabled={disabled || sending}
          aria-label={t.addFiles}
          title={t.addFiles}
          onClick={() => picker.current?.click()}
        >
          <Paperclip size={19} aria-hidden="true" />
        </Button>
        <PollForm
          onVisibility={(open) => {
            pollOpen.current = open;
            if (open) setDragging(false);
          }}
          archived={archived}
          channelId={channelId}
          locale={locale}
          disabled={disabled || sending}
          onSent={onSent}
        />
        <textarea
          ref={input}
          aria-label={t.messagePlaceholder}
          placeholder={dragging ? t.dropFiles : `${t.messagePlaceholder} #${name}`}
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
          onPaste={(event) => {
            const { files: pasted, types } = event.clipboardData;
            // Office programs add a picture of the copied text.
            if (pasted.length === 0 || types.includes("text/plain")) return;
            event.preventDefault();
            add(pasted);
          }}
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
          disabled={!canSend}
          aria-label={sending ? t.sending : pending ? t.retrySend : t.send}
        >
          <ArrowRight size={19} />
        </Button>
      </form>
    </>
  );
}

function ComposerFile({
  file,
  locale,
  disabled,
  onRetry,
  onReplace,
  onRemove,
}: {
  file: DraftFile;
  locale: Locale;
  disabled: boolean;
  onRetry: () => void;
  onReplace: (chosen: File) => void;
  onRemove: () => void;
}) {
  const t = messages[locale];
  const replacement = useRef<HTMLInputElement>(null);
  const failed = file.error !== undefined || file.expired;
  return (
    <li className="file-row" data-failed={failed}>
      <File size={18} aria-hidden="true" />
      <div className="file-details">
        <span className="file-name" title={file.name}>
          {file.name}
        </span>
        {file.expired ? (
          <small role="alert">{t.expiredFile}</small>
        ) : failed ? (
          <small role="alert">{errorText(file.error, locale)}</small>
        ) : file.id ? (
          <small>{fileSize(file.size, locale)}</small>
        ) : (
          <progress
            aria-label={`${t.uploading}: ${file.name}`}
            max={Math.max(1, file.size)}
            value={file.sentBytes}
          />
        )}
      </div>
      {file.expired && (
        <input
          hidden
          type="file"
          ref={replacement}
          onChange={(event) => {
            const chosen = event.target.files?.[0];
            if (chosen) onReplace(chosen);
          }}
        />
      )}
      {failed && canRetryUpload(file.error) && (
        <Button
          type="button"
          size="icon"
          variant="ghost"
          disabled={disabled}
          aria-label={`${file.expired ? t.chooseFileAgain : t.retryUpload}: ${file.name}`}
          title={file.expired ? t.chooseFileAgain : t.retryUpload}
          onClick={file.expired ? () => replacement.current?.click() : onRetry}
        >
          <RotateCw size={16} aria-hidden="true" />
        </Button>
      )}
      <Button
        type="button"
        size="icon"
        variant="ghost"
        disabled={disabled}
        aria-label={`${t.removeFile}: ${file.name}`}
        onClick={onRemove}
      >
        <X size={16} aria-hidden="true" />
      </Button>
    </li>
  );
}
