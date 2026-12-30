import { useEffect, useMemo, useRef, useState } from "react";
import { Search, X } from "lucide-react";
import { Button, Dialog, Input } from "@yapper/ui";
import { messages, type Locale } from "@yapper/i18n";
import type { Channel, SearchPage, SearchResult, Segment } from "@yapper/api";
import { api, APIError } from "./api";
import { errorText } from "./errors";

const timeFormatters = new Map<Locale, Intl.DateTimeFormat>();
function formatSearchTime(iso: string, locale: Locale): string {
  let formatter = timeFormatters.get(locale);
  if (!formatter) {
    formatter = new Intl.DateTimeFormat(locale, {
      dateStyle: "short",
      timeStyle: "short",
    });
    timeFormatters.set(locale, formatter);
  }
  return formatter.format(new Date(iso));
}

type SearchState = {
  open: boolean;
  query: string;
  scope: "all" | "channel";
  results: SearchResult[];
  before: number;
  status: "idle" | "searching" | "done" | "more";
  error: unknown;
};

/** Private search state lives only with the signed-in workspace. */
export function createMessageSearch(changed: () => void) {
  let state: SearchState = {
    open: false,
    query: "",
    scope: "all",
    results: [],
    before: 0,
    status: "idle",
    error: null,
  };
  let generation = 0;
  let controller: AbortController | undefined;
  let submitted: { query: string; channelId?: string } | undefined;
  function update(patch: Partial<SearchState>) {
    state = { ...state, ...patch };
    changed();
  }
  function reset(patch: Partial<SearchState>) {
    generation++;
    controller?.abort();
    submitted = undefined;
    update({ ...patch, results: [], before: 0, status: "idle", error: null });
  }
  async function read(more: boolean, channelId?: string) {
    if (
      more &&
      (!submitted || !state.before || state.status === "more" || state.status === "searching")
    )
      return;
    if (!more) {
      submitted = {
        query: state.query.trim(),
        ...(state.scope === "channel" && channelId ? { channelId } : {}),
      };
    }
    const request = ++generation;
    controller?.abort();
    controller = new AbortController();
    if (!submitted || Array.from(submitted.query).length < 3) {
      update({
        results: [],
        before: 0,
        status: "done",
        error: new APIError("invalid_request", 400),
      });
      return;
    }
    update({
      status: more ? "more" : "searching",
      error: null,
      ...(more ? {} : { results: [], before: 0 }),
    });
    try {
      const page: SearchPage = await api.searchMessages(
        { ...submitted, ...(more ? { before: state.before } : {}) },
        controller.signal,
      );
      if (request !== generation) return;
      update({
        results: more ? [...state.results, ...page.results] : page.results,
        before: page.before,
        status: "done",
      });
    } catch (error) {
      if (request === generation) update({ error, status: "done" });
    }
  }
  return {
    state: () => state,
    query: (query: string) => reset({ query }),
    scope: (scope: SearchState["scope"]) => reset({ scope }),
    open: () => update({ open: true }),
    close: () => {
      generation++;
      controller?.abort();
      update({
        open: false,
        ...(state.status === "searching" || state.status === "more" ? { status: "idle" } : {}),
      });
    },
    channelChanged: (nextChannelId: string) => {
      if (state.scope !== "channel") return;
      if (submitted?.channelId === nextChannelId && nextChannelId) return;
      reset(nextChannelId ? {} : { scope: "all" });
    },
    submit: (channelId: string) => read(false, channelId),
    more: () => read(true),
    dispose() {
      generation++;
      controller?.abort();
    },
  };
}

function Segments({ segments }: { segments: Segment[] }) {
  return segments.map((segment, index) =>
    segment.match ? (
      <mark key={index}>{segment.text}</mark>
    ) : (
      <span key={index}>{segment.text}</span>
    ),
  );
}

export function MessageSearch({
  channelId,
  channels,
  locale,
  onMessage,
}: {
  channelId: string;
  channels: Channel[];
  locale: Locale;
  onMessage: (channelId: string, sequence: number) => void;
}) {
  const t = messages[locale];
  const [, render] = useState(0);
  const [model] = useState(() => createMessageSearch(() => render((value) => value + 1)));
  const input = useRef<HTMLInputElement>(null);
  const results = useRef<HTMLUListElement>(null);
  const chosen = useRef(false);
  const state = model.state();
  const channelNames = useMemo(
    () => new Map(channels.map((channel) => [channel.id, channel.name])),
    [channels],
  );
  // A channel can be deleted while its results are still kept here.
  const found = useMemo(
    () => state.results.filter((result) => channelNames.has(result.channelId)),
    [state.results, channelNames],
  );
  useEffect(() => () => model.dispose(), [model]);
  useEffect(() => {
    model.channelChanged(channelId);
  }, [channelId, model]);
  useEffect(() => {
    function shortcut(event: KeyboardEvent) {
      if (
        (event.ctrlKey || event.metaKey) &&
        !event.altKey &&
        !event.shiftKey &&
        event.key.toLowerCase() === "k" &&
        !event.defaultPrevented
      ) {
        // The browser would move the cursor to its own search field.
        event.preventDefault();
        // Another dialog keeps the keyboard until it closes.
        if (document.querySelector('[role="dialog"],[role="alertdialog"]')) return;
        chosen.current = false;
        model.open();
      }
    }
    window.addEventListener("keydown", shortcut);
    return () => window.removeEventListener("keydown", shortcut);
  }, [model]);
  const invalid = state.error instanceof APIError && state.error.status === 400;
  return (
    <Dialog.Root
      open={state.open}
      onOpenChange={(open) => {
        if (open) {
          chosen.current = false;
          model.open();
        } else model.close();
      }}
    >
      <Dialog.Trigger
        render={<Button variant="ghost" size="icon" />}
        aria-label={t.searchMessages}
        title={t.searchMessages}
      >
        <Search size={18} aria-hidden="true" />
      </Dialog.Trigger>
      <Dialog.Portal>
        <Dialog.Backdrop className="search-backdrop" />
        <Dialog.Popup
          className="message-search"
          initialFocus={input}
          finalFocus={() => (chosen.current ? false : true)}
        >
          <header className="search-heading">
            <Dialog.Title>{t.searchMessages}</Dialog.Title>
            <Dialog.Close render={<Button variant="ghost" size="icon" />} aria-label={t.close}>
              <X size={18} aria-hidden="true" />
            </Dialog.Close>
          </header>
          <form
            className="search-form"
            onSubmit={(event) => {
              event.preventDefault();
              void model.submit(channelId);
            }}
          >
            <Input
              ref={input}
              aria-label={t.searchMessages}
              value={state.query}
              onChange={(event) => model.query(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "ArrowDown" && found.length > 0) {
                  event.preventDefault();
                  results.current?.querySelector<HTMLButtonElement>("button")?.focus();
                }
              }}
            />
            <label className="search-scope">
              <span className="sr-only">{t.channels}</span>
              <select
                value={channelId ? state.scope : "all"}
                onChange={(event) => model.scope(event.target.value === "all" ? "all" : "channel")}
              >
                <option value="all">{t.searchAllChannels}</option>
                {channelId && <option value="channel">{t.searchThisChannel}</option>}
              </select>
            </label>
            <Button type="submit">{t.searchMessages}</Button>
          </form>
          <div
            className="search-results"
            aria-busy={state.status === "searching" || state.status === "more"}
          >
            {state.status === "idle" && <p className="composer-hint">{t.searchHint}</p>}
            {state.status === "searching" && <output>{t.searchLoading}</output>}
            {state.error !== null && (
              <p role="alert" className="error-message">
                {invalid ? t.searchHint : errorText(state.error, locale)}
              </p>
            )}
            {state.status === "done" &&
              state.error === null &&
              state.before === 0 &&
              found.length === 0 && <output>{t.searchEmpty}</output>}
            <ul ref={results}>
              {found.map((result) => (
                <li key={result.messageId}>
                  <button
                    type="button"
                    className="search-result"
                    onKeyDown={(event) => {
                      if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
                      const buttons = [
                        ...(results.current?.querySelectorAll<HTMLButtonElement>("button") ?? []),
                      ];
                      const index = buttons.indexOf(event.currentTarget);
                      event.preventDefault();
                      if (event.key === "ArrowUp" && index === 0) input.current?.focus();
                      else
                        buttons[
                          Math.min(buttons.length - 1, index + (event.key === "ArrowDown" ? 1 : -1))
                        ]?.focus();
                    }}
                    onClick={() => {
                      chosen.current = true;
                      model.close();
                      onMessage(result.channelId, result.sequence);
                    }}
                  >
                    <span className="search-result-meta">
                      <strong>{result.nickname}</strong>
                      <span>#{channelNames.get(result.channelId)}</span>
                      <time dateTime={result.createdAt}>
                        {formatSearchTime(result.createdAt, locale)}
                      </time>
                    </span>
                    <span>
                      <Segments segments={result.excerpt} />
                    </span>
                    {result.fileName && result.fileName.length > 0 && (
                      <span>
                        <Segments segments={result.fileName} />
                      </span>
                    )}
                  </button>
                </li>
              ))}
            </ul>
            {state.before !== 0 && (
              <Button
                variant="outline"
                disabled={state.status === "more"}
                onClick={() => void model.more()}
              >
                {state.status === "more" ? t.searchLoading : t.searchMore}
              </Button>
            )}
            {state.error !== null && !invalid && state.before === 0 && (
              <Button variant="outline" onClick={() => void model.submit(channelId)}>
                {t.retryLoad}
              </Button>
            )}
          </div>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
