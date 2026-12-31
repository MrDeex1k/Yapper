import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import { ChartBar, Plus, X } from "lucide-react";
import { Button, Dialog, Input } from "@yapper/ui";
import { messages, type Locale } from "@yapper/i18n";
import type { Message, PollInput } from "@yapper/api";
import { api } from "./api";
import { errorText } from "./errors";
import {
  hasDuplicate,
  maxOptionLength,
  maxOptions,
  maxQuestionLength,
  minOptions,
  plainLine,
} from "./polls";

type Props = {
  channelId: string;
  archived?: boolean;
  disabled: boolean;
  locale: Locale;
  onSent: (message: Message) => void;
};

/** Opens the form for a new poll. Leaving the form discards it. */
export function PollForm(props: Props) {
  const t = messages[props.locale];
  const [open, setOpen] = useState(false);
  const [sending, setSending] = useState(false);
  const question = useRef<HTMLInputElement>(null);
  return (
    <Dialog.Root
      open={open}
      disablePointerDismissal
      onOpenChange={(next) => {
        // The answer to a poll on its way decides whether the form is still needed.
        if (!sending) setOpen(next);
      }}
    >
      <Dialog.Trigger
        render={<Button type="button" size="icon" variant="ghost" />}
        disabled={props.disabled || props.archived}
        aria-label={t.createPoll}
        title={t.createPoll}
      >
        <ChartBar size={19} aria-hidden="true" />
      </Dialog.Trigger>
      <Dialog.Portal>
        <Dialog.Backdrop className="search-backdrop" />
        <Dialog.Popup
          className="poll-dialog"
          initialFocus={question}
          finalFocus={
            props.archived
              ? () => {
                  const region = document.querySelector<HTMLElement>(
                    '[role="region"][tabindex], main [tabindex="-1"], main',
                  );
                  if (region) {
                    if (!region.hasAttribute("tabindex")) region.tabIndex = -1;
                    region.focus({ preventScroll: true });
                    return false;
                  }
                  return true;
                }
              : undefined
          }
        >
          <Dialog.Title>{t.createPoll}</Dialog.Title>
          <Fields
            {...props}
            question={question}
            sending={sending}
            onSending={setSending}
            onSent={(message) => {
              setOpen(false);
              props.onSent(message);
            }}
          />
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function Fields({
  channelId,
  archived,
  disabled,
  locale,
  question: first,
  sending,
  onSending,
  onSent,
}: Props & {
  question: React.RefObject<HTMLInputElement | null>;
  sending: boolean;
  onSending: (sending: boolean) => void;
}) {
  const t = messages[locale];
  const [question, setQuestion] = useState("");
  const [options, setOptions] = useState([
    { key: 0, text: "" },
    { key: 1, text: "" },
  ]);
  const [error, setError] = useState<unknown>(null);
  const form = useRef<HTMLFormElement>(null);
  const nextKey = useRef(minOptions);
  const focusOption = useRef<number | null>(null);
  const pending = useRef<PollInput | null>(null);
  const inFlight = useRef(false);
  const normalizedOptions = options.map((option) => plainLine(option.text));
  const filled = normalizedOptions.filter(Boolean);
  const duplicate = hasDuplicate(filled);
  const optionCounts = new Map<string, number>();
  for (const option of filled) {
    const key = option.toLowerCase();
    optionCounts.set(key, (optionCounts.get(key) ?? 0) + 1);
  }
  const normalized = plainLine(question);
  const questionTooLong = Array.from(normalized).length > maxQuestionLength;
  const tooLong =
    questionTooLong || filled.some((option) => Array.from(option).length > maxOptionLength);
  const canSend =
    !archived &&
    !disabled &&
    !sending &&
    !tooLong &&
    normalized !== "" &&
    filled.length >= minOptions &&
    !duplicate;
  useEffect(() => {
    if (focusOption.current === null) return;
    form.current?.querySelectorAll<HTMLElement>("li input")[focusOption.current]?.focus();
    focusOption.current = null;
  }, [options]);
  function add() {
    if (sending) return;
    focusOption.current = options.length;
    setOptions([...options, { key: nextKey.current++, text: "" }]);
  }
  function remove(index: number) {
    if (sending) return;
    focusOption.current = Math.max(0, index - 1);
    setOptions(options.filter((_, other) => other !== index));
  }
  /** Enter moves on, because sending an unfinished poll cannot be undone. */
  function advance(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key !== "Enter" || event.nativeEvent.isComposing) return;
    event.preventDefault();
    if (sending) return;
    const inputs = [...(form.current?.querySelectorAll("input") ?? [])];
    const next = inputs[inputs.indexOf(event.currentTarget) + 1];
    if (next) next.focus();
    else if (options.length < maxOptions && normalizedOptions.at(-1)) add();
  }
  async function send(event: FormEvent) {
    event.preventDefault();
    // React also passes the event to the message form around this dialog.
    event.stopPropagation();
    if (!canSend || inFlight.current) return;
    const contents = { question: normalized, options: filled };
    // The same poll repeats its request, so the server cannot store it twice.
    if (
      pending.current?.question !== contents.question ||
      pending.current.options.join("\n") !== contents.options.join("\n")
    )
      pending.current = { requestId: crypto.randomUUID(), ...contents };
    inFlight.current = true;
    onSending(true);
    setError(null);
    try {
      onSent(await api.sendPoll(channelId, pending.current));
    } catch (e) {
      setError(e);
    } finally {
      inFlight.current = false;
      onSending(false);
    }
  }
  return (
    <form ref={form} className="poll-form" onSubmit={(event) => void send(event)}>
      <label className="poll-question">
        {t.pollQuestion}
        <Input
          ref={first}
          aria-label={t.pollQuestion}
          aria-invalid={questionTooLong || undefined}
          value={question}
          readOnly={sending}
          onChange={(event) => setQuestion(event.target.value)}
          onKeyDown={advance}
        />
      </label>
      <ul>
        {options.map((option, index) => {
          const text = normalizedOptions[index] ?? "";
          const invalid =
            Array.from(text).length > maxOptionLength ||
            (text !== "" && (optionCounts.get(text.toLowerCase()) ?? 0) > 1);
          return (
            <li key={option.key}>
              <Input
                aria-label={`${t.pollOption} ${index + 1}`}
                aria-invalid={invalid || undefined}
                placeholder={`${t.pollOption} ${index + 1}`}
                value={option.text}
                readOnly={sending}
                onChange={(event) =>
                  setOptions(
                    options.map((other) =>
                      other === option ? { ...option, text: event.target.value } : other,
                    ),
                  )
                }
                onKeyDown={advance}
              />
              {options.length > minOptions && (
                <Button
                  type="button"
                  size="icon"
                  variant="ghost"
                  disabled={sending}
                  aria-label={`${t.removePollOption} ${index + 1}`}
                  title={t.removePollOption}
                  onClick={() => remove(index)}
                >
                  <X size={16} aria-hidden="true" />
                </Button>
              )}
            </li>
          );
        })}
      </ul>
      {options.length < maxOptions && (
        <Button type="button" size="sm" variant="ghost" disabled={sending} onClick={add}>
          <Plus size={16} aria-hidden="true" />
          {t.addPollOption}
        </Button>
      )}
      {archived && (
        <p className="error-message" role="alert">
          {t.archivedNotice}
        </p>
      )}
      {tooLong && (
        <p className="error-message" role="alert">
          {t.pollLengthError}
        </p>
      )}
      {duplicate && (
        <p className="error-message" role="alert">
          {t.pollDuplicate}
        </p>
      )}
      {error !== null && (
        <p className="error-message" role="alert">
          {errorText(error, locale)}
        </p>
      )}
      <div className="panel-actions">
        <Dialog.Close render={<Button type="button" variant="ghost" />} disabled={sending}>
          {t.cancel}
        </Dialog.Close>
        <Button type="submit" disabled={!canSend}>
          {t.sendPoll}
        </Button>
      </div>
    </form>
  );
}
