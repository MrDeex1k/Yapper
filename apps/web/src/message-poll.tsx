import { useLayoutEffect, useRef, useState } from "react";
import { Check } from "lucide-react";
import { Button, Popover } from "@yapper/ui";
import { messages, type Locale } from "@yapper/i18n";
import type { Message, Poll } from "@yapper/api";
import { api } from "./api";
import { errorText } from "./errors";
import { doubleClickTime, pollTotals, voterNames } from "./polls";

/** The answers to the question in the body of a message. */
export function MessagePoll({
  message,
  self,
  locale,
  readOnly,
  disabled,
  onChanged,
}: {
  message: Message;
  self: string;
  locale: Locale;
  readOnly: boolean;
  disabled: boolean;
  onChanged: (channel: string) => void;
}) {
  const t = messages[locale];
  const sending = useRef(new Set<number>());
  const last = useRef<{ option: number; at: number } | null>(null);
  const fieldset = useRef<HTMLFieldSetElement>(null);
  const previousVotes = useRef(0);
  const [error, setError] = useState<unknown>(null);
  const { poll } = message;
  const { votes, people } = poll ? pollTotals(poll) : { votes: 0, people: 0 };
  useLayoutEffect(() => {
    // Withdrawing the last vote unmounts the voters popover trigger; keep focus in the row.
    if (previousVotes.current > 0 && votes === 0 && document.activeElement === document.body) {
      fieldset.current?.closest<HTMLElement>("article")?.focus();
    }
    previousVotes.current = votes;
  }, [votes]);
  if (!poll) return null;
  const canVote = !poll.closedAt && !readOnly;
  async function vote(option: number, active: boolean, at: number) {
    // The second click would repeat the first one, because the message is still the old one.
    if (sending.current.has(option)) return;
    if (last.current?.option === option && at - last.current.at < doubleClickTime) return;
    last.current = { option, at };
    sending.current.add(option);
    setError(null);
    try {
      await api.setVote(message.channelId, message.id, { option, active });
    } catch (e) {
      // Nothing was saved, so the next click is not a repeat.
      if (last.current?.option === option) last.current = null;
      setError(e);
    } finally {
      sending.current.delete(option);
      onChanged(message.channelId);
    }
  }
  return (
    <fieldset ref={fieldset} className="message-poll" aria-label={message.body} aria-live="off">
      {poll.closedAt ? (
        <p className="poll-note">{t.pollClosed}</p>
      ) : (
        canVote && <p className="poll-note">{t.pollHint}</p>
      )}
      <ul className="poll-options">
        {poll.options.map(({ text, voters }, index) => {
          const own = voters.some((voter) => voter.id === self);
          const result = (
            <>
              <span className="poll-text">{text}</span>
              <span className="poll-count">{voters.length}</span>
              <progress aria-hidden="true" max={Math.max(1, people)} value={voters.length} />
              {voters.length > 0 && <small>{voterNames(voters)}</small>}
            </>
          );
          return (
            <li key={text}>
              {canVote ? (
                <label className="poll-option">
                  <input
                    type="checkbox"
                    aria-label={`${text}, ${t.pollVotes}: ${voters.length}`}
                    checked={own}
                    disabled={disabled}
                    onChange={(event) => void vote(index, !own, event.timeStamp)}
                  />
                  {result}
                </label>
              ) : (
                <div className="poll-option">
                  <span className="poll-own">
                    {own && (
                      <>
                        <Check size={16} aria-hidden="true" />
                        <span className="sr-only">{t.you}</span>
                      </>
                    )}
                  </span>
                  {result}
                </div>
              )}
            </li>
          );
        })}
      </ul>
      <footer className="poll-totals">
        <span>
          {t.pollVotes}: {votes} · {t.pollVoters}: {people}
        </span>
        {votes > 0 && <PollVotes poll={poll} locale={locale} />}
      </footer>
      {error !== null && (
        <p className="error-message" role="alert">
          {errorText(error, locale)}
        </p>
      )}
    </fieldset>
  );
}

function PollVotes({ poll, locale }: { poll: Poll; locale: Locale }) {
  const t = messages[locale];
  return (
    <Popover.Root>
      <Popover.Trigger render={<Button size="sm" variant="ghost" />}>{t.showVotes}</Popover.Trigger>
      <Popover.Portal>
        <Popover.Positioner
          side="bottom"
          align="end"
          sideOffset={4}
          collisionPadding={8}
          className="catalog-menu-position"
        >
          <Popover.Popup className="catalog-menu poll-voters" aria-label={t.pollVotes}>
            <ul>
              {poll.options
                .filter((option) => option.voters.length > 0)
                .map(({ text, voters }) => (
                  <li key={text}>
                    <strong>{text}</strong>
                    <span>{voters.map((voter) => voter.nickname).join(", ")}</span>
                  </li>
                ))}
            </ul>
          </Popover.Popup>
        </Popover.Positioner>
      </Popover.Portal>
    </Popover.Root>
  );
}
