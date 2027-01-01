import {
  Fragment,
  memo,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type FormEvent,
} from "react";
import { Menu } from "@base-ui/react/menu";
import { Ellipsis, Hash } from "lucide-react";
import { Button } from "@yapper/ui";
import { animate } from "./motion";
import { avatarTone } from "./avatar";
import { messages, type Locale } from "@yapper/i18n";
import type { CurrentUser, Message } from "@yapper/api";
import { api } from "./api";
import { errorText } from "./errors";
import { isStaff, type ModerationNotice } from "./staff";
import { MemberMenu } from "./staff-tools";
import { MessageAttachments } from "./message-attachments";
import { MessagePoll } from "./message-poll";
import { MessageReactions, ReactionPicker, useReactions } from "./message-reactions";
import { MessageText } from "./message-text";
import type { Drafts, Edit } from "./drafts";

export function continuesGroup(
  previous: Pick<Message, "authorId" | "createdAt" | "channelId"> | undefined,
  current: Pick<Message, "authorId" | "createdAt" | "channelId">,
) {
  if (
    !previous ||
    previous.authorId !== current.authorId ||
    previous.channelId !== current.channelId
  )
    return false;
  const start = new Date(previous.createdAt);
  const end = new Date(current.createdAt);
  const gap = end.getTime() - start.getTime();
  return gap >= 0 && gap <= 300_000 && start.toDateString() === end.toDateString();
}

const timeFormatters = {
  en: new Intl.DateTimeFormat("en", { hour: "2-digit", minute: "2-digit" }),
  pl: new Intl.DateTimeFormat("pl", { hour: "2-digit", minute: "2-digit" }),
};
const dayFormatters = {
  en: new Intl.DateTimeFormat("en", { dateStyle: "full" }),
  pl: new Intl.DateTimeFormat("pl", { dateStyle: "full" }),
};
const dayLabels = { en: new WeakMap<Message, string>(), pl: new WeakMap<Message, string>() };
function dayLabel(message: Message, locale: Locale) {
  const cache = dayLabels[locale];
  const known = cache.get(message);
  if (known !== undefined) return known;
  const label = dayFormatters[locale].format(new Date(message.createdAt));
  cache.set(message, label);
  return label;
}

/** Finds the first message that is still visible. The rows are in order, so a few reads are enough. */
function topMessage(node: HTMLElement) {
  const rows = node.querySelectorAll<HTMLElement>("[data-message]");
  let low = 0;
  let high = rows.length;
  while (low < high) {
    const middle = (low + high) >> 1;
    const row = rows[middle]!;
    if (row.offsetTop - node.offsetTop + row.offsetHeight <= node.scrollTop) low = middle + 1;
    else high = middle;
  }
  const row = rows[low];
  return { id: row?.dataset.message ?? "", top: row?.offsetTop ?? 0 };
}

/** Older messages load by themselves when this little is left above the visible ones. */
const loadOlderPx = 300;

/** Messages missed during an interruption arrive within this time after reconnecting. */
const catchUpMs = 2000;

/** Focuses the nearest other message, or the composer, before a deleted message leaves the page. */
function focusBeside(row: HTMLElement | null | undefined) {
  const triggers = [
    ...(row?.parentElement?.querySelectorAll<HTMLElement>("[data-message-menu]") ?? []),
  ];
  const index = triggers.findIndex((trigger) => row?.contains(trigger));
  const next =
    triggers[index + 1] ??
    triggers[index - 1] ??
    row?.closest("main")?.querySelector<HTMLElement>(".composer textarea");
  next?.focus({ preventScroll: true });
}

/** Memoized, because speaking changes in a call redraw the workspace several times a second. */
export const MessageHistory = memo(function MessageHistory({
  items,
  user,
  locale,
  drafts,
  archived,
  locked,
  live,
  historyReady,
  loadingHistory,
  hasOlder,
  loadingOlder,
  onLoadOlder,
  hasNewer = false,
  loadingNewer = false,
  onLoadNewer,
  target,
  onChanged,
  onModerate,
  onModerationError,
  onModerationNotice,
}: {
  items: Message[];
  user: CurrentUser;
  locale: Locale;
  drafts: Drafts;
  archived: boolean;
  locked: boolean;
  live: boolean;
  historyReady: boolean;
  loadingHistory: boolean;
  hasOlder: boolean;
  loadingOlder: boolean;
  onLoadOlder: () => void;
  hasNewer?: boolean;
  loadingNewer?: boolean;
  onLoadNewer?: () => void;
  target?: { sequence: number; request: number } | null;
  onChanged: (channel: string) => void;
  onModerate: (id: string) => void;
  onModerationError: (error: unknown) => void;
  onModerationNotice: (notice: ModerationNotice | null) => void;
}) {
  const t = messages[locale];
  const history = useRef<HTMLElement>(null);
  useEffect(() => {
    const node = history.current;
    if (!node) return;
    // Safari selects the word under a right click before it asks for a menu, so only a
    // selection made earlier keeps the browser's own menu.
    let selected: string | undefined;
    const selection = () => window.getSelection()?.toString() ?? "";
    function press() {
      selected = selection();
    }
    function context(event: MouseEvent) {
      const target = event.target;
      const kept = selected ?? selection();
      selected = undefined;
      if (
        !(target instanceof Element) ||
        target.closest("a,button,input,textarea,img,video") ||
        kept
      )
        return;
      const trigger = target
        .closest("[data-message]")
        ?.querySelector<HTMLButtonElement>("[data-message-menu]");
      if (!trigger) return;
      event.preventDefault();
      window.getSelection()?.removeAllRanges();
      trigger.dispatchEvent(
        new MouseEvent("click", {
          bubbles: true,
          cancelable: true,
          clientX: event.clientX,
          clientY: event.clientY,
        }),
      );
    }
    node.addEventListener("pointerdown", press);
    node.addEventListener("contextmenu", context);
    return () => {
      node.removeEventListener("pointerdown", press);
      node.removeEventListener("contextmenu", context);
    };
  }, []);
  const followLatest = useRef(!target);
  const previousTarget = useRef(target);
  const focusedTarget = useRef<number | undefined>(undefined);
  const highlight = useRef<{ row: HTMLElement; timer: ReturnType<typeof setTimeout> } | null>(null);
  useEffect(
    () => () => {
      if (highlight.current) {
        clearTimeout(highlight.current.timer);
        delete highlight.current.row.dataset.searchTarget;
      }
    },
    [],
  );
  const viewHeight = useRef(0);
  const anchor = useRef({ id: "", top: 0 });
  const liveSince = useRef(Infinity);
  const newest = useRef<string | undefined>(undefined);
  useLayoutEffect(() => {
    const targetCleared = previousTarget.current !== target && !target;
    if (previousTarget.current !== target) followLatest.current = !target;
    if (hasNewer) followLatest.current = false;
    previousTarget.current = target;
    if (targetCleared && !hasNewer && history.current) {
      history.current.scrollTop = history.current.scrollHeight;
      anchor.current = topMessage(history.current);
    }
  }, [hasNewer, target]);
  useEffect(() => {
    liveSince.current = live && historyReady ? performance.now() : Infinity;
  }, [live, historyReady]);
  useLayoutEffect(() => {
    const node = history.current;
    if (!node) return;
    const previous = newest.current;
    newest.current = items.at(-1)?.id;
    // Only a message that arrives while it is watched moves. History and catching up do not.
    if (
      previous &&
      previous === items.at(-2)?.id &&
      followLatest.current &&
      performance.now() - liveSince.current > catchUpMs
    )
      animate(node.querySelector(`[data-message="${CSS.escape(newest.current ?? "")}"]`), [
        { opacity: 0, transform: "translateY(6px)" },
        { opacity: 1, transform: "none" },
      ]);
    const { id, top } = anchor.current;
    if (followLatest.current) node.scrollTop = node.scrollHeight;
    else if (id) {
      // Older messages or reactions went in above, so the ones being read stay where they were.
      const row = node.querySelector<HTMLElement>(`[data-message="${CSS.escape(id)}"]`);
      if (row) node.scrollTop += row.offsetTop - top;
    }
    anchor.current = topMessage(node);
  }, [items]);
  useLayoutEffect(() => {
    if (!target && highlight.current) {
      clearTimeout(highlight.current.timer);
      delete highlight.current.row.dataset.searchTarget;
      highlight.current = null;
    }
    if (!target || !historyReady || focusedTarget.current === target.request) return;
    if (highlight.current) {
      clearTimeout(highlight.current.timer);
      delete highlight.current.row.dataset.searchTarget;
      highlight.current = null;
    }
    const node = history.current;
    const row = node?.querySelector<HTMLElement>(`[data-sequence="${target.sequence}"]`);
    const destination = row ?? node?.querySelector<HTMLElement>("[data-message-missing]");
    if (!destination || !node) return;
    focusedTarget.current = target.request;
    destination.scrollIntoView({ block: "center", behavior: "instant" });
    destination.focus({ preventScroll: true });
    anchor.current = topMessage(node);
    if (!row) return;
    row.dataset.searchTarget = "true";
    const timer = setTimeout(() => {
      delete row.dataset.searchTarget;
      if (highlight.current?.timer === timer) highlight.current = null;
    }, 1800);
    highlight.current = { row, timer };
  }, [target, historyReady, items]);
  useEffect(() => {
    const node = history.current;
    if (!node) return;
    // The composer grows with its files and text; the newest message stays above it.
    const observer = new ResizeObserver(() => {
      viewHeight.current = node.clientHeight;
      if (followLatest.current) node.scrollTop = node.scrollHeight;
      anchor.current = topMessage(node);
    });
    observer.observe(node);
    return () => observer.disconnect();
  }, []);
  const days = items.map((item) => dayLabel(item, locale));
  // The notice takes the place of a removed target, between its neighbours.
  let missingIndex = -1;
  if (target && historyReady && !items.some((item) => item.sequence === target.sequence)) {
    const next = items.findIndex((item) => item.sequence > target.sequence);
    missingIndex = next < 0 ? items.length : next;
  }
  const missing = (
    <output className="composer-hint" data-message-missing tabIndex={-1}>
      {t.messageMissing}
    </output>
  );
  return (
    <section
      ref={history}
      className="message-history"
      tabIndex={-1}
      aria-label={t.messageHistory}
      aria-busy={loadingHistory}
      aria-live="polite"
      aria-relevant="additions text"
      onScroll={(event) => {
        const node = event.currentTarget;
        // A scroll event can arrive before the resize is handled, and then says nothing about intent.
        if (node.clientHeight === viewHeight.current)
          followLatest.current =
            !hasNewer && node.scrollHeight - node.scrollTop - node.clientHeight < 32;
        anchor.current = topMessage(node);
        if (hasOlder && !loadingOlder && !locked && node.scrollTop < loadOlderPx) onLoadOlder();
        if (
          hasNewer &&
          !loadingNewer &&
          !locked &&
          node.scrollHeight - node.scrollTop - node.clientHeight < loadOlderPx
        )
          onLoadNewer?.();
      }}
    >
      {hasOlder && (
        <div className="history-pagination">
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={locked || loadingOlder}
            onClick={() => {
              followLatest.current = false;
              onLoadOlder();
            }}
          >
            {loadingOlder ? t.loading : t.loadOlder}
          </Button>
        </div>
      )}
      {loadingHistory && items.length === 0 && <p className="composer-hint">{t.loadingHistory}</p>}
      {historyReady && items.length === 0 && !hasOlder && (
        <div className="empty-chat">
          <div className="empty-symbol">
            <Hash size={32} />
          </div>
          <h2>{t.emptyChat}</h2>
          {!archived && <p>{t.emptyChatDescription}</p>}
        </div>
      )}
      {items.map((message, index) => (
        <Fragment key={message.id}>
          {index === missingIndex && missing}
          {days[index] !== days[index - 1] && <p className="message-day">{days[index]}</p>}
          <MessageRow
            grouped={continuesGroup(items[index - 1], message)}
            message={message}
            locale={locale}
            drafts={drafts}
            own={message.authorId === user.participant.id}
            actor={user.participant}
            archived={archived}
            locked={locked}
            onChanged={onChanged}
            onModerate={onModerate}
            onModerationError={onModerationError}
            onModerationNotice={onModerationNotice}
          />
        </Fragment>
      ))}
      {missingIndex === items.length && missing}
      {hasNewer && (
        <div className="history-pagination">
          <Button
            variant="outline"
            size="sm"
            disabled={locked || loadingNewer}
            onClick={onLoadNewer}
          >
            {loadingNewer ? t.loadingHistory : t.loadNewer}
          </Button>
        </div>
      )}
    </section>
  );
});

type Action = ({ kind: "edit" } & Edit) | { kind: "delete" } | { kind: "close" };

function validEdit(body: string, mayBeEmpty: boolean) {
  const length = Array.from(body.trim()).length;
  return (mayBeEmpty || length >= 1) && length <= 2000;
}

const MessageRow = memo(function MessageRow({
  grouped,
  message,
  locale,
  drafts,
  own,
  actor,
  archived,
  locked,
  onChanged,
  onModerate,
  onModerationError,
  onModerationNotice,
}: {
  grouped: boolean;
  message: Message;
  locale: Locale;
  drafts: Drafts;
  own: boolean;
  actor: CurrentUser["participant"];
  archived: boolean;
  locked: boolean;
  onChanged: (channel: string) => void;
  onModerate: (id: string) => void;
  onModerationError: (error: unknown) => void;
  onModerationNotice: (notice: ModerationNotice | null) => void;
}) {
  const t = messages[locale];
  const staff = isStaff(actor);
  const hasFiles = message.attachments.length > 0;
  const [action, setAction] = useState<Action | null>(() => {
    const edit = own ? drafts.edit(message.id) : undefined;
    return edit ? { kind: "edit", ...edit } : null;
  });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const [copyFailed, setCopyFailed] = useState(false);
  const [reactionError, setReactionError] = useState<unknown>(null);
  const row = useRef<HTMLElement>(null);
  const reactions = useReactions(message, actor.id, row, onChanged, setReactionError);
  const [pointer, setPointer] = useState<{ x: number; y: number } | null>(null);
  const menu = useRef<HTMLButtonElement>(null);
  const form = useRef<HTMLFormElement>(null);
  const previousTrigger = useRef<HTMLElement | null>(null);
  const actionKind = action?.kind;
  const isEditStale = action?.kind === "edit" && action.bodyRevision !== message.bodyRevision;
  useEffect(() => {
    // A form restored with its text was not opened just now, so it leaves the focus alone.
    if (actionKind && previousTrigger.current)
      form.current?.querySelector<HTMLElement>("[data-autofocus]")?.focus();
  }, [actionKind]);
  function change(next: Action | null) {
    setAction(next);
    drafts.setEdit(
      message.id,
      next?.kind === "edit" ? { body: next.body, bodyRevision: next.bodyRevision } : null,
    );
  }
  function open(next: Action, trigger: HTMLElement) {
    previousTrigger.current = trigger;
    setError(null);
    change(next);
  }
  function cancel() {
    setError(null);
    change(null);
    previousTrigger.current?.focus();
  }
  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!action || busy || locked) return;
    if (action.kind === "edit" && (archived || !validEdit(action.body, hasFiles) || isEditStale))
      return;
    if (action.kind === "close" && (archived || Boolean(message.poll?.closedAt))) return;
    setBusy(true);
    setError(null);
    try {
      if (action.kind === "edit") {
        await api.editMessage(message.channelId, message.id, {
          body: action.body.trim(),
          bodyRevision: action.bodyRevision,
        });
      } else if (action.kind === "close") {
        await api.closePoll(message.channelId, message.id);
      } else {
        await api.deleteMessage(message.channelId, message.id);
        const { activeElement } = document;
        if (activeElement === document.body || form.current?.contains(activeElement))
          focusBeside(row.current);
        // The row stays until the history is refreshed, and no longer has anything to confirm.
        change(null);
        onChanged(message.channelId);
        return;
      }
      onChanged(message.channelId);
      cancel();
    } catch (e) {
      setError(e);
      onChanged(message.channelId);
    } finally {
      setBusy(false);
    }
  }
  return (
    <article
      ref={row}
      className="message-row"
      data-grouped={grouped}
      data-message={message.id}
      data-sequence={message.sequence}
      tabIndex={-1}
    >
      <span aria-hidden="true" className="person-avatar" data-tone={avatarTone(message.authorId)}>
        {message.nickname.slice(0, 1).toUpperCase()}
      </span>
      <div className="message-content">
        <header>
          <div className="message-meta">
            <strong className={grouped ? "sr-only" : undefined}>{message.nickname}</strong>
            {own && !grouped && <span className="you-label">{t.you}</span>}
            <time dateTime={message.createdAt}>
              {timeFormatters[locale].format(new Date(message.createdAt))}
            </time>
            {message.editedAt && <small>{t.messageEdited}</small>}
          </div>
          <div className="message-tools">
            {staff && !own && (
              <MemberMenu
                actor={actor}
                identity={message.authorId}
                name={message.nickname}
                locale={locale}
                onError={onModerationError}
                onNotice={onModerationNotice}
                onModerate={() => onModerate(message.authorId)}
              />
            )}
            <ReactionPicker
              message={message}
              locale={locale}
              readOnly={archived}
              disabled={locked}
              {...reactions}
            />
            {(message.body || own || staff) && (
              <Menu.Root>
                <Menu.Trigger
                  data-message-menu=""
                  ref={menu}
                  render={<Button size="icon" variant="ghost" />}
                  aria-label={t.messageActions}
                  title={t.messageActions}
                  onClick={(event) =>
                    // Only the history's own click for the right button carries a place of its own.
                    // Assistive tools can also click by script, and those clicks carry none.
                    setPointer(
                      event.isTrusted || !(event.clientX || event.clientY)
                        ? null
                        : { x: event.clientX, y: event.clientY },
                    )
                  }
                >
                  <Ellipsis size={16} aria-hidden="true" />
                </Menu.Trigger>
                <Menu.Portal>
                  <Menu.Positioner
                    anchor={
                      pointer
                        ? { getBoundingClientRect: () => new DOMRect(pointer.x, pointer.y) }
                        : undefined
                    }
                    sideOffset={4}
                    align={pointer ? "start" : "end"}
                    className="catalog-menu-position"
                  >
                    <Menu.Popup className="catalog-menu">
                      {message.body && (
                        <Menu.Item
                          onClick={async () => {
                            try {
                              setCopyFailed(false);
                              await navigator.clipboard.writeText(message.body);
                            } catch {
                              setCopyFailed(true);
                            }
                          }}
                        >
                          {t.copy}
                        </Menu.Item>
                      )}
                      {own && !archived && message.poll && !message.poll.closedAt && (
                        <Menu.Item
                          disabled={locked || busy}
                          onClick={() => {
                            if (menu.current) open({ kind: "close" }, menu.current);
                          }}
                        >
                          {t.closePoll}
                        </Menu.Item>
                      )}
                      {own && !archived && !message.poll && (
                        <Menu.Item
                          disabled={locked || busy}
                          onClick={() => {
                            if (menu.current)
                              open(
                                {
                                  kind: "edit",
                                  body: message.body,
                                  bodyRevision: message.bodyRevision,
                                },
                                menu.current,
                              );
                          }}
                        >
                          {t.editMessage}
                        </Menu.Item>
                      )}
                      {(own || staff) && (
                        <Menu.Item
                          className="catalog-menu-danger"
                          disabled={locked || busy}
                          onClick={() => {
                            if (menu.current) open({ kind: "delete" }, menu.current);
                          }}
                        >
                          {t.deleteMessage}
                        </Menu.Item>
                      )}
                    </Menu.Popup>
                  </Menu.Positioner>
                </Menu.Portal>
              </Menu.Root>
            )}
          </div>
        </header>
        {action?.kind !== "edit" && message.body && <MessageText body={message.body} />}
        {message.poll && (
          <MessagePoll
            message={message}
            self={actor.id}
            locale={locale}
            readOnly={archived}
            disabled={locked}
            onChanged={onChanged}
          />
        )}
        {hasFiles && <MessageAttachments files={message.attachments} locale={locale} />}
        {message.reactions.length > 0 && (
          <MessageReactions
            message={message}
            locale={locale}
            disabled={archived || locked}
            {...reactions}
          />
        )}
        {copyFailed && (
          <p role="alert" className="error-message">
            {t.copyFailed}
          </p>
        )}
        {reactionError !== null && (
          <p className="error-message" role="alert">
            {errorText(reactionError, locale)}
          </p>
        )}
        {action && (
          <MessageActionForm
            form={form}
            action={action}
            hasFiles={hasFiles}
            locale={locale}
            busy={busy}
            locked={locked}
            archived={archived}
            pollClosed={Boolean(message.poll?.closedAt)}
            error={error}
            newerBody={isEditStale ? message.body : null}
            onUseLatest={() => {
              setError(null);
              if (action.kind === "edit") change({ ...action, bodyRevision: message.bodyRevision });
            }}
            onBody={(body) => {
              if (action.kind === "edit") change({ ...action, body });
            }}
            onCancel={cancel}
            onSave={save}
          />
        )}
      </div>
    </article>
  );
});

function MessageActionForm({
  form,
  action,
  hasFiles,
  locale,
  busy,
  locked,
  archived,
  pollClosed,
  error,
  newerBody,
  onUseLatest,
  onBody,
  onCancel,
  onSave,
}: {
  form: React.RefObject<HTMLFormElement | null>;
  action: Action;
  hasFiles: boolean;
  locale: Locale;
  busy: boolean;
  locked: boolean;
  archived: boolean;
  pollClosed: boolean;
  error: unknown;
  newerBody: string | null;
  onUseLatest: () => void;
  onBody: (body: string) => void;
  onCancel: () => void;
  onSave: (event: FormEvent<HTMLFormElement>) => Promise<void>;
}) {
  const t = messages[locale];
  const label = {
    edit: t.editMessage,
    delete: t.deleteMessage,
    close: t.closePoll,
  }[action.kind];
  return (
    <form
      className="message-action"
      data-action={action.kind}
      aria-label={label}
      ref={form}
      onSubmit={(event) => void onSave(event)}
    >
      {action.kind === "edit" ? (
        <textarea
          aria-label={t.editMessage}
          data-autofocus
          value={action.body}
          aria-invalid={Array.from(action.body.trim()).length > 2000}
          disabled={busy || locked || archived}
          rows={2}
          onChange={(event) => onBody(event.target.value)}
        />
      ) : (
        <p>
          {action.kind === "close"
            ? t.confirmClosePoll
            : hasFiles
              ? t.confirmMessageDeleteFiles
              : t.confirmMessageDelete}
        </p>
      )}
      {action.kind === "edit" && Array.from(action.body.trim()).length > 2000 && (
        <p role="alert">{t.messageLengthError}</p>
      )}
      {newerBody !== null && (
        <>
          <output>
            {t.latestMessage}: {newerBody}
          </output>
          <Button
            type="button"
            size="sm"
            variant="outline"
            disabled={busy || locked || archived}
            onClick={onUseLatest}
          >
            {t.editUsingLatest}
          </Button>
        </>
      )}
      {action.kind === "close" && (archived || pollClosed) && (
        <output>{archived ? t.archivedNotice : t.pollClosed}</output>
      )}
      <div className="panel-actions">
        <Button
          type="submit"
          size="sm"
          variant={action.kind === "delete" ? "destructive" : "default"}
          disabled={
            busy ||
            locked ||
            (action.kind === "close" && (archived || pollClosed)) ||
            (action.kind === "edit" &&
              (archived || !validEdit(action.body, hasFiles) || newerBody !== null))
          }
        >
          {action.kind === "edit" ? t.save : label}
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="sm"
          disabled={busy}
          onClick={onCancel}
          data-autofocus={action.kind === "edit" ? undefined : true}
        >
          {t.cancel}
        </Button>
      </div>
      {error !== null && (
        <p className="error-message" role="alert">
          {errorText(error, locale)}
        </p>
      )}
    </form>
  );
}
