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
import { avatarTone } from "./avatar";
import { messages, type Locale } from "@yapper/i18n";
import type { CurrentUser, Message } from "@yapper/api";
import { api } from "./api";
import { errorText } from "./errors";
import { isStaff, type ModerationNotice } from "./staff";
import { MemberMenu } from "./staff-tools";
import { MessageAttachments } from "./message-attachments";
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

/** Memoized, because speaking changes in a call redraw the workspace several times a second. */
export const MessageHistory = memo(function MessageHistory({
  items,
  user,
  locale,
  drafts,
  archived,
  locked,
  historyReady,
  loadingHistory,
  hasOlder,
  loadingOlder,
  onLoadOlder,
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
  historyReady: boolean;
  loadingHistory: boolean;
  hasOlder: boolean;
  loadingOlder: boolean;
  onLoadOlder: () => void;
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
    function context(event: MouseEvent) {
      const target = event.target;
      if (
        !(target instanceof Element) ||
        target.closest("a,button,input,textarea,img,video") ||
        window.getSelection()?.toString()
      )
        return;
      const trigger = target
        .closest("[data-message]")
        ?.querySelector<HTMLButtonElement>("[data-message-menu]");
      if (!trigger) return;
      event.preventDefault();
      trigger.click();
    }
    node.addEventListener("contextmenu", context);
    return () => node.removeEventListener("contextmenu", context);
  }, []);
  const followLatest = useRef(true);
  const viewHeight = useRef(0);
  const anchor = useRef({ id: "", top: 0 });
  useLayoutEffect(() => {
    const node = history.current;
    if (!node) return;
    const { id, top } = anchor.current;
    if (followLatest.current) node.scrollTop = node.scrollHeight;
    else if (id) {
      // Older messages or reactions went in above, so the ones being read stay where they were.
      const row = node.querySelector<HTMLElement>(`[data-message="${CSS.escape(id)}"]`);
      if (row) node.scrollTop += row.offsetTop - top;
    }
    anchor.current = topMessage(node);
  }, [items]);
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
  return (
    <section
      ref={history}
      className="message-history"
      aria-label={t.messageHistory}
      aria-busy={loadingHistory}
      aria-live="polite"
      aria-relevant="additions text"
      onScroll={(event) => {
        const node = event.currentTarget;
        // A scroll event can arrive before the resize is handled, and then says nothing about intent.
        if (node.clientHeight === viewHeight.current)
          followLatest.current = node.scrollHeight - node.scrollTop - node.clientHeight < 32;
        anchor.current = topMessage(node);
        if (hasOlder && !loadingOlder && !locked && node.scrollTop < loadOlderPx) onLoadOlder();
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
    </section>
  );
});

type Action = ({ kind: "edit" } & Edit) | { kind: "delete" };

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
  const reactions = useReactions(message, actor.id, onChanged, setReactionError);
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
    setBusy(true);
    setError(null);
    try {
      if (action.kind === "edit") {
        await api.editMessage(message.channelId, message.id, {
          body: action.body.trim(),
          bodyRevision: action.bodyRevision,
        });
      } else {
        await api.deleteMessage(message.channelId, message.id);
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
    <article className="message-row" data-grouped={grouped} data-message={message.id}>
      <span aria-hidden="true" className="person-avatar" data-tone={avatarTone(message.authorId)}>
        {message.nickname.slice(0, 1).toUpperCase()}
      </span>
      <div className="message-content">
        <header>
          <div className="message-author">
            <strong className={grouped ? "sr-only" : undefined}>{message.nickname}</strong>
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
            {(message.body || own || staff) && (
              <Menu.Root>
                <Menu.Trigger
                  data-message-menu=""
                  ref={menu}
                  render={<Button size="icon" variant="ghost" />}
                  aria-label={t.messageActions}
                  title={t.messageActions}
                >
                  <Ellipsis size={16} aria-hidden="true" />
                </Menu.Trigger>
                <Menu.Portal>
                  <Menu.Positioner sideOffset={4} align="end" className="catalog-menu-position">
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
                      {own && !archived && (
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
          {own && !grouped && <span className="you-label">{t.you}</span>}
          <time dateTime={message.createdAt}>
            {timeFormatters[locale].format(new Date(message.createdAt))}
          </time>
          {message.editedAt && <small>{t.messageEdited}</small>}
          <ReactionPicker
            message={message}
            locale={locale}
            readOnly={archived}
            disabled={locked}
            {...reactions}
          />
        </header>
        {action?.kind !== "edit" && message.body && <MessageText body={message.body} />}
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
  error: unknown;
  newerBody: string | null;
  onUseLatest: () => void;
  onBody: (body: string) => void;
  onCancel: () => void;
  onSave: (event: FormEvent<HTMLFormElement>) => Promise<void>;
}) {
  const t = messages[locale];
  return (
    <form
      className="message-action"
      data-action={action.kind}
      aria-label={action.kind === "delete" ? t.deleteMessage : t.editMessage}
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
        <p>{hasFiles ? t.confirmMessageDeleteFiles : t.confirmMessageDelete}</p>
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
      <div className="panel-actions">
        <Button
          type="submit"
          size="sm"
          variant={action.kind === "delete" ? "destructive" : "default"}
          disabled={
            busy ||
            locked ||
            (action.kind === "edit" &&
              (archived || !validEdit(action.body, hasFiles) || newerBody !== null))
          }
        >
          {action.kind === "delete" ? t.deleteMessage : t.save}
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="sm"
          disabled={busy}
          onClick={onCancel}
          data-autofocus={action.kind === "delete" ? true : undefined}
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
