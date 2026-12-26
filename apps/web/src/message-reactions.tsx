import { useLayoutEffect, useRef, useState, type RefObject } from "react";
import { Ellipsis, SmilePlus } from "lucide-react";
import { Button, Popover, Tooltip } from "@yapper/ui";
import { messages, type Locale } from "@yapper/i18n";
import type { Message, Reaction, ReactionEmoji } from "@yapper/api";
import choices from "@yapper/api/reactions.json";
import { api } from "./api";
import { animate } from "./motion";

/** The first choices of the shared list are offered without opening the rest. */
const quickChoices = 6;
/** A tooltip stays readable; the reaction panel lists everyone. */
const tooltipNames = 12;

const names = new Map(choices.map((choice) => [choice.emoji, choice]));
const nameOf = (emoji: string, locale: Locale) => names.get(emoji)?.[locale] ?? emoji;

function who(reaction: Reaction) {
  const people = reaction.participants.map((person) => person.nickname);
  const rest = people.length - tooltipNames;
  return people.slice(0, tooltipNames).join(", ") + (rest > 0 ? `, +${rest}` : "");
}

/** Sends the reactions of one participant to one message. */
export function useReactions(
  message: Message,
  self: string,
  row: RefObject<HTMLElement | null>,
  onChanged: (channel: string) => void,
  onError: (error: unknown) => void,
) {
  const sending = useRef(new Set<string>());
  const added = useRef<string | null>(null);
  const isOwn = (reaction: Reaction | undefined) =>
    reaction?.participants.some((person) => person.id === self) ?? false;
  useLayoutEffect(() => {
    const own = message.reactions.find(({ emoji }) => emoji === added.current);
    if (!own?.participants.some((person) => person.id === self)) return;
    added.current = null;
    animate(row.current?.querySelector(`[data-reaction="${CSS.escape(own.emoji)}"]`), [
      { transform: "scale(0.8)" },
      { transform: "scale(1.06)", offset: 0.6 },
      { transform: "none" },
    ]);
  }, [message.reactions, row, self]);
  async function toggle(emoji: string) {
    if (sending.current.has(emoji)) return;
    sending.current.add(emoji);
    onError(null);
    try {
      const active = !isOwn(message.reactions.find((reaction) => reaction.emoji === emoji));
      added.current = active ? emoji : null;
      await api.setReaction(message.channelId, message.id, {
        // The server checks the value, and every choice comes from its list.
        emoji: emoji as ReactionEmoji,
        active,
      });
    } catch (error) {
      onError(error);
    } finally {
      sending.current.delete(emoji);
      onChanged(message.channelId);
    }
  }
  return { isOwn, toggle };
}

type Reactions = ReturnType<typeof useReactions>;

export function MessageReactions({
  message,
  locale,
  disabled,
  isOwn,
  toggle,
}: Reactions & { message: Message; locale: Locale; disabled: boolean }) {
  const t = messages[locale];
  const list = useRef<HTMLUListElement>(null);
  const chosen = useRef<string | null>(null);
  useLayoutEffect(() => {
    // Withdrawing the last reaction removes the focused button; the focus stays in the row.
    if (!chosen.current || message.reactions.some(({ emoji }) => emoji === chosen.current)) return;
    chosen.current = null;
    if (document.activeElement === document.body)
      list.current
        ?.closest("article")
        ?.querySelector<HTMLElement>("[data-reaction-trigger]")
        ?.focus();
  }, [message.reactions]);
  return (
    <ul ref={list} className="message-reactions" aria-label={t.reactions} aria-live="off">
      {message.reactions.map((reaction) => (
        <li key={reaction.emoji}>
          <Tooltip.Root>
            <Tooltip.Trigger
              render={<Button size="sm" variant="outline" />}
              className="reaction-chip"
              data-reaction={reaction.emoji}
              aria-label={`${nameOf(reaction.emoji, locale)}: ${who(reaction)}`}
              aria-pressed={isOwn(reaction)}
              aria-disabled={disabled}
              onClick={() => {
                if (disabled) return;
                chosen.current = reaction.emoji;
                void toggle(reaction.emoji);
              }}
            >
              <span className="emoji">{reaction.emoji}</span>
              {reaction.participants.length}
            </Tooltip.Trigger>
            <Tooltip.Portal>
              <Tooltip.Positioner side="top" sideOffset={7} className="ui-tooltip-positioner">
                <Tooltip.Popup className="ui-tooltip reaction-people">
                  {who(reaction)}
                </Tooltip.Popup>
              </Tooltip.Positioner>
            </Tooltip.Portal>
          </Tooltip.Root>
        </li>
      ))}
    </ul>
  );
}

/** Offers the emoji and lists who reacted, which touch screens cannot learn from a tooltip. */
export function ReactionPicker({
  message,
  locale,
  readOnly,
  disabled,
  isOwn,
  toggle,
}: Reactions & { message: Message; locale: Locale; readOnly: boolean; disabled: boolean }) {
  const t = messages[locale];
  const [open, setOpen] = useState(false);
  const [expanded, setExpanded] = useState(false);
  if (readOnly && message.reactions.length === 0) return null;
  const label = readOnly ? t.whoReacted : t.addReaction;
  return (
    <Popover.Root
      open={open}
      onOpenChange={(next) => {
        setOpen(next);
        if (next) setExpanded(false);
      }}
    >
      <Popover.Trigger
        render={<Button size="icon" variant="ghost" />}
        className="reaction-trigger"
        data-reaction-trigger
        aria-label={label}
        disabled={disabled}
      >
        <SmilePlus size={15} aria-hidden="true" />
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Positioner
          side="bottom"
          align="end"
          sideOffset={4}
          collisionPadding={8}
          className="catalog-menu-position"
        >
          <Popover.Popup className="catalog-menu reaction-panel" aria-label={label}>
            {!readOnly && (
              <div className="reaction-choices">
                {choices.slice(0, expanded ? undefined : quickChoices).map(({ emoji }, index) => (
                  <Button
                    key={emoji}
                    size="icon"
                    variant="ghost"
                    className="emoji"
                    aria-label={nameOf(emoji, locale)}
                    title={nameOf(emoji, locale)}
                    aria-pressed={isOwn(message.reactions.find((r) => r.emoji === emoji))}
                    // "More" disappears when it is used, so the focus moves to what it revealed.
                    ref={index === quickChoices ? (node) => node?.focus() : undefined}
                    onClick={() => {
                      setOpen(false);
                      void toggle(emoji);
                    }}
                  >
                    {emoji}
                  </Button>
                ))}
                {!expanded && (
                  <Button
                    size="icon"
                    variant="ghost"
                    aria-label={t.moreReactions}
                    title={t.moreReactions}
                    onClick={() => setExpanded(true)}
                  >
                    <Ellipsis size={17} aria-hidden="true" />
                  </Button>
                )}
              </div>
            )}
            {message.reactions.length > 0 && (
              <ul className="reaction-list" aria-label={t.whoReacted}>
                {message.reactions.map((reaction) => (
                  <li key={reaction.emoji}>
                    <span className="emoji" title={nameOf(reaction.emoji, locale)}>
                      {reaction.emoji}
                    </span>
                    <span>{reaction.participants.map((person) => person.nickname).join(", ")}</span>
                  </li>
                ))}
              </ul>
            )}
          </Popover.Popup>
        </Popover.Positioner>
      </Popover.Portal>
    </Popover.Root>
  );
}
